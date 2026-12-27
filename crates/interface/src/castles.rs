use crate::canvas_host::checkpoint::fragment;
use std::collections::{BTreeSet, HashMap};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use lince_components::castles::{CastleEntry, CastleOp, Castles, MAX_ITEMS, check_name, selection};
use lince_content::jobs::Poster;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_scene::spatial::{MATERIAL_KEY, MaterialSpec};
use lince_scene::{
    Content, Group, Pid, Placement, Scene, Text, Value, Visibility, Workspace, WorldPos,
};

use crate::adding::{Adder, NewItem, Request, World3d};

pub const DIR: &str = "workspaces/custom-castles";
pub const EXT: &str = "castle";
pub const MAX_FILE: u64 = 4 << 20;
pub const MAX_FILES: usize = 256;
pub const MAX_TOTAL: u64 = 32 << 20;
const FORMAT: i64 = 1;
const NAME_KEY: &str = "castle.name";
const FORMAT_KEY: &str = "castle.format";

#[derive(Debug)]
pub struct Captured {
    pub scene: Scene,
    pub items: usize,
    pub left_out: usize,
}

fn root_group(scene: &Scene, mut g: Pid) -> Pid {
    for _ in 0..64 {
        match scene.groups.get(&g).and_then(|x| x.parent) {
            Some(p) if p != g => g = p,
            _ => break,
        }
    }
    g
}

fn owner_of(content: &Content) -> Option<Pid> {
    match content {
        Content::Member { owner, .. }
        | Content::Record {
            owner: Some(owner), ..
        } => Some(*owner),
        _ => None,
    }
}

fn areas_named(scene: &Scene, v: &Value, out: &mut Vec<Pid>) {
    match v {
        Value::Pid(p) if scene.areas.contains_key(p) => out.push(*p),
        Value::List(items) => items.iter().for_each(|x| areas_named(scene, x, out)),
        _ => {}
    }
}

pub fn capture(scene: &Scene, selected: &[Pid], name: &str) -> Result<Captured, String> {
    capture_in(scene, selected, name, Pid::generate())
}

