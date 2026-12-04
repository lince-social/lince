//! The theme: the product's tokens (`lince_presentation_models::tokens`, used as they are) turned
//! into the tables Content resolves styles against (`lince_content::theme`), and the one value a
//! World has of them.
//!
//! **What a component uses.**
//! - A colour: [`token`] (or [`mixed`], [`faded`]) in place of a literal, anywhere a colour goes
//!   into a style: `Visual { fill: theme::token(Token::SandBackground), .. }`. It is a constant.
//!   The shared look's colours ([`crate::look::INK`] and the others) are such references already.
//!   A change of theme restyles what is on screen in place; nothing is rebuilt.
//! - A radius or a border thickness: [`length`] in a `Visual`.
//! - A number a component computes with (a width, a size it places something by): [`number`] inside a
//!   computation, which runs again when the theme changes. [`literal`] likewise gives the literal
//!   colour of a reference, for what is not a style (a colour handed to the Stage).
//! - Gaps, padding and text sizes need nothing: Content multiplies every authored one by the
//!   theme's ratio (`Spacing` / 8, `Padding` / 8, `Text size` / 16).
//!
//! **The inheritance** is the tokens' own (`ThemeSettings::resolve`): this item, its type, all
//! items, the theme. [`Themes::set`] gives Content the table of every item, and
//! [`Themes::set_item`] the table of an item that has a type or values of its own (only when it
//! differs from the shared one).
//!
//! **Who owns the value.** [`Themes`] is a World extension ([`themes`]): the Program sets it at
//! start from what it saved, the Customization page changes it, and the Program saves what
//! [`Themes::take_unsaved`] reports at the end of a turn.

use lince_content::reactive::{RtExt, Signal};
use lince_content::style::rgba;
use lince_content::theme::Theme;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub use lince_presentation_models::tokens::document::ThemeDocument;
pub use lince_presentation_models::tokens::{
    ColorScheme, SandStyleKind, TOKENS, ThemeSettings, Token, TokenDefinition, TokenOverrides,
    TokenValue,
};

const _: () = {
    use lince_content::theme::slot;
    assert!(
        Token::Surface as u8 == slot::SURFACE
            && Token::Ink as u8 == slot::INK
            && Token::Accent as u8 == slot::ACCENT
    );
    assert!(Token::Warning as u8 == slot::WARNING && Token::Error as u8 == slot::ERROR);
    assert!(
        Token::SandBackground as u8 == slot::SAND_BACKGROUND
            && Token::SandBorder as u8 == slot::SAND_BORDER
            && Token::SandInk as u8 == slot::SAND_INK
    );
    assert!(
        Token::Spacing as u8 == slot::SPACING
            && Token::Padding as u8 == slot::PADDING
            && Token::FontSize as u8 == slot::FONT_SIZE
    );
    assert!(
        Token::CanvasBackground as u8 == slot::CANVAS_BACKGROUND
            && Token::CanvasGrid as u8 == slot::CANVAS_GRID
            && Token::TableGrid as u8 == slot::TABLE_GRID
    );
    assert!(
        Token::Connections as u8 == slot::CONNECTIONS
            && Token::ConnectionFill as u8 == slot::CONNECTION_FILL
    );
    assert!(
        Token::Roundness as u8 == slot::ROUNDNESS && Token::BorderWidth as u8 == slot::BORDER_WIDTH
    );
    assert!(
        Token::IconSize as u8 == slot::ICON_SIZE && Token::IconPadding as u8 == slot::ICON_PADDING
    );
    assert!(
        Token::ControlRoundness as u8 == slot::CONTROL_ROUNDNESS
            && Token::ControlBorder as u8 == slot::CONTROL_BORDER
    );
    assert!(
        Token::TooltipWidth as u8 == slot::TOOLTIP_WIDTH
            && Token::TooltipRoundness as u8 == slot::TOOLTIP_ROUNDNESS
    );
    assert!(Token::GridThickness as usize + 1 < lince_content::theme::SLOTS);
};

