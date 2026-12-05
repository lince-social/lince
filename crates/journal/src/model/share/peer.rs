//! A peer of a hosted tiny document (stage 010): its replica of the projection its grant
//! reads, what it asks the host, and how it checks what arrives.
//!
//! An update brings the replica forward by its ops when it has them: the peer applies them,
//! makes the chunks they produce itself and checks the revision it reaches against the one the
//! host named. Otherwise, or when the revisions differ, it fetches by hash only the chunks it
//! lacks of those the host listed, checks each against its BLAKE3 hash as it arrives, and reads
//! the revision back from its chunks, which checks every digest and the tree's shape again.
//! A chunk it did not ask for, or whose bytes are not its hash, is refused.
//!
//! **Before joining** (stage 011) the peer asks what entering costs ([`Peer::preflight`]) and
//! assesses the description against its declared budget ([`Peer::assess`]): a cost card per
//! profile, computed with the chunks it holds already, the decision, and the join ask that
//! carries it out. **Edits it submits** ([`Peer::submit`]) stay as drafts with the log
//! position they were read at until their receipt comes; after a lost receipt and a reconnect
//! the caller sends them again with [`Peer::retry`] (never on its own), and the host, which
//! knows their request ids, answers with the first receipt and applies nothing twice.

use std::collections::{HashMap, HashSet};
use std::io;

use lince_scene::doc::{DocOp, Document};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::cost::{
    Admission, Budget, Card, DEFINITION_BYTES, EDIT_ESTIMATE, FRAME, Gap, PLACEMENT_BYTES,
    Value, decide, fetching,
};
use super::host::{MAX_ANSWER, MAX_FETCH};
use super::{
    Answer, Ask, Description, Interest, Offer, Profile, Refused, Role, SCHEMA, Terms, Token,
    Update,
};
use crate::codec::{DecodeError, decode, encode};
use crate::model::codec::Hash;
use crate::model::tree::{self, Revision, Tree};

/// What the peer would spend on entering, what it decides, and how it asks (stage 011).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assessment {
    /// One card per offer, in the description's order.
    pub cards: Vec<Card>,
    pub admission: Admission,
    /// The join ask carrying the decision out; `None` when refused.
    pub join: Option<Vec<u8>>,
}

impl Assessment {
    /// The card of the profile entered.
    pub fn chosen(&self) -> Option<&Card> {
        let (profile, _) = self.admission.terms()?;
        self.cards.iter().find(|c| c.profile == profile)
    }
}

/// What the peer does next after an answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    /// Nothing: the replica is at the revision the host named.
    Idle,
    /// Send this ask (chunks still missing, or a sync after a replica that could not be read).
    Ask(Vec<u8>),
    /// An edit was accepted at log position `seq`; `replayed`: accepted before, its first
    /// receipt lost, and nothing applied again.
    Receipt {
        request: Text,
        seq: u64,
        replayed: bool,
    },
    /// The session ended.
    Left,
    /// What joining would cost now (stage 011): see [`Peer::assess`].
    Described(Description),
}

/// Why the peer could not take an answer.
#[derive(Debug)]
pub enum PeerError {
    Refused(Refused),
    Decode(DecodeError),
    /// A chunk's bytes are not what its hash names.
    Damaged(Hash),
    /// A chunk that was not asked for.
    Unasked(Hash),
    /// The chunks did not read back as the revision the host named.
    Load(String),
    /// An answer that has no place now (chunks with no update before them).
    Unexpected,
}

impl std::fmt::Display for PeerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PeerError::Refused(why) => write!(f, "refused: {why}"),
            PeerError::Decode(e) => write!(f, "an answer could not be read: {e}"),
            PeerError::Damaged(h) => write!(f, "chunk {} is damaged", Revision(*h).short()),
            PeerError::Unasked(h) => write!(f, "chunk {} was not asked for", Revision(*h).short()),
            PeerError::Load(why) => write!(f, "the revision could not be read: {why}"),
            PeerError::Unexpected => f.write_str("an answer came out of turn"),
        }
    }
}

impl std::error::Error for PeerError {}

/// What a peer received, counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Received {
    /// Ops applied from updates.
    pub ops: usize,
    /// Chunks fetched, and their bytes.
    pub chunks: usize,
    pub chunk_bytes: usize,
}

