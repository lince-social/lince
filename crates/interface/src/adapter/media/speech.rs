use super::super::fiote::{SpeechInput, encode_speech};
use super::{Outcome, RunCtx, devices};
use crate::bus::{Progress, Reply};
use cell::speech::{Host, Mode, Request, Service, Status};
use lince_media_components::{
    Finish,
    speech::{Answer, Endpoint, Inputs, Operation},
};
use std::{sync::Arc, time::Duration};

fn endpoint(settings: &cell::speech::endpoint::Settings) -> Endpoint {
    Endpoint {
        url: settings.url.clone(),
        model: settings.model.clone(),
        allow_cloud: settings.allow_cloud,
        requires_key: settings.requires_key,
    }
}
struct Active {
    id: String,
    host: Arc<Host>,
    done: bool,
}
impl Drop for Active {
    fn drop(&mut self) {
        if !self.done
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let id = self.id.clone();
            let host = self.host.clone();
            runtime.spawn(async move {
                let _ = host.handle(Request::Cancel { job: id }).await;
            });
        }
    }
}

async fn call(host: &Host, request: Request) -> Result<Status, Arc<str>> {
    tokio::time::timeout(Duration::from_secs(120), host.handle(request))
        .await
        .map_err(|_| "Speech service timed out")?
        .map_err(Into::into)
}

async fn wait(
    job: &mut Active,
    mut status: Status,
    ctx: &RunCtx,
    setup: bool,
) -> Result<Status, Arc<str>> {
    loop {
        let entry = status
            .job
            .as_ref()
            .filter(|j| j.id == job.id)
            .ok_or("Speech operation was replaced")?;
        if !entry.pending {
            job.done = true;
            if let Some(error) = &entry.error {
                return Err(error.clone().into());
            }
            return Ok(status);
        }
        let p = if setup {
            let model = status.local.as_ref();
            let done = model.map_or(0, |m| m.acquired_bytes);
            let total = model.map_or(0, |m| m.required_bytes);
            Progress {
                done,
                total,
                note: Some(format!("Installing speech model · {done} / {total} bytes").into()),
                ..Default::default()
            }
        } else {
            Progress {
                note: Some("Transcribing…".into()),
                ..Default::default()
            }
        };
        ctx.progress(p);
        tokio::time::sleep(Duration::from_millis(250)).await;
        status = call(
            &job.host,
            Request::Poll {
                job: job.id.clone(),
            },
        )
        .await?;
    }
}

