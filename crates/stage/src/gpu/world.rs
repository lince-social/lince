//! The 3D world on the Stage's one device (design: `04c` C9.1–C9.2; the World workstream's
//! `lince_world::shaders` describes every pass, DECISIONS.md W-01): the world pipelines, made by
//! Prep with the others (G6); the world's buffers and its descriptor set; one world layer per
//! spatial view (colour, depth and `over`); a splat cloud's arena, chunk table and colour stream,
//! and per view and cloud the order the worker sorted.
//!
//! What a spatial frame records, in order (C9.2): the staged copies of the world's tables, mesh
//! uploads and splat chunks (G3); the opaque pass into the layer's colour and depth at scale `s`,
//! the ground after it; the `over` pass of the splats into `over` at `s · over_scale`, each
//! fragment tested against the layer's depth; then, in the output pass, WorldBlit, the faces
//! through the spatial ubershader (each fragment tested against the layer's depth), OverBlit. Only
//! a stale layer is redrawn: typing on a face in a still 3D view records no world pass.

use super::device::DeviceShared;
use super::frame::WorldRecorder;
use super::memory::{Buffer, MemoryKind};
use super::{Gpu, GpuError, GpuResult, VkCtx};
use ash::vk;
use lince_world::gpu::{
    DrawIndexed, HOLE_SLOTS, HOLE_WORDS, INSTANCE_LIST_CAPACITY, MAX_SHADOWS, MAX_WORLD_TEXTURES,
    MaterialGpu, ObjectGpu, ShadowViewGpu, SplatChunkGpu, SplatViewGpu, Vertex, WorldViewGpu,
};
use lince_world::shaders::{Binding, BindingKind, Blend, Compare, Cull, PassDesc, Topology};
use std::sync::Arc;

pub mod effect;
pub mod flat;
/// A mesh effect's body drawn again by the GPU each frame (render's DR-117; gated: `mesh-motion`).
pub mod motion;

/// Formats of the world layer (`lince_world::shaders::formats`).
pub const LAYER_COLOUR: vk::Format = vk::Format::R8G8B8A8_SRGB;
/// The same image read raw by WorldBlit: the scene blends in encoded space.
pub const LAYER_COLOUR_RAW: vk::Format = vk::Format::R8G8B8A8_UNORM;
pub const LAYER_DEPTH: vk::Format = vk::Format::D32_SFLOAT;
/// `over`: premultiplied and display-referred, as splats were trained to blend (World W-44).
pub const OVER_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
/// Side of a shadow map.
pub const SHADOW_SIZE: u32 = 1024;
/// Sky behind the world: premultiplied, encoded (the layer's sRGB attachment encodes the clear
/// value, so this is given in linear light).
pub const SKY: [f32; 4] = [0.010, 0.012, 0.018, 1.0];
/// The largest `over_scale` of the tiers (C9.3): `over` is allocated at this share of the view.
pub const OVER_ALLOC: f32 = 0.5;
/// Rows of a cloud's chunk table: every slot a residency can hand out (an order key's high half).
pub const CHUNK_SLOTS: u64 = 1 << 16;

/// Which of a world's large allocations are made mapped (DW-26): on an integrated GPU or a CPU
/// device (one memory) its buffers and images take a host-visible device-local type and are given
/// their pages where they are made — on the 3D worker — instead of in the first submission that
/// names them (render's DR-76; on i915 that submission allocates and clears every page of a new
/// buffer object: 10–11 ms of a 3D workspace's first frame). A discrete GPU keeps device-only
/// memory. `LINCE_STAGE_WORLD_MAPPED=off` maps neither, `=buffers` the buffers alone
/// (before-and-after runs). `(buffers, images)`.
pub(crate) fn world_mapped(gpu: &Gpu) -> (bool, bool) {
    static MODE: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();
    let (buffers, images) =
        *MODE.get_or_init(
            || match std::env::var("LINCE_STAGE_WORLD_MAPPED").as_deref() {
                Ok("off") => (false, false),
                Ok("buffers") => (true, false),
                _ => (true, true),
            },
        );
    let one_memory = matches!(
        gpu.shared.info.device_type.as_str(),
        "INTEGRATED_GPU" | "CPU"
    );
    (buffers && one_memory, images && one_memory)
}

/// A buffer of the 3D world: mapped where [`world_mapped`] says (render's `Buffer::new` then
/// pre-faults it on the calling thread, DR-76), device-only otherwise or where no such memory type
/// exists (a discrete GPU without a resizable BAR).
#[track_caller]
fn world_buffer(gpu: &Gpu, size: u64, usage: vk::BufferUsageFlags) -> GpuResult<Buffer> {
    if world_mapped(gpu).0 {
        match Buffer::new(gpu, size, usage, MemoryKind::DeviceMapped) {
            Err(GpuError::Missing(_)) => {}
            made => return made,
        }
    }
    Buffer::new(gpu, size, usage, MemoryKind::DeviceOnly)
}

/// SPIR-V of the world passes the Stage records today.
#[derive(Clone, Debug)]
pub struct WorldShaders {
    pub opaque_vs: Vec<u32>,
    pub opaque_fs: Vec<u32>,
    pub scale_opaque_fs: Vec<u32>,
    pub atom_vs: Vec<u32>,
    pub atom_fs: Vec<u32>,
    pub ground_vs: Vec<u32>,
    pub ground_fs: Vec<u32>,
    pub splat_vs: Vec<u32>,
    pub splat_fs: Vec<u32>,
    pub shadow_vs: Vec<u32>,
    pub flat_vs: Vec<u32>,
    pub flat_fs: Vec<u32>,
}

/// Translates the World workstream's WGSL with the Stage's naga and options. On the Prep thread.
pub fn translate_world() -> GpuResult<WorldShaders> {
    use super::shaders::{check, to_spirv};
    let world = check(lince_world::shaders::WORLD_WGSL, "world.wgsl")?;
    let splat = check(lince_world::shaders::SPLAT_WGSL, "splat.wgsl")?;
    let shadow = check(lince_world::shaders::SHADOW_WGSL, "shadow.wgsl")?;
    let (o, g, s) = (
        lince_world::shaders::OPAQUE,
        lince_world::shaders::GROUND,
        lince_world::shaders::SPLATS,
    );
    Ok(WorldShaders {
        opaque_vs: to_spirv(&world, naga::ShaderStage::Vertex, o.vertex)?,
        opaque_fs: to_spirv(
            &world,
            naga::ShaderStage::Fragment,
            o.fragment.unwrap_or("fs_main"),
        )?,
        scale_opaque_fs: to_spirv(
            &world,
            naga::ShaderStage::Fragment,
            lince_world::shaders::SCALE_OPAQUE
                .fragment
                .unwrap_or("fs_scale_opaque"),
        )?,
        atom_vs: to_spirv(
            &world,
            naga::ShaderStage::Vertex,
            lince_world::shaders::ATOMS.vertex,
        )?,
        atom_fs: to_spirv(
            &world,
            naga::ShaderStage::Fragment,
            lince_world::shaders::ATOMS.fragment.unwrap_or("fs_atom"),
        )?,
        ground_vs: to_spirv(&world, naga::ShaderStage::Vertex, g.vertex)?,
        ground_fs: to_spirv(
            &world,
            naga::ShaderStage::Fragment,
            g.fragment.unwrap_or("fs_ground"),
        )?,
        splat_vs: to_spirv(&splat, naga::ShaderStage::Vertex, s.vertex)?,
        splat_fs: to_spirv(
            &splat,
            naga::ShaderStage::Fragment,
            s.fragment.unwrap_or("fs_splat"),
        )?,
        shadow_vs: to_spirv(
            &shadow,
            naga::ShaderStage::Vertex,
            lince_world::shaders::SHADOW.vertex,
        )?,
        flat_vs: to_spirv(
            &splat,
            naga::ShaderStage::Vertex,
            lince_world::shaders::FLAT_SPLATS.vertex,
        )?,
        flat_fs: to_spirv(
            &splat,
            naga::ShaderStage::Fragment,
            lince_world::shaders::FLAT_SPLATS
                .fragment
                .unwrap_or("fs_flat"),
        )?,
    })
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum OpaquePass {
    World,
    Scale,
    Atoms,
}

/// The world pipelines and the layouts of their descriptor sets: `WORLD_SET` for the opaque pass
/// and the ground, the splat pass's and the shadow pass's own.
pub struct WorldPipelines {
    shared: Arc<DeviceShared>,
    pub(crate) set_layout: vk::DescriptorSetLayout,
    pub(crate) layout: vk::PipelineLayout,
    pub(crate) opaque: vk::Pipeline,
    pub(crate) scale_opaque: vk::Pipeline,
    pub(crate) atoms: vk::Pipeline,
    pub(crate) translucent: vk::Pipeline,
    pub(crate) ground: vk::Pipeline,
    pub(crate) splat_set_layout: vk::DescriptorSetLayout,
    pub(crate) splat_layout: vk::PipelineLayout,
    pub(crate) splats: vk::Pipeline,
    pub(crate) shadow_set_layout: vk::DescriptorSetLayout,
    pub(crate) shadow_layout: vk::PipelineLayout,
    pub(crate) shadow: vk::Pipeline,
    pub(crate) flat_set_layout: vk::DescriptorSetLayout,
    pub(crate) flat_layout: vk::PipelineLayout,
    pub(crate) flat: vk::Pipeline,
}

impl std::fmt::Debug for WorldPipelines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldPipelines").finish_non_exhaustive()
    }
}

fn descriptor_type(kind: BindingKind) -> vk::DescriptorType {
    match kind {
        BindingKind::Uniform => vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
        BindingKind::StorageRead => vk::DescriptorType::STORAGE_BUFFER,
        BindingKind::DepthTexture | BindingKind::TextureArray => vk::DescriptorType::SAMPLED_IMAGE,
        BindingKind::ComparisonSampler | BindingKind::Sampler => vk::DescriptorType::SAMPLER,
    }
}

