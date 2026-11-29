//! Private, editable settings for one workspace. File operations are serialized
//! off the Content thread. A failed read or save disables its Dynamics until reload.
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use lince_content::{jobs::Poster, reactive::RtExt, world::World};
use lince_scene::{Pid, SceneOp, WorkspaceValue};
use rustix::fs::{AtFlags, CWD, Mode, OFlags, mkdirat, openat, renameat, unlinkat};
use serde::{Deserialize, Serialize};

use super::Shared;

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    pub paused: bool,
    pub max_pending: u8,
    pub max_repeats: u8,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            paused: false,
            max_pending: 64,
            max_repeats: 4,
        }
    }
}

impl Rules {
    fn validate(self) -> io::Result<()> {
        if (1..=64).contains(&self.max_pending) && (2..=16).contains(&self.max_repeats) {
            Ok(())
        } else {
            Err(io::Error::other("invalid rule processing limits"))
        }
    }
}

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
    pub fn new(physics: bool) -> Self {
        Self {
            physics: Physics { enabled: physics },
            ..Self::default()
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

const FILE: &str = "workspace.toml";
const TEMP: &str = "workspace.toml.tmp";

fn folder(pid: Pid) -> String {
    if pid.0 <= u128::from(u64::MAX) {
        pid.0.to_string()
    } else {
        pid.to_string()
    }
}

// Keep the workspace directory open throughout. Replacing an ancestor with a link
// between read and rename cannot redirect either operation.
fn directory(root: &Path, pid: Pid) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut dir = openat(CWD, root, flags, Mode::empty())?;
    for name in ["workspaces", folder(pid).as_str()] {
        match mkdirat(&dir, name, Mode::RWXU) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(error) => return Err(error.into()),
        }
        dir = openat(&dir, name, flags, Mode::empty())?;
    }
    Ok(dir.into())
}

fn save(dir: &File, config: Config) -> io::Result<()> {
    config.rules.validate()?;
    let text = toml::to_string_pretty(&config).map_err(io::Error::other)?;
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut temp = File::from(openat(dir, TEMP, flags, Mode::RUSR | Mode::WUSR)?);
    let result = (|| {
        temp.write_all(text.as_bytes())?;
        temp.sync_all()?;
        renameat(dir, TEMP, dir, FILE)?;
        dir.sync_all()
    })();
    if result.is_err() {
        let _ = unlinkat(dir, TEMP, AtFlags::empty());
    }
    result
}

fn load(dir: &File, fallback: Config) -> io::Result<Config> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = match openat(dir, FILE, flags, Mode::empty()) {
        Ok(fd) => File::from(fd),
        Err(rustix::io::Errno::NOENT) => {
            save(dir, fallback)?;
            return Ok(fallback);
        }
        Err(e) => return Err(e.into()),
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(
            "workspace settings must be a regular file",
        ));
    }
    let mut text = String::new();
    file.take(8193).read_to_string(&mut text)?;
    if text.len() > 8192 {
        return Err(io::Error::other("workspace settings exceed 8 KiB"));
    }
    let config: Config = toml::from_str(&text).map_err(io::Error::other)?;
    config.rules.validate()?;
    Ok(config)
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
        cfg.rules.validate()?;
        Ok(cfg)
    }

    fn file(self, root: &Path, pid: Pid, fallback: Config) -> io::Result<Config> {
        let dir = directory(root, pid)?;
        let current = load(&dir, fallback)?;
        let new = self.apply(current)?;
        if new != current {
            save(&dir, new)?;
        }
        Ok(new)
    }
}

struct Work {
    pid: Pid,
    fallback: Config,
    change: Change,
    poster: Poster,
}

#[derive(Debug, Clone)]
pub struct Files {
    root: PathBuf,
    tx: mpsc::Sender<Work>,
}

impl Files {
    pub fn open(root: &Path) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Work>();
        let base = root.to_owned();
        std::thread::Builder::new()
            .name("workspace-settings".into())
            .spawn(move || {
                for work in rx {
                    let result = work.change.file(&base, work.pid, work.fallback);
                    work.poster.post(move |w| finish(w, work.pid, result));
                }
            })?;
        Ok(Self {
            root: root.to_owned(),
            tx,
        })
    }

    pub fn path(&self, pid: Pid) -> Arc<str> {
        self.root
            .join("workspaces")
            .join(folder(pid))
            .join(FILE)
            .display()
            .to_string()
            .into()
    }
}

