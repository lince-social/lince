//! Cards the Stage places for an owner item: the members of a query result, a relation view or a
//! Kanban board (design: `05y` §2–§4, `04c` C13, R24–R29, R44–R46).
//!
//! The Stage owns the placements of the cards and computes their targets by plain arithmetic,
//! from the owner's [`Arrangement`] plus each row's order and group. Content names rows by a key
//! that is stable while the row is in the result, and never sends positions. Natural sizes reach
//! the Stage through `ItemUpdate::natural`: a card that grows makes its line taller and the cards
//! below slide, with no Content work.
//!
//! ```text
//! Content                                   Stage
//! ShellRequest::Spawn { rows }  ─────────▶  a placement per row (dormant: the stored title)
//!                               ◀─────────  UiEvent::Spawned { (key, item) }, then Configure and
//!                                           Demand per item; only readable cards get Live
//! ShellRequest::Reorder / Arrange ───────▶  new targets; cards slide
//! ShellRequest::Areas           ─────────▶  Areas inside the owner, replaced whole
//!                               ◀─────────  UiEvent::AreaOf { world, area } per Area
//! ```

use crate::dynamics::{AreaId, GraphLayout, Immunity, Sort};
use std::sync::Arc;

/// `SpawnRow::group` on an axis with no grouping.
pub const NO_GROUP: u32 = u32::MAX;

/// One result row that becomes a card.
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnRow {
    /// The result row's key: stable while the row is in the result.
    pub key: u64,
    pub record: u64,
    /// Position in the result's order.
    pub order: u32,
    /// Group index along x and along y, or [`NO_GROUP`].
    pub group: [u32; 2],
    /// Natural size, logical px, until the content reports one.
    pub size: [f32; 2],
    /// The stored summary: the dormant card's label and its accessible name.
    pub title: Arc<str>,
    /// Premultiplied RGBA8 of the dormant card.
    pub colour: u32,
}

/// Where new cards appear.
#[derive(Clone, Debug, PartialEq)]
pub enum SpawnMode {
    /// At the owner, sliding to their targets.
    AtSource,
    /// In these Areas of the owner (empty: every active Area).
    InAreas { areas: Vec<AreaId> },
    /// Placed by a real settle with collisions before they are shown (`05u` #32).
    AfterPhysics { ticks: u32 },
}

impl SpawnMode {
    /// Ticks of `AfterPhysics` when Content names none.
    pub const DEFAULT_TICKS: u32 = 120;
    /// The most ticks a settle may take.
    pub const MAX_TICKS: u32 = 600;
}

/// Geometry of the [`Arrangement::Groups`] bands (`05y` §4), logical px.
pub mod groups {
    /// Width of the row titles' column.
    pub const ROW_TITLES: f32 = 180.0;
    /// Height of the column titles' row.
    pub const COLUMN_TITLES: f32 = 48.0;
    /// Space between two bands.
    pub const BAND_GAP: f32 = 24.0;
}

/// How an owner's cards are laid out.
#[derive(Clone, Debug, PartialEq)]
pub enum Arrangement {
    /// Rows of `columns` cards in result order; each line as tall as its tallest card, clamped
    /// to `[min_height, max_height]`.
    Grid { columns: u16, card_width: f32, gap: f32, inset: f32, min_height: f32, max_height: f32 },
    /// A grid per group band: `x` titles the column groups and `y` the row groups, in order;
    /// each line as tall as its tallest card in the band. Outlines and titles are Stage marks.
    Groups { columns: u16, card_width: f32, gap: f32, inset: f32, x: Vec<Arc<str>>, y: Vec<Arc<str>>, x_rightward: bool, y_downward: bool },
    /// The relation view: the cards become Dynamics bodies with the graph forces of the owner's
    /// Area, and the owner's `SetEdges` become their links.
    Graph(GraphLayout),
}

impl Arrangement {
    /// The grid of `05y` §4 with its defaults: inset 12, lines at least 48 tall.
    pub fn grid(columns: u16, card_width: f32, gap: f32) -> Arrangement {
        Arrangement::Grid { columns: columns.clamp(1, 32), card_width, gap, inset: 12.0, min_height: 48.0, max_height: f32::INFINITY }
    }
}

/// An Area inside an owner item (a Kanban column, a bin, a composition's own Area).
#[derive(Clone, Debug, PartialEq)]
pub struct AreaDef {
    /// Content's key for the Area, stable across replacements.
    pub key: u32,
    /// x, y, w, h in the owner's space.
    pub rect: [f32; 4],
    pub sort: Option<Sort>,
    /// Cards inside are pulled into it.
    pub attract: bool,
    /// The Area as a shield against other Areas' effects (`05z` §5; a placed composition's own
    /// Area is `Isolation`, CC11).
    pub immunity: Immunity,
}

impl Default for AreaDef {
    fn default() -> Self {
        AreaDef { key: 0, rect: [0.0; 4], sort: None, attract: false, immunity: Immunity::None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_constructor_clamps_columns_and_keeps_the_defaults() {
        let Arrangement::Grid { columns, inset, min_height, max_height, .. } = Arrangement::grid(40, 220.0, 16.0) else {
            panic!("a grid");
        };
        assert_eq!((columns, inset, min_height), (32, 12.0, 48.0));
        assert!(max_height.is_infinite());
        assert!(matches!(Arrangement::grid(0, 220.0, 16.0), Arrangement::Grid { columns: 1, .. }));
    }
}
