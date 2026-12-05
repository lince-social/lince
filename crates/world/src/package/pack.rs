//! The packed form of a package (D06.1, M1.R8): a header, a table of hash, offset and length
//! sorted by hash, then the blobs in the table's order.
//!
//! ```text
//! offset 0   magic "LNCPACK\0" (8) · version u32 · count u32 · root digest (32) · table digest (32)
//! offset 80  count × [ digest (32) · offset u64 · length u64 ]   ascending by digest, no repeats
//! then       the blobs, the first at the table's end, each right after the one before it
//! ```
//!
//! Integers are little-endian. The layout is canonical: the same blobs give the same bytes, and a
//! reader refuses anything else (a gap, an overlap, a blob past the end, bytes after the last
//! blob, a table out of order or repeating a digest, a table whose digest is wrong, a count the
//! file cannot hold). The file is memory-mapped ([`Pack::open`]): locating a blob is a binary
//! search in the mapped table, and its bytes are a slice of the map. Read through ranges instead
//! (a peer's pack, [`RangeSource`]), the header and the table come in two exact reads
//! ([`Index::read`]) and every blob after that is exactly one range read. Each blob is checked against its digest
//! whenever it is taken.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use super::{Blobs, Hash, digest, short};

/// The first eight bytes of a pack.
pub const MAGIC: [u8; 8] = *b"LNCPACK\0";
/// The layout version written and read.
pub const VERSION: u32 = 1;
/// Bytes of the header.
pub const HEADER: usize = 80;
/// Bytes of one table entry.
pub const ENTRY: usize = 48;
/// The most entries a pack may declare (a 192 MiB table).
pub const MAX_ENTRIES: u64 = 1 << 22;
/// The largest blob a pack may hold.
pub const MAX_BLOB: u64 = 64 << 20;

/// Where a blob lies in a pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub hash: Hash,
    pub offset: u64,
    pub len: u64,
}

/// Why a pack was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackError {
    /// The file ends inside the header or the table.
    Short,
    /// Not a pack.
    Magic,
    /// A layout this version does not read.
    Version(u32),
    /// More entries than a pack may declare, or than the file could hold.
    TooMany(u64),
    /// The table is not what the header's table digest names.
    TableDigest,
    /// The table is not in ascending order of digest.
    Unsorted(usize),
    /// The table names one digest twice.
    Duplicate(Hash),
    /// An entry's offset or length is not where the canonical layout puts it.
    Offset { index: usize, why: &'static str },
    /// The root digest is not in the table.
    NoRoot,
    /// A blob given to the writer is not what its digest names.
    Mismatch(Hash),
    /// Reading or writing failed.
    Io(String),
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackError::Short => f.write_str("the pack ends inside its header or table"),
            PackError::Magic => f.write_str("this is not a Workspace pack"),
            PackError::Version(v) => write!(f, "pack layout {v} is not one this version reads"),
            PackError::TooMany(n) => {
                write!(f, "the pack declares {n} entries, more than it can hold")
            }
            PackError::TableDigest => f.write_str("the pack's table does not match its digest"),
            PackError::Unsorted(i) => write!(f, "table entry {i} is out of order"),
            PackError::Duplicate(h) => write!(f, "the table names blob {} twice", short(h)),
            PackError::Offset { index, why } => write!(f, "table entry {index}: {why}"),
            PackError::NoRoot => f.write_str("the pack's root is not in its table"),
            PackError::Mismatch(h) => write!(f, "blob {} is not what its digest names", short(h)),
            PackError::Io(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for PackError {}

impl From<io::Error> for PackError {
    fn from(e: io::Error) -> PackError {
        PackError::Io(e.to_string())
    }
}

/// What a checked header and table say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub root: Hash,
    pub count: usize,
    pub table_digest: Hash,
    /// Where the blobs begin: the end of the table.
    pub data_start: u64,
    pub file_len: u64,
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&b[at..at + 4]);
    u32::from_le_bytes(a)
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(a)
}

fn hash_at(b: &[u8], at: usize) -> Hash {
    let mut h = [0u8; 32];
    h.copy_from_slice(&b[at..at + 32]);
    h
}

/// The entry `i` of a table.
fn entry_at(table: &[u8], i: usize) -> Entry {
    let at = i * ENTRY;
    Entry {
        hash: hash_at(table, at),
        offset: u64_at(table, at + 32),
        len: u64_at(table, at + 40),
    }
}

