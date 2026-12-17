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

use crate::dynamics::{
    AreaId, AreaSpec, Force, GraphLayout, Immunity, Reach, RecordSet, Shape, Sort,
};
use crate::event::ItemId;
use crate::gpu::StyleId;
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
    /// The owner's saved placement layout arranges its query rows as actual
    /// members. They fill the column width and fit the content height.
    Container(crate::container::LayoutRules),
    /// Derived cards lie on their owner's spatial face. With no authored layout,
    /// the Protein's card width applies; authored layout members fill their column.
    Plane {
        rules: crate::container::LayoutRules,
        card_width: Option<f32>,
    },
    /// Rows of `columns` cards in result order; each line as tall as its tallest card, clamped
    /// to `[min_height, max_height]`.
    Grid {
        columns: u16,
        card_width: f32,
        gap: f32,
        inset: f32,
        min_height: f32,
        max_height: f32,
    },
    /// A grid per group band: `x` titles the column groups and `y` the row groups, in order;
    /// each line as tall as its tallest card in the band. Outlines and titles are Stage marks.
    Groups {
        columns: u16,
        card_width: f32,
        gap: f32,
        inset: f32,
        x: Vec<Arc<str>>,
        y: Vec<Arc<str>>,
        x_rightward: bool,
        y_downward: bool,
    },
    /// The relation view: the cards become Dynamics bodies with the graph forces of the owner's
    /// Area, and the owner's `SetEdges` become their links.
    Graph(GraphLayout),
    /// Each card rests beside one point of the owner (`ShellRequest::CardAnchors`), clear of the
    /// owner's disc and of the other cards, and goes with the owner (the Time Castle's floating
    /// cards; stage DS-93).
    Anchored(AnchoredLayout),
}

/// How the cards of an [`Arrangement::Anchored`] owner are placed (stage DS-93). Content gives
/// each card's point ([`CardPoint`]), never its place: the Stage puts the card on its *side* of
/// the point — away from the owner's centre at first; where the user drops it, from then on —
/// `reach` from it, pushes it out until its box is `clearance` beyond the disc, and keeps the
/// cards `gap` apart, in the order of their keys. The places are found again only when the points,
/// a card's size, the owner's box or the node change: nothing runs at rest. The cards are never
/// saved and never become members; a card with no point is hidden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchoredLayout {
    /// The owner's inner node the points, the centre and the radius are given in (0: the owner's
    /// own space). When the node's transform changes, the points go with it and the cards follow,
    /// each keeping its side as the node turns.
    pub node: u32,
    /// The owner's disc the cards stay clear of: its centre and radius.
    pub centre: [f32; 2],
    pub radius: f32,
    /// Least distance between a card's box and the disc, px.
    pub clearance: f32,
    /// Distance from a card's point to the card, along its side, px.
    pub reach: f32,
    /// Least distance between two cards, px.
    pub gap: f32,
    /// Cards slide to their places (the Stage's spring) instead of jumping.
    pub slide: bool,
    /// The line style of a string from each point to the nearest edge of its card, in the point's
    /// colour; `None`: no strings. Drawn by the Stage: nothing is encoded when a card moves.
    pub string: Option<StyleId>,
}

impl Default for AnchoredLayout {
    /// The product's distances: 18 px clear of the face, 30 px from the point, 8 px apart.
    fn default() -> Self {
        AnchoredLayout {
            node: 0,
            centre: [0.0, 0.0],
            radius: 0.0,
            clearance: 18.0,
            reach: 30.0,
            gap: 8.0,
            slide: true,
            string: None,
        }
    }
}

/// The point of the owner a card rests beside (`ShellRequest::CardAnchors`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardPoint {
    /// The card's row key (`SpawnRow::key`).
    pub key: u64,
    /// An individual anchor can ride another inner node of the same owner.
    /// `None` uses [`AnchoredLayout::node`].
    pub node: Option<u32>,
    /// In the space of the anchor's node.
    pub at: [f32; 2],
    /// The colour of the card's string, a premultiplied literal.
    pub colour: u32,
}

impl Arrangement {
    /// The grid of `05y` §4 with its defaults: inset 12, lines at least 48 tall.
    pub fn grid(columns: u16, card_width: f32, gap: f32) -> Arrangement {
        Arrangement::Grid {
            columns: columns.clamp(1, 32),
            card_width,
            gap,
            inset: 12.0,
            min_height: 48.0,
            max_height: f32::INFINITY,
        }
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
    /// An Area the user drew: what it adds to the rectangle. `None`: a column, a bin, a shield.
    pub drawn: Option<Box<DrawnArea>>,
}

impl Default for AreaDef {
    fn default() -> Self {
        AreaDef {
            key: 0,
            rect: [0.0; 4],
            sort: None,
            attract: false,
            immunity: Immunity::None,
            drawn: None,
        }
    }
}

/// A destination in workspace coordinates, or a named drawn Area.
#[derive(Clone, Debug, PartialEq)]
pub enum AreaDestination {
    Position([f64; 3]),
    Offset([f64; 3]),
    Area(Arc<str>),
}

/// A change to a velocity along the three world axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AreaVelocity {
    Add([f64; 3]),
    Subtract([f64; 3]),
    Multiply([f64; 3]),
    Divide([f64; 3]),
}

