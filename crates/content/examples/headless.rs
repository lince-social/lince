//! The Content round's headless example (no GPU, no Stage thread): a 200-card page built from
//! one template, a 20,000-row virtual list, and an editable field with input-method
//! composition, driven by the test protocol through the stage double; transactions are
//! produced and applied. Built with `--features measure`, `--measure` prints the cost to build one
//! card and the cost of one keystroke (median and spread of three runs).
//!
//! `cargo run -p lince-content --profile fast --example headless [--features measure -- --measure]`

use lince_content::bus::{Body, Envelope, FieldId, Row, Snapshot, SubDemand, Value};
use lince_content::content::Content;
use lince_content::harness::{StageDouble, Wait, headless_content};
use lince_content::list::ListDef;
use lince_content::reactive::RtExt;
use lince_content::rows::{Action, NodeIdx, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::text::face_from_bytes;
use lince_content::text::keys::keysym;
use lince_content::world::{FieldBinding, World};
use lince_wire::{FontDb, ImeEvent, Lod, Mods};
use smallvec::smallvec;
use std::rc::Rc;
use std::sync::Arc;
#[cfg(feature = "measure")]
use std::time::Instant;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

const TITLE: FieldId = 1;
const QTY: FieldId = 2;
const KIND: FieldId = 3;
const DUE: FieldId = 4;
const OWNER: FieldId = 5;
const EST: FieldId = 6;

const CARDS: u32 = 200;
const LIST_ITEM: u32 = 1000;
const FORM_ITEM: u32 = 2000;
const LIST_ROWS: u32 = 20_000;

fn fonts() -> Arc<FontDb> {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato"));
    Arc::new(db)
}

fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: 1.3,
        colour,
    }
}

const INK: u32 = rgba(28, 30, 36, 255);
const MUTED: u32 = rgba(96, 102, 116, 255);

/// The Protein card (`05e` §7): a frame, the title, five field rows of a label and a value, a
/// done box bound to a rule on quantity, and a delete button — 20 rows, compiled once.
fn card_template(w: &mut World, remove: u32) -> u32 {
    let mut t = w.template("Record card");
    let frame = t.node(
        None,
        LayoutStyle::column()
            .w(Sizing::Fixed(320.0))
            .h(Sizing::Fit)
            .pad(12.0)
            .gap(4.0),
        Visual {
            fill: rgba(250, 250, 252, 255),
            border_colour: rgba(210, 214, 222, 255),
            border: 1.0,
            radius: 8.0,
            shadow: Some(([0.0, 2.0, 4.0, 0.0], rgba(0, 0, 0, 60))),
        },
    );
    let head = t.node(
        Some(frame),
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fit)
            .gap(8.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    t.done_box(
        head,
        LayoutStyle::default().fixed(18.0, 18.0),
        Visual {
            fill: rgba(60, 170, 90, 255),
            radius: 4.0,
            ..Visual::NONE
        },
        Visual {
            fill: rgba(220, 224, 230, 255),
            radius: 4.0,
            ..Visual::NONE
        },
        QTY,
        "Done",
    );
    t.field_text(
        head,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        text(16.0, INK),
        TITLE,
        "",
    );
    let del = t.label(
        head,
        LayoutStyle::default().w(Sizing::Fixed(16.0)),
        text(14.0, MUTED),
        "×",
    );
    t.on_click(del, remove, "Delete this Record");
    for (label, field) in [
        ("quantity", QTY),
        ("kind", KIND),
        ("due", DUE),
        ("assignee", OWNER),
        ("estimate", EST),
    ] {
        let row = t.node(
            Some(frame),
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fit)
                .gap(8.0),
            Visual::NONE,
        );
        t.label(
            row,
            LayoutStyle::default().w(Sizing::Fixed(80.0)),
            text(13.0, MUTED),
            label,
        );
        t.field_text(
            row,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            text(13.0, INK),
            field,
            label,
        );
    }
    t.compile()
}

