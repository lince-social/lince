//! The "Observe and Follow" section of the edit panel's Workspaces tab: Workspace stage 043's
//! exhibit in the Laboratory's Showoff workspace (and every other workspace).
//!
//! "Open the moving box and the lamp" starts a model document on the one store, in the Program's
//! data directory, holding the accepted source of two ordinary objects in stage 023's first room:
//! a box (no viewpoint declared) and a lamp-shaped object whose author declared a viewpoint at its
//! head. The box goes round a circle (`navigate::observe::circuit`), a motion of its live pose,
//! never an edit. One camera, stage 023's navigator, flies at the room's start.
//!
//! "Follow the moving box" and "Follow it world-relative" track it from behind and above, the
//! camera turning with it or keeping its orientation; "Release and compare" returns to the view
//! before and compares the store's revision and the box's accepted pose with what they were when
//! the following began. "Look out from the lamp" uses its declared viewpoint; "Look out from the
//! box" the top of its bounds, there being no viewpoint. "Hold still" keeps the subject at rest
//! and counts the camera's moves (none). "Revoke access while following" withdraws the
//! participant's access to the box; "Remove the box while following" removes its occurrence from
//! the store (one accepted edit): either way the view holds and says why. "Release" returns.
//!
//! Each step runs in a thread of its own on simulated 60 Hz frames; its report replaces the
//! status. The section is hosted by the edit panel through
//! `lince_component_hosts::ObserveFollowPage`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{
    Coordinate, Definition, DefinitionKind, DocOp, Document, Placement, Pose, from_degrees,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_stage::stage::spatial::navigate::observe::{
    self, LAMP, Look, Observed, Orientation, Sighting, circuit, lamp, lamp_pose, moving_box,
};
use lince_stage::stage::spatial::navigate::{Navigator, room};
use lince_world::camera::Camera;
use lince_world::math::DVec3;

pub const HEADING: &str = "Observe and Follow";
pub const CLOSE: &str = "Close Observe and Follow";
pub const STATUS: &str = "Observe and Follow status";
pub const READOUT: &str = "Observe and Follow readout";
pub const OPEN: &str = "Open the moving box and the lamp";
pub const FOLLOW: &str = "Follow the moving box";
pub const FOLLOW_WORLD: &str = "Follow it world-relative";
pub const RELEASE_COMPARE: &str = "Release and compare";
pub const FROM_LAMP: &str = "Look out from the lamp";
pub const FROM_BOX: &str = "Look out from the box";
pub const HOLD: &str = "Hold still";
pub const REVOKE: &str = "Revoke access while following";
pub const REMOVE: &str = "Remove the box while following";
pub const RELEASE: &str = "Release";
const ABOUT: &str = "Observe and Follow on ordinary objects: from a viewpoint the object's author declared, or from the top of its bounds when none is, or from behind it at a distance its size gives. The camera reads the object's moving pose and never writes it; release returns to the view before.";
const READY: &str = "Open the moving box and the lamp to start.";
const READOUT_READY: &str = "Looking: no room open yet.";
const BUSY: &str = "Still running: wait for this step to finish.";
const NO_THREAD: &str = "The step could not start.";
const WORKING: &str = "Working…";
const NO_STORE: &str = "Open the moving box and the lamp first.";
/// The folder the store keeps in the Program's data directory.
const FOLDER: &str = "showoff-observe";
/// Frames a step runs.
const FRAMES: u64 = 120;
/// Frames the subject holds still.
const STILL: u64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Open,
    Follow,
    FollowWorld,
    ReleaseCompare,
    FromLamp,
    FromBox,
    Hold,
    Revoke,
    Remove,
    Release,
}

fn metres(p: DVec3) -> String {
    format!("{:.2}, {:.2}, {:.2}", p.x / 100.0, p.y / 100.0, p.z / 100.0)
}

fn part(name: &str) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: BTreeMap::new(),
    }
}

