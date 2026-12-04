//! The Stage's summaries of dormant cards (render's DR-63 on shell's DS-59) on a Stage with no GPU:
//! a card Content has built nothing for shows its stored title from the Stage's own glyphs — one
//! command of its box and its glyphs at its stacking rank — until Content's summary replaces it.
//! The test plays Content, and builds nothing unless it says so.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose, Row};
use lince_stage::stage::proto::{StageCtl, ViewProbe};
use lince_wire::{
    ArenaRange, ArenaWriter, Arrangement, ChunkPatch, ContentEnds, ContentGrants, ItemId,
    ItemUpdate, Kind, NO_GROUP, Prim, Rect, ShellRequest, SpawnMode, SpawnRow, StyleId, Txn,
    UiEvent, prim_flags,
};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// The ceiling of every wait: generous, because the machine is loaded; a passing run never waits
/// for it.
const PATIENCE: Duration = Duration::from_secs(30);
/// The Stage's `SCREEN_SIZED` prim flag (`scene::types::stage_prim_flags`).
const SCREEN_SIZED: u32 = 32;
/// The title on a dark card: opaque (226, 230, 238).
const TEXT_LIGHT: u32 = 0xFFEE_E6E2;
/// The first glyph slot and font instance of the Stage's own.
const STAGE_GLYPH_SLOTS: u32 = 16_384;
const STAGE_FONT_INSTS: u32 = 248;

/// View 0 looks at the owner (800 × 600 from the world origin) at zoom 1.
fn start() -> (StageHandle, ContentEnds, ContentGrants, ItemId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (stage, grants, owner) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [400.0, 300.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(400.0, 300.0),
            [400.0, 300.0, 0.0],
            0xFF10_1010,
            Authority::Authored,
        )
        .expect("owner")
    })
    .expect("stage");
    (stage, content, grants, owner)
}