/// A set layout and its pipeline layout from a World binding list.
fn layouts(
    dev: &ash::Device,
    list: &[Binding],
    what: &'static str,
) -> GpuResult<(vk::DescriptorSetLayout, vk::PipelineLayout)> {
    let bindings: Vec<vk::DescriptorSetLayoutBinding> = list
        .iter()
        .map(|b| {
            let mut stages = vk::ShaderStageFlags::empty();
            if b.vertex {
                stages |= vk::ShaderStageFlags::VERTEX;
            }
            if b.fragment {
                stages |= vk::ShaderStageFlags::FRAGMENT;
            }
            let count = if b.kind == BindingKind::TextureArray {
                MAX_WORLD_TEXTURES
            } else {
                1
            };
            vk::DescriptorSetLayoutBinding::default()
                .binding(b.binding)
                .descriptor_type(descriptor_type(b.kind))
                .descriptor_count(count)
                .stage_flags(stages)
        })
        .collect();
    let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
    // SAFETY: valid create info; destroyed by the owner's Drop.
    let set_layout = unsafe { dev.create_descriptor_set_layout(&info, None) }.ctx(what)?;
    let set_layouts = [set_layout];
    let li = vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts);
    // SAFETY: valid create info; destroyed by the owner's Drop (the set layout above on failure).
    match unsafe { dev.create_pipeline_layout(&li, None) } {
        Ok(l) => Ok((set_layout, l)),
        Err(e) => {
            // SAFETY: unused.
            unsafe { dev.destroy_descriptor_set_layout(set_layout, None) };
            Err(GpuError::Vk(e, what))
        }
    }
}

impl WorldPipelines {
    /// Creates the set layouts and the opaque, ground, splat and shadow pipelines. On the Prep
    /// thread.
    pub fn create(
        gpu: &Gpu,
        shaders: &WorldShaders,
        cache: vk::PipelineCache,
    ) -> GpuResult<WorldPipelines> {
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let (set_layout, layout) = layouts(
            dev,
            lince_world::shaders::WORLD_SET,
            "vkCreatePipelineLayout (world)",
        )?;
        let mut this = WorldPipelines {
            shared: shared.clone(),
            set_layout,
            layout,
            opaque: vk::Pipeline::null(),
            scale_opaque: vk::Pipeline::null(),
            atoms: vk::Pipeline::null(),
            translucent: vk::Pipeline::null(),
            ground: vk::Pipeline::null(),
            splat_set_layout: vk::DescriptorSetLayout::null(),
            splat_layout: vk::PipelineLayout::null(),
            splats: vk::Pipeline::null(),
            shadow_set_layout: vk::DescriptorSetLayout::null(),
            shadow_layout: vk::PipelineLayout::null(),
            shadow: vk::Pipeline::null(),
            flat_set_layout: vk::DescriptorSetLayout::null(),
            flat_layout: vk::PipelineLayout::null(),
            flat: vk::Pipeline::null(),
        };
        let layer = (Some(LAYER_COLOUR), Some(LAYER_DEPTH));
        this.opaque = create_pass(
            dev,
            cache,
            layout,
            &lince_world::shaders::OPAQUE,
            &shaders.opaque_vs,
            Some(&shaders.opaque_fs),
            layer,
        )?;
        this.scale_opaque = create_pass(
            dev,
            cache,
            layout,
            &lince_world::shaders::SCALE_OPAQUE,
            &shaders.opaque_vs,
            Some(&shaders.scale_opaque_fs),
            layer,
        )?;
        this.atoms = create_pass(
            dev,
            cache,
            layout,
            &lince_world::shaders::ATOMS,
            &shaders.atom_vs,
            Some(&shaders.atom_fs),
            layer,
        )?;
        this.translucent = create_pass(
            dev,
            cache,
            layout,
            &PassDesc {
                name: "world-translucent",
                depth_write: false,
                blend: Blend::PremultipliedOver,
                ..lince_world::shaders::OPAQUE
            },
            &shaders.opaque_vs,
            Some(&shaders.opaque_fs),
            layer,
        )?;
        this.ground = create_pass(
            dev,
            cache,
            layout,
            &lince_world::shaders::GROUND,
            &shaders.ground_vs,
            Some(&shaders.ground_fs),
            layer,
        )?;
        let splats = &lince_world::shaders::SPLATS;
        (this.splat_set_layout, this.splat_layout) =
            layouts(dev, splats.bindings, "vkCreatePipelineLayout (splats)")?;
        this.splats = create_pass(
            dev,
            cache,
            this.splat_layout,
            splats,
            &shaders.splat_vs,
            Some(&shaders.splat_fs),
            (Some(OVER_FORMAT), None),
        )?;
        let shadow = &lince_world::shaders::SHADOW;
        (this.shadow_set_layout, this.shadow_layout) =
            layouts(dev, shadow.bindings, "vkCreatePipelineLayout (shadow)")?;
        this.shadow = create_pass(
            dev,
            cache,
            this.shadow_layout,
            shadow,
            &shaders.shadow_vs,
            None,
            (None, Some(LAYER_DEPTH)),
        )?;
        let flat = &lince_world::shaders::FLAT_SPLATS;
        (this.flat_set_layout, this.flat_layout) =
            layouts(dev, flat.bindings, "vkCreatePipelineLayout (flat splats)")?;
        this.flat = create_pass(
            dev,
            cache,
            this.flat_layout,
            flat,
            &shaders.flat_vs,
            Some(&shaders.flat_fs),
            (Some(OVER_FORMAT), None),
        )?;
        Ok(this)
    }
}

impl Drop for WorldPipelines {
    fn drop(&mut self) {
        self.shared.wait_idle();
        // SAFETY: the queue is idle, so no frame uses these objects; null handles are skipped.
        unsafe {
            let dev = &self.shared.device;
            for p in [
                self.opaque,
                self.scale_opaque,
                self.atoms,
                self.translucent,
                self.ground,
                self.splats,
                self.shadow,
                self.flat,
            ] {
                if p != vk::Pipeline::null() {
                    dev.destroy_pipeline(p, None);
                }
            }
            for l in [
                self.layout,
                self.splat_layout,
                self.shadow_layout,
                self.flat_layout,
            ] {
                if l != vk::PipelineLayout::null() {
                    dev.destroy_pipeline_layout(l, None);
                }
            }
            for l in [
                self.set_layout,
                self.splat_set_layout,
                self.shadow_set_layout,
                self.flat_set_layout,
            ] {
                if l != vk::DescriptorSetLayout::null() {
                    dev.destroy_descriptor_set_layout(l, None);
                }
            }
        }
    }
}

/// One pipeline from a World pass description, for the target formats `(colour, depth)`.
fn create_pass(
    dev: &ash::Device,
    cache: vk::PipelineCache,
    layout: vk::PipelineLayout,
    pass: &PassDesc,
    vs: &[u32],
    fs: Option<&[u32]>,
    targets: (Option<vk::Format>, Option<vk::Format>),
) -> GpuResult<vk::Pipeline> {
    let module = |words: &[u32]| -> GpuResult<vk::ShaderModule> {
        let info = vk::ShaderModuleCreateInfo::default().code(words);
        // SAFETY: SPIR-V naga produced for this device's features.
        unsafe { dev.create_shader_module(&info, None) }.ctx("vkCreateShaderModule (world)")
    };
    let vsm = module(vs)?;
    let fsm = match fs.map(module).transpose() {
        Ok(m) => m,
        Err(e) => {
            // SAFETY: unused module.
            unsafe { dev.destroy_shader_module(vsm, None) };
            return Err(e);
        }
    };
    let destroy_modules = || {
        // SAFETY: a module may be destroyed once pipeline creation has returned (or failed).
        unsafe {
            dev.destroy_shader_module(vsm, None);
            if let Some(m) = fsm {
                dev.destroy_shader_module(m, None);
            }
        }
    };
    let (Ok(vname), Ok(fname)) = (
        std::ffi::CString::new(pass.vertex),
        std::ffi::CString::new(pass.fragment.unwrap_or("fs_main")),
    ) else {
        destroy_modules();
        return Err(GpuError::Shader("entry name".into()));
    };
    let mut stages = vec![
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vsm)
            .name(&vname),
    ];
    if let Some(m) = fsm {
        stages.push(
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(m)
                .name(&fname),
        );
    }
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let topology = match pass.topology {
        Topology::TriangleList => vk::PrimitiveTopology::TRIANGLE_LIST,
        Topology::TriangleStrip => vk::PrimitiveTopology::TRIANGLE_STRIP,
    };
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(topology);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let (bias, (bc, bs)) = (
        pass.depth_bias.is_some(),
        pass.depth_bias.unwrap_or((0.0, 0.0)),
    );
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(if pass.cull == Cull::Back {
            vk::CullModeFlags::BACK
        } else {
            vk::CullModeFlags::NONE
        })
        .front_face(if pass.front_face_clockwise {
            vk::FrontFace::CLOCKWISE
        } else {
            vk::FrontFace::COUNTER_CLOCKWISE
        })
        .depth_bias_enable(bias)
        .depth_bias_constant_factor(bc)
        .depth_bias_slope_factor(bs)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let compare = match pass.depth_test {
        Some(Compare::Greater) => vk::CompareOp::GREATER,
        Some(Compare::GreaterOrEqual) => vk::CompareOp::GREATER_OR_EQUAL,
        None => vk::CompareOp::ALWAYS,
    };
    let has_depth = targets.1.is_some();
    let depth = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(has_depth && pass.depth_test.is_some())
        .depth_write_enable(has_depth && pass.depth_write)
        .depth_compare_op(compare);
    let blend = pass.blend == Blend::PremultipliedOver;
    let attachment = [vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(blend)
        .src_color_blend_factor(vk::BlendFactor::ONE)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .alpha_blend_op(vk::BlendOp::ADD)
        .color_write_mask(vk::ColorComponentFlags::RGBA)];
    let attachments: &[vk::PipelineColorBlendAttachmentState] = if targets.0.is_some() {
        &attachment
    } else {
        &[]
    };
    let blend_state = vk::PipelineColorBlendStateCreateInfo::default().attachments(attachments);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let colour_formats: Vec<vk::Format> = targets.0.into_iter().collect();
    let mut rendering = vk::PipelineRenderingCreateInfo::default()
        .color_attachment_formats(&colour_formats)
        .depth_attachment_format(targets.1.unwrap_or(vk::Format::UNDEFINED));
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth)
        .color_blend_state(&blend_state)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push_next(&mut rendering);
    // SAFETY: every structure `info` references lives until the call returns; the modules and the
    // layout are live objects of this device.
    let r = unsafe { dev.create_graphics_pipelines(cache, &[info], None) };
    destroy_modules();
    match r {
        Ok(p) => Ok(p[0]),
        Err((_, e)) => Err(GpuError::Vk(e, "vkCreateGraphicsPipelines (world)")),
    }
}

