//! A tiny model document hosted for other people (stage 010; D05.8, D04.7, architecture
//! SH.R1 to SH.R3, task 02.T06).
//!
//! **Who is admitted.** The host's [`Policy`] is the tiny-document form of a hosted workspace's
//! policy (`engine::workspace_sync::Policy`): identified viewers, editors and managers by actor,
//! a ceiling of the placements editors may change, and restricted visitors, which are off until
//! the host turns them on. An identified person joins through an invitation naming them; a
//! visitor through a visitor invitation, only while visitors are on. A [`Principal`] is what the
//! transport authenticated, never what a request says about itself, and no remote principal
//! reaches the trusted local authority (`Edit::actor == None`): every edit a session makes is
//! recorded with its own actor.
//!
//! **What a grant allows.** A [`Grant`] compiles once per principal, schema and policy epoch
//! (SH.R3, D04.7) into a field mask to read and one to write. A visitor reads the public
//! projection (definitions, placements, poses, frame parents and overrides; never Record
//! bindings, behavior selections or the canvas link) and writes nothing; an editor reads
//! everything and writes poses, parents, overrides, Records and behavior selections of the
//! placements under the ceiling. Every request is checked against the grant of the principal
//! as the policy stands when it is served: a request sent before a revocation and delivered
//! after it is refused.
//!
//! **What travels** (D05.8, SH.R1, SH.R2). One reliable stream carries asks and answers
//! ([`Ask`], [`Answer`]). The host sends a session the operations it missed, projected through
//! its grant, and the hashes of the chunks of its projection's tree that the revision it holds
//! lacks ([`super::tree::missing`]); the peer applies the operations, makes the chunks they
//! produce itself, and fetches by hash only those it still lacks. Each fetched chunk is checked
//! against its BLAKE3 hash on arrival and the revision is checked again as a whole tree, so the
//! bytes on the wire follow the difference between two revisions, not the size of the document.
//! A chunk is the unit of a verified range here: a tiny document's chunks are a few kilobytes.
//!
//! **Interest** (D04.7). A session names its interest as ranges of cell ids
//! ([`Interest`], [`cell_of`]): an edit is pushed to a session at once only when it touches a
//! cell in its interest, or is not spatial (a definition, the canvas link). An edit outside the
//! interest is not lost: the next push or sync carries it with the rest of the difference.
//!
//! **What entering costs** (stage 011; D05.8, H3, task 02.T07). Before joining, a peer asks
//! for a bounded entry description ([`Ask::Preflight`], [`Description`]): for each profile it
//! may enter with (its grant's whole projection, and the smaller public projection when that
//! differs, [`Profile`]), the projection's revision, its published size, the chunk manifest of
//! what the revision the peer holds lacks (each chunk's hash and size), the exact bytes of the
//! welcome a join would get now, the rows its replica decodes and the pushes measured so far;
//! and how many bytes the host's caps still allow the principal. The description is served
//! only to a principal the policy admits or one holding a valid invitation, and redeems
//! nothing. The peer turns it into a cost card per profile with what it holds already
//! ([`cost::Card`]) and decides against its declared budgets ([`cost::decide`]): admission,
//! a lower profile, entry without live updates, or refusal. The card's entry download is
//! computed from the same manifest the welcome then carries, so it agrees with the bytes the
//! join moves. A join carries [`Terms`]: its request id (a join sent again after its welcome
//! was lost opens, redeems and reserves nothing twice), the profile, whether the session is
//! live, and the most chunk bytes the joiner agreed to; the host reserves the entry's chunk
//! bytes against its caps before answering, and charges each chunk to a principal once.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`host`] | The host: policy, invitations, grants, projections, sessions, caps, the serving side |
//! | [`peer`] | A peer: its replica of a projection, what it asks and how it checks what comes |
//! | [`cost`] | What entering costs: cost cards, declared budgets and the admission decision |
//! | [`presence`] | Shared presence: pointers, selections and avatars on datagrams, through frame identity |
//!
//! **Who else is here** (stage 015; D03.6, SH.R2, task 03.T05). Beside the reliable stream, a
//! session may share an opted-in cursor, selection or lightweight avatar as unreliable
//! datagrams ([`presence::Datagram`], each under 64 bytes): a frame of the document (a
//! placement's slot id) and a fixed-point position local to it, a sequence number, and a 1 Hz
//! heartbeat. The host relays it to the other sessions under a handle of its own and drops it
//! three heartbeats after it was last heard; every viewer shows it from its own view
//! ([`presence::apparent`]), interpolated. Presence is never part of the document.

use std::collections::BTreeSet;
use std::fmt;

use lince_scene::doc::{DocOp, Document, Field, Placement, Pose};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::codec::{Hash, get_hash, put_hash};
use super::tree::Revision;
use crate::codec::{Codec, DecodeError, Decoded, Reader, Writer};

pub mod cost;
#[cfg(test)]
mod entry_tests;
pub mod host;
pub mod peer;
pub mod presence;
#[cfg(test)]
mod presence_tests;
#[cfg(test)]
mod tests;

pub use cost::{Admission, Basis, Budget, Card, FRAME, Gap, Limit, Value};
pub use host::{Account, Caps, Host, Participant};
pub use peer::{Assessment, Next, Peer, PeerError};
pub use presence::{Datagram, Others, Presence, Publisher, Relay, Sample, Seen, Shape, Viewpoint};

