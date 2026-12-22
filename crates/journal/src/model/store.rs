//! A model document on the one store (M1.R1, M1.R2, D02.1, D02.9): one append-only log of
//! checksummed records, content-addressed snapshots, recovery from the newest snapshot plus the
//! log after it.
//!
//! An [`Edit`] is applied to the store's copy of the document, framed as one record (its log
//! position, the edit, the revision it produced) and appended: one record, one frame, so a
//! crash leaves an edit whole or absent. [`ModelStore::commit`] makes everything appended
//! durable with one sync and acknowledges it: edits submitted together share that sync (group
//! commit). The record is the edit's receipt; the request-id index is rebuilt in memory at
//! open, and a retry of an acknowledged request returns its receipt and writes nothing.
//!
//! A snapshot writes the chunks of the document's tree that are not stored yet, a chunk of the
//! receipts, and a small root file naming both, last. The log segments a kept snapshot covers
//! are then removed. Chunks are never removed here (collection from pinned roots is M1.R9).
//!
//! Layout of the store's directory: the journal's segments, snapshot roots and lock
//! ([`DirStorage`]) and a `chunks` directory ([`DirChunks`]).
//!
//! **Acceptance** (stage 005d, [`super::accept`]): the store keeps the log position that last
//! wrote each field. An edit submitted with a [`Guard`] applies only when no field it read was
//! written after it read it, or, in the coarse form, when the whole document is still at the
//! revision it names; otherwise it is refused as a conflict and nothing is written. Each
//! acknowledged edit then publishes one [`ChangeSet`] to the subscribers. Field versions are
//! kept in memory and rebuilt at open from the log after the snapshot recovery starts from: a
//! field not written since then has that snapshot's position as its version.
//!
//! **Source roots** (Ailuros Authoring, [`super::sources`]): an edit accepted with
//! [`ModelStore::accept_sourced`] stores the bytes of every source file it changes as immutable
//! blobs and a root naming every file the revision holds, then names that root in its own log
//! record. Every later edit names the same root until another source edit, so each receipt says
//! which scene revision and which exact files go together ([`ModelStore::sources_at`]).

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::{Arc, mpsc};

use lince_scene::doc::{self, DocError, DocOp, Document, Field};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::accept::{ChangeSet, Changed, Guard, Shared};
use super::chunks::{Chunks, DirChunks};
use super::codec::{
    Edit, Hash, get_hash, get_optional_hash, get_record, put_hash, put_optional_hash, put_record,
};
use super::sources::{self, SourceChange, SourceRoot};
use super::tree::{self, RECEIPTS, RECEIPTS_DETAILED, RECEIPTS_SOURCED, Revision, Tree};
use crate::codec::{Codec, DecodeError, Decoded, Reader, Writer};
use crate::frame::{self, Frames, Step};
use crate::storage::{DirStorage, Storage};

/// Acknowledged edits since the last snapshot after which [`ModelStore::snapshot_due`] says so.
pub const SNAPSHOT_EVERY: u64 = 1_024;
/// Snapshots kept, newest first: recovery falls back to the older one.
pub const KEEP_SNAPSHOTS: usize = 2;
/// The longest request id, in bytes.
pub const MAX_REQUEST: usize = 128;
/// The longest detail a client records beside an edit for its receipt, in bytes.
pub const MAX_DETAIL: usize = 4_096;

const ROOT_MAGIC: [u8; 8] = *b"LINCEMDL";
const ROOT_FORMAT: u32 = 1;
/// Magic, format, log position, revision, receipts chunk, checksum.
const ROOT_LEN: usize = 8 + 4 + 8 + 32 + 32 + 4;

/// The receipt of an acknowledged edit: what its log record says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub request: Text,
    pub actor: Option<Pid>,
    /// The edit's position in the log.
    pub seq: u64,
    /// The revision the edit produced.
    pub revision: Revision,
    /// The digest of the edit: a retry must be the same edit.
    pub digest: Hash,
    /// What the client recorded beside the edit, given back with its receipt (02.T13: the
    /// Scene document's receipt of a command, with its actor's provenance and its effect).
    pub detail: Option<Text>,
    /// The source root the edit left ([`super::sources`]): the files that go with `revision`.
    /// `None` until a first source edit.
    pub sources: Option<Hash>,
}

/// A receipt as a snapshot of stage 005b kept it: no detail.
fn receipt_v1(r: &mut Reader<'_>) -> Decoded<Receipt> {
    Ok(Receipt {
        request: r.text()?,
        actor: r.get()?,
        seq: r.var()?,
        revision: Revision(get_hash(r)?),
        digest: get_hash(r)?,
        detail: None,
        sources: None,
    })
}

/// A receipt as a snapshot of 02.T13 kept it: a detail, no source root.
fn receipt_v2(r: &mut Reader<'_>) -> Decoded<Receipt> {
    let mut receipt = receipt_v1(r)?;
    receipt.detail = r.get()?;
    Ok(receipt)
}

