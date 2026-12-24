//! The **Ailuros Project** Castle: one portable `.ailuros` engineering project created, edited,
//! checked, run and saved inside the installed Lince interface (Ailuros Authoring, stage 01).
//!
//! A builder adds this Castle from the store, chooses **New project** or **Open**, seeds one empty
//! valid source with **Add**, keeps **Project** and **Inspector** beside the current work, and
//! saves a revision that another builder can open offline. No terminal, hand-edited manifest,
//! external CAD window or manually assembled archive is needed for any of it.
//!
//! **Never populate a blank design with example parts.** `Add` seeds an empty, valid source for
//! the selected editor and nothing else — a new circuit gets the KiCad project, its root sheet and
//! the project-local library tables, with no components. Examples are offered as deliberate copies
//! under **Open example**, which is a separate press with a separate outcome, so a blank design can
//! never acquire parts a builder did not ask for.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`project`] | The Project panel: revision, unpublished changes, sources, experiments, evidence, deliveries, the save family, `Project contents` |
//! | [`inspector`] | The Inspector: one selection followed across views, each link visited, each missing link explained, and the three separate answers of Behavior |
//! | [`detail`] | Simulation detail: the five independent controls, `Pin`, `Automatic`, `Inherit`, and a simpler behavior accepted as assumed or validated |
//! | [`sheet`] | The sheet editor: place, connect, label, jumper and continuity over the session's sheet graph |
//! | [`connectors`] | Connectors (02): `Define connector` and `Try replacement` at the selected occurrence, its mating frame, contacts and limits as one guarded edit of `assembly/connectors.json` |
//! | [`circuit`] | The Circuit (10): the session's sheet graph and bench graph, bound from its staged sources and compared by terminal identity |
//! | [`bench`] | The workbench: a flat overhead view and a 3D view at physical scale sharing one selection, with a typed equivalent for every drag |
//! | [`board`] | The board editor (11): a board added from the sheet, both faces, a net routed across layers, the cross-section and a pad's sheet pin |
//! | [`assembly`] | The Assembly editor (05): occurrences of the bench, parts and board in one assembly, mates picked in 3D, a joint within its limits, the first collision on a removal path |
//! | [`library`] | The library editor: a new component, its behavior, a draft and a published revision |
//! | [`part`] | The part editor (04): a new part's ordered features previewed with their failed constraints and dependent mounts, accepted as one guarded edit |
//! | [`devices`] | The device binding and its observations (03): `Bind device`, `Replay observations` and the measurement answer of `What supports it?` |
//! | [`structure`] | Project structure (01): the root sheets, sub-sheets and boards of the open revision, read from its staged sources |
//! | [`inventory`] | The authoring-path inventory (01): every path from the Store, the Laboratory and Karma into the model, solver, firmware and export owners, at the level a bundled case proves |
//! | [`requirements`] | Requirements (01): each with its unit, conditions, tolerance, verification method and evidence, traced both ways, its unknowns and conflicts read before a build is accepted |
//! | [`karma`] | The Karma Castle's way in (01): New Ailuros project and Open .ailuros, offered beside Karma |
//! | [`drafts`] | Drafts and recovery (Authoring): each session's journal in a home of its own under the data directory, and Recover draft after a crash |
//! | [`unpack`] | Unpacked working folders (01): a revision unpacked into a granted folder against what it holds, and such a folder opened as the project |
//! | [`superseded`] | Results that arrived after their inputs moved on: kept by every landing, shown by Inspect against their own inputs |
//! | [`units`] | Physical units (01): the serialized unit installed at the selected placement, its calibration, wear and history, each a guarded scene edit |
//! | [`placements`] | `Place in Workspace` as scene edits (01): each copy a placement of one shared design revision, published as one guarded edit and saved in `assembly/scene.json` |
//! | [`members`] | `Edit in IDE`: the selected source opened as an IDE tab with no file grant, its saves staged in the session, the tab following the one selection |
//! | [`firmware`] | Rust firmware (14): `Add Rust firmware` on the selected controller, its target and pin map, and its five results shown apart |
//! | [`tools`] | The Tools view and the composed [`Jobs`](lince_ailuros_project::jobs::Jobs) runner; a clean installation reports every external job unavailable |
//! | [`jobs`] | `Check`, `Run`, `Start run` and `Stop` rendered: a plan before anything starts, and a failure shown beside the last valid result |
//!
//! **What is shared and what is this view's own.** The session lives in a [`Sessions`] World
//! extension keyed by [`ProjectId`], so several placed Castles observe one project: opening another
//! view clones that `Rc` and adds one subscription, and adds no project import, solver, worker or
//! device lease of its own. One selection is shared across the 2D, 3D, IDE and timeline views of a
//! session ([`Shared::selection`]), never one per view. What a view keeps of its own — the grant
//! source of the archive it opened, its selection, its pinned comparison and its panel — is saved
//! under one versioned settings key ([`KEY`]); never a path, never a journal handle.
//!
//! **One bench per session.** The experiment, its one solve and the run in flight live in the
//! session's [`bench::Work`] ([`crate::driver::experiment::view::Bench`]), made once when the
//! session opens; each view mounts controls and labels over it. A second view — `Join` on a
//! project open here, or `Open` on the snapshot already open — attaches to the same session
//! without reading the archive into a second one, and `Session views`, `Project imports` and
//! `Bench solves` say so.
//!
//! **Closing a view releases its subscriptions and deletes no project data** ([`forget`]). The
//! session's continuing work — a job, the bench run, the room's lamps — has one explicit owner,
//! the view that started it ([`Shared::owner`]). When that view closes, the next view of the
//! session owns it and says so. When the last view closes, the session itself owns it: a notice
//! names it with a `Stop orphaned work` button, and a view placed later can `Join` the project,
//! see `Continuing work` and press `Stop` (or `Pause` for the room).

mod acceptance;
pub(super) mod sample_archive;
mod endurance;
mod logic;
mod assembly;
mod bench;
mod board;
pub(crate) mod circuit;
mod connectors;
mod delivery;
mod detail;
pub(crate) mod devices;
mod drafts;
mod erc;
mod firmware;
mod inspector;
mod inventory;
mod jobs;
pub(crate) mod karma;
pub(crate) mod convert;
pub(crate) mod kicad;
pub(crate) mod workload;
pub(crate) mod lamps;
mod library;
#[cfg(test)]
pub(crate) use library::test_linear_track;
mod members;
pub(crate) mod operating;
pub(crate) mod kept;
mod openness;
pub(crate) mod opening;
mod part;
pub(crate) mod studies;
mod placements;
mod power;
mod project;
mod requirements;
mod sheet;
mod status;
mod structure;
mod system;
pub(crate) mod superseded;
mod tools;
pub(crate) mod unpack;
mod units;
mod placement_keys;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{FileMode, FileScope, ItemId};
use lince_content::world::{ShellEvent, World};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
use serde::{Deserialize, Serialize};

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::{Archive, Package};
use lince_ailuros_package::write::{Interrupt, Receipt};
use lince_ailuros_project::objects::{self, Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Seed, Session};
use lince_ailuros_project::{Error, ProjectId};

use crate::store::{ComponentKinds, Entry};

/// The store's entry.
pub const ENTRY: Entry = Entry {
    kind: "workspace.ailuros_project",
    name: "Ailuros Project",
    description: "Create, edit, check and save one portable .ailuros engineering project: parts, sheets, protoboard, experiments and deliveries.",
    size: [1120., 860.],
    group: StoreGroup::Castles,
};

/// The Ailuros Project on the component seam.
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget,
    starting: |_| vec![],
    seeded: "workspace.ailuros_project.seeded",
    seed_ops: |_, _| vec![],
};

/// The one versioned settings key a view saves under.
const KEY: &str = "ailuros.project.v1";

/// The most bytes a `.ailuros` archive may expand to as this Castle reads it. The package reader
/// counts the bytes it actually streams, so a container that claims less is still refused here.
const MAX_ARCHIVE: u64 = 64 * 1024 * 1024;

/// The divider example the plan publishes (`institute/trails/final/ailuros/examples/Divider.ailuros`),
/// carried in the binary: **Open example** reads no file and needs no source tree.
const EXAMPLE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
));

/// The embedded example archive's bytes: an asset the driver digests for a measurement's record.
pub(crate) fn example_bytes() -> &'static [u8] {
    EXAMPLE
}

/// What the example is called where a refusal names it.
const EXAMPLE_NAME: &str = "Divider.ailuros";
pub(super) const STUDY_EXAMPLE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider-study.ailuros"
));

/// The name a copy of the example takes when none was typed.
const EXAMPLE_COPY: &str = "Divider example copy";

/// What a view says when it has no project yet. `Project revision` is never blank, and never
/// claims a revision a draft does not have.
const NO_PROJECT: &str = "unsaved draft · no project opened";

/// The project identity the mounted views are given before one is opened. Never empty: an empty
/// identity is refused by `ObjectRef::new`, and a placeholder that reads as one is clearer than a
/// refusal nobody asked for.
const NO_PROJECT_ID: &str = "no project opened";

/// The event a driven case emits to ask for a room of copies, with the count as its payload.
///
/// It is a read-only affordance that sits outside the edit path: it makes copies through
/// [`duplicate`], the same function `Place in Workspace` calls, so a case can never reach a
/// shortcut a builder cannot.
const ROOM: &str = "ailuros-room";

/// The title of the background Castle a mixed measurement places (`drive --temperature mixed`):
/// its room is furnished only by [`BACKGROUND_ROOM`], and a case's own [`ROOM`] never reaches it.
pub(crate) const BACKGROUND: &str = "Ailuros Background Room";

/// The event that furnishes the background Castle's room, and only it.
const BACKGROUND_ROOM: &str = "ailuros-background-room";

/// Places the background Castle under its own title.
pub(crate) fn place_background(w: &mut World) -> bool {
    crate::store::add_item_titled(w, ENTRY.kind, BACKGROUND)
}

/// Whether `item` is the background Castle.
fn is_background(w: &World, item: ItemId) -> bool {
    w.items.get(&item).is_some_and(|it| &*it.title == BACKGROUND)
}

/// The events a driven case emits to hold every bench run at its start and to release the held
/// runs, so a run is still in flight while the case closes views. Outside the edit path: a held
/// run computes exactly what it would have, only later.
const HOLD_RUNS: &str = "ailuros-hold-run";
const RELEASE_RUNS: &str = "ailuros-release-run";

/// The button that takes this Castle out of the workspace, named as every Castle names it.
const REMOVE: &str = "Remove this Castle from the workspace";

/// The notice's button that stops what a session keeps going with no view.
const STOP_ORPHANED: &str = "Stop orphaned work";

/// The most copies one room may hold, so a mistyped count cannot exhaust memory.
const MAX_COPIES: u64 = 4096;

/// The copies placed in the Workspace: one shared definition and one placement per copy.
///
/// There are never 256 descriptors inside one placement: the copies are 256 placements of one
/// definition, and each keeps its own transition count and its own explicit override, so changing
/// one copy's policy leaves every other copy alone.
#[derive(Default)]
pub(crate) struct Room {
    /// The one definition every copy shares.
    pub(crate) definition: Option<ObjectRef>,
    /// One placement per copy, each a distinct slot.
    pub(crate) placements: Vec<ObjectRef>,
    /// The private state of each copy: its own transition count and whether it holds an explicit
    /// override of its own.
    pub(crate) state: BTreeMap<String, (u32, bool)>,
    /// Whether the room's behavior is pinned to the timed light (`Use simpler behavior`): a copy
    /// placed from then on starts timed, and one entered in detail holds an override of its own.
    pub(crate) timed: bool,
    /// The placements Undo took back, newest last, for Redo to place again
    /// ([`lamps::follow`]). A new placement edit discards them, as it discards Redo.
    pub(crate) retired: Vec<ObjectRef>,
}

/// Places `count` more copies of the current definition, sharing it and keeping private state.
///
/// This is the whole of how a copy is made here. `Place in Workspace` calls it with one, and the
/// [`ROOM`] event calls it with the count a case asked for; there is no second path.
pub(crate) fn duplicate(w: &mut World, shared: &Rc<Shared>, count: u64) -> String {
    let count = count.min(MAX_COPIES);
    if count == 0 {
        return "No copy was placed: the count is zero".to_owned();
    }
    if let Err(why) = lamps::sheet::current(w, shared) {
        return format!("No copy was placed · {why}");
    }
    let timed = shared.work.room.borrow().timed;
    // Each copy is one lamp, made before its placement, so the room's placements and its lamps
    // keep the same order. Every lamp is made first and the scene edit is sent only when all of
    // them were: a refused lamp leaves no placement in the design, and a refused scene edit
    // leaves no lamp without a copy.
    let before = {
        let mut lamps = shared.work.lamps.borrow_mut();
        let before = lamps.len();
        if let Err(why) = lamps.place_batch(lamps::now(shared), timed, count) {
            return format!("No copy was placed: {why}");
        }
        before
    };
    // The placements: one guarded scene edit of the session's design, every copy a placement of
    // one shared definition (`placements::place_copies`).
    let (definition, placed) = match placements::place_copies(shared, "Lamp", count) {
        Ok(placed) => placed,
        Err(why) => {
            shared.work.lamps.borrow_mut().retire_from(before);
            return why;
        }
    };
    {
        let mut room = shared.work.room.borrow_mut();
        room.definition = Some(definition);
        room.retired.clear();
        for placement in placed {
            if let ObjectKey::Placement(slot) = &placement.key {
                room.state.insert(slot.to_string(), (0, false));
            }
            room.placements.push(placement);
        }
    }
    lamps::run(w, shared);
    shared.changed(w);
    let room = shared.work.room.borrow();
    format!(
        "{} copy(ies) placed, {} · all share {} · each keeps its own transition count and its own \
         override, so changing one copy's policy leaves every other copy alone · the path back to \
         the assembly and its bench is kept",
        room.placements.len(),
        if timed {
            "the new ones on the room's timed light"
        } else {
            "the new ones solved in detail"
        },
        room.definition
            .as_ref()
            .map(describe)
            .unwrap_or_else(|| "no definition".to_owned())
    )
}

/// The [`ROOM`] event arrived: the copies go into the project this Workspace has open. With
/// `background`, [`BACKGROUND_ROOM`] arrived and they go into the background Castle's project;
/// otherwise the background Castle is never chosen.
fn furnish(w: &mut World, count: u64, background: bool) {
    let Some(sessions) = w.ext::<Sessions>() else {
        return;
    };
    let views: Vec<Rc<Castle>> = sessions.views.borrow().iter().cloned().collect();
    let found: Option<Rc<Castle>> = views
        .into_iter()
        .find(|v| !v.gone.get() && v.is_attached() && is_background(w, v.item) == background);
    let attached = found.and_then(|v| v.shared(w).map(|s| (v, s)));
    let Some((view, shared)) = attached else {
        w.notices.push(Arc::from(
            "No Ailuros Project view has a project open, so there is nothing to place copies of.",
        ));
        return;
    };
    let said = duplicate(w, &shared, count);
    view.say(w, said);
}

pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != ENTRY.kind {
        return false;
    }
    open(w, item, title, settings, pid);
    true
}

/// Items removed: each one's view releases its subscriptions, and nothing of the project itself is
/// deleted.
///
/// The session stays in [`Sessions`] under its [`ProjectId`], so reopening a view of the same
/// project attaches to the same draft, journal head and pending jobs rather than importing it
/// again. What the session keeps going changes owner as [`let_go`] says: to the next view of the
/// session, or, with none left, to the session itself with a notice that can stop it.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(sessions) = w.ext::<Sessions>() else {
        return;
    };
    let gone: Vec<Rc<Castle>> = sessions
        .views
        .borrow()
        .iter()
        .filter(|view| items.contains(&view.item))
        .cloned()
        .collect();
    sessions
        .views
        .borrow_mut()
        .retain(|view| !items.contains(&view.item));
    sessions
        .rows
        .borrow_mut()
        .retain(|(item, _, _)| !items.contains(item));
    for view in gone {
        view.gone.set(true);
        view.external.reset();
        // The subscription this view opened on the device list, and nothing else.
        if let Some(sub) = view.devices.take() {
            lince_life::form::close_rows(w, sub);
        }
        // A `.ailuros` granted to an editor and offered here, with no choice made: the way back to
        // text goes with the last view that offered it.
        let pending = view.kept.borrow().pending.clone();
        if let Some(place) = pending
            && !sessions
                .views
                .borrow()
                .iter()
                .any(|other| other.kept.borrow().pending.as_deref() == Some(place.as_str()))
        {
            sessions.as_text.borrow_mut().remove(&place);
        }
        let_go(w, &view);
    }
}

