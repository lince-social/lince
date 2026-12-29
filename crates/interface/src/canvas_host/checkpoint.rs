mod capture;
pub(crate) mod inspection;
#[cfg(test)]
pub(crate) mod roundtrip;

#[cfg(test)]
pub(crate) fn record_for_test(scene: &Scene, pid: Pid) -> Result<(u64, Definition), String> {
    capture::changed(scene, |id| pid == id)?
        .into_iter()
        .find(|(id, _, _)| *id == pid)
        .map(|(_, workspace, record)| (workspace, record))
        .ok_or_else(|| "Missing checkpoint workspace.".into())
}
pub(crate) mod fragment;

use super::{api, snapshot, uid};
use crate::private;
use api::declaration::{Definition, MAX_SOURCE, Project};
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

const WATCH: Duration = Duration::from_secs(1);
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
    poster: Option<lince_content::jobs::Poster>,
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
        poster,
        status: Default::default(),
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
    let limit = if name.ends_with(".base") {
        Project::MAX_BYTES * 2 + 4096
    } else {
        MAX_SOURCE
    };
    let file = match private::read(dir, name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let metadata = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(io::Error::other(
                "Choose a private workspace file without hard links.",
            ));
        }
    }
    if !metadata.is_file() {
        return Err(io::Error::other("Expected a regular workspace file."));
    }
    let mut text = String::new();
    file.take((limit + 1) as u64).read_to_string(&mut text)?;
    if text.len() > limit {
        return Err(io::Error::other("Workspace file is too large."));
    }
    Ok(Some(text))
}

#[cfg(unix)]
type Stamp = (i64, u64, i64, u64, i64, u64);
#[cfg(unix)]
fn stamp(dir: &File, name: &str) -> Option<Stamp> {
    use rustix::fs::{AtFlags, FileType, statat};
    let stat = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile || stat.st_nlink != 1 {
        return None;
    }
    Some((
        stat.st_mtime as i64,
        stat.st_mtime_nsec as u64,
        stat.st_size as i64,
        stat.st_ino as u64,
        stat.st_ctime as i64,
        stat.st_ctime_nsec as u64,
    ))
}

