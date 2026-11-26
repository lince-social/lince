//! The closed set of pipelines (design: G6, `02h` decision 7), created by Prep in two steps.
//!
//! Per target colour format: the ubershader for every instanced-quad primitive, the procedural
//! canvas background, the ubershader of spatial views and the world-layer blit; and the world
//! passes. Nothing on the frame path creates a pipeline.
//!
//! **Start-up (DR-24).** The first frame needs only the flat ubershader and the background, for
//! the host's formats: Prep creates those before the first frame. A late Prep step, on a thread
//! of its own, translates and creates the rest — spatial views, world passes, blits, the capture
//! formats — while the first frames are drawn, and the Stage takes them over when they are done
//! ([`PipelineSet::poll_late`]). An output with a spatial view waits for them a period at a time;
//! a capture into a format not made yet fails its frame, which is retried. All of them go through
//! the persisted pipeline cache (`gpu::cache`), saved once the late step is done.

use super::device::DeviceShared;
use super::frame::GridParams;
use super::shaders::{LateShaders, ShaderSet};
use super::{Gpu, GpuError, GpuResult, VkCtx};
use ash::vk;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

/// Pipelines for one colour format. A pipeline the late step has not made yet is null.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FormatPipelines {
    pub format: vk::Format,
    pub prims: vk::Pipeline,
    pub grid: vk::Pipeline,
    /// The ubershader of spatial views (C5's specialisation).
    pub spatial: vk::Pipeline,
    /// WorldBlit and OverBlit: premultiplied over.
    pub blit: vk::Pipeline,
    /// The flat ubershader specialised to the edge stream and to the proxy stream (DR-30); null
    /// until the late step made them, when `prims` draws those commands too.
    pub edges: vk::Pipeline,
    pub rects: vk::Pipeline,
}

impl FormatPipelines {
    fn empty(format: vk::Format) -> Self {
        let n = vk::Pipeline::null();
        FormatPipelines { format, prims: n, grid: n, spatial: n, blit: n, edges: n, rects: n }
    }

    fn all(&self) -> [vk::Pipeline; 6] {
        [self.prims, self.grid, self.spatial, self.blit, self.edges, self.rects]
    }

    /// The pipeline for a command of `class` (`DrawCmd::class`): its specialised one once it
    /// exists, else the general one.
    pub(crate) fn for_class(&self, class: crate::scene::types::CmdClass) -> vk::Pipeline {
        use crate::scene::types::CmdClass;
        let p = match class {
            CmdClass::All => self.prims,
            CmdClass::Edges => self.edges,
            CmdClass::Rects | CmdClass::Rings => self.rects,
        };
        if p == vk::Pipeline::null() { self.prims } else { p }
    }
}

/// What the late Prep step made. Destroys its pipelines unless they were taken over.
struct LateSet {
    shared: Arc<DeviceShared>,
    by_format: Vec<FormatPipelines>,
    world: Option<super::world::WorldPipelines>,
}

impl Drop for LateSet {
    fn drop(&mut self) {
        // SAFETY: pipelines never recorded into any command buffer (the set was not taken over).
        unsafe {
            for p in &self.by_format {
                for pipeline in p.all() {
                    if pipeline != vk::Pipeline::null() {
                        self.shared.device.destroy_pipeline(pipeline, None);
                    }
                }
            }
        }
    }
}

/// The late Prep step while it runs.
struct Late {
    rx: mpsc::Receiver<GpuResult<LateSet>>,
    join: Option<std::thread::JoinHandle<()>>,
}

/// Every pipeline the Stage can bind.
pub struct PipelineSet {
    shared: Arc<DeviceShared>,
    pub(crate) layout: vk::PipelineLayout,
    by_format: Vec<FormatPipelines>,
    /// The world passes (C9): made by the late step.
    pub(crate) world: Option<super::world::WorldPipelines>,
    late: Option<Late>,
    /// The late step failed: spatial views and captures in other formats draw nothing.
    late_error: Option<String>,
}

