//! The terminal's cost on the Content thread (`05b` §8), with no emulator crate: a feeder thread
//! plays the emulator — it writes a screen of its own as a program printing would (coloured
//! lines that scroll the screen) and publishes after each piece once Content took the last —
//! and the stage double answers frames at 60 Hz. Content's time per take, split into the take
//! and layout, and encoding and publication; rows copied per take; the history at the end costs
//! nothing. Also one line at a time, and an idle screen.
//!
//! `cargo run -p lince-content --profile fast --features measure --example terminal [flood|line|idle|encode]`

use lince_content::content::Content;
use lince_content::harness::{StageDouble, headless_content};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::term::{Cell, Grid, TermShared};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::gpu::BLOCK_PRIMS;
use lince_wire::{BlockGrant, BlockMemory, FontDb, Lod, MappedError, PlainBlock, Prim};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const MONO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf"
));
const FG: u32 = rgba(220, 222, 228, 255);
const BG: u32 = rgba(24, 26, 32, 255);
const GREEN: u32 = rgba(80, 160, 60, 255);
const COLS: u16 = 213;
const ROWS: u16 = 60;

fn spread(mut v: Vec<f64>) -> (f64, f64, f64) {
    if v.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |q: f64| v[((v.len() as f64 - 1.0) * q).round() as usize];
    (at(0.5), at(0.95), *v.last().unwrap())
}

/// Arena memory written as the GPU Stage writes its mapping: one copy per chunk. The double's
/// `PlainBlock` stores word by word, for readers on other threads (`LINCE_TERM_COPY=1` picks
/// this one).
struct CopyBlock(Mutex<Box<[Prim]>>);

impl BlockMemory for CopyBlock {
    fn capacity(&self) -> u32 {
        BLOCK_PRIMS
    }

    fn write(&self, first: u32, prims: &[Prim]) -> Result<(), MappedError> {
        let mut b = self.0.lock().map_err(|_| MappedError::Unmapped)?;
        let at = first as usize;
        b.get_mut(at..at + prims.len())
            .ok_or(MappedError::OutOfBounds)?
            .copy_from_slice(prims);
        Ok(())
    }
}

/// Content over a [`CopyBlock`], with the double's other tables.
fn copy_content(fonts: Arc<FontDb>) -> (Content, Arc<PlainBlock>) {
    let (_, styles) = lince_wire::PlainTable::new::<lince_wire::Style>(4096);
    let (_, styles) = styles.split_at(lince_wire::slots::STAGE_STYLES);
    let (_, font_insts) = lince_wire::PlainTable::new::<lince_wire::FontInstGpu>(256);
    let (_, glyph_info) = lince_wire::PlainTable::new::<lince_wire::GlyphInfo>(16_384);
    let block = BlockGrant::new(Arc::new(CopyBlock(Mutex::new(
        vec![
            Prim {
                a: [0.0; 4],
                colour: 0,
                style: 0,
                node: 0,
                clip: 0
            };
            BLOCK_PRIMS as usize
        ]
        .into_boxed_slice(),
    ))));
    let grants = lince_wire::ContentGrants {
        block_index: 0,
        block,
        styles,
        font_insts,
        glyph_info,
    };
    let mut c = Content::new(grants, fonts).unwrap();
    c.sched.promote_dwell_ns = 0;
    (c, PlainBlock::new(16).0)
}

/// A 213 × 60 terminal on the double, frames answered at most once per 60 Hz vblank.
fn setup() -> (StageDouble, Arc<TermShared>) {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(MONO.to_vec()), 0).unwrap());
    let db = Arc::new(db);
    let (c, block) = if std::env::var("LINCE_TERM_COPY").is_ok_and(|v| v == "1") {
        copy_content(db)
    } else {
        headless_content(db).unwrap()
    };
    let mut d = StageDouble::new(c, block, [1920.0, 1200.0]);
    d.vblank_ns = 16_666_667;
    let shared = TermShared::new(Grid::new(COLS, ROWS, Cell::blank(FG, BG)));
    let s2 = shared.clone();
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
            w.terminal(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(4.0),
                Visual {
                    fill: BG,
                    ..Visual::NONE
                },
                s2.clone(),
                style,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [1810.0, 1100.0], Lod::Live);
    d.pump();
    (d, shared)
}

