//! A mesh effect's body drawn again by the GPU (render's DR-117; gated: `mesh-motion`): the
//! program `lince_world::effect::mesh::gpu` makes of a body's recipe, as a compute pipeline that
//! writes the mesh's every vertex at the time into a buffer of its own, and what a frame records
//! to bring them into the World's vertex arena before its passes read it.
//!
//! ```text
//! before the shadow and opaque passes of a frame that shows the body:
//!   the body's buffer: after the copies of earlier frames read it → the compute writes it
//!     (one invocation a vertex, groups of 64; its one immediate the time)
//!   the arena's range: after the passes of earlier frames read it, and after the compute →
//!     one copy of the buffer into the mesh's vertices
//!   → the vertex stages of this frame's passes read it
//! ```
//!
//! The buffer is the body's own, so the pipeline's one descriptor set names it once and never
//! changes, whatever the arena does (it grows into a new buffer; the copy names the arena of
//! the frame that records it). The mesh's indices and its object stay the World's.
//!
//! Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use.

use super::super::device::DeviceShared;
use super::super::frame::WorldRecorder;
use super::super::memory::{Buffer, MemoryKind};
use super::super::{Gpu, GpuError, GpuResult, VkCtx};
use ash::vk;
use lince_world::effect::mesh::gpu::{BODY_COMPUTE, BODY_GROUP, Program, Target};
use std::sync::Arc;

/// The body's immediates: the time, then padding (`LinceMesh`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct BodyTimeGpu {
    t: f32,
    pad: [f32; 3],
}

/// A body's compute pipeline, its buffer of arena vertices and the set that names it. Made off
/// the Stage thread; dropped past the last frame that recorded it.
pub struct BodyGpu {
    shared: Arc<DeviceShared>,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    buffer: Buffer,
    /// The mesh's vertices: invocations, and arena vertices written.
    pub vertices: u32,
}

impl std::fmt::Debug for BodyGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BodyGpu")
            .field("vertices", &self.vertices)
            .finish_non_exhaustive()
    }
}

impl BodyGpu {
    /// The pipeline of a body's `program` (`Target::Body`) and a buffer for its vertices.
    pub fn new(gpu: &Gpu, program: &Program) -> GpuResult<BodyGpu> {
        use crate::gpu::shaders::{check, to_spirv};
        if program.target != Target::Body || program.vertices == 0 {
            return Err(GpuError::Missing("a body's program".into()));
        }
        let checked = check(&program.wgsl, "mesh body")?;
        let cs = to_spirv(&checked, naga::ShaderStage::Compute, BODY_COMPUTE)?;
        let bytes = u64::from(program.vertices) * size_of::<lince_world::gpu::Vertex>() as u64;
        let buffer = Buffer::new(
            gpu,
            bytes,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC,
            MemoryKind::DeviceOnly,
        )?;
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let mut this = BodyGpu {
            shared: shared.clone(),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
            pool: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
            buffer,
            vertices: program.vertices,
        };
        let binding = [vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::COMPUTE)];
        // SAFETY: valid create infos; every object made here is destroyed in Drop (null ones
        // skipped), so an early return leaves nothing behind.
        unsafe {
            this.set_layout = dev
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&binding),
                    None,
                )
                .ctx("vkCreateDescriptorSetLayout (mesh body)")?;
            let layouts = [this.set_layout];
            let range = [vk::PushConstantRange {
                stage_flags: vk::ShaderStageFlags::COMPUTE,
                offset: 0,
                size: size_of::<BodyTimeGpu>() as u32,
            }];
            this.layout = dev
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(&layouts)
                        .push_constant_ranges(&range),
                    None,
                )
                .ctx("vkCreatePipelineLayout (mesh body)")?;
            let module = dev
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&cs), None)
                .ctx("vkCreateShaderModule (mesh body)")?;
            let name = c"lince_mesh_cs";
            debug_assert_eq!(name.to_str().ok(), Some(BODY_COMPUTE));
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .name(name);
            let info = [vk::ComputePipelineCreateInfo::default()
                .stage(stage)
                .layout(this.layout)];
            let made = dev.create_compute_pipelines(vk::PipelineCache::null(), &info, None);
            dev.destroy_shader_module(module, None);
            this.pipeline =
                made.map_err(|(_, e)| GpuError::Vk(e, "vkCreateComputePipelines (mesh body)"))?[0];
            let sizes = [vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: 1,
            }];
            this.pool = dev
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(1)
                        .pool_sizes(&sizes),
                    None,
                )
                .ctx("vkCreateDescriptorPool (mesh body)")?;
            this.set = dev
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(this.pool)
                        .set_layouts(&layouts),
                )
                .ctx("vkAllocateDescriptorSets (mesh body)")?[0];
            let whole = [vk::DescriptorBufferInfo {
                buffer: this.buffer.handle,
                offset: 0,
                range: vk::WHOLE_SIZE,
            }];
            let write = [vk::WriteDescriptorSet::default()
                .dst_set(this.set)
                .dst_binding(0)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&whole)];
            dev.update_descriptor_sets(&write, &[]);
        }
        Ok(this)
    }

    /// Bytes of its buffer (measurements).
    pub fn bytes(&self) -> u64 {
        self.buffer.size()
    }
}

