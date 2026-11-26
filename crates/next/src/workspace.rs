//! The workspace tools' model, the Program's side (Elements' spec, `crates/tools-workspace/HANDOFF.md`
//! "For the Program: integration"; P-41): the signals the Program sets from its sources and the
//! operations it carries out at the end of each Content turn. The tools keep no copies: a signal is
//! set from its source and set again after an operation changes that source; an operation the
//! Program refuses is not set again, so the panel keeps showing the old value.
//!
//! What changes the saved scene leaves as one batch of the Program's undo range through the Stage's
//! own sink lane (`Adder::save`, P-36), so it is ordered with the Stage's batches. A workspace in the
//! trash keeps its placements and carries the setting `workspace.trashed` (the time, Unix ms).
//!
//! Showing another workspace (P-44) is the Stage's: the Program asks it through its extension
//! (`Adder::show`) and follows what the canvas shows from `ShellEvent::WorkspaceShown`, whoever
//! switched (the panel, a bound command, the touchpad's swipe); the workspace's own settings
//! (physics, tiling, "Always show controls") and default elements follow the shown one.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::world::{ShellEvent, World};
use lince_scene::{NewWorkspace, Pid, PlacementValue, Scene, SceneOp, Text, Value, Visibility, Workspace as SavedWorkspace, WorkspaceValue};
use lince_tools_workspace::Workspace;
use lince_tools_workspace::keys::{Bindings, CommandDef};
use lince_tools_workspace::model::{Inspect, Op, Setting, Settings, TrashRow, WorkspaceRow};
use lince_wire::ItemId;

use crate::adding::Adder;

/// The workspace setting that marks a workspace trashed: when, in Unix ms.
pub const TRASHED: &str = "workspace.trashed";
/// How long the default elements' toolbar stays after the pointer leaves the corner mark.
const REVEAL_MS: u32 = 1000;
/// A day in ms.
const DAY_MS: i64 = 86_400_000;

/// The global settings the panel changes, by key (the saved scene's settings of no entity).
mod key {
    pub const SHADER_EFFECTS: &str = "appearance.shader-effects";
    pub const REDUCED_MOTION: &str = "appearance.reduced-motion";
    pub const SHADOW_RADIUS: &str = "appearance.shadow-radius";
    pub const BLUR_RADIUS: &str = "appearance.blur-radius";
    pub const FADE_MS: &str = "appearance.fade-ms";
    pub const CONFIRM_ITEMS: &str = "deletion.confirm-items";
    pub const CONFIRM_RECORDS: &str = "deletion.confirm-records";
    pub const RETENTION_DAYS: &str = "trash.retention-days";
    pub const INSPECT: &str = "inspect.";
    /// A workspace's tiling, until the Stage arranges tiles (the scene's `Arrangement` then).
    pub const TILING: &str = "workspace.tiling";
}

/// A saved workspace as the panel lists it, with its own settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub pid: Pid,
    pub name: Arc<str>,
    /// When it went to the trash (Unix ms).
    pub trashed: Option<i64>,
    /// Its Dynamics and tiling.
    pub physics: bool,
    pub tiling: bool,
    /// Its default elements' corner mark and toolbar (persistent ids), and whether the toolbar
    /// shows always ("Always show controls" sets the toolbar's rule).
    pub corner: Option<Pid>,
    pub toolbar: Option<Pid>,
    pub always: bool,
    /// Its Stage workspace once the Stage holds it, and the items of its corner mark and toolbar
    /// there (P-44).
    pub stage: Option<u8>,
    pub items: Items,
}

impl Saved {
    /// Workspace `ws` as `scene` holds it.
    fn of(scene: &Scene, ws: &SavedWorkspace) -> Saved {
        let saved = crate::elements::saved(scene, ws.pid);
        let pid_of = |kind: lince_tools_workspace::Kind| saved.iter().find(|e| e.kind == kind).map(|e| (e.pid, e.visibility));
        let toolbar = pid_of(lince_tools_workspace::Kind::Toolbar);
        Saved {
            pid: ws.pid,
            name: Arc::from(&*ws.name),
            trashed: match scene.settings.get(&(ws.pid, Text::from(TRASHED))) {
                Some(Value::Int(t)) => Some(*t),
                _ => None,
            },
            physics: ws.physics,
            tiling: matches!(scene.settings.get(&(ws.pid, Text::from(key::TILING))), Some(Value::Bool(true))),
            corner: pid_of(lince_tools_workspace::Kind::CornerMark).map(|(p, _)| p),
            toolbar: toolbar.map(|(p, _)| p),
            always: toolbar.is_some_and(|(_, v)| v == Visibility::Always),
            stage: None,
            items: Items::default(),
        }
    }
}

/// The saved scene a new workspace's operations make on their own: what the Stage places for it.
fn scene_of(ops: &[SceneOp]) -> Scene {
    let mut s = Scene::new();
    for op in ops {
        let _ = s.apply(op);
    }
    s
}

/// What the Program keeps for the model, read from the saved scene at start and kept up to date by
/// the operations it carries out (only they change workspaces and these settings) and by what the
/// canvas shows.
#[derive(Clone, Debug)]
pub struct Feed {
    /// Every saved workspace in order, trashed ones included: a row's id is its position here.
    pub workspaces: Vec<Saved>,
    /// The workspace the window shows.
    pub active: Pid,
    pub settings: Settings,
    pub table: Vec<CommandDef>,
    pub bindings: Bindings,
    /// Where the bindings are written.
    pub bindings_path: PathBuf,
    /// Why the bindings file could not be read at start, if it could not.
    pub bindings_error: Option<Arc<str>>,
}

