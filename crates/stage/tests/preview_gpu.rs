//! Live previews of workspaces on the GPU (DS-76): a preview draws its workspace fitted into an
//! element's rectangle, over the element, with no background of its own, and follows the
//! rectangle; and, ignored, the cost per preview at Overview's sizes.
//!
//! Needs a Vulkan device; without one the tests report that and pass. Run them on lavapipe with
//! GPU-assisted validation first, then on the real GPU.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::workspaces::{WorkspacesCtl, WorkspacesProbe};
use lince_stage::stage::StageConfig;
use lince_stage::stage::proto::StageCtl;
use lince_wire::screen::CoverRect;
use lince_wire::{ContentEnds, ItemId, ShellRequest, Txn};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(60);

/// A red card and the element's grey, as premultiplied literals (bytes R, G, B, A from the least
/// significant).
const RED: u32 = 0xFF00_00E0;
const GREY: u32 = 0xFF30_3030;
/// A tooltip's and a dialog's colours, over the preview (DS-77).
const YELLOW: u32 = 0xFF00_E0E0;
const GREEN: u32 = 0xFF00_E000;

fn px(img: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * w + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i]]
}

fn red(p: [u8; 3]) -> bool {
    p[0] > 150 && p[1] < 80 && p[2] < 80
}

fn yellow(p: [u8; 3]) -> bool {
    p[0] > 150 && p[1] > 150 && p[2] < 80
}

fn green(p: [u8; 3]) -> bool {
    p[0] < 80 && p[1] > 150 && p[2] < 80
}

fn ws_probe(stage: &mut DeviceStage) -> WorkspacesProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Probe { reply: tx }));
    rx.recv_timeout(PATIENCE).expect("the Stage answers")
}

fn send(content: &mut ContentEnds, turn: u64, f: impl FnOnce(&mut Txn)) {
    let mut txn = Box::new(Txn {
        turn,
        ..Default::default()
    });
    f(&mut txn);
    content.txn_tx.send(txn);
    content.txn_tx.flush();
}

