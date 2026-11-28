//! Media streams on the Stage with no GPU (`stage::media`; the contract is `lince_wire::media`;
//! `crates/av/DECISIONS.md` MD-15–MD-19). The test plays Content (a chunk whose `Image` prim
//! names the stream's slot) and the producer (a `StreamWriter` it fills and publishes).
//!
//! - the frame shown is the newest one due on the source's clock when the Stage's frame is
//!   presented, one composed frame per frame latched;
//! - nothing shows the slot: the producer is told, nothing is latched or composed, and after
//!   two seconds the stream is at rest with no texture and no memory;
//! - a frame not yet due arms one wake, and nothing is composed before its time;
//! - at rest the Stage's loop does not wake;
//! - the Stage stopping, a lost device and `DropImage` end streams and release their memory;
//! - a new layout keeps the picture before it in the slot until its first frame (MD-30);
//! - the producer is told the displayed size with "shown", and again once it has settled.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::scene::types::{Kind, Prim, premul_rgba8};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::media::StreamProbe;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_wire::gpu::{ArenaRange, NONE, chunk_flags, slots};
use lince_wire::media::{Layout, MEMORIES, MediaClock, PixelFormat, REST_NS, StreamWriter, stream};
use lince_wire::sync::Wake;
use lince_wire::time::test_clock::VirtualClock;
use lince_wire::{BlockGrant, ChunkPatch, ContentEnds, FreeMsg, ItemId, ItemUpdate, PropPatch, Rect, ShellRequest, StyleId, Txn};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const PERIOD: u64 = 16_666_667;
const MS: u64 = 1_000_000;
const SLOT: u32 = slots::SURFACE + 3;
/// The item's box, logical px (zoom 1: Live).
const BOX: [f32; 2] = [200.0, 120.0];

struct Rig {
    stage: StageHandle,
    ends: ContentEnds,
    block: BlockGrant,
    block_index: u16,
    turn: u64,
    item: ItemId,
    /// The Stage's clock, when the test moves it.
    clock: Option<Arc<VirtualClock>>,
    writer: StreamWriter,
    media: Arc<MediaClock>,
    layout: Layout,
}

impl Rig {
    fn push(&mut self, mut txn: Txn) {
        self.turn += 1;
        txn.turn = self.turn;
        self.ends.txn_tx.send(Box::new(txn));
        self.ends.txn_tx.flush();
    }

    /// The Stage's time.
    fn now(&self) -> u64 {
        self.clock.as_ref().map_or_else(lince_wire::time::real_ns, |c| c.now())
    }

    /// Moves the Stage's clock on by `ns`.
    fn pass(&mut self, ns: u64) {
        assert!(self.stage.step_clock(ns), "the Stage answers");
    }

    fn probe(&mut self) -> Option<StreamProbe> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.stage.send(StageCtl::Surface(SurfaceCtl::StreamProbe { slot: SLOT, reply: tx }));
        rx.recv_timeout(Duration::from_secs(30)).expect("the Stage answers")
    }

    fn held(&mut self) -> StreamProbe {
        self.probe().expect("the stream is attached")
    }

    /// Waits, in real time, for something the Stage does by itself (mail it takes at once).
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Rig) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Steps the Stage's clock a millisecond at a time until `done`, for at most `ms`.
    fn pass_until(&mut self, ms: u64, mut done: impl FnMut(&mut Rig) -> bool) -> bool {
        for _ in 0..ms {
            if done(self) {
                return true;
            }
            self.pass(MS);
        }
        done(self)
    }

    /// Publishes a frame filled with `fill`, shown from `pts_ms` on the source's clock.
    fn publish(&mut self, pts_ms: i64, fill: u8) {
        self.until("a memory to fill", |r| r.writer.has_memory());
        let mut mem = self.writer.take().expect("a memory");
        mem.bytes_mut().fill(fill);
        self.writer.publish(mem, pts_ms * MS as i64, None);
    }

    fn frames(&self) -> u64 {
        self.stage.status.frames[0].load(Ordering::Relaxed)
    }

    fn stream_bytes(&self) -> u64 {
        self.stage.status.stream_bytes.load(Ordering::Relaxed)
    }

    fn camera(&mut self, x: f64) {
        self.stage.send(StageCtl::Camera { view: 0, centre: [x, 0.0], zoom: 1.0 });
    }
}

