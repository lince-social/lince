//! Content through the test protocol and the stage double (`02f` §16.2, `05s` E2, E4, E6).

use lince_content::harness::{StageDouble, Unreadable, Wait, headless_content};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::RtExt;
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::{FontDb, Lod, Mods, NodeRef, PointerKind, PointerSource, UiEvent, button};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1280.0, 800.0])
}

fn ink(size: f32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: 1.3,
        colour: rgba(20, 22, 28, 255),
    }
}

fn panel() -> Visual {
    Visual {
        fill: rgba(250, 250, 252, 255),
        ..Visual::NONE
    }
}

/// A large scrolling project can run out of primitive space halfway
/// through a turn. No input is needed to repaint it after the grant.
#[test]
fn a_block_grant_restores_every_section_in_its_original_slot() {
    let mut d = double();
    let reserved = d.w().enc.alloc.alloc(lince_wire::gpu::BLOCK_PRIMS).unwrap();
    d.w().add_item(
        1,
        "Project",
        Rc::new(|w: &mut World, _, root| {
            let body = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column().w(Sizing::Fill(1.)).h(Sizing::Fill(1.)).scroll_y(),
                Visual::NONE,
            );
            for name in ["Project", "Bench", "History"] {
                let section = w.owner_node(body, NodeKind::Box, LayoutStyle::column(), panel());
                w.label(section, LayoutStyle::default(), ink(14.), name);
            }
        }),
    );
    d.place(1, [0., 0.], [480., 360.], Lod::Live);
    d.pump();
    let w = &d.c.w;
    let live = &w.items[&1];
    let shown = &d.items[&1];
    assert_eq!(w.enc.stats.blocks_requested, 1);
    assert_eq!(live.chunks.len(), shown.chunks.len());
    assert!(shown.summary.is_some_and(|r| r.count > 0));
    let mut painted = 0;
    for (&owner, &range) in live.chunks.iter().zip(&shown.chunks) {
        assert_eq!(w.owners[&owner].chunk, Some(range));
        if range.count > 0 {
            assert_eq!(range.block, 1);
            painted += 1;
        }
    }
    assert!(painted >= 3, "all three section labels must be present");
    d.w().enc.alloc.free(reserved);
}

/// A row freed and its slot used again in the same turn, by a row without semantics, is another
/// row: the freed row's name leaves the test protocol's index (found by Boards, 27 November; the
/// sweep looked only for rows that were not live).
#[test]
fn a_freed_rows_name_leaves_the_index_when_its_slot_is_used_again() {
    let mut d = double();
    let shown = d.w().signal(true);
    d.w().add_item(
        1,
        "Swap",
        Rc::new(move |w: &mut World, _, root| {
            w.effect(move |w| {
                if w.get(shown) {
                    let b = w.label(root, LayoutStyle::default(), ink(14.0), "Gone soon");
                    w.semantics(
                        b,
                        Semantics {
                            role: Role::Button,
                            name: Some("Gone soon".into()),
                            ..Default::default()
                        },
                    );
                } else {
                    w.node(
                        root,
                        NodeKind::Box,
                        LayoutStyle::default().fixed(20.0, 20.0),
                        panel(),
                    );
                }
            });
        }),
    );
    d.place(1, [0.0, 0.0], [200.0, 80.0], Lod::Live);
    d.pump();
    d.attach();
    let before = d.find(Role::Button, "Gone soon").expect("named");
    d.w().set(shown, false);
    d.pump();
    assert!(
        d.c.w.rows.is_live(before),
        "the slot holds the new row (the case under test)"
    );
    assert_eq!(
        d.find(Role::Button, "Gone soon"),
        None,
        "the freed row's name left the index"
    );
}

/// A component's timer runs once, in a turn, when it is due; a cancelled one never runs; what it
/// changes goes out like any handler's change (C-109).
#[test]
fn a_timer_runs_once_when_due_and_a_cancelled_one_never() {
    let mut d = double();
    let shown = Rc::new(RefCell::new(None));
    let s = shown.clone();
    let text = d.w().signal(std::sync::Arc::<str>::from("before"));
    d.w().add_item(
        1,
        "Notice",
        Rc::new(move |w: &mut World, _, root| {
            *s.borrow_mut() = Some(w.bound_label(
                root,
                LayoutStyle::default(),
                ink(14.0),
                move |w| w.get(text),
            ));
        }),
    );
    d.place(1, [0.0, 0.0], [200.0, 40.0], Lod::Live);
    d.pump();
    let label = shown.borrow().expect("built");
    let ran = Rc::new(Cell::new(0));
    let r = ran.clone();
    d.w().after(30_000_000, move |w| {
        r.set(r.get() + 1);
        w.set(text, std::sync::Arc::from("after"));
    });
    let cancelled = d
        .w()
        .after(30_000_000, |_w| panic!("a cancelled timer ran"));
    d.w().cancel_timer(cancelled);
    assert!(d.w().next_timer().is_some());
    d.pump();
    assert_eq!(ran.get(), 0, "not before it is due");
    std::thread::sleep(std::time::Duration::from_millis(40));
    let txns = d.pump();
    assert_eq!(ran.get(), 1, "once, when due");
    assert!(txns >= 1, "what it changed is published");
    assert_eq!(d.w().text_of(label).as_deref(), Some("after"));
    assert_eq!(d.w().next_timer(), None);
    d.pump();
    assert_eq!(ran.get(), 1);
}

/// Even a tap whose press and release arrive in one batch paints the button
/// before running the action. Cancellation removes exactly the same tint.
#[test]
fn a_queued_release_cannot_hide_pressed_button_feedback() {
    use lince_wire::ChunkPatch;
    for cancel in [false, true] {
        let mut d = double();
        let hits = Rc::new(Cell::new(0));
        let h = hits.clone();
        d.w().add_item(
            1,
            "Buttons",
            Rc::new(move |w: &mut World, _, root| {
                let b = w.label(root, LayoutStyle::default().pad(4.0), ink(14.0), "Select");
                let h = h.clone();
                w.on_click(b, Action::Fn(Rc::new(move |_, _| h.set(h.get() + 1))));
                w.semantics(b, Semantics { role: Role::Button, ..Default::default() });
                w.rows.handlers.entry(b).or_default().focusable = true;
            }),
        );
        d.place(1, [0.0, 0.0], [200.0, 100.0], Lod::Live);
        d.pump();
        d.attach();
        let n = d.find(Role::Button, "Select").unwrap();
        let r = d.node_rect(n).unwrap();
        let (item, node, bind_gen, local, _) = d.hit([r[0] + 4.0, r[1] + 4.0]).unwrap();
        let (mut stage, ends, _dynamics) = lince_wire::channels().unwrap();
        let pointer = |seq, kind| UiEvent::Pointer {
            seq, item, node, bind_gen, kind, local,
            source: PointerSource::Mouse, mods: Mods(0), pen: None, time: 0,
        };
        stage.ui_tx.send(pointer(40, PointerKind::Press { button: button::LEFT, clicks: 1 }));
        stage.ui_tx.send(pointer(41, if cancel {
            PointerKind::Cancel
        } else {
            PointerKind::Release { button: button::LEFT }
        }));
        stage.ui_tx.send(UiEvent::Stop);
        let content = d.c.run(ends, None);
        let down = stage.txn_rx.recv().unwrap();
        let up = stage.txn_rx.recv().unwrap();
        assert_eq!((down.covers_input, up.covers_input), (40, 41));
        let count = |txn: &lince_wire::Txn| txn.items.iter()
            .filter(|u| u.item == item)
            .flat_map(|u| &u.chunks)
            .map(|patch| match patch {
                ChunkPatch::Replace { range, .. } | ChunkPatch::Insert { range, .. } => range.count,
                _ => 0,
            }).sum::<u32>();
        assert!(count(&up) > 0);
        assert_eq!(count(&down), count(&up) + 1);
        assert_eq!(hits.get(), u32::from(!cancel));
        assert!(content.w.pressed.is_none());
    }
}

/// A pointer on an ordinary button paints its pressed state only. Losing
/// keyboard focus and opting into persistent rings still repaint the box.
#[test]
fn focus_changes_paint_and_erase_visible_rings() {
    use lince_content::text::keys::keysym;
    let mut d = double();
    d.w().add_item(
        1,
        "Buttons",
        Rc::new(|w: &mut World, _, root| {
            let b = w.label(root, LayoutStyle::default().pad(4.0), ink(14.0), "Select");
            w.on_click(b, Action::Fn(Rc::new(|_, _| {})));
            w.semantics(b, Semantics { role: Role::Button, ..Default::default() });
            w.rows.handlers.entry(b).or_default().focusable = true;
        }),
    );
    d.place(1, [0., 0.], [240., 120.], Lod::Live);
    d.pump();
    d.attach();
    d.focus = Some(1);
    let b = d.find(Role::Button, "Select").unwrap();
    let count = |d: &StageDouble| d.items[&1].chunks.iter().map(|r| r.count).sum::<u32>();
    let plain = count(&d);
    d.press(keysym::TAB);
    assert_eq!(d.w().focus, Some((1, b)));
    assert_eq!(count(&d), plain + 1);
    d.w().set_focus(Some(b));
    d.pump();
    assert_eq!(count(&d), plain, "pointer focus on the same button");
    d.w().set_focus(None);
    assert!(d.w().paint_dirty.is_empty());
    d.pump();
    d.press(keysym::TAB);
    assert_eq!(count(&d), plain + 1);
    d.w().set_focus(None);
    d.pump();
    assert_eq!(count(&d), plain, "old keyboard ring erased");
    d.w().rows.handlers.get_mut(&b).unwrap().focus_ring = true;
    d.w().set_focus(Some(b));
    d.pump();
    assert_eq!(count(&d), plain + 1, "explicit pointer ring");
    d.w().set_focus(None);
    d.pump();
    assert_eq!(count(&d), plain);
}

/// A press acts on the control that was displayed, or on nothing; its release goes with it
/// (C12.3, the `05s` E4 check).
#[test]
fn a_press_on_replaced_content_acts_on_nothing() {
    let mut d = double();
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    d.w().add_item(
        1,
        "Buttons",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(8.0),
                panel(),
            );
            let b = w.label(col, LayoutStyle::default().pad(4.0), ink(14.0), "Press me");
            let h = h.clone();
            w.on_click(b, Action::Fn(Rc::new(move |_, _| h.set(h.get() + 1))));
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [200.0, 100.0], Lod::Live);
    d.pump();
    d.attach();
    d.click(Role::Button, "Press me").unwrap();
    assert_eq!(hits.get(), 1, "a press on what is displayed acts");
    let n = d.find(Role::Button, "Press me").unwrap();
    let r = d.node_rect(n).unwrap();
    let (item, node, seen_gen, local, _) = d.hit([r[0] + 4.0, r[1] + 4.0]).unwrap();
    let h2 = hits.clone();
    d.w()
        .on_click(n, Action::Fn(Rc::new(move |_, _| h2.set(h2.get() + 100))));
    d.pump();
    d.send(UiEvent::Pointer {
        seq: 100,
        source: PointerSource::Mouse,
        item,
        node,
        bind_gen: seen_gen,
        kind: PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        local,
        mods: Mods(0),
        pen: None,
        time: 0,
    });
    d.send(UiEvent::Pointer {
        seq: 101,
        source: PointerSource::Mouse,
        item,
        node,
        bind_gen: seen_gen,
        kind: PointerKind::Release {
            button: button::LEFT,
        },
        local,
        mods: Mods(0),
        pen: None,
        time: 0,
    });
    d.pump();
    assert_eq!(
        hits.get(),
        1,
        "the press and its release were dropped: the control was rebound"
    );
    assert_eq!(d.c.w.stats.presses_dropped, 1);
    d.w().release_item(1);
    d.pump();
    d.send(UiEvent::Pointer {
        seq: 102,
        source: PointerSource::Mouse,
        item,
        node: NodeRef(n),
        bind_gen: seen_gen + 1,
        kind: PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        local,
        mods: Mods(0),
        pen: None,
        time: 0,
    });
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
    d.w().add_item(
        1,
        "List",
        Rc::new(move |w: &mut World, _, root| {
            let c3 = c2.clone();
            let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
                let row = w.owner_node(
                    list,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(24.0)),
                    Visual::NONE,
                );
                w.bound_label(row, LayoutStyle::default(), ink(13.0), move |w| {
                    format!("row {}", w.get(index)).into()
                });
                let c4 = c3.clone();
                w.on_click(
                    row,
                    Action::Fn(Rc::new(move |w, _| c4.set(w.peek(index).unwrap_or(0)))),
                );
                w.semantics(
                    row,
                    Semantics {
                        role: Role::ListItem,
                        ..Default::default()
                    },
                );
                row
            });
            w.list(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                panel(),
                ListDef {
                    count: 10_000,
                    row_h: 24.0,
                    estimate: None,
                },
                build,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 240.0], Lod::Live);
    d.pump();
    d.attach();
    let (item, node, seen_gen, local, _) = d.hit([20.0, 12.0]).unwrap();
    for _ in 0..50 {
        d.wheel([20.0, 100.0], 480.0);
        d.pump();
    }
    d.send(UiEvent::Pointer {
        seq: 500,
        source: PointerSource::Mouse,
        item,
        node,
        bind_gen: seen_gen,
        kind: PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        local,
        mods: Mods(0),
        pen: None,
        time: 0,
    });
    d.send(UiEvent::Pointer {
        seq: 501,
        source: PointerSource::Mouse,
        item,
        node,
        bind_gen: seen_gen,
        kind: PointerKind::Release {
            button: button::LEFT,
        },
        local,
        mods: Mods(0),
        pen: None,
        time: 0,
    });
    d.pump();
    assert_eq!(
        clicked.get(),
        u32::MAX,
        "the stale press did not act on the recycled row"
    );
    assert!(d.click_at([20.0, 12.0]));
    let top = (d
        .scroll_offset(
            1,
            d.c.w.rows.inner[*d.c.w.lists.keys().next().unwrap() as usize],
        )
        .unwrap()
        / 24.0) as u32;
    assert_eq!(clicked.get(), top);
    assert_eq!(
        d.stats.blank_frames, 0,
        "scrolling never showed an unpainted strip"
    );
}

