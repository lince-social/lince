//! Capture targets (design: `04c` C7 point 5, `05c` §12; the Compositor's DECISIONS.md C-01–C-03).
//!
//! A captured frame is a scene pass of its own, recorded after the output pass of the frame that
//! carries it, into one of two kinds of image:
//! - a capture client's **dmabuf**, imported once per buffer as a colour attachment and rendered
//!   into directly; every pass takes it from the foreign queue family and gives it back;
//! - for a **shared-memory** client, an image of the Stage's own whose pass ends with a copy into
//!   a mapped buffer; a worker writes the damaged rectangles into the client's pool once the
//!   frame has completed.
//!
//! Only the 8-bit RGB formats are capture targets; dmabuf modifiers are those that verified as
//! colour attachments at start-up.

use super::device::DeviceShared;
use super::memory::{Buffer, Image, MemoryKind};
use super::textures::{VerifiedModifier, import_dmabuf_image, make_dev, vk_format};
use super::{Gpu, GpuError, GpuResult};
use crate::surfaces::{DmabufDesc, DmabufFormats, ImportError, drm_format};
use ash::vk;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The DRM formats a capture may be written in.
pub const CAPTURE_FOURCCS: [u32; 4] = [
    drm_format::ARGB8888,
    drm_format::XRGB8888,
    drm_format::ABGR8888,
    drm_format::XBGR8888,
];

/// The Vulkan formats of capture passes: the scene pipelines exist for both (G6).
pub const CAPTURE_VK_FORMATS: [vk::Format; 2] =
    [vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM];

/// The Vulkan format a capture in `fourcc` is rendered in.
pub fn capture_format(fourcc: u32) -> Option<vk::Format> {
    CAPTURE_FOURCCS
        .contains(&fourcc)
        .then(|| vk_format(fourcc).map(|(f, _)| f))
        .flatten()
}

/// The formats and modifiers a capture client's dmabuf may have: those that import as colour
/// attachments on this device.
pub(crate) fn verify_capture_formats(
    shared: &DeviceShared,
) -> BTreeMap<u32, Vec<VerifiedModifier>> {
    let mut out = BTreeMap::new();
    if !shared.info.dmabuf_import {
        return out;
    }
    let inst = &shared.instance;
    for fourcc in CAPTURE_FOURCCS {
        let Some(format) = capture_format(fourcc) else {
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
                .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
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

/// A capture client's dmabuf, imported as a colour attachment.
pub struct DmabufTarget {
    shared: Arc<DeviceShared>,
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    format: vk::Format,
    size: [u32; 2],
    /// The import in the ledger (render's DR-66).
    _counted: super::ledger::Counted,
}

impl std::fmt::Debug for DmabufTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DmabufTarget")
            .field("format", &self.format)
            .field("size", &self.size)
            .finish()
    }
}

impl Drop for DmabufTarget {
    fn drop(&mut self) {
        // SAFETY: capture targets are dropped from the retire list once the last frame that wrote
        // them has completed, or after the queue has drained at shutdown.
        unsafe {
            self.shared.device.destroy_image_view(self.view, None);
            self.shared.device.destroy_image(self.image, None);
            self.shared.device.free_memory(self.memory, None);
        }
    }
}

/// An image of the Stage's own for a shared-memory capture, and the mapped buffer its pass is
/// copied into.
#[derive(Debug)]
pub struct OffscreenCapture {
    image: Image,
    readback: Buffer,
}

impl OffscreenCapture {
    pub fn new(
        gpu: &Gpu,
        width: u32,
        height: u32,
        format: vk::Format,
    ) -> GpuResult<OffscreenCapture> {
        let owner = super::ledger::Owner::Capture;
        let image = Image::new(
            gpu,
            width.max(1),
            height.max(1),
            1,
            false,
            format,
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            owner,
        )?;
        let readback = Buffer::with_owner(
            gpu,
            width.max(1) as u64 * height.max(1) as u64 * 4,
            vk::BufferUsageFlags::TRANSFER_DST,
            MemoryKind::HostRead,
            owner,
        )?;
        Ok(OffscreenCapture { image, readback })
    }

    pub fn size(&self) -> [u32; 2] {
        [self.image.width, self.image.height]
    }

    /// Copies the picture of the newest completed pass out of the mapped buffer: tightly packed
    /// rows of 4 bytes per pixel, in the capture's format. Only once the frame that recorded the
    /// pass has completed, and before another pass is recorded into this capture.
    pub fn read(&self, out: &mut [u8]) -> GpuResult<()> {
        self.readback.read_into(0, out)
    }
}

/// What a capture pass renders into.
#[derive(Debug)]
pub enum CaptureImage {
    Dmabuf(DmabufTarget),
    Offscreen(Arc<OffscreenCapture>),
    /// With no GPU: a buffer of this size that nothing is drawn into.
    Null([u32; 2]),
}

impl CaptureImage {
    pub fn size(&self) -> [u32; 2] {
        match self {
            CaptureImage::Dmabuf(d) => d.size,
            CaptureImage::Offscreen(o) => o.size(),
            CaptureImage::Null(size) => *size,
        }
    }

    pub(crate) fn handles(&self) -> (vk::Image, vk::ImageView, vk::Format) {
        match self {
            CaptureImage::Dmabuf(d) => (d.image, d.view, d.format),
            CaptureImage::Offscreen(o) => (o.image.handle, o.image.view, o.image.format),
            CaptureImage::Null(_) => (
                vk::Image::null(),
                vk::ImageView::null(),
                vk::Format::UNDEFINED,
            ),
        }
    }

    /// The mapped buffer a shared-memory capture's pass is copied into.
    pub(crate) fn readback(&self) -> Option<vk::Buffer> {
        match self {
            CaptureImage::Dmabuf(_) | CaptureImage::Null(_) => None,
            CaptureImage::Offscreen(o) => Some(o.readback.handle),
        }
    }
}

/// The capture clients' imported dmabufs and the formats they may have.
pub struct CaptureTargets {
    shared: Arc<DeviceShared>,
    mem_fd: Option<ash::khr::external_memory_fd::Device>,
    formats: BTreeMap<u32, Vec<VerifiedModifier>>,
}

impl std::fmt::Debug for CaptureTargets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CaptureTargets")
            .field("formats", &self.formats.len())
            .finish_non_exhaustive()
    }
}

