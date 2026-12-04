//! Content's pictures on the Stage with no GPU (DECISIONS.md D-60, DR-1–DR-4): the rules of
//! `ShellRequest::Image` and `DropImage` that do not need pixels.
//!
//! - a picture lands only after all of its bands were copied, at most `IMAGE_UPLOAD_BYTES` per
//!   frame, and the frame that lands it redraws the chunks that name its slot (and nothing
//!   before);
//! - a newer picture for a slot replaces the older one only when it lands; the newest request
//!   wins;
//! - `DropImage` answers with `FreeMsg::Surface` and redraws the chunks;
//! - a refused picture is counted and answered with `UiEvent::ImageFailed`;
//! - `image_bytes` counts textures with their mips from placement until they are dropped.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::scene::types::{Kind, Prim, premul_rgba8};
use lince_stage::shell::placements::{Authority, Pose};
#[cfg(feature = "measure")]
use lince_stage::stage::images::IMAGE_UPLOAD_BYTES;
use lince_stage::stage::images::{full_levels, image_bytes};
use lince_wire::gpu::{ArenaRange, NONE, chunk_flags, slots};
use lince_wire::{
    BlockGrant, ChunkPatch, ContentEnds, FreeMsg, ItemId, ItemUpdate, PropPatch, Rect,
    ShellRequest, StyleId, Txn, UiEvent,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const SLOT: u32 = slots::SURFACE;
/// The item's box, logical px (zoom 1: Live).
const BOX: [f32; 2] = [200.0, 120.0];

/// The test plays Content: it writes prims into its arena block and pushes transactions.
struct FakeContent {
    ends: ContentEnds,
    block: BlockGrant,
    block_index: u16,
    next: u32,
    turn: u64,
    events: Vec<UiEvent>,
    freed: Vec<FreeMsg>,
}

impl FakeContent {
    fn push(&mut self, mut txn: Txn) {
        self.turn += 1;
        txn.turn = self.turn;
        self.ends.txn_tx.send(Box::new(txn));
        self.ends.txn_tx.flush();
    }

    /// A chunk of a placeholder and one Image prim filling the box, flagged `HAS_IMAGE`.
    fn image_chunk(&mut self, node: u32, slot: u32) -> ArenaRange {
        let prims = [
            Prim::rect(
                Kind::Rect,
                [0.0, 0.0, BOX[0], BOX[1]],
                premul_rgba8(60, 60, 60, 255),
                0,
                StyleId(0),
                node,
                0,
            ),
            Prim::surface(
                Kind::Image,
                [0.0, 0.0, BOX[0], BOX[1]],
                slot,
                0xFFFF_FFFF,
                0,
                node,
                0,
            ),
        ];
        let first = self.next;
        self.block.write(first, &prims).unwrap();
        self.next += prims.len() as u32;
        ArenaRange {
            block: self.block_index,
            first,
            count: prims.len() as u32,
        }
    }

    fn drain(&mut self) {
        while let Some(e) = self.ends.ui_rx.recv() {
            self.events.push(e);
        }
        while let Some(f) = self.ends.free_rx.recv() {
            if !matches!(f, FreeMsg::Txn(_)) {
                self.freed.push(f);
            }
        }
    }

    fn wait(&mut self, what: &str, mut pred: impl FnMut(&FakeContent) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            self.drain();
            if pred(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("timed out waiting for {what}");
    }
}

fn pixels(w: u32, h: u32, rgba: [u8; 4]) -> Arc<[u8]> {
    rgba.repeat((w * h) as usize).into()
}

/// A Stage with one Live item at the centre of an 800 × 480 output.
fn start() -> (StageHandle, FakeContent, ItemId) {
    let (stage_ends, content_ends, _dynamics_ends) = lince_wire::channels().unwrap();
    let (stage, grants, item) = spawn_null(NullStageConfig::default(), stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [0.0, 0.0], 1.0);
        stage
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [BOX[0] * 0.5, BOX[1] * 0.5, 0.0],
                premul_rgba8(30, 30, 40, 255),
                Authority::Authored,
            )
            .unwrap()
    })
    .unwrap();
    let content = FakeContent {
        ends: content_ends,
        block: grants.block,
        block_index: grants.block_index,
        next: 0,
        turn: 0,
        events: Vec::new(),
        freed: Vec::new(),
    };
    (stage, content, item)
}