#[test]
fn growing_a_measured_row_across_the_viewport_keeps_the_reading_position() {
    let mut d = double();
    let words = d.w().signal(200);
    d.w().add_item(
        1,
        "Thread",
        Rc::new(move |w: &mut World, _, root| {
            w.list(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                panel(),
                ListDef {
                    count: 1,
                    row_h: 20.0,
                    estimate: Some(&|_| 20.0),
                },
                Rc::new(move |w, list, _| {
                    w.bound_label(
                        list,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        ink(13.0),
                        move |w| "word ".repeat(w.get(words)).into(),
                    )
                }),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [200.0, 300.0], Lod::Live);
    d.pump();
    d.attach();
    let list = *d.c.w.lists.keys().next().unwrap();
    let slot = d.c.w.rows.inner[list as usize];
    let height = |d: &mut StageDouble| match &mut d.c.w.lists.get_mut(&list).unwrap().extents {
        lince_content::list::Extents::Measured { tree, .. } => tree.offset_of(1),
        _ => unreachable!(),
    };
    d.wheel([50.0, 150.0], 120.0);
    d.pump();
    let before = d.scroll_offset(1, slot).unwrap();
    let old_height = height(&mut d);
    assert!(before > 0.0 && before + 300.0 < old_height);
    d.w().set(words, 400);
    d.pump();
    assert!(height(&mut d) > old_height);
    let after = d.scroll_offset(1, slot).unwrap();
    assert!((after - before).abs() < 0.5, "{before} → {after}");
}

/// Rows of a measured list turn out taller than estimated above the viewport: what the user
/// reads does not move (`05e` §8, the `05s` E2 check: no anchor drift).
#[test]
fn measured_rows_above_the_viewport_do_not_move_what_is_read() {
    let mut d = double();
    d.w().add_item(
        1,
        "Thread",
        Rc::new(|w: &mut World, _, root| {
            let build: RowBuilder = Rc::new(|w: &mut World, list: NodeIdx, index| {
                let row = w.owner_node(
                    list,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fit)
                        .pad(4.0),
                    Visual::NONE,
                );
                w.bound_label(
                    row,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    ink(13.0),
                    move |w| {
                        let i = w.get(index);
                        let words = 3 + (i * 7) % 30;
                        (0..words)
                            .map(|k| {
                                if k == 0 {
                                    format!("message {i}")
                                } else {
                                    "word".to_string()
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(" ")
                            .into()
                    },
                );
                w.semantics(
                    row,
                    Semantics {
                        role: Role::ListItem,
                        ..Default::default()
                    },
                );
                row
            });
            let est = |_: u32| 20.0;
            w.list(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                panel(),
                ListDef {
                    count: 5_000,
                    row_h: 20.0,
                    estimate: Some(&est),
                },
                build,
            );
        }),
    );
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
    d.w().list_scroll_to(list, 3_000);
    d.pump();
    let jump_blank = d.stats.blank_frames;
    assert!(jump_blank <= 1, "{jump_blank}");
    for step in 0..30 {
        d.wheel([50.0, 150.0], -400.0);
        let off = d.scroll_offset(1, slot).unwrap();
        let next = index_at(&mut d, off) + 1;
        let rel_before = top_of(&mut d, next) - off;
        d.pump();
        let off2 = d.scroll_offset(1, slot).unwrap();
        let rel_after = top_of(&mut d, next) - off2;
        assert!(
            (rel_after - rel_before).abs() < 0.5,
            "step {step}: row {next} moved on screen: {rel_before} → {rel_after}"
        );
    }
    let moved_total = d.c.w.lists[&list].stats.adjusts;
    assert!(moved_total > 0, "adjustments happened");
    assert_eq!(
        d.stats.blank_frames, jump_blank,
        "no blank strip while reading"
    );
}

/// The "readable" definition rejects missing, transparent, covered and clipped text by name.
#[test]
fn readable_rejects_the_named_failures() {
    let mut d = double();
    d.w().add_item(
        1,
        "Labels",
        Rc::new(|w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(8.0)
                    .gap(8.0),
                panel(),
            );
            let a = w.label(col, LayoutStyle::default(), ink(14.0), "Readable text");
            w.semantics(
                a,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            let b = w.label(
                col,
                LayoutStyle::default(),
                TextStyle {
                    colour: 0,
                    ..ink(14.0)
                },
                "Transparent text",
            );
            w.semantics(
                b,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            let c = w.label(
                col,
                LayoutStyle::default(),
                TextStyle {
                    colour: rgba(248, 248, 250, 255),
                    ..ink(14.0)
                },
                "Faint text",
            );
            w.semantics(
                c,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            let stack = w.node(
                col,
                NodeKind::Box,
                LayoutStyle {
                    dir: lince_content::style::Dir::Free,
                    ..LayoutStyle::default()
                }
                .w(Sizing::Fixed(200.0))
                .h(Sizing::Fixed(24.0)),
                Visual::NONE,
            );
            let e = w.label(stack, LayoutStyle::default(), ink(14.0), "Covered text");
            w.semantics(
                e,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            w.node(
                stack,
                NodeKind::Box,
                LayoutStyle::default().fixed(200.0, 24.0),
                Visual {
                    fill: rgba(90, 90, 90, 255),
                    ..Visual::NONE
                },
            );
            let clip = w.node(
                col,
                NodeKind::Box,
                LayoutStyle::default().fixed(200.0, 6.0).clip(),
                Visual::NONE,
            );
            let f = w.label(clip, LayoutStyle::default(), ink(14.0), "Clipped text");
            w.semantics(
                f,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            let g = w.label(col, LayoutStyle::default(), ink(14.0), "");
            w.semantics(
                g,
                Semantics {
                    role: Role::Label,
                    name: Some("Empty".into()),
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [10.0, 10.0], [300.0, 260.0], Lod::Live);
    d.pump();
    d.attach();
    let check = |d: &mut StageDouble, name: &str| {
        let n = d
            .find(Role::Label, name)
            .unwrap_or_else(|| panic!("{name}"));
        d.readable(n).verdict
    };
    assert_eq!(check(&mut d, "Readable text"), Ok(()));
    assert_eq!(
        check(&mut d, "Transparent text"),
        Err(Unreadable::Transparent)
    );
    assert_eq!(
        check(&mut d, "Faint text"),
        Err(Unreadable::Transparent),
        "contrast under 3.0 counts as transparent"
    );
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
    d.w().add_item(
        1,
        "Card",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fit)
                    .pad(12.0),
                panel(),
            );
            let t = w.bound_label(
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                ink(16.0),
                move |w| w.get(title).into(),
            );
            w.semantics(
                t,
                Semantics {
                    role: Role::Label,
                    name: Some("title".into()),
                    ..Default::default()
                },
            );
        }),
    );
    d.w().set_root_style(
        1,
        LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
        Visual::NONE,
    );
    d.place(1, [0.0, 0.0], [200.0, 400.0], Lod::Live);
    d.pump();
    d.w().set_root_style(
        1,
        LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
        Visual::NONE,
    );
    d.pump();
    let h1 = d.items[&1].size[1];
    assert!(h1 < 60.0, "the card took its natural height: {h1}");
    let serial = d.items[&1].serial;
    d.w().set(
        title,
        "A much longer title that wraps onto several lines in a narrow card".to_string(),
    );
    d.pump();
    let h2 = d.items[&1].size[1];
    assert!(
        h2 > h1 + 15.0,
        "the card grew by itself and the placement followed: {h1} → {h2}"
    );
    assert!(
        d.items[&1].serial > serial,
        "a new size serial was configured"
    );
    d.resize(1, [400.0, 400.0]);
    d.pump();
    assert!(d.items[&1].size[1] < h2, "wider, so fewer lines");
}

/// Live demand that ends releases the presentation after its grace; everything it owned goes,
/// and its slots and ranges come back through the free ring.
#[test]
fn releasing_an_item_returns_everything() {
    let mut d = double();
    d.w().add_item(
        1,
        "Form",
        Rc::new(|w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(8.0),
                panel(),
            );
            for k in 0..20 {
                w.label(col, LayoutStyle::default(), ink(13.0), &format!("line {k}"));
            }
            let f = w.field(
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                panel(),
                ink(14.0),
                lince_content::world::FieldBinding::Local,
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Name".into()),
                    ..Default::default()
                },
            );
        }),
    );
    let free0 = d.c.w.enc.alloc.free_prims();
    let live0 = d.c.w.rt.live();
    d.place(1, [0.0, 0.0], [300.0, 600.0], Lod::Live);
    d.pump();
    assert!(d.c.w.enc.alloc.free_prims() < free0);
    assert!(d.c.w.rows.len() > 20);
    d.demand(1, Lod::Summary);
    d.pump();
    assert!(d.c.w.items[&1].is_live(), "still live during the grace");
    d.c.w.items.get_mut(&1).unwrap().release_at = Some(0);
    d.send(UiEvent::Demand {
        item: 1,
        level: Lod::Summary,
        scale: 1.0,
        moving: false,
    });
    d.pump();
    d.pump();
    assert!(!d.c.w.items[&1].is_live());
    assert_eq!(d.c.w.rows.len(), 0, "no row survives");
    let live = d.c.w.rt.live();
    assert_eq!(
        (live.comps, live.listeners),
        (live0.comps, live0.listeners),
        "no computation or listener survives"
    );
    let summary = d.items[&1].summary.map_or(0, |r| {
        lince_content::encode::RangeAlloc::held(r.count) as u64
    });
    assert_eq!(
        d.c.w.enc.alloc.free_prims(),
        free0 - summary,
        "every Live range came back"
    );
    let _ = Wait::Absent(Role::TextInput, "Name".into());
}

/// An Area's write is an ordinary Record edit: shown at once, sent as one edit, and its receipt
/// goes back to Dynamics; a refused write is reverted and reported as not accepted (R22).
#[test]
fn area_writes_go_through_the_store_and_their_receipts_go_back() {
    use lince_content::bus::{Body, Envelope, MutationOk, Patch, Receipt, Request, Value};
    const QUANTITY_FIELD: u32 = 3;
    use lince_wire::DynCmd;
    use lince_wire::dynamics::{Change, Decimal, DynContentEvent, QuantityOp};
    let mut d = double();
    d.w().schema = lince_content::bus::FieldCatalogue::new(&[
        ("head", 1),
        ("body", 2),
        ("quantity", QUANTITY_FIELD),
    ]);
    d.w().store_patch(&Patch {
        record: 9,
        rev: 1,
        field: QUANTITY_FIELD,
        value: Value::Int(-1),
    });
    let write = |q: i64| DynContentEvent::Write {
        world: 1,
        tick: 7,
        row: 3,
        change: Change {
            record: 9,
            quantity: Some(QuantityOp::Set(Decimal::int(q))),
            assert: vec!["review".into()],
            retract: vec!["todo".into()],
            assign: vec![],
            unassign: vec![],
            fired: vec![],
        },
    };
    d.c.dynamics(write(-4));
    assert_eq!(
        d.c.w.store.peek(9, QUANTITY_FIELD),
        Value::Int(-4),
        "shown at once"
    );
    let id = match d.c.w.store.out.last() {
        Some(Request::Change {
            id,
            record: 9,
            quantity: Some((_, Value::Int(-4))),
            assert,
            ..
        }) if &*assert[0] == "review" => *id,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        d.c.w.save_status(9, QUANTITY_FIELD).label(),
        "Saving locally…"
    );
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Receipt(Receipt::MutationJournaled { id }),
    });
    d.pump();
    assert_eq!(
        d.c.w.save_status(9, QUANTITY_FIELD).label(),
        "Saved locally · syncing…"
    );
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Receipt(Receipt::Mutation {
            id,
            result: Ok(MutationOk {
                record_rev: 2,
                warnings: vec![],
                created: None,
            }),
        }),
    });
    d.pump();
    assert_eq!(d.c.w.save_status(9, QUANTITY_FIELD).label(), "Saved");
    assert!(matches!(
        d.c.w.dyn_out.as_slice(),
        [DynCmd::Receipt {
            world: 1,
            record: 9,
            accepted: true
        }]
    ));
    d.c.w.dyn_out.clear();
    d.c.dynamics(write(5));
    let id = match d.c.w.store.out.last() {
        Some(Request::Change { id, .. }) => *id,
        other => panic!("{other:?}"),
    };
    d.c.bus.push_back(Envelope {
        stamp: 2,
        body: Body::Receipt(Receipt::Mutation {
            id,
            result: Err("Refused by a rule".into()),
        }),
    });
    d.pump();
    assert_eq!(
        d.c.w.store.peek(9, QUANTITY_FIELD),
        Value::Int(-4),
        "the refused write is reverted at once"
    );
    assert_eq!(
        d.c.w.save_status(9, QUANTITY_FIELD).label(),
        "Refused by a rule",
        "the error is the field's state"
    );
    assert!(matches!(
        d.c.w.dyn_out.as_slice(),
        [DynCmd::Receipt {
            world: 1,
            record: 9,
            accepted: false
        }]
    ));
}

/// C3: a tracked read of a local field (a completion list, a live search) re-runs when its text
/// or caret changes, and at no other time.
#[test]
fn a_tracked_field_read_follows_text_and_caret() {
    let mut d = double();
    let runs = Rc::new(Cell::new(0u32));
    let seen = Rc::new(std::cell::RefCell::new(String::new()));
    let (r2, s2) = (runs.clone(), seen.clone());
    d.w().add_item(
        1,
        "Search",
        Rc::new(move |w: &mut World, _, root| {
            let f = w.field(
                root,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                panel(),
                ink(14.0),
                lince_content::world::FieldBinding::Local,
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Search".into()),
                    ..Default::default()
                },
            );
            let (r3, s3) = (r2.clone(), s2.clone());
            w.effect(move |w| {
                r3.set(r3.get() + 1);
                if let Some((t, caret)) = w.field_value(f) {
                    *s3.borrow_mut() = format!("{t}|{caret}");
                }
            });
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 60.0], Lod::Live);
    d.pump();
    d.attach();
    let before = runs.get();
    d.click(Role::TextInput, "Search").unwrap();
    d.text("lin");
    assert_eq!(&*seen.borrow(), "lin|3");
    d.press(lince_content::text::keys::keysym::LEFT);
    assert_eq!(&*seen.borrow(), "lin|2", "the caret moved");
    assert!(
        runs.get() > before && runs.get() <= before + 4,
        "one run per change: {}",
        runs.get() - before
    );
    let quiet = runs.get();
    d.pump();
    assert_eq!(runs.get(), quiet, "nothing changed, nothing ran");
}

/// A text field's characters, caret and selection reach assistive technology as text runs
/// (C-110); a screen reader's SetTextSelection moves the caret; a secret field shows nothing.
#[test]
fn a_fields_text_runs_and_caret_reach_assistive_technology() {
    use lince_content::world::FieldBinding;
    let mut d = double();
    let field = Rc::new(Cell::new(0));
    let f2 = field.clone();
    d.w().add_item(
        1,
        "Form",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0).gap(8.0),
                panel(),
            );
            let f = w.field(
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                panel(),
                ink(14.0),
                FieldBinding::Local,
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Name".into()),
                    ..Default::default()
                },
            );
            w.set_field_text(f, "hello world");
            f2.set(f);
            let s = w.field(
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                panel(),
                ink(14.0),
                FieldBinding::Local,
                false,
            );
            w.semantics(
                s,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Password".into()),
                    secret: true,
                    ..Default::default()
                },
            );
            w.set_field_text(s, "hunter2");
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 200.0], Lod::Live);
    d.pump();
    d.attach_reader();
    d.pump();
    let updates = d.c.take_access_updates();
    let nodes: Vec<(accesskit::NodeId, &accesskit::Node)> = updates
        .iter()
        .flat_map(|u| u.nodes.iter().map(|(id, n)| (*id, n)))
        .collect();
    let (input, node) = nodes
        .iter()
        .rev()
        .find(|(_, n)| n.role() == accesskit::Role::TextInput && n.label() == Some("Name"))
        .copied()
        .expect("the field");
    let runs: Vec<&accesskit::Node> = node
        .children()
        .iter()
        .filter_map(|c| nodes.iter().rev().find(|(id, _)| id == c).map(|(_, n)| *n))
        .collect();
    assert!(
        !runs.is_empty() && runs.iter().all(|r| r.role() == accesskit::Role::TextRun),
        "its text runs"
    );
    assert_eq!(
        runs.iter().filter_map(|r| r.value()).collect::<String>(),
        "hello world"
    );
    assert!(
        runs.iter()
            .all(|r| r.character_lengths().len() == r.value().unwrap_or("").chars().count()),
        "one length per character"
    );
    assert!(
        node.text_selection().is_some()
            && node.supports_action(accesskit::Action::SetTextSelection),
        "its caret"
    );
    let (_, pw) = nodes
        .iter()
        .rev()
        .find(|(_, n)| n.label() == Some("Password"))
        .copied()
        .expect("the secret field");
    assert!(
        pw.children().is_empty() && pw.value().is_none(),
        "a secret field shows nothing of its text"
    );
    let at = accesskit::TextPosition {
        node: node.children()[0],
        character_index: 5,
    };
    d.c.access_request(accesskit::ActionRequest {
        action: accesskit::Action::SetTextSelection,
        target_tree: accesskit::TreeId::ROOT,
        target_node: input,
        data: Some(accesskit::ActionData::SetTextSelection(
            accesskit::TextSelection {
                anchor: at,
                focus: at,
            },
        )),
    });
    d.pump();
    assert_eq!(d.w().fields[&field.get()].field.selection_bytes(), (5, 5));
    let updates = d.c.take_access_updates();
    let sel = updates
        .iter()
        .flat_map(|u| u.nodes.iter())
        .rev()
        .find(|(id, _)| *id == input)
        .and_then(|(_, n)| n.text_selection().copied());
    assert_eq!(sel.map(|s| s.focus.character_index), Some(5));
}

