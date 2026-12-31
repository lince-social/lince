use super::{Cancel, Maps, Outcome, Progress, Reply, RunCtx};
use engine::file_grants::{Grant, GrantToken, Mode, Scope};
use lince_map::navigation::{Geocoder, Provider, Router, Settings};
use lince_spaces::map::navigation::{Answer, Command};
use std::{
    path::{Component, Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
pub(super) struct Service {
    settings: Settings,
    provider: Arc<Provider>,
    revision: u64,
}
fn load(path: &Path) -> Result<Service, String> {
    let settings = match std::fs::metadata(path) {
        Ok(_) => Settings::load(path)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(e) => return Err(e.to_string()),
    };
    Ok(Service {
        provider: Arc::new(Provider::new(settings.clone())?),
        settings,
        revision: 1,
    })
}
fn grant(engine: &engine::Engine, s: &str, scope: Scope) -> Result<Grant, String> {
    let token = s
        .strip_prefix("file:")
        .and_then(GrantToken::parse)
        .ok_or("Choose a local source first")?;
    engine
        .file_grants
        .grant(token)
        .filter(|g| g.scope == scope)
        .ok_or_else(|| "File grant expired".into())
}
impl Maps {
    pub(crate) async fn itinerary(
        &self,
        stops: &[lince_map::Coordinate],
    ) -> Result<(Vec<lince_map::Coordinate>, String), String> {
        if !(2..=66).contains(&stops.len()) {
            return Err("Choose a disclosed itinerary".into());
        }
        let path = self
            .cache
            .as_ref()
            .ok_or("Map storage unavailable")?
            .join("navigation.json");
        let mut slot = self.navigation.lock().await;
        if slot.is_none() {
            *slot = Some(
                tokio::task::spawn_blocking(move || load(&path))
                    .await
                    .map_err(|e| e.to_string())??,
            );
        }
        let service = slot.as_ref().ok_or("Map navigation unavailable")?;
        let provider = service.provider.clone();
        let rev = service.revision;
        drop(slot);
        let mut points = vec![];
        let mut start = 0;
        let mut credits = String::new();
        while start + 1 < stops.len() {
            let end = (start + 32).min(stops.len());
            let part = provider
                .route(
                    &stops[start..end],
                    lince_map::navigation::Mode::Driving,
                    chrono::Utc::now().timestamp(),
                )
                .await?;
            part.validate()?;
            if self
                .navigation
                .lock()
                .await
                .as_ref()
                .is_none_or(|s| s.revision != rev)
            {
                return Err("Routing settings changed".into());
            }
            credits = part.credits;
            if points.len() + part.points.len() > 50000 {
                return Err("Route exceeds the map limit".into());
            }
            if !points.is_empty() && points.last() != part.points.first() {
                return Err("Provider returned disconnected legs".into());
            }
            points.extend(part.points.into_iter().skip(usize::from(start != 0)));
            start = end - 1;
        }
        Ok((points, credits))
    }

    pub(super) async fn navigate(
        &self,
        engine: Arc<engine::Engine>,
        command: Command,
        ctx: RunCtx,
    ) -> Outcome {
        let path = self
            .cache
            .as_ref()
            .ok_or("Map storage unavailable")?
            .join("navigation.json");
        let mut slot = self.navigation.lock().await;
        if slot.is_none() {
            let path = path.clone();
            *slot = Some(
                tokio::task::spawn_blocking(move || load(&path))
                    .await
                    .map_err(|e| e.to_string())??,
            );
        }
        let service = slot.as_mut().ok_or("Map navigation unavailable")?;
        let settings = |s: &Service| Answer::Settings {
            revision: s.revision,
            settings: s.settings.clone(),
        };
        let answer = match command {
            Command::Load => settings(service),
            Command::Save {
                revision,
                geocoder,
                router,
                credits,
                online,
                interval,
                index,
                clear_index,
            } => {
                if revision != service.revision {
                    return Err("Provider settings changed. Reload before saving.".into());
                }
                let places = match index {
                    Some(s) => grant(&engine, &s, Scope::File)?.path,
                    None if clear_index => PathBuf::new(),
                    None => service.settings.places.clone(),
                };
                let update = Settings {
                    places,
                    geocoder,
                    router,
                    credits,
                    online,
                    minimum_interval_ms: interval,
                };
                let provider = Provider::new(update.clone())?;
                update.save_atomic(&path)?;
                *service = Service {
                    settings: update,
                    provider: Arc::new(provider),
                    revision: revision + 1,
                };
                settings(service)
            }
            command => {
                let provider = service.provider.clone();
                let mut changes = self.provider_changed.subscribe();
                drop(slot);
                let work = async {
                    match command {
                        Command::Search(q) => Ok(Answer::Places(provider.search(&q).await?)),
                        Command::Reverse(pt) => {
                            if !pt.valid() {
                                return Err("Invalid map point".into());
                            }
                            Ok(Answer::Places(vec![provider.reverse(pt).await?]))
                        }
                        Command::Route { start, end, mode } => {
                            if !start.valid() || !end.valid() {
                                return Err("Invalid route endpoints".into());
                            }
                            Ok(Answer::Route(
                                provider
                                    .route(&[start, end], mode, chrono::Utc::now().timestamp())
                                    .await?,
                            ))
                        }
                        Command::Region {
                            definition,
                            parent,
                            name,
                        } => {
                            let folder = grant(&engine, &parent, Scope::Folder)?;
                            if folder.mode != Mode::ReadWrite {
                                return Err("Choose a writable output folder".into());
                            }
                            if name.is_empty()
                                || name.len() > 128
                                || name.contains(['/', '\\'])
                                || !matches!(
                                    Path::new(&name).components().collect::<Vec<_>>().as_slice(),
                                    [Component::Normal(_)]
                                )
                            {
                                return Err("Choose one new output directory name".into());
                            }
                            let store = self.store().await?;
                            let cancel = Cancel(Default::default());
                            let progress = Arc::<lince_map::region::Progress>::default();
                            let job = lince_map::region::prepare(
                                store,
                                definition,
                                folder.path.join(&name),
                                cancel.0.clone(),
                                progress.clone(),
                            );
                            tokio::pin!(job);
                            let mut tick = tokio::time::interval(Duration::from_millis(150));
                            loop {
                                tokio::select! {
                                    result=&mut job=>{let manifest=result?;break Ok(Answer::Region(format!("Prepared and pinned {name} · {} files · {} · {}",manifest.files.len(),manifest.credits,lince_map::region_cover::cost_card(&manifest))));},
                                    _=tick.tick()=>{let done=progress.completed.load(Ordering::Relaxed);let total=progress.total.load(Ordering::Relaxed);let bytes=progress.bytes.load(Ordering::Relaxed);ctx.progress(Progress{done,total,note:Some(format!("Preparing region · {done}/{total} tiles · {bytes} bytes").into()),partial:None});}
                                }
                            }
                        }
                        _ => Err("Invalid map navigation request".into()),
                    }
                };
                return tokio::select! {result=work=>result.map(|ans|Some(Reply::new(ans))),_=changes.changed()=>Err("Provider settings changed. Retry the lookup.".into())};
            }
        };
        if matches!(&answer,Answer::Settings{revision,..} if *revision!=*self.provider_changed.borrow())
        {
            self.provider_changed.send_replace(service.revision);
        }
        Ok(Some(Reply::new(answer)))
    }
}
