//! Media streams on the GPU (`stage::media`; `crates/av/DECISIONS.md` MD-15–MD-19): an `Image`
//! prim that names a stream's slot draws nothing until a frame is latched, then exactly that
//! frame's texels; a frame with a damaged rectangle changes that rectangle and nothing else; a
//! partial redraw equals a full one; a stream with alpha blends over what lies under it; at
//! rest and after `DropImage` Content's placeholder shows again.
//!
//! The test plays Content and the producer. Needs a Vulkan device; without one it reports that
//! and passes. Run it on lavapipe with validation first, then on
//! the GPU.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::scene::types::{Kind, Prim, premul_rgba8};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::media::StreamProbe;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_wire::gpu::{ArenaRange, NONE, chunk_flags, slots};
use lince_wire::media::{Layout, MEMORIES, MediaClock, PixelFormat, REST_NS, StreamWriter, stream};
use lince_wire::sync::Wake;
use lince_wire::{ChunkPatch, ItemUpdate, PropPatch, Rect, ShellRequest, StyleId, Txn};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const W: u32 = 640;
const H: u32 = 360;
const BOX: [u32; 2] = [200, 120];
/// Top-left of the item's box on the output (the item is centred, zoom 1).
const X0: u32 = W / 2 - BOX[0] / 2;
const Y0: u32 = H / 2 - BOX[1] / 2;
const SLOT: u32 = slots::SURFACE + 1;
const GREY: [u8; 4] = [60, 60, 60, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];

fn px(img: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i], img[i + 3]]
}

