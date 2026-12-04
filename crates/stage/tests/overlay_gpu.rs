//! Overlay views (DECISIONS.md DR-16): a screen-space view over the canvas draws no background,
//! so where it holds nothing the canvas below shows, and what it holds stays put while the
//! canvas pans.
//!
//! Needs a Vulkan device; without one the test reports that and passes.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::spawn_headless;
use lince_stage::scene::types::premul_rgba8;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::proto::StageCtl;
use std::time::Duration;

const W: u32 = 320;
const H: u32 = 180;

fn px(img: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i], img[i + 3]]
}

fn near(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).take(3).all(|(x, y)| x.abs_diff(y) <= 2)
}

#[test]
fn an_overlay_shows_the_canvas_where_it_is_empty_and_stays_put_while_the_canvas_pans() {
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "O".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, |s| {
        let canvas = s.add_workspace();
        let view = s.add_view(0, canvas);
        s.set_camera(view, [0.0, 0.0], 1.0);
        s.add_item(
            canvas,
            Pose::flat(0.0, 0.0),
            [50.0, 30.0, 0.0],
            premul_rgba8(200, 0, 0, 255),
            Authority::Authored,
        )
        .unwrap();
        let screen = s.add_workspace();
        s.add_overlay_view(0, screen);
        s.add_item(
            screen,
            Pose::flat(40.0, 30.0),
            [30.0, 20.0, 0.0],
            premul_rgba8(0, 0, 200, 255),
            Authority::Authored,
        )
        .unwrap();
        view
    });
    let (mut stage, _grants, view) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    assert!(stage.settle(Duration::from_millis(60), Duration::from_secs(10)));
    let img = stage.snapshot(0).unwrap();
    let (red, blue) = ([200, 0, 0, 255], [0, 0, 200, 255]);
    assert!(
        near(px(&img, W / 2, H / 2), red),
        "the canvas shows through the overlay's empty area: {:?}",
        px(&img, W / 2, H / 2)
    );
    assert!(
        near(px(&img, 40, 30), blue),
        "the overlay's box: {:?}",
        px(&img, 40, 30)
    );
    stage.send(StageCtl::Camera {
        view,
        centre: [60.0, 0.0],
        zoom: 1.0,
    });
    assert!(stage.settle(Duration::from_millis(60), Duration::from_secs(10)));
    let img = stage.snapshot(0).unwrap();
    assert!(
        near(px(&img, W / 2 - 60, H / 2), red),
        "the canvas box moved: {:?}",
        px(&img, W / 2 - 60, H / 2)
    );
    assert!(
        !near(px(&img, W / 2 + 40, H / 2), red),
        "and is gone from its old place"
    );
    assert!(
        near(px(&img, 40, 30), blue),
        "the overlay's box stayed: {:?}",
        px(&img, 40, 30)
    );
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}
