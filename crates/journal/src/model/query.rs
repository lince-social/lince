//! Authorized queries over a model document (stage 016; design items D04.1, D04.2 and D04.7,
//! architecture SH.R3): the serving side answers bounded spatial and semantic queries for a
//! principal from what its source grant lets it see, and from nothing else.
//!
//! **Grants.** A [`Grant`] names the sources a principal may see (a definition's
//! [`Source`]: this document, or the document that publishes it) and the [`Fields`] of an
//! occurrence it may read. An occurrence is seen only when the source of its definition, of
//! every definition above it in its placement's composition, and of every frame parent of its
//! placement is granted: a public assembly delivers no restricted part inside it, and nothing
//! posed in a restricted frame tells where that frame is. A grant compiles to one field mask per
//! principal, schema and epoch ([`Mask`], SH.R3, D04.7); every change of a principal's grant
//! takes a new epoch, counted per principal so that no principal learns of another's grants.
//!
//! **Authorization model (D04.2): a projection index per grant epoch.** Granting builds the
//! principal's projection: its authorized occurrences with only the granted fields, a spatial
//! index over them ([`Grid`], D04.1) and a semantic index by definition and name. Queries run
//! on the projection alone, so what a reply holds, counts or bounds, and the work done to make
//! it, depend only on what the principal may see: adding objects it may not see changes neither
//! its reply's bytes nor the cells and candidates its queries visit. Building a projection walks
//! the document once (at the grant, not at a query); an accepted edit then updates every
//! projection for the placements it touched alone ([`Server::note`]). The alternative of
//! post-filtering one shared index with padded pages is not built.
//!
//! **Paging.** A page continues after the last occurrence of the page before, in occurrence
//! order ([`Cursor`]). A cursor made under an earlier epoch is still honoured for its position,
//! but the page, its total and its bounds are the current grant's alone and the reply says so
//! ([`Reply::regranted`]): a grant narrowed during paging discloses nothing it no longer gives.
//! A reply made under an earlier epoch cannot attach ([`Server::attach`]).
//!
//! **Captured selections.** A [`Captured`] selection keeps each member with the revision (the
//! digest) of what was delivered of it. Checking it under the current grant tells a member that
//! is current, changed, or unavailable; a deleted member and a revoked one are both
//! unavailable, so the check discloses no more than a query would. Only a selection whose
//! members are all current, captured under the current epoch, is confirmed.
//!
//! **Sparse subscriptions (D04.7).** A principal subscribes to a region, kept as cell-id ranges
//! ([`Interest`]); an accepted edit tells only the principals whose projection changed inside
//! their interest.

pub mod fixture;
mod region;
pub use region::{ProjectionIdentity, RegionCursor, RegionPage};
mod grid;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use lince_scene::doc::{Definition, DocOp, Document, MAX_DEPTH, Occurrence, Rotation};
use lince_scene::ids::{DocumentId, ObjectId, RecordId, RevisionId, SlotId};
use lince_scene::model::Text;

use super::codec::Hash;
use super::tree::digest;
use crate::codec::Writer;

pub use grid::{
    Bounds, Cell, CellRange, DEFAULT_EDGE, Grid, Interest, LINEAR_BELOW, MAX_RANGES, cell_of,
};

/// The layout of a delivered occurrence ([`Item`]): the schema a field mask is compiled for.
pub const SCHEMA: u16 = 1;
/// The most occurrences one page holds.
pub const MAX_PAGE: usize = 256;
/// The first byte of an encoded reply.
const REPLY_FORMAT: u8 = 1;
/// The first byte of an encoded captured selection.
const CAPTURE_FORMAT: u8 = 1;

/// Who asks: a principal's name on the serving side.
pub type Principal = Text;

/// Where a definition comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// The document's own definitions.
    Local,
    /// Definitions another document publishes.
    Published(DocumentId),
}

impl Source {
    /// The source of `definition`.
    pub fn of(definition: &Definition) -> Source {
        definition.source.map_or(Source::Local, Source::Published)
    }
}

/// The fields of an occurrence a grant gives, as bits. The occurrence's identity (its placement
/// and slot path) is always delivered with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Fields(u8);

impl Fields {
    pub const NONE: Fields = Fields(0);
    /// Where it stands in the document's root frame, turned and scaled.
    pub const POSE: Fields = Fields(1);
    /// Its definition's key and the object it is a revision of.
    pub const DEFINITION: Fields = Fields(1 << 1);
    /// Its definition's name.
    pub const NAME: Fields = Fields(1 << 2);
    /// Its definition's source.
    pub const SOURCE: Fields = Fields(1 << 3);
    /// The Record bound to its placement.
    pub const RECORD: Fields = Fields(1 << 4);
    /// Whether its pose is a local override.
    pub const OVERRIDDEN: Fields = Fields(1 << 5);
    pub const ALL: Fields = Fields(0b11_1111);