/// The accepted source: the box where its round starts and the lamp, in metres.
fn source() -> (Document, SlotId, SlotId) {
    let (box_part, lamp_part) = (RevisionId::generate(), RevisionId::generate());
    let (box_slot, lamp_slot) = (SlotId::generate(), SlotId::generate());
    let mut doc = Document::new();
    doc.definitions.insert(box_part, part("Box"));
    doc.definitions.insert(lamp_part, part("Lamp"));
    let at = |p: DVec3| [p.x / 100.0, p.y / 100.0, p.z / 100.0].map(Coordinate::binary);
    doc.placements.insert(
        box_slot,
        Placement::new(box_part, Pose::at(at(circuit(0).pos))),
    );
    let turn = f64::from(observe::LAMP_TURN).to_degrees();
    doc.placements.insert(
        lamp_slot,
        Placement::new(
            lamp_part,
            Pose::at(at(observe::LAMP_AT)).turned_to(from_degrees([0.0, 0.0, turn])),
        ),
    );
    (doc, box_slot, lamp_slot)
}

/// The navigator at the room's start, looking at the item.
fn start() -> Navigator {
    let at = room::item().at;
    let d = at - room::START;
    let flat = (d.x * d.x + d.y * d.y).sqrt();
    let mut nav = Navigator::new(Camera::from_yaw_pitch(
        room::START,
        d.x.atan2(-d.y) as f32,
        d.z.atan2(flat) as f32,
        1.0,
        0.5,
        1.5,
    ));
    nav.select(Some(room::item()));
    nav
}

/// The source and the box's accepted pose when a following began.
#[derive(Clone)]
struct Before {
    revision: String,
    pose: Option<Pose>,
    frame: u64,
}

/// The store, the camera and the box's round.
pub(crate) struct Exhibit {
    dir: PathBuf,
    store: Option<ModelStore>,
    box_slot: Option<SlotId>,
    nav: Navigator,
    /// The frame of the box's round.
    frame: u64,
    /// The participant's access to the box was withdrawn.
    denied: bool,
    before: Option<Before>,
}

impl Exhibit {
    fn new(dir: &Path) -> Exhibit {
        Exhibit {
            dir: dir.to_path_buf(),
            store: None,
            box_slot: None,
            nav: start(),
            frame: 0,
            denied: false,
            before: None,
        }
    }

    fn document(&self) -> Result<&Document, String> {
        self.store
            .as_ref()
            .map(ModelStore::document)
            .ok_or_else(|| NO_STORE.to_owned())
    }

    fn revision(&self) -> String {
        self.store
            .as_ref()
            .map_or_else(String::new, |s| s.revision().short())
    }

    fn box_pose(&self) -> Option<Pose> {
        let doc = self.document().ok()?;
        doc.placements.get(&self.box_slot?).map(|p| p.pose)
    }

    /// What the host sees of the box this frame: from the source, the participant's access and
    /// the round.
    fn sight(&self) -> Sighting {
        if self.denied {
            return Sighting::Denied;
        }
        match self.box_pose() {
            Some(_) => Sighting::At(circuit(self.frame)),
            None => Sighting::Gone,
        }
    }

    /// `n` frames of the round, the camera tracking the subject; returns the camera's moves.
    fn run(&mut self, n: u64, moving: bool) -> u64 {
        let mut moves = 0;
        for _ in 0..n {
            if moving {
                self.frame = self.frame.saturating_add(1);
            }
            let seen = match self.nav.looking().map(|l| l.subject) {
                Some(LAMP) => Sighting::At(lamp_pose()),
                _ => self.sight(),
            };
            if self.nav.track(seen) {
                moves += 1;
            }
        }
        moves
    }

    fn look(
        &mut self,
        how: Look,
        orientation: Orientation,
        subject: &Observed,
    ) -> Result<(), String> {
        self.document()?;
        let at = if subject.id == LAMP {
            lamp_pose()
        } else {
            match self.sight() {
                Sighting::At(p) => p,
                Sighting::Gone => return Err("The box is gone: nothing to look at.".to_owned()),
                Sighting::Denied => return Err("Access to the box was withdrawn.".to_owned()),
            }
        };
        self.nav
            .look(how, orientation, subject, at)
            .map_err(|r| r.reason().to_owned())
    }

    /// What the readout says.
    pub(crate) fn readout(&self) -> String {
        let cam = metres(self.nav.camera().pos);
        match self.nav.looking() {
            None => format!(
                "Looking: nothing · {} · camera {cam} m · source revision {}",
                self.nav.mode().name(),
                self.revision()
            ),
            Some(l) => format!(
                "Looking: {} · {} · {} · camera {cam} m · from {}{}",
                l.how.name(),
                l.orientation.name(),
                if l.subject == LAMP { "Lamp" } else { "Box" },
                l.anchor.source.name(),
                if l.lost.is_some() { " · lost" } else { "" }
            ),
        }
    }

