//! Content time per event for the workspace components and the shared controls (`05ah` step 6), on the
//! stage double: no GPU, Content's time only (its handlers, turns and deferred units; the double's
//! own work is excluded), and the computations each event re-ran.
//!
//! Every element has its events: the edit panel opened (built, and with its rows kept), closed and
//! switched to another tab; one key in the shortcut editor's search over 100 commands; the deletion
//! dialog asked for and cancelled; the selection changed with the panel open; a tooltip shown and
//! hidden, from the Stage's hover and from here; Overview opened and closed; the tutorial's card
//! given its next page; a dropdown's menu opened and a choice made; one step of a slider by key and
//! one by the Stage's drag; the colour picker opened, dragged in its square and a hex colour typed;
//! one answer typed into a question form; the schedule editor opened; one key in the Operation
//! palette over 1,000 Records, and the palette opened; the file picker opened, one step of its
//! choice and a type-ahead letter over 20,000 entries, and a folder of 20,000 entries shown (its
//! listing and sorting run inline here: on a worker in the program); a compact group's tab strip
//! made, another member shown, a member joining; the switcher's list opened (built, and with its
//! rows kept), another entry chosen next to the last and far from it over 300 entries, and closed.
//!
//! `cargo run -p lince-workspace --profile fast --features measure --example measure`

#[path = "../tests/common/mod.rs"]
mod common;

use common::Rig;
use lince_content::bus::Value;
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeKind, Role};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::world::{Builder, World};
use lince_controls::{self as controls, ScheduleTarget, SliderDef, look};
use lince_workspace::edit::Tab;
use lince_workspace::keys::{self, CommandDef, Scope};
use lince_workspace::model::WorkspaceRow;
use lince_workspace::overview::{OverviewItem, OverviewSpace};
use lince_workspace::palette::FIELD_NAME;
use lince_workspace::picker;
use lince_workspace::tutorial::{Lesson, Mode};
use lince_workspace::{Env, Workspace, toolbar};
use std::rc::Rc;
use std::sync::Arc;

const N: usize = 60;

/// Runs `f` (which queues input) `N` times; prints the median and spread of Content's time and
/// the computations of the median sample.
fn measure(name: &str, rig: &mut Rig, f: impl FnMut(&mut Rig, usize)) {
    measure_after(name, rig, |_, _| {}, f);
}

/// As [`measure`], with `setup` run before each sample and not counted.
fn measure_after(
    name: &str,
    rig: &mut Rig,
    mut setup: impl FnMut(&mut Rig, usize),
    mut f: impl FnMut(&mut Rig, usize),
) {
    let mut samples: Vec<(u64, u64)> = Vec::with_capacity(N);
    for i in 0..N {
        setup(rig, i);
        rig.pump();
        let (t0, r0) = (rig.d.content_ns, rig.d.c.w.rt.stats.runs);
        f(rig, i);
        rig.pump();
        samples.push((rig.d.content_ns - t0, rig.d.c.w.rt.stats.runs - r0));
    }
    samples.sort_unstable();
    let (lo, hi) = (samples[N / 10].0, samples[N - 1 - N / 10].0);
    let (med, runs) = samples[N / 2];
    println!(
        "{name:<44} median {:>8.1} µs   p10–p90 {:>7.1}–{:>7.1} µs   computations {runs}",
        med as f64 / 1e3,
        lo as f64 / 1e3,
        hi as f64 / 1e3
    );
}

fn start() -> (Rig, Workspace, common::Seeded) {
    let mut rig = Rig::new([1920.0, 1080.0]);
    let ws = Workspace::install(rig.w(), Env::default());
    let items = rig.seed(&ws);
    rig.d.attach();
    rig.pump();
    (rig, ws, items)
}

