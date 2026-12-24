use std::mem::size_of;

use bytemuck::{Pod, Zeroable};

use super::bind::{Bind, Influences, Surface};
use super::rig::Xform;
use crate::math::{Mat4, Vec3, mat4_mul_vec4};

pub const SKIN_WGSL: &str = include_str!("../../shaders/skin.wgsl");
pub const WORKGROUP: u32 = 64;
const FULL: u32 = 65_535;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct SkinVertex {
    pub joints: u32,
    pub w01: u32,
    pub w23: u32,
}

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

pub fn weights(v: &SkinVertex) -> [f32; 4] {
    let u = |x: u32| x as f32 / FULL as f32;
    [
        u(v.w01 & 0xffff),
        u(v.w01 >> 16),
        u(v.w23 & 0xffff),
        u(v.w23 >> 16),
    ]
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Packed {
    pub rest: Vec<[f32; 4]>,
    pub skin: Vec<SkinVertex>,
}

pub fn packed(bind: &Bind, rest: &[Vec3]) -> Option<Packed> {
    if rest.len() != bind.influences.len() {
        return None;
    }
    Some(Packed {
        rest: rest.iter().map(|p| [p.x, p.y, p.z, 1.0]).collect(),
        skin: bind.influences.iter().map(pack).collect::<Option<_>>()?,
    })
}

pub fn palette(joints: &[Xform], inverse_bind: &[Xform]) -> Vec<Mat4> {
    joints
        .iter()
        .zip(inverse_bind)
        .map(|(j, ib)| j.compose(ib).to_mat4())
        .collect()
}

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    pub vertices: usize,
    pub joints: usize,
    pub morph_offsets: usize,
    pub attachments: usize,
}

impl Budget {
    pub const REST: usize = size_of::<[f32; 4]>();
    pub const SKIN: usize = size_of::<SkinVertex>();
    pub const POSED: usize = size_of::<[f32; 4]>();
    pub const OFFSET: usize = size_of::<u32>() + size_of::<[f32; 3]>();
    pub const MATRIX: usize = size_of::<Mat4>();

    pub fn of(bind: &Bind, surface: &Surface) -> Budget {
        Budget {
            vertices: surface.positions.len(),
            joints: bind.inverse_bind.len(),
            morph_offsets: bind.morphs.iter().map(|m| m.deltas.len()).sum(),
            attachments: bind.attachments.len(),
        }
    }

    pub const fn gpu_per_vertex(&self) -> usize {
        Self::REST + Self::SKIN + Self::POSED
    }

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
