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
    encode_root(root.iter().map(|(path, hash)| (&**path, hash)))
}

fn encode_root<'a>(
    entries: impl ExactSizeIterator<Item = (&'a str, &'a Hash)> + Clone,
) -> (Hash, Vec<u8>) {
    // The paths typically take as much room as the hashes. Leave room for
    // the length prefixes too, so a large board does not double the buffer.
    let paths: usize = entries.clone().map(|(path, _)| path.len()).sum();
    let mut chunk = Vec::with_capacity(11 + 34 * entries.len() + paths);
    chunk.push(SOURCES);
    let mut w = Writer { buf: &mut chunk };
    w.var(entries.len() as u64);
    for (path, hash) in entries {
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
    let mut root = SourceRoot::new();
    visit_root(&bytes, |path, blob| {
        root.insert(Text::from(path), blob);
    })
    .map_err(|e| LoadError::Decode(*hash, e))?;
    Ok(root)
}

/// The editor only needs borrowed paths. Check the entire encoding, including
/// untouched entries, with the same reader used for history and recovery.
fn visit_root<'a>(
    bytes: &'a [u8],
    mut visit: impl FnMut(&'a str, Hash),
) -> Result<(), DecodeError> {
    let mut r = Reader::new(bytes);
    let kind = r.u8()?;
    if kind != SOURCES {
        return Err(DecodeError::Tag {
            what: "source root chunk",
            tag: kind,
        });
    }
    let n = r.count(33)?;
    let mut previous = None;
    for _ in 0..n {
        let path = std::str::from_utf8(r.bytes()?).map_err(|_| DecodeError::Utf8)?;
        let blob = get_hash(&mut r)?;
        if previous.is_some_and(|last| last >= path) {
            return Err(DecodeError::Tag {
                what: "source root order",
                tag: 0,
            });
        }
        visit(path, blob);
        previous = Some(path);
    }
    r.finish()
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

pub(super) struct Prepared {
    pub root: (Hash, Vec<u8>),
    pub blobs: Vec<(Hash, Vec<u8>)>,
}

/// Merge two sorted sequences. A single edit in a large assembly need not
/// allocate a string and a map entry for every unaffected board. The borrowed
/// paths are valid only while making this revision, never across edits.
pub(super) fn prepare_members(
    get: &dyn Fn(&Hash) -> std::io::Result<Vec<u8>>,
    current: Option<&Hash>,
    members: &[(&str, Option<&[u8]>)],
) -> Result<Option<Prepared>, LoadError> {
    let bytes;
    let mut entries = Vec::new();
    let mut blobs = Vec::new();
    let mut removed = false;
    let mut changes = members.iter().copied().peekable();
    if let Some(hash) = current {
        bytes = tree::read_chunk(get, hash)?;
        // Each row needs a length byte and a 32-byte hash at minimum.
        entries.reserve(bytes.len() / 33);
        visit_root(&bytes, |path, old| {
            while let Some((name, data)) = changes.next_if(|(name, _)| *name < path) {
                let Some(data) = data else { continue };
                let chunk = blob_chunk(data);
                entries.push((name, chunk.0));
                blobs.push(chunk);
            }
            match changes.next_if(|(name, _)| *name == path) {
                Some((_, None)) => removed = true,
                Some((_, Some(data))) => {
                    let new = blob_hash(data);
                    if new != old {
                        blobs.push((new, tagged_blob(data)));
                    }
                    entries.push((path, new));
                }
                None => entries.push((path, old)),
            }
        })
        .map_err(|e| LoadError::Decode(*hash, e))?;
    }
    for (path, data) in changes {
        if let Some(data) = data {
            let chunk = blob_chunk(data);
            entries.push((path, chunk.0));
            blobs.push(chunk);
        }
    }
    Ok((removed || !blobs.is_empty()).then(|| Prepared {
        root: encode_root(entries.iter().map(|(path, hash)| (*path, hash))),
        blobs,
    }))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merging_edits_across_the_root_count_boundary_matches_explicit_changes() {
        let before: SourceRoot = (0..127)
            .map(|i| (Text::from(format!("slot-{i:03}")), blob_hash(b"board")))
            .collect();
        let changes: &[(&str, Option<&[u8]>)] = &[
            ("first", Some(b"first")),
            ("slot-000", None),
            ("slot-001", Some(b"board")),
            ("slot-003a", None),
            ("slot-004a", Some(b"inserted")),
            ("slot-063", Some(b"moved")),
            ("slot-126", None),
            ("tail", Some(b"")),
        ];
        let (hash, bytes) = root_chunk(&before);
        let get = |key: &Hash| {
            assert_eq!(key, &hash);
            Ok(bytes.clone())
        };
        let prepared = prepare_members(&get, Some(&hash), changes)
            .unwrap()
            .unwrap();
        let explicit = differences(&before, changes.iter().copied());
        let (after, blobs) = apply(before, &explicit);
        assert_eq!(after.len(), 128);
        assert_eq!(prepared.root, root_chunk(&after));
        assert_eq!(prepared.blobs, blobs);
        assert!(
            prepare_members(&get, Some(&hash), &changes[2..4])
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn an_early_change_still_checks_the_untouched_tail_of_the_root() {
        let paths = ["a", "b", "c"];
        let blob = blob_hash(b"board");
        let (_, good) = encode_root(paths.iter().map(|path| (*path, &blob)));
        let (_, duplicate) = encode_root(["a", "b", "b"].into_iter().map(|path| (path, &blob)));
        let (_, reversed) = encode_root(["a", "c", "b"].into_iter().map(|path| (path, &blob)));
        let mut trailing = good.clone();
        trailing.push(0);
        let mut truncated = good;
        truncated.truncate(truncated.len() - 1);
        for bytes in [duplicate, reversed, trailing, truncated] {
            let hash = tree::digest(&bytes);
            let get = |_: &Hash| Ok(bytes.clone());
            assert!(matches!(read_root(&get, &hash), Err(LoadError::Decode(..))));
            assert!(matches!(
                prepare_members(&get, Some(&hash), &[("a", Some(b"moved"))]),
                Err(LoadError::Decode(..))
            ));
        }
    }
}