fn bool_of(scene: &Scene, k: &str, default: bool) -> bool {
    match scene.settings.get(&(Pid::NIL, Text::from(k))) {
        Some(Value::Bool(b)) => *b,
        _ => default,
    }
}

fn float_of(scene: &Scene, k: &str, default: f32) -> f32 {
    match scene.settings.get(&(Pid::NIL, Text::from(k))) {
        Some(Value::Float(f)) if f.is_finite() => *f as f32,
        _ => default,
    }
}

fn int_of(scene: &Scene, k: &str, default: i64) -> i64 {
    match scene.settings.get(&(Pid::NIL, Text::from(k))) {
        Some(Value::Int(i)) => *i,
        _ => default,
    }
}

impl Feed {
    /// What the saved scene says, `active` the workspace the window shows. The toolbar shows always
    /// when its rule is `Always`.
    pub fn from_scene(scene: &Scene, active: Pid, table: Vec<CommandDef>, bindings_path: PathBuf) -> Feed {
        let workspaces: Vec<Saved> = scene.workspaces_in_order().into_iter().map(|ws| Saved::of(scene, ws)).collect();
        let shown = workspaces.iter().find(|w| w.pid == active);
        let defaults = Settings::default();
        let mut inspect = [false; 5];
        for (i, k) in Inspect::ALL.iter().enumerate() {
            inspect[i] = bool_of(scene, &format!("{}{}", key::INSPECT, k.label().to_lowercase()), false);
        }
        let settings = Settings {
            always_controls: shown.is_some_and(|w| w.always),
            physics: shown.is_some_and(|w| w.physics),
            tiling: shown.is_some_and(|w| w.tiling),
            inspect,
            shader_effects: bool_of(scene, key::SHADER_EFFECTS, defaults.shader_effects),
            reduced_motion: bool_of(scene, key::REDUCED_MOTION, defaults.reduced_motion),
            shadow_radius: float_of(scene, key::SHADOW_RADIUS, defaults.shadow_radius),
            blur_radius: float_of(scene, key::BLUR_RADIUS, defaults.blur_radius),
            fade_ms: int_of(scene, key::FADE_MS, i64::from(defaults.fade_ms)).clamp(0, 10_000) as u32,
            confirm_items: bool_of(scene, key::CONFIRM_ITEMS, defaults.confirm_items),
            confirm_records: bool_of(scene, key::CONFIRM_RECORDS, defaults.confirm_records),
            retention_days: int_of(scene, key::RETENTION_DAYS, i64::from(defaults.retention_days)).clamp(1, 365) as u32,
            settings_path: Arc::from("the saved scene"),
            ..defaults
        };
        let (bindings, bindings_error) = match crate::commands::read(&table, &bindings_path) {
            Ok(b) => (b, None),
            Err(e) => (Bindings::default(), Some(Arc::from(format!("The shortcuts file could not be read: {e}")))),
        };
        Feed { workspaces, active, settings, table, bindings, bindings_path, bindings_error }
    }

    /// The workspace the window shows.
    fn shown(&self) -> Option<&Saved> {
        self.workspaces.iter().find(|w| w.pid == self.active)
    }

    fn shown_mut(&mut self) -> Option<&mut Saved> {
        let active = self.active;
        self.workspaces.iter_mut().find(|w| w.pid == active)
    }

    /// The items of the shown workspace's corner mark and toolbar.
    pub fn items(&self) -> Items {
        self.shown().map(|w| w.items).unwrap_or_default()
    }

    /// Saved workspace `pid` is Stage workspace `stage`, its corner mark and toolbar these items.
    pub fn placed(&mut self, pid: Pid, stage: u8, items: Items) {
        if let Some(w) = self.workspaces.iter_mut().find(|w| w.pid == pid) {
            w.stage = Some(stage);
            w.items = items;
        }
    }

    /// The canvas shows Stage workspace `stage` now: the saved workspace it holds becomes the
    /// shown one and its own settings the panel's. The workspace shown before, if this changed it.
    pub fn show(&mut self, stage: u8) -> Option<Pid> {
        let pid = self.workspaces.iter().find(|w| w.stage == Some(stage))?.pid;
        if pid == self.active {
            return None;
        }
        let old = std::mem::replace(&mut self.active, pid);
        let (always, physics, tiling) = self.shown().map_or((false, false, false), |w| (w.always, w.physics, w.tiling));
        self.settings.always_controls = always;
        self.settings.physics = physics;
        self.settings.tiling = tiling;
        Some(old)
    }

    /// The saved workspaces not in the trash, in order: the user's order for the Stage.
    pub fn order(&self) -> Vec<Pid> {
        self.workspaces.iter().filter(|w| w.trashed.is_none()).map(|w| w.pid).collect()
    }

    /// The workspace shown in place of row `id` when it goes: the next one not in the trash, else
    /// the one before it.
    pub fn neighbour(&self, id: u32) -> Option<Pid> {
        let i = id as usize;
        let live = |w: &&Saved| w.trashed.is_none();
        self.workspaces.iter().skip(i + 1).find(live).or_else(|| self.workspaces.iter().take(i).rev().find(live)).map(|w| w.pid)
    }

    /// What the Stage places for a workspace created by `ops` (`Op::CreateWorkspace`'s).
    pub fn load_of(ops: &[SceneOp]) -> Option<crate::spaces::Load> {
        let pid = ops.iter().find_map(|op| if let SceneOp::AddWorkspace(nw) = op { Some(nw.workspace.pid) } else { None })?;
        Some(crate::spaces::Load::of(&scene_of(ops), pid, Pid::NIL))
    }

