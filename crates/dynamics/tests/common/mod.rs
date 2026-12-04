//! Helpers shared by the integration tests.
#![allow(dead_code, reason = "each test file uses a different subset")]

use lince_dynamics::{
    AreaSpec, BodySpec, DynContentEvent, DynEvent, Outbox, Pose, Row, World, WorldCmd,
    WorldSettings,
};

pub fn world() -> World {
    World::new(1, WorldSettings::default())
}

pub fn card(w: &mut World, row: Row, x: f64, y: f64) {
    add(w, row, BodySpec::card(x, y, 280.0, 112.0));
}

pub fn add(w: &mut World, row: Row, spec: BodySpec) {
    let mut out = Outbox::default();
    w.apply(WorldCmd::AddBody { row, spec }, &mut out);
}

pub fn area(w: &mut World, id: u32, spec: AreaSpec) {
    let mut out = Outbox::default();
    w.apply(
        WorldCmd::SetArea {
            area: id,
            spec: Box::new(spec),
        },
        &mut out,
    );
}

pub fn apply(w: &mut World, cmd: WorldCmd) -> Outbox {
    let mut out = Outbox::default();
    w.apply(cmd, &mut out);
    out
}

/// Steps `n` times, gathering the events.
pub fn steps(w: &mut World, n: usize) -> Outbox {
    let mut out = Outbox::default();
    for _ in 0..n {
        w.step(&mut out);
    }
    out
}

/// Steps until the world rests, at most `max` steps. Returns the steps taken.
pub fn settle(w: &mut World, max: usize, out: &mut Outbox) -> usize {
    for i in 0..max {
        if w.at_rest() {
            return i;
        }
        w.step(out);
    }
    max
}

pub fn pos(w: &World, row: Row) -> [f64; 3] {
    w.pose(row).expect("body").pos
}

pub fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

pub fn hold(w: &mut World, row: Row, x: f64, y: f64) -> Outbox {
    apply(
        w,
        WorldCmd::Hold {
            row,
            target: Pose::flat(x, y),
        },
    )
}

pub fn area_changes(out: &Outbox) -> Vec<&lince_dynamics::AreaChange> {
    out.stage
        .iter()
        .filter_map(|e| {
            if let DynEvent::Area(c) = e {
                Some(c)
            } else {
                None
            }
        })
        .collect()
}

pub fn writes(out: &Outbox) -> Vec<&lince_dynamics::Change> {
    out.content
        .iter()
        .filter_map(|e| {
            if let DynContentEvent::Write { change, .. } = e {
                Some(change)
            } else {
                None
            }
        })
        .collect()
}

/// Do two cards' boxes (half-sizes `h`) overlap by more than `slop`?
pub fn overlap(a: [f64; 3], b: [f64; 3], ha: [f64; 2], hb: [f64; 2], slop: f64) -> bool {
    (a[0] - b[0]).abs() < ha[0] + hb[0] - slop && (a[1] - b[1]).abs() < ha[1] + hb[1] - slop
}
