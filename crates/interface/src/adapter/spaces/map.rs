mod feed;
mod locate;
mod navigation;
pub(crate) mod view;
use super::super::{
    Adapter,
    runs::{Outcome, RunCtx},
};
use crate::bus::{MutationId, Progress, Reply};
use engine::file_grants::{GrantToken, Scope};
use lince_map::{Settings, TileStore, pack};
use lince_spaces::map::{Draft, PREFIX, Request, Snapshot, Source};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone)]
pub(crate) struct Maps {
    cache: Option<PathBuf>,
    navigation: Arc<tokio::sync::Mutex<Option<navigation::Service>>>,
    provider_changed: tokio::sync::watch::Sender<u64>,
    revision: tokio::sync::watch::Sender<u64>,
    renderers: Arc<tokio::sync::Semaphore>,
    state: Arc<tokio::sync::Mutex<Option<State>>>,
}

impl std::fmt::Debug for Maps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Maps")
            .field("revision", &*self.revision.borrow())
            .finish_non_exhaustive()
    }
}
struct State {
    settings: Settings,
    store: Arc<TileStore>,
    revision: u64,
    warning: Option<String>,
}
impl State {
    fn snapshot(&self) -> Snapshot {
        let s = &self.settings;
        let names = std::iter::once(&s.local_directory)
            .chain(&s.archives)
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let preset = Settings::browsing();
        Snapshot {
            revision: self.revision,
            names,
            warning: self.warning.clone(),
            preset: (preset.server, preset.dataset_version),
            draft: Draft {
                directory: (!s.local_directory.as_os_str().is_empty()).then_some(Source::Saved(0)),
                archives: (1..=s.archives.len()).map(Source::Saved).collect(),
                server: s.server.clone(),
                version: s.dataset_version.clone(),
                zoom: s.max_zoom,
                storage: s.storage_megabytes,
                online: s.online,
            },
        }
    }
}
fn load(cache: &Path) -> Result<State, String> {
    let path = cache.join("settings.json");
    let loaded = (|| match std::fs::File::open(path) {
        Ok(f) => {
            let mut buf = vec![];
            f.take(65_537)
                .read_to_end(&mut buf)
                .map_err(|e| e.to_string())?;
            if buf.len() > 65536 {
                return Err("Map settings exceed their size limit".into());
            }
            serde_json::from_slice::<Settings>(&buf).map_err(|e| e.to_string())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut s = Settings::browsing();
            if let Some(dir) = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|p| p.join("maps")))
            {
                if dir.join("tiles").is_dir() {
                    s.local_directory = dir.join("tiles")
                }
                if let Ok(entries) = std::fs::read_dir(dir) {
                    s.archives = entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.extension().is_some_and(|s| s == "pmtiles"))
                        .take(16)
                        .collect();
                    s.archives.sort();
                }
            }
            Ok(s)
        }
        Err(e) => Err(e.to_string()),
    })()
    .and_then(|s| TileStore::new(s.clone(), cache).map(|store| (s, store)));
    let (settings, store, warning) = match loaded {
        Ok((s, store)) => (s, store, None),
        Err(e) => {
            let s = Settings::default();
            let store = TileStore::new(s.clone(), cache)?;
            (s, store, Some(e))
        }
    };
    Ok(State {
        settings,
        store,
        revision: 1,
        warning,
    })
}

struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

