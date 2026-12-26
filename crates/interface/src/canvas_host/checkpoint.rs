mod capture;

use super::{api, snapshot, uid};
use crate::private;
use api::declaration::{Definition, MAX_SOURCE};
use engine::{Engine, actions::Action};
use lince_journal::Sender;
use lince_scene::{Content, Pid, Scene};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};
use tokio::runtime::Handle;

const QUIET: Duration = Duration::from_secs(1);
const MAX_LAG: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) struct Worker {
    end: mpsc::Sender<()>,
    closed: mpsc::Receiver<()>,
}

impl Worker {
    pub fn finish(self) {
        let _ = self.end.send(());
        if self.closed.recv_timeout(Duration::from_secs(5)).is_err() {
            eprintln!("Workspace checkpoint still pending. Recovery will retry.");
        }
    }
}

pub(crate) fn start(
    data: &Path,
    runtime: Handle,
    engine: Arc<Engine>,
    home: Pid,
    reader: Option<Sender>,
    sources: crate::workspace::config::Files,
) -> Option<Worker> {
    let reader = reader?;
    let files = match Files::open(data) {
        Ok(files) => files,
        Err(e) => {
            eprintln!("Could not open workspace files: {e}");
            return None;
        }
    };
    let root = data.join("workspaces");
    if let Err(e) = root
        .canonicalize()
        .map_err(io::Error::other)
        .and_then(|root| {
            engine
                .reserve_workspace_root(&root)
                .map_err(io::Error::other)
        })
    {
        eprintln!("Could not reserve workspace directory: {e}");
        return None;
    }
    let (end, stop) = mpsc::channel();
    let (done, closed) = mpsc::channel();
    let service = Service {
        sources,
        files,
        reader,
        runtime,
        engine,
        canvas: uid("canvas", home),
    };
    match thread::Builder::new()
        .name("workspace-files".into())
        .spawn(move || {
            service.run(stop);
            let _ = done.send(());
        }) {
        Ok(_) => Some(Worker { end, closed }),
        Err(e) => {
            eprintln!("Could not start workspace checkpoints: {e}");
            None
        }
    }
}

fn read(dir: &File, name: &str) -> io::Result<Option<String>> {
    let file = match private::read(dir, name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular workspace file."));
    }
    let mut text = String::new();
    file.take((MAX_SOURCE + 1) as u64)
        .read_to_string(&mut text)?;
    if text.len() > MAX_SOURCE {
        return Err(io::Error::other("Workspace file is too large."));
    }
    Ok(Some(text))
}