impl CaptureTargets {
    pub fn new(gpu: &Gpu) -> CaptureTargets {
        let shared = gpu.shared.clone();
        let mem_fd = shared
            .info
            .dmabuf_import
            .then(|| ash::khr::external_memory_fd::Device::new(&shared.instance, &shared.device));
        let formats = verify_capture_formats(&shared);
        CaptureTargets {
            shared,
            mem_fd,
            formats,
        }
    }

    /// The dmabuf formats a capture client may hand in, as linux-dmabuf describes them.
    pub fn formats(&self) -> DmabufFormats {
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

    /// Imports a capture client's dmabuf as a colour attachment.
    pub fn import(&self, desc: &DmabufDesc) -> Result<DmabufTarget, ImportError> {
        let unsupported = ImportError::Unsupported {
            fourcc: desc.fourcc,
            modifier: desc.modifier,
        };
        let format = capture_format(desc.fourcc).ok_or(unsupported.clone())?;
        let verified = self
            .formats
            .get(&desc.fourcc)
            .and_then(|mods| mods.iter().find(|m| m.modifier == desc.modifier))
            .copied()
            .ok_or(unsupported.clone())?;
        let mem_fd = self.mem_fd.as_ref().ok_or(unsupported)?;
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
        let (image, memory, view, counted) = import_dmabuf_image(
            &self.shared,
            mem_fd,
            desc,
            format,
            false,
            vk::ImageUsageFlags::COLOR_ATTACHMENT,
        )
        .map_err(ImportError::Device)?;
        Ok(DmabufTarget {
            shared: self.shared.clone(),
            image,
            memory,
            view,
            format,
            size: [desc.width, desc.height],
            _counted: counted,
        })
    }
}

/// `GpuError` for a capture image that cannot be made.
pub fn capture_error(what: &str) -> GpuError {
    GpuError::Missing(format!("capture target: {what}"))
}