/// Cards of 200 × 60 in a grid of two columns, dark, with these titles; their items in order.
fn spawn(content: &mut ContentEnds, owner: ItemId, titles: &[&str]) -> Vec<ItemId> {
    let rows = titles
        .iter()
        .enumerate()
        .map(|(k, t)| SpawnRow {
            key: k as u64 + 10,
            record: k as u64 + 10,
            order: k as u32,
            group: [NO_GROUP, NO_GROUP],
            size: [200.0, 60.0],
            title: (*t).into(),
            colour: 0xFF30_3030,
        })
        .collect();
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Arrange {
        owner,
        arrangement: Arrangement::grid(2, 200.0, 16.0),
    });
    txn.shell.push(ShellRequest::Spawn {
        owner,
        batch: 1,
        rows,
        mode: SpawnMode::AtSource,
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    loop {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Spawned {
                batch: 1, items, ..
            } = e
            {
                return items.into_iter().map(|(_, i)| i).collect();
            }
        }
        assert!(Instant::now() < deadline, "the cards were spawned");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn is_standin_glyph(p: &Prim, row: Row) -> bool {
    p.kind_bits() == Kind::Glyph as u32
        && p.flags() & (prim_flags::ROOT_DIRECT | SCREEN_SIZED)
            == prim_flags::ROOT_DIRECT | SCREEN_SIZED
        && p.node == row
}

/// The stand-in glyphs view 0 draws for `row`.
fn glyphs_of(p: &ViewProbe, row: Row) -> Vec<Prim> {
    p.prims
        .iter()
        .copied()
        .filter(|g| is_standin_glyph(g, row))
        .collect()
}

/// View 0's probe once `pred` holds for it, redrawing until then.
fn wait_probe(stage: &mut StageHandle, what: &str, pred: impl Fn(&ViewProbe) -> bool) -> ViewProbe {
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        if let Some(p) = stage.probe(0)
            && pred(&p)
        {
            return p;
        }
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_dormant_card_shows_its_stored_title_until_contents_summary_replaces_it() {
    let (mut stage, mut content, grants, owner) = start();
    let items = spawn(&mut content, owner, &["Groceries", "Buy milk", "Notes"]);
    assert_eq!(items.len(), 3);
    let p = wait_probe(&mut stage, "three stand-ins", |p| {
        (1..=3).all(|r| !glyphs_of(p, r).is_empty())
    });
    let counts: Vec<usize> = (1..=3).map(|r| glyphs_of(&p, r).len()).collect();
    assert_eq!(counts, vec![9, 7, 5], "Groceries, Buy milk, Notes");
    let mut clips = Vec::new();
    for r in 1..=3 {
        let g = glyphs_of(&p, r);
        let at = p
            .prims
            .iter()
            .position(|q| is_standin_glyph(q, r))
            .expect("its glyphs");
        let bx = p.prims[at - 1];
        assert_eq!(
            (bx.kind_bits(), bx.node, bx.colour, bx.a),
            (Kind::Rect as u32, r, 0xFF30_3030, [0.0, 0.0, 200.0, 60.0]),
            "row {r}'s box before its title"
        );
        assert_ne!(bx.flags() & prim_flags::ROOT_DIRECT, 0);
        for q in &g {
            assert!(
                q.a[2].to_bits() >= STAGE_GLYPH_SLOTS,
                "a glyph slot of the Stage's own: {}",
                q.a[2].to_bits()
            );
            assert!(
                q.a[3].to_bits() >= STAGE_FONT_INSTS,
                "a font instance of the Stage's own: {}",
                q.a[3].to_bits()
            );
            assert_eq!(q.colour, TEXT_LIGHT, "light on a dark card");
            assert!(
                q.a[0] >= 4.0 && q.a[1] > 2.0,
                "logical px from the box's corner, past the inset: {:?}",
                q.a
            );
            assert_ne!(q.clip, 0, "clipped by the box");
        }
        assert!(
            g.windows(2).all(|w| w[1].a[0] > w[0].a[0]),
            "pens advance along one line"
        );
        clips.push(g[0].clip);
    }
    assert!(
        clips.iter().all(|&c| c == clips[0]),
        "one clip for the one box size: {clips:?}"
    );
    assert!(
        stage.settle(Duration::from_millis(30), PATIENCE),
        "at rest, text quiet"
    );

    let mut writer = ArenaWriter::new();
    writer.attach(grants.block_index, grants.block);
    let frame = Prim::rect(
        Kind::Rect,
        [0.0, 0.0, 200.0, 60.0],
        0xFF00_00FF,
        0,
        StyleId(0),
        0,
        0,
    );
    writer
        .write(grants.block_index, 0, &[frame])
        .expect("written");
    let range = ArenaRange {
        block: grants.block_index,
        first: 0,
        count: 1,
    };
    let summary = ChunkPatch::Summary {
        range,
        bounds: Rect::from_xywh(0.0, 0.0, 200.0, 60.0),
        flags: 0,
        glyph_uses: None,
    };
    content.txn_tx.send(Box::new(Txn {
        turn: 2,
        items: vec![ItemUpdate {
            item: items[1],
            chunks: vec![summary],
            ..Default::default()
        }],
        ..Default::default()
    }));
    content.txn_tx.flush();
    let p = wait_probe(&mut stage, "Content's summary drawn for row 2", |p| {
        glyphs_of(p, 2).is_empty() && p.prims.iter().any(|q| q.colour == 0xFF00_00FF)
    });
    assert_eq!(
        (glyphs_of(&p, 1).len(), glyphs_of(&p, 3).len()),
        (9, 5),
        "the other stand-ins stay"
    );

    content.txn_tx.send(Box::new(Txn {
        turn: 3,
        shell: vec![ShellRequest::SetSummary {
            item: items[0],
            title: "Groceries list".into(),
            colour: 0xFF30_3030,
        }],
        ..Default::default()
    }));
    content.txn_tx.flush();
    wait_probe(&mut stage, "the new title", |p| glyphs_of(p, 1).len() == 13);
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");

    let asked = stage.status.raster_requests.load(Ordering::Relaxed);
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [400.0, 300.0],
        zoom: 0.1,
    });
    wait_probe(&mut stage, "proxies far out", |p| {
        (p.zoom - 0.1).abs() < 1e-9 && glyphs_of(p, 1).is_empty() && glyphs_of(p, 3).is_empty()
    });
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [400.0, 300.0],
        zoom: 1.0,
    });
    wait_probe(&mut stage, "stand-ins again", |p| {
        glyphs_of(p, 1).len() == 13 && glyphs_of(p, 3).len() == 5
    });
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    assert_eq!(
        stage.status.raster_requests.load(Ordering::Relaxed),
        asked,
        "nothing new to shape or raster"
    );
    let report = stage.stop().expect("clean stop");
    assert!(
        report.text.title_requests >= 1 && report.text.titles_shaped >= 4,
        "{:?}",
        report.text
    );
    assert!(
        report.text.standins_encoded >= 6,
        "made, replaced, made again: {:?}",
        report.text
    );
}

