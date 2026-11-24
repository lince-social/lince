//! Content through the test protocol and the stage double (`02f` §16.2, `05s` E2, E4, E6).

use lince_content::harness::{headless_content, StageDouble, Unreadable, Wait};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::RtExt;
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{rgba, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::{button, FontDb, Lod, Mods, NodeRef, PointerKind, PointerSource, UiEvent};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"));

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1280.0, 800.0])
}

fn ink(size: f32) -> TextStyle {
    TextStyle { face: 0, size, line_height: 1.3, colour: rgba(20, 22, 28, 255) }
}

fn panel() -> Visual {
    Visual { fill: rgba(250, 250, 252, 255), ..Visual::NONE }
}

/// A press acts on the control that was displayed, or on nothing; its release goes with it
/// (C12.3, the `05s` E4 check).
#[test]
fn a_press_on_replaced_content_acts_on_nothing() {
    let mut d = double();
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    d.w().add_item(1, "Buttons", Rc::new(move |w: &mut World, _, root| {
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(8.0), panel());
        let b = w.label(col, LayoutStyle::default().pad(4.0), ink(14.0), "Press me");
        let h = h.clone();
        w.on_click(b, Action::Fn(Rc::new(move |_, _| h.set(h.get() + 1))));
        w.semantics(b, Semantics { role: Role::Button, ..Default::default() });
    }));
    d.place(1, [0.0, 0.0], [200.0, 100.0], Lod::Live);
    d.pump();
    d.attach();
    d.click(Role::Button, "Press me").unwrap();
    assert_eq!(hits.get(), 1, "a press on what is displayed acts");
    // What the Stage saw: the region under the pointer, with its binding generation.
    let n = d.find(Role::Button, "Press me").unwrap();
    let r = d.node_rect(n).unwrap();
    let (item, node, seen_gen, local, _) = d.hit([r[0] + 4.0, r[1] + 4.0]).unwrap();
    // Content replaces the control's action before the press arrives.
    let h2 = hits.clone();
    d.w().on_click(n, Action::Fn(Rc::new(move |_, _| h2.set(h2.get() + 100))));
    d.pump();
    d.send(UiEvent::Pointer { seq: 100, source: PointerSource::Mouse, item, node, bind_gen: seen_gen, kind: PointerKind::Press { button: button::LEFT, clicks: 1 }, local, mods: Mods(0), pen: None, time: 0 });
    d.send(UiEvent::Pointer { seq: 101, source: PointerSource::Mouse, item, node, bind_gen: seen_gen, kind: PointerKind::Release { button: button::LEFT }, local, mods: Mods(0), pen: None, time: 0 });
    d.pump();
    assert_eq!(hits.get(), 1, "the press and its release were dropped: the control was rebound");
    assert_eq!(d.c.w.stats.presses_dropped, 1);
    // A disposed node: the same.
    d.w().release_item(1);
    d.pump();
    d.send(UiEvent::Pointer { seq: 102, source: PointerSource::Mouse, item, node: NodeRef(n), bind_gen: seen_gen + 1, kind: PointerKind::Press { button: button::LEFT, clicks: 1 }, local, mods: Mods(0), pen: None, time: 0 });
    d.pump();
    assert_eq!(hits.get(), 1);
    assert_eq!(d.c.w.stats.presses_dropped, 2);
}

/// A recycled list row shows another row: a press aimed at its old content does not land on it.
#[test]
fn a_press_on_a_recycled_row_acts_on_nothing() {
    let mut d = double();
    let clicked = Rc::new(Cell::new(u32::MAX));
    let c2 = clicked.clone();
    d.w().add_item(1, "List", Rc::new(move |w: &mut World, _, root| {
        let c3 = c2.clone();
        let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let row = w.owner_node(list, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fixed(24.0)), Visual::NONE);
            w.bound_label(row, LayoutStyle::default(), ink(13.0), move |w| format!("row {}", w.get(index)).into());
            let c4 = c3.clone();
            w.on_click(row, Action::Fn(Rc::new(move |w, _| c4.set(w.peek(index).unwrap_or(0)))));
            w.semantics(row, Semantics { role: Role::ListItem, ..Default::default() });
            row
        });
        w.list(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), panel(), ListDef { count: 10_000, row_h: 24.0, estimate: None }, build);
    }));
    d.place(1, [0.0, 0.0], [300.0, 240.0], Lod::Live);
    d.pump();
    d.attach();
    let (item, node, seen_gen, local, _) = d.hit([20.0, 12.0]).unwrap();
    // Scroll far: every row is recycled to another index.
    for _ in 0..50 {
        d.wheel([20.0, 100.0], 480.0);
        d.pump();
    }
    d.send(UiEvent::Pointer { seq: 500, source: PointerSource::Mouse, item, node, bind_gen: seen_gen, kind: PointerKind::Press { button: button::LEFT, clicks: 1 }, local, mods: Mods(0), pen: None, time: 0 });
    d.send(UiEvent::Pointer { seq: 501, source: PointerSource::Mouse, item, node, bind_gen: seen_gen, kind: PointerKind::Release { button: button::LEFT }, local, mods: Mods(0), pen: None, time: 0 });
    d.pump();
    assert_eq!(clicked.get(), u32::MAX, "the stale press did not act on the recycled row");
    // A fresh press on what is displayed acts on the row now shown.
    assert!(d.click_at([20.0, 12.0]));
    let top = (d.scroll_offset(1, d.c.w.rows.inner[*d.c.w.lists.keys().next().unwrap() as usize]).unwrap() / 24.0) as u32;
    assert_eq!(clicked.get(), top);
    assert_eq!(d.stats.blank_frames, 0, "scrolling never showed an unpainted strip");
}