/// A reference to colour token `t`, usable wherever a colour literal is.
pub const fn token(t: Token) -> u32 {
    lince_content::theme::colour(t as u8)
}

/// Token `a`'s colour moved `fifteenths`/15 of the way to token `b`'s.
pub const fn mixed(a: Token, b: Token, fifteenths: u8) -> u32 {
    lince_content::theme::mixed(a as u8, b as u8, fifteenths)
}

/// Reference `reference` at opacity `alpha` (of 255).
pub const fn faded(reference: u32, alpha: u8) -> u32 {
    lince_content::theme::faded(reference, alpha)
}

/// A reference to number token `t`, usable as a `Visual`'s radius or border thickness.
pub const fn length(t: Token) -> f32 {
    lince_content::theme::length(t as u8)
}

/// A reference to number token `t`, usable as a fixed size (`Sizing::Fixed(size(..))`) or a
/// padding in a `LayoutStyle`: the token's value as it is, not scaled by the theme's padding
/// ratio (an icon's "Icon size", "Icon padding").
pub const fn size(t: Token) -> f32 {
    lince_content::theme::size(t as u8)
}

/// The sum of number tokens `a` and `b`, as [`size`] (an icon button's padding: "Icon padding"
/// and "Control border thickness").
pub const fn size_plus(a: Token, b: Token) -> f32 {
    lince_content::theme::size_plus(a as u8, b as u8)
}

/// Number token `t` in the shared theme. A tracked read: the computation it is read in runs again
/// when the theme changes.
pub fn number(w: &mut World, t: Token) -> f32 {
    w.theme_number(t as u8)
}

/// The literal colour reference `c` stands for in the shared theme (tracked, as [`number`]).
pub fn literal(w: &mut World, c: u32) -> u32 {
    w.theme_colour(c)
}

/// Content's tables for an item of type `kind` with its own values `own`: every token resolved
/// through the inheritance.
///
/// In a Sand or a Castle (`kind` given) the "Interface text and icons" slot holds the item's
/// "Sand text": the old interface drew every text inside a canvas item that had a Sand type in its
/// Sand text (`token_style::presentation::text_token`), so text written in [`crate::look::INK`]
/// takes it there and the interface's own text elsewhere.
pub fn table(settings: &ThemeSettings, kind: Option<SandStyleKind>, own: &TokenOverrides) -> Theme {
    let mut t = Theme {
        colours: [0; lince_content::theme::SLOTS],
        numbers: [0.0; lince_content::theme::SLOTS],
    };
    for d in TOKENS {
        let slot = d.token as usize;
        match settings.resolve(d.token, kind, own).0 {
            TokenValue::Color([r, g, b, a]) => t.colours[slot] = rgba(r, g, b, a),
            TokenValue::Number(v) => t.numbers[slot] = v,
        }
    }
    if kind.is_some() {
        t.colours[Token::Ink as usize] = t.colours[Token::SandInk as usize];
    }
    t
}

/// The code editor's syntax colours: one colour per kind of word. The old IDE had no tokens for
/// them (`ide/highlight.rs` at `51684cbe`: data colours, the same in every theme); it took
/// [`SYNTAX_DARK`] or [`SYNTAX_LIGHT`] by the text's colour ([`syntax`]). Kept with the theme's
/// data so a theme can carry its own sets later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxColours {
    pub keyword: u32,
    pub string: u32,
    pub number: u32,
    pub comment: u32,
}