/// An image with one or two views, made here because the shared `Image` has no flags or depth.
struct LayerImage {
    shared: Arc<DeviceShared>,
    image: vk::Image,
    memory: vk::DeviceMemory,
    /// The view passes render into.
    attach: vk::ImageView,
    /// The view frames sample (the same view for depth).
    sample: vk::ImageView,
}

impl Drop for LayerImage {
    fn drop(&mut self) {
        // SAFETY: owners retire layer images past the last frame that used them.
        unsafe {
            let dev = &self.shared.device;
            if self.sample != self.attach {
                dev.destroy_image_view(self.sample, None);
            }
            dev.destroy_image_view(self.attach, None);
            dev.destroy_image(self.image, None);
            dev.free_memory(self.memory, None);
        }
    }
}

/// An image of `layers` layers with its memory and views. `mapped`: the memory is a host-visible
/// device-local type where the image allows one, mapped once and given its pages here (one byte
/// written per page, render's DR-76), then unmapped — the caller is the 3D worker (DW-26).
#[allow(
    clippy::too_many_arguments,
    reason = "the fields of one image description and its memory"
)]
fn layer_image(
    gpu: &Gpu,
    w: u32,
    h: u32,
    layers: u32,
    format: vk::Format,
    sample_format: vk::Format,
    usage: vk::ImageUsageFlags,
    mapped: bool,
) -> GpuResult<LayerImage> {
    let shared = gpu.shared.clone();
    let dev = &shared.device;
    let depth = format == LAYER_DEPTH;
    let mutable = format != sample_format;
    let info = vk::ImageCreateInfo::default()
        .flags(if mutable {
            vk::ImageCreateFlags::MUTABLE_FORMAT
        } else {
            vk::ImageCreateFlags::empty()
        })
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D {
            width: w.max(1),
            height: h.max(1),
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(layers)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    // SAFETY: valid create info; destroyed on the error paths below and in Drop.
    let image = unsafe { dev.create_image(&info, None) }.ctx("vkCreateImage (world layer)")?;
    // SAFETY: a live image of this device.
    let req = unsafe { dev.get_image_memory_requirements(image) };
    use vk::MemoryPropertyFlags as F;
    let has = |i: u32, flags: F| {
        req.memory_type_bits & (1 << i) != 0
            && shared.mem_props.memory_types[i as usize]
                .property_flags
                .contains(flags)
    };
    let visible = F::DEVICE_LOCAL | F::HOST_VISIBLE | F::HOST_COHERENT;
    let mapped_ty = if mapped {
        (0..shared.mem_props.memory_type_count).find(|&i| has(i, visible))
    } else {
        None
    };
    let ty = mapped_ty
        .or_else(|| (0..shared.mem_props.memory_type_count).find(|&i| has(i, F::DEVICE_LOCAL)))
        .or_else(|| (0..32).find(|&i| req.memory_type_bits & (1 << i) != 0));
    let Some(ty) = ty else {
        // SAFETY: unused image.
        unsafe { dev.destroy_image(image, None) };
        return Err(GpuError::Missing("memory for a world layer".into()));
    };
    let alloc = vk::MemoryAllocateInfo::default()
        .allocation_size(req.size)
        .memory_type_index(ty);
    // SAFETY: valid allocate info.
    let memory = match unsafe { dev.allocate_memory(&alloc, None) } {
        Ok(m) => m,
        Err(e) => {
            // SAFETY: unused image.
            unsafe { dev.destroy_image(image, None) };
            return Err(GpuError::Vk(e, "vkAllocateMemory (world layer)"));
        }
    };
    if mapped_ty.is_some() {
        // SAFETY: host-visible memory of this device, bound to nothing yet and mapped by nobody.
        let mapped =
            unsafe { dev.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()) };
        if let Ok(p) = mapped {
            if let Some(base) = std::ptr::NonNull::new(p.cast::<u8>()) {
                // SAFETY: the whole fresh allocation is mapped and nothing uses it.
                unsafe { super::heap::prefault(base, req.size) };
            }
            // SAFETY: mapped just above; the image's contents are undefined until its first pass.
            unsafe { dev.unmap_memory(memory) };
        }
    }
    // SAFETY: fresh memory of an allowed type and size.
    if let Err(e) = unsafe { dev.bind_image_memory(image, memory, 0) } {
        // SAFETY: unbound memory, unused image.
        unsafe {
            dev.free_memory(memory, None);
            dev.destroy_image(image, None);
        }
        return Err(GpuError::Vk(e, "vkBindImageMemory (world layer)"));
    }
    let aspect = if depth {
        vk::ImageAspectFlags::DEPTH
    } else {
        vk::ImageAspectFlags::COLOR
    };
    let range = vk::ImageSubresourceRange {
        aspect_mask: aspect,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: layers,
    };
    let view_type = if layers > 1 {
        vk::ImageViewType::TYPE_2D_ARRAY
    } else {
        vk::ImageViewType::TYPE_2D
    };
    let view = |fmt: vk::Format| {
        let vi = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(view_type)
            .format(fmt)
            .subresource_range(range);
        // SAFETY: the image is bound; the format is the image's or, for a mutable image, of its
        // size class; the range is inside it.
        unsafe { dev.create_image_view(&vi, None) }.ctx("vkCreateImageView (world layer)")
    };
    let attach = match view(format) {
        Ok(v) => v,
        Err(e) => {
            // SAFETY: nothing uses them.
            unsafe {
                dev.destroy_image(image, None);
                dev.free_memory(memory, None);
            }
            return Err(e);
        }
    };
    let sample = if mutable {
        match view(sample_format) {
            Ok(v) => v,
            Err(e) => {
                // SAFETY: nothing uses them.
                unsafe {
                    dev.destroy_image_view(attach, None);
                    dev.destroy_image(image, None);
                    dev.free_memory(memory, None);
                }
                return Err(e);
            }
        }
    } else {
        attach
    };
    Ok(LayerImage {
        shared,
        image,
        memory,
        attach,
        sample,
    })
}

/// The world layer of one spatial view (C9.1): colour and depth at the view's full device size,
/// rendered into a sub-rectangle of scale `s`; `over` at [`OVER_ALLOC`] of it, rendered into a
/// sub-rectangle of scale `s · over_scale`.
pub struct WorldLayerGpu {
    colour: LayerImage,
    depth: LayerImage,
    over: LayerImage,
    pub size: [u32; 2],
    pub over_size: [u32; 2],
    /// Indices of the colour (raw), depth and `over` views in the scene's texture array.
    pub tex_colour: u32,
    pub tex_depth: u32,
    pub tex_over: u32,
    /// The layer has been rendered once (its images left UNDEFINED).
    pub(crate) ready: bool,
    /// `over` has been rendered once.
    pub(crate) over_ready: bool,
}

impl std::fmt::Debug for WorldLayerGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldLayerGpu")
            .field("size", &self.size)
            .field("tex_colour", &self.tex_colour)
            .field("tex_depth", &self.tex_depth)
            .field("tex_over", &self.tex_over)
            .finish()
    }
}

/// The images of a spatial view's world layer (colour, depth, `over`), made on the 3D worker
/// (DW-26); [`WorldLayerGpu::from_memory`] places them in the scene's texture array.
pub struct LayerMemory {
    colour: LayerImage,
    depth: LayerImage,
    over: LayerImage,
    size: [u32; 2],
    over_size: [u32; 2],
}

impl std::fmt::Debug for LayerMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayerMemory")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl LayerMemory {
    /// The images of a `w × h` view's layer.
    pub fn new(gpu: &Gpu, w: u32, h: u32) -> GpuResult<LayerMemory> {
        let mapped = world_mapped(gpu).1;
        let colour = layer_image(
            gpu,
            w,
            h,
            1,
            LAYER_COLOUR,
            LAYER_COLOUR_RAW,
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            mapped,
        )?;
        let depth = layer_image(
            gpu,
            w,
            h,
            1,
            LAYER_DEPTH,
            LAYER_DEPTH,
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            mapped,
        )?;
        let over_size = [
            ((w as f32 * OVER_ALLOC).ceil() as u32).max(1),
            ((h as f32 * OVER_ALLOC).ceil() as u32).max(1),
        ];
        let over = layer_image(
            gpu,
            over_size[0],
            over_size[1],
            1,
            OVER_FORMAT,
            OVER_FORMAT,
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            mapped,
        )?;
        Ok(LayerMemory {
            colour,
            depth,
            over,
            size: [w, h],
            over_size,
        })
    }

    /// The view size the images were made for.
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Bytes of the three images, about (measurements).
    pub fn bytes(&self) -> u64 {
        let px = |s: [u32; 2]| s[0] as u64 * s[1] as u64 * 4;
        2 * px(self.size) + px(self.over_size)
    }
}

impl WorldLayerGpu {
    /// The layer whose images the 3D worker made (DW-26), its views placed in the scene's texture
    /// array: on the Stage thread.
    pub fn from_memory(
        textures: &mut super::TextureSet,
        mem: LayerMemory,
    ) -> GpuResult<WorldLayerGpu> {
        let LayerMemory {
            colour,
            depth,
            over,
            size: [w, h],
            over_size,
        } = mem;
        let tex_colour = textures
            .place_external(colour.sample, [w, h])
            .ok_or(GpuError::Exhausted("texture slots"))?;
        let Some(tex_depth) = textures.place_external(depth.sample, [w, h]) else {
            textures.drop_texture(tex_colour, 0);
            return Err(GpuError::Exhausted("texture slots"));
        };
        let Some(tex_over) = textures.place_external(over.sample, over_size) else {
            textures.drop_texture(tex_colour, 0);
            textures.drop_texture(tex_depth, 0);
            return Err(GpuError::Exhausted("texture slots"));
        };
        Ok(WorldLayerGpu {
            colour,
            depth,
            over,
            size: [w, h],
            over_size,
            tex_colour,
            tex_depth,
            tex_over,
            ready: false,
            over_ready: false,
        })
    }

