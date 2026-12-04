//! Swapchain of a nested-host window, and the present thread that owns it (design: `02` §4
//! "Ordinary-window host: winit + Vulkan swapchain, present on a helper thread"; `02a` §1.1
//! thread table, "Present").
//!
//! Acquire and present can block inside the window system, so both happen on a helper thread
//! per window: the Stage never calls them. The Stage and the present thread exchange plain
//! messages through rings; the present thread hands the Stage the next acquired image as soon
//! as it has presented the previous one, so `Host::acquire` on the Stage is a ring pop.
//!
//! The one shared resource is the queue: Vulkan requires `vkQueuePresentKHR` and
//! `vkQueueSubmit` on one queue to be externally synchronised, so both take the queue mutex
//! for the duration of that one call (DECISIONS.md D-21). Present mode is MAILBOX when the
//! surface offers it — the Stage's clock paces frames, the swapchain must not — else FIFO.

use super::device::DeviceShared;
use super::frame::{AcquireWait, PresentWait};
use super::target::{TargetFormat, TargetImage};
use super::wsi::{SurfaceTap, WaylandWindow};
use super::{Gpu, GpuError, GpuResult, VkCtx};
use crate::geom::IRect;
use crate::sync::{Receiver, Sender, ThreadStats, Wake};
use crate::time::{Ns, now_ns};
use ash::vk;
use std::sync::Arc;

/// Preferred colour format of swapchain images: 8-bit, sRGB-encoded values.
const PREFERRED_FORMATS: [vk::Format; 2] = [vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM];

/// Stage → present thread.
#[derive(Debug)]
pub enum PresentCmd {
    /// Present image `index` as frame `serial`, after `wait` has been signalled.
    Present {
        index: u32,
        serial: u64,
        wait: PresentWait,
        damage: [IRect; 4],
        damage_count: u8,
    },
    /// The window has a new size: recreate the swapchain.
    Resize {
        width: u32,
        height: u32,
    },
    Stop,
}

/// Present thread → Stage.
#[derive(Debug, Clone, Copy)]
pub enum PresentEvt {
    /// The next image is acquired. `generation` changes when the swapchain is recreated.
    Acquired {
        target: TargetImage,
        wait: AcquireWait,
        generation: u32,
    },
    /// Frame `serial` was handed to the window system at `t`.
    Queued { serial: u64, t: Ns, ok: bool },
    /// The swapchain was recreated at this size; every image is new.
    Recreated {
        width: u32,
        height: u32,
        generation: u32,
    },
    /// The surface is gone or the device failed.
    Lost,
}

/// A swapchain with its image views and acquire semaphores. Owned by its present thread.
pub struct Swapchain {
    shared: Arc<DeviceShared>,
    window: WaylandWindow,
    surface: vk::SurfaceKHR,
    handle: vk::SwapchainKHR,
    format: vk::SurfaceFormatKHR,
    mode: vk::PresentModeKHR,
    extent: vk::Extent2D,
    images: Vec<vk::Image>,
    views: Vec<vk::ImageView>,
    /// Semaphore last used to acquire each image.
    image_sems: Vec<vk::Semaphore>,
    free_sems: Vec<vk::Semaphore>,
    generation: u32,
}

impl std::fmt::Debug for Swapchain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Swapchain")
            .field("extent", &self.extent)
            .field("format", &self.format.format)
            .field("mode", &self.mode)
            .field("images", &self.images.len())
            .finish()
    }
}

/// What a swapchain was created with, for reports.
#[derive(Clone, Debug)]
pub struct SwapchainInfo {
    pub width: u32,
    pub height: u32,
    pub images: u32,
    pub present_mode: String,
    pub format: TargetFormat,
}