fn record(i: u32) -> Row {
    let words = [
        "Buy", "milk", "Call", "the", "plumber", "Review", "pull", "request", "Plan", "sprint",
        "Write", "report", "Fix", "kanban", "drag",
    ];
    let title = format!(
        "{} {} {}",
        words[(i * 7 % 15) as usize],
        words[(i * 3 % 15) as usize],
        i
    );
    Row {
        key: i as u64,
        record: i as u64,
        rev: 1,
        values: smallvec![
            (TITLE, Value::Text(title.into())),
            (
                QTY,
                Value::Int(if i.is_multiple_of(4) {
                    0
                } else {
                    -(i as i64 % 5) - 1
                })
            ),
            (
                KIND,
                Value::Text(if i.is_multiple_of(3) { "task" } else { "plain" }.into())
            ),
            (
                DUE,
                Value::Text(format!("2026-12-{:02}", 1 + i % 28).into())
            ),
            (
                OWNER,
                Value::Text(["Ana", "Bruno", "Carla", "Duda"][(i % 4) as usize].into())
            ),
            (EST, Value::Text(format!("{} h", 1 + i % 8).into())),
        ],
    }
}

/// Builds the scene: the store's 200 Records, 200 card items, the list and the form.
fn scene(fonts: Arc<FontDb>) -> StageDouble {
    let (c, block) = headless_content(fonts).expect("content");
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    let w = d.w();
    let remove = w.register_action(Rc::new(|w: &mut World, _n: NodeIdx, a: [u32; 2]| {
        if let Some(r) = w.instance(a[0]).and_then(|i| i.record) {
            let rec = w.peek(r).unwrap_or(0);
            w.mutate(rec, QTY, Value::Int(0));
        }
    }));
    let tpl = card_template(w, remove);
    w.subscribe(
        7,
        "tasks".into(),
        SubDemand {
            live: true,
            window: 0..CARDS,
            fields: Arc::from(vec![TITLE, QTY, KIND, DUE, OWNER, EST]),
            keys_only: false,
        },
    );
    let rows: Vec<Row> = (1..=CARDS).map(record).collect();
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: 7,
            rev: 1,
            total: CARDS,
            keys: Arc::from((1..=CARDS as u64).collect::<Vec<_>>()),
            window: 0..CARDS,
            rows: Arc::from(rows),
        })),
    });
    d.pump();
    let w = d.w();
    for i in 1..=CARDS {
        let rec = i as u64;
        w.add_item(
            i,
            &format!("Card {i}"),
            Rc::new(move |w: &mut World, _item, root| {
                w.instantiate(tpl, root, rec);
            }),
        );
        if let Some(it) = w.items.get_mut(&i) {
            it.record = Some(rec);
        }
    }
    w.add_item(
        LIST_ITEM,
        "Files",
        Rc::new(|w: &mut World, _item, root| {
            let build: lince_content::list::RowBuilder =
                Rc::new(|w: &mut World, list: NodeIdx, index| {
                    let row = w.owner_node(
                        list,
                        lince_content::rows::NodeKind::Box,
                        LayoutStyle::row()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fixed(24.0))
                            .gap(8.0)
                            .pad(2.0),
                        Visual::NONE,
                    );
                    w.semantics(
                        row,
                        Semantics {
                            role: Role::ListItem,
                            ..Default::default()
                        },
                    );
                    w.bound_label(
                        row,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        text(13.0, INK),
                        move |w| format!("file_{:05}.txt", w.get(index)).into(),
                    );
                    w.bound_label(
                        row,
                        LayoutStyle::default().w(Sizing::Fixed(70.0)),
                        text(13.0, MUTED),
                        move |w| format!("{} KiB", 1 + w.get(index) % 977).into(),
                    );
                    row
                });
            let l = w.list(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                Visual {
                    fill: rgba(255, 255, 255, 255),
                    ..Visual::NONE
                },
                ListDef {
                    count: LIST_ROWS,
                    row_h: 24.0,
                    estimate: None,
                },
                build,
            );
            w.semantics(
                l,
                Semantics {
                    role: Role::List,
                    name: Some("Files".into()),
                    set: Some((0, LIST_ROWS)),
                    ..Default::default()
                },
            );
        }),
    );
    w.add_item(
        FORM_ITEM,
        "Record form",
        Rc::new(|w: &mut World, _item, root| {
            let col = w.node(
                root,
                lince_content::rows::NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(16.0)
                    .gap(8.0),
                Visual {
                    fill: rgba(246, 247, 250, 255),
                    ..Visual::NONE
                },
            );
            w.label(col, LayoutStyle::default(), text(13.0, MUTED), "Title");
            let f = w.field(
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0),
                Visual {
                    fill: rgba(255, 255, 255, 255),
                    border_colour: rgba(150, 160, 180, 255),
                    border: 1.0,
                    radius: 4.0,
                    shadow: None,
                },
                text(16.0, INK),
                FieldBinding::Cell {
                    record: 1,
                    field: TITLE,
                },
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Title".into()),
                    ..Default::default()
                },
            );
            w.bound_label(col, LayoutStyle::default(), text(12.0, MUTED), |w| {
                w.save_status_tracked(1, TITLE).label().into()
            });
            let b = w.label(
                col,
                LayoutStyle::default().pad(4.0),
                text(13.0, INK),
                "Mark done",
            );
            w.on_click(
                b,
                Action::Fn(Rc::new(|w: &mut World, _| {
                    w.mutate(1, QTY, Value::Int(0));
                })),
            );
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some("Mark done".into()),
                    ..Default::default()
                },
            );
        }),
    );
    d
}

