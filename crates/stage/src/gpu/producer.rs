//! A synthetic program for tests and the proof: it renders into its own dmabufs, on its own
//! Vulkan device, and hands them over the way a Wayland client's driver does — a buffer
//! description with its DRM modifier and plane layout, and a sync file that signals when the
//! rendering has finished (explicit sync).
//!
//! It exercises the Stage's import path end to end on real hardware: modifiers, queue family
//! ownership transfers, readiness gating, release. Nothing in the Stage depends on it.

use super::{DeviceConfig, Gpu, GpuError, GpuResult, VkCtx};
use crate::surfaces::{DmabufDesc, DmabufPlane, drm_format};
use ash::vk;
use std::os::fd::{FromRawFd, OwnedFd};

const RANGE: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};
/// Side of the moving block a frame draws over its background, in texels.
pub const BLOCK: u32 = 64;

struct Slot {
    image: vk::Image,
    memory: vk::DeviceMemory,
    /// The exported dmabuf; descriptions get duplicates.
    fd: OwnedFd,
    offset: u32,
    stride: u32,
    cb: vk::CommandBuffer,
    fence: vk::Fence,
    /// Rendered at least once (later frames take it back from the foreign queue family).
    used: bool,
    /// The exported image's memory in the ledger (render's DR-66).
    _counted: super::ledger::Counted,
}

/// A program with `n` dmabufs of one size, rendering on its own device.
pub struct SyntheticProducer {
    gpu: Gpu,
    pool: vk::CommandPool,
    slots: Vec<Slot>,
    /// The block's texels (one colour), copied over the background.
    block: super::Buffer,
    pub width: u32,
    pub height: u32,
    pub modifier: u64,
    fence_fd: ash::khr::external_fence_fd::Device,
}

impl std::fmt::Debug for SyntheticProducer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyntheticProducer")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("modifier", &self.modifier)
            .field("buffers", &self.slots.len())
            .finish()
    }
}

impl SyntheticProducer {
    /// Creates the device and `n` exportable ARGB8888 images of `width × height`, with a
    /// single-plane modifier that the device can both write by transfers and import for sampling.
    pub fn new(width: u32, height: u32, n: usize) -> GpuResult<SyntheticProducer> {
        Self::create(width, height, n, false)
    }

    /// As [`SyntheticProducer::new`], for a capture client: the modifier also renders as a colour
    /// attachment (the Stage draws captures into it) and copies out ([`SyntheticProducer::read`]).
    pub fn for_capture(width: u32, height: u32, n: usize) -> GpuResult<SyntheticProducer> {
        Self::create(width, height, n, true)
    }

