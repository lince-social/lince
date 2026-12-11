//! One view's refinement of one layer, frame by frame: select, keep, ask the pool, publish.
//!
//! Each frame [`Refinement::frame`] takes the pool's finished results, selects with the view
//! ([`super::select`]), marks what is drawn as used, asks for what is missing and releases what
//! became obsolete. A missing product goes through three jobs on the one admitted pool: **build**
//! (made from the layer as it is now, then encoded — skipped when the encoded cache already holds
//! a current one), **decode** (the byte form read back, every limit checked) and **upload** (the
//! product staged as the arena's mesh, admitted under the frame's upload budget). The root is
//! asked for at coarse priority and pinned; children at refinement priority by projected error; a
//! drawn tile whose product predates an edit is asked for again at edit priority, and stays drawn
//! until the new product lands. A request the view no longer wants is cancelled, and a result
//! whose revision is no longer current never publishes.
//!
//! The work done on the calling thread is the selection and the bookkeeping; its time is measured
//! per frame ([`FrameReport::work_ns`]).

use super::build::build;
use super::id::TileId;
use super::payload::{Product, Sizes, decode, encode};
use super::pool::{Class, Job, Kind, Purpose, Submitted, Ticket, WorkKey, Workers};
use super::residency::{Inserted, Products};
use super::select::{Selection, Selector, View};
use super::source::{Data, Layer, LayerId, Sources};
use lince_wire::scale::TileGeometry;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

/// Frames an unused product is kept before it is obsolete.
pub const GRACE_FRAMES: u64 = 30;
/// A view's capacity for decoded products.
pub const CAPACITY_BYTES: usize = 96 << 20;

/// Encoded products by layer, tile and revision: the disk cache's place in this slice (the
/// compressed form is what is retained; decoded products are released).
pub type Encoded = Arc<Mutex<HashMap<(u32, TileId, u64), Arc<[u8]>>>>;

/// What a job sent back.
enum Done {
    Built {
        tile: TileId,
        revision: u64,
        class: Class,
        priority: f32,
        bytes: Arc<[u8]>,
        sizes: Sizes,
    },
    Decoded {
        class: Class,
        priority: f32,
        product: Arc<Product>,
    },
    Uploaded {
        product: Arc<Product>,
        staged: Arc<TileGeometry>,
    },
    Failed {
        tile: TileId,
    },
}

/// What one frame did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameReport {
    pub frame: u64,
    pub drawn: usize,
    pub wanted: usize,
    pub deepest: u8,
    /// Jobs asked of the pool this frame.
    pub submitted: usize,
    /// Tiles whose products were published this frame.
    pub resident_now: Vec<TileId>,
    /// Tiles whose products became obsolete and were released this frame.
    pub obsolete_now: Vec<TileId>,
    /// Requests cancelled because the view no longer wants them.
    pub cancelled: usize,
    /// Results dropped because their tile changed since they were asked for.
    pub stale: usize,
    /// Time on the calling thread, nanoseconds.
    pub work_ns: u64,
}

/// Counters since the refinement started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefineStats {
    pub built: u64,
    pub decoded: u64,
    pub uploaded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub stale: u64,
    pub refused: u64,
    /// Results that arrived for a request already given up.
    pub late: u64,
    pub staged_bytes: u64,
    pub decoded_bytes: u64,
    /// Sizes of every product built.
    pub sizes: Sizes,
}

/// One view's refinement of one layer.
pub struct Refinement {
    pub layer: LayerId,
    selector: Selector,
    pub products: Products,
    pub(crate) staged: HashMap<TileId, Arc<TileGeometry>>,
    selection: Selection,
    frame: u64,
    encoded: Encoded,
    /// Tiles with a job chain in flight, and the revision asked for.
    inflight: HashMap<TileId, u64>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    pub stats: RefineStats,
}

impl std::fmt::Debug for Refinement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Refinement")
            .field("layer", &self.layer)
            .field("frame", &self.frame)
            .field("resident", &self.products.len())
            .field("inflight", &self.inflight.len())
            .finish_non_exhaustive()
    }
}

impl Refinement {
    /// A refinement of `layer`, sharing the encoded cache `encoded` with others.
    pub fn new(layer: LayerId, encoded: Encoded) -> Refinement {
        let (tx, rx) = channel();
        Refinement {
            layer,
            selector: Selector::new(),
            staged: HashMap::new(),
            products: Products::new(GRACE_FRAMES, CAPACITY_BYTES),
            selection: Selection::default(),
            frame: 0,
            encoded,
            inflight: HashMap::new(),
            tx,
            rx,
            stats: RefineStats::default(),
        }
    }

    /// The last selection.
    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// Requests in flight.
    pub fn inflight(&self) -> usize {
        self.inflight.len()
    }

    /// Whether every wanted product is resident and no request is in flight.
    pub fn settled(&self) -> bool {
        self.inflight.is_empty() && self.selection.wants.is_empty()
    }

