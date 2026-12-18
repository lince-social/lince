//! Delegated edits (stage 012; D02.7, D02.8; tasks 02.T09, 02.T10): an Agent, such as a Fiote
//! Actor, edits a model document under a named delegator's grant, through the same operations,
//! validation and receipts as the native controls.
//!
//! A [`Delegation`] names who grants it (the delegator), the Actor that executes under it (with
//! the actor id every edit it makes carries), the source revision and log position it was
//! granted at, a budget of edits and a scope: the placements it may touch, and every placement
//! posed in their frames. A placement the Actor creates joins the scope.
//!
//! **One command path.** The native controls and the Actor see the same [`Offer`] (readable
//! targets, the [`Available`] operations on them and the receipts they may read), computed by
//! one function, the Actor's limited to its scope and its own receipts. Both submit an
//! [`Operation`] through one private command: it checks the operation is available to that
//! client, plans its ops, and submits them as one [`Edit`] through the store's field-level
//! acceptance ([`ModelStore::accept_guarded`]). Neither a model's answer nor a name grants
//! anything: only the delegation does, checked again when the answer arrives.
//!
//! **Asking and answering.** [`Desk::ask`] captures a request: its id, the delegation and the
//! offer it was made from (the revision and log position the Actor reads at). The provider
//! answers later, or never; the native controls keep working meanwhile, since nothing waits on
//! the provider. [`Desk::answer`] applies the answer only if the request is still the current
//! one of a delegation that is not revoked and has edits left, the target is still in scope, and
//! nothing the operation reads changed since the Actor read it; otherwise the document is
//! unchanged and the answer is refused with why ([`Refused`]). A newer request supersedes an
//! older one; a cancelled one stays cancelled. A retry of an answered request returns its
//! receipt and writes nothing.
//!
//! **Undo** (D02.8) is an operation like the others: the guarded inverse of a recorded edit,
//! applied as a new edit, refused when something it would undo was written since. Native and
//! delegated edits share one history, so one undo order exists, and the operator can undo what
//! the Actor did.
//!
//! The delegations and the history of done edits are saved beside the store ([`Desk::save`],
//! [`Desk::open`]), so identities, revocations and undo outlast a restart; the receipts are the
//! store's own. A request still waiting when the process ends is gone: its late answer is
//! refused as expired.
//!
//! **Furnishing** (stage 041; 07.T08): a delegation may cover a room ([`Desk::furnish`]): its
//! Actor then sees the supplied [`Asset`]s it may place and places them in the room's frame,
//! inside its box, with [`Operation::Place`], the operation the native controls place with. A
//! request may carry a brief of what is asked, and [`Desk::queue`] captures requests that wait
//! side by side instead of superseding each other (D02.7: commands queue; none is refused
//! because another is running), each with its own offer, context and receipt.
//!
//! Nothing here contacts a model provider. A provider is an [`Actor`]; tests use [`Scripted`].

use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use lince_scene::doc::{
    self, Coordinate, DefinitionKind, DocOp, MAX_DEPTH, Occurrence, Placement, Pose,
};
use lince_scene::ids::{DocumentId, ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::accept::{Guard, reads_of};
use super::chunks::Chunks;
use super::codec::{Edit, get_hash, put_hash};
use super::context::{Refused as ContextRefused, Request, Served, Session};
use super::query::Server;
use super::store::{ModelStore, Receipt, Refusal};
use super::tree::Revision;
use crate::codec::{Codec, Decoded, Reader, Writer};
use crate::frame;
use crate::storage::Storage;

/// The most edits one delegation grants.
pub const MAX_BUDGET: u32 = 64;
/// The most placements a delegation's scope names.
pub const MAX_SCOPE: usize = 256;
/// The most delegations a desk keeps.
pub const MAX_DELEGATIONS: usize = 16;
/// The done edits a desk keeps for undo, newest last.
pub const KEEP_DONE: usize = 64;
/// The longest name of a delegator or an Actor, in bytes.
pub const MAX_NAME: usize = 128;
/// The largest desk file read back.
pub const MAX_DESK_BYTES: usize = 4 << 20;
/// Retired requests remembered, so a late answer says why it no longer applies.
const KEEP_RETIRED: usize = 64;

/// The requests that wait side by side for one delegation ([`Desk::queue`]).
pub const MAX_WAITING: usize = 8;
/// The longest brief of a request, in bytes.
pub const MAX_BRIEF: usize = 512;

const MAGIC: [u8; 8] = *b"LINCEDLG";
/// Format 2 adds the rooms of furnishing delegations; a format 1 file has none.
const FORMAT: u8 = 2;
const FORMAT_1: u8 = 1;

pub mod design;
pub mod room;

pub use room::{Furnishing, Room, RoomFixture, furnished_room};

/// A grant to an Actor to edit part of a document.
#[derive(Clone, Debug, PartialEq)]
pub struct Delegation {
    pub id: Text,
    /// Who grants it.
    pub delegator: Text,
    /// The Actor that executes under it ("Fiote").
    pub agent: Text,
    /// The actor id every edit under it carries.
    pub actor: Pid,
    /// The revision and log position it was granted at.
    pub source: Revision,
    pub seen: u64,
    /// The placements it may touch, with every placement posed in their frames.
    pub scope: Vec<SlotId>,
    /// Edits granted, and edits made.
    pub budget: u32,
    pub used: u32,
    pub revoked: bool,
}

impl Delegation {
    /// Edits left.
    pub fn left(&self) -> u32 {
        self.budget.saturating_sub(self.used)
    }

    /// Whether `slot` is a placement of `doc` in scope: named by the scope, or posed (through
    /// its frame parents) in the frame of one that is.
    pub fn covers(&self, doc: &doc::Document, slot: SlotId) -> bool {
        if !doc.placements.contains_key(&slot) {
            return false;
        }
        let mut at = Some(slot);
        for _ in 0..=MAX_DEPTH {
            let Some(s) = at else { return false };
            if self.scope.contains(&s) {
                return true;
            }
            at = doc.placements.get(&s).and_then(|p| p.parent);
        }
        false
    }
}

impl Codec for Delegation {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.id);
        w.text(&self.delegator);
        w.text(&self.agent);
        w.pid(self.actor);
        put_hash(w, &self.source.0);
        w.var(self.seen);
        w.put(&self.scope);
        w.u32(self.budget);
        w.u32(self.used);
        w.bool(self.revoked);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Delegation {
            id: r.text()?,
            delegator: r.text()?,
            agent: r.text()?,
            actor: r.pid()?,
            source: Revision(get_hash(r)?),
            seen: r.var()?,
            scope: r.get()?,
            budget: r.u32()?,
            used: r.u32()?,
            revoked: r.bool()?,
        })
    }
}