fn main() {
    let (mut rig, ws, items) = start();
    measure_after(
        "enter edit mode (panel + General built)",
        &mut rig,
        |rig, _| {
            rig.w().set_edit_mode(false);
            rig.pump();
            rig.d.c.w.release_item(items.panel);
        },
        |rig, _| rig.w().set_edit_mode(true),
    );
    measure_after(
        "enter edit mode again (rows kept 2 s)",
        &mut rig,
        |rig, _| rig.w().set_edit_mode(false),
        |rig, _| rig.w().set_edit_mode(true),
    );
    measure_after(
        "leave edit mode",
        &mut rig,
        |rig, _| rig.w().set_edit_mode(true),
        |rig, _| rig.w().set_edit_mode(false),
    );
    rig.w().set_edit_mode(true);
    rig.pump();
    let tabs = ["Workspaces", "Sand store", "General"];
    measure("switch the panel's tab", &mut rig, |rig, i| {
        rig.d.click(Role::Button, tabs[i % 3]).expect("a tab");
    });
    rig.d
        .click(Role::Button, "General")
        .expect("the General tab");
    rig.pump();
    measure(
        "the selection changes (panel open, 1 or 2 items)",
        &mut rig,
        |rig, i| {
            let items: Vec<u32> = if i % 2 == 0 {
                vec![900, 901]
            } else {
                vec![902]
            };
            rig.d.send(lince_wire::UiEvent::Selection {
                items,
                windows: vec![],
            });
        },
    );
    let table: Vec<CommandDef> = (0..100)
        .map(|i| CommandDef {
            id: format!("cmd.{i}").into(),
            name: format!("Command {i}").into(),
            scope: Scope::Desktop,
            default: keys::parse("Unbound").unwrap(),
            mouse: false,
        })
        .collect();
    let m = ws.model();
    rig.w().set(m.command_table, table);
    rig.pump();
    rig.d
        .click(Role::Button, Tab::Shortcuts.name())
        .expect("the Shortcuts tab");
    rig.pump();
    let search = rig.find(
        Role::TextInput,
        "Search command names, scopes or key combinations",
    );
    measure(
        "one key in the shortcut search (100 commands)",
        &mut rig,
        |rig, i| {
            let text = if i % 2 == 0 {
                "Command 10"
            } else {
                "Command 1"
            };
            rig.d.send(lince_wire::UiEvent::Access {
                item: items.panel,
                node: lince_wire::NodeRef(search),
                action: lince_wire::AccessAction::SetValue(text.into()),
            });
        },
    );
    drop(ws);

    let (mut rig, ws, items) = start();
    let w2 = ws.clone();
    measure_after(
        "ask to delete two items (dialog built)",
        &mut rig,
        |rig, _| {
            let _ = rig.d.click(Role::Button, "Cancel");
            rig.pump();
            rig.d.c.w.release_item(items.dialog);
        },
        move |rig, _| w2.request_delete(rig.w(), items.dialog, vec![900, 901]),
    );
    let w2 = ws.clone();
    measure_after(
        "ask again (rows kept 2 s)",
        &mut rig,
        |rig, _| {
            let _ = rig.d.click(Role::Button, "Cancel");
        },
        move |rig, _| w2.request_delete(rig.w(), items.dialog, vec![900, 901]),
    );
    let w2 = ws.clone();
    measure_after(
        "cancel the deletion",
        &mut rig,
        move |rig, _| w2.request_delete(rig.w(), items.dialog, vec![900, 901]),
        |rig, _| {
            rig.d.click(Role::Button, "Cancel").expect("Cancel");
        },
    );
    let target = rig.find(Role::Button, toolbar::EDIT_OFF);
    measure_after(
        "show a tooltip (the Stage's hover)",
        &mut rig,
        move |rig, _| rig.hover_tip(target, false),
        move |rig, _| {
            let bind_gen = rig.d.c.w.rows.ver[target as usize];
            let item = rig.d.c.w.rows.item[target as usize];
            rig.d.send(lince_wire::UiEvent::Tooltip {
                item,
                node: lince_wire::NodeRef(target),
                bind_gen,
                on: true,
                by_keyboard: false,
            });
        },
    );
    rig.hover_tip(target, false);
    let (w2, w3) = (ws.clone(), ws.clone());
    measure_after(
        "show a tooltip",
        &mut rig,
        move |rig, _| w2.tooltip(rig.w(), items.tooltip, None),
        move |rig, _| {
            w3.tooltip(
                rig.w(),
                items.tooltip,
                Some((target, "Toggle edit mode", false)),
            )
        },
    );
    let (w2, w3) = (ws.clone(), ws.clone());
    measure_after(
        "hide a tooltip",
        &mut rig,
        move |rig, _| {
            w2.tooltip(
                rig.w(),
                items.tooltip,
                Some((target, "Toggle edit mode", false)),
            )
        },
        move |rig, _| w3.tooltip(rig.w(), items.tooltip, None),
    );
    let m = ws.model();
    rig.w().set(
        m.workspaces,
        vec![
            WorkspaceRow {
                id: 1,
                number: Some(1),
                name: "Home".into(),
                active: true,
            },
            WorkspaceRow {
                id: 2,
                number: Some(2),
                name: "Lab".into(),
                active: false,
            },
        ],
    );
    let cards: Vec<(u32, OverviewItem)> = (0..12u32)
        .map(|i| {
            (
                1 + i % 2,
                OverviewItem {
                    item: 10 + i,
                    name: format!("Item {i}").into(),
                    rect: [0.05 + 0.07 * (i / 2) as f32, 0.1, 0.06, 0.2],
                    focused: i == 0,
                },
            )
        })
        .collect();
    rig.w().set(m.overview_items, cards);
    rig.pump();
    let (w2, w3) = (ws.clone(), ws.clone());
    measure_after(
        "open Overview (2 workspaces, 12 items, built)",
        &mut rig,
        |rig, _| {
            rig.d.key(keysym::ESCAPE, lince_wire::Mods(0), None);
            rig.pump();
            rig.d.c.w.release_item(items.overview);
            if let Some(bd) = w3.overview_backdrop(rig.w(), items.overview) {
                rig.d.c.w.release_item(bd);
            }
        },
        move |rig, _| w2.open_overview(rig.w(), items.overview),
    );
    let w2 = ws.clone();
    measure_after(
        "open Overview again (rows kept 2 s)",
        &mut rig,
        |rig, _| rig.d.key(keysym::ESCAPE, lince_wire::Mods(0), None),
        move |rig, _| w2.open_overview(rig.w(), items.overview),
    );
    let w2 = ws.clone();
    measure_after(
        "close Overview (Escape)",
        &mut rig,
        move |rig, _| w2.open_overview(rig.w(), items.overview),
        |rig, _| rig.d.key(keysym::ESCAPE, lince_wire::Mods(0), None),
    );
    let rows5: Vec<WorkspaceRow> = (1..=5u32)
        .map(|k| WorkspaceRow {
            id: k,
            number: Some(k),
            name: format!("Workspace {k}").into(),
            active: k == 1,
        })
        .collect();
    let items5: Vec<(u32, OverviewItem)> = (0..500u32)
        .map(|i| {
            (
                1 + i / 100,
                OverviewItem {
                    item: 1000 + i,
                    name: format!("Card {i}").into(),
                    rect: [0.0; 4],
                    focused: i == 0,
                },
            )
        })
        .collect();
    let spaces5: Vec<OverviewSpace> = (1..=5u32)
        .map(|k| OverviewSpace {
            workspace: k,
            stage: 10 + k as u8,
            content: None,
            boxes: (0..100u32)
                .map(|j| {
                    let (x, y) = (f64::from(j % 10) * 240.0, f64::from(j / 10) * 150.0);
                    (1000 + (k - 1) * 100 + j, [x, y, x + 200.0, y + 100.0])
                })
                .collect(),
        })
        .collect();
    rig.w().set(m.workspaces, rows5);
    rig.w().set(m.overview_items, items5);
    rig.w().set(m.overview_spaces, spaces5);
    rig.pump();
    let (w2, w3) = (ws.clone(), ws.clone());
    measure_after(
        "open Overview (5 workspaces, 500 items, previews, built)",
        &mut rig,
        move |rig, _| {
            rig.d.key(keysym::ESCAPE, lince_wire::Mods(0), None);
            rig.pump();
            rig.d.c.w.release_item(items.overview);
            if let Some(bd) = w3.overview_backdrop(rig.w(), items.overview) {
                rig.d.c.w.release_item(bd);
            }
        },
        move |rig, _| w2.open_overview(rig.w(), items.overview),
    );
    measure(
        "one wheel step over Overview's list (both lists)",
        &mut rig,
        |rig, i| {
            rig.d
                .wheel([640.0, 500.0], if i % 2 == 0 { 24.0 } else { -24.0 });
        },
    );
    rig.d.key(keysym::ESCAPE, lince_wire::Mods(0), None);
    rig.pump();
    let page = |i: usize| Lesson {
        title: "Edit mode and the store".into(),
        mode: Mode::Assisted,
        intro: None,
        instructions: format!("Step {i}: open Edit mode, then find the store.").into(),
        status: "Try the highlighted action, or use Next to perform it.".into(),
        can_perform: true,
        next_page: Some("Canvas navigation".into()),
        can_retry: false,
        closed_summary: None,
        target: None,
        practice: true,
        samples: Vec::new(),
    };
    let m2 = m.clone();
    measure(
        "the tutorial's card shows its next page",
        &mut rig,
        move |rig, i| rig.w().set(m2.lesson, Some(page(i))),
    );
    drop(ws);

    let mut rig = Rig::new([1920.0, 1080.0]);
    let v = {
        let root = rig.w().rt.root();
        rig.w().within(root, |w| w.signal(0usize))
    };
    let b: Builder = Rc::new(move |w: &mut World, _item, root| {
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(10.0),
            Visual::NONE,
        );
        let opts: Vec<Arc<str>> = (0..12).map(|i| Arc::from(format!("Choice {i}"))).collect();
        controls::select(w, col, "Condition", opts, v);
        let s = w.signal(50.0f64);
        controls::slider(w, col, "Volume", SliderDef::new(0.0, 100.0, 1.0, 0, "%"), s);
        let c = w.signal([18u8, 52, 86, 255]);
        controls::colour_picker(w, col, "Test", c, true);
        let schema = r#"{"type":"object","properties":{"name":{"type":"string","title":"Name"},"count":{"type":"integer","minimum":1},"agree":{"type":"boolean"},"note":{"type":"string"}},"required":["name"]}"#;
        controls::question_form(w, col, schema, None).expect("a form");
        let f = look::input(
            w,
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            "Start date",
            "2026-10-08",
            64,
        );
        controls::schedule_button(w, col, ScheduleTarget::Field(f));
    });
    rig.item(7, "Panel", [40.0, 40.0], [420.0, 1000.0], b);
    rig.d.attach();
    rig.pump();
    measure("open a dropdown's menu (12 choices)", &mut rig, |rig, _| {
        rig.d.click(Role::ComboBox, "Condition").expect("toggle");
        rig.pump();
        rig.d.click(Role::ComboBox, "Condition").expect("toggle");
    });
    measure("choose in an open menu", &mut rig, |rig, i| {
        rig.d.click(Role::ComboBox, "Condition").expect("toggle");
        rig.pump();
        rig.d
            .click(Role::Button, &format!("Choice {}", i % 8))
            .expect("choice");
    });
    let track = rig.find(Role::Slider, "Volume");
    rig.focus(track);
    measure("one slider step (key)", &mut rig, |rig, i| {
        rig.d.key(
            if i % 2 == 0 {
                keysym::RIGHT
            } else {
                keysym::LEFT
            },
            lince_wire::Mods(0),
            None,
        );
    });
    let bg = rig.d.c.w.rows.ver[track as usize];
    rig.d.send(lince_wire::UiEvent::Value {
        item: 7,
        node: lince_wire::NodeRef(track),
        bind_gen: bg,
        fraction: [0.5, 0.0],
        phase: lince_wire::ValuePhase::Begin,
    });
    rig.pump();
    measure("one step of the Stage's slider drag", &mut rig, |rig, i| {
        let f = if i % 2 == 0 { 0.3 } else { 0.7 };
        rig.d.send(lince_wire::UiEvent::Value {
            item: 7,
            node: lince_wire::NodeRef(track),
            bind_gen: bg,
            fraction: [f, 0.0],
            phase: lince_wire::ValuePhase::Move,
        });
    });
    rig.d.send(lince_wire::UiEvent::Value {
        item: 7,
        node: lince_wire::NodeRef(track),
        bind_gen: bg,
        fraction: [0.5, 0.0],
        phase: lince_wire::ValuePhase::End,
    });
    rig.pump();
    measure("a hex colour typed (picker closed)", &mut rig, |rig, i| {
        let n = rig.find(Role::TextInput, "Test color, hex value");
        let item = rig.d.c.w.rows.item[n as usize];
        rig.d.send(lince_wire::UiEvent::Access {
            item,
            node: lince_wire::NodeRef(n),
            action: lince_wire::AccessAction::SetValue(format!("#{:06X}", i * 977).into()),
        });
    });
    measure_after(
        "open the colour picker (square, strip painted)",
        &mut rig,
        |rig, _| controls::popup::close_all(rig.w()),
        |rig, _| {
            rig.d
                .click(Role::Button, "Choose Test color")
                .expect("the swatch");
        },
    );
    {
        if controls::popup::open_popups().is_empty() {
            rig.d
                .click(Role::Button, "Choose Test color")
                .expect("the swatch");
            rig.pump();
        }
        let sq = rig.find(Role::Group, "Test saturation and value");
        let (item, bg) = (
            rig.d.c.w.rows.item[sq as usize],
            rig.d.c.w.rows.ver[sq as usize],
        );
        rig.d.send(lince_wire::UiEvent::Value {
            item,
            node: lince_wire::NodeRef(sq),
            bind_gen: bg,
            fraction: [0.5, 0.5],
            phase: lince_wire::ValuePhase::Begin,
        });
        rig.pump();
        measure(
            "one step of the Stage's drag in the picker's square",
            &mut rig,
            |rig, i| {
                let f = (i % 20) as f32 / 20.0;
                rig.d.send(lince_wire::UiEvent::Value {
                    item,
                    node: lince_wire::NodeRef(sq),
                    bind_gen: bg,
                    fraction: [f, 1.0 - f],
                    phase: lince_wire::ValuePhase::Move,
                });
            },
        );
        rig.d.send(lince_wire::UiEvent::Value {
            item,
            node: lince_wire::NodeRef(sq),
            bind_gen: bg,
            fraction: [0.5, 0.5],
            phase: lince_wire::ValuePhase::End,
        });
        rig.pump();
    }
    measure_after(
        "close the colour picker",
        &mut rig,
        |rig, _| {
            if controls::popup::open_popups().is_empty() {
                rig.d
                    .click(Role::Button, "Choose Test color")
                    .expect("the swatch");
            }
        },
        |rig, _| controls::popup::close_all(rig.w()),
    );
    measure(
        "one answer typed into a question form",
        &mut rig,
        |rig, i| {
            let n = rig.find(Role::TextInput, "Name (required)");
            rig.d.send(lince_wire::UiEvent::Access {
                item: 7,
                node: lince_wire::NodeRef(n),
                action: lince_wire::AccessAction::SetValue(format!("Answer {i}").into()),
            });
        },
    );
    measure_after(
        "open the schedule editor",
        &mut rig,
        |rig, _| controls::popup::close_all(rig.w()),
        |rig, _| {
            rig.d
                .click(Role::Button, "Date / time")
                .expect("the schedule button");
        },
    );
    controls::popup::close_all(rig.w());

    let (mut rig, ws, items) = start();
    ws.open_palette(rig.w(), items.palette);
    rig.pump();
    let rows = (0..1000u64)
        .map(|i| {
            common::row(
                i + 1,
                &[
                    ("slug", Value::Text(format!("rec{i:04}").into())),
                    ("head", Value::Text(format!("Record {i}").into())),
                    ("quantity", Value::Int(-1)),
                ],
            )
        })
        .collect();
    common::snapshot(&mut rig.d, 0x00C0_0000, 1, rows);
    rig.pump();
    let f = rig.find(Role::TextInput, FIELD_NAME);
    rig.focus(f);
    rig.d.type_keys("@rec0");
    rig.pump();
    measure(
        "one key in the palette (1,000 Records)",
        &mut rig,
        |rig, i| {
            if i % 2 == 0 {
                rig.d.type_keys("1")
            } else {
                rig.d.key(keysym::BACKSPACE, lince_wire::Mods(0), None)
            }
        },
    );
    measure("open the palette", &mut rig, |rig, _| {
        rig.d.key(keysym::ESCAPE, lince_wire::Mods(0), None);
        rig.pump();
        if let Some(ws) = rig.ws.clone() {
            ws.open_palette(rig.w(), items.palette);
        }
    });
    picker_events();
    arrangement_events();
    let _ = toolbar::EDIT_OFF;
}

