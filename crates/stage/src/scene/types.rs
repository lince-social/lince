//! GPU data layouts (design: `04c` C2.1, `02d` §8.1, `02c` §7.1).
//!
//! Every struct here is `#[repr(C)]`, plain data, and mirrored field for field by a struct in
//! `shaders/prim.wgsl`. The sizes are asserted at compile time; `gpu::shaders` asserts at start-up
//! that naga computed the same sizes for the WGSL side.

use bytemuck::{Pod, Zeroable};

// The records other threads write, and the numbers they name, are part of the contract with
// Content: they live in `lince-wire` and are re-exported here.
pub use lince_wire::gpu::{BLOCK_PRIMS, BLOCK_SHIFT, FontInstGpu, GlyphInfo, Kind, MAX_BLOCKS, MAX_FONT_INST, NONE, Prim, Style, StyleId, premul_rgba8, prim_flags};

// ── two transform levels ──────────────────────────────────────────────────────────────────────

/// Root transform: one per placement and per Stage-owned element. 80 bytes. Written only by the
/// Stage, through the `roots` table.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct RootGpu {
    /// World cell of the origin, `CELL` = 64 units.
    pub cell: [i32; 3],
    pub flags: u32,
    /// Offset inside the cell, `[0, 64)`.
    pub off: [f32; 3],
    pub opacity: f32,
    /// xyz: first column of item-local → world. w: `ClipGpu` slot of the placement-level clip
    /// (u32 bits, 0 = none).
    pub m0: [f32; 4],
    /// xyz: second column. w: uniform scale.
    pub m1: [f32; 4],
    /// xyz: third column. w: spare.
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

/// Inner transform: scroll content, list row, animated child, label. 40 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct InnerGpu {
    /// 2×3 affine, node-local → item-local, column major: `[c0.x, c0.y, c1.x, c1.y, t.x, t.y]`.
    /// Already composed with enclosing inner nodes.
    pub xf: [f32; 6],
    pub opacity: f32,
    pub flags: u32,
    /// Owning `RootGpu` slot.
    pub root: u32,
    pub _pad: u32,
}

impl InnerGpu {
    pub const IDENTITY_XF: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    pub fn identity(root: u32) -> Self {
        InnerGpu { xf: Self::IDENTITY_XF, opacity: 1.0, flags: 0, root, _pad: 0 }
    }
}

impl Default for InnerGpu {
    fn default() -> Self {
        InnerGpu::identity(0)
    }
}

/// Inner flags. `HIDDEN`, `SCALED`, `ROTATED` and `SCALING` share their bit with the root flag of
/// the same name, so the vertex stage can test `(root.flags | inner.flags)`.
pub use lince_wire::gpu::inner_flags;

/// Prim flags only the Stage encodes, beside `lince_wire::gpu::prim_flags` (the shader's `PF_*`).
pub mod stage_prim_flags {
    use lince_wire::gpu::prim_flags;

    /// With `ROOT_DIRECT`: a glyph drawn at a constant device size, anchored at its root's origin
    /// in logical px, as under an inner node flagged `SCREEN_SIZED` (the Stage's summaries of
    /// dormant cards, render's DR-63: a Stage prim has no inner node). Without `ROOT_DIRECT` it
    /// means nothing, so a Content prim never takes this path whatever its bits.
    pub const SCREEN_SIZED: u32 = 32;

    const _: () = assert!(
        SCREEN_SIZED & (prim_flags::ROOT_DIRECT | prim_flags::OPAQUE | prim_flags::OVER_EFFECT | prim_flags::ARROW_A | prim_flags::ARROW_B) == 0 && SCREEN_SIZED < 128,
        "a bit of the seven no shared prim flag uses"
    );
}

/// Clip record. 48 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct ClipGpu {
    /// x, y, w, h in the space of `node`.
    pub rect: [f32; 4],
    pub radii: [f32; 4],
    /// Inner node (item-level clip) or root node (placement-level clip).
    pub node: u32,
    pub parent: u32,
    /// 0 = Rect, 1 = RRect, 2 = Mask.
    pub kind: u32,
    pub mask: u32,
}

