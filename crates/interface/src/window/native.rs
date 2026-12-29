use super::*;
use api::{Mutation, Request, Response};
use lince_scene::{Content, PlacementValue, WorkspaceValue, ZAt};
use lince_stage::shell::{Gesture, LayoutEdit};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Instant;
use tokio::sync::{Notify, oneshot};

const CAPACITY: usize = 64;
const QUIET: Duration = Duration::from_millis(100);
const CONTINUOUS: Duration = Duration::from_millis(600);

#[derive(Clone, Debug)]
pub(crate) struct SettingEdit {
    pub(crate) pid: Pid,
    pub(crate) mounted: Arc<AtomicBool>,
    pub(crate) fields: BTreeMap<Text, (Option<Value>, Option<Value>)>,
}

#[derive(Debug)]
enum Edit {
    Layout(Gesture),
    Settings(SettingEdit),
    Rejected(Restore),
}

#[derive(Debug)]
enum Attempt {
    First,
    Stale,
    Rechecking,
}

#[derive(Debug)]
pub(super) struct Work {
    edit: Edit,
    revoked: Arc<AtomicBool>,
    queued: Instant,
    updated: Instant,
    temporary: bool,
    attempt: Attempt,
}

impl Work {
    fn held(&self) -> bool {
        matches!(&self.edit, Edit::Layout(Gesture { edit: LayoutEdit::Boxes(items), .. })
            if items.iter().any(|b| b.record.is_some()))
    }