/// C5: a status line announces its changes politely.
#[test]
fn a_live_status_line_is_announced_politely() {
    let mut d = double();
    d.w().add_item(
        1,
        "Toasts",
        Rc::new(|w: &mut World, _, root| {
            let l = w.label(root, LayoutStyle::default(), ink(13.0), "Saved");
            w.semantics(
                l,
                Semantics {
                    role: Role::Label,
                    name: Some("status".into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 60.0], Lod::Live);
    d.pump();
    d.attach();
    d.pump();
    let updates = d.c.take_access_updates();
    let live = updates
        .iter()
        .flat_map(|u| u.nodes.iter())
        .any(|(_, n)| n.live() == Some(accesskit::Live::Polite) && n.label() == Some("status"));
    assert!(live, "the status node is live: polite");
}

/// C6: a measured list emptied and refilled estimates its new rows as it estimated the first
/// ones, so it builds only the rows near the viewport.
#[test]
fn a_refilled_list_builds_only_what_it_shows() {
    let mut d = double();
    let list = Rc::new(Cell::new(0));
    let l2 = list.clone();
    d.w().add_item(
        1,
        "Notices",
        Rc::new(move |w: &mut World, _, root| {
            let build: RowBuilder = Rc::new(|w: &mut World, list: NodeIdx, index| {
                let row = w.owner_node(
                    list,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fit)
                        .pad(4.0),
                    Visual::NONE,
                );
                w.bound_label(row, LayoutStyle::default(), ink(13.0), move |w| {
                    format!("notice {}", w.get(index)).into()
                });
                row
            });
            let est = |_: u32| 60.0;
            l2.set(
                w.list(
                    root,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0)),
                    panel(),
                    ListDef {
                        count: 50,
                        row_h: 60.0,
                        estimate: Some(&est),
                    },
                    build,
                ),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 300.0], Lod::Live);
    d.pump();
    let l = list.get();
    d.w().set_list_count(l, 0);
    d.pump();
    d.w().set_list_count(l, 5_000);
    d.pump();
    let rows = d.c.w.lists[&l].rows.len();
    assert!(
        rows > 0 && rows <= 40,
        "rows near the viewport only, at 60 px each: {rows}"
    );
}

/// C-123: rows that enter a list come over several steps within the step's budget — the rows in
/// view first, top down, then the overscan — and every step builds at least one; the whole range
/// is there once Content is quiet, with no blank frame (`05ai` §6: a long body's blocks in steps
/// of at most 0.5 ms).
#[test]
fn a_long_lists_rows_come_in_steps_those_in_view_first() {
    let mut d = double();
    let list = Rc::new(Cell::new(0));
    let l2 = list.clone();
    d.w().add_item(
        1,
        "Body",
        Rc::new(move |w: &mut World, _, root| {
            let build: RowBuilder = Rc::new(|w: &mut World, list: NodeIdx, index| {
                let row = w.owner_node(
                    list,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fit)
                        .pad(4.0),
                    Visual::NONE,
                );
                w.bound_label(row, LayoutStyle::default(), ink(13.0), move |w| {
                    format!("block {} of a long body", w.get(index)).into()
                });
                row
            });
            let est = |_: u32| 24.0;
            l2.set(
                w.list(
                    root,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(480.0)),
                    panel(),
                    ListDef {
                        count: 0,
                        row_h: 24.0,
                        estimate: Some(&est),
                    },
                    build,
                ),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 480.0], Lod::Live);
    d.pump();
    let l = list.get();
    d.w().row_post_ns = 150_000;
    d.w().set_list_count(l, 2_000);
    if let Some(t) = d.c.turn() {
        d.apply(t);
    }
    let first: Vec<u32> = {
        let mut v: Vec<u32> = d.c.w.lists[&l].rows.keys().copied().collect();
        v.sort_unstable();
        v
    };
    assert!(
        !first.is_empty() && first.len() < 20,
        "one step built a few rows: {first:?}"
    );
    assert_eq!(
        first,
        (0..first.len() as u32).collect::<Vec<_>>(),
        "the rows in view, top down"
    );
    assert!(!d.c.w.lists[&l].owed.is_empty(), "the rest is owed");
    assert!(d.c.deferred_due(), "owed rows are deferred work");
    let steps = d.c.turn;
    d.pump();
    let rows = d.c.w.lists[&l].rows.len();
    assert!(d.c.w.lists[&l].owed.is_empty());
    assert!(
        (30..=60).contains(&rows),
        "the view and its overscan, at about 24 px a row: {rows}"
    );
    assert!(
        d.c.turn - steps >= 3,
        "over several steps: {}",
        d.c.turn - steps
    );
    assert_eq!(d.stats.blank_frames, 0);
}

/// C-125 (Records' RV56): a local field undoes its own text step by step — a run of typing is a
/// step per word — and redoes it; Ctrl+Z again goes further back instead of toggling; nothing while
/// the field's history is held; a reset from outside starts the history again, except a reset to
/// the text before an undo (that undo refused), which gives the step back.
#[test]
fn a_local_field_undoes_and_redoes_its_own_text() {
    use lince_content::text::keys::keysym;
    use lince_content::world::FieldBinding;
    let mut d = double();
    let field: Rc<Cell<NodeIdx>> = Rc::new(Cell::new(lince_content::rows::NIL));
    let f2 = field.clone();
    d.w().add_item(
        1,
        "Slug",
        Rc::new(move |w: &mut World, _, root| {
            let f = w.field(
                root,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                panel(),
                ink(14.0),
                FieldBinding::Local,
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Slug".into()),
                    ..Default::default()
                },
            );
            f2.set(f);
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 60.0], Lod::Live);
    d.pump();
    let f = field.get();
    d.focus = Some(1);
    d.w().set_focus(Some(f));
    d.pump();
    let text = |d: &StageDouble| d.c.w.field_text(f).unwrap_or_default().to_string();
    let (ctrl, redo) = (Mods(Mods::CTRL), Mods(Mods::CTRL | Mods::SHIFT));
    d.type_keys("buy oat");
    d.pump();
    assert_eq!(text(&d), "buy oat");
    d.press_key(keysym::LOWER_Z, ctrl);
    assert_eq!(text(&d), "buy ", "a step per word");
    d.press_key(keysym::LOWER_Z, ctrl);
    assert_eq!(text(&d), "", "further back, not a toggle");
    d.press_key(keysym::UPPER_Z, redo);
    assert_eq!(text(&d), "buy ");
    d.press_key(keysym::LOWER_Y, ctrl);
    assert_eq!(text(&d), "buy oat");
    d.w().hold_field_history(f, true);
    d.press_key(keysym::LOWER_Z, ctrl);
    assert_eq!(text(&d), "buy oat");
    d.w().hold_field_history(f, false);
    d.press_key(keysym::LOWER_Z, ctrl);
    assert_eq!(text(&d), "buy ");
    d.w().set_field_text(f, "buy oat");
    d.pump();
    d.press_key(keysym::LOWER_Z, ctrl);
    assert_eq!(text(&d), "buy ", "the refused undo kept its step");
    d.w().set_field_text(f, "milk");
    d.pump();
    d.press_key(keysym::LOWER_Z, ctrl);
    assert_eq!(text(&d), "milk");
    d.type_keys("s");
    d.pump();
    d.press_key(keysym::UPPER_Z, Mods(Mods::CTRL | Mods::CAPS_LOCK));
    assert_eq!(text(&d), "milk");
}

/// C-125: a field on a text session undoes through the session's history — an undo is an edit
/// the backend gets like any other, recorded as no new step — so Ctrl+Z twice goes two steps
/// back (it toggled before), and Ctrl+Shift+Z redoes.
#[test]
fn a_session_field_undoes_step_by_step_and_redoes() {
    use lince_content::bus::{Patch, Request, Value};
    use lince_content::text::keys::keysym;
    use lince_content::world::FieldBinding;
    let mut d = double();
    d.w().store_patch(&Patch {
        record: 7,
        rev: 1,
        field: 1,
        value: Value::Text("Buy".into()),
    });
    let field: Rc<Cell<NodeIdx>> = Rc::new(Cell::new(lince_content::rows::NIL));
    let f2 = field.clone();
    d.w().add_item(
        1,
        "Title",
        Rc::new(move |w: &mut World, _, root| {
            f2.set(w.field(
                root,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                panel(),
                ink(14.0),
                FieldBinding::Cell {
                    record: 7,
                    field: 1,
                },
                false,
            ));
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 60.0], Lod::Live);
    d.pump();
    let f = field.get();
    d.focus = Some(1);
    d.w().set_focus(Some(f));
    d.pump();
    d.press_key(keysym::END, Mods(0));
    d.type_keys(" oat milk");
    d.pump();
    let shown = |d: &StageDouble| d.c.w.store.peek(7, 1).display().to_string();
    assert_eq!(shown(&d), "Buy oat milk");
    let ctrl = Mods(Mods::CTRL);
    d.press_key(keysym::LOWER_Z, ctrl);
    assert_eq!(shown(&d), "Buy oat ");
    d.press_key(keysym::LOWER_Z, ctrl);
    assert_eq!(shown(&d), "Buy ", "two steps back, not a toggle");
    d.press_key(keysym::UPPER_Z, Mods(Mods::CTRL | Mods::SHIFT));
    assert_eq!(shown(&d), "Buy oat ");
    assert_eq!(d.c.w.field_text(f), Some("Buy oat "));
    let ops: usize =
        d.c.w
            .store
            .out
            .iter()
            .map(|r| {
                if let Request::TextOps { ops, .. } = r {
                    ops.len()
                } else {
                    0
                }
            })
            .sum();
    assert!(
        ops >= 10,
        "the undos and the redo went to the backend as edits: {ops}"
    );
}

/// C-127 (Boards' T49): a composer's field takes a pasted picture besides text — Ctrl+V asks the
/// clipboard for its types first, then text; a picture goes to its handler, text into the field —
/// and a "Paste image" button asks for a picture alone, told when the clipboard has none.
#[test]
fn a_field_takes_a_pasted_picture_and_a_button_asks_for_one() {
    use lince_content::text::keys::keysym;
    use lince_content::world::FieldBinding;
    let mut d = double();
    let field: Rc<Cell<NodeIdx>> = Rc::new(Cell::new(lince_content::rows::NIL));
    let got: Rc<RefCell<Vec<(String, usize)>>> = Rc::default();
    let (f2, g2, g3) = (field.clone(), got.clone(), got.clone());
    d.w().add_item(
        1,
        "Composer",
        Rc::new(move |w: &mut World, _, root| {
            let f = w.field(
                root,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                panel(),
                ink(14.0),
                FieldBinding::Local,
                true,
            );
            let g = g2.clone();
            w.on_paste(f, &["image/png", "image/jpeg"], move |_, _, mime, data| {
                g.borrow_mut().push((mime.to_string(), data.len()))
            });
            f2.set(f);
            let b = w.label(root, LayoutStyle::default(), ink(14.0), "Paste image");
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some("Paste image".into()),
                    ..Default::default()
                },
            );
            let g = g3.clone();
            w.on_click(
                b,
                Action::Fn(Rc::new(move |w: &mut World, n| {
                    let g = g.clone();
                    w.paste_as(n, &["image/png"], move |_, mime, data| {
                        g.borrow_mut().push((format!("button:{mime}"), data.len()))
                    });
                })),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 120.0], Lod::Live);
    d.pump();
    d.attach();
    let f = field.get();
    d.focus = Some(1);
    d.w().set_focus(Some(f));
    d.pump();
    let png: Arc<[u8]> = Arc::from(vec![0x89u8, b'P', b'N', b'G', 1, 2, 3]);
    d.clipboard = vec![
        (
            "text/plain;charset=utf-8".into(),
            Arc::from(&b"a caption"[..]),
        ),
        ("image/png".into(), png.clone()),
    ];
    d.press_key(keysym::LOWER_V, Mods(Mods::CTRL));
    assert_eq!(
        got.borrow().last().cloned(),
        Some(("image/png".to_string(), 7))
    );
    assert_eq!(d.c.w.field_text(f), Some(""), "the picture is not text");
    d.clipboard = vec![("UTF8_STRING".into(), Arc::from(&b"oat milk"[..]))];
    d.press_key(keysym::LOWER_V, Mods(Mods::CTRL));
    assert_eq!(d.c.w.field_text(f), Some("oat milk"));
    assert_eq!(got.borrow().len(), 1);
    d.click(Role::Button, "Paste image").unwrap();
    d.pump();
    assert_eq!(
        got.borrow().last().cloned(),
        Some(("button:".to_string(), 0)),
        "an empty answer: clipboard unavailable"
    );
    d.clipboard.push(("image/png".into(), png));
    d.click(Role::Button, "Paste image").unwrap();
    d.pump();
    assert_eq!(
        got.borrow().last().cloned(),
        Some(("button:image/png".to_string(), 7))
    );
    assert!(
        d.c.w.pastes.is_empty(),
        "every paste answered and forgotten"
    );
}

/// C-129 (Life's LF-23): keys handled in one turn see what the keys before them made — an Enter
/// that opens an editor through an effect, then the character typed into it, sent at once.
#[test]
fn a_key_sees_what_the_key_before_it_opened() {
    use lince_content::text::keys::keysym;
    use lince_content::world::FieldBinding;
    let mut d = double();
    let field: Rc<Cell<NodeIdx>> = Rc::new(Cell::new(lince_content::rows::NIL));
    let f2 = field.clone();
    d.w().add_item(
        1,
        "Cell",
        Rc::new(move |w: &mut World, _, root| {
            let open = w.signal(false);
            w.rows.handlers.entry(root).or_default().key =
                Some(Rc::new(move |w: &mut World, _, ks, _| {
                    if ks == keysym::RETURN {
                        w.set(open, true);
                        return true;
                    }
                    false
                }));
            let f3 = f2.clone();
            w.effect(move |w| {
                if w.get(open) {
                    let f = w.field(
                        root,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        panel(),
                        ink(14.0),
                        FieldBinding::Local,
                        false,
                    );
                    w.set_focus(Some(f));
                    f3.set(f);
                }
            });
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 60.0], Lod::Live);
    d.pump();
    d.focus = Some(1);
    d.key(keysym::RETURN, Mods(0), None);
    d.key(0x61, Mods(0), Some("a"));
    d.pump();
    assert_eq!(
        d.c.w.field_text(field.get()),
        Some("a"),
        "the character reached the editor the Enter opened"
    );
}

/// C7: a plain scroll node (a stack of notices) stays at its end as its content grows.
#[test]
fn a_plain_scroll_node_sticks_to_its_end() {
    let mut d = double();
    let scroller = Rc::new(Cell::new(0));
    let s2 = scroller.clone();
    let count = Rc::new(Cell::new(None::<lince_content::reactive::Signal<u32>>));
    let c2 = count.clone();
    d.w().add_item(
        1,
        "Stack",
        Rc::new(move |w: &mut World, _, root| {
            let n = w.signal(3u32);
            c2.set(Some(n));
            let sc = w.owner_node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .scroll_y(),
                panel(),
            );
            s2.set(sc);
            w.effect(move |w| {
                for i in 0..w.get(n) {
                    w.label(
                        sc,
                        LayoutStyle::default().h(Sizing::Fixed(40.0)),
                        ink(13.0),
                        &format!("toast {i}"),
                    );
                }
            });
            w.scroll_stick_end(sc, true);
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    let slot = d.c.w.rows.inner[scroller.get() as usize];
    d.w().set(count.get().unwrap(), 20);
    d.pump();
    d.pump();
    assert_eq!(
        d.scroll_offset(1, slot),
        Some(20.0 * 40.0 - 200.0),
        "at the end of 20 toasts of 40 px in 200 px"
    );
}

/// The wheel over a region that asked for it reaches the node's handler (a calendar's wheel
/// moves months), with the binding generation checked like a press.
#[test]
fn the_wheel_reaches_a_nodes_handler() {
    let mut d = double();
    let months = Rc::new(Cell::new(0i32));
    let m2 = months.clone();
    d.w().add_item(
        1,
        "Calendar",
        Rc::new(move |w: &mut World, _, root| {
            let grid = w.label(
                root,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                ink(13.0),
                "November",
            );
            let m3 = m2.clone();
            w.rows.handlers.entry(grid).or_default().wheel = Some(Rc::new(move |_, _, steps| {
                m3.set(m3.get() + steps[1].signum() as i32)
            }));
            w.semantics(
                grid,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.attach();
    let n = d.find(Role::Label, "November").unwrap();
    let ver = d.c.w.rows.ver[n as usize];
    let map = d.items[&1].hit.last().unwrap().0.clone();
    assert!(
        map.regions()
            .iter()
            .any(|r| r.target.0 == n && r.flags & lince_wire::hit_flags::WHEEL != 0),
        "its region asks the Stage for the wheel"
    );
    let wheel = |d: &mut StageDouble, bind_gen: u32, seq: u64| {
        d.send(UiEvent::Pointer {
            seq,
            source: PointerSource::Mouse,
            item: 1,
            node: NodeRef(n),
            bind_gen,
            kind: PointerKind::Wheel {
                delta: [0.0, 24.0],
                steps: [0.0, 1.0],
            },
            local: [10.0, 10.0],
            mods: Mods(0),
            pen: None,
            time: 0,
        })
    };
    wheel(&mut d, ver, 900);
    d.pump();
    assert_eq!(months.get(), 1);
    wheel(&mut d, ver.wrapping_add(7), 901);
    d.pump();
    assert_eq!(
        months.get(),
        1,
        "a wheel aimed at another binding does nothing"
    );
}

/// A component hands the keyboard focus to another item (a notification opening its thread): the
/// Stage's focus follows with the next transaction, and keys go there.
#[test]
fn a_component_hands_the_keyboard_focus_to_another_item() {
    let mut d = double();
    for (item, name) in [(1u32, "First"), (2, "Second")] {
        d.w().add_item(
            item,
            name,
            Rc::new(move |w: &mut World, _, root| {
                let f = w.field(
                    root,
                    LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                    panel(),
                    ink(14.0),
                    lince_content::world::FieldBinding::Local,
                    false,
                );
                w.semantics(
                    f,
                    Semantics {
                        role: Role::TextInput,
                        name: Some(name.into()),
                        ..Default::default()
                    },
                );
            }),
        );
        d.place(
            item,
            [0.0, (item as f32 - 1.0) * 100.0],
            [300.0, 60.0],
            Lod::Live,
        );
    }
    d.pump();
    d.attach();
    d.click(Role::TextInput, "First").unwrap();
    assert_eq!(d.focus, Some(1));
    let second = d.find(Role::TextInput, "Second").unwrap();
    d.w().set_focus(Some(second));
    d.pump();
    assert_eq!(d.focus, Some(2), "the Stage's focus followed");
    d.text("hello");
    d.wait(
        lince_content::harness::Wait::Value(Role::TextInput, "Second".into(), "hello".into()),
        3,
    )
    .unwrap();
    d.wait(
        lince_content::harness::Wait::Value(Role::TextInput, "First".into(), "".into()),
        3,
    )
    .unwrap();
}

/// A command runs its handler in input order; what it builds (the palette) takes the
/// keys queued behind the command, in the same pump.
#[test]
fn a_command_builds_the_palette_and_the_keys_behind_it_reach_it() {
    let mut d = double();
    d.w().add_item(
        1,
        "Canvas",
        Rc::new(|w: &mut World, _, root| {
            w.label(root, LayoutStyle::default(), ink(13.0), "canvas");
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 100.0], Lod::Live);
    d.place(2, [0.0, 200.0], [300.0, 60.0], Lod::Live);
    d.pump();
    d.w().on_command(
        7,
        Rc::new(|w: &mut World, _item, _seq| {
            w.add_item(
                2,
                "Palette",
                Rc::new(|w: &mut World, _, root| {
                    let f = w.field(
                        root,
                        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                        panel(),
                        ink(14.0),
                        lince_content::world::FieldBinding::Local,
                        false,
                    );
                    w.semantics(
                        f,
                        Semantics {
                            role: Role::TextInput,
                            name: Some("Command".into()),
                            ..Default::default()
                        },
                    );
                    w.set_focus(Some(f));
                }),
            );
            w.build_item(2);
        }),
    );
    d.focus = Some(2);
    d.send(UiEvent::Command {
        seq: 50,
        item: None,
        command: 7,
    });
    d.type_keys("ne");
    d.pump();
    d.attach();
    d.wait(
        Wait::Value(Role::TextInput, "Command".into(), "ne".into()),
        3,
    )
    .unwrap();
}

/// Shell events reach listeners; keys with modifiers reach their handler
/// first; a tracked focus read follows every focus change.
#[test]
fn shell_events_modifier_keys_and_the_tracked_focus() {
    let mut d = double();
    let seen = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let s2 = seen.clone();
    d.w().add_item(
        1,
        "Dialog",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
                panel(),
            );
            for name in ["First", "Second"] {
                let b = w.label(col, LayoutStyle::default().pad(4.0), ink(13.0), name);
                w.semantics(
                    b,
                    Semantics {
                        role: Role::Button,
                        ..Default::default()
                    },
                );
                let s3 = s2.clone();
                let h = w.rows.handlers.entry(b).or_default();
                h.focusable = true;
                h.key_mods = Some(Rc::new(move |_, _, ks, mods, _| {
                    if ks == lince_content::text::keys::keysym::TAB && mods.has(Mods::SHIFT) {
                        s3.borrow_mut().push(format!("shift-tab on {name}"));
                        return true;
                    }
                    false
                }));
            }
            let s4 = s2.clone();
            w.effect(move |w| {
                let f = w.focus_tracked();
                s4.borrow_mut().push(format!("focus {}", f.is_some()));
            });
            let s5 = s2.clone();
            w.on_shell(Rc::new(move |_, ev| {
                s5.borrow_mut().push(format!("{ev:?}"))
            }));
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 100.0], Lod::Live);
    d.pump();
    d.attach();
    d.click(Role::Button, "First").unwrap();
    d.press_key(lince_content::text::keys::keysym::TAB, Mods(Mods::SHIFT));
    d.send(UiEvent::Mode { edit: true });
    d.send(UiEvent::PopupDismissed { popup: 9 });
    d.send(UiEvent::DeleteRequest {
        items: vec![4, 5],
        windows: vec![],
    });
    d.pump();
    {
        let seen = seen.borrow();
        assert!(seen.iter().any(|s| s == "shift-tab on First"), "{seen:?}");
        assert!(
            seen.iter().filter(|s| s.starts_with("focus")).count() >= 2,
            "the tracked read ran on the focus change: {seen:?}"
        );
        assert!(
            seen.iter().any(|s| s.contains("Mode { edit: true }")),
            "{seen:?}"
        );
        assert!(
            seen.iter()
                .any(|s| s.contains("PopupDismissed { popup: 9 }")),
            "{seen:?}"
        );
        assert!(
            seen.iter()
                .any(|s| s.contains("DeleteRequest { items: [4, 5], windows: [] }")),
            "{seen:?}"
        );
    }
    let first = d.find(Role::Button, "First").unwrap();
    d.w().rows.handlers.entry(first).or_default().tooltip = Some("The first".into());
    d.w().hit_dirty.insert(1);
    assert!(d.w().popup(
        30,
        first,
        [200.0, 120.0],
        lince_content::vocab::PopupSide::Below,
        lince_content::vocab::layer::MENU
    ));
    d.w().set_edit_mode(true);
    d.pump();
    let (_, slot, rect) = d.c.w.region_of(first).unwrap();
    assert!(d.shell.iter().any(|r| matches!(r, lince_wire::ShellRequest::Popup { popup: 30, anchor: 1, slot: s, rect: q, .. } if *s == slot && *q == rect)), "{:?}", d.shell);
    assert!(
        d.shell
            .iter()
            .any(|r| matches!(r, lince_wire::ShellRequest::SetEditMode(true)))
    );
    let map = d.items[&1].hit.last().unwrap().0.clone();
    assert!(
        map.regions()
            .iter()
            .any(|r| r.target.0 == first && r.flags & lince_wire::hit_flags::TOOLTIP != 0)
    );
    assert_eq!(d.w().alloc_item(), None, "no block granted yet");
    d.send(UiEvent::ItemBlock {
        first: 100,
        count: 2,
    });
    d.send(UiEvent::ItemBlock {
        first: 500,
        count: 64,
    });
    d.pump();
    let ids: Vec<_> = (0..3).filter_map(|_| d.w().alloc_item()).collect();
    assert_eq!(ids, vec![100, 101, 500]);
    d.w().declare(
        500,
        "Palette",
        Rc::new(|w: &mut World, _, root| {
            w.label(root, LayoutStyle::default(), ink(13.0), "palette");
        }),
        lince_content::world::DeclareAt {
            workspace: 0,
            pose: lince_content::vocab::Pose::flat(400.0, 300.0),
            size: [320.0, 200.0],
            layer: lince_content::vocab::layer::MENU,
        },
    );
    d.w()
        .pin(500, Some(lince_content::vocab::ScreenPin::at([16.0, 16.0])));
    d.pump();
    assert_eq!(d.c.w.items[&500].size, [320.0, 200.0]);
    assert!(d.shell.iter().any(|r| matches!(r, lince_wire::ShellRequest::Declare { item: 500, size, .. } if *size == [320.0, 200.0])));
    assert!(d.shell.iter().any(|r| matches!(
        r,
        lince_wire::ShellRequest::Pin {
            item: 500,
            pin: Some(_)
        }
    )));
}

/// A slider, a combo box, tabs and a modal dialog state what they are; `Wait::Value`
/// reads a non-text control's value.
#[test]
fn sliders_combo_boxes_tabs_and_dialogs_state_what_they_are() {
    let mut d = double();
    d.w().add_item(
        1,
        "Controls",
        Rc::new(|w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
                panel(),
            );
            let dialog = w.node(
                col,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            w.semantics(
                dialog,
                Semantics {
                    role: Role::Dialog,
                    name: Some("Edit".into()),
                    modal: true,
                    ..Default::default()
                },
            );
            let s = w.label(dialog, LayoutStyle::default(), ink(13.0), "Size");
            w.semantics(
                s,
                Semantics {
                    role: Role::Slider,
                    name: Some("Size".into()),
                    value: Some("14 px".into()),
                    range: Some([14.0, 8.0, 72.0, 1.0]),
                    ..Default::default()
                },
            );
            let c = w.label(dialog, LayoutStyle::default(), ink(13.0), "Lato");
            w.semantics(
                c,
                Semantics {
                    role: Role::ComboBox,
                    name: Some("Font".into()),
                    value: Some("Lato".into()),
                    expanded: Some(false),
                    ..Default::default()
                },
            );
            let tabs = w.node(dialog, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
            w.semantics(
                tabs,
                Semantics {
                    role: Role::TabList,
                    name: Some("Sections".into()),
                    ..Default::default()
                },
            );
            for (name, on) in [("Text", true), ("Colour", false)] {
                let t = w.label(tabs, LayoutStyle::default(), ink(13.0), name);
                w.semantics(
                    t,
                    Semantics {
                        role: Role::Tab,
                        selected: Some(on),
                        ..Default::default()
                    },
                );
            }
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.attach();
    d.wait(Wait::Value(Role::Slider, "Size".into(), "14 px".into()), 3)
        .unwrap();
    d.wait(Wait::Value(Role::ComboBox, "Font".into(), "Lato".into()), 3)
        .unwrap();
    d.pump();
    let updates = d.c.take_access_updates();
    let nodes: Vec<&accesskit::Node> = updates
        .iter()
        .flat_map(|u| u.nodes.iter().map(|(_, n)| n))
        .collect();
    assert!(nodes.iter().any(|n| n.role() == accesskit::Role::Slider
        && n.numeric_value() == Some(14.0)
        && n.max_numeric_value() == Some(72.0)));
    assert!(
        nodes
            .iter()
            .any(|n| n.role() == accesskit::Role::ComboBox && n.is_expanded() == Some(false))
    );
    assert!(nodes.iter().any(|n| n.role() == accesskit::Role::Tab
        && n.is_selected() == Some(true)
        && n.label() == Some("Text")));
    assert!(
        nodes
            .iter()
            .any(|n| n.role() == accesskit::Role::Dialog && n.is_modal())
    );
}

/// The focus ring shows around a control the keyboard focused and not after a
/// press; a picker paint is drawn by the Stage's picker kinds.
#[test]
fn the_focus_ring_follows_the_keyboard_and_pickers_are_painted() {
    let mut d = double();
    let swatch = Rc::new(Cell::new(0));
    let s2 = swatch.clone();
    d.w().add_item(
        1,
        "Picker",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0).pad(6.0),
                panel(),
            );
            for name in ["One", "Two"] {
                let b = w.label(col, LayoutStyle::default().pad(4.0), ink(13.0), name);
                w.semantics(
                    b,
                    Semantics {
                        role: Role::Button,
                        ..Default::default()
                    },
                );
                w.on_click(b, Action::Fn(Rc::new(|_, _| {})));
                w.rows.handlers.entry(b).or_default().focusable = true;
            }
            let sq = w.node(
                col,
                NodeKind::Box,
                LayoutStyle::default().fixed(100.0, 100.0),
                Visual {
                    fill: rgba(255, 0, 0, 255),
                    ..Visual::NONE
                },
            );
            s2.set(sq);
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.attach();
    let ring = |d: &StageDouble| {
        d.prims(1)
            .iter()
            .filter(|(p, _)| {
                p.kind_bits() == lince_wire::Kind::Rect as u32 && p.colour == 0 && p.a[2] > 0.0
            })
            .count()
    };
    let before = ring(&d);
    d.focus = Some(1);
    d.press_key(lince_content::text::keys::keysym::TAB, Mods(0));
    assert!(d.c.w.focus_by_keyboard);
    assert_eq!(
        ring(&d),
        before + 1,
        "a ring around the control the keyboard focused"
    );
    d.click(Role::Button, "Two").unwrap();
    assert!(!d.c.w.focus_by_keyboard);
    assert_eq!(ring(&d), before);
    d.w().set_paint(
        swatch.get(),
        lince_content::world::Paint::PickerHsv { hue: 120.0 },
    );
    d.pump();
    let hsv: Vec<u32> = d
        .prims(1)
        .iter()
        .filter(|(p, _)| p.kind_bits() == lince_wire::Kind::PickerHsv as u32)
        .map(|(p, _)| p.colour)
        .collect();
    assert_eq!(
        hsv,
        vec![0xFF00_0000 | (65535.0f32 / 3.0).round() as u32],
        "opaque, a third of a turn"
    );
}

/// The focus ring stands clear of its control, as the old outline did: 2 px out, then its 2 px
/// width; a control that asks for more (the old Square's 4 px) gets it.
#[test]
fn the_focus_ring_is_drawn_2_px_outside_the_control_or_the_controls_own_offset() {
    let mut d = double();
    d.w().add_item(
        1,
        "Ring",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().gap(20.0).pad(20.0),
                panel(),
            );
            for (name, fill, offset) in [
                ("Plain", rgba(200, 0, 0, 255), None),
                ("Square", rgba(0, 200, 0, 255), Some(4.0)),
            ] {
                let b = w.node(
                    col,
                    NodeKind::Box,
                    LayoutStyle::default().fixed(60.0, 30.0),
                    Visual {
                        fill,
                        ..Visual::NONE
                    },
                );
                w.semantics(
                    b,
                    Semantics {
                        role: Role::Button,
                        name: Some(name.into()),
                        ..Default::default()
                    },
                );
                w.on_click(b, Action::Fn(Rc::new(|_, _| {})));
                let h = w.rows.handlers.entry(b).or_default();
                h.focusable = true;
                h.ring_offset = offset;
            }
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.attach();
    let rect_of = |d: &StageDouble, colour: u32| {
        d.prims(1)
            .iter()
            .find(|(p, _)| p.kind_bits() == lince_wire::Kind::Rect as u32 && p.colour == colour)
            .map(|(p, _)| p.a)
            .expect("drawn")
    };
    let ring = |d: &StageDouble| {
        d.prims(1)
            .iter()
            .find(|(p, _)| {
                p.kind_bits() == lince_wire::Kind::Rect as u32 && p.colour == 0 && p.a[2] > 0.0
            })
            .map(|(p, _)| p.a)
            .expect("a ring")
    };
    d.focus = Some(1);
    for (colour, out) in [(rgba(200, 0, 0, 255), 4.0), (rgba(0, 200, 0, 255), 6.0)] {
        d.press_key(lince_content::text::keys::keysym::TAB, Mods(0));
        assert!(d.c.w.focus_by_keyboard);
        let b = rect_of(&d, colour);
        assert_eq!(
            ring(&d),
            [b[0] - out, b[1] - out, b[2] + 2.0 * out, b[3] + 2.0 * out],
            "offset and width outside the box"
        );
    }
}

/// Strokes over a node (`World::set_strokes`, a dial's track and hand): one `Line` prim each in
/// the node's space, with its width; replacing them repaints, an empty list removes them, and
/// nothing else in the item is re-encoded by a change of strokes alone.
#[test]
fn strokes_are_drawn_as_lines_over_their_node() {
    use lince_content::world::Stroke;
    let mut d = double();
    let face = Rc::new(Cell::new(0));
    let f2 = face.clone();
    d.w().add_item(
        1,
        "Dial",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().pad(10.0),
                panel(),
            );
            let n = w.node(
                col,
                NodeKind::Box,
                LayoutStyle::default().fixed(100.0, 100.0),
                Visual::NONE,
            );
            f2.set(n);
        }),
    );
    d.place(1, [0.0, 0.0], [200.0, 200.0], Lod::Live);
    d.pump();
    let lines = |d: &StageDouble| {
        d.prims(1)
            .iter()
            .filter(|(p, _)| p.kind_bits() == lince_wire::Kind::Line as u32)
            .map(|(p, _)| p.a)
            .collect::<Vec<_>>()
    };
    assert!(lines(&d).is_empty());
    let hand = Stroke {
        a: [50.0, 50.0],
        b: [50.0, 10.0],
        width: 3.0,
        colour: rgba(20, 20, 20, 255),
    };
    let tick = Stroke {
        a: [50.0, 0.0],
        b: [50.0, 4.0],
        width: 1.0,
        colour: rgba(20, 20, 20, 255),
    };
    d.w().set_strokes(face.get(), Rc::from(vec![hand, tick]));
    d.pump();
    assert_eq!(
        lines(&d),
        vec![[60.0, 60.0, 60.0, 20.0], [60.0, 10.0, 60.0, 14.0]]
    );
    let widths: Vec<u32> = d
        .prims(1)
        .iter()
        .filter(|(p, _)| p.kind_bits() == lince_wire::Kind::Line as u32)
        .map(|(p, _)| p.style_id().0)
        .collect();
    assert_ne!(widths[0], widths[1], "two widths, two styles");
    let moved = Stroke {
        b: [90.0, 50.0],
        ..hand
    };
    d.w().set_strokes(face.get(), Rc::from(vec![moved, tick]));
    d.pump();
    assert_eq!(lines(&d)[0], [60.0, 60.0, 100.0, 60.0]);
    d.w().set_strokes(face.get(), Rc::from(Vec::new()));
    d.pump();
    assert!(lines(&d).is_empty(), "an empty list removes them");
}

/// Camera dwell keeps running between virtual steps. The 256-lamp room
/// must show its Pause control when the builder pans back to it.
#[test]
fn a_frozen_simulation_does_not_freeze_returning_controls() {
    use lince_wire::time::{real_ns, test_clock};

    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            test_clock::install(None);
        }
    }

    let mut d = double();
    let clock = test_clock::VirtualClock::new();
    clock.advance(60_000_000_000);
    test_clock::install(Some(clock.clone()));
    let _clear = Clear;
    let frozen = clock.now();
    assert_eq!(lince_wire::now_ns(), frozen);
    d.w().add_item(1, "Room", Rc::new(|w: &mut World, _, root| {
        w.label(root, LayoutStyle::default(), ink(14.0), "Pause");
    }));
    d.moving = true;
    d.c.sched.promote_dwell_ns = 10_000_000_000;
    let start = real_ns();
    d.place(1, [0.0, 0.0], [200.0, 80.0], Lod::Live);
    d.pump();
    let since = d.c.w.items[&1].live_at.unwrap();
    assert!((start..=real_ns()).contains(&since));
    assert!(!d.c.w.items[&1].is_live());
    // Advance the camera dwell independently, without a wall-clock sleep.
    d.c.sched.promote_dwell_ns = real_ns() - since;
    assert!(d.c.deferred_due());
    d.pump();
    assert!(d.c.w.items[&1].is_live());
    assert_eq!(lince_wire::now_ns(), frozen);
}

/// The promotion dwell (C-61) is for cards that sweep through a view in motion (`Demand::moving`).
/// A card shown while the view is still, and an element shown by request, are built as soon as
/// they are asked for: one Content declared, pinned to the screen or opened as a popup, or one a
/// component marked immediate (a toolbar shown by a reveal), even when the view moves.
#[test]
fn elements_shown_by_request_skip_the_promotion_dwell() {
    use lince_content::world::{Builder, DeclareAt};
    use lince_wire::dynamics::Pose;
    use lince_wire::screen::ScreenPin;
    let mut d = double();
    d.c.sched.promote_dwell_ns = 10_000_000_000;
    let card: Builder = Rc::new(|w: &mut World, _, root| {
        w.label(root, LayoutStyle::default(), ink(14.0), "Card");
    });
    d.w().add_item(1, "Card", card.clone());
    d.w().add_item(2, "Toolbar", card.clone());
    d.w().set_immediate(2, true);
    d.w().add_item(3, "Corner mark", card.clone());
    d.w().pin(3, Some(ScreenPin::at([8.0, 8.0])));
    d.w().declare(
        4,
        "Panel",
        card.clone(),
        DeclareAt {
            workspace: 0,
            pose: Pose::flat(0.0, 300.0),
            size: [200.0, 80.0],
            layer: 0,
        },
    );
    d.moving = true;
    d.place(1, [0.0, 0.0], [200.0, 80.0], Lod::Live);
    d.place(2, [0.0, 100.0], [200.0, 80.0], Lod::Live);
    d.moving = false;
    for (item, y) in [(3u32, 200.0f32), (4, 300.0)] {
        d.place(item, [0.0, y], [200.0, 80.0], Lod::Live);
    }
    d.w().add_item(5, "Card shown while still", card.clone());
    d.place(5, [0.0, 400.0], [200.0, 80.0], Lod::Live);
    d.pump();
    assert!(
        !d.c.w.items[&1].is_live(),
        "a card brought in by motion waits out its dwell"
    );
    assert!(
        d.c.w.items[&5].is_live(),
        "a card shown while the view is still is built at once"
    );
    for item in [2u32, 3, 4] {
        assert!(
            d.c.w.items[&item].is_live(),
            "item {item}, shown by request, is built at once"
        );
    }
}

/// A label with colour spans paints each glyph in its span's colour (syntax colours); a change
/// of colours alone paints again without a new text.
#[test]
fn a_rich_label_paints_its_spans() {
    use lince_content::reactive::Signal;
    let mut d = double();
    let red = rgba(200, 30, 30, 255);
    let blue = rgba(30, 30, 200, 255);
    let colour: Rc<Cell<Option<Signal<u32>>>> = Rc::new(Cell::new(None));
    let c2 = colour.clone();
    d.w().add_item(
        1,
        "Code",
        Rc::new(move |w: &mut World, _, root| {
            let s = w.signal(red);
            c2.set(Some(s));
            w.bound_rich_label(root, LayoutStyle::default(), ink(14.0), move |w| {
                let c = w.get(s);
                (Arc::from("let x = 1;"), Some(Arc::from(vec![(0..3, c)])))
            });
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 40.0], Lod::Live);
    d.pump();
    let glyph_colours = |d: &mut StageDouble| -> Vec<u32> {
        d.prims(1)
            .iter()
            .filter(|(p, _)| p.kind_bits() == lince_wire::Kind::Glyph as u32)
            .map(|(p, _)| p.colour)
            .collect()
    };
    let g = glyph_colours(&mut d);
    assert_eq!(
        g.iter().filter(|c| **c == red).count(),
        3,
        "l e t in red: {g:x?}"
    );
    assert_eq!(
        g.iter().filter(|c| **c == ink(14.0).colour).count(),
        g.len() - 3
    );
    let s = colour.get().unwrap();
    d.w().set(s, blue);
    d.pump();
    let g = glyph_colours(&mut d);
    assert_eq!(
        g.iter().filter(|c| **c == blue).count(),
        3,
        "repainted: {g:x?}"
    );
}

/// A value control (a slider): its region asks the Stage to drag it and names the thumb the
/// Stage moves, which travels the track's padding box; the Stage's fractions reach its handler,
/// only while the control is the one the Stage saw (C12.3, DS-33).
#[test]
fn a_value_control_is_dragged_by_the_stage_and_its_fractions_reach_the_handler() {
    use lince_content::rows::{ValueHandler, ValueSpec};
    use lince_wire::{ValuePhase, hit_flags};
    let mut d = double();
    type Got = Option<([f32; 2], ValuePhase)>;
    let got: Rc<Cell<Got>> = Rc::new(Cell::new(None));
    let track = Rc::new(Cell::new(0));
    let thumb = Rc::new(Cell::new(0));
    let (g2, t2, th2) = (got.clone(), track.clone(), thumb.clone());
    d.w().add_item(
        1,
        "Slider",
        Rc::new(move |w: &mut World, _, root| {
            let tr = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fixed(220.0))
                    .h(Sizing::Fixed(24.0))
                    .pad(10.0),
                panel(),
            );
            let th = w.owner_node(
                tr,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fixed(20.0))
                    .h(Sizing::Fixed(4.0)),
                Visual {
                    fill: rgba(30, 90, 220, 255),
                    ..Visual::NONE
                },
            );
            t2.set(tr);
            th2.set(th);
            let g3 = g2.clone();
            let h: ValueHandler =
                Rc::new(move |_w: &mut World, _n, f, phase| g3.set(Some((f, phase))));
            w.rows.handlers.entry(tr).or_default().value = Some((
                ValueSpec {
                    axes: [true, false],
                    steps: [10, 0],
                    thumb: Some(th),
                },
                h,
            ));
            w.semantics(
                tr,
                Semantics {
                    role: Role::Slider,
                    name: Some("Volume".into()),
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 60.0], Lod::Live);
    d.pump();
    let (tr, th) = (track.get(), thumb.get());
    let map = d.items[&1].hit.last().expect("a hit map").0.clone();
    let region = map
        .regions()
        .iter()
        .find(|r| r.target == NodeRef(tr))
        .expect("the track's region");
    assert!(region.flags & hit_flags::VALUE != 0);
    let vt = map.value_of(NodeRef(tr)).expect("its value track");
    assert_eq!(vt.axes, [true, false]);
    assert_eq!(vt.steps, [10, 0]);
    assert_eq!(
        vt.thumb, d.c.w.rows.inner[th as usize],
        "the thumb's own node"
    );
    assert!((vt.at1[0] - vt.at0[0] - 180.0).abs() < 0.5, "{vt:?}");
    let ver = d.c.w.rows.ver[tr as usize];
    d.send(UiEvent::Value {
        item: 1,
        node: NodeRef(tr),
        bind_gen: ver,
        fraction: [0.5, 0.0],
        phase: ValuePhase::Begin,
    });
    d.pump();
    assert_eq!(got.get(), Some(([0.5, 0.0], ValuePhase::Begin)));
    got.set(None);
    d.send(UiEvent::Value {
        item: 1,
        node: NodeRef(tr),
        bind_gen: ver.wrapping_add(1),
        fraction: [0.9, 0.0],
        phase: ValuePhase::Move,
    });
    d.pump();
    assert_eq!(got.get(), None);
}

/// A tooltip shows at once (no hover delay, TT10): the shell event names the control's text and
/// whether it is anchored, and `show_tooltip` asks the Stage to place the tip over the control.
#[test]
fn a_tooltip_is_shown_at_once_over_its_control() {
    use lince_content::world::ShellEvent;
    use lince_wire::ShellRequest;
    let mut d = double();
    let button = Rc::new(Cell::new(0));
    let b2 = button.clone();
    d.w().add_item(
        1,
        "Toolbar",
        Rc::new(move |w: &mut World, _, root| {
            let b = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fixed(22.0))
                    .h(Sizing::Fixed(22.0)),
                panel(),
            );
            w.on_click(b, Action::Fn(Rc::new(|_w: &mut World, _n| {})));
            let h = w.rows.handlers.entry(b).or_default();
            h.tooltip = Some(Arc::from("Zoom in"));
            h.tooltip_anchored = true;
            b2.set(b);
        }),
    );
    d.w().add_item(
        2,
        "Tip",
        Rc::new(|w: &mut World, _, root| {
            w.label(root, LayoutStyle::default(), ink(14.0), "Zoom in");
        }),
    );
    type Heard = Vec<(bool, Option<Arc<str>>, bool)>;
    let heard: Rc<RefCell<Heard>> = Rc::new(RefCell::new(Vec::new()));
    let h2 = heard.clone();
    d.w()
        .on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
            if let ShellEvent::Tooltip {
                node,
                on,
                text,
                anchored,
                ..
            } = ev
            {
                h2.borrow_mut().push((*on, text.clone(), *anchored));
                if *on {
                    w.show_tooltip(2, *node, [80.0, 30.0], *anchored);
                }
            }
        }));
    d.place(1, [0.0, 0.0], [200.0, 40.0], Lod::Live);
    d.pump();
    let b = button.get();
    let ver = d.c.w.rows.ver[b as usize];
    d.send(UiEvent::Tooltip {
        item: 1,
        node: NodeRef(b),
        bind_gen: ver,
        on: true,
        by_keyboard: false,
    });
    d.keep_txns = true;
    d.pump();
    assert_eq!(
        heard.borrow().as_slice(),
        &[(true, Some(Arc::from("Zoom in")), true)]
    );
    let asked = d.shell.iter().any(|r| {
        matches!(
            r,
            ShellRequest::Tooltip {
                item: 2,
                anchor: 1,
                anchored: true,
                ..
            }
        )
    });
    assert!(asked, "the tip is placed by the Stage: {:?}", d.shell);
    assert!(
        !d.c.w.tooltip_setting(),
        "the tooltip setting is off by default (TT5)"
    );
}

/// The Program's turn-end hook runs once at the end of a turn in which component code ran (a click
/// here), before that turn's transaction, and never at rest.
#[test]
fn a_turn_end_hook_runs_after_component_code_and_never_at_rest() {
    let mut d = double();
    let clicks = Rc::new(Cell::new(0));
    let h = clicks.clone();
    d.w().add_item(
        1,
        "Buttons",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(8.0),
                panel(),
            );
            let b = w.label(col, LayoutStyle::default().pad(4.0), ink(14.0), "Press me");
            let h = h.clone();
            w.on_click(b, Action::Fn(Rc::new(move |_, _| h.set(h.get() + 1))));
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [200.0, 100.0], Lod::Live);
    d.pump();
    d.attach();
    let seen: Rc<RefCell<Vec<u32>>> = Rc::default();
    let (s2, c2) = (seen.clone(), clicks.clone());
    d.w().on_turn_end(Rc::new(move |_w: &mut World| {
        s2.borrow_mut().push(c2.get())
    }));
    for _ in 0..10 {
        d.pump();
    }
    assert!(
        seen.borrow().is_empty(),
        "at rest: no turn ran component code, the hook never ran"
    );
    d.click(Role::Button, "Press me").unwrap();
    assert_eq!(*seen.borrow(), vec![1], "once, after the click's handler");
    for _ in 0..10 {
        d.pump();
    }
    assert_eq!(seen.borrow().len(), 1, "and not again at rest");
}

/// Removing elements frees their rows and tells the Stage in the same transaction
/// (`ShellRequest::Remove`): a removal is never half done.
#[test]
fn removing_items_frees_their_rows_and_tells_the_stage_at_once() {
    let mut d = double();
    for id in [1, 2, 3] {
        d.w().add_item(
            id,
            "Box",
            Rc::new(|w: &mut World, _, root| {
                w.label(root, LayoutStyle::default(), ink(14.0), "an element");
            }),
        );
        d.place(id, [0.0, id as f32 * 60.0], [200.0, 50.0], Lod::Live);
    }
    d.pump();
    d.keep_txns = true;
    let before = d.txns.len();
    d.w().remove(&[1, 3]);
    d.pump();
    assert!(
        !d.c.w.items.contains_key(&1) && !d.c.w.items.contains_key(&3),
        "gone from Content"
    );
    assert!(d.c.w.items.contains_key(&2), "the other stays");
    let removed: Vec<Vec<u32>> = d
        .shell
        .iter()
        .filter_map(|r| match r {
            lince_wire::ShellRequest::Remove { items } => Some(items.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(removed, vec![vec![1, 3]], "one request for both");
    assert_eq!(d.txns.len(), before + 1, "in one transaction");
    d.w().remove(&[]);
    d.pump();
    assert_eq!(
        d.shell
            .iter()
            .filter(|r| matches!(r, lince_wire::ShellRequest::Remove { .. }))
            .count(),
        1
    );
}

/// The Stage's selection reaches components as a shell event, in the order selected (for the edit
/// panel), and a Stage command goes out as a request.
#[test]
fn the_selection_reaches_components_and_a_stage_command_goes_out() {
    let mut d = double();
    let heard: Rc<RefCell<Vec<Vec<u32>>>> = Rc::default();
    let h = heard.clone();
    d.w().on_shell(Rc::new(
        move |_w: &mut World, ev: &lince_content::world::ShellEvent| {
            if let lince_content::world::ShellEvent::Selection { items, .. } = ev {
                h.borrow_mut().push(items.clone());
            }
        },
    ));
    d.send(UiEvent::Selection {
        items: vec![7, 3],
        windows: vec![],
    });
    d.send(UiEvent::Selection {
        items: vec![],
        windows: vec![],
    });
    d.pump();
    assert_eq!(*heard.borrow(), vec![vec![7, 3], vec![]]);
    d.w()
        .stage_command(lince_wire::screen::command::DELETE_SELECTION);
    d.pump();
    assert!(d.shell.iter().any(|r| matches!(r, lince_wire::ShellRequest::Command { command } if *command == lince_wire::screen::command::DELETE_SELECTION)));
}

/// A compact group's members and the switcher's session reach components as shell events, and a component
/// names its tab strip and activates a placement through the World (stage DS-87, DS-89; Elements'
/// tab strip and switcher list).
#[test]
fn tile_groups_and_the_switcher_reach_components_and_a_tab_strip_is_asked_for() {
    use lince_content::vocab::{Placed, SwitchEntry, SwitcherEvent};
    use lince_content::world::ShellEvent;
    let mut d = double();
    let heard: Rc<RefCell<Vec<ShellEvent>>> = Rc::default();
    let h = heard.clone();
    d.w()
        .on_shell(Rc::new(move |_w: &mut World, ev: &ShellEvent| {
            if matches!(ev, ShellEvent::TileGroup { .. } | ShellEvent::Switcher(_)) {
                h.borrow_mut().push(ev.clone());
            }
        }));
    let members = vec![Placed::Item(7), Placed::Window(3)];
    let entry = SwitchEntry {
        target: Placed::Item(7),
        workspace: 2,
    };
    d.send(UiEvent::TileGroup {
        workspace: 2,
        group: 9,
        members: members.clone(),
        active: 1,
    });
    d.send(UiEvent::Switcher(SwitcherEvent::Opened {
        entries: vec![entry],
        selected: 0,
        output: 0,
    }));
    d.send(UiEvent::Switcher(SwitcherEvent::Closed {
        chosen: Some(entry),
    }));
    d.pump();
    assert_eq!(
        *heard.borrow(),
        vec![
            ShellEvent::TileGroup {
                workspace: 2,
                group: 9,
                members,
                active: 1
            },
            ShellEvent::Switcher(SwitcherEvent::Opened {
                entries: vec![entry],
                selected: 0,
                output: 0
            }),
            ShellEvent::Switcher(SwitcherEvent::Closed {
                chosen: Some(entry)
            })
        ]
    );
    d.w().add_item(
        40,
        "Tabs",
        Rc::new(|w: &mut World, _, root| {
            w.label(root, LayoutStyle::default(), ink(12.0), "tabs");
        }),
    );
    d.w().tab_strip(40, 9, 28.0);
    d.w().activate(Placed::Window(3));
    d.pump();
    assert!(d.shell.iter().any(|r| matches!(r, lince_wire::ShellRequest::TabStrip { item: 40, group: 9, height } if *height == 28.0)), "{:?}", d.shell);
    assert!(d.shell.iter().any(|r| matches!(
        r,
        lince_wire::ShellRequest::Activate {
            target: Placed::Window(3)
        }
    )));
    d.w().join_tile(vec![Placed::Item(7)], Placed::Window(3));
    d.pump();
    assert!(d.shell.iter().any(|r| matches!(r, lince_wire::ShellRequest::JoinTile { members, into: Placed::Window(3) } if *members == vec![Placed::Item(7)])));
    assert!(
        d.c.w.immediate.contains(&40),
        "a tab strip is built as soon as it is asked for"
    );
}

/// A frame marked as the element's body in edit mode carries `EDIT_BODY` in its region, beneath
/// the controls drawn over it (stage DS-38).
#[test]
fn an_edit_body_frame_marks_its_region() {
    let mut d = double();
    let frame = Rc::new(Cell::new(0u32));
    let f2 = frame.clone();
    d.w().add_item(
        1,
        "Panel",
        Rc::new(move |w: &mut World, _, root| {
            let f = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fixed(200.0))
                    .h(Sizing::Fill(1.0))
                    .pad(8.0),
                panel(),
            );
            w.rows.handlers.entry(f).or_default().edit_body = true;
            let b = w.label(f, LayoutStyle::default().pad(4.0), ink(14.0), "A control");
            w.on_click(b, Action::Fn(Rc::new(|_, _| {})));
            f2.set(f);
        }),
    );
    d.place(1, [0.0, 0.0], [600.0, 300.0], Lod::Live);
    d.pump();
    let map = d.items[&1].hit.last().expect("a hit map").0.clone();
    let f = frame.get();
    let frame_region = map
        .regions()
        .iter()
        .position(|r| r.target.0 == f)
        .expect("the frame's region");
    assert_ne!(
        map.regions()[frame_region].flags & lince_wire::hit_flags::EDIT_BODY,
        0,
        "the frame carries EDIT_BODY"
    );
    let control = map
        .regions()
        .iter()
        .position(|r| r.target.0 != f && r.flags & lince_wire::hit_flags::CLICK != 0)
        .expect("the control's region");
    assert!(
        control > frame_region,
        "the control's region comes after, above the frame"
    );
    assert!(
        map.regions()
            .iter()
            .filter(|r| r.target.0 != f)
            .all(|r| r.flags & lince_wire::hit_flags::EDIT_BODY == 0),
        "only the frame"
    );
}

/// Keys nothing focused used go to the item's root: every key while nothing inside has focus
/// (then Tab enters the item), and the keys a focused control leaves, before Escape gives the
/// focus up. A root with key handlers only keeps the body's region.
#[test]
fn keys_left_by_controls_reach_the_item_root() {
    use lince_content::text::keys::keysym;
    let mut d = double();
    let heard: Rc<RefCell<Vec<u32>>> = Rc::default();
    let clicks = Rc::new(Cell::new(0));
    let (h, c) = (heard.clone(), clicks.clone());
    d.w().add_item(
        1,
        "Dialog",
        Rc::new(move |w: &mut World, _, root| {
            let h = h.clone();
            w.rows.handlers.entry(root).or_default().key =
                Some(Rc::new(move |_: &mut World, _, ks, _| {
                    if ks == keysym::TAB {
                        return false;
                    }
                    h.borrow_mut().push(ks);
                    true
                }));
            let b = w.label(root, LayoutStyle::default().pad(4.0), ink(14.0), "OK");
            let c = c.clone();
            w.on_click(b, Action::Fn(Rc::new(move |_, _| c.set(c.get() + 1))));
            w.rows.handlers.entry(b).or_default().focusable = true;
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 100.0], Lod::Live);
    d.pump();
    let map = d.items[&1].hit.last().expect("a hit map").0.clone();
    let root = d.w().items[&1].root;
    assert!(
        map.regions()
            .iter()
            .all(|r| r.target.0 != root || r.flags == lince_wire::hit_flags::DRAG),
        "the root's region is the body's only"
    );
    d.focus = Some(1);
    d.press(u32::from(b'a'));
    assert_eq!(
        *heard.borrow(),
        vec![u32::from(b'a')],
        "nothing focused: the root hears every key"
    );
    d.press(keysym::TAB);
    assert!(
        d.w().focus.is_some(),
        "the root left Tab: it entered the item"
    );
    d.press(keysym::RETURN);
    assert_eq!(clicks.get(), 1, "the focused button takes Return");
    d.press(keysym::ESCAPE);
    assert_eq!(
        *heard.borrow(),
        vec![u32::from(b'a'), keysym::ESCAPE],
        "the button left Escape to the root"
    );
    assert!(
        d.w().focus.is_some(),
        "the root used Escape: the focus stays"
    );
    d.press(u32::from(b'x'));
    assert_eq!(heard.borrow().last(), Some(&u32::from(b'x')));
}

/// Undo is per feature (stage DS-84): an undo chord a focused element does not use — `Ctrl+Z`,
/// `Ctrl+Shift+Z`, `Ctrl+Y` — goes to the Stage's command, which undoes the scene's change; a
/// focused text field undoes its own text and keeps the key, and so does an element whose root
/// takes it.
#[test]
fn an_undo_chord_no_element_uses_undoes_the_scenes_change() {
    use lince_content::text::keys::keysym;
    use lince_content::world::FieldBinding;
    use lince_wire::ShellRequest;
    use lince_wire::screen::command::{REDO, UNDO};
    let mut d = double();
    let field: Rc<Cell<NodeIdx>> = Rc::new(Cell::new(lince_content::rows::NIL));
    let f2 = field.clone();
    d.w().add_item(
        1,
        "Panel",
        Rc::new(move |w: &mut World, _, root| {
            let f = w.field(
                root,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                panel(),
                ink(14.0),
                FieldBinding::Local,
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Name".into()),
                    ..Default::default()
                },
            );
            f2.set(f);
        }),
    );
    d.w().add_item(
        2,
        "Drawing",
        Rc::new(move |w: &mut World, _, root| {
            w.rows.handlers.entry(root).or_default().key_mods =
                Some(Rc::new(move |_: &mut World, _, ks, mods: Mods, _| {
                    mods.has(Mods::CTRL) && ks == keysym::LOWER_Z
                }));
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 60.0], Lod::Live);
    d.place(2, [0.0, 100.0], [300.0, 60.0], Lod::Live);
    d.pump();
    let commands = |d: &mut StageDouble| -> Vec<u32> {
        d.shell
            .drain(..)
            .filter_map(|r| match r {
                ShellRequest::Command { command } => Some(command),
                _ => None,
            })
            .collect()
    };
    let ctrl = Mods(Mods::CTRL);
    d.focus = Some(1);
    d.shell.clear();
    d.press_key(keysym::LOWER_Z, ctrl);
    d.press_key(0x5a, Mods(Mods::CTRL | Mods::SHIFT));
    d.press_key(keysym::LOWER_Y, ctrl);
    d.press_key(0x5a, Mods(Mods::CTRL | Mods::CAPS_LOCK));
    assert_eq!(commands(&mut d), vec![UNDO, REDO, REDO, UNDO]);
    d.press_key(keysym::LOWER_Z, Mods(Mods::CTRL | Mods::ALT));
    d.press_key(keysym::LOWER_Z, Mods(0));
    assert!(
        commands(&mut d).is_empty(),
        "another chord, and z alone, are not undo"
    );
    d.w().set_focus(Some(field.get()));
    d.pump();
    d.press_key(keysym::LOWER_Z, ctrl);
    d.press_key(keysym::LOWER_Y, ctrl);
    assert!(
        commands(&mut d).is_empty(),
        "a text field keeps its undo chords"
    );
    d.w().set_focus(None);
    d.focus = Some(2);
    d.press_key(keysym::LOWER_Z, ctrl);
    d.press_key(keysym::LOWER_Y, ctrl);
    assert_eq!(commands(&mut d), vec![REDO]);
}

/// A press on a control that can be dragged out becomes a drag after 5 px of travel: the offer is
/// built then, once, and the Stage is asked (`ShellRequest::DragOut`); a shorter travel stays a
/// click. Where it ended reaches the control, and a drop on the canvas reaches every component
/// (stage DS-43).
#[test]
fn a_press_that_travels_5_px_drags_content_out() {
    use lince_content::drag::{DragEnd, DragOffer};
    use lince_content::world::ShellEvent;
    use lince_wire::{DragBytes, DropAt, ShellRequest};
    let mut d = double();
    let (built, clicks) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let ends: Rc<RefCell<Vec<DragEnd>>> = Rc::default();
    let (b2, c2, e2) = (built.clone(), clicks.clone(), ends.clone());
    d.w().add_item(
        1,
        "Card",
        Rc::new(move |w: &mut World, _, root| {
            let t = w.label(root, LayoutStyle::default().pad(4.0), ink(14.0), "Buy milk");
            let c = c2.clone();
            w.on_click(t, Action::Fn(Rc::new(move |_, _| c.set(c.get() + 1))));
            let b = b2.clone();
            let e = e2.clone();
            w.drag_out(
                t,
                Rc::new(move |_: &mut World, _| {
                    b.set(b.get() + 1);
                    Some(DragOffer::text("Buy milk"))
                }),
                Some(Rc::new(move |_: &mut World, _, end| {
                    e.borrow_mut().push(end)
                })),
            );
        }),
    );
    let drops: Rc<RefCell<Vec<ShellEvent>>> = Rc::default();
    let dr = drops.clone();
    let root = d.w().rt.root();
    d.w().within(root, |w| {
        w.on_shell(Rc::new(move |_: &mut World, ev: &ShellEvent| {
            if matches!(ev, ShellEvent::Dropped { .. }) {
                dr.borrow_mut().push(ev.clone());
            }
        }))
    });
    d.place(1, [0.0, 0.0], [300.0, 100.0], Lod::Live);
    d.pump();
    let (item, node, bind_gen, local, flags) = d.hit([10.0, 10.0]).expect("the label's region");
    assert_ne!(
        flags & lince_wire::hit_flags::DRAG,
        0,
        "it says it can be dragged"
    );
    let pointer = |d: &mut StageDouble, seq: u64, kind: PointerKind, at: [f32; 2]| {
        d.send(UiEvent::Pointer {
            seq,
            source: PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind,
            local: at,
            mods: Mods(0),
            pen: None,
            time: 0,
        });
    };
    pointer(
        &mut d,
        200,
        PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        local,
    );
    pointer(&mut d, 201, PointerKind::Motion, [local[0] + 4.0, local[1]]);
    pointer(
        &mut d,
        202,
        PointerKind::Release {
            button: button::LEFT,
        },
        local,
    );
    d.pump();
    assert_eq!(
        (clicks.get(), built.get()),
        (1, 0),
        "under 5 px it stays a click, and nothing is offered"
    );
    assert!(
        !d.shell
            .iter()
            .any(|r| matches!(r, ShellRequest::DragOut { .. }))
    );
    pointer(
        &mut d,
        203,
        PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        local,
    );
    pointer(&mut d, 204, PointerKind::Motion, [local[0] + 3.0, local[1]]);
    pointer(&mut d, 205, PointerKind::Motion, [local[0] + 6.0, local[1]]);
    pointer(
        &mut d,
        206,
        PointerKind::Motion,
        [local[0] + 12.0, local[1]],
    );
    d.pump();
    assert_eq!(
        built.get(),
        1,
        "the offer is built when the drag begins, once"
    );
    let asked = d.shell.iter().any(|r| matches!(r, ShellRequest::DragOut { item: 1, node: n, offer, actions } if *n == node && actions.copy && offer.len() == 1 && offer[0].mime.as_ref() == DragOffer::TEXT && matches!(&offer[0].data, DragBytes::Bytes(b) if &b[..] == b"Buy milk")));
    assert!(asked, "{:?}", d.shell);
    pointer(&mut d, 207, PointerKind::Cancel, local);
    let at = DropAt {
        over_item: Some(5),
        world: [40.0, 50.0],
        output: 0,
    };
    d.send(UiEvent::DragOutEnded {
        item: 1,
        dropped: Some(at),
    });
    d.pump();
    assert_eq!(clicks.get(), 1, "a drag is not a click");
    assert_eq!(*ends.borrow(), vec![DragEnd::Canvas(at)]);
    match drops.borrow().as_slice() {
        [
            ShellEvent::Dropped {
                from: 1,
                at: a,
                data,
            },
        ] => {
            assert_eq!(*a, at);
            assert_eq!(DragOffer::text_of(data), Some("Buy milk"));
        }
        other => panic!("one native drop: {other:?}"),
    }
    pointer(
        &mut d,
        208,
        PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        local,
    );
    pointer(&mut d, 209, PointerKind::Motion, [local[0], local[1] + 1.0]);
    pointer(&mut d, 210, PointerKind::Motion, [local[0], local[1] + 9.0]);
    d.send(UiEvent::DragOutEnded {
        item: 1,
        dropped: None,
    });
    d.pump();
    assert_eq!(ends.borrow().last(), Some(&DragEnd::Cancelled));
    assert_eq!(drops.borrow().len(), 1);
}

/// Released over a program window, a drag ends when the program finishes (stage DS-65): a move the
/// offer allowed reaches the control as `Moved` (it removes what it offered), a move it did not
/// allow is a copy, and a program that gave up is `Cancelled`. Each drag ends once; a finish for
/// another item or with no drag under way changes nothing.
#[test]
fn a_program_that_finished_a_drop_says_whether_it_took_the_content_away() {
    use lince_content::drag::{DragEnd, DragOffer};
    use lince_wire::{DropAction, ShellRequest};
    let mut d = double();
    let ends: Rc<RefCell<Vec<DragEnd>>> = Rc::default();
    let moving = Rc::new(Cell::new(true));
    let (e2, m2) = (ends.clone(), moving.clone());
    d.w().add_item(
        1,
        "Card",
        Rc::new(move |w: &mut World, _, root| {
            let t = w.label(root, LayoutStyle::default().pad(4.0), ink(14.0), "Buy milk");
            let m = m2.clone();
            let e = e2.clone();
            w.drag_out(
                t,
                Rc::new(move |_: &mut World, _| {
                    Some(if m.get() {
                        DragOffer::text("Buy milk").moving()
                    } else {
                        DragOffer::text("Buy milk")
                    })
                }),
                Some(Rc::new(move |w: &mut World, _, end| {
                    e.borrow_mut().push(end);
                    if end == DragEnd::Moved {
                        w.remove(&[1]);
                    }
                })),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 100.0], Lod::Live);
    d.pump();
    let (item, node, bind_gen, local, _) = d.hit([10.0, 10.0]).expect("the label's region");
    let mut seq = 300;
    let mut drag = |d: &mut StageDouble| {
        for (kind, dx) in [
            (
                PointerKind::Press {
                    button: button::LEFT,
                    clicks: 1,
                },
                0.0,
            ),
            (PointerKind::Motion, 3.0),
            (PointerKind::Motion, 9.0),
            (PointerKind::Cancel, 9.0),
        ] {
            seq += 1;
            d.send(UiEvent::Pointer {
                seq,
                source: PointerSource::Mouse,
                item,
                node,
                bind_gen,
                kind,
                local: [local[0] + dx, local[1]],
                mods: Mods(0),
                pen: None,
                time: 0,
            });
        }
        d.pump();
    };
    moving.set(false);
    drag(&mut d);
    let offered = |d: &StageDouble| {
        d.shell.iter().rev().find_map(|r| match r {
            ShellRequest::DragOut { actions, .. } => Some(actions.move_),
            _ => None,
        })
    };
    assert_eq!(offered(&d), Some(false));
    d.send(UiEvent::DragOutFinished {
        item: 1,
        action: Some(DropAction::Move),
    });
    d.pump();
    assert_eq!(*ends.borrow(), vec![DragEnd::Copied]);
    drag(&mut d);
    d.send(UiEvent::DragOutFinished {
        item: 7,
        action: Some(DropAction::Move),
    });
    d.send(UiEvent::DragOutFinished {
        item: 1,
        action: None,
    });
    d.send(UiEvent::DragOutFinished {
        item: 1,
        action: Some(DropAction::Move),
    });
    d.pump();
    assert_eq!(
        *ends.borrow(),
        vec![DragEnd::Copied, DragEnd::Cancelled],
        "another item's finish and a second finish change nothing"
    );
    moving.set(true);
    drag(&mut d);
    assert_eq!(offered(&d), Some(true));
    d.send(UiEvent::DragOutFinished {
        item: 1,
        action: Some(DropAction::Move),
    });
    d.pump();
    assert_eq!(ends.borrow().last(), Some(&DragEnd::Moved));
    assert!(
        d.shell
            .iter()
            .any(|r| matches!(r, ShellRequest::Remove { items } if items == &vec![1])),
        "{:?}",
        d.shell
    );
}

/// A control dragged onto a live preview (stage DS-81, Overview's item buttons): under 5 px it
/// stays a click; past them what moves and the follower are asked for once and the Stage is asked
/// to take the drag; the control hears where it is and its end, once; another item's events change
/// nothing.
#[test]
fn a_press_that_travels_5_px_drags_an_element_onto_previews() {
    use lince_content::drag::{PreviewDragEvent, PreviewDragStart};
    use lince_wire::{PreviewAt, ShellRequest};
    let mut d = double();
    let (built, clicks) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let heard: Rc<RefCell<Vec<PreviewDragEvent>>> = Rc::default();
    let (b2, c2, h2) = (built.clone(), clicks.clone(), heard.clone());
    d.w().add_item(
        1,
        "Overview",
        Rc::new(move |w: &mut World, _, root| {
            let t = w.label(root, LayoutStyle::default().pad(4.0), ink(14.0), "Notes");
            let c = c2.clone();
            w.on_click(t, Action::Fn(Rc::new(move |_, _| c.set(c.get() + 1))));
            let b = b2.clone();
            let h = h2.clone();
            w.preview_drag(
                t,
                Rc::new(move |_: &mut World, _| {
                    b.set(b.get() + 1);
                    Some(PreviewDragStart {
                        carry: 42,
                        follower: Some(43),
                    })
                }),
                Some(Rc::new(move |_: &mut World, _, ev| h.borrow_mut().push(ev))),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 100.0], Lod::Live);
    d.pump();
    let (item, node, bind_gen, local, flags) = d.hit([10.0, 10.0]).expect("the label's region");
    assert_ne!(
        flags & lince_wire::hit_flags::DRAG,
        0,
        "it says it can be dragged"
    );
    let pointer = |d: &mut StageDouble, seq: u64, kind: PointerKind, at: [f32; 2]| {
        d.send(UiEvent::Pointer {
            seq,
            source: PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind,
            local: at,
            mods: Mods(0),
            pen: None,
            time: 0,
        });
    };
    pointer(
        &mut d,
        200,
        PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        local,
    );
    pointer(&mut d, 201, PointerKind::Motion, [local[0] + 4.0, local[1]]);
    pointer(
        &mut d,
        202,
        PointerKind::Release {
            button: button::LEFT,
        },
        local,
    );
    d.pump();
    assert_eq!((clicks.get(), built.get()), (1, 0));
    assert!(
        !d.shell
            .iter()
            .any(|r| matches!(r, ShellRequest::PreviewDrag { .. }))
    );
    pointer(
        &mut d,
        203,
        PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        local,
    );
    pointer(&mut d, 204, PointerKind::Motion, [local[0], local[1] + 6.0]);
    pointer(
        &mut d,
        205,
        PointerKind::Motion,
        [local[0], local[1] + 12.0],
    );
    d.pump();
    assert_eq!(
        built.get(),
        1,
        "what moves is asked for when the drag begins, once"
    );
    let asked: Vec<_> = d
        .shell
        .iter()
        .filter(|r| matches!(r, ShellRequest::PreviewDrag { .. }))
        .collect();
    assert!(
        matches!(asked.as_slice(), [ShellRequest::PreviewDrag { item: 1, node: n, carry: 42, follower: Some(43) }] if *n == node),
        "{asked:?}"
    );
    pointer(&mut d, 206, PointerKind::Cancel, local);
    let to = PreviewAt {
        owner: 9,
        key: 2,
        workspace: 3,
    };
    d.send(UiEvent::PreviewDrag {
        item: 1,
        over: Some(to),
        at: [20.0, 30.0],
    });
    d.send(UiEvent::PreviewDrag {
        item: 7,
        over: None,
        at: [0.0, 0.0],
    });
    d.send(UiEvent::PreviewDragEnded {
        item: 7,
        carry: 42,
        moved: None,
    });
    d.send(UiEvent::PreviewDragEnded {
        item: 1,
        carry: 42,
        moved: Some(to),
    });
    d.send(UiEvent::PreviewDragEnded {
        item: 1,
        carry: 42,
        moved: None,
    });
    d.pump();
    assert_eq!(clicks.get(), 1, "a drag is not a click");
    assert_eq!(
        *heard.borrow(),
        vec![
            PreviewDragEvent::Over {
                over: Some(to),
                at: [20.0, 30.0]
            },
            PreviewDragEvent::Ended {
                carry: 42,
                moved: Some(to)
            }
        ],
        "heard once each, its own only"
    );
}

/// `scroll_into_view` asks each scroll container that holds a node for the smallest move that
/// shows it with a margin: the nearest for the node, the next one out for the nearer one's
/// viewport.
#[test]
fn scroll_into_view_moves_every_container_that_holds_the_node() {
    let mut d = double();
    let found = Rc::new(Cell::new((0, 0, 0)));
    let f2 = found.clone();
    d.w().add_item(
        1,
        "Lessons",
        Rc::new(move |w: &mut World, _, root| {
            let outer = w.owner_node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .scroll_y(),
                panel(),
            );
            w.node(
                outer,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(300.0)),
                Visual::NONE,
            );
            let inner = w.owner_node(
                outer,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(100.0))
                    .scroll_y(),
                panel(),
            );
            let mut target = 0;
            for i in 0..10 {
                let l = w.label(
                    inner,
                    LayoutStyle::default().h(Sizing::Fixed(40.0)),
                    ink(13.0),
                    &format!("step {i}"),
                );
                if i == 5 {
                    target = l;
                }
            }
            w.node(
                outer,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(300.0)),
                Visual::NONE,
            );
            f2.set((outer, inner, target));
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    let (outer, inner, target) = found.get();
    let (so, si) = (
        d.c.w.rows.inner[outer as usize],
        d.c.w.rows.inner[inner as usize],
    );
    d.w().scroll_into_view(target, 6.0);
    d.pump();
    d.pump();
    assert_eq!(
        d.scroll_offset(1, si),
        Some(240.0 + 6.0 - 100.0),
        "the inner container shows step 5 and 6 px below it"
    );
    assert_eq!(
        d.scroll_offset(1, so),
        Some(400.0 + 6.0 - 200.0),
        "the outer one shows the inner one"
    );
}

/// Program windows travel with the selection and the delete request (stage DS-48), and a component
/// closes the confirmed ones with `World::close_windows`.
#[test]
fn windows_come_with_the_selection_and_are_closed_on_request() {
    use lince_content::world::ShellEvent;
    let mut d = double();
    type Heard = Rc<RefCell<Vec<(Vec<u32>, Vec<u32>)>>>;
    let heard: Heard = Rc::default();
    let h = heard.clone();
    let root = d.w().rt.root();
    d.w().within(root, |w| {
        w.on_shell(Rc::new(move |_: &mut World, ev: &ShellEvent| match ev {
            ShellEvent::Selection { items, windows }
            | ShellEvent::DeleteRequest { items, windows } => {
                h.borrow_mut().push((items.clone(), windows.clone()))
            }
            _ => {}
        }))
    });
    d.send(UiEvent::Selection {
        items: vec![3],
        windows: vec![11, 12],
    });
    d.send(UiEvent::DeleteRequest {
        items: vec![3],
        windows: vec![12],
    });
    d.pump();
    assert_eq!(
        *heard.borrow(),
        vec![(vec![3], vec![11, 12]), (vec![3], vec![12])]
    );
    d.w().close_windows(vec![12]);
    d.w().close_windows(Vec::new());
    d.pump();
    let closes: Vec<&Vec<u32>> = d
        .shell
        .iter()
        .filter_map(|r| match r {
            lince_wire::ShellRequest::CloseWindows { windows } => Some(windows),
            _ => None,
        })
        .collect();
    assert_eq!(closes, vec![&vec![12]], "one request, none for no windows");
}

/// The tutorial's gate as Content keeps it (TU26; stage DS-52): the Stage is told what is listed,
/// once per change; `Tab` inside an element visits only what the gate allows, the focus leaves the
/// rest and cannot come back to it, a root listed by one control takes no keys, assistive
/// technology clicks only what is allowed, a control that navigates stays usable, and a popup
/// opened from the listed control is listed with it while it is open.
#[test]
fn the_tutorials_gate_lets_only_what_it_allows_act() {
    use lince_content::text::keys::keysym;
    use lince_wire::{AccessAction, ShellRequest};
    let mut d = double();
    let acted: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let nodes = Rc::new(Cell::new([0 as NodeIdx; 3]));
    let (a2, n2) = (acted.clone(), nodes.clone());
    d.w().add_item(
        1,
        "Panel",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
                panel(),
            );
            let mut made = [0; 3];
            for (i, name) in ["Target", "Other", "Zoom in"].into_iter().enumerate() {
                let b = w.label(col, LayoutStyle::default().pad(4.0), ink(13.0), name);
                w.semantics(
                    b,
                    Semantics {
                        role: Role::Button,
                        ..Default::default()
                    },
                );
                let a = a2.clone();
                w.on_click(
                    b,
                    Action::Fn(Rc::new(move |_, _| a.borrow_mut().push(name))),
                );
                w.rows.handlers.entry(b).or_default().focusable = true;
                made[i] = b;
            }
            w.set_navigates(made[2], true);
            let a = a2.clone();
            w.rows.handlers.entry(root).or_default().key = Some(Rc::new(move |_, _, ks, _| {
                if ks == keysym::DELETE {
                    a.borrow_mut().push("root delete");
                    return true;
                }
                false
            }));
            n2.set(made);
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 120.0], Lod::Live);
    d.pump();
    let [target, other, zoom] = nodes.get();
    let flags_at = |d: &StageDouble, n: NodeIdx| {
        let r = d.node_rect(n).unwrap();
        d.hit([r[0] + 2.0, r[1] + 2.0]).map(|h| h.4).unwrap()
    };
    assert_ne!(
        flags_at(&d, zoom) & lince_wire::hit_flags::NAVIGATE,
        0,
        "a control that navigates says so"
    );
    assert_eq!(flags_at(&d, other) & lince_wire::hit_flags::NAVIGATE, 0);
    type Gates = Vec<Option<Vec<(u32, Option<NodeRef>)>>>;
    let gates = |d: &StageDouble| -> Gates {
        d.shell
            .iter()
            .filter_map(|r| match r {
                ShellRequest::Gate { allow } => Some(allow.clone()),
                _ => None,
            })
            .collect()
    };
    d.focus = Some(1);
    d.w().set_focus(Some(other));
    d.w().gate(Some(vec![(1, Some(target))]));
    d.w().gate(Some(vec![(1, Some(target))]));
    d.pump();
    assert_eq!(
        gates(&d),
        vec![Some(vec![(1, Some(NodeRef(target)))])],
        "told once"
    );
    assert_eq!(
        d.c.w.focus, None,
        "the focus left what the gate does not allow"
    );
    assert!(d.c.w.gated());
    assert_eq!(
        d.c.w.focus_order(1),
        vec![target, zoom],
        "Tab visits the target and what navigates"
    );
    d.w().set_focus(Some(other));
    assert_eq!(d.c.w.focus, None, "the keyboard cannot come back to it");
    d.press(keysym::DELETE);
    assert!(acted.borrow().is_empty(), "{:?}", acted.borrow());
    d.press(keysym::TAB);
    assert_eq!(d.c.w.focus.map(|f| f.1), Some(target));
    d.press(keysym::TAB);
    assert_eq!(d.c.w.focus.map(|f| f.1), Some(zoom));
    for n in [other, target, zoom] {
        d.send(UiEvent::Access {
            item: 1,
            node: NodeRef(n),
            action: AccessAction::Click,
        });
    }
    d.send(UiEvent::Access {
        item: 1,
        node: NodeRef(other),
        action: AccessAction::Focus,
    });
    d.pump();
    assert_eq!(*acted.borrow(), vec!["Target", "Zoom in"]);
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(zoom),
        "no focus for what the gate does not allow"
    );
    d.shell.clear();
    assert!(d.w().popup(
        30,
        target,
        [120.0, 60.0],
        lince_wire::screen::PopupSide::Below,
        lince_wire::screen::layer::MENU
    ));
    d.pump();
    assert_eq!(
        gates(&d),
        vec![Some(vec![(1, Some(NodeRef(target))), (30, None)])]
    );
    d.w().close_popup(30);
    d.pump();
    assert_eq!(
        gates(&d).last(),
        Some(&Some(vec![(1, Some(NodeRef(target)))]))
    );
    d.shell.clear();
    assert!(d.w().popup(
        31,
        other,
        [120.0, 60.0],
        lince_wire::screen::PopupSide::Below,
        lince_wire::screen::layer::MENU
    ));
    d.w().gate(None);
    d.pump();
    assert_eq!(gates(&d), vec![None], "lifted once");
    assert_eq!(d.c.w.focus_order(1), vec![target, other, zoom]);
    d.send(UiEvent::Access {
        item: 1,
        node: NodeRef(other),
        action: AccessAction::Click,
    });
    d.w().set_focus(None);
    d.press(keysym::DELETE);
    assert_eq!(
        *acted.borrow(),
        vec!["Target", "Zoom in", "Other", "root delete"]
    );
}

/// A node's live preview is sent once its node is laid out and encoded — its slot, its box in
/// that slot's space and the scroll viewport's clip — again only when one of them changes, and
/// taken away with `None` or when the node goes (C-113, stage DS-76).
#[test]
fn previews_follow_their_nodes_and_go_with_them() {
    use lince_wire::ShellRequest;
    let mut d = double();
    let built: Rc<RefCell<(NodeIdx, Vec<NodeIdx>)>> = Rc::default();
    let b = built.clone();
    d.w().add_item(
        1,
        "Overview",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(20.0),
            );
            let list = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(300.0))
                    .gap(10.0)
                    .scroll_y(),
                Visual::NONE,
            );
            let mut previews = Vec::new();
            for k in 0..3u32 {
                let card = w.node(
                    list,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0),
                    panel(),
                );
                let p = w.node(
                    card,
                    NodeKind::Box,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(150.0)),
                    Visual::NONE,
                );
                w.preview(p, k, Some(k as u8 + 1));
                previews.push(p);
            }
            *b.borrow_mut() = (list, previews);
        }),
    );
    d.place(1, [0.0, 0.0], [600.0, 400.0], Lod::Live);
    d.pump();
    let (list, previews) = built.borrow().clone();
    let content_slot = d.w().rows.inner[list as usize];
    type Sent = (u32, u32, [f32; 4], u32, Option<u8>);
    let sent = |d: &StageDouble| -> Vec<Sent> {
        d.shell
            .iter()
            .filter_map(|r| match r {
                ShellRequest::Preview {
                    item: 1,
                    key,
                    slot,
                    rect,
                    clip,
                    workspace,
                } => Some((*key, *slot, *rect, *clip, *workspace)),
                _ => None,
            })
            .collect()
    };
    let first = sent(&d);
    assert_eq!(first.len(), 3, "{first:?}");
    let clip = first[0].3;
    assert_ne!(clip, 0, "cut by the list's viewport");
    for (k, (key, slot, rect, c, ws)) in first.iter().enumerate() {
        assert_eq!(
            (*key, *slot, *c, *ws),
            (k as u32, content_slot, clip, Some(k as u8 + 1))
        );
        assert_eq!(*rect, [8.0, 8.0 + k as f32 * 176.0, 544.0, 150.0], "{k}");
    }
    assert_eq!(d.w().clip_around(previews[2]), clip);
    d.shell.clear();
    d.w().set_visual(previews[0], panel());
    d.pump();
    assert!(sent(&d).is_empty(), "{:?}", sent(&d));
    d.resize(1, [700.0, 400.0]);
    d.pump();
    let wider = sent(&d);
    assert_eq!(wider.len(), 3);
    assert!(
        wider.iter().all(|p| p.2[2] == 644.0 && p.3 != 0),
        "{wider:?}"
    );
    d.shell.clear();
    d.w().preview(previews[0], 0, None);
    d.pump();
    assert_eq!(sent(&d), [(0, 0, [0.0; 4], 0, None)]);
    d.shell.clear();
    d.w().remove_item(1);
    d.pump();
    let mut gone: Vec<(u32, Option<u8>)> = sent(&d).into_iter().map(|p| (p.0, p.4)).collect();
    gone.sort_unstable();
    assert_eq!(gone, [(1, None), (2, None)]);
    assert_eq!(d.w().preview_sent(1, 1), None);
}

