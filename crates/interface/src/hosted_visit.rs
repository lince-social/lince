use std::collections::BTreeMap;
use std::path::Path;

use lince_journal::model::query::{Bounds, Fields, Grant, Query, Refused, Server, Source};
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{
    Coordinate, Definition, DefinitionKind, DocOp, Document, Occurrence, Placement, Pose,
};
use lince_scene::ids::{DocumentId, ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

pub const BENCH: &str = "Two devices";
pub const HOST: &str = "host";
pub const EDITOR: &str = "editor";
pub const VISITOR: &str = "visitor";
const WRITERS: [&str; 2] = [HOST, EDITOR];
const EDGE: f64 = 1.0;
const REACH: f64 = 6.0;
pub const PRESENCE_BYTES: usize = 20;
const HEARTBEAT: f64 = 1.0;
const MISSED: f64 = 3.0;

#[derive(Clone, Debug)]
pub struct Place {
    pub doc: Document,
    pub public: DocumentId,
    pub interior: DocumentId,
    pub ball: SlotId,
}

fn definition(name: &str, source: DocumentId) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: Some(source),
        requires: Vec::new(),
        local_only: false,
        slots: BTreeMap::new(),
    }
}

fn at(x: f64, y: f64, z: f64) -> Pose {
    Pose::at([
        Coordinate::binary(x),
        Coordinate::binary(y),
        Coordinate::binary(z),
    ])
}

pub fn street() -> Place {
    let (public, interior) = (DocumentId::generate(), DocumentId::generate());
    let mut doc = Document::new();
    let mut define = |name, source| {
        let key = RevisionId::generate();
        doc.definitions.insert(key, definition(name, source));
        key
    };
    let segment = define("Street segment", public);
    let house = define("House", public);
    let ball = define("Ball", public);
    let room = define("House interior room", interior);
    let mut place = |key, pose| {
        let slot = SlotId::generate();
        doc.placements.insert(slot, Placement::new(key, pose));
        slot
    };
    for i in 0..16 {
        place(segment, at(f64::from(i) * 2.5, 0.0, 0.0));
    }
    place(house, at(20.0, 0.0, 8.0));
    for i in 0..4 {
        place(room, at(18.5 + f64::from(i), 1.0, 9.0));
    }
    let ball = place(ball, at(22.0, 0.1, 4.0));
    Place {
        doc,
        public,
        interior,
        ball,
    }
}

pub fn grant(p: &Place, principal: &str) -> Option<Grant> {
    let public = Source::Published(p.public);
    let interior = Source::Published(p.interior);
    match principal {
        HOST => Some(Grant::new([public, interior, Source::Local], Fields::ALL)),
        EDITOR => Some(Grant::new(
            [public, interior],
            Fields::ALL.without(Fields::RECORD),
        )),
        VISITOR => Some(Grant::new([public], Fields::POSE.with(Fields::NAME))),
        _ => None,
    }
}

fn view(x: f64) -> Bounds {
    Bounds {
        min: [x - REACH, -1.0, -2.0],
        max: [x + REACH, 4.0, 12.0],
    }
}