    /// The sub-rectangle of `over` a pass at total scale `scale` (`s · over_scale`) renders.
    pub fn over_extent(&self, scale: f32) -> [u32; 2] {
        let e = |full: u32, alloc: u32| ((full as f32 * scale).round() as u32).clamp(1, alloc);
        [
            e(self.size[0], self.over_size[0]),
            e(self.size[1], self.over_size[1]),
        ]
    }

    pub(crate) fn colour_image(&self) -> vk::Image {
        self.colour.image
    }

    pub(crate) fn colour_attach(&self) -> vk::ImageView {
        self.colour.attach
    }

    pub(crate) fn depth_image(&self) -> vk::Image {
        self.depth.image
    }

    pub(crate) fn depth_attach(&self) -> vk::ImageView {
        self.depth.attach
    }
}

/// The world's buffers and descriptor sets: the vertex and index arenas, the object and material
/// tables, the ground holes, the shadow maps and the samplers. One copy each (G3): changed only by
/// staged copies at the head of a frame. The four growable buffers and the two sets that name them
/// are replaced together when the world outgrows them ([`WorldBuffers::grow_with`], DW-12); the shadow
/// maps, the holes and the samplers stay.
pub struct WorldBuffers {
    shared: Arc<DeviceShared>,
    pub(crate) vertices: Buffer,
    pub(crate) indices: Buffer,
    pub(crate) objects: Buffer,
    pub(crate) materials: Buffer,
    pub(crate) holes: Buffer,
    /// The instance list (binding 9, Workspace stage 019): the object rows of the occurrences a
    /// view draws, written by a staged copy before its opaque pass. A fixed capacity.
    pub(crate) instances: Buffer,
    shadows: LayerImage,
    shadow_sampler: vk::Sampler,
    texture_sampler: vk::Sampler,
    pool: vk::DescriptorPool,
    pub(crate) set: vk::DescriptorSet,
    /// The shadow pass's set (its view block in staging, the objects, the vertices) and one view
    /// per layer of the shadow maps to render into.
    shadow_pool: vk::DescriptorPool,
    pub(crate) shadow_set: vk::DescriptorSet,
    shadow_views: Vec<vk::ImageView>,
    /// The shadow maps have been cleared once (to "lit everywhere").
    pub(crate) shadows_ready: bool,
    pub(crate) shadow_image: vk::Image,
    /// Which growable buffers these are (unique across worlds): a set made elsewhere over them (an
    /// order buffer's, a flat refresh's) is made again when it changes (DW-12).
    pub(crate) arrays: u64,
    /// The views the world set's texture slots name (binding 7; a null one names the empty view):
    /// an albedo effect's two images (DW-31).
    textures: Vec<vk::ImageView>,
}

impl std::fmt::Debug for WorldBuffers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldBuffers")
            .field("vertices", &self.vertices.size())
            .field("indices", &self.indices.size())
            .finish_non_exhaustive()
    }
}

/// What a grown world leaves (DW-12): its old buffers, which the growing frame copies into the new
/// ones ([`copy_grown`]), and the pools of the sets that named them. Dropped past that frame.
pub struct OldArrays {
    shared: Arc<DeviceShared>,
    /// The buffers a growth replaced (vertices, indices, objects, materials); `None` for one it
    /// kept (DW-20: only a buffer that must grow is made again, so its contents alone are copied
    /// and only its memory is fresh).
    pub(crate) arrays: [Option<Buffer>; 4],
    pool: vk::DescriptorPool,
    shadow_pool: vk::DescriptorPool,
}

impl std::fmt::Debug for OldArrays {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OldArrays")
            .field(
                "replaced",
                &self.arrays.each_ref().map(|b| b.as_ref().map(|b| b.size())),
            )
            .finish_non_exhaustive()
    }
}

impl Drop for OldArrays {
    fn drop(&mut self) {
        // SAFETY: dropped past the last frame that used the sets (and copied from the buffers);
        // destroying a pool frees its set; null handles are skipped.
        unsafe {
            let dev = &self.shared.device;
            if self.pool != vk::DescriptorPool::null() {
                dev.destroy_descriptor_pool(self.pool, None);
            }
            if self.shadow_pool != vk::DescriptorPool::null() {
                dev.destroy_descriptor_pool(self.shadow_pool, None);
            }
        }
    }
}

/// What a world's shadow maps grew from (DW-24): the old image, its layer views and the pools of
/// the sets that named it. Dropped past the last frame that used them.
pub struct OldShadows {
    shared: Arc<DeviceShared>,
    image: Option<LayerImage>,
    views: Vec<vk::ImageView>,
    pool: vk::DescriptorPool,
    shadow_pool: vk::DescriptorPool,
}

impl std::fmt::Debug for OldShadows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OldShadows")
            .field("layers", &self.views.len())
            .finish_non_exhaustive()
    }
}

impl Drop for OldShadows {
    fn drop(&mut self) {
        // SAFETY: dropped past the last frame that sampled or drew the old maps through these views
        // and sets; destroying a pool frees its set; null handles are skipped; the image after its
        // views.
        unsafe {
            let dev = &self.shared.device;
            for v in self.views.drain(..) {
                dev.destroy_image_view(v, None);
            }
            if self.pool != vk::DescriptorPool::null() {
                dev.destroy_descriptor_pool(self.pool, None);
            }
            if self.shadow_pool != vk::DescriptorPool::null() {
                dev.destroy_descriptor_pool(self.shadow_pool, None);
            }
        }
        drop(self.image.take());
    }
}

/// One 2D depth view per layer of shadow-map image `image`, for the shadow pass to render into,
/// appended to `out` (a view made before an error stays in `out` for its owner to destroy).
fn layer_views(
    dev: &ash::Device,
    image: vk::Image,
    layers: u32,
    out: &mut Vec<vk::ImageView>,
) -> GpuResult<()> {
    for layer in 0..layers {
        let range = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::DEPTH,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: layer,
            layer_count: 1,
        };
        let vi = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(LAYER_DEPTH)
            .subresource_range(range);
        // SAFETY: the image is bound and has this layer; its owner destroys the view.
        out.push(
            unsafe { dev.create_image_view(&vi, None) }.ctx("vkCreateImageView (shadow layer)")?,
        );
    }
    Ok(())
}

/// A new identity for a world's growable buffers.
fn next_arrays() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The four growable buffers for `capacity` elements: vertices, indices, objects, materials. Each
/// may be copied from when the world grows again (`TRANSFER_SRC`).
fn world_arrays(gpu: &Gpu, capacity: [u64; 4]) -> GpuResult<[Buffer; 4]> {
    Ok([
        world_array(gpu, 0, capacity[0])?,
        world_array(gpu, 1, capacity[1])?,
        world_array(gpu, 2, capacity[2])?,
        world_array(gpu, 3, capacity[3])?,
    ])
}

/// The growable buffer `i` (vertices, indices, objects, materials) for `n` elements.
fn world_array(gpu: &Gpu, i: usize, n: u64) -> GpuResult<Buffer> {
    let usage = vk::BufferUsageFlags::STORAGE_BUFFER
        | vk::BufferUsageFlags::TRANSFER_DST
        | vk::BufferUsageFlags::TRANSFER_SRC;
    let (size, usage) = match i {
        0 => (size_of::<Vertex>(), usage),
        1 => (4, vk::BufferUsageFlags::INDEX_BUFFER | usage),
        2 => (size_of::<ObjectGpu>(), usage),
        _ => (size_of::<MaterialGpu>(), usage),
    };
    world_buffer(gpu, n.max(1).saturating_mul(size as u64).max(1024), usage)
}

/// The buffers a growth replaces (DW-12, DW-20): a new one for each growable buffer whose capacity
/// `capacity` asks more of than `have` (vertices, indices, objects, materials), none for the
/// others. On the 3D worker (DW-26); [`WorldBuffers::grow_with`] puts them in place.
pub fn grow_arrays(
    gpu: &Gpu,
    have: [u64; 4],
    capacity: [u64; 4],
) -> GpuResult<[Option<Buffer>; 4]> {
    let mut fresh: [Option<Buffer>; 4] = [None, None, None, None];
    for i in 0..4 {
        if capacity[i] > have[i] {
            fresh[i] = Some(world_array(gpu, i, capacity[i])?);
        }
    }
    Ok(fresh)
}

/// The shadow-map image of a world (`layers` 1024² depth layers), made on the 3D worker (DW-26).
pub struct ShadowImage {
    image: LayerImage,
    layers: u32,
}

impl std::fmt::Debug for ShadowImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShadowImage")
            .field("layers", &self.layers)
            .finish_non_exhaustive()
    }
}

impl ShadowImage {
    pub fn new(gpu: &Gpu, layers: u32) -> GpuResult<ShadowImage> {
        let layers = layers.max(1);
        let image = layer_image(
            gpu,
            SHADOW_SIZE,
            SHADOW_SIZE,
            layers,
            LAYER_DEPTH,
            LAYER_DEPTH,
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_DST,
            world_mapped(gpu).1,
        )?;
        Ok(ShadowImage { image, layers })
    }

    /// Bytes of the image, about (measurements).
    pub fn bytes(&self) -> u64 {
        SHADOW_SIZE as u64 * SHADOW_SIZE as u64 * 4 * self.layers as u64
    }
}

/// A world's first GPU memory, made on the 3D worker (DW-26): the four growable buffers, the
/// ground holes and the shadow maps. [`WorldBuffers::from_memory`] makes its samplers and sets on
/// the Stage thread.
pub struct WorldMemory {
    arrays: [Buffer; 4],
    holes: Buffer,
    instances: Buffer,
    shadows: ShadowImage,
}

impl std::fmt::Debug for WorldMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldMemory")
            .field("bytes", &self.bytes())
            .finish_non_exhaustive()
    }
}

