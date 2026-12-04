//! Effects drawn for a projector and copied out for the CPU (render's DR-114; the old
//! `physical_workspace/output.rs`: a projector window shows the picture of the effect assigned
//! to a placement, `shader_effects::projection_image` with its `ProjectionDemand`).
//!
//! A projector window of the physical workspace is drawn on the CPU, warped through its
//! calibration, in a window of its own: it needs an effect's picture as bytes, and it needs it
//! whether or not the item shows on a canvas. A readback view is an effect view like an
//! embedded preview's (`super::embedded`) with three differences:
//!
//! - **No frame shows it.** It has no view, row, slot or prim; its image is small — at most
//!   [`SIDE_MAX`] px a side, the size its asker gives — and it is in demand while it is asked
//!   for ([`LEASE_NS`] after the last [`Stage::effect_readback`]), not while a row is in view.
//!   A program that reads its time draws one image for each time its pixels were taken, so the
//!   asker's own pace bounds the work; a view not asked for in [`EXPIRE_NS`] goes.
//! - **Its finished image is copied out,** in a slice of its own that draws no tile
//!   (`gpu::world::effect::effect_read`): the image becomes a transfer source, is copied into a
//!   host-readable buffer made for its size on the effects worker, and is shader-readable again
//!   when the slice ends. One slice in flight for all effects as ever; a copy counts against
//!   the effects' budget and the room before every output's next frame like a tile of its
//!   pixels.
//! - **Its pixels are owned bytes** ([`EffectPixels`]): read from the buffer once the copy's
//!   slice has completed, premultiplied RGBA8 as the effect wrote them, with the report of the
//!   program that drew them, so the asker shows only the picture of the program it means.
//!
//! Everything else is the effect path as it is: the check and the pipeline on the worker (a
//! program an item already shows is the same program, by its text), the ring of two images, the
//! tile slices, the volume march behind its own gate, the numeric readings behind theirs.
//!
//! **Gated** (`lince_wire::unvalidated`, path `effect-readback`): never run or validated.
//! Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use.
//! With the gate closed [`Stage::show_effect_readback`] shows nothing, no readback view exists
//! and no line of the copy runs.

use super::{Cadence, EffectStats, EffectView, InFlight, Job, device_cost, room_rule};
use crate::geom::Rect;
use crate::gpu::memory::{Buffer, MemoryKind};
use crate::gpu::world::effect::{effect_read, effect_read_bytes};
use crate::gpu::{Gpu, GpuError, GpuResult};
use crate::host::Host;
use crate::scene::alloc::ArenaRange;
use crate::stage::Stage;
use crate::stage::gfx::{Gfx, VulkanGfx};
use crate::time::{Ns, now_ns};
use ash::vk;
use lince_wire::ItemId;
use lince_world::effect::{EffectMode, SLICE_WORST_NS, TILE_MAX_PX};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// A readback image's side, px: at least and at most. The most is what a projector's tile needs
/// (it shows the picture at a fraction of the surface) and bounds the copy: 256 KiB.
pub const SIDE_MIN: u32 = 16;
pub const SIDE_MAX: u32 = 256;
/// The bytes of the largest readback image.
pub const BYTES_MAX: u64 = SIDE_MAX as u64 * SIDE_MAX as u64 * 4;
/// The most readback views at once; one asked for beyond them shows nothing.
pub const MOST: usize = 16;
/// A view is in demand this long after it was last asked for.
pub const LEASE_NS: Ns = 3_000_000_000;
/// A view not asked for in this long goes.
pub const EXPIRE_NS: Ns = 10_000_000_000;

/// Whether effects are read back in this process: the gate of unvalidated GPU paths is open.
pub fn effect_readbacks() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::EFFECT_READBACK)
}

/// `size` as a readback image's: each side within [`SIDE_MIN`] to [`SIDE_MAX`].
pub fn size_of_image(size: [u32; 2]) -> [u32; 2] {
    size.map(|s| s.clamp(SIDE_MIN, SIDE_MAX))
}

