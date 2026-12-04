//! Sampled textures other than the glyph atlas (design: `04c` C7, `02d` §9.1 `TextureTable`):
//! other programs' buffers imported from dmabufs, the Stage's own copies of shared-memory
//! windows, and Content's images.
//!
//! All of them are sampled through one array binding of the scene set
//! (`Binding::SurfaceTex`), by index. Index 0 is an empty texture and every unused element names
//! it, so the array is always fully valid; a surface record whose texture is 0 draws nothing.
//! A new texture marks the set stale (the next frame writes a fresh set, D-04); a dropped one is
//! retired with the set that named it, past the last frame that could sample it (G5).
//!
//! Two kinds:
//! - **Foreign** (an imported dmabuf). The producer owns it between frames: every frame that
//!   samples it takes it from the foreign queue family before the pass and gives it back after
//!   (`FrameEncoder::acquire_foreign`, `release_foreign`). The import is cached per buffer.
//! - **Owned** (shared-memory windows, Content's images). Written only by copy commands from an
//!   [`UploadBuffer`] that a worker filled; sampled once its first copy has been recorded.
//!   Content's pictures are [`ImageTexture`]s: sRGB-encoded with a full mip chain, created on the
//!   image worker (any thread), placed into the array on the Stage thread, filled over several
//!   frames, and named by a surface record only once their last copy is recorded.

use super::device::DeviceShared;
use super::ledger::{Counted, Owner};
use super::memory::{Backing, Buffer, Image, MemoryKind};
use super::{Gpu, GpuError, GpuResult, VkCtx};
use crate::surfaces::{DmabufDesc, DmabufFormats, ImportError, drm_format};
use ash::vk;
use std::collections::BTreeMap;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::ptr::NonNull;
use std::sync::Arc;

/// Elements of the texture array binding: program buffers, shared-memory windows and Content's
/// images together. DECISIONS.md DR-2.
pub const MAX_TEXTURES: u32 = 4096;

/// Format of Content's pictures: premultiplied, sRGB-encoded RGBA8, filtered in linear light
/// (the fragment stage encodes the sample again, as the scene blends in encoded space).
pub const IMAGE_FORMAT: vk::Format = vk::Format::R8G8B8A8_SRGB;

/// Mip levels of a full chain for a `width × height` image.
pub fn full_levels(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

/// Size of mip level `level` of a `width × height` image.
pub fn level_size(width: u32, height: u32, level: u32) -> [u32; 2] {
    [(width >> level).max(1), (height >> level).max(1)]
}

/// Bytes of an RGBA8 image with `levels` mip levels, tightly packed level after level.
pub fn image_bytes(width: u32, height: u32, levels: u32) -> u64 {
    (0..levels)
        .map(|l| level_size(width, height, l))
        .map(|[w, h]| w as u64 * h as u64 * 4)
        .sum()
}

/// One of Content's pictures before it is placed into the texture array: made on the image
/// worker, so the allocation never runs on the Stage thread.
pub struct ImageTexture {
    image: Image,
}

impl std::fmt::Debug for ImageTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageTexture")
            .field("width", &self.image.width)
            .field("height", &self.image.height)
            .field("levels", &self.image.levels)
            .finish()
    }
}

impl ImageTexture {
    /// An sRGB image of `levels` mip levels, written only by copies.
    pub fn new(gpu: &Gpu, width: u32, height: u32, levels: u32) -> GpuResult<ImageTexture> {
        let image = Image::with_levels(
            gpu,
            width.max(1),
            height.max(1),
            levels,
            IMAGE_FORMAT,
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            Owner::Pictures,
        )?;
        Ok(ImageTexture { image })
    }

