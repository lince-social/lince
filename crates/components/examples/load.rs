//! Content's cost under heavy, varied load (the owner's priority: interface speed). No GPU;
//! Content's time only (the stage double's work is excluded); a counting allocator for memory.
//!
//! 1. A 20,000-row list scrolled by the wheel: Content time per scroll event, rows built and
//!    rebound, computations per event.
//! 2. A long document: 5,000 paragraphs of varied length in a measured list, read upward by the
//!    wheel (rows measured as they come, anchoring corrections).
//! 3. Typing in a field while 1,000 cards are live: Content time and computations per keystroke.
//! 4. A relation view of 1,000 cards on a zoom sweep (0.2 → 1.2 → 0.2): Content time per step,
//!    items built and released.
//! 5. Memory per live card: bytes held per template card once built.
//! 6. The code editor on a 400,000-line file: Content time per keystroke, per line break, per
//!    one-line scroll and for a jump; lines read per keystroke; the syntax worker's share.
//! 7. A terminal flooded by a program for a second: takes, Content time per take, rows copied;
//!    the same terminal idle (publications, takes, work); one line printed at a time (a one-line
//!    scroll).
//! 8. A composition hearing "Date selected" and driving another: Content time per event; the
//!    documents' check; memory per instance.
//!
//! `cargo run -p lince-components --profile fast --features measure --example load`

use lince_components::card::{CardDef, Property};
use lince_components::protein::{ProteinDef, View};
use lince_components::{Components, Kind};
use lince_content::bus::{Body, Envelope, FieldCatalogue, Patch, Row, Snapshot, SubDemand, Value};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::text::face_from_bytes;
use lince_content::vocab::Lod;
use lince_content::world::{FieldBinding, World};
use smallvec::smallvec;
use std::alloc::{GlobalAlloc, Layout, System};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};

/// Bytes held by the process's heap, for memory per card.
struct Counting;
static HELD: AtomicIsize = AtomicIsize::new(0);
// SAFETY: every call is forwarded to the system allocator unchanged; only a counter is kept.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        HELD.fetch_add(l.size() as isize, Ordering::Relaxed);
        // SAFETY: forwarded to the system allocator with the same layout.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        HELD.fetch_sub(l.size() as isize, Ordering::Relaxed);
        // SAFETY: `p` came from `alloc` with this layout.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        HELD.fetch_add(n as isize - l.size() as isize, Ordering::Relaxed);
        // SAFETY: forwarded with the layout `p` was allocated with.
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));
const MONO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf"
));

fn double(output: [f32; 2]) -> StageDouble {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, output);
    d.w().schema = FieldCatalogue::new(&[
        ("head", 1),
        ("body", 2),
        ("quantity", 3),
        ("kind", 4),
        ("slug", 5),
        ("links", 16),
    ]);
    d
}

fn ink(size: f32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: 1.3,
        colour: rgba(20, 22, 28, 255),
    }
}

/// Median, 95th percentile and maximum, in µs.
fn spread(mut v: Vec<f64>) -> (f64, f64, f64) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |q: f64| v[((v.len() as f64 - 1.0) * q).round() as usize];
    (at(0.5), at(0.95), *v.last().unwrap())
}

/// Content time of one input, µs, and the computations it ran.
fn timed(d: &mut StageDouble, f: impl FnOnce(&mut StageDouble)) -> (f64, u64) {
    let c0 = d.content_ns;
    let r0 = d.c.w.rt.stats.runs;
    f(d);
    d.pump();
    ((d.content_ns - c0) as f64 / 1e3, d.c.w.rt.stats.runs - r0)
}

fn list_scroll() -> String {
    let mut d = double([1280.0, 800.0]);
    d.w().add_item(
        1,
        "Files",
        Rc::new(|w: &mut World, _, root| {
            let build: RowBuilder = Rc::new(|w: &mut World, list: NodeIdx, index| {
                let row = w.owner_node(
                    list,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(24.0))
                        .gap(8.0)
                        .pad(4.0),
                    Visual::NONE,
                );
                w.bound_label(row, LayoutStyle::default(), ink(13.0), move |w| {
                    format!("file_{:05}.txt", w.get(index)).into()
                });
                w.bound_label(row, LayoutStyle::default(), ink(11.0), move |w| {
                    format!("{} KB", w.get(index) * 7 % 997).into()
                });
                row
            });
            w.list(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                Visual {
                    fill: rgba(250, 250, 252, 255),
                    ..Visual::NONE
                },
                ListDef {
                    count: 20_000,
                    row_h: 24.0,
                    estimate: None,
                },
                build,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 720.0], Lod::Live);
    d.pump();
    let mut t = Vec::new();
    let mut runs = Vec::new();
    for _ in 0..400 {
        let (us, r) = timed(&mut d, |d| {
            d.wheel([200.0, 300.0], 240.0);
        });
        t.push(us);
        runs.push(r as f64);
    }
    let (m, p95, max) = spread(t);
    let (rm, _, rmax) = spread(runs);
    let l = d.c.w.lists.values().next().unwrap();
    format!(
        "20,000-row list, 400 wheel steps of 240 px: median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs of Content time per step; computations median {rm:.0}, max {rmax:.0}; {} rows exist, {} rebinds, blank frames {}",
        l.rows.len(),
        l.stats.rebound,
        d.stats.blank_frames
    )
}

fn long_document() -> String {
    let mut d = double([1280.0, 800.0]);
    d.w().add_item(
        1,
        "Document",
        Rc::new(|w: &mut World, _, root| {
            let build: RowBuilder = Rc::new(|w: &mut World, list: NodeIdx, index| {
                let row = w.owner_node(
                    list,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fit)
                        .pad(6.0),
                    Visual::NONE,
                );
                w.bound_label(
                    row,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    ink(14.0),
                    move |w| {
                        let i = w.get(index);
                        let words = 8 + (i * 37) % 120;
                        (0..words)
                            .map(|k| if k % 11 == 0 { "paragraph" } else { "word" })
                            .collect::<Vec<_>>()
                            .join(" ")
                            .into()
                    },
                );
                row
            });
            let est = |_: u32| 60.0;
            w.list(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                Visual::NONE,
                ListDef {
                    count: 5_000,
                    row_h: 60.0,
                    estimate: Some(&est),
                },
                build,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [640.0, 720.0], Lod::Live);
    d.pump();
    let list = *d.c.w.lists.keys().next().unwrap();
    d.w().list_scroll_to(list, 4_000);
    d.pump();
    let mut t = Vec::new();
    for _ in 0..300 {
        let (us, _) = timed(&mut d, |d| {
            d.wheel([300.0, 300.0], -240.0);
        });
        t.push(us);
    }
    let (m, p95, max) = spread(t);
    let l = &d.c.w.lists[&list];
    format!(
        "5,000-paragraph document read upward, 300 steps of 240 px: median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs per step; {} anchoring corrections, blank frames {}",
        l.stats.adjusts, d.stats.blank_frames
    )
}

fn typing_with_cards() -> String {
    typing(1000, false)
}

fn typing_alone() -> String {
    typing(0, false)
}

/// The same, with a turn-end hook set (`World::on_turn_end`) that looks at an empty outbox, as
/// the Program's does: what a hook costs per key.
fn typing_with_hook() -> String {
    typing(0, true)
}

/// Typing into a field while `cards` template cards are live: the Content time per key, and
/// where a turn spends it (flush and the bus; releases and layout; publish).
fn typing(cards: u64, hook: bool) -> String {
    let mut d = double([40_000.0, 40_000.0]);
    let calls = Rc::new(std::cell::Cell::new(0u64));
    if hook {
        let outbox: Rc<std::cell::RefCell<Vec<u32>>> = Rc::default();
        let c2 = calls.clone();
        d.w().on_turn_end(Rc::new(move |_w: &mut World| {
            c2.set(c2.get() + 1);
            let _ = std::mem::take(&mut *outbox.borrow_mut());
        }));
    }
    let components = Components::install(d.w());
    let def = CardDef {
        width: 240.0,
        properties: vec![Property::text("head"), Property::text("quantity")],
        delete: false,
    };
    let tpl = lince_components::card::compile(d.w(), &def, None);
    for r in 1..=cards {
        d.w().store_patch(&Patch {
            record: r,
            rev: 1,
            field: 1,
            value: Value::Text(format!("Card {r}").into()),
        });
        d.w().store_patch(&Patch {
            record: r,
            rev: 1,
            field: 3,
            value: Value::Int(-1),
        });
        let item = r as u32 + 10;
        d.w().add_item(
            item,
            "Card",
            Rc::new(move |w: &mut World, _, root| {
                w.instantiate(tpl, root, r);
            }),
        );
        d.place(
            item,
            [(r % 40) as f32 * 260.0, (r / 40) as f32 * 120.0],
            [240.0, 110.0],
            Lod::Live,
        );
    }
    let _ = components;
    d.w().store_patch(&Patch {
        record: 5000,
        rev: 1,
        field: 1,
        value: Value::Text("".into()),
    });
    d.w().add_item(
        1,
        "Form",
        Rc::new(|w: &mut World, _, root| {
            let f = w.field(
                root,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                Visual {
                    fill: rgba(255, 255, 255, 255),
                    ..Visual::NONE
                },
                ink(14.0),
                FieldBinding::Cell {
                    record: 5000,
                    field: 1,
                },
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Note".into()),
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 40.0], Lod::Live);
    d.pump();
    let live = d.c.w.items.values().filter(|i| i.is_live()).count();
    d.attach();
    d.click(Role::TextInput, "Note").unwrap();
    let mut t = Vec::new();
    let mut runs = Vec::new();
    let mut phases = [Vec::new(), Vec::new(), Vec::new()];
    for ch in "the quick brown fox jumps over the lazy dog "
        .repeat(5)
        .chars()
    {
        let r0 = d.c.records.len();
        let (us, r) = timed(&mut d, |d| d.type_keys(&ch.to_string()));
        t.push(us);
        runs.push(r as f64);
        let mut ph = [0.0f64; 3];
        for rec in &d.c.records[r0.min(d.c.records.len())..] {
            ph[0] += rec.t_flush.saturating_sub(rec.t_handlers) as f64 / 1e3;
            ph[1] += rec.t_layout.saturating_sub(rec.t_flush) as f64 / 1e3;
            ph[2] += rec.t_publish.saturating_sub(rec.t_layout) as f64 / 1e3;
        }
        for k in 0..3 {
            phases[k].push(ph[k]);
        }
    }
    let (m, p95, max) = spread(t);
    let (rm, _, rmax) = spread(runs);
    let [f, l, p] = phases.map(|v| spread(v).0);
    let hooked = if hook {
        format!(
            "; a turn-end hook set, run {} times for {} keys",
            calls.get(),
            "the quick brown fox jumps over the lazy dog ".len() * 5
        )
    } else {
        String::new()
    };
    format!(
        "typing in a field while {live} items are live: median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs per key (turn medians: flush {f:.1}, releases and layout {l:.1}, publish {p:.1}); computations per key median {rm:.0}, max {rmax:.0}{hooked}"
    )
}

fn zoom_sweep() -> String {
    let mut d = double([1920.0, 1080.0]);
    let components = Components::install(d.w());
    let mut def = ProteinDef::new("Relations", "graph", 7);
    def.view = View::Cards;
    def.columns = 25;
    def.card = CardDef {
        width: 240.0,
        properties: vec![Property::text("head"), Property::text("quantity")],
        delete: false,
    };
    d.w()
        .add_item(1, "Relations", components.builder(Kind::ProteinArea(def)));
    d.place(1, [0.0, 0.0], [600.0, 60.0], Lod::Live);
    d.pump();
    let rows: Vec<Row> = (1..=1000u64)
        .map(|r| Row {
            key: r,
            record: r,
            rev: 1,
            values: smallvec![
                (1, Value::Text(format!("Node {r}").into())),
                (3, Value::Int(-1))
            ],
        })
        .collect();
    let keys: Vec<u64> = (1..=1000).collect();
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: 7,
            rev: 1,
            total: 1000,
            keys: Arc::from(keys),
            window: 0..1000,
            rows: Arc::from(rows),
        })),
    });
    d.zoom = 0.2;
    d.pump();
    let (b0, r0) = (d.c.w.stats.items_built, d.c.w.stats.items_released);
    let mut t = Vec::new();
    let steps: Vec<f32> = (0..50)
        .map(|k| 0.2 + k as f32 * 0.02)
        .chain((0..50).map(|k| 1.2 - k as f32 * 0.02))
        .collect();
    for z in steps {
        let (us, _) = timed(&mut d, |d| {
            d.zoom = z;
            d.relevel();
        });
        t.push(us);
    }
    let (m, p95, max) = spread(t);
    format!(
        "1,000 cards on a zoom sweep 0.2 → 1.2 → 0.2 in 100 steps: median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs per step; {} items built, {} released",
        d.c.w.stats.items_built - b0,
        d.c.w.stats.items_released - r0
    )
}