    fn valid(&self, queue: &Queue) -> bool {
        !self.revoked.load(Ordering::Acquire)
            && !queue.locked()
            && !matches!(&self.edit, Edit::Settings(s) if !s.mounted.load(Ordering::Acquire))
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
enum Running {
    #[default]
    Idle,
    Settings,
    Layout,
}

#[derive(Debug, Default)]
struct Flow {
    edits: VecDeque<Work>,
    running: Running,
    draining: bool,
    overload: Restore,
    revoked: Arc<AtomicBool>,
}

#[derive(Debug, Default)]
struct Inner {
    active: AtomicBool,
    lock: OnceLock<Arc<AtomicBool>>,
    flow: Mutex<Flow>,
    ready: Notify,
    idle: Condvar,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Queue(Arc<Inner>);

impl Queue {
    fn flow(&self) -> std::sync::MutexGuard<'_, Flow> {
        self.0
            .flow
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn attach<H: lince_stage::host::Host>(
        &self,
        stage: &mut lince_stage::stage::Stage<H>,
    ) {
        self.0.active.store(true, Ordering::Release);
        let queue = self.clone();
        stage.set_gesture_sink(move |gesture| {
            queue.push(Edit::Layout(gesture));
        });
    }

    pub(crate) fn set_lock(&self, flag: Arc<AtomicBool>) {
        let _ = self.0.lock.set(flag);
        self.check_lock();
    }

    pub(crate) fn check_lock(&self) {
        if self.locked() {
            let mut flow = self.flow();
            flow.revoked.store(true, Ordering::Release);
            flow.revoked = Arc::default();
        }
    }

    fn locked(&self) -> bool {
        self.0.lock.get().is_some_and(|l| l.load(Ordering::Acquire))
    }

    pub(crate) fn enabled(&self) -> bool {
        self.0.active.load(Ordering::Acquire)
    }

    pub(crate) fn settings(&self, settings: SettingEdit) -> bool {
        self.push(Edit::Settings(settings))
    }

    fn push(&self, edit: Edit) -> bool {
        let now = Instant::now();
        let mut flow = self.flow();
        if let Edit::Settings(new) = &edit {
            if !self.locked()
                && let Some(last) = flow.edits.back_mut()
                && !last.revoked.load(Ordering::Acquire)
                && let Edit::Settings(old) = &mut last.edit
                && old.pid == new.pid
                && Arc::ptr_eq(&old.mounted, &new.mounted)
            {
                for (key, (from, to)) in &new.fields {
                    old.fields
                        .entry(key.clone())
                        .or_insert_with(|| (from.clone(), None))
                        .1
                        .clone_from(to);
                }
                last.updated = now;
                drop(flow);
                self.0.ready.notify_one();
                return true;
            }
            if flow.edits.len() >= CAPACITY || !flow.overload.is_empty() {
                return false;
            }
        }
        if flow.edits.len() >= CAPACITY || !flow.overload.is_empty() {
            flow.overload.include(&edit);
        } else {
            let revoked = if self.locked() {
                Arc::new(AtomicBool::new(true))
            } else {
                flow.revoked.clone()
            };
            flow.edits.push_back(Work {
                edit,
                revoked,
                queued: now,
                updated: now,
                temporary: false,
                attempt: Attempt::First,
            });
        }
        drop(flow);
        self.0.ready.notify_one();
        true
    }

    fn pending(flow: &Flow) -> bool {
        flow.running != Running::Idle || !flow.edits.is_empty() || !flow.overload.is_empty()
    }

    pub(crate) fn layout_pending(&self) -> bool {
        let flow = self.flow();
        flow.running == Running::Layout
            || !flow.overload.is_empty()
            || flow
                .edits
                .iter()
                .any(|work| matches!(work.edit, Edit::Layout(_)))
    }

    pub(crate) fn busy(&self) -> bool {
        Self::pending(&self.flow())
    }

    pub(crate) fn drain(&self, timeout: Duration) {
        let mut flow = self.flow();
        flow.draining = true;
        self.0.ready.notify_one();
        let (flow, _) = self
            .0
            .idle
            .wait_timeout_while(flow, timeout, |f| Self::pending(f))
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if Self::pending(&flow) {
            eprintln!(
                "lince-interface: the canvas did not acknowledge every pending edit before shutdown"
            );
        }
    }

    fn take(&self) -> Result<Option<Work>, Duration> {
        let mut flow = self.flow();
        let now = Instant::now();
        if !flow.draining
            && flow.edits.len() == 1
            && flow.overload.is_empty()
            && let Some(next) = flow.edits.front()
            && matches!(next.edit, Edit::Settings(_))
        {
            let until = (next.updated + QUIET).min(next.queued + CONTINUOUS);
            if until > now {
                return Err(until - now);
            }
        }
        let work = flow.edits.pop_front().or_else(|| {
            (!flow.overload.is_empty()).then(|| Work {
                edit: Edit::Rejected(std::mem::take(&mut flow.overload)),
                revoked: flow.revoked.clone(),
                queued: now,
                updated: now,
                temporary: false,
                attempt: Attempt::First,
            })
        });
        flow.running = match work.as_ref().map(|work| &work.edit) {
            None => Running::Idle,
            Some(Edit::Settings(_)) => Running::Settings,
            Some(_) => Running::Layout,
        };
        Ok(work)
    }

    async fn next(&self) -> Work {
        loop {
            let notified = self.0.ready.notified();
            match self.take() {
                Ok(Some(work)) => return work,
                Ok(None) => notified.await,
                Err(delay) => {
                    let _ = tokio::time::timeout(delay, notified).await;
                }
            }
        }
    }

    fn done(&self) {
        let mut flow = self.flow();
        flow.running = Running::Idle;
        if !Self::pending(&flow) {
            self.0.idle.notify_all();
        }
    }
}

#[derive(Default, Debug)]
struct Restore {
    through: u64,
    boxes: BTreeSet<Pid>,
    order: BTreeSet<Pid>,
    flags: BTreeSet<Pid>,
    groups: BTreeSet<Pid>,
    tiling: BTreeSet<Pid>,
    removed: BTreeSet<Pid>,
    settings: BTreeSet<Pid>,
}

impl Restore {
    fn is_empty(&self) -> bool {
        self.through == 0 && self.settings.is_empty()
    }

    fn include(&mut self, edit: &Edit) {
        match edit {
            Edit::Layout(g) => {
                self.through = self.through.max(g.serial);
                match &g.edit {
                    LayoutEdit::Boxes(items) => self.boxes.extend(items.iter().map(|b| b.pid)),
                    LayoutEdit::Transfer { .. } => (),
                    LayoutEdit::Stack(items) => self.order.extend(items.iter().map(|v| v.0)),
                    LayoutEdit::Flags(items) => self.flags.extend(items.iter().map(|v| v.0)),
                    LayoutEdit::Pins(items) => self.boxes.extend(items.iter().map(|v| v.0)),
                    LayoutEdit::Group { members, .. } => {
                        self.groups.extend(members.iter().map(|v| v.0))
                    }
                    LayoutEdit::Tiling(ws, _) => {
                        self.tiling.insert(*ws);
                    }
                    LayoutEdit::Remove(ids) => self.removed.extend(ids),
                }
            }
            Edit::Settings(change) => {
                self.settings.insert(change.pid);
            }
            Edit::Rejected(_) => {}
        }
    }

    fn current(self, scene: &Scene) -> (Vec<SceneOp>, Vec<NewItem>) {
        let mut ops = Vec::new();
        for pid in self.boxes {
            if let Some(p) = scene.placements.get(&pid) {
                for value in [
                    PlacementValue::Pin(p.pin),
                    PlacementValue::Natural(p.natural),
                    PlacementValue::Pos(p.pos),
                ] {
                    ops.push(SceneOp::SetPlacement { pid, value });
                }
            }
        }
        if !self.order.is_empty() {
            for ws in scene.workspaces.values() {
                let mut previous = None;
                for &pid in &ws.z_order {
                    if self.order.contains(&pid) {
                        ops.push(SceneOp::Stack {
                            pid,
                            workspace: ws.pid,
                            at: previous.map_or(ZAt::Bottom, ZAt::Above),
                        });
                    }
                    previous = Some(pid);
                }
            }
        }
        for pid in self.flags {
            if let Some(p) = scene.placements.get(&pid) {
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Flags(p.flags),
                });
            }
        }
        for pid in self.groups {
            if let Some(p) = scene.placements.get(&pid) {
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Group(p.group),
                });
            }
        }
        for pid in self.tiling {
            if let Some(w) = scene.workspaces.get(&pid) {
                ops.push(SceneOp::SetWorkspace {
                    pid,
                    value: WorkspaceValue::Arrangement(Box::new(w.arrangement.clone())),
                });
            }
        }
        for pid in self.removed {
            if let Some(item) = saved(scene, pid) {
                let below = scene
                    .workspaces
                    .get(&item.placement.workspace)
                    .and_then(|w| w.z_order.iter().take_while(|&&p| p != pid).last().copied());
                ops.push(SceneOp::AddPlacement(Box::new(lince_scene::NewPlacement {
                    placement: item.placement,
                    area: item.area,
                    settings: item.settings,
                    at: below.map_or(ZAt::Bottom, ZAt::Above),
                })));
            }
        }
        (
            ops,
            self.settings
                .into_iter()
                .filter_map(|pid| saved(scene, pid))
                .collect(),
        )
    }
}

