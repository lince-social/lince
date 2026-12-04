//! The saved scene: what is persisted of the canvas, as plain data.
//!
//! This is the journal's own copy of the persisted state (`02f` §15, "shadow"). It holds only what
//! survives a restart: authored positions and sizes, never resolved or simulated poses (W3);
//! persistent ids, never rows or slots (R17). Interaction threads keep their own live tables and
//! describe every change to this state as a [`crate::SceneOp`].

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::pid::Pid;

/// Shared immutable text.
pub type Text = Arc<str>;

/// A unit quaternion, `[x, y, z, w]`.
pub type Quat = [f32; 4];

/// The identity rotation.
pub const IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];

/// Size of one world cell, in units: 2²⁰ units, about 10.5 km at 100 units per metre (`02e` §11).
pub const CELL_UNITS: f64 = 1_048_576.0;

/// Largest natural size accepted on either axis, in units.
pub const MAX_SIZE: f32 = 1_000_000.0;

/// A position in the world: an integer cell and an `f64` offset in world units from the cell's
/// origin. The canvas plane is z = 0; in 3D, z is the elevation.
///
/// Normalised positions keep every offset in `[0, CELL_UNITS)`, where an `f64` resolves better
/// than 10⁻⁹ units. The journal stores positions exactly as given and compares them bit for bit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldPos {
    pub cell: [i64; 3],
    pub offset: [f64; 3],
}

impl WorldPos {
    /// The world origin.
    pub const ORIGIN: WorldPos = WorldPos {
        cell: [0; 3],
        offset: [0.0; 3],
    };

    /// A position given in units from the world origin, normalised.
    pub fn from_units(p: [f64; 3]) -> WorldPos {
        WorldPos {
            cell: [0; 3],
            offset: p,
        }
        .normalized()
    }

    /// The same position with every offset moved into `[0, CELL_UNITS)`.
    pub fn normalized(self) -> WorldPos {
        let mut out = self;
        for axis in 0..3 {
            let cells = (self.offset[axis] / CELL_UNITS).floor();
            let mut offset = self.offset[axis] - cells * CELL_UNITS;
            let mut cell = self.cell[axis].saturating_add(cells as i64);
            if offset >= CELL_UNITS {
                offset -= CELL_UNITS;
                cell = cell.saturating_add(1);
            } else if offset < 0.0 {
                offset += CELL_UNITS;
                cell = cell.saturating_sub(1);
            }
            out.cell[axis] = cell;
            out.offset[axis] = offset;
        }
        out
    }

    /// Units from the origin of `origin_cell`. Exact while the cell difference times
    /// `CELL_UNITS` stays within 2⁵³.
    pub fn units_from(self, origin_cell: [i64; 3]) -> [f64; 3] {
        let mut out = [0.0; 3];
        for (axis, value) in out.iter_mut().enumerate() {
            let cells = self.cell[axis].wrapping_sub(origin_cell[axis]) as f64;
            *value = cells * CELL_UNITS + self.offset[axis];
        }
        out
    }

    /// Units from the world origin (exact near the origin; for display and tests).
    pub fn to_units(self) -> [f64; 3] {
        self.units_from([0; 3])
    }

    /// Whether every offset is finite.
    pub fn is_finite(&self) -> bool {
        self.offset.iter().all(|v| v.is_finite())
    }
}

/// A placement pinned to the screen (`05u` #38, `05m` §11; the Stage's `ScreenPin`): the point at
/// fraction `anchor` of its own box sits at fraction `anchor` of the usable rectangle, plus
/// `offset` logical px, and its box is its natural size times `scale`. Anchor `[0, 1]` with offset
/// `[16, -64]` keeps the bottom-left corner 16 px from the left and 64 px above the bottom on any
/// screen. Filling the usable rectangle or the output is the `MAXIMISED` or `FULLSCREEN` flag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    /// `[0, 1]` on each axis.
    pub anchor: [f32; 2],
    /// Logical px.
    pub offset: [f32; 2],
    pub scale: f32,
}

impl Pin {
    /// Anchor in `[0, 1]`, offset finite, scale finite and positive.
    pub fn is_valid(&self) -> bool {
        self.anchor.iter().all(|a| (0.0..=1.0).contains(a))
            && self.offset.iter().all(|o| o.is_finite())
            && self.scale.is_finite()
            && self.scale > 0.0
    }
}

