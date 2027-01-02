use super::{GpuError, GpuResult, VkCtx};
use ash::vk;
use serde::Serialize;
use std::ffi::CStr;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceConfig {
    pub wsi: bool,
    pub validation: bool,
    pub world_msaa: Option<u8>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceInfo {
    pub name: String,
    pub device_type: String,
    pub api_version: String,
    pub driver_version: u32,
    pub vendor_id: u32,
    pub device_id: u32,
    pub world_msaa_samples: u32,
    pub timestamp_period_ns: f32,
    pub timestamp_valid_bits: u32,
    pub max_draw_indirect_count: u32,
    pub max_per_stage_descriptor_storage_buffers: u32,
    pub max_storage_buffer_range: u32,
    pub min_uniform_buffer_offset_alignment: u64,
    pub max_push_constants_size: u32,
    pub max_image_dimension_2d: u32,
    pub max_per_stage_descriptor_sampled_images: u32,
    pub incremental_present: bool,
    pub validation: bool,
    pub memory_types: Vec<String>,
    pub pipeline_statistics: bool,
    pub dmabuf_import: bool,
    pub sampled_image_non_uniform: bool,
    #[cfg(not(target_os = "linux"))]
    pub update_after_bind_pool: bool,
    pub timeline_export: bool,
    pub drm_primary: Option<(i64, i64)>,
    pub drm_render: Option<(i64, i64)>,
    pub global_priority: bool,
    pub queue_priority: String,
    pub driver_loading: String,
    pub pipeline_cache_uuid: [u8; 16],
    pub host_image_copy: bool,
}

impl DeviceInfo {
    pub fn none() -> DeviceInfo {
        DeviceInfo {
            name: "none (null host)".into(),
            device_type: "none".into(),
            api_version: String::new(),
            driver_version: 0,
            vendor_id: 0,
            device_id: 0,
            world_msaa_samples: 1,
            timestamp_period_ns: 0.0,
            timestamp_valid_bits: 0,
            max_draw_indirect_count: 0,
            max_per_stage_descriptor_storage_buffers: 0,
            max_storage_buffer_range: 0,
            min_uniform_buffer_offset_alignment: 0,
            max_push_constants_size: 0,
            max_image_dimension_2d: 0,
            max_per_stage_descriptor_sampled_images: 0,
            incremental_present: false,
            validation: false,
            memory_types: Vec::new(),
            pipeline_statistics: false,
            dmabuf_import: false,
            sampled_image_non_uniform: false,
            #[cfg(not(target_os = "linux"))]
            update_after_bind_pool: false,
            timeline_export: false,
            drm_primary: None,
            drm_render: None,
            global_priority: false,
            queue_priority: "none".into(),
            driver_loading: "none".into(),
            pipeline_cache_uuid: [0; 16],
            host_image_copy: false,
        }
    }
}

pub struct DeviceShared {
    pub(crate) _entry: ash::Entry,
    pub(crate) instance: ash::Instance,
    pub(crate) pdev: vk::PhysicalDevice,
    pub(crate) device: ash::Device,
    pub(crate) queue: Mutex<vk::Queue>,
    pub(crate) queue_family: u32,
    pub(crate) mem_props: vk::PhysicalDeviceMemoryProperties,
    pub(super) world_samples: vk::SampleCountFlags,
    pub(super) automatic_msaa: bool,
    pub(super) world_depth_resolve: vk::ResolveModeFlags,
    pub(super) world_scratch: Mutex<std::sync::Weak<super::world::WorldScratch>>,
    #[cfg(target_os = "linux")]
    pub(crate) fence_fd: ash::khr::external_fence_fd::Device,
    #[cfg(target_os = "linux")]
    pub(crate) semaphore_fd: Option<ash::khr::external_semaphore_fd::Device>,
    pub(crate) host_copy: Option<ash::ext::host_image_copy::Device>,
    pub(crate) surface_ext: Option<ash::khr::surface::Instance>,
    #[cfg(target_os = "linux")]
    pub(crate) wayland_ext: Option<ash::khr::wayland_surface::Instance>,
    pub(crate) swapchain_ext: Option<ash::khr::swapchain::Device>,
    pub info: DeviceInfo,
    pub(crate) targets_gone: std::sync::atomic::AtomicU64,
    pub(crate) _drivers: Option<super::loader::DirectDrivers>,
    pub(crate) heaps: Mutex<super::heap::Heaps>,
}

impl std::fmt::Debug for DeviceShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceShared")
            .field("name", &self.info.name)
            .finish_non_exhaustive()
    }
}

