//! The 3D world on the Stage's one device (design: `04c` C9.1–C9.2; the World workstream's
//! `lince_world::shaders` describes every pass, DECISIONS.md W-01): the world pipelines, made by
//! Prep with the others (G6); the world's buffers and its descriptor set; one world layer per
//! spatial view (colour, depth and `over`).
//!
//! What a spatial frame records, in order (C9.2): the staged copies of the world's tables and
//! mesh uploads (G3); the opaque pass into the layer's colour and depth at scale `s`, the ground
//! after it; then, in the output pass, WorldBlit, the faces through the spatial ubershader (each
//! fragment tested against the layer's depth), OverBlit. Only a stale layer is redrawn: typing on
//! a face in a still 3D view records no world pass.

use super::device::DeviceShared;
use super::memory::{Buffer, MemoryKind};
use super::{Gpu, GpuError, GpuResult, VkCtx};
use ash::vk;
use lince_world::gpu::{ObjectGpu, MaterialGpu, Vertex, WorldViewGpu, HOLE_WORDS, MAX_WORLD_TEXTURES, MAX_SHADOWS};
use lince_world::shaders::{BindingKind, Blend, Compare, Cull, PassDesc, Topology};
use std::sync::Arc;

/// Formats of the world layer (`lince_world::shaders::formats`).
pub const LAYER_COLOUR: vk::Format = vk::Format::R8G8B8A8_SRGB;
/// The same image read raw by WorldBlit: the scene blends in encoded space.
pub const LAYER_COLOUR_RAW: vk::Format = vk::Format::R8G8B8A8_UNORM;
pub const LAYER_DEPTH: vk::Format = vk::Format::D32_SFLOAT;
/// Side of a shadow map.
pub const SHADOW_SIZE: u32 = 1024;
/// Sky behind the world: premultiplied, encoded (the layer's sRGB attachment encodes the clear
/// value, so this is given in linear light).
pub const SKY: [f32; 4] = [0.010, 0.012, 0.018, 1.0];

/// SPIR-V of the world passes the Stage records today.
#[derive(Clone, Debug)]
pub struct WorldShaders {
    pub opaque_vs: Vec<u32>,
    pub opaque_fs: Vec<u32>,
    pub ground_vs: Vec<u32>,
    pub ground_fs: Vec<u32>,
}

/// Translates the World workstream's WGSL with the Stage's naga and options. On the Prep thread.
pub fn translate_world() -> GpuResult<WorldShaders> {
    use super::shaders::{check, to_spirv};
    let world = check(lince_world::shaders::WORLD_WGSL, "world.wgsl")?;
    let o = lince_world::shaders::OPAQUE;
    let g = lince_world::shaders::GROUND;
    Ok(WorldShaders {
        opaque_vs: to_spirv(&world, naga::ShaderStage::Vertex, o.vertex)?,
        opaque_fs: to_spirv(&world, naga::ShaderStage::Fragment, o.fragment.unwrap_or("fs_main"))?,
        ground_vs: to_spirv(&world, naga::ShaderStage::Vertex, g.vertex)?,
        ground_fs: to_spirv(&world, naga::ShaderStage::Fragment, g.fragment.unwrap_or("fs_ground"))?,
    })
}

/// The world pipelines and the layout of their one descriptor set (`WORLD_SET`).
pub struct WorldPipelines {
    shared: Arc<DeviceShared>,
    pub(crate) set_layout: vk::DescriptorSetLayout,
    pub(crate) layout: vk::PipelineLayout,
    pub(crate) opaque: vk::Pipeline,
    pub(crate) ground: vk::Pipeline,
}

impl std::fmt::Debug for WorldPipelines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldPipelines").finish_non_exhaustive()
    }
}

fn descriptor_type(kind: BindingKind) -> vk::DescriptorType {
    match kind {
        // The view block lives in the frame's staging slice: a dynamic offset per frame.
        BindingKind::Uniform => vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
        BindingKind::StorageRead => vk::DescriptorType::STORAGE_BUFFER,
        BindingKind::DepthTexture | BindingKind::TextureArray => vk::DescriptorType::SAMPLED_IMAGE,
        BindingKind::ComparisonSampler | BindingKind::Sampler => vk::DescriptorType::SAMPLER,
    }
}