    /// A picture the image worker writes itself (render's DR-81): every mip level from `data`
    /// (tightly packed, level after level, as `build_levels` lays them out), through the driver's
    /// host image copy, into an image in the layout frames sample. No upload buffer, no copy
    /// command and no barrier in any frame: the next submission makes the writes visible. A
    /// host-written image carries none of the driver's compression (on ANV: 4 KiB alignment
    /// instead of 64 KiB, and no private buffer object per image). Called on a fresh image only:
    /// nothing reads it yet.
    pub fn written(
        gpu: &Gpu,
        width: u32,
        height: u32,
        levels: u32,
        data: &[u8],
    ) -> GpuResult<ImageTexture> {
        let Some(hc) = gpu.shared.host_copy.as_ref() else {
            return Err(GpuError::Missing("host image copy".into()));
        };
        let levels = levels.max(1);
        let need: usize = (0..levels)
            .map(|l| level_size(width, height, l))
            .map(|[w, h]| w as usize * h as usize * 4)
            .sum();
        if data.len() < need {
            return Err(GpuError::Platform(format!(
                "picture data {} bytes, its levels need {need}",
                data.len()
            )));
        }
        let image = Image::with_levels(
            gpu,
            width.max(1),
            height.max(1),
            levels,
            IMAGE_FORMAT,
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::HOST_TRANSFER_EXT,
            Owner::Pictures,
        )?;
        let range = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: levels,
            base_array_layer: 0,
            layer_count: 1,
        };
        let transition = [vk::HostImageLayoutTransitionInfoEXT::default()
            .image(image.handle)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .subresource_range(range)];
        // SAFETY: the image is fresh, made with HOST_TRANSFER usage and bound to memory; nothing
        // else uses it (it is not in the texture array yet); its layout is in the device's copy
        // destinations (checked at device selection).
        unsafe { hc.transition_image_layout(&transition) }.ctx("vkTransitionImageLayoutEXT")?;
        let mut regions = Vec::with_capacity(levels as usize);
        let mut at = 0usize;
        for l in 0..levels {
            let [w, h] = level_size(width, height, l);
            let n = w as usize * h as usize * 4;
            let layers = vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: l,
                base_array_layer: 0,
                layer_count: 1,
            };
            regions.push(
                vk::MemoryToImageCopyEXT::default()
                    .host_pointer(data[at..at + n].as_ptr().cast())
                    .image_subresource(layers)
                    .image_extent(vk::Extent3D {
                        width: w,
                        height: h,
                        depth: 1,
                    }),
            );
            at += n;
        }
        let info = vk::CopyMemoryToImageInfoEXT::default()
            .dst_image(image.handle)
            .dst_image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .regions(&regions);
        // SAFETY: as above; each region's host pointer covers its level's tightly packed texels
        // inside `data` (its length checked above), which outlives the call.
        unsafe { hc.copy_memory_to_image(&info) }.ctx("vkCopyMemoryToImageEXT")?;
        Ok(ImageTexture { image })
    }

    pub fn size(&self) -> [u32; 2] {
        [self.image.width, self.image.height]
    }

    pub fn levels(&self) -> u32 {
        self.image.levels
    }

    /// The view of every level, for a picture sampled outside the texture array (a world
    /// material's texture slot, the gated path `material-texture`): only of one written whole,
    /// which is shader-readable from the start.
    pub(crate) fn view(&self) -> vk::ImageView {
        self.image.view
    }
}

/// The Vulkan format a DRM fourcc is sampled as, and whether its alpha channel is ignored (the
/// view then reads alpha as one).
pub fn vk_format(fourcc: u32) -> Option<(vk::Format, bool)> {
    match fourcc {
        drm_format::ARGB8888 => Some((vk::Format::B8G8R8A8_UNORM, false)),
        drm_format::XRGB8888 => Some((vk::Format::B8G8R8A8_UNORM, true)),
        drm_format::ABGR8888 => Some((vk::Format::R8G8B8A8_UNORM, false)),
        drm_format::XBGR8888 => Some((vk::Format::R8G8B8A8_UNORM, true)),
        _ => None,
    }
}

/// One verified (format, modifier) pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifiedModifier {
    pub modifier: u64,
    /// Memory planes a buffer with this modifier has (an aux plane counts).
    pub planes: u32,
    pub max_extent: [u32; 2],
}

/// `makedev` of glibc: the `dev_t` of a device node from its major and minor numbers.
pub fn make_dev(major: i64, minor: i64) -> u64 {
    let (ma, mi) = (major as u64, minor as u64);
    ((ma & 0xffff_f000) << 32) | ((ma & 0xfff) << 8) | ((mi & 0xffff_ff00) << 12) | (mi & 0xff)
}