    /// The fields, by name, in bit order.
    const NAMES: [(Fields, &'static str); 6] = [
        (Fields::POSE, "pose"),
        (Fields::DEFINITION, "definition"),
        (Fields::NAME, "name"),
        (Fields::SOURCE, "source"),
        (Fields::RECORD, "record"),
        (Fields::OVERRIDDEN, "overridden"),
    ];

    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Whether every field of `other` is given.
    pub const fn has(self, other: Fields) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn with(self, other: Fields) -> Fields {
        Fields(self.0 | other.0)
    }

    pub const fn without(self, other: Fields) -> Fields {
        Fields(self.0 & !other.0)
    }

    /// The names of the fields given, in bit order.
    pub fn names(self) -> Vec<&'static str> {
        Fields::NAMES
            .iter()
            .filter(|(f, _)| self.has(*f))
            .map(|(_, name)| *name)
            .collect()
    }
}

/// What a principal may see: sources and fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grant {
    pub sources: BTreeSet<Source>,
    pub fields: Fields,
}

impl Grant {
    pub fn new(sources: impl IntoIterator<Item = Source>, fields: Fields) -> Grant {
        Grant {
            sources: sources.into_iter().collect(),
            fields,
        }
    }

    fn allows(&self, definition: &Definition) -> bool {
        self.sources.contains(&Source::of(definition))
    }
}

/// A grant compiled for one principal: one field mask per schema and epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mask {
    pub schema: u16,
    pub epoch: u64,
    pub fields: Fields,
}

/// Where an occurrence stands in the document's root frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Metres from the root frame's origin.
    pub at: [f64; 3],
    pub rotation: Rotation,
    pub scale: f64,
}

/// An occurrence as delivered: its identity, and each field the grant gives (`None`: not given).
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: Occurrence,
    pub placed: Option<Placed>,
    /// Its definition's key and the object it is a revision of.
    pub definition: Option<(RevisionId, ObjectId)>,
    pub name: Option<Text>,
    pub source: Option<Source>,
    /// The Record bound to it: only a placement holds one.
    pub record: Option<Option<RecordId>>,
    pub overridden: Option<bool>,
}

impl Item {
    /// Its bytes as a reply carries them.
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        put_item(&mut Writer { buf: &mut buf }, self);
        buf
    }

    /// The revision of what was delivered: the digest of its bytes.
    pub fn revision(&self) -> Hash {
        digest(&self.encode())
    }
}

/// A bounded query: a region, a definition's name or key, a page size and where the page
/// starts. With no region and no semantic filter it pages through all the principal may see.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// Occurrences whose points lie in this box (needs [`Fields::POSE`]).
    pub region: Option<Bounds>,
    /// Occurrences whose definition's name contains this, ignoring case (needs
    /// [`Fields::NAME`]).
    pub name: Option<Text>,
    /// Occurrences of this definition: the matching copies (needs [`Fields::DEFINITION`]).
    pub definition: Option<RevisionId>,
    /// The page size: 1 to [`MAX_PAGE`].
    pub limit: usize,
    /// The page continues after this.
    pub after: Option<Cursor>,
}

/// Where the next page starts: after `after`, as numbered under `epoch`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub epoch: u64,
    pub after: Occurrence,
}

/// One page of a reply.
#[derive(Clone, Debug)]
pub struct Reply {
    pub schema: u16,
    /// The epoch of the grant it was made under.
    pub epoch: u64,
    /// The fields its items carry.
    pub fields: Fields,
    /// It continues a cursor made under an earlier epoch: its items, total and bounds are the
    /// current grant's alone.
    pub regranted: bool,
    /// The occurrences that match, on every page.
    pub total: u64,
    /// The box of every match, when the grant gives poses and something matched.
    pub bounds: Option<Bounds>,
    pub items: Vec<Item>,
    pub next: Option<Cursor>,
    /// Process-local authority, deliberately absent from reply bytes.
    attachment: Attachment,
}

#[derive(Clone, Debug)]
struct Attachment {
    identity: ProjectionIdentity,
    principal: Principal,
    revision: u64,
    digest: Hash,
}

// Equality of delivered pages stays independent of the serving process.
impl PartialEq for Reply {
    fn eq(&self, other: &Self) -> bool {
        self.schema == other.schema
            && self.epoch == other.epoch
            && self.fields == other.fields
            && self.regranted == other.regranted
            && self.total == other.total
            && self.bounds == other.bounds
            && self.items == other.items
            && self.next == other.next
    }
}