/// The version of the asks and answers this crate speaks: 2 since joins carry [`Terms`] and
/// a peer may ask for a [`Description`] first (stage 011).
pub const SCHEMA: u32 = 2;
/// The most ranges an interest holds.
pub const MAX_RANGES: usize = 64;
/// The side of a cell of [`cell_of`], in metres.
pub const CELL_METRES: f64 = 1.0;

/// Who a request comes from, as the transport authenticated it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Principal {
    /// An identified person: their actor.
    Identified(Pid),
    /// A restricted visitor: the connection's own identity, with no person behind it.
    Visitor(Pid),
}

/// What the policy lets a principal do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    /// Reads the public projection; writes nothing.
    Visitor,
    /// Reads everything; writes nothing.
    Viewer,
    /// Reads everything; writes the placements under the ceiling.
    Editor,
    /// Reads and writes everything.
    Manager,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Visitor => "visitor",
            Role::Viewer => "viewer",
            Role::Editor => "editor",
            Role::Manager => "manager",
        }
    }
}

impl Codec for Role {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            Role::Visitor => 1,
            Role::Viewer => 2,
            Role::Editor => 3,
            Role::Manager => 4,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            1 => Ok(Role::Visitor),
            2 => Ok(Role::Viewer),
            3 => Ok(Role::Editor),
            4 => Ok(Role::Manager),
            tag => Err(DecodeError::Tag { what: "role", tag }),
        }
    }
}

/// How much of its projection a session holds (stage 011): the whole projection its grant
/// reads, or the public projection, which is smaller and read-only: the lower profile an
/// identified person may enter with when the whole one does not fit their budget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Profile {
    #[default]
    Full,
    Public,
}

impl Profile {
    pub fn name(self) -> &'static str {
        match self {
            Profile::Full => "full",
            Profile::Public => "public",
        }
    }

    /// What a session of this profile reads of what its grant reads.
    pub fn narrow(self, read: Kinds) -> Kinds {
        match self {
            Profile::Full => read,
            Profile::Public => Kinds(read.0 & Kinds::PUBLIC.0),
        }
    }
}

impl Codec for Profile {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            Profile::Full => 1,
            Profile::Public => 2,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            1 => Ok(Profile::Full),
            2 => Ok(Profile::Public),
            tag => Err(DecodeError::Tag {
                what: "profile",
                tag,
            }),
        }
    }
}

fn put_limit(w: &mut Writer<'_>, v: Option<u64>) {
    match v {
        None => w.u8(0),
        Some(v) => {
            w.u8(1);
            w.var(v);
        }
    }
}

fn get_limit(r: &mut Reader<'_>) -> Decoded<Option<u64>> {
    match r.u8()? {
        0 => Ok(None),
        1 => Ok(Some(r.var()?)),
        tag => Err(DecodeError::Tag { what: "limit", tag }),
    }
}

/// What a join asks for beside admission (stage 011).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Terms {
    /// The join's request id: the same join sent again (its welcome lost) is answered for the
    /// same session, or opens one in its place, and redeems, reserves and counts nothing again.
    pub request: Option<Text>,
    pub profile: Profile,
    /// The session hears of edits at once; otherwise it is brought forward when it asks.
    pub live: bool,
    /// The most chunk bytes the joiner agreed to download for this entry: an entry that needs
    /// more now than when it was estimated is refused, and nothing changes.
    pub limit: Option<u64>,
}

impl Default for Terms {
    /// No request id, the whole projection, live, no limit: stage 010's join.
    fn default() -> Terms {
        Terms {
            request: None,
            profile: Profile::Full,
            live: true,
            limit: None,
        }
    }
}

/// A join's limit at a fixed width: the join ask is as long whatever budget it carries, so the
/// cost card a peer computes for it does not depend on the budget it is judged against.
fn put_fixed_limit(w: &mut Writer<'_>, v: Option<u64>) {
    match v {
        None => w.u8(0),
        Some(v) => {
            w.u8(1);
            for b in v.to_le_bytes() {
                w.u8(b);
            }
        }
    }
}

fn get_fixed_limit(r: &mut Reader<'_>) -> Decoded<Option<u64>> {
    match r.u8()? {
        0 => Ok(None),
        1 => Ok(Some(u64::from_le_bytes(r.array()?))),
        tag => Err(DecodeError::Tag { what: "limit", tag }),
    }
}

impl Codec for Terms {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.request);
        self.profile.put(w);
        w.bool(self.live);
        put_fixed_limit(w, self.limit);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let request = r.get()?;
        let profile = r.get()?;
        let live = r.bool()?;
        Ok(Terms {
            request,
            profile,
            live,
            limit: get_fixed_limit(r)?,
        })
    }
}

/// What entering with one profile costs, as the host describes it before a join (stage 011).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub profile: Profile,
    /// The projection's revision now.
    pub to: Revision,
    /// Every chunk of the projection: how many, and their bytes (the published size).
    pub chunks: u64,
    pub chunk_bytes: u64,
    /// The chunks of `to` the revision the peer holds lacks, each with its size, as the
    /// welcome would list them; `None` past [`host::MAX_MANIFEST`] chunks.
    pub missing: Option<Vec<(Hash, u32)>>,
    /// How many chunks are missing, their bytes and the largest of them, listed or not.
    pub missing_count: u64,
    pub missing_bytes: u64,
    pub largest: u64,
    /// The bytes of the welcome a join would be answered with now, without its frame.
    pub welcome: u64,
    /// The welcome would carry the operations that bring the held revision to `to`.
    pub ops: bool,
    /// What the replica decodes: placements and definitions.
    pub placements: u64,
    pub definitions: u64,
    /// Updates pushed so far to sessions of this projection, and their bytes: measured.
    pub pushes: u64,
    pub push_bytes: u64,
}