fn stamp(dir: &File, name: &str) -> Option<(SystemTime, u64)> {
    let meta = private::read(dir, name).ok()?.metadata().ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn replace(dir: &File, name: &str, expected: Option<&str>, source: &str) -> io::Result<()> {
    let temp = format!(".{}.tmp", Pid::generate().ulid());
    private::replace_checked(
        dir,
        name,
        &temp,
        |file| file.write_all(source.as_bytes()),
        || {
            if read(dir, name)?.as_deref() != expected {
                return Err(io::Error::other(
                    "Workspace file changed before replacement.",
                ));
            }
            Ok(())
        },
    )
}

struct Files {
    root: File,
    recovery: File,
    observed: BTreeMap<String, (SystemTime, u64)>,
    cache: BTreeMap<String, (String, Definition)>,
}

impl Files {
    fn open(data: &Path) -> io::Result<Self> {
        let root = private::create(&private::root(data)?, "workspaces", false)?;
        let recovery = private::create(&root, ".accepted", false)?;
        Ok(Self {
            root,
            recovery,
            observed: BTreeMap::new(),
            cache: BTreeMap::new(),
        })
    }

    fn changed(&self) -> bool {
        self.observed
            .iter()
            .any(|(name, last)| stamp(&self.root, name).as_ref() != Some(last))
    }

    fn checkpoint(
        &mut self,
        pid: Pid,
        mut live: Definition,
        mut apply: impl FnMut(&Definition, &Definition, &Definition) -> io::Result<bool>,
    ) -> io::Result<()> {
        let name = format!("Workspace-{}.lingua", pid.ulid());
        let base = format!("{}.base", pid.ulid());
        let baseline = read(&self.recovery, &base)?;
        let disk = read(&self.root, &name)?;
        let mut expected = disk.as_deref();
        let mut source = None;
        let mut did_apply = false;
        match (baseline.as_deref(), disk.as_deref()) {
            (None, None) => {}
            (None, Some(text)) => {
                if Definition::parse(text).map_err(io::Error::other)? != live {
                    return Err(io::Error::other(
                        "An unrecognized workspace file requires review.",
                    ));
                }
            }
            (Some(_), None) => {
                return Err(io::Error::other(
                    "Workspace file is missing. Saving is paused.",
                ));
            }
            (Some(accepted), Some(text)) => {
                let old = match self.cache.get(&name) {
                    Some((raw, definition)) if raw == accepted => definition.clone(),
                    _ => Definition::parse(accepted).map_err(io::Error::other)?,
                };
                if old.uid != live.uid {
                    return Err(io::Error::other("Workspace baseline identity changed."));
                }
                live.description.clone_from(&old.description);
                let mut saved = old;
                if text != accepted {
                    let incoming = Definition::parse(text).map_err(io::Error::other)?;
                    did_apply = apply(&saved, &live, &incoming)?;
                    live.description.clone_from(&incoming.description);
                    saved = incoming;
                }
                if !did_apply && saved == live {
                    if accepted != text {
                        replace(&self.recovery, &base, Some(accepted), text)?;
                    }
                    self.cache.insert(name.clone(), (text.to_owned(), live));
                    if let Some(stamp) = stamp(&self.root, &name) {
                        self.observed.insert(name, stamp);
                    }
                    return Ok(());
                }
                if did_apply {
                    source = Some(text.to_owned());
                    live = saved;
                }
            }
        }
        let output = match source {
            Some(output) => output,
            None => live.render().map_err(io::Error::other)?,
        };
        if expected != Some(&output) {
            replace(&self.root, &name, expected, &output)?;
            expected = Some(&output);
        }
        if read(&self.root, &name)?.as_deref() != expected {
            return Err(io::Error::other("Workspace changed during checkpoint."));
        }
        replace(&self.recovery, &base, baseline.as_deref(), &output)?;
        self.cache.insert(name.clone(), (output, live));
        if let Some(stamp) = stamp(&self.root, &name) {
            self.observed.insert(name, stamp);
        }
        Ok(())
    }
}

struct Service {
    sources: crate::workspace::config::Files,
    files: Files,
    reader: Sender,
    engine: Arc<Engine>,
    runtime: Handle,
    canvas: String,
}

impl Service {
    fn run(mut self, stop: mpsc::Receiver<()>) {
        let mut covered = None;
        let mut last = self.reader.sequence();
        let mut quiet = Instant::now();
        let mut since = quiet;
        let mut check = quiet;
        let mut error = None;
        let mut due = true;
        loop {
            let closing = !due
                && !matches!(
                    stop.recv_timeout(Duration::from_millis(200)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                );
            due |= self.sources.take_request();
            let current = self.reader.sequence();
            if current != last {
                if covered == Some(last) {
                    since = Instant::now();
                }
                last = current;
                quiet = Instant::now();
            }
            if check.elapsed() >= QUIET {
                check = Instant::now();
                due |= self.files.changed();
            }
            if closing
                || due
                || covered != Some(current)
                    && (quiet.elapsed() >= QUIET || since.elapsed() >= MAX_LAG)
            {
                match self.pass(closing) {
                    Ok(seq) => {
                        error = None;
                        covered = Some(seq);
                    }
                    Err(e) => {
                        if error.as_ref() != Some(&e.to_string()) {
                            eprintln!("Workspace checkpoint pending: {e}");
                            error = Some(e.to_string());
                        }
                        covered = None;
                    }
                }
                quiet = Instant::now();
                since = quiet;
                due = false;
            }
            if closing {
                return;
            }
        }
    }

    fn pass(&mut self, closing: bool) -> io::Result<u64> {
        let (sequence, scene) = self
            .reader
            .read_version()
            .recv_timeout(TIMEOUT)
            .map_err(io::Error::other)?;
        self.reader
            .flush_blocking(TIMEOUT)
            .map_err(|e| io::Error::other(format!("Journal flush failed: {e:?}")))?;
        let definitions = capture::definitions(&scene).map_err(io::Error::other)?;
        let mut failure = None;
        for (pid, workspace, definition) in definitions {
            let result = self
                .files
                .checkpoint(pid, definition, |old, live, incoming| {
                    if closing {
                        return Err(io::Error::other("Pending external edit."));
                    }
                    let action = |request| {
                        self.runtime
                            .block_on(self.engine.act(
                                Action::Canvas {
                                    canvas: Some(self.canvas.clone()),
                                    request,
                                },
                                None,
                            ))
                            .map_err(|e| io::Error::other(e.to_string()))?
                            .data
                            .ok_or_else(|| io::Error::other("Missing Canvas response."))
                    };
                    let reply = action(api::Request::Inspect {
                        workspace: Some(workspace),
                        selected_only: false,
                        offset: 0,
                        limit: 1,
                    })?;
                    let snapshot = &reply["snapshot"];
                    if snapshot["active_workspace"].as_u64() != Some(workspace)
                        || self.reader.sequence() != sequence
                    {
                        return Err(io::Error::other(
                            "Open the unchanged workspace before applying file edits.",
                        ));
                    }
                    let revision = snapshot["revision"]
                        .as_u64()
                        .ok_or_else(|| io::Error::other("Missing Canvas revision."))?;
                    let Some(request) = old
                        .external_edit(live, incoming, workspace, revision)
                        .map_err(io::Error::other)?
                    else {
                        return Ok(false);
                    };
                    safe_edit(&scene, pid, &request)?;
                    let reply = action(request)?;
                    if reply["receipt"]["persistence"] != "saved" {
                        return Err(io::Error::other("Waiting for the workspace journal."));
                    }
                    Ok(true)
                });
            if let Err(e) = result {
                failure = Some(e);
            }
        }
        match failure {
            Some(e) => Err(e),
            None => Ok(sequence),
        }
    }
}

fn safe_edit(scene: &Scene, ws: Pid, request: &api::Request) -> io::Result<()> {
    use api::Mutation;
    let api::Request::Mutate { mutation, .. } = request else {
        return Err(io::Error::other("Expected a layout edit."));
    };
    let index = snapshot::Index::new(scene).map_err(io::Error::other)?;
    for member in mutation.operations() {
        let id = match member {
            Mutation::Move { placement, .. } | Mutation::Resize { placement, .. } => {
                if scene
                    .placements
                    .values()
                    .any(|p| p.workspace == ws && matches!(p.content, Content::Area))
                {
                    return Err(io::Error::other("Area crossings require review."));
                }
                placement
            }
            Mutation::SetToken {
                placement: Some(placement),
                ..
            }
            | Mutation::SetSetting { placement, .. } => placement,
            Mutation::SetDynamics { .. }
            | Mutation::RenameWorkspace { .. }
            | Mutation::SetTheme { .. }
            | Mutation::DefineTheme { .. }
            | Mutation::SetToken {
                placement: None, ..
            } => continue,
            _ => {
                return Err(io::Error::other(
                    "This workspace operation requires review.",
                ));
            }
        };
        if index
            .items
            .get(id)
            .and_then(|pid| scene.placements.get(pid))
            .is_none_or(|p| {
                p.workspace != ws
                    || snapshot::protected(scene, p)
                    || p.room.is_some()
                    || !matches!(p.content, Content::Native { .. })
            })
        {
            return Err(io::Error::other("Managed placements require review."));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{
        NewPlacement, NewWorkspace, Placement, SceneOp, Value, Workspace, WorldPos, ZAt,
    };
    use std::fs;

    fn desk() -> (Scene, Pid) {
        let mut scene = Scene::new();
        let ws = Pid::generate();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: Workspace::new(ws, "Project desk", 0),
                settings: vec![],
            })))
            .unwrap();
        let note = Pid::generate();
        for (pid, content, settings) in [
            (
                note,
                Content::Native {
                    kind: crate::sands::EDITABLE.into(),
                },
                vec![
                    (
                        crate::sands::key::AREAS.into(),
                        Value::Text(r#"[{"text":"Milk"}]"#.into()),
                    ),
                    ("private.draft".into(), Value::Text("draft-secret".into())),
                ],
            ),
            (
                Pid::generate(),
                Content::Native {
                    kind: crate::sands::SQUARE.into(),
                },
                vec![
                    (crate::sands::key::LOCAL_TARGET.into(), Value::Pid(note)),
                    (
                        crate::theme::ITEM_KEY.into(),
                        Value::Text(r#"{"Padding":{"Number":8.0}}"#.into()),
                    ),
                ],
            ),
            (
                Pid::generate(),
                Content::Program {
                    app_id: "firefox".into(),
                    command: Some("never-start-me".into()),
                },
                vec![],
            ),
        ] {
            scene
                .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                    placement: Placement::new(
                        pid,
                        ws,
                        content,
                        WorldPos::from_units([20., 30., 0.]),
                        [100., 90.],
                    ),
                    area: None,
                    settings,
                    at: ZAt::Top,
                })))
                .unwrap();
        }
        (scene, ws)
    }

    #[test]
    fn checkpoints_omit_launch_commands_and_private_drafts_and_ignore_navigation() {
        let (mut scene, ws) = desk();
        let current = capture::definitions(&scene).unwrap().remove(0).2;
        let text = current.render().unwrap();
        for word in ["firefox", "Milk", "Padding", "target"] {
            assert!(text.contains(word));
        }
        for word in ["never-start-me", "draft-secret"] {
            assert!(!text.contains(word));
        }
        assert_eq!(Definition::parse(&text).unwrap(), current);
        scene.workspaces.get_mut(&ws).unwrap().cameras.flat.zoom = 2.;
        assert_eq!(capture::definitions(&scene).unwrap()[0].2, current);
    }

    #[test]
    fn unchanged_missing_malformed_and_unrecognized_files_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let (scene, pid) = desk();
        let live = capture::definitions(&scene).unwrap().remove(0).2;
        let mut files = Files::open(dir.path()).unwrap();
        let path = dir
            .path()
            .join("workspaces")
            .join(format!("Workspace-{}.lingua", pid.ulid()));
        let save = |files: &mut Files| {
            files.checkpoint(pid, live.clone(), |_, _, _| panic!("must not import"))
        };
        fs::write(&path, "unfamiliar").unwrap();
        assert!(save(&mut files).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "unfamiliar");
        fs::remove_file(&path).unwrap();
        save(&mut files).unwrap();
        let written = path.metadata().unwrap().modified().unwrap();
        assert!(!files.changed());
        save(&mut files).unwrap();
        assert_eq!(written, path.metadata().unwrap().modified().unwrap());
        fs::write(&path, "malformed").unwrap();
        let mut reopened = Files::open(dir.path()).unwrap();
        assert!(save(&mut reopened).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "malformed");
        fs::remove_file(&path).unwrap();
        assert!(save(&mut reopened).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn conflicting_file_change_retains_both_versions_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (scene, pid) = desk();
        let live = capture::definitions(&scene).unwrap().remove(0).2;
        let mut files = Files::open(dir.path()).unwrap();
        files
            .checkpoint(pid, live.clone(), |_, _, _| unreachable!())
            .unwrap();
        let path = dir
            .path()
            .join("workspaces")
            .join(format!("Workspace-{}.lingua", pid.ulid()));
        let mut file = live.clone();
        file.layout.items[0].center[0] = 333.;
        let source = file.render().unwrap();
        fs::write(&path, &source).unwrap();
        let mut reopened = Files::open(dir.path()).unwrap();
        let mut moved = live.clone();
        moved.layout.items[0].center[0] = 555.;
        assert!(
            reopened
                .checkpoint(pid, moved, |base, current, incoming| {
                    base.external_edit(current, incoming, 1, 1)
                        .map(|edit| edit.is_some())
                        .map_err(io::Error::other)
                })
                .is_err()
        );
        assert_eq!(fs::read_to_string(path).unwrap(), source);
    }
}
