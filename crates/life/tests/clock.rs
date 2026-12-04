//! The shared second (DECISIONS LF-3): armed only while a built readout reads it, one label
//! re-run per tick, nothing at all once nothing shows the time.

mod common;

use common::{pass, setup};
use lince_content::rows::{NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Visual};
use lince_content::vocab::Lod;
use lince_content::world::World;
use std::rc::Rc;

fn readout(
    d: &mut lince_content::harness::StageDouble,
    life: &lince_life::Life,
) -> lince_content::rows::NodeIdx {
    let clock = life.clock();
    d.w().add_item(
        1,
        "Clock",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(root, NodeKind::Box, LayoutStyle::column(), Visual::NONE);
            let c = clock.clone();
            let l = w.bound_label(
                col,
                LayoutStyle::default(),
                lince_controls::look::text(14.0, 0xFF00_0000),
                move |w| {
                    let s = c.second(w);
                    format!("{:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60).into()
                },
            );
            w.semantics(
                l,
                Semantics {
                    role: Role::Label,
                    name: Some("time".into()),
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [200.0, 60.0], Lod::Live);
    d.pump();
    d.attach();
    d.find(Role::Label, "time").expect("the readout")
}

#[test]
fn a_shown_readout_ticks_once_a_second_and_a_gone_one_stops_the_clock() {
    let (mut d, life, clock) = setup();
    assert!(!life.clock().armed(), "nothing reads the second: no timer");
    let l = readout(&mut d, &life);
    assert_eq!(d.c.w.text_of(l).as_deref(), Some("10:00:00"));
    assert!(life.clock().armed(), "a built readout arms the clock");
    let r0 = d.c.w.rt.stats.runs;
    pass(&mut d, &clock, 1000);
    assert_eq!(d.c.w.text_of(l).as_deref(), Some("10:00:01"));
    assert!(
        d.c.w.rt.stats.runs - r0 <= 2,
        "one tick re-runs the readout only: {}",
        d.c.w.rt.stats.runs - r0
    );
    pass(&mut d, &clock, 1000);
    assert_eq!(d.c.w.text_of(l).as_deref(), Some("10:00:02"));
    assert_eq!(life.clock().ticks(), 2);
    d.w().remove_item(1);
    d.pump();
    pass(&mut d, &clock, 1000);
    assert!(!life.clock().armed(), "no reader, no timer");
    let ticks = life.clock().ticks();
    pass(&mut d, &clock, 5000);
    assert_eq!(
        life.clock().ticks(),
        ticks,
        "nothing runs while nothing shows the time"
    );
}

#[test]
fn a_readout_built_after_idle_shows_the_fresh_second() {
    let (mut d, life, clock) = setup();
    clock.advance(3_600_000 + 500);
    let l = readout(&mut d, &life);
    assert_eq!(
        d.c.w.text_of(l).as_deref(),
        Some("11:00:00"),
        "the second read at build is the clock's, not a stale one"
    );
    pass(&mut d, &clock, 500);
    assert_eq!(
        d.c.w.text_of(l).as_deref(),
        Some("11:00:01"),
        "the tick lands on the next whole second"
    );
}