impl WorldPipelines {
    /// Creates the set layout and the opaque and ground pipelines. On the Prep thread.
    pub fn create(gpu: &Gpu, shaders: &WorldShaders, cache: vk::PipelineCache) -> GpuResult<WorldPipelines> {
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let bindings: Vec<vk::DescriptorSetLayoutBinding> = lince_world::shaders::WORLD_SET
            .iter()
            .map(|b| {
                let mut stages = vk::ShaderStageFlags::empty();
                if b.vertex {
                    stages |= vk::ShaderStageFlags::VERTEX;
                }
                if b.fragment {
                    stages |= vk::ShaderStageFlags::FRAGMENT;
                }
                let count = if b.kind == BindingKind::TextureArray { MAX_WORLD_TEXTURES } else { 1 };
                vk::DescriptorSetLayoutBinding::default().binding(b.binding).descriptor_type(descriptor_type(b.kind)).descriptor_count(count).stage_flags(stages)
            })
            .collect();
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        // SAFETY: valid create info; destroyed in Drop.
        let set_layout = unsafe { dev.create_descriptor_set_layout(&info, None) }.ctx("vkCreateDescriptorSetLayout (world)")?;
        let layouts = [set_layout];
        let li = vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts);
        // SAFETY: valid create info; destroyed in Drop (the set layout above on failure too).
        let layout = match unsafe { dev.create_pipeline_layout(&li, None) } {
            Ok(l) => l,
            Err(e) => {
                // SAFETY: unused.
                unsafe { dev.destroy_descriptor_set_layout(set_layout, None) };
                return Err(GpuError::Vk(e, "vkCreatePipelineLayout (world)"));
            }
        };
        let mut this = WorldPipelines { shared: shared.clone(), set_layout, layout, opaque: vk::Pipeline::null(), ground: vk::Pipeline::null() };
        this.opaque = create_pass(dev, cache, layout, &lince_world::shaders::OPAQUE, &shaders.opaque_vs, &shaders.opaque_fs)?;
        this.ground = create_pass(dev, cache, layout, &lince_world::shaders::GROUND, &shaders.ground_vs, &shaders.ground_fs)?;
        Ok(this)
    }
}