/// A part's preview (the store's miniatures) is narrowed after each `Preview` sent for it; a key
/// whose node was replaced by one that went before it was sent is still taken away, since the
/// Stage holds what was sent for the earlier node (a filter typed twice in one turn).
#[test]
fn a_parts_preview_is_narrowed_and_a_replaced_key_is_still_taken_away() {
    use lince_wire::ShellRequest;
    let mut d = double();
    let filter: Rc<Cell<Option<lince_content::reactive::Signal<u32>>>> = Rc::default();
    let f = filter.clone();
    d.w().add_item(
        1,
        "Store",
        Rc::new(move |w: &mut World, _, root| {
            let sig = w.signal(0u32);
            f.set(Some(sig));
            w.effect(move |w| {
                if w.get(sig) < 2 {
                    let p = w.node(
                        root,
                        NodeKind::Box,
                        LayoutStyle::default().fixed(68.0, 60.0),
                        Visual::NONE,
                    );
                    w.preview_part(p, 4, 9, [-260.0, -270.0, 520.0, 540.0]);
                }
            });
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 300.0], Lod::Live);
    d.pump();
    let asked: Vec<&ShellRequest> = d
        .shell
        .iter()
        .filter(|r| {
            matches!(
                r,
                ShellRequest::Preview { item: 1, .. } | ShellRequest::PreviewPart { item: 1, .. }
            )
        })
        .collect();
    assert!(
        matches!(asked.as_slice(), [ShellRequest::Preview { key: 4, workspace: Some(9), .. }, ShellRequest::PreviewPart { key: 4, part, .. }] if *part == [-260.0, -270.0, 520.0, 540.0]),
        "{asked:?}"
    );
    d.shell.clear();
    let sig = filter.get().expect("built");
    d.w().set(sig, 1);
    d.w().flush();
    d.w().set(sig, 2);
    d.pump();
    let taken: Vec<&ShellRequest> = d
        .shell
        .iter()
        .filter(|r| matches!(r, ShellRequest::Preview { item: 1, .. }))
        .collect();
    assert!(
        matches!(
            taken.as_slice(),
            [ShellRequest::Preview {
                key: 4,
                workspace: None,
                ..
            }]
        ),
        "{taken:?}"
    );
}

/// Two elements' lists in one scroll group scroll as one: the wheel over either comes to Content,
/// which sends both the same offset in the same transaction; the end clamps both alike, and
/// scrolling a row of one into view moves the other with it (C-113).
#[test]
fn a_scroll_group_scrolls_two_elements_lists_as_one() {
    let mut d = double();
    type List = (NodeIdx, Vec<NodeIdx>);
    let lists: Rc<RefCell<Vec<List>>> = Rc::default();
    for item in [1u32, 2] {
        let l = lists.clone();
        d.w().add_item(
            item,
            "List",
            Rc::new(move |w: &mut World, _, root| {
                let list = w.node(
                    root,
                    NodeKind::Scroll,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0))
                        .scroll_y(),
                    Visual::NONE,
                );
                let rows: Vec<NodeIdx> = (0..10)
                    .map(|_| {
                        w.node(
                            list,
                            NodeKind::Box,
                            LayoutStyle::default()
                                .w(Sizing::Fill(1.0))
                                .h(Sizing::Fixed(100.0)),
                            panel(),
                        )
                    })
                    .collect();
                w.share_scroll(7, list);
                l.borrow_mut().push((list, rows));
            }),
        );
        d.place(item, [0.0, 0.0], [400.0, 300.0], Lod::Live);
    }
    d.pump();
    let (a, b) = (lists.borrow()[0].clone(), lists.borrow()[1].clone());
    let (sa, sb) = (
        d.w().rows.inner[a.0 as usize],
        d.w().rows.inner[b.0 as usize],
    );
    let offsets = |d: &StageDouble| (d.scroll_offset(1, sa), d.scroll_offset(2, sb));
    assert_eq!(offsets(&d), (Some(0.0), Some(0.0)));
    assert!(
        d.wheel([200.0, 150.0], 48.0),
        "the group's viewport asks for the wheel"
    );
    assert_eq!(d.pump(), 1);
    assert_eq!(offsets(&d), (Some(48.0), Some(48.0)));
    assert_eq!(d.w().scroll_group_offset(7), Some([0.0, 48.0]));
    d.wheel([200.0, 150.0], 1.0e6);
    d.pump();
    assert_eq!(offsets(&d), (Some(700.0), Some(700.0)));
    let row = a.1[1];
    d.w().scroll_into_view(row, 0.0);
    d.pump();
    assert_eq!(offsets(&d), (Some(100.0), Some(100.0)));
    d.w().release_item(2);
    d.pump();
    d.w().build_item(2);
    d.pump();
    assert_eq!(lists.borrow().len(), 3, "item 2 built again");
    let nb = lists.borrow().last().unwrap().0;
    let snb = d.w().rows.inner[nb as usize];
    assert_eq!(d.scroll_offset(2, snb), Some(100.0));
}

