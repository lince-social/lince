//! A whole saved scene as one file.
//!
//! `header (40) · one frame per record · a closing frame`. Every record has its own checksum, so a
//! damaged record costs that record alone (`05h` §1, "an item that cannot be read is skipped with
//! a notice"); the closing frame says the file is complete.

use crate::codec::{Codec, Decoded, Reader, Writer};
use crate::frame::{self, Frames, Step};
use lince_scene::model::*;
use lince_scene::pid::Pid;

const HEADER_LEN: usize = 40;

const WORKSPACE: u8 = 1;
const PLACEMENT: u8 = 2;
const AREA: u8 = 3;
const GROUP: u8 = 4;
const ROOM: u8 = 5;
const OUTPUT: u8 = 6;
const SETTING: u8 = 7;
/// A placement in the codec's second layout (the first, `PLACEMENT`, is read only).
const PLACEMENT2: u8 = 8;
/// The 3D records (J-24).
const MATERIAL: u8 = 9;
const SPATIAL: u8 = 10;
const LIGHTING: u8 = 11;
const END: u8 = 0xFF;

/// Encodes `scene`, the state after entry `seq`.
pub fn encode(scene: &Scene, seq: u64, time_ms: u64) -> Vec<u8> {
    let items = scene.workspaces.len()
        + scene.placements.len()
        + scene.areas.len()
        + scene.groups.len()
        + scene.rooms.len()
        + scene.outputs.len()
        + scene.settings.len()
        + scene.materials.len()
        + scene.spatial.len()
        + scene.lighting.len();
    let mut out = Vec::with_capacity(64 + scene.placements.len() * 160);
    out.extend_from_slice(&frame::SNAPSHOT_MAGIC);
    out.extend_from_slice(&frame::FORMAT.to_le_bytes());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&time_ms.to_le_bytes());
    out.extend_from_slice(&(items as u64).to_le_bytes());
    let crc = frame::crc32c(&[&out]);
    out.extend_from_slice(&crc.to_le_bytes());

    fn item(out: &mut Vec<u8>, kind: u8, put: impl FnOnce(&mut Writer<'_>)) {
        let start = frame::begin(out);
        let mut w = Writer { buf: out };
        w.u8(kind);
        put(&mut w);
        frame::end(out, start);
    }
    for ws in scene.workspaces.values() {
        item(&mut out, WORKSPACE, |w| w.put(ws));
    }
    for p in scene.placements.values() {
        item(&mut out, PLACEMENT2, |w| w.put(p));
    }
    for a in scene.areas.values() {
        item(&mut out, AREA, |w| w.put(a));
    }
    for g in scene.groups.values() {
        item(&mut out, GROUP, |w| w.put(g));
    }
    for r in scene.rooms.values() {
        item(&mut out, ROOM, |w| w.put(r));
    }
    for (key, o) in &scene.outputs {
        item(&mut out, OUTPUT, |w| {
            w.text(key);
            w.put(o);
        });
    }
    for ((owner, key), value) in &scene.settings {
        item(&mut out, SETTING, |w| {
            w.pid(*owner);
            w.text(key);
            w.put(value);
        });
    }
    for m in scene.materials.values() {
        item(&mut out, MATERIAL, |w| w.put(m));
    }
    for (pid, s) in &scene.spatial {
        item(&mut out, SPATIAL, |w| {
            w.pid(*pid);
            w.put(s);
        });
    }
    for (pid, l) in &scene.lighting {
        item(&mut out, LIGHTING, |w| {
            w.pid(*pid);
            w.put(l);
        });
    }
    item(&mut out, END, |w| w.var(items as u64));
    out
}

/// A decoded snapshot.
#[derive(Debug)]
pub struct Loaded {
    pub scene: Scene,
    pub seq: u64,
    pub time_ms: u64,
    /// The closing frame was found and the record count matched.
    pub complete: bool,
    /// Records that could not be read or were inconsistent, in words.
    pub notices: Vec<String>,
}

