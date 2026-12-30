mod import;

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use crate::private;
use lince_content::{reactive::RtExt, world::World};
use lince_scene::{Pid, Scene, SceneOp, Value, WorkspaceValue};
use nucleus::canvas::{
    self as api,
    declaration::{Dynamics, Rules},
};
use serde::{Deserialize, Serialize};

use super::Shared;

pub(crate) const RULES: &str = "workspace.rules";

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
struct Physics {
    enabled: bool,
}

impl Default for Physics {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    physics: Physics,
    pub rules: Rules,
}

impl Config {
    pub fn from_saved(saved: Dynamics) -> Self {
        Self {
            physics: Physics {
                enabled: saved.physics,
            },
            rules: saved.rules,
        }
    }

    fn value(self) -> Dynamics {
        Dynamics {
            physics: self.physics.enabled,
            rules: self.rules,
        }
    }

    fn inactive() -> Self {
        Self {
            physics: Physics { enabled: false },
            rules: Rules {
                paused: true,
                ..Rules::default()
            },
        }
    }

    pub fn dynamics(self) -> lince_wire::WorldSettings {
        lince_wire::WorldSettings {
            physics: self.physics.enabled && !self.rules.paused,
            rules_paused: self.rules.paused,
            pending_limit: self.rules.max_pending,
            cycle_limit: self.rules.max_repeats,
            ..Default::default()
        }
    }
}

pub fn saved(scene: &Scene, pid: Pid, physics: bool) -> Dynamics {
    match scene.settings.get(&(pid, RULES.into())) {
        Some(Value::Text(text)) => serde_json::from_str::<Rules>(text)
            .ok()
            .filter(|rules| rules.valid())
            .map_or_else(
                || Config::inactive().value(),
                |rules| Dynamics { rules, physics },
            ),
        None => Dynamics {
            physics,
            rules: Rules::default(),
        },
        _ => Config::inactive().value(),
    }
}

pub fn operations(pid: Pid, old: Dynamics, new: Dynamics) -> Result<Vec<SceneOp>, String> {
    write_settings(pid, old, new, false)
}

fn write_settings(
    pid: Pid,
    old: Dynamics,
    new: Dynamics,
    initial: bool,
) -> Result<Vec<SceneOp>, String> {
    if !new.rules.valid() {
        return Err("Invalid workspace rule limits.".into());
    }
    let mut ops = Vec::new();
    if new.physics != old.physics {
        ops.push(SceneOp::SetWorkspace {
            pid,
            value: WorkspaceValue::Physics(new.physics),
        });
    }
    if initial || new.rules != old.rules {
        ops.push(SceneOp::Setting {
            pid,
            key: RULES.into(),
            value: Some(Value::Text(
                serde_json::to_string(&new.rules)
                    .map_err(|e| e.to_string())?
                    .into(),
            )),
        });
    }
    Ok(ops)
}

fn legacy(root: &Path, pid: Pid) -> io::Result<Config> {
    let base = private::subdir(&private::root(root)?, "workspaces")?;
    let folder = if pid.0 <= u128::from(u64::MAX) {
        pid.0.to_string()
    } else {
        pid.to_string()
    };
    let dir = private::subdir(&base, &folder)?;
    let file = private::read(&dir, "workspace.toml")?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular file."));
    }
    let mut text = String::new();
    file.take(8193).read_to_string(&mut text)?;
    if text.len() > 8192 {
        return Err(io::Error::other("Workspace settings exceed 8 KiB."));
    }
    let config: Config = toml::from_str(&text).map_err(io::Error::other)?;
    if !config.rules.valid() {
        return Err(io::Error::other("Invalid workspace limits."));
    }
    Ok(config)
}