/// `view` lets go of the project it observes: its session subscription is released and nothing of
/// the project is deleted.
///
/// When `view` owned the session's continuing work ([`continuing`]), the next view of the same
/// session owns it now and says what stops it. With no view left, the session owns it: a notice
/// names it, says how many views are still attached (none) and offers a button that stops it.
fn let_go(w: &mut World, view: &Rc<Castle>) {
    if let Some(subscription) = view.subscription.borrow_mut().take() {
        subscription.release();
    }
    let held = view.shared.borrow().clone();
    view.attach(w, None);
    let Some(shared) = held else {
        return;
    };
    shared.changed(w);
    if shared.owner.get() != Some(view.item) {
        return;
    }
    let heir: Option<Rc<Castle>> = {
        let sessions = sessions(w);
        let views = sessions.views.borrow();
        let found = views
            .iter()
            .find(|other| {
                other.item != view.item
                    && !other.gone.get()
                    && other
                        .shared
                        .borrow()
                        .as_ref()
                        .is_some_and(|s| Rc::ptr_eq(s, &shared))
            })
            .cloned();
        found
    };
    let going = continuing(&shared);
    if going.is_empty() {
        shared.owner.set(heir.as_ref().map(|h| h.item));
        return;
    }
    let what = going.join(" and ");
    match heir {
        Some(heir) => {
            shared.owner.set(Some(heir.item));
            shared.changed(w);
            heir.say(
                w,
                format!(
                    "The view that owned {what} closed. This view owns it now: {} ends it.",
                    stops(&shared)
                ),
            );
        }
        None => {
            shared.owner.set(None);
            shared.changed(w);
            orphaned(w, &shared, &what);
        }
    }
}

/// What `shared` keeps going whether or not a view shows it: a session job, the bench run and the
/// room's lamps while their clock has a wake-up due, each named.
pub(crate) fn continuing(shared: &Shared) -> Vec<String> {
    let mut going = Vec::new();
    if let Some(running) = shared.running.borrow().as_ref() {
        going.push(format!("the {} job", running.kind));
    }
    if shared.work.experiment.is_running() {
        going.push("the bench run".to_owned());
    }
    if shared.work.wake.get().is_some() {
        going.push(format!(
            "the room of {} lamp(s)",
            shared.work.room.borrow().placements.len()
        ));
    }
    going
}

/// The controls that end what [`continuing`] names: `Stop` for a job or the bench run, `Pause` for
/// the room's clock.
fn stops(shared: &Shared) -> String {
    let mut how: Vec<&str> = Vec::new();
    if shared.running.borrow().is_some() || shared.work.experiment.is_running() {
        how.push("Stop");
    }
    if shared.work.wake.get().is_some() {
        how.push("Pause");
    }
    if how.is_empty() {
        "nothing".to_owned()
    } else {
        how.join(" and ")
    }
}

/// Ends everything `shared` keeps going and says what it ended: the session job through its runner,
/// the bench run by its serial, and the room by pausing its clock.
fn stop_all(w: &mut World, shared: &Rc<Shared>) -> String {
    let mut ended: Vec<String> = Vec::new();
    let job = shared.running.borrow_mut().take();
    if let Some(running) = job {
        let runner = tools::runner(w);
        let stopped = shared
            .session
            .borrow_mut()
            .stop_with(&running, runner.as_ref());
        tools::stopped(w, shared, &running);
        ended.push(match stopped {
            Ok(()) => format!("the {} job", running.kind),
            Err(e) => format!("the {} job (its runner said: {e})", running.kind),
        });
    }
    if shared.work.experiment.is_running() {
        shared.work.experiment.stop(w);
        ended.push("the bench run".to_owned());
    }
    if shared.work.wake.get().is_some() {
        ended.push(match lamps::pause(w, shared) {
            Ok(()) => "the room's clock".to_owned(),
            Err(why) => format!("the room's clock at the last solved instant ({why})"),
        });
    }
    shared.changed(w);
    let display = shared.session.borrow().display().to_owned();
    if ended.is_empty() {
        format!("Nothing of project {display} was still going.")
    } else {
        format!(
            "Stopped {} of project {display}. Nothing is adopted from a stopped run.",
            ended.join(" and ")
        )
    }
}

/// The last view of `shared` closed while `what` goes on: the session owns it, and a notice names
/// it with the button that stops it and the way back to it through `Join`.
fn orphaned(w: &mut World, shared: &Rc<Shared>, what: &str) {
    let (display, views) = {
        let session = shared.session.borrow();
        (session.display().to_owned(), session.views())
    };
    let line = format!(
        "{what} of project {display} keeps going with no view · {views} view(s) attached · its \
         session owns it now. Press {STOP_ORPHANED}, or place an Ailuros Project Castle, press \
         Join {display} and use {}.",
        stops(shared)
    );
    let held = shared.clone();
    crate::notice::offer(
        w,
        Arc::from(line),
        STOP_ORPHANED,
        Rc::new(move |w: &mut World| {
            let said = stop_all(w, &held);
            w.notices.push(Arc::from(said));
        }),
    );
}

/// A case's `emit "ailuros-hold-run"` (`hold`) or `emit "ailuros-release-run"`: every open
/// session's bench holds its runs at their start, or lets the held ones go. Nothing is computed or
/// written here.
fn hold_runs(w: &mut World, hold: bool) {
    // KiCad checks are dispatched off the bench: they hold at their start the same way.
    tools::hold_checks(hold);
    let Some(sessions) = w.ext::<Sessions>() else {
        return;
    };
    let all: Vec<Rc<Shared>> = sessions.shared.borrow().values().cloned().collect();
    for shared in all {
        if hold {
            shared.work.experiment.hold_runs();
        } else {
            shared.work.experiment.release();
        }
    }
}

/// Every opened project, shared by every view of it (`World::set_ext`).
///
/// `open` is the session itself, the one thing a second view must not duplicate. `shared` is what
/// the views of a session share besides it — the one selection, the pinned comparison, the
/// destination grant and the run that outlives a view — and `views` is the placed Castles, each
/// holding its own panel and its own saved settings.
pub(crate) struct Sessions {
    open: RefCell<BTreeMap<ProjectId, Rc<RefCell<Session>>>>,
    shared: RefCell<BTreeMap<ProjectId, Rc<Shared>>>,
    views: RefCell<Vec<Rc<Castle>>>,
    /// Which view asked the picker for what, so an answer reaches the view that asked.
    asking: RefCell<Vec<(ItemId, Ask)>>,
    /// Whether the picker answers are already heard for this World.
    listening: Cell<bool>,
    /// The writer fault a driven case armed for the next `Save revision`, outside the edit path:
    /// the save it stops writes nothing to the destination ([`arm`]).
    interrupt: Cell<Option<Interrupt>>,
    /// What the next Castle placed from another entry does first ([`place_from`]): taken by the
    /// first view that opens with nothing to reopen.
    arriving: Cell<Option<Arrival>>,
    /// Moves each time a session opens here, so every view's `Join` buttons list it.
    listed: Signal<u64>,
    /// For a `.ailuros` granted to a code editor or an IDE and offered here first: what opens it
    /// as text in that editor, by the granted place, until the view's choice is made
    /// ([`keep_as_text`]).
    as_text: RefCell<BTreeMap<String, lince_components::editor::AsText>>,
    /// The focusable row of each object a view lists, by the object's text: where `Go to
    /// selection` moves the focus ([`object_row`], [`go_to_selection`]).
    rows: RefCell<Vec<(ItemId, String, NodeIdx)>>,
}

/// A clean close: the program lets go of its sessions. A draft whose every edit is in an
/// archive, with no save in progress, has nothing to recover, so its home goes
/// ([`drafts::closed`]). A crash runs none of this, so its homes stay for `Recover draft`.
impl Drop for Sessions {
    fn drop(&mut self) {
        for session in self.open.borrow().values() {
            if let Ok(session) = session.try_borrow() {
                drafts::closed(&session);
            }
        }
    }
}

/// What a view asked the file picker for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// A read grant over an existing `.ailuros`.
    OpenProject,
    /// A read grant over a recording, replayed into a consumer that cannot act.
    Replay,
    /// A write grant for the next saved revision.
    SaveRevision,
    /// A write grant for a byte-for-byte copy of the saved snapshot.
    SaveCopy,
    /// A fresh create grant for an independently rebuilt, filtered copy.
    ShareProject { attachment: u64, generation: u64, bundle: bool },
    /// A write grant for an earlier revision exported as its own archive
    /// ([`Shared::exporting`] names which).
    ExportRevision,
    /// A read and write grant over the existing file a recovered draft's save was going to: it is
    /// read to reconcile that save, then replaced by the next one.
    Reconcile,
    /// A write grant over the folder the selected controller's firmware is exported into.
    ExportFolder,
    /// A user-chosen destination for the frozen numeric study and its metadata.
    StudyFolder,
    /// A read grant over a parts library folder (personal, project or supplier).
    PartsLibrary,
    /// A read and write grant over the folder a revision is unpacked into
    /// ([`Shared::unpacking`] names which).
    UnpackFolder,
    ModuleDestination,
    /// A read grant over a folder a project was unpacked into, opened as that project.
    OpenFolder,
    /// A read grant over a KiCad project's folder, captured into `electronics/`
    /// ([`Shared::capturing`] names its `.kicad_pro`).
    KicadFolder,
    /// A read grant over a schema 1 design (`.json`), previewed as a KiCad project
    /// ([`convert`]).
    Schema1,
    BehaviorModel { attachment: u64, turn: u64 },
    ExternalModel { attachment: u64, request: u64 },
    /// A read grant over the local installation of an external tool (the Tools view): the program
    /// is named by that grant, never by a typed path.
    Installation(&'static str),
}

/// What every view of one project shares.
pub(crate) struct Shared {
    pub(crate) project: ProjectId,
    /// The session itself: the same `Rc` [`Sessions::open`] holds, cloned by every view.
    pub(crate) session: Rc<RefCell<Session>>,
    /// One selection across the 2D, 3D, IDE and timeline views. Not one per view.
    pub(crate) selection: RefCell<Option<ObjectRef>>,
    /// The second view pinned beside the selection, for comparing them.
    pub(crate) pinned: RefCell<Option<ObjectRef>>,
    /// Bumped whenever anything every view reads changes, so each view's labels follow.
    pub(crate) turn: Signal<u64>,
    /// The run going now, and the view that started it. `None` owner with a `Some` run is a run
    /// the session owns after its last view closed.
    pub(crate) running: RefCell<Option<lince_ailuros_project::jobs::Running>>,
    /// A saved comparison is not a repeat made in this installation.
    replay: RefCell<tools::replay::Here>,
    /// The view that owns what the session keeps going ([`continuing`]). The session's bench
    /// shares this cell, so `Start run` makes the pressing view the owner; [`let_go`] hands it on.
    pub(crate) owner: Rc<Cell<Option<ItemId>>>,
    /// How many sessions were built for this project in this program: one, however many views
    /// show it. A second view joins; it never reads the archive into a session of its own.
    pub(crate) imports: Cell<u64>,
    /// Where the next revision is written: the grant's source, never a path.
    pub(crate) destination: RefCell<Option<Arc<str>>>,
    /// The destination's last accepted stamp, so a concurrent external edit is refused rather than
    /// overwritten.
    pub(crate) stamp: Cell<Option<u64>>,
    /// Where a snapshot is staged before it is published through the write grant.
    pub(crate) staging: RefCell<Option<tempfile::TempDir>>,
    /// The receipt of the last revision the destination accepted through its grant: what a
    /// reconciliation after an interrupted save compares the destination against.
    pub(crate) accepted: RefCell<Option<Receipt>>,
    /// One grant write can be in flight. Interrupted or refused snapshots can
    /// remain pending after that write has finished.
    pub(crate) publishing: Cell<bool>,
    /// The receipt of a save staged and not yet accepted by the destination.
    pub(crate) pending: RefCell<Option<Receipt>>,
    /// Whether [`Shared::pending`] is a copy's: a copy's receipt is never adopted, because a copy
    /// does not move the session's revision.
    pub(crate) pending_copy: Cell<bool>,
    /// The bench, sheet, library and detail state of this project, shared by its views.
    pub(crate) work: bench::Work,
    /// Simulated CPUs and checkpoints live only in this open project.
    firmware_runs: RefCell<firmware::on_circuit::Runs>,
    knob: Rc<firmware::knob::Knob>,
    /// The session's one source of KiCad identities ([`identities`]), made at its first use.
    pub(crate) minting: RefCell<Option<lince_ecad::kicad::Identities>>,
    /// The revision `Export revision` asked a write grant for, until the grant arrives.
    pub(crate) exporting: RefCell<Option<lince_ailuros_project::RevisionId>>,
    /// The save a recovered draft had in progress, until `Reconcile` has compared the
    /// destination with it: no save asks for a place meanwhile ([`drafts`]).
    pub(crate) unreconciled: RefCell<Option<String>>,
    /// What the opened snapshot needs that this build cannot offer, each with its reason
    /// (`Inventory::unavailable`), shown as `Unavailable on open`.
    pub(crate) unavailable: RefCell<Vec<String>>,
    /// The revision `Unpack revision to folder…` asked a folder grant for, until it arrives.
    pub(crate) unpacking: RefCell<Option<lince_ailuros_project::RevisionId>>,
    /// The `.kicad_pro` `Open KiCad project` asked a folder grant for, until it arrives.
    pub(crate) capturing: RefCell<Option<String>>,
    /// What the last KiCad capture took, left out and can only read, as `KiCad capture` shows it.
    pub(crate) captured: RefCell<Option<String>>,
    /// The files a refused unpack found changed outside Lince, until each is chosen.
    pub(crate) conflicts: RefCell<Option<unpack::Conflicts>>,
    /// The schema 1 design `Convert schema 1 design…` is previewing, with its answers so far.
    pub(crate) converting: RefCell<Option<convert::Converting>>,
}

impl Shared {
    /// Everything that reads this session is told to read it again.
    pub(crate) fn changed(&self, w: &mut World) {
        // Counted at the owner, one add per published change (`workload`).
        workload::event();
        devices::leases::reconcile(w, self);
        devices::calibrate::desk::check(w, self);
        lamps::watch(w, self);
        let n = w.peek(self.turn).unwrap_or(0);
        w.set(self.turn, n.wrapping_add(1));
    }

    /// The selection now, read without tracking anything.
    pub(crate) fn selected(&self) -> Option<ObjectRef> {
        self.selection.borrow().clone()
    }

    /// Selects `object` for every view of this session.
    pub(crate) fn select(&self, w: &mut World, object: Option<ObjectRef>) {
        if let Some(selected) = &object {
            self.firmware_runs.borrow_mut().select(selected);
        }
        *self.selection.borrow_mut() = object;
        self.changed(w);
    }
}

/// One placed Castle.
pub(crate) struct Castle {
    pub(crate) item: ItemId,
    /// The session this view observes, once a project is open. Attaching clones the `Rc` of a
    /// project already open: a second view adds no import, solver, worker or device lease.
    shared: RefCell<Option<Rc<Shared>>>,
    /// Moves each time this view attaches to a project or lets one go. Every label and effect reads
    /// the shared state through [`Castle::shared`], which tracks this, so a label drawn before a
    /// project opened answers for the project once one is.
    attached: Signal<u64>,
    /// The panel this view shows, saved in its settings.
    pub(crate) tab: Signal<u8>,
    /// Whether the editor groups are shown beside Project and the Inspector. On a narrow display a
    /// second press of `Inspector` folds them away and `Show controls` brings them back; the
    /// selection lives in the session, so neither loses it.
    pub(crate) expanded: Signal<bool>,
    /// The inventory item under review in this view. Selecting a result
    /// to cite as evidence should not erase the dependency it is for.
    reviewing: RefCell<Option<(ProjectId, String)>>,
    /// What this view last said about a command of its own.
    pub(crate) notice: Signal<Arc<str>>,
    /// What this view saves.
    pub(crate) kept: RefCell<Kept>,
    /// This view's subscription to the session's edits, as the session itself counts them. Holding
    /// it is the whole of what "another view" costs: no project import, no solver, no worker and no
    /// device lease. Releasing it is the whole of what closing one costs.
    pub(crate) subscription: RefCell<Option<lince_ailuros_project::session::View>>,
    /// The Karma device list this view opened, if it opened one.
    pub(crate) devices: Cell<Option<lince_content::bus::SubId>>,
    pub(crate) gone: Cell<bool>,
    /// Where the focus was when `Go to selection` moved it: Escape on a row gives it back.
    pub(crate) back: Cell<Option<NodeIdx>>,
    study_export: RefCell<Option<studies::export::Transfer>>,
    external: power::experiment::external::State,
    standalone_knob: Rc<firmware::knob::Knob>,
}

impl Castle {
    /// Says `message` in this view's own notice line.
    pub(crate) fn say(&self, w: &mut World, message: impl Into<Arc<str>>) {
        w.set(self.notice, message.into());
    }

    /// The shared state, when a project is open in this view, read so that whoever asks runs
    /// again when this view attaches to another project or to none.
    pub(crate) fn shared(&self, w: &mut World) -> Option<Rc<Shared>> {
        let _ = w.get(self.attached);
        self.shared.borrow().clone()
    }