/// What an `Image` or `Surface` prim samples now: one record per surface slot (`02d` §8.1,
/// D-54). 48 bytes. Latching a program buffer or landing a picture is one write of this record.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct SurfaceGpu {
    /// Texture index in the array (0: nothing, the prim draws nothing), in the low 16 bits;
    /// [`surface_flags`] above.
    pub tex: u32,
    pub alpha: f32,
    /// Texture size in texels: `width | height << 16`. With the uv transform it gives the level
    /// of detail the vertex stage computes.
    pub size: u32,
    /// Mip levels of the texture (1 for program buffers).
    pub levels: u32,
    /// Prim rectangle → texture coordinates: `uv = uv_xf[0..2] · s + uv_xf[2..4] · t + uv_xf[4..6]`
    /// for `(s, t)` in the unit square over the rectangle.
    pub uv_xf: [f32; 6],
    pub _pad: [u32; 2],
}

impl SurfaceGpu {
    /// The identity mapping: the rectangle shows the whole texture.
    pub const UV_IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    /// A record naming texture `tex` of `size` with `levels` mip levels.
    pub fn new(tex: u32, flags: u32, size: [u32; 2], levels: u32, uv_xf: [f32; 6]) -> SurfaceGpu {
        SurfaceGpu { tex: (tex & 0xFFFF) | (flags << 16), alpha: 1.0, size: (size[0] & 0xFFFF) | (size[1] << 16), levels: levels.max(1), uv_xf, _pad: [0; 2] }
    }

    /// The texture index, without the flags.
    pub fn texture(&self) -> u32 {
        self.tex & 0xFFFF
    }
}

/// Flags of a surface record (`SurfaceGpu::tex >> 16`).
pub mod surface_flags {
    /// The texture is sampled through an sRGB view (decoded to linear light, filtered there): the
    /// fragment stage encodes the sample again, because the scene blends in encoded space.
    pub const SRGB: u32 = 1;
    /// The texture's alpha is ignored: a program surface in a format with alpha whose opaque
    /// region covers it (render's DR-84). It shows as a display plane shows it with the plane's
    /// blend mode None (host-drm's H-25), whatever its alpha channel holds.
    pub const OPAQUE: u32 = 2;
}

// ── view uniform ──────────────────────────────────────────────────────────────────────────────

/// One per view per frame, written into the frame's staging slice. 256 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ViewGpu {
    pub cell: [i32; 3],
    pub flags: u32,
    pub off: [f32; 3],
    pub time: f32,
    /// (world − view origin) → clip space, column major. Vulkan clip space: y down.
    pub rel_to_clip: [[f32; 4]; 4],
    /// Device rectangle of the view on its target: x, y, w, h.
    pub viewport: [f32; 4],
    pub px_per_unit: f32,
    pub px_per_logical: f32,
    /// Exact raster context of the view's content scale (C6.2).
    pub exact_ctx: u32,
    pub depth_tex: u32,
    /// Which arrangement's roots this view reads (C2.4); 0 today.
    pub root_base: u32,
    /// Exact raster context for scale = `px_per_logical` (labels, HUD, panels). DECISIONS.md D-09.
    pub label_ctx: u32,
    /// Text path forcing for measurements: 0 the design's choice, 1 exact, 2 ladder, 3 curve,
    /// 4 none (`stage::TextMode`).
    pub text_mode: u32,
    /// Word 0: spatial views' world scale (`ViewGpu::set_world_scale`); the rest reserved.
    pub _reserved: [u32; 29],
}

impl Default for ViewGpu {
    fn default() -> Self {
        Zeroable::zeroed()
    }
}

impl ViewGpu {
    /// Spatial views: device px of the view → texels of its world layer (the layer's scale `s`);
    /// `world_scale` at offset 140 in the shader.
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
    /// Flat governor tier ≥ 3: shadow prims are culled. DECISIONS.md D-18.
    pub const NO_SHADOW: u32 = 32;
    /// A store miniature: every border drawn at least 0.6 device px (`prim.wgsl`'s
    /// `PREVIEW_LINES`, behind its gate).
    pub const PREVIEW_LINES: u32 = 64;
    /// A store miniature: text drawn down to 1 device px per em (`prim.wgsl`'s `PREVIEW_TEXT`,
    /// behind its gate).
    pub const PREVIEW_TEXT: u32 = 128;
}

