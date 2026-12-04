//! The selection's outlines on the GPU (render's DR-56): a hairline of one device px in the accent
//! colour just inside each selected card, at any zoom, with nothing drawn inside it; the live
//! rectangle the same. The test plays Content. Needs a Vulkan device; without one it reports that
//! and passes.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, StageConfig};
use lince_wire::{
    CursorShape, HitMap, HitRegion, ItemUpdate, Mods, NodeRef, Txn, button, hit_flags,
};
use std::sync::Arc;
use std::time::Duration;

const W: u32 = 400;
const H: u32 = 240;
/// `shell::select::OUTLINE_COLOUR`: opaque (99, 102, 241), Lince Dark's accent.
const ACCENT: [u8; 3] = [99, 102, 241];
/// The card's own colour.
const CARD: [u8; 3] = [32, 32, 32];

fn px(img: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

fn frame(stage: &mut DeviceStage) -> Vec<u8> {
    assert!(
        stage.settle(Duration::from_millis(60), Duration::from_secs(20)),
        "the Stage settles"
    );
    stage.snapshot(0).expect("an image")
}

/// The ring of the box `[x0, x1) × [y0, y1)` (device px): its outermost px are the accent; the px
/// one further in, and the centre, are what `inside` says was there without it.
fn assert_ring(
    img: &[u8],
    [x0, y0, x1, y1]: [u32; 4],
    inside: &dyn Fn(u32, u32) -> [u8; 3],
    what: &str,
) {
    let (mx, my) = ((x0 + x1) / 2, (y0 + y1) / 2);
    for (x, y, side) in [
        (x0, my, "left"),
        (x1 - 1, my, "right"),
        (mx, y0, "top"),
        (mx, y1 - 1, "bottom"),
    ] {
        assert!(
            near(px(img, x, y), ACCENT, 6),
            "{what}: the {side} edge at ({x}, {y}) is the accent, not {:?}",
            px(img, x, y)
        );
    }
    for (x, y, side) in [
        (x0 + 1, my, "left"),
        (x1 - 2, my, "right"),
        (mx, y0 + 1, "top"),
        (mx, y1 - 2, "bottom"),
        (mx, my, "centre"),
    ] {
        assert!(
            near(px(img, x, y), inside(x, y), 6),
            "{what}: inside the ring ({side}) at ({x}, {y}) is {:?}, not {:?}",
            inside(x, y),
            px(img, x, y)
        );
    }
}

#[test]
fn a_selected_card_is_outlined_by_one_device_px_at_any_zoom_and_so_is_the_live_rectangle() {
    let (stage_ends, mut content, _dynamics) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "M".into(),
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
        let item = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .unwrap();
        (view, item)
    });
    let (mut stage, _grants, (view, item)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let map = Arc::new(HitMap::new(vec![HitRegion::rect(
        [0.0, 0.0, 200.0, 100.0],
        NodeRef(10),
        1,
        hit_flags::DRAG,
        CursorShape::Default,
    )]));
    content.txn_tx.send(Box::new(Txn {
        turn: 1,
        items: vec![ItemUpdate {
            item,
            hit: Some(map),
            ..Default::default()
        }],
        ..Default::default()
    }));
    content.txn_tx.flush();
    let before = frame(&mut stage);
    assert!(
        near(px(&before, 100, 120), CARD, 6),
        "the card unselected: {:?}",
        px(&before, 100, 120)
    );

    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [200.0, 120.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [200.0, 120.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    let img = frame(&mut stage);
    assert_ring(&img, [100, 70, 300, 170], &|_, _| CARD, "zoom 1");

    stage.send(StageCtl::Camera {
        view,
        centre: [0.0, 0.0],
        zoom: 0.5,
    });
    let half = frame(&mut stage);
    assert_ring(&half, [150, 95, 250, 145], &|_, _| CARD, "zoom 0.5");

    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [20.0, 20.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [80.0, 60.0],
        kind: PointerCtl::Motion,
    });
    let img = frame(&mut stage);
    assert_ring(
        &img,
        [20, 20, 80, 60],
        &|x, y| px(&half, x, y),
        "the live rectangle",
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [80.0, 60.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    stage.stop().unwrap();
}
