//! Content's pictures on the Stage (design: `04c` C7 point 3, `02d` §9.1 `TextureTable`; the
//! contract is `lince_wire::ShellRequest::{Image, DropImage}`; DECISIONS.md DR-1–DR-4).
//!
//! ```text
//! Image { slot, w, h, pixels }    Stage: validated; the newest request for a slot is the one
//!         │                       that counts (an older one still on its way is dropped)
//!         ▼
//! image worker                    allocates the texture (sRGB, full mip chain) and an upload
//!         │                       buffer, copies level 0, builds every further level in linear
//!         ▼                       light — nothing of this runs on the Stage thread
//! Stage                           places the texture into the array, queues the upload
//!         │
//!         ▼
//! frames (output 0 carries them)  bands of rows, at most IMAGE_UPLOAD_BYTES per frame
//!         │
//!         ▼
//! the frame with the last band    names the new texture in the slot's record (the old one draws
//!                                 until then), damages the chunks that name the slot; the old
//!                                 texture and the upload buffer go after their last frame (G5)
//! DropImage { slot }              the record goes empty at once; FreeMsg::Surface(slot) once no
//!                                 frame can sample it
//! ```
//!
//! Which chunks name a slot: those Content flags `chunk_flags::HAS_IMAGE` are read once, when
//! they are applied (arena memory is write-combined: reading every chunk would cost about a
//! millisecond on a large transaction), and remembered by arena range until they are replaced.

use super::Stage;
use super::windows::UploadMem;
use crate::geom::Rect;
use crate::gpu::{GpuResult, ImageTexture, LevelCopy};
use crate::host::Host;
use crate::scene::chunk::ItemContent;
use crate::scene::types::{Kind, Prim, SurfaceGpu, surface_flags};
use crate::shell::placements::Row;
use crate::sync::{Receiver, Sender, Wake, mailbox};
use lince_wire::gpu::{ArenaRange, chunk_flags, slots};
use lince_wire::{ChunkPatch, FreeMsg, ItemId, UiEvent};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Bytes of picture copies one frame records at most (C7 point 3: the one-off upload budget of
/// `02f` §14.2). A 4096² picture with its mips (85 MiB) lands over about 22 frames. DR-3.
pub const IMAGE_UPLOAD_BYTES: u64 = 4 << 20;

/// The output whose frames carry uploads when nothing else asks for a frame.
const CARRIER: usize = 0;

pub use crate::gpu::textures::{full_levels, image_bytes, level_size};

/// Records one picture's bands of a frame: `(texture, upload buffer, bands, first, last)`.
pub(crate) type RecordBands<'a> =
    dyn FnMut(u32, &UploadMem, &[LevelCopy], bool, bool) -> GpuResult<()> + 'a;

/// A texture a slot shows (or will show).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tex {
    tex: u32,
    size: [u32; 2],
    levels: u32,
}

impl Tex {
    fn bytes(&self) -> u64 {
        image_bytes(self.size[0], self.size[1], self.levels)
    }

    fn record(&self) -> SurfaceGpu {
        SurfaceGpu::new(
            self.tex,
            surface_flags::SRGB,
            self.size,
            self.levels,
            SurfaceGpu::UV_IDENTITY,
        )
    }
}

#[derive(Debug)]
enum PendState {
    /// At the worker.
    Preparing,
    /// In the array; frames copy it band by band from `mem`. `level`, `row`: the next band.
    Ready {
        tex: Tex,
        mem: UploadMem,
        level: u32,
        row: u32,
        started: bool,
    },
    /// In the array, written whole by the worker (render's DR-81): the next frame shows it, with
    /// no band.
    Written { tex: Tex },
}

#[derive(Debug)]
struct Pending {
    id: u64,
    size: [u32; 2],
    levels: u32,
    state: PendState,
    /// When the request arrived: its landing time is measured from here.
    asked_at: crate::time::Ns,
}

#[derive(Debug, Default)]
struct Slot {
    shown: Option<Tex>,
    pending: Option<Pending>,
}

/// What the frame being recorded does with pictures: committed once it is submitted, undone if
/// it is abandoned.
#[derive(Debug, Default)]
struct FramePlan {
    /// Per slot: the cursor after this frame's bands, and whether that was the last band.
    steps: Vec<(u32, u64, u32, u32, bool)>,
    /// Records switched by this frame: (slot, record before).
    switched: Vec<(u32, SurfaceGpu)>,
}

