use std::collections::BTreeMap;
use std::sync::Arc;

use crate::pid::Pid;

pub type Text = Arc<str>;

pub type Quat = [f32; 4];

pub const IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];

pub const CELL_UNITS: f64 = 1_048_576.0;

pub const MAX_SIZE: f32 = 1_000_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldPos {
    pub cell: [i64; 3],
    pub offset: [f64; 3],
}

impl WorldPos {
    pub const ORIGIN: WorldPos = WorldPos {
        cell: [0; 3],
        offset: [0.0; 3],
    };

    pub fn from_units(p: [f64; 3]) -> WorldPos {
        WorldPos {
            cell: [0; 3],
            offset: p,
        }
        .normalized()
    }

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

    pub fn units_from(self, origin_cell: [i64; 3]) -> [f64; 3] {
        let mut out = [0.0; 3];
        for (axis, value) in out.iter_mut().enumerate() {
            let cells = self.cell[axis].wrapping_sub(origin_cell[axis]) as f64;
            *value = cells * CELL_UNITS + self.offset[axis];
        }
        out
    }

    pub fn to_units(self) -> [f64; 3] {
        self.units_from([0; 3])
    }

    pub fn is_finite(&self) -> bool {
        self.offset.iter().all(|v| v.is_finite())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    pub anchor: [f32; 2],
    pub offset: [f32; 2],
    pub scale: f32,
}

impl Pin {
    pub fn is_valid(&self) -> bool {
        self.anchor.iter().all(|a| (0.0..=1.0).contains(a))
            && self.offset.iter().all(|o| o.is_finite())
            && self.scale.is_finite()
            && self.scale > 0.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Visibility {
    #[default]
    Always,
    EditMode,
    OnDemand,
    Reveal { trigger: Pid, hide_ms: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PlacementFlags(pub u32);

impl PlacementFlags {
    pub const FLOATING: u32 = 1;
    pub const MINIMISED: u32 = 1 << 1;
    pub const MAXIMISED: u32 = 1 << 2;
    pub const FULLSCREEN: u32 = 1 << 3;
    pub const WINDOWED_FULLSCREEN: u32 = 1 << 4;
    pub const SCRATCH: u32 = 1 << 5;
    pub const PHYSICS: u32 = 1 << 6;
    pub const WORLD_PINNED: u32 = 1 << 7;
    pub const CAPTURE_OK: u32 = 1 << 8;
    pub const NON_INTERACTIVE: u32 = 1 << 9;
    pub const EVENT_BOUNDARY: u32 = 1 << 10;
    pub const FOLLOW_SLOPE: u32 = 1 << 11;
    pub const CAMERA_BOUND: u32 = 1 << 12;
    pub const KNOWN: u32 = (1 << 13) - 1;

    pub fn has(self, flag: u32) -> bool {
        self.0 & flag == flag
    }

    pub fn with(self, flag: u32, on: bool) -> PlacementFlags {
        PlacementFlags(if on { self.0 | flag } else { self.0 & !flag })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Empty,
    Native { kind: Text },
    Record { record: Text, owner: Option<Pid> },
    Member { owner: Pid, key: u64, record: Text },
    Area,
    Program { app_id: Text, command: Option<Text> },
    Portal { workspace: Pid },
    Model { source: Text },
    Splat { source: Text },
    Light,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub title: Text,
    pub colour: u32,
    pub accent: u32,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomRole {
    Content,
    Floor,
    Wall,
    Desk,
    Computer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomMember {
    pub room: Pid,
    pub role: RoomRole,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub pid: Pid,
    pub workspace: Pid,
    pub content: Content,
    pub pos: WorldPos,
    pub natural: [f32; 2],
    pub depth: f32,
    pub orientation: Option<Quat>,
    pub pin: Option<Pin>,
    pub flags: PlacementFlags,
    pub group: Option<Pid>,
    pub room: Option<RoomMember>,
    pub summary: Summary,
    pub visibility: Visibility,
    pub layer: u8,
}

impl Placement {
    pub const DEFAULT_DEPTH: f32 = 10.0;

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
            depth: Self::DEFAULT_DEPTH,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dim {
    #[default]
    Flat,
    Spatial,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatCamera {
    pub centre: WorldPos,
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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cameras {
    pub dim: Dim,
    pub flat: FlatCamera,
    pub spatial: SpatialCamera,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View3d {
    pub working_plane: f64,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TileMode {
    #[default]
    Off,
    Columns,
    Row,
    Column,
    Grid,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WidthSpec {
    Third,
    Half,
    TwoThirds,
    Full,
    Fraction(f32),
    Px(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeightSpec {
    Auto(f32),
    Px(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub members: Vec<Pid>,
    pub active: u16,
    pub height: HeightSpec,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TileColumn {
    pub width: WidthSpec,
    pub tiles: Vec<Tile>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    pub mode: TileMode,
    pub gap: f32,
    pub columns: Vec<TileColumn>,
    pub strip_x: f64,
    pub zoom: f32,
    pub focus: Option<Pid>,
    pub saved_camera: Option<FlatCamera>,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub pid: Pid,
    pub name: Text,
    pub order: i32,
    pub z_order: Vec<Pid>,
    pub cameras: Cameras,
    pub arrangement: Arrangement,
    pub view3d: View3d,
    pub physics: bool,
}

impl Workspace {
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

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Box,
    Ellipse,
    Polygon(Arc<[[f32; 2]]>),
    Freehand(Arc<[[f32; 2]]>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    Unlimited,
    Square {
        radius: f32,
    },
    Shape {
        radius: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub pid: Pid,
    pub shape: Shape,
    pub reach: Reach,
    pub depth: Option<f32>,
    pub right_edge_outside: bool,
    pub enabled: bool,
}

impl Area {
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

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub pid: Pid,
    pub parent: Option<Pid>,
    pub name: Option<Text>,
    pub orientation: Option<Quat>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub pid: Pid,
    pub workspace: Pid,
    pub name: Text,
    pub home: WorldPos,
    pub home_orient: Quat,
    pub ambient: [f32; 4],
    pub parent: Option<Pid>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub workspace: Option<Pid>,
    pub history: Vec<Pid>,
}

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
    pub fn is_finite(&self) -> bool {
        match self {
            Value::Float(v) => v.is_finite(),
            Value::List(items) => items.iter().all(Value::is_finite),
            _ => true,
        }
    }

    pub fn weight(&self) -> usize {
        match self {
            Value::Text(t) => 16 + t.len(),
            Value::Bytes(b) => 16 + b.len(),
            Value::List(items) => 16 + items.iter().map(Value::weight).sum::<usize>(),
            _ => 16,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub workspaces: BTreeMap<Pid, Workspace>,
    pub placements: BTreeMap<Pid, Placement>,
    pub areas: BTreeMap<Pid, Area>,
    pub groups: BTreeMap<Pid, Group>,
    pub rooms: BTreeMap<Pid, Room>,
    pub outputs: BTreeMap<Text, Output>,
    pub settings: BTreeMap<(Pid, Text), Value>,
    pub materials: BTreeMap<Pid, crate::spatial::MaterialSpec>,
    pub spatial: BTreeMap<Pid, crate::spatial::Spatial>,
    pub lighting: BTreeMap<Pid, crate::spatial::Lighting>,
}

impl Scene {
    pub fn new() -> Scene {
        Scene::default()
    }

    pub fn workspaces_in_order(&self) -> Vec<&Workspace> {
        let mut out: Vec<&Workspace> = self.workspaces.values().collect();
        out.sort_by_key(|w| (w.order, w.pid));
        out
    }

    pub fn member(&self, owner: Pid, key: u64) -> Option<&Placement> {
        self.placements.values().find(|p| matches!(&p.content, Content::Member { owner: o, key: k, .. } if *o == owner && *k == key))
    }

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

    pub fn settings_of(&self, pid: Pid) -> impl Iterator<Item = (&Text, &Value)> {
        let start = (pid, Text::from(""));
        self.settings
            .range(start..)
            .take_while(move |((owner, _), _)| *owner == pid)
            .map(|((_, k), v)| (k, v))
    }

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
