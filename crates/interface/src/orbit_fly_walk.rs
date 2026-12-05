//! The "Orbit, Fly and Walk" section of the edit panel's Workspaces tab: Workspace stage 023's
//! exhibit in the Laboratory's Showoff workspace (and every other workspace).
//!
//! The room is `lince_stage::stage::spatial::navigate::room`: two rooms on one floor joined by a
//! doorway, an item standing in the first. One camera is driven by the Stage's native
//! controllers (`navigate::Navigator`), switched explicitly: "Orbit the item" turns it 0.6 rad
//! round the selected item; "Fly to the doorway" flies it there with the spatial view's flight;
//! "Walk through the doorway" stands it on the room's support (stage 032a's distance field) and
//! walks it into the second room; "Switch back to Orbit" and "Return to the previous viewpoint"
//! switch back. "Lose focus while walking", "Remove the walking support" and "Restore the walking
//! support" exercise focus loss and absent support.
//!
//! Beside the room a Dynamics world holds the room's walls as static colliders and a pile of
//! three cards asleep by the doorway. It steps at 120 Hz under every navigation frame (60 Hz); the
//! "Dynamics census" line counts its active bodies and solver islands, and after a walk says
//! whether either changed on any frame (the walker is query-only, D05.6).
//!
//! Each step runs in a thread of its own on simulated frames; its report replaces the status.
//! Nothing is saved.
//!
//! The section is hosted by the edit panel through `lince_component_hosts::OrbitFlyWalkPage`.

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use lince_dynamics::{
    BodyKind, BodySpec, Outbox, Pose, Row, StaticShape, World as Physics, WorldCmd, WorldSettings,
};
use lince_stage::input::camera3d::CameraInput;
use lince_stage::stage::spatial::navigate::{Mode, Navigator, Room, Support, room};
use lince_wire::screen::command;
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Vec3};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub const HEADING: &str = "Orbit, Fly and Walk";
pub const CLOSE: &str = "Close Orbit, Fly and Walk";
pub const STATUS: &str = "Navigation status";
pub const READOUT: &str = "Navigation readout";
pub const CENSUS: &str = "Dynamics census";
pub const OPEN: &str = "Open the doorway room";
pub const ORBIT: &str = "Orbit the item";
pub const FLY: &str = "Fly to the doorway";
pub const WALK: &str = "Walk through the doorway";
pub const AGAIN: &str = "Switch back to Orbit";
pub const PREVIOUS: &str = "Return to the previous viewpoint";
pub const FOCUS: &str = "Lose focus while walking";
pub const REMOVE: &str = "Remove the walking support";
pub const RESTORE: &str = "Restore the walking support";
const ABOUT: &str = "One camera in a standalone room, switched explicitly between Orbit, Fly and Walk: the room declares its support, horizon and input settings, every switch keeps the selected item, Walk stands a query-only capsule on the room's support and refuses or pauses without it, and the Dynamics world beside it wakes nothing.";
const READY: &str = "Open the doorway room to start.";
const READOUT_READY: &str = "Mode: no room open yet.";
const CENSUS_READY: &str = "Dynamics: no room open yet.";
const BUSY: &str = "Still running: wait for this step to finish.";
const NO_THREAD: &str = "The step could not start.";
const WORKING: &str = "Working…";

/// One navigation frame at 60 Hz, ns.
const FRAME_NS: u64 = 16_666_667;
/// Physics ticks per navigation frame (120 Hz under 60 Hz).
const TICKS_PER_FRAME: usize = 2;
/// The default look rate, radians per logical px.
const LOOK: f32 = 0.005;
/// Orbit: radians a frame, and frames.
const ORBIT_STEP: f32 = -0.05;
const ORBIT_FRAMES: usize = 12;
/// The most frames a flight or a walk takes.
const MOST_FRAMES: usize = 600;
/// Frames held without the focus.
const UNFOCUSED_FRAMES: usize = 30;
/// The pile's cards (rows, centres in units) and their size; the held card of the twin test.
const PILE: [(Row, [f64; 3]); 3] = [
    (1, [-150.0, -60.0, 8.0]),
    (2, [-150.0, -60.0, 24.0]),
    (3, [-150.0, -60.0, 40.0]),
];
const CARD: [f64; 2] = [100.0, 60.0];
const HELD: Row = 4;
const HELD_CENTRE: [f64; 2] = [-250.0, -450.0];
/// Ticks the pile has to come to rest when the room opens.
const SETTLE_TICKS: usize = 2_400;