/// One job for the image worker.
struct Job {
    slot: u32,
    id: u64,
    size: [u32; 2],
    levels: u32,
    pixels: Arc<[u8]>,
}

/// What the worker made of a job: bands for frames to copy, or a texture it wrote whole.
enum Prepared {
    Bands(UploadMem, Option<ImageTexture>),
    Written(ImageTexture),
}

/// What the worker made of a job, and the CPU it spent on it.
struct Done {
    slot: u32,
    id: u64,
    result: Result<Prepared, String>,
    #[cfg(feature = "measure")]
    cpu_ns: u64,
}

/// The image worker thread and its rings.
struct Worker {
    tx: Sender<Job>,
    rx: Receiver<Done>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let (tx, _) = mailbox::<Job>(1, None);
        drop(std::mem::replace(&mut self.tx, tx));
        if let Some(j) = self.join.take() {
            j.thread().unpark();
            let _ = j.join();
        }
    }
}

/// Content's pictures: slots, uploads in progress, the worker.
#[derive(Default)]
pub(crate) struct Images {
    slots: HashMap<u32, Slot>,
    /// Slots whose prepared upload waits for frames, in the order they became ready.
    queue: VecDeque<u32>,
    worker: Option<Worker>,
    next_id: u64,
    /// Chunks that name pictures: arena range → (item, the image slots its prims name).
    pub(super) chunks: HashMap<ArenaRange, (ItemId, Box<[u32]>)>,
    /// Upload buffers frames in flight still read: (last frame, buffer).
    retire: VecDeque<(u64, UploadMem)>,
    frame: Option<FramePlan>,
    /// Scratch: the bands of one picture in one frame.
    bands: Vec<LevelCopy>,
    /// Bytes of picture textures allocated and not dropped (mips included).
    bytes: u64,
    failed: u64,
}

impl std::fmt::Debug for Images {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Images")
            .field("slots", &self.slots.len())
            .field("queue", &self.queue.len())
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

impl Images {
    /// The worker finished pictures the Stage has not taken yet. The Stage's loop checks this
    /// after it arms its wake, as it checks every ring that wakes it: a result sent while the
    /// wake was disarmed fires nothing.
    pub(crate) fn has_mail(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.rx.is_empty())
    }

    /// An upload waits for frames.
    pub(crate) fn has_copies(&self) -> bool {
        !self.queue.is_empty()
    }

    /// Whether output `o` must compose to carry uploads.
    pub(crate) fn wants_frame(&self, o: usize) -> bool {
        o == CARRIER && self.has_copies()
    }

    /// Plans this frame's bands (at most `budget` bytes, at least one row) and records them with
    /// `rec(tex, buffer, bands, first, last)`. Returns the bytes recorded and, through `landed`,
    /// the pictures whose last band this frame records. Nothing changes until [`Images::commit`].
    fn plan(
        &mut self,
        budget: u64,
        landed: &mut Vec<(u32, Tex)>,
        rec: &mut RecordBands<'_>,
    ) -> GpuResult<u64> {
        let mut plan = FramePlan::default();
        let mut left = budget;
        let mut bytes = 0u64;
        self.queue.retain(|s| {
            self.slots
                .get(s)
                .and_then(|s| s.pending.as_ref())
                .is_some_and(|p| {
                    matches!(p.state, PendState::Ready { .. } | PendState::Written { .. })
                })
        });
        for &slot in &self.queue {
            if left == 0 {
                break;
            }
            let Some(p) = self.slots.get(&slot).and_then(|s| s.pending.as_ref()) else {
                continue;
            };
            if let PendState::Written { tex } = p.state {
                plan.steps.push((slot, p.id, tex.levels, 0, true));
                landed.push((slot, tex));
                continue;
            }
            let PendState::Ready {
                tex,
                ref mem,
                mut level,
                mut row,
                started,
            } = p.state
            else {
                continue;
            };
            self.bands.clear();
            let mut done = false;
            while left > 0 {
                let [w, h] = level_size(tex.size[0], tex.size[1], level);
                let row_bytes = w as u64 * 4;
                let rows = ((left / row_bytes).max(1) as u32).min(h.saturating_sub(row));
                if rows == 0 {
                    break;
                }
                let offset: u64 = (0..level)
                    .map(|l| level_size(tex.size[0], tex.size[1], l))
                    .map(|[w, h]| w as u64 * h as u64 * 4)
                    .sum();
                self.bands.push(LevelCopy {
                    src: offset + row as u64 * row_bytes,
                    level,
                    width: w,
                    y: row,
                    rows,
                });
                let n = rows as u64 * row_bytes;
                left = left.saturating_sub(n);
                bytes += n;
                row += rows;
                if row == h {
                    row = 0;
                    level += 1;
                    if level == tex.levels {
                        done = true;
                        break;
                    }
                }
            }
            rec(tex.tex, mem, &self.bands, !started, done)?;
            plan.steps.push((slot, p.id, level, row, done));
            if done {
                landed.push((slot, tex));
            }
        }
        self.frame = Some(plan);
        Ok(bytes)
    }
}

