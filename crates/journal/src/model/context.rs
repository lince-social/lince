#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use lince_scene::doc::{Document, NO_ROTATION, Occurrence, Rotation, multiply, normalized, rotate};
use lince_scene::ids::{ObjectId, RecordId, RevisionId, SlotId};
use lince_scene::model::Text;

use super::codec::Hash;
use super::query::fixture::Fixture;
use super::query::{self, Bounds, Captured, Fields, Item, Placed, Principal, Server, Source};
use super::tree::digest;
use crate::codec::Writer;

pub const UNITS: &str = "m";
pub const CAP: usize = 32 * 1024;
pub const MIN_CAP: usize = 1024;
pub const MAX_SELECTION: usize = 65_536;
pub const MAX_NEARBY: usize = 16;
pub const NEAR: f64 = 1.0;
pub const MAX_ALIASES: usize = 1 << 20;
const KEEP_SNAPSHOTS: usize = 4;
const KEEP_HANDLES: usize = 16;
const RESERVE: usize = 64;
const CONTEXT_FORMAT: u8 = 1;
const DELTA_FORMAT: u8 = 2;

pub type Alias = u32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub anchor: Option<Alias>,
    pub origin: [f64; 3],
    pub rotation: Rotation,
    pub scale: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub alias: Alias,
    pub placed: Option<Placed>,
    pub definition: Option<(RevisionId, ObjectId)>,
    pub name: Option<Text>,
    pub source: Option<Source>,
    pub record: Option<Option<RecordId>>,
    pub overridden: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Omitted {
    pub fields: Fields,
    pub unavailable: u64,
    pub members: u64,
    pub nearby: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Continuation {
    pub handle: u32,
    pub revision: Hash,
    pub after: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    pub revision: Hash,
    pub selection: Hash,
    pub epoch: u64,
    pub fields: Fields,
    pub units: &'static str,
    pub frame: Option<Frame>,
    pub bounds: Option<Bounds>,
    pub identities: Vec<(Alias, Occurrence)>,
    pub first: u64,
    pub total: u64,
    pub members: Vec<Member>,
    pub nearby: Vec<Member>,
    pub omitted: Omitted,
    pub next: Option<Continuation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Delta {
    pub from: Hash,
    pub revision: Hash,
    pub selection: Hash,
    pub epoch: u64,
    pub fields: Fields,
    pub frame: Option<Frame>,
    pub bounds: Option<Bounds>,
    pub identities: Vec<(Alias, Occurrence)>,
    pub total: u64,
    pub changed: Vec<Member>,
    pub removed: Vec<Alias>,
    pub nearby: Option<Vec<Member>>,
    pub omitted: Omitted,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Served {
    Whole(Context),
    Delta(Delta),
}

impl Served {
    pub fn revision(&self) -> Hash {
        match self {
            Served::Whole(c) => c.revision,
            Served::Delta(d) => d.revision,
        }
    }

    pub fn omitted(&self) -> Omitted {
        match self {
            Served::Whole(c) => c.omitted,
            Served::Delta(d) => d.omitted,
        }
    }

    pub fn total(&self) -> u64 {
        match self {
            Served::Whole(c) => c.total,
            Served::Delta(d) => d.total,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        match self {
            Served::Whole(c) => c.encode(),
            Served::Delta(d) => d.encode(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub selection: &'a [Occurrence],
    pub outside: u64,
    pub cap: usize,
    pub since: Option<Hash>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Query(query::Refused),
    Selection,
    Cap,
    Expired,
    Aliases,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Query(e) => fmt::Display::fmt(e, f),
            Refused::Selection => {
                write!(f, "a selection names at most {MAX_SELECTION} occurrences")
            }
            Refused::Cap => write!(f, "a context's byte cap is {MIN_CAP} to {CAP} bytes"),
            Refused::Expired => f.write_str("the continuation expired: what it captured changed"),
            Refused::Aliases => f.write_str("the session has given all its aliases"),
        }
    }
}

impl std::error::Error for Refused {}

#[derive(Clone, Debug)]
struct Entry {
    key: Occurrence,
    revision: Hash,
    member: Member,
}

struct Built {
    epoch: u64,
    fields: Fields,
    frame: Option<Frame>,
    bounds: Option<Bounds>,
    members: Vec<Entry>,
    nearby: Vec<Entry>,
    nearby_total: u64,
    unavailable: u64,
    selection: Hash,
    nearby_revision: Hash,
    revision: Hash,
}

#[derive(Clone, Debug)]
struct Snapshot {
    epoch: u64,
    fields: Fields,
    members: BTreeMap<Alias, Hash>,
    nearby: Hash,
}

#[derive(Clone, Debug)]
struct Kept {
    handle: u32,
    selection: Vec<Occurrence>,
    outside: u64,
    cap: usize,
    revision: Hash,
}

#[derive(Clone, Debug)]
pub struct Session {
    principal: Principal,
    scope: Option<(query::ProjectionIdentity, u64)>,
    retired_aliases: Alias,
    revision: Option<u64>,
    aliases: BTreeMap<Occurrence, Alias>,
    by_alias: Vec<(Occurrence, bool, u64)>,
    snapshots: VecDeque<(Hash, Snapshot)>,
    handles: VecDeque<Kept>,
    next_handle: u32,
    latest: Option<Hash>,
}

impl Session {
    pub fn new(principal: &str) -> Session {
        Session {
            principal: Principal::from(principal),
            scope: None,
            retired_aliases: 0,
            revision: None,
            aliases: BTreeMap::new(),
            by_alias: Vec::new(),
            snapshots: VecDeque::new(),
            handles: VecDeque::new(),
            next_handle: 0,
            latest: None,
        }
    }

    pub fn principal(&self) -> &str {
        &self.principal
    }

    pub fn occurrence(&self, alias: Alias) -> Option<&Occurrence> {
        let key = &self.by_alias.get(self.slot(alias)?)?.0;
        (self.alias_of(key) == Some(alias)).then_some(key)
    }

    pub fn alias_of(&self, occurrence: &Occurrence) -> Option<Alias> {
        self.aliases.get(occurrence).copied()
    }

    pub fn latest(&self) -> Option<Hash> {
        self.latest
    }

    fn alias(&mut self, server: &Server, key: &Occurrence) -> Result<Alias, Refused> {
        let arrival = server
            .arrival(&self.principal, key)
            .ok_or(Refused::Expired)?;
        if let Some(a) = self.aliases.get(key)
            && let Some(i) = self.slot(*a)
            && self.by_alias[i].2 == arrival
        {
            return Ok(*a);
        }
        if self.aliases.contains_key(key) {
            self.snapshots.clear();
            self.latest = None;
        }
        if self.by_alias.len() >= MAX_ALIASES {
            return Err(Refused::Aliases);
        }
        let next = self.by_alias.len().checked_add(1).ok_or(Refused::Aliases)?;
        let alias = self
            .retired_aliases
            .checked_add(Alias::try_from(next).map_err(|_| Refused::Aliases)?)
            .ok_or(Refused::Aliases)?;
        self.aliases.insert(key.clone(), alias);
        self.by_alias.push((key.clone(), false, arrival));
        Ok(alias)
    }

    fn told(&self, alias: Alias) -> bool {
        self.slot(alias).is_some_and(|at| self.by_alias[at].1)
    }

    fn slot(&self, alias: Alias) -> Option<usize> {
        let at = usize::try_from(alias.checked_sub(self.retired_aliases)?)
            .ok()?
            .checked_sub(1)?;
        (at < self.by_alias.len()).then_some(at)
    }

    fn tell(&mut self, identities: &[(Alias, Occurrence)]) {
        for (alias, _) in identities {
            if let Some(at) = self.slot(*alias) {
                self.by_alias[at].1 = true;
            }
        }
    }

    fn identity(
        &self,
        alias: Alias,
        identities: &[(Alias, Occurrence)],
    ) -> Option<(Alias, Occurrence)> {
        if self.told(alias) || identities.iter().any(|(a, _)| *a == alias) {
            return None;
        }
        self.occurrence(alias).map(|o| (alias, o.clone()))
    }

    fn bind(&mut self, server: &Server, doc: &Document) -> Result<(), Refused> {
        let scope = server
            .projection_identity(&self.principal)
            .zip(server.epoch(&self.principal));
        if self.scope != scope {
            self.retired_aliases = self
                .retired_aliases
                .saturating_add(self.by_alias.len() as u32);
            self.aliases.clear();
            self.by_alias.clear();
            self.snapshots.clear();
            self.handles.clear();
            self.latest = None;
            self.scope = scope;
        }
        let revision = server.projection_revision(&self.principal).map(|(_, n)| n);
        if self.revision != revision {
            self.handles.clear();
            self.revision = revision;
        }
        if !server.serves_document(&self.principal, doc) {
            return Err(Refused::Query(query::Refused::NoGrant));
        }
        Ok(())
    }

    pub fn projected_item<'a>(&self, server: &'a Server, alias: Alias) -> Option<&'a Item> {
        let scope = server
            .projection_identity(&self.principal)
            .zip(server.epoch(&self.principal));
        if self.scope != scope || !self.told(alias) {
            return None;
        }
        let key = self.occurrence(alias)?;
        if server.arrival(&self.principal, key)? != self.by_alias[self.slot(alias)?].2 {
            return None;
        }
        server.item(&self.principal, key).ok()?
    }

    pub fn serve(
        &mut self,
        server: &Server,
        doc: &Document,
        request: &Request<'_>,
    ) -> Result<Served, Refused> {
        if !(MIN_CAP..=CAP).contains(&request.cap) {
            return Err(Refused::Cap);
        }
        self.bind(server, doc)?;
        let b = self.build(server, request.selection, request.outside)?;
        let delta = request.since.and_then(|since| {
            let (from, old) = self.snapshots.iter().find(|(r, _)| *r == since)?;
            (old.epoch == b.epoch && old.fields == b.fields).then(|| self.delta(*from, old, &b))
        });
        if let Some(delta) = delta
            && delta.encode().len() <= request.cap
        {
            self.tell(&delta.identities);
            self.remember(&b);
            return Ok(Served::Delta(delta));
        }
        let mut selection = request.selection.to_vec();
        selection.sort_unstable();
        selection.dedup();
        let kept = Kept {
            handle: 0,
            selection,
            outside: request.outside,
            cap: request.cap,
            revision: b.revision,
        };
        let context = self.page(&b, 0, &kept)?;
        self.remember(&b);
        Ok(Served::Whole(context))
    }

    pub fn resume(
        &mut self,
        server: &Server,
        doc: &Document,
        continuation: &Continuation,
    ) -> Result<Context, Refused> {
        self.bind(server, doc)?;
        let at = self
            .handles
            .iter()
            .position(|k| k.handle == continuation.handle && k.revision == continuation.revision)
            .ok_or(Refused::Expired)?;
        let kept = self.handles[at].clone();
        let b = self.build(server, &kept.selection, kept.outside)?;
        if b.revision != kept.revision {
            let _ = self.handles.remove(at);
            return Err(Refused::Expired);
        }
        let after = usize::try_from(continuation.after).map_err(|_| Refused::Expired)?;
        if after > b.members.len() {
            return Err(Refused::Expired);
        }
        let context = self.page(&b, after, &kept)?;
        self.latest = Some(b.revision);
        Ok(context)
    }

    fn build(
        &mut self,
        server: &Server,
        selection: &[Occurrence],
        outside: u64,
    ) -> Result<Built, Refused> {
        if selection.len() > MAX_SELECTION {
            return Err(Refused::Selection);
        }
        let principal = self.principal.clone();
        let mask = server
            .mask(&principal)
            .ok_or(Refused::Query(query::Refused::NoGrant))?;
        let fields = mask.fields;
        let keys: BTreeSet<Occurrence> = selection.iter().cloned().collect();
        let mut items: Vec<&Item> = Vec::with_capacity(keys.len());
        for key in &keys {
            if let Some(item) = server.item(&principal, key).map_err(Refused::Query)? {
                items.push(item);
            }
        }
        let missing = u64::try_from(keys.len().saturating_sub(items.len())).unwrap_or(u64::MAX);
        let unavailable = missing.saturating_add(outside);
        let posed = fields.has(query::Fields::POSE) && !items.is_empty();
        let projected = if posed {
            server.common_frame(&principal, items.iter().map(|i| &i.key))
        } else {
            None
        };
        let anchor = projected.map(|(slot, _)| slot);
        let frame = if posed {
            let (origin, rotation, scale) = match projected {
                Some((_, pose)) => (pose.at, pose.rotation, pose.scale),
                None => ([0.0; 3], NO_ROTATION, 1.0),
            };
            let anchor = match anchor {
                Some(slot) => Some(self.alias(server, &Occurrence::top(slot))?),
                None => None,
            };
            Some(Frame {
                anchor,
                origin,
                rotation,
                scale,
            })
        } else {
            None
        };
        let mut members = Vec::with_capacity(items.len());
        let mut root: Option<Bounds> = None;
        let mut bounds: Option<Bounds> = None;
        for item in &items {
            let entry = self.entry(server, item, frame.as_ref())?;
            if let (Some(at), Some(local)) = (item.placed.map(|p| p.at), entry.member.placed) {
                grow(&mut root, at);
                grow(&mut bounds, local.at);
            }
            members.push(entry);
        }
        let mut nearby = Vec::new();
        let mut nearby_total = 0;
        if let Some(around) = root {
            let region = Bounds {
                min: around.min.map(|v| v - NEAR),
                max: around.max.map(|v| v + NEAR),
            };
            let (found, total) = server
                .near(&principal, &region, &around, &keys, MAX_NEARBY)
                .map_err(Refused::Query)?;
            nearby_total = total;
            for item in found {
                nearby.push(self.entry(server, item, frame.as_ref())?);
            }
        }
        let captured = |list: &[Entry]| Captured {
            epoch: mask.epoch,
            members: list.iter().map(|e| (e.key.clone(), e.revision)).collect(),
        };
        let selection = captured(members.as_slice()).revision();
        let nearby_revision = captured(nearby.as_slice()).revision();
        let mut buf = Vec::new();
        let w = &mut Writer { buf: &mut buf };
        w.u8(CONTEXT_FORMAT);
        w.buf.extend_from_slice(&selection);
        w.buf.extend_from_slice(&nearby_revision);
        w.u8(fields.bits());
        w.var(unavailable);
        match (&frame, anchor) {
            (None, _) => w.u8(0),
            (Some(f), slot) => {
                w.u8(1);
                match slot {
                    None => w.u8(0),
                    Some(slot) => {
                        w.u8(1);
                        w.pid(slot.pid());
                    }
                }
                put_frame_pose(w, f);
            }
        }
        let revision = digest(&buf);
        Ok(Built {
            epoch: mask.epoch,
            fields,
            frame,
            bounds,
            members,
            nearby,
            nearby_total,
            unavailable,
            selection,
            nearby_revision,
            revision,
        })
    }

    fn entry(
        &mut self,
        server: &Server,
        item: &Item,
        frame: Option<&Frame>,
    ) -> Result<Entry, Refused> {
        let alias = self.alias(server, &item.key)?;
        Ok(Entry {
            key: item.key.clone(),
            revision: item.revision(),
            member: Member {
                alias,
                placed: match (item.placed, frame) {
                    (Some(p), Some(f)) => Some(local(f, &p)),
                    _ => None,
                },
                definition: item.definition,
                name: item.name.clone(),
                source: item.source,
                record: item.record,
                overridden: item.overridden,
            },
        })
    }

    fn page(&mut self, b: &Built, start: usize, request: &Kept) -> Result<Context, Refused> {
        let mut context = Context {
            revision: b.revision,
            selection: b.selection,
            epoch: b.epoch,
            fields: b.fields,
            units: UNITS,
            frame: b.frame,
            bounds: b.bounds,
            identities: Vec::new(),
            first: u64::try_from(start).unwrap_or(u64::MAX),
            total: u64::try_from(b.members.len()).unwrap_or(u64::MAX),
            members: Vec::new(),
            nearby: Vec::new(),
            omitted: Omitted {
                fields: Fields::ALL.without(b.fields),
                unavailable: b.unavailable,
                members: 0,
                nearby: 0,
            },
            next: None,
        };
        if let Some(anchor) = b.frame.and_then(|f| f.anchor)
            && let Some(identity) = self.identity(anchor, &context.identities)
        {
            context.identities.push(identity);
        }
        let mut used = context.encode().len().saturating_add(RESERVE);
        let mut end = start;
        for e in b.members.iter().skip(start) {
            let identity = self.identity(e.member.alias, &context.identities);
            let cost =
                member_len(&e.member).saturating_add(identity.as_ref().map_or(0, identity_len));
            if used.saturating_add(cost) > request.cap {
                break;
            }
            used = used.saturating_add(cost);
            context.identities.extend(identity);
            context.members.push(e.member.clone());
            end = end.saturating_add(1);
        }
        if end < b.members.len() && end == start {
            return Err(Refused::Cap);
        }
        if end == b.members.len() {
            for e in &b.nearby {
                let identity = self.identity(e.member.alias, &context.identities);
                let cost =
                    member_len(&e.member).saturating_add(identity.as_ref().map_or(0, identity_len));
                if used.saturating_add(cost) > request.cap {
                    break;
                }
                used = used.saturating_add(cost);
                context.identities.extend(identity);
                context.nearby.push(e.member.clone());
            }
        }
        let given = u64::try_from(context.nearby.len()).unwrap_or(u64::MAX);
        context.omitted.nearby = b.nearby_total.saturating_sub(given);
        let left = b.members.len().saturating_sub(end);
        context.omitted.members = u64::try_from(left).unwrap_or(u64::MAX);
        if left > 0 {
            let handle = self.keep(request, b.revision);
            context.next = Some(Continuation {
                handle,
                revision: b.revision,
                after: u64::try_from(end).unwrap_or(u64::MAX),
            });
        }
        self.tell(&context.identities);
        self.latest = Some(b.revision);
        debug_assert!(context.encode().len() <= request.cap);
        Ok(context)
    }

    fn delta(&self, from: Hash, old: &Snapshot, b: &Built) -> Delta {
        let mut identities = Vec::new();
        if let Some(anchor) = b.frame.and_then(|f| f.anchor)
            && let Some(identity) = self.identity(anchor, &identities)
        {
            identities.push(identity);
        }
        let mut changed = Vec::new();
        let mut now = BTreeSet::new();
        for e in &b.members {
            now.insert(e.member.alias);
            if old.members.get(&e.member.alias) != Some(&e.revision) {
                if let Some(identity) = self.identity(e.member.alias, &identities) {
                    identities.push(identity);
                }
                changed.push(e.member.clone());
            }
        }
        let removed: Vec<Alias> = old
            .members
            .keys()
            .filter(|a| !now.contains(*a))
            .copied()
            .collect();
        let nearby = (old.nearby != b.nearby_revision).then(|| {
            b.nearby
                .iter()
                .map(|e| {
                    if let Some(identity) = self.identity(e.member.alias, &identities) {
                        identities.push(identity);
                    }
                    e.member.clone()
                })
                .collect::<Vec<Member>>()
        });
        let given = u64::try_from(b.nearby.len()).unwrap_or(u64::MAX);
        Delta {
            from,
            revision: b.revision,
            selection: b.selection,
            epoch: b.epoch,
            fields: b.fields,
            frame: b.frame,
            bounds: b.bounds,
            identities,
            total: u64::try_from(b.members.len()).unwrap_or(u64::MAX),
            changed,
            removed,
            nearby,
            omitted: Omitted {
                fields: Fields::ALL.without(b.fields),
                unavailable: b.unavailable,
                members: 0,
                nearby: b.nearby_total.saturating_sub(given),
            },
        }
    }

    fn remember(&mut self, b: &Built) {
        self.snapshots.retain(|(r, _)| *r != b.revision);
        self.snapshots.push_back((
            b.revision,
            Snapshot {
                epoch: b.epoch,
                fields: b.fields,
                members: b
                    .members
                    .iter()
                    .map(|e| (e.member.alias, e.revision))
                    .collect(),
                nearby: b.nearby_revision,
            },
        ));
        while self.snapshots.len() > KEEP_SNAPSHOTS {
            self.snapshots.pop_front();
        }
        self.latest = Some(b.revision);
    }

    fn keep(&mut self, request: &Kept, revision: Hash) -> u32 {
        self.next_handle = self.next_handle.wrapping_add(1);
        let handle = self.next_handle;
        self.handles.push_back(Kept {
            handle,
            revision,
            ..request.clone()
        });
        while self.handles.len() > KEEP_HANDLES {
            self.handles.pop_front();
        }
        handle
    }
}

fn grow(b: &mut Option<Bounds>, p: [f64; 3]) {
    match b {
        None => *b = Some(Bounds::around(p)),
        Some(b) => b.grow(p),
    }
}

fn local(frame: &Frame, p: &Placed) -> Placed {
    let [x, y, z, w] = frame.rotation;
    let inverse = [-x, -y, -z, w];
    let offset = [0, 1, 2].map(|i| p.at[i] - frame.origin[i]);
    let turned = rotate(inverse, offset);
    Placed {
        at: turned.map(|v| v / frame.scale),
        rotation: normalized(multiply(inverse, p.rotation)),
        scale: p.scale / frame.scale,
    }
}

fn put_frame_pose(w: &mut Writer<'_>, f: &Frame) {
    for v in f.origin.iter().chain(f.rotation.iter()) {
        w.f64(*v);
    }
    w.f64(f.scale);
}

fn put_frame(w: &mut Writer<'_>, frame: &Option<Frame>) {
    match frame {
        None => w.u8(0),
        Some(f) => {
            w.u8(1);
            match f.anchor {
                None => w.u8(0),
                Some(a) => {
                    w.u8(1);
                    w.var(u64::from(a));
                }
            }
            put_frame_pose(w, f);
        }
    }
}

fn put_bounds(w: &mut Writer<'_>, bounds: &Option<Bounds>) {
    match bounds {
        None => w.u8(0),
        Some(b) => {
            w.u8(1);
            for v in b.min.iter().chain(b.max.iter()) {
                w.f64(*v);
            }
        }
    }
}

fn put_identity(w: &mut Writer<'_>, (alias, o): &(Alias, Occurrence)) {
    w.var(u64::from(*alias));
    w.pid(o.placement.pid());
    w.var(o.path.len() as u64);
    for slot in &o.path {
        w.pid(slot.pid());
    }
}

fn put_member(w: &mut Writer<'_>, m: &Member) {
    w.var(u64::from(m.alias));
    match &m.placed {
        None => w.u8(0),
        Some(p) => {
            w.u8(1);
            for v in p.at.iter().chain(p.rotation.iter()) {
                w.f64(*v);
            }
            w.f64(p.scale);
        }
    }
    match m.definition {
        None => w.u8(0),
        Some((key, part)) => {
            w.u8(1);
            w.pid(key.pid());
            w.pid(part.pid());
        }
    }
    match &m.name {
        None => w.u8(0),
        Some(name) => {
            w.u8(1);
            w.text(name);
        }
    }
    match m.source {
        None => w.u8(0),
        Some(Source::Local) => w.u8(1),
        Some(Source::Published(doc)) => {
            w.u8(2);
            w.pid(doc.pid());
        }
    }
    match m.record {
        None => w.u8(0),
        Some(None) => w.u8(1),
        Some(Some(record)) => {
            w.u8(2);
            w.pid(record.pid());
        }
    }
    match m.overridden {
        None => w.u8(0),
        Some(false) => w.u8(1),
        Some(true) => w.u8(2),
    }
}

fn put_members(w: &mut Writer<'_>, members: &[Member]) {
    w.var(members.len() as u64);
    for m in members {
        put_member(w, m);
    }
}

fn put_identities(w: &mut Writer<'_>, identities: &[(Alias, Occurrence)]) {
    w.var(identities.len() as u64);
    for identity in identities {
        put_identity(w, identity);
    }
}

fn put_omitted(w: &mut Writer<'_>, o: &Omitted) {
    w.u8(o.fields.bits());
    w.var(o.unavailable);
    w.var(o.members);
    w.var(o.nearby);
}

fn member_len(m: &Member) -> usize {
    let mut buf = Vec::new();
    put_member(&mut Writer { buf: &mut buf }, m);
    buf.len()
}

fn identity_len(identity: &(Alias, Occurrence)) -> usize {
    let mut buf = Vec::new();
    put_identity(&mut Writer { buf: &mut buf }, identity);
    buf.len()
}

impl Context {
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        let w = &mut Writer { buf: &mut buf };
        w.u8(CONTEXT_FORMAT);
        w.buf.extend_from_slice(&self.revision);
        w.var(self.epoch);
        w.u8(self.fields.bits());
        w.text(self.units);
        put_frame(w, &self.frame);
        put_bounds(w, &self.bounds);
        put_identities(w, &self.identities);
        w.var(self.first);
        w.var(self.total);
        put_members(w, &self.members);
        put_members(w, &self.nearby);
        put_omitted(w, &self.omitted);
        match &self.next {
            None => w.u8(0),
            Some(c) => {
                w.u8(1);
                w.var(u64::from(c.handle));
                w.var(c.after);
            }
        }
        buf
    }
}

impl Delta {
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        let w = &mut Writer { buf: &mut buf };
        w.u8(DELTA_FORMAT);
        w.buf.extend_from_slice(&self.from);
        w.buf.extend_from_slice(&self.revision);
        w.var(self.epoch);
        w.u8(self.fields.bits());
        put_frame(w, &self.frame);
        put_bounds(w, &self.bounds);
        put_identities(w, &self.identities);
        w.var(self.total);
        put_members(w, &self.changed);
        w.var(self.removed.len() as u64);
        for alias in &self.removed {
            w.var(u64::from(*alias));
        }
        match &self.nearby {
            None => w.u8(0),
            Some(list) => {
                w.u8(1);
                put_members(w, list);
            }
        }
        put_omitted(w, &self.omitted);
        buf
    }
}

pub fn display_corner(f: &Fixture) -> Vec<Occurrence> {
    let of = |definition: RevisionId| -> Vec<SlotId> {
        f.doc
            .placements
            .iter()
            .filter(|(_, p)| p.definition == definition)
            .map(|(slot, _)| *slot)
            .collect()
    };
    let mut out = Vec::new();
    for slot in of(f.case) {
        out.extend(f.doc.occurrences(slot).unwrap_or_default());
    }
    out.extend(of(f.annotation).into_iter().take(4).map(Occurrence::top));
    out.extend(of(f.public_part).into_iter().take(4).map(Occurrence::top));
    out
}
