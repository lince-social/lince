//! Input-to-frame latency on the null host, split by stage (`input::latency`): a camera pan (the
//! Stage's alone), a press on a native control and a key into a field (both answered by Content —
//! here the stand-in, which answers a press with a pressed look and a key by typing). The plain
//! test checks every scenario is traced and split; the ignored one measures. Built with the
//! `measure` feature only: `cargo test -p lince-stage --features measure --test latency_null --
//! --ignored --nocapture`.

#![cfg(feature = "measure")]

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::HostEvent;
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::input::latency::{InputTrace, LatencySplit, Traced};
use lince_stage::input::InputClass;
use lince_stage::scene::types::premul_rgba8;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_stage::standin::content::{self, ContentInit, ItemSeed, SummaryLook};
use lince_stage::sync::ThreadStats;
use lince_stage::text::font::ui_font_db;
use lince_stage::time::now_ns;
use lince_wire::button;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// Six 280 × 112 cards at zoom 0.4 on a 60 Hz output of 800 × 480 (camera at (750, 0)): card k
/// is centred at device (400 + (300k − 750) · 0.4, 240), Summary with a region over its box.
fn start() -> (
    StageHandle,
    std::thread::JoinHandle<Result<content::ContentReport, String>>,
    Vec<lince_wire::ItemId>,
) {
    let (stage_ends, content_ends, _dynamics_ends) = lince_wire::channels().expect("channels");
    std::mem::forget(_dynamics_ends);
    let cfg = NullStageConfig {
        outputs: vec![HeadlessOutput {
            name: "60".into(),
            width: 800,
            height: 480,
            period_ns: 16_666_667,
            scale: 1.0,
            phase_offset_ns: 0,
        }],
        ..NullStageConfig::default()
    };
    let (stage, grants, items) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [750.0, 0.0], 0.4);
        (0..6)
            .map(|k| {
                stage
                    .add_item(
                        ws,
                        Pose::flat(k as f64 * 300.0, 0.0),
                        [140.0, 56.0, 0.0],
                        premul_rgba8(40, 44, 60, 255),
                        Authority::Authored,
                    )
                    .expect("card")
            })
            .collect::<Vec<_>>()
    })
    .expect("stage");
    let seeds: Vec<ItemSeed> = items
        .iter()
        .map(|&item| ItemSeed {
            item,
            title: format!("Card {item}"),
            frame_colour: premul_rgba8(40, 44, 60, 255),
        })
        .collect();
    let fonts = ui_font_db().expect("fonts");
    let content = std::thread::spawn(move || {
        content::run(
            ContentInit {
                grants,
                items: seeds,
                look: SummaryLook::default(),
                fonts,
            },
            content_ends,
            ThreadStats::new(),
        )
    });
    assert!(
        stage.wait_until(PATIENCE, |s| s.summaries.load(Ordering::Relaxed) >= 6
            && s.text_quiet.load(Ordering::Relaxed)),
        "every summary arrived"
    );
    assert!(
        stage.settle(Duration::from_millis(100), PATIENCE),
        "at rest"
    );
    (stage, content, items)
}

fn pointer(stage: &mut StageHandle, pos: [f64; 2], kind: PointerCtl) {
    stage.send(StageCtl::Host(HostEvent::Pointer {
        output: 0,
        pos,
        kind,
        t_dev: now_ns(),
    }));
}

/// A pan: a press on the background, `n` moves of 2 px a millisecond apart there and `n` back, the
/// release: the camera ends where it began.
fn pan(stage: &mut StageHandle, n: usize) {
    let mut p = [400.0, 420.0];
    pointer(
        stage,
        p,
        PointerCtl::Press {
            button: button::LEFT,
        },
    );
    for k in 0..2 * n {
        std::thread::sleep(Duration::from_millis(1));
        p[0] += if k < n { 2.0 } else { -2.0 };
        pointer(stage, p, PointerCtl::Motion);
    }
    pointer(
        stage,
        p,
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
}

/// `n` presses on card 2 (device (400 − 60, 240)), each answered with a pressed look.
fn presses(stage: &mut StageHandle, n: usize, gap: Duration) {
    for _ in 0..n {
        pointer(
            stage,
            [340.0, 240.0],
            PointerCtl::Press {
                button: button::LEFT,
            },
        );
        pointer(
            stage,
            [340.0, 240.0],
            PointerCtl::Release {
                button: button::LEFT,
            },
        );
        std::thread::sleep(gap);
    }
}

/// `n` keys typed into card 2, each re-encoding its label.
fn keys(stage: &mut StageHandle, item: lince_wire::ItemId, n: usize, gap: Duration) {
    stage.send(StageCtl::Focus { item });
    for k in 0..n {
        stage.send(StageCtl::Key {
            code: u32::from(b'a' + (k % 26) as u8),
            t_dev: now_ns(),
        });
        std::thread::sleep(gap);
    }
}

fn latency(stage: &mut StageHandle) -> Traced {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Latency { reply: tx });
    rx.recv_timeout(PATIENCE).expect("latency")
}