/// The old IDE's set for a dark background (sRGB 0.55/0.72/1.0, 0.62/0.82/0.55, 0.93/0.70/0.49,
/// 0.57/0.64/0.57).
pub const SYNTAX_DARK: SyntaxColours = SyntaxColours {
    keyword: rgba(140, 184, 255, 255),
    string: rgba(158, 209, 140, 255),
    number: rgba(237, 179, 125, 255),
    comment: rgba(145, 163, 145, 255),
};
/// The old IDE's set for a light background (0.18/0.25/0.67, 0.20/0.42/0.20, 0.57/0.25/0.10,
/// 0.40/0.45/0.40).
pub const SYNTAX_LIGHT: SyntaxColours = SyntaxColours {
    keyword: rgba(46, 64, 171, 255),
    string: rgba(51, 107, 51, 255),
    number: rgba(145, 64, 26, 255),
    comment: rgba(102, 115, 102, 255),
};

/// Whether text in `ink` (a literal colour, sRGB in its low three bytes, as [`literal`] gives the
/// Ink) sits on a light background, as the old IDE decided: its linear r + g + b is below 1.
pub fn light_background(ink: u32) -> bool {
    let linear = |c: u32| {
        let s = f32::from((c & 0xff) as u8) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    linear(ink) + linear(ink >> 8) + linear(ink >> 16) < 1.0
}

/// The syntax colours for text in `ink` (a literal colour): the light set on a light background.
pub fn syntax(ink: u32) -> &'static SyntaxColours {
    if light_background(ink) {
        &SYNTAX_LIGHT
    } else {
        &SYNTAX_DARK
    }
}

/// An item's part in the inheritance: its type and its own values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemStyle {
    pub kind: Option<SandStyleKind>,
    pub own: TokenOverrides,
}

/// The theme of a World: the settings (colour scheme, all items' values, each type's) and each
/// styled item's part.
pub struct Themes {
    settings: RefCell<ThemeSettings>,
    items: RefCell<FxHashMap<ItemId, ItemStyle>>,
    /// Marked at every change of the settings or of an item's part (the Customization page reads
    /// through it).
    changed: Signal<u32>,
    /// The item styles met so far; class `i + 1` is style `i` ([`Themes::class_of`]).
    classes: RefCell<Vec<ItemStyle>>,
    unsaved_theme: Cell<bool>,
    unsaved_items: RefCell<Vec<ItemId>>,
}

impl std::fmt::Debug for Themes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Themes")
            .field("scheme", &self.settings.borrow().scheme)
            .field("items", &self.items.borrow().len())
            .finish_non_exhaustive()
    }
}

/// What changed since it was last taken, for the Program to save.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unsaved {
    pub theme: bool,
    pub items: Vec<ItemId>,
}

/// The World's theme; made on first use with the default settings (Lince Dark, nothing changed).
pub fn themes(w: &mut World) -> Rc<Themes> {
    if let Some(t) = w.ext::<Themes>() {
        return t;
    }
    let root = w.rt.root();
    let changed = w.within(root, |w| w.signal(0u32));
    let t = Rc::new(Themes {
        settings: RefCell::new(ThemeSettings::default()),
        items: RefCell::new(FxHashMap::default()),
        changed,
        classes: RefCell::new(Vec::new()),
        unsaved_theme: Cell::new(false),
        unsaved_items: RefCell::new(Vec::new()),
    });
    w.set_ext(t.clone());
    t
}

impl Themes {
    /// The settings (tracked: the computation runs again when they or an item's part change).
    pub fn settings(&self, w: &mut World) -> ThemeSettings {
        let _ = w.get(self.changed);
        self.settings.borrow().clone()
    }

    /// The settings as they are (not tracked).
    pub fn settings_now(&self) -> ThemeSettings {
        self.settings.borrow().clone()
    }

    /// Follows every change of the theme and of the items' parts.
    pub fn track(&self, w: &mut World) {
        let _ = w.get(self.changed);
    }

    /// New settings: what is on screen takes them in this turn. `false` when a value is outside
    /// its token's range (nothing changes then).
    pub fn set(&self, w: &mut World, settings: ThemeSettings) -> bool {
        self.put(w, settings, true)
    }

