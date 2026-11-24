//! Bare Vulkan harness: one device, one queue, off-screen targets, timestamp queries around the measured pass
//! and wall-clock from submission to fence signal.

pub mod blur;
pub mod platform;
pub mod shader;
pub mod splat;
pub mod text;
pub mod ui;
pub mod user;
pub mod world;

use crate::env::GtFreq;
use crate::report::{Cfg, Series, SeriesPoint};
use crate::stats::summarize;
use ash::vk;
use std::ffi::{CStr, c_char};
use std::time::Instant;

pub const W: u32 = 1920;
pub const H: u32 = 1080;

pub struct Gpu {
    pub entry: ash::Entry,
    pub instance: ash::Instance,
    pub pd: vk::PhysicalDevice,
    pub device: ash::Device,
    #[allow(dead_code)]
    pub qfi: u32,
    pub queue: vk::Queue,
    #[allow(dead_code)]
    pub pool: vk::CommandPool,
    pub cmd: vk::CommandBuffer,
    pub aux_cmd: vk::CommandBuffer,
    pub fence: vk::Fence,
    pub ts_pool: vk::QueryPool,
    pub occ_pool: vk::QueryPool,
    pub mem_props: vk::PhysicalDeviceMemoryProperties,
    pub props: vk::PhysicalDeviceProperties,
    pub ts_period_ns: f64,
    pub ts_valid_bits: u32,
    pub gt: GtFreq,
    pub validation: bool,
    pub has_drm_modifier: bool,
    pub device_extensions: Vec<String>,
    pub instance_layers: Vec<String>,
    /// Every data point is preceded by at least this much continuous submission (ms), on top of the warm-up
    /// repetitions: the GPU's clock follows its load and needs time to reach the steady value.
    pub warm_ms: std::cell::Cell<f64>,
    /// CPU time of every vkCreateGraphicsPipelines call (label, ms): compile time when the driver's cache is cold.
    pub pipeline_times: std::cell::RefCell<Vec<(String, f64)>>,
}

pub struct Buffer {
    pub buf: vk::Buffer,
    pub mem: vk::DeviceMemory,
    pub size: u64,
    pub ptr: *mut u8,
}

impl Buffer {
    /// Write plain data through the persistent mapping (set-up only; never inside a timed region).
    pub fn write<T: bytemuck::Pod>(&self, offset: u64, data: &[T]) {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        assert!(offset + bytes.len() as u64 <= self.size, "buffer write out of range");
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.ptr.add(offset as usize), bytes.len()) };
    }
}

#[derive(Clone, Copy)]
pub struct Image {
    pub img: vk::Image,
    pub view: vk::ImageView,
    pub format: vk::Format,
    pub extent: vk::Extent2D,
    pub mips: u32,
    pub layers: u32,
    pub aspect: vk::ImageAspectFlags,
}

/// Raw timings of one data point.
#[derive(Default, Clone)]
pub struct Samples {
    /// GPU time of the measured region from the two timestamp queries, ns.
    pub gpu_ns: Vec<f64>,
    /// Wall-clock from just before vkQueueSubmit until vkWaitForFences returns, ns.
    pub wall_ns: Vec<f64>,
    /// CPU time spent inside vkQueueSubmit, ns.
    pub submit_ns: Vec<f64>,
    /// Actual GT clock read while the pass was executing, MHz (0 when not available).
    pub gt_mhz: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Blend {
    /// Blending disabled: the fragment replaces the destination.
    Opaque,
    /// Premultiplied source-over: dst = src + dst * (1 - src.a).
    PremulOver,
}

pub struct PipelineDesc<'a> {
    pub label: &'a str,
    pub vs: vk::ShaderModule,
    pub vs_entry: &'a CStr,
    pub fs: Option<vk::ShaderModule>,
    pub fs_entry: &'a CStr,
    pub layout: vk::PipelineLayout,
    pub colour_format: Option<vk::Format>,
    pub depth_format: Option<vk::Format>,
    pub blend: Blend,
    pub topology: vk::PrimitiveTopology,
    pub cull: vk::CullModeFlags,
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_compare: vk::CompareOp,
    pub vertex_bindings: &'a [vk::VertexInputBindingDescription],
    pub vertex_attributes: &'a [vk::VertexInputAttributeDescription],
}

fn cstr_to_string(raw: &[c_char]) -> String {
    unsafe { CStr::from_ptr(raw.as_ptr()) }.to_string_lossy().into_owned()
}

impl Gpu {
    pub fn new(validation: bool) -> Result<Self, String> {
        unsafe { Self::new_inner(validation) }
    }