    pub(crate) fn open(&mut self) -> Result<String, String> {
        self.store = None;
        if self.dir.exists() {
            std::fs::remove_dir_all(&self.dir).map_err(|e| e.to_string())?;
        }
        let (doc, box_slot, _) = source();
        self.store = Some(ModelStore::create_dir(&self.dir, doc).map_err(|e| e.to_string())?);
        self.box_slot = Some(box_slot);
        self.nav = start();
        self.frame = 0;
        self.denied = false;
        self.before = None;
        Ok(format!(
            "Opened the moving box and the lamp: {} at the room's start; source revision {}.",
            self.nav.mode().name(),
            self.revision()
        ))
    }

    fn follow(&mut self, orientation: Orientation) -> Result<String, String> {
        if self.nav.looking().is_none() {
            self.before = Some(Before {
                revision: self.revision(),
                pose: self.box_pose(),
                frame: self.frame,
            });
        }
        self.look(Look::Follow, orientation, &moving_box())?;
        let held = self.nav.camera().orient;
        let first = self.frame;
        let moves = self.run(FRAMES, true);
        let p = circuit(self.frame);
        let gap = (self.nav.camera().pos - p.pos).length();
        let kept = self.nav.camera().orient == held;
        Ok(match orientation {
            Orientation::Object => format!(
                "Followed the moving box for {FRAMES} frames from behind and above at {:.2} m, turning with it: {moves} camera moves while it went {:.2} rad round.",
                gap / 100.0,
                self.frame.saturating_sub(first) as f64 * observe::CIRCUIT_STEP
            ),
            Orientation::World => format!(
                "Followed it world-relative for {FRAMES} frames at {:.2} m: the camera's orientation {} while it went round.",
                gap / 100.0,
                if kept { "held" } else { "changed" }
            ),
        })
    }

    pub(crate) fn release_compare(&mut self) -> Result<String, String> {
        self.nav.release().map_err(|r| r.reason().to_owned())?;
        let Some(b) = self.before.take() else {
            return Ok(format!("Released: back to {}.", self.nav.mode().name()));
        };
        let same_source = b.revision == self.revision();
        let same_pose = b.pose == self.box_pose();
        let moved = (circuit(self.frame).pos - circuit(b.frame).pos).length();
        Ok(format!(
            "Released: back to {} at the view before. Source revision {} {}; the box's accepted pose {} while its live pose moved {:.2} m.",
            self.nav.mode().name(),
            b.revision,
            if same_source { "unchanged" } else { "changed" },
            if same_pose { "unchanged" } else { "changed" },
            moved / 100.0
        ))
    }

    pub(crate) fn from_lamp(&mut self) -> Result<String, String> {
        let lamp = lamp();
        self.look(Look::Observe, Orientation::Object, &lamp)?;
        let a = self.nav.looking().map(|l| l.anchor.at).unwrap_or_default();
        Ok(format!(
            "Looking out from the lamp's declared viewpoint at {} m in its frame; camera at {} m.",
            metres(a),
            metres(self.nav.camera().pos)
        ))
    }

    pub(crate) fn from_box(&mut self) -> Result<String, String> {
        self.look(Look::Observe, Orientation::Object, &moving_box())?;
        let a = self.nav.looking().map(|l| l.anchor.at).unwrap_or_default();
        let moves = self.run(STILL, true);
        Ok(format!(
            "Looking out from the box: it declares no viewpoint, so from the top of its bounds at {} m in its frame; {moves} camera moves riding along for {STILL} frames.",
            metres(a)
        ))
    }

    pub(crate) fn hold(&mut self) -> Result<String, String> {
        if self.nav.looking().is_none() {
            return Err("Observe or follow something first.".to_owned());
        }
        let moves = self.run(STILL, false);
        Ok(format!(
            "The subject held still for {STILL} frames: {moves} camera moves, so no frame was asked."
        ))
    }