fn put_offer(w: &mut Writer<'_>, o: &Offer) {
    o.profile.put(w);
    put_hash(w, &o.to.0);
    w.var(o.chunks);
    w.var(o.chunk_bytes);
    match &o.missing {
        None => w.u8(0),
        Some(list) => {
            w.u8(1);
            w.var(list.len() as u64);
            for (hash, size) in list {
                put_hash(w, hash);
                w.var(u64::from(*size));
            }
        }
    }
    w.var(o.missing_count);
    w.var(o.missing_bytes);
    w.var(o.largest);
    w.var(o.welcome);
    w.bool(o.ops);
    w.var(o.placements);
    w.var(o.definitions);
    w.var(o.pushes);
    w.var(o.push_bytes);
}

fn get_offer(r: &mut Reader<'_>) -> Decoded<Offer> {
    let profile = r.get()?;
    let to = Revision(get_hash(r)?);
    let chunks = r.var()?;
    let chunk_bytes = r.var()?;
    let missing = match r.u8()? {
        0 => None,
        1 => {
            let n = r.count(33)?;
            let mut list = Vec::with_capacity(n);
            for _ in 0..n {
                let hash = get_hash(r)?;
                let size = u32::try_from(r.var()?).map_err(|_| DecodeError::Length)?;
                list.push((hash, size));
            }
            Some(list)
        }
        tag => {
            return Err(DecodeError::Tag {
                what: "manifest",
                tag,
            });
        }
    };
    Ok(Offer {
        profile,
        to,
        chunks,
        chunk_bytes,
        missing,
        missing_count: r.var()?,
        missing_bytes: r.var()?,
        largest: r.var()?,
        welcome: r.var()?,
        ops: r.bool()?,
        placements: r.var()?,
        definitions: r.var()?,
        pushes: r.var()?,
        push_bytes: r.var()?,
    })
}

/// The bounded entry description a peer asks for before joining (stage 011, R0248): what
/// each profile it may enter with costs, and what the host's caps still allow it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Description {
    /// The log position the projections stand at.
    pub seq: u64,
    /// The policy epoch a join now would be welcomed at.
    pub epoch: u64,
    /// The role a join now would have.
    pub role: Role,
    /// The grant's whole projection first, then the public one when it differs.
    pub offers: Vec<Offer>,
    /// Chunk bytes the host's caps still allow this principal; `None`: no cap.
    pub left: Option<u64>,
}

impl Codec for Description {
    fn put(&self, w: &mut Writer<'_>) {
        w.var(self.seq);
        w.var(self.epoch);
        self.role.put(w);
        w.var(self.offers.len() as u64);
        for offer in &self.offers {
            put_offer(w, offer);
        }
        put_limit(w, self.left);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let seq = r.var()?;
        let epoch = r.var()?;
        let role = r.get()?;
        let n = r.count(40)?;
        let mut offers = Vec::with_capacity(n);
        for _ in 0..n {
            offers.push(get_offer(r)?);
        }
        Ok(Description {
            seq,
            epoch,
            role,
            offers,
            left: get_limit(r)?,
        })
    }
}

/// A set of kinds of [`Field`]: one bit each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Kinds(pub u16);

impl Kinds {
    pub const NONE: Kinds = Kinds(0);
    pub const DEFINITION: Kinds = Kinds(1);
    pub const PLACED: Kinds = Kinds(1 << 1);
    pub const POSE: Kinds = Kinds(1 << 2);
    pub const PARENT: Kinds = Kinds(1 << 3);
    pub const RECORD: Kinds = Kinds(1 << 4);
    pub const OVERRIDE: Kinds = Kinds(1 << 5);
    pub const LINK: Kinds = Kinds(1 << 6);
    pub const BEHAVIOR: Kinds = Kinds(1 << 7);
    /// The unit a placement's frame declares (stage 007).
    pub const UNIT: Kinds = Kinds(1 << 8);
    /// The document's canvas calibration (stage 007).
    pub const CALIBRATION: Kinds = Kinds(1 << 9);
    /// The occurrences a placement hides (stage 076): per-occurrence edits like overrides,
    /// readable wherever the placement is and written by editors within their ceiling.
    pub const HIDDEN: Kinds = Kinds(1 << 10);
    /// A placement's support and the named selections on it (stage 013): readable wherever the
    /// placement is, and written by editors within their ceiling. A mount (stage 022) is no kind
    /// of its own: it is where the placement stands, a pose ([`Kinds::POSE`]).
    pub const SUPPORT: Kinds = Kinds(1 << 11);
    /// The serialized physical unit fitted at a placement and its interval (stage 01): evidence
    /// about real hardware, not a design change. It is neither public nor an editor's to write:
    /// fitting a unit is a manager's act, as binding a Record to a real thing is.
    pub const INSTALLATION: Kinds = Kinds(1 << 12);
    /// Every kind.
    pub const ALL: Kinds = Kinds(0x1FFF);
    /// What a visitor may read: everything but Record bindings, behavior selections, the canvas
    /// link and installations (frame units, the calibration, mounts, hidden occurrences,
    /// supports, mates and harnesses are geometry, and public).
    pub const PUBLIC: Kinds = Kinds(0x1FFF & !((1 << 4) | (1 << 6) | (1 << 7) | (1 << 12)));
    /// What an editor may write, under the ceiling: frame units, mounts (as poses), hidden
    /// occurrences, supports, mates and harnesses included; the document's calibration and the
    /// physical unit installed at a placement not.
    pub const EDITABLE: Kinds = Kinds(
        (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 7) | (1 << 8) | (1 << 10) | (1 << 11),
    );