/// One image of an effect as owned bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectPixels {
    /// The image's size, px.
    pub size: [u32; 2],
    /// The report given with the program that drew it (the Program's effect and revision);
    /// `None` when that program was no longer the view's when the image finished.
    pub report: Option<(u64, u64)>,
    /// Which of the view's images it is, counted from 1: a later image has a larger number.
    pub serial: u64,
    /// `size[0] × size[1] × 4` bytes: RGBA8, premultiplied, rows from the top, no padding.
    pub rgba: Arc<[u8]>,
}

/// What a copy slice copies, for when it completes.
#[derive(Clone, Copy, Debug)]
pub(super) struct CopyOut {
    /// The view's id, its image's number and size, and the buffer (by its ticket) it was
    /// copied into.
    view: u64,
    image: u64,
    size: [u32; 2],
    buffer: u64,
    report: Option<(u64, u64)>,
}

/// A readback view's own state (`EffectView::readback`).
pub(super) struct Readback {
    /// When it was last asked for (shown or its pixels taken).
    asked: Ns,
    /// Its buffer: the ticket it was asked with and the image size it holds.
    buffer: Option<(Buffer, u64, [u32; 2])>,
    /// A buffer on its way: its ticket and size.
    buffer_wait: Option<(u64, [u32; 2])>,
    /// The report given with the program being checked; with the program shown; with the
    /// program that drew the front image.
    given: Option<(u64, u64)>,
    shown: Option<(u64, u64)>,
    front: Option<(u64, u64)>,
    /// Images swapped in so far, and the number of the last one a copy was recorded for.
    images: u64,
    copied: u64,
    /// The last image read.
    pixels: Option<Arc<EffectPixels>>,
}

impl Readback {
    fn new(now: Ns, report: Option<(u64, u64)>) -> Readback {
        Readback {
            asked: now,
            buffer: None,
            buffer_wait: None,
            given: report,
            shown: None,
            front: None,
            images: 0,
            copied: 0,
            pixels: None,
        }
    }

    /// Whether the view is still asked for.
    pub(super) fn in_demand(&self, now: Ns) -> bool {
        now.saturating_sub(self.asked) < LEASE_NS
    }

    /// The program being checked became the view's: its report names the images from now on.
    pub(super) fn landed(&mut self) {
        self.shown = self.given.take().or(self.shown);
    }

    /// An image swapped in, drawn by the view's present program (`current`) or by one it has
    /// replaced since.
    pub(super) fn swapped(&mut self, current: bool) {
        self.images = self.images.saturating_add(1);
        self.front = if current { self.shown } else { None };
    }

    /// The buffer, for whoever retires it.
    pub(super) fn into_buffer(self) -> Option<Buffer> {
        self.buffer.map(|b| b.0)
    }
}

/// The buffer a readback image of `size` is copied into, on the effects worker: host-readable,
/// the image's bytes exactly. Refused for a size outside a readback image's.
pub(super) fn buffer(gpu: &Gpu, size: [u32; 2]) -> GpuResult<Buffer> {
    let bytes = effect_read_bytes(size)
        .filter(|b| *b > 0 && *b <= BYTES_MAX && size == size_of_image(size))
        .ok_or(GpuError::Exhausted("an effect read-back's size"))?;
    Buffer::new(
        gpu,
        bytes,
        vk::BufferUsageFlags::TRANSFER_DST,
        MemoryKind::HostRead,
    )
}