/// A field's selected text, pressed and dragged 5 px, becomes a drag out that offers it as a move;
/// a program that takes it away removes it from the field, one that copies it leaves it; a press
/// on the selection that does not travel puts the caret there (C-114).
#[test]
fn a_fields_selected_text_drags_out_into_a_program_as_a_move() {
    use lince_content::world::FieldBinding;
    use lince_wire::{DropAction, ShellRequest};
    let mut d = double();
    let field = Rc::new(Cell::new(0));
    let f2 = field.clone();
    d.w().add_item(
        1,
        "Note",
        Rc::new(move |w: &mut World, _, root| {
            let f = w.field(
                root,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(30.0)),
                Visual::NONE,
                ink(14.0),
                FieldBinding::Local,
                false,
            );
            w.set_field_text(f, "Buy milk now");
            f2.set(f);
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 100.0], Lod::Live);
    d.pump();
    let f = field.get();
    let select_all = |d: &mut StageDouble| {
        d.w().set_focus(Some(f));
        d.focus = Some(1);
        d.key(
            lince_content::text::keys::keysym::LOWER_A,
            Mods(Mods::CTRL),
            None,
        );
        d.pump();
        assert_eq!(
            d.w().fields[&f].field.selected(),
            Some((0, "Buy milk now".to_string()))
        );
    };
    let (item, node, bind_gen, local, _) = d.hit([20.0, 15.0]).expect("the field's region");
    assert_eq!(node.0, f);
    let mut seq = 500;
    let mut drag = |d: &mut StageDouble| {
        for (kind, dx) in [
            (
                PointerKind::Press {
                    button: button::LEFT,
                    clicks: 1,
                },
                0.0,
            ),
            (PointerKind::Motion, 3.0),
            (PointerKind::Motion, 9.0),
            (PointerKind::Cancel, 9.0),
        ] {
            seq += 1;
            d.send(UiEvent::Pointer {
                seq,
                source: PointerSource::Mouse,
                item,
                node,
                bind_gen,
                kind,
                local: [local[0] + dx, local[1]],
                mods: Mods(0),
                pen: None,
                time: 0,
            });
        }
        d.pump();
    };
    let offered = |d: &mut StageDouble| {
        let o = d.shell.iter().rev().find_map(|r| match r {
            ShellRequest::DragOut { offer, actions, .. } => Some((
                lince_content::drag::DragOffer::text_of(offer).map(str::to_string),
                actions.move_,
            )),
            _ => None,
        });
        d.shell.clear();
        o
    };
    select_all(&mut d);
    drag(&mut d);
    assert_eq!(
        offered(&mut d),
        Some((Some("Buy milk now".to_string()), true)),
        "the selection, as a move"
    );
    d.send(UiEvent::DragOutFinished {
        item: 1,
        action: Some(DropAction::Copy),
    });
    d.pump();
    assert_eq!(d.w().field_text(f), Some("Buy milk now"));
    select_all(&mut d);
    drag(&mut d);
    assert!(offered(&mut d).is_some());
    d.send(UiEvent::DragOutFinished {
        item: 1,
        action: Some(DropAction::Move),
    });
    d.pump();
    assert_eq!(d.w().field_text(f), Some(""));
    d.w().set_field_text(f, "Buy milk now");
    select_all(&mut d);
    for kind in [
        PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        PointerKind::Release {
            button: button::LEFT,
        },
    ] {
        seq += 1;
        d.send(UiEvent::Pointer {
            seq,
            source: PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind,
            local,
            mods: Mods(0),
            pen: None,
            time: 0,
        });
    }
    d.pump();
    assert_eq!(offered(&mut d), None);
    assert_eq!(
        d.w().fields[&f].field.selected(),
        None,
        "the selection collapsed to the caret"
    );
    let (caret, _) = d.w().fields[&f].field.selection_bytes();
    assert!(
        caret > 0 && caret < "Buy milk now".len(),
        "the caret where it pressed: {caret}"
    );
}