/// The chunks that name `slot`, as (row, item-local bounds). Entries whose chunk is gone (it
/// was replaced or removed) are forgotten.
pub(super) fn chunks_naming(
    chunks: &mut HashMap<ArenaRange, (ItemId, Box<[u32]>)>,
    items: &[ItemContent],
    slot: u32,
    out: &mut Vec<(Row, Rect)>,
) {
    chunks.retain(|range, (item, slots)| {
        let Some(it) = items.get(*item as usize) else {
            return false;
        };
        let Some(c) = it
            .chunks
            .iter()
            .chain(it.summary_chunk.iter())
            .find(|c| c.range == *range)
        else {
            return false;
        };
        if slots.contains(&slot) {
            out.push((it.row, c.bounds));
        }
        true
    });
}

/// Compose step 9 for pictures, inside the frame's recording: plans and records this frame's
/// bands, switches the record of every picture whose last band is recorded, and damages the
/// chunks that name it, all before the frame takes its damage region (so this frame shows it).
/// Returns the bytes of the bands.
pub(crate) fn frame_step(
    images: &mut Images,
    tables: &mut crate::scene::Tables,
    items: &[ItemContent],
    shell: &crate::shell::Shell,
    outputs: &mut [super::OutputState],
    rec: &mut RecordBands<'_>,
) -> GpuResult<u64> {
    if !images.has_copies() {
        images.frame = None;
        return Ok(0);
    }
    let mut landed = Vec::new();
    let bytes = images.plan(IMAGE_UPLOAD_BYTES, &mut landed, rec)?;
    let mut damage = Vec::new();
    for (slot, tex) in landed {
        let before = tables.surfaces.get(slot);
        tables.surfaces.write(slot, tex.record());
        if let Some(plan) = images.frame.as_mut() {
            plan.switched.push((slot, before));
        }
        damage.clear();
        chunks_naming(&mut images.chunks, items, slot, &mut damage);
        for &(row, bounds) in &damage {
            super::compose::damage_row_in(shell, outputs, row, &bounds);
        }
    }
    Ok(bytes)
}

/// Reads the prims of a flagged chunk for the image slots they name.
fn scan_slots(gfx: &super::gfx::Gfx, range: ArenaRange) -> Box<[u32]> {
    let mut slots: Vec<u32> = Vec::new();
    let mut buf = [Prim::rect(Kind::Rect, [0.0; 4], 0, 0, lince_wire::StyleId(0), 0, 0); 64];
    let mut at = 0;
    while at < range.count {
        let n = range.count.saturating_sub(at).min(buf.len() as u32) as usize;
        if !gfx.read_prims(range.block, range.first + at, &mut buf[..n]) {
            break;
        }
        for p in &buf[..n] {
            if p.kind_bits() == Kind::Image as u32 && !slots.contains(&p.id_bits()) {
                slots.push(p.id_bits());
            }
        }
        at += n as u32;
    }
    slots.into_boxed_slice()
}