impl Reply {
    /// Its bytes as delivered.
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        let w = &mut Writer { buf: &mut buf };
        w.u8(REPLY_FORMAT);
        w.var(u64::from(self.schema));
        w.var(self.epoch);
        w.u8(self.fields.bits());
        w.bool(self.regranted);
        w.var(self.total);
        match &self.bounds {
            None => w.u8(0),
            Some(b) => {
                w.u8(1);
                for v in b.min.iter().chain(b.max.iter()) {
                    w.f64(*v);
                }
            }
        }
        w.var(self.items.len() as u64);
        for item in &self.items {
            put_item(w, item);
        }
        match &self.next {
            None => w.u8(0),
            Some(c) => {
                w.u8(1);
                w.var(c.epoch);
                put_occurrence(w, &c.after);
            }
        }
        buf
    }

    /// The digest of its bytes.
    pub fn digest(&self) -> Hash {
        digest(&self.encode())
    }
}

/// What making a reply visited: the cells probed and the candidates tested, and whether the
/// region was scanned linearly. It depends only on the principal's projection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub cells: u64,
    pub candidates: u64,
    pub linear: bool,
}

/// A reply and the work it took.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub reply: Reply,
    pub work: Work,
}

/// A captured multi-selection: each member with the revision of what was delivered of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Captured {
    /// The epoch of the grant it was captured under.
    pub epoch: u64,
    pub members: Vec<(Occurrence, Hash)>,
}

impl Captured {
    /// Every item of `reply`.
    pub fn of(reply: &Reply) -> Captured {
        Captured {
            epoch: reply.epoch,
            members: reply
                .items
                .iter()
                .map(|i| (i.key.clone(), i.revision()))
                .collect(),
        }
    }

    /// The items of `reply` among `keys`.
    pub fn select(reply: &Reply, keys: &[Occurrence]) -> Captured {
        Captured {
            epoch: reply.epoch,
            members: reply
                .items
                .iter()
                .filter(|i| keys.contains(&i.key))
                .map(|i| (i.key.clone(), i.revision()))
                .collect(),
        }
    }

    /// The selection's own revision: the digest of its epoch and members, which an edit or a
    /// context names.
    pub fn revision(&self) -> Hash {
        let mut buf = Vec::new();
        let w = &mut Writer { buf: &mut buf };
        w.u8(CAPTURE_FORMAT);
        w.var(self.epoch);
        w.var(self.members.len() as u64);
        for (key, revision) in &self.members {
            put_occurrence(w, key);
            w.buf.extend_from_slice(revision);
        }
        digest(&buf)
    }
}

/// How a captured member stands under the current grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Delivered now as it was captured.
    Current,
    /// Delivered now, but not as it was captured.
    Changed,
    /// Not delivered now: deleted, or no longer granted (the two are not told apart).
    Unavailable,
}

/// How many members of a captured selection stand each way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub current: usize,
    pub changed: usize,
    pub unavailable: usize,
}

impl Tally {
    pub fn of(standings: &[Standing]) -> Tally {
        let mut t = Tally::default();
        for s in standings {
            match s {
                Standing::Current => t.current += 1,
                Standing::Changed => t.changed += 1,
                Standing::Unavailable => t.unavailable += 1,
            }
        }
        t
    }
}

/// Why a query, an attachment or a confirmation was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The principal holds no grant.
    NoGrant,
    /// The query filters on a field the grant does not give.
    Field(Fields),
    /// A region that is not finite with its least corner first, or a page size outside 1 to
    /// [`MAX_PAGE`].
    Unbounded,
    /// Made under an earlier epoch of the principal's grant.
    Stale { made: u64, now: u64 },
    /// A captured selection whose members are not all current.
    Selection(Tally),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::NoGrant => write!(f, "no grant is held"),
            Refused::Field(fields) => write!(
                f,
                "the grant does not give the field {}",
                fields.names().join(", ")
            ),
            Refused::Unbounded => write!(
                f,
                "a query needs a finite region and a page of 1 to {MAX_PAGE}"
            ),
            Refused::Stale { made, now } => {
                if made == now {
                    write!(f, "the reply or cursor is not current for this projection")
                } else {
                    write!(f, "made under grant epoch {made}, which is now epoch {now}")
                }
            }
            Refused::Selection(t) => write!(
                f,
                "the captured selection has {} changed and {} unavailable members",
                t.changed, t.unavailable
            ),
        }
    }
}

impl std::error::Error for Refused {}

/// An authorized occurrence in a projection: what is delivered of it, and its true definition
/// and point for the indexes.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    item: Item,
    definition: RevisionId,
    point: [f64; 3],
}

/// A principal's projection at one epoch.
#[derive(Clone, Debug)]
struct Projection {
    document: DocumentId,
    root: lince_scene::ids::OccurrenceId,
    grant: Grant,
    epoch: u64,
    visible_revision: u64,
    /// Existing placements start at zero. A newly projected placement
    /// receives the revision at which it arrived, even for a reused slot.
    arrivals: BTreeMap<SlotId, u64>,
    entries: BTreeMap<Occurrence, Entry>,
    /// Over the entries' points; empty unless the grant gives poses.
    grid: Grid,
    by_definition: BTreeMap<RevisionId, BTreeSet<Occurrence>>,
    /// The names of the definitions entries show; empty unless the grant gives names.
    names: BTreeMap<RevisionId, Text>,
    /// The region subscribed to.
    interest: Option<Interest>,
}

