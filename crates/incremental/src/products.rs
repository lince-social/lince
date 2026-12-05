//! The derived-product cache (INC.T02, M4.R2, R0172 to R0176).
//!
//! A heavy derivation is an [`Operator`] run on stored inputs with parameters. Its key is the
//! BLAKE3 hash of the operator's name and version, the input hashes in order and the parameters
//! ([`product_key`]): a new operator version never reuses an old result (R0174). Its result is
//! content in the store, under the plain BLAKE3 hash of its bytes (M1.R7).
//!
//! [`Products`] looks a key up before it dispatches, lets an identical request join the one in
//! flight instead of running twice, and records each product with its own grant, which a reader
//! must present to fetch it by key. Its records and blobs are files in one directory, so another
//! process opening the same directory is served without recomputing anything. [`Heads`] keeps
//! which product is current for a target: an output computed from a superseded generation of
//! its source is kept as an older result and never becomes current (R0176).

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use crate::digest::{Content, ContentHasher, Digest};
use crate::mesh::Mesh;

/// The domain of product keys.
const KEY_DOMAIN: &str = "lince-incremental 2026-12-05 product key";

/// A versioned computation over stored inputs (R0172).
pub trait Operator {
    /// The operator's stable name.
    const NAME: &'static str;
    /// Raised whenever the output for the same inputs and parameters may differ.
    const VERSION: u32;
    /// Every setting that affects the output.
    type Params: Content;

    /// Computes the output bytes from the input bytes.
    fn run(&self, inputs: &[&[u8]], params: &Self::Params) -> io::Result<Vec<u8>>;
}

/// The key of a product: the hash of what made it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct ProductKey(pub Digest);

/// The key of `O` run on inputs with the content hashes `inputs`, in order, with `params`.
pub fn product_key<O: Operator>(inputs: &[Digest], params: &O::Params) -> ProductKey {
    let mut hasher = ContentHasher::new(KEY_DOMAIN);
    hasher.str(O::NAME).u32(O::VERSION).u64(inputs.len() as u64);
    for input in inputs {
        hasher.digest(input);
    }
    params.feed(&mut hasher);
    ProductKey(hasher.finish())
}

/// A grant a reader presents to fetch a product.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Grant(pub u128);

/// Blobs in a directory, each named by the plain BLAKE3 hash of its bytes.
#[derive(Clone, Debug)]
pub struct DirStore {
    root: PathBuf,
}

/// Writes `bytes` to `path` whole or not at all.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.partial", std::process::id()));
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, path)
}

impl DirStore {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<DirStore> {
        let root = root.into();
        fs::create_dir_all(root.join("blobs"))?;
        Ok(DirStore { root })
    }

    fn path(&self, digest: &Digest) -> PathBuf {
        self.root.join("blobs").join(digest.to_hex())
    }

    /// Stores `bytes`; returns their hash.
    pub fn put(&self, bytes: &[u8]) -> io::Result<Digest> {
        let digest = Digest::of_bytes(bytes);
        let path = self.path(&digest);
        if !path.exists() {
            write_atomically(&path, bytes)?;
        }
        Ok(digest)
    }

    /// The bytes with this hash, verified; `None` when the store has none.
    pub fn get(&self, digest: &Digest) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.path(digest)) {
            Ok(bytes) if Digest::of_bytes(&bytes) == *digest => Ok(Some(bytes)),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the blob {digest} does not match its hash"),
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// What the cache records for a key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Record {
    pub content: Digest,
    pub grant: Grant,
}

impl Record {
    fn encode(&self) -> [u8; 48] {
        let mut out = [0u8; 48];
        out[..32].copy_from_slice(&self.content.0);
        out[32..].copy_from_slice(&self.grant.0.to_le_bytes());
        out
    }

