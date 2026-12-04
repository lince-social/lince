//! The Stage and a Content thread together with no GPU (DECISIONS.md D-60): the null host.
//!
//! Runs everywhere, device or not. What it shows: transactions are applied, demand reaches
//! Content, labels are drawn (as prims read back from the plain arena), frames are composed at
//! virtual vblanks and complete, a key re-encodes one label through a partial frame, the free ring
//! returns what the replaced chunk used, and an idle scene composes nothing.

use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::proof::{HostChoice, Rig, RigConfig};
use lince_stage::scene::types::{Kind, premul_rgba8};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::standin::content::{self, ContentInit, ItemSeed, SummaryLook};
use lince_stage::sync::ThreadStats;
use lince_stage::text::font::ui_font_db;
use lince_stage::time::now_ns;
use lince_wire::Lod;
use std::sync::atomic::Ordering;
use std::time::Duration;

fn glyphs(prims: &[lince_wire::Prim]) -> usize {
    prims
        .iter()
        .filter(|p| p.kind_bits() == Kind::Glyph as u32)
        .count()
}

#[test]
fn content_and_the_stage_run_together_without_a_gpu() {
    let (stage_ends, content_ends, _dynamics_ends) = lince_wire::channels().unwrap();
    let (mut stage, grants, items) = spawn_null(NullStageConfig::default(), stage_ends, |stage| {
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
                    .unwrap()
            })
            .collect::<Vec<_>>()
    })
    .expect("a Stage with no GPU starts anywhere");

    let seeds: Vec<ItemSeed> = items
        .iter()
        .map(|&item| ItemSeed {
            item,
            title: format!("Card {item}"),
            frame_colour: premul_rgba8(40, 44, 60, 255),
        })
        .collect();
    let fonts = ui_font_db().unwrap();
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
        stage.wait_until(Duration::from_secs(10), |s| s
            .summaries
            .load(Ordering::Relaxed)
            >= 6
            && s.text_quiet.load(Ordering::Relaxed)),
        "every summary arrived"
    );
    assert!(
        stage.settle(Duration::from_millis(150), Duration::from_secs(10)),
        "the scene comes to rest"
    );

    let probe = stage.probe(0).expect("the Stage answers");
    assert!(
        probe.frames > 0,
        "frames were composed against the virtual vblank"
    );
    assert_eq!(probe.visible.len(), 6);
    assert!(
        probe.visible.iter().all(|&(_, lod)| lod == Lod::Summary),
        "{:?}",
        probe.visible
    );
    assert_eq!(probe.commands.len(), 6, "one command per summary chunk");
    assert_eq!(
        glyphs(&probe.prims),
        6 * 5,
        "every label was drawn from what Content wrote"
    );
    assert_eq!(
        probe
            .prims
            .iter()
            .filter(|p| p.kind_bits() == Kind::Rect as u32)
            .count(),
        6,
        "one frame per card"
    );

    let frames_before = stage.status.frames[0].load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        stage.status.frames[0].load(Ordering::Relaxed),
        frames_before,
        "an idle scene composes nothing"
    );

    stage.send(StageCtl::Focus { item: items[2] });
    stage.send(StageCtl::Key {
        code: 'x' as u32,
        t_dev: now_ns(),
    });
    assert!(
        stage.wait_until(Duration::from_secs(5), |s| s.frames[0]
            .load(Ordering::Relaxed)
            > frames_before),
        "the key caused a frame"
    );
    assert!(stage.settle(Duration::from_millis(150), Duration::from_secs(10)));
    let after = stage.probe(0).unwrap();
    assert_eq!(glyphs(&after.prims), 6 * 5 + 1);
    assert_ne!(
        after.commands, probe.commands,
        "the label's command now names its new range"
    );

    let report = stage.stop().unwrap();
    let content = content.join().unwrap().unwrap();
    assert!(report.counters.txns_applied >= 2);
    assert_eq!(report.counters.frames_skipped, 0);
    assert_eq!(
        content.free_prims,
        lince_stage::gpu::arena::CONTENT_FIRST_BLOCK_PRIMS as u64 - (6 + 31) as u64,
        "the old range was returned"
    );
    #[cfg(feature = "measure")]
    {
        let partial = report.frames[0].iter().filter(|r| r.class == 0).count();
        assert!(partial >= 1);
    }
}

#[test]
fn the_proof_rig_runs_its_scene_on_the_null_host() {
    let mut cfg = RigConfig {
        host: HostChoice::Null,
        second_output: true,
        ..Default::default()
    };
    cfg.scene.items = 200;
    cfg.scene.edges = 300;
    cfg.scene.idle_items = 12;
    let rig = Rig::start(cfg).expect("no device needed");
    let bring_up = lince_stage::proof::bring_up(&rig)
        .expect("summaries arrive and the outputs go idle");
    assert!(bring_up > 0.0);
    assert!((0..2).all(|o| rig.status.idle[o].load(Ordering::Relaxed)));
    let report = rig.finish().unwrap();
    assert_eq!(report.stage.counters.frames_skipped, 0);
    assert!(report.stage.frame_totals.iter().all(|&n| n > 0));
}
