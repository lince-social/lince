//! Reopening a package (06.M01, 06.W01): every blob is taken from the package first; only a blob
//! the package does not hold is asked of the network, through a [`Gate`]. With the network off
//! the gate refuses before anything is sent, so an offline open makes no remote request: the
//! gate counts what it was asked and what it sent, and the peer behind it counts what reached
//! it.
//!
//! A dependency the package does not hold, or holds damaged, is a [`Missing`] entry saying what
//! it is, how large, whether the scene needs it, why it is not there and what to do. A required
//! one leaves the package unusable ([`Opened::usable`]); an optional one leaves it partial, as
//! coverage that is visibly missing rather than silently fetched. Documents are read back through
//! the one store's tree ([`DocumentForm::load`]), so they open at the revision they were
//! exported at; tile payloads go through their checked decoder (stage 018's B15 rules) before
//! they count as opened.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt;
use std::io;

use lince_scene::doc::Document;
use lince_scene::ids::DocumentId;

use super::manifest::{Format, Manifest, ManifestError, PayloadEntry, Role};
use super::pack::{Index, RangeSource};
use super::{Blobs, CHUNK, DocumentForm, Hash, bytes_text, digest, short};

/// Whether the workspace may use the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Online,
    Offline,
}

/// A peer that serves blobs by digest.
pub trait Remote {
    fn fetch(&self, hash: &Hash) -> io::Result<Vec<u8>>;
}

/// Why the gate gave no blob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The network is off: nothing was sent.
    Offline,
    /// There is no peer to ask.
    NoPeer,
    /// The peer could not give it.
    Failed(String),
    /// The peer's bytes are not what the digest names.
    Damaged,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Offline => f.write_str("the network is off, so it was not requested"),
            Refused::NoPeer => f.write_str("no peer holds the package"),
            Refused::Failed(e) => write!(f, "the peer could not send it: {e}"),
            Refused::Damaged => f.write_str("the peer sent bytes that do not match its digest"),
        }
    }
}

/// The one way a package reaches the network: refused while offline, counted always.
pub struct Gate<'a> {
    access: Access,
    peer: Option<&'a dyn Remote>,
    asked: Cell<u64>,
    sent: Cell<u64>,
}

impl<'a> Gate<'a> {
    pub fn new(access: Access, peer: Option<&'a dyn Remote>) -> Gate<'a> {
        Gate {
            access,
            peer,
            asked: Cell::new(0),
            sent: Cell::new(0),
        }
    }

    /// The network off, no peer.
    pub fn offline() -> Gate<'static> {
        Gate::new(Access::Offline, None)
    }

    pub fn access(&self) -> Access {
        self.access
    }

    /// Requests the gate was asked to make.
    pub fn asked(&self) -> u64 {
        self.asked.get()
    }

    /// Requests the gate sent.
    pub fn sent(&self) -> u64 {
        self.sent.get()
    }

    /// Admits one request: counted, refused while offline.
    pub fn admit(&self) -> Result<(), Refused> {
        self.asked.set(self.asked.get() + 1);
        if self.access == Access::Offline {
            return Err(Refused::Offline);
        }
        self.sent.set(self.sent.get() + 1);
        Ok(())
    }

    /// A blob from the peer, checked against its digest.
    pub fn fetch(&self, hash: &Hash) -> Result<Vec<u8>, Refused> {
        if self.access == Access::Online && self.peer.is_none() {
            self.asked.set(self.asked.get() + 1);
            return Err(Refused::NoPeer);
        }
        self.admit()?;
        let peer = self.peer.ok_or(Refused::NoPeer)?;
        let bytes = peer
            .fetch(hash)
            .map_err(|e| Refused::Failed(e.to_string()))?;
        if digest(&bytes) != *hash {
            return Err(Refused::Damaged);
        }
        Ok(bytes)
    }

    /// A range from `source`, admitted by the gate.
    pub fn range(
        &self,
        source: &dyn RangeSource,
        offset: u64,
        len: u64,
    ) -> Result<Vec<u8>, Refused> {
        self.admit()?;
        source
            .read_range(offset, len)
            .map_err(|e| Refused::Failed(e.to_string()))
    }
}

/// A peer's pack read by ranges: its index once, then one range read a blob.
pub struct RemotePack<'a> {
    source: &'a dyn RangeSource,
    index: RefCell<Option<Index>>,
}

