//! Records that threads other than the Stage write into GPU memory, and the numbers they name
//! (design: `04c` C2.1, `02d` §8.1, `02c` §7.1).
//!
//! Every `#[repr(C)]` struct here is plain data and is mirrored field for field by a struct in the
//! Stage's shader (`crates/stage/shaders/prim.wgsl`); the Stage asserts at start-up that both
//! sides agree on every size. Content writes `Prim`s into arena blocks and `Style`, `FontInstGpu`
//! and `GlyphInfo` entries into the append-only tables, through the writers of
//! [`crate::mapped`]. Nothing here is ever modified once a transaction has published a reference
//! to it (invariant G1).

use bytemuck::{Pod, Zeroable};

/// One instanced quad. 32 bytes. Immutable once published (invariant G1).
///
/// A prim names its whole transform chain by absolute slots: prim → inner node → root
/// (invariant G2), so any two chunks can be drawn by one multi-draw.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Prim {
    /// By kind — Rect, Shadow, Scrim, Image, Surface, Gradient: x, y, w, h in the space of `node`.
    /// Glyph: pen x, pen y (baseline origin), glyph slot (u32 bits), font instance (u32 bits).
    /// Line: p0.x, p0.y, p1.x, p1.y.
    /// Edge: half_w_a, half_h_a, half_w_b, half_h_b (boxes of the two end items, item-local units).
    pub a: [f32; 4],
    /// Premultiplied sRGB8 literal, bytes R, G, B, A from the least significant byte. For Image
    /// and Surface prims a tint that multiplies the texture (white, opaque: unchanged).
    pub colour: u32,
    /// `kind:5 | flags:7 | id:20`, from the least significant bit. `id` is a [`StyleId`], except
    /// for `Image` and `Surface` prims where it is a surface slot ([`slots::SURFACE`]).
    pub style: u32,
    /// ABSOLUTE slot: inner-node slot for content prims; root slot (= placement row) when
    /// [`prim_flags::ROOT_DIRECT`] is set.
    pub node: u32,
    /// ABSOLUTE clip slot, 0 = none. For `Edge`: root slot of end B.
    pub clip: u32,
}

/// Primitive kinds (5 bits). The numbering is shared with the shader.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Rect = 0,
    Shadow = 1,
    Glyph = 2,
    /// A picture whose texture Content supplied ([`crate::ShellRequest::Image`]), through a
    /// surface slot Content allocated.
    Image = 3,
    /// A program's buffer, through a surface slot the Stage allocated. Encoded by the Stage.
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
    /// `node` is a root slot (a Stage-encoded stream), not an inner-node slot.
    pub const ROOT_DIRECT: u32 = 1;
    /// Every covered pixel is opaque (no blending needed).
    pub const OPAQUE: u32 = 2;
    pub const OVER_EFFECT: u32 = 4;
    /// Arrow head at end A / end B of a `Line` or `Edge`.
    pub const ARROW_A: u32 = 8;
    pub const ARROW_B: u32 = 16;
}

/// Interned style id (20 bits). Style ids below [`slots::STAGE_STYLES`] belong to the Stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct StyleId(pub u32);

impl Prim {
    /// The packed `style` word.
    #[inline]
    pub const fn pack_style(kind: Kind, flags: u32, id: u32) -> u32 {
        (kind as u32) | ((flags & 0x7F) << 5) | ((id & 0xF_FFFF) << 12)
    }

    #[inline]
    pub fn kind_bits(&self) -> u32 {
        self.style & 31
    }

    #[inline]
    pub fn flags(&self) -> u32 {
        (self.style >> 5) & 0x7F
    }

    /// The 20-bit id field: a style id, or a surface slot for Image and Surface prims.
    #[inline]
    pub fn id_bits(&self) -> u32 {
        self.style >> 12
    }

    #[inline]
    pub fn style_id(&self) -> StyleId {
        StyleId(self.id_bits())
    }

    /// A rectangle (also used for `Shadow`, `Scrim` and `Gradient` with the matching kind).
    #[inline]
    pub fn rect(
        kind: Kind,
        xywh: [f32; 4],
        colour: u32,
        flags: u32,
        style: StyleId,
        node: u32,
        clip: u32,
    ) -> Prim {
        Prim {
            a: xywh,
            colour,
            style: Prim::pack_style(kind, flags, style.0),
            node,
            clip,
        }
    }