fn memory_per_card() -> String {
    let mut d = double([40_000.0, 40_000.0]);
    let def = CardDef {
        width: 240.0,
        properties: vec![Property::text("head"), Property::text("quantity")],
        delete: false,
    };
    let tpl = lince_components::card::compile(d.w(), &def, None);
    for r in 1..=1000u64 {
        d.w().store_patch(&Patch {
            record: r,
            rev: 1,
            field: 1,
            value: Value::Text(format!("Card {r}").into()),
        });
        d.w().store_patch(&Patch {
            record: r,
            rev: 1,
            field: 3,
            value: Value::Int(-1),
        });
    }
    d.pump();
    let before = HELD.load(Ordering::Relaxed);
    for r in 1..=1000u64 {
        let item = r as u32 + 10;
        d.w().add_item(
            item,
            "Card",
            Rc::new(move |w: &mut World, _, root| {
                w.instantiate(tpl, root, r);
            }),
        );
        d.place(
            item,
            [(r % 40) as f32 * 260.0, (r / 40) as f32 * 120.0],
            [240.0, 110.0],
            Lod::Live,
        );
    }
    d.pump();
    let after = HELD.load(Ordering::Relaxed);
    let nodes = d.c.w.rt.live().signals;
    format!(
        "memory per live card: {:.1} KB held per card once built (1,000 cards, rows, text layouts, chunks; {} live signals in all)",
        (after - before) as f64 / 1000.0 / 1024.0,
        nodes
    )
}