impl<'a> RemotePack<'a> {
    pub fn new(source: &'a dyn RangeSource) -> RemotePack<'a> {
        RemotePack {
            source,
            index: RefCell::new(None),
        }
    }
}

impl Remote for RemotePack<'_> {
    fn fetch(&self, hash: &Hash) -> io::Result<Vec<u8>> {
        let mut index = self.index.borrow_mut();
        if index.is_none() {
            let read = Index::read(self.source)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            *index = Some(read);
        }
        let entry = index
            .as_ref()
            .and_then(|i| i.locate(hash))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "the peer's pack lacks it"))?;
        self.source.read_range(entry.offset, entry.len)
    }
}

/// One document opened.
#[derive(Clone, Debug)]
pub struct OpenedDocument {
    pub id: DocumentId,
    pub name: String,
    pub role: Role,
    pub revision: Hash,
    pub document: Document,
}

/// One payload opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedPayload {
    pub name: String,
    pub level: u8,
    pub required: bool,
    pub len: u64,
    /// What reading it found ("1,089 vertices, 2,048 triangles", "checked").
    pub detail: String,
    /// Whether any chunk of it came through the gate.
    pub fetched: bool,
}

/// A dependency the package could not supply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub what: String,
    /// Its digest (a payload's, or a document's revision).
    pub hash: Hash,
    /// Its size, when the manifest says.
    pub bytes: Option<u64>,
    pub required: bool,
    pub why: String,
    pub action: String,
}

impl Missing {
    /// One line: what, how large, why, what to do.
    pub fn line(&self) -> String {
        let size = self
            .bytes
            .map(|b| format!(", {}", bytes_text(b)))
            .unwrap_or_default();
        format!(
            "{} {} ({}{size}): {}. {}",
            if self.required {
                "Missing required"
            } else {
                "Missing optional"
            },
            self.what,
            short(&self.hash),
            self.why,
            self.action
        )
    }
}

/// What reopening found.
#[derive(Clone, Debug)]
pub struct Opened {
    pub root: Hash,
    pub manifest: Manifest,
    pub documents: Vec<OpenedDocument>,
    pub payloads: Vec<OpenedPayload>,
    pub missing: Vec<Missing>,
    /// Requests the gate was asked to make while opening.
    pub asked: u64,
    /// Requests it sent.
    pub sent: u64,
}

impl Opened {
    /// The scene document and every required dependency are there.
    pub fn usable(&self) -> bool {
        self.scene().is_some() && self.missing.iter().all(|m| !m.required)
    }

    pub fn scene(&self) -> Option<&Document> {
        self.documents
            .iter()
            .find(|d| d.role == Role::Scene && d.id == self.manifest.scene)
            .map(|d| &d.document)
    }
}

