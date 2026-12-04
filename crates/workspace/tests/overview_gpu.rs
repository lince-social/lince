//! Overview's live previews on the GPU (EL-51; stage DS-76, DS-77): the real Stage on a headless
//! output of 1920 × 1080 at 60 Hz and Content's real loop with the workspace components. Overview opens
//! over five workspaces of 100 cards each (the Stage draws them as their labelled boxes: no
//! Content builds them), with a button over each card, and its list is scrolled by the wheel at
//! the display's rate, down and back up. Prints one JSON line per phase: the Stage's frames (how
//! many, how many late, the longest run of late ones, compose CPU and GPU time per frame: p50,
//! p95, max) and Content's turns (CPU per turn: p50, p95, max).
//!
//! Ignored: a measurement, built with `--features measure` only. Without a Vulkan device it
//! reports that and passes. Run it on lavapipe with validation first, then on the GPU.

#![cfg(feature = "measure")]

use lince_content::content::Content;
use lince_content::reactive::RtExt;
use lince_content::vocab::Visible;
use lince_content::world::World;
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::spawn_headless;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, StageConfig};
use lince_wire::ItemId;
use lince_workspace::model::WorkspaceRow;
use lince_workspace::overview::{OverviewItem, OverviewSpace};
use lince_workspace::{Env, Kind, Workspace};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(60);

/// A workspace the test made: its Stage id and each card's world box.
type Space = (u8, Vec<(ItemId, [f64; 4])>);
const PERIOD: Duration = Duration::from_micros(16_667);

fn pct(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f64 * q).round() as usize]
}