/// Binary search for `hash` in a checked table of `count` entries.
fn find(table: &[u8], count: usize, hash: &Hash) -> Option<Entry> {
    let (mut lo, mut hi) = (0usize, count);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let at = mid * ENTRY;
        match table[at..at + 32].cmp(&hash[..]) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return Some(entry_at(table, mid)),
        }
    }
    None
}

/// The bytes the header and table take for `count` entries.
fn table_end(count: u64) -> Option<u64> {
    count
        .checked_mul(ENTRY as u64)
        .and_then(|t| t.checked_add(HEADER as u64))
}

/// Reads the header at the start of `prefix`: the root, the count and the table digest.
fn header(prefix: &[u8]) -> Result<(Hash, u64, Hash), PackError> {
    if prefix.len() < HEADER {
        return Err(PackError::Short);
    }
    if prefix[..8] != MAGIC {
        return Err(PackError::Magic);
    }
    let version = u32_at(prefix, 8);
    if version != VERSION {
        return Err(PackError::Version(version));
    }
    let count = u64::from(u32_at(prefix, 12));
    if count > MAX_ENTRIES {
        return Err(PackError::TooMany(count));
    }
    Ok((hash_at(prefix, 16), count, hash_at(prefix, 48)))
}

/// Checks a header and its whole table (`prefix` holds at least both) against a file of
/// `file_len` bytes, without reading a blob.
pub fn validate(prefix: &[u8], file_len: u64) -> Result<Layout, PackError> {
    let (root, count, table_digest) = header(prefix)?;
    let data_start = table_end(count).ok_or(PackError::TooMany(count))?;
    if data_start > file_len {
        return Err(PackError::TooMany(count));
    }
    let end = usize::try_from(data_start).map_err(|_| PackError::TooMany(count))?;
    if prefix.len() < end {
        return Err(PackError::Short);
    }
    let table = &prefix[HEADER..end];
    if digest(table) != table_digest {
        return Err(PackError::TableDigest);
    }
    let count = count as usize;
    let mut next = data_start;
    for i in 0..count {
        let e = entry_at(table, i);
        if i > 0 {
            let before = hash_at(table, (i - 1) * ENTRY);
            if before == e.hash {
                return Err(PackError::Duplicate(e.hash));
            }
            if before > e.hash {
                return Err(PackError::Unsorted(i));
            }
        }
        if e.offset != next {
            return Err(PackError::Offset {
                index: i,
                why: "the blob does not start where the one before it ends",
            });
        }
        if e.len > MAX_BLOB {
            return Err(PackError::Offset {
                index: i,
                why: "the blob is larger than a pack may hold",
            });
        }
        next = e
            .offset
            .checked_add(e.len)
            .filter(|end| *end <= file_len)
            .ok_or(PackError::Offset {
                index: i,
                why: "the blob runs past the end of the file",
            })?;
    }
    if next != file_len {
        return Err(PackError::Offset {
            index: count,
            why: "bytes follow the last blob",
        });
    }
    if find(table, count, &root).is_none() {
        return Err(PackError::NoRoot);
    }
    Ok(Layout {
        root,
        count,
        table_digest,
        data_start,
        file_len,
    })
}

/// The header and table of `blobs` with `root`, every digest checked.
fn head(root: &Hash, blobs: &BTreeMap<Hash, Vec<u8>>) -> Result<Vec<u8>, PackError> {
    if !blobs.contains_key(root) {
        return Err(PackError::NoRoot);
    }
    let count = blobs.len() as u64;
    if count > MAX_ENTRIES {
        return Err(PackError::TooMany(count));
    }
    let data_start = table_end(count).ok_or(PackError::TooMany(count))?;
    let mut table = Vec::with_capacity(blobs.len() * ENTRY);
    let mut offset = data_start;
    for (hash, bytes) in blobs {
        if digest(bytes) != *hash || bytes.len() as u64 > MAX_BLOB {
            return Err(PackError::Mismatch(*hash));
        }
        table.extend_from_slice(hash);
        table.extend_from_slice(&offset.to_le_bytes());
        table.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        offset += bytes.len() as u64;
    }
    let mut out = Vec::with_capacity(HEADER + table.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(count as u32).to_le_bytes());
    out.extend_from_slice(root);
    out.extend_from_slice(&digest(&table));
    out.extend_from_slice(&table);
    Ok(out)
}

/// The pack of `blobs` (ascending by digest, as the map holds them) with `root`, in memory.
pub fn encode(root: &Hash, blobs: &BTreeMap<Hash, Vec<u8>>) -> Result<Vec<u8>, PackError> {
    let mut out = head(root, blobs)?;
    for bytes in blobs.values() {
        out.extend_from_slice(bytes);
    }
    Ok(out)
}