#[cfg(not(unix))]
type Stamp = (SystemTime, u64);
#[cfg(not(unix))]
fn stamp(dir: &File, name: &str) -> Option<Stamp> {
    let meta = private::read(dir, name).ok()?.metadata().ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn replace(dir: &File, name: &str, expected: Option<&str>, source: &str) -> io::Result<()> {
    publish(dir, name, expected, source, || Ok(()))
}

fn publish(
    dir: &File,
    name: &str,
    expected: Option<&str>,
    source: &str,
    verify: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let temp = format!(".{}.tmp", Pid::generate().ulid());
    private::replace_checked(
        dir,
        name,
        &temp,
        |file| file.write_all(source.as_bytes()),
        || {
            verify()?;
            if read(dir, name)?.as_deref() != expected {
                return Err(io::Error::other(
                    "Workspace file changed before replacement.",
                ));
            }
            Ok(())
        },
    )
}

struct Cached {
    name: String,
    definition: Definition,
    project: Project,
    digest: String,
    stamps: BTreeMap<String, Stamp>,
    baseline: Stamp,
    directory: Option<SystemTime>,
    authored: bool,
    split: bool,
}

struct Files {
    folder: std::path::PathBuf,
    root: File,
    recovery: File,
    cache: BTreeMap<Pid, Cached>,
    parts: api::declaration::PartCache,
    split: std::collections::BTreeSet<Pid>,
}

fn unchanged(dir: &File, files: &BTreeMap<String, String>) -> io::Result<()> {
    for (name, text) in files {
        if read(dir, name)?.as_ref() != Some(text) {
            return Err(io::Error::other(
                "A workspace part changed. Review the complete project.",
            ));
        }
    }
    Ok(())
}

impl Files {
    fn open(data: &Path) -> io::Result<Self> {
        let root = private::create(&private::root(data)?, "workspaces", false)?;
        let recovery = private::create(&root, ".accepted", false)?;
        Ok(Self {
            folder: data.join("workspaces"),
            root,
            recovery,
            cache: Default::default(),
            parts: Default::default(),
            split: Default::default(),
        })
    }

    fn renamed(&self, pid: Pid) -> io::Result<Option<String>> {
        let mut remaining = 128 * 1024 * 1024usize;
        let expected = uid("r", pid);
        let mut found = None;
        let mut count = 0;
        for entry in std::fs::read_dir(&self.folder)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !Project::renamed(&name) || !entry.file_type()?.is_file() {
                continue;
            }
            count += 1;
            if count > 256 {
                return Err(io::Error::other("Too many renamed workspace files."));
            }
            let Some(source) = read(&self.root, &name)? else {
                continue;
            };
            remaining = remaining
                .checked_sub(source.len())
                .ok_or_else(|| io::Error::other("Renamed workspace files exceed 128 MiB."))?;
            if Project::root_uid(&source).is_ok_and(|id| id == expected)
                && found.replace(name).is_some()
            {
                return Err(io::Error::other(
                    "Multiple workspace files have this identity.",
                ));
            }
        }
        Ok(found)
    }

    fn fresh(&self, pid: Pid, cached: &Cached) -> bool {
        (cached.directory.is_none()
            || self.root.metadata().and_then(|m| m.modified()).ok() == cached.directory)
            && stamp(&self.recovery, &format!("{}.base", pid.ulid())) == Some(cached.baseline)
            && cached
                .stamps
                .iter()
                .all(|(name, last)| stamp(&self.root, name) == Some(*last))
    }

    fn changed(&self) -> bool {
        self.cache.iter().any(|(pid, c)| !self.fresh(*pid, c))
    }

    fn checkpoint(
        &mut self,
        pid: Pid,
        mut live: Definition,
        mut apply: impl FnMut(&Definition, &Definition, &Definition) -> io::Result<bool>,
    ) -> io::Result<()> {
        let canonical = format!("Workspace-{}.lingua", pid.ulid());
        let mut name = canonical.clone();
        let base = format!("{}.base", pid.ulid());
        let split = self.split.contains(&pid);
        if let Some(cached) = self.cache.get(&pid)
            && self.fresh(pid, cached)
        {
            live.description.clone_from(&cached.definition.description);
            if live == cached.definition && split == cached.split {
                return Ok(());
            }
        }
        let baseline = read(&self.recovery, &base)?;
        if baseline.is_none() && self.cache.contains_key(&pid) {
            return Err(io::Error::other(
                "The workspace recovery baseline is missing.",
            ));
        }
        let mut disk = read(&self.root, &name)?;
        if baseline.is_some() && disk.is_none() {
            name = self
                .renamed(pid)?
                .ok_or_else(|| io::Error::other("Workspace file is missing. Saving is paused."))?;
            disk = Some(read(&self.root, &name)?.ok_or(io::ErrorKind::NotFound)?);
        } else if baseline
            .as_ref()
            .is_some_and(|raw| raw.starts_with("{\"name\":"))
            && self.renamed(pid)?.is_some()
        {
            return Err(io::Error::other(
                "Multiple workspace files have this identity.",
            ));
        }
        let mut original = None;
        let mut preserve = false;
        let mut authored = false;
        if let Some(cached) = self.cache.get(&pid)
            && disk.as_ref() == Some(&cached.project.root)
            && baseline
                .as_ref()
                .is_some_and(|v| nucleus::fact::sha256_hex(v.as_bytes()) == cached.digest)
            && self.fresh(pid, cached)
        {
            live.description.clone_from(&cached.definition.description);
            authored = cached.authored;
            original = Some(cached.project.clone());
        } else if let Some(raw) = disk.as_ref() {
            let (project, incoming) = self.parts.read(raw.clone(), |path| {
                if !path.starts_with(&format!("Part-{}-", pid.ulid())) {
                    return Err("This part belongs to a different workspace.".into());
                }
                read(&self.root, path)
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "Missing workspace part.".into())
            })
            .map_err(io::Error::other)?;
            if incoming.uid != live.uid {
                return Err(io::Error::other("Workspace identity changed."));
            }
            match &baseline {
                None if incoming != live => {
                    return Err(io::Error::other(
                        "An unrecognized workspace file requires review.",
                    ));
                }
                None => (),
                Some(accepted) => {
                    let (previous_name, previous) =
                        Project::baseline(accepted).map_err(io::Error::other)?;
                    if previous_name.as_ref().unwrap_or(&canonical) != &name && previous != project
                    {
                        return Err(io::Error::other(
                            "The file moved and changed. Restore the accepted file before renaming it.",
                        ));
                    }
                    let old = if let Some(cached) = self.cache.get(&pid)
                        && cached.project == previous
                    {
                        cached.definition.clone()
                    } else {
                        self.parts.definition(&previous).map_err(io::Error::other)?
                    };
                    if old.uid != live.uid {
                        return Err(io::Error::other("Workspace baseline identity changed."));
                    }
                    live.description.clone_from(&incoming.description);
                    if old != incoming && incoming != live && apply(&old, &live, &incoming)? {
                        live = incoming.clone();
                        preserve = true;
                    }
                }
            }
            preserve |= incoming == live
                && (split != project.parts.is_empty()
                    || !split && Project::requires_split(&live).map_err(io::Error::other)?
                    || live.layout.items.is_empty());
            authored = true;
            original = Some(project);
        }
        let output = if preserve {
            original
                .clone()
                .ok_or_else(|| io::Error::other("Missing workspace project."))?
        } else {
            let mut next = self.parts.render(&live, split).map_err(io::Error::other)?;
            if authored && let Some(previous) = original.as_ref() {
                authored = next.preserve_layout(previous).map_err(io::Error::other)?;
            }
            next
        };
        for (path, text) in &output.parts {
            match read(&self.root, path)? {
                None => replace(&self.root, path, None, text)?,
                Some(old) if &old == text => (),
                Some(_) => {
                    return Err(io::Error::other(
                        "A different workspace part already exists.",
                    ));
                }
            }
        }
        if disk.as_ref() != Some(&output.root) {
            publish(&self.root, &name, disk.as_deref(), &output.root, || {
                if let Some(old) = &original {
                    unchanged(&self.root, &old.parts)?;
                }
                unchanged(&self.root, &output.parts)
            })?;
        }
        let mut stamps = BTreeMap::new();
        for (path, text) in output
            .parts
            .iter()
            .chain(std::iter::once((&name, &output.root)))
        {
            let before = stamp(&self.root, path).ok_or(io::ErrorKind::NotFound)?;
            if read(&self.root, path)?.as_ref() != Some(text)
                || stamp(&self.root, path) != Some(before)
            {
                return Err(io::Error::other("Workspace changed during checkpoint."));
            }
            stamps.insert(path.clone(), before);
        }
        let raw = output.archive(&name).map_err(io::Error::other)?;
        if baseline.as_ref() != Some(&raw) {
            replace(&self.recovery, &base, baseline.as_deref(), &raw)?;
        }
        let baseline = stamp(&self.recovery, &base).ok_or(io::ErrorKind::NotFound)?;
        self.cache.insert(
            pid,
            Cached {
                authored,
                directory: (name != canonical)
                    .then(|| self.root.metadata()?.modified())
                    .transpose()?,
                name,
                definition: live,
                project: output,
                digest: nucleus::fact::sha256_hex(raw.as_bytes()),
                stamps,
                baseline,
                split,
            },
        );
        Ok(())
    }
}