/// The sequence number in a snapshot's header, if the header is whole.
pub fn header_seq(bytes: &[u8]) -> Option<(u64, u64, u64)> {
    let head = bytes.get(..HEADER_LEN)?;
    let crc = u32::from_le_bytes(head[36..40].try_into().ok()?);
    if head[..8] != frame::SNAPSHOT_MAGIC || frame::crc32c(&[&head[..36]]) != crc {
        return None;
    }
    if u32::from_le_bytes(head[8..12].try_into().ok()?) != frame::FORMAT {
        return None;
    }
    let field = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().unwrap_or_default());
    Some((field(12), field(20), field(28)))
}

/// Decodes a snapshot. `None` when even its header cannot be read.
pub fn decode(bytes: &[u8]) -> Option<Loaded> {
    let (seq, time_ms, items) = header_seq(bytes)?;
    let mut scene = Scene::new();
    let mut notices = Vec::new();
    let mut complete = false;
    let mut read = 0u64;
    for step in Frames::new(bytes, HEADER_LEN) {
        match step {
            Step::Frame { at, payload } => {
                if complete {
                    notices.push(format!(
                        "bytes after the end of snapshot {seq} were ignored"
                    ));
                    break;
                }
                match read_item(&mut scene, payload) {
                    Ok(Some(())) => read += 1,
                    Ok(None) => {
                        complete = true;
                        if Reader::new(&payload[1..]).var() != Ok(items) || read != items {
                            notices.push(format!(
                                "snapshot {seq} holds {read} readable records of {items}"
                            ));
                        }
                    }
                    Err(e) => notices.push(format!(
                        "a record at byte {at} of snapshot {seq} could not be read ({e})"
                    )),
                }
            }
            Step::Skipped { from, to } => notices.push(format!(
                "bytes {from}–{to} of snapshot {seq} were damaged and skipped"
            )),
            Step::Torn { at } => {
                notices.push(format!("snapshot {seq} ends early at byte {at}"));
                break;
            }
        }
    }
    notices.extend(repair(&mut scene));
    Some(Loaded {
        scene,
        seq,
        time_ms,
        complete,
        notices,
    })
}

/// Reads one record into `scene`; `Ok(None)` for the closing frame.
fn read_item(scene: &mut Scene, payload: &[u8]) -> Decoded<Option<()>> {
    let mut r = Reader::new(payload);
    match r.u8()? {
        WORKSPACE => {
            let ws = Workspace::get(&mut r)?;
            r.finish()?;
            scene.workspaces.insert(ws.pid, ws);
        }
        PLACEMENT => {
            let p = crate::codec::placement_v1(&mut r)?;
            r.finish()?;
            scene.placements.insert(p.pid, p);
        }
        PLACEMENT2 => {
            let p = Placement::get(&mut r)?;
            r.finish()?;
            scene.placements.insert(p.pid, p);
        }
        AREA => {
            let a = Area::get(&mut r)?;
            r.finish()?;
            scene.areas.insert(a.pid, a);
        }
        GROUP => {
            let g = Group::get(&mut r)?;
            r.finish()?;
            scene.groups.insert(g.pid, g);
        }
        ROOM => {
            let room = Room::get(&mut r)?;
            r.finish()?;
            scene.rooms.insert(room.pid, room);
        }
        OUTPUT => {
            let key = r.text()?;
            let o = Output::get(&mut r)?;
            r.finish()?;
            scene.outputs.insert(key, o);
        }
        SETTING => {
            let owner = r.pid()?;
            let key = r.text()?;
            let value = Value::get(&mut r)?;
            r.finish()?;
            scene.settings.insert((owner, key), value);
        }
        MATERIAL => {
            let m = lince_scene::MaterialSpec::get(&mut r)?;
            r.finish()?;
            scene.materials.insert(m.pid, m);
        }
        SPATIAL => {
            let pid = r.pid()?;
            let s = lince_scene::Spatial::get(&mut r)?;
            r.finish()?;
            scene.spatial.insert(pid, s);
        }
        LIGHTING => {
            let pid = r.pid()?;
            let l = lince_scene::Lighting::get(&mut r)?;
            r.finish()?;
            scene.lighting.insert(pid, l);
        }
        END => return Ok(None),
        tag => {
            return Err(crate::codec::DecodeError::Tag {
                what: "snapshot record",
                tag,
            });
        }
    }
    Ok(Some(()))
}

