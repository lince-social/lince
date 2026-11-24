//! GPU data layouts (design: `04c` C2.1, `02d` §8.1, `02c` §7.1).
//!
//! Every struct here is `#[repr(C)]`, plain data, and mirrored field for field by a struct in
//! `shaders/prim.wgsl`. The sizes are asserted at compile time; `gpu::shaders` asserts at start-up
//! that naga computed the same sizes for the WGSL side.

use bytemuck::{Pod, Zeroable};

// ── primitive ─────────────────────────────────────────────────────────────────────────────────

/// One instanced quad. 32 bytes. Immutable once published (invariant G1).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Prim {
    /// By kind — Rect, Shadow, Scrim: x, y, w, h in the space of `node`.
    /// Glyph: pos.x, pos.y, glyph slot (u32 bits), font instance (u32 bits).
    /// Line: p0.x, p0.y, p1.x, p1.y.
    /// Edge: half_w_a, half_h_a, half_w_b, half_h_b (boxes of the two end items, item-local units).
    pub a: [f32; 4],
    /// Premultiplied sRGB8 literal, bytes R, G, B, A from the least significant byte.
    pub colour: u32,
    /// `kind:5 | flags:7 | StyleId:20`, from the least significant bit.
    pub style: u32,
    /// ABSOLUTE slot: `InnerGpu` slot for content prims; `RootGpu` slot when `ROOT_DIRECT` is set.
    pub node: u32,
    /// ABSOLUTE `ClipGpu` slot, 0 = none. For `Edge`: `RootGpu` slot of end B.
    pub clip: u32,
}

/// Primitive kinds (5 bits). The numbering is shared with the shader.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Rect = 0,
    Shadow = 1,
    Glyph = 2,
    Image = 3,
    Surface = 4,
    Line = 5,
    Edge = 6,
    Gradient = 7,
    PickerHsv = 8,
    PickerHue = 9,
    Scrim = 10,
}

/// Primitive flags (7 bits).
pub mod prim_flags {
    pub const ROOT_DIRECT: u32 = 1;
    pub const OPAQUE: u32 = 2;
    pub const OVER_EFFECT: u32 = 4;
    pub const ARROW_A: u32 = 8;
    pub const ARROW_B: u32 = 16;
}

/// Interned style id (20 bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct StyleId(pub u32);

impl Prim {
    #[inline]
    pub const fn pack_style(kind: Kind, flags: u32, style: StyleId) -> u32 {
        (kind as u32) | ((flags & 0x7F) << 5) | ((style.0 & 0xF_FFFF) << 12)
    }

    #[inline]
    pub fn kind_bits(&self) -> u32 {
        self.style & 31
    }

    #[inline]
    pub fn flags(&self) -> u32 {
        (self.style >> 5) & 0x7F
    }

    #[inline]
    pub fn style_id(&self) -> StyleId {
        StyleId(self.style >> 12)
    }

    /// A rectangle (also used for `Shadow` and `Scrim` with the matching kind).
    #[inline]
    pub fn rect(kind: Kind, xywh: [f32; 4], colour: u32, flags: u32, style: StyleId, node: u32, clip: u32) -> Prim {
        Prim { a: xywh, colour, style: Prim::pack_style(kind, flags, style), node, clip }
    }

    /// A glyph at `pos` (baseline origin) in the space of `node`.
    #[inline]
    pub fn glyph(pos: [f32; 2], glyph_slot: u32, font_inst: u32, colour: u32, node: u32, clip: u32) -> Prim {
        Prim {
            a: [pos[0], pos[1], f32::from_bits(glyph_slot), f32::from_bits(font_inst)],
            colour,
            style: Prim::pack_style(Kind::Glyph, 0, StyleId(0)),
            node,
            clip,
        }
    }

    /// An edge between the boxes of two roots. Always `ROOT_DIRECT`.
    #[inline]
    pub fn edge(half_a: [f32; 2], half_b: [f32; 2], colour: u32, flags: u32, style: StyleId, root_a: u32, root_b: u32) -> Prim {
        Prim {
            a: [half_a[0], half_a[1], half_b[0], half_b[1]],
            colour,
            style: Prim::pack_style(Kind::Edge, flags | prim_flags::ROOT_DIRECT, style),
            node: root_a,
            clip: root_b,
        }
    }
}

/// Premultiplies and packs a straight-alpha sRGB8 colour into the prim literal form.
#[inline]
pub fn premul_rgba8(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let m = |c: u8| -> u32 { (c as u32 * a as u32 + 127) / 255 };
    m(r) | (m(g) << 8) | (m(b) << 16) | ((a as u32) << 24)
}

