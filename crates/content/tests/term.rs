//! The terminal grid through the stage double (`05b` §8): an emulator writes a grid; Content
//! reads the rows that changed; a scroll moves rows instead of drawing them again; a flood is
//! read once however much was written; colours, backgrounds and the cursor are drawn by cell.

use lince_content::harness::{headless_content, StageDouble};
use lince_content::rows::NodeIdx;
use lince_content::style::{rgba, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::term::{cell_flags, Cell, Grid, TermShared};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::{FontDb, Kind, Lod};
use std::cell::Cell as StdCell;
use std::rc::Rc;
use std::sync::Arc;

const MONO: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf"));

const FG: u32 = rgba(220, 222, 228, 255);
const BG: u32 = rgba(24, 26, 32, 255);
const RED: u32 = rgba(220, 50, 47, 255);
const BLUE: u32 = rgba(38, 139, 210, 255);

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(MONO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1280.0, 800.0])
}

/// A terminal of `cols` × `rows` as item 1.
fn terminal(d: &mut StageDouble, cols: u16, rows: u16) -> (Arc<TermShared>, Rc<StdCell<NodeIdx>>) {
    let shared = TermShared::new(Grid::new(cols, rows, Cell::blank(FG, BG)));
    let view = Rc::new(StdCell::new(0));
    let (s2, v2) = (shared.clone(), view.clone());
    d.w().add_item(1, "Terminal", Rc::new(move |w: &mut World, _, root| {
        let style = TextStyle { face: 0, size: 14.0, line_height: 1.3, colour: FG };
        let v = w.terminal(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual { fill: BG, ..Visual::NONE }, s2.clone(), style);
        v2.set(v);
    }));
    d.place(1, [0.0, 0.0], [1100.0, 700.0], Lod::Live);
    d.pump();
    (shared, view)
}

fn print(g: &mut Grid, row: u16, text: &str, fg: u32, bg: u32) {
    for (i, ch) in text.chars().enumerate() {
        g.set(row, i as u16, Cell { ch, fg, bg, flags: 0 });
    }
}

#[test]
fn colours_backgrounds_and_the_cursor_are_drawn_by_cell() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 80, 24);
    let view = view.get();
    assert_eq!(d.c.w.terms[&view].rows_len(), 24);
    shared.write(|g| {
        print(g, 0, "hello", RED, BLUE);
        print(g, 0, "", FG, BG);
        g.cursor = (0, 5);
    });
    d.pump();
    assert_eq!(d.c.w.term_row_text(view, 0).as_deref(), Some("hello"));
    let prims = d.prims(1);
    let glyphs = prims.iter().filter(|(p, _)| p.kind_bits() == Kind::Glyph as u32 && p.colour == RED).count();
    assert_eq!(glyphs, 5, "five red glyphs");
    let cw = d.c.w.text.cell_width(0, 14.0);
    let rects: Vec<([f32; 4], u32)> = prims.iter().filter(|(p, _)| p.kind_bits() == Kind::Rect as u32).map(|(p, _)| (p.a, p.colour)).collect();
    assert!(rects.iter().any(|(r, c)| *c == BLUE && (r[2] - 5.0 * cw).abs() < 0.5), "one background run of five cells: {rects:?}");
    assert!(rects.iter().any(|(r, c)| *c != BLUE && *c != BG && (r[0] - 5.0 * cw).abs() < 0.5 && (r[2] - cw).abs() < 0.5), "the cursor's block at column 5");
}

#[test]
fn a_scroll_moves_rows_and_fills_only_the_new_one() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 80, 24);
    let view = view.get();
    shared.write(|g| {
        for r in 0..24 {
            print(g, r, &format!("line {r}"), FG, BG);
        }
    });
    d.pump();
    let row0 = d.c.w.term_row_node(view, 0).unwrap();
    let (filled, moved, encoded) = (d.c.w.term_stats.rows_filled, d.c.w.term_stats.rows_moved, d.c.w.stats.chunks_encoded);
    // One line printed at the bottom: the screen scrolls by one.
    shared.write(|g| {
        g.scroll_up(1);
        print(g, 23, "line 24", FG, BG);
    });
    d.pump();
    assert_eq!(d.c.w.term_row_text(view, 0).as_deref(), Some("line 1"));
    assert_eq!(d.c.w.term_row_text(view, 23).as_deref(), Some("line 24"));
    assert_eq!(d.c.w.term_stats.rows_filled - filled, 1, "one row filled");
    assert_eq!(d.c.w.term_stats.rows_moved - moved, 23, "the others moved");
    assert_eq!(d.c.w.stats.chunks_encoded - encoded, 1, "one row encoded: the moved rows keep their chunks");
    // The row that showed line 0 now shows line 24, at the bottom.
    assert_eq!(d.c.w.term_row_node(view, 23), Some(row0));
}

#[test]
fn a_flood_is_read_once_however_much_was_written() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 120, 40);
    let view = view.get();
    let reads = d.c.w.term_stats.reads;
    let filled = d.c.w.term_stats.rows_filled;
    // A program prints 10,000 lines before Content's next turn.
    shared.write(|g| {
        for i in 0..10_000u32 {
            g.scroll_up(1);
            print(g, 39, &format!("output line {i}"), FG, BG);
        }
    });
    d.pump();
    assert_eq!(d.c.w.term_stats.reads - reads, 1, "one read");
    assert!(d.c.w.term_stats.rows_filled - filled <= 40, "at most the visible rows are filled");
    assert_eq!(d.c.w.term_row_text(view, 39).as_deref(), Some("output line 9999"));
    assert_eq!(d.c.w.term_row_text(view, 0).as_deref(), Some("output line 9960"));
}

#[test]
fn wide_characters_take_two_cells() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 20, 2);
    let view = view.get();
    shared.write(|g| {
        g.set(0, 0, Cell { ch: '日', fg: FG, bg: BG, flags: cell_flags::WIDE });
        g.set(0, 1, Cell { ch: ' ', fg: FG, bg: BG, flags: cell_flags::SPACER });
        g.set(0, 2, Cell { ch: 'x', fg: RED, bg: BG, flags: 0 });
    });
    d.pump();
    assert_eq!(d.c.w.term_row_text(view, 0).as_deref(), Some("日x"));
    let cw = d.c.w.text.cell_width(0, 14.0);
    let x = d.prims(1).iter().filter(|(p, _)| p.kind_bits() == Kind::Glyph as u32 && p.colour == RED).map(|(p, _)| p.a[0]).next().unwrap();
    let row_x = 0.0;
    assert!((x - row_x - 2.0 * cw).abs() < cw * 0.5, "x at column 2: {x} (cell {cw})");
}

#[test]
fn a_terminal_no_view_shows_is_written_and_drawn_whole_when_it_shows_again() {
    let mut d = double();
    let (shared, _view) = terminal(&mut d, 40, 10);
    d.w().release_item(1);
    d.pump();
    shared.write(|g| print(g, 3, "while hidden", FG, BG));
    d.place(1, [0.0, 0.0], [1100.0, 700.0], Lod::Live);
    d.pump();
    let view = *d.c.w.terms.keys().next().expect("built again");
    assert_eq!(d.c.w.term_row_text(view, 3).as_deref(), Some("while hidden"));
}