impl WorldMemory {
    /// Buffers for at most `capacity` vertices, indices, objects and materials; a window of holes
    /// per spatial view (DW-24); the instance list (`INSTANCE_LIST_CAPACITY` rows); the shadow
    /// maps' `MAX_SHADOWS` layers.
    pub fn new(gpu: &Gpu, capacity: [u64; 4]) -> GpuResult<WorldMemory> {
        let arrays = world_arrays(gpu, capacity)?;
        let holes = world_buffer(
            gpu,
            (HOLE_SLOTS * HOLE_WORDS * 4).max(64) as u64,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        let instances = world_buffer(
            gpu,
            INSTANCE_LIST_CAPACITY as u64 * 4,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        let shadows = ShadowImage::new(gpu, MAX_SHADOWS as u32)?;
        Ok(WorldMemory {
            arrays,
            holes,
            instances,
            shadows,
        })
    }

    /// Bytes of its buffers and maps (measurements).
    pub fn bytes(&self) -> u64 {
        self.arrays.iter().map(Buffer::size).sum::<u64>()
            + self.holes.size()
            + self.instances.size()
            + self.shadows.bytes()
    }
}

/// What a world's two descriptor sets name besides the growable buffers.
struct SetInputs<'a> {
    staging: vk::Buffer,
    empty: vk::ImageView,
    holes: &'a Buffer,
    instances: &'a Buffer,
    shadow_sample: vk::ImageView,
    shadow_sampler: vk::Sampler,
    texture_sampler: vk::Sampler,
    /// The views the texture slots name (a null one or none past the end: the empty view).
    textures: &'a [vk::ImageView],
}

/// The world pass's set and the shadow pass's set over `arrays` (vertices, indices, objects,
/// materials), each in a pool of its own: `(pool, set, shadow_pool, shadow_set)`.
fn world_sets(
    dev: &ash::Device,
    pipes: &WorldPipelines,
    arrays: [&Buffer; 4],
    inputs: &SetInputs<'_>,
) -> GpuResult<(
    vk::DescriptorPool,
    vk::DescriptorSet,
    vk::DescriptorPool,
    vk::DescriptorSet,
)> {
    let [vertices, _, objects, materials] = arrays;
    let sizes = [
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
            descriptor_count: 1,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::STORAGE_BUFFER,
            descriptor_count: 5,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLED_IMAGE,
            descriptor_count: 1 + MAX_WORLD_TEXTURES,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLER,
            descriptor_count: 2,
        },
    ];
    let pi = vk::DescriptorPoolCreateInfo::default()
        .max_sets(1)
        .pool_sizes(&sizes);
    // SAFETY: valid create info; destroyed by the owner of the sets (or below on error).
    let pool =
        unsafe { dev.create_descriptor_pool(&pi, None) }.ctx("vkCreateDescriptorPool (world)")?;
    let fail = |e: GpuError| {
        // SAFETY: the pool's set (if any) is bound nowhere yet.
        unsafe { dev.destroy_descriptor_pool(pool, None) };
        e
    };
    let layouts = [pipes.set_layout];
    let ai = vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(pool)
        .set_layouts(&layouts);
    // SAFETY: the pool has room for this one set.
    let set = unsafe { dev.allocate_descriptor_sets(&ai) }
        .ctx("vkAllocateDescriptorSets (world)")
        .map_err(fail)?[0];
    let whole = |b: &Buffer| {
        [vk::DescriptorBufferInfo {
            buffer: b.handle,
            offset: 0,
            range: vk::WHOLE_SIZE,
        }]
    };
    let view = [vk::DescriptorBufferInfo {
        buffer: inputs.staging,
        offset: 0,
        range: size_of::<WorldViewGpu>() as u64,
    }];
    let (o, m, v, h, list) = (
        whole(objects),
        whole(materials),
        whole(vertices),
        whole(inputs.holes),
        whole(inputs.instances),
    );
    let shadow = [vk::DescriptorImageInfo {
        sampler: vk::Sampler::null(),
        image_view: inputs.shadow_sample,
        image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    }];
    let ss = [vk::DescriptorImageInfo {
        sampler: inputs.shadow_sampler,
        image_view: vk::ImageView::null(),
        image_layout: vk::ImageLayout::UNDEFINED,
    }];
    let tex: Vec<vk::DescriptorImageInfo> = (0..MAX_WORLD_TEXTURES as usize)
        .map(|i| vk::DescriptorImageInfo {
            sampler: vk::Sampler::null(),
            image_view: inputs
                .textures
                .get(i)
                .copied()
                .filter(|v| *v != vk::ImageView::null())
                .unwrap_or(inputs.empty),
            image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        })
        .collect();
    let ts = [vk::DescriptorImageInfo {
        sampler: inputs.texture_sampler,
        image_view: vk::ImageView::null(),
        image_layout: vk::ImageLayout::UNDEFINED,
    }];
    let w = |binding: u32, ty: vk::DescriptorType| {
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(binding)
            .descriptor_type(ty)
    };
    let writes = [
        w(0, vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).buffer_info(&view),
        w(1, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&o),
        w(2, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&m),
        w(3, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&v),
        w(4, vk::DescriptorType::SAMPLED_IMAGE).image_info(&shadow),
        w(5, vk::DescriptorType::SAMPLER).image_info(&ss),
        w(6, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&h),
        w(7, vk::DescriptorType::SAMPLED_IMAGE).image_info(&tex),
        w(8, vk::DescriptorType::SAMPLER).image_info(&ts),
        w(9, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&list),
    ];
    // SAFETY: the set is fresh and bound nowhere; everything it names lives as long as the sets
    // (the owner drops them first, past their last frame).
    unsafe { dev.update_descriptor_sets(&writes, &[]) };
    let sizes = [
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
            descriptor_count: 1,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::STORAGE_BUFFER,
            descriptor_count: 2,
        },
    ];
    let pi = vk::DescriptorPoolCreateInfo::default()
        .max_sets(1)
        .pool_sizes(&sizes);
    // SAFETY: valid create info; destroyed by the owner of the sets.
    let shadow_pool = unsafe { dev.create_descriptor_pool(&pi, None) }
        .ctx("vkCreateDescriptorPool (shadow)")
        .map_err(fail)?;
    let fail_both = |e: GpuError| {
        // SAFETY: neither pool's set is bound anywhere yet.
        unsafe { dev.destroy_descriptor_pool(shadow_pool, None) };
        fail(e)
    };
    let layouts = [pipes.shadow_set_layout];
    let ai = vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(shadow_pool)
        .set_layouts(&layouts);
    // SAFETY: the pool has room for this one set.
    let shadow_set = unsafe { dev.allocate_descriptor_sets(&ai) }
        .ctx("vkAllocateDescriptorSets (shadow)")
        .map_err(fail_both)?[0];
    let view = [vk::DescriptorBufferInfo {
        buffer: inputs.staging,
        offset: 0,
        range: size_of::<ShadowViewGpu>() as u64,
    }];
    let w = |binding: u32, ty: vk::DescriptorType| {
        vk::WriteDescriptorSet::default()
            .dst_set(shadow_set)
            .dst_binding(binding)
            .descriptor_type(ty)
    };
    let writes = [
        w(0, vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).buffer_info(&view),
        w(1, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&o),
        w(3, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&v),
    ];
    // SAFETY: as above.
    unsafe { dev.update_descriptor_sets(&writes, &[]) };
    Ok((pool, set, shadow_pool, shadow_set))
}

impl WorldBuffers {
    /// The world's buffers from the memory the 3D worker made ([`WorldMemory`], DW-26): its
    /// samplers and its two descriptor sets, made here on the Stage thread. `staging` is the frame
    /// staging buffer the view block is read from (pinned, render's DR-70); `empty` names every
    /// world texture (none are decoded yet: W-50).
    pub fn from_memory(
        gpu: &Gpu,
        pipes: &WorldPipelines,
        staging: vk::Buffer,
        empty: vk::ImageView,
        mem: WorldMemory,
    ) -> GpuResult<WorldBuffers> {
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let WorldMemory {
            arrays: [vertices, indices, objects, materials],
            holes,
            instances,
            shadows:
                ShadowImage {
                    image: shadows,
                    layers,
                },
        } = mem;
        let si = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .compare_enable(true)
            .compare_op(vk::CompareOp::GREATER_OR_EQUAL)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        // SAFETY: valid create info; destroyed in Drop.
        let shadow_sampler =
            unsafe { dev.create_sampler(&si, None) }.ctx("vkCreateSampler (shadow)")?;
        let ti = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .max_lod(vk::LOD_CLAMP_NONE)
            .address_mode_u(vk::SamplerAddressMode::REPEAT)
            .address_mode_v(vk::SamplerAddressMode::REPEAT)
            .address_mode_w(vk::SamplerAddressMode::REPEAT);
        // SAFETY: valid create info.
        let texture_sampler = match unsafe { dev.create_sampler(&ti, None) } {
            Ok(s) => s,
            Err(e) => {
                // SAFETY: unused.
                unsafe { dev.destroy_sampler(shadow_sampler, None) };
                return Err(GpuError::Vk(e, "vkCreateSampler (world textures)"));
            }
        };
        let shadow_image = shadows.image;
        let mut this = WorldBuffers {
            shared: shared.clone(),
            vertices,
            indices,
            objects,
            materials,
            holes,
            instances,
            shadows,
            shadow_sampler,
            texture_sampler,
            pool: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
            shadow_pool: vk::DescriptorPool::null(),
            shadow_set: vk::DescriptorSet::null(),
            shadow_views: Vec::new(),
            shadows_ready: false,
            shadow_image,
            arrays: next_arrays(),
            textures: Vec::new(),
        };
        let inputs = SetInputs {
            staging,
            empty,
            holes: &this.holes,
            instances: &this.instances,
            shadow_sample: this.shadows.sample,
            shadow_sampler,
            texture_sampler,
            textures: &[],
        };
        let sets = world_sets(
            dev,
            pipes,
            [
                &this.vertices,
                &this.indices,
                &this.objects,
                &this.materials,
            ],
            &inputs,
        )?;
        (this.pool, this.set, this.shadow_pool, this.shadow_set) = sets;
        layer_views(dev, this.shadow_image, layers, &mut this.shadow_views)?;
        Ok(this)
    }

    /// Layers of the shadow-map image: `MAX_SHADOWS`, or more once two views of the world needed
    /// maps of their own ([`WorldBuffers::grow_shadows_with`], DW-24).
    pub fn shadow_layers(&self) -> usize {
        self.shadow_views.len()
    }