/// Shows the item's first chunk: an inner node and the image chunk naming `slot`.
fn show(
    content: &mut FakeContent,
    item: ItemId,
    slot: u32,
    shell: Vec<ShellRequest>,
) -> ArenaRange {
    let node = slots::INNER;
    let range = content.image_chunk(node, slot);
    let upd = ItemUpdate {
        item,
        chunks: vec![ChunkPatch::Insert {
            at: 0,
            range,
            bounds: Rect::from_xywh(0.0, 0.0, BOX[0], BOX[1]),
            flags: chunk_flags::HAS_IMAGE,
            glyph_uses: None,
        }],
        props: vec![PropPatch::Add {
            slot: node,
            parent: NONE,
            xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            flags: 0,
            opacity: 1.0,
        }],
        size_serial: 1,
        ..Default::default()
    };
    content.push(Txn {
        items: vec![upd],
        shell,
        ..Default::default()
    });
    range
}

fn landed(stage: &StageHandle) -> u64 {
    stage.status.images_landed.load(Ordering::Relaxed)
}

#[test]
fn a_picture_lands_after_its_bands_and_redraws_the_chunks_that_name_it() {
    let (stage, mut content, item) = start();
    let (w, h) = (2048, 2048);
    let total = image_bytes(w, h, full_levels(w, h));
    show(
        &mut content,
        item,
        SLOT,
        vec![ShellRequest::Image {
            slot: SLOT,
            width: w,
            height: h,
            pixels: pixels(w, h, [200, 30, 30, 255]),
        }],
    );
    assert!(
        stage.wait_until(Duration::from_secs(20), |s| s
            .images_landed
            .load(Ordering::Relaxed)
            == 1),
        "the picture lands"
    );
    assert_eq!(
        stage.status.image_bytes.load(Ordering::Relaxed),
        total,
        "counted with its mips"
    );
    assert!(
        stage.settle(Duration::from_millis(100), Duration::from_secs(10)),
        "and the Stage comes to rest: nothing left to copy"
    );
    let report = stage.stop().unwrap();
    #[cfg(feature = "measure")]
    image_bands_spread_over_frames(&report.frames[0], total, w);
    assert_eq!(report.counters.frames_skipped, 0);
}

/// The frames that copied picture bands (frame records, `measure` feature): every byte of
/// every level once, at most the budget per frame, only copies until the landing frame.
#[cfg(feature = "measure")]
fn image_bands_spread_over_frames(frames: &[lince_stage::measure::FrameRec], total: u64, w: u32) {
    let bands: Vec<_> = frames.iter().filter(|r| r.n.image_bytes > 0).collect();
    assert_eq!(
        bands.iter().map(|r| r.n.image_bytes as u64).sum::<u64>(),
        total,
        "every byte of every level, once"
    );
    assert!(
        bands
            .iter()
            .all(|r| r.n.image_bytes as u64 <= IMAGE_UPLOAD_BYTES + w as u64 * 4),
        "at most the budget (and one row) per frame"
    );
    assert_eq!(
        bands.len() as u64,
        total.div_ceil(IMAGE_UPLOAD_BYTES),
        "spread over as many frames as the budget needs"
    );
    let last = bands.last().unwrap().serial;
    for r in &bands[..bands.len() - 1] {
        assert_eq!(r.n.damage_px, 0, "frame {} only copies", r.serial);
    }
    let landing = bands.last().unwrap();
    let area = (BOX[0] as u32 + 4) * (BOX[1] as u32 + 4);
    assert!(
        landing.n.damage_px >= (BOX[0] * BOX[1]) as u32 && landing.n.damage_px <= area,
        "the landing frame redraws the chunk: {} px",
        landing.n.damage_px
    );
    assert!(
        frames
            .iter()
            .filter(|r| r.serial > last)
            .all(|r| r.n.image_bytes == 0)
    );
}