/// The tabs of a compact group and the switcher's list (EL-55, EL-56).
fn arrangement_events() {
    use lince_content::vocab::{Placed, SwitchEntry, SwitcherEvent};
    use lince_wire::UiEvent;
    let (mut rig, ws, _items) = start();
    let titles: Vec<String> = (0..300).map(|k| format!("Sand {k}")).collect();
    let placed: Vec<Placed> = titles
        .iter()
        .enumerate()
        .map(|(k, t)| {
            let id = 5000 + k as u32;
            rig.w().add_item(id, t, Rc::new(|_: &mut World, _, _| {}));
            Placed::Item(id)
        })
        .collect();
    rig.pump();
    let three = placed[..3].to_vec();
    let mut group = 0u32;
    let t3 = three.clone();
    measure_after(
        "a compact group forms (strip built, 3 tabs)",
        &mut rig,
        |rig, i| {
            if i > 0 {
                rig.end_group(0, i as u32);
            }
        },
        |rig, i| {
            rig.d.send(UiEvent::TileGroup {
                workspace: 0,
                group: i as u32 + 1,
                members: t3.clone(),
                active: 0,
            });
        },
    );
    group += N as u32;
    let t3 = three.clone();
    measure(
        "another member shown (two tabs restyled)",
        &mut rig,
        move |rig, i| {
            rig.d.send(UiEvent::TileGroup {
                workspace: 0,
                group,
                members: t3.clone(),
                active: 1 + (i % 2) as u32,
            });
        },
    );
    let (t3, t4) = (three.clone(), placed[..4].to_vec());
    measure(
        "a member joins or leaves (the tabs built again)",
        &mut rig,
        move |rig, i| {
            rig.d.send(UiEvent::TileGroup {
                workspace: 0,
                group,
                members: if i % 2 == 0 { t4.clone() } else { t3.clone() },
                active: 0,
            });
        },
    );
    rig.end_group(0, group);
    let twelve = placed[..12].to_vec();
    let group = group + 1;
    rig.tile_group(0, group, &twelve, 0);
    measure(
        "a member out of view shown (the tabs move)",
        &mut rig,
        move |rig, i| {
            rig.d.send(UiEvent::TileGroup {
                workspace: 0,
                group,
                members: twelve.clone(),
                active: if i % 2 == 0 { 9 } else { 2 },
            });
        },
    );
    rig.end_group(0, group);
    let st = ws.switcher_state();
    let eight: Vec<SwitchEntry> = placed[..8]
        .iter()
        .map(|&target| SwitchEntry {
            target,
            workspace: 0,
        })
        .collect();
    let (e8, s2) = (eight.clone(), st.clone());
    measure_after(
        "open the switcher's list (8 entries, built)",
        &mut rig,
        move |rig, _| {
            rig.d
                .send(UiEvent::Switcher(SwitcherEvent::Closed { chosen: None }));
            rig.pump();
            if let Some(item) = s2.item.get() {
                rig.d.c.w.release_item(item);
            }
        },
        move |rig, _| {
            rig.d.send(UiEvent::Switcher(SwitcherEvent::Opened {
                entries: e8.clone(),
                selected: 1,
                output: 0,
            }))
        },
    );
    let e8 = eight.clone();
    measure_after(
        "open the switcher's list again (rows kept)",
        &mut rig,
        |rig, _| {
            rig.d
                .send(UiEvent::Switcher(SwitcherEvent::Closed { chosen: None }))
        },
        move |rig, _| {
            rig.d.send(UiEvent::Switcher(SwitcherEvent::Opened {
                entries: e8.clone(),
                selected: 1,
                output: 0,
            }))
        },
    );
    measure(
        "another entry chosen (two rows restyled)",
        &mut rig,
        |rig, i| {
            rig.d.send(UiEvent::Switcher(SwitcherEvent::Moved {
                selected: 2 + (i % 2) as u32,
            }));
        },
    );
    let e8 = eight.clone();
    measure_after(
        "close the switcher's list",
        &mut rig,
        move |rig, _| {
            rig.d.send(UiEvent::Switcher(SwitcherEvent::Opened {
                entries: e8.clone(),
                selected: 1,
                output: 0,
            }))
        },
        |rig, _| {
            rig.d
                .send(UiEvent::Switcher(SwitcherEvent::Closed { chosen: None }))
        },
    );
    let all: Vec<SwitchEntry> = placed
        .iter()
        .map(|&target| SwitchEntry {
            target,
            workspace: 0,
        })
        .collect();
    rig.switcher(SwitcherEvent::Opened {
        entries: all,
        selected: 1,
        output: 0,
    });
    measure(
        "another entry chosen (300 entries, the next one)",
        &mut rig,
        |rig, i| {
            rig.d.send(UiEvent::Switcher(SwitcherEvent::Moved {
                selected: 2 + (i % 2) as u32,
            }));
        },
    );
    measure(
        "another entry chosen (300 entries, 150 away)",
        &mut rig,
        |rig, i| {
            rig.d.send(UiEvent::Switcher(SwitcherEvent::Moved {
                selected: if i % 2 == 0 { 200 } else { 50 },
            }));
        },
    );
    rig.switcher(SwitcherEvent::Closed { chosen: None });
    let _ = ws;
}

