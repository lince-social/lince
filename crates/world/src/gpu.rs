use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ObjectGpu {
    pub model: [f32; 12],
    pub cell: [i32; 3],
    pub material_flags: u32,
    pub lights: u32,
    pub tint: u32,
}

pub mod object_flags {
    pub const HIDDEN: u32 = 1 << 16;
    pub const NO_CAST: u32 = 1 << 17;
    pub const NO_RECEIVE: u32 = 1 << 18;
    pub const SPLATS: u32 = 1 << 19;
    pub const TERRAIN: u32 = 1 << 20;
    pub const TRANSLUCENT: u32 = 1 << 21;
    pub const PACKED_TILE: u32 = 1 << 22;
    pub const ATOMS: u32 = 1 << 23;
    pub const SURFACE_MAP: u32 = 1 << 24;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct MaterialGpu {
    pub base: [f32; 4],
    pub emissive: [f32; 3],
    pub roughness: f32,
    pub repeat: [f32; 2],
    pub metallic: f32,
    pub flags: u32,
    pub tex: u32,
    pub pattern_colour: u32,
    pub pattern_a: f32,
    pub pattern_b: f32,
}

pub mod material_flags {
    pub const LIT: u32 = 1;
    pub const CAST: u32 = 2;
    pub const RECEIVE: u32 = 4;
    pub const TEXTURED: u32 = 8;
    pub const CUTOUT: u32 = 16;
    pub const PATTERN_SHIFT: u32 = 8;
    pub const PATTERN_MASK: u32 = 0xF << PATTERN_SHIFT;
    pub const PATTERN_NONE: u32 = 0;
    pub const PATTERN_GRAIN: u32 = 1;
    pub const PATTERN_TILES: u32 = 2;
    pub const PATTERN_BRUSHED: u32 = 3;
    pub const PATTERN_GROUND: u32 = 4;
}

pub const NO_TEXTURE: u32 = u32::MAX;
pub const MAX_WORLD_TEXTURES: u32 = 64;
pub const MAX_LIGHTS: usize = 8;
pub const MAX_SHADOWS: usize = 2;
pub const LIGHTS_PER_OBJECT: usize = 4;
pub const NO_LIGHT: u8 = 0xFF;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct LightGpu {
    pub pos: [f32; 3],
    pub kind: u32,
    pub colour: [f32; 3],
    pub range: f32,
    pub dir: [f32; 3],
    pub cos_outer: f32,
    pub shadow: i32,
    pub cos_inner: f32,
    pub _pad: [u32; 2],
}

pub mod light_kind {
    pub const OFF: u32 = 0;
    pub const DIRECTIONAL: u32 = 1;
    pub const POINT: u32 = 2;
    pub const SPOT: u32 = 3;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ShadowGpu {
    pub rel_to_clip: [[f32; 4]; 4],
    pub texel: f32,
    pub bias: f32,
    pub normal_offset: f32,
    pub layer: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct WorldViewGpu {
    pub cell: [i32; 3],
    pub flags: u32,
    pub off: [f32; 3],
    pub time: f32,
    pub rel_to_clip: [[f32; 4]; 4],
    pub viewport: [f32; 4],
    pub ambient: [f32; 4],
    pub ground: [f32; 4],
    pub params: [u32; 4],
    pub holes: [f32; 4],
    pub lights: [LightGpu; MAX_LIGHTS],
    pub shadows: [ShadowGpu; MAX_SHADOWS],
    pub door: [f32; 4],
}

pub mod world_view_flags {
    pub const NO_SHADOWS: u32 = 1;
    pub const NO_GROUND: u32 = 2;
}

pub const HOLE_WINDOW: i32 = 64;
pub const HOLE_WORDS: usize = (HOLE_WINDOW * HOLE_WINDOW / 32) as usize;
pub const HOLE_SLOTS: usize = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ShadowViewGpu {
    pub cell: [i32; 3],
    pub flags: u32,
    pub off: [f32; 3],
    pub _pad: f32,
    pub rel_to_clip: [[f32; 4]; 4],
}

pub use lince_wire::scale::Vertex;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct DrawIndexed {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
}

pub const INSTANCED: u32 = 1 << 28;
pub const INSTANCE_LIST_CAPACITY: u32 = 131_072;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct SplatGpu {
    pub w: [u32; 4],
}

pub const SPLAT_BLOCK: usize = 256;
pub const BLOCK_HEADER_RECORDS: usize = 3;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct SplatChunkGpu {
    pub base: u32,
    pub blocks: u32,
    pub count: u32,
    pub object: u32,
    pub sh_base: u32,
    pub sh_degree: u32,
    pub _pad: [u32; 2],
}

pub const NO_SH: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct SplatViewGpu {
    pub cell: [i32; 3],
    pub flags: u32,
    pub off: [f32; 3],
    pub near: f32,
    pub rel_to_clip: [[f32; 4]; 4],
    pub right: [f32; 4],
    pub down: [f32; 4],
    pub forward: [f32; 4],
    pub focal: [f32; 2],
    pub target_px: [f32; 2],
    pub depth_scale: [f32; 2],
    pub alpha_min: f32,
    pub max_radius: f32,
}

pub mod splat_view_flags {
    pub const FLAT: u32 = 1;
    pub const SH: u32 = 2;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_the_designs() {
        assert_eq!(size_of::<ObjectGpu>(), 72, "C9.1");
        assert_eq!(size_of::<MaterialGpu>(), 64);
        assert_eq!(size_of::<LightGpu>(), 64);
        assert_eq!(size_of::<ShadowGpu>(), 80);
        assert_eq!(size_of::<WorldViewGpu>(), 864);
        assert_eq!(size_of::<ShadowViewGpu>(), 96);
        assert_eq!(size_of::<Vertex>(), 28);
        assert_eq!(size_of::<DrawIndexed>(), 20, "VkDrawIndexedIndirectCommand");
        assert_eq!(size_of::<SplatGpu>(), 16, "02e §11.1");
        assert_eq!(size_of::<SplatChunkGpu>(), 32);
        assert_eq!(size_of::<SplatViewGpu>(), 176);
        assert_eq!(HOLE_WORDS, 128);
    }
}