    fn decode(bytes: &[u8]) -> Option<Record> {
        let content: [u8; 32] = bytes.get(..32)?.try_into().ok()?;
        let grant: [u8; 16] = bytes.get(32..48)?.try_into().ok()?;
        (bytes.len() == 48).then_some(Record {
            content: Digest(content),
            grant: Grant(u128::from_le_bytes(grant)),
        })
    }
}

/// Where a product came from.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Source {
    /// Found by key: nothing ran.
    Cache,
    /// An identical request was running; this one waited for it.
    Joined,
    /// This request ran the operator.
    Computed,
}

/// A product as a request returns it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Product {
    pub key: ProductKey,
    pub content: Digest,
    pub bytes: Vec<u8>,
    pub source: Source,
}

/// Why a product was not served.
#[derive(Debug)]
pub enum ServeError {
    /// The reader did not present the product's grant.
    Denied,
    Io(io::Error),
}

impl From<io::Error> for ServeError {
    fn from(error: io::Error) -> ServeError {
        ServeError::Io(error)
    }
}

/// A request in flight: its result, once there, and the waiters' signal.
#[derive(Default)]
struct Flight {
    done: Mutex<Option<Result<Digest, String>>>,
    ready: Condvar,
}

/// What a request does about a key nobody has made yet.
enum Turn {
    /// Wait for the identical request in flight.
    Join(Arc<Flight>),
    /// Run the operator, publishing to this flight.
    Run(Arc<Flight>),
}

/// The cache of derived products over one directory.
pub struct Products {
    store: DirStore,
    records: PathBuf,
    flights: Mutex<HashMap<ProductKey, Arc<Flight>>>,
    computed: AtomicU64,
    joined: AtomicU64,
}

impl Products {
    /// Opens (or makes) the cache in `root`; another process may open the same directory.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Products> {
        let root = root.into();
        let records = root.join("products");
        fs::create_dir_all(&records)?;
        Ok(Products {
            store: DirStore::open(&root)?,
            records,
            flights: Mutex::new(HashMap::new()),
            computed: AtomicU64::new(0),
            joined: AtomicU64::new(0),
        })
    }

    pub fn store(&self) -> &DirStore {
        &self.store
    }

    /// How many times this process ran an operator.
    pub fn computed(&self) -> u64 {
        self.computed.load(Ordering::SeqCst)
    }

    /// How many requests of this process waited for an identical one in flight.
    pub fn joined(&self) -> u64 {
        self.joined.load(Ordering::SeqCst)
    }

    /// The record of a key, if the product was made.
    pub fn record(&self, key: &ProductKey) -> io::Result<Option<Record>> {
        match fs::read(self.records.join(key.0.to_hex())) {
            Ok(bytes) => Record::decode(&bytes).map(Some).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "a product record is damaged")
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The product of `operator` on `inputs` with `params`: looked up by key first, joined if an
    /// identical request is running, computed otherwise and recorded under `grant`.
    pub fn produce<O: Operator>(
        &self,
        operator: &O,
        inputs: &[&[u8]],
        params: &O::Params,
        grant: Grant,
    ) -> io::Result<Product> {
        let hashes: Vec<Digest> = inputs.iter().map(|bytes| Digest::of_bytes(bytes)).collect();
        let key = product_key::<O>(&hashes, params);
        let turn = {
            let mut flights = self.flights.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(flight) = flights.get(&key) {
                Turn::Join(Arc::clone(flight))
            } else if let Some(record) = self.record(&key)? {
                return self.served(key, record.content, Source::Cache);
            } else {
                let flight = Arc::new(Flight::default());
                flights.insert(key, Arc::clone(&flight));
                Turn::Run(flight)
            }
        };
        match turn {
            Turn::Join(running) => {
                self.joined.fetch_add(1, Ordering::SeqCst);
                let mut done = running.done.lock().unwrap_or_else(PoisonError::into_inner);
                while done.is_none() {
                    done = running
                        .ready
                        .wait(done)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                match done.clone() {
                    Some(Ok(content)) => self.served(key, content, Source::Joined),
                    Some(Err(message)) => Err(io::Error::other(message)),
                    None => Err(io::Error::other("a joined request ended without a result")),
                }
            }
            Turn::Run(mine) => {
                self.computed.fetch_add(1, Ordering::SeqCst);
                let outcome = operator.run(inputs, params).and_then(|bytes| {
                    let content = self.store.put(&bytes)?;
                    let record = Record { content, grant };
                    write_atomically(&self.records.join(key.0.to_hex()), &record.encode())?;
                    Ok((content, bytes))
                });
                *mine.done.lock().unwrap_or_else(PoisonError::into_inner) = Some(
                    outcome
                        .as_ref()
                        .map(|(content, _)| *content)
                        .map_err(ToString::to_string),
                );
                mine.ready.notify_all();
                self.flights
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&key);
                let (content, bytes) = outcome?;
                Ok(Product {
                    key,
                    content,
                    bytes,
                    source: Source::Computed,
                })
            }
        }
    }

    fn served(&self, key: ProductKey, content: Digest, source: Source) -> io::Result<Product> {
        let bytes = self.store.get(&content)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("the product {} has no stored content", key.0),
            )
        })?;
        Ok(Product {
            key,
            content,
            bytes,
            source,
        })
    }

    /// Serves a product by key to a reader presenting `grants`: the product's own grant must be
    /// among them. `Ok(None)` when no such product was made. Nothing is computed.
    pub fn fetch(&self, key: &ProductKey, grants: &[Grant]) -> Result<Option<Vec<u8>>, ServeError> {
        let Some(record) = self.record(key)? else {
            return Ok(None);
        };
        if !grants.contains(&record.grant) {
            return Err(ServeError::Denied);
        }
        Ok(self.store.get(&record.content)?)
    }
}

