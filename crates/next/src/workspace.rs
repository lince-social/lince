//! The workspace tools' model, the Program's side (Elements' spec, `crates/tools-workspace/HANDOFF.md`
//! "For the Program: integration"; P-41): the signals the Program sets from its sources and the
//! operations it carries out at the end of each Content turn. The tools keep no copies: a signal is
//! set from its source and set again after an operation changes that source; an operation the
//! Program refuses is not set again, so the panel keeps showing the old value.
//!
//! What changes the saved scene leaves as one batch of the Program's undo range through the Stage's
//! own sink lane (`Adder::save`, P-36), so it is ordered with the Stage's batches. A workspace in the
//! trash keeps its placements and carries the setting `workspace.trashed` (the time, Unix ms).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::world::World;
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

/// A saved workspace as the panel lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub pid: Pid,
    pub name: Arc<str>,
    /// When it went to the trash (Unix ms).
    pub trashed: Option<i64>,
}

/// What the Program keeps for the model, read from the saved scene at start and kept up to date by
/// the operations it carries out (only they change workspaces and these settings).
#[derive(Clone, Debug)]
pub struct Feed {
    /// Every saved workspace in order, trashed ones included: a row's id is its position here.
    pub workspaces: Vec<Saved>,
    /// The workspace the window shows.
    pub active: Pid,
    pub settings: Settings,
    /// The default elements' corner mark and toolbar (their persistent ids): "Always show
    /// controls" sets the toolbar's rule.
    pub corner: Option<Pid>,
    pub toolbar: Option<Pid>,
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
        let workspaces = scene
            .workspaces_in_order()
            .into_iter()
            .map(|ws| Saved {
                pid: ws.pid,
                name: Arc::from(&*ws.name),
                trashed: match scene.settings.get(&(ws.pid, Text::from(TRASHED))) {
                    Some(Value::Int(t)) => Some(*t),
                    _ => None,
                },
            })
            .collect();
        let saved = crate::elements::saved(scene, active);
        let pid_of = |kind: lince_tools_workspace::Kind| saved.iter().find(|e| e.kind == kind).map(|e| (e.pid, e.visibility));
        let corner = pid_of(lince_tools_workspace::Kind::CornerMark).map(|(p, _)| p);
        let toolbar = pid_of(lince_tools_workspace::Kind::Toolbar);
        let defaults = Settings::default();
        let ws = scene.workspaces.get(&active);
        let mut inspect = [false; 5];
        for (i, k) in Inspect::ALL.iter().enumerate() {
            inspect[i] = bool_of(scene, &format!("{}{}", key::INSPECT, k.label().to_lowercase()), false);
        }
        let settings = Settings {
            always_controls: toolbar.is_some_and(|(_, v)| v == Visibility::Always),
            physics: ws.is_some_and(|w| w.physics),
            tiling: matches!(scene.settings.get(&(active, Text::from(key::TILING))), Some(Value::Bool(true))),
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
        Feed { workspaces, active, settings, corner, toolbar: toolbar.map(|(p, _)| p), table, bindings, bindings_path, bindings_error }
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
            Op::CreateWorkspace => {
                let name = self.new_name();
                let pid = Pid::generate();
                let order = self.workspaces.len() as i32;
                self.workspaces.push(Saved { pid, name: Arc::from(name.as_str()), trashed: None });
                Some(vec![SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: SavedWorkspace::new(pid, &name, order), settings: Vec::new() }))])
            }
            // The shown workspace stays until the window can show another (the Stage's view of a
            // workspace switching): refused.
            Op::TrashWorkspace(id) => {
                let w = self.workspaces.get_mut(*id as usize).filter(|w| w.trashed.is_none() && w.pid != self.active)?;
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
                let (toolbar, corner) = (self.toolbar?, self.corner);
                let visibility = match (b, corner) {
                    (true, _) | (false, None) => Visibility::Always,
                    (false, Some(trigger)) => Visibility::Reveal { trigger, hide_ms: REVEAL_MS },
                };
                st.always_controls = b;
                vec![SceneOp::SetPlacement { pid: toolbar, value: PlacementValue::Visibility(visibility) }]
            }
            Setting::Physics(b) => {
                st.physics = b;
                vec![SceneOp::SetWorkspace { pid: self.active, value: WorkspaceValue::Physics(b) }]
            }
            Setting::Tiling(b) => {
                st.tiling = b;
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
#[derive(Clone, Copy, Debug, Default)]
pub struct Items {
    pub corner: Option<ItemId>,
    pub toolbar: Option<ItemId>,
}

/// The model's state on the Content thread, kept as a World extension so that an answer coming
/// back through the poster (a bindings save) finds it.
pub struct Shared {
    feed: RefCell<Feed>,
    tools: Workspace,
}

/// Sets every signal from `feed` and returns what carries out the tools' operations (those
/// `elements::carry_out` hands on). Writing the bindings file runs off this thread.
pub fn install(w: &mut World, tools: &Workspace, feed: Feed, items: Items, adder: Adder) -> Rc<dyn Fn(&mut World, Op)> {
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
    Rc::new(move |w: &mut World, op: Op| {
        let m = shared.tools.model();
        match op {
            Op::RunCommand(path) => run_command(w, &shared.tools, items, &path),
            Op::SaveBindings(b) => save_bindings(w, &shared, b, adder.clone()),
            // Showing another workspace needs the Stage to switch a view's workspace: not yet.
            Op::SwitchWorkspace(_) | Op::OpenWorkspace { .. } => w.notices.push(Arc::from("Switching workspaces is not available in this version yet.")),
            Op::ReloadWorkspaceSettings => {
                let mut s = shared.feed.borrow().settings.clone();
                s.settings_error = None;
                w.set(m.settings, s);
            }
            op => {
                let ops = shared.feed.borrow_mut().carry_out(&op, now_ms());
                let Some(ops) = ops else { return };
                // The toolbar's rule on the screen at once (the Stage saves nothing of it: the
                // batch does).
                if let (Op::Set(Setting::AlwaysControls(b)), Some(bar)) = (&op, items.toolbar) {
                    match (b, items.corner) {
                        (false, Some(corner)) => w.reveal(bar, corner, REVEAL_MS),
                        _ => w.set_visible(bar, lince_wire::screen::Visible::Always),
                    }
                }
                adder.save(ops);
                let f = shared.feed.borrow();
                w.set(m.workspaces, f.rows());
                w.set(m.trash, f.trash(now_ms()));
                w.set(m.settings, f.settings.clone());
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
        assert!(f.carry_out(&Op::TrashWorkspace(0), 0).is_none(), "the shown workspace stays");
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
        assert!(matches!(bar.visibility, Visibility::Reveal { trigger, .. } if Some(trigger) == f.corner));
        s.check().expect("consistent");
    }
}