    /// One frame of `view` over the layer as `sources` hold it now, on `pool`.
    pub fn frame(&mut self, sources: &Sources, view: &View, pool: &Workers) -> FrameReport {
        let t0 = Instant::now();
        self.frame += 1;
        let frame = self.frame;
        let mut report = FrameReport {
            frame,
            ..FrameReport::default()
        };
        let Some(layer) = sources.layer(self.layer) else {
            report.obsolete_now = self.products.tiles().collect();
            self.products.clear();
            self.staged.clear();
            report.work_ns = t0.elapsed().as_nanos() as u64;
            return report;
        };
        self.products.pin(layer.tileset.root());
        self.take_results(layer, pool, &mut report);
        let products = &self.products;
        self.selector.select(
            &layer.tileset,
            view,
            &|t| products.usable(t),
            &mut self.selection,
        );
        self.products.touch(&self.selection, frame);
        // What to ask for: missing tiles, and drawn tiles whose products predate an edit.
        let mut asks: Vec<(TileId, Class, f32)> = self
            .selection
            .wants
            .iter()
            .map(|w| (w.tile, w.class, w.priority))
            .collect();
        for d in &self.selection.draws {
            if let Some(rev) = self.products.revision(d.tile)
                && !layer.current(d.tile, rev)
            {
                asks.push((d.tile, Class::Edit, f32::MAX));
            }
        }
        report.drawn = self.selection.draws.len();
        report.wanted = asks.len();
        report.deepest = self.selection.deepest;
        let wanted: HashSet<TileId> = asks.iter().map(|a| a.0).collect();
        // Give up what the view no longer wants (or wants at a newer revision).
        let ours = layer.id.0;
        let doomed: Vec<TileId> = self
            .inflight
            .iter()
            .filter(|(t, rev)| !wanted.contains(t) || !layer.current(**t, **rev))
            .map(|(t, _)| *t)
            .collect();
        if !doomed.is_empty() {
            let doomed_set: HashSet<u64> = doomed.iter().map(|t| t.bits()).collect();
            pool.retain(|k| k.layer != ours || !doomed_set.contains(&k.tile));
            for t in &doomed {
                self.inflight.remove(t);
            }
            report.cancelled = doomed.len();
            self.stats.cancelled += doomed.len() as u64;
        }
        for (tile, class, priority) in asks {
            if self.inflight.contains_key(&tile) {
                continue;
            }
            if self.ask(layer, tile, class, priority, pool) {
                report.submitted += 1;
            }
        }
        report.obsolete_now = self.products.release_unused(frame);
        for tile in &report.obsolete_now {
            self.staged.remove(tile);
        }
        report.work_ns = t0.elapsed().as_nanos() as u64;
        report
    }

