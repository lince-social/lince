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
pub const MAX_DRAFT_BYTES: usize = 16 << 20;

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

#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Changed(Vec<Changed>),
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Published {
    pub accepted: Vec<Receipt>,
    pub kept: Vec<Kept>,
}

#[derive(Clone, Debug)]
pub struct Overlay {
    kind: Kind,
    actor: Option<Pid>,
    base: u64,
    root: Revision,
    sources: Option<Hash>,
    doc: Document,
    queue: Vec<Queued>,
    kept: Vec<Kept>,
}

impl Overlay {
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

    pub fn actor(&self) -> Option<Pid> {
        self.actor
    }

    pub fn base(&self) -> u64 {
        self.base
    }

    pub fn root(&self) -> Revision {
        self.root
    }

    pub fn sources(&self) -> Option<Hash> {
        self.sources
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn queue(&self) -> &[Queued] {
        &self.queue
    }

    pub fn kept(&self) -> &[Kept] {
        &self.kept
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty() && self.kept.is_empty()
    }

    pub fn push(&mut self, mut edit: Edit) -> Result<(), DocError> {
        doc::apply_all(&mut self.doc, &edit.ops).map_err(|(_, e)| e)?;
        edit.actor = self.actor;
        let reads = reads_of(&edit.ops, self.base);
        self.queue.push(Queued { edit, reads });
        Ok(())
    }

    pub fn discard<S: Storage, C: Chunks>(&mut self, store: &ModelStore<S, C>) {
        self.queue.clear();
        self.kept.clear();
        self.rehold(store);
    }

    pub fn drop_kept(&mut self) {
        self.kept.clear();
    }

    pub fn rehold<S: Storage, C: Chunks>(&mut self, store: &ModelStore<S, C>) {
        self.base = store.seen();
        self.root = store.revision();
        self.sources = store.sources();
        self.doc = store.document().clone();
        for queued in &self.queue {
            let _ = doc::apply_all(&mut self.doc, &queued.edit.ops);
        }
    }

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
