//! The "Area influence" section of the edit panel's Workspaces tab: Workspace stage 021's exhibit
//! in the Laboratory's Showoff workspace (and every other workspace).
//!
//! The Area's own controls are its Areas tab's: "Selected objects" (add the selected objects to
//! the Area, make them immune to it, give them back to its filter) and "Target follows" (nothing,
//! the cursor, the camera, the selected object) with the target's handle, coordinates and offset.
//! This section measures what they do on the physics world itself (`lince_dynamics::World`, the
//! one the physics thread steps), with the Showoff's pebble size and the simple attraction law:
//!
//! - "Compare an immune object": two otherwise identical objects inside an Area, both with a
//!   Record its filter allows, one immune to it. The target is set near the top, then moved to the
//!   bottom; each time the world comes to rest the report gives where the eligible object rests,
//!   how far from the target, and how far the immune one moved, and the crossings the move made.
//! - "Leave the Area idle": the same world at rest, stepped 240 more times (two seconds): the
//!   crossings reported, the bodies moved, and whether it is still at rest.
//!
//! Each step runs at once and its report replaces the status. The section is hosted by the edit
//! panel through `lince_component_hosts::AreaInfluencePage`.

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use lince_dynamics::{
    AreaSpec, BodySpec, DynEvent, Force, ForceKind, ForceLaw, Outbox, RecordSet, Row, WorldCmd,
    WorldSettings,
};
use std::rc::Rc;
use std::sync::Arc;

pub const HEADING: &str = "Area influence";
pub const CLOSE: &str = "Close area influence";
pub const STATUS: &str = "Area influence status";
pub const COMPARE: &str = "Compare an immune object";
pub const IDLE: &str = "Leave the Area idle";
/// The first words of each step's report.
pub const COMPARED: &str = "Compared an immune object";
pub const IDLED: &str = "Left the Area idle";
const ABOUT: &str = "An Area's influence on chosen objects, measured on the physics world: two otherwise identical objects, one immune, while the target moves; then the Area at rest. Choose an Area's members, immune objects and what its target follows in the Areas tab.";
const READY: &str = "Compare an immune object to measure it.";

/// The two objects: rows, where they start (mirrored about the Area's centre), their Records.
const ELIGIBLE: Row = 1;
const IMMUNE: Row = 2;
const START: [[f64; 2]; 2] = [[-180.0, 100.0], [180.0, 100.0]];
/// A Showoff pebble's box.
const PEBBLE: [f64; 2] = [144.0, 96.0];
/// The target near the Area's top edge, then near its bottom edge (offsets from its centre).
const TARGETS: [[f64; 2]; 2] = [[0.0, -150.0], [0.0, 150.0]];
/// The pull. Near its target the simple law pulls by strength × d ÷ R (R = 400, half the Area's
/// side) against the canvas's damping of 4 per second, so a body creeps at about
/// strength ÷ 1600 × d units per second and falls asleep once that is under the sleep speed (2
/// units per second): at strength 500 that is within about 6.4 units of the target. The old
/// playground's 180 in this larger Area would let it fall asleep about 18 units short.
const STRENGTH: f64 = 500.0;
/// At most this many steps to come to rest (100 s).
const MAX_STEPS: usize = 12_000;
/// Steps of the idle check (2 s).
const IDLE_STEPS: usize = 240;

/// What the section keeps across its builds.
struct Kept {
    status: Signal<Arc<str>>,
    shown: Signal<bool>,
}

/// Installs the section's builder for the edit panel's Workspaces tab.
pub fn install(w: &mut World) {
    let root = w.rt.root();
    let (status, shown) = w.within(root, |w| {
        (w.signal(Arc::<str>::from(READY)), w.signal(false))
    });
    let kept = Rc::new(Kept { status, shown });
    w.set_ext(Rc::new(lince_component_hosts::AreaInfluencePage(Rc::new(
        move |w: &mut World, parent: NodeIdx| section(w, parent, &kept),
    ))));
}

/// Collapsed, one button; open, the steps and the status.
fn section(w: &mut World, parent: NodeIdx, kept: &Rc<Kept>) {
    let holder = look::column(w, parent, 6.0);
    let kept = kept.clone();
    w.effect(move |w| {
        let shown = kept.shown;
        if !w.get(shown) {
            w.untrack(|w| {
                look::button(w, holder, HEADING, move |w| w.set(shown, true));
            });
            return;
        }
        let k = kept.clone();
        w.untrack(|w| draw(w, holder, &k));
    });
}

fn draw(w: &mut World, holder: NodeIdx, kept: &Rc<Kept>) {
    let (shown, status) = (kept.shown, kept.status);
    look::heading(w, holder, HEADING);
    look::button(w, holder, CLOSE, move |w| w.set(shown, false));
    look::paragraph(w, holder, SMALL, MUTED, ABOUT);
    look::button(w, holder, COMPARE, move |w| {
        w.set(status, Arc::from(compare().as_str()));
    });
    look::button(w, holder, IDLE, move |w| {
        w.set(status, Arc::from(idle().as_str()));
    });
    look::status(w, holder, STATUS, move |w| w.get(status));
}

