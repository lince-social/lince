use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::io;
use std::sync::Arc;

use lince_scene::doc::{DocOp, Document, field};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::cost::FRAME;
use super::presence::{Datagram, MAX_DATAGRAM, Relay};
use super::{
    Answer, Ask, Description, Grant, Interest, Kinds, Offer, Policy, Principal, Profile, Refused,
    Role, SCHEMA, Terms, Token, Update, cell_of, project, project_op,
};
use crate::codec::{decode, encode, encoded_len};
use crate::model::accept::Guard;
use crate::model::chunks::{Chunks, DirChunks};
use crate::model::codec::{Edit, Hash};
use crate::model::store::{Accepted, MAX_REQUEST, ModelStore, Refusal};
use crate::model::tree::{self, Revision, Tree};
use crate::storage::{DirStorage, Storage};

pub const WINDOW: usize = 256;
pub const HISTORY: usize = 4_096;
pub const MAX_SESSIONS: usize = 64;
pub const MAX_INVITATIONS: usize = 64;
pub const MAX_FETCH: usize = 4_096;
pub const MAX_ANSWER: usize = 4 << 20;
pub const MAX_EDIT_OPS: usize = 64;
pub const MAX_OUTBOX: usize = 256;
pub const MAX_MANIFEST: usize = MAX_FETCH;
pub const MAX_JOINS: usize = 1_024;

struct Invitation {
    digest: Hash,
    role: Role,
    invitee: Option<Pid>,
    expires: u64,
    uses: u32,
}

struct View {
    read: Kinds,
    doc: Document,
    tree: Tree,
    revision: Revision,
    history: VecDeque<(u64, Revision)>,
    pushes: u64,
    push_bytes: u64,
}

struct Session {
    principal: Principal,
    grant: Arc<Grant>,
    interest: Interest,
    held: Option<(u64, Revision)>,
    announced: HashSet<Hash>,
    outbox: Vec<Vec<u8>>,
    profile: Profile,
    live: bool,
    reserved: u64,
}

impl Session {
    fn reads(&self) -> Kinds {
        self.profile.narrow(self.grant.read)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    pub session: Pid,
    pub principal: Principal,
    pub role: Role,
    pub held: Option<Revision>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    pub per_principal: Option<u64>,
    pub total: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub charged: u64,
    pub reserved: u64,
    pub resent: u64,
    pub served: u64,
    pub entries: u64,
    pub edits: u64,
}

#[derive(Default)]
struct Ledger {
    account: Account,
    chunks: HashSet<Hash>,
}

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
    workspace_epoch: Option<u64>,
    caps: Caps,
    ledgers: HashMap<Principal, Ledger>,
    charged: u64,
    reserved: u64,
    joins: HashMap<(Principal, Text), Pid>,
    joined: VecDeque<(Principal, Text)>,
    relay: Relay,
}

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
            | DocOp::Bind { slot, .. }
            | DocOp::Declare { slot, .. }
            | DocOp::Hide { slot, .. }
            | DocOp::Support { slot, .. }
            | DocOp::Relate { slot, .. }
            | DocOp::Wall { slot, .. }
            | DocOp::Mate { slot, .. }
            | DocOp::Install { slot, .. }
            | DocOp::Harness { slot, .. }
            | DocOp::Service { slot, .. }
            | DocOp::Key { slot, .. }
            | DocOp::Shape { slot, .. } => cells.push(cell_of(&doc.placements.get(slot)?.pose)),
            DocOp::Mount { slot, from, to } => {
                cells.push(cell_of(&doc.placements.get(slot)?.pose));
                for mount in [from, to].into_iter().flatten() {
                    if let Some(support) = doc.placements.get(&mount.support) {
                        cells.push(cell_of(&support.pose));
                    }
                }
            }
            DocOp::Define { .. }
            | DocOp::Undefine { .. }
            | DocOp::Link { .. }
            | DocOp::Calibrate { .. } => return None,
        }
    }
    Some(cells)
}

fn valid_request(request: &str) -> bool {
    !request.is_empty() && request.len() <= MAX_REQUEST && !request.chars().any(char::is_control)
}

fn admit(policy: &mut Policy, role: Role, principal: &Principal) {
    match (role, principal) {
        (_, Principal::Visitor(v)) => {
            policy.admitted.insert(*v);
        }
        (Role::Manager, Principal::Identified(a)) => {
            policy.managers.insert(*a);
        }
        (Role::Editor, Principal::Identified(a)) => {
            policy.editors.insert(*a);
        }
        (Role::Viewer | Role::Visitor, Principal::Identified(a)) => {
            policy.viewers.insert(*a);
        }
    }
}

