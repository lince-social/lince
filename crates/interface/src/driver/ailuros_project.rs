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
pub(crate) mod workshop;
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

pub const ENTRY: Entry = Entry {
    kind: "workspace.ailuros_project",
    name: "Ailuros Project",
    description: "Create, edit, check and save one portable .ailuros engineering project: parts, sheets, protoboard, experiments and deliveries.",
    size: [1120., 860.],
    group: StoreGroup::Castles,
};

pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget,
    starting: |_| vec![],
    seeded: "workspace.ailuros_project.seeded",
    seed_ops: |_, _| vec![],
};

const KEY: &str = "ailuros.project.v1";

const MAX_ARCHIVE: u64 = 64 * 1024 * 1024;

const EXAMPLE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../ailuros-package/fixtures/Divider.ailuros"
));

pub(crate) fn example_bytes() -> &'static [u8] {
    EXAMPLE
}

const EXAMPLE_NAME: &str = "Divider.ailuros";
pub(super) const STUDY_EXAMPLE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../ailuros-package/fixtures/Divider-study.ailuros"
));

const EXAMPLE_COPY: &str = "Divider example copy";

const NO_PROJECT: &str = "unsaved draft · no project opened";

const NO_PROJECT_ID: &str = "no project opened";

const ROOM: &str = "ailuros-room";

pub(crate) const BACKGROUND: &str = "Ailuros Background Room";

const BACKGROUND_ROOM: &str = "ailuros-background-room";

pub(crate) fn place_background(w: &mut World) -> bool {
    crate::store::add_item_titled(w, ENTRY.kind, BACKGROUND)
}

fn is_background(w: &World, item: ItemId) -> bool {
    w.items.get(&item).is_some_and(|it| &*it.title == BACKGROUND)
}

const HOLD_RUNS: &str = "ailuros-hold-run";
const RELEASE_RUNS: &str = "ailuros-release-run";

const REMOVE: &str = "Remove this Castle from the workspace";

const STOP_ORPHANED: &str = "Stop orphaned work";

const MAX_COPIES: u64 = 4096;

#[derive(Default)]
pub(crate) struct Room {
    pub(crate) definition: Option<ObjectRef>,
    pub(crate) placements: Vec<ObjectRef>,
    pub(crate) state: BTreeMap<String, (u32, bool)>,
    pub(crate) timed: bool,
    pub(crate) retired: Vec<ObjectRef>,
}

