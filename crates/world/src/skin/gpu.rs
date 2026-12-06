//! The bind as the GPU reads it, and its budget (D11.1, D11.10): per vertex a rest position
//! (`vec4<f32>`, morphs applied), a packed influence (four joint bytes, four unorm16 weights that
//! sum to exactly one) and a posed position (`vec4<f32>`); per joint a palette matrix. The
//! compute shader [`SKIN_WGSL`] is what a Stage pass runs; [`skin_packed`] is the same arithmetic
//! on the CPU, the reference its results are checked against. The Stage pass itself is not wired
//! yet: deformation runs on the CPU ([`super::Bind::deform`]).

use std::mem::size_of;

use bytemuck::{Pod, Zeroable};

use super::bind::{Bind, Influences, Surface};
use super::rig::Xform;
use crate::math::{Mat4, Vec3, mat4_mul_vec4};

/// The skinning compute shader: entry point `skin`, workgroups of [`WORKGROUP`].
pub const SKIN_WGSL: &str = include_str!("../../shaders/skin.wgsl");
pub const WORKGROUP: u32 = 64;
/// The largest unorm16 value.
const FULL: u32 = 65_535;

/// One vertex's influences as the shader reads them.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct SkinVertex {
    /// Joint indices, one byte each, slot 0 lowest.
    pub joints: u32,
    /// Weights of slots 0 and 1 as unorm16, slot 0 low.
    pub w01: u32,
    /// Weights of slots 2 and 3.
    pub w23: u32,
}

/// The packed influences of one vertex: weights quantised so the four sum to exactly 65,535
/// (largest remainders), empty slots on joint zero. `None` for a joint past 255 or no weight.
pub fn pack(inf: &Influences) -> Option<SkinVertex> {
    let total: f32 = inf.iter().map(|x| x.weight.max(0.0)).sum();
    if !total.is_finite() || total <= 0.0 {
        return None;
    }
    let mut q = [0u32; 4];
    let mut rest = [0.0f32; 4];
    let mut joints = 0u32;
    for (k, x) in inf.iter().enumerate() {
        let w = x.weight.max(0.0);
        if w > 0.0 {
            if x.joint > 255 {
                return None;
            }
            joints |= u32::from(x.joint) << (8 * k);
        }
        let exact = w / total * FULL as f32;
        let floor = exact.floor().clamp(0.0, FULL as f32);
        q[k] = floor as u32;
        rest[k] = exact - floor;
    }
    let given: u32 = q.iter().sum();
    let mut left = FULL.saturating_sub(given);
    let mut order = [0usize, 1, 2, 3];
    order.sort_by(|&a, &b| rest[b].total_cmp(&rest[a]));
    let live: Vec<usize> = order
        .iter()
        .copied()
        .filter(|&k| inf[k].weight > 0.0)
        .collect();
    let mut at = 0;
    while left > 0 && !live.is_empty() {
        q[live[at % live.len()]] += 1;
        left -= 1;
        at += 1;
    }
    Some(SkinVertex {
        joints,
        w01: q[0] | (q[1] << 16),
        w23: q[2] | (q[3] << 16),
    })
}

/// The four weights of a packed vertex, as `unpack2x16unorm` gives them.
pub fn weights(v: &SkinVertex) -> [f32; 4] {
    let u = |x: u32| x as f32 / FULL as f32;
    [
        u(v.w01 & 0xffff),
        u(v.w01 >> 16),
        u(v.w23 & 0xffff),
        u(v.w23 >> 16),
    ]
}

/// The streams one bound surface uploads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Packed {
    pub rest: Vec<[f32; 4]>,
    pub skin: Vec<SkinVertex>,
}

/// `rest` (the surface with its morphs applied) and the bind's influences packed; `None` if a
/// vertex cannot be packed.
pub fn packed(bind: &Bind, rest: &[Vec3]) -> Option<Packed> {
    if rest.len() != bind.influences.len() {
        return None;
    }
    Some(Packed {
        rest: rest.iter().map(|p| [p.x, p.y, p.z, 1.0]).collect(),
        skin: bind.influences.iter().map(pack).collect::<Option<_>>()?,
    })
}

/// The palette: per joint its posed frame after its inverse bind frame.
pub fn palette(joints: &[Xform], inverse_bind: &[Xform]) -> Vec<Mat4> {
    joints
        .iter()
        .zip(inverse_bind)
        .map(|(j, ib)| j.compose(ib).to_mat4())
        .collect()
}

/// What the shader computes, on the CPU.
pub fn skin_packed(p: &Packed, palette: &[Mat4]) -> Vec<Vec3> {
    p.rest
        .iter()
        .zip(&p.skin)
        .map(|(r, v)| {
            let w = weights(v);
            let at = [r[0], r[1], r[2], 1.0];
            let mut out = Vec3::ZERO;
            for (k, wk) in w.iter().enumerate() {
                let j = ((v.joints >> (8 * k)) & 0xff) as usize;
                if let Some(m) = palette.get(j) {
                    let q = mat4_mul_vec4(m, at);
                    out += Vec3::new(q[0], q[1], q[2]) * *wk;
                }
            }
            out
        })
        .collect()
}

/// What a bound surface costs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    pub vertices: usize,
    pub joints: usize,
    pub morph_offsets: usize,
    pub attachments: usize,
}

impl Budget {
    /// GPU bytes per vertex: the rest position.
    pub const REST: usize = size_of::<[f32; 4]>();
    /// The packed influences.
    pub const SKIN: usize = size_of::<SkinVertex>();
    /// The posed position the shader writes.
    pub const POSED: usize = size_of::<[f32; 4]>();
    /// One sparse morph offset in the source: its vertex and three floats.
    pub const OFFSET: usize = size_of::<u32>() + size_of::<[f32; 3]>();
    /// One palette matrix.
    pub const MATRIX: usize = size_of::<Mat4>();

    pub fn of(bind: &Bind, surface: &Surface) -> Budget {
        Budget {
            vertices: surface.positions.len(),
            joints: bind.inverse_bind.len(),
            morph_offsets: bind.morphs.iter().map(|m| m.deltas.len()).sum(),
            attachments: bind.attachments.len(),
        }
    }

    /// GPU bytes per skinned vertex: rest, influences and posed position.
    pub const fn gpu_per_vertex(&self) -> usize {
        Self::REST + Self::SKIN + Self::POSED
    }

    /// Every byte the bound surface holds (streams, morph offsets, palette) per vertex.
    pub fn all_per_vertex(&self) -> f64 {
        if self.vertices == 0 {
            return 0.0;
        }
        let total = self.gpu_per_vertex() * self.vertices
            + Self::OFFSET * self.morph_offsets
            + Self::MATRIX * self.joints;
        total as f64 / self.vertices as f64
    }
}