/// What a client asks of the document.
#[derive(Clone, Debug, PartialEq)]
pub enum Operation {
    /// A new placement of `source`'s definition, in `source`'s frame parent, standing at `at`.
    PlaceCopy { source: SlotId, at: [Coordinate; 3] },
    /// The placement `target` moved to `to`, in its frame parent's frame.
    Move { target: SlotId, to: [Coordinate; 3] },
    /// The recorded edit `request` undone, as a new edit.
    Undo { request: Text },
    /// A new placement of the definition `asset`, in the frame of `parent` (the root's when
    /// `None`), standing at `at` (stage 041).
    Place {
        asset: RevisionId,
        parent: Option<SlotId>,
        at: [Coordinate; 3],
    },
}

impl Operation {
    // Hash the submitted intent before generating IDs or resolving an inverse. The receipt's
    // edit digest alone cannot tell which source a copy was made from.
    fn fingerprint(&self) -> Text {
        let mut bytes = b"desk/1".to_vec();
        let mut w = Writer { buf: &mut bytes };
        match self {
            Self::Move { target, to } => {
                w.u8(1);
                w.put(target);
                for c in to {
                    w.put(c);
                }
            }
            Self::PlaceCopy { source, at } => {
                w.u8(2);
                w.put(source);
                for c in at {
                    w.put(c);
                }
            }
            Self::Place { asset, parent, at } => {
                w.u8(3);
                w.put(asset);
                w.put(parent);
                for c in at {
                    w.put(c);
                }
            }
            Self::Undo { request } => {
                w.u8(4);
                w.text(request);
            }
        }
        Text::from(format!("desk/1/{}", blake3::hash(&bytes)))
    }

    fn matches_receipt(&self, done: &Done) -> bool {
        if let Some(detail) = &done.receipt.detail {
            return detail == &self.fingerprint();
        }
        // Legacy logs predate intent fingerprints. Preserve read-only retries
        // when every argument can still be recovered from their operation.
        // The source of PlaceCopy was never encoded in the resulting Place.
        match (self, done.ops.as_slice()) {
            (
                Self::Move { target, to },
                [
                    DocOp::Move {
                        slot,
                        from,
                        to: applied,
                    },
                ],
            ) => done.undoes.is_none() && slot == target && from.moved_to(*to) == *applied,
            (Self::Undo { request }, _) => done.undoes.as_ref() == Some(request),
            _ => false,
        }
    }

    /// The placement it names, if it names one: for a new placement, the frame it goes in.
    pub fn target(&self) -> Option<SlotId> {
        match self {
            Operation::PlaceCopy { source, .. } => Some(*source),
            Operation::Move { target, .. } => Some(*target),
            Operation::Undo { .. } => None,
            Operation::Place { parent, .. } => *parent,
        }
    }
}

/// An operation a client may submit now, without its inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Available {
    PlaceCopy {
        source: SlotId,
    },
    Move {
        target: SlotId,
    },
    Undo {
        request: Text,
    },
    Place {
        asset: RevisionId,
        parent: Option<SlotId>,
    },
}

impl Available {
    /// The kind and target of `operation`.
    pub fn of(operation: &Operation) -> Available {
        match operation {
            Operation::PlaceCopy { source, .. } => Available::PlaceCopy { source: *source },
            Operation::Move { target, .. } => Available::Move { target: *target },
            Operation::Undo { request } => Available::Undo {
                request: request.clone(),
            },
            Operation::Place { asset, parent, .. } => Available::Place {
                asset: *asset,
                parent: *parent,
            },
        }
    }
}

/// A placement a client may read, with what identifies it.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub slot: SlotId,
    /// The object its definition is a revision of, and the definition's name.
    pub object: ObjectId,
    pub name: Text,
    pub parent: Option<SlotId>,
    /// Where it stands in its parent's frame, in metres.
    pub metres: [f64; 3],
}

/// A definition a client may place: a supplied asset (stage 041).
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub key: RevisionId,
    /// The object it is a revision of, its name, and the document that supplies it (`None`:
    /// this document).
    pub object: ObjectId,
    pub name: Text,
    pub source: Option<DocumentId>,
}

/// An edit made through the command path, as both clients read its result.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    /// The store's receipt: request, actor, log position, revision.
    pub receipt: Receipt,
    /// The delegation it was made under; `None`: the local operator.
    pub delegation: Option<Text>,
    /// Placements it created and changed.
    pub created: Vec<SlotId>,
    pub changed: Vec<SlotId>,
    /// The ops it applied: their inverses undo it.
    pub ops: Vec<DocOp>,
    /// The request that undid it, once one did.
    pub undone_by: Option<Text>,
    /// The request it undoes, when it is an undo.
    pub undoes: Option<Text>,
    /// Microseconds from submitting to the durable receipt: the native commit, metered apart
    /// from any provider.
    pub commit_us: u64,
}

