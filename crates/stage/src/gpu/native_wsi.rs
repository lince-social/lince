use super::{Gpu, GpuError, GpuResult, VkCtx};
use ash::vk;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;
use winit::window::Window;

pub struct NativeWindow {
    window: Arc<Window>,
    #[cfg(target_os = "macos")]
    layer: raw_window_metal::Layer,
    #[cfg(target_os = "windows")]
    hwnd: isize,
    #[cfg(target_os = "windows")]
    instance: isize,
}

impl std::fmt::Debug for NativeWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("NativeWindow")
            .field(&self.window.id())
            .finish()
    }
}

impl NativeWindow {
    pub fn new(window: Arc<Window>) -> GpuResult<Self> {
        match window
            .window_handle()
            .map_err(|e| GpuError::Platform(e.to_string()))?
            .as_raw()
        {
            #[cfg(target_os = "macos")]
            RawWindowHandle::AppKit(h) => {
                let layer = unsafe { raw_window_metal::Layer::from_ns_view(h.ns_view) };
                Ok(Self { window, layer })
            }
            #[cfg(target_os = "windows")]
            RawWindowHandle::Win32(h) => Ok(Self {
                window,
                hwnd: h.hwnd.get(),
                instance: h
                    .hinstance
                    .ok_or_else(|| GpuError::Platform("missing window instance".into()))?
                    .get(),
            }),
            _ => Err(GpuError::Platform("unexpected native window handle".into())),
        }
    }

    pub(crate) fn create_surface(&self, gpu: &Gpu) -> GpuResult<vk::SurfaceKHR> {
        let shared = &gpu.shared;
        #[cfg(target_os = "macos")]
        {
            let ext = ash::ext::metal_surface::Instance::new(&shared._entry, &shared.instance);
            let info =
                vk::MetalSurfaceCreateInfoEXT::default().layer(self.layer.as_ptr().as_ptr().cast());
            unsafe { ext.create_metal_surface(&info, None) }.ctx("vkCreateMetalSurfaceEXT")
        }
        #[cfg(target_os = "windows")]
        {
            let ext = ash::khr::win32_surface::Instance::new(&shared._entry, &shared.instance);
            let info = vk::Win32SurfaceCreateInfoKHR::default()
                .hwnd(self.hwnd)
                .hinstance(self.instance);
            unsafe { ext.create_win32_surface(&info, None) }.ctx("vkCreateWin32SurfaceKHR")
        }
    }
}
