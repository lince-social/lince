use bytemuck::{Pod, Zeroable};

pub use lince_wire::gpu::{
    BLOCK_PRIMS, BLOCK_SHIFT, FontInstGpu, GlyphInfo, Kind, MAX_BLOCKS, MAX_FONT_INST, NONE, Prim,
    Style, StyleId, premul_rgba8, prim_flags,
};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct RootGpu {
    pub cell: [i32; 3],
    pub flags: u32,
    pub off: [f32; 3],
    pub opacity: f32,
    pub m0: [f32; 4],
    pub m1: [f32; 4],
    pub m2: [f32; 4],
}

pub mod root_flags {
    pub const SPACE_VIEW_FRACTION: u32 = 1;
    pub const HIDDEN: u32 = 2;
    pub const CAPTURE_OK: u32 = 4;
    pub const SCALED: u32 = 8;
    pub const ROTATED: u32 = 16;
    pub const PROJECTIVE: u32 = 32;
    pub const GLIDE: u32 = 64;
    pub const SCALING: u32 = 128;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct InnerGpu {
    pub xf: [f32; 6],
    pub opacity: f32,
    pub flags: u32,
    pub root: u32,
    pub _pad: u32,
}

impl InnerGpu {
    pub const IDENTITY_XF: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    pub fn identity(root: u32) -> Self {
        InnerGpu {
            xf: Self::IDENTITY_XF,
            opacity: 1.0,
            flags: 0,
            root,
            _pad: 0,
        }
    }
}

impl Default for InnerGpu {
    fn default() -> Self {
        InnerGpu::identity(0)
    }
}

pub use lince_wire::gpu::inner_flags;

pub mod stage_prim_flags {
    use lince_wire::gpu::prim_flags;

    pub const SCREEN_SIZED: u32 = 32;