impl DeviceShared {
    pub(crate) fn target_gone(&self) {
        self.targets_gone
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn release(&self, backing: super::memory::Backing) {
        match backing {
            super::memory::Backing::Own(memory) => {
                // SAFETY: the memory's object is destroyed and no submitted frame uses it.
                unsafe { self.device.free_memory(memory, None) };
            }
            super::memory::Backing::Shared(slot) => self
                .heaps
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .free(&self.device, slot),
            super::memory::Backing::None => {}
        }
    }

    pub(crate) fn wait_idle(&self) {
        let _q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        // SAFETY: the queue lock is held, so no other thread uses the queue during the wait.
        unsafe {
            let _ = self.device.device_wait_idle();
        }
    }
}

impl Drop for DeviceShared {
    fn drop(&mut self) {
        // SAFETY: this is the last reference, so no other thread holds the device, and every
        // object created from it has been destroyed by its owner (each owner holds an Arc to
        // this value). Waiting for idle first makes destruction valid even after a failed frame.
        unsafe {
            let _ = self.device.device_wait_idle();
            self.heaps
                .get_mut()
                .unwrap_or_else(|p| p.into_inner())
                .destroy(&self.device);
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Gpu {
    pub(crate) shared: Arc<DeviceShared>,
}

fn cstr_to_string(c: Result<&CStr, core::ffi::FromBytesUntilNulError>) -> String {
    c.map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Gpu {
    pub fn new(cfg: DeviceConfig) -> GpuResult<Gpu> {
        Self::new_on_node(cfg, None)
    }

    pub fn new_on_node(cfg: DeviceConfig, drm_node: Option<(i64, i64)>) -> GpuResult<Gpu> {
        #[cfg(feature = "measure")]
        super::ledger::report_from_env();
        // SAFETY: loading the system Vulkan loader runs its initialisers; nothing else in the
        // process has a conflicting loader instance.
        let entry = unsafe { ash::Entry::load() }
            .map_err(|e| GpuError::Platform(format!("Vulkan loader: {e}")))?;
        // SAFETY: a plain query on a loaded entry; the loader answers it without drivers.
        let loader_version = unsafe { entry.try_enumerate_instance_version() }
            .ok()
            .flatten()
            .unwrap_or(vk::API_VERSION_1_0);
        let has_direct = loader_version >= vk::make_api_version(0, 1, 3, 235);
        match super::loader::choose(drm_node, has_direct) {
            #[cfg(target_os = "linux")]
            super::loader::Choice::Direct(drivers) => {
                let names = drivers
                    .paths
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                match Self::create(entry.clone(), cfg, drm_node, Some(drivers), String::new()) {
                    Ok(gpu) => Ok(gpu),
                    Err(e) => Self::create(
                        entry,
                        cfg,
                        drm_node,
                        None,
                        format!("{names} gave no device: {e}"),
                    ),
                }
            }
            super::loader::Choice::Loader(why) => Self::create(entry, cfg, drm_node, None, why),
        }
    }

    fn create(
        entry: ash::Entry,
        cfg: DeviceConfig,
        drm_node: Option<(i64, i64)>,
        direct: Option<super::loader::DirectDrivers>,
        why_loader: String,
    ) -> GpuResult<Gpu> {
        let app = vk::ApplicationInfo::default()
            .application_name(c"lince-stage")
            .application_version(1)
            .engine_name(c"lince-stage")
            .api_version(vk::API_VERSION_1_3);

        let mut inst_exts: Vec<*const i8> = Vec::new();
        if cfg.wsi {
            inst_exts.push(ash::khr::surface::NAME.as_ptr());
            #[cfg(target_os = "linux")]
            inst_exts.push(ash::khr::wayland_surface::NAME.as_ptr());
        }
        #[cfg(target_os = "macos")]
        {
            inst_exts.push(ash::khr::portability_enumeration::NAME.as_ptr());
            if cfg.wsi {
                inst_exts.push(ash::ext::metal_surface::NAME.as_ptr());
            }
        }
        #[cfg(target_os = "windows")]
        if cfg.wsi {
            inst_exts.push(ash::khr::win32_surface::NAME.as_ptr());
        }
        let validation_layer = c"VK_LAYER_KHRONOS_validation";
        let mut layers: Vec<*const i8> = Vec::new();
        let mut validation = false;
        if cfg.validation {
            // SAFETY: plain enumeration call on a loaded entry.
            let available =
                unsafe { entry.enumerate_instance_layer_properties() }.unwrap_or_default();
            if available
                .iter()
                .any(|l| l.layer_name_as_c_str().ok() == Some(validation_layer))
            {
                layers.push(validation_layer.as_ptr());
                validation = true;
            }
        }
        let infos: Vec<vk::DirectDriverLoadingInfoLUNARG> =
            direct.as_ref().map_or_else(Vec::new, |d| {
                d.entries
                    .iter()
                    .map(|&f| {
                        vk::DirectDriverLoadingInfoLUNARG::default()
                            .pfn_get_instance_proc_addr(Some(f))
                    })
                    .collect()
            });
        let mut list = vk::DirectDriverLoadingListLUNARG::default()
            .mode(vk::DirectDriverLoadingModeLUNARG::EXCLUSIVE)
            .drivers(&infos);
        if direct.is_some() {
            inst_exts.push(ash::lunarg::direct_driver_loading::NAME.as_ptr());
        }
        let mut inst_info = vk::InstanceCreateInfo::default()
            .application_info(&app)
            .enabled_extension_names(&inst_exts)
            .enabled_layer_names(&layers);
        #[cfg(target_os = "macos")]
        {
            inst_info = inst_info.flags(vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR);
        }
        if direct.is_some() {
            inst_info = inst_info.push_next(&mut list);
        }
        // SAFETY: `inst_info` and everything it points to live until the call returns; the
        // direct drivers' libraries stay loaded as long as the instance (`DeviceShared`).
        let instance =
            unsafe { entry.create_instance(&inst_info, None) }.ctx("vkCreateInstance")?;

        let picked = match pick_device(&instance, cfg, drm_node) {
            Ok(p) => p,
            Err(e) => {
                // SAFETY: nothing was created from the instance yet.
                unsafe { instance.destroy_instance(None) };
                return Err(e);
            }
        };

        #[cfg(target_os = "linux")]
        let mut dev_exts: Vec<*const i8> = vec![ash::khr::external_fence_fd::NAME.as_ptr()];
        #[cfg(not(target_os = "linux"))]
        let mut dev_exts = Vec::new();
        #[cfg(target_os = "macos")]
        if picked.portability {
            dev_exts.push(ash::khr::portability_subset::NAME.as_ptr());
        }
        if picked.info.dmabuf_import {
            for n in DMABUF_EXTENSIONS {
                dev_exts.push(n.as_ptr());
            }
        }
        if picked.info.timeline_export {
            dev_exts.push(ash::khr::external_semaphore_fd::NAME.as_ptr());
        }
        if picked.info.host_image_copy {
            dev_exts.push(ash::ext::host_image_copy::NAME.as_ptr());
        }
        if cfg.wsi {
            dev_exts.push(ash::khr::swapchain::NAME.as_ptr());
            if picked.incremental_present {
                dev_exts.push(ash::khr::incremental_present::NAME.as_ptr());
            }
        }
        let f10 = vk::PhysicalDeviceFeatures::default()
            .multi_draw_indirect(true)
            .draw_indirect_first_instance(true)
            .shader_storage_buffer_array_dynamic_indexing(true)
            .shader_sampled_image_array_dynamic_indexing(picked.info.sampled_image_non_uniform)
            .pipeline_statistics_query(picked.info.pipeline_statistics);
        let f12 = vk::PhysicalDeviceVulkan12Features::default()
            .shader_storage_buffer_array_non_uniform_indexing(true)
            .shader_sampled_image_array_non_uniform_indexing(picked.info.sampled_image_non_uniform)
            .runtime_descriptor_array(picked.info.sampled_image_non_uniform)
            .timeline_semaphore(picked.info.timeline_export || cfg!(not(target_os = "linux")));
        #[cfg(not(target_os = "linux"))]
        let f12 = if picked.info.update_after_bind_pool {
            f12.descriptor_indexing(true)
                .descriptor_binding_storage_buffer_update_after_bind(true)
                .descriptor_binding_sampled_image_update_after_bind(true)
        } else {
            f12
        };
        let f13 = vk::PhysicalDeviceVulkan13Features::default()
            .dynamic_rendering(true)
            .synchronization2(true);
        let prio = [1.0f32];
        let khr = picked.info.queue_priority == "khr";
        let mut ladder: Vec<(Option<vk::QueueGlobalPriorityKHR>, &str)> = Vec::new();
        if picked.info.global_priority {
            ladder.push((Some(vk::QueueGlobalPriorityKHR::REALTIME), "realtime"));
            ladder.push((Some(vk::QueueGlobalPriorityKHR::HIGH), "high"));
            ladder.push((Some(vk::QueueGlobalPriorityKHR::MEDIUM), "medium"));
        }
        ladder.push((None, "default"));
        let mut granted = "default";
        let mut created = None;
        for (p, name) in ladder {
            let mut exts = dev_exts.clone();
            if p.is_some() {
                exts.push(if khr {
                    ash::khr::global_priority::NAME.as_ptr()
                } else {
                    ash::ext::global_priority::NAME.as_ptr()
                });
            }
            let mut gp = vk::DeviceQueueGlobalPriorityCreateInfoKHR::default()
                .global_priority(p.unwrap_or(vk::QueueGlobalPriorityKHR::MEDIUM));
            let base = vk::DeviceQueueCreateInfo::default()
                .queue_family_index(picked.queue_family)
                .queue_priorities(&prio);
            let qci = [if p.is_some() {
                base.push_next(&mut gp)
            } else {
                base
            }];
            let mut f12c = f12;
            let mut f13c = f13;
            let mut hic =
                vk::PhysicalDeviceHostImageCopyFeaturesEXT::default().host_image_copy(true);
            let mut f2c = vk::PhysicalDeviceFeatures2::default()
                .features(f10)
                .push_next(&mut f12c)
                .push_next(&mut f13c);
            if picked.info.host_image_copy {
                f2c = f2c.push_next(&mut hic);
            }
            let dev_info = vk::DeviceCreateInfo::default()
                .queue_create_infos(&qci)
                .enabled_extension_names(&exts)
                .push_next(&mut f2c);
            // SAFETY: the create info chain lives until the call returns; `picked.pdev` came
            // from this instance.
            match unsafe { instance.create_device(picked.pdev, &dev_info, None) } {
                Ok(d) => {
                    granted = name;
                    created = Some(d);
                    break;
                }
                Err(
                    vk::Result::ERROR_NOT_PERMITTED_KHR | vk::Result::ERROR_INITIALIZATION_FAILED,
                ) if p.is_some() => continue,
                Err(e) => {
                    // SAFETY: nothing else was created from the instance.
                    unsafe { instance.destroy_instance(None) };
                    return Err(GpuError::Vk(e, "vkCreateDevice"));
                }
            }
        }
        let Some(device) = created else {
            // SAFETY: nothing else was created from the instance.
            unsafe { instance.destroy_instance(None) };
            return Err(GpuError::Missing("a device at any queue priority".into()));
        };
        // SAFETY: family and index 0 were requested at device creation.
        let queue = unsafe { device.get_device_queue(picked.queue_family, 0) };
        // SAFETY: plain query on a valid physical device.
        let requested_msaa = std::env::var("LINCE_STAGE_MSAA")
            .ok()
            .or_else(|| cfg.world_msaa.map(|n| n.to_string()));
        let (mem_props, world_samples, world_depth_resolve) = unsafe {
            let mut resolve = vk::PhysicalDeviceDepthStencilResolveProperties::default();
            let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut resolve);
            instance.get_physical_device_properties2(picked.pdev, &mut properties);
            let caps = properties.properties;
            let supported = |format, usage| {
                instance
                    .get_physical_device_image_format_properties(
                        picked.pdev,
                        format,
                        vk::ImageType::TYPE_2D,
                        vk::ImageTiling::OPTIMAL,
                        usage | vk::ImageUsageFlags::TRANSIENT_ATTACHMENT,
                        vk::ImageCreateFlags::empty(),
                    )
                    .map_or(vk::SampleCountFlags::TYPE_1, |p| p.sample_counts)
            };
            let samples = super::world::world_samples(
                caps.device_type,
                caps.limits.framebuffer_color_sample_counts
                    & caps.limits.framebuffer_depth_sample_counts
                    & supported(
                        super::world::LAYER_COLOUR,
                        vk::ImageUsageFlags::COLOR_ATTACHMENT,
                    )
                    & supported(
                        super::world::LAYER_DEPTH,
                        vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
                    ),
                resolve.supported_depth_resolve_modes,
                requested_msaa.as_deref(),
            );
            (
                instance.get_physical_device_memory_properties(picked.pdev),
                samples,
                super::world::depth_resolve(resolve.supported_depth_resolve_modes),
            )
        };

        #[cfg(target_os = "linux")]
        let fence_fd = ash::khr::external_fence_fd::Device::new(&instance, &device);
        #[cfg(target_os = "linux")]
        let semaphore_fd = picked
            .info
            .timeline_export
            .then(|| ash::khr::external_semaphore_fd::Device::new(&instance, &device));
        let host_copy = picked
            .info
            .host_image_copy
            .then(|| ash::ext::host_image_copy::Device::new(&instance, &device));
        #[cfg(target_os = "linux")]
        let (surface_ext, wayland_ext, swapchain_ext) = if cfg.wsi {
            (
                Some(ash::khr::surface::Instance::new(&entry, &instance)),
                Some(ash::khr::wayland_surface::Instance::new(&entry, &instance)),
                Some(ash::khr::swapchain::Device::new(&instance, &device)),
            )
        } else {
            (None, None, None)
        };

        #[cfg(not(target_os = "linux"))]
        let surface_ext = cfg
            .wsi
            .then(|| ash::khr::surface::Instance::new(&entry, &instance));
        #[cfg(not(target_os = "linux"))]
        let swapchain_ext = cfg
            .wsi
            .then(|| ash::khr::swapchain::Device::new(&instance, &device));
        let mut info = picked.info;
        info.world_msaa_samples = world_samples.as_raw();
        info.validation = validation;
        info.queue_priority = granted.into();
        info.driver_loading = match &direct {
            Some(d) => format!(
                "direct {}",
                d.paths
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            None => format!("loader ({why_loader})"),
        };
        info.memory_types = (0..mem_props.memory_type_count as usize)
            .map(|i| format!("{:?}", mem_props.memory_types[i].property_flags))
            .collect();

        Ok(Gpu {
            shared: Arc::new(DeviceShared {
                _entry: entry,
                instance,
                pdev: picked.pdev,
                device,
                queue: Mutex::new(queue),
                queue_family: picked.queue_family,
                mem_props,
                world_samples,
                automatic_msaa: requested_msaa.is_none(),
                world_depth_resolve,
                world_scratch: Mutex::default(),
                #[cfg(target_os = "linux")]
                fence_fd,
                #[cfg(target_os = "linux")]
                semaphore_fd,
                host_copy,
                surface_ext,
                #[cfg(target_os = "linux")]
                wayland_ext,
                swapchain_ext,
                info,
                targets_gone: std::sync::atomic::AtomicU64::new(0),
                _drivers: direct,
                heaps: Mutex::new(super::heap::Heaps::default()),
            }),
        })
    }

    pub fn info(&self) -> &DeviceInfo {
        &self.shared.info
    }

    pub fn wait_idle(&self) -> GpuResult<()> {
        let _q = self.shared.queue.lock().unwrap_or_else(|p| p.into_inner());
        // SAFETY: the queue lock is held, so no other thread submits while the device waits.
        unsafe { self.shared.device.device_wait_idle() }.ctx("vkDeviceWaitIdle")
    }
}

struct Picked {
    #[cfg(target_os = "macos")]
    portability: bool,
    pdev: vk::PhysicalDevice,
    queue_family: u32,
    incremental_present: bool,
    info: DeviceInfo,
}

fn pick_device(
    instance: &ash::Instance,
    cfg: DeviceConfig,
    drm_node: Option<(i64, i64)>,
) -> GpuResult<Picked> {
    // SAFETY: plain enumeration on a valid instance.
    let pdevs =
        unsafe { instance.enumerate_physical_devices() }.ctx("vkEnumeratePhysicalDevices")?;
    let mut best: Option<(u32, Picked)> = None;
    let mut reasons: Vec<String> = Vec::new();
    for pdev in pdevs {
        match check_device(instance, pdev, cfg) {
            Ok((_, p))
                if drm_node.is_some_and(|n| {
                    p.info.drm_primary != Some(n) && p.info.drm_render != Some(n)
                }) =>
            {
                reasons.push(format!("{}: not DRM node {:?}", p.info.name, drm_node));
            }
            Ok((rank, p)) => {
                if best.as_ref().is_none_or(|(r, _)| rank > *r) {
                    best = Some((rank, p));
                }
            }
            Err(e) => reasons.push(e),
        }
    }
    best.map(|(_, p)| p).ok_or_else(|| {
        GpuError::Missing(format!(
            "no suitable Vulkan 1.3 device ({})",
            reasons.join("; ")
        ))
    })
}

const DMABUF_EXTENSIONS: [&CStr; 4] = [
    ash::khr::external_memory_fd::NAME,
    ash::ext::external_memory_dma_buf::NAME,
    ash::ext::image_drm_format_modifier::NAME,
    ash::ext::queue_family_foreign::NAME,
];

fn check_device(
    instance: &ash::Instance,
    pdev: vk::PhysicalDevice,
    cfg: DeviceConfig,
) -> Result<(u32, Picked), String> {
    // SAFETY: all calls below are queries on a physical device handle that came from `instance`;
    // the output structures live on this stack frame.
    let props = unsafe { instance.get_physical_device_properties(pdev) };
    let name = cstr_to_string(props.device_name_as_c_str());
    if props.api_version < vk::API_VERSION_1_3 {
        return Err(format!(
            "{name}: Vulkan {}.{} < 1.3",
            vk::api_version_major(props.api_version),
            vk::api_version_minor(props.api_version)
        ));
    }
    let mut f12 = vk::PhysicalDeviceVulkan12Features::default();
    let mut f13 = vk::PhysicalDeviceVulkan13Features::default();
    let mut f2 = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut f12)
        .push_next(&mut f13);
    // SAFETY: see above.
    unsafe { instance.get_physical_device_features2(pdev, &mut f2) };
    let f10 = f2.features;
    let mut missing: Vec<&str> = Vec::new();
    let mut need = |ok: vk::Bool32, what: &'static str| {
        if ok == vk::FALSE {
            missing.push(what);
        }
    };
    need(f10.multi_draw_indirect, "multiDrawIndirect");
    need(
        f10.draw_indirect_first_instance,
        "drawIndirectFirstInstance",
    );
    need(
        f10.shader_storage_buffer_array_dynamic_indexing,
        "shaderStorageBufferArrayDynamicIndexing",
    );
    need(
        f12.shader_storage_buffer_array_non_uniform_indexing,
        "shaderStorageBufferArrayNonUniformIndexing",
    );
    #[cfg(not(target_os = "linux"))]
    {
        need(f12.timeline_semaphore, "timelineSemaphore");
        need(f12.runtime_descriptor_array, "runtimeDescriptorArray");
        need(
            f12.shader_sampled_image_array_non_uniform_indexing,
            "shaderSampledImageArrayNonUniformIndexing",
        );
        need(
            f10.shader_sampled_image_array_dynamic_indexing,
            "shaderSampledImageArrayDynamicIndexing",
        );
    }
    need(f13.dynamic_rendering, "dynamicRendering");
    need(f13.synchronization2, "synchronization2");
    need(
        props.limits.timestamp_compute_and_graphics,
        "timestampComputeAndGraphics",
    );

    // SAFETY: see above.
    let exts = unsafe { instance.enumerate_device_extension_properties(pdev) }
        .map_err(|e| format!("{name}: {e:?}"))?;
    let has = |n: &CStr| {
        exts.iter()
            .any(|e| e.extension_name_as_c_str().ok() == Some(n))
    };
    #[cfg(target_os = "linux")]
    if !has(ash::khr::external_fence_fd::NAME) {
        missing.push("VK_KHR_external_fence_fd");
    }
    if cfg.wsi && !has(ash::khr::swapchain::NAME) {
        missing.push("VK_KHR_swapchain");
    }
    #[cfg(not(target_os = "linux"))]
    let update_after_bind_pool = {
        let limits = &props.limits;
        let buffers = crate::scene::types::MAX_BLOCKS + 12;
        let images = super::textures::MAX_TEXTURES + 1;
        let large = limits.max_per_stage_descriptor_storage_buffers < buffers
            || limits.max_descriptor_set_storage_buffers < buffers
            || limits.max_per_stage_descriptor_sampled_images < images
            || limits.max_descriptor_set_sampled_images < images
            || limits.max_per_stage_resources < images + 4;
        if large {
            let mut indexed = vk::PhysicalDeviceDescriptorIndexingProperties::default();
            let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut indexed);
            unsafe { instance.get_physical_device_properties2(pdev, &mut props) };
            if f12.descriptor_indexing == vk::FALSE
                || f12.descriptor_binding_storage_buffer_update_after_bind == vk::FALSE
                || f12.descriptor_binding_sampled_image_update_after_bind == vk::FALSE
                || indexed.max_per_stage_descriptor_update_after_bind_storage_buffers < buffers
                || indexed.max_descriptor_set_update_after_bind_storage_buffers < buffers
                || indexed.max_per_stage_descriptor_update_after_bind_sampled_images < images
                || indexed.max_descriptor_set_update_after_bind_sampled_images < images
                || indexed.max_per_stage_update_after_bind_resources < images + 4
            {
                return Err(format!(
                    "{name}: the scene needs {buffers} storage buffers and {images} sampled images per set, including through descriptor indexing"
                ));
            }
        }
        large
    };
    let incremental_present = cfg.wsi && has(ash::khr::incremental_present::NAME);
    #[cfg(target_os = "linux")]
    let dmabuf_import = DMABUF_EXTENSIONS.iter().all(|n| has(n));
    #[cfg(not(target_os = "linux"))]
    let dmabuf_import = false;
    let global_priority =
        has(ash::khr::global_priority::NAME) || has(ash::ext::global_priority::NAME);
    let priority_ext_khr = has(ash::khr::global_priority::NAME);
    let (mut drm_primary, mut drm_render) = (None, None);
    if has(ash::ext::physical_device_drm::NAME) {
        let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
        let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
        // SAFETY: a query on a physical device of this instance; the output chain lives here.
        unsafe { instance.get_physical_device_properties2(pdev, &mut p2) };
        if drm.has_primary == vk::TRUE {
            drm_primary = Some((drm.primary_major, drm.primary_minor));
        }
        if drm.has_render == vk::TRUE {
            drm_render = Some((drm.render_major, drm.render_minor));
        }
    }

    #[cfg(target_os = "linux")]
    let timeline_export = {
        let fence_info = vk::PhysicalDeviceExternalFenceInfo::default()
            .handle_type(vk::ExternalFenceHandleTypeFlags::SYNC_FD);
        let mut fence_props = vk::ExternalFenceProperties::default();
        // SAFETY: see above.
        unsafe {
            instance.get_physical_device_external_fence_properties(
                pdev,
                &fence_info,
                &mut fence_props,
            )
        };
        if !fence_props
            .external_fence_features
            .contains(vk::ExternalFenceFeatureFlags::EXPORTABLE)
        {
            missing.push("exportable SYNC_FD fences");
        }
        has(ash::khr::external_semaphore_fd::NAME) && f12.timeline_semaphore == vk::TRUE && {
            let mut ty =
                vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
            let sem_info = vk::PhysicalDeviceExternalSemaphoreInfo::default()
                .handle_type(vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_FD)
                .push_next(&mut ty);
            let mut sem_props = vk::ExternalSemaphoreProperties::default();
            // SAFETY: see above.
            unsafe {
                instance.get_physical_device_external_semaphore_properties(
                    pdev,
                    &sem_info,
                    &mut sem_props,
                )
            };
            sem_props
                .external_semaphore_features
                .contains(vk::ExternalSemaphoreFeatureFlags::EXPORTABLE)
        }
    };
    #[cfg(not(target_os = "linux"))]
    let timeline_export = false;
    let host_image_copy = has(ash::ext::host_image_copy::NAME)
        && {
            let mut hic = vk::PhysicalDeviceHostImageCopyFeaturesEXT::default();
            let mut f = vk::PhysicalDeviceFeatures2::default().push_next(&mut hic);
            // SAFETY: see above.
            unsafe { instance.get_physical_device_features2(pdev, &mut f) };
            hic.host_image_copy == vk::TRUE
        }
        && {
            let mut p3 = vk::FormatProperties3::default();
            let mut p2 = vk::FormatProperties2::default().push_next(&mut p3);
            // SAFETY: see above.
            unsafe {
                instance.get_physical_device_format_properties2(
                    pdev,
                    super::textures::IMAGE_FORMAT,
                    &mut p2,
                )
            };
            p3.optimal_tiling_features.contains(
                vk::FormatFeatureFlags2::HOST_IMAGE_TRANSFER_EXT
                    | vk::FormatFeatureFlags2::SAMPLED_IMAGE,
            )
        }
        && {
            let mut count = vk::PhysicalDeviceHostImageCopyPropertiesEXT::default();
            {
                let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut count);
                // SAFETY: see above.
                unsafe { instance.get_physical_device_properties2(pdev, &mut p2) };
            }
            let mut layouts =
                vec![vk::ImageLayout::UNDEFINED; count.copy_dst_layout_count as usize];
            let mut props = vk::PhysicalDeviceHostImageCopyPropertiesEXT::default()
                .copy_dst_layouts(&mut layouts);
            {
                let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut props);
                // SAFETY: see above; the layouts array has the count the driver gave.
                unsafe { instance.get_physical_device_properties2(pdev, &mut p2) };
            }
            layouts.contains(&vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
        };