impl AreaVelocity {
    pub fn apply(self, velocity: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|axis| match self {
            Self::Add(v) => velocity[axis] + v[axis],
            Self::Subtract(v) => velocity[axis] - v[axis],
            Self::Multiply(v) => velocity[axis] * v[axis],
            Self::Divide(v) if v[axis] != 0.0 => velocity[axis] / v[axis],
            Self::Divide(_) => velocity[axis],
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AreaNavigation {
    pub destination: Option<AreaDestination>,
    /// Units per second along world X, Y and Z.
    pub linear: Option<AreaVelocity>,
    /// Degrees per second around world X, Y and Z.
    pub angular: Option<AreaVelocity>,
    /// Absolute yaw, pitch and roll in degrees.
    pub rotation: Option<[f64; 3]>,
}

impl AreaNavigation {
    pub fn is_empty(&self) -> bool {
        self.destination.is_none()
            && self.linear.is_none()
            && self.angular.is_none()
            && self.rotation.is_none()
    }
}

/// What an Area the user drew adds to its [`AreaDef`] (`05z` §1–§2, R44–R47): the drawn shape
/// and the reach, its forces, its size multiplier, its depth, and the Records its forces move.
/// Lengths are in the owner's units; points are offsets from the centre of [`AreaDef::rect`].
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnArea {
    /// The Area's name and effects on a released Sand or a navigating camera.
    pub navigation: Option<(Arc<str>, AreaNavigation)>,
    /// The drawn shape, inside the rectangle.
    pub shape: Shape,
    pub reach: Reach,
    /// Attraction and repulsion; a target is an offset from the rectangle's centre.
    pub forces: Vec<Force>,
    /// The size multiplier of the items inside (R46).
    pub scale: f64,
    /// Spatial worlds: how far the Area reaches from its plane.
    pub depth: f64,
    /// The Records its filter allows (R44). `None`: no filter — its forces move nothing, while
    /// sorting, scale and immunity take every item.
    pub selector: Option<Arc<RecordSet>>,
    /// Off: the Area is kept and drawn, and does nothing.
    pub active: bool,
    /// The graph layout of the items within reach and the links between them; `None`: none.
    pub graph: Option<GraphLayout>,
    /// What its forces' target follows (Workspace stage 021): `None`, the targets stay where
    /// [`DrawnArea::forces`] put them. The Stage resolves the anchor and puts every force's target
    /// there, plus the offset; an anchor it cannot resolve (the pointer off the Area's canvas, an
    /// item gone) leaves the target where it was last resolved.
    pub binding: Option<TargetBinding>,
    /// Elements the user added to the Area (Workspace stage 021): it affects them as if its filter
    /// allowed their Records, with or without a Record.
    pub members: Arc<[ItemId]>,
    /// Elements immune to this Area (Workspace stage 021): it never affects them, whatever its
    /// filter or its members say. Other Areas' effects on them are unchanged.
    pub immune: Arc<[ItemId]>,
}

/// What a drawn Area's force target follows (Workspace stage 021, contract 04 R0327).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TargetAnchor {
    /// The pointer, where it is over the canvas that shows the Area's workspace.
    Cursor,
    /// The centre of the camera of the canvas that shows the Area's workspace.
    Camera,
    /// The centre of another element of the Area's workspace.
    Item(ItemId),
}

/// A force target bound to an anchor: the anchor's point plus `offset`, in the owner's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetBinding {
    pub anchor: TargetAnchor,
    pub offset: [f64; 2],
}

impl DrawnArea {
    /// Puts the drawn Area's own parts into `spec`, which the Stage made for the rectangle;
    /// `scale` is the owner's scale (units per unit of the owner's space).
    pub fn apply(&self, spec: &mut AreaSpec, scale: f64) {
        let by = |p: [f64; 2]| [p[0] * scale, p[1] * scale];
        spec.shape = match &self.shape {
            Shape::Rect { half } => Shape::Rect { half: by(*half) },
            Shape::Ellipse { half } => Shape::Ellipse { half: by(*half) },
            Shape::Polygon(points) => Shape::Polygon(points.iter().map(|p| by(*p)).collect()),
        };
        spec.reach = match self.reach {
            Reach::Unlimited => Reach::Unlimited,
            Reach::Square { radius } => Reach::Square {
                radius: radius * scale,
            },
            Reach::Shape { radius } => Reach::Shape {
                radius: radius * scale,
            },
        };
        spec.forces = self
            .forces
            .iter()
            .map(|f| Force {
                target: f.target.map(by),
                ..*f
            })
            .collect();
        spec.scale = self.scale;
        spec.depth = self.depth;
        spec.selector = self.selector.clone();
        spec.active = self.active;
        if self.graph.is_some() {
            spec.graph = self.graph;
        }
        spec.exclude_right_edge = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_constructor_clamps_columns_and_keeps_the_defaults() {
        let Arrangement::Grid {
            columns,
            inset,
            min_height,
            max_height,
            ..
        } = Arrangement::grid(40, 220.0, 16.0)
        else {
            panic!("a grid");
        };
        assert_eq!((columns, inset, min_height), (32, 12.0, 48.0));
        assert!(max_height.is_infinite());
        assert!(matches!(
            Arrangement::grid(0, 220.0, 16.0),
            Arrangement::Grid { columns: 1, .. }
        ));
    }
}