struct Prepared {
    view: View,
    version: u64,
    scene: Scene,
    index: snapshot::Index,
}

struct Reuse {
    view: View,
    version: u64,
    snapshot: std::sync::Weak<api::Snapshot>,
    index: snapshot::Index,
}

impl Reuse {
    fn matches(&self, host: &Host, view: &View, version: u64) -> bool {
        self.version == version
            && self.view.active == view.active
            && self.view.selected == view.selected
            && host
                .state
                .as_ref()
                .is_some_and(|state| self.snapshot.ptr_eq(&Arc::downgrade(&state.snapshot)))
    }
}

pub(super) struct Plan {
    pub(super) previews: Option<tokio::sync::mpsc::Sender<crossings::Preview>>,
    work: Work,
    request: Request,
    prepared: Option<Prepared>,
    reuse: Option<Reuse>,
    recovery: Vec<SceneOp>,
}

pub(super) struct Controller {
    queue: Queue,
    canvas: String,
    reuse: Option<Reuse>,
    pending: Option<(Plan, oneshot::Receiver<Result<api::Receipt, String>>)>,
}

pub(super) enum Event {
    Submit(Work),
    Finished(Result<api::Receipt, String>),
}

impl Controller {
    pub(super) fn new(adder: &Adder, home: Pid) -> Self {
        Self {
            queue: adder.native.clone(),
            canvas: uid("canvas", home),
            reuse: None,
            pending: None,
        }
    }

    pub(super) async fn next(&mut self) -> Event {
        if let Some((_, result)) = &mut self.pending {
            Event::Finished(
                result
                    .await
                    .unwrap_or_else(|_| Err("Canvas request interrupted.".into())),
            )
        } else {
            Event::Submit(self.queue.next().await)
        }
    }

