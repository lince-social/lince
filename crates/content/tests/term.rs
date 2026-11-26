//! The terminal grid through the stage double (`05b` §8): an emulator publishes a screen; Content
//! takes the rows that changed, once per frame and only while a view shows it at Live; a scroll
//! moves rows instead of drawing them again; a flood is taken once however much was written;
//! colours, backgrounds and the cursor are drawn by cell, straight from the cells.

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
        // The cursor's block is drawn by its row; hidden here, so only the new row is drawn.
        g.cursor_visible = false;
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

/// The emulator parses into a screen of its own and publishes what changed: a scroll turns the
/// shared ring and only the rows that came in are copied; Content moves the rows it has.
#[test]
fn an_emulator_publishes_its_own_screen_and_content_moves_rows() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 40, 6);
    let view = view.get();
    let mut own = Grid::new(40, 6, Cell::blank(FG, BG));
    for r in 0..6 {
        print(&mut own, r, &format!("row {r}"), FG, BG);
    }
    own.cursor_visible = false;
    shared.publish(&mut own);
    assert!(!own.changed(), "published: nothing left to publish");
    d.pump();
    assert_eq!(d.c.w.term_row_text(view, 5).as_deref(), Some("row 5"));
    let (filled, moved, encoded) = (d.c.w.term_stats.rows_filled, d.c.w.term_stats.rows_moved, d.c.w.stats.chunks_encoded);
    // Two lines come in at the bottom.
    own.scroll_up(2);
    print(&mut own, 4, "row 6", FG, BG);
    print(&mut own, 5, "row 7", FG, BG);
    shared.publish(&mut own);
    d.pump();
    let rows: Vec<String> = (0..6).map(|r| d.c.w.term_row_text(view, r).unwrap().to_string()).collect();
    assert_eq!(rows, vec!["row 2", "row 3", "row 4", "row 5", "row 6", "row 7"]);
    assert_eq!(d.c.w.term_stats.rows_filled - filled, 2, "the two new rows copied");
    assert_eq!(d.c.w.term_stats.rows_moved - moved, 4, "the others moved");
    assert_eq!(d.c.w.stats.chunks_encoded - encoded, 2, "two rows encoded");
}

/// A terminal shown below Live (a summary, hidden) is still written and never taken; shown at
/// Live again, it takes everything at once.
#[test]
fn a_terminal_below_live_is_written_and_never_taken() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 40, 4);
    let view = view.get();
    let reads = d.c.w.term_stats.reads;
    d.demand(1, Lod::Summary);
    d.pump();
    for i in 0..50 {
        shared.write(|g| print(g, (i % 4) as u16, &format!("write {i}"), FG, BG));
        d.pump();
    }
    assert_eq!(d.c.w.term_stats.reads, reads, "nothing taken below Live");
    d.demand(1, Lod::Live);
    d.pump();
    assert_eq!(d.c.w.term_stats.reads, reads + 1, "one take when shown again");
    assert_eq!(d.c.w.term_row_text(view, 1).as_deref(), Some("write 49"));
}

/// An idle terminal costs nothing: no take is due and no time is asked for.
#[test]
fn an_idle_terminal_does_no_work() {
    let mut d = double();
    let (shared, _view) = terminal(&mut d, 80, 24);
    shared.write(|g| print(g, 0, "$ ", FG, BG));
    d.pump();
    let (reads, turns) = (d.c.w.term_stats.reads, d.c.turns_total);
    assert!(!d.c.has_work(), "no work waits");
    for _ in 0..10 {
        d.pump();
    }
    assert_eq!(d.c.w.term_stats.reads, reads, "no take without a publication");
    assert!(d.c.turns_total - turns <= 10, "a pump with nothing to do is one empty turn");
    let _ = shared;
}

/// A view asks the Stage for its next frame and takes at the answer: publications between two
/// frames are folded into one take, and a request is held while the item is not shown at Live.
#[test]
fn a_terminal_takes_at_the_stages_frame() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 40, 4);
    let view = view.get();
    let (reads, answered) = (d.c.w.term_stats.reads, d.stats.frames_answered);
    for i in 0..20 {
        shared.write(|g| print(g, 1, &format!("then {i}"), FG, BG));
    }
    d.pump();
    assert_eq!(d.c.w.term_stats.reads, reads + 1, "one take for twenty publications");
    assert_eq!(d.stats.frames_answered, answered + 1, "one frame asked for and answered");
    assert_eq!(d.c.w.term_row_text(view, 1).as_deref(), Some("then 19"));
    // Not shown at Live: the request is held, nothing is taken.
    d.demand(1, Lod::Summary);
    d.pump();
    shared.write(|g| print(g, 2, "while away", FG, BG));
    d.pump();
    assert_eq!(d.c.w.term_stats.reads, reads + 1, "nothing taken below Live");
    d.demand(1, Lod::Live);
    d.pump();
    assert_eq!(d.c.w.term_stats.reads, reads + 2);
    assert_eq!(d.c.w.term_row_text(view, 2).as_deref(), Some("while away"));
    assert!(d.frame_requests.is_empty(), "no request left waiting");
}