impl std::fmt::Debug for PipelineSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PipelineSet").field("formats", &self.by_format.iter().map(|p| p.format).collect::<Vec<_>>()).field("late_pending", &self.late.is_some()).finish()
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
    /// Creates the first frame's pipelines for every format in `formats` and starts the late
    /// step for the rest. Runs on the Prep thread.
    pub fn create(gpu: &Gpu, bindings: &super::bindings::SceneBindings, shaders: &ShaderSet, formats: &[super::target::TargetFormat]) -> GpuResult<PipelineSet> {
        let t0 = std::time::Instant::now();
        // The persisted cache: a warm start compiles nothing (gpu::cache).
        let cache = super::cache::PipelineCache::open(&gpu.shared, super::cache::default_path())?;
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        if (shared.info.max_push_constants_size as usize) < size_of::<GridParams>() {
            return Err(GpuError::Missing("64 bytes of push constants".into()));
        }
        let set_layouts = [bindings.layout];
        let ranges = [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::FRAGMENT, offset: 0, size: size_of::<GridParams>() as u32 }];
        let layout_info = vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts).push_constant_ranges(&ranges);
        // SAFETY: valid create info; destroyed in Drop.
        let layout = unsafe { dev.create_pipeline_layout(&layout_info, None) }.ctx("vkCreatePipelineLayout")?;
        let mut set = PipelineSet { shared: shared.clone(), layout, by_format: Vec::new(), world: None, late: None, late_error: None };

        let prim_vs = Module::new(dev, &shaders.prim_vs)?;
        let prim_fs = Module::new(dev, &shaders.prim_fs)?;
        let grid_vs = Module::new(dev, &shaders.grid_vs)?;
        let grid_fs = Module::new(dev, &shaders.grid_fs)?;
        let mut host: Vec<vk::Format> = Vec::new();
        for f in formats.iter().map(|f| f.0) {
            if !host.contains(&f) {
                host.push(f);
            }
        }
        for &format in &host {
            // Record each before creating the next, so Drop destroys it if the next one fails.
            set.by_format.push(FormatPipelines::empty(format));
            let prims = create_pipeline(dev, cache.handle, layout, prim_vs.handle, prim_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_STRIP, true)?;
            if let Some(last) = set.by_format.last_mut() {
                last.prims = prims;
            }
            let grid = create_pipeline(dev, cache.handle, layout, grid_vs.handle, grid_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_LIST, false)?;
            if let Some(last) = set.by_format.last_mut() {
                last.grid = grid;
            }
        }
        super::cache::STARTUP.pipeline_count.store(host.len() as u64 * 2, Ordering::Relaxed);
        super::cache::STARTUP.pipelines_ns.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);

        // The late step: everything else, on its own thread, through the same cache.
        let (tx, rx) = mpsc::channel();
        let (late_gpu, prim) = (gpu.clone(), (shaders.prim_vs.clone(), shaders.prim_fs.clone(), shaders.grid_vs.clone(), shaders.grid_fs.clone()));
        let join = std::thread::Builder::new()
            .name("prep-late".into())
            .spawn(move || {
                let t0 = std::time::Instant::now();
                let made = super::shaders::translate_late().and_then(|late| create_late(&late_gpu, layout, &host, &prim, &late, cache.handle));
                if made.is_ok() {
                    cache.save();
                }
                drop(cache);
                super::cache::STARTUP.late_ns.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
                let _ = tx.send(made);
            })
            .map_err(|e| GpuError::Platform(format!("spawn prep-late: {e}")))?;
        set.late = Some(Late { rx, join: Some(join) });
        Ok(set)
    }

    /// Takes over what the late step made, once it is done. Returns whether every pipeline exists
    /// now (or the late step failed, and nothing more will come). Cheap while it runs: one
    /// channel poll.
    pub(crate) fn poll_late(&mut self) -> bool {
        let Some(late) = self.late.as_mut() else {
            return true;
        };
        let got = match late.rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err(GpuError::Platform("the late prep step stopped".into())),
        };
        if let Some(j) = late.join.take() {
            let _ = j.join();
        }
        self.late = None;
        match got {
            Ok(mut made) => {
                for fp in std::mem::take(&mut made.by_format) {
                    match self.by_format.iter_mut().find(|p| p.format == fp.format) {
                        Some(p) => {
                            p.spatial = fp.spatial;
                            p.blit = fp.blit;
                            p.edges = fp.edges;
                            p.rects = fp.rects;
                        }
                        None => self.by_format.push(fp),
                    }
                }
                self.world = made.world.take();
            }
            Err(e) => self.late_error = Some(e.to_string()),
        }
        true
    }

    /// Why the late step failed, if it did.
    pub fn late_error(&self) -> Option<&str> {
        self.late_error.as_deref()
    }

    /// Blocks until the late step is done (tests and tools that need every pipeline at once).
    pub fn wait_late(&mut self) {
        if let Some(late) = self.late.as_mut()
            && let Some(j) = late.join.take()
        {
            let _ = j.join();
        }
        self.poll_late();
    }

    pub(crate) fn for_format(&self, format: vk::Format) -> Option<FormatPipelines> {
        self.by_format.iter().copied().find(|p| p.format == format)
    }

    /// Whether a capture pass can be recorded in every capture format (the late step made the
    /// formats that are not the host's).
    pub(crate) fn capture_ready(&self) -> bool {
        super::capture::CAPTURE_VK_FORMATS.iter().all(|&f| self.for_format(f).is_some_and(|p| p.prims != vk::Pipeline::null() && p.grid != vk::Pipeline::null()))
    }
}

