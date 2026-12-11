//! Buffers and images with their own memory. There are few of them (arena blocks, tables, the
//! staging ring, the atlas, targets), so each gets its own allocation; no sub-allocator.

use super::device::DeviceShared;
use super::ledger::{Counted, Owner};
use super::{Gpu, GpuError, GpuResult, VkCtx};
use ash::vk;
use std::ptr::NonNull;
use std::sync::Arc;

/// Where a buffer's memory lives and how the CPU reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryKind {
    /// Never mapped: mutable tables where nothing better exists, written only by copy commands
    /// (invariant G3).
    DeviceOnly,
    /// Device-local and host-visible (an integrated GPU's memory, a resizable BAR), persistently
    /// mapped: mutable tables, written by copy commands, or by the CPU straight into the mapping
    /// while no submitted frame can read them (render's DR-57).
    DeviceMapped,
    /// Persistently mapped, written by the CPU, read by the GPU: arena, staging, append-only tables.
    HostWrite,
    /// Persistently mapped, read by the CPU: read-back of test images.
    HostRead,
}

fn find_memory_type(shared: &DeviceShared, type_bits: u32, kind: MemoryKind) -> GpuResult<u32> {
    use vk::MemoryPropertyFlags as F;
    let wanted: &[F] = match kind {
        MemoryKind::DeviceOnly => &[F::DEVICE_LOCAL, F::empty()],
        MemoryKind::DeviceMapped => &[F::from_raw(
            F::DEVICE_LOCAL.as_raw() | F::HOST_VISIBLE.as_raw() | F::HOST_COHERENT.as_raw(),
        )],
        MemoryKind::HostWrite => &[F::from_raw(
            F::HOST_VISIBLE.as_raw() | F::HOST_COHERENT.as_raw(),
        )],
        MemoryKind::HostRead => &[
            F::from_raw(
                F::HOST_VISIBLE.as_raw() | F::HOST_COHERENT.as_raw() | F::HOST_CACHED.as_raw(),
            ),
            F::from_raw(F::HOST_VISIBLE.as_raw() | F::HOST_COHERENT.as_raw()),
        ],
    };
    for &flags in wanted {
        for i in 0..shared.mem_props.memory_type_count {
            let t = shared.mem_props.memory_types[i as usize];
            if type_bits & (1 << i) != 0 && t.property_flags.contains(flags) {
                return Ok(i);
            }
        }
    }
    Err(GpuError::Missing(format!("memory type for {kind:?}")))
}

/// Where an object's memory is: an allocation of its own, or a range of a shared block (render's
/// DR-69: allocations of at most `heap::SHARED_MAX` share blocks).
#[derive(Debug)]
pub(crate) enum Backing {
    Own(vk::DeviceMemory),
    Shared(super::heap::Slot),
    /// Moved out (the object is being destroyed), or none (a view of another owner's image).
    None,
}

impl Backing {
    /// The memory and the offset an object is bound at.
    fn bound(
        shared: &DeviceShared,
        ty: u32,
        image: bool,
        mapped: bool,
        owner: Owner,
        req: &vk::MemoryRequirements,
    ) -> GpuResult<(Backing, vk::DeviceMemory, u64, Option<NonNull<u8>>)> {
        let dev = &shared.device;
        if req.size <= super::heap::SHARED_MAX
            && (!image || req.size >= super::heap::SHARED_MIN_IMAGE)
        {
            let transient = matches!(owner, Owner::PictureUploads | Owner::WindowUploads);
            let (slot, memory, at) = shared
                .heaps
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .alloc(dev, ty, image, mapped, transient, req.size, req.alignment)?;
            let offset = slot.offset;
            return Ok((Backing::Shared(slot), memory, offset, at));
        }
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(req.size)
            .memory_type_index(ty);
        // SAFETY: valid allocate info for this device.
        let memory = unsafe { dev.allocate_memory(&alloc, None) }.ctx("vkAllocateMemory")?;
        let at = if mapped {
            // SAFETY: host-visible memory, mapped once for its whole lifetime, never mapped twice.
            match unsafe { dev.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()) }
            {
                Ok(p) => NonNull::new(p.cast::<u8>()).inspect(|&base| {
                    // SAFETY: the fresh allocation is mapped whole and nothing uses it yet (DR-76).
                    unsafe { super::heap::prefault(base, req.size) }
                }),
                Err(e) => {
                    // SAFETY: the memory is bound to nothing.
                    unsafe { dev.free_memory(memory, None) };
                    return Err(GpuError::Vk(e, "vkMapMemory"));
                }
            }
        } else {
            None
        };
        Ok((Backing::Own(memory), memory, 0, at))
    }
}

/// A buffer with its memory. Destroyed on drop.
pub struct Buffer {
    shared: Arc<DeviceShared>,
    pub(crate) handle: vk::Buffer,
    pub(crate) allocation_bytes: u64,
    backing: Backing,
    size: u64,
    mapped: Option<NonNull<u8>>,
    /// The allocation in the ledger of GPU memory (render's DR-66).
    _counted: Counted,
}

