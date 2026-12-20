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
    adopt_unless(staging, outputs, store, &|| false)?
        .ok_or_else(|| "output adoption was cancelled".to_string())
}

/// Recheck the grant while reading each bounded chunk of staged data.
/// Nothing has left the worker's directory when cancellation is observed.
pub(crate) fn hash_unless(
    mut file: File,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<Option<blake3::Hash>> {
    use io::Read;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0_u8; 32 * 1024];
    loop {
        if cancelled() {
            return Ok(None);
        }
        match file.read(&mut buffer) {
            Ok(0) => return Ok(Some(hasher.finalize())),
            Ok(n) => { hasher.update(&buffer[..n]); }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Validate the entire private set before the first call to the store.
/// A cancellation up to the publication boundary or an invalid last file
/// cannot leave a prefix adopted. After that point finish the whole set.
pub(crate) fn adopt_unless(
    staging: &Path,
    outputs: &[Output],
    store: &mut dyn Adopt,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Vec<Adopted>>, String> {
    let mut verified = Vec::with_capacity(outputs.len());
    let mut names = std::collections::BTreeSet::new();
    for output in outputs {
        if cancelled() {
            return Ok(None);
        }
        if !names.insert(&output.name) {
            return Err(format!("duplicate staged name {:?}", output.name));
        }
        if !plain_name(&output.name) {
            return Err(format!("output {:?} is not a plain file name", output.name));
        }
        let path = staging.join(&output.name);
        let file: File = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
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
        let Some(hash) = hash_unless(file, cancelled)
            .map_err(|e| format!("output {}: {e}", output.name))?
        else {
            return Ok(None);
        };
        if hash.as_bytes() != &output.hash {
            return Err(format!(
                "output {} does not have the hash the worker gave",
                output.name
            ));
        }
        verified.push((output, path, hash));
    }
    if cancelled() {
        return Ok(None);
    }
    let mut adopted = Vec::with_capacity(outputs.len());
    for (output, path, hash) in verified {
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
    Ok(Some(adopted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_or_a_bad_tail_during_staging_cannot_publish_the_first_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut store = ContentDir::new(root.join("store")).unwrap();
        let bytes = vec![7; 128 * 1024];
        let mut files: Vec<_> = ["one", "two"].into_iter().map(|name| {
            fs::write(root.join(name), &bytes).unwrap();
            Output { name: name.into(), hash: *blake3::hash(&bytes).as_bytes(), len: bytes.len() as u64 }
        }).collect();
        let both_staged = || root.join("two").exists() && root.join("one").exists();
        // Interrupt a read of the second file, with the first already verified.
        let polls = std::cell::Cell::new(0);
        let result = adopt_unless(root, &files, &mut store, &|| {
            polls.set(polls.get() + 1);
            polls.get() >= 9
        });
        assert_eq!(result.unwrap(), None);
        assert!(both_staged());
        files[1].hash = [0; 32];
        assert!(adopt_outputs(root, &files, &mut store).is_err());
        assert!(both_staged());
        assert_eq!(fs::read_dir(root.join("store")).unwrap().count(), 0);
    }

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