/// A Stage with one Live item at the centre of an 800 × 480 output at 60 Hz, a stream of 8 × 4
/// frames attached to the slot its chunk names, shown, with memory granted. `virtual_clock`:
/// the Stage's time moves only when the test moves it.
fn start(virtual_clock: bool) -> Rig {
    let clock = virtual_clock.then(VirtualClock::new);
    let (stage_ends, ends, _dynamics_ends) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig { outputs: vec![HeadlessOutput { name: "M".into(), width: 800, height: 480, period_ns: PERIOD, scale: 1.0, phase_offset_ns: 0 }], stage: StageConfig::default(), fonts: None, clock: clock.clone() };
    let (stage, grants, item) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [0.0, 0.0], 1.0);
        stage.add_item(ws, Pose::flat(0.0, 0.0), [BOX[0] * 0.5, BOX[1] * 0.5, 0.0], premul_rgba8(30, 30, 40, 255), Authority::Authored).unwrap()
    })
    .unwrap();
    let media = Arc::new(MediaClock::new());
    let (mut writer, source) = stream(media.clone(), Wake::parked());
    let layout = Layout::new(8, 4, PixelFormat::Rgbx8).unwrap();
    writer.configure(layout);
    let mut rig = Rig { stage, ends, block: grants.block, block_index: grants.block_index, turn: 0, item, clock, writer, media, layout };
    // Content's chunk: a placeholder under the Image prim that names the stream's slot.
    let node = slots::INNER;
    let prims = [
        Prim::rect(Kind::Rect, [0.0, 0.0, BOX[0], BOX[1]], premul_rgba8(60, 60, 60, 255), 0, StyleId(0), node, 0),
        Prim::surface(Kind::Image, [0.0, 0.0, BOX[0], BOX[1]], SLOT, 0xFFFF_FFFF, 0, node, 0),
    ];
    rig.block.write(0, &prims).unwrap();
    let range = ArenaRange { block: rig.block_index, first: 0, count: prims.len() as u32 };
    let upd = ItemUpdate {
        item: rig.item,
        chunks: vec![ChunkPatch::Insert { at: 0, range, bounds: Rect::from_xywh(0.0, 0.0, BOX[0], BOX[1]), flags: chunk_flags::HAS_IMAGE, glyph_uses: None }],
        props: vec![PropPatch::Add { slot: node, parent: NONE, xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], flags: 0, opacity: 1.0 }],
        size_serial: 1,
        ..Default::default()
    };
    rig.push(Txn { items: vec![upd], shell: vec![ShellRequest::Stream { slot: SLOT, source }], ..Default::default() });
    // The item's first frame is composed (the clock moves until it is), the stream is shown on
    // output 0, and its producer has its memories.
    if rig.clock.is_some() {
        assert!(rig.pass_until(200, |r| r.probe().is_some_and(|p| p.shown_on == 1 && p.memories == MEMORIES)), "the stream is shown and supplied");
    } else {
        rig.until("the stream to be shown and supplied", |r| r.probe().is_some_and(|p| p.shown_on == 1 && p.memories == MEMORIES));
    }
    assert!(rig.writer.shown());
    rig
}