/// Rows of a measured list turn out taller than estimated above the viewport: what the user
/// reads does not move (`05e` §8, the `05s` E2 check: no anchor drift).
#[test]
fn measured_rows_above_the_viewport_do_not_move_what_is_read() {
    let mut d = double();
    d.w().add_item(1, "Thread", Rc::new(|w: &mut World, _, root| {
        let build: RowBuilder = Rc::new(|w: &mut World, list: NodeIdx, index| {
            let row = w.owner_node(list, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit).pad(4.0), Visual::NONE);
            w.bound_label(row, LayoutStyle::default().w(Sizing::Fill(1.0)), ink(13.0), move |w| {
                let i = w.get(index);
                // One to four lines in a 200 px row.
                let words = 3 + (i * 7) % 30;
                (0..words).map(|k| if k == 0 { format!("message {i}") } else { "word".to_string() }).collect::<Vec<_>>().join(" ").into()
            });
            w.semantics(row, Semantics { role: Role::ListItem, ..Default::default() });
            row
        });
        let est = |_: u32| 20.0;
        w.list(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), panel(), ListDef { count: 5_000, row_h: 20.0, estimate: Some(&est) }, build);
    }));
    d.place(1, [0.0, 0.0], [200.0, 300.0], Lod::Live);
    d.pump();
    d.attach();
    let list = *d.c.w.lists.keys().next().unwrap();
    let slot = d.c.w.rows.inner[list as usize];
    let top_of = |d: &mut StageDouble, i: usize| -> f32 {
        match &mut d.c.w.lists.get_mut(&list).unwrap().extents {
            lince_content::list::Extents::Measured { tree, .. } => tree.offset_of(i),
            _ => unreachable!(),
        }
    };
    let index_at = |d: &mut StageDouble, y: f32| -> usize {
        match &mut d.c.w.lists.get_mut(&list).unwrap().extents {
            lince_content::list::Extents::Measured { tree, .. } => tree.index_at(y),
            _ => unreachable!(),
        }
    };
    // Jump far down by the estimates, then read upwards into rows never measured.
    d.w().list_scroll_to(list, 3_000);
    d.pump();
    // A jump past the painted range shows the background for at most a frame, counted (`02c`
    // §6.2: the Stage never waits); reading by wheel afterwards shows none.
    let jump_blank = d.stats.blank_frames;
    assert!(jump_blank <= 1, "{jump_blank}");
    for step in 0..30 {
        d.wheel([50.0, 150.0], -400.0);
        // The first row below the top of the viewport, by the Stage's offset, before Content
        // measures anything: where it is relative to the viewport's top.
        let off = d.scroll_offset(1, slot).unwrap();
        let next = index_at(&mut d, off) + 1;
        let rel_before = top_of(&mut d, next) - off;
        d.pump();
        let off2 = d.scroll_offset(1, slot).unwrap();
        let rel_after = top_of(&mut d, next) - off2;
        assert!((rel_after - rel_before).abs() < 0.5, "step {step}: row {next} moved on screen: {rel_before} → {rel_after}");
    }
    let moved_total = d.c.w.lists[&list].stats.adjusts;
    assert!(moved_total > 0, "adjustments happened");
    assert_eq!(d.stats.blank_frames, jump_blank, "no blank strip while reading");
}

