//! Where the journal's files live.
//!
//! [`Storage`] is the journal's only access to the disk, so that the crash tests can swap in a
//! model of a disk that loses everything not yet made durable. [`DirStorage`] is the real one: a
//! directory with journal segments, snapshots and a lock.
//!
//! Layout of the directory:
//!
//! | File | Content |
//! | --- | --- |
//! | `journal-<base>.log` | entries with sequence numbers from `base` up to the next segment's base |
//! | `snapshot-<seq>.scene` | the whole scene after entry `seq` |
//! | `snapshot-<seq>.tmp` | a snapshot being written; never read |
//! | `lock` | held for as long as one journal has the directory open |

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The files present, by number, ascending.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub snapshots: Vec<u64>,
    pub segments: Vec<u64>,
}

/// Disk access of the journal.
pub trait Storage: Send + 'static {
    fn list(&self) -> io::Result<Listing>;
    fn read_snapshot(&self, seq: u64) -> io::Result<Vec<u8>>;
    fn read_segment(&self, base: u64) -> io::Result<Vec<u8>>;
    /// Creates segment `base` holding `header`, durably, and makes it the one appended to. A
    /// segment of that number that exists already is replaced.
    fn begin_segment(&mut self, base: u64, header: &[u8]) -> io::Result<()>;
    /// Appends to the current segment. Not durable until [`Storage::sync`].
    fn append(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Makes everything appended so far durable.
    fn sync(&mut self) -> io::Result<()>;
    fn remove_segment(&mut self, base: u64) -> io::Result<()>;
    fn remove_snapshot(&mut self, seq: u64) -> io::Result<()>;
    /// A handle that writes snapshots from another thread.
    fn snapshot_writer(&self) -> Box<dyn SnapshotWriter>;
}

/// Writes a snapshot atomically: after a crash either the whole snapshot is there or none of it.
pub trait SnapshotWriter: Send + 'static {
    fn write(&mut self, seq: u64, bytes: &[u8]) -> io::Result<()>;
}

/// The journal's files in a directory.
#[derive(Debug)]
pub struct DirStorage {
    dir: PathBuf,
    current: Option<File>,
    _lock: File,
}

fn segment_name(base: u64) -> String {
    format!("journal-{base:020}.log")
}

fn snapshot_name(seq: u64) -> String {
    format!("snapshot-{seq:020}.scene")
}

fn number(name: &str, prefix: &str, suffix: &str) -> Option<u64> {
    name.strip_prefix(prefix)?.strip_suffix(suffix)?.parse().ok()
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

impl DirStorage {
    /// Opens (creating it if needed) the journal directory `dir`, takes its lock, and removes
    /// snapshot files left half-written by a crash.
    pub fn open(dir: &Path) -> io::Result<DirStorage> {
        fs::create_dir_all(dir)?;
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("lock"))?;
        lock.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => {
                io::Error::new(io::ErrorKind::WouldBlock, format!("{} is open in another journal", dir.display()))
            }
            fs::TryLockError::Error(e) => e,
        })?;
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name();
            if name.to_str().is_some_and(|n| n.starts_with("snapshot-") && n.ends_with(".tmp")) {
                fs::remove_file(dir.join(&name))?;
            }
        }
        Ok(DirStorage { dir: dir.to_path_buf(), current: None, _lock: lock })
    }

    /// The directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Storage for DirStorage {
    fn list(&self) -> io::Result<Listing> {
        let mut out = Listing::default();
        for entry in fs::read_dir(&self.dir)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str() else { continue };
            if let Some(n) = number(name, "snapshot-", ".scene") {
                out.snapshots.push(n);
            } else if let Some(n) = number(name, "journal-", ".log") {
                out.segments.push(n);
            }
        }
        out.snapshots.sort_unstable();
        out.segments.sort_unstable();
        Ok(out)
    }

    fn read_snapshot(&self, seq: u64) -> io::Result<Vec<u8>> {
        fs::read(self.dir.join(snapshot_name(seq)))
    }

    fn read_segment(&self, base: u64) -> io::Result<Vec<u8>> {
        fs::read(self.dir.join(segment_name(base)))
    }

    fn begin_segment(&mut self, base: u64, header: &[u8]) -> io::Result<()> {
        let path = self.dir.join(segment_name(base));
        let mut file = OpenOptions::new().create(true).write(true).truncate(true).open(&path)?;
        file.write_all(header)?;
        file.sync_all()?;
        sync_dir(&self.dir)?;
        self.current = Some(file);
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        match &mut self.current {
            Some(file) => file.write_all(bytes),
            None => Err(io::Error::other("no journal segment is open")),
        }
    }

    fn sync(&mut self) -> io::Result<()> {
        match &self.current {
            Some(file) => file.sync_data(),
            None => Ok(()),
        }
    }

    fn remove_segment(&mut self, base: u64) -> io::Result<()> {
        fs::remove_file(self.dir.join(segment_name(base)))
    }

    fn remove_snapshot(&mut self, seq: u64) -> io::Result<()> {
        fs::remove_file(self.dir.join(snapshot_name(seq)))
    }

    fn snapshot_writer(&self) -> Box<dyn SnapshotWriter> {
        Box::new(DirSnapshotWriter { dir: self.dir.clone() })
    }
}

struct DirSnapshotWriter {
    dir: PathBuf,
}

impl SnapshotWriter for DirSnapshotWriter {
    fn write(&mut self, seq: u64, bytes: &[u8]) -> io::Result<()> {
        let temp = self.dir.join(format!("snapshot-{seq:020}.tmp"));
        let mut file = OpenOptions::new().create(true).write(true).truncate(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, self.dir.join(snapshot_name(seq)))?;
        sync_dir(&self.dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_the_lock() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut s = DirStorage::open(dir.path()).expect("open");
        assert!(DirStorage::open(dir.path()).is_err(), "a second journal on the same directory is refused");
        s.begin_segment(1, b"head").expect("segment");
        s.append(b"-tail").expect("append");
        s.sync().expect("sync");
        s.snapshot_writer().write(7, b"snap").expect("snapshot");
        fs::write(dir.path().join("snapshot-00000000000000000009.tmp"), b"half").expect("temp");
        assert_eq!(s.list().expect("list"), Listing { snapshots: vec![7], segments: vec![1] });
        assert_eq!(s.read_segment(1).expect("read"), b"head-tail");
        assert_eq!(s.read_snapshot(7).expect("read"), b"snap");
        drop(s);
        let s = DirStorage::open(dir.path()).expect("reopen after the lock is released");
        assert!(!dir.path().join("snapshot-00000000000000000009.tmp").exists(), "half-written snapshots are removed");
        assert_eq!(s.list().expect("list").snapshots, [7]);
    }
}