fn capture_in(scene: &Scene, selected: &[Pid], name: &str, ws: Pid) -> Result<Captured, String> {
    let mut set: BTreeSet<Pid> = selected
        .iter()
        .copied()
        .filter(|p| scene.placements.contains_key(p))
        .collect();
    if set.is_empty() {
        return Err("None of the selected items is saved yet".into());
    }
    loop {
        let before = set.len();
        let mut joins: Vec<Pid> = set
            .iter()
            .filter_map(|p| scene.placements.get(p).and_then(|p| owner_of(&p.content)))
            .filter(|o| scene.placements.contains_key(o))
            .collect();
        for pid in &set {
            for (_, v) in scene.settings_of(*pid) {
                areas_named(scene, v, &mut joins);
            }
        }
        let families: BTreeSet<Pid> = set
            .iter()
            .filter_map(|p| scene.placements.get(p)?.group)
            .map(|g| root_group(scene, g))
            .collect();
        for p in scene.placements.values() {
            if set.contains(&p.pid) {
                continue;
            }
            let child = owner_of(&p.content).is_some_and(|o| set.contains(&o));
            let family = p
                .group
                .is_some_and(|g| families.contains(&root_group(scene, g)));
            if child || family {
                joins.push(p.pid);
            }
        }
        set.extend(joins);
        if set.len() > MAX_ITEMS {
            return Err(format!(
                "A Castle holds at most {MAX_ITEMS} items; these come with {} (their Areas, layout children and groups)",
                set.len()
            ));
        }
        if set.len() == before {
            break;
        }
    }
    let windows: Vec<Pid> = set
        .iter()
        .copied()
        .filter(|p| {
            matches!(
                scene.placements.get(p).map(|p| &p.content),
                Some(Content::Program { .. })
            )
        })
        .collect();
    for p in &windows {
        set.remove(p);
    }
    let orphans: Vec<Pid> = set
        .iter()
        .copied()
        .filter(|p| {
            scene
                .placements
                .get(p)
                .and_then(|p| owner_of(&p.content))
                .is_some_and(|o| !set.contains(&o))
        })
        .collect();
    for p in &orphans {
        set.remove(p);
    }
    if set.is_empty() {
        return Err("Program windows are not saved in a Castle".into());
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in set
        .iter()
        .filter_map(|p| scene.placements.get(p))
        .filter(|p| p.pin.is_none())
    {
        let c = p.pos.to_units();
        for axis in 0..2 {
            lo[axis] = lo[axis].min(c[axis] - f64::from(p.natural[axis]) / 2.0);
            hi[axis] = hi[axis].max(c[axis] + f64::from(p.natural[axis]) / 2.0);
        }
    }
    let centre = if lo[0].is_finite() {
        [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0]
    } else {
        [0.0, 0.0]
    };

    let mut castle = Scene::new();
    let mut workspace = Workspace::new(ws, name, 0);
    let mut order: Vec<Pid> = scene
        .workspaces_in_order()
        .iter()
        .flat_map(|w| w.z_order.iter().copied())
        .filter(|p| set.contains(p))
        .collect();
    let stacked: BTreeSet<Pid> = order.iter().copied().collect();
    order.extend(set.iter().copied().filter(|p| !stacked.contains(p)));
    let mut groups: BTreeSet<Pid> = BTreeSet::new();
    for pid in &order {
        let Some(src) = scene.placements.get(pid) else {
            continue;
        };
        let mut p = src.clone();
        p.workspace = ws;
        let at = src.pos.to_units();
        p.pos = if src.pin.is_some() {
            WorldPos::ORIGIN
        } else {
            WorldPos::from_units([at[0] - centre[0], at[1] - centre[1], at[2]])
        };
        p.room = None;
        if let Visibility::Reveal { trigger, .. } = p.visibility
            && !set.contains(&trigger)
        {
            p.visibility = Visibility::Always;
        }
        if let Some(mut g) = p.group {
            for _ in 0..64 {
                if !groups.insert(g) {
                    break;
                }
                match scene.groups.get(&g).and_then(|x| x.parent) {
                    Some(parent) => g = parent,
                    None => break,
                }
            }
        }
        if let Some(a) = scene.areas.get(pid) {
            castle.areas.insert(*pid, a.clone());
        }
        if let Some(record) = scene.spatial.get(pid) {
            castle.spatial.insert(*pid, record.clone());
        }
        for (k, v) in scene.settings_of(*pid) {
            if &**k == crate::sands::key::LOCAL_TARGET
                && !matches!(v, Value::Pid(to) if set.contains(to))
            {
                return Err(
                    "Include the local target in the selection or disconnect it first.".into(),
                );
            }
            if &**k == MATERIAL_KEY
                && let Value::Pid(m) = v
                && let Some(material) = scene.materials.get(m)
            {
                castle.materials.insert(
                    *m,
                    MaterialSpec {
                        workspace: ws,
                        ..material.clone()
                    },
                );
            }
            castle.settings.insert((*pid, k.clone()), v.clone());
        }
        workspace.z_order.push(*pid);
        castle.placements.insert(*pid, p);
    }
    for g in groups {
        if let Some(group) = scene.groups.get(&g) {
            castle.groups.insert(g, group.clone());
            for (k, v) in scene.settings_of(g) {
                castle.settings.insert((g, k.clone()), v.clone());
            }
        }
    }
    castle.workspaces.insert(ws, workspace);
    castle.settings.insert(
        (Pid::NIL, Text::from(NAME_KEY)),
        Value::Text(Text::from(name)),
    );
    castle
        .settings
        .insert((Pid::NIL, Text::from(FORMAT_KEY)), Value::Int(FORMAT));
    castle
        .check()
        .map_err(|e| format!("the capture is not consistent: {e}"))?;
    Ok(Captured {
        items: castle.placements.len(),
        scene: castle,
        left_out: windows.len(),
    })
}

#[derive(Debug)]
pub struct Castle {
    pub name: Arc<str>,
    pub scene: Scene,
}

pub(crate) struct LibraryData {
    pub bytes: Vec<u8>,
    extension: &'static str,
}

pub(crate) fn library_data(castle: &Scene) -> LibraryData {
    match fragment::encode(castle) {
        Some(bytes) => LibraryData {
            bytes,
            extension: "lingua",
        },
        None => LibraryData {
            bytes: encode(castle),
            extension: EXT,
        },
    }
}

pub fn encode(castle: &Scene) -> Vec<u8> {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    lince_journal::snapshot::encode(castle, 0, ms)
}

pub fn decode(bytes: &[u8]) -> Result<Castle, String> {
    if bytes.len() as u64 > MAX_FILE {
        return Err("The Castle file is larger than 4 MiB".into());
    }
    let loaded = lince_journal::snapshot::decode(bytes).ok_or("This is not a Castle file")?;
    if !loaded.complete || !loaded.notices.is_empty() {
        return Err(format!(
            "The Castle file is damaged{}",
            loaded
                .notices
                .first()
                .map_or(String::new(), |n| format!(": {n}"))
        ));
    }
    let scene = loaded.scene;
    if !matches!(
        scene.settings.get(&(Pid::NIL, Text::from(FORMAT_KEY))),
        Some(Value::Int(FORMAT))
    ) {
        return Err("The Castle file is of a format this version does not know".into());
    }
    let name = match scene.settings.get(&(Pid::NIL, Text::from(NAME_KEY))) {
        Some(Value::Text(t)) => check_name(t).map_err(String::from)?,
        _ => return Err("The Castle file has no name".into()),
    };
    if scene.placements.len() > MAX_ITEMS || scene.placements.is_empty() {
        return Err(format!("A Castle holds 1 to {MAX_ITEMS} items"));
    }
    if scene.workspaces.len() != 1 {
        return Err("The Castle file is damaged: it must stack its items once".into());
    }
    scene
        .check()
        .map_err(|e| format!("The Castle file is damaged: {e}"))?;
    Ok(Castle { name, scene })
}

pub fn instantiate(castle: &Scene) -> (Vec<NewItem>, Vec<Group>, World3d) {
    let mut new: HashMap<Pid, Pid> = HashMap::new();
    for pid in castle
        .placements
        .keys()
        .chain(castle.groups.keys())
        .chain(castle.materials.keys())
    {
        new.insert(*pid, Pid::generate());
    }
    let map = |p: Pid| new.get(&p).copied();
    let remap_value = |v: &Value| -> Value {
        fn go(v: &Value, map: &dyn Fn(Pid) -> Option<Pid>) -> Value {
            match v {
                Value::Pid(p) => Value::Pid(map(*p).unwrap_or(*p)),
                Value::List(items) => Value::List(items.iter().map(|x| go(x, map)).collect()),
                other => other.clone(),
            }
        }
        go(v, &map)
    };
    let order: Vec<Pid> = castle
        .workspaces
        .values()
        .next()
        .map(|w| w.z_order.clone())
        .unwrap_or_default();
    let names = |p: &Placement| -> Vec<Pid> {
        let mut out: Vec<Pid> = owner_of(&p.content).into_iter().collect();
        if let Visibility::Reveal { trigger, .. } = p.visibility {
            out.push(trigger);
        }
        out.retain(|x| castle.placements.contains_key(x));
        out
    };
    let mut placed: BTreeSet<Pid> = BTreeSet::new();
    let mut sorted: Vec<Pid> = Vec::with_capacity(order.len());
    let mut left = order;
    while !left.is_empty() {
        let before = left.len();
        left.retain(|pid| {
            let Some(p) = castle.placements.get(pid) else {
                return false;
            };
            if names(p).iter().all(|x| placed.contains(x)) {
                placed.insert(*pid);
                sorted.push(*pid);
                false
            } else {
                true
            }
        });
        if left.len() == before {
            sorted.append(&mut left);
        }
    }
    let mut items = Vec::with_capacity(sorted.len());
    let mut world = World3d {
        materials: castle
            .materials
            .values()
            .map(|m| MaterialSpec {
                pid: new[&m.pid],
                workspace: Pid::NIL,
                ..m.clone()
            })
            .collect(),
        records: Vec::new(),
    };
    for pid in sorted {
        let Some(src) = castle.placements.get(&pid) else {
            continue;
        };
        if matches!(src.content, Content::Program { .. }) {
            continue;
        }
        let mut p = src.clone();
        p.pid = map(pid).unwrap_or_else(Pid::generate);
        p.workspace = Pid::NIL;
        p.room = None;
        p.content = match &src.content {
            Content::Member { owner, key, record } => match map(*owner) {
                Some(o) => Content::Member {
                    owner: o,
                    key: *key,
                    record: record.clone(),
                },
                None => continue,
            },
            Content::Record { record, owner } => Content::Record {
                record: record.clone(),
                owner: owner.and_then(map),
            },
            other => other.clone(),
        };
        if let Visibility::Reveal { trigger, hide_ms } = src.visibility {
            p.visibility = match map(trigger) {
                Some(t) => Visibility::Reveal {
                    trigger: t,
                    hide_ms,
                },
                None => Visibility::Always,
            };
        }
        p.group = src.group.and_then(map);
        let area = castle.areas.get(&pid).map(|a| lince_scene::Area {
            pid: p.pid,
            ..a.clone()
        });
        let settings = castle
            .settings_of(pid)
            .filter(|(key, _)| &***key != crate::canvas_host::SAVED_ID)
            .map(|(k, v)| {
                let value = if &**k == crate::sands::key::LOCAL_TARGET {
                    Value::Pid(match v {
                        Value::Pid(id) => map(*id).unwrap_or(Pid::NIL),
                        _ => Pid::NIL,
                    })
                } else {
                    remap_value(v)
                };
                (k.clone(), value)
            })
            .collect();
        if let Some(record) = castle.spatial.get(&pid) {
            world.records.push((p.pid, record.clone()));
        }
        items.push(NewItem {
            placement: p,
            area,
            settings,
        });
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut done: BTreeSet<Pid> = BTreeSet::new();
    let mut pending: Vec<&Group> = castle.groups.values().collect();
    while !pending.is_empty() {
        let before = pending.len();
        pending.retain(|g| {
            if g.parent
                .is_none_or(|p| done.contains(&p) || !castle.groups.contains_key(&p))
            {
                done.insert(g.pid);
                groups.push(Group {
                    pid: new[&g.pid],
                    parent: g.parent.and_then(map),
                    name: g.name.clone(),
                    orientation: g.orientation,
                });
                false
            } else {
                true
            }
        });
        if pending.len() == before {
            for g in pending.drain(..) {
                groups.push(Group {
                    pid: new[&g.pid],
                    parent: None,
                    name: g.name.clone(),
                    orientation: g.orientation,
                });
            }
        }
    }
    (items, groups, world)
}

#[derive(Clone, Debug)]
pub struct Library {
    dir: PathBuf,
}

fn plain_name(file: &str) -> bool {
    !file.is_empty()
        && file.len() <= 200
        && !file.starts_with('.')
        && file
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && Path::new(file)
            .extension()
            .is_some_and(|e| e == EXT || e == "lingua")
}

fn file_name(name: &str, ext: &str) -> String {
    let mut stem: String = name
        .chars()
        .filter_map(|c| {
            if c.is_ascii_alphanumeric() {
                Some(c.to_ascii_lowercase())
            } else if c.is_whitespace() || c == '-' || c == '_' {
                Some('-')
            } else {
                None
            }
        })
        .collect();
    stem.truncate(48);
    let stem = stem.trim_matches('-');
    let tail = format!("{:08x}", Pid::generate().0 as u32);
    if stem.is_empty() {
        format!("castle-{tail}.{ext}")
    } else {
        format!("{stem}-{tail}.{ext}")
    }
}

impl Library {
    pub fn new(data: &Path) -> Library {
        Library {
            dir: data.join(DIR),
        }
    }

    #[cfg(test)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn files(&self) -> io::Result<Vec<(String, u64, PathBuf)>> {
        let mut out = Vec::new();
        let rd = match std::fs::read_dir(&self.dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e),
        };
        for entry in rd.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_file() && plain_name(&name) {
                out.push((name, meta.len(), entry.path()));
            }
        }
        out.sort();
        Ok(out)
    }

    pub fn list(&self) -> io::Result<Vec<CastleEntry>> {
        let mut out = Vec::new();
        for (file, bytes, _) in self.files()? {
            if bytes > MAX_FILE {
                continue;
            }
            if let Ok(c) = self.load(&file) {
                out.push(CastleEntry {
                    file: Arc::from(file),
                    name: c.name,
                    items: c.scene.placements.len() as u32,
                    bytes,
                });
            }
        }
        Ok(out)
    }

    #[cfg(test)]
    pub fn save(&self, name: &Arc<str>, data: &[u8], items: u32) -> Result<CastleEntry, String> {
        self.save_if(
            name,
            &LibraryData {
                bytes: data.to_vec(),
                extension: EXT,
            },
            items,
            || true,
        )
    }

    pub(crate) fn save_if(
        &self,
        name: &Arc<str>,
        encoded: &LibraryData,
        items: u32,
        live: impl FnOnce() -> bool,
    ) -> Result<CastleEntry, String> {
        let data = &encoded.bytes;
        if data.len() as u64 > MAX_FILE {
            return Err(format!(
                "“{name}” would take {} KiB; a Castle file holds at most 4 MiB",
                data.len().div_ceil(1024)
            ));
        }
        let files = self
            .files()
            .map_err(|e| format!("The Castles directory cannot be read: {e}"))?;
        if files.len() >= MAX_FILES {
            return Err(format!(
                "There are {MAX_FILES} Castles already; delete one first"
            ));
        }
        let total: u64 = files.iter().map(|(_, b, _)| *b).sum();
        if total + data.len() as u64 > MAX_TOTAL {
            return Err(
                "The Castles would take more than 32 MiB together; delete one first".into(),
            );
        }
        let root = self.dir.parent().ok_or("Missing Castle directory.")?;
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let dir = crate::private::root(root)
            .and_then(|d| crate::private::create(&d, "custom-castles", false))
            .map_err(|e| e.to_string())?;
        let file = file_name(name, encoded.extension);
        let tmp = format!(".{file}.tmp");
        crate::private::replace_checked(
            &dir,
            &file,
            &tmp,
            |f| f.write_all(data),
            || {
                if !live() {
                    return Err(io::Error::other(
                        "Workspace request expired or the pieces changed",
                    ));
                }
                if crate::private::read(&dir, &file).is_ok() {
                    return Err(io::Error::other("Castle file name already taken."));
                }
                Ok(())
            },
        )
        .map_err(|e| format!("“{name}” could not be written: {e}"))?;
        Ok(CastleEntry {
            file: Arc::from(file),
            name: name.clone(),
            items,
            bytes: data.len() as u64,
        })
    }

    pub fn load(&self, file: &str) -> Result<Castle, String> {
        self.load_checked(file, None)
    }

    pub(crate) fn load_checked(
        &self,
        file: &str,
        expected: Option<blake3::Hash>,
    ) -> Result<Castle, String> {
        if !plain_name(file) {
            return Err("That is not a Castle of this library".into());
        }
        let root = self.dir.parent().ok_or("Missing library.")?;
        let source = crate::private::root(root)
            .and_then(|d| crate::private::subdir(&d, "custom-castles"))
            .and_then(|d| crate::private::read(&d, file))
            .map_err(|_| "That Castle is gone.")?;
        let meta = source.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() > MAX_FILE {
            return Err("Choose a regular Castle file under 4 MiB.".into());
        }
        let mut data = Vec::new();
        source
            .take(MAX_FILE + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if expected.is_some_and(|hash| blake3::hash(&data) != hash) {
            return Err("The Castle file changed. Review it by hand.".into());
        }
        if file.ends_with(".lingua") {
            fragment::decode(&data)
        } else {
            decode(&data)
        }
    }

    pub fn delete(&self, file: &str) -> Result<(), String> {
        if !plain_name(file) {
            return Err("That is not a Castle of this library".into());
        }
        let root = self.dir.parent().ok_or("Missing library.")?;
        let result = crate::private::root(root)
            .and_then(|d| crate::private::subdir(&d, "custom-castles"))
            .and_then(|dir| {
                #[cfg(unix)]
                {
                    rustix::fs::unlinkat(&dir, file, rustix::fs::AtFlags::empty())?;
                    dir.sync_all()
                }
                #[cfg(windows)]
                cap_primitives::fs::remove_file(&dir, Path::new(file))
            });
        match result {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("The Castle could not be deleted: {e}")),
        }
    }
}