/// A folder tree in memory: home with 20 entries, and `Projects` with 20,000.
struct Tree(std::collections::HashMap<std::path::PathBuf, Vec<picker::Entry>>);

impl picker::Folders for Tree {
    fn places(&self) -> Vec<picker::Place> {
        vec![picker::Place {
            name: "Home".into(),
            path: "/home/someone".into(),
        }]
    }

    fn list(&self, dir: &std::path::Path) -> Result<Vec<picker::Entry>, String> {
        self.0
            .get(dir)
            .cloned()
            .ok_or_else(|| "No such folder".to_string())
    }
}

fn picker_events() {
    let entry = |name: String, folder: bool| picker::Entry {
        name: name.into(),
        folder,
        size: 4_200,
        modified: 1_764_115_200,
    };
    let mut home: Vec<picker::Entry> = (0..19)
        .map(|i| entry(format!("note {i}.txt"), false))
        .collect();
    home.push(entry("Projects".into(), true));
    let mut t = std::collections::HashMap::new();
    t.insert(std::path::PathBuf::from("/home/someone"), home);
    t.insert(
        std::path::PathBuf::from("/home/someone/Projects"),
        (0..20_000)
            .map(|i| entry(format!("item{i:05}"), false))
            .collect(),
    );
    let mut rig = Rig::new([1920.0, 1080.0]);
    let ws = Workspace::install(
        rig.w(),
        Env {
            folders: Some(Arc::new(Tree(t))),
            ..Env::default()
        },
    );
    rig.item(
        77,
        "Code editor",
        [40.0, 60.0],
        [300.0, 200.0],
        Rc::new(|w: &mut World, _item, root| {
            w.node(root, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
        }),
    );
    rig.d.attach();
    rig.pump();
    let ask = |rig: &mut Rig| {
        rig.w().pick_file(
            77,
            lince_content::vocab::FileMode::ReadWrite,
            lince_content::vocab::FileScope::File,
            false,
        );
    };
    measure_after(
        "open the file picker (20 entries, listed)",
        &mut rig,
        |rig, i| {
            if i > 0 {
                rig.d.key(keysym::ESCAPE, lince_wire::Mods(0), None);
            }
        },
        |rig, _| ask(rig),
    );
    let projects = rig.find(Role::ListItem, "Projects");
    rig.click_n(projects, 2);
    measure(
        "one step of the picker's choice (20,000 entries)",
        &mut rig,
        |rig, i| {
            rig.d.key(
                if i % 2 == 0 { keysym::DOWN } else { keysym::UP },
                lince_wire::Mods(0),
                None,
            );
        },
    );
    let open = rig.sessions.first().map(|s| s.0).expect("a picker is open");
    let st = ws.picker_state(&rig.d.c.w, open).expect("its state");
    measure_after(
        "a type-ahead letter in the picker (20,000)",
        &mut rig,
        |_, _| st.restart_type_ahead(),
        |rig, i| rig.d.text(if i % 2 == 0 { "item1" } else { "item0" }),
    );
    measure_after(
        "a type-ahead miss in the picker (20,000)",
        &mut rig,
        |_, _| st.restart_type_ahead(),
        |rig, _| rig.d.text("z"),
    );
    measure_after(
        "show a folder of 20,000 entries (listed inline)",
        &mut rig,
        |rig, _| {
            rig.d.key(keysym::BACKSPACE, lince_wire::Mods(0), None);
        },
        |rig, _| rig.d.key(keysym::RETURN, lince_wire::Mods(0), None),
    );
    let _ = ws;
}
