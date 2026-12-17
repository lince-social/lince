//! Capture on the GPU (DECISIONS.md DR-7–DR-10, `04c` C7 point 5, R5): an output capture shows
//! what the output shows except the roots that are not allowed, which leave what lies beneath;
//! a region is the part it names; a window is captured alone at the scale its buffer asks for;
//! a client's dmabuf is rendered into directly.
//!
//! Needs a Vulkan device; without one the test reports that and passes.

use lince_stage::gpu::producer::SyntheticProducer;
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::scene::types::premul_rgba8;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{
    Attach, CaptureDst, CaptureEvent, CaptureTarget, Commit, ShmDesc, TreeSurface, drm_format,
};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const W: u32 = 320;
const H: u32 = 180;
const RED: [u8; 4] = [200, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 200, 255];
const ROOT: u64 = 21;

/// A shared-memory destination whose writes land in `pixels` (tightly packed, `w` wide).
fn shm(w: u32, h: u32, fourcc: u32) -> (CaptureDst, Arc<Mutex<Vec<u8>>>) {
    let pixels = Arc::new(Mutex::new(vec![0u8; (w * h * 4) as usize]));
    let sink = pixels.clone();
    let write = Arc::new(move |r: [i32; 4], bytes: &[u8], stride: usize| {
        let mut px = sink.lock().unwrap();
        for row in 0..r[3] as usize {
            let at = ((r[1] as usize + row) * w as usize + r[0] as usize) * 4;
            px[at..at + r[2] as usize * 4]
                .copy_from_slice(&bytes[row * stride..row * stride + r[2] as usize * 4]);
        }
        true
    });
    (
        CaptureDst::Shm {
            width: w,
            height: h,
            stride: w * 4,
            fourcc,
            write,
        },
        pixels,
    )
}

/// RGBA of pixel (x, y) of a picture `w` wide in `fourcc`'s byte order.
fn rgba(px: &[u8], w: u32, x: u32, y: u32, fourcc: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    let p = &px[i..i + 4];
    if fourcc == drm_format::ABGR8888 || fourcc == drm_format::XBGR8888 {
        [p[0], p[1], p[2], p[3]]
    } else {
        [p[2], p[1], p[0], p[3]]
    }
}

fn near(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).take(3).all(|(x, y)| x.abs_diff(y) <= 2)
}