/// A peer of one hosted document.
pub struct Peer {
    interest: Interest,
    session: Option<Pid>,
    role: Option<Role>,
    epoch: u64,
    doc: Option<Document>,
    tree: Option<Tree>,
    /// The revision the replica is at, with its log position.
    held: Option<(u64, Revision)>,
    /// The revision the host last named.
    target: Option<(u64, Revision)>,
    /// Every chunk the peer holds, by hash.
    chunks: HashMap<Hash, Vec<u8>>,
    /// Chunks asked for and not yet received.
    wanted: Vec<Hash>,
    /// A sync after a replica that could not be read was asked once already.
    resynced: bool,
    received: Received,
    /// Edits submitted and not yet receipted: request id, ops, the log position read at.
    drafts: Vec<(Text, Vec<DocOp>, u64)>,
}

impl Peer {
    /// A peer with nothing yet, interested in `interest`.
    pub fn new(interest: Interest) -> Peer {
        Peer {
            interest,
            session: None,
            role: None,
            epoch: 0,
            doc: None,
            tree: None,
            held: None,
            target: None,
            chunks: HashMap::new(),
            wanted: Vec::new(),
            resynced: false,
            received: Received::default(),
            drafts: Vec::new(),
        }
    }

    pub fn session(&self) -> Option<Pid> {
        self.session
    }

    pub fn role(&self) -> Option<Role> {
        self.role
    }

    /// The policy epoch of the session's grant when it opened.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// The replica, once it holds a revision.
    pub fn document(&self) -> Option<&Document> {
        self.doc.as_ref()
    }

    /// The revision the replica is at.
    pub fn revision(&self) -> Option<Revision> {
        self.held.map(|h| h.1)
    }

    /// The log position the replica's revision stands at: what an edit reads at.
    pub fn seen(&self) -> u64 {
        self.held.map_or(0, |h| h.0)
    }

    /// Every chunk held, by hash.
    pub fn chunks(&self) -> impl Iterator<Item = (&Hash, &Vec<u8>)> {
        self.chunks.iter()
    }

    /// What was received so far.
    pub fn received(&self) -> Received {
        self.received
    }

    /// The connection is gone: the session with it. The replica and its chunks stay, and the
    /// next join names the revision held.
    pub fn disconnect(&mut self) {
        self.session = None;
        self.wanted.clear();
    }

    /// Asks to open a session, redeeming `token` first when there is one.
    pub fn join(&self, token: Option<&Token>) -> Vec<u8> {
        self.enter(token, Terms::default())
    }

    /// Asks to open a session on `terms` (stage 011), redeeming `token` first when there is
    /// one. Sending the same bytes again after a lost welcome is the same join.
    pub fn enter(&self, token: Option<&Token>, terms: Terms) -> Vec<u8> {
        encode(&Ask::Join {
            token: token.map(|t| t.0),
            held: self.held,
            interest: self.interest.clone(),
            schema: SCHEMA,
            terms,
        })
    }

    /// Asks what joining would cost now, naming the revision held (stage 011).
    pub fn preflight(&self, token: Option<&Token>) -> Vec<u8> {
        encode(&Ask::Preflight {
            token: token.map(|t| t.0),
            held: self.held,
            schema: SCHEMA,
        })
    }

    /// What entering by `description` costs this peer, holding what it holds, and what it
    /// decides under `budget`: the join ask carries the decision with the request id
    /// `request`, and the network budget as the most chunk bytes the host may then need.
    pub fn assess(
        &self,
        description: &Description,
        token: Option<&Token>,
        request: &str,
        budget: &Budget,
    ) -> Assessment {
        let terms = |profile: Profile, live: bool| Terms {
            request: Some(Text::from(request)),
            profile,
            live,
            limit: Some(budget.network),
        };
        // The profile and the live switch are one byte each and the limit is fixed-width:
        // every join ask is this long, whatever the profile, the switch or the budget.
        let join = u64::try_from(self.enter(token, terms(Profile::Full, true)).len())
            .unwrap_or(u64::MAX);
        let cards: Vec<Card> = description
            .offers
            .iter()
            .map(|offer| self.card(description, offer, join))
            .collect();
        let admission = decide(&cards, budget);
        let join = admission
            .terms()
            .map(|(profile, live)| self.enter(token, terms(profile, live)));
        Assessment {
            cards,
            admission,
            join,
        }
    }