pub(crate) fn duplicate(w: &mut World, shared: &Rc<Shared>, count: u64) -> String {
    let count = count.min(MAX_COPIES);
    if count == 0 {
        return "No copy was placed: the count is zero".to_owned();
    }
    if let Err(why) = lamps::sheet::current(w, shared) {
        return format!("No copy was placed · {why}");
    }
    let timed = shared.work.room.borrow().timed;
    let before = {
        let mut lamps = shared.work.lamps.borrow_mut();
        let before = lamps.len();
        if let Err(why) = lamps.place_batch(lamps::now(shared), timed, count) {
            return format!("No copy was placed: {why}");
        }
        before
    };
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
        if let Some(sub) = view.devices.take() {
            lince_life::form::close_rows(w, sub);
        }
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

fn hold_runs(w: &mut World, hold: bool) {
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

pub(crate) struct Sessions {
    open: RefCell<BTreeMap<ProjectId, Rc<RefCell<Session>>>>,
    shared: RefCell<BTreeMap<ProjectId, Rc<Shared>>>,
    views: RefCell<Vec<Rc<Castle>>>,
    asking: RefCell<Vec<(ItemId, Ask)>>,
    listening: Cell<bool>,
    interrupt: Cell<Option<Interrupt>>,
    arriving: Cell<Option<Arrival>>,
    listed: Signal<u64>,
    as_text: RefCell<BTreeMap<String, lince_components::editor::AsText>>,
    rows: RefCell<Vec<(ItemId, String, NodeIdx)>>,
}

impl Drop for Sessions {
    fn drop(&mut self) {
        for session in self.open.borrow().values() {
            if let Ok(session) = session.try_borrow() {
                drafts::closed(&session);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    OpenProject,
    Replay,
    SaveRevision,
    SaveCopy,
    ShareProject { attachment: u64, generation: u64, bundle: bool },
    ExportRevision,
    Reconcile,
    ExportFolder,
    StudyFolder,
    PartsLibrary,
    UnpackFolder,
    ModuleDestination,
    OpenFolder,
    KicadFolder,
    Schema1,
    BehaviorModel { attachment: u64, turn: u64 },
    ExternalModel { attachment: u64, request: u64 },
    Installation(&'static str),
}

pub(crate) struct Shared {
    pub(crate) project: ProjectId,
    pub(crate) session: Rc<RefCell<Session>>,
    pub(crate) selection: RefCell<Option<ObjectRef>>,
    pub(crate) pinned: RefCell<Option<ObjectRef>>,
    pub(crate) turn: Signal<u64>,
    pub(crate) running: RefCell<Option<lince_ailuros_project::jobs::Running>>,
    replay: RefCell<tools::replay::Here>,
    pub(crate) owner: Rc<Cell<Option<ItemId>>>,
    pub(crate) imports: Cell<u64>,
    pub(crate) destination: RefCell<Option<Arc<str>>>,
    pub(crate) stamp: Cell<Option<u64>>,
    pub(crate) staging: RefCell<Option<tempfile::TempDir>>,
    pub(crate) accepted: RefCell<Option<Receipt>>,
    pub(crate) publishing: Cell<bool>,
    pub(crate) pending: RefCell<Option<Receipt>>,
    pub(crate) pending_copy: Cell<bool>,
    pub(crate) work: bench::Work,
    firmware_runs: RefCell<firmware::on_circuit::Runs>,
    knob: Rc<firmware::knob::Knob>,
    pub(crate) minting: RefCell<Option<lince_ecad::kicad::Identities>>,
    pub(crate) exporting: RefCell<Option<lince_ailuros_project::RevisionId>>,
    pub(crate) unreconciled: RefCell<Option<String>>,
    pub(crate) unavailable: RefCell<Vec<String>>,
    pub(crate) unpacking: RefCell<Option<lince_ailuros_project::RevisionId>>,
    pub(crate) capturing: RefCell<Option<String>>,
    pub(crate) captured: RefCell<Option<String>>,
    pub(crate) conflicts: RefCell<Option<unpack::Conflicts>>,
    pub(crate) converting: RefCell<Option<convert::Converting>>,
}

impl Shared {
    pub(crate) fn changed(&self, w: &mut World) {
        workload::event();
        devices::leases::reconcile(w, self);
        devices::calibrate::desk::check(w, self);
        lamps::watch(w, self);
        let n = w.peek(self.turn).unwrap_or(0);
        w.set(self.turn, n.wrapping_add(1));
    }

    pub(crate) fn selected(&self) -> Option<ObjectRef> {
        self.selection.borrow().clone()
    }

    pub(crate) fn select(&self, w: &mut World, object: Option<ObjectRef>) {
        if let Some(selected) = &object {
            self.firmware_runs.borrow_mut().select(selected);
        }
        *self.selection.borrow_mut() = object;
        self.changed(w);
    }
}

pub(crate) struct Castle {
    pub(crate) item: ItemId,
    shared: RefCell<Option<Rc<Shared>>>,
    attached: Signal<u64>,
    pub(crate) tab: Signal<u8>,
    pub(crate) expanded: Signal<bool>,
    reviewing: RefCell<Option<(ProjectId, String)>>,
    pub(crate) notice: Signal<Arc<str>>,
    pub(crate) kept: RefCell<Kept>,
    pub(crate) subscription: RefCell<Option<lince_ailuros_project::session::View>>,
    pub(crate) devices: Cell<Option<lince_content::bus::SubId>>,
    pub(crate) gone: Cell<bool>,
    pub(crate) back: Cell<Option<NodeIdx>>,
    study_export: RefCell<Option<studies::export::Transfer>>,
    external: power::experiment::external::State,
    standalone_knob: Rc<firmware::knob::Knob>,
}

impl Castle {
    pub(crate) fn say(&self, w: &mut World, message: impl Into<Arc<str>>) {
        w.set(self.notice, message.into());
    }

    pub(crate) fn shared(&self, w: &mut World) -> Option<Rc<Shared>> {
        let _ = w.get(self.attached);
        self.shared.borrow().clone()
    }

    pub(crate) fn is_attached(&self) -> bool {
        self.shared.borrow().is_some()
    }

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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Kept {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection: Option<Saved>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pinned: Option<Saved>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compared: Option<String>,
    #[serde(default)]
    tab: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Saved {
    project: String,
    discipline: String,
    kind: String,
    parts: Vec<(String, String)>,
}

impl Saved {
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

#[cfg(test)]
pub(crate) fn kept_of(settings: &[(Text, Value)]) -> (Option<String>, Option<String>, Option<String>) {
    let kept = Kept::read(settings);
    (kept.pending, kept.name, kept.source)
}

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
        members::install(w);
        let heard = sessions.clone();
        let root = w.rt.root();
        let room = w.rt.event_name(ROOM);
        let background_room = w.rt.event_name(BACKGROUND_ROOM);
        let interrupt = w.rt.event_name(super::run::INTERRUPT_EVENT);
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

pub(crate) fn interruption(point: &str) -> Option<Interrupt> {
    Some(match point {
        "after-staging" => Interrupt::AfterStaging,
        "after-verification" => Interrupt::AfterVerification,
        "before-replacement" => Interrupt::BeforeReplacement,
        "after-replacement" => Interrupt::AfterReplacement,
        _ => return None,
    })
}

pub(crate) fn interruption_words(at: Interrupt) -> &'static str {
    match at {
        Interrupt::AfterStaging => "after staging",
        Interrupt::AfterVerification => "after verification",
        Interrupt::BeforeReplacement => "before replacement",
        Interrupt::AfterReplacement => "after replacement, before the receipt was recorded",
    }
}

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

pub(crate) fn take_interrupt(w: &World) -> Option<Interrupt> {
    w.ext::<Sessions>().and_then(|s| s.interrupt.take())
}

impl Sessions {
    fn answered(&self, item: ItemId) -> Option<Ask> {
        let mut asking = self.asking.borrow_mut();
        let at = asking.iter().position(|(i, _)| *i == item)?;
        Some(asking.remove(at).1)
    }
}

pub(crate) fn shared_of(w: &World, project: &ProjectId) -> Option<Rc<Shared>> {
    let sessions = w.ext::<Sessions>()?;
    let found = sessions.shared.borrow().get(project).cloned();
    found
}

pub(crate) fn open_projects(w: &World) -> Vec<Rc<Shared>> {
    let Some(sessions) = w.ext::<Sessions>() else {
        return Vec::new();
    };
    let open: Vec<Rc<Shared>> = sessions.shared.borrow().values().cloned().collect();
    open
}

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

fn unreadable(label: &str, why: &str) -> String {
    format!(
        "{label} could not be read: {why}. Nothing was opened. Press Open and choose the file \
         again to grant it anew."
    )
}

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

struct Validated {
    version: String,
    unavailable: Vec<String>,
    contents: Vec<project::Content>,
    inventory: Vec<lince_ailuros_package::Item>,
    session: Session,
    opened: lince_ailuros_project::session::Opened,
}

fn adopt(
    w: &mut World,
    view: &Rc<Castle>,
    bytes: Vec<u8>,
    place: &str,
    name: &str,
) -> Result<String, String> {
    let read = inspected_only(&bytes, name)?;
    if let Some(why) = open_conflict(w, &read.inspected) {
        return Err(format!(
            "{name} was not opened: {why}. The project already open keeps its draft and its \
             views."
        ));
    }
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

fn open_conflict(
    w: &mut World,
    inspected: &lince_ailuros_project::session::Inventory,
) -> Option<String> {
    let sessions = sessions(w);
    let open = sessions.open.borrow().get(&inspected.project).cloned()?;
    let open = open.borrow();
    joins(&open, inspected)
}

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

struct Read {
    version: String,
    contents: Vec<project::Content>,
    inventory: Vec<lince_ailuros_package::Item>,
    inspected: lince_ailuros_project::session::Inventory,
}

fn inspected_only(bytes: &[u8], name: &str) -> Result<Read, String> {
    let limits = Limits::DEFAULT;
    let version = {
        let mut archive = Archive::from_bytes(bytes.to_vec())
            .map_err(|e| format!("{name} is not a readable .ailuros container: {e}"))?;
        lince_ailuros_package::read::inspect_version(&mut archive)
            .map_err(|e| format!("{name} does not declare a version this reader opens: {e}"))?
    };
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

fn validated(bytes: Vec<u8>, name: &str) -> Result<Validated, String> {
    let read = inspected_only(&bytes, name)?;
    opened_from(bytes, name, read, None)
}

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

fn install(w: &mut World, view: &Rc<Castle>, session: Session, project: ProjectId) -> Rc<Shared> {
    let sessions = sessions(w);
    let already = sessions.open.borrow().contains_key(&project);
    let existing = sessions.shared.borrow().get(&project).cloned();
    if let Some(shared) = existing.filter(|_| already) {
        drop(session);
        shared.imports.set(shared.imports.get().wrapping_add(1));
        join(w, view, &shared);
        return shared;
    }
    if view.shared.borrow().is_some() {
        let_go(w, view);
    }
    let mut session = session;
    session.install_writer(Discipline::Bench, bench::writer);
    session.install_writer(Discipline::Mechanical, part::writer);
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
    members::opened(w, &shared);
    let subscription = shared.session.borrow_mut().attach();
    *view.subscription.borrow_mut() = Some(subscription);
    view.attach(w, Some(shared.clone()));
    let runner = tools::runner(w);
    shared.session.borrow_mut().offer(runner.as_ref());
    let n = w.peek(sessions.listed).unwrap_or(0);
    w.set(sessions.listed, n.wrapping_add(1));
    shared
}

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
    if let Some((contents, dependencies)) = inherited {
        *shared.work.contents.borrow_mut() = contents;
        *shared.work.dependencies.borrow_mut() = dependencies;
    }
    view.kept.borrow_mut().source = None;
    shared.changed(w);
}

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

fn remembered(text: Option<&str>, saved: Option<&Saved>) -> Option<Result<ObjectRef, String>> {
    match (text, saved) {
        (Some(text), _) => Some(ObjectRef::from_text(text).map_err(|e| e.to_string())),
        (None, Some(saved)) => Some(saved.object()),
        (None, None) => None,
    }
}

fn open(w: &mut World, item: ItemId, title: &str, settings: &[(Text, Value)], pid: Pid) {
    let kept = Kept::read(settings);
    let root = w.rt.root();
    let (tab, expanded, notice, attached) = w.within(root, |w| {
        (
            w.signal(kept.tab),
            w.signal(true),
            w.signal(Arc::<str>::from(
                "Start a project, open a file or explore an example.",
            )),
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
    if kept.source.is_none()
        && !w.is_inert(item)
        && let Some(arrival) = sessions(w).arriving.take()
    {
        arrive(w, &arrived, arrival);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arrival {
    Blank,
    Open,
}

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

pub(crate) fn place_blank(w: &mut World) {
    place_from(w, Arrival::Blank);
}

pub(crate) fn place_to_open(w: &mut World) {
    place_from(w, Arrival::Open);
}

pub(crate) fn offers(w: &mut World, parent: NodeIdx) {
    let line = look::wrap_row(w, parent);
    look::button(w, line, NEW_PROJECT_OFFER, place_blank);
    look::button(w, line, "Open .ailuros", place_to_open);
}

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
    w.effect(move |w| {
        if let Some(n) = w.focus_tracked()
            && w.focus_by_keyboard
            && w.focus == Some((item, n))
        {
            w.untrack(|w| w.scroll_into_view(n, margin));
        }
    });
    {
        let v = view.clone();
        look::status(w, body, "Project revision", move |w| revision_text(w, &v));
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
    lamps::display::controls(w, body, view);
    offer(w, body, view);
    toolbar(w, body, view);
    when_open(w, body, view, project_status);
    go_to(w, body, view);
    mounted(w, item, body, view);
    jobs::controls(w, body, view);
    project::controls(w, body, view);
    delivery::controls(w, body, view);
    inspector::controls(w, body, view);
    editors(w, body, view);
    panels(w, body, view);
}

fn when_open(
    w: &mut World,
    body: NodeIdx,
    view: &Rc<Castle>,
    build: fn(&mut World, NodeIdx, &Rc<Castle>),
) {
    let host = look::column(w, body, 0.);
    let (active, v) = (view.clone(), view.clone());
    look::keyed(
        w,
        host,
        move |w| active.shared(w).map(|_| ()).into_iter().collect(),
        move |w, parent, _| {
            let section = look::column(w, parent, look::CASTLE_GAP);
            build(w, section, &v);
            section
        },
    );
}

fn project_status(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    {
        let v = view.clone();
        look::status(w, body, "Unpublished changes", move |w| changes_text(w, &v));
    }
    status::controls(w, body, view);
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
}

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

fn mounted(w: &mut World, item: ItemId, body: NodeIdx, view: &Rc<Castle>) {
    let host = look::column(w, body, look::CASTLE_GAP);
    let keys = view.clone();
    let built = view.clone();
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
            let section = group(w, column, "New experiment");
            crate::driver::experiment::selected::view(w, item, section, shared, tools::runner);
            column
        },
    );
}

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
        let [(path, bytes)]: [(String, Vec<u8>); 1] = members.try_into().map_err(|_| "Expected a single source.")?;
        session.stage_source(&path, bytes, lince_ailuros_package::Role::Source)
            .map_err(|e| refusal("Add", &e))?;
        return Ok(vec![path]);
    }
    let mut edits = Vec::new();
    let mut staged = Vec::new();
    for (path, bytes) in members {
        if let Some(file) = session.sources().get(&path) {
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

fn discipline_of_seed(seed: Seed) -> Discipline {
    match seed {
        Seed::Component | Seed::Sheet => Discipline::Electronics,
        Seed::Protoboard => Discipline::Bench,
        Seed::Part => Discipline::Mechanical,
        Seed::Assembly => Discipline::Assembly,
        Seed::Experiment => Discipline::Experiments,
    }
}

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
            if !has_circuit {
                circuit(&mut out)?;
            }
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

pub(crate) fn identities(shared: &Rc<Shared>) -> lince_ecad::kicad::Identities {
    let read = shared.session.borrow().read_set();
    minted(&mut shared.minting.borrow_mut(), &shared.project.0, &read)
}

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

pub(crate) fn group(w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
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

pub(crate) fn caption(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    w.label(
        parent,
        LayoutStyle::default(),
        look::text(look::SMALL, look::MUTED),
        s,
    )
}

pub(crate) fn describe(object: &ObjectRef) -> String {
    let occurrence = object.occurrence_path();
    let where_ = if occurrence.is_empty() {
        String::new()
    } else {
        format!(" at {occurrence}")
    };
    format!("{} · {}{where_}", object.discipline, object.key)
}

pub(crate) fn quantity(q: Option<&objects::Quantity>) -> String {
    match q {
        Some(q) => q.text.clone(),
        None => "no value".to_owned(),
    }
}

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
            0xff52 => step_focus(w, node, -1),
            0xff54 => step_focus(w, node, 1),
            0xff1b => give_back(w, node),
            _ => false,
        }
    });
    look::tip(w, n, &owned, false);
    n
}

fn give_back(w: &mut World, node: NodeIdx) -> bool {
    let item = w.rows.item[node as usize];
    let back = view_of(w, item)
        .and_then(|view| view.back.take())
        .filter(|n| w.rows.is_live(*n) && w.rows.item[*n as usize] == item);
    w.set_focus(back);
    true
}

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
    rows.retain(|(at, _, row)| w.rows.is_live(*row) && w.rows.item[*row as usize] == *at);
    rows.push((item, object.to_text(), n));
    n
}

fn go_to(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, body);
    let v = view.clone();
    look::button(w, row, "Go to selection", move |w| {
        let said = go_to_selection(w, &v);
        v.say(w, said);
    });
}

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

    #[test]
    fn an_unopened_version_keeps_its_members_listed() {
        let bytes = saved("Later");
        assert_eq!(kept_unread(&bytes, lince_ailuros_package::manifest::VERSION), "");
        let said = kept_unread(&bytes, 2);
        assert!(said.contains("version 2 is kept as it is, unconverted"), "{said}");
        assert!(said.contains(lince_ailuros_package::MANIFEST_NAME), "{said}");
    }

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
        assert_eq!(contacts.as_slice(), b"part,pin,socket\n");
        assert!(members.iter().any(|(p, _)| p.starts_with("electronics/")));
        let beside = seed_members("Board", Seed::Protoboard, true).expect("the seed");
        assert!(!beside.iter().any(|(p, _)| p.starts_with("electronics/")));
    }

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
        assert_eq!(asked(Ask::SaveRevision), (FileMode::Create, FileScope::File));
        assert_eq!(asked(Ask::SaveCopy), (FileMode::Create, FileScope::File));
        assert_eq!(asked(Ask::ExportRevision), (FileMode::Create, FileScope::File));
        assert_eq!(asked(Ask::Reconcile), (FileMode::ReadWrite, FileScope::File));
        assert_eq!(asked(Ask::UnpackFolder), (FileMode::ReadWrite, FileScope::Folder));
        assert_eq!(asked(Ask::OpenFolder), (FileMode::Read, FileScope::Folder));
        assert_eq!(asked(Ask::KicadFolder), (FileMode::Read, FileScope::Folder));
        assert_eq!(asked(Ask::Schema1), (FileMode::Read, FileScope::File));
        assert_eq!(asked(Ask::PartsLibrary), (FileMode::Read, FileScope::Folder));
        assert_eq!(asked(Ask::ExportFolder), (FileMode::ReadWrite, FileScope::Folder));
        assert_eq!(asked(Ask::OpenProject), (FileMode::Read, FileScope::File));
        assert_eq!(asked(Ask::Installation("ngspice")), (FileMode::Read, FileScope::File));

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
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..4 {
            let mut step = minted(&mut session, "Head", &read);
            for _ in 0..8 {
                assert!(seen.insert(step.next()), "a UUID was claimed twice");
            }
        }
        let first = |read: &BTreeMap<String, String>| {
            let mut fresh = None;
            minted(&mut fresh, "Head", read).next()
        };
        assert_eq!(first(&read), first(&read));
        let mut later = read.clone();
        later.insert("electronics/head.kicad_pro".to_owned(), "d2".to_owned());
        assert_ne!(first(&read), first(&later));
        assert!(!seen.contains(&first(&later)));
    }
}