impl Projection {
    fn build(doc: &Document, grant: Grant, epoch: u64, edge: f64) -> Projection {
        let mut p = Projection {
            document: doc.id,
            root: doc.root,
            grant,
            epoch,
            visible_revision: 0,
            arrivals: BTreeMap::new(),
            entries: BTreeMap::new(),
            grid: Grid::new(edge),
            by_definition: BTreeMap::new(),
            names: BTreeMap::new(),
            interest: None,
        };
        for slot in doc.placements.keys() {
            for e in entries(doc, &p.grant, *slot) {
                p.insert(e);
            }
        }
        p
    }

    fn insert(&mut self, e: Entry) {
        let key = e.item.key.clone();
        self.remove(&key);
        if self.grant.fields.has(Fields::POSE) {
            self.grid.insert(key.clone(), e.point);
        }
        self.by_definition
            .entry(e.definition)
            .or_default()
            .insert(key.clone());
        if let Some(name) = &e.item.name {
            self.names.insert(e.definition, name.clone());
        }
        self.entries.insert(key, e);
    }

    fn remove(&mut self, key: &Occurrence) -> Option<Entry> {
        let e = self.entries.remove(key)?;
        self.grid.remove(key);
        let emptied = match self.by_definition.get_mut(&e.definition) {
            Some(set) => {
                set.remove(key);
                set.is_empty()
            }
            None => false,
        };
        if emptied {
            self.by_definition.remove(&e.definition);
            self.names.remove(&e.definition);
        }
        Some(e)
    }

    /// Takes out every entry of placement `slot`.
    fn remove_placement(&mut self, slot: SlotId) -> Vec<Entry> {
        let keys: Vec<Occurrence> = self
            .entries
            .range(Occurrence::top(slot)..)
            .take_while(|(k, _)| k.placement == slot)
            .map(|(k, _)| k.clone())
            .collect();
        keys.iter().filter_map(|k| self.remove(k)).collect()
    }

    /// Whether the interest subscribed to holds `point`.
    fn hears(&self, point: [f64; 3]) -> bool {
        self.interest
            .as_ref()
            .is_some_and(|i| i.contains(cell_of(point, self.grid.edge())))
    }
}

// Document::frame resolves a mounted placement through its support while
// attached. A detached placement instead stands at its last world pose.
fn frame_parent(p: &lince_scene::doc::Placement) -> Option<SlotId> {
    match &p.mount {
        Some(m) => m.attached.then_some(m.support),
        None => p.parent,
    }
}

/// Whether every frame parent of placement `slot` is granted.
fn frames_granted(doc: &Document, grant: &Grant, slot: SlotId) -> bool {
    let mut at = doc.placements.get(&slot).and_then(frame_parent);
    for _ in 0..=MAX_DEPTH {
        let Some(parent) = at else {
            return true;
        };
        let Some(p) = doc.placements.get(&parent) else {
            return false;
        };
        match doc.definitions.get(&p.definition) {
            Some(d) if grant.allows(d) => at = frame_parent(p),
            _ => return false,
        }
    }
    false
}

/// The authorized occurrences of placement `slot`, with the granted fields only.
fn entries(doc: &Document, grant: &Grant, slot: SlotId) -> Vec<Entry> {
    let mut out = Vec::new();
    let Some(top) = doc.placements.get(&slot) else {
        return out;
    };
    if !frames_granted(doc, grant, slot) {
        return out;
    }
    let Ok(occurrences) = doc.occurrences(slot) else {
        return out;
    };
    let fields = grant.fields;
    let mut seen: BTreeSet<Occurrence> = BTreeSet::new();
    for occurrence in occurrences {
        if occurrence.parent().is_some_and(|p| !seen.contains(&p)) {
            continue;
        }
        let Ok(resolved) = doc.resolve(&occurrence) else {
            continue;
        };
        let Some(definition) = doc.definitions.get(&resolved.definition) else {
            continue;
        };
        if !grant.allows(definition) {
            continue;
        }
        seen.insert(occurrence.clone());
        let point = resolved.pose.metres();
        let item = Item {
            placed: fields.has(Fields::POSE).then_some(Placed {
                at: point,
                rotation: resolved.pose.rotation,
                scale: resolved.pose.scale,
            }),
            definition: fields
                .has(Fields::DEFINITION)
                .then_some((resolved.definition, definition.part)),
            name: fields.has(Fields::NAME).then(|| definition.name.clone()),
            source: fields.has(Fields::SOURCE).then(|| Source::of(definition)),
            record: fields
                .has(Fields::RECORD)
                .then(|| top.record.filter(|_| occurrence.path.is_empty())),
            overridden: fields
                .has(Fields::OVERRIDDEN)
                .then_some(resolved.overridden),
            key: occurrence,
        };
        out.push(Entry {
            item,
            definition: resolved.definition,
            point,
        });
    }
    out
}