fn fetch(
    server: &Server,
    principal: &str,
    region: &Bounds,
    page: usize,
) -> Result<Vec<(Occurrence, [u8; 32], usize, Option<Text>)>, Refused> {
    let mut out = Vec::new();
    let mut after = None;
    for _ in 0..1_024 {
        let answer = server.query(
            principal,
            &Query {
                region: Some(*region),
                limit: page,
                after,
                ..Query::default()
            },
        )?;
        for item in &answer.reply.items {
            out.push((
                item.key.clone(),
                item.revision(),
                item.encode().len(),
                item.name.clone(),
            ));
        }
        match answer.reply.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    Ok(out)
}

pub fn estimate(
    server: &Server,
    principal: &str,
    x: f64,
    page: usize,
) -> Result<(usize, usize), Refused> {
    let items = fetch(server, principal, &view(x), page)?;
    Ok((items.len(), items.iter().map(|i| i.2).sum()))
}

#[derive(Clone, Debug)]
pub struct Device {
    pub name: &'static str,
    pub principal: &'static str,
    pub page: usize,
    pub cap: usize,
    pub handle: u16,
    pub connected: bool,
    pub at: f64,
    cache: BTreeMap<Occurrence, ([u8; 32], usize, Option<Text>)>,
    pub fetched: usize,
    pub fetched_items: usize,
    pub refused_items: usize,
    pub peak_bytes: usize,
    pub peak_items: usize,
    pub presence_bytes: usize,
    sent: Option<(f64, [i32; 3])>,
}

impl Device {
    pub fn new(
        name: &'static str,
        principal: &'static str,
        page: usize,
        cap: usize,
        handle: u16,
    ) -> Device {
        Device {
            name,
            principal,
            page,
            cap,
            handle,
            connected: true,
            at: 0.0,
            cache: BTreeMap::new(),
            fetched: 0,
            fetched_items: 0,
            refused_items: 0,
            peak_bytes: 0,
            peak_items: 0,
            presence_bytes: 0,
            sent: None,
        }
    }

    pub fn held(&self) -> (usize, usize) {
        (self.cache.values().map(|c| c.1).sum(), self.cache.len())
    }

    pub fn names(&self) -> Vec<String> {
        self.cache
            .values()
            .filter_map(|c| c.2.as_ref().map(|n| n.to_string()))
            .collect()
    }

    pub fn walk_to(&mut self, server: &mut Server, x: f64) -> Result<usize, Refused> {
        self.at = x;
        if !self.connected {
            return Ok(0);
        }
        let region = view(x);
        let items = match server
            .subscribe(self.principal, &region)
            .and_then(|()| fetch(server, self.principal, &region, self.page))
        {
            Ok(items) => items,
            Err(e) => {
                self.cache.clear();
                return Err(e);
            }
        };
        let keep: Vec<&Occurrence> = items.iter().map(|i| &i.0).collect();
        self.cache.retain(|k, _| keep.contains(&k));
        let mut now = 0;
        for (key, hash, bytes, name) in items {
            if self.cache.get(&key).is_some_and(|c| c.0 == hash) {
                continue;
            }
            let held = self.held().0 - self.cache.get(&key).map_or(0, |c| c.1);
            if held + bytes > self.cap {
                self.cache.remove(&key);
                self.refused_items += 1;
                continue;
            }
            self.cache.insert(key, (hash, bytes, name));
            self.fetched += bytes;
            self.fetched_items += 1;
            now += 1;
        }
        let (bytes, count) = self.held();
        self.peak_bytes = self.peak_bytes.max(bytes);
        self.peak_items = self.peak_items.max(count);
        Ok(now)
    }

    pub fn presence(&mut self, now: f64, table: &mut Presences) {
        if !self.connected {
            return;
        }
        let mm = [(self.at * 1000.0).round() as i32, 0, 0];
        let due = match self.sent {
            None => true,
            Some((t, last)) => last != mm || now - t >= HEARTBEAT,
        };
        if due {
            self.sent = Some((now, mm));
            self.presence_bytes += PRESENCE_BYTES;
            table.heard(self.handle, now, mm);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Presences {
    heard: BTreeMap<u16, (f64, [i32; 3])>,
}

impl Presences {
    fn heard(&mut self, handle: u16, now: f64, mm: [i32; 3]) {
        self.heard.insert(handle, (now, mm));
    }

    pub fn expire(&mut self, now: f64) -> Vec<u16> {
        self.heard
            .retain(|_, (t, _)| now - *t <= MISSED * HEARTBEAT);
        self.heard.keys().copied().collect()
    }
}

pub struct Session {
    pub store: ModelStore,
    pub server: Server,
    pub place: Place,
    edits: u32,
}

impl Session {
    pub fn open(dir: &Path) -> Result<Session, String> {
        let place = street();
        let store = ModelStore::create_dir(dir, place.doc.clone()).map_err(|e| e.to_string())?;
        let mut server = Server::new(EDGE);
        for principal in [HOST, EDITOR, VISITOR] {
            if let Some(g) = grant(&place, principal) {
                server.grant(store.document(), principal, g);
            }
        }
        Ok(Session {
            store,
            server,
            place,
            edits: 0,
        })
    }

    pub fn move_ball(&mut self, principal: &str, dx: f64) -> Result<Vec<String>, String> {
        if !WRITERS.contains(&principal) {
            return Err(format!("the {principal}'s input does not edit the place"));
        }
        let from = self
            .store
            .document()
            .placements
            .get(&self.place.ball)
            .map(|p| p.pose)
            .ok_or("the ball is not in the place")?;
        let m = from.metres();
        let to = from.moved_to([
            Coordinate::binary(m[0] + dx),
            Coordinate::binary(m[1]),
            Coordinate::binary(m[2]),
        ]);
        self.edits += 1;
        let ops = vec![DocOp::Move {
            slot: self.place.ball,
            from,
            to,
        }];
        let edit = Edit {
            request: Text::from(format!("{principal}-moves-ball-{}", self.edits)),
            actor: None,
            ops: ops.clone(),
        };
        self.store.accept(&edit).map_err(|e| e.to_string())?;
        Ok(self
            .server
            .note(self.store.document(), &ops)
            .iter()
            .map(|p| p.to_string())
            .collect())
    }

    pub fn published(&self, principal: &str) -> String {
        self.server
            .mask(principal)
            .map_or_else(|| "nothing".to_string(), |m| m.fields.names().join(", "))
    }
}

fn kib(bytes: usize) -> String {
    format!("{bytes} B")
}

fn device_line(d: &Device) -> String {
    let (held, items) = d.held();
    format!(
        "{} ({}) · at {:.0} m · holds {items} items, {} of {} · peak {} items, {} · fetched {} \
         items, {} · over cap {} · presence {}",
        d.name,
        d.principal,
        d.at,
        kib(held),
        kib(d.cap),
        d.peak_items,
        kib(d.peak_bytes),
        d.fetched_items,
        kib(d.fetched),
        d.refused_items,
        kib(d.presence_bytes)
    )
}

pub fn bench() -> (String, Vec<String>) {
    match replay() {
        Ok(done) => done,
        Err(why) => (format!("{BENCH}: {why}"), Vec::new()),
    }
}

fn replay() -> Result<(String, Vec<String>), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut s = Session::open(&dir.path().join("street"))?;
    let mut desktop = Device::new("Desktop", EDITOR, 64, 64 * 1024, 1);
    let mut phone = Device::new("Phone", VISITOR, 16, 4 * 1024, 2);
    let mut presences = Presences::default();
    let mut lines = Vec::new();
    let mut outside = Vec::new();
    let text = |e: Refused| e.to_string();

    for d in [&mut desktop, &mut phone] {
        let (items, bytes) = estimate(&s.server, d.principal, 0.0, d.page).map_err(text)?;
        d.walk_to(&mut s.server, 0.0).map_err(text)?;
        let exact = d.fetched == bytes.min(d.cap) || d.refused_items > 0;
        if !exact {
            outside.push(format!("{}'s estimate", d.name));
        }
        lines.push(format!(
            "Entry estimate · {} ({}) · {items} items, {} before joining; fetched {} on joining",
            d.name,
            d.principal,
            kib(bytes),
            kib(d.fetched)
        ));
    }

    let mut now = 0.0;
    for x in [5.0, 10.0, 15.0, 20.0] {
        now += 1.0;
        for d in [&mut desktop, &mut phone] {
            d.walk_to(&mut s.server, x).map_err(text)?;
            d.presence(now, &mut presences);
        }
    }
    lines.push(format!(
        "Published fields · editor: {} · visitor: {}",
        s.published(EDITOR),
        s.published(VISITOR)
    ));
    let interior_seen = |d: &Device| d.names().iter().filter(|n| n.contains("interior")).count();
    lines.push(format!(
        "At the house · the desktop shows {} interior rooms, the phone {}",
        interior_seen(&desktop),
        interior_seen(&phone)
    ));

    let told = s.move_ball(EDITOR, 1.0)?;
    let mut refreshed = Vec::new();
    for d in [&mut desktop, &mut phone] {
        if told.iter().any(|p| p == d.principal) {
            let n = d.walk_to(&mut s.server, d.at).map_err(text)?;
            refreshed.push(format!("{} {n}", d.name));
        }
    }
    lines.push(format!(
        "Editor moved the ball · heard by {} · refetched: {}",
        told.join(", "),
        refreshed.join(", ")
    ));
    match s.move_ball(VISITOR, 1.0) {
        Err(why) => lines.push(format!("Visitor input · refused: {why}")),
        Ok(_) => outside.push("the visitor's edit".to_string()),
    }

    s.server.revoke(VISITOR);
    let after = phone.walk_to(&mut s.server, phone.at);
    let (held, items) = phone.held();
    lines.push(format!(
        "Visitor revoked · {} · the phone holds {items} items, {}",
        after.map_or_else(|e| format!("refused: {e}"), |n| format!("{n} fetched")),
        kib(held)
    ));
    phone.connected = false;

    desktop.connected = false;
    s.move_ball(HOST, -2.0)?;
    now += 4.0;
    let present = presences.expire(now);
    desktop.connected = true;
    let changed = desktop.walk_to(&mut s.server, desktop.at).map_err(text)?;
    lines.push(format!(
        "Desktop reconnected · fetched {changed} changed item(s) · presences after 3 missed \
         heartbeats: {}",
        present.len()
    ));
    if changed != 1 {
        outside.push("the reconnect".to_string());
    }

    for x in [25.0, 30.0, 35.0] {
        now += 1.0;
        desktop.walk_to(&mut s.server, x).map_err(text)?;
        desktop.presence(now, &mut presences);
    }
    lines.push(format!("Device · {}", device_line(&desktop)));
    lines.push(format!("Device · {}", device_line(&phone)));
    lines.push(format!(
        "Host store · {} receipts · revision {}",
        s.store.receipts().count(),
        s.store.revision().short()
    ));
    if desktop.peak_bytes > desktop.cap || phone.peak_bytes > phone.cap {
        outside.push("a device cap".to_string());
    }
    let verdict = if outside.is_empty() {
        "within the declaration".to_string()
    } else {
        format!("outside the declaration at {}", outside.join(", "))
    };
    let status = format!(
        "Two devices: the editor and the visitor walked the street; the ball moved twice, the \
         visitor revoked, the desktop reconnected; {verdict}"
    );
    Ok((status, lines))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().unwrap();
        let s = Session::open(&dir.path().join("street")).unwrap();
        (dir, s)
    }

    #[test]
    fn the_entry_estimate_is_what_joining_fetches() {
        let (_dir, mut s) = session();
        let mut d = Device::new("Desktop", EDITOR, 64, 1 << 20, 1);
        let (items, bytes) = estimate(&s.server, EDITOR, 20.0, 64).unwrap();
        assert_eq!(d.walk_to(&mut s.server, 20.0).unwrap(), items);
        assert_eq!(d.fetched, bytes);
        assert_eq!(d.walk_to(&mut s.server, 20.0).unwrap(), 0);
    }

    #[test]
    fn the_visitor_sees_the_public_place_with_poses_and_names_only() {
        let (_dir, mut s) = session();
        let mut editor = Device::new("Desktop", EDITOR, 64, 1 << 20, 1);
        let mut visitor = Device::new("Phone", VISITOR, 16, 1 << 20, 2);
        editor.walk_to(&mut s.server, 20.0).unwrap();
        visitor.walk_to(&mut s.server, 20.0).unwrap();
        assert_eq!(s.published(VISITOR), "pose, name");
        assert!(editor.names().iter().any(|n| n.contains("interior")));
        assert!(!visitor.names().iter().any(|n| n.contains("interior")));
        assert!(visitor.names().iter().any(|n| n == "Ball"));
    }

    #[test]
    fn only_the_editor_edits_and_the_heard_change_is_fetched_alone() {
        let (_dir, mut s) = session();
        let mut editor = Device::new("Desktop", EDITOR, 64, 1 << 20, 1);
        let mut visitor = Device::new("Phone", VISITOR, 16, 1 << 20, 2);
        editor.walk_to(&mut s.server, 20.0).unwrap();
        visitor.walk_to(&mut s.server, 20.0).unwrap();
        assert!(s.move_ball(VISITOR, 1.0).is_err());
        assert_eq!(s.store.receipts().count(), 0);
        let told = s.move_ball(EDITOR, 1.0).unwrap();
        assert!(told.iter().any(|p| p == EDITOR) && told.iter().any(|p| p == VISITOR));
        assert_eq!(editor.walk_to(&mut s.server, 20.0).unwrap(), 1);
        assert_eq!(visitor.walk_to(&mut s.server, 20.0).unwrap(), 1);
    }

    #[test]
    fn a_revoked_device_holds_nothing_and_a_reconnect_fetches_only_the_change() {
        let (_dir, mut s) = session();
        let mut editor = Device::new("Desktop", EDITOR, 64, 1 << 20, 1);
        let mut visitor = Device::new("Phone", VISITOR, 16, 1 << 20, 2);
        editor.walk_to(&mut s.server, 20.0).unwrap();
        visitor.walk_to(&mut s.server, 20.0).unwrap();
        s.server.revoke(VISITOR);
        assert_eq!(visitor.walk_to(&mut s.server, 20.0), Err(Refused::NoGrant));
        assert_eq!(visitor.held(), (0, 0));
        editor.connected = false;
        s.move_ball(HOST, -2.0).unwrap();
        editor.connected = true;
        assert_eq!(editor.walk_to(&mut s.server, 20.0).unwrap(), 1);
    }

    #[test]
    fn a_small_cap_admits_nothing_beyond_it() {
        let (_dir, mut s) = session();
        let mut phone = Device::new("Phone", VISITOR, 16, 200, 2);
        phone.walk_to(&mut s.server, 20.0).unwrap();
        assert!(phone.held().0 <= 200);
        assert!(phone.refused_items > 0);
    }

    #[test]
    fn presence_is_small_sent_on_change_and_expires_after_three_heartbeats() {
        let mut table = Presences::default();
        let mut d = Device::new("Desktop", EDITOR, 64, 1 << 20, 7);
        d.presence(0.0, &mut table);
        d.presence(0.5, &mut table);
        assert_eq!(d.presence_bytes, PRESENCE_BYTES);
        d.presence(1.0, &mut table);
        assert_eq!(d.presence_bytes, 2 * PRESENCE_BYTES);
        assert_eq!(table.expire(3.5), vec![7]);
        assert_eq!(table.expire(4.5), Vec::<u16>::new());
    }

    #[test]
    fn the_replay_stays_within_its_declaration() {
        let (status, lines) = bench();
        assert!(
            status.ends_with("within the declaration"),
            "{status}\n{lines:#?}"
        );
        assert!(lines.contains(&"Published fields · editor: pose, definition, name, source, overridden · visitor: pose, name".to_string()));
        assert!(lines.contains(
            &"At the house · the desktop shows 4 interior rooms, the phone 0".to_string()
        ));
        for line in [
            "Editor moved the ball · heard by editor, visitor · refetched: Desktop 1, Phone 1",
            "Visitor input · refused: the visitor's input does not edit the place",
            "Visitor revoked · refused: no grant is held · the phone holds 0 items, 0 B",
            "Desktop reconnected · fetched 1 changed item(s) · presences after 3 missed heartbeats: 0",
        ] {
            assert!(lines.iter().any(|l| l == line), "{line}\n{lines:#?}");
        }
    }
}