impl Codec for Done {
    fn put(&self, w: &mut Writer<'_>) {
        self.receipt.put(w);
        w.put(&self.delegation);
        w.put(&self.created);
        w.put(&self.changed);
        w.put(&self.ops);
        w.put(&self.undone_by);
        w.put(&self.undoes);
        w.var(self.commit_us);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Done {
            receipt: r.get()?,
            delegation: r.get()?,
            created: r.get()?,
            changed: r.get()?,
            ops: r.get()?,
            undone_by: r.get()?,
            undoes: r.get()?,
            commit_us: r.var()?,
        })
    }
}

/// What a client sees of the document: the same for the native controls and an Actor, the
/// Actor's limited to its delegation.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// The revision and log position it was read at.
    pub revision: Revision,
    pub seen: u64,
    pub targets: Vec<Target>,
    pub available: Vec<Available>,
    /// The done edits the client may read, oldest first.
    pub receipts: Vec<Done>,
    /// The definitions the client may place, in the order granted (stage 041).
    pub assets: Vec<Asset>,
}

/// A request captured for an Actor: what it is asked from, under which delegation.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    /// The request id its answer is submitted under.
    pub request: Text,
    pub delegation: Text,
    pub delegator: Text,
    pub agent: Text,
    pub actor: Pid,
    pub source: Revision,
    pub offer: Offer,
    /// The context of the selection the Actor is asked about, read under the delegator's grant
    /// (stage 017; [`Desk::ask_in_context`]); `None` when it is asked without one.
    pub context: Option<Served>,
    /// What is asked, in words (stage 041; [`Desk::queue`]); `None`: the offer alone.
    pub brief: Option<Text>,
}

/// The context a request is asked with (stage 017): read through `session`, which serves the
/// delegator, under the delegator's grant on `server`, of `selection`, in at most `cap` bytes.
pub struct Reading<'a> {
    pub server: &'a Server,
    pub session: &'a mut Session,
    pub selection: &'a [Occurrence],
    pub cap: usize,
}

/// A model provider: given a captured request, an operation from its offer, or why it gives
/// none.
pub trait Actor {
    fn answer(&mut self, ask: &Ask) -> Result<Operation, Text>;
}

/// An Actor that answers by a script: tests and the laboratory use it, never a real provider.
pub struct Scripted<F>(pub F);

impl<F: FnMut(&Ask) -> Result<Operation, Text>> Actor for Scripted<F> {
    fn answer(&mut self, ask: &Ask) -> Result<Operation, Text> {
        (self.0)(ask)
    }
}

/// A delegated edit and the time its provider took, metered apart from the native commit.
#[derive(Clone, Debug, PartialEq)]
pub struct Delegated {
    pub done: Done,
    pub provider: Duration,
}

/// Why a request was retired before its answer came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Retired {
    Superseded,
    Cancelled,
    Revoked,
}

/// Why an operation or an answer was not applied. The document is unchanged.
#[derive(Debug)]
pub enum Refused {
    /// The request to delegate was malformed.
    Invalid(&'static str),
    /// No such delegation.
    NoDelegation,
    /// The delegation was revoked.
    Revoked,
    /// The delegation's edits are used up.
    Spent,
    /// A newer request of the same delegation superseded it.
    Superseded,
    /// The request was cancelled.
    Cancelled,
    /// The request is not open: answered and refused already, or lost with a restart.
    Expired,
    /// The target is outside the delegation's scope.
    OutOfScope(SlotId),
    /// The operation is not available on the document as it is.
    Unavailable,
    /// No model provider is connected.
    NoProvider,
    /// The provider gave no operation.
    Provider(Text),
    /// The store refused the edit: a field it read changed, or the disk failed.
    Store(Refusal),
    /// The selection's context could not be given.
    Context(ContextRefused),
    /// The position is outside the room the delegation furnishes (stage 041).
    OutsideRoom,
    /// The delegation has as many requests waiting as it may (stage 041).
    Busy,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Invalid(why) => f.write_str(why),
            Refused::NoDelegation => f.write_str("no such delegation"),
            Refused::Revoked => f.write_str("the delegation was revoked"),
            Refused::Spent => f.write_str("the delegation's edits are used up"),
            Refused::Superseded => f.write_str("a newer request superseded it"),
            Refused::Cancelled => f.write_str("the request was cancelled"),
            Refused::Expired => f.write_str("the request is no longer open"),
            Refused::OutOfScope(_) => f.write_str("the target is outside the delegation's scope"),
            Refused::Unavailable => {
                f.write_str("the operation is not available on the document as it is")
            }
            Refused::NoProvider => f.write_str("no model provider is connected"),
            Refused::Provider(why) => write!(f, "the provider gave no operation: {why}"),
            Refused::Store(refusal) => fmt::Display::fmt(refusal, f),
            Refused::Context(why) => write!(f, "no context could be given: {why}"),
            Refused::OutsideRoom => f.write_str("the position is outside the room it furnishes"),
            Refused::Busy => write!(f, "{MAX_WAITING} requests already wait for the delegation"),
        }
    }
}

impl std::error::Error for Refused {}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME && !name.chars().any(char::is_control)
}

fn new_request() -> Text {
    Text::from(format!("request-{}", Pid::generate().ulid()))
}

/// Whether the inverse of `done` would still apply: nothing it wrote was written since.
fn undoable<S: Storage, C: Chunks>(store: &ModelStore<S, C>, done: &Done) -> bool {
    let guard = Guard {
        reads: reads_of(&doc::inverses(&done.ops), done.receipt.seq),
        revision: None,
    };
    store.check(&guard).is_ok()
}

