//! Exact-set eviction on the GPU (render's DR-64): Live text rested at one zoom after another fills
//! a one-page atlas, so sets are evicted and their room serves the sizes after them; back at an
//! earlier zoom the text is drawn exactly as it was the first time, from the same rasters in other
//! cells. The test plays Content: one item whose Live chunk is four lines of every printable ASCII
//! glyph at 21 px. Needs a Vulkan device; without one the test reports that and passes vacuously.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::proto::StageCtl;
use lince_stage::text::font::ui_font_db;
use lince_stage::text::shape::{FontInsts, GlyphDir, ShapedLine, Shaper};
use lince_wire::{
    ArenaRange, ArenaWriter, ChunkPatch, ItemUpdate, Prim, PropPatch, Rect, Txn, chunk_flags, slots,
};
use std::sync::atomic::Ordering;
use std::time::Duration;

const W: u32 = 640;
const H: u32 = 360;
/// The world point the camera looks at: the middle of the text block.
const CENTRE: [f64; 2] = [-170.0, -60.0];

fn rest_at(stage: &mut DeviceStage, view: u32, zoom: f64) -> Vec<u8> {
    stage.send(StageCtl::Camera {
        view,
        centre: CENTRE,
        zoom,
    });
    std::thread::sleep(Duration::from_millis(250));
    assert!(
        stage.settle(Duration::from_millis(60), Duration::from_secs(30)),
        "the Stage settles at zoom {zoom}"
    );
    stage.snapshot(0).expect("an image")
}

#[test]
fn evicted_sets_room_serves_later_sizes_and_an_earlier_zoom_draws_the_same() {
    let (stage_ends, mut content, _dynamics) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "M".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let cfg = StageConfig {
        atlas_pages: 1,
        ..StageConfig::default()
    };
    let started = spawn_headless(outputs, cfg, stage_ends, |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        s.set_camera(view, CENTRE, 1.0);
        let item = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [320.0, 120.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .unwrap();
        (view, item)
    });
    let (mut stage, grants, (view, item)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let db = ui_font_db().unwrap();
    let mut shaper = Shaper::new(db.clone()).unwrap();
    let mut fonts = FontInsts::new(grants.font_insts);
    let mut glyphs = GlyphDir::new(grants.glyph_info);
    let font = fonts.get(&db, 0, 21.0).unwrap();
    let node = slots::INNER;
    let text: Vec<char> = (33u8..127).map(char::from).collect();
    let (mut prims, mut used) = (Vec::new(), Vec::new());
    let mut line = ShapedLine::default();
    for (k, part) in text.chunks(24).enumerate() {
        shaper.shape_line(&part.iter().collect::<String>(), 0, 21.0, &mut line);
        for g in &line.glyphs {
            let (slot, visible) = glyphs.get(&db, g.face, g.gid).unwrap();
            if visible {
                prims.push(Prim::glyph(
                    [8.0 + g.x, 8.0 + k as f32 * 26.0 + g.y],
                    slot,
                    font,
                    0xFFEE_E6E2,
                    node,
                    0,
                ));
                used.push(slot);
            }
        }
    }
    used.sort_unstable();
    used.dedup();
    let mut writer = ArenaWriter::new();
    writer.attach(grants.block_index, grants.block);
    writer.write(grants.block_index, 0, &prims).unwrap();
    let range = ArenaRange {
        block: grants.block_index,
        first: 0,
        count: prims.len() as u32,
    };
    let chunk = ChunkPatch::Insert {
        at: 0,
        range,
        bounds: Rect::from_xywh(0.0, 0.0, 640.0, 240.0),
        flags: chunk_flags::HAS_TEXT,
        glyph_uses: Some(vec![(font, used.into_boxed_slice())].into_boxed_slice()),
    };
    let props = vec![PropPatch::Add {
        slot: node,
        parent: lince_wire::gpu::NONE,
        xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        flags: 0,
        opacity: 1.0,
    }];
    let txn = Txn {
        turn: 1,
        font_defs: std::mem::take(&mut fonts.new_defs),
        glyph_defs: std::mem::take(&mut glyphs.new_defs),
        items: vec![ItemUpdate {
            item,
            chunks: vec![chunk],
            props,
            ..Default::default()
        }],
        ..Default::default()
    };
    content.txn_tx.send(Box::new(txn));
    content.txn_tx.flush();

    let early = rest_at(&mut stage, view, 1.2);
    let ev0 = stage.status.atlas_evictions.load(Ordering::Relaxed);
    for k in 0..24 {
        rest_at(&mut stage, view, 1.275 + 0.075 * k as f64);
    }
    let evictions = stage.status.atlas_evictions.load(Ordering::Relaxed) - ev0;
    let pages = stage.status.atlas_pages.load(Ordering::Relaxed);
    let again = rest_at(&mut stage, view, 1.2);
    let lit = early
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[1] > 120)
        .count();
    let differing = early
        .as_chunks::<4>()
        .0
        .iter()
        .zip(again.as_chunks::<4>().0)
        .filter(|(a, b)| a != b)
        .count();
    eprintln!(
        "evictions {evictions}, pages {pages}, contexts {}, entries {}, text px {lit}, px differing {differing} of {}",
        stage.status.atlas_ctxs.load(Ordering::Relaxed),
        stage.status.atlas_entries.load(Ordering::Relaxed),
        W * H
    );
    assert!(lit > 2000, "the text is drawn: {lit} light px");
    assert!(evictions > 0, "a one-page atlas evicted over 24 more sizes");
    assert_eq!(pages, 1, "within its budget");
    assert_eq!(differing, 0, "zoom 1.2 drawn the same after the evictions");
    stage.stop().unwrap();
}
