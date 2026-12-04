//! The theme on a heavy scene, through the stage double: a switch of colour scheme restyles in
//! place (no row is rebuilt, every row keeps its style ids), the Stage's style table does not grow
//! with switches or overrides (the GPU styles a theme lets go are reused once their chunks come
//! back), the style tables do not grow either, and a turn at rest costs what it did.
//!
//! Run with `--nocapture` for the timings.

use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::NodeKind;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_controls::look;
use lince_controls::theme::{self, ColorScheme, ThemeSettings, Token, TokenValue};
use lince_wire::{FontDb, Lod};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

/// Items in the scene, and the rows of each (a panel of the old kit: frame, title, rows of
/// buttons and fields).
const ITEMS: u32 = 300;

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato"));
    let (c, block) = headless_content(Arc::new(db)).expect("content");
    StageDouble::new(c, block, [4000.0, 4000.0])
}

/// One item: the old panel kit, about forty rows.
fn panel(w: &mut World, _item: u32, root: u32) {
    let body = look::frame(w, root, "Panel");
    for r in 0..4 {
        let row = look::wrap_row(w, body);
        for b in 0..4 {
            look::button(w, row, &format!("Button {r}.{b}"), |_| {});
        }
        look::field(w, body, "Caption", "Value", 64);
    }
    let card = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0),
        look::sand_visual(),
    );
    look::label(w, card, look::BODY, look::SAND_INK, "In a Sand");
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

#[test]
fn a_theme_switch_on_a_heavy_scene_restyles_in_place_and_the_style_tables_stay_bounded() {
    let mut d = double();
    let builder: lince_content::world::Builder = Rc::new(panel);
    for i in 0..ITEMS {
        let id = 1 + i;
        d.w().add_item(id, "Panel", builder.clone());
        d.place(
            id,
            [(i % 20) as f32 * 200.0, (i / 20) as f32 * 260.0],
            [190.0, 250.0],
            Lod::Live,
        );
    }
    let t = Instant::now();
    d.pump();
    let built = ms(t);
    let themes = theme::themes(d.w());
    for i in 0..ITEMS / 3 {
        themes.restore_item(
            d.w(),
            1 + i,
            theme::ItemStyle {
                kind: Some(theme::SandStyleKind::Record),
                own: Default::default(),
            },
        );
    }
    d.pump();
    let rows = d.w().rows.len();
    let at_rest = |d: &mut StageDouble| {
        let t = Instant::now();
        for _ in 0..50 {
            d.pump();
        }
        ms(t) / 50.0
    };
    let rest_before = at_rest(&mut d);
    let style_ids = |w: &World| -> Vec<_> {
        (1..=ITEMS)
            .map(|i| w.items[&i].root)
            .map(|r| w.rows.vstyle[r as usize])
            .collect()
    };
    let ids = style_ids(&d.c.w);
    let mut switches = Vec::new();
    let mut gpu_after_cycle = Vec::new();
    for cycle in 0..6 {
        for scheme in ColorScheme::ALL
            .into_iter()
            .skip(1)
            .chain([ColorScheme::Dark])
        {
            let t = Instant::now();
            assert!(themes.set(
                d.w(),
                ThemeSettings {
                    scheme,
                    ..Default::default()
                }
            ));
            d.pump();
            switches.push(ms(t));
        }
        gpu_after_cycle.push(d.w().styles.gpu_styles_in_use());
        let _ = cycle;
    }
    let visuals_before = d.w().styles.visual_count();
    for k in 0..200u32 {
        themes.update(d.w(), |s| {
            s.global.set(
                Token::Accent,
                TokenValue::Color([k as u8, 255 - k as u8, 90, 255]),
            );
        });
        d.pump();
    }
    let gpu_after_overrides = d.w().styles.gpu_styles_in_use();
    themes.set(d.w(), ThemeSettings::default());
    d.pump();
    let rest_after = at_rest(&mut d);
    let ids_after = style_ids(&d.c.w);
    switches.sort_by(f64::total_cmp);
    println!(
        "scene: {ITEMS} items, {rows} rows; built in {built:.1} ms\n\
         theme switch (set + the turn that draws it): median {:.2} ms, max {:.2} ms over {} switches\n\
         turn at rest: {rest_before:.3} ms before, {rest_after:.3} ms after\n\
         Content's GPU styles in use after each cycle of the four schemes: {gpu_after_cycle:?}; after 200 accent overrides: {gpu_after_overrides}\n\
         visual styles: {visuals_before} before the overrides, {} after; classes (scopes besides the shared one): {}",
        switches[switches.len() / 2],
        switches[switches.len() - 1],
        switches.len(),
        d.w().styles.visual_count(),
        d.w().styles.class_count(),
    );
    assert_eq!(ids, ids_after);
    assert_eq!(rows, d.w().rows.len(), "no row made or dropped by a switch");
    assert!(
        gpu_after_cycle.windows(2).all(|p| p[1] <= p[0] + 1),
        "{gpu_after_cycle:?}"
    );
    assert!(
        gpu_after_overrides <= gpu_after_cycle[0] + 16,
        "{gpu_after_overrides} vs {gpu_after_cycle:?}"
    );
    assert_eq!(visuals_before, d.w().styles.visual_count());
    assert_eq!(d.w().styles.class_count(), 1);
}

/// A border takes room in its box, as in the old interface's box model: the kit's one-line field
/// (16 px text on a 20 px line, padding 4, the "Control border thickness" border) is 30 px tall
/// with the default 1 px border, as the old File Explorer Castle's measure, and 34 px with a 3 px
/// one; its text sits inside the border.
#[test]
fn the_kits_field_is_as_tall_as_the_old_one_with_its_border() {
    let mut d = double();
    let built: Rc<std::cell::Cell<u32>> = Rc::default();
    let b = built.clone();
    d.w().add_item(
        1,
        "Field",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            b.set(look::input(
                w,
                root,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                "Caption",
                "Value",
                64,
            ));
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    let f = built.get();
    assert_eq!(
        d.w().rows.lbox[f as usize].h,
        30.0,
        "the default 1 px border"
    );
    let themes = theme::themes(d.w());
    themes.update(d.w(), |s| {
        s.global.set(Token::ControlBorder, TokenValue::Number(3.0));
    });
    d.pump();
    assert_eq!(d.w().rows.lbox[f as usize].h, 34.0, "a 3 px border");
    assert_eq!(
        d.w().layout_of(f).padding,
        [7.0; 4],
        "the text inside the border"
    );
}
