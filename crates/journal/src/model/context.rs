//! Fiote's context of a selection (stage 017; design item D04.8, task 04.T06): what an authorized
//! Actor is given of a selection to work on, bounded, revisioned and continued by handles.
//!
//! A [`Context`] states the selection's **units** (metres), its **local frame** (the nearest
//! frame every member's pose is written in: a placement, or the document's root), the
//! **bounds** of its members in that frame, each member's **identity** and granted fields, and
//! the **permitted nearby items**: occurrences around the selection that the principal may see,
//! nearest first. It is read through the serving side of stage 016 ([`Server`]), so a principal
//! is given only what its grant lets it see: the same selection asked under two grants gives two
//! contexts, and each one states what it leaves out ([`Omitted`]): the fields its grant
//! withholds, the selected members it does not deliver (deleted, not granted, or outside a
//! delegation's scope: these are not told apart), the members left for later pages and the
//! nearby items it does not give.
//!
//! **D04.8.** A context has a byte cap: its encoding ([`Context::encode`]) never passes the cap
//! the request names ([`Request::cap`], at most [`CAP`]); members that do not fit wait for a
//! later page, reached by a [`Continuation`]. Identities have **short session aliases**
//! ([`Alias`]): a [`Session`] gives each occurrence a small number the first time it serves it
//! and tells the full identity only once; later pages and deltas name it by alias alone. The
//! order is **deterministic**: members in occurrence order, nearby items by distance from the
//! selection's bounds, then occurrence order. Contexts are **keyed on the captured revision**:
//! a context's revision is the digest of what it captured (each member's delivered revision, as
//! a stage 016 [`Captured`] selection, the nearby items, the frame and what is withheld), and a
//! request naming a revision the session served before is answered with a [`Delta`] (the
//! members that changed or left, and the nearby items when they changed) instead of the whole
//! context, when the delta fits the cap.
//!
//! **Continuations expire with the target.** A continuation names the revision it continues;
//! once anything it captured changes (a member moved, deleted or no longer granted, a new grant
//! epoch), resuming it is refused ([`Refused::Expired`]) and the context must be asked again.
//!
//! A delegated Actor reads its context through `delegation::Desk::ask_in_context` (stage 012):
//! under its delegator's grant, the members outside the delegation's scope left out as
//! unavailable, carried by the captured request itself.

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

/// The unit every length of a context is given in.
pub const UNITS: &str = "m";
/// The largest byte cap a request may name, and the cap when it names the largest.
pub const CAP: usize = 32 * 1024;
/// The smallest byte cap a request may name: room for the header and one member of any size.
pub const MIN_CAP: usize = 1024;
/// The most occurrences one selection names.
pub const MAX_SELECTION: usize = 65_536;
/// The most nearby items a context gives.
pub const MAX_NEARBY: usize = 16;
/// How far around the selection's bounds nearby items are looked for, in metres.
pub const NEAR: f64 = 1.0;
/// The most aliases one session gives.
pub const MAX_ALIASES: usize = 1 << 20;
/// The revisions a session remembers to answer with a delta.
const KEEP_SNAPSHOTS: usize = 4;
/// The continuations a session keeps open.
const KEEP_HANDLES: usize = 16;
/// Bytes kept free when a page is filled, for what grows as it fills: four list counts (at
/// most 4 more bytes each), three counts of what is omitted (at most 9 more bytes each) and the
/// continuation (a tag, a handle and a position: at most 15 more bytes).
const RESERVE: usize = 64;
/// The first byte of an encoded context, and of an encoded delta.
const CONTEXT_FORMAT: u8 = 1;
const DELTA_FORMAT: u8 = 2;

/// A short session alias for an occurrence's identity: 1, 2, 3… in the order the session first
/// served them.
pub type Alias = u32;

/// The frame a context's poses are written in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The placement whose frame it is, by alias; `None`: the document's root frame.
    pub anchor: Option<Alias>,
    /// Where its origin stands in the root frame, in metres, turned and scaled.
    pub origin: [f64; 3],
    pub rotation: Rotation,
    pub scale: f64,
}

