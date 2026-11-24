//! Test support: a seeded generator of scenes and ops, and a disk that crashes.

use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Mutex};

use crate::model::*;
use crate::op::*;
use crate::pid::Pid;
use crate::storage::{Listing, SnapshotWriter, Storage};

/// SplitMix64: small, fast, seeded.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0xA076_1D64_78BD_642F)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n` (n > 0).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    pub fn pick<T: Copy>(&mut self, items: &[T]) -> Option<T> {
        if items.is_empty() { None } else { Some(items[self.below(items.len() as u64) as usize]) }
    }

    pub fn pid(&mut self) -> Pid {
        Pid(u128::from(self.next()) << 64 | u128::from(self.next()))
    }

    fn text(&mut self) -> Text {
        const WORDS: [&str; 8] = ["Buy milk", "Review", "Todo", "Terminal", "Ideas", "", "Café ☕", "Protein"];
        Text::from(WORDS[self.below(WORDS.len() as u64) as usize])
    }

    fn pos(&mut self) -> WorldPos {
        if self.chance(0.1) {
            WorldPos { cell: [self.below(5) as i64 - 2, -(self.below(3) as i64), 0], offset: [self.range(0.0, CELL_UNITS), self.range(0.0, CELL_UNITS), self.range(0.0, 100.0)] }
        } else {
            WorldPos::from_units([self.range(-5_000.0, 5_000.0), self.range(-5_000.0, 5_000.0), 0.0])
        }
    }

    fn quat(&mut self) -> Quat {
        let v = [self.range(-1.0, 1.0) as f32, self.range(-1.0, 1.0) as f32, self.range(-1.0, 1.0) as f32, self.range(-1.0, 1.0) as f32];
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-3);
        v.map(|x| x / n)
    }

    fn value(&mut self, depth: u32) -> Value {
        match self.below(if depth > 1 { 6 } else { 7 }) {
            0 => Value::Bool(self.chance(0.5)),
            1 => Value::Int(self.next() as i64),
            2 => Value::Float(self.range(-1e6, 1e6)),
            3 => Value::Text(self.text()),
            4 => Value::Bytes(Arc::from((0..self.below(20)).map(|i| i as u8).collect::<Vec<u8>>())),
            5 => Value::Pid(self.pid()),
            _ => Value::List((0..self.below(4)).map(|_| self.value(depth + 1)).collect()),
        }
    }

    fn settings(&mut self) -> Vec<(Text, Value)> {
        let keys = ["a", "b", "card.fields", "area.forces", "theme"];
        (0..self.below(3)).map(|_| (Text::from(keys[self.below(keys.len() as u64) as usize]), self.value(0))).collect()
    }

    fn content(&mut self) -> Content {
        match self.below(8) {
            0 => Content::Empty,
            1 | 2 => Content::Native { kind: self.text() },
            3 | 4 => Content::Record { record: Text::from(format!("rec_{:026}", self.below(1_000_000))), owner: self.chance(0.5).then(|| self.pid()) },
            5 => Content::Program { app_id: Text::from("org.example.App"), command: self.chance(0.5).then(|| Text::from("example --flag")) },
            6 => Content::Model { source: Text::from("desk.glb") },
            _ => Content::Light,
        }
    }

    fn summary(&mut self) -> Summary {
        Summary { title: self.text(), colour: self.next() as u32, accent: self.next() as u32, icon: self.below(40) as u16 }
    }

    fn flat(&mut self) -> FlatCamera {
        FlatCamera { centre: self.pos(), zoom: self.range(0.01, 3.0), rot: self.range(-3.0, 3.0) as f32 }
    }

    fn cameras(&mut self) -> Cameras {
        Cameras {
            dim: if self.chance(0.3) { Dim::Spatial } else { Dim::Flat },
            flat: self.flat(),
            spatial: SpatialCamera { pos: self.pos(), orient: self.quat(), fov_y: self.range(0.3, 2.0) as f32, near: 0.5 },
        }
    }

    fn width(&mut self) -> WidthSpec {
        match self.below(6) {
            0 => WidthSpec::Third,
            1 => WidthSpec::Half,
            2 => WidthSpec::TwoThirds,
            3 => WidthSpec::Full,
            4 => WidthSpec::Fraction(self.range(0.05, 1.0) as f32),
            _ => WidthSpec::Px(self.range(1.0, 3_000.0) as f32),
        }
    }

    fn arrangement(&mut self, members: &[Pid]) -> Arrangement {
        let mut a = Arrangement { mode: [TileMode::Off, TileMode::Columns, TileMode::Grid][self.below(3) as usize], gap: self.range(0.0, 16.0) as f32, ..Arrangement::default() };
        let mut rest = members.to_vec();
        while !rest.is_empty() && a.columns.len() < 4 {
            let take = (1 + self.below(3) as usize).min(rest.len());
            let tiles = rest
                .drain(..take)
                .map(|m| Tile { members: vec![m], active: 0, height: if self.chance(0.5) { HeightSpec::Auto(1.0) } else { HeightSpec::Px(200.0) } })
                .collect();
            a.columns.push(TileColumn { width: self.width(), tiles });
        }
        a.strip_x = self.range(0.0, 2_000.0);
        a.focus = self.pick(members);
        a.saved_camera = self.chance(0.5).then(|| self.flat());
        a
    }
}

