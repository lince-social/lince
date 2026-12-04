//! The colour pickers (`05k`: single primitives computed on the GPU; DECISIONS.md DR-17):
//! PickerHsv shows saturation across and value down at the hue its colour word carries,
//! PickerHue the hues along its longer side.
//!
//! The test plays Content. Needs a Vulkan device; without one it reports that and passes.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::spawn_headless;
use lince_stage::scene::types::{Kind, Prim, premul_rgba8};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_wire::gpu::{ArenaRange, NONE, slots};
use lince_wire::{ChunkPatch, ItemUpdate, PropPatch, Rect, StyleId, Txn};
use std::time::Duration;

const W: u32 = 320;
const H: u32 = 180;

fn px(img: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i], img[i + 3]]
}

fn near(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
    a.iter().zip(b).take(3).all(|(x, y)| x.abs_diff(y) <= tol)
}

#[test]
fn pickers_compute_their_colours() {
    let (stage_ends, mut content, _dynamics) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "P".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        s.set_camera(view, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 60.0, 0.0],
            premul_rgba8(20, 20, 30, 255),
            Authority::Authored,
        )
        .unwrap()
    });
    let (mut stage, mut grants, item) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let node = slots::INNER;
    let hue = (65535.0f32 / 3.0).round() as u32;
    let prims = [
        Prim::rect(
            Kind::PickerHsv,
            [0.0, 0.0, 100.0, 100.0],
            hue | (255 << 24),
            0,
            StyleId(0),
            node,
            0,
        ),
        Prim::rect(
            Kind::PickerHue,
            [100.0, 0.0, 100.0, 20.0],
            255 << 24,
            0,
            StyleId(0),
            node,
            0,
        ),
    ];
    grants.block.write(0, &prims).unwrap();
    let range = ArenaRange {
        block: grants.block_index,
        first: 0,
        count: 2,
    };
    let upd = ItemUpdate {
        item,
        chunks: vec![ChunkPatch::Insert {
            at: 0,
            range,
            bounds: Rect::from_xywh(0.0, 0.0, 200.0, 120.0),
            flags: 0,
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
    content.txn_tx.send(Box::new(Txn {
        turn: 1,
        items: vec![upd],
        ..Default::default()
    }));
    content.txn_tx.flush();
    std::thread::sleep(Duration::from_millis(100));
    assert!(stage.settle(Duration::from_millis(60), Duration::from_secs(10)));
    let img = stage.snapshot(0).unwrap();
    let (x0, y0) = (W / 2 - 100, H / 2 - 60);
    assert!(
        near(px(&img, x0 + 1, y0 + 1), [255, 255, 255, 255], 8),
        "white {:?}",
        px(&img, x0 + 1, y0 + 1)
    );
    assert!(
        near(px(&img, x0 + 98, y0 + 1), [0, 255, 0, 255], 8),
        "green {:?}",
        px(&img, x0 + 98, y0 + 1)
    );
    assert!(
        near(px(&img, x0 + 50, y0 + 98), [0, 0, 0, 255], 8),
        "black {:?}",
        px(&img, x0 + 50, y0 + 98)
    );
    assert!(
        near(px(&img, x0 + 101, y0 + 10), [255, 0, 0, 255], 32),
        "red {:?}",
        px(&img, x0 + 101, y0 + 10)
    );
    assert!(
        near(px(&img, x0 + 150, y0 + 10), [0, 255, 255, 255], 16),
        "cyan {:?}",
        px(&img, x0 + 150, y0 + 10)
    );
    assert!(
        near(px(&img, x0 + 167, y0 + 10), [0, 0, 255, 255], 24),
        "blue {:?}",
        px(&img, x0 + 167, y0 + 10)
    );
    stage.stop().unwrap();
}