/// A member or a nearby item: its alias and each field the grant gives (`None`: not given).
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub alias: Alias,
    /// Where it stands in the context's local frame, turned and scaled relative to it.
    pub placed: Option<Placed>,
    /// Its definition's key and the object it is a revision of.
    pub definition: Option<(RevisionId, ObjectId)>,
    pub name: Option<Text>,
    pub source: Option<Source>,
    /// The Record bound to it: only a placement holds one.
    pub record: Option<Option<RecordId>>,
    pub overridden: Option<bool>,
}

/// What a context, or a page of one, leaves out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Omitted {
    /// The fields the grant withholds.
    pub fields: Fields,
    /// Selected occurrences not delivered: deleted, not granted, or outside a delegation's scope
    /// (not told apart).
    pub unavailable: u64,
    /// Delivered members left for later pages.
    pub members: u64,
    /// Permitted nearby items this page does not give.
    pub nearby: u64,
}

/// Where the next page of a context starts: the session's handle, the revision it continues and
/// the members given before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Continuation {
    pub handle: u32,
    pub revision: Hash,
    pub after: u64,
}

/// One page of a selection's context.
#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    /// What it captured, digested: a delta is keyed on it.
    pub revision: Hash,
    /// The captured selection's own revision (stage 016's [`Captured::revision`]).
    pub selection: Hash,
    /// The epoch of the grant it was read under.
    pub epoch: u64,
    /// The fields its members carry.
    pub fields: Fields,
    pub units: &'static str,
    /// Given with poses only.
    pub frame: Option<Frame>,
    /// The box of every delivered member, in the local frame.
    pub bounds: Option<Bounds>,
    /// The identities first told on this page.
    pub identities: Vec<(Alias, Occurrence)>,
    /// The position of this page's first member, from 0, and the members delivered in all.
    pub first: u64,
    pub total: u64,
    pub members: Vec<Member>,
    pub nearby: Vec<Member>,
    pub omitted: Omitted,
    pub next: Option<Continuation>,
}

/// What changed since a revision the session served.
#[derive(Clone, Debug, PartialEq)]
pub struct Delta {
    /// The revision it starts from, and the one it brings.
    pub from: Hash,
    pub revision: Hash,
    pub selection: Hash,
    pub epoch: u64,
    pub fields: Fields,
    pub frame: Option<Frame>,
    pub bounds: Option<Bounds>,
    pub identities: Vec<(Alias, Occurrence)>,
    pub total: u64,
    /// Members new or changed since, in occurrence order.
    pub changed: Vec<Member>,
    /// Members delivered then and not now.
    pub removed: Vec<Alias>,
    /// The nearby items, when they changed.
    pub nearby: Option<Vec<Member>>,
    pub omitted: Omitted,
}

/// What a request is answered with.
#[derive(Clone, Debug, PartialEq)]
pub enum Served {
    Whole(Context),
    Delta(Delta),
}

impl Served {
    /// The revision it brings.
    pub fn revision(&self) -> Hash {
        match self {
            Served::Whole(c) => c.revision,
            Served::Delta(d) => d.revision,
        }
    }

    /// What it leaves out.
    pub fn omitted(&self) -> Omitted {
        match self {
            Served::Whole(c) => c.omitted,
            Served::Delta(d) => d.omitted,
        }
    }

    /// The members delivered in all.
    pub fn total(&self) -> u64 {
        match self {
            Served::Whole(c) => c.total,
            Served::Delta(d) => d.total,
        }
    }

    /// Its bytes as delivered.
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Served::Whole(c) => c.encode(),
            Served::Delta(d) => d.encode(),
        }
    }
}

/// A request for the context of a selection.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    /// The selected occurrences, by stable identity, in any order.
    pub selection: &'a [Occurrence],
    /// Selected occurrences left out before the request (outside a delegation's scope): counted
    /// as unavailable.
    pub outside: u64,
    /// The most bytes the answer may take: [`MIN_CAP`] to [`CAP`].
    pub cap: usize,
    /// A revision the session served before: a delta from it is asked for.
    pub since: Option<Hash>,
}