impl<H: Host> Stage<H> {
    /// Draws the effect `source` for `item` into an image of `size` px (each side brought within
    /// 16 to 256) that no frame shows, and keeps a copy of its last finished image for
    /// [`Stage::effect_readback`]: `steps` 16, 32 or 64 marches it as a volume, 0 is a flat
    /// effect; `frozen` draws one image; `report` names the program for the pixels read from
    /// its images. Asked again for an item that has one, it changes its program, size and
    /// cadence and keeps it asked for. One readback per item. Whether the item has one after
    /// the call: never with the gate closed, on a volume where volumes do not run, or past
    /// [`MOST`] of them.
    pub fn show_effect_readback(
        &mut self,
        item: ItemId,
        source: &str,
        steps: u32,
        size: [u32; 2],
        frozen: bool,
        report: Option<(u64, u64)>,
    ) -> bool {
        let volume = steps != 0;
        if !effect_readbacks() || (volume && !super::super::volume::volume_effects()) {
            self.counters.requests_ignored += 1;
            return false;
        }
        let size = size_of_image(size);
        let mode = if volume {
            Some(EffectMode::Volume {
                steps: lince_world::effect::volume::steps_of(steps),
            })
        } else {
            None
        };
        let cadence = if frozen {
            Cadence::Frozen
        } else {
            Cadence::EveryFrame
        };
        let now = now_ns();
        let e = &mut self.spatial.effects;
        if let Some(i) = e
            .views
            .iter()
            .position(|v| v.readback.is_some() && v.item == item)
        {
            e.next_mode = mode;
            let (program, inputs) = e.program_for(source);
            e.next_mode = None;
            let v = &mut e.views[i];
            let same = v.program == Some(program);
            v.candidate = if same { None } else { Some(program) };
            v.take_inputs(inputs);
            v.cadence = cadence;
            if v.want != size {
                v.want = size;
                v.want_since = now;
                v.area = f64::from(size[0]) * f64::from(size[1]);
            }
            if let Some(rb) = v.readback.as_mut() {
                rb.asked = now;
                if same {
                    rb.shown = report.or(rb.shown);
                    rb.given = None;
                } else {
                    rb.given = report;
                }
            }
            e.drop_unused_programs();
            self.effect_programs_landed();
            self.effect_readback_ask(i);
            return true;
        }
        if e.views.iter().filter(|v| v.readback.is_some()).count() >= MOST {
            self.counters.requests_ignored += 1;
            return false;
        }
        e.next_mode = mode;
        let (program, inputs) = e.program_for(source);
        e.next_mode = None;
        let id = e.id();
        e.views.push(EffectView {
            id,
            view: u32::MAX,
            item,
            row: crate::shell::placements::NO_ROW,
            spatial: true,
            program: None,
            candidate: Some(program),
            report: None,
            cadence,
            started: now,
            ring: None,
            next_ring: None,
            ring_wait: None,
            front: None,
            work: None,
            stale: true,
            want: size,
            want_since: now,
            res_step: 0,
            hz_step: 0,
            rate: None,
            skips: 0,
            good: 0,
            last_start: 0,
            last_image: 0,
            shown: true,
            demand: false,
            area: f64::from(size[0]) * f64::from(size[1]),
            slot: None,
            prims: ArenaRange::EMPTY,
            prim_bounds: Rect::EMPTY,
            stats: Arc::new(EffectStats {
                res_pct: AtomicU32::new(100),
                ..EffectStats::default()
            }),
            material: None,
            slots: None,
            embed: None,
            inputs,
            readback: Some(Readback::new(now, report)),
        });
        e.readback_views = e.readback_views.saturating_add(1);
        let i = e.views.len() - 1;
        self.effect_programs_landed();
        self.effect_readback_ask(i);
        true
    }

    /// The last image read of `item`'s readback, and the view is asked for from now: it stays in
    /// demand, and a program that reads its time draws its next image. `None` for an item with
    /// no readback, and until the first image has been read.
    pub fn effect_readback(&mut self, item: ItemId) -> Option<Arc<EffectPixels>> {
        if self.spatial.effects.readback_views == 0 {
            return None;
        }
        let now = now_ns();
        let v = self
            .spatial
            .effects
            .views
            .iter_mut()
            .find(|v| v.readback.is_some() && v.item == item)?;
        v.shown = true;
        let rb = v.readback.as_mut()?;
        rb.asked = now;
        rb.pixels.clone()
    }

