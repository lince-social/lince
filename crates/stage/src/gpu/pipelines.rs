//! The closed set of pipelines, created before the first frame (design: G6, `02h` decision 7).
//!
//! Two pipelines per target colour format: the ubershader for every instanced-quad primitive,
//! and the procedural canvas background. Nothing on the frame path creates a pipeline.

use super::device::DeviceShared;
use super::frame::GridParams;
use super::shaders::ShaderSet;
use super::{Gpu, GpuError, GpuResult, VkCtx};
use ash::vk;
use std::sync::Arc;

/// Pipelines for one colour format.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FormatPipelines {
    pub format: vk::Format,
    pub prims: vk::Pipeline,
    pub grid: vk::Pipeline,
    /// The ubershader of spatial views (C5's specialisation).
    pub spatial: vk::Pipeline,
    /// WorldBlit and OverBlit: premultiplied over.
    pub blit: vk::Pipeline,
}

/// Every pipeline the Stage can bind.
pub struct PipelineSet {
    shared: Arc<DeviceShared>,
    pub(crate) layout: vk::PipelineLayout,
    by_format: Vec<FormatPipelines>,
    /// The world passes (C9).
    pub(crate) world: super::world::WorldPipelines,
}

impl std::fmt::Debug for PipelineSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PipelineSet").field("formats", &self.by_format.iter().map(|p| p.format).collect::<Vec<_>>()).finish()
    }
}

struct Module<'a> {
    dev: &'a ash::Device,
    handle: vk::ShaderModule,
}

impl<'a> Module<'a> {
    fn new(dev: &'a ash::Device, words: &[u32]) -> GpuResult<Self> {
        let info = vk::ShaderModuleCreateInfo::default().code(words);
        // SAFETY: `words` is SPIR-V produced by naga for this device's feature set.
        let handle = unsafe { dev.create_shader_module(&info, None) }.ctx("vkCreateShaderModule")?;
        Ok(Module { dev, handle })
    }
}

impl Drop for Module<'_> {
    fn drop(&mut self) {
        // SAFETY: a shader module may be destroyed once pipeline creation has returned.
        unsafe { self.dev.destroy_shader_module(self.handle, None) };
    }
}

impl PipelineSet {
    /// Creates the pipelines for every format in `formats`. Runs on the Prep thread.
    pub fn create(gpu: &Gpu, bindings: &super::bindings::SceneBindings, shaders: &ShaderSet, formats: &[super::target::TargetFormat]) -> GpuResult<PipelineSet> {
        let set_layout = bindings.layout;
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        if (shared.info.max_push_constants_size as usize) < size_of::<GridParams>() {
            return Err(GpuError::Missing("64 bytes of push constants".into()));
        }
        let set_layouts = [set_layout];
        let ranges = [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::FRAGMENT, offset: 0, size: size_of::<GridParams>() as u32 }];
        let layout_info = vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts).push_constant_ranges(&ranges);
        // SAFETY: valid create info; destroyed in Drop.
        let layout = unsafe { dev.create_pipeline_layout(&layout_info, None) }.ctx("vkCreatePipelineLayout")?;
        let world = match super::world::WorldPipelines::create(gpu, &shaders.world) {
            Ok(w) => w,
            Err(e) => {
                // SAFETY: unused layout.
                unsafe { dev.destroy_pipeline_layout(layout, None) };
                return Err(e);
            }
        };
        let mut set = PipelineSet { shared: shared.clone(), layout, by_format: Vec::new(), world };

        let prim_vs = Module::new(dev, &shaders.prim_vs)?;
        let prim_fs = Module::new(dev, &shaders.prim_fs)?;
        let spatial_vs = Module::new(dev, &shaders.spatial_vs)?;
        let spatial_fs = Module::new(dev, &shaders.spatial_fs)?;
        let grid_vs = Module::new(dev, &shaders.grid_vs)?;
        let grid_fs = Module::new(dev, &shaders.grid_fs)?;
        let blit_vs = Module::new(dev, &shaders.blit_vs)?;
        let blit_fs = Module::new(dev, &shaders.blit_fs)?;

        // The hosts' target formats, and the two formats capture passes render in.
        let mut unique: Vec<vk::Format> = Vec::new();
        for f in formats.iter().map(|f| f.0).chain(super::capture::CAPTURE_VK_FORMATS) {
            if !unique.contains(&f) {
                unique.push(f);
            }
        }
        for format in unique {
            let prims = create_pipeline(dev, layout, prim_vs.handle, prim_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_STRIP, true)?;
            // Record each before creating the next, so Drop destroys it if the next one fails.
            set.by_format.push(FormatPipelines { format, prims, grid: vk::Pipeline::null(), spatial: vk::Pipeline::null(), blit: vk::Pipeline::null() });
            let grid = create_pipeline(dev, layout, grid_vs.handle, grid_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_LIST, false)?;
            if let Some(last) = set.by_format.last_mut() {
                last.grid = grid;
            }
            let spatial = create_pipeline(dev, layout, spatial_vs.handle, spatial_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_STRIP, true)?;
            if let Some(last) = set.by_format.last_mut() {
                last.spatial = spatial;
            }
            let blit = create_pipeline(dev, layout, blit_vs.handle, blit_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_LIST, true)?;
            if let Some(last) = set.by_format.last_mut() {
                last.blit = blit;
            }
        }
        Ok(set)
    }

    pub(crate) fn for_format(&self, format: vk::Format) -> Option<FormatPipelines> {
        self.by_format.iter().copied().find(|p| p.format == format)
    }
}

fn create_pipeline(
    dev: &ash::Device,
    layout: vk::PipelineLayout,
    vs: vk::ShaderModule,
    fs: vk::ShaderModule,
    format: vk::Format,
    topology: vk::PrimitiveTopology,
    blend: bool,
) -> GpuResult<vk::Pipeline> {
    let stages = [
        vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vs).name(c"vs_main"),
        vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(fs).name(c"fs_main"),
    ];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(topology);
    let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
    let raster = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
    // Premultiplied `over`, in the target's encoded space (SDR outputs: 02d §9.2).
    let attachment = [vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(blend)
        .src_color_blend_factor(vk::BlendFactor::ONE)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .alpha_blend_op(vk::BlendOp::ADD)
        .color_write_mask(vk::ColorComponentFlags::RGBA)];
    let blend_state = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachment);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let formats = [format];
    let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&multisample)
        .color_blend_state(&blend_state)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push_next(&mut rendering);
    // SAFETY: every structure referenced by `info` lives until the call returns; the modules
    // and the layout are live objects of this device.
    match unsafe { dev.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None) } {
        Ok(p) => Ok(p[0]),
        Err((_, e)) => Err(GpuError::Vk(e, "vkCreateGraphicsPipelines")),
    }
}

impl Drop for PipelineSet {
    fn drop(&mut self) {
        self.shared.wait_idle();
        // SAFETY: the queue is idle, so no command buffer in flight uses these pipelines.
        unsafe {
            for p in &self.by_format {
                for pipeline in [p.prims, p.grid, p.spatial, p.blit] {
                    if pipeline != vk::Pipeline::null() {
                        self.shared.device.destroy_pipeline(pipeline, None);
                    }
                }
            }
            self.shared.device.destroy_pipeline_layout(self.layout, None);
        }
    }
}