    /// Whether every kind of `other` is in this set.
    pub fn has(self, other: Kinds) -> bool {
        self.0 & other.0 == other.0
    }

    /// The kind of `field`.
    pub fn of(field: &Field) -> Kinds {
        match field {
            Field::Definition(_) => Kinds::DEFINITION,
            Field::Placed(_) => Kinds::PLACED,
            Field::Pose(_) => Kinds::POSE,
            Field::Parent(_) => Kinds::PARENT,
            Field::Record(_) => Kinds::RECORD,
            Field::Override(..) => Kinds::OVERRIDE,
            Field::Link => Kinds::LINK,
            Field::Behavior(..) => Kinds::BEHAVIOR,
            Field::Unit(_) => Kinds::UNIT,
            Field::Calibration => Kinds::CALIBRATION,
            Field::Hidden(..) => Kinds::HIDDEN,
            Field::Support(_) => Kinds::SUPPORT,
            // A mount says where the placement stands: a pose, like a move.
            Field::Mount(_) => Kinds::POSE,
            // Relations to the frame parent (stage 034) hold the part in its parent's frame: the
            // frame structure, read and written with the parent.
            Field::Relations(_) => Kinds::PARENT,
            // An exact part's history (stage 062) is the part's own source geometry, read and
            // written as a support is.
            Field::Shape(_) => Kinds::SUPPORT,
            // An analytic wall (stage 028) is the placement's own source geometry, read and
            // written as a support is.
            Field::Wall(_) => Kinds::SUPPORT,
            // A mate (stage 05) holds two occurrences together in one frame: the frame
            // structure, read and written with the parent, as relations are.
            Field::Mate(_) => Kinds::PARENT,
            // A harness (stage 05) is the placement's own content, read and written as a
            // support is.
            Field::Harness(_) => Kinds::SUPPORT,
            // Which physical unit is fitted is evidence about real hardware, of its own kind; so
            // is the history of the units that stood there and their wear.
            Field::Installation(_) | Field::Service(_) => Kinds::INSTALLATION,
            // A placement's local key (stage 02) names it for other editors, as its Record does.
            Field::Key(_) => Kinds::RECORD,
        }
    }
}

/// What one principal may read and write, compiled once per principal, schema and policy epoch
/// (SH.R3, D04.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub principal: Principal,
    pub role: Role,
    pub schema: u32,
    pub epoch: u64,
    /// The kinds of field it reads.
    pub read: Kinds,
    /// The kinds of field it writes.
    pub write: Kinds,
    /// The placements it may write; `None`: every placement.
    pub ceiling: Option<BTreeSet<SlotId>>,
}

impl Grant {
    /// The grant of `role` at policy `epoch`; `ceiling` bounds an editor's writes.
    pub fn compile(
        principal: &Principal,
        role: Role,
        epoch: u64,
        ceiling: Option<&BTreeSet<SlotId>>,
    ) -> Grant {
        let (read, write) = match role {
            Role::Visitor => (Kinds::PUBLIC, Kinds::NONE),
            Role::Viewer => (Kinds::ALL, Kinds::NONE),
            Role::Editor => (Kinds::ALL, Kinds::EDITABLE),
            Role::Manager => (Kinds::ALL, Kinds::ALL),
        };
        Grant {
            principal: principal.clone(),
            role,
            schema: SCHEMA,
            epoch,
            read,
            write,
            ceiling: match role {
                Role::Editor => ceiling.cloned(),
                _ => None,
            },
        }
    }

    pub fn reads(&self, field: &Field) -> bool {
        self.read.has(Kinds::of(field))
    }

    pub fn writes(&self, field: &Field) -> bool {
        self.write != Kinds::NONE
            && self.write.has(Kinds::of(field))
            && match &self.ceiling {
                None => true,
                Some(allowed) => field.slot().is_some_and(|s| allowed.contains(&s)),
            }
    }
}

/// A placement with the fields `read` does not cover cleared.
fn strip(placement: &mut Placement, read: Kinds) {
    if !read.has(Kinds::RECORD) {
        placement.record = None;
        placement.key = None;
    }
    if !read.has(Kinds::OVERRIDE) {
        placement.overrides.clear();
    }
    if !read.has(Kinds::BEHAVIOR) {
        placement.behaviors.clear();
    }
    if !read.has(Kinds::INSTALLATION) {
        placement.installation = None;
        placement.service = lince_scene::doc::mount::Service::default();
    }
}

