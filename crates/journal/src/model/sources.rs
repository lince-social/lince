//! The source blobs a revision is made of (Ailuros Authoring): every file a project's disciplines
//! edit — KiCad sheets, layouts, recipes, requirements — kept beside the scene document as
//! immutable, content-addressed chunks, so that one accepted edit names both the scene revision
//! and the exact bytes of every source it left.
//!
//! **Two chunk kinds**, in the store's chunk directory with the scene's own chunks:
//!
//! | First byte | Chunk | Holds |
//! | --- | --- | --- |
//! | [`BLOB`] (9) | a source blob | the file's bytes, exactly |
//! | [`SOURCES`] (7) | a source root | `count`, then per file, by path ascending: its path text and its blob's hash |
//!
//! A chunk is named by the BLAKE3 digest of its bytes, kind byte included, so equal files share
//! one blob, a root names exactly one set of files, and nothing stored is ever rewritten.
//! [`super::store::ModelStore::accept_sourced`] writes the blobs and the root before the log
//! record that names the root, so a durable record never names a chunk that is not there.

use std::collections::BTreeMap;

use lince_scene::model::Text;

use super::codec::{Hash, get_hash, put_hash};
use super::tree::{self, LoadError};
use crate::codec::{DecodeError, Reader, Writer};

/// The first byte of a source root chunk.
pub const SOURCES: u8 = 7;
/// The first byte of a source blob chunk.
pub const BLOB: u8 = 9;

/// The files of one revision: package path to blob hash.
pub type SourceRoot = BTreeMap<Text, Hash>;

/// One file's change in an accepted edit: its new bytes, or `None` when the edit removes it.
pub type SourceChange = (Text, Option<Vec<u8>>);

/// The chunk that holds `bytes` as a source blob, and its name.
pub fn blob_chunk(bytes: &[u8]) -> (Hash, Vec<u8>) {
    let chunk = tagged_blob(bytes);
    (tree::digest(&chunk), chunk)
}

fn tagged_blob(bytes: &[u8]) -> Vec<u8> {
    let mut chunk = Vec::with_capacity(bytes.len() + 1);
    chunk.push(BLOB);
    chunk.extend_from_slice(bytes);
    chunk
}

/// The blob hash `bytes` are stored under, without building the chunk twice for a caller that
/// only compares.
pub fn blob_hash(bytes: &[u8]) -> Hash {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[BLOB]);
    hasher.update(bytes);
    *hasher.finalize().as_bytes()
}

/// The chunk that holds `root`, and its name.
pub fn root_chunk(root: &SourceRoot) -> (Hash, Vec<u8>) {
    // At least one byte of length and 32 digest bytes per path.
    let mut chunk = Vec::with_capacity(2 + 33 * root.len());
    chunk.push(SOURCES);
    let mut w = Writer { buf: &mut chunk };
    w.var(root.len() as u64);
    for (path, hash) in root {
        w.text(path);
        put_hash(&mut w, hash);
    }
    (tree::digest(&chunk), chunk)
}

/// Reads the source root named `hash`, checking the chunk against its name.
pub fn read_root(
    get: &dyn Fn(&Hash) -> std::io::Result<Vec<u8>>,
    hash: &Hash,
) -> Result<SourceRoot, LoadError> {
    let bytes = tree::read_chunk(get, hash)?;
    let mut r = Reader::new(&bytes);
    let decoded = (|| -> Result<SourceRoot, DecodeError> {
        let kind = r.u8()?;
        if kind != SOURCES {
            return Err(DecodeError::Tag {
                what: "source root chunk",
                tag: kind,
            });
        }
        let n = r.count(33)?;
        let mut root = SourceRoot::new();
        for _ in 0..n {
            let path = r.text()?;
            let blob = get_hash(&mut r)?;
            // Ascending and unique, as written: a root reads one way only.
            if root.last_key_value().is_some_and(|(last, _)| *last >= path) {
                return Err(DecodeError::Tag {
                    what: "source root order",
                    tag: 0,
                });
            }
            root.insert(path, blob);
        }
        r.finish()?;
        Ok(root)
    })();
    decoded.map_err(|e| LoadError::Decode(*hash, e))
}

/// Reads the blob named `hash`: the file's bytes, checked against the name.
pub fn read_blob(
    get: &dyn Fn(&Hash) -> std::io::Result<Vec<u8>>,
    hash: &Hash,
) -> Result<Vec<u8>, LoadError> {
    let mut bytes = tree::read_chunk(get, hash)?;
    if bytes.first() != Some(&BLOB) {
        return Err(LoadError::Decode(
            *hash,
            DecodeError::Tag {
                what: "source blob chunk",
                tag: bytes.first().copied().unwrap_or(0),
            },
        ));
    }
    bytes.remove(0);
    Ok(bytes)
}

/// Compare the proposed members with a checked root. The caller supplies each
/// path once. Leave equal bytes alone and keep an absent file absent.
pub fn differences<'a>(
    root: &SourceRoot,
    members: impl IntoIterator<Item = (&'a str, Option<&'a [u8]>)>,
) -> Vec<SourceChange> {
    let mut changes = Vec::new();
    for (path, bytes) in members {
        match bytes {
            Some(bytes) if root.get(path) != Some(&blob_hash(bytes)) => {
                changes.push((Text::from(path), Some(bytes.to_vec())));
            }
            None if root.contains_key(path) => changes.push((Text::from(path), None)),
            _ => {}
        }
    }
    changes
}

pub(super) type Prepared = (SourceRoot, Vec<(Hash, Vec<u8>)>);

/// Prepare a sorted, unique set of borrowed members against a checked root.
/// Hash each candidate once. Copy changed bytes directly into their final
/// chunk, including on undo. A deletion has no blob but still needs a root.
pub(super) fn prepare_members(
    mut root: SourceRoot,
    members: &[(&str, Option<&[u8]>)],
) -> Option<Prepared> {
    let mut blobs = Vec::new();
    let mut removed = false;
    for &(path, bytes) in members {
        if let Some(bytes) = bytes {
            let hash = blob_hash(bytes);
            if let Some(current) = root.get_mut(path) {
                if *current == hash {
                    continue;
                }
                *current = hash;
            } else {
                root.insert(Text::from(path), hash);
            }
            blobs.push((hash, tagged_blob(bytes)));
        } else if root.remove(path).is_some() {
            removed = true;
        }
    }
    (removed || !blobs.is_empty()).then_some((root, blobs))
}

/// Apply the changes to the decoded root in memory. The stored root and all
/// earlier receipts stay immutable.
pub fn apply(mut next: SourceRoot, changes: &[SourceChange]) -> (SourceRoot, Vec<(Hash, Vec<u8>)>) {
    let mut blobs = Vec::new();
    for (path, bytes) in changes {
        match bytes {
            Some(bytes) => {
                let (hash, chunk) = blob_chunk(bytes);
                next.insert(path.clone(), hash);
                blobs.push((hash, chunk));
            }
            None => {
                next.remove(path);
            }
        }
    }
    (next, blobs)
}