    /// A glyph whose pen (baseline origin) is at `pos` in the space of `node`.
    #[inline]
    pub fn glyph(
        pos: [f32; 2],
        glyph_slot: u32,
        font_inst: u32,
        colour: u32,
        node: u32,
        clip: u32,
    ) -> Prim {
        Prim {
            a: [
                pos[0],
                pos[1],
                f32::from_bits(glyph_slot),
                f32::from_bits(font_inst),
            ],
            colour,
            style: Prim::pack_style(Kind::Glyph, 0, 0),
            node,
            clip,
        }
    }

    /// An image or program surface filling `xywh`, sampling the texture of `surface_slot`.
    /// `tint` multiplies the texture (white opaque: unchanged; its alpha fades the image).
    #[inline]
    pub fn surface(
        kind: Kind,
        xywh: [f32; 4],
        surface_slot: u32,
        tint: u32,
        flags: u32,
        node: u32,
        clip: u32,
    ) -> Prim {
        Prim {
            a: xywh,
            colour: tint,
            style: Prim::pack_style(kind, flags, surface_slot),
            node,
            clip,
        }
    }

    /// A line segment from `p0` to `p1` in the space of `node`; width from the style.
    #[inline]
    pub fn line(
        p0: [f32; 2],
        p1: [f32; 2],
        colour: u32,
        flags: u32,
        style: StyleId,
        node: u32,
        clip: u32,
    ) -> Prim {
        Prim {
            a: [p0[0], p0[1], p1[0], p1[1]],
            colour,
            style: Prim::pack_style(Kind::Line, flags, style.0),
            node,
            clip,
        }
    }

    /// An edge between the boxes of two roots. Always `ROOT_DIRECT`.
    #[inline]
    pub fn edge(
        half_a: [f32; 2],
        half_b: [f32; 2],
        colour: u32,
        flags: u32,
        style: StyleId,
        root_a: u32,
        root_b: u32,
    ) -> Prim {
        Prim {
            a: [half_a[0], half_a[1], half_b[0], half_b[1]],
            colour,
            style: Prim::pack_style(Kind::Edge, flags | prim_flags::ROOT_DIRECT, style.0),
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
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct Style {
    /// Corner radii: top-left, top-right, bottom-right, bottom-left, in node units.
    pub radii: [f32; 4],
    /// Rect: border widths left, top, right, bottom. Shadow: offset x, offset y, sigma, spread.
    pub border: [f32; 4],
    /// Border colour | gradient end | shadow colour (premultiplied literal).
    pub colour2: u32,
    /// Reserved (0).
    pub tex: u32,
    /// Line and Edge: width in node units (x). Gradient: angle in radians (x).
    pub params: [f32; 2],
    /// Reserved (0).
    pub uv_xf: [f32; 4],
}

/// A face at a logical size. 16 bytes. Append-only table, written by Content.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct FontInstGpu {
    /// Logical px per em.
    pub size: f32,
    pub inv_upem: f32,
    pub face: u32,
    pub flags: u32,
}

/// Per glyph, size-independent. 20 bytes. Append-only table, written by Content.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct GlyphInfo {
    /// Index of the glyph's outline in the Stage's curve table, or [`NONE`] until the Stage has
    /// built it (the Stage fills curve data itself; Content writes `NONE`).
    pub curves_at: u32,
    /// Reserved: [`NONE`].
    pub bands_at: u32,
    /// Bounding box in font units: x0, y0, x1, y1.
    pub bbox: [i16; 4],
    /// Dense index of the glyph among the used glyphs of its face.
    pub g_local: u32,
}

/// Flags of inner nodes ([`crate::PropPatch::Add`]). `HIDDEN`, `SCALED`, `ROTATED` and `SCALING`
/// share their bit with the root flag of the same name.
pub mod inner_flags {
    pub const HIDDEN: u32 = 2;
    pub const SCALED: u32 = 8;
    pub const ROTATED: u32 = 16;
    /// The node's scale or rotation is animating.
    pub const SCALING: u32 = 128;
    /// A label: drawn at a constant device size, anchored at the root origin (C3 "Summary chunk").
    pub const SCREEN_SIZED: u32 = 256;
}

/// Flags of a chunk ([`crate::ChunkPatch`]).
pub mod chunk_flags {
    pub const HAS_TEXT: u32 = 1;
    pub const OPAQUE: u32 = 2;
    pub const OVER_EFFECT: u32 = 4;
    /// The chunk contains `Image` prims. The Stage reads flagged chunks once, when they are
    /// applied, to learn their image slots, and damages them itself when a slot's texture lands,
    /// is replaced or is dropped. Image prims in an unflagged chunk get no such damage.
    pub const HAS_IMAGE: u32 = 8;
}

/// "No entry" marker.
pub const NONE: u32 = u32::MAX;

/// Font instances per raster context; also the capacity of the font-instance table.
pub const MAX_FONT_INST: u32 = 256;

/// Prims per arena block: 4 MiB / 32 B.
pub const BLOCK_PRIMS: u32 = 131_072;
/// A draw addresses prims by instance index: `instance = (block << BLOCK_SHIFT) | prim_in_block`.
pub const BLOCK_SHIFT: u32 = 17;
/// Arena blocks the Stage can bind at once.
pub const MAX_BLOCKS: u32 = 64;

/// Fixed boundaries of the slot spaces (C2.3 "Inner and clip slots"). Below a boundary the Stage
/// allocates; at and above it Content allocates, writes the number into the prims it encodes,
/// and describes the slot in a transaction. Freed slots come back through the free ring once
/// the last frame that used them has completed (G5).
pub mod slots {
    /// Inner-node slots: Content allocates from here up. Slot 0 is the identity node.
    pub const INNER: u32 = 256;
    /// Clip slots: Content allocates from here up. Slot 0 is "no clip".
    pub const CLIP: u32 = 16_640;
    /// Style ids: Content interns from here up.
    pub const STAGE_STYLES: u32 = 64;
    /// Surface slots: Content allocates image slots from here up; program surfaces below.
    pub const SURFACE: u32 = 4_096;
    /// Highest surface slot + 1 (the id field of a prim has 20 bits).
    pub const SURFACE_END: u32 = 1 << 20;
    /// Longest side of an image Content may send (`ShellRequest::Image`). The Stage refuses a
    /// side above `min(device limit, MAX_IMAGE_SIDE)` with `UiEvent::ImageFailed`.
    pub const MAX_IMAGE_SIDE: u32 = 8192;
}

/// A run of prims in one arena block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct ArenaRange {
    pub block: u16,
    pub first: u32,
    pub count: u32,
}

