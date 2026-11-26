//! Image test: a partial redraw under a damage scissor equals a full redraw, bit for bit
//! (`04d` §7 P2 criterion, `02h` §5 step 3; built here because P1's typing path depends on it).
//!
//! The test drives the real Stage, with the Content stand-in and the raster worker, on the
//! headless host. For each kind of change it reads the output back twice: after the partial
//! frame that the change caused, and after a forced full redraw of the same scene. The two
//! images must be identical.
//!
//! Needs a Vulkan device; without one the test reports that and passes vacuously.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::scenarios::{bring_up, settle};
use lince_stage::proof::{Rig, RigConfig};
use lince_stage::scene::types::premul_rgba8;
use lince_stage::stage::proto::StageCtl;
use std::sync::atomic::Ordering;
use std::time::Duration;

const W: u32 = 800;
const H: u32 = 480;

fn snapshot(rig: &mut Rig) -> Vec<u8> {
    let before = rig.status.snapshot_count.load(Ordering::Relaxed);
    rig.send(StageCtl::Snapshot { output: 0 });
    assert!(rig.wait_until(Duration::from_secs(10), |s| s.snapshot_count.load(Ordering::Relaxed) > before), "no snapshot");
    let image = rig.status.snapshots.lock().unwrap().pop().expect("the headless host reads its image back");
    assert_eq!((image.width, image.height), (W, H));
    image.bgra
}

fn frames(rig: &Rig) -> u64 {
    rig.status.frames[0].load(Ordering::Relaxed)
}

/// Applies `change`, waits for the frame it causes and for rest, and returns the image.
fn after(rig: &mut Rig, change: StageCtl) -> Vec<u8> {
    let before = frames(rig);
    rig.send(change);
    assert!(rig.wait_until(Duration::from_secs(10), |s| s.frames[0].load(Ordering::Relaxed) > before), "the change caused no frame");
    settle(rig, 1).expect("settles");
    snapshot(rig)
}

fn write_ppm(name: &str, bgra: &[u8]) {
    let mut out = format!("P6\n{W} {H}\n255\n").into_bytes();
    for px in bgra.as_chunks::<4>().0 {
        out.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let _ = std::fs::write(std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name), out);
}