    /// The panel's list: the workspaces not in the trash, numbered in order from 1.
    pub fn rows(&self) -> Vec<WorkspaceRow> {
        let mut n = 0;
        self.workspaces
            .iter()
            .enumerate()
            .filter(|(_, w)| w.trashed.is_none())
            .map(|(i, w)| {
                n += 1;
                WorkspaceRow { id: i as u32, number: Some(n), name: w.name.clone(), active: w.pid == self.active }
            })
            .collect()
    }

    /// The trash: each trashed workspace with the days left before it is purged, rounded up.
    pub fn trash(&self, now_ms: i64) -> Vec<TrashRow> {
        let keep = i64::from(self.settings.retention_days) * DAY_MS;
        self.workspaces
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                let left = keep - (now_ms - w.trashed?);
                Some(TrashRow { id: i as u32, name: w.name.clone(), days_left: ((left.max(0) + DAY_MS - 1) / DAY_MS) as u32 })
            })
            .collect()
    }

    /// The next free "Workspace {n}".
    fn new_name(&self) -> String {
        (1..).map(|n| format!("Workspace {n}")).find(|name| !self.workspaces.iter().any(|w| &*w.name == name)).unwrap_or_default()
    }

    /// The scene operations of `op`, applied to this state; `None` when it is refused or not the
    /// Program's to carry out here (its signal is then not set again). `now_ms`: the wall clock.
    pub fn carry_out(&mut self, op: &Op, now_ms: i64) -> Option<Vec<SceneOp>> {
        match op {
            Op::RenameWorkspace { id, name } => {
                let name: String = name.trim().chars().take(80).collect();
                let w = self.workspaces.get_mut(*id as usize).filter(|w| w.trashed.is_none() && !name.is_empty())?;
                w.name = Arc::from(name.as_str());
                Some(vec![SceneOp::SetWorkspace { pid: w.pid, value: WorkspaceValue::Name(Text::from(name.as_str())) }])
            }
            // A new workspace with its default elements (P-31), in one batch. The Stage holds at most
            // `MAX_PLACED` saved workspaces, trashed ones counted.
            Op::CreateWorkspace => {
                if self.workspaces.len() >= crate::spaces::MAX_PLACED {
                    return None;
                }
                let name = self.new_name();
                let pid = Pid::generate();
                let order = self.workspaces.len() as i32;
                let mut ops = vec![SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: SavedWorkspace::new(pid, &name, order), settings: Vec::new() }))];
                ops.extend(crate::elements::seed_ops(pid));
                let made = scene_of(&ops);
                self.workspaces.push(Saved::of(&made, made.workspaces.get(&pid)?));
                Some(ops)
            }
            // The shown workspace may go too: another is shown first (the caller's). The last one
            // not in the trash stays.
            Op::TrashWorkspace(id) => {
                self.neighbour(*id)?;
                let w = self.workspaces.get_mut(*id as usize).filter(|w| w.trashed.is_none())?;
                w.trashed = Some(now_ms);
                Some(vec![SceneOp::Setting { pid: w.pid, key: Text::from(TRASHED), value: Some(Value::Int(now_ms)) }])
            }
            Op::RestoreWorkspace(id) => {
                let w = self.workspaces.get_mut(*id as usize).filter(|w| w.trashed.is_some())?;
                w.trashed = None;
                Some(vec![SceneOp::Setting { pid: w.pid, key: Text::from(TRASHED), value: None }])
            }
            Op::Set(s) => self.set(s),
            _ => None,
        }
    }

    /// A setting's new value: the settings and the scene operation that saves it.
    fn set(&mut self, s: &Setting) -> Option<Vec<SceneOp>> {
        let global = |k: &str, v: Value| vec![SceneOp::Setting { pid: Pid::NIL, key: Text::from(k), value: Some(v) }];
        let st = &mut self.settings;
        Some(match *s {
            Setting::AlwaysControls(b) => {
                let active = self.active;
                let w = self.workspaces.iter_mut().find(|w| w.pid == active)?;
                let (toolbar, corner) = (w.toolbar?, w.corner);
                let visibility = match (b, corner) {
                    (true, _) | (false, None) => Visibility::Always,
                    (false, Some(trigger)) => Visibility::Reveal { trigger, hide_ms: REVEAL_MS },
                };
                w.always = b;
                st.always_controls = b;
                vec![SceneOp::SetPlacement { pid: toolbar, value: PlacementValue::Visibility(visibility) }]
            }
            Setting::Physics(b) => {
                if let Some(w) = self.shown_mut() {
                    w.physics = b;
                }
                self.settings.physics = b;
                vec![SceneOp::SetWorkspace { pid: self.active, value: WorkspaceValue::Physics(b) }]
            }
            Setting::Tiling(b) => {
                if let Some(w) = self.shown_mut() {
                    w.tiling = b;
                }
                self.settings.tiling = b;
                vec![SceneOp::Setting { pid: self.active, key: Text::from(key::TILING), value: Some(Value::Bool(b)) }]
            }
            Setting::Inspect(kind, b) => {
                let i = Inspect::ALL.iter().position(|k| *k == kind)?;
                st.inspect[i] = b;
                global(&format!("{}{}", key::INSPECT, kind.label().to_lowercase()), Value::Bool(b))
            }
            Setting::ShaderEffects(b) => {
                st.shader_effects = b;
                global(key::SHADER_EFFECTS, Value::Bool(b))
            }
            Setting::ReducedMotion(b) => {
                st.reduced_motion = b;
                global(key::REDUCED_MOTION, Value::Bool(b))
            }
            Setting::ShadowRadius(r) if r.is_finite() && r >= 0.0 => {
                st.shadow_radius = r;
                global(key::SHADOW_RADIUS, Value::Float(f64::from(r)))
            }
            Setting::BlurRadius(r) if r.is_finite() && r >= 0.0 => {
                st.blur_radius = r;
                global(key::BLUR_RADIUS, Value::Float(f64::from(r)))
            }
            Setting::FadeMs(ms) if ms <= 10_000 => {
                st.fade_ms = ms;
                global(key::FADE_MS, Value::Int(i64::from(ms)))
            }
            Setting::ConfirmItems(b) => {
                st.confirm_items = b;
                global(key::CONFIRM_ITEMS, Value::Bool(b))
            }
            Setting::ConfirmRecords(b) => {
                st.confirm_records = b;
                global(key::CONFIRM_RECORDS, Value::Bool(b))
            }
            Setting::RetentionDays(d) if (1..=365).contains(&d) => {
                st.retention_days = d;
                global(key::RETENTION_DAYS, Value::Int(i64::from(d)))
            }
            Setting::ShadowRadius(_) | Setting::BlurRadius(_) | Setting::FadeMs(_) | Setting::RetentionDays(_) => return None,
        })
    }
}