struct Service {
    poster: Option<lince_content::jobs::Poster>,
    status: BTreeMap<Pid, Result<(), Arc<str>>>,
    sources: crate::workspace::config::Files,
    files: Files,
    reader: Sender,
    engine: Arc<Engine>,
    runtime: Handle,
    canvas: String,
}

#[derive(Default)]
struct Retry {
    after: Option<Instant>,
    delay: Duration,
}

impl Retry {
    fn failed(&mut self, now: Instant) {
        self.delay = (self.delay * 2).clamp(Duration::from_secs(2), Duration::from_secs(30));
        self.after = Some(now + self.delay);
    }
}

impl Service {
    fn run(mut self, stop: mpsc::Receiver<()>) {
        let mut covered = None;
        let mut last = self.reader.workspace_sequence();
        let mut quiet = Instant::now();
        let mut since = quiet;
        let mut check = quiet;
        let mut error = None;
        let mut published = BTreeMap::new();
        let mut retry = Retry::default();
        let mut due = true;
        loop {
            let closing = !due
                && !matches!(
                    stop.recv_timeout(Duration::from_millis(200)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                );
            let current = self.reader.workspace_sequence();
            let dirty = covered != Some(current);
            let requested = self.sources.take_request(dirty && retry.after.is_none());
            let now = Instant::now();
            if current != last {
                due |= dirty && self.reader.checkpoint_due(last, self.sources.on_move());
                if covered == Some(last) {
                    since = now;
                }
                last = current;
                quiet = now;
            }
            if !closing
                && !requested
                && let Some(after) = retry.after
            {
                if now < after {
                    due = false;
                    continue;
                }
                due = true;
            }
            if now.duration_since(check) >= WATCH {
                check = now;
                due = due || self.files.changed();
            }
            if closing
                || requested
                || due
                || dirty && self.elapsed(covered, now - quiet, now - since)
            {
                self.status.remove(&Pid::NIL);
                match self.pass(closing, covered) {
                    Ok(sequence) => {
                        error = None;
                        retry = Retry::default();
                        last = self.reader.workspace_sequence().min(sequence);
                        covered = Some(last);
                    }
                    Err(e) => {
                        retry.failed(Instant::now());
                        if !self.status.values().any(Result::is_err) {
                            self.status.insert(Pid::NIL, Err(e.to_string().into()));
                        }
                        if error.as_ref() != Some(&e.to_string()) {
                            eprintln!("Workspace checkpoint pending: {e}");
                            error = Some(e.to_string());
                        }
                    }
                }
                if self.status != published
                    && let Some(poster) = &self.poster
                {
                    published.clone_from(&self.status);
                    let status = published.clone();
                    poster.post(move |w| crate::workspace::config::report(w, status));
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

    fn elapsed(&self, covered: Option<u64>, quiet: Duration, since: Duration) -> bool {
        quiet.as_secs() >= self.sources.idle_seconds()
            || since.as_secs() >= 2
                && self.files.cache.keys().any(|&pid| {
                    covered.is_none_or(|last| self.reader.workspace_changed_since(pid, last))
                        && since.as_secs() >= self.sources.seconds(pid)
                })
    }

    fn pass(&mut self, closing: bool, covered: Option<u64>) -> io::Result<u64> {
        if self.reader.save_failed() {
            return Err(io::Error::other("Waiting for journal recovery."));
        }
        let (sequence, scene) = self
            .reader
            .read_persistent_version()
            .recv_timeout(TIMEOUT)
            .map_err(io::Error::other)?;
        if !self.reader.durable(sequence) {
            self.reader
                .flush_blocking(TIMEOUT)
                .map_err(|e| io::Error::other(format!("Journal flush failed: {e:?}")))?;
        }
        let definitions = capture::changed(&scene, |pid| {
            covered.is_none_or(|last| self.reader.workspace_changed_since(pid, last))
                || self
                    .files
                    .cache
                    .get(&pid)
                    .is_none_or(|cached| !self.files.fresh(pid, cached))
        })
        .map_err(io::Error::other)?;
        self.files.cache.retain(|pid, _| {
            scene.workspaces.contains_key(pid) && crate::trash::trashed_at(&scene, *pid).is_none()
        });
        self.files.split = definitions
            .iter()
            .filter_map(|(pid, _, _)| {
                matches!(
                    scene
                        .settings
                        .get(&(*pid, crate::workspace::config::SPLIT.into())),
                    Some(lince_scene::Value::Bool(true))
                )
                .then_some(*pid)
            })
            .collect();
        self.status
            .retain(|pid, _| self.files.cache.contains_key(pid));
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
            if result.is_ok()
                && let Some(cached) = self.files.cache.get(&pid)
            {
                let digest = if cached.project.parts.is_empty() {
                    Some(*blake3::hash(cached.project.root.as_bytes()).as_bytes())
                } else {
                    Some(nucleus::json::sha256(&cached.project).map_err(io::Error::other)?)
                };
                self.sources.track(pid, &cached.name, digest);
            }
            self.status.insert(
                pid,
                result
                    .as_ref()
                    .map(|_| ())
                    .map_err(|e| Arc::<str>::from(e.to_string())),
            );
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
            Mutation::SetEnvironment { .. }
            | Mutation::SetDynamics { .. }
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

    #[test]
    fn workspace_retry_waits_longer_after_each_failure_and_recovers_promptly() {
        let mut retry = Retry::default();
        let mut now = Instant::now();
        for seconds in [2, 4, 8, 16, 30, 30] {
            retry.failed(now);
            now += Duration::from_secs(seconds);
            assert_eq!(retry.after, Some(now));
        }
    }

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
    fn checkpoint_keeps_unrelated_handwritten_fields_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (scene, ws) = desk();
        let mut current = capture::definitions(&scene).unwrap().remove(0).2;
        let mut files = Files::open(dir.path()).unwrap();
        files
            .checkpoint(ws, current.clone(), |_, _, _| panic!())
            .unwrap();
        let source = dir.path().join("workspaces").join(&files.cache[&ws].name);
        let handwritten = fs::read_to_string(&source)
            .unwrap()
            .replace("app_id ", "app_id      ");
        assert!(handwritten.contains("app_id      "));
        fs::write(&source, &handwritten).unwrap();
        let mut files = Files::open(dir.path()).unwrap();
        files
            .checkpoint(ws, current.clone(), |_, _, _| panic!())
            .unwrap();
        for _ in 0..2 {
            current.layout.items[0].center[0] += 11.;
            files
                .checkpoint(ws, current.clone(), |_, _, _| panic!())
                .unwrap();
            let saved = fs::read_to_string(&source).unwrap();
            assert!(saved.contains("app_id      "));
            assert_eq!(Definition::parse(&saved).unwrap(), current);
        }
    }

    #[test]
    fn unchanged_workspaces_skip_component_projection() {
        let (mut scene, old) = desk();
        let new = Pid::generate();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: Workspace::new(new, "Empty desk", 1),
                settings: vec![],
            })))
            .unwrap();
        let item = scene.workspaces[&old].z_order[0];
        scene.settings.insert(
            (item, super::super::METADATA.into()),
            Value::Text("invalid".into()),
        );
        assert!(capture::definitions(&scene).is_err());
        let result = capture::changed(&scene, |pid| pid == new).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].0, new);
        assert_eq!(result[0].2.name, "Empty desk");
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
    fn an_omitted_private_target_does_not_become_an_unwired_button() {
        let (mut scene, _) = desk();
        let note = scene.placements.values().find(|p|matches!(&p.content,Content::Native{kind} if kind.as_ref()==crate::sands::EDITABLE)).unwrap().pid;
        scene.settings.insert(
            (note, crate::practice::KEY.into()),
            Value::Text("private".into()),
        );
        let definition = capture::definitions(&scene).unwrap().remove(0).2;
        let button = definition
            .layout
            .items
            .iter()
            .find(|p| p.kind == "square")
            .unwrap();
        assert!(button.target.is_none() && button.requires_owner);
        let source = definition.render().unwrap();
        assert!(!source.contains("Milk"));
        assert!(
            Definition::parse(&source)
                .unwrap()
                .copy(&nucleus::new_uid("request"))
                .is_err()
        );
    }

