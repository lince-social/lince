//! The three text paths on the GPU (`04c` C6): EXACT, LADDER and CURVE draw the same labels
//! with nearly the same ink, and in every path a partial redraw equals a full redraw bit for bit.
//!
//! The scene is rendered once per forced path (a view's `text_mode`), and once with no text at
//! all; the ink of a path is how far its image departs from the image without text. Images are
//! written next to the test's build output for a look by eye.
//!
//! Needs a Vulkan device; without one the test reports that and passes vacuously.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::{Rig, RigConfig};
use lince_stage::proof::{bring_up, settle};
use lince_stage::stage::TextMode;
use lince_stage::stage::proto::StageCtl;
use std::sync::atomic::Ordering;
use std::time::Duration;

const W: u32 = 640;
const H: u32 = 360;

fn snapshot(rig: &mut Rig) -> Vec<u8> {
    let before = rig.status.snapshot_count.load(Ordering::Relaxed);
    rig.send(StageCtl::Snapshot { output: 0 });
    assert!(
        rig.wait_until(Duration::from_secs(10), |s| s
            .snapshot_count
            .load(Ordering::Relaxed)
            > before),
        "no snapshot"
    );
    rig.status
        .snapshots
        .lock()
        .unwrap()
        .pop()
        .expect("the headless host reads its image back")
        .bgra
}

fn after(rig: &mut Rig, change: StageCtl) -> Vec<u8> {
    let before = rig.status.frames[0].load(Ordering::Relaxed);
    rig.send(change);
    assert!(
        rig.wait_until(Duration::from_secs(10), |s| s.frames[0]
            .load(Ordering::Relaxed)
            > before),
        "the change caused no frame"
    );
    settle(rig, 1).expect("settles");
    snapshot(rig)
}

fn write_ppm(name: &str, bgra: &[u8]) {
    let mut out = format!("P6\n{W} {H}\n255\n").into_bytes();
    for px in bgra.as_chunks::<4>().0 {
        out.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let _ = std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name),
        out,
    );
}

/// Renders the scene with one forced text path; returns (image at rest, partial == full held).
/// `live`: the titles and bodies are Live text, scaled with the view at zoom 1 (DR-50), instead of
/// screen-sized labels.
fn render(mode: TextMode, live: bool) -> Option<(Vec<u8>, bool)> {
    let mut cfg = RigConfig {
        second_output: false,
        headless_outputs: Some(vec![HeadlessOutput {
            name: "T".into(),
            width: W,
            height: H,
            period_ns: 16_666_667,
            scale: 1.0,
            phase_offset_ns: 0,
        }]),
        ..Default::default()
    };
    cfg.scene.items = 24;
    cfg.scene.cols = 6;
    cfg.scene.edges = 0;
    cfg.scene.idle_items = 0;
    cfg.scene.zoom = 0.42;
    cfg.scene.look.label_px = 14.0;
    cfg.scene.look.line_px = 17.0;
    cfg.scene.look.body_lines = 1;
    if live {
        cfg.scene.look.live_text = true;
        cfg.scene.zoom = 1.0;
    }
    cfg.stage.text_mode = mode;
    let mut rig = match Rig::start(cfg) {
        Ok(rig) => rig,
        Err(e) if e.contains("Vulkan") || e.contains("no suitable") => {
            eprintln!("skipped: no Vulkan device ({e})");
            return None;
        }
        Err(e) => panic!("{e}"),
    };
    bring_up(&rig).expect("bring-up");
    let rest = snapshot(&mut rig);
    let focus = rig.info.focus_item;
    rig.send(StageCtl::Focus { item: focus });
    let partial = after(
        &mut rig,
        StageCtl::Key {
            code: 'W' as u32,
            t_dev: lince_stage::time::now_ns(),
        },
    );
    let full = after(&mut rig, StageCtl::Redraw { output: 0 });
    let same = partial == full;
    if !same {
        write_ppm(&format!("text-{mode:?}-{live}-partial.ppm"), &partial);
        write_ppm(&format!("text-{mode:?}-{live}-full.ppm"), &full);
    }
    rig.finish().expect("clean shutdown");
    Some((rest, same))
}

/// Total departure of `img` from `base`, over the three colour channels.
fn ink(img: &[u8], base: &[u8]) -> f64 {
    img.iter()
        .zip(base)
        .enumerate()
        .filter(|(i, _)| i % 4 != 3)
        .map(|(_, (a, b))| (*a as f64 - *b as f64).abs())
        .sum()
}

#[test]
fn the_three_paths_draw_the_same_labels_and_partial_frames_equal_full_ones() {
    three_paths(false);
}

/// Live text at rest (DR-50): the view's exact context is set at a steady scale, so the exact path
/// draws Live text, with the ink and in the places the curve path does — the hand-over at a settle
/// shows no jump in weight or position beyond hinting.
#[test]
fn live_text_draws_the_same_on_the_three_paths() {
    three_paths(true);
}

fn three_paths(live: bool) {
    let Some((none, _)) = render(TextMode::None, live) else {
        return;
    };
    let mut results = Vec::new();
    for mode in [TextMode::Exact, TextMode::Ladder, TextMode::Curve] {
        let (img, same) = render(mode, live).expect("device present");
        write_ppm(&format!("text-{mode:?}-{live}.ppm"), &img);
        assert!(
            same,
            "{mode:?}: partial and full redraw differ (images written to {})",
            env!("CARGO_TARGET_TMPDIR")
        );
        results.push((mode, img));
    }
    write_ppm(&format!("text-None-{live}.ppm"), &none);
    let exact_ink = ink(&results[0].1, &none);
    assert!(
        exact_ink > 1.0e5,
        "the exact path drew the labels: {exact_ink}"
    );
    for (mode, img) in &results[1..] {
        let k = ink(img, &none);
        let ratio = k / exact_ink;
        assert!(
            (0.8..=1.25).contains(&ratio),
            "{mode:?}: ink {k} against exact {exact_ink} (ratio {ratio:.3})"
        );
        let diff = ink(img, &results[0].1) / exact_ink;
        assert!(
            diff < 0.6,
            "{mode:?}: differs from exact by {diff:.3} of the text's ink"
        );
        eprintln!(
            "{} {mode:?}: ink ratio {ratio:.3}, difference {diff:.3} of exact's ink",
            if live { "live" } else { "labels" }
        );
    }
}