/// Interned, immutable style. 64 bytes.
///
/// DECISIONS.md D-07: the design lists a 2×3 `uv_xf` here, which makes the listed fields 72 bytes
/// against the stated 64. The full 2×3 lives in `SurfaceGpu`; a style keeps scale and offset.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct Style {
    /// Corner radii: top-left, top-right, bottom-right, bottom-left.
    pub radii: [f32; 4],
    /// Rect: border widths left, top, right, bottom. Shadow: offset.x, offset.y, sigma, spread.
    pub border: [f32; 4],
    /// Border colour | gradient end | shadow colour (premultiplied literal).
    pub colour2: u32,
    /// Bindless texture slot : 20 | sampler : 4 | colour matrix : 8. Unused in this package.
    pub tex: u32,
    /// Line and Edge: width in units of the node space (x). Gradient: angle. Surface: alpha.
    pub params: [f32; 2],
    /// Image: uv scale (xy) and offset (zw).
    pub uv_xf: [f32; 4],
}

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
pub mod inner_flags {
    pub const HIDDEN: u32 = 2;
    pub const SCALED: u32 = 8;
    pub const ROTATED: u32 = 16;
    pub const SCALING: u32 = 128;
    pub const SCREEN_SIZED: u32 = 256;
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

/// External image source. 32 bytes. Present for the table set; unused by this package's shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct SurfaceGpu {
    pub tex: u32,
    pub alpha: f32,
    pub uv_xf: [f32; 6],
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
    pub _reserved: [u32; 30],
}

impl Default for ViewGpu {
    fn default() -> Self {
        Zeroable::zeroed()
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
}

// ── glyph tables ──────────────────────────────────────────────────────────────────────────────

/// Font instance: a face at a logical size. 16 bytes. Append-only table.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct FontInstGpu {
    /// Logical px per em.
    pub size: f32,
    pub inv_upem: f32,
    pub face: u32,
    pub flags: u32,
}

/// Per glyph, size-independent. 20 bytes. Append-only table.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct GlyphInfo {
    /// Curve path data; unused in this package (NONE).
    pub curves_at: u32,
    pub bands_at: u32,
    /// Bounding box in font units: x0, y0, x1, y1.
    pub bbox: [i16; 4],
    /// Dense index of the glyph among the used glyphs of its face.
    pub g_local: u32,
}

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

/// "No entry" marker in `exact_base` / `ladder_base`.
pub const NONE: u32 = u32::MAX;

/// Columns of `exact_base` per raster context. Shared with the shader. DECISIONS.md D-10.
pub const MAX_FONT_INST: u32 = 256;

/// Sub-pixel bins per glyph in an exact raster set (C6.1).
pub const EXACT_BINS: u32 = 4;

// ── arena addressing ──────────────────────────────────────────────────────────────────────────

/// Prims per arena block: 4 MiB / 32 B.
pub const BLOCK_PRIMS: u32 = 131_072;
/// `gl_InstanceIndex = (block << BLOCK_SHIFT) | prim_in_block`.
pub const BLOCK_SHIFT: u32 = 17;
/// Size of the block array the vertex stage indexes. Shared with the shader.
pub const MAX_BLOCKS: u32 = 64;

/// A draw command: exactly `VkDrawIndirectCommand`. 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable, Default)]
pub struct DrawCmd {
    pub vertex_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_instance: u32,
}

impl DrawCmd {
    #[inline]
    pub fn quads(block: u16, first: u32, count: u32) -> Self {
        DrawCmd { vertex_count: 4, instance_count: count, first_vertex: 0, first_instance: ((block as u32) << BLOCK_SHIFT) | first }
    }
}

const _: () = {
    assert!(size_of::<Prim>() == 32);
    assert!(size_of::<Style>() == 64);
    assert!(size_of::<RootGpu>() == 80);
    assert!(size_of::<InnerGpu>() == 40);
    assert!(size_of::<ClipGpu>() == 48);
    assert!(size_of::<SurfaceGpu>() == 32);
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
    fn style_word_round_trips() {
        let p = Prim::rect(Kind::Shadow, [1.0, 2.0, 3.0, 4.0], 0, prim_flags::OPAQUE | prim_flags::ARROW_B, StyleId(0xABCDE), 7, 9);
        assert_eq!(p.kind_bits(), Kind::Shadow as u32);
        assert_eq!(p.flags(), prim_flags::OPAQUE | prim_flags::ARROW_B);
        assert_eq!(p.style_id(), StyleId(0xABCDE));
    }

    #[test]
    fn premultiply() {
        assert_eq!(premul_rgba8(255, 255, 255, 255), 0xFFFF_FFFF);
        assert_eq!(premul_rgba8(255, 0, 0, 128), 128 | (128 << 24));
        assert_eq!(premul_rgba8(10, 20, 30, 0), 0);
    }

    #[test]
    fn draw_cmd_addresses_blocks() {
        let c = DrawCmd::quads(3, 17, 5);
        assert_eq!(c.first_instance >> BLOCK_SHIFT, 3);
        assert_eq!(c.first_instance & (BLOCK_PRIMS - 1), 17);
        assert_eq!((c.vertex_count, c.instance_count, c.first_vertex), (4, 5, 0));
    }
}