fn save(
    library: &Library,
    read: &mut ReadScene,
    pids: &[Pid],
    name: &Arc<str>,
) -> Result<Arc<str>, String> {
    let scene = read().ok_or("The saved scene could not be read")?;
    let expected = review(&scene, pids)?.digest;
    let c = capture(&scene, pids, name)?;
    let entry = library.save_if(name, &library_data(&c.scene), c.items as u32, || {
        read().is_some_and(|latest| review(&latest, pids).is_ok_and(|p| p.digest == expected))
    })?;
    let windows = match c.left_out {
        0 => String::new(),
        1 => " (1 program window left out)".into(),
        n => format!(" ({n} program windows left out)"),
    };
    Ok(Arc::from(format!(
        "Saved “{}”: {} items{windows}",
        entry.name, entry.items
    )))
}

pub(crate) fn review(scene: &Scene, pids: &[Pid]) -> Result<selection::Preview, String> {
    let ws = pids
        .first()
        .and_then(|id| scene.placements.get(id))
        .ok_or("Choose saved items in this workspace")?
        .workspace;
    if pids
        .iter()
        .any(|id| scene.placements.get(id).is_none_or(|p| p.workspace != ws))
    {
        return Err("The selection changed workspace or was removed".into());
    }
    let c = capture_in(scene, pids, "Preview", ws)?;
    let mut hash = blake3::Hasher::new();
    hash.update(&lince_journal::snapshot::encode(&c.scene, 0, 0));
    let mut refs = Vec::new();
    let mut broadcasts = Vec::new();
    let mut extra = Vec::new();
    for id in c.scene.placements.keys() {
        let p = &scene.placements[id];
        if p.workspace != ws {
            return Err("A linked item belongs to another workspace".into());
        }
        for x in p.pos.to_units() {
            hash.update(&x.to_le_bytes());
        }
        if !pids.contains(id) {
            extra.push(
                p.summary
                    .title
                    .as_ref()
                    .chars()
                    .take(20)
                    .collect::<String>(),
            );
        }
        if matches!(
            p.content,
            Content::Record { .. } | Content::Member { .. } | Content::Portal { .. }
        ) {
            refs.push(p.summary.title.to_string());
        }
        if let Some(Value::Text(name)) = scene
            .settings
            .get(&(*id, crate::sands::key::TOGGLES.into()))
            && !name.is_empty()
            && !scene
                .settings
                .contains_key(&(*id, crate::sands::key::LOCAL_TARGET.into()))
        {
            broadcasts.push(name.to_string());
        }
    }
    let mut summary = format!("{} items · Local library", c.items);
    if !extra.is_empty() {
        summary.push_str(&format!(
            " · +{} including {}",
            extra.len(),
            extra.join(", ")
        ));
    }
    if !refs.is_empty() {
        summary.push_str(&format!(" · Live references to {}", refs.join(", ")));
    }
    if !broadcasts.is_empty() {
        summary.push_str(&format!(" · Broadcasts to {}", broadcasts.join(", ")));
    }
    if c.left_out > 0 {
        summary.push_str(&format!(" · {} windows omitted", c.left_out));
    }
    Ok(selection::Preview {
        digest: *hash.finalize().as_bytes(),
        summary: summary.into(),
    })
}

