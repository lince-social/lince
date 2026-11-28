//! Media streams on the Stage: moving pictures in an image slot (design: `05l` §2 and §11,
//! `02d` §8.2 "Media and embedded content", `04c` C7 point 3; the contract is
//! `lince_wire::media` and `ShellRequest::Stream`; written by the Media workstream, decisions in
//! `crates/av/DECISIONS.md` from MD-15).
//!
//! ```text
//! Stream { slot, source }        the stream's frames are what image slot `slot` shows, where
//!         │                      `Image` prims name it (as they name a picture's slot)
//!         ▼
//! a frame is published           (the Stage's wake) its layout is seen: a texture, and upload
//!         │                      memories granted; its time on the source's clock gives the
//!         ▼                      vblank it belongs to: the output wakes one refresh before it
//! compose, the views built       what shows the slot on this output (Live, on screen) is the
//!         │                      producer's "shown"; the newest frame due at this frame's
//!         ▼                      presentation time is latched, older ones go straight back
//! record                         one buffer → image copy of the frame's damaged rectangle; the
//!         │                      slot's record names the texture from its first copy on
//!         ▼
//! the frame completes            the memory goes back to the producer (G5)
//! nothing shows it for 2 s       rest: the texture and every memory are released
//! ```
//!
//! **The displayed size** (MD-30). What shows a slot also says how large its chunk is drawn, in
//! device px; the producer is told with the first "shown" and again once the size has stayed the
//! same for `SIZE_SETTLE_NS`, in steps, and decodes for it. When its frames change layout the
//! stream has two textures for a moment: the slot's record keeps naming the one a frame was
//! latched into last, whose queued frames are still shown at their times, until the first frame
//! of the new layout is latched. A change of size never shows an empty slot.
//!
//! The Stage never waits on a producer: everything here is a ring pop, an atomic load or a
//! table write, bounded by the three memories a stream has in circulation. With no stream
//! attached every hook is one branch.

use super::Stage;
use super::windows::UploadMem;
use crate::geom::Rect;
use crate::gpu::{FrameEncoder, GpuError, GpuResult, TexCopy};
use crate::host::Host;
use crate::scene::drawlist::owner_world_rect;
use crate::scene::types::SurfaceGpu;
use crate::shell::placements::Row;
use crate::surfaces::drm_format;
use crate::time::{Ns, now_ns};
use lince_wire::Lod;
use lince_wire::gpu::slots;
use lince_wire::media::{DUE_SLACK_NS, FrameMemory, Layout, MEMORIES, MediaNs, Memory, PixelFormat, REST_NS, SIZE_SETTLE_NS, StreamSource, fits, next_shown_size, union};
use std::any::Any;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

/// The output whose clock carries a hidden stream's rest (no output shows it any more).
const CARRIER: usize = 0;

/// Upload memory a producer fills. Whatever thread drops it, the memory goes home through a
/// channel and is released on the Stage thread.
struct Mem {
    mem: Option<UploadMem>,
    home: mpsc::Sender<UploadMem>,
    /// `StageStatus::stream_bytes`: frame memory made and not yet let go.
    bytes: Arc<AtomicU64>,
}

impl FrameMemory for Mem {
    fn bytes_mut(&mut self) -> &mut [u8] {
        match self.mem.as_mut() {
            Some(m) => m.bytes_mut(),
            None => &mut [],
        }
    }

