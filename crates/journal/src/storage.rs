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
use std::sync::Arc;
#[cfg(all(test, feature = "measure"))]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(all(test, feature = "measure"))]
use std::time::{Duration, Instant};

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
    /// Creates segment `base` holding `header` and makes it the one appended to; a segment of
    /// that number that exists already is replaced. Waits for no disk: the file and its name in
    /// the directory become durable with the segment's first sync.
    fn begin_segment(&mut self, base: u64, header: &[u8]) -> io::Result<()>;
    /// Appends to the current segment. Not durable until a sync of it has run.
    fn append(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// A sync of everything appended so far, to run on another thread while appends go on. What
    /// is appended after this call is not covered by it.
    fn sync_job(&mut self) -> io::Result<Box<dyn Fsync>>;
    /// Makes everything appended so far durable, on this thread.
    fn sync(&mut self) -> io::Result<()> {
        self.sync_job()?.run()
    }
    fn remove_segment(&mut self, base: u64) -> io::Result<()>;
    fn remove_snapshot(&mut self, seq: u64) -> io::Result<()>;
    /// A handle that writes snapshots and removes old files from another thread.
    fn snapshot_writer(&self) -> Box<dyn SnapshotWriter>;
}

/// Writes snapshots and removes old files, on the journal's writer thread.
pub trait SnapshotWriter: Send + 'static {
    /// Writes a snapshot atomically: after a crash either the whole snapshot is there or none of
    /// it.
    fn write(&mut self, seq: u64, bytes: &[u8]) -> io::Result<()>;
    /// Removes snapshots and segments a newer snapshot made unnecessary. A file already gone is
    /// not an error.
    fn remove(&mut self, snapshots: &[u64], segments: &[u64]) -> io::Result<()>;
}

/// A sync made by [`Storage::sync_job`]: `fdatasync` of the segment as it stood.
pub trait Fsync: Send + 'static {
    fn run(self: Box<Self>) -> io::Result<()>;
}

#[cfg(all(test, feature = "measure"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FirstSegmentSync {
    pub total: Duration,
    pub file: Duration,
    pub directory: Duration,
}

/// The journal's files in a directory.
#[derive(Debug)]
pub struct DirStorage {
    dir: PathBuf,
    current: Option<Arc<File>>,
    /// Whether the current segment's name in the directory is durable yet.
    named: Arc<AtomicBool>,
    #[cfg(all(test, feature = "measure"))]
    first_sync: Option<Arc<OnceLock<FirstSegmentSync>>>,
    _lock: File,
    _writer: Option<crate::writer::Lease>,
}

fn segment_name(base: u64) -> String {
    format!("journal-{base:020}.log")
}

fn snapshot_name(seq: u64) -> String {
    format!("snapshot-{seq:020}.scene")
}

fn number(name: &str, prefix: &str, suffix: &str) -> Option<u64> {
    name.strip_prefix(prefix)?
        .strip_suffix(suffix)?
        .parse()
        .ok()
}

impl DirStorage {
    /// Opens (creating it if needed) the journal directory `dir`, takes its lock, and removes
    /// snapshot files left half-written by a crash.
    pub fn open(dir: &Path) -> io::Result<DirStorage> {
        let writer = crate::writer::for_journal(dir)?;
        fs::create_dir_all(dir)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))?;
        lock.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("{} is open in another journal", dir.display()),
            ),
            fs::TryLockError::Error(e) => e,
        })?;
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name();
            if name
                .to_str()
                .is_some_and(|n| n.starts_with("snapshot-") && n.ends_with(".tmp"))
            {
                fs::remove_file(dir.join(&name))?;
            }
        }
        Ok(DirStorage {
            dir: dir.to_path_buf(),
            current: None,
            named: Arc::new(AtomicBool::new(false)),
            #[cfg(all(test, feature = "measure"))]
            first_sync: None,
            _lock: lock,
            _writer: writer,
        })
    }

    #[cfg(all(test, feature = "measure"))]
    pub(crate) fn measure_first_sync(&mut self) -> Arc<OnceLock<FirstSegmentSync>> {
        let report = Arc::new(OnceLock::new());
        self.first_sync = Some(Arc::clone(&report));
        report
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
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)?;
        file.write_all(header)?;
        self.current = Some(Arc::new(file));
        self.named = Arc::new(AtomicBool::new(false));
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        match &self.current {
            Some(file) => (&**file).write_all(bytes),
            None => Err(io::Error::other("no journal segment is open")),
        }
    }

    fn sync_job(&mut self) -> io::Result<Box<dyn Fsync>> {
        match &self.current {
            Some(file) => Ok(Box::new(DirSync {
                file: Arc::clone(file),
                named: Arc::clone(&self.named),
                dir: self.dir.clone(),
                #[cfg(all(test, feature = "measure"))]
                first_sync: self.first_sync.take(),
            })),
            None => Err(io::Error::other("no journal segment is open")),
        }
    }

    fn remove_segment(&mut self, base: u64) -> io::Result<()> {
        fs::remove_file(self.dir.join(segment_name(base)))
    }

    fn remove_snapshot(&mut self, seq: u64) -> io::Result<()> {
        fs::remove_file(self.dir.join(snapshot_name(seq)))
    }

    fn snapshot_writer(&self) -> Box<dyn SnapshotWriter> {
        Box::new(DirSnapshotWriter {
            dir: self.dir.clone(),
        })
    }
}

