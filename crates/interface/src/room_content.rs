//! The "Content inside the room" section of the edit panel's Workspaces tab: Workspace stage
//! 024's exhibit in the Laboratory's Showoff workspace (and every other workspace).
//!
//! The room is stage 023's (`lince_stage::stage::spatial::navigate::room`); its mounted content
//! is `navigate::reach::panels`: a small clock with a control on the dividing wall, facing the
//! first room, and a large screen on the second room's north wall, behind the dividing wall. The
//! walker is the Stage's native Walk (`navigate::Navigator`), its keys passing through the
//! content router (`navigate::reach::Contents`) first.
//!
//! "Press the panel's control" presses at the device point of the wall panel's control in the
//! walker's view: from afar the panel is a marker and the press only names it; near, the content
//! takes it and holds the keys. "Walk up to the wall panel" and "Walk away from the panel" walk
//! straight towards it and back; "Type into the panel" types while the panel holds the keys (the
//! walk keys move nothing); "Leave the panel" presses Escape. "Carry a partition in front of the
//! panel" and "Take the partition away" hide and show it. The "Content budget" line counts each
//! panel's frame callbacks and the ones withheld (D07.9).
//!
//! Each step runs in a thread of its own on simulated frames; its report replaces the status.
//! Nothing is saved.
//!
//! The section is hosted by the edit panel through `lince_component_hosts::RoomContentPage`.

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use lince_stage::input::camera3d::CameraInput;
use lince_stage::stage::spatial::navigate::reach::{
    self, AWAY, Contents, FAR_SPOT, FAR_YAW, Key, NEAR, NORTH_PANEL, Routed, Target, WALL_PANEL,
};
use lince_stage::stage::spatial::navigate::{Mode, Navigator, Room, room};
use lince_wire::screen::command;
use lince_world::camera::Camera;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub const HEADING: &str = "Content inside the room";
pub const CLOSE: &str = "Close Content inside the room";
pub const STATUS: &str = "Content status";
pub const READOUT: &str = "Content readout";
pub const BUDGET: &str = "Content budget";
pub const OPEN: &str = "Open the room with its panels";
pub const PRESS: &str = "Press the panel's control";
pub const APPROACH: &str = "Walk up to the wall panel";
pub const TYPE: &str = "Type into the panel";
pub const LEAVE: &str = "Leave the panel";
pub const AWAY_STEP: &str = "Walk away from the panel";
pub const SCREEN: &str = "Carry a partition in front of the panel";
pub const UNSCREEN: &str = "Take the partition away";
const ABOUT: &str = "Panels mounted on the room's walls take the pointer and the keys once they read from where the walker stands: from afar a press only names the panel, near it reaches the content and the panel holds the keys until Escape. Panels that are hidden or too far to read get no frame and cost the content nothing.";
const READY: &str = "Open the room with its panels to start.";
const READOUT_READY: &str = "Keys: no room open yet.";
const BUDGET_READY: &str = "Frames: no room open yet.";
const BUSY: &str = "Still running: wait for this step to finish.";
const NO_THREAD: &str = "The step could not start.";
const WORKING: &str = "Working…";
/// What "Type into the panel" types.
const TYPED: &str = "Lince";

/// One navigation frame at 60 Hz, ns.
const FRAME_NS: u64 = 16_666_667;
/// The most frames a walk takes.
const MOST_FRAMES: usize = 600;
/// Frames the walk keys are held while the panel has the keys, and frames a partition stands.
const HELD_FRAMES: usize = 30;

fn bit(cmd: u32) -> u16 {
    command::camera_bit(cmd).unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Open,
    Press,
    Approach,
    Type,
    Leave,
    Away,
    Screen,
    Unscreen,
}

/// The room, its walker and its content.
pub(crate) struct Exhibit {
    room: Room,
    /// The room with the partition standing.
    screened: Room,
    partition: bool,
    nav: Navigator,
    contents: Contents,
    /// The navigation clock, ns.
    t: u64,
}

impl Exhibit {
    pub(crate) fn open() -> Exhibit {
        let room = room::doorway_room(true);
        let mut screened = room.clone();
        screened.colliders.add_box(reach::partition());
        let mut nav = Navigator::new(Camera::from_yaw_pitch(
            FAR_SPOT, FAR_YAW, 0.0, 1.0, 0.5, 1.5,
        ));
        // In the room's open floor Walk is admitted; were it refused the walker would fly.
        let _ = nav.switch(&room, Mode::Walk);
        let mut e = Exhibit {
            room,
            screened,
            partition: false,
            nav,
            contents: Contents::new(reach::panels()),
            t: 0,
        };
        e.frame(0);
        e
    }