impl Codec for Receipt {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.request);
        w.put(&self.actor);
        w.var(self.seq);
        put_hash(w, &self.revision.0);
        put_hash(w, &self.digest);
        w.put(&self.detail);
        put_optional_hash(w, self.sources.as_ref());
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let mut receipt = receipt_v2(r)?;
        receipt.sources = get_optional_hash(r)?;
        Ok(receipt)
    }
}

/// What submitting an edit did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Submitted {
    /// Applied and appended as entry `seq`, `bytes` long with its frame; acknowledged by the
    /// next commit.
    Appended { seq: u64, bytes: usize },
    /// The same request is appended already and waits for the next commit.
    Waiting { seq: u64 },
    /// The request was acknowledged before: its receipt, and nothing was written.
    Replayed(Receipt),
}

/// An acknowledged edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accepted {
    pub receipt: Receipt,
    /// A retry: the receipt was recorded before, and nothing was written now.
    pub replayed: bool,
    /// Bytes appended to the log for it, with the frame.
    pub bytes: usize,
}

/// Why an edit was not taken. The document is unchanged.
#[derive(Debug)]
pub enum Refusal {
    /// The request id is empty, longer than [`MAX_REQUEST`] or not plain text.
    Request,
    /// The request id belongs to another edit or actor, entry `seq`.
    Reused { seq: u64 },
    /// Op `index` of the edit was refused.
    Op { index: usize, error: DocError },
    /// Fields the edit read were written after it read them (stage 005d).
    Conflict { changed: Vec<Changed> },
    /// The coarse form: the whole document is no longer at the revision the edit expects.
    Stale {
        expected: Revision,
        current: Revision,
    },
    /// The disk refused the write.
    Disk(io::Error),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Request => write!(f, "a request id is 1 to {MAX_REQUEST} bytes of plain text"),
            Refusal::Reused { seq } => {
                write!(f, "the request id belongs to another edit (entry {seq})")
            }
            Refusal::Op { index, error } => {
                write!(f, "op {index} of the edit was refused: {error}")
            }
            Refusal::Conflict { changed } if changed.len() == 1 => {
                f.write_str("a field the edit read changed since it read it")
            }
            Refusal::Conflict { changed } => write!(
                f,
                "{} fields the edit read changed since it read them",
                changed.len()
            ),
            Refusal::Stale { expected, current } => write!(
                f,
                "the document is at revision {}, not {}",
                current.short(),
                expected.short()
            ),
            Refusal::Disk(e) => write!(f, "the disk refused the write: {e}"),
        }
    }
}

impl std::error::Error for Refusal {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Refusal::Op { error, .. } => Some(error),
            Refusal::Disk(e) => Some(e),
            Refusal::Request
            | Refusal::Reused { .. }
            | Refusal::Conflict { .. }
            | Refusal::Stale { .. } => None,
        }
    }
}

/// What recovery found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opened {
    /// The log position of the snapshot recovery started from.
    pub snapshot: u64,
    /// Edits applied after it.
    pub replayed: u64,
    /// The newest log segment ends in a record cut short, which was dropped.
    pub torn_tail: bool,
    /// Bytes of that record.
    pub dropped_bytes: usize,
    /// What was damaged or skipped, in words. Empty after an ordinary crash.
    pub notices: Vec<String>,
}

/// An edit applied to the store's copy and framed, not yet appended.
struct Staged {
    bytes: Vec<u8>,
    receipt: Receipt,
    inverses: Vec<DocOp>,
    previous: Revision,
    /// The versions its writes replaced, to put back if the disk refuses it.
    versions: Vec<(Field, Option<u64>)>,
    /// The source root before it.
    previous_sources: Option<Hash>,
    change: Shared,
}

/// A model document on the one store.
pub struct ModelStore<S: Storage = DirStorage, C: Chunks = DirChunks> {
    storage: S,
    chunks: C,
    doc: Document,
    tree: Tree,
    revision: Revision,
    /// The source root the newest edit left ([`super::sources`]).
    sources: Option<Hash>,
    /// Acknowledged edits by request id.
    receipts: HashMap<Text, Receipt>,
    /// Appended edits waiting for the next commit, in log order, with their change sets.
    pending: Vec<(Receipt, Shared)>,
    /// The log position that last wrote each field written since `floor`.
    versions: HashMap<Field, u64>,
    /// The version of a field not in `versions`: the snapshot recovery started from.
    floor: u64,
    /// Where change sets go.
    subscribers: Vec<mpsc::Sender<Shared>>,
    next_seq: u64,
    snapshots: Vec<u64>,
    segments: Vec<u64>,
    since_snapshot: u64,
}

impl<S: Storage, C: Chunks> fmt::Debug for ModelStore<S, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelStore")
            .field("revision", &self.revision)
            .field("next_seq", &self.next_seq)
            .field("snapshots", &self.snapshots)
            .field("segments", &self.segments)
            .finish_non_exhaustive()
    }
}