    fn lose(&mut self, remove: bool) -> Result<String, String> {
        self.before = None;
        self.look(Look::Follow, Orientation::Object, &moving_box())?;
        self.run(30, true);
        let held = self.nav.camera();
        if remove {
            let slot = self.box_slot.ok_or(NO_STORE)?;
            let was = self
                .document()?
                .placements
                .get(&slot)
                .cloned()
                .ok_or("The box is gone already.")?;
            let store = self.store.as_mut().ok_or(NO_STORE)?;
            store
                .accept(&Edit {
                    request: Text::from(nucleus::new_uid("request")),
                    actor: None,
                    ops: vec![DocOp::Remove { slot, was }],
                })
                .map_err(|e| e.to_string())?;
        } else {
            self.denied = true;
        }
        let moves = self.run(30, true);
        let still = self.nav.camera() == held;
        Ok(format!(
            "{} {} The view {} ({moves} camera moves).",
            if remove {
                "Removed the box from the store while following it."
            } else {
                "Revoked access to the box while following it."
            },
            self.nav.status().unwrap_or("Still following."),
            if still { "held where it was" } else { "moved" }
        ))
    }

    pub(crate) fn release(&mut self) -> Result<String, String> {
        self.nav.release().map_err(|r| r.reason().to_owned())?;
        self.denied = false;
        self.before = None;
        Ok(format!(
            "Released: back to {} at the view before.",
            self.nav.mode().name()
        ))
    }
}

/// What the section keeps across its builds.
struct Kept {
    status: Signal<Arc<str>>,
    readout: Signal<Arc<str>>,
    shown: Signal<bool>,
    exhibit: Arc<Mutex<Exhibit>>,
    busy: Arc<AtomicBool>,
}

/// Installs the section's builder for the edit panel's Workspaces tab; its store goes in `data`.
pub fn install(w: &mut World, data: &Path) {
    let root = w.rt.root();
    let (status, readout, shown) = w.within(root, |w| {
        (
            w.signal(Arc::<str>::from(READY)),
            w.signal(Arc::<str>::from(READOUT_READY)),
            w.signal(false),
        )
    });
    let kept = Rc::new(Kept {
        status,
        readout,
        shown,
        exhibit: Arc::new(Mutex::new(Exhibit::new(&data.join(FOLDER)))),
        busy: Arc::new(AtomicBool::new(false)),
    });
    w.set_ext(Rc::new(lince_component_hosts::ObserveFollowPage(Rc::new(
        move |w: &mut World, parent: NodeIdx| section(w, parent, &kept),
    ))));
}

/// Collapsed, one button; open, the steps and the two lines.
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
        (FOLLOW, Step::Follow),
        (FOLLOW_WORLD, Step::FollowWorld),
        (RELEASE_COMPARE, Step::ReleaseCompare),
        (FROM_LAMP, Step::FromLamp),
        (FROM_BOX, Step::FromBox),
        (HOLD, Step::Hold),
        (REVOKE, Step::Revoke),
        (REMOVE, Step::Remove),
        (RELEASE, Step::Release),
    ] {
        let k = kept.clone();
        look::button(w, holder, name, move |w| run(w, &k, step));
    }
    let readout = kept.readout;
    look::status(w, holder, READOUT, move |w| w.get(readout));
    let status = kept.status;
    look::status(w, holder, STATUS, move |w| w.get(status));
}

/// Starts a step in a thread of its own; its report and the readout come back.
fn run(w: &mut World, kept: &Kept, step: Step) {
    if kept.busy.swap(true, Ordering::AcqRel) {
        w.set(kept.status, Arc::from(BUSY));
        return;
    }
    w.set(kept.status, Arc::from(WORKING));
    let (poster, exhibit, busy, status, readout) = (
        w.poster(),
        kept.exhibit.clone(),
        kept.busy.clone(),
        kept.status,
        kept.readout,
    );
    let started = std::thread::Builder::new()
        .name("lince-observe-follow".into())
        .spawn(move || {
            let (text, line) = perform(&exhibit, step);
            busy.store(false, Ordering::Release);
            poster.post(move |w: &mut World| {
                w.set(readout, Arc::from(line.as_str()));
                w.set(status, Arc::from(text.as_str()));
            });
        });
    if started.is_err() {
        kept.busy.store(false, Ordering::Release);
        w.set(kept.status, Arc::from(NO_THREAD));
    }
}