    /// One frame: the walk keys through the content router to the walker, then the content's
    /// frame in the walker's view. Returns whether the camera moved.
    fn frame(&mut self, held: u16) -> bool {
        self.t = self.t.saturating_add(FRAME_NS);
        let raw = CameraInput {
            held,
            look: [0.0; 2],
            wheel: 0.0,
            since: self.t.saturating_sub(FRAME_NS),
        };
        let input = self.contents.camera_input(&raw);
        let room = if self.partition {
            &self.screened
        } else {
            &self.room
        };
        let moved = self.nav.frame(room, &input, self.t, 1.0);
        self.contents.frame(room, &[reach::eye(self.nav.camera())]);
        moved
    }

    /// Metres from the walker's eye to panel `id`.
    fn metres_to(&self, id: u64) -> f64 {
        self.contents.panel(id).map_or(f64::INFINITY, |p| {
            (self.nav.camera().pos - p.centre()).length()
        }) / 100.0
    }

    fn reach_text(&self, id: u64) -> String {
        let Some(i) = self.contents.panels().iter().position(|p| p.id == id) else {
            return "absent".to_owned();
        };
        let Some(s) = self.contents.seen(0).get(i) else {
            return "not seen yet".to_owned();
        };
        format!(
            "{} at {:.2} m, {:.2} px an item unit",
            s.reach.name(),
            s.distance / 100.0,
            s.density
        )
    }

    fn keys_text(&self) -> String {
        match self.contents.focus().and_then(|id| self.contents.panel(id)) {
            Some(p) => format!("the {}", p.name.to_lowercase()),
            None => "navigation".to_owned(),
        }
    }

    /// Who has the keys, what each panel is, and what was typed.
    pub(crate) fn readout(&self) -> String {
        format!(
            "Keys: {} · Wall panel: {} · North panel: {} · typed \"{}\" · control used {} times",
            self.keys_text(),
            self.reach_text(WALL_PANEL),
            self.reach_text(NORTH_PANEL),
            self.contents.typed(WALL_PANEL).unwrap_or(""),
            self.contents.uses(WALL_PANEL).unwrap_or(0)
        )
    }

    /// Each panel's frame callbacks and the frames they were withheld.
    pub(crate) fn budget(&self) -> String {
        let line = |id: u64, name: &str| {
            let w = self.contents.work(id).unwrap_or_default();
            format!(
                "{name}: {} frames drawn, {} withheld, {} mip builds",
                w.callbacks, w.withheld, w.mips
            )
        };
        format!(
            "{} · {}",
            line(WALL_PANEL, "Wall panel"),
            line(NORTH_PANEL, "North panel")
        )
    }

    fn opened(&self) -> String {
        format!(
            "Opened the room: {} {:.2} m from the wall panel, which is {}; the north panel is {}.",
            self.nav.mode().name(),
            self.metres_to(WALL_PANEL),
            self.contents
                .reach(0, WALL_PANEL)
                .map_or("unseen", |r| r.name()),
            self.contents
                .reach(0, NORTH_PANEL)
                .map_or("unseen", |r| r.name()),
        )
    }

    pub(crate) fn press(&mut self) -> String {
        let eye = reach::eye(self.nav.camera());
        let Some(at) = self
            .contents
            .panel(WALL_PANEL)
            .and_then(|p| eye.screen(p.point(p.control_centre())))
        else {
            return "The wall panel's control is not in view.".to_owned();
        };
        let away = self.metres_to(WALL_PANEL);
        let room = if self.partition {
            &self.screened
        } else {
            &self.room
        };
        match self.contents.press(room, &eye, at) {
            Target::Content { local, .. } => format!(
                "Pressed the wall panel's control from {away:.2} m: the content took it at {:.0}, {:.0} and holds the keys; its control was used {} times.",
                local[0],
                local[1],
                self.contents.uses(WALL_PANEL).unwrap_or(0)
            ),
            Target::Marker { .. } => format!(
                "Pressed the wall panel from {away:.2} m: a marker, too far to use; the keys stay with navigation."
            ),
            Target::Navigation => format!(
                "Pressed where the wall panel's control is from {away:.2} m: nothing of the panel there; navigation has the keys."
            ),
        }
    }

    /// Walks with `held` until `done` holds of the distance to the wall panel, in units.
    fn walk_until(&mut self, held: u16, done: impl Fn(f64) -> bool) -> Result<usize, String> {
        let mut frames = 0usize;
        while !done(self.metres_to(WALL_PANEL) * 100.0) {
            if frames >= MOST_FRAMES || !self.frame(held) {
                return Err(format!(
                    "The walk stopped {:.2} m from the wall panel: {}",
                    self.metres_to(WALL_PANEL),
                    self.nav
                        .status()
                        .or(self.contents.focus().map(|_| "the panel has the keys"))
                        .unwrap_or("out of frames")
                ));
            }
            frames += 1;
        }
        Ok(frames)
    }