    /// Replaces the shadow-map image by `image` (DW-24: two spatial views whose maps do not agree
    /// get maps of their own; the 3D worker made it, DW-26), its views, and the two sets (the
    /// world's names the maps); what the maps held is gone (they are cleared once and redrawn as
    /// plans ask). Returns the old image, views and pools, to retire past the last frame that used
    /// them. On an error nothing changed.
    pub fn grow_shadows_with(
        &mut self,
        pipes: &WorldPipelines,
        staging: vk::Buffer,
        empty: vk::ImageView,
        image: ShadowImage,
    ) -> GpuResult<OldShadows> {
        let dev = &self.shared.device;
        let ShadowImage {
            image: shadows,
            layers,
        } = image;
        let mut views = Vec::new();
        if let Err(e) = layer_views(dev, shadows.image, layers, &mut views) {
            // SAFETY: the views were made just now and are used by nothing.
            unsafe {
                views
                    .drain(..)
                    .for_each(|v| dev.destroy_image_view(v, None))
            };
            return Err(e);
        }
        let inputs = SetInputs {
            staging,
            empty,
            holes: &self.holes,
            instances: &self.instances,
            shadow_sample: shadows.sample,
            shadow_sampler: self.shadow_sampler,
            texture_sampler: self.texture_sampler,
            textures: &self.textures,
        };
        let sets = match world_sets(
            dev,
            pipes,
            [
                &self.vertices,
                &self.indices,
                &self.objects,
                &self.materials,
            ],
            &inputs,
        ) {
            Ok(sets) => sets,
            Err(e) => {
                // SAFETY: as above.
                unsafe {
                    views
                        .drain(..)
                        .for_each(|v| dev.destroy_image_view(v, None))
                };
                return Err(e);
            }
        };
        let (pool, set, shadow_pool, shadow_set) = sets;
        self.shadow_image = shadows.image;
        let old = OldShadows {
            shared: self.shared.clone(),
            image: Some(std::mem::replace(&mut self.shadows, shadows)),
            views: std::mem::replace(&mut self.shadow_views, views),
            pool: std::mem::replace(&mut self.pool, pool),
            shadow_pool: std::mem::replace(&mut self.shadow_pool, shadow_pool),
        };
        self.set = set;
        self.shadow_set = shadow_set;
        self.shadows_ready = false;
        Ok(old)
    }

    /// What the growable buffers hold at most, in elements: vertices, indices, objects, materials.
    pub fn capacity(&self) -> [u64; 4] {
        [
            self.vertices.size() / size_of::<Vertex>() as u64,
            self.indices.size() / 4,
            self.objects.size() / size_of::<ObjectGpu>() as u64,
            self.materials.size() / size_of::<MaterialGpu>() as u64,
        ]
    }

    /// Replaces each growable buffer by its `Some` in `fresh` (the 3D worker made them, [`grow_arrays`],
    /// DW-26; one no larger than the buffer is dropped), keeps the others (DW-20), and the two sets
    /// by sets naming them (DW-12); the shadow maps, the holes and the samplers stay. Returns the
    /// buffers it replaced, for the growing frame to copy from ([`copy_grown`]) and drop past it.
    /// On the Stage thread. On an error nothing changed.
    pub fn grow_with(
        &mut self,
        pipes: &WorldPipelines,
        staging: vk::Buffer,
        empty: vk::ImageView,
        fresh: [Option<Buffer>; 4],
    ) -> GpuResult<OldArrays> {
        let now = [
            self.vertices.size(),
            self.indices.size(),
            self.objects.size(),
            self.materials.size(),
        ];
        let mut fresh = fresh;
        for (i, f) in fresh.iter_mut().enumerate() {
            if f.as_ref().is_some_and(|b| b.size() <= now[i]) {
                *f = None;
            }
        }
        let inputs = SetInputs {
            staging,
            empty,
            holes: &self.holes,
            instances: &self.instances,
            shadow_sample: self.shadows.sample,
            shadow_sampler: self.shadow_sampler,
            texture_sampler: self.texture_sampler,
            textures: &self.textures,
        };
        let named = [
            fresh[0].as_ref().unwrap_or(&self.vertices),
            fresh[1].as_ref().unwrap_or(&self.indices),
            fresh[2].as_ref().unwrap_or(&self.objects),
            fresh[3].as_ref().unwrap_or(&self.materials),
        ];
        let (pool, set, shadow_pool, shadow_set) =
            world_sets(&self.shared.device, pipes, named, &inputs)?;
        let [v, i, o, m] = fresh;
        let old = OldArrays {
            shared: self.shared.clone(),
            arrays: [
                v.map(|b| std::mem::replace(&mut self.vertices, b)),
                i.map(|b| std::mem::replace(&mut self.indices, b)),
                o.map(|b| std::mem::replace(&mut self.objects, b)),
                m.map(|b| std::mem::replace(&mut self.materials, b)),
            ],
            pool: std::mem::replace(&mut self.pool, pool),
            shadow_pool: std::mem::replace(&mut self.shadow_pool, shadow_pool),
        };
        self.set = set;
        self.shadow_set = shadow_set;
        self.arrays = next_arrays();
        Ok(old)
    }

    /// The world set's texture slots name `textures` (slot `i` the view at `i`; null, or none past
    /// the end: the empty view): the two sets made again over the same buffers and maps (DW-31: an
    /// albedo effect's ring landed or went). Returns the old pools, to retire past the last frame
    /// that used them. On an error nothing changed.
    pub fn set_textures(
        &mut self,
        pipes: &WorldPipelines,
        staging: vk::Buffer,
        empty: vk::ImageView,
        textures: &[vk::ImageView],
    ) -> GpuResult<OldShadows> {
        let textures: Vec<vk::ImageView> = textures
            .iter()
            .take(MAX_WORLD_TEXTURES as usize)
            .copied()
            .collect();
        let inputs = SetInputs {
            staging,
            empty,
            holes: &self.holes,
            instances: &self.instances,
            shadow_sample: self.shadows.sample,
            shadow_sampler: self.shadow_sampler,
            texture_sampler: self.texture_sampler,
            textures: &textures,
        };
        let (pool, set, shadow_pool, shadow_set) = world_sets(
            &self.shared.device,
            pipes,
            [
                &self.vertices,
                &self.indices,
                &self.objects,
                &self.materials,
            ],
            &inputs,
        )?;
        let old = OldShadows {
            shared: self.shared.clone(),
            image: None,
            views: Vec::new(),
            pool: std::mem::replace(&mut self.pool, pool),
            shadow_pool: std::mem::replace(&mut self.shadow_pool, shadow_pool),
        };
        self.set = set;
        self.shadow_set = shadow_set;
        self.textures = textures;
        Ok(old)
    }

    /// Bytes of device memory these buffers and the shadow maps take (measurements).
    pub fn bytes(&self) -> u64 {
        let maps = SHADOW_SIZE as u64 * SHADOW_SIZE as u64 * self.shadow_views.len() as u64 * 4;
        self.vertices.size()
            + self.indices.size()
            + self.objects.size()
            + self.materials.size()
            + self.holes.size()
            + self.instances.size()
            + maps
    }
}

impl Drop for WorldBuffers {
    fn drop(&mut self) {
        // SAFETY: the world is dropped after the last frame that used it (or with the queue idle at
        // shutdown); destroying a pool frees its set; null handles are skipped.
        unsafe {
            let dev = &self.shared.device;
            for v in self.shadow_views.drain(..) {
                dev.destroy_image_view(v, None);
            }
            if self.shadow_pool != vk::DescriptorPool::null() {
                dev.destroy_descriptor_pool(self.shadow_pool, None);
            }
            if self.pool != vk::DescriptorPool::null() {
                dev.destroy_descriptor_pool(self.pool, None);
            }
            dev.destroy_sampler(self.shadow_sampler, None);
            dev.destroy_sampler(self.texture_sampler, None);
        }
    }
}

/// Copies what a grown world's old buffers hold into its new ones (DW-12): `bytes` of each
/// (vertices, indices, objects, materials), after the earlier frames' copies into the old ones and
/// before this frame's copies and passes. Outside any pass.
pub(crate) fn copy_grown(
    rec: &WorldRecorder<'_>,
    old: &OldArrays,
    new: &WorldBuffers,
    bytes: [u64; 4],
) {
    use vk::AccessFlags2 as A;
    use vk::PipelineStageFlags2 as S;
    let before = [vk::MemoryBarrier2::default()
        .src_stage_mask(S::COPY)
        .src_access_mask(A::TRANSFER_WRITE)
        .dst_stage_mask(S::COPY)
        .dst_access_mask(A::TRANSFER_READ | A::TRANSFER_WRITE)];
    let after = [vk::MemoryBarrier2::default()
        .src_stage_mask(S::COPY)
        .src_access_mask(A::TRANSFER_WRITE)
        .dst_stage_mask(S::COPY | S::VERTEX_SHADER | S::FRAGMENT_SHADER | S::INDEX_INPUT)
        .dst_access_mask(A::TRANSFER_WRITE | A::SHADER_STORAGE_READ | A::INDEX_READ)];
    let news = [&new.vertices, &new.indices, &new.objects, &new.materials];
    let pairs = (0..4).filter_map(|i| old.arrays[i].as_ref().map(|src| (src, news[i], bytes[i])));
    // SAFETY: recording outside any pass into this frame's command buffer; the old buffers have
    // TRANSFER_SRC usage and the new TRANSFER_DST; every range lies inside both buffers; the old
    // buffers live until this frame has completed (the caller retires them past it).
    unsafe {
        rec.dev.cmd_pipeline_barrier2(
            rec.cb,
            &vk::DependencyInfo::default().memory_barriers(&before),
        );
        for (src, dst, n) in pairs {
            let n = n.min(src.size()).min(dst.size());
            if n > 0 {
                rec.dev.cmd_copy_buffer(
                    rec.cb,
                    src.handle,
                    dst.handle,
                    &[vk::BufferCopy {
                        src_offset: 0,
                        dst_offset: 0,
                        size: n,
                    }],
                );
            }
        }
        rec.dev.cmd_pipeline_barrier2(
            rec.cb,
            &vk::DependencyInfo::default().memory_barriers(&after),
        );
    }
}

/// One splat cloud on the GPU (C9.4, World W-41, W-47): the splat arena of 16-byte records (block
/// headers, then splats, per resident chunk), the view-dependent colour stream, and the chunk table
/// of [`CHUNK_SLOTS`] rows that an order key's high half indexes.
pub struct SplatBuffers {
    pub(crate) arena: Buffer,
    pub(crate) sh: Buffer,
    pub(crate) chunks: Buffer,
    /// The chunk table has been zeroed once: a row never written draws nothing.
    pub(crate) cleared: bool,
}