pub(crate) fn migrate(root: &Path, scene: &Scene, pid: Pid) -> Vec<SceneOp> {
    if scene.settings.contains_key(&(pid, RULES.into()))
        || scene
            .settings
            .contains_key(&(pid, crate::practice::KEY.into()))
    {
        return vec![];
    }
    let old = saved(scene, pid, scene.workspaces[&pid].physics);
    let config = match legacy(root, pid) {
        Ok(config) => config,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Config::from_saved(old),
        Err(e) => {
            eprintln!("Could not recover workspace settings. Rules are paused: {e}");
            Config::inactive()
        }
    };
    write_settings(pid, old, config.value(), true).unwrap_or_default()
}

#[derive(Clone, Copy)]
pub enum Change {
    Reload,
    Physics(bool),
    Pause(bool),
    Pending(u8),
    Repeats(u8),
}

impl Change {
    fn apply(self, mut cfg: Config) -> io::Result<Config> {
        match self {
            Self::Reload => {}
            Self::Physics(enabled) => cfg.physics.enabled = enabled,
            Self::Pause(paused) => cfg.rules.paused = paused,
            Self::Pending(limit) => cfg.rules.max_pending = limit,
            Self::Repeats(limit) => cfg.rules.max_repeats = limit,
        }
        if !cfg.rules.valid() {
            return Err(io::Error::other("Invalid workspace limits."));
        }
        Ok(cfg)
    }
}

pub(crate) const SPLIT: &str = "workspace.checkpoint-split";
const INTERVAL: &str = "workspace.checkpoint-seconds";
const IDLE: &str = "workspace.checkpoint-idle-seconds";
const SWITCH: &str = "workspace.checkpoint-on-switch";
const MOVE: &str = "workspace.checkpoint-on-move";

#[derive(Debug, Clone)]
pub struct Files {
    seconds: Arc<AtomicU64>,
    idle: Arc<AtomicU64>,
    switch: Arc<AtomicBool>,
    on_move: Arc<AtomicBool>,
    overrides: Arc<std::sync::Mutex<std::collections::BTreeMap<Pid, u64>>>,
    root: PathBuf,
    requested: Arc<AtomicBool>,
    switched: Arc<AtomicBool>,
    accepted: Arc<std::sync::Mutex<std::collections::BTreeMap<Pid, Accepted>>>,
}

#[derive(Debug, Clone)]
struct Accepted {
    path: PathBuf,
    digest: Option<[u8; 32]>,
}

impl Files {
    pub fn open(root: &Path, scene: &Scene) -> Self {
        let seconds = match scene.settings.get(&(Pid::NIL, INTERVAL.into())) {
            Some(Value::Int(n @ 2..=60)) => *n as u64,
            _ => 20,
        };
        let idle = match scene.settings.get(&(Pid::NIL, IDLE.into())) {
            Some(Value::Int(n @ 1..=60)) => *n as u64,
            _ => 2,
        };
        Self {
            seconds: Arc::new(AtomicU64::new(seconds)),
            idle: Arc::new(AtomicU64::new(idle)),
            on_move: Arc::new(AtomicBool::new(matches!(
                scene.settings.get(&(Pid::NIL, MOVE.into())),
                Some(Value::Bool(true))
            ))),
            overrides: Arc::new(std::sync::Mutex::new(
                scene
                    .workspaces
                    .keys()
                    .filter_map(|&pid| match scene.settings.get(&(pid, INTERVAL.into())) {
                        Some(Value::Int(n @ 2..=60)) => Some((pid, *n as u64)),
                        _ => None,
                    })
                    .collect(),
            )),
            switch: Arc::new(AtomicBool::new(!matches!(
                scene.settings.get(&(Pid::NIL, SWITCH.into())),
                Some(Value::Bool(false))
            ))),
            root: root.join("workspaces"),
            requested: Default::default(),
            switched: Default::default(),
            accepted: Default::default(),
        }
    }

    pub(crate) fn track(&self, pid: Pid, name: &str, digest: Option<[u8; 32]>) {
        let path = self.root.join(name);
        self.accepted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(pid, Accepted { path, digest });
    }