    fn len(&self) -> usize {
        self.mem.as_ref().map_or(0, |m| m.len())
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any + Send> {
        self
    }
}

impl Drop for Mem {
    fn drop(&mut self) {
        if let Some(mem) = self.mem.take() {
            self.bytes.fetch_sub(mem.len() as u64, Ordering::Relaxed);
            // With the Stage gone the memory is released here: its device outlives it.
            let _ = self.home.send(mem);
        }
    }
}

/// A frame latched whose damaged rectangle waits to be copied into its texture.
struct Copy {
    mem: Box<Mem>,
    rect: [u32; 4],
    /// The texture the frame goes into, and the frame's layout (the texture's).
    tex: u32,
    layout: Layout,
}

/// A memory a frame in flight reads.
struct Busy {
    serial: u64,
    mem: Box<Mem>,
    /// The rectangle its copy read, and where it went.
    rect: [u32; 4],
    tex: u32,
    layout: Layout,
}

struct Stream {
    slot: u32,
    source: StreamSource,
    /// The stream's newest layout.
    layout: Option<Layout>,
    /// The texture of the newest layout (0: none: not made yet, at rest, or it could not be
    /// made).
    tex: u32,
    /// What the slot's record names: the texture a frame was latched into last (0: nothing),
    /// and its layout. While a new layout has no frame yet, it is the texture of the one before.
    shown_tex: u32,
    shown_layout: Option<Layout>,
    /// Bytes of each memory granted for the newest layout, and how many are in circulation.
    granted: usize,
    alive: usize,
    copy: Option<Copy>,
    /// Memories frames in flight read.
    busy: VecDeque<Busy>,
    /// Outputs that show the slot: a bit each.
    shown_on: u32,
    /// The box the slot's chunk is drawn in on each output that shows it, in device px
    /// (`[0, 0]`: not known there: a view in 3D).
    drawn_on: Vec<(u8, [u32; 2])>,
    /// The largest of them; `None`: not known on one of them, or nothing shows it.
    drawn: Option<[u32; 2]>,
    /// Since when `drawn` has been what it is.
    drawn_since: Ns,
    /// The displayed size the producer was told.
    sent: Option<[u32; 2]>,
    /// Since when nothing shows it; `None` while something does and once it is at rest.
    hidden_since: Option<Ns>,
    /// The time of the queued frame the outputs' wakes were last armed for.
    armed_for: Option<Ns>,
    latched: u64,
    last_pts: Option<MediaNs>,
    wakes: u64,
}

/// What the Stage holds for a stream (`Stage::stream_probe`): tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamProbe {
    pub layout: Option<Layout>,
    /// The texture of its newest layout; 0 for none.
    pub tex: u32,
    /// The texture the slot's record names (0: nothing): `tex`, or the one of the layout before
    /// until the first frame of the newest is latched.
    pub shown_tex: u32,
    /// The box its chunk is drawn in, device px (the largest over what shows it), and the size
    /// its producer was told.
    pub drawn: Option<[u32; 2]>,
    pub size: Option<[u32; 2]>,
    /// Outputs that show its slot: a bit each.
    pub shown_on: u32,
    pub resting: bool,
    /// Frames latched so far, and the time of the last one.
    pub latched: u64,
    pub last_pts: Option<MediaNs>,
    /// Frames published and not yet latched.
    pub queued: usize,
    /// Upload memories in circulation.
    pub memories: usize,
    /// Wakes armed for frames not yet due.
    pub wakes: u64,
    /// The producer's end is gone.
    pub ended: bool,
}

/// The media streams attached to image slots.
pub(crate) struct Streams {
    list: Vec<Stream>,
    home_tx: mpsc::Sender<UploadMem>,
    home_rx: mpsc::Receiver<UploadMem>,
    /// Scratch: the chunks that name a slot.
    places: Vec<(Row, Rect)>,
    /// Scratch: memories a call handed back for release.
    unused: Vec<Memory>,
    /// A frame's copy reported the device lost: every stream ends at the next turn.
    lost: bool,
}

impl Default for Streams {
    fn default() -> Self {
        let (home_tx, home_rx) = mpsc::channel();
        Streams { list: Vec::new(), home_tx, home_rx, places: Vec::new(), unused: Vec::new(), lost: false }
    }
}

impl std::fmt::Debug for Streams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Streams").field("streams", &self.list.len()).finish_non_exhaustive()
    }
}

/// The DRM format a stream's texture is made as.
fn fourcc(format: PixelFormat) -> u32 {
    match format {
        PixelFormat::Rgbx8 => drm_format::XBGR8888,
        PixelFormat::Rgba8 => drm_format::ABGR8888,
        PixelFormat::Bgrx8 => drm_format::XRGB8888,
        PixelFormat::Bgra8 => drm_format::ARGB8888,
    }
}

/// A latched frame's memory as the Stage made it; a memory of another make is dropped.
fn own(mem: Memory) -> Option<Box<Mem>> {
    mem.into_any().downcast::<Mem>().ok()
}

impl Streams {
    /// A producer sent something the Stage has not looked at. Part of the loop's re-check after
    /// it arms its wake.
    pub(crate) fn has_mail(&self) -> bool {
        (self.lost && !self.list.is_empty()) || self.list.iter().any(|s| s.source.has_mail())
    }