/// A template's logic (C-116): every instance makes the same rows, its computed text follows a
/// local the logic keeps for the item, an event reaches every instance's listener, a click runs
/// the logic for its own instance only, and a part the logic builds is built in each; the local
/// outlives a release and a rebuild, and a removed item's listener goes with it.
#[test]
fn a_templates_logic_computes_hears_and_clicks_for_each_instance() {
    use lince_content::reactive::{EventMsg, SignalId};
    use lince_content::template::TemplateLogic;
    use lince_content::view_state::PerItem;
    struct Counter {
        kept: PerItem<Rc<[SignalId]>>,
        built: Cell<u32>,
    }
    impl TemplateLogic for Counter {
        fn locals(&self, w: &mut World, item: u32) -> Option<Rc<[SignalId]>> {
            Some(Rc::clone(
                &self
                    .kept
                    .get_or_make(w, item, |w| Rc::from([w.signal(0u32).id])),
            ))
        }
        fn text(&self, w: &mut World, inst: u32, _k: u16) -> Arc<str> {
            let n = w.local::<u32>(inst, 0).map_or(0, |s| w.get(s));
            Arc::from(format!("Count {n}"))
        }
        fn click(&self, w: &mut World, inst: u32, k: u16) {
            if let Some(s) = w.local::<u32>(inst, 0) {
                w.set(s, 10 + u32::from(k));
            }
        }
        fn event(&self, w: &mut World, inst: u32, _k: u16, msg: &EventMsg) {
            let by = msg.payload.downcast_ref::<u32>().copied().unwrap_or(1);
            if let Some(s) = w.local::<u32>(inst, 0) {
                let n = w.peek(s).unwrap_or(0);
                w.set(s, n + by);
            }
        }
        fn build(&self, w: &mut World, _inst: u32, _k: u16, node: NodeIdx) {
            self.built.set(self.built.get() + 1);
            w.label(
                node,
                LayoutStyle::default(),
                ink(12.0),
                "Built by the logic",
            );
        }
    }
    let mut d = double();
    let logic = Rc::new(Counter {
        kept: PerItem::default(),
        built: Cell::new(0),
    });
    let tpl = {
        let mut t = d.w().template("counter");
        t.logic(logic.clone());
        let root = t.node(
            None,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(8.0)
                .gap(4.0),
            panel(),
        );
        t.computed_text(root, LayoutStyle::default(), ink(14.0), 0);
        let b = t.node(Some(root), LayoutStyle::default().pad(4.0), panel());
        let l = t.label(b, LayoutStyle::default(), ink(13.0), "Set");
        t.semantics(l, None);
        t.on_logic_click(b, 0, Some("Set"));
        t.listen("Tick", 0);
        t.part(Some(root), LayoutStyle::default(), Visual::NONE, 0);
        t.compile()
    };
    let live0 = d.c.w.rt.live();
    for item in 1..=3u32 {
        d.w().add_item(
            item,
            "Counter",
            Rc::new(move |w: &mut World, _, root| {
                w.instantiate(tpl, root, 0);
            }),
        );
        d.place(
            item,
            [(item - 1) as f32 * 300.0, 0.0],
            [280.0, 200.0],
            Lod::Live,
        );
    }
    d.pump();
    let count = |d: &StageDouble, item: u32| -> Option<String> {
        let root = d.c.w.items.get(&item)?.root;
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if let Some(t) = d.c.w.rows.text.get(&n)
                && t.text.starts_with("Count")
            {
                return Some(t.text.to_string());
            }
            stack.extend(d.c.w.rows.children(n));
        }
        None
    };
    let counts = |d: &StageDouble| (1..=3).map(|i| count(d, i)).collect::<Vec<_>>();
    assert_eq!(counts(&d), vec![Some("Count 0".to_string()); 3]);
    assert_eq!(
        logic.built.get(),
        3,
        "the logic built its part in each instance"
    );
    assert_eq!(
        d.c.w.rt.live().listeners - live0.listeners,
        3,
        "one listener per instance"
    );
    let tick = d.w().rt.event_name("Tick");
    let root = d.w().rt.root();
    d.w().emit(root, tick, Rc::new(2u32));
    d.pump();
    assert_eq!(counts(&d), vec![Some("Count 2".to_string()); 3]);
    d.attach();
    let buttons: Vec<NodeIdx> =
        d.c.w
            .rows
            .semantics
            .iter()
            .filter(|(_, s)| s.role == Role::Button && s.name.as_deref() == Some("Set"))
            .map(|(n, _)| *n)
            .collect();
    assert_eq!(buttons.len(), 3);
    let b2 = *buttons
        .iter()
        .find(|n| d.c.w.rows.item[**n as usize] == 2)
        .unwrap();
    let r = d.node_rect(b2).unwrap();
    assert!(d.click_at([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]));
    assert_eq!(
        counts(&d),
        vec![
            Some("Count 2".to_string()),
            Some("Count 10".to_string()),
            Some("Count 2".to_string())
        ]
    );
    d.demand(2, Lod::Summary);
    d.pump();
    d.c.w.items.get_mut(&2).unwrap().release_at = Some(0);
    d.send(UiEvent::Demand {
        item: 2,
        level: Lod::Summary,
        scale: 1.0,
        moving: false,
    });
    d.pump();
    d.pump();
    assert!(!d.c.w.items[&2].is_live());
    d.demand(2, Lod::Live);
    d.pump();
    assert_eq!(
        count(&d, 2).as_deref(),
        Some("Count 10"),
        "the local outlived the rows"
    );
    d.w().remove_item(3);
    d.pump();
    assert_eq!(d.c.w.rt.live().listeners - live0.listeners, 2);
    d.w().emit(root, tick, Rc::new(1u32));
    d.pump();
    assert_eq!(
        counts(&d),
        vec![
            Some("Count 3".to_string()),
            Some("Count 11".to_string()),
            None
        ]
    );
}