/// When a placement is shown (`05u` #38: any element can take it). Whether an on-demand element is
/// shown right now is runtime state, not saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Visibility {
    #[default]
    Always,
    /// Exactly while edit mode is on.
    EditMode,
    /// Shown and hidden by request (a control, a key).
    OnDemand,
    /// Shown while the pointer is over `trigger` (another placement) or over it, hidden `hide_ms`
    /// after it leaves both.
    Reveal { trigger: Pid, hide_ms: u32 },
}

/// Persisted placement flags. Runtime flags (selected, held, visible, live slot) are not saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PlacementFlags(pub u32);

impl PlacementFlags {
    /// Keeps its own position and size when the workspace is tiled; stacked above the tiles.
    pub const FLOATING: u32 = 1;
    /// Not drawn; programs get no frame callbacks.
    pub const MINIMISED: u32 = 1 << 1;
    /// Fills the usable rectangle.
    pub const MAXIMISED: u32 = 1 << 2;
    /// Fills its output.
    pub const FULLSCREEN: u32 = 1 << 3;
    /// Fills its own tile.
    pub const WINDOWED_FULLSCREEN: u32 = 1 << 4;
    /// Parked off to the side until called.
    pub const SCRATCH: u32 = 1 << 5;
    /// A body of the workspace's physics world.
    pub const PHYSICS: u32 = 1 << 6;
    /// Fixed in the world: physics and layout never move it; it still pushes others (R27).
    pub const WORLD_PINNED: u32 = 1 << 7;
    /// May appear in captures and screen sharing; private otherwise (R5).
    pub const CAPTURE_OK: u32 = 1 << 8;
    /// Ignores input.
    pub const NON_INTERACTIVE: u32 = 1 << 9;
    /// Owns an event boundary for the content placed inside it (`02b` §4).
    pub const EVENT_BOUNDARY: u32 = 1 << 10;
    /// In 3D, rests on the terrain and takes its slope.
    pub const FOLLOW_SLOPE: u32 = 1 << 11;
    /// A drawn Area bound to the camera: it keeps its place relative to the view that shows its
    /// workspace while its forces still act on the canvas (the old "Bind Area to camera").
    pub const CAMERA_BOUND: u32 = 1 << 12;
    /// Every flag this version knows; others are kept as they are.
    pub const KNOWN: u32 = (1 << 13) - 1;

    /// Whether every bit of `flag` is set.
    pub fn has(self, flag: u32) -> bool {
        self.0 & flag == flag
    }

    /// With `flag` set or cleared.
    pub fn with(self, flag: u32, on: bool) -> PlacementFlags {
        PlacementFlags(if on { self.0 | flag } else { self.0 & !flag })
    }
}

/// What a placement shows, as far as it must be saved to bring it back.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// Nothing: an empty frame.
    Empty,
    /// A native component of the given kind (`"todo"`, `"terminal"`, `"protein-area"` …). Its
    /// settings are the [`Scene::settings`] keyed by the placement's id.
    Native { kind: Text },
    /// A card for one Record, spawned and kept by a component (an Area) or placed by the user.
    Record { record: Text, owner: Option<Pid> },
    /// What the user changed of a card an Area derives from its result (moved, pinned, resized,
    /// turned, stacked): keyed by the Area's id and the row's key in its result (the backend's
    /// fixed key of the Record's uid). Derived cards are not saved; only these overrides are, and
    /// the Area's other members are placed by its spawn mode (`05y` §3).
    Member { owner: Pid, key: u64, record: Text },
    /// An Area of influence; its data is in [`Scene::areas`] under the same id.
    Area,
    /// Another program's window: what to start to bring it back.
    Program { app_id: Text, command: Option<Text> },
    /// A view into another workspace (a hole).
    Portal { workspace: Pid },
    /// A 3D model from a file.
    Model { source: Text },
    /// A splat cloud from a file.
    Splat { source: Text },
    /// A light; kind, colour, intensity and binding are settings.
    Light,
}