impl Drop for WorldPipelines {
    fn drop(&mut self) {
        self.shared.wait_idle();
        // SAFETY: the queue is idle, so no frame uses these objects.
        unsafe {
            let dev = &self.shared.device;
            for p in [self.opaque, self.ground] {
                if p != vk::Pipeline::null() {
                    dev.destroy_pipeline(p, None);
                }
            }
            dev.destroy_pipeline_layout(self.layout, None);
            dev.destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}

/// One pipeline from a World pass description, for the layer's formats.
fn create_pass(dev: &ash::Device, cache: vk::PipelineCache, layout: vk::PipelineLayout, pass: &PassDesc, vs: &[u32], fs: &[u32]) -> GpuResult<vk::Pipeline> {
    let module = |words: &[u32]| -> GpuResult<vk::ShaderModule> {
        let info = vk::ShaderModuleCreateInfo::default().code(words);
        // SAFETY: SPIR-V naga produced for this device's features.
        unsafe { dev.create_shader_module(&info, None) }.ctx("vkCreateShaderModule (world)")
    };
    let vsm = module(vs)?;
    let fsm = match module(fs) {
        Ok(m) => m,
        Err(e) => {
            // SAFETY: unused module.
            unsafe { dev.destroy_shader_module(vsm, None) };
            return Err(e);
        }
    };
    let vname = std::ffi::CString::new(pass.vertex).map_err(|_| GpuError::Shader("entry name".into()))?;
    let fname = std::ffi::CString::new(pass.fragment.unwrap_or("fs_main")).map_err(|_| GpuError::Shader("entry name".into()))?;
    let stages = [
        vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vsm).name(&vname),
        vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(fsm).name(&fname),
    ];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let topology = match pass.topology {
        Topology::TriangleList => vk::PrimitiveTopology::TRIANGLE_LIST,
        Topology::TriangleStrip => vk::PrimitiveTopology::TRIANGLE_STRIP,
    };
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(topology);
    let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
    let (bias, (bc, bs)) = (pass.depth_bias.is_some(), pass.depth_bias.unwrap_or((0.0, 0.0)));
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(if pass.cull == Cull::Back { vk::CullModeFlags::BACK } else { vk::CullModeFlags::NONE })
        .front_face(if pass.front_face_clockwise { vk::FrontFace::CLOCKWISE } else { vk::FrontFace::COUNTER_CLOCKWISE })
        .depth_bias_enable(bias)
        .depth_bias_constant_factor(bc)
        .depth_bias_slope_factor(bs)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let compare = match pass.depth_test {
        Some(Compare::Greater) => vk::CompareOp::GREATER,
        Some(Compare::GreaterOrEqual) => vk::CompareOp::GREATER_OR_EQUAL,
        None => vk::CompareOp::ALWAYS,
    };
    let depth = vk::PipelineDepthStencilStateCreateInfo::default().depth_test_enable(pass.depth_test.is_some()).depth_write_enable(pass.depth_write).depth_compare_op(compare);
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
    let blend_state = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachment);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let colour_formats = [LAYER_COLOUR];
    let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&colour_formats).depth_attachment_format(LAYER_DEPTH);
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
    // SAFETY: a module may be destroyed once pipeline creation has returned.
    unsafe {
        dev.destroy_shader_module(vsm, None);
        dev.destroy_shader_module(fsm, None);
    }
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

fn layer_image(gpu: &Gpu, w: u32, h: u32, layers: u32, format: vk::Format, sample_format: vk::Format, usage: vk::ImageUsageFlags) -> GpuResult<LayerImage> {
    let shared = gpu.shared.clone();
    let dev = &shared.device;
    let depth = format == LAYER_DEPTH;
    let mutable = format != sample_format;
    let info = vk::ImageCreateInfo::default()
        .flags(if mutable { vk::ImageCreateFlags::MUTABLE_FORMAT } else { vk::ImageCreateFlags::empty() })
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D { width: w.max(1), height: h.max(1), depth: 1 })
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
    let ty = (0..shared.mem_props.memory_type_count)
        .find(|&i| req.memory_type_bits & (1 << i) != 0 && shared.mem_props.memory_types[i as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL))
        .or_else(|| (0..32).find(|&i| req.memory_type_bits & (1 << i) != 0));
    let Some(ty) = ty else {
        // SAFETY: unused image.
        unsafe { dev.destroy_image(image, None) };
        return Err(GpuError::Missing("memory for a world layer".into()));
    };
    let alloc = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty);
    // SAFETY: valid allocate info.
    let memory = match unsafe { dev.allocate_memory(&alloc, None) } {
        Ok(m) => m,
        Err(e) => {
            // SAFETY: unused image.
            unsafe { dev.destroy_image(image, None) };
            return Err(GpuError::Vk(e, "vkAllocateMemory (world layer)"));
        }
    };
    // SAFETY: fresh memory of an allowed type and size.
    if let Err(e) = unsafe { dev.bind_image_memory(image, memory, 0) } {
        // SAFETY: unbound memory, unused image.
        unsafe {
            dev.free_memory(memory, None);
            dev.destroy_image(image, None);
        }
        return Err(GpuError::Vk(e, "vkBindImageMemory (world layer)"));
    }
    let aspect = if depth { vk::ImageAspectFlags::DEPTH } else { vk::ImageAspectFlags::COLOR };
    let range = vk::ImageSubresourceRange { aspect_mask: aspect, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: layers };
    let view_type = if layers > 1 { vk::ImageViewType::TYPE_2D_ARRAY } else { vk::ImageViewType::TYPE_2D };
    let view = |fmt: vk::Format| {
        let vi = vk::ImageViewCreateInfo::default().image(image).view_type(view_type).format(fmt).subresource_range(range);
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
    Ok(LayerImage { shared, image, memory, attach, sample })
}