/// The wall clock in Unix ms.
fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// The items of the default elements the operations act on (the toolbar for "Always show
/// controls", one item of the canvas for the zoom commands).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Items {
    pub corner: Option<ItemId>,
    pub toolbar: Option<ItemId>,
}

impl Items {
    /// The corner mark and toolbar among a workspace's placed elements.
    pub fn of(placed: &[crate::elements::Placed]) -> Items {
        let item = |kind: lince_tools_workspace::Kind| placed.iter().find(|e| e.kind == kind).map(|e| e.item);
        Items { corner: item(lince_tools_workspace::Kind::CornerMark), toolbar: item(lince_tools_workspace::Kind::Toolbar) }
    }
}

/// The model's state on the Content thread, kept as a World extension so that an answer coming
/// back through the poster (a bindings save) finds it.
pub struct Shared {
    feed: RefCell<Feed>,
    tools: Workspace,
}

/// Sets the panel's workspace signals from the feed: the list, the trash, the settings.
fn set_workspaces(w: &mut World, sh: &Shared) {
    let m = sh.tools.model();
    let f = sh.feed.borrow();
    w.set(m.workspaces, f.rows());
    w.set(m.trash, f.trash(now_ms()));
    w.set(m.settings, f.settings.clone());
}

/// The canvas shows Stage workspace `ws` now (`ShellEvent::WorkspaceShown`, whoever switched):
/// its items are declared at its first showing; the feed follows, the camera of the workspace left
/// is saved, and additions go to the new one.
fn shown(w: &mut World, sh: &Shared, ws: u8, adder: &Adder) {
    crate::spaces::declare_pending(w, ws);
    let left = sh.feed.borrow_mut().show(ws);
    if let Some(left) = left {
        adder.save_camera(left);
        if let Some(p) = w.ext::<crate::store::Placing>() {
            p.canvas.set(ws);
        }
        set_workspaces(w, sh);
    }
}

/// A workspace the Stage placed for the panel (created, or back from the trash): the feed learns
/// its Stage workspace, and its items wait for its first showing.
fn placed(w: &mut World, placed: crate::spaces::Placed) {
    let Some(sh) = w.ext::<Shared>() else { return };
    sh.feed.borrow_mut().placed(placed.pid, placed.stage, placed.items());
    crate::spaces::hold(w, placed);
}

