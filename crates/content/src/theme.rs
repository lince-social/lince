use crate::rows::{NodeIdx, dirty};
use crate::style::rgba;
use crate::world::World;
use lince_wire::ItemId;

pub const SLOTS: usize = 64;

pub mod slot {
    pub const SURFACE: u8 = 0;
    pub const PRESSED: u8 = 54;
    pub const FOCUS: u8 = 55;
    pub const INK: u8 = 1;
    pub const ACCENT: u8 = 2;
    pub const WARNING: u8 = 3;
    pub const ERROR: u8 = 4;
    pub const CANVAS_BACKGROUND: u8 = 5;
    pub const CANVAS_GRID: u8 = 6;
    pub const TABLE_GRID: u8 = 7;
    pub const SAND_BACKGROUND: u8 = 9;
    pub const SAND_BORDER: u8 = 10;
    pub const SAND_INK: u8 = 11;
    pub const CLOCK_EVENT: u8 = 13;
    pub const CONNECTIONS: u8 = 19;
    pub const CONNECTION_FILL: u8 = 20;
    pub const ROUNDNESS: u8 = 23;
    pub const BORDER_WIDTH: u8 = 24;
    pub const ICON_SIZE: u8 = 28;
    pub const ICON_PADDING: u8 = 29;
    pub const CONTROL_ROUNDNESS: u8 = 30;
    pub const CONTROL_BORDER: u8 = 31;
    pub const TOOLTIP_WIDTH: u8 = 34;
    pub const TOOLTIP_ROUNDNESS: u8 = 35;
    pub const SPACING: u8 = 25;
    pub const PADDING: u8 = 26;
    pub const FONT_SIZE: u8 = 27;
}

pub const BASE_SPACING: f32 = 8.0;
pub const BASE_PADDING: f32 = 8.0;
pub const BASE_FONT: f32 = 16.0;

pub const fn colour(slot: u8) -> u32 {
    (slot as u32 & 0x3F) + 1
}

pub const fn mixed(a: u8, b: u8, fifteenths: u8) -> u32 {
    colour(a) | ((b as u32 & 0x3F) << 6) | ((fifteenths as u32 & 0xF) << 12)
}

pub const fn faded(reference: u32, alpha: u8) -> u32 {
    (reference & 0xFF00_FFFF) | ((255 - alpha as u32) << 16)
}

#[inline]
pub const fn is_reference(c: u32) -> bool {
    c >> 24 == 0 && c & 0x3F != 0
}

pub const fn length(slot: u8) -> f32 {
    -1.0 - (slot & 0x3F) as f32
}

const SIZE_REF: f32 = -1_000_001.0;

pub const fn size(slot: u8) -> f32 {
    SIZE_REF - (slot & 0x3F) as f32
}

pub const fn size_plus(a: u8, b: u8) -> f32 {
    SIZE_REF - (a & 0x3F) as f32 - 64.0 * ((b & 0x3F) as f32 + 1.0)
}

#[inline]
pub fn is_size_ref(v: f32) -> bool {
    v <= SIZE_REF + 0.5
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub colours: [u32; SLOTS],
    pub numbers: [f32; SLOTS],
}

impl Default for Theme {
    fn default() -> Self {
        let mut t = Theme {
            colours: [0; SLOTS],
            numbers: [0.0; SLOTS],
        };
        const COLOURS: [(u8, [u8; 4]); 37] = [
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
            (40, [37, 71, 109, 255]),
            (41, [40, 67, 57, 255]),
            (42, [173, 180, 198, 255]),
            (43, [76, 75, 85, 255]),
            (44, [245, 185, 74, 255]),
            (45, [75, 236, 184, 255]),
            (46, [30, 30, 33, 255]),
            (47, [43, 43, 48, 255]),
            (48, [25, 25, 28, 255]),
            (49, [65, 65, 72, 255]),
            (50, [40, 40, 45, 255]),
            (51, [30, 30, 33, 255]),
            (52, [43, 43, 48, 255]),
            (53, [56, 56, 63, 255]),
            (54, [73, 73, 80, 255]),
            (55, [167, 175, 255, 255]),
            (56, [182, 182, 190, 255]),
            (57, [145, 206, 174, 255]),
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
            (30, 2.0),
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
    pub fn readable_on(&self, foreground: u32, background: u32) -> u32 {
        self.contrasting(foreground, background, 3.)
    }

    pub fn readable_text_on(&self, foreground: u32, background: u32) -> u32 {
        self.contrasting(foreground, background, 4.5)
    }

    fn contrasting(&self, foreground: u32, background: u32, minimum: f32) -> u32 {
        let fg = self.colour(foreground);
        let bg = self.colour(background);
        if fg >> 24 != 255 || bg >> 24 != 255 {
            return fg;
        }
        let surface = luminance(bg) + 0.05;
        for c in [fg, self.colours[slot::INK as usize]] {
            let l = luminance(c) + 0.05;
            if c >> 24 == 255 && l.max(surface) >= minimum * l.min(surface) {
                return c;
            }
        }
        if surface * surface > 1.05 * 0.05 {
            rgba(0, 0, 0, 255)
        } else {
            rgba(255, 255, 255, 255)
        }
    }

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

    #[inline]
    pub fn length(&self, v: f32) -> f32 {
        if v < 0.0 {
            self.numbers[((-v - 1.0) as usize).min(SLOTS - 1)]
        } else {
            v
        }
    }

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

    pub fn spacing(&self) -> f32 {
        ratio(self.numbers[slot::SPACING as usize], BASE_SPACING)
    }

    pub fn padding(&self) -> f32 {
        ratio(self.numbers[slot::PADDING as usize], BASE_PADDING)
    }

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

fn channels(a: u32, b: u32, f: impl Fn(u32, u32) -> u32) -> u32 {
    let mut out = 0;
    for shift in [0, 8, 16, 24] {
        out |= (f((a >> shift) & 0xFF, (b >> shift) & 0xFF) & 0xFF) << shift;
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Restyle {
    pub paint: bool,
    pub layout: bool,
    pub text: bool,
}

impl Restyle {
    pub fn any(self) -> bool {
        self.paint || self.layout || self.text
    }
}

impl World {
    pub fn set_theme(&mut self, theme: Theme) {
        self.set_themes(theme, &[]);
    }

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

    pub fn theme(&self) -> &Theme {
        self.styles.theme(0)
    }

    pub fn theme_of(&self, item: ItemId) -> &Theme {
        self.styles.theme(self.styles.scope_of(item))
    }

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

    pub fn inherit_item_theme(&mut self, item: ItemId, owner: ItemId) {
        self.apply_item_scope(item, self.styles.scope_of(owner));
    }

    fn apply_item_scope(&mut self, item: ItemId, scope: u16) {
        if self.styles.scope_of(item) != scope {
            self.styles.move_item(item, scope);
            self.rescope(item, scope);
            if self.items.get(&item).is_some_and(|it| it.is_live()) {
                self.notify_theme_changed();
            }
        }
    }

    pub fn theme_classes(&self) -> Vec<(u64, u16)> {
        self.styles.class_scopes()
    }

    pub(crate) fn forget_item_theme(&mut self, item: ItemId) {
        if self.styles.scope_of(item) != 0 {
            self.styles.move_item(item, 0);
        }
    }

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

    pub fn theme_number(&mut self, slot: u8) -> f32 {
        self.track_theme();
        self.styles.theme(0).numbers[(slot as usize).min(SLOTS - 1)]
    }

    pub fn theme_colour(&mut self, c: u32) -> u32 {
        self.track_theme();
        self.styles.theme(0).colour(c)
    }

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
