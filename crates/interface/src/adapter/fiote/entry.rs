//! Reusing a private request identity makes retry after an interrupted send idempotent. The
//! persisted format is the same as the old Assistant entry and contains no text or attachments.
use super::{super::runs::Outcome, setup::Job};
use crate::bus::Reply;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cell::{
    CellRuntime, FioteRequest, FioteService,
    fiote_assistant::{Directory, EntryRequest},
    fiote_communication::decision,
    speech::{Request as Speech, Service},
};
use lince_fiote_castle::session::assistant::{Answer, Command};
use rustix::fs::{Mode, OFlags, openat};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    request_id: String,
    fingerprint: String,
    target: Option<String>,
    #[serde(default)]
    resolved: bool,
    #[serde(default)]
    destination: Option<String>,
}
type Gate = tokio::sync::Mutex<()>;
#[derive(Clone)]
pub(in crate::adapter) struct Entries {
    base: Option<PathBuf>,
    gates: Arc<Mutex<HashMap<String, Weak<Gate>>>>,
}
impl Entries {
    pub fn new(base: Option<PathBuf>) -> Self {
        Self {
            base,
            gates: Default::default(),
        }
    }
    fn gate(&self, key: &str) -> Result<Arc<Gate>, String> {
        let mut gates = self
            .gates
            .lock()
            .map_err(|_| "Assistant entry storage is busy")?;
        gates.retain(|_, g| g.strong_count() > 0);
        let gate = gates.get(key).and_then(Weak::upgrade).unwrap_or_default();
        gates.insert(key.to_owned(), Arc::downgrade(&gate));
        Ok(gate)
    }
    /// Persist a receipt reported by the local listening service. An uncertain admission stays
    /// inspectable by its original identity even if the user closes the view.
    pub(super) async fn remember(
        &self,
        view: &str,
        request: String,
        target: Option<String>,
    ) -> Result<(), String> {
        let base = self
            .base
            .clone()
            .ok_or("Assistant request storage is unavailable")?;
        let key = nucleus::message::digest(view.as_bytes());
        let gate = self.gate(&key)?;
        let _lock = gate.lock().await;
        tokio::task::spawn_blocking(move || {
            let dir = private(&base)?;
            let path = format!("{key}.json");
            if read(&dir, &path)?.is_some_and(|s| s.request_id == request) {
                return Ok(());
            }
            write(
                &dir,
                &path,
                &Saved {
                    request_id: request,
                    fingerprint: String::new(),
                    resolved: true,
                    destination: target.clone(),
                    target,
                },
            )
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
    }
    pub(super) async fn run(&self, cell: CellRuntime, cmd: Command) -> Outcome {
        let host = cell
            .fiote
            .as_ref()
            .ok_or("Fiote is unavailable in this Cell")?;
        let view = cmd.view();
        if view.is_empty() || view.len() > 512 {
            return Err("Invalid assistant identity".into());
        }
        if let Command::Directory { offset, .. } = cmd {
            let page = host.discover(offset, 30).await?;
            let page = serde_json::to_value(page).map_err(|e| e.to_string())?;
            return Ok(Some(Reply::new(Answer::Directory(page))));
        }
        let key = nucleus::message::digest(view.as_bytes());
        let gate = self.gate(&key)?;
        let _lock = gate.lock().await;
        let base = self
            .base
            .as_ref()
            .ok_or("Assistant request storage is unavailable")?
            .clone();
        let answer = {
            let file_name = format!("{key}.json");
            let (dir, saved) = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
                let dir = private(&base)?;
                let saved = read(&dir, &file_name)?;
                Ok((dir, saved))
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            let request = match cmd {
                Command::Inspect { .. } => {
                    let Some(s) = saved else {
                        return Ok(Some(Reply::new(Answer::Empty)));
                    };
                    FioteRequest::AssistantInspect {
                        request_id: s.request_id,
                    }
                }
                Command::Send {
                    text,
                    target,
                    routing,
                    attachments,
                    reference,
                    ..
                } => {
                    if text.chars().count() > 65536 || attachments.len() > 16 {
                        return Err("Assistant request exceeds its limits".into());
                    }
                    let mut parts = Vec::new();
                    let mut left = nucleus::message::MAX_CONTENT_BYTES as u64;
                    for file in attachments {
                        if !file.source.starts_with("file:") {
                            return Err("Choose attachments with the file picker".into());
                        }
                        let bytes = cell
                            .engine
                            .fetch_bytes(None, &file.source, left)
                            .await
                            .map_err(|e| e.to_string())?;
                        left = left
                            .checked_sub(bytes.len() as u64)
                            .ok_or("Attachments exceed 4 MiB")?;
                        parts.push(nucleus::message::MessagePart::Attachment {
                            name: file.name,
                            mime_type: file.mime,
                            data: STANDARD.encode(bytes.as_ref()),
                        });
                    }
                    if let Some((name, uri)) = reference {
                        parts.push(nucleus::message::MessagePart::Reference { name, uri });
                    }
                    if text.trim().is_empty() && parts.is_empty() {
                        return Err("Write or attach an assistant request".into());
                    }
                    let fingerprint = nucleus::json::sha256_hex(&(&target, &text, &parts))
                        .map_err(|e| e.to_string())?;
                    let mut saved = saved
                        .filter(|s| s.fingerprint == fingerprint)
                        .unwrap_or_else(|| Saved {
                            request_id: nucleus::new_uid("assistant-request"),
                            fingerprint,
                            target: target.clone(),
                            resolved: false,
                            destination: None,
                        });
                    if !saved.resolved {
                        let desired = if target.is_none() && routing {
                            choose(&cell, &saved.request_id, &text).await
                        } else {
                            target
                        };
                        saved.destination = desired;
                        saved.resolved = true;
                        let copy = saved.clone();
                        tokio::task::spawn_blocking(move || {
                            write(&dir, &format!("{key}.json"), &copy)
                        })
                        .await
                        .map_err(|e| e.to_string())?
                        .map_err(|e| e.to_string())?;
                    }
                    FioteRequest::AssistantSend {
                        request: EntryRequest {
                            request_id: saved.request_id,
                            target: saved.destination,
                            text,
                            content: parts,
                        },
                    }
                }
                Command::Directory { .. } => unreachable!(),
            };
            let status = host.handle(request).await?;
            Answer::Receipt {
                receipt: serde_json::to_value(status.assistant_request)
                    .map_err(|e| e.to_string())?,
                reply: status.assistant_reply.unwrap_or_default(),
            }
        };
        Ok(Some(Reply::new(answer)))
    }
}
fn private(path: &Path) -> std::io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let base = rustix::fs::open(path, flags, Mode::empty())?;
    match rustix::fs::mkdirat(&base, "assistant-requests", Mode::RWXU) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => (),
        Err(e) => return Err(e.into()),
    }
    Ok(File::from(openat(
        &base,
        "assistant-requests",
        flags,
        Mode::empty(),
    )?))
}
fn read(dir: &File, path: &str) -> std::io::Result<Option<Saved>> {
    let fd = match openat(
        dir,
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    ) {
        Ok(f) => File::from(f),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !fd.metadata()?.is_file() {
        return Err(std::io::Error::other("Invalid assistant receipt file"));
    }
    let mut bytes = Vec::new();
    fd.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err(std::io::Error::other("Assistant receipt exceeds 4 KiB"));
    }
    Ok(Some(serde_json::from_slice(&bytes)?))
}
fn write(dir: &File, path: &str, s: &Saved) -> std::io::Result<()> {
    let tmp = nucleus::new_uid("pending");
    let mut f = File::from(openat(
        dir,
        tmp.as_str(),
        OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    let result = (|| {
        serde_json::to_writer(&mut f, s)?;
        f.write_all(b"\n")?;
        f.sync_all()?;
        rustix::fs::renameat(dir, tmp.as_str(), dir, path)?;
        dir.sync_all()
    })();
    if result.is_err() {
        let _ = rustix::fs::unlinkat(dir, tmp.as_str(), rustix::fs::AtFlags::empty());
    }
    result
}
async fn choose(cell: &CellRuntime, id: &str, text: &str) -> Option<String> {
    let speech = cell.speech.as_ref()?;
    let status = speech.handle(Speech::Inspect).await.ok()?;
    let info = status
        .decision_capabilities
        .filter(|s| s.routing_validated || s.routing_supported)?;
    if !status.decision_model.is_some_and(|m| m.present && !m.busy) {
        return None;
    }
    let Directory {
        fiotes,
        next_offset,
        ..
    } = cell.fiote.as_ref()?.discover(0, 30).await.ok()?;
    if next_offset.is_some() {
        return None;
    }
    let candidates: Vec<_> = fiotes
        .into_iter()
        .filter(|f| f.enabled && !f.description_truncated)
        .map(|f| decision::Candidate {
            record: f.record,
            title: f.title,
            purpose: f.description,
        })
        .collect();
    let input = decision::Input {
        request_id: id.into(),
        generation: 1,
        text: text.into(),
        context: String::new(),
        candidates: candidates.clone(),
        admission: false,
        routing: true,
    };
    input.validate().ok()?;
    let mut job = Job {
        host: speech.clone(),
        id: nucleus::new_uid("speech"),
        done: false,
        voice: false,
    };
    let output = tokio::time::timeout(Duration::from_secs(90), async {
        let mut s = speech
            .handle(Speech::Decide {
                job: job.id.clone(),
                input,
            })
            .await
            .ok()?;
        loop {
            let j = s.job?;
            if j.id != job.id {
                return None;
            }
            if !j.pending {
                job.done = true;
                return j.decision;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            s = speech
                .handle(Speech::Poll {
                    job: job.id.clone(),
                })
                .await
                .ok()?;
        }
    })
    .await
    .ok()??;
    if output.request_id != id
        || output.generation != 1
        || output.model != info.model
        || output.revision != info.revision
    {
        return None;
    }
    output
        .destination?
        .value
        .filter(|uid| candidates.iter().any(|f| &f.record == uid))
}