    /// The cost card of `offer`, for a join ask `join` bytes long.
    fn card(&self, description: &Description, offer: &Offer, join: u64) -> Card {
        let bytes = |v: &Vec<u8>| u64::try_from(v.len()).unwrap_or(u64::MAX);
        // The join ask and the welcome, each with its frame.
        let base = join
            .saturating_add(offer.welcome)
            .saturating_add(2 * FRAME);
        let mut gaps = vec![Gap::Rate, Gap::Decoded];
        let (download, most, reused, payload, largest, in_flight) = match &offer.missing {
            Some(list) => {
                let mut seen = HashSet::new();
                let mut wanted: Vec<(Hash, u64)> = Vec::new();
                let mut reused = 0u64;
                for (hash, size) in list {
                    if !seen.insert(*hash) {
                        continue;
                    }
                    let size = u64::from(*size);
                    if self.chunks.contains_key(hash) {
                        reused = reused.saturating_add(size);
                    } else {
                        wanted.push((*hash, size));
                    }
                }
                wanted.sort_unstable_by(|a, b| a.0.cmp(&b.0));
                let payload: u64 = wanted.iter().map(|w| w.1).sum();
                let largest = wanted.iter().map(|w| w.1).max().unwrap_or(0);
                let fetch = fetching(wanted);
                let most = base.saturating_add(fetch.up).saturating_add(fetch.down);
                // A replica the welcome's operations bring to the revision fetches nothing.
                let download = if offer.ops && self.doc.is_some() {
                    base
                } else {
                    most
                };
                (
                    Value::declared(download),
                    most,
                    reused,
                    payload,
                    largest,
                    fetch.largest,
                )
            }
            None => {
                gaps.push(Gap::Manifest);
                // Each chunk's hash in a fetch and in its answer, its length, and a round of
                // frames for every [`MAX_FETCH`] chunks or [`MAX_ANSWER`] bytes.
                let per_chunk = offer.missing_count.saturating_mul(32 + 32 + 4);
                let rounds = offer.missing_count / (MAX_FETCH as u64)
                    + offer.missing_bytes / (MAX_ANSWER as u64)
                    + 1;
                let most = base
                    .saturating_add(offer.missing_bytes)
                    .saturating_add(per_chunk)
                    .saturating_add(rounds.saturating_mul(2 * FRAME + 32));
                let in_flight = offer.missing_bytes.min(MAX_ANSWER as u64);
                (
                    Value::estimated(most),
                    most,
                    0,
                    offer.missing_bytes,
                    offer.largest,
                    in_flight,
                )
            }
        };
        let retained: u64 = self.chunks.values().map(bytes).sum();
        let decoded = offer
            .placements
            .saturating_mul(PLACEMENT_BYTES)
            .saturating_add(offer.definitions.saturating_mul(DEFINITION_BYTES));
        let memory = retained
            .saturating_add(payload)
            .saturating_add(decoded)
            .saturating_add(in_flight);
        let per_edit = match offer.push_bytes.checked_div(offer.pushes) {
            Some(each) => Value::measured(each.saturating_add(FRAME)),
            None => {
                gaps.push(Gap::Unmeasured);
                Value::estimated(EDIT_ESTIMATE)
            }
        };
        Card {
            role: description.role,
            profile: offer.profile,
            seq: description.seq,
            to: offer.to,
            chunks: offer.chunks,
            published: Value::declared(offer.chunk_bytes),
            reused: Value::verified(reused),
            payload,
            download,
            most,
            memory: Value::estimated(memory),
            per_edit,
            pushes: offer.pushes,
            left: description.left,
            largest,
            gaps,
        }
    }

    /// The edits submitted and not yet receipted.
    pub fn drafts(&self) -> usize {
        self.drafts.len()
    }

    /// Asks the host to accept `ops`, read at the replica's revision, keeping them as a draft
    /// until their receipt comes.
    pub fn submit(&mut self, request: &str, ops: Vec<DocOp>) -> Option<Vec<u8>> {
        let ask = self.edit(request, ops.clone())?;
        let request = Text::from(request);
        if !self.drafts.iter().any(|(r, _, _)| *r == request) {
            self.drafts.push((request, ops, self.seen()));
        }
        Some(ask)
    }

    /// The drafts' asks again, on the current session, each with its request id and the log
    /// position it was first read at. The caller decides to send them.
    pub fn retry(&self) -> Vec<Vec<u8>> {
        let Some(session) = self.session else {
            return Vec::new();
        };
        self.drafts
            .iter()
            .map(|(request, ops, seen)| {
                encode(&Ask::Edit {
                    session,
                    request: request.clone(),
                    seen: *seen,
                    ops: ops.clone(),
                })
            })
            .collect()
    }

    /// Drops the draft of `request` (refused, or given up).
    pub fn forget(&mut self, request: &str) {
        self.drafts.retain(|(r, _, _)| &**r != request);
    }

    /// Asks for what brings the replica to the current revision.
    pub fn sync(&self) -> Option<Vec<u8>> {
        Some(encode(&Ask::Sync {
            session: self.session?,
            held: self.held,
        }))
    }

    /// Asks the host to accept `ops`, read at the replica's revision.
    pub fn edit(&self, request: &str, ops: Vec<DocOp>) -> Option<Vec<u8>> {
        Some(encode(&Ask::Edit {
            session: self.session?,
            request: Text::from(request),
            seen: self.seen(),
            ops,
        }))
    }

