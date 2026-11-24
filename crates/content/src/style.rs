//! Interned styles (`02c` §6.1 `LayoutStyle`, `02d` §8.1 visual styles, `05t` §1).
//!
//! A row holds small ids; the styles themselves are interned once. Colours are literals
//! (`04` change 13: no palette indirection).

use lince_wire::{Style, StyleId, TableWriter, slots};
use rustc_hash::FxHashMap;

/// How a node sizes itself on one axis (`05e` §5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sizing {
    /// Exactly this size.
    Fixed(f32),
    /// As large as the content, within min and max.
    Fit,
    /// A share of what is left, by weight. Inside a `Fit` parent it counts as its natural size.
    Fill(f32),
}

/// How a container arranges its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// Children at their own `free_pos`.
    Free,
    Row,
    Column,
    Grid { cols: u16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Centre,
    End,
    /// Cross axis only: a `Fit` child takes the full cross size.
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Clip,
    /// Stage-owned scrolling (`02c` §6.2).
    Scroll,
}

/// Layout style of a node (`02c` §6.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutStyle {
    pub dir: Dir,
    pub size: [Sizing; 2],
    pub min: [f32; 2],
    pub max: [f32; 2],
    /// Left, top, right, bottom.
    pub padding: [f32; 4],
    /// Between children along x and y.
    pub gap: [f32; 2],
    /// Children alignment on x and y.
    pub align: [Align; 2],
    pub overflow: [Overflow; 2],
    pub free_pos: [f32; 2],
}

impl Default for LayoutStyle {
    fn default() -> Self {
        LayoutStyle {
            dir: Dir::Column,
            size: [Sizing::Fit, Sizing::Fit],
            min: [0.0, 0.0],
            max: [f32::INFINITY, f32::INFINITY],
            padding: [0.0; 4],
            gap: [0.0, 0.0],
            align: [Align::Start, Align::Start],
            overflow: [Overflow::Visible, Overflow::Visible],
            free_pos: [0.0, 0.0],
        }
    }
}

impl LayoutStyle {
    pub fn row() -> Self {
        LayoutStyle { dir: Dir::Row, ..Default::default() }
    }
    pub fn column() -> Self {
        LayoutStyle { dir: Dir::Column, ..Default::default() }
    }
    pub fn w(mut self, s: Sizing) -> Self {
        self.size[0] = s;
        self
    }
    pub fn h(mut self, s: Sizing) -> Self {
        self.size[1] = s;
        self
    }
    pub fn fixed(self, w: f32, h: f32) -> Self {
        self.w(Sizing::Fixed(w)).h(Sizing::Fixed(h))
    }
    pub fn pad(mut self, p: f32) -> Self {
        self.padding = [p; 4];
        self
    }
    pub fn gap(mut self, g: f32) -> Self {
        self.gap = [g, g];
        self
    }
    pub fn align(mut self, x: Align, y: Align) -> Self {
        self.align = [x, y];
        self
    }
    pub fn clip(mut self) -> Self {
        self.overflow = [Overflow::Clip, Overflow::Clip];
        self
    }
    pub fn scroll_y(mut self) -> Self {
        self.overflow = [Overflow::Clip, Overflow::Scroll];
        self
    }
    pub fn min_w(mut self, v: f32) -> Self {
        self.min[0] = v;
        self
    }
    pub fn max_w(mut self, v: f32) -> Self {
        self.max[0] = v;
        self
    }

    fn key(&self) -> [u32; 24] {
        let s = |z: Sizing| match z {
            Sizing::Fixed(v) => (0u32, v.to_bits()),
            Sizing::Fit => (1, 0),
            Sizing::Fill(v) => (2, v.to_bits()),
        };
        let d = match self.dir {
            Dir::Free => 0,
            Dir::Row => 1,
            Dir::Column => 2,
            Dir::Grid { cols } => 3 | ((cols as u32) << 8),
        };
        let (s0, s1) = (s(self.size[0]), s(self.size[1]));
        [
            d,
            s0.0,
            s0.1,
            s1.0,
            s1.1,
            self.min[0].to_bits(),
            self.min[1].to_bits(),
            self.max[0].to_bits(),
            self.max[1].to_bits(),
            self.padding[0].to_bits(),
            self.padding[1].to_bits(),
            self.padding[2].to_bits(),
            self.padding[3].to_bits(),
            self.gap[0].to_bits(),
            self.gap[1].to_bits(),
            self.align[0] as u32,
            self.align[1] as u32,
            self.overflow[0] as u32,
            self.overflow[1] as u32,
            self.free_pos[0].to_bits(),
            self.free_pos[1].to_bits(),
            0,
            0,
            0,
        ]
    }
}

/// How a box looks: fill, border, corner radius, shadow. Colours are premultiplied literals.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Visual {
    pub fill: u32,
    pub border_colour: u32,
    pub border: f32,
    pub radius: f32,
    /// Offset x, offset y, sigma, spread, and the colour.
    pub shadow: Option<([f32; 4], u32)>,
}

impl Visual {
    pub const NONE: Visual = Visual { fill: 0, border_colour: 0, border: 0.0, radius: 0.0, shadow: None };

    pub fn draws(&self) -> bool {
        self.fill >> 24 != 0 || (self.border > 0.0 && self.border_colour >> 24 != 0) || self.shadow.is_some()
    }

    /// Whether the box covers its area with an opaque colour.
    pub fn opaque(&self) -> bool {
        self.fill >> 24 == 255
    }

