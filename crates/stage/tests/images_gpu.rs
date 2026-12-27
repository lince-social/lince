use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::scene::types::{Kind, Prim, premul_rgba8};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::proto::StageCtl;
use lince_wire::gpu::{ArenaRange, NONE, chunk_flags, slots};
use lince_wire::{
    BlockGrant, ChunkPatch, ContentEnds, ItemId, ItemUpdate, PropPatch, Rect, ShellRequest,
    StyleId, Txn,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

const W: u32 = 640;
const H: u32 = 360;
const BOX: [u32; 2] = [200, 120];
const X0: u32 = W / 2 - BOX[0] / 2;
const Y0: u32 = H / 2 - BOX[1] / 2;
const SLOT: u32 = slots::SURFACE;
const GREY: [u8; 4] = [60, 60, 60, 255];

struct Fake {
    ends: ContentEnds,
    block: BlockGrant,
    block_index: u16,
    next: u32,
    turn: u64,
}

impl Fake {
    fn push(&mut self, mut txn: Txn) {
        self.turn += 1;
        txn.turn = self.turn;
        self.ends.txn_tx.send(Box::new(txn));
        self.ends.txn_tx.flush();
    }

    fn chunk(&mut self, prims: &[Prim]) -> ArenaRange {
        let first = self.next;
        self.block.write(first, prims).unwrap();
        self.next += prims.len() as u32;
        ArenaRange {
            block: self.block_index,
            first,
            count: prims.len() as u32,
        }
    }
}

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

fn start() -> Option<(DeviceStage, Fake, ItemId)> {
    let (stage_ends, ends, _dynamics_ends) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "I".into(),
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
    match started {
        Ok((stage, grants, item)) => Some((
            stage,
            Fake {
                ends,
                block: grants.block,
                block_index: grants.block_index,
                next: 0,
                turn: 0,
            },
            item,
        )),
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn halves(w: u32, h: u32) -> Arc<[u8]> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for _y in 0..h {
        for x in 0..w {
            v.extend_from_slice(if x < w / 2 {
                &[255, 0, 0, 255]
            } else {
                &[0, 0, 255, 255]
            });
        }
    }
    v.into()
}

fn checker(w: u32, h: u32) -> Arc<[u8]> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            v.extend_from_slice(if (x + y) % 2 == 0 {
                &[0, 0, 0, 255]
            } else {
                &[255, 255, 255, 255]
            });
        }
    }
    v.into()
}

fn show(content: &mut Fake, item: ItemId, node: u32, prims: &[Prim]) {
    let range = content.chunk(prims);
    let bounds = Rect::from_xywh(0.0, 0.0, BOX[0] as f32, BOX[1] as f32);
    content.push(Txn {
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
        ..Default::default()
    });
}

