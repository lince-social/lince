//! Unpublished edits over a held root (D02.7, D02.8, M1.R4, stage 005d): a draft, a preview, a
//! trial or a scenario is an [`Overlay`].
//!
//! An overlay holds the document as the store had it at one log position (its root) and queues
//! edits over it without publishing them: its document is the root with the queue applied, so a
//! preview shows them and nothing else sees them. Each queued edit records the fields it read and
//! the position it read them at. Discarding the overlay drops its queue; keeping it publishes the
//! queue, edit by edit, through the store's field-level acceptance: an edit whose reads still
//! hold applies even though other edits landed meanwhile, and an edit that read a field written
//! since becomes a conflict alone and is kept, with what changed, while the rest apply. A later
//! queued edit that reads what an earlier one of the same overlay wrote reads it as of that
//! earlier edit's position once it lands.
//!
//! A draft outlasts the process: [`Overlay::save`] writes it whole (temporary file, sync,
//! rename) and [`Overlay::load`] holds the store's current document again with the queue over
//! it, the queued edits keeping the positions they were read at. So a draft made while the
//! authority could not be reached applies when it can, if nothing it read changed.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use lince_scene::doc::{self, DocError, Document};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::accept::{Changed, Guard, Read, reads_of};
use super::chunks::Chunks;
use super::codec::{Edit, Hash, get_hash, put_hash};
use super::store::{ModelStore, Receipt, Refusal, Submitted};
use super::tree::Revision;
use crate::codec::{Codec, DecodeError, Decoded, Reader, Writer};
use crate::frame;
use crate::storage::Storage;

const MAGIC: [u8; 8] = *b"LINCEDRF";
const FORMAT: u8 = 1;
/// The largest draft file read back.
pub const MAX_DRAFT_BYTES: usize = 16 << 20;

/// What an overlay is for. Each is unpublished edits over a held root; they differ in what keeps
/// them: a draft is saved and published when its author keeps it, a preview lasts while a gesture
/// does, a trial while a possession lasts, a scenario until it is compared or dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Draft,
    Preview,
    Trial,
    Scenario,
}

impl Codec for Kind {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            Kind::Draft => 0,
            Kind::Preview => 1,
            Kind::Trial => 2,
            Kind::Scenario => 3,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            0 => Kind::Draft,
            1 => Kind::Preview,
            2 => Kind::Trial,
            3 => Kind::Scenario,
            tag => {
                return Err(DecodeError::Tag {
                    what: "overlay kind",
                    tag,
                });
            }
        })
    }
}

/// An unpublished edit and what it read.
#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    pub edit: Edit,
    pub reads: Vec<Read>,
}

impl Codec for Queued {
    fn put(&self, w: &mut Writer<'_>) {
        self.edit.put(w);
        w.put(&self.reads);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Queued {
            edit: r.get()?,
            reads: r.get()?,
        })
    }
}

/// Why a queued edit did not apply.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// Fields it read were written since it read them: a conflict.
    Changed(Vec<Changed>),
    /// The store refused it for another reason, in words.
    Refused(Text),
}

impl Codec for Why {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Why::Changed(changed) => {
                w.u8(1);
                w.put(changed);
            }
            Why::Refused(why) => {
                w.u8(2);
                w.text(why);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => Why::Changed(r.get()?),
            2 => Why::Refused(r.text()?),
            tag => return Err(DecodeError::Tag { what: "why", tag }),
        })
    }
}

/// A queued edit that did not apply, kept with why: neither applied nor lost.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub edit: Edit,
    pub reads: Vec<Read>,
    pub why: Why,
}

impl Codec for Kept {
    fn put(&self, w: &mut Writer<'_>) {
        self.edit.put(w);
        w.put(&self.reads);
        self.why.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Kept {
            edit: r.get()?,
            reads: r.get()?,
            why: r.get()?,
        })
    }
}

/// What publishing an overlay did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Published {
    /// The receipts of the edits accepted, in log order.
    pub accepted: Vec<Receipt>,
    /// The edits kept as conflicts by this publication.
    pub kept: Vec<Kept>,
}

/// Unpublished edits over a held root.
#[derive(Clone, Debug)]
pub struct Overlay {
    kind: Kind,
    actor: Option<Pid>,
    /// The log position of the held root.
    base: u64,
    root: Revision,
    /// The source root held with it ([`super::sources`]).
    sources: Option<Hash>,
    /// The held root with the queue applied.
    doc: Document,
    queue: Vec<Queued>,
    kept: Vec<Kept>,
}