fn invalid(message: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

fn root_bytes(seq: u64, revision: &Revision, receipts: &Hash) -> Vec<u8> {
    let mut out = Vec::with_capacity(ROOT_LEN);
    out.extend_from_slice(&ROOT_MAGIC);
    out.extend_from_slice(&ROOT_FORMAT.to_le_bytes());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&revision.0);
    out.extend_from_slice(receipts);
    let crc = frame::crc32c(&[&out]);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

/// The log position, revision and receipts chunk a snapshot root names, if it is whole.
fn read_root(bytes: &[u8]) -> Option<(u64, Revision, Hash)> {
    if bytes.len() != ROOT_LEN || bytes[..8] != ROOT_MAGIC {
        return None;
    }
    let crc = u32::from_le_bytes(bytes[ROOT_LEN - 4..].try_into().ok()?);
    let format = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    if frame::crc32c(&[&bytes[..ROOT_LEN - 4]]) != crc || format != ROOT_FORMAT {
        return None;
    }
    Some((
        u64::from_le_bytes(bytes[12..20].try_into().ok()?),
        Revision(bytes[20..52].try_into().ok()?),
        bytes[52..84].try_into().ok()?,
    ))
}

type GetChunk<'a> = &'a dyn Fn(&Hash) -> io::Result<Vec<u8>>;

fn load_receipts(get: GetChunk<'_>, hash: &Hash) -> Result<HashMap<Text, Receipt>, String> {
    let bytes = tree::read_chunk(get, hash).map_err(|e| e.to_string())?;
    let mut r = Reader::new(&bytes);
    let receipts = (|| -> Decoded<Vec<Receipt>> {
        let kind = r.u8()?;
        if !matches!(kind, RECEIPTS | RECEIPTS_DETAILED | RECEIPTS_SOURCED) {
            return Err(DecodeError::Tag {
                what: "receipts chunk",
                tag: kind,
            });
        }
        let n = r.count(1)?;
        let out = (0..n)
            .map(|_| {
                match kind {
                    RECEIPTS_SOURCED => Receipt::get(&mut r),
                    RECEIPTS_DETAILED => receipt_v2(&mut r),
                    _ => receipt_v1(&mut r),
                }
            })
            .collect::<Decoded<Vec<_>>>()?;
        r.finish()?;
        Ok(out)
    })()
    .map_err(|e| format!("its receipts could not be decoded: {e}"))?;
    Ok(receipts
        .into_iter()
        .map(|r| (r.request.clone(), r))
        .collect())
}

/// What a snapshot holds: the document, its tree and revision, and the receipts.
type Loaded = (Document, Tree, Revision, HashMap<Text, Receipt>);

fn load_snapshot(storage: &dyn Storage, get: GetChunk<'_>, seq: u64) -> Result<Loaded, String> {
    let bytes = storage.read_snapshot(seq).map_err(|e| e.to_string())?;
    let (at, revision, receipts) = read_root(&bytes).ok_or("its root is damaged")?;
    if at != seq {
        return Err(format!("its root names entry {at}"));
    }
    let (doc, tree) = tree::load(get, &revision).map_err(|e| e.to_string())?;
    Ok((doc, tree, revision, load_receipts(get, &receipts)?))
}

fn valid_request(request: &str) -> bool {
    !request.is_empty() && request.len() <= MAX_REQUEST && !request.chars().any(char::is_control)
}

impl ModelStore<DirStorage, DirChunks> {
    /// A new store in the directory `dir`, which holds no store yet, starting from `doc`.
    pub fn create_dir(dir: &Path, doc: Document) -> io::Result<Self> {
        Self::create(
            DirStorage::open(dir)?,
            DirChunks::open(&dir.join("chunks"))?,
            doc,
        )
    }

    /// Opens the store in the directory `dir` and recovers its document.
    pub fn open_dir(dir: &Path) -> io::Result<(Self, Opened)> {
        Self::open(
            DirStorage::open(dir)?,
            DirChunks::open(&dir.join("chunks"))?,
        )
    }
}

impl<S: Storage, C: Chunks> ModelStore<S, C> {
    /// A new store starting from `doc`, written as the snapshot at log position 0: how a
    /// document imported from the first format, or generated, comes to the one store.
    pub fn create(storage: S, chunks: C, doc: Document) -> io::Result<Self> {
        let listing = storage.list()?;
        if !listing.snapshots.is_empty() || !listing.segments.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "a model store is here already",
            ));
        }
        doc.validate().map_err(invalid)?;
        let mut tree = Tree::of(&doc);
        let revision = tree.revision(&doc);
        let mut store = ModelStore {
            storage,
            chunks,
            doc,
            tree,
            revision,
            sources: None,
            receipts: HashMap::new(),
            pending: Vec::new(),
            versions: HashMap::new(),
            floor: 0,
            subscribers: Vec::new(),
            next_seq: 1,
            snapshots: Vec::new(),
            segments: Vec::new(),
            since_snapshot: 0,
        };
        store.write_snapshot(0)?;
        store.snapshots.push(0);
        store.begin_segment(1)?;
        Ok(store)
    }

    /// Recovers the document: the newest snapshot that reads back whole, then every edit the
    /// log holds after it. A record cut short at the end of the log is dropped; nothing of it
    /// applies. New edits go to a fresh segment.
    pub fn open(storage: S, chunks: C) -> io::Result<(Self, Opened)> {
        let listing = storage.list()?;
        let mut opened = Opened::default();
        let get = |h: &Hash| chunks.get(h);
        let mut base = None;
        for &seq in listing.snapshots.iter().rev() {
            match load_snapshot(&storage, &get, seq) {
                Ok(loaded) => {
                    base = Some((seq, loaded));
                    break;
                }
                Err(why) => opened
                    .notices
                    .push(format!("snapshot {seq} could not be read: {why}")),
            }
        }
        let Some((snapshot, (mut doc, mut tree, mut revision, mut receipts))) = base else {
            return Err(invalid("no snapshot of the model document could be read"));
        };
        opened.snapshot = snapshot;
        let mut next_seq = snapshot + 1;
        let mut expected = snapshot + 1;
        let mut versions: HashMap<Field, u64> = HashMap::new();
        for &segment in &listing.segments {
            let bytes = match storage.read_segment(segment) {
                Ok(bytes) => bytes,
                Err(e) => {
                    opened
                        .notices
                        .push(format!("log segment {segment} could not be read: {e}"));
                    continue;
                }
            };
            match frame::read_segment_header(&bytes) {
                Some(header) => next_seq = next_seq.max(header),
                None if bytes.len() <= frame::SEGMENT_HEADER => continue,
                None => opened.notices.push(format!(
                    "the header of log segment {segment} is damaged; its records were read anyway"
                )),
            }
            let mut whole = false;
            let mut torn = None;
            for step in Frames::new(&bytes, frame::SEGMENT_HEADER) {
                let payload = match step {
                    Step::Frame { payload, .. } => payload,
                    Step::Skipped { from, to } => {
                        opened.notices.push(format!(
                            "bytes {from}–{to} of log segment {segment} were damaged and skipped"
                        ));
                        continue;
                    }
                    Step::Torn { at } => {
                        torn = Some(bytes.len() - at);
                        continue;
                    }
                };
                whole = true;
                let Ok((seq, rest)) = get_record(payload) else {
                    opened.notices.push(format!(
                        "a record of log segment {segment} could not be read"
                    ));
                    continue;
                };
                next_seq = next_seq.max(seq + 1);
                if seq <= snapshot {
                    continue;
                }
                if seq < expected {
                    opened.notices.push(format!(
                        "entry {seq} appears twice; the later copy was ignored"
                    ));
                    continue;
                }
                if seq > expected {
                    opened
                        .notices
                        .push(format!("entries {expected}–{} are missing", seq - 1));
                }
                expected = seq + 1;
                let (edit, recorded, detail, sources) = match rest {
                    Ok(parts) => parts,
                    Err(e) => {
                        opened.notices.push(format!("entry {seq} was skipped: {e}"));
                        continue;
                    }
                };
                if let Err((index, e)) = doc::apply_all(&mut doc, &edit.ops) {
                    opened
                        .notices
                        .push(format!("entry {seq} could not be applied: op {index}: {e}"));
                    continue;
                }
                for op in &edit.ops {
                    tree.note(op);
                }
                for field in doc::field::writes(&edit.ops) {
                    versions.insert(field, seq);
                }
                revision = tree.revision(&doc);
                if revision.0 != recorded {
                    opened.notices.push(format!(
                        "entry {seq} gave another revision than it recorded"
                    ));
                }
                let digest = edit.digest();
                receipts.insert(
                    edit.request.clone(),
                    Receipt {
                        request: edit.request,
                        actor: edit.actor,
                        seq,
                        revision,
                        digest,
                        detail,
                        sources,
                    },
                );
                opened.replayed += 1;
            }
            if whole || torn.is_some() {
                opened.torn_tail = torn.is_some();
                opened.dropped_bytes = torn.unwrap_or(0);
            }
        }
        let snapshots = listing
            .snapshots
            .iter()
            .copied()
            .filter(|s| *s <= snapshot)
            .collect();
        // The newest edit's source root is the store's; its files must all be readable.
        let sources = receipts
            .values()
            .max_by_key(|r| r.seq)
            .and_then(|r| r.sources);
        if let Some(root) = &sources {
            let get = |h: &Hash| chunks.get(h);
            let missing = sources::read_root(&get, root).map(|files| {
                files
                    .into_iter()
                    .filter(|(_, blob)| !chunks.has(blob))
                    .map(|(path, _)| path.to_string())
                    .collect::<Vec<_>>()
            });
            match missing {
                Ok(missing) if missing.is_empty() => {}
                Ok(missing) => opened.notices.push(format!(
                    "the newest source root names files whose bytes are not stored: {}",
                    missing.join(", ")
                )),
                Err(e) => opened
                    .notices
                    .push(format!("the newest source root could not be read: {e}")),
            }
        }
        let mut store = ModelStore {
            storage,
            chunks,
            doc,
            tree,
            revision,
            sources,
            receipts,
            pending: Vec::new(),
            versions,
            floor: snapshot,
            subscribers: Vec::new(),
            next_seq,
            snapshots,
            segments: listing.segments,
            since_snapshot: opened.replayed,
        };
        store.begin_segment(next_seq).map_err(|e| {
            io::Error::new(e.kind(), format!("a new log segment could not begin: {e}"))
        })?;
        Ok((store, opened))
    }

    /// The store's copy of the document, with every edit submitted so far.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// The revision of [`ModelStore::document`].
    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// The log position the next edit takes.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// The receipt of an acknowledged request.
    pub fn receipt(&self, request: &str) -> Option<&Receipt> {
        self.receipts.get(request)
    }

    /// Every acknowledged receipt, in no particular order.
    pub fn receipts(&self) -> impl Iterator<Item = &Receipt> {
        self.receipts.values()
    }

    /// The receipt of the edit at log position `seq`, acknowledged or waiting for the next
    /// commit, if this store still knows it.
    pub fn receipt_at(&self, seq: u64) -> Option<&Receipt> {
        self.pending
            .iter()
            .map(|(r, _)| r)
            .find(|r| r.seq == seq)
            .or_else(|| self.receipts.values().find(|r| r.seq == seq))
    }

    /// The log position of the newest edit applied: what an edit read now reads at.
    pub fn seen(&self) -> u64 {
        self.next_seq - 1
    }

    /// The version of `field`: the log position of the edit that last wrote it (for a field
    /// not written since recovery's snapshot, that snapshot's position).
    pub fn version(&self, field: &Field) -> u64 {
        self.versions.get(field).copied().unwrap_or(self.floor)
    }

    /// A receiver of the change set of every edit acknowledged from now on, in log order.
    /// Dropping it unsubscribes.
    pub fn subscribe(&mut self) -> mpsc::Receiver<Shared> {
        let (tx, rx) = mpsc::channel();
        self.subscribers.push(tx);
        rx
    }

    /// Checks `guard` against the document as it is now: every field read unchanged since it
    /// was read, and the revision, if one is named, the current one.
    pub fn check(&self, guard: &Guard) -> Result<(), Refusal> {
        if let Some(expected) = guard.revision
            && expected != self.revision
        {
            return Err(Refusal::Stale {
                expected,
                current: self.revision,
            });
        }
        let changed: Vec<Changed> = guard
            .reads
            .iter()
            .filter_map(|read| {
                let by = self.version(&read.field);
                (by > read.seen).then(|| Changed {
                    field: read.field.clone(),
                    seen: read.seen,
                    by,
                })
            })
            .collect();
        if changed.is_empty() {
            Ok(())
        } else {
            Err(Refusal::Conflict { changed })
        }
    }

    /// Whether enough edits were acknowledged since the last snapshot to write another.
    pub fn snapshot_due(&self) -> bool {
        self.since_snapshot >= SNAPSHOT_EVERY
    }

    /// Applies `edit` and appends its record, without waiting for the disk; the next
    /// [`ModelStore::commit`] acknowledges it. A request acknowledged before is not applied
    /// again: its receipt comes back and nothing is written.
    pub fn submit(&mut self, edit: &Edit) -> Result<Submitted, Refusal> {
        self.submit_guarded(edit, &Guard::default())
    }

    /// [`ModelStore::submit`] for an edit that stands on `guard`: applied only when no field it
    /// read changed since it read it (and the document is at the revision it names, if it names
    /// one); otherwise refused as a conflict, and nothing is written. A retry of an acknowledged
    /// request returns its receipt whatever changed since.
    pub fn submit_guarded(&mut self, edit: &Edit, guard: &Guard) -> Result<Submitted, Refusal> {
        self.submit_detailed(edit, guard, None)
    }

    /// [`ModelStore::submit_guarded`] with `detail` recorded beside the edit, in the same
    /// record, and given back with its receipt (at most [`MAX_DETAIL`] bytes). A retry returns
    /// the receipt with the detail first recorded.
    pub fn submit_detailed(
        &mut self,
        edit: &Edit,
        guard: &Guard,
        detail: Option<Text>,
    ) -> Result<Submitted, Refusal> {
        if !valid_request(&edit.request) || detail.as_ref().is_some_and(|d| d.len() > MAX_DETAIL) {
            return Err(Refusal::Request);
        }
        let digest = edit.digest();
        let known = self
            .receipts
            .get(&edit.request)
            .map(|r| (r, true))
            .or_else(|| {
                self.pending
                    .iter()
                    .map(|(r, _)| r)
                    .find(|r| r.request == edit.request)
                    .map(|r| (r, false))
            });
        if let Some((receipt, acknowledged)) = known {
            return match (receipt.digest == digest, acknowledged) {
                (false, _) => Err(Refusal::Reused { seq: receipt.seq }),
                (true, true) => Ok(Submitted::Replayed(receipt.clone())),
                (true, false) => Ok(Submitted::Waiting { seq: receipt.seq }),
            };
        }
        self.check(guard)?;
        let staged = self.stage(edit, digest, detail, self.sources)?;
        if let Err(e) = self.storage.append(&staged.bytes) {
            self.unstage(&staged);
            return Err(Refusal::Disk(e));
        }
        let seq = staged.receipt.seq;
        self.next_seq += 1;
        self.pending.push((staged.receipt, staged.change));
        Ok(Submitted::Appended {
            seq,
            bytes: staged.bytes.len(),
        })
    }

    /// Makes every appended edit durable with one sync, and acknowledges them: their receipts,
    /// in log order. On an error nothing new is acknowledged; a later commit syncs again.
    pub fn commit(&mut self) -> io::Result<Vec<Receipt>> {
        if self.pending.is_empty() {
            return Ok(Vec::new());
        }
        self.storage.sync()?;
        let acknowledged = std::mem::take(&mut self.pending);
        let mut receipts = Vec::with_capacity(acknowledged.len());
        for (receipt, change) in acknowledged {
            self.receipts
                .insert(receipt.request.clone(), receipt.clone());
            self.subscribers
                .retain(|s| s.send(Arc::clone(&change)).is_ok());
            receipts.push(receipt);
        }
        self.since_snapshot += receipts.len() as u64;
        Ok(receipts)
    }

    /// Submits `edit` and commits: its receipt once it is durable.
    pub fn accept(&mut self, edit: &Edit) -> Result<Accepted, Refusal> {
        self.accept_guarded(edit, &Guard::default())
    }

    /// Submits `edit` on `guard` and commits: its receipt once it is durable.
    pub fn accept_guarded(&mut self, edit: &Edit, guard: &Guard) -> Result<Accepted, Refusal> {
        self.accept_detailed(edit, guard, None)
    }

    /// [`ModelStore::accept_guarded`] with `detail` recorded beside the edit
    /// ([`ModelStore::submit_detailed`]).
    pub fn accept_detailed(
        &mut self,
        edit: &Edit,
        guard: &Guard,
        detail: Option<Text>,
    ) -> Result<Accepted, Refusal> {
        let bytes = match self.submit_detailed(edit, guard, detail)? {
            Submitted::Replayed(receipt) => {
                return Ok(Accepted {
                    receipt,
                    replayed: true,
                    bytes: 0,
                });
            }
            Submitted::Waiting { .. } => 0,
            Submitted::Appended { bytes, .. } => bytes,
        };
        self.commit().map_err(Refusal::Disk)?;
        let receipt = self
            .receipts
            .get(&edit.request)
            .cloned()
            .ok_or_else(|| Refusal::Disk(io::Error::other("the receipt was not recorded")))?;
        Ok(Accepted {
            receipt,
            replayed: false,
            bytes,
        })
    }

    /// [`ModelStore::accept_guarded`] with the source files the edit changes: each changed file's
    /// bytes are stored as an immutable blob, a new source root naming every file of the
    /// revision is stored, and both are durable before the log record that names the root is
    /// appended. The edit's receipt then names the scene revision and that root together. A
    /// change of `None` removes the file from the root; no change keeps the current root.
    pub fn accept_sourced(
        &mut self,
        edit: &Edit,
        guard: &Guard,
        changes: &[SourceChange],
    ) -> Result<Accepted, Refusal> {
        if changes.is_empty() {
            return self.accept_guarded(edit, guard);
        }
        if changes.iter().any(|(path, _)| path.is_empty() || path.chars().any(char::is_control)) {
            return Err(Refusal::Request);
        }
        self.accept_changes(edit, guard, |store| {
            let current = store.source_files().map_err(Refusal::Disk)?;
            let (next, blobs) = sources::apply(current, changes);
            Ok(sources::Prepared {
                root: sources::root_chunk(&next),
                blobs,
            })
        })
    }

    /// Publish a guarded edit and the affected files, omitting unchanged
    /// files. Read and check the current root once for both operations.
    /// No cached root or preview survives the exclusive store borrow.
    /// The affected paths are the sorted keys of the editor's change set.
    pub fn accept_members(
        &mut self,
        edit: &Edit,
        guard: &Guard,
        members: &[(&str, Option<&[u8]>)],
    ) -> Result<Accepted, Refusal> {
        if members.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            || members.iter().any(|(p, _)| p.is_empty() || p.chars().any(char::is_control))
        {
            return Err(Refusal::Request);
        }
        let prepared =
            sources::prepare_members(&|h| self.chunks.get(h), self.sources.as_ref(), members)
                .map_err(|e| Refusal::Disk(invalid(e)))?;
        let Some(prepared) = prepared else {
            return self.accept_guarded(edit, guard);
        };
        self.accept_changes(edit, guard, |_| Ok(prepared))
    }

    fn accept_changes(
        &mut self,
        edit: &Edit,
        guard: &Guard,
        prepare: impl FnOnce(&Self) -> Result<sources::Prepared, Refusal>,
    ) -> Result<Accepted, Refusal> {
        if !valid_request(&edit.request) {
            return Err(Refusal::Request);
        }
        let digest = edit.digest();
        let known = self
            .receipts
            .get(&edit.request)
            .or_else(|| {
                self.pending
                    .iter()
                    .map(|(r, _)| r)
                    .find(|r| r.request == edit.request)
            })
            .map(|r| (r.seq, r.digest));
        if let Some((seq, known)) = known {
            // A retry of a recorded request is the receipt already given, after the commit any
            // waiting edit still needs; a request reused for another edit is refused.
            if known != digest {
                return Err(Refusal::Reused { seq });
            }
            self.commit().map_err(Refusal::Disk)?;
            let receipt = self
                .receipts
                .get(&edit.request)
                .cloned()
                .ok_or_else(|| Refusal::Disk(io::Error::other("the receipt was not recorded")))?;
            return Ok(Accepted {
                receipt,
                replayed: true,
                bytes: 0,
            });
        }
        self.check(guard)?;
        let sources::Prepared {
            root: (root, root_bytes),
            mut blobs,
        } = prepare(self)?;
        blobs.push((root, root_bytes));
        self.chunks.put_all(&blobs).map_err(Refusal::Disk)?;
        self.chunks.sync().map_err(Refusal::Disk)?;
        let staged = self.stage(edit, digest, None, Some(root))?;
        if let Err(e) = self.storage.append(&staged.bytes) {
            self.unstage(&staged);
            return Err(Refusal::Disk(e));
        }
        let bytes = staged.bytes.len();
        self.next_seq += 1;
        self.pending.push((staged.receipt, staged.change));
        self.commit().map_err(Refusal::Disk)?;
        let receipt = self
            .receipts
            .get(&edit.request)
            .cloned()
            .ok_or_else(|| Refusal::Disk(io::Error::other("the receipt was not recorded")))?;
        Ok(Accepted {
            receipt,
            replayed: false,
            bytes,
        })
    }

    /// The source root the newest edit left; `None` before any source edit.
    pub fn sources(&self) -> Option<Hash> {
        self.sources
    }

    /// The files the newest edit left: path to blob hash.
    pub fn source_files(&self) -> io::Result<SourceRoot> {
        self.files_of(self.sources.as_ref())
    }

    /// The files a source root names; none for `None`.
    pub fn files_of(&self, root: Option<&Hash>) -> io::Result<SourceRoot> {
        match root {
            None => Ok(SourceRoot::new()),
            Some(root) => {
                let get = |h: &Hash| self.chunks.get(h);
                sources::read_root(&get, root).map_err(invalid)
            }
        }
    }

    /// Stores `bytes` as an immutable source blob outside any edit, durably, and names it: for a
    /// member a client keeps beside the journal (a saved revision's derived cache, say) that no
    /// source root names. Equal bytes share one blob.
    pub fn put_blob(&mut self, bytes: &[u8]) -> io::Result<Hash> {
        Ok(self.put_blobs([bytes])?[0])
    }

    /// [`ModelStore::put_blob`] for several files, with one sync for all of them.
    pub fn put_blobs<'a>(
        &mut self,
        all: impl IntoIterator<Item = &'a [u8]>,
    ) -> io::Result<Vec<Hash>> {
        let mut hashes = Vec::new();
        for bytes in all {
            let (hash, chunk) = sources::blob_chunk(bytes);
            self.chunks.put(&hash, &chunk)?;
            hashes.push(hash);
        }
        self.chunks.sync()?;
        Ok(hashes)
    }

    /// The bytes of one source blob, checked against its name.
    pub fn blob(&self, hash: &Hash) -> io::Result<Vec<u8>> {
        let get = |h: &Hash| self.chunks.get(h);
        sources::read_blob(&get, hash).map_err(invalid)
    }

    /// Every source file, with its bytes, as the edit at log position `seq` left them: what goes
    /// with that edit's scene revision. `None` for a position no receipt names.
    pub fn sources_at(&self, seq: u64) -> io::Result<Option<BTreeMap<Text, Vec<u8>>>> {
        let Some(receipt) = self.receipt_at(seq) else {
            return Ok(None);
        };
        let files = self.files_of(receipt.sources.as_ref())?;
        let mut out = BTreeMap::new();
        for (path, blob) in files {
            out.insert(path, self.blob(&blob)?);
        }
        Ok(Some(out))
    }

    /// Applies `edit`, appends the first half of its record and ends the writer with no sync:
    /// what a crash in the middle of a write leaves (the laboratory's interrupted save). Returns
    /// the bytes that reached the log; nothing is acknowledged.
    pub fn interrupt(mut self, edit: &Edit) -> Result<usize, Refusal> {
        if !valid_request(&edit.request) {
            return Err(Refusal::Request);
        }
        let staged = self.stage(edit, edit.digest(), None, self.sources)?;
        let half = staged.bytes.len() / 2;
        self.storage
            .append(&staged.bytes[..half])
            .map_err(Refusal::Disk)?;
        Ok(half)
    }

    /// Writes a snapshot of the document after every acknowledged edit (committing first),
    /// starts a new log segment, and removes the snapshots and segments no longer kept. Returns
    /// the log position it covers.
    pub fn snapshot(&mut self) -> io::Result<u64> {
        self.commit()?;
        let seq = self.next_seq - 1;
        if self.snapshots.last() == Some(&seq) {
            return Ok(seq);
        }
        self.begin_segment(self.next_seq)?;
        self.write_snapshot(seq)?;
        self.snapshots.push(seq);
        self.since_snapshot = 0;
        self.clean_up();
        Ok(seq)
    }

    fn stage(
        &mut self,
        edit: &Edit,
        digest: Hash,
        detail: Option<Text>,
        sources: Option<Hash>,
    ) -> Result<Staged, Refusal> {
        let inverses = doc::apply_all(&mut self.doc, &edit.ops)
            .map_err(|(index, error)| Refusal::Op { index, error })?;
        for op in &edit.ops {
            self.tree.note(op);
        }
        let previous = self.revision;
        // A source-only change (including undo) leaves every scene field
        // intact. Its new source root is recorded separately below.
        if !edit.ops.is_empty() {
            self.revision = self.tree.revision(&self.doc);
        }
        let seq = self.next_seq;
        let writes = doc::field::writes(&edit.ops);
        let versions = writes
            .iter()
            .map(|field| (field.clone(), self.versions.insert(field.clone(), seq)))
            .collect();
        let mut bytes = Vec::with_capacity(256);
        let start = frame::begin(&mut bytes);
        put_record(
            &mut Writer { buf: &mut bytes },
            seq,
            edit,
            &self.revision.0,
            detail.as_ref(),
            sources.as_ref(),
        );
        frame::end(&mut bytes, start);
        let previous_sources = std::mem::replace(&mut self.sources, sources);
        Ok(Staged {
            bytes,
            receipt: Receipt {
                request: edit.request.clone(),
                actor: edit.actor,
                seq,
                revision: self.revision,
                digest,
                detail,
                sources,
            },
            inverses,
            previous,
            versions,
            previous_sources,
            change: Arc::new(ChangeSet {
                seq,
                request: edit.request.clone(),
                actor: edit.actor,
                revision: self.revision,
                ops: edit.ops.clone(),
                writes,
            }),
        })
    }

    /// Takes back a staged edit the disk refused.
    fn unstage(&mut self, staged: &Staged) {
        // The inverses apply to the state the edit just left: they cannot be refused.
        let _ = doc::apply_all(&mut self.doc, &staged.inverses);
        for op in &staged.inverses {
            self.tree.note(op);
        }
        self.revision = staged.previous;
        self.sources = staged.previous_sources;
        for (field, was) in &staged.versions {
            match was {
                Some(seq) => {
                    self.versions.insert(field.clone(), *seq);
                }
                None => {
                    self.versions.remove(field);
                }
            }
        }
    }

    fn begin_segment(&mut self, base: u64) -> io::Result<()> {
        self.storage
            .begin_segment(base, &frame::segment_header(base))?;
        if !self.segments.contains(&base) {
            self.segments.push(base);
            self.segments.sort_unstable();
        }
        Ok(())
    }

    fn write_snapshot(&mut self, seq: u64) -> io::Result<()> {
        let stored = &self.chunks;
        let (revision, new) = self.tree.chunks(&self.doc, &|h: &Hash| stored.has(h));
        for (hash, bytes) in &new {
            self.chunks.put(hash, bytes)?;
        }
        let mut receipts: Vec<&Receipt> = self.receipts.values().collect();
        receipts.sort_by_key(|r| r.seq);
        let mut bytes = vec![RECEIPTS_SOURCED];
        let mut w = Writer { buf: &mut bytes };
        w.var(receipts.len() as u64);
        for receipt in receipts {
            receipt.put(&mut w);
        }
        let receipts = tree::digest(&bytes);
        self.chunks.put(&receipts, &bytes)?;
        self.chunks.sync()?;
        self.storage
            .snapshot_writer()
            .write(seq, &root_bytes(seq, &revision, &receipts))
    }

    /// Removes the snapshots beyond the kept number, and the segments whose every entry the
    /// oldest kept snapshot covers. A file that cannot be removed now is removed later.
    fn clean_up(&mut self) {
        let excess = self.snapshots.len().saturating_sub(KEEP_SNAPSHOTS);
        let dropped: Vec<u64> = self.snapshots.drain(..excess).collect();
        for seq in dropped {
            let _ = self.storage.remove_snapshot(seq);
        }
        let Some(&oldest) = self.snapshots.first() else {
            return;
        };
        let mut keep_from = 0;
        for i in 0..self.segments.len().saturating_sub(1) {
            if self.segments[i + 1] <= oldest + 1 {
                keep_from = i + 1;
            }
        }
        let covered: Vec<u64> = self.segments.drain(..keep_from).collect();
        for base in covered {
            let _ = self.storage.remove_segment(base);
        }
    }
}