    /// Whether a project is open in this view, read without tracking anything.
    pub(crate) fn is_attached(&self) -> bool {
        self.shared.borrow().is_some()
    }

    /// Attaches this view to `shared`, or to nothing, and tells every reader.
    fn attach(&self, w: &mut World, shared: Option<Rc<Shared>>) {
        if self.shared.borrow().as_ref().is_some_and(|old|
            shared.as_ref().is_none_or(|new| !Rc::ptr_eq(old, new))) {
            devices::detach(w, self.item);
        }
        self.external.reset();
        *self.shared.borrow_mut() = shared;
        let n = w.peek(self.attached).unwrap_or(0);
        w.set(self.attached, n.wrapping_add(1));
    }
}

/// What one view keeps of its own, under [`KEY`].
///
/// The grant source of the archive, the selection, the pinned comparison and the panel. Never a
/// path, never a journal handle: a reopened view asks the same grant for the same bytes, and a
/// grant that is gone is reported rather than guessed at.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Kept {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    /// A granted place the explorer or a drop offered, not yet opened: the Castle asks whether to
    /// open it as a project or as text rather than deciding for the builder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection: Option<Saved>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pinned: Option<Saved>,
    /// The selection and the pinned comparison in their one text form
    /// ([`ObjectRef::to_text`]), which carries occurrence paths and scene ids. `selection` and
    /// `pinned` are only read, from settings written before this form existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compared: Option<String>,
    #[serde(default)]
    tab: u8,
}

/// A selection as settings hold it: the project, the discipline and the object key's own kind with
/// its identity components, exactly as [`ObjectKey::components`] gives them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Saved {
    project: String,
    discipline: String,
    kind: String,
    parts: Vec<(String, String)>,
}

impl Saved {
    /// The reference this describes, or why it cannot be rebuilt.
    fn object(&self) -> Result<ObjectRef, String> {
        let discipline = objects::DISCIPLINES
            .into_iter()
            .find(|d| d.id() == self.discipline)
            .ok_or_else(|| format!("{} is not one of the eleven disciplines", self.discipline))?;
        let part = |field: &str| -> Result<String, String> {
            self.parts
                .iter()
                .find(|(name, _)| name == field)
                .map(|(_, value)| value.clone())
                .ok_or_else(|| format!("a saved {} selection has no {field}", self.kind))
        };
        let key = match self.kind.as_str() {
            "sheet-pin" => ObjectKey::SheetPin {
                sheet_path: part("sheet_path")?,
                symbol: part("symbol")?,
                pin: part("pin")?,
            },
            "board-pad" => ObjectKey::BoardPad {
                board: part("board")?,
                footprint: part("footprint")?,
                pad: part("pad")?,
            },
            "contact" => ObjectKey::Contact {
                hole: part("hole")?,
            },
            "unit" => ObjectKey::Unit {
                serial: part("serial")?,
            },
            "port" => ObjectKey::Port {
                occurrence: part("occurrence")?,
                port: part("port")?,
            },
            "source" => ObjectKey::Source {
                path: part("path")?,
            },
            "experiment" => ObjectKey::Experiment { id: part("id")? },
            "result" => ObjectKey::Result {
                experiment: part("experiment")?,
                digest: part("digest")?,
            },
            "dependency" => ObjectKey::Dependency { id: part("id")? },
            "criterion" => ObjectKey::Criterion {
                requirement: part("requirement")?,
                criterion: part("criterion")?,
            },
            "conductor" => ObjectKey::Conductor {
                part: part("part")?,
            },
            "copper" => ObjectKey::Copper {
                board: part("board")?,
                uuid: part("uuid")?,
            },
            other => {
                return Err(format!(
                    "a {other} selection names a scene identity, which settings do not carry"
                ));
            }
        };
        ObjectRef::new(ProjectId(self.project.clone()), Vec::new(), discipline, key)
            .map_err(|e| e.to_string())
    }
}

impl Kept {
    fn read(settings: &[(Text, Value)]) -> Kept {
        settings
            .iter()
            .find_map(|(k, v)| match v {
                Value::Text(text) if &**k == KEY => serde_json::from_str::<Kept>(text).ok(),
                _ => None,
            })
            .unwrap_or_default()
    }
}

/// What a Castle's settings offer and hold: the place offered and not yet opened, the name, and
/// the place it opened.
#[cfg(test)]
pub(crate) fn kept_of(settings: &[(Text, Value)]) -> (Option<String>, Option<String>, Option<String>) {
    let kept = Kept::read(settings);
    (kept.pending, kept.name, kept.source)
}

/// The settings a Castle placed for a granted `.ailuros` starts with: the place, offered and not
/// yet opened, so the choice between a project and text stays the builder's.
pub fn offered(place: &str, name: &str) -> Vec<(Text, Value)> {
    let kept = Kept {
        pending: Some(place.to_owned()),
        name: Some(name.to_owned()),
        ..Kept::default()
    };
    serde_json::to_string(&kept)
        .ok()
        .map(|text| vec![(KEY.into(), Value::Text(text.into()))])
        .unwrap_or_default()
}

/// The sessions extension, made on first use, with the picker's answers heard once.
fn sessions(w: &mut World) -> Rc<Sessions> {
    if let Some(s) = w.ext::<Sessions>() {
        return s;
    }
    let root = w.rt.root();
    let listed = w.within(root, |w| w.signal(0u64));
    let sessions = Rc::new(Sessions {
        open: RefCell::default(),
        shared: RefCell::default(),
        views: RefCell::default(),
        asking: RefCell::default(),
        listening: Cell::new(false),
        interrupt: Cell::new(None),
        arriving: Cell::new(None),
        listed,
        as_text: RefCell::default(),
        rows: RefCell::default(),
    });
    w.set_ext(sessions.clone());
    firmware::origin::register(w);
    if !sessions.listening.replace(true) {
        // Members opened in the IDE read from, save to and select in the sessions here.
        members::install(w);
        let heard = sessions.clone();
        let root = w.rt.root();
        // A read-only affordance outside the edit path: a case asks for a room of copies, and the
        // copies are made by exactly the code a builder's own copy uses.
        let room = w.rt.event_name(ROOM);
        let background_room = w.rt.event_name(BACKGROUND_ROOM);
        // The fault a case injects (`interrupt "point"`): armed here, honoured by the next save's
        // package writer at that point, and written nowhere by itself.
        let interrupt = w.rt.event_name(super::run::INTERRUPT_EVENT);
        // The hold a case puts on the bench's runs, so one is still in flight while it closes
        // views; the release lets them go. Neither computes nor writes anything.
        let hold = w.rt.event_name(HOLD_RUNS);
        let release = w.rt.event_name(RELEASE_RUNS);
        w.within(root, |w| {
            w.listen(hold, |w, _| hold_runs(w, true));
            w.listen(release, |w, _| hold_runs(w, false));
            w.listen(room, |w, msg| {
                if let Some(count) = msg.payload.downcast_ref::<u64>() {
                    furnish(w, *count, false);
                }
            });
            w.listen(background_room, |w, msg| {
                if let Some(count) = msg.payload.downcast_ref::<u64>() {
                    furnish(w, *count, true);
                }
            });
            w.listen(interrupt, |w, msg| {
                if let Some(point) = msg.payload.downcast_ref::<Arc<str>>() {
                    arm(w, point);
                }
            });
            w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
                match ev {
                    ShellEvent::FileGranted { item, grants } => {
                        let Some(ask) = heard.answered(*item) else {
                            return;
                        };
                        let Some(grant) = grants.first() else { return };
                        granted(w, *item, ask, &grant.source, &grant.name);
                    }
                    ShellEvent::FileRefused { item, reason } => {
                        if heard.answered(*item).is_some() {
                            // A revoked or refused grant is a recoverable explanation, never a
                            // panic and never a silent nothing.
                            if let Some(view) = view_of(w, *item) {
                                view.say(w, format!("The file was not granted: {reason}"));
                            }
                        }
                    }
                    _ => {}
                }
            }));
        });
    }
    sessions
}

/// The package writer's interruption point a case names (`driver::case::INTERRUPTIONS`).
pub(crate) fn interruption(point: &str) -> Option<Interrupt> {
    Some(match point {
        "after-staging" => Interrupt::AfterStaging,
        "after-verification" => Interrupt::AfterVerification,
        "before-replacement" => Interrupt::BeforeReplacement,
        "after-replacement" => Interrupt::AfterReplacement,
        _ => return None,
    })
}

/// How a point reads in a sentence.
pub(crate) fn interruption_words(at: Interrupt) -> &'static str {
    match at {
        Interrupt::AfterStaging => "after staging",
        Interrupt::AfterVerification => "after verification",
        Interrupt::BeforeReplacement => "before replacement",
        Interrupt::AfterReplacement => "after replacement, before the receipt was recorded",
    }
}

/// A case's `interrupt "point"` arrived: the next `Save revision` of any open project stops its
/// package writer at that point. Nothing is written here, and every view with a project says
/// what is armed, so the fault is never silent.
fn arm(w: &mut World, point: &str) {
    let sessions = sessions(w);
    let Some(at) = interruption(point) else {
        w.notices.push(Arc::from(format!(
            "No package writer stops at “{point}”; nothing was armed."
        )));
        return;
    };
    sessions.interrupt.set(Some(at));
    let views: Vec<Rc<Castle>> = sessions
        .views
        .borrow()
        .iter()
        .filter(|v| !v.gone.get() && v.shared.borrow().is_some())
        .cloned()
        .collect();
    for view in views {
        view.say(
            w,
            format!(
                "A writer fault is armed {}: the next Save revision stops there. Nothing was \
                 written.",
                interruption_words(at)
            ),
        );
    }
}

/// The fault armed for this save, taken: one `interrupt` stops one save.
pub(crate) fn take_interrupt(w: &World) -> Option<Interrupt> {
    w.ext::<Sessions>().and_then(|s| s.interrupt.take())
}

impl Sessions {
    /// Whether `item` was waiting for the picker, and for what; it no longer is.
    fn answered(&self, item: ItemId) -> Option<Ask> {
        let mut asking = self.asking.borrow_mut();
        let at = asking.iter().position(|(i, _)| *i == item)?;
        Some(asking.remove(at).1)
    }
}

/// The shared state of `project`, for work that lands after the view that started it has gone:
/// the lamps' next wake-up finds its room through it.
pub(crate) fn shared_of(w: &World, project: &ProjectId) -> Option<Rc<Shared>> {
    let sessions = w.ext::<Sessions>()?;
    let found = sessions.shared.borrow().get(project).cloned();
    found
}

/// Every project open in this World, by project id, for a reader outside the Castle (the
/// Laboratory's Typed ports page reads each one's occurrences). Read only: it hands out the
/// shared state every view holds, and opens nothing.
pub(crate) fn open_projects(w: &World) -> Vec<Rc<Shared>> {
    let Some(sessions) = w.ext::<Sessions>() else {
        return Vec::new();
    };
    let open: Vec<Rc<Shared>> = sessions.shared.borrow().values().cloned().collect();
    open
}

/// The placed view of `item`.
pub(crate) fn view_of(w: &World, item: ItemId) -> Option<Rc<Castle>> {
    let sessions = w.ext::<Sessions>()?;
    let found = sessions
        .views
        .borrow()
        .iter()
        .find(|v| v.item == item && !v.gone.get())
        .cloned();
    found
}

/// Asks the picker for `ask` on behalf of `item`, and says why not when no picker can open.
pub(crate) fn pick(w: &mut World, item: ItemId, ask: Ask) {
    let (mode, scope) = asked(ask);
    let sessions = sessions(w);
    sessions.asking.borrow_mut().retain(|(i, _)| *i != item);
    sessions.asking.borrow_mut().push((item, ask));
    if w.pick_file(item, mode, scope, false).is_none() {
        let _ = sessions.answered(item);
        if let Some(view) = view_of(w, item) {
            view.say(w, lince_content::files::NO_PICKER);
        }
    }
}

/// The grant the picker asks for `ask`. Opening reads one file and never writes it; saving asks
/// for its own grant to make a new file, so the read grant a project was opened through (from
/// **Open**, the explorer or a drop, which is read-only) never becomes a place to write.
fn asked(ask: Ask) -> (FileMode, FileScope) {
    match ask {
        Ask::OpenProject | Ask::Replay | Ask::Installation(_) | Ask::Schema1 | Ask::BehaviorModel { .. } | Ask::ExternalModel { .. } => {
            (FileMode::Read, FileScope::File)
        }
        Ask::SaveRevision | Ask::SaveCopy | Ask::ExportRevision | Ask::ShareProject { .. } => {
            (FileMode::Create, FileScope::File)
        }
        Ask::Reconcile => (FileMode::ReadWrite, FileScope::File),
        Ask::ExportFolder | Ask::StudyFolder => (FileMode::ReadWrite, FileScope::Folder),
        Ask::PartsLibrary => (FileMode::Read, FileScope::Folder),
        Ask::UnpackFolder | Ask::ModuleDestination => (FileMode::ReadWrite, FileScope::Folder),
        Ask::OpenFolder => (FileMode::Read, FileScope::Folder),
        Ask::KicadFolder => (FileMode::Read, FileScope::Folder),
    }
}

/// A grant arrived for `item`: the bytes are read through it, and nothing is opened by a path.
fn granted(w: &mut World, item: ItemId, ask: Ask, source: &str, name: &str) {
    let Some(view) = view_of(w, item) else { return };
    match ask {
        Ask::OpenProject => {
            view.say(w, format!("Reading {name} through its grant…"));
            open_granted(w, item, source, name);
        }
        Ask::Replay => devices::replay_granted(w, &view, source, name),
        Ask::Installation(tool) => tools::selected(w, &view, tool, source, name),
        Ask::StudyFolder => studies::export::granted(w, &view, source, name),
        Ask::ExportFolder => firmware::origin::granted(w, &view, source, name),
        Ask::PartsLibrary => library::folder_granted(w, &view, source, name),
        Ask::ModuleDestination => system::exchange::selected(w, &view, source, name),
        Ask::UnpackFolder => unpack::unpack_granted(w, &view, source, name),
        Ask::OpenFolder => unpack::open_granted(w, &view, source, name),
        Ask::KicadFolder => kicad::granted(w, &view, source, name),
        Ask::ExternalModel { attachment, request } => {
            power::experiment::external::granted(w, &view, source, attachment, request)
        }
        Ask::BehaviorModel { attachment, turn } => {
            library::model_granted(w, &view, source, name, attachment, turn)
        }
        Ask::Schema1 => convert::granted(w, &view, source, name),
        Ask::Reconcile => {
            let Some(shared) = view.shared(w) else {
                return view.say(w, "Open or start a project before reconciling a save.");
            };
            if shared.publishing.get() {
                return view.say(w, project::WRITING);
            }
            *shared.destination.borrow_mut() = Some(Arc::from(source));
            shared.stamp.set(None);
            project::check_destination(w, &view);
        }
        Ask::ShareProject { attachment, generation, bundle } => {
            let Some(shared) = view.shared(w) else {
                return view.say(w, "Open a project first.");
            };
            if w.get(view.attached) != attachment || shared.session.borrow().generation().0 != generation {
                return view.say(w, "The project changed. Review its recipients and share again.");
            }
            project::share(w, &view, &shared, source, bundle);
        }
        Ask::ExportRevision => {
            let Some(shared) = view.shared(w) else {
                return view.say(w, "Open or start a project before exporting a revision.");
            };
            let Some(revision) = shared.exporting.borrow_mut().take() else {
                return view.say(
                    w,
                    "No revision was chosen to export. Press Export revision on one.",
                );
            };
            project::export(w, &view, &shared, &revision, Arc::from(source));
        }
        Ask::SaveRevision | Ask::SaveCopy => {
            let Some(shared) = view.shared(w) else {
                return view.say(w, "Open or start a project before saving it.");
            };
            if shared.publishing.get() {
                return view.say(w, project::WRITING);
            }
            *shared.destination.borrow_mut() = Some(Arc::from(source));
            shared.stamp.set(None);
            project::publish(w, &view, &shared, ask == Ask::SaveCopy);
        }
    }
}

/// Opens the `.ailuros` at the granted place `source` in the view of `item`, placing a Castle for it
/// when `item` has none yet.
///
/// The version, inventory, dependencies and integrity are inspected **first**, without opening the
/// project and without executing anything: `Session::inspect` answers over the same bounded reader,
/// and the package's own validator then streams every member and compares its digest. Only then is
/// the session opened. A misleading extension fails validation here with a readable reason.
pub(crate) fn open_granted(w: &mut World, item: ItemId, source: &str, name: &str) {
    let place = source.to_owned();
    let label = name.to_owned();
    fetch_then(w, source, move |w, got| {
        let Some(view) = view_of(w, item) else { return };
        match got {
            Ok(bytes) => match adopt(w, &view, bytes.to_vec(), &place, &label) {
                Ok(message) => view.say(w, message),
                Err(why) => view.say(w, why),
            },
            Err(why) => view.say(w, unreadable(&label, &why)),
        }
    });
}