    unsafe fn new_inner(validation: bool) -> Result<Self, String> {
        unsafe {
            let entry = ash::Entry::load().map_err(|e| format!("cannot load the Vulkan loader: {e}"))?;
            let layers = entry.enumerate_instance_layer_properties().unwrap_or_default();
            let layer_names: Vec<String> = layers.iter().map(|l| cstr_to_string(&l.layer_name)).collect();
            let validation_name = c"VK_LAYER_KHRONOS_validation";
            let has_validation = layer_names.iter().any(|n| n == "VK_LAYER_KHRONOS_validation");
            if validation && !has_validation {
                return Err(format!(
                    "--validate was given but VK_LAYER_KHRONOS_validation is not available (layers present: {layer_names:?})"
                ));
            }
            let mut enabled_layers: Vec<*const c_char> = Vec::new();
            if validation {
                enabled_layers.push(validation_name.as_ptr());
            }
            let app = vk::ApplicationInfo::default()
                .application_name(c"lince-calibration")
                .application_version(1)
                .engine_name(c"calibration")
                .api_version(vk::API_VERSION_1_3);
            let ici = vk::InstanceCreateInfo::default().application_info(&app).enabled_layer_names(&enabled_layers);
            let instance = entry.create_instance(&ici, None).map_err(|e| format!("vkCreateInstance: {e}"))?;

            // Prefer the Intel integrated GPU (the reference device); otherwise the first non-CPU device.
            let pds = instance.enumerate_physical_devices().map_err(|e| format!("enumerate devices: {e}"))?;
            let mut best: Option<(i32, vk::PhysicalDevice)> = None;
            for pd in pds {
                let p = instance.get_physical_device_properties(pd);
                let mut score = match p.device_type {
                    vk::PhysicalDeviceType::INTEGRATED_GPU => 3,
                    vk::PhysicalDeviceType::DISCRETE_GPU => 2,
                    vk::PhysicalDeviceType::VIRTUAL_GPU => 1,
                    _ => 0,
                };
                if p.vendor_id == 0x8086 {
                    score += 10;
                }
                if best.map(|(s, _)| score > s).unwrap_or(true) {
                    best = Some((score, pd));
                }
            }
            let (_, pd) = best.ok_or("no Vulkan physical device")?;
            let props = instance.get_physical_device_properties(pd);
            let mem_props = instance.get_physical_device_memory_properties(pd);

            let qfs = instance.get_physical_device_queue_family_properties(pd);
            let qfi = qfs
                .iter()
                .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
                .ok_or("no graphics queue family")? as u32;
            let ts_valid_bits = qfs[qfi as usize].timestamp_valid_bits;
            let ts_period_ns = props.limits.timestamp_period as f64;
            if ts_valid_bits == 0 {
                return Err("the graphics queue family reports timestampValidBits = 0: timestamp queries unavailable".into());
            }

            let exts = instance.enumerate_device_extension_properties(pd).unwrap_or_default();
            let device_extensions: Vec<String> = exts.iter().map(|e| cstr_to_string(&e.extension_name)).collect();
            let has = |n: &str| device_extensions.iter().any(|e| e == n);
            let has_drm_modifier = has("VK_EXT_image_drm_format_modifier");
            let mut enabled_exts: Vec<*const c_char> = Vec::new();
            if has_drm_modifier {
                enabled_exts.push(ash::ext::image_drm_format_modifier::NAME.as_ptr());
            }

            // Query what the device supports and enable exactly what the tests use.
            let mut s11 = vk::PhysicalDeviceVulkan11Features::default();
            let mut s12 = vk::PhysicalDeviceVulkan12Features::default();
            let mut s13 = vk::PhysicalDeviceVulkan13Features::default();
            let mut sup = vk::PhysicalDeviceFeatures2::default().push_next(&mut s11).push_next(&mut s12).push_next(&mut s13);
            instance.get_physical_device_features2(pd, &mut sup);
            let core = sup.features;
            let need = |ok: vk::Bool32, name: &str| -> Result<(), String> {
                if ok == vk::TRUE { Ok(()) } else { Err(format!("required device feature missing: {name}")) }
            };
            need(core.multi_draw_indirect, "multiDrawIndirect")?;
            need(core.draw_indirect_first_instance, "drawIndirectFirstInstance")?;
            need(core.occlusion_query_precise, "occlusionQueryPrecise")?;
            need(core.shader_sampled_image_array_dynamic_indexing, "shaderSampledImageArrayDynamicIndexing")?;
            need(core.shader_storage_buffer_array_dynamic_indexing, "shaderStorageBufferArrayDynamicIndexing")?;
            need(s12.runtime_descriptor_array, "runtimeDescriptorArray")?;
            need(s12.shader_sampled_image_array_non_uniform_indexing, "shaderSampledImageArrayNonUniformIndexing")?;
            need(s12.shader_storage_buffer_array_non_uniform_indexing, "shaderStorageBufferArrayNonUniformIndexing")?;
            need(s12.descriptor_binding_partially_bound, "descriptorBindingPartiallyBound")?;
            need(s12.descriptor_binding_sampled_image_update_after_bind, "descriptorBindingSampledImageUpdateAfterBind")?;
            need(s13.dynamic_rendering, "dynamicRendering")?;
            need(s13.synchronization2, "synchronization2")?;

            let f_core = vk::PhysicalDeviceFeatures::default()
                .multi_draw_indirect(true)
                .draw_indirect_first_instance(true)
                .occlusion_query_precise(true)
                .sampler_anisotropy(core.sampler_anisotropy == vk::TRUE)
                .shader_sampled_image_array_dynamic_indexing(true)
                .shader_storage_buffer_array_dynamic_indexing(true)
                .full_draw_index_uint32(core.full_draw_index_uint32 == vk::TRUE);
            let mut f12 = vk::PhysicalDeviceVulkan12Features::default()
                .descriptor_indexing(true)
                .runtime_descriptor_array(true)
                .shader_sampled_image_array_non_uniform_indexing(true)
                .shader_storage_buffer_array_non_uniform_indexing(true)
                .descriptor_binding_partially_bound(true)
                .descriptor_binding_sampled_image_update_after_bind(true)
                .descriptor_binding_update_unused_while_pending(s12.descriptor_binding_update_unused_while_pending == vk::TRUE)
                .host_query_reset(s12.host_query_reset == vk::TRUE);
            let mut f13 = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true).synchronization2(true);
            let mut f2 = vk::PhysicalDeviceFeatures2::default().features(f_core).push_next(&mut f12).push_next(&mut f13);
            let prio = [1.0f32];
            let qci = [vk::DeviceQueueCreateInfo::default().queue_family_index(qfi).queue_priorities(&prio)];
            let dci = vk::DeviceCreateInfo::default().queue_create_infos(&qci).enabled_extension_names(&enabled_exts).push_next(&mut f2);
            let device = instance.create_device(pd, &dci, None).map_err(|e| format!("vkCreateDevice: {e}"))?;
            let queue = device.get_device_queue(qfi, 0);

            let pool = device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(qfi).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                    None,
                )
                .map_err(|e| format!("command pool: {e}"))?;
            let cmds = device
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default().command_pool(pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(2),
                )
                .map_err(|e| format!("command buffers: {e}"))?;
            let fence = device.create_fence(&vk::FenceCreateInfo::default(), None).map_err(|e| format!("fence: {e}"))?;
            let ts_pool = device
                .create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(8), None)
                .map_err(|e| format!("timestamp query pool: {e}"))?;
            let occ_pool = device
                .create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::OCCLUSION).query_count(4), None)
                .map_err(|e| format!("occlusion query pool: {e}"))?;

            Ok(Self {
                entry,
                instance,
                pd,
                device,
                qfi,
                queue,
                pool,
                cmd: cmds[0],
                aux_cmd: cmds[1],
                fence,
                ts_pool,
                occ_pool,
                mem_props,
                props,
                ts_period_ns,
                ts_valid_bits,
                gt: GtFreq::open(),
                validation,
                has_drm_modifier,
                device_extensions,
                instance_layers: layer_names,
                warm_ms: std::cell::Cell::new(150.0),
                pipeline_times: std::cell::RefCell::new(Vec::new()),
            })
        }
    }

    pub fn device_name(&self) -> String {
        cstr_to_string(&self.props.device_name)
    }

    fn memory_type(&self, bits: u32, flags: vk::MemoryPropertyFlags) -> u32 {
        for i in 0..self.mem_props.memory_type_count {
            if bits & (1 << i) != 0 && self.mem_props.memory_types[i as usize].property_flags.contains(flags) {
                return i;
            }
        }
        panic!("no memory type with {flags:?} among bits {bits:#x}");
    }

    /// A host-visible, persistently mapped buffer. On this integrated GPU every memory type is host-visible,
    /// so there is no separate device-local path to model.
    pub fn buffer(&self, size: u64, usage: vk::BufferUsageFlags) -> Buffer {
        unsafe {
            let size = size.max(16);
            let buf = self
                .device
                .create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE), None)
                .expect("create buffer");
            let req = self.device.get_buffer_memory_requirements(buf);
            let ty = self.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT);
            let mem = self
                .device
                .allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None)
                .expect("allocate buffer memory");
            self.device.bind_buffer_memory(buf, mem, 0).expect("bind buffer memory");
            let ptr = self.device.map_memory(mem, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).expect("map buffer") as *mut u8;
            std::ptr::write_bytes(ptr, 0, size as usize);
            Buffer { buf, mem, size, ptr }
        }
    }

    pub fn buffer_with<T: bytemuck::Pod>(&self, data: &[T], usage: vk::BufferUsageFlags) -> Buffer {
        let b = self.buffer(std::mem::size_of_val(data) as u64, usage);
        b.write(0, data);
        b
    }

    pub fn image(&self, w: u32, h: u32, format: vk::Format, usage: vk::ImageUsageFlags, mips: u32, layers: u32) -> Image {
        self.image_with_modifier(w, h, format, usage, mips, layers, None)
    }

    /// `modifier`: create the image with exactly this DRM format modifier (the tiling a scan-out buffer would
    /// have) instead of the driver's own choice.
    pub fn image_with_modifier(
        &self,
        w: u32,
        h: u32,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
        mips: u32,
        layers: u32,
        modifier: Option<u64>,
    ) -> Image {
        unsafe {
            let is_depth = matches!(format, vk::Format::D32_SFLOAT | vk::Format::D16_UNORM | vk::Format::D24_UNORM_S8_UINT);
            let aspect = if is_depth { vk::ImageAspectFlags::DEPTH } else { vk::ImageAspectFlags::COLOR };
            let mods = [modifier.unwrap_or(0)];
            let mut mod_list = vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(&mods);
            let mut ci = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(format)
                .extent(vk::Extent3D { width: w, height: h, depth: 1 })
                .mip_levels(mips)
                .array_layers(layers)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(usage)
                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                .initial_layout(vk::ImageLayout::UNDEFINED);
            if modifier.is_some() {
                ci = ci.tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT).push_next(&mut mod_list);
            }
            let img = self.device.create_image(&ci, None).expect("create image");
            let req = self.device.get_image_memory_requirements(img);
            let ty = self.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::empty());
            // Every image gets its own allocation; images with a DRM modifier require a dedicated one.
            let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(img);
            let mem = self
                .device
                .allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty).push_next(&mut dedicated), None)
                .expect("allocate image memory");
            self.device.bind_image_memory(img, mem, 0).expect("bind image memory");
            let view_type = if layers > 1 { vk::ImageViewType::TYPE_2D_ARRAY } else { vk::ImageViewType::TYPE_2D };
            let view = self
                .device
                .create_image_view(
                    &vk::ImageViewCreateInfo::default().image(img).view_type(view_type).format(format).subresource_range(
                        vk::ImageSubresourceRange { aspect_mask: aspect, base_mip_level: 0, level_count: mips, base_array_layer: 0, layer_count: layers },
                    ),
                    None,
                )
                .expect("create image view");
            Image { img, view, format, extent: vk::Extent2D { width: w, height: h }, mips, layers, aspect }
        }
    }

    /// A view of a single array layer (used to render into one layer of a shadow-map array).
    pub fn layer_view(&self, image: &Image, layer: u32) -> vk::ImageView {
        unsafe {
            self.device
                .create_image_view(
                    &vk::ImageViewCreateInfo::default().image(image.img).view_type(vk::ImageViewType::TYPE_2D).format(image.format).subresource_range(
                        vk::ImageSubresourceRange { aspect_mask: image.aspect, base_mip_level: 0, level_count: 1, base_array_layer: layer, layer_count: 1 },
                    ),
                    None,
                )
                .expect("create layer view")
        }
    }

    pub fn sampler(&self, filter: vk::Filter, mip: vk::SamplerMipmapMode, address: vk::SamplerAddressMode, compare: Option<vk::CompareOp>, aniso: f32) -> vk::Sampler {
        unsafe {
            let mut ci = vk::SamplerCreateInfo::default()
                .mag_filter(filter)
                .min_filter(filter)
                .mipmap_mode(mip)
                .address_mode_u(address)
                .address_mode_v(address)
                .address_mode_w(address)
                .min_lod(0.0)
                .max_lod(vk::LOD_CLAMP_NONE);
            if let Some(op) = compare {
                ci = ci.compare_enable(true).compare_op(op);
            }
            if aniso > 1.0 {
                ci = ci.anisotropy_enable(true).max_anisotropy(aniso);
            }
            self.device.create_sampler(&ci, None).expect("create sampler")
        }
    }

    pub fn shader_module(&self, spirv: &[u32]) -> vk::ShaderModule {
        unsafe { self.device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(spirv), None).expect("create shader module") }
    }

    pub fn barrier(&self, cmd: vk::CommandBuffer, image: &Image, from: vk::ImageLayout, to: vk::ImageLayout) {
        unsafe {
            let b = vk::ImageMemoryBarrier::default()
                .old_layout(from)
                .new_layout(to)
                .src_access_mask(access_for(from))
                .dst_access_mask(access_for(to))
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image.img)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: image.aspect,
                    base_mip_level: 0,
                    level_count: image.mips,
                    base_array_layer: 0,
                    layer_count: image.layers,
                });
            self.device.cmd_pipeline_barrier(
                cmd,
                stage_for(from),
                stage_for(to),
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[b],
            );
        }
    }

    /// Record, submit and wait for a set-up command buffer (never timed).
    pub fn one_shot(&self, record: impl FnOnce(vk::CommandBuffer)) {
        unsafe {
            let cmd = self.aux_cmd;
            self.device.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty()).expect("reset");
            self.device.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).expect("begin");
            record(cmd);
            self.device.end_command_buffer(cmd).expect("end");
            let cmds = [cmd];
            let submit = [vk::SubmitInfo::default().command_buffers(&cmds)];
            self.device.queue_submit(self.queue, &submit, self.fence).expect("submit");
            self.device.wait_for_fences(&[self.fence], true, u64::MAX).expect("wait");
            self.device.reset_fences(&[self.fence]).expect("reset fence");
        }
    }

    /// Fill an image (all of mip 0, layer `layer`) from CPU data and leave it in SHADER_READ_ONLY_OPTIMAL.
    /// `first`: the image has not been used yet (layout UNDEFINED).
    pub fn upload(&self, image: &Image, layer: u32, mip: u32, w: u32, h: u32, data: &[u8], first: bool, last: bool) {
        let staging = self.buffer_with(data, vk::BufferUsageFlags::TRANSFER_SRC);
        self.one_shot(|cmd| unsafe {
            if first {
                self.barrier(cmd, image, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
            }
            let region = vk::BufferImageCopy::default()
                .image_subresource(vk::ImageSubresourceLayers { aspect_mask: image.aspect, mip_level: mip, base_array_layer: layer, layer_count: 1 })
                .image_extent(vk::Extent3D { width: w, height: h, depth: 1 });
            self.device.cmd_copy_buffer_to_image(cmd, staging.buf, image.img, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &[region]);
            if last {
                self.barrier(cmd, image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            }
        });
        self.destroy_buffer(staging);
    }

    pub fn destroy_buffer(&self, b: Buffer) {
        unsafe {
            self.device.destroy_buffer(b.buf, None);
            self.device.free_memory(b.mem, None);
        }
    }

    /// Read back mip 0 of a colour image that is currently in `layout`; returns tightly packed texels.
    pub fn readback(&self, image: &Image, layout: vk::ImageLayout, bytes_per_texel: u32) -> Vec<u8> {
        let size = (image.extent.width * image.extent.height * bytes_per_texel) as u64;
        let dst = self.buffer(size, vk::BufferUsageFlags::TRANSFER_DST);
        self.one_shot(|cmd| unsafe {
            self.barrier(cmd, image, layout, vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
            let region = vk::BufferImageCopy::default()
                .image_subresource(vk::ImageSubresourceLayers { aspect_mask: image.aspect, mip_level: 0, base_array_layer: 0, layer_count: 1 })
                .image_extent(vk::Extent3D { width: image.extent.width, height: image.extent.height, depth: 1 });
            self.device.cmd_copy_image_to_buffer(cmd, image.img, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, dst.buf, &[region]);
            self.barrier(cmd, image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, layout);
        });
        let out = unsafe { std::slice::from_raw_parts(dst.ptr, size as usize) }.to_vec();
        self.destroy_buffer(dst);
        out
    }

    pub fn pipeline(&self, d: &PipelineDesc) -> vk::Pipeline {
        unsafe {
            let mut stages = vec![vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(d.vs).name(d.vs_entry)];
            if let Some(fs) = d.fs {
                stages.push(vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(fs).name(d.fs_entry));
            }
            let vi = vk::PipelineVertexInputStateCreateInfo::default()
                .vertex_binding_descriptions(d.vertex_bindings)
                .vertex_attribute_descriptions(d.vertex_attributes);
            let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(d.topology);
            let vp = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            let rs = vk::PipelineRasterizationStateCreateInfo::default()
                .polygon_mode(vk::PolygonMode::FILL)
                .cull_mode(d.cull)
                .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
                .line_width(1.0);
            let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let ds = vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(d.depth_test)
                .depth_write_enable(d.depth_write)
                .depth_compare_op(d.depth_compare);
            let att = match d.blend {
                Blend::Opaque => vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA),
                Blend::PremulOver => vk::PipelineColorBlendAttachmentState::default()
                    .blend_enable(true)
                    .src_color_blend_factor(vk::BlendFactor::ONE)
                    .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                    .color_blend_op(vk::BlendOp::ADD)
                    .src_alpha_blend_factor(vk::BlendFactor::ONE)
                    .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                    .alpha_blend_op(vk::BlendOp::ADD)
                    .color_write_mask(vk::ColorComponentFlags::RGBA),
            };
            let atts = [att];
            let cb = if d.colour_format.is_some() {
                vk::PipelineColorBlendStateCreateInfo::default().attachments(&atts)
            } else {
                vk::PipelineColorBlendStateCreateInfo::default()
            };
            let dyn_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
            let dy = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dyn_states);
            let fmts = [d.colour_format.unwrap_or(vk::Format::UNDEFINED)];
            let mut rendering = vk::PipelineRenderingCreateInfo::default();
            if d.colour_format.is_some() {
                rendering = rendering.color_attachment_formats(&fmts);
            }
            if let Some(df) = d.depth_format {
                rendering = rendering.depth_attachment_format(df);
            }
            let ci = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vi)
                .input_assembly_state(&ia)
                .viewport_state(&vp)
                .rasterization_state(&rs)
                .multisample_state(&ms)
                .depth_stencil_state(&ds)
                .color_blend_state(&cb)
                .dynamic_state(&dy)
                .layout(d.layout)
                .push_next(&mut rendering);
            let t0 = Instant::now();
            let result = self.device.create_graphics_pipelines(vk::PipelineCache::null(), &[ci], None);
            self.pipeline_times.borrow_mut().push((d.label.to_string(), t0.elapsed().as_secs_f64() * 1e3));
            match result {
                Ok(p) => p[0],
                Err((_, e)) => panic!("pipeline creation failed for {}: {e}", d.label),
            }
        }
    }

    pub fn set_viewport_scissor(&self, cmd: vk::CommandBuffer, w: u32, h: u32, scissor: Option<vk::Rect2D>) {
        unsafe {
            self.device.cmd_set_viewport(cmd, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: w as f32, height: h as f32, min_depth: 0.0, max_depth: 1.0 }]);
            let sc = scissor.unwrap_or(vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: vk::Extent2D { width: w, height: h } });
            self.device.cmd_set_scissor(cmd, 0, &[sc]);
        }
    }

    /// Begin a dynamic-rendering pass on a colour image (and optionally a depth image) that are already in
    /// their attachment layouts.
    pub fn begin_pass(
        &self,
        cmd: vk::CommandBuffer,
        colour: Option<(&Image, vk::AttachmentLoadOp, [f32; 4])>,
        depth: Option<(vk::ImageView, vk::AttachmentLoadOp, f32)>,
        extent: vk::Extent2D,
    ) {
        unsafe {
            let mut catt = Vec::new();
            if let Some((img, load, clear)) = colour {
                catt.push(
                    vk::RenderingAttachmentInfo::default()
                        .image_view(img.view)
                        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                        .load_op(load)
                        .store_op(vk::AttachmentStoreOp::STORE)
                        .clear_value(vk::ClearValue { color: vk::ClearColorValue { float32: clear } }),
                );
            }
            let datt = depth.map(|(view, load, clear)| {
                vk::RenderingAttachmentInfo::default()
                    .image_view(view)
                    .image_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
                    .load_op(load)
                    .store_op(vk::AttachmentStoreOp::STORE)
                    .clear_value(vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: clear, stencil: 0 } })
            });
            let mut ri = vk::RenderingInfo::default()
                .render_area(vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent })
                .layer_count(1)
                .color_attachments(&catt);
            if let Some(d) = &datt {
                ri = ri.depth_attachment(d);
            }
            self.device.cmd_begin_rendering(cmd, &ri);
        }
    }

    pub fn end_pass(&self, cmd: vk::CommandBuffer) {
        unsafe { self.device.cmd_end_rendering(cmd) };
    }

    /// Time a region of a command buffer.
    ///
    /// The command buffer is recorded once as `[prologue] T0 [body] T1` and submitted `warmup + reps` times.
    /// GPU time is T1 − T0 from two timestamp queries written at the end of the pipeline; wall-clock runs from
    /// just before vkQueueSubmit to the return of vkWaitForFences and therefore also contains the prologue,
    /// the submission and the wake-up. Nothing is created or compiled inside: the caller warms pipelines up
    /// before calling, and the first `warmup` submissions are discarded.
    pub fn time(&self, warmup: usize, reps: usize, read_freq: bool, prologue: &dyn Fn(vk::CommandBuffer), body: &dyn Fn(vk::CommandBuffer)) -> Samples {
        self.record_timed(prologue, body);
        unsafe {
            let cmd = self.cmd;
            let mask: u64 = if self.ts_valid_bits >= 64 { u64::MAX } else { (1u64 << self.ts_valid_bits) - 1 };
            let cmds = [cmd];
            let submit = [vk::SubmitInfo::default().command_buffers(&cmds)];
            let mut out = Samples::default();
            // Warm-up: at least `warmup` submissions and at least `warm_ms` of continuous work.
            let warm_start = Instant::now();
            let warm_for = std::time::Duration::from_secs_f64(self.warm_ms.get() / 1e3);
            let mut warmed = 0usize;
            while warmed < warmup || warm_start.elapsed() < warm_for {
                self.device.queue_submit(self.queue, &submit, self.fence).expect("submit");
                self.device.wait_for_fences(&[self.fence], true, u64::MAX).expect("wait");
                self.device.reset_fences(&[self.fence]).expect("reset fence");
                warmed += 1;
            }
            let warmup = 0usize;
            for i in 0..warmup + reps {
                let t0 = Instant::now();
                self.device.queue_submit(self.queue, &submit, self.fence).expect("submit");
                let t_sub = Instant::now();
                let mhz = if read_freq { self.gt.act_mhz() } else { 0 };
                self.device.wait_for_fences(&[self.fence], true, u64::MAX).expect("wait");
                let t1 = Instant::now();
                self.device.reset_fences(&[self.fence]).expect("reset fence");
                let mut ts = [0u64; 2];
                self.device
                    .get_query_pool_results(self.ts_pool, 0, &mut ts, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT)
                    .expect("timestamp results");
                if i >= warmup {
                    let ticks = ts[1].wrapping_sub(ts[0]) & mask;
                    out.gpu_ns.push(ticks as f64 * self.ts_period_ns);
                    out.wall_ns.push((t1 - t0).as_nanos() as f64);
                    out.submit_ns.push((t_sub - t0).as_nanos() as f64);
                    out.gt_mhz.push(mhz);
                }
            }
            out
        }
    }

    /// Record the timed command buffer: `[prologue] T0 [body] T1`.
    pub fn record_timed(&self, prologue: &dyn Fn(vk::CommandBuffer), body: &dyn Fn(vk::CommandBuffer)) {
        unsafe {
            let cmd = self.cmd;
            self.device.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty()).expect("reset");
            self.device.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default()).expect("begin");
            self.device.cmd_reset_query_pool(cmd, self.ts_pool, 0, 2);
            prologue(cmd);
            self.device.cmd_write_timestamp(cmd, vk::PipelineStageFlags::BOTTOM_OF_PIPE, self.ts_pool, 0);
            body(cmd);
            self.device.cmd_write_timestamp(cmd, vk::PipelineStageFlags::BOTTOM_OF_PIPE, self.ts_pool, 1);
            self.device.end_command_buffer(cmd).expect("end");
        }
    }

    /// Submit the command buffer recorded by `record_timed` without waiting.
    pub fn submit_recorded(&self) {
        unsafe {
            let cmds = [self.cmd];
            let submit = [vk::SubmitInfo::default().command_buffers(&cmds)];
            self.device.queue_submit(self.queue, &submit, self.fence).expect("submit");
        }
    }

    /// True once the submission made by `submit_recorded` has finished. Never blocks.
    pub fn recorded_done(&self) -> bool {
        unsafe { self.device.get_fence_status(self.fence).unwrap_or(false) }
    }

    /// Block until the submission made by `submit_recorded` has finished.
    pub fn wait_recorded(&self) {
        unsafe { self.device.wait_for_fences(&[self.fence], true, u64::MAX).expect("wait") };
    }

    /// GPU time of the finished submission (ns) from its two timestamps; resets the fence.
    pub fn take_recorded_gpu_ns(&self) -> f64 {
        unsafe {
            self.device.reset_fences(&[self.fence]).expect("reset fence");
            let mask: u64 = if self.ts_valid_bits >= 64 { u64::MAX } else { (1u64 << self.ts_valid_bits) - 1 };
            let mut ts = [0u64; 2];
            self.device
                .get_query_pool_results(self.ts_pool, 0, &mut ts, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT)
                .expect("timestamp results");
            (ts[1].wrapping_sub(ts[0]) & mask) as f64 * self.ts_period_ns
        }
    }

    /// One whole frame both ways: back to back (the GPU clock the size sweeps run at) and once per 16.67 ms,
    /// as a compositor at 60 Hz submits it. Completion is polled, as a compositor does it; with
    /// `with_blocking_wait` the paced run is repeated with a blocking fence wait. Returns the result row.
    pub fn pace(&self, cfg: &Cfg, name: &str, content: &str, with_blocking_wait: bool, prologue: &dyn Fn(vk::CommandBuffer), frame: &dyn Fn(vk::CommandBuffer)) -> serde_json::Value {
        let frames = if cfg.quick { 40 } else { 96 };
        let skip = if cfg.quick { 10 } else { 24 };
        let period = std::time::Duration::from_nanos(16_666_667);
        let back = self.time(cfg.warmup, cfg.reps, true, prologue, frame);
        let b = summarize(&back.gpu_ns);
        let b_mhz = summarize(&back.gt_mhz.iter().map(|m| *m as f64).collect::<Vec<_>>());
        let mut row = serde_json::json!({
            "name": name, "group": "pacing", "load_threads": cfg.load_threads, "content": content,
            "note": "the same frame back to back, and once per 16.67 ms with completion polled (and, where present, with a blocking fence wait)",
            "frames_per_paced_run": frames - skip,
            "back_to_back": { "gpu_ns": b.to_json(), "gt_act_mhz": b_mhz.to_json(), "raw_gpu_ns": back.gpu_ns },
        });
        let mut line = format!("  {name:<46} back to back {:6.3} ms @ {:4.0} MHz", b.median / 1e6, b_mhz.median);
        for (mode, blocking) in [("paced_polling", false), ("paced_blocking_wait", true)] {
            if blocking && !with_blocking_wait {
                continue;
            }
            self.record_timed(prologue, frame);
            let mut gpu_ns = Vec::new();
            let mut mhz = Vec::new();
            let mut done_after_ns = Vec::new();
            let start = Instant::now();
            for f in 0..frames {
                let tick = start + period * f as u32;
                let now = Instant::now();
                if tick > now {
                    std::thread::sleep(tick - now);
                }
                let t0 = Instant::now();
                self.submit_recorded();
                // Read the GPU clock while the frame is running (a third of the way through).
                std::thread::sleep(std::time::Duration::from_nanos((b.median * 0.35) as u64));
                let m = self.gt.act_mhz();
                if blocking {
                    self.wait_recorded();
                } else {
                    while !self.recorded_done() {
                        std::thread::sleep(std::time::Duration::from_micros(200));
                    }
                }
                let waited = t0.elapsed().as_nanos() as f64;
                let ns = self.take_recorded_gpu_ns();
                if f >= skip {
                    gpu_ns.push(ns);
                    mhz.push(m as f64);
                    done_after_ns.push(waited);
                }
            }
            let (g, m, w) = (summarize(&gpu_ns), summarize(&mhz), summarize(&done_after_ns));
            line += &format!("  | {mode} {:6.3} ms (p95 {:6.3}) @ {:4.0} MHz = {:4.2}x", g.median / 1e6, g.p95 / 1e6, m.median, g.median / b.median);
            row[mode] = serde_json::json!({ "gpu_ns": g.to_json(), "gt_act_mhz": m.to_json(), "submit_to_done_ns": w.to_json(), "ratio_to_back_to_back": g.median / b.median, "raw_gpu_ns": gpu_ns, "raw_gt_act_mhz": mhz });
        }
        println!("{line}");
        row
    }

    /// Count the samples that pass in `body` (which must contain exactly one render pass and call `in_pass`
    /// right after beginning it). Untimed; used to turn times into per-pixel costs with exact pixel counts.
    pub fn count_samples(&self, record: &dyn Fn(vk::CommandBuffer, &dyn Fn(vk::CommandBuffer), &dyn Fn(vk::CommandBuffer))) -> u64 {
        unsafe {
            let mut n = [0u64; 1];
            self.one_shot(|cmd| {
                self.device.cmd_reset_query_pool(cmd, self.occ_pool, 0, 1);
                let begin = |c: vk::CommandBuffer| self.device.cmd_begin_query(c, self.occ_pool, 0, vk::QueryControlFlags::PRECISE);
                let end = |c: vk::CommandBuffer| self.device.cmd_end_query(c, self.occ_pool, 0);
                record(cmd, &begin, &end);
            });
            self.device
                .get_query_pool_results(self.occ_pool, 0, &mut n, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT)
                .expect("occlusion result");
            n[0]
        }
    }
}

