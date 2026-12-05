//! Outputs: a worker writes them to its staging folder; once it has ended, the launcher hashes
//! each one again and hands those that match to an [`Adopt`] by hash. Nothing a worker writes
//! reaches a document by any other path.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::protocol::Output;

/// Where adopted outputs go: the content store.
pub trait Adopt {
    /// Takes the staged file at `staged`, whose BLAKE3 hash is `hash`; returns where it is kept.
    fn adopt(&mut self, name: &str, hash: &blake3::Hash, staged: &Path) -> io::Result<PathBuf>;
}

/// A content-addressed folder: each output under its hash, kept once. It should be on the same
/// file system as the workers' scratch folder (adoption is then a rename).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentDir {
    root: PathBuf,
}

impl ContentDir {
    pub fn new(root: impl Into<PathBuf>) -> io::Result<ContentDir> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        Ok(ContentDir { root })
    }

    pub fn path_of(&self, hash: &blake3::Hash) -> PathBuf {
        self.root.join(hash.to_hex().as_str())
    }

    pub fn contains(&self, hash: &blake3::Hash) -> bool {
        self.path_of(hash).is_file()
    }
}

impl Adopt for ContentDir {
    fn adopt(&mut self, _name: &str, hash: &blake3::Hash, staged: &Path) -> io::Result<PathBuf> {
        let to = self.path_of(hash);
        if to.is_file() {
            fs::remove_file(staged)?;
            return Ok(to);
        }
        if fs::rename(staged, &to).is_err() {
            fs::copy(staged, &to)?;
            fs::remove_file(staged)?;
        }
        Ok(to)
    }
}

/// Keeps nothing: the staged files go with the staging folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Discard;

impl Adopt for Discard {
    fn adopt(&mut self, _name: &str, _hash: &blake3::Hash, staged: &Path) -> io::Result<PathBuf> {
        Ok(staged.to_path_buf())
    }
}

/// An output as adopted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adopted {
    pub name: String,
    pub hash: blake3::Hash,
    pub len: u64,
    pub kept: PathBuf,
}

/// Whether `name` is one plain file name (no folder, no `.` or `..`).
pub fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\0')
}

/// Checks each output against what is in `staging` (a regular file, not a link, of the length and
/// hash the worker gave) and adopts it. The worker must have ended: nothing may change the files
/// meanwhile.
pub fn adopt_outputs(
    staging: &Path,
    outputs: &[Output],
    store: &mut dyn Adopt,
) -> Result<Vec<Adopted>, String> {
    let mut adopted = Vec::with_capacity(outputs.len());
    for output in outputs {
        if !plain_name(&output.name) {
            return Err(format!("output {:?} is not a plain file name", output.name));
        }
        let path = staging.join(&output.name);
        let file: File = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
            .map_err(|e| format!("output {}: {e}", output.name))?;
        let meta = file
            .metadata()
            .map_err(|e| format!("output {}: {e}", output.name))?;
        if !meta.is_file() || meta.len() != output.len {
            return Err(format!(
                "output {} is not the regular file of {} bytes the worker named",
                output.name, output.len
            ));
        }
        let mut hasher = blake3::Hasher::new();
        io::copy(&mut &file, &mut hasher).map_err(|e| format!("output {}: {e}", output.name))?;
        let hash = hasher.finalize();
        if hash.as_bytes() != &output.hash {
            return Err(format!(
                "output {} does not have the hash the worker gave",
                output.name
            ));
        }
        let kept = store
            .adopt(&output.name, &hash, &path)
            .map_err(|e| format!("output {} was not adopted: {e}", output.name))?;
        adopted.push(Adopted {
            name: output.name.clone(),
            hash,
            len: output.len,
            kept,
        });
    }
    Ok(adopted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_are_adopted_by_hash_and_a_wrong_one_is_refused() {
        let scratch = tempfile::tempdir().expect("scratch");
        let staging = scratch.path().join("staging");
        fs::create_dir(&staging).expect("staging");
        fs::write(staging.join("result"), b"product").expect("written");
        let mut store = ContentDir::new(scratch.path().join("store")).expect("store");
        let good = Output {
            name: "result".into(),
            hash: *blake3::hash(b"product").as_bytes(),
            len: 7,
        };
        let adopted =
            adopt_outputs(&staging, std::slice::from_ref(&good), &mut store).expect("adopted");
        assert_eq!(adopted.len(), 1);
        assert!(store.contains(&blake3::hash(b"product")));
        assert!(!staging.join("result").exists());

        fs::write(staging.join("lie"), b"other").expect("written");
        let lie = Output {
            name: "lie".into(),
            hash: *blake3::hash(b"product").as_bytes(),
            len: 5,
        };
        assert!(adopt_outputs(&staging, &[lie], &mut store).is_err());

        std::os::unix::fs::symlink("/etc/hostname", staging.join("link")).expect("link");
        let link = Output {
            name: "link".into(),
            hash: [0; 32],
            len: 0,
        };
        assert!(adopt_outputs(&staging, &[link], &mut store).is_err());
        assert!(!plain_name("../escape"));
        assert!(!plain_name(".."));
        assert!(plain_name("digest"));
    }
}