    pub(crate) fn accepted(&self, pid: Pid) -> Option<(PathBuf, [u8; 32])> {
        let files = self.accepted.lock().ok()?;
        let entry = files.get(&pid)?;
        Some((entry.path.clone(), entry.digest?))
    }

    pub fn path(&self, pid: Pid) -> Arc<str> {
        self.accepted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&pid)
            .map(|file| file.path.clone())
            .unwrap_or_else(|| self.root.join(format!("Workspace-{}.lingua", pid.ulid())))
            .display()
            .to_string()
            .into()
    }

    pub fn on_move(&self) -> bool {
        self.on_move.load(Ordering::Acquire)
    }

    pub fn idle_seconds(&self) -> u64 {
        self.idle.load(Ordering::Acquire)
    }

    pub fn seconds(&self, pid: Pid) -> u64 {
        self.overrides
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&pid)
            .copied()
            .unwrap_or_else(|| self.seconds.load(Ordering::Acquire))
    }

    pub fn switched(&self) {
        if self.switch.load(Ordering::Acquire) {
            self.switched.store(true, Ordering::Release);
        }
    }

    pub fn take_request(&self, dirty: bool) -> bool {
        let switched = self.switched.swap(false, Ordering::AcqRel);
        self.requested.swap(false, Ordering::AcqRel) || switched && dirty
    }

    pub fn save(&self) {
        self.requested.store(true, Ordering::Release);
    }
}

pub(crate) fn report(
    w: &mut World,
    statuses: std::collections::BTreeMap<Pid, Result<(), Arc<str>>>,
) {
    let Some(sh) = w.ext::<Shared>() else { return };
    let mut feed = sh.feed.borrow_mut();
    for space in &mut feed.workspaces {
        if let Some(result) = statuses.get(&Pid::NIL).or_else(|| statuses.get(&space.pid)) {
            space.file_status = if statuses.contains_key(&Pid::NIL) {
                "Workspace save pending. Retrying automatically."
            } else if result.is_ok() {
                "Journal and Lingua file saved."
            } else {
                "File sync paused. The journal retains your edits."
            }
            .into();
            space.config_error = result.as_ref().err().cloned();
        }
    }
    feed.show_config();
    w.set(sh.components.model().settings, feed.settings.clone());
}