fn len(bytes: usize) -> u64 {
    u64::try_from(bytes).unwrap_or(u64::MAX)
}

impl<S: Storage, C: Chunks> Host<S, C> {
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
            workspace_epoch: None,
            caps: Caps::default(),
            ledgers: HashMap::new(),
            charged: 0,
            reserved: 0,
            joins: HashMap::new(),
            joined: VecDeque::new(),
            relay: Relay::default(),
        }
    }

    pub fn with_window(mut self, window: usize) -> Self {
        self.window = window;
        self
    }

    pub fn with_caps(mut self, caps: Caps) -> Self {
        self.caps = caps;
        self
    }

    pub fn store(&self) -> &ModelStore<S, C> {
        &self.store
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn caps(&self) -> Caps {
        self.caps
    }

    pub fn set_caps(&mut self, caps: Caps) {
        self.caps = caps;
    }

    pub fn account(&self, principal: &Principal) -> Option<Account> {
        self.ledgers.get(principal).map(|l| l.account)
    }

    pub fn left(&self, principal: &Principal) -> Option<u64> {
        let mine = self.caps.per_principal.map(|cap| {
            let spent = self
                .ledgers
                .get(principal)
                .map_or(0, |l| l.account.charged.saturating_add(l.account.reserved));
            cap.saturating_sub(spent)
        });
        let all = self
            .caps
            .total
            .map(|cap| cap.saturating_sub(self.charged.saturating_add(self.reserved)));
        match (mine, all) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn compiled(&self) -> usize {
        self.compiled
    }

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

    pub fn projection(&mut self, role: Role) -> Revision {
        let read = Grant::compile(&Principal::Visitor(Pid::NIL), role, 0, None).read;
        let at = self.view(read);
        self.views[at].revision
    }

    pub fn whole(&mut self, role: Role) -> usize {
        let to = self.projection(role);
        let (_, bytes) = self.size(&to);
        usize::try_from(bytes).unwrap_or(usize::MAX)
    }

    fn size(&self, to: &Revision) -> (u64, u64) {
        let chunks = &self.chunks;
        let get = |h: &Hash| {
            chunks
                .get(h)
                .cloned()
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        };
        tree::missing(&get, None, to)
            .map(|all| {
                let bytes = all
                    .iter()
                    .map(|h| chunks.get(h).map_or(0, |b| len(b.len())))
                    .sum::<u64>();
                (len(all.len()), bytes)
            })
            .unwrap_or((0, 0))
    }

    pub fn set_visitors(&mut self, on: bool) {
        if self.policy.visitors == on {
            return;
        }
        self.policy.visitors = on;
        if !on {
            self.policy.admitted.clear();
            self.invitations.retain(|i| i.role != Role::Visitor);
        }
        self.bump();
    }

    pub fn set_ceiling(&mut self, ceiling: Option<BTreeSet<SlotId>>) {
        self.policy.ceiling = ceiling;
        self.bump();
    }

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
        let mut secret = [0; 32];
        getrandom::fill(&mut secret).map_err(|_| Refused::Unavailable)?;
        let token = Token(secret);
        self.invitations.push(Invitation {
            digest: tree::digest(&token.0),
            role,
            invitee,
            expires: now.saturating_add(lifetime),
            uses,
        });
        Ok(token)
    }

    pub fn refresh_workspace_role(
        &mut self,
        principal: &Principal,
        epoch: u64,
        role: Role,
    ) -> Result<(), Refused> {
        if self.workspace_epoch.is_some_and(|current| epoch < current) {
            return Err(Refused::Revoked);
        }
        if matches!(principal, Principal::Visitor(_)) != (role == Role::Visitor) {
            return Err(Refused::NotYours);
        }
        let mut changed = self.workspace_epoch != Some(epoch);
        self.workspace_epoch = Some(epoch);
        if let Principal::Identified(actor) = principal {
            self.invitations.retain(|i| i.invitee != Some(*actor) || i.role == role);
            if self.policy.role(principal).is_some_and(|old| old != role) {
                self.policy.viewers.remove(actor);
                self.policy.editors.remove(actor);
                self.policy.managers.remove(actor);
                admit(&mut self.policy, role, principal);
                changed = true;
            }
        }
        if changed {
            self.bump();
        }
        Ok(())
    }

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

    pub fn cancel_invitations(&mut self) {
        self.invitations.clear();
    }

    pub fn accept_local(&mut self, edit: &Edit) -> Result<Accepted, Refusal> {
        let accepted = self.store.accept(edit)?;
        if !accepted.replayed {
            self.advance(accepted.receipt.seq, &edit.ops);
            self.push(&edit.ops);
        }
        Ok(accepted)
    }

    pub fn serve(&mut self, principal: &Principal, ask: &[u8], now: u64) -> Vec<u8> {
        let answer = match decode::<Ask>(ask) {
            Err(_) => Answer::Refused(Refused::Malformed),
            Ok(ask) => self
                .answer(principal, ask, now)
                .unwrap_or_else(Answer::Refused),
        };
        let bytes = encode(&answer);
        if let Some(ledger) = self.ledgers.get_mut(principal) {
            ledger.account.served = ledger
                .account
                .served
                .saturating_add(len(bytes.len()).saturating_add(FRAME));
        }
        bytes
    }

    pub fn close(&mut self, session: Pid) -> bool {
        self.end(session)
    }

    pub fn pushes(&mut self, session: Pid) -> Vec<Vec<u8>> {
        self.sessions
            .get_mut(&session)
            .map(|s| std::mem::take(&mut s.outbox))
            .unwrap_or_default()
    }

    pub fn datagram(
        &mut self,
        principal: &Principal,
        session: Pid,
        bytes: &[u8],
        now: u64,
    ) -> bool {
        if bytes.len() >= MAX_DATAGRAM
            || !self.owns(principal, session)
            || self.policy.role(principal).is_none()
        {
            self.relay.drop_one();
            return false;
        }
        let Ok(datagram) = decode::<Datagram>(bytes) else {
            self.relay.drop_one();
            return false;
        };
        let to: Vec<Pid> = self
            .sessions
            .keys()
            .copied()
            .filter(|id| *id != session)
            .collect();
        self.relay
            .hear(session, datagram, self.store.document(), &to, now)
    }

    pub fn datagrams(&mut self) -> Vec<(Pid, Vec<u8>)> {
        self.relay.take()
    }

    pub fn expire(&mut self, now: u64) -> usize {
        let open: Vec<Pid> = self.sessions.keys().copied().collect();
        self.relay.expire(now, &open)
    }

    pub fn relay(&self) -> &Relay {
        &self.relay
    }

    fn answer(&mut self, principal: &Principal, ask: Ask, now: u64) -> Result<Answer, Refused> {
        match ask {
            Ask::Join {
                token,
                held,
                interest,
                schema,
                terms,
            } => {
                if schema != SCHEMA {
                    return Err(Refused::Schema);
                }
                self.join(principal, token.map(Token), held, interest, terms, now)
            }
            Ask::Preflight {
                token,
                held,
                schema,
            } => {
                if schema != SCHEMA {
                    return Err(Refused::Schema);
                }
                self.preflight(principal, token.map(Token), held, now)
            }
            Ask::Sync { session, held } => {
                self.admitted(principal, session)?;
                self.settle(session);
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
                self.end(session);
                Ok(Answer::Left)
            }
        }
    }

    fn end(&mut self, session: Pid) -> bool {
        let Some(s) = self.sessions.remove(&session) else {
            return false;
        };
        self.release(&s.principal, s.reserved);
        let open: Vec<Pid> = self.sessions.keys().copied().collect();
        self.relay.ended(session, &open);
        true
    }

    fn settle(&mut self, session: Pid) {
        let Some(s) = self.sessions.get_mut(&session) else {
            return;
        };
        let unused = std::mem::take(&mut s.reserved);
        let principal = s.principal.clone();
        self.release(&principal, unused);
    }

    fn release(&mut self, principal: &Principal, bytes: u64) {
        if bytes == 0 {
            return;
        }
        if let Some(ledger) = self.ledgers.get_mut(principal) {
            ledger.account.reserved = ledger.account.reserved.saturating_sub(bytes);
        }
        self.reserved = self.reserved.saturating_sub(bytes);
    }

    fn unpaid(&self, principal: &Principal, missing: &[Hash]) -> u64 {
        let paid = self.ledgers.get(principal).map(|l| &l.chunks);
        let mut seen = HashSet::new();
        missing
            .iter()
            .filter(|h| seen.insert(**h) && !paid.is_some_and(|p| p.contains(*h)))
            .map(|h| self.chunks.get(h).map_or(0, |b| len(b.len())))
            .sum()
    }

    fn entitled(
        &self,
        principal: &Principal,
        token: Option<&Token>,
        now: u64,
    ) -> Result<Role, Refused> {
        let Some(token) = token else {
            return self.policy.role(principal).ok_or(Refused::NotAdmitted);
        };
        let at = self.invitation(principal, token, now)?;
        let mut policy = self.policy.clone();
        admit(&mut policy, self.invitations[at].role, principal);
        policy.role(principal).ok_or(Refused::NotAdmitted)
    }

    fn preflight(
        &mut self,
        principal: &Principal,
        token: Option<Token>,
        held: Option<(u64, Revision)>,
        now: u64,
    ) -> Result<Answer, Refused> {
        let role = self.entitled(principal, token.as_ref(), now)?;
        let epoch = if token.is_some() {
            self.policy.epoch.saturating_add(1)
        } else {
            self.policy.epoch
        };
        let whole = Grant::compile(principal, role, epoch, None).read;
        let mut profiles = vec![Profile::Full];
        if Profile::Public.narrow(whole) != whole {
            profiles.push(Profile::Public);
        }
        let mut offers = Vec::with_capacity(profiles.len());
        for profile in profiles {
            let read = profile.narrow(whole);
            let known = self.known(read, held);
            let update = self.plan(read, known)?;
            let at = self.view(read);
            let to = self.views[at].revision;
            let (chunks, chunk_bytes) = self.size(&to);
            let sizes: Vec<(Hash, u32)> = update
                .missing
                .iter()
                .map(|h| {
                    let n = self.chunks.get(h).map_or(0, Vec::len);
                    (*h, u32::try_from(n).unwrap_or(u32::MAX))
                })
                .collect();
            let missing_count = len(sizes.len());
            let missing_bytes = sizes.iter().map(|s| u64::from(s.1)).sum();
            let largest = sizes.iter().map(|s| u64::from(s.1)).max().unwrap_or(0);
            let ops = update.ops.is_some();
            let welcome = len(encoded_len(&Answer::Welcome {
                session: Pid::NIL,
                role,
                epoch,
                update,
            }));
            let view = &self.views[at];
            offers.push(Offer {
                profile,
                to,
                chunks,
                chunk_bytes,
                missing: (sizes.len() <= MAX_MANIFEST).then_some(sizes),
                missing_count,
                missing_bytes,
                largest,
                welcome,
                ops,
                placements: len(view.doc.placements.len()),
                definitions: len(view.doc.definitions.len()),
                pushes: view.pushes,
                push_bytes: view.push_bytes,
            });
        }
        Ok(Answer::Described(Description {
            seq: self.store.seen(),
            epoch,
            role,
            offers,
            left: self.left(principal),
        }))
    }

    fn join(
        &mut self,
        principal: &Principal,
        token: Option<Token>,
        held: Option<(u64, Revision)>,
        interest: Interest,
        terms: Terms,
        now: u64,
    ) -> Result<Answer, Refused> {
        let retry = match &terms.request {
            None => None,
            Some(request) if !valid_request(request) => return Err(Refused::Malformed),
            Some(request) => self
                .joins
                .get(&(principal.clone(), request.clone()))
                .copied(),
        };
        if let Some(session) = retry
            && self.owns(principal, session)
        {
            let grant = self.admitted(principal, session)?;
            if let Some(s) = self.sessions.get_mut(&session) {
                s.interest = interest;
            }
            self.hold(session, held);
            let update = self.update(session)?;
            return Ok(Answer::Welcome {
                session,
                role: grant.role,
                epoch: self.policy.epoch,
                update,
            });
        }
        if self.sessions.len() >= MAX_SESSIONS {
            return Err(Refused::Full);
        }
        let token = if retry.is_some() { None } else { token };
        let role = match self.entitled(principal, token.as_ref(), now) {
            Err(Refused::Expired) => {
                if let Some(token) = &token {
                    let digest = tree::digest(&token.0);
                    self.invitations.retain(|i| i.digest != digest);
                }
                return Err(Refused::Expired);
            }
            other => other?,
        };
        let read = terms
            .profile
            .narrow(Grant::compile(principal, role, 0, None).read);
        let known = self.known(read, held);
        let update = self.plan(read, known)?;
        let needed = self.unpaid(principal, &update.missing);
        if let Some(limit) = terms.limit
            && needed > limit
        {
            return Err(Refused::Budget {
                needed,
                left: limit,
            });
        }
        if let Some(left) = self.left(principal)
            && needed > left
        {
            return Err(Refused::Budget { needed, left });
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
                profile: terms.profile,
                live: terms.live,
                reserved: needed,
            },
        );
        let ledger = self.ledgers.entry(principal.clone()).or_default();
        ledger.account.reserved = ledger.account.reserved.saturating_add(needed);
        if retry.is_none() {
            ledger.account.entries = ledger.account.entries.saturating_add(1);
        }
        self.reserved = self.reserved.saturating_add(needed);
        let reads = self.sessions.get(&session).map(Session::reads);
        let update = match reads {
            Some(reads) if reads != read => {
                let known = self.known(reads, held);
                match self.plan(reads, known) {
                    Ok(update) => update,
                    Err(why) => {
                        self.end(session);
                        return Err(why);
                    }
                }
            }
            _ => update,
        };
        self.offer(session, &update);
        if let Some(request) = terms.request {
            self.remember(principal, request, session);
        }
        Ok(Answer::Welcome {
            session,
            role,
            epoch: self.policy.epoch,
            update,
        })
    }

    fn remember(&mut self, principal: &Principal, request: Text, session: Pid) {
        let key = (principal.clone(), request);
        if self.joins.insert(key.clone(), session).is_none() {
            self.joined.push_back(key);
        }
        while self.joined.len() > MAX_JOINS {
            if let Some(old) = self.joined.pop_front() {
                self.joins.remove(&old);
            }
        }
    }

    fn invitation(&self, principal: &Principal, token: &Token, now: u64) -> Result<usize, Refused> {
        if matches!(principal, Principal::Visitor(_)) && !self.policy.visitors {
            return Err(Refused::VisitorsOff);
        }
        let digest = tree::digest(&token.0);
        let at = self
            .invitations
            .iter()
            .position(|i| i.digest == digest)
            .ok_or(Refused::Unknown)?;
        let i = &self.invitations[at];
        if now >= i.expires {
            return Err(Refused::Expired);
        }
        if i.uses == 0 {
            return Err(Refused::Used);
        }
        match (i.role, principal) {
            (Role::Visitor, Principal::Visitor(_)) if !self.policy.visitors => {
                Err(Refused::VisitorsOff)
            }
            (Role::Visitor, Principal::Visitor(_)) => Ok(at),
            (Role::Visitor, _) | (_, Principal::Visitor(_)) => Err(Refused::NotYours),
            (_, Principal::Identified(a)) if i.invitee != Some(*a) => Err(Refused::NotYours),
            (_, Principal::Identified(_)) => Ok(at),
        }
    }

    fn redeem(&mut self, principal: &Principal, token: &Token, now: u64) -> Result<(), Refused> {
        let at = match self.invitation(principal, token, now) {
            Ok(at) => at,
            Err(Refused::Expired) => {
                let digest = tree::digest(&token.0);
                self.invitations.retain(|i| i.digest != digest);
                return Err(Refused::Expired);
            }
            Err(why) => return Err(why),
        };
        let role = self.invitations[at].role;
        admit(&mut self.policy, role, principal);
        let invitation = &mut self.invitations[at];
        invitation.uses = invitation.uses.saturating_sub(1);
        self.bump();
        Ok(())
    }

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
                    self.end(id);
                }
                Some(role) => {
                    let grant = self.grant(&principal, role);
                    self.regrant(id, grant);
                }
            }
        }
    }

    fn regrant(&mut self, session: Pid, grant: Arc<Grant>) {
        if let Some(s) = self.sessions.get_mut(&session) {
            if s.grant.read != grant.read {
                s.announced.clear();
                s.held = None;
            }
            s.grant = grant;
        }
    }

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

    fn owns(&self, principal: &Principal, session: Pid) -> bool {
        self.sessions
            .get(&session)
            .is_some_and(|s| &s.principal == principal)
    }

    fn admitted(&mut self, principal: &Principal, session: Pid) -> Result<Arc<Grant>, Refused> {
        if !self.owns(principal, session) {
            return Err(Refused::Session);
        }
        let role = self.policy.role(principal).ok_or(Refused::Revoked)?;
        let grant = self.grant(principal, role);
        self.regrant(session, Arc::clone(&grant));
        Ok(grant)
    }

    fn known(&mut self, read: Kinds, held: Option<(u64, Revision)>) -> Option<(u64, Revision)> {
        let at = self.view(read);
        held.filter(|h| self.views[at].history.contains(h))
    }

    fn hold(&mut self, session: Pid, held: Option<(u64, Revision)>) {
        let Some(read) = self.sessions.get(&session).map(Session::reads) else {
            return;
        };
        let known = self.known(read, held);
        if let Some(s) = self.sessions.get_mut(&session) {
            s.held = known;
        }
    }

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
            pushes: 0,
            push_bytes: 0,
        });
        self.views.len() - 1
    }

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

    fn plan(&mut self, read: Kinds, held: Option<(u64, Revision)>) -> Result<Update, Refused> {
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
        Ok(Update {
            seq,
            to,
            ops,
            missing,
        })
    }

    fn offer(&mut self, session: Pid, update: &Update) {
        if let Some(s) = self.sessions.get_mut(&session) {
            s.announced.extend(update.missing.iter().copied());
            s.held = Some((update.seq, update.to));
        }
    }

    fn update(&mut self, session: Pid) -> Result<Update, Refused> {
        let (read, held) = {
            let s = self.sessions.get(&session).ok_or(Refused::Session)?;
            (s.reads(), s.held)
        };
        let update = self.plan(read, held)?;
        self.offer(session, &update);
        Ok(update)
    }

    fn push(&mut self, ops: &[DocOp]) {
        let cells = touched(ops, self.store.document());
        let reached: Vec<Pid> = self
            .sessions
            .iter()
            .filter(|(_, s)| {
                s.live
                    && match &cells {
                        None => true,
                        Some(cells) => cells.iter().any(|c| s.interest.contains(*c)),
                    }
            })
            .map(|(id, _)| *id)
            .collect();
        for id in reached {
            let Ok(update) = self.update(id) else {
                continue;
            };
            let Some(read) = self.sessions.get(&id).map(Session::reads) else {
                continue;
            };
            let bytes = encode(&Answer::Update(update));
            let at = self.view(read);
            let view = &mut self.views[at];
            view.pushes = view.pushes.saturating_add(1);
            view.push_bytes = view.push_bytes.saturating_add(len(bytes.len()));
            if let Some(s) = self.sessions.get_mut(&id) {
                if s.outbox.len() >= MAX_OUTBOX {
                    s.outbox.clear();
                    s.held = None;
                    continue;
                }
                s.outbox.push(bytes);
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
        let reserved = s.reserved;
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
        let paid = self.ledgers.get(principal).map(|l| &l.chunks);
        let mut fresh = 0u64;
        let mut resent = 0u64;
        let mut first: Vec<Hash> = Vec::new();
        for (hash, bytes) in &out {
            let n = len(bytes.len());
            if paid.is_some_and(|p| p.contains(hash)) || first.contains(hash) {
                resent = resent.saturating_add(n);
            } else {
                fresh = fresh.saturating_add(n);
                first.push(*hash);
            }
        }
        let draw = fresh.min(reserved);
        let beyond = fresh - draw;
        if beyond > 0
            && let Some(left) = self.left(principal)
            && beyond > left
        {
            return Err(Refused::Budget {
                needed: beyond,
                left,
            });
        }
        if let Some(s) = self.sessions.get_mut(&session) {
            s.reserved = s.reserved.saturating_sub(draw);
        }
        let ledger = self.ledgers.entry(principal.clone()).or_default();
        ledger.account.reserved = ledger.account.reserved.saturating_sub(draw);
        ledger.account.charged = ledger.account.charged.saturating_add(fresh);
        ledger.account.resent = ledger.account.resent.saturating_add(resent);
        ledger.chunks.extend(first);
        self.reserved = self.reserved.saturating_sub(draw);
        self.charged = self.charged.saturating_add(fresh);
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
        self.settle(session);
        let Principal::Identified(actor) = principal else {
            return Err(Refused::ReadOnly);
        };
        if grant.write == Kinds::NONE {
            return Err(Refused::ReadOnly);
        }
        if self
            .sessions
            .get(&session)
            .is_some_and(|s| s.profile == Profile::Public)
        {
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
            let ledger = self.ledgers.entry(principal.clone()).or_default();
            ledger.account.edits = ledger.account.edits.saturating_add(1);
        }
        Ok(Answer::Receipt {
            request,
            seq: accepted.receipt.seq,
            replayed: accepted.replayed,
        })
    }
}
