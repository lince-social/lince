//! What a moving camera shows (the owner's report of 29 November: "some elements disappear when
//! I move my camera and appear when I move it back"). Elements of several kinds and sizes lie
//! over an area many times the view; the camera pans in small and large steps, zooms in and out
//! and comes back. After every step, in motion and at rest, every element whose box meets the
//! view is in the view's visible set at a level that draws it and has prims in the draw list,
//! and none lies wholly outside the view grown by the fat margin twice over; at rest, at a zoom
//! where elements are read, every element the view meets is asked of Content at Live (else it is
//! drawn as its summary or its proxy: to the user, gone).
//!
//! Runs the real Stage loop on the null harness (no GPU), on a test's virtual clock.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::shell::placements::{Authority, Pose, Row};
use lince_stage::stage::proto::StageCtl;
use lince_wire::time::test_clock::VirtualClock;
use lince_wire::{ContentEnds, ItemId, Lod, UiEvent};
use std::collections::HashMap;
use std::sync::Arc;

/// 60 Hz.
const PERIOD: u64 = 16_666_667;
const W: f64 = 800.0;
const H: f64 = 480.0;

/// Kinds of element by their box (logical px): a card, a small control, a Castle, a Sand, a
/// Protein Area, a tall column and a wide strip.
const KINDS: [[f32; 2]; 7] = [
    [240.0, 140.0],
    [44.0, 22.0],
    [980.0, 640.0],
    [300.0, 300.0],
    [2400.0, 1600.0],
    [120.0, 1800.0],
    [2600.0, 90.0],
];

struct Scene {
    stage: StageHandle,
    content: ContentEnds,
    /// Each element's item, row and world box `[x0, y0, x1, y1]`.
    boxes: Vec<(ItemId, Row, [f64; 4])>,
    /// What the Stage last asked of Content for each item.
    demand: HashMap<ItemId, Lod>,
}

/// The scattered scene: seventy elements of every kind over 8,000 × 6,000.
fn start(clock: &Arc<VirtualClock>) -> Scene {
    start_with(clock, false)
}

/// With `grid`, a 40 × 30 grid of 70 × 40 cards every 90 × 50 around the origin instead: closer
/// than the band between the core and the fat bounds (an eighth of the view: 100 × 60), so an
/// element lies in that band on every side wherever the camera is.
fn start_with(clock: &Arc<VirtualClock>, grid: bool) -> Scene {
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as f64 / (1u64 << 31) as f64
    };
    let layout = (0..if grid { 40 * 30 } else { 70 })
        .map(|k| {
            if grid {
                (
                    [70.0, 40.0],
                    (k % 40) as f64 * 90.0 - 1755.0,
                    (k / 40) as f64 * 50.0 - 725.0,
                )
            } else {
                (
                    KINDS[k % KINDS.len()],
                    next() * 8000.0 - 4000.0,
                    next() * 6000.0 - 3000.0,
                )
            }
        })
        .collect();
    start_layout(clock, layout)
}

/// Elements of the given sizes (logical px) centred at the given world points.
fn start_layout(clock: &Arc<VirtualClock>, layout: Vec<([f32; 2], f64, f64)>) -> Scene {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let output = HeadlessOutput {
        name: "C".into(),
        width: W as u32,
        height: H as u32,
        period_ns: PERIOD,
        scale: 1.0,
        phase_offset_ns: 0,
    };
    let cfg = NullStageConfig {
        outputs: vec![output],
        clock: Some(clock.clone()),
        ..Default::default()
    };
    let (stage, _grants, boxes) = spawn_null(cfg, ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let mut boxes = Vec::new();
        for ([w, h], x, y) in layout {
            let item: ItemId = s
                .add_item(
                    ws,
                    Pose::flat(x, y),
                    [w * 0.5, h * 0.5, 0.0],
                    0xFF40_5060,
                    Authority::Authored,
                )
                .expect("item");
            let row = s.item_row(item).expect("row");
            let (hw, hh) = (f64::from(w) * 0.5, f64::from(h) * 0.5);
            boxes.push((item, row, [x - hw, y - hh, x + hw, y + hh]));
        }
        boxes
    })
    .expect("stage");
    Scene {
        stage,
        content,
        boxes,
        demand: HashMap::new(),
    }
}

/// The world rectangle a camera at `centre` and `zoom` shows on the 800 × 480 output.
fn view_rect(centre: [f64; 2], zoom: f64) -> [f64; 4] {
    let (hw, hh) = (W * 0.5 / zoom, H * 0.5 / zoom);
    [
        centre[0] - hw,
        centre[1] - hh,
        centre[0] + hw,
        centre[1] + hh,
    ]
}