fn worker_main(
    gpu: Option<crate::gpu::Gpu>,
    wake: Arc<Wake>,
    mut rx: Receiver<Job>,
    mut tx: Sender<Done>,
) {
    loop {
        wake.arm();
        let Some(job) = rx.recv() else {
            if rx.is_abandoned() {
                return;
            }
            std::thread::park();
            wake.disarm();
            continue;
        };
        wake.disarm();
        #[cfg(feature = "measure")]
        let cpu0 = crate::time::thread_cpu_ns();
        let result = prepare(gpu.as_ref(), &job);
        tx.send(Done {
            slot: job.slot,
            id: job.id,
            result,
            #[cfg(feature = "measure")]
            cpu_ns: crate::time::thread_cpu_ns().saturating_sub(cpu0),
        });
        tx.flush();
        while tx.spilled() > 0 && !rx.is_abandoned() {
            std::thread::sleep(std::time::Duration::from_millis(1));
            tx.flush();
        }
    }
}

/// Whether pictures are written by the worker through the driver's host image copy (render's
/// DR-81), where the device has it. `LINCE_STAGE_HOST_COPY=off` keeps the copy path (before-and-
/// after runs, tests of both paths).
fn host_copy_wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LINCE_STAGE_HOST_COPY").map_or(true, |v| v != "off" && v != "0")
    })
}

/// Prepares one picture: written whole into its texture where the device writes images from the
/// host (DR-81), else its upload buffer filled for frames to copy and its texture made.
fn prepare(gpu: Option<&crate::gpu::Gpu>, job: &Job) -> Result<Prepared, String> {
    let [w, h] = job.size;
    let len = image_bytes(w, h, job.levels) as usize;
    if let Some(gpu) = gpu
        && gpu.info().host_image_copy
        && host_copy_wanted()
    {
        let mut data = vec![0u8; len];
        build_levels(&job.pixels, w, h, job.levels, &mut data);
        if let Ok(tex) = ImageTexture::written(gpu, w, h, job.levels, &data) {
            return Ok(Prepared::Written(tex));
        }
    }
    let (mut mem, tex) = match gpu {
        Some(gpu) => {
            let tex = ImageTexture::new(gpu, w, h, job.levels).map_err(|e| e.to_string())?;
            let buf =
                crate::gpu::UploadBuffer::new(gpu, len, crate::gpu::ledger::Owner::PictureUploads)
                    .map_err(|e| e.to_string())?;
            (UploadMem::Gpu(buf), Some(tex))
        }
        None => (UploadMem::Plain(vec![0; len]), None),
    };
    build_levels(&job.pixels, w, h, job.levels, &mut mem.bytes_mut()[..len]);
    Ok(Prepared::Bands(mem, tex))
}

/// sRGB-encoded byte → linear light, in 1/65535.
fn decode_table() -> &'static [u16; 256] {
    static T: std::sync::OnceLock<[u16; 256]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0u16; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let c = i as f64 / 255.0;
            let l = if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            };
            *v = (l * 65535.0).round() as u16;
        }
        t
    })
}

/// Linear light in 1/65535 → sRGB-encoded byte.
fn encode_table() -> &'static [u8] {
    static T: std::sync::OnceLock<Box<[u8]>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        (0..65536u32)
            .map(|i| {
                let l = i as f64 / 65535.0;
                let c = if l <= 0.003_130_8 {
                    l * 12.92
                } else {
                    1.055 * l.powf(1.0 / 2.4) - 0.055
                };
                (c * 255.0).round().clamp(0.0, 255.0) as u8
            })
            .collect()
    })
}

/// Halves a level: each texel is the mean of a 2 × 2 block in linear light (alpha linearly). A
/// last odd row or column folds into its neighbour's block.
fn downsample(src: &[u8], sw: u32, sh: u32, dst: &mut [u8], dw: u32, dh: u32) {
    let dec = decode_table();
    let enc = encode_table();
    let (sw, dw) = (sw as usize, dw as usize);
    for y in 0..dh as usize {
        let y0 = (2 * y).min(sh as usize - 1);
        let y1 = (2 * y + 1).min(sh as usize - 1);
        let (r0, r1) = (
            &src[y0 * sw * 4..(y0 + 1) * sw * 4],
            &src[y1 * sw * 4..(y1 + 1) * sw * 4],
        );
        let out = &mut dst[y * dw * 4..(y + 1) * dw * 4];
        for x in 0..dw {
            let x0 = (2 * x).min(sw - 1) * 4;
            let x1 = (2 * x + 1).min(sw - 1) * 4;
            for c in 0..3 {
                let s = dec[r0[x0 + c] as usize] as u32
                    + dec[r0[x1 + c] as usize] as u32
                    + dec[r1[x0 + c] as usize] as u32
                    + dec[r1[x1 + c] as usize] as u32;
                out[x * 4 + c] = enc[((s + 2) >> 2) as usize];
            }
            let a = r0[x0 + 3] as u32 + r0[x1 + 3] as u32 + r1[x0 + 3] as u32 + r1[x1 + 3] as u32;
            out[x * 4 + 3] = ((a + 2) >> 2) as u8;
        }
    }
}