    /// Ends `item`'s readback: its ring and buffer retire past the slice that may use them.
    /// Whether there was one.
    pub fn hide_effect_readback(&mut self, item: ItemId) -> bool {
        if self.spatial.effects.readback_views == 0 {
            return false;
        }
        match self
            .spatial
            .effects
            .views
            .iter()
            .position(|v| v.readback.is_some() && v.item == item)
        {
            Some(i) => {
                self.remove_effect_view(i);
                true
            }
            None => false,
        }
    }

    /// Ends every readback whose item is not in `keep`.
    pub fn keep_effect_readbacks(&mut self, keep: &[ItemId]) {
        if self.spatial.effects.readback_views == 0 {
            return;
        }
        while let Some(i) = self
            .spatial
            .effects
            .views
            .iter()
            .position(|v| v.readback.is_some() && !keep.contains(&v.item))
        {
            self.remove_effect_view(i);
        }
    }

    /// The items with a readback now (tests, probes).
    pub fn effect_readbacks_shown(&self) -> Vec<ItemId> {
        self.spatial
            .effects
            .views
            .iter()
            .filter(|v| v.readback.is_some())
            .map(|v| v.item)
            .collect()
    }

    /// Readback view `i`'s ring and buffer asked of the worker where its wanted size has none:
    /// the ring once its program is ready (a first one is asked when the program lands), the
    /// buffer at once. Nothing without a device.
    fn effect_readback_ask(&mut self, i: usize) {
        if !matches!(self.gfx, Gfx::Vulkan(_)) {
            return;
        }
        let e = &mut self.spatial.effects;
        let Some(v) = e.views.get(i) else {
            return;
        };
        let want = v.want;
        let ring = v
            .ring_wait
            .map(|w| w.1)
            .or(v.next_ring.as_ref().map(|r| r.size))
            .or(v.ring.as_ref().map(|r| r.size));
        let held = v.readback.as_ref().and_then(|rb| {
            rb.buffer_wait
                .map(|w| w.1)
                .or(rb.buffer.as_ref().map(|b| b.2))
        });
        if v.program.is_some() && ring != Some(want) {
            e.ask_ring(i, want);
        }
        if held != Some(want) {
            let ticket = e.id();
            e.queue.push(Job::ReadBuffer { ticket, size: want });
            if let Some(rb) = e.views[i].readback.as_mut() {
                rb.buffer_wait = Some((ticket, want));
            }
        }
    }

    /// The worker made a buffer: it becomes its view's, the one it replaces retired past the
    /// slice that may still copy into it. A buffer no view waits for is dropped (never used).
    pub(super) fn effect_readback_buffer(
        &mut self,
        ticket: u64,
        size: [u32; 2],
        made: GpuResult<Buffer>,
    ) {
        let serial = self.serial;
        let Some(rb) = self
            .spatial
            .effects
            .views
            .iter_mut()
            .filter_map(|v| v.readback.as_mut())
            .find(|rb| rb.buffer_wait.is_some_and(|w| w.0 == ticket))
        else {
            return;
        };
        rb.buffer_wait = None;
        let buffer = match made {
            Ok(b) => b,
            Err(err) => {
                eprintln!("lince-stage: an effect's read-back buffer could not be made: {err}");
                return;
            }
        };
        if let Some((old, _, _)) = rb.buffer.replace((buffer, ticket, size)) {
            self.spatial.retired.push((serial, Box::new(old)));
        }
    }