    /// The settings read from what was saved: applied, not reported as unsaved.
    pub fn restore(&self, w: &mut World, settings: ThemeSettings) -> bool {
        self.put(w, settings, false)
    }

    fn put(&self, w: &mut World, settings: ThemeSettings, unsaved: bool) -> bool {
        if !settings.validate() {
            return false;
        }
        if *self.settings.borrow() == settings {
            return true;
        }
        *self.settings.borrow_mut() = settings;
        self.apply(w);
        self.unsaved_theme.set(self.unsaved_theme.get() || unsaved);
        self.mark(w);
        true
    }

    /// Changes the settings in place; see [`Themes::set`].
    pub fn update(&self, w: &mut World, f: impl FnOnce(&mut ThemeSettings)) -> bool {
        let mut s = self.settings_now();
        f(&mut s);
        self.set(w, s)
    }

    /// Item `item`'s part: its type and its own values. Its rows take them in this turn. `false`
    /// when a value is outside its token's range.
    pub fn set_item(&self, w: &mut World, item: ItemId, style: ItemStyle) -> bool {
        self.put_item(w, item, style, true)
    }

    /// An item's part read from what was saved: applied, not reported as unsaved.
    pub fn restore_item(&self, w: &mut World, item: ItemId, style: ItemStyle) -> bool {
        self.put_item(w, item, style, false)
    }

    fn put_item(&self, w: &mut World, item: ItemId, style: ItemStyle, unsaved: bool) -> bool {
        if !style.own.validate() {
            return false;
        }
        if self.items.borrow().get(&item) == Some(&style) {
            return true;
        }
        if style == ItemStyle::default() {
            self.items.borrow_mut().remove(&item);
        } else {
            self.items.borrow_mut().insert(item, style);
        }
        self.apply_item(w, item);
        if unsaved {
            let mut u = self.unsaved_items.borrow_mut();
            if !u.contains(&item) {
                u.push(item);
            }
        }
        self.mark(w);
        true
    }

    /// Item `item`'s part (the default for an item nobody styled).
    pub fn item(&self, item: ItemId) -> ItemStyle {
        self.items.borrow().get(&item).cloned().unwrap_or_default()
    }

    /// The styled items: those with a type or values of their own.
    pub fn styled(&self) -> Vec<(ItemId, ItemStyle)> {
        let mut v: Vec<(ItemId, ItemStyle)> = self
            .items
            .borrow()
            .iter()
            .map(|(i, s)| (*i, s.clone()))
            .collect();
        v.sort_unstable_by_key(|(i, _)| *i);
        v
    }

    /// Items removed: their parts go.
    pub fn forget(&self, items: &[ItemId]) {
        self.items.borrow_mut().retain(|i, _| !items.contains(i));
        self.unsaved_items
            .borrow_mut()
            .retain(|i| !items.contains(i));
    }

    /// Token `t` as item `item` takes it, and the level that gave it ("This Sand", "Sand type",
    /// "All Sands", "Theme", "Default").
    pub fn resolve(&self, item: Option<ItemId>, t: Token) -> (TokenValue, &'static str) {
        let style = item.map(|i| self.item(i)).unwrap_or_default();
        self.settings.borrow().resolve(t, style.kind, &style.own)
    }

    /// What changed since the last call, for the Program to save.
    pub fn take_unsaved(&self) -> Unsaved {
        Unsaved {
            theme: self.unsaved_theme.replace(false),
            items: std::mem::take(&mut *self.unsaved_items.borrow_mut()),
        }
    }

    fn mark(&self, w: &mut World) {
        let generation = w.peek(self.changed).unwrap_or(0);
        w.set(self.changed, generation.wrapping_add(1));
    }