/// Writes level 0 (`pixels`: tightly packed RGBA8 rows) and every further level into `out`,
/// level after level, each tightly packed.
pub fn build_levels(pixels: &[u8], width: u32, height: u32, levels: u32, out: &mut [u8]) {
    let base = width as usize * height as usize * 4;
    out[..base].copy_from_slice(&pixels[..base]);
    let mut at = 0usize;
    for l in 1..levels {
        let [sw, sh] = level_size(width, height, l - 1);
        let [dw, dh] = level_size(width, height, l);
        let n = sw as usize * sh as usize * 4;
        let (head, tail) = out.split_at_mut(at + n);
        downsample(
            &head[at..],
            sw,
            sh,
            &mut tail[..dw as usize * dh as usize * 4],
            dw,
            dh,
        );
        at += n;
    }
}

impl<H: Host> Stage<H> {
    fn images(&mut self) -> &mut Images {
        &mut self.surfaces.images
    }

    /// Longest side a picture may have here.
    fn max_image_side(&self) -> u32 {
        self.gfx.gpu().map_or(slots::MAX_IMAGE_SIDE, |g| {
            g.info()
                .max_image_dimension_2d
                .clamp(1, slots::MAX_IMAGE_SIDE)
        })
    }

    fn publish_image_counts(&self) {
        let i = &self.surfaces.images;
        self.status.image_bytes.store(i.bytes, Ordering::Relaxed);
        self.status.images_failed.store(i.failed, Ordering::Relaxed);
    }

    /// `ShellRequest::Image`: the newest picture for `slot`. Shown once it has landed; until
    /// then the slot keeps what it showed.
    pub(crate) fn request_image(&mut self, slot: u32, width: u32, height: u32, pixels: Arc<[u8]>) {
        let side = self.max_image_side();
        let valid = (slots::SURFACE..slots::SURFACE_END).contains(&slot)
            && (1..=side).contains(&width)
            && (1..=side).contains(&height)
            && pixels.len() as u64 == width as u64 * height as u64 * 4;
        if !valid {
            self.image_failed(slot);
            return;
        }
        if !self.surfaces.images.slots.contains_key(&slot) {
            self.tables.surfaces.write(slot, SurfaceGpu::default());
        }
        self.cancel_image_upload(slot);
        let levels = full_levels(width, height);
        let images = self.images();
        images.next_id += 1;
        let id = images.next_id;
        images.slots.entry(slot).or_default().pending = Some(Pending {
            id,
            size: [width, height],
            levels,
            state: PendState::Preparing,
            asked_at: crate::time::now_ns(),
        });
        self.ensure_image_worker();
        if let Some(w) = self.surfaces.images.worker.as_mut() {
            w.tx.send(Job {
                slot,
                id,
                size: [width, height],
                levels,
                pixels,
            });
            w.tx.flush();
        }
    }

    /// `ShellRequest::DropImage`: the slot shows nothing from now on; it comes back to Content
    /// once no frame can sample its texture.
    pub(crate) fn drop_image(&mut self, slot: u32) {
        self.detach_stream(slot);
        self.hide_embedded_effect(slot);
        self.hide_scale_view(slot);
        self.cancel_image_upload(slot);
        if let Some(s) = self.surfaces.images.slots.remove(&slot)
            && let Some(old) = s.shown
        {
            self.tables.surfaces.write(slot, SurfaceGpu::default());
            self.gfx.drop_texture(old.tex);
            self.surfaces.images.bytes -= old.bytes();
            self.damage_image_slot(slot);
        }
        self.publish_image_counts();
        self.retire_to_content(FreeMsg::Surface(slot));
    }