    /// The device is lost (a copy said so, or a test does): the streams end at the next turn.
    pub(crate) fn lose(&mut self) {
        self.lost = true;
    }

    /// A latched frame waits for its copy.
    pub(crate) fn has_copies(&self) -> bool {
        self.list.iter().any(|s| s.copy.is_some())
    }

    /// Records the copies of the frames latched: one rectangle each, from the frame's memory into
    /// the stream's texture. The memory is busy until `serial` completes.
    pub(crate) fn record(&mut self, enc: &mut FrameEncoder<'_>, serial: u64) -> GpuResult<()> {
        for s in &mut self.list {
            let Some(copy) = s.copy.take() else {
                continue;
            };
            // Only into a texture the stream still has, of the layout the frame is of: one that
            // went meanwhile (the stream rested, or its layout was replaced) is never written,
            // and a rectangle never reaches a texture of another size.
            let live = copy.tex != 0 && ((copy.tex == s.tex && Some(copy.layout) == s.layout) || (copy.tex == s.shown_tex && Some(copy.layout) == s.shown_layout));
            if let Some(UploadMem::Gpu(buf)) = copy.mem.mem.as_ref()
                && live
            {
                // The rectangle lies inside the frame's layout (the exchange cuts it), whose
                // sides are at most 8,192: nothing here can overflow.
                let [x, y, w, h] = copy.rect;
                let width = copy.layout.size()[0];
                let src = (u64::from(y) * u64::from(width) + u64::from(x)) * 4;
                let region = TexCopy { src, row_texels: width, x, y, w, h };
                if w != 0
                    && h != 0
                    && let Err(e) = enc.upload_texture(copy.tex, buf, &[region])
                {
                    s.copy = Some(copy);
                    self.lost |= matches!(e, GpuError::Vk(ash::vk::Result::ERROR_DEVICE_LOST, _));
                    return Err(e);
                }
            }
            s.busy.push_back(Busy { serial, mem: copy.mem, rect: copy.rect, tex: copy.tex, layout: copy.layout });
        }
        Ok(())
    }

    /// With no GPU the copies "happen" at once; the memories are busy until `serial`.
    pub(crate) fn record_null(&mut self, serial: u64) {
        for s in &mut self.list {
            if let Some(copy) = s.copy.take() {
                s.busy.push_back(Busy { serial, mem: copy.mem, rect: copy.rect, tex: copy.tex, layout: copy.layout });
            }
        }
    }

    /// Frame `serial` was given up before it was submitted: its copies are recorded again by the
    /// next frame.
    pub(crate) fn requeue(&mut self, serial: u64) {
        for s in &mut self.list {
            while s.busy.back().is_some_and(|b| b.serial == serial) {
                let Some(given_up) = s.busy.pop_back() else {
                    break;
                };
                match s.copy.take() {
                    // A newer frame was latched meanwhile. Of the same texture, it carries this
                    // one's rectangle too; of another (a new layout), the texture this copy was
                    // for is no longer shown and nothing is owed.
                    Some(newer) => {
                        let rect = if newer.tex == given_up.tex { union(given_up.rect, newer.rect) } else { newer.rect };
                        s.copy = Some(Copy { rect, ..newer });
                        s.busy.push_back(Busy { serial: serial.saturating_sub(1), ..given_up });
                        break;
                    }
                    None => s.copy = Some(Copy { mem: given_up.mem, rect: given_up.rect, tex: given_up.tex, layout: given_up.layout }),
                }
            }
        }
    }

    /// Releases the upload memories that came home.
    fn release_home(&mut self) {
        while self.home_rx.try_recv().is_ok() {}
    }
}