/// Keeps what opens the `.ailuros` at `place` as text in the code editor or IDE it was granted
/// to, for the Castle placed to offer it as a project first: that view's **Open as text** runs it
/// rather than placing another editor ([`lince_components::editor::GrantedFile`]).
pub(crate) fn keep_as_text(
    w: &mut World,
    place: &str,
    as_text: lince_components::editor::AsText,
) {
    sessions(w)
        .as_text
        .borrow_mut()
        .insert(place.to_owned(), as_text);
}

/// What a view says when the bytes of a granted place could not be read: a grant that was
/// withdrawn (or not kept across a restart), a file gone or too large. Nothing is opened and the
/// project already open here, if any, is untouched; the way back is a new grant through **Open**.
fn unreadable(label: &str, why: &str) -> String {
    format!(
        "{label} could not be read: {why}. Nothing was opened. Press Open and choose the file \
         again to grant it anew."
    )
}

/// Reads the granted place `source` through its grant, bounded by [`MAX_ARCHIVE`], and hands the
/// bytes or the reason to `then` once, untracked, when they arrive.
pub(crate) fn fetch_then(
    w: &mut World,
    source: &str,
    then: impl FnOnce(&mut World, Result<Arc<[u8]>, Arc<str>>) + 'static,
) {
    fetch_bounded(w, source, MAX_ARCHIVE, then)
}

fn fetch_bounded(
    w: &mut World,
    source: &str,
    limit: u64,
    then: impl FnOnce(&mut World, Result<Arc<[u8]>, Arc<str>>) + 'static,
) {
    let id = w.fetch(source, limit);
    let root = w.rt.root();
    let then = Cell::new(Some(then));
    w.within(root, move |w| {
        w.effect(move |w| {
            let Some(got) = w.fetched(id) else { return };
            let Some(then) = then.take() else { return };
            w.untrack(move |w| then(w, got));
        });
    });
}

/// What the bounded reader made of a granted archive before any view adopts it.
struct Validated {
    version: String,
    /// What inspection found this build cannot offer, each with its reason.
    unavailable: Vec<String>,
    contents: Vec<project::Content>,
    inventory: Vec<lince_ailuros_package::Item>,
    session: Session,
    opened: lince_ailuros_project::session::Opened,
}

/// Inspects, validates and opens `bytes` as a project in `view`.
fn adopt(
    w: &mut World,
    view: &Rc<Castle>,
    bytes: Vec<u8>,
    place: &str,
    name: &str,
) -> Result<String, String> {
    let read = inspected_only(&bytes, name)?;
    // The same project and revision with other content is a conflict, never a newer version of
    // the one already open: it is named, and neither replaces the other.
    if let Some(why) = open_conflict(w, &read.inspected) {
        return Err(format!(
            "{name} was not opened: {why}. The project already open keeps its draft and its \
             views."
        ));
    }
    // The snapshot already open here is another view of it: this view joins that session, and the
    // archive is never read into a second one. No import, solver, worker or device lease is added.
    if let Some(shared) = shared_of(w, &read.inspected.project) {
        join(w, view, &shared);
        let (display, views) = {
            let session = shared.session.borrow();
            (session.display().to_owned(), session.views())
        };
        {
            let mut kept = view.kept.borrow_mut();
            kept.source = Some(place.to_owned());
            kept.pending = None;
            kept.name = Some(display.clone());
        }
        return Ok(format!(
            "{name} is the snapshot of {display} already open here: this view joined its session · \
             {views} view(s) attached · no second import, solver, worker or device lease"
        ));
    }
    let Validated {
        version,
        unavailable,
        mut contents,
        inventory,
        session,
        opened,
    } = {
        // The draft is kept in a home of its own, so a crash leaves it to recover.
        let home = drafts::home_for(name)?;
        let made = opened_from(bytes, name, read, home.as_deref());
        if made.is_err()
            && let Some(home) = &home
        {
            drafts::discard(home);
        }
        made?
    };
    let shared = install(w, view, session, opened.project.clone());
    project::mark_read_only(&mut contents, &shared.session.borrow());
    *shared.work.contents.borrow_mut() = contents;
    *shared.work.dependencies.borrow_mut() = inventory;
    *shared.unavailable.borrow_mut() = unavailable.clone();
    view.kept.borrow_mut().source = Some(place.to_owned());
    view.kept.borrow_mut().pending = None;
    view.kept.borrow_mut().name = Some(opened.display.clone());
    let lost = restore_selection(view, &shared);
    shared.changed(w);
    let capabilities = opened.capabilities.iter().filter(|c| !c.available).count();
    // Each member or dependency this build cannot offer, with its reason, said on opening.
    let members = if unavailable.is_empty() {
        String::new()
    } else {
        format!(" · {}", project::unavailable_line(&unavailable))
    };
    Ok(format!(
        "Opened {} · version {version} · {capabilities} capabilities unavailable \
         here{members}{lost}",
        opened.display
    ))
}

/// Why `inspected` cannot join the session already open for its project, if one is.
///
/// The same project and revision with the same members is a second view of it. The same project
/// and revision with other content is a conflict ([`Session::conflict_with`]). Another revision
/// of an open project would be silently replaced by the open one, because a project has one
/// session here, so it is refused by name too.
fn open_conflict(
    w: &mut World,
    inspected: &lince_ailuros_project::session::Inventory,
) -> Option<String> {
    let sessions = sessions(w);
    let open = sessions.open.borrow().get(&inspected.project).cloned()?;
    let open = open.borrow();
    joins(&open, inspected)
}

/// [`open_conflict`] against the one session `open` already holds for the project.
fn joins(open: &Session, inspected: &lince_ailuros_project::session::Inventory) -> Option<String> {
    if let Some(conflict) = open.conflict_with(inspected) {
        return Some(format!("conflict: {conflict}"));
    }
    match open.exported().or(open.base()) {
        Some(held) if *held == inspected.revision => None,
        held => Some(format!(
            "{} is already open here at {}, and it claims {}",
            inspected.project,
            held.map_or_else(|| "an unsaved draft".to_owned(), |r| r.to_string()),
            inspected.revision
        )),
    }
}

/// What the bounded reader says of an archive before anything opens it.
struct Read {
    version: String,
    contents: Vec<project::Content>,
    inventory: Vec<lince_ailuros_package::Item>,
    inspected: lince_ailuros_project::session::Inventory,
}

/// The version, inventory, dependencies and integrity of `bytes`, inspected and validated without
/// opening the project and without executing anything: a misleading extension or a damaged archive
/// is refused here with a readable reason.
fn inspected_only(bytes: &[u8], name: &str) -> Result<Read, String> {
    let limits = Limits::DEFAULT;
    let version = {
        let mut archive = Archive::from_bytes(bytes.to_vec())
            .map_err(|e| format!("{name} is not a readable .ailuros container: {e}"))?;
        lince_ailuros_package::read::inspect_version(&mut archive)
            .map_err(|e| format!("{name} does not declare a version this reader opens: {e}"))?
    };
    // Inventory, dependencies and integrity, without opening the project and without executing
    // anything: Project contents is built from what this answers.
    let inspected = {
        let mut archive = Archive::from_bytes(bytes.to_vec()).map_err(|e| e.to_string())?;
        Session::inspect(&mut archive, limits)
            .map_err(|e| format!("{name} was refused before opening: {e}{}", kept_unread(bytes, version)))?
    };
    let contents = project::contents_of(&inspected);
    let inventory = {
        let mut archive = Archive::from_bytes(bytes.to_vec()).map_err(|e| e.to_string())?;
        let package = Package::validate(&mut archive, limits)
            .map_err(|e| format!("{name} failed validation: {e}"))?;
        project::inventory_of(&package, &mut archive)?
    };
    Ok(Read {
        version: version.to_string(),
        contents,
        inventory,
        inspected,
    })
}

/// What stays inspectable of an archive whose declared version this reader does not open: the
/// archive is kept exactly as it is, never converted, and its members are listed by name. Empty
/// for a version this reader opens, whose refusal has another reason.
fn kept_unread(bytes: &[u8], version: u64) -> String {
    use lince_ailuros_package::read::Source as _;
    if version == lince_ailuros_package::manifest::VERSION {
        return String::new();
    }
    let members = Archive::from_bytes(bytes.to_vec())
        .and_then(|archive| archive.members())
        .unwrap_or_default();
    format!(
        " · version {version} is kept as it is, unconverted; its {} member(s) stay listed: {}",
        members.len(),
        members.join(", ")
    )
}

/// The project in `bytes` opened into a session, after [`inspected_only`] has read it: the one
/// import of a project, which a view joining an open session never makes.
///
/// With a `home`, the session keeps its draft there ([`drafts`]); without one, in a scratch home
/// deleted with the session (an example opened only to be copied, a test).
fn opened_from(
    bytes: Vec<u8>,
    name: &str,
    read: Read,
    home: Option<&Path>,
) -> Result<Validated, String> {
    let mut archive = Archive::from_bytes(bytes).map_err(|e| e.to_string())?;
    let opened = match home {
        Some(home) => Session::open_in(home, &mut archive, Limits::DEFAULT),
        None => Session::open(&mut archive, Limits::DEFAULT),
    };
    let (session, opened) = opened.map_err(|e| format!("{name} could not be opened: {e}"))?;
    Ok(Validated {
        version: read.version,
        unavailable: read.inspected.unavailable.clone(),
        contents: read.contents,
        inventory: read.inventory,
        session,
        opened,
    })
}

/// [`inspected_only`] then [`opened_from`]: an archive read, validated and opened.
fn validated(bytes: Vec<u8>, name: &str) -> Result<Validated, String> {
    let read = inspected_only(&bytes, name)?;
    opened_from(bytes, name, read, None)
}

/// **Open example**: a deliberate copy of the published divider example, opened as a new project
/// named `typed` (or [`EXAMPLE_COPY`]).
///
/// The embedded archive is read by the same bounded reader as **Open** — version, inventory and
/// integrity first — and its session is then forked ([`Session::fork`]): the copy has an identity
/// of its own, linked to the example's revision, and carries the example's design and evidence but
/// no physical unit. The example's own session is never installed, so the copy is never mistaken
/// for the published example, and saving it writes a new project. It is a separate press from
/// **New project**, which never receives example parts.
fn open_example(w: &mut World, view: &Rc<Castle>, typed: &str, study: bool) -> Result<String, String> {
    let (data, file) = if study {
        (STUDY_EXAMPLE, "Divider-study.ailuros")
    } else {
        (EXAMPLE, EXAMPLE_NAME)
    };
    let name = match typed.trim() {
        "" if study => "Divider study",
        "" => EXAMPLE_COPY,
        name => name,
    };
    let Validated {
        inventory,
        session: example,
        opened,
        ..
    } = validated(data.to_vec(), file)?;
    // The copy keeps its draft in a home of its own; a name already open is refused first.
    let copy = drafts::forked(w, &example, name, "Open example")?;
    drop(example);
    let project = copy.project().clone();
    let shared = install(w, view, copy, project);
    *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
    *shared.work.dependencies.borrow_mut() = inventory;
    {
        let mut kept = view.kept.borrow_mut();
        kept.source = None;
        kept.pending = None;
        kept.name = Some(name.to_owned());
    }
    shared.changed(w);
    Ok(format!(
        "Opened a deliberate copy of the published {} example as the new project {name}, linked \
         to the example's revision. Its parts are the example's; New project never receives them.",
        opened.display
    ))
}

/// Starts an empty project for the first editor, including the circuit a protoboard needs.
pub(crate) fn start(w: &mut World, view: &Rc<Castle>, name: &str, first: Seed) {
    let name = if name.trim().is_empty() {
        "Untitled project"
    } else {
        name.trim()
    };
    let home = match drafts::home_for(name) {
        Ok(home) => home,
        Err(why) => return view.say(w, format!("The project was not started: {why}")),
    };
    let made = Session::new_for_editor(home.as_deref(), name, first).inspect_err(|_| {
        if let Some(dir) = &home {
            drafts::discard(dir);
        }
    });
    match made {
        Ok((session, opened)) => {
            let shared = install(w, view, session, opened.project.clone());
            view.kept.borrow_mut().source = None;
            view.kept.borrow_mut().name = Some(opened.display.clone());
            shared.changed(w);
            view.say(
                w,
                format!(
                    "Started {} with one empty, valid {} source. No example parts were added.",
                    opened.display,
                    seed_name(first)
                ),
            );
        }
        Err(e) => view.say(w, format!("The project was not started: {e}")),
    }
}

/// The editor a seed names, as a builder reads it.
pub(crate) fn seed_name(seed: Seed) -> &'static str {
    match seed {
        Seed::Component => "component",
        Seed::Sheet => "sheet",
        Seed::Protoboard => "protoboard",
        Seed::Part => "part",
        Seed::Assembly => "assembly",
        Seed::Experiment => "experiment",
    }
}

/// Attaches `view` to `project`, whose `session` was just built for it.
///
/// Every call follows a session built from an archive or a seed, so every call counts one import
/// ([`Shared::imports`]). A view never asks for one to show a project already open: [`adopt`]
/// joins the open snapshot before it would open the archive, and `Join` attaches without reading
/// anything. A view moving from another project lets go of it first ([`let_go`]).
fn install(w: &mut World, view: &Rc<Castle>, session: Session, project: ProjectId) -> Rc<Shared> {
    let sessions = sessions(w);
    // The session map is the authority on what is open; the shared view state follows it.
    let already = sessions.open.borrow().contains_key(&project);
    let existing = sessions.shared.borrow().get(&project).cloned();
    if let Some(shared) = existing.filter(|_| already) {
        // A session built for a project already open replaces nothing: it is dropped, counted as
        // the import it was, and the view joins the one the other views observe.
        drop(session);
        shared.imports.set(shared.imports.get().wrapping_add(1));
        join(w, view, &shared);
        return shared;
    }
    if view.shared.borrow().is_some() {
        let_go(w, view);
    }
    let mut session = session;
    // The bench discipline's own writer, so an `Edit::Bench` restages the contact table and the
    // layout document instead of publishing an edit that changes no byte.
    session.install_writer(Discipline::Bench, bench::writer);
    // The Mechanical discipline's own writer, so an `Edit::Part` restages the part's feature list.
    session.install_writer(Discipline::Mechanical, part::writer);
    // The Assembly discipline's binding writer, so an `Edit::Binding` restages the bindings under
    // `assembly/` instead of publishing an edit that changes no byte.
    session.install_writer(Discipline::Assembly, lince_ailuros_project::bindings::writer);
    let cell = Rc::new(RefCell::new(session));
    sessions
        .open
        .borrow_mut()
        .insert(project.clone(), cell.clone());
    let root = w.rt.root();
    let turn = w.within(root, |w| w.signal(0u64));
    let owner = Rc::new(Cell::new(Some(view.item)));
    let shared = Rc::new(Shared {
        project: project.clone(),
        session: cell,
        selection: RefCell::default(),
        pinned: RefCell::default(),
        turn,
        running: RefCell::default(),
        replay: RefCell::default(),
        owner: owner.clone(),
        imports: Cell::new(1),
        destination: RefCell::default(),
        stamp: Cell::new(None),
        staging: RefCell::default(),
        accepted: RefCell::default(),
        pending: RefCell::default(),
        publishing: Cell::new(false),
        pending_copy: Cell::new(false),
        work: bench::Work::new(w, root, owner),
        firmware_runs: RefCell::default(),
        knob: w.within(root, firmware::knob::Knob::new),
        minting: RefCell::default(),
        exporting: RefCell::default(),
        unreconciled: RefCell::default(),
        unavailable: RefCell::default(),
        unpacking: RefCell::default(),
        capturing: RefCell::default(),
        captured: RefCell::default(),
        conflicts: RefCell::default(),
        converting: RefCell::default(),
    });
    sessions.shared.borrow_mut().insert(project, shared.clone());
    // A member tab the IDE restored before this project opened reads its text now.
    members::opened(w, &shared);
    let subscription = shared.session.borrow_mut().attach();
    *view.subscription.borrow_mut() = Some(subscription);
    view.attach(w, Some(shared.clone()));
    // What this installation's composed runner can serve, merged into the session's own report, so
    // every plan names the capabilities that are really missing here rather than guessing.
    let runner = tools::runner(w);
    shared.session.borrow_mut().offer(runner.as_ref());
    // Every view's `Join` list now offers this project.
    let n = w.peek(sessions.listed).unwrap_or(0);
    w.set(sessions.listed, n.wrapping_add(1));
    shared
}

