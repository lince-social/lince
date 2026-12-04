//! The text pipeline comes to rest (C6.5; DECISIONS.md DR-19): every batch the raster worker
//! returns is uploaded by a frame, also a batch that names no placement: the curves of glyphs
//! Content defines before anything draws them (Content shapes ahead; a typed character in a field
//! whose exact rasters are already present makes only such a batch). Until it is uploaded,
//! `text_quiet` is false and `settle` cannot return.

use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::text::font::ui_font_db;
use lince_wire::{FontDef, GlyphDef, Txn};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[test]
fn curves_of_glyphs_nothing_draws_yet_land_and_the_stage_comes_to_rest() {
    let fonts = ui_font_db().unwrap();
    let (stage_ends, mut content, _dynamics) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts),
        ..NullStageConfig::default()
    };
    let (stage, _grants, ()) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        stage.add_view(0, ws);
    })
    .expect("the null host starts");
    assert!(
        stage.settle(Duration::from_millis(100), Duration::from_secs(10)),
        "an empty scene rests"
    );
    let frames = stage.status.frames[0].load(Ordering::Relaxed);

    for round in 0..3u32 {
        let glyph_defs = (0..5)
            .map(|k| GlyphDef {
                slot: round * 5 + k,
                face: 0,
                gid: (36 + round * 5 + k) as u16,
                g_local: round * 5 + k,
            })
            .collect();
        let txn = Txn {
            turn: round as u64 + 1,
            font_defs: vec![FontDef {
                font_inst: 0,
                face: 0,
                size: 14.0,
            }],
            glyph_defs,
            ..Default::default()
        };
        content.txn_tx.send(Box::new(txn));
        content.txn_tx.flush();
        let want = round as u64 + 1;
        assert!(
            stage.wait_until(Duration::from_secs(5), |s| s
                .raster_requests
                .load(Ordering::Relaxed)
                >= want),
            "the curves are requested"
        );
        assert!(
            stage.settle(Duration::from_millis(100), Duration::from_secs(10)),
            "round {round}: the batch is uploaded and the Stage rests (text_quiet {}, idle {})",
            stage.status.text_quiet.load(Ordering::Relaxed),
            stage.status.idle[0].load(Ordering::Relaxed)
        );
        while content.ui_rx.recv().is_some() {}
        while content.free_rx.recv().is_some() {}
    }
    let carried = stage.status.frames[0].load(Ordering::Relaxed) - frames;
    assert!(
        (3..=6).contains(&carried),
        "{carried} frames for three batches"
    );
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}