pub(super) async fn run(
    op: Operation,
    cell: cell::CellRuntime,
    physical: bool,
    ctx: RunCtx,
) -> Outcome {
    let host = cell.speech.ok_or("Speech is unavailable in this Cell")?;
    let mut transcript = None;
    let status = match op {
        Operation::Inspect => call(&host, Request::Inspect).await?,
        Operation::Inputs => {
            if !physical {
                return Err("Hardware microphones are unavailable in practice".into());
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            devices::audio()?.devices(move |d| {
                let _ = tx.send(d.inputs);
            });
            let inputs = rx.await.map_err(|_| "Microphone listing stopped")??;
            return Ok(Some(Reply::new(Inputs(inputs))));
        }
        Operation::Mode(endpoint) => {
            if !physical && endpoint {
                return Err("Transcription endpoints are unavailable in practice".into());
            }
            call(
                &host,
                Request::SelectMode {
                    mode: if endpoint {
                        Mode::Endpoint
                    } else {
                        Mode::Local
                    },
                },
            )
            .await?
        }
        Operation::Select(model) => {
            let model = cell::speech::ModelId::ALL
                .into_iter()
                .find(|m| format!("{m:?}") == model)
                .ok_or("Unknown local speech model")?;
            call(&host, Request::SelectLocal { model }).await?
        }
        Operation::Install(source) => {
            if !physical {
                return Err("Model installation is unavailable in practice".into());
            }
            let source = source
                .map(|s| {
                    let token = s
                        .strip_prefix("file:")
                        .and_then(engine::file_grants::GrantToken::parse)
                        .ok_or("Choose a model file or folder")?;
                    cell.engine
                        .file_grants
                        .grant(token)
                        .map(|g| g.path)
                        .ok_or("Model grant expired")
                })
                .transpose()?;
            let mut job = Active {
                id: nucleus::new_uid("speech"),
                host: host.clone(),
                done: false,
            };
            let status = call(
                &host,
                Request::InstallLocal {
                    job: job.id.clone(),
                    source,
                },
            )
            .await?;
            wait(&mut job, status, &ctx, true).await?
        }
        Operation::Configure(settings, token) => {
            if !physical {
                return Err("Transcription endpoints are unavailable in practice".into());
            }
            let credential = token
                .map(|id| crate::media::credential::take(&id))
                .transpose()?;
            let settings = cell::speech::endpoint::Settings {
                url: settings.url,
                model: settings.model,
                requires_key: settings.requires_key,
                allow_cloud: settings.allow_cloud,
            };
            call(
                &host,
                Request::ConfigureEndpoint {
                    settings,
                    credential,
                },
            )
            .await?
        }
        Operation::Dictate {
            microphone,
            endpoint: draft,
        } => {
            if !physical {
                return Err("Hardware dictation is unavailable in practice".into());
            }
            let status = call(&host, Request::Inspect).await?;
            if !status.ready {
                return Err(status.detail.into());
            }
            let frozen = if status.mode == Mode::Endpoint {
                let saved = status
                    .endpoint
                    .ok_or("Configure the transcription endpoint first")?;
                if draft.as_ref() != Some(&endpoint(&saved)) {
                    return Err("Inspect or save the endpoint before recording".into());
                }
                Some(saved)
            } else {
                None
            };
            ctx.progress(Progress {
                note: Some("Preparing microphone…".into()),
                ..Default::default()
            });
            let audio = devices::audio()?;
            let mut input = SpeechInput::open_for(&audio, microphone, "Dictation")?;
            let mut samples = input.ready().await?;
            let stop = Arc::new(tokio::sync::Notify::new());
            let trigger = stop.clone();
            let finish = Reply::new(Finish(Arc::new(move || trigger.notify_one())));
            let mut last = None;
            while samples.len() < 1_920_000 {
                let sec = (samples.len() / 16_000) as u64;
                if last != Some(sec) {
                    ctx.progress(Progress {
                        done: sec,
                        total: 120,
                        note: Some(format!("Recording speech · {sec} / 120 s").into()),
                        partial: Some(finish.clone()),
                    });
                    last = Some(sec);
                }
                tokio::select! {
                    _ = stop.notified() => break,
                    more = input.next() => {
                        let more = more?;
                        let room = 1_920_000 - samples.len();
                        samples.extend_from_slice(&more[..more.len().min(room)]);
                    }
                }
            }
            drop(input);
            let audio = cell::FioteSecret(
                tokio::task::spawn_blocking(move || encode_speech(&samples))
                    .await
                    .map_err(|e| e.to_string())??,
            );
            let mut job = Active {
                id: nucleus::new_uid("speech"),
                host: host.clone(),
                done: false,
            };
            let id = job.id.clone();
            let req = match frozen {
                Some(settings) => Request::StartEndpoint {
                    settings,
                    audio,
                    job: id,
                },
                None => Request::StartLocal { audio, job: id },
            };
            let status = call(&host, req).await?;
            let status = wait(&mut job, status, &ctx, false).await?;
            transcript = status.job.as_ref().and_then(|j| j.text.clone());
            status
        }
    };
    let detail = if transcript.is_some() {
        "Review the recognized text before inserting it".into()
    } else {
        status.detail
    };
    Ok(Some(Reply::new(Answer {
        detail,
        endpoint: status.endpoint.as_ref().map(endpoint),
        uses_endpoint: status.mode == Mode::Endpoint,
        transcript,
    })))
}
