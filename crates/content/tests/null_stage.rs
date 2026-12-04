//! Content and the real Stage together, with no GPU (the Stage's null host, stage D-60).
//!
//! Content runs its real loop over the wire rings on its own thread. What this shows: demand
//! and sizes reach Content; cards built from one template are drawn by the Stage from the prims
//! Content wrote into the plain arena; a key typed through the Stage (text composed there)
//! edits a field and the card showing the same Record field; an idle scene composes nothing.

use lince_content::bus::{Body, Envelope, Patch, Value};
use lince_content::content::Content;
use lince_content::rows::{NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::world::{FieldBinding, World};
use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::{Kind, Lod};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

const TITLE: u32 = 1;

fn glyphs(prims: &[lince_wire::Prim]) -> usize {
    prims
        .iter()
        .filter(|p| p.kind_bits() == Kind::Glyph as u32)
        .count()
}

#[test]
fn content_and_the_real_stage_without_a_gpu() {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, _dyn) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (mut stage, grants, (cards, form)) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        let cards: Vec<u32> = (0..6)
            .map(|k| {
                stage
                    .add_item(
                        ws,
                        Pose::flat(10.0 + (k % 3) as f64 * 260.0, 10.0 + (k / 3) as f64 * 160.0),
                        [120.0, 70.0, 0.0],
                        rgba(40, 44, 60, 255),
                        Authority::Authored,
                    )
                    .unwrap()
            })
            .collect();
        let form = stage
            .add_item(
                ws,
                Pose::flat(10.0, 340.0),
                [380.0, 60.0, 0.0],
                rgba(40, 44, 60, 255),
                Authority::Authored,
            )
            .unwrap();
        (cards, form)
    })
    .expect("the null host starts");

    let card_ids = cards.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let w = &mut c.w;
        let ink = TextStyle {
            face: 0,
            size: 14.0,
            line_height: 1.3,
            colour: rgba(24, 26, 32, 255),
        };
        let mut t = w.template("card");
        let frame = t.node(
            None,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(10.0)
                .gap(4.0),
            Visual {
                fill: rgba(250, 250, 252, 255),
                radius: 6.0,
                ..Visual::NONE
            },
        );
        t.field_text(
            frame,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            ink,
            TITLE,
            "",
        );
        t.label(
            frame,
            LayoutStyle::default(),
            TextStyle {
                colour: rgba(100, 104, 116, 255),
                ..ink
            },
            "quantity −1",
        );
        let tpl = t.compile();
        for (k, &id) in card_ids.iter().enumerate() {
            let rec = k as u64 + 1;
            w.store_patch(&Patch {
                record: rec,
                rev: 1,
                field: TITLE,
                value: Value::Text(format!("Card {rec}").into()),
            });
            w.add_item(
                id,
                &format!("Card {rec}"),
                Rc::new(move |w: &mut World, _, root| {
                    w.instantiate(tpl, root, rec);
                }),
            );
        }
        w.add_item(
            form,
            "Form",
            Rc::new(move |w: &mut World, _, root| {
                let f = w.field(
                    root,
                    LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0),
                    Visual {
                        fill: rgba(255, 255, 255, 255),
                        ..Visual::NONE
                    },
                    ink,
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
                let _ = NodeKind::Box;
            }),
        );
        c.bus.push_back(Envelope {
            stamp: 1,
            body: Body::Summary {
                record: 1,
                title: "Card 1".into(),
                rev: 1,
            },
        });
        let (mut bus_tx, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let r2 = requests.clone();
        bus_tx.send(Envelope {
            stamp: 2,
            body: Body::Summary {
                record: 2,
                title: "Card 2".into(),
                rev: 1,
            },
        });
        let acks = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let tree = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let t2 = tree.clone();
        let bus = lince_content::bus::BusEnds {
            rx: bus_rx,
            req: Box::new(move |r| r2.lock().unwrap().push(r)),
            acked: Some(std::sync::Arc::new(move |_, rev| {
                acks.store(rev, std::sync::atomic::Ordering::Relaxed)
            })),
            access: Some(Box::new(move |u: accesskit::TreeUpdate| {
                t2.fetch_add(u.nodes.len() as u64, std::sync::atomic::Ordering::Relaxed);
            })),
            access_actions: None,
        };
        let c = c.run(content_ends, Some(bus));
        assert!(
            requests
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, lince_content::bus::Request::TextOps { record: 1, .. })),
            "the typed text left for the backend"
        );
        assert!(
            tree.load(std::sync::atomic::Ordering::Relaxed) > 0,
            "the accessibility tree reached the adapter's sink"
        );
        (
            c.w.store.peek(1, TITLE),
            c.w.save_status(1, TITLE).label().to_string(),
        )
    });

    assert!(
        stage.wait_until(Duration::from_secs(20), |s| s.txns.load(Ordering::Relaxed)
            >= 2),
        "transactions arrive"
    );
    assert!(
        stage.settle(Duration::from_millis(200), Duration::from_secs(20)),
        "the scene comes to rest"
    );
    let probe = stage.probe(0).expect("the Stage answers");
    assert!(
        probe
            .visible
            .iter()
            .filter(|(_, l)| *l == Lod::Live)
            .count()
            >= 6,
        "{:?}",
        probe.visible
    );
    let g0 = glyphs(&probe.prims);
    assert_eq!(
        g0,
        6 * (5 + 10) + 5,
        "every card's text was drawn from what Content wrote"
    );

    let frames = stage.status.frames[0].load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        stage.status.frames[0].load(Ordering::Relaxed),
        frames,
        "an idle scene composes nothing"
    );

    stage.send(StageCtl::Focus { item: form });
    stage.send(StageCtl::Key {
        code: 0xff09,
        t_dev: lince_wire::now_ns(),
    });
    for ch in "ab".chars() {
        stage.send(StageCtl::Key {
            code: ch as u32,
            t_dev: lince_wire::now_ns(),
        });
    }
    assert!(
        stage.wait_until(Duration::from_secs(10), |s| s.frames[0]
            .load(Ordering::Relaxed)
            > frames),
        "the keys caused a frame"
    );
    assert!(stage.settle(Duration::from_millis(200), Duration::from_secs(20)));
    let after = stage.probe(0).unwrap();
    assert_eq!(
        glyphs(&after.prims),
        g0 + 4,
        "the field and the card both show the typed text"
    );

    let frames = stage.status.frames[0].load(Ordering::Relaxed);
    stage.send(StageCtl::KeyEvent {
        keysym: 0xff08,
        code: 22,
        pressed: true,
        repeat: false,
        mods: lince_wire::Mods(0),
        text: None,
        t_dev: lince_wire::now_ns(),
    });
    stage.send(StageCtl::Ime {
        ev: lince_wire::ImeEvent::Preedit {
            text: "にほ".into(),
            cursor: Some((6, 6)),
        },
        t_dev: lince_wire::now_ns(),
    });
    stage.send(StageCtl::Ime {
        ev: lince_wire::ImeEvent::Commit {
            text: "日本".into(),
        },
        t_dev: lince_wire::now_ns(),
    });
    stage.send(StageCtl::Resize {
        item: cards[1],
        size: [300.0, 160.0],
    });
    assert!(
        stage.wait_until(Duration::from_secs(10), |s| s.frames[0]
            .load(Ordering::Relaxed)
            > frames),
        "a frame followed"
    );
    assert!(stage.settle(Duration::from_millis(200), Duration::from_secs(20)));
    let resized = stage.probe(0).unwrap();
    assert_eq!(
        glyphs(&resized.prims),
        g0 + 4 + 2,
        "both views show the composed text"
    );

    let report = stage.stop().unwrap();
    let (title, status) = content.join().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
    assert_eq!(title, Value::Text("Card 1a日本".into()));
    assert_eq!(status, "Saving locally…");
}