/// The frame tree is maintained on accepted changes. Moving one leaf must
/// not scan a million unrelated placements to discover it has no children.
#[derive(Clone, Debug, Default)]
struct Frames {
    parents: HashMap<SlotId, SlotId>,
    children: HashMap<SlotId, BTreeSet<SlotId>>,
}

impl Frames {
    fn reset(&mut self, doc: &Document) {
        self.parents.clear();
        self.children.clear();
        for (&slot, placement) in &doc.placements {
            if let Some(parent) = frame_parent(placement) {
                self.parents.insert(slot, parent);
                self.children.entry(parent).or_default().insert(slot);
            }
        }
    }

    fn touched(&mut self, doc: &Document, ops: &[DocOp]) -> BTreeSet<SlotId> {
        let mut out = BTreeSet::new();
        let mut moved = Vec::new();
        for op in ops {
            let Some(slot) = op.slot() else { continue };
            out.insert(slot);
            if matches!(
                op,
                DocOp::Move { .. }
                    | DocOp::Place { .. }
                    | DocOp::Remove { .. }
                    | DocOp::Reparent { .. }
                    | DocOp::Declare { .. }
                    | DocOp::Mount { .. }
            ) {
                moved.push(slot);
            }
        }
        for &slot in &out {
            let prior = self.parents.get(&slot).copied();
            let now = doc.placements.get(&slot).and_then(frame_parent);
            if prior == now {
                continue;
            }
            if let Some(parent) = prior {
                self.parents.remove(&slot);
                if let Some(set) = self.children.get_mut(&parent) {
                    set.remove(&slot);
                    if set.is_empty() {
                        self.children.remove(&parent);
                    }
                }
            }
            if let Some(parent) = now {
                self.parents.insert(slot, parent);
                self.children.entry(parent).or_default().insert(slot);
            }
        }
        let mut walked = BTreeSet::new();
        while let Some(slot) = moved.pop() {
            if walked.insert(slot)
                && let Some(children) = self.children.get(&slot)
            {
                out.extend(children);
                moved.extend(children);
            }
        }
        out
    }
}

/// Whether two lists of entries deliver differently.
fn differs(old: &[Entry], new: &[Entry]) -> bool {
    old.len() != new.len() || old.iter().zip(new).any(|(a, b)| a.item != b.item)
}

/// The serving side: each principal's grant and projection.
#[derive(Debug)]
pub struct Server {
    identity: ProjectionIdentity,
    edge: f64,
    frames: Frames,
    projections: BTreeMap<Principal, Projection>,
    /// The last epoch of each principal ever granted, kept after a revoke so that a new grant
    /// takes a newer one.
    epochs: BTreeMap<Principal, u64>,
}

// Branches may perform different edits under the same epoch and reach the
// same revision counter. Never reuse a host cursor across these branches.
impl Clone for Server {
    fn clone(&self) -> Self {
        Self {
            identity: ProjectionIdentity::default(),
            edge: self.edge,
            frames: self.frames.clone(),
            projections: self.projections.clone(),
            epochs: self.epochs.clone(),
        }
    }
}

impl Server {
    /// A server whose spatial indexes have cells `edge` metres wide.
    pub fn new(edge: f64) -> Server {
        Server {
            identity: ProjectionIdentity::default(),
            edge: Grid::new(edge).edge(),
            frames: Frames::default(),
            projections: BTreeMap::new(),
            epochs: BTreeMap::new(),
        }
    }

    /// Gives `principal` `grant` over `doc`, replacing what it held, under a new epoch, and
    /// builds its projection. Returns the epoch.
    pub fn grant(&mut self, doc: &Document, principal: &str, grant: Grant) -> u64 {
        let epoch = self.next_epoch(principal);
        // This server has one reverse frame index. Changing documents must
        // never carry subscriptions or source grants to the new model.
        self.projections
            .retain(|_, p| p.document == doc.id && p.root == doc.root);
        self.frames.reset(doc);
        let mut projection = Projection::build(doc, grant, epoch, self.edge);
        if let Some(old) = self.projections.get(principal) {
            projection.interest = old
                .interest
                .clone()
                .filter(|_| projection.grant.fields.has(Fields::POSE));
        }
        self.projections
            .insert(Principal::from(principal), projection);
        epoch
    }

    /// Takes `principal`'s grant away; the epoch it ended at, if it held one.
    pub fn revoke(&mut self, principal: &str) -> Option<u64> {
        self.projections.remove(principal)?;
        self.epochs.get(principal).copied()
    }

    fn next_epoch(&mut self, principal: &str) -> u64 {
        let epoch = self.epochs.entry(Principal::from(principal)).or_insert(0);
        *epoch = epoch.saturating_add(1);
        *epoch
    }

    /// The epoch of `principal`'s grant.
    pub fn epoch(&self, principal: &str) -> Option<u64> {
        self.projections.get(principal).map(|p| p.epoch)
    }

