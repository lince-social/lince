//! Media requests run in the Cell that owns the placement, including its recording library.
pub(crate) mod library;
mod resource;
pub(crate) use library::valid_path;
mod calls;
mod recording;
mod signal;
mod speech;
mod tiles;
mod video;
use super::{
    Adapter,
    runs::{Outcome, RunCtx},
};
use crate::{
    bus::{MutationId, Reply},
    media::devices,
};
use lince_media_components::{Library as Listing, PREFIX, Request};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub(super) struct Service {
    base: Option<PathBuf>,
    gate: Arc<tokio::sync::Mutex<()>>,
}

impl Service {
    pub(super) fn new(base: Option<PathBuf>) -> Self {
        Self {
            base,
            gate: Default::default(),
        }
    }

    async fn library<T: Send + 'static>(
        &self,
        work: impl FnOnce(library::Library) -> Result<T, String> + Send + 'static,
    ) -> Result<T, Arc<str>> {
        let dir = self
            .base
            .clone()
            .ok_or("No recordings directory in this Cell")?;
        let guard = self.gate.clone().lock_owned().await;
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            work(library::Library::open(&dir)?)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(Into::into)
    }

    async fn run(
        &self,
        op: Request,
        physical: bool,
        ctx: RunCtx,
        cell: cell::CellRuntime,
        attachment: Option<(String, usize)>,
    ) -> Outcome {
        let engine = cell.engine.clone();
        let (selected, message) = match op {
            Request::Cameras => {
                if !physical {
                    return Err("Physical cameras are unavailable in practice".into());
                }
                let list = tokio::task::spawn_blocking(|| devices::cameras().list())
                    .await
                    .map_err(|e| e.to_string())??;
                return Ok(Some(Reply::new(
                    list.into_iter()
                        .map(|d| (d.index, d.name))
                        .collect::<Vec<_>>(),
                )));
            }
            Request::Camera(index) => {
                if !physical {
                    return Err("Physical cameras are unavailable in practice".into());
                }
                let camera = devices::cameras()
                    .camera(index)
                    .map_err(|e| e.to_string())?;
                return Ok(Some(Reply::new(camera)));
            }
            Request::Resource { json, download } => {
                return resource::inspect(engine, json, download, physical).await;
            }
            Request::Speech(op) => return speech::run(op, cell, physical, ctx).await,
            Request::Video(settings) => {
                return video::play(engine, settings, attachment, physical, ctx).await;
            }
            Request::Configure {
                signal: source,
                kind,
                url,
            } => return signal::configure(&engine, source, kind, url, physical).await,
            Request::Library => (None, "Recordings refreshed".to_owned()),
            Request::Record { name, microphone } => {
                let path = library::recording_path(&name);
                let clip = recording::record(physical, microphone, &ctx).await?;
                let target = path.clone();
                self.library(move |lib| lib.save_recording(&target, &clip))
                    .await?;
                (Some(path.clone()), format!("Saved {path}"))
            }
            Request::Apply { path, effects } => {
                let target = path.clone();
                self.library(move |lib| lib.apply(&target, effects)).await?;
                (Some(path.clone()), format!("Saved effects to {path}"))
            }
            Request::Preview {
                path,
                effects,
                gain,
            } => {
                if !gain.is_finite()
                    || !(0.0..=1.0).contains(&gain)
                    || effects.is_some_and(|fx| !fx.valid())
                {
                    return Err("Invalid playback settings".into());
                }
                let clip = self
                    .library(move |lib| {
                        let mut clip = lib.read(&path, effects.is_some())?;
                        if let Some(fx) = effects {
                            clip.samples = fx.process(&clip.samples, clip.rate);
                        }
                        Ok(lince_av::audio::Clip {
                            rate: clip.rate,
                            samples: clip.samples.into(),
                        })
                    })
                    .await?;
                return play_clip(clip, gain, &ctx).await;
            }
        };
        let paths = self.library(|lib| lib.list()).await?;
        Ok(Some(Reply::new(Listing {
            paths,
            selected,
            message,
        })))
    }
}