/// The formats and modifiers that import as dmabufs and sample on this device (C7 point 4: only
/// these are advertised). Empty without the dmabuf extensions.
pub(crate) fn verify_formats(shared: &DeviceShared) -> BTreeMap<u32, Vec<VerifiedModifier>> {
    let mut out = BTreeMap::new();
    if !shared.info.dmabuf_import {
        return out;
    }
    let inst = &shared.instance;
    for fourcc in [
        drm_format::ARGB8888,
        drm_format::XRGB8888,
        drm_format::ABGR8888,
        drm_format::XBGR8888,
    ] {
        let Some((format, _)) = vk_format(fourcc) else {
            continue;
        };
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
        let mut props = vk::FormatProperties2::default().push_next(&mut list);
        // SAFETY: plain query; the chain points at live locals.
        unsafe { inst.get_physical_device_format_properties2(shared.pdev, format, &mut props) };
        let count = list.drm_format_modifier_count as usize;
        if count == 0 {
            continue;
        }
        let mut mods = vec![vk::DrmFormatModifierPropertiesEXT::default(); count];
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default()
            .drm_format_modifier_properties(&mut mods);
        let mut props = vk::FormatProperties2::default().push_next(&mut list);
        // SAFETY: as above; `mods` has room for `count` entries.
        unsafe { inst.get_physical_device_format_properties2(shared.pdev, format, &mut props) };
        let mut verified = Vec::new();
        for m in &mods {
            if !m
                .drm_format_modifier_tiling_features
                .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE)
            {
                continue;
            }
            let mut drm = vk::PhysicalDeviceImageDrmFormatModifierInfoEXT::default()
                .drm_format_modifier(m.drm_format_modifier)
                .sharing_mode(vk::SharingMode::EXCLUSIVE);
            let mut ext = vk::PhysicalDeviceExternalImageFormatInfo::default()
                .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            let info = vk::PhysicalDeviceImageFormatInfo2::default()
                .format(format)
                .ty(vk::ImageType::TYPE_2D)
                .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
                .usage(vk::ImageUsageFlags::SAMPLED)
                .push_next(&mut ext)
                .push_next(&mut drm);
            let mut ext_props = vk::ExternalImageFormatProperties::default();
            let mut img_props = vk::ImageFormatProperties2::default().push_next(&mut ext_props);
            // SAFETY: plain query; every chained struct is a live local.
            let ok = unsafe {
                inst.get_physical_device_image_format_properties2(
                    shared.pdev,
                    &info,
                    &mut img_props,
                )
            }
            .is_ok();
            let e = img_props.image_format_properties.max_extent;
            let importable = ext_props
                .external_memory_properties
                .external_memory_features
                .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE);
            if ok && importable {
                verified.push(VerifiedModifier {
                    modifier: m.drm_format_modifier,
                    planes: m.drm_format_modifier_plane_count,
                    max_extent: [e.width, e.height],
                });
            }
        }
        if !verified.is_empty() {
            out.insert(fourcc, verified);
        }
    }
    out
}