/// Where an offered product went.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Placed {
    Current,
    /// Computed from a superseded generation: kept, never current.
    Older,
}

/// For each target (a representation of a source), its source's generation, its current product
/// and the older ones.
#[derive(Debug)]
pub struct Heads<T> {
    generations: HashMap<T, u64>,
    current: HashMap<T, (u64, ProductKey)>,
    older: HashMap<T, Vec<(u64, ProductKey)>>,
}

impl<T> Default for Heads<T> {
    fn default() -> Heads<T> {
        Heads {
            generations: HashMap::new(),
            current: HashMap::new(),
            older: HashMap::new(),
        }
    }
}

impl<T: Copy + Eq + std::hash::Hash> Heads<T> {
    pub fn new() -> Heads<T> {
        Heads::default()
    }

    /// The generation of `target`'s source, which a job captures when it starts.
    pub fn generation(&self, target: T) -> u64 {
        self.generations.get(&target).copied().unwrap_or(0)
    }

    /// The source changed: returns its new generation.
    pub fn advance(&mut self, target: T) -> u64 {
        let generation = self.generations.entry(target).or_insert(0);
        *generation += 1;
        *generation
    }

    /// A finished job offers its product, made from generation `captured`. It becomes current only
    /// if that is still the source's generation.
    pub fn offer(&mut self, target: T, captured: u64, key: ProductKey) -> Placed {
        if captured != self.generation(target) {
            self.older.entry(target).or_default().push((captured, key));
            return Placed::Older;
        }
        if let Some(previous) = self.current.insert(target, (captured, key)) {
            self.older.entry(target).or_default().push(previous);
        }
        Placed::Current
    }

    pub fn current(&self, target: T) -> Option<ProductKey> {
        self.current.get(&target).map(|(_, key)| *key)
    }