/// What can be shown of an item without building it: Proxy and Summary levels of detail,
/// Overview, the window switcher, an accessible name (`02a` §2.1). Persisted so that the first
/// frame after a start draws labelled boxes at once (`05r` §11).
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub title: Text,
    /// Background, premultiplied sRGB8 `0xRRGGBBAA`.
    pub colour: u32,
    /// Accent, premultiplied sRGB8 `0xRRGGBBAA`.
    pub accent: u32,
    /// Kind icon, 0 = none.
    pub icon: u16,
}

impl Default for Summary {
    fn default() -> Self {
        Summary {
            title: Text::from(""),
            colour: 0x2A2A_2EFF,
            accent: 0x8AB4_F8FF,
            icon: 0,
        }
    }
}

/// The role of a member of a Room (`05m` §12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomRole {
    Content,
    Floor,
    Wall,
    Desk,
    Computer,
}

/// Membership of a placement in a Room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomMember {
    pub room: Pid,
    pub role: RoomRole,
}

/// One item on the canvas, as saved.
///
/// The 3D pose of an item is `pos` (whose z is its elevation) and `orientation`; without an
/// orientation the item stands upright at its position. Tiling never writes `pos` or `natural`
/// (W3, L3): turning tiling off restores them by construction.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub pid: Pid,
    pub workspace: Pid,
    pub content: Content,
    /// Authored position of the centre of the item's box.
    pub pos: WorldPos,
    /// Natural size in units: what the item takes when nothing constrains it.
    pub natural: [f32; 2],
    /// Slab depth in units, for the item's body in 3D.
    pub depth: f32,
    pub orientation: Option<Quat>,
    pub pin: Option<Pin>,
    pub flags: PlacementFlags,
    pub group: Option<Pid>,
    pub room: Option<RoomMember>,
    pub summary: Summary,
    pub visibility: Visibility,
    /// Stacking layer: a higher layer is above every placement of a lower one in the same
    /// workspace; the stacking order applies within a layer.
    pub layer: u8,
}

impl Placement {
    /// A plain placement of `content` at `pos` with natural size `natural`, on `workspace`.
    pub fn new(
        pid: Pid,
        workspace: Pid,
        content: Content,
        pos: WorldPos,
        natural: [f32; 2],
    ) -> Self {
        Placement {
            pid,
            workspace,
            content,
            pos,
            natural,
            depth: 10.0,
            orientation: None,
            pin: None,
            flags: PlacementFlags::default(),
            group: None,
            room: None,
            summary: Summary::default(),
            visibility: Visibility::Always,
            layer: 0,
        }
    }
}

/// Which camera of a workspace is in use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dim {
    #[default]
    Flat,
    Spatial,
}

/// The flat camera: a centre, a zoom and a rotation (`02e` §11.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatCamera {
    pub centre: WorldPos,
    /// Device-independent zoom, 0.0001 … 3.
    pub zoom: f64,
    pub rot: f32,
}

impl Default for FlatCamera {
    fn default() -> Self {
        FlatCamera {
            centre: WorldPos::ORIGIN,
            zoom: 1.0,
            rot: 0.0,
        }
    }
}

/// The 3D camera (`02e` §11.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialCamera {
    pub pos: WorldPos,
    pub orient: Quat,
    pub fov_y: f32,
    pub near: f32,
}

impl Default for SpatialCamera {
    fn default() -> Self {
        SpatialCamera {
            pos: WorldPos {
                cell: [0; 3],
                offset: [0.0, 0.0, 1_000.0],
            },
            orient: IDENTITY,
            fov_y: 1.0,
            near: 0.5,
        }
    }
}

/// Both cameras of a workspace and which one is in use.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cameras {
    pub dim: Dim,
    pub flat: FlatCamera,
    pub spatial: SpatialCamera,
}

/// Settings of a workspace's 3D view (`05al` §8).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View3d {
    /// Height at which new items are created ("Creation Y").
    pub working_plane: f64,
    /// Distance used by rectangle selection and the three-finger grip ("Selection depth").
    pub selection_depth: f64,
}

impl Default for View3d {
    fn default() -> Self {
        View3d {
            working_plane: 0.0,
            selection_depth: 1_000.0,
        }
    }
}

/// Arrangement mode of a workspace (`02c` §6.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TileMode {
    /// Free canvas: authored positions.
    #[default]
    Off,
    /// Scrolling columns.
    Columns,
    Row,
    Column,
    Grid,
}