fn selection_preview(
    scene: &Scene,
    ids: &[Pid],
    workspace: Option<Pid>,
    windows: &[(u32, Arc<str>)],
) -> Result<selection::Preview, String> {
    let mut preview = review(scene, ids)?;
    if workspace.is_some_and(|ws| scene.placements[&ids[0]].workspace != ws) {
        return Err("The selection is in another workspace".into());
    }
    if !windows.is_empty() {
        let mut hash = blake3::Hasher::new();
        hash.update(&preview.digest);
        for (id, _) in windows {
            hash.update(&id.to_le_bytes());
        }
        preview.digest = *hash.finalize().as_bytes();
        let titles = windows
            .iter()
            .map(|(_, name)| name.as_ref())
            .collect::<Vec<_>>()
            .join(", ");
        preview.summary = format!("{} · Windows left out · {titles}", preview.summary).into();
    }
    Ok(preview)
}

pub enum Job {
    Review {
        request: selection::Request,
        pids: Vec<Pid>,
        workspace: Option<Pid>,
        windows: Vec<(u32, Arc<str>)>,
    },
    Copy {
        file: Arc<str>,
        near: Pid,
    },
    Save {
        name: Arc<str>,
        pids: Vec<Pid>,
    },
    Add {
        file: Arc<str>,
    },
    Delete {
        file: Arc<str>,
    },
    Refresh,
}

pub type ReadScene = Box<dyn FnMut() -> Option<Scene> + Send>;

pub type Declare = Arc<dyn Fn(&mut World, ItemId, &NewItem) + Send + Sync>;

#[derive(Clone, Debug)]
pub struct Worker {
    tx: mpsc::Sender<Job>,
}

impl Worker {
    pub fn spawn(
        library: Library,
        mut read: ReadScene,
        adder: Adder,
        poster: Poster,
        view: u32,
        declare: Declare,
        start: Box<dyn FnOnce() + Send>,
    ) -> io::Result<Worker> {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("castles".into())
            .spawn(move || {
                start();
                let list = |library: &Library| library.list().unwrap_or_default();
                while let Ok(job) = rx.recv() {
                    let near = match &job {
                        Job::Copy { near, .. } => Some(*near),
                        _ => None,
                    };
                    match job {
                        Job::Refresh => Castles::post_list(&poster, list(&library)),
                        Job::Delete { file } => {
                            let r = library
                                .delete(&file)
                                .map(|()| Arc::from("Deleted"))
                                .map_err(Arc::from);
                            Castles::post_list(&poster, list(&library));
                            Castles::post_done(&poster, r);
                        }
                        Job::Review {
                            request,
                            pids,
                            workspace,
                            windows,
                        } => {
                            use selection::State;
                            let result = (|| -> Result<State, String> {
                                let scene = read().ok_or("The saved scene could not be read")?;
                                let preview =
                                    selection_preview(&scene, &pids, workspace, &windows)?;
                                let Some((name, expected)) = request.commit else {
                                    return Ok(State::Ready(preview));
                                };
                                if preview.digest != expected {
                                    return Err(format!(
                                        "Contents changed. Review {} before saving.",
                                        preview.summary
                                    ));
                                }
                                let captured = capture(&scene, &pids, &name)?;
                                let entry = library.save_if(
                                    &name,
                                    &library_data(&captured.scene),
                                    captured.items as u32,
                                    || {
                                        read().is_some_and(|latest| {
                                            selection_preview(&latest, &pids, workspace, &windows)
                                                .is_ok_and(|p| p.digest == expected)
                                        })
                                    },
                                )?;
                                Castles::post_list(&poster, list(&library));
                                Ok(State::Saved(entry))
                            })()
                            .unwrap_or_else(|e| State::Failed(e.into()));
                            poster.post(move |w: &mut World| {
                                if matches!(result, State::Saved(_)) {
                                    w.report_operation(0, "save a custom Castle");
                                }
                                if w.rt.signal_alive(request.reply.id) {
                                    use lince_content::reactive::RtExt;
                                    w.set(request.reply, result);
                                } else if let State::Failed(message) = result {
                                    w.notices.push(message);
                                }
                            });
                        }
                        Job::Save { name, pids } => {
                            let r = save(&library, &mut read, &pids, &name);
                            if r.is_ok() {
                                poster.post(|w: &mut World| {
                                    w.report_operation(0, "save a custom Castle")
                                });
                            }
                            Castles::post_list(&poster, list(&library));
                            Castles::post_done(&poster, r.map_err(Arc::from));
                        }
                        Job::Add { file } | Job::Copy { file, .. } => match library.load(&file) {
                            Err(e) => Castles::post_done(&poster, Err(Arc::from(e))),
                            Ok(c) => {
                                let (items, groups, world) = instantiate(&c.scene);
                                let declare = declare.clone();
                                let name = c.name.clone();
                                let kept = items.clone();
                                let copy = near.and_then(|id| {
                                    let scene = read()?;
                                    let ws = scene.placements.get(&id)?.workspace;
                                    let mut size = [0f64; 2];
                                    for n in &items {
                                        for (k, v) in size.iter_mut().enumerate() {
                                            *v = v.max(
                                                n.placement.natural[k] as f64
                                                    + 2. * n.placement.pos.to_units()[k].abs(),
                                            );
                                        }
                                    }
                                    let at =
                                        crate::canvas_host::desk::free(&scene, ws, Some(id), size);
                                    Some((ws, id, at))
                                });
                                if near.is_some() && copy.is_none() {
                                    Castles::post_done(
                                        &poster,
                                        Err("The original is no longer here".into()),
                                    );
                                    continue;
                                }
                                let sent = adder.send_at(
                                    copy.map(|(_, _, at)| at),
                                    Request {
                                        items,
                                        groups,
                                        world,
                                        view,
                                        poster: poster.clone(),
                                        done: Box::new(
                                            move |w: &mut World, ids: &[Option<ItemId>]| {
                                                for (n, id) in kept.iter().zip(ids) {
                                                    if let Some(item) = *id {
                                                        declare(w, item, n);
                                                    }
                                                }
                                                let placed =
                                                    ids.iter().filter(|i| i.is_some()).count();
                                                if placed > 0 {
                                                    w.report_operation(0, "add a custom Castle");
                                                    if let Some((ws, original, _)) = copy {
                                                        crate::canvas_host::desk::show_copy(
                                                            w, ws, original, &kept,
                                                        );
                                                    }
                                                }
                                                if let Some(castles) = w.ext::<Castles>() {
                                                    castles.done(
                                                        w,
                                                        Ok(Arc::from(format!(
                                                            "Added “{name}”: {placed} items"
                                                        ))),
                                                    );
                                                }
                                            },
                                        ),
                                    },
                                );
                                if !sent {
                                    Castles::post_done(
                                        &poster,
                                        Err(Arc::from("The canvas has stopped")),
                                    );
                                }
                            }
                        },
                    }
                }
            })?;
        Ok(Worker { tx })
    }