/// The Stage's frames latched in `(t0, t1]`.
fn frames(name: &str, all: &[lince_stage::measure::FrameRec], t0: u64, t1: u64) -> String {
    let f: Vec<_> = all
        .iter()
        .filter(|f| f.t_latch > t0 && f.t_latch <= t1)
        .collect();
    let mut cpu: Vec<f64> = f.iter().map(|f| f.cpu_ns as f64 * 1e-6).collect();
    let mut gpu: Vec<f64> = f.iter().map(|f| f.gpu_total_ns as f64 * 1e-6).collect();
    let late = f.iter().filter(|f| f.late).count();
    let (mut run, mut longest) = (0, 0);
    for x in &f {
        run = if x.late { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    format!(
        "{{\"phase\": \"{name}\", \"frames\": {}, \"late\": {late}, \"longest_late_run\": {longest}, \"stage_cpu_ms\": [{:.3}, {:.3}, {:.3}], \"gpu_ms\": [{:.3}, {:.3}, {:.3}]",
        f.len(),
        pct(&mut cpu, 0.5),
        pct(&mut cpu, 0.95),
        pct(&mut cpu, 1.0),
        pct(&mut gpu, 0.5),
        pct(&mut gpu, 0.95),
        pct(&mut gpu, 1.0)
    )
}

/// Content's turns that started in `(t0, t1]`: how many, and their CPU (start to publication).
fn turns(turns: &[(u64, u64)], t0: u64, t1: u64) -> String {
    let mut ms: Vec<f64> = turns
        .iter()
        .filter(|t| t.0 > t0 && t.0 <= t1)
        .map(|t| t.1.saturating_sub(t.0) as f64 * 1e-6)
        .collect();
    let n = ms.len();
    let total: f64 = ms.iter().sum();
    format!(
        ", \"content_turns\": {n}, \"content_ms\": [{:.3}, {:.3}, {:.3}], \"content_total_ms\": {total:.3}}}",
        pct(&mut ms, 0.5),
        pct(&mut ms, 0.95),
        pct(&mut ms, 1.0)
    )
}

#[test]
#[ignore = "a measurement: lavapipe first, then the GPU"]
fn measure_opening_overview_and_scrolling_its_list() {
    let fonts = lince_stage::text::font::ui_font_db().expect("the interface's fonts");
    let (ends, content_ends, _dynamics) = lince_wire::channels().expect("channels");
    let outputs = vec![HeadlessOutput {
        name: "overview".into(),
        width: 1920,
        height: 1080,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), ends, |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let overview = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                [480.0, 270.0, 0.0],
                0,
                Authority::Authored,
            )
            .expect("overview");
        s.set_visible(overview, Visible::Shown(false));
        let mut spaces: Vec<Space> = Vec::new();
        for k in 0..5u32 {
            let ws = s.add_workspace();
            let colour = 0xFF30_4060u32 + k * 0x0010_0000;
            let mut boxes = Vec::new();
            for j in 0..100u32 {
                let (x, y) = (f64::from(j % 10) * 240.0, f64::from(j / 10) * 150.0);
                let item = s
                    .add_item(
                        ws,
                        Pose::flat(x, y),
                        [100.0, 50.0, 0.0],
                        colour,
                        Authority::Authored,
                    )
                    .expect("card");
                boxes.push((item, [x - 100.0, y - 50.0, x + 100.0, y + 50.0]));
            }
            spaces.push((ws, boxes));
        }
        (overview, spaces)
    });
    let (mut stage, grants, (overview, spaces)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let (post_tx, post_rx) = mpsc::channel();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ws = Workspace::install(&mut c.w, Env::default());
        let d = Workspace::defaults()
            .into_iter()
            .find(|d| matches!(d.kind, Kind::Overview { .. }))
            .expect("Overview's default");
        ws.declare(
            &mut c.w,
            overview,
            Kind::Overview { monitor: Some(1) },
            d.title,
            0,
        );
        ws.apply(&mut c.w, overview, &d);
        let m = ws.model();
        let rows: Vec<WorkspaceRow> = (1..=5u32)
            .map(|k| WorkspaceRow {
                id: k,
                number: Some(k),
                name: format!("Workspace {k}").into(),
                active: k == 1,
            })
            .collect();
        let items: Vec<(u32, OverviewItem)> = spaces
            .iter()
            .enumerate()
            .flat_map(|(k, (_, b))| {
                b.iter().enumerate().map(move |(j, (item, _))| {
                    (
                        k as u32 + 1,
                        OverviewItem {
                            item: *item,
                            name: format!("Card {j}").into(),
                            rect: [0.0; 4],
                            focused: k == 0 && j == 0,
                        },
                    )
                })
            })
            .collect();
        let sp: Vec<OverviewSpace> = spaces
            .iter()
            .enumerate()
            .map(|(k, (stage, boxes))| OverviewSpace {
                workspace: k as u32 + 1,
                stage: *stage,
                content: None,
                boxes: boxes.clone(),
            })
            .collect();
        c.w.set(m.workspaces, rows);
        c.w.set(m.overview_items, items);
        c.w.set(m.overview_spaces, sp);
        c.w.set_ext(Rc::new(ws));
        post_tx.send(c.w.poster()).expect("the test listens");
        let c = c.run(content_ends, None);
        c.records
            .iter()
            .map(|r| (r.t_handlers, r.t_publish))
            .collect::<Vec<(u64, u64)>>()
    });
    let poster = post_rx.recv_timeout(PATIENCE).expect("Content starts");
    assert!(
        stage.settle(Duration::from_millis(500), PATIENCE),
        "at rest before Overview opens"
    );
    let mut phases: Vec<(&str, u64, u64)> = Vec::new();
    let t0 = lince_wire::now_ns();
    poster.post(move |w: &mut World| {
        if let Some(ws) = w.ext::<Workspace>() {
            ws.open_overview(w, overview);
        }
    });
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        stage.settle(Duration::from_millis(250), PATIENCE),
        "Overview open and at rest"
    );
    let t1 = lince_wire::now_ns();
    phases.push((
        "open Overview (5 workspaces, 100 cards each, 500 buttons)",
        t0,
        t1,
    ));
    std::thread::sleep(Duration::from_millis(500));
    let t2 = lince_wire::now_ns();
    phases.push(("Overview open, at rest", t1, t2));
    let deadline = Instant::now() + PATIENCE;
    for dir in [1.0f32, -1.0] {
        for _ in 0..45 {
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [960.0, 700.0],
                kind: PointerCtl::Wheel { steps: [0.0, dir] },
            });
            std::thread::sleep(PERIOD);
        }
    }
    assert!(Instant::now() < deadline);
    let t3 = lince_wire::now_ns();
    assert!(
        stage.settle(Duration::from_millis(250), PATIENCE),
        "at rest after scrolling"
    );
    let t4 = lince_wire::now_ns();
    phases.push(("scroll the list, one wheel step a frame (90 steps)", t2, t4));
    poster.post(move |w: &mut World| {
        if let Some(ws) = w.ext::<Workspace>() {
            ws.close_overview(w, overview);
        }
    });
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        stage.settle(Duration::from_millis(250), PATIENCE),
        "closed and at rest"
    );
    let t5 = lince_wire::now_ns();
    phases.push(("close Overview", t4, t5));
    let report = stage.stop().expect("clean stop");
    let content_turns = content.join().expect("Content stops");
    let all = &report.frames[0];
    for (name, a, b) in &phases {
        println!(
            "{}{}",
            frames(name, all, *a, *b),
            turns(&content_turns, *a, *b)
        );
    }
    println!(
        "{{\"scroll_window_ns\": [{t2}, {t3}], \"frames_total\": {}, \"skipped\": {}}}",
        all.len(),
        report.counters.frames_skipped
    );
}
