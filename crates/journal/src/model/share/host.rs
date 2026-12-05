//! The host of a tiny model document (stage 010): its store, its policy and invitations, the
//! grants compiled from them, one projection per kind of reader, and the sessions it serves.
//!
//! The host owns the [`ModelStore`]: its own operator's edits ([`Host::accept_local`]) and the
//! sessions' edits ([`Ask::Edit`]) are accepted there, through field-level acceptance, and each
//! accepted edit is folded into every projection, whose tree keeps its chunks content-addressed
//! in one map shared by all projections. A projection whose rows an edit does not change keeps
//! every chunk; one whose rows it changes rewrites the leaf and its branches.
//!
//! Every request is served against the grant the policy gives its principal when it is served,
//! whatever the request says: a session closed by a revocation is unknown, a chunk is served
//! only to a session it was offered to, and an edit is recorded with the session's own actor.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::sync::Arc;

use lince_scene::doc::{DocOp, Document, field};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::{
    Answer, Ask, Grant, Interest, Kinds, Policy, Principal, Refused, Role, SCHEMA, Token, Update,
    cell_of, project, project_op,
};
use crate::codec::{decode, encode};
use crate::model::accept::Guard;
use crate::model::chunks::{Chunks, DirChunks};
use crate::model::codec::{Edit, Hash};
use crate::model::store::{Accepted, ModelStore, Refusal};
use crate::model::tree::{self, Revision, Tree};
use crate::storage::{DirStorage, Storage};

/// Recent edits whose ops a session that comes back can be sent instead of chunks.
pub const WINDOW: usize = 256;
/// Revisions of each projection the host recognises as one a session may hold.
pub const HISTORY: usize = 4_096;
/// The most sessions at once.
pub const MAX_SESSIONS: usize = 64;
/// The most invitations outstanding.
pub const MAX_INVITATIONS: usize = 64;
/// The most chunks one fetch asks for.
pub const MAX_FETCH: usize = 4_096;
/// The most chunk bytes one answer carries; the peer asks again for the rest.
pub const MAX_ANSWER: usize = 4 << 20;
/// The most ops one edit carries.
pub const MAX_EDIT_OPS: usize = 64;
/// The most pushes waiting for one session; past it they are dropped and the session's next
/// sync carries the difference instead.
pub const MAX_OUTBOX: usize = 256;

/// An invitation outstanding: the digest of its token and what it grants.
struct Invitation {
    digest: Hash,
    role: Role,
    /// The person it is for; a visitor's names no one.
    invitee: Option<Pid>,
    /// When it stops being valid, on the caller's clock.
    expires: u64,
    /// Redemptions left.
    uses: u32,
}

/// The document as one kind of reader sees it.
struct View {
    read: Kinds,
    doc: Document,
    tree: Tree,
    revision: Revision,
    /// The revisions it stood at, with the log position of each, oldest first.
    history: VecDeque<(u64, Revision)>,
}

struct Session {
    principal: Principal,
    grant: Arc<Grant>,
    interest: Interest,
    /// The revision of its projection it holds (as far as the host knows), with its position.
    held: Option<(u64, Revision)>,
    /// The chunks offered to it under its current grant: what it may fetch.
    announced: HashSet<Hash>,
    /// Updates pushed and not yet taken by the transport.
    outbox: Vec<Vec<u8>>,
}

/// A session as the host's laboratory lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    pub session: Pid,
    pub principal: Principal,
    pub role: Role,
    pub held: Option<Revision>,
}

/// The host of one tiny model document.
pub struct Host<S: Storage = DirStorage, C: Chunks = DirChunks> {
    store: ModelStore<S, C>,
    policy: Policy,
    invitations: Vec<Invitation>,
    grants: HashMap<(Principal, u32, u64), Arc<Grant>>,
    compiled: usize,
    views: Vec<View>,
    chunks: HashMap<Hash, Vec<u8>>,
    log: VecDeque<(u64, Vec<DocOp>)>,
    window: usize,
    sessions: BTreeMap<Pid, Session>,
    minted: u64,
}

