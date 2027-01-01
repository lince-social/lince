pub mod config;
pub mod interface;
pub mod layout_panel;
pub(crate) mod lifecycle;
pub(crate) mod setup;
pub(crate) mod space;
pub(crate) mod temporary;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::world::{Location, ShellEvent, World};
use lince_scene::{
    NewWorkspace, Pid, PlacementValue, Scene, SceneOp, Text, Value, Visibility,
    Workspace as SavedWorkspace, WorkspaceValue,
};
use lince_wire::ItemId;
use lince_workspace::Workspace;
use lince_workspace::keys::{Bindings, CommandDef};
use lince_workspace::model::{Inspect, Op, Setting, Settings, TrashRow, WorkspaceRow};
use lince_workspace::toolbar::REVEAL_MS;

use crate::adding::Adder;

pub const TRASHED: &str = "workspace.trashed";
pub const DISCARDED: i64 = 0;
pub const DAY_MS: i64 = 86_400_000;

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
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    space: Option<Text>,
    earth_pin: Option<Text>,
    earth_choices: Option<space::Choices>,
    preview: Arc<[[f64; 4]]>,
    terrain: Vec<(Pid, [f64;2], lince_scene::spatial::TerrainEffectSpec)>,
    canvas_id: u64,
    temporary: bool,
    pub pid: Pid,
    order: i32,
    pub name: Arc<str>,
    pub trashed: Option<i64>,
    pub physics: bool,
    config: config::Config,
    config_error: Option<Arc<str>>,
    file_status: Arc<str>,
    config_requested: bool,
    pub tiling: bool,
    pub corner: Option<Pid>,
    pub toolbar: Option<Pid>,
    pub always: bool,
    pub bell: Option<Pid>,
    pub stage: Option<u8>,
    pub items: Items,
}

impl Saved {
    pub(crate) fn of(scene: &Scene, ws: &SavedWorkspace) -> Saved {
        let saved = crate::elements::saved(scene, ws.pid);
        let pid_of = |kind: lince_workspace::Kind| {
            saved
                .iter()
                .find(|e| e.kind == kind)
                .map(|e| (e.pid, e.visibility))
        };
        let toolbar = pid_of(lince_workspace::Kind::Toolbar);
        Saved {
            space: space::source(scene, ws.pid),
            earth_choices: space::Choices::read(scene, ws.pid),
            earth_pin: match scene.settings.get(&(Pid::NIL, space::pin_key(ws.pid))) {
                Some(Value::Text(raw)) => Some(raw.clone()),
                _ => None,
            },
            preview: ws.z_order.iter().rev()
                .filter_map(|pid| scene.placements.get(pid))
                .filter(|p| p.pin.is_none() && p.layer == 0 && p.visibility == Visibility::Always)
                .take(4096)
                .map(|p| {
                    let [x, y, _] = p.pos.to_units();
                    [x, y, f64::from(p.natural[0]), f64::from(p.natural[1])]
                }).collect(),
            terrain:scene.spatial.iter().filter_map(|(pid,v)|{
                let lince_scene::spatial::Spatial::Terrain(effect)=v else{return None};
                let placement=scene.placements.get(pid).filter(|p|p.workspace==ws.pid)?;
                let [x,y,_]=placement.pos.to_units();
                Some((*pid,[x,y],effect.clone()))
            }).collect(),
            pid: ws.pid,
            temporary: lince_journal::temporary::is(scene, ws.pid),
            order: ws.order,
            name: Arc::from(&*ws.name),
            trashed: match scene.settings.get(&(ws.pid, Text::from(TRASHED))) {
                Some(Value::Int(t)) => Some(*t),
                _ => None,
            },
            physics: ws.physics,
            canvas_id: crate::canvas_host::workspace_id(scene,ws.pid),
            config: config::Config::from_saved(config::saved(scene,ws.pid,ws.physics)),
            config_error: None,
            file_status: Arc::from("Checking workspace file…"),
            config_requested: false,
            tiling: ws.arrangement.mode != lince_scene::TileMode::Off,
            corner: pid_of(lince_workspace::Kind::CornerMark).map(|(p, _)| p),
            toolbar: toolbar.map(|(p, _)| p),
            always: toolbar.is_some_and(|(_, v)| v == Visibility::Always),
            bell: crate::boards::bell_pid(scene, ws.pid),
            stage: None,
            items: Items::default(),
        }
    }
}

fn scene_of(ops: &[SceneOp]) -> Scene {
    let mut s = Scene::new();
    for op in ops {
        let _ = s.apply(op);
    }
    s
}

const OUTPUT_HISTORY: usize = 16;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutputRec {
    pub key: Text,
    pub saved: lince_scene::Output,
}

impl OutputRec {
    pub fn shown(&self, pid: Pid) -> Option<lince_scene::Output> {
        if self.saved.workspace == Some(pid) {
            return None;
        }
        let mut history: Vec<Pid> = self
            .saved
            .workspace
            .into_iter()
            .chain(self.saved.history.iter().copied())
            .filter(|w| *w != pid)
            .collect();
        history.truncate(OUTPUT_HISTORY);
        Some(lince_scene::Output {
            workspace: Some(pid),
            history,
        })
    }
}

enum WorkspaceMove {
    Earlier,
    Later,
    Onto { id: u32, target: u32 },
}

#[derive(Clone, Debug)]
pub struct Feed {
    pub outputs: Vec<OutputRec>,
    pub save_outputs: bool,
    pub workspaces: Vec<Saved>,
    pub active: Pid,
    pub settings: Settings,
    pub table: Vec<CommandDef>,
    pub bindings: Bindings,
    pub bindings_path: PathBuf,
    pub config_files: Option<config::Files>,
    pub bindings_error: Option<Arc<str>>,
    pub folders: crate::folders::Kept,
    pub folders_writer: Option<crate::folders::KeptWriter>,
    pub undo: Option<lince_journal::UndoLabels>,
    pub undo_shown: crate::commands::UndoNames,
    pub logout: Option<std::sync::mpsc::Sender<()>>,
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

pub fn retention_days(scene: &Scene) -> u32 {
    int_of(
        scene,
        key::RETENTION_DAYS,
        i64::from(Settings::default().retention_days),
    )
    .clamp(1, 365) as u32
}

impl Feed {
    pub fn from_scene(
        scene: &Scene,
        active: Pid,
        table: Vec<CommandDef>,
        bindings_path: PathBuf,
    ) -> Feed {
        let workspaces: Vec<Saved> = scene
            .workspaces_in_order()
            .into_iter()
            .map(|ws| Saved::of(scene, ws))
            .collect();
        let shown = workspaces.iter().find(|w| w.pid == active);
        let defaults = Settings::default();
        let mut inspect = [false; 5];
        for (i, k) in Inspect::ALL.iter().enumerate() {
            inspect[i] = bool_of(
                scene,
                &format!("{}{}", key::INSPECT, k.label().to_lowercase()),
                false,
            );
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
            fade_ms: int_of(scene, key::FADE_MS, i64::from(defaults.fade_ms)).clamp(0, 10_000)
                as u32,
            confirm_items: bool_of(scene, key::CONFIRM_ITEMS, defaults.confirm_items),
            confirm_records: bool_of(scene, key::CONFIRM_RECORDS, defaults.confirm_records),
            retention_days: retention_days(scene),
            settings_path: Arc::from("the saved scene"),
            ..defaults
        };
        let (bindings, bindings_error) = match crate::commands::read(&table, &bindings_path) {
            Ok(b) => (b, None),
            Err(e) => (
                Bindings::default(),
                Some(Arc::from(format!(
                    "The shortcuts file could not be read: {e}"
                ))),
            ),
        };
        Feed {
            config_files: None,
            outputs: Vec::new(),
            save_outputs: false,
            workspaces,
            active,
            settings,
            table,
            bindings,
            bindings_path,
            bindings_error,
            folders: crate::folders::Kept::default(),
            folders_writer: None,
            undo: None,
            undo_shown: Default::default(),
            logout: None,
        }
    }

    pub fn output_shown(&mut self, o: usize, stage: u8) -> Option<SceneOp> {
        let pid = self.workspaces.iter().find(|w| w.stage == Some(stage) && !w.temporary)?.pid;
        let rec = self.outputs.get_mut(o)?;
        rec.saved = rec.shown(pid)?;
        self.save_outputs.then(|| SceneOp::SetOutput {
            key: rec.key.clone(),
            output: Some(Box::new(rec.saved.clone())),
        })
    }

    fn shown(&self) -> Option<&Saved> {
        self.workspaces.iter().find(|w| w.pid == self.active)
    }

    fn show_config(&mut self) {
        if let Some(space) = self.shown() {
            let (physics, error, status) = (space.physics, space.config_error.clone(),space.file_status.clone());
            self.settings.workspace_sync = status;
            self.settings.physics = physics;
            self.settings.settings_error = error;
        }
        if self.shown().is_some_and(|space| space.temporary) {
            self.settings.settings_path = "Temporary workspace".into();
            self.settings.workspace_sync = "In memory only. Closing discards this layout.".into();
        } else if let Some(files) = &self.config_files {
            self.settings.settings_path = files.path(self.active);
        }
    }

    fn shown_mut(&mut self) -> Option<&mut Saved> {
        let active = self.active;
        self.workspaces.iter_mut().find(|w| w.pid == active)
    }

    pub fn items(&self) -> Items {
        self.shown().map(|w| w.items).unwrap_or_default()
    }

    pub fn placed(&mut self, pid: Pid, stage: u8, items: Items) {
        if let Some(w) = self.workspaces.iter_mut().find(|w| w.pid == pid) {
            w.stage = Some(stage);
            w.items = items;
        }
    }

    pub fn show(&mut self, stage: u8) -> Option<Pid> {
        let pid = self.workspaces.iter().find(|w| w.stage == Some(stage))?.pid;
        if pid == self.active {
            return None;
        }
        let old = std::mem::replace(&mut self.active, pid);
        let (always, physics, tiling) = self
            .shown()
            .map_or((false, false, false), |w| (w.always, w.physics, w.tiling));
        self.settings.always_controls = always;
        self.settings.physics = physics;
        self.settings.tiling = tiling;
        self.show_config();
        Some(old)
    }

    fn ordered(&self) -> Vec<(usize, &Saved)> {
        let mut rows: Vec<_> = self.workspaces.iter().enumerate().collect();
        rows.sort_unstable_by_key(|(_, row)| (row.order, row.pid));
        rows
    }

    pub fn order(&self) -> Vec<Pid> {
        self.ordered()
            .into_iter()
            .filter(|(_, w)| w.trashed.is_none())
            .map(|(_, w)| w.pid)
            .collect()
    }