/// Writes the pack of `blobs` with `root` to `path` whole or not at all (a temporary file,
/// synced, then renamed), and returns its length.
pub fn write(path: &Path, root: &Hash, blobs: &BTreeMap<Hash, Vec<u8>>) -> Result<u64, PackError> {
    let head = head(root, blobs)?;
    let temp = path.with_extension("tmp");
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&temp)?;
    let mut out = BufWriter::new(file);
    out.write_all(&head)?;
    let mut len = head.len() as u64;
    for bytes in blobs.values() {
        out.write_all(bytes)?;
        len += bytes.len() as u64;
    }
    let file = out.into_inner().map_err(|e| PackError::Io(e.to_string()))?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, path)?;
    Ok(len)
}

/// Bytes read by offset and length: a pack file, a peer's pack over the network.
pub trait RangeSource {
    /// The source's length in bytes.
    fn size(&self) -> io::Result<u64>;
    /// `len` bytes from `offset`.
    fn read_range(&self, offset: u64, len: u64) -> io::Result<Vec<u8>>;
}

/// A file read by ranges.
pub struct FileSource {
    file: RefCell<File>,
    len: u64,
}

impl FileSource {
    pub fn open(path: &Path) -> io::Result<FileSource> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(FileSource {
            file: RefCell::new(file),
            len,
        })
    }
}

impl RangeSource for FileSource {
    fn size(&self) -> io::Result<u64> {
        Ok(self.len)
    }

    fn read_range(&self, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        if offset.checked_add(len).is_none_or(|end| end > self.len) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the range is outside the file",
            ));
        }
        let mut file = self.file.borrow_mut();
        file.seek(SeekFrom::Start(offset))?;
        let mut out = vec![0u8; len as usize];
        file.read_exact(&mut out)?;
        Ok(out)
    }
}

/// A source that counts what it delivers: how many range reads, how many bytes, and each range.
pub struct Counted<'a> {
    inner: &'a dyn RangeSource,
    reads: Cell<u64>,
    bytes: Cell<u64>,
    ranges: RefCell<Vec<(u64, u64)>>,
}

impl<'a> Counted<'a> {
    pub fn new(inner: &'a dyn RangeSource) -> Counted<'a> {
        Counted {
            inner,
            reads: Cell::new(0),
            bytes: Cell::new(0),
            ranges: RefCell::new(Vec::new()),
        }
    }

    /// Range reads delivered.
    pub fn reads(&self) -> u64 {
        self.reads.get()
    }

    /// Bytes delivered.
    pub fn bytes(&self) -> u64 {
        self.bytes.get()
    }

    /// Every range delivered, in order: (offset, length).
    pub fn ranges(&self) -> Vec<(u64, u64)> {
        self.ranges.borrow().clone()
    }
}

impl RangeSource for Counted<'_> {
    fn size(&self) -> io::Result<u64> {
        self.inner.size()
    }

    fn read_range(&self, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        let out = self.inner.read_range(offset, len)?;
        self.reads.set(self.reads.get() + 1);
        self.bytes.set(self.bytes.get() + out.len() as u64);
        self.ranges.borrow_mut().push((offset, out.len() as u64));
        Ok(out)
    }
}

/// A pack's header and table, held apart from its blobs: what a reader by ranges keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    bytes: Vec<u8>,
    layout: Layout,
}

impl Index {
    /// Checks `bytes` (the header and the table, and possibly more, which is dropped) as the
    /// start of a pack of `file_len` bytes.
    pub fn parse(mut bytes: Vec<u8>, file_len: u64) -> Result<Index, PackError> {
        let layout = validate(&bytes, file_len)?;
        bytes.truncate(layout.data_start as usize);
        Ok(Index { bytes, layout })
    }

    /// Reads the header and table through `read` (offset, length): the header, then the table,
    /// two exact ranges and not a byte of any blob.
    pub fn read_with(
        file_len: u64,
        read: &mut dyn FnMut(u64, u64) -> io::Result<Vec<u8>>,
    ) -> Result<Index, PackError> {
        if file_len < HEADER as u64 {
            return Err(PackError::Short);
        }
        let mut bytes = read(0, HEADER as u64)?;
        let (_, count, _) = header(&bytes)?;
        let end = table_end(count)
            .filter(|e| *e <= file_len)
            .ok_or(PackError::TooMany(count))?;
        if end > HEADER as u64 {
            bytes.extend_from_slice(&read(HEADER as u64, end - HEADER as u64)?);
        }
        Index::parse(bytes, file_len)
    }

