//! Workspace packages (Workspace stage 020; contract 06 D06.1 and D06.3, contract 05 D05.2;
//! architecture M1.R7 to M1.R9): a selected profile of a scene and its permitted dependency
//! closure, carried as content-addressed blobs and reopened with the network off.
//!
//! Every blob is named by the BLAKE3 digest of its bytes, the identity the one store
//! (`lince-journal`'s `model`) and `iroh-blobs` already use, so one hash serves the store, the
//! cache key and the transfer (M1.R7). A package is a root (the digest of its [`manifest`]) and the
//! blobs the manifest names: the scene document's chunks, the chunks of the documents its
//! definitions come from, and the representation payloads the profile selects (stage 018's tile
//! products, D05.2), each payload split into chunks of [`CHUNK`] bytes.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`pack`] | the packed form: a header-first table of hash, offset and length sorted by hash, then the blobs; memory-mapped, one range read a blob (D06.1, M1.R8) |
//! | [`dir`] | the directory form, which stays first: one file per blob named by its digest |
//! | [`manifest`] | what a package holds: the profile, its documents and payloads, credits, what was left out |
//! | [`export`] | a profile's permitted dependency closure, rights-filtered; the export report |
//! | [`open`] | reopening through a network gate: offline, no request leaves; missing dependencies reported with what to do |
//! | [`transfer`] | verified ranges from a packed source into a directory form, interruptible and resumable (D06.3) |
//! | [`fixture`] | the stage's supplied scene: the bracket assembly, two source documents, ground and part payloads |
//! | [`scenario`] | the laboratory's steps and their reports |
//!
//! A package never holds what its profile's grant does not admit: a private source document or
//! payload is left out whole and only counted, so the package discloses neither its bytes nor
//! its digest. The document chunks are the one store's own ([`DocumentForm`]); this crate does not
//! depend on the store, the Program passes it in.

pub mod dir;
pub mod export;
pub mod fixture;
pub mod manifest;
pub mod open;
pub mod pack;
pub mod scenario;
pub mod transfer;

#[cfg(test)]
mod tests;

use std::fmt;
use std::io;

use lince_scene::doc::Document;

/// A BLAKE3 digest: the name of a blob.
pub type Hash = [u8; 32];

/// The largest chunk of a payload, in bytes: 16 KiB, the chunk group `iroh-blobs` verifies a
/// range by (`IROH_BLOCK_SIZE`, 16 BLAKE3 chunks), so a transfer resumes losing at most one.
pub const CHUNK: usize = 16 * 1024;

/// The BLAKE3 digest of `bytes`.
pub fn digest(bytes: &[u8]) -> Hash {
    *blake3::hash(bytes).as_bytes()
}

/// A digest as 64 lowercase hexadecimal digits: the name of its file in the directory form.
pub fn hex(hash: &Hash) -> String {
    let mut out = String::with_capacity(64);
    for byte in hash {
        out.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        out.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
    }
    out
}

/// The digest 64 lowercase hexadecimal digits spell; `None` for anything else (an upper-case
/// digit, a separator, a path).
pub fn from_hex(text: &str) -> Option<Hash> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 32];
    for (i, pair) in bytes.chunks_exact(2).enumerate() {
        out[i] = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(out)
}

/// The first twelve hexadecimal digits of a digest, for reports.
pub fn short(hash: &Hash) -> String {
    hex(hash)[..12].to_string()
}

/// How a model document becomes chunks and is read back from them: the one store's
/// content-addressed tree (`lince_journal::model::tree`). The Program implements it; a package
/// carries the chunks as they are, so the scene reopens at the same revision.
pub trait DocumentForm {
    /// The document's revision (the digest of its header chunk) and every chunk of it.
    fn chunks(&self, doc: &Document) -> (Hash, Vec<(Hash, Vec<u8>)>);
    /// The document of `revision`, each chunk taken from `get` and checked against its digest.
    fn load(
        &self,
        get: &dyn Fn(&Hash) -> io::Result<Vec<u8>>,
        revision: &Hash,
    ) -> Result<Document, String>;
}

/// Where a package's blobs are read: the packed form, the directory form, a transfer's staging.
pub trait Blobs {
    /// The digest of the package's manifest.
    fn root(&self) -> Hash;
    /// Whether the blob is held.
    fn has(&self, hash: &Hash) -> bool;
    /// The blob, checked against its digest; `None` when it is not held or does not match.
    fn get(&self, hash: &Hash) -> Option<Vec<u8>>;
    /// Every digest held, ascending.
    fn hashes(&self) -> Vec<Hash>;
}

/// Who may receive an item, from the most open: a grant admits every item at or below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rights {
    /// Anyone.
    Public,
    /// The people the scene is shared with.
    Shared,
    /// Only its owner.
    Private,
}

impl Rights {
    pub fn tag(self) -> u8 {
        match self {
            Rights::Public => 0,
            Rights::Shared => 1,
            Rights::Private => 2,
        }
    }

    pub fn from_tag(tag: u8) -> Option<Rights> {
        match tag {
            0 => Some(Rights::Public),
            1 => Some(Rights::Shared),
            2 => Some(Rights::Private),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Rights::Public => "public",
            Rights::Shared => "shared",
            Rights::Private => "private",
        }
    }
}

impl fmt::Display for Rights {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

/// A byte count for reports: bytes, KiB or MiB.
pub fn bytes_text(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KiB", n as f64 / 1024.0)
    } else {
        format!("{:.2} MiB", n as f64 / (1024.0 * 1024.0))
    }
}

pub mod visitor;
