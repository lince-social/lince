//! Step 6 of `05ah` for the controls: what one change computes is counted and kept under a bound,
//! and does not grow with what else the panel holds.

mod common;

use common::Rig;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::world::{Builder, World};
use lince_controls::{self as controls, SliderDef, look};
use std::rc::Rc;
use std::sync::Arc;

const HOST: u32 = 7;

/// A panel item at (40, 40), 500 × 1,400, whose rows `build` makes.
fn host(rig: &mut Rig, build: impl Fn(&mut World, NodeIdx) + 'static) {
    let b: Builder = Rc::new(move |w: &mut World, _item, root| {
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(10.0)
                .gap(8.0),
            Visual {
                fill: look::PANEL,
                ..Visual::NONE
            },
        );
        build(w, col);
    });
    rig.item(HOST, "Panel", [40.0, 40.0], [500.0, 1400.0], b);
    rig.d.attach();
    rig.pump();
}

fn signals<T: Clone + 'static>(rig: &mut Rig, n: usize, v: T) -> Vec<Signal<T>> {
    let root = rig.w().rt.root();
    (0..n)
        .map(|_| rig.w().within(root, |w| w.signal(v.clone())))
        .collect()
}

/// Computations `act` runs, from rest to rest.
fn cost(rig: &mut Rig, act: impl FnOnce(&mut Rig)) -> u64 {
    rig.pump();
    let r0 = rig.d.c.w.rt.stats.runs;
    act(rig);
    rig.pump();
    rig.d.c.w.rt.stats.runs - r0
}

/// One key step of the first of `n` sliders.
fn slider_step(n: usize) -> u64 {
    let mut rig = Rig::new([1280.0, 1600.0]);
    let vals = signals(&mut rig, n, 50.0f64);
    host(&mut rig, move |w, col| {
        for (i, v) in vals.iter().enumerate() {
            controls::slider(
                w,
                col,
                &format!("Volume {i}"),
                SliderDef::new(0.0, 100.0, 1.0, 0, "%"),
                *v,
            );
        }
    });
    let track = rig.find(Role::Slider, "Volume 0");
    rig.focus(track);
    rig.press(keysym::RIGHT);
    cost(&mut rig, |rig| rig.press(keysym::RIGHT))
}

/// Opening the menu of the first of `n` dropdowns of `choices` choices, and choosing in it.
fn dropdown(n: usize, choices: usize) -> (u64, u64) {
    let mut rig = Rig::new([1280.0, 1600.0]);
    let vals = signals(&mut rig, n, 0usize);
    host(&mut rig, move |w, col| {
        for (i, v) in vals.iter().enumerate() {
            let opts: Vec<Arc<str>> = (0..choices)
                .map(|c| Arc::from(format!("Choice {c}")))
                .collect();
            controls::select(w, col, &format!("Condition {i}"), opts, *v);
        }
    });
    rig.click(Role::ComboBox, "Condition 0");
    rig.click(Role::Button, "Choice 1");
    let open = cost(&mut rig, |rig| rig.click(Role::ComboBox, "Condition 0"));
    let choose = cost(&mut rig, |rig| rig.click(Role::Button, "Choice 2"));
    (open, choose)
}

/// A hex value typed into the first of `n` colour pickers (closed).
fn hex_typed(n: usize) -> u64 {
    let mut rig = Rig::new([1280.0, 1600.0]);
    let vals = signals(&mut rig, n, [18u8, 52, 86, 255]);
    host(&mut rig, move |w, col| {
        for (i, v) in vals.iter().enumerate() {
            controls::colour_picker(w, col, &format!("Fill {i}"), *v, true);
        }
    });
    rig.set_value(Role::TextInput, "Fill 0 color, hex value", "#102030");
    cost(&mut rig, |rig| {
        rig.set_value(Role::TextInput, "Fill 0 color, hex value", "#405060")
    })
}

/// One answer typed into a question form of `n` text fields.
fn form_answer(n: usize) -> u64 {
    let mut rig = Rig::new([1280.0, 1600.0]);
    let props: Vec<String> = (0..n)
        .map(|i| format!(r#""f{i}":{{"type":"string","title":"Field {i}"}}"#))
        .collect();
    let schema = format!(
        r#"{{"type":"object","properties":{{{}}},"required":["f0"]}}"#,
        props.join(",")
    );
    host(&mut rig, move |w, col| {
        controls::question_form(w, col, &schema, None).expect("a valid form");
    });
    rig.set_value(Role::TextInput, "Field 0 (required)", "a");
    cost(&mut rig, |rig| {
        rig.set_value(Role::TextInput, "Field 0 (required)", "ab")
    })
}

#[test]
fn one_change_computes_a_bounded_amount_that_does_not_grow_with_the_panel() {
    let (s1, s24) = (slider_step(1), slider_step(24));
    let ((o12, c12), (o12x8, c12x8), (o120, c120)) =
        (dropdown(1, 12), dropdown(8, 12), dropdown(1, 120));
    let (h1, h8) = (hex_typed(1), hex_typed(8));
    let (form4, form32) = (form_answer(4), form_answer(32));
    eprintln!(
        "slider step {s1} / {s24}; menu open {o12} / {o12x8} / {o120}, choose {c12} / {c12x8} / {c120}; hex {h1} / {h8}; form answer {form4} / {form32}"
    );
    assert_eq!(s1, s24, "a slider step with 23 other sliders");
    assert_eq!((o12, c12), (o12x8, c12x8), "a menu with 7 other dropdowns");
    assert!(
        c120 <= c12,
        "choosing among 120 choices costs no more than among 12: {c120} against {c12}"
    );
    assert_eq!(h1, h8, "a hex value with 7 other pickers");
    assert_eq!(
        form4, form32,
        "an answer with 31 other fields (a form holds 1–32)"
    );
    assert!(s1 <= 4, "a slider step: {s1}");
    assert!(
        o12 <= 2 && c12 <= 4,
        "a menu opened ({o12}), a choice made ({c12})"
    );
    assert!(h1 <= 4, "a hex value: {h1}");
    assert!(form4 <= 1, "a form answer: {form4}");
}