impl Swapchain {
    /// Creates the surface and the swapchain of a window at the given size.
    pub fn new(gpu: &Gpu, window: WaylandWindow, width: u32, height: u32) -> GpuResult<Swapchain> {
        let shared = gpu.shared.clone();
        let (Some(surface_ext), Some(_)) =
            (shared.surface_ext.as_ref(), shared.swapchain_ext.as_ref())
        else {
            return Err(GpuError::Missing(
                "device created without window-system extensions".into(),
            ));
        };
        let surface = window.create_surface(gpu)?;
        // SAFETY: queries on a live surface and physical device of this instance.
        let (supported, formats, modes) = unsafe {
            (
                surface_ext.get_physical_device_surface_support(
                    shared.pdev,
                    shared.queue_family,
                    surface,
                ),
                surface_ext.get_physical_device_surface_formats(shared.pdev, surface),
                surface_ext.get_physical_device_surface_present_modes(shared.pdev, surface),
            )
        };
        let destroy_surface = |e: GpuError| {
            // SAFETY: no swapchain was created for the surface.
            unsafe { surface_ext.destroy_surface(surface, None) };
            e
        };
        if !matches!(supported, Ok(true)) {
            return Err(destroy_surface(GpuError::Missing(
                "presentation to this surface from the graphics queue".into(),
            )));
        }
        let formats = formats
            .ctx("vkGetPhysicalDeviceSurfaceFormatsKHR")
            .map_err(destroy_surface)?;
        let modes = modes
            .ctx("vkGetPhysicalDeviceSurfacePresentModesKHR")
            .map_err(destroy_surface)?;
        let Some(format) = PREFERRED_FORMATS.iter().find_map(|want| {
            formats
                .iter()
                .copied()
                .find(|f| f.format == *want && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR)
        }) else {
            return Err(destroy_surface(GpuError::Missing(
                "an 8-bit UNORM surface format".into(),
            )));
        };
        let mode = if modes.contains(&vk::PresentModeKHR::MAILBOX) {
            vk::PresentModeKHR::MAILBOX
        } else {
            vk::PresentModeKHR::FIFO
        };
        let mut this = Swapchain {
            shared,
            window,
            surface,
            handle: vk::SwapchainKHR::null(),
            format,
            mode,
            extent: vk::Extent2D { width, height },
            images: Vec::new(),
            views: Vec::new(),
            image_sems: Vec::new(),
            free_sems: Vec::new(),
            generation: 0,
        };
        this.create(width, height)?;
        Ok(this)
    }

    pub fn info(&self) -> SwapchainInfo {
        SwapchainInfo {
            width: self.extent.width,
            height: self.extent.height,
            images: self.images.len() as u32,
            present_mode: format!("{:?}", self.mode),
            format: TargetFormat(self.format.format),
        }
    }

    pub fn window(&self) -> &WaylandWindow {
        &self.window
    }