#[test]
fn the_frame_shown_is_the_newest_one_due_on_the_sources_clock() {
    let mut rig = start(true);
    let probe = rig.held();
    assert_eq!((probe.layout, probe.latched, probe.queued), (Some(rig.layout), 0, 0));
    assert_ne!(probe.tex, 0, "a shown stream has its texture");
    assert_eq!(rig.stream_bytes(), (MEMORIES * rig.layout.bytes()) as u64);
    // The source runs from 0 at the Stage's now; its frames are 40 ms apart, published ahead.
    let t0 = rig.now();
    rig.media.play(t0, 0);
    rig.publish(0, 1);
    rig.publish(40, 2);
    rig.publish(80, 3);
    rig.until("the frames to be taken", |r| r.held().queued == 3);
    let composed = rig.frames();
    // The first is due at once: the next frame of the output shows it.
    assert!(rig.pass_until(2 * PERIOD / MS + 1, |r| r.held().latched == 1), "the frame due now is shown within two refreshes");
    assert_eq!(rig.held().last_pts, Some(0));
    assert_eq!(rig.frames(), composed + 1, "one composed frame for it");
    // The second is not shown before its time: two refreshes before it, the first still stands.
    let wait = (t0 + 40 * MS - 2 * PERIOD).saturating_sub(rig.now());
    rig.pass(wait);
    assert_eq!((rig.held().last_pts, rig.frames()), (Some(0), composed + 1), "nothing is composed while nothing is due");
    // By one refresh after its time it is on screen, with one composed frame more.
    assert!(rig.pass_until(3 * PERIOD / MS + 1, |r| r.held().latched == 2), "the second frame at its time");
    assert!(rig.now() + PERIOD >= t0 + 40 * MS, "not before the refresh it belongs to");
    assert!(rig.now() <= t0 + 40 * MS + PERIOD + 2 * MS, "and no later than the refresh after its time: {} ms", (rig.now() - t0) / MS);
    assert_eq!((rig.held().last_pts, rig.frames()), (Some(40 * MS as i64), composed + 2));
    assert!(rig.pass_until(60, |r| r.held().latched == 3));
    assert_eq!((rig.held().last_pts, rig.frames()), (Some(80 * MS as i64), composed + 3));
    // Every memory came back when its frame completed: the producer can fill three again.
    rig.until("the memories to come back", |r| r.writer.has_memory());
    // Two frames 5 ms apart, both due before the next refresh: the newer one is shown, the
    // older one passed over without a composed frame of its own.
    rig.publish(200, 4);
    rig.publish(205, 5);
    assert!(rig.pass_until(200, |r| r.held().latched == 4));
    assert_eq!((rig.held().last_pts, rig.frames()), (Some(205 * MS as i64), composed + 4));
    assert_eq!(rig.writer.stats().late, 1);
    // A paused source shows the frame of the position it stands at and arms nothing for a later one.
    let pos = rig.media.at(rig.now());
    rig.media.pause(pos);
    rig.publish(pos / MS as i64, 6);
    rig.publish(pos / MS as i64 + 500, 7);
    assert!(rig.pass_until(60, |r| r.held().latched == 5));
    let (frames, wakes) = (rig.frames(), rig.held().wakes);
    rig.pass(2_000 * MS);
    let probe = rig.held();
    assert_eq!((probe.latched, probe.queued, probe.wakes, rig.frames()), (5, 1, wakes, frames), "a paused source's next frame waits, with no wake and no frame");
    // It runs again and says so: the waiting frame is shown at its time.
    rig.media.play(rig.now(), pos);
    rig.writer.kick();
    assert!(rig.pass_until(560, |r| r.held().latched == 6));
    assert_eq!(rig.frames(), frames + 1);
    rig.stage.stop().unwrap();
}

#[test]
fn a_frame_not_yet_due_arms_one_wake_and_nothing_is_composed_before_its_time() {
    let mut rig = start(true);
    let t0 = rig.now();
    rig.media.play(t0, 0);
    let (frames, wakes) = (rig.frames(), rig.held().wakes);
    // A frame due in 300 ms on an output at rest.
    rig.publish(300, 9);
    rig.until("the frame to be taken", |r| r.held().queued == 1);
    assert_eq!(rig.held().wakes, wakes + 1, "one wake armed for it");
    // Until a refresh before its time nothing is composed, and no further wake is armed.
    rig.pass(300 * MS - 2 * PERIOD);
    let probe = rig.held();
    assert_eq!((probe.latched, probe.queued, probe.wakes, rig.frames()), (0, 1, wakes + 1, frames));
    // At its time: one composed frame shows it.
    assert!(rig.pass_until(3 * PERIOD / MS + 2, |r| r.held().latched == 1));
    assert_eq!((rig.frames(), rig.held().wakes), (frames + 1, wakes + 1));
    // And then nothing more happens.
    rig.pass(1_000 * MS);
    assert_eq!(rig.frames(), frames + 1);
    rig.stage.stop().unwrap();
}

