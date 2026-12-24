use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::pack::MAX_BLOB;
use super::{Blobs, Hash, digest, from_hex, hex};

pub const ROOT_FILE: &str = "root";
pub const BLOBS: &str = "blobs";

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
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

#[derive(Debug)]
pub struct DirPackage {
    dir: PathBuf,
    root: Hash,
}

impl DirPackage {
    pub fn open(dir: &Path) -> io::Result<DirPackage> {
        let text = fs::read(dir.join(ROOT_FILE))?;
        if text.len() != 64 {
            return Err(invalid("the package's root file does not hold one digest"));
        }
        let root = std::str::from_utf8(&text)
            .ok()
            .and_then(from_hex)
            .ok_or_else(|| invalid("the package's root file does not hold one digest"))?;
        Ok(DirPackage {
            dir: dir.to_path_buf(),
            root,
        })
    }

    pub fn create(dir: &Path, root: Hash) -> io::Result<DirPackage> {
        fs::create_dir_all(dir.join(BLOBS))?;
        let path = dir.join(ROOT_FILE);
        if path.exists() {
            let existing = DirPackage::open(dir)?;
            if existing.root != root {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "the folder already holds another package",
                ));
            }
        } else {
            write_whole(&path, hex(&root).as_bytes())?;
        }
        Ok(DirPackage {
            dir: dir.to_path_buf(),
            root,
        })
    }

    pub fn write(
        dir: &Path,
        root: Hash,
        blobs: &BTreeMap<Hash, Vec<u8>>,
    ) -> io::Result<DirPackage> {
        let package = DirPackage::create(dir, root)?;
        for (hash, bytes) in blobs {
            package.put(hash, bytes)?;
        }
        package.sync()?;
        Ok(package)
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    fn blob_path(&self, hash: &Hash) -> PathBuf {
        self.dir.join(BLOBS).join(hex(hash))
    }

    pub fn put(&self, hash: &Hash, bytes: &[u8]) -> io::Result<bool> {
        if digest(bytes) != *hash {
            return Err(invalid("the blob is not what its digest names"));
        }
        let path = self.blob_path(hash);
        if path.is_file() {
            return Ok(false);
        }
        write_whole(&path, bytes)?;
        Ok(true)
    }

    pub fn remove(&self, hash: &Hash) -> io::Result<()> {
        fs::remove_file(self.blob_path(hash))
    }

    pub fn sync(&self) -> io::Result<()> {
        File::open(self.dir.join(BLOBS))?.sync_all()?;
        File::open(&self.dir)?.sync_all()
    }

    pub fn bytes(&self) -> u64 {
        self.hashes()
            .iter()
            .filter_map(|h| fs::symlink_metadata(self.blob_path(h)).ok())
            .map(|m| m.len())
            .sum()
    }
}

impl Blobs for DirPackage {
    fn root(&self) -> Hash {
        self.root
    }

    fn has(&self, hash: &Hash) -> bool {
        fs::symlink_metadata(self.blob_path(hash)).is_ok_and(|m| m.is_file())
    }

    fn get(&self, hash: &Hash) -> Option<Vec<u8>> {
        let path = self.blob_path(hash);
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_BLOB {
            return None;
        }
        let bytes = fs::read(path).ok()?;
        (digest(&bytes) == *hash).then_some(bytes)
    }

    fn hashes(&self) -> Vec<Hash> {
        let Ok(entries) = fs::read_dir(self.dir.join(BLOBS)) else {
            return Vec::new();
        };
        let mut out: Vec<Hash> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().to_str().and_then(from_hex))
            .collect();
        out.sort_unstable();
        out
    }
}
