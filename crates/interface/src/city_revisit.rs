use crate::place_form::{Accepted, Form};
use lince_content::{
    jobs::JobId,
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_world::city_index::{City, Feature, encode};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};
use std::{
    io::{BufRead, Write},
    path::Path,
};
const FORM: Form = Form {
    fields: &[
        ("City index path", ""),
        ("Source newline JSON [id,name,x,y] or fixture", "fixture"),
        ("Name prefix", "Lane 000"),
        ("Spatial box (source integers)", "[[0,0],[1000,1000]]"),
        ("Bookmarks", "[]"),
        ("Map directory pack", ""),
        (
            "Fine tile path and fallback path",
            r#"["12/2048/2048.pbf","8/128/128.pbf"]"#,
        ),
        ("Route file", ""),
        ("Route time in seconds", "0"),
        ("Tile budget in MiB", "16"),
        ("Optional disk cache directory", ""),
        ("Local edit [id,name,x,y]", "[]"),
        ("New edited index path", ""),
        ("Bookmark tile pairs", "{}"),
    ],
    actions: &[
        "Build new city index",
        "Find by name",
        "Find in box",
        "Bookmark first result",
        "Revisit bookmarks",
        "Save offline route",
        "Open offline route",
        "Next stop",
        "Previous stop",
        "Follow at time",
        "Approve local edit",
        "Cancel",
    ],
    apply: |_, _| Err("Use the city controls.".into()),
};
fn apply(
    action: &str,
    v: &[String],
    cache: &mut Cache,
    gate: &AtomicU8,
) -> Result<(Vec<String>, String), String> {
    apply_with_writer(action, v, cache, gate, std::fs::File::write_all)
}