fn keys<T>(map: &BTreeMap<Pid, T>) -> Vec<Pid> {
    map.keys().copied().collect()
}

/// A random op against `scene`: mostly ones that apply, some that are refused.
pub fn random_op(rng: &mut Rng, scene: &Scene) -> SceneOp {
    let workspaces = keys(&scene.workspaces);
    let placements = keys(&scene.placements);
    let areas = keys(&scene.areas);
    let groups = keys(&scene.groups);
    let rooms = keys(&scene.rooms);
    let some = |rng: &mut Rng, items: &[Pid]| if rng.chance(0.93) { rng.pick(items).unwrap_or_else(|| rng.pid()) } else { rng.pid() };
    match rng.below(100) {
        0..=29 => {
            let pid = some(rng, &placements);
            let value = match rng.below(10) {
                0 | 1 => PlacementValue::Pos(rng.pos()),
                2 => PlacementValue::Natural(if rng.chance(0.95) { [rng.range(1.0, 2_000.0) as f32, rng.range(1.0, 2_000.0) as f32] } else { [0.0, 5.0] }),
                3 => PlacementValue::Depth(rng.range(0.0, 100.0) as f32),
                4 => PlacementValue::Orientation(rng.chance(0.7).then(|| rng.quat())),
                5 => PlacementValue::Pin(rng.chance(0.5).then(|| Pin { anchor: [rng.unit() as f32, rng.unit() as f32], scale: 1.0 })),
                6 => PlacementValue::Flags(PlacementFlags(rng.next() as u32 & PlacementFlags::KNOWN)),
                7 => PlacementValue::Group(rng.chance(0.6).then(|| some(rng, &groups))),
                8 => PlacementValue::Room(rng.chance(0.6).then(|| RoomMember { room: some(rng, &rooms), role: RoomRole::Wall })),
                _ => {
                    if rng.chance(0.5) {
                        PlacementValue::Summary(rng.summary())
                    } else {
                        PlacementValue::Content(rng.content())
                    }
                }
            };
            SceneOp::SetPlacement { pid, value }
        }
        30..=39 => {
            let pid = some(rng, &placements);
            let workspace = if rng.chance(0.7) { scene.placements.get(&pid).map_or_else(|| some(rng, &workspaces), |p| p.workspace) } else { some(rng, &workspaces) };
            let at = match rng.below(3) {
                0 => ZAt::Top,
                1 => ZAt::Bottom,
                _ => ZAt::Above(scene.workspaces.get(&workspace).and_then(|w| rng.pick(&w.z_order)).unwrap_or_else(|| rng.pid())),
            };
            SceneOp::Stack { pid, workspace, at }
        }
        40..=49 => {
            let pid = rng.pid();
            let workspace = some(rng, &workspaces);
            let is_area = rng.chance(0.15);
            let mut p = Placement::new(pid, workspace, if is_area { Content::Area } else { rng.content() }, rng.pos(), [rng.range(10.0, 900.0) as f32, rng.range(10.0, 900.0) as f32]);
            p.summary = rng.summary();
            p.flags = PlacementFlags(rng.next() as u32 & PlacementFlags::KNOWN);
            if rng.chance(0.2) {
                p.group = rng.pick(&groups);
            }
            let at = match scene.workspaces.get(&workspace).and_then(|w| rng.pick(&w.z_order)) {
                Some(below) if rng.chance(0.3) => ZAt::Above(below),
                _ => ZAt::Top,
            };
            let area = is_area.then(|| random_area(rng, pid));
            SceneOp::AddPlacement(Box::new(NewPlacement { placement: p, at, area, settings: rng.settings() }))
        }
        50..=55 => SceneOp::RemovePlacement(some(rng, &placements)),
        56..=65 => {
            let pid = some(rng, &workspaces);
            let members = scene.workspaces.get(&pid).map(|w| w.z_order.clone()).unwrap_or_default();
            let value = match rng.below(6) {
                0 => WorkspaceValue::Name(rng.text()),
                1 => WorkspaceValue::Order(rng.below(20) as i32 - 5),
                2 | 3 => WorkspaceValue::Cameras(rng.cameras()),
                4 => WorkspaceValue::Arrangement(Box::new(rng.arrangement(&members))),
                _ => {
                    if rng.chance(0.5) {
                        WorkspaceValue::View3d(View3d { working_plane: rng.range(-100.0, 100.0), selection_depth: rng.range(1.0, 100_000.0) })
                    } else {
                        WorkspaceValue::Physics(rng.chance(0.5))
                    }
                }
            };
            SceneOp::SetWorkspace { pid, value }
        }
        66..=67 => {
            let pid = rng.pid();
            let mut ws = Workspace::new(pid, "New", rng.below(10) as i32);
            ws.cameras = rng.cameras();
            SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: ws, settings: rng.settings() }))
        }
        68..=69 => SceneOp::RemoveWorkspace(some(rng, &workspaces)),
        70..=73 => {
            let pid = some(rng, &areas);
            SceneOp::SetArea(Box::new(random_area(rng, pid)))
        }
        74..=79 => match rng.below(3) {
            0 => SceneOp::AddGroup {
                group: Box::new(Group { pid: rng.pid(), parent: rng.chance(0.3).then(|| some(rng, &groups)), name: rng.chance(0.5).then(|| rng.text()), orientation: None }),
                settings: rng.settings(),
            },
            1 => SceneOp::RemoveGroup(some(rng, &groups)),
            _ => SceneOp::SetGroup(Box::new(Group { pid: some(rng, &groups), parent: rng.chance(0.2).then(|| some(rng, &groups)), name: Some(rng.text()), orientation: rng.chance(0.5).then(|| rng.quat()) })),
        },
        80..=84 => match rng.below(3) {
            0 => {
                let (pid, ws) = (rng.pid(), some(rng, &workspaces));
                SceneOp::AddRoom { room: Box::new(random_room(rng, pid, ws, None)), settings: rng.settings() }
            }
            1 => SceneOp::RemoveRoom(some(rng, &rooms)),
            _ => {
                let pid = some(rng, &rooms);
                let ws = scene.rooms.get(&pid).map_or_else(|| some(rng, &workspaces), |r| r.workspace);
                let parent = if rng.chance(0.2) { Some(some(rng, &rooms)) } else { None };
                SceneOp::SetRoom(Box::new(random_room(rng, pid, ws, parent)))
            }
        },
        85..=88 => {
            let key = Text::from(["DP-1 Dell", "eDP-1", "HDMI-A-1"][rng.below(3) as usize]);
            let output = rng.chance(0.8).then(|| Box::new(Output { workspace: rng.pick(&workspaces), history: (0..rng.below(4)).filter_map(|_| rng.pick(&workspaces)).collect() }));
            SceneOp::SetOutput { key, output }
        }
        _ => {
            let owners: Vec<Pid> = placements.iter().chain(&workspaces).copied().chain([Pid::NIL]).collect();
            let pid = some(rng, &owners);
            let key = Text::from(["a", "b", "theme", "card.fields"][rng.below(4) as usize]);
            SceneOp::Setting { pid, key, value: rng.chance(0.8).then(|| rng.value(0)) }
        }
    }
}