impl<H: Host> Stage<H> {
    /// `ShellRequest::Stream`: image slot `slot` shows the frames of `source` from now on. A
    /// stream already there is replaced; a picture in the slot is no longer shown.
    pub(crate) fn attach_stream(&mut self, slot: u32, mut source: StreamSource) {
        // A slot outside Content's range, or a device that is lost: the stream is not taken, and
        // its producer learns that nobody holds it.
        if !(slots::SURFACE..slots::SURFACE_END).contains(&slot) || self.surfaces.media.lost {
            self.counters.requests_ignored += 1;
            return;
        }
        self.detach_stream(slot);
        // The table covers the slot from now on: a prim that names it reads "nothing".
        self.tables.surfaces.write(slot, SurfaceGpu::default());
        source.bind(self.links.wake.clone());
        self.surfaces.media.list.push(Stream {
            slot,
            source,
            layout: None,
            tex: 0,
            shown_tex: 0,
            shown_layout: None,
            granted: 0,
            alive: 0,
            copy: None,
            busy: VecDeque::new(),
            shown_on: 0,
            drawn_on: Vec::new(),
            drawn: None,
            drawn_since: 0,
            sent: None,
            hidden_since: Some(now_ns()),
            armed_for: None,
            latched: 0,
            last_pts: None,
            wakes: 0,
        });
        // What shows the slot now, on every output: a chunk that names it may be there already.
        let i = self.surfaces.media.list.len() - 1;
        for o in 0..self.outputs.len() {
            self.stream_shown(i, o);
        }
        self.stream_mail(i);
        self.media_arm(now_ns());
    }

    /// The stream of `slot`, if any, ends: its texture and memories go, the slot shows nothing,
    /// and its producer learns that nobody holds the stream. `ShellRequest::DropImage`.
    pub(crate) fn detach_stream(&mut self, slot: u32) {
        let Some(i) = self.surfaces.media.list.iter().position(|s| s.slot == slot) else {
            return;
        };
        let s = self.surfaces.media.list.swap_remove(i);
        if s.tex != 0 {
            self.gfx.drop_texture(s.tex);
        }
        if s.shown_tex != 0 {
            if s.shown_tex != s.tex {
                self.gfx.drop_texture(s.shown_tex);
            }
            self.tables.surfaces.write(slot, SurfaceGpu::default());
            self.damage_image_slot(slot);
        }
        // Its memories (queued, latched, read by frames in flight: no copy command outlives the
        // frames, which keep their buffers) and its end of the exchange go with it.
        drop(s);
        self.surfaces.media.release_home();
    }

    /// Every stream ends: the Stage stops, or its device is lost.
    pub(crate) fn stop_media(&mut self) {
        while let Some(slot) = self.surfaces.media.list.last().map(|s| s.slot) {
            self.detach_stream(slot);
        }
        self.surfaces.media.release_home();
    }

    /// What the Stage holds for the stream of `slot`: tests.
    pub fn stream_probe(&self, slot: u32) -> Option<StreamProbe> {
        let s = self.surfaces.media.list.iter().find(|s| s.slot == slot)?;
        Some(StreamProbe { layout: s.layout, tex: s.tex, shown_tex: s.shown_tex, drawn: s.drawn, size: s.sent, shown_on: s.shown_on, resting: s.source.resting(), latched: s.latched, last_pts: s.last_pts, queued: s.source.queued(), memories: s.alive, wakes: s.wakes, ended: s.source.producer_gone() })
    }

    /// Producers sent frames, layouts, seeks: taken with the other mail of a turn. Returns
    /// whether anything arrived.
    pub(crate) fn on_media(&mut self) -> bool {
        if self.surfaces.media.list.is_empty() {
            return false;
        }
        self.surfaces.media.release_home();
        if self.surfaces.media.lost {
            self.stop_media();
            return true;
        }
        let mut any = false;
        for i in 0..self.surfaces.media.list.len() {
            if self.surfaces.media.list[i].source.has_mail() {
                any = true;
                self.stream_mail(i);
            }
        }
        if any {
            self.media_arm(now_ns());
        }
        any
    }

    /// Takes what stream `i`'s producer sent: frames into its queue, a new layout into a texture
    /// and memories.
    fn stream_mail(&mut self, i: usize) {
        let media = &mut self.surfaces.media;
        let s = &mut media.list[i];
        let unused = &mut media.unused;
        let layout = s.source.poll(&mut |m| unused.push(m));
        // A memory of the current size that came back for good is no longer in circulation.
        for mem in media.unused.drain(..) {
            if mem.len() == s.granted {
                s.alive = s.alive.saturating_sub(1);
            }
        }
        if let Some(layout) = layout {
            // The frames queued of the layout before are still shown at their times, into the
            // texture the slot's record names; the new layout gets a texture of its own
            // (`stream_supply`), which the record names from its first frame on. A texture
            // nothing was latched into goes at once.
            s.layout = Some(layout);
            if s.tex != 0 && s.tex != s.shown_tex {
                self.gfx.drop_texture(s.tex);
            }
            s.tex = 0;
            if !fits(s.granted, layout.bytes()) {
                // The memories in circulation do not serve it: they come back as they surface.
                (s.granted, s.alive) = (layout.bytes(), 0);
            }
        }
        self.stream_supply(i);
    }

