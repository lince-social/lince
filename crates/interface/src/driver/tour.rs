//! The Laboratory's observation tour (Workspace stage 111, AUTO.T01 to AUTO.T03): an opt-in
//! tour of the Showoff room's subjects over the exploration commands (`crate::tour`).
//!
//! "Start tour" (or "Start tour, reduced motion") starts it at the room; "Advance 0.5 s" moves
//! its clock, so each step is seen; "Take control" interrupts it, cancelling a transition in
//! flight; "Resume tour" is the only way it goes on; "Return to start" goes back to the room and
//! releases its demand. The lines say where it is, what it skipped, its tour-only demand, its
//! camera actions and wake-ups, and that it writes nothing.

use std::cell::RefCell;
use std::rc::Rc;

use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use crate::tour::{Access, Atlas, Tour, showcase_plan, showoff};

/// The button that starts the tour.
pub const START: &str = "Start tour";
/// Seconds one press of "Advance" moves the tour's clock.
const TICK: f64 = 0.5;

/// How the panel shows a status line and the lines under it.
pub type Show = Rc<dyn Fn(&mut World, &str, Vec<String>)>;

struct Session {
    atlas: Atlas,
    tour: Tour,
    cap: u64,
}

impl Session {
    fn lines(&self) -> Vec<String> {
        let a = &self.atlas;
        let names = |ids: &[u64]| -> String {
            if ids.is_empty() {
                return "none".to_string();
            }
            ids.iter()
                .map(|&i| {
                    let why = match a.places.get(i as usize).map(|p| p.access) {
                        _ if a.revoked.contains(&i) => " (revoked)",
                        Some(Access::Private) => " (not granted)",
                        Some(Access::Offline) => " (offline)",
                        _ => "",
                    };
                    format!("{}{why}", a.name(i))
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let (leases, bytes) = self.tour.demand();
        let (issued, cancelled) = self.tour.actions();
        let wake = self.tour.next_wake().map_or_else(
            || "no wake-up".to_string(),
            |s| format!("next wake-up in {s:.2} s"),
        );
        vec![
            format!(
                "Target · {}",
                self.tour.target().map_or("none", |t| a.name(t))
            ),
            format!("Visited · {}", names(self.tour.visited())),
            format!("Skipped · {}", names(self.tour.skipped())),
            format!(
                "Demand · {leases} tour-only leases, {bytes} of {} bytes",
                self.cap
            ),
            format!("Camera actions · {issued} issued, {cancelled} cancelled · {wake}"),
            "Writes · none: no authored transform, possession, model change or solver start"
                .to_string(),
        ]
    }
}

type Shared = Rc<RefCell<Option<Session>>>;

fn shown(w: &mut World, s: &Shared, show: &Show) {
    let out = s
        .borrow()
        .as_ref()
        .map(|s| (s.tour.said(&s.atlas), s.lines()));
    match out {
        Some((status, lines)) => show(w, &status, lines),
        None => show(w, "Start the tour first", Vec::new()),
    }
}

fn start(w: &mut World, s: &Shared, show: &Show, reduced: bool) {
    let atlas = showoff();
    let plan = showcase_plan(reduced);
    let cap = plan.cap;
    match Tour::start(plan, 0, &atlas) {
        Ok(tour) => {
            *s.borrow_mut() = Some(Session { atlas, tour, cap });
            shown(w, s, show);
        }
        Err(why) => show(w, &format!("{START}: {why}"), Vec::new()),
    }
}

/// The tour controls, in a row of their own in `frame`.
pub(super) fn controls(w: &mut World, frame: NodeIdx, show: Show) {
    let session: Shared = Rc::new(RefCell::new(None));
    let row = look::row(w, frame, 6.0);
    for (name, reduced) in [(START, false), ("Start tour, reduced motion", true)] {
        let (s, sh) = (session.clone(), show.clone());
        look::button(w, row, name, move |w| start(w, &s, &sh, reduced));
    }
    let actions: [(&str, fn(&mut Session)); 4] = [
        ("Advance 0.5 s", |s| s.tour.advance(TICK, &s.atlas)),
        ("Take control", |s| s.tour.take_control()),
        ("Resume tour", |s| s.tour.resume(&s.atlas)),
        ("Return to start", |s| {
            let _ = s.tour.return_to_start(&s.atlas);
        }),
    ];
    for (name, action) in actions {
        let (s, sh) = (session.clone(), show.clone());
        look::button(w, row, name, move |w| {
            if let Some(open) = s.borrow_mut().as_mut() {
                action(open);
            }
            shown(w, &s, &sh);
        });
    }
}