#[test]
fn nothing_showing_the_slot_stops_the_producer_and_two_seconds_later_the_stream_rests() {
    let mut rig = start(true);
    rig.media.play(rig.now(), 0);
    rig.publish(0, 1);
    assert!(rig.pass_until(60, |r| r.held().latched == 1));
    let bytes = rig.stream_bytes();
    assert_eq!(bytes, (MEMORIES * rig.layout.bytes()) as u64);
    // The canvas pans until the item is off the output: nothing shows the slot any more.
    rig.camera(5_000.0);
    assert!(rig.pass_until(60, |r| r.held().shown_on == 0), "the slot is not shown");
    assert!(!rig.writer.shown() && !rig.writer.resting());
    // A frame published meanwhile is neither latched nor composed for.
    let frames = rig.frames();
    rig.publish(20, 2);
    rig.until("the frame to be taken", |r| r.held().queued == 1);
    rig.pass(1_000 * MS);
    assert_eq!((rig.held().latched, rig.frames(), rig.stream_bytes()), (1, frames, bytes), "hidden: nothing latched, nothing composed, everything kept");
    // Two seconds after it was last shown it is put to rest: its texture goes, the queued frame's
    // memory and the one the last frame read are released, and its producer is told.
    rig.pass(REST_NS / 2 + 4 * PERIOD);
    let probe = rig.held();
    assert!(probe.resting && rig.writer.resting());
    assert_eq!((probe.tex, probe.queued), (0, 0));
    // The producer surrenders the memory it had at home: nothing is held for the stream.
    rig.writer.surrender();
    rig.until("the surrendered memory to be released", |r| r.stream_bytes() == 0);
    assert_eq!(rig.frames(), frames, "all of it without a frame");
    // The canvas comes back: the stream is shown again, supplied again, and its next frame shows.
    rig.camera(0.0);
    assert!(rig.pass_until(60, |r| r.held().shown_on == 1 && r.held().memories == MEMORIES));
    assert!(rig.writer.shown() && !rig.writer.resting());
    assert_ne!(rig.held().tex, 0);
    assert_eq!(rig.stream_bytes(), bytes);
    let at = rig.media.at(rig.now()) / MS as i64;
    rig.publish(at, 3);
    assert!(rig.pass_until(60, |r| r.held().latched == 2));
    rig.stage.stop().unwrap();
}

#[test]
fn the_stage_does_not_wake_for_a_stream_at_rest() {
    // On the real clock: the loop's returns from its blocking call are counted.
    let mut rig = start(false);
    let pos = 1_000 * MS as i64;
    rig.media.pause(pos);
    rig.publish(1_000, 1);
    rig.until("the frame of the position to be shown", |r| r.held().latched == 1);
    assert!(rig.stage.settle(Duration::from_millis(100), Duration::from_secs(10)));
    // Shown, paused, a later frame queued: no wake over 300 ms.
    rig.publish(1_500, 2);
    rig.until("the frame to be taken", |r| r.held().queued == 1);
    std::thread::sleep(Duration::from_millis(50));
    let (wakes, frames) = (rig.stage.stats.wakes.load(Ordering::Relaxed), rig.frames());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((rig.stage.stats.wakes.load(Ordering::Relaxed), rig.frames()), (wakes, frames), "a paused stream costs the Stage nothing");
    // Playing with nothing queued (its producer is behind, or between frames): no wake either.
    rig.media.play(lince_wire::time::real_ns(), 1_500 * MS as i64);
    rig.writer.kick();
    rig.until("the queued frame to be shown", |r| r.held().latched == 2);
    assert!(rig.stage.settle(Duration::from_millis(100), Duration::from_secs(10)));
    std::thread::sleep(Duration::from_millis(50));
    let (wakes, frames) = (rig.stage.stats.wakes.load(Ordering::Relaxed), rig.frames());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((rig.stage.stats.wakes.load(Ordering::Relaxed), rig.frames()), (wakes, frames), "a playing stream with nothing to show costs the Stage nothing");
    rig.stage.stop().unwrap();
}

#[test]
fn a_new_layout_shows_the_picture_before_it_until_its_first_frame() {
    let mut rig = start(true);
    rig.media.play(rig.now(), 0);
    rig.publish(0, 1);
    assert!(rig.pass_until(60, |r| r.held().latched == 1));
    let small = rig.held();
    assert_eq!(small.shown_tex, small.tex, "the slot shows the stream's texture");
    // The stream grows: memory is granted and a texture made for the new size, while the slot
    // keeps showing the picture it has.
    let big = Layout::new(64, 32, PixelFormat::Rgba8).unwrap();
    rig.writer.configure(big);
    rig.until("the new layout to be seen", |r| r.held().layout == Some(big));
    rig.until("memory of the new size", |r| r.writer.take().map(|m| r.writer.put_back(m)).is_some());
    let both = rig.held();
    assert_eq!(both.memories, MEMORIES);
    assert_eq!(both.shown_tex, small.tex, "the picture before stays in the slot");
    assert!(both.tex != 0 && both.tex != small.tex, "the new layout has a texture of its own");
    // The first frame of the new size: the slot shows the new texture, and the old texture and
    // the old memory are gone.
    let at = rig.media.at(rig.now()) / MS as i64;
    rig.publish(at, 2);
    assert!(rig.pass_until(60, |r| r.held().latched == 2));
    let after = rig.held();
    assert_eq!((after.shown_tex, after.tex), (both.tex, both.tex));
    rig.until("the old memory to be released", |r| r.stream_bytes() == (MEMORIES * big.bytes()) as u64);
    rig.stage.stop().unwrap();
}

