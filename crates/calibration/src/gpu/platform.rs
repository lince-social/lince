//! Platform facts the design assumes (02 §5 A11, A12, A17; 04c C1, C2): reported exactly as the device states
//! them. Nothing here is timed.

use super::Gpu;
use ash::vk;
use serde_json::{Value, json};
use std::ffi::CStr;

fn b(v: vk::Bool32) -> bool {
    v == vk::TRUE
}

fn version(v: u32) -> String {
    format!("{}.{}.{}", vk::api_version_major(v), vk::api_version_minor(v), vk::api_version_patch(v))
}

fn modifier_name(m: u64) -> String {
    let vendor = m >> 56;
    let code = m & 0x00FF_FFFF_FFFF_FFFF;
    if m == 0 {
        return "LINEAR".into();
    }
    if vendor == 0x01 {
        let name = match code {
            1 => "I915_X_TILED",
            2 => "I915_Y_TILED",
            3 => "I915_Yf_TILED",
            4 => "I915_Y_TILED_CCS",
            5 => "I915_Yf_TILED_CCS",
            6 => "I915_Y_TILED_GEN12_RC_CCS",
            7 => "I915_Y_TILED_GEN12_MC_CCS",
            8 => "I915_Y_TILED_GEN12_RC_CCS_CC",
            9 => "I915_4_TILED",
            10 => "I915_4_TILED_DG2_RC_CCS",
            11 => "I915_4_TILED_DG2_MC_CCS",
            12 => "I915_4_TILED_DG2_RC_CCS_CC",
            13 => "I915_4_TILED_MTL_RC_CCS",
            14 => "I915_4_TILED_MTL_MC_CCS",
            15 => "I915_4_TILED_MTL_RC_CCS_CC",
            16 => "I915_4_TILED_LNL_CCS",
            17 => "I915_4_TILED_BMG_CCS",
            _ => "I915_unknown",
        };
        return name.into();
    }
    format!("vendor{vendor:#x}_code{code:#x}")
}

/// DRM format modifiers the driver offers for a format, with the format features of each.
pub fn drm_modifiers(gpu: &Gpu, format: vk::Format) -> Vec<(u64, u32, vk::FormatFeatureFlags)> {
    if !gpu.has_drm_modifier {
        return Vec::new();
    }
    unsafe {
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
        let mut p2 = vk::FormatProperties2::default().push_next(&mut list);
        gpu.instance.get_physical_device_format_properties2(gpu.pd, format, &mut p2);
        let n = list.drm_format_modifier_count as usize;
        if n == 0 {
            return Vec::new();
        }
        let mut items = vec![vk::DrmFormatModifierPropertiesEXT::default(); n];
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default().drm_format_modifier_properties(&mut items);
        let mut p2 = vk::FormatProperties2::default().push_next(&mut list);
        gpu.instance.get_physical_device_format_properties2(gpu.pd, format, &mut p2);
        let n = list.drm_format_modifier_count as usize;
        items[..n].iter().map(|m| (m.drm_format_modifier, m.drm_format_modifier_plane_count, m.drm_format_modifier_tiling_features)).collect()
    }
}