impl std::fmt::Debug for SplatBuffers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SplatBuffers")
            .field("arena", &self.arena.size())
            .field("sh", &self.sh.size())
            .finish_non_exhaustive()
    }
}

impl SplatBuffers {
    /// Buffers for `records` 16-byte splat records and `sh_records` 16-byte colour records.
    /// On the 3D worker (DW-26): mapped where [`world_mapped`] says.
    pub fn new(gpu: &Gpu, records: u64, sh_records: u64) -> GpuResult<SplatBuffers> {
        let storage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST;
        let arena = world_buffer(gpu, records.max(1).saturating_mul(16).max(1024), storage)?;
        let sh = world_buffer(gpu, sh_records.max(1).saturating_mul(16).max(1024), storage)?;
        let chunks = world_buffer(
            gpu,
            CHUNK_SLOTS * size_of::<SplatChunkGpu>() as u64,
            storage,
        )?;
        Ok(SplatBuffers {
            arena,
            sh,
            chunks,
            cleared: false,
        })
    }

    /// Bytes of device memory these buffers take (measurements).
    pub fn bytes(&self) -> u64 {
        self.arena.size() + self.sh.size() + self.chunks.size()
    }
}

/// What one view draws of one cloud: the order buffer the worker's latest order is copied into
/// (one copy, G3) and the descriptor set of its `over` pass.
pub struct SplatDraw {
    shared: Arc<DeviceShared>,
    pub(crate) order: Buffer,
    /// Keys the order buffer holds at most.
    pub(crate) capacity: u32,
    pool: vk::DescriptorPool,
    pub(crate) set: vk::DescriptorSet,
    /// The world's growable buffers its set names ([`WorldBuffers::arrays`]).
    pub(crate) arrays: u64,
}

impl std::fmt::Debug for SplatDraw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SplatDraw")
            .field("capacity", &self.capacity)
            .finish_non_exhaustive()
    }
}

/// A view's order buffer of `capacity` keys (at least one) for one cloud: on the 3D worker
/// (DW-26), mapped where [`world_mapped`] says.
pub fn order_buffer(gpu: &Gpu, capacity: u32) -> GpuResult<Buffer> {
    world_buffer(
        gpu,
        capacity.max(1) as u64 * 4,
        vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
    )
}

impl SplatDraw {
    /// The draw over order buffer `order` (the 3D worker made it, [`order_buffer`], DW-26) with the
    /// set naming the view block in `staging`, the world's objects, the cloud's buffers and the
    /// layer's depth: the set alone is made here, on the Stage thread.
    pub fn with_order(
        gpu: &Gpu,
        pipes: &WorldPipelines,
        staging: vk::Buffer,
        world: &WorldBuffers,
        cloud: &SplatBuffers,
        layer: &WorldLayerGpu,
        order: Buffer,
    ) -> GpuResult<SplatDraw> {
        let shared = gpu.shared.clone();
        let capacity = (order.size() / 4).min(u32::MAX as u64) as u32;
        let (pool, set) = splat_set(&shared.device, pipes, staging, world, cloud, layer, &order)?;
        Ok(SplatDraw {
            shared,
            order,
            capacity,
            pool,
            set,
            arrays: world.arrays,
        })
    }

    /// A set naming the world's buffers as they are now and `layer`'s depth, over the same order
    /// buffer (DW-12's growth, a resized layer; DW-26 keeps the order buffer rather than ask the
    /// worker for a new one). Returns the old set's pool, to retire past the last frame that used
    /// it. On an error nothing changed.
    pub fn rebind(
        &mut self,
        pipes: &WorldPipelines,
        staging: vk::Buffer,
        world: &WorldBuffers,
        cloud: &SplatBuffers,
        layer: &WorldLayerGpu,
    ) -> GpuResult<OldSet> {
        let (pool, set) = splat_set(
            &self.shared.device,
            pipes,
            staging,
            world,
            cloud,
            layer,
            &self.order,
        )?;
        self.set = set;
        self.arrays = world.arrays;
        Ok(OldSet {
            shared: self.shared.clone(),
            pool: std::mem::replace(&mut self.pool, pool),
        })
    }

    /// Bytes of device memory its order buffer takes (measurements).
    pub fn bytes(&self) -> u64 {
        self.order.size()
    }
}

/// The `over` pass's set of one view and cloud, in a pool of its own: the view block in
/// `staging`, the world's objects, the cloud's buffers, `order` and the layer's depth.
fn splat_set(
    dev: &ash::Device,
    pipes: &WorldPipelines,
    staging: vk::Buffer,
    world: &WorldBuffers,
    cloud: &SplatBuffers,
    layer: &WorldLayerGpu,
    order: &Buffer,
) -> GpuResult<(vk::DescriptorPool, vk::DescriptorSet)> {
    let sizes = [
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
            descriptor_count: 1,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::STORAGE_BUFFER,
            descriptor_count: 5,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLED_IMAGE,
            descriptor_count: 1,
        },
    ];
    let pi = vk::DescriptorPoolCreateInfo::default()
        .max_sets(1)
        .pool_sizes(&sizes);
    // SAFETY: valid create info; destroyed by the owner of the set (or below on error).
    let pool =
        unsafe { dev.create_descriptor_pool(&pi, None) }.ctx("vkCreateDescriptorPool (splats)")?;
    let layouts = [pipes.splat_set_layout];
    let ai = vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(pool)
        .set_layouts(&layouts);
    // SAFETY: the pool has room for this one set.
    let set = match unsafe { dev.allocate_descriptor_sets(&ai) } {
        Ok(sets) => sets[0],
        Err(e) => {
            // SAFETY: the pool holds no set.
            unsafe { dev.destroy_descriptor_pool(pool, None) };
            return Err(GpuError::Vk(e, "vkAllocateDescriptorSets (splats)"));
        }
    };
    let whole = |b: &Buffer| {
        [vk::DescriptorBufferInfo {
            buffer: b.handle,
            offset: 0,
            range: vk::WHOLE_SIZE,
        }]
    };
    let view = [vk::DescriptorBufferInfo {
        buffer: staging,
        offset: 0,
        range: size_of::<SplatViewGpu>() as u64,
    }];
    let (objects, chunks, arena, order, sh) = (
        whole(&world.objects),
        whole(&cloud.chunks),
        whole(&cloud.arena),
        whole(order),
        whole(&cloud.sh),
    );
    let depth = [vk::DescriptorImageInfo {
        sampler: vk::Sampler::null(),
        image_view: layer.depth.sample,
        image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    }];
    let w = |binding: u32, ty: vk::DescriptorType| {
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(binding)
            .descriptor_type(ty)
    };
    let writes = [
        w(0, vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).buffer_info(&view),
        w(1, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&objects),
        w(2, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&chunks),
        w(3, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&arena),
        w(4, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&order),
        w(5, vk::DescriptorType::SAMPLED_IMAGE).image_info(&depth),
        w(6, vk::DescriptorType::STORAGE_BUFFER).buffer_info(&sh),
    ];
    // SAFETY: the set is fresh and bound nowhere; the buffers and the view outlive it (its owner
    // drops it before the layer and the cloud's and world's buffers, past their last frame).
    unsafe { dev.update_descriptor_sets(&writes, &[]) };
    Ok((pool, set))
}

/// The pool of a set a [`SplatDraw`] no longer uses ([`SplatDraw::rebind`]): destroyed past the
/// last frame that used it.
pub struct OldSet {
    shared: Arc<DeviceShared>,
    pool: vk::DescriptorPool,
}

impl std::fmt::Debug for OldSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OldSet").finish_non_exhaustive()
    }
}

impl Drop for OldSet {
    fn drop(&mut self) {
        // SAFETY: dropped past the last frame that used its set; destroying the pool frees it.
        unsafe { self.shared.device.destroy_descriptor_pool(self.pool, None) };
    }
}

impl Drop for SplatDraw {
    fn drop(&mut self) {
        // SAFETY: dropped past the last frame that used it; destroying the pool frees its set.
        unsafe { self.shared.device.destroy_descriptor_pool(self.pool, None) };
    }
}

/// One cloud's draw in an `over` pass: its set, the dynamic offset of its [`SplatViewGpu`] in
/// staging, and the range of its order buffer to draw (`first + count ≤ capacity`).
#[derive(Clone, Copy, Debug)]
pub struct OverDraw {
    pub set: vk::DescriptorSet,
    pub view_off: u32,
    pub first: u32,
    pub count: u32,
    pub capacity: u32,
}

/// Zeroes a cloud's chunk table once, before any row is copied into it, so that a key naming a
/// slot never written draws nothing (its count is 0).
pub(crate) fn clear_chunks(rec: &WorldRecorder<'_>, cloud: &mut SplatBuffers) {
    if cloud.cleared {
        return;
    }
    use vk::AccessFlags2 as A;
    use vk::PipelineStageFlags2 as S;
    let b = [vk::MemoryBarrier2::default()
        .src_stage_mask(S::CLEAR)
        .src_access_mask(A::TRANSFER_WRITE)
        .dst_stage_mask(S::COPY | S::VERTEX_SHADER)
        .dst_access_mask(A::TRANSFER_WRITE | A::SHADER_STORAGE_READ)];
    // SAFETY: recording outside any pass into this frame's command buffer; the buffer has
    // TRANSFER_DST usage and no frame has read it yet.
    unsafe {
        rec.dev
            .cmd_fill_buffer(rec.cb, cloud.chunks.handle, 0, vk::WHOLE_SIZE, 0);
        rec.dev
            .cmd_pipeline_barrier2(rec.cb, &vk::DependencyInfo::default().memory_barriers(&b));
    }
    cloud.cleared = true;
}