    /// `principal`'s grant.
    pub fn grant_of(&self, principal: &str) -> Option<&Grant> {
        self.projections.get(principal).map(|p| &p.grant)
    }

    /// `principal`'s compiled field mask.
    pub fn mask(&self, principal: &str) -> Option<Mask> {
        self.projections.get(principal).map(|p| Mask {
            schema: SCHEMA,
            epoch: p.epoch,
            fields: p.grant.fields,
        })
    }

    /// How many occurrences `principal` may see.
    pub fn visible(&self, principal: &str) -> usize {
        self.projections
            .get(principal)
            .map_or(0, |p| p.entries.len())
    }

    /// Subscribes `principal` to the changes it may see in `region` (needs poses).
    pub fn subscribe(&mut self, principal: &str, region: &Bounds) -> Result<(), Refused> {
        let p = self
            .projections
            .get_mut(principal)
            .ok_or(Refused::NoGrant)?;
        if !p.grant.fields.has(Fields::POSE) {
            return Err(Refused::Field(Fields::POSE));
        }
        p.interest = Some(Interest::of(region, p.grid.edge()).ok_or(Refused::Unbounded)?);
        Ok(())
    }

    /// Ends `principal`'s subscription.
    pub fn unsubscribe(&mut self, principal: &str) {
        if let Some(p) = self.projections.get_mut(principal) {
            p.interest = None;
        }
    }

    /// Brings every projection up to `doc` after `ops` were accepted on it, for the placements
    /// they touched alone. Returns the principals whose subscription heard a change: one they
    /// may see, inside their interest.
    pub fn note(&mut self, doc: &Document, ops: &[DocOp]) -> Vec<Principal> {
        if self
            .projections
            .values()
            .next()
            .is_none_or(|p| p.document != doc.id || p.root != doc.root)
        {
            return Vec::new();
        }
        let relinked: BTreeSet<_> = ops
            .iter()
            .filter_map(|op| match op {
                DocOp::Reparent { slot, .. } | DocOp::Mount { slot, .. }
                    if self.frames.parents.get(slot).copied()
                        != doc.placements.get(slot).and_then(frame_parent) =>
                {
                    Some(*slot)
                }
                _ => None,
            })
            .collect();
        let touched = self.frames.touched(doc, ops);
        let mut told = Vec::new();
        if touched.is_empty() {
            return told;
        }
        let replaced: BTreeSet<_> = ops
            .iter()
            .filter_map(|op| match op {
                DocOp::Place { slot, .. } => Some(*slot),
                _ => None,
            })
            .collect();
        for (principal, p) in &mut self.projections {
            let mut heard = false;
            for slot in &touched {
                let old = p.remove_placement(*slot);
                let new = entries(doc, &p.grant, *slot);
                let arrived = !new.is_empty() && (old.is_empty() || replaced.contains(slot));
                let frame_changed =
                    !old.is_empty() && p.grant.fields.has(Fields::POSE) && relinked.contains(slot);
                if arrived || frame_changed || differs(&old, &new) {
                    p.visible_revision = p.visible_revision.saturating_add(1);
                    if arrived {
                        p.arrivals.insert(*slot, p.visible_revision);
                    } else if new.is_empty() {
                        p.arrivals.remove(slot);
                    }
                    heard |= old.iter().chain(new.iter()).any(|e| p.hears(e.point));
                }
                for e in new {
                    p.insert(e);
                }
            }
            if heard {
                told.push(principal.clone());
            }
        }
        told
    }