impl Gpu {
    /// Pick three sizes (n, 2n, 3n) from a short pilot so that the smallest pass takes at least `cfg.min_ms`
    /// of GPU time. `body(cmd, n)` records n units of work.
    pub fn auto_sizes(&self, cfg: &Cfg, max_base: u32, prologue: &dyn Fn(vk::CommandBuffer), body: &dyn Fn(vk::CommandBuffer, u32)) -> Vec<u32> {
        // The pilot only needs a rough per-unit time, but at the clock the measurement will run at.
        let t1 = summarize(&self.time(2, 4, false, prologue, &|c| body(c, 1)).gpu_ns).median;
        let saved = self.warm_ms.replace(0.0);
        let t3 = summarize(&self.time(2, 4, false, prologue, &|c| body(c, 3)).gpu_ns).median;
        self.warm_ms.set(saved);
        let mut per = (t3 - t1) / 2.0;
        if !(per > 0.0) {
            per = (t3 / 3.0).max(1.0);
        }
        let base = ((cfg.min_ms * 1e6 / per).ceil() as u32).clamp(1, max_base.max(1));
        vec![base, base * 2, base * 3]
    }

    /// Measure `body` at each size: `warmup` discarded submissions, then `reps` timed ones.
    pub fn sweep(&self, cfg: &Cfg, sizes: &[u32], units_per_n: f64, prologue: &dyn Fn(vk::CommandBuffer), body: &dyn Fn(vk::CommandBuffer, u32)) -> Series {
        let mut points = Vec::new();
        for &n in sizes {
            let samples = self.time(cfg.warmup, cfg.reps, true, prologue, &|c| body(c, n));
            points.push(SeriesPoint { n: n as f64, units: n as f64 * units_per_n, samples });
        }
        Series { points }
    }
}