/// The "readable" definition rejects missing, transparent, covered and clipped text by name.
#[test]
fn readable_rejects_the_named_failures() {
    let mut d = double();
    d.w().add_item(1, "Labels", Rc::new(|w: &mut World, _, root| {
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(8.0).gap(8.0), panel());
        let a = w.label(col, LayoutStyle::default(), ink(14.0), "Readable text");
        w.semantics(a, Semantics { role: Role::Label, ..Default::default() });
        let b = w.label(col, LayoutStyle::default(), TextStyle { colour: 0, ..ink(14.0) }, "Transparent text");
        w.semantics(b, Semantics { role: Role::Label, ..Default::default() });
        let c = w.label(col, LayoutStyle::default(), TextStyle { colour: rgba(248, 248, 250, 255), ..ink(14.0) }, "Faint text");
        w.semantics(c, Semantics { role: Role::Label, ..Default::default() });
        // A label with an opaque box drawn above it.
        let stack = w.node(col, NodeKind::Box, LayoutStyle { dir: lince_content::style::Dir::Free, ..LayoutStyle::default() }.w(Sizing::Fixed(200.0)).h(Sizing::Fixed(24.0)), Visual::NONE);
        let e = w.label(stack, LayoutStyle::default(), ink(14.0), "Covered text");
        w.semantics(e, Semantics { role: Role::Label, ..Default::default() });
        w.node(stack, NodeKind::Box, LayoutStyle::default().fixed(200.0, 24.0), Visual { fill: rgba(90, 90, 90, 255), ..Visual::NONE });
        // A label clipped by a box too small for it.
        let clip = w.node(col, NodeKind::Box, LayoutStyle::default().fixed(200.0, 6.0).clip(), Visual::NONE);
        let f = w.label(clip, LayoutStyle::default(), ink(14.0), "Clipped text");
        w.semantics(f, Semantics { role: Role::Label, ..Default::default() });
        let g = w.label(col, LayoutStyle::default(), ink(14.0), "");
        w.semantics(g, Semantics { role: Role::Label, name: Some("Empty".into()), ..Default::default() });
    }));
    d.place(1, [10.0, 10.0], [300.0, 260.0], Lod::Live);
    d.pump();
    d.attach();
    let check = |d: &mut StageDouble, name: &str| {
        let n = d.find(Role::Label, name).unwrap_or_else(|| panic!("{name}"));
        d.readable(n).verdict
    };
    assert_eq!(check(&mut d, "Readable text"), Ok(()));
    assert_eq!(check(&mut d, "Transparent text"), Err(Unreadable::Transparent));
    assert_eq!(check(&mut d, "Faint text"), Err(Unreadable::Transparent), "contrast under 3.0 counts as transparent");
    assert_eq!(check(&mut d, "Covered text"), Err(Unreadable::Covered));
    assert_eq!(check(&mut d, "Clipped text"), Err(Unreadable::Clipped));
    assert_eq!(check(&mut d, "Empty"), Err(Unreadable::Missing));
}

/// A user resize is a new size serial; content answers for it. A card whose title wraps asks for
/// its natural size and gets it (`05e` §6).
#[test]
fn size_serials_and_natural_sizes() {
    let mut d = double();
    let title = d.w().signal("Short".to_string());
    d.w().add_item(1, "Card", Rc::new(move |w: &mut World, _, root| {
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit).pad(12.0), panel());
        let t = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), ink(16.0), move |w| w.get(title).into());
        w.semantics(t, Semantics { role: Role::Label, name: Some("title".into()), ..Default::default() });
    }));
    d.w().set_root_style(1, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit), Visual::NONE);
    d.place(1, [0.0, 0.0], [200.0, 400.0], Lod::Live);
    d.pump();
    d.w().set_root_style(1, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit), Visual::NONE);
    d.pump();
    let h1 = d.items[&1].size[1];
    assert!(h1 < 60.0, "the card took its natural height: {h1}");
    let serial = d.items[&1].serial;
    d.w().set(title, "A much longer title that wraps onto several lines in a narrow card".to_string());
    d.pump();
    let h2 = d.items[&1].size[1];
    assert!(h2 > h1 + 15.0, "the card grew by itself and the placement followed: {h1} → {h2}");
    assert!(d.items[&1].serial > serial, "a new size serial was configured");
    d.resize(1, [400.0, 400.0]);
    d.pump();
    assert!(d.items[&1].size[1] < h2, "wider, so fewer lines");
}

