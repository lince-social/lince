//! The colours the components share: references to the theme (`lince_content::theme`), constants
//! usable wherever a literal is. Content resolves them against the theme and resolves them again,
//! in place, when it changes. They follow the shared controls' look (`lince_controls::look`), which
//! this crate does not depend on.

use lince_content::style::Visual;
use lince_content::theme::{colour, length, slot};

/// A label in the interface's language: `look::tr(look::Tr::Save)`, from the product's catalogue
/// (`lince_content::lang`). A label the catalogue has no key for is plain English text; a name
/// that comes as English text (a table of constants) goes through `look::tr_text`. The accessible
/// names tests and lessons look for stay English.
pub use lince_content::lang::{tr, tr_text, Token as Tr};

// The old interface's tokens, as its elements took them (the same as `lince_controls::look`'s):
// its basic elements were drawn from "Panel background", "Interface text and icons" and "Accent
// and focus"; every canvas item (a Record card, a Sand, a Castle) from the Sand tokens.

/// Text and icons (in a Sand or a Castle: its Sand text).
pub const INK: u32 = colour(slot::INK);
/// Secondary text: the old interface had no second text colour.
pub const MUTED: u32 = colour(slot::INK);
/// Controls, borders of fields and panels, dividers, the chosen row.
pub const ACCENT: u32 = colour(slot::ACCENT);
/// A component's background ("Panel background").
pub const PANEL: u32 = colour(slot::SURFACE);
/// Fields, lists, columns: the old ones were "Panel background" too.
pub const FIELD: u32 = colour(slot::SURFACE);
/// Buttons and raised parts: "Panel background".
pub const RAISED: u32 = colour(slot::SURFACE);
/// Field borders and separators: the accent, as the old ones.
pub const BORDER: u32 = colour(slot::ACCENT);
/// The highlighted or chosen row: filled with the accent, as the old ones.
pub const SELECTED: u32 = colour(slot::ACCENT);
/// A Record card: a canvas item, drawn with the Sand tokens as the old Records were.
pub const CARD: u32 = colour(slot::SAND_BACKGROUND);
pub const CARD_EDGE: u32 = colour(slot::SAND_BORDER);
pub const CARD_INK: u32 = colour(slot::SAND_INK);
/// Inline code in a card's text.
pub const CODE: u32 = colour(slot::WARNING);
/// A table's lines ("Table grid").
pub const TABLE: u32 = colour(slot::TABLE_GRID);
/// Errors.
pub const DANGER: u32 = colour(slot::ERROR);

/// "Sand roundness" and "Sand border thickness" (a canvas item's frame).
pub const SAND_RADIUS: f32 = length(slot::ROUNDNESS);
pub const SAND_BORDER: f32 = length(slot::BORDER_WIDTH);
/// "Button roundness" and "Control border thickness".
pub const RADIUS: f32 = length(slot::CONTROL_ROUNDNESS);
pub const EDGE: f32 = length(slot::CONTROL_BORDER);

/// A canvas item's frame (a Record card, a Sand): the old frame every canvas item had.
pub const fn card_visual() -> Visual {
    Visual { fill: CARD, border_colour: CARD_EDGE, border: SAND_BORDER, radius: SAND_RADIUS, shadow: None }
}

/// A field's frame: no fill, the accent border at "Control border thickness", square.
pub const fn field_visual() -> Visual {
    Visual { fill: 0, border_colour: ACCENT, border: EDGE, radius: 0.0, shadow: None }
}

/// A button's frame: no fill, the accent border at "Control border thickness", "Button roundness".
pub const fn button_visual() -> Visual {
    Visual { fill: 0, border_colour: ACCENT, border: EDGE, radius: RADIUS, shadow: None }
}

/// A panel's background: "Panel background", square.
pub const fn panel_visual() -> Visual {
    Visual { fill: PANEL, border_colour: 0, border: 0.0, radius: 0.0, shadow: None }
}