fn access_for(layout: vk::ImageLayout) -> vk::AccessFlags {
    match layout {
        vk::ImageLayout::UNDEFINED => vk::AccessFlags::empty(),
        vk::ImageLayout::TRANSFER_DST_OPTIMAL => vk::AccessFlags::TRANSFER_WRITE,
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL => vk::AccessFlags::TRANSFER_READ,
        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL => vk::AccessFlags::SHADER_READ,
        vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL => vk::AccessFlags::COLOR_ATTACHMENT_WRITE | vk::AccessFlags::COLOR_ATTACHMENT_READ,
        vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL | vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL => {
            vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ
        }
        vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL | vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL => vk::AccessFlags::SHADER_READ,
        other => panic!("unhandled layout {other:?}"),
    }
}

fn stage_for(layout: vk::ImageLayout) -> vk::PipelineStageFlags {
    match layout {
        vk::ImageLayout::UNDEFINED => vk::PipelineStageFlags::TOP_OF_PIPE,
        vk::ImageLayout::TRANSFER_DST_OPTIMAL | vk::ImageLayout::TRANSFER_SRC_OPTIMAL => vk::PipelineStageFlags::TRANSFER,
        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL => vk::PipelineStageFlags::FRAGMENT_SHADER,
        vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL => vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
        vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL | vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL => {
            vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS
        }
        vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL | vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL => vk::PipelineStageFlags::FRAGMENT_SHADER,
        other => panic!("unhandled layout {other:?}"),
    }
}