/// The context switches of this process's thread named `name` (voluntary and not): how often it
/// woke.
fn thread_switches(name: &str) -> Option<u64> {
    for entry in std::fs::read_dir("/proc/self/task").ok()?.flatten() {
        let dir = entry.path();
        if std::fs::read_to_string(dir.join("comm")).ok()?.trim() == name {
            let status = std::fs::read_to_string(dir.join("status")).ok()?;
            let field = |f: &str| {
                status
                    .lines()
                    .find(|l| l.starts_with(f))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0)
            };
            return Some(field("voluntary_ctxt_switches:") + field("nonvoluntary_ctxt_switches:"));
        }
    }
    None
}

/// A terminal on the real Stage with Content's real loop (`05b` §8): a program flooding it for a
/// second is taken once per frame the Stage answers (a 60 Hz output), however much it prints; at
/// rest, Content never wakes.
#[test]
fn a_terminal_is_taken_once_per_frame_and_costs_nothing_at_rest() {
    use lince_content::term::{Cell, Grid, TermShared};
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, _dyn) = lince_wire::channels().unwrap();
    let mut cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    cfg.outputs[0].period_ns = 16_666_667;
    let (stage, grants, term) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        stage
            .add_item(
                ws,
                Pose::flat(10.0, 10.0),
                [380.0, 220.0, 0.0],
                rgba(24, 26, 32, 255),
                Authority::Authored,
            )
            .unwrap()
    })
    .expect("the null host starts");
    let (fg, bg) = (rgba(220, 222, 228, 255), rgba(24, 26, 32, 255));
    let shared = TermShared::new(Grid::new(80, 24, Cell::blank(fg, bg)));
    let s2 = shared.clone();
    let content = std::thread::Builder::new()
        .name("content-term".into())
        .spawn(move || {
            let mut c = Content::new(grants, fonts).expect("content");
            c.w.add_item(
                term,
                "Terminal",
                Rc::new(move |w: &mut World, _, root| {
                    let style = TextStyle {
                        face: 0,
                        size: 13.0,
                        line_height: 1.3,
                        colour: fg,
                    };
                    w.terminal(
                        root,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fill(1.0)),
                        Visual {
                            fill: bg,
                            ..Visual::NONE
                        },
                        s2.clone(),
                        style,
                    );
                }),
            );
            let c = c.run(content_ends, None);
            c.w.term_stats
        })
        .unwrap();
    let print = |g: &mut Grid, row: u16, text: &str| {
        for (i, ch) in text.chars().enumerate().take(80) {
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
    };
    shared.write(|g| print(g, 0, "$ flood"));
    assert!(
        stage.wait_until(Duration::from_secs(20), |s| s.txns.load(Ordering::Relaxed)
            >= 1),
        "the terminal arrives"
    );
    assert!(
        stage.settle(Duration::from_millis(200), Duration::from_secs(20)),
        "the scene comes to rest"
    );

    let txns = stage.status.txns.load(Ordering::Relaxed);
    let t_end = std::time::Instant::now() + Duration::from_secs(1);
    let mut lines = 0u64;
    while std::time::Instant::now() < t_end {
        shared.write(|g| {
            for _ in 0..20 {
                g.scroll_up(1);
                print(
                    g,
                    23,
                    &format!("output line {lines}: the quick brown fox jumps over the lazy dog"),
                );
                lines += 1;
            }
        });
        std::thread::sleep(Duration::from_micros(50));
    }
    assert!(stage.settle(Duration::from_millis(200), Duration::from_secs(20)));
    let during = stage.status.txns.load(Ordering::Relaxed) - txns;
    assert!(lines > 10_000, "a flood: {lines} lines");
    assert!(
        during <= 2 * 62 + 4,
        "about one take per vblank at 60 Hz, not one per write: {during} transactions for {lines} lines"
    );
    assert!(during >= 10, "the flood was drawn as it came: {during}");

    std::thread::sleep(Duration::from_millis(100));
    let (txns, woke) = (
        stage.status.txns.load(Ordering::Relaxed),
        thread_switches("content-term").expect("Content's thread"),
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        stage.status.txns.load(Ordering::Relaxed),
        txns,
        "nothing published at rest"
    );
    let woke = thread_switches("content-term").unwrap() - woke;
    #[cfg(feature = "measure")]
    eprintln!(
        "terminal on the real Stage at 60 Hz: a flood of {lines} lines in a second made {during} transactions; at rest Content woke {woke} times in 500 ms"
    );
    assert!(woke <= 2, "Content woke {woke} times in 500 ms at rest");

    let report = stage.stop().unwrap();
    let stats = content.join().unwrap();
    assert!(
        stats.reads >= 10 && stats.reads <= 66,
        "one take per vblank at most: {stats:?}"
    );
    assert_eq!(report.counters.frames_skipped, 0);
}

