//! Scan-out images for a physical-session host (KMS): images the Stage renders into and the
//! display scans out, exported as dmabufs for the primary plane's framebuffers (design: `04c`
//! C10, `02a` §1.1; this crate's DR-18).
//!
//! A scan-out image belongs to the display between frames: every frame takes it from the foreign
//! queue family before its output pass (discarding its contents when the target's age is 0) and
//! gives it back after, in `GENERAL`, as program buffers are handled (D-68). Its target is marked
//! `foreign`, which is how the frame knows.

use super::device::DeviceShared;
use super::target::{TargetFormat, TargetImage};
use super::{Gpu, GpuError, GpuResult, VkCtx};
use crate::surfaces::{DmabufDesc, DmabufPlane, drm_format};
use ash::vk;
use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::Arc;

/// The Vulkan format a scan-out buffer of `fourcc` is rendered in.
fn scanout_format(fourcc: u32) -> Option<vk::Format> {
    match fourcc {
        drm_format::XRGB8888 | drm_format::ARGB8888 => Some(vk::Format::B8G8R8A8_UNORM),
        _ => None,
    }
}

const USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw() | vk::ImageUsageFlags::TRANSFER_SRC.as_raw(),
);

impl Gpu {
    /// Of a primary plane's modifiers (`IN_FORMATS`), those this device can create as exportable
    /// colour attachments of `fourcc`, with their memory plane counts, best first: compressed
    /// (several planes) before tiled before linear.
    pub fn scanout_modifiers(&self, fourcc: u32, candidates: &[u64]) -> Vec<(u64, u32)> {
        let Some(format) = scanout_format(fourcc) else {
            return Vec::new();
        };
        let shared = &self.shared;
        if !shared.info.dmabuf_import {
            return Vec::new();
        }
        let inst = &shared.instance;
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
        let mut props = vk::FormatProperties2::default().push_next(&mut list);
        // SAFETY: plain query; the chain points at live locals.
        unsafe { inst.get_physical_device_format_properties2(shared.pdev, format, &mut props) };
        let mut mods = vec![
            vk::DrmFormatModifierPropertiesEXT::default();
            list.drm_format_modifier_count as usize
        ];
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default()
            .drm_format_modifier_properties(&mut mods);
        let mut props = vk::FormatProperties2::default().push_next(&mut list);
        // SAFETY: as above; `mods` has room for every entry.
        unsafe { inst.get_physical_device_format_properties2(shared.pdev, format, &mut props) };
        let mut out: Vec<(u64, u32)> = Vec::new();
        for m in &mods {
            if !candidates.contains(&m.drm_format_modifier)
                || !m
                    .drm_format_modifier_tiling_features
                    .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT)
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
                .usage(USAGE)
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
            let exportable = ext_props
                .external_memory_properties
                .external_memory_features
                .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE);
            if ok && exportable {
                out.push((m.drm_format_modifier, m.drm_format_modifier_plane_count));
            }
        }
        let rank = |m: &(u64, u32)| {
            if m.1 > 1 {
                0
            } else if m.0 != drm_format::MOD_LINEAR {
                1
            } else {
                2
            }
        };
        out.sort_by_key(rank);
        out
    }

    /// A scan-out image of `w × h` in `fourcc` (XRGB8888 or ARGB8888), with one of `modifiers`
    /// (the driver picks; `ScanoutImage::dmabuf` says which): DRM-modifier tiling, colour
    /// attachment and transfer source, dedicated memory exportable as a dmabuf.
    pub fn create_scanout_image(
        &self,
        w: u32,
        h: u32,
        fourcc: u32,
        modifiers: &[u64],
    ) -> GpuResult<ScanoutImage> {
        let format = scanout_format(fourcc)
            .ok_or(GpuError::Missing(format!("scan-out format {fourcc:#010x}")))?;
        if modifiers.is_empty() {
            return Err(GpuError::Missing("a scan-out modifier".into()));
        }
        let shared = self.shared.clone();
        let dev = &shared.device;
        let mut list =
            vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(modifiers);
        let mut external = vk::ExternalMemoryImageCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width: w,
                height: h,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(USAGE)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut external)
            .push_next(&mut list);
        // SAFETY: valid create info; the modifiers are the caller's (from `scanout_modifiers`);
        // destroyed on the error paths below and in Drop.
        let image = unsafe { dev.create_image(&info, None) }.ctx("vkCreateImage (scan-out)")?;
        let mut img = ScanoutImage {
            shared: shared.clone(),
            image,
            memory: vk::DeviceMemory::null(),
            view: vk::ImageView::null(),
            format,
            fourcc,
            size: [w, h],
            modifier: 0,
            planes: 0,
            _counted: None,
        };
        // SAFETY: a live image of this device.
        let req = unsafe { dev.get_image_memory_requirements(image) };
        let ty = (0..shared.mem_props.memory_type_count)
            .find(|&i| {
                req.memory_type_bits & (1 << i) != 0
                    && shared.mem_props.memory_types[i as usize]
                        .property_flags
                        .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
            })
            .ok_or(GpuError::Missing("memory for a scan-out image".into()))?;
        let mut export = vk::ExportMemoryAllocateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(req.size)
            .memory_type_index(ty)
            .push_next(&mut export)
            .push_next(&mut dedicated);
        // SAFETY: valid allocate info; freed in Drop.
        img.memory =
            unsafe { dev.allocate_memory(&alloc, None) }.ctx("vkAllocateMemory (scan-out)")?;
        img._counted = Some(super::ledger::Counted::new(
            super::ledger::Owner::Scanout,
            req.size,
        ));
        // SAFETY: dedicated memory for this image.
        unsafe { dev.bind_image_memory(image, img.memory, 0) }
            .ctx("vkBindImageMemory (scan-out)")?;
        let drm = ash::ext::image_drm_format_modifier::Device::new(&shared.instance, dev);
        let mut mod_props = vk::ImageDrmFormatModifierPropertiesEXT::default();
        // SAFETY: the image was created with DRM format modifier tiling.
        unsafe { drm.get_image_drm_format_modifier_properties(image, &mut mod_props) }
            .ctx("vkGetImageDrmFormatModifierPropertiesEXT")?;
        img.modifier = mod_props.drm_format_modifier;
        img.planes = self
            .scanout_modifiers(fourcc, &[img.modifier])
            .first()
            .map_or(1, |m| m.1);
        let vi = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(format)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        // SAFETY: the image is bound; the range is inside it.
        img.view =
            unsafe { dev.create_image_view(&vi, None) }.ctx("vkCreateImageView (scan-out)")?;
        Ok(img)
    }
}