/// Everything the GPU tests need, built once and reused for every load condition.
pub struct Suite<'g> {
    gpu: &'g Gpu,
    ui: Option<ui::Ui<'g>>,
    blur: Option<blur::Blur<'g>>,
    splats: Option<splat::Splats<'g>>,
    world: Option<world::World<'g>>,
    user: Option<user::User<'g>>,
}

impl<'g> Suite<'g> {
    pub fn new(gpu: &'g Gpu) -> Self {
        Self { gpu, ui: None, blur: None, splats: None, world: None, user: None }
    }

    /// Run every wanted GPU test once under the current load condition. Returns the scene description.
    pub fn run(&mut self, cfg: &Cfg, out: &mut Vec<serde_json::Value>) -> serde_json::Value {
        let mut scene = serde_json::Map::new();
        if ["fill/", "fill_4k/", "text/", "vertex/", "mdi/", "copy/", "pacing/"].iter().any(|g| cfg.wants_group(g)) {
            if self.ui.is_none() {
                self.ui = Some(ui::Ui::new(self.gpu, cfg).unwrap_or_else(|e| {
                    eprintln!("cannot set up the 2D tests: {e}");
                    std::process::exit(1)
                }));
            }
            let ui = self.ui.as_ref().unwrap();
            scene.insert("ui".into(), ui.describe());
            ui.fill_tests(cfg, out);
            ui.large_target_tests(cfg, out);
            ui.text_tests(cfg, out);
            ui.vertex_tests(cfg, out);
            ui.mdi_tests(cfg, out);
            ui.copy_tests(cfg, out);
        }
        if cfg.wants_group("blur/") {
            self.blur.get_or_insert_with(|| blur::Blur::new(self.gpu)).run(cfg, out);
        }
        if cfg.wants_group("splat/") {
            self.splats.get_or_insert_with(|| splat::Splats::new(self.gpu)).run(cfg, out);
        }
        if cfg.wants_group("world/") {
            self.world.get_or_insert_with(|| world::World::new(self.gpu)).run(cfg, out);
        }
        if cfg.wants_group("user/") {
            self.user.get_or_insert_with(|| user::User::new(self.gpu)).run(cfg, out);
        }
        // Whole frames back to back and at 60 Hz: every full-frame figure of the report in both forms.
        if cfg.wants_group("pacing/") {
            if let Some(ui) = self.ui.as_ref() {
                ui.pacing_tests(cfg, out);
            }
            self.blur.get_or_insert_with(|| blur::Blur::new(self.gpu)).pacing(cfg, out);
            self.splats.get_or_insert_with(|| splat::Splats::new(self.gpu)).pacing(cfg, out);
            self.world.get_or_insert_with(|| world::World::new(self.gpu)).pacing(cfg, out);
        }
        serde_json::Value::Object(scene)
    }
}