/// Prints line `i` at the bottom, the screen scrolling up: a green number, then text (about 60
/// characters; with `LINCE_TERM_WIDE=1`, text across the whole row, 213 cells).
fn print_line(g: &mut Grid, i: u64) {
    g.scroll_up(1);
    let r = g.rows() - 1;
    let mut text = format!(
        "line {i}: the quick brown fox jumps over the lazy dog {}",
        i * 7919 % 100_003
    );
    if wide() {
        while text.len() < COLS as usize {
            text.push_str(" the quick brown fox jumps over the lazy dog");
        }
    }
    let row = g.row_mut(r);
    for (k, ch) in text.chars().enumerate().take(row.len()) {
        row[k] = Cell {
            ch,
            fg: if k < 4 { GREEN } else { FG },
            bg: BG,
            flags: 0,
        };
    }
    g.cursor = (r, (text.len() as u16).min(COLS - 1));
}

/// Whether lines fill the whole row (`LINCE_TERM_WIDE=1`).
fn wide() -> bool {
    static WIDE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WIDE.get_or_init(|| std::env::var("LINCE_TERM_WIDE").is_ok_and(|v| v == "1"))
}

fn flood() -> String {
    let (mut d, shared) = setup();
    let stop = Arc::new(AtomicBool::new(false));
    let (s2, sh) = (stop.clone(), shared.clone());
    let feeder = std::thread::spawn(move || {
        let mut g = Grid::new(COLS, ROWS, Cell::blank(FG, BG));
        let mut i = 0u64;
        while !s2.load(Ordering::Relaxed) {
            for _ in 0..220 {
                print_line(&mut g, i);
                i += 1;
            }
            if sh.taken() {
                sh.publish(&mut g);
            }
        }
        sh.publish(&mut g);
        i
    });
    let (r0, f0) = (d.c.w.term_stats.reads, d.c.w.term_stats.rows_filled);
    let secs: f64 = std::env::var("LINCE_TERM_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let t_end = std::time::Instant::now() + std::time::Duration::from_secs_f64(secs);
    let (mut per, mut take_layout, mut encode) = (Vec::new(), Vec::new(), Vec::new());
    while std::time::Instant::now() < t_end {
        let reads = d.c.w.term_stats.reads;
        let n = d.c.records.len();
        let c0 = d.content_ns;
        d.pump();
        if d.c.w.term_stats.reads > reads {
            per.push((d.content_ns - c0) as f64 / 1e3);
            if let Some(r) = d.c.records[n.min(d.c.records.len())..]
                .iter()
                .max_by_key(|r| r.t_publish - r.t_layout)
            {
                take_layout.push((r.t_layout - r.t_flush) as f64 / 1e3);
                encode.push((r.t_publish - r.t_layout) as f64 / 1e3);
            }
        }
        std::thread::sleep(std::time::Duration::from_micros(500));
    }
    stop.store(true, Ordering::Relaxed);
    let lines = feeder.join().unwrap_or(0);
    let reads = d.c.w.term_stats.reads - r0;
    let filled = (d.c.w.term_stats.rows_filled - f0) as f64 / reads.max(1) as f64;
    let (m, p95, max) = spread(per);
    let (tl, _, _) = spread(take_layout);
    let (en, en95, _) = spread(encode);
    let hist = shared.history_len();
    format!(
        "terminal {COLS} × {ROWS}, a program printing {lines} lines in {secs} s: {reads} takes, median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs of Content time per take (take and layout median {tl:.1} µs; encoding and publication median {en:.1} µs, p95 {en95:.1} µs); {filled:.1} rows copied per take; history {} lines kept of {}, history rows made {}",
        hist.0, hist.1, d.c.w.term_stats.hist_rows_filled
    )
}

/// Full screens taken back to back, with no pacing and no feeder thread: each round prints a
/// screen of new lines, publishes it, and Content takes and encodes all 60 rows. For profiling the
/// encoding (`perf record`), for `LINCE_TERM_SECS` seconds (default 3).
fn encode() -> String {
    let secs: f64 = std::env::var("LINCE_TERM_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3.0);
    let (mut d, shared) = setup();
    d.vblank_ns = 0;
    let mut g = Grid::new(COLS, ROWS, Cell::blank(FG, BG));
    let mut i = 0u64;
    let (r0, f0) = (d.c.w.term_stats.reads, d.c.w.term_stats.rows_filled);
    let t_end = std::time::Instant::now() + std::time::Duration::from_secs_f64(secs);
    let (mut per, mut take_layout, mut enc) = (Vec::new(), Vec::new(), Vec::new());
    while std::time::Instant::now() < t_end {
        for _ in 0..ROWS {
            print_line(&mut g, i);
            i += 1;
        }
        shared.publish(&mut g);
        let reads = d.c.w.term_stats.reads;
        let n = d.c.records.len();
        let c0 = d.content_ns;
        d.pump();
        if d.c.w.term_stats.reads > reads {
            per.push((d.content_ns - c0) as f64 / 1e3);
            if let Some(r) = d.c.records[n.min(d.c.records.len())..]
                .iter()
                .max_by_key(|r| r.t_publish - r.t_layout)
            {
                take_layout.push((r.t_layout - r.t_flush) as f64 / 1e3);
                enc.push((r.t_publish - r.t_layout) as f64 / 1e3);
            }
        }
    }
    let reads = d.c.w.term_stats.reads - r0;
    let filled = (d.c.w.term_stats.rows_filled - f0) as f64 / reads.max(1) as f64;
    let (m, p95, max) = spread(per);
    let (tl, _, _) = spread(take_layout);
    let (en, en95, _) = spread(enc);
    format!(
        "terminal {COLS} × {ROWS}, full screens back to back for {secs} s: {reads} takes, median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs of Content time per take (take and layout median {tl:.1} µs; encoding and publication median {en:.1} µs, p95 {en95:.1} µs); {filled:.1} rows copied per take"
    )
}

fn line() -> String {
    let (mut d, shared) = setup();
    let mut g = Grid::new(COLS, ROWS, Cell::blank(FG, BG));
    for i in 0..60 {
        print_line(&mut g, i);
    }
    shared.publish(&mut g);
    d.vblank_ns = 0;
    d.pump();
    let mut per = Vec::new();
    let (f0, m0, r0) = (
        d.c.w.term_stats.rows_filled,
        d.c.w.term_stats.rows_moved,
        d.c.w.term_stats.reads,
    );
    for i in 60..360 {
        print_line(&mut g, i);
        shared.publish(&mut g);
        let reads = d.c.w.term_stats.reads;
        let c0 = d.content_ns;
        d.pump();
        if d.c.w.term_stats.reads > reads {
            per.push((d.content_ns - c0) as f64 / 1e3);
        }
    }
    let takes = (d.c.w.term_stats.reads - r0).max(1) as f64;
    let (m, p95, max) = spread(per);
    format!(
        "terminal {COLS} × {ROWS}, one line printed at a time: median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs of Content time per take; {:.1} rows copied and {:.1} moved per take",
        (d.c.w.term_stats.rows_filled - f0) as f64 / takes,
        (d.c.w.term_stats.rows_moved - m0) as f64 / takes
    )
}

fn idle() -> String {
    let (mut d, shared) = setup();
    let mut g = Grid::new(COLS, ROWS, Cell::blank(FG, BG));
    print_line(&mut g, 0);
    shared.publish(&mut g);
    std::thread::sleep(std::time::Duration::from_millis(20));
    d.pump();
    let (g1, r1, c1) = (
        shared.generation(),
        d.c.w.term_stats.reads,
        d.c.w.stats.chunks_encoded,
    );
    let t_end = std::time::Instant::now() + std::time::Duration::from_secs(1);
    let mut busy = 0usize;
    while std::time::Instant::now() < t_end {
        busy += d.c.has_work() as usize;
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    d.pump();
    format!(
        "terminal idle for a second: {} publications, {} takes, {} chunks encoded, Content had work at {busy} of ~1,000 checks",
        shared.generation() - g1,
        d.c.w.term_stats.reads - r1,
        d.c.w.stats.chunks_encoded - c1
    )
}

fn main() {
    let want: Vec<String> = std::env::args().skip(1).collect();
    let run = |name: &str| want.is_empty() || want.iter().any(|w| name.contains(w.as_str()));
    if run("flood") {
        println!("{}", flood());
    }
    if run("line") {
        println!("{}", line());
    }
    if run("idle") {
        println!("{}", idle());
    }
    if want.iter().any(|w| w == "encode") {
        println!("{}", encode());
    }
}