impl ArenaRange {
    pub const EMPTY: ArenaRange = ArenaRange {
        block: 0,
        first: 0,
        count: 0,
    };

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// Unique glyphs of a chunk, grouped by font instance: `(font instance, glyph slots)`. The Stage
/// resolves them against raster sets without looking at prims (C6.5).
pub type GlyphUses = Box<[(u32, Box<[u32]>)]>;

const _: () = {
    assert!(size_of::<Prim>() == 32);
    assert!(size_of::<Style>() == 64);
    assert!(size_of::<FontInstGpu>() == 16);
    assert!(size_of::<GlyphInfo>() == 20);
    assert!(BLOCK_PRIMS == 1 << BLOCK_SHIFT);
    assert!(slots::SURFACE < slots::SURFACE_END);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_word_round_trips() {
        let p = Prim::rect(
            Kind::Shadow,
            [1.0, 2.0, 3.0, 4.0],
            0,
            prim_flags::OPAQUE | prim_flags::ARROW_B,
            StyleId(0xABCDE),
            7,
            9,
        );
        assert_eq!(p.kind_bits(), Kind::Shadow as u32);
        assert_eq!(p.flags(), prim_flags::OPAQUE | prim_flags::ARROW_B);
        assert_eq!(p.style_id(), StyleId(0xABCDE));
        let s = Prim::surface(
            Kind::Image,
            [0.0; 4],
            slots::SURFACE + 5,
            0xFFFF_FFFF,
            0,
            300,
            0,
        );
        assert_eq!(s.kind_bits(), Kind::Image as u32);
        assert_eq!(s.id_bits(), slots::SURFACE + 5);
    }

    #[test]
    fn premultiply() {
        assert_eq!(premul_rgba8(255, 255, 255, 255), 0xFFFF_FFFF);
        assert_eq!(premul_rgba8(255, 0, 0, 128), 128 | (128 << 24));
        assert_eq!(premul_rgba8(10, 20, 30, 0), 0);
    }

    #[test]
    fn edges_are_root_direct_and_name_both_ends() {
        let e = Prim::edge(
            [1.0, 2.0],
            [3.0, 4.0],
            7,
            prim_flags::ARROW_B,
            StyleId(1),
            10,
            11,
        );
        assert_eq!(e.flags() & prim_flags::ROOT_DIRECT, prim_flags::ROOT_DIRECT);
        assert_eq!((e.node, e.clip), (10, 11));
    }
}