// ── PNG output for visual verification of what each test drew (development aid, never timed) ───────────────

fn crc32(data: &[u8], mut crc: u32) -> u32 {
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    crc
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(data, crc32(kind, 0xFFFF_FFFF)) ^ 0xFFFF_FFFF;
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Write an RGBA8 image as a PNG with stored (uncompressed) deflate blocks.
pub fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity((w as usize * 4 + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * w as usize * 4..(y + 1) * w as usize * 4]);
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        z.push(if chunks.peek().is_none() { 1 } else { 0 });
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &v in &raw {
        a = (a + v as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &ihdr);
    png_chunk(&mut out, b"IDAT", &z);
    png_chunk(&mut out, b"IEND", &[]);
    std::fs::write(path, out)
}

/// Convert a read-back of a BGRA8 target into RGBA8 with opaque alpha for viewing (premultiplied colour over black).
pub fn bgra_to_rgba_opaque(bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bgra.len());
    for p in bgra.chunks_exact(4) {
        out.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    out
}

/// Downscale an RGBA8 image by an integer factor with a box filter (keeps dumped PNGs small).
pub fn downscale(rgba: &[u8], w: u32, h: u32, f: u32) -> (Vec<u8>, u32, u32) {
    let (ow, oh) = (w / f, h / f);
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    for y in 0..oh {
        for x in 0..ow {
            let mut acc = [0u32; 4];
            for dy in 0..f {
                for dx in 0..f {
                    let i = (((y * f + dy) * w + x * f + dx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += rgba[i + c] as u32;
                    }
                }
            }
            let o = ((y * ow + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (acc[c] / (f * f)) as u8;
            }
        }
    }
    (out, ow, oh)
}

/// Crop a rectangle out of an RGBA8 image.
pub fn crop(rgba: &[u8], w: u32, x0: u32, y0: u32, cw: u32, ch: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((cw * ch * 4) as usize);
    for y in y0..y0 + ch {
        let s = ((y * w + x0) * 4) as usize;
        out.extend_from_slice(&rgba[s..s + (cw * 4) as usize]);
    }
    out
}