/// Sets every signal from `feed` and returns what carries out the tools' operations (those
/// `elements::carry_out` hands on). Writing the bindings file runs off this thread.
pub fn install(w: &mut World, tools: &Workspace, feed: Feed, adder: Adder) -> Rc<dyn Fn(&mut World, Op)> {
    let m = tools.model();
    w.set(m.workspaces, feed.rows());
    w.set(m.trash, feed.trash(now_ms()));
    w.set(m.settings, feed.settings.clone());
    w.set(m.command_table, feed.table.clone());
    w.set(m.bindings, feed.bindings.clone());
    w.set(m.commands, crate::commands::rows(&feed.table, &feed.bindings));
    if let Some(e) = &feed.bindings_error {
        w.notices.push(e.clone());
    }
    let shared = Rc::new(Shared { feed: RefCell::new(feed), tools: tools.clone() });
    w.set_ext(shared.clone());
    // What the canvas shows, whoever switched it (output 0: the window's one output).
    let (sh, a) = (shared.clone(), adder.clone());
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
        if let ShellEvent::WorkspaceShown { output: 0, workspace } = *ev {
            shown(w, &sh, workspace, &a);
        }
    }));
    Rc::new(move |w: &mut World, op: Op| {
        let m = shared.tools.model();
        match op {
            Op::RunCommand(path) => {
                let items = shared.feed.borrow().items();
                run_command(w, &shared.tools, items, &path);
            }
            Op::SaveBindings(b) => save_bindings(w, &shared, b, adder.clone()),
            // The Stage shows it; the feed follows `WorkspaceShown`.
            Op::SwitchWorkspace(id) | Op::OpenWorkspace { workspace: id, .. } => {
                let item = if let Op::OpenWorkspace { item, .. } = op { item } else { None };
                let pid = shared.feed.borrow().workspaces.get(id as usize).filter(|w| w.trashed.is_none() && w.stage.is_some()).map(|w| w.pid);
                if let Some(pid) = pid {
                    adder.show(pid, item);
                }
            }
            Op::ReloadWorkspaceSettings => {
                let mut s = shared.feed.borrow().settings.clone();
                s.settings_error = None;
                w.set(m.settings, s);
            }
            op => {
                // Trashing the shown workspace shows its neighbour first; restoring one the Stage
                // does not hold yet places it.
                let (active, neighbour) = {
                    let f = shared.feed.borrow();
                    match op {
                        Op::TrashWorkspace(id) => (f.workspaces.get(id as usize).is_some_and(|w| w.pid == f.active), f.neighbour(id)),
                        _ => (false, None),
                    }
                };
                let ops = shared.feed.borrow_mut().carry_out(&op, now_ms());
                let Some(ops) = ops else {
                    if matches!(op, Op::CreateWorkspace) {
                        w.notices.push(Arc::from(format!("At most {} workspaces can be kept.", crate::spaces::MAX_PLACED)));
                    }
                    return;
                };
                match op {
                    // The toolbar's rule on the screen at once (the Stage saves nothing of it: the
                    // batch does).
                    Op::Set(Setting::AlwaysControls(b)) => {
                        let items = shared.feed.borrow().items();
                        if let Some(bar) = items.toolbar {
                            match (b, items.corner) {
                                (false, Some(corner)) => w.reveal(bar, corner, REVEAL_MS),
                                _ => w.set_visible(bar, lince_wire::screen::Visible::Always),
                            }
                        }
                        adder.save(ops);
                    }
                    // Saved and placed by the Stage in one job, then shown (Elements' spec).
                    Op::CreateWorkspace => {
                        let Some(load) = Feed::load_of(&ops) else { return };
                        let (pid, order, a) = (load.pid, shared.feed.borrow().order(), adder.clone());
                        adder.create(
                            load,
                            ops,
                            w.poster(),
                            Box::new(move |w: &mut World, p: Option<crate::spaces::Placed>| match p {
                                Some(p) => {
                                    placed(w, p);
                                    a.order(order);
                                    a.show(pid, None);
                                    if let Some(sh) = w.ext::<Shared>() {
                                        set_workspaces(w, &sh);
                                    }
                                }
                                None => {
                                    if let Some(sh) = w.ext::<Shared>() {
                                        sh.feed.borrow_mut().workspaces.retain(|w| w.pid != pid);
                                        set_workspaces(w, &sh);
                                    }
                                    w.notices.push(Arc::from(format!("At most {} workspaces can be kept.", crate::spaces::MAX_PLACED)));
                                }
                            }),
                        );
                    }
                    Op::TrashWorkspace(_) => {
                        adder.save(ops);
                        if let Some(next) = neighbour.filter(|_| active) {
                            adder.show(next, None);
                        }
                        adder.order(shared.feed.borrow().order());
                    }
                    Op::RestoreWorkspace(id) => {
                        adder.save(ops);
                        let (pid, held, order) = {
                            let f = shared.feed.borrow();
                            let back = f.workspaces.get(id as usize);
                            (back.map(|b| b.pid), back.is_some_and(|b| b.stage.is_none()), f.order())
                        };
                        match pid.filter(|_| held) {
                            Some(pid) => {
                                let a = adder.clone();
                                adder.restore(
                                    pid,
                                    w.poster(),
                                    Box::new(move |w: &mut World, p: Option<crate::spaces::Placed>| {
                                        if let Some(p) = p {
                                            placed(w, p);
                                        }
                                        a.order(order);
                                    }),
                                );
                            }
                            None => {
                                adder.order(order);
                            }
                        }
                    }
                    _ => {
                        adder.save(ops);
                    }
                }
                set_workspaces(w, &shared);
            }
        }
    })
}

/// A command from the palette, as its binding would run it.
fn run_command(w: &mut World, tools: &Workspace, items: Items, path: &str) {
    let Some(id) = crate::commands::id_of(path) else { return };
    if let Some(cmd) = crate::commands::stage_command(id) {
        w.stage_command(cmd);
        return;
    }
    let step = lince_tools_workspace::toolbar::ZOOM_STEP;
    match id {
        "view.zoom-in" | "view.zoom-out" => {
            if let Some(item) = items.corner.or(items.toolbar) {
                w.camera(item, lince_wire::screen::CameraOp::Zoom(if id == "view.zoom-in" { step } else { 1.0 / step }));
            }
        }
        "edit.toggle" | "edit.toggle-native" => {
            let on = tools.edit_mode(w);
            tools.set_edit_mode(w, !on);
        }
        _ => {}
    }
}