    pub fn send(&self, job: Job) -> bool {
        self.tx.send(job).is_ok()
    }
}

pub type Resolve = Rc<dyn Fn(Vec<ItemId>, Box<dyn FnOnce(Vec<Option<Pid>>) + Send>)>;

fn selection_items(w: &World, items: &[ItemId]) -> Vec<ItemId> {
    let mut wanted: Vec<_> = items
        .iter()
        .map(|&id| w.items.get(&id).and_then(|it| it.owner).unwrap_or(id))
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    wanted
}

pub fn drain(w: &mut World, castles: Rc<Castles>, worker: Worker, resolve: Resolve) {
    w.set_ext(Rc::new(lince_component_hosts::SaveCastle(selection::open)));
    let place = worker.clone();
    w.set_ext(Rc::new(selection::PlaceCopy(Rc::new(
        move |w, file, item| {
            if let Some(near) = w.ext::<crate::areas::Placed>().and_then(|m| m.pid_of(item))
                && place.send(Job::Copy { file, near })
            {
                return;
            }
            w.notices.push("Could not place the copy".into());
        },
    ))));
    let (inspect, resolve_review) = (worker.clone(), resolve.clone());
    w.set_ext(Rc::new(selection::Host(Rc::new(
        move |w: &mut World, request: selection::Request| {
            let wanted = selection_items(w, &request.items);
            let workspace = crate::workspace::active(w);
            let windows = crate::workspace::selected_windows(w);
            let worker = inspect.clone();
            let poster = w.poster();
            let reply = request.reply;
            resolve_review(
                wanted,
                Box::new(move |ids| {
                    let error = match ids.into_iter().collect::<Option<Vec<_>>>() {
                        None => "An item is no longer available",
                        Some(pids) => {
                            if worker.send(Job::Review {
                                request,
                                pids,
                                workspace,
                                windows,
                            }) {
                                return;
                            }
                            "The Castle library is unavailable"
                        }
                    };
                    poster.post(move |w: &mut World| {
                        use lince_content::reactive::RtExt;
                        if w.rt.signal_alive(reply.id) {
                            w.set(reply, selection::State::Failed(error.into()));
                        }
                    });
                }),
            );
        },
    ))));
    w.on_turn_end(Rc::new(move |w: &mut World| {
        for op in castles.take_ops() {
            match op {
                CastleOp::Save { name, items } => {
                    let wanted = selection_items(w, &items);
                    let worker = worker.clone();
                    resolve(
                        wanted,
                        Box::new(move |pids: Vec<Option<Pid>>| {
                            let pids = pids
                                .into_iter()
                                .collect::<Option<Vec<Pid>>>()
                                .unwrap_or_default();
                            worker.send(Job::Save { name, pids });
                        }),
                    );
                }
                CastleOp::Add { file } => {
                    worker.send(Job::Add { file });
                }
                CastleOp::Delete { file } => {
                    worker.send(Job::Delete { file });
                }
                CastleOp::Refresh => {
                    worker.send(Job::Refresh);
                }
            }
        }
    }));
}