/// Waits until `pred` holds of the views, then for rest.
fn until(stage: &mut DeviceStage, what: &str, pred: impl Fn(&WorkspacesProbe) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if pred(&ws_probe(stage)) {
            assert!(
                stage.settle(Duration::from_millis(250), PATIENCE),
                "{what}: comes to rest"
            );
            return;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One output of 480 × 270: the canvas shows workspace A, under an element that fills the output
/// (grey, drawn as its proxy: no Content); workspace B holds one red card of 200 × 100. A tooltip
/// (yellow) and a dialog (green), stacked above the element, lie over the preview: they are drawn
/// above it (DS-77).
#[test]
fn a_preview_draws_its_workspace_fitted_over_the_element_and_follows_its_rectangle() {
    const W: u32 = 480;
    const H: u32 = 270;
    let (ends, mut content, _dynamics) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "preview".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), ends, |s| {
        let a = s.add_workspace();
        let b = s.add_workspace();
        s.add_view(0, a);
        let element = s
            .add_item(
                a,
                Pose::flat(0.0, 0.0),
                [240.0, 135.0, 0.0],
                GREY,
                Authority::Authored,
            )
            .expect("element");
        let tip = s
            .add_item(
                a,
                Pose::flat(0.0, 0.0),
                [20.0, 10.0, 0.0],
                YELLOW,
                Authority::Authored,
            )
            .expect("tooltip");
        let dialog = s
            .add_item(
                a,
                Pose::flat(0.0, 0.0),
                [30.0, 15.0, 0.0],
                GREEN,
                Authority::Authored,
            )
            .expect("dialog");
        s.add_item(
            b,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            RED,
            Authority::Authored,
        )
        .expect("card");
        (element, tip, dialog, b)
    });
    let (mut stage, _grants, (element, tip, dialog, b)): (
        DeviceStage,
        _,
        (ItemId, ItemId, ItemId, u8),
    ) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Fill {
            item: element,
            fill: Some(CoverRect::Output),
        });
        t.shell.push(ShellRequest::Pin {
            item: tip,
            pin: Some(lince_wire::screen::ScreenPin::at([220.0, 110.0])),
        });
        t.shell.push(ShellRequest::Layer {
            item: tip,
            layer: lince_wire::screen::layer::TOOLTIP,
        });
        t.shell.push(ShellRequest::Pin {
            item: dialog,
            pin: Some(lince_wire::screen::ScreenPin::at([160.0, 150.0])),
        });
        t.shell.push(ShellRequest::Layer {
            item: dialog,
            layer: lince_wire::screen::layer::TUTORIAL,
        });
        t.shell.push(ShellRequest::Preview {
            item: element,
            key: 1,
            slot: 0,
            rect: [140.0, 85.0, 200.0, 100.0],
            clip: 0,
            workspace: Some(b),
        });
    });
    until(&mut stage, "the preview on", |p| p.outputs[0].len() == 4);
    let img = stage.snapshot(0).unwrap();
    assert!(
        red(px(&img, W, 240, 145)),
        "the card in the preview: {:?}",
        px(&img, W, 240, 145)
    );
    assert!(
        yellow(px(&img, W, 240, 120)),
        "the tooltip over the preview: {:?}",
        px(&img, W, 240, 120)
    );
    assert!(
        green(px(&img, W, 190, 165)),
        "the dialog over the preview: {:?}",
        px(&img, W, 190, 165)
    );
    assert!(
        red(px(&img, W, 155, 95)),
        "the card's corner: {:?}",
        px(&img, W, 155, 95)
    );
    let grey = px(&img, W, 60, 220);
    assert!(!red(grey), "the element outside the preview: {grey:?}");
    assert_eq!(
        px(&img, W, 145, 88),
        grey,
        "no background of its own: the element shows in the margin"
    );
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Preview {
            item: element,
            key: 1,
            slot: 0,
            rect: [20.0, 20.0, 100.0, 50.0],
            clip: 0,
            workspace: Some(b),
        })
    });
    until(&mut stage, "the preview moved", |p| {
        p.views
            .get(2)
            .is_some_and(|v| v.1 == lince_stage::geom::IRect::new(20, 20, 120, 70))
    });
    let img = stage.snapshot(0).unwrap();
    assert!(
        red(px(&img, W, 70, 45)),
        "the card in the moved preview: {:?}",
        px(&img, W, 70, 45)
    );
    assert_eq!(px(&img, W, 240, 135), grey, "nothing left where it was");
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Preview {
            item: element,
            key: 1,
            slot: 0,
            rect: [0.0; 4],
            clip: 0,
            workspace: None,
        })
    });
    until(&mut stage, "the preview off, the screen layer whole", |p| {
        p.outputs[0].len() == 2
    });
    let img = stage.snapshot(0).unwrap();
    assert_eq!(px(&img, W, 70, 45), grey);
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