impl Overlay {
    /// An empty overlay over the store's document as it is now.
    pub fn hold<S: Storage, C: Chunks>(
        store: &ModelStore<S, C>,
        kind: Kind,
        actor: Option<Pid>,
    ) -> Overlay {
        Overlay {
            kind,
            actor,
            base: store.seen(),
            root: store.revision(),
            sources: store.sources(),
            doc: store.document().clone(),
            queue: Vec::new(),
            kept: Vec::new(),
        }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Who makes its edits; `None`: the local operator.
    pub fn actor(&self) -> Option<Pid> {
        self.actor
    }

    /// The log position of the held root.
    pub fn base(&self) -> u64 {
        self.base
    }

    /// The revision of the held root.
    pub fn root(&self) -> Revision {
        self.root
    }

    /// The source root held with the scene root: the immutable files that go with it. An
    /// experiment run on this frozen draft reads exactly these ([`ModelStore::files_of`]), however
    /// the store moves on meanwhile; `None` when the store had no source edit yet.
    pub fn sources(&self) -> Option<Hash> {
        self.sources
    }

    /// The held root with every queued edit applied: what a preview shows.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// The unpublished edits, in order.
    pub fn queue(&self) -> &[Queued] {
        &self.queue
    }

    /// The edits kept as conflicts.
    pub fn kept(&self) -> &[Kept] {
        &self.kept
    }

    /// Nothing queued and nothing kept.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty() && self.kept.is_empty()
    }

    /// Queues `edit` over the overlay's document; nothing is published. Its ops read the fields
    /// they read as of the held root. Refused, and nothing queued, when an op does not apply to
    /// the overlay's document. The edit is made in the overlay's actor's name.
    pub fn push(&mut self, mut edit: Edit) -> Result<(), DocError> {
        doc::apply_all(&mut self.doc, &edit.ops).map_err(|(_, e)| e)?;
        edit.actor = self.actor;
        let reads = reads_of(&edit.ops, self.base);
        self.queue.push(Queued { edit, reads });
        Ok(())
    }

    /// Drops every queued and kept edit and holds the store's document as it is now.
    pub fn discard<S: Storage, C: Chunks>(&mut self, store: &ModelStore<S, C>) {
        self.queue.clear();
        self.kept.clear();
        self.rehold(store);
    }

    /// Drops the kept conflicts; the queue stays.
    pub fn drop_kept(&mut self) {
        self.kept.clear();
    }

    /// Holds the store's document as it is now, with the queue applied over it; queued edits
    /// keep the positions they were read at. A queued edit that no longer applies is left out of
    /// the overlay's document and becomes a conflict when published.
    pub fn rehold<S: Storage, C: Chunks>(&mut self, store: &ModelStore<S, C>) {
        self.base = store.seen();
        self.root = store.revision();
        self.sources = store.sources();
        self.doc = store.document().clone();
        for queued in &self.queue {
            let _ = doc::apply_all(&mut self.doc, &queued.edit.ops);
        }
    }