fn wait_answer(stage: &DeviceStage, frame: u64) -> CaptureEvent {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(e) = stage.status.capture_events.lock().unwrap().iter().find(|e| matches!(e, CaptureEvent::Done { frame: f, .. } | CaptureEvent::Failed { frame: f, .. } if *f == frame)).cloned() {
            return e;
        }
        assert!(Instant::now() < deadline, "frame {frame} never answered");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn captures_show_what_is_allowed_regions_windows_and_into_dmabufs() {
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "C".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let red = s
            .add_item(
                ws,
                Pose::flat(-80.0, -30.0),
                [40.0, 25.0, 0.0],
                premul_rgba8(RED[0], RED[1], RED[2], 255),
                Authority::Authored,
            )
            .unwrap();
        let _blue = s
            .add_item(
                ws,
                Pose::flat(80.0, -30.0),
                [40.0, 25.0, 0.0],
                premul_rgba8(BLUE[0], BLUE[1], BLUE[2], 255),
                Authority::Authored,
            )
            .unwrap();
        let row = s.item_row(red).unwrap();
        s.set_capture_allowed(row, true);
    });
    let mut stage = match started {
        Ok((stage, _grants, ())) => stage,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    assert!(stage.settle(Duration::from_millis(60), Duration::from_secs(10)));
    let screen = stage.snapshot(0).expect("snapshot");
    let (red_at, blue_at) = ((W / 2 - 80, H / 2 - 30), (W / 2 + 80, H / 2 - 30));
    assert!(
        near(
            rgba(&screen, W, blue_at.0, blue_at.1, drm_format::ARGB8888),
            BLUE
        ),
        "the private box is on the screen"
    );

    let (dst, pixels) = shm(W, H, drm_format::XRGB8888);
    stage.send(StageCtl::Surface(SurfaceCtl::Capture {
        frame: 1,
        session: 1,
        target: CaptureTarget::Output {
            output: 0,
            region: None,
        },
        dst,
        damage: vec![[0, 0, W as i32, H as i32]],
        immediate: true,
    }));
    assert!(matches!(wait_answer(&stage, 1), CaptureEvent::Done { .. }));
    let pic = pixels.lock().unwrap().clone();
    assert!(
        near(rgba(&pic, W, red_at.0, red_at.1, drm_format::XRGB8888), RED),
        "allowed: shown {:?}",
        rgba(&pic, W, red_at.0, red_at.1, drm_format::XRGB8888)
    );
    let beside = rgba(&screen, W, 250, 120, drm_format::ARGB8888);
    assert!(
        near(
            rgba(&pic, W, blue_at.0, blue_at.1, drm_format::XRGB8888),
            beside
        ),
        "private: left out, the background shows: {:?}",
        rgba(&pic, W, blue_at.0, blue_at.1, drm_format::XRGB8888)
    );

    let (rx, ry, rw, rh) = (red_at.0 as i32 - 20, red_at.1 as i32 - 10, 40, 20);
    let (dst, pixels) = shm(rw as u32, rh as u32, drm_format::ABGR8888);
    stage.send(StageCtl::Surface(SurfaceCtl::Capture {
        frame: 2,
        session: 2,
        target: CaptureTarget::Output {
            output: 0,
            region: Some([rx, ry, rw, rh]),
        },
        dst,
        damage: vec![[0, 0, rw, rh]],
        immediate: true,
    }));
    assert!(matches!(wait_answer(&stage, 2), CaptureEvent::Done { .. }));
    let pic = pixels.lock().unwrap().clone();
    for (x, y) in [(0, 0), (20, 10), (39, 19)] {
        assert!(
            near(rgba(&pic, rw as u32, x, y, drm_format::ABGR8888), RED),
            "region ({x}, {y}): {:?}",
            rgba(&pic, rw as u32, x, y, drm_format::ABGR8888)
        );
    }

    let (tx, rx_) = mpsc::channel();
    let tree = vec![TreeSurface {
        surface: ROOT,
        offset: [0.0, 0.0],
        size: [40.0, 20.0],
    }];
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 50.0),
        size: [40.0, 20.0],
        tree,
        reply: tx,
    }));
    let window = rx_
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .expect("window");
    let magenta: Arc<Vec<u8>> = Arc::new([255u8, 0, 255, 255].repeat(40 * 20));
    let src = magenta.clone();
    let copy = Arc::new(move |r: [i32; 4], dst: &mut [u8], stride: usize| {
        for row in 0..r[3] as usize {
            let from = ((r[1] as usize + row) * 40 + r[0] as usize) * 4;
            dst[row * stride..row * stride + r[2] as usize * 4]
                .copy_from_slice(&src[from..from + r[2] as usize * 4]);
        }
        true
    });
    let (tx, rx_) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::ImportShm {
        buffer: 3,
        desc: ShmDesc {
            width: 40,
            height: 20,
            stride: 160,
            fourcc: drm_format::ARGB8888,
            bytes_per_pixel: 4,
            copy,
        },
        reply: Some(tx),
    }));
    rx_.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: ROOT,
        commit: Commit {
            serial: 1,
            attach: Attach::Buffer(3),
            ..Default::default()
        },
    }));
    assert!(stage.settle(Duration::from_millis(60), Duration::from_secs(10)));
    stage.send(StageCtl::Surface(SurfaceCtl::AllowWindowCapture {
        window,
        allowed: true,
    }));
    let (dst, pixels) = shm(80, 40, drm_format::ARGB8888);
    stage.send(StageCtl::Surface(SurfaceCtl::Capture {
        frame: 3,
        session: 3,
        target: CaptureTarget::Window { root: ROOT },
        dst,
        damage: vec![[0, 0, 80, 40]],
        immediate: true,
    }));
    assert!(matches!(wait_answer(&stage, 3), CaptureEvent::Done { .. }));
    let pic = pixels.lock().unwrap().clone();
    for (x, y) in [(0, 0), (40, 20), (79, 39)] {
        assert!(
            near(
                rgba(&pic, 80, x, y, drm_format::ARGB8888),
                [255, 0, 255, 255]
            ),
            "window ({x}, {y}): {:?}",
            rgba(&pic, 80, x, y, drm_format::ARGB8888)
        );
    }
    drop(magenta);

    match SyntheticProducer::for_capture(rw as u32, rh as u32, 1) {
        Ok(mut producer) => {
            let (tx, rx_) = mpsc::channel();
            stage.send(StageCtl::Surface(SurfaceCtl::ImportCaptureDmabuf {
                buffer: 40,
                desc: producer.desc(0).unwrap(),
                reply: Some(tx),
            }));
            rx_.recv_timeout(Duration::from_secs(2))
                .unwrap()
                .expect("the capture dmabuf imports");
            stage.send(StageCtl::Surface(SurfaceCtl::Capture {
                frame: 4,
                session: 4,
                target: CaptureTarget::Output {
                    output: 0,
                    region: Some([rx, ry, rw, rh]),
                },
                dst: CaptureDst::Dmabuf { buffer: 40 },
                damage: Vec::new(),
                immediate: true,
            }));
            assert!(matches!(wait_answer(&stage, 4), CaptureEvent::Done { .. }));
            let pic = producer.read(0).expect("read back");
            for (x, y) in [(0, 0), (20, 10), (39, 19)] {
                assert!(
                    near(rgba(&pic, rw as u32, x, y, drm_format::ARGB8888), RED),
                    "dmabuf ({x}, {y}): {:?}",
                    rgba(&pic, rw as u32, x, y, drm_format::ARGB8888)
                );
            }
        }
        Err(e) => eprintln!("dmabuf part skipped: {e}"),
    }
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