/// Whether a definition of this kind is placed as furniture: a part or a device.
fn placeable(kind: &DefinitionKind) -> bool {
    matches!(kind, DefinitionKind::Part | DefinitionKind::Device { .. })
}

/// The context of `reading`'s selection for the Actor of `d`, under its delegator's grant:
/// selected occurrences outside the scope are counted as unavailable; a delta from the
/// session's last revision when one applies.
fn read_context(
    doc: &doc::Document,
    d: &Delegation,
    reading: Reading<'_>,
) -> Result<Served, Refused> {
    let Reading {
        server,
        session,
        selection,
        cap,
    } = reading;
    if session.principal() != &*d.delegator {
        return Err(Refused::Invalid(
            "a delegated Actor reads its context under its delegator's grant",
        ));
    }
    let scoped: Vec<Occurrence> = selection
        .iter()
        .filter(|o| d.covers(doc, o.placement))
        .cloned()
        .collect();
    let outside = u64::try_from(selection.len().saturating_sub(scoped.len())).unwrap_or(u64::MAX);
    let since = session.latest();
    session
        .serve(
            server,
            doc,
            &Request {
                selection: &scoped,
                outside,
                cap,
                since,
            },
        )
        .map_err(Refused::Context)
}

/// The delegations of one document, the requests waiting for their Actors and the history of
/// edits made through the command path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Desk {
    delegations: Vec<Delegation>,
    history: Vec<Done>,
    pending: Vec<Ask>,
    retired: VecDeque<(Text, Retired)>,
    /// The rooms furnishing delegations cover (stage 041).
    rooms: Vec<Furnishing>,
}

impl Desk {
    /// Every delegation, oldest first.
    pub fn delegations(&self) -> &[Delegation] {
        &self.delegations
    }

    /// The delegation `id`.
    pub fn delegation(&self, id: &str) -> Option<&Delegation> {
        self.delegations.iter().find(|d| &*d.id == id)
    }

    /// The delegation whose edits carry `actor`.
    pub fn by_actor(&self, actor: Pid) -> Option<&Delegation> {
        self.delegations.iter().find(|d| d.actor == actor)
    }

    /// The edits made through the command path, oldest first.
    pub fn history(&self) -> &[Done] {
        &self.history
    }

    /// The requests waiting for an answer: one a delegation from [`Desk::ask`], up to
    /// [`MAX_WAITING`] from [`Desk::queue`].
    pub fn pending(&self) -> &[Ask] {
        &self.pending
    }

    /// The rooms furnishing delegations cover, oldest first.
    pub fn rooms(&self) -> &[Furnishing] {
        &self.rooms
    }

    /// The room delegation `id` furnishes, if it furnishes one.
    pub fn room_of(&self, id: &str) -> Option<&Room> {
        self.rooms
            .iter()
            .find(|f| &*f.delegation == id)
            .map(|f| &f.room)
    }

    /// Grants `agent` up to `budget` edits furnishing `room`, in `delegator`'s name (stage
    /// 041): a delegation whose scope is the room's frame, whose Actor may place the room's
    /// assets in it and copy and move what stands in it, inside its box, and never edit the
    /// room's own placement.
    pub fn furnish<S: Storage, C: Chunks>(
        &mut self,
        store: &ModelStore<S, C>,
        delegator: &str,
        agent: &str,
        room: Room,
        budget: u32,
    ) -> Result<Delegation, Refused> {
        let doc = store.document();
        if !room.valid() {
            return Err(Refused::Invalid("a room's box is finite and not empty"));
        }
        let permitted =
            |key: &RevisionId| doc.definitions.get(key).is_some_and(|d| placeable(&d.kind));
        if room.assets.is_empty()
            || room.assets.len() > room::MAX_ASSETS
            || !room.assets.iter().all(permitted)
            || room
                .assets
                .iter()
                .enumerate()
                .any(|(i, a)| room.assets[..i].contains(a))
        {
            return Err(Refused::Invalid(
                "a room permits 1 to 32 distinct part definitions of the document",
            ));
        }
        let delegation = self.delegate(store, delegator, agent, vec![room.frame], budget)?;
        self.rooms.push(Furnishing {
            delegation: delegation.id.clone(),
            room,
        });
        Ok(delegation)
    }

    /// Grants `agent` up to `budget` edits of the placements `scope` (and those posed in their
    /// frames), from the store's current revision, in `delegator`'s name.
    pub fn delegate<S: Storage, C: Chunks>(
        &mut self,
        store: &ModelStore<S, C>,
        delegator: &str,
        agent: &str,
        scope: Vec<SlotId>,
        budget: u32,
    ) -> Result<Delegation, Refused> {
        if !valid_name(delegator) || !valid_name(agent) {
            return Err(Refused::Invalid(
                "a delegator and an Actor are named in 1 to 128 bytes of plain text",
            ));
        }
        if budget == 0 || budget > MAX_BUDGET {
            return Err(Refused::Invalid("a delegation grants 1 to 64 edits"));
        }
        let doc = store.document();
        if scope.is_empty()
            || scope.len() > MAX_SCOPE
            || scope.iter().any(|s| !doc.placements.contains_key(s))
        {
            return Err(Refused::Invalid(
                "a delegation's scope names 1 to 256 placements of the document",
            ));
        }
        if self.delegations.len() >= MAX_DELEGATIONS {
            return Err(Refused::Invalid("a document keeps at most 16 delegations"));
        }
        let delegation = Delegation {
            id: Text::from(format!("delegation-{}", Pid::generate().ulid())),
            delegator: Text::from(delegator),
            agent: Text::from(agent),
            actor: Pid::generate(),
            source: store.revision(),
            seen: store.seen(),
            scope,
            budget,
            used: 0,
            revoked: false,
        };
        self.delegations.push(delegation.clone());
        Ok(delegation)
    }

