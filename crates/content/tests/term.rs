//! The terminal grid through the stage double (`05b` §8): an emulator publishes a screen; Content
//! takes the rows that changed, once per frame and only while a view shows it at Live; a scroll
//! moves rows instead of drawing them again; a flood is taken once however much was written;
//! colours, backgrounds and the cursor are drawn by cell, straight from the cells.

use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::term::{Cell, Grid, TermShared, cell_flags};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::{FontDb, Kind, Lod};
use std::cell::Cell as StdCell;
use std::rc::Rc;
use std::sync::Arc;

const MONO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf"
));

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
    d.w().add_item(
        1,
        "Terminal",
        Rc::new(move |w: &mut World, _, root| {
            let style = TextStyle {
                face: 0,
                size: 14.0,
                line_height: 1.3,
                colour: FG,
            };
            let v = w.terminal(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                Visual {
                    fill: BG,
                    ..Visual::NONE
                },
                s2.clone(),
                style,
            );
            v2.set(v);
        }),
    );
    d.place(1, [0.0, 0.0], [1100.0, 700.0], Lod::Live);
    d.pump();
    (shared, view)
}

fn print(g: &mut Grid, row: u16, text: &str, fg: u32, bg: u32) {
    for (i, ch) in text.chars().enumerate() {
        g.set(
            row,
            i as u16,
            Cell {
                ch,
                fg,
                bg,
                flags: 0,
            },
        );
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
    let glyphs = prims
        .iter()
        .filter(|(p, _)| p.kind_bits() == Kind::Glyph as u32 && p.colour == RED)
        .count();
    assert_eq!(glyphs, 5, "five red glyphs");
    let cw = d.c.w.text.cell_width(0, 14.0);
    let rects: Vec<([f32; 4], u32)> = prims
        .iter()
        .filter(|(p, _)| p.kind_bits() == Kind::Rect as u32)
        .map(|(p, _)| (p.a, p.colour))
        .collect();
    assert!(
        rects
            .iter()
            .any(|(r, c)| *c == BLUE && (r[2] - 5.0 * cw).abs() < 0.5),
        "one background run of five cells: {rects:?}"
    );
    assert!(
        rects.iter().any(|(r, c)| *c != BLUE
            && *c != BG
            && (r[0] - 5.0 * cw).abs() < 0.5
            && (r[2] - cw).abs() < 0.5),
        "the cursor's block at column 5"
    );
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
        g.cursor_visible = false;
    });
    d.pump();
    let row0 = d.c.w.term_row_node(view, 0).unwrap();
    let (filled, moved, encoded) = (
        d.c.w.term_stats.rows_filled,
        d.c.w.term_stats.rows_moved,
        d.c.w.stats.chunks_encoded,
    );
    shared.write(|g| {
        g.scroll_up(1);
        print(g, 23, "line 24", FG, BG);
    });
    d.pump();
    assert_eq!(d.c.w.term_row_text(view, 0).as_deref(), Some("line 1"));
    assert_eq!(d.c.w.term_row_text(view, 23).as_deref(), Some("line 24"));
    assert_eq!(d.c.w.term_stats.rows_filled - filled, 1, "one row filled");
    assert_eq!(d.c.w.term_stats.rows_moved - moved, 23, "the others moved");
    assert_eq!(
        d.c.w.stats.chunks_encoded - encoded,
        1,
        "one row encoded: the moved rows keep their chunks"
    );
    assert_eq!(d.c.w.term_row_node(view, 23), Some(row0));
}

#[test]
fn a_flood_is_read_once_however_much_was_written() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 120, 40);
    let view = view.get();
    let reads = d.c.w.term_stats.reads;
    let filled = d.c.w.term_stats.rows_filled;
    shared.write(|g| {
        for i in 0..10_000u32 {
            g.scroll_up(1);
            print(g, 39, &format!("output line {i}"), FG, BG);
        }
    });
    d.pump();
    assert_eq!(d.c.w.term_stats.reads - reads, 1, "one read");
    assert!(
        d.c.w.term_stats.rows_filled - filled <= 40,
        "at most the visible rows are filled"
    );
    assert_eq!(
        d.c.w.term_row_text(view, 39).as_deref(),
        Some("output line 9999")
    );
    assert_eq!(
        d.c.w.term_row_text(view, 0).as_deref(),
        Some("output line 9960")
    );
}