/// Width of a column: a fraction of the usable width, or pixels (`05m` §3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WidthSpec {
    Third,
    Half,
    TwoThirds,
    Full,
    Fraction(f32),
    Px(f32),
}

/// Height of a tile inside its column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeightSpec {
    /// A share of the column's height, by weight.
    Auto(f32),
    Px(f32),
}

/// One tile: usually one member; several make a compact group shown as tabs.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub members: Vec<Pid>,
    /// Index of the member shown.
    pub active: u16,
    pub height: HeightSpec,
}

/// One column of the strip.
#[derive(Clone, Debug, PartialEq)]
pub struct TileColumn {
    pub width: WidthSpec,
    pub tiles: Vec<Tile>,
}

/// The arrangement state of a workspace (`02c` §6.1 `TileState`). Per-item states — floating,
/// minimised, maximised, fullscreen, scratch — are placement flags.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    pub mode: TileMode,
    /// Gap between tiles, logical px; at most a quarter of the usable rectangle.
    pub gap: f32,
    pub columns: Vec<TileColumn>,
    /// Scroll position of the column strip.
    pub strip_x: f64,
    /// 1.0 for tiled layouts, 0.5 for the "Tiled view".
    pub zoom: f32,
    pub focus: Option<Pid>,
    /// The flat camera to restore when tiling is turned off.
    pub saved_camera: Option<FlatCamera>,
    /// Steps of the width command, at most 32.
    pub width_presets: Vec<WidthSpec>,
}

impl Default for Arrangement {
    fn default() -> Self {
        Arrangement {
            mode: TileMode::Off,
            gap: 0.0,
            columns: Vec::new(),
            strip_x: 0.0,
            zoom: 1.0,
            focus: None,
            saved_camera: None,
            width_presets: vec![
                WidthSpec::Third,
                WidthSpec::Half,
                WidthSpec::TwoThirds,
                WidthSpec::Full,
            ],
        }
    }
}

/// A workspace (`05m` §1). Members are the placements that name it; `z_order` lists them bottom
/// to top and is always a permutation of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub pid: Pid,
    pub name: Text,
    /// Position among workspaces.
    pub order: i32,
    pub z_order: Vec<Pid>,
    pub cameras: Cameras,
    pub arrangement: Arrangement,
    pub view3d: View3d,
    /// Whether the workspace's physics world is on.
    pub physics: bool,
}

impl Workspace {
    /// An empty workspace.
    pub fn new(pid: Pid, name: &str, order: i32) -> Workspace {
        Workspace {
            pid,
            name: Text::from(name),
            order,
            z_order: Vec::new(),
            cameras: Cameras::default(),
            arrangement: Arrangement::default(),
            view3d: View3d::default(),
            physics: false,
        }
    }
}

/// The drawn shape of an Area, in units relative to the centre of its placement's box.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// The placement's box.
    Box,
    /// The ellipse inscribed in the placement's box.
    Ellipse,
    /// A closed polygon of at most 128 points.
    Polygon(Arc<[[f32; 2]]>),
    /// A closed freehand outline.
    Freehand(Arc<[[f32; 2]]>),
}

/// Where an Area's forces and sorting act (`05z` §2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    Unlimited,
    /// A square around the centre: half the larger side, plus the radius.
    Square {
        radius: f32,
    },
    /// The drawn shape grown by the radius.
    Shape {
        radius: f32,
    },
}

/// An Area of influence: the part every thread needs to place and test it. Its behaviour —
/// forces, sorting, scale, immunity, graph layout, Record rules, Protein, sound — lives in the
/// settings keyed by its id, read by the thread that runs each part (`05z` §1).
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub pid: Pid,
    pub shape: Shape,
    pub reach: Reach,
    /// In 3D, how far below its plane the reach extends.
    pub depth: Option<f32>,
    /// The right edge does not count as inside, so two columns never both hold a card.
    pub right_edge_outside: bool,
    pub enabled: bool,
}

impl Area {
    /// A box-shaped Area with unlimited reach.
    pub fn new(pid: Pid) -> Area {
        Area {
            pid,
            shape: Shape::Box,
            reach: Reach::Unlimited,
            depth: None,
            right_edge_outside: false,
            enabled: true,
        }
    }
}

/// A group: members carry its id and move as one figure (`05al`).
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub pid: Pid,
    pub parent: Option<Pid>,
    pub name: Option<Text>,
    /// The group's own orientation in 3D.
    pub orientation: Option<Quat>,
}