fn bit(cmd: u32) -> u16 {
    command::camera_bit(cmd).unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Open,
    Orbit,
    Fly,
    Walk,
    Again,
    Previous,
    Focus,
    Remove,
    Restore,
}

/// The Dynamics world beside the room: its boxes as static colliders and the pile at rest; with
/// `moving`, a fourth card held on a circle far from the walk.
fn physics(moving: bool) -> Physics {
    let mut w = Physics::new(
        1,
        WorldSettings {
            spatial: true,
            gravity: [0.0, 0.0, -9_810.0],
            damping: 0.5,
            ..WorldSettings::default()
        },
    );
    let mut out = Outbox::default();
    for (id, (c, h)) in (1u64..).zip(room::BOXES) {
        let centre = room::units(c);
        w.apply(
            WorldCmd::SetStatic {
                id,
                shape: Some(Arc::new(StaticShape::Box {
                    centre: [centre.x, centre.y, centre.z],
                    rot: Pose::IDENTITY_ROT,
                    half: h.map(|v| v * 100.0),
                })),
            },
            &mut out,
        );
    }
    for (row, pos) in PILE {
        w.apply(
            WorldCmd::AddBody {
                row,
                spec: card(pos),
            },
            &mut out,
        );
    }
    for _ in 0..SETTLE_TICKS {
        if w.at_rest() {
            break;
        }
        w.step(&mut out);
        out.clear();
    }
    if moving {
        w.apply(
            WorldCmd::AddBody {
                row: HELD,
                spec: card(circle(0)),
            },
            &mut out,
        );
    }
    w
}

fn card(pos: [f64; 3]) -> BodySpec {
    BodySpec {
        pose: Pose {
            pos,
            rot: Pose::IDENTITY_ROT,
            scale: 1.0,
        },
        size: CARD,
        kind: BodyKind::Dynamic,
        group: None,
        record: None,
        source: None,
        flags: 0,
    }
}

/// Where the held card is at tick `k`: once round a 50-unit circle in about 6 s.
fn circle(k: u64) -> [f64; 3] {
    let a = k as f64 / 120.0;
    [
        HELD_CENTRE[0] + 50.0 * a.cos(),
        HELD_CENTRE[1] + 50.0 * a.sin(),
        8.0,
    ]
}

/// One physics tick (with `moving`, the held card follows its circle).
fn tick(w: &mut Physics, ticks: &mut u64, moving: bool) {
    let mut out = Outbox::default();
    *ticks = ticks.saturating_add(1);
    if moving {
        w.apply(
            WorldCmd::Hold {
                row: HELD,
                target: Pose {
                    pos: circle(*ticks),
                    rot: Pose::IDENTITY_ROT,
                    scale: 1.0,
                },
            },
            &mut out,
        );
    }
    w.step(&mut out);
}

/// Active bodies and solver islands.
fn census(w: &Physics) -> (usize, Option<usize>) {
    (w.active_bodies(), w.active_islands())
}

fn islands_text(i: Option<usize>) -> String {
    i.map_or_else(|| "not kept".to_owned(), |n| n.to_string())
}

/// A camera at `pos` looking at `at`.
fn looking_at(pos: DVec3, at: DVec3) -> Camera {
    let (yaw, pitch) = heading(pos, at);
    Camera::from_yaw_pitch(pos, yaw, pitch, 1.0, 0.5, 1.5)
}