fn place_cards(d: &mut StageDouble) {
    for i in 1..=CARDS {
        let (col, row) = ((i - 1) % 5, (i - 1) / 5);
        d.place(
            i,
            [10.0 + col as f32 * 336.0, 10.0 + row as f32 * 230.0],
            [320.0, 200.0],
            Lod::Live,
        );
    }
}

#[cfg(feature = "measure")]
fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

#[cfg(feature = "measure")]
fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() as f64 - 1.0) * p).round() as usize]
}

/// Cost to build one card: all 200 cards built, laid out, encoded and published, divided by
/// 200. Content's time only: its handlers, deferred units and turns (the double's work is
/// excluded).
#[cfg(feature = "measure")]
fn measure_cards(fonts: &Arc<FontDb>) -> (f64, f64, usize) {
    let mut d = scene(fonts.clone());
    place_cards(&mut d);
    let t0 = Instant::now();
    let c0 = d.content_ns;
    d.pump();
    let total = t0.elapsed().as_secs_f64();
    let content_ns = d.content_ns - c0;
    let prims: usize = (1..=CARDS).map(|i| d.prims(i).len()).sum();
    (
        total * 1e6 / CARDS as f64,
        content_ns as f64 / 1e3 / CARDS as f64,
        prims,
    )
}

/// Cost of one keystroke in the title field (which is also the title of card 1): the key
/// event handled, the session's operation, the overlay marking both views, the field and the
/// card re-laid and re-encoded, one transaction. Content's turn time per key.
#[cfg(feature = "measure")]
fn measure_keys(fonts: &Arc<FontDb>, n: usize) -> Vec<f64> {
    let mut d = scene(fonts.clone());
    place_cards(&mut d);
    d.place(FORM_ITEM, [1700.0, 10.0], [400.0, 160.0], Lod::Live);
    d.pump();
    d.attach();
    d.click(Role::TextInput, "Title")
        .expect("the field takes a click");
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let ch = if k % 10 == 9 {
            ' '
        } else {
            (b'a' + (k % 26) as u8) as char
        };
        d.key(ch as u32, Mods(0), Some(&ch.to_string()));
        let c0 = d.content_ns;
        d.pump();
        out.push((d.content_ns - c0) as f64 / 1e3);
        if k % 40 == 39 {
            d.key(keysym::LOWER_A, Mods(Mods::CTRL), None);
            d.key(keysym::BACKSPACE, Mods(0), None);
            d.pump();
        }
    }
    out
}

