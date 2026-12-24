//! The theme as Content holds it: a table of colours and a table of numbers, by slot.
//!
//! A colour in a style is either a literal (premultiplied, [`crate::style::rgba`]) or a
//! **reference** to a slot ([`colour`], [`mixed`], [`faded`]): a constant, usable wherever a
//! literal is. A reference is resolved when the style is interned, and the style tables keep both
//! the authored style and the resolved one. A change of theme ([`World::set_theme`]) resolves the
//! tables again in place and draws again what is on screen: no tree is rebuilt, every row keeps its
//! style id. At rest nothing runs: reading a style reads the resolved table, as before.
//!
//! The theme's sizes are applied the same way: every authored gap, padding and text size is
//! multiplied by the theme's ratio ([`Theme::spacing`], [`Theme::padding`], [`Theme::font`]; 1 for
//! the default theme), and a radius or border thickness may name a slot ([`length`]).
//!
//! **The inheritance** (this item, item type, all items, theme) is resolved by whoever makes the
//! tables (the shared controls' `theme` module, from the product's tokens). Content holds one
//! table for every item ([`World::set_theme`]) and one for each item that has values of its own
//! ([`World::set_item_theme`]: the item's rows take styles resolved against its table).
//!
//! Content knows the slots its own defaults use ([`slot`]); the others are the caller's.

use crate::rows::{NodeIdx, dirty};
use crate::style::rgba;
use crate::world::World;
use lince_wire::ItemId;

/// Slots in a theme.
pub const SLOTS: usize = 64;

/// The slots Content's own defaults name, and the ones its tables apply to every style. Their
/// order is the product's token order (`lince_presentation_models::tokens::Token`).
pub mod slot {
    /// A panel's background.
    pub const SURFACE: u8 = 0;
    /// Text and icons.
    pub const INK: u8 = 1;
    /// Accent and focus.
    pub const ACCENT: u8 = 2;
    pub const WARNING: u8 = 3;
    pub const ERROR: u8 = 4;
    pub const CANVAS_BACKGROUND: u8 = 5;
    pub const CANVAS_GRID: u8 = 6;
    pub const TABLE_GRID: u8 = 7;
    pub const SAND_BACKGROUND: u8 = 9;
    pub const SAND_BORDER: u8 = 10;
    pub const SAND_INK: u8 = 11;
    pub const CONNECTIONS: u8 = 19;
    pub const CONNECTION_FILL: u8 = 20;
    /// "Sand roundness" and "Sand border thickness".
    pub const ROUNDNESS: u8 = 23;
    pub const BORDER_WIDTH: u8 = 24;
    pub const ICON_SIZE: u8 = 28;
    pub const ICON_PADDING: u8 = 29;
    /// "Button roundness" and "Control border thickness".
    pub const CONTROL_ROUNDNESS: u8 = 30;
    pub const CONTROL_BORDER: u8 = 31;
    pub const TOOLTIP_WIDTH: u8 = 34;
    pub const TOOLTIP_ROUNDNESS: u8 = 35;
    /// Gaps: the ratio to [`super::BASE_SPACING`] multiplies every authored gap.
    pub const SPACING: u8 = 25;
    /// Padding: the ratio to [`super::BASE_PADDING`] multiplies every authored padding.
    pub const PADDING: u8 = 26;
    /// Text size: the ratio to [`super::BASE_FONT`] multiplies every authored text size.
    pub const FONT_SIZE: u8 = 27;
}

/// The values of the size slots at which authored sizes are drawn as written.
pub const BASE_SPACING: f32 = 8.0;
pub const BASE_PADDING: f32 = 8.0;
pub const BASE_FONT: f32 = 16.0;

/// A reference to slot `slot`'s colour, usable wherever a colour literal is.
///
/// A reference has an alpha byte of 0 and a low part that is not 0, which no premultiplied literal
/// has (a transparent literal is 0).
pub const fn colour(slot: u8) -> u32 {
    (slot as u32 & 0x3F) + 1
}

/// Slot `a`'s colour moved `fifteenths`/15 of the way to slot `b`'s.
pub const fn mixed(a: u8, b: u8, fifteenths: u8) -> u32 {
    colour(a) | ((b as u32 & 0x3F) << 6) | ((fifteenths as u32 & 0xF) << 12)
}

/// Reference `reference` at opacity `alpha` (of 255).
pub const fn faded(reference: u32, alpha: u8) -> u32 {
    (reference & 0xFF00_FFFF) | ((255 - alpha as u32) << 16)
}

