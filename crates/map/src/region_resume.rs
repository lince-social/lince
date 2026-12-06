//! Verified per-tile checkpoints. The old completed package and its manifest are never modified.
use crate::{
    Tile,
    region::Definition,
    source::{MAX_DECODED_BYTES, Settings},
};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
pub(super) struct Resume {
    dir: PathBuf,
    _lock: fs::File,
}
impl Resume {
    pub fn open(
        parent: &Path,
        dest: &Path,
        d: &Definition,
        settings: &Settings,
    ) -> Result<Self, String> {
        let mut hash = blake3::Hasher::new();
        hash.update(dest.as_os_str().as_encoded_bytes());
        hash.update(&serde_json::to_vec(&(d, settings)).map_err(|e| e.to_string())?);
        let dir = parent.join(format!(".lince-region-resume-{}", hash.finalize().to_hex()));
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
        if !fs::symlink_metadata(&dir)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_dir()
        {
            return Err("Invalid regional checkpoint directory".into());
        }
        let lock = fs::File::open(&dir).map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|_| "Another acquisition already owns these checkpoints")?;
        Ok(Self { dir, _lock: lock })
    }
    fn path(&self, t: Tile) -> PathBuf {
        self.dir.join(format!("{}-{}-{}.tile", t.z, t.x, t.y))
    }
    pub fn load(&self, t: Tile) -> Result<Option<Vec<u8>>, String> {
        let p = self.path(t);
        let meta = match fs::symlink_metadata(&p) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        if !meta.is_file() || meta.len() > MAX_DECODED_BYTES as u64 + 32 || meta.len() < 32 {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        fs::File::open(p)
            .map_err(|e| e.to_string())?
            .take(MAX_DECODED_BYTES as u64 + 33)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() < 32
            || bytes.len() > MAX_DECODED_BYTES + 32
            || blake3::hash(&bytes[32..]).as_bytes() != &bytes[..32]
        {
            return Ok(None);
        }
        Ok(Some(bytes.split_off(32)))
    }
    pub fn store(&self, t: Tile, bytes: &[u8]) -> Result<(), String> {
        let temp = self.dir.join(format!("{}-{}-{}.part", t.z, t.x, t.y));
        match fs::remove_file(&temp) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        f.write_all(blake3::hash(bytes).as_bytes())
            .and_then(|_| f.write_all(bytes))
            .and_then(|_| f.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(&temp, self.path(t)).map_err(|e| e.to_string())
    }
    pub fn clear(&self, tiles: &[Tile]) {
        for &t in tiles {
            let _ = fs::remove_file(self.path(t));
        }
        let _ = fs::remove_dir(&self.dir);
    }
}