async fn source(
    engine: &engine::Engine,
    source: Source,
    old: &Settings,
    archive: bool,
    managed: &Path,
    quota: u64,
    cancel: &Cancel,
    progress: &Arc<pack::InstallProgress>,
) -> Result<PathBuf, String> {
    match source {
        Source::Saved(i) => if archive {
            i.checked_sub(1).and_then(|i| old.archives.get(i)).cloned()
        } else {
            (i == 0 && !old.local_directory.as_os_str().is_empty())
                .then(|| old.local_directory.clone())
        }
        .ok_or("Unknown saved map source".into()),
        Source::Pack { grant, .. } => {
            let token = grant
                .strip_prefix("file:")
                .and_then(GrantToken::parse)
                .ok_or("Choose a map pack folder")?;
            let granted = engine
                .file_grants
                .grant(token)
                .filter(|g| g.scope == Scope::Folder)
                .ok_or("Map folder grant expired")?;
            let installed = pack::install(
                granted.path,
                managed.to_owned(),
                quota,
                cancel.0.clone(),
                progress.clone(),
            )
            .await?;
            tokio::task::spawn_blocking(move || {
                let manifest = pack::manifest(&installed)?;
                match (archive, manifest.format) {
                    (true, pack::Format::Pmtiles) => manifest
                        .files
                        .first()
                        .map(|f| installed.join(&f.path))
                        .ok_or_else(|| "Map archive is missing".into()),
                    (false, pack::Format::Directory) => Ok(installed),
                    _ => Err("Choose a pack of the requested format".into()),
                }
            })
            .await
            .map_err(|e| e.to_string())?
        }
    }
}
impl Maps {
    pub(in crate::adapter) fn new(base: Option<PathBuf>) -> Self {
        Self {
            navigation: Default::default(),
            provider_changed: tokio::sync::watch::channel(1).0,
            cache: base.map(|p| p.join("maps")),
            state: Default::default(),
            revision: tokio::sync::watch::channel(1).0,
            renderers: Arc::new(tokio::sync::Semaphore::new(2)),
        }
    }
    async fn loaded(&self) -> Result<tokio::sync::MutexGuard<'_, Option<State>>, Arc<str>> {
        let cache = self.cache.as_ref().ok_or("Map storage unavailable")?;
        let mut slot = self.state.lock().await;
        if slot.is_none() {
            let dir = cache.clone();
            *slot = Some(
                tokio::task::spawn_blocking(move || load(&dir))
                    .await
                    .map_err(|e| e.to_string())??,
            );
        }
        Ok(slot)
    }
    pub(crate) fn changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.revision.subscribe()
    }
    pub(crate) async fn configure(&self, online: bool, limit: Option<u64>) -> Result<(), Arc<str>> {
        let cache = self.cache.as_ref().ok_or("Map storage unavailable")?;
        let mut slot = self.loaded().await?;
        let state = slot.as_mut().ok_or("Map storage unavailable")?;
        let mut settings = state.settings.clone();
        settings.online = online;
        if let Some(limit) = limit {
            settings.storage_megabytes = limit;
        }
        if settings == state.settings {
            return Ok(());
        }
        let next = settings.clone();
        let dir = cache.clone();
        let store = tokio::task::spawn_blocking(move || TileStore::new(next, dir))
            .await
            .map_err(|e| e.to_string())??;
        settings.save_atomic(&cache.join("settings.json"))?;
        state.settings = settings;
        state.store = store;
        state.revision += 1;
        self.revision.send_replace(state.revision);
        Ok(())
    }

    async fn execute(&self, engine: Arc<engine::Engine>, req: Request, ctx: RunCtx) -> Outcome {
        let cache = self.cache.as_ref().ok_or("Map storage unavailable")?;
        let mut slot = self.loaded().await?;
        let state = slot.as_mut().ok_or("Map storage unavailable")?;
        if let Request::Save { revision, draft } = req {
            if revision != state.revision {
                return Err("Map settings changed; reload before saving".into());
            }
            if draft.archives.len() > 16 {
                return Err("At most 16 archives".into());
            }
            let mut settings = Settings {
                server: draft.server,
                dataset_version: draft.version,
                max_zoom: draft.zoom,
                storage_megabytes: draft.storage,
                online: draft.online,
                ..Default::default()
            };
            settings.validate()?;
            let cancel = Cancel(Arc::new(AtomicBool::new(false)));
            let bytes = Arc::new(pack::InstallProgress::default());
            let managed = cache.join("packs");
            let quota = settings.storage_megabytes * 1024 * 1024;
            let store = {
                let work = async {
                    if let Some(src) = draft.directory {
                        settings.local_directory = source(
                            &engine,
                            src,
                            &state.settings,
                            false,
                            &managed,
                            quota,
                            &cancel,
                            &bytes,
                        )
                        .await?;
                    }
                    for src in draft.archives {
                        let path = source(
                            &engine,
                            src,
                            &state.settings,
                            true,
                            &managed,
                            quota,
                            &cancel,
                            &bytes,
                        )
                        .await?;
                        if !settings.archives.contains(&path) {
                            settings.archives.push(path);
                        }
                    }
                    let s = settings.clone();
                    let dir = cache.clone();
                    let store = tokio::task::spawn_blocking(move || TileStore::new(s, dir))
                        .await
                        .map_err(|e| e.to_string())??;
                    store.validate_sources().await?;
                    Ok::<_, String>(store)
                };
                tokio::pin!(work);
                loop {
                    tokio::select! {res=&mut work=>break res?,_=tokio::time::sleep(Duration::from_millis(120))=>{
                        let done=bytes.copied.load(Ordering::Relaxed);let total=bytes.total.load(Ordering::Relaxed);
                        ctx.progress(Progress{done,total,note:Some(format!("Checking map sources · {done} / {total} bytes").into()),partial:None});
                    }}
                }
            };
            if ctx.stopped() {
                return Err("Map import cancelled".into());
            }
            settings.save_atomic(&cache.join("settings.json"))?;
            state.settings = settings;
            state.store = store;
            state.warning = None;
            state.revision += 1;
            self.revision.send_replace(state.revision);
        }
        Ok(Some(Reply::new(Arc::new(state.snapshot()))))
    }
}
impl Adapter {
    pub(in crate::adapter) fn map_run(&mut self, id: MutationId, spec: &str) -> bool {
        if let Some(body) = spec.strip_prefix(lince_spaces::map::navigation::PREFIX) {
            let req = if body.len() <= 65536 {
                serde_json::from_str(body).map_err(|e| e.to_string())
            } else {
                Err("Map provider request too large".into())
            };
            let engine = self.runtime.engine.clone();
            let maps = self.maps.clone();
            self.runs.start(id, false, move |ctx| {
                Box::pin(async move { maps.navigate(engine, req?, ctx).await })
            });
            return true;
        }
        if let Some(body) = spec.strip_prefix(lince_spaces::map::castle::VIEW) {
            let req = if body.len() <= 2 * 1024 * 1024 {
                serde_json::from_str(body).map_err(|e| e.to_string())
            } else {
                Err("Map request is too large".into())
            };
            let maps = self.maps.clone();
            let engine = self.runtime.engine.clone();
            let device = !super::super::lock(&self.interner).is_practice();
            self.runs.start(id, false, move |ctx| {
                Box::pin(async move { maps.view(engine, req?, device, ctx).await })
            });
            return true;
        }
        let Some(body) = spec.strip_prefix(PREFIX) else {
            return false;
        };
        let request = if body.len() <= 65536 {
            serde_json::from_str::<Request>(body).map_err(|e| e.to_string())
        } else {
            Err("Map request is too large".into())
        };
        let maps = self.maps.clone();
        let engine = self.runtime.engine.clone();
        self.runs.start(id, false, move |ctx| {
            Box::pin(async move { maps.execute(engine, request?, ctx).await })
        });
        true
    }
}