    pub(crate) fn approach(&mut self) -> String {
        match self.walk_until(bit(command::CAMERA_FORWARD), |d| d <= NEAR) {
            Ok(frames) => format!(
                "Walked up to the wall panel in {frames} frames: it is {}.",
                self.reach_text(WALL_PANEL)
            ),
            Err(why) => why,
        }
    }

    pub(crate) fn type_text(&mut self) -> String {
        let mut to_content = 0usize;
        for c in TYPED.chars() {
            if self.contents.key(Key::Text(c)) != Routed::Navigation {
                to_content += 1;
            }
        }
        let before = self.nav.camera();
        let forward = bit(command::CAMERA_FORWARD);
        for _ in 0..HELD_FRAMES {
            self.frame(forward);
        }
        let held = if self.nav.camera() == before {
            "the walk keys moved nothing"
        } else {
            "the walk keys moved the walker"
        };
        if to_content == 0 {
            format!("Typed \"{TYPED}\": navigation has the keys, so the panel got none; {held}.")
        } else {
            format!(
                "Typed \"{TYPED}\" into the wall panel: it reads \"{}\"; {held}.",
                self.contents.typed(WALL_PANEL).unwrap_or("")
            )
        }
    }

    pub(crate) fn leave(&mut self) -> String {
        if self.contents.focus().is_none() {
            return "Escape: navigation already has the keys.".to_owned();
        }
        self.contents.key(Key::Escape);
        "Left the panel with Escape: navigation has the keys again.".to_owned()
    }

    pub(crate) fn away(&mut self) -> String {
        match self.walk_until(bit(command::CAMERA_BACK), |d| d >= AWAY) {
            Ok(frames) => format!(
                "Walked away in {frames} frames: the wall panel is {}; walking goes on.",
                self.reach_text(WALL_PANEL)
            ),
            Err(why) => why,
        }
    }

    /// Frames with the partition standing (or not), and the wall panel's frames over them.
    fn screen(&mut self, on: bool) -> String {
        self.partition = on;
        let before = self.contents.work(WALL_PANEL).unwrap_or_default();
        for _ in 0..HELD_FRAMES {
            self.frame(0);
        }
        let after = self.contents.work(WALL_PANEL).unwrap_or_default();
        let drawn = after.callbacks.saturating_sub(before.callbacks);
        let withheld = after.withheld.saturating_sub(before.withheld);
        format!(
            "{}: the wall panel is {}; over {HELD_FRAMES} frames it drew {drawn} and {withheld} were withheld; {} has the keys.",
            if on {
                "Carried a partition in front of the panel"
            } else {
                "Took the partition away"
            },
            self.contents
                .reach(0, WALL_PANEL)
                .map_or("unseen", |r| r.name()),
            self.keys_text()
        )
    }
}

/// What the section keeps across its builds.
struct Kept {
    status: Signal<Arc<str>>,
    readout: Signal<Arc<str>>,
    budget: Signal<Arc<str>>,
    shown: Signal<bool>,
    exhibit: Arc<Mutex<Option<Exhibit>>>,
    busy: Arc<AtomicBool>,
}