    /// (Re)creates the swapchain at a size. The previous swapchain's images must no longer be
    /// in use by any frame: the caller drains the queue first.
    fn create(&mut self, width: u32, height: u32) -> GpuResult<()> {
        let shared = self.shared.clone();
        let (Some(surface_ext), Some(sc_ext)) =
            (shared.surface_ext.as_ref(), shared.swapchain_ext.as_ref())
        else {
            return Err(GpuError::Missing("window-system extensions".into()));
        };
        // SAFETY: query on the live surface.
        let caps = unsafe {
            surface_ext.get_physical_device_surface_capabilities(shared.pdev, self.surface)
        }
        .ctx("vkGetPhysicalDeviceSurfaceCapabilitiesKHR")?;
        let extent = if caps.current_extent.width != u32::MAX {
            caps.current_extent
        } else {
            vk::Extent2D {
                width: width.clamp(
                    caps.min_image_extent.width.max(1),
                    caps.max_image_extent.width.max(1),
                ),
                height: height.clamp(
                    caps.min_image_extent.height.max(1),
                    caps.max_image_extent.height.max(1),
                ),
            }
        };
        let mut count = caps.min_image_count.max(3);
        if caps.max_image_count != 0 {
            count = count.min(caps.max_image_count);
        }
        let alpha = if caps
            .supported_composite_alpha
            .contains(vk::CompositeAlphaFlagsKHR::OPAQUE)
        {
            vk::CompositeAlphaFlagsKHR::OPAQUE
        } else {
            vk::CompositeAlphaFlagsKHR::INHERIT
        };
        let old = self.handle;
        let info = vk::SwapchainCreateInfoKHR::default()
            .surface(self.surface)
            .min_image_count(count)
            .image_format(self.format.format)
            .image_color_space(self.format.color_space)
            .image_extent(extent)
            .image_array_layers(1)
            .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
            .composite_alpha(alpha)
            .present_mode(self.mode)
            .clipped(true)
            .old_swapchain(old);
        // SAFETY: valid create info on a live surface; `old` is this object's previous
        // swapchain (or null), retired by this call and destroyed below.
        let handle = unsafe { sc_ext.create_swapchain(&info, None) }.ctx("vkCreateSwapchainKHR")?;
        self.destroy_images(old);
        self.handle = handle;
        self.extent = extent;
        self.generation += 1;
        // SAFETY: the swapchain is live.
        self.images =
            unsafe { sc_ext.get_swapchain_images(handle) }.ctx("vkGetSwapchainImagesKHR")?;
        for &image in &self.images {
            let view_info = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(self.format.format)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });
            // SAFETY: the image belongs to the live swapchain.
            let view = unsafe { shared.device.create_image_view(&view_info, None) }
                .ctx("vkCreateImageView")?;
            self.views.push(view);
        }
        while self.free_sems.len()
            + self
                .image_sems
                .iter()
                .filter(|s| **s != vk::Semaphore::null())
                .count()
            < self.images.len() + 1
        {
            // SAFETY: plain semaphore creation.
            let sem = unsafe {
                shared
                    .device
                    .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
            }
            .ctx("vkCreateSemaphore")?;
            self.free_sems.push(sem);
        }
        self.image_sems = vec![vk::Semaphore::null(); self.images.len()];
        Ok(())
    }

    /// Destroys the views of the current images and the swapchain `old`.
    fn destroy_images(&mut self, old: vk::SwapchainKHR) {
        self.shared.target_gone();
        for s in self.image_sems.drain(..) {
            if s != vk::Semaphore::null() {
                self.free_sems.push(s);
            }
        }
        // SAFETY: the caller drained the queue, so no frame uses these views or images.
        unsafe {
            for v in self.views.drain(..) {
                self.shared.device.destroy_image_view(v, None);
            }
            if old != vk::SwapchainKHR::null()
                && let Some(ext) = self.shared.swapchain_ext.as_ref()
            {
                ext.destroy_swapchain(old, None);
            }
        }
        self.images.clear();
    }

    /// Acquires the next image, waiting at most `timeout_ns`. `Ok(None)` on timeout.
    fn acquire(&mut self, timeout_ns: u64) -> GpuResult<Option<(TargetImage, AcquireWait)>> {
        let shared = self.shared.clone();
        let Some(ext) = shared.swapchain_ext.as_ref() else {
            return Err(GpuError::Missing("swapchain extension".into()));
        };
        let Some(sem) = self.free_sems.pop() else {
            return Err(GpuError::Exhausted("acquire semaphores"));
        };
        // SAFETY: the swapchain is live and used by this thread only; `sem` is unsignalled
        // (its last signal was consumed by the submit that rendered to its image).
        match unsafe { ext.acquire_next_image(self.handle, timeout_ns, sem, vk::Fence::null()) } {
            Ok((index, _suboptimal)) => {
                let i = index as usize;
                let prev = std::mem::replace(&mut self.image_sems[i], sem);
                if prev != vk::Semaphore::null() {
                    self.free_sems.push(prev);
                }
                let target = TargetImage {
                    image: self.images[i],
                    view: self.views[i],
                    format: self.format.format,
                    rest_layout: vk::ImageLayout::PRESENT_SRC_KHR,
                    width: self.extent.width,
                    height: self.extent.height,
                    age: 0,
                    index,
                    foreign: false,
                };
                Ok(Some((target, AcquireWait(sem))))
            }
            Err(vk::Result::TIMEOUT) | Err(vk::Result::NOT_READY) => {
                self.free_sems.push(sem);
                Ok(None)
            }
            Err(e) => {
                self.free_sems.push(sem);
                Err(GpuError::Vk(e, "vkAcquireNextImageKHR"))
            }
        }
    }

    /// Presents image `index`. Takes the queue lock for the one call.
    fn present(&mut self, index: u32, wait: PresentWait, damage: &[IRect]) -> GpuResult<()> {
        let shared = self.shared.clone();
        let Some(ext) = shared.swapchain_ext.as_ref() else {
            return Err(GpuError::Missing("swapchain extension".into()));
        };
        let waits = [wait.0];
        let swapchains = [self.handle];
        let indices = [index];
        let mut rects = [vk::RectLayerKHR::default(); 4];
        for (r, d) in rects.iter_mut().zip(damage) {
            *r = vk::RectLayerKHR {
                offset: vk::Offset2D {
                    x: d.x0.max(0),
                    y: d.y0.max(0),
                },
                extent: vk::Extent2D {
                    width: d.width() as u32,
                    height: d.height() as u32,
                },
                layer: 0,
            };
        }
        let regions = [vk::PresentRegionKHR::default().rectangles(&rects[..damage.len().min(4)])];
        let mut present_regions = vk::PresentRegionsKHR::default().regions(&regions);
        let mut info = vk::PresentInfoKHR::default()
            .wait_semaphores(&waits)
            .swapchains(&swapchains)
            .image_indices(&indices);
        if self.shared.info.incremental_present && !damage.is_empty() {
            info = info.push_next(&mut present_regions);
        }
        let queue = shared.queue.lock().unwrap_or_else(|p| p.into_inner());
        // SAFETY: the queue lock is held; the image was acquired from this swapchain and its
        // rendering signals `wait`; all arrays live until the call returns.
        match unsafe { ext.queue_present(*queue, &info) } {
            Ok(_suboptimal) => Ok(()),
            Err(e) => Err(GpuError::Vk(e, "vkQueuePresentKHR")),
        }
    }
}