/// Why a package could not be opened at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The manifest is not in the package (and could not be fetched).
    NoManifest { root: Hash, why: String },
    /// The manifest was refused.
    Manifest(ManifestError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::NoManifest { root, why } => write!(
                f,
                "the package's manifest {} is not in it: {why}",
                short(root)
            ),
            OpenError::Manifest(e) => write!(f, "the package's manifest was refused: {e}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// What to do about a dependency the gate did not give.
fn action(refused: &Refused) -> String {
    match refused {
        Refused::Offline => "Turn the network on and open the package again to fetch it from the peer that shared it, or ask for a package exported with it".into(),
        Refused::NoPeer | Refused::Failed(_) => "Ask the sender for a package that includes it, or export the scene again from a store that holds it".into(),
        Refused::Damaged => "The peer's copy is damaged: ask the sender to export the package again".into(),
    }
}

/// Opens the package in `blobs`, asking `gate` only for what it does not hold.
pub fn open(blobs: &dyn Blobs, gate: &Gate, form: &dyn DocumentForm) -> Result<Opened, OpenError> {
    let (asked0, sent0) = (gate.asked(), gate.sent());
    let fetched: RefCell<BTreeMap<Hash, Vec<u8>>> = RefCell::new(BTreeMap::new());
    // The package first, then the gate; what the gate gives is kept for the rest of the open.
    let take = |hash: &Hash| -> Result<(Vec<u8>, bool), Refused> {
        if let Some(bytes) = blobs.get(hash) {
            return Ok((bytes, false));
        }
        if let Some(bytes) = fetched.borrow().get(hash) {
            return Ok((bytes.clone(), true));
        }
        let bytes = gate.fetch(hash)?;
        fetched.borrow_mut().insert(*hash, bytes.clone());
        Ok((bytes, true))
    };
    let root = blobs.root();
    let manifest_bytes = take(&root)
        .map_err(|e| OpenError::NoManifest {
            root,
            why: e.to_string(),
        })?
        .0;
    let manifest = Manifest::decode(&manifest_bytes).map_err(OpenError::Manifest)?;
    let mut opened = Opened {
        root,
        manifest: manifest.clone(),
        documents: Vec::new(),
        payloads: Vec::new(),
        missing: Vec::new(),
        asked: 0,
        sent: 0,
    };
    for d in &manifest.documents {
        let what = format!("{} document {}", d.role.word(), d.name);
        let mut absent = 0usize;
        let mut reason = None;
        for chunk in &d.chunks {
            if let Err(e) = take(chunk) {
                absent += 1;
                if reason.is_none() {
                    reason = Some(e);
                }
            }
        }
        if let Some(refused) = reason {
            opened.missing.push(Missing {
                what,
                hash: d.revision,
                bytes: None,
                required: d.required,
                why: format!(
                    "{absent} of its {} chunks are not in the package; {refused}",
                    d.chunks.len()
                ),
                action: action(&refused),
            });
            continue;
        }
        let get = |hash: &Hash| -> io::Result<Vec<u8>> {
            take(hash)
                .map(|(bytes, _)| bytes)
                .map_err(|e| io::Error::new(io::ErrorKind::NotFound, e.to_string()))
        };
        match form.load(&get, &d.revision) {
            Ok(document) => opened.documents.push(OpenedDocument {
                id: d.id,
                name: d.name.clone(),
                role: d.role,
                revision: d.revision,
                document,
            }),
            Err(e) => opened.missing.push(Missing {
                what,
                hash: d.revision,
                bytes: None,
                required: d.required,
                why: format!("its chunks do not read back as the document: {e}"),
                action: "Ask the sender to export the package again".into(),
            }),
        }
    }
    for p in &manifest.payloads {
        match payload(p, &take) {
            Ok(done) => opened.payloads.push(done),
            Err((why, action)) => opened.missing.push(Missing {
                what: format!("payload {}", p.describe()),
                hash: p.hash,
                bytes: Some(p.len),
                required: p.required,
                why,
                action,
            }),
        }
    }
    opened.asked = gate.asked() - asked0;
    opened.sent = gate.sent() - sent0;
    Ok(opened)
}

/// Takes, joins, checks and reads one payload; on failure why and what to do.
fn payload(
    p: &PayloadEntry,
    take: &dyn Fn(&Hash) -> Result<(Vec<u8>, bool), Refused>,
) -> Result<OpenedPayload, (String, String)> {
    let names = p.blobs();
    let mut chunks = Vec::with_capacity(names.len());
    let mut absent = 0usize;
    let mut reason = None;
    let mut fetched = false;
    for name in &names {
        match take(name) {
            Ok((bytes, from_gate)) => {
                fetched |= from_gate;
                chunks.push(bytes);
            }
            Err(e) => {
                absent += 1;
                if reason.is_none() {
                    reason = Some(e);
                }
            }
        }
    }
    if let Some(refused) = reason {
        let why = if names.len() == 1 {
            format!("it is not in the package; {refused}")
        } else {
            format!(
                "{absent} of its {} chunks are not in the package; {refused}",
                names.len()
            )
        };
        return Err((why, action(&refused)));
    }
    // The chunks' lengths are checked before they are joined: no payload grows past its
    // manifest's length.
    let last = chunks.len().saturating_sub(1);
    let shaped = chunks
        .iter()
        .enumerate()
        .all(|(i, c)| names.len() == 1 || c.len() == CHUNK || (i == last && c.len() <= CHUNK));
    let total: u64 = chunks.iter().map(|c| c.len() as u64).sum();
    let damaged = || {
        (
            "its chunks do not join into the payload its digest names".to_string(),
            "Ask the sender to export the package again".to_string(),
        )
    };
    if !shaped || total != p.len {
        return Err(damaged());
    }
    let whole = if chunks.len() == 1 {
        chunks.pop().unwrap_or_default()
    } else {
        chunks.concat()
    };
    if digest(&whole) != p.hash {
        return Err(damaged());
    }
    let detail = match p.format {
        Format::Tile => match crate::tileset::payload::decode(&whole) {
            Ok(product) => format!(
                "{} vertices, {} triangles",
                product.vertices.len(),
                product.triangles()
            ),
            Err(e) => {
                return Err((
                    format!("the payload reader refused it: {e}"),
                    "Ask the sender to export the package again".into(),
                ));
            }
        },
        Format::Raw => "checked".into(),
    };
    Ok(OpenedPayload {
        name: p.name.clone(),
        level: p.level,
        required: p.required,
        len: p.len,
        detail,
        fetched,
    })
}