/// Runs a step and says what it did (or why not), with the readout after it.
fn perform(exhibit: &Mutex<Exhibit>, step: Step) -> (String, String) {
    let mut e = exhibit.lock().unwrap_or_else(PoisonError::into_inner);
    let done = match step {
        Step::Open => e.open(),
        Step::Follow => e.follow(Orientation::Object),
        Step::FollowWorld => e.follow(Orientation::World),
        Step::ReleaseCompare => e.release_compare(),
        Step::FromLamp => e.from_lamp(),
        Step::FromBox => e.from_box(),
        Step::Hold => e.hold(),
        Step::Revoke => e.lose(false),
        Step::Remove => e.lose(true),
        Step::Release => e.release(),
    };
    let text = done.unwrap_or_else(|why| why);
    (text, e.readout())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section's sequence, as the case clicks it, on a store in a scratch folder.
    #[test]
    fn the_sequence_follows_releases_unchanged_observes_and_loses_the_subject() {
        let scratch = tempfile::tempdir().expect("scratch");
        let e = Mutex::new(Exhibit::new(&scratch.path().join(FOLDER)));
        let (text, line) = perform(&e, Step::Open);
        assert!(
            text.starts_with("Opened the moving box and the lamp: Fly at the room's start"),
            "{text}"
        );
        assert!(line.starts_with("Looking: nothing · Fly"), "{line}");
        let (text, line) = perform(&e, Step::Follow);
        assert!(
            text.starts_with(
                "Followed the moving box for 120 frames from behind and above at 1.47 m, turning with it: 120 camera moves while it went 2.40 rad round."
            ),
            "{text}"
        );
        assert!(
            line.starts_with("Looking: Follow · object-relative · Box"),
            "{line}"
        );
        let (text, _) = perform(&e, Step::FollowWorld);
        assert!(
            text.starts_with(
                "Followed it world-relative for 120 frames at 1.47 m: the camera's orientation held"
            ),
            "{text}"
        );
        let (text, line) = perform(&e, Step::ReleaseCompare);
        assert!(
            text.starts_with("Released: back to Fly at the view before. Source revision"),
            "{text}"
        );
        assert!(
            text.contains("unchanged; the box's accepted pose unchanged while its live pose moved"),
            "{text}"
        );
        assert!(line.starts_with("Looking: nothing · Fly"), "{line}");
        let (text, line) = perform(&e, Step::FromLamp);
        assert!(
            text.starts_with(
                "Looking out from the lamp's declared viewpoint at 0.00, -0.10, 0.70 m in its frame"
            ),
            "{text}"
        );
        assert!(line.contains("from its declared viewpoint"), "{line}");
        let (text, _) = perform(&e, Step::FromBox);
        assert!(
            text.starts_with(
                "Looking out from the box: it declares no viewpoint, so from the top of its bounds at 0.00, 0.00, 0.30 m in its frame; 60 camera moves"
            ),
            "{text}"
        );
        let (text, _) = perform(&e, Step::Hold);
        assert_eq!(
            text,
            "The subject held still for 60 frames: 0 camera moves, so no frame was asked."
        );
        let (text, _) = perform(&e, Step::Release);
        assert_eq!(text, "Released: back to Fly at the view before.");
        let (text, line) = perform(&e, Step::Revoke);
        assert!(
            text.starts_with(
                "Revoked access to the box while following it. Access to the subject was withdrawn"
            ),
            "{text}"
        );
        assert!(
            text.ends_with("The view held where it was (0 camera moves)."),
            "{text}"
        );
        assert!(line.ends_with(" · lost"), "{line}");
        perform(&e, Step::Release);
        let (text, _) = perform(&e, Step::Remove);
        assert!(
            text.starts_with(
                "Removed the box from the store while following it. The subject is gone"
            ),
            "{text}"
        );
        assert!(
            text.ends_with("The view held where it was (0 camera moves)."),
            "{text}"
        );
        let (text, _) = perform(&e, Step::Release);
        assert_eq!(text, "Released: back to Fly at the view before.");
        let (text, _) = perform(&e, Step::Follow);
        assert_eq!(text, "The box is gone: nothing to look at.");
    }
}
