//! "Surface mount" of the Scene document inspector (stage 022's laboratory showcase): a Sand
//! placed against the plane chart of a wall's face, on the one store. "Open the wall and a Sand"
//! starts a document holding a wall and a Sand standing just in front of it; the Sand is mounted
//! on the nearest face, moved along the face, carried by the wall when the wall turns, kept at
//! its place on the face when the wall is triangulated again, and left at its last pose, waiting
//! for repair, when the wall is removed. The inspector shows the mount: the support and its face,
//! the two coordinates on the face, the offset along the normal and the side, the turn, the
//! surface revision the chart came from, and the Sand's pose in the root frame.
//!
//! It shows in the Showoff only, as the inspector's other laboratory controls. What it shows is
//! the Program's ([`View`]); the buttons send an [`Action`].

use super::{Command, Cx, MAX_FIELD};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Surface mount";
pub const CLOSE: &str = "Close surface mount";
pub const OPEN_EXAMPLE: &str = "Open the wall and a Sand";
pub const REOPEN: &str = "Reopen the surface mount";
pub const UNDO: &str = "Undo mount edit";
pub const REDO: &str = "Redo mount edit";
pub const MOUNT: &str = "Mount the Sand on the nearest wall face";
pub const AT_AXES: [&str; 2] = ["On the face X (m)", "On the face Y (m)"];
pub const OFFSET: &str = "Offset along the normal (m)";
pub const TURN: &str = "Turn about the normal (°)";
pub const PLACE: &str = "Apply to the mount";
pub const WALL_TURN: &str = "Wall turn about Y (°)";
pub const TURN_WALL: &str = "Turn the wall";
pub const RETRIANGULATE: &str = "Re-triangulate the wall";
pub const REMOVE: &str = "Remove the wall";
pub const PUT_BACK: &str = "Put a new wall where it stood";
pub const REPAIR: &str = "Repair the mount onto the nearest wall face";

pub const OPENED: &str =
    "A mount holds a Sand against the plane of a wall's face, and the wall carries it.";
pub const READY: &str = "Opened a wall and a Sand. Mount the Sand on the wall's nearest face.";
pub const PLACED: &str = "Placed the Sand on the face.";
pub const TURNED: &str = "Turned the wall. The Sand turned with it.";
pub const TURNED_ALONE: &str = "Turned the wall.";
pub const REMOVED: &str = "Removed the wall. The Sand keeps its last pose and waits for repair.";
pub const REMOVED_FREE: &str = "Removed the wall.";
pub const PUT_BACK_DONE: &str = "Placed a new wall where the removed one stood.";
pub const UNDONE: &str = "Undid the mount edit.";
pub const REDONE: &str = "Redid the mount edit.";
pub const NOTHING_TO_UNDO: &str = "No mount edit to undo.";
pub const NOTHING_TO_REDO: &str = "No mount edit to redo.";
pub const NO_STORE: &str = "Open the wall and a Sand first.";
pub const NOTHING_TO_REOPEN: &str = "No surface mount to reopen. Open it first.";
pub const NO_WALL: &str = "Place a wall first.";
pub const NO_SAND: &str = "The Sand is unavailable.";
pub const ALREADY_MOUNTED: &str = "The Sand is mounted already.";
pub const NOT_MOUNTED: &str = "Mount the Sand first.";
pub const NOTHING_TO_REPAIR: &str = "The mount is attached: nothing to repair.";
pub const REPAIR_FIRST: &str = "Repair the mount first.";
pub const NO_FACE: &str = "No wall face holds the Sand's place.";
pub const OFF_THE_FACE: &str = "The Sand would leave the face. Keep it within the face.";
pub const NOT_A_NUMBER: &str = "Type each value as a number.";
pub const NOT_A_DISTANCE: &str = "Type the offset as a distance of 0 or more.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";
pub const REOPENED_FREE: &str = "Reopened the surface mount: the Sand is not mounted.";
pub const REOPENED_WAITING: &str =
    "Reopened the surface mount: the Sand waits for repair at its retained pose.";
pub const NOT_MOUNTED_LINE: &str = "Mount: the Sand is not mounted";
pub const ATTACHED_LINE: &str = "Mount: attached to the face";

/// "Mounted the Sand on face {face} of {wall}."
pub fn mounted(face: &str, wall: &str) -> String {
    format!("Mounted the Sand on face {face} of {wall}.")
}

/// "Re-triangulated the wall: {before} → {after} triangles. The Sand kept its place on face
/// {face}."
pub fn retriangulated(before: usize, after: usize, face: &str) -> String {
    format!(
        "Re-triangulated the wall: {before} → {after} triangles. The Sand kept its place on face {face}."
    )
}

