//! The code view through the stage double (`05b` §7, `05ae` B): a 400,000-line file in a rope,
//! of which only the lines in view exist; a keystroke inside a line reads and draws that line
//! only; scrolling one line reads one new line; a jump is arithmetic; a long line is laid out
//! only around the columns that show.

use lince_content::code::{CodeDef, CodeMarks, LineFn};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::text::{face_from_bytes, mono_byte, mono_col};
use lince_content::world::World;
use lince_wire::{FontDb, Kind, Lod, Mods};
use ropey::Rope;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const MONO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf"
));

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(MONO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1280.0, 800.0])
}

fn code_style() -> TextStyle {
    TextStyle {
        face: 0,
        size: 14.0,
        line_height: 1.4,
        colour: rgba(30, 32, 40, 255),
    }
}

/// Line `i` of a rope, without its break.
fn line_of(rope: &Rope, i: u32) -> Arc<str> {
    let l = rope.line(i as usize);
    let s: String = l.chars().filter(|c| *c != '\n' && *c != '\r').collect();
    Arc::from(s)
}

struct Editor {
    rope: Rc<RefCell<Rope>>,
    view: Rc<Cell<NodeIdx>>,
    pressed: Rc<Cell<Option<(u32, u32)>>>,
}

/// A code view over `text` in item 1, placed 800 × 600.
fn editor(d: &mut StageDouble, text: &str) -> Editor {
    let rope = Rc::new(RefCell::new(Rope::from_str(text)));
    let view = Rc::new(Cell::new(0));
    let pressed = Rc::new(Cell::new(None));
    let (r, v, p) = (rope.clone(), view.clone(), pressed.clone());
    d.w().add_item(
        1,
        "Editor",
        Rc::new(move |w: &mut World, _, root| {
            let r2 = r.clone();
            let line: LineFn =
                Rc::new(move |_w: &mut World, i: u32| (line_of(&r2.borrow(), i), None));
            let p2 = p.clone();
            let count = r.borrow().len_lines() as u32;
            let def = CodeDef {
                count,
                style: code_style(),
                tab: 4,
                on_press: Some(Rc::new(
                    move |_w: &mut World, _view, line, col, _clicks, _mods: Mods| {
                        p2.set(Some((line, col)))
                    },
                )),
            };
            let n = w.code_view(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                Visual {
                    fill: rgba(252, 252, 250, 255),
                    ..Visual::NONE
                },
                def,
                line,
            );
            v.set(n);
        }),
    );
    d.place(1, [0.0, 0.0], [800.0, 600.0], Lod::Live);
    d.pump();
    Editor {
        rope,
        view,
        pressed,
    }
}

fn big_file() -> String {
    let mut s = String::with_capacity(400_000 * 40);
    for i in 0..400_000u32 {
        s.push_str(&format!("fn line_{i}() {{ let x = {i}; }}\n"));
    }
    s
}

/// The text of the row that shows line `i`, if one does.
fn shown(d: &StageDouble, view: NodeIdx, i: u32) -> Option<Arc<str>> {
    let l = d.c.w.lists.get(&view)?;
    let row = l.rows.get(&i)?.root;
    let text = d.c.w.rows.children(row).next()?;
    d.c.w.rows.text.get(&text).map(|t| t.text.clone())
}

#[test]
fn a_keystroke_in_a_large_file_reads_and_draws_one_line() {
    let mut d = double();
    let e = editor(&mut d, &big_file());
    let view = e.view.get();
    let count = e.rope.borrow().len_lines() as u32;
    let rows = d.c.w.lists[&view].rows.len();
    assert!(
        (30..=96).contains(&rows),
        "{rows} rows exist of {count} lines"
    );
    assert_eq!(
        shown(&d, view, 5).as_deref(),
        Some("fn line_5() { let x = 5; }")
    );
    let read = d.c.w.code_stats.lines_read;
    {
        let mut r = e.rope.borrow_mut();
        let at = r.line_to_char(5) + 3;
        r.insert(at, "z");
    }
    let encoded = d.c.w.stats.chunks_encoded;
    d.w().code_edit(view, 5, 1, 1, count);
    d.pump();
    assert_eq!(d.c.w.code_stats.lines_read - read, 1, "one line read");
    assert_eq!(
        shown(&d, view, 5).as_deref(),
        Some("fn zline_5() { let x = 5; }")
    );
    assert_eq!(
        d.c.w.stats.chunks_encoded - encoded,
        1,
        "one row encoded again"
    );
    {
        let mut r = e.rope.borrow_mut();
        let at = r.line_to_char(6) - 1;
        r.insert(at, "\n");
    }
    let read = d.c.w.code_stats.lines_read;
    d.w().code_edit(view, 5, 1, 2, count + 1);
    d.pump();
    assert_eq!(shown(&d, view, 6).as_deref(), Some(""));
    assert_eq!(
        shown(&d, view, 7).as_deref(),
        Some("fn line_6() { let x = 6; }")
    );
    let reread = d.c.w.code_stats.lines_read - read;
    assert!(
        reread as usize <= rows,
        "only rows that exist are read again: {reread}"
    );
    d.w().code_reveal(view, 250_000);
    d.pump();
    assert_eq!(
        shown(&d, view, 250_000).as_deref(),
        Some("fn line_249999() { let x = 249999; }")
    );
    assert!(d.c.w.lists[&view].rows.len() <= 96);
}