#[test]
fn wide_characters_take_two_cells() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 20, 2);
    let view = view.get();
    shared.write(|g| {
        g.set(
            0,
            0,
            Cell {
                ch: '日',
                fg: FG,
                bg: BG,
                flags: cell_flags::WIDE,
            },
        );
        g.set(
            0,
            1,
            Cell {
                ch: ' ',
                fg: FG,
                bg: BG,
                flags: cell_flags::SPACER,
            },
        );
        g.set(
            0,
            2,
            Cell {
                ch: 'x',
                fg: RED,
                bg: BG,
                flags: 0,
            },
        );
    });
    d.pump();
    assert_eq!(d.c.w.term_row_text(view, 0).as_deref(), Some("日x"));
    let cw = d.c.w.text.cell_width(0, 14.0);
    let x = d
        .prims(1)
        .iter()
        .filter(|(p, _)| p.kind_bits() == Kind::Glyph as u32 && p.colour == RED)
        .map(|(p, _)| p.a[0])
        .next()
        .unwrap();
    let row_x = 0.0;
    assert!(
        (x - row_x - 2.0 * cw).abs() < cw * 0.5,
        "x at column 2: {x} (cell {cw})"
    );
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
    assert_eq!(
        d.c.w.term_row_text(view, 3).as_deref(),
        Some("while hidden")
    );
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
    let (filled, moved, encoded) = (
        d.c.w.term_stats.rows_filled,
        d.c.w.term_stats.rows_moved,
        d.c.w.stats.chunks_encoded,
    );
    own.scroll_up(2);
    print(&mut own, 4, "row 6", FG, BG);
    print(&mut own, 5, "row 7", FG, BG);
    shared.publish(&mut own);
    d.pump();
    let rows: Vec<String> = (0..6)
        .map(|r| d.c.w.term_row_text(view, r).unwrap().to_string())
        .collect();
    assert_eq!(
        rows,
        vec!["row 2", "row 3", "row 4", "row 5", "row 6", "row 7"]
    );
    assert_eq!(
        d.c.w.term_stats.rows_filled - filled,
        2,
        "the two new rows copied"
    );
    assert_eq!(d.c.w.term_stats.rows_moved - moved, 4, "the others moved");
    assert_eq!(
        d.c.w.stats.chunks_encoded - encoded,
        3,
        "two rows encoded, and the glyph list"
    );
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
    assert_eq!(
        d.c.w.term_stats.reads,
        reads + 1,
        "one take when shown again"
    );
    assert_eq!(d.c.w.term_row_text(view, 1).as_deref(), Some("write 49"));
}

