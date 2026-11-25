//! Content time per event for the workspace tools and the shared controls (`05ah` step 6), on the stage double: no GPU,
//! Content's time only (its handlers, turns and deferred units; the double's own work is excluded),
//! and the computations each event ran.
//!
//! Events: entering edit mode (the panel and its General tab built), switching the panel to its
//! Workspaces and Store tabs and back, opening a dropdown's menu and choosing in it, one step of a
//! slider, a hex colour typed into the colour picker, one key typed into the Operation palette over
//! a catalogue of 1,000 Records, and opening the palette.
//!
//! `cargo run -p lince-tools-workspace --example measure`

#[path = "../tests/common/mod.rs"]
mod common;

use common::Rig;
use lince_controls::{self as controls, SliderDef};
use lince_tools_workspace::palette::FIELD_NAME;
use lince_tools_workspace::{toolbar, Env, Workspace};
use lince_content::bus::Value;
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeKind, Role};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::world::{Builder, World};
use std::rc::Rc;
use std::sync::Arc;

const N: usize = 60;

/// Runs `f` (which queues input) `N` times; prints the median and spread of Content's time and
/// the computations of the median sample.
fn measure(name: &str, rig: &mut Rig, f: impl FnMut(&mut Rig, usize)) {
    measure_after(name, rig, |_, _| {}, f);
}

/// As [`measure`], with `setup` run before each sample and not counted.
fn measure_after(name: &str, rig: &mut Rig, mut setup: impl FnMut(&mut Rig, usize), mut f: impl FnMut(&mut Rig, usize)) {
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
    println!("{name:<44} median {:>8.1} µs   p10–p90 {:>7.1}–{:>7.1} µs   computations {runs}", med as f64 / 1e3, lo as f64 / 1e3, hi as f64 / 1e3);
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
    // Edit mode: entering builds the panel; leaving keeps its rows for 2 s.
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
    measure_after("enter edit mode again (rows kept 2 s)", &mut rig, |rig, _| rig.w().set_edit_mode(false), |rig, _| rig.w().set_edit_mode(true));
    measure_after("leave edit mode", &mut rig, |rig, _| rig.w().set_edit_mode(true), |rig, _| rig.w().set_edit_mode(false));
    rig.w().set_edit_mode(true);
    rig.pump();
    let tabs = ["Workspaces", "Sand store", "General"];
    measure("switch the panel's tab", &mut rig, |rig, i| {
        rig.d.click(Role::Button, tabs[i % 3]).expect("a tab");
    });
    drop(ws);

    // A dropdown in a panel.
    let mut rig = Rig::new([1920.0, 1080.0]);
    let v = {
        let root = rig.w().rt.root();
        rig.w().within(root, |w| w.signal(0usize))
    };
    let b: Builder = Rc::new(move |w: &mut World, _item, root| {
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(10.0), Visual::NONE);
        let opts: Vec<Arc<str>> = (0..12).map(|i| Arc::from(format!("Choice {i}"))).collect();
        controls::select(w, col, "Condition", opts, v);
        let s = w.signal(50.0f64);
        controls::slider(w, col, "Volume", SliderDef::new(0.0, 100.0, 1.0, 0, "%"), s);
        let c = w.signal([18u8, 52, 86, 255]);
        controls::colour_picker(w, col, "Test", c, true);
    });
    rig.item(7, "Panel", [40.0, 40.0], [420.0, 700.0], b);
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
        rig.d.click(Role::Button, &format!("Choice {}", i % 12)).expect("choice");
    });
    let track = rig.find(Role::Slider, "Volume");
    rig.focus(track);
    measure("one slider step (key)", &mut rig, |rig, i| {
        rig.d.key(if i % 2 == 0 { keysym::RIGHT } else { keysym::LEFT }, lince_wire::Mods(0), None);
    });
    measure("a hex colour typed (picker closed)", &mut rig, |rig, i| {
        let n = rig.find(Role::TextInput, "Test color, hex value");
        let item = rig.d.c.w.rows.item[n as usize];
        rig.d.send(lince_wire::UiEvent::Access { item, node: lince_wire::NodeRef(n), action: lince_wire::AccessAction::SetValue(format!("#{:06X}", i * 977).into()) });
    });

    // The palette over 1,000 Records.
    let (mut rig, ws, items) = start();
    ws.open_palette(rig.w(), items.palette);
    rig.pump();
    let rows = (0..1000u64).map(|i| common::row(i + 1, &[("slug", Value::Text(format!("rec{i:04}").into())), ("head", Value::Text(format!("Record {i}").into())), ("quantity", Value::Int(-1))])).collect();
    common::snapshot(&mut rig.d, 0x00C0_0000, 1, rows);
    rig.pump();
    let f = rig.find(Role::TextInput, FIELD_NAME);
    rig.focus(f);
    rig.d.type_keys("@rec0");
    rig.pump();
    measure("one key in the palette (1,000 Records)", &mut rig, |rig, i| {
        if i % 2 == 0 { rig.d.type_keys("1") } else { rig.d.key(keysym::BACKSPACE, lince_wire::Mods(0), None) }
    });
    measure("open the palette", &mut rig, |rig, _| {
        rig.d.key(keysym::ESCAPE, lince_wire::Mods(0), None);
        rig.pump();
        if let Some(ws) = rig.ws.clone() {
            ws.open_palette(rig.w(), items.palette);
        }
    });
    let _ = toolbar::EDIT_OFF;
}