/// The `over` pass of a spatial view (C9.2 OVER): every cloud's splats in its latest order into
/// `over`, cleared to transparent, over `extent` (its sub-rectangle at `s · over_scale`). Each
/// fragment tests the layer's depth itself, so the depth must be readable (the opaque pass leaves
/// it so). A draw whose range is not inside its order buffer is skipped (DR-22).
pub(crate) fn over_pass(
    rec: &WorldRecorder<'_>,
    layer: &mut WorldLayerGpu,
    extent: [u32; 2],
    draws: &[OverDraw],
) {
    use vk::AccessFlags2 as A;
    use vk::ImageLayout as L;
    use vk::PipelineStageFlags2 as S;
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let barrier = |old: L, new: L, src: (S, A), dst: (S, A)| {
        let b = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(src.0)
            .src_access_mask(src.1)
            .dst_stage_mask(dst.0)
            .dst_access_mask(dst.1)
            .old_layout(old)
            .new_layout(new)
            .image(layer.over.image)
            .subresource_range(range)];
        // SAFETY: recording outside any pass; the image lives past this frame.
        unsafe {
            rec.dev.cmd_pipeline_barrier2(
                rec.cb,
                &vk::DependencyInfo::default().image_memory_barriers(&b),
            )
        };
    };
    barrier(
        L::UNDEFINED,
        L::COLOR_ATTACHMENT_OPTIMAL,
        (S::FRAGMENT_SHADER, A::NONE),
        (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE),
    );
    let colour = [vk::RenderingAttachmentInfo::default()
        .image_view(layer.over.attach)
        .image_layout(L::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .clear_value(vk::ClearValue {
            color: vk::ClearColorValue { float32: [0.0; 4] },
        })
        .store_op(vk::AttachmentStoreOp::STORE)];
    let extent = [
        extent[0].clamp(1, layer.over_size[0]),
        extent[1].clamp(1, layer.over_size[1]),
    ];
    let area = vk::Rect2D {
        offset: vk::Offset2D { x: 0, y: 0 },
        extent: vk::Extent2D {
            width: extent[0],
            height: extent[1],
        },
    };
    let info = vk::RenderingInfo::default()
        .render_area(area)
        .layer_count(1)
        .color_attachments(&colour);
    let vp = [vk::Viewport {
        x: 0.0,
        y: 0.0,
        width: extent[0] as f32,
        height: extent[1] as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    }];
    // SAFETY: the view belongs to a live image in COLOR_ATTACHMENT_OPTIMAL (barrier above); the
    // pipeline was made for its format; each set names live buffers and the layer's depth, which
    // the opaque pass left in SHADER_READ_ONLY_OPTIMAL; the view blocks lie in this frame's
    // staging slice; every instance range was checked against its order buffer.
    unsafe {
        let dev = rec.dev;
        dev.cmd_begin_rendering(rec.cb, &info);
        dev.cmd_set_viewport(rec.cb, 0, &vp);
        dev.cmd_set_scissor(rec.cb, 0, &[area]);
        dev.cmd_bind_pipeline(
            rec.cb,
            vk::PipelineBindPoint::GRAPHICS,
            rec.pipelines.splats,
        );
        for d in draws {
            let inside = d
                .first
                .checked_add(d.count)
                .is_some_and(|end| end <= d.capacity);
            debug_assert!(inside, "a splat draw past its order buffer: {d:?}");
            if d.count == 0 || !inside {
                continue;
            }
            dev.cmd_bind_descriptor_sets(
                rec.cb,
                vk::PipelineBindPoint::GRAPHICS,
                rec.pipelines.splat_layout,
                0,
                &[d.set],
                &[d.view_off],
            );
            dev.cmd_draw(rec.cb, 4, d.count, 0, d.first);
        }
        dev.cmd_end_rendering(rec.cb);
    }
    barrier(
        L::COLOR_ATTACHMENT_OPTIMAL,
        L::SHADER_READ_ONLY_OPTIMAL,
        (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE),
        (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
    );
    layer.over_ready = true;
}

/// The shadow maps' first use: both layers cleared to "lit everywhere" (reversed Z: depth 0 is
/// far) and left readable, so the opaque pass may sample a layer no shadow pass has drawn.
pub(crate) fn shadow_maps_init(rec: &WorldRecorder<'_>, wb: &mut WorldBuffers) {
    if wb.shadows_ready {
        return;
    }
    use vk::AccessFlags2 as A;
    use vk::ImageLayout as L;
    use vk::PipelineStageFlags2 as S;
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::DEPTH,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: wb.shadow_views.len() as u32,
    };
    let to_dst = [vk::ImageMemoryBarrier2::default()
        .src_stage_mask(S::NONE)
        .dst_stage_mask(S::CLEAR)
        .dst_access_mask(A::TRANSFER_WRITE)
        .old_layout(L::UNDEFINED)
        .new_layout(L::TRANSFER_DST_OPTIMAL)
        .image(wb.shadow_image)
        .subresource_range(range)];
    let to_read = [vk::ImageMemoryBarrier2::default()
        .src_stage_mask(S::CLEAR)
        .src_access_mask(A::TRANSFER_WRITE)
        .dst_stage_mask(S::FRAGMENT_SHADER | S::EARLY_FRAGMENT_TESTS)
        .dst_access_mask(A::SHADER_SAMPLED_READ | A::DEPTH_STENCIL_ATTACHMENT_WRITE)
        .old_layout(L::TRANSFER_DST_OPTIMAL)
        .new_layout(L::SHADER_READ_ONLY_OPTIMAL)
        .image(wb.shadow_image)
        .subresource_range(range)];
    // SAFETY: recording outside any pass; the image has TRANSFER_DST usage and is in the layouts
    // the barriers name.
    unsafe {
        rec.dev.cmd_pipeline_barrier2(
            rec.cb,
            &vk::DependencyInfo::default().image_memory_barriers(&to_dst),
        );
        rec.dev.cmd_clear_depth_stencil_image(
            rec.cb,
            wb.shadow_image,
            L::TRANSFER_DST_OPTIMAL,
            &vk::ClearDepthStencilValue {
                depth: 0.0,
                stencil: 0,
            },
            &[range],
        );
        rec.dev.cmd_pipeline_barrier2(
            rec.cb,
            &vk::DependencyInfo::default().image_memory_barriers(&to_read),
        );
    }
    wb.shadows_ready = true;
}

/// One shadow map (C9.2 SHADOW(i)): the light's caster list (`count` indexed indirect commands at
/// `cmds_off` in staging) depth-only into layer `layer`, its view block at `view_off`; the layer
/// is readable by the opaque pass afterwards. The maps must have been initialised
/// ([`shadow_maps_init`]).
pub(crate) fn shadow_pass(
    rec: &WorldRecorder<'_>,
    wb: &WorldBuffers,
    layer: u32,
    view_off: u32,
    cmds_off: u32,
    count: u32,
) {
    use vk::AccessFlags2 as A;
    use vk::ImageLayout as L;
    use vk::PipelineStageFlags2 as S;
    let Some(&target) = wb.shadow_views.get(layer as usize) else {
        return;
    };
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::DEPTH,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: layer,
        layer_count: 1,
    };
    let barrier = |old: L, new: L, src: (S, A), dst: (S, A)| {
        let b = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(src.0)
            .src_access_mask(src.1)
            .dst_stage_mask(dst.0)
            .dst_access_mask(dst.1)
            .old_layout(old)
            .new_layout(new)
            .image(wb.shadow_image)
            .subresource_range(range)];
        // SAFETY: recording outside any pass; the image lives as long as the world's buffers.
        unsafe {
            rec.dev.cmd_pipeline_barrier2(
                rec.cb,
                &vk::DependencyInfo::default().image_memory_barriers(&b),
            )
        };
    };
    barrier(
        L::UNDEFINED,
        L::DEPTH_ATTACHMENT_OPTIMAL,
        (S::FRAGMENT_SHADER, A::NONE),
        (
            S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS,
            A::DEPTH_STENCIL_ATTACHMENT_WRITE | A::DEPTH_STENCIL_ATTACHMENT_READ,
        ),
    );
    let depth = vk::RenderingAttachmentInfo::default()
        .image_view(target)
        .image_layout(L::DEPTH_ATTACHMENT_OPTIMAL)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .clear_value(vk::ClearValue {
            depth_stencil: vk::ClearDepthStencilValue {
                depth: 0.0,
                stencil: 0,
            },
        })
        .store_op(vk::AttachmentStoreOp::STORE);
    let area = vk::Rect2D {
        offset: vk::Offset2D { x: 0, y: 0 },
        extent: vk::Extent2D {
            width: SHADOW_SIZE,
            height: SHADOW_SIZE,
        },
    };
    let info = vk::RenderingInfo::default()
        .render_area(area)
        .layer_count(1)
        .depth_attachment(&depth);
    let vp = [vk::Viewport {
        x: 0.0,
        y: 0.0,
        width: SHADOW_SIZE as f32,
        height: SHADOW_SIZE as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    }];
    let stride = size_of::<DrawIndexed>() as u32;
    // SAFETY: the view is a live layer of the shadow image in DEPTH_ATTACHMENT_OPTIMAL (barrier
    // above); the pipeline was made for its format; the set names live buffers; the commands and
    // the view block lie in this frame's staging slice and every command was checked against the
    // world's buffers by the caller.
    unsafe {
        let dev = rec.dev;
        dev.cmd_begin_rendering(rec.cb, &info);
        dev.cmd_set_viewport(rec.cb, 0, &vp);
        dev.cmd_set_scissor(rec.cb, 0, &[area]);
        dev.cmd_bind_pipeline(
            rec.cb,
            vk::PipelineBindPoint::GRAPHICS,
            rec.pipelines.shadow,
        );
        dev.cmd_bind_descriptor_sets(
            rec.cb,
            vk::PipelineBindPoint::GRAPHICS,
            rec.pipelines.shadow_layout,
            0,
            &[wb.shadow_set],
            &[view_off],
        );
        dev.cmd_bind_index_buffer(rec.cb, wb.indices.handle, 0, vk::IndexType::UINT32);
        let mut done = 0;
        while done < count {
            let n = (count - done).min(rec.max_draws.max(1));
            dev.cmd_draw_indexed_indirect(
                rec.cb,
                rec.staging,
                cmds_off as u64 + done as u64 * stride as u64,
                n,
                stride,
            );
            done += n;
        }
        dev.cmd_end_rendering(rec.cb);
    }
    barrier(
        L::DEPTH_ATTACHMENT_OPTIMAL,
        L::SHADER_READ_ONLY_OPTIMAL,
        (S::LATE_FRAGMENT_TESTS, A::DEPTH_STENCIL_ATTACHMENT_WRITE),
        (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
    );
}