    /// Asks for `tile`: a decode when the encoded cache holds a current product, else a build.
    fn ask(
        &mut self,
        layer: &Layer,
        tile: TileId,
        class: Class,
        priority: f32,
        pool: &Workers,
    ) -> bool {
        let revision = layer.revision;
        let need = layer.tile_revision(tile);
        let cached = {
            let cache = self.encoded.lock().unwrap_or_else(PoisonError::into_inner);
            cache
                .iter()
                .filter(|((l, t, rev), _)| *l == layer.id.0 && *t == tile && *rev >= need)
                .max_by_key(|((_, _, rev), _)| *rev)
                .map(|((_, _, rev), b)| (*rev, b.clone()))
        };
        let kind = match &*layer.data {
            Data::Height(_) => Kind::Height,
            Data::Mesh(_) => Kind::Mesh,
        };
        let submitted = match cached {
            Some((rev, bytes)) => {
                self.submit_decode(layer.id.0, tile, rev, bytes, class, priority, kind, pool)
            }
            None => {
                let key = WorkKey {
                    layer: layer.id.0,
                    tile: tile.bits(),
                    revision,
                    purpose: Purpose::Build,
                };
                let ticket = Ticket {
                    key,
                    class,
                    kind,
                    priority,
                    decoded_bytes: estimate(layer),
                    upload_bytes: 0,
                };
                let (tx, job_layer) = (self.tx.clone(), layer.clone());
                pool.submit(
                    ticket,
                    Box::new(move |job: &Job| {
                        if job.cancelled() {
                            return;
                        }
                        let done = match build(&job_layer, tile) {
                            Some(p) => {
                                let bytes: Arc<[u8]> = encode(&p).into();
                                Done::Built {
                                    tile,
                                    revision,
                                    class,
                                    priority,
                                    sizes: p.sizes(bytes.len()),
                                    bytes,
                                }
                            }
                            None => Done::Failed { tile },
                        };
                        if !job.cancelled() {
                            let _ = tx.send(done);
                        }
                    }),
                )
            }
        };
        match submitted {
            Submitted::Queued | Submitted::Coalesced => {
                self.inflight.insert(tile, revision.max(need));
                true
            }
            Submitted::Refused => {
                self.stats.refused += 1;
                false
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn submit_decode(
        &self,
        layer: u32,
        tile: TileId,
        revision: u64,
        bytes: Arc<[u8]>,
        class: Class,
        priority: f32,
        kind: Kind,
        pool: &Workers,
    ) -> Submitted {
        let ticket = Ticket {
            key: WorkKey {
                layer,
                tile: tile.bits(),
                revision,
                purpose: Purpose::Decode,
            },
            class,
            kind,
            priority,
            decoded_bytes: bytes.len() * 3,
            upload_bytes: 0,
        };
        let tx = self.tx.clone();
        pool.submit(
            ticket,
            Box::new(move |job: &Job| {
                if job.cancelled() {
                    return;
                }
                let done = match decode(&bytes) {
                    Ok(p) => Done::Decoded {
                        class,
                        priority,
                        product: Arc::new(p),
                    },
                    Err(_) => Done::Failed { tile },
                };
                if !job.cancelled() {
                    let _ = tx.send(done);
                }
            }),
        )
    }

    fn submit_upload(
        &self,
        product: Arc<Product>,
        class: Class,
        priority: f32,
        pool: &Workers,
    ) -> Submitted {
        let ticket = Ticket {
            key: WorkKey {
                layer: product.layer,
                tile: product.tile.bits(),
                revision: product.revision,
                purpose: Purpose::Upload,
            },
            class,
            kind: Kind::Upload,
            priority,
            decoded_bytes: 0,
            upload_bytes: product.decoded_bytes(),
        };
        let tx = self.tx.clone();
        pool.submit(
            ticket,
            Box::new(move |job: &Job| {
                if job.cancelled() {
                    return;
                }
                let mut words: Vec<u32> = bytemuck::cast_slice::<_, u8>(&product.vertices)
                    .chunks_exact(4)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .collect();
                if let [colour, normal] = product.textures.as_slice()
                    && colour.format == super::texture::Format::Bc7
                    && normal.format == super::texture::Format::Bc5
                    && [colour, normal]
                        .iter()
                        .all(|t| t.width == 32 && t.height == 32 && t.blocks.len() == 1024)
                {
                    for t in [colour, normal] {
                        words.extend(
                            t.blocks
                                .chunks_exact(4)
                                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                        );
                    }
                }
                let staged = Arc::new(TileGeometry {
                    words: words.into(),
                    vertices: product.vertices.len() as u32,
                    indices: product.indices.as_slice().into(),
                });
                if !job.cancelled() {
                    let _ = tx.send(Done::Uploaded { product, staged });
                }
            }),
        )
    }

    /// Takes every finished result: builds go to the cache and on to decoding, decodes on to
    /// uploading, uploads into the kept products (if still current and still asked for).
    fn take_results(&mut self, layer: &Layer, pool: &Workers, report: &mut FrameReport) {
        while let Ok(done) = self.rx.try_recv() {
            match done {
                Done::Built {
                    tile,
                    revision,
                    class,
                    priority,
                    bytes,
                    sizes,
                } => {
                    self.stats.built += 1;
                    self.stats.sizes.add(&sizes);
                    self.encoded
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert((layer.id.0, tile, revision), bytes.clone());
                    if !self.inflight.contains_key(&tile) {
                        self.stats.late += 1;
                        continue;
                    }
                    let kind = match &*layer.data {
                        Data::Height(_) => Kind::Height,
                        Data::Mesh(_) => Kind::Mesh,
                    };
                    if self.submit_decode(
                        layer.id.0, tile, revision, bytes, class, priority, kind, pool,
                    ) == Submitted::Refused
                    {
                        self.inflight.remove(&tile);
                        self.stats.refused += 1;
                    }
                }
                Done::Decoded {
                    class,
                    priority,
                    product,
                } => {
                    self.stats.decoded += 1;
                    self.stats.decoded_bytes += product.decoded_bytes() as u64;
                    let tile = product.tile;
                    if !self.inflight.contains_key(&tile) {
                        self.stats.late += 1;
                        continue;
                    }
                    if self.submit_upload(product, class, priority, pool) == Submitted::Refused {
                        self.inflight.remove(&tile);
                        self.stats.refused += 1;
                    }
                }
                Done::Uploaded { product, staged } => {
                    self.stats.uploaded += 1;
                    self.stats.staged_bytes +=
                        ((staged.words.len() + staged.indices.len()) * 4) as u64;
                    let tile = product.tile;
                    if self.inflight.remove(&tile).is_none() {
                        self.stats.late += 1;
                        continue;
                    }
                    let current = layer.current(tile, product.revision);
                    match self.products.insert(product, current, self.frame) {
                        Inserted::Added | Inserted::Replaced => {
                            self.staged.insert(tile, staged);
                            report.resident_now.push(tile);
                        }
                        Inserted::Stale => {
                            report.stale += 1;
                            self.stats.stale += 1;
                        }
                        Inserted::Full => {}
                    }
                }
                Done::Failed { tile } => {
                    self.stats.failed += 1;
                    self.inflight.remove(&tile);
                }
            }
        }
    }
}

/// Decoded bytes a build of `layer`'s tile is expected to hold.
fn estimate(layer: &Layer) -> usize {
    match &*layer.data {
        Data::Height(_) => {
            let n = super::source::HEIGHT_GRID;
            n * n * super::payload::VERTEX_BYTES + (n - 1) * (n - 1) * 24 + 2048
        }
        Data::Mesh(_) => super::source::LEAF_TRIANGLES * 3 * 16,
    }
}