/// Attaches `view` to a project already open here: the same session `Rc`, one more subscription,
/// and no import, solver, worker or device lease of its own.
///
/// A view that showed another project lets go of it first. When nothing owns the session's
/// continuing work — its last view closed during a run — this view owns it now and says what
/// stops it.
pub(crate) fn join(w: &mut World, view: &Rc<Castle>, shared: &Rc<Shared>) {
    let current = view.shared.borrow().clone();
    if let Some(current) = current {
        if Rc::ptr_eq(&current, shared) {
            return view.say(w, "This view already shows that project.");
        }
        let_go(w, view);
    }
    let subscription = shared.session.borrow_mut().attach();
    *view.subscription.borrow_mut() = Some(subscription);
    view.attach(w, Some(shared.clone()));
    let adopted = shared.owner.get().is_none();
    if adopted {
        shared.owner.set(Some(view.item));
    }
    shared.changed(w);
    let (display, views) = {
        let session = shared.session.borrow();
        (session.display().to_owned(), session.views())
    };
    view.kept.borrow_mut().name = Some(display.clone());
    let going = continuing(shared);
    let said = if adopted && !going.is_empty() {
        format!(
            "Joined {display} · {views} view(s) attached · this view owns {} now: {} ends it.",
            going.join(" and "),
            stops(shared)
        )
    } else {
        format!(
            "Joined {display} · {views} view(s) attached · this view added no import, solver, \
             worker or device lease"
        )
    };
    view.say(w, said);
}

/// Attaches `view` to a project it just forked: a new identity, its own session, and none of the
/// forked project's view state.
pub(crate) fn install_forked(
    w: &mut World,
    view: &Rc<Castle>,
    session: Session,
    project: ProjectId,
) {
    let inherited = view.shared(w).map(|s| {
        (
            s.work.contents.borrow().clone(),
            s.work.dependencies.borrow().clone(),
        )
    });
    let shared = install(w, view, session, project);
    // A fork keeps the source revision's inventory to review, and no destination, no run and no
    // receipt of the project it came from.
    if let Some((contents, dependencies)) = inherited {
        *shared.work.contents.borrow_mut() = contents;
        *shared.work.dependencies.borrow_mut() = dependencies;
    }
    view.kept.borrow_mut().source = None;
    shared.changed(w);
}

/// Puts back what this view had selected, when its object still resolves at the opened revision,
/// and reports the ones that were lost.
fn restore_selection(view: &Rc<Castle>, shared: &Rc<Shared>) -> String {
    let (selection, pinned) = {
        let kept = view.kept.borrow();
        (
            remembered(kept.selected.as_deref(), kept.selection.as_ref()),
            remembered(kept.compared.as_deref(), kept.pinned.as_ref()),
        )
    };
    let mut lost: Vec<String> = Vec::new();
    let mut previous: Vec<ObjectRef> = Vec::new();
    for one in [&selection, &pinned].into_iter().flatten() {
        match one {
            Ok(object) => previous.push(object.clone()),
            Err(why) => lost.push(why.clone()),
        }
    }
    // The session decides which of them still resolves at the opened revision. Nothing here
    // invents an identity for one that does not.
    let (restored, gone) = shared.session.borrow().restore_selection(&previous);
    for object in &gone {
        lost.push(format!("{} no longer resolves", describe(object)));
    }
    let wanted = |one: &Option<Result<ObjectRef, String>>| -> Option<ObjectRef> {
        let object = one.as_ref()?.as_ref().ok()?;
        restored.iter().find(|kept| *kept == object).cloned()
    };
    *shared.selection.borrow_mut() = wanted(&selection);
    *shared.pinned.borrow_mut() = wanted(&pinned);
    if lost.is_empty() {
        String::new()
    } else {
        format!(" · {} selection(s) lost: {}", lost.len(), lost.join("; "))
    }
}

/// The reference a view remembered: its text form when the settings carry one, otherwise the
/// older form, or why it cannot be rebuilt. `None` when nothing was remembered.
fn remembered(text: Option<&str>, saved: Option<&Saved>) -> Option<Result<ObjectRef, String>> {
    match (text, saved) {
        (Some(text), _) => Some(ObjectRef::from_text(text).map_err(|e| e.to_string())),
        (None, Some(saved)) => Some(saved.object()),
        (None, None) => None,
    }
}

fn open(w: &mut World, item: ItemId, title: &str, settings: &[(Text, Value)], pid: Pid) {
    let kept = Kept::read(settings);
    // A view's own signals live in the root scope, as every placed component's do: they outlive
    // the item's builder, which is rebuilt whenever the element is laid out again.
    let root = w.rt.root();
    let (tab, expanded, notice, attached) = w.within(root, |w| {
        (
            w.signal(kept.tab),
            w.signal(true),
            w.signal(Arc::<str>::from(NO_PROJECT)),
            w.signal(0u64),
        )
    });
    let castle = Rc::new(Castle {
        item,
        shared: RefCell::default(),
        attached,
        tab,
        expanded,
        reviewing: RefCell::default(),
        notice,
        kept: RefCell::new(kept.clone()),
        subscription: RefCell::default(),
        devices: Cell::new(None),
        gone: Cell::new(false),
        back: Cell::new(None),
        study_export: RefCell::default(),
        external: w.within(root, power::experiment::external::State::new),
        standalone_knob: w.within(root, firmware::knob::Knob::new),
    });
    if !w.is_inert(item) {
        let sessions = sessions(w);
        sessions.views.borrow_mut().retain(|v| v.item != item);
        sessions.views.borrow_mut().push(castle.clone());
    }
    let saver = castle.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            let mut kept = saver.kept.borrow_mut();
            kept.tab = w.peek(saver.tab).unwrap_or(0);
            if let Some(shared) = saver.shared(w) {
                kept.selected = shared.selection.borrow().as_ref().map(ObjectRef::to_text);
                kept.compared = shared.pinned.borrow().as_ref().map(ObjectRef::to_text);
                kept.selection = None;
                kept.pinned = None;
            }
            serde_json::to_string(&*kept)
                .ok()
                .map(|text| vec![(KEY.into(), Value::Text(text.into()))])
                .unwrap_or_default()
        }),
    );
    // The archive this view had open is read again through the same grant, never by a path. A
    // place that was only *offered* is not opened: the choice row below asks first.
    if let Some(place) = kept.source.clone()
        && !w.is_inert(item)
    {
        let name = kept
            .name
            .clone()
            .unwrap_or_else(|| lince_files::runs::place::name_of(&place).to_owned());
        open_granted(w, item, &place, &name);
    }
    let caption = title.to_owned();
    let arrived = castle.clone();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| controls(w, item, root, &caption, &castle)),
    );
    // A Castle placed from another entry does what that entry offered, once: a view reopening
    // its own archive or an inert gallery copy never takes it.
    if kept.source.is_none()
        && !w.is_inert(item)
        && let Some(arrival) = sessions(w).arriving.take()
    {
        arrive(w, &arrived, arrival);
    }
}

/// What a Castle placed from another entry does first: the entry's offer, as the Castle's own
/// `New project` and `Open` would do it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arrival {
    /// A blank project: one empty, valid sheet, no example part.
    Blank,
    /// The picker, asked for an existing `.ailuros` to open through a read grant.
    Open,
}

/// Places one Ailuros Project that then does `arrival` ([`arrive`]): how another entry, such as
/// the Laboratory, offers a blank project and opening an existing one.
pub(crate) fn place_from(w: &mut World, arrival: Arrival) {
    let sessions = sessions(w);
    sessions.arriving.set(Some(arrival));
    if !crate::store::add_item(w, ENTRY.kind) {
        sessions.arriving.set(None);
        w.notices
            .push(Arc::from("The Ailuros Project could not be placed here."));
    }
}

const NEW_PROJECT_OFFER: &str = "New Ailuros project";

/// The Laboratory's `New Ailuros project`.
pub(crate) fn place_blank(w: &mut World) {
    place_from(w, Arrival::Blank);
}

/// The Laboratory's `Open .ailuros`.
pub(crate) fn place_to_open(w: &mut World) {
    place_from(w, Arrival::Open);
}

/// The two offers on one line of `parent`, for an entry that places Ailuros Project.
pub(crate) fn offers(w: &mut World, parent: NodeIdx) {
    let line = look::wrap_row(w, parent);
    look::button(w, line, NEW_PROJECT_OFFER, place_blank);
    look::button(w, line, "Open .ailuros", place_to_open);
}

/// Does `arrival` in `view`, the Castle just placed for it.
fn arrive(w: &mut World, view: &Rc<Castle>, arrival: Arrival) {
    match arrival {
        Arrival::Blank => start(w, view, "", Seed::Sheet),
        Arrival::Open => {
            view.say(w, "Choose the .ailuros to open. It is read through the grant you give.");
            pick(w, view.item, Ask::OpenProject);
        }
    }
}

fn controls(w: &mut World, item: ItemId, root: NodeIdx, caption: &str, view: &Rc<Castle>) {
    let frame = look::castle_frame(w, root, caption);
    let margin = w.focus_ring.border + w.focus_ring_offset;
    let body = w.node(
        frame,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(5.)
            .pad(margin)
            .scroll_y(),
        Visual::NONE,
    );
    // The focus ring sits outside its control. Leave it room beside the
    // scroll clip, and reveal it even when the next tab wraps below the
    // fold. Pointer and wheel navigation keep their chosen scroll position.
    w.effect(move |w| {
        if let Some(n) = w.focus_tracked()
            && w.focus_by_keyboard
            && w.focus == Some((item, n))
        {
            w.untrack(|w| w.scroll_into_view(n, margin));
        }
    });
    // The one labelled control every copy shows, the inert gallery copy included: a Castle that has
    // opened nothing still answers what revision it is on.
    {
        let v = view.clone();
        look::status(w, body, "Project revision", move |w| revision_text(w, &v));
    }
    {
        let v = view.clone();
        look::status(w, body, "Unpublished changes", move |w| changes_text(w, &v));
    }
    status::controls(w, body, view);
    if w.is_inert(item) {
        look::paragraph(
            w,
            body,
            look::SMALL,
            look::MUTED,
            "Add this Castle, then choose New project or Open to work on a portable .ailuros project.",
        );
        return;
    }
    {
        // The Castle leaves the workspace like any element. Its subscriptions go with it and the
        // project stays open in its session ([`forget`]).
        let remove = w.label(
            body,
            LayoutStyle::default().pad(4.0),
            look::text(look::BODY, look::ACCENT),
            "Remove",
        );
        look::make_button(w, remove, Some(REMOVE.into()), move |w| {
            w.remove(&[item]);
            crate::store::forget(w, &[item]);
        });
    }
    {
        let v = view.clone();
        look::status(w, body, "Ailuros Project notice", move |w| w.get(v.notice));
    }
    session_status(w, body, view);
    {
        let v = view.clone();
        look::status(w, body, "Room placements", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("0 copies · no project opened");
            };
            let _ = w.get(shared.turn);
            let room = shared.work.room.borrow();
            Arc::from(format!(
                "{} copy(ies) of {} · {} with private state · no descriptor is duplicated inside a \
                 placement",
                room.placements.len(),
                room.definition
                    .as_ref()
                    .map(describe)
                    .unwrap_or_else(|| "no shared definition".to_owned()),
                room.state.len()
            ))
        });
    }
    lamps::display::controls(w, body, view);
    offer(w, body, view);
    toolbar(w, body, view);
    go_to(w, body, view);
    mounted(w, item, body, view);
    jobs::controls(w, body, view);
    project::controls(w, body, view);
    delivery::controls(w, body, view);
    inspector::controls(w, body, view);
    editors(w, body, view);
    panels(w, body, view);
}

/// What this view costs its session and what the session keeps going: `Session views`, `Project
/// imports`, `Bench solves` and `Continuing work`. Read-only counters, outside the edit path.
fn session_status(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Session");
    {
        let v = view.clone();
        look::status(w, section, "Session views", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("0 view(s) · no project opened");
            };
            let _ = w.get(shared.turn);
            let views = shared.session.borrow().views();
            Arc::from(format!(
                "{views} view(s) attached to this session · each holds one subscription and \
                 nothing else"
            ))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Project imports", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("0 import(s) · no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(format!(
                "{} import(s) of this project in this program · a view that joins reads nothing \
                 into a session of its own",
                shared.imports.get()
            ))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Bench solves", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("0 solve(s) · no project opened");
            };
            let solves = shared.work.experiment.solves(w);
            Arc::from(format!(
                "{solves} solve(s) of the session's one bench · a view adds none"
            ))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Continuing work", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("nothing continuing · no project opened");
            };
            let _ = w.get(shared.turn);
            // The run's status and the room's clock move without the session's turn.
            let _ = shared.work.experiment.status(w);
            let _ = w.get(shared.work.paused);
            let _ = w.get(shared.work.progress);
            let going = continuing(&shared);
            if going.is_empty() {
                return Arc::from("nothing continuing · closing every view stops nothing");
            }
            let owner = match shared.owner.get() {
                Some(item) if item == v.item => "owned by this view".to_owned(),
                Some(item) => format!("owned by another view of this session (item {item:?})"),
                None => "owned by the session: no view owns it".to_owned(),
            };
            Arc::from(format!(
                "{} · {owner} · {} ends it",
                going.join(" and "),
                stops(&shared)
            ))
        });
    }
}

/// The two driver views this Castle mounts rather than rebuilding.
///
/// `experiment::view` owns which implementation runs, the instruments, the plan and the run;
/// `named_nets::view` owns the selected terminal, the terminal groups and the wiring comparison.
/// They are given **one** `Signal<Which>`, which is what makes `As drawn`, `As wired` and
/// `As routed` switch the solve and the partition together. They hold their own background work,
/// so nothing here wraps them in a second waiter or a second progress guard, and they are mounted
/// outside the collapsible editors so folding the editors away never disposes a running experiment.
fn mounted(w: &mut World, item: ItemId, body: NodeIdx, view: &Rc<Castle>) {
    let host = look::column(w, body, look::CASTLE_GAP);
    let keys = view.clone();
    let built = view.clone();
    // Rebuilt when the project changes, and only then: a different project is a different circuit,
    // so the run and the partition of the one before it are released with it. Folding the editors
    // away does not reach here, so a run survives switching to the Inspector.
    look::keyed(
        w,
        host,
        move |w| {
            let _ = w.get(keys.tab);
            vec![
                keys.shared(w)
                    .map(|shared| shared.project.0.clone())
                    .unwrap_or_else(|| NO_PROJECT_ID.to_owned()),
            ]
        },
        move |w, parent, _project| {
            let column = look::column(w, parent, look::CASTLE_GAP);
            // The session's one bench, never one of this view's own: a second view mounts controls
            // over the same experiment, so it adds no solve and no run.
            let shared = built.shared.borrow().clone();
            let Some(shared) = shared else {
                look::paragraph(
                    w,
                    column,
                    look::SMALL,
                    look::MUTED,
                    "Start or open a project: its bench and sheet appear here, one per project \
                     however many views show it.",
                );
                return column;
            };
            let bench = shared.work.experiment.clone();
            let section = group(w, column, "Bench");
            crate::driver::experiment::view(w, item, section, &bench);
            let section = group(w, column, "Sheet");
            crate::driver::named_nets::view(w, item, section, shared.clone(), bench.which());
            // A new experiment on a selected sheet terminal (13), over the same session: its
            // recipe and traces live in the session, and a run starts only when pressed.
            let section = group(w, column, "New experiment");
            crate::driver::experiment::selected::view(w, item, section, shared, tools::runner);
            column
        },
    );
}

/// The choice a granted `.ailuros` is offered with, before anything reads it.
///
/// The suffix offers the opener and nothing more. `Open as project` hands the bytes to the bounded
/// reader, which validates them and reports a misleading extension with a readable reason; `Open as
/// text` places the code editor over the very same grant, so the fallback needs no second grant and
/// loses nothing. A file granted to a code editor or an IDE opens as text there instead
/// ([`keep_as_text`]).
fn offer(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let Some(place) = view.kept.borrow().pending.clone() else {
        return;
    };
    let name = view
        .kept
        .borrow()
        .name
        .clone()
        .unwrap_or_else(|| lince_files::runs::place::name_of(&place).to_owned());
    let section = group(w, body, "Opening choice");
    look::paragraph(
        w,
        section,
        look::SMALL,
        look::INK,
        &format!(
            "{name} was granted but not read. Open it as a project to validate it as a portable \
             .ailuros snapshot, or as text to read the bytes exactly as they are."
        ),
    );
    let row = look::wrap_row(w, section);
    // The choice is made once: pressing either again does nothing, so one grant opens one thing.
    let taken = Rc::new(Cell::new(false));
    {
        let v = view.clone();
        let place = place.clone();
        let name = name.clone();
        let taken = taken.clone();
        look::button(w, row, "Open as project", move |w| {
            if taken.replace(true) {
                return v.say(w, "This grant has already been opened.");
            }
            v.kept.borrow_mut().pending = None;
            sessions(w).as_text.borrow_mut().remove(&*place);
            v.say(w, format!("Validating {name} through its grant…"));
            open_granted(w, v.item, &place, &name);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Open as text", move |w| {
            if taken.replace(true) {
                return v.say(w, "This grant has already been opened.");
            }
            v.kept.borrow_mut().pending = None;
            // Granted to a code editor or an IDE: the text opens there, where it was dropped or
            // picked, through the same grant.
            let kept = sessions(w).as_text.borrow_mut().remove(&*place);
            if let Some(as_text) = kept {
                as_text(w);
                return v.say(
                    w,
                    "Opened as text in the editor the file was granted to, through the same \
                     grant. Saving it back needs that grant's write permission.",
                );
            }
            let placement = crate::adding::new_placement(
                lince_scene::Content::Native {
                    kind: Text::from("editor"),
                },
                [0.0, 0.0],
                [760.0, 560.0],
                &name,
            );
            crate::store::add(
                w,
                vec![crate::adding::NewItem {
                    placement,
                    area: None,
                    settings: vec![(
                        Text::from(crate::store::EDITOR_SOURCE),
                        Value::Text(Text::from(&*place)),
                    )],
                }],
            );
            v.say(
                w,
                "Opened as text in the code editor through the same grant. Saving it back needs \
                 that grant's write permission, which the editor asks for.",
            );
        });
    }
}