/// Pumps until the jobs started have landed (they run on workers here), at most 2 s.
fn settle(d: &mut StageDouble) {
    for _ in 0..2000 {
        d.pump();
        if d.c.w.jobs.in_flight() == 0 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn editor_typing() -> String {
    use lince_components::editor::{Doc, LexCache, Syntax, editor};
    use lince_content::text::keys::keysym;
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    db.push(face_from_bytes(Arc::new(MONO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1280.0, 800.0]);
    d.c.w.jobs.start_workers(&lince_wire::Wake::parked());
    let mut text = String::with_capacity(400_000 * 40);
    for i in 0..400_000u32 {
        text.push_str(&format!("fn line_{i}() {{ let x = {i}; }}\n"));
    }
    let doc = Doc::new(&text, Syntax::Rust, 4);
    d.w().add_item(1, "Editor", editor(doc.clone(), 1, 14.0));
    d.place(1, [0.0, 0.0], [800.0, 600.0], Lod::Live);
    settle(&mut d);
    let view = *d.c.w.code_views.keys().next().expect("a code view");
    let cw = d.c.w.text.cell_width(1, 14.0);
    d.click_at([4.0 + 3.0 * cw, 4.0 + 5.0 * 20.0 + 10.0]);
    settle(&mut d);
    let (mut keys, mut reads) = (Vec::new(), Vec::new());
    for ch in "let value = compute(42); ".repeat(4).chars() {
        let r0 = d.c.w.code_stats.lines_read;
        let (us, _) = timed(&mut d, |d| d.type_keys(&ch.to_string()));
        keys.push(us);
        reads.push((d.c.w.code_stats.lines_read - r0) as f64);
        settle(&mut d);
    }
    let mut breaks = Vec::new();
    for _ in 0..20 {
        let (us, _) = timed(&mut d, |d| {
            d.press_key(keysym::RETURN, lince_content::vocab::Mods(0))
        });
        breaks.push(us);
        settle(&mut d);
    }
    let mut scrolls = Vec::new();
    for _ in 0..60 {
        let (us, _) = timed(&mut d, |d| {
            d.wheel([400.0, 300.0], 20.0);
        });
        scrolls.push(us);
    }
    let (jump, _) = timed(&mut d, |d| d.w().code_reveal(view, 250_000));
    settle(&mut d);
    let mut lexes = Vec::new();
    {
        let mut rope = doc.borrow().rope.clone();
        let mut lx = LexCache::new(Syntax::Rust);
        let _ = lx.spans(&rope, 0..80);
        for k in 0..50 {
            let at = rope.line_to_char(5) + 3 + k;
            rope.insert(at, "q");
            let t0 = std::time::Instant::now();
            lx.edit(&rope, 5, 1, 1);
            let _ = lx.spans(&rope, 0..80);
            lexes.push(t0.elapsed().as_secs_f64() * 1e6);
        }
    }
    let (km, kp, kx) = spread(keys);
    let (rm, _, rx) = spread(reads);
    let (bm, bp, _) = spread(breaks);
    let (sm, sp, _) = spread(scrolls);
    let (lm, lp, _) = spread(lexes);
    format!(
        "code editor, 400,000 lines: median {km:.1} µs, p95 {kp:.1} µs, max {kx:.1} µs per keystroke, lines read per keystroke median {rm:.0}, max {rx:.0}; a line break median {bm:.1} µs, p95 {bp:.1} µs; a one-line scroll median {sm:.1} µs, p95 {sp:.1} µs; a jump to line 250,000 {jump:.1} µs; the syntax worker per keystroke median {lm:.1} µs, p95 {lp:.1} µs (off the Content thread)"
    )
}

/// A 213 × 60 terminal on the double, its session's emulator thread running (`05b` §8).
fn terminal_double(
    name: &str,
) -> (
    StageDouble,
    Components,
    Arc<lince_components::terminal::SessionIo>,
    Arc<lince_content::term::TermShared>,
) {
    use lince_components::terminal::TerminalDef;
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    db.push(face_from_bytes(Arc::new(MONO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1200.0]);
    d.vblank_ns = 16_666_667;
    let components = Components::install(d.w());
    let def = TerminalDef {
        session: name.into(),
        cols: 213,
        rows: 60,
        face: 1,
        size: 14.0,
    };
    d.w()
        .add_item(1, "Terminal", components.builder(Kind::Terminal(def)));
    d.place(1, [0.0, 0.0], [1800.0, 1100.0], Lod::Live);
    d.pump();
    let session = components.sessions.session(name).expect("the session");
    let (io, shared) = (session.io(), session.shared.clone());
    (d, components, io, shared)
}

/// Waits (at most 2 s) until the emulator has published past `seen`.
fn published_past(shared: &lince_content::term::TermShared, seen: u64) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while shared.generation() <= seen {
        if std::time::Instant::now() > deadline {
            return false;
        }
        std::thread::yield_now();
    }
    true
}

/// A program printing as fast as it can into a 213 × 60 terminal for a second (`05b` §8): Content
/// takes once per frame the Stage answers (the double's display: 60 Hz), whatever the emulator
/// parses.
fn terminal_flood() -> String {
    let (mut d, _components, feeder, _shared) = terminal_double("flood");
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let s2 = stop.clone();
    let writer = std::thread::spawn(move || {
        let mut sent = 0usize;
        let mut i = 0u64;
        while !s2.load(Ordering::Relaxed) {
            let mut chunk = Vec::with_capacity(16 * 1024);
            while chunk.len() < 16 * 1024 {
                chunk.extend_from_slice(format!("\x1b[32mline {i}\x1b[0m: the quick brown fox jumps over the lazy dog {}\r\n", i * 7919 % 100_003).as_bytes());
                i += 1;
            }
            sent += chunk.len();
            if !feeder.write_output(&chunk) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_micros(100));
        }
        sent
    });
    let (r0, f0) = (d.c.w.term_stats.reads, d.c.w.term_stats.rows_filled);
    let t_end = std::time::Instant::now() + std::time::Duration::from_secs(1);
    let mut per_read = Vec::new();
    let (mut take_layout, mut encode) = (Vec::new(), Vec::new());
    while std::time::Instant::now() < t_end {
        let reads = d.c.w.term_stats.reads;
        let n = d.c.records.len();
        let (us, _) = timed(&mut d, |_| {});
        if d.c.w.term_stats.reads > reads {
            per_read.push(us);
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
    let bytes = writer.join().unwrap_or(0);
    let reads = d.c.w.term_stats.reads - r0;
    let filled = (d.c.w.term_stats.rows_filled - f0) as f64 / reads.max(1) as f64;
    let (m, p95, max) = spread(if per_read.is_empty() {
        vec![0.0]
    } else {
        per_read
    });
    let (tl, _, _) = spread(if take_layout.is_empty() {
        vec![0.0]
    } else {
        take_layout
    });
    let (en, _, _) = spread(if encode.is_empty() { vec![0.0] } else { encode });
    format!(
        "terminal 213 × 60, a program printing {:.0} MiB in a second: {reads} takes (at most one per vblank at 60 Hz), median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs of Content time per take (median take and layout {tl:.1} µs, encoding and publication {en:.1} µs), {filled:.1} rows copied per take",
        bytes as f64 / (1024.0 * 1024.0)
    )
}

/// The same terminal with a program at its prompt for a second: no publication, no take, no
/// timer (the real loop parks).
fn terminal_idle() -> String {
    let (mut d, _components, io, shared) = terminal_double("idle");
    let g0 = shared.generation();
    io.write_output(b"user@host:~$ ");
    assert!(published_past(&shared, g0), "the prompt published");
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
        "terminal idle at its prompt for a second: {} publications, {} takes, {} chunks encoded, Content had work at {busy} of ~1,000 checks",
        shared.generation() - g1,
        d.c.w.term_stats.reads - r1,
        d.c.w.stats.chunks_encoded - c1
    )
}

/// A program printing one line at a time (a one-line scroll): the new row is copied and drawn,
/// the others move. Content time per take, each line taken alone (the next line is printed after
/// the take).
fn terminal_line() -> String {
    let (mut d, _components, io, shared) = terminal_double("line");
    for i in 0..60 {
        io.write_output(
            format!(
                "\x1b[33m{i:>6}\x1b[0m the quick brown fox jumps over the lazy dog, {} \r\n",
                i * 7919
            )
            .as_bytes(),
        );
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
    d.vblank_ns = 0;
    d.pump();
    let mut per_take = Vec::new();
    let (f0, m0, r0) = (
        d.c.w.term_stats.rows_filled,
        d.c.w.term_stats.rows_moved,
        d.c.w.term_stats.reads,
    );
    for i in 60..360 {
        let g = shared.generation();
        io.write_output(
            format!(
                "\x1b[33m{i:>6}\x1b[0m the quick brown fox jumps over the lazy dog, {} \r\n",
                i * 7919
            )
            .as_bytes(),
        );
        if !published_past(&shared, g) {
            continue;
        }
        let reads = d.c.w.term_stats.reads;
        let (us, _) = timed(&mut d, |_| {});
        if d.c.w.term_stats.reads > reads {
            per_take.push(us);
        }
    }
    let takes = (d.c.w.term_stats.reads - r0).max(1) as f64;
    let filled = (d.c.w.term_stats.rows_filled - f0) as f64 / takes;
    let moved = (d.c.w.term_stats.rows_moved - m0) as f64 / takes;
    let (m, p95, max) = spread(if per_take.is_empty() {
        vec![0.0]
    } else {
        per_take
    });
    format!(
        "terminal 213 × 60, one line printed at a time: median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs of Content time per take; {filled:.1} rows copied and {moved:.1} moved per take"
    )
}

/// A Markdown body of `blocks` blocks: headings, paragraphs with inline styles, task items, code.
fn md_body(blocks: usize, seed: u64) -> String {
    let mut s = String::new();
    for i in 0..blocks as u64 {
        let k = (i + seed) % 10;
        match k {
            0 => s.push_str(&format!("## Part {i}\n\n")),
            1 | 2 => s.push_str(&format!("- [{}] task {i} for **today**\n", if i % 3 == 0 { "x" } else { " " })),
            3 => s.push_str(&format!("```\nlet v{i} = compute({i});\n```\n\n")),
            _ => s.push_str(&format!("Paragraph {i} with *emphasis*, `code` and a [link](https://example.org/{i}) about item {}.\n\n", i * 7)),
        }
    }
    s
}

/// A long Markdown body (2,000 blocks) as a measured list, read upward by the wheel: Content time
/// per step; then one block edited: what is made again.
fn markdown_document() -> String {
    use lince_content::markdown::{Block, parse};
    let mut d = double([1280.0, 800.0]);
    let src = md_body(2_000, 0);
    let t0 = std::time::Instant::now();
    let blocks: Arc<[Block]> = Arc::from(parse(&src));
    let parse_us = t0.elapsed().as_secs_f64() * 1e6;
    type Blocks = lince_content::reactive::Signal<Arc<[Block]>>;
    let sig: Rc<std::cell::Cell<Option<Blocks>>> = Rc::default();
    let s2 = sig.clone();
    let b0 = blocks.clone();
    d.w().add_item(
        1,
        "Document",
        Rc::new(move |w: &mut World, _, root| {
            let s = w.signal(b0.clone());
            s2.set(Some(s));
            let look = lince_components::card::md_look(w);
            w.markdown_list(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                Visual::NONE,
                s,
                look,
                None,
            );
        }),
    );
    let c0 = d.content_ns;
    d.place(1, [0.0, 0.0], [640.0, 720.0], Lod::Live);
    d.pump();
    let first_us = (d.content_ns - c0) as f64 / 1e3;
    let list = *d.c.w.lists.keys().next().unwrap();
    d.w().list_scroll_to(list, 1_500);
    d.pump();
    let mut t = Vec::new();
    for _ in 0..300 {
        let (us, _) = timed(&mut d, |d| {
            d.wheel([300.0, 300.0], -240.0);
        });
        t.push(us);
    }
    let (m, p95, max) = spread(t);
    let edited = src.replacen("Paragraph 1404 with", "Paragraph 1404 now with", 1);
    let t1 = std::time::Instant::now();
    let next: Arc<[Block]> = Arc::from(parse(&edited));
    let reparse_us = t1.elapsed().as_secs_f64() * 1e6;
    let mut recuts = Vec::new();
    for _ in 0..20 {
        let t2 = std::time::Instant::now();
        let again = lince_content::markdown::recut(&src, &blocks, &edited);
        recuts.push(t2.elapsed().as_secs_f64() * 1e6);
        assert_eq!(again.len(), next.len());
    }
    let (recut_us, _, _) = spread(recuts);
    let built = d.c.w.stats.nodes_built;
    let s = sig.get().unwrap();
    let (edit_us, _) = timed(&mut d, |d| d.c.w.set(s, next));
    let rows = d.c.w.lists[&list].rows.len();
    format!(
        "Markdown document of 2,000 blocks ({} KB): cut in {parse_us:.0} µs (a worker's part), shown in {first_us:.0} µs of Content time; read upward, 300 steps of 240 px: median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs per step, {rows} rows exist; one block edited: cut again in {reparse_us:.0} µs (re-cut around the edit {recut_us:.1} µs), {edit_us:.1} µs of Content time, {} nodes made again",
        src.len() / 1024,
        d.c.w.stats.nodes_built - built
    )
}

/// A long body opened (`05ai` §6: the blocks near the top in steps of at most 0.5 ms; Records'
/// RE-16 measured about 1.15 ms in one step): the blocks of a 2,000-block body, cut beforehand (a
/// worker's part), land in a view whose list is 480 px tall; every Content step is timed (a turn
/// with its events, or a deferred unit with its turn). Cold: the first view (its words shaped);
/// warm: a second view of the same body.
fn markdown_open() -> String {
    use lince_content::markdown::{Block, parse};
    type Blocks = lince_content::reactive::Signal<Arc<[Block]>>;
    let mut d = double([1280.0, 800.0]);
    let blocks: Arc<[Block]> = Arc::from(parse(&md_body(2_000, 0)));
    let mut out = Vec::new();
    for (k, name) in [(1u32, "cold"), (2, "warm")] {
        let sig: Rc<std::cell::Cell<Option<Blocks>>> = Rc::default();
        let s2 = sig.clone();
        d.w().add_item(
            k,
            "Body",
            Rc::new(move |w: &mut World, _, root| {
                let s = w.signal(Arc::<[Block]>::from([]));
                s2.set(Some(s));
                let look = lince_components::card::md_look(w);
                w.effect(move |w| {
                    if !w.get(s).is_empty() {
                        w.markdown_list(
                            root,
                            LayoutStyle::column()
                                .w(Sizing::Fill(1.0))
                                .h(Sizing::Fixed(480.0)),
                            Visual::NONE,
                            s,
                            look,
                            None,
                        );
                    }
                });
            }),
        );
        d.place(
            k,
            [(k as f32 - 1.0) * 600.0, 0.0],
            [520.0, 640.0],
            Lod::Live,
        );
        d.pump();
        let s = sig.get().unwrap();
        d.steps.clear();
        let (c0, r0) = (d.content_ns, d.c.records.len());
        d.w().set_always(s, blocks.clone());
        d.pump();
        let total = (d.content_ns - c0) as f64 / 1e3;
        let steps: Vec<f64> = d
            .steps
            .iter()
            .map(|n| *n as f64 / 1e3)
            .filter(|us| *us >= 20.0)
            .collect();
        let longest = steps.iter().copied().fold(0.0, f64::max);
        let worst =
            d.c.records
                .get(r0..)
                .unwrap_or(&[])
                .iter()
                .max_by_key(|r| r.t_publish - r.t_handlers)
                .copied()
                .unwrap_or_default();
        let part = |a: u64, b: u64| b.saturating_sub(a) as f64 / 1e3;
        let rows: usize =
            d.c.w
                .lists
                .iter()
                .filter(|(n, _)| d.c.w.rows.item[**n as usize] == k)
                .map(|(_, l)| l.rows.len())
                .sum();
        let shown: Vec<String> = steps.iter().map(|us| format!("{us:.0}")).collect();
        out.push(format!(
            "{name}: {total:.0} µs in {} steps over 20 µs [{}], the longest {longest:.0} µs; the longest turn: dependents {:.0}, layout {:.0}, encoding {:.0} µs; {rows} rows",
            steps.len(),
            shown.join(", "),
            part(worst.t_handlers, worst.t_flush),
            part(worst.t_flush, worst.t_layout),
            part(worst.t_layout, worst.t_publish),
        ));
    }
    format!(
        "A 2,000-block body opened in a 480 px list (its blocks landing): {}",
        out.join("; ")
    )
}

/// A streamed reply (`05aa`: 20–50 µs per update; Boards measured 131 µs): a message of three
/// paragraphs whose last one grows by a word at each update, its blocks cut again with
/// `markdown::recut`. Before: the growing block made again (its id changes with its text); after:
/// its row updated in place (`World::md_block_update`), a row with its own chunk
/// (`World::md_block_owned`), so neither the message's other rows nor its chunk are touched.
fn stream_reply() -> String {
    use lince_content::markdown::{Block, parse, recut};
    let mut d = double([1280.0, 800.0]);
    let mut out = Vec::new();
    for (k, in_place) in [(1u32, false), (2, true)] {
        let text = d.w().signal(String::from("First paragraph of the reply, with *some* style.\n\nA second one, a little longer than the first, about the question.\n\nThe answer"));
        d.w().add_item(
            k,
            "Message",
            Rc::new(move |w: &mut World, _, root| {
                let look = lince_components::card::md_look(w);
                let col = w.node(
                    root,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
                    Visual::NONE,
                );
                let first: Arc<[Block]> = Arc::from(parse(&w.peek(text).unwrap_or_default()));
                for b in &first[..first.len() - 1] {
                    w.md_block(col, b, &look, None);
                }
                let held: Rc<std::cell::RefCell<(String, Vec<Block>, NodeIdx)>> =
                    Rc::new(std::cell::RefCell::new((
                        String::new(),
                        first.to_vec(),
                        lince_content::rows::NIL,
                    )));
                let tail = w.node(
                    col,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.0)),
                    Visual::NONE,
                );
                if in_place {
                    let row = w.md_block_owned(tail, first.last().unwrap(), &look, None);
                    held.borrow_mut().2 = row;
                    held.borrow_mut().0 = w.peek(text).unwrap_or_default();
                    let h = held.clone();
                    w.effect(move |w| {
                        let now_src = w.get(text);
                        let (was_src, was, row) = h.borrow().clone();
                        if now_src == was_src {
                            return;
                        }
                        let now = recut(&was_src, &was, &now_src);
                        if let (Some(a), Some(b)) = (was.last(), now.last())
                            && !w.md_block_update(row, a, b, &look)
                        {
                            panic!("the growing paragraph keeps its shape");
                        }
                        *h.borrow_mut() = (now_src, now, row);
                    });
                } else {
                    w.effect(move |w| {
                        let now_src = w.get(text);
                        let (was_src, was, _) = held.borrow().clone();
                        let now = if was_src.is_empty() {
                            was.clone()
                        } else {
                            recut(&was_src, &was, &now_src)
                        };
                        if let Some(b) = now.last() {
                            w.md_block(tail, b, &look, None);
                        }
                        *held.borrow_mut() = (now_src, now, lince_content::rows::NIL);
                    });
                }
            }),
        );
        d.place(
            k,
            [(k as f32 - 1.0) * 700.0, 0.0],
            [640.0, 400.0],
            Lod::Live,
        );
        d.pump();
        let (n0, p0, c0) = (
            d.c.w.stats.nodes_built,
            d.c.w.stats.prims_encoded,
            d.c.w.stats.chunks_encoded,
        );
        let r0 = d.c.records.len();
        let mut t = Vec::new();
        for i in 0..200 {
            let (us, _) = timed(&mut d, |d| {
                let mut s = d.c.w.peek(text).unwrap_or_default();
                s.push_str(if i % 7 == 6 {
                    " **bold** word"
                } else {
                    " word"
                });
                d.c.w.set(text, s);
            });
            t.push(us);
        }
        let (m, p95, max) = spread(t);
        let per = |a: u64, b: u64| (b - a) as f64 / 200.0;
        let recs: Vec<_> =
            d.c.records
                .get(r0..)
                .unwrap_or(&[])
                .iter()
                .filter(|r| r.chunks > 0)
                .copied()
                .collect();
        let part = |f: &dyn Fn(&lince_content::content::TurnRec) -> u64| {
            spread(recs.iter().map(|r| f(r) as f64 / 1e3).collect()).0
        };
        let (dep, lay, enc) = if recs.is_empty() {
            (0.0, 0.0, 0.0)
        } else {
            (
                part(&|r| r.t_flush - r.t_handlers),
                part(&|r| r.t_layout - r.t_flush),
                part(&|r| r.t_publish - r.t_layout),
            )
        };
        out.push(format!(
            "{}: median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs per update (dependents {dep:.1}, layout {lay:.1}, encoding {enc:.1}); {:.1} nodes built, {:.1} chunks and {:.1} primitives encoded per update",
            if in_place { "updated in place" } else { "made again" },
            per(n0, d.c.w.stats.nodes_built),
            per(c0, d.c.w.stats.chunks_encoded),
            per(p0, d.c.w.stats.prims_encoded),
        ));
    }
    format!(
        "A streamed reply's growing paragraph, 200 updates of a word: {}",
        out.join("; ")
    )
}

/// A long multi-line field on a text session, in a scroll container 280 px tall (a Record
/// description's editor; Records' finding of 27 November: a key cost 0.3 µs per byte of the text;
/// C-131): opening it, a key at its end and at its start, the arrows, Enter and the Backspace that
/// joins, select all then a key, and a large paste — each with Content's time per event, where a
/// turn spends it, and its longest step (`05ai` §6: at most 0.5 ms).
fn field_long() -> String {
    use lince_content::text::keys::keysym;
    use lince_content::vocab::Mods;
    let body_of = |blocks: usize| {
        let mut body = String::new();
        for k in 0..blocks {
            if k % 10 == 0 {
                body.push_str(&format!("## Section {k}\n\n"));
            } else {
                body.push_str(&format!("Paragraph {k}, *some* text.\n\n"));
            }
        }
        body
    };
    let prose = |blocks: usize, bytes: usize| {
        let mut body = body_of(blocks);
        let sentence =
            "A paragraph of ordinary prose, long enough to wrap over several lines of the editor. ";
        body.push_str(&sentence.repeat(bytes.div_ceil(sentence.len())));
        body
    };
    let mut out = Vec::new();
    for (name, body) in [
        ("6 KB", body_of(200)),
        ("58 KB", body_of(2_000)),
        ("58 KB ending in a 500-byte paragraph", prose(2_000, 500)),
        ("58 KB ending in a 2 KB paragraph", prose(2_000, 2_000)),
    ] {
        let mut d = double([1280.0, 800.0]);
        d.w().store_patch(&Patch {
            record: 7,
            rev: 1,
            field: 2,
            value: Value::Text(body.clone().into()),
        });
        d.w().add_item(
            1,
            "Editor",
            Rc::new(|w: &mut World, _, root| {
                let scroll = w.node(
                    root,
                    NodeKind::Scroll,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(280.0))
                        .scroll_y(),
                    Visual {
                        fill: rgba(255, 255, 255, 255),
                        ..Visual::NONE
                    },
                );
                let f = w.field(
                    scroll,
                    LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0),
                    Visual::NONE,
                    ink(14.0),
                    FieldBinding::Cell {
                        record: 7,
                        field: 2,
                    },
                    true,
                );
                w.semantics(
                    f,
                    Semantics {
                        role: Role::TextInput,
                        name: Some("Body".into()),
                        ..Default::default()
                    },
                );
                if let Some(fs) = w.fields.get_mut(&f) {
                    fs.field.max_chars = 65_536;
                }
            }),
        );
        d.steps.clear();
        let c0 = d.content_ns;
        d.place(1, [0.0, 0.0], [520.0, 400.0], Lod::Live);
        d.pump();
        let open = (
            (d.content_ns - c0) as f64 / 1e3,
            d.steps.iter().copied().max().unwrap_or(0) as f64 / 1e3,
        );
        d.attach();
        let ed = d.find(Role::TextInput, "Body").expect("the editor");
        d.focus = Some(1);
        d.w().set_focus(Some(ed));
        d.pump();
        let series = |d: &mut StageDouble,
                      n: usize,
                      f: &dyn Fn(&mut StageDouble, usize)|
         -> String {
            let (mut t, mut longest) = (Vec::new(), 0.0f64);
            let mut parts = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
            for k in 0..n {
                d.steps.clear();
                let (c0, r0) = (d.content_ns, d.c.records.len());
                f(d, k);
                d.pump();
                let total = (d.content_ns - c0) as f64 / 1e3;
                let us = |a: u64, b: u64| b.saturating_sub(a) as f64 / 1e3;
                let (dep, lay, enc) = d.c.records.get(r0..).unwrap_or(&[]).iter().fold(
                    (0.0, 0.0, 0.0),
                    |(a, b, c), r| {
                        (
                            a + us(r.t_handlers, r.t_flush),
                            b + us(r.t_flush, r.t_layout),
                            c + us(r.t_layout, r.t_publish),
                        )
                    },
                );
                for (v, x) in
                    parts
                        .iter_mut()
                        .zip([(total - dep - lay - enc).max(0.0), dep, lay, enc])
                {
                    v.push(x);
                }
                t.push(total);
                longest = longest.max(d.steps.iter().copied().max().unwrap_or(0) as f64 / 1e3);
            }
            let (m, p95, max) = spread(t);
            let [h, dp, l, e] = parts.map(|v| spread(v).0);
            if n == 1 {
                format!("{m:.1} µs (longest step {longest:.1})")
            } else {
                format!(
                    "median {m:.1} µs, p95 {p95:.1}, max {max:.1}, longest step {longest:.1} (handling {h:.1}, dependents {dp:.1}, layout {l:.1}, encoding {e:.1})"
                )
            }
        };
        let letter = |k: usize| ((b'a' + (k % 26) as u8) as char).to_string();
        let end = series(&mut d, 40, &|d, k| d.type_keys(&letter(k)));
        let home = series(&mut d, 1, &|d, _| {
            d.key(keysym::HOME, Mods(Mods::CTRL), None)
        });
        let start = series(&mut d, 40, &|d, k| d.type_keys(&letter(k)));
        let right = series(&mut d, 20, &|d, _| d.key(keysym::RIGHT, Mods(0), None));
        let down = series(&mut d, 20, &|d, _| d.key(keysym::DOWN, Mods(0), None));
        let enter = series(&mut d, 5, &|d, _| d.key(keysym::RETURN, Mods(0), None));
        let back = series(&mut d, 5, &|d, _| d.key(keysym::BACKSPACE, Mods(0), None));
        let len = d.c.w.field_text(ed).map_or(0, str::len);
        let all = series(&mut d, 1, &|d, _| {
            d.key(keysym::LOWER_A, Mods(Mods::CTRL), None)
        });
        let over = series(&mut d, 1, &|d, _| d.type_keys("x"));
        assert_eq!(
            d.c.w.field_text(ed),
            Some("x"),
            "select all, then a key, leaves the key"
        );
        d.clipboard = vec![(
            "text/plain;charset=utf-8".into(),
            Arc::from(body.as_bytes()),
        )];
        let paste = series(&mut d, 1, &|d, _| {
            d.key(keysym::LOWER_V, Mods(Mods::CTRL), None)
        });
        assert_eq!(
            d.c.w.field_text(ed).map(str::len),
            Some(body.len() + 1),
            "the paste landed whole"
        );
        out.push(format!(
            "{name} ({len} bytes): opened in {:.1} µs (longest step {:.1}); a key at the end {end}; Ctrl+Home {home}; a key at the start {start}; Right {right}; Down {down}; Enter {enter}; Backspace joining {back}; select all {all}; then a key {over}; the text pasted back {paste}",
            open.0, open.1
        ));
    }
    format!(
        "A long multi-line field on a text session: {}",
        out.join("\n    ")
    )
}