/// Whether `c` is a reference, not a literal.
#[inline]
pub const fn is_reference(c: u32) -> bool {
    c >> 24 == 0 && c & 0x3F != 0
}

/// A reference to slot `slot`'s number, usable as a [`crate::style::Visual`]'s radius or border
/// thickness (a negative length, which no authored one is).
pub const fn length(slot: u8) -> f32 {
    -1.0 - (slot & 0x3F) as f32
}

/// The first value of a size reference ([`size`], [`size_plus`]): far below any size a component
/// computes, so a negative size that came out of arithmetic is never taken for one.
const SIZE_REF: f32 = -1_000_001.0;

/// A reference to slot `slot`'s number, usable as a [`crate::style::LayoutStyle`]'s fixed size
/// (`Sizing::Fixed(size(..))`) or padding: the slot's value as it is, not scaled by the theme's
/// padding ratio (an icon's size and padding, the old `IconSize` and `IconPadding`).
pub const fn size(slot: u8) -> f32 {
    SIZE_REF - (slot & 0x3F) as f32
}

/// The sum of slots `a`'s and `b`'s numbers, as [`size`] (an icon button's padding: the icon
/// padding and the control's border).
pub const fn size_plus(a: u8, b: u8) -> f32 {
    SIZE_REF - (a & 0x3F) as f32 - 64.0 * ((b & 0x3F) as f32 + 1.0)
}

/// Whether `v` is a size reference.
#[inline]
pub fn is_size_ref(v: f32) -> bool {
    v <= SIZE_REF + 0.5
}

/// The theme's tables.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// Premultiplied colours.
    pub colours: [u32; SLOTS],
    /// Numbers: lengths in logical px, percentages.
    pub numbers: [f32; SLOTS],
}

impl Default for Theme {
    /// The product's dark theme ("Lince Dark"), so that a World nobody gave a theme draws as the
    /// product does. The shared controls check these values against the product's tokens.
    fn default() -> Self {
        let mut t = Theme {
            colours: [0; SLOTS],
            numbers: [0.0; SLOTS],
        };
        const COLOURS: [(u8, [u8; 4]); 19] = [
            (0, [18, 18, 20, 255]),
            (1, [248, 250, 252, 255]),
            (2, [99, 102, 241, 255]),
            (3, [250, 204, 21, 255]),
            (4, [248, 113, 113, 255]),
            (5, [18, 18, 20, 255]),
            (6, [44, 44, 49, 255]),
            (7, [65, 65, 72, 255]),
            (9, [18, 18, 20, 255]),
            (10, [99, 102, 241, 255]),
            (11, [248, 250, 252, 255]),
            (12, [48, 73, 86, 255]),
            (13, [131, 201, 183, 255]),
            (14, [180, 166, 238, 255]),
            (15, [237, 198, 138, 255]),
            (16, [146, 168, 179, 255]),
            (19, [77, 217, 230, 255]),
            (20, [77, 217, 230, 31]),
            (36, [148, 148, 156, 255]),
        ];
        const NUMBERS: [(u8, f32); 21] = [
            (8, 100.0),
            (17, 4.0),
            (18, 8.0),
            (21, 248.0),
            (22, 184.0),
            (23, 0.0),
            (24, 0.0),
            (25, 8.0),
            (26, 8.0),
            (27, 16.0),
            (28, 24.0),
            (29, 7.0),
            (30, 0.0),
            (31, 1.0),
            (32, 420.0),
            (33, 720.0),
            (34, 280.0),
            (35, 4.0),
            (37, 0.0),
            (38, 32.0),
            (39, 1.0),
        ];
        for (s, [r, g, b, a]) in COLOURS {
            t.colours[s as usize] = rgba(r, g, b, a);
        }
        for (s, v) in NUMBERS {
            t.numbers[s as usize] = v;
        }
        t
    }
}