    pub fn neighbour(&self, id: u32) -> Option<Pid> {
        let rows = self.ordered();
        let at = rows.iter().position(|(i, _)| *i == id as usize)?;
        rows[at + 1..]
            .iter()
            .chain(rows[..at].iter().rev())
            .find(|(_, w)| w.trashed.is_none())
            .map(|(_, w)| w.pid)
    }

    fn move_workspace(
        &mut self,
        movement: WorkspaceMove,
        save: impl FnOnce(Vec<SceneOp>) -> bool,
    ) -> Result<bool, &'static str> {
        let mut rows = self.ordered();
        let mut live: Vec<_> = (0..rows.len())
            .filter(|&i| rows[i].1.trashed.is_none())
            .collect();
        let (from, to) = match movement {
            WorkspaceMove::Onto { id, target } => {
                let position = |id: u32| live.iter().position(|&i| rows[i].0 == id as usize);
                let (Some(from), Some(to)) = (position(id), position(target)) else {
                    return Ok(false);
                };
                (from, to)
            }
            WorkspaceMove::Earlier | WorkspaceMove::Later => {
                let Some(from) = live.iter().position(|&i| rows[i].1.pid == self.active) else {
                    return Ok(false);
                };
                let to = match movement {
                    WorkspaceMove::Earlier => from.saturating_sub(1),
                    _ => (from + 1).min(live.len() - 1),
                };
                (from, to)
            }
        };
        let path = &mut live[from.min(to)..=from.max(to)];
        if from == to || path.iter().any(|&i| rows[i].1.temporary) {
            return Ok(false);
        }
        if from > to {
            path.reverse();
        }
        for pair in path.windows(2) {
            rows.swap(pair[0], pair[1]);
        }
        let changes: Vec<_> = rows.into_iter().enumerate()
            .filter_map(|(rank, (slot, w))| {
                if w.temporary {
                    return None;
                }
                let order = rank as i32;
                (order != w.order).then_some((slot, w.pid, order))
            }).collect();
        let ops = changes.iter().map(|&(_, pid, order)| SceneOp::SetWorkspace {
            pid, value: WorkspaceValue::Order(order),
        }).collect();
        if !save(ops) {
            return Err("The new workspace order could not be saved.");
        }
        for (slot, _, order) in changes {
            self.workspaces[slot].order = order;
        }
        Ok(true)
    }

    pub fn load_of(ops: &[SceneOp]) -> Option<crate::spaces::Load> {
        let pid = ops.iter().find_map(|op| {
            if let SceneOp::AddWorkspace(nw) = op {
                Some(nw.workspace.pid)
            } else {
                None
            }
        })?;
        Some(crate::spaces::Load::of(&scene_of(ops), pid, Pid::NIL))
    }

    pub fn rows(&self) -> Vec<WorkspaceRow> {
        let mut n = 0;
        self.ordered()
            .into_iter()
            .filter(|(_, w)| w.trashed.is_none())
            .map(|(i, w)| {
                n += 1;
                WorkspaceRow {
                    id: i as u32,
                    number: Some(n),
                    name: w.name.clone(),
                    active: w.pid == self.active,
                    stage: w.stage,
                }
            })
            .collect()
    }

    pub fn names<M: Default + Extend<(u8, Arc<str>)>>(&self) -> M {
        let mut names = M::default();
        names.extend(
            self.workspaces
                .iter()
                .filter(|w| w.trashed.is_none())
                .filter_map(|w| Some((w.stage?, w.name.clone()))),
        );
        names
    }