/// A Room: a named set of members with a home pose and its own ambient light (`05m` §12).
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub pid: Pid,
    pub workspace: Pid,
    pub name: Text,
    pub home: WorldPos,
    pub home_orient: Quat,
    /// Linear RGB and intensity.
    pub ambient: [f32; 4],
    pub parent: Option<Pid>,
}

/// What one output shows, keyed by the output's stable identity (connector and monitor).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub workspace: Option<Pid>,
    /// Earlier workspaces of this output, most recent first, at most 16.
    pub history: Vec<Pid>,
}

/// A setting value: what components, Areas and the shell persist beside the typed records.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(Text),
    Bytes(Arc<[u8]>),
    Pid(Pid),
    List(Arc<[Value]>),
}

impl Value {
    /// Whether every float inside is finite.
    pub fn is_finite(&self) -> bool {
        match self {
            Value::Float(v) => v.is_finite(),
            Value::List(items) => items.iter().all(Value::is_finite),
            _ => true,
        }
    }

    /// Bytes this value holds, roughly, for undo accounting.
    pub fn weight(&self) -> usize {
        match self {
            Value::Text(t) => 16 + t.len(),
            Value::Bytes(b) => 16 + b.len(),
            Value::List(items) => 16 + items.iter().map(Value::weight).sum::<usize>(),
            _ => 16,
        }
    }
}

/// The saved scene: the journal's plain copy of every persisted part of the canvas.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub workspaces: BTreeMap<Pid, Workspace>,
    pub placements: BTreeMap<Pid, Placement>,
    pub areas: BTreeMap<Pid, Area>,
    pub groups: BTreeMap<Pid, Group>,
    pub rooms: BTreeMap<Pid, Room>,
    pub outputs: BTreeMap<Text, Output>,
    /// Settings keyed by (owner id, key). [`Pid::NIL`] owns global settings.
    pub settings: BTreeMap<(Pid, Text), Value>,
    /// The workspaces' 3D records (J-24, `crate::spatial`): materials by their own id, a
    /// placement's 3D record by the placement's id, a workspace's lighting by the workspace's.
    pub materials: BTreeMap<Pid, crate::spatial::MaterialSpec>,
    pub spatial: BTreeMap<Pid, crate::spatial::Spatial>,
    pub lighting: BTreeMap<Pid, crate::spatial::Lighting>,
}

impl Scene {
    /// An empty scene.
    pub fn new() -> Scene {
        Scene::default()
    }

    /// The workspaces in their order.
    pub fn workspaces_in_order(&self) -> Vec<&Workspace> {
        let mut out: Vec<&Workspace> = self.workspaces.values().collect();
        out.sort_by_key(|w| (w.order, w.pid));
        out
    }

    /// The saved override of the card `owner` derives for row `key`, if the user changed it.
    pub fn member(&self, owner: Pid, key: u64) -> Option<&Placement> {
        self.placements.values().find(|p| matches!(&p.content, Content::Member { owner: o, key: k, .. } if *o == owner && *k == key))
    }

    /// Every saved override of `owner`'s cards: (row key, placement).
    /// The placements revealed by hovering `trigger`.
    pub fn revealed_by(&self, trigger: Pid) -> impl Iterator<Item = &Placement> {
        self.placements.values().filter(
            move |p| matches!(p.visibility, Visibility::Reveal { trigger: t, .. } if t == trigger),
        )
    }

    pub fn members_of(&self, owner: Pid) -> impl Iterator<Item = (u64, &Placement)> {
        self.placements
            .values()
            .filter_map(move |p| match &p.content {
                Content::Member { owner: o, key, .. } if *o == owner => Some((*key, p)),
                _ => None,
            })
    }

    /// Settings owned by `pid`, in key order.
    pub fn settings_of(&self, pid: Pid) -> impl Iterator<Item = (&Text, &Value)> {
        let start = (pid, Text::from(""));
        self.settings
            .range(start..)
            .take_while(move |((owner, _), _)| *owner == pid)
            .map(|((_, k), v)| (k, v))
    }