    fn key(&self) -> [u32; 10] {
        let (sh, sc) = self.shadow.unwrap_or(([0.0; 4], 0));
        [self.fill, self.border_colour, self.border.to_bits(), self.radius.to_bits(), sh[0].to_bits(), sh[1].to_bits(), sh[2].to_bits(), sh[3].to_bits(), sc, self.shadow.is_some() as u32]
    }
}

/// A colour literal from straight-alpha sRGB8, premultiplied (usable in constants).
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    const fn m(c: u8, a: u8) -> u32 {
        (c as u32 * a as u32 + 127) / 255
    }
    m(r, a) | (m(g, a) << 8) | (m(b, a) << 16) | ((a as u32) << 24)
}

/// How text looks (`02c` §7.1 `FontInst`, plus colour and line height).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub face: u16,
    /// Logical px per em.
    pub size: f32,
    /// Line height as a multiple of the size.
    pub line_height: f32,
    pub colour: u32,
}

impl TextStyle {
    fn key(&self) -> [u32; 4] {
        [self.face as u32, self.size.to_bits(), self.line_height.to_bits(), self.colour]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct LayoutStyleId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct VisualId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct TextStyleId(pub u32);

/// The style tables. Id 0 of each is the default.
pub struct Styles {
    pub layout: Vec<LayoutStyle>,
    layout_map: FxHashMap<[u32; 24], LayoutStyleId>,
    pub visual: Vec<Visual>,
    visual_map: FxHashMap<[u32; 10], VisualId>,
    pub text: Vec<TextStyle>,
    text_map: FxHashMap<[u32; 4], TextStyleId>,
    /// GPU styles: interned 64-byte entries written once into Content's slice of the table.
    gpu_map: FxHashMap<[u32; 16], StyleId>,
    gpu_next: u32,
    gpu: TableWriter<Style>,
    /// GPU style of each visual: (rect style, shadow style).
    pub visual_gpu: Vec<(StyleId, StyleId)>,
}

impl std::fmt::Debug for Styles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Styles").field("layout", &self.layout.len()).field("visual", &self.visual.len()).field("text", &self.text.len()).finish_non_exhaustive()
    }
}

impl Styles {
    pub fn new(gpu: TableWriter<Style>, default_text: TextStyle) -> Self {
        let gpu_next = gpu.range().start.max(slots::STAGE_STYLES);
        let mut s = Styles {
            layout: Vec::new(),
            layout_map: FxHashMap::default(),
            visual: Vec::new(),
            visual_map: FxHashMap::default(),
            text: Vec::new(),
            text_map: FxHashMap::default(),
            gpu_map: FxHashMap::default(),
            gpu_next,
            gpu,
            visual_gpu: Vec::new(),
        };
        s.intern_layout(LayoutStyle::default());
        s.intern_visual(Visual::NONE);
        s.intern_text(default_text);
        s
    }

    pub fn intern_layout(&mut self, l: LayoutStyle) -> LayoutStyleId {
        let k = l.key();
        if let Some(&id) = self.layout_map.get(&k) {
            return id;
        }
        let id = LayoutStyleId(self.layout.len() as u32);
        self.layout.push(l);
        self.layout_map.insert(k, id);
        id
    }

    pub fn intern_visual(&mut self, v: Visual) -> VisualId {
        let k = v.key();
        if let Some(&id) = self.visual_map.get(&k) {
            return id;
        }
        let rect = self.gpu_style(Style { radii: [v.radius; 4], border: [v.border; 4], colour2: v.border_colour, ..Default::default() });
        let shadow = match v.shadow {
            Some((p, c)) => self.gpu_style(Style { radii: [v.radius; 4], border: p, colour2: c, ..Default::default() }),
            None => StyleId(0),
        };
        let id = VisualId(self.visual.len() as u32);
        self.visual.push(v);
        self.visual_gpu.push((rect, shadow));
        self.visual_map.insert(k, id);
        id
    }

    pub fn intern_text(&mut self, t: TextStyle) -> TextStyleId {
        let k = t.key();
        if let Some(&id) = self.text_map.get(&k) {
            return id;
        }
        let id = TextStyleId(self.text.len() as u32);
        self.text.push(t);
        self.text_map.insert(k, id);
        id
    }

    /// Interns a GPU style; a new one is written into the table before any prim names it.
    pub fn gpu_style(&mut self, st: Style) -> StyleId {
        let mut k = [0u32; 16];
        let f = |v: f32| v.to_bits();
        k[..4].copy_from_slice(&st.radii.map(f));
        k[4..8].copy_from_slice(&st.border.map(f));
        k[8] = st.colour2;
        k[9] = st.tex;
        k[10] = f(st.params[0]);
        k[11] = f(st.params[1]);
        k[12..16].copy_from_slice(&st.uv_xf.map(f));
        if let Some(&id) = self.gpu_map.get(&k) {
            return id;
        }
        let slot = self.gpu_next;
        if slot >= self.gpu.range().end || self.gpu.write(slot, &st).is_err() {
            // The table is full: the default style draws a plain rectangle.
            return StyleId(0);
        }
        self.gpu_next += 1;
        let id = StyleId(slot);
        self.gpu_map.insert(k, id);
        id
    }

    #[inline]
    pub fn l(&self, id: LayoutStyleId) -> &LayoutStyle {
        &self.layout[id.0 as usize]
    }

    #[inline]
    pub fn v(&self, id: VisualId) -> &Visual {
        &self.visual[id.0 as usize]
    }

    #[inline]
    pub fn t(&self, id: TextStyleId) -> &TextStyle {
        &self.text[id.0 as usize]
    }
}