impl Drop for Swapchain {
    fn drop(&mut self) {
        self.shared.wait_idle();
        let handle = self.handle;
        self.destroy_images(handle);
        // SAFETY: the queue is idle and the swapchain is destroyed, so nothing uses the
        // semaphores or the surface.
        unsafe {
            for s in self.free_sems.drain(..) {
                self.shared.device.destroy_semaphore(s, None);
            }
            if let Some(ext) = self.shared.surface_ext.as_ref() {
                ext.destroy_surface(self.surface, None);
            }
        }
    }
}

/// How long the present thread's acquisitions took (render's DR-59: a reader of the parent's
/// connection must not hold the WSI's own reads back).
#[derive(Debug, Default)]
pub struct AcquireStats {
    /// Each successful acquisition's time in µs, in order (at most a few minutes' worth).
    #[cfg(feature = "measure")]
    pub us: std::sync::Mutex<Vec<u32>>,
    /// Acquisitions that timed out (every image held by the window system).
    pub timeouts: std::sync::atomic::AtomicU64,
}

impl AcquireStats {
    /// Count, p50, p99 and max in µs (the times with the `measure` feature only).
    #[cfg(not(feature = "measure"))]
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({ "timeouts": self.timeouts.load(std::sync::atomic::Ordering::Relaxed) })
    }

    /// Count, p50, p99 and max in µs.
    #[cfg(feature = "measure")]
    pub fn summary(&self) -> serde_json::Value {
        let mut v = self.us.lock().map(|v| v.clone()).unwrap_or_default();
        v.sort_unstable();
        let q = |p: f64| {
            v.get(((v.len() as f64 - 1.0) * p).round().max(0.0) as usize)
                .copied()
                .unwrap_or(0)
        };
        serde_json::json!({ "count": v.len(), "p50_us": q(0.5), "p99_us": q(0.99), "max_us": v.last().copied().unwrap_or(0), "timeouts": self.timeouts.load(std::sync::atomic::Ordering::Relaxed) })
    }
}