    /// A shown stream has its texture and its memories; one at rest, or not shown yet, has none.
    fn stream_supply(&mut self, i: usize) {
        let s = &mut self.surfaces.media.list[i];
        let Some(layout) = s.layout else {
            return;
        };
        if s.shown_on == 0 || s.source.resting() || s.source.producer_gone() {
            return;
        }
        if s.tex == 0 {
            let [w, h] = layout.size();
            match self.gfx.create_owned(w, h, fourcc(layout.format())) {
                Ok(tex) => s.tex = tex,
                // No texture (the array is full, the device refused): the stream shows nothing,
                // and its producer is given no memory to fill.
                Err(_) => return,
            }
        }
        while s.alive < MEMORIES {
            let Ok(mem) = self.gfx.upload_mem(s.granted) else {
                break;
            };
            self.status.stream_bytes.fetch_add(mem.len() as u64, Ordering::Relaxed);
            s.source.grant(Box::new(Mem { mem: Some(mem), home: self.surfaces.media.home_tx.clone(), bytes: self.status.stream_bytes.clone() }));
            s.alive += 1;
        }
    }

    /// Whether anything shows stream `i`'s slot on output `o`, and how large, judged with the
    /// views as they are: a chunk that names the slot, in an item drawn Live by a view of that
    /// output, with its box on screen; its size is the chunk's own box by the placement's scale
    /// and the view's (it does not depend on where the item is). Tells the producer when the
    /// answer over all outputs changes; the size it is told follows in `media_arm`, once it has
    /// settled.
    fn stream_shown(&mut self, i: usize, o: usize) {
        let Stage { surfaces, items, shell, outputs, spatial, .. } = self;
        let slot = surfaces.media.list[i].slot;
        surfaces.media.places.clear();
        super::images::chunks_naming(&mut surfaces.images.chunks, items, slot, &mut surfaces.media.places);
        let pl = &shell.placements;
        // Shown here; the largest box a flat view draws it in; a view in 3D shows it too.
        let (mut shown, mut largest, mut unknown) = (false, [0u32; 2], false);
        if o < outputs.len() {
            for &(row, bounds) in &surfaces.media.places {
                let Some(ws) = shell.workspaces.get(pl.workspace[row as usize] as usize) else {
                    continue;
                };
                for &v in &ws.shown_by {
                    let view = &shell.views[v as usize];
                    if view.output as usize != o || view.level_of(row) != Lod::Live {
                        continue;
                    }
                    // A view in 3D shows what it draws Live, at a size not known here.
                    if spatial.view(v).is_some() {
                        (shown, unknown) = (true, true);
                        continue;
                    }
                    // A flat one shows what lies on its target.
                    if view.device_rect(&owner_world_rect(pl, row, &bounds), 0).intersect(&view.target).is_empty() {
                        continue;
                    }
                    shown = true;
                    let k = f64::from(pl.resolved[row as usize].scale) * view.px_per_unit();
                    let side = |a: f32, b: f32| (f64::from((b - a).max(0.0)) * k).round().clamp(1.0, 32_768.0) as u32;
                    let size = [side(bounds.x0, bounds.x1), side(bounds.y0, bounds.y1)];
                    largest = [largest[0].max(size[0]), largest[1].max(size[1])];
                }
            }
        }
        let s = &mut surfaces.media.list[i];
        let before = s.shown_on;
        // An output that is gone shows nothing.
        let alive = if outputs.len() >= 32 { u32::MAX } else { (1u32 << outputs.len()) - 1 };
        s.shown_on &= alive;
        s.drawn_on.retain(|(out, _)| usize::from(*out) < outputs.len() && usize::from(*out) != o);
        if o < 32 {
            if shown {
                s.shown_on |= 1 << o;
                s.drawn_on.push((o as u8, if unknown { [0, 0] } else { largest }));
            } else {
                s.shown_on &= !(1 << o);
            }
        }
        // The largest box over the outputs that show it; not known when one of them does not
        // know.
        let drawn = if s.drawn_on.is_empty() || s.drawn_on.iter().any(|(_, size)| *size == [0, 0]) {
            None
        } else {
            Some(s.drawn_on.iter().fold([0u32; 2], |m, (_, size)| [m[0].max(size[0]), m[1].max(size[1])]))
        };
        if drawn != s.drawn {
            (s.drawn, s.drawn_since) = (drawn, now_ns());
        }
        if (before == 0) == (s.shown_on == 0) {
            return;
        }
        if s.shown_on != 0 {
            // Shown: the producer is told the size with it, so a decoder that starts now starts
            // at that size.
            s.hidden_since = None;
            s.sent = next_shown_size(s.sent, s.drawn);
            s.source.set_shown(true, s.sent);
            self.stream_supply(i);
        } else {
            s.hidden_since = Some(now_ns());
            s.source.set_shown(false, s.sent);
        }
    }