/// The world layer of one spatial view (C9.1): colour and depth at the view's full device size,
/// rendered into a sub-rectangle of scale `s`.
pub struct WorldLayerGpu {
    colour: LayerImage,
    depth: LayerImage,
    pub size: [u32; 2],
    /// Indices of the colour (raw) and depth views in the scene's texture array.
    pub tex_colour: u32,
    pub tex_depth: u32,
    /// The layer has been rendered once (its images left UNDEFINED).
    pub(crate) ready: bool,
}

impl std::fmt::Debug for WorldLayerGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldLayerGpu").field("size", &self.size).field("tex_colour", &self.tex_colour).field("tex_depth", &self.tex_depth).finish()
    }
}

impl WorldLayerGpu {
    /// Makes the layer of a `w × h` view and places its views in the scene's texture array.
    pub fn new(gpu: &Gpu, textures: &mut super::TextureSet, w: u32, h: u32) -> GpuResult<WorldLayerGpu> {
        let colour = layer_image(gpu, w, h, 1, LAYER_COLOUR, LAYER_COLOUR_RAW, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)?;
        let depth = layer_image(gpu, w, h, 1, LAYER_DEPTH, LAYER_DEPTH, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)?;
        let tex_colour = textures.place_external(colour.sample, [w, h]).ok_or(GpuError::Exhausted("texture slots"))?;
        let Some(tex_depth) = textures.place_external(depth.sample, [w, h]) else {
            textures.drop_texture(tex_colour, 0);
            return Err(GpuError::Exhausted("texture slots"));
        };
        Ok(WorldLayerGpu { colour, depth, size: [w, h], tex_colour, tex_depth, ready: false })
    }
}

/// The world's buffers and descriptor set: the vertex and index arenas, the object and material
/// tables, the ground holes, the shadow maps and the samplers. One copy each (G3): changed only by
/// staged copies at the head of a frame.
pub struct WorldBuffers {
    shared: Arc<DeviceShared>,
    pub(crate) vertices: Buffer,
    pub(crate) indices: Buffer,
    pub(crate) objects: Buffer,
    pub(crate) materials: Buffer,
    pub(crate) holes: Buffer,
    shadows: LayerImage,
    shadow_sampler: vk::Sampler,
    texture_sampler: vk::Sampler,
    pool: vk::DescriptorPool,
    pub(crate) set: vk::DescriptorSet,
    /// The shadow maps have been cleared once (to "lit everywhere").
    pub(crate) shadows_ready: bool,
    pub(crate) shadow_image: vk::Image,
}

impl std::fmt::Debug for WorldBuffers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldBuffers").field("vertices", &self.vertices.size()).field("indices", &self.indices.size()).finish_non_exhaustive()
    }
}