/// Saves the bindings on a thread of its own (a file is never written on the Content thread):
/// once written, the Stage rebinds and the model takes them; on failure the old ones stay and a
/// notice says why.
fn save_bindings(w: &mut World, shared: &Shared, b: Bindings, adder: Adder) {
    let (table, path, before) = {
        let f = shared.feed.borrow();
        (f.table.clone(), f.bindings_path.clone(), f.bindings.clone())
    };
    let poster = w.poster();
    let spawned = std::thread::Builder::new().name("bindings-save".into()).spawn(move || {
        let written = crate::commands::write(&table, &path, &b);
        if written.is_ok() {
            let (old, new) = (crate::commands::stage_bindings(&table, &before), crate::commands::stage_bindings(&table, &b));
            adder.bind(crate::commands::rebind(&old, &new));
        }
        poster.post(move |w: &mut World| {
            let Some(sh) = w.ext::<Shared>() else { return };
            match written {
                Ok(()) => {
                    let m = sh.tools.model();
                    let rows = crate::commands::rows(&table, &b);
                    sh.feed.borrow_mut().bindings = b.clone();
                    w.set(m.commands, rows);
                    w.set(m.bindings, b);
                }
                Err(e) => w.notices.push(Arc::from(format!("The shortcuts could not be saved: {e}"))),
            }
        });
    });
    if spawned.is_err() {
        w.notices.push(Arc::from("The shortcuts could not be saved."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> (Scene, Pid, Pid) {
        let mut s = Scene::new();
        let (a, b) = (Pid::generate(), Pid::generate());
        for (pid, name, order) in [(a, "Graph", 0), (b, "Daily", 1)] {
            s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: SavedWorkspace::new(pid, name, order), settings: Vec::new() }))).expect("a workspace");
        }
        for op in crate::elements::seed(&s, a).expect("seeded") {
            s.apply(&op).expect("the defaults");
        }
        (s, a, b)
    }

    fn feed(s: &Scene, active: Pid) -> Feed {
        Feed::from_scene(s, active, crate::commands::table(), PathBuf::from("/nonexistent/interface.lingua"))
    }

    /// Workspaces: listed in order without the trashed ones, renamed, created with the next free
    /// name, trashed (not the shown one) with days left from the retention, restored; every change
    /// is a scene operation that applies to the saved scene.
    #[test]
    fn workspaces_are_renamed_created_trashed_and_restored_as_scene_operations() {
        let (mut s, a, b) = scene();
        let mut f = feed(&s, a);
        let names = |f: &Feed| f.rows().iter().map(|r| (r.id, r.name.to_string(), r.number, r.active)).collect::<Vec<_>>();
        assert_eq!(names(&f), [(0, "Graph".into(), Some(1), true), (1, "Daily".into(), Some(2), false)]);
        let apply = |ops: Option<Vec<SceneOp>>, s: &mut Scene| {
            for op in ops.expect("carried out") {
                s.apply(&op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
            }
        };
        apply(f.carry_out(&Op::RenameWorkspace { id: 1, name: "  Days  ".into() }, 0), &mut s);
        assert_eq!(s.workspaces[&b].name.as_ref(), "Days");
        assert!(f.carry_out(&Op::RenameWorkspace { id: 1, name: "   ".into() }, 0).is_none(), "an empty name is refused");
        apply(f.carry_out(&Op::CreateWorkspace, 0), &mut s);
        assert_eq!(names(&f)[2].1, "Workspace 1");
        let created = f.workspaces[2].pid;
        assert!(s.settings.contains_key(&(created, Text::from(crate::elements::SEEDED))), "created with its default elements");
        assert!(f.workspaces[2].corner.is_some() && f.workspaces[2].toolbar.is_some());
        // The shown workspace may go (its neighbour is shown first); the last one stays.
        assert_eq!(f.neighbour(0), Some(b), "the next one");
        assert_eq!(f.neighbour(2), Some(b), "else the one before");
        let mut g = f.clone();
        assert!(g.carry_out(&Op::TrashWorkspace(0), 0).is_some(), "the shown workspace may go");
        assert!(g.carry_out(&Op::TrashWorkspace(1), 0).is_some());
        assert!(g.carry_out(&Op::TrashWorkspace(2), 0).is_none(), "the last one stays");
        assert_eq!(g.order(), [created]);
        let t0 = 1_000 * DAY_MS;
        apply(f.carry_out(&Op::TrashWorkspace(1), t0), &mut s);
        assert_eq!(s.settings.get(&(b, Text::from(TRASHED))), Some(&Value::Int(t0)));
        assert_eq!(names(&f).iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), ["Graph", "Workspace 1"], "out of the list");
        assert_eq!(names(&f)[1].2, Some(2), "numbered without the trashed one");
        let trash = f.trash(t0 + DAY_MS / 2);
        assert_eq!((trash.len(), trash[0].id, trash[0].days_left), (1, 1, 10), "the default retention, rounded up");
        assert_eq!(f.trash(t0 + 11 * DAY_MS)[0].days_left, 0);
        apply(f.carry_out(&Op::RestoreWorkspace(1), t0), &mut s);
        assert_eq!(s.settings.get(&(b, Text::from(TRASHED))), None);
        assert_eq!(names(&f).len(), 3);
        // Read again from the saved scene: the same state.
        let again = feed(&s, a);
        assert_eq!(again.workspaces, f.workspaces);
        s.check().expect("consistent");
    }

    /// Settings: each is saved as the scene holds it and read back; "Always show controls" sets the
    /// toolbar's rule (shown always, or revealed by the corner mark); out-of-range values are refused.
    #[test]
    fn settings_are_saved_and_read_back() {
        let (mut s, a, _) = scene();
        let mut f = feed(&s, a);
        assert!(!f.settings.always_controls, "the toolbar is revealed by the corner mark by default");
        let set = |f: &mut Feed, s: &mut Scene, v: Setting| {
            for op in f.carry_out(&Op::Set(v), 0).expect("saved") {
                s.apply(&op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
            }
        };
        set(&mut f, &mut s, Setting::AlwaysControls(true));
        set(&mut f, &mut s, Setting::Physics(true));
        set(&mut f, &mut s, Setting::Tiling(true));
        set(&mut f, &mut s, Setting::Inspect(Inspect::Hover, true));
        set(&mut f, &mut s, Setting::ShadowRadius(4.0));
        set(&mut f, &mut s, Setting::FadeMs(120));
        set(&mut f, &mut s, Setting::ConfirmItems(false));
        set(&mut f, &mut s, Setting::RetentionDays(30));
        assert!(f.carry_out(&Op::Set(Setting::RetentionDays(0)), 0).is_none());
        assert!(f.carry_out(&Op::Set(Setting::BlurRadius(f32::NAN)), 0).is_none());
        let back = feed(&s, a).settings;
        assert_eq!(back, f.settings);
        assert!(back.always_controls && back.physics && back.tiling && back.inspect[1] && !back.confirm_items);
        assert_eq!((back.shadow_radius, back.fade_ms, back.retention_days), (4.0, 120, 30));
        // Back to revealed: the toolbar's rule names the corner mark again.
        set(&mut f, &mut s, Setting::AlwaysControls(false));
        let bar = crate::elements::saved(&s, a).into_iter().find(|e| e.kind == lince_tools_workspace::Kind::Toolbar).expect("the toolbar");
        assert!(matches!(bar.visibility, Visibility::Reveal { trigger, .. } if Some(trigger) == f.workspaces[0].corner));
        s.check().expect("consistent");
    }

    /// The shown workspace follows what the canvas shows (P-44): its own settings become the
    /// panel's and its elements' items the ones the operations act on; a Stage workspace the feed
    /// does not hold changes nothing.
    #[test]
    fn the_shown_workspace_follows_the_canvas() {
        let (mut s, a, b) = scene();
        s.apply(&SceneOp::SetWorkspace { pid: b, value: WorkspaceValue::Physics(true) }).expect("physics");
        s.apply(&SceneOp::Setting { pid: b, key: Text::from(key::TILING), value: Some(Value::Bool(true)) }).expect("tiling");
        let mut f = feed(&s, a);
        assert!(!f.settings.physics && !f.settings.tiling);
        let graph = Items { corner: Some(1), toolbar: Some(2) };
        f.placed(a, 0, graph);
        f.placed(b, 3, Items::default());
        assert_eq!(f.show(0), None, "already shown");
        assert_eq!(f.show(7), None, "not a saved workspace");
        assert_eq!(f.show(3), Some(a), "the one left");
        assert_eq!(f.active, b);
        assert!(f.settings.physics && f.settings.tiling, "its own settings");
        assert_eq!(f.rows().iter().find(|r| r.active).map(|r| r.id), Some(1));
        assert_eq!(f.items(), Items::default());
        assert_eq!(f.show(0), Some(b));
        assert_eq!(f.items(), graph);
        assert!(!f.settings.physics && !f.settings.tiling);
        // A setting changes the shown workspace's own.
        f.carry_out(&Op::Set(Setting::Physics(true)), 0).expect("saved");
        f.show(3);
        f.carry_out(&Op::Set(Setting::Physics(false)), 0).expect("saved");
        f.show(0);
        assert!(f.settings.physics, "Graph's own, set before");
        f.show(3);
        assert!(!f.settings.physics, "Daily's own");
    }

    /// Switching workspaces end to end on the null Stage with Content (P-44): two saved
    /// workspaces placed as at start (the second's items declared only when it is first shown); the
    /// panel's Switch shows the second with its saved camera, the feed follows, the first's camera
    /// is saved; switching back finds the first's camera kept; a bound command shows a workspace by
    /// its place in the user's order; a created workspace is saved with its default elements and
    /// shown; trashing the shown workspace shows its neighbour.
    #[test]
    fn workspaces_switch_and_back_with_their_cameras() {
        use crate::adding::{Ext, SharedSink};
        use crate::spaces::Load;
        use lince_scene::{Batch, BatchSink, Cameras, FlatCamera, WorldPos};
        use lince_stage::stage::proto::StageCtl;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        const PATIENCE: Duration = Duration::from_secs(30);
        struct ToTest(mpsc::Sender<Batch>);
        impl BatchSink for ToTest {
            fn push(&mut self, batch: Batch) {
                let _ = self.0.send(batch);
            }
            fn pump(&mut self) -> bool {
                true
            }
        }
        // Graph (shown, its view at (300, −200), zoom 1) and Daily (saved camera (1000, 0) at
        // zoom 0.5), both with their default elements.
        let (mut scene, a, b) = scene();
        for op in crate::elements::seed(&scene, b).expect("seeded") {
            scene.apply(&op).expect("Daily's defaults");
        }
        let daily = Cameras { flat: FlatCamera { centre: WorldPos::from_units([1000.0, 0.0, 0.0]), zoom: 0.5, rot: 0.0 }, ..Cameras::default() };
        scene.apply(&SceneOp::SetWorkspace { pid: b, value: WorkspaceValue::Cameras(daily) }).expect("Daily's camera");
        let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
        let (stage_ends, content_ends, _dynamics) = lince_wire::channels().expect("rings");
        let cfg = lince_stage::harness::NullStageConfig { fonts: Some(fonts.clone()), ..Default::default() };
        let (tx, batches) = mpsc::channel();
        let graph_elements = crate::elements::saved(&scene, a);
        let daily_load = Load::of(&scene, b, Pid::NIL);
        let (mut stage, grants, (adder, canvas, graph_placed, daily_placed)) = lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
            let canvas = s.add_workspace();
            let v = s.add_view(0, canvas);
            s.set_camera(v, [300.0, -200.0], 1.0);
            s.set_workspace_pid(canvas, a);
            let sink = SharedSink::new(Box::new(ToTest(tx)));
            s.set_batch_sink(Box::new(sink.clone()));
            let graph_placed = crate::elements::place(s, canvas, &graph_elements);
            let daily_placed = crate::spaces::place(s, &daily_load);
            let (mut ext, adder) = Ext::new(None, canvas, a, Some(sink)).expect("the extension");
            ext.spaces_mut().placed(a, canvas, Cameras::default());
            ext.spaces_mut().placed(b, daily_placed.stage, daily_load.cameras);
            ext.spaces_mut().set_order(s, &[a, b]);
            ((adder, canvas, graph_placed, daily_placed), ext)
        })
        .expect("the null host starts");
        let daily_ws = daily_placed.stage;
        let daily_corner = crate::workspace::Items::of(&daily_placed.elements).corner.expect("Daily's corner mark");

        // Content as the window runs it: the tools, the workspace tools with Graph's elements, the
        // feed with both workspaces, Daily's items waiting for its first showing.
        let (go_tx, go_rx) = mpsc::channel::<Box<dyn FnOnce(&mut World) + Send>>();
        let content_adder = adder.clone();
        let content_scene = scene.clone();
        let content = std::thread::spawn(move || {
            let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
            let tools = lince_components::Tools::install(&mut c.w);
            let ws_tools = crate::elements::declare(&mut c.w, &graph_placed, canvas);
            c.w.set_ext(Rc::new(crate::store::Placing { tools, workspace: ws_tools.clone(), canvas: std::cell::Cell::new(canvas), adder: Some(content_adder.clone()), view: 0 }));
            let mut f = Feed::from_scene(&content_scene, a, crate::commands::table(), PathBuf::from("/nonexistent/interface.lingua"));
            f.placed(a, canvas, Items::of(&graph_placed));
            f.placed(b, daily_placed.stage, daily_placed.items());
            crate::spaces::hold(&mut c.w, daily_placed);
            let rest = install(&mut c.w, &ws_tools, f, content_adder);
            crate::elements::carry_out(&mut c.w, &ws_tools, Rc::new(|_: &[ItemId]| {}), Some(rest));
            let poster = c.w.poster();
            std::thread::spawn(move || {
                while let Ok(f) = go_rx.recv() {
                    poster.post(f);
                }
            });
            c.run(content_ends, None);
        });
        // Runs `f` on the Content thread and hands back what it returns.
        let ask = |f: Box<dyn FnOnce(&mut World) -> (Pid, bool, usize) + Send>| -> (Pid, bool, usize) {
            let (rtx, rrx) = mpsc::channel();
            go_tx.send(Box::new(move |w: &mut World| {
                let _ = rtx.send(f(w));
            }))
            .expect("posted");
            rrx.recv_timeout(PATIENCE).expect("Content answers")
        };
        // The shown workspace, whether Daily's corner mark is declared, the panel's workspaces.
        let state = move |w: &mut World| {
            let sh = w.ext::<Shared>().expect("the model");
            let f = sh.feed.borrow();
            (f.active, w.items.contains_key(&daily_corner), f.order().len())
        };
        let op = |o: Op| {
            go_tx.send(Box::new(move |w: &mut World| w.ext::<crate::store::Placing>().expect("placing").workspace.model().push(o))).expect("posted");
        };
        let camera = |stage: &mut lince_stage::harness::StageHandle| {
            let (rtx, rrx) = mpsc::channel();
            stage.send(StageCtl::Probe { view: 0, reply: rtx });
            let p = rrx.recv_timeout(PATIENCE).expect("a probe");
            (p.centre, p.zoom)
        };
        let until = |what: &str, cond: &mut dyn FnMut() -> bool| {
            let deadline = Instant::now() + PATIENCE;
            while !cond() {
                assert!(Instant::now() < deadline, "{what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        assert!(stage.settle(Duration::from_millis(50), PATIENCE), "the start rests");
        assert_eq!(ask(Box::new(state)), (a, false, 2), "Graph shown; Daily's items not declared");

        // The panel's Switch: Daily with its saved camera; the feed follows; Graph's camera saved.
        op(Op::SwitchWorkspace(1));
        until("Daily shown with its saved camera", &mut || camera(&mut stage) == ([1000.0, 0.0], 0.5));
        until("the feed follows and Daily's items are declared", &mut || ask(Box::new(state)) == (b, true, 2));
        let saved = batches.recv_timeout(PATIENCE).expect("Graph's camera is saved");
        match saved.ops.as_slice() {
            [SceneOp::SetWorkspace { pid, value: WorkspaceValue::Cameras(c) }] if *pid == a => {
                let u = c.flat.centre.to_units();
                assert_eq!(([u[0], u[1]], c.flat.zoom), ([300.0, -200.0], 1.0), "where the canvas left it");
            }
            ops => panic!("Graph's camera: {ops:?}"),
        }
        assert_eq!(saved.group, 0, "a camera is not an undoable action");

        // Back: Graph's camera kept by the Stage.
        op(Op::SwitchWorkspace(0));
        until("Graph shown with its camera kept", &mut || camera(&mut stage) == ([300.0, -200.0], 1.0));
        until("the feed follows", &mut || ask(Box::new(state)).0 == a);

        // A bound command shows the workspace at a place in the user's order the Program gave.
        go_tx.send(Box::new(|w: &mut World| w.stage_command(lince_wire::screen::command::select_workspace(1)))).expect("posted");
        until("the second in the order", &mut || camera(&mut stage) == ([1000.0, 0.0], 0.5));
        until("the feed follows", &mut || ask(Box::new(state)).0 == b);

        // Create: saved with its defaults in one batch of the Program's range, placed and shown.
        op(Op::CreateWorkspace);
        let made = loop {
            let batch = batches.recv_timeout(PATIENCE).expect("the new workspace is saved");
            if let Some(SceneOp::AddWorkspace(nw)) = batch.ops.first() {
                assert_ne!(batch.group & (1 << 63), 0, "the Program's undo range");
                assert!(batch.ops.iter().any(|o| matches!(o, SceneOp::Setting { key, .. } if &**key == crate::elements::SEEDED)), "with its default elements");
                break nw.workspace.pid;
            }
        };
        until("the created workspace shown", &mut || ask(Box::new(state)) == (made, true, 3));
        assert_eq!(camera(&mut stage), ([0.0, 0.0], 1.0), "a new workspace's camera");

        // Trash the shown one: its neighbour (Daily, before it) is shown first.
        op(Op::TrashWorkspace(2));
        until("Daily shown in its place", &mut || camera(&mut stage) == ([1000.0, 0.0], 0.5));
        until("the feed follows, two left", &mut || ask(Box::new(state)) == (b, true, 2));
        drop(go_tx);
        stage.stop().expect("a clean stop");
        content.join().expect("content stops");
        let _ = canvas;
        let _ = daily_ws;
    }
}