struct Playing(lince_av::audio::ClipHandle);
impl Drop for Playing {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// The same output mixes local and sample clips. Only the library that supplied the bytes
/// depends on the Cell. Acquire no input device while playing a clip.
async fn play_clip(clip: lince_av::audio::Clip, gain: f32, ctx: &RunCtx) -> Outcome {
    use lince_media_components::practice::{PlaybackStarted, PlaybackStopped};
    let audio = devices::audio()?;
    let mut output = devices::watch_output();
    let initial_failures = output.borrow().failures;
    let (done, mut ended) = tokio::sync::oneshot::channel();
    let handle = audio
        .mixer()
        .play(
            clip,
            gain,
            Some(Box::new(move |played| {
                let _ = done.send(played);
            })),
        )
        .map_err(|e| e.to_string())?;
    let playing = Playing(handle.clone());
    let started = Reply::new(PlaybackStarted(Arc::new(move || handle.stop())));
    let mut announced = false;
    loop {
        let state = output.borrow_and_update().clone();
        if state.failures != initial_failures || state.error.is_some() {
            return Err(state
                .error
                .or(state.last_failure)
                .unwrap_or_else(|| "Speaker output failed".into())
                .into());
        }
        if state.open && !announced {
            announced = true;
            ctx.progress(crate::bus::Progress {
                partial: Some(started.clone()),
                note: Some("Playing recording".into()),
                ..Default::default()
            });
        }
        tokio::select! {
            biased;
            changed=output.changed()=>{changed.map_err(|_|"Speaker output stopped")?;}
            result=&mut ended=>{
                let completed=result.map_err(|_|"Sound output ended before the clip finished")?;
                let state=output.borrow().clone();
                if state.failures!=initial_failures || state.error.is_some() {
                    return Err(state.error.or(state.last_failure).unwrap_or_else(||"Speaker output failed".into()).into());
                }
                if !announced && !state.open {return Err("No speaker output accepted this recording".into());}
                drop(playing);
                return Ok(Some(if completed {started} else {Reply::new(PlaybackStopped)}));
            }
        }
    }
}

impl Adapter {
    pub(super) fn media_run(&mut self, id: MutationId, spec: &str) -> bool {
        if let Some(body) = spec.strip_prefix("media.call ") {
            let who = (|| -> Result<_, String> {
                let ids = super::lock(&self.interner);
                if ids.is_practice() {
                    return Err(
                        "Live calls and hardware devices are unavailable in practice".into(),
                    );
                }
                if body.len() > 4096 {
                    return Err("Call request is too large".into());
                }
                let start: Option<lince_media_components::calls::Start> =
                    serde_json::from_str(body).map_err(|e| e.to_string())?;
                start
                    .map(|s| {
                        let thread = ids.uid(s.thread).ok_or("Unknown call thread")?;
                        let row = ids.uid(s.person).ok_or("Choose a Person")?;
                        let (_, person) = super::boards::calls::person_of(row)
                            .ok_or("Choose a Person from this call")?;
                        let inputs = s.inputs.as_ref().map(|_| s.reviewed()).transpose()?;
                        Ok((thread.to_string(), person.to_owned(), s.intent, inputs))
                    })
                    .transpose()
            })();
            let engine = self.runtime.engine.clone();
            self.runs.start(id, false, move |ctx| {
                Box::pin(async move { calls::run(engine, who?, ctx).await })
            });
            return true;
        }
        let Some(body) = spec.strip_prefix(PREFIX) else {
            return false;
        };
        let service = self.media.clone();
        let physical = !super::lock(&self.interner).is_practice();
        let op = if body.len() <= 16_384 {
            serde_json::from_str(body).map_err(|e| e.to_string())
        } else {
            Err("Media request is too large".into())
        };
        let attachment = match &op {
            Ok(Request::Video(settings)) => {
                super::boards::attachment(&settings.source).and_then(|(record, index)| {
                    super::lock(&self.interner)
                        .uid(record)
                        .map(|uid| (uid.to_string(), index))
                })
            }
            _ => None,
        };
        let cell = self.runtime.clone();
        self.runs.start(id, false, move |ctx| {
            Box::pin(async move { service.run(op?, physical, ctx, cell, attachment).await })
        });
        true
    }
}