#[test]
fn pictures_draw_nothing_until_they_land_then_their_pixels_and_their_mips() {
    let Some((mut stage, mut content, item)) = start() else {
        return;
    };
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
    show(&mut content, item, node, &prims);
    let img = settled_snapshot(&mut stage);
    let centre = (X0 + BOX[0] / 2, Y0 + BOX[1] / 2);
    assert!(
        near(px(&img, centre.0, centre.1), GREY, 1),
        "no picture yet: the placeholder shows: {:?}",
        px(&img, centre.0, centre.1)
    );

    content.push(Txn {
        shell: vec![ShellRequest::Image {
            slot: SLOT,
            width: BOX[0],
            height: BOX[1],
            pixels: halves(BOX[0], BOX[1]),
        }],
        ..Default::default()
    });
    assert!(
        stage.wait_until(Duration::from_secs(10), |s| s
            .images_landed
            .load(Ordering::Relaxed)
            == 1),
        "lands"
    );
    let uploads = lince_stage::gpu::ledger::snapshot()
        .iter()
        .find(|u| u.owner == lince_stage::gpu::ledger::Owner::PictureUploads)
        .map_or(0, |u| u.allocations);
    println!("upload buffers made for the first picture: {uploads}");
    if std::env::var("LINCE_STAGE_HOST_COPY").is_ok_and(|v| v == "off") {
        assert!(uploads > 0, "the copy path, forced");
    }
    let img = settled_snapshot(&mut stage);
    for (x, y, want) in [
        (X0 + 2, Y0 + 2, [255, 0, 0, 255]),
        (X0 + 99, Y0 + 60, [255, 0, 0, 255]),
        (X0 + 100, Y0 + 60, [0, 0, 255, 255]),
        (X0 + BOX[0] - 1, Y0 + BOX[1] - 1, [0, 0, 255, 255]),
    ] {
        assert!(
            near(px(&img, x, y), want, 1),
            "({x}, {y}): {:?}, want {want:?}",
            px(&img, x, y)
        );
    }
    assert!(
        !near(px(&img, X0 - 1, Y0 + 60), [255, 0, 0, 255], 40),
        "nothing outside the box"
    );
    stage.send(StageCtl::Redraw { output: 0 });
    let full = settled_snapshot(&mut stage);
    assert!(img == full, "partial redraw equals full redraw");

    content.push(Txn {
        shell: vec![ShellRequest::Image {
            slot: SLOT,
            width: BOX[0] * 4,
            height: BOX[1] * 4,
            pixels: checker(BOX[0] * 4, BOX[1] * 4),
        }],
        ..Default::default()
    });
    assert!(
        stage.wait_until(Duration::from_secs(10), |s| s
            .images_landed
            .load(Ordering::Relaxed)
            == 2),
        "the replacement lands"
    );
    let img = settled_snapshot(&mut stage);
    for (x, y) in [(centre.0, centre.1), (X0 + 7, Y0 + 9), (X0 + 150, Y0 + 100)] {
        let p = px(&img, x, y);
        assert!(
            near(p, [188, 188, 188, 255], 3),
            "({x}, {y}) is linear-light grey: {p:?}"
        );
    }

    content.push(Txn {
        shell: vec![ShellRequest::DropImage { slot: SLOT }],
        ..Default::default()
    });
    assert!(stage.wait_until(
        Duration::from_secs(5),
        |s| s.image_bytes.load(Ordering::Relaxed) == 0
    ));
    let img = settled_snapshot(&mut stage);
    assert!(
        near(px(&img, centre.0, centre.1), GREY, 1),
        "dropped: {:?}",
        px(&img, centre.0, centre.1)
    );
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

#[test]
fn glyph_masks_use_pixel_coverage_at_integral_fractional_and_reduced_sizes() {
    let Some((mut stage, mut content, item)) = start() else {
        return;
    };
    let node = slots::INNER;
    let mask = |x, y, side| {
        Prim::surface(
            Kind::Image,
            [x, y, side, side],
            SLOT,
            u32::MAX,
            lince_wire::prim_flags::ALPHA_MASK,
            node,
            0,
        )
    };
    show(
        &mut content,
        item,
        node,
        &[
            Prim::rect(
                Kind::Rect,
                [0.0, 0.0, BOX[0] as f32, BOX[1] as f32],
                premul_rgba8(0, 0, 0, 255),
                0,
                StyleId(0),
                node,
                0,
            ),
            mask(12.4, 14.4, 16.0),
            mask(48.0, 20.0, 20.5),
            mask(92.0, 20.0, 8.0),
        ],
    );
    let mut pixels = Vec::<u8>::with_capacity(128 * 128 * 4);
    for y in 0..128 {
        for x in 0..128 {
            let on = (56..72).contains(&x) || (56..72).contains(&y);
            pixels.extend_from_slice(&[if on { 255 } else { 0 }; 4]);
        }
    }
    content.push(Txn {
        shell: vec![ShellRequest::Image {
            slot: SLOT,
            width: 128,
            height: 128,
            pixels: pixels.into(),
        }],
        ..Default::default()
    });
    assert!(stage.wait_until(
        Duration::from_secs(10),
        |s| s.images_landed.load(Ordering::Relaxed) == 1
    ));
    let img = settled_snapshot(&mut stage);
    let ink = |x: u32, y: u32| px(&img, X0 + x, Y0 + y)[0];
    assert!(ink(18, 18) <= 4 && ink(21, 18) <= 4);
    assert!(ink(19, 18) >= 251 && ink(20, 18) >= 251);
    let coverage: f32 = (48..69).map(|x| f32::from(ink(x, 25)) / 255.0).sum();
    assert!((coverage - 20.5 / 8.0).abs() < 0.18, "{coverage}");
    for x in [95, 96] {
        assert!(ink(x, 22).abs_diff(128) < 4, "{}", ink(x, 22));
    }
    stage.stop().unwrap();
}