/// Re-triangulated, and the Sand's face has no verified successor.
pub fn retriangulated_lost(before: usize, after: usize, why: &str) -> String {
    format!(
        "Re-triangulated the wall: {before} → {after} triangles. The Sand's face has no verified successor ({why}); it keeps its last pose and waits for repair."
    )
}

/// Re-triangulated with the Sand not on this wall.
pub fn retriangulated_free(before: usize, after: usize) -> String {
    format!("Re-triangulated the wall: {before} → {after} triangles.")
}

/// "Repaired the mount onto face {face} of {wall} from its retained pose."
pub fn repaired(face: &str, wall: &str) -> String {
    format!("Repaired the mount onto face {face} of {wall} from its retained pose.")
}

/// "Reopened the surface mount: the Sand is attached to face {face} of {wall}."
pub fn reopened_attached(face: &str, wall: &str) -> String {
    format!("Reopened the surface mount: the Sand is attached to face {face} of {wall}.")
}

/// The store and the wall's surface.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Store {
    pub placements: usize,
    /// Twelve digits of its revision.
    pub revision: Arc<str>,
    /// Triangles of the wall's surface, and which triangulation it is.
    pub triangles: usize,
    pub triangulation: u64,
}

/// The Sand's mount, as the inspector shows it.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Mounted {
    /// The supporting wall's name, "removed" once it is gone.
    pub support: Arc<str>,
    pub face: Arc<str>,
    /// Metres along the face's two axes.
    pub at: [Arc<str>; 2],
    /// Metres along the normal.
    pub offset: Arc<str>,
    /// "front" or "back".
    pub side: Arc<str>,
    /// Degrees about the normal.
    pub turn: Arc<str>,
    /// The surface revision its chart came from.
    pub revision: u64,
    pub attached: bool,
    /// Why it is not attached.
    pub reason: Option<Arc<str>>,
    /// Its last pose, metres in the root frame.
    pub retained: [Arc<str>; 3],
}

/// What the section shows.
#[derive(Clone, Debug, Default, PartialEq)]
#[derive(serde::Serialize)]
pub struct View {
    pub store: Option<Store>,
    pub mount: Option<Mounted>,
    /// The Sand's place in the root frame, metres.
    pub sand: Option<[Arc<str>; 3]>,
    /// The Record the Sand shows.
    pub content: Option<Arc<str>>,
    /// A wall is placed.
    pub wall: bool,
    /// The wall's turn about Y, degrees.
    pub wall_turn: Arc<str>,
    pub can_undo: bool,
    pub can_redo: bool,
    /// Why the store could not be opened.
    pub note: Option<Arc<str>>,
}

/// What the user asked of the section.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize,serde::Deserialize,schemars::JsonSchema)]
#[serde(tag="op",content="args",rename_all="kebab-case",deny_unknown_fields)]
pub enum Action {
    /// A new store holding the wall and the Sand, in place of the one there.
    Open,
    /// Mounts the Sand on the wall face nearest it, from where it stands.
    Mount,
    /// The mount's coordinates on the face, offset and turn, as typed.
    Place {
        at: [String; 2],
        offset: String,
        turn: String,
    },
    /// The wall's turn about Y, in degrees.
    TurnWall {
        degrees: String,
    },
    Retriangulate,
    Remove,
    PutBack,
    Repair,
    Undo,
    Redo,
    Reopen,
}

/// "Surface mount: {placements} placements · revision {r}".
pub fn store_line(s: &Store) -> String {
    format!(
        "Surface mount: {} placements · revision {}",
        s.placements, s.revision
    )
}

/// "Wall surface: {triangles} triangles · triangulation {n}".
pub fn surface_line(s: &Store) -> String {
    format!(
        "Wall surface: {} triangles · triangulation {}",
        s.triangles, s.triangulation
    )
}

/// "Mount: …": not mounted, attached, or unresolved and why.
pub fn state_line(m: Option<&Mounted>) -> String {
    match m {
        None => NOT_MOUNTED_LINE.into(),
        Some(m) if m.attached => ATTACHED_LINE.into(),
        Some(m) => format!(
            "Mount: unresolved, {}",
            m.reason.as_deref().unwrap_or("waiting for repair")
        ),
    }
}

/// The lines of the mount's details, in order.
pub fn mount_lines(m: &Mounted) -> Vec<String> {
    let mut out = vec![
        format!("Support {} · face {}", m.support, m.face),
        format!("On the face (m) {}, {}", m.at[0], m.at[1]),
        format!("Offset along the normal (m) {} · {} side", m.offset, m.side),
        format!("Turn about the normal (°) {}", m.turn),
        format!("Source revision {}", m.revision),
    ];
    if !m.attached {
        out.push(format!(
            "Retained pose (m) {}, {}, {}",
            m.retained[0], m.retained[1], m.retained[2]
        ));
    }
    out
}

/// "In the root frame (m) x, y, z".
pub fn root_line(at: &[Arc<str>; 3]) -> String {
    format!("In the root frame (m) {}, {}, {}", at[0], at[1], at[2])
}

