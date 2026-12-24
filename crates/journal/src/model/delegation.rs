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

pub const MAX_BUDGET: u32 = 64;
pub const MAX_SCOPE: usize = 256;
pub const MAX_DELEGATIONS: usize = 16;
pub const KEEP_DONE: usize = 64;
pub const MAX_NAME: usize = 128;
pub const MAX_DESK_BYTES: usize = 4 << 20;
const KEEP_RETIRED: usize = 64;

pub const MAX_WAITING: usize = 8;
pub const MAX_BRIEF: usize = 512;

const MAGIC: [u8; 8] = *b"LINCEDLG";
const FORMAT: u8 = 2;
const FORMAT_1: u8 = 1;

pub mod design;
pub mod room;

pub use room::{Furnishing, Room, RoomFixture, furnished_room};

#[derive(Clone, Debug, PartialEq)]
pub struct Delegation {
    pub id: Text,
    pub delegator: Text,
    pub agent: Text,
    pub actor: Pid,
    pub source: Revision,
    pub seen: u64,
    pub scope: Vec<SlotId>,
    pub budget: u32,
    pub used: u32,
    pub revoked: bool,
}

impl Delegation {
    pub fn left(&self) -> u32 {
        self.budget.saturating_sub(self.used)
    }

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

#[derive(Clone, Debug, PartialEq)]
pub enum Operation {
    PlaceCopy { source: SlotId, at: [Coordinate; 3] },
    Move { target: SlotId, to: [Coordinate; 3] },
    Undo { request: Text },
    Place {
        asset: RevisionId,
        parent: Option<SlotId>,
        at: [Coordinate; 3],
    },
}

impl Operation {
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

    pub fn target(&self) -> Option<SlotId> {
        match self {
            Operation::PlaceCopy { source, .. } => Some(*source),
            Operation::Move { target, .. } => Some(*target),
            Operation::Undo { .. } => None,
            Operation::Place { parent, .. } => *parent,
        }
    }
}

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

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub slot: SlotId,
    pub object: ObjectId,
    pub name: Text,
    pub parent: Option<SlotId>,
    pub metres: [f64; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub key: RevisionId,
    pub object: ObjectId,
    pub name: Text,
    pub source: Option<DocumentId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub receipt: Receipt,
    pub delegation: Option<Text>,
    pub created: Vec<SlotId>,
    pub changed: Vec<SlotId>,
    pub ops: Vec<DocOp>,
    pub undone_by: Option<Text>,
    pub undoes: Option<Text>,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub revision: Revision,
    pub seen: u64,
    pub targets: Vec<Target>,
    pub available: Vec<Available>,
    pub receipts: Vec<Done>,
    pub assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub request: Text,
    pub delegation: Text,
    pub delegator: Text,
    pub agent: Text,
    pub actor: Pid,
    pub source: Revision,
    pub offer: Offer,
    pub context: Option<Served>,
    pub brief: Option<Text>,
}

pub struct Reading<'a> {
    pub server: &'a Server,
    pub session: &'a mut Session,
    pub selection: &'a [Occurrence],
    pub cap: usize,
}

pub trait Actor {
    fn answer(&mut self, ask: &Ask) -> Result<Operation, Text>;
}

pub struct Scripted<F>(pub F);

impl<F: FnMut(&Ask) -> Result<Operation, Text>> Actor for Scripted<F> {
    fn answer(&mut self, ask: &Ask) -> Result<Operation, Text> {
        (self.0)(ask)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Delegated {
    pub done: Done,
    pub provider: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Retired {
    Superseded,
    Cancelled,
    Revoked,
}

#[derive(Debug)]
pub enum Refused {
    Invalid(&'static str),
    NoDelegation,
    Revoked,
    Spent,
    Superseded,
    Cancelled,
    Expired,
    OutOfScope(SlotId),
    Unavailable,
    NoProvider,
    Provider(Text),
    Store(Refusal),
    Context(ContextRefused),
    OutsideRoom,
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

fn undoable<S: Storage, C: Chunks>(store: &ModelStore<S, C>, done: &Done) -> bool {
    let guard = Guard {
        reads: reads_of(&doc::inverses(&done.ops), done.receipt.seq),
        revision: None,
    };
    store.check(&guard).is_ok()
}

fn placeable(kind: &DefinitionKind) -> bool {
    matches!(kind, DefinitionKind::Part | DefinitionKind::Device { .. })
}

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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Desk {
    delegations: Vec<Delegation>,
    history: Vec<Done>,
    pending: Vec<Ask>,
    retired: VecDeque<(Text, Retired)>,
    rooms: Vec<Furnishing>,
}

impl Desk {
    pub fn delegations(&self) -> &[Delegation] {
        &self.delegations
    }

    pub fn delegation(&self, id: &str) -> Option<&Delegation> {
        self.delegations.iter().find(|d| &*d.id == id)
    }

    pub fn by_actor(&self, actor: Pid) -> Option<&Delegation> {
        self.delegations.iter().find(|d| d.actor == actor)
    }

    pub fn history(&self) -> &[Done] {
        &self.history
    }

    pub fn pending(&self) -> &[Ask] {
        &self.pending
    }

    pub fn rooms(&self) -> &[Furnishing] {
        &self.rooms
    }

    pub fn room_of(&self, id: &str) -> Option<&Room> {
        self.rooms
            .iter()
            .find(|f| &*f.delegation == id)
            .map(|f| &f.room)
    }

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

    fn offer<S: Storage, C: Chunks>(
        &self,
        store: &ModelStore<S, C>,
        scope: Option<&Delegation>,
    ) -> Offer {
        let doc = store.document();
        let mut targets = Vec::new();
        let mut available = Vec::new();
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

    pub fn native<S: Storage, C: Chunks>(
        &mut self,
        store: &mut ModelStore<S, C>,
        operation: &Operation,
    ) -> Result<Done, Refused> {
        let seen = store.seen();
        self.command(store, None, new_request(), operation, seen)
    }

    pub fn ask<S: Storage, C: Chunks>(
        &mut self,
        store: &ModelStore<S, C>,
        id: &str,
    ) -> Result<Ask, Refused> {
        self.capture(store, id, None, None, true)
    }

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
                    mount: None,
                    unit: from.unit,
                    hidden: from.hidden.clone(),
                    support: from.support.clone(),
                    wall: from.wall.clone(),
                    relations: Vec::new(),
                    shape: from.shape.clone().map(|s| lince_scene::doc::finish::Shape {
                        anchors: Vec::new(),
                        ..s
                    }),
                    mates: Vec::new(),
                    installation: None,
                    harness: from.harness.clone(),
                    service: lince_scene::doc::mount::Service::default(),
                    key: None,
                };
                let edit = Edit {
                    request,
                    actor,
                    ops: vec![DocOp::Place { slot, placement }],
                };
                let mut guard = Guard::of(&edit, seen);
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
