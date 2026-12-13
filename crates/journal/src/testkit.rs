//! Test support: a disk that crashes.

use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Mutex};

use crate::storage::{Fsync, Listing, SnapshotWriter, Storage};
pub use lince_scene::testkit::{Rng, random_batch, random_op, seed_scene};

#[cfg(feature = "measure")]
pub mod measure;

#[derive(Clone, Debug, Default)]
struct MemFile {
    data: Vec<u8>,
    /// Bytes guaranteed to survive a crash.
    durable: usize,
    /// Whether the file's name in the directory is durable; if not, a crash may lose the file.
    named: bool,
}

/// The files of a simulated disk.
#[derive(Clone, Debug, Default)]
pub struct MemDisk {
    files: BTreeMap<String, MemFile>,
}

impl MemDisk {
    /// What survives a crash now: every file keeps its durable bytes and any prefix of the rest,
    /// sometimes followed by garbage where a write was torn.
    pub fn crash(&self, rng: &mut Rng) -> MemDisk {
        let mut out = MemDisk::default();
        for (name, file) in &self.files {
            if !file.named && rng.chance(0.5) {
                continue;
            }
            let cut =
                file.durable + rng.below((file.data.len() - file.durable) as u64 + 1) as usize;
            let mut data = file.data[..cut].to_vec();
            if cut < file.data.len() && rng.chance(0.3) {
                data.extend((0..1 + rng.below(40)).map(|_| rng.next_u64() as u8));
            }
            let durable = data.len();
            out.files.insert(
                name.clone(),
                MemFile {
                    data,
                    durable,
                    named: true,
                },
            );
        }
        out
    }

    /// What survives when only the process dies: everything it wrote, synced or not.
    pub fn process_crash(&self) -> MemDisk {
        let mut out = self.clone();
        for f in out.files.values_mut() {
            f.durable = f.data.len();
            f.named = true;
        }
        out
    }

    /// Flips one random bit among the durable bytes of a random file whose name starts with
    /// `prefix`; returns the file name.
    pub fn rot(&mut self, rng: &mut Rng, prefix: &str) -> Option<String> {
        let names: Vec<String> = self
            .files
            .iter()
            .filter(|(n, f)| n.starts_with(prefix) && f.durable > 0)
            .map(|(n, _)| n.clone())
            .collect();
        let name = names.get(rng.below(names.len() as u64) as usize)?.clone();
        let file = self.files.get_mut(&name)?;
        let at = rng.below(file.durable as u64) as usize;
        file.data[at] ^= 1 << rng.below(8);
        Some(name)
    }

    pub fn durable_bytes(&self) -> usize {
        self.files.values().map(|f| f.durable).sum()
    }

    pub fn total_bytes(&self) -> usize {
        self.files.values().map(|f| f.data.len()).sum()
    }
}

/// [`Storage`] over a [`MemDisk`] shared with the test.
#[derive(Clone, Debug)]
pub struct MemStorage {
    pub disk: Arc<Mutex<MemDisk>>,
    current: Option<String>,
}

impl MemStorage {
    pub fn new(disk: MemDisk) -> MemStorage {
        MemStorage {
            disk: Arc::new(Mutex::new(disk)),
            current: None,
        }
    }

    pub fn snapshot_of_disk(&self) -> MemDisk {
        self.disk.lock().map(|d| d.clone()).unwrap_or_default()
    }

    fn with<T>(&self, f: impl FnOnce(&mut MemDisk) -> T) -> io::Result<T> {
        let mut disk = self.disk.lock().map_err(|_| io::Error::other("poisoned"))?;
        Ok(f(&mut disk))
    }
}

fn parse(name: &str, prefix: &str, suffix: &str) -> Option<u64> {
    name.strip_prefix(prefix)?
        .strip_suffix(suffix)?
        .parse()
        .ok()
}

