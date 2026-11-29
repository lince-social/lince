//! Speech/model operations keep their job id on the Cell's side. Stop or unmount cancels the
//! backend job even during an import. Local recognizer features and PCM never enter Content.
use super::super::runs::{Outcome, RunCtx};
use crate::bus::Reply;
use cell::{
    fiote_communication::speech::voice,
    speech::{Host, Request, Service},
};
use std::{sync::Arc, time::Duration};

pub(super) struct Job {
    pub host: Arc<Host>,
    pub id: String,
    pub voice: bool,
    pub done: bool,
}
impl Drop for Job {
    fn drop(&mut self) {
        if !self.done
            && let Ok(h) = tokio::runtime::Handle::try_current()
        {
            let host = self.host.clone();
            let job = self.id.clone();
            let req = if self.voice {
                Request::Voice {
                    request: voice::Request::Cancel { job },
                }
            } else {
                Request::Cancel { job }
            };
            h.spawn(async move {
                let _ = host.handle(req).await;
            });
        }
    }
}
pub(super) fn folder(cell: &cell::CellRuntime, source: &str) -> Result<std::path::PathBuf, String> {
    use engine::file_grants::{GrantToken, Scope};
    let token = source
        .strip_prefix("file:")
        .and_then(|s| s.strip_suffix('/').or(Some(s)))
        .and_then(GrantToken::parse)
        .ok_or("Select a folder with the file picker")?;
    let grant = cell
        .engine
        .file_grants
        .grant(token)
        .filter(|g| g.scope == Scope::Folder)
        .ok_or("The selected folder grant is unavailable")?;
    Ok(grant.path)
}
async fn request(host: &Host, req: Request) -> Result<cell::speech::Status, Arc<str>> {
    tokio::time::timeout(Duration::from_secs(120), host.handle(req))
        .await
        .map_err(|_| Arc::from("The speech service timed out"))?
        .map_err(Into::into)
}
pub(super) async fn run(cell: cell::CellRuntime, body: String, ctx: RunCtx) -> Outcome {
    if body.len() > 524288 {
        return Err("Speech request exceeds 512 KiB".into());
    }
    let host = cell
        .speech
        .as_ref()
        .ok_or("Speech is unavailable in this Cell")?;
    let mut req: Request = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let mut guard = match &mut req {
        Request::InstallDecision { job, source }
        | Request::InstallLocal { job, source }
        | Request::Voice {
            request: voice::Request::Install { job, source },
        } => {
            if let Some(path) = source {
                *path = folder(&cell, path.to_str().ok_or("Invalid folder grant")?)?;
            }
            *job = nucleus::new_uid("speech");
            Some(Job {
                host: host.clone(),
                id: job.clone(),
                voice: false,
                done: false,
            })
        }
        Request::Inspect
        | Request::ConfigureWake { profile: None }
        | Request::SelectDecision { .. }
        | Request::SelectLocal { .. }
        | Request::Voice {
            request: voice::Request::Inspect,
        } => None,
        _ => return Err("Unsupported speech setup request".into()),
    };
    if let Some(g) = &mut guard {
        g.voice = matches!(&req, Request::Voice { .. });
    }
    let local = matches!(&req, Request::InstallLocal { .. });
    let mut status = request(host, req).await?;
    let mut last = None;
    if let Some(job) = &mut guard {
        loop {
            let result = if job.voice {
                status
                    .voice
                    .job
                    .as_ref()
                    .map(|j| (&j.id, j.pending, &j.error))
            } else {
                status.job.as_ref().map(|j| (&j.id, j.pending, &j.error))
            };
            let (id, pending, error) = result.ok_or("Model operation no longer active")?;
            if id != &job.id {
                return Err("Model operation was replaced".into());
            }
            if !pending {
                job.done = true;
                if let Some(e) = error {
                    return Err(e.clone().into());
                }
                break;
            }
            let size = if job.voice {
                Some((status.voice.acquired_bytes, status.voice.required_bytes))
            } else {
                (if local {
                    &status.local
                } else {
                    &status.decision_model
                })
                .as_ref()
                .map(|m| (m.acquired_bytes, m.required_bytes))
            };
            if let Some((done, total)) = size
                && last != size
            {
                let note = if total == 0 {
                    format!("Installing model · {done} bytes")
                } else {
                    format!("Installing model · {done} of {total} bytes")
                };
                ctx.progress(crate::bus::Progress {
                    done,
                    total,
                    note: Some(note.into()),
                    partial: None,
                });
                last = size;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
            status = request(
                host,
                if job.voice {
                    Request::Voice {
                        request: voice::Request::Poll {
                            job: job.id.clone(),
                        },
                    }
                } else {
                    Request::Poll {
                        job: job.id.clone(),
                    }
                },
            )
            .await?;
        }
    }
    let has_wake = status.wake_profile.take().is_some();
    if let Some(j) = &mut status.voice.job {
        j.audio = None;
    }
    let mut value = serde_json::to_value(status).map_err(|e| e.to_string())?;
    value["has_wake_profile"] = has_wake.into();
    Ok(Some(Reply::new(Arc::new(value))))
}
