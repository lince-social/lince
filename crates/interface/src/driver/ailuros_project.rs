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
//! | [`bench`] | The workbench: a flat overhead view and a 3D view at physical scale sharing one selection, with a typed equivalent for every drag |
//! | [`library`] | The library editor: a new component, its behavior, a draft and a published revision |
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
//! **Closing a view releases its subscriptions and deletes no project data** ([`forget`]). When the
//! last view of a session closes while an experiment continues, the session stays in the extension
//! as the run's explicit owner and a notice names it, so the next placed view shows its
//! `Run status` and can press `Stop`.

mod bench;
mod detail;
mod inspector;
mod jobs;
mod library;
mod project;
mod sheet;
mod tools;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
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
}

/// Places `count` more copies of the current definition, sharing it and keeping private state.
///
/// This is the whole of how a copy is made here. `Place in Workspace` calls it with one, and the
/// [`ROOM`] event calls it with the count a case asked for; there is no second path.
pub(crate) fn duplicate(w: &mut World, shared: &Rc<Shared>, count: u64) -> String {
    let count = count.min(MAX_COPIES);
    let selected = shared.selected();
    {
        let mut room = shared.work.room.borrow_mut();
        if room.definition.is_none() {
            // The definition a copy shares: the selection's own when it names one, and otherwise a
            // fresh definition revision for the lamp this bench is building.
            let definition = match selected.as_ref().map(|o| &o.key) {
                Some(ObjectKey::Definition(_)) => selected.clone(),
                _ => ObjectRef::new(
                    shared.project.clone(),
                    Vec::new(),
                    Discipline::Assembly,
                    ObjectKey::Definition(lince_scene::ids::RevisionId::generate()),
                )
                .ok(),
            };
            room.definition = definition;
        }
        for _ in 0..count {
            let slot = lince_scene::ids::SlotId::generate();
            let placement = ObjectRef::new(
                shared.project.clone(),
                Vec::new(),
                Discipline::Assembly,
                ObjectKey::Placement(slot),
            );
            if let Ok(placement) = placement {
                room.state.insert(slot.to_string(), (0, false));
                room.placements.push(placement);
            }
        }
    }
    shared.changed(w);
    let room = shared.work.room.borrow();
    format!(
        "{} copy(ies) placed · all share {} · each keeps its own transition count and its own \
         override, so changing one copy's policy leaves every other copy alone · the path back to \
         the assembly and its bench is kept",
        room.placements.len(),
        room.definition
            .as_ref()
            .map(describe)
            .unwrap_or_else(|| "no definition".to_owned())
    )
}

/// The [`ROOM`] event arrived: the copies go into the project this Workspace has open.
fn furnish(w: &mut World, count: u64) {
    let Some(sessions) = w.ext::<Sessions>() else {
        return;
    };
    let attached: Option<(Rc<Castle>, Rc<Shared>)> = sessions
        .views
        .borrow()
        .iter()
        .find(|v| !v.gone.get() && v.shared.borrow().is_some())
        .and_then(|v| v.shared().map(|s| (v.clone(), s)));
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
/// again. When the view that went was the last of a session with a run still going, that session is
/// the run's explicit owner: a notice names it and the project, and the next placed view shows the
/// run in `Run status` and can press `Stop`.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(sessions) = w.ext::<Sessions>() else {
        return;
    };
    let mut orphaned: Vec<Arc<str>> = Vec::new();
    sessions.views.borrow_mut().retain(|view| {
        let gone = items.contains(&view.item);
        if gone {
            view.gone.set(true);
            // The subscription this view opened on the device list, and nothing else.
            if let Some(sub) = view.devices.get() {
                lince_life::form::close_rows(w, sub);
            }
            // The session's own subscription, released explicitly, and this view's hold on the
            // shared state. The project's own data stays in `Sessions::open` whatever happens here.
            if let Some(subscription) = view.subscription.borrow_mut().take() {
                subscription.release();
            }
            view.shared.borrow_mut().take();
        }
        !gone
    });
    let held: Vec<ProjectId> = sessions
        .views
        .borrow()
        .iter()
        .filter_map(|v| v.shared.borrow().as_ref().map(|s| s.project.clone()))
        .collect();
    for (project, shared) in sessions.shared.borrow().iter() {
        if held.contains(project) {
            continue;
        }
        shared.owner.set(None);
        if let Some(running) = shared.running.borrow().as_ref() {
            orphaned.push(Arc::from(format!(
                "The {} run of project {project} is still going with no view (its last owner was \
                 item {:?}). Its session owns it now: place an Ailuros Project Castle and press \
                 Stop to end it.",
                running.kind,
                shared.owner.get()
            )));
        }
    }
    for notice in orphaned {
        w.notices.push(notice);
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
    pub(crate) owner: Cell<Option<ItemId>>,
    /// Where the next revision is written: the grant's source, never a path.
    pub(crate) destination: RefCell<Option<Arc<str>>>,
    /// The destination's last accepted stamp, so a concurrent external edit is refused rather than
    /// overwritten.
    pub(crate) stamp: Cell<Option<u64>>,
    /// Where a snapshot is staged before it is published through the write grant.
    pub(crate) staging: RefCell<Option<tempfile::TempDir>>,
    /// The bench, sheet, library and detail state of this project, shared by its views.
    pub(crate) work: bench::Work,
}

