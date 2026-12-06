//! Native scheduled observations. A worker-free image-space model produces one 8×8 luma layer.
//! Source imagery stays in its owner's files; only derived cells, evidence and manual edits persist.
use lince_content::{
    reactive::{RtExt, Signal},
    vocab::ItemId,
    world::{TimerId, World},
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_world::package::{digest, hex};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::Path,
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Revision {
    time: u64,
    id: String,
    cells: Vec<u8>,
    views: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Saved {
    source: String,
    target: String,
    cadence: u64,
    expiry: u64,
    required: Vec<String>,
    history: Vec<Revision>,
    pins: BTreeSet<String>,
    edits: BTreeMap<usize, u8>,
    status: String,
}
impl Default for Saved {
    fn default() -> Self {
        Self {
            source: String::new(),
            target: "Observed surface".into(),
            cadence: 60,
            expiry: 120,
            required: vec!["front".into()],
            history: vec![],
            pins: BTreeSet::new(),
            edits: BTreeMap::new(),
            status: "Stopped.".into(),
        }
    }
}
impl Saved {
    fn compact(&mut self, now: u64) {
        let mut hours = BTreeSet::new();
        let mut keep = Vec::new();
        for r in self.history.iter().rev() {
            let age = now.saturating_sub(r.time);
            if self.pins.contains(&r.id)
                || keep.len() < 60
                || (age < 86400 && hours.insert(r.time / 3600))
            {
                keep.push(r.clone())
            }
        }
        keep.reverse();
        self.history = keep
    }
    fn publish(&mut self, now: u64, revision: Revision) {
        if self.history.last().is_none_or(|r| r.id != revision.id) {
            self.history.push(revision)
        }
        self.compact(now);
    }
    fn display(&self) -> String {
        let Some(r) = self.history.last() else {
            return self.status.clone();
        };
        let mut composed = r.cells.clone();
        for (&i, &c) in &self.edits {
            if let Some(place) = composed.get_mut(i) {
                *place = c
            }
        }
        format!(
            "{}\n{} · {} · {} retained revisions · {} manual cells.\n{}",
            self.status,
            self.target,
            &r.id[..r.id.len().min(12)],
            self.history.len(),
            self.edits.len(),
            composed
                .chunks(8)
                .map(|row| row
                    .iter()
                    .map(|v| format!("{v:3}"))
                    .collect::<Vec<_>>()
                    .join(" "))
                .collect::<Vec<_>>()
                .join("\n")
        )
    }
}
/// A day of updates once a minute through the layer's own history (the first revision pinned,
/// one manual cell): what the history keeps, as the Laboratory shows it.
pub(crate) fn day_of_minute_updates() -> String {
    let mut s = Saved::default();
    s.edits.insert(4, 177);
    for n in 0..1440u64 {
        let t = n * 60;
        s.publish(
            t,
            Revision {
                time: t,
                id: n.to_string(),
                cells: vec![(n % 256) as u8; 64],
                views: vec!["front".into()],
            },
        );
        if n == 0 {
            s.pins.insert("0".into());
        }
    }
    let first = s.history.first().map_or("none", |r| r.id.as_str());
    let last = s.history.last().map_or("none", |r| r.id.as_str());
    format!(
        "A day of 1440 minute updates · {} revisions kept (the latest 60, one per hour of the day, the pins) · oldest {first} (pinned) · newest {last} · {} manual cell kept",
        s.history.len(),
        s.edits.len()
    )
}
#[derive(Deserialize)]
struct Capture {
    camera: String,
    frame: String,
    unix_seconds: u64,
    image: String,
}
fn measure(s: &Saved, now: u64) -> Result<Revision, String> {
    let path = Path::new(&s.source);
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > 65536 {
        return Err("Capture manifest exceeds 64 KiB".into());
    }
    let captures: Vec<Capture> =
        serde_json::from_reader(std::fs::File::open(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut sums = [0u32; 64];
    let mut evidence = Vec::new();
    let mut earliest = now;
    let mut latest = 0;
    for name in &s.required {
        let mut found = captures.iter().filter(|c| &c.camera == name);
        let c = found
            .next()
            .ok_or_else(|| format!("Missing required camera {name}"))?;
        if found.next().is_some()
            || c.frame != s.target
            || c.unix_seconds > now
            || now - c.unix_seconds > s.expiry
        {
            return Err(format!(
                "Stale, ambiguous or unregistered capture from {name}"
            ));
        }
        earliest = earliest.min(c.unix_seconds);
        latest = latest.max(c.unix_seconds);
        if latest - earliest > 2 {
            return Err("Registered views differ by more than two seconds".into());
        }
        let file = path.parent().unwrap_or(Path::new(".")).join(&c.image);
        let mut reader = image::ImageReader::open(file).map_err(|e| e.to_string())?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(1024);
        limits.max_image_height = Some(1024);
        limits.max_alloc = Some(8 << 20);
        reader.limits(limits);
        let samples = reader
            .decode()
            .map_err(|e| e.to_string())?
            .resize_exact(8, 8, image::imageops::FilterType::Triangle)
            .to_luma8()
            .into_raw();
        for (i, b) in samples.iter().enumerate() {
            sums[i] += u32::from(*b)
        }
        evidence.push(format!(
            "{name}:{}:{}",
            c.unix_seconds,
            hex(&digest(&samples))
        ));
    }
    let cells = sums.map(|n| (n / s.required.len() as u32) as u8).to_vec();
    let identity = serde_json::to_vec(&("registered-luma-8x8-v1", &s.target, &evidence, &cells))
        .map_err(|e| e.to_string())?;
    Ok(Revision {
        time: now,
        id: hex(&digest(&identity)),
        cells,
        views: evidence,
    })
}
struct Active {
    saved: Saved,
    epoch: u64,
    running: bool,
    timer: Option<TimerId>,
    remaining: u16,
    signal: Signal<Arc<str>>,
}
#[derive(Default)]
struct Sessions(RefCell<Vec<(ItemId, Rc<RefCell<Active>>)>>);
fn stop(w: &mut World, task: &mut Active) {
    task.epoch = task.epoch.wrapping_add(1);
    task.running = false;
    if let Some(t) = task.timer.take() {
        w.cancel_timer(t)
    }
}
fn show(w: &mut World, a: &Active) {
    w.set(a.signal, Arc::from(a.saved.display()));
}
fn tick(w: &mut World, rc: &Rc<RefCell<Active>>, epoch: u64) {
    let mut t = rc.borrow_mut();
    if epoch != t.epoch || !t.running {
        return;
    }
    t.timer = None;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    match measure(&t.saved, now) {
        Ok(r) => {
            t.saved.publish(now, r);
            t.saved.status = format!("Updated at {now} UTC seconds.");
        }
        Err(e) => {
            t.saved.status =
                format!("Coverage unavailable at {now}: {e}. Last valid layer retained.");
        }
    }
    t.remaining -= 1;
    if t.remaining == 0 {
        stop(w, &mut t);
        t.saved.status.push_str(" Run budget used.");
    }
    show(w, &t);
    if t.running {
        let timeout = t.saved.cadence * 1_000_000_000;
        let weak = Rc::downgrade(rc);
        t.timer = Some(w.after(timeout, move |w| {
            if let Some(rc) = weak.upgrade() {
                tick(w, &rc, epoch)
            }
        }));
    }
}
const KIND: &str = "place.periodic-observation";
pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: KIND,
    name: "Refresh an observed layer",
    description: "Schedule bounded, registered observations while preserving authored cell edits.",
    size: [680., 720.],
    group: lince_workspace::model::StoreGroup::Castles,
};
pub(crate) const COMPONENTS: crate::store::ComponentKinds = crate::store::ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    seeded: "seeded.periodic-observation",
    starting: |_| vec![],
    seed_ops: |_, _| vec![],
    declare,
    forget: |w, items| {
        if let Some(s) = w.ext::<Sessions>() {
            s.0.borrow_mut().retain(|(id, t)| {
                if items.contains(id) {
                    stop(w, &mut t.borrow_mut());
                    false
                } else {
                    true
                }
            })
        }
    },
};
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let mut saved = settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(s) if &**k == "observed.layer.v1" => serde_json::from_str::<Saved>(s).ok(),
            _ => None,
        })
        .unwrap_or_default();
    saved.status = "Stopped. Previous derived revisions and edits are available.".into();
    let scope = w.kept_scope(item);
    let signal = w.within(scope, |w| w.signal(Arc::<str>::from(saved.display())));
    let task = Rc::new(RefCell::new(Active {
        saved,
        epoch: 0,
        running: false,
        timer: None,
        remaining: 0,
        signal,
    }));
    let sessions = w.ext::<Sessions>().unwrap_or_else(|| {
        let s = Rc::new(Sessions::default());
        w.set_ext(s.clone());
        s
    });
    let mut sessions = sessions.0.borrow_mut();
    sessions.retain(|(id, old)| {
        if *id == item {
            stop(w, &mut old.borrow_mut());
            false
        } else {
            true
        }
    });
    sessions.push((item, task.clone()));
    drop(sessions);
    let reader = task.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            serde_json::to_string(&reader.borrow().saved)
                .ok()
                .into_iter()
                .map(|s| {
                    (
                        Text::from("observed.layer.v1"),
                        Value::Text(Text::from(s.as_str())),
                    )
                })
                .collect()
        }),
    );
    let caption = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let body = look::castle_frame(w, root, &caption);
            let t = task.borrow();
            let s = &t.saved;
            let src = look::field(w, body, "Registered capture manifest", &s.source, 1024);
            let target = look::field(w, body, "Target image-space frame", &s.target, 120);
            let cams = look::field(w, body, "Required cameras", &s.required.join(","), 100);
            let cadence = look::field(
                w,
                body,
                "Cadence seconds (1–3600)",
                &s.cadence.to_string(),
                8,
            );
            let expiry = look::field(w, body, "Expiry seconds", &s.expiry.to_string(), 8);
            let edits = look::field(
                w,
                body,
                "Manual cells (0–63 mapped to luma)",
                &serde_json::to_string(&s.edits).unwrap_or_default(),
                1024,
            );
            drop(t);
            let r = task.clone();
            look::button(w, body, "Start 1,440-update schedule", move |w| {
                let input = look::field_text(w, src);
                let frame = look::field_text(w, target);
                let names: Vec<String> = look::field_text(w, cams)
                    .split(',')
                    .map(|x| x.trim().to_owned())
                    .collect();
                let delay = look::field_text(w, cadence).parse::<u64>().unwrap_or(0);
                let ttl = look::field_text(w, expiry).parse::<u64>().unwrap_or(0);
                let mut t = r.borrow_mut();
                if frame.trim().is_empty()
                    || input.is_empty()
                    || !(1..=3600).contains(&delay)
                    || !(1..=86400).contains(&ttl)
                    || names.is_empty()
                    || names.len() > 4
                    || names.iter().any(String::is_empty)
                    || names.iter().collect::<BTreeSet<_>>().len() != names.len()
                {
                    w.set(
                        t.signal,
                        Arc::from("Invalid manifest, cadence, expiry, frame or required cameras."),
                    );
                    return;
                }
                if !t.saved.history.is_empty() && frame != t.saved.target {
                    w.set(
                        t.signal,
                        Arc::from("Use a new observed layer for a different coordinate frame."),
                    );
                    return;
                }
                stop(w, &mut t);
                t.saved.source = input;
                t.saved.target = frame;
                t.saved.required = names;
                t.saved.expiry = ttl;
                t.saved.cadence = delay;
                t.remaining = 1440;
                t.running = true;
                let generation = t.epoch;
                drop(t);
                tick(w, &r, generation);
            });
            let r = task.clone();
            look::button(w, body, "Stop updates", move |w| {
                let mut t = r.borrow_mut();
                stop(w, &mut t);
                t.saved.status = "Stopped. Scheduled publication cancelled.".into();
                show(w, &t);
            });
            let r = task.clone();
            look::button(w, body, "Apply manual cells", move |w| {
                let mut t = r.borrow_mut();
                match serde_json::from_str::<BTreeMap<usize, u8>>(&look::field_text(w, edits)) {
                    Ok(m) if m.keys().all(|k| *k < 64) => {
                        t.saved.edits = m;
                        show(w, &t)
                    }
                    _ => {
                        w.set(t.signal, Arc::from("Invalid manual cell map."));
                    }
                }
            });
            let r = task.clone();
            look::button(w, body, "Pin latest revision", move |w| {
                let mut t = r.borrow_mut();
                if t.saved.pins.len() < 16 {
                    if let Some(id) = t.saved.history.last().map(|x| x.id.clone()) {
                        t.saved.pins.insert(id);
                        t.saved.status = "Pinned latest revision.".into()
                    }
                } else {
                    t.saved.status = "The 16-pin budget is full.".into()
                }
                show(w, &t);
            });
            look::status(w, body, "Observed coverage", move |w| w.get(signal));
        }),
    );
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minute_history_and_manual_overlay_remain_bounded() {
        let mut s = Saved::default();
        s.edits.insert(4, 177);
        for n in 0..1440 {
            let t = n * 60;
            s.publish(
                t,
                Revision {
                    time: t,
                    id: n.to_string(),
                    cells: vec![n as u8; 64],
                    views: vec!["front".into()],
                },
            );
            if n == 0 {
                s.pins.insert("0".into());
            }
        }
        assert!(s.history.len() <= 85);
        assert_eq!(s.history.first().unwrap().id, "0");
        assert_eq!(s.history.last().unwrap().id, "1439");
        assert_eq!(s.edits[&4], 177);
    }
}