#[test]
fn scrolling_one_line_reads_one_new_line() {
    let mut d = double();
    let _e = editor(&mut d, &big_file());
    for _ in 0..3 {
        d.wheel([400.0, 300.0], 24.0);
        d.pump();
    }
    let read = d.c.w.code_stats.lines_read;
    d.wheel([400.0, 300.0], 20.0);
    d.pump();
    let more = d.c.w.code_stats.lines_read - read;
    assert!(
        more <= 2,
        "one line's worth of scrolling reads at most a line or two: {more}"
    );
}

#[test]
fn the_caret_and_the_selection_are_drawn_by_column() {
    let mut d = double();
    let e = editor(&mut d, "fn main() {\n\tlet x = 1;\n}\n");
    let view = e.view.get();
    let style = code_style();
    let cw = d.c.w.text.cell_width(style.face, style.size);
    let caret_col = mono_col("\tlet x = 1;", 1, 4);
    assert_eq!(caret_col, 4);
    d.w().code_set_marks(
        view,
        CodeMarks {
            caret: Some((1, caret_col)),
            anchor: Some((0, 3)),
        },
    );
    d.pump();
    let prims = d.prims(1);
    let rects: Vec<[f32; 4]> = prims
        .iter()
        .filter(|(p, _)| p.kind_bits() == Kind::Rect as u32)
        .map(|(p, _)| p.a)
        .collect();
    assert!(
        rects
            .iter()
            .any(|r| r[2] < 2.0 && (r[0] + 0.75 - 4.0 * cw).abs() < 0.5),
        "caret at column 4: {rects:?}"
    );
    assert!(
        rects
            .iter()
            .any(|r| (r[0] - 3.0 * cw).abs() < 0.5 && r[2] > 7.0 * cw),
        "line 0 selected from column 3: {rects:?}"
    );
    assert!(
        rects
            .iter()
            .any(|r| r[0].abs() < 0.5 && (r[2] - 4.0 * cw).abs() < 0.5),
        "line 1 selected to the caret: {rects:?}"
    );
    let row_y = 2.0 * 20.0 + 10.0;
    assert!(d.click_at([cw * 1.2, row_y]));
    d.pump();
    assert_eq!(e.pressed.get(), Some((2, 1)));
    assert_eq!(mono_byte("}", 1, 4), 1);
}

#[test]
fn a_long_line_is_laid_out_only_where_it_shows() {
    let mut d = double();
    let long: String = (0..50_000)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let e = editor(&mut d, &format!("{long}\nshort\n"));
    let view = e.view.get();
    d.w().code_columns(view, 1_000, 80);
    d.pump();
    let row = d.c.w.lists[&view].rows[&0].root;
    let text = d.c.w.rows.children(row).next().unwrap();
    let layout = d.c.w.rows.text[&text].layout.clone().expect("laid out");
    assert!(
        layout.glyphs.len() <= 81,
        "{} glyphs for a window of 80 columns",
        layout.glyphs.len()
    );
    assert!(layout.glyphs[0].x.abs() < 2.0);
}

#[test]
fn wide_characters_and_tabs_take_their_cells() {
    assert_eq!(mono_col("a\tb", 2, 4), 4);
    assert_eq!(mono_col("日本", 3, 4), 2);
    assert_eq!(mono_col("日本x", 6, 4), 4);
    assert_eq!(mono_byte("日本", 1, 4), 3);
    assert_eq!(mono_byte("日本", 0, 4), 0);
    assert_eq!(mono_byte("a\tb", 3, 4), 2);
}
