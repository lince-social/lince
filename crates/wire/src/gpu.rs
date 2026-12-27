use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Prim {
    pub a: [f32; 4],
    pub colour: u32,
    pub style: u32,
    pub node: u32,
    pub clip: u32,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

pub mod prim_flags {
    pub const ROOT_DIRECT: u32 = 1;
    pub const OPAQUE: u32 = 2;
    pub const OVER_EFFECT: u32 = 4;
    pub const ARROW_A: u32 = 8;
    pub const ARROW_B: u32 = 16;
    pub const ALPHA_MASK: u32 = 64;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct StyleId(pub u32);

impl Prim {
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

    #[inline]
    pub fn id_bits(&self) -> u32 {
        self.style >> 12
    }

    #[inline]
    pub fn style_id(&self) -> StyleId {
        StyleId(self.id_bits())
    }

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

#[inline]
pub fn premul_rgba8(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let m = |c: u8| -> u32 { (c as u32 * a as u32 + 127) / 255 };
    m(r) | (m(g) << 8) | (m(b) << 16) | ((a as u32) << 24)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct Style {
    pub radii: [f32; 4],
    pub border: [f32; 4],
    pub colour2: u32,
    pub tex: u32,
    pub params: [f32; 2],
    pub uv_xf: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct FontInstGpu {
    pub size: f32,
    pub inv_upem: f32,
    pub face: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Default)]
pub struct GlyphInfo {
    pub curves_at: u32,
    pub bands_at: u32,
    pub bbox: [i16; 4],
    pub g_local: u32,
}

pub mod inner_flags {
    pub const HIDDEN: u32 = 2;
    pub const SCALED: u32 = 8;
    pub const ROTATED: u32 = 16;
    pub const SCALING: u32 = 128;
    pub const SCREEN_SIZED: u32 = 256;
}

pub mod chunk_flags {
    pub const HAS_TEXT: u32 = 1;
    pub const OPAQUE: u32 = 2;
    pub const OVER_EFFECT: u32 = 4;
    pub const HAS_IMAGE: u32 = 8;
}

pub const NONE: u32 = u32::MAX;

pub const MAX_FONT_INST: u32 = 256;

pub const BLOCK_PRIMS: u32 = 131_072;
pub const BLOCK_SHIFT: u32 = 17;
pub const MAX_BLOCKS: u32 = 64;

pub mod slots {
    pub const INNER: u32 = 256;
    pub const CLIP: u32 = 16_640;
    pub const STAGE_STYLES: u32 = 64;
    pub const SURFACE: u32 = 4_096;
    pub const SURFACE_END: u32 = 1 << 20;
    pub const MAX_IMAGE_SIDE: u32 = 8192;
}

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
