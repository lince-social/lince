use super::device::DeviceShared;
use super::frame::GridParams;
use super::shaders::ShaderSet;
use super::{Gpu, GpuError, GpuResult, VkCtx};
use ash::vk;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

#[derive(Clone, Copy, Debug)]
pub(crate) struct FormatPipelines {
    pub format: vk::Format,
    pub prims: vk::Pipeline,
    pub grid: vk::Pipeline,
    pub spatial: vk::Pipeline,
    pub blit: vk::Pipeline,
    pub edges: vk::Pipeline,
    pub rects: vk::Pipeline,
}

impl FormatPipelines {
    fn empty(format: vk::Format) -> Self {
        let n = vk::Pipeline::null();
        FormatPipelines {
            format,
            prims: n,
            grid: n,
            spatial: n,
            blit: n,
            edges: n,
            rects: n,
        }
    }

    fn all(&self) -> [vk::Pipeline; 6] {
        [
            self.prims,
            self.grid,
            self.spatial,
            self.blit,
            self.edges,
            self.rects,
        ]
    }

    pub(crate) fn for_class(&self, class: crate::scene::types::CmdClass) -> vk::Pipeline {
        use crate::scene::types::CmdClass;
        let p = match class {
            CmdClass::All => self.prims,
            CmdClass::Edges => self.edges,
            CmdClass::Rects | CmdClass::Rings => self.rects,
        };
        if p == vk::Pipeline::null() {
            self.prims
        } else {
            p
        }
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Flat = 0,
    World = 1,
    Capture = 2,
}

const STEPS: [Step; 3] = [Step::Flat, Step::World, Step::Capture];

type FlatSpirv = (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>);

struct Late {
    step: Step,
    rx: mpsc::Receiver<GpuResult<LateSet>>,
    join: Option<std::thread::JoinHandle<()>>,
}

pub struct PipelineSet {
    shared: Arc<DeviceShared>,
    pub(crate) layout: vk::PipelineLayout,
    by_format: Vec<FormatPipelines>,
    pub(crate) world: Option<super::world::WorldPipelines>,
    late: Option<Late>,
    late_error: Option<String>,
    gpu: Gpu,
    cache: Arc<super::cache::PipelineCache>,
    host: Vec<vk::Format>,
    prim: Arc<FlatSpirv>,
    wanted: [bool; 3],
    made: [bool; 3],
}

impl std::fmt::Debug for PipelineSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PipelineSet")
            .field(
                "formats",
                &self.by_format.iter().map(|p| p.format).collect::<Vec<_>>(),
            )
            .field("late_pending", &self.late.is_some())
            .finish()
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
        let handle =
            unsafe { dev.create_shader_module(&info, None) }.ctx("vkCreateShaderModule")?;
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
    pub fn create(
        gpu: &Gpu,
        bindings: &super::bindings::SceneBindings,
        shaders: &ShaderSet,
        formats: &[super::target::TargetFormat],
    ) -> GpuResult<PipelineSet> {
        let t0 = std::time::Instant::now();
        let cache = super::cache::PipelineCache::open(&gpu.shared)?;
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        if (shared.info.max_push_constants_size as usize) < size_of::<GridParams>() {
            return Err(GpuError::Missing("64 bytes of push constants".into()));
        }
        let set_layouts = [bindings.layout];
        let ranges = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::FRAGMENT,
            offset: 0,
            size: size_of::<GridParams>() as u32,
        }];
        let layout_info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&set_layouts)
            .push_constant_ranges(&ranges);
        // SAFETY: valid create info; destroyed in Drop.
        let layout = unsafe { dev.create_pipeline_layout(&layout_info, None) }
            .ctx("vkCreatePipelineLayout")?;
        let mut host: Vec<vk::Format> = Vec::new();
        for f in formats.iter().map(|f| f.0) {
            if !host.contains(&f) {
                host.push(f);
            }
        }
        let prim = Arc::new((
            shaders.prim_vs.clone(),
            shaders.prim_fs.clone(),
            shaders.grid_vs.clone(),
            shaders.grid_fs.clone(),
        ));
        let mut set = PipelineSet {
            shared: shared.clone(),
            layout,
            by_format: Vec::new(),
            world: None,
            late: None,
            late_error: None,
            gpu: gpu.clone(),
            cache: Arc::new(cache),
            host: host.clone(),
            prim,
            wanted: [false; 3],
            made: [false; 3],
        };
        let cache = set.cache.clone();

        let prim_vs = Module::new(dev, &shaders.prim_vs)?;
        let prim_fs = Module::new(dev, &shaders.prim_fs)?;
        let grid_vs = Module::new(dev, &shaders.grid_vs)?;
        let grid_fs = Module::new(dev, &shaders.grid_fs)?;
        for &format in &host {
            set.by_format.push(FormatPipelines::empty(format));
            let prims = create_pipeline(
                dev,
                cache.handle,
                layout,
                prim_vs.handle,
                prim_fs.handle,
                format,
                vk::PrimitiveTopology::TRIANGLE_STRIP,
                true,
            )?;
            if let Some(last) = set.by_format.last_mut() {
                last.prims = prims;
            }
            let grid = create_pipeline(
                dev,
                cache.handle,
                layout,
                grid_vs.handle,
                grid_fs.handle,
                format,
                vk::PrimitiveTopology::TRIANGLE_LIST,
                false,
            )?;
            if let Some(last) = set.by_format.last_mut() {
                last.grid = grid;
            }
        }
        super::cache::STARTUP
            .pipeline_count
            .store(host.len() as u64 * 2, Ordering::Relaxed);
        super::cache::STARTUP
            .pipelines_ns
            .store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);

        drop(cache);
        set.wanted[Step::Flat as usize] = true;
        set.start(Step::Flat)?;
        Ok(set)
    }

    fn start(&mut self, step: Step) -> GpuResult<()> {
        let (tx, rx) = mpsc::channel();
        let (gpu, cache, host, prim, layout) = (
            self.gpu.clone(),
            self.cache.clone(),
            self.host.clone(),
            self.prim.clone(),
            self.layout,
        );
        let join = std::thread::Builder::new()
            .name("prep-late".into())
            .spawn(move || {
                let t0 = std::time::Instant::now();
                let made = make_step(&gpu, layout, &host, &prim, cache.handle, step);
                if made.is_ok() {
                    cache.save();
                }
                if step == Step::Flat {
                    super::cache::STARTUP
                        .late_ns
                        .store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
                }
                let _ = tx.send(made);
            })
            .map_err(|e| GpuError::Platform(format!("spawn prep-late: {e}")))?;
        self.late = Some(Late {
            step,
            rx,
            join: Some(join),
        });
        Ok(())
    }

    pub(crate) fn want_world(&mut self) {
        self.want(Step::World);
    }

    pub(crate) fn want_capture(&mut self) {
        self.want(Step::Capture);
    }

    fn want(&mut self, step: Step) {
        if !self.wanted[step as usize] {
            self.wanted[step as usize] = true;
            self.poll_late();
        }
    }

    pub(crate) fn world_made(&self) -> bool {
        self.made[Step::World as usize]
    }

    fn take_over(&mut self, mut made: LateSet) {
        for fp in std::mem::take(&mut made.by_format) {
            match self.by_format.iter_mut().find(|p| p.format == fp.format) {
                Some(p) => {
                    for (have, new) in [
                        (&mut p.prims, fp.prims),
                        (&mut p.grid, fp.grid),
                        (&mut p.spatial, fp.spatial),
                        (&mut p.blit, fp.blit),
                        (&mut p.edges, fp.edges),
                        (&mut p.rects, fp.rects),
                    ] {
                        if *have == vk::Pipeline::null() {
                            *have = new;
                        } else if new != vk::Pipeline::null() {
                            // SAFETY: never recorded: this set already had one for the slot.
                            unsafe { self.shared.device.destroy_pipeline(new, None) };
                        }
                    }
                }
                None => self.by_format.push(fp),
            }
        }
        if self.world.is_none() {
            self.world = made.world.take();
        }
    }

    pub(crate) fn poll_late(&mut self) -> bool {
        if let Some(late) = self.late.as_mut() {
            let got = match late.rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(GpuError::Platform("a prep step stopped".into()))
                }
            };
            let step = late.step;
            if let Some(j) = late.join.take() {
                let _ = j.join();
            }
            self.late = None;
            self.made[step as usize] = true;
            match got {
                Ok(made) => self.take_over(made),
                Err(e) => self.late_error = Some(e.to_string()),
            }
        }
        if let Some(step) = STEPS
            .into_iter()
            .find(|&s| self.wanted[s as usize] && !self.made[s as usize])
        {
            if let Err(e) = self.start(step) {
                self.made[step as usize] = true;
                self.late_error = Some(e.to_string());
                return self.poll_late();
            }
            return false;
        }
        true
    }

    pub fn late_error(&self) -> Option<&str> {
        self.late_error.as_deref()
    }

    pub fn wait_late(&mut self) {
        self.wanted = [true; 3];
        loop {
            if let Some(late) = self.late.as_mut()
                && let Some(j) = late.join.take()
            {
                let _ = j.join();
            }
            if self.poll_late() {
                return;
            }
        }
    }

    pub(crate) fn for_format(&self, format: vk::Format) -> Option<FormatPipelines> {
        self.by_format.iter().copied().find(|p| p.format == format)
    }

    pub(crate) fn capture_ready(&self) -> bool {
        super::capture::CAPTURE_VK_FORMATS.iter().all(|&f| {
            self.for_format(f)
                .is_some_and(|p| p.prims != vk::Pipeline::null() && p.grid != vk::Pipeline::null())
        })
    }

    pub(crate) fn backdrop_ready(&self, format: vk::Format) -> bool {
        self.for_format(format).is_some_and(|p| {
            p.prims != vk::Pipeline::null()
                && p.grid != vk::Pipeline::null()
                && p.blit != vk::Pipeline::null()
        })
    }
}