/// 1,000 cards that show their Record's description as Markdown blocks: Content time per card
/// built, memory per card.
fn markdown_cards() -> String {
    let mut d = double([1920.0, 1080.0]);
    let body = d.w().schema.id("body").unwrap();
    let head = d.w().schema.id("head").unwrap();
    let rows: Vec<Row> = (0..1000u64)
        .map(|i| Row {
            key: i + 1,
            record: 10_000 + i,
            rev: 1,
            values: smallvec![
                (head, Value::Text(format!("Card {i}").into())),
                (body, Value::Text(md_body(6, i).into()))
            ],
        })
        .collect();
    d.w().subscribe(
        90,
        Arc::from("{}"),
        SubDemand {
            live: true,
            window: 0..u32::MAX,
            fields: Arc::from([head, body]),
            keys_only: false,
        },
    );
    d.w().apply_envelope(&Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: 90,
            rev: 1,
            total: 1000,
            keys: (1..=1000u64).collect::<Vec<_>>().into(),
            window: 0..1000,
            rows: rows.into(),
        })),
    });
    for i in 0..1000u32 {
        let record = 10_000 + i as u64;
        d.w().add_item(
            100 + i,
            "Card",
            Rc::new(move |w: &mut World, _, root| {
                let col = w.node(
                    root,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0)),
                    Visual::NONE,
                );
                lince_components::card::description(w, col, record);
            }),
        );
    }
    let held0 = HELD.load(Ordering::Relaxed);
    let mut per = Vec::new();
    for i in 0..1000u32 {
        let (x, y) = ((i % 40) as f32 * 330.0, (i / 40) as f32 * 260.0);
        let (us, _) = timed(&mut d, |d| {
            d.place(100 + i, [x, y], [320.0, 250.0], Lod::Live)
        });
        per.push(us);
    }
    let bytes = (HELD.load(Ordering::Relaxed) - held0) as f64 / 1000.0;
    let glyphs = d.glyph_count(100);
    let (m, p95, max) = spread(per);
    format!(
        "1,000 cards showing a Markdown description (6 blocks each: a heading or task items, code, paragraphs with styles): median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs of Content time per card built; {:.1} KB per card; {glyphs} glyphs in the first",
        bytes / 1024.0
    )
}