    /// Reads the header and table from `source`.
    pub fn read(source: &dyn RangeSource) -> Result<Index, PackError> {
        let len = source.size()?;
        Index::read_with(len, &mut |offset, n| source.read_range(offset, n))
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn root(&self) -> Hash {
        self.layout.root
    }

    pub fn count(&self) -> usize {
        self.layout.count
    }

    /// The header and table as read.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn table(&self) -> &[u8] {
        &self.bytes[HEADER..]
    }

    /// Where the blob `hash` lies; a binary search of the table.
    pub fn locate(&self, hash: &Hash) -> Option<Entry> {
        find(self.table(), self.layout.count, hash)
    }

    /// Every entry, ascending by digest.
    pub fn entries(&self) -> Vec<Entry> {
        (0..self.layout.count)
            .map(|i| entry_at(self.table(), i))
            .collect()
    }
}

enum Backing {
    Mapped(memmap2::Mmap),
    Owned(Vec<u8>),
}

/// A checked pack, memory-mapped or in memory.
pub struct Pack {
    backing: Backing,
    layout: Layout,
}

impl Pack {
    /// Maps the pack at `path` and checks its header and table.
    pub fn open(path: &Path) -> Result<Pack, PackError> {
        let file = File::open(path)?;
        if file.metadata()?.len() < HEADER as u64 {
            return Err(PackError::Short);
        }
        // SAFETY: the map is read-only and private to this process. Packs are written whole to a
        // temporary file and renamed into place, never changed afterwards, so the bytes do not
        // change under the map; every blob taken from it is also checked against its digest.
        let map = unsafe { memmap2::Mmap::map(&file) }?;
        Pack::from_backing(Backing::Mapped(map))
    }

    /// A pack from bytes in memory.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Pack, PackError> {
        Pack::from_backing(Backing::Owned(bytes))
    }

    fn from_backing(backing: Backing) -> Result<Pack, PackError> {
        let bytes: &[u8] = match &backing {
            Backing::Mapped(m) => m,
            Backing::Owned(v) => v,
        };
        let layout = validate(bytes, bytes.len() as u64)?;
        Ok(Pack { backing, layout })
    }

    fn bytes(&self) -> &[u8] {
        match &self.backing {
            Backing::Mapped(m) => m,
            Backing::Owned(v) => v,
        }
    }

    fn table(&self) -> &[u8] {
        &self.bytes()[HEADER..self.layout.data_start as usize]
    }

    /// Whether the pack is memory-mapped.
    pub fn mapped(&self) -> bool {
        matches!(self.backing, Backing::Mapped(_))
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// Bytes of the header and table.
    pub fn index_bytes(&self) -> u64 {
        self.layout.data_start
    }

    /// Where the blob `hash` lies: a binary search of the mapped table.
    pub fn locate(&self, hash: &Hash) -> Option<Entry> {
        find(self.table(), self.layout.count, hash)
    }

    /// The bytes of an entry, as they lie in the pack (not checked).
    pub fn slice(&self, e: &Entry) -> &[u8] {
        &self.bytes()[e.offset as usize..(e.offset + e.len) as usize]
    }

    /// Every entry, ascending by digest.
    pub fn entries(&self) -> Vec<Entry> {
        (0..self.layout.count)
            .map(|i| entry_at(self.table(), i))
            .collect()
    }

    /// Checks every blob against its digest; the first that does not match.
    pub fn verify(&self) -> Result<(), Hash> {
        for e in self.entries() {
            if digest(self.slice(&e)) != e.hash {
                return Err(e.hash);
            }
        }
        Ok(())
    }

    /// Every blob, by digest, checked.
    pub fn blobs(&self) -> Result<BTreeMap<Hash, Vec<u8>>, Hash> {
        let mut out = BTreeMap::new();
        for e in self.entries() {
            let bytes = self.slice(&e);
            if digest(bytes) != e.hash {
                return Err(e.hash);
            }
            out.insert(e.hash, bytes.to_vec());
        }
        Ok(out)
    }
}

impl Blobs for Pack {
    fn root(&self) -> Hash {
        self.layout.root
    }

    fn has(&self, hash: &Hash) -> bool {
        self.locate(hash).is_some()
    }

    fn get(&self, hash: &Hash) -> Option<Vec<u8>> {
        let e = self.locate(hash)?;
        let bytes = self.slice(&e);
        (digest(bytes) == *hash).then(|| bytes.to_vec())
    }

    fn hashes(&self) -> Vec<Hash> {
        self.entries().into_iter().map(|e| e.hash).collect()
    }
}
