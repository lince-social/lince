//! Moving a package between clients (D06.3, 06.M03): blobs are named by BLAKE3 and fetched
//! with verified ranges, so a transfer is partial and resumable by construction.
//!
//! The receiver reads the sender's pack by ranges ([`RangeSource`]; over the network it is the
//! blob path, and every request passes the [`Gate`]). It reads the header and table once and keeps
//! them in its staging folder ([`INDEX_FILE`]); each blob is then one range read, checked against
//! its digest and stored whole in the staging folder, which is the directory form of the package
//! as far as it has come. A resumed transfer reads the kept index instead of the sender's, keeps
//! every blob already stored (checked again), and asks only for the rest: nothing that arrived
//! and verified is fetched twice. A range whose bytes do not match their digest is not stored
//! and is asked for again on the next resume.

use std::cell::Cell;
use std::fs;
use std::io;
use std::path::Path;

use super::dir::DirPackage;
use super::open::{Gate, Refused};
use super::pack::{Index, RangeSource};
use super::{Blobs, Hash, digest};

/// The sender's header and table, kept in the staging folder until the transfer completes: its
/// first eight bytes are the sender's pack length.
pub const INDEX_FILE: &str = "transfer.index";

/// How a transfer ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Every blob is in the staging folder, verified.
    Complete,
    /// It stopped; resume to fetch the rest.
    Interrupted(String),
    /// It did not start: the gate refused, or the staging folder holds another package.
    Refused(String),
}

/// What one run of a transfer did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub root: Option<Hash>,
    /// Whether the index came from the staging folder rather than the sender.
    pub index_kept: bool,
    /// Bytes of index read from the sender.
    pub index_bytes: u64,
    /// Blobs fetched and stored in this run, in order.
    pub fetched: Vec<Hash>,
    pub fetched_bytes: u64,
    /// Blobs already in the staging folder, checked and kept.
    pub kept: usize,
    /// Blobs whose bytes did not match their digest: not stored.
    pub rejected: Vec<Hash>,
    /// Blobs the sender's pack holds.
    pub total: usize,
    pub outcome: Outcome,
}

impl Transfer {
    fn new() -> Transfer {
        Transfer {
            root: None,
            index_kept: false,
            index_bytes: 0,
            fetched: Vec::new(),
            fetched_bytes: 0,
            kept: 0,
            rejected: Vec::new(),
            total: 0,
            outcome: Outcome::Complete,
        }
    }
}

fn kept_index(staging: &Path) -> Option<Index> {
    let bytes = fs::read(staging.join(INDEX_FILE)).ok()?;
    if bytes.len() < 8 {
        return None;
    }
    let mut len = [0u8; 8];
    len.copy_from_slice(&bytes[..8]);
    Index::parse(bytes[8..].to_vec(), u64::from_le_bytes(len)).ok()
}

fn keep_index(staging: &Path, index: &Index) -> io::Result<()> {
    let mut bytes = index.layout().file_len.to_le_bytes().to_vec();
    bytes.extend_from_slice(index.bytes());
    let temp = staging.join(format!("{INDEX_FILE}.tmp"));
    fs::write(&temp, &bytes)?;
    fs::rename(temp, staging.join(INDEX_FILE))
}

