// non-lean-yet
// Scope: mod transfers, mod map_navigation, mod map_view.
// BeautifulRust: No site flagged by this pass. Check contracts and feature coverage.

//! The mobile app's presentation: Bevy UI primitives, theme and presentation models
//! (`crates/mobile`). The desktop interface is `lince-interface` (`crates/interface`).

#![recursion_limit = "256"]

extern crate self as lince_mobile_presentation;

#[cfg(feature = "models")]
pub use lince_presentation_models::{
    calendar, frequency, karma, markup, organ, presentation, qr, queries, records, terrain,
    time_castle, transfers,
};
pub use lince_presentation_models::{settings, sound, tokens};

#[cfg(feature = "map-presentation")]
pub mod map_navigation;

#[cfg(feature = "map-presentation")]
pub mod map_view;

pub mod credits;
pub use lince_host::{self as host, layout};
pub use lince_i18n as i18n;
pub use lince_practice::{content, handbook, practice};
#[cfg(feature = "images")]
pub mod images;
#[cfg(feature = "ui")]
pub mod ithkuil;
pub mod text;

#[cfg(feature = "ui")]
pub mod controls;
#[cfg(feature = "ui")]
pub mod location;
#[cfg(feature = "ui")]
pub mod style;
#[cfg(feature = "ui")]
pub mod theme;
#[cfg(feature = "ui")]
pub mod visibility;
#[cfg(feature = "ui")]
pub mod wake;