impl Storage for MemStorage {
    fn list(&self) -> io::Result<Listing> {
        self.with(|d| {
            let mut out = Listing::default();
            for name in d.files.keys() {
                if let Some(n) = parse(name, "snapshot-", ".scene") {
                    out.snapshots.push(n);
                } else if let Some(n) = parse(name, "journal-", ".log") {
                    out.segments.push(n);
                }
            }
            out
        })
    }

    fn read_snapshot(&self, seq: u64) -> io::Result<Vec<u8>> {
        self.with(|d| {
            d.files
                .get(&format!("snapshot-{seq:020}.scene"))
                .map(|f| f.data.clone())
        })?
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn read_segment(&self, base: u64) -> io::Result<Vec<u8>> {
        self.with(|d| {
            d.files
                .get(&format!("journal-{base:020}.log"))
                .map(|f| f.data.clone())
        })?
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn begin_segment(&mut self, base: u64, header: &[u8]) -> io::Result<()> {
        let name = format!("journal-{base:020}.log");
        self.with(|d| {
            d.files.insert(
                name.clone(),
                MemFile {
                    data: header.to_vec(),
                    durable: 0,
                    named: false,
                },
            )
        })?;
        self.current = Some(name);
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        let name = self
            .current
            .clone()
            .ok_or_else(|| io::Error::other("no segment"))?;
        self.with(|d| {
            d.files
                .get_mut(&name)
                .map(|f| f.data.extend_from_slice(bytes))
        })?
        .ok_or_else(|| io::Error::other("segment vanished"))
    }

    fn sync_job(&mut self) -> io::Result<Box<dyn Fsync>> {
        let name = self
            .current
            .clone()
            .ok_or_else(|| io::Error::other("no segment"))?;
        let upto = self.with(|d| d.files.get(&name).map_or(0, |f| f.data.len()))?;
        Ok(Box::new(MemSync {
            disk: Arc::clone(&self.disk),
            name,
            upto,
        }))
    }

    fn remove_segment(&mut self, base: u64) -> io::Result<()> {
        self.with(|d| {
            d.files
                .remove(&format!("journal-{base:020}.log"))
                .map(|_| ())
        })?
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn remove_snapshot(&mut self, seq: u64) -> io::Result<()> {
        self.with(|d| {
            d.files
                .remove(&format!("snapshot-{seq:020}.scene"))
                .map(|_| ())
        })?
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn snapshot_writer(&self) -> Box<dyn SnapshotWriter> {
        Box::new(MemSnapshotWriter {
            disk: Arc::clone(&self.disk),
        })
    }
}

/// A sync of a simulated segment: what was appended before it was made becomes durable when it
/// runs; a crash before that loses it.
struct MemSync {
    disk: Arc<Mutex<MemDisk>>,
    name: String,
    upto: usize,
}

impl Fsync for MemSync {
    fn run(self: Box<Self>) -> io::Result<()> {
        let mut disk = self.disk.lock().map_err(|_| io::Error::other("poisoned"))?;
        if let Some(f) = disk.files.get_mut(&self.name) {
            f.durable = f.durable.max(self.upto.min(f.data.len()));
            f.named = true;
        }
        Ok(())
    }
}

struct MemSnapshotWriter {
    disk: Arc<Mutex<MemDisk>>,
}

impl SnapshotWriter for MemSnapshotWriter {
    fn write(&mut self, seq: u64, bytes: &[u8]) -> io::Result<()> {
        let mut disk = self.disk.lock().map_err(|_| io::Error::other("poisoned"))?;
        disk.files.insert(
            format!("snapshot-{seq:020}.scene"),
            MemFile {
                data: bytes.to_vec(),
                durable: bytes.len(),
                named: true,
            },
        );
        Ok(())
    }

    fn remove(&mut self, snapshots: &[u64], segments: &[u64]) -> io::Result<()> {
        let mut disk = self.disk.lock().map_err(|_| io::Error::other("poisoned"))?;
        for seq in snapshots {
            disk.files.remove(&format!("snapshot-{seq:020}.scene"));
        }
        for base in segments {
            disk.files.remove(&format!("journal-{base:020}.log"));
        }
        Ok(())
    }
}