/// Content dragged out of the canvas through the real Stage (stage DS-43): a press on a control
/// that can be dragged out, moved past 5 px, becomes a drag the Stage drives (Content asked with
/// `ShellRequest::DragOut`); released over the canvas, it ends as a native drop at the world
/// point under the release, heard by the control and by every component.
#[test]
fn content_is_dragged_out_through_the_real_stage() {
    use lince_content::drag::DragOffer;
    use lince_content::reactive::RtExt;
    use lince_content::world::ShellEvent;
    use lince_stage::stage::PointerCtl;
    use std::sync::{Arc, Mutex};
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, _dyn) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (mut stage, grants, card) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        stage
            .add_item(
                ws,
                Pose::flat(400.0, 240.0),
                [150.0, 50.0, 0.0],
                rgba(40, 44, 60, 255),
                Authority::Authored,
            )
            .unwrap()
    })
    .expect("the null host starts");
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let h2 = heard.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ink = TextStyle {
            face: 0,
            size: 14.0,
            line_height: 1.3,
            colour: rgba(24, 26, 32, 255),
        };
        let h3 = h2.clone();
        c.w.add_item(
            card,
            "Card",
            Rc::new(move |w: &mut World, _, root| {
                let t = w.label(
                    root,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0))
                        .pad(8.0),
                    ink,
                    "Buy milk",
                );
                let h4 = h3.clone();
                w.drag_out(
                    t,
                    Rc::new(|_: &mut World, _| Some(DragOffer::text("Buy milk"))),
                    Some(Rc::new(move |_: &mut World, _, end| {
                        h4.lock().unwrap().push(format!("end {end:?}"))
                    })),
                );
            }),
        );
        let root = c.w.rt.root();
        let h5 = h2.clone();
        c.w.within(root, |w| {
            w.on_shell(Rc::new(move |_: &mut World, ev: &ShellEvent| {
                if let ShellEvent::Dropped { from, at, data } = ev {
                    h5.lock().unwrap().push(format!(
                        "dropped from {from} over {:?} at {:?}: {:?}",
                        at.over_item,
                        at.world,
                        DragOffer::text_of(data)
                    ));
                }
            }))
        });
        c.run(content_ends, None);
    });
    assert!(
        stage.wait_until(Duration::from_secs(20), |s| s.txns.load(Ordering::Relaxed)
            >= 1),
        "the card arrives"
    );
    assert!(
        stage.settle(Duration::from_millis(200), Duration::from_secs(20)),
        "the scene comes to rest"
    );
    let pointer =
        |stage: &mut lince_stage::harness::StageHandle, pos: [f64; 2], kind: PointerCtl| {
            stage.send(StageCtl::Pointer {
                output: 0,
                pos,
                kind,
            })
        };
    pointer(&mut stage, [270.0, 205.0], PointerCtl::Motion);
    pointer(
        &mut stage,
        [270.0, 205.0],
        PointerCtl::Press {
            button: lince_wire::button::LEFT,
        },
    );
    let txns = stage.status.txns.load(Ordering::Relaxed);
    for x in [273.0, 280.0, 290.0] {
        pointer(&mut stage, [x, 205.0], PointerCtl::Motion);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        stage.wait_until(Duration::from_secs(5), |s| s.txns.load(Ordering::Relaxed)
            > txns),
        "Content asked for the drag"
    );
    std::thread::sleep(Duration::from_millis(100));
    pointer(&mut stage, [100.0, 400.0], PointerCtl::Motion);
    pointer(
        &mut stage,
        [100.0, 400.0],
        PointerCtl::Release {
            button: lince_wire::button::LEFT,
        },
    );
    let done = || heard.lock().unwrap().len() >= 2;
    for _ in 0..500 {
        if done() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let got = heard.lock().unwrap().clone();
    assert_eq!(got.len(), 2, "the end and the native drop: {got:?}");
    assert!(
        got[0].starts_with(
            "end Canvas(DropAt { over_item: None, world: [100.0, 400.0], output: 0 })"
        ),
        "{got:?}"
    );
    assert_eq!(
        got[1],
        format!("dropped from {card} over None at [100.0, 400.0]: Some(\"Buy milk\")")
    );
    stage.stop().unwrap();
    content.join().unwrap();
}