/// An image the Stage renders into and the display scans out.
pub struct ScanoutImage {
    shared: Arc<DeviceShared>,
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    format: vk::Format,
    fourcc: u32,
    size: [u32; 2],
    modifier: u64,
    planes: u32,
    /// The memory in the ledger (render's DR-66), once allocated.
    _counted: Option<super::ledger::Counted>,
}

impl std::fmt::Debug for ScanoutImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScanoutImage")
            .field("size", &self.size)
            .field("modifier", &format_args!("{:#x}", self.modifier))
            .field("planes", &self.planes)
            .finish()
    }
}

impl Drop for ScanoutImage {
    fn drop(&mut self) {
        self.shared.target_gone();
        // SAFETY: the host drops a scan-out image once no frame renders into it and the display
        // no longer scans it out.
        unsafe {
            let dev = &self.shared.device;
            if self.view != vk::ImageView::null() {
                dev.destroy_image_view(self.view, None);
            }
            dev.destroy_image(self.image, None);
            if self.memory != vk::DeviceMemory::null() {
                dev.free_memory(self.memory, None);
            }
        }
    }
}

impl ScanoutImage {
    /// The buffer as a framebuffer is made of it: the chosen modifier and one plane per memory
    /// plane (2–3 for compressed modifiers), each with a duplicate of the one dmabuf.
    pub fn dmabuf(&self) -> GpuResult<DmabufDesc> {
        let dev = &self.shared.device;
        let mem_fd = ash::khr::external_memory_fd::Device::new(&self.shared.instance, dev);
        let get = vk::MemoryGetFdInfoKHR::default()
            .memory(self.memory)
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        // SAFETY: the memory was allocated exportable as a dmabuf.
        let raw = unsafe { mem_fd.get_memory_fd(&get) }.ctx("vkGetMemoryFdKHR (scan-out)")?;
        // SAFETY: a fresh descriptor the call handed to us.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let aspects = [
            vk::ImageAspectFlags::MEMORY_PLANE_0_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_1_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_2_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_3_EXT,
        ];
        let mut planes = Vec::new();
        for &aspect in aspects.iter().take(self.planes.clamp(1, 4) as usize) {
            // SAFETY: a plane of a DRM-modifier image within its memory plane count.
            let layout = unsafe {
                dev.get_image_subresource_layout(
                    self.image,
                    vk::ImageSubresource {
                        aspect_mask: aspect,
                        mip_level: 0,
                        array_layer: 0,
                    },
                )
            };
            let fd = fd
                .try_clone()
                .map_err(|e| GpuError::Platform(format!("dup: {e}")))?;
            planes.push(DmabufPlane {
                fd,
                offset: layout.offset as u32,
                stride: layout.row_pitch as u32,
            });
        }
        Ok(DmabufDesc {
            fourcc: self.fourcc,
            width: self.size[0],
            height: self.size[1],
            modifier: self.modifier,
            y_inverted: false,
            planes,
        })
    }

    /// The image as a frame's target: `index` the host's buffer index, `age` frames since it last
    /// held a complete frame (0: its contents are discarded).
    pub fn target(&self, index: u32, age: u8) -> TargetImage {
        TargetImage {
            image: self.image,
            view: self.view,
            format: self.format,
            rest_layout: vk::ImageLayout::GENERAL,
            width: self.size[0],
            height: self.size[1],
            age,
            index,
            foreign: true,
        }
    }

    /// The colour format the pipelines need for it (a host's `target_formats`).
    pub fn format(&self) -> TargetFormat {
        TargetFormat(self.format)
    }

    pub fn modifier(&self) -> u64 {
        self.modifier
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }
}