/// Why a context was not given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The serving side refused: no grant is held.
    Query(query::Refused),
    /// A selection of more than [`MAX_SELECTION`] occurrences.
    Selection,
    /// A cap outside [`MIN_CAP`] to [`CAP`].
    Cap,
    /// The continuation no longer applies: what it captured changed, or it is unknown.
    Expired,
    /// The session has given all its aliases.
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

/// A member, with its alias and the revision of what was delivered of it.
#[derive(Clone, Debug)]
struct Entry {
    key: Occurrence,
    revision: Hash,
    member: Member,
}

/// Everything a request captured, before it is cut into pages.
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

/// What a session remembers of a revision it served, to answer a delta from it.
#[derive(Clone, Debug)]
struct Snapshot {
    epoch: u64,
    fields: Fields,
    members: BTreeMap<Alias, Hash>,
    nearby: Hash,
}

/// An open continuation: the request it continues and the revision it captured.
#[derive(Clone, Debug)]
struct Kept {
    handle: u32,
    selection: Vec<Occurrence>,
    outside: u64,
    cap: usize,
    revision: Hash,
}

/// One principal's run of contexts: its aliases, the identities it has told, the revisions it
/// remembers for deltas and its open continuations. A session serves one principal, so no
/// alias or identity crosses from one grant to another.
#[derive(Clone, Debug)]
pub struct Session {
    principal: Principal,
    scope: Option<(query::ProjectionIdentity, u64)>,
    retired_aliases: Alias,
    revision: Option<u64>,
    aliases: BTreeMap<Occurrence, Alias>,
    /// Indexed after the retired aliases, with a flag for identities already told.
    by_alias: Vec<(Occurrence, bool, u64)>,
    snapshots: VecDeque<(Hash, Snapshot)>,
    handles: VecDeque<Kept>,
    next_handle: u32,
    latest: Option<Hash>,
}

impl Session {
    /// A new session of `principal`.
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

    /// The principal it serves.
    pub fn principal(&self) -> &str {
        &self.principal
    }

    /// The occurrence an alias names.
    pub fn occurrence(&self, alias: Alias) -> Option<&Occurrence> {
        let key = &self.by_alias.get(self.slot(alias)?)?.0;
        (self.alias_of(key) == Some(alias)).then_some(key)
    }

    /// The alias of `occurrence`, if the session gave it one.
    pub fn alias_of(&self, occurrence: &Occurrence) -> Option<Alias> {
        self.aliases.get(occurrence).copied()
    }

    /// The revision it served last.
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
            // Same visible bytes can now refer to a replacement occurrence.
            // Send the identity table again instead of an empty delta.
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

    /// The identity of `alias` for `identities`, unless it was told or is there already.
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

    /// Never resolve an old short identity against a replacement projection.
    /// Keep handle numbers and aliases monotonic across grant changes.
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

    /// Resolve only in the current authority and after a fresh availability check.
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

    /// The context of `request.selection` for this session's principal: a delta from
    /// `request.since` when the session remembers it, the grant is unchanged and the delta fits
    /// the cap; else the first page of the whole context.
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

    /// The page after `continuation`, while nothing it captured changed.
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

    /// Reads every selected occurrence the principal may see, the frame, the bounds and the
    /// nearby items, and digests what was captured.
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

    /// `item` as a member, posed in `frame`.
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

    /// The page of `b` from member `start`: members while they fit the cap, then, once every
    /// member is given, nearby items while they fit; a continuation when members are left.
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
            // MIN_CAP leaves room for one member of any size: this cannot happen.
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

    /// What changed from the snapshot `old` of revision `from` to `b`.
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

    /// Remembers `b` for a later delta from it.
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

    /// Opens a continuation of `request` at `revision`; its handle.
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

/// Grows `b` to hold `p`.
fn grow(b: &mut Option<Bounds>, p: [f64; 3]) {
    match b {
        None => *b = Some(Bounds::around(p)),
        Some(b) => b.grow(p),
    }
}

/// `p`, given in the root frame, in `frame`.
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
    /// Its bytes as delivered: never more than the cap it was asked under.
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
    /// Its bytes as delivered.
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

/// The selection the laboratory and the tests ask about in fixture B34/B36's room: the four
/// display cases with the interior module inside each, the first four of the host's
/// annotations and the first four public shelves: 16 occurrences from three sources.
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