    /// Once a turn while readback views exist: those not asked for in [`EXPIRE_NS`] go; then,
    /// with no slice in flight, the first view whose front image has no copy yet gets one, in a
    /// slice of its own. Whether anything changed.
    pub(super) fn effect_readback_turn(&mut self, now: Ns) -> bool {
        let mut changed = false;
        while let Some(i) = self.spatial.effects.views.iter().position(|v| {
            v.readback
                .as_ref()
                .is_some_and(|rb| now.saturating_sub(rb.asked) >= EXPIRE_NS)
        }) {
            self.remove_effect_view(i);
            changed = true;
        }
        let e = &self.spatial.effects;
        if e.in_flight.is_some() || e.unavailable {
            return changed;
        }
        let due = e.views.iter().position(|v| {
            let (Some(rb), Some(ring), Some(_)) = (v.readback.as_ref(), v.ring.as_ref(), v.front)
            else {
                return false;
            };
            rb.in_demand(now)
                && rb.copied != rb.images
                && rb.buffer.as_ref().is_some_and(|b| b.2 == ring.size)
        });
        match due {
            Some(i) => self.effect_readback_slice(i, now) || changed,
            None => changed,
        }
    }

    /// Records and submits the slice that copies readback view `i`'s front image into its
    /// buffer: within one slice's worst case and the room before every output's next frame, its
    /// estimate within the effects' budget (a full bucket lets it past, as a first tile).
    /// Whether it was submitted.
    fn effect_readback_slice(&mut self, i: usize, now: Ns) -> bool {
        if !matches!(self.gfx, Gfx::Vulkan(_)) {
            return false;
        }
        let cost = *self
            .spatial
            .effects
            .cost
            .get_or_insert_with(|| device_cost(self.gfx.gpu()));
        let period = self.effects_period();
        self.spatial.effects.budget.refill(now, period);
        let (est_room, first_free) = self.spatial.effects.budget.room(period);
        let Some(px) = self
            .spatial
            .effects
            .views
            .get(i)
            .and_then(|v| v.ring.as_ref())
            .and_then(|r| u64::from(r.size[0]).checked_mul(u64::from(r.size[1])))
        else {
            return false;
        };
        let per_px = cost.ns_per_px.max(0.0);
        let est = cost.ns_per_draw.max(0.0) + px as f64 * per_px;
        let worst = cost.ns_per_draw.max(0.0)
            + (px as f64).max(cost.min_px.clamp(0.0, TILE_MAX_PX as f64)) * per_px;
        let room = if room_rule() {
            self.effect_room(now)
        } else {
            f64::MAX
        };
        if worst > SLICE_WORST_NS.min(room) || (est > est_room && !first_free) {
            return false;
        }
        let serial = self.take_serial();
        let Stage { gfx, spatial, .. } = self;
        let Gfx::Vulkan(vk) = gfx else {
            return false;
        };
        let VulkanGfx { frames, gpu, .. } = &mut **vk;
        let e = &mut spatial.effects;
        let enc = match frames.begin_slice(serial) {
            Ok(enc) => enc,
            Err(GpuError::Missing(why)) => {
                eprintln!("lince-stage: effects run on no slice on this device: {why}");
                e.unavailable = true;
                for v in &e.views {
                    v.stats.state.store(3, Ordering::Relaxed);
                }
                return false;
            }
            Err(GpuError::Exhausted(_)) => {
                e.stats.skipped_slot += 1;
                return false;
            }
            Err(err) => {
                eprintln!("lince-stage: an effect read-back could not begin: {err}");
                return false;
            }
        };
        let (dev, cb) = (&gpu.shared.device, enc.cb());
        let Some(v) = e.views.get(i) else {
            return false;
        };
        let (Some(rb), Some(ring), Some(front)) = (v.readback.as_ref(), v.ring.as_ref(), v.front)
        else {
            return false;
        };
        let Some((buffer, ticket, _)) = rb.buffer.as_ref() else {
            return false;
        };
        if !effect_read(dev, cb, ring, front, buffer) {
            return false;
        }
        let copy = CopyOut {
            view: v.id,
            image: rb.images,
            size: ring.size,
            buffer: *ticket,
            report: rb.front,
        };
        let ticket = match enc.submit() {
            Ok(t) => t,
            Err(err) => {
                eprintln!("lince-stage: an effect read-back could not be submitted: {err}");
                return false;
            }
        };
        if let Some(rb) = e.views[i].readback.as_mut() {
            rb.copied = copy.image;
        }
        e.budget.tokens -= est;
        e.room_misses = 0;
        e.stats.alone += 1;
        e.stats.worst_ns_max = e.stats.worst_ns_max.max(worst as u64);
        e.stats.est_ns_sum += est as u64;
        e.in_flight = Some(InFlight {
            ticket,
            est_ns: est,
            worst_ns: worst,
            draw_ns: cost.ns_per_draw,
            tile_ns: cost.ns_per_tile,
            draws: Vec::new(),
            _pipes: Vec::new(),
            copy: Some(copy),
        });
        self.gpu_queue
            .submitted(now, est.min(u32::MAX as f64) as u32);
        self.effect_poll(now);
        true
    }