/// "Date selected" heard by a composition that drives another (`05e` §9–§10): Content time per
/// event, both compositions answering; the documents' check on a worker; memory per instance.
fn composition_events() -> String {
    use lince_components::composition::{CompositionDef, decode};
    const TRACKER: &str = r#"{"format":"lince.custom_component","composition":{"name":"Habit tracker","parts":[
      {"id":"title","size":[260,24],"component":{"kind":"text","text":"Pick a day"},
       "settings":{"text":"=day == \"\" ? \"Pick a day\" : \"Habits on \" + day"},
       "events":[
         {"event":"Date selected","action":{"action":"composition.set","value":"day","to":"=event"}},
         {"event":"Date selected","action":{"action":"composition.emit","event":"Habit day","payload":"=event"}}]}]}}"#;
    const COUNTER: &str = r#"{"format":"lince.custom_component","composition":{"name":"Day counter","parts":[
      {"id":"count","size":[200,24],"component":{"kind":"text","text":""},
       "settings":{"text":"=\"Days chosen: \" + num(days)"},
       "events":[{"event":"Habit day","action":{"action":"composition.set","value":"days","to":"=num(days) + 1"}}]},
      {"id":"plus","position":[0,40],"size":[80,30],"component":{"kind":"button","label":"+1","action":{"action":"increment","record":7}}}]}}"#;
    let mut d = double([1920.0, 1080.0]);
    let components = Components::install(d.w());
    for (item, body, x) in [(2u32, TRACKER, 0.0f32), (3, COUNTER, 400.0)] {
        d.w().add_item(
            item,
            "Composition",
            components.builder(Kind::Composition(CompositionDef {
                body: Arc::from(body),
            })),
        );
        d.place(item, [x, 0.0], [300.0, 120.0], Lod::Live);
    }
    d.pump();
    d.pump();
    let name = d.w().rt.event_name("Date selected");
    let root = d.w().rt.root();
    let mut t = Vec::new();
    let mut runs = Vec::new();
    for k in 0..200u32 {
        let day: Arc<str> = Arc::from(format!("2026-11-{:02}", k % 28 + 1));
        let (us, r) = timed(&mut d, |d| d.w().emit(root, name, Rc::new(day)));
        t.push(us);
        runs.push(r as f64);
    }
    let (m, p95, max) = spread(t);
    let (rm, _, _) = spread(runs);
    let mut checks = Vec::new();
    for _ in 0..200 {
        let t0 = std::time::Instant::now();
        let _ = decode(TRACKER).unwrap();
        let _ = decode(COUNTER).unwrap();
        checks.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    let (cm, _, _) = spread(checks);
    let before = HELD.load(Ordering::Relaxed);
    for k in 0..100u32 {
        let item = 100 + k;
        d.w().add_item(
            item,
            "Composition",
            components.builder(Kind::Composition(CompositionDef {
                body: Arc::from(COUNTER),
            })),
        );
        d.place(
            item,
            [(k % 10) as f32 * 320.0, 200.0 + (k / 10) as f32 * 130.0],
            [300.0, 120.0],
            Lod::Live,
        );
    }
    d.pump();
    d.pump();
    let per = (HELD.load(Ordering::Relaxed) - before) as f64 / 100.0 / 1024.0;
    format!(
        "a composition hearing \"Date selected\" and driving another: median {m:.1} µs, p95 {p95:.1} µs, max {max:.1} µs of Content time per event (both answer; {rm:.0} computations); the two documents checked and compiled on a worker in {cm:.1} µs; {per:.1} KB per counter composition built"
    )
}

