use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub mod css;
pub mod document;
pub mod file;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorScheme {
    #[default]
    Dark,
    Light,
    ComfyPink,
    Moss,
    CatppuccinMacchiato,
}

impl ColorScheme {
    pub const ALL: [Self; 5] = [
        Self::Dark,
        Self::Light,
        Self::ComfyPink,
        Self::Moss,
        Self::CatppuccinMacchiato,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "Lince Dark",
            Self::Light => "Lince Light",
            Self::ComfyPink => "Comfy Pink",
            Self::Moss => "Moss",
            Self::CatppuccinMacchiato => "Catppuccin Macchiato",
        }
    }

    fn preset(self) -> Option<&'static ThemeSettings> {
        use std::sync::OnceLock;
        static PINK: OnceLock<ThemeSettings> = OnceLock::new();
        static MACCHIATO: OnceLock<ThemeSettings> = OnceLock::new();
        static MOSS: OnceLock<ThemeSettings> = OnceLock::new();
        let (preset, source) = match self {
            Self::Dark | Self::Light => return None,
            Self::ComfyPink => (&PINK, include_str!("../themes/comfy-pink.json")),
            Self::CatppuccinMacchiato => (
                &MACCHIATO,
                include_str!("../themes/catppuccin-macchiato.json"),
            ),
            Self::Moss => (&MOSS, include_str!("../themes/moss.json")),
        };
        Some(preset.get_or_init(|| {
            let preset = document::ThemeDocument::parse(source).expect("valid bundled theme");
            assert_eq!(preset.scheme, self);
            preset
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TokenValue {
    Color([u8; 4]),
    Number(f32),
}

impl TokenValue {
    pub fn number(self) -> f32 {
        match self {
            Self::Number(value) => value,
            Self::Color(_) => unreachable!(),
        }
    }

    pub fn display(self) -> String {
        match self {
            Self::Color([r, g, b, 255]) => format!("#{r:02X}{g:02X}{b:02X}"),
            Self::Color([r, g, b, a]) => format!("#{r:02X}{g:02X}{b:02X}{a:02X}"),
            Self::Number(value) => value.to_string(),
        }
    }
}

pub struct TokenDefinition {
    pub token: Token,
    pub name: &'static str,
    pub dark: TokenValue,
    pub light: TokenValue,
    pub range: Option<(f32, f32)>,
}

macro_rules! tokens {
    ($($id:ident, $name:literal, $dark:expr, $light:expr, $range:expr;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[repr(usize)]
        pub enum Token { $($id,)* }
        impl Token {
            pub const fn identifier(self) -> &'static str {
                match self { $(Self::$id => stringify!($id),)* }
            }

            pub fn from_identifier(name: &str) -> Option<Self> {
                match name { $(stringify!($id) => Some(Self::$id),)* _ => None }
            }
        }
        pub static TOKENS: &[TokenDefinition] = &[
            $(TokenDefinition { token: Token::$id, name: $name, dark: $dark, light: $light, range: $range },)*
        ];
    };
}

use TokenValue::{Color as Rgba, Number};
tokens! {
    Surface, "Panel background", Rgba([18,18,20,255]), Rgba([248,250,252,255]), None;
    Ink, "Interface text and icons", Rgba([248,250,252,255]), Rgba([18,18,20,255]), None;
    Accent, "Accent and focus", Rgba([99,102,241,255]), Rgba([55,48,163,255]), None;
    Warning, "Warning", Rgba([250,204,21,255]), Rgba([161,98,7,255]), None;
    Error, "Error", Rgba([248,113,113,255]), Rgba([185,28,28,255]), None;
    CanvasBackground, "Canvas background", Rgba([18,18,20,255]), Rgba([248,250,252,255]), None;
    CanvasGrid, "Canvas grid", Rgba([44,44,49,255]), Rgba([210,214,222,255]), None;
    TableGrid, "Table grid", Rgba([65,65,72,255]), Rgba([198,204,214,255]), None;
    CanvasPattern, "Pattern", Number(100.0), Number(100.0), Some((0.0,100.0));
    SandBackground, "Sand background", Rgba([18,18,20,255]), Rgba([248,250,252,255]), None;
    SandBorder, "Sand border", Rgba([99,102,241,255]), Rgba([55,48,163,255]), None;
    SandInk, "Sand text", Rgba([248,250,252,255]), Rgba([18,18,20,255]), None;
    ClockTrack, "Clock track", Rgba([48,73,86,255]), Rgba([173,196,205,255]), None;
    ClockEvent, "Clock events", Rgba([131,201,183,255]), Rgba([14,100,86,255]), None;
    ClockOverlap, "Clock overlapping events", Rgba([180,166,238,255]), Rgba([98,70,154,255]), None;
    ClockPresent, "Clock present marker", Rgba([237,198,138,255]), Rgba([155,94,18,255]), None;
    ClockMuted, "Clock secondary text", Rgba([146,168,179,255]), Rgba([90,107,113,255]), None;
    ClockRangeWidth, "Clock range thickness", Number(4.0), Number(4.0), Some((1.0,12.0));
    ClockLabelGap, "Clock event spacing", Number(8.0), Number(8.0), Some((4.0,32.0));
    Connections, "Edit mode connections", Rgba([77,217,230,255]), Rgba([0,105,120,255]), None;
    ConnectionFill, "Edit mode connection fill", Rgba([77,217,230,31]), Rgba([0,105,120,31]), None;
    Width, "Sand width", Number(248.0), Number(248.0), Some((48.0,100_000.0));
    Height, "Sand height", Number(184.0), Number(184.0), Some((48.0,100_000.0));
    Roundness, "Sand roundness", Number(0.0), Number(0.0), Some((0.0,1000.0));
    BorderWidth, "Sand border thickness", Number(0.0), Number(0.0), Some((0.0,32.0));
    Spacing, "Spacing", Number(8.0), Number(8.0), Some((0.0,32.0));
    Padding, "Padding", Number(8.0), Number(8.0), Some((0.0,32.0));
    FontSize, "Text size", Number(16.0), Number(16.0), Some((8.0,32.0));
    IconSize, "Icon size", Number(24.0), Number(24.0), Some((12.0,48.0));
    IconPadding, "Icon padding", Number(7.0), Number(7.0), Some((0.0,24.0));
    ControlRoundness, "Button roundness", Number(2.0), Number(2.0), Some((0.0,32.0));
    ControlBorder, "Control border thickness", Number(1.0), Number(1.0), Some((0.0,8.0));
    PanelWidth, "Panel width", Number(420.0), Number(420.0), Some((280.0,1200.0));
    CustomizationWidth, "Customization width", Number(720.0), Number(720.0), Some((360.0,1600.0));
    TooltipWidth, "Tooltip width", Number(280.0), Number(280.0), Some((120.0,800.0));
    TooltipRoundness, "Tooltip roundness", Number(4.0), Number(4.0), Some((0.0,32.0));
    ControlsCornerColor, "Controls corner color", Rgba([148,148,156,255]), Rgba([100,100,112,255]), None;
    ControlsCornerTransparency, "Controls corner transparency", Number(0.0), Number(0.0), Some((0.0,100.0));
    GridSpacing, "Grid spacing", Number(32.0), Number(32.0), Some((8.0,128.0));
    GridThickness, "Grid thickness", Number(1.0), Number(1.0), Some((0.5,4.0));
    MapWater, "Map water", Rgba([37,71,109,255]), Rgba([156,206,235,255]), None;
    MapGreen, "Map vegetation", Rgba([40,67,57,255]), Rgba([187,226,185,255]), None;
    MapRoad, "Map roads", Rgba([173,180,198,255]), Rgba([133,127,120,255]), None;
    MapBuilding, "Map footprints", Rgba([76,75,85,255]), Rgba([210,204,196,255]), None;
    MapRoute, "Map itinerary and stops", Rgba([245,185,74,255]), Rgba([122,45,181,255]), None;
    MapLive, "Map live location", Rgba([75,236,184,255]), Rgba([0,112,82,255]), None;
    Hover, "Hover highlight", Rgba([30, 30, 33, 255]), Rgba([237, 240, 244, 255]), None;
    Selected, "Current selection", Rgba([43, 43, 48, 255]), Rgba([222, 227, 235, 255]), None;
    ControlFill, "Control background", Rgba([25, 25, 28, 255]), Rgba([241, 244, 248, 255]), None;
    ControlEdge, "Control edge", Rgba([65, 65, 72, 255]), Rgba([172, 180, 194, 255]), None;
    Divider, "Panel divider", Rgba([40, 40, 45, 255]), Rgba([224, 228, 234, 255]), None;
    Popover, "Popover surface", Rgba([30, 30, 33, 255]), Rgba([237, 240, 244, 255]), None;
    OptionFill, "Menu option", Rgba([43, 43, 48, 255]), Rgba([222, 227, 235, 255]), None;
    OptionHover, "Menu hover and option edge", Rgba([56, 56, 63, 255]), Rgba([210, 216, 225, 255]), None;
    Pressed, "Pressed control", Rgba([73, 73, 80, 255]), Rgba([192, 200, 212, 255]), None;
    Focus, "Keyboard focus", Rgba([167, 175, 255, 255]), Rgba([69, 77, 164, 255]), None;
    Secondary, "Secondary text", Rgba([182, 182, 190, 255]), Rgba([68, 72, 84, 255]), None;
    Success, "Success", Rgba([145, 206, 174, 255]), Rgba([35, 114, 75, 255]), None;
}

impl Token {
    pub fn definition(self) -> &'static TokenDefinition {
        &TOKENS[self as usize]
    }

    pub fn default_value(self, scheme: ColorScheme) -> TokenValue {
        let definition = self.definition();
        match scheme {
            ColorScheme::Dark => definition.dark,
            ColorScheme::Light => definition.light,
            ColorScheme::ComfyPink | ColorScheme::Moss | ColorScheme::CatppuccinMacchiato => {
                scheme.preset().unwrap().global.0[&self]
            }
        }
    }

    pub fn accepts(self, value: TokenValue) -> bool {
        match (self.definition().range, value) {
            (Some((min, max)), Number(value)) => value.is_finite() && (min..=max).contains(&value),
            (None, Rgba(rgba)) => !self.is_canvas() || rgba[3] == 255,
            _ => false,
        }
    }

    pub fn parse(self, text: &str) -> Option<TokenValue> {
        let value = if self.definition().range.is_some() {
            Number(text.trim().parse().ok()?)
        } else {
            let text = text.trim().strip_prefix('#').unwrap_or(text.trim());
            if !matches!(text.len(), 3 | 6 | 8)
                || !text.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return None;
            }
            let mut rgba = [255; 4];
            let count = if text.len() == 8 { 4 } else { 3 };
            for (i, channel) in rgba.iter_mut().enumerate().take(count) {
                *channel = if text.len() == 3 {
                    u8::from_str_radix(&text[i..i + 1], 16).ok()? * 17
                } else {
                    u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?
                };
            }
            Rgba(rgba)
        };
        self.accepts(value).then_some(value)
    }

    pub fn is_canvas(self) -> bool {
        matches!(
            self,
            Self::CanvasBackground | Self::CanvasGrid | Self::CanvasPattern
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TokenOverrides(pub BTreeMap<Token, TokenValue>);

impl TokenOverrides {
    pub fn validate(&self) -> bool {
        self.0.iter().all(|(token, value)| token.accepts(*value))
    }

    pub fn set(&mut self, token: Token, value: TokenValue) -> bool {
        if !token.accepts(value) {
            return false;
        }
        self.0.insert(token, value);
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SandStyleKind {
    Square,
    Text,
    EditableText,
    Record,
    TimeCastle,
    Fiote,
}

impl SandStyleKind {
    pub const ALL: [Self; 6] = [
        Self::Square,
        Self::Text,
        Self::EditableText,
        Self::Record,
        Self::TimeCastle,
        Self::Fiote,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Square => "Squares",
            Self::Text => "Plain text",
            Self::EditableText => "Editable text",
            Self::Record => "Records",
            Self::TimeCastle => "Time Castles",
            Self::Fiote => "Fiotes",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ThemeSettings {
    pub scheme: ColorScheme,
    pub global: TokenOverrides,
    pub kinds: BTreeMap<SandStyleKind, TokenOverrides>,
}

impl ThemeSettings {
    pub fn validate(&self) -> bool {
        self.global.validate() && self.kinds.values().all(TokenOverrides::validate)
    }

    pub fn resolve(
        &self,
        token: Token,
        kind: Option<SandStyleKind>,
        overrides: &TokenOverrides,
    ) -> (TokenValue, &'static str) {
        if let Some(value) = overrides.0.get(&token) {
            return (*value, "This Sand");
        }
        if let Some(value) = kind
            .and_then(|kind| self.kinds.get(&kind))
            .and_then(|values| values.0.get(&token))
        {
            return (*value, "Sand type");
        }
        if let Some(value) = self.global.0.get(&token) {
            return (*value, "All Sands");
        }
        let weight = match token {
            Token::ControlFill => 3,
            Token::Hover | Token::Popover => 5,
            Token::Divider => 9,
            Token::Selected | Token::OptionFill => 11,
            Token::OptionHover => 16,
            Token::ControlEdge => 21,
            Token::Pressed => 26,
            Token::Secondary => 72,
            _ => 0,
        };
        if weight != 0
            && [Token::Surface, Token::Ink].iter().any(|key| {
                self.global.0.contains_key(key)
                    || overrides.0.contains_key(key)
                    || kind
                        .and_then(|k| self.kinds.get(&k))
                        .is_some_and(|v| v.0.contains_key(key))
            })
        {
            let (Rgba(base), Rgba(ink)) = (
                self.resolve(Token::Surface, kind, overrides).0,
                self.resolve(Token::Ink, kind, overrides).0,
            ) else {
                unreachable!()
            };
            return (
                Rgba(std::array::from_fn(|i| {
                    ((u32::from(base[i]) * (100 - weight) + u32::from(ink[i]) * weight + 50) / 100)
                        as u8
                })),
                "Surface and ink",
            );
        }
        if let Some(preset) = self.scheme.preset() {
            return (
                preset.resolve(token, kind, &TokenOverrides::default()).0,
                "Theme",
            );
        }
        if token == Token::SandBackground
            && matches!(
                kind,
                Some(SandStyleKind::Text | SandStyleKind::EditableText)
            )
        {
            return (Rgba([0, 0, 0, 0]), "Default");
        }
        if kind == Some(SandStyleKind::Record) {
            match token {
                Token::Width => return (Number(232.0), "Default"),
                Token::Height => return (Number(176.0), "Default"),
                _ => {}
            }
        }
        if kind == Some(SandStyleKind::TimeCastle) {
            match token {
                Token::Width | Token::Height => return (Number(420.0), "Default"),
                _ => {}
            }
        }
        (token.default_value(self.scheme), "Theme")
    }
}

#[cfg(any(test, feature = "tokens-checks"))]
pub mod checks {
    use super::*;

    #[cfg_attr(test, test)]
    pub fn every_compiled_default_has_a_unique_name_and_round_trips() {
        let mut names = std::collections::HashSet::new();
        for definition in TOKENS {
            assert!(names.insert(definition.name));
            assert!(std::ptr::eq(definition, definition.token.definition()));
            for scheme in ColorScheme::ALL {
                let value = definition.token.default_value(scheme);
                assert!(definition.token.accepts(value));
                assert_eq!(definition.token.parse(&value.display()), Some(value));
            }
        }
    }

    #[cfg_attr(test, test)]
    pub fn schemes_preserve_overrides_at_every_level_and_reset_reveals_inheritance() {
        let token = Token::SandBackground;
        let global = Rgba([10, 20, 30, 255]);
        let kind_value = Rgba([40, 50, 60, 255]);
        let individual = Rgba([70, 80, 90, 255]);
        let mut settings = ThemeSettings::default();
        let kind = SandStyleKind::Square;
        let mut own = TokenOverrides::default();
        settings.global.set(token, global);
        settings
            .kinds
            .entry(kind)
            .or_default()
            .set(token, kind_value);
        own.set(token, individual);
        settings.scheme = ColorScheme::Light;
        let kind = Some(kind);
        assert_eq!(
            settings.resolve(token, kind, &own),
            (individual, "This Sand")
        );
        own.0.clear();
        assert_eq!(
            settings.resolve(token, kind, &own),
            (kind_value, "Sand type")
        );
        settings.kinds.clear();
        assert_eq!(settings.resolve(token, kind, &own), (global, "All Sands"));
        settings.global.0.clear();
        assert_eq!(
            settings.resolve(token, kind, &own).0,
            token.default_value(ColorScheme::Light)
        );
    }

    #[cfg_attr(test, test)]
    pub fn invalid_colors_numbers_and_saved_types_are_rejected() {
        for text in ["#é1234", "#12", "#GGG", "#１２３", "NaN", "infinity"] {
            assert_eq!(Token::SandBackground.parse(text), None);
        }
        for text in ["NaN", "inf", "-1", "0", "100001"] {
            assert_eq!(Token::Width.parse(text), None);
        }
        for text in ["NaN", "inf", "-1", "100.01"] {
            assert_eq!(Token::CanvasPattern.parse(text), None);
        }
        for amount in [0.0, 1.0, 2.0, 100.0] {
            assert!(Token::CanvasPattern.accepts(Number(amount)));
        }
        assert_eq!(
            Token::SandBackground.parse("#AbC"),
            Some(Rgba([170, 187, 204, 255]))
        );
        assert_eq!(
            Token::SandBackground.parse("#12345600"),
            Some(Rgba([18, 52, 86, 0]))
        );
        let mut values = TokenOverrides::default();
        assert!(!values.set(Token::Width, Rgba([0; 4])));
        values.0.insert(Token::Width, Number(f32::NAN));
        assert!(!values.validate());
    }
}