    /// Answers `query` for `principal` from its projection alone.
    pub fn query(&self, principal: &str, query: &Query) -> Result<Answer, Refused> {
        let p = self.projections.get(principal).ok_or(Refused::NoGrant)?;
        let fields = p.grant.fields;
        if query.limit == 0 || query.limit > MAX_PAGE {
            return Err(Refused::Unbounded);
        }
        if query.region.is_some() && !fields.has(Fields::POSE) {
            return Err(Refused::Field(Fields::POSE));
        }
        if query.name.is_some() && !fields.has(Fields::NAME) {
            return Err(Refused::Field(Fields::NAME));
        }
        if query.definition.is_some() && !fields.has(Fields::DEFINITION) {
            return Err(Refused::Field(Fields::DEFINITION));
        }
        if query.region.as_ref().is_some_and(|r| !r.valid()) {
            return Err(Refused::Unbounded);
        }
        let needle = query.name.as_ref().map(|n| n.to_lowercase());
        let named = |definition: &RevisionId| match &needle {
            None => true,
            Some(needle) => p
                .names
                .get(definition)
                .is_some_and(|n| n.to_lowercase().contains(needle.as_str())),
        };
        let mut work = Work::default();
        let candidates: Vec<Occurrence> = match (&query.region, query.definition) {
            (Some(region), _) => p.grid.within(region, &mut work),
            (None, Some(definition)) => p
                .by_definition
                .get(&definition)
                .map(|set| set.iter().cloned().collect())
                .unwrap_or_default(),
            (None, None) if needle.is_some() => p
                .by_definition
                .iter()
                .filter(|(d, _)| named(d))
                .flat_map(|(_, set)| set.iter().cloned())
                .collect(),
            (None, None) => p.entries.keys().cloned().collect(),
        };
        let mut matched: Vec<&Entry> = Vec::with_capacity(candidates.len());
        for key in &candidates {
            let Some(e) = p.entries.get(key) else {
                continue;
            };
            if query.region.is_none() {
                work.candidates = work.candidates.saturating_add(1);
            }
            if query.definition.is_some_and(|d| d != e.definition) || !named(&e.definition) {
                continue;
            }
            matched.push(e);
        }
        matched.sort_unstable_by(|a, b| a.item.key.cmp(&b.item.key));
        matched.dedup_by(|a, b| a.item.key == b.item.key);
        let bounds = if fields.has(Fields::POSE) {
            matched.iter().fold(None, |b: Option<Bounds>, e| {
                Some(match b {
                    None => Bounds::around(e.point),
                    Some(mut b) => {
                        b.grow(e.point);
                        b
                    }
                })
            })
        } else {
            None
        };
        let (start, regranted) = match &query.after {
            None => (0, false),
            Some(cursor) => (
                matched.partition_point(|e| e.item.key <= cursor.after),
                cursor.epoch != p.epoch,
            ),
        };
        let items: Vec<Item> = matched[start..]
            .iter()
            .take(query.limit)
            .map(|e| e.item.clone())
            .collect();
        let next = match items.last() {
            Some(last) if start.saturating_add(items.len()) < matched.len() => Some(Cursor {
                epoch: p.epoch,
                after: last.key.clone(),
            }),
            _ => None,
        };
        let mut reply = Reply {
            schema: SCHEMA,
            epoch: p.epoch,
            fields,
            regranted,
            total: u64::try_from(matched.len()).unwrap_or(u64::MAX),
            bounds,
            items,
            next,
            attachment: Attachment {
                identity: self.identity.clone(),
                principal: Principal::from(principal),
                revision: p.visible_revision,
                digest: [0; 32],
            },
        };
        reply.attachment.digest = reply.digest();
        Ok(Answer { reply, work })
    }

    /// What `principal` is delivered of the occurrence `key`; `None` when it may not see it
    /// (stage 017: a context reads its members here, from the projection alone).
    pub fn item(&self, principal: &str, key: &Occurrence) -> Result<Option<&Item>, Refused> {
        let p = self.projections.get(principal).ok_or(Refused::NoGrant)?;
        Ok(p.entries.get(key).map(|e| &e.item))
    }

    pub(super) fn arrival(&self, principal: &str, key: &Occurrence) -> Option<u64> {
        let p = self.projections.get(principal)?;
        if p.visible_revision == u64::MAX || !p.entries.contains_key(key) {
            return None;
        }
        Some(p.arrivals.get(&key.placement).copied().unwrap_or_default())
    }