    /// The upload on its way for `slot`, if any, is abandoned.
    fn cancel_image_upload(&mut self, slot: u32) {
        let Some(p) = self
            .surfaces
            .images
            .slots
            .get_mut(&slot)
            .and_then(|s| s.pending.take())
        else {
            return;
        };
        if let PendState::Ready {
            tex, mem, started, ..
        } = p.state
        {
            self.gfx.drop_texture(tex.tex);
            self.surfaces.images.bytes -= tex.bytes();
            if started {
                let last = self.gfx.last_submitted();
                self.surfaces.images.retire.push_back((last, mem));
            }
        }
    }

    /// A picture for `slot` was refused: counted, the slot left empty, Content told.
    fn image_failed(&mut self, slot: u32) {
        self.cancel_image_upload(slot);
        if let Some(s) = self.surfaces.images.slots.get_mut(&slot)
            && let Some(old) = s.shown.take()
        {
            self.tables.surfaces.write(slot, SurfaceGpu::default());
            self.gfx.drop_texture(old.tex);
            self.surfaces.images.bytes -= old.bytes();
            self.damage_image_slot(slot);
        }
        self.surfaces.images.failed += 1;
        self.publish_image_counts();
        self.links.ui_tx.send(UiEvent::ImageFailed { slot });
    }

    /// Damages, on every output, the chunks that name `slot`.
    pub(super) fn damage_image_slot(&mut self, slot: u32) {
        let mut damage = Vec::new();
        chunks_naming(
            &mut self.surfaces.images.chunks,
            &self.items,
            slot,
            &mut damage,
        );
        for (row, bounds) in damage {
            if self.shell.placements.hidden(row) {
                continue;
            }
            self.damage_row(row, &bounds);
        }
    }

    fn ensure_image_worker(&mut self) {
        if self.surfaces.images.worker.is_some() {
            return;
        }
        let wake = Wake::parked();
        let (tx, worker_rx) = mailbox::<Job>(64, Some(wake.clone()));
        let (worker_tx, rx) = mailbox::<Done>(64, Some(self.links.wake.clone()));
        let gpu = self.gfx.gpu().cloned();
        if let Ok(join) = std::thread::Builder::new()
            .name("images".into())
            .spawn(move || worker_main(gpu, wake, worker_rx, worker_tx))
        {
            self.surfaces.images.worker = Some(Worker {
                tx,
                rx,
                join: Some(join),
            });
        }
    }

    /// The worker finished pictures: each goes into the texture array and waits for frames.
    /// Returns whether anything arrived. Called with the other mail of a turn.
    pub(crate) fn on_image_results(&mut self) -> bool {
        let mut done = Vec::new();
        if let Some(w) = self.surfaces.images.worker.as_mut() {
            w.tx.flush();
            while let Some(d) = w.rx.recv() {
                done.push(d);
            }
        }
        if done.is_empty() {
            return false;
        }
        for Done {
            slot,
            id,
            result,
            #[cfg(feature = "measure")]
            cpu_ns,
        } in done
        {
            #[cfg(feature = "measure")]
            self.status
                .images_worker_cpu_ns
                .fetch_add(cpu_ns, Ordering::Relaxed);
            self.status.images_prepared.fetch_add(1, Ordering::Relaxed);
            let current = self
                .surfaces
                .images
                .slots
                .get(&slot)
                .and_then(|s| s.pending.as_ref())
                .is_some_and(|p| p.id == id && matches!(p.state, PendState::Preparing));
            if !current {
                continue;
            }
            let (prepared, image) = match result {
                Ok(Prepared::Bands(mem, image)) => (Some(mem), image),
                Ok(Prepared::Written(image)) => (None, Some(image)),
                Err(_) => {
                    self.image_failed(slot);
                    continue;
                }
            };
            let Some(index) = self.gfx.place_image(image) else {
                self.image_failed(slot);
                continue;
            };
            let images = self.images();
            let Some(p) = images.slots.get_mut(&slot).and_then(|s| s.pending.as_mut()) else {
                continue;
            };
            let tex = Tex {
                tex: index,
                size: p.size,
                levels: p.levels,
            };
            p.state = match prepared {
                Some(mem) => PendState::Ready {
                    tex,
                    mem,
                    level: 0,
                    row: 0,
                    started: false,
                },
                None => PendState::Written { tex },
            };
            images.bytes += tex.bytes();
            images.queue.push_back(slot);
        }
        self.publish_image_counts();
        if let Some(out) = self.outputs.get_mut(CARRIER) {
            out.dirty = true;
        }
        true
    }