    const _: () = assert!(
        SCREEN_SIZED
            & (prim_flags::ROOT_DIRECT
                | prim_flags::OPAQUE
                | prim_flags::OVER_EFFECT
                | prim_flags::ARROW_A
                | prim_flags::ARROW_B
                | prim_flags::ALPHA_MASK)
            == 0
            && SCREEN_SIZED < 128,
        "a bit of the seven no shared prim flag uses"
    );
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct ClipGpu {
    pub rect: [f32; 4],
    pub radii: [f32; 4],
    pub node: u32,
    pub parent: u32,
    pub kind: u32,
    pub mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct SurfaceGpu {
    pub tex: u32,
    pub alpha: f32,
    pub size: u32,
    pub levels: u32,
    pub uv_xf: [f32; 6],
    pub _pad: [u32; 2],
}

impl SurfaceGpu {
    pub const UV_IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    pub fn new(tex: u32, flags: u32, size: [u32; 2], levels: u32, uv_xf: [f32; 6]) -> SurfaceGpu {
        SurfaceGpu {
            tex: (tex & 0xFFFF) | (flags << 16),
            alpha: 1.0,
            size: (size[0] & 0xFFFF) | (size[1] << 16),
            levels: levels.max(1),
            uv_xf,
            _pad: [0; 2],
        }
    }

    pub fn texture(&self) -> u32 {
        self.tex & 0xFFFF
    }
}

pub mod surface_flags {
    pub const SRGB: u32 = 1;
    pub const OPAQUE: u32 = 2;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ViewGpu {
    pub cell: [i32; 3],
    pub flags: u32,
    pub off: [f32; 3],
    pub time: f32,
    pub rel_to_clip: [[f32; 4]; 4],
    pub viewport: [f32; 4],
    pub px_per_unit: f32,
    pub px_per_logical: f32,
    pub exact_ctx: u32,
    pub depth_tex: u32,
    pub root_base: u32,
    pub label_ctx: u32,
    pub text_mode: u32,
    pub _reserved: [u32; 25],
    pub openings: [[[f32; 4]; 3]; 3],
}

impl Default for ViewGpu {
    fn default() -> Self {
        Zeroable::zeroed()
    }
}

impl ViewGpu {
    pub fn set_world_scale(&mut self, s: f32) {
        self._reserved[0] = s.to_bits();
    }
}

pub mod view_flags {
    pub const AXIS_ALIGNED: u32 = 1;
    pub const SPATIAL: u32 = 2;
    pub const CAPTURE: u32 = 4;
    pub const SCALING: u32 = 8;
    pub const MOVING: u32 = 16;
    pub const NO_SHADOW: u32 = 32;
    pub const PREVIEW_LINES: u32 = 64;
    pub const PREVIEW_TEXT: u32 = 128;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct RasterEntry {
    pub page_xy: u32,
    pub wh: [u16; 2],
    pub bearing: [i16; 2],
    pub valid: u16,
    pub _pad: u16,
}

impl RasterEntry {
    #[inline]
    pub fn pack_page_xy(page: u32, x: u32, y: u32) -> u32 {
        debug_assert!(page < 64 && x < 8192 && y < 8192);
        (page << 26) | (x << 13) | y
    }
}

pub const EXACT_BINS: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable, Default)]
pub struct DrawCmd {
    pub vertex_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_instance: u32,
}

pub const EDGE_STRIP_VERTICES: u32 = 10;
pub const EDGE_STRIP_FIRST: u32 = 16;
pub const CLASS_FIRST_RECTS: u32 = 32;
pub const RING_STRIP_VERTICES: u32 = 10;
pub const RING_STRIP_FIRST: u32 = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmdClass {
    All,
    Edges,
    Rects,
    Rings,
}

impl DrawCmd {
    #[inline]
    pub fn class(&self) -> CmdClass {
        match self.first_vertex {
            EDGE_STRIP_FIRST => CmdClass::Edges,
            CLASS_FIRST_RECTS => CmdClass::Rects,
            RING_STRIP_FIRST => CmdClass::Rings,
            _ => CmdClass::All,
        }
    }

    #[inline]
    pub fn quads(block: u16, first: u32, count: u32) -> Self {
        DrawCmd {
            vertex_count: 4,
            instance_count: count,
            first_vertex: 0,
            first_instance: ((block as u32) << BLOCK_SHIFT) | first,
        }
    }

    #[inline]
    pub fn rects(block: u16, first: u32, count: u32) -> Self {
        DrawCmd {
            vertex_count: 4,
            instance_count: count,
            first_vertex: CLASS_FIRST_RECTS,
            first_instance: ((block as u32) << BLOCK_SHIFT) | first,
        }
    }

    #[inline]
    pub fn edges(block: u16, first: u32, count: u32) -> Self {
        DrawCmd {
            vertex_count: EDGE_STRIP_VERTICES,
            instance_count: count,
            first_vertex: EDGE_STRIP_FIRST,
            first_instance: ((block as u32) << BLOCK_SHIFT) | first,
        }
    }

    #[inline]
    pub fn rings(block: u16, first: u32, count: u32) -> Self {
        DrawCmd {
            vertex_count: RING_STRIP_VERTICES,
            instance_count: count,
            first_vertex: RING_STRIP_FIRST,
            first_instance: ((block as u32) << BLOCK_SHIFT) | first,
        }
    }
}

const _: () = {
    assert!(size_of::<Prim>() == 32);
    assert!(size_of::<Style>() == 64);
    assert!(size_of::<RootGpu>() == 80);
    assert!(size_of::<InnerGpu>() == 40);
    assert!(size_of::<ClipGpu>() == 48);
    assert!(size_of::<SurfaceGpu>() == 48);
    assert!(size_of::<ViewGpu>() == 384);
    assert!(size_of::<FontInstGpu>() == 16);
    assert!(size_of::<GlyphInfo>() == 20);
    assert!(size_of::<RasterEntry>() == 16);
    assert!(size_of::<DrawCmd>() == 16);
    assert!(BLOCK_PRIMS == 1 << BLOCK_SHIFT);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draw_cmd_addresses_blocks() {
        let c = DrawCmd::quads(3, 17, 5);
        assert_eq!(c.first_instance >> BLOCK_SHIFT, 3);
        assert_eq!(c.first_instance & (BLOCK_PRIMS - 1), 17);
        assert_eq!(
            (c.vertex_count, c.instance_count, c.first_vertex),
            (4, 5, 0)
        );
    }
}