/// An idle terminal costs nothing: no take is due and no time is asked for.
#[test]
fn an_idle_terminal_does_no_work() {
    let mut d = double();
    let (shared, _view) = terminal(&mut d, 80, 24);
    shared.write(|g| print(g, 0, "$ ", FG, BG));
    d.pump();
    let (reads, turns) = (d.c.w.term_stats.reads, d.c.turn);
    assert!(!d.c.has_work(), "no work waits");
    for _ in 0..10 {
        d.pump();
    }
    assert_eq!(
        d.c.w.term_stats.reads, reads,
        "no take without a publication"
    );
    assert!(
        d.c.turn - turns <= 10,
        "a pump with nothing to do is one empty turn"
    );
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
    assert_eq!(
        d.c.w.term_stats.reads,
        reads + 1,
        "one take for twenty publications"
    );
    assert_eq!(
        d.stats.frames_answered,
        answered + 1,
        "one frame asked for and answered"
    );
    assert_eq!(d.c.w.term_row_text(view, 1).as_deref(), Some("then 19"));
    d.demand(1, Lod::Summary);
    d.pump();
    shared.write(|g| print(g, 2, "while away", FG, BG));
    d.pump();
    assert_eq!(
        d.c.w.term_stats.reads,
        reads + 1,
        "nothing taken below Live"
    );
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
        d.w().add_item(
            item,
            "Terminal",
            Rc::new(move |w: &mut World, _, root| {
                let style = TextStyle {
                    face: 0,
                    size: 14.0,
                    line_height: 1.3,
                    colour: FG,
                };
                let v = w.terminal(
                    root,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0)),
                    Visual {
                        fill: BG,
                        ..Visual::NONE
                    },
                    s2.clone(),
                    style,
                );
                v2.borrow_mut().push(v);
            }),
        );
        d.place(item, [0.0, item as f32 * 200.0], [400.0, 150.0], Lod::Live);
    }
    d.pump();
    shared.write(|g| print(g, 2, "both see this", FG, BG));
    d.pump();
    for &v in views.borrow().iter() {
        assert_eq!(d.c.w.term_row_text(v, 2).as_deref(), Some("both see this"));
    }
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
    let cursor_rects = |d: &StageDouble| {
        d.prims(1)
            .iter()
            .filter(|(p, _)| {
                p.kind_bits() == Kind::Rect as u32 && (p.a[2] - cw).abs() < 0.01 && p.colour != BG
            })
            .count()
    };
    assert_eq!(cursor_rects(&d), 1, "one block");
    shared.write(|g| {
        g.scroll_up(1);
        print(g, 2, "def", FG, BG);
    });
    d.pump();
    assert_eq!(cursor_rects(&d), 1, "still one block, on the bottom row");
    let node = d.c.w.term_row_node(view, 2).unwrap();
    let slot = d.c.w.rows.inner[node as usize];
    let on_bottom = d.prims(1).iter().any(|(p, _)| {
        p.kind_bits() == Kind::Rect as u32
            && (p.a[2] - cw).abs() < 0.01
            && p.colour != BG
            && p.node == slot
    });
    assert!(on_bottom, "the block is drawn by the bottom row's node");
}

/// A screen that came in whole (a flood scrolled past it) moves no row: each row stays where it
/// is and draws what is now there.
#[test]
fn a_screen_that_came_in_whole_moves_no_row() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 30, 5);
    let view = view.get();
    let nodes: Vec<_> = (0..5)
        .map(|r| d.c.w.term_row_node(view, r).unwrap())
        .collect();
    let moved = d.c.w.term_stats.rows_moved;
    shared.write(|g| {
        for i in 0..7u32 {
            g.scroll_up(1);
            print(g, 4, &format!("line {i}"), FG, BG);
        }
    });
    d.pump();
    assert_eq!(d.c.w.term_stats.rows_moved, moved, "no row moved");
    let now: Vec<_> = (0..5)
        .map(|r| d.c.w.term_row_node(view, r).unwrap())
        .collect();
    assert_eq!(now, nodes, "each screen row is drawn by the same node");
    let rows: Vec<String> = (0..5)
        .map(|r| d.c.w.term_row_text(view, r).unwrap().to_string())
        .collect();
    assert_eq!(rows, vec!["line 2", "line 3", "line 4", "line 5", "line 6"]);
    for (r, &n) in nodes.iter().enumerate() {
        let slot = d.c.w.rows.inner[n as usize];
        let ys: Vec<f32> = d
            .prims(1)
            .iter()
            .filter(|(p, _)| p.node == slot && p.kind_bits() == Kind::Glyph as u32)
            .map(|(_, o)| o[1])
            .collect();
        assert!(!ys.is_empty(), "row {r} draws");
        let y0 = d.c.w.rows.lbox[n as usize].y;
        assert!(
            ys.iter().all(|y| (y - y0).abs() < 0.5),
            "row {r} at its own place"
        );
    }
}