/// The late step's pipelines: for the host's formats the spatial ubershader and the blit; for the
/// capture formats that are not host formats all four; the world passes.
fn create_late(gpu: &Gpu, layout: vk::PipelineLayout, host: &[vk::Format], prim: &(Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>), late: &LateShaders, cache: vk::PipelineCache) -> GpuResult<LateSet> {
    let shared = gpu.shared.clone();
    let dev = &shared.device;
    let mut set = LateSet { shared: shared.clone(), by_format: Vec::new(), world: None };
    set.world = Some(super::world::WorldPipelines::create(gpu, &late.world, cache)?);
    let spatial_vs = Module::new(dev, &late.spatial_vs)?;
    let spatial_fs = Module::new(dev, &late.spatial_fs)?;
    let blit_vs = Module::new(dev, &late.blit_vs)?;
    let blit_fs = Module::new(dev, &late.blit_fs)?;
    let edges_vs = Module::new(dev, &late.edges_vs)?;
    let edges_fs = Module::new(dev, &late.edges_fs)?;
    let rects_vs = Module::new(dev, &late.rects_vs)?;
    let rects_fs = Module::new(dev, &late.rects_fs)?;
    let mut formats: Vec<vk::Format> = host.to_vec();
    for f in super::capture::CAPTURE_VK_FORMATS {
        if !formats.contains(&f) {
            formats.push(f);
        }
    }
    for format in formats {
        set.by_format.push(FormatPipelines::empty(format));
        let spatial = create_pipeline(dev, cache, layout, spatial_vs.handle, spatial_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_STRIP, true)?;
        if let Some(last) = set.by_format.last_mut() {
            last.spatial = spatial;
        }
        let blit = create_pipeline(dev, cache, layout, blit_vs.handle, blit_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_LIST, true)?;
        if let Some(last) = set.by_format.last_mut() {
            last.blit = blit;
        }
        let edges = create_pipeline(dev, cache, layout, edges_vs.handle, edges_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_STRIP, true)?;
        if let Some(last) = set.by_format.last_mut() {
            last.edges = edges;
        }
        let rects = create_pipeline(dev, cache, layout, rects_vs.handle, rects_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_STRIP, true)?;
        if let Some(last) = set.by_format.last_mut() {
            last.rects = rects;
        }
        if !host.contains(&format) {
            // A capture format only: its flat pipelines too.
            let prim_vs = Module::new(dev, &prim.0)?;
            let prim_fs = Module::new(dev, &prim.1)?;
            let grid_vs = Module::new(dev, &prim.2)?;
            let grid_fs = Module::new(dev, &prim.3)?;
            let prims = create_pipeline(dev, cache, layout, prim_vs.handle, prim_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_STRIP, true)?;
            if let Some(last) = set.by_format.last_mut() {
                last.prims = prims;
            }
            let grid = create_pipeline(dev, cache, layout, grid_vs.handle, grid_fs.handle, format, vk::PrimitiveTopology::TRIANGLE_LIST, false)?;
            if let Some(last) = set.by_format.last_mut() {
                last.grid = grid;
            }
        }
    }
    Ok(set)
}

#[allow(clippy::too_many_arguments, reason = "one pipeline's whole state")]
fn create_pipeline(
    dev: &ash::Device,
    cache: vk::PipelineCache,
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
    match unsafe { dev.create_graphics_pipelines(cache, &[info], None) } {
        Ok(p) => Ok(p[0]),
        Err((_, e)) => Err(GpuError::Vk(e, "vkCreateGraphicsPipelines")),
    }
}

impl Drop for PipelineSet {
    fn drop(&mut self) {
        // The late step creates pipelines with this set's layout: let it finish first (what it
        // made is then destroyed with its `LateSet`).
        if let Some(mut late) = self.late.take()
            && let Some(j) = late.join.take()
        {
            let _ = j.join();
        }
        self.shared.wait_idle();
        // SAFETY: the queue is idle, so no command buffer in flight uses these pipelines; the
        // late step has ended, so nothing creates pipelines with the layout any more.
        unsafe {
            for p in &self.by_format {
                for pipeline in p.all() {
                    if pipeline != vk::Pipeline::null() {
                        self.shared.device.destroy_pipeline(pipeline, None);
                    }
                }
            }
            self.shared.device.destroy_pipeline_layout(self.layout, None);
        }
    }
}