fn demo(fonts: Arc<FontDb>) {
    let mut d = scene(fonts);
    place_cards(&mut d);
    d.place(LIST_ITEM, [1700.0, 200.0], [220.0, 600.0], Lod::Live);
    d.place(FORM_ITEM, [1700.0, 10.0], [400.0, 160.0], Lod::Live);
    d.keep_txns = true;
    d.pump();
    let txns = d.txns.len();
    let live = (1..=CARDS).filter(|i| d.c.w.items[i].is_live()).count();
    println!(
        "200-card page: {live} cards Live from one template, {} rows, {txns} transactions, {} prims drawn",
        d.c.w.rows.len(),
        (1..=CARDS).map(|i| d.prims(i).len()).sum::<usize>()
    );
    d.keep_txns = false;
    d.txns.clear();
    let card1 = d.glyph_count(1);
    println!(
        "  card 1 draws {card1} glyphs; the word cache holds {} words ({} hits, {} misses)",
        d.c.w.text.cached_words(),
        d.c.w.text.stats.word_hits,
        d.c.w.text.stats.word_misses
    );

    d.attach();
    d.wait(Wait::Visible(Role::TextInput, "Title".into()), 10)
        .expect("the field is shown");
    d.click(Role::TextInput, "Title").expect("click");
    d.wait(Wait::Focused(Role::TextInput, "Title".into()), 10)
        .expect("focused");
    d.press_key(keysym::END, Mods(Mods::CTRL));
    d.type_keys(" oat");
    d.pump();
    d.ime(ImeEvent::Preedit {
        text: "にほ".into(),
        cursor: Some((6, 6)),
    });
    d.pump();
    let composing =
        d.c.w
            .focus
            .and_then(|(_, n)| d.c.w.fields.get(&n))
            .is_some_and(|f| f.field.is_composing());
    d.ime(ImeEvent::Commit {
        text: "日本".into(),
    });
    d.pump();
    let title = d.c.w.store.peek(1, TITLE).display();
    println!("typing: title is now {title:?} (composition was shown before commit: {composing})");
    if let Err(e) = d.wait(
        Wait::Value(Role::TextInput, "Title".into(), title.to_string()),
        10,
    ) {
        let f = d.find(Role::TextInput, "Title");
        let a = d.c.access.as_ref().unwrap();
        panic!(
            "{e}: node {f:?}, value {:?}, field {:?}",
            f.and_then(|n| a.values.get(&n)),
            f.and_then(|n| d.c.w.fields.get(&n).map(|x| x.field.text().to_string()))
        );
    }
    let ime = d.ime.clone();
    println!(
        "  input method state: node {}, caret {:?}, surrounding {:?}",
        ime.as_ref().map_or(0, |s| s.node),
        ime.as_ref().map(|s| s.caret),
        ime.as_ref()
            .and_then(|s| s.surrounding.as_ref().map(|x| x.0.clone()))
    );
    let card_title = d
        .find(Role::Label, &title)
        .expect("card 1 shows the same title");
    let r = d.readable(card_title);
    println!(
        "  card 1's title readable: {:?} ({} glyphs, contrast {:.1}, {}/{} ink px visible)",
        r.verdict, r.glyphs, r.min_contrast, r.visible_px, r.inked_px
    );
    println!(
        "  save state: {:?}; requests for the backend: {}",
        d.c.w.save_status(1, TITLE).label(),
        d.c.w.store.out.len()
    );

    let list = d.c.w.lists.keys().copied().next().expect("the list");
    for _ in 0..200 {
        d.wheel([1750.0, 400.0], 240.0);
        d.pump();
    }
    let l = &d.c.w.lists[&list];
    println!(
        "20,000-row list: {} rows exist, {} built, {} rebound from the pool, {} materialisations, blank frames {}",
        l.rows.len(),
        l.stats.built,
        l.stats.rebound,
        l.stats.materialisations,
        d.stats.blank_frames
    );
    let slot = d.c.w.rows.inner[list as usize];
    let off = d.scroll_offset(LIST_ITEM, slot).unwrap_or(0.0);
    let first = (off / 24.0) as u32;
    let name = format!("file_{first:05}.txt");
    let row = d.find(Role::ListItem, &name);
    println!(
        "  offset {off}: the row at the top is {name:?}, present: {}",
        row.is_some()
    );
    let release = d.c.w.rt.live();
    println!(
        "reactive: {} live signals, {} computations, {} scopes; {} computations ran in all",
        release.signals, release.comps, release.scopes, d.c.w.rt.stats.runs
    );
}

fn main() {
    let fonts = fonts();
    #[cfg(feature = "measure")]
    if std::env::args().any(|a| a == "--measure") {
        let mut card_wall = Vec::new();
        let mut card_content = Vec::new();
        let mut keys_med = Vec::new();
        let mut keys_p95 = Vec::new();
        for run in 0..3 {
            let (wall, content, prims) = measure_cards(&fonts);
            let mut k = measure_keys(&fonts, 200);
            let (m, p) = (median(&mut k), pct(&mut k, 0.95));
            println!(
                "run {run}: card {content:.1} µs Content ({wall:.1} µs wall with the double), {prims} prims for 200 cards; keystroke median {m:.1} µs, p95 {p:.1} µs"
            );
            card_wall.push(wall);
            card_content.push(content);
            keys_med.push(m);
            keys_p95.push(p);
        }
        let spread = |v: &[f64]| {
            v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min)
        };
        println!(
            "cost to build one card: median {:.1} µs (spread {:.1}) of Content time; {:.1} µs wall",
            median(&mut card_content.clone()),
            spread(&card_content),
            median(&mut card_wall)
        );
        println!(
            "cost of one keystroke:  median {:.1} µs (spread {:.1}); p95 {:.1} µs",
            median(&mut keys_med.clone()),
            spread(&keys_med),
            median(&mut keys_p95)
        );
        return;
    }
    demo(fonts);
    let _ = Content::stopped;
}
