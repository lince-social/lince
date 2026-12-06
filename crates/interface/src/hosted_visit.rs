//! The same place visited from two devices (Workspace stage 088; Hosted world 05.T11 and
//! 05.T12; D05.8, D03.6, D04.7), on the one store and stage 016's authorized query server.
//!
//! **Host.** The street, the house and the ball (fixture B33/B34's hosted starter) are a model
//! document on the one store. A public closure publishes the street, the house and the ball; the
//! editor's restricted source publishes the house interior. The query server holds one grant per
//! principal: the identified editor sees both sources and every field but Records; the public
//! visitor sees the public closure with poses and names only. Only the editor and the host may
//! edit; a visitor's input is refused.
//!
//! **Devices.** Each [`Device`] has its principal, a detail (the page size of its queries) and a
//! runtime cap on the bytes it holds. Before joining, its entry estimate is the exact bytes of
//! every item its grant would deliver for its first view (D05.8: the cost card from the sizes of
//! what is fetched, exact before joining). Walking, it subscribes to the cells around it (D04.7),
//! fetches only items whose revision hash it does not hold, keeps only its current view and admits
//! nothing beyond its cap; its peaks are recorded. An accepted edit tells only the principals whose
//! subscription heard a change; those refetch the changed items alone. Revoked, a device's next
//! request is refused and its cache is cleared. Reconnecting after missed edits, it fetches only
//! what changed.
//!
//! **Presence** (D03.6): a sample is an integer handle scoped to the session, a frame and a
//! fixed-point position in millimetres: 20 bytes, sent on change with a heartbeat each second and
//! expired after three missed heartbeats.

use std::collections::BTreeMap;
use std::path::Path;

use lince_journal::model::query::{Bounds, Fields, Grant, Query, Refused, Server, Source};
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{
    Coordinate, Definition, DefinitionKind, DocOp, Document, Occurrence, Placement, Pose,
};
use lince_scene::ids::{DocumentId, ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

/// The Laboratory's button that runs the replay.
pub const BENCH: &str = "Two devices";
pub const HOST: &str = "host";
pub const EDITOR: &str = "editor";
pub const VISITOR: &str = "visitor";
/// The principals whose input may edit the place.
const WRITERS: [&str; 2] = [HOST, EDITOR];
/// The spatial index's cell edge, metres.
const EDGE: f64 = 1.0;
/// Half the length of street a device's view covers, metres.
const REACH: f64 = 6.0;
/// The bytes of one presence sample.
pub const PRESENCE_BYTES: usize = 20;
/// Seconds between heartbeats, and the heartbeats missed before a presence expires.
const HEARTBEAT: f64 = 1.0;
const MISSED: f64 = 3.0;

/// The hosted place and the identities its grants name.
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

/// The street of sixteen segments along X, the house beside it at 20 m, the ball in front of
/// the house, and four rooms of the house's interior from the editor's restricted source.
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

/// Each principal's grant.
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

/// The view around `x` along the street.
fn view(x: f64) -> Bounds {
    Bounds {
        min: [x - REACH, -1.0, -2.0],
        max: [x + REACH, 4.0, 12.0],
    }
}

/// Every item `principal` may see in `region`, paged at `page`: each with its revision and
/// encoded size.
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

/// The exact bytes `principal` would fetch for the view around `x`, before joining.
pub fn estimate(
    server: &Server,
    principal: &str,
    x: f64,
    page: usize,
) -> Result<(usize, usize), Refused> {
    let items = fetch(server, principal, &view(x), page)?;
    Ok((items.len(), items.iter().map(|i| i.2).sum()))
}

/// One device of one participant.
#[derive(Clone, Debug)]
pub struct Device {
    pub name: &'static str,
    pub principal: &'static str,
    /// Items per page: its detail.
    pub page: usize,
    /// The most bytes it holds.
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

    /// Bytes and items held now.
    pub fn held(&self) -> (usize, usize) {
        (self.cache.values().map(|c| c.1).sum(), self.cache.len())
    }

    /// The names of what it holds.
    pub fn names(&self) -> Vec<String> {
        self.cache
            .values()
            .filter_map(|c| c.2.as_ref().map(|n| n.to_string()))
            .collect()
    }

    /// Walks to `x`: subscribes to the view there and fetches what it lacks within its cap. A
    /// refused request clears what it holds. Returns the items fetched now.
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

    /// Its presence at time `now`, sent when its position changed or a heartbeat is due.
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

/// The presences the host has heard: handle, last heard, position in millimetres.
#[derive(Clone, Debug, Default)]
pub struct Presences {
    heard: BTreeMap<u16, (f64, [i32; 3])>,
}

impl Presences {
    fn heard(&mut self, handle: u16, now: f64, mm: [i32; 3]) {
        self.heard.insert(handle, (now, mm));
    }

    /// Drops presences missing three heartbeats; the handles still present.
    pub fn expire(&mut self, now: f64) -> Vec<u16> {
        self.heard
            .retain(|_, (t, _)| now - *t <= MISSED * HEARTBEAT);
        self.heard.keys().copied().collect()
    }
}

/// The hosted session: the store, the server and the devices.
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

    /// Moves the ball `dx` metres along the street as `principal`; the principals whose
    /// subscription heard it. Refused for a principal without an edit grant.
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

    /// The fields `principal`'s grant publishes to it.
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

/// The two-device replay: the status line and the lines under it.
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

    // The cost card before joining, then the join: the bytes fetched are the estimate.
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

    // Both walk to the house, each with its own view and detail.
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

    // The editor moves the ball; the visitor's input is refused.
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

    // The visitor's grant is revoked: its next request is refused and it holds nothing.
    s.server.revoke(VISITOR);
    let after = phone.walk_to(&mut s.server, phone.at);
    let (held, items) = phone.held();
    lines.push(format!(
        "Visitor revoked · {} · the phone holds {items} items, {}",
        after.map_or_else(|e| format!("refused: {e}"), |n| format!("{n} fetched")),
        kib(held)
    ));
    phone.connected = false;

    // The desktop disconnects; the host moves the ball; the desktop reconnects and fetches only
    // what changed.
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

    // The desktop walks on to the end of the street.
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
        // Walking again fetches nothing it already holds.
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