/// The grid follows the view's box: after a layout that changed the cells that fit, the size is
/// reported once (the component resizes the emulator and tells the program).
#[test]
fn the_grid_follows_the_views_box() {
    let mut d = double();
    let shared = TermShared::new(Grid::new(80, 24, Cell::blank(FG, BG)));
    let sizes: Rc<std::cell::RefCell<Vec<(u16, u16)>>> = Rc::default();
    let s2 = sizes.clone();
    d.w().add_item(
        1,
        "Terminal",
        Rc::new(move |w: &mut World, _, root| {
            let style = TextStyle {
                face: 0,
                size: 14.0,
                line_height: 1.3,
                colour: FG,
            };
            let v = w.terminal(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(4.0),
                Visual {
                    fill: BG,
                    ..Visual::NONE
                },
                shared.clone(),
                style,
            );
            let s3 = s2.clone();
            w.terminal_on_size(v, Rc::new(move |c, r| s3.borrow_mut().push((c, r))));
        }),
    );
    d.place(1, [0.0, 0.0], [1100.0, 700.0], Lod::Live);
    d.pump();
    let cw = d.c.w.text.cell_width(0, 14.0);
    let lh = (14.0f32 * 1.3).round();
    let fit = |w: f32, h: f32| {
        (
            ((w - 8.0) / cw).floor() as u16,
            ((h - 8.0) / lh).floor() as u16,
        )
    };
    assert_eq!(
        *sizes.borrow(),
        vec![fit(1100.0, 700.0)],
        "the size that fits, once"
    );
    d.resize(1, [600.0, 300.0]);
    d.pump();
    assert_eq!(sizes.borrow().last().copied(), Some(fit(600.0, 300.0)));
    let n = sizes.borrow().len();
    d.resize(1, [601.0, 301.0]);
    d.pump();
    assert_eq!(
        sizes.borrow().len(),
        n,
        "the same grid is not reported again"
    );
}

/// Prints `n` lines at the bottom of a screen of `rows` rows, each scrolling the screen up.
fn flood(g: &mut Grid, rows: u16, from: u32, n: u32) {
    for i in from..from + n {
        g.scroll_up(1);
        print(g, rows - 1, &format!("line {i}"), FG, BG);
    }
}

/// Rows that leave the top of the screen go into the history; at the end no history row exists;
/// scrolling back (the Stage's) makes rows for the lines in and around the viewport; new lines
/// and a key bring the view back to the end.
#[test]
fn the_history_keeps_what_scrolled_off_and_scrolling_back_shows_it() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 80, 24);
    let view = view.get();
    shared.write(|g| flood(g, 24, 0, 100));
    d.pump();
    assert_eq!(shared.history_len(), (100, 100));
    assert_eq!(shared.history_text(1).as_deref(), Some("line 75"));
    assert_eq!(d.c.w.term_row_text(view, 23).as_deref(), Some("line 99"));
    assert!(d.c.w.terms[&view].at_end(), "at the end");
    assert_eq!(
        d.c.w.terms[&view].history_rows(),
        0,
        "no history row at the end"
    );
    let lh = d.c.w.terms[&view].line_h();
    let slot = d.c.w.rows.inner[view as usize];
    let at_end = d.scroll_offset(1, slot).expect("a Stage-owned scroller");
    assert_eq!(at_end, 100.0 * lh, "the end is the history's height");
    assert!(d.wheel([500.0, 300.0], -10.0 * lh));
    for _ in 0..4 {
        d.pump();
    }
    assert!(!d.c.w.terms[&view].at_end());
    let lines = d.c.w.term_history_rows(view);
    assert!(
        lines.contains(&99) && lines.contains(&90),
        "the lines in view have rows: {lines:?}"
    );
    assert!(
        lines.len() <= 24 * 3 + 2,
        "a viewport of overscan on each side, no more: {}",
        lines.len()
    );
    assert_eq!(
        d.c.w.term_history_row_text(view, 99).as_deref(),
        Some("line 75")
    );
    assert_eq!(
        d.c.w.term_history_row_text(view, 90).as_deref(),
        Some("line 66")
    );
    let glyphs_of = |d: &StageDouble, text: &str| -> usize {
        let _ = text;
        d.prims(1)
            .iter()
            .filter(|(p, _)| p.kind_bits() == Kind::Glyph as u32)
            .count()
    };
    assert!(glyphs_of(&d, "line 75") > 0);
    shared.write(|g| flood(g, 24, 100, 1));
    for _ in 0..3 {
        d.pump();
    }
    assert!(d.c.w.terms[&view].at_end(), "new lines bring the view back");
    assert_eq!(d.c.w.terms[&view].history_rows(), 0);
    assert_eq!(d.scroll_offset(1, slot), Some(101.0 * lh));
    assert!(d.wheel([500.0, 300.0], -5.0 * lh));
    d.pump();
    assert!(!d.c.w.terms[&view].at_end());
    d.c.w.term_follow(view);
    d.pump();
    assert!(d.c.w.terms[&view].at_end());
    assert_eq!(d.scroll_offset(1, slot), Some(101.0 * lh));
    d.c.w.term_scroll_lines(view, -10);
    d.pump();
    assert_eq!(d.scroll_offset(1, slot), Some(91.0 * lh));
}