/// Imports a dmabuf as a single-level image with `usage` (sampling for program windows, colour
/// attachment for capture targets): the image, its memory, a view and the import's place in the
/// ledger (render's DR-66: the program's memory, which the kernel counts to this device too). The plane fds are
/// duplicated; the descriptor keeps its own. The caller checked format, modifier, planes and size
/// against what was verified at start-up. Destroys whatever it made on failure.
pub(crate) fn import_dmabuf_image(
    shared: &DeviceShared,
    mem_fd: &ash::khr::external_memory_fd::Device,
    desc: &DmabufDesc,
    format: vk::Format,
    opaque: bool,
    usage: vk::ImageUsageFlags,
) -> Result<(vk::Image, vk::DeviceMemory, vk::ImageView, Counted), String> {
    let dev = &shared.device;
    let layouts: Vec<vk::SubresourceLayout> = desc
        .planes
        .iter()
        .map(|p| vk::SubresourceLayout {
            offset: p.offset as u64,
            size: 0,
            row_pitch: p.stride as u64,
            array_pitch: 0,
            depth_pitch: 0,
        })
        .collect();
    let mut explicit = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
        .drm_format_modifier(desc.modifier)
        .plane_layouts(&layouts);
    let mut external = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let info = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D {
            width: desc.width,
            height: desc.height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .push_next(&mut external)
        .push_next(&mut explicit);
    // SAFETY: valid create info; the modifier and format were verified at start-up and the plane
    // count matches the modifier. Destroyed on every error path below.
    let image =
        unsafe { dev.create_image(&info, None) }.map_err(|e| format!("vkCreateImage: {e:?}"))?;
    let result = (|| -> Result<(vk::DeviceMemory, vk::ImageView, u64), String> {
        let fd: OwnedFd = desc.planes[0]
            .fd
            .try_clone()
            .map_err(|e| format!("dup: {e}"))?;
        let mut fd_props = vk::MemoryFdPropertiesKHR::default();
        // SAFETY: `fd` is a live dmabuf fd; the call only inspects it.
        unsafe {
            mem_fd.get_memory_fd_properties(
                vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
                fd.as_raw_fd(),
                &mut fd_props,
            )
        }
        .map_err(|e| format!("vkGetMemoryFdPropertiesKHR: {e:?}"))?;
        // SAFETY: `image` is a live image of this device.
        let req = unsafe { dev.get_image_memory_requirements(image) };
        let bits = req.memory_type_bits & fd_props.memory_type_bits;
        let ty = (0..32)
            .find(|i| bits & (1 << i) != 0)
            .ok_or("no memory type fits the dmabuf")?;
        let raw = fd.into_raw_fd();
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
            .fd(raw);
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(req.size)
            .memory_type_index(ty)
            .push_next(&mut import)
            .push_next(&mut dedicated);
        // SAFETY: valid allocate info; on success the implementation owns `raw`.
        let memory = match unsafe { dev.allocate_memory(&alloc, None) } {
            Ok(m) => m,
            Err(e) => {
                // SAFETY: the import failed, so `raw` is still ours: close it.
                drop(unsafe { OwnedFd::from_raw_fd(raw) });
                return Err(format!("vkAllocateMemory (import): {e:?}"));
            }
        };
        // SAFETY: the memory was imported for this image (dedicated allocation).
        if let Err(e) = unsafe { dev.bind_image_memory(image, memory, 0) } {
            // SAFETY: bound to nothing.
            unsafe { dev.free_memory(memory, None) };
            return Err(format!("vkBindImageMemory: {e:?}"));
        }
        let one = vk::ComponentSwizzle::ONE;
        let identity = vk::ComponentSwizzle::IDENTITY;
        let components = vk::ComponentMapping {
            r: identity,
            g: identity,
            b: identity,
            a: if opaque { one } else { identity },
        };
        let view_info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(format)
            .components(components)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        // SAFETY: the image is bound and the range lies inside it.
        match unsafe { dev.create_image_view(&view_info, None) } {
            Ok(v) => Ok((memory, v, req.size)),
            Err(e) => {
                // SAFETY: no view exists; the memory is bound only to the image destroyed below.
                unsafe { dev.free_memory(memory, None) };
                Err(format!("vkCreateImageView: {e:?}"))
            }
        }
    })();
    match result {
        Ok((memory, view, bytes)) => {
            Ok((image, memory, view, Counted::new(Owner::Imported, bytes)))
        }
        Err(e) => {
            // SAFETY: the image was never used.
            unsafe { dev.destroy_image(image, None) };
            Err(e)
        }
    }
}

/// What a texture is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexKind {
    /// An imported program buffer, owned by its producer between frames.
    Foreign,
    /// Written by the Stage's copies.
    Owned,
    /// A view of an image another owner keeps (a world layer): sampled here, never destroyed
    /// here.
    External,
}

struct Texture {
    shared: Arc<DeviceShared>,
    image: vk::Image,
    view: vk::ImageView,
    /// Its memory: imported or its own, a range of a shared block (DR-69), none for an external view.
    backing: Backing,
    kind: TexKind,
    size: [u32; 2],
    levels: u32,
    /// Owned: a copy has been recorded (the image left UNDEFINED). Foreign: it was acquired once
    /// (later acquisitions come from GENERAL).
    initialised: bool,
    /// The memory in the ledger (render's DR-66); none for an external view.
    _counted: Option<Counted>,
}

