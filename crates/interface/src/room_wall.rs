//! The "Room wall" section of the edit panel's Workspaces tab: Workspace stage 028's exhibit in
//! the Laboratory's Showoff workspace (and every other workspace).
//!
//! "Open the room's wall" starts a model document on the one store, in the Program's data
//! directory, holding `lince_scene::doc::wall::room_wall`: the east part of stage 023's dividing
//! wall as an analytic wall (a plane frame, a profile, a thickness). "Make a measured opening"
//! cuts a 1 × 1.2 m opening 2 m along it, its sill 0.9 m up: a hole feature of the profile,
//! one edit accepted by the store, so it is saved. "Inspect both sides from the room" puts the
//! wall's solid blocks in the room in place of the box it was and looks from both rooms: stage
//! 024's router says what the second room's north panel is from the first room, a sight line
//! from the second room says how far it reaches, and the wall's surface names the face met
//! straight ahead and beside the opening. "Lengthen the wall to 4 m" changes the profile after
//! the opening and says which faces kept their ids and whether the new triangulation stays inside
//! the frame. "Shade the wall smooth" changes its appearance only. "Undo the wall edit" and
//! "Redo the wall edit" accept the inverse as a new edit; "Reopen the room's wall" opens the
//! store again from its folder.
//!
//! Each step runs in a thread of its own; its report replaces the status.
//!
//! The section is hosted by the edit panel through `lince_component_hosts::RoomWallPage`.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::mount::unapply;
use lince_scene::doc::wall::{Appearance, Length, Shading, Wall, face_id, hit, role_of, room_wall};
use lince_scene::doc::{self, DocOp, Document, Pose};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_stage::stage::spatial::navigate::reach::{self, Contents, NORTH_PANEL};
use lince_stage::stage::spatial::navigate::room;
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Vec3};

pub const HEADING: &str = "Room wall";
pub const CLOSE: &str = "Close Room wall";
pub const STATUS: &str = "Room wall status";
pub const READOUT: &str = "Room wall readout";
pub const OPEN: &str = "Open the room's wall";
pub const OPENING: &str = "Make a measured opening";
pub const INSPECT: &str = "Inspect both sides from the room";
pub const LENGTHEN: &str = "Lengthen the wall to 4 m";
pub const SHADE: &str = "Shade the wall smooth";
pub const UNDO: &str = "Undo the wall edit";
pub const REDO: &str = "Redo the wall edit";
pub const REOPEN: &str = "Reopen the room's wall";
const ABOUT: &str = "The room's dividing wall as an analytic wall on the one store: a plane frame, a profile with hole loops and a thickness in exact dimensions. An opening is a hole of the profile, saved as one edit; the display surface is triangulated again from the profile and keeps the ids of the faces an edit did not touch.";
const READY: &str = "Open the room's wall to start.";
const READOUT_READY: &str = "Wall: no wall open yet.";
const BUSY: &str = "Still running: wait for this step to finish.";
const NO_THREAD: &str = "The step could not start.";
const WORKING: &str = "Working…";
const NO_STORE: &str = "Open the room's wall first.";
const NO_WALL: &str = "The document holds no wall.";
/// The folder the store keeps in the Program's data directory.
const FOLDER: &str = "showoff-room-wall";
/// The undo steps the section keeps.
const UNDO_STEPS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Open,
    Opening,
    Inspect,
    Lengthen,
    Shade,
    Undo,
    Redo,
    Reopen,
}

/// The store and the section's undo steps.
pub(crate) struct Exhibit {
    dir: PathBuf,
    store: Option<ModelStore>,
    /// The inverses of the accepted edits, newest last, and of the undone ones.
    undo: Vec<Vec<DocOp>>,
    redo: Vec<Vec<DocOp>>,
    /// Triangulations made, for the surface's revision.
    triangulations: u64,
}

/// The placement holding the wall, its wall and its pose.
fn walled(doc: &Document) -> Option<(SlotId, Wall, Pose)> {
    doc.placements
        .iter()
        .find_map(|(slot, p)| p.wall.clone().map(|w| (*slot, w, p.pose)))
}