    /// The frame `serial` that recorded this turn's bands was submitted: cursors move on, landed
    /// pictures replace what their slot showed.
    pub(crate) fn images_committed(&mut self, serial: u64) {
        let Some(plan) = self.surfaces.images.frame.take() else {
            return;
        };
        for (slot, id, level, row, done) in plan.steps {
            let Some(s) = self.surfaces.images.slots.get_mut(&slot) else {
                continue;
            };
            let Some(p) = s.pending.as_mut().filter(|p| p.id == id) else {
                continue;
            };
            if !done {
                if let PendState::Ready {
                    level: l,
                    row: r,
                    started,
                    ..
                } = &mut p.state
                {
                    (*l, *r, *started) = (level, row, true);
                }
                continue;
            }
            let (tex, mem, asked_at) = match s.pending.take() {
                Some(Pending {
                    state: PendState::Ready { tex, mem, .. },
                    asked_at,
                    ..
                }) => (tex, Some(mem), asked_at),
                Some(Pending {
                    state: PendState::Written { tex },
                    asked_at,
                    ..
                }) => (tex, None, asked_at),
                _ => continue,
            };
            let old = s.shown.replace(tex);
            if let Some(mem) = mem {
                self.surfaces.images.retire.push_back((serial, mem));
            }
            self.status.images_landed.fetch_add(1, Ordering::Relaxed);
            let waited = crate::time::now_ns().saturating_sub(asked_at);
            self.status
                .images_landing_ns_total
                .fetch_add(waited, Ordering::Relaxed);
            self.status
                .images_landing_ns_max
                .fetch_max(waited, Ordering::Relaxed);
            if let Some(old) = old {
                self.gfx.drop_texture(old.tex);
                self.surfaces.images.bytes -= old.bytes();
            }
        }
        if self.surfaces.images.has_copies()
            && let Some(out) = self.outputs.get_mut(CARRIER)
        {
            out.dirty = true;
        }
        self.publish_image_counts();
    }

    /// The frame that recorded bands was abandoned: its switches are undone; the bands are
    /// recorded again by the next frame.
    pub(crate) fn images_rolled_back(&mut self) {
        if let Some(plan) = self.surfaces.images.frame.take() {
            for (slot, before) in plan.switched {
                self.tables.surfaces.write(slot, before);
            }
        }
    }

    /// Frame `serial` completed: upload buffers it read go.
    pub(crate) fn images_completed(&mut self, serial: u64) {
        let r = &mut self.surfaces.images.retire;
        while r.front().is_some_and(|(s, _)| *s <= serial) {
            r.pop_front();
        }
    }

    /// The chunks of an item update that Content flagged as naming pictures are read for their
    /// slots (once, as they are applied).
    pub(crate) fn note_image_chunks(&mut self, item: ItemId, patches: &[ChunkPatch]) {
        for p in patches {
            let (ChunkPatch::Summary { range, flags, .. }
            | ChunkPatch::Replace { range, flags, .. }
            | ChunkPatch::Insert { range, flags, .. }) = p
            else {
                continue;
            };
            if flags & chunk_flags::HAS_IMAGE == 0 || range.count == 0 {
                continue;
            }
            let found = scan_slots(&self.gfx, *range);
            if !found.is_empty() {
                self.surfaces.images.chunks.insert(*range, (item, found));
            }
        }
    }