/// 32 bytes no one can guess: the operating system's hashing keys, the time and a counter,
/// through BLAKE3.
fn mint(counter: u64) -> Hash {
    let mut h = blake3::Hasher::new();
    h.update(b"lince tiny-document invitation");
    h.update(&counter.to_le_bytes());
    for i in 0..4u64 {
        h.update(&RandomState::new().hash_one(i ^ counter).to_le_bytes());
    }
    h.update(&Pid::generate().0.to_le_bytes());
    if let Ok(t) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        h.update(&t.as_nanos().to_le_bytes());
    }
    *h.finalize().as_bytes()
}

/// The cells an edit touches, or `None` when it is not spatial (a definition, the canvas link)
/// and every session hears of it.
fn touched(ops: &[DocOp], doc: &Document) -> Option<Vec<u64>> {
    let mut cells = Vec::new();
    for op in ops {
        match op {
            DocOp::Move { from, to, .. } => {
                cells.push(cell_of(from));
                cells.push(cell_of(to));
            }
            DocOp::Place { placement, .. } => cells.push(cell_of(&placement.pose)),
            DocOp::Remove { was, .. } => cells.push(cell_of(&was.pose)),
            DocOp::Reparent { slot, .. }
            | DocOp::Override { slot, .. }
            | DocOp::Select { slot, .. }
            | DocOp::Bind { slot, .. } => cells.push(cell_of(&doc.placements.get(slot)?.pose)),
            DocOp::Define { .. } | DocOp::Undefine { .. } | DocOp::Link { .. } => return None,
        }
    }
    Some(cells)
}

impl<S: Storage, C: Chunks> Host<S, C> {
    /// Hosts the document of `store` under `policy`.
    pub fn new(store: ModelStore<S, C>, policy: Policy) -> Self {
        Host {
            store,
            policy,
            invitations: Vec::new(),
            grants: HashMap::new(),
            compiled: 0,
            views: Vec::new(),
            chunks: HashMap::new(),
            log: VecDeque::new(),
            window: WINDOW,
            sessions: BTreeMap::new(),
            minted: 0,
        }
    }

    /// The same host keeping the ops of only the last `window` edits.
    pub fn with_window(mut self, window: usize) -> Self {
        self.window = window;
        self
    }