impl Drop for Texture {
    fn drop(&mut self) {
        if self.kind == TexKind::External {
            return;
        }
        // SAFETY: textures are dropped from the retire list once the last frame that could
        // sample them has completed, or after the queue has drained at shutdown.
        unsafe {
            self.shared.device.destroy_image_view(self.view, None);
            self.shared.device.destroy_image(self.image, None);
        }
        self.shared
            .release(std::mem::replace(&mut self.backing, Backing::None));
    }
}

/// The textures of the array binding.
pub struct TextureSet {
    shared: Arc<DeviceShared>,
    slots: Vec<Option<Texture>>,
    free: Vec<u32>,
    retired: Vec<(u64, Texture)>,
    /// Index 0, and every unused element.
    empty: Image,
    /// The empty texture has not been cleared yet; the next frame does it.
    pub(crate) empty_fresh: bool,
    /// A texture was added since the scene set was last written.
    pub(crate) changed: bool,
    mem_fd: Option<ash::khr::external_memory_fd::Device>,
    formats: BTreeMap<u32, Vec<VerifiedModifier>>,
}

impl std::fmt::Debug for TextureSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextureSet")
            .field("live", &self.slots.iter().filter(|s| s.is_some()).count())
            .field("formats", &self.formats.len())
            .finish_non_exhaustive()
    }
}

impl TextureSet {
    pub fn new(gpu: &Gpu) -> GpuResult<TextureSet> {
        let shared = gpu.shared.clone();
        let empty = Image::new(
            gpu,
            1,
            1,
            1,
            false,
            vk::Format::R8G8B8A8_UNORM,
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            Owner::Other,
        )?;
        let mem_fd = shared
            .info
            .dmabuf_import
            .then(|| ash::khr::external_memory_fd::Device::new(&shared.instance, &shared.device));
        let formats = verify_formats(&shared);
        let mut slots = Vec::with_capacity(MAX_TEXTURES as usize);
        slots.resize_with(MAX_TEXTURES as usize, || None);
        Ok(TextureSet {
            shared,
            slots,
            free: (1..MAX_TEXTURES).rev().collect(),
            retired: Vec::new(),
            empty,
            empty_fresh: true,
            changed: false,
            mem_fd,
            formats,
        })
    }

    /// The verified formats, as linux-dmabuf feedback describes them.
    pub fn dmabuf_formats(&self) -> DmabufFormats {
        let info = &self.shared.info;
        let main_device = info
            .drm_render
            .or(info.drm_primary)
            .map_or(0, |(ma, mi)| make_dev(ma, mi));
        DmabufFormats {
            main_device,
            formats: self
                .formats
                .iter()
                .map(|(&f, mods)| (f, mods.iter().map(|m| m.modifier).collect()))
                .collect(),
        }
    }

    /// The image view of every element, in order: the empty texture where there is none.
    pub(crate) fn views(&self) -> Vec<vk::ImageView> {
        self.slots
            .iter()
            .map(|s| s.as_ref().map_or(self.empty.view, |t| t.view))
            .collect()
    }

    pub(crate) fn empty_image(&self) -> vk::Image {
        self.empty.handle
    }

    pub(crate) fn image(&self, tex: u32) -> Option<(vk::Image, TexKind, bool)> {
        self.slots
            .get(tex as usize)?
            .as_ref()
            .map(|t| (t.image, t.kind, t.initialised))
    }

    pub(crate) fn set_initialised(&mut self, tex: u32) {
        if let Some(Some(t)) = self.slots.get_mut(tex as usize) {
            t.initialised = true;
        }
    }

    pub fn size(&self, tex: u32) -> Option<[u32; 2]> {
        self.slots.get(tex as usize)?.as_ref().map(|t| t.size)
    }

    pub fn levels(&self, tex: u32) -> Option<u32> {
        self.slots.get(tex as usize)?.as_ref().map(|t| t.levels)
    }