impl Shared {
    /// Everything that reads this session is told to read it again.
    pub(crate) fn changed(&self, w: &mut World) {
        let n = w.peek(self.turn).unwrap_or(0);
        w.set(self.turn, n.wrapping_add(1));
    }

    /// The selection now, read without tracking anything.
    pub(crate) fn selected(&self) -> Option<ObjectRef> {
        self.selection.borrow().clone()
    }

    /// Selects `object` for every view of this session.
    pub(crate) fn select(&self, w: &mut World, object: Option<ObjectRef>) {
        *self.selection.borrow_mut() = object;
        self.changed(w);
    }
}

/// One placed Castle.
pub(crate) struct Castle {
    pub(crate) item: ItemId,
    /// The session this view observes, once a project is open. Attaching clones the `Rc` of a
    /// project already open: a second view adds no import, solver, worker or device lease.
    pub(crate) shared: RefCell<Option<Rc<Shared>>>,
    /// The panel this view shows, saved in its settings.
    pub(crate) tab: Signal<u8>,
    /// Which implementation runs, shared by the experiment view and the named-nets view so the
    /// three buttons switch the solve and the partition together. It is
    /// [`crate::driver::experiment::Which`], the type those views take.
    pub(crate) which: Signal<crate::driver::experiment::Which>,
    /// Whether the editor groups are shown beside Project and the Inspector. On a narrow display a
    /// second press of `Inspector` folds them away and `Show controls` brings them back; the
    /// selection lives in the session, so neither loses it.
    pub(crate) expanded: Signal<bool>,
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
}

impl Castle {
    /// Says `message` in this view's own notice line.
    pub(crate) fn say(&self, w: &mut World, message: impl Into<Arc<str>>) {
        w.set(self.notice, message.into());
    }