/// What the wall is: its dimensions, its openings, its shading.
fn describe(w: &Wall) -> String {
    let openings = if w.openings.is_empty() {
        "no opening".to_owned()
    } else {
        let each: Vec<String> = w
            .openings
            .iter()
            .map(|o| format!("{} × {} at {}, sill {}", o.width, o.height, o.x, o.sill))
            .collect();
        format!(
            "{} opening{} ({})",
            w.openings.len(),
            if w.openings.len() == 1 { "" } else { "s" },
            each.join("; ")
        )
    };
    format!(
        "{} long, {} high, {} thick, {openings}, {} shading",
        w.length,
        w.height,
        w.thickness,
        w.appearance.shading.name()
    )
}

impl Exhibit {
    fn new(dir: &Path) -> Exhibit {
        Exhibit {
            dir: dir.to_path_buf(),
            store: None,
            undo: Vec::new(),
            redo: Vec::new(),
            triangulations: 0,
        }
    }

    fn document(&self) -> Result<&Document, String> {
        self.store
            .as_ref()
            .map(ModelStore::document)
            .ok_or_else(|| NO_STORE.to_owned())
    }

    fn wall(&self) -> Result<(SlotId, Wall, Pose), String> {
        walled(self.document()?).ok_or_else(|| NO_WALL.to_owned())
    }