    pub fn store(&self) -> &ModelStore<S, C> {
        &self.store
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Grants compiled so far: one per principal, schema and epoch asked about.
    pub fn compiled(&self) -> usize {
        self.compiled
    }

    /// The open sessions.
    pub fn participants(&self) -> Vec<Participant> {
        self.sessions
            .iter()
            .map(|(id, s)| Participant {
                session: *id,
                principal: s.principal.clone(),
                role: s.grant.role,
                held: s.held.map(|h| h.1),
            })
            .collect()
    }

    /// The current revision of the projection a principal of `role` reads.
    pub fn projection(&mut self, role: Role) -> Revision {
        let read = Grant::compile(&Principal::Visitor(Pid::NIL), role, 0, None).read;
        let at = self.view(read);
        self.views[at].revision
    }

    /// The bytes of every chunk of the projection a principal of `role` reads: what joining
    /// with nothing would fetch.
    pub fn whole(&mut self, role: Role) -> usize {
        let to = self.projection(role);
        let chunks = &self.chunks;
        let get = |h: &Hash| {
            chunks
                .get(h)
                .cloned()
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        };
        tree::missing(&get, None, &to)
            .map(|all| {
                all.iter()
                    .map(|h| chunks.get(h).map_or(0, Vec::len))
                    .sum::<usize>()
            })
            .unwrap_or(0)
    }

    /// Turns restricted visitors on or off. Off, every visitor admitted so far loses access.
    pub fn set_visitors(&mut self, on: bool) {
        if self.policy.visitors == on {
            return;
        }
        self.policy.visitors = on;
        if !on {
            self.policy.admitted.clear();
        }
        self.bump();
    }

    /// Sets the placements editors may change.
    pub fn set_ceiling(&mut self, ceiling: Option<BTreeSet<SlotId>>) {
        self.policy.ceiling = ceiling;
        self.bump();
    }

    /// Invites `invitee` as `role` (a visitor's invitation names no one), valid from `now` for
    /// `lifetime` on the caller's clock and redeemable `uses` times.
    pub fn invite(
        &mut self,
        role: Role,
        invitee: Option<Pid>,
        now: u64,
        lifetime: u64,
        uses: u32,
    ) -> Result<Token, Refused> {
        match (role, invitee) {
            (Role::Visitor, None) if !self.policy.visitors => return Err(Refused::VisitorsOff),
            (Role::Visitor, None) => {}
            (Role::Visitor, Some(_)) => return Err(Refused::NotYours),
            (_, None) => return Err(Refused::Unnamed),
            (_, Some(_)) => {}
        }
        if uses == 0 || lifetime == 0 {
            return Err(Refused::Malformed);
        }
        if self.invitations.len() >= MAX_INVITATIONS {
            self.invitations.retain(|i| i.expires > now && i.uses > 0);
            if self.invitations.len() >= MAX_INVITATIONS {
                return Err(Refused::Full);
            }
        }
        self.minted += 1;
        let token = Token(mint(self.minted));
        self.invitations.push(Invitation {
            digest: tree::digest(&token.0),
            role,
            invitee,
            expires: now.saturating_add(lifetime),
            uses,
        });
        Ok(token)
    }

    /// Takes every role from `principal` and closes its sessions; its outstanding invitations
    /// are cancelled. Returns the sessions closed.
    pub fn revoke(&mut self, principal: &Principal) -> usize {
        match principal {
            Principal::Visitor(v) => {
                self.policy.admitted.remove(v);
            }
            Principal::Identified(a) => {
                self.policy.viewers.remove(a);
                self.policy.editors.remove(a);
                self.policy.managers.remove(a);
                self.invitations.retain(|i| i.invitee != Some(*a));
            }
        }
        let before = self.sessions.len();
        self.bump();
        before - self.sessions.len()
    }

    /// An edit by the host's own operator, the trusted local authority. Sessions never come
    /// this way.
    pub fn accept_local(&mut self, edit: &Edit) -> Result<Accepted, Refusal> {
        let accepted = self.store.accept(edit)?;
        if !accepted.replayed {
            self.advance(accepted.receipt.seq, &edit.ops);
            self.push(&edit.ops);
        }
        Ok(accepted)
    }

    /// Serves one ask from `principal`, as the transport authenticated it; `now` is on the
    /// clock invitations expire by. The answer's bytes.
    pub fn serve(&mut self, principal: &Principal, ask: &[u8], now: u64) -> Vec<u8> {
        let answer = match decode::<Ask>(ask) {
            Err(_) => Answer::Refused(Refused::Malformed),
            Ok(ask) => self
                .answer(principal, ask, now)
                .unwrap_or_else(Answer::Refused),
        };
        encode(&answer)
    }

    /// The transport lost the connection of `session`: the session ends. The peer joins again
    /// naming the revision it holds.
    pub fn close(&mut self, session: Pid) -> bool {
        self.sessions.remove(&session).is_some()
    }

    /// The updates pushed to `session` since the last call, oldest first.
    pub fn pushes(&mut self, session: Pid) -> Vec<Vec<u8>> {
        self.sessions
            .get_mut(&session)
            .map(|s| std::mem::take(&mut s.outbox))
            .unwrap_or_default()
    }

    fn answer(&mut self, principal: &Principal, ask: Ask, now: u64) -> Result<Answer, Refused> {
        match ask {
            Ask::Join {
                token,
                held,
                interest,
                schema,
            } => self.join(principal, token.map(Token), held, interest, schema, now),
            Ask::Sync { session, held } => {
                self.admitted(principal, session)?;
                self.hold(session, held);
                Ok(Answer::Update(self.update(session)?))
            }
            Ask::Fetch { session, hashes } => self.fetch(principal, session, hashes),
            Ask::Edit {
                session,
                request,
                seen,
                ops,
            } => self.edit(principal, session, request, seen, ops),
            Ask::Leave { session } => {
                if !self.owns(principal, session) {
                    return Err(Refused::Session);
                }
                self.sessions.remove(&session);
                Ok(Answer::Left)
            }
        }
    }

    fn join(
        &mut self,
        principal: &Principal,
        token: Option<Token>,
        held: Option<(u64, Revision)>,
        interest: Interest,
        schema: u32,
        now: u64,
    ) -> Result<Answer, Refused> {
        if schema != SCHEMA {
            return Err(Refused::Schema);
        }
        if self.sessions.len() >= MAX_SESSIONS {
            return Err(Refused::Full);
        }
        if let Some(token) = token {
            self.redeem(principal, &token, now)?;
        }
        let role = self.policy.role(principal).ok_or(Refused::NotAdmitted)?;
        let grant = self.grant(principal, role);
        let session = Pid::generate();
        self.sessions.insert(
            session,
            Session {
                principal: principal.clone(),
                grant,
                interest,
                held: None,
                announced: HashSet::new(),
                outbox: Vec::new(),
            },
        );
        self.hold(session, held);
        let update = self.update(session)?;
        Ok(Answer::Welcome {
            session,
            role,
            epoch: self.policy.epoch,
            update,
        })
    }

    /// Redeems an invitation for `principal`: the policy admits it from now on. A token that
    /// is unknown, expired, used up or someone else's changes nothing.
    fn redeem(&mut self, principal: &Principal, token: &Token, now: u64) -> Result<(), Refused> {
        let digest = tree::digest(&token.0);
        let at = self
            .invitations
            .iter()
            .position(|i| i.digest == digest)
            .ok_or(Refused::Unknown)?;
        let (role, invitee, expires, uses) = {
            let i = &self.invitations[at];
            (i.role, i.invitee, i.expires, i.uses)
        };
        if now >= expires {
            self.invitations.remove(at);
            return Err(Refused::Expired);
        }
        if uses == 0 {
            return Err(Refused::Used);
        }
        match (role, principal) {
            (Role::Visitor, Principal::Visitor(v)) => {
                if !self.policy.visitors {
                    return Err(Refused::VisitorsOff);
                }
                self.policy.admitted.insert(*v);
            }
            (Role::Visitor, _) | (_, Principal::Visitor(_)) => return Err(Refused::NotYours),
            (role, Principal::Identified(a)) => {
                if invitee != Some(*a) {
                    return Err(Refused::NotYours);
                }
                let audience = match role {
                    Role::Manager => &mut self.policy.managers,
                    Role::Editor => &mut self.policy.editors,
                    Role::Viewer | Role::Visitor => &mut self.policy.viewers,
                };
                audience.insert(*a);
            }
        }
        self.invitations[at].uses = uses - 1;
        self.bump();
        Ok(())
    }

    /// The policy changed: a new epoch, every grant compiled again when next asked for, and
    /// the sessions of principals it no longer admits closed.
    fn bump(&mut self) {
        self.policy.epoch += 1;
        self.grants.clear();
        let ids: Vec<Pid> = self.sessions.keys().copied().collect();
        for id in ids {
            let Some(principal) = self.sessions.get(&id).map(|s| s.principal.clone()) else {
                continue;
            };
            match self.policy.role(&principal) {
                None => {
                    self.sessions.remove(&id);
                }
                Some(role) => {
                    let grant = self.grant(&principal, role);
                    self.regrant(id, grant);
                }
            }
        }
    }

    /// Gives a session its current grant; a grant that reads other fields forgets what the
    /// session was offered and holds.
    fn regrant(&mut self, session: Pid, grant: Arc<Grant>) {
        if let Some(s) = self.sessions.get_mut(&session) {
            if s.grant.read != grant.read {
                s.announced.clear();
                s.held = None;
            }
            s.grant = grant;
        }
    }

    /// The grant of `principal` as `role` at the current epoch, compiled once.
    fn grant(&mut self, principal: &Principal, role: Role) -> Arc<Grant> {
        let key = (principal.clone(), SCHEMA, self.policy.epoch);
        if let Some(grant) = self.grants.get(&key) {
            return Arc::clone(grant);
        }
        let grant = Arc::new(Grant::compile(
            principal,
            role,
            self.policy.epoch,
            self.policy.ceiling.as_ref(),
        ));
        self.compiled += 1;
        self.grants.insert(key, Arc::clone(&grant));
        grant
    }

    /// Whether `session` is open and `principal`'s.
    fn owns(&self, principal: &Principal, session: Pid) -> bool {
        self.sessions
            .get(&session)
            .is_some_and(|s| &s.principal == principal)
    }

    /// The grant a request on `session` from `principal` is served under, checked now.
    fn admitted(&mut self, principal: &Principal, session: Pid) -> Result<Arc<Grant>, Refused> {
        if !self.owns(principal, session) {
            return Err(Refused::Session);
        }
        let role = self.policy.role(principal).ok_or(Refused::Revoked)?;
        let grant = self.grant(principal, role);
        self.regrant(session, Arc::clone(&grant));
        Ok(grant)
    }

    /// Records the revision a session says it holds, when it is one its projection stood at;
    /// otherwise the session is taken to hold nothing.
    fn hold(&mut self, session: Pid, held: Option<(u64, Revision)>) {
        let Some(read) = self.sessions.get(&session).map(|s| s.grant.read) else {
            return;
        };
        let at = self.view(read);
        let known = held.filter(|h| self.views[at].history.contains(h));
        if let Some(s) = self.sessions.get_mut(&session) {
            s.held = known;
        }
    }

    /// The projection for readers of `read`, made the first time it is asked for.
    fn view(&mut self, read: Kinds) -> usize {
        if let Some(at) = self.views.iter().position(|v| v.read == read) {
            return at;
        }
        let doc = project(self.store.document(), read);
        let mut tree = Tree::of(&doc);
        let chunks = &self.chunks;
        let (revision, new) = tree.chunks(&doc, &|h: &Hash| chunks.contains_key(h));
        self.chunks.extend(new);
        let mut history = VecDeque::new();
        history.push_back((self.store.seen(), revision));
        self.views.push(View {
            read,
            doc,
            tree,
            revision,
            history,
        });
        self.views.len() - 1
    }

    /// Folds an accepted edit at log position `seq` into every projection and the log of
    /// recent ops.
    fn advance(&mut self, seq: u64, ops: &[DocOp]) {
        let store = &self.store;
        let chunks = &mut self.chunks;
        for view in self.views.iter_mut() {
            let mut fresh = false;
            for op in ops {
                let Some(projected) = project_op(op, view.read) else {
                    continue;
                };
                if projected.apply(&mut view.doc).is_err() {
                    fresh = true;
                    break;
                }
                view.tree.note(&projected);
            }
            if fresh {
                view.doc = project(store.document(), view.read);
                view.tree = Tree::of(&view.doc);
            }
            let known: &HashMap<Hash, Vec<u8>> = chunks;
            let (revision, new) = view
                .tree
                .chunks(&view.doc, &|h: &Hash| known.contains_key(h));
            chunks.extend(new);
            view.revision = revision;
            view.history.push_back((seq, revision));
            while view.history.len() > HISTORY {
                view.history.pop_front();
            }
        }
        self.log.push_back((seq, ops.to_vec()));
        while self.log.len() > self.window {
            self.log.pop_front();
        }
    }

    /// The projected ops after log position `at`, if the log still has every one of them.
    fn ops_since(&self, at: u64, read: Kinds) -> Option<Vec<(u64, Vec<DocOp>)>> {
        let seq = self.store.seen();
        if at > seq {
            return None;
        }
        if at < seq && self.log.front().is_none_or(|(first, _)| *first > at + 1) {
            return None;
        }
        Some(
            self.log
                .iter()
                .filter(|(s, _)| *s > at)
                .map(|(s, ops)| {
                    let projected: Vec<DocOp> =
                        ops.iter().filter_map(|op| project_op(op, read)).collect();
                    (*s, projected)
                })
                .filter(|(_, ops)| !ops.is_empty())
                .collect(),
        )
    }

    /// What brings `session` from what it holds to its projection's current revision; the
    /// chunks listed are offered to it, and it is taken to hold that revision from now on.
    fn update(&mut self, session: Pid) -> Result<Update, Refused> {
        let (read, held) = {
            let s = self.sessions.get(&session).ok_or(Refused::Session)?;
            (s.grant.read, s.held)
        };
        let at = self.view(read);
        let to = self.views[at].revision;
        let seq = self.store.seen();
        let ops = held.and_then(|(from, _)| self.ops_since(from, read));
        let missing = if held.map(|h| h.1) == Some(to) {
            Vec::new()
        } else {
            let chunks = &self.chunks;
            let get = |h: &Hash| {
                chunks
                    .get(h)
                    .cloned()
                    .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
            };
            let from = held.map(|h| h.1);
            tree::missing(&get, from.as_ref(), &to).map_err(|_| Refused::Unavailable)?
        };
        let s = self.sessions.get_mut(&session).ok_or(Refused::Session)?;
        s.announced.extend(missing.iter().copied());
        s.held = Some((seq, to));
        Ok(Update {
            seq,
            to,
            ops,
            missing,
        })
    }

    /// Queues an update for every session the edit's ops reach: those whose interest holds a
    /// cell the edit touches, or every one for an edit that is not spatial.
    fn push(&mut self, ops: &[DocOp]) {
        let cells = touched(ops, self.store.document());
        let reached: Vec<Pid> = self
            .sessions
            .iter()
            .filter(|(_, s)| match &cells {
                None => true,
                Some(cells) => cells.iter().any(|c| s.interest.contains(*c)),
            })
            .map(|(id, _)| *id)
            .collect();
        for id in reached {
            let Ok(update) = self.update(id) else {
                continue;
            };
            if let Some(s) = self.sessions.get_mut(&id) {
                if s.outbox.len() >= MAX_OUTBOX {
                    // The session is far behind: what it holds is no longer known, and its
                    // next sync carries the whole difference.
                    s.outbox.clear();
                    s.held = None;
                    continue;
                }
                s.outbox.push(encode(&Answer::Update(update)));
            }
        }
    }

    fn fetch(
        &mut self,
        principal: &Principal,
        session: Pid,
        hashes: Vec<Hash>,
    ) -> Result<Answer, Refused> {
        self.admitted(principal, session)?;
        if hashes.is_empty() || hashes.len() > MAX_FETCH {
            return Err(Refused::Malformed);
        }
        let s = self.sessions.get(&session).ok_or(Refused::Session)?;
        if hashes.iter().any(|h| !s.announced.contains(h)) {
            return Err(Refused::NotAnnounced);
        }
        let mut out = Vec::new();
        let mut total = 0;
        for hash in hashes {
            let bytes = self.chunks.get(&hash).ok_or(Refused::Unavailable)?;
            if !out.is_empty() && total + bytes.len() > MAX_ANSWER {
                break;
            }
            total += bytes.len();
            out.push((hash, bytes.clone()));
        }
        Ok(Answer::Chunks(out))
    }

    fn edit(
        &mut self,
        principal: &Principal,
        session: Pid,
        request: Text,
        seen: u64,
        ops: Vec<DocOp>,
    ) -> Result<Answer, Refused> {
        let grant = self.admitted(principal, session)?;
        let Principal::Identified(actor) = principal else {
            return Err(Refused::ReadOnly);
        };
        if grant.write == Kinds::NONE {
            return Err(Refused::ReadOnly);
        }
        if ops.is_empty() || ops.len() > MAX_EDIT_OPS {
            return Err(Refused::Malformed);
        }
        if let Some(f) = field::writes(&ops).into_iter().find(|f| !grant.writes(f)) {
            return Err(Refused::NotAllowed(f));
        }
        if let Some(f) = field::reads(&ops).into_iter().find(|f| !grant.reads(f)) {
            return Err(Refused::NotAllowed(f));
        }
        let edit = Edit {
            request: request.clone(),
            actor: Some(*actor),
            ops,
        };
        let guard = Guard::of(&edit, seen.min(self.store.seen()));
        let accepted = self
            .store
            .accept_guarded(&edit, &guard)
            .map_err(|r| Refused::Edit(Text::from(r.to_string())))?;
        if !accepted.replayed {
            self.advance(accepted.receipt.seq, &edit.ops);
            self.push(&edit.ops);
        }
        Ok(Answer::Receipt {
            request,
            seq: accepted.receipt.seq,
        })
    }
}