fn meets(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Checks what the view shows with the camera at `centre`, `zoom`; `when` names the step.
fn check(scene: &mut Scene, centre: [f64; 2], zoom: f64, rest: bool, when: &str) {
    let p = scene.stage.probe(0).expect("the Stage answers");
    while let Some(e) = scene.content.ui_rx.recv() {
        if let UiEvent::Demand { item, level, .. } = e {
            scene.demand.insert(item, level);
        }
    }
    let view = view_rect([p.centre[0], p.centre[1]], p.zoom);
    let px = 1.0 / zoom;
    assert!(
        (p.zoom - zoom).abs() < 1e-9
            && (p.centre[0] - centre[0]).abs() <= px
            && (p.centre[1] - centre[1]).abs() <= px,
        "{when}: the camera is where it was sent ({:?} at {})",
        p.centre,
        p.zoom
    );
    let (mx, my) = ((view[2] - view[0]) * 0.5, (view[3] - view[1]) * 0.5);
    let far = [view[0] - mx, view[1] - my, view[2] + mx, view[3] + my];
    let mut missing = Vec::new();
    let mut undrawn = Vec::new();
    let mut extra = Vec::new();
    let mut not_live = Vec::new();
    let mut live_in_view = Vec::new();
    let mut summary_in_view = Vec::new();
    for &(item, row, b) in &scene.boxes {
        let listed = p.visible.iter().find(|(r, _)| *r == row).map(|&(_, l)| l);
        if meets(&b, &view) {
            if let Some(l) = listed {
                if l == Lod::Live {
                    live_in_view.push(row)
                } else {
                    summary_in_view.push((row, l))
                }
            }
            match listed {
                Some(l) if l != Lod::Hidden => {
                    if !p.prims.iter().any(|pr| pr.node == row) {
                        undrawn.push(row);
                    }
                    if rest && p.zoom >= 0.4 && scene.demand.get(&item) != Some(&Lod::Live) {
                        not_live.push((row, scene.demand.get(&item).copied(), b));
                    }
                }
                _ => missing.push((row, b)),
            }
        } else if listed.is_some() && !meets(&b, &far) {
            extra.push(row);
        }
    }
    assert!(
        missing.is_empty(),
        "{when}: elements in view not listed: {missing:?}\nview {view:?}"
    );
    assert!(
        undrawn.is_empty(),
        "{when}: elements listed but not drawn: {undrawn:?}\nview {view:?}"
    );
    assert!(
        extra.is_empty(),
        "{when}: elements far outside the view listed: {extra:?}\nview {view:?}"
    );
    assert!(
        not_live.is_empty(),
        "{when}: elements in view at rest not asked for at Live: {not_live:?}\nview {view:?}"
    );
    if rest {
        if p.zoom >= 0.45 {
            assert!(
                summary_in_view.is_empty(),
                "{when}: elements in view at rest at zoom {} not drawn Live: {summary_in_view:?}",
                p.zoom
            );
        } else if p.zoom < 0.36 {
            assert!(
                live_in_view.is_empty(),
                "{when}: elements in view at rest at zoom {} drawn Live: {live_in_view:?}",
                p.zoom
            );
        } else {
            assert!(
                live_in_view.is_empty() || summary_in_view.is_empty(),
                "{when}: at rest at zoom {} some elements in view are drawn Live ({live_in_view:?}) and others not ({summary_in_view:?})",
                p.zoom
            );
        }
    }
}

/// Sends the camera, lets one frame be composed (the view still in motion) and checks; with
/// `rest`, lets it settle and checks again.
fn step(scene: &mut Scene, centre: [f64; 2], zoom: f64, rest: bool, when: &str) {
    scene.stage.send(StageCtl::Camera {
        view: 0,
        centre,
        zoom,
    });
    assert!(scene.stage.step_clock(PERIOD), "the Stage answers");
    check(scene, centre, zoom, false, &format!("{when} (moving)"));
    if rest {
        for _ in 0..12 {
            assert!(scene.stage.step_clock(PERIOD), "the Stage answers");
        }
        check(scene, centre, zoom, true, &format!("{when} (at rest)"));
    }
}

#[test]
fn every_element_the_view_meets_is_drawn_while_the_camera_pans_zooms_and_comes_back() {
    let clock = VirtualClock::new();
    let mut scene = start(&clock);
    for _ in 0..12 {
        assert!(scene.stage.step_clock(PERIOD), "the Stage answers");
    }
    check(&mut scene, [0.0, 0.0], 1.0, true, "start");
    let mut c = [0.0f64, 0.0];
    let mut z = 1.0f64;
    for k in 0..40 {
        c[0] += 37.0;
        step(&mut scene, c, z, k % 10 == 9, &format!("small pan {k}"));
    }
    for k in 0..8 {
        c[1] += 900.0 * if k < 4 { 1.0 } else { -1.0 };
        c[0] -= 700.0;
        step(&mut scene, c, z, k % 2 == 1, &format!("large pan {k}"));
    }
    for k in 0..14 {
        z *= 1.07;
        step(&mut scene, c, z, k % 5 == 4, &format!("zoom in {k}"));
    }
    for k in 0..20 {
        c[0] += 23.0;
        c[1] -= 11.0;
        step(&mut scene, c, z, k % 7 == 6, &format!("zoomed-in pan {k}"));
    }
    for k in 0..40 {
        z /= 1.09;
        step(&mut scene, c, z, k % 8 == 7, &format!("zoom out {k}"));
    }
    for k in 0..12 {
        c[0] += 500.0;
        step(&mut scene, c, z, k % 4 == 3, &format!("overview pan {k}"));
    }
    step(&mut scene, [0.0, 0.0], 1.0, true, "jump back");
    for k in 0..30 {
        let t = f64::from(k) / 29.0;
        step(
            &mut scene,
            [3000.0 * t, -2000.0 * t],
            1.0 + t,
            k % 6 == 5,
            &format!("diagonal {k}"),
        );
    }
    for k in 0..30 {
        let t = 1.0 - f64::from(k) / 29.0;
        step(
            &mut scene,
            [3000.0 * t, -2000.0 * t],
            1.0 + t,
            k % 6 == 5,
            &format!("diagonal back {k}"),
        );
    }
    scene.stage.stop().expect("clean stop");
}

/// A pan that stops short of the fat margin's edge: the view is not classified again, and the
/// cards it brought into view — seen at the last classification in the margin, outside the core —
/// must still be asked for at Live once the camera rests on them. Every distance up to the margin
/// in each direction, at rest after each, and back.
#[test]
fn cards_a_short_pan_brings_into_view_are_asked_for_at_live_at_rest() {
    let clock = VirtualClock::new();
    let mut scene = start_with(&clock, true);
    for _ in 0..12 {
        assert!(scene.stage.step_clock(PERIOD), "the Stage answers");
    }
    check(&mut scene, [0.0, 0.0], 1.0, true, "start");
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (1.0, 1.0)] {
        for k in 1..=6 {
            let d = 30.0 * f64::from(k);
            let c = [dx * d, dy * d * 0.6];
            step(
                &mut scene,
                c,
                1.0,
                true,
                &format!("pan ({dx}, {dy}) by {d}"),
            );
            step(
                &mut scene,
                [0.0, 0.0],
                1.0,
                true,
                &format!("back from ({dx}, {dy}) by {d}"),
            );
        }
    }
    scene.stage.stop().expect("clean stop");
}