/// The projection of `doc` a reader of `read` sees: the same document with what it may not
/// read cleared. Definitions and placements keep their keys, so the projection's tree shares
/// every chunk whose rows it does not change.
pub fn project(doc: &Document, read: Kinds) -> Document {
    let mut out = doc.clone();
    if !read.has(Kinds::LINK) {
        out.canvas = None;
    }
    if read != Kinds::ALL {
        for placement in out.placements.values_mut() {
            strip(placement, read);
        }
    }
    out
}

/// The op a reader of `read` is sent for `op`, if any: an op that writes only what it may not
/// read is not sent, and a placement placed or removed is sent stripped as the projection
/// holds it.
pub fn project_op(op: &DocOp, read: Kinds) -> Option<DocOp> {
    let readable = |k: Kinds| read.has(k).then(|| op.clone());
    match op {
        DocOp::Define { .. } | DocOp::Undefine { .. } => readable(Kinds::DEFINITION),
        DocOp::Place { slot, placement } => read.has(Kinds::PLACED).then(|| {
            let mut placement = placement.clone();
            strip(&mut placement, read);
            DocOp::Place {
                slot: *slot,
                placement,
            }
        }),
        DocOp::Remove { slot, was } => read.has(Kinds::PLACED).then(|| {
            let mut was = was.clone();
            strip(&mut was, read);
            DocOp::Remove { slot: *slot, was }
        }),
        DocOp::Move { .. } => readable(Kinds::POSE),
        DocOp::Reparent { .. } => readable(Kinds::PARENT),
        DocOp::Override { .. } => readable(Kinds::OVERRIDE),
        DocOp::Select { .. } => readable(Kinds::BEHAVIOR),
        DocOp::Bind { .. } => readable(Kinds::RECORD),
        DocOp::Link { .. } => readable(Kinds::LINK),
        DocOp::Declare { .. } => readable(Kinds::UNIT),
        DocOp::Calibrate { .. } => readable(Kinds::CALIBRATION),
        DocOp::Hide { .. } => readable(Kinds::HIDDEN),
        DocOp::Support { .. } => readable(Kinds::SUPPORT),
        // Mounting moves the placement onto its support's face: sent where moves are.
        DocOp::Mount { .. } => readable(Kinds::POSE),
        // Shaping a wall (stage 028): sent where support edits are.
        DocOp::Wall { .. } => readable(Kinds::SUPPORT),
        // Relating a part to its frame parent (stage 034): sent where reparenting is.
        DocOp::Relate { .. } => readable(Kinds::PARENT),
        // Editing an exact part's history (stage 062): sent where support edits are.
        DocOp::Shape { .. } => readable(Kinds::SUPPORT),
        // Mating two occurrences (stage 05): sent where reparenting is.
        DocOp::Mate { .. } => readable(Kinds::PARENT),
        // Editing a harness (stage 05): sent where support edits are.
        DocOp::Harness { .. } => readable(Kinds::SUPPORT),
        // Fitting a physical unit, and keeping the history of the units that stood there
        // (stage 01): sent only where installations are read.
        DocOp::Install { .. } | DocOp::Service { .. } => readable(Kinds::INSTALLATION),
        // Naming a placement (stage 02): sent where Record bindings are, the other name other
        // editors bind it by.
        DocOp::Key { .. } => readable(Kinds::RECORD),
    }
}

/// A session's interest: ranges of cell ids, inclusive, ascending and apart (D04.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interest {
    ranges: Vec<(u64, u64)>,
}

impl Interest {
    /// Every cell.
    pub fn all() -> Interest {
        Interest {
            ranges: vec![(0, u64::MAX)],
        }
    }

    /// The interest of `ranges`, merged where they touch; `None` for no range, more than
    /// [`MAX_RANGES`] or a range that ends before it starts.
    pub fn of(mut ranges: Vec<(u64, u64)>) -> Option<Interest> {
        if ranges.is_empty() || ranges.len() > MAX_RANGES || ranges.iter().any(|(a, b)| a > b) {
            return None;
        }
        ranges.sort_unstable();
        let mut out: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
        for (a, b) in ranges {
            match out.last_mut() {
                Some(last) if a <= last.1.saturating_add(1) => last.1 = last.1.max(b),
                _ => out.push((a, b)),
            }
        }
        Some(Interest { ranges: out })
    }

    /// The interest of one cell.
    pub fn cell(cell: u64) -> Interest {
        Interest {
            ranges: vec![(cell, cell)],
        }
    }

    pub fn ranges(&self) -> &[(u64, u64)] {
        &self.ranges
    }

    pub fn contains(&self, cell: u64) -> bool {
        self.ranges.iter().any(|(a, b)| (*a..=*b).contains(&cell))
    }
}

