//! The colours the components share: references to the theme (`lince_content::theme`), constants
//! usable wherever a literal is. Content resolves them against the theme and resolves them again,
//! in place, when it changes. They follow the shared controls' look (`lince_controls::look`), which
//! this crate does not depend on.

use lince_content::theme::{colour, mixed, slot};

/// A label in the interface's language: `look::tr(look::Tr::Save)`, from the product's catalogue
/// (`lince_content::lang`). A label the catalogue has no key for is plain English text; a name
/// that comes as English text (a table of constants) goes through `look::tr_text`. The accessible
/// names tests and lessons look for stay English.
pub use lince_content::lang::{tr, tr_text, Token as Tr};

/// Text and icons.
pub const INK: u32 = colour(slot::INK);
/// Secondary text.
pub const MUTED: u32 = mixed(slot::INK, slot::SURFACE, 6);
/// Controls.
pub const ACCENT: u32 = colour(slot::ACCENT);
/// A tool's background.
pub const PANEL: u32 = colour(slot::SURFACE);
/// Fields, lists, columns: a step off the panel they sit on.
pub const FIELD: u32 = mixed(slot::SURFACE, slot::INK, 1);
/// Buttons and raised parts: two steps off the panel.
pub const RAISED: u32 = mixed(slot::SURFACE, slot::INK, 2);
/// Field borders and separators.
pub const BORDER: u32 = mixed(slot::SURFACE, slot::INK, 6);
/// The highlighted or chosen row.
pub const SELECTED: u32 = mixed(slot::SURFACE, slot::ACCENT, 5);
/// A Record card: a step off the Sand background, so it shows on the canvas.
pub const CARD: u32 = mixed(slot::SAND_BACKGROUND, slot::SAND_INK, 1);
pub const CARD_EDGE: u32 = mixed(slot::SAND_BACKGROUND, slot::SAND_INK, 4);
/// Inline code in a card's text.
pub const CODE: u32 = colour(slot::WARNING);
