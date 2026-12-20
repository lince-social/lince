//! Where a model store keeps its chunks: one file per chunk, named by the hexadecimal BLAKE3
//! digest of its bytes (the directory form of M1.R8). A chunk is written whole or not at all,
//! so a chunk that is there is the chunk its name says, and one written once is never written
//! again: snapshots share every chunk they have in common.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::codec::Hash;

/// Chunk storage of a model store.
pub trait Chunks: Send + 'static {
    /// Whether the chunk is stored.
    fn has(&self, hash: &Hash) -> bool;
    fn get(&self, hash: &Hash) -> io::Result<Vec<u8>>;
    /// Stores a chunk atomically; one already stored is left as it is.
    fn put(&mut self, hash: &Hash, bytes: &[u8]) -> io::Result<()>;
    /// Makes the chunks stored so far durable, with their names.
    fn sync(&mut self) -> io::Result<()>;
}

/// The chunks of a model store in a directory.
#[derive(Debug)]
pub struct DirChunks {
    dir: PathBuf,
    _writer: Option<crate::writer::Lease>,
}

fn hex(hash: &Hash) -> String {
    super::tree::Revision(*hash).to_string()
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
        self.dir.join(hex(hash))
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
        let path = self.path(hash);
        if path.is_file() {
            return Ok(());
        }
        let temp = self.dir.join(format!("{}.tmp", hex(hash)));
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_data()?;
        drop(file);
        fs::rename(temp, path)
    }

    fn sync(&mut self) -> io::Result<()> {
        File::open(&self.dir)?.sync_all()
    }
}
