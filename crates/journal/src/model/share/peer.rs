use std::collections::{HashMap, HashSet};
use std::io;

use lince_scene::doc::{DocOp, Document};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::cost::{
    Admission, Budget, Card, DEFINITION_BYTES, EDIT_ESTIMATE, FRAME, Gap, PLACEMENT_BYTES, Value,
    decide, fetching,
};
use super::host::{MAX_ANSWER, MAX_FETCH};
use super::{
    Answer, Ask, Description, Interest, Offer, Profile, Refused, Role, SCHEMA, Terms, Token, Update,
};
use crate::codec::{DecodeError, decode, encode};
use crate::model::codec::Hash;
use crate::model::tree::{self, Revision, Tree};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assessment {
    pub cards: Vec<Card>,
    pub admission: Admission,
    pub join: Option<Vec<u8>>,
}

impl Assessment {
    pub fn chosen(&self) -> Option<&Card> {
        let (profile, _) = self.admission.terms()?;
        self.cards.iter().find(|c| c.profile == profile)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Idle,
    Ask(Vec<u8>),
    Receipt {
        request: Text,
        seq: u64,
        replayed: bool,
    },
    Left,
    Described(Description),
}

#[derive(Debug)]
pub enum PeerError {
    Refused(Refused),
    Decode(DecodeError),
    Damaged(Hash),
    Unasked(Hash),
    Load(String),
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Received {
    pub ops: usize,
    pub chunks: usize,
    pub chunk_bytes: usize,
}

pub struct Peer {
    interest: Interest,
    session: Option<Pid>,
    role: Option<Role>,
    epoch: u64,
    doc: Option<Document>,
    tree: Option<Tree>,
    held: Option<(u64, Revision)>,
    target: Option<(u64, Revision)>,
    chunks: HashMap<Hash, Vec<u8>>,
    wanted: Vec<Hash>,
    resynced: bool,
    received: Received,
    drafts: Vec<(Text, Vec<DocOp>, u64)>,
}

impl Peer {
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

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn document(&self) -> Option<&Document> {
        self.doc.as_ref()
    }

    pub fn revision(&self) -> Option<Revision> {
        self.held.map(|h| h.1)
    }

    pub fn seen(&self) -> u64 {
        self.held.map_or(0, |h| h.0)
    }

    pub fn chunks(&self) -> impl Iterator<Item = (&Hash, &Vec<u8>)> {
        self.chunks.iter()
    }

    pub fn received(&self) -> Received {
        self.received
    }

    pub fn disconnect(&mut self) {
        self.session = None;
        self.wanted.clear();
    }

    pub fn join(&self, token: Option<&Token>) -> Vec<u8> {
        self.enter(token, Terms::default())
    }

    pub fn enter(&self, token: Option<&Token>, terms: Terms) -> Vec<u8> {
        encode(&Ask::Join {
            token: token.map(|t| t.0),
            held: self.held,
            interest: self.interest.clone(),
            schema: SCHEMA,
            terms,
        })
    }

    pub fn preflight(&self, token: Option<&Token>) -> Vec<u8> {
        encode(&Ask::Preflight {
            token: token.map(|t| t.0),
            held: self.held,
            schema: SCHEMA,
        })
    }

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
        let join =
            u64::try_from(self.enter(token, terms(Profile::Full, true)).len()).unwrap_or(u64::MAX);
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

    fn card(&self, description: &Description, offer: &Offer, join: u64) -> Card {
        let bytes = |v: &Vec<u8>| u64::try_from(v.len()).unwrap_or(u64::MAX);
        let base = join.saturating_add(offer.welcome).saturating_add(2 * FRAME);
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
                wanted.sort_unstable_by_key(|entry| entry.0);
                let payload: u64 = wanted.iter().map(|w| w.1).sum();
                let largest = wanted.iter().map(|w| w.1).max().unwrap_or(0);
                let fetch = fetching(wanted);
                let most = base.saturating_add(fetch.up).saturating_add(fetch.down);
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

    pub fn drafts(&self) -> usize {
        self.drafts.len()
    }

    pub fn submit(&mut self, request: &str, ops: Vec<DocOp>) -> Option<Vec<u8>> {
        let ask = self.edit(request, ops.clone())?;
        let request = Text::from(request);
        if !self.drafts.iter().any(|(r, _, _)| *r == request) {
            self.drafts.push((request, ops, self.seen()));
        }
        Some(ask)
    }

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

    pub fn forget(&mut self, request: &str) {
        self.drafts.retain(|(r, _, _)| &**r != request);
    }

    pub fn sync(&self) -> Option<Vec<u8>> {
        Some(encode(&Ask::Sync {
            session: self.session?,
            held: self.held,
        }))
    }

    pub fn edit(&self, request: &str, ops: Vec<DocOp>) -> Option<Vec<u8>> {
        Some(encode(&Ask::Edit {
            session: self.session?,
            request: Text::from(request),
            seen: self.seen(),
            ops,
        }))
    }

    pub fn leave(&self) -> Option<Vec<u8>> {
        Some(encode(&Ask::Leave {
            session: self.session?,
        }))
    }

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
                self.resynced = true;
                self.held = None;
                self.sync().map(Next::Ask).ok_or(PeerError::Unexpected)
            }
        }
    }
}