    /// Accepts `ops` as one edit.
    fn accept(&mut self, ops: Vec<DocOp>) -> Result<(), String> {
        let store = self.store.as_mut().ok_or(NO_STORE)?;
        store
            .accept(&Edit {
                request: Text::from(nucleus::new_uid("request")),
                actor: None,
                ops,
            })
            .map_err(|e| e.to_string())?;
        if store.snapshot_due() {
            store.snapshot().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Accepts `ops` as one user edit: its inverse becomes the newest undo step.
    fn record(&mut self, ops: Vec<DocOp>) -> Result<(), String> {
        let inverse = doc::inverses(&ops);
        self.accept(ops)?;
        if self.undo.len() == UNDO_STEPS {
            self.undo.remove(0);
        }
        self.undo.push(inverse);
        self.redo.clear();
        Ok(())
    }

    /// Replaces the wall with `to` as one user edit.
    fn shape(&mut self, to: Wall) -> Result<(), String> {
        let (slot, from, _) = self.wall()?;
        self.record(vec![DocOp::Shape {
            slot,
            from: Some(from),
            to: Some(to),
        }])
    }

    /// The wall's display surface, as a new triangulation.
    fn surface(&mut self, w: &Wall) -> Result<doc::surface::Surface, String> {
        self.triangulations = self.triangulations.saturating_add(1);
        w.surface(self.triangulations).map_err(|e| e.to_string())
    }

    /// What the readout says.
    pub(crate) fn readout(&self) -> String {
        let Ok((_, w, _)) = self.wall() else {
            return READOUT_READY.to_owned();
        };
        let (triangles, faces) = w
            .surface(1)
            .map_or((0, 0), |s| (s.triangles.len(), s.faces().len()));
        let revision = self
            .store
            .as_ref()
            .map_or_else(String::new, |s| s.revision().short());
        format!(
            "Wall: {} × {} × {} · openings: {} · shading {} · {triangles} triangles on {faces} faces · revision {revision}",
            w.length,
            w.height,
            w.thickness,
            if w.openings.is_empty() {
                "none".to_owned()
            } else {
                w.openings.len().to_string()
            },
            w.appearance.shading.name()
        )
    }

    pub(crate) fn open(&mut self) -> Result<String, String> {
        // The store there is closed first: it holds the folder's lock.
        self.store = None;
        self.undo.clear();
        self.redo.clear();
        if self.dir.exists() {
            std::fs::remove_dir_all(&self.dir).map_err(|e| e.to_string())?;
        }
        let (doc, _) = room_wall();
        let store = ModelStore::create_dir(&self.dir, doc).map_err(|e| e.to_string())?;
        self.store = Some(store);
        let (_, w, _) = self.wall()?;
        let s = self.surface(&w)?;
        Ok(format!(
            "Opened the room's wall: {}; {} triangles.",
            describe(&w),
            s.triangles.len()
        ))
    }

    pub(crate) fn opening(&mut self) -> Result<String, String> {
        let (_, w, _) = self.wall()?;
        let mm = Length::mm;
        let (to, id) = w
            .with_opening(mm(2_000), mm(900), mm(1_000), mm(1_200))
            .map_err(|e| e.to_string())?;
        self.shape(to.clone())?;
        let s = self.surface(&to)?;
        Ok(format!(
            "Made a measured opening (opening {}): 1 m × 1.2 m, 2 m along the wall, its sill 0.9 m up; saved. The front now has {} triangles.",
            id.0,
            s.triangles
                .iter()
                .filter(|t| t.face == face_id(Default::default(), doc::wall::Role::Front))
                .count()
        ))
    }

    pub(crate) fn inspect(&self) -> Result<String, String> {
        let (_, w, pose) = self.wall()?;
        let room = room::with_wall(&w, &pose);
        let mut contents = Contents::new(reach::panels());
        let cam =
            Camera::from_yaw_pitch(room::BEFORE_WALL, std::f32::consts::PI, 0.0, 1.0, 0.5, 1.5);
        contents.frame(&room, &[reach::eye(cam)]);
        let north = contents
            .reach(0, NORTH_PANEL)
            .map_or("unseen", |r| r.name());
        let south = Vec3::new(0.0, -1.0, 0.0);
        let reached = match room.colliders.ray(room::BEHIND_WALL, south, 1_000.0) {
            Some(t) => format!("{:.2} m", t / 100.0),
            None => "beyond the room".to_owned(),
        };
        let s = w.surface(1).map_err(|e| e.to_string())?;
        // A sight line from `from` (room units) along `dir`, in the wall's frame.
        let ahead = |from: DVec3, dir: [f64; 3]| {
            let p = [from.x / 100.0, from.y / 100.0, from.z / 100.0];
            let a = unapply(&pose, p);
            let b = unapply(&pose, [p[0] + dir[0], p[1] + dir[1], p[2] + dir[2]]);
            match hit(&s, a, [b[0] - a[0], b[1] - a[1], b[2] - a[2]]) {
                Some((_, face)) => match role_of(face) {
                    Some((f, r)) if f.0 == 0 => r.name().to_owned(),
                    _ => s.name(face),
                },
                None => "nothing of the wall".to_owned(),
            }
        };
        let beside = |at: DVec3| DVec3::new(230.0, at.y, at.z);
        Ok(format!(
            "Inspected from both rooms: from the first room the north panel is {north}; ahead, {}; beside the opening, {}. From the second room the sight line reaches {reached}; ahead, {}; beside the opening, {}.",
            ahead(room::BEFORE_WALL, [0.0, 1.0, 0.0]),
            ahead(beside(room::BEFORE_WALL), [0.0, 1.0, 0.0]),
            ahead(room::BEHIND_WALL, [0.0, -1.0, 0.0]),
            ahead(beside(room::BEHIND_WALL), [0.0, -1.0, 0.0]),
        ))
    }

    pub(crate) fn lengthen(&mut self) -> Result<String, String> {
        let (_, w, _) = self.wall()?;
        let to = w
            .with_length(Length::mm(4_000))
            .map_err(|e| e.to_string())?;
        let before = self.surface(&w)?;
        let after = self.surface(&to)?;
        self.shape(to.clone())?;
        let kept = before.faces() == after.faces();
        let untouched = w.openings.iter().all(|o| {
            [
                doc::wall::Role::LeftJamb,
                doc::wall::Role::RightJamb,
                doc::wall::Role::Sill,
                doc::wall::Role::Head,
            ]
            .into_iter()
            .all(|r| {
                let f = face_id(o.id, r);
                let of = |s: &doc::surface::Surface| {
                    s.triangles
                        .iter()
                        .filter(|t| t.face == f)
                        .map(|t| t.corners.map(|i| s.vertices[i as usize]))
                        .collect::<Vec<_>>()
                };
                of(&before) == of(&after)
            })
        });
        let (l, h, hz) = (
            to.length.metres(),
            to.height.metres(),
            to.thickness.metres() / 2.0,
        );
        let within = |p: &[f64; 3]| {
            (-1e-9..=l + 1e-9).contains(&p[0])
                && (-1e-9..=h + 1e-9).contains(&p[1])
                && (-hz - 1e-9..=hz + 1e-9).contains(&p[2])
        };
        let inside = after
            .triangles
            .iter()
            .filter(|t| {
                t.corners
                    .iter()
                    .all(|i| within(&after.vertices[*i as usize]))
            })
            .count();
        Ok(format!(
            "Lengthened the wall to 4 m: {} {} faces kept their ids, {}, and {inside} of {} triangles stand inside the {} × {} × {} frame.",
            if kept { "all" } else { "not all" },
            after.faces().len(),
            if untouched {
                "the opening's reveals kept their triangles"
            } else {
                "an opening's reveals changed"
            },
            after.triangles.len(),
            to.length,
            to.height,
            to.thickness
        ))
    }

    pub(crate) fn shade(&mut self) -> Result<String, String> {
        let (_, w, _) = self.wall()?;
        let to = w.with_appearance(Appearance {
            shading: Shading::Smooth,
            ..w.appearance
        });
        let same = to.surface(1) == w.surface(1);
        self.shape(to)?;
        Ok(format!(
            "Shaded the wall smooth: {}.",
            if same {
                "its geometry and face ids are unchanged"
            } else {
                "its geometry changed"
            }
        ))
    }

    pub(crate) fn undo(&mut self) -> Result<String, String> {
        let ops = self.undo.pop().ok_or("Nothing to undo.")?;
        let inverse = doc::inverses(&ops);
        if let Err(e) = self.accept(ops.clone()) {
            self.undo.push(ops);
            return Err(e);
        }
        self.redo.push(inverse);
        let (_, w, _) = self.wall()?;
        Ok(format!("Undid the wall edit: {}.", describe(&w)))
    }

    pub(crate) fn redo(&mut self) -> Result<String, String> {
        let ops = self.redo.pop().ok_or("Nothing to redo.")?;
        let inverse = doc::inverses(&ops);
        if let Err(e) = self.accept(ops.clone()) {
            self.redo.push(ops);
            return Err(e);
        }
        self.undo.push(inverse);
        let (_, w, _) = self.wall()?;
        Ok(format!("Redid the wall edit: {}.", describe(&w)))
    }

    pub(crate) fn reopen(&mut self) -> Result<String, String> {
        // A reopened store starts its undo afresh, as the Scene document's sections do.
        self.store = None;
        self.undo.clear();
        self.redo.clear();
        if !self.dir.join("chunks").is_dir() {
            return Err("Nothing to reopen: open the room's wall first.".to_owned());
        }
        let (store, _) = ModelStore::open_dir(&self.dir).map_err(|e| e.to_string())?;
        self.store = Some(store);
        let (_, w, _) = self.wall()?;
        Ok(format!("Reopened the room's wall: {}.", describe(&w)))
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
    w.set_ext(Rc::new(lince_component_hosts::RoomWallPage(Rc::new(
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
        (OPENING, Step::Opening),
        (INSPECT, Step::Inspect),
        (LENGTHEN, Step::Lengthen),
        (SHADE, Step::Shade),
        (UNDO, Step::Undo),
        (REDO, Step::Redo),
        (REOPEN, Step::Reopen),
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
        .name("lince-room-wall".into())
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
        Step::Opening => e.opening(),
        Step::Inspect => e.inspect(),
        Step::Lengthen => e.lengthen(),
        Step::Shade => e.shade(),
        Step::Undo => e.undo(),
        Step::Redo => e.redo(),
        Step::Reopen => e.reopen(),
    };
    let text = done.unwrap_or_else(|why| why);
    (text, e.readout())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section's sequence, as the case clicks it, on a store in a scratch folder.
    #[test]
    fn the_sequence_opens_inspects_saves_reopens_undoes_and_lengthens() {
        let scratch = tempfile::tempdir().expect("scratch");
        let e = Mutex::new(Exhibit::new(&scratch.path().join(FOLDER)));
        let (text, line) = perform(&e, Step::Open);
        assert!(
            text.starts_with(
                "Opened the room's wall: 3.4 m long, 2.6 m high, 0.3 m thick, no opening, flat shading"
            ),
            "{text}"
        );
        assert!(
            line.starts_with("Wall: 3.4 m × 2.6 m × 0.3 m · openings: none"),
            "{line}"
        );
        let (text, _) = perform(&e, Step::Inspect);
        assert!(
            text.starts_with("Inspected from both rooms: from the first room the north panel is occluded; ahead, Front; beside the opening, Front. From the second room the sight line reaches 1.35 m; ahead, Back; beside the opening, Back."),
            "{text}"
        );
        let (text, line) = perform(&e, Step::Opening);
        assert!(
            text.starts_with("Made a measured opening (opening 1)"),
            "{text}"
        );
        assert!(line.contains("openings: 1"), "{line}");
        let (text, _) = perform(&e, Step::Inspect);
        assert!(
            text.starts_with("Inspected from both rooms: from the first room the north panel is readable; ahead, nothing of the wall; beside the opening, Front. From the second room the sight line reaches 8.20 m; ahead, nothing of the wall; beside the opening, Back."),
            "{text}"
        );
        let (text, _) = perform(&e, Step::Reopen);
        assert!(
            text.starts_with(
                "Reopened the room's wall: 3.4 m long, 2.6 m high, 0.3 m thick, 1 opening (1 m × 1.2 m at 2 m, sill 0.9 m)"
            ),
            "{text}"
        );
        let (text, line) = perform(&e, Step::Undo);
        assert_eq!(text, "Nothing to undo.", "a reopen keeps no undo steps");
        assert!(line.contains("openings: 1"), "{line}");
        let (_, _) = perform(&e, Step::Open);
        perform(&e, Step::Opening);
        let (text, line) = perform(&e, Step::Undo);
        assert!(
            text.starts_with("Undid the wall edit: 3.4 m long"),
            "{text}"
        );
        assert!(text.contains("no opening"), "{text}");
        assert!(line.contains("openings: none"), "{line}");
        let (text, _) = perform(&e, Step::Reopen);
        assert!(text.contains("no opening"), "{text}");
        let (text, _) = perform(&e, Step::Redo);
        assert_eq!(text, "Nothing to redo.", "a reopen keeps no redo steps");
        perform(&e, Step::Opening);
        let (text, line) = perform(&e, Step::Lengthen);
        assert!(
            text.starts_with("Lengthened the wall to 4 m: all 10 faces kept their ids, the opening's reveals kept their triangles, and "),
            "{text}"
        );
        assert!(
            text.contains("inside the 4 m × 2.6 m × 0.3 m frame"),
            "{text}"
        );
        let (inside, total) = {
            let words: Vec<&str> = text.split(' ').collect();
            let at = words.iter().position(|w| *w == "of").expect("of");
            (words[at - 1], words[at + 1])
        };
        assert_eq!(inside, total);
        assert!(
            line.starts_with("Wall: 4 m × 2.6 m × 0.3 m · openings: 1"),
            "{line}"
        );
        let (text, line) = perform(&e, Step::Shade);
        assert_eq!(
            text,
            "Shaded the wall smooth: its geometry and face ids are unchanged."
        );
        assert!(line.contains("shading smooth"), "{line}");
        let (text, _) = perform(&e, Step::Undo);
        assert!(text.contains("flat shading"), "{text}");
        let (text, _) = perform(&e, Step::Redo);
        assert!(text.contains("smooth shading"), "{text}");
    }
}