/// Read-only text reaches assistive technology as text runs (C-110): a label's characters with
/// their positions and where its words start, a Markdown paragraph in its faces, a code line on
/// its cells; nothing of it is computed while no client is attached, and a label sent again after
/// a change keeps its runs' ids.
#[test]
fn read_only_text_and_code_lines_reach_assistive_technology_as_runs() {
    use lince_content::code::{CodeDef, LineFn};
    use lince_content::markdown::{MdLook, parse};
    let mut d = double();
    let label = Rc::new(Cell::new(0));
    let (l2, said) = (
        label.clone(),
        Rc::new(RefCell::new(Arc::<str>::from("Hello brave world"))),
    );
    let s2 = said.clone();
    d.w().add_item(
        1,
        "Reading",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(8.0)
                    .gap(8.0),
                panel(),
            );
            let s3 = s2.clone();
            let t = w.bound_label(col, LayoutStyle::default(), ink(14.0), move |_w| {
                s3.borrow().clone()
            });
            w.semantics(
                t,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            l2.set(t);
            let blocks = parse("A *quiet* paragraph.");
            let look = MdLook {
                body: ink(14.0),
                mono: ink(13.0),
                strong: rgba(0, 0, 0, 255),
                emphasis: rgba(80, 80, 96, 255),
                link: rgba(70, 120, 230, 255),
                code: rgba(170, 64, 40, 255),
                muted: rgba(96, 102, 116, 255),
                code_fill: rgba(240, 241, 245, 255),
                rule: rgba(214, 217, 224, 255),
            };
            w.markdown(
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                &blocks,
                &look,
                None,
            );
            let line: LineFn = Rc::new(|_w: &mut World, i: u32| {
                (
                    Arc::from(if i == 0 { "let x_1 = f(2);" } else { "\tdone" }),
                    None,
                )
            });
            w.code_view(
                col,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(80.0)),
                Visual::NONE,
                CodeDef {
                    count: 2,
                    style: ink(14.0),
                    tab: 4,
                    on_press: None,
                },
                line,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [500.0, 300.0], Lod::Live);
    d.pump();
    assert_eq!(
        d.w().text.stats.access_runs,
        0,
        "nothing for assistive technology without a client"
    );
    d.attach_reader();
    d.pump();
    let updates = d.c.take_access_updates();
    let nodes: Vec<(accesskit::NodeId, &accesskit::Node)> = updates
        .iter()
        .flat_map(|u| u.nodes.iter().map(|(id, n)| (*id, n)))
        .collect();
    let runs_of = |text: &str| -> Vec<(accesskit::NodeId, accesskit::Node)> {
        let (_, node) = nodes
            .iter()
            .rev()
            .find(|(_, n)| n.role() == accesskit::Role::Label && n.label() == Some(text))
            .copied()
            .unwrap_or_else(|| panic!("the label {text}"));
        node.children()
            .iter()
            .filter_map(|c| {
                nodes
                    .iter()
                    .rev()
                    .find(|(id, _)| id == c)
                    .map(|(id, n)| (*id, (*n).clone()))
            })
            .filter(|(_, n)| n.role() == accesskit::Role::TextRun)
            .collect()
    };
    let runs = runs_of("Hello brave world");
    assert_eq!(
        runs.iter()
            .filter_map(|(_, r)| r.value())
            .collect::<String>(),
        "Hello brave world"
    );
    let first = &runs[0].1;
    assert_eq!(
        first.character_lengths().len(),
        first.value().unwrap().chars().count(),
        "one length per character"
    );
    let xs = first.character_positions().expect("positions");
    assert!(xs.windows(2).all(|p| p[1] >= p[0]), "left to right: {xs:?}");
    let starts: Vec<u8> = runs
        .iter()
        .flat_map(|(_, r)| r.word_starts().iter().copied())
        .collect();
    assert!(
        starts.starts_with(&[0]) && starts.len() >= 3,
        "where the words start: {starts:?}"
    );
    let ids: Vec<accesskit::NodeId> = runs.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        runs_of("A quiet paragraph.")
            .iter()
            .filter_map(|(_, r)| r.value())
            .collect::<String>(),
        "A quiet paragraph."
    );
    let code = runs_of("let x_1 = f(2);");
    let (_, c) = &code[0];
    assert_eq!(c.value(), Some("let x_1 = f(2);"));
    let xs = c.character_positions().unwrap();
    let cw = xs[1] - xs[0];
    assert!(
        cw > 0.0
            && xs
                .iter()
                .enumerate()
                .all(|(i, x)| (x - i as f32 * cw).abs() < 0.01),
        "on the cells: {xs:?}"
    );
    assert_eq!(c.word_starts(), &[0, 4, 10, 12], "let, x_1, f, 2");
    let tab = runs_of("\tdone");
    let txs = tab[0].1.character_positions().unwrap();
    assert!(
        (txs[1] - 4.0 * cw).abs() < 0.01,
        "the tab runs to column 4: {txs:?}"
    );
    assert!(d.w().text.stats.access_runs >= 4);
    *said.borrow_mut() = Arc::from("Hello quiet world");
    let n = label.get();
    d.w().set_text(n, Arc::from("Hello quiet world"));
    d.pump();
    let updates = d.c.take_access_updates();
    let again: Vec<accesskit::NodeId> = updates
        .iter()
        .flat_map(|u| u.nodes.iter())
        .filter(|(_, n)| {
            n.role() == accesskit::Role::TextRun
                && n.value()
                    .is_some_and(|v| v.contains("quiet world") || v.starts_with("Hello"))
        })
        .map(|(id, _)| *id)
        .collect();
    assert!(
        !again.is_empty() && again.iter().all(|id| ids.contains(id)),
        "{again:?} within {ids:?}"
    );
}

/// A control that shows the pointer over it (C-119): its region carries `HOVER` only while it
/// has a hover handler; the handler hears the pointer enter and leave, once each, nothing for
/// motion inside it, and a leave when the pointer moves straight onto another such control.
#[test]
fn a_hover_handler_hears_the_pointer_enter_and_leave_its_control() {
    let mut d = double();
    let heard: Rc<RefCell<Vec<(u32, bool)>>> = Rc::default();
    let h2 = heard.clone();
    d.w().add_item(
        1,
        "Buttons",
        Rc::new(move |w: &mut World, _, root| {
            let row = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::row().w(Sizing::Fill(1.0)).pad(10.0).gap(10.0),
                panel(),
            );
            for k in 0..3u32 {
                let b = w.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::default().fixed(80.0, 30.0),
                    panel(),
                );
                w.on_click(b, Action::Fn(Rc::new(|_w: &mut World, _| {})));
                if k < 2 {
                    let h3 = h2.clone();
                    w.on_hover(b, move |_w, _n, on| h3.borrow_mut().push((k, on)));
                }
            }
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 60.0], Lod::Live);
    d.pump();
    let flags =
        |d: &StageDouble, p: [f32; 2]| d.hit(p).map(|h| h.4 & lince_wire::hit_flags::HOVER != 0);
    assert_eq!(flags(&d, [50.0, 25.0]), Some(true));
    assert_eq!(
        flags(&d, [230.0, 25.0]),
        Some(false),
        "a control with no hover handler asks for nothing"
    );
    d.hover(Some([30.0, 20.0]));
    for x in [35.0, 40.0, 60.0, 80.0] {
        d.hover(Some([x, 25.0]));
    }
    assert_eq!(*heard.borrow(), [(0, true)], "nothing for motion inside it");
    d.hover(Some([140.0, 25.0]));
    d.hover(Some([230.0, 25.0]));
    d.hover(None);
    assert_eq!(
        *heard.borrow(),
        [(0, true), (0, false), (1, true), (1, false)]
    );
}

/// Items made after a client attached join the tree: the root names them again and their
/// controls are there (an element made on demand, a card spawned); an item marked presentational
/// is left out (an element drawn under another that says it all, C-119).
#[test]
fn items_made_after_attaching_join_the_tree_and_a_presentational_one_stays_out() {
    let mut d = double();
    let button = |name: &'static str| -> lince_content::world::Builder {
        Rc::new(move |w: &mut World, _, root| {
            let b = w.label(root, LayoutStyle::default().pad(4.0), ink(14.0), name);
            w.on_click(b, Action::Fn(Rc::new(|_w: &mut World, _| {})));
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(name.into()),
                    ..Default::default()
                },
            );
        })
    };
    d.w().add_item(1, "First", button("One"));
    d.place(1, [0.0, 0.0], [200.0, 60.0], Lod::Live);
    d.pump();
    d.attach();
    d.pump();
    let _ = d.c.take_access_updates();
    d.w().add_item(2, "Second", button("Two"));
    d.place(2, [0.0, 100.0], [200.0, 60.0], Lod::Live);
    d.w().add_item(3, "Backdrop", button("Hidden"));
    d.w().set_presentational(3, true);
    d.place(3, [0.0, 200.0], [200.0, 60.0], Lod::Live);
    d.pump();
    let updates = d.c.take_access_updates();
    let nodes: Vec<(accesskit::NodeId, &accesskit::Node)> = updates
        .iter()
        .flat_map(|u| u.nodes.iter().map(|(id, n)| (*id, n)))
        .collect();
    let root = nodes
        .iter()
        .rev()
        .find(|(id, _)| id.0 == 1)
        .map(|(_, n)| n.children().to_vec())
        .expect("the root, sent again");
    let item = |i: u64| accesskit::NodeId(0x8000_0000_0000_0000 | i);
    assert!(
        root.contains(&item(1)) && root.contains(&item(2)),
        "{root:?}"
    );
    assert!(
        !root.contains(&item(3)),
        "a presentational item is no group of the tree"
    );
    assert!(
        d.find(Role::Button, "Two").is_some(),
        "the new item's control is in the tree"
    );
    assert!(
        !nodes
            .iter()
            .any(|(_, n)| n.label() == Some("Backdrop") || n.label() == Some("Hidden"))
    );
}

/// A press on an item shown at another scale travels in the item's own units: Content measures
/// its 5 px in px on the screen through the item's demand scale (a face in a 3D view sends the
/// scale it is shown at, render's round 12): at scale 4, 1.1 × 5/4 item units start the drag and
/// 0.9 × do not.
#[test]
fn a_press_on_an_item_shown_four_times_larger_drags_after_5_px_on_the_screen() {
    use lince_content::drag::DragOffer;
    use lince_wire::ShellRequest;
    let mut d = double();
    let built = Rc::new(Cell::new(0));
    let b2 = built.clone();
    d.w().add_item(
        1,
        "Card",
        Rc::new(move |w: &mut World, _, root| {
            let t = w.label(root, LayoutStyle::default().pad(4.0), ink(14.0), "Buy milk");
            let b = b2.clone();
            w.drag_out(
                t,
                Rc::new(move |_: &mut World, _| {
                    b.set(b.get() + 1);
                    Some(DragOffer::text("Buy milk"))
                }),
                None,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 100.0], Lod::Live);
    d.pump();
    d.send(UiEvent::Demand {
        item: 1,
        level: Lod::Live,
        scale: 4.0,
        moving: false,
    });
    d.pump();
    let (item, node, bind_gen, local, _) = d.hit([10.0, 10.0]).expect("the label's region");
    let pointer = |d: &mut StageDouble, seq: u64, kind: PointerKind, at: [f32; 2]| {
        d.send(UiEvent::Pointer {
            seq,
            source: PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind,
            local: at,
            mods: Mods(0),
            pen: None,
            time: 0,
        });
    };
    let travel = lince_content::drag::DRAG_TRAVEL / 4.0;
    pointer(
        &mut d,
        300,
        PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        local,
    );
    pointer(
        &mut d,
        301,
        PointerKind::Motion,
        [local[0] + 0.9 * travel, local[1]],
    );
    pointer(
        &mut d,
        302,
        PointerKind::Release {
            button: button::LEFT,
        },
        local,
    );
    d.pump();
    assert_eq!(built.get(), 0, "0.9 of 5 px on the screen: a click");
    pointer(
        &mut d,
        303,
        PointerKind::Press {
            button: button::LEFT,
            clicks: 1,
        },
        local,
    );
    pointer(
        &mut d,
        304,
        PointerKind::Motion,
        [local[0] + 0.5 * travel, local[1]],
    );
    pointer(
        &mut d,
        305,
        PointerKind::Motion,
        [local[0] + 1.1 * travel, local[1]],
    );
    d.pump();
    assert_eq!(built.get(), 1, "1.1 of 5 px on the screen: the drag begins");
    assert!(
        d.shell
            .iter()
            .any(|r| matches!(r, ShellRequest::DragOut { item: 1, .. })),
        "{:?}",
        d.shell
    );
}

/// A node the Stage turns (`World::spin`; stage DS-94, made by shell under main's one-off): the
/// owner node is described once — its transform at the epoch, the pivot in its parent's space —
/// and again only when it moves or its turn changes, never while it only turns; a turn that ends
/// puts the node back with a `SetLocal`. And the calls of the anchored cards (stage DS-93): the
/// slot of an owner node for the layout, the points as a shell request.
#[test]
fn a_node_the_stage_turns_is_described_once_and_again_only_when_it_moves_or_its_turn_changes() {
    use lince_content::place::CardPoint;
    use lince_content::world::Spin;
    use lince_wire::ShellRequest;
    let mut d = double();
    let nodes = Rc::new(Cell::new((0, 0, 0)));
    let n2 = nodes.clone();
    d.w().add_item(
        1,
        "Dial",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            let spacer = w.node(
                col,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fixed(10.0))
                    .h(Sizing::Fixed(30.0)),
                Visual::NONE,
            );
            let dial = w.owner_node(
                col,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fixed(100.0))
                    .h(Sizing::Fixed(100.0)),
                panel(),
            );
            n2.set((col, spacer, dial));
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 300.0], Lod::Live);
    d.pump();
    let (col, spacer, dial) = nodes.get();
    let slot = d.w().inner_slot(dial);
    assert!(slot != 0, "an owner node has an inner node of its own");
    assert_eq!(
        d.w().inner_slot(col),
        0,
        "any other node lies in the item's own space"
    );
    let node = |d: &StageDouble| {
        let n = d.items[&1].nodes[&slot];
        (n.t, n.spin, n.spins_told)
    };
    let (at, none, told) = node(&d);
    assert_eq!((none, told), (None, 0), "no turn yet");
    let turn = Spin {
        pivot: [50.0, 50.0],
        rate: 0.25,
        epoch: 1_000,
        radius: 50.0,
        step_px: 0.5,
        upright: false,
    };
    d.w().spin(dial, Some(turn));
    d.pump();
    let here =
        |at: [f32; 2], rate: f64| Some(([at[0] + 50.0, at[1] + 50.0], rate, 1_000, 50.0, false));
    assert_eq!(node(&d), (at, here(at, 0.25), 1));
    d.w().spin(dial, Some(turn));
    d.pump();
    assert_eq!(node(&d).2, 1);
    d.w().set_layout(
        spacer,
        LayoutStyle::default()
            .w(Sizing::Fixed(10.0))
            .h(Sizing::Fixed(70.0)),
    );
    d.pump();
    let moved = [at[0], at[1] + 40.0];
    assert_eq!(node(&d), (moved, here(moved, 0.25), 2));
    d.w().spin(dial, Some(Spin { rate: 0.5, ..turn }));
    d.pump();
    assert_eq!(node(&d), (moved, here(moved, 0.5), 3));
    d.w().spin(
        dial,
        Some(Spin {
            pivot: [-120.0, 50.0],
            upright: true,
            ..turn
        }),
    );
    d.pump();
    assert_eq!(
        node(&d),
        (
            moved,
            Some(([moved[0] - 120.0, moved[1] + 50.0], 0.25, 1_000, 50.0, true)),
            4
        )
    );
    d.w().spin(dial, None);
    d.pump();
    assert_eq!(node(&d), (moved, None, 4));
    d.w().spin(col, Some(turn));
    d.pump();
    assert_eq!(node(&d), (moved, None, 4));
    let points = vec![CardPoint {
        key: 7,
        node: None,
        at: [80.0, 0.0],
        colour: 0xFF10_2030,
    }];
    d.w().card_anchors(1, points.clone());
    d.pump();
    assert!(
        d.shell.iter().any(
            |r| matches!(r, ShellRequest::CardAnchors { owner: 1, points: p } if *p == points)
        ),
        "{:?}",
        d.shell
    );
}

/// Content that grows inside a scroll area after the area was placed — a panel built later under
/// the rows, a row that grows deeper down — reaches the Stage's extent of the area: the wheel
/// takes the view down to it and a press there lands on it, not on what is behind (found by
/// Life: a panel opened under the Karma table could not be pressed).
#[test]
fn content_that_grows_inside_a_scroll_area_can_be_scrolled_to_and_pressed() {
    let mut d = double();
    let open = d.w().signal(false);
    let taller = d.w().signal(false);
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    d.w().add_item(
        1,
        "Sheet",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            let scroll = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .scroll_y(),
                Visual::NONE,
            );
            let sheet = w.node(
                scroll,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                panel(),
            );
            let inner = w.node(
                sheet,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            let row = w.node(
                inner,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(250.0)),
                panel(),
            );
            w.effect(move |w| {
                let h = if w.get(taller) { 500.0 } else { 250.0 };
                w.untrack(|w| {
                    w.set_layout(
                        row,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fixed(h)),
                    )
                });
            });
            let slot = w.node(
                scroll,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            let h = h.clone();
            w.effect(move |w| {
                if !w.get(open) {
                    return;
                }
                let h = h.clone();
                w.untrack(move |w| {
                    w.node(
                        slot,
                        NodeKind::Box,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fixed(150.0)),
                        Visual::NONE,
                    );
                    let b = w.label(slot, LayoutStyle::default().pad(4.0), ink(14.0), "Run");
                    w.on_click(b, Action::Fn(Rc::new(move |_, _| h.set(h.get() + 1))));
                    w.semantics(
                        b,
                        Semantics {
                            role: Role::Button,
                            ..Default::default()
                        },
                    );
                });
            });
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.w().set(open, true);
    d.pump();
    d.wheel([150.0, 100.0], 1000.0);
    d.pump();
    d.attach();
    d.click(Role::Button, "Run").unwrap();
    assert_eq!(hits.get(), 1, "the press reached the panel's button");
    d.w().set(taller, true);
    d.pump();
    d.wheel([150.0, 100.0], 1000.0);
    d.pump();
    d.attach();
    d.click(Role::Button, "Run").unwrap();
    assert_eq!(
        hits.get(),
        2,
        "the press reached the button below the grown row"
    );
}