/// Fetches the pack `source` serves into the staging folder `staging`, through `gate`.
pub fn transfer(source: &dyn RangeSource, staging: &Path, gate: &Gate) -> Transfer {
    let mut run = Transfer::new();
    if let Err(e) = fs::create_dir_all(staging) {
        run.outcome = Outcome::Refused(format!("the staging folder could not be made: {e}"));
        return run;
    }
    let index = match kept_index(staging) {
        Some(index) => {
            run.index_kept = true;
            index
        }
        None => {
            let size = match gate.admit() {
                Ok(()) => source.size(),
                Err(e) => {
                    run.outcome = Outcome::Refused(e.to_string());
                    return run;
                }
            };
            let size = match size {
                Ok(size) => size,
                Err(e) => {
                    run.outcome = Outcome::Interrupted(format!("the sender did not answer: {e}"));
                    return run;
                }
            };
            let read_bytes = Cell::new(0u64);
            let refusal = Cell::new(None::<Refused>);
            let index = Index::read_with(size, &mut |offset, len| match gate
                .range(source, offset, len)
            {
                Ok(bytes) => {
                    read_bytes.set(read_bytes.get() + bytes.len() as u64);
                    Ok(bytes)
                }
                Err(e) => {
                    let text = e.to_string();
                    refusal.set(Some(e));
                    Err(io::Error::other(text))
                }
            });
            run.index_bytes = read_bytes.get();
            match index {
                Ok(index) => {
                    if let Err(e) = keep_index(staging, &index) {
                        run.outcome =
                            Outcome::Interrupted(format!("the index could not be kept: {e}"));
                        return run;
                    }
                    index
                }
                Err(e) => {
                    run.outcome = match refusal.take() {
                        Some(Refused::Offline) => Outcome::Refused(Refused::Offline.to_string()),
                        _ => Outcome::Interrupted(format!("the sender's index: {e}")),
                    };
                    return run;
                }
            }
        }
    };
    run.root = Some(index.root());
    run.total = index.count();
    let package = match DirPackage::create(staging, index.root()) {
        Ok(p) => p,
        Err(e) => {
            run.outcome = Outcome::Refused(e.to_string());
            return run;
        }
    };
    // The manifest first: a partial staging folder is a package that says what it lacks.
    let mut entries = index.entries();
    entries.sort_by_key(|e| e.hash != index.root());
    for entry in entries {
        if package.get(&entry.hash).is_some() {
            run.kept += 1;
            continue;
        }
        let bytes = match gate.range(source, entry.offset, entry.len) {
            Ok(bytes) => bytes,
            Err(Refused::Offline) => {
                run.outcome = Outcome::Refused(Refused::Offline.to_string());
                return run;
            }
            Err(e) => {
                run.outcome = Outcome::Interrupted(e.to_string());
                return run;
            }
        };
        if bytes.len() as u64 != entry.len || digest(&bytes) != entry.hash {
            run.rejected.push(entry.hash);
            continue;
        }
        if let Err(e) = package.put(&entry.hash, &bytes) {
            run.outcome = Outcome::Interrupted(format!("a blob could not be stored: {e}"));
            return run;
        }
        run.fetched_bytes += bytes.len() as u64;
        run.fetched.push(entry.hash);
    }
    if let Err(e) = package.sync() {
        run.outcome = Outcome::Interrupted(format!("the staging folder could not be synced: {e}"));
        return run;
    }
    if !run.rejected.is_empty() {
        run.outcome = Outcome::Interrupted(format!(
            "{} ranges did not match their digests and were not kept",
            run.rejected.len()
        ));
        return run;
    }
    // Complete: the kept index has done its work. If it cannot be removed it stays harmless.
    let _ = fs::remove_file(staging.join(INDEX_FILE));
    run
}

/// A sender that drops the connection once it has delivered `budget` bytes: every range that
/// fits is delivered whole, the one that would cross the budget and every one after it fail.
pub struct Cut<'a> {
    inner: &'a dyn RangeSource,
    left: Cell<u64>,
}

impl<'a> Cut<'a> {
    pub fn new(inner: &'a dyn RangeSource, budget: u64) -> Cut<'a> {
        Cut {
            inner,
            left: Cell::new(budget),
        }
    }
}

impl RangeSource for Cut<'_> {
    fn size(&self) -> io::Result<u64> {
        self.inner.size()
    }

    fn read_range(&self, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        if len > self.left.get() {
            self.left.set(0);
            return Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "the connection dropped",
            ));
        }
        self.left.set(self.left.get() - len);
        self.inner.read_range(offset, len)
    }
}

/// A sender that changes the last byte of every range starting at or after `from` (where the
/// blobs begin): what a damaged path would deliver.
pub struct Garbled<'a> {
    inner: &'a dyn RangeSource,
    from: u64,
}

impl<'a> Garbled<'a> {
    pub fn new(inner: &'a dyn RangeSource, from: u64) -> Garbled<'a> {
        Garbled { inner, from }
    }
}

impl RangeSource for Garbled<'_> {
    fn size(&self) -> io::Result<u64> {
        self.inner.size()
    }

    fn read_range(&self, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        let mut bytes = self.inner.read_range(offset, len)?;
        if offset >= self.from
            && let Some(b) = bytes.last_mut()
        {
            *b ^= 0x5A;
        }
        Ok(bytes)
    }
}
