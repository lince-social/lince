//! Shared controls built on the content core: ordinary components that any component composes — the
//! dropdown, the slider, the colour picker, the question form and the schedule editor. Depends on
//! `lince-content` only (`05x`), and on the product's engine-free theme tokens. There is no separate class of interface elements in Lince
//! (`05u` #38): these are rows built under a parent the caller gives, with a role and a name for
//! every control; the menus and pickers they open are items pinned to the screen ([`popup`]).
//!
//! The public API other component crates depend on is plain functions over
//! `lince_content::world::World` that take signals and callbacks and keep no state outside the
//! scope they are built in.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`look`] | colours, text styles and the small parts controls and components are made of: the old interface's elements and their tokens, and its panel kit |
//! | [`icon`] | the old interface's icons (its SVGs, tinted by the theme) and its icon button |
//! | [`theme`] | the theme: tokens in place of literals, the colour schemes, the World's one theme value |
//! | [`screen`] | what an element asks of the Stage about pinned placements (interim queue) |
//! | [`popup`] | menus and pickers as items pinned to the screen, anchored to a control |
//! | [`dropdown`], [`slider`], [`colour`], [`question`], [`schedule`] | the controls |
//!
//! What each control does is its parity list (`PARITY.md`).

pub mod colour;
pub mod dropdown;
pub mod icon;
mod icon_art;
pub mod look;
pub mod popup;
pub mod question;
pub mod schedule;
pub mod screen;
pub mod slider;
pub mod theme;

pub use colour::colour_picker;
pub use dropdown::{dropdown, select, DropdownDef};
pub use question::{question_form, Form, Schema};
pub use schedule::{schedule_button, set_zones, Target as ScheduleTarget, Zones};
pub use slider::{slider, SliderDef};