    pub fn older(&self, target: T) -> &[(u64, ProductKey)] {
        self.older
            .get(&target)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}

fn bad_input(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

fn mesh_input(inputs: &[&[u8]]) -> io::Result<Mesh> {
    match inputs {
        [bytes] => Mesh::decode(bytes).ok_or_else(|| bad_input("the input is not a mesh")),
        _ => Err(bad_input("the operator takes one mesh")),
    }
}

/// A mesh's bounds and counts: six numbers, then the vertex and face counts, little-endian.
pub struct BoundsSummary;

/// What [`BoundsSummary`] stores.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Summary {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub vertices: u64,
    pub faces: u64,
}

impl Summary {
    pub fn decode(bytes: &[u8]) -> Option<Summary> {
        if bytes.len() != 64 {
            return None;
        }
        let word = |i: usize| -> Option<[u8; 8]> { bytes.get(i * 8..i * 8 + 8)?.try_into().ok() };
        let number = |i: usize| word(i).map(f64::from_le_bytes);
        Some(Summary {
            min: [number(0)?, number(1)?, number(2)?],
            max: [number(3)?, number(4)?, number(5)?],
            vertices: u64::from_le_bytes(word(6)?),
            faces: u64::from_le_bytes(word(7)?),
        })
    }
}

impl Operator for BoundsSummary {
    const NAME: &'static str = "bounds-summary";
    const VERSION: u32 = 1;
    type Params = ();

    fn run(&self, inputs: &[&[u8]], _params: &()) -> io::Result<Vec<u8>> {
        let mesh = mesh_input(inputs)?;
        let bounds = mesh.bounds();
        let mut out = Vec::with_capacity(64);
        for c in bounds.min.iter().chain(&bounds.max) {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&(mesh.positions.len() as u64).to_le_bytes());
        out.extend_from_slice(&(mesh.triangles.len() as u64).to_le_bytes());
        Ok(out)
    }
}

/// A coarse proxy by vertex clustering: the mesh's bounds cut into `cells` per axis, each cell's
/// vertices merged at their mean, triangles that collapse dropped. Deterministic: cells are
/// numbered in the order their first vertex appears.
pub struct CoarseProxy;

impl Operator for CoarseProxy {
    const NAME: &'static str = "coarse-proxy";
    const VERSION: u32 = 1;
    /// Cells per axis.
    type Params = u32;

    fn run(&self, inputs: &[&[u8]], cells: &u32) -> io::Result<Vec<u8>> {
        let mesh = mesh_input(inputs)?;
        let bounds = mesh.bounds();
        if bounds.is_empty() {
            return Ok(Mesh::new(Vec::new(), Vec::new()).encode());
        }
        let n = u64::from((*cells).max(1));
        let cell_of = |p: &[f64; 3]| -> u64 {
            let mut key = 0;
            for axis in (0..3).rev() {
                let span = (bounds.max[axis] - bounds.min[axis]).max(f64::MIN_POSITIVE);
                let t = ((p[axis] - bounds.min[axis]) / span * n as f64).floor();
                key = key * n + (t.max(0.0) as u64).min(n - 1);
            }
            key
        };
        let mut slots: HashMap<u64, u32> = HashMap::new();
        let mut sums: Vec<([f64; 3], f64)> = Vec::new();
        let mut remap = Vec::with_capacity(mesh.positions.len());
        for p in &mesh.positions {
            let next = sums.len() as u32;
            let slot = *slots.entry(cell_of(p)).or_insert(next);
            if slot == next {
                sums.push(([0.0; 3], 0.0));
            }
            let (sum, count) = &mut sums[slot as usize];
            for (s, c) in sum.iter_mut().zip(p) {
                *s += c;
            }
            *count += 1.0;
            remap.push(slot);
        }
        let positions = sums
            .iter()
            .map(|(sum, count)| sum.map(|s| s / count))
            .collect();
        let triangles = mesh
            .triangles
            .iter()
            .map(|t| t.map(|v| remap[v as usize]))
            .filter(|[a, b, c]| a != b && b != c && a != c)
            .collect();
        Ok(Mesh::new(positions, triangles).encode())
    }
}

#[cfg(test)]
pub(crate) mod tests;