    // SAFETY: see above.
    let families = unsafe { instance.get_physical_device_queue_family_properties(pdev) };
    let family = families.iter().enumerate().find(|(_, f)| {
        f.queue_flags.contains(vk::QueueFlags::GRAPHICS) && f.timestamp_valid_bits > 0
    });
    let Some((queue_family, fam)) = family else {
        return Err(format!("{name}: no graphics queue family with timestamps"));
    };
    if !missing.is_empty() {
        return Err(format!("{name}: missing {}", missing.join(", ")));
    }

    let rank = match props.device_type {
        vk::PhysicalDeviceType::DISCRETE_GPU | vk::PhysicalDeviceType::INTEGRATED_GPU => 2,
        vk::PhysicalDeviceType::VIRTUAL_GPU => 1,
        _ => 0,
    };
    let l = &props.limits;
    let info = DeviceInfo {
        name,
        device_type: format!("{:?}", props.device_type),
        api_version: format!(
            "{}.{}.{}",
            vk::api_version_major(props.api_version),
            vk::api_version_minor(props.api_version),
            vk::api_version_patch(props.api_version)
        ),
        driver_version: props.driver_version,
        vendor_id: props.vendor_id,
        device_id: props.device_id,
        world_msaa_samples: 1,
        timestamp_period_ns: l.timestamp_period,
        timestamp_valid_bits: fam.timestamp_valid_bits,
        max_draw_indirect_count: l.max_draw_indirect_count,
        max_per_stage_descriptor_storage_buffers: l.max_per_stage_descriptor_storage_buffers,
        max_storage_buffer_range: l.max_storage_buffer_range,
        min_uniform_buffer_offset_alignment: l.min_uniform_buffer_offset_alignment,
        max_push_constants_size: l.max_push_constants_size,
        max_image_dimension_2d: l.max_image_dimension2_d,
        max_per_stage_descriptor_sampled_images: l.max_per_stage_descriptor_sampled_images,
        incremental_present,
        validation: false,
        memory_types: Vec::new(),
        pipeline_statistics: f10.pipeline_statistics_query == vk::TRUE,
        dmabuf_import,
        sampled_image_non_uniform: f12.shader_sampled_image_array_non_uniform_indexing == vk::TRUE
            && f12.runtime_descriptor_array == vk::TRUE
            && f10.shader_sampled_image_array_dynamic_indexing == vk::TRUE,
        #[cfg(not(target_os = "linux"))]
        update_after_bind_pool,
        timeline_export,
        drm_primary,
        drm_render,
        global_priority,
        queue_priority: if priority_ext_khr {
            "khr".into()
        } else {
            "default".into()
        },
        driver_loading: String::new(),
        pipeline_cache_uuid: props.pipeline_cache_uuid,
        host_image_copy,
    };
    Ok((
        rank,
        Picked {
            #[cfg(target_os = "macos")]
            portability: has(ash::khr::portability_subset::NAME),
            pdev,
            queue_family: queue_family as u32,
            incremental_present,
            info,
        },
    ))
}