    #[test]
    fn copied_workspace_restores_native_content_local_controls_and_inert_programs() {
        use super::super::{View, apply, factories};
        let (mut scene, ws) = desk();
        let members = scene
            .placements
            .values()
            .filter(|p| p.workspace == ws && matches!(p.content, Content::Native { .. }))
            .map(|p| p.pid)
            .collect::<Vec<_>>();
        assert!(!members.is_empty());
        scene.workspaces.get_mut(&ws).unwrap().arrangement = lince_scene::Arrangement {
            mode: lince_scene::TileMode::Columns,
            gap: 18.0,
            columns: vec![lince_scene::TileColumn {
                width: lince_scene::WidthSpec::Half,
                tiles: vec![lince_scene::Tile {
                    height: lince_scene::HeightSpec::Auto(1.),
                    active: 0,
                    members: members.clone(),
                }],
            }],
            ..Default::default()
        };
        scene.settings.insert(
            (ws, crate::background::key::BACKGROUND.into()),
            lince_scene::Value::Int(0x123456),
        );
        let mut definition = capture::definitions(&scene).unwrap().remove(0).2;
        let button = definition
            .layout
            .items
            .iter()
            .find(|i| i.kind == "square")
            .unwrap()
            .id
            .clone();
        let note = definition
            .layout
            .items
            .iter_mut()
            .find(|i| i.kind == "editable-sand")
            .unwrap();
        note.visibility = Some(api::declaration::Visibility::Reveal {
            trigger: button,
            hide_ms: 500,
        });
        let mut index = snapshot::Index::new(&scene).unwrap();
        let view = View {
            output: 0,
            active: Some(ws),
            selected: Default::default(),
            locked: false,
        };
        let initial = snapshot::capture(&scene, &index, &view).unwrap();
        let mut state = api::State::new(initial.clone(), factories::registry()).unwrap();
        state
            .handle(&api::Request::Mutate {
                request_id: nucleus::new_uid("request"),
                expected_revision: 0,
                mutation: api::Mutation::CreateFrom {
                    source: definition.render().unwrap(),
                },
            })
            .unwrap();
        let changes = apply::plan(&scene, &mut index, &initial, &state.snapshot).unwrap();
        for op in changes.ops {
            scene.apply(&op).unwrap();
        }
        scene.check().unwrap();
        let copy = index.spaces[&state.snapshot.active_workspace];
        assert_ne!(copy, ws);
        let tiles = &scene.workspaces[&copy].arrangement;
        assert_eq!(tiles.mode, lince_scene::TileMode::Columns);
        assert_eq!(tiles.gap, 18.);
        let copied = &tiles.columns[0].tiles[0].members;
        assert_eq!(copied.len(), members.len());
        assert!(
            copied
                .iter()
                .all(|id| scene.placements[id].workspace == copy && !members.contains(id))
        );
        let items = scene
            .placements
            .values()
            .filter(|p| p.workspace == copy)
            .collect::<Vec<_>>();
        assert!(items.iter().any(
            |p| matches!(&p.content, Content::Program{app_id,command:None} if &**app_id=="firefox")
        ));
        let saved = capture::definitions(&scene)
            .unwrap()
            .into_iter()
            .find(|(pid, _, _)| *pid == copy)
            .unwrap()
            .2;
        let note = saved
            .layout
            .items
            .iter()
            .find(|i| i.kind == "editable-sand")
            .unwrap();
        let button = saved
            .layout
            .items
            .iter()
            .find(|i| i.kind == "square")
            .unwrap();
        assert_eq!(saved.layout.tokens["CanvasBackground"], "#123456");
        assert_eq!(note.state["areas"][0]["text"], "Milk");
        assert_eq!(button.target.as_ref(), Some(&note.id));
        assert_eq!(
            note.visibility,
            Some(api::declaration::Visibility::Reveal {
                trigger: button.id.clone(),
                hide_ms: 500
            })
        );
        assert_eq!(button.tokens.get("Padding").unwrap(), "8");
        assert!(saved.layout.rules.paused);
        assert_eq!(Definition::parse(&saved.render().unwrap()).unwrap(), saved);
    }