#[test]
fn a_summary_level_card_shows_its_title_too_and_a_resized_card_clips_it_to_its_new_box() {
    let (mut stage, mut content, _grants, owner) = start();
    let items = spawn(&mut content, owner, &["Inbox"]);
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [400.0, 300.0],
        zoom: 0.3,
    });
    let p = wait_probe(&mut stage, "a Summary stand-in", |p| {
        p.visible
            .iter()
            .any(|&(r, l)| r == 1 && l == lince_wire::Lod::Summary)
            && glyphs_of(p, 1).len() == 5
    });
    let clip = glyphs_of(&p, 1)[0].clip;
    stage.send(StageCtl::Resize {
        item: items[0],
        size: [300.0, 60.0],
    });
    let p = wait_probe(&mut stage, "the stand-in of the grown box", |p| {
        p.prims.iter().any(|q| {
            q.node == 1
                && q.kind_bits() == Kind::Rect as u32
                && q.a == [0.0, 0.0, 300.0, 60.0]
                && q.flags() & prim_flags::ROOT_DIRECT != 0
        }) && glyphs_of(p, 1).len() == 5
    });
    assert_ne!(glyphs_of(&p, 1)[0].clip, clip, "the clip of the new size");
    stage.stop().expect("clean stop");
}

#[cfg(feature = "measure")]
/// What one measured run found.
#[derive(Clone, Copy, Debug, Default)]
struct Measured {
    /// From the spawn sent to every stand-in drawn (titled), and to the Stage at rest.
    drawn_ms: f64,
    quiet_ms: f64,
    /// The stand-in work's Stage time at start-up (ns), and the stand-ins then.
    start_ns: u64,
    standins: u64,
    /// Over the sweep: the stand-in work's time (ns), the rebuilds that prepared, and the Stage
    /// thread's CPU (ns).
    sweep_ns: u64,
    sweep_passes: u64,
    sweep_cpu_ns: u64,
    text: lince_stage::text::exact::ExactStats,
}

#[cfg(feature = "measure")]
/// The Stage thread's time on a CPU so far, ns (`/proc/self/task/<tid>/schedstat`).
fn stage_cpu_ns(stage: &StageHandle) -> u64 {
    let tid = stage.stats.tid.load(Ordering::Relaxed);
    std::fs::read_to_string(format!("/proc/self/task/{tid}/schedstat"))
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0)
}

#[cfg(feature = "measure")]
/// 1,000 cards of 200 × 60 in a grid of 25 columns, all in view at zoom 0.3 (60 × 18 px: Summary)
/// on a 1920 × 1080 output; Content builds nothing. `titled`: distinct titles, so each shows its
/// stand-in; otherwise empty ones, so each stays a proxy (the baseline). Then the view zooms to
/// 0.45 (the cards Live, still with nothing of Content's) and sweeps across them for 2 s, so rows
/// leave and enter its list.
fn measure_run(titled: bool) -> Measured {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let mut cfg = NullStageConfig::default();
    cfg.outputs[0].width = 1920;
    cfg.outputs[0].height = 1080;
    let (mut stage, _grants, owner) = spawn_null(cfg, ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [2750.0, 1600.0], 0.3);
        s.add_item(
            ws,
            Pose::flat(2750.0, 1600.0),
            [2750.0, 1600.0, 0.0],
            0xFF10_1010,
            Authority::Authored,
        )
        .expect("owner")
    })
    .expect("stage");
    const N: u64 = 1000;
    let words = [
        "groceries",
        "invoice",
        "meeting notes",
        "Lisbon trip",
        "reading list",
        "garden",
        "taxes 2026",
        "birthday",
    ];
    let title = |k: usize| {
        if titled {
            format!("Card {k:04} · {}", words[k % words.len()])
        } else {
            String::new()
        }
    };
    let rows = (0..N as usize)
        .map(|k| SpawnRow {
            key: k as u64,
            record: k as u64,
            order: k as u32,
            group: [NO_GROUP, NO_GROUP],
            size: [200.0, 60.0],
            title: title(k).into(),
            colour: 0xFF30_3030,
        })
        .collect();
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Arrange {
        owner,
        arrangement: Arrangement::grid(25, 200.0, 16.0),
    });
    txn.shell.push(ShellRequest::Spawn {
        owner,
        batch: 1,
        rows,
        mode: SpawnMode::AtSource,
    });
    let t0 = Instant::now();
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = t0 + PATIENCE;
    let mut m = Measured::default();
    if titled {
        while stage.status.standins.load(Ordering::Relaxed) < N {
            while content.ui_rx.recv().is_some() {}
            assert!(
                Instant::now() < deadline,
                "1,000 stand-ins: {}",
                stage.status.standins.load(Ordering::Relaxed)
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        m.drawn_ms = t0.elapsed().as_secs_f64() * 1e3;
    }
    assert!(stage.settle(Duration::from_millis(20), PATIENCE), "at rest");
    m.quiet_ms = t0.elapsed().as_secs_f64() * 1e3 - 20.0;
    m.start_ns = stage.status.standin_ns.load(Ordering::Relaxed);
    m.standins = stage.status.standins.load(Ordering::Relaxed);
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [1250.0, 1600.0],
        zoom: 0.45,
    });
    assert!(
        stage.settle(Duration::from_millis(20), PATIENCE),
        "at rest closer in"
    );
    let (ns0, p0, c0) = (
        stage.status.standin_ns.load(Ordering::Relaxed),
        stage.status.standin_passes.load(Ordering::Relaxed),
        stage_cpu_ns(&stage),
    );
    stage.send(StageCtl::Sweep {
        view: 0,
        x0: 1250.0,
        x1: 4250.0,
        speed: 3000.0,
    });
    std::thread::sleep(Duration::from_secs(2));
    stage.send(StageCtl::SweepStop { view: 0 });
    let (ns1, p1, c1) = (
        stage.status.standin_ns.load(Ordering::Relaxed),
        stage.status.standin_passes.load(Ordering::Relaxed),
        stage_cpu_ns(&stage),
    );
    (m.sweep_ns, m.sweep_passes, m.sweep_cpu_ns) = (ns1 - ns0, p1 - p0, c1 - c0);
    assert!(
        stage.settle(Duration::from_millis(20), PATIENCE),
        "at rest after the sweep"
    );
    m.text = stage.stop().expect("clean stop").text;
    m
}