    pub fn trash(&self, now_ms: i64) -> Vec<TrashRow> {
        let keep = i64::from(self.settings.retention_days) * DAY_MS;
        self.workspaces
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                let left = keep - (now_ms - w.trashed.filter(|&t| t != DISCARDED)?);
                Some(TrashRow {
                    id: i as u32,
                    name: w.name.clone(),
                    days_left: ((left.max(0) + DAY_MS - 1) / DAY_MS) as u32,
                })
            })
            .collect()
    }

    fn new_name(&self) -> String {
        (1..)
            .map(|n| format!("Workspace {n}"))
            .find(|name| !self.workspaces.iter().any(|w| &*w.name == name))
            .unwrap_or_default()
    }

    pub fn carry_out(&mut self, op: &Op, now_ms: i64) -> Option<Vec<SceneOp>> {
        match op {
            Op::RenameWorkspace { id, name } => {
                let name: String = name.trim().chars().take(80).collect();
                let w = self
                    .workspaces
                    .get_mut(*id as usize)
                    .filter(|w| w.trashed.is_none() && !name.is_empty())?;
                w.name = Arc::from(name.as_str());
                Some(vec![SceneOp::SetWorkspace {
                    pid: w.pid,
                    value: WorkspaceValue::Name(Text::from(name.as_str())),
                }])
            }
            Op::CreateWorkspace => {
                let name = self.new_name();
                self.create(&name).map(|(_, ops)| ops)
            }
            Op::TrashWorkspace(id) => {
                self.neighbour(*id)?;
                let w = self
                    .workspaces
                    .get_mut(*id as usize)
                    .filter(|w| w.trashed.is_none())?;
                let now_ms = if w.temporary { DISCARDED } else { now_ms };
                w.trashed = Some(now_ms);
                Some(vec![SceneOp::Setting {
                    pid: w.pid,
                    key: Text::from(TRASHED),
                    value: Some(Value::Int(now_ms)),
                }])
            }
            Op::RestoreWorkspace(id) => {
                let w = self
                    .workspaces
                    .get_mut(*id as usize)
                    .filter(|w| w.trashed.is_some() && !w.temporary)?;
                w.trashed = None;
                Some(vec![SceneOp::Setting {
                    pid: w.pid,
                    key: Text::from(TRASHED),
                    value: None,
                }])
            }
            Op::Set(s) => self.set(s),
            _ => None,
        }
    }

    pub fn create(&mut self, name: &str) -> Option<(Pid, Vec<SceneOp>)> {
        if self.workspaces.len() >= crate::spaces::MAX_PLACED {
            return None;
        }
        let pid = Pid::generate();
        let order = self.workspaces.len() as i32;
        let mut ops = vec![SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: SavedWorkspace::new(pid, name, order),
            settings: Vec::new(),
        }))];
        ops.extend(crate::elements::seed_ops(pid));
        let made = scene_of(&ops);
        self.workspaces
            .push(Saved::of(&made, made.workspaces.get(&pid)?));
        Some((pid, ops))
    }

    pub fn discard(&mut self, pid: Pid) -> Option<Vec<SceneOp>> {
        let w = self
            .workspaces
            .iter_mut()
            .find(|w| w.pid == pid && w.trashed.is_none())?;
        w.trashed = Some(DISCARDED);
        Some(vec![SceneOp::Setting {
            pid,
            key: Text::from(TRASHED),
            value: Some(Value::Int(DISCARDED)),
        }])
    }

    fn set(&mut self, s: &Setting) -> Option<Vec<SceneOp>> {
        if !s.valid() {
            return None;
        }
        let global = |k: &str, v: Value| {
            vec![SceneOp::Setting {
                pid: Pid::NIL,
                key: Text::from(k),
                value: Some(v),
            }]
        };
        let st = &mut self.settings;
        Some(match *s {
            Setting::AlwaysControls(b) => {
                let active = self.active;
                let w = self.workspaces.iter_mut().find(|w| w.pid == active)?;
                let (toolbar, corner, bell) = (w.toolbar?, w.corner, w.bell);
                let visibility = match (b, corner) {
                    (true, _) | (false, None) => Visibility::Always,
                    (false, Some(trigger)) => Visibility::Reveal {
                        trigger,
                        hide_ms: REVEAL_MS,
                    },
                };
                w.always = b;
                st.always_controls = b;
                [Some(toolbar), bell]
                    .into_iter()
                    .flatten()
                    .map(|pid| SceneOp::SetPlacement {
                        pid,
                        value: PlacementValue::Visibility(visibility),
                    })
                    .collect()
            }
            Setting::Physics(b) => {
                if let Some(w) = self.shown_mut() {
                    w.physics = b;
                }
                self.settings.physics = b;
                vec![SceneOp::SetWorkspace {
                    pid: self.active,
                    value: WorkspaceValue::Physics(b),
                }]
            }
            Setting::Tiling(_) => return None,
            Setting::Inspect(kind, b) => {
                let i = Inspect::ALL.iter().position(|k| *k == kind)?;
                st.inspect[i] = b;
                global(
                    &format!("{}{}", key::INSPECT, kind.label().to_lowercase()),
                    Value::Bool(b),
                )
            }
            Setting::ShaderEffects(b) => {
                st.shader_effects = b;
                global(key::SHADER_EFFECTS, Value::Bool(b))
            }
            Setting::ReducedMotion(b) => {
                st.reduced_motion = b;
                global(key::REDUCED_MOTION, Value::Bool(b))
            }
            Setting::ShadowRadius(r) => {
                st.shadow_radius = r;
                global(key::SHADOW_RADIUS, Value::Float(f64::from(r)))
            }
            Setting::BlurRadius(r) => {
                st.blur_radius = r;
                global(key::BLUR_RADIUS, Value::Float(f64::from(r)))
            }
            Setting::FadeMs(ms) => {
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
            Setting::RetentionDays(d) => {
                st.retention_days = d;
                global(key::RETENTION_DAYS, Value::Int(i64::from(d)))
            }
        })
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Items {
    pub corner: Option<ItemId>,
    pub toolbar: Option<ItemId>,
}

impl Items {
    pub fn of(placed: &[crate::elements::Placed]) -> Items {
        let item =
            |kind: lince_workspace::Kind| placed.iter().find(|e| e.kind == kind).map(|e| e.item);
        Items {
            corner: item(lince_workspace::Kind::CornerMark),
            toolbar: item(lince_workspace::Kind::Toolbar),
        }
    }
}

pub struct Shared {
    feed: RefCell<Feed>,
    shown_by_output: RefCell<std::collections::BTreeMap<u8, u8>>,
    components: Workspace,
    adder: Adder,
}

pub fn keep_settings(w: &mut World, pid: Pid) {
    if let Some(shared) = w.ext::<Shared>()
        && shared.feed.borrow().config_files.is_some()
    {
        config::request(w, &shared, pid, config::Change::Reload);
    }
}

pub(crate) fn selected_windows(w:&World)->Vec<(u32,Arc<str>)>{
    let Some(shared)=w.ext::<Shared>() else{return vec![]};
    let model=shared.components.model();
    let windows=w.peek(model.windows).unwrap_or_default();
    w.peek(model.selection_windows).unwrap_or_default().into_iter().map(|id|{
        let title=windows.iter().find(|(window,_)|*window==id).map_or_else(||Arc::from("Program window"),|(_,name)|name.clone());
        (id,title)
    }).collect()
}

pub fn active(w: &World) -> Option<Pid> {
    w.ext::<Shared>().map(|sh| sh.feed.borrow().active)
}

pub(crate) fn canvas_id(w: &World, pid: Pid) -> Option<u64> {
    w.ext::<Shared>()?.feed.borrow().workspaces.iter()
        .find(|ws|ws.pid==pid && ws.trashed.is_none()).map(|ws|ws.canvas_id)
}

pub fn pid_of_stage(w: &World, stage: u8) -> Option<Pid> {
    w.ext::<Shared>().and_then(|sh| {
        sh.feed
            .borrow()
            .workspaces
            .iter()
            .find(|x| x.stage == Some(stage))
            .map(|x| x.pid)
    })
}

pub fn saved_pids(w: &World) -> Vec<Pid> {
    w.ext::<Shared>()
        .map(|sh| sh.feed.borrow().workspaces.iter().map(|x| x.pid).collect())
        .unwrap_or_default()
}

pub fn show_stage(w: &World, stage: u8) {
    let pid = w.ext::<Shared>().and_then(|sh| {
        sh.feed
            .borrow()
            .workspaces
            .iter()
            .find(|x| x.stage == Some(stage))
            .map(|x| x.pid)
    });
    if let Some(pid) = pid {
        show(w, pid);
    }
}

pub fn show(w: &World, pid: Pid) {
    let Some(sh) = w.ext::<Shared>() else { return };
    let held = sh
        .feed
        .borrow()
        .workspaces
        .iter()
        .any(|x| x.pid == pid && x.trashed.is_none() && x.stage.is_some());
    if held {
        sh.adder.show(pid, None, Some(w.location.output));
    }
}

pub type Created = Box<dyn FnOnce(&mut World, Option<u8>) + Send>;

pub fn create(w: &mut World, name: &str, then: Created) -> Option<Pid> {
    create_scoped(w, name, false, false, then)
}

fn create_scoped(w: &mut World, name: &str, temporary: bool, square: bool, then: Created) -> Option<Pid> {
    let sh = w.ext::<Shared>()?;
    let made = if temporary {
        temporary::named(&mut sh.feed.borrow_mut(), name)
    } else {
        sh.feed.borrow_mut().create(name)
    };
    let Some((pid, ops)) = made else {
        w.notices.push(Arc::from(format!(
            "At most {} workspaces can be kept.",
            crate::spaces::MAX_PLACED
        )));
        return None;
    };
    let mut ops = ops;
    if square {
        ops.push(space::square_clock(pid));
    }
    place_created(w, &sh.adder, ops, then);
    set_workspaces(w, &sh);
    Some(pid)
}

pub fn set_physics(w: &mut World, pid: Pid, on: bool) {
    let Some(sh) = w.ext::<Shared>() else { return };
    if sh.feed.borrow().config_files.is_some() {
        config::request(w, &sh, pid, config::Change::Physics(on));
    }
}

pub fn discard(w: &mut World, pid: Pid) {
    let Some(sh) = w.ext::<Shared>() else { return };
    let ops = sh.feed.borrow_mut().discard(pid);
    if let Some(ops) = ops {
        sh.adder.save(ops);
        sh.adder.order(sh.feed.borrow().order());
        set_workspaces(w, &sh);
    }
}

pub fn mark_spatial(w: &mut World, ws: u8, spatial: bool) {
    let Some(sh) = w.ext::<Shared>() else { return };
    let m = sh.components.model();
    let mut map = w.peek(m.spatial).unwrap_or_default();
    if spatial {
        map.insert(ws, true);
    } else {
        map.remove(&ws);
    }
    w.set(m.spatial, map);
}

pub fn set_commands(w: &mut World) {
    let Some(sh) = w.ext::<Shared>() else { return };
    let rows = {
        let f = sh.feed.borrow();
        crate::commands::rows(&f.table, &f.bindings, &f.undo_shown, f.logout.is_some())
    };
    w.set(sh.components.model().commands, rows);
}

fn follow_undo_names(w: &mut World, sh: &Shared) {
    let now = {
        let f = sh.feed.borrow();
        let Some(labels) = &f.undo else { return };
        let now = labels.get();
        if now == f.undo_shown {
            return;
        }
        now
    };
    sh.feed.borrow_mut().undo_shown = now;
    set_commands(w);
}

fn place_created(w: &mut World, adder: &Adder, ops: Vec<SceneOp>, then: Created) {
    let Some(load) = Feed::load_of(&ops) else {
        return;
    };
    let (pid, a) = (load.pid, adder.clone());
    adder.create(
        load,
        ops,
        w.poster(),
        Box::new(move |w: &mut World, p: Option<crate::spaces::Placed>| {
            let stage = p.as_ref().map(|p| p.stage);
            match p {
                Some(p) => {
                    placed(w, p);
                    if let Some(sh) = w.ext::<Shared>() {
                        a.order(sh.feed.borrow().order());
                        set_workspaces(w, &sh);
                    }
                }
                None => {
                    if let Some(sh) = w.ext::<Shared>() {
                        sh.feed.borrow_mut().workspaces.retain(|w| w.pid != pid);
                        set_workspaces(w, &sh);
                    }
                    w.notices.push(Arc::from(format!(
                        "At most {} workspaces can be kept.",
                        crate::spaces::MAX_PLACED
                    )));
                }
            }
            then(w, stage);
        }),
    );
}

pub(crate) fn canvas_changed(
    w: &mut World,
    updates: Vec<Saved>,
    created: Vec<crate::spaces::Placed>,
) {
    let Some(sh) = w.ext::<Shared>() else { return };
    {
        let mut feed = sh.feed.borrow_mut();
        for update in &updates {
            if let Some(current) = feed
                .workspaces
                .iter_mut()
                .find(|entry| entry.pid == update.pid)
            {
                current.name.clone_from(&update.name);
                current.space = space::preserve_view(w, update.pid, update.space.clone());
                current.earth_pin.clone_from(&update.earth_pin);
                current.terrain.clone_from(&update.terrain);
                current.preview.clone_from(&update.preview);
                current.order = update.order;
                current.trashed = if current.temporary && update.trashed.is_some() {
                    Some(DISCARDED)
                } else {
                    update.trashed
                };
            } else {
                feed.workspaces.push(update.clone());
            }
        }
    }
    for update in updates {
        space::preview_changed(w, &sh, update.pid);
        config::apply(w,&sh,update.pid,update.config);
    }
    for space in created {
        placed(w, space);
    }
    sh.adder.order(sh.feed.borrow().order());
    set_workspaces(w, &sh);
}

fn set_workspaces(w: &mut World, sh: &Shared) {
    space::sync(w, sh);
    let m = sh.components.model();
    let f = sh.feed.borrow();
    w.set(m.workspaces, f.rows());
    w.set(m.workspace_names, f.names());
    w.set(m.trash, f.trash(now_ms()));
    w.set(m.settings, f.settings.clone());
}

fn activate(w: &mut World, sh: &Shared, ws: u8, adder: &Adder) {
    crate::boards::shown(w, ws);
    let left = sh.feed.borrow_mut().show(ws);
    if let Some(left) = left {
        crate::lynx::switched(w);
        crate::canvas_host::desk::switched(w);
        adder.save_camera(left);
        if let Some(files) = &sh.feed.borrow().config_files {
            files.switched();
        }
        let load = sh
            .feed
            .borrow()
            .shown()
            .filter(|s| !s.config_requested)
            .map(|s| s.pid);
        if sh.feed.borrow().config_files.is_some()
            && let Some(pid) = load
        {
            config::request(w, sh, pid, config::Change::Reload);
        }
        set_workspaces(w, sh);
    }
}

fn set_overview(w: &mut World, held: Vec<crate::overview::Held>) {
    use lince_workspace::overview::{OverviewItem, OverviewSpace, PREVIEW_H, item_name};
    let Some(sh) = w.ext::<Shared>() else { return };
    let focus = w.focus.map(|(item, _)| item);
    let (mut items, mut spaces) = (Vec::new(), Vec::new());
    {
        let f = sh.feed.borrow();
        for h in held {
            let Some(row) = f
                .workspaces
                .iter()
                .position(|x| x.stage == Some(h.stage) && x.trashed.is_none())
            else {
                continue;
            };
            let boxes: Vec<[f64; 4]> = h.boxes.iter().map(|(_, b)| *b).collect();
            let held_titles = crate::spaces::pending_titles(w, h.stage);
            for ((item, _), rect) in h
                .boxes
                .iter()
                .zip(crate::overview::fit(&boxes, f64::from(PREVIEW_H)))
            {
                let title = w
                    .items
                    .get(item)
                    .map(|i| &*i.title)
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| held_titles.get(item).map(String::as_str));
                let name = item_name(title.unwrap_or_default());
                items.push((
                    row as u32,
                    OverviewItem {
                        item: *item,
                        name,
                        rect,
                        focused: focus == Some(*item),
                    },
                ));
            }
            spaces.push(OverviewSpace {
                workspace: row as u32,
                stage: h.stage,
                content: h.content,
                boxes: h.boxes,
            });
        }
    }
    let m = sh.components.model();
    w.set(m.overview_spaces, spaces);
    w.set(m.overview_items, items);
}

pub fn names_of(w: &World, stages: &[u8]) -> Vec<String> {
    let Some(sh) = w.ext::<Shared>() else {
        return Vec::new();
    };
    let f = sh.feed.borrow();
    stages
        .iter()
        .filter_map(|s| {
            f.workspaces
                .iter()
                .find(|x| x.stage == Some(*s))
                .map(|x| x.name.to_string())
        })
        .collect()
}

pub fn before(w: &mut World, ws: u8) -> Option<(u8, Arc<str>)> {
    let sh = w.ext::<Shared>()?;
    let rows = sh.components.model().workspaces;
    w.with(rows, |_| ());
    let f = sh.feed.try_borrow().ok()?;
    let rows = f.ordered();
    let at = rows.iter().position(|(_, x)| x.stage == Some(ws) && x.trashed.is_none())?;
    let (_, below) = rows[..at].iter().rev().find(|(_, x)| x.trashed.is_none())?;
    Some((below.stage?, below.name.clone()))
}

pub fn named(w: &World) -> Vec<(Pid, Arc<str>)> {
    w.ext::<Shared>()
        .map(|sh| {
            sh.feed
                .borrow()
                .ordered()
                .into_iter()
                .filter(|(_, x)| x.trashed.is_none())
                .map(|(_, x)| (x.pid, x.name.clone()))
                .collect()
        })
        .unwrap_or_default()
}

pub fn refresh_overview(w: &mut World, held: Vec<crate::overview::Held>) {
    set_overview(w, held);
}

fn show_on_output(w: &mut World, sh: &Shared, output: u8, stage: u8) {
    crate::spaces::declare_pending(w, stage);
    if let Some(op) = sh.feed.borrow_mut().output_shown(usize::from(output), stage) {
        sh.adder.record(vec![op]);
    }
}

fn placed(w: &mut World, placed: crate::spaces::Placed) {
    let Some(sh) = w.ext::<Shared>() else { return };
    sh.feed
        .borrow_mut()
        .placed(placed.pid, placed.stage, placed.items());
    if sh.feed.borrow().config_files.is_some() {
        config::request(w, &sh, placed.pid, config::Change::Reload);
    }
    let (stage, spatial) = (placed.stage, placed.world.is_some());
    crate::spaces::hold(w, placed);
    if spatial {
        mark_spatial(w, stage, true);
    }
    let outputs: Vec<_> = sh
        .shown_by_output
        .borrow()
        .iter()
        .filter_map(|(&output, &shown)| (shown == stage).then_some(output))
        .collect();
    for output in outputs {
        show_on_output(w, &sh, output, stage);
    }
    if w.location.workspace == stage {
        w.invalidate_crossings();
        activate(w, &sh, stage, &sh.adder);
    }
}

pub type Run = Rc<dyn Fn(&mut World, Op, Option<Location>)>;

pub fn install(
    w: &mut World,
    components: &Workspace,
    feed: Feed,
    adder: Adder,
) -> Run {
    let m = components.model();
    if let Some(ws) = feed.shown().and_then(|s| s.stage) {
        w.location.workspace = ws;
    }
    w.set(m.workspaces, feed.rows());
    w.set(m.workspace_names, feed.names());
    w.set(m.trash, feed.trash(now_ms()));
    w.set(m.settings, feed.settings.clone());
    w.set(m.command_table, feed.table.clone());
    w.set(m.licences, crate::licences::list());
    w.set(m.bindings, feed.bindings.clone());
    w.set(m.last_folders, feed.folders.map());
    if let Some(e) = &feed.bindings_error {
        w.notices.push(e.clone());
    }
    let shared = Rc::new(Shared {
        feed: RefCell::new(feed),
        shown_by_output: RefCell::default(),
        components: components.clone(),
        adder: adder.clone(),
    });
    w.set_ext(shared.clone());
    space::install(w, &shared);
    w.set_crossing_scope(|w| active(w).is_none_or(|pid| temporary::is(w, pid)));
    config::install(w);
    interface::install(w, &shared);
    layout_panel::install(w, &adder);
    crate::elements::toolbar_commands(w, components, &adder);
    crate::containers::install(w, Some(adder.clone()));
    let initial: Vec<_> = shared
        .feed
        .borrow()
        .workspaces
        .iter()
        .filter(|space| space.stage.is_some() && space.trashed.is_none())
        .map(|space| space.pid)
        .collect();
    if shared.feed.borrow().config_files.is_some() {
        for pid in initial {
            config::request(w, &shared, pid, config::Change::Reload);
        }
    }
    set_commands(w);
    if shared.feed.borrow().undo.is_some() {
        let names = shared.clone();
        w.on_turn_end(Rc::new(move |w: &mut World| follow_undo_names(w, &names)));
    }
    let (sh, a) = (shared.clone(), adder.clone());
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match *ev {
        ShellEvent::WorkspaceShown { output, workspace } => {
            sh.shown_by_output.borrow_mut().insert(output, workspace);
            show_on_output(w, &sh, output, workspace);
        }
        ShellEvent::WorkspaceActive { workspace, .. } => {
            w.invalidate_crossings();
            activate(w, &sh, workspace, &a);
        }
        ShellEvent::CanvasView {
            workspace, tiled, ..
        } => {
            let mut feed = sh.feed.borrow_mut();
            let active = feed.active;
            if let Some(space) = feed
                .workspaces
                .iter_mut()
                .find(|s| s.stage == Some(workspace))
            {
                space.tiling = tiled;
                if space.pid == active && feed.settings.tiling != tiled {
                    feed.settings.tiling = tiled;
                    w.set(sh.components.model().settings, feed.settings.clone());
                }
            }
        }
        _ => {}
    }));
    let a = adder.clone();
    w.on_command(
        lince_wire::screen::command::OPEN_OVERVIEW,
        Rc::new(move |w: &mut World, _item, _seq| {
            a.held(w.poster(), Box::new(set_overview));
        }),
    );
    let a = adder.clone();
    let (root, opened) = (
        w.rt.root(),
        w.rt.event_name(lince_workspace::overview::OPEN_EVENT),
    );
    w.within(root, |w| {
        w.listen(opened, move |w, _| {
            a.held(w.poster(), Box::new(set_overview));
        });
    });
    let own: Vec<(u32, Arc<str>)> = {
        let f = shared.feed.borrow();
        let session = f.logout.is_some();
        f.table
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                crate::commands::program_command(i, &c.id, c.scope, session)
                    .map(|id| (id, Arc::from(crate::commands::path_of(&c.id))))
            })
            .collect()
    };
    let carry_out: Run = Rc::new(move |w: &mut World, op: Op, origin| match op {
        Op::RunCommand(path) => {
            let view = crate::commands::id_of(&path).and_then(|id| match id {
                "view.spatial" => Some(true),
                "view.flat" => Some(false),
                _ => None,
            });
            if let Some(spatial) = view {
                let shown = shared
                    .feed
                    .borrow()
                    .workspaces
                    .iter()
                    .find(|x| x.pid == shared.feed.borrow().active)
                    .and_then(|x| x.stage);
                if let Some(ws) = shown {
                    set_spatial(w, &shared, &adder, ws, spatial);
                }
                return;
            }
            run_command(w, &shared.components, &path);
        }
        Op::Set(Setting::Tiling(on)) => {
            if shared.feed.borrow().settings.tiling != on {
                w.stage_command(lince_wire::screen::command::TOGGLE_TILING);
            }
        }
        Op::SurfaceEffect(item) => crate::spaces::components::surface::open(w, item),
        Op::EditComponent(item) => lince_workspace::component::open(w, item),
        Op::SaveBindings(b) => save_bindings(w, &shared, b, adder.clone()),
        Op::MoveWorkspace { id, target } => {
            move_workspace(w, &shared, WorkspaceMove::Onto { id, target });
        }
        Op::SwitchWorkspace(id) | Op::OpenWorkspace { workspace: id, .. } => {
            let item = if let Op::OpenWorkspace { item, .. } = op {
                item
            } else {
                None
            };
            let pid = shared
                .feed
                .borrow()
                .workspaces
                .get(id as usize)
                .filter(|w| w.trashed.is_none() && w.stage.is_some())
                .map(|w| w.pid);
            if let Some(pid) = pid {
                adder.show(pid, item, origin.map(|l| l.output));
            }
        }
        Op::CreateWorkspace | Op::RenameWorkspace { .. }
            if shared.feed.borrow().config_files.is_some()
                && !crate::lesson::temporary_workspace(w, shared.feed.borrow().active) =>
        {
            lifecycle::submit(w, &op);
        }
        Op::SaveWorkspaceNow => {
            if let Some(files)=&shared.feed.borrow().config_files {files.save();}
            let pid = shared.feed.borrow().active;
            config::request(w, &shared, pid, config::Change::Reload);
        }
        Op::Set(Setting::Physics(enabled)) if shared.feed.borrow().config_files.is_some() => {
            let pid = shared.feed.borrow().active;
            config::request(w, &shared, pid, config::Change::Physics(enabled));
        }
        Op::Tutorial(t) => crate::lesson::tutorial(w, t),
        Op::FolderChosen { requester, folder } => {
            let mut f = shared.feed.borrow_mut();
            if f.folders.chosen(requester, folder)
                && let Some(writer) = &f.folders_writer
            {
                writer.save(f.folders.clone());
            }
        }
        Op::SetSpatial {
            workspace: ws,
            spatial,
        } => set_spatial(w, &shared, &adder, ws, spatial),
        op => {
            if let Op::TrashWorkspace(id) = &op {
                let space = shared.feed.borrow().workspaces.get(*id as usize).map(|s| s.pid);
                if space.is_some_and(|pid| !temporary::closing(w, pid)) {
                    return;
                }
            }
            let (active, neighbour) = {
                let f = shared.feed.borrow();
                match op {
                    Op::TrashWorkspace(id) => (
                        f.workspaces
                            .get(id as usize)
                            .is_some_and(|w| w.pid == f.active),
                        f.neighbour(id),
                    ),
                    _ => (false, None),
                }
            };
            let ops = shared.feed.borrow_mut().carry_out(&op, now_ms());
            let Some(ops) = ops else {
                if matches!(op, Op::CreateWorkspace) {
                    w.notices.push(Arc::from(format!(
                        "At most {} workspaces can be kept.",
                        crate::spaces::MAX_PLACED
                    )));
                }
                return;
            };
            match op {
                Op::Set(Setting::AlwaysControls(b)) => {
                    let items = shared.feed.borrow().items();
                    let bell = shared
                        .feed
                        .borrow()
                        .shown()
                        .and_then(|s| s.stage)
                        .and_then(|s| crate::boards::bell_of(w, s));
                    for shown in [items.toolbar, bell].into_iter().flatten() {
                        match (b, items.corner) {
                            (false, Some(corner)) => w.reveal(shown, corner, REVEAL_MS),
                            _ => w.set_visible(shown, lince_wire::screen::Visible::Always),
                        }
                    }
                    adder.save(ops);
                }
                Op::CreateWorkspace => {
                    let Some(load) = Feed::load_of(&ops) else {
                        return;
                    };
                    let (pid, a) = (load.pid, adder.clone());
                    place_created(
                        w,
                        &adder,
                        ops,
                        Box::new(move |w: &mut World, stage: Option<u8>| {
                            if stage.is_some() {
                                w.report_operation(0, "create a workspace");
                                a.show(pid, None, origin.map(|l| l.output));
                            }
                        }),
                    );
                }
                Op::TrashWorkspace(id) => {
                    adder.save(ops);
                    if let Some(next) = neighbour.filter(|_| active) {
                        adder.show(next, None, origin.map(|l| l.output));
                    }
                    adder.order(shared.feed.borrow().order());
                    let pid = shared
                        .feed
                        .borrow()
                        .workspaces
                        .get(id as usize)
                        .map(|w| w.pid);
                    if let Some(pid) = pid {
                        crate::lesson::trashed(w, pid);
                    }
                }
                Op::RestoreWorkspace(id) => {
                    adder.save(ops);
                    let (pid, held, order) = {
                        let f = shared.feed.borrow();
                        let back = f.workspaces.get(id as usize);
                        (
                            back.map(|b| b.pid),
                            back.is_some_and(|b| b.stage.is_none()),
                            f.order(),
                        )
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
                                        if let Some(sh) = w.ext::<Shared>() {
                                            set_workspaces(w, &sh);
                                        }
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
    });
    for (command, path) in own {
        let run = carry_out.clone();
        w.on_command(
            command,
            Rc::new(move |w: &mut World, _item, _seq| run(w, Op::RunCommand(path.clone()), None)),
        );
    }
    carry_out
}

fn set_spatial(w: &mut World, shared: &Shared, adder: &Adder, ws: u8, spatial: bool) {
    let pid = shared
        .feed
        .borrow()
        .workspaces
        .iter()
        .find(|x| x.stage == Some(ws) && x.trashed.is_none())
        .map(|x| x.pid);
    if let Some(pid) = pid {
        adder.spatial(
            pid,
            spatial,
            Some((
                w.poster(),
                Box::new(move |w: &mut World, changed: bool| {
                    if changed {
                        mark_spatial(w, ws, spatial);
                        w.report_operation(
                            0,
                            if spatial {
                                "switch to the spatial view"
                            } else {
                                "return to the flat view"
                            },
                        );
                    }
                }),
            )),
        );
    }
}

fn move_workspace(w: &mut World, sh: &Shared, movement: WorkspaceMove) {
    let result = sh
        .feed
        .borrow_mut()
        .move_workspace(movement, |ops| sh.adder.save(ops));
    match result {
        Ok(true) => {
            sh.adder.order(sh.feed.borrow().order());
            set_workspaces(w, sh);
        }
        Ok(false) => {}
        Err(why) => w.notices.push(Arc::from(why)),
    }
}

fn run_command(w: &mut World, components: &Workspace, path: &str) {
    if let Some(key) = path.strip_prefix("/park/") {
        return crate::desktop::park_commands::run(w, key);
    }
    let Some(id) = crate::commands::id_of(path) else {
        return;
    };
    if let Some(cmd) = crate::commands::stage_command(id) {
        w.stage_command(cmd);
        return;
    }
    match id {
        "workspace.move-earlier" | "workspace.move-later" => {
            let Some(sh) = w.ext::<Shared>() else { return };
            let movement = if id == "workspace.move-earlier" {
                WorkspaceMove::Earlier
            } else {
                WorkspaceMove::Later
            };
            move_workspace(w, &sh, movement);
        }
        "edit.toggle" | "edit.toggle-native" => {
            let on = components.edit_mode(w);
            w.set_edit_mode(!on);
        }
        "session.logout" => {
            if let Some(sh) = w.ext::<Shared>()
                && let Some(logout) = &sh.feed.borrow().logout
            {
                crate::ide::request_exit(w, logout.clone());
            }
        }
        "item.save-castle" => lince_components::castles::selection::from_keyboard(w),
        "item.behavior" => {
            if let Err(reason) = lince_workspace::item::controls::open_behavior(w) {
                w.notices.push(reason.into());
            }
        }
        "window.properties" => {
            if !crate::records::window_properties(w) {
                let m = components.model();
                lince_workspace::refused::show(
                    w,
                    &components.refused_state(),
                    &m,
                    Arc::from(
                        "Select a program's window, or an item that shows a Record, first: its Record opens in a view.",
                    ),
                );
            }
        }
        "effect.edit" => {
            let m = components.model();
            let selected = w.peek(m.selection).unwrap_or_default();
            match selected
                .iter()
                .find_map(|item| w.items.get(item).and_then(|it| it.record))
            {
                Some(record) => crate::effect_editor::add(w, record),
                None => lince_workspace::refused::show(
                    w,
                    &components.refused_state(),
                    &m,
                    Arc::from("Select a Record's card first: its effect opens in an editor."),
                ),
            }
        }
        crate::opening::REAPPLY => {
            if !crate::opening::reapply(w) {
                w.notices.push(Arc::from(crate::desktop::NO_COMPOSITOR));
            }
        }
        id if crate::desktop_settings::magnification_command(w, id) => {}
        id if crate::desktop::run(w, id) => {}
        _ => {}
    }
}

fn save_bindings(w: &mut World, shared: &Shared, b: Bindings, adder: Adder) {
    let (table, path, before, session) = {
        let f = shared.feed.borrow();
        (
            f.table.clone(),
            f.bindings_path.clone(),
            f.bindings.clone(),
            f.logout.is_some(),
        )
    };
    let poster = w.poster();
    let spawned = std::thread::Builder::new()
        .name("bindings-save".into())
        .spawn(move || {
            let written = crate::commands::write(&table, &path, &b);
            if written.is_ok() {
                let (old, new) = (
                    crate::commands::stage_bindings(&table, &before, session),
                    crate::commands::stage_bindings(&table, &b, session),
                );
                adder.bind(crate::commands::rebind(&old, &new));
            }
            poster.post(move |w: &mut World| {
                let Some(sh) = w.ext::<Shared>() else { return };
                match written {
                    Ok(()) => {
                        let m = sh.components.model();
                        sh.feed.borrow_mut().bindings = b.clone();
                        set_commands(w);
                        w.set(m.bindings, b);
                    }
                    Err(e) => w
                        .notices
                        .push(Arc::from(format!("The shortcuts could not be saved: {e}"))),
                }
            });
        });
    if spawned.is_err() {
        w.notices
            .push(Arc::from("The shortcuts could not be saved."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> (Scene, Pid, Pid) {
        let mut s = Scene::new();
        let (a, b) = (Pid::generate(), Pid::generate());
        for (pid, name, order) in [(a, "Graph", 0), (b, "Daily", 1)] {
            s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: SavedWorkspace::new(pid, name, order),
                settings: Vec::new(),
            })))
            .expect("a workspace");
        }
        for op in crate::elements::seed(&s, a).expect("seeded") {
            s.apply(&op).expect("the defaults");
        }
        (s, a, b)
    }

    fn feed(s: &Scene, active: Pid) -> Feed {
        Feed::from_scene(
            s,
            active,
            crate::commands::table(),
            PathBuf::from("/nonexistent/interface.lingua"),
        )
    }

    #[test]
    fn a_workspace_row_click_keeps_its_panel_output_until_dispatch() {
        use lince_content::harness::{StageDouble, headless_content};
        use lince_content::rows::Role;
        use lince_stage::harness::{NullStageConfig, spawn_null};
        use lince_stage::stage::PointerCtl;
        use lince_stage::surfaces::StageExtension;
        use lince_wire::{Lod, UiEvent, button};

        let fonts = lince_stage::text::font::ui_font_db().unwrap();
        let mut cfg = NullStageConfig {
            fonts: Some(fonts.clone()),
            ..Default::default()
        };
        let mut external = cfg.outputs[0].clone();
        external.name = "External".into();
        cfg.outputs.push(external);
        let (ends, mut events, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(cfg, ends, move |s| {
            let (mut scene, graph, daily) = scene();
            let notes = Pid::generate();
            scene
                .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                    workspace: SavedWorkspace::new(notes, "Notes", 2),
                    settings: Vec::new(),
                })))
                .unwrap();
            let (a, b, c) = (s.add_workspace(), s.add_workspace(), s.add_workspace());
            s.add_view(0, a);
            s.add_view(1, b);
            let (mut ext, adder) = crate::adding::Ext::new(None, a, graph, None).unwrap();
            let mut f = feed(&scene, graph);
            for (pid, ws) in [(graph, a), (daily, b), (notes, c)] {
                f.placed(pid, ws, Items::default());
                ext.spaces_mut().placed(pid, ws, Default::default());
            }
            let (content, block) = headless_content(fonts).unwrap();
            let mut d = StageDouble::new(content, block, [1280., 900.]);
            let ui = Workspace::install(d.w(), Default::default());
            ui.declare(d.w(), 1, lince_workspace::Kind::EditPanel, "Edit panel", b);
            let rest = install(d.w(), &ui, f, adder);
            crate::elements::carry_out(d.w(), &ui, Rc::new(|_: &[ItemId]| {}), Some(rest));
            d.place(1, [0., 0.], [420., 840.], Lod::Live);
            ui.set_edit_mode(d.w(), true);
            d.w().build_item(1);
            d.pump();
            d.attach();
            d.click(Role::Button, "Workspaces").unwrap();
            assert!(d.find(Role::Label, "Daily").is_some());
            d.click(Role::Button, "Rename Daily").unwrap();
            let name = d.find(Role::TextInput, "Workspace name").unwrap();
            assert_eq!(&*d.w().field_value(name).unwrap().0, "Daily");
            assert!(d.find(Role::Button, "Graph").is_some());

            let mut click_output = |output, d: &mut StageDouble| {
                let button = button::LEFT;
                s.pointer(output, [60., 70.], PointerCtl::Press { button }, 1);
                s.pointer(output, [60., 70.], PointerCtl::Release { button }, 2);
                while let Some(event) = events.ui_rx.recv() {
                    if matches!(event, UiEvent::WorkspaceActive { .. }) {
                        d.send(event);
                    }
                }
                d.pump();
                assert_eq!(usize::from(d.w().location.output), output);
            };
            click_output(1, &mut d);
            d.click(Role::Button, "Notes").unwrap();
            click_output(0, &mut d);
            ext.dispatch(s, lince_wire::now_ns());
            assert_eq!(s.shown_workspace(0), Some(a));
            assert_eq!(s.shown_workspace(1), Some(c));
            assert_eq!(s.active_output(), 0);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn workspace_order_skips_blocked_moves_and_reports_failed_saves() {
        let (s, a, b) = scene();
        let mut f = feed(&s, a);
        let no_save = |_| panic!("blocked move attempted a save");
        assert_eq!(f.move_workspace(WorkspaceMove::Earlier, no_save), Ok(false));
        f.workspaces[1].temporary = true;
        assert_eq!(f.move_workspace(WorkspaceMove::Later, no_save), Ok(false));
        f.workspaces[1].temporary = false;
        f.active = Pid::NIL;
        assert_eq!(f.move_workspace(WorkspaceMove::Later, no_save), Ok(false));
        f.active = a;
        assert_eq!(
            f.move_workspace(WorkspaceMove::Later, |_| false),
            Err("The new workspace order could not be saved.")
        );
        assert_eq!(f.order(), [a, b]);
        assert_eq!(f.move_workspace(WorkspaceMove::Later, |_| true), Ok(true));
        assert_eq!(f.order(), [b, a]);
    }

    #[test]
    fn a_drop_reorders_live_workspaces_without_switching_or_changing_their_ids() {
        let (mut s, a, b) = scene();
        let mut f = feed(&s, a);
        let (c, notes) = f.create("Notes").unwrap();
        let (d, lab) = f.create("Lab").unwrap();
        let trash = f.carry_out(&Op::TrashWorkspace(1), DAY_MS).unwrap();
        for op in notes.into_iter().chain(lab).chain(trash) {
            s.apply(&op).unwrap();
        }
        let drop = |id, target| WorkspaceMove::Onto { id, target };
        for movement in [drop(1, 2), drop(0, 1), drop(2, 2), drop(99, 0)] {
            assert_eq!(
                f.move_workspace(movement, |_| panic!("invalid drop")),
                Ok(false)
            );
        }
        let mut save = |ops: Vec<SceneOp>| {
            for op in ops {
                s.apply(&op).unwrap();
            }
            true
        };
        assert_eq!(f.move_workspace(drop(3, 0), &mut save), Ok(true));
        assert_eq!(f.order(), [d, a, c]);
        assert_eq!(f.active, a);
        assert_eq!(f.workspaces[1].order, 1);
        assert_eq!(f.rows().iter().map(|r| r.id).collect::<Vec<_>>(), [3, 0, 2]);
        assert_eq!(f.move_workspace(drop(3, 2), &mut save), Ok(true));
        assert_eq!(f.order(), [a, c, d]);
        assert_eq!(f.move_workspace(drop(2, 0), save), Ok(true));
        assert_eq!(feed(&s, a).order(), [c, a, d]);
        assert_eq!(s.workspaces[&b].order, 1);
        s.check().unwrap();
    }

    #[test]
    fn placed_workspaces_are_named_by_their_stage_workspace() {
        use std::collections::HashMap;
        let (s, a, _b) = scene();
        let mut f = feed(&s, a);
        f.workspaces[0].stage = Some(0);
        f.workspaces[1].stage = None;
        assert_eq!(
            f.names::<HashMap<u8, Arc<str>>>(),
            HashMap::from([(0, Arc::from("Graph"))])
        );
        f.workspaces[1].stage = Some(3);
        assert_eq!(
            f.names::<HashMap<u8, Arc<str>>>(),
            HashMap::from([(0, Arc::from("Graph")), (3, Arc::from("Daily"))])
        );
        f.workspaces[1].trashed = Some(1);
        assert_eq!(
            f.names::<HashMap<u8, Arc<str>>>().len(),
            1,
            "a trashed workspace is not named"
        );
    }

    #[test]
    fn workspaces_are_renamed_created_trashed_and_restored_as_scene_operations() {
        let (mut s, a, b) = scene();
        let mut f = feed(&s, a);
        let names = |f: &Feed| {
            f.rows()
                .iter()
                .map(|r| (r.id, r.name.to_string(), r.number, r.active))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&f),
            [
                (0, "Graph".into(), Some(1), true),
                (1, "Daily".into(), Some(2), false)
            ]
        );
        let apply = |ops: Option<Vec<SceneOp>>, s: &mut Scene| {
            for op in ops.expect("carried out") {
                s.apply(&op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
            }
        };
        apply(
            f.carry_out(
                &Op::RenameWorkspace {
                    id: 1,
                    name: "  Days  ".into(),
                },
                0,
            ),
            &mut s,
        );
        assert_eq!(s.workspaces[&b].name.as_ref(), "Days");
        assert!(
            f.carry_out(
                &Op::RenameWorkspace {
                    id: 1,
                    name: "   ".into()
                },
                0
            )
            .is_none(),
            "an empty name is refused"
        );
        apply(f.carry_out(&Op::CreateWorkspace, 0), &mut s);
        assert_eq!(names(&f)[2].1, "Workspace 1");
        let created = f.workspaces[2].pid;
        assert!(
            s.settings
                .contains_key(&(created, Text::from(crate::elements::SEEDED))),
            "created with its default elements"
        );
        assert!(f.workspaces[2].corner.is_some() && f.workspaces[2].toolbar.is_some());
        assert_eq!(f.neighbour(0), Some(b), "the next one");
        assert_eq!(f.neighbour(2), Some(b), "else the one before");
        let mut g = f.clone();
        assert!(
            g.carry_out(&Op::TrashWorkspace(0), 0).is_some(),
            "the shown workspace may go"
        );
        assert!(g.carry_out(&Op::TrashWorkspace(1), 0).is_some());
        assert!(
            g.carry_out(&Op::TrashWorkspace(2), 0).is_none(),
            "the last one stays"
        );
        assert_eq!(g.order(), [created]);
        let t0 = 1_000 * DAY_MS;
        apply(f.carry_out(&Op::TrashWorkspace(1), t0), &mut s);
        assert_eq!(
            s.settings.get(&(b, Text::from(TRASHED))),
            Some(&Value::Int(t0))
        );
        assert_eq!(
            names(&f).iter().map(|r| r.1.as_str()).collect::<Vec<_>>(),
            ["Graph", "Workspace 1"],
            "out of the list"
        );
        assert_eq!(names(&f)[1].2, Some(2), "numbered without the trashed one");
        let trash = f.trash(t0 + DAY_MS / 2);
        assert_eq!(
            (trash.len(), trash[0].id, trash[0].days_left),
            (1, 1, 10),
            "the default retention, rounded up"
        );
        assert_eq!(f.trash(t0 + 11 * DAY_MS)[0].days_left, 0);
        apply(f.carry_out(&Op::RestoreWorkspace(1), t0), &mut s);
        assert_eq!(s.settings.get(&(b, Text::from(TRASHED))), None);
        assert_eq!(names(&f).len(), 3);
        let again = feed(&s, a);
        assert_eq!(again.workspaces, f.workspaces);
        s.check().expect("consistent");
    }

    #[test]
    fn settings_are_saved_and_read_back() {
        let (mut s, a, _) = scene();
        let mut f = feed(&s, a);
        assert!(
            !f.settings.always_controls,
            "the toolbar is revealed by the corner mark by default"
        );
        let set = |f: &mut Feed, s: &mut Scene, v: Setting| {
            for op in f.carry_out(&Op::Set(v), 0).expect("saved") {
                s.apply(&op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
            }
        };
        set(&mut f, &mut s, Setting::AlwaysControls(true));
        set(&mut f, &mut s, Setting::Physics(true));
        set(&mut f, &mut s, Setting::Inspect(Inspect::Hover, true));
        set(&mut f, &mut s, Setting::ShadowRadius(4.0));
        set(&mut f, &mut s, Setting::FadeMs(120));
        set(&mut f, &mut s, Setting::ConfirmItems(false));
        set(&mut f, &mut s, Setting::RetentionDays(30));
        assert!(
            f.carry_out(&Op::Set(Setting::RetentionDays(0)), 0)
                .is_none()
        );
        assert!(
            f.carry_out(&Op::Set(Setting::BlurRadius(f32::NAN)), 0)
                .is_none()
        );
        let back = feed(&s, a).settings;
        assert_eq!(back, f.settings);
        assert!(back.always_controls && back.physics && back.inspect[1] && !back.confirm_items);
        assert_eq!(
            (back.shadow_radius, back.fade_ms, back.retention_days),
            (4.0, 120, 30)
        );
        set(&mut f, &mut s, Setting::AlwaysControls(false));
        let bar = crate::elements::saved(&s, a)
            .into_iter()
            .find(|e| e.kind == lince_workspace::Kind::Toolbar)
            .expect("the toolbar");
        assert!(
            matches!(bar.visibility, Visibility::Reveal { trigger, .. } if Some(trigger) == f.workspaces[0].corner)
        );
        s.check().expect("consistent");
    }

    #[test]
    fn a_private_copy_can_be_shown_before_its_panels_arrive() {
        use lince_wire::UiEvent;
        let fonts = lince_stage::text::font::ui_font_db().unwrap();
        for switch_back in [false, true] {
            let (scene, graph, desk) = scene();
            let (mut c, _block) = lince_content::harness::headless_content(fonts.clone()).unwrap();
            let (_ext, adder) = crate::adding::Ext::new(None, 0, graph, None).unwrap();
            let ui = Workspace::install(&mut c.w, Default::default());
            let mut f = feed(&scene, graph);
            let copy = f.workspaces.pop().unwrap();
            assert_eq!(copy.pid, desk);
            f.outputs.push(OutputRec::default());
            f.placed(graph, 0, Items::default());
            let _ops = install(&mut c.w, &ui, f, adder);
            let show = |c: &mut lince_content::content::Content, workspace| {
                c.handle(UiEvent::WorkspaceShown { output: 0, workspace });
                c.handle(UiEvent::WorkspaceActive { output: 0, workspace });
            };
            show(&mut c, 1);
            if switch_back {
                show(&mut c, 0);
            }
            let loaded = Rc::new(std::cell::Cell::new(false));
            let signal = loaded.clone();
            crate::spaces::later(&mut c.w, 1, Box::new(move |_| signal.set(true)));
            let placed = crate::spaces::Placed {
                pid: desk,
                stage: 1,
                elements: vec![],
                restored: vec![],
                world: None,
            };
            canvas_changed(&mut c.w, vec![copy], vec![placed]);
            let expected = if switch_back { graph } else { desk };
            assert_eq!(active(&c.w), Some(expected));
            let sh = c.w.ext::<Shared>().unwrap();
            assert_eq!(sh.feed.borrow().outputs[0].saved.workspace, Some(expected));
            assert_eq!(loaded.get(), !switch_back);
            if switch_back {
                show(&mut c, 1);
                assert!(loaded.get());
                assert_eq!(active(&c.w), Some(desk));
            }
        }
    }

    #[test]
    fn the_shown_workspace_follows_the_canvas() {
        let (mut s, a, b) = scene();
        s.apply(&SceneOp::SetWorkspace {
            pid: b,
            value: WorkspaceValue::Physics(true),
        })
        .expect("physics");
        s.apply(&SceneOp::SetWorkspace {
            pid: b,
            value: WorkspaceValue::Arrangement(Box::new(lince_scene::Arrangement {
                mode: lince_scene::TileMode::Columns,
                ..Default::default()
            })),
        })
        .expect("tiling");
        let mut f = feed(&s, a);
        assert!(!f.settings.physics && !f.settings.tiling);
        let graph = Items {
            corner: Some(1),
            toolbar: Some(2),
        };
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
        f.carry_out(&Op::Set(Setting::Physics(true)), 0)
            .expect("saved");
        f.show(3);
        f.carry_out(&Op::Set(Setting::Physics(false)), 0)
            .expect("saved");
        f.show(0);
        assert!(f.settings.physics, "Graph's own, set before");
        f.show(3);
        assert!(!f.settings.physics, "Daily's own");
    }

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
        let (mut scene, a, b) = scene();
        for op in crate::elements::seed(&scene, b).expect("seeded") {
            scene.apply(&op).expect("Daily's defaults");
        }
        let daily = Cameras {
            flat: FlatCamera {
                centre: WorldPos::from_units([1000.0, 0.0, 0.0]),
                zoom: 0.5,
                rot: 0.0,
            },
            ..Cameras::default()
        };
        scene
            .apply(&SceneOp::SetWorkspace {
                pid: b,
                value: WorkspaceValue::Cameras(daily),
            })
            .expect("Daily's camera");
        let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
        let (stage_ends, content_ends, _dynamics) = lince_wire::channels().expect("rings");
        let cfg = lince_stage::harness::NullStageConfig {
            fonts: Some(fonts.clone()),
            ..Default::default()
        };
        let (tx, batches) = mpsc::channel();
        let graph_elements = crate::elements::saved(&scene, a);
        let daily_load = Load::of(&scene, b, Pid::NIL);
        let (mut stage, grants, (adder, canvas, graph_placed, daily_placed)) =
            lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
                let canvas = s.add_workspace();
                let v = s.add_view(0, canvas);
                s.set_camera(v, [300.0, -200.0], 1.0);
                s.set_workspace_pid(canvas, a);
                let sink = SharedSink::new(Box::new(ToTest(tx)));
                s.set_batch_sink(Box::new(sink.clone()));
                let graph_placed = crate::elements::place(s, canvas, &graph_elements);
                let daily_placed = crate::spaces::place(s, &daily_load);
                let (mut ext, adder) =
                    Ext::new(None, canvas, a, Some(sink)).expect("the extension");
                ext.spaces_mut().placed(a, canvas, Cameras::default());
                ext.spaces_mut()
                    .placed(b, daily_placed.stage, daily_load.cameras);
                ext.spaces_mut().set_order(s, &[a, b]);
                ((adder, canvas, graph_placed, daily_placed), ext)
            })
            .expect("the null host starts");
        let daily_ws = daily_placed.stage;
        let daily_corner = crate::workspace::Items::of(&daily_placed.elements)
            .corner
            .expect("Daily's corner mark");

        let (go_tx, go_rx) = mpsc::channel::<Box<dyn FnOnce(&mut World) + Send>>();
        let content_adder = adder.clone();
        let content_scene = scene.clone();
        let content = std::thread::spawn(move || {
            let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
            let components = lince_components::Components::install(&mut c.w);
            let ws_elements = crate::elements::declare(&mut c.w, &graph_placed, canvas);
            c.w.set_ext(Rc::new(crate::store::Placing {
                components,
                workspace: ws_elements.clone(),
                adder: Some(content_adder.clone()),
                sands: Default::default(),
            }));
            let mut f = Feed::from_scene(
                &content_scene,
                a,
                crate::commands::table(),
                PathBuf::from("/nonexistent/interface.lingua"),
            );
            f.placed(a, canvas, Items::of(&graph_placed));
            f.placed(b, daily_placed.stage, daily_placed.items());
            crate::spaces::hold(&mut c.w, daily_placed);
            let rest = install(&mut c.w, &ws_elements, f, content_adder);
            crate::elements::carry_out(
                &mut c.w,
                &ws_elements,
                Rc::new(|_: &[ItemId]| {}),
                Some(rest),
            );
            let poster = c.w.poster();
            std::thread::spawn(move || {
                while let Ok(f) = go_rx.recv() {
                    poster.post(f);
                }
            });
            c.run(content_ends, None);
        });
        let ask =
            |f: Box<dyn FnOnce(&mut World) -> (Pid, bool, usize) + Send>| -> (Pid, bool, usize) {
                let (rtx, rrx) = mpsc::channel();
                go_tx
                    .send(Box::new(move |w: &mut World| {
                        let _ = rtx.send(f(w));
                    }))
                    .expect("posted");
                rrx.recv_timeout(PATIENCE).expect("Content answers")
            };
        let state = move |w: &mut World| {
            let sh = w.ext::<Shared>().expect("the model");
            let f = sh.feed.borrow();
            (
                f.active,
                w.items.contains_key(&daily_corner),
                f.order().len(),
            )
        };
        let op = |o: Op| {
            go_tx
                .send(Box::new(move |w: &mut World| {
                    w.ext::<crate::store::Placing>()
                        .expect("placing")
                        .workspace
                        .model()
                        .push(o)
                }))
                .expect("posted");
        };
        let camera = |stage: &mut lince_stage::harness::StageHandle| {
            let (rtx, rrx) = mpsc::channel();
            stage.send(StageCtl::Probe {
                view: 0,
                reply: rtx,
            });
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
        assert!(
            stage.settle(Duration::from_millis(50), PATIENCE),
            "the start rests"
        );
        assert_eq!(
            ask(Box::new(state)),
            (a, false, 2),
            "Graph shown; Daily's items not declared"
        );

        op(Op::SwitchWorkspace(1));
        until("Daily shown with its saved camera", &mut || {
            camera(&mut stage) == ([1000.0, 0.0], 0.5)
        });
        until(
            "the feed follows and Daily's items are declared",
            &mut || ask(Box::new(state)) == (b, true, 2),
        );
        let saved = batches
            .recv_timeout(PATIENCE)
            .expect("Graph's camera is saved");
        match saved.ops.as_slice() {
            [
                SceneOp::SetWorkspace {
                    pid,
                    value: WorkspaceValue::Cameras(c),
                },
            ] if *pid == a => {
                let u = c.flat.centre.to_units();
                assert_eq!(
                    ([u[0], u[1]], c.flat.zoom),
                    ([300.0, -200.0], 1.0),
                    "where the canvas left it"
                );
            }
            ops => panic!("Graph's camera: {ops:?}"),
        }
        assert_eq!(saved.group, 0, "a camera is not an undoable action");

        op(Op::SwitchWorkspace(0));
        until("Graph shown with its camera kept", &mut || {
            camera(&mut stage) == ([300.0, -200.0], 1.0)
        });
        until("the feed follows", &mut || ask(Box::new(state)).0 == a);

        go_tx
            .send(Box::new(|w: &mut World| {
                w.stage_command(lince_wire::screen::command::select_workspace(1))
            }))
            .expect("posted");
        until("the second in the order", &mut || {
            camera(&mut stage) == ([1000.0, 0.0], 0.5)
        });
        until("the feed follows", &mut || ask(Box::new(state)).0 == b);

        op(Op::CreateWorkspace);
        let made = loop {
            let batch = batches
                .recv_timeout(PATIENCE)
                .expect("the new workspace is saved");
            if let Some(SceneOp::AddWorkspace(nw)) = batch.ops.first() {
                assert_ne!(batch.group & (1 << 63), 0, "the Program's undo range");
                assert!(batch.ops.iter().any(|o| matches!(o, SceneOp::Setting { key, .. } if &**key == crate::elements::SEEDED)), "with its default elements");
                break nw.workspace.pid;
            }
        };
        until("the created workspace shown", &mut || {
            ask(Box::new(state)) == (made, true, 3)
        });
        assert_eq!(
            camera(&mut stage),
            ([0.0, 0.0], 1.0),
            "a new workspace's camera"
        );

        op(Op::TrashWorkspace(2));
        until("Daily shown in its place", &mut || {
            camera(&mut stage) == ([1000.0, 0.0], 0.5)
        });
        until("the feed follows, two left", &mut || {
            ask(Box::new(state)) == (b, true, 2)
        });

        let edit = |go: &mpsc::Sender<Box<dyn FnOnce(&mut World) + Send>>| {
            let (rtx, rrx) = mpsc::channel();
            go.send(Box::new(move |w: &mut World| {
                let on = w
                    .ext::<crate::store::Placing>()
                    .expect("placing")
                    .workspace
                    .edit_mode(w);
                let _ = rtx.send(on);
            }))
            .expect("posted");
            rrx.recv_timeout(PATIENCE).expect("Content answers")
        };
        assert!(!edit(&go_tx));
        op(Op::RunCommand(Arc::from("/edit/toggle")));
        until("edit mode on, the Stage's", &mut || edit(&go_tx));
        op(Op::RunCommand(Arc::from("/edit/toggle")));
        until("edit mode off again", &mut || !edit(&go_tx));
        drop(go_tx);
        stage.stop().expect("a clean stop");
        content.join().expect("content stops");
        let _ = canvas;
        let _ = daily_ws;
    }

    #[test]
    fn a_carried_out_move_refreshes_overviews_items() {
        use crate::adding::{Ext, SharedSink};
        use crate::spaces::Load;
        use lince_scene::{Batch, BatchSink, Cameras, NewPlacement, ZAt};
        use lince_stage::stage::proto::StageCtl;
        use std::collections::HashMap;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        const PATIENCE: Duration = Duration::from_secs(30);
        struct Journalish {
            tx: mpsc::Sender<Batch>,
            scene: Scene,
        }
        impl BatchSink for Journalish {
            fn push(&mut self, batch: Batch) {
                let _ = self.tx.send(batch);
            }
            fn pump(&mut self) -> bool {
                true
            }
            fn read_scene(&mut self) -> Option<mpsc::Receiver<Scene>> {
                let (t, r) = mpsc::channel();
                let _ = t.send(self.scene.clone());
                Some(r)
            }
        }
        let (mut scene, a, b) = scene();
        for op in crate::elements::seed(&scene, b).expect("seeded") {
            scene.apply(&op).expect("Daily's defaults");
        }
        let mut p = crate::adding::new_placement(
            lince_scene::Content::Native {
                kind: Text::from("composition"),
            },
            [200.0, 100.0],
            [300.0, 200.0],
            "Notes",
        );
        p.workspace = a;
        let moved = p.pid;
        scene
            .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p,
                at: ZAt::Top,
                area: None,
                settings: Vec::new(),
            })))
            .expect("the composition");
        let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
        let (stage_ends, content_ends, _dynamics) = lince_wire::channels().expect("rings");
        let cfg = lince_stage::harness::NullStageConfig {
            fonts: Some(fonts.clone()),
            ..Default::default()
        };
        let (tx, batches) = mpsc::channel();
        let graph_elements = crate::elements::saved(&scene, a);
        let graph_restored = crate::store::restorable(&scene, a, Pid::NIL);
        let restoring = graph_restored.clone();
        let daily_load = Load::of(&scene, b, Pid::NIL);
        let journal = scene.clone();
        let (mut stage, grants, (adder, canvas, graph_placed, ids, daily_placed)) =
            lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
                let canvas = s.add_workspace();
                let v = s.add_view(0, canvas);
                s.set_camera(v, [0.0, 0.0], 1.0);
                s.set_workspace_pid(canvas, a);
                let sink = SharedSink::new(Box::new(Journalish { tx, scene: journal }));
                s.set_batch_sink(Box::new(sink.clone()));
                let graph_placed = crate::elements::place(s, canvas, &graph_elements);
                let known: HashMap<Pid, ItemId> =
                    graph_placed.iter().map(|e| (e.pid, e.item)).collect();
                let ids =
                    crate::adding::place_with(s, canvas, [0.0, 0.0], &restoring, false, &known);
                let daily_placed = crate::spaces::place(s, &daily_load);
                let (mut ext, adder) =
                    Ext::new(None, canvas, a, Some(sink)).expect("the extension");
                ext.spaces_mut().placed(a, canvas, Cameras::default());
                ext.spaces_mut()
                    .placed(b, daily_placed.stage, daily_load.cameras);
                ext.spaces_mut().set_order(s, &[a, b]);
                ((adder, canvas, graph_placed, ids, daily_placed), ext)
            })
            .expect("the null host starts");
        let item = graph_restored
            .iter()
            .zip(&ids)
            .find(|(n, _)| n.placement.pid == moved)
            .and_then(|(_, i)| *i)
            .expect("the composition placed");
        let daily = daily_placed.stage;
        let (go_tx, go_rx) = mpsc::channel::<Box<dyn FnOnce(&mut World) + Send>>();
        let content_scene = scene.clone();
        let content = std::thread::spawn(move || {
            let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
            adder.content(c.w.poster());
            let components = lince_components::Components::install(&mut c.w);
            let ws_elements = crate::elements::declare(&mut c.w, &graph_placed, canvas);
            c.w.set_ext(Rc::new(crate::store::Placing {
                components,
                workspace: ws_elements.clone(),
                adder: Some(adder.clone()),
                sands: Default::default(),
            }));
            let mut f = Feed::from_scene(
                &content_scene,
                a,
                crate::commands::table(),
                PathBuf::from("/nonexistent/interface.lingua"),
            );
            f.placed(a, canvas, Items::of(&graph_placed));
            f.placed(b, daily_placed.stage, daily_placed.items());
            crate::spaces::hold(&mut c.w, daily_placed);
            let _rest = install(&mut c.w, &ws_elements, f, adder);
            let poster = c.w.poster();
            std::thread::spawn(move || {
                while let Ok(f) = go_rx.recv() {
                    poster.post(f);
                }
            });
            c.run(content_ends, None);
        });
        let previews =
            |go: &mpsc::Sender<Box<dyn FnOnce(&mut World) + Send>>| -> Vec<(u8, Vec<ItemId>)> {
                let (rtx, rrx) = mpsc::channel();
                go.send(Box::new(move |w: &mut World| {
                    let m = w.ext::<Shared>().expect("the model").components.model();
                    let v = w
                        .peek(m.overview_spaces)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|s| (s.stage, s.boxes.iter().map(|(i, _)| *i).collect()))
                        .collect();
                    let _ = rtx.send(v);
                }))
                .expect("posted");
                rrx.recv_timeout(PATIENCE).expect("Content answers")
            };
        assert!(
            stage.settle(Duration::from_millis(50), PATIENCE),
            "the start rests"
        );
        assert!(previews(&go_tx).is_empty(), "Overview was never opened");
        stage.send(StageCtl::Focus { item });
        go_tx
            .send(Box::new(|w: &mut World| {
                w.stage_command(lince_wire::screen::command::move_to_workspace(1))
            }))
            .expect("posted");
        let batch = batches.recv_timeout(PATIENCE).expect("the move is saved");
        assert_eq!(
            batch.ops,
            [SceneOp::Stack {
                pid: moved,
                workspace: b,
                at: ZAt::Top
            }]
        );
        assert_ne!(batch.group & (1 << 63), 0, "the Program's undo range");
        let deadline = Instant::now() + PATIENCE;
        let now = loop {
            let now = previews(&go_tx);
            if now
                .iter()
                .any(|(s, items)| *s == daily && items.contains(&item))
            {
                break now;
            }
            assert!(
                Instant::now() < deadline,
                "Overview's items show the composition in Daily's card: {now:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(
            !now.iter()
                .any(|(s, items)| *s == canvas && items.contains(&item)),
            "and no longer in Graph's: {now:?}"
        );
        drop(go_tx);
        stage.stop().expect("a clean stop");
        content.join().expect("content stops");
    }

    #[test]
    fn an_outputs_record_keeps_what_it_showed_most_recent_first() {
        let (a, b, c) = (Pid::generate(), Pid::generate(), Pid::generate());
        let rec = OutputRec {
            key: "N".into(),
            saved: lince_scene::Output {
                workspace: Some(a),
                history: vec![b, c],
            },
        };
        assert_eq!(rec.shown(a), None, "already shown");
        assert_eq!(
            rec.shown(b),
            Some(lince_scene::Output {
                workspace: Some(b),
                history: vec![a, c]
            })
        );
        let fresh = OutputRec {
            key: "N".into(),
            saved: lince_scene::Output::default(),
        };
        assert_eq!(
            fresh.shown(a),
            Some(lince_scene::Output {
                workspace: Some(a),
                history: vec![]
            })
        );
        let long = OutputRec {
            key: "N".into(),
            saved: lince_scene::Output {
                workspace: Some(a),
                history: (0..16).map(|_| Pid::generate()).collect(),
            },
        };
        let next = long.shown(b).expect("changed");
        assert_eq!(
            (next.history.len(), next.history[0]),
            (16, a),
            "the oldest falls off"
        );
    }

    #[test]
    fn each_output_starts_on_its_saved_workspace_and_keeps_its_record() {
        use crate::adding::{Ext, SharedSink};
        use lince_scene::{Batch, BatchSink, Cameras, FlatCamera, Output, WorldPos};
        use lince_stage::host::headless::HeadlessOutput;
        use std::sync::mpsc;
        use std::time::Duration;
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
        let (mut scene, graph, daily) = scene();
        let old = Pid::generate();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: SavedWorkspace::new(old, "Old", 2),
                settings: Vec::new(),
            })))
            .expect("Old");
        scene
            .apply(&SceneOp::Setting {
                pid: old,
                key: Text::from(TRASHED),
                value: Some(Value::Int(now_ms())),
            })
            .expect("Old in the trash");
        let daily_cam = Cameras {
            flat: FlatCamera {
                centre: WorldPos::from_units([1000.0, 0.0, 0.0]),
                zoom: 0.5,
                rot: 0.0,
            },
            ..Cameras::default()
        };
        scene
            .apply(&SceneOp::SetWorkspace {
                pid: daily,
                value: WorkspaceValue::Cameras(daily_cam),
            })
            .expect("Daily's camera");
        scene
            .apply(&SceneOp::SetOutput {
                key: "N".into(),
                output: Some(Box::new(Output {
                    workspace: Some(old),
                    history: vec![daily, graph],
                })),
            })
            .expect("the output's record");
        let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
        let (stage_ends, content_ends, _dynamics) = lince_wire::channels().expect("rings");
        let cfg = lince_stage::harness::NullStageConfig {
            outputs: vec![
                HeadlessOutput {
                    name: "N".into(),
                    ..HeadlessOutput::reference_l()
                },
                HeadlessOutput::reference_e(),
            ],
            fonts: Some(fonts.clone()),
            ..Default::default()
        };
        let (tx, batches) = mpsc::channel();
        let graph_elements = crate::elements::saved(&scene, graph);
        let (others, held, order) = crate::spaces::loads(&scene, graph, std::path::Path::new(""));
        let outputs = scene.outputs.clone();
        let (mut stage, grants, (adder, canvas, graph_placed, placed, shown)) =
            lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
                let canvas = crate::window::start_canvas(s, [0.0, 0.0], 1.0);
                s.set_workspace_pid(canvas, graph);
                let sink = SharedSink::new(Box::new(ToTest(tx)));
                s.set_batch_sink(Box::new(sink.clone()));
                let graph_placed = crate::elements::place(s, canvas, &graph_elements);
                let (mut ext, adder) =
                    Ext::new(None, canvas, graph, Some(sink)).expect("the extension");
                ext.spaces_mut().placed(graph, canvas, Cameras::default());
                let placed = ext.place_saved(s, others, held, &order);
                let shown = ext.show_saved_outputs(s, Some(&outputs));
                ((adder, canvas, graph_placed, placed, shown), ext)
            })
            .expect("the null host starts");
        assert_eq!(
            placed.iter().map(|p| p.pid).collect::<Vec<_>>(),
            [daily],
            "Old, in the trash, is held"
        );
        let daily_ws = placed[0].stage;
        assert_eq!(
            shown,
            [
                (Text::from("N"), Some(daily_ws)),
                (Text::from("E"), Some(canvas))
            ],
            "N restores Daily from history, E keeps the start workspace"
        );
        assert_eq!(
            stage.probe(0).map(|p| (p.centre, p.zoom)),
            Some(([1000.0, 0.0], 0.5)),
            "with Daily's camera"
        );
        assert_eq!(
            stage.probe(1).map(|p| (p.output, p.centre, p.zoom)),
            Some((1, [0.0, 0.0], 1.0)),
            "the external display has its own view of Graph"
        );

        let (go_tx, go_rx) = mpsc::channel::<Box<dyn FnOnce(&mut World) + Send>>();
        let content_scene = scene.clone();
        let content_adder = adder.clone();
        let content = std::thread::spawn(move || {
            let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
            let components = lince_components::Components::install(&mut c.w);
            let ws_elements = crate::elements::declare(&mut c.w, &graph_placed, canvas);
            c.w.set_ext(Rc::new(crate::store::Placing {
                components,
                workspace: ws_elements.clone(),
                adder: Some(content_adder.clone()),
                sands: Default::default(),
            }));
            let mut f = Feed::from_scene(
                &content_scene,
                graph,
                crate::commands::table(),
                PathBuf::from("/nonexistent/interface.lingua"),
            );
            f.placed(graph, canvas, Items::of(&graph_placed));
            for p in placed {
                f.placed(p.pid, p.stage, p.items());
                crate::spaces::hold(&mut c.w, p);
            }
            f.save_outputs = true;
            f.outputs = shown
                .iter()
                .map(|(key, _)| OutputRec {
                    key: key.clone(),
                    saved: content_scene.outputs.get(key).cloned().unwrap_or_default(),
                })
                .collect();
            f.show(daily_ws);
            let rest = install(&mut c.w, &ws_elements, f, content_adder);
            crate::elements::carry_out(
                &mut c.w,
                &ws_elements,
                Rc::new(|_: &[ItemId]| {}),
                Some(rest),
            );
            let poster = c.w.poster();
            std::thread::spawn(move || {
                while let Ok(f) = go_rx.recv() {
                    poster.post(f);
                }
            });
            c.run(content_ends, None);
        });
        let record = |batches: &mpsc::Receiver<Batch>| loop {
            let b = batches
                .recv_timeout(PATIENCE)
                .expect("the output's record is saved");
            if let [
                SceneOp::SetOutput {
                    key,
                    output: Some(o),
                },
            ] = b.ops.as_slice()
                && &**key == "N"
            {
                break (b.group, (**o).clone());
            }
        };
        assert_eq!(
            record(&batches),
            (
                0,
                Output {
                    workspace: Some(daily),
                    history: vec![old, graph]
                }
            )
        );
        go_tx
            .send(Box::new(|w: &mut World| {
                w.ext::<crate::store::Placing>()
                    .expect("placing")
                    .workspace
                    .model()
                    .push(Op::SwitchWorkspace(0))
            }))
            .expect("posted");
        assert_eq!(
            record(&batches),
            (
                0,
                Output {
                    workspace: Some(graph),
                    history: vec![daily, old]
                }
            )
        );
        assert_eq!(
            stage.probe(0).map(|p| p.centre),
            Some([0.0, 0.0]),
            "Graph shown"
        );
        drop(go_tx);
        stage.stop().expect("a clean stop");
        content.join().expect("content stops");
    }
}