fn make_step(
    gpu: &Gpu,
    layout: vk::PipelineLayout,
    host: &[vk::Format],
    prim: &FlatSpirv,
    cache: vk::PipelineCache,
    step: Step,
) -> GpuResult<LateSet> {
    let shared = gpu.shared.clone();
    let dev = &shared.device;
    let mut set = LateSet {
        shared: shared.clone(),
        by_format: Vec::new(),
        world: None,
    };
    let (flat, spatial, world) = match step {
        Step::Flat => (true, false, false),
        Step::World => (false, true, true),
        Step::Capture => (true, true, false),
    };
    let late = super::shaders::translate_late_for(flat, spatial, world)?;
    if let Some(w) = &late.world {
        set.world = Some(super::world::WorldPipelines::create(gpu, w, cache)?);
    }
    let formats: Vec<vk::Format> = match step {
        Step::Flat | Step::World => host.to_vec(),
        Step::Capture => super::capture::CAPTURE_VK_FORMATS
            .into_iter()
            .filter(|f| !host.contains(f))
            .collect(),
    };
    let module = |words: &Vec<u32>| -> GpuResult<Option<Module<'_>>> {
        if words.is_empty() {
            Ok(None)
        } else {
            Module::new(dev, words).map(Some)
        }
    };
    let (spatial_vs, spatial_fs, blit_vs, blit_fs) = (
        module(&late.spatial_vs)?,
        module(&late.spatial_fs)?,
        module(&late.blit_vs)?,
        module(&late.blit_fs)?,
    );
    let (edges_vs, edges_fs, rects_vs, rects_fs) = (
        module(&late.edges_vs)?,
        module(&late.edges_fs)?,
        module(&late.rects_vs)?,
        module(&late.rects_fs)?,
    );
    let flat_mods = if step == Step::Capture {
        Some((
            Module::new(dev, &prim.0)?,
            Module::new(dev, &prim.1)?,
            Module::new(dev, &prim.2)?,
            Module::new(dev, &prim.3)?,
        ))
    } else {
        None
    };
    let strip = vk::PrimitiveTopology::TRIANGLE_STRIP;
    for format in formats {
        set.by_format.push(FormatPipelines::empty(format));
        let make = |vs: &Option<Module<'_>>,
                    fs: &Option<Module<'_>>,
                    topology: vk::PrimitiveTopology,
                    blend: bool|
         -> GpuResult<vk::Pipeline> {
            match (vs, fs) {
                (Some(vs), Some(fs)) => create_pipeline(
                    dev, cache, layout, vs.handle, fs.handle, format, topology, blend,
                ),
                _ => Ok(vk::Pipeline::null()),
            }
        };
        let spatial = make(&spatial_vs, &spatial_fs, strip, true)?;
        if let Some(last) = set.by_format.last_mut() {
            last.spatial = spatial;
        }
        let blit = make(
            &blit_vs,
            &blit_fs,
            vk::PrimitiveTopology::TRIANGLE_LIST,
            true,
        )?;
        if let Some(last) = set.by_format.last_mut() {
            last.blit = blit;
        }
        let edges = make(&edges_vs, &edges_fs, strip, true)?;
        if let Some(last) = set.by_format.last_mut() {
            last.edges = edges;
        }
        let rects = make(&rects_vs, &rects_fs, strip, true)?;
        if let Some(last) = set.by_format.last_mut() {
            last.rects = rects;
        }
        if let Some((prim_vs, prim_fs, grid_vs, grid_fs)) = &flat_mods {
            let prims = create_pipeline(
                dev,
                cache,
                layout,
                prim_vs.handle,
                prim_fs.handle,
                format,
                strip,
                true,
            )?;
            if let Some(last) = set.by_format.last_mut() {
                last.prims = prims;
            }
            let grid = create_pipeline(
                dev,
                cache,
                layout,
                grid_vs.handle,
                grid_fs.handle,
                format,
                vk::PrimitiveTopology::TRIANGLE_LIST,
                false,
            )?;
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
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vs)
            .name(c"vs_main"),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(fs)
            .name(c"fs_main"),
    ];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(topology);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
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
    let mut rendering =
        vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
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
            self.shared
                .device
                .destroy_pipeline_layout(self.layout, None);
        }
    }
}