/// The frames of one phase: how many, how many late (and the longest late run), and the Stage's
/// compose CPU and the GPU per frame (p50 / p95 / max, ms), as one JSON line.
#[cfg(feature = "measure")]
fn summary(name: &str, frames: &[&lince_stage::measure::FrameRec]) -> String {
    let pct = |v: &mut Vec<f64>, q: f64| {
        if v.is_empty() {
            return 0.0;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        v[((v.len() - 1) as f64 * q).round() as usize]
    };
    let mut cpu: Vec<f64> = frames.iter().map(|f| f.cpu_ns as f64 * 1e-6).collect();
    let mut gpu: Vec<f64> = frames
        .iter()
        .map(|f| f.gpu_total_ns as f64 * 1e-6)
        .collect();
    let late = frames.iter().filter(|f| f.late).count();
    let (mut run, mut longest) = (0, 0);
    for f in frames {
        run = if f.late { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    format!(
        "{{\"phase\": \"{name}\", \"frames\": {}, \"late\": {late}, \"longest_late_run\": {longest}, \"cpu_ms\": [{:.3}, {:.3}, {:.3}], \"gpu_ms\": [{:.3}, {:.3}, {:.3}]}}",
        frames.len(),
        pct(&mut cpu, 0.5),
        pct(&mut cpu, 0.95),
        pct(&mut cpu, 1.0),
        pct(&mut gpu, 0.5),
        pct(&mut gpu, 0.95),
        pct(&mut gpu, 1.0),
    )
}

/// The cost per preview at Overview's sizes, on the GPU: one output of 1920 × 1080 at 60 Hz whose
/// canvas shows an empty workspace under an element filling the output; five workspaces of 1,000
/// cards (drawn as their proxies: no Content) and 2,000 links each. Phases of 120 frames, each
/// frame a whole redraw (the worst case: Overview's list scrolling moves every preview): no
/// preview; one and four previews of 768 × 432 (the product's largest); one and five of
/// 960 × 180 (Overview's card today, OV11–OV12); and, with four of 768 × 432, a card moving in one
/// previewed workspace each frame with no other redraw (what a live preview costs). Also the frame
/// that first shows each set (the hidden workspaces' streams encoded). Prints one JSON line a
/// phase.
#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement on the GPU: build with --features measure"]
fn measure_previews_at_overviews_sizes() {
    use lince_stage::scene::types::StyleId;
    use lince_stage::shell::EdgeRec;
    let (ends, mut content, _dynamics) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "measure".into(),
        width: 1920,
        height: 1080,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), ends, |s| {
        let a = s.add_workspace();
        s.add_view(0, a);
        let element = s
            .add_item(
                a,
                Pose::flat(0.0, 0.0),
                [960.0, 540.0, 0.0],
                GREY,
                Authority::Authored,
            )
            .expect("element");
        let mut heavy = Vec::new();
        let mut first_cards = Vec::new();
        for n in 0..5u32 {
            let ws = s.add_workspace();
            let colour = 0xFF30_4060u32 + n * 0x0010_0000;
            let items: Vec<ItemId> = (0..1000)
                .map(|k| {
                    s.add_item(
                        ws,
                        Pose::flat(
                            (k % 40) as f64 * 240.0 - 4_800.0,
                            (k / 40) as f64 * 150.0 - 1_900.0,
                        ),
                        [100.0, 50.0, 0.0],
                        colour,
                        Authority::Authored,
                    )
                    .expect("card")
                })
                .collect();
            let rows: Vec<u32> = items.iter().map(|&i| s.item_row(i).expect("row")).collect();
            let link = |x: usize, y: usize| EdgeRec {
                a: rows[x],
                b: rows[y],
                style: StyleId(0),
                colour: 0xFF90_9090,
                flags: 0,
            };
            let mut edges: Vec<EdgeRec> = (0..1000)
                .filter(|k| k % 40 != 39)
                .map(|k| link(k, k + 1))
                .collect();
            edges.extend((0..960).map(|k| link(k, k + 40)));
            edges.extend((0..2000 - edges.len()).map(|k| link(k, k + 41)));
            s.set_edges(ws, edges);
            heavy.push(ws);
            first_cards.push(items[0]);
        }
        (element, heavy, first_cards)
    });
    let (mut stage, _grants, (element, heavy, first_cards)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let mut turn = 1;
    let mut txn = |content: &mut ContentEnds, f: &dyn Fn(&mut Txn)| {
        turn += 1;
        send(content, turn, f);
    };
    txn(&mut content, &|t: &mut Txn| {
        t.shell.push(ShellRequest::Fill {
            item: element,
            fill: Some(CoverRect::Output),
        })
    });
    assert!(
        stage.settle(Duration::from_millis(250), PATIENCE),
        "at rest"
    );
    let layout = |n: usize, size: [f32; 2], cols: usize| -> Vec<[f32; 4]> {
        (0..n)
            .map(|k| {
                [
                    32.0 + (k % cols) as f32 * (size[0] + 32.0),
                    32.0 + (k / cols) as f32 * (size[1] + 32.0),
                    size[0],
                    size[1],
                ]
            })
            .collect()
    };
    let set_previews = |content: &mut ContentEnds, turn: &mut u64, rects: &[[f32; 4]]| {
        *turn += 1;
        send(content, *turn, |t| {
            for (k, &ws) in heavy.iter().enumerate() {
                let (rect, workspace) = match rects.get(k) {
                    Some(r) => (*r, Some(ws)),
                    None => ([0.0; 4], None),
                };
                t.shell.push(ShellRequest::Preview {
                    item: element,
                    key: k as u32,
                    slot: 0,
                    rect,
                    clip: 0,
                    workspace,
                });
            }
        });
    };
    let redraws = |stage: &mut DeviceStage, n: usize| -> (u64, u64) {
        let t0 = lince_wire::now_ns();
        for _ in 0..n {
            stage.send(StageCtl::Redraw { output: 0 });
            std::thread::sleep(Duration::from_micros(16_667));
        }
        let t1 = lince_wire::now_ns();
        assert!(
            stage.settle(Duration::from_millis(250), PATIENCE),
            "at rest"
        );
        (t0, t1)
    };
    let mut phases: Vec<(String, (u64, u64))> = Vec::new();
    let mut opens: Vec<(String, u64)> = Vec::new();
    let mut tn = turn;
    for (name, rects) in [
        ("no preview", Vec::new()),
        ("1 preview of 768 x 432", layout(1, [768.0, 432.0], 2)),
        ("4 previews of 768 x 432", layout(4, [768.0, 432.0], 2)),
        ("1 preview of 960 x 180", layout(1, [960.0, 180.0], 1)),
        ("5 previews of 960 x 180", layout(5, [960.0, 180.0], 1)),
    ] {
        let views = 2 + rects.len() + usize::from(!rects.is_empty());
        let t = lince_wire::now_ns();
        set_previews(&mut content, &mut tn, &rects);
        let deadline = Instant::now() + PATIENCE;
        while ws_probe(&mut stage).outputs[0].len() != views {
            assert!(Instant::now() < deadline, "{name}: the previews on");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            stage.settle(Duration::from_millis(250), PATIENCE),
            "at rest"
        );
        opens.push((name.to_string(), t));
        let w = redraws(&mut stage, 120);
        phases.push((name.to_string(), w));
    }
    set_previews(&mut content, &mut tn, &layout(4, [768.0, 432.0], 2));
    assert!(
        stage.settle(Duration::from_millis(250), PATIENCE),
        "at rest"
    );
    let t0 = lince_wire::now_ns();
    for k in 0..120 {
        stage.send(StageCtl::Move {
            item: first_cards[0],
            x: -4_800.0 + f64::from(k) * 10.0,
            y: -1_900.0,
        });
        std::thread::sleep(Duration::from_micros(16_667));
    }
    let t1 = lince_wire::now_ns();
    assert!(
        stage.settle(Duration::from_millis(250), PATIENCE),
        "at rest"
    );
    phases.push((
        "4 previews of 768 x 432, one card moving in one of them".to_string(),
        (t0, t1),
    ));
    let report = stage.stop().unwrap();
    let frames = &report.frames[0];
    for (name, (t0, t1)) in &phases {
        let f: Vec<_> = frames
            .iter()
            .filter(|f| f.t_latch > *t0 && f.t_latch <= *t1)
            .collect();
        println!("{}", summary(name, &f));
    }
    for (name, t) in &opens {
        let f: Vec<_> = frames.iter().filter(|f| f.t_latch > *t).take(1).collect();
        println!("{}", summary(&format!("the frame that shows {name}"), &f));
    }
    println!(
        "{{\"frames_total\": {}, \"skipped\": {}}}",
        frames.len(),
        report.counters.frames_skipped
    );
}