/// A board like the Kanban Castle's (the parity capture of 29 November): seventeen columns side by
/// side under one header strip, scaled to the 800 × 480 output as the board is to 1920 × 1080.
/// The capture's steps — overview at 0.48, back to 1, out to 0.4 — bring columns into view at a
/// zoom between the Live threshold and its hysteresis that the view has never classified: they
/// were drawn as their summaries (black boxes) beside the columns seen before, still Live. Then a
/// zoom out and in by small steps that stops just past the Live threshold, within the 3 % that
/// classifies again: the columns must be Live at rest. And a pan at 0.4 over columns not yet seen.
#[test]
fn columns_a_zoom_brings_into_view_are_drawn_at_the_level_their_scale_calls_for() {
    let clock = VirtualClock::new();
    let mut layout: Vec<([f32; 2], f64, f64)> = (-8..=8)
        .map(|k| ([280.0, 270.0], f64::from(k) * 280.0, 0.0))
        .collect();
    layout.push(([4760.0, 34.0], 0.0, -152.0));
    let mut scene = start_layout(&clock, layout);
    for _ in 0..12 {
        assert!(scene.stage.step_clock(PERIOD), "the Stage answers");
    }
    check(&mut scene, [0.0, 0.0], 1.0, true, "start");
    for (z, when) in [
        (0.48, "overview"),
        (1.0, "back to 1"),
        (0.4, "out to 0.4"),
        (0.37, "out to 0.37"),
        (1.0, "in to 1"),
    ] {
        step(&mut scene, [0.0, 0.0], z, true, when);
    }
    let mut z = 1.0f64;
    while z > 0.3 {
        z /= 1.06;
        step(
            &mut scene,
            [0.0, 0.0],
            z,
            true,
            &format!("zoom out to {z:.3}"),
        );
    }
    for z in [0.33, 0.36, 0.39, 0.42, 0.44, 0.452] {
        step(&mut scene, [0.0, 0.0], z, true, &format!("zoom in to {z}"));
    }
    step(&mut scene, [0.0, 0.0], 1.0, true, "in to 1 again");
    step(&mut scene, [0.0, 0.0], 0.4, true, "out to 0.4 again");
    for k in 1..=12 {
        step(
            &mut scene,
            [f64::from(k) * 140.0, 0.0],
            0.4,
            k % 3 == 0,
            &format!("pan at 0.4, {k}"),
        );
    }
    scene.stage.stop().expect("clean stop");
}