/// Live demand that ends releases the presentation after its grace; everything it owned goes,
/// and its slots and ranges come back through the free ring.
#[test]
fn releasing_an_item_returns_everything() {
    let mut d = double();
    d.w().add_item(1, "Form", Rc::new(|w: &mut World, _, root| {
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(8.0), panel());
        for k in 0..20 {
            w.label(col, LayoutStyle::default(), ink(13.0), &format!("line {k}"));
        }
        let f = w.field(col, LayoutStyle::default().w(Sizing::Fill(1.0)), panel(), ink(14.0), lince_content::world::FieldBinding::Local, false);
        w.semantics(f, Semantics { role: Role::TextInput, name: Some("Name".into()), ..Default::default() });
    }));
    let free0 = d.c.w.enc.alloc.free_prims();
    let live0 = d.c.w.rt.live();
    d.place(1, [0.0, 0.0], [300.0, 600.0], Lod::Live);
    d.pump();
    assert!(d.c.w.enc.alloc.free_prims() < free0);
    assert!(d.c.w.rows.len() > 20);
    d.demand(1, Lod::Summary);
    d.pump();
    assert!(d.c.w.items[&1].is_live(), "still live during the grace");
    // The grace runs out.
    d.c.w.items.get_mut(&1).unwrap().release_at = Some(0);
    d.send(UiEvent::Demand { item: 1, level: Lod::Summary, scale: 1.0 });
    d.pump();
    d.pump();
    assert!(!d.c.w.items[&1].is_live());
    assert_eq!(d.c.w.rows.len(), 0, "no row survives");
    let live = d.c.w.rt.live();
    assert_eq!((live.comps, live.listeners), (live0.comps, live0.listeners), "no computation or listener survives");
    // Only the summary chunk is left in the arena.
    let summary = d.items[&1].summary.map_or(0, |r| r.count as u64);
    assert_eq!(d.c.w.enc.alloc.free_prims(), free0 - summary, "every Live range came back");
    let _ = Wait::Absent(Role::TextInput, "Name".into());
}

/// An Area's write is an ordinary Record edit: shown at once, sent as one edit, and its receipt
/// goes back to Dynamics; a refused write is reverted and reported as not accepted (R22).
#[test]
fn area_writes_go_through_the_store_and_their_receipts_go_back() {
    use lince_content::bus::{Body, Envelope, MutationOk, Patch, Receipt, Request, Value};
    const QUANTITY_FIELD: u32 = 3;
    use lince_wire::dynamics::{Change, Decimal, DynContentEvent, QuantityOp};
    use lince_wire::DynCmd;
    let mut d = double();
    d.w().schema = lince_content::bus::FieldCatalogue::new(&[("head", 1), ("body", 2), ("quantity", QUANTITY_FIELD)]);
    d.w().store_patch(&Patch { record: 9, rev: 1, field: QUANTITY_FIELD, value: Value::Int(-1) });
    let write = |q: i64| DynContentEvent::Write { world: 1, tick: 7, row: 3, change: Change { record: 9, quantity: Some(QuantityOp::Set(Decimal::int(q))), assert: vec!["review".into()], retract: vec!["todo".into()], assign: vec![], unassign: vec![], fired: vec![] } };
    d.c.dynamics(write(-4));
    assert_eq!(d.c.w.store.peek(9, QUANTITY_FIELD), Value::Int(-4), "shown at once");
    let id = match d.c.w.store.out.last() {
        Some(Request::Change { id, record: 9, quantity: Some((_, Value::Int(-4))), assert, .. }) if &*assert[0] == "review" => *id,
        other => panic!("{other:?}"),
    };
    assert_eq!(d.c.w.save_status(9, QUANTITY_FIELD).label(), "Saving locally…");
    d.c.bus.push_back(Envelope { stamp: 1, body: Body::Receipt(Receipt::MutationJournaled { id }) });
    d.pump();
    assert_eq!(d.c.w.save_status(9, QUANTITY_FIELD).label(), "Saved locally · syncing…");
    d.c.bus.push_back(Envelope { stamp: 1, body: Body::Receipt(Receipt::Mutation { id, result: Ok(MutationOk { record_rev: 2, warnings: vec![] }) }) });
    d.pump();
    assert_eq!(d.c.w.save_status(9, QUANTITY_FIELD).label(), "Saved");
    assert!(matches!(d.c.w.dyn_out.as_slice(), [DynCmd::Receipt { world: 1, record: 9, accepted: true }]));
    d.c.w.dyn_out.clear();
    d.c.dynamics(write(5));
    let id = match d.c.w.store.out.last() {
        Some(Request::Change { id, .. }) => *id,
        other => panic!("{other:?}"),
    };
    d.c.bus.push_back(Envelope { stamp: 2, body: Body::Receipt(Receipt::Mutation { id, result: Err("Refused by a rule".into()) }) });
    d.pump();
    assert_eq!(d.c.w.store.peek(9, QUANTITY_FIELD), Value::Int(-4), "the refused write is reverted at once");
    assert_eq!(d.c.w.save_status(9, QUANTITY_FIELD).label(), "Refused by a rule", "the error is the field's state");
    assert!(matches!(d.c.w.dyn_out.as_slice(), [DynCmd::Receipt { world: 1, record: 9, accepted: false }]));
}
