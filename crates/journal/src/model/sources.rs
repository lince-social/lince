use std::collections::BTreeMap;

use lince_scene::model::Text;

use super::codec::{Hash, get_hash, put_hash};
use super::tree::{self, LoadError};
use crate::codec::{DecodeError, Reader, Writer};

pub const SOURCES: u8 = 7;
pub const BLOB: u8 = 9;

pub type SourceRoot = BTreeMap<Text, Hash>;

pub type SourceChange = (Text, Option<Vec<u8>>);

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

pub fn blob_hash(bytes: &[u8]) -> Hash {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[BLOB]);
    hasher.update(bytes);
    *hasher.finalize().as_bytes()
}

pub fn root_chunk(root: &SourceRoot) -> (Hash, Vec<u8>) {
    encode_root(root.iter().map(|(path, hash)| (&**path, hash)))
}

fn encode_root<'a>(
    entries: impl ExactSizeIterator<Item = (&'a str, &'a Hash)> + Clone,
) -> (Hash, Vec<u8>) {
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