/// The Area: 800 × 800 at the origin, attracting the Records 7 and 8 toward `target` by the simple
/// law, row [`IMMUNE`] immune to it.
fn area(target: [f64; 2]) -> AreaSpec {
    let mut a = AreaSpec::rect([0.0, 0.0], [400.0, 400.0]);
    a.forces.push(Force {
        kind: ForceKind::Attract,
        law: ForceLaw::Simple,
        strength: STRENGTH,
        target: Some(target),
    });
    a.selector = Some(Arc::new(RecordSet::from_query_order([7, 8])));
    a.immune = Arc::from(vec![IMMUNE]);
    a
}

/// The world with the Area aimed at the first target and both objects in it.
fn twins() -> lince_dynamics::World {
    let mut w = lince_dynamics::World::new(1, WorldSettings::default());
    let mut out = Outbox::default();
    w.apply(
        WorldCmd::SetArea {
            area: 1,
            spec: Box::new(area(TARGETS[0])),
        },
        &mut out,
    );
    for (row, at, record) in [(ELIGIBLE, START[0], 7), (IMMUNE, START[1], 8)] {
        let mut spec = BodySpec::card(at[0], at[1], PEBBLE[0], PEBBLE[1]);
        spec.record = Some(record);
        w.apply(WorldCmd::AddBody { row, spec }, &mut out);
    }
    w
}

/// Steps until the world rests (at most [`MAX_STEPS`]); the crossings reported on the way.
fn settle(w: &mut lince_dynamics::World) -> usize {
    let mut out = Outbox::default();
    let mut crossings = 0;
    for _ in 0..MAX_STEPS {
        if w.at_rest() {
            break;
        }
        w.step(&mut out);
        crossings += out
            .stage
            .iter()
            .filter(|e| matches!(e, DynEvent::Area(_)))
            .count();
        out.clear();
    }
    crossings
}

fn at(w: &lince_dynamics::World, row: Row) -> [f64; 2] {
    w.pose(row).map_or([f64::NAN; 2], |p| [p.pos[0], p.pos[1]])
}

fn apart(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// One rest of the comparison in words.
fn rest(w: &lince_dynamics::World, target: [f64; 2]) -> String {
    let e = at(w, ELIGIBLE);
    format!(
        "target ({:.0}, {:.0}): the eligible object rests at ({:.1}, {:.1}), {:.1} from it; the immune one moved {:.2}",
        target[0],
        target[1],
        e[0],
        e[1],
        apart(e, target),
        apart(at(w, IMMUNE), START[1])
    )
}

/// "Compare an immune object".
pub fn compare() -> String {
    let mut w = twins();
    let first_crossings = settle(&mut w);
    let first = rest(&w, TARGETS[0]);
    let mut out = Outbox::default();
    w.apply(
        WorldCmd::SetArea {
            area: 1,
            spec: Box::new(area(TARGETS[1])),
        },
        &mut out,
    );
    let moved_crossings = settle(&mut w);
    let second = rest(&w, TARGETS[1]);
    format!(
        "{COMPARED}: {first}. The target moved, the region did not: {second}. Crossings: {first_crossings} while settling, {moved_crossings} after the target moved."
    )
}

/// "Leave the Area idle".
pub fn idle() -> String {
    let mut w = twins();
    settle(&mut w);
    let rested = w.at_rest();
    let before = [at(&w, ELIGIBLE), at(&w, IMMUNE)];
    let mut out = Outbox::default();
    let mut crossings = 0;
    for _ in 0..IDLE_STEPS {
        w.step(&mut out);
        crossings += out
            .stage
            .iter()
            .filter(|e| matches!(e, DynEvent::Area(_)))
            .count();
        out.clear();
    }
    let after = [at(&w, ELIGIBLE), at(&w, IMMUNE)];
    let moved = before
        .iter()
        .zip(after.iter())
        .filter(|(b, a)| apart(**b, **a) > 1e-9)
        .count();
    format!(
        "{IDLED}: {} before; {IDLE_STEPS} more steps: {crossings} crossings, {moved} bodies moved, {}.",
        if rested { "at rest" } else { "not at rest" },
        if w.at_rest() {
            "still at rest"
        } else {
            "no longer at rest"
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Completion check 1, as the section shows it: only the eligible object follows the target,
    /// and moving the target crosses no boundary.
    #[test]
    fn the_comparison_shows_only_the_eligible_object_following() {
        let mut w = twins();
        settle(&mut w);
        assert!(apart(at(&w, ELIGIBLE), TARGETS[0]) < 10.0);
        assert!(apart(at(&w, IMMUNE), START[1]) < 1e-6);
        let mut out = Outbox::default();
        w.apply(
            WorldCmd::SetArea {
                area: 1,
                spec: Box::new(area(TARGETS[1])),
            },
            &mut out,
        );
        assert_eq!(settle(&mut w), 0, "the region did not move");
        assert!(apart(at(&w, ELIGIBLE), TARGETS[1]) < 10.0);
        assert!(apart(at(&w, IMMUNE), START[1]) < 1e-6);
        assert!(compare().starts_with(COMPARED));
    }

    /// Completion check 2, as the section shows it: at rest, the idle Area moves nothing.
    #[test]
    fn the_idle_check_reports_no_work() {
        let report = idle();
        assert!(report.starts_with(IDLED), "{report}");
        assert!(
            report.contains("0 crossings, 0 bodies moved, still at rest"),
            "{report}"
        );
    }
}