/// Asserts that two images are identical. On a mismatch, writes both images and a mask of
/// the differing pixels next to the test's build output and reports where they differ.
fn assert_same(what: &str, partial: &[u8], full: &[u8]) {
    let (a, b) = (partial.as_chunks::<4>().0, full.as_chunks::<4>().0);
    let differing: Vec<usize> = a.iter().zip(b).enumerate().filter(|(_, (x, y))| x != y).map(|(i, _)| i).collect();
    if differing.is_empty() {
        return;
    }
    let (w, h) = (W as usize, H as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    let mut mask = vec![0u8; w * h * 4];
    for &i in &differing {
        x0 = x0.min(i % w);
        x1 = x1.max(i % w);
        y0 = y0.min(i / w);
        y1 = y1.max(i / w);
        mask[i * 4..i * 4 + 4].copy_from_slice(&[255, 255, 255, 255]);
    }
    write_ppm("partial.ppm", partial);
    write_ppm("full.ppm", full);
    write_ppm("diff.ppm", &mask);
    panic!("{what}: partial and full redraw differ in {} pixels within ({x0},{y0})-({x1},{y1}); images written to {}", differing.len(), env!("CARGO_TARGET_TMPDIR"));
}

#[test]
fn partial_redraw_equals_full_redraw_bit_for_bit() {
    let mut cfg = RigConfig {
        second_output: false,
        headless_outputs: Some(vec![HeadlessOutput { name: "T".into(), width: W, height: H, period_ns: 16_666_667, scale: 1.0, phase_offset_ns: 0 }]),
        ..Default::default()
    };
    cfg.scene.items = 96;
    cfg.scene.cols = 12;
    cfg.scene.edges = 150;
    cfg.scene.idle_items = 0;
    cfg.scene.zoom = 0.3;
    // Shadows reach beyond the box, so chunk bounds beyond the placement are exercised too.
    cfg.scene.look.shadow = Some(([0.0, 6.0, 10.0, 0.0], premul_rgba8(0, 0, 0, 120)));
    let mut rig = match Rig::start(cfg) {
        Ok(rig) => rig,
        Err(e) if e.contains("Vulkan") || e.contains("no suitable") => {
            eprintln!("skipped: no Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    bring_up(&rig).expect("bring-up");
    let focus = rig.info.focus_item;
    let mut partial_frames_expected = 0;

    // 1. A key: Content re-encodes one label; the Stage patches one command and redraws one
    //    rectangle. Several keys, so glyphs new to the atlas and glyphs already in it are
    //    both covered.
    rig.send(StageCtl::Focus { item: focus });
    // One key first that is not counted: Content's answer to the focus and the last of bring-up's
    // patches may still be arriving, and with them over the damage's rectangle limit the frame
    // that carries the key is a whole one, by design (an overloaded region is redrawn whole).
    // Every change after it is the only damage of its frame.
    let _ = after(&mut rig, StageCtl::Key { code: 'w' as u32, t_dev: lince_stage::time::now_ns() });
    for (k, ch) in "xQ7".chars().enumerate() {
        let partial = after(&mut rig, StageCtl::Key { code: ch as u32, t_dev: lince_stage::time::now_ns() });
        let full = after(&mut rig, StageCtl::Redraw { output: 0 });
        assert_same(&format!("key {k}"), &partial, &full);
        partial_frames_expected += 1;
    }

    // 2. A moved item: one root record; the old and the new box are redrawn. The move makes
    //    the item overlap its neighbours, so stacking order inside the scissor matters.
    let centre = rig.info.centre;
    for (k, (dx, dy)) in [(37.0, 21.0), (-150.5, 90.25), (400.0, -260.0)].into_iter().enumerate() {
        let partial = after(&mut rig, StageCtl::Move { item: focus, x: centre[0] + dx, y: centre[1] + dy });
        let full = after(&mut rig, StageCtl::Redraw { output: 0 });
        assert_same(&format!("move {k}"), &partial, &full);
        partial_frames_expected += 1;
    }

    // The image is not trivially uniform: something was drawn.
    let image = snapshot(&mut rig);
    let pixels = image.as_chunks::<4>().0;
    assert!(pixels.iter().any(|px| px != &pixels[0]), "the image is one flat colour");

    // The frames that followed the changes really were partial redraws.
    let report = rig.finish().expect("clean shutdown");
    let partial: Vec<_> = report.stage.frames[0].iter().filter(|r| r.class == 0).collect();
    let every: Vec<(u8, u32, u32, u32, u32, u32, u32)> = report.stage.frames[0].iter().map(|r| (r.class, r.n.damage_px, r.n.commands, r.n.txns_applied, r.n.view_updates, r.n.list_rebuilds, r.target_age as u32)).collect();
    assert!(partial.len() >= partial_frames_expected, "expected at least {partial_frames_expected} partial frames, saw {}; every frame's (class, damage px, commands): {every:?}", partial.len());
    let output_px = (W * H) as u64;
    let mut filtered = 0;
    for r in &partial {
        assert!((r.n.damage_px as u64) < output_px, "a partial frame damaged the whole output");
        // Under a quarter of the output the damage-filtered subset is replayed, not the list.
        if (r.n.damage_px as u64) < output_px / 4 {
            assert!(r.n.commands < 60, "a small partial frame replayed {} commands", r.n.commands);
            filtered += 1;
        }
    }
    assert!(filtered >= 2, "key frames are small partial frames: {filtered}");
    assert_eq!(report.stage.counters.frames_skipped, 0);
}

/// The packed-summary fallback (`04d` §8 item 5) draws the same prims through one sub-draw
/// instead of one per item: the image must not change.
#[test]
fn packed_summaries_draw_the_same_image() {
    let render = |pack: bool| -> Option<Vec<u8>> {
        let mut cfg = RigConfig {
            second_output: false,
            headless_outputs: Some(vec![HeadlessOutput { name: "T".into(), width: W, height: H, period_ns: 16_666_667, scale: 1.0, phase_offset_ns: 0 }]),
            ..Default::default()
        };
        cfg.scene.items = 96;
        cfg.scene.cols = 12;
        cfg.scene.edges = 150;
        cfg.scene.idle_items = 0;
        cfg.scene.zoom = 0.3;
        cfg.stage.pack_summaries = pack;
        let mut rig = match Rig::start(cfg) {
            Ok(rig) => rig,
            Err(e) if e.contains("Vulkan") || e.contains("no suitable") => {
                eprintln!("skipped: no Vulkan device ({e})");
                return None;
            }
            Err(e) => panic!("{e}"),
        };
        bring_up(&rig).expect("bring-up");
        // A key on a packed list goes through a rebuild instead of a patch.
        let focus = rig.info.focus_item;
        rig.send(StageCtl::Focus { item: focus });
        let _ = after(&mut rig, StageCtl::Key { code: 'k' as u32, t_dev: lince_stage::time::now_ns() });
        let image = after(&mut rig, StageCtl::Redraw { output: 0 });
        let report = rig.finish().expect("clean shutdown");
        let commands = report.stage.frames[0].last().map_or(0, |r| r.n.commands);
        if pack {
            assert!(commands <= 4, "packed: a few commands, saw {commands}");
        } else {
            assert!(commands > 40, "unpacked: one command per visible item, saw {commands}");
        }
        Some(image)
    };
    let (Some(plain), Some(packed)) = (render(false), render(true)) else {
        return;
    };
    assert_same("packed summaries", &packed, &plain);
}
