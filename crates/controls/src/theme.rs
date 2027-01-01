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
    assert!(Token::Pressed as u8 == slot::PRESSED && Token::Focus as u8 == slot::FOCUS);
    assert!(TOKENS.len() < lince_content::theme::SLOTS);
};

pub const fn token(t: Token) -> u32 {
    lince_content::theme::colour(t as u8)
}

pub const fn mixed(a: Token, b: Token, fifteenths: u8) -> u32 {
    lince_content::theme::mixed(a as u8, b as u8, fifteenths)
}

pub const fn faded(reference: u32, alpha: u8) -> u32 {
    lince_content::theme::faded(reference, alpha)
}

pub const fn length(t: Token) -> f32 {
    lince_content::theme::length(t as u8)
}

pub const fn size(t: Token) -> f32 {
    lince_content::theme::size(t as u8)
}

pub const fn size_plus(a: Token, b: Token) -> f32 {
    lince_content::theme::size_plus(a as u8, b as u8)
}

pub fn number(w: &mut World, t: Token) -> f32 {
    w.theme_number(t as u8)
}

pub fn literal(w: &mut World, c: u32) -> u32 {
    w.theme_colour(c)
}

pub fn table(settings: &ThemeSettings, kind: Option<SandStyleKind>, own: &TokenOverrides) -> Theme {
    resolved_table(kind, |token| settings.resolve(token, kind, own).0)
}