fn random_area(rng: &mut Rng, pid: Pid) -> Area {
    let points = |rng: &mut Rng, n: u64| -> Arc<[[f32; 2]]> { (0..n).map(|_| [rng.range(-200.0, 200.0) as f32, rng.range(-200.0, 200.0) as f32]).collect() };
    Area {
        pid,
        shape: match rng.below(4) {
            0 => Shape::Box,
            1 => Shape::Ellipse,
            2 => {
                let n = 3 + rng.below(10);
                Shape::Polygon(points(rng, n))
            }
            _ => {
                let n = 3 + rng.below(40);
                Shape::Freehand(points(rng, n))
            }
        },
        reach: match rng.below(3) {
            0 => Reach::Unlimited,
            1 => Reach::Square { radius: rng.range(0.0, 500.0) as f32 },
            _ => Reach::Shape { radius: rng.range(0.0, 500.0) as f32 },
        },
        depth: rng.chance(0.3).then(|| rng.range(0.0, 1_000.0) as f32),
        right_edge_outside: rng.chance(0.5),
        enabled: rng.chance(0.9),
    }
}

fn random_room(rng: &mut Rng, pid: Pid, workspace: Pid, parent: Option<Pid>) -> Room {
    Room { pid, workspace, name: rng.text(), home: rng.pos(), home_orient: rng.quat(), ambient: [0.2, 0.2, 0.25, 1.0], parent }
}