    /// Revokes the delegation `id`: its waiting request is retired, and no answer under it
    /// applies from now on.
    pub fn revoke(&mut self, id: &str) -> Result<(), Refused> {
        let delegation = self
            .delegations
            .iter_mut()
            .find(|d| &*d.id == id)
            .ok_or(Refused::NoDelegation)?;
        delegation.revoked = true;
        let gone: Vec<Text> = self
            .pending
            .iter()
            .filter(|a| &*a.delegation == id)
            .map(|a| a.request.clone())
            .collect();
        self.pending.retain(|a| &*a.delegation != id);
        for request in gone {
            self.retire(request, Retired::Revoked);
        }
        Ok(())
    }

    fn retire(&mut self, request: Text, why: Retired) {
        self.retired.push_back((request, why));
        while self.retired.len() > KEEP_RETIRED {
            self.retired.pop_front();
        }
    }

    /// What a client sees: the native controls (`delegation` `None`) or the Actor of a
    /// delegation that is not revoked.
    pub fn inspect<S: Storage, C: Chunks>(
        &self,
        store: &ModelStore<S, C>,
        delegation: Option<&str>,
    ) -> Result<Offer, Refused> {
        let scope = match delegation {
            None => None,
            Some(id) => {
                let d = self.delegation(id).ok_or(Refused::NoDelegation)?;
                if d.revoked {
                    return Err(Refused::Revoked);
                }
                Some(d)
            }
        };
        Ok(self.offer(store, scope))
    }

    /// The one computation of what a client sees and may do.
    fn offer<S: Storage, C: Chunks>(
        &self,
        store: &ModelStore<S, C>,
        scope: Option<&Delegation>,
    ) -> Offer {
        let doc = store.document();
        let mut targets = Vec::new();
        let mut available = Vec::new();
        // The rooms the client furnishes: every room for the native controls, its own for an
        // Actor. Their frames are readable to an Actor and not editable by it.
        let rooms: Vec<&Room> = self
            .rooms
            .iter()
            .filter(|f| scope.is_none_or(|d| f.delegation == d.id))
            .map(|f| &f.room)
            .filter(|r| doc.placements.contains_key(&r.frame))
            .collect();
        for (slot, placement) in &doc.placements {
            if scope.is_some_and(|d| !d.covers(doc, *slot)) {
                continue;
            }
            let Some(definition) = doc.definitions.get(&placement.definition) else {
                continue;
            };
            targets.push(Target {
                slot: *slot,
                object: definition.part,
                name: definition.name.clone(),
                parent: placement.parent,
                metres: placement.pose.metres(),
            });
            if scope.is_some() && rooms.iter().any(|r| r.frame == *slot) {
                continue;
            }
            available.push(Available::PlaceCopy { source: *slot });
            available.push(Available::Move { target: *slot });
        }
        // New placements: an Actor places its room's assets in its room; the native controls
        // place any part definition in any furnished room.
        let mut assets: Vec<Asset> = Vec::new();
        let mut frames: Vec<SlotId> = Vec::new();
        for room in &rooms {
            if frames.contains(&room.frame) {
                continue;
            }
            frames.push(room.frame);
            let keys: Vec<RevisionId> = match scope {
                Some(_) => room.assets.clone(),
                None => doc
                    .definitions
                    .iter()
                    .filter(|(_, d)| placeable(&d.kind))
                    .map(|(key, _)| *key)
                    .collect(),
            };
            for key in keys {
                let Some(definition) = doc.definitions.get(&key) else {
                    continue;
                };
                available.push(Available::Place {
                    asset: key,
                    parent: Some(room.frame),
                });
                if !assets.iter().any(|a| a.key == key) {
                    assets.push(Asset {
                        key,
                        object: definition.part,
                        name: definition.name.clone(),
                        source: definition.source,
                    });
                }
            }
        }
        let mut receipts = Vec::new();
        for done in &self.history {
            let readable = match scope {
                None => true,
                Some(d) => done.delegation.as_ref() == Some(&d.id),
            };
            if !readable {
                continue;
            }
            if done.undone_by.is_none() && undoable(store, done) {
                available.push(Available::Undo {
                    request: done.receipt.request.clone(),
                });
            }
            receipts.push(done.clone());
        }
        Offer {
            revision: store.revision(),
            seen: store.seen(),
            targets,
            available,
            receipts,
            assets,
        }
    }

    /// Correlate a newly captured request with the host's stable delivery key.
    /// This only changes the pending request identity. A retry must use
    /// `answer` with the existing key and exactly the original operation.
    pub fn bind_delivery<S: Storage, C: Chunks>(
        &mut self,
        store: &ModelStore<S, C>,
        request: &str,
        key: &str,
    ) -> Result<(), Refused> {
        if !valid_name(key) || !key.starts_with("geist-")
            || store.receipt(key).is_some()
            || self.pending.iter().any(|p| p.request.as_ref() == key)
            || self.history.iter().any(|h| h.receipt.request.as_ref() == key)
            || self.retired.iter().any(|(r,_)| r.as_ref() == key)
        {
            return Err(Refused::Invalid("delivery key is invalid or already assigned"));
        }
        let ask = self.pending.iter_mut()
            .find(|p| p.request.as_ref() == request).ok_or(Refused::Expired)?;
        if ask.request.starts_with("geist-") {
            return Err(Refused::Invalid("delivery already has a stable key"));
        }
        ask.request = key.into();
        Ok(())
    }