impl Drop for BodyGpu {
    fn drop(&mut self) {
        // SAFETY: dropped past the last frame that recorded it (or with the queue idle); null
        // handles are skipped; the set goes with its pool.
        unsafe {
            let dev = &self.shared.device;
            if self.pipeline != vk::Pipeline::null() {
                dev.destroy_pipeline(self.pipeline, None);
            }
            if self.pool != vk::DescriptorPool::null() {
                dev.destroy_descriptor_pool(self.pool, None);
            }
            if self.layout != vk::PipelineLayout::null() {
                dev.destroy_pipeline_layout(self.layout, None);
            }
            if self.set_layout != vk::DescriptorSetLayout::null() {
                dev.destroy_descriptor_set_layout(self.set_layout, None);
            }
        }
    }
}

/// Records `body` at time `t` into its buffer and copies it into `arena` from vertex `first`:
/// outside any pass, before the passes that read the arena. Nothing for a range past the arena's
/// end. Whether it was recorded.
pub(crate) fn record_body(
    rec: &WorldRecorder<'_>,
    body: &BodyGpu,
    t: f32,
    arena: &Buffer,
    first: u32,
) -> bool {
    record(rec.dev, rec.cb, body, t, arena, first)
}

fn record(
    dev: &ash::Device,
    cb: vk::CommandBuffer,
    body: &BodyGpu,
    t: f32,
    arena: &Buffer,
    first: u32,
) -> bool {
    use vk::AccessFlags2 as A;
    use vk::PipelineStageFlags2 as S;
    let stride = size_of::<lince_world::gpu::Vertex>() as u64;
    let bytes = u64::from(body.vertices) * stride;
    let dst = u64::from(first) * stride;
    if body.vertices == 0 || dst + bytes > arena.size() || bytes > body.buffer.size() {
        return false;
    }
    let before = [vk::MemoryBarrier2::default()
        .src_stage_mask(S::COPY)
        .src_access_mask(A::TRANSFER_READ)
        .dst_stage_mask(S::COMPUTE_SHADER)
        .dst_access_mask(A::SHADER_STORAGE_WRITE)];
    let to_copy = [vk::MemoryBarrier2::default()
        .src_stage_mask(S::COMPUTE_SHADER | S::VERTEX_SHADER)
        .src_access_mask(A::SHADER_STORAGE_WRITE)
        .dst_stage_mask(S::COPY)
        .dst_access_mask(A::TRANSFER_READ | A::TRANSFER_WRITE)];
    let after = [vk::MemoryBarrier2::default()
        .src_stage_mask(S::COPY)
        .src_access_mask(A::TRANSFER_WRITE)
        .dst_stage_mask(S::VERTEX_SHADER)
        .dst_access_mask(A::SHADER_STORAGE_READ)];
    let push = BodyTimeGpu { t, pad: [0.0; 3] };
    let region = [vk::BufferCopy {
        src_offset: 0,
        dst_offset: dst,
        size: bytes,
    }];
    // SAFETY: recording outside any pass into `cb`. The pipeline, its layout and set are live (the
    // body is retired only past the last frame that recorded it); the set names the body's own
    // buffer, which holds its vertices × 28 bytes (made so) and which the program writes only
    // below that (its invocations past the count return); the immediates are the layout's one
    // range, of the compute stage; the copy's source is that buffer and its destination lies
    // inside the arena (checked above).
    unsafe {
        dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().memory_barriers(&before));
        dev.cmd_bind_pipeline(cb, vk::PipelineBindPoint::COMPUTE, body.pipeline);
        dev.cmd_bind_descriptor_sets(
            cb,
            vk::PipelineBindPoint::COMPUTE,
            body.layout,
            0,
            &[body.set],
            &[],
        );
        dev.cmd_push_constants(
            cb,
            body.layout,
            vk::ShaderStageFlags::COMPUTE,
            0,
            bytemuck::bytes_of(&push),
        );
        dev.cmd_dispatch(cb, body.vertices.div_ceil(BODY_GROUP), 1, 1);
        dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().memory_barriers(&to_copy));
        dev.cmd_copy_buffer(cb, body.buffer.handle, arena.handle, &region);
        dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().memory_barriers(&after));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::effect::mesh::gpu::{program, recipe};
    use lince_world::effect::mesh::{Inputs, Prepared, Recipe, Shape, mesh_data};
    use lince_world::math::{oct_decode, unpack_rgba8};

    const INPUTS_STRUCT: &str = "struct ShaderInputs { size: vec2<f32>, time: f32, delta: f32, mouse: vec4<f32>, quantity: f32, quantity_present: u32, task_state: u32, effect_strength: f32, motion_allowed: u32, progress: f32, progress_present: u32, padding: u32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32> };";
    const PRELUDE: &[(&str, &str)] = &[
        ("struct ShaderInputs", INPUTS_STRUCT),
        (
            "struct MeshVertex",
            "struct MeshVertex { position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
        ),
        (
            "struct MeshPoint",
            "struct MeshPoint { local_position: vec3<f32>, world_position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
        ),
    ];
    /// The Showoff's Square: the product's generated sphere and its deformation, the Showoff's colour.
    const GENERATE: &str = "fn generate_vertex(index: u32, vertex_count: u32, inputs: ShaderInputs) -> MeshVertex { let cell = index / 6u; let corner = index % 6u; let u = f32(cell % 32u + u32(corner == 1u || corner == 2u || corner == 4u)) / 32.0; let v = f32(cell / 32u + u32(corner == 2u || corner == 4u || corner == 5u)) / 20.0; let longitude = u * 6.2831853; let latitude = v * 3.1415927; let normal = vec3<f32>(sin(latitude) * cos(longitude), cos(latitude), sin(latitude) * sin(longitude)); return MeshVertex(normal * 0.5, normal, vec2<f32>(u, v)); }";
    const DEFORM: &str = "fn deform_vertex(vertex: MeshVertex, inputs: ShaderInputs) -> MeshVertex { let amount = clamp(inputs.quantity * f32(inputs.quantity_present) * 0.02, -0.2, 0.2); let wave = 0.04 * sin(vertex.position.y * 12.0 + inputs.time * 2.0) * f32(inputs.motion_allowed); return MeshVertex(vertex.position + vertex.normal * (amount + wave), vertex.normal, vertex.uv); }";
    const SHADE: &str = "fn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { let bands = 0.5 + 0.5 * sin(point.local_position.y * 22.0 + inputs.time * f32(inputs.motion_allowed)); let color = mix(vec3<f32>(0.08, 0.55, 0.9), vec3<f32>(0.7, 0.25, 0.95), bands); let light = 0.35 + 0.65 * max(dot(normalize(point.normal), normalize(vec3<f32>(0.5, 0.8, 1.0))), 0.0); return vec4<f32>(color * light, 1.0); }";

    /// `body` at time `t` copied into an arena of its own from vertex 3, read back: its vertices.
    fn run(gpu: &Gpu, body: &BodyGpu, t: f32) -> Vec<lince_world::gpu::Vertex> {
        let shared = &gpu.shared;
        let dev = &shared.device;
        let stride = size_of::<lince_world::gpu::Vertex>() as u64;
        let first = 3u32;
        let total = (u64::from(body.vertices) + u64::from(first) + 2) * stride;
        let arena = Buffer::new(
            gpu,
            total,
            vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::TRANSFER_DST
                | vk::BufferUsageFlags::TRANSFER_SRC,
            MemoryKind::DeviceOnly,
        )
        .expect("arena");
        let out = Buffer::new(
            gpu,
            total,
            vk::BufferUsageFlags::TRANSFER_DST,
            MemoryKind::HostRead,
        )
        .expect("read-back");
        // SAFETY: test scaffolding on a device of its own: one submission, waited for.
        unsafe {
            let pool = dev
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(shared.queue_family),
                    None,
                )
                .expect("pool");
            let cb = dev
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(pool)
                        .command_buffer_count(1),
                )
                .expect("cb")[0];
            dev.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .expect("begin");
            dev.cmd_fill_buffer(cb, arena.handle, 0, vk::WHOLE_SIZE, 0);
            let filled = [vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::CLEAR)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
            dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().memory_barriers(&filled));
            assert!(record(dev, cb, body, t, &arena, first), "recorded");
            assert!(record(dev, cb, body, t, &arena, first), "recorded again");
            let done = [vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::COPY)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)];
            dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().memory_barriers(&done));
            dev.cmd_copy_buffer(
                cb,
                arena.handle,
                out.handle,
                &[vk::BufferCopy {
                    src_offset: 0,
                    dst_offset: 0,
                    size: total,
                }],
            );
            let host = [vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::COPY)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::HOST)
                .dst_access_mask(vk::AccessFlags2::HOST_READ)];
            dev.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().memory_barriers(&host));
            dev.end_command_buffer(cb).expect("end");
            let fence = dev
                .create_fence(&vk::FenceCreateInfo::default(), None)
                .expect("fence");
            let cbs = [cb];
            {
                let queue = shared.queue.lock().unwrap_or_else(|p| p.into_inner());
                dev.queue_submit(
                    *queue,
                    &[vk::SubmitInfo::default().command_buffers(&cbs)],
                    fence,
                )
                .expect("submit");
            }
            dev.wait_for_fences(&[fence], true, 10_000_000_000)
                .expect("the body completed");
            dev.destroy_fence(fence, None);
            dev.destroy_command_pool(pool, None);
        }
        let mut bytes = vec![0u8; total as usize];
        out.read_into(0, &mut bytes).expect("read");
        let all: Vec<lince_world::gpu::Vertex> =
            bytemuck::cast_slice::<u8, lince_world::gpu::Vertex>(&bytes).to_vec();
        assert!(
            all[..first as usize]
                .iter()
                .chain(&all[first as usize + body.vertices as usize..])
                .all(|v| *v == lince_world::gpu::Vertex::default()),
            "nothing written outside the mesh's range"
        );
        all[first as usize..first as usize + body.vertices as usize].to_vec()
    }

    /// The Square's body at three times, and a sphere of the built-in shape at one: each vertex
    /// the GPU writes is the CPU's (`Prepared::at`, then `mesh_data`) within the GPU's own
    /// rounding — position, normal, texture coordinates and colour. Lavapipe with validation and
    /// GPU-assisted validation first, then the GPU under the hang watcher (`--ignored a_body`).
    #[test]
    #[ignore = "needs a Vulkan device"]
    fn a_bodys_vertices_are_the_cpus_at_each_time() {
        let gpu = Gpu::new(crate::gpu::DeviceConfig::default()).expect("a device");
        let square = Recipe {
            shape: Shape::Sphere,
            generate: Some((GENERATE, 32 * 20 * 6)),
            deform: Some((DEFORM, 0.24)),
            shade: Some(SHADE),
            prelude: PRELUDE,
        };
        let sphere = Recipe {
            generate: None,
            ..square
        };
        let inputs = Inputs {
            size: [400.0, 340.0],
            quantity: Some(2.0),
            motion: true,
            ..Inputs::default()
        };
        for (r, times) in [(square, &[0.0f32, 0.7, 3.1][..]), (sphere, &[1.3][..])] {
            let p = program(&recipe(&r, &inputs, Target::Body)).expect("a body program");
            let body = BodyGpu::new(&gpu, &p).expect("the body's pipeline");
            let prepared = Prepared::new(&r, &inputs).expect("prepares");
            for &t in times {
                let gpu_vertices = run(&gpu, &body, t);
                let cpu = mesh_data(
                    &prepared
                        .at(&Inputs { time: t, ..inputs })
                        .expect("at a time"),
                )
                .expect("arena data")
                .vertices;
                assert_eq!(gpu_vertices.len(), cpu.len());
                let mut worst = [0.0f32; 4];
                for (g, c) in gpu_vertices.iter().zip(&cpu) {
                    let dp = (0..3)
                        .map(|k| (g.pos[k] - c.pos[k]).abs())
                        .fold(0.0, f32::max);
                    let dn = (oct_decode(g.normal) - oct_decode(c.normal)).length();
                    let duv = (0..2)
                        .map(|k| (g.uv[k] - c.uv[k]).abs())
                        .fold(0.0, f32::max);
                    let (gc, cc) = (unpack_rgba8(g.colour), unpack_rgba8(c.colour));
                    let dc = (0..4).map(|k| (gc[k] - cc[k]).abs()).fold(0.0, f32::max);
                    worst = [
                        worst[0].max(dp),
                        worst[1].max(dn),
                        worst[2].max(duv),
                        worst[3].max(dc),
                    ];
                }
                assert!(
                    worst[0] < 2e-3
                        && worst[1] < 1e-2
                        && worst[2] < 1e-5
                        && worst[3] <= 3.0 / 255.0,
                    "time {t}: the worst differences (position, normal, uv, colour) {worst:?}"
                );
            }
        }
    }
}