    #[test]
    fn a_renamed_definition_keeps_its_identity_after_restart_and_ambiguous_paths_pause() {
        let dir = tempfile::tempdir().unwrap();
        let (scene, pid) = desk();
        let mut live = capture::definitions(&scene).unwrap().remove(0).2;
        let mut files = Files::open(dir.path()).unwrap();
        let folder = dir.path().join("workspaces");
        let path = folder.join(format!("Workspace-{}.lingua", pid.ulid()));
        let renamed = folder.join("Workspace1.lingua");
        files
            .checkpoint(pid, live.clone(), |_, _, _| panic!())
            .unwrap();
        fs::rename(&path, &renamed).unwrap();
        let mut files = Files::open(dir.path()).unwrap();
        let saved = fs::read(&renamed).unwrap();
        let mut altered = live.clone();
        altered.name = "Unapproved change".into();
        fs::write(&renamed, altered.render().unwrap()).unwrap();
        assert!(
            files
                .checkpoint(pid, live.clone(), |_, _, _| panic!())
                .is_err()
        );
        fs::write(&renamed, saved).unwrap();
        files
            .checkpoint(pid, live.clone(), |_, _, _| panic!())
            .unwrap();
        assert_eq!(files.cache[&pid].name, "Workspace1.lingua");
        live.name = "Another name".into();
        files
            .checkpoint(pid, live.clone(), |_, _, _| panic!())
            .unwrap();
        assert!(!path.exists());
        let source = fs::read_to_string(&renamed).unwrap();
        assert_eq!(Definition::parse(&source).unwrap(), live);
        fs::copy(&renamed, folder.join("Duplicate.lingua")).unwrap();
        live.name = "Do not overwrite an ambiguous source".into();
        assert!(
            files
                .checkpoint(pid, live.clone(), |_, _, _| panic!())
                .is_err()
        );
        let mut files = Files::open(dir.path()).unwrap();
        assert!(files.checkpoint(pid, live, |_, _, _| panic!()).is_err());
        assert_eq!(fs::read_to_string(&renamed).unwrap(), source);
    }