impl Codec for Interest {
    fn put(&self, w: &mut Writer<'_>) {
        w.var(self.ranges.len() as u64);
        for (a, b) in &self.ranges {
            w.var(*a);
            w.var(*b);
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let n = r.count(2)?;
        let mut ranges = Vec::with_capacity(n);
        for _ in 0..n {
            ranges.push((r.var()?, r.var()?));
        }
        Interest::of(ranges).ok_or(DecodeError::Tag {
            what: "interest",
            tag: 0,
        })
    }
}

/// Half the cells along one axis: positions within about a million metres of the origin have
/// cells of their own, farther ones share the outermost.
const HALF_AXIS: i64 = 1 << 20;

/// Spreads the low 21 bits of `v` to every third bit.
fn spread3(v: u64) -> u64 {
    let mut x = v & 0x1F_FFFF;
    x = (x | (x << 32)) & 0x001F_0000_0000_FFFF;
    x = (x | (x << 16)) & 0x001F_0000_FF00_00FF;
    x = (x | (x << 8)) & 0x100F_00F0_0F00_F00F;
    x = (x | (x << 4)) & 0x10C3_0C30_C30C_30C3;
    x = (x | (x << 2)) & 0x1249_2492_4924_9249;
    x
}

/// The cell id of a pose: its position in its frame on a grid of [`CELL_METRES`], along a
/// Z-order curve, so a box of nearby cells is a few ranges.
pub fn cell_of(pose: &Pose) -> u64 {
    let m = pose.metres();
    let axis = |v: f64| -> u64 {
        let c = (v / CELL_METRES).floor();
        let c = if c.is_finite() {
            c.clamp(-(HALF_AXIS as f64), (HALF_AXIS - 1) as f64) as i64
        } else {
            0
        };
        (c + HALF_AXIS) as u64
    };
    spread3(axis(m[0])) | (spread3(axis(m[1])) << 1) | (spread3(axis(m[2])) << 2)
}

/// The host's policy for the tiny document: who is admitted, and how far editors reach.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    /// Moves on every change, so a grant compiled before it is never used after it.
    pub epoch: u64,
    pub viewers: BTreeSet<Pid>,
    pub editors: BTreeSet<Pid>,
    pub managers: BTreeSet<Pid>,
    /// The placements editors may change; `None`: every placement.
    pub ceiling: Option<BTreeSet<SlotId>>,
    /// Restricted visitors may be invited and admitted: off unless the host chooses it.
    pub visitors: bool,
    /// Visitors admitted by a redeemed invitation.
    pub admitted: BTreeSet<Pid>,
}

impl Policy {
    /// The role the policy gives `principal` now, if it admits it.
    pub fn role(&self, principal: &Principal) -> Option<Role> {
        match principal {
            Principal::Visitor(v) => {
                (self.visitors && self.admitted.contains(v)).then_some(Role::Visitor)
            }
            Principal::Identified(a) if self.managers.contains(a) => Some(Role::Manager),
            Principal::Identified(a) if self.editors.contains(a) => Some(Role::Editor),
            Principal::Identified(a) if self.viewers.contains(a) => Some(Role::Viewer),
            Principal::Identified(_) => None,
        }
    }
}

/// What an invitee holds: 32 secret bytes. The host keeps only their digest.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Token(pub Hash);

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}

/// Why the host refused a request. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The request could not be read.
    Malformed,
    /// The client speaks another version.
    Schema,
    /// No invitation has this token.
    Unknown,
    /// The invitation expired.
    Expired,
    /// The invitation was used as many times as it allows.
    Used,
    /// The invitation is for someone else, or for another kind of principal.
    NotYours,
    /// An invitation other than a visitor's names the person it is for.
    Unnamed,
    /// Restricted visitors are off.
    VisitorsOff,
    /// The policy does not admit the principal.
    NotAdmitted,
    /// The principal's access was revoked.
    Revoked,
    /// No such session, or not the principal's.
    Session,
    /// A visitor or a viewer asked to change the document.
    ReadOnly,
    /// The grant does not allow this field.
    NotAllowed(Field),
    /// A chunk asked for was not offered to this session.
    NotAnnounced,
    /// The host no longer has what was asked for.
    Unavailable,
    /// Too many sessions or invitations.
    Full,
    /// The store refused the edit, in words.
    Edit(Text),
    /// The entry needs `needed` chunk bytes and the host's caps or the joiner's own limit
    /// allow `left` (stage 011). Nothing was redeemed, reserved or charged.
    Budget { needed: u64, left: u64 },
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Malformed => f.write_str("the request could not be read"),
            Refused::Schema => f.write_str("this client speaks another version of hosting"),
            Refused::Unknown => f.write_str("no invitation has this token"),
            Refused::Expired => f.write_str("the invitation expired"),
            Refused::Used => f.write_str("the invitation was used already"),
            Refused::NotYours => f.write_str("the invitation is for someone else"),
            Refused::Unnamed => f.write_str("an invitation names the person it is for"),
            Refused::VisitorsOff => f.write_str("this document admits no visitors"),
            Refused::NotAdmitted => f.write_str("the host's policy does not admit you"),
            Refused::Revoked => f.write_str("your access was revoked"),
            Refused::Session => f.write_str("the session is closed"),
            Refused::ReadOnly => f.write_str("a visitor or a viewer cannot change the document"),
            Refused::NotAllowed(field) => write!(f, "the grant does not allow {field:?}"),
            Refused::NotAnnounced => f.write_str("that chunk was not offered to this session"),
            Refused::Unavailable => f.write_str("the host no longer has that revision"),
            Refused::Full => f.write_str("the host has too many sessions or invitations"),
            Refused::Edit(why) => write!(f, "the edit was refused: {why}"),
            Refused::Budget { needed, left } => write!(
                f,
                "the entry needs {needed} bytes of chunks and {left} are allowed"
            ),
        }
    }
}

impl std::error::Error for Refused {}