// SAFETY: the handles are plain identifiers. The mapped pointer is only dereferenced through
// the accessors of the types that wrap a `Buffer` (`ArenaWriter`, `StagingRing`, `MappedTable`,
// read-back), each of which states why its access is exclusive or read-only.
unsafe impl Send for Buffer {}
// SAFETY: as above; `&Buffer` exposes no interior mutation by itself.
unsafe impl Sync for Buffer {}

impl std::fmt::Debug for Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Buffer")
            .field("size", &self.size)
            .field("mapped", &self.mapped.is_some())
            .finish()
    }
}

impl Buffer {
    /// A buffer counted in the ledger by where it was asked for: the 3D world's code as
    /// [`Owner::World`], anything else as [`Owner::Other`]. The Stage's own owners use
    /// [`Buffer::with_owner`].
    #[track_caller]
    pub fn new(
        gpu: &Gpu,
        size: u64,
        usage: vk::BufferUsageFlags,
        kind: MemoryKind,
    ) -> GpuResult<Buffer> {
        Self::with_owner(
            gpu,
            size,
            usage,
            kind,
            Owner::of_caller(std::panic::Location::caller()),
        )
    }

    /// A buffer counted in the ledger under `owner` (render's DR-66).
    pub fn with_owner(
        gpu: &Gpu,
        size: u64,
        usage: vk::BufferUsageFlags,
        kind: MemoryKind,
        owner: Owner,
    ) -> GpuResult<Buffer> {
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let info = vk::BufferCreateInfo::default()
            .size(size)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: valid create info; the handle is destroyed on every error path below and in Drop.
        let handle = unsafe { dev.create_buffer(&info, None) }.ctx("vkCreateBuffer")?;
        // SAFETY: `handle` is a live buffer of this device.
        let req = unsafe { dev.get_buffer_memory_requirements(handle) };
        let result = (|| {
            let ty = find_memory_type(&shared, req.memory_type_bits, kind)?;
            let req = vk::MemoryRequirements {
                alignment: req.alignment.max(64),
                ..req
            };
            let (backing, memory, offset, mapped) = Backing::bound(
                &shared,
                ty,
                false,
                kind != MemoryKind::DeviceOnly,
                owner,
                &req,
            )?;
            // SAFETY: `memory` at `offset` is free, large enough (`req.size`), aligned to
            // `req.alignment` and of a type allowed by `req`.
            if let Err(e) = unsafe { dev.bind_buffer_memory(handle, memory, offset) } {
                shared.release(backing);
                return Err(GpuError::Vk(e, "vkBindBufferMemory"));
            }
            Ok((backing, mapped))
        })();
        match result {
            Ok((backing, mapped)) => Ok(Buffer {
                allocation_bytes: req.size.next_multiple_of(req.alignment.max(64)),
                shared,
                handle,
                backing,
                size,
                mapped,
                _counted: Counted::new(owner, req.size),
            }),
            Err(e) => {
                // SAFETY: the buffer was never used.
                unsafe { dev.destroy_buffer(handle, None) };
                Err(e)
            }
        }
    }

    #[inline]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Base of the persistent mapping, if this buffer is host-visible.
    #[inline]
    pub(crate) fn mapped(&self) -> Option<NonNull<u8>> {
        self.mapped
    }

    /// Copies bytes out of a `HostRead` buffer. Tests and image dumps only.
    pub fn read_into(&self, offset: u64, out: &mut [u8]) -> GpuResult<()> {
        let Some(base) = self.mapped else {
            return Err(GpuError::Missing("buffer is not mapped".into()));
        };
        if offset + out.len() as u64 > self.size {
            return Err(GpuError::Exhausted("read past the end of a buffer"));
        }
        // SAFETY: the range is inside the mapping (checked above); the caller reads only after
        // the GPU work that wrote the buffer has completed, so nothing writes concurrently.
        unsafe {
            std::ptr::copy_nonoverlapping(
                base.as_ptr().add(offset as usize),
                out.as_mut_ptr(),
                out.len(),
            )
        };
        Ok(())
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: owners drop a buffer only once no submitted frame can still use it (retire
        // lists, invariant G5) or after the queue has been drained at shutdown.
        unsafe { self.shared.device.destroy_buffer(self.handle, None) };
        self.shared
            .release(std::mem::replace(&mut self.backing, Backing::None));
    }
}

/// An image with its memory and one view covering all of it. Destroyed on drop.
pub struct Image {
    shared: Arc<DeviceShared>,
    pub(crate) handle: vk::Image,
    pub(crate) view: vk::ImageView,
    backing: Backing,
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    /// Mip levels; the view covers all of them.
    pub levels: u32,
    pub(crate) format: vk::Format,
    /// The allocation in the ledger of GPU memory (render's DR-66).
    counted: Counted,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Image")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("layers", &self.layers)
            .field("levels", &self.levels)
            .field("format", &self.format)
            .finish()
    }
}