fn near(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

fn settled_snapshot(stage: &mut DeviceStage) -> Vec<u8> {
    assert!(
        stage.settle(Duration::from_millis(60), Duration::from_secs(10)),
        "comes to rest"
    );
    stage
        .snapshot(0)
        .expect("the headless host reads its image back")
}

fn probe(stage: &mut DeviceStage) -> Option<StreamProbe> {
    let (tx, rx) = std::sync::mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::StreamProbe {
        slot: SLOT,
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(30))
        .expect("the Stage answers")
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Fills a memory of `layout` with `texel(x, y)` and publishes it as the frame of `pts`.
fn publish(
    stage: &mut DeviceStage,
    writer: &mut StreamWriter,
    layout: Layout,
    pts: i64,
    damage: Option<[u32; 4]>,
    texel: impl Fn(u32, u32) -> [u8; 4],
) {
    until("a memory to fill", || writer.has_memory());
    let mut mem = writer.take().expect("a memory");
    let [w, h] = layout.size();
    for (i, t) in mem.bytes_mut()[..layout.bytes()]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        *t = texel(i as u32 % w, i as u32 / w);
    }
    assert_eq!(h * w * 4, layout.bytes() as u32);
    let before = probe(stage).map_or(0, |p| p.latched);
    writer.publish(mem, pts, damage);
    until("the frame to be latched", || {
        probe(stage).is_some_and(|p| p.latched == before + 1)
    });
}

#[test]
fn a_streams_frames_are_drawn_in_its_slot_and_only_what_changed_is_copied() {
    let (stage_ends, ends, _dynamics_ends) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "M".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [0.0, 0.0], 1.0);
        stage
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [BOX[0] as f32 * 0.5, BOX[1] as f32 * 0.5, 0.0],
                premul_rgba8(20, 20, 30, 255),
                Authority::Authored,
            )
            .unwrap()
    });
    let (mut stage, grants, item) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let mut ends = ends;
    let mut block = grants.block;
    let mut turn = 0u64;
    let mut push = |mut txn: Txn| {
        turn += 1;
        txn.turn = turn;
        ends.txn_tx.send(Box::new(txn));
        ends.txn_tx.flush();
    };

    let clock = Arc::new(MediaClock::new());
    let (mut writer, source) = stream(clock.clone(), Wake::parked());
    let layout = Layout::new(BOX[0], BOX[1], PixelFormat::Rgbx8).unwrap();
    writer.configure(layout);

    let node = slots::INNER;
    let prims = [
        Prim::rect(
            Kind::Rect,
            [0.0, 0.0, BOX[0] as f32, BOX[1] as f32],
            premul_rgba8(GREY[0], GREY[1], GREY[2], 255),
            0,
            StyleId(0),
            node,
            0,
        ),
        Prim::surface(
            Kind::Image,
            [0.0, 0.0, BOX[0] as f32, BOX[1] as f32],
            SLOT,
            0xFFFF_FFFF,
            0,
            node,
            0,
        ),
    ];
    block.write(0, &prims).unwrap();
    let range = ArenaRange {
        block: grants.block_index,
        first: 0,
        count: prims.len() as u32,
    };
    let bounds = Rect::from_xywh(0.0, 0.0, BOX[0] as f32, BOX[1] as f32);
    push(Txn {
        items: vec![ItemUpdate {
            item,
            chunks: vec![ChunkPatch::Insert {
                at: 0,
                range,
                bounds,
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
        }],
        shell: vec![ShellRequest::Stream { slot: SLOT, source }],
        ..Default::default()
    });
    until("the stream to be shown and supplied", || {
        probe(&mut stage).is_some_and(|p| p.shown_on == 1 && p.memories == MEMORIES && p.tex != 0)
    });
    let centre = (X0 + BOX[0] / 2, Y0 + BOX[1] / 2);
    let img = settled_snapshot(&mut stage);
    assert!(
        near(px(&img, centre.0, centre.1), GREY, 1),
        "no frame yet: the placeholder shows: {:?}",
        px(&img, centre.0, centre.1)
    );

    clock.pause(0);
    publish(&mut stage, &mut writer, layout, 0, None, |x, _| {
        if x < BOX[0] / 2 { RED } else { BLUE }
    });
    let img = settled_snapshot(&mut stage);
    for (x, y, want) in [
        (X0, Y0, RED),
        (X0 + 2, Y0 + 2, RED),
        (X0 + 99, Y0 + 60, RED),
        (X0 + 100, Y0 + 60, BLUE),
        (X0 + BOX[0] - 1, Y0 + BOX[1] - 1, BLUE),
    ] {
        assert!(
            near(px(&img, x, y), want, 1),
            "({x}, {y}): {:?}, want {want:?}",
            px(&img, x, y)
        );
    }
    assert!(
        !near(px(&img, X0 - 1, Y0 + 60), RED, 40),
        "nothing outside the box"
    );
    stage.send(StageCtl::Redraw { output: 0 });
    let full = settled_snapshot(&mut stage);
    assert!(img == full, "partial redraw equals full redraw");

    let rect = [50u32, 30, 40, 20];
    publish(&mut stage, &mut writer, layout, 0, Some(rect), |x, y| {
        if x >= rect[0] && x < rect[0] + rect[2] && y >= rect[1] && y < rect[1] + rect[3] {
            GREEN
        } else {
            YELLOW
        }
    });
    let img = settled_snapshot(&mut stage);
    for (x, y, want) in [
        (50, 30, GREEN),
        (89, 49, GREEN),
        (70, 40, GREEN),
        (49, 30, RED),
        (50, 29, RED),
        (90, 49, RED),
        (89, 50, RED),
        (0, 0, RED),
        (150, 100, BLUE),
        (199, 119, BLUE),
    ] {
        assert!(
            near(px(&img, X0 + x, Y0 + y), want, 1),
            "texel ({x}, {y}): {:?}, want {want:?}",
            px(&img, X0 + x, Y0 + y)
        );
    }
    stage.send(StageCtl::Redraw { output: 0 });
    assert!(
        img == settled_snapshot(&mut stage),
        "partial redraw equals full redraw"
    );

    let small = Layout::new(8, 4, PixelFormat::Rgba8).unwrap();
    writer.configure(small);
    until("the new layout", || {
        probe(&mut stage).is_some_and(|p| p.layout == Some(small))
    });
    publish(&mut stage, &mut writer, small, 0, None, |_, _| {
        [128, 0, 0, 128]
    });
    let img = settled_snapshot(&mut stage);
    let p = px(&img, centre.0, centre.1);
    let under = (f32::from(GREY[0]) * (1.0 - 128.0 / 255.0)).round() as u8;
    assert!(
        near(p, [128 + under, under, under, 255], 2),
        "a stream with alpha blends over what is under it: {p:?}"
    );

    stage.send(StageCtl::Camera {
        view: 0,
        centre: [5_000.0, 0.0],
        zoom: 1.0,
    });
    until("the slot to be hidden", || {
        probe(&mut stage).is_some_and(|p| p.shown_on == 0)
    });
    std::thread::sleep(Duration::from_nanos(REST_NS) + Duration::from_millis(200));
    until("the stream to rest", || {
        probe(&mut stage).is_some_and(|p| p.resting && p.tex == 0)
    });
    writer.surrender();
    until("its memory to be released", || {
        stage.wait_until(Duration::from_millis(1), |s| {
            s.stream_bytes.load(Ordering::Relaxed) == 0
        })
    });
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [0.0, 0.0],
        zoom: 1.0,
    });
    until("the slot to be shown again", || {
        probe(&mut stage).is_some_and(|p| p.shown_on == 1 && p.memories == MEMORIES)
    });
    let img = settled_snapshot(&mut stage);
    assert!(
        near(px(&img, centre.0, centre.1), GREY, 1),
        "at rest the texture went: the placeholder shows: {:?}",
        px(&img, centre.0, centre.1)
    );
    publish(&mut stage, &mut writer, small, 0, None, |_, _| {
        [0, 0, 255, 255]
    });
    let img = settled_snapshot(&mut stage);
    assert!(
        near(px(&img, centre.0, centre.1), BLUE, 1),
        "shown again: {:?}",
        px(&img, centre.0, centre.1)
    );

    push(Txn {
        shell: vec![ShellRequest::DropImage { slot: SLOT }],
        ..Default::default()
    });
    until("the stream to end", || probe(&mut stage).is_none());
    writer.surrender();
    until("its memory to be released", || {
        stage.wait_until(Duration::from_millis(1), |s| {
            s.stream_bytes.load(Ordering::Relaxed) == 0
        })
    });
    let img = settled_snapshot(&mut stage);
    assert!(
        near(px(&img, centre.0, centre.1), GREY, 1),
        "dropped: {:?}",
        px(&img, centre.0, centre.1)
    );
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}