/// The editor groups, folded away only by a deliberate second press of `Inspector`.
fn editors(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let host = look::column(w, body, look::CASTLE_GAP);
    let keys = view.clone();
    let built = view.clone();
    look::keyed(
        w,
        host,
        move |w| vec![w.get(keys.expanded)],
        move |w, parent, shown| {
            let column = look::column(w, parent, look::CASTLE_GAP);
            if *shown {
                detail::controls(w, column, &built);
                sheet::controls(w, column, &built);
                circuit::controls(w, column, &built);
                connectors::controls(w, column, &built);
                bench::controls(w, column, &built);
                library::controls(w, column, &built);
                board::controls(w, column, &built);
                assembly::controls(w, column, &built);
                part::controls(w, column, &built);
                units::controls(w, column, &built);
                placement_keys::controls(w, column, &built);
                requirements::controls(w, column, &built);
                acceptance::controls(w, column, &built);
                endurance::controls(w, column, &built);
                logic::controls(w, column, &built);
                firmware::controls(w, column, &built);
                members::controls(w, column, &built);
            } else {
                look::paragraph(
                    w,
                    column,
                    look::SMALL,
                    look::MUTED,
                    "The editors are folded away so the Inspector fits a narrow display. Press \
                     Show controls to bring them back; the selection is unchanged either way.",
                );
            }
            column
        },
    );
}

/// The revision a view is on. Never blank, and a draft says so rather than borrowing a revision.
fn revision_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let session = shared.session.borrow();
    match (session.base(), session.exported()) {
        (Some(revision), _) => Arc::from(format!("{} · revision {revision}", shared.project)),
        (None, Some(revision)) => Arc::from(format!(
            "{} · exported revision {revision} · adoption blocked", shared.project
        )),
        (None, None) => Arc::from(format!("{} · unsaved draft", shared.project)),
    }
}

/// The sources whose bytes differ from the last exported snapshot.
fn changes_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from("No project opened · 0 unsaved source(s)");
    };
    let _ = w.get(shared.turn);
    let session = shared.session.borrow();
    let unsaved = session.unsaved();
    Arc::from(format!(
        "{} · {} unsaved source(s){}",
        if unsaved.is_empty() { "No pending changes" } else { "Changes pending" },
        unsaved.len(),
        if unsaved.is_empty() {
            String::new()
        } else {
            format!(": {}", unsaved.join(", "))
        }
    ))
}

/// The first two steps of the builder's route: start or open a project, then seed one source.
fn toolbar(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Ailuros Project toolbar");
    let row = look::wrap_row(w, section);
    caption(w, row, "Project name");
    let name = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(220.)),
        "Project name",
        "",
        128,
    );
    {
        let v = view.clone();
        look::button(w, row, "New project", move |w| {
            let typed = look::field_text(w, name);
            start(w, &v, &typed, Seed::Sheet);
        });
    }
    {
        let v = view.clone();
        look::on_submit(w, name, move |w| {
            let typed = look::field_text(w, name);
            start(w, &v, &typed, Seed::Sheet);
        });
    }
    {
        let item = view.item;
        look::button(w, row, "Open", move |w| {
            pick(w, item, Ask::OpenProject);
        });
    }
    {
        // A folder a revision was unpacked into, opened as that project.
        let item = view.item;
        look::button(w, row, "Open folder", move |w| {
            pick(w, item, Ask::OpenFolder);
        });
    }
    drafts::controls(w, row, section, view);
    joinable(w, section, view);
    for (label, study) in [("Open example",false), ("Open saved study example",true)] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            // An example is a deliberate copy, never the content of a blank design.
            let typed = look::field_text(w, name);
            match open_example(w, &v, &typed, study) {
                Ok(said) | Err(said) => v.say(w, said),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Add", move |w| {
            v.say(
                w,
                "Choose the editor to seed: component, sheet, protoboard, part, assembly or \
                 experiment. Each seeds one empty, valid source and nothing else.",
            );
        });
    }
    {
        let chooser = look::wrap_row(w, section);
        for (label, seed) in [
            ("Add component", Seed::Component),
            ("Add sheet", Seed::Sheet),
            ("Add protoboard", Seed::Protoboard),
            ("Add part", Seed::Part),
            ("Add assembly", Seed::Assembly),
            ("Add experiment", Seed::Experiment),
        ] {
            let v = view.clone();
            look::button(w, chooser, label, move |w| {
                let typed = look::field_text(w, name);
                add(w, &v, &typed, seed);
            });
        }
    }
    {
        let v = view.clone();
        look::button(w, row, "Show controls", move |w| {
            w.set(v.expanded, true);
            v.say(
                w,
                "Every control is shown. On a narrow display press Inspector twice to fold the \
                 editors away again; the selection is kept either way.",
            );
        });
    }
    let edits = look::wrap_row(w, section);
    for (label, redo) in [("Undo", false), ("Redo", true)] {
        let v = view.clone();
        look::button(w, edits, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let done = {
                let mut session = shared.session.borrow_mut();
                if redo { session.redo() } else { session.undo() }
            };
            match done {
                Ok(applied) => {
                    // The room's copies follow their placements back and forth.
                    let room = lamps::follow_scene(w, &shared)
                        .map(|said| format!(" · room: {said}"))
                        .unwrap_or_default();
                    shared.changed(w);
                    v.say(
                        w,
                        format!(
                            "{label} · generation {} · {} object(s) changed · {} result(s) \
                             stale{room}",
                            applied.generation.0,
                            applied.changed.len(),
                            applied.stale.len()
                        ),
                    );
                }
                Err(e) => v.say(w, format!("{label} was refused: {e}")),
            }
        });
    }
}

/// One `Join` button for each project open here that this view does not show: another view of
/// that session, attached without reading anything ([`join`]).
fn joinable(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let keys = view.clone();
    let built = view.clone();
    look::keyed(
        w,
        row,
        move |w| {
            let sessions = sessions(w);
            let _ = w.get(sessions.listed);
            let mine = keys.shared(w).map(|shared| shared.project.clone());
            let open = sessions.shared.borrow();
            let listed: Vec<String> = open
                .iter()
                .filter(|(project, _)| mine.as_ref() != Some(*project))
                .map(|(project, shared)| {
                    format!("{}\u{1f}{}", project.0, shared.session.borrow().display())
                })
                .collect();
            listed
        },
        move |w, parent, key| {
            let (id, display) = key.split_once('\u{1f}').unwrap_or((key.as_str(), key.as_str()));
            let project = ProjectId(id.to_owned());
            let v = built.clone();
            look::button(w, parent, &format!("Join {display}"), move |w| {
                match shared_of(w, &project) {
                    Some(shared) => join(w, &v, &shared),
                    None => v.say(w, "That project is no longer open here."),
                }
            })
        },
    );
}

/// Add the first document of this kind. A library, board or measured
/// contact under the same directory is not a sheet. The circuit and
/// bench members must publish together and preserve existing libraries.
fn add_editor(session: &mut Session, seed: Seed) -> Result<Vec<String>, String> {
    use lince_ailuros_project::session::Edit;
    let prefix = objects::directory(discipline_of_seed(seed));
    let mut has_sheet = false;
    let mut existing = Vec::new();
    for path in session.sources().keys() {
        let sheet = path.starts_with("electronics/") && path.ends_with(".kicad_sch");
        has_sheet |= sheet;
        let present = match seed {
            Seed::Sheet => sheet,
            Seed::Protoboard => matches!(path.as_str(), "bench/layout.json" | "bench/contacts.csv"),
            _ => path.starts_with(prefix),
        };
        if present {
            existing.push(path.as_str());
        }
    }
    if !existing.is_empty() {
        return Err(format!(
            "This project already has a {} source ({}). Edit it with the {} editor; Add seeds \
             a first source and never replaces one.",
            seed_name(seed),
            existing.join(", "),
            seed_name(seed)
        ));
    }

    let members = seed_members(&session.project().0, seed, has_sheet)?;
    if !matches!(seed, Seed::Component | Seed::Sheet | Seed::Protoboard) {
        // The other editors seed one standalone document.
        let [(path, bytes)]: [(String, Vec<u8>); 1] = members.try_into().map_err(|_| "Expected a single source.")?;
        session.stage_source(&path, bytes, lince_ailuros_package::Role::Source)
            .map_err(|e| refusal("Add", &e))?;
        return Ok(vec![path]);
    }
    let mut edits = Vec::new();
    let mut staged = Vec::new();
    for (path, bytes) in members {
        if let Some(file) = session.sources().get(&path) {
            // The library editor can have already created its own symbol
            // library and tables. Their exact bytes belong to the builder.
            if file.role != lince_ailuros_package::Role::Source {
                return Err(format!("{path} is already occupied by a different kind of member."));
            }
            continue;
        }
        staged.push(path.clone());
        edits.push(Edit::Source { path, bytes });
    }
    let preview = session.preview(&Edit::Batch(edits)).map_err(|e| refusal("Add", &e))?;
    session.apply(preview).map_err(|e| refusal("Add", &e))?;
    Ok(staged)
}

fn add(w: &mut World, view: &Rc<Castle>, name: &str, seed: Seed) {
    let Some(shared) = view.shared(w) else {
        return start(w, view, name, seed);
    };
    let staged = match add_editor(&mut shared.session.borrow_mut(), seed) {
        Ok(paths) => paths,
        Err(why) => return view.say(w, why),
    };
    *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
    shared.changed(w);
    view.say(
        w,
        format!(
            "Seeded {} empty, valid source(s) for the {} editor: {}. No example parts were added.",
            staged.len(),
            seed_name(seed),
            staged.join(", ")
        ),
    );
}

/// The discipline whose first source a seed writes.
fn discipline_of_seed(seed: Seed) -> Discipline {
    match seed {
        Seed::Component | Seed::Sheet => Discipline::Electronics,
        Seed::Protoboard => Discipline::Bench,
        Seed::Part => Discipline::Mechanical,
        Seed::Assembly => Discipline::Assembly,
        Seed::Experiment => Discipline::Experiments,
    }
}

/// One valid, empty document per member a seed writes.
fn seed_members(
    project: &str,
    seed: Seed,
    has_circuit: bool,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let blank = |schema: &str, list: &str| -> Vec<u8> {
        format!(
            "{{\n  \"schema\": \"{schema}\",\n  \"name\": \"{project}\",\n  \"{list}\": []\n}}\n"
        )
        .into_bytes()
    };
    let circuit = |out: &mut Vec<(String, Vec<u8>)>| -> Result<(), String> {
        let mut ids = lince_ecad::kicad::Identities::fresh();
        let files = lince_ecad::kicad::sheet::blank_files(project, &mut ids)
            .map_err(|detail| format!("the blank sheet is invalid: {detail}"))?;
        for (relative, bytes) in files {
            out.push((format!("electronics/{relative}"), bytes));
        }
        Ok(())
    };
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    match seed {
        Seed::Component | Seed::Sheet => circuit(&mut out)?,
        Seed::Protoboard => {
            // A protoboard creates a blank circuit if none is selected: the sheet comes first, so
            // the contact map has an intended net to be compared against from the start.
            if !has_circuit {
                circuit(&mut out)?;
            }
            // The layout the bench's own writer reads back, so the first bench edit on a seeded
            // protoboard restages it rather than failing to read it.
            let layout = lince_ailuros_project::bench::LayoutDoc::new(project, bench::PITCH_NM)
                .write()
                .map_err(|e| format!("the blank layout is invalid: {e}"))?;
            out.push(("bench/layout.json".to_owned(), layout));
            out.push((
                "bench/contacts.csv".to_owned(),
                format!(
                    "{}\n",
                    lince_ailuros_project::sources::CONTACTS_HEADER.join(",")
                )
                .into_bytes(),
            ));
        }
        Seed::Part => out.push((
            format!("mechanical/{project}.json"),
            blank("ailuros.features/1", "features"),
        )),
        Seed::Assembly => out.push((
            "assembly/bindings.json".to_owned(),
            blank("ailuros.bindings/1", "bindings"),
        )),
        Seed::Experiment => out.push((
            format!("experiments/{project}.json"),
            blank("ailuros.experiment/1", "probes"),
        )),
    }
    Ok(out)
}

/// Previews a typed edit, reports exactly what it would restage, and applies it as one guarded
/// journal edit.
///
/// Every editor's explicit acceptance goes through here and nowhere else: the preview names the
/// sources it restages, the results it makes stale, its findings and its conflicts, and a refusal
/// from the codec or the session is surfaced verbatim rather than softened. Nothing here writes a
/// source behind the session's back.
pub(crate) fn apply_edit(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    what: &str,
    edit: lince_ailuros_project::session::Edit,
) {
    let previewed = shared.session.borrow().preview(&edit);
    let preview = match previewed {
        Ok(preview) => preview,
        Err(e) => return view.say(w, refusal(what, &e)),
    };
    let summary = format!(
        "{what} · {} source(s) restaged: {} · {} object(s) targeted · {} result(s) made stale · {} \
         finding(s) · {} conflict(s)",
        preview.sources.len(),
        if preview.sources.is_empty() {
            "none".to_owned()
        } else {
            preview.sources.join(", ")
        },
        preview.targets.len(),
        preview.stale.len(),
        preview.findings.len(),
        preview.conflicts.len()
    );
    if !preview.conflicts.is_empty() {
        let each = preview
            .conflicts
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        return view.say(w, format!("{summary} · nothing was written: {each}"));
    }
    let applied = shared.session.borrow_mut().apply(preview);
    match applied {
        Ok(applied) => {
            *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
            shared.changed(w);
            view.say(
                w,
                format!(
                    "{summary} · applied as one guarded edit at generation {} · {} changed · {} \
                     stale",
                    applied.generation.0,
                    applied.changed.len(),
                    applied.stale.len()
                ),
            );
        }
        Err(e) => view.say(w, format!("{summary} · {}", refusal(what, &e))),
    }
}

/// A KiCad identity source for one authoring step of this project. Every call draws a new seed
/// from the session's one generator, so two presses of Label net or two minting Accepts in a
/// session never claim the same UUID. The generator is seeded from the project and the files the
/// session holds when it first mints, so the same authoring from the same start still writes the
/// same sheet, and a reopened project (which holds the UUIDs minted before) starts elsewhere.
pub(crate) fn identities(shared: &Rc<Shared>) -> lince_ecad::kicad::Identities {
    let read = shared.session.borrow().read_set();
    minted(&mut shared.minting.borrow_mut(), &shared.project.0, &read)
}

/// [`identities`] over the session's generator: made from `project` and `read` (path -> digest)
/// when there is none yet, then advanced once per call.
fn minted(
    generator: &mut Option<lince_ecad::kicad::Identities>,
    project: &str,
    read: &BTreeMap<String, String>,
) -> lince_ecad::kicad::Identities {
    let generator = generator.get_or_insert_with(|| {
        let held: Vec<String> = read
            .iter()
            .map(|(path, digest)| format!("{path}={digest}"))
            .collect();
        lince_ecad::kicad::Identities::seeded(&format!("{project}\n{}", held.join("\n")))
    });
    lince_ecad::kicad::Identities::seeded(&generator.next())
}