fn apply_with_writer(
    action: &str,
    v: &[String],
    cache: &mut Cache,
    gate: &AtomicU8,
    write: impl Fn(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
) -> Result<(Vec<String>, String), String> {
    let cancelled = || gate.load(Ordering::Acquire) == 1;
    if cancelled() {
        return Err("Cancelled".into());
    }
    let publish = |path: &Path, bytes: &[u8]| publish(path, bytes, gate, &write);
    let path = &crate::place_form::path(&v[0]);
    if action == "Build new city index" {
        let rows = if v[1] == "fixture" {
            (0..100_000)
                .map(|id| Feature {
                    id,
                    name: format!("Lane {id:05}"),
                    xy: [(id % 500) as i32 * 10, (id / 500) as i32 * 10],
                })
                .collect()
        } else {
            let f = std::fs::File::open(&v[1]).map_err(|e| e.to_string())?;
            if f.metadata().map_err(|e| e.to_string())?.len() > 32 << 20 {
                return Err("Source exceeds 32 MiB".into());
            }
            let mut rows = Vec::new();
            for line in std::io::BufReader::new(f).lines() {
                let (id, name, x, y): (u32, String, i32, i32) =
                    serde_json::from_str(&line.map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?;
                rows.push(Feature {
                    id,
                    name,
                    xy: [x, y],
                });
                if rows.len() > 250_000 {
                    return Err("Feature limit exceeded".into());
                }
            }
            rows
        };
        let n = rows.len();
        let bytes = encode(rows, cancelled)?;
        publish(path, &bytes)?;
        return Ok((
            v.to_vec(),
            format!("Indexed {n} features in {} bytes.", bytes.len()),
        ));
    }
    let city = City::open(path)?;
    let mut next = v.to_vec();
    let mut saved: Vec<(u32, [i32; 2])> = serde_json::from_str(&v[4]).map_err(|e| e.to_string())?;
    let mut routes: std::collections::BTreeMap<u32, [String; 2]> =
        serde_json::from_str(&v[13]).map_err(|e| e.to_string())?;
    if action == "Open offline route" {
        let path = crate::place_form::path(&v[7]);
        if path.metadata().map_err(|e| e.to_string())?.len() > 16384 {
            return Err("Route exceeds 16 KiB".into());
        }
        (saved, routes) =
            serde_json::from_reader(std::fs::File::open(path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        next[4] = json!(saved).to_string();
        next[13] = json!(routes).to_string();
        next[8] = "0".into();
    }
    if saved.len() > 100 || routes.len() > 100 || next[13].len() > 8192 {
        return Err("Route exceeds its bookmark or tile limit".into());
    }
    if action == "Save offline route" {
        if saved.len() < 2 {
            return Err("Add two bookmarks for a route.".into());
        }
        let bytes = serde_json::to_vec(&(&saved, &routes)).map_err(|e| e.to_string())?;
        publish(&crate::place_form::path(&v[7]), &bytes)?;
        return Ok((
            next,
            format!(
                "Saved {} stops. Each leg takes 60 simulated seconds.",
                saved.len()
            ),
        ));
    }
    if action == "Approve local edit" {
        let (id, name, x, y): (u32, String, i32, i32) =
            serde_json::from_str(&v[11]).map_err(|e| e.to_string())?;
        let mut features = city.features()?;
        let row = features
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or("Unknown local feature")?;
        row.name = name.clone();
        row.xy = [x, y];
        let bytes = encode(features, cancelled)?;
        let path = crate::place_form::path(&v[12]);
        publish(&path, &bytes)?;
        let edited = City::open(&path)?;
        let hit = edited.by_id(id)?.ok_or("Missing map row after edit")?;
        next[0] = v[12].clone();
        next[2] = name;
        for (key, p) in &mut saved {
            if *key == id {
                *p = hit.xy;
            }
        }
        next[4] = json!(saved).to_string();
        return Ok((
            next,
            format!(
                "Local map table row {id} at {:?}. Name and spatial search use this new revision.",
                hit.xy
            ),
        ));
    }
    let mut navigation = String::new();
    if matches!(action, "Follow at time" | "Next stop" | "Previous stop") {
        if saved.len() < 2 {
            return Err("Choose a saved route with at least two stops.".into());
        }
        let t = v[8]
            .parse::<u64>()
            .map_err(|_| "Enter whole simulated seconds")?;
        let end = (saved.len() as u64 - 1) * 60;
        let t = match action {
            "Next stop" => t.saturating_add(60).min(end),
            "Previous stop" => t.saturating_sub(60),
            _ => t,
        };
        next[8] = t.to_string();
        let elapsed = t % (2 * end);
        let at = elapsed.min(2 * end - elapsed);
        let i = (at / 60) as usize;
        let j = (i + 1).min(saved.len() - 1);
        let (id, a) = saved[i];
        let b = saved[j].1;
        let f = (at % 60) as f64 / 60.;
        let xy: [f64; 2] =
            std::array::from_fn(|k| f64::from(a[k]) * (1. - f) + f64::from(b[k]) * f);
        navigation = format!("Time {t} s, stop {id}, position {xy:?}. ");
        if let Some(pair) = routes.get(&id) {
            next[6] = json!(pair).to_string();
        }

        let mid = xy.map(|x| x.round() as i32);
        next[3] = json!([
            mid.map(|x| x.saturating_sub(100)),
            mid.map(|x| x.saturating_add(100))
        ])
        .to_string();
    }
    let hits = match action {
        "Find in box" | "Follow at time" | "Next stop" | "Previous stop" => {
            let [lo, hi]: [[i32; 2]; 2] =
                serde_json::from_str(&next[3]).map_err(|e| e.to_string())?;
            city.region(lo, hi, 20)?
        }
        "Revisit bookmarks" | "Open offline route" => {
            let mut found = Vec::new();
            for &(id, p) in &saved {
                let h = city
                    .region(p, p, 256)?
                    .into_iter()
                    .find(|h| h.id == id)
                    .ok_or_else(|| {
                        format!("Bookmark {id} moved or is absent; last position {p:?}")
                    })?;
                found.push(h);
            }
            found
        }
        _ => city.prefix(&v[2], 20)?,
    };
    if action == "Bookmark first result" {
        let h = hits.first().ok_or("No matching feature to bookmark")?;
        if !saved.iter().any(|(id, _)| *id == h.id) {
            if saved.len() >= 100 {
                return Err("Bookmark limit reached".into());
            }
            saved.push((h.id, h.xy));
            routes.insert(
                h.id,
                serde_json::from_str(&v[6]).map_err(|e| e.to_string())?,
            );
            next[13] = json!(routes).to_string();
            if next[13].len() > 8192 {
                return Err("Too many tile names for this route.".into());
            }
            next[4] = json!(saved).to_string()
        }
    }
    let cap = v[9]
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=128).contains(n))
        .ok_or("Choose 1 to 128 MiB")?
        << 20;
    cache.trim(cap);
    let mut coverage = "Offline semantic index only".to_owned();
    if !v[5].is_empty() {
        let names: [String; 2] = serde_json::from_str(&next[6]).map_err(|e| e.to_string())?;
        coverage = "Fine and coarse tiles are both absent offline".into();
        for (i, t) in names.iter().enumerate() {
            if let Some(size) =
                cache.read(&crate::place_form::path(&v[5]), t, cap, &v[10], publish)?
            {
                coverage = format!(
                    "{} tile {t}, {} verified bytes",
                    if i == 0 { "Fine" } else { "Fallback" },
                    size
                );
                break;
            }
        }
    }
    let results: Vec<Value> = hits.iter().map(|h| json!([h.id, h.xy])).collect();
    Ok((
        next,
        format!(
            "{navigation}{} indexed features. {coverage}. Tiles {} B, peak {} B, cap {cap} B. Map table rows (id, coordinate) {}",
            city.len(),
            cache.used,
            cache.peak,
            json!(results)
        ),
    ))
}

crate::place_form::declare_form!(
    "city_revisit",
    "Find an offline city place",
    "Search a mapped feature index by name or bounds, bookmark a route and inspect offline tile coverage.",
    Some(bind)
);

fn publish(
    path: &Path,
    bytes: &[u8],
    gate: &AtomicU8,
    write: impl Fn(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
) -> Result<(), String> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut f = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    for chunk in bytes.chunks(65536) {
        if gate.load(Ordering::Acquire) == 1 {
            return Err("Cancelled".into());
        }
        write(f.as_file_mut(), chunk).map_err(|e| e.to_string())?;
    }
    f.as_file().sync_all().map_err(|e| e.to_string())?;
    gate.compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "Cancelled")?;
    f.persist_noclobber(path).map_err(|e| e.to_string())?;
    Ok(())
}

/// The view owns the LRU. History and route files only keep tile names.
#[derive(Default)]
struct Cache {
    tiles: VecDeque<(String, Vec<u8>)>,
    used: usize,
    peak: usize,
}
impl Cache {
    fn trim(&mut self, limit: usize) {
        while self.used > limit {
            let Some((_, bytes)) = self.tiles.pop_front() else {
                break;
            };
            self.used -= bytes.len();
        }
    }
    fn read(
        &mut self,
        root: &Path,
        tile: &str,
        cap: usize,
        disk: &str,
        publish: impl FnOnce(&Path, &[u8]) -> Result<(), String>,
    ) -> Result<Option<usize>, String> {
        let m = lince_map::pack::manifest(root)?;
        if m.format != lince_map::pack::Format::Directory {
            return Err("Choose a directory pack for local tiles".into());
        }
        let Some(info) = m.files.iter().find(|f| f.path == tile) else {
            return Ok(None);
        };
        if info.bytes > cap as u64 {
            return Ok(None);
        }
        if let Some(i) = self.tiles.iter().position(|(k, _)| k == &info.sha256) {
            let pair = self.tiles.remove(i).ok_or("Tile no longer resident")?;
            let n = pair.1.len();
            self.tiles.push_back(pair);
            return Ok(Some(n));
        }
        self.trim(cap - info.bytes as usize);
        let cache = (!disk.is_empty()).then(|| crate::place_form::path(disk));
        let (bytes, cached) = lince_map::pack::read_pinned_tile(root, info, cache.as_deref())?;
        let n = bytes.len();
        if n > cap - self.used {
            return Err("Tile size changed during navigation".into());
        }
        if let Some(dir) = cache.filter(|_| !cached) {
            let path = dir.join(&info.sha256);
            if !path.exists() {
                publish(&path, &bytes)?;
            }
        }
        self.used += n;
        self.peak = self.peak.max(self.used);
        self.tiles.push_back((info.sha256.clone(), bytes));
        Ok(Some(n))
    }
}

fn bind(
    w: &mut World,
    body: NodeIdx,
    fields: Rc<Vec<NodeIdx>>,
    accepted: Accepted,
    status: Signal<Arc<str>>,
) {
    let cache = Rc::new(RefCell::new(Some(Cache::default())));
    #[cfg(test)]
    if let Some(views) = w.ext::<tests::Views>() {
        views.borrow_mut().push(Rc::downgrade(&cache));
    }
    let current = Rc::new(RefCell::new(None::<(JobId, Arc<AtomicU8>)>));
    let job = current.clone();
    let resident = cache.clone();
    w.on_cleanup(move |w| {
        resident.borrow_mut().take();
        if let Some((id, g)) = job.borrow_mut().take() {
            let _ = g.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire);
            // A result may already be queued, including one whose file was
            // published. A closed view no longer owns the callback or tiles.
            w.cancel_job(id);
        }
    });
    let row = look::wrap_row(w, body);
    for &action in FORM.actions {
        let (cache, current, fields, accepted) = (
            cache.clone(),
            current.clone(),
            fields.clone(),
            accepted.clone(),
        );
        look::button(w, row, action, move |w| {
            if action == "Cancel" {
                let message = match current.borrow().as_ref() {
                    None => "No route operation pending",
                    Some((_, g))
                        if g.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok() =>
                    {
                        "Operation cancelled"
                    }
                    _ => "Publication already started",
                };
                w.set(status, message.into());
                return;
            }
            let Some(mut tiles) = cache.borrow_mut().take() else {
                w.set(
                    status,
                    "Wait for the current operation or cancel it.".into(),
                );
                return;
            };
            let values = fields
                .iter()
                .map(|&n| look::field_text(w, n))
                .collect::<Vec<_>>();
            let gate = Arc::new(AtomicU8::new(0));
            let worker = gate.clone();
            let (cache, pending, fields, accepted) = (
                cache.clone(),
                current.clone(),
                fields.clone(),
                accepted.clone(),
            );
            w.set(status, format!("{action}…").into());
            let id = w.job(
                move || {
                    let result = apply(action, &values, &mut tiles, &worker);
                    (tiles, result, values)
                },
                move |w, (tiles, result, before)| {
                    let Some((_, g)) = pending.borrow_mut().take() else {
                        return;
                    };
                    *cache.borrow_mut() = Some(tiles);
                    if g.load(Ordering::Acquire) == 1 || w.peek(status).is_none() {
                        return;
                    }
                    match result {
                        Ok((next, report)) => {
                            for ((&field, v), old) in fields.iter().zip(&next).zip(&before) {
                                if old != v && look::field_text(w, field) == *old {
                                    w.set_field_text(field, v);
                                }
                            }
                            w.set(status, report.clone().into());
                            *accepted.borrow_mut() = (next, report);
                        }
                        Err(e) => w.set(status, e.into()),
                    }
                },
            );
            *current.borrow_mut() = Some((id, gate));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::{Action, Role},
        vocab::Lod,
    };
    use lince_scene::{Pid, Text, Value as Setting};
    use std::fs;

    // Weak observations never keep a city presentation or a tile alive.
    pub(super) type Views = RefCell<Vec<std::rc::Weak<RefCell<Option<Cache>>>>>;

    fn inputs(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = FORM.fields.iter().map(|(_, s)| s.to_string()).collect();
        v[0] = dir.join("city.index").to_string_lossy().into_owned();
        v[5] = concat!(env!("CARGO_MANIFEST_DIR"), "/src/city_fixture/pack").into();
        v[7] = dir.join("route").to_string_lossy().into_owned();
        v[9] = "1".into();
        v[12] = dir.join("edited.index").to_string_lossy().into_owned();
        v
    }

    #[test]
    fn closing_a_city_view_releases_tiles_and_discards_queued_bookmarks() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = inputs(dir.path());
        v[1] = dir.path().join("rows").to_string_lossy().into_owned();
        fs::write(&v[1], r#"[1,"Lane 00001",10,0]"#).unwrap();
        apply(
            "Build new city index",
            &v,
            &mut Cache::default(),
            &AtomicU8::new(0),
        )
        .unwrap();
        let settings: Vec<_> = FORM
            .fields
            .iter()
            .zip(&v)
            .map(|((key, _), value)| (Text::from(*key), Setting::Text(Text::from(value.as_str()))))
            .collect();
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1200., 1600.]);
        let views = Rc::new(Views::default());
        stage.w().set_ext(views.clone());
        assert!((COMPONENTS.declare)(
            stage.w(),
            1,
            ENTRY.kind,
            ENTRY.name,
            &settings,
            Pid::generate(),
            0
        ));
        stage.place(1, [0., 0.], [1150., 1550.], Lod::Live);
        stage.attach();
        let resident = |i: usize| views.borrow()[i].upgrade().unwrap();
        let press = |stage: &mut StageDouble, name: &str| {
            let n = stage.find(Role::Button, name).expect(name);
            let w = stage.w();
            let Some(Action::Fn(click)) = w.rows.handlers[&n].click.clone() else {
                panic!("missing city handler for {name}")
            };
            click(w, n);
        };
        press(&mut stage, "Find by name");
        stage.pump();
        let first = resident(0);
        assert_eq!(first.borrow().as_ref().unwrap().used, 14);
        // Keep a handle to the cache slot to check that disposal empties it
        // even if another callback still holds a reference to the slot.
        stage.w().release_item(1);
        assert!(first.borrow().is_none());
        drop(first);
        stage.w().build_item(1);
        stage.pump();
        let second = resident(1);
        assert_eq!(second.borrow().as_ref().unwrap().used, 0);
        // The double runs the actual index and fallback lookup inline, but
        // delivers the callback next turn. Close in that exact interval.
        let before = stage.w().jobs.stats;
        press(&mut stage, "Bookmark first result");
        assert!(stage.w().jobs.has_done());
        assert_eq!(stage.w().jobs.in_flight(), 1);
        stage.w().release_item(1);
        assert_eq!(stage.w().jobs.in_flight(), 0);
        assert_eq!(stage.w().jobs.stats.cancelled, before.cancelled + 1);
        assert!(second.borrow().is_none());
        drop(second);
        stage.w().build_item(1);
        stage.pump();
        assert_eq!(stage.w().jobs.stats.finished, before.finished);
        let bookmarks = stage.find(Role::TextInput, "Bookmarks").unwrap();
        assert_eq!(look::field_text(stage.w(), bookmarks), "[]");
        let last = resident(2);
        assert_eq!(last.borrow().as_ref().unwrap().used, 0);
        press(&mut stage, "Bookmark first result");
        stage.pump();
        assert_eq!(look::field_text(stage.w(), bookmarks), "[[1,[10,0]]]");
        assert_eq!(last.borrow().as_ref().unwrap().used, 14);
        stage.w().remove_item(1);
        assert!(last.borrow().is_none());
        assert_eq!(stage.w().jobs.in_flight(), 0);
    }

    #[test]
    fn offline_route_reverses_without_growing_residency_and_edits_both_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = inputs(dir.path());
        let mut cache = Cache::default();
        let mut step = |action: &str, v: &mut Vec<String>| {
            let (next, report) = apply(action, v, &mut cache, &AtomicU8::new(0)).unwrap();
            *v = next;
            report
        };
        step("Build new city index", &mut v);
        assert!(fs::metadata(&v[0]).unwrap().len() <= 3_200_000);
        for prefix in ["Lane 00000", "Lane 00010", "Lane 00020"] {
            v[2] = prefix.into();
            step("Bookmark first result", &mut v);
        }
        step("Save offline route", &mut v);
        v[4] = "[]".into();
        v[13] = "{}".into();
        step("Open offline route", &mut v);
        for leg in 0..=30 {
            v[8] = (60 * leg).to_string();
            let report = step("Follow at time", &mut v);
            let expected = [0, 10, 20, 10][leg % 4];
            assert!(
                report.contains(&format!("stop {expected}, position [{}.", expected * 10)),
                "{report}"
            );
            assert!(report.contains("Fallback tile 8/128/128.pbf"), "{report}");
            assert!(
                report.contains("Tiles 14 B, peak 14 B, cap 1048576 B"),
                "{report}"
            );
        }
        v[6] = r#"["12/2048/2048.pbf","9/256/256.pbf"]"#.into();
        assert!(step("Find by name", &mut v).contains("both absent offline"));
        v[11] = r#"[10,"Revised lane",125,375]"#.into();
        step("Approve local edit", &mut v);
        assert!(step("Find by name", &mut v).contains("[10,[125,375]]"));
        v[3] = "[[125,375],[125,375]]".into();
        assert!(step("Find in box", &mut v).contains("[10,[125,375]]"));
        assert!(step("Revisit bookmarks", &mut v).contains("[10,[125,375]]"));
        let edited = City::open(Path::new(&v[0])).unwrap();
        assert!(edited.prefix("Lane 00010", 1).unwrap().is_empty());
        assert_eq!(edited.by_id(10).unwrap().unwrap().xy, [125, 375]);
        assert_eq!(cache.tiles.len(), 1);
    }

    #[test]
    fn disk_full_and_cancel_remove_partial_index_and_cache_publications() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = inputs(dir.path());
        let mut cache = Cache::default();
        v[1] = dir.path().join("rows").to_string_lossy().into_owned();
        fs::write(&v[1], r#"[10,"Original",100,25]"#).unwrap();
        apply("Build new city index", &v, &mut cache, &AtomicU8::new(0)).unwrap();
        v[10] = dir.path().to_string_lossy().into_owned();
        v[11] = r#"[10,"New",120,25]"#.into();
        for action in ["Approve local edit", "Find by name"] {
            let gate = AtomicU8::new(0);
            let result = apply_with_writer(action, &v, &mut cache, &gate, |file, chunk| {
                file.write_all(&chunk[..chunk.len() / 2])?;
                Err(std::io::ErrorKind::StorageFull.into())
            });
            let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
            assert_eq!(result.unwrap_err(), full.to_string());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
            let cancelled = apply_with_writer(action, &v, &mut cache, &gate, |file, chunk| {
                file.write_all(chunk)?;
                gate.store(1, Ordering::Release);
                Ok(())
            });
            assert_eq!(cancelled.unwrap_err(), "Cancelled");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
            assert!(cache.tiles.is_empty());
            let prior = City::open(Path::new(&v[0])).unwrap();
            assert_eq!(prior.prefix("Original", 1).unwrap()[0].xy, [100, 25]);
        }
    }
}
