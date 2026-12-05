//! A peer of a hosted tiny document (stage 010): its replica of the projection its grant
//! reads, what it asks the host, and how it checks what arrives.
//!
//! An update brings the replica forward by its ops when it has them: the peer applies them,
//! makes the chunks they produce itself and checks the revision it reaches against the one the
//! host named. Otherwise, or when the revisions differ, it fetches by hash only the chunks it
//! lacks of those the host listed, checks each against its BLAKE3 hash as it arrives, and reads
//! the revision back from its chunks, which checks every digest and the tree's shape again.
//! A chunk it did not ask for, or whose bytes are not its hash, is refused.

use std::collections::HashMap;
use std::io;

use lince_scene::doc::{DocOp, Document};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::host::MAX_FETCH;
use super::{Answer, Ask, Interest, Refused, Role, SCHEMA, Token, Update};
use crate::codec::{DecodeError, decode, encode};
use crate::model::codec::Hash;
use crate::model::tree::{self, Revision, Tree};

/// What the peer does next after an answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    /// Nothing: the replica is at the revision the host named.
    Idle,
    /// Send this ask (chunks still missing, or a sync after a replica that could not be read).
    Ask(Vec<u8>),
    /// An edit was accepted at log position `seq`.
    Receipt { request: Text, seq: u64 },
    /// The session ended.
    Left,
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
        encode(&Ask::Join {
            token: token.map(|t| t.0),
            held: self.held,
            interest: self.interest.clone(),
            schema: SCHEMA,
        })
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
            Answer::Receipt { request, seq } => Ok(Next::Receipt { request, seq }),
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