impl Image {
    /// Creates a 2D image (`array == false`) or a 2D array image with `layers` layers, counted in
    /// the ledger under `owner`.
    #[allow(
        clippy::too_many_arguments,
        reason = "the fields of one image description and its owner"
    )]
    pub fn new(
        gpu: &Gpu,
        width: u32,
        height: u32,
        layers: u32,
        array: bool,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
        owner: Owner,
    ) -> GpuResult<Image> {
        Self::create(gpu, width, height, layers, 1, array, format, usage, owner)
    }

    /// Creates a 2D image with `levels` mip levels (a picture whose mips are uploaded).
    pub fn with_levels(
        gpu: &Gpu,
        width: u32,
        height: u32,
        levels: u32,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
        owner: Owner,
    ) -> GpuResult<Image> {
        Self::create(
            gpu,
            width,
            height,
            1,
            levels.max(1),
            false,
            format,
            usage,
            owner,
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the fields of one image description and its owner"
    )]
    fn create(
        gpu: &Gpu,
        width: u32,
        height: u32,
        layers: u32,
        levels: u32,
        array: bool,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
        owner: Owner,
    ) -> GpuResult<Image> {
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(levels)
            .array_layers(layers)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        // SAFETY: valid create info; destroyed on the error paths below and in Drop.
        let handle = unsafe { dev.create_image(&info, None) }.ctx("vkCreateImage")?;
        // SAFETY: `handle` is a live image of this device.
        let req = unsafe { dev.get_image_memory_requirements(handle) };
        let result = (|| {
            let shared_image =
                req.size <= super::heap::SHARED_MAX && req.size >= super::heap::SHARED_MIN_IMAGE;
            let host_written = usage.contains(vk::ImageUsageFlags::HOST_TRANSFER_EXT);
            let visible = (host_written
                || (shared_image && shared.info.device_type == "INTEGRATED_GPU"))
                .then(|| {
                    find_memory_type(&shared, req.memory_type_bits, MemoryKind::DeviceMapped).ok()
                })
                .flatten();
            let (ty, mapped) = match visible {
                Some(ty) => (ty, true),
                None if host_written => {
                    return Err(GpuError::Missing(
                        "host-visible memory for an image the host writes".into(),
                    ));
                }
                None => (
                    find_memory_type(&shared, req.memory_type_bits, MemoryKind::DeviceOnly)?,
                    false,
                ),
            };
            let (backing, memory, offset, _) =
                Backing::bound(&shared, ty, true, mapped, owner, &req)?;
            // SAFETY: memory of an allowed type, free and large enough at `offset`, which is
            // aligned to `req.alignment`.
            if let Err(e) = unsafe { dev.bind_image_memory(handle, memory, offset) } {
                shared.release(backing);
                return Err(GpuError::Vk(e, "vkBindImageMemory"));
            }
            let view_info = vk::ImageViewCreateInfo::default()
                .image(handle)
                .view_type(if array {
                    vk::ImageViewType::TYPE_2D_ARRAY
                } else {
                    vk::ImageViewType::TYPE_2D
                })
                .format(format)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: levels,
                    base_array_layer: 0,
                    layer_count: layers,
                });
            // SAFETY: the image is bound to memory and the range is inside it.
            match unsafe { dev.create_image_view(&view_info, None) } {
                Ok(view) => Ok((backing, view)),
                Err(e) => {
                    shared.release(backing);
                    Err(GpuError::Vk(e, "vkCreateImageView"))
                }
            }
        })();
        match result {
            Ok((backing, view)) => Ok(Image {
                shared,
                handle,
                view,
                backing,
                width,
                height,
                layers,
                levels,
                format,
                counted: Counted::new(owner, req.size),
            }),
            Err(e) => {
                // SAFETY: the image was never used.
                unsafe { dev.destroy_image(handle, None) };
                Err(e)
            }
        }
    }
}

impl Image {
    /// Takes the image, its memory and its view out of the wrapper, with its place in the ledger;
    /// the caller destroys them, gives the memory back (`DeviceShared::release`) and drops the
    /// count with it.
    pub(crate) fn into_parts(self) -> (vk::Image, Backing, vk::ImageView, Counted) {
        let this = std::mem::ManuallyDrop::new(self);
        // SAFETY: `this` is never dropped or used again, so moving the `Arc`, the backing and the
        // count out of it once each is the only access; the `Arc` is dropped here, which releases
        // the wrapper's device reference, and the backing and the count move to the caller.
        let (backing, counted) = unsafe {
            drop(std::ptr::read(&this.shared));
            (std::ptr::read(&this.backing), std::ptr::read(&this.counted))
        };
        (this.handle, backing, this.view, counted)
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        self.shared.target_gone();
        // SAFETY: as for `Buffer`: owners retire images past the last frame that used them.
        unsafe {
            self.shared.device.destroy_image_view(self.view, None);
            self.shared.device.destroy_image(self.handle, None);
        }
        self.shared
            .release(std::mem::replace(&mut self.backing, Backing::None));
    }
}