    /// The shared state, when a project is open in this view.
    pub(crate) fn shared(&self) -> Option<Rc<Shared>> {
        self.shared.borrow().clone()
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
    /// The physical unit bound to this view's placement. Its activation is never saved: a reopened
    /// binding is present and inactive until `Enable device` is pressed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection: Option<Saved>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pinned: Option<Saved>,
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
    /// What settings keep of `object`, when every part of it can be written as text.
    ///
    /// A selection inside a composition carries scene slot ids, which have no text form that reads
    /// back, so it is not saved and the reopened view reports it as lost rather than resolving
    /// something else.
    fn of(object: &ObjectRef) -> Option<Saved> {
        if !object.occurrence.is_empty() {
            return None;
        }
        Some(Saved {
            project: object.project.0.clone(),
            discipline: object.discipline.id().to_owned(),
            kind: object.key.kind().to_owned(),
            parts: object
                .key
                .components()
                .into_iter()
                .map(|(field, value)| (field.to_owned(), value))
                .collect(),
        })
    }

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
    let sessions = Rc::new(Sessions {
        open: RefCell::default(),
        shared: RefCell::default(),
        views: RefCell::default(),
        asking: RefCell::default(),
        listening: Cell::new(false),
    });
    w.set_ext(sessions.clone());
    if !sessions.listening.replace(true) {
        let heard = sessions.clone();
        let root = w.rt.root();
        // A read-only affordance outside the edit path: a case asks for a room of copies, and the
        // copies are made by exactly the code a builder's own copy uses.
        let room = w.rt.event_name(ROOM);
        w.within(root, |w| {
            w.listen(room, |w, msg| {
                if let Some(count) = msg.payload.downcast_ref::<u64>() {
                    furnish(w, *count);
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

impl Sessions {
    /// Whether `item` was waiting for the picker, and for what; it no longer is.
    fn answered(&self, item: ItemId) -> Option<Ask> {
        let mut asking = self.asking.borrow_mut();
        let at = asking.iter().position(|(i, _)| *i == item)?;
        Some(asking.remove(at).1)
    }
}

/// The shared state of `project`, for work that lands after the view that started it has gone.
#[allow(dead_code, reason = "no caller yet, not even a test")]
pub(crate) fn shared_of(w: &World, project: &ProjectId) -> Option<Rc<Shared>> {
    let sessions = w.ext::<Sessions>()?;
    let found = sessions.shared.borrow().get(project).cloned();
    found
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
    let (mode, scope) = match ask {
        Ask::OpenProject | Ask::Replay => (FileMode::Read, FileScope::File),
        Ask::SaveRevision | Ask::SaveCopy => (FileMode::Create, FileScope::File),
    };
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

/// A grant arrived for `item`: the bytes are read through it, and nothing is opened by a path.
fn granted(w: &mut World, item: ItemId, ask: Ask, source: &str, name: &str) {
    let Some(view) = view_of(w, item) else { return };
    match ask {
        Ask::OpenProject => {
            view.say(w, format!("Reading {name} through its grant…"));
            open_granted(w, item, source, name);
        }
        Ask::Replay => inspector::replay_granted(w, &view, source, name),
        Ask::SaveRevision | Ask::SaveCopy => {
            let Some(shared) = view.shared() else {
                return view.say(w, "Open or start a project before saving it.");
            };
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
    let id = w.fetch(&place, MAX_ARCHIVE);
    let root = w.rt.root();
    let done = Cell::new(false);
    w.within(root, move |w| {
        w.effect(move |w| {
            if done.get() {
                return;
            }
            let Some(got) = w.fetched(id) else { return };
            done.set(true);
            let place = place.clone();
            let label = label.clone();
            w.untrack(move |w| {
                let Some(view) = view_of(w, item) else { return };
                match got {
                    Ok(bytes) => match adopt(w, &view, bytes.to_vec(), &place, &label) {
                        Ok(message) => view.say(w, message),
                        Err(why) => view.say(w, why),
                    },
                    Err(why) => view.say(w, format!("{label} could not be read: {why}")),
                }
            });
        });
    });
}

/// Inspects, validates and opens `bytes` as a project in `view`.
fn adopt(
    w: &mut World,
    view: &Rc<Castle>,
    bytes: Vec<u8>,
    place: &str,
    name: &str,
) -> Result<String, String> {
    let limits = Limits::DEFAULT;
    let version = {
        let mut archive = Archive::from_bytes(bytes.clone())
            .map_err(|e| format!("{name} is not a readable .ailuros container: {e}"))?;
        lince_ailuros_package::read::inspect_version(&mut archive)
            .map_err(|e| format!("{name} does not declare a version this reader opens: {e}"))?
    };
    // Inventory, dependencies and integrity, without opening the project and without executing
    // anything. The payload is not needed here; that it answers at all is.
    {
        let mut archive = Archive::from_bytes(bytes.clone()).map_err(|e| e.to_string())?;
        Session::inspect(&mut archive, limits)
            .map(|_| ())
            .map_err(|e| format!("{name} was refused before opening: {e}"))?;
    }
    let (contents, inventory) = {
        let mut archive = Archive::from_bytes(bytes.clone()).map_err(|e| e.to_string())?;
        let package = Package::validate(&mut archive, limits)
            .map_err(|e| format!("{name} failed validation: {e}"))?;
        let contents = project::contents_of(&package);
        let inventory = project::inventory_of(&package, &mut archive)?;
        (contents, inventory)
    };
    let mut archive = Archive::from_bytes(bytes).map_err(|e| e.to_string())?;
    let (session, opened) = Session::open(&mut archive, limits)
        .map_err(|e| format!("{name} could not be opened: {e}"))?;
    let shared = install(w, view, session, opened.project.clone());
    *shared.work.contents.borrow_mut() = contents;
    *shared.work.dependencies.borrow_mut() = inventory;
    view.kept.borrow_mut().source = Some(place.to_owned());
    view.kept.borrow_mut().pending = None;
    view.kept.borrow_mut().name = Some(opened.display.clone());
    // A restored binding is present and inactive: reconnecting reactivates nothing.
    *shared.work.unit.borrow_mut() = view.kept.borrow().unit.clone();
    shared.work.active.set(false);
    *shared.work.origin.borrow_mut() = bench::Origin::Simulated;
    let lost = restore_selection(view, &shared);
    shared.changed(w);
    let unavailable = opened.capabilities.iter().filter(|c| !c.available).count();
    Ok(format!(
        "Opened {} · version {version} · {} capabilities unavailable here{lost}",
        opened.display, unavailable
    ))
}

/// Starts a project with one valid, empty source for `first` and nothing else.
pub(crate) fn start(w: &mut World, view: &Rc<Castle>, name: &str, first: Seed) {
    let name = if name.trim().is_empty() {
        "Untitled project"
    } else {
        name.trim()
    };
    match Session::new_project(name, first) {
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

/// Attaches `view` to `project`, sharing the session of a project already open.
fn install(w: &mut World, view: &Rc<Castle>, session: Session, project: ProjectId) -> Rc<Shared> {
    let sessions = sessions(w);
    // The session map is the authority on what is open; the shared view state follows it.
    let already = sessions.open.borrow().contains_key(&project);
    let existing = sessions.shared.borrow().get(&project).cloned();
    if let Some(shared) = existing.filter(|_| already) {
        // A second view of a project already open: the same `Rc`, one more subscription, and no
        // import, solver, worker or device lease of its own. The session just built is dropped
        // here rather than replacing the one the other views observe.
        drop(session);
        let subscription = shared.session.borrow_mut().attach();
        *view.subscription.borrow_mut() = Some(subscription);
        *view.shared.borrow_mut() = Some(shared.clone());
        return shared;
    }
    let mut session = session;
    // The bench discipline's own writer, so an `Edit::Bench` restages the contact table and the
    // layout document instead of publishing an edit that changes no byte.
    session.install_writer(Discipline::Bench, bench::writer);
    let cell = Rc::new(RefCell::new(session));
    sessions
        .open
        .borrow_mut()
        .insert(project.clone(), cell.clone());
    let root = w.rt.root();
    let turn = w.within(root, |w| w.signal(0u64));
    let shared = Rc::new(Shared {
        project: project.clone(),
        session: cell,
        selection: RefCell::default(),
        pinned: RefCell::default(),
        turn,
        running: RefCell::default(),
        owner: Cell::new(Some(view.item)),
        destination: RefCell::default(),
        stamp: Cell::new(None),
        staging: RefCell::default(),
        work: bench::Work::new(w, root),
    });
    sessions.shared.borrow_mut().insert(project, shared.clone());
    let subscription = shared.session.borrow_mut().attach();
    *view.subscription.borrow_mut() = Some(subscription);
    *view.shared.borrow_mut() = Some(shared.clone());
    // What this installation's composed runner can serve, merged into the session's own report, so
    // every plan names the capabilities that are really missing here rather than guessing.
    let runner = tools::runner(w);
    shared.session.borrow_mut().offer(runner.as_ref());
    shared
}

/// Attaches `view` to a project it just forked: a new identity, its own session, and none of the
/// forked project's view state.
pub(crate) fn install_forked(
    w: &mut World,
    view: &Rc<Castle>,
    session: Session,
    project: ProjectId,
) {
    let inherited = view.shared().map(|s| {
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
        (kept.selection.clone(), kept.pinned.clone())
    };
    let mut lost: Vec<String> = Vec::new();
    let mut previous: Vec<ObjectRef> = Vec::new();
    for saved in [selection.clone(), pinned.clone()].into_iter().flatten() {
        match saved.object() {
            Ok(object) => previous.push(object),
            Err(why) => lost.push(why),
        }
    }
    // The session decides which of them still resolves at the opened revision. Nothing here
    // invents an identity for one that does not.
    let (restored, gone) = shared.session.borrow().restore_selection(&previous);
    for object in &gone {
        lost.push(format!("{} no longer resolves", describe(object)));
    }
    let wanted = |saved: &Option<Saved>| -> Option<ObjectRef> {
        let saved = saved.as_ref()?;
        let object = saved.object().ok()?;
        restored.iter().find(|kept| **kept == object).cloned()
    };
    *shared.selection.borrow_mut() = wanted(&selection);
    *shared.pinned.borrow_mut() = wanted(&pinned);
    if lost.is_empty() {
        String::new()
    } else {
        format!(" · {} selection(s) lost: {}", lost.len(), lost.join("; "))
    }
}

fn open(w: &mut World, item: ItemId, title: &str, settings: &[(Text, Value)], pid: Pid) {
    let kept = Kept::read(settings);
    // A view's own signals live in the root scope, as every placed component's do: they outlive
    // the item's builder, which is rebuilt whenever the element is laid out again.
    let root = w.rt.root();
    let (tab, which, expanded, notice) = w.within(root, |w| {
        (
            w.signal(kept.tab),
            w.signal(crate::driver::experiment::Which::default()),
            w.signal(true),
            w.signal(Arc::<str>::from(NO_PROJECT)),
        )
    });
    let castle = Rc::new(Castle {
        item,
        shared: RefCell::default(),
        tab,
        which,
        expanded,
        notice,
        kept: RefCell::new(kept.clone()),
        subscription: RefCell::default(),
        devices: Cell::new(None),
        gone: Cell::new(false),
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
            if let Some(shared) = saver.shared() {
                kept.selection = shared.selection.borrow().as_ref().and_then(Saved::of);
                kept.pinned = shared.pinned.borrow().as_ref().and_then(Saved::of);
                kept.unit = shared.work.unit.borrow().clone();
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
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| controls(w, item, root, &caption, &castle)),
    );
}

fn controls(w: &mut World, item: ItemId, root: NodeIdx, caption: &str, view: &Rc<Castle>) {
    let frame = look::castle_frame(w, root, caption);
    let body = w.node(
        frame,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(5.)
            .scroll_y(),
        Visual::NONE,
    );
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
        let v = view.clone();
        look::status(w, body, "Ailuros Project notice", move |w| w.get(v.notice));
    }
    {
        let v = view.clone();
        look::status(w, body, "Room placements", move |w| {
            let Some(shared) = v.shared() else {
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
    offer(w, body, view);
    toolbar(w, body, view);
    mounted(w, item, body, view);
    jobs::controls(w, body, view);
    project::controls(w, body, view);
    inspector::controls(w, body, view);
    editors(w, body, view);
    panels(w, body, view);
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
    let which = view.which;
    // Rebuilt when the project changes, and only then: a different project is a different circuit,
    // so the run and the partition of the one before it are released with it. Folding the editors
    // away does not reach here, so a run survives switching to the Inspector.
    look::keyed(
        w,
        host,
        move |w| {
            let _ = w.get(keys.tab);
            vec![
                keys.shared()
                    .map(|shared| shared.project.0.clone())
                    .unwrap_or_else(|| NO_PROJECT_ID.to_owned()),
            ]
        },
        move |w, parent, project| {
            let column = look::column(w, parent, look::CASTLE_GAP);
            let section = group(w, column, "Bench");
            crate::driver::experiment::view(w, item, section, which);
            let section = group(w, column, "Sheet");
            crate::driver::named_nets::view(w, item, section, ProjectId(project.clone()), which);
            column
        },
    );
}

/// The choice a granted `.ailuros` is offered with, before anything reads it.
///
/// The suffix offers the opener and nothing more. `Open as project` hands the bytes to the bounded
/// reader, which validates them and reports a misleading extension with a readable reason; `Open as
/// text` places the code editor over the very same grant, so the fallback needs no second grant and
/// loses nothing.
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
                bench::controls(w, column, &built);
                library::controls(w, column, &built);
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
    let Some(shared) = view.shared() else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let session = shared.session.borrow();
    match session.base() {
        Some(revision) => Arc::from(format!("{} · revision {revision}", shared.project)),
        None => Arc::from(format!("{} · unsaved draft", shared.project)),
    }
}

/// How many accepted edits this draft carries beyond the revision it is based on.
fn changes_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared() else {
        return Arc::from("0 draft edits");
    };
    let _ = w.get(shared.turn);
    let session = shared.session.borrow();
    let unsaved = session.unsaved();
    Arc::from(format!(
        "{} draft edit(s) since the opened base · {} unsaved source(s){}",
        session.generation().0,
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
        let v = view.clone();
        look::button(w, row, "Open example", move |w| {
            // An example is a deliberate copy, never the content of a blank design.
            let typed = look::field_text(w, name);
            let chosen = if typed.trim().is_empty() {
                "Divider example copy".to_owned()
            } else {
                typed
            };
            start(w, &v, &chosen, Seed::Sheet);
            v.say(
                w,
                "Started a deliberate copy of the divider example. A blank design is never \
                 populated with example parts: press New project for one.",
            );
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
            let Some(shared) = v.shared() else {
                return v.say(w, "Open or start a project first.");
            };
            let done = {
                let mut session = shared.session.borrow_mut();
                if redo { session.redo() } else { session.undo() }
            };
            match done {
                Ok(applied) => {
                    shared.changed(w);
                    v.say(
                        w,
                        format!(
                            "{label} · generation {} · {} object(s) changed · {} result(s) stale",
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

/// Seeds one empty, valid source for `seed`.
///
/// With no project open this starts one. With a project already open the seed is staged through
/// `Session::stage_source`, which is the path the session itself names for "adding the first
/// `bench/contacts.csv` to a project that had only a sheet": a *first* source of a discipline is a
/// staging, and an *edit* of one that exists goes through `preview`/`apply`. A discipline that
/// already has a source is told so and named, never overwritten.
///
/// **Add protoboard creates the blank circuit when none is selected**, as the project commands
/// require: the KiCad project, its root sheet and the project-local library tables are authored by
/// `lince_ecad::kicad::sheet::blank_files` first, and then the empty board and its empty contact
/// table. Every document is valid and empty. No example part is ever added.
fn add(w: &mut World, view: &Rc<Castle>, name: &str, seed: Seed) {
    let Some(shared) = view.shared() else {
        return start(w, view, name, seed);
    };
    let project = shared.project.0.clone();
    let existing: Vec<String> = {
        let session = shared.session.borrow();
        let prefix = objects::directory(discipline_of_seed(seed));
        session
            .sources()
            .keys()
            .filter(|path| path.starts_with(prefix))
            .cloned()
            .collect()
    };
    if !existing.is_empty() {
        return view.say(
            w,
            format!(
                "This project already has a {} source ({}). Edit it with the {} editor; Add seeds \
                 a first source and never replaces one.",
                seed_name(seed),
                existing.join(", "),
                seed_name(seed)
            ),
        );
    }
    let members = match seed_members(&project, seed, &shared) {
        Ok(members) => members,
        Err(why) => return view.say(w, why),
    };
    let mut staged: Vec<String> = Vec::new();
    {
        let mut session = shared.session.borrow_mut();
        for (path, bytes) in members {
            if let Err(e) = session.stage_source(&path, bytes, lince_ailuros_package::Role::Source)
            {
                return view.say(w, refusal("Add", &e));
            }
            staged.push(path);
        }
    }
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
    shared: &Rc<Shared>,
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
            let has_circuit = shared
                .session
                .borrow()
                .sources()
                .keys()
                .any(|path| path.starts_with("electronics/"));
            if !has_circuit {
                circuit(&mut out)?;
            }
            out.push((
                "bench/layout.json".to_owned(),
                blank("ailuros.layout/1", "holes"),
            ));
            out.push((
                "bench/contacts.csv".to_owned(),
                b"part,pin,socket\n".to_vec(),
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

/// The KiCad identity source for one project, deterministic in its name so two runs of the same
/// authoring produce the same sheet.
pub(crate) fn identities(shared: &Rc<Shared>) -> lince_ecad::kicad::Identities {
    lince_ecad::kicad::Identities::seeded(&shared.project.0)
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
            w.set(v.tab, index);
            // A second press of the panel already shown folds the editors away, which is how a
            // narrow display swaps between the editor and the Inspector without losing anything.
            if already {
                let shown = w.get(v.expanded);
                w.set(v.expanded, !shown);
            } else {
                w.set(v.expanded, true);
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
            _ => project::contents(w, parent, &built),
        },
    );
}

/// A named section: a group for the test protocol and a title for a reader.
///
/// The visible title carries no accessible name of its own, so the Label names of this Castle stay
/// exactly its status lines and the cases can target them without ambiguity.
pub(crate) fn group(w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
    let section = w.node(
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
    name: &'static str,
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
            0xff1b => {
                w.set_focus(None);
                true
            }
            _ => false,
        }
    });
    look::tip(w, n, &owned, false);
    n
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