pub fn request(w: &mut World, sh: &Shared, pid: Pid, change: Change) {
    let (files, config) = {
        let mut feed = sh.feed.borrow_mut();
        let files = feed.config_files.clone();
        let Some(space) = feed.workspaces.iter_mut().find(|s| s.pid == pid) else {
            return;
        };
        space.config_requested = true;
        (files, space.config)
    };
    if let Some(files) = files
        && !crate::lesson::temporary_workspace(w, pid)
    {
        if files
            .tx
            .send(Work {
                pid,
                fallback: config,
                change,
                poster: w.poster(),
            })
            .is_err()
        {
            finish(
                w,
                pid,
                Err(io::Error::other("workspace settings worker stopped")),
            );
        }
    } else {
        finish(w, pid, change.apply(config));
    }
}

fn finish(w: &mut World, pid: Pid, result: io::Result<Config>) {
    let Some(sh) = w.ext::<Shared>() else { return };
    let mut feed = sh.feed.borrow_mut();
    let path = feed.config_files.as_ref().map(|f| f.path(pid));
    let Some(workspace) = feed.workspaces.iter_mut().find(|s| s.pid == pid) else {
        return;
    };
    let config = match result {
        Ok(config) => {
            workspace.config_error = None;
            config
        }
        Err(e) => {
            workspace.config_error = Some(
                format!(
                    "Physics is off and rules are paused. Could not read or save {}: {e}",
                    path.as_deref().unwrap_or("workspace settings")
                )
                .into(),
            );
            Config::inactive()
        }
    };
    // The file is authoritative. The scene also keeps the physics setting for
    // its other consumers and for scenes created before workspace files existed.
    if workspace.physics != config.physics.enabled {
        workspace.physics = config.physics.enabled;
        sh.adder.record(vec![SceneOp::SetWorkspace {
            pid,
            value: WorkspaceValue::Physics(config.physics.enabled),
        }]);
    }
    workspace.config = config;
    if let Some(report) = w.ext::<Report>() {
        w.notify(report.changed.id);
    }
    sh.adder.workspace_dynamics(pid, config.dynamics());
    if feed.active == pid {
        feed.show_config();
        w.set(sh.tools.model().settings, feed.settings.clone());
    }
}

/// The rule controls use the same file as the physics switch. Each write changes only
/// its own key, even when another request or a manual edit intervenes.
#[derive(Debug)]
struct Report {
    changed: lince_content::reactive::Signal<()>,
}

pub fn install(w: &mut World) {
    let Some(installed) = w.ext::<crate::insight::Installed>() else {
        return;
    };
    let report = std::rc::Rc::new(Report {
        changed: w.signal(()),
    });
    installed.insight.set_rules(report.clone());
    w.set_ext(report);
}

impl lince_tools_insight::influence::Rules for Report {
    fn settings(&self, w: &mut World, canvas: u8) -> lince_tools_insight::influence::RuleSettings {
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
        lince_tools_insight::influence::RuleSettings {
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
    ) -> Option<std::rc::Rc<lince_tools_insight::influence::Evaluation>> {
        // No evaluation has been delivered until the Stage publishes DynContentEvent::Influence.
        None
    }

    fn change(
        &self,
        w: &mut World,
        canvas: u8,
        change: lince_tools_insight::influence::RuleChange,
    ) {
        use lince_tools_insight::influence::RuleChange;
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
            // Area controls are only offered for an Area in a delivered evaluation.
            _ => return,
        };
        request(w, &sh, pid, change);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn manual_edits_survive_toggles_and_bad_input_stays_in_place() {
        let temp = tempfile::tempdir().unwrap();
        let pid = Pid(8);
        let file = temp.path().join("workspaces/8/workspace.toml");
        let run = |c: Change| c.file(temp.path(), pid, Config::new(false));
        assert!(!run(Change::Reload).unwrap().physics.enabled);
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::write(&file, "[rules]\npaused=true\nmax_pending=9\n").unwrap();
        let config = run(Change::Physics(true)).unwrap();
        assert!(config.rules.paused);
        assert_eq!(config.dynamics().pending_limit, 9);
        assert!(!config.dynamics().physics);
        std::fs::write(&file, "[physics]\nenabeld = true").unwrap();
        assert!(run(Change::Physics(false)).is_err());
        assert!(std::fs::read_to_string(&file).unwrap().contains("enabeld"));
        std::fs::remove_file(&file).unwrap();
        symlink("outside", &file).unwrap();
        assert!(run(Change::Reload).is_err());
        assert!(!file.with_file_name("outside").exists());
    }
}