    /// The class of item style `style`: items that share a type and own values share one scope in
    /// Content, so their styles are interned and resolved once however many there are.
    fn class_of(&self, w: &World, style: &ItemStyle) -> u64 {
        let mut classes = self.classes.borrow_mut();
        if let Some(i) = classes.iter().position(|c| c == style) {
            return i as u64 + 1;
        }
        let used: Vec<u64> = w.theme_classes().into_iter().map(|(c, _)| c).collect();
        if let Some(i) = (0..classes.len()).find(|i| !used.contains(&(*i as u64 + 1))) {
            classes[i] = style.clone();
            return i as u64 + 1;
        }
        classes.push(style.clone());
        classes.len() as u64
    }

    /// The shared table and every class's, in one restyle.
    fn apply(&self, w: &mut World) {
        let (shared, classes) = {
            let s = self.settings.borrow();
            let known = self.classes.borrow();
            let classes: Vec<(u64, Theme)> = w
                .theme_classes()
                .into_iter()
                .filter_map(|(c, _)| {
                    known
                        .get(c as usize - 1)
                        .map(|st| (c, table(&s, st.kind, &st.own)))
                })
                .collect();
            (table(&s, None, &TokenOverrides::default()), classes)
        };
        w.set_themes(shared, &classes);
    }

    fn apply_item(&self, w: &mut World, item: ItemId) {
        let style = self.item(item);
        if style == ItemStyle::default() {
            w.set_item_theme(item, None);
            return;
        }
        let class = self.class_of(w, &style);
        let t = table(&self.settings.borrow(), style.kind, &style.own);
        w.set_item_theme(item, Some((class, t)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contents_default_theme_is_the_products_dark_theme() {
        assert_eq!(
            table(&ThemeSettings::default(), None, &TokenOverrides::default()),
            Theme::default()
        );
    }

    #[test]
    fn every_scheme_gives_every_token_a_value() {
        for scheme in ColorScheme::ALL {
            let t = table(
                &ThemeSettings {
                    scheme,
                    ..Default::default()
                },
                None,
                &TokenOverrides::default(),
            );
            assert_ne!(t.colours[Token::Ink as usize], 0, "{scheme:?}");
            assert!(t.numbers[Token::FontSize as usize] >= 8.0, "{scheme:?}");
        }
    }

    #[test]
    fn the_inheritance_reaches_an_items_table() {
        let mut s = ThemeSettings::default();
        s.global
            .set(Token::Accent, TokenValue::Color([1, 2, 3, 255]));
        s.kinds
            .entry(SandStyleKind::Square)
            .or_default()
            .set(Token::Accent, TokenValue::Color([4, 5, 6, 255]));
        let mut own = TokenOverrides::default();
        assert_eq!(
            table(&s, None, &own).colours[Token::Accent as usize],
            rgba(1, 2, 3, 255)
        );
        assert_eq!(
            table(&s, Some(SandStyleKind::Square), &own).colours[Token::Accent as usize],
            rgba(4, 5, 6, 255)
        );
        own.set(Token::Accent, TokenValue::Color([7, 8, 9, 255]));
        assert_eq!(
            table(&s, Some(SandStyleKind::Square), &own).colours[Token::Accent as usize],
            rgba(7, 8, 9, 255)
        );
        assert_eq!(
            table(
                &ThemeSettings::default(),
                Some(SandStyleKind::Text),
                &TokenOverrides::default()
            )
            .colours[Token::SandBackground as usize],
            0
        );
    }

    #[test]
    fn the_syntax_set_follows_the_inks_brightness() {
        let ink = |scheme| {
            table(
                &ThemeSettings {
                    scheme,
                    ..Default::default()
                },
                None,
                &TokenOverrides::default(),
            )
            .colours[Token::Ink as usize]
        };
        assert_eq!(syntax(ink(ColorScheme::Dark)), &SYNTAX_DARK);
        assert_eq!(syntax(ink(ColorScheme::Light)), &SYNTAX_LIGHT);
        assert!(
            light_background(rgba(128, 128, 128, 255))
                && !light_background(rgba(190, 190, 190, 255))
        );
    }
}
