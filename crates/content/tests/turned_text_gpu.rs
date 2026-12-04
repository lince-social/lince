//! Text in a turned owner node on the GPU: the node's turn reaches its glyphs.
//!
//! The real Stage on a headless output and Content's real loop. One item holds two owner nodes
//! with the same line of "I"s: the first at rest, the second resting a quarter turn about its
//! middle (`World::ease` from and to the same turned transform: written once, nothing runs
//! afterwards). The first line's ink is wide and short; the second's must be tall and narrow — a
//! turned node whose glyphs are drawn upright (its text taken for exact, on whole pixels and
//! axis-aligned, because the Stage did not know the node was turned) shows a short wide line
//! there instead.
//!
//! Needs a Vulkan device; without one the test reports that and passes. Run it on lavapipe with
//! GPU-assisted validation first.

use lince_content::content::Content;
use lince_content::rows::NodeKind;
use lince_content::style::Dir;
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::world::{Ease, World};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::spawn_headless;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use std::rc::Rc;
use std::time::{Duration, Instant};

const W: u32 = 320;
const H: u32 = 320;
const PATIENCE: Duration = Duration::from_secs(60);
/// Each line's node: 200 × 30, the turned one turned about its middle.
const LINE: [f32; 2] = [200.0, 30.0];

/// The bounding box (x0, y0, x1, y1) of the bright pixels in rows `y0..y1` of the image.
fn ink(img: &[u8], rows: std::ops::Range<u32>) -> Option<[u32; 4]> {
    let mut b: Option<[u32; 4]> = None;
    for y in rows {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            if img[i] > 128 && img[i + 1] > 128 && img[i + 2] > 128 {
                let r = b.get_or_insert([x, y, x, y]);
                r[0] = r[0].min(x);
                r[1] = r[1].min(y);
                r[2] = r[2].max(x);
                r[3] = r[3].max(y);
            }
        }
    }
    b
}

fn dump(name: &str, img: &[u8]) {
    let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
    for px in img.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let _ = std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("turned_text_gpu_{name}.ppm")),
        ppm,
    );
}

#[test]
fn a_turned_owner_node_draws_its_glyphs_turned() {
    let fonts = lince_stage::text::font::ui_font_db().expect("the interface's fonts");
    let (ends, content_ends, _dynamics) = lince_wire::channels().expect("channels");
    let outputs = vec![HeadlessOutput {
        name: "turned".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [150.0, 150.0, 0.0],
            rgba(0, 0, 0, 255),
            Authority::Authored,
        )
        .expect("item")
    });
    let (mut stage, grants, item) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        c.w.add_item(
            item,
            "Lines",
            Rc::new(|w: &mut World, _, root| {
                let ink = TextStyle {
                    face: 0,
                    size: 24.0,
                    line_height: 1.2,
                    colour: rgba(255, 255, 255, 255),
                };
                let free = w.node(
                    root,
                    NodeKind::Box,
                    LayoutStyle {
                        dir: Dir::Free,
                        ..LayoutStyle::default()
                    }
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                    Visual::NONE,
                );
                let line = |w: &mut World, at: [f32; 2]| {
                    let n = w.owner_node(
                        free,
                        NodeKind::Box,
                        LayoutStyle {
                            free_pos: at,
                            ..LayoutStyle::row()
                        }
                        .fixed(LINE[0], LINE[1]),
                        Visual::NONE,
                    );
                    w.label(n, LayoutStyle::default(), ink, "IIIIIIIIII");
                    n
                };
                line(w, [20.0, 10.0]);
                let turned = line(w, [50.0, 150.0]);
                let p = [LINE[0] * 0.5, LINE[1] * 0.5];
                let xf = [0.0, 1.0, -1.0, 0.0, p[0] + p[1], p[1] - p[0]];
                let now = w.now_ns;
                w.ease(
                    turned,
                    Some(Ease {
                        from: xf,
                        to: xf,
                        opacity: [1.0, 1.0],
                        omega: 12.0,
                        epoch: now,
                        reach: 0.0,
                    }),
                );
            }),
        );
        c.run(content_ends, None);
    });
    let deadline = Instant::now() + PATIENCE;
    let (upright, turned, img) = loop {
        assert!(
            stage.settle(Duration::from_millis(200), PATIENCE),
            "comes to rest"
        );
        let img = stage.snapshot(0).expect("a snapshot");
        let (a, b) = (ink(&img, 10..55), ink(&img, 55..310));
        if let (Some(a), Some(b)) = (a, b) {
            break (a, b, img);
        }
        assert!(Instant::now() < deadline, "both lines drawn: {a:?} {b:?}");
        std::thread::sleep(Duration::from_millis(50));
    };
    dump("lines", &img);
    let size = |r: [u32; 4]| (r[2] - r[0] + 1, r[3] - r[1] + 1);
    let (uw, uh) = size(upright);
    let (tw, th) = size(turned);
    assert!(uw > 2 * uh, "the line at rest is wide: {uw} × {uh}");
    assert!(
        th > 2 * tw,
        "the turned line is tall: {tw} × {th} (upright: {uw} × {uh})"
    );
    assert!(
        tw.abs_diff(uh) <= 4,
        "the turned glyphs are turned: {tw} × {th} against {uw} × {uh}"
    );
    assert!(
        th.abs_diff(uw) <= 4,
        "the same length turned: {th} against {uw}"
    );
    stage.stop().expect("clean stop");
    let _ = content.join();
}
