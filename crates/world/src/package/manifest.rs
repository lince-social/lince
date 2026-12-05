//! What a package holds, as one blob whose digest is the package's root: the profile it was
//! exported for, each document with its revision and chunks, each payload with its chunks, the
//! credits of what it carries, and how many items were left out (only counted: a left-out item's
//! name and digest are not in the package).
//!
//! The encoding is explicit: integers are LEB128, digests their 32 bytes, ids their 16 bytes
//! little-endian, texts and lists carry their length. The reader checks every count against the
//! bytes that remain before it allocates, refuses texts longer than [`MAX_TEXT`], payloads larger
//! than [`MAX_PAYLOAD`] or split into another number of chunks than their length gives, and
//! bytes after the end.

use std::fmt;

use lince_scene::ids::DocumentId;
use lince_scene::pid::Pid;

use super::{CHUNK, Hash, Rights};

/// The first bytes of a manifest.
pub const MAGIC: [u8; 4] = *b"LNCM";
/// The layout version written and read.
pub const VERSION: u8 = 1;
/// The longest text a manifest holds, in bytes.
pub const MAX_TEXT: usize = 256;
/// The largest payload a manifest may name: 64 MiB.
pub const MAX_PAYLOAD: u64 = 64 << 20;

/// What a document is to the scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The scene the profile selects.
    Scene,
    /// A document its definitions come from.
    Source,
}

impl Role {
    pub fn word(self) -> &'static str {
        match self {
            Role::Scene => "scene",
            Role::Source => "source",
        }
    }
}

/// What a payload is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Purpose {
    Draw,
    Collide,
}

impl Purpose {
    pub fn word(self) -> &'static str {
        match self {
            Purpose::Draw => "draw",
            Purpose::Collide => "collide",
        }
    }
}

/// How a payload's bytes are read when it is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// A tile product's byte form (stage 018, D05.2), read by its checked decoder.
    Tile,
    /// Bytes checked against their digest only.
    Raw,
}

/// One document a package carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentEntry {
    pub id: DocumentId,
    pub name: String,
    pub role: Role,
    pub rights: Rights,
    /// Its revision: the digest of its header chunk.
    pub revision: Hash,
    /// Every chunk of it, the header among them.
    pub chunks: Vec<Hash>,
    /// Whether the scene cannot open without it.
    pub required: bool,
}

/// One payload a package carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PayloadEntry {
    /// The object it represents (a definition's part), or the scene document.
    pub owner: Pid,
    pub name: String,
    pub purpose: Purpose,
    pub format: Format,
    /// Its detail level: 0 is the coarsest.
    pub level: u8,
    pub rights: Rights,
    /// Whether the scene cannot open without it.
    pub required: bool,
    /// The digest of the whole payload.
    pub hash: Hash,
    pub len: u64,
    /// Its chunks, when it is larger than one: [`CHUNK`] bytes each but the last. Empty: the
    /// payload is one blob, named `hash`.
    pub parts: Vec<Hash>,
}

impl PayloadEntry {
    /// The blobs it is stored as.
    pub fn blobs(&self) -> Vec<Hash> {
        if self.parts.is_empty() {
            vec![self.hash]
        } else {
            self.parts.clone()
        }
    }

    /// Words naming it in a report.
    pub fn describe(&self) -> String {
        format!(
            "{} (level {}, {})",
            self.name,
            self.level,
            self.purpose.word()
        )
    }
}

/// Who made an item and under what licence.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Credit {
    pub item: String,
    pub credit: String,
    pub licence: String,
}

/// A package's manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// The profile's name.
    pub profile: String,
    /// The most a recipient may receive: what the export admitted.
    pub grant: Rights,
    /// The finest detail level carried.
    pub max_level: u8,
    pub purposes: Vec<Purpose>,
    pub scene: DocumentId,
    pub documents: Vec<DocumentEntry>,
    pub payloads: Vec<PayloadEntry>,
    pub credits: Vec<Credit>,
    /// Items the grant did not admit.
    pub denied: u32,
    /// Items the profile does not select (unused, finer, another purpose).
    pub outside: u32,
    /// Dependencies the exporter did not have.
    pub unavailable: u32,
}