pub(crate) fn controls(w: &mut World, parent: lince_sync::Node) {
    use lince_controls::look;
    let Some(sh) = w.ext::<Shared>() else { return };
    let Some(files) = sh.feed.borrow().config_files.clone() else {
        return;
    };
    let parent = look::column(w, parent, look::INPUT_PAD);
    w.part_key(parent, "geist-authority");
    crate::canvas_host::checkpoint::inspection::controls(
        w,
        parent,
        files.clone(),
        sh.components.model().settings,
    );
    import::mount(w, parent);
    super::temporary::controls(w, parent);
    let settings = sh.components.model().settings;
    let version = w.signal(0u32);
    let limits = files.clone();
    look::status(w, parent, "Local workspace", move |w| {
        w.get(version);
        let status = w.with(settings, |s| s.workspace_sync.clone());
        if crate::workspace::active(w).is_some_and(|pid| super::temporary::is(w, pid)) {
            return status;
        }
        let on_switch = if limits.switch.load(Ordering::Acquire) {
            " and on switch"
        } else {
            ""
        };
        let on_move = if limits.on_move() {
            " and after moves"
        } else {
            ""
        };
        let pid = crate::workspace::active(w).unwrap_or(Pid::NIL);
        format!(
            "{status} Save after {} s idle or {} s of changes{on_switch}{on_move}.",
            limits.idle_seconds(),
            limits.seconds(pid)
        )
        .into()
    });
    let row = look::wrap_row(w, parent);
    for (label, split) in [("Split file", true), ("Combine files", false)] {
        let adder = sh.adder.clone();
        look::button(w, row, label, move |w| {
            if w.gated() {
                return;
            }
            let Some(pid) = crate::workspace::active(w) else {
                return;
            };
            if !crate::lesson::temporary_workspace(w, pid)
                && !super::temporary::is(w, pid)
                && adder.record(vec![SceneOp::Setting {
                    pid,
                    key: SPLIT.into(),
                    value: Some(Value::Bool(split)),
                }])
            {
                w.notices.push(
                    if split {
                        "Saving workspace items in Lingua parts."
                    } else {
                        "Combining items when the file fits the Lingua size limit."
                    }
                    .into(),
                );
            }
        });
    }
    let save = files.clone();
    look::button(w, row, "Save workspace now", move |w| {
        if !w.gated() {
            save.save();
        }
    });
    let options = files.clone();
    let adder = sh.adder.clone();
    look::button(w, row, "Toggle save after moves", move |w| {
        let next = !options.on_move();
        if !w.gated()
            && adder.record(vec![SceneOp::Setting {
                pid: Pid::NIL,
                key: MOVE.into(),
                value: Some(Value::Bool(next)),
            }])
        {
            options.on_move.store(next, Ordering::Release);
            w.notify(version.id);
        }
    });
    for (label, key, limit, choices) in [
        (
            "Save after inactivity",
            IDLE,
            &files.idle,
            [1, 2, 5, 10, 20, 30],
        ),
        (
            "Default maximum interval",
            INTERVAL,
            &files.seconds,
            [2, 5, 10, 20, 30, 60],
        ),
    ] {
        lince_sync::note(w, parent, label);
        let row = look::wrap_row(w, parent);
        for seconds in choices {
            let current = Arc::clone(limit);
            let adder = sh.adder.clone();
            look::button(w, row, &format!("{seconds} s"), move |w| {
                if !w.gated()
                    && current.load(Ordering::Acquire) != seconds as u64
                    && adder.record(vec![SceneOp::Setting {
                        pid: Pid::NIL,
                        key: key.into(),
                        value: Some(Value::Int(seconds)),
                    }])
                {
                    current.store(seconds as u64, Ordering::Release);
                    w.notify(version.id);
                }
            });
        }
    }
    lince_sync::note(w, parent, "This workspace");
    let row = look::wrap_row(w, parent);
    for seconds in [0u64, 2, 5, 10, 20, 30, 60] {
        let current = files.clone();
        let adder = sh.adder.clone();
        let label = if seconds == 0 {
            "Use default".into()
        } else {
            format!("{seconds} s")
        };
        look::button(w, row, &label, move |w| {
            let Some(pid) = crate::workspace::active(w) else {
                return;
            };
            if !w.gated()
                && !crate::lesson::temporary_workspace(w, pid)
                && !super::temporary::is(w, pid)
                && adder.record(vec![SceneOp::Setting {
                    pid,
                    key: INTERVAL.into(),
                    value: (seconds != 0).then_some(Value::Int(seconds as i64)),
                }])
            {
                {
                    let mut overrides = current
                        .overrides
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if seconds == 0 {
                        overrides.remove(&pid);
                    } else {
                        overrides.insert(pid, seconds);
                    }
                }
                w.notify(version.id);
            }
        });
    }
    let adder = sh.adder.clone();
    look::button(w, row, "Toggle save on switch", move |w| {
        let next = !files.switch.load(Ordering::Acquire);
        if !w.gated()
            && adder.record(vec![SceneOp::Setting {
                pid: Pid::NIL,
                key: SWITCH.into(),
                value: Some(Value::Bool(next)),
            }])
        {
            files.switch.store(next, Ordering::Release);
            w.notify(version.id);
        }
    });
}