/// A field's selected text dragged out through the real Stage (C-114; the Compositor's end-to-end
/// report): a click on the field takes the keyboard, Ctrl+A selects its text, and a press on the
/// selection that travels becomes a drag of the text as a move, which the Stage starts for the
/// programs (`ProgramEv::CanvasDrag`).
#[test]
fn a_fields_selection_is_dragged_out_through_the_real_stage() {
    use lince_stage::stage::PointerCtl;
    use lince_stage::stage::input::ProgramEv;
    use lince_wire::Mods;
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, _dyn) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (mut stage, grants, card) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        stage
            .add_item(
                ws,
                Pose::flat(400.0, 240.0),
                [150.0, 50.0, 0.0],
                rgba(40, 44, 60, 255),
                Authority::Authored,
            )
            .unwrap()
    })
    .expect("the null host starts");
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ink = TextStyle {
            face: 0,
            size: 14.0,
            line_height: 1.3,
            colour: rgba(24, 26, 32, 255),
        };
        c.w.add_item(
            card,
            "Note",
            Rc::new(move |w: &mut World, _, root| {
                let f = w.field(
                    root,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(30.0)),
                    Visual::NONE,
                    ink,
                    FieldBinding::Local,
                    false,
                );
                w.set_field_text(f, "Buy milk");
            }),
        );
        c.run(content_ends, None);
    });
    assert!(
        stage.wait_until(Duration::from_secs(20), |s| s.txns.load(Ordering::Relaxed)
            >= 1),
        "the card arrives"
    );
    assert!(
        stage.settle(Duration::from_millis(200), Duration::from_secs(20)),
        "the scene comes to rest"
    );
    let pointer =
        |stage: &mut lince_stage::harness::StageHandle, pos: [f64; 2], kind: PointerCtl| {
            stage.send(StageCtl::Pointer {
                output: 0,
                pos,
                kind,
            })
        };
    let on_text = [265.0, 205.0];
    pointer(&mut stage, on_text, PointerCtl::Motion);
    pointer(
        &mut stage,
        on_text,
        PointerCtl::Press {
            button: lince_wire::button::LEFT,
        },
    );
    pointer(
        &mut stage,
        on_text,
        PointerCtl::Release {
            button: lince_wire::button::LEFT,
        },
    );
    assert!(
        stage.settle(Duration::from_millis(100), Duration::from_secs(20)),
        "the click is taken"
    );
    let txns = stage.status.txns.load(Ordering::Relaxed);
    for pressed in [true, false] {
        stage.send(StageCtl::KeyEvent {
            keysym: 0x61,
            code: 30,
            pressed,
            repeat: false,
            mods: Mods(Mods::CTRL),
            text: None,
            t_dev: lince_wire::now_ns(),
        });
    }
    assert!(
        stage.wait_until(Duration::from_secs(5), |s| s.txns.load(Ordering::Relaxed)
            > txns),
        "Ctrl+A selected the text"
    );
    assert!(
        stage.settle(Duration::from_millis(100), Duration::from_secs(20)),
        "the selection drawn"
    );
    pointer(
        &mut stage,
        on_text,
        PointerCtl::Press {
            button: lince_wire::button::LEFT,
        },
    );
    for k in 1..=4 {
        pointer(
            &mut stage,
            [on_text[0] + 3.0 * f64::from(k), on_text[1]],
            PointerCtl::Motion,
        );
    }
    let started = |s: &lince_stage::stage::StageStatus| {
        s.program_input
            .lock()
            .unwrap()
            .iter()
            .any(|p| matches!(p.ev, ProgramEv::CanvasDrag { .. }))
    };
    assert!(
        stage.wait_until(Duration::from_secs(5), started),
        "the selection's drag started for the programs"
    );
    pointer(
        &mut stage,
        [100.0, 400.0],
        PointerCtl::Release {
            button: lince_wire::button::LEFT,
        },
    );
    stage.stop().unwrap();
    content.join().unwrap();
}