struct DirSync {
    file: Arc<File>,
    named: Arc<AtomicBool>,
    dir: PathBuf,
    #[cfg(all(test, feature = "measure"))]
    first_sync: Option<Arc<OnceLock<FirstSegmentSync>>>,
}

impl Fsync for DirSync {
    fn run(self: Box<Self>) -> io::Result<()> {
        #[cfg(all(test, feature = "measure"))]
        let first = self
            .first_sync
            .as_ref()
            .map(|report| (report, Instant::now()));
        self.file.sync_data()?;
        #[cfg(all(test, feature = "measure"))]
        let first = first.map(|(report, start)| (report, start, start.elapsed()));
        if !self.named.load(Ordering::Acquire) {
            let directory = File::open(&self.dir)?;
            #[cfg(all(test, feature = "measure"))]
            let first = first.map(|timing| (timing, Instant::now()));
            directory.sync_all()?;
            #[cfg(all(test, feature = "measure"))]
            if let Some(((report, start, file), directory_start)) = first {
                let end = Instant::now();
                let _ = report.set(FirstSegmentSync {
                    total: end - start,
                    file,
                    directory: end - directory_start,
                });
            }
            drop(directory);
            self.named.store(true, Ordering::Release);
        }
        Ok(())
    }
}

struct DirSnapshotWriter {
    dir: PathBuf,
}

impl SnapshotWriter for DirSnapshotWriter {
    fn write(&mut self, seq: u64, bytes: &[u8]) -> io::Result<()> {
        let temp = self.dir.join(format!("snapshot-{seq:020}.tmp"));
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, self.dir.join(snapshot_name(seq)))?;
        File::open(&self.dir)?.sync_all()
    }

    fn remove(&mut self, snapshots: &[u64], segments: &[u64]) -> io::Result<()> {
        let names = snapshots
            .iter()
            .map(|s| snapshot_name(*s))
            .chain(segments.iter().map(|b| segment_name(*b)));
        for name in names {
            match fs::remove_file(self.dir.join(name)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "measure")]
    #[test]
    fn first_sync_timing_follows_the_first_job_across_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let mut storage = DirStorage::open(dir.path()).unwrap();
        let report = storage.measure_first_sync();
        storage.begin_segment(1, b"first").unwrap();
        let first = storage.sync_job().unwrap();
        storage.begin_segment(2, b"second").unwrap();
        storage.sync().unwrap();
        assert!(report.get().is_none());
        first.run().unwrap();
        let timing = *report
            .get()
            .expect("first segment file and directory synced");
        assert!(timing.total >= timing.file + timing.directory);
        storage.append(b"tail").unwrap();
        storage.sync().unwrap();
        assert_eq!(report.get(), Some(&timing));
    }

    #[test]
    fn files_and_the_lock() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut s = DirStorage::open(dir.path()).expect("open");
        assert!(
            DirStorage::open(dir.path()).is_err(),
            "a second journal on the same directory is refused"
        );
        s.begin_segment(1, b"head").expect("segment");
        s.append(b"-tail").expect("append");
        s.sync().expect("sync");
        s.snapshot_writer().write(7, b"snap").expect("snapshot");
        fs::write(
            dir.path().join("snapshot-00000000000000000009.tmp"),
            b"half",
        )
        .expect("temp");
        assert_eq!(
            s.list().expect("list"),
            Listing {
                snapshots: vec![7],
                segments: vec![1]
            }
        );
        assert_eq!(s.read_segment(1).expect("read"), b"head-tail");
        assert_eq!(s.read_snapshot(7).expect("read"), b"snap");
        drop(s);
        let s = DirStorage::open(dir.path()).expect("reopen after the lock is released");
        assert!(
            !dir.path()
                .join("snapshot-00000000000000000009.tmp")
                .exists(),
            "half-written snapshots are removed"
        );
        assert_eq!(s.list().expect("list").snapshots, [7]);
    }
}