/// Makes a scene that lost records consistent again; returns what it changed, in words. A scene
/// read whole needs nothing and gets nothing.
pub fn repair(scene: &mut Scene) -> Vec<String> {
    let mut notices = Vec::new();
    let lost: std::collections::BTreeSet<Pid> = scene
        .placements
        .values()
        .map(|p| p.workspace)
        .chain(scene.rooms.values().map(|r| r.workspace))
        .filter(|w| !scene.workspaces.contains_key(w))
        .collect();
    for pid in lost {
        let order = scene
            .workspaces
            .values()
            .map(|w| w.order)
            .max()
            .map_or(0, |o| o.saturating_add(1));
        scene
            .workspaces
            .insert(pid, Workspace::new(pid, "Recovered", order));
        notices.push(format!(
            "workspace {pid} was lost; its items were kept on a recovered workspace"
        ));
    }
    let room_ids: Vec<Pid> = scene.rooms.keys().copied().collect();
    for pid in room_ids {
        let parent = scene.rooms[&pid].parent;
        if parent.is_some_and(|p| !scene.rooms.contains_key(&p))
            && let Some(room) = scene.rooms.get_mut(&pid)
        {
            room.parent = None;
            notices.push(format!("room {pid} lost its parent"));
        }
    }
    let group_ids: Vec<Pid> = scene.groups.keys().copied().collect();
    for pid in group_ids {
        let parent = scene.groups[&pid].parent;
        if parent.is_some_and(|p| !scene.groups.contains_key(&p))
            && let Some(group) = scene.groups.get_mut(&pid)
        {
            group.parent = None;
            notices.push(format!("group {pid} lost its parent"));
        }
    }
    let (groups, rooms) = (
        scene.groups.keys().copied().collect::<Vec<_>>(),
        scene.rooms.keys().copied().collect::<Vec<_>>(),
    );
    for p in scene.placements.values_mut() {
        if p.group.is_some_and(|g| groups.binary_search(&g).is_err()) {
            p.group = None;
            notices.push(format!("placement {} lost its group", p.pid));
        }
        if p.room
            .is_some_and(|r| rooms.binary_search(&r.room).is_err())
        {
            p.room = None;
            notices.push(format!("placement {} lost its room", p.pid));
        }
        if p.content == Content::Area && !scene.areas.contains_key(&p.pid) {
            scene.areas.insert(p.pid, Area::new(p.pid));
            notices.push(format!("Area {} lost its settings and was reset", p.pid));
        }
    }
    let before = (
        scene.materials.len(),
        scene.spatial.len(),
        scene.lighting.len(),
    );
    let workspaces: std::collections::BTreeSet<Pid> = scene.workspaces.keys().copied().collect();
    scene
        .materials
        .retain(|_, m| workspaces.contains(&m.workspace));
    scene.lighting.retain(|ws, _| workspaces.contains(ws));
    let placements = &scene.placements;
    scene
        .spatial
        .retain(|pid, s| placements.get(pid).is_some_and(|p| s.fits(&p.content)));
    for ws in &workspaces {
        let extra: Vec<Pid> = scene
            .materials
            .values()
            .filter(|m| m.workspace == *ws)
            .map(|m| m.pid)
            .skip(lince_scene::spatial::MAX_MATERIALS)
            .collect();
        for pid in extra {
            scene.materials.remove(&pid);
        }
        let lights: Vec<Pid> = scene.lights_of(*ws).map(|(pid, _)| pid).collect();
        for pid in lights.iter().skip(lince_scene::spatial::MAX_LIGHTS) {
            scene.spatial.remove(pid);
        }
        let mut shadows = 0;
        for pid in lights.iter().take(lince_scene::spatial::MAX_LIGHTS) {
            if let Some(lince_scene::Spatial::Light(l)) = scene.spatial.get_mut(pid)
                && l.shadow.is_some()
            {
                shadows += 1;
                if shadows > lince_scene::spatial::MAX_SHADOWED {
                    l.shadow = None;
                }
            }
        }
    }
    if before
        != (
            scene.materials.len(),
            scene.spatial.len(),
            scene.lighting.len(),
        )
    {
        notices.push(
            "3D records of lost workspaces or placements, or past their limits, were dropped"
                .to_string(),
        );
    }
    let stray_areas: Vec<Pid> = scene
        .areas
        .keys()
        .copied()
        .filter(|pid| {
            scene
                .placements
                .get(pid)
                .is_none_or(|p| p.content != Content::Area)
        })
        .collect();
    for pid in stray_areas {
        scene.areas.remove(&pid);
        notices.push(format!(
            "Area record {pid} without its placement was dropped"
        ));
    }
    loop {
        let mut rows = std::collections::BTreeSet::new();
        let dropped: Vec<Pid> = scene
            .placements
            .values()
            .filter_map(|p| match &p.content {
                Content::Member { owner, key, .. }
                    if !scene.placements.contains_key(owner) || !rows.insert((*owner, *key)) =>
                {
                    Some(p.pid)
                }
                _ => None,
            })
            .collect();
        if dropped.is_empty() {
            break;
        }
        for pid in dropped {
            scene.placements.remove(&pid);
            scene.settings.retain(|(owner, _), _| *owner != pid);
            notices.push(format!(
                "the override {pid} of a card of a lost Area was dropped"
            ));
        }
    }
    let pids: std::collections::BTreeSet<Pid> = scene.placements.keys().copied().collect();
    for p in scene.placements.values_mut() {
        if let Visibility::Reveal { trigger, .. } = p.visibility
            && (trigger == p.pid || !pids.contains(&trigger))
        {
            p.visibility = Visibility::Always;
            notices.push(format!(
                "placement {} lost the placement that revealed it and is shown always",
                p.pid
            ));
        }
    }
    let mut stacked = std::collections::BTreeSet::new();
    for ws in scene.workspaces.values_mut() {
        let before = ws.z_order.len();
        ws.z_order.retain(|m| {
            scene
                .placements
                .get(m)
                .is_some_and(|p| p.workspace == ws.pid)
                && stacked.insert(*m)
        });
        if ws.z_order.len() != before {
            notices.push(format!(
                "workspace {} lost {} stacked members",
                ws.pid,
                before - ws.z_order.len()
            ));
        }
    }
    for p in scene.placements.values() {
        if !stacked.contains(&p.pid)
            && let Some(ws) = scene.workspaces.get_mut(&p.workspace)
        {
            ws.z_order.push(p.pid);
            notices.push(format!("placement {} was restacked on top", p.pid));
        }
    }
    notices
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Rng, seed_scene};

    #[test]
    fn round_trip() {
        let mut rng = Rng::new(3);
        for _ in 0..20 {
            let scene = seed_scene(&mut rng, 3, 60);
            let bytes = encode(&scene, 99, 1234);
            let loaded = decode(&bytes).expect("readable");
            assert!(loaded.complete);
            assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
            assert_eq!((loaded.seq, loaded.time_ms), (99, 1234));
            assert_eq!(loaded.scene, scene);
        }
    }

    #[test]
    fn a_damaged_record_costs_that_record_and_the_scene_stays_consistent() {
        let mut rng = Rng::new(5);
        let scene = seed_scene(&mut rng, 3, 40);
        let bytes = encode(&scene, 1, 0);
        for trial in 0..200 {
            let mut damaged = bytes.clone();
            let at = HEADER_LEN + rng.below((damaged.len() - HEADER_LEN) as u64) as usize;
            damaged[at] ^= 1 << rng.below(8);
            let loaded = decode(&damaged).expect("the header is intact");
            loaded
                .scene
                .check()
                .unwrap_or_else(|e| panic!("trial {trial}: {e}"));
            assert!(
                !loaded.notices.is_empty(),
                "trial {trial}: damage at {at} went unreported"
            );
            assert!(
                loaded.scene.placements.len() + 2 >= scene.placements.len(),
                "trial {trial}: lost more than one record's worth"
            );
        }
        let mut header = bytes.clone();
        header[13] ^= 1;
        assert!(decode(&header).is_none());
        let truncated = decode(&bytes[..bytes.len() - 5]).expect("header");
        assert!(!truncated.complete);
    }
}