/// Relative luminance of an opaque sRGB colour. Resolve the transfer
/// function once for each possible channel, never per glyph.
fn luminance(c: u32) -> f32 {
    static LINEAR: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let table = LINEAR.get_or_init(|| {
        std::array::from_fn(|i| {
            let x = i as f32 / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let [r, g, b, _] = c.to_le_bytes();
    table[r as usize] * 0.2126 + table[g as usize] * 0.7152 + table[b as usize] * 0.0722
}

impl Theme {
    /// Preserve readable authored colours, including accents. For a known
    /// solid control surface first fall back to the item's text, then to the
    /// higher contrast neutral. Translucent artwork needs its own compositing.
    pub fn readable_on(&self, foreground: u32, background: u32) -> u32 {
        let fg = self.colour(foreground);
        let bg = self.colour(background);
        if fg >> 24 != 255 || bg >> 24 != 255 {
            return fg;
        }
        let surface = luminance(bg) + 0.05;
        for c in [fg, self.colours[slot::INK as usize]] {
            let l = luminance(c) + 0.05;
            if c >> 24 == 255 && l.max(surface) >= 3. * l.min(surface) {
                return c;
            }
        }
        if surface * surface > 1.05 * 0.05 {
            rgba(0, 0, 0, 255)
        } else {
            rgba(255, 255, 255, 255)
        }
    }

    /// The colour `c` stands for: itself when it is a literal.
    #[inline]
    pub fn colour(&self, c: u32) -> u32 {
        if is_reference(c) {
            self.referenced(c)
        } else {
            c
        }
    }

    #[cold]
    fn referenced(&self, c: u32) -> u32 {
        let mut out = self.colours[(c & 0x3F) as usize - 1];
        let mix = (c >> 12) & 0xF;
        if mix != 0 {
            let to = self.colours[((c >> 6) & 0x3F) as usize];
            out = channels(out, to, |a, b| (a * (15 - mix) + b * mix + 7) / 15);
        }
        let alpha = 255 - ((c >> 16) & 0xFF);
        if alpha != 255 {
            out = channels(out, 0, |a, _| (a * alpha + 127) / 255);
        }
        out
    }

    /// The length `v` stands for: itself when it is not a reference ([`length`]).
    #[inline]
    pub fn length(&self, v: f32) -> f32 {
        if v < 0.0 {
            self.numbers[((-v - 1.0) as usize).min(SLOTS - 1)]
        } else {
            v
        }
    }

    /// The size `v` stands for ([`size`], [`size_plus`]): itself when it is not a reference.
    #[inline]
    pub fn size(&self, v: f32) -> f32 {
        if !is_size_ref(v) {
            return v;
        }
        let x = (SIZE_REF - v).round() as usize;
        let (a, b) = (x % 64, x / 64);
        self.numbers[a]
            + if b > 0 {
                self.numbers[(b - 1).min(SLOTS - 1)]
            } else {
                0.0
            }
    }

    /// What every authored gap is multiplied by.
    pub fn spacing(&self) -> f32 {
        ratio(self.numbers[slot::SPACING as usize], BASE_SPACING)
    }

    /// What every authored padding is multiplied by.
    pub fn padding(&self) -> f32 {
        ratio(self.numbers[slot::PADDING as usize], BASE_PADDING)
    }

    /// What every authored text size is multiplied by.
    pub fn font(&self) -> f32 {
        let r = ratio(self.numbers[slot::FONT_SIZE as usize], BASE_FONT);
        if r > 0.0 { r } else { 1.0 }
    }
}

fn ratio(v: f32, base: f32) -> f32 {
    if v.is_finite() && v >= 0.0 {
        v / base
    } else {
        1.0
    }
}

/// Applies `f` to each of the four channels of `a` and `b`.
fn channels(a: u32, b: u32, f: impl Fn(u32, u32) -> u32) -> u32 {
    let mut out = 0;
    for shift in [0, 8, 16, 24] {
        out |= (f((a >> shift) & 0xFF, (b >> shift) & 0xFF) & 0xFF) << shift;
    }
    out
}

/// What a change of theme changed in the style tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Restyle {
    /// A colour, a radius or a border: what is on screen is drawn again.
    pub paint: bool,
    /// A gap or a padding: laid out again.
    pub layout: bool,
    /// A text size: shaped again.
    pub text: bool,
}

impl Restyle {
    pub fn any(self) -> bool {
        self.paint || self.layout || self.text
    }
}

impl World {
    /// The theme of every item that has none of its own. What is on screen takes it in this turn:
    /// the style tables are resolved again in place and the rows drawn again (laid out again only
    /// if a size changed); nothing is rebuilt. An equal theme changes nothing.
    pub fn set_theme(&mut self, theme: Theme) {
        self.set_themes(theme, &[]);
    }

    /// The shared theme and the themes of the classes named (a class no item is in is skipped),
    /// in one pass: every style table is resolved again in place, and the rows of the scopes that
    /// changed are drawn again in one walk over the rows (laid out again only if a size changed).
    /// What a change of the colour scheme or of all items' values does.
    pub fn set_themes(&mut self, shared: Theme, classes: &[(u64, Theme)]) {
        let mut changes: Vec<(u16, Restyle)> = Vec::with_capacity(classes.len() + 1);
        changes.push((0, self.styles.set_theme(0, shared)));
        for (class, theme) in classes {
            if let Some(s) = self.styles.class_scope(*class) {
                changes.push((s, self.styles.set_theme(s, theme.clone())));
            }
        }
        self.restyle_scopes(&changes);
    }

    /// The theme every item without its own takes (not tracked).
    pub fn theme(&self) -> &Theme {
        self.styles.theme(0)
    }

    /// The theme item `item`'s rows take (not tracked).
    pub fn theme_of(&self, item: ItemId) -> &Theme {
        self.styles.theme(self.styles.scope_of(item))
    }

    /// Puts item `item` in class `class`, whose theme is `theme` (its type's and its own values
    /// over all items' and the theme's, resolved by the caller), or back in the shared theme
    /// (`None`). Items of one class share one scope, so their styles are interned and resolved
    /// once however many items there are; `class` is the caller's name for what decides the theme
    /// (an item's type and own values), and `theme` replaces the class's theme for all its items.
    /// The item's rows take styles resolved against it, those already built too.
    pub fn set_item_theme(&mut self, item: ItemId, class: Option<(u64, Theme)>) {
        let scope = match class {
            Some((class, theme)) => match self.styles.class_scope(class) {
                Some(s) => {
                    let change = self.styles.set_theme(s, theme);
                    self.restyle_scopes(&[(s, change)]);
                    s
                }
                None => match self.styles.add_class(class, theme) {
                    (Some(s), change) => {
                        self.restyle_scopes(&[(s, change)]);
                        s
                    }
                    (None, _) => 0,
                },
            },
            None => 0,
        };
        self.apply_item_scope(item, scope);
    }

    /// Give a transient item the same live styles as its owner. Both use the
    /// same class until the popup closes, including any local overrides.
    pub fn inherit_item_theme(&mut self, item: ItemId, owner: ItemId) {
        self.apply_item_scope(item, self.styles.scope_of(owner));
    }

    fn apply_item_scope(&mut self, item: ItemId, scope: u16) {
        if self.styles.scope_of(item) != scope {
            self.styles.move_item(item, scope);
            self.rescope(item, scope);
            // A live item can switch between two existing tables without
            // changing either table. Computed dimensions still need a refresh.
            if self.items.get(&item).is_some_and(|it| it.is_live()) {
                self.notify_theme_changed();
            }
        }
    }

    /// The classes with items, and their scopes (not tracked).
    pub fn theme_classes(&self) -> Vec<(u64, u16)> {
        self.styles.class_scopes()
    }

    /// A removed item's theme goes with it.
    pub(crate) fn forget_item_theme(&mut self, item: ItemId) {
        if self.styles.scope_of(item) != 0 {
            self.styles.move_item(item, 0);
        }
    }

    /// Makes the running computation follow the theme: it runs again when a theme changes (for
    /// what a style cannot hold: a size a component computes with, a colour it hands to something that
    /// is not a style).
    pub fn track_theme(&mut self) {
        use crate::reactive::RtExt;
        let s = match self.styles.theme_sig {
            Some(s) => s,
            None => {
                let root = self.rt.root();
                let s = self.within(root, |w| w.signal(0u32));
                self.styles.theme_sig = Some(s);
                s
            }
        };
        let _ = self.get(s);
    }

    /// Slot `slot`'s number in the shared theme (tracked).
    pub fn theme_number(&mut self, slot: u8) -> f32 {
        self.track_theme();
        self.styles.theme(0).numbers[(slot as usize).min(SLOTS - 1)]
    }

    /// The literal colour `c` stands for in the shared theme (tracked).
    pub fn theme_colour(&mut self, c: u32) -> u32 {
        self.track_theme();
        self.styles.theme(0).colour(c)
    }

    /// Moves every row of `item` to styles resolved in `scope`: a walk of the item's own rows
    /// (from its root), not of the World's.
    fn rescope(&mut self, item: ItemId, scope: u16) {
        let mut nodes: Vec<NodeIdx> = Vec::new();
        match self.items.get(&item).map(|it| it.root) {
            Some(root) if root == crate::rows::NIL || !self.rows.is_live(root) => return,
            Some(root) => {
                let mut stack = vec![root];
                while let Some(n) = stack.pop() {
                    if !self.rows.is_live(n) || self.rows.item[n as usize] != item {
                        continue;
                    }
                    nodes.push(n);
                    stack.extend(self.rows.children(n));
                }
            }
            None => nodes.extend(
                (0..self.rows.len() as NodeIdx)
                    .filter(|&n| self.rows.is_live(n) && self.rows.item[n as usize] == item),
            ),
        }
        for &n in &nodes {
            let i = n as usize;
            self.rows.lstyle[i] = self.styles.rescope_layout(self.rows.lstyle[i], scope);
            self.rows.vstyle[i] = self.styles.rescope_visual(self.rows.vstyle[i], scope);
            if let Some(td) = self.rows.text.get_mut(&n) {
                td.style = self.styles.rescope_text(td.style, scope);
            }
        }
        let all = Restyle {
            paint: true,
            layout: true,
            text: true,
        };
        for &n in &nodes {
            self.restyle_row(n, all);
        }
        self.restyle_fields(&[(scope, all)], Some(item));
    }

    /// What changes of the themes of some scopes changed reaches the rows that take them, in one
    /// walk over the rows.
    fn restyle_scopes(&mut self, changes: &[(u16, Restyle)]) {
        if !changes.iter().any(|(_, c)| c.any()) {
            return;
        }
        let only_shared = changes.iter().all(|(s, c)| *s == 0 || !c.any());
        for n in 0..self.rows.len() as NodeIdx {
            if !self.rows.is_live(n) {
                continue;
            }
            let scope = self.styles.scope_of(self.rows.item[n as usize]);
            let change = if only_shared {
                if scope != 0 { continue } else { changes[0].1 }
            } else {
                match changes.iter().find(|(s, _)| *s == scope) {
                    Some((_, c)) if c.any() => *c,
                    _ => continue,
                }
            };
            self.restyle_row(n, change);
        }
        self.restyle_fields(changes, None);
        let changed: Vec<u16> = changes
            .iter()
            .filter(|(_, c)| c.any())
            .map(|(s, _)| *s)
            .collect();
        let summaries: Vec<ItemId> = self
            .items
            .iter()
            .filter(|(id, it)| {
                it.summary.is_some() && changed.contains(&self.styles.scope_of(**id))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in summaries {
            if let Some(it) = self.items.get_mut(&id) {
                it.summary_dirty = true;
            }
            self.items_dirty.insert(id);
        }
        self.notify_theme_changed();
    }

    fn notify_theme_changed(&mut self) {
        if let Some(s) = self.styles.theme_sig {
            use crate::reactive::RtExt;
            let generation = self.peek(s).unwrap_or(0);
            self.set(s, generation.wrapping_add(1));
        }
    }

    /// Row `n` is drawn again, and laid out again if a size changed.
    fn restyle_row(&mut self, n: NodeIdx, change: Restyle) {
        let item = self.rows.item[n as usize];
        self.paint_dirty.insert(self.rows.boundary[n as usize]);
        if self.owners.contains_key(&n) {
            self.paint_dirty.insert(n);
        }
        if change.layout || change.text {
            if change.text
                && let Some(td) = self.rows.text.get_mut(&n)
            {
                td.layout = None;
            }
            self.rows
                .mark(n, dirty::MEASURE | dirty::PLACE | dirty::HIT);
            self.layout_dirty.insert(item);
            self.hit_dirty.insert(item);
        }
    }

    /// Fields hold their text style by value: those of the scopes changed (or of item `only`)
    /// take theirs again.
    fn restyle_fields(&mut self, changes: &[(u16, Restyle)], only: Option<ItemId>) {
        if self.fields.is_empty() {
            return;
        }
        let fields: Vec<NodeIdx> = self
            .fields
            .keys()
            .copied()
            .filter(|&n| self.rows.is_live(n))
            .collect();
        for n in fields {
            let item = self.rows.item[n as usize];
            if only.is_some_and(|o| o != item) {
                continue;
            }
            if only.is_none() {
                let scope = self.styles.scope_of(item);
                if !changes.iter().any(|(s, c)| *s == scope && c.any()) {
                    continue;
                }
            }
            let Some(authored) = self.styles.field_src.get(&n).copied() else {
                continue;
            };
            let style = self
                .styles
                .resolved_text(self.styles.scope_of(item), authored);
            let rows = {
                let World { fields, text, .. } = &mut *self;
                let Some(fs) = fields.get_mut(&n) else {
                    continue;
                };
                if fs.field.style == style {
                    continue;
                }
                fs.field.set_style(text, style);
                if fs.rows.is_none() {
                    let _ = fs.field.area_mut().take_changes();
                }
                fs.rows.is_some()
            };
            if rows {
                crate::field_rows::sync(self, n);
            } else {
                self.rows.mark(n, dirty::MEASURE);
                self.layout_dirty.insert(item);
                self.paint_dirty.insert(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{LayoutStyle, TextStyle, Visual};

    #[test]
    fn a_reference_is_never_a_literal_and_resolves_to_its_slot() {
        let t = Theme::default();
        for s in 0..63u8 {
            assert!(is_reference(colour(s)));
            assert!(is_reference(mixed(s, 62, 15)));
            assert!(is_reference(faded(colour(s), 0)));
        }
        assert!(!is_reference(0));
        assert!(!is_reference(rgba(1, 2, 3, 1)));
        assert_eq!(t.colour(colour(slot::INK)), rgba(248, 250, 252, 255));
        assert_eq!(
            t.colour(mixed(slot::INK, slot::SURFACE, 0)),
            t.colour(colour(slot::INK))
        );
        assert_eq!(
            t.colour(mixed(slot::INK, slot::SURFACE, 15)),
            t.colour(colour(slot::SURFACE))
        );
        assert_eq!(t.colour(faded(colour(slot::INK), 0)), 0);
        assert_eq!(
            t.colour(faded(colour(slot::SURFACE), 255)),
            rgba(18, 18, 20, 255)
        );
        assert_eq!(t.colour(0xFF11_2233), 0xFF11_2233);
        assert_eq!(t.length(length(31)), 1.0);
        assert_eq!(t.length(6.0), 6.0);
    }

    #[test]
    fn a_change_of_theme_restyles_rows_in_place() {
        let mut w = crate::world::tests::world();
        let root = w.rows.alloc(
            crate::rows::NodeKind::Box,
            1,
            Default::default(),
            Default::default(),
        );
        let boxed = w.node(
            root,
            crate::rows::NodeKind::Box,
            LayoutStyle::column().pad(8.0).gap(4.0),
            Visual {
                fill: colour(slot::SURFACE),
                border_colour: colour(slot::ACCENT),
                border: 1.0,
                radius: length(30),
                shadow: None,
            },
        );
        let label = w.label(
            boxed,
            LayoutStyle::default(),
            TextStyle {
                face: 0,
                size: 14.0,
                line_height: 1.3,
                colour: colour(slot::INK),
            },
            "a",
        );
        let (vid, lid, tid) = (
            w.rows.vstyle[boxed as usize],
            w.rows.lstyle[boxed as usize],
            w.rows.text_style(label).expect("a text"),
        );
        assert_eq!(w.styles.v(vid).fill, rgba(18, 18, 20, 255));
        assert_eq!(w.styles.t(tid).colour, rgba(248, 250, 252, 255));
        let mut light = Theme::default();
        light.colours[slot::SURFACE as usize] = rgba(248, 250, 252, 255);
        light.colours[slot::INK as usize] = rgba(18, 18, 20, 255);
        light.numbers[slot::PADDING as usize] = 16.0;
        light.numbers[slot::FONT_SIZE as usize] = 32.0;
        light.numbers[30] = 9.0;
        w.set_theme(light.clone());
        assert_eq!(
            (
                w.rows.vstyle[boxed as usize],
                w.rows.lstyle[boxed as usize],
                w.rows.text_style(label)
            ),
            (vid, lid, Some(tid))
        );
        assert_eq!(w.styles.v(vid).fill, rgba(248, 250, 252, 255));
        assert_eq!(w.styles.v(vid).radius, 9.0);
        assert_eq!(w.styles.l(lid).padding, [16.0; 4]);
        assert_eq!(w.styles.l(lid).gap, [4.0, 4.0]);
        assert_eq!(w.styles.t(tid).size, 28.0);
        assert_eq!(w.styles.t(tid).colour, rgba(18, 18, 20, 255));
        let mut own = light;
        own.colours[slot::SURFACE as usize] = rgba(1, 2, 3, 255);
        w.set_item_theme(1, Some((7, own)));
        assert_ne!(w.rows.vstyle[boxed as usize], vid);
        assert_eq!(
            w.styles.v(w.rows.vstyle[boxed as usize]).fill,
            rgba(1, 2, 3, 255)
        );
        assert_eq!(w.styles.v(vid).fill, rgba(248, 250, 252, 255));
        w.set_item_theme(1, None);
        assert_eq!(w.rows.vstyle[boxed as usize], vid);
    }
}