fn of(all: &[(InputTrace, Option<LatencySplit>)], class: InputClass) -> Vec<LatencySplit> {
    all.iter()
        .filter(|(t, _)| t.class == class)
        .filter_map(|(_, s)| *s)
        .collect()
}

#[test]
fn a_pan_a_press_and_a_key_are_traced_to_the_frame_that_shows_them() {
    let (mut stage, content, items) = start();
    pan(&mut stage, 20);
    presses(&mut stage, 3, Duration::from_millis(60));
    keys(&mut stage, items[2], 3, Duration::from_millis(60));
    assert!(stage.settle(Duration::from_millis(100), PATIENCE));
    let all = latency(&mut stage);
    let (pans, press, key) = (
        of(&all, InputClass::Motion),
        of(&all, InputClass::Button),
        of(&all, InputClass::Key),
    );
    assert!(
        pans.len() >= 30,
        "the pan's moves were traced and shown: {}",
        pans.len()
    );
    assert!(
        pans.iter()
            .all(|s| s.content_round_trip == 0 && s.total >= s.submit_to_flip),
        "{pans:?}"
    );
    assert_eq!(press.len(), 3, "each press was answered and shown: {all:?}");
    assert!(press.iter().all(|s| s.content_round_trip > 0), "{press:?}");
    assert_eq!(key.len(), 3, "each key was answered and shown");
    for s in pans.iter().chain(&press).chain(&key) {
        assert!(
            s.device_to_stage
                + s.content_round_trip
                + s.wait_for_latch
                + s.compose
                + s.submit_to_flip
                <= s.total + 1_000,
            "{s:?}"
        );
    }
    stage.stop().expect("clean stop");
    content.join().expect("content").expect("content ran");
}

/// One column of the table: its name and how it reads a split.
type Column<'a> = (&'a str, &'a dyn Fn(&LatencySplit) -> u64);

/// Median and 95th percentile of each stage, µs.
fn table(name: &str, v: &[LatencySplit]) {
    let pick = |f: &dyn Fn(&LatencySplit) -> u64| {
        let mut x: Vec<u64> = v.iter().map(f).collect();
        x.sort_unstable();
        if x.is_empty() {
            return (0.0, 0.0);
        }
        (
            x[x.len() / 2] as f64 / 1e3,
            x[(x.len() * 95 / 100).min(x.len() - 1)] as f64 / 1e3,
        )
    };
    let cols: [Column; 6] = [
        ("device→Stage", &|s| s.device_to_stage),
        ("Stage→Content→back", &|s| s.content_round_trip),
        ("wait for latch", &|s| s.wait_for_latch),
        ("compose", &|s| s.compose),
        ("submit→flip", &|s| s.submit_to_flip),
        ("total", &|s| s.total),
    ];
    let cells: Vec<String> = cols
        .iter()
        .map(|(n, f)| {
            let (m, p) = pick(*f);
            format!("{n} {m:.0}/{p:.0}")
        })
        .collect();
    println!("{name:>6} n={:>4}  {}", v.len(), cells.join("  "));
}

#[test]
#[ignore = "a measurement: run with --ignored"]
fn measure_input_to_frame_latency_on_the_null_host() {
    let (mut stage, content, items) = start();
    for _ in 0..3 {
        pan(&mut stage, 100);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        stage.settle(Duration::from_millis(100), PATIENCE),
        "at rest after the pans"
    );
    presses(&mut stage, 100, Duration::from_millis(37));
    keys(&mut stage, items[2], 100, Duration::from_millis(41));
    assert!(stage.settle(Duration::from_millis(100), PATIENCE));
    let all = latency(&mut stage);
    println!("input-to-frame latency on the null host at 60 Hz, µs (median/p95):");
    table("pan", &of(&all, InputClass::Motion));
    table("press", &of(&all, InputClass::Button));
    table("key", &of(&all, InputClass::Key));
    stage.stop().expect("clean stop");
    content.join().expect("content").expect("content ran");
}