    fn create(width: u32, height: u32, n: usize, capture: bool) -> GpuResult<SyntheticProducer> {
        let gpu = Gpu::new(DeviceConfig {
            wsi: false,
            validation: false,
        })?;
        if !gpu.shared.info.dmabuf_import {
            return Err(GpuError::Missing("dmabuf export".into()));
        }
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let format = vk::Format::B8G8R8A8_UNORM;
        let mut wanted =
            vk::FormatFeatureFlags::TRANSFER_DST | vk::FormatFeatureFlags::SAMPLED_IMAGE;
        let mut usage = vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED;
        if capture {
            wanted |=
                vk::FormatFeatureFlags::TRANSFER_SRC | vk::FormatFeatureFlags::COLOR_ATTACHMENT;
            usage |= vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::COLOR_ATTACHMENT;
        }
        let verified = if capture {
            super::capture::verify_capture_formats(&shared)
        } else {
            super::textures::verify_formats(&shared)
        };
        let mods: Vec<u64> = verified
            .get(&drm_format::ARGB8888)
            .map(|v| {
                v.iter()
                    .filter(|m| m.planes == 1)
                    .map(|m| m.modifier)
                    .collect()
            })
            .unwrap_or_default();
        let mut list_props = vk::DrmFormatModifierPropertiesListEXT::default();
        let mut props = vk::FormatProperties2::default().push_next(&mut list_props);
        // SAFETY: plain query on this device's physical device.
        unsafe {
            shared
                .instance
                .get_physical_device_format_properties2(shared.pdev, format, &mut props)
        };
        let mut all = vec![
            vk::DrmFormatModifierPropertiesEXT::default();
            list_props.drm_format_modifier_count as usize
        ];
        let mut list_props = vk::DrmFormatModifierPropertiesListEXT::default()
            .drm_format_modifier_properties(&mut all);
        let mut props = vk::FormatProperties2::default().push_next(&mut list_props);
        // SAFETY: as above; `all` has room for every entry.
        unsafe {
            shared
                .instance
                .get_physical_device_format_properties2(shared.pdev, format, &mut props)
        };
        let usable: Vec<u64> = mods
            .into_iter()
            .filter(|m| {
                all.iter().any(|p| {
                    p.drm_format_modifier == *m
                        && p.drm_format_modifier_tiling_features.contains(wanted)
                })
            })
            .collect();
        if usable.is_empty() {
            return Err(GpuError::Missing(
                "a single-plane ARGB8888 modifier for export".into(),
            ));
        }

        let pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(shared.queue_family)
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        // SAFETY: valid create info; destroyed in Drop.
        let pool =
            unsafe { dev.create_command_pool(&pool_info, None) }.ctx("vkCreateCommandPool")?;
        let block = super::Buffer::with_owner(
            &gpu,
            (BLOCK * BLOCK * 4) as u64,
            vk::BufferUsageFlags::TRANSFER_SRC,
            super::memory::MemoryKind::HostWrite,
            super::ledger::Owner::ProofPrograms,
        )?;
        let fence_fd = ash::khr::external_fence_fd::Device::new(&shared.instance, dev);
        let mem_fd = ash::khr::external_memory_fd::Device::new(&shared.instance, dev);
        let drm = ash::ext::image_drm_format_modifier::Device::new(&shared.instance, dev);
        let mut this = SyntheticProducer {
            gpu: gpu.clone(),
            pool,
            slots: Vec::new(),
            block,
            width,
            height,
            modifier: 0,
            fence_fd,
        };
        for _ in 0..n {
            let mut list = vk::ImageDrmFormatModifierListCreateInfoEXT::default()
                .drm_format_modifiers(&usable);
            let mut external = vk::ExternalMemoryImageCreateInfo::default()
                .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(format)
                .extent(vk::Extent3D {
                    width,
                    height,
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
                .push_next(&mut list);
            // SAFETY: valid create info; the modifiers were listed by this device for this format.
            let image = unsafe { dev.create_image(&info, None) }.ctx("vkCreateImage (export)")?;
            // SAFETY: a live image of this device.
            let req = unsafe { dev.get_image_memory_requirements(image) };
            let ty = (0..shared.mem_props.memory_type_count)
                .find(|&i| {
                    req.memory_type_bits & (1 << i) != 0
                        && shared.mem_props.memory_types[i as usize]
                            .property_flags
                            .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
                })
                .or_else(|| (0..32).find(|&i| req.memory_type_bits & (1 << i) != 0))
                .ok_or(GpuError::Missing("memory for an exported image".into()))?;
            let mut export = vk::ExportMemoryAllocateInfo::default()
                .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
            let alloc = vk::MemoryAllocateInfo::default()
                .allocation_size(req.size)
                .memory_type_index(ty)
                .push_next(&mut export)
                .push_next(&mut dedicated);
            // SAFETY: valid allocate info for this device.
            let memory = match unsafe { dev.allocate_memory(&alloc, None) } {
                Ok(m) => m,
                Err(e) => {
                    // SAFETY: unused image.
                    unsafe { dev.destroy_image(image, None) };
                    return Err(GpuError::Vk(e, "vkAllocateMemory (export)"));
                }
            };
            // SAFETY: dedicated memory for this image.
            unsafe { dev.bind_image_memory(image, memory, 0) }.ctx("vkBindImageMemory (export)")?;
            let mut mod_props = vk::ImageDrmFormatModifierPropertiesEXT::default();
            // SAFETY: the image was created with DRM format modifier tiling.
            unsafe { drm.get_image_drm_format_modifier_properties(image, &mut mod_props) }
                .ctx("vkGetImageDrmFormatModifierPropertiesEXT")?;
            this.modifier = mod_props.drm_format_modifier;
            let sub = vk::ImageSubresource {
                aspect_mask: vk::ImageAspectFlags::MEMORY_PLANE_0_EXT,
                mip_level: 0,
                array_layer: 0,
            };
            // SAFETY: plane 0 of a DRM-modifier image.
            let layout = unsafe { dev.get_image_subresource_layout(image, sub) };
            let get = vk::MemoryGetFdInfoKHR::default()
                .memory(memory)
                .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            // SAFETY: the memory was allocated exportable as a dmabuf.
            let raw = unsafe { mem_fd.get_memory_fd(&get) }.ctx("vkGetMemoryFdKHR")?;
            // SAFETY: a fresh fd the call handed to us.
            let fd = unsafe { OwnedFd::from_raw_fd(raw) };
            let alloc_cb = vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1);
            // SAFETY: the pool is live.
            let cb = unsafe { dev.allocate_command_buffers(&alloc_cb) }
                .ctx("vkAllocateCommandBuffers")?[0];
            let mut exp = vk::ExportFenceCreateInfo::default()
                .handle_types(vk::ExternalFenceHandleTypeFlags::SYNC_FD);
            // SAFETY: valid create info; SYNC_FD export was verified at device selection.
            let fence = unsafe {
                dev.create_fence(&vk::FenceCreateInfo::default().push_next(&mut exp), None)
            }
            .ctx("vkCreateFence")?;
            this.slots.push(Slot {
                image,
                memory,
                fd,
                offset: layout.offset as u32,
                stride: layout.row_pitch as u32,
                cb,
                fence,
                used: false,
                _counted: super::ledger::Counted::new(
                    super::ledger::Owner::ProofPrograms,
                    req.size,
                ),
            });
        }
        Ok(this)
    }

    /// The description of buffer `i`, as linux-dmabuf hands it to the compositor.
    pub fn desc(&self, i: usize) -> GpuResult<DmabufDesc> {
        let s = self
            .slots
            .get(i)
            .ok_or(GpuError::Exhausted("producer buffers"))?;
        let fd =
            s.fd.try_clone()
                .map_err(|e| GpuError::Platform(format!("dup: {e}")))?;
        Ok(DmabufDesc {
            fourcc: drm_format::ARGB8888,
            width: self.width,
            height: self.height,
            modifier: self.modifier,
            y_inverted: false,
            planes: vec![DmabufPlane {
                fd,
                offset: s.offset,
                stride: s.stride,
            }],
        })
    }

    pub fn buffers(&self) -> usize {
        self.slots.len()
    }

    /// Renders buffer `i`: the background in `colour` (premultiplied, 0–1), a block of `block`
    /// colour at `at`, and `extra` further full clears to make the frame slower on the GPU.
    /// Returns the sync file that signals when the rendering has finished. The buffer must
    /// have been released by the compositor (or never committed).
    pub fn render(
        &mut self,
        i: usize,
        colour: [f32; 4],
        block: [f32; 4],
        at: [u32; 2],
        extra: u32,
    ) -> GpuResult<OwnedFd> {
        let shared = self.gpu.shared.clone();
        let dev = &shared.device;
        let family = shared.queue_family;
        if let Some(base) = self.block.mapped() {
            let px = [
                (block[2] * 255.0).round() as u8,
                (block[1] * 255.0).round() as u8,
                (block[0] * 255.0).round() as u8,
                (block[3] * 255.0).round() as u8,
            ];
            let n = (BLOCK * BLOCK) as usize;
            // SAFETY: the mapping is BLOCK² · 4 bytes; the previous copy out of it completed
            // (the compositor released the buffer it went into, after the frame that sampled it).
            let bytes = unsafe { std::slice::from_raw_parts_mut(base.as_ptr(), n * 4) };
            for c in bytes.as_chunks_mut::<4>().0 {
                *c = px;
            }
        }
        let Some(s) = self.slots.get_mut(i) else {
            return Err(GpuError::Exhausted("producer buffers"));
        };
        let cb = s.cb;
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        let old = if s.used {
            vk::ImageLayout::GENERAL
        } else {
            vk::ImageLayout::UNDEFINED
        };
        let src_family = if s.used {
            vk::QUEUE_FAMILY_FOREIGN_EXT
        } else {
            vk::QUEUE_FAMILY_IGNORED
        };
        let dst_family = if s.used {
            family
        } else {
            vk::QUEUE_FAMILY_IGNORED
        };
        let acquire = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::NONE)
            .dst_stage_mask(vk::PipelineStageFlags2::CLEAR | vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(old)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(src_family)
            .dst_queue_family_index(dst_family)
            .image(s.image)
            .subresource_range(RANGE)];
        let between = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::CLEAR)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::CLEAR | vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
        let release = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::CLEAR | vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::NONE)
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_queue_family_index(family)
            .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
            .image(s.image)
            .subresource_range(RANGE)];
        let clear = vk::ClearColorValue { float32: colour };
        let bx = at[0].min(self.width.saturating_sub(BLOCK));
        let by = at[1].min(self.height.saturating_sub(BLOCK));
        let region = [vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_offset(vk::Offset3D {
                x: bx as i32,
                y: by as i32,
                z: 0,
            })
            .image_extent(vk::Extent3D {
                width: BLOCK.min(self.width),
                height: BLOCK.min(self.height),
                depth: 1,
            })];
        // SAFETY: the command buffer's previous submission completed (its buffer was released
        // after the compositor sampled it, which was after this device's fence signalled), so it
        // may be reset; every handle recorded is alive; the image is ours between acquire and
        // release.
        unsafe {
            dev.begin_command_buffer(cb, &begin)
                .ctx("vkBeginCommandBuffer")?;
            dev.cmd_pipeline_barrier2(
                cb,
                &vk::DependencyInfo::default().image_memory_barriers(&acquire),
            );
            for _ in 0..=extra {
                dev.cmd_clear_color_image(
                    cb,
                    s.image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &clear,
                    &[RANGE],
                );
                dev.cmd_pipeline_barrier2(
                    cb,
                    &vk::DependencyInfo::default().memory_barriers(&between),
                );
            }
            dev.cmd_copy_buffer_to_image(
                cb,
                self.block.handle,
                s.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &region,
            );
            dev.cmd_pipeline_barrier2(
                cb,
                &vk::DependencyInfo::default().image_memory_barriers(&release),
            );
            dev.end_command_buffer(cb).ctx("vkEndCommandBuffer")?;
        }
        let cbs = [vk::CommandBufferSubmitInfo::default().command_buffer(cb)];
        let submit = [vk::SubmitInfo2::default().command_buffer_infos(&cbs)];
        {
            let q = shared.queue.lock().unwrap_or_else(|p| p.into_inner());
            // SAFETY: the queue lock is held; the fence is unsignalled (exporting it last time
            // reset it, and it was never submitted before otherwise).
            unsafe { dev.queue_submit2(*q, &submit, s.fence) }.ctx("vkQueueSubmit2")?;
        }
        s.used = true;
        let get = vk::FenceGetFdInfoKHR::default()
            .fence(s.fence)
            .handle_type(vk::ExternalFenceHandleTypeFlags::SYNC_FD);
        // SAFETY: the fence has a pending signal operation, which SYNC_FD export requires.
        let raw = unsafe { self.fence_fd.get_fence_fd(&get) }.ctx("vkGetFenceFdKHR")?;
        if raw < 0 {
            return rustix::event::eventfd(1, rustix::event::EventfdFlags::CLOEXEC)
                .map_err(|e| GpuError::Platform(format!("eventfd: {e}")));
        }
        // SAFETY: a fresh sync file the call handed to us.
        Ok(unsafe { OwnedFd::from_raw_fd(raw) })
    }
}