#[cfg(feature = "measure")]
fn med(mut v: Vec<f64>) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[0], v[v.len() - 1])
}

#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_the_standins_of_1000_summary_rows() {
    let runs: Vec<(Measured, Measured)> = (0..3)
        .map(|_| (measure_run(true), measure_run(false)))
        .collect();
    let show = |name: &str, v: Vec<f64>| {
        let (m, lo, hi) = med(v);
        println!("  {name}: {m:.3} [{lo:.3}–{hi:.3}]");
    };
    println!(
        "1,000 summary rows, null host 1920 × 1080 at 240 Hz, Content building nothing; three runs, median [min–max]:"
    );
    show(
        "spawn → every stand-in drawn, ms",
        runs.iter().map(|r| r.0.drawn_ms).collect(),
    );
    show(
        "spawn → at rest (rasters landed), ms; titled",
        runs.iter().map(|r| r.0.quiet_ms).collect(),
    );
    show(
        "spawn → at rest, ms; untitled (proxies)",
        runs.iter().map(|r| r.1.quiet_ms).collect(),
    );
    show(
        "start-up: Stage time in the stand-in work, ms",
        runs.iter().map(|r| r.0.start_ns as f64 / 1e6).collect(),
    );
    show(
        "start-up: the same per stand-in, µs",
        runs.iter()
            .map(|r| r.0.start_ns as f64 / 1e3 / r.0.standins.max(1) as f64)
            .collect(),
    );
    show(
        "prims per stand-in",
        runs.iter()
            .map(|r| r.0.text.standin_prims as f64 / r.0.text.standins_encoded.max(1) as f64)
            .collect(),
    );
    show(
        "worker: shaping per title, µs",
        runs.iter()
            .map(|r| r.0.text.title_worker_ns as f64 / 1e3 / r.0.text.titles_shaped.max(1) as f64)
            .collect(),
    );
    show(
        "worker: title requests",
        runs.iter()
            .map(|r| r.0.text.title_requests as f64)
            .collect(),
    );
    show(
        "Stage glyph slots",
        runs.iter()
            .map(|r| f64::from(r.0.text.stage_glyphs))
            .collect(),
    );
    show(
        "sweep 2 s: rebuilds that prepared",
        runs.iter().map(|r| r.0.sweep_passes as f64).collect(),
    );
    show(
        "sweep: stand-in work per rebuild, µs",
        runs.iter()
            .map(|r| r.0.sweep_ns as f64 / 1e3 / r.0.sweep_passes.max(1) as f64)
            .collect(),
    );
    show(
        "sweep: Stage CPU over 2 s, ms; titled",
        runs.iter().map(|r| r.0.sweep_cpu_ns as f64 / 1e6).collect(),
    );
    show(
        "sweep: Stage CPU over 2 s, ms; untitled",
        runs.iter().map(|r| r.1.sweep_cpu_ns as f64 / 1e6).collect(),
    );
    show(
        "stand-ins encoded in all (start-up and sweep)",
        runs.iter()
            .map(|r| r.0.text.standins_encoded as f64)
            .collect(),
    );
    for r in &runs {
        assert_eq!(r.0.text.standins_refused, 0, "no stand-in refused");
        assert_eq!(r.1.text.standins_encoded, 0, "no stand-in without a title");
    }
}