    /// Places a view of an image another owner keeps (a world layer's colour or depth) into the
    /// array: its index, or `None` when every element is taken. The owner keeps the image alive
    /// past the last frame that samples it, and calls [`TextureSet::drop_texture`] first.
    pub fn place_external(&mut self, view: vk::ImageView, size: [u32; 2]) -> Option<u32> {
        let slot = self.free.pop()?;
        Some(self.place(
            slot,
            Texture {
                shared: self.shared.clone(),
                image: vk::Image::null(),
                view,
                backing: Backing::None,
                kind: TexKind::External,
                size,
                levels: 1,
                initialised: true,
                _counted: None,
            },
        ))
    }

    /// The view of the empty texture (index 0), for arrays that must name something everywhere.
    pub fn empty_view(&self) -> vk::ImageView {
        self.empty.view
    }

    /// Places one of Content's pictures into the array; its index, or the picture back when every
    /// element is taken.
    pub fn place_image(&mut self, img: ImageTexture) -> Result<u32, ImageTexture> {
        let Some(slot) = self.free.pop() else {
            return Err(img);
        };
        let (size, levels) = (img.size(), img.levels());
        let (image, backing, view, counted) = img.image.into_parts();
        Ok(self.place(
            slot,
            Texture {
                shared: self.shared.clone(),
                image,
                view,
                backing,
                kind: TexKind::Owned,
                size,
                levels,
                initialised: false,
                _counted: Some(counted),
            },
        ))
    }

    fn take_slot(&mut self) -> Result<u32, ImportError> {
        self.free
            .pop()
            .ok_or(ImportError::Device("texture slots exhausted".into()))
    }

    fn place(&mut self, slot: u32, tex: Texture) -> u32 {
        self.slots[slot as usize] = Some(tex);
        self.changed = true;
        slot
    }

    /// Imports a program's dmabuf as a sampled image (02d §9.2 "Program surfaces"). The plane
    /// fds are duplicated; the descriptor keeps its own.
    pub fn import_dmabuf(&mut self, desc: &DmabufDesc) -> Result<u32, ImportError> {
        let (format, opaque) = vk_format(desc.fourcc).ok_or(ImportError::Unsupported {
            fourcc: desc.fourcc,
            modifier: desc.modifier,
        })?;
        let verified = self
            .formats
            .get(&desc.fourcc)
            .and_then(|mods| mods.iter().find(|m| m.modifier == desc.modifier))
            .copied()
            .ok_or(ImportError::Unsupported {
                fourcc: desc.fourcc,
                modifier: desc.modifier,
            })?;
        let Some(mem_fd) = self.mem_fd.clone() else {
            return Err(ImportError::Unsupported {
                fourcc: desc.fourcc,
                modifier: desc.modifier,
            });
        };
        if desc.planes.len() != verified.planes as usize || desc.planes.is_empty() {
            return Err(ImportError::Malformed(format!(
                "{} planes for a modifier with {}",
                desc.planes.len(),
                verified.planes
            )));
        }
        if desc.width == 0
            || desc.height == 0
            || desc.width > verified.max_extent[0]
            || desc.height > verified.max_extent[1]
        {
            return Err(ImportError::Malformed(format!(
                "size {}x{}",
                desc.width, desc.height
            )));
        }
        if desc.planes[0].stride < desc.width * 4 {
            return Err(ImportError::Malformed(format!(
                "stride {} under {} bytes per row",
                desc.planes[0].stride,
                desc.width * 4
            )));
        }
        let slot = self.take_slot()?;
        match import_dmabuf_image(
            &self.shared,
            &mem_fd,
            desc,
            format,
            opaque,
            vk::ImageUsageFlags::SAMPLED,
        ) {
            Ok((image, memory, view, counted)) => Ok(self.place(
                slot,
                Texture {
                    shared: self.shared.clone(),
                    image,
                    view,
                    backing: Backing::Own(memory),
                    kind: TexKind::Foreign,
                    size: [desc.width, desc.height],
                    levels: 1,
                    initialised: false,
                    _counted: Some(counted),
                },
            )),
            Err(e) => {
                self.free.push(slot);
                Err(ImportError::Device(e))
            }
        }
    }

