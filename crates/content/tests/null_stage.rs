//! Content and the real Stage together, with no GPU (the Stage's null host, stage D-60).
//!
//! Content runs its real loop over the wire rings on its own thread. What this shows: demand
//! and sizes reach Content; cards built from one template are drawn by the Stage from the prims
//! Content wrote into the plain arena; a key typed through the Stage (text composed there)
//! edits a field and the card showing the same Record field; an idle scene composes nothing.

use lince_content::bus::{Body, Envelope, Patch, Value};
use lince_content::content::Content;
use lince_content::rows::{NodeKind, Role, Semantics};
use lince_content::style::{rgba, LayoutStyle, Sizing, TextStyle, Visual};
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
    prims.iter().filter(|p| p.kind_bits() == Kind::Glyph as u32).count()
}

#[test]
fn content_and_the_real_stage_without_a_gpu() {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, _dyn) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig { fonts: Some(fonts.clone()), ..NullStageConfig::default() };
    // One 800 × 480 output: six cards of 240 × 140 at zoom 1, and a form.
    let (mut stage, grants, (cards, form)) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        let cards: Vec<u32> = (0..6).map(|k| stage.add_item(ws, Pose::flat(10.0 + (k % 3) as f64 * 260.0, 10.0 + (k / 3) as f64 * 160.0), [120.0, 70.0, 0.0], rgba(40, 44, 60, 255), Authority::Authored).unwrap()).collect();
        let form = stage.add_item(ws, Pose::flat(10.0, 340.0), [380.0, 60.0, 0.0], rgba(40, 44, 60, 255), Authority::Authored).unwrap();
        (cards, form)
    })
    .expect("the null host starts");

    let card_ids = cards.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let w = &mut c.w;
        let ink = TextStyle { face: 0, size: 14.0, line_height: 1.3, colour: rgba(24, 26, 32, 255) };
        let mut t = w.template("card");
        let frame = t.node(None, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(10.0).gap(4.0), Visual { fill: rgba(250, 250, 252, 255), radius: 6.0, ..Visual::NONE });
        t.field_text(frame, LayoutStyle::default().w(Sizing::Fill(1.0)), ink, TITLE, "");
        t.label(frame, LayoutStyle::default(), TextStyle { colour: rgba(100, 104, 116, 255), ..ink }, "quantity −1");
        let tpl = t.compile();
        for (k, &id) in card_ids.iter().enumerate() {
            let rec = k as u64 + 1;
            w.store_patch(&Patch { record: rec, rev: 1, field: TITLE, value: Value::Text(format!("Card {rec}").into()) });
            w.add_item(id, &format!("Card {rec}"), Rc::new(move |w: &mut World, _, root| {
                w.instantiate(tpl, root, rec);
            }));
        }
        w.add_item(form, "Form", Rc::new(move |w: &mut World, _, root| {
            let f = w.field(root, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0), Visual { fill: rgba(255, 255, 255, 255), ..Visual::NONE }, ink, FieldBinding::Cell { record: 1, field: TITLE }, false);
            w.semantics(f, Semantics { role: Role::TextInput, name: Some("Title".into()), ..Default::default() });
            let _ = NodeKind::Box;
        }));
        c.bus.push_back(Envelope { stamp: 1, body: Body::Summary { record: 1, title: "Card 1".into(), rev: 1 } });
        // The bus: envelopes in through a ring that wakes Content, requests out to a sink.
        let (mut bus_tx, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let r2 = requests.clone();
        bus_tx.send(Envelope { stamp: 2, body: Body::Summary { record: 2, title: "Card 2".into(), rev: 1 } });
        let acks = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let tree = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let t2 = tree.clone();
        let bus = lince_content::bus::BusEnds {
            rx: bus_rx,
            req: Box::new(move |r| r2.lock().unwrap().push(r)),
            acked: Some(std::sync::Arc::new(move |_, rev| acks.store(rev, std::sync::atomic::Ordering::Relaxed))),
            access: Some(Box::new(move |u: accesskit::TreeUpdate| { t2.fetch_add(u.nodes.len() as u64, std::sync::atomic::Ordering::Relaxed); })),
            access_actions: None,
        };
        let c = c.run(content_ends, Some(bus));
        assert!(requests.lock().unwrap().iter().any(|r| matches!(r, lince_content::bus::Request::TextOps { record: 1, .. })), "the typed text left for the backend");
        assert!(tree.load(std::sync::atomic::Ordering::Relaxed) > 0, "the accessibility tree reached the adapter's sink");
        // Content's state stays on its thread; only facts come back.
        (c.w.store.peek(1, TITLE), c.w.save_status(1, TITLE).label().to_string())
    });

    // Six cards and the form arrive Live; the Stage draws them from Content's prims.
    assert!(stage.wait_until(Duration::from_secs(20), |s| s.txns.load(Ordering::Relaxed) >= 2), "transactions arrive");
    assert!(stage.settle(Duration::from_millis(200), Duration::from_secs(20)), "the scene comes to rest");
    let probe = stage.probe(0).expect("the Stage answers");
    assert!(probe.visible.iter().filter(|(_, l)| *l == Lod::Live).count() >= 6, "{:?}", probe.visible);
    let g0 = glyphs(&probe.prims);
    // Per card "Card N" (5 glyphs with ink; the space has none) and "quantity −1" (10); the
    // form's field shows "Card 1" (5).
    assert_eq!(g0, 6 * (5 + 10) + 5, "every card's text was drawn from what Content wrote");

    // Idle: nothing is composed while nothing changes.
    let frames = stage.status.frames[0].load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(stage.status.frames[0].load(Ordering::Relaxed), frames, "an idle scene composes nothing");

    // Focus the form; Tab enters its field; typed keys edit the field and card 1's title.
    stage.send(StageCtl::Focus { item: form });
    stage.send(StageCtl::Key { code: 0xff09, t_dev: lince_wire::now_ns() });
    for ch in "ab".chars() {
        stage.send(StageCtl::Key { code: ch as u32, t_dev: lince_wire::now_ns() });
    }
    assert!(stage.wait_until(Duration::from_secs(10), |s| s.frames[0].load(Ordering::Relaxed) > frames), "the keys caused a frame");
    assert!(stage.settle(Duration::from_millis(200), Duration::from_secs(20)));
    let after = stage.probe(0).unwrap();
    // Two more glyphs in the field and two more in card 1's title: one cell, two views.
    assert_eq!(glyphs(&after.prims), g0 + 4, "the field and the card both show the typed text");

    // Keys with their keysym and the Stage's text: Backspace removes "b".
    let frames = stage.status.frames[0].load(Ordering::Relaxed);
    stage.send(StageCtl::KeyEvent { keysym: 0xff08, code: 22, pressed: true, repeat: false, mods: lince_wire::Mods(0), text: None, t_dev: lince_wire::now_ns() });
    // An input method composes and commits "日本" through the Stage, in order with keys.
    stage.send(StageCtl::Ime { ev: lince_wire::ImeEvent::Preedit { text: "にほ".into(), cursor: Some((6, 6)) }, t_dev: lince_wire::now_ns() });
    stage.send(StageCtl::Ime { ev: lince_wire::ImeEvent::Commit { text: "日本".into() }, t_dev: lince_wire::now_ns() });
    // A user resize of card 2: a new size serial and a Configure; the card is laid out again.
    stage.send(StageCtl::Resize { item: cards[1], size: [300.0, 160.0] });
    assert!(stage.wait_until(Duration::from_secs(10), |s| s.frames[0].load(Ordering::Relaxed) > frames), "a frame followed");
    assert!(stage.settle(Duration::from_millis(200), Duration::from_secs(20)));
    let resized = stage.probe(0).unwrap();
    // "Card 1a日本" in the field and on card 1: −1 + 2 glyphs each.
    // Backspace −1 and "日本" +2, in each of the two views.
    assert_eq!(glyphs(&resized.prims), g0 + 4 + 2, "both views show the composed text");

    let report = stage.stop().unwrap();
    let (title, status) = content.join().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
    assert_eq!(title, Value::Text("Card 1a日本".into()));
    assert_eq!(status, "Saving locally…");
}