/// An item of 50 parts: a composition against a built-in template of 50 labels (`05e` §9: "a
/// template, exactly like a built-in card's"). Content time to build one item of each.
fn composition_against_builtin() -> String {
    use lince_components::composition::{composition, decode};
    let parts: Vec<String> = (0..50).map(|i| format!(r#"{{"id":"p{i}","position":[{},{}],"size":[120,20],"component":{{"kind":"text","text":"Part {i}"}}}}"#, (i % 5) * 130, (i / 5) * 24)).collect();
    let doc = format!(
        r#"{{"format":"lince.custom_component","composition":{{"name":"Fifty","parts":[{}]}}}}"#,
        parts.join(",")
    );
    let compiled = Arc::new(decode(&doc).expect("valid"));
    let mut d = double([8000.0, 8000.0]);
    let tpl = {
        let mut t = d.w().template("fifty");
        let root = t.node(
            None,
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        for i in 0..50 {
            t.label(
                root,
                LayoutStyle::default(),
                ink(13.0),
                &format!("Part {i}"),
            );
        }
        t.compile()
    };
    let (mut builtin, mut comp) = (Vec::new(), Vec::new());
    for k in 0..60u32 {
        let item = 1000 + k;
        d.w().add_item(
            item,
            "Built-in",
            Rc::new(move |w: &mut World, _, root| {
                w.instantiate(tpl, root, 0);
            }),
        );
        let (us, _) = timed(&mut d, |d| {
            d.place(
                item,
                [(k % 10) as f32 * 700.0, (k / 10) as f32 * 300.0],
                [650.0, 260.0],
                Lod::Live,
            )
        });
        builtin.push(us);
        let item = 2000 + k;
        d.w()
            .add_item(item, "Composition", composition(compiled.clone()));
        let (us, _) = timed(&mut d, |d| {
            d.place(
                item,
                [(k % 10) as f32 * 700.0, 2000.0 + (k / 10) as f32 * 300.0],
                [650.0, 260.0],
                Lod::Live,
            )
        });
        comp.push(us);
    }
    let (bm, bp, _) = spread(builtin);
    let (cm, cp, _) = spread(comp);
    format!(
        "an item of 50 parts built: a built-in template median {bm:.1} µs (p95 {bp:.1}), a composition median {cm:.1} µs (p95 {cp:.1}) of Content time"
    )
}

/// The Day counter, the component measured both as a built-in and as a user composition: a
/// title, a count that follows a value, a button running an ordinary Action, and the value
/// counting the "Habit day" events it hears.
const DAY_COUNTER: &str = r#"{"format":"lince.custom_component","composition":{"name":"Day counter","parts":[
  {"id":"title","size":[180,20],"component":{"kind":"text","text":"Day counter"}},
  {"id":"count","position":[0,24],"size":[180,20],"component":{"kind":"text","text":""},
   "settings":{"text":"=\"Days chosen: \" + num(days)"},
   "events":[{"event":"Habit day","action":{"action":"composition.set","value":"days","to":"=num(days) + 1"}}]},
  {"id":"plus","position":[0,48],"size":[60,28],"component":{"kind":"button","label":"+1","action":{"action":"increment","record":7}}}]}}"#;

/// A part's box in a free layout, as a composition places it.
fn at(x: f32, y: f32, w: f32, h: f32) -> LayoutStyle {
    let mut l = LayoutStyle::default()
        .w(Sizing::Fixed(w))
        .h(Sizing::Fixed(h));
    l.free_pos = [x, y];
    l
}

fn part_ink() -> TextStyle {
    TextStyle {
        face: 0,
        size: 14.0,
        line_height: 1.3,
        colour: rgba(30, 32, 40, 255),
    }
}

/// The Day counter written as a built-in component is written with the World's calls: rows, a
/// computation per bound text, a closure per click and per listener.
fn day_counter_closures() -> lince_content::world::Builder {
    use lince_content::rows::Action;
    use lince_content::style::Dir;
    Rc::new(|w: &mut World, _item, root| {
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle {
                dir: Dir::Free,
                ..LayoutStyle::default()
            }
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
            Visual {
                fill: rgba(248, 248, 250, 255),
                radius: 8.0,
                ..Visual::NONE
            },
        );
        let t = w.label(frame, at(0.0, 0.0, 180.0, 20.0), part_ink(), "Day counter");
        w.semantics(
            t,
            Semantics {
                role: Role::Label,
                ..Default::default()
            },
        );
        let days = w.signal(0.0f64);
        let c = w.bound_label(frame, at(0.0, 24.0, 180.0, 20.0), part_ink(), move |w| {
            Arc::from(format!("Days chosen: {}", w.get(days)))
        });
        w.semantics(
            c,
            Semantics {
                role: Role::Label,
                ..Default::default()
            },
        );
        let b = w.node(
            frame,
            NodeKind::Box,
            at(0.0, 48.0, 60.0, 28.0).pad(6.0),
            Visual {
                fill: rgba(232, 236, 244, 255),
                radius: 6.0,
                ..Visual::NONE
            },
        );
        w.label(b, LayoutStyle::default(), part_ink(), "+1");
        w.on_click(
            b,
            Action::Fn(Rc::new(|w: &mut World, _| {
                let _ = w.action(Some(7), r#"{"action":"increment","record":7}"#);
            })),
        );
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some("+1".into()),
                ..Default::default()
            },
        );
        let name = w.rt.event_name("Habit day");
        w.listen(name, move |w, _| {
            let d = w.peek(days).unwrap_or(0.0);
            w.set(days, d + 1.0);
        });
    })
}

/// The Day counter as a built-in on the template path: the same rows, its count a computed
/// text over a value kept for the item (it outlives the rows, as a component's view state does), its
/// button and its listener the logic's.
struct DayCounter {
    kept: Rc<lince_content::view_state::PerItem<Rc<[lince_content::reactive::SignalId]>>>,
}

impl lince_content::template::TemplateLogic for DayCounter {
    fn locals(
        &self,
        w: &mut World,
        item: lince_content::vocab::ItemId,
    ) -> Option<Rc<[lince_content::reactive::SignalId]>> {
        Some(Rc::clone(
            &self
                .kept
                .get_or_make(w, item, |w| Rc::from([w.signal(0.0f64).id])),
        ))
    }

    fn text(&self, w: &mut World, inst: u32, _k: u16) -> Arc<str> {
        let d = w.local::<f64>(inst, 0).map_or(0.0, |s| w.get(s));
        Arc::from(format!("Days chosen: {d}"))
    }

    fn click(&self, w: &mut World, _inst: u32, _k: u16) {
        let _ = w.action(Some(7), r#"{"action":"increment","record":7}"#);
    }

    fn event(&self, w: &mut World, inst: u32, _k: u16, _msg: &lince_content::reactive::EventMsg) {
        if let Some(s) = w.local::<f64>(inst, 0) {
            let d = w.peek(s).unwrap_or(0.0);
            w.set(s, d + 1.0);
        }
    }
}

fn day_counter_template(w: &mut World) -> lince_content::world::Builder {
    use lince_content::style::Dir;
    let mut t = w.template("Day counter");
    t.logic(Rc::new(DayCounter {
        kept: Rc::default(),
    }));
    let frame = t.node(
        None,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0)),
        Visual {
            fill: rgba(248, 248, 250, 255),
            radius: 8.0,
            ..Visual::NONE
        },
    );
    t.label(frame, at(0.0, 0.0, 180.0, 20.0), part_ink(), "Day counter");
    t.computed_text(frame, at(0.0, 24.0, 180.0, 20.0), part_ink(), 0);
    let b = t.node(
        Some(frame),
        at(0.0, 48.0, 60.0, 28.0).pad(6.0),
        Visual {
            fill: rgba(232, 236, 244, 255),
            radius: 6.0,
            ..Visual::NONE
        },
    );
    let l = t.label(b, LayoutStyle::default(), part_ink(), "+1");
    t.semantics(l, None);
    t.on_logic_click(b, 0, Some("+1"));
    t.listen("Habit day", 0);
    let tpl = t.compile();
    Rc::new(move |w: &mut World, _item, root| {
        w.instantiate(tpl, root, 0);
    })
}