#[test]
fn a_newer_picture_replaces_the_old_one_when_it_lands_and_the_newest_request_wins() {
    let (stage, mut content, item) = start();
    show(
        &mut content,
        item,
        SLOT,
        vec![ShellRequest::Image {
            slot: SLOT,
            width: 64,
            height: 32,
            pixels: pixels(64, 32, [0, 0, 255, 255]),
        }],
    );
    assert!(stage.wait_until(
        Duration::from_secs(10),
        |s| s.images_landed.load(Ordering::Relaxed) == 1
    ));
    let small = image_bytes(64, 32, full_levels(64, 32));
    assert_eq!(stage.status.image_bytes.load(Ordering::Relaxed), small);

    for round in 0..4u32 {
        let big = (1024, 1024);
        let newest = (96 + 8 * round, 48);
        content.push(Txn {
            shell: vec![
                ShellRequest::Image {
                    slot: SLOT,
                    width: big.0,
                    height: big.1,
                    pixels: pixels(big.0, big.1, [255, 0, 0, 255]),
                },
                ShellRequest::Image {
                    slot: SLOT,
                    width: newest.0,
                    height: newest.1,
                    pixels: pixels(newest.0, newest.1, [0, 255, 0, 255]),
                },
            ],
            ..Default::default()
        });
        let expect = 2 + round as u64;
        assert!(
            stage.wait_until(Duration::from_secs(10), |s| s
                .images_landed
                .load(Ordering::Relaxed)
                == expect),
            "the newest lands (round {round})"
        );
        assert!(stage.settle(Duration::from_millis(100), Duration::from_secs(10)));
        assert_eq!(
            landed(&stage),
            expect,
            "the superseded request never landed"
        );
        assert_eq!(
            stage.status.image_bytes.load(Ordering::Relaxed),
            image_bytes(newest.0, newest.1, full_levels(newest.0, newest.1)),
            "only the newest texture is held"
        );
    }
    content.drain();
    assert!(
        !content
            .events
            .iter()
            .any(|e| matches!(e, UiEvent::ImageFailed { .. }))
    );
    stage.stop().unwrap();
}

#[test]
fn dropping_a_picture_returns_its_slot_and_redraws_its_chunk() {
    let (stage, mut content, item) = start();
    show(
        &mut content,
        item,
        SLOT,
        vec![ShellRequest::Image {
            slot: SLOT,
            width: 16,
            height: 16,
            pixels: pixels(16, 16, [9, 9, 9, 255]),
        }],
    );
    assert!(stage.wait_until(
        Duration::from_secs(10),
        |s| s.images_landed.load(Ordering::Relaxed) == 1
    ));
    assert!(stage.settle(Duration::from_millis(100), Duration::from_secs(10)));
    let frames_before = stage.status.frames[0].load(Ordering::Relaxed);
    content.push(Txn {
        shell: vec![ShellRequest::DropImage { slot: SLOT }],
        ..Default::default()
    });
    content.wait("FreeMsg::Surface", |c| {
        c.freed
            .iter()
            .any(|f| matches!(f, FreeMsg::Surface(s) if *s == SLOT))
    });
    assert!(
        stage.wait_until(Duration::from_secs(5), |s| s.frames[0]
            .load(Ordering::Relaxed)
            > frames_before),
        "the chunk is redrawn without its picture"
    );
    assert_eq!(stage.status.image_bytes.load(Ordering::Relaxed), 0);
    content.push(Txn {
        shell: vec![ShellRequest::DropImage { slot: SLOT + 7 }],
        ..Default::default()
    });
    content.wait("the second FreeMsg::Surface", |c| {
        c.freed
            .iter()
            .any(|f| matches!(f, FreeMsg::Surface(s) if *s == SLOT + 7))
    });
    stage.stop().unwrap();
}

#[test]
fn a_refused_picture_is_counted_and_answered() {
    let (stage, mut content, item) = start();
    let too_wide = slots::MAX_IMAGE_SIDE + 1;
    show(
        &mut content,
        item,
        SLOT,
        vec![
            ShellRequest::Image {
                slot: SLOT,
                width: too_wide,
                height: 1,
                pixels: pixels(too_wide, 1, [1, 2, 3, 255]),
            },
            ShellRequest::Image {
                slot: SLOT + 1,
                width: 8,
                height: 8,
                pixels: pixels(8, 7, [1, 2, 3, 255]),
            },
            ShellRequest::Image {
                slot: 5,
                width: 8,
                height: 8,
                pixels: pixels(8, 8, [1, 2, 3, 255]),
            },
        ],
    );
    content.wait("three ImageFailed", |c| {
        c.events
            .iter()
            .filter(|e| matches!(e, UiEvent::ImageFailed { .. }))
            .count()
            == 3
    });
    let failed: Vec<u32> = content
        .events
        .iter()
        .filter_map(|e| {
            if let UiEvent::ImageFailed { slot } = e {
                Some(*slot)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(failed, vec![SLOT, SLOT + 1, 5]);
    assert_eq!(stage.status.images_failed.load(Ordering::Relaxed), 3);
    assert_eq!(stage.status.image_bytes.load(Ordering::Relaxed), 0);
    assert_eq!(landed(&stage), 0);
    stage.stop().unwrap();
}