#[test]
fn the_displayed_size_is_told_with_shown_and_again_once_it_has_settled() {
    let mut rig = start(true);
    // 200 × 120 px on screen: told at once, with "shown", as the step above it.
    let first = rig.held();
    assert_eq!((first.drawn, first.size, rig.writer.shown_size()), (Some([200, 120]), Some([256, 154]), Some([256, 154])));
    // A zoom in steps of 50 ms: the size moves, and the producer hears nothing.
    for zoom in [1.2, 1.5, 2.0] {
        rig.stage.send(StageCtl::Camera { view: 0, centre: [0.0, 0.0], zoom });
        rig.pass(50 * MS);
        assert_eq!(rig.writer.shown_size(), Some([256, 154]), "zoom {zoom}");
    }
    assert_eq!(rig.held().drawn, Some([400, 240]));
    // 300 ms after the last step it is told, once, as the step above 400 × 240.
    assert!(rig.pass_until(400, |r| r.writer.shown_size() != Some([256, 154])), "the settled size is told");
    assert_eq!((rig.writer.shown_size(), rig.held().size), (Some([512, 307]), Some([512, 307])));
    // 3 % back: inside the step, nothing is told.
    rig.stage.send(StageCtl::Camera { view: 0, centre: [0.0, 0.0], zoom: 1.94 });
    rig.pass(500 * MS);
    assert_eq!((rig.held().drawn, rig.writer.shown_size()), (Some([388, 233]), Some([512, 307])));
    rig.stage.stop().unwrap();
}

#[test]
fn dropping_the_slot_ends_the_stream_and_releases_what_it_held() {
    let mut rig = start(true);
    rig.media.play(rig.now(), 0);
    rig.publish(0, 1);
    rig.publish(5_000, 2);
    assert!(rig.pass_until(60, |r| r.held().latched == 1));
    assert!(rig.stream_bytes() > 0);
    rig.push(Txn { shell: vec![ShellRequest::DropImage { slot: SLOT }], ..Default::default() });
    rig.until("the stream to end", |r| r.probe().is_none());
    assert!(rig.writer.consumer_gone(), "the producer learns that nobody holds its stream");
    // The slot comes back to Content, and the memory the Stage held is released; what the
    // producer has at home goes when it lets go of it.
    rig.until("the slot to come back", |r| std::iter::from_fn(|| r.ends.free_rx.recv()).any(|f| matches!(f, FreeMsg::Surface(s) if s == SLOT)));
    rig.writer.surrender();
    rig.until("every memory to be released", |r| r.stream_bytes() == 0);
    rig.stage.stop().unwrap();
}

#[test]
fn a_lost_device_and_the_stage_stopping_end_the_streams_and_give_the_memory_back() {
    // A lost device, as a frame's copy reports it.
    let mut rig = start(true);
    rig.media.play(rig.now(), 0);
    rig.publish(0, 1);
    rig.publish(5_000, 2);
    assert!(rig.pass_until(60, |r| r.held().latched == 1));
    rig.stage.send(StageCtl::Surface(SurfaceCtl::StreamsLost));
    rig.until("the stream to end", |r| r.probe().is_none());
    assert!(rig.writer.consumer_gone());
    rig.writer.surrender();
    rig.until("every memory to be released", |r| r.stream_bytes() == 0);
    rig.stage.stop().unwrap();

    // The Stage stopping.
    let mut rig = start(true);
    rig.media.play(rig.now(), 0);
    rig.publish(0, 1);
    rig.publish(5_000, 2);
    assert!(rig.pass_until(60, |r| r.held().latched == 1));
    let Rig { stage, mut writer, .. } = rig;
    let status = stage.status.clone();
    stage.stop().unwrap();
    assert!(writer.consumer_gone());
    writer.surrender();
    drop(writer);
    assert_eq!(status.stream_bytes.load(Ordering::Relaxed), 0, "nothing of the stream is left when the Stage is gone");
}