    /// What the Stage holds for picture slot `slot`: (shown texture, size, levels, an upload on
    /// its way). Tests.
    pub fn image_probe(&self, slot: u32) -> Option<(u32, [u32; 2], u32, bool)> {
        let s = self.surfaces.images.slots.get(&slot)?;
        let shown = s.shown.unwrap_or(Tex {
            tex: 0,
            size: [0, 0],
            levels: 0,
        });
        Some((shown.tex, shown.size, shown.levels, s.pending.is_some()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_and_bytes_of_a_full_chain() {
        assert_eq!(full_levels(1, 1), 1);
        assert_eq!(full_levels(2, 1), 2);
        assert_eq!(full_levels(4096, 4096), 13);
        assert_eq!(full_levels(1000, 3), 10);
        assert_eq!(level_size(1000, 3, 2), [250, 1]);
        assert_eq!(level_size(1000, 3, 9), [1, 1]);
        assert_eq!(image_bytes(2, 2, 2), 16 + 4);
        let big = image_bytes(4096, 4096, 13);
        assert!(
            big > 64 << 20 && big < 86 << 20,
            "about a third more than level 0: {big}"
        );
    }

    #[test]
    fn mips_average_in_linear_light() {
        let px: Vec<u8> = [[0u8, 0, 0, 255], [255, 255, 255, 255]]
            .iter()
            .flatten()
            .copied()
            .collect();
        let mut out = vec![0u8; image_bytes(2, 1, 2) as usize];
        build_levels(&px, 2, 1, 2, &mut out);
        assert_eq!(&out[..8], &px[..]);
        let grey = out[8];
        assert!((186..=189).contains(&grey), "{grey}");
        assert_eq!(out[11], 255);
    }

    #[test]
    fn mips_keep_premultiplied_alpha_and_handle_odd_sizes() {
        let mut px = vec![0u8; 3 * 3 * 4];
        px[..4].copy_from_slice(&[255, 0, 0, 255]);
        let levels = full_levels(3, 3);
        assert_eq!(levels, 2);
        let mut out = vec![0u8; image_bytes(3, 3, levels) as usize];
        build_levels(&px, 3, 3, levels, &mut out);
        let l1 = &out[36..40];
        assert_eq!(l1[3], 64);
        assert!((136..=138).contains(&l1[0]), "red {}", l1[0]);
        assert_eq!((l1[1], l1[2]), (0, 0));
    }

    #[test]
    fn a_plan_is_bands_within_the_budget_and_lands_in_order() {
        let mut images = Images::default();
        let tex = Tex {
            tex: 7,
            size: [256, 256],
            levels: full_levels(256, 256),
        };
        let total = tex.bytes();
        images.slots.insert(
            slots::SURFACE,
            Slot {
                shown: None,
                pending: Some(Pending {
                    id: 1,
                    size: tex.size,
                    levels: tex.levels,
                    state: PendState::Ready {
                        tex,
                        mem: UploadMem::Plain(vec![0; total as usize]),
                        level: 0,
                        row: 0,
                        started: false,
                    },
                    asked_at: 0,
                }),
            },
        );
        images.queue.push_back(slots::SURFACE);
        let mut recorded = 0u64;
        let mut frames = 0;
        let mut firsts = 0;
        loop {
            let mut landed = Vec::new();
            let mut rec = |t: u32,
                           _: &UploadMem,
                           bands: &[LevelCopy],
                           first: bool,
                           _last: bool|
             -> GpuResult<()> {
                assert_eq!(t, 7);
                firsts += first as u32;
                for b in bands {
                    let [w, h] = level_size(256, 256, b.level);
                    assert_eq!(b.width, w);
                    assert!(b.y + b.rows <= h);
                }
                Ok(())
            };
            let n = images.plan(64 * 1024, &mut landed, &mut rec).unwrap();
            assert!(
                n <= 64 * 1024 + 256 * 4,
                "a frame stays within its budget (at most one row over): {n}"
            );
            recorded += n;
            frames += 1;
            let plan = images.frame.take().unwrap();
            for (slot, _, level, row, done) in plan.steps {
                let s = images.slots.get_mut(&slot).unwrap();
                if done {
                    s.pending = None;
                } else if let Some(Pending {
                    state:
                        PendState::Ready {
                            level: l,
                            row: r,
                            started,
                            ..
                        },
                    ..
                }) = s.pending.as_mut()
                {
                    (*l, *r, *started) = (level, row, true);
                }
            }
            if !landed.is_empty() {
                break;
            }
            assert!(frames < 100);
        }
        assert_eq!(recorded, total, "every byte of every level, once");
        assert_eq!(firsts, 1, "the layout leaves UNDEFINED once");
        assert_eq!(frames, total.div_ceil(64 * 1024) as i32);
    }
}