pub fn journal_reader(mut tx: lince_journal::Sender) -> ReadScene {
    Box::new(move || {
        tx.read_persistent_version()
            .recv_timeout(Duration::from_secs(2))
            .ok()
            .map(|(_, scene)| scene)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{Area, NewPlacement, NewWorkspace, SceneOp, ZAt};

    fn native(ws: Pid, kind: &str, at: [f64; 2], size: [f32; 2]) -> Placement {
        Placement::new(
            Pid::generate(),
            ws,
            Content::Native { kind: kind.into() },
            WorldPos::from_units([at[0], at[1], 0.0]),
            size,
        )
    }

    fn add(scene: &mut Scene, p: &Placement, area: Option<Area>, settings: Vec<(Text, Value)>) {
        scene
            .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p.clone(),
                at: ZAt::Top,
                area,
                settings,
            })))
            .expect("added");
    }

    fn scene() -> (Scene, Pid, [Pid; 9]) {
        let mut s = Scene::new();
        let ws = Pid::generate();
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Daily", 0),
            settings: Vec::new(),
        })))
        .expect("ws");
        let comp = native(ws, "composition", [0.0, 0.0], [1_000.0, 900.0]);
        add(
            &mut s,
            &comp,
            None,
            vec![("composition.body".into(), Value::Text("{}".into()))],
        );
        let lib = native(ws, "castles", [1_000.0, 0.0], [520.0, 540.0]);
        add(&mut s, &lib, None, Vec::new());
        let mut area = Placement::new(
            Pid::generate(),
            ws,
            Content::Area,
            WorldPos::from_units([5_000.0, 0.0, 0.0]),
            [1_200.0, 600.0],
        );
        area.summary.title = "Area".into();
        add(
            &mut s,
            &area,
            Some(Area::new(area.pid)),
            vec![
                ("area.protein".into(), Value::Text("kind_eq: task".into())),
                ("area.ref".into(), Value::Pid(comp.pid)),
            ],
        );
        let member = Placement::new(
            Pid::generate(),
            ws,
            Content::Member {
                owner: area.pid,
                key: 42,
                record: "uid-42".into(),
            },
            WorldPos::from_units([5_100.0, 50.0, 0.0]),
            [280.0, 112.0],
        );
        add(&mut s, &member, None, Vec::new());
        let g = Pid::generate();
        s.apply(&SceneOp::AddGroup {
            group: Box::new(Group {
                pid: g,
                parent: None,
                name: Some("Pair".into()),
                orientation: None,
            }),
            settings: Vec::new(),
        })
        .expect("group");
        let mut t1 = native(ws, "todo", [-3_000.0, 0.0], [248.0, 184.0]);
        t1.group = Some(g);
        add(&mut s, &t1, None, Vec::new());
        let mut t2 = native(ws, "todo", [-3_300.0, 0.0], [248.0, 184.0]);
        t2.group = Some(g);
        add(&mut s, &t2, None, Vec::new());
        let window = Placement::new(
            Pid::generate(),
            ws,
            Content::Program {
                app_id: "firefox".into(),
                command: None,
            },
            WorldPos::from_units([0.0, 2_000.0, 0.0]),
            [900.0, 600.0],
        );
        add(&mut s, &window, None, Vec::new());
        let other = native(ws, "todo", [9_000.0, 9_000.0], [248.0, 184.0]);
        add(&mut s, &other, None, Vec::new());
        s.check().expect("a consistent scene");
        (
            s,
            ws,
            [
                comp.pid, lib.pid, area.pid, member.pid, g, t1.pid, t2.pid, window.pid, other.pid,
            ],
        )
    }

    #[test]
    fn a_local_target_is_required_and_remapped_for_each_saved_copy() {
        let (mut s, ws, _) = scene();
        let scan = native(ws, crate::sands::SQUARE, [80., 40.], [120., 42.]);
        let detail = native(ws, crate::sands::EDITABLE, [80., 90.], [120., 42.]);
        let key = crate::sands::key::LOCAL_TARGET;
        add(
            &mut s,
            &scan,
            None,
            vec![(key.into(), Value::Pid(detail.pid))],
        );
        add(&mut s, &detail, None, vec![]);
        assert!(review(&s, &[scan.pid]).is_err());
        let ids = [scan.pid, detail.pid];
        let r = review(&s, &ids).unwrap();
        assert_eq!(
            r.digest,
            review(&s, &[detail.pid, scan.pid]).unwrap().digest
        );
        let captured = capture(&s, &ids, "Entry").unwrap();
        let data = library_data(&captured.scene);
        assert_eq!(data.extension, "lingua");
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(dir.path());
        let name: Arc<str> = Arc::from("Entry");
        let entry = library.save_if(&name, &data, 2, || true).unwrap();
        assert!(entry.file.ends_with(".lingua"));
        let digest = blake3::hash(&data.bytes);
        let castle = library.load_checked(&entry.file, Some(digest)).unwrap();
        assert_eq!(*castle.name, *name);
        assert_eq!(library.list().unwrap(), [entry.clone()]);
        let mut changed = data.bytes.clone();
        changed.push(b'\n');
        std::fs::write(library.dir().join(&*entry.file), changed).unwrap();
        assert!(library.load_checked(&entry.file, Some(digest)).is_err());
        let mut invalid = nucleus::canvas::declaration::Definition::parse(
            std::str::from_utf8(&data.bytes).unwrap(),
        )
        .unwrap();
        invalid.layout.items[0].kind = "program".into();
        assert!(
            invalid
                .render()
                .map_or(true, |s| fragment::decode(s.as_bytes()).is_err())
        );
        let make = || {
            let (items, _, _) = instantiate(&castle.scene);
            let (link, to) = items
                .iter()
                .find_map(|i| {
                    i.settings.iter().find_map(|(k, v)| match v {
                        Value::Pid(pid) if &**k == key => Some((i.placement.pid, *pid)),
                        _ => None,
                    })
                })
                .unwrap();
            assert_ne!(to, link);
            assert_ne!(to, detail.pid);
            assert!(items.iter().any(|i| i.placement.pid == to));
            to
        };
        assert_ne!(make(), make());
        s.placements.get_mut(&detail.pid).unwrap().natural[1] += 1.;
        assert_ne!(r.digest, review(&s, &ids).unwrap().digest);
    }

    #[test]
    fn text_sands_reopen_with_their_names_and_only_control_their_own_copy() {
        use crate::sands::{EDITABLE, TEXT, key};
        for (controller, target) in [(TEXT, EDITABLE), (EDITABLE, TEXT)] {
            let (mut s, ws, _) = scene();
            let button = native(ws, controller, [80., 40.], [120., 42.]);
            let detail = native(ws, target, [80., 90.], [120., 42.]);
            add(
                &mut s,
                &detail,
                None,
                vec![(key::NAME.into(), Value::Text("Detail".into()))],
            );
            add(
                &mut s,
                &button,
                None,
                vec![
                    (key::NAME.into(), Value::Text("Show detail".into())),
                    (key::HOVER.into(), Value::Bool(true)),
                    (key::LOCAL_TARGET.into(), Value::Pid(detail.pid)),
                ],
            );
            let selected = [button.pid, detail.pid];
            let original = capture(&s, &selected, "Disclosure").unwrap();
            let data = fragment::encode(&original.scene).unwrap();
            let restored = fragment::decode(&data).unwrap();
            let copy = || {
                let (items, _, _) = instantiate(&restored.scene);
                let named = |name: &str| {
                    items
                        .iter()
                        .find(|item| {
                            item.settings.iter().any(|(k, v)| {
                                k.as_ref() == key::NAME
                                    && matches!(v, Value::Text(text) if text.as_ref() == name)
                            })
                        })
                        .unwrap()
                };
                let to = named("Detail").placement.pid;
                let trigger = named("Show detail");
                assert_ne!(to, detail.pid);
                assert!(
                    trigger
                        .settings
                        .contains(&(key::LOCAL_TARGET.into(), Value::Pid(to)))
                );
                assert!(
                    trigger
                        .settings
                        .contains(&(key::HOVER.into(), Value::Bool(true)))
                );
                to
            };
            assert_ne!(copy(), copy());
            s.settings.remove(&(button.pid, key::LOCAL_TARGET.into()));
            s.settings.insert(
                (button.pid, key::TOGGLES.into()),
                Value::Text("Detail".into()),
            );
            let broadcast = capture(&s, &selected, "Broadcast").unwrap();
            assert!(fragment::encode(&broadcast.scene).is_none());
            let saved = library_data(&broadcast.scene);
            let loaded = decode(&saved.bytes).unwrap();
            assert_eq!(
                loaded.scene.settings[&(button.pid, key::TOGGLES.into())],
                Value::Text("Detail".into())
            );
        }
    }

    #[test]
    fn a_nested_copy_gets_new_identities_and_preview_tracks_the_whole_family() {
        let (mut scene, ws, [_, _, _, _, group, first, second, _, _]) = scene();
        let nested = Pid::generate();
        scene
            .apply(&SceneOp::AddGroup {
                group: Box::new(Group {
                    pid: nested,
                    parent: Some(group),
                    name: Some("Nested".into()),
                    orientation: None,
                }),
                settings: vec![],
            })
            .unwrap();
        scene.placements.get_mut(&second).unwrap().group = Some(nested);
        scene.settings.insert(
            (second, crate::canvas_host::SAVED_ID.into()),
            Value::Text("authored".into()),
        );
        let windows = [(7, Arc::<str>::from("Document"))];
        let before = selection_preview(&scene, &[first], Some(ws), &windows).unwrap();
        assert!(before.summary.contains("2 items") && before.summary.contains("Document"));
        assert_ne!(before.digest, review(&scene, &[first]).unwrap().digest);
        assert!(selection_preview(&scene, &[first], Some(Pid::generate()), &windows).is_err());
        scene.placements.get_mut(&second).unwrap().natural[0] += 2.;
        assert_ne!(
            before.digest,
            selection_preview(&scene, &[first], Some(ws), &windows)
                .unwrap()
                .digest
        );
        let captured = capture(&scene, &[first], "Nested").unwrap();
        let (items, groups, _) = instantiate(&captured.scene);
        assert_eq!(groups.len(), 2);
        assert!(groups.iter().any(|g| {
            g.parent
                .is_some_and(|parent| groups.iter().any(|root| root.pid == parent))
        }));
        assert!(items.iter().all(|item| {
            item.settings
                .iter()
                .all(|(k, _)| &**k != crate::canvas_host::SAVED_ID)
        }));
    }

    #[test]
    fn a_capture_takes_linked_areas_layout_children_and_groups_relative_to_their_centre() {
        let (s, _, [comp, lib, area, member, g, t1, t2, window, other]) = scene();
        let c = capture(&s, &[member, t1, comp, window], "Room").expect("captured");
        let pids: BTreeSet<Pid> = c.scene.placements.keys().copied().collect();
        assert_eq!(
            pids,
            [comp, area, member, t1, t2].into_iter().collect(),
            "the Area, its member, the pair and the composition"
        );
        assert!(!pids.contains(&lib) && !pids.contains(&other));
        assert_eq!(c.left_out, 1, "the program window");
        assert!(c.scene.groups.contains_key(&g));
        assert!(c.scene.areas.contains_key(&area));
        assert_eq!(
            c.scene.settings.get(&(area, "area.protein".into())),
            Some(&Value::Text("kind_eq: task".into()))
        );
        let centre = [(-3_424.0 + 5_600.0) / 2.0, 0.0];
        let at = c.scene.placements[&comp].pos.to_units();
        assert!(
            (at[0] + centre[0]).abs() < 1e-6 && at[1].abs() < 1e-6,
            "{at:?}"
        );
        assert_eq!(c.scene.workspaces.len(), 1);
        assert_eq!(c.scene.workspaces.values().next().unwrap().z_order.len(), 5);
        let c = capture(&s, &[area], "Area").expect("captured");
        assert_eq!(c.scene.placements.len(), 2);
        let mut s2 = s.clone();
        s2.apply(&SceneOp::Setting {
            pid: lib,
            key: "board.area".into(),
            value: Some(Value::List(vec![Value::Pid(area)].into())),
        })
        .expect("a setting");
        let c = capture(&s2, &[lib], "Board").expect("captured");
        let pids: BTreeSet<Pid> = c.scene.placements.keys().copied().collect();
        assert_eq!(pids, [lib, area, member].into_iter().collect());
    }

    #[test]
    fn a_capture_refuses_more_than_a_castle_holds_and_nothing_saved() {
        let (mut s, ws, [comp, ..]) = scene();
        let mut many: Vec<Pid> = (0..MAX_ITEMS)
            .map(|i| {
                let p = native(ws, "todo", [i as f64 * 300.0, 5_000.0], [248.0, 184.0]);
                add(&mut s, &p, None, Vec::new());
                p.pid
            })
            .collect();
        assert!(capture(&s, &many, "Many").is_ok(), "256 items fit");
        many.push(Pid::generate());
        assert!(capture(&s, &many, "Many").is_ok());
        many.push(comp);
        assert!(
            capture(&s, &many, "Too many")
                .unwrap_err()
                .contains("at most 256")
        );
        assert!(capture(&s, &[Pid::generate()], "None").is_err());
    }

    #[test]
    fn a_castle_carries_its_items_3d_records_and_materials() {
        use lince_scene::spatial::Spatial;
        let mut s = Scene::new();
        let (room, batch, _) = crate::fixtures::room(0);
        for op in &batch.ops {
            s.apply(op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
        }
        let material = *s.materials.keys().next().expect("the room's material");
        let named = |s: &Scene, pid: Pid| {
            matches!(
                s.settings.get(&(pid, Text::from(MATERIAL_KEY))),
                Some(Value::Pid(_))
            )
        };
        let card = *s
            .placements
            .keys()
            .find(|p| named(&s, **p))
            .expect("the card in the room's material");
        let carriers: Vec<Pid> = s.spatial.keys().copied().collect();
        assert_eq!(carriers.len(), 3, "the lamp, the model, the hill");
        let mut selected = carriers.clone();
        selected.push(card);
        let c = capture(&s, &selected, "Room corner").expect("captured");
        assert_eq!(
            (
                c.scene.placements.len(),
                c.scene.spatial.len(),
                c.scene.materials.len()
            ),
            (4, 3, 1)
        );
        let back = decode(&encode(&c.scene)).expect("decoded");
        assert_eq!(
            back.scene, c.scene,
            "the file keeps the records and the material"
        );
        let (items, groups, world) = instantiate(&back.scene);
        assert!(groups.is_empty());
        assert_eq!(
            (items.len(), world.records.len(), world.materials.len()),
            (4, 3, 1)
        );
        let new_material = world.materials[0].pid;
        assert_ne!(new_material, material, "a material of its own");
        let new_card = items.iter().find(|n| matches!(&n.placement.content, Content::Native { kind } if &**kind == "composition")).expect("the card");
        assert!(
            new_card
                .settings
                .iter()
                .any(|(k, v)| &**k == MATERIAL_KEY && *v == Value::Pid(new_material)),
            "its slab names the new material"
        );
        assert!(
            world
                .records
                .iter()
                .all(|(pid, _)| items.iter().any(|n| n.placement.pid == *pid)
                    && !carriers.contains(pid)),
            "each record under its new placement"
        );
        assert_eq!(
            world
                .records
                .iter()
                .filter(|(_, r)| matches!(r, Spatial::Light(_)))
                .count(),
            1
        );
        let (other, more, _) = crate::fixtures::room(1);
        for op in &more.ops {
            s.apply(op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
        }
        let lights_before = s.lights_of(other).count();
        for m in &world.materials {
            s.apply(&SceneOp::SetMaterial(Box::new(MaterialSpec {
                workspace: other,
                ..m.clone()
            })))
            .expect("the material");
        }
        for n in &items {
            let mut p = n.placement.clone();
            p.workspace = other;
            s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p,
                at: ZAt::Top,
                area: n.area.clone(),
                settings: n.settings.clone(),
            })))
            .expect("added");
        }
        for (pid, record) in &world.records {
            s.apply(&SceneOp::SetSpatial {
                pid: *pid,
                spatial: Some(Box::new(record.clone())),
            })
            .expect("its record");
        }
        s.check().expect("consistent");
        assert_eq!(s.lights_of(other).count(), lights_before + 1);
        assert_eq!(s.materials_of(other).count(), 2);
        assert_eq!(
            s.materials_of(room).count(),
            1,
            "the original workspace keeps its own"
        );
    }

    #[test]
    fn a_castle_file_round_trips_and_adds_with_new_ids() {
        let (s, _, [comp, _, area, member, g, t1, t2, _, _]) = scene();
        let c = capture(&s, &[member, t1, comp], "Room").expect("captured");
        let bytes = encode(&c.scene);
        let back = decode(&bytes).expect("decoded");
        assert_eq!(&*back.name, "Room");
        assert_eq!(back.scene, c.scene);
        let (items, groups, world) = instantiate(&back.scene);
        assert_eq!(items.len(), 5);
        assert_eq!(groups.len(), 1);
        assert!(
            world.materials.is_empty() && world.records.is_empty(),
            "a flat Castle brings no 3D records"
        );
        let old: BTreeSet<Pid> = [comp, area, member, t1, t2, g].into_iter().collect();
        assert!(
            items.iter().all(|n| !old.contains(&n.placement.pid)),
            "new ids"
        );
        assert!(!old.contains(&groups[0].pid));
        let at = |pid: Pid| items.iter().position(|n| n.placement.pid == pid).unwrap();
        let new_area = items
            .iter()
            .find(|n| n.placement.content == Content::Area)
            .unwrap();
        let new_member = items
            .iter()
            .find(|n| matches!(n.placement.content, Content::Member { .. }))
            .unwrap();
        assert!(
            matches!(new_member.placement.content, Content::Member { owner, key: 42, .. } if owner == new_area.placement.pid)
        );
        assert!(at(new_area.placement.pid) < at(new_member.placement.pid));
        assert_eq!(
            new_area.area.as_ref().map(|a| a.pid),
            Some(new_area.placement.pid)
        );
        let new_comp = items.iter().find(|n| matches!(&n.placement.content, Content::Native { kind } if &**kind == "composition")).unwrap();
        assert!(
            new_area
                .settings
                .iter()
                .any(|(k, v)| &**k == "area.ref" && *v == Value::Pid(new_comp.placement.pid))
        );
        let todos: Vec<&NewItem> = items
            .iter()
            .filter(
                |n| matches!(&n.placement.content, Content::Native { kind } if &**kind == "todo"),
            )
            .collect();
        assert!(
            todos
                .iter()
                .all(|n| n.placement.group == Some(groups[0].pid))
        );
        let mut s2 = s.clone();
        for gr in &groups {
            s2.apply(&SceneOp::AddGroup {
                group: Box::new(gr.clone()),
                settings: Vec::new(),
            })
            .expect("group");
        }
        let ws = *s2.workspaces.keys().next().unwrap();
        for n in &items {
            let mut p = n.placement.clone();
            p.workspace = ws;
            s2.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p,
                at: ZAt::Top,
                area: n.area.clone(),
                settings: n.settings.clone(),
            })))
            .expect("added");
        }
        s2.check().expect("consistent");
        assert_eq!(s2.placements.len(), s.placements.len() + 5);
    }

    #[test]
    fn damaged_foreign_and_oversized_files_are_refused() {
        assert!(decode(b"not a castle").is_err());
        let (s, _, [comp, ..]) = scene();
        let mut bytes = encode(&capture(&s, &[comp], "One").unwrap().scene);
        let n = bytes.len();
        bytes[n / 2] ^= 0xFF;
        assert!(decode(&bytes).unwrap_err().contains("damaged"));
        assert!(decode(&lince_journal::snapshot::encode(&s, 1, 0)).is_err());
        assert!(
            decode(&vec![0u8; (MAX_FILE + 1) as usize])
                .unwrap_err()
                .contains("4 MiB")
        );
    }

    #[test]
    fn the_library_writes_lists_loads_and_deletes_within_its_limits() {
        let dir = tempfile::tempdir().expect("temp dir");
        let lib = Library::new(dir.path());
        assert!(
            lib.list()
                .expect("an absent directory lists nothing")
                .is_empty()
        );
        let (s, _, [comp, ..]) = scene();
        let c = capture(&s, &[comp], "My Room!").unwrap();
        assert_eq!(library_data(&c.scene).extension, EXT);
        let name: Arc<str> = Arc::from("My Room!");
        assert!(
            lib.save_if(&name, &library_data(&c.scene), 1, || false)
                .is_err()
        );
        assert!(lib.list().unwrap().is_empty());
        assert_eq!(std::fs::read_dir(lib.dir()).unwrap().count(), 0);
        let e = lib.save(&name, &encode(&c.scene), 1).expect("saved");
        assert!(
            e.file.starts_with("my-room-") && e.file.ends_with(".castle"),
            "{}",
            e.file
        );
        let listed = lib.list().unwrap();
        assert_eq!(listed, vec![e.clone()]);
        assert_eq!(lib.load(&e.file).expect("loaded").scene, c.scene);
        for bad in [
            "../x.castle",
            "/etc/passwd",
            "x.txt",
            ".hidden.castle",
            "a/b.castle",
            "",
        ] {
            assert!(lib.load(bad).is_err(), "{bad}");
            assert!(lib.delete(bad).is_err(), "{bad}");
        }
        assert!(
            lib.save(&name, &vec![0u8; (MAX_FILE + 1) as usize], 1)
                .unwrap_err()
                .contains("4 MiB")
        );
        for i in 0..(MAX_FILES - 1) {
            std::fs::write(lib.dir().join(format!("filler-{i}.castle")), b"x").unwrap();
        }
        assert!(
            lib.save(&name, &encode(&c.scene), 1)
                .unwrap_err()
                .contains("delete one first")
        );
        assert_eq!(lib.list().unwrap().len(), 1);
        lib.delete(&e.file).expect("deleted");
        assert!(lib.list().unwrap().is_empty());
    }

    #[test]
    fn the_total_size_is_bounded() {
        let dir = tempfile::tempdir().expect("temp dir");
        let lib = Library::new(dir.path());
        std::fs::create_dir_all(lib.dir()).unwrap();
        for i in 0..8 {
            std::fs::write(
                lib.dir().join(format!("big-{i}.castle")),
                vec![0u8; (MAX_FILE - 10) as usize],
            )
            .unwrap();
        }
        let (s, _, [comp, ..]) = scene();
        let c = capture(&s, &[comp], "One").unwrap();
        assert!(
            lib.save(&Arc::from("One"), &encode(&c.scene), 1)
                .unwrap_err()
                .contains("32 MiB")
        );
    }
}