impl WorldBuffers {
    /// Buffers for at most `vertices` vertices, `indices` indices, `objects` objects and
    /// `materials` materials, and their descriptor set. `staging` is the frame staging buffer the
    /// view block is read from; `empty` names every world texture (none are decoded yet: W-50).
    #[allow(clippy::too_many_arguments, reason = "the capacities and the objects the set names")]
    pub fn new(gpu: &Gpu, pipes: &WorldPipelines, staging: vk::Buffer, empty: vk::ImageView, vertices: u64, indices: u64, objects: u64, materials: u64) -> GpuResult<WorldBuffers> {
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let storage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST;
        let vertices = Buffer::new(gpu, (vertices.max(1) * size_of::<Vertex>() as u64).max(1024), storage, MemoryKind::DeviceOnly)?;
        let indices = Buffer::new(gpu, (indices.max(1) * 4).max(1024), vk::BufferUsageFlags::INDEX_BUFFER | storage, MemoryKind::DeviceOnly)?;
        let objects = Buffer::new(gpu, (objects.max(1) * size_of::<ObjectGpu>() as u64).max(1024), storage, MemoryKind::DeviceOnly)?;
        let materials = Buffer::new(gpu, (materials.max(1) * size_of::<MaterialGpu>() as u64).max(1024), storage, MemoryKind::DeviceOnly)?;
        let holes = Buffer::new(gpu, (HOLE_WORDS * 4).max(64) as u64, storage, MemoryKind::DeviceOnly)?;
        let shadows = layer_image(gpu, SHADOW_SIZE, SHADOW_SIZE, MAX_SHADOWS as u32, LAYER_DEPTH, LAYER_DEPTH, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST)?;
        let si = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .compare_enable(true)
            .compare_op(vk::CompareOp::GREATER_OR_EQUAL)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        // SAFETY: valid create info; destroyed in Drop.
        let shadow_sampler = unsafe { dev.create_sampler(&si, None) }.ctx("vkCreateSampler (shadow)")?;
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
        let sizes = [
            vk::DescriptorPoolSize { ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC, descriptor_count: 1 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_BUFFER, descriptor_count: 4 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: 1 + MAX_WORLD_TEXTURES },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 2 },
        ];
        let pi = vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes);
        // SAFETY: valid create info.
        let pool = match unsafe { dev.create_descriptor_pool(&pi, None) } {
            Ok(p) => p,
            Err(e) => {
                // SAFETY: unused.
                unsafe {
                    dev.destroy_sampler(shadow_sampler, None);
                    dev.destroy_sampler(texture_sampler, None);
                }
                return Err(GpuError::Vk(e, "vkCreateDescriptorPool (world)"));
            }
        };
        let shadow_image = shadows.image;
        let mut this = WorldBuffers { shared: shared.clone(), vertices, indices, objects, materials, holes, shadows, shadow_sampler, texture_sampler, pool, set: vk::DescriptorSet::null(), shadows_ready: false, shadow_image };
        let layouts = [pipes.set_layout];
        let ai = vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts);
        // SAFETY: the pool has room for this one set.
        this.set = unsafe { dev.allocate_descriptor_sets(&ai) }.ctx("vkAllocateDescriptorSets (world)")?[0];
        let whole = |b: &Buffer| [vk::DescriptorBufferInfo { buffer: b.handle, offset: 0, range: vk::WHOLE_SIZE }];
        let view = [vk::DescriptorBufferInfo { buffer: staging, offset: 0, range: size_of::<WorldViewGpu>() as u64 }];
        let (o, m, v, h) = (whole(&this.objects), whole(&this.materials), whole(&this.vertices), whole(&this.holes));
        let shadow = [vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: this.shadows.sample, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }];
        let ss = [vk::DescriptorImageInfo { sampler: shadow_sampler, image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }];
        let tex: Vec<vk::DescriptorImageInfo> = (0..MAX_WORLD_TEXTURES).map(|_| vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: empty, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }).collect();
        let ts = [vk::DescriptorImageInfo { sampler: texture_sampler, image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }];
        let set = this.set;
        let w = |binding: u32, ty: vk::DescriptorType| vk::WriteDescriptorSet::default().dst_set(set).dst_binding(binding).descriptor_type(ty);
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
        ];
        // SAFETY: the set is fresh and bound nowhere; everything it names lives as long as `this`.
        unsafe { dev.update_descriptor_sets(&writes, &[]) };
        Ok(this)
    }
}

impl Drop for WorldBuffers {
    fn drop(&mut self) {
        // SAFETY: the world is dropped after the last frame that used it (or with the queue idle at
        // shutdown); destroying the pool frees its set.
        unsafe {
            let dev = &self.shared.device;
            dev.destroy_descriptor_pool(self.pool, None);
            dev.destroy_sampler(self.shadow_sampler, None);
            dev.destroy_sampler(self.texture_sampler, None);
        }
    }
}

impl WorldLayerGpu {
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