impl Manifest {
    /// Every blob the manifest names (not itself), ascending, without repeats.
    pub fn blobs(&self) -> Vec<Hash> {
        let mut out: Vec<Hash> = self
            .documents
            .iter()
            .flat_map(|d| d.chunks.iter().copied())
            .chain(self.payloads.iter().flat_map(PayloadEntry::blobs))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The scene document's entry.
    pub fn scene_entry(&self) -> Option<&DocumentEntry> {
        self.documents
            .iter()
            .find(|d| d.role == Role::Scene && d.id == self.scene)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut o = Out(Vec::new());
        o.0.extend_from_slice(&MAGIC);
        o.u8(VERSION);
        o.text(&self.profile);
        o.u8(self.grant.tag());
        o.u8(self.max_level);
        o.var(self.purposes.len() as u64);
        for p in &self.purposes {
            o.u8(purpose_tag(*p));
        }
        o.pid(self.scene.pid());
        o.var(self.documents.len() as u64);
        for d in &self.documents {
            o.pid(d.id.pid());
            o.text(&d.name);
            o.u8(match d.role {
                Role::Scene => 0,
                Role::Source => 1,
            });
            o.u8(d.rights.tag());
            o.u8(u8::from(d.required));
            o.hash(&d.revision);
            o.var(d.chunks.len() as u64);
            for c in &d.chunks {
                o.hash(c);
            }
        }
        o.var(self.payloads.len() as u64);
        for p in &self.payloads {
            o.pid(p.owner);
            o.text(&p.name);
            o.u8(purpose_tag(p.purpose));
            o.u8(match p.format {
                Format::Tile => 0,
                Format::Raw => 1,
            });
            o.u8(p.level);
            o.u8(p.rights.tag());
            o.u8(u8::from(p.required));
            o.hash(&p.hash);
            o.var(p.len);
            o.var(p.parts.len() as u64);
            for c in &p.parts {
                o.hash(c);
            }
        }
        o.var(self.credits.len() as u64);
        for c in &self.credits {
            o.text(&c.item);
            o.text(&c.credit);
            o.text(&c.licence);
        }
        o.var(u64::from(self.denied));
        o.var(u64::from(self.outside));
        o.var(u64::from(self.unavailable));
        o.0
    }

    pub fn decode(bytes: &[u8]) -> Result<Manifest, ManifestError> {
        let mut r = In { b: bytes, at: 0 };
        if r.take(4)? != MAGIC {
            return Err(ManifestError("this is not a package manifest".into()));
        }
        let version = r.u8()?;
        if version != VERSION {
            return Err(ManifestError(format!(
                "manifest layout {version} is not one this version reads"
            )));
        }
        let profile = r.text()?;
        let grant = rights(r.u8()?)?;
        let max_level = r.u8()?;
        let n = r.count(1)?;
        let mut purposes = Vec::with_capacity(n);
        for _ in 0..n {
            purposes.push(purpose(r.u8()?)?);
        }
        let scene = DocumentId(r.pid()?);
        let n = r.count(16 + 1 + 3 + 32 + 1)?;
        let mut documents = Vec::with_capacity(n);
        for _ in 0..n {
            let id = DocumentId(r.pid()?);
            let name = r.text()?;
            let role = match r.u8()? {
                0 => Role::Scene,
                1 => Role::Source,
                t => return Err(ManifestError(format!("unknown document role {t}"))),
            };
            let rights = rights(r.u8()?)?;
            let required = r.flag()?;
            let revision = r.hash()?;
            let k = r.count(32)?;
            let mut chunks = Vec::with_capacity(k);
            for _ in 0..k {
                chunks.push(r.hash()?);
            }
            if !chunks.contains(&revision) {
                return Err(ManifestError(format!(
                    "document {name} does not list its header chunk"
                )));
            }
            documents.push(DocumentEntry {
                id,
                name,
                role,
                rights,
                revision,
                chunks,
                required,
            });
        }
        let n = r.count(16 + 1 + 5 + 32 + 2)?;
        let mut payloads = Vec::with_capacity(n);
        for _ in 0..n {
            let owner = r.pid()?;
            let name = r.text()?;
            let purpose = purpose(r.u8()?)?;
            let format = match r.u8()? {
                0 => Format::Tile,
                1 => Format::Raw,
                t => return Err(ManifestError(format!("unknown payload format {t}"))),
            };
            let level = r.u8()?;
            let rights = rights(r.u8()?)?;
            let required = r.flag()?;
            let hash = r.hash()?;
            let len = r.var()?;
            if len > MAX_PAYLOAD {
                return Err(ManifestError(format!(
                    "payload {name} is larger than a package may carry"
                )));
            }
            let k = r.count(32)?;
            let expected = if len <= CHUNK as u64 {
                0
            } else {
                len.div_ceil(CHUNK as u64) as usize
            };
            if k != expected {
                return Err(ManifestError(format!(
                    "payload {name} is split into {k} chunks, not the {expected} its length gives"
                )));
            }
            let mut parts = Vec::with_capacity(k);
            for _ in 0..k {
                parts.push(r.hash()?);
            }
            payloads.push(PayloadEntry {
                owner,
                name,
                purpose,
                format,
                level,
                rights,
                required,
                hash,
                len,
                parts,
            });
        }
        let n = r.count(3)?;
        let mut credits = Vec::with_capacity(n);
        for _ in 0..n {
            credits.push(Credit {
                item: r.text()?,
                credit: r.text()?,
                licence: r.text()?,
            });
        }
        let denied = r.small()?;
        let outside = r.small()?;
        let unavailable = r.small()?;
        if r.at != bytes.len() {
            return Err(ManifestError("bytes follow the manifest".into()));
        }
        let manifest = Manifest {
            profile,
            grant,
            max_level,
            purposes,
            scene,
            documents,
            payloads,
            credits,
            denied,
            outside,
            unavailable,
        };
        if manifest.scene_entry().is_none() {
            return Err(ManifestError("the manifest names no scene document".into()));
        }
        Ok(manifest)
    }
}

/// Why a manifest was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestError(pub String);

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ManifestError {}

fn purpose_tag(p: Purpose) -> u8 {
    match p {
        Purpose::Draw => 0,
        Purpose::Collide => 1,
    }
}

fn purpose(tag: u8) -> Result<Purpose, ManifestError> {
    match tag {
        0 => Ok(Purpose::Draw),
        1 => Ok(Purpose::Collide),
        t => Err(ManifestError(format!("unknown payload purpose {t}"))),
    }
}

fn rights(tag: u8) -> Result<Rights, ManifestError> {
    Rights::from_tag(tag).ok_or_else(|| ManifestError(format!("unknown rights {tag}")))
}

struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    fn var(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.0.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }

    fn pid(&mut self, p: Pid) {
        self.0.extend_from_slice(&p.0.to_le_bytes());
    }

    fn hash(&mut self, h: &Hash) {
        self.0.extend_from_slice(h);
    }

    /// A text, cut to [`MAX_TEXT`] bytes at a character boundary.
    fn text(&mut self, s: &str) {
        let mut end = s.len().min(MAX_TEXT);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        self.var(end as u64);
        self.0.extend_from_slice(&s.as_bytes()[..end]);
    }
}

struct In<'a> {
    b: &'a [u8],
    at: usize,
}

fn short() -> ManifestError {
    ManifestError("the manifest is cut short".into())
}

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ManifestError> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.b.len());
        let end = end.ok_or_else(short)?;
        let out = &self.b[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, ManifestError> {
        Ok(self.take(1)?[0])
    }

    fn flag(&mut self) -> Result<bool, ManifestError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            t => Err(ManifestError(format!("unknown flag {t}"))),
        }
    }

    fn var(&mut self) -> Result<u64, ManifestError> {
        let mut out = 0u64;
        for i in 0..10 {
            let b = self.u8()?;
            out |= u64::from(b & 0x7F) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(ManifestError(
            "an integer in the manifest is too long".into(),
        ))
    }

    fn small(&mut self) -> Result<u32, ManifestError> {
        u32::try_from(self.var()?).map_err(|_| ManifestError("a count is too large".into()))
    }

    /// A count of items at least `min_item` bytes each, checked against what remains.
    fn count(&mut self, min_item: usize) -> Result<usize, ManifestError> {
        let n = usize::try_from(self.var()?).map_err(|_| short())?;
        if n.saturating_mul(min_item.max(1)) > self.b.len() - self.at {
            return Err(ManifestError(
                "a count in the manifest is larger than its bytes".into(),
            ));
        }
        Ok(n)
    }

    fn pid(&mut self) -> Result<Pid, ManifestError> {
        let mut a = [0u8; 16];
        a.copy_from_slice(self.take(16)?);
        Ok(Pid(u128::from_le_bytes(a)))
    }

    fn hash(&mut self) -> Result<Hash, ManifestError> {
        let mut h = [0u8; 32];
        h.copy_from_slice(self.take(32)?);
        Ok(h)
    }

    fn text(&mut self) -> Result<String, ManifestError> {
        let n = self.count(1)?;
        if n > MAX_TEXT {
            return Err(ManifestError("a text in the manifest is too long".into()));
        }
        let raw = self.take(n)?;
        std::str::from_utf8(raw)
            .map(str::to_string)
            .map_err(|_| ManifestError("a text in the manifest is not UTF-8".into()))
    }
}