/// Installs the section's builder for the edit panel's Workspaces tab.
pub fn install(w: &mut World) {
    let root = w.rt.root();
    let (status, readout, budget, shown) = w.within(root, |w| {
        (
            w.signal(Arc::<str>::from(READY)),
            w.signal(Arc::<str>::from(READOUT_READY)),
            w.signal(Arc::<str>::from(BUDGET_READY)),
            w.signal(false),
        )
    });
    let kept = Rc::new(Kept {
        status,
        readout,
        budget,
        shown,
        exhibit: Arc::new(Mutex::new(None)),
        busy: Arc::new(AtomicBool::new(false)),
    });
    w.set_ext(Rc::new(lince_component_hosts::RoomContentPage(Rc::new(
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
        (PRESS, Step::Press),
        (APPROACH, Step::Approach),
        (TYPE, Step::Type),
        (LEAVE, Step::Leave),
        (AWAY_STEP, Step::Away),
        (SCREEN, Step::Screen),
        (UNSCREEN, Step::Unscreen),
    ] {
        let k = kept.clone();
        look::button(w, holder, name, move |w| run(w, &k, step));
    }
    let readout = kept.readout;
    look::status(w, holder, READOUT, move |w| w.get(readout));
    let budget = kept.budget;
    look::status(w, holder, BUDGET, move |w| w.get(budget));
    let status = kept.status;
    look::status(w, holder, STATUS, move |w| w.get(status));
}

/// Starts a step in a thread of its own; its report, the readout and the budget come back.
fn run(w: &mut World, kept: &Kept, step: Step) {
    if kept.busy.swap(true, Ordering::AcqRel) {
        w.set(kept.status, Arc::from(BUSY));
        return;
    }
    w.set(kept.status, Arc::from(WORKING));
    let (poster, exhibit, busy, status, readout, budget) = (
        w.poster(),
        kept.exhibit.clone(),
        kept.busy.clone(),
        kept.status,
        kept.readout,
        kept.budget,
    );
    let started = std::thread::Builder::new()
        .name("lince-room-content".into())
        .spawn(move || {
            let (text, line, frames) = perform(&exhibit, step);
            busy.store(false, Ordering::Release);
            poster.post(move |w: &mut World| {
                w.set(readout, Arc::from(line.as_str()));
                w.set(budget, Arc::from(frames.as_str()));
                w.set(status, Arc::from(text.as_str()));
            });
        });
    if started.is_err() {
        kept.busy.store(false, Ordering::Release);
        w.set(kept.status, Arc::from(NO_THREAD));
    }
}

/// Runs a step and says what it did, with the readout and the budget after it.
fn perform(exhibit: &Mutex<Option<Exhibit>>, step: Step) -> (String, String, String) {
    let mut guard = exhibit.lock().unwrap_or_else(PoisonError::into_inner);
    if step == Step::Open {
        *guard = None;
    }
    let e = guard.get_or_insert_with(Exhibit::open);
    let text = match step {
        Step::Open => e.opened(),
        Step::Press => e.press(),
        Step::Approach => e.approach(),
        Step::Type => e.type_text(),
        Step::Leave => e.leave(),
        Step::Away => e.away(),
        Step::Screen => e.screen(true),
        Step::Unscreen => e.screen(false),
    };
    (text, e.readout(), e.budget())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section's sequence, as the case clicks it: each step says what it did.
    #[test]
    fn the_sequence_presses_from_afar_approaches_uses_types_hides_and_walks_away() {
        let e = Mutex::new(None);
        let (text, line, frames) = perform(&e, Step::Open);
        assert!(text.starts_with("Opened the room: Walk 4.8"), "{text}");
        assert!(text.contains("which is a marker"), "{text}");
        assert!(text.ends_with("the north panel is occluded."), "{text}");
        assert!(
            line.starts_with("Keys: navigation · Wall panel: a marker"),
            "{line}"
        );
        assert!(frames.starts_with("Wall panel: 0 frames drawn"), "{frames}");
        let (text, line, _) = perform(&e, Step::Press);
        assert!(
            text.starts_with("Pressed the wall panel from 4.8"),
            "{text}"
        );
        assert!(text.contains("a marker, too far to use"), "{text}");
        assert!(line.starts_with("Keys: navigation"), "{line}");
        let (text, _, _) = perform(&e, Step::Approach);
        assert!(text.starts_with("Walked up to the wall panel in"), "{text}");
        assert!(text.contains("it is readable at"), "{text}");
        let (text, line, _) = perform(&e, Step::Press);
        assert!(
            text.starts_with("Pressed the wall panel's control from"),
            "{text}"
        );
        assert!(
            text.contains("the content took it at 100, 230 and holds the keys"),
            "{text}"
        );
        assert!(line.starts_with("Keys: the wall panel"), "{line}");
        let (text, line, _) = perform(&e, Step::Type);
        assert_eq!(
            text,
            "Typed \"Lince\" into the wall panel: it reads \"Lince\"; the walk keys moved nothing."
        );
        assert!(
            line.contains("typed \"Lince\" · control used 1 times"),
            "{line}"
        );
        let (text, line, frames) = perform(&e, Step::Screen);
        assert!(
            text.starts_with("Carried a partition in front of the panel: the wall panel is occluded; over 30 frames it drew 0 and 30 were withheld; navigation has the keys."),
            "{text}"
        );
        assert!(line.starts_with("Keys: navigation"), "{line}");
        assert!(frames.contains("North panel: 0 frames drawn"), "{frames}");
        let (text, _, _) = perform(&e, Step::Unscreen);
        assert!(
            text.starts_with("Took the partition away: the wall panel is readable; over 30 frames it drew 30 and 0 were withheld"),
            "{text}"
        );
        let (text, _, _) = perform(&e, Step::Press);
        assert!(text.contains("holds the keys"), "{text}");
        let (text, line, _) = perform(&e, Step::Leave);
        assert_eq!(
            text,
            "Left the panel with Escape: navigation has the keys again."
        );
        assert!(line.starts_with("Keys: navigation"), "{line}");
        let (text, _, _) = perform(&e, Step::Away);
        assert!(text.starts_with("Walked away in"), "{text}");
        assert!(text.contains("the wall panel is a marker"), "{text}");
        let (text, line, _) = perform(&e, Step::Press);
        assert!(text.contains("a marker, too far to use"), "{text}");
        assert!(line.contains("control used 2 times"), "{line}");
    }
}