    /// Keeps the overlay: publishes its queue edit by edit through the store's field-level
    /// acceptance and one commit. Accepted edits leave the queue; an edit whose reads changed,
    /// or that the store refuses, is kept with why, and the rest go on. Afterwards the overlay
    /// holds the store's document. A disk error stops it: the edits not yet acknowledged stay
    /// queued (a retry of one already appended returns its receipt and applies nothing twice).
    pub fn publish<S: Storage, C: Chunks>(
        &mut self,
        store: &mut ModelStore<S, C>,
    ) -> Result<Published, Refusal> {
        let mut queue = std::mem::take(&mut self.queue);
        let mut out = Published::default();
        let mut submitted: Vec<Queued> = Vec::new();
        let mut i = 0;
        while i < queue.len() {
            let guard = Guard {
                reads: queue[i].reads.clone(),
                revision: None,
            };
            let landed = match store.submit_guarded(&queue[i].edit, &guard) {
                Ok(Submitted::Appended { seq, .. } | Submitted::Waiting { seq }) => {
                    submitted.push(queue[i].clone());
                    Some(seq)
                }
                Ok(Submitted::Replayed(receipt)) => {
                    let seq = receipt.seq;
                    out.accepted.push(receipt);
                    Some(seq)
                }
                Err(Refusal::Disk(e)) => {
                    self.kept.append(&mut out.kept);
                    self.queue = submitted.into_iter().chain(queue.drain(i..)).collect();
                    self.rehold(store);
                    return Err(Refusal::Disk(e));
                }
                Err(Refusal::Conflict { changed }) => {
                    out.kept.push(Kept {
                        edit: queue[i].edit.clone(),
                        reads: queue[i].reads.clone(),
                        why: Why::Changed(changed),
                    });
                    None
                }
                Err(other) => {
                    out.kept.push(Kept {
                        edit: queue[i].edit.clone(),
                        reads: queue[i].reads.clone(),
                        why: Why::Refused(Text::from(other.to_string())),
                    });
                    None
                }
            };
            if let Some(seq) = landed {
                let writes = doc::field::writes(&queue[i].edit.ops);
                for later in &mut queue[i + 1..] {
                    for read in &mut later.reads {
                        if writes.contains(&read.field) {
                            read.seen = read.seen.max(seq);
                        }
                    }
                }
            }
            i += 1;
        }
        match store.commit() {
            Ok(receipts) => {
                out.accepted.extend(
                    receipts
                        .into_iter()
                        .filter(|r| submitted.iter().any(|q| q.edit.request == r.request)),
                );
                out.accepted.sort_by_key(|r| r.seq);
            }
            Err(e) => {
                self.kept.append(&mut out.kept);
                self.queue = submitted;
                self.rehold(store);
                return Err(Refusal::Disk(e));
            }
        }
        self.kept.extend(out.kept.iter().cloned());
        self.rehold(store);
        Ok(out)
    }

    fn encode(&self) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.push(FORMAT);
        let mut w = Writer { buf: &mut bytes };
        self.kind.put(&mut w);
        w.put(&self.actor);
        w.var(self.base);
        put_hash(&mut w, &self.root.0);
        w.put(&self.queue);
        w.put(&self.kept);
        let crc = frame::crc32c(&[&bytes]);
        bytes.extend_from_slice(&crc.to_le_bytes());
        bytes
    }

    /// Writes the overlay to `path` whole: a temporary file beside it, synced, then renamed over
    /// it, so a crash leaves the old draft or the new one.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = self.encode();
        let tmp = path.with_extension("draft-tmp");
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

    /// Reads the overlay saved at `path` and holds the store's document as it is now with its
    /// queue applied over it.
    pub fn load<S: Storage, C: Chunks>(
        path: &Path,
        store: &ModelStore<S, C>,
    ) -> io::Result<Overlay> {
        let bytes = fs::read(path)?;
        let mut overlay = Overlay::decode(&bytes).map_err(|why| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the draft could not be read: {why}"),
            )
        })?;
        overlay.rehold(store);
        Ok(overlay)
    }

    /// The overlay `bytes` hold, with an empty document until it is held again.
    fn decode(bytes: &[u8]) -> Result<Overlay, String> {
        if bytes.len() > MAX_DRAFT_BYTES {
            return Err("it is larger than a draft may be".into());
        }
        if bytes.len() < MAGIC.len() + 1 + 4 || bytes[..MAGIC.len()] != MAGIC {
            return Err("it is not a draft".into());
        }
        let (body, crc) = bytes.split_at(bytes.len() - 4);
        let crc = u32::from_le_bytes(crc.try_into().map_err(|_| "its checksum is cut short")?);
        if frame::crc32c(&[body]) != crc {
            return Err("its checksum does not match".into());
        }
        if body[MAGIC.len()] != FORMAT {
            return Err(format!("its format {} is unknown", body[MAGIC.len()]));
        }
        let mut r = Reader::new(&body[MAGIC.len() + 1..]);
        let read = (|| -> Decoded<Overlay> {
            let kind = r.get()?;
            let actor = r.get()?;
            let base = r.var()?;
            let root = Revision(get_hash(&mut r)?);
            let queue = r.get()?;
            let kept = r.get()?;
            r.finish()?;
            Ok(Overlay {
                kind,
                actor,
                base,
                root,
                sources: None,
                doc: Document::new(),
                queue,
                kept,
            })
        })();
        read.map_err(|e| e.to_string())
    }
}