/// Content dragged into a program window ends when the program finishes (stage DS-65, C-106): a
/// copy leaves the card where it is; a move the offer allowed reaches the control as `Moved`, and
/// the card removes itself, so the Stage drops it.
#[test]
fn content_moved_into_a_program_is_removed_and_a_copy_stays() {
    use lince_content::drag::{DragEnd, DragOffer};
    use lince_stage::stage::PointerCtl;
    use lince_stage::stage::proto::SurfaceCtl;
    use lince_stage::surfaces::TreeSurface;
    use lince_wire::DropAction;
    use std::sync::{Arc, Mutex, mpsc};
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, _dyn) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (mut stage, grants, (ws, card)) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        (
            ws,
            stage
                .add_item(
                    ws,
                    Pose::flat(400.0, 240.0),
                    [150.0, 50.0, 0.0],
                    rgba(40, 44, 60, 255),
                    Authority::Authored,
                )
                .unwrap(),
        )
    })
    .expect("the null host starts");
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: ws,
        pose: Pose::flat(650.0, 90.0),
        size: [200.0, 100.0],
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [200.0, 100.0],
        }],
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(10))
        .expect("reply")
        .expect("a window");
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let h2 = heard.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ink = TextStyle {
            face: 0,
            size: 14.0,
            line_height: 1.3,
            colour: rgba(24, 26, 32, 255),
        };
        let h3 = h2.clone();
        c.w.add_item(
            card,
            "Card",
            Rc::new(move |w: &mut World, _, root| {
                let t = w.label(
                    root,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0))
                        .pad(8.0),
                    ink,
                    "Buy milk",
                );
                let h4 = h3.clone();
                w.drag_out(
                    t,
                    Rc::new(|_: &mut World, _| Some(DragOffer::text("Buy milk").moving())),
                    Some(Rc::new(move |w: &mut World, _, end| {
                        h4.lock().unwrap().push(format!("end {end:?}"));
                        if end == DragEnd::Moved {
                            w.remove(&[card]);
                        }
                    })),
                );
            }),
        );
        c.run(content_ends, None);
    });
    assert!(
        stage.wait_until(Duration::from_secs(20), |s| s.txns.load(Ordering::Relaxed)
            >= 1),
        "the card arrives"
    );
    assert!(
        stage.settle(Duration::from_millis(200), Duration::from_secs(20)),
        "the scene comes to rest"
    );
    let pointer =
        |stage: &mut lince_stage::harness::StageHandle, pos: [f64; 2], kind: PointerCtl| {
            stage.send(StageCtl::Pointer {
                output: 0,
                pos,
                kind,
            })
        };
    let item_box = |stage: &mut lince_stage::harness::StageHandle| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox {
            item: card,
            reply: tx,
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("the Stage answers")
    };
    let wait_heard = |n: usize| {
        for _ in 0..500 {
            if heard.lock().unwrap().len() >= n {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        heard.lock().unwrap().clone()
    };
    let drag = |stage: &mut lince_stage::harness::StageHandle, action: DropAction| {
        pointer(stage, [270.0, 205.0], PointerCtl::Motion);
        pointer(
            stage,
            [270.0, 205.0],
            PointerCtl::Press {
                button: lince_wire::button::LEFT,
            },
        );
        let txns = stage.status.txns.load(Ordering::Relaxed);
        for x in [273.0, 280.0, 290.0] {
            pointer(stage, [x, 205.0], PointerCtl::Motion);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            stage.wait_until(Duration::from_secs(5), |s| s.txns.load(Ordering::Relaxed)
                > txns),
            "Content asked for the drag"
        );
        std::thread::sleep(Duration::from_millis(100));
        pointer(stage, [640.0, 80.0], PointerCtl::Motion);
        pointer(stage, [650.0, 90.0], PointerCtl::Motion);
        pointer(
            stage,
            [650.0, 90.0],
            PointerCtl::Release {
                button: lince_wire::button::LEFT,
            },
        );
        stage.send(StageCtl::CanvasDragFinished {
            action: Some(action),
        });
    };
    drag(&mut stage, DropAction::Copy);
    let got = wait_heard(1);
    assert_eq!(got, vec!["end Copied".to_string()]);
    assert!(item_box(&mut stage).is_some(), "a copy leaves the card");
    assert!(
        stage.settle(Duration::from_millis(200), Duration::from_secs(20)),
        "at rest again"
    );
    drag(&mut stage, DropAction::Move);
    let got = wait_heard(2);
    assert_eq!(got, vec!["end Copied".to_string(), "end Moved".to_string()]);
    let mut gone = false;
    for _ in 0..500 {
        if item_box(&mut stage).is_none() {
            gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(gone, "a move removes the card");
    stage.stop().unwrap();
    content.join().unwrap();
}

/// Builds come nearest the view's centre first (C-60 with stage DS-22): the Stage sends a view
/// pass's demands sorted by distance from the camera's centre, and Content builds a burst of Live
/// demands in that order. A grid of 45 cards appearing at once is built from the centre outwards.
#[test]
fn a_burst_of_cards_is_built_from_the_views_centre_outwards() {
    use std::sync::{Arc, Mutex};
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, _dyn) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (stage, grants, cards) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        let mut cards = Vec::new();
        for r in 0..5 {
            for c in 0..9 {
                let at = [
                    400.0 + (c as f64 - 4.0) * 90.0,
                    240.0 + (r as f64 - 2.0) * 70.0,
                ];
                let id = stage
                    .add_item(
                        ws,
                        Pose::flat(at[0], at[1]),
                        [40.0, 30.0, 0.0],
                        rgba(40, 44, 60, 255),
                        Authority::Authored,
                    )
                    .unwrap();
                cards.push((id, at));
            }
        }
        cards
    })
    .expect("the null host starts");
    let built: Arc<Mutex<Vec<u32>>> = Arc::default();
    let b2 = built.clone();
    let ids: Vec<u32> = cards.iter().map(|c| c.0).collect();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ink = TextStyle {
            face: 0,
            size: 12.0,
            line_height: 1.3,
            colour: rgba(24, 26, 32, 255),
        };
        for id in ids {
            let b3 = b2.clone();
            c.w.add_item(
                id,
                &format!("Card {id}"),
                Rc::new(move |w: &mut World, item, root| {
                    b3.lock().unwrap().push(item);
                    w.label(
                        root,
                        LayoutStyle::default().pad(4.0),
                        ink,
                        &format!("Card {item}"),
                    );
                }),
            );
        }
        c.run(content_ends, None);
    });
    for _ in 0..1000 {
        if built.lock().unwrap().len() >= cards.len() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let order = built.lock().unwrap().clone();
    stage.stop().unwrap();
    content.join().unwrap();
    assert_eq!(order.len(), cards.len(), "every card built");
    let dist = |id: u32| {
        let at = cards.iter().find(|c| c.0 == id).unwrap().1;
        ((at[0] - 400.0).powi(2) + (at[1] - 240.0).powi(2)).sqrt()
    };
    let d: Vec<f64> = order.iter().map(|&id| dist(id)).collect();
    assert_eq!(d[0], 0.0, "the centre's card first: {d:?}");
    assert!(
        d.windows(2).all(|p| p[0] <= p[1] + 1e-6),
        "from the centre outwards: {d:?}"
    );
}