    pub(super) fn handle(&mut self, host: &mut Host, event: Event) {
        match event {
            Event::Submit(mut work) => match self.prepare(host, &mut work) {
                Ok(Some((request, prepared, recovery))) => {
                    let (reply, answer) = oneshot::channel();
                    let engine = host.cell.engine.clone();
                    let canvas = self.canvas.clone();
                    let action = engine::actions::Action::Canvas {
                        canvas: Some(canvas),
                        request: request.clone(),
                    };
                    let (previews, queries) =
                        work.held().then(|| tokio::sync::mpsc::channel(1)).unzip();
                    self.pending = Some((
                        Plan {
                            previews,
                            work,
                            request,
                            prepared: Some(prepared),
                            reuse: None,
                            recovery,
                        },
                        answer,
                    ));
                    Handle::current().spawn(async move {
                        let result = crossings::submit(&engine, action, queries)
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|outcome| {
                                let response: Response = serde_json::from_value(
                                    outcome.data.ok_or("Missing canvas result.")?,
                                )
                                .map_err(|e| e.to_string())?;
                                let Response::Receipt { receipt } = response else {
                                    return Err("Missing canvas receipt.".into());
                                };
                                Ok(receipt)
                            });
                        let _ = reply.send(result);
                    });
                }
                Ok(None) => self.finish(host, work, Ok(None)),
                Err(e) => self.finish(host, work, Err(e)),
            },
            Event::Finished(result) => {
                if let Some((mut plan, _)) = self.pending.take() {
                    if result.is_err() && matches!(plan.work.attempt, Attempt::Stale) {
                        plan.work.attempt = Attempt::Rechecking;
                        self.handle(host, Event::Submit(plan.work));
                        return;
                    }
                    if result.is_ok() {
                        self.reuse = plan.reuse;
                    }
                    self.finish(host, plan.work, result.map(Some));
                }
            }
        }
    }

    fn prepare(
        &mut self,
        host: &mut Host,
        work: &mut Work,
    ) -> Result<Option<(Request, Prepared, Vec<SceneOp>)>, String> {
        if matches!(work.edit, Edit::Rejected(_)) {
            return Err("The canvas was busy. The last gesture was cancelled.".into());
        }
        if !work.valid(&self.queue) {
            return Err("The canvas locked or the component closed before the edit.".into());
        }
        let (view, version, scene) = host.read()?;
        let workspace = match &work.edit {
            Edit::Layout(Gesture {
                edit: LayoutEdit::Boxes(items),
                ..
            }) => items.first().map(|item| item.workspace),
            Edit::Layout(Gesture {
                edit: LayoutEdit::Transfer { movement, .. },
                ..
            }) => movement.to_pid,
            _ => view.active,
        };
        work.temporary = workspace.is_some_and(|ws| lince_journal::temporary::is(&scene, ws));
        let mut recovery = Vec::new();
        let fields = if let Edit::Settings(settings) = &work.edit {
            let fields = split_fields(&scene, settings, &mut recovery)?;
            if fields.is_empty() {
                if !recovery.is_empty() {
                    let queue = self.queue.clone();
                    let mounted = settings.mounted.clone();
                    let revoked = work.revoked.clone();
                    let answer = host.writer.commit(
                        version,
                        Box::new(move || {
                            !queue.locked()
                                && !revoked.load(Ordering::Acquire)
                                && mounted.load(Ordering::Acquire)
                        }),
                        Batch {
                            group: 0,
                            ops: recovery,
                        },
                    );
                    host.await_reply(answer)??;
                }
                return Ok(None);
            }
            fields
        } else {
            BTreeMap::new()
        };
        let index = if let Some(cache) = self
            .reuse
            .take()
            .filter(|c| c.matches(host, &view, version))
        {
            cache.index
        } else {
            let index = snapshot::Index::new(&scene)?;
            host.state = Some(host.synchronized(&scene, &view, &index)?);
            index
        };
        let state = host.state.as_ref().ok_or("No local canvas state.")?;
        let changes = match &work.edit {
            Edit::Layout(gesture) => layout(&scene, &index, &state.snapshot, &gesture.edit)?,
            Edit::Settings(settings) => configure(&scene, &state.snapshot, settings.pid, fields)?,
            Edit::Rejected(_) => unreachable!(),
        };
        let mutation = match changes.len() {
            0 => return Ok(None),
            1 => changes.into_iter().next().unwrap(),
            _ => Mutation::Batch { mutations: changes },
        };
        let request = Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: state.snapshot.revision,
            mutation,
        };
        request.validate()?;
        let prepared = Prepared {
            view,
            version,
            scene,
            index,
        };
        Ok(Some((request, prepared, recovery)))
    }

    pub(super) fn authorized(
        &mut self,
        host: &mut Host,
        call: &Arc<engine::canvas::Call>,
    ) -> Option<Result<Response, String>> {
        let Request::Mutate { request_id, .. } = &call.request else {
            return None;
        };
        let (plan, _) = self.pending.as_mut()?;
        if !matches!(&plan.request, Request::Mutate {request_id: id, ..} if id == request_id) {
            return None;
        }
        if call.context.origin.is_some()
            || call.context.actor.is_some()
            || call.request != plan.request
            || call.is_cancelled()
            || !plan.work.valid(&self.queue)
        {
            return Some(Err("The local edit expired or changed.".into()));
        }
        let call = call.clone();
        let queue = self.queue.clone();
        let revoked = plan.work.revoked.clone();
        let mounted = match &plan.work.edit {
            Edit::Settings(s) => Some(s.mounted.clone()),
            _ => None,
        };
        Some(host.view().and_then(|current| {
            let Prepared {
                view,
                version,
                scene,
                index,
            } = plan
                .prepared
                .take()
                .ok_or("This local action was already submitted.")?;
            if current.active != view.active || host.writer.sequence() != version {
                plan.scene_changed();
                return Err("The workspace changed before this edit could be saved.".into());
            }
            host.apply_received_with(
                call.request.clone(),
                Box::new(move || {
                    !call.is_cancelled()
                        && !queue.locked()
                        && !revoked.load(Ordering::Acquire)
                        && mounted.is_none_or(|l| l.load(Ordering::Acquire))
                }),
                (view, version, scene),
                &Default::default(),
                Some((plan, index)),
            )
        }))
    }

    fn finish(&self, host: &mut Host, work: Work, result: Result<Option<api::Receipt>, String>) {
        let mut restore = Restore::default();
        let held = work.held();
        let (accepted, mut message) = match result {
            Ok(None) if held => (false, None),
            Ok(Some(receipt))
                if receipt.persistence != api::Persistence::Saved && !work.temporary =>
            {
                if held && host.writer.flush_blocking(Duration::from_secs(2)).is_err() {
                    (
                        false,
                        Some(
                            "The layout is awaiting storage. Area changes were cancelled."
                                .to_string(),
                        ),
                    )
                } else if held {
                    (true, None)
                } else {
                    (
                        true,
                        Some("Workspace changed. Waiting for the journal.".to_string()),
                    )
                }
            }
            Err(e) => (false, Some(e)),
            _ => (true, None),
        };
        let serial = match &work.edit {
            Edit::Layout(g) => g.serial,
            Edit::Rejected(r) => r.through,
            _ => 0,
        };
        if accepted
            && let Edit::Layout(Gesture {
                edit: LayoutEdit::Transfer { movement, .. },
                ..
            }) = &work.edit
        {
            host.adder.native_transfer((**movement).clone());
        }
        if !accepted {
            match work.edit {
                Edit::Rejected(r) => restore = r,
                Edit::Settings(s) if !s.mounted.load(Ordering::Acquire) => message = None,
                edit => restore.include(&edit),
            }
        }
        let mut reconcile = None;
        if !restore.is_empty() {
            let read = host.writer.read_scene();
            match host.await_reply(read) {
                Ok(scene) => reconcile = Some(restore.current(&scene)),
                Err(e) => message = Some(format!("Could not restore the accepted layout. {e}")),
            }
        }
        self.queue.done();
        host.adder.native_finished(serial, accepted, message);
        if let Some((ops, refresh)) = reconcile {
            host.adder.restore_native(ops, refresh);
        }
    }
}

pub(crate) fn restore_settings(adder: &Adder, scene: &Scene, settings: Vec<(Pid, Text)>) {
    let mut ids = BTreeMap::new();
    for (pid, key) in settings {
        let Some(p) = scene.placements.get(&pid) else {
            continue;
        };
        let Content::Native { kind } = &p.content else {
            continue;
        };
        let force = key.as_ref() == crate::sands::key::LOCAL_TARGET
            || api::declaration::fields::keys(kind)
                .iter()
                .any(|name| factories::saved_key(kind, name) == key.as_ref());
        if force || matches!(key.as_ref(), COMPONENT | METADATA) {
            *ids.entry(pid).or_insert(false) |= force;
        }
    }
    let (mut mounts, mut update) = (Vec::new(), Vec::new());
    for (pid, force) in ids {
        if let Some(item) = saved(scene, pid) {
            if force {
                mounts.push(item);
            } else {
                update.push(item);
            }
        }
    }
    if !mounts.is_empty() {
        adder.restore_native(Vec::new(), mounts);
    }
    if !update.is_empty() {
        adder.canvas_edits(Vec::new(), update);
    }
}