    /// The native controls submit `operation` as the local operator, reading the document as it
    /// is now.
    pub fn native<S: Storage, C: Chunks>(
        &mut self,
        store: &mut ModelStore<S, C>,
        operation: &Operation,
    ) -> Result<Done, Refused> {
        let seen = store.seen();
        self.command(store, None, new_request(), operation, seen)
    }

    /// Captures a request for the Actor of delegation `id`, from the document as it is now. An
    /// earlier request of the same delegation still waiting is superseded.
    pub fn ask<S: Storage, C: Chunks>(
        &mut self,
        store: &ModelStore<S, C>,
        id: &str,
    ) -> Result<Ask, Refused> {
        self.capture(store, id, None, None, true)
    }

    /// Captures a request as [`Desk::ask`] does, carrying Fiote's context of `selection`
    /// (stage 017): read through `session`, which serves the delegator, under the delegator's
    /// grant on `server`, at most `cap` bytes. Selected occurrences outside the delegation's scope
    /// are left out and counted as unavailable, never told apart from denied ones; when the
    /// session served a context before, the request carries a delta from it if one applies.
    pub fn ask_in_context<S: Storage, C: Chunks>(
        &mut self,
        store: &ModelStore<S, C>,
        id: &str,
        server: &Server,
        session: &mut Session,
        selection: &[Occurrence],
        cap: usize,
    ) -> Result<Ask, Refused> {
        let reading = Reading {
            server,
            session,
            selection,
            cap,
        };
        self.capture(store, id, None, Some(reading), true)
    }

    /// Captures a request for the Actor of delegation `id` asking for `brief`, from the
    /// document as it is now, with the context of `reading` when one is given (stage 041). It
    /// waits beside the delegation's other requests instead of superseding them, each with its
    /// own offer, context and receipt, up to [`MAX_WAITING`]; each is answered or cancelled on
    /// its own.
    pub fn queue<S: Storage, C: Chunks>(
        &mut self,
        store: &ModelStore<S, C>,
        id: &str,
        brief: &str,
        reading: Option<Reading<'_>>,
    ) -> Result<Ask, Refused> {
        if brief.is_empty() || brief.len() > MAX_BRIEF || brief.chars().any(char::is_control) {
            return Err(Refused::Invalid("a brief is 1 to 512 bytes of plain text"));
        }
        self.capture(store, id, Some(Text::from(brief)), reading, false)
    }

    /// The one capture of a request: checks the delegation stands, reads the context if one is
    /// asked for, and keeps the request waiting, superseding the delegation's others or beside
    /// them.
    fn capture<S: Storage, C: Chunks>(
        &mut self,
        store: &ModelStore<S, C>,
        id: &str,
        brief: Option<Text>,
        reading: Option<Reading<'_>>,
        supersede: bool,
    ) -> Result<Ask, Refused> {
        let d = self.delegation(id).ok_or(Refused::NoDelegation)?;
        if d.revoked {
            return Err(Refused::Revoked);
        }
        if d.left() == 0 {
            return Err(Refused::Spent);
        }
        let waiting = self.pending.iter().filter(|a| a.delegation == d.id).count();
        if !supersede && waiting >= MAX_WAITING {
            return Err(Refused::Busy);
        }
        let context = match reading {
            Some(reading) => Some(read_context(store.document(), d, reading)?),
            None => None,
        };
        let ask = Ask {
            request: new_request(),
            delegation: d.id.clone(),
            delegator: d.delegator.clone(),
            agent: d.agent.clone(),
            actor: d.actor,
            source: d.source,
            offer: self.offer(store, Some(d)),
            context,
            brief,
        };
        if supersede {
            let superseded: Vec<Text> = self
                .pending
                .iter()
                .filter(|a| a.delegation == ask.delegation)
                .map(|a| a.request.clone())
                .collect();
            self.pending.retain(|a| a.delegation != ask.delegation);
            for request in superseded {
                self.retire(request, Retired::Superseded);
            }
        }
        self.pending.push(ask.clone());
        Ok(ask)
    }

    /// Cancels the waiting request `request`: its answer will not apply.
    pub fn cancel(&mut self, request: &str) -> Result<(), Refused> {
        let at = self
            .pending
            .iter()
            .position(|a| &*a.request == request)
            .ok_or(Refused::Expired)?;
        let ask = self.pending.remove(at);
        self.retire(ask.request, Retired::Cancelled);
        Ok(())
    }

    /// Applies the Actor's answer to the waiting request `request`, when the request is still
    /// current, its delegation stands and has edits left, and the operation is available to it
    /// on the document as it is, reading what the Actor read. A retry of an answered request
    /// returns its receipt and writes nothing.
    pub fn answer<S: Storage, C: Chunks>(
        &mut self,
        store: &mut ModelStore<S, C>,
        request: &str,
        operation: &Operation,
    ) -> Result<Done, Refused> {
        if let Some(done) = self.history.iter().find(|d| &*d.receipt.request == request) {
            if done.delegation.is_none()
                || !operation.matches_receipt(done)
                || store.receipt(request) != Some(&done.receipt)
            {
                return Err(Refused::Invalid(
                    "this request was answered with another operation",
                ));
            }
            return Ok(done.clone());
        }
        let Some(at) = self.pending.iter().position(|a| &*a.request == request) else {
            return Err(match self.retired.iter().find(|(r, _)| &**r == request) {
                Some((_, Retired::Superseded)) => Refused::Superseded,
                Some((_, Retired::Cancelled)) => Refused::Cancelled,
                Some((_, Retired::Revoked)) => Refused::Revoked,
                None => Refused::Expired,
            });
        };
        let ask = self.pending.remove(at);
        let Some(i) = self.delegations.iter().position(|d| d.id == ask.delegation) else {
            return Err(Refused::NoDelegation);
        };
        if self.delegations[i].revoked {
            self.retire(ask.request, Retired::Revoked);
            return Err(Refused::Revoked);
        }
        if self.delegations[i].left() == 0 {
            return Err(Refused::Spent);
        }
        self.command(
            store,
            Some((i, &ask.offer)),
            ask.request,
            operation,
            ask.offer.seen,
        )
    }