    /// A copy slice completed: its buffer's bytes become the view's pixels — if the view is
    /// still there and the buffer is still the one the slice copied into.
    pub(super) fn effect_readback_done(&mut self, copy: CopyOut) {
        let Some(rb) = self
            .spatial
            .effects
            .views
            .iter_mut()
            .find(|v| v.id == copy.view)
            .and_then(|v| v.readback.as_mut())
        else {
            return;
        };
        let Some((buffer, ticket, size)) = rb.buffer.as_ref() else {
            return;
        };
        if *ticket != copy.buffer || *size != copy.size {
            return;
        }
        let Some(bytes) = effect_read_bytes(copy.size)
            .filter(|b| *b > 0 && *b <= BYTES_MAX && *b <= buffer.size())
            .and_then(|b| usize::try_from(b).ok())
        else {
            return;
        };
        let mut rgba = vec![0u8; bytes];
        if let Err(err) = buffer.read_into(0, &mut rgba) {
            eprintln!("lince-stage: an effect's read-back could not be read: {err}");
            return;
        }
        rb.pixels = Some(Arc::new(EffectPixels {
            size: copy.size,
            report: copy.report,
            serial: copy.image,
            rgba: rgba.into(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_readback_image_is_small_and_its_bytes_are_bounded() {
        assert_eq!(size_of_image([0, 100_000]), [SIDE_MIN, SIDE_MAX]);
        assert_eq!(size_of_image([120, 90]), [120, 90]);
        assert_eq!(effect_read_bytes([SIDE_MAX, SIDE_MAX]), Some(BYTES_MAX));
        assert_eq!(BYTES_MAX, 262_144);
        assert_eq!(effect_read_bytes([u32::MAX, u32::MAX]), None);
    }

    #[test]
    fn a_view_is_in_demand_while_asked_for_and_its_images_are_named_by_their_program() {
        let mut rb = Readback::new(1_000, Some((7, 1)));
        assert!(rb.in_demand(1_000 + LEASE_NS - 1) && !rb.in_demand(1_000 + LEASE_NS));
        rb.landed();
        rb.swapped(true);
        assert_eq!((rb.images, rb.front), (1, Some((7, 1))));
        rb.given = Some((7, 2));
        rb.swapped(true);
        assert_eq!(rb.front, Some((7, 1)));
        rb.landed();
        rb.swapped(false);
        assert_eq!((rb.images, rb.front), (3, None));
        rb.swapped(true);
        assert_eq!(rb.front, Some((7, 2)));
        assert_ne!(rb.copied, rb.images, "a copy is owed");
    }

    #[test]
    fn without_the_gate_nothing_is_read_back() {
        if effect_readbacks() {
            return;
        }
        assert!(!lince_wire::unvalidated::allows(
            lince_wire::unvalidated::path::EFFECT_READBACK
        ));
    }
}