/// Two views of one screen each take what changed since their own last take.
#[test]
fn two_views_of_one_screen_each_take_what_changed() {
    let mut d = double();
    let shared = TermShared::new(Grid::new(30, 3, Cell::blank(FG, BG)));
    let views: Rc<std::cell::RefCell<Vec<NodeIdx>>> = Rc::default();
    for item in [1, 2] {
        let (s2, v2) = (shared.clone(), views.clone());
        d.w().add_item(item, "Terminal", Rc::new(move |w: &mut World, _, root| {
            let style = TextStyle { face: 0, size: 14.0, line_height: 1.3, colour: FG };
            let v = w.terminal(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual { fill: BG, ..Visual::NONE }, s2.clone(), style);
            v2.borrow_mut().push(v);
        }));
        d.place(item, [0.0, item as f32 * 200.0], [400.0, 150.0], Lod::Live);
    }
    d.pump();
    shared.write(|g| print(g, 2, "both see this", FG, BG));
    d.pump();
    for &v in views.borrow().iter() {
        assert_eq!(d.c.w.term_row_text(v, 2).as_deref(), Some("both see this"));
    }
    // One view below Live: the other keeps taking; the first catches up when shown.
    d.demand(2, Lod::Proxy);
    d.pump();
    shared.write(|g| print(g, 0, "later", FG, BG));
    d.pump();
    let (a, b) = (views.borrow()[0], views.borrow()[1]);
    assert_eq!(d.c.w.term_row_text(a, 0).as_deref(), Some("later"));
    assert_eq!(d.c.w.term_row_text(b, 0).as_deref(), Some(""));
    d.demand(2, Lod::Live);
    d.pump();
    assert_eq!(d.c.w.term_row_text(b, 0).as_deref(), Some("later"));
}

/// The cursor's block follows its screen row when the screen scrolls under it.
#[test]
fn the_cursor_follows_its_row_across_a_scroll() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 20, 3);
    let view = view.get();
    shared.write(|g| {
        print(g, 2, "abc", FG, BG);
        g.cursor = (2, 3);
    });
    d.pump();
    let cw = d.c.w.text.cell_width(0, 14.0);
    let cursor_rects = |d: &StageDouble| d.prims(1).iter().filter(|(p, _)| p.kind_bits() == Kind::Rect as u32 && (p.a[2] - cw).abs() < 0.01 && p.colour != BG).count();
    assert_eq!(cursor_rects(&d), 1, "one block");
    shared.write(|g| {
        g.scroll_up(1);
        print(g, 2, "def", FG, BG);
    });
    d.pump();
    assert_eq!(cursor_rects(&d), 1, "still one block, on the bottom row");
    let node = d.c.w.term_row_node(view, 2).unwrap();
    let slot = d.c.w.rows.inner[node as usize];
    let on_bottom = d.prims(1).iter().any(|(p, _)| p.kind_bits() == Kind::Rect as u32 && (p.a[2] - cw).abs() < 0.01 && p.colour != BG && p.node == slot);
    assert!(on_bottom, "the block is drawn by the bottom row's node");
}

/// A screen that came in whole (a flood scrolled past it) moves no row: each row stays where it
/// is and draws what is now there.
#[test]
fn a_screen_that_came_in_whole_moves_no_row() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 30, 5);
    let view = view.get();
    let nodes: Vec<_> = (0..5).map(|r| d.c.w.term_row_node(view, r).unwrap()).collect();
    let moved = d.c.w.term_stats.rows_moved;
    shared.write(|g| {
        for i in 0..7u32 {
            g.scroll_up(1);
            print(g, 4, &format!("line {i}"), FG, BG);
        }
    });
    d.pump();
    assert_eq!(d.c.w.term_stats.rows_moved, moved, "no row moved");
    let now: Vec<_> = (0..5).map(|r| d.c.w.term_row_node(view, r).unwrap()).collect();
    assert_eq!(now, nodes, "each screen row is drawn by the same node");
    let rows: Vec<String> = (0..5).map(|r| d.c.w.term_row_text(view, r).unwrap().to_string()).collect();
    assert_eq!(rows, vec!["line 2", "line 3", "line 4", "line 5", "line 6"]);
    // And each node draws its screen row's text.
    for (r, &n) in nodes.iter().enumerate() {
        let slot = d.c.w.rows.inner[n as usize];
        let ys: Vec<f32> = d.prims(1).iter().filter(|(p, _)| p.node == slot && p.kind_bits() == Kind::Glyph as u32).map(|(_, o)| o[1]).collect();
        assert!(!ys.is_empty(), "row {r} draws");
        let y0 = d.c.w.rows.lbox[n as usize].y;
        assert!(ys.iter().all(|y| (y - y0).abs() < 0.5), "row {r} at its own place");
    }
}