    /// Asks the Actor of delegation `id` through `provider` and applies its answer at once;
    /// with no provider nothing is asked and nothing waits.
    pub fn delegate_with<S: Storage, C: Chunks>(
        &mut self,
        store: &mut ModelStore<S, C>,
        id: &str,
        provider: Option<&mut dyn Actor>,
    ) -> Result<Delegated, Refused> {
        let Some(provider) = provider else {
            return Err(Refused::NoProvider);
        };
        let ask = self.ask(&*store, id)?;
        let started = Instant::now();
        let answer = provider.answer(&ask);
        let took = started.elapsed();
        match answer {
            Ok(operation) => {
                let done = self.answer(store, &ask.request, &operation)?;
                Ok(Delegated {
                    done,
                    provider: took,
                })
            }
            Err(why) => {
                let _ = self.cancel(&ask.request);
                Err(Refused::Provider(why))
            }
        }
    }

    /// The one command path: checks `operation` is available to the client (the Actor of
    /// delegation `grant`, or the local operator), plans its ops and submits them as one edit
    /// through the store's field-level acceptance, reading at log position `seen`.
    fn command<S: Storage, C: Chunks>(
        &mut self,
        store: &mut ModelStore<S, C>,
        grant: Option<(usize, &Offer)>,
        request: Text,
        operation: &Operation,
        seen: u64,
    ) -> Result<Done, Refused> {
        let agent = grant.map(|(index, _)| index);
        let scope = agent.and_then(|i| self.delegations.get(i));
        if let (Some(d), Some(slot)) = (scope, operation.target())
            && !d.covers(store.document(), slot)
        {
            return Err(Refused::OutOfScope(slot));
        }
        // An operator may have brought a new placement into scope while the Actor
        // was working. The action must have been available at both boundaries.
        let action = Available::of(operation);
        if grant.is_some_and(|(_, frozen)| !frozen.available.contains(&action))
            || !self.offer(store, scope).available.contains(&action)
        {
            return Err(Refused::Unavailable);
        }
        if let Some(d) = scope
            && !self.inside(store.document(), &d.id, operation)
        {
            return Err(Refused::OutsideRoom);
        }
        let actor = scope.map(|d| d.actor);
        let delegation = scope.map(|d| d.id.clone());
        let doc = store.document();
        let mut created = Vec::new();
        let mut changed = Vec::new();
        let mut undoes = None;
        let (edit, guard) = match operation {
            Operation::PlaceCopy { source, at } => {
                let from = doc.placements.get(source).ok_or(Refused::Unavailable)?;
                let slot = SlotId::generate();
                created.push(slot);
                let placement = Placement {
                    definition: from.definition,
                    pose: from.pose.moved_to(*at),
                    parent: from.parent,
                    record: None,
                    overrides: from.overrides.clone(),
                    behaviors: from.behaviors.clone(),
                    // A copy stands where it is put, not on the source's support.
                    mount: None,
                    unit: from.unit,
                    hidden: from.hidden.clone(),
                    support: from.support.clone(),
                    wall: from.wall.clone(),
                    // A copy stands where it is put: it holds no joint to its parent, so its
                    // shape keeps no anchor.
                    relations: Vec::new(),
                    shape: from.shape.clone().map(|s| lince_scene::doc::finish::Shape {
                        anchors: Vec::new(),
                        ..s
                    }),
                    // A copy stands where it is put: it holds no mate to another occurrence,
                    // as it holds no joint.
                    mates: Vec::new(),
                    // Cloning the design creates no physical stock: the unit fitted at the
                    // source stays where it is (stage 01).
                    installation: None,
                    harness: from.harness.clone(),
                    // Nor any history: the units that stood at the source, and their wear,
                    // belong to it.
                    service: lince_scene::doc::mount::Service::default(),
                    // A key names one placement: the copy is named by its own editor, if ever.
                    key: None,
                };
                let edit = Edit {
                    request,
                    actor,
                    ops: vec![DocOp::Place { slot, placement }],
                };
                let mut guard = Guard::of(&edit, seen);
                // The copy also reads the complete source including its
                // variable-length overrides and the absence of hidden paths.
                // A generated Place does not describe those negative reads.
                if let Some((_, offer)) = grant {
                    guard.revision = Some(offer.revision);
                }
                (edit, guard)
            }
            Operation::Move { target, to } => {
                let from = doc.placements.get(target).ok_or(Refused::Unavailable)?.pose;
                changed.push(*target);
                let edit = Edit {
                    request,
                    actor,
                    ops: vec![DocOp::Move {
                        slot: *target,
                        from,
                        to: from.moved_to(*to),
                    }],
                };
                let mut guard = Guard::of(&edit, seen);
                if grant.is_some() {
                    use lince_scene::doc::Field;
                    // A local coordinate also reads its frame and any
                    // constraints that can be installed while an actor waits.
                    let mut read = |field| guard.reads.push(super::Read { field, seen });
                    read(Field::Parent(*target));
                    read(Field::Relations(*target));
                    read(Field::Mount(*target));
                    if let Some(parent) = doc.placements[target].parent {
                        read(Field::Unit(parent));
                    }
                }
                (edit, guard)
            }
            Operation::Undo { request: undone } => {
                let done = self
                    .history
                    .iter()
                    .find(|d| &d.receipt.request == undone)
                    .ok_or(Refused::Unavailable)?;
                if let Some(d) = scope {
                    for slot in done.ops.iter().filter_map(DocOp::slot) {
                        if !d.covers(doc, slot)
                            && !(d.scope.contains(&slot) && !doc.placements.contains_key(&slot))
                        {
                            return Err(Refused::OutOfScope(slot));
                        }
                    }
                }
                undoes = Some(undone.clone());
                let ops = doc::inverses(&done.ops);
                for op in &ops {
                    match op {
                        DocOp::Place { slot, .. } => created.push(*slot),
                        other => changed.extend(other.slot()),
                    }
                }
                let edit = Edit {
                    request,
                    actor,
                    ops,
                };
                // The inverse stands while nothing it undoes was written after the edit it
                // undoes.
                let guard = Guard::of(&edit, done.receipt.seq);
                (edit, guard)
            }
            Operation::Place { asset, parent, at } => {
                if !doc.definitions.contains_key(asset) {
                    return Err(Refused::Unavailable);
                }
                let slot = SlotId::generate();
                created.push(slot);
                let mut placement = Placement::new(*asset, Pose::at(*at));
                placement.parent = *parent;
                let edit = Edit {
                    request,
                    actor,
                    ops: vec![DocOp::Place { slot, placement }],
                };
                let guard = Guard::of(&edit, seen);
                (edit, guard)
            }
        };
        let started = Instant::now();
        let accepted = store
            .accept_detailed(&edit, &guard, agent.map(|_| operation.fingerprint()))
            .map_err(Refused::Store)?;
        let commit_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let done = Done {
            receipt: accepted.receipt,
            delegation,
            created,
            changed,
            ops: edit.ops,
            undone_by: None,
            undoes,
            commit_us,
        };
        self.record(agent, done)
    }