pub fn request(w: &mut World, sh: &Shared, pid: Pid, change: Change) {
    let (id, config) = {
        let mut feed = sh.feed.borrow_mut();
        let Some(space) = feed.workspaces.iter_mut().find(|s| s.pid == pid) else {
            return;
        };
        space.config_requested = true;
        (space.canvas_id, space.config)
    };
    let next = match change.apply(config) {
        Ok(next) => next,
        Err(e) => {
            w.notices.push(e.to_string().into());
            return;
        }
    };
    if matches!(change, Change::Reload) || crate::lesson::temporary_workspace(w, pid) {
        apply(w, sh, pid, next);
        return;
    }
    if next == config {
        return;
    }
    let Some((runtime, engine)) = crate::canvas_host::inspector::backend(w) else {
        w.notices
            .push("Unlock the workspace before editing its settings.".into());
        return;
    };
    let poster = w.poster();
    let temporary = super::temporary::is(w, pid);
    runtime.spawn(async move {
        let result = edit(&engine, id, config.value(), next.value(), temporary).await;
        if let Err(error) = result {
            poster.post(move |w: &mut World| w.notices.push(error.into()));
        }
    });
}

async fn edit(
    engine: &engine::Engine,
    id: u64,
    old: Dynamics,
    next: Dynamics,
    temporary: bool,
) -> Result<(), String> {
    let read = api::Request::Inspect {
        workspace: Some(id),
        selected_only: false,
        offset: 0,
        limit: 1,
    };
    let response = super::lifecycle::canvas(engine, None, read).await?;
    let api::Response::Snapshot { snapshot } = response else {
        return Err("Expected a workspace snapshot.".into());
    };
    if snapshot
        .workspaces
        .iter()
        .find(|s| s.id == id)
        .is_none_or(|s| s.dynamics != old)
    {
        return Err("Workspace settings changed. Inspect them again.".into());
    }
    let request = api::Request::Mutate {
        request_id: nucleus::new_uid("request"),
        expected_revision: snapshot.revision,
        mutation: api::Mutation::SetDynamics {
            workspace: id,
            value: next,
        },
    };
    let api::Response::Receipt { receipt } =
        super::lifecycle::canvas(engine, None, request).await?
    else {
        return Err("Missing workspace settings receipt.".into());
    };
    if !temporary && receipt.persistence != api::Persistence::Saved {
        return Err("Workspace settings changed. Journal confirmation is pending.".into());
    }
    Ok(())
}

pub(super) fn apply(w: &mut World, sh: &Shared, pid: Pid, config: Config) {
    let mut feed = sh.feed.borrow_mut();
    let Some(workspace) = feed.workspaces.iter_mut().find(|s| s.pid == pid) else {
        return;
    };
    workspace.physics = config.physics.enabled;
    workspace.config = config;
    if let Some(report) = w.ext::<Report>() {
        w.notify(report.changed.id);
    }
    sh.adder.workspace_dynamics(pid, config.dynamics());
    if feed.active == pid {
        feed.show_config();
        w.set(sh.components.model().settings, feed.settings.clone());
    }
}

#[derive(Debug)]
struct Report {
    changed: lince_content::reactive::Signal<()>,
}

pub fn install(w: &mut World) {
    w.set_ext(std::rc::Rc::new(lince_component_hosts::WorkspacePresets(
        import::presets,
    )));
    let Some(installed) = w.ext::<crate::insight::Installed>() else {
        return;
    };
    let report = std::rc::Rc::new(Report {
        changed: w.signal(()),
    });
    installed.insight.set_rules(report.clone());
    w.set_ext(report);
}

impl lince_insight::influence::Rules for Report {
    fn settings(&self, w: &mut World, canvas: u8) -> lince_insight::influence::RuleSettings {
        w.get(self.changed);
        let rules = w
            .ext::<Shared>()
            .and_then(|sh| {
                sh.feed
                    .borrow()
                    .workspaces
                    .iter()
                    .find(|s| s.stage == Some(canvas))
                    .map(|s| s.config.rules)
            })
            .unwrap_or_default();
        lince_insight::influence::RuleSettings {
            paused: rules.paused,
            max_pending: rules.max_pending.into(),
            max_repeats: rules.max_repeats.into(),
        }
    }