    /// Resolve the nearest shared placement using the same projected poses
    /// as the selected members. A detached mount has no frame parent.
    pub(super) fn common_frame<'a>(
        &self,
        principal: &str,
        keys: impl Iterator<Item = &'a Occurrence>,
    ) -> Option<(SlotId, Placed)> {
        let p = self.projections.get(principal)?;
        let mut shared = Vec::new();
        let mut chain = Vec::with_capacity(MAX_DEPTH + 1);
        for (i, key) in keys.enumerate() {
            chain.clear();
            let mut frame = if key.path.is_empty() {
                self.frames.parents.get(&key.placement).copied()
            } else {
                Some(key.placement)
            };
            while let Some(slot) = frame {
                if chain.len() > MAX_DEPTH {
                    return None;
                }
                chain.push(slot);
                frame = self.frames.parents.get(&slot).copied();
            }
            if i == 0 {
                shared.extend(chain.iter().rev().copied());
            } else {
                let common = shared
                    .iter()
                    .zip(chain.iter().rev())
                    .take_while(|(a, b)| a == b)
                    .count();
                shared.truncate(common);
            }
            if shared.is_empty() {
                return None;
            }
        }
        let anchor = *shared.last()?;
        let pose = p.entries.get(&Occurrence::top(anchor))?.item.placed?;
        Some((anchor, pose))
    }

    /// The occurrences `principal` may see in `region`, those of `skip` left out, nearest to the
    /// box `to` first and then in occurrence order: at most `limit` of them, and how many there
    /// are in all (stage 017: a context's permitted nearby items). Needs poses.
    pub fn near(
        &self,
        principal: &str,
        region: &Bounds,
        to: &Bounds,
        skip: &BTreeSet<Occurrence>,
        limit: usize,
    ) -> Result<(Vec<&Item>, u64), Refused> {
        let p = self.projections.get(principal).ok_or(Refused::NoGrant)?;
        if !p.grant.fields.has(Fields::POSE) {
            return Err(Refused::Field(Fields::POSE));
        }
        if !region.valid() || !to.valid() {
            return Err(Refused::Unbounded);
        }
        let gap = |q: [f64; 3]| -> f64 {
            (0..3)
                .map(|i| {
                    let d = (to.min[i] - q[i]).max(q[i] - to.max[i]).max(0.0);
                    d * d
                })
                .sum()
        };
        let mut work = Work::default();
        let keys = p.grid.within(region, &mut work);
        let mut found: Vec<(f64, &Entry)> = keys
            .iter()
            .filter(|k| !skip.contains(*k))
            .filter_map(|k| p.entries.get(k))
            .map(|e| (gap(e.point), e))
            .collect();
        let order = |a: &(f64, &Entry), b: &(f64, &Entry)| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.item.key.cmp(&b.1.item.key))
        };
        let total = u64::try_from(found.len()).unwrap_or(u64::MAX);
        if found.len() > limit {
            found.select_nth_unstable_by(limit, order);
            found.truncate(limit);
        }
        found.sort_unstable_by(order);
        Ok((
            found
                .into_iter()
                .take(limit)
                .map(|(_, e)| &e.item)
                .collect(),
            total,
        ))
    }

    /// Admit the exact delivered page only in the issuing projection. Two
    /// principals or branches can have the same numeric epoch and revision.
    pub fn attach(&self, principal: &str, reply: &Reply) -> Result<(), Refused> {
        let p = self.projections.get(principal).ok_or(Refused::NoGrant)?;
        let proof = &reply.attachment;
        if reply.epoch == p.epoch
            && proof.identity == self.identity
            && &*proof.principal == principal
            && proof.revision == p.visible_revision
            && p.visible_revision != u64::MAX
            && reply.items.len() <= MAX_PAGE
            && reply.digest() == proof.digest
        {
            Ok(())
        } else {
            Err(Refused::Stale {
                made: reply.epoch,
                now: p.epoch,
            })
        }
    }

    /// How each member of `captured` stands for `principal` now.
    pub fn check(&self, principal: &str, captured: &Captured) -> Result<Vec<Standing>, Refused> {
        let p = self.projections.get(principal).ok_or(Refused::NoGrant)?;
        Ok(captured
            .members
            .iter()
            .map(|(key, revision)| match p.entries.get(key) {
                None => Standing::Unavailable,
                Some(e) if e.item.revision() == *revision => Standing::Current,
                Some(_) => Standing::Changed,
            })
            .collect())
    }

    /// The members of `captured`, when it was captured under the current epoch and every member
    /// is current: what an edit or a context may target. A stale selection is never retargeted.
    pub fn confirm(
        &self,
        principal: &str,
        captured: &Captured,
    ) -> Result<Vec<Occurrence>, Refused> {
        let now = self.epoch(principal).ok_or(Refused::NoGrant)?;
        if captured.epoch != now {
            return Err(Refused::Stale {
                made: captured.epoch,
                now,
            });
        }
        let tally = Tally::of(&self.check(principal, captured)?);
        if tally.changed > 0 || tally.unavailable > 0 {
            return Err(Refused::Selection(tally));
        }
        Ok(captured.members.iter().map(|(k, _)| k.clone()).collect())
    }
}

fn put_occurrence(w: &mut Writer<'_>, o: &Occurrence) {
    w.pid(o.placement.pid());
    w.var(o.path.len() as u64);
    for slot in &o.path {
        w.pid(slot.pid());
    }
}

/// An item's bytes: its identity, then one tag per field (0: not given) and the field's value.
fn put_item(w: &mut Writer<'_>, item: &Item) {
    put_occurrence(w, &item.key);
    match &item.placed {
        None => w.u8(0),
        Some(placed) => {
            w.u8(1);
            for v in placed.at.iter().chain(placed.rotation.iter()) {
                w.f64(*v);
            }
            w.f64(placed.scale);
        }
    }
    match item.definition {
        None => w.u8(0),
        Some((key, part)) => {
            w.u8(1);
            w.pid(key.pid());
            w.pid(part.pid());
        }
    }
    match &item.name {
        None => w.u8(0),
        Some(name) => {
            w.u8(1);
            w.text(name);
        }
    }
    match item.source {
        None => w.u8(0),
        Some(Source::Local) => w.u8(1),
        Some(Source::Published(doc)) => {
            w.u8(2);
            w.pid(doc.pid());
        }
    }
    match item.record {
        None => w.u8(0),
        Some(None) => w.u8(1),
        Some(Some(record)) => {
            w.u8(2);
            w.pid(record.pid());
        }
    }
    match item.overridden {
        None => w.u8(0),
        Some(false) => w.u8(1),
        Some(true) => w.u8(2),
    }
}