    fn record(&mut self, agent: Option<usize>, done: Done) -> Result<Done, Refused> {
        if let Some(undone) = &done.undoes
            && let Some(d) = self
                .history
                .iter_mut()
                .find(|d| &d.receipt.request == undone)
        {
            d.undone_by = Some(done.receipt.request.clone());
        }
        if let Some(d) = agent.and_then(|i| self.delegations.get_mut(i)) {
            d.used += 1;
            for slot in &done.created {
                if d.scope.len() < MAX_SCOPE && !d.scope.contains(slot) {
                    d.scope.push(*slot);
                }
            }
        }
        self.history.push(done.clone());
        if self.history.len() > KEEP_DONE {
            let extra = self.history.len() - KEEP_DONE;
            self.history.drain(..extra);
        }
        Ok(done)
    }

    /// Whether what `operation` places or moves stands inside every room delegation `id`
    /// furnishes in the frame it goes in (stage 041); an operation outside its rooms' frames is
    /// not bounded here.
    fn inside(&self, doc: &doc::Document, id: &Text, operation: &Operation) -> bool {
        let (parent, at) = match operation {
            Operation::Place { parent, at, .. } => (*parent, at),
            Operation::PlaceCopy { source, at } => {
                (doc.placements.get(source).and_then(|p| p.parent), at)
            }
            Operation::Move { target, to } => {
                (doc.placements.get(target).and_then(|p| p.parent), to)
            }
            Operation::Undo { .. } => return true,
        };
        let Some(parent) = parent else { return true };
        self.rooms
            .iter()
            .filter(|f| &f.delegation == id && f.room.frame == parent)
            .all(|f| f.room.contains(at))
    }

    fn encode(&self) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.push(FORMAT);
        let mut w = Writer { buf: &mut bytes };
        w.put(&self.delegations);
        w.put(&self.history);
        w.put(&self.rooms);
        let crc = frame::crc32c(&[&bytes]);
        bytes.extend_from_slice(&crc.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Result<Desk, String> {
        if bytes.len() > MAX_DESK_BYTES {
            return Err("it is larger than a delegation file may be".into());
        }
        if bytes.len() < MAGIC.len() + 1 + 4 || bytes[..MAGIC.len()] != MAGIC {
            return Err("it is not a delegation file".into());
        }
        let (body, crc) = bytes.split_at(bytes.len() - 4);
        let crc = u32::from_le_bytes(crc.try_into().map_err(|_| "its checksum is cut short")?);
        if frame::crc32c(&[body]) != crc {
            return Err("its checksum does not match".into());
        }
        let format = body[MAGIC.len()];
        if format != FORMAT && format != FORMAT_1 {
            return Err(format!("its format {format} is unknown"));
        }
        let mut r = Reader::new(&body[MAGIC.len() + 1..]);
        let read = (|| -> Decoded<Desk> {
            let delegations = r.get()?;
            let history = r.get()?;
            let rooms = if format == FORMAT {
                r.get()?
            } else {
                Vec::new()
            };
            r.finish()?;
            Ok(Desk {
                delegations,
                history,
                rooms,
                ..Desk::default()
            })
        })();
        read.map_err(|e| e.to_string())
    }

    /// Writes the delegations and the history to `path` whole: a temporary file beside it,
    /// synced, then renamed over it. Waiting requests are not written.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = self.encode();
        let tmp = path.with_extension("delegations-tmp");
        {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        fs::rename(&tmp, path)?;
        if let Some(dir) = path.parent()
            && let Ok(dir) = fs::File::open(dir)
        {
            let _ = dir.sync_all();
        }
        Ok(())
    }

    /// Reads the desk saved at `path`; an empty desk when there is none.
    pub fn open(path: &Path) -> io::Result<Desk> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Desk::default()),
            Err(e) => return Err(e),
        };
        Desk::decode(&bytes).map_err(|why| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the delegations could not be read: {why}"),
            )
        })
    }
}

#[cfg(test)]
mod tests;