    #[cfg(unix)]
    #[test]
    fn replacement_links_never_select_an_external_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let (scene, pid) = desk();
        let live = capture::definitions(&scene).unwrap().remove(0).2;
        let mut files = Files::open(dir.path()).unwrap();
        files
            .checkpoint(pid, live.clone(), |_, _, _| panic!())
            .unwrap();
        let path = dir.path().join("workspaces").join(&files.cache[&pid].name);
        let other = dir.path().join("outside");
        fs::rename(&path, &other).unwrap();
        let original = fs::read(&other).unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(
            files
                .checkpoint(pid, live.clone(), |_, _, _| panic!())
                .is_err()
        );
        fs::remove_file(&path).unwrap();
        fs::hard_link(&other, &path).unwrap();
        assert!(files.checkpoint(pid, live, |_, _, _| panic!()).is_err());
        assert_eq!(fs::read(other).unwrap(), original);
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
    fn split_is_atomic_preserves_external_part_changes_and_combines_after_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let (scene, pid) = desk();
        let live = capture::definitions(&scene).unwrap().remove(0).2;
        let mut files = Files::open(dir.path()).unwrap();
        files.split.insert(pid);
        files
            .checkpoint(pid, live.clone(), |_, _, _| unreachable!())
            .unwrap();
        let folder = dir.path().join("workspaces");
        let manifest = folder.join(format!("Workspace-{}.lingua", pid.ulid()));
        let root = fs::read_to_string(&manifest).unwrap();
        let (project, loaded) = Project::read(root.clone(), |name| {
            Ok(fs::read_to_string(folder.join(name)).unwrap())
        })
        .unwrap();
        assert_eq!(loaded, live);
        assert_eq!(project.parts.len(), 2);
        let (name, raw) = project.parts.first_key_value().unwrap();
        let path = folder.join(name);
        fs::write(&path, "partial").unwrap();
        assert!(files.changed());
        assert!(
            files
                .checkpoint(pid, live.clone(), |_, _, _| panic!("partial set"))
                .is_err()
        );
        assert_eq!(fs::read_to_string(&manifest).unwrap(), root);
        assert_eq!(fs::read_to_string(&path).unwrap(), "partial");
        fs::write(&path, raw).unwrap();
        let mut reopened = Files::open(dir.path()).unwrap();
        reopened
            .checkpoint(pid, live.clone(), |_, _, _| unreachable!())
            .unwrap();
        assert_eq!(
            Definition::parse(&fs::read_to_string(&manifest).unwrap()).unwrap(),
            live
        );
        assert!(!reopened.changed());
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