/// An inline sketch grant is narrower than sharing the desktop. Even an
/// explicitly public neighbor must be missing from this one-shot render.
#[test]
fn a_sketch_shares_only_the_chosen_native_root() {
    use lince_stage::proof::device::spawn_headless_with_grants;
    use lince_stage::scene::types::{Kind, Prim};
    use lince_wire::gpu::{ArenaRange, NONE, slots};
    use lince_wire::{ChunkPatch, ItemUpdate, PropPatch, Rect, StyleId, Txn};
    let (stage_ends, mut content, _dynamics) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "Sketch".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.,
        phase_offset_ns: 0,
    }];
    let (dst, pixels) = shm(W, H, drm_format::ABGR8888);
    let CaptureDst::Shm { write, .. } = dst else {
        unreachable!()
    };
    let started = spawn_headless_with_grants(
        outputs,
        StageConfig::default(),
        stage_ends,
        move |s, grants| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [0., 0.], 1.);
            let mut place = |x, color: [u8; 4]| {
                s.add_item(
                    ws,
                    Pose::flat(x, 0.),
                    [40., 25., 0.],
                    premul_rgba8(color[0], color[1], color[2], 255),
                    Authority::Authored,
                )
                .unwrap()
            };
            let neighbor = place(-80., RED);
            let shared = place(80., BLUE);
            s.set_capture_allowed(s.item_row(neighbor).unwrap(), true);
            // Proxies share one anonymous stream. Supply real, individually owned chunks.
            let mut txn = Box::new(Txn {
                turn: 1,
                ..Default::default()
            });
            for (first, item, colour) in [(0, neighbor, RED), (1, shared, BLUE)] {
                let colour = premul_rgba8(colour[0], colour[1], colour[2], 255);
                let prim = Prim::rect(
                    Kind::Rect,
                    [0., 0., 80., 50.],
                    colour,
                    0,
                    StyleId(0),
                    slots::INNER,
                    0,
                );
                grants.block.write(first, &[prim]).unwrap();
                txn.items.push(ItemUpdate {
                    item,
                    chunks: vec![ChunkPatch::Insert {
                        at: 0,
                        range: ArenaRange {
                            block: grants.block_index,
                            first,
                            count: 1,
                        },
                        bounds: Rect::from_xywh(0., 0., 80., 50.),
                        flags: 0,
                        glyph_uses: None,
                    }],
                    props: vec![PropPatch::Add {
                        slot: slots::INNER,
                        parent: NONE,
                        xf: [1., 0., 0., 1., 0., 0.],
                        flags: 0,
                        opacity: 1.,
                    }],
                    size_serial: 1,
                    ..Default::default()
                });
            }
            content.txn_tx.send(txn);
            content.txn_tx.flush();
            assert!(s.capture_sketch(91, std::collections::BTreeSet::from([shared]), write));
        },
    );
    let (stage, _grants, ()) = match started {
        Ok(parts) => parts,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    assert!(matches!(wait_answer(&stage, 91), CaptureEvent::Done { .. }));
    let image = pixels.lock().unwrap();
    let sample = |x| rgba(&image, W, x, H / 2, drm_format::ABGR8888);
    assert_eq!(sample(W / 2 - 80), [0; 4]);
    assert!(near(sample(W / 2 + 80), BLUE), "{:?}", sample(W / 2 + 80));
    stage.stop().unwrap();
}
