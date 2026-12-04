//! The old text weight on the GPU (`glyph_weight` in `shaders/prim.wgsl`, path `glyph-weight` of
//! `lince_wire::unvalidated`, validated and on without the gate): glyph coverage is drawn as
//! blending in linear light would draw it, as the old interface did — light text on a dark box
//! heavier, dark text on a light box lighter — though everything blends in encoded space. The
//! test plays Content: the same label,
//! "Next texture preset" at 14 px, light on a dark item and dark on a light one; the share of the
//! way from the box to the text that its pixels reach, summed, differs between the two by the
//! linear-light weight (with plain encoded blending the two sums are equal: the same coverage).
//! Needs a Vulkan device; without one the test reports that and passes vacuously. Lavapipe with
//! validation and GPU-assisted validation first.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::spawn_headless;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::text::font::ui_font_db;
use lince_stage::text::shape::{FontInsts, GlyphDir, ShapedLine, Shaper};
use lince_wire::{
    ArenaRange, ArenaWriter, ChunkPatch, ItemUpdate, Kind, Prim, PropPatch, Rect, StyleId, Txn,
    chunk_flags, slots,
};
use std::time::Duration;

const W: u32 = 640;
const H: u32 = 360;
const DARK: u32 = 0xFF20_2020;
const LIGHT: u32 = 0xFFF0_F0F0;

/// The ink of the label in the box `[x0, y0, x1, y1]` (output px): the share of the way from the
/// box's colour `bg` to the text's `fg` each pixel's green reaches, summed.
fn ink(img: &[u8], [x0, y0, x1, y1]: [u32; 4], bg: f32, fg: f32) -> f32 {
    let mut sum = 0.0;
    for y in y0..y1 {
        for x in x0..x1 {
            let g = img[((y * W + x) * 4 + 1) as usize] as f32;
            sum += ((g - bg) / (fg - bg)).clamp(0.0, 1.0);
        }
    }
    sum
}

#[test]
fn light_text_on_dark_is_drawn_heavier_than_dark_text_on_light() {
    assert!(
        lince_wire::unvalidated::allows(lince_wire::unvalidated::path::GLYPH_WEIGHT),
        "glyph-weight runs without the gate"
    );
    let (stage_ends, mut content, _dynamics) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "M".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        s.set_camera(view, [0.0, 0.0], 1.0);
        let dark = s
            .add_item(
                ws,
                Pose::flat(0.0, -60.0),
                [200.0, 30.0, 0.0],
                DARK,
                Authority::Authored,
            )
            .unwrap();
        let light = s
            .add_item(
                ws,
                Pose::flat(0.0, 60.0),
                [200.0, 30.0, 0.0],
                LIGHT,
                Authority::Authored,
            )
            .unwrap();
        (dark, light)
    });
    let (mut stage, grants, (dark, light)) = match started {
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
    let font = fonts.get(&db, 0, 14.0).unwrap();
    let mut line = ShapedLine::default();
    shaper.shape_line("Next texture preset", 0, 14.0, &mut line);
    let mut writer = ArenaWriter::new();
    writer.attach(grants.block_index, grants.block);
    let mut items = Vec::new();
    let mut first = 0;
    for (k, (item, bg, colour)) in [(dark, DARK, 0xFFE0_E8CEu32), (light, LIGHT, 0xFF20_2020u32)]
        .into_iter()
        .enumerate()
    {
        let node = slots::INNER + k as u32;
        let (mut prims, mut used) = (
            vec![Prim::rect(
                Kind::Rect,
                [0.0, 0.0, 400.0, 60.0],
                bg,
                0,
                StyleId(0),
                node,
                0,
            )],
            Vec::new(),
        );
        for g in &line.glyphs {
            let (slot, visible) = glyphs.get(&db, g.face, g.gid).unwrap();
            if visible {
                prims.push(Prim::glyph(
                    [20.0 + g.x, 36.0 + g.y],
                    slot,
                    font,
                    colour,
                    node,
                    0,
                ));
                used.push(slot);
            }
        }
        used.sort_unstable();
        used.dedup();
        writer.write(grants.block_index, first, &prims).unwrap();
        let range = ArenaRange {
            block: grants.block_index,
            first,
            count: prims.len() as u32,
        };
        first += 64;
        let chunk = ChunkPatch::Insert {
            at: 0,
            range,
            bounds: Rect::from_xywh(0.0, 0.0, 400.0, 60.0),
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
        items.push(ItemUpdate {
            item,
            chunks: vec![chunk],
            props,
            ..Default::default()
        });
    }
    let txn = Txn {
        turn: 1,
        font_defs: std::mem::take(&mut fonts.new_defs),
        glyph_defs: std::mem::take(&mut glyphs.new_defs),
        items,
        ..Default::default()
    };
    content.txn_tx.send(Box::new(txn));
    content.txn_tx.flush();
    std::thread::sleep(Duration::from_millis(250));
    assert!(
        stage.settle(Duration::from_millis(60), Duration::from_secs(30)),
        "the Stage settles"
    );
    let img = stage.snapshot(0).expect("an image");
    let heavy = ink(&img, [130, 110, 300, 140], 0x20 as f32, 0xE8 as f32);
    let thin = ink(&img, [130, 230, 300, 260], 0xF0 as f32, 0x20 as f32);
    eprintln!("ink light on dark {heavy:.1}, dark on light {thin:.1}");
    assert!(heavy > 20.0 && thin > 10.0, "both labels are drawn");
    assert!(
        heavy > thin * 1.3,
        "light text on dark heavier than dark on light: {heavy:.1} against {thin:.1}"
    );
    stage.stop().unwrap();
}