/// The present thread's ends of its rings.
#[derive(Debug)]
pub struct PresentLinks {
    pub wake: Arc<Wake>,
    pub rx: Receiver<PresentCmd>,
    /// Its events, sent without a wake: `stage` wakes the Stage for those it waits for (DR-59).
    pub tx: Sender<PresentEvt>,
    /// The Stage's wake: fired for an acquired image only while the Stage awaits one (armed), for
    /// a refused frame, a new swapchain or a lost surface always.
    pub stage: Arc<Wake>,
    pub acquire: Arc<AcquireStats>,
}

/// Body of a present thread: owns the swapchain; presents what the Stage submits and keeps one
/// image acquired ahead.
pub fn present_thread(
    mut swapchain: Swapchain,
    tap: SurfaceTap,
    mut links: PresentLinks,
    stats: Arc<ThreadStats>,
) {
    stats.register();
    let mut have_image = false;
    let mut stop = false;
    while !stop {
        if !have_image {
            #[cfg(feature = "measure")]
            let t0 = now_ns();
            match swapchain.acquire(50_000_000) {
                Ok(Some((target, wait))) => {
                    #[cfg(feature = "measure")]
                    {
                        let us = (now_ns().saturating_sub(t0) / 1_000).min(u32::MAX as u64) as u32;
                        if let Ok(mut v) = links.acquire.us.lock()
                            && v.len() < 1 << 20
                        {
                            v.push(us);
                        }
                    }
                    links.tx.send(PresentEvt::Acquired {
                        target,
                        wait,
                        generation: swapchain.generation,
                    });
                    links.stage.notify();
                    have_image = true;
                }
                Ok(None) => {
                    links
                        .acquire
                        .timeouts
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                Err(_) => {
                    links.tx.send(PresentEvt::Lost);
                    links.stage.notify_always();
                    return;
                }
            }
        }
        links.wake.arm();
        if have_image && links.rx.is_empty() {
            std::thread::park();
            stats.woke();
        }
        links.wake.disarm();
        links.tx.flush();
        while let Some(cmd) = links.rx.recv() {
            match cmd {
                PresentCmd::Present {
                    index,
                    serial,
                    wait,
                    damage,
                    damage_count,
                } => {
                    tap.before_present(serial);
                    let ok = swapchain
                        .present(index, wait, &damage[..damage_count as usize])
                        .is_ok();
                    tap.flush();
                    if !ok {
                        links.tx.send(PresentEvt::Queued {
                            serial,
                            t: now_ns(),
                            ok,
                        });
                        links.stage.notify_always();
                    }
                    have_image = false;
                    stats.worked();
                }
                PresentCmd::Resize { width, height } => {
                    swapchain.shared.wait_idle();
                    match swapchain.create(width, height) {
                        Ok(()) => {
                            links.tx.send(PresentEvt::Recreated {
                                width: swapchain.extent.width,
                                height: swapchain.extent.height,
                                generation: swapchain.generation,
                            });
                            links.stage.notify_always();
                            have_image = false;
                        }
                        Err(_) => {
                            links.tx.send(PresentEvt::Lost);
                            links.stage.notify_always();
                            return;
                        }
                    }
                }
                PresentCmd::Stop => stop = true,
            }
        }
    }
}