impl Codec for Refused {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Refused::Malformed => w.u8(1),
            Refused::Schema => w.u8(2),
            Refused::Unknown => w.u8(3),
            Refused::Expired => w.u8(4),
            Refused::Used => w.u8(5),
            Refused::NotYours => w.u8(6),
            Refused::Unnamed => w.u8(7),
            Refused::VisitorsOff => w.u8(8),
            Refused::NotAdmitted => w.u8(9),
            Refused::Revoked => w.u8(10),
            Refused::Session => w.u8(11),
            Refused::ReadOnly => w.u8(12),
            Refused::NotAllowed(field) => {
                w.u8(13);
                field.put(w);
            }
            Refused::NotAnnounced => w.u8(14),
            Refused::Unavailable => w.u8(15),
            Refused::Full => w.u8(16),
            Refused::Edit(why) => {
                w.u8(17);
                w.text(why);
            }
            Refused::Budget { needed, left } => {
                w.u8(18);
                w.var(*needed);
                w.var(*left);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => Refused::Malformed,
            2 => Refused::Schema,
            3 => Refused::Unknown,
            4 => Refused::Expired,
            5 => Refused::Used,
            6 => Refused::NotYours,
            7 => Refused::Unnamed,
            8 => Refused::VisitorsOff,
            9 => Refused::NotAdmitted,
            10 => Refused::Revoked,
            11 => Refused::Session,
            12 => Refused::ReadOnly,
            13 => Refused::NotAllowed(r.get()?),
            14 => Refused::NotAnnounced,
            15 => Refused::Unavailable,
            16 => Refused::Full,
            17 => Refused::Edit(r.text()?),
            18 => {
                let needed = r.var()?;
                Refused::Budget {
                    needed,
                    left: r.var()?,
                }
            }
            tag => {
                return Err(DecodeError::Tag {
                    what: "refusal",
                    tag,
                });
            }
        })
    }
}

/// What the host sends a session to bring it to its projection's current revision.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    /// The log position the revision stands at.
    pub seq: u64,
    /// The projection's revision.
    pub to: Revision,
    /// The projected ops of each log position after the revision the session holds, when the
    /// host still has every one of them; positions whose ops it may not read are left out.
    pub ops: Option<Vec<(u64, Vec<DocOp>)>>,
    /// The chunks of `to` that the revision the session holds lacks, parents first.
    pub missing: Vec<Hash>,
}

fn put_hashes(w: &mut Writer<'_>, hashes: &[Hash]) {
    w.var(hashes.len() as u64);
    for h in hashes {
        put_hash(w, h);
    }
}

fn get_hashes(r: &mut Reader<'_>) -> Decoded<Vec<Hash>> {
    let n = r.count(32)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(get_hash(r)?);
    }
    Ok(out)
}

fn put_held(w: &mut Writer<'_>, held: &Option<(u64, Revision)>) {
    match held {
        None => w.u8(0),
        Some((seq, revision)) => {
            w.u8(1);
            w.var(*seq);
            put_hash(w, &revision.0);
        }
    }
}

fn get_held(r: &mut Reader<'_>) -> Decoded<Option<(u64, Revision)>> {
    match r.u8()? {
        0 => Ok(None),
        1 => {
            let seq = r.var()?;
            Ok(Some((seq, Revision(get_hash(r)?))))
        }
        tag => Err(DecodeError::Tag {
            what: "held revision",
            tag,
        }),
    }
}

impl Codec for Update {
    fn put(&self, w: &mut Writer<'_>) {
        w.var(self.seq);
        put_hash(w, &self.to.0);
        match &self.ops {
            None => w.u8(0),
            Some(units) => {
                w.u8(1);
                w.var(units.len() as u64);
                for (seq, ops) in units {
                    w.var(*seq);
                    w.put(ops);
                }
            }
        }
        put_hashes(w, &self.missing);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let seq = r.var()?;
        let to = Revision(get_hash(r)?);
        let ops = match r.u8()? {
            0 => None,
            1 => {
                let n = r.count(2)?;
                let mut units = Vec::with_capacity(n);
                for _ in 0..n {
                    let at = r.var()?;
                    let unit: Vec<DocOp> = r.get()?;
                    units.push((at, unit));
                }
                Some(units)
            }
            tag => return Err(DecodeError::Tag { what: "ops", tag }),
        };
        Ok(Update {
            seq,
            to,
            ops,
            missing: get_hashes(r)?,
        })
    }
}

/// What a peer asks the host, on the reliable stream.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// Opens a session, redeeming an invitation first when it brings one; `held` is the
    /// revision of the projection the peer already has, from an earlier session.
    Join {
        token: Option<Hash>,
        held: Option<(u64, Revision)>,
        interest: Interest,
        schema: u32,
        terms: Terms,
    },
    /// Asks what joining would cost now, redeeming nothing (stage 011): answered with a
    /// [`Description`] for a principal the policy admits or `token` would admit.
    Preflight {
        token: Option<Hash>,
        held: Option<(u64, Revision)>,
        schema: u32,
    },
    /// Brings the session from `held` to the current revision.
    Sync {
        session: Pid,
        held: Option<(u64, Revision)>,
    },
    /// The bytes of chunks the host offered this session.
    Fetch { session: Pid, hashes: Vec<Hash> },
    /// An edit of the document, read at log position `seen`.
    Edit {
        session: Pid,
        request: Text,
        seen: u64,
        ops: Vec<DocOp>,
    },
    /// Ends the session.
    Leave { session: Pid },
}