fn placement<'a>(
    scene: &Scene,
    snapshot: &'a api::Snapshot,
    pid: Pid,
) -> Result<&'a api::Placement, String> {
    let id = placement_id(scene, pid);
    snapshot
        .placements
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "This placement is no longer available.".into())
}

fn metadata_pin(pin: lince_scene::Pin) -> api::Pinned {
    api::Pinned {
        anchor: pin.anchor.map(f64::from),
        offset: pin.offset.map(f64::from),
        scale: pin.scale.into(),
    }
}

fn stored_position([x, y]: [f64; 2]) -> [f64; 2] {
    let [x, y, _] = lince_scene::WorldPos::from_units([x, y, 0.0]).to_units();
    [x, y]
}

fn set_pin(p: &api::Placement, pin: Option<lince_scene::Pin>, changes: &mut Vec<Mutation>) {
    let pinned = pin.map(metadata_pin);
    if p.metadata.pinned != pinned {
        let mut metadata = p.metadata.clone();
        metadata.pinned = pinned;
        changes.push(Mutation::SetMetadata {
            placement: p.id.clone(),
            metadata,
        });
    }
}

fn split_backing_area(scene: &Scene, group: Pid, members: &[Pid]) -> Option<(Pid, Pid)> {
    let &[a, b] = members else { return None };
    let (area, host) = if scene.areas.contains_key(&a) {
        (a, b)
    } else {
        (b, a)
    };
    let (under, over) = (&scene.placements[&area], &scene.placements[&host]);
    let (Content::Area, Content::Native { kind }) = (&under.content, &over.content) else {
        return None;
    };
    let name = scene.groups.get(&group)?.name.as_deref()?;
    (under.workspace != over.workspace
        && under.natural == over.natural
        && under.pin.is_none()
        && over.pin.is_none()
        && setting(scene, area, crate::areas::NAME) == Some(name)
        && crate::store::KINDS.iter().any(|entry| {
            entry.kind == kind.as_ref()
                && entry.name == name
                && entry.group == lince_workspace::model::StoreGroup::Castles
        }))
    .then_some((area, host))
}

fn transfer_groups(scene: &Scene, moving: &mut BTreeSet<Pid>) -> BTreeMap<Pid, Pid> {
    let roots: BTreeSet<_> = moving
        .iter()
        .filter_map(|pid| scene.placements.get(pid)?.group)
        .map(|g| crate::castles::root_group(scene, g))
        .collect();
    if roots.is_empty() {
        return BTreeMap::new();
    }
    let mut groups = BTreeMap::<Pid, Vec<Pid>>::new();
    for p in scene.placements.values() {
        if let Some(g) = p.group
            && roots.contains(&crate::castles::root_group(scene, g))
        {
            moving.insert(p.pid);
            groups.entry(g).or_default().push(p.pid);
        }
    }
    groups
        .into_iter()
        .filter_map(|(g, members)| split_backing_area(scene, g, &members))
        .collect()
}