impl SyntheticProducer {
    /// Reads buffer `i` back as tightly packed BGRA8 rows, after another device wrote it (a
    /// capture): takes it from the foreign queue family, copies it out, gives it back, and waits.
    /// Test path; only for a producer made with [`SyntheticProducer::for_capture`].
    pub fn read(&mut self, i: usize) -> GpuResult<Vec<u8>> {
        let shared = self.gpu.shared.clone();
        let dev = &shared.device;
        let family = shared.queue_family;
        let (w, h) = (self.width, self.height);
        let buffer = super::Buffer::with_owner(
            &self.gpu,
            w as u64 * h as u64 * 4,
            vk::BufferUsageFlags::TRANSFER_DST,
            super::memory::MemoryKind::HostRead,
            super::ledger::Owner::ProofPrograms,
        )?;
        let Some(s) = self.slots.get_mut(i) else {
            return Err(GpuError::Exhausted("producer buffers"));
        };
        let acquire = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::NONE)
            .dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
            .old_layout(vk::ImageLayout::GENERAL)
            .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
            .dst_queue_family_index(family)
            .image(s.image)
            .subresource_range(RANGE)];
        let release = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_READ)
            .dst_stage_mask(vk::PipelineStageFlags2::NONE)
            .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_queue_family_index(family)
            .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
            .image(s.image)
            .subresource_range(RANGE)];
        let region = [vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_extent(vk::Extent3D {
                width: w,
                height: h,
                depth: 1,
            })];
        let cb = s.cb;
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: the slot's command buffer is idle (this test path waits for every submission);
        // the image was written and released by the other device before this call; the buffer
        // holds w × h × 4 bytes.
        unsafe {
            dev.begin_command_buffer(cb, &begin)
                .ctx("vkBeginCommandBuffer")?;
            dev.cmd_pipeline_barrier2(
                cb,
                &vk::DependencyInfo::default().image_memory_barriers(&acquire),
            );
            dev.cmd_copy_image_to_buffer(
                cb,
                s.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                buffer.handle,
                &region,
            );
            dev.cmd_pipeline_barrier2(
                cb,
                &vk::DependencyInfo::default().image_memory_barriers(&release),
            );
            dev.end_command_buffer(cb).ctx("vkEndCommandBuffer")?;
            let cbs = [vk::CommandBufferSubmitInfo::default().command_buffer(cb)];
            let submit = [vk::SubmitInfo2::default().command_buffer_infos(&cbs)];
            let q = shared.queue.lock().unwrap_or_else(|p| p.into_inner());
            dev.queue_submit2(*q, &submit, vk::Fence::null())
                .ctx("vkQueueSubmit2")?;
            dev.queue_wait_idle(*q).ctx("vkQueueWaitIdle")?;
        }
        s.used = true;
        let mut out = vec![0u8; (w * h * 4) as usize];
        buffer.read_into(0, &mut out)?;
        Ok(out)
    }
}

impl Drop for SyntheticProducer {
    fn drop(&mut self) {
        let _ = self.gpu.wait_idle();
        // SAFETY: the queue is idle; nothing of this producer is in use on its device. The
        // compositor's imports hold their own references to the buffers.
        unsafe {
            let dev = &self.gpu.shared.device;
            for s in &self.slots {
                dev.destroy_fence(s.fence, None);
                dev.destroy_image(s.image, None);
                dev.free_memory(s.memory, None);
            }
            dev.destroy_command_pool(self.pool, None);
        }
    }
}