/// The history keeps at most `HISTORY_LINES` lines; a flood at the end pays nothing for it.
#[test]
fn the_history_is_bounded_and_costs_nothing_at_the_end() {
    use lince_content::term::HISTORY_LINES;
    let mut d = double();
    let (shared, view) = terminal(&mut d, 80, 24);
    let view = view.get();
    shared.write(|g| flood(g, 24, 0, HISTORY_LINES as u32 + 500));
    d.pump();
    assert_eq!(
        shared.history_len(),
        (HISTORY_LINES, HISTORY_LINES as u64 + 500)
    );
    let encoded = d.c.w.stats.chunks_encoded;
    let filled = d.c.w.term_stats.hist_rows_filled;
    shared.write(|g| flood(g, 24, 20_000, 3_000));
    d.pump();
    assert_eq!(
        d.c.w.term_stats.hist_rows_filled, filled,
        "no history row at the end"
    );
    assert!(
        d.c.w.stats.chunks_encoded - encoded <= 24,
        "the screen's rows only"
    );
    assert_eq!(d.c.w.term_row_text(view, 23).as_deref(), Some("line 22999"));
}

/// Rows of the alternate screen (`keep_history` off) do not go into the history.
#[test]
fn rows_scrolled_while_the_history_is_off_are_not_kept() {
    let mut d = double();
    let (shared, _view) = terminal(&mut d, 40, 4);
    shared.write(|g| {
        flood(g, 4, 0, 10);
        g.keep_history = false;
        flood(g, 4, 10, 10);
        g.keep_history = true;
    });
    d.pump();
    assert_eq!(shared.history_len().0, 10);
    shared.write(|g| g.clear_history());
    d.pump();
    assert_eq!(shared.history_len().0, 0);
}