fn layout(
    scene: &Scene,
    index: &snapshot::Index,
    snapshot: &api::Snapshot,
    edit: &LayoutEdit,
) -> Result<Vec<Mutation>, String> {
    let mut changes = Vec::new();
    match edit {
        LayoutEdit::Transfer { source, movement } => {
            let to = movement.to_pid.ok_or("No destination workspace.")?;
            let workspace = snapshot::workspace_id(scene, to);
            if index.spaces.get(&workspace) != Some(&to) {
                return Err("The destination workspace closed.".into());
            }
            if source.iter().any(|&(pid, from)| {
                from == to
                    || scene
                        .placements
                        .get(&pid)
                        .is_none_or(|p| p.workspace != from)
            }) {
                return Err("A moving item changed workspaces.".into());
            }
            let mut moving: BTreeSet<_> = source.iter().map(|&(pid, _)| pid).collect();
            let pairs = if movement.landing.is_none() {
                transfer_groups(scene, &mut moving)
            } else {
                BTreeMap::new()
            };
            for pid in scene
                .workspaces_in_order()
                .into_iter()
                .flat_map(|w| w.z_order.iter().copied())
                .filter(|pid| moving.contains(pid))
            {
                let from = scene.placements[&pid].workspace;
                if from == to && !pairs.contains_key(&pid) {
                    continue;
                }
                let p = placement(scene, snapshot, pid)?;
                if index.spaces.get(&p.workspace) != Some(&from) {
                    return Err("A moving item changed workspaces.".into());
                }
                if lince_journal::temporary::is(scene, to)
                    || lince_journal::temporary::is(scene, from)
                {
                    return Err("Keep temporary workspaces before moving their contents.".into());
                }
                if from != to {
                    scene.can_move(pid, to).map_err(|e| e.to_string())?;
                }
                let target = movement
                    .landing
                    .map(|l| l.position)
                    .or_else(|| pairs.get(&pid).map(|host| scene.placements[host].pos));
                let position = target.map_or(p.geometry.position, |pos| {
                    let [x, y, elevation] = pos.to_units();
                    if elevation != p.metadata.spatial.elevation {
                        let mut metadata = p.metadata.clone();
                        metadata.spatial.elevation = elevation;
                        changes.push(Mutation::SetMetadata {
                            placement: p.id.clone(),
                            metadata,
                        });
                    }
                    [x, y]
                });
                changes.push(Mutation::Move {
                    placement: p.id.clone(),
                    workspace,
                    position,
                });
            }
            for (area, host) in pairs {
                if scene.placements[&area].workspace != to {
                    changes.push(Mutation::Stack {
                        placement: placement_id(scene, host),
                        above: Some(placement_id(scene, area)),
                    });
                }
            }
        }
        LayoutEdit::Stack(items) => {
            for (pid, workspace, at) in items {
                let p = placement(scene, snapshot, *pid)?;
                if index.spaces.get(&p.workspace) != Some(workspace) {
                    return Err("The placement changed workspaces.".into());
                }
                let above = match at {
                    ZAt::Bottom => None,
                    ZAt::Above(anchor) => Some(placement(scene, snapshot, *anchor)?.id.clone()),
                    ZAt::Top => snapshot
                        .placements
                        .iter()
                        .rev()
                        .find(|other| other.workspace == p.workspace && other.id != p.id)
                        .map(|other| other.id.clone()),
                };
                changes.push(Mutation::Stack {
                    placement: p.id.clone(),
                    above,
                });
            }
        }
        LayoutEdit::Flags(items) => {
            for &(pid, before, after) in items {
                let p = placement(scene, snapshot, pid)?;
                let existing = scene.placements.get(&pid).ok_or("The placement closed.")?;
                let metadata = super::layout::change(existing.flags, before, after, &p.metadata)?;
                if metadata != p.metadata {
                    changes.push(Mutation::SetMetadata {
                        placement: p.id.clone(),
                        metadata,
                    });
                }
            }
        }
        LayoutEdit::Boxes(boxes) => {
            for b in boxes {
                let p = placement(scene, snapshot, b.pid)?;
                let position = stored_position(b.position);
                if index.spaces.get(&p.workspace) != Some(&b.workspace) {
                    return Err("The placement moved to another workspace.".into());
                }
                if let Some((from, pin)) = b.pin {
                    if p.metadata.pinned != Some(metadata_pin(from)) {
                        return Err("The screen pin changed while dragging.".into());
                    }
                    set_pin(p, Some(pin), &mut changes);
                } else if p.metadata.pinned.is_some() {
                    return Err("The placement was pinned while dragging.".into());
                } else if position != p.geometry.position {
                    if !b.dynamic && stored_position(b.start) != p.geometry.position {
                        return Err("The placement moved while dragging.".into());
                    }
                    changes.push(Mutation::Move {
                        placement: p.id.clone(),
                        workspace: p.workspace,
                        position,
                    });
                }
                if let Some((from, size)) = b.resize
                    && size.map(f64::from) != p.geometry.size
                {
                    if from.map(f64::from) != p.geometry.size {
                        return Err("The placement size changed while dragging.".into());
                    }
                    changes.push(Mutation::Resize {
                        placement: p.id.clone(),
                        size: size.map(f64::from),
                    });
                }
            }
        }
        LayoutEdit::Group { members, group } => {
            let mut ids = Vec::new();
            for &(pid, prior) in members {
                let p = placement(scene, snapshot, pid)?;
                if scene.placements.get(&pid).is_none_or(|v| v.group != prior) {
                    return Err("The group membership changed.".into());
                }
                ids.push(p.id.clone());
            }
            let group = group.map(|pid| format!("{:032x}", pid.0));
            if group.as_ref().is_some_and(|s| index.groups.contains_key(s)) {
                return Err("This group identity is already in use.".into());
            }
            changes.push(Mutation::Group {
                placements: ids,
                group,
            });
        }
        LayoutEdit::Pins(pins) => {
            for &(pid, pin, position) in pins {
                let p = placement(scene, snapshot, pid)?;
                set_pin(p, pin, &mut changes);
                if let Some(pos) = position {
                    let [x, y, _] = pos.to_units();
                    if [x, y] != p.geometry.position {
                        changes.push(Mutation::Move {
                            placement: p.id.clone(),
                            workspace: p.workspace,
                            position: [x, y],
                        });
                    }
                }
            }
        }
        LayoutEdit::Tiling(pid, arrangement) => {
            let workspace = snapshot::workspace_id(scene, *pid);
            if index.spaces.get(&workspace) != Some(pid) {
                return Err("The tiled workspace closed.".into());
            }
            let layout = tiling::capture(scene, arrangement, &index.items);
            if let Some(layout) = &layout {
                let count = arrangement
                    .columns
                    .iter()
                    .flat_map(|c| &c.tiles)
                    .map(|t| t.members.len())
                    .sum::<usize>();
                if layout.members().count() != count {
                    return Err("A tiled member is no longer available.".into());
                }
            }
            changes.push(Mutation::SetTiling { workspace, layout });
        }
        LayoutEdit::Remove(ids) => {
            for &pid in ids {
                let p = placement(scene, snapshot, pid)?;
                changes.push(Mutation::Remove {
                    placement: p.id.clone(),
                });
            }
        }
    }
    Ok(changes)
}

type Fields = BTreeMap<String, serde_json::Value>;