/// The panel row and the panel it switches to. Switching never touches the selection, which lives
/// in the session, so a narrow display can show the editor and the Inspector in turn and lose
/// nothing.
fn panels(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, body);
    for (index, label) in [
        (0u8, "Project"),
        (1, "Inspector"),
        (2, "Tools"),
        (3, "Dependencies"),
        (4, "History"),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let already = w.get(v.tab) == index;
            // Only Inspector owns the compact view. Reselecting Tools
            // must keep the open study and its unsaved fields alive.
            if !already {
                w.set(v.tab, index);
                w.set(v.expanded, true);
            } else if index == 1 {
                let shown = w.get(v.expanded);
                w.set(v.expanded, !shown);
            }
            v.say(w, format!("{label} · the selection is unchanged"));
        });
    }
    let host = look::column(w, body, look::CASTLE_GAP);
    let keys = view.clone();
    let built = view.clone();
    look::keyed(
        w,
        host,
        move |w| vec![w.get(keys.tab)],
        move |w, parent, tab| match tab {
            1 => inspector::panel(w, parent, &built),
            2 => tools::panel(w, parent, &built),
            3 => project::dependencies(w, parent, &built),
            4 => project::history(w, parent, &built),
            _ => {
                let section = project::contents(w, parent, &built);
                structure::status(w, section, &built);
                inventory::status(w, section, &built);
                section
            }
        },
    );
}

