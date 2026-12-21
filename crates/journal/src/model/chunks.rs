//! Where a model store keeps its chunks: one file per chunk, named by the hexadecimal BLAKE3
//! digest of its bytes (the directory form of M1.R8). A chunk is written whole or not at all,
//! so a chunk that is there is the chunk its name says, and one written once is never written
//! again: snapshots share every chunk they have in common.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::codec::Hash;

/// Chunk storage of a model store.
pub trait Chunks: Send + 'static {
    /// Whether the chunk is stored.
    fn has(&self, hash: &Hash) -> bool;
    fn get(&self, hash: &Hash) -> io::Result<Vec<u8>>;
    /// Stores a chunk atomically; one already stored is left as it is.
    fn put(&mut self, hash: &Hash, bytes: &[u8]) -> io::Result<()>;
    /// Stage a group of chunks before the caller's directory sync. The
    /// caller must wait for that sync before publishing a reference to any
    /// member, including on a retry after an error.
    fn put_all(&mut self, chunks: &[(Hash, Vec<u8>)]) -> io::Result<()> {
        for (hash, bytes) in chunks {
            self.put(hash, bytes)?;
        }
        Ok(())
    }
    /// Makes the chunks stored so far durable, with their names.
    fn sync(&mut self) -> io::Result<()>;
}

/// The chunks of a model store in a directory.
#[derive(Debug)]
pub struct DirChunks {
    dir: PathBuf,
    _writer: Option<crate::writer::Lease>,
}

struct Pending {
    file: File,
    name: Unpublished,
    path: PathBuf,
}

/// A failed write, data sync or rename also drops the other pending
/// members of the group. A crash is handled by DirChunks::open.
struct Unpublished(PathBuf);

impl Drop for Unpublished {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

impl Pending {
    fn publish_group(group: std::vec::Drain<'_, Self>) -> io::Result<()> {
        // Finish data writes before dirtying the directory with any
        // rename. A failure syncing the last member still leaves the
        // whole group unpublished and removes its temporary files.
        for chunk in group.as_slice() {
            chunk.file.sync_data()?;
        }
        for chunk in group {
            chunk.publish_synced()?;
        }
        Ok(())
    }

    /// Publish only after every member of the group has synced its data.
    fn publish_synced(mut self) -> io::Result<()> {
        drop(self.file);
        fs::rename(&self.name.0, self.path)?;
        self.name.0.clear();
        Ok(())
    }
}

impl DirChunks {
    /// Opens (creating it if needed) the chunk directory `dir`, and removes chunks left
    /// half-written by a crash.
    pub fn open(dir: &Path) -> io::Result<DirChunks> {
        let writer = crate::writer::for_journal(dir)?;
        fs::create_dir_all(dir)?;
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name();
            if name.to_str().is_some_and(|n| n.ends_with(".tmp")) {
                fs::remove_file(dir.join(&name))?;
            }
        }
        Ok(DirChunks {
            dir: dir.to_path_buf(),
            _writer: writer,
        })
    }

    fn path(&self, hash: &Hash) -> PathBuf {
        self.dir.join(blake3::Hash::from_bytes(*hash).to_hex().as_str())
    }

    fn stage(&self, hash: &Hash, bytes: &[u8]) -> io::Result<Option<Pending>> {
        let path = self.path(hash);
        match fs::symlink_metadata(&path) {
            Ok(entry) => {
                // Undo often reuses both an old blob and its root. A file
                // with the right name can have been damaged in the meantime.
                // Check it against the exact proposed bytes before publishing
                // a receipt. Never overwrite the old revision on a mismatch.
                let damaged = || {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "the bytes of {} disagree with the proposed revision",
                            path.display()
                        ),
                    )
                };
                if !entry.is_file() || entry.len() != bytes.len() as u64 {
                    return Err(damaged());
                }
                let mut file = File::open(&path)?;
                let mut buffer = [0; 8192];
                for expected in bytes.chunks(buffer.len()) {
                    let part = &mut buffer[..expected.len()];
                    file.read_exact(part)?;
                    if part != expected {
                        return Err(damaged());
                    }
                }
                if file.read(&mut buffer[..1])? != 0 {
                    return Err(damaged());
                }
                return Ok(None);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let temp = path.with_extension("tmp");
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        let mut chunk = Pending {
            file,
            name: Unpublished(temp),
            path,
        };
        chunk.file.write_all(bytes)?;
        Ok(Some(chunk))
    }
}

impl Chunks for DirChunks {
    fn has(&self, hash: &Hash) -> bool {
        self.path(hash).is_file()
    }

    fn get(&self, hash: &Hash) -> io::Result<Vec<u8>> {
        fs::read(self.path(hash))
    }

    fn put(&mut self, hash: &Hash, bytes: &[u8]) -> io::Result<()> {
        if let Some(pending) = self.stage(hash, bytes)? {
            pending.file.sync_data()?;
            pending.publish_synced()?;
        }
        Ok(())
    }

    fn put_all(&mut self, chunks: &[(Hash, Vec<u8>)]) -> io::Result<()> {
        // A board edit normally adds a source blob and its new root. Give
        // the filesystem both writes before the first data sync. Keep the
        // number of open handles bounded during a multi-file import.
        const BATCH: usize = 8;
        let mut pending = Vec::with_capacity(chunks.len().min(BATCH));
        for group in chunks.chunks(BATCH) {
            for (i, (hash, bytes)) in group.iter().enumerate() {
                // Equal members share a temporary name. A previous group
                // has already renamed it by the time we stage this group.
                if group[..i].iter().any(|(earlier, _)| earlier == hash) {
                    continue;
                }
                if let Some(chunk) = self.stage(hash, bytes)? {
                    pending.push(chunk);
                }
            }
            Pending::publish_group(pending.drain(..))?;
        }
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        File::open(&self.dir)?.sync_all()
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn a_late_data_sync_failure_leaves_no_chunk_of_the_group_published() {
    let dir = tempfile::tempdir().unwrap();
    let mut chunks = DirChunks::open(dir.path()).unwrap();
    let bytes = [b"board".to_vec(), b"root".to_vec()];
    let members = bytes.map(|data| (*blake3::hash(&data).as_bytes(), data));
    let mut group: Vec<_> = members
        .iter()
        .map(|(hash, data)| chunks.stage(hash, data).unwrap().unwrap())
        .collect();

    // The first descriptor is a regular file. Linux refuses fdatasync
    // on the second descriptor even though both writes have completed.
    group[1].file = File::open("/dev/null").unwrap();
    assert!(Pending::publish_group(group.drain(..)).is_err());
    for (hash, _) in &members {
        assert!(!chunks.has(hash));
        assert!(!chunks.path(hash).with_extension("tmp").exists());
    }
    chunks.put_all(&members).unwrap();
    chunks.sync().unwrap();
    for (hash, data) in members {
        assert_eq!(chunks.get(&hash).unwrap(), data);
    }
}