    /// Asks to end the session.
    pub fn leave(&self) -> Option<Vec<u8>> {
        Some(encode(&Ask::Leave {
            session: self.session?,
        }))
    }

    /// Takes one answer or push from the host.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<Next, PeerError> {
        match decode::<Answer>(bytes).map_err(PeerError::Decode)? {
            Answer::Welcome {
                session,
                role,
                epoch,
                update,
            } => {
                self.session = Some(session);
                self.role = Some(role);
                self.epoch = epoch;
                self.resynced = false;
                self.update(update)
            }
            Answer::Update(update) => self.update(update),
            Answer::Chunks(blobs) => self.take_chunks(blobs),
            Answer::Receipt {
                request,
                seq,
                replayed,
            } => {
                self.drafts.retain(|(r, _, _)| *r != request);
                Ok(Next::Receipt {
                    request,
                    seq,
                    replayed,
                })
            }
            Answer::Described(description) => Ok(Next::Described(description)),
            Answer::Left => {
                self.session = None;
                Ok(Next::Left)
            }
            Answer::Refused(why) => {
                if matches!(why, Refused::Session | Refused::Revoked) {
                    self.session = None;
                }
                Err(PeerError::Refused(why))
            }
        }
    }

    fn update(&mut self, u: Update) -> Result<Next, PeerError> {
        self.target = Some((u.seq, u.to));
        if self.held.map(|h| h.1) == Some(u.to) {
            self.held = Some((u.seq, u.to));
            self.wanted.clear();
            return Ok(Next::Idle);
        }
        if let (Some(units), Some(doc), Some(tree)) =
            (&u.ops, self.doc.as_mut(), self.tree.as_mut())
        {
            let mut applied = 0;
            let mut whole = true;
            'units: for (_, unit) in units {
                for op in unit {
                    if op.apply(doc).is_err() {
                        whole = false;
                        break 'units;
                    }
                    tree.note(op);
                    applied += 1;
                }
            }
            self.received.ops += applied;
            if whole {
                let known = &self.chunks;
                let (revision, made) = tree.chunks(doc, &|h: &Hash| known.contains_key(h));
                self.chunks.extend(made);
                if revision == u.to {
                    self.held = Some((u.seq, u.to));
                    self.wanted.clear();
                    return Ok(Next::Idle);
                }
            }
        }
        let mut wanted: Vec<Hash> = u
            .missing
            .into_iter()
            .filter(|h| !self.chunks.contains_key(h))
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        self.wanted = wanted;
        if self.wanted.is_empty() {
            return self.settle();
        }
        self.fetch()
    }

    fn fetch(&self) -> Result<Next, PeerError> {
        let session = self.session.ok_or(PeerError::Unexpected)?;
        Ok(Next::Ask(encode(&Ask::Fetch {
            session,
            hashes: self.wanted.iter().take(MAX_FETCH).copied().collect(),
        })))
    }

    fn take_chunks(&mut self, blobs: Vec<(Hash, Vec<u8>)>) -> Result<Next, PeerError> {
        if self.target.is_none() {
            return Err(PeerError::Unexpected);
        }
        for (hash, bytes) in blobs {
            let Some(at) = self.wanted.iter().position(|w| *w == hash) else {
                return Err(PeerError::Unasked(hash));
            };
            if tree::digest(&bytes) != hash {
                return Err(PeerError::Damaged(hash));
            }
            self.wanted.swap_remove(at);
            self.received.chunks += 1;
            self.received.chunk_bytes += bytes.len();
            self.chunks.insert(hash, bytes);
        }
        if self.wanted.is_empty() {
            self.settle()
        } else {
            self.fetch()
        }
    }

    /// Reads the revision the host named back from the chunks held.
    fn settle(&mut self) -> Result<Next, PeerError> {
        let (seq, to) = self.target.ok_or(PeerError::Unexpected)?;
        let chunks = &self.chunks;
        let get = |h: &Hash| {
            chunks
                .get(h)
                .cloned()
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        };
        match tree::load(&get, &to) {
            Ok((doc, tree)) => {
                self.doc = Some(doc);
                self.tree = Some(tree);
                self.held = Some((seq, to));
                self.resynced = false;
                Ok(Next::Idle)
            }
            Err(e) if self.resynced || self.session.is_none() => {
                Err(PeerError::Load(e.to_string()))
            }
            Err(_) => {
                // The host took this replica to hold another revision than it does: ask again
                // naming none, and fetch only what is still missing.
                self.resynced = true;
                self.held = None;
                self.sync().map(Next::Ask).ok_or(PeerError::Unexpected)
            }
        }
    }
}
