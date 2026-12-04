//! Interned styles (`02c` §6.1 `LayoutStyle`, `02d` §8.1 visual styles, `05t` §1).
//!
//! A row holds small ids; the styles themselves are interned once. A colour is a literal or a
//! reference to the theme ([`crate::theme`]): the tables keep each style as authored and as
//! resolved against the theme of its scope, so reading a style costs what it did, and a change of
//! theme resolves the tables again in place.

use crate::theme::{Restyle, Theme};
use lince_wire::{ItemId, Style, StyleId, TableWriter, slots};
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
    Grid {
        cols: u16,
    },
    /// A row that wraps: children go left to right and start a new line when the next one does
    /// not fit (the old interface's `flex_wrap` rows). `gap[0]` is between children on a line,
    /// `gap[1]` between lines; `align[0]` places each line, `align[1]` a child within its line.
    /// A `Fill` child takes what is left of its line.
    Wrap,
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
        LayoutStyle {
            dir: Dir::Row,
            ..Default::default()
        }
    }
    pub fn column() -> Self {
        LayoutStyle {
            dir: Dir::Column,
            ..Default::default()
        }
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
    /// A wrapping row ([`Dir::Wrap`]).
    pub fn wrap() -> Self {
        LayoutStyle {
            dir: Dir::Wrap,
            ..Default::default()
        }
    }
    /// Gaps between children along x and along y (a wrapping row's: on a line, between lines).
    pub fn gaps(mut self, x: f32, y: f32) -> Self {
        self.gap = [x, y];
        self
    }
    /// Padding along x and along y.
    pub fn pad_xy(mut self, x: f32, y: f32) -> Self {
        self.padding = [x, y, x, y];
        self
    }
    pub fn min_h(mut self, v: f32) -> Self {
        self.min[1] = v;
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

    fn key(&self, scope: u32) -> [u32; 24] {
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
            Dir::Wrap => 4,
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
            scope,
            0,
            0,
        ]
    }

    /// Whether the theme's ratios change it.
    fn themed(&self) -> bool {
        self.gap != [0.0, 0.0] || self.padding != [0.0; 4] || self.size_refs()
    }

    /// Whether a fixed size names a slot (`theme::size`).
    fn size_refs(&self) -> bool {
        use crate::theme::is_size_ref;
        self.size
            .iter()
            .any(|s| matches!(s, Sizing::Fixed(v) if is_size_ref(*v)))
    }

    fn resolved(&self, th: &Theme) -> LayoutStyle {
        use crate::theme::is_size_ref;
        let (g, p) = (th.spacing(), th.padding());
        if g == 1.0
            && p == 1.0
            && !self.padding.iter().any(|v| is_size_ref(*v))
            && !self.size_refs()
        {
            return *self;
        }
        let size = self.size.map(|s| match s {
            Sizing::Fixed(v) => Sizing::Fixed(th.size(v)),
            other => other,
        });
        let padding = self
            .padding
            .map(|v| if is_size_ref(v) { th.size(v) } else { v * p });
        LayoutStyle {
            gap: self.gap.map(|v| v * g),
            padding,
            size,
            ..*self
        }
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
    pub const NONE: Visual = Visual {
        fill: 0,
        border_colour: 0,
        border: 0.0,
        radius: 0.0,
        shadow: None,
    };

    pub fn draws(&self) -> bool {
        self.fill >> 24 != 0
            || (self.border > 0.0 && self.border_colour >> 24 != 0)
            || self.shadow.is_some()
    }

    /// Whether the box covers its area with an opaque colour.
    pub fn opaque(&self) -> bool {
        self.fill >> 24 == 255
    }

    fn key(&self, scope: u32) -> [u32; 11] {
        let (sh, sc) = self.shadow.unwrap_or(([0.0; 4], 0));
        [
            self.fill,
            self.border_colour,
            self.border.to_bits(),
            self.radius.to_bits(),
            sh[0].to_bits(),
            sh[1].to_bits(),
            sh[2].to_bits(),
            sh[3].to_bits(),
            sc,
            self.shadow.is_some() as u32,
            scope,
        ]
    }

    /// Whether the theme decides any part of it.
    fn themed(&self) -> bool {
        use crate::theme::is_reference;
        is_reference(self.fill)
            || is_reference(self.border_colour)
            || self.border < 0.0
            || self.radius < 0.0
            || self.shadow.is_some_and(|(_, c)| is_reference(c))
    }

    fn resolved(&self, th: &Theme) -> Visual {
        Visual {
            fill: th.colour(self.fill),
            border_colour: th.colour(self.border_colour),
            border: th.length(self.border),
            radius: th.length(self.radius),
            shadow: self.shadow.map(|(p, c)| (p, th.colour(c))),
        }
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
    fn key(&self, scope: u32) -> [u32; 5] {
        [
            self.face as u32,
            self.size.to_bits(),
            self.line_height.to_bits(),
            self.colour,
            scope,
        ]
    }

    fn resolved(&self, th: &Theme, fixed: bool) -> TextStyle {
        TextStyle {
            size: if fixed {
                self.size
            } else {
                self.size * th.font()
            },
            colour: th.colour(self.colour),
            ..*self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct LayoutStyleId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct VisualId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct TextStyleId(pub u32);

/// A text style interned with this bit in its scope word keeps its authored size whatever the
/// theme (a terminal's and a code view's cells are sized from it).
const FIXED: u32 = 1 << 31;

/// The style tables. Id 0 of each is the default. `layout`, `visual` and `text` hold the styles
/// resolved against the theme of their scope (what layout and the encoder read); the `*_src`
/// tables hold them as authored, with their scope word.
pub struct Styles {
    pub layout: Vec<LayoutStyle>,
    layout_src: Vec<(LayoutStyle, u32)>,
    layout_map: FxHashMap<[u32; 24], LayoutStyleId>,
    pub visual: Vec<Visual>,
    visual_src: Vec<(Visual, u32)>,
    visual_map: FxHashMap<[u32; 11], VisualId>,
    pub text: Vec<TextStyle>,
    text_src: Vec<(TextStyle, u32)>,
    text_map: FxHashMap<[u32; 5], TextStyleId>,
    /// GPU styles: interned 64-byte entries written into Content's slice of the table.
    gpu_map: FxHashMap<[u32; 16], StyleId>,
    gpu_next: u32,
    /// The GPU styles the visuals hold, with how many hold each (and its key). A theme change
    /// resolves a visual to another GPU style and lets go of the old one; one no visual holds goes
    /// back for reuse once no frame can draw it, so the Stage's style table (4,096 entries for
    /// everyone) does not grow with theme and override changes. Styles interned through
    /// [`Styles::gpu_style`] are never counted: they stay.
    gpu_counts: FxHashMap<u32, (u32, [u32; 16])>,
    /// Let go this turn or earlier, waiting for a chunk replaced after it (the witness).
    gpu_retiring: Vec<u32>,
    /// Waiting for the witness range to come back through the free ring: once it has, every frame
    /// that could draw them has completed.
    gpu_waiting: Vec<(lince_wire::ArenaRange, Vec<u32>)>,
    /// Free for reuse.
    gpu_free: Vec<u32>,
    gpu: TableWriter<Style>,
    /// GPU style of each visual: (rect style, shadow style).
    pub visual_gpu: Vec<(StyleId, StyleId)>,
    /// The themes by scope: `[0]` is every item's; each other belongs to one class of items
    /// (the items that share a type and own values: one scope however many items are in it).
    themes: Vec<Theme>,
    /// Each scope's class and how many items are in it.
    scope_class: Vec<(u64, u32)>,
    /// The scope of each class.
    classes: FxHashMap<u64, u16>,
    /// The items in a class, and its scope. Empty in most runs.
    scopes: FxHashMap<ItemId, u16>,
    free_scopes: Vec<u16>,
    /// The authored text style of each field (a field holds its resolved style by value).
    pub(crate) field_src: FxHashMap<u32, TextStyle>,
    /// Marked when a theme changes ([`crate::world::World::track_theme`]); made on first use.
    pub(crate) theme_sig: Option<crate::reactive::Signal<u32>>,
}

impl std::fmt::Debug for Styles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Styles")
            .field("layout", &self.layout.len())
            .field("visual", &self.visual.len())
            .field("text", &self.text.len())
            .finish_non_exhaustive()
    }
}

impl Styles {
    pub fn new(gpu: TableWriter<Style>, default_text: TextStyle) -> Self {
        let gpu_next = gpu.range().start.max(slots::STAGE_STYLES);
        let mut s = Styles {
            layout: Vec::new(),
            layout_src: Vec::new(),
            layout_map: FxHashMap::default(),
            visual: Vec::new(),
            visual_src: Vec::new(),
            visual_map: FxHashMap::default(),
            text: Vec::new(),
            text_src: Vec::new(),
            text_map: FxHashMap::default(),
            gpu_map: FxHashMap::default(),
            gpu_next,
            gpu_counts: FxHashMap::default(),
            gpu_retiring: Vec::new(),
            gpu_waiting: Vec::new(),
            gpu_free: Vec::new(),
            gpu,
            visual_gpu: Vec::new(),
            themes: vec![Theme::default()],
            scope_class: vec![(0, 0)],
            classes: FxHashMap::default(),
            scopes: FxHashMap::default(),
            free_scopes: Vec::new(),
            field_src: FxHashMap::default(),
            theme_sig: None,
        };
        s.intern_layout(LayoutStyle::default());
        s.intern_visual(Visual::NONE);
        s.intern_text(default_text);
        s
    }

    pub fn intern_layout(&mut self, l: LayoutStyle) -> LayoutStyleId {
        self.intern_layout_in(0, l)
    }

    /// Interns `l` for the rows of an item whose theme is `scope` ([`Styles::scope_of`]).
    pub fn intern_layout_in(&mut self, scope: u16, l: LayoutStyle) -> LayoutStyleId {
        let scope = if scope != 0 && l.themed() {
            scope as u32
        } else {
            0
        };
        let k = l.key(scope);
        if let Some(&id) = self.layout_map.get(&k) {
            return id;
        }
        let id = LayoutStyleId(self.layout.len() as u32);
        self.layout.push(l.resolved(&self.themes[scope as usize]));
        self.layout_src.push((l, scope));
        self.layout_map.insert(k, id);
        id
    }

    pub fn intern_visual(&mut self, v: Visual) -> VisualId {
        self.intern_visual_in(0, v)
    }

    /// Interns `v` for the rows of an item whose theme is `scope`.
    pub fn intern_visual_in(&mut self, scope: u16, v: Visual) -> VisualId {
        let scope = if scope != 0 && v.themed() {
            scope as u32
        } else {
            0
        };
        let k = v.key(scope);
        if let Some(&id) = self.visual_map.get(&k) {
            return id;
        }
        let r = v.resolved(&self.themes[scope as usize]);
        let gpu = self.visual_gpu_styles(&r);
        let id = VisualId(self.visual.len() as u32);
        self.visual.push(r);
        self.visual_src.push((v, scope));
        self.visual_gpu.push(gpu);
        self.visual_map.insert(k, id);
        id
    }

    /// The GPU styles (rect, shadow) of a resolved visual, held by it ([`Styles::gpu_release`]).
    fn visual_gpu_styles(&mut self, v: &Visual) -> (StyleId, StyleId) {
        let rect = self.gpu_acquire(Style {
            radii: [v.radius; 4],
            border: [v.border; 4],
            colour2: v.border_colour,
            ..Default::default()
        });
        let shadow = match v.shadow {
            Some((p, c)) => self.gpu_acquire(Style {
                radii: [v.radius; 4],
                border: p,
                colour2: c,
                ..Default::default()
            }),
            None => StyleId(0),
        };
        (rect, shadow)
    }

    fn gpu_key(st: &Style) -> [u32; 16] {
        let mut k = [0u32; 16];
        let f = |v: f32| v.to_bits();
        k[..4].copy_from_slice(&st.radii.map(f));
        k[4..8].copy_from_slice(&st.border.map(f));
        k[8] = st.colour2;
        k[9] = st.tex;
        k[10] = f(st.params[0]);
        k[11] = f(st.params[1]);
        k[12..16].copy_from_slice(&st.uv_xf.map(f));
        k
    }

    /// A slot for a new GPU style: one given back, else the next never used; written now.
    fn gpu_alloc(&mut self, k: [u32; 16], st: &Style) -> Option<StyleId> {
        let slot = match self.gpu_free.pop() {
            Some(s) => s,
            None if self.gpu_next < self.gpu.range().end => {
                self.gpu_next += 1;
                self.gpu_next - 1
            }
            None => return None,
        };
        if self.gpu.write(slot, st).is_err() {
            return None;
        }
        let id = StyleId(slot);
        self.gpu_map.insert(k, id);
        Some(id)
    }

    /// A GPU style held by a visual: counted, and given back when no visual holds it.
    fn gpu_acquire(&mut self, st: Style) -> StyleId {
        let k = Self::gpu_key(&st);
        if let Some(&id) = self.gpu_map.get(&k) {
            if let Some(c) = self.gpu_counts.get_mut(&id.0) {
                c.0 += 1;
            }
            return id;
        }
        match self.gpu_alloc(k, &st) {
            Some(id) => {
                self.gpu_counts.insert(id.0, (1, k));
                id
            }
            None => StyleId(0),
        }
    }

    /// A visual lets go of GPU style `id`.
    fn gpu_release(&mut self, id: StyleId) {
        let Some(c) = self.gpu_counts.get_mut(&id.0) else {
            return;
        };
        c.0 -= 1;
        if c.0 == 0 {
            let (_, k) = self.gpu_counts.remove(&id.0).expect("counted above");
            self.gpu_map.remove(&k);
            self.gpu_retiring.push(id.0);
        }
    }

    /// Whether GPU styles wait for a witness ([`Styles::gpu_witness`]).
    #[inline]
    pub(crate) fn gpu_retiring(&self) -> bool {
        !self.gpu_retiring.is_empty()
    }

    /// Chunk range `old` was replaced, after the GPU styles let go so far stopped being drawn by
    /// anything encoded: once the Stage gives `old` back, no frame draws them.
    pub(crate) fn gpu_witness(&mut self, old: lince_wire::ArenaRange) {
        if !self.gpu_retiring.is_empty() && !old.is_empty() {
            let slots = std::mem::take(&mut self.gpu_retiring);
            self.gpu_waiting.push((old, slots));
        }
    }

    /// A chunk could not be encoded again (no room in the arena): its old prims keep drawing, so
    /// every style still waiting waits for a later witness.
    pub(crate) fn gpu_defer(&mut self) {
        for (_, slots) in self.gpu_waiting.drain(..) {
            self.gpu_retiring.extend(slots);
        }
    }

    /// Chunk range `range` came back through the free ring.
    pub(crate) fn gpu_range_freed(&mut self, range: lince_wire::ArenaRange) {
        if self.gpu_waiting.is_empty() {
            return;
        }
        if let Some(i) = self.gpu_waiting.iter().position(|(r, _)| *r == range) {
            let (_, slots) = self.gpu_waiting.swap_remove(i);
            self.gpu_free.extend(slots);
        }
    }

    /// GPU slots in use by Content (for the measurements): written, minus those given back.
    pub fn gpu_styles_in_use(&self) -> usize {
        (self.gpu_next - self.gpu.range().start.max(slots::STAGE_STYLES)) as usize
            - self.gpu_free.len()
    }

    /// Visual styles interned so far (for the measurements).
    pub fn visual_count(&self) -> usize {
        self.visual.len()
    }

    pub fn intern_text(&mut self, t: TextStyle) -> TextStyleId {
        self.intern_text_in(0, t)
    }

    /// Interns `t` for the rows of an item whose theme is `scope`.
    pub fn intern_text_in(&mut self, scope: u16, t: TextStyle) -> TextStyleId {
        self.intern_text_word(scope as u32, t)
    }

    /// Interns `t` at its authored size whatever the theme's text size (cells sized from it: a
    /// terminal, a code view); its colour follows the theme.
    pub fn intern_text_fixed(&mut self, t: TextStyle) -> TextStyleId {
        self.intern_text_word(FIXED, t)
    }

    fn intern_text_word(&mut self, word: u32, t: TextStyle) -> TextStyleId {
        let k = t.key(word);
        if let Some(&id) = self.text_map.get(&k) {
            return id;
        }
        let id = TextStyleId(self.text.len() as u32);
        self.text
            .push(t.resolved(&self.themes[(word & 0xFFFF) as usize], word & FIXED != 0));
        self.text_src.push((t, word));
        self.text_map.insert(k, id);
        id
    }

    /// `t` as the rows of scope `scope` draw it (what a field keeps by value).
    pub fn resolved_text(&self, scope: u16, t: TextStyle) -> TextStyle {
        t.resolved(&self.themes[scope as usize], false)
    }

    /// Visual `id` as it was authored: with its references to the theme (to change one part of it
    /// and intern it again without losing them).
    pub fn v_src(&self, id: VisualId) -> Visual {
        self.visual_src[id.0 as usize].0
    }

    /// Text style `id` as it was authored.
    pub fn t_src(&self, id: TextStyleId) -> TextStyle {
        self.text_src[id.0 as usize].0
    }

    /// Layout style `id` as it was authored.
    pub fn l_src(&self, id: LayoutStyleId) -> LayoutStyle {
        self.layout_src[id.0 as usize].0
    }

    /// The scope of item `item`'s theme: 0 unless it has one of its own.
    #[inline]
    pub fn scope_of(&self, item: ItemId) -> u16 {
        if self.scopes.is_empty() {
            0
        } else {
            self.scopes.get(&item).copied().unwrap_or(0)
        }
    }

    pub fn theme(&self, scope: u16) -> &Theme {
        &self.themes[scope as usize]
    }

    /// The literal colour `c` stands for in the shared theme (what the encoder asks for a colour
    /// that reached it outside a style: a stroke, a span of a text).
    #[inline]
    pub fn colour(&self, c: u32) -> u32 {
        self.themes[0].colour(c)
    }

    /// The scope of class `class`, if it has items.
    pub(crate) fn class_scope(&self, class: u64) -> Option<u16> {
        self.classes.get(&class).copied()
    }

    /// The scopes of the classes.
    pub(crate) fn class_scopes(&self) -> Vec<(u64, u16)> {
        self.classes.iter().map(|(c, s)| (*c, *s)).collect()
    }

    /// A new scope for class `class` with theme `theme` (a freed one when there is one: its
    /// styles are resolved for the new theme). `None` when every scope is taken.
    pub(crate) fn add_class(&mut self, class: u64, theme: Theme) -> (Option<u16>, Restyle) {
        let (scope, change) = match self.free_scopes.pop() {
            Some(s) => {
                let change = self.set_theme(s, theme);
                (s, change)
            }
            None if self.themes.len() < u16::MAX as usize => {
                self.themes.push(theme);
                self.scope_class.push((0, 0));
                ((self.themes.len() - 1) as u16, Restyle::default())
            }
            None => return (None, Restyle::default()),
        };
        self.scope_class[scope as usize] = (class, 0);
        self.classes.insert(class, scope);
        (Some(scope), change)
    }

    /// Moves item `item` into scope `scope` (0: the shared one); a class left without items gives
    /// its scope back.
    pub(crate) fn move_item(&mut self, item: ItemId, scope: u16) {
        let before = self.scope_of(item);
        if before == scope {
            return;
        }
        if before != 0 {
            self.scopes.remove(&item);
            let (class, users) = &mut self.scope_class[before as usize];
            *users -= 1;
            if *users == 0 {
                let class = *class;
                self.classes.remove(&class);
                self.free_scopes.push(before);
            }
        }
        if scope != 0 {
            self.scopes.insert(item, scope);
            self.scope_class[scope as usize].1 += 1;
        }
    }

    /// How many scopes are in use besides the shared one (for the measurements).
    pub fn class_count(&self) -> usize {
        self.classes.len()
    }

    /// Sets the theme of `scope` and resolves its styles again in place; what changed.
    pub(crate) fn set_theme(&mut self, scope: u16, theme: Theme) -> Restyle {
        let mut change = Restyle::default();
        if self.themes[scope as usize] == theme {
            return change;
        }
        self.themes[scope as usize] = theme;
        let th = self.themes[scope as usize].clone();
        let word = scope as u32;
        for i in 0..self.layout.len() {
            let (src, s) = self.layout_src[i];
            if s == word {
                let r = src.resolved(&th);
                if r != self.layout[i] {
                    self.layout[i] = r;
                    change.layout = true;
                }
            }
        }
        for i in 0..self.visual.len() {
            let (src, s) = self.visual_src[i];
            if s == word {
                let r = src.resolved(&th);
                if r != self.visual[i] {
                    let old = self.visual_gpu[i];
                    self.visual_gpu[i] = self.visual_gpu_styles(&r);
                    self.gpu_release(old.0);
                    self.gpu_release(old.1);
                    change.layout |= r.border != self.visual[i].border;
                    self.visual[i] = r;
                    change.paint = true;
                }
            }
        }
        for i in 0..self.text.len() {
            let (src, s) = self.text_src[i];
            if s & 0xFFFF == word {
                let r = src.resolved(&th, s & FIXED != 0);
                if r != self.text[i] {
                    change.text |= r.size != self.text[i].size;
                    change.paint = true;
                    self.text[i] = r;
                }
            }
        }
        change.paint = true;
        change
    }

    /// The id of layout style `id` for a row of scope `scope`.
    pub(crate) fn rescope_layout(&mut self, id: LayoutStyleId, scope: u16) -> LayoutStyleId {
        let src = self.layout_src[id.0 as usize].0;
        self.intern_layout_in(scope, src)
    }

    pub(crate) fn rescope_visual(&mut self, id: VisualId, scope: u16) -> VisualId {
        let src = self.visual_src[id.0 as usize].0;
        self.intern_visual_in(scope, src)
    }

    pub(crate) fn rescope_text(&mut self, id: TextStyleId, scope: u16) -> TextStyleId {
        let (src, word) = self.text_src[id.0 as usize];
        self.intern_text_word((word & FIXED) | scope as u32, src)
    }

    /// Interns a GPU style; a new one is written into the table before any prim names it.
    /// It stays for the life of the World (a gradient's fade, a stroke's width).
    pub fn gpu_style(&mut self, st: Style) -> StyleId {
        let k = Self::gpu_key(&st);
        if let Some(&id) = self.gpu_map.get(&k) {
            self.gpu_counts.remove(&id.0);
            return id;
        }
        self.gpu_alloc(k, &st).unwrap_or(StyleId(0))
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
