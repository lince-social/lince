//! The glyph atlas over many rest zooms (render's DR-64) on a Stage with no GPU: Live text resting
//! at one distinct scale after another makes an exact set at each. With eviction the atlas stays
//! within its page budget, its entries do not grow with every size, and every rest's text lands;
//! with eviction off (the rule before) the pages fill and later sizes are refused. The test plays
//! Content; the measurement (ignored) prints the atlas's memory over 50 rests.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::proto::StageCtl;
use lince_wire::{
    ArenaRange, ChunkPatch, ContentEnds, FontDef, GlyphDef, GlyphUses, ItemId, ItemUpdate, Rect,
    Txn,
};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(60);
const FONT: u32 = 1;
/// Glyph slots 1..=GLYPHS, glyph ids 3.. of the UI face: real outlines, rastered for real.
const GLYPHS: u32 = 400;

/// A Stage whose one view shows an item of 640 × 1,000 with twelve Live chunks of 20 px text that
/// use every glyph; the text defined and its first content applied.
fn start(stage: StageConfig) -> (StageHandle, ContentEnds) {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (handle, grants, item) = spawn_null(
        NullStageConfig {
            stage,
            ..NullStageConfig::default()
        },
        ends,
        |s| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [320.0, 500.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("item")
        },
    )
    .expect("stage");
    std::mem::forget(grants);
    let glyph_defs = (1..=GLYPHS)
        .map(|s| GlyphDef {
            slot: s,
            face: 0,
            gid: 2 + s as u16,
            g_local: s - 1,
        })
        .collect();
    let uses: GlyphUses =
        vec![(FONT, (1..=GLYPHS).collect::<Vec<u32>>().into_boxed_slice())].into_boxed_slice();
    let chunks = (0..12)
        .map(|k| ChunkPatch::Insert {
            at: k,
            range: ArenaRange {
                block: 0,
                first: k,
                count: 1,
            },
            bounds: Rect::from_xywh(0.0, k as f32 * 80.0, 600.0, 80.0),
            flags: 0,
            glyph_uses: Some(uses.clone()),
        })
        .collect();
    content.txn_tx.send(Box::new(Txn {
        turn: 1,
        font_defs: vec![FontDef {
            font_inst: FONT,
            face: 0,
            size: 20.0,
        }],
        glyph_defs,
        items: vec![ItemUpdate {
            item,
            chunks,
            ..Default::default()
        }],
        ..Default::default()
    }));
    content.txn_tx.flush();
    let _: ItemId = item;
    (handle, content)
}

/// The atlas after a rest at `zoom`: (pages, entries, contexts, evictions).
fn rest_at(stage: &mut StageHandle, content: &mut ContentEnds, zoom: f64) -> (u64, u64, u64, u64) {
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [0.0, 0.0],
        zoom,
    });
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(200) {
        while content.ui_rx.recv().is_some() {}
        while content.free_rx.recv().is_some() {}
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        stage.settle(Duration::from_millis(40), PATIENCE),
        "at rest at zoom {zoom}"
    );
    let s = &stage.status;
    (
        s.atlas_pages.load(Ordering::Relaxed),
        s.atlas_entries.load(Ordering::Relaxed),
        s.atlas_ctxs.load(Ordering::Relaxed),
        s.atlas_evictions.load(Ordering::Relaxed),
    )
}

/// Rest zooms from 1.0 up by `step`, `rests` of them: 20 px text at 20 ppem and up (64 at most).
fn zooms(rests: usize, step: f64) -> Vec<f64> {
    (0..rests).map(|k| 1.0 + k as f64 * step).collect()
}

#[test]
fn a_full_atlas_evicts_and_every_rests_text_lands_within_the_budget() {
    let cfg = StageConfig {
        atlas_pages: 2,
        ..StageConfig::default()
    };
    let (mut stage, mut content) = start(cfg);
    assert!(
        stage.settle(Duration::from_millis(40), PATIENCE),
        "first content at rest"
    );
    let mut last = (0, 0, 0, 0);
    for z in zooms(12, 0.18) {
        last = rest_at(&mut stage, &mut content, z);
        assert!(
            last.0 <= 2,
            "within the budget of two pages at zoom {z}: {last:?}"
        );
    }
    assert!(last.3 > 0, "sets were evicted: {last:?}");
    let report = stage.stop().expect("clean stop");
    assert_eq!(
        report.text.atlas_refused, 0,
        "every rest's glyphs placed: {:?}",
        report.text
    );
    let per_set = 1024 * 4;
    assert!(
        last.1 < 12 * per_set,
        "entries do not grow with every size: {last:?}"
    );
}

#[test]
fn with_eviction_off_a_full_atlas_refuses_later_sizes() {
    let cfg = StageConfig {
        atlas_pages: 2,
        atlas_evict: false,
        ..StageConfig::default()
    };
    let (mut stage, mut content) = start(cfg);
    assert!(
        stage.settle(Duration::from_millis(40), PATIENCE),
        "first content at rest"
    );
    for z in zooms(12, 0.18) {
        rest_at(&mut stage, &mut content, z);
    }
    let report = stage.stop().expect("clean stop");
    assert_eq!(report.text.evictions, 0);
    assert!(
        report.text.atlas_refused > 0,
        "the rule before: later sizes refused: {:?}",
        report.text
    );
}

#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_the_atlas_over_50_rest_zooms() {
    for evict in [true, false] {
        let cfg = StageConfig {
            atlas_evict: evict,
            ..StageConfig::default()
        };
        let (mut stage, mut content) = start(cfg);
        assert!(
            stage.settle(Duration::from_millis(40), PATIENCE),
            "first content at rest"
        );
        println!(
            "eviction {}: rest, zoom, pages (MiB), entries (KiB), contexts, evictions",
            if evict { "on" } else { "off" }
        );
        let t0 = Instant::now();
        for (k, z) in zooms(50, 0.04).into_iter().enumerate() {
            let (pages, entries, ctxs, ev) = rest_at(&mut stage, &mut content, z);
            if k < 3 || (k + 1) % 5 == 0 {
                println!(
                    "  {:2} {z:.2}: {pages} ({}), {:.0}, {ctxs}, {ev}",
                    k + 1,
                    pages * 4,
                    entries as f64 * 16.0 / 1024.0
                );
            }
        }
        let secs = t0.elapsed().as_secs_f64();
        let report = stage.stop().expect("clean stop");
        let t = report.text;
        println!(
            "  in {secs:.1} s: exact sets made {}, ladder sets {}, evictions {}, glyph images refused {}, images uploaded {}, atlas bytes uploaded {:.1} MiB",
            t.sets,
            t.ladder_sets,
            t.evictions,
            t.atlas_refused,
            t.images_uploaded,
            t.bytes_uploaded as f64 / 1048576.0
        );
    }
}