fn split_fields(
    scene: &Scene,
    edit: &SettingEdit,
    recovery: &mut Vec<SceneOp>,
) -> Result<Fields, String> {
    use api::declaration::fields;
    use serde_json::json;
    let pid = edit.pid;
    let p = scene.placements.get(&pid).ok_or("This component closed.")?;
    let kind = match &p.content {
        Content::Native { kind } => kind.as_ref(),
        _ => "",
    };
    let mut fields = Fields::new();
    let schema = fields::schema(kind);
    for (key, (before, value)) in &edit.fields {
        if key.starts_with("canvas.") || key.starts_with("backend.") {
            return Err("The component cannot edit a managed setting.".into());
        }
        let current = scene.settings.get(&(pid, key.clone()));
        if value.as_ref() == current {
            continue;
        }
        if before.as_ref() != current {
            return Err("The component changed elsewhere. The saved value was restored.".into());
        }
        if key.as_ref() == crate::sands::key::LOCAL_TARGET {
            if !matches!(kind, crate::sands::SQUARE | crate::sands::TEXT | crate::sands::EDITABLE)
                || snapshot::protected(scene, p)
            {
                return Err("Only an editable Sand can choose a local target.".into());
            }
            let id = match value {
                Some(Value::Pid(target)) if !target.is_nil() => Some(placement_id(scene, *target)),
                None | Some(Value::Pid(_)) => None,
                _ => return Err("Invalid local target.".into()),
            };
            fields.insert(key.to_string(), json!(id));
            continue;
        }
        let field = fields::keys(kind)
            .iter()
            .copied()
            .find(|name| factories::saved_key(kind, name) == key.as_ref());
        let Some(name) = field.filter(|_| !snapshot::protected(scene, p)) else {
            recovery.push(SceneOp::Setting {
                pid,
                key: key.clone(),
                value: value.clone(),
            });
            continue;
        };
        let v = match value {
            Some(Value::Bool(b)) => json!(b),
            Some(Value::Int(i)) => json!(i),
            Some(Value::Float(n)) if n.is_finite() => json!(n),
            Some(Value::Text(s)) => {
                let public = factories::public_text(kind, name, s)
                    .ok_or("Invalid public component state.")?;
                if matches!(kind, "spaces.shader" | "spaces.simulation") {
                    recovery.push(SceneOp::Setting {
                        pid,
                        key: key.clone(),
                        value: value.clone(),
                    });
                    if let Some(Value::Text(was)) = current
                        && factories::public_text(kind, name, was).as_ref() == Some(&public)
                    {
                        continue;
                    }
                }
                json!(public)
            }
            None => match schema.get(name).ok_or("Unknown component field.")? {
                api::Setting::Boolean { default } => json!(default),
                api::Setting::Integer { default, .. } => json!(default),
                api::Setting::Number { default, .. } => json!(default),
                api::Setting::Text { default, .. } | api::Setting::Choice { default, .. } => {
                    json!(default)
                }
            },
            _ => return Err("The component setting has the wrong type.".into()),
        };
        fields.insert(name.to_string(), v);
    }
    Ok(fields)
}

fn configure(
    scene: &Scene,
    snapshot: &api::Snapshot,
    pid: Pid,
    mut fields: Fields,
) -> Result<Vec<Mutation>, String> {
    let p = placement(scene, snapshot, pid)?;
    let mut changes = Vec::new();
    if let Some(target) = fields.remove(crate::sands::key::LOCAL_TARGET) {
        let mut metadata = p.metadata.clone();
        metadata.target = target.as_str().map(str::to_owned);
        changes.push(Mutation::SetMetadata {
            placement: p.id.clone(),
            metadata,
        });
    }
    if fields.values().all(|v| !v.is_string()) {
        changes.extend(fields.into_iter().map(|(key, value)| Mutation::SetSetting {
            placement: p.id.clone(),
            key,
            value,
        }));
        return Ok(changes);
    }
    let mut component = p.component.clone();
    let base = match &mut component {
        api::Component::Authored { base, .. } => base.as_mut(),
        base => base,
    };
    let api::Component::Native {
        kind,
        settings,
        bindings,
    } = base
    else {
        return Err("Choose a component with registered settings.".into());
    };
    settings.extend(fields);
    let mut checked = if kind == "todo" {
        BTreeSet::new()
    } else {
        bindings.iter().cloned().collect()
    };
    for (key, value) in settings.iter() {
        if kind == "kanban"
            && (key == "state" || key == "kanban.query" && kanban::remote_query(settings))
        {
            continue;
        }
        if let Some(text) = value.as_str() {
            if matches!(key.as_str(), "todo.protein" | "kanban.query")
                && nucleus::valid_uid(text, "r")
            {
                checked.insert(text.to_owned());
            }
            if let Ok(v) = serde_json::from_str(text) {
                factories::references(&v, &mut checked);
            }
        }
    }
    *bindings = checked.into_iter().collect();
    changes.push(Mutation::Configure {
        placement: p.id.clone(),
        component,
    });
    Ok(changes)
}

impl Plan {
    pub(super) fn scene_changed(&mut self) {
        if !matches!(self.work.attempt, Attempt::First) {
            return;
        }
        let recheck = match self.gesture().map(|g| &g.edit) {
            Some(LayoutEdit::Boxes(items)) => {
                items.iter().all(|b| !b.dynamic && b.record.is_none())
            }
            Some(LayoutEdit::Transfer { .. }) => true,
            _ => false,
        };
        if recheck {
            self.work.attempt = Attempt::Stale;
        }
    }