    /// A texture the Stage writes by copies: a shared-memory window or one of Content's images.
    pub fn create_owned(
        &mut self,
        gpu: &Gpu,
        width: u32,
        height: u32,
        fourcc: u32,
    ) -> GpuResult<u32> {
        let (format, opaque) =
            vk_format(fourcc).ok_or(GpuError::Missing(format!("format {fourcc:#010x}")))?;
        let slot = self
            .free
            .pop()
            .ok_or(GpuError::Exhausted("texture slots"))?;
        let img = match Image::new(
            gpu,
            width.max(1),
            height.max(1),
            1,
            false,
            format,
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            Owner::WindowCopies,
        ) {
            Ok(i) => i,
            Err(e) => {
                self.free.push(slot);
                return Err(e);
            }
        };
        let (image, backing, view, counted) = img.into_parts();
        let view = if opaque {
            let dev = &self.shared.device;
            let one = vk::ComponentSwizzle::ONE;
            let identity = vk::ComponentSwizzle::IDENTITY;
            let info = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(format)
                .components(vk::ComponentMapping {
                    r: identity,
                    g: identity,
                    b: identity,
                    a: one,
                })
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });
            // SAFETY: the image is bound; the old view is unused and destroyed right after.
            match unsafe { dev.create_image_view(&info, None) } {
                Ok(v) => {
                    // SAFETY: the plain view was never written into a descriptor set.
                    unsafe { dev.destroy_image_view(view, None) };
                    v
                }
                Err(_) => view,
            }
        } else {
            view
        };
        Ok(self.place(
            slot,
            Texture {
                shared: self.shared.clone(),
                image,
                view,
                backing,
                kind: TexKind::Owned,
                size: [width, height],
                levels: 1,
                initialised: false,
                _counted: Some(counted),
            },
        ))
    }

    /// Drops texture `tex` once frame `last_submitted` (the newest that may sample it) has
    /// completed. Its index may be reused at once: frames in flight keep the set they were
    /// recorded with, which names the old texture, and the next frame gets a fresh set.
    pub fn drop_texture(&mut self, tex: u32, last_submitted: u64) {
        if tex == 0 {
            return;
        }
        if let Some(t) = self.slots.get_mut(tex as usize).and_then(Option::take) {
            self.retired.push((last_submitted, t));
            self.free.push(tex);
            self.changed = true;
        }
    }

    /// Every frame up to `completed` has finished: retired textures go.
    pub fn reclaim(&mut self, completed: u64) {
        self.retired.retain(|(serial, _)| *serial > completed);
    }

    pub fn live(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }
}

/// Host memory a worker fills and a frame's copy command reads (02d §9.2: "a worker copies the
/// damaged rows from the pool mapping into mapped staging"). Exclusive by ownership: the Stage
/// moves it to the worker and back, and hands it out again only after the frame that copied
/// out of it has completed.
pub struct UploadBuffer {
    buffer: Buffer,
    base: NonNull<u8>,
    len: usize,
}

impl std::fmt::Debug for UploadBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadBuffer")
            .field("len", &self.len)
            .finish()
    }
}

// SAFETY: the mapping belongs to this value alone (see the type's comment); moving it to another
// thread moves the only access path with it.
unsafe impl Send for UploadBuffer {}

impl UploadBuffer {
    /// A mapped buffer of `len` bytes, counted in the ledger under `owner` (pictures' or windows'
    /// uploads).
    pub fn new(gpu: &Gpu, len: usize, owner: Owner) -> GpuResult<UploadBuffer> {
        let buffer = Buffer::with_owner(
            gpu,
            len.max(4) as u64,
            vk::BufferUsageFlags::TRANSFER_SRC,
            MemoryKind::HostWrite,
            owner,
        )?;
        let base = buffer
            .mapped()
            .ok_or(GpuError::Missing("a host-visible upload buffer".into()))?;
        Ok(UploadBuffer { buffer, base, len })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The whole mapping, for the owner to fill.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: the mapping is `len` bytes long and lives as long as `buffer`. `&mut self`
        // makes this the only access from the CPU; the GPU reads the buffer only in copy
        // commands recorded after the owner handed it back, and the Stage hands it out again
        // only after those frames have completed.
        unsafe { std::slice::from_raw_parts_mut(self.base.as_ptr(), self.len) }
    }

    pub(crate) fn handle(&self) -> vk::Buffer {
        self.buffer.handle
    }
}