/// The same component as a built-in and as a user composition, at 1, 100 and 1,000 instances
/// (`05e` §9: "a template, exactly like a built-in card's"): Content time to build them all, an
/// event every instance hears and shows, and the heap each instance holds once built. One
/// instance is built and removed first, not counted (the template compiled, the words shaped,
/// the item path's document checked on a worker): its time is the first instance's.
fn composition_twin() -> String {
    use lince_components::composition::{CompositionDef, composition, decode};
    let compiled = Arc::new(decode(DAY_COUNTER).expect("valid"));
    type Make = Box<dyn Fn(&mut StageDouble) -> lince_content::world::Builder>;
    let variants: Vec<(&str, Make)> = vec![
        (
            "built-in, template",
            Box::new(|d| day_counter_template(d.w())),
        ),
        ("built-in, closures", Box::new(|_d| day_counter_closures())),
        (
            "composition",
            Box::new(move |_d| composition(compiled.clone())),
        ),
        (
            "composition, item path",
            Box::new(|d| {
                let components = Components::install(d.w());
                components.builder(Kind::Composition(CompositionDef {
                    body: Arc::from(DAY_COUNTER),
                }))
            }),
        ),
    ];
    let mut out = Vec::new();
    for (label, make) in &variants {
        for n in [1u32, 100, 1000] {
            let mut d = double([9000.0, 9000.0]);
            let builder = make(&mut d);
            d.pump();
            let (first, _) = timed(&mut d, |d| {
                d.w().add_item(9, "Day counter", builder.clone());
                d.place(9, [8700.0, 8700.0], [200.0, 90.0], Lod::Live);
            });
            let c0 = d.content_ns;
            settle(&mut d);
            let first = first + (d.content_ns - c0) as f64 / 1e3;
            d.w().remove_item(9);
            d.pump();
            let before = HELD.load(Ordering::Relaxed);
            let (build, _) = timed(&mut d, |d| {
                for k in 0..n {
                    let item = 10 + k;
                    d.w().add_item(item, "Day counter", builder.clone());
                    d.place(
                        item,
                        [(k % 40) as f32 * 210.0, (k / 40) as f32 * 100.0],
                        [200.0, 90.0],
                        Lod::Live,
                    );
                }
            });
            let c0 = d.content_ns;
            settle(&mut d);
            let build = build + (d.content_ns - c0) as f64 / 1e3;
            let held = (HELD.load(Ordering::Relaxed) - before) as f64 / f64::from(n);
            let shown =
                d.c.w
                    .rows
                    .text
                    .values()
                    .filter(|t| t.text.starts_with("Days chosen: 0"))
                    .count();
            let name = d.w().rt.event_name("Habit day");
            let root = d.w().rt.root();
            let mut t = Vec::new();
            for _ in 0..30 {
                let (us, _) = timed(&mut d, |d| d.w().emit(root, name, Rc::new(())));
                t.push(us);
            }
            let (m, _, _) = spread(t);
            let counted =
                d.c.w
                    .rows
                    .text
                    .values()
                    .filter(|t| t.text.starts_with("Days chosen: 30"))
                    .count();
            out.push(format!("{label} × {n}: build {build:.1} µs ({:.2} µs each), an event to all {m:.1} µs ({:.2} µs each), {:.2} KB each; {shown} shown, {counted} counted; the first instance {first:.1} µs", build / f64::from(n), m / f64::from(n), held / 1024.0));
        }
    }
    format!(
        "the Day counter as a built-in and as a composition:\n    {}",
        out.join("\n    ")
    )
}

/// Read-only text for assistive technology (C-117): a Markdown document of 2,000 blocks and a
/// code view of 100,000 lines on the screen; Content time to attach a client (the whole tree,
/// every label's runs), then the document read upward and the code view scrolled, a wheel step
/// at a time, with and without a client, and how many texts were given runs.
fn access_text() -> String {
    use lince_content::code::{CodeDef, LineFn};
    use lince_content::markdown::{Block, parse};
    let blocks: Arc<[Block]> = Arc::from(parse(&md_body(2_000, 0)));
    let mut out = Vec::new();
    for attach in [false, true] {
        let mut d = double([1920.0, 1080.0]);
        let b0 = blocks.clone();
        d.w().add_item(
            1,
            "Document",
            Rc::new(move |w: &mut World, _, root| {
                let s = w.signal(b0.clone());
                let look = lince_components::card::md_look(w);
                w.markdown_list(
                    root,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0)),
                    Visual::NONE,
                    s,
                    look,
                    None,
                );
            }),
        );
        d.w().add_item(
            2,
            "Code",
            Rc::new(|w: &mut World, _, root| {
                let line: LineFn = Rc::new(|_w: &mut World, i: u32| {
                    (
                        Arc::from(format!(
                            "    let value_{i} = compute({i}, \"text\"); // the line's comment"
                        )),
                        None,
                    )
                });
                w.code_view(
                    root,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0)),
                    Visual::NONE,
                    CodeDef {
                        count: 100_000,
                        style: ink(13.0),
                        tab: 4,
                        on_press: None,
                    },
                    line,
                );
            }),
        );
        d.place(1, [0.0, 0.0], [640.0, 1000.0], Lod::Live);
        d.place(2, [700.0, 0.0], [800.0, 1000.0], Lod::Live);
        d.pump();
        let (attach_us, _) = if attach {
            timed(&mut d, |d| d.attach_reader())
        } else {
            (0.0, 0)
        };
        let runs0 = d.c.w.text.stats.access_runs;
        let mut doc = Vec::new();
        let mut code = Vec::new();
        for _ in 0..150 {
            doc.push(
                timed(&mut d, |d| {
                    d.wheel([300.0, 500.0], 240.0);
                })
                .0,
            );
            code.push(
                timed(&mut d, |d| {
                    d.wheel([1000.0, 500.0], 24.0);
                })
                .0,
            );
        }
        let ((dm, dp, _), (cm, cp, _)) = (spread(doc), spread(code));
        let label = if attach {
            "with a client"
        } else {
            "without a client"
        };
        let attached = if attach {
            format!("attaching {attach_us:.0} µs ({runs0} texts given runs); ")
        } else {
            String::new()
        };
        out.push(format!("{label}: {attached}the document read, a wheel step of 240 px median {dm:.1} µs (p95 {dp:.1}), the code view a step of 24 px median {cm:.1} µs (p95 {cp:.1}); {} texts given runs while scrolling", d.c.w.text.stats.access_runs - runs0));
    }
    format!(
        "read-only text for assistive technology:\n    {}",
        out.join("\n    ")
    )
}