fn resolved_table(kind: Option<SandStyleKind>, value: impl Fn(Token) -> TokenValue) -> Theme {
    let mut t = Theme {
        colours: [0; lince_content::theme::SLOTS],
        numbers: [0.0; lince_content::theme::SLOTS],
    };
    for d in TOKENS {
        let slot = d.token as usize;
        match value(d.token) {
            TokenValue::Color([r, g, b, a]) => t.colours[slot] = rgba(r, g, b, a),
            TokenValue::Number(v) => t.numbers[slot] = v,
        }
    }
    if kind.is_some() {
        t.colours[Token::Ink as usize] = t.colours[Token::SandInk as usize];
    }
    t
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxColours {
    pub keyword: u32,
    pub string: u32,
    pub number: u32,
    pub comment: u32,
}

pub const SYNTAX_DARK: SyntaxColours = SyntaxColours {
    keyword: rgba(140, 184, 255, 255),
    string: rgba(158, 209, 140, 255),
    number: rgba(237, 179, 125, 255),
    comment: rgba(145, 163, 145, 255),
};
pub const SYNTAX_LIGHT: SyntaxColours = SyntaxColours {
    keyword: rgba(46, 64, 171, 255),
    string: rgba(51, 107, 51, 255),
    number: rgba(145, 64, 26, 255),
    comment: rgba(102, 115, 102, 255),
};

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

pub fn syntax(ink: u32) -> &'static SyntaxColours {
    if light_background(ink) {
        &SYNTAX_LIGHT
    } else {
        &SYNTAX_DARK
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkspaceStyle {
    pub scheme: Option<ColorScheme>,
    pub definition: TokenOverrides,
    pub tokens: TokenOverrides,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemStyle {
    pub workspace: Option<Rc<WorkspaceStyle>>,
    pub kind: Option<SandStyleKind>,
    pub own: TokenOverrides,
}

impl ItemStyle {
    pub fn resolve(&self, profile: &ThemeSettings, token: Token) -> (TokenValue, &'static str) {
        if let Some(value) = self.own.0.get(&token) {
            return (*value, "This Sand");
        }
        if let Some(layer) = &self.workspace {
            if let Some(value) = layer.tokens.0.get(&token) {
                return (*value, "Workspace");
            }
            if let Some(value) = self
                .kind
                .and_then(|kind| profile.kinds.get(&kind))
                .and_then(|values| values.0.get(&token))
            {
                return (*value, "Sand type");
            }
            if let Some(value) = profile.global.0.get(&token) {
                return (*value, "All Sands");
            }
            if let Some(value) = layer.definition.0.get(&token) {
                return (*value, "Workspace theme");
            }
            if let Some(scheme) = layer.scheme {
                let theme = ThemeSettings {
                    scheme,
                    ..Default::default()
                };
                return (
                    theme.resolve(token, self.kind, &self.own).0,
                    "Workspace scheme",
                );
            }
        }
        profile.resolve(token, self.kind, &self.own)
    }

    fn table(&self, profile: &ThemeSettings) -> Theme {
        resolved_table(self.kind, |token| self.resolve(profile, token).0)
    }
}

pub struct Themes {
    settings: RefCell<ThemeSettings>,
    items: RefCell<FxHashMap<ItemId, ItemStyle>>,
    paint: RefCell<FxHashMap<ItemId, TokenOverrides>>,
    changed: Signal<u32>,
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unsaved {
    pub theme: bool,
    pub items: Vec<ItemId>,
}

pub fn themes(w: &mut World) -> Rc<Themes> {
    if let Some(t) = w.ext::<Themes>() {
        return t;
    }
    let root = w.rt.root();
    let changed = w.within(root, |w| w.signal(0u32));
    let t = Rc::new(Themes {
        settings: RefCell::new(ThemeSettings::default()),
        items: RefCell::new(FxHashMap::default()),
        paint: RefCell::default(),
        changed,
        classes: RefCell::new(Vec::new()),
        unsaved_theme: Cell::new(false),
        unsaved_items: RefCell::new(Vec::new()),
    });
    w.set_ext(t.clone());
    t
}

impl Themes {
    pub fn settings(&self, w: &mut World) -> ThemeSettings {
        let _ = w.get(self.changed);
        self.settings.borrow().clone()
    }

    pub fn settings_now(&self) -> ThemeSettings {
        self.settings.borrow().clone()
    }

    pub fn track(&self, w: &mut World) {
        let _ = w.get(self.changed);
    }

    pub fn set(&self, w: &mut World, settings: ThemeSettings) -> bool {
        self.put(w, settings, true)
    }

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

    pub fn update(&self, w: &mut World, f: impl FnOnce(&mut ThemeSettings)) -> bool {
        let mut s = self.settings_now();
        f(&mut s);
        self.set(w, s)
    }

    pub fn set_item(&self, w: &mut World, item: ItemId, style: ItemStyle) -> bool {
        self.put_item(w, item, style, true)
    }

    pub fn restore_item(&self, w: &mut World, item: ItemId, style: ItemStyle) -> bool {
        self.put_item(w, item, style, false)
    }

    fn put_item(&self, w: &mut World, item: ItemId, style: ItemStyle, unsaved: bool) -> bool {
        if !style.own.validate()
            || style
                .workspace
                .as_ref()
                .is_some_and(|layer| !layer.tokens.validate() || !layer.definition.validate())
        {
            return false;
        }
        if self.items.borrow().get(&item) == Some(&style) {
            return true;
        }
        if let Some(live) = self.paint.borrow_mut().get_mut(&item) {
            let old = self.item(item).own;
            live.0
                .retain(|key, _| old.0.get(key) == style.own.0.get(key));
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

    pub fn item(&self, item: ItemId) -> ItemStyle {
        self.items.borrow().get(&item).cloned().unwrap_or_default()
    }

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

    pub fn forget(&self, items: &[ItemId]) {
        self.items.borrow_mut().retain(|i, _| !items.contains(i));
        self.paint.borrow_mut().retain(|i, _| !items.contains(i));
        self.unsaved_items
            .borrow_mut()
            .retain(|i| !items.contains(i));
    }

    pub fn resolve(&self, item: Option<ItemId>, t: Token) -> (TokenValue, &'static str) {
        if let Some(value) = item.and_then(|i| self.paint.borrow().get(&i)?.0.get(&t).copied()) {
            return (value, "Live binding");
        }
        self.authored(item, t)
    }

    pub fn authored(&self, item: Option<ItemId>, t: Token) -> (TokenValue, &'static str) {
        let style = item.map(|i| self.item(i)).unwrap_or_default();
        style.resolve(&self.settings.borrow(), t)
    }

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

    fn apply(&self, w: &mut World) {
        let (shared, classes) = {
            let s = self.settings.borrow();
            let known = self.classes.borrow();
            let classes: Vec<(u64, Theme)> = w
                .theme_classes()
                .into_iter()
                .filter_map(|(c, _)| known.get(c as usize - 1).map(|st| (c, st.table(&s))))
                .collect();
            (table(&s, None, &TokenOverrides::default()), classes)
        };
        w.set_themes(shared, &classes);
    }

    pub fn paint(
        &self,
        w: &mut World,
        item: ItemId,
        token: Token,
        color: Option<TokenValue>,
    ) -> bool {
        if !matches!(token, Token::SandBackground | Token::SandBorder)
            || color.is_some_and(|v| !matches!(v, TokenValue::Color([_, _, _, 255])))
            || !w.items.contains_key(&item)
        {
            return false;
        }
        let mut paint = self.paint.borrow_mut();
        if paint.get(&item).and_then(|v| v.0.get(&token)).copied() == color {
            return true;
        }
        if let Some(value) = color {
            if !paint.entry(item).or_default().set(token, value) {
                return false;
            }
        } else if let Some(live) = paint.get_mut(&item) {
            live.0.remove(&token);
            if live.0.is_empty() {
                paint.remove(&item);
            }
        }
        drop(paint);
        self.apply_item(w, item);
        self.mark(w);
        true
    }

    fn apply_item(&self, w: &mut World, item: ItemId) {
        let mut style = self.item(item);
        if let Some(paint) = self.paint.borrow().get(&item) {
            style
                .own
                .0
                .extend(paint.0.iter().map(|(&key, &value)| (key, value)));
        }
        if style == ItemStyle::default() {
            w.set_item_theme(item, None);
            return;
        }
        let class = self.class_of(w, &style);
        let t = style.table(&self.settings.borrow());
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