fn put_token(w: &mut Writer<'_>, token: &Option<Hash>) {
    match token {
        None => w.u8(0),
        Some(t) => {
            w.u8(1);
            put_hash(w, t);
        }
    }
}

fn get_token(r: &mut Reader<'_>) -> Decoded<Option<Hash>> {
    match r.u8()? {
        0 => Ok(None),
        1 => Ok(Some(get_hash(r)?)),
        tag => Err(DecodeError::Tag { what: "token", tag }),
    }
}

impl Codec for Ask {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Ask::Join {
                token,
                held,
                interest,
                schema,
                terms,
            } => {
                w.u8(1);
                put_token(w, token);
                put_held(w, held);
                interest.put(w);
                w.var(u64::from(*schema));
                terms.put(w);
            }
            Ask::Preflight {
                token,
                held,
                schema,
            } => {
                w.u8(6);
                put_token(w, token);
                put_held(w, held);
                w.var(u64::from(*schema));
            }
            Ask::Sync { session, held } => {
                w.u8(2);
                w.pid(*session);
                put_held(w, held);
            }
            Ask::Fetch { session, hashes } => {
                w.u8(3);
                w.pid(*session);
                put_hashes(w, hashes);
            }
            Ask::Edit {
                session,
                request,
                seen,
                ops,
            } => {
                w.u8(4);
                w.pid(*session);
                w.text(request);
                w.var(*seen);
                w.put(ops);
            }
            Ask::Leave { session } => {
                w.u8(5);
                w.pid(*session);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => {
                let token = get_token(r)?;
                let held = get_held(r)?;
                let interest = r.get()?;
                let schema = u32::try_from(r.var()?).map_err(|_| DecodeError::Length)?;
                Ask::Join {
                    token,
                    held,
                    interest,
                    schema,
                    terms: r.get()?,
                }
            }
            6 => {
                let token = get_token(r)?;
                let held = get_held(r)?;
                Ask::Preflight {
                    token,
                    held,
                    schema: u32::try_from(r.var()?).map_err(|_| DecodeError::Length)?,
                }
            }
            2 => {
                let session = r.pid()?;
                Ask::Sync {
                    session,
                    held: get_held(r)?,
                }
            }
            3 => {
                let session = r.pid()?;
                Ask::Fetch {
                    session,
                    hashes: get_hashes(r)?,
                }
            }
            4 => {
                let session = r.pid()?;
                let request = r.text()?;
                let seen = r.var()?;
                Ask::Edit {
                    session,
                    request,
                    seen,
                    ops: r.get()?,
                }
            }
            5 => Ask::Leave { session: r.pid()? },
            tag => return Err(DecodeError::Tag { what: "ask", tag }),
        })
    }
}

/// What the host answers, or pushes, on the reliable stream.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// A session opened, with what brings the peer to its projection.
    Welcome {
        session: Pid,
        role: Role,
        epoch: u64,
        update: Update,
    },
    /// What brings the peer to the projection's current revision.
    Update(Update),
    /// Chunks asked for, each with its hash.
    Chunks(Vec<(Hash, Vec<u8>)>),
    /// An edit was accepted at log position `seq`; `replayed`: it had been accepted before
    /// (its first receipt was lost) and nothing was applied now.
    Receipt {
        request: Text,
        seq: u64,
        replayed: bool,
    },
    /// The session ended.
    Left,
    Refused(Refused),
    /// What joining would cost now (stage 011).
    Described(Description),
}

impl Codec for Answer {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Answer::Welcome {
                session,
                role,
                epoch,
                update,
            } => {
                w.u8(1);
                w.pid(*session);
                role.put(w);
                w.var(*epoch);
                update.put(w);
            }
            Answer::Update(update) => {
                w.u8(2);
                update.put(w);
            }
            Answer::Chunks(blobs) => {
                w.u8(3);
                w.var(blobs.len() as u64);
                for (hash, bytes) in blobs {
                    put_hash(w, hash);
                    w.bytes(bytes);
                }
            }
            Answer::Receipt {
                request,
                seq,
                replayed,
            } => {
                w.u8(4);
                w.text(request);
                w.var(*seq);
                w.bool(*replayed);
            }
            Answer::Left => w.u8(5),
            Answer::Refused(why) => {
                w.u8(6);
                why.put(w);
            }
            Answer::Described(description) => {
                w.u8(7);
                description.put(w);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => {
                let session = r.pid()?;
                let role = r.get()?;
                let epoch = r.var()?;
                Answer::Welcome {
                    session,
                    role,
                    epoch,
                    update: r.get()?,
                }
            }
            2 => Answer::Update(r.get()?),
            3 => {
                let n = r.count(33)?;
                let mut blobs = Vec::with_capacity(n);
                for _ in 0..n {
                    let hash = get_hash(r)?;
                    blobs.push((hash, r.bytes()?.to_vec()));
                }
                Answer::Chunks(blobs)
            }
            4 => {
                let request = r.text()?;
                let seq = r.var()?;
                Answer::Receipt {
                    request,
                    seq,
                    replayed: r.bool()?,
                }
            }
            5 => Answer::Left,
            6 => Answer::Refused(r.get()?),
            7 => Answer::Described(r.get()?),
            tag => {
                return Err(DecodeError::Tag {
                    what: "answer",
                    tag,
                });
            }
        })
    }
}