/// A valid scene built by ops: workspaces, groups, rooms, placements (some of them Areas),
/// settings.
pub fn seed_scene(rng: &mut Rng, workspaces: usize, placements: usize) -> Scene {
    let mut scene = Scene::new();
    let mut ws = Vec::new();
    for i in 0..workspaces {
        let pid = rng.pid();
        let mut w = Workspace::new(pid, &format!("Workspace {i}"), i as i32);
        w.cameras = rng.cameras();
        w.physics = rng.chance(0.3);
        scene.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: w, settings: rng.settings() }))).expect("workspace");
        ws.push(pid);
    }
    let mut groups = Vec::new();
    for _ in 0..2 {
        let pid = rng.pid();
        scene.apply(&SceneOp::AddGroup { group: Box::new(Group { pid, parent: None, name: None, orientation: None }), settings: vec![] }).expect("group");
        groups.push(pid);
    }
    let mut rooms = Vec::new();
    for w in &ws {
        let pid = rng.pid();
        scene.apply(&SceneOp::AddRoom { room: Box::new(random_room(rng, pid, *w, None)), settings: vec![] }).expect("room");
        rooms.push((pid, *w));
    }
    for _ in 0..placements {
        let pid = rng.pid();
        let workspace = rng.pick(&ws).unwrap_or(Pid(1));
        let is_area = rng.chance(0.1);
        let mut p = Placement::new(pid, workspace, if is_area { Content::Area } else { rng.content() }, rng.pos(), [rng.range(10.0, 900.0) as f32, rng.range(10.0, 900.0) as f32]);
        p.summary = rng.summary();
        if rng.chance(0.2) {
            p.group = rng.pick(&groups);
        }
        if rng.chance(0.2)
            && let Some((room, _)) = rooms.iter().find(|(_, w)| *w == workspace)
        {
            p.room = Some(RoomMember { room: *room, role: RoomRole::Content });
        }
        let area = is_area.then(|| random_area(rng, pid));
        scene
            .apply(&SceneOp::AddPlacement(Box::new(NewPlacement { placement: p, at: ZAt::Top, area, settings: rng.settings() })))
            .expect("placement");
    }
    for (i, w) in ws.iter().enumerate() {
        let members = scene.workspaces[w].z_order.clone();
        let arrangement = rng.arrangement(&members);
        scene.apply(&SceneOp::SetWorkspace { pid: *w, value: WorkspaceValue::Arrangement(Box::new(arrangement)) }).expect("arrangement");
        scene.apply(&SceneOp::SetOutput { key: Text::from(format!("output-{i}")), output: Some(Box::new(Output { workspace: Some(*w), history: vec![] })) }).expect("output");
    }
    scene
}

/// A batch of ops that apply to `scene` in order (refused ones are dropped), applied to it.
pub fn random_batch(rng: &mut Rng, scene: &mut Scene, group: UndoGroup) -> Batch {
    let mut ops = Vec::new();
    for _ in 0..1 + rng.below(4) {
        let op = random_op(rng, scene);
        if scene.apply(&op).is_ok() {
            ops.push(op);
        }
    }
    Batch { group, ops }
}

// ── a disk that crashes ──────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
struct MemFile {
    data: Vec<u8>,
    /// Bytes guaranteed to survive a crash.
    durable: usize,
}

/// The files of a simulated disk.
#[derive(Clone, Debug, Default)]
pub struct MemDisk {
    files: BTreeMap<String, MemFile>,
}

impl MemDisk {
    /// What survives a crash now: every file keeps its durable bytes and any prefix of the rest,
    /// sometimes followed by garbage where a write was torn.
    pub fn crash(&self, rng: &mut Rng) -> MemDisk {
        let mut out = MemDisk::default();
        for (name, file) in &self.files {
            let cut = file.durable + rng.below((file.data.len() - file.durable) as u64 + 1) as usize;
            let mut data = file.data[..cut].to_vec();
            if cut < file.data.len() && rng.chance(0.3) {
                data.extend((0..1 + rng.below(40)).map(|_| rng.next() as u8));
            }
            let durable = data.len();
            out.files.insert(name.clone(), MemFile { data, durable });
        }
        out
    }