    fn evaluation(
        &self,
        _: &mut World,
        _: u8,
        _: lince_wire::ItemId,
    ) -> Option<std::rc::Rc<lince_insight::influence::Evaluation>> {
        None
    }

    fn change(&self, w: &mut World, canvas: u8, change: lince_insight::influence::RuleChange) {
        use lince_insight::influence::RuleChange;
        let Some(sh) = w.ext::<Shared>() else { return };
        let pid = sh
            .feed
            .borrow()
            .workspaces
            .iter()
            .find(|s| s.stage == Some(canvas))
            .map(|s| s.pid);
        let Some(pid) = pid else { return };
        let change = match change {
            RuleChange::PauseWorkspace(value) => Change::Pause(value),
            RuleChange::MaxPending(value @ 1..=64) => Change::Pending(value as u8),
            RuleChange::MaxRepeats(value @ 2..=16) => Change::Repeats(value as u8),
            _ => return,
        };
        request(w, &sh, pid, change);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_sync_defaults_respect_saved_intervals_and_skip_clean_switches() {
        let mut scene = Scene::new();
        let pid = Pid(8);
        let files = Files::open(Path::new("."), &scene);
        assert_eq!((files.idle_seconds(), files.seconds(pid)), (2, 20));
        files.switched();
        assert!(!files.take_request(false));
        assert!(!files.take_request(true));
        files.switched();
        files.switched();
        assert!(files.take_request(true));
        assert!(!files.take_request(true));
        files.save();
        assert!(files.take_request(false));
        scene
            .settings
            .insert((Pid::NIL, IDLE.into()), Value::Int(5));
        scene
            .settings
            .insert((Pid::NIL, INTERVAL.into()), Value::Int(10));
        scene
            .workspaces
            .insert(pid, lince_scene::Workspace::new(pid, "Main", 0));
        scene
            .settings
            .insert((pid, INTERVAL.into()), Value::Int(30));
        let files = Files::open(Path::new("."), &scene);
        assert_eq!(files.idle_seconds(), 5);
        assert_eq!(files.seconds(Pid(9)), 10);
        assert_eq!(files.seconds(pid), 30);
    }

    #[test]
    fn recover_old_limits_once_and_refuse_invalid_limits() {
        use lince_scene::{NewWorkspace, Workspace};
        let temp = tempfile::tempdir().unwrap();
        let pid = Pid(8);
        let file = temp.path().join("workspaces/8/workspace.toml");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut scene = Scene::new();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: Workspace::new(pid, "Main", 0),
                settings: vec![],
            })))
            .unwrap();
        let mut clean = scene.clone();
        let defaults = saved(&clean, pid, clean.workspaces[&pid].physics);
        for op in migrate(temp.path(), &clean, pid) {
            clean.apply(&op).unwrap();
        }
        assert_eq!(saved(&clean, pid, clean.workspaces[&pid].physics), defaults);
        std::fs::write(&file, "[rules]\npaused=true\nmax_pending=9\n").unwrap();
        assert!(migrate(temp.path(), &clean, pid).is_empty());
        for op in migrate(temp.path(), &scene, pid) {
            scene.apply(&op).unwrap();
        }
        let config = Config::from_saved(saved(&scene, pid, scene.workspaces[&pid].physics));
        assert!(config.rules.paused);
        assert_eq!(config.dynamics().pending_limit, 9);
        assert!(!config.dynamics().physics);
        std::fs::write(&file, "[rules]\nmax_pending=250").unwrap();
        assert!(migrate(temp.path(), &scene, pid).is_empty());
        assert!(legacy(temp.path(), pid).is_err());
        assert!(Change::Pending(0).apply(config).is_err());
        assert!(Change::Repeats(17).apply(config).is_err());
    }
}