    /// Compose, once this frame's views are built: what shows each stream on output `o`, and the
    /// frames due when this frame is presented.
    pub(crate) fn media_frame(&mut self, o: usize, t_present: Ns) {
        if self.surfaces.media.list.is_empty() {
            return;
        }
        for i in 0..self.surfaces.media.list.len() {
            self.stream_shown(i, o);
            if o < 32 && self.surfaces.media.list[i].shown_on & (1 << o) != 0 {
                self.stream_latch(i, t_present);
            }
        }
        self.media_arm(now_ns());
    }

    /// Latches the newest frame of stream `i` that is due at `t_present`: it waits for its copy
    /// into the texture of its layout, the slot's record names that texture, and the chunks that
    /// name the slot are damaged.
    fn stream_latch(&mut self, i: usize, t_present: Ns) {
        let media = &mut self.surfaces.media;
        let s = &mut media.list[i];
        if s.tex == 0 && s.shown_tex == 0 {
            return;
        }
        let unused = &mut media.unused;
        let latched = s.source.latch(t_present, &mut |m| unused.push(m));
        for mem in media.unused.drain(..) {
            if mem.len() == s.granted {
                s.alive = s.alive.saturating_sub(1);
            }
        }
        let Some(frame) = latched else {
            return;
        };
        (s.latched, s.last_pts, s.armed_for) = (s.latched + 1, Some(frame.pts), None);
        // The texture the frame is of: the newest layout's, or the one shown (the layout
        // before, whose queued frames are still due).
        let target = if Some(frame.layout) == s.layout && s.tex != 0 {
            s.tex
        } else if Some(frame.layout) == s.shown_layout {
            s.shown_tex
        } else {
            0
        };
        if target == 0 {
            // No texture for it (it could not be made, or nothing of its layout was ever
            // shown): the frame is dropped.
            if let Err(mem) = s.source.give_back(frame.mem)
                && mem.len() == s.granted
            {
                s.alive = s.alive.saturating_sub(1);
            }
            return;
        }
        let Some(mem) = own(frame.mem) else {
            s.alive = s.alive.saturating_sub(1);
            return;
        };
        let mut rect = frame.damage;
        // A frame latched before and never copied (its frame was given up): its memory is free;
        // its rectangle is owed when it is of the same texture, and nothing is when its texture
        // is the one being replaced.
        if let Some(older) = s.copy.take() {
            if older.tex == target {
                rect = union(rect, older.rect);
            }
            if let Err(mem) = s.source.give_back(older.mem)
                && mem.len() == s.granted
            {
                s.alive = s.alive.saturating_sub(1);
            }
        }
        s.copy = Some(Copy { mem, rect, tex: target, layout: frame.layout });
        let slot = s.slot;
        if s.shown_tex != target {
            // The first frame of this layout: the record names its texture from now on, and the
            // texture shown until now goes (the frames that drew it keep it until they are done).
            let old = std::mem::replace(&mut s.shown_tex, target);
            s.shown_layout = Some(frame.layout);
            let record = SurfaceGpu::new(target, 0, frame.layout.size(), 1, SurfaceGpu::UV_IDENTITY);
            self.tables.surfaces.write(slot, record);
            if old != 0 {
                self.gfx.drop_texture(old);
            }
        }
        self.damage_image_slot(slot);
    }

    /// Frame `serial` completed: the memories its copies read go back to their producers.
    pub(crate) fn media_completed(&mut self, serial: u64) {
        for s in &mut self.surfaces.media.list {
            while s.busy.front().is_some_and(|b| b.serial <= serial) {
                if let Some(done) = s.busy.pop_front()
                    && let Err(mem) = s.source.give_back(done.mem)
                    && mem.len() == s.granted
                {
                    s.alive = s.alive.saturating_sub(1);
                }
            }
        }
    }