    /// Flips one random bit among the durable bytes of a random file whose name starts with
    /// `prefix`; returns the file name.
    pub fn rot(&mut self, rng: &mut Rng, prefix: &str) -> Option<String> {
        let names: Vec<String> = self.files.iter().filter(|(n, f)| n.starts_with(prefix) && f.durable > 0).map(|(n, _)| n.clone()).collect();
        let name = names.get(rng.below(names.len() as u64) as usize)?.clone();
        let file = self.files.get_mut(&name)?;
        let at = rng.below(file.durable as u64) as usize;
        file.data[at] ^= 1 << rng.below(8);
        Some(name)
    }

    pub fn total_bytes(&self) -> usize {
        self.files.values().map(|f| f.data.len()).sum()
    }

    pub fn names(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }
}

/// [`Storage`] over a [`MemDisk`] shared with the test.
#[derive(Clone, Debug)]
pub struct MemStorage {
    pub disk: Arc<Mutex<MemDisk>>,
    current: Option<String>,
}

impl MemStorage {
    pub fn new(disk: MemDisk) -> MemStorage {
        MemStorage { disk: Arc::new(Mutex::new(disk)), current: None }
    }

    pub fn snapshot_of_disk(&self) -> MemDisk {
        self.disk.lock().map(|d| d.clone()).unwrap_or_default()
    }

    fn with<T>(&self, f: impl FnOnce(&mut MemDisk) -> T) -> io::Result<T> {
        let mut disk = self.disk.lock().map_err(|_| io::Error::other("poisoned"))?;
        Ok(f(&mut disk))
    }
}

fn parse(name: &str, prefix: &str, suffix: &str) -> Option<u64> {
    name.strip_prefix(prefix)?.strip_suffix(suffix)?.parse().ok()
}

impl Storage for MemStorage {
    fn list(&self) -> io::Result<Listing> {
        self.with(|d| {
            let mut out = Listing::default();
            for name in d.files.keys() {
                if let Some(n) = parse(name, "snapshot-", ".scene") {
                    out.snapshots.push(n);
                } else if let Some(n) = parse(name, "journal-", ".log") {
                    out.segments.push(n);
                }
            }
            out
        })
    }

    fn read_snapshot(&self, seq: u64) -> io::Result<Vec<u8>> {
        self.with(|d| d.files.get(&format!("snapshot-{seq:020}.scene")).map(|f| f.data.clone()))?
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn read_segment(&self, base: u64) -> io::Result<Vec<u8>> {
        self.with(|d| d.files.get(&format!("journal-{base:020}.log")).map(|f| f.data.clone()))?
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn begin_segment(&mut self, base: u64, header: &[u8]) -> io::Result<()> {
        let name = format!("journal-{base:020}.log");
        self.with(|d| d.files.insert(name.clone(), MemFile { data: header.to_vec(), durable: header.len() }))?;
        self.current = Some(name);
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        let name = self.current.clone().ok_or_else(|| io::Error::other("no segment"))?;
        self.with(|d| d.files.get_mut(&name).map(|f| f.data.extend_from_slice(bytes)))?.ok_or_else(|| io::Error::other("segment vanished"))
    }

    fn sync(&mut self) -> io::Result<()> {
        let Some(name) = self.current.clone() else { return Ok(()) };
        self.with(|d| {
            if let Some(f) = d.files.get_mut(&name) {
                f.durable = f.data.len();
            }
        })
    }

    fn remove_segment(&mut self, base: u64) -> io::Result<()> {
        self.with(|d| d.files.remove(&format!("journal-{base:020}.log")).map(|_| ()))?.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn remove_snapshot(&mut self, seq: u64) -> io::Result<()> {
        self.with(|d| d.files.remove(&format!("snapshot-{seq:020}.scene")).map(|_| ()))?.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn snapshot_writer(&self) -> Box<dyn SnapshotWriter> {
        Box::new(MemSnapshotWriter { disk: Arc::clone(&self.disk) })
    }
}

struct MemSnapshotWriter {
    disk: Arc<Mutex<MemDisk>>,
}

impl SnapshotWriter for MemSnapshotWriter {
    fn write(&mut self, seq: u64, bytes: &[u8]) -> io::Result<()> {
        let mut disk = self.disk.lock().map_err(|_| io::Error::other("poisoned"))?;
        disk.files.insert(format!("snapshot-{seq:020}.scene"), MemFile { data: bytes.to_vec(), durable: bytes.len() });
        Ok(())
    }
}