/// Every clip a chunk's prims name reaches the Stage in the same transaction as the chunk: a box
/// that clips what it holds (a Castle's frame, `clip()`, around a scroll area and inside one) as
/// well as a scroll area's viewport. A clipping box's clip used to go out a turn later, so the
/// Stage drew what the box holds against a clip slot it did not have yet — nothing, or an old
/// clip's rectangle — until something else made a turn (found by Records, Spaces, Files and
/// Life: frames that drew empty, cut short or unclipped).
#[test]
fn every_clip_a_chunk_names_comes_in_the_same_transaction() {
    let mut d = double();
    let grown = d.w().signal(false);
    let named = |w: &mut World, parent: NodeIdx, s: &str| {
        let n = w.label(parent, LayoutStyle::default(), ink(14.0), s);
        w.semantics(
            n,
            Semantics {
                role: Role::Label,
                name: Some(s.into()),
                ..Default::default()
            },
        );
    };
    d.w().add_item(
        1,
        "Framed",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            let stretch = LayoutStyle::column().w(Sizing::Fill(1.0)).align(
                lince_content::style::Align::Stretch,
                lince_content::style::Align::Start,
            );
            let frame = w.node(
                root,
                NodeKind::Box,
                stretch.h(Sizing::Fill(1.0)).pad(8.0).clip(),
                panel(),
            );
            named(w, frame, "Title");
            let body = w.node(
                frame,
                NodeKind::Scroll,
                stretch.h(Sizing::Fill(1.0)).pad(8.0).scroll_y(),
                Visual::NONE,
            );
            let boxed = w.node(body, NodeKind::Box, stretch.clip(), panel());
            named(w, boxed, "Inside");
            let filler = w.node(
                boxed,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(40.0)),
                Visual::NONE,
            );
            w.effect(move |w| {
                let h = if w.get(grown) { 400.0 } else { 40.0 };
                w.untrack(|w| {
                    w.set_layout(
                        filler,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fixed(h)),
                    )
                });
            });
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    let check = |d: &mut StageDouble| {
        let it = &d.items[&1];
        let named: Vec<u32> = d
            .prims(1)
            .iter()
            .map(|(p, _)| p.clip)
            .filter(|c| *c != 0)
            .collect();
        assert!(!named.is_empty());
        for c in named {
            assert!(
                it.clips.contains_key(&c),
                "clip {c} named by a prim is not at the Stage: {:?}",
                it.clips
            );
        }
        d.attach();
        for name in ["Title", "Inside"] {
            let n = d.find(Role::Label, name).expect("named");
            assert_eq!(d.readable(n).verdict, Ok(()), "{name}");
        }
    };
    d.pump();
    check(&mut d);
    d.w().set(grown, true);
    d.pump();
    check(&mut d);
    d.resize(1, [360.0, 240.0]);
    d.pump();
    check(&mut d);
}

/// A scroll area with an opaque fill of its own draws what it scrolls over that fill: the fill
/// is drawn with the area's box in the chunk around it, before the area's own chunk (found by
/// Records: the Extension Editor's scroll area showed an empty dark box).
#[test]
fn a_scroll_area_with_an_opaque_fill_shows_what_it_scrolls() {
    let mut d = double();
    d.w().add_item(
        1,
        "Editor",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            let scroll = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .scroll_y(),
                panel(),
            );
            let col = w.node(
                scroll,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).pad(10.0),
                Visual::NONE,
            );
            let n = w.label(col, LayoutStyle::default(), ink(20.0), "Extension Editor");
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some("Extension Editor".into()),
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.attach();
    let n = d.find(Role::Label, "Extension Editor").expect("named");
    assert_eq!(d.readable(n).verdict, Ok(()));
}

/// A row with its own chunk inside a scroll area names the area's viewport clip; when the row
/// goes, the clip stays the area's. It used to be removed with the row, so its slot came back and
/// was handed out again — here to a small clipping box — while the area's rows still named it:
/// they were drawn and hit through the other clip's rectangle (found by Life: a button in a panel
/// under the Karma table was "covered by row 1"; Records, Spaces and Files saw scroll areas cut
/// short, empty or unclipped).
#[test]
fn a_rows_going_leaves_its_scroll_areas_clip_in_place() {
    let mut d = double();
    let shown = d.w().signal(true);
    let boxed = d.w().signal(false);
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    d.w().add_item(
        1,
        "Panel",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            w.set_visual(root, panel());
            let scroll = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .scroll_y(),
                Visual::NONE,
            );
            let b = w.label(scroll, LayoutStyle::default().pad(4.0), ink(14.0), "Run");
            let h = h.clone();
            w.on_click(b, Action::Fn(Rc::new(move |_, _| h.set(h.get() + 1))));
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    ..Default::default()
                },
            );
            let rows = w.node(
                scroll,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            w.effect(move |w| {
                if w.get(shown) {
                    w.owner_node(
                        rows,
                        NodeKind::Box,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fixed(30.0)),
                        panel(),
                    );
                }
            });
            let tail = w.node(
                scroll,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            w.effect(move |w| {
                if w.get(boxed) {
                    w.node(
                        tail,
                        NodeKind::Box,
                        LayoutStyle::default().fixed(4.0, 4.0).clip(),
                        panel(),
                    );
                }
            });
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.w().set(shown, false);
    d.pump();
    d.w().set(boxed, true);
    d.pump();
    d.attach();
    d.click(Role::Button, "Run").unwrap();
    assert_eq!(
        hits.get(),
        1,
        "the press reached the button inside the scroll area"
    );
    let n = d.find(Role::Button, "Run").unwrap();
    assert_eq!(
        d.readable(n).verdict,
        Ok(()),
        "and it is drawn inside the area's own clip"
    );
}

/// A row with its own chunk inside a plain box is placed again when the box moves, though its own
/// place inside the box stays: a row opening above the box moves its owners' regions and drawing
/// with it (found by Life: Karma's lines kept their old regions under a question row that opened
/// above them, covering "Pause").
#[test]
fn owners_inside_a_box_that_moves_are_placed_again() {
    let mut d = double();
    let open = d.w().signal(false);
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    let line: Rc<Cell<NodeIdx>> = Rc::default();
    let l2 = line.clone();
    d.w().add_item(
        1,
        "Lines",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            w.set_visual(root, panel());
            let above = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(0.0)),
                Visual::NONE,
            );
            w.effect(move |w| {
                let h = if w.get(open) { 60.0 } else { 0.0 };
                w.untrack(|w| {
                    w.set_layout(
                        above,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fixed(h)),
                    )
                });
            });
            let lines = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            let row = w.owner_node(
                lines,
                NodeKind::Box,
                LayoutStyle::row().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            l2.set(row);
            let b = w.label(row, LayoutStyle::default().pad(4.0), ink(14.0), "Pause");
            let h = h.clone();
            w.on_click(b, Action::Fn(Rc::new(move |_, _| h.set(h.get() + 1))));
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    ..Default::default()
                },
            );
            let below = w.label(root, LayoutStyle::default().pad(4.0), ink(14.0), "Below");
            w.on_click(below, Action::Fn(Rc::new(|_, _| {})));
            w.semantics(
                below,
                Semantics {
                    role: Role::Button,
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.w().set(open, true);
    d.pump();
    d.attach();
    let row = line.get();
    let slot = d.c.w.rows.inner[row as usize];
    assert_eq!(
        d.node_origin(1, slot),
        [0.0, 60.0],
        "the line's node moved down with its box"
    );
    d.click(Role::Button, "Pause").unwrap();
    d.click(Role::Button, "Below").unwrap();
    assert_eq!(hits.get(), 1);
}

/// A label whose own effect folds it to no height when its text empties moves what is under it
/// up; presses then land where those controls are drawn, a plain one and one with its own chunk
/// (a field) alike (found by Records: the Extension Editor's status line emptied and the next
/// press on "Find schema" landed on the body).
#[test]
fn controls_under_a_line_that_folds_take_presses_where_they_are_drawn() {
    use lince_content::world::FieldBinding;
    let mut d = double();
    let status = d
        .w()
        .signal(std::sync::Arc::<str>::from("Loading schemas and fields…"));
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    d.w().add_item(
        1,
        "Editor",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(8.0),
            );
            w.set_visual(root, panel());
            let col = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .scroll_y(),
                Visual::NONE,
            );
            let line = w.bound_label(
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                ink(14.0),
                move |w| w.get(status),
            );
            w.effect(move |w| {
                let empty = w.get(status).is_empty();
                w.untrack(|w| {
                    w.set_layout(
                        line,
                        if empty {
                            LayoutStyle::default()
                                .w(Sizing::Fill(1.0))
                                .h(Sizing::Fixed(0.0))
                        } else {
                            LayoutStyle::default().w(Sizing::Fill(1.0))
                        },
                    )
                });
            });
            let row = w.node(
                col,
                NodeKind::Box,
                LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0),
                Visual::NONE,
            );
            let f = w.field(
                row,
                LayoutStyle::default().w(Sizing::Fixed(120.0)).pad(4.0),
                Visual {
                    fill: 0,
                    border: 1.0,
                    border_colour: rgba(20, 22, 28, 255),
                    ..Visual::NONE
                },
                ink(14.0),
                FieldBinding::Local,
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Schema".into()),
                    ..Default::default()
                },
            );
            let b = w.label(
                row,
                LayoutStyle::default().pad(4.0),
                ink(14.0),
                "Find schema",
            );
            let h = h.clone();
            w.on_click(b, Action::Fn(Rc::new(move |_, _| h.set(h.get() + 1))));
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 200.0], Lod::Live);
    d.pump();
    d.attach();
    d.click(Role::Button, "Find schema").unwrap();
    d.w().set(status, std::sync::Arc::from(""));
    d.pump();
    d.attach();
    d.click(Role::Button, "Find schema").unwrap();
    assert_eq!(hits.get(), 2);
    d.click(Role::TextInput, "Schema").unwrap();
    let f = d.find(Role::TextInput, "Schema").unwrap();
    assert_eq!(
        d.c.w.focus.map(|f| f.1),
        Some(f),
        "the press reached the field where it is drawn"
    );
}

/// A row with its own chunk (a glyph picture, a field) inside a box that clips takes the box's
/// clip, and the new one when the box's clip changes: collapsed, the box hides its second line
/// (found by the workspace agent: the edit panel's tab strip collapsed and its second line's
/// glyphs still drew over the page heading).
#[test]
fn owners_inside_a_clipping_box_take_its_clip() {
    let mut d = double();
    let open = d.w().signal(true);
    d.w().add_item(
        1,
        "Strip",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            w.set_visual(root, panel());
            let strip = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).clip(),
                Visual::NONE,
            );
            w.effect(move |w| {
                let mut l = LayoutStyle::column().w(Sizing::Fill(1.0)).clip();
                if !w.get(open) {
                    l.max[1] = 40.0;
                }
                w.untrack(|w| w.set_layout(strip, l));
            });
            for name in ["First line", "Second line"] {
                let line = w.owner_node(
                    strip,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(40.0)),
                    Visual::NONE,
                );
                let n = w.label(line, LayoutStyle::default().pad(4.0), ink(14.0), name);
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Label,
                        name: Some(name.into()),
                        ..Default::default()
                    },
                );
            }
            w.node(
                root,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(40.0)),
                Visual::NONE,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.attach();
    let verdict = |d: &mut StageDouble, name: &str| {
        let n = d.find(Role::Label, name).expect("named");
        d.readable(n).verdict
    };
    assert_eq!(
        verdict(&mut d, "Second line"),
        Ok(()),
        "open, both lines show"
    );
    d.w().set(open, false);
    d.pump();
    d.attach();
    assert_eq!(verdict(&mut d, "First line"), Ok(()));
    assert_eq!(
        verdict(&mut d, "Second line"),
        Err(Unreadable::Clipped),
        "collapsed, the box hides its second line"
    );
    d.w().set(open, true);
    d.pump();
    d.attach();
    assert_eq!(verdict(&mut d, "Second line"), Ok(()), "and shows it again");
}

/// Boxes land on whole device px, each edge rounded on its own, so a 1 px border is one row of
/// pixels and boxes that touch still touch; a row with its own chunk is placed on whole px too.
#[test]
fn boxes_and_owners_land_on_whole_device_pixels() {
    let mut d = double();
    let field: Rc<Cell<NodeIdx>> = Rc::default();
    let f2 = field.clone();
    d.w().add_item(
        1,
        "Snapped",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            w.node(
                root,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(10.5)),
                Visual::NONE,
            );
            w.node(
                root,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fixed(100.3))
                    .h(Sizing::Fixed(20.4)),
                Visual {
                    fill: rgba(200, 200, 200, 255),
                    border: 1.0,
                    border_colour: rgba(20, 20, 20, 255),
                    ..Visual::NONE
                },
            );
            w.node(
                root,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fixed(100.3))
                    .h(Sizing::Fixed(20.4)),
                Visual {
                    fill: rgba(150, 150, 150, 255),
                    ..Visual::NONE
                },
            );
            f2.set(
                w.owner_node(
                    root,
                    NodeKind::Box,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(20.0)),
                    panel(),
                ),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    let rects: Vec<[f32; 4]> = d
        .prims(1)
        .iter()
        .filter(|(p, _)| p.kind_bits() == lince_wire::Kind::Rect as u32)
        .map(|(p, o)| [o[0] + p.a[0], o[1] + p.a[1], p.a[2], p.a[3]])
        .collect();
    assert!(rects.len() >= 3, "{rects:?}");
    for r in &rects {
        for v in [r[0], r[1], r[0] + r[2], r[1] + r[3]] {
            assert_eq!(v, v.round(), "an edge off the pixel grid: {r:?}");
        }
    }
    let ys: Vec<(f32, f32)> = rects.iter().map(|r| (r[1], r[1] + r[3])).collect();
    assert!(ys.windows(2).any(|p| p[0].1 == p[1].0), "{ys:?}");
    let slot = d.c.w.rows.inner[field.get() as usize];
    let o = d.node_origin(1, slot);
    assert_eq!(
        o,
        [o[0].round(), o[1].round()],
        "the owner's node is on whole px"
    );
}

/// A field inside boxes that clip (a Castle's frame, a scroll area, a panel built later) draws its
/// border and its text: the clip it takes is the nearest box's that clips now — a box hidden at no
/// height with `clip()` and shown by dropping it no longer clips (found by Records: the Record
/// view's fields, in such a box, drew nothing).
#[test]
fn a_field_inside_clipping_boxes_draws_its_text_and_border() {
    use lince_content::world::FieldBinding;
    let mut d = double();
    let open = d.w().signal(false);
    d.w().add_item(
        1,
        "Castle",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .clip(),
            );
            w.set_visual(root, panel());
            let frame = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(8.0)
                    .clip(),
                panel(),
            );
            let scroll = w.node(
                frame,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .scroll_y(),
                Visual::NONE,
            );
            let edge = Visual {
                fill: 0,
                border: 1.0,
                border_colour: rgba(20, 22, 28, 255),
                ..Visual::NONE
            };
            let f = w.field(
                scroll,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                edge,
                ink(16.0),
                FieldBinding::Local,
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
            w.set_field_text(f, "A title");
            let panel_box = w.node(
                scroll,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(0.0))
                    .clip(),
                Visual::NONE,
            );
            w.effect(move |w| {
                if w.get(open) {
                    w.untrack(|w| {
                        w.set_layout(panel_box, LayoutStyle::column().w(Sizing::Fill(1.0)))
                    });
                    let g = w.field(
                        panel_box,
                        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                        edge,
                        ink(16.0),
                        FieldBinding::Local,
                        false,
                    );
                    w.semantics(
                        g,
                        Semantics {
                            role: Role::TextInput,
                            name: Some("Slug".into()),
                            ..Default::default()
                        },
                    );
                    w.set_field_text(g, "a-slug");
                }
            });
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.w().set(open, true);
    d.pump();
    d.attach();
    for name in ["Title", "Slug"] {
        let n = d.find(Role::TextInput, name).expect("named");
        assert_eq!(d.readable(n).verdict, Ok(()), "{name}'s text");
        let slot = d.c.w.rows.inner[n as usize];
        let it = &d.items[&1];
        let border = d
            .prims(1)
            .into_iter()
            .find(|(p, _)| p.node == slot && p.kind_bits() == lince_wire::Kind::Rect as u32)
            .expect("a border");
        let r = d.node_rect(n).unwrap();
        assert!(
            border.0.clip == 0 || it.clips.contains_key(&border.0.clip),
            "{name}'s clip is at the Stage"
        );
        let centre = [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5];
        assert!(
            d.hit(centre).is_some_and(|h| h.1.0 == n),
            "{name} takes a press where it is drawn"
        );
    }
}

/// A box that clips inside a scroll area (a field's box, as on the Organ Castle's Local settings
/// page) is cut by the area's viewport too: its clip names the viewport's as the clip around it, so
/// scrolled half out of the area nothing it holds draws past the viewport. The Stage applied only
/// the nearest clip, so a field half scrolled out drew over what lies below the area.
#[test]
fn a_clipping_box_scrolled_half_out_of_its_area_draws_nothing_past_it() {
    use lince_content::world::FieldBinding;
    let mut d = double();
    let nodes: Rc<Cell<(NodeIdx, NodeIdx)>> = Rc::default();
    let n2 = nodes.clone();
    d.w().add_item(
        1,
        "Settings",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            w.set_visual(root, panel());
            let area = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(100.0))
                    .scroll_y(),
                Visual::NONE,
            );
            w.node(
                area,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(130.0)),
                Visual::NONE,
            );
            let boxed = w.node(
                area,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(60.0))
                    .clip(),
                panel(),
            );
            let edge = Visual {
                fill: rgba(200, 202, 210, 255),
                border: 1.0,
                border_colour: rgba(20, 22, 28, 255),
                ..Visual::NONE
            };
            let f = w.field(
                boxed,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(60.0))
                    .pad(4.0),
                edge,
                ink(16.0),
                FieldBinding::Local,
                false,
            );
            w.set_field_text(f, "Local name");
            w.node(
                area,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(300.0)),
                Visual::NONE,
            );
            w.label(
                root,
                LayoutStyle::default().pad(4.0),
                ink(14.0),
                "Below the area",
            );
            n2.set((area, boxed));
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 300.0], Lod::Live);
    d.pump();
    let (area, boxed) = nodes.get();
    d.wheel([150.0, 50.0], 60.0);
    d.pump();
    assert_eq!(
        d.scroll_offset(1, d.c.w.rows.inner[area as usize]),
        Some(60.0)
    );
    let viewport = d.c.w.owners[&area].clip;
    let clip = d.c.w.enc.clips[&boxed].slot;
    assert_ne!(viewport, 0);
    assert_eq!(
        d.items[&1].clips[&clip].2, viewport,
        "the box's clip is cut by the area's viewport"
    );
    let vp = d.node_rect(area).unwrap();
    let (mut shown, mut past) = (0, 0);
    for (p, o) in d.prims(1) {
        if p.clip != clip || p.kind_bits() != lince_wire::Kind::Rect as u32 {
            continue;
        }
        let r = [o[0] + p.a[0], o[1] + p.a[1], p.a[2], p.a[3]];
        for i in 0..=20 {
            for j in 0..=20 {
                let q = [
                    r[0] + r[2] * (i as f32 + 0.5) / 21.5,
                    r[1] + r[3] * (j as f32 + 0.5) / 21.5,
                ];
                let inside =
                    q[0] >= vp[0] && q[0] < vp[0] + vp[2] && q[1] >= vp[1] && q[1] < vp[1] + vp[3];
                past += usize::from(!inside);
                if d.clip_shows(1, p.clip, q) {
                    shown += 1;
                    assert!(inside, "drawn at {q:?}, past the viewport {vp:?}");
                }
            }
        }
    }
    assert!(past > 0, "the box reaches past the viewport");
    assert!(shown > 0, "its part inside the viewport shows");
}

/// The schedule in a Logic study is wider than its editor. Only the visible part of
/// the line can paint, and the part under the pointer must be the part being edited.
#[test]
fn a_long_line_stays_inside_its_field_and_tracks_the_caret() {
    use lince_content::text::keys::keysym;
    let mut d = double();
    d.w().add_item(
        1,
        "Study",
        Rc::new(move |w: &mut World, _, root| {
            let f = w.field(
                root,
                LayoutStyle::default().w(Sizing::Fixed(112.0)).pad(4.0),
                panel(),
                ink(16.0),
                lince_content::world::FieldBinding::Local,
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Schedule".into()),
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [420.0, 60.0], Lod::Live);
    d.pump();
    d.attach();
    d.click(Role::TextInput, "Schedule").unwrap();
    let input = "clock clk 10 40; 0 reset_n 0; 0 write 1; 0 addr 2; 0 data 42; 8 reset_n 1";
    d.text(input);
    let n = d.find(Role::TextInput, "Schedule").unwrap();
    let slot = d.c.w.rows.inner[n as usize];
    let origin = |d: &StageDouble| {
        let letters: Vec<_> = d.prims(1).into_iter().map(|(p, _)| p)
            .filter(|p| p.node == slot && p.kind_bits() == lince_wire::Kind::Glyph as u32)
            .collect();
        let first = letters.first().expect("the line draws text");
        let (node, rect, _) = d.items[&1].clips[&first.clip];
        assert_eq!(node, slot);
        assert_eq!([rect[0], rect[2]], [0.0, 112.0]);
        assert!(letters.iter().all(|p| p.clip == first.clip));
        first.a[0]
    };
    let end = origin(&d);
    assert!(end < -100.0, "the tail is visible after input, origin {end}");
    d.click(Role::TextInput, "Schedule").unwrap();
    let at = d.w().field_value(n).unwrap().1;
    assert!(at > input.len() / 2 && at < input.len(), "click at {at}");
    d.press(keysym::HOME);
    assert!(origin(&d) >= 0.0, "Home restores the beginning");
    d.press(keysym::END);
    assert!((origin(&d) - end).abs() < 0.01);
    assert_eq!(d.w().field_text(n), Some(input));
}