/// The heading and elevation from `pos` towards `at`.
fn heading(pos: DVec3, at: DVec3) -> (f32, f32) {
    let d = at - pos;
    let flat = (d.x * d.x + d.y * d.y).sqrt();
    (d.x.atan2(-d.y) as f32, d.z.atan2(flat) as f32)
}

/// A camera's heading and elevation.
fn yaw_pitch(c: &Camera) -> (f32, f32) {
    let (r, f) = (c.right(), c.forward());
    (r.y.atan2(r.x), f.z.clamp(-1.0, 1.0).asin())
}

/// `a` − `b` within ±π.
fn turn(a: f32, b: f32) -> f32 {
    (a - b + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

fn flat_distance(a: DVec3, b: DVec3) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

fn metres(p: DVec3) -> String {
    format!("{:.2}, {:.2}, {:.2}", p.x / 100.0, p.y / 100.0, p.z / 100.0)
}

fn feet_text(f: Vec3) -> String {
    format!("{:.2}, {:.2}, {:.2}", f.x, f.y, f.z)
}

/// The room, its camera and the Dynamics world beside it.
pub(crate) struct Exhibit {
    room: Room,
    /// The support while it is removed.
    stash: Option<Support>,
    nav: Navigator,
    physics: Physics,
    /// The navigation clock, ns, and the physics ticks.
    t: u64,
    ticks: u64,
    /// The Dynamics world has the held card (the twin test's).
    moving: bool,
    census: String,
}

impl Exhibit {
    pub(crate) fn open() -> Exhibit {
        let room = room::doorway_room(true);
        let item = room::item();
        let mut nav = Navigator::new(looking_at(room::START, item.at));
        nav.select(Some(item));
        let physics = physics(false);
        let (a, i) = census(&physics);
        Exhibit {
            room,
            stash: None,
            nav,
            physics,
            t: 0,
            ticks: 0,
            moving: false,
            census: format!(
                "Active Dynamics bodies {a} · solver islands {}",
                islands_text(i)
            ),
        }
    }

    /// One navigation frame and the physics ticks under it.
    fn frame(&mut self, held: u16, look: [f32; 2]) -> bool {
        self.t = self.t.saturating_add(FRAME_NS);
        let input = CameraInput {
            held,
            look,
            wheel: 0.0,
            since: self.t.saturating_sub(FRAME_NS),
        };
        let moved = self.nav.frame(&self.room, &input, self.t, 1.0);
        for _ in 0..TICKS_PER_FRAME {
            tick(&mut self.physics, &mut self.ticks, self.moving);
        }
        moved
    }

    /// One frame of look turning the camera towards `at`, level.
    fn face(&mut self, at: DVec3) {
        let c = self.nav.camera();
        let (yaw, _) = heading(c.pos, at);
        let (yaw0, pitch0) = yaw_pitch(&c);
        self.frame(0, [turn(yaw, yaw0) / LOOK, pitch0 / LOOK]);
    }

    fn subject_name(&self) -> String {
        self.nav
            .subject()
            .map_or_else(|| "nothing".to_owned(), |s| format!("Item {}", s.id))
    }

    /// What the readout says: the mode, the subject, the camera and the feet.
    pub(crate) fn readout(&self) -> String {
        let mut s = format!(
            "Mode {} · subject {} · camera {} m",
            self.nav.mode().name(),
            self.subject_name(),
            metres(self.nav.camera().pos)
        );
        if let Some(f) = self.nav.feet() {
            s.push_str(&format!(" · feet {} m", feet_text(f)));
        }
        if self.room.support.is_none() {
            s.push_str(" · no walking support");
        }
        s
    }

    pub(crate) fn census(&self) -> &str {
        &self.census
    }

    fn opened(&self) -> String {
        format!(
            "Opened the doorway room: Fly, {} selected, {} static boxes, support of {} triangles.",
            self.subject_name(),
            self.room.colliders.boxes.len(),
            self.room
                .support
                .as_ref()
                .map_or(0, |s| s.products.triangle_count())
        )
    }

    pub(crate) fn orbit(&mut self) -> String {
        if let Err(r) = self.nav.switch(&self.room, Mode::Orbit) {
            return format!("Orbit refused: {}", r.reason());
        }
        let Some(at) = self.nav.subject().map(|s| s.at) else {
            return "Orbit has no subject.".to_owned();
        };
        let before = (self.nav.camera().pos - at).length();
        for _ in 0..ORBIT_FRAMES {
            self.frame(0, [ORBIT_STEP / LOOK, 0.0]);
        }
        let after = (self.nav.camera().pos - at).length();
        format!(
            "Orbited {} by {:.1} rad: {:.2} m from it before, {:.2} m after.",
            self.subject_name(),
            (ORBIT_STEP * ORBIT_FRAMES as f32).abs(),
            before / 100.0,
            after / 100.0
        )
    }

    pub(crate) fn fly(&mut self) -> String {
        if let Err(r) = self.nav.switch(&self.room, Mode::Fly) {
            return format!("Fly refused: {}", r.reason());
        }
        self.face(room::DOOR_FRONT);
        let forward = bit(command::CAMERA_FORWARD);
        let mut frames = 0usize;
        while flat_distance(self.nav.camera().pos, room::DOOR_FRONT) > 8.0 {
            if frames >= MOST_FRAMES || !self.frame(forward, [0.0; 2]) {
                return format!(
                    "Fly stopped short of the doorway at {} m.",
                    metres(self.nav.camera().pos)
                );
            }
            frames += 1;
        }
        format!(
            "Flew to the doorway in {frames} frames: camera at {} m.",
            metres(self.nav.camera().pos)
        )
    }

    pub(crate) fn walk(&mut self) -> String {
        if let Err(r) = self.nav.switch(&self.room, Mode::Walk) {
            return format!("Walk refused: {}", r.reason());
        }
        let eye = self.nav.camera().pos.z;
        self.face(DVec3::new(0.0, 400.0, eye));
        let forward = bit(command::CAMERA_FORWARD);
        let start = census(&self.physics);
        let mut changed = 0usize;
        let mut frames = 0usize;
        let mut lowest = f32::INFINITY;
        let mut through = false;
        while frames < MOST_FRAMES {
            self.frame(forward, [0.0; 2]);
            frames += 1;
            if census(&self.physics) != start {
                changed += 1;
            }
            let Some(f) = self.nav.feet() else { break };
            lowest = lowest.min(f.z);
            if f.y >= room::INSIDE_Y {
                through = true;
                break;
            }
            if self.nav.status().is_some() {
                break;
            }
        }
        let (a, i) = start;
        self.census = if changed == 0 {
            format!(
                "Dynamics while walking: unchanged on all {frames} frames · active bodies {a} · solver islands {}",
                islands_text(i)
            )
        } else {
            let (a1, i1) = census(&self.physics);
            format!(
                "Dynamics while walking: changed on {changed} of {frames} frames · active bodies {a} → {a1} · solver islands {} → {}",
                islands_text(i),
                islands_text(i1)
            )
        };
        let feet = self.nav.feet().map_or_else(String::new, feet_text);
        if through {
            format!(
                "Walked through the doorway in {frames} frames: feet at {feet} m, the lowest {lowest:.3} m."
            )
        } else {
            format!(
                "Walk stopped at {feet} m: {}",
                self.nav.status().unwrap_or("out of frames")
            )
        }
    }

    pub(crate) fn again(&mut self) -> String {
        match self.nav.switch(&self.room, Mode::Orbit) {
            Ok(()) => format!(
                "Switched back to Orbit about {}: the pose and the selection kept.",
                self.subject_name()
            ),
            Err(r) => format!("Orbit refused: {}", r.reason()),
        }
    }

    pub(crate) fn previous(&mut self) -> String {
        match self.nav.back(&self.room) {
            Ok(()) => format!(
                "Returned to the previous viewpoint: {} at {} m.",
                self.nav.mode().name(),
                metres(self.nav.camera().pos)
            ),
            Err(r) => format!("No return: {}", r.reason()),
        }
    }

    pub(crate) fn lose_focus(&mut self) -> String {
        let forward = bit(command::CAMERA_FORWARD);
        let before = self.nav.camera();
        self.nav.set_focus(false);
        let mut moved = 0usize;
        for _ in 0..UNFOCUSED_FRAMES {
            if self.frame(forward, [20.0, 0.0]) {
                moved += 1;
            }
        }
        let held = self.nav.camera() == before;
        self.nav.set_focus(true);
        let again = self.frame(forward, [0.0; 2]);
        format!(
            "Focus lost and regained: {} of {UNFOCUSED_FRAMES} frames moved without it ({}); then {} went on{} with {} selected.",
            moved,
            if held { "the pose held" } else { "the pose changed" },
            self.nav.mode().name(),
            if again { " moving" } else { "" },
            self.subject_name()
        )
    }

    pub(crate) fn remove_support(&mut self) -> String {
        if let Some(s) = self.room.support.take() {
            self.stash = Some(s);
        }
        let mut text = String::from("Removed the walking support.");
        if self.nav.mode() == Mode::Walk {
            let before = self.nav.camera();
            let forward = bit(command::CAMERA_FORWARD);
            for _ in 0..10 {
                self.frame(forward, [0.0; 2]);
            }
            text.push_str(&format!(
                " Walking: {} ({}).",
                self.nav.status().unwrap_or("not paused"),
                if self.nav.camera() == before {
                    "the camera stayed"
                } else {
                    "the camera moved"
                }
            ));
            if self.nav.switch(&self.room, Mode::Fly).is_ok() {
                text.push_str(" Switched to Fly.");
            }
        }
        match self.nav.switch(&self.room, Mode::Walk) {
            Ok(()) => text.push_str(" Walk started anyway."),
            Err(r) => text.push_str(&format!(" Walk refused: {}", r.reason())),
        }
        text
    }

    pub(crate) fn restore_support(&mut self) -> String {
        if let Some(s) = self.stash.take() {
            self.room.support = Some(s);
        }
        match self.nav.switch(&self.room, Mode::Walk) {
            Ok(()) => format!(
                "Restored the walking support: Walk starts again, feet at {} m.",
                self.nav.feet().map_or_else(String::new, feet_text)
            ),
            Err(r) => format!(
                "Restored the walking support; Walk refused: {}",
                r.reason()
            ),
        }
    }
}

/// What the section keeps across its builds.
struct Kept {
    status: Signal<Arc<str>>,
    readout: Signal<Arc<str>>,
    census: Signal<Arc<str>>,
    shown: Signal<bool>,
    exhibit: Arc<Mutex<Option<Exhibit>>>,
    busy: Arc<AtomicBool>,
}

/// Installs the section's builder for the edit panel's Workspaces tab.
pub fn install(w: &mut World) {
    let root = w.rt.root();
    let (status, readout, census, shown) = w.within(root, |w| {
        (
            w.signal(Arc::<str>::from(READY)),
            w.signal(Arc::<str>::from(READOUT_READY)),
            w.signal(Arc::<str>::from(CENSUS_READY)),
            w.signal(false),
        )
    });
    let kept = Rc::new(Kept {
        status,
        readout,
        census,
        shown,
        exhibit: Arc::new(Mutex::new(None)),
        busy: Arc::new(AtomicBool::new(false)),
    });
    w.set_ext(Rc::new(lince_component_hosts::OrbitFlyWalkPage(Rc::new(
        move |w: &mut World, parent: NodeIdx| section(w, parent, &kept),
    ))));
}

/// Collapsed, one button; open, the steps and the three lines.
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
    let shown = kept.shown;
    look::heading(w, holder, HEADING);
    look::button(w, holder, CLOSE, move |w| w.set(shown, false));
    look::paragraph(w, holder, SMALL, MUTED, ABOUT);
    for (name, step) in [
        (OPEN, Step::Open),
        (ORBIT, Step::Orbit),
        (FLY, Step::Fly),
        (WALK, Step::Walk),
        (AGAIN, Step::Again),
        (PREVIOUS, Step::Previous),
        (FOCUS, Step::Focus),
        (REMOVE, Step::Remove),
        (RESTORE, Step::Restore),
    ] {
        let k = kept.clone();
        look::button(w, holder, name, move |w| run(w, &k, step));
    }
    let readout = kept.readout;
    look::status(w, holder, READOUT, move |w| w.get(readout));
    let census = kept.census;
    look::status(w, holder, CENSUS, move |w| w.get(census));
    let status = kept.status;
    look::status(w, holder, STATUS, move |w| w.get(status));
}

/// Starts a step in a thread of its own; its report, the readout and the census come back.
fn run(w: &mut World, kept: &Kept, step: Step) {
    if kept.busy.swap(true, Ordering::AcqRel) {
        w.set(kept.status, Arc::from(BUSY));
        return;
    }
    w.set(kept.status, Arc::from(WORKING));
    let (poster, exhibit, busy, status, readout, census) = (
        w.poster(),
        kept.exhibit.clone(),
        kept.busy.clone(),
        kept.status,
        kept.readout,
        kept.census,
    );
    let started = std::thread::Builder::new()
        .name("lince-orbit-fly-walk".into())
        .spawn(move || {
            let (text, line, count) = perform(&exhibit, step);
            busy.store(false, Ordering::Release);
            poster.post(move |w: &mut World| {
                w.set(readout, Arc::from(line.as_str()));
                w.set(census, Arc::from(count.as_str()));
                w.set(status, Arc::from(text.as_str()));
            });
        });
    if started.is_err() {
        kept.busy.store(false, Ordering::Release);
        w.set(kept.status, Arc::from(NO_THREAD));
    }
}

/// Runs a step and says what it did, with the readout and the census after it.
fn perform(exhibit: &Mutex<Option<Exhibit>>, step: Step) -> (String, String, String) {
    let mut guard = exhibit.lock().unwrap_or_else(PoisonError::into_inner);
    if step == Step::Open {
        *guard = None;
    }
    let e = guard.get_or_insert_with(Exhibit::open);
    let text = match step {
        Step::Open => e.opened(),
        Step::Orbit => e.orbit(),
        Step::Fly => e.fly(),
        Step::Walk => e.walk(),
        Step::Again => e.again(),
        Step::Previous => e.previous(),
        Step::Focus => e.lose_focus(),
        Step::Remove => e.remove_support(),
        Step::Restore => e.restore_support(),
    };
    (text, e.readout(), e.census().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section's sequence, as the case clicks it: each step says what it did.
    #[test]
    fn the_sequence_orbits_flies_walks_switches_back_and_handles_focus_and_support() {
        let e = Mutex::new(None);
        let (text, line, _) = perform(&e, Step::Open);
        assert!(text.starts_with("Opened the doorway room"), "{text}");
        assert!(line.starts_with("Mode Fly · subject Item 1"), "{line}");
        let (text, line, _) = perform(&e, Step::Orbit);
        assert!(text.starts_with("Orbited Item 1 by 0.6 rad"), "{text}");
        assert!(line.starts_with("Mode Orbit · subject Item 1"), "{line}");
        let (text, _, _) = perform(&e, Step::Fly);
        assert!(text.starts_with("Flew to the doorway"), "{text}");
        let (text, line, count) = perform(&e, Step::Walk);
        assert!(text.starts_with("Walked through the doorway"), "{text}");
        assert!(line.starts_with("Mode Walk · subject Item 1"), "{line}");
        assert!(
            count.starts_with("Dynamics while walking: unchanged"),
            "{count}"
        );
        let (text, line, _) = perform(&e, Step::Again);
        assert!(text.starts_with("Switched back to Orbit"), "{text}");
        assert!(line.starts_with("Mode Orbit · subject Item 1"), "{line}");
        let (text, _, _) = perform(&e, Step::Previous);
        assert!(
            text.starts_with("Returned to the previous viewpoint: Walk"),
            "{text}"
        );
        let (text, _, _) = perform(&e, Step::Focus);
        assert!(
            text.starts_with("Focus lost and regained: 0 of 30 frames moved without it (the pose held); then Walk went on moving"),
            "{text}"
        );
        let (text, line, _) = perform(&e, Step::Remove);
        assert!(text.starts_with("Removed the walking support"), "{text}");
        assert!(text.contains("Walk paused"), "{text}");
        assert!(text.contains("Walk refused: Walk needs support"), "{text}");
        assert!(line.starts_with("Mode Fly"), "{line}");
        let (text, line, _) = perform(&e, Step::Restore);
        assert!(
            text.starts_with("Restored the walking support: Walk starts again"),
            "{text}"
        );
        assert!(line.starts_with("Mode Walk"), "{line}");
    }

    /// Completion check 2: while walking, the count of active Dynamics bodies and solver islands
    /// does not change. A world with a card kept moving on a circle (an awake body) is stepped
    /// beside a twin nobody walks in. Over the whole route, from in front of the doorway, through
    /// it and into the second room, the counts agree with the twin's on every frame and never
    /// change, and the pile by the doorway stays asleep.
    #[test]
    fn walking_changes_no_active_dynamics_body_or_solver_island() {
        let mut e = Exhibit::open();
        e.physics = physics(true);
        e.moving = true;
        let mut twin = physics(true);
        let mut twin_ticks = 0u64;
        // The held card wakes and moves for a second before the walk.
        for _ in 0..60 {
            both(&mut e, &mut twin, &mut twin_ticks, 0);
        }
        e.nav = Navigator::new(looking_at(
            room::DOOR_FRONT,
            DVec3::new(0.0, 400.0, 160.0),
        ));
        e.nav.select(Some(room::item()));
        e.nav.switch(&e.room, Mode::Walk).expect("walk at the door");
        assert_eq!(twin_ticks, e.ticks);
        let start = census(&e.physics);
        assert_eq!(start, census(&twin), "the twins agree before the walk");
        assert!(start.0 >= 1, "the held card is awake: {start:?}");
        let forward = bit(command::CAMERA_FORWARD);
        let first = e.nav.feet().expect("standing");
        let mut frames = 0usize;
        while e.nav.feet().is_some_and(|f| f.y < room::INSIDE_Y) {
            both(&mut e, &mut twin, &mut twin_ticks, forward);
            frames += 1;
            assert!(frames < MOST_FRAMES, "walked through: {:?}", e.nav.feet());
            assert_eq!(e.nav.status(), None, "never stopped");
            let now = census(&e.physics);
            assert_eq!(now, census(&twin), "the same as the twin at frame {frames}");
            assert_eq!(now, start, "unchanged at frame {frames}");
            for (row, _) in PILE {
                assert_eq!(e.physics.is_sleeping(row), Some(true), "card {row} asleep");
            }
        }
        let last = e.nav.feet().expect("standing");
        assert!(
            first.y < room::WALL_NEAR && last.y > room::WALL_FAR,
            "the whole route: {first:?} to {last:?}"
        );
        assert_eq!(e.nav.mode(), Mode::Walk);
        assert_eq!(e.nav.stopped(), 0);
    }

    /// One frame of the exhibit (its world stepped under it) and the same ticks of the twin.
    fn both(e: &mut Exhibit, twin: &mut Physics, twin_ticks: &mut u64, held: u16) {
        e.frame(held, [0.0; 2]);
        for _ in 0..TICKS_PER_FRAME {
            tick(twin, twin_ticks, true);
        }
    }
}