    /// Checks the structural invariants; `Err` names the first one broken. For tests and
    /// diagnostics.
    pub fn check(&self) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        let mut members = std::collections::BTreeSet::new();
        for (pid, ws) in &self.workspaces {
            if ws.pid != *pid {
                return Err(format!("workspace {pid} is filed under another id"));
            }
            for member in &ws.z_order {
                let Some(p) = self.placements.get(member) else {
                    return Err(format!("workspace {pid} stacks missing placement {member}"));
                };
                if p.workspace != *pid {
                    return Err(format!(
                        "workspace {pid} stacks {member} of workspace {}",
                        p.workspace
                    ));
                }
                if !seen.insert(*member) {
                    return Err(format!("{member} is stacked twice"));
                }
            }
        }
        for (pid, p) in &self.placements {
            if p.pid != *pid {
                return Err(format!("placement {pid} is filed under another id"));
            }
            if !seen.contains(pid) {
                return Err(format!("placement {pid} is in no stacking order"));
            }
            if (p.content == Content::Area) != self.areas.contains_key(pid) {
                return Err(format!(
                    "placement {pid}: Area content and Area record disagree"
                ));
            }
            if let Content::Member { owner, key, .. } = &p.content {
                if !self.placements.contains_key(owner) {
                    return Err(format!("member {pid} of missing owner {owner}"));
                }
                if !members.insert((*owner, *key)) {
                    return Err(format!("two overrides of row {key} of {owner}"));
                }
            }
            if let Visibility::Reveal { trigger, .. } = p.visibility
                && (trigger == *pid || !self.placements.contains_key(&trigger))
            {
                return Err(format!(
                    "placement {pid} is revealed by missing placement {trigger}"
                ));
            }
            if let Some(g) = p.group
                && !self.groups.contains_key(&g)
            {
                return Err(format!("placement {pid} is in missing group {g}"));
            }
            if let Some(r) = p.room
                && !self.rooms.contains_key(&r.room)
            {
                return Err(format!("placement {pid} is in missing room {}", r.room));
            }
        }
        for pid in self.areas.keys() {
            if !self.placements.contains_key(pid) {
                return Err(format!("Area {pid} has no placement"));
            }
        }
        for (pid, g) in &self.groups {
            if let Some(parent) = g.parent
                && !self.groups.contains_key(&parent)
            {
                return Err(format!("group {pid} has missing parent {parent}"));
            }
        }
        for (pid, r) in &self.rooms {
            if !self.workspaces.contains_key(&r.workspace) {
                return Err(format!(
                    "room {pid} is on missing workspace {}",
                    r.workspace
                ));
            }
            if let Some(parent) = r.parent
                && !self.rooms.contains_key(&parent)
            {
                return Err(format!("room {pid} has missing parent {parent}"));
            }
        }
        self.check_world()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalisation_keeps_the_position() {
        for x in [
            0.0,
            1.5,
            -1.5,
            900_000_000.25,
            -900_000_000.75,
            CELL_UNITS,
            -CELL_UNITS,
            3.0 * CELL_UNITS - 1e-9,
        ] {
            let p = WorldPos::from_units([x, -x, 0.0]);
            for axis in 0..2 {
                assert!(
                    (0.0..CELL_UNITS).contains(&p.offset[axis]),
                    "{x}: offset {:?}",
                    p.offset
                );
            }
            let back = p.to_units();
            assert!(
                (back[0] - x).abs() <= x.abs() * 1e-15 + 1e-9,
                "{x} came back as {}",
                back[0]
            );
            assert!((back[1] + x).abs() <= x.abs() * 1e-15 + 1e-9);
        }
        let p = WorldPos::from_units([900_000_000.25, 0.0, 0.0]);
        assert_eq!(p.cell[0], 858);
        assert_eq!(p.offset[0], 900_000_000.25 - 858.0 * CELL_UNITS);
    }

    #[test]
    fn settings_of_one_owner() {
        let mut scene = Scene::new();
        let (a, b) = (Pid(1), Pid(2));
        scene.settings.insert((a, "x".into()), Value::Int(1));
        scene.settings.insert((a, "y".into()), Value::Int(2));
        scene.settings.insert((b, "x".into()), Value::Int(3));
        let keys: Vec<&str> = scene.settings_of(a).map(|(k, _)| &**k).collect();
        assert_eq!(keys, ["x", "y"]);
        assert_eq!(scene.settings_of(Pid(3)).count(), 0);
    }
}