/// A named section: a group for the test protocol and a title for a reader.
///
/// The visible title carries no accessible name of its own, so the Label names of this Castle stay
/// exactly its status lines and the cases can target them without ambiguity.
pub(crate) fn group(w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
    // Keep a press local to this group. A single scroll owner would rebuild every
    // visible editor, including the bench, just to paint one button's down state.
    let section = w.owner_node(
        parent,
        NodeKind::Box,
        look::column_layout().gap(look::CASTLE_GAP),
        Visual::NONE,
    );
    w.semantics(
        section,
        Semantics {
            role: Role::Group,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    w.label(
        section,
        LayoutStyle::default(),
        look::text(look::BODY, look::ACCENT),
        name,
    );
    section
}

/// A caption with no accessible name of its own.
pub(crate) fn caption(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    w.label(
        parent,
        LayoutStyle::default(),
        look::text(look::SMALL, look::MUTED),
        s,
    )
}

/// A readable line for one reference: its discipline, its kind and its identity, with the
/// occurrence path when it has one.
pub(crate) fn describe(object: &ObjectRef) -> String {
    let occurrence = object.occurrence_path();
    let where_ = if occurrence.is_empty() {
        String::new()
    } else {
        format!(" at {occurrence}")
    };
    format!("{} · {}{where_}", object.discipline, object.key)
}

/// A quantity as a builder reads it: the number with its unit, kept as selectable text so a
/// measured value stays readable when its drawing is unloaded.
pub(crate) fn quantity(q: Option<&objects::Quantity>) -> String {
    match q {
        Some(q) => q.text.clone(),
        None => "no value".to_owned(),
    }
}

/// A row of a list: one focusable control under a stable name, its label the row's text, so a case
/// reaches the n-th row by name and a builder reaches it with keys alone.
///
/// Up and Down move between the rows of a list, Enter and Space choose one, and Escape gives focus
/// back, so the selected item is reachable and returnable from without a pointer.
pub(crate) fn row_button(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    text: &str,
    choose: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let owned: Arc<str> = Arc::from(text);
    let shown = owned.clone();
    let n = look::bound_button(w, parent, name, move |_| shown.clone(), choose);
    look::on_key(w, n, move |w, node, key, repeat| {
        if repeat {
            return false;
        }
        match key {
            // Up and Down walk the list; the Stage's focus ring shows where the walk is.
            0xff52 => step_focus(w, node, -1),
            0xff54 => step_focus(w, node, 1),
            0xff1b => give_back(w, node),
            _ => false,
        }
    });
    look::tip(w, n, &owned, false);
    n
}

/// Escape: the focus goes back to where `Go to selection` took it from, or nowhere.
fn give_back(w: &mut World, node: NodeIdx) -> bool {
    let item = w.rows.item[node as usize];
    let back = view_of(w, item)
        .and_then(|view| view.back.take())
        .filter(|n| w.rows.is_live(*n) && w.rows.item[*n as usize] == item);
    w.set_focus(back);
    true
}

/// Moves the focus `by` places along the focus order of `node`'s item: how a builder reaches the
/// selected item and returns using keys alone.
fn step_focus(w: &mut World, node: NodeIdx, by: isize) -> bool {
    let item = w.rows.item[node as usize];
    let order = w.focus_order(item);
    let Some(at) = order.iter().position(|n| *n == node) else {
        return false;
    };
    let next = at as isize + by;
    if next < 0 || next as usize >= order.len() {
        return false;
    }
    w.set_focus(Some(order[next as usize]));
    true
}

/// A [`row_button`] for one object: choosing it is `choose`, and `Go to selection` focuses it when
/// `object` is the session's selection, so the selected item is reached with keys alone.
pub(crate) fn object_row(
    w: &mut World,
    parent: NodeIdx,
    name: &'static str,
    text: &str,
    object: &ObjectRef,
    choose: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = row_button(w, parent, name, text, choose);
    let item = w.rows.item[n as usize];
    let sessions = sessions(w);
    let mut rows = sessions.rows.borrow_mut();
    // Rows of a panel drawn again are freed: only live rows of their own item are kept.
    rows.retain(|(at, _, row)| w.rows.is_live(*row) && w.rows.item[*row as usize] == *at);
    rows.push((item, object.to_text(), n));
    n
}

/// `Go to selection`: the row of the selected object in this view takes the focus, and Escape on
/// it gives the focus back. Nothing is selected or changed by going there.
fn go_to(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, body);
    let v = view.clone();
    look::button(w, row, "Go to selection", move |w| {
        let said = go_to_selection(w, &v);
        v.say(w, said);
    });
}

/// Moves the focus to the row of the session's selection in `view`, remembering where it was.
fn go_to_selection(w: &mut World, view: &Rc<Castle>) -> String {
    let Some(shared) = view.shared(w) else {
        return "Open or start a project first.".to_owned();
    };
    let Some(object) = shared.selected() else {
        return "Nothing is selected: choose a source, a finding or a contact first.".to_owned();
    };
    let text = object.to_text();
    let target = sessions(w)
        .rows
        .borrow()
        .iter()
        .rev()
        .find(|(item, at, row)| {
            *item == view.item
                && *at == text
                && w.rows.is_live(*row)
                && w.rows.item[*row as usize] == view.item
        })
        .map(|(_, _, row)| *row);
    let Some(target) = target else {
        return format!(
            "{} has no row in the panels this view shows: open Project or the Inspector, where \
             every selected object is listed.",
            describe(&object)
        );
    };
    view.back.set(w.focus.map(|(_, n)| n));
    w.set_focus(Some(target));
    format!(
        "Focused {}. Up and Down move along the list; Escape returns.",
        describe(&object)
    )
}

/// A measured or computed value as selectable text: a named label (`look::status`) that also takes
/// the focus, so a builder reaches it with keys and copies its text with Ctrl+C. It is drawn from
/// the data, never from a picture, so it stays readable when a drawing is unloaded.
pub(crate) fn value(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    mut text: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let last = Rc::new(RefCell::new(Arc::<str>::from("")));
    let shown = last.clone();
    let n = look::status(w, parent, name, move |w| {
        let now = text(w);
        *shown.borrow_mut() = now.clone();
        now
    });
    let h = w.rows.handlers.entry(n).or_default();
    h.focusable = true;
    h.key_mods = Some(Rc::new(
        move |w: &mut World, n: NodeIdx, key: u32, mods: lince_wire::Mods, repeat: bool| {
            if repeat {
                return false;
            }
            if key == 0xff1b {
                return give_back(w, n);
            }
            if !mods.has(lince_wire::Mods::CTRL) || !matches!(key, 0x63 | 0x43) {
                return false;
            }
            let copied = last.borrow().clone();
            w.copy_text(&copied);
            true
        },
    ));
    n
}

/// The session's typed refusal as a builder reads it, with the recoverable step named.
pub(crate) fn refusal(what: &str, e: &Error) -> String {
    match e {
        Error::Unavailable { capability, reason } => format!(
            "{what} needs {capability}, which is unavailable here: {reason}. The last valid result \
             stays readable."
        ),
        Error::StalePreview { rebase, .. } => {
            format!("{what} was built on fields that have moved: {rebase}")
        }
        Error::Blocked(blocked) => {
            let each = blocked
                .iter()
                .map(|b| b.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            format!(
                "{what} is blocked by the dependency review: {each}. Editing and saving stay available."
            )
        }
        other => format!("{what} was refused: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::write::Expectation;
    use lince_ailuros_project::session::SaveOutcome;

    #[test]
    fn a_press_repaints_only_the_affected_ailuros_group() {
        use lince_content::harness::{StageDouble, headless_content};
        use lince_wire::{ChunkPatch, Lod, Mods, PointerKind, PointerSource, UiEvent, button};

        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [600., 480.]);
        stage.w().add_item(
            1,
            "Ailuros",
            Rc::new(|w: &mut World, _, root| {
                let body = w.node(
                    root,
                    NodeKind::Scroll,
                    LayoutStyle::column().w(Sizing::Fill(1.)).h(Sizing::Fill(1.)).scroll_y(),
                    Visual::NONE,
                );
                let first = group(w, body, "Project");
                look::button(w, first, "Open", |_| {});
                let second = group(w, body, "Bench");
                look::button(w, second, "Inspect", |_| {});
            }),
        );
        stage.place(1, [0., 0.], [580., 460.], Lod::Live);
        stage.pump();
        stage.attach();
        let open = stage.find(Role::Button, "Open").unwrap();
        let inspect = stage.find(Role::Button, "Inspect").unwrap();
        let owner = stage.find(Role::Group, "Project").unwrap();
        stage.click(Role::Button, "Inspect").unwrap();
        assert_eq!(stage.c.w.focus, Some((1, inspect)));
        let w = &stage.c.w;
        assert_eq!(w.rows.boundary[open as usize], owner);
        assert_ne!(w.rows.boundary[inspect as usize], owner);
        let slot = w.items[&1].chunks.iter().position(|&o| o == owner).unwrap() as u32;
        let [x, y, width, height] = stage.node_rect(open).unwrap();
        let (item, node, bind_gen, local, _) =
            stage.hit([x + width / 2., y + height / 2.]).unwrap();
        assert_eq!(node.0, open);
        stage.c.handle(UiEvent::Pointer {
            seq: 40,
            item,
            node,
            bind_gen,
            kind: PointerKind::Press { button: button::LEFT, clicks: 1 },
            local,
            source: PointerSource::Mouse,
            mods: Mods(0),
            pen: None,
            time: 0,
        });
        let down = stage.c.turn().unwrap();
        assert_eq!(down.covers_input, 40);
        let changed: Vec<_> = down.items.iter().flat_map(|u| &u.chunks).collect();
        assert!(matches!(&changed[..], [ChunkPatch::Replace { slot: s, .. }] if *s == slot));
    }

    /// The bytes a builder's own save writes: a new project with one sheet, through the package
    /// writer.
    fn saved(name: &str) -> Vec<u8> {
        let (mut session, _) = Session::new_project(name, Seed::Sheet).expect("a new project");
        let dir = tempfile::tempdir().expect("a scratch directory");
        let path = dir.path().join(format!("{name}.ailuros"));
        let outcome = session
            .save_revision(&path, Expectation::absent())
            .expect("the first save");
        assert!(matches!(outcome, SaveOutcome::Saved { .. }), "{outcome:?}");
        std::fs::read(&path).expect("the saved archive")
    }

    /// An archive declaring a version this reader does not open is refused with its members
    /// listed and kept unconverted (Package, "Unrecognized versions stay available for
    /// inspection"); a version this reader opens adds nothing to its own refusal.
    #[test]
    fn an_unopened_version_keeps_its_members_listed() {
        let bytes = saved("Later");
        assert_eq!(kept_unread(&bytes, lince_ailuros_package::manifest::VERSION), "");
        let said = kept_unread(&bytes, 2);
        assert!(said.contains("version 2 is kept as it is, unconverted"), "{said}");
        assert!(said.contains(lince_ailuros_package::MANIFEST_NAME), "{said}");
    }

    /// **Open example** opens the embedded published divider as a copy with an identity of its own,
    /// linked to the example's revision, holding the example's sheet with J1 and the SENSE net.
    /// A blank sheet holds neither.
    #[test]
    fn the_example_opens_as_a_forked_copy_of_the_published_divider() {
        let example = validated(EXAMPLE.to_vec(), EXAMPLE_NAME).expect("the embedded example opens");
        let copy = example.session.fork(EXAMPLE_COPY).expect("a copy");
        assert_eq!(copy.project().0, EXAMPLE_COPY);
        assert_ne!(copy.project(), example.session.project());
        assert_eq!(
            copy.origin().map(|(project, _)| project),
            Some(example.session.project()),
            "the copy is linked to the example"
        );
        let sheet = std::str::from_utf8(
            copy.bytes_of("electronics/divider.kicad_sch")
                .expect("the example's sheet travels with the copy"),
        )
        .expect("a KiCad sheet is text");
        assert!(sheet.contains("\"SENSE\"") && sheet.contains("\"J1\""), "{sheet}");
        let (blank, _) = Session::new_project("Blank", Seed::Sheet).expect("a blank project");
        assert!(
            !blank
                .sources()
                .values()
                .any(|s| std::str::from_utf8(&s.bytes).is_ok_and(|t| t.contains("\"J1\""))),
            "a blank design is never populated with the example's parts"
        );
    }

    #[test]
    fn a_protoboard_started_from_add_has_an_empty_circuit_in_its_first_revision() {
        let (mut session, _) = Session::new_for_editor(None, "Fresh", Seed::Protoboard).unwrap();
        assert_eq!(session.entry(), "bench/layout.json");
        assert_eq!(session.bytes_of("bench/contacts.csv"), Some(b"part,pin,socket\n".as_slice()));
        let sheet = "electronics/Fresh.kicad_sch";
        assert!(session.bytes_of(sheet).is_some());
        assert!(session.bytes_of("electronics/Fresh.kicad_pro").is_some());
        let first = session.journal_sources().unwrap();
        assert_eq!(first.len(), 7);
        assert!(!first.keys().any(|k| k.ends_with(".kicad_pcb")));
        assert!(add_editor(&mut session, Seed::Sheet).is_err());
        assert!(add_editor(&mut session, Seed::Protoboard).is_err());
        assert_eq!(session.journal_sources().unwrap(), first);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Fresh.ailuros");
        session.save_revision(&path, Expectation::absent()).unwrap();
        let opened = validated(std::fs::read(path).unwrap(), "Fresh.ailuros").unwrap();
        assert_eq!(opened.session.entry(), "bench/layout.json");
        assert_eq!(opened.session.bytes_of(sheet), session.bytes_of(sheet));
        assert!(opened.session.bytes_of("electronics/Fresh.kicad_pro").is_some());
    }

    #[test]
    fn a_library_and_replay_do_not_block_the_first_sheet_or_protoboard() {
        use lince_ailuros_package::Role;
        let example = validated(EXAMPLE.to_vec(), EXAMPLE_NAME).unwrap();
        let library = "electronics/Ailuros.kicad_sym";
        let symbols = example.session.bytes_of(library).unwrap();
        for explicit in [false, true] {
            let (mut session, _) = Session::new_project("Harness", Seed::Experiment).unwrap();
            for path in [library, "electronics/fp-lib-table", "electronics/sym-lib-table"] {
                let bytes = example.session.bytes_of(path).unwrap();
                session.stage_source(path, bytes.to_vec(), Role::Source).unwrap();
            }
            let replay = "bench/replays/independent/freshness.csv";
            session.stage_source(replay, b"reference".to_vec(), Role::Reference).unwrap();
            let before = session.journal_sources().unwrap();
            if explicit {
                assert_eq!(add_editor(&mut session, Seed::Sheet).unwrap().len(), 2);
            }
            let first = session.journal_sources().unwrap();
            let added = add_editor(&mut session, Seed::Protoboard).unwrap();
            assert_eq!(added.len(), if explicit { 2 } else { 4 });
            assert_eq!(session.bytes_of(library), Some(symbols));
            assert!(session.bytes_of("electronics/Harness.kicad_sch").is_some());
            assert!(session.bytes_of("electronics/Harness.kicad_pro").is_some());
            assert!(session.bytes_of("bench/layout.json").is_some());
            assert!(session.bytes_of("bench/contacts.csv").is_some());
            assert_eq!(session.bytes_of(replay), Some(b"reference".as_slice()));
            assert!(add_editor(&mut session, Seed::Sheet).is_err());
            assert!(add_editor(&mut session, Seed::Protoboard).is_err());
            let both = session.journal_sources().unwrap();
            session.undo().unwrap();
            assert_eq!(session.journal_sources().unwrap(), first);
            if explicit {
                session.undo().unwrap();
                assert_eq!(session.journal_sources().unwrap(), before);
                session.redo().unwrap();
            }
            session.redo().unwrap();
            assert_eq!(session.journal_sources().unwrap(), both);
        }
    }

    /// A seeded protoboard is one the bench's own writer reads back: its layout types as the
    /// current `LayoutDoc` and its contact table has the plan's `part,pin,socket` header, so the
    /// first bench edit restages them rather than failing to read them. Without a circuit it
    /// seeds the blank sheet first; with one it adds none.
    #[test]
    fn a_seeded_protoboard_is_read_back_by_the_bench_writer() {
        let members = seed_members("Board", Seed::Protoboard, false).expect("the seed");
        let layout = &members
            .iter()
            .find(|(path, _)| path == "bench/layout.json")
            .expect("a layout")
            .1;
        let typed: lince_ailuros_project::bench::LayoutDoc =
            serde_json::from_slice(layout).expect("the layout types as the bench writer reads it");
        assert_eq!(typed.write().expect("it writes"), *layout);
        lince_ailuros_project::bench::LayoutDoc::read(layout).expect("the layout validates");
        let contacts = &members
            .iter()
            .find(|(path, _)| path == "bench/contacts.csv")
            .expect("a contact table")
            .1;
        // The plan's header and no row yet: `Contacts::read` refuses a table with no row, so the
        // bench writer starts from an empty table over it.
        assert_eq!(contacts.as_slice(), b"part,pin,socket\n");
        assert!(members.iter().any(|(p, _)| p.starts_with("electronics/")));
        let beside = seed_members("Board", Seed::Protoboard, true).expect("the seed");
        assert!(!beside.iter().any(|(p, _)| p.starts_with("electronics/")));
    }

    /// Opening an archive whose project is already open joins it only when it is the same
    /// revision with the same members. The same labels over other bytes are a named conflict, and
    /// another revision is refused by name rather than silently replaced by the open one.
    #[test]
    fn a_second_archive_of_an_open_project_joins_it_only_when_it_is_the_same_snapshot() {
        use lince_ailuros_package::read::Package;
        use lince_ailuros_package::write::{Snapshot, write_snapshot};

        let dir = tempfile::tempdir().expect("a scratch directory");
        let ours = dir.path().join("Head.ailuros");
        let (mut open, _) = Session::new_project("Head", Seed::Sheet).expect("a new project");
        let revision = match open.save_revision(&ours, Expectation::absent()) {
            Ok(SaveOutcome::Saved { revision, .. }) => revision,
            other => panic!("expected a saved revision, got {other:?}"),
        };
        let inspect = |path: &std::path::Path| {
            let mut archive = Archive::open_path(path).expect("it opens");
            Session::inspect(&mut archive, Limits::DEFAULT).expect("it inspects")
        };
        assert_eq!(joins(&open, &inspect(&ours)), None, "the same snapshot is a second view");

        // The same project and revision labels written over other bytes.
        let mut archive = Archive::open_path(&ours).expect("it opens");
        let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
        let mut theirs = Snapshot::from_package(&package, &mut archive).expect("it reads whole");
        drop(archive);
        theirs
            .members
            .get_mut(
                &lince_ailuros_package::PackagePath::new("electronics/sym-lib-table")
                    .expect("a path"),
            )
            .expect("the library table is a member")
            .bytes
            .extend_from_slice(b"# added elsewhere\n");
        let other = dir.path().join("Head-elsewhere.ailuros");
        write_snapshot(&theirs, &other, &Expectation::absent(), Limits::DEFAULT)
            .expect("the other archive is written");
        let listed = inspect(&other);
        assert_eq!(listed.revision, revision, "the same labels");
        let why = joins(&open, &listed).expect("other content is a conflict");
        assert!(
            why.starts_with(&format!(
                "conflict: the destination holds Head at {revision} with different content ("
            )),
            "{why}"
        );
        assert!(why.contains("electronics/sym-lib-table"), "{why}");

        // A later revision of the same project: ours, reopened elsewhere, edited and saved.
        let later = dir.path().join("Head-later.ailuros");
        let mut archive = Archive::open_path(&ours).expect("it opens");
        let (mut elsewhere, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
        drop(archive);
        elsewhere
            .stage_source(
                "bench/contacts.csv",
                b"part,pin,socket\n".to_vec(),
                lince_ailuros_package::Role::Source,
            )
            .expect("the edit stages");
        let next = match elsewhere.save_revision(&later, Expectation::absent()) {
            Ok(SaveOutcome::Saved { revision, .. }) => revision,
            other => panic!("expected a saved revision, got {other:?}"),
        };
        assert_ne!(next, revision, "a new revision");
        assert_eq!(
            joins(&open, &inspect(&later)).as_deref(),
            Some(format!("Head is already open here at {revision}, and it claims {next}").as_str())
        );
    }

    /// Project contents is what [`Session::inspect`] answered: each member's path, role, origin
    /// and digest as declared, and a member no source family claims kept and marked read-only.
    #[test]
    fn project_contents_are_the_inspected_members_and_an_unfamiliar_one_is_read_only() {
        use lince_ailuros_project::session::{Inventory, Listed};
        let bytes = saved("Head");
        let v = validated(bytes.clone(), "Head.ailuros").expect("it opens");
        let mut archive = Archive::from_bytes(bytes).expect("it reads");
        let inspected = Session::inspect(&mut archive, Limits::DEFAULT).expect("it inspects");
        assert_eq!(
            v.contents.iter().map(|c| (&c.path, &c.digest)).collect::<Vec<_>>(),
            inspected.files.iter().map(|f| (&f.path, &f.digest)).collect::<Vec<_>>()
        );
        let sheet = v
            .contents
            .iter()
            .find(|c| c.path.ends_with(".kicad_sch"))
            .expect("the sheet");
        assert_eq!(sheet.origin, "authored in this project");
        assert_eq!(sheet.unavailable, None);

        let unfamiliar = Inventory {
            files: vec![Listed {
                path: "notes/bench-log.txt".to_owned(),
                role: lince_ailuros_package::Role::Evidence,
                digest: "ab".repeat(32),
                inputs: Vec::new(),
                producer: None,
                family: None,
            }],
            ..inspected
        };
        let shown = project::contents_of(&unfamiliar);
        assert_eq!(shown[0].origin, "a recorded observation, immutable");
        assert_eq!(
            shown[0].unavailable.as_deref(),
            Some("no known source family claims it · kept intact, read-only")
        );
    }

    /// What a granted `.ailuros` is decided by the bounded reader, never by its suffix: a real
    /// archive opens with its inventory; text, a PDF and a damaged archive that carry the suffix
    /// are each refused with a reason that names the file, and nothing opens.
    #[test]
    fn a_granted_archive_is_validated_before_it_opens_and_a_misleading_one_is_refused() {
        let bytes = saved("Head");
        let v = validated(bytes.clone(), "Head.ailuros").expect("a valid archive opens");
        assert_eq!(v.version, "1");
        assert_eq!(v.opened.display, "Head");
        assert!(
            v.contents.iter().any(|c| c.path.ends_with(".kicad_sch")),
            "{:?}",
            v.contents.iter().map(|c| &c.path).collect::<Vec<_>>()
        );
        assert_eq!(v.session.project(), &v.opened.project);

        let text = validated(b"just some notes\n".to_vec(), "notes.ailuros")
            .err()
            .expect("text is not a project");
        assert!(
            text.starts_with("notes.ailuros is not a readable .ailuros container"),
            "{text}"
        );
        let pdf = validated(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec(), "paper.ailuros")
            .err()
            .expect("a PDF is not a project");
        assert!(pdf.starts_with("paper.ailuros is not a readable"), "{pdf}");
        // One byte of a stored member changed: the container still reads, the digest does not.
        let mut damaged = bytes.clone();
        let at = damaged
            .windows(10)
            .position(|w| w == b"(kicad_sch")
            .expect("the sheet's own bytes, stored")
            + 1;
        damaged[at] ^= 0x01;
        let refused = validated(damaged, "Head.ailuros")
            .err()
            .expect("a damaged archive is refused");
        assert!(refused.starts_with("Head.ailuros "), "{refused}");
    }

    /// The drop route through the Program's own grants and the engine's bounded reader: a dropped
    /// `.ailuros` is granted for reading only and offered the project first; the bytes read
    /// through that grant open as the project, and a misleading file with the suffix is refused by
    /// the reader. Writing through the drop grant is refused: saving takes the separate create
    /// grant **Save revision** asks for. A withdrawn grant reads nothing, so nothing opens.
    #[tokio::test]
    async fn a_dropped_project_opens_through_its_read_grant_and_a_revoked_one_opens_nothing() {
        use engine::file_grants::{SaveOutcome as Written, content_hash};
        use lince_files::drop::{Choice, Dropped, offers};
        use lince_stage::shell::files::{FileGesture, FileOrigin};

        let dir = tempfile::tempdir().expect("a scratch directory");
        let project = dir.path().join("Head.ailuros");
        let archive = saved("Head");
        std::fs::write(&project, &archive).expect("the project on disk");
        let misleading = dir.path().join("notes.ailuros");
        std::fs::write(&misleading, b"just some notes\n").expect("text with the suffix");
        let engine = engine::Engine::open_memory().await.expect("an engine");
        // What a drop on the canvas mints: asked for reading and writing, granted for reading.
        let dropped = |path: &std::path::Path| {
            crate::grants::mint(
                &engine.file_grants,
                &FileGesture {
                    requester: crate::files::DROP_REQUESTER,
                    name: "".into(),
                    paths: vec![path.to_path_buf()],
                    mode: FileMode::ReadWrite,
                    scope: FileScope::File,
                    origin: FileOrigin::Dropped,
                    kept: false,
                },
            )
            .expect("minted")
            .remove(0)
        };
        let (token, grant) = dropped(&project);
        assert_eq!((grant.mode, &*grant.name), (FileMode::Read, "Head.ailuros"));
        let (_, chosen) = offers(
            &Dropped::File {
                place: Arc::from(&*grant.source),
                name: Arc::from(&*grant.name),
            },
            true,
            true,
        );
        assert_eq!(chosen[0].1, Choice::Project, "the project is offered first");

        let bytes = engine
            .fetch_bytes(None, &grant.source, MAX_ARCHIVE)
            .await
            .expect("read through the grant");
        assert_eq!(&*bytes, &archive[..], "the bytes on disk, whole");
        let opened = validated(bytes.to_vec(), &grant.name).expect("the project opens");
        assert_eq!(opened.opened.display, "Head");

        // The drop grant is no place to write: the file keeps its bytes.
        let refused = engine
            .save_file(
                None,
                &grant.source,
                Arc::from(&b"x"[..]),
                Some(content_hash(&archive)),
            )
            .await;
        assert!(matches!(refused, Written::Refused(_)), "{refused:?}");
        assert_eq!(std::fs::read(&project).expect("still there"), archive);
        // Saving asks for a grant of its own, to make a new file; opening only reads.
        assert_eq!(asked(Ask::SaveRevision), (FileMode::Create, FileScope::File));
        assert_eq!(asked(Ask::SaveCopy), (FileMode::Create, FileScope::File));
        assert_eq!(asked(Ask::ExportRevision), (FileMode::Create, FileScope::File));
        // Reconciling names the file a save was going to: it exists, is read, then replaced.
        assert_eq!(asked(Ask::Reconcile), (FileMode::ReadWrite, FileScope::File));
        // A revision is unpacked into a folder that is read and written; one is opened from a
        // folder that is only read.
        assert_eq!(asked(Ask::UnpackFolder), (FileMode::ReadWrite, FileScope::Folder));
        assert_eq!(asked(Ask::OpenFolder), (FileMode::Read, FileScope::Folder));
        assert_eq!(asked(Ask::KicadFolder), (FileMode::Read, FileScope::Folder));
        assert_eq!(asked(Ask::Schema1), (FileMode::Read, FileScope::File));
        // A parts library is a folder that is read; a firmware export a folder that is written.
        assert_eq!(asked(Ask::PartsLibrary), (FileMode::Read, FileScope::Folder));
        assert_eq!(asked(Ask::ExportFolder), (FileMode::ReadWrite, FileScope::Folder));
        assert_eq!(asked(Ask::OpenProject), (FileMode::Read, FileScope::File));
        // A tool's installation is one file granted for reading, never a folder to search.
        assert_eq!(asked(Ask::Installation("ngspice")), (FileMode::Read, FileScope::File));

        // A misleading extension: offered as a project by its suffix, refused by the reader.
        let (_, wrong) = dropped(&misleading);
        let bytes = engine
            .fetch_bytes(None, &wrong.source, MAX_ARCHIVE)
            .await
            .expect("read through the grant");
        let why = validated(bytes.to_vec(), &wrong.name)
            .err()
            .expect("text is not a project");
        assert!(
            why.starts_with("notes.ailuros is not a readable .ailuros container"),
            "{why}"
        );

        // Withdrawn: the same source reads nothing, and the view says so and opens nothing.
        assert!(engine.file_grants.revoke(token));
        let gone = engine
            .fetch_bytes(None, &grant.source, MAX_ARCHIVE)
            .await
            .err()
            .expect("a withdrawn grant reads nothing")
            .to_string();
        assert!(gone.contains("withdrawn"), "{gone}");
        let said = unreadable(&grant.name, &gone);
        assert!(
            said.starts_with("Head.ailuros could not be read: ")
                && said.contains("withdrawn")
                && said.contains("Nothing was opened"),
            "{said}"
        );
    }

    /// 01-project: "report unavailable capabilities when opening". An archive whose sheet
    /// predates the supported KiCad generation opens, says on opening which member is unavailable
    /// and why, and Project contents marks that sheet read-only with the same reason.
    #[test]
    fn an_older_sheet_is_reported_unavailable_on_open_and_read_only_in_contents() {
        use lince_ailuros_package::read::Package;
        use lince_ailuros_package::write::{Snapshot, write_snapshot};

        let bytes = saved("Head");
        let mut archive = Archive::from_bytes(bytes).expect("it reads");
        let package = Package::validate(&mut archive, Limits::DEFAULT).expect("it validates");
        let (session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("original project");
        let mut older = Snapshot::from_package(&package, &mut archive).expect("it reads whole");
        drop(archive);
        let sheet_path = older
            .members
            .keys()
            .find(|member| member.as_str().ends_with(".kicad_sch"))
            .cloned()
            .expect("the sheet is a member");
        let member = older.members.get_mut(&sheet_path).expect("the sheet");
        let text = String::from_utf8(member.bytes.clone()).expect("UTF-8");
        let at = text.find("(version ").expect("a declared version") + "(version ".len();
        let end = at + text[at..].find(')').expect("a closed version");
        member.bytes = format!("{}20171130{}", &text[..at], &text[end..]).into_bytes();
        let sheet = sheet_path.as_str().to_owned();
        let mut members = session.sources().clone();
        members.insert(sheet.clone(), lince_ailuros_project::session::Staged::new(
            member.bytes.clone(), member.role,
        ));
        older.revision = lince_ailuros_project::session::revision_of(
            session.project(), session.entry(), &members,
        ).0;
        let dir = tempfile::tempdir().expect("a scratch directory");
        let path = dir.path().join("Head-older.ailuros");
        write_snapshot(&older, &path, &Expectation::absent(), Limits::DEFAULT)
            .expect("the older archive is written");

        let v = validated(std::fs::read(&path).expect("the archive"), "Head-older.ailuros")
            .expect("an older project still opens");
        let line = project::unavailable_line(&v.unavailable);
        assert!(line.contains(&sheet) && line.contains("predates"), "{line}");
        let mut contents = v.contents.clone();
        project::mark_read_only(&mut contents, &v.session);
        let row = contents.iter().find(|c| c.path == sheet).expect("the sheet row");
        let why = row.unavailable.as_deref().expect("the sheet is read-only");
        assert!(why.contains("predates") && why.ends_with("kept intact, read-only"), "{why}");
        // Every other member stays editable.
        assert!(
            contents
                .iter()
                .filter(|c| c.path != sheet && c.path.ends_with(".kicad_sch"))
                .all(|c| c.unavailable.is_none())
        );
        assert_eq!(
            project::unavailable_line(&[]),
            "nothing: every member and dependency is available here"
        );
    }

    #[test]
    fn every_identity_of_a_session_is_new_and_the_same_start_mints_the_same() {
        let read: BTreeMap<String, String> =
            [("electronics/head.kicad_sch".to_owned(), "d1".to_owned())].into_iter().collect();
        let mut session = None;
        // Two presses in one session: the first UUID of each step differs, and so does every one.
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..4 {
            let mut step = minted(&mut session, "Head", &read);
            for _ in 0..8 {
                assert!(seen.insert(step.next()), "a UUID was claimed twice");
            }
        }
        // The same project from the same files mints the same sequence: authoring is reproducible.
        let first = |read: &BTreeMap<String, String>| {
            let mut fresh = None;
            minted(&mut fresh, "Head", read).next()
        };
        assert_eq!(first(&read), first(&read));
        // A reopened project holds what was minted before, so it starts elsewhere.
        let mut later = read.clone();
        later.insert("electronics/head.kicad_pro".to_owned(), "d2".to_owned());
        assert_ne!(first(&read), first(&later));
        assert!(!seen.contains(&first(&later)));
    }
}