/// A character with a mark on it is one cell naming a cluster, spelled out in the row's text and
/// drawn from glyphs shaped once for every cell that shows it.
#[test]
fn a_cluster_is_shaped_once_and_drawn_in_its_cell() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 60, 4);
    let view = view.get();
    shared.write(|g| {
        let e = g.cluster("e\u{301}").expect("a cluster");
        assert_eq!(g.cluster("e\u{301}"), Some(e), "one number per text");
        g.set(
            0,
            0,
            Cell {
                ch: 'x',
                fg: RED,
                bg: BG,
                flags: 0,
            },
        );
        g.set(
            0,
            1,
            Cell {
                ch: e,
                fg: RED,
                bg: BG,
                flags: cell_flags::CLUSTER,
            },
        );
        g.set(
            0,
            2,
            Cell {
                ch: 'y',
                fg: RED,
                bg: BG,
                flags: 0,
            },
        );
        g.cursor_visible = false;
    });
    d.pump();
    assert_eq!(d.c.w.term_row_text(view, 0).as_deref(), Some("xe\u{301}y"));
    let red = d
        .prims(1)
        .iter()
        .filter(|(p, _)| p.kind_bits() == Kind::Glyph as u32 && p.colour == RED)
        .count();
    assert!(red >= 3, "x, the cluster's glyphs and y: {red}");
    let misses = d.c.w.text.stats.word_misses;
    shared.write(|g| {
        let e = g.cluster("e\u{301}").expect("a cluster");
        for c in 0..50 {
            g.set(
                1,
                c,
                Cell {
                    ch: e,
                    fg: BLUE,
                    bg: BG,
                    flags: cell_flags::CLUSTER,
                },
            );
        }
    });
    d.pump();
    assert_eq!(d.c.w.text.stats.word_misses, misses, "shaped once");
    let blue = d
        .prims(1)
        .iter()
        .filter(|(p, _)| p.kind_bits() == Kind::Glyph as u32 && p.colour == BLUE)
        .count();
    assert!(blue >= 50, "{blue}");
}

/// The glyphs a terminal draws are listed once, by one chunk after its rows, not by every row
/// (C-95): a character met for the first time is listed in the transaction that draws it, and
/// nothing is listed again while nothing new comes.
#[test]
fn a_terminal_lists_its_glyphs_once() {
    let mut d = double();
    let (shared, _view) = terminal(&mut d, 80, 24);
    let lists = |d: &StageDouble| -> Vec<usize> {
        d.glyph_lists
            .iter()
            .filter(|(i, _)| *i == 1)
            .map(|(_, g)| g.iter().map(|(_, s)| s.len()).sum())
            .collect()
    };
    d.keep_txns = true;
    shared.write(|g| {
        print(g, 0, "abcabc", FG, BG);
        print(g, 1, "cab", FG, BG);
    });
    d.pump();
    assert_eq!(
        lists(&d),
        vec![3],
        "one chunk lists a, b and c; the rows list none"
    );
    d.glyph_lists.clear();
    shared.write(|g| print(g, 2, "abcd", FG, BG));
    d.pump();
    assert_eq!(
        lists(&d),
        vec![4],
        "d is listed in the transaction that first draws it"
    );
    d.glyph_lists.clear();
    shared.write(|g| print(g, 3, "dcba", FG, BG));
    d.pump();
    assert_eq!(
        lists(&d),
        Vec::<usize>::new(),
        "nothing new, nothing listed again"
    );
    assert_eq!(d.c.w.term_row_text(_view.get(), 3).as_deref(), Some("dcba"));
}

/// A take copies only the cells that draw (the row's measure), and a row that became shorter
/// leaves no stale cells drawn.
#[test]
fn a_shorter_row_leaves_nothing_behind() {
    let mut d = double();
    let (shared, view) = terminal(&mut d, 80, 24);
    let view = view.get();
    shared.write(|g| print(g, 0, "a long line of text that runs on", RED, BG));
    d.pump();
    shared.write(|g| {
        g.clear(0, 0..80);
        print(g, 0, "short", RED, BG);
    });
    d.pump();
    assert_eq!(d.c.w.term_row_text(view, 0).as_deref(), Some("short"));
    let red = d
        .prims(1)
        .iter()
        .filter(|(p, _)| p.kind_bits() == Kind::Glyph as u32 && p.colour == RED)
        .count();
    assert_eq!(red, 5, "only the five glyphs of the short line");
    shared.write(|g| print(g, 0, "shorter than before, then longer", RED, BG));
    d.pump();
    assert_eq!(
        d.c.w.term_row_text(view, 0).as_deref(),
        Some("shorter than before, then longer")
    );
}