    /// A wake fired on output `o` (a frame's time is near, or a hidden stream's rest is due).
    pub(crate) fn media_wake(&mut self, _o: usize, now: Ns) {
        if !self.surfaces.media.list.is_empty() {
            self.media_arm(now);
        }
    }

    /// For every stream: its next queued frame makes the outputs that show it compose for the
    /// vblank the frame belongs to (damaged now when that is the next one, a wake one refresh
    /// before it otherwise); a stream nothing has shown for `REST_NS` is put to rest.
    fn media_arm(&mut self, now: Ns) {
        for i in 0..self.surfaces.media.list.len() {
            let media = &mut self.surfaces.media;
            let s = &mut media.list[i];
            if s.shown_on == 0 {
                let Some(since) = s.hidden_since else {
                    continue;
                };
                let at = since.saturating_add(REST_NS);
                if now < at {
                    self.media_wake_at(CARRIER, now, at);
                    continue;
                }
                // At rest: everything held for it goes; it starts whole when it is next shown.
                s.hidden_since = None;
                let unused = &mut media.unused;
                s.source.rest(&mut |m| unused.push(m));
                media.unused.clear();
                (s.copy, s.alive, s.armed_for) = (None, 0, None);
                s.drawn_on.clear();
                s.drawn = None;
                if s.tex != 0 {
                    self.gfx.drop_texture(s.tex);
                }
                if s.shown_tex != 0 {
                    if s.shown_tex != s.tex {
                        self.gfx.drop_texture(s.shown_tex);
                    }
                    let slot = s.slot;
                    self.tables.surfaces.write(slot, SurfaceGpu::default());
                    self.damage_image_slot(slot);
                }
                let s = &mut self.surfaces.media.list[i];
                (s.tex, s.shown_tex, s.shown_layout) = (0, 0, None);
                continue;
            }
            // The displayed size, once it has stayed the same for a while: a zoom under way
            // restarts no decoder.
            let want = next_shown_size(s.sent, s.drawn);
            if want != s.sent {
                let at = s.drawn_since.saturating_add(SIZE_SETTLE_NS);
                if now >= at {
                    s.sent = want;
                    s.source.set_shown(true, want);
                } else {
                    let o = s.shown_on.trailing_zeros() as usize;
                    self.media_wake_at(o, now, at);
                }
            }
            let media = &mut self.surfaces.media;
            let s = &mut media.list[i];
            let unused = &mut media.unused;
            let due = s.source.next_due(&mut |m| unused.push(m));
            for mem in media.unused.drain(..) {
                if mem.len() == s.granted {
                    s.alive = s.alive.saturating_sub(1);
                }
            }
            let Some(due) = due else {
                s.armed_for = None;
                continue;
            };
            let (slot, shown_on, first) = (s.slot, s.shown_on, s.armed_for != Some(due));
            s.armed_for = Some(due);
            let mut damage = false;
            let mut woke = false;
            for o in 0..self.outputs.len().min(32) {
                if shown_on & (1 << o) == 0 {
                    continue;
                }
                let clock = &self.outputs[o].clock;
                // The frame belongs to the first vblank whose picture is presented at or after
                // its time. Damage arms the output for the next vblank it can still make, so it
                // comes one refresh before that one and no sooner: a frame composed earlier
                // would draw the old picture again for nothing.
                let vblank = clock.vblank_at_or_after(due.saturating_sub(clock.present_latency_ns.saturating_add(DUE_SLACK_NS as u64)));
                let at = vblank.saturating_sub(clock.period_ns);
                if now >= at {
                    damage = true;
                } else {
                    self.media_wake_at(o, now, at);
                    woke = true;
                }
            }
            if damage {
                self.damage_image_slot(slot);
            }
            if woke && first {
                self.surfaces.media.list[i].wakes += 1;
            }
        }
    }

    /// Output `o` wakes at `at` although nothing is damaged yet.
    fn media_wake_at(&mut self, o: usize, now: Ns, at: Ns) {
        if let Some(out) = self.outputs.get_mut(o) {
            let action = out.clock.request_wake(now, at);
            super::set_timer(&out.timer, action);
        }
    }
}