// ── glyph tables ──────────────────────────────────────────────────────────────────────────────

/// One rasterised glyph image in an atlas page. 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct RasterEntry {
    /// `page:6 | x:13 | y:13` from the most significant bit: `(page << 26) | (x << 13) | y`.
    pub page_xy: u32,
    pub wh: [u16; 2],
    /// Left bearing (px from the pen position to the left edge) and top bearing (px from the
    /// baseline up to the top edge).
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

/// Sub-pixel bins per glyph in an exact raster set (C6.1).
pub const EXACT_BINS: u32 = 4;

// ── arena addressing ──────────────────────────────────────────────────────────────────────────

/// A draw command: exactly `VkDrawIndirectCommand`. 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable, Default)]
pub struct DrawCmd {
    pub vertex_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_instance: u32,
}

/// Vertices of one Edge prim of the Stage's edge stream: its shaft and its arrow head as two
/// rectangles in one strip (DR-28; the shader's `EDGE_STRIP_FIRST`).
pub const EDGE_STRIP_VERTICES: u32 = 10;
/// The first vertex index of the edge strip, which tells the shader which form it draws.
pub const EDGE_STRIP_FIRST: u32 = 16;
/// The first vertex index of a command of the proxy stream's boxes (DR-30): it selects the
/// pipeline specialised to them; the general one draws it the same.
pub const CLASS_FIRST_RECTS: u32 = 32;
/// Vertices of one `Rect` drawn in the ring form (the marks stream, DR-56): its border alone, as a
/// strip around the box, outer and inner corners in turn, closed (the shader's `RING_STRIP_FIRST`).
pub const RING_STRIP_VERTICES: u32 = 10;
/// The first vertex index of a ring-form command, which tells the shader which form it draws.
pub const RING_STRIP_FIRST: u32 = 48;

/// Which pipeline draws a command (DR-30): its class, told by its first vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmdClass {
    /// Any prims: the ubershader.
    All,
    /// The edge stream's arrows.
    Edges,
    /// The proxy stream's boxes.
    Rects,
    /// The marks stream's outlines: `Rect`s in the ring form, drawn by the boxes' pipeline.
    Rings,
}

impl DrawCmd {
    /// The class of the command, from its first vertex.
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
        DrawCmd { vertex_count: 4, instance_count: count, first_vertex: 0, first_instance: ((block as u32) << BLOCK_SHIFT) | first }
    }

    /// A run of the proxy stream: Stage-encoded boxes, drawn by the pipeline specialised to them
    /// (DR-30).
    #[inline]
    pub fn rects(block: u16, first: u32, count: u32) -> Self {
        DrawCmd { vertex_count: 4, instance_count: count, first_vertex: CLASS_FIRST_RECTS, first_instance: ((block as u32) << BLOCK_SHIFT) | first }
    }

    /// The Stage's edge stream: each Edge prim as its shaft and its head (DR-28).
    #[inline]
    pub fn edges(block: u16, first: u32, count: u32) -> Self {
        DrawCmd { vertex_count: EDGE_STRIP_VERTICES, instance_count: count, first_vertex: EDGE_STRIP_FIRST, first_instance: ((block as u32) << BLOCK_SHIFT) | first }
    }

    /// The marks stream: each `Rect` as its border alone, in logical px of the output (DR-56).
    #[inline]
    pub fn rings(block: u16, first: u32, count: u32) -> Self {
        DrawCmd { vertex_count: RING_STRIP_VERTICES, instance_count: count, first_vertex: RING_STRIP_FIRST, first_instance: ((block as u32) << BLOCK_SHIFT) | first }
    }
}

const _: () = {
    assert!(size_of::<Prim>() == 32);
    assert!(size_of::<Style>() == 64);
    assert!(size_of::<RootGpu>() == 80);
    assert!(size_of::<InnerGpu>() == 40);
    assert!(size_of::<ClipGpu>() == 48);
    assert!(size_of::<SurfaceGpu>() == 48);
    assert!(size_of::<ViewGpu>() == 256);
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
        assert_eq!((c.vertex_count, c.instance_count, c.first_vertex), (4, 5, 0));
    }
}