/// 200 pictures by source (`World::image_source`) in one item, their bytes answered all at once
/// as the adapter would: Content time per landed picture, from the answer to the decoded version
/// sent to the Stage, with decoding on Content's two workers as in the real loop.
fn pictures_landing() -> String {
    use lince_content::bus::{Body, Envelope, Request};
    use lince_content::image::ImageFit;
    use lince_content::style::Dir;
    let mut d = double([1920.0, 1200.0]);
    let wake = lince_wire::Wake::parked();
    d.c.w.images.start_workers(&wake);
    d.w().add_item(
        1,
        "Photos",
        Rc::new(|w: &mut World, _, root| {
            let grid = w.node(
                root,
                NodeKind::Box,
                LayoutStyle {
                    dir: Dir::Grid { cols: 20 },
                    ..LayoutStyle::default()
                }
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(4.0),
                Visual::NONE,
            );
            for i in 0..200 {
                w.image_source(
                    grid,
                    LayoutStyle::default().fixed(84.0, 63.0),
                    Visual::NONE,
                    &format!("blob:photo-{i}"),
                    1 << 20,
                    ImageFit::Contain,
                );
            }
        }),
    );
    d.place(1, [0.0, 0.0], [1800.0, 1100.0], Lod::Live);
    d.pump();
    let fetches: Vec<u64> =
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|r| match r {
                Request::Fetch { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    let pngs: Vec<Arc<[u8]>> = (0..200u32)
        .map(|i| {
            let img = image::RgbaImage::from_fn(320, 240, |x, y| {
                image::Rgba([(x + i) as u8, (y * 2 + i) as u8, (i * 7) as u8, 255])
            });
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            Arc::from(out.into_inner())
        })
        .collect();
    let c0 = d.content_ns;
    let t0 = std::time::Instant::now();
    for (k, id) in fetches.iter().enumerate() {
        d.c.bus.push_back(Envelope {
            stamp: k as u64 + 1,
            body: Body::Fetched {
                id: *id,
                result: Ok(pngs[k % pngs.len()].clone()),
            },
        });
    }
    let deadline = t0 + std::time::Duration::from_secs(30);
    while d.images.len() < fetches.len() && std::time::Instant::now() < deadline {
        d.pump();
        std::thread::sleep(std::time::Duration::from_micros(500));
    }
    let wall = t0.elapsed().as_secs_f64() * 1e3;
    let per = (d.content_ns - c0) as f64 / 1e3 / fetches.len().max(1) as f64;
    format!(
        "{} pictures by source landing at once: {} sent in {wall:.0} ms; Content {per:.1} µs per landed picture (answer applied, decode asked, version sent, drawn), decoding on two workers",
        fetches.len(),
        d.images.len()
    )
}

/// A picture card's summary (C-107): 200 cards of 320 × 180, each a picture by source filling it
/// (the Program's picture grid), zoomed out to 0.36 before any was built, so each is drawn as its
/// summary. Content time per card: the summaries with titles only; the same once each names its
/// picture (the band, the picture pending); each thumbnail landing (the bytes applied, its decode
/// asked, the thumbnail sent, the summary encoded again); and a summary encoded again with its
/// thumbnail resident. Also the workers' decode per thumbnail and the bytes resident.
fn summary_pictures() -> String {
    use lince_content::bus::{Body, Envelope, Request};
    use lince_content::image::ImageFit;
    let n = 200u32;
    let mut d = double([1920.0, 1200.0]);
    let wake = lince_wire::Wake::parked();
    d.c.w.images.start_workers(&wake);
    let source = |i: u32| format!("blob:pic-{i}");
    for i in 0..n {
        let s = source(i);
        d.w().add_item(
            1 + i,
            &format!("Picture {i}"),
            Rc::new(move |w: &mut World, _, root| {
                w.image_source(
                    root,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0)),
                    Visual::NONE,
                    &s,
                    4 << 20,
                    ImageFit::Fill,
                );
            }),
        );
    }
    d.zoom = 0.36;
    for i in 0..n {
        d.place(
            1 + i,
            [(i % 10) as f32 * 340.0, (i / 10) as f32 * 200.0],
            [320.0, 180.0],
            Lod::Summary,
        );
    }
    let c0 = d.content_ns;
    d.pump();
    let titles = (d.content_ns - c0) as f64 / 1e3 / n as f64;
    let c0 = d.content_ns;
    for i in 0..n {
        d.w()
            .summary_picture(1 + i, &source(i), 4 << 20, ImageFit::Fill);
    }
    d.pump();
    let named = (d.content_ns - c0) as f64 / 1e3 / n as f64;
    let fetches: Vec<u64> =
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|r| match r {
                Request::Fetch { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
    let pngs: Vec<Arc<[u8]>> = (0..n)
        .map(|i| {
            let img = image::RgbaImage::from_fn(320, 240, |x, y| {
                image::Rgba([(x + i) as u8, (y * 2 + i) as u8, (i * 7) as u8, 255])
            });
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            Arc::from(out.into_inner())
        })
        .collect();
    let landed = |d: &StageDouble| {
        d.c.w
            .images
            .entries
            .values()
            .filter(|e| e.thumb.is_some())
            .count()
    };
    let c0 = d.content_ns;
    let t0 = std::time::Instant::now();
    for (k, id) in fetches.iter().enumerate() {
        d.c.bus.push_back(Envelope {
            stamp: k as u64 + 1,
            body: Body::Fetched {
                id: *id,
                result: Ok(pngs[k % pngs.len()].clone()),
            },
        });
    }
    let deadline = t0 + std::time::Duration::from_secs(30);
    while landed(&d) < fetches.len() && std::time::Instant::now() < deadline {
        d.pump();
        std::thread::sleep(std::time::Duration::from_micros(500));
    }
    d.pump();
    let wall = t0.elapsed().as_secs_f64() * 1e3;
    let landing = (d.content_ns - c0) as f64 / 1e3 / fetches.len().max(1) as f64;
    let shown = (1..=n)
        .filter(|&i| {
            d.prims(i)
                .iter()
                .any(|(p, _)| p.kind_bits() == lince_wire::Kind::Image as u32)
        })
        .count();
    let thumb_px =
        d.c.w
            .images
            .entries
            .values()
            .find_map(|e| e.thumb.map(|t| t.1))
            .unwrap_or([0, 0]);
    let resident = d.c.w.images.resident;
    let bytes_kept =
        d.c.w
            .images
            .entries
            .values()
            .filter(|e| e.bytes.is_some())
            .count();
    let mut again = Vec::new();
    for _ in 0..5 {
        for i in 1..=n {
            if let Some(it) = d.c.w.items.get_mut(&i) {
                it.summary_dirty = true;
            }
            d.c.w.items_dirty.insert(i);
        }
        let c0 = d.content_ns;
        d.pump();
        again.push((d.content_ns - c0) as f64 / 1e3 / n as f64);
    }
    again.sort_by(f64::total_cmp);
    let t0 = std::time::Instant::now();
    for p in &pngs {
        let _ = lince_content::image::decode_thumb(p, [144, 81]);
    }
    let decode = t0.elapsed().as_secs_f64() * 1e6 / pngs.len() as f64;
    format!(
        "{n} picture cards of 320 × 180 at zoom 0.36, never built: summary with the title only {titles:.1} µs per card; naming its picture (band, picture pending; fetch asked) {named:.1} µs; each thumbnail landing {landing:.1} µs of Content time ({} landed, {shown} summaries drawing it, {wall:.0} ms wall on two workers); encoded again with the thumbnail resident median {:.1} µs (of 5: {:.1}–{:.1}); a worker's decode {decode:.0} µs per thumbnail of {}×{}; resident {:.1} KiB per card, {bytes_kept} kept their bytes",
        landed(&d),
        again[2],
        again[0],
        again[4],
        thumb_px[0],
        thumb_px[1],
        resident as f64 / 1024.0 / n as f64,
    )
}

/// Thumbnails made with the Live version (C-111): 200 picture cards of 320 × 180 built at zoom 1
/// (each picture's Live version and the thumbnail made from its pixels landed), then zoomed out
/// and let go, as a zoom-out does: each summary's thumbnail is sent from what the Live decode made,
/// with no decode of the bytes. Content time per card let go, and the decodes it saved; and what a
/// worker spends per thumbnail either way — a decode of the bytes, or a resize of the Live
/// version's pixels — for 320 × 240 PNGs and for 2048 × 1536 JPEG photos.
fn thumbs_from_live() -> String {
    use lince_content::image::{ImageFit, ImageKey, decode, decode_thumb, thumb_from};
    let n = 200u32;
    let mut d = double([1920.0, 1200.0]);
    let wake = lince_wire::Wake::parked();
    d.c.w.images.start_workers(&wake);
    let encode = |img: image::RgbaImage, format: image::ImageFormat| -> Arc<[u8]> {
        let mut out = std::io::Cursor::new(Vec::new());
        if format == image::ImageFormat::Jpeg {
            image::DynamicImage::ImageRgba8(img)
                .into_rgb8()
                .write_to(&mut out, format)
                .unwrap();
        } else {
            img.write_to(&mut out, format).unwrap();
        }
        Arc::from(out.into_inner())
    };
    let pngs: Vec<Arc<[u8]>> = (0..n)
        .map(|i| {
            encode(
                image::RgbaImage::from_fn(320, 240, |x, y| {
                    image::Rgba([(x + i) as u8, (y * 2 + i) as u8, (i * 7) as u8, 255])
                }),
                image::ImageFormat::Png,
            )
        })
        .collect();
    let keys: Vec<ImageKey> = pngs
        .iter()
        .map(|p| d.w().image_from_bytes(p.clone()))
        .collect();
    for i in 0..n {
        let key = keys[i as usize];
        d.w().add_item(
            1 + i,
            &format!("Picture {i}"),
            Rc::new(move |w: &mut World, _, root| {
                w.image(
                    root,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0)),
                    Visual::NONE,
                    key,
                    ImageFit::Fill,
                );
            }),
        );
        d.place(
            1 + i,
            [(i % 10) as f32 * 340.0, (i / 10) as f32 * 200.0],
            [320.0, 180.0],
            Lod::Live,
        );
    }
    let ready = |d: &StageDouble| {
        keys.iter()
            .filter(|k| {
                d.c.w
                    .images
                    .entries
                    .get(k)
                    .is_some_and(|e| e.slot.is_some() && e.thumb_ready.is_some())
            })
            .count()
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while ready(&d) < keys.len() && std::time::Instant::now() < deadline {
        d.pump();
        std::thread::sleep(std::time::Duration::from_micros(500));
    }
    let made = ready(&d);
    let decoded0 = d.c.w.images.stats.thumbs_decoded;
    let c0 = d.content_ns;
    for i in 1..=n {
        d.demand(i, Lod::Summary);
    }
    d.pump();
    for i in 1..=n {
        d.w().release_item(i);
    }
    d.pump();
    let let_go = (d.content_ns - c0) as f64 / 1e3 / n as f64;
    let from_live = d.c.w.images.stats.thumbs_from_live;
    let decoded = d.c.w.images.stats.thumbs_decoded - decoded0;
    let shown = (1..=n)
        .filter(|&i| {
            d.prims(i)
                .iter()
                .any(|(p, _)| p.kind_bits() == lince_wire::Kind::Image as u32)
        })
        .count();
    let per = |pics: &[Arc<[u8]>]| {
        let t0 = std::time::Instant::now();
        for p in pics {
            let _ = decode_thumb(p, [144, 81]);
        }
        let dec = t0.elapsed().as_secs_f64() * 1e6 / pics.len() as f64;
        let live: Vec<_> = pics
            .iter()
            .map(|p| decode(p, [320, 180]).unwrap())
            .collect();
        let t0 = std::time::Instant::now();
        for l in &live {
            let _ = thumb_from(l, [144, 81]);
        }
        (
            dec,
            t0.elapsed().as_secs_f64() * 1e6 / live.len() as f64,
            live[0].size,
        )
    };
    let (png_dec, png_from, png_live) = per(&pngs[..50]);
    let photos: Vec<Arc<[u8]>> = (0..6u32)
        .map(|i| {
            encode(
                image::RgbaImage::from_fn(2048, 1536, |x, y| {
                    image::Rgba([
                        ((x ^ y) + i) as u8,
                        (x / 8 + y / 3) as u8,
                        (y / 6 + i * 40) as u8,
                        255,
                    ])
                }),
                image::ImageFormat::Jpeg,
            )
        })
        .collect();
    let (jpg_dec, jpg_from, jpg_live) = per(&photos);
    format!(
        "{n} picture cards of 320 × 180 built at zoom 1 ({made} with a thumbnail made with the Live version), zoomed out and let go: {let_go:.1} µs of Content time per card, {from_live} thumbnails sent from the Live decode, {decoded} decoded, {shown} summaries drawing the picture; a worker per thumbnail of 108 × 81: 320 × 240 PNG decoded {png_dec:.0} µs, from the Live version ({}×{}) {png_from:.0} µs; 2048 × 1536 JPEG decoded {jpg_dec:.0} µs, from the Live version ({}×{}) {jpg_from:.0} µs",
        png_live[0], png_live[1], jpg_live[0], jpg_live[1],
    )
}

/// A measurement: its name, and what it prints.
type Scenario = (&'static str, fn() -> String);

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    let scenarios: [Scenario; 23] = [
        ("list_scroll", list_scroll),
        ("long_document", long_document),
        ("typing_alone", typing_alone),
        ("typing_with_hook", typing_with_hook),
        ("typing_with_cards", typing_with_cards),
        ("zoom_sweep", zoom_sweep),
        ("memory_per_card", memory_per_card),
        ("editor_typing", editor_typing),
        ("terminal_flood", terminal_flood),
        ("terminal_idle", terminal_idle),
        ("terminal_line", terminal_line),
        ("composition_events", composition_events),
        ("composition_against_builtin", composition_against_builtin),
        ("composition_twin", composition_twin),
        ("access_text", access_text),
        ("pictures_landing", pictures_landing),
        ("markdown_document", markdown_document),
        ("markdown_open", markdown_open),
        ("stream_reply", stream_reply),
        ("field_long", field_long),
        ("markdown_cards", markdown_cards),
        ("summary_pictures", summary_pictures),
        ("thumbs_from_live", thumbs_from_live),
    ];
    for run in 0..3 {
        println!("run {run}:");
        for (name, f) in scenarios {
            if only.is_empty() || only.iter().any(|w| name.contains(w.as_str())) {
                println!("  {}", f());
            }
        }
    }
}