/// "Content Record {uid}".
pub fn content_line(uid: &str) -> String {
    format!("Content Record {uid}")
}

/// Builds the section under `page`: one button while closed.
pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.mount).unwrap_or(false);
        w.set(st.mount, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, OPEN_EXAMPLE, Command::Mount(Action::Open));
    if let Some(note) = &v.note {
        look::paragraph(w, page, SMALL, MUTED, note);
    }
    let Some(store) = &v.store else {
        cx.button(w, page, REOPEN, Command::Mount(Action::Reopen));
        return;
    };
    look::paragraph(w, page, BODY, INK, &store_line(store));
    look::label(w, page, SMALL, MUTED, &surface_line(store));
    cx.button(w, page, REOPEN, Command::Mount(Action::Reopen));
    if v.can_undo {
        cx.button(w, page, UNDO, Command::Mount(Action::Undo));
    }
    if v.can_redo {
        cx.button(w, page, REDO, Command::Mount(Action::Redo));
    }
    look::label(w, page, BODY, INK, &state_line(v.mount.as_ref()));
    if let Some(m) = &v.mount {
        for line in mount_lines(m) {
            look::label(w, page, SMALL, MUTED, &line);
        }
    }
    if let Some(at) = &v.sand {
        look::label(w, page, SMALL, MUTED, &root_line(at));
    }
    if let Some(uid) = &v.content {
        look::label(w, page, SMALL, MUTED, &content_line(uid));
    }
    if v.wall && v.mount.is_none() {
        cx.button(w, page, MOUNT, Command::Mount(Action::Mount));
    }
    if let Some(m) = v.mount.as_ref().filter(|m| m.attached) {
        let field = |w: &mut World, name: &str, value: &str| {
            look::label(w, page, SMALL, MUTED, name);
            look::input(
                w,
                page,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                name,
                value,
                MAX_FIELD,
            )
        };
        let at = [
            field(w, AT_AXES[0], &*m.at[0]),
            field(w, AT_AXES[1], &*m.at[1]),
        ];
        let offset = field(w, OFFSET, &*m.offset);
        let turn = field(w, TURN, &*m.turn);
        let place = cx.clone();
        look::button(w, page, PLACE, move |w| {
            let action = Action::Place {
                at: at.map(|f| look::field_text(w, f)),
                offset: look::field_text(w, offset),
                turn: look::field_text(w, turn),
            };
            place.send(w, Command::Mount(action));
        });
    }
    if v.wall {
        look::label(w, page, SMALL, MUTED, WALL_TURN);
        let degrees = look::input(
            w,
            page,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            WALL_TURN,
            &v.wall_turn,
            MAX_FIELD,
        );
        let turn = cx.clone();
        look::button(w, page, TURN_WALL, move |w| {
            let degrees = look::field_text(w, degrees);
            turn.send(w, Command::Mount(Action::TurnWall { degrees }));
        });
        cx.button(
            w,
            page,
            RETRIANGULATE,
            Command::Mount(Action::Retriangulate),
        );
        cx.button(w, page, REMOVE, Command::Mount(Action::Remove));
        if v.mount.as_ref().is_some_and(|m| !m.attached) {
            cx.button(w, page, REPAIR, Command::Mount(Action::Repair));
        }
    } else {
        cx.button(w, page, PUT_BACK, Command::Mount(Action::PutBack));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mount_reads_plainly() {
        let m = Mounted {
            support: "Wall 1".into(),
            face: "Front".into(),
            at: ["0.3".into(), "0.2".into()],
            offset: "0.01".into(),
            side: "front".into(),
            turn: "0".into(),
            revision: 1,
            attached: true,
            reason: None,
            retained: ["0.3".into(), "1.2".into(), "-1.94".into()],
        };
        assert_eq!(
            mount_lines(&m),
            [
                "Support Wall 1 · face Front",
                "On the face (m) 0.3, 0.2",
                "Offset along the normal (m) 0.01 · front side",
                "Turn about the normal (°) 0",
                "Source revision 1",
            ]
        );
        assert_eq!(state_line(Some(&m)), ATTACHED_LINE);
        let waiting = Mounted {
            attached: false,
            reason: Some("the support was removed".into()),
            ..m
        };
        assert_eq!(
            state_line(Some(&waiting)),
            "Mount: unresolved, the support was removed"
        );
        assert_eq!(
            mount_lines(&waiting).last().map(String::as_str),
            Some("Retained pose (m) 0.3, 1.2, -1.94")
        );
        assert_eq!(state_line(None), NOT_MOUNTED_LINE);
        assert_eq!(
            retriangulated(12, 192, "Front"),
            "Re-triangulated the wall: 12 → 192 triangles. The Sand kept its place on face Front."
        );
    }
}