pub fn facts(gpu: &Gpu) -> Value {
    unsafe {
        let instance_version = gpu.entry.try_enumerate_instance_version().ok().flatten().map(version);
        let has = |n: &str| gpu.device_extensions.iter().any(|e| e == n);

        // Properties.
        let mut p11 = vk::PhysicalDeviceVulkan11Properties::default();
        let mut p12 = vk::PhysicalDeviceVulkan12Properties::default();
        let mut p13 = vk::PhysicalDeviceVulkan13Properties::default();
        let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
        let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut p11).push_next(&mut p12).push_next(&mut p13);
        if has("VK_EXT_physical_device_drm") {
            p2 = p2.push_next(&mut drm);
        }
        gpu.instance.get_physical_device_properties2(gpu.pd, &mut p2);
        let props = p2.properties;
        let lim = props.limits;

        // Features.
        let mut f11 = vk::PhysicalDeviceVulkan11Features::default();
        let mut f12 = vk::PhysicalDeviceVulkan12Features::default();
        let mut f13 = vk::PhysicalDeviceVulkan13Features::default();
        let mut hic = vk::PhysicalDeviceHostImageCopyFeaturesEXT::default();
        let mut gpq = vk::PhysicalDeviceGlobalPriorityQueryFeaturesKHR::default();
        let mut f2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut f11).push_next(&mut f12).push_next(&mut f13);
        if has("VK_EXT_host_image_copy") {
            f2 = f2.push_next(&mut hic);
        }
        if has("VK_KHR_global_priority") || has("VK_EXT_global_priority_query") {
            f2 = f2.push_next(&mut gpq);
        }
        gpu.instance.get_physical_device_features2(gpu.pd, &mut f2);
        let core = f2.features;

        // Queue families, with the global priorities each one offers.
        let n = gpu.instance.get_physical_device_queue_family_properties2_len(gpu.pd);
        let mut prios: Vec<vk::QueueFamilyGlobalPriorityPropertiesKHR> = vec![Default::default(); n];
        let with_prio = has("VK_KHR_global_priority") || has("VK_EXT_global_priority_query");
        let mut qf: Vec<vk::QueueFamilyProperties2> = Vec::with_capacity(n);
        for p in prios.iter_mut() {
            let q = vk::QueueFamilyProperties2::default();
            qf.push(if with_prio { q.push_next(p) } else { q });
        }
        gpu.instance.get_physical_device_queue_family_properties2(gpu.pd, &mut qf);
        let families: Vec<Value> = qf
            .iter()
            .enumerate()
            .map(|(i, q)| {
                let p = q.queue_family_properties;
                json!({
                    "index": i,
                    "flags": format!("{:?}", p.queue_flags),
                    "queue_count": p.queue_count,
                    "timestamp_valid_bits": p.timestamp_valid_bits,
                })
            })
            .collect();
        drop(qf);
        let family_priorities: Vec<Value> = prios
            .iter()
            .map(|p| {
                let list: Vec<String> = p.priorities[..p.priority_count as usize].iter().map(|x| format!("{x:?}")).collect();
                json!(list)
            })
            .collect();

        // External semaphore and fence handle types.
        let sem = |ty: vk::ExternalSemaphoreHandleTypeFlags| {
            let info = vk::PhysicalDeviceExternalSemaphoreInfo::default().handle_type(ty);
            let mut out = vk::ExternalSemaphoreProperties::default();
            gpu.instance.get_physical_device_external_semaphore_properties(gpu.pd, &info, &mut out);
            json!({
                "exportable": out.external_semaphore_features.contains(vk::ExternalSemaphoreFeatureFlags::EXPORTABLE),
                "importable": out.external_semaphore_features.contains(vk::ExternalSemaphoreFeatureFlags::IMPORTABLE),
                "compatible_handle_types": format!("{:?}", out.compatible_handle_types),
            })
        };
        let fen = |ty: vk::ExternalFenceHandleTypeFlags| {
            let info = vk::PhysicalDeviceExternalFenceInfo::default().handle_type(ty);
            let mut out = vk::ExternalFenceProperties::default();
            gpu.instance.get_physical_device_external_fence_properties(gpu.pd, &info, &mut out);
            json!({
                "exportable": out.external_fence_features.contains(vk::ExternalFenceFeatureFlags::EXPORTABLE),
                "importable": out.external_fence_features.contains(vk::ExternalFenceFeatureFlags::IMPORTABLE),
                "compatible_handle_types": format!("{:?}", out.compatible_handle_types),
            })
        };

        // DRM modifiers for the formats a compositor scans out, composes into and imports.
        let formats = [
            ("B8G8R8A8_UNORM", vk::Format::B8G8R8A8_UNORM),
            ("B8G8R8A8_SRGB", vk::Format::B8G8R8A8_SRGB),
            ("R8G8B8A8_UNORM", vk::Format::R8G8B8A8_UNORM),
            ("A2R10G10B10_UNORM_PACK32", vk::Format::A2R10G10B10_UNORM_PACK32),
            ("A2B10G10R10_UNORM_PACK32", vk::Format::A2B10G10R10_UNORM_PACK32),
            ("R16G16B16A16_SFLOAT", vk::Format::R16G16B16A16_SFLOAT),
            ("G8_B8R8_2PLANE_420_UNORM (NV12)", vk::Format::G8_B8R8_2PLANE_420_UNORM),
            ("R8_UNORM", vk::Format::R8_UNORM),
            ("R8G8_UNORM", vk::Format::R8G8_UNORM),
        ];
        let mut modifiers = serde_json::Map::new();
        for (name, f) in formats {
            let list: Vec<Value> = super::platform::drm_modifiers(gpu, f)
                .into_iter()
                .map(|(m, planes, feats)| {
                    json!({
                        "modifier": format!("{m:#018x}"),
                        "name": modifier_name(m),
                        "planes": planes,
                        "colour_attachment": feats.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT),
                        "colour_attachment_blend": feats.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND),
                        "sampled": feats.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE),
                        "sampled_linear_filter": feats.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR),
                        "disjoint": feats.contains(vk::FormatFeatureFlags::DISJOINT),
                        "features": format!("{feats:?}"),
                    })
                })
                .collect();
            modifiers.insert(name.to_string(), Value::Array(list));
        }

        let ext = |name: &str| -> Value {
            let v = gpu.instance.enumerate_device_extension_properties(gpu.pd).unwrap_or_default();
            match v.iter().find(|e| CStr::from_ptr(e.extension_name.as_ptr()).to_str() == Ok(name)) {
                Some(e) => json!({ "present": true, "spec_version": e.spec_version }),
                None => json!({ "present": false }),
            }
        };
        let wanted_exts = [
            "VK_EXT_image_drm_format_modifier",
            "VK_EXT_external_memory_dma_buf",
            "VK_KHR_external_memory_fd",
            "VK_KHR_external_semaphore_fd",
            "VK_KHR_external_fence_fd",
            "VK_KHR_global_priority",
            "VK_EXT_global_priority",
            "VK_EXT_global_priority_query",
            "VK_EXT_host_image_copy",
            "VK_EXT_queue_family_foreign",
            "VK_EXT_physical_device_drm",
            "VK_KHR_image_format_list",
            "VK_EXT_descriptor_indexing",
            "VK_KHR_draw_indirect_count",
            "VK_KHR_shader_draw_parameters",
            "VK_KHR_dynamic_rendering",
            "VK_KHR_synchronization2",
            "VK_KHR_timeline_semaphore",
            "VK_EXT_multi_draw",
            "VK_KHR_sampler_ycbcr_conversion",
            "VK_EXT_4444_formats",
            "VK_KHR_present_wait",
            "VK_EXT_calibrated_timestamps",
            "VK_KHR_calibrated_timestamps",
            "VK_EXT_memory_budget",
            "VK_EXT_external_memory_host",
            "VK_KHR_maintenance5",
            "VK_KHR_maintenance6",
            "VK_EXT_swapchain_colorspace",
            "VK_EXT_hdr_metadata",
            "VK_KHR_incremental_present",
            "VK_KHR_swapchain",
            "VK_KHR_push_descriptor",
            "VK_EXT_mesh_shader",
            "VK_KHR_fragment_shading_rate",
            "VK_EXT_graphics_pipeline_library",
            "VK_EXT_shader_object",
        ];
        let mut exts = serde_json::Map::new();
        for e in wanted_exts {
            exts.insert(e.to_string(), ext(e));
        }

        let heaps: Vec<Value> = (0..gpu.mem_props.memory_heap_count as usize)
            .map(|i| json!({ "size_mib": gpu.mem_props.memory_heaps[i].size / (1 << 20), "flags": format!("{:?}", gpu.mem_props.memory_heaps[i].flags) }))
            .collect();
        let types: Vec<Value> = (0..gpu.mem_props.memory_type_count as usize)
            .map(|i| json!({ "heap": gpu.mem_props.memory_types[i].heap_index, "flags": format!("{:?}", gpu.mem_props.memory_types[i].property_flags) }))
            .collect();

        json!({
            "instance_version": instance_version,
            "instance_layers_available": gpu.instance_layers,
            "validation_layer_enabled": gpu.validation,
            "device": {
                "name": gpu.device_name(),
                "type": format!("{:?}", props.device_type),
                "vendor_id": format!("{:#06x}", props.vendor_id),
                "device_id": format!("{:#06x}", props.device_id),
                "api_version": version(props.api_version),
                "driver_version_raw": props.driver_version,
                "driver_id": format!("{:?}", p12.driver_id),
                "driver_name": CStr::from_ptr(p12.driver_name.as_ptr()).to_string_lossy(),
                "driver_info": CStr::from_ptr(p12.driver_info.as_ptr()).to_string_lossy(),
                "conformance_version": format!("{}.{}.{}.{}", p12.conformance_version.major, p12.conformance_version.minor, p12.conformance_version.subminor, p12.conformance_version.patch),
                "drm": if has("VK_EXT_physical_device_drm") { json!({
                    "has_primary": b(drm.has_primary), "has_render": b(drm.has_render),
                    "primary": format!("{}:{}", drm.primary_major, drm.primary_minor),
                    "render": format!("{}:{}", drm.render_major, drm.render_minor) }) } else { Value::Null },
            },
            "queue_families": families,
            "queue_family_global_priorities": family_priorities,
            "timestamps": {
                "timestamp_period_ns": lim.timestamp_period,
                "timestamp_compute_and_graphics": b(lim.timestamp_compute_and_graphics),
                "graphics_family_valid_bits": gpu.ts_valid_bits,
                "wrap_seconds": (2f64.powi(gpu.ts_valid_bits.min(63) as i32) * lim.timestamp_period as f64) / 1e9,
            },
            "features": {
                "multi_draw_indirect": b(core.multi_draw_indirect),
                "draw_indirect_first_instance": b(core.draw_indirect_first_instance),
                "shader_draw_parameters": b(f11.shader_draw_parameters),
                "draw_indirect_count": b(f12.draw_indirect_count),
                "descriptor_indexing": b(f12.descriptor_indexing),
                "runtime_descriptor_array": b(f12.runtime_descriptor_array),
                "descriptor_binding_partially_bound": b(f12.descriptor_binding_partially_bound),
                "descriptor_binding_variable_descriptor_count": b(f12.descriptor_binding_variable_descriptor_count),
                "descriptor_binding_update_unused_while_pending": b(f12.descriptor_binding_update_unused_while_pending),
                "descriptor_binding_sampled_image_update_after_bind": b(f12.descriptor_binding_sampled_image_update_after_bind),
                "descriptor_binding_storage_buffer_update_after_bind": b(f12.descriptor_binding_storage_buffer_update_after_bind),
                "descriptor_binding_uniform_buffer_update_after_bind": b(f12.descriptor_binding_uniform_buffer_update_after_bind),
                "shader_sampled_image_array_non_uniform_indexing": b(f12.shader_sampled_image_array_non_uniform_indexing),
                "shader_storage_buffer_array_non_uniform_indexing": b(f12.shader_storage_buffer_array_non_uniform_indexing),
                "shader_sampled_image_array_dynamic_indexing": b(core.shader_sampled_image_array_dynamic_indexing),
                "shader_storage_buffer_array_dynamic_indexing": b(core.shader_storage_buffer_array_dynamic_indexing),
                "timeline_semaphore": b(f12.timeline_semaphore),
                "host_query_reset": b(f12.host_query_reset),
                "buffer_device_address": b(f12.buffer_device_address),
                "sampler_ycbcr_conversion": b(f11.sampler_ycbcr_conversion),
                "multiview": b(f11.multiview),
                "dynamic_rendering": b(f13.dynamic_rendering),
                "synchronization2": b(f13.synchronization2),
                "maintenance4": b(f13.maintenance4),
                "pipeline_creation_cache_control": b(f13.pipeline_creation_cache_control),
                "occlusion_query_precise": b(core.occlusion_query_precise),
                "pipeline_statistics_query": b(core.pipeline_statistics_query),
                "sampler_anisotropy": b(core.sampler_anisotropy),
                "dual_src_blend": b(core.dual_src_blend),
                "independent_blend": b(core.independent_blend),
                "depth_clamp": b(core.depth_clamp),
                "texture_compression_bc": b(core.texture_compression_bc),
                "shader_float64": b(core.shader_float64),
                "shader_int16": b(core.shader_int16),
                "host_image_copy": if has("VK_EXT_host_image_copy") { json!(b(hic.host_image_copy)) } else { Value::Null },
                "global_priority_query": if with_prio { json!(b(gpq.global_priority_query)) } else { Value::Null },
            },
            "limits": {
                "max_per_stage_descriptor_update_after_bind_sampled_images": p12.max_per_stage_descriptor_update_after_bind_sampled_images,
                "max_descriptor_set_update_after_bind_sampled_images": p12.max_descriptor_set_update_after_bind_sampled_images,
                "max_per_stage_descriptor_update_after_bind_storage_buffers": p12.max_per_stage_descriptor_update_after_bind_storage_buffers,
                "max_descriptor_set_update_after_bind_storage_buffers": p12.max_descriptor_set_update_after_bind_storage_buffers,
                "max_per_stage_descriptor_update_after_bind_samplers": p12.max_per_stage_descriptor_update_after_bind_samplers,
                "max_update_after_bind_descriptors_in_all_pools": p12.max_update_after_bind_descriptors_in_all_pools,
                "max_per_stage_update_after_bind_resources": p12.max_per_stage_update_after_bind_resources,
                "max_per_stage_descriptor_sampled_images": lim.max_per_stage_descriptor_sampled_images,
                "max_per_stage_descriptor_storage_buffers": lim.max_per_stage_descriptor_storage_buffers,
                "max_descriptor_set_sampled_images": lim.max_descriptor_set_sampled_images,
                "max_descriptor_set_storage_buffers": lim.max_descriptor_set_storage_buffers,
                "max_bound_descriptor_sets": lim.max_bound_descriptor_sets,
                "max_storage_buffer_range": lim.max_storage_buffer_range,
                "max_uniform_buffer_range": lim.max_uniform_buffer_range,
                "max_buffer_size": p13.max_buffer_size,
                "max_draw_indirect_count": lim.max_draw_indirect_count,
                "max_push_constants_size": lim.max_push_constants_size,
                "max_image_dimension_2d": lim.max_image_dimension2_d,
                "max_framebuffer_width": lim.max_framebuffer_width,
                "max_framebuffer_height": lim.max_framebuffer_height,
                "max_image_array_layers": lim.max_image_array_layers,
                "max_sampler_anisotropy": lim.max_sampler_anisotropy,
                "max_memory_allocation_count": lim.max_memory_allocation_count,
                "max_memory_allocation_size": p11.max_memory_allocation_size,
                "max_vertex_input_attributes": lim.max_vertex_input_attributes,
                "max_vertex_output_components": lim.max_vertex_output_components,
                "max_fragment_input_components": lim.max_fragment_input_components,
                "min_storage_buffer_offset_alignment": lim.min_storage_buffer_offset_alignment,
                "min_uniform_buffer_offset_alignment": lim.min_uniform_buffer_offset_alignment,
                "non_coherent_atom_size": lim.non_coherent_atom_size,
                "sub_pixel_precision_bits": lim.sub_pixel_precision_bits,
                "optimal_buffer_copy_offset_alignment": lim.optimal_buffer_copy_offset_alignment,
            },
            "extensions": Value::Object(exts),
            "device_extension_count": gpu.device_extensions.len(),
            "external_semaphore": {
                "SYNC_FD": sem(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD),
                "OPAQUE_FD": sem(vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_FD),
            },
            "external_fence": {
                "SYNC_FD": fen(vk::ExternalFenceHandleTypeFlags::SYNC_FD),
                "OPAQUE_FD": fen(vk::ExternalFenceHandleTypeFlags::OPAQUE_FD),
            },
            "drm_format_modifiers": Value::Object(modifiers),
            "memory": { "heaps": heaps, "types": types },
        })
    }
}