    pub(super) fn remember(
        &mut self,
        view: View,
        version: u64,
        index: snapshot::Index,
        state: &api::State,
    ) {
        self.reuse = Some(Reuse {
            view,
            version,
            index,
            snapshot: Arc::downgrade(&state.snapshot),
        });
    }

    pub(super) fn gesture(&self) -> Option<&Gesture> {
        match &self.work.edit {
            Edit::Layout(gesture) => Some(gesture),
            _ => None,
        }
    }

    pub(super) fn geometry(
        &self,
        scene: &Scene,
        index: &snapshot::Index,
        before: &api::Snapshot,
        after: &api::Snapshot,
    ) -> Option<apply::Changes> {
        let Edit::Layout(Gesture {
            edit: LayoutEdit::Boxes(items),
            ..
        }) = &self.work.edit
        else {
            return None;
        };
        if items.iter().any(|b| {
            b.pin.is_some()
                || b.record.is_some()
                || (!scene.areas.is_empty()
                    && (scene.areas.contains_key(&b.pid)
                        || super::crossings::record_uid(scene, b.pid).is_some()))
        }) || before.workspaces != after.workspaces
            || before.placements.len() != after.placements.len()
            || !scene.rooms.is_empty()
        {
            return None;
        }
        let mut ops = Vec::with_capacity(items.len() * 2);
        for (old, new) in before.placements.iter().zip(&after.placements) {
            if old == new {
                continue;
            }
            if old.id != new.id
                || old.workspace != new.workspace
                || old.component != new.component
                || old.metadata != new.metadata
                || old.group != new.group
                || old.selected != new.selected
            {
                return None;
            }
            let &pid = index.items.get(&new.id)?;
            let p = scene.placements.get(&pid)?;
            if !matches!(p.content, Content::Native { .. })
                || !items.iter().any(|item| item.pid == pid)
            {
                return None;
            }
            if old.geometry.position != new.geometry.position {
                let [x, y] = new.geometry.position;
                let target = [x, y, p.pos.to_units()[2]];
                let pos = lince_scene::WorldPos::from_units(target);
                if pos.to_units() != target {
                    return None;
                }
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Pos(pos),
                });
            }
            if old.geometry.size != new.geometry.size {
                let natural = new.geometry.size.map(|n| n as f32);
                if natural.map(f64::from) != new.geometry.size {
                    return None;
                }
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Natural(natural),
                });
            }
        }
        (!ops.is_empty()).then_some(apply::Changes {
            ops,
            refresh: Vec::new(),
            show: None,
        })
    }

    pub(super) fn adjust(&self, scene: &Scene, changes: &mut apply::Changes) -> Result<(), String> {
        let Request::Mutate { .. } = &self.request else {
            return Err("Expected a local edit.".into());
        };
        match &self.work.edit {
            Edit::Layout(gesture) => {
                match &gesture.edit {
                    LayoutEdit::Group { members, group } => {
                        if let Some(pid) = group {
                            if scene.groups.contains_key(pid) {
                                return Err("The group already exists.".into());
                            }
                            let mut created = None;
                            for op in &mut changes.ops {
                                match op {
                                    SceneOp::AddGroup { group, .. } => {
                                        created = Some(group.pid);
                                        group.pid = *pid;
                                    }
                                    SceneOp::SetPlacement {
                                        value: PlacementValue::Group(Some(member)),
                                        ..
                                    } if created == Some(*member) => *member = *pid,
                                    _ => {}
                                }
                            }
                        }
                        let ended: BTreeSet<_> =
                            members.iter().filter_map(|(_, prior)| *prior).collect();
                        for pid in ended {
                            if !scene.placements.values().any(|p| {
                                p.group == Some(pid) && !members.iter().any(|m| m.0 == p.pid)
                            }) {
                                changes.ops.push(SceneOp::RemoveGroup(pid));
                            }
                        }
                    }
                    LayoutEdit::Tiling(pid, arrangement) => {
                        let mut replaced = false;
                        for op in &mut changes.ops {
                            if let SceneOp::SetWorkspace {
                                pid: id,
                                value: WorkspaceValue::Arrangement(value),
                            } = op
                                && id == pid
                            {
                                value.clone_from(arrangement);
                                replaced = true;
                            }
                        }
                        if !replaced
                            && scene
                                .workspaces
                                .get(pid)
                                .is_some_and(|w| w.arrangement != **arrangement)
                        {
                            changes.ops.push(SceneOp::SetWorkspace {
                                pid: *pid,
                                value: WorkspaceValue::Arrangement(arrangement.clone()),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Edit::Settings(change) => {
                changes.refresh.retain(|n| n.placement.pid != change.pid);
                changes.ops.retain_mut(|op| match op {
                    SceneOp::SetPlacement { pid, .. } if *pid == change.pid => false,
                    SceneOp::Setting { pid, key, value } if *pid == change.pid => {
                        if key.as_ref() == COMPONENT {
                            return true;
                        }
                        if change
                            .fields
                            .get(key)
                            .is_some_and(|(_, after)| after.is_none())
                        {
                            *value = None;
                        }
                        change.fields.contains_key(key) && !self.recovery.iter().any(|op| {
                            matches!(op, SceneOp::Setting { key: private, .. } if private == key)
                        })
                    }
                    _ => true,
                });
                changes.ops.extend(self.recovery.iter().cloned());
            }
            Edit::Rejected(_) => return Err("This gesture was cancelled.".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "native_tests.rs"]
pub(crate) mod tests;
