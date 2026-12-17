//! The Cell that received the request owns its assistant, credentials, speech and sessions.
mod acoustic;
mod entry;
mod setup;
pub(super) use entry::Entries;
use listening::Event;
use std::time::Instant;
mod audio;
mod listening;
mod speaking;
use super::{Adapter, runs::Outcome};
use crate::bus::{MutationId, Reply};
pub(super) use audio::{Input as SpeechInput, Voice, encode as encode_speech};
use lince_fiote_castle::session::{PREFIX, SPEECH, Status, THREADS, WATCH, Watch};

use std::{collections::BTreeMap, sync::Arc, time::Duration};

fn snapshot(mut status: cell::FioteStatus) -> Result<Arc<Status>, Arc<str>> {
    let tokens: BTreeMap<_, _> = status
        .tool_connections
        .iter_mut()
        .map(|c| {
            let token = Arc::<str>::from(c.token.0.as_str());
            c.token = Default::default();
            (c.thread.clone(), token)
        })
        .collect();
    let visible = serde_json::to_value(status).map_err(|e| e.to_string())?;
    Ok(Arc::new(Status { visible, tokens }))
}

/// A path sent as "name [file:TOKEN]" becomes the path the person granted, when the grant is
/// still valid and of `scope`; any other path stays as sent.
fn granted(
    cell: &cell::CellRuntime,
    path: &mut std::path::PathBuf,
    scope: engine::file_grants::Scope,
) -> Result<(), String> {
    let Some(line) = path.to_str() else {
        return Ok(());
    };
    let Some((_, grant)) = line.rsplit_once(" [file:") else {
        return Ok(());
    };
    let Some(grant) = grant.strip_suffix(']') else {
        return Ok(());
    };
    let token = engine::file_grants::GrantToken::parse(grant).ok_or("Invalid file grant")?;
    let again = if scope == engine::file_grants::Scope::Folder {
        "Choose the folder again. Its grant has expired."
    } else {
        "Choose the file again. Its grant has expired."
    };
    *path = cell
        .engine
        .file_grants
        .grant(token)
        .filter(|g| g.scope == scope)
        .ok_or(again)?
        .path;
    Ok(())
}

async fn execute(cell: cell::CellRuntime, body: String) -> Outcome {
    if body.len() > 524288 {
        return Err("Fiote request exceeds 512 KiB".into());
    }
    let host = cell
        .fiote
        .as_ref()
        .ok_or("Fiote is unavailable in this Cell")?;
    let mut request: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    // A Fiote's picture comes as the picker's grant of one file.
    if let Some(picture) = request.pointer_mut("/Picture/picture")
        && let Some(line) = picture.as_str()
    {
        let mut path = std::path::PathBuf::from(line);
        granted(&cell, &mut path, engine::file_grants::Scope::File)?;
        *picture = serde_json::to_value(path).map_err(|e| e.to_string())?;
    }
    let mut request: cell::FioteRequest =
        serde_json::from_value(request).map_err(|e| e.to_string())?;
    use cell::FioteRequest::*;
    let directories = match &mut request {
        AgentConfigure { config, .. }
        | AgentDiscover { config, .. }
        | AgentCheck { config, .. }
        | AgentOptions { config, .. } => Some(&mut config.additional_directories),
        SessionDirectories { directories, .. } => Some(directories),
        _ => None,
    };
    if let Some(dirs) = directories {
        let mut unique = std::collections::HashSet::new();
        for path in dirs.iter_mut() {
            granted(&cell, path, engine::file_grants::Scope::Folder)?;
        }
        dirs.retain(|path| unique.insert(path.clone()));
    }
    // A Fiote's folder chosen in Settings comes as the picker's grant too.
    if let WorkingDirectory { directory, .. } = &mut request {
        granted(&cell, directory, engine::file_grants::Scope::Folder)?;
    }
    if let cell::FioteRequest::Activate { request_id, .. } = &mut request
        && request_id.is_empty()
    {
        *request_id = nucleus::new_uid("fiote-run");
    }
    let status = transport::fiote::Service::handle(&**host, request).await?;
    Ok(Some(Reply::new(snapshot(status)?)))
}

async fn watch(cell: cell::CellRuntime, query: Watch, ctx: super::runs::RunCtx) -> Outcome {
    let host = cell
        .fiote
        .as_deref()
        .ok_or("Fiote is unavailable in this Cell")?;
    let request = if !query.thread.is_empty() {
        cell::FioteRequest::InspectThread {
            thread: query.thread,
        }
    } else if query.record.is_empty() {
        cell::FioteRequest::Directory
    } else if query.full {
        cell::FioteRequest::Inspect {
            record: query.record,
        }
    } else {
        cell::FioteRequest::InspectDashboard {
            record: query.record,
        }
    };
    let mut previous = None;
    let mut record = match &request {
        cell::FioteRequest::Inspect { record }
        | cell::FioteRequest::InspectDashboard { record } => record.clone(),
        _ => String::new(),
    };
    loop {
        let seen = (!record.is_empty()).then_some(host.live_digest(&record).await);
        let status = transport::fiote::Service::handle(host, request.clone()).await?;
        let pending =
            status.login_pending || !status.questions.is_empty() || !status.running.is_empty();
        let answered = status.record.clone();
        let next = snapshot(status)?;
        if previous.as_ref() != Some(&next) {
            ctx.progress(crate::bus::Progress {
                partial: Some(Reply::new(next.clone())),
                ..Default::default()
            });
            previous = Some(next);
        }
        if pending || answered != record || seen.is_none() {
            record = answered;
            let delay = Duration::from_secs(if pending { 1 } else { 2 });
            tokio::select! { _=ctx.changed()=>(), _=tokio::time::sleep(delay)=>() }
        } else if let Some(seen) = seen {
            let changed = ctx.changed();
            tokio::pin!(changed);
            loop {
                tokio::select! {
                    _ = &mut changed => break,
                    _ = tokio::time::sleep(Duration::from_secs(2)) => if host.live_digest(&record).await != seen { break },
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Whether a thread list's participants are working, writing or waiting.
fn moving(visible: &serde_json::Value) -> bool {
    visible["thread_list"]["rows"].as_array().is_some_and(|rows| {
        rows.iter().any(|row| {
            row["participants"].as_array().is_some_and(|people| {
                people.iter().any(|p| {
                    matches!(
                        p["activity"].as_str(),
                        Some("working" | "writing" | "waiting")
                    )
                })
            })
        })
    })
}

/// The Fiote Castle's sidebar: its threads for `query` (`fiote::config::ThreadQuery`), as
/// progress only when they changed, asked again every second while someone in them works,
/// writes or waits and every three seconds otherwise, and at once when the data changes. It
/// lives until the sidebar forgets it.
async fn threads(
    cell: cell::CellRuntime,
    query: serde_json::Value,
    ctx: super::runs::RunCtx,
) -> Outcome {
    let host = cell
        .fiote
        .as_deref()
        .ok_or("Fiote is unavailable in this Cell")?;
    let request: cell::FioteRequest =
        serde_json::from_value(serde_json::json!({"ThreadList": {"query": query}}))
            .map_err(|e| e.to_string())?;
    let mut previous = None;
    loop {
        if ctx.stopped() {
            return Ok(None);
        }
        let status = transport::fiote::Service::handle(host, request.clone()).await?;
        let next = snapshot(status)?;
        let busy = moving(&next.visible);
        if previous.as_ref() != Some(&next) {
            ctx.progress(crate::bus::Progress {
                partial: Some(Reply::new(next.clone())),
                ..Default::default()
            });
            previous = Some(next);
        }
        let delay = Duration::from_secs(if busy { 1 } else { 3 });
        tokio::select! { _=ctx.changed()=>(), _=tokio::time::sleep(delay)=>() }
    }
}

impl Adapter {
    pub(super) fn fiote_run(&mut self, id: MutationId, spec: &str) -> bool {
        if let Some(body) = spec.strip_prefix(crate::fiote::login::PREFIX) {
            let identity = serde_json::from_str(body).map_err(|e| e.to_string());
            let cell = self.runtime.clone();
            self.runs.start(id, false, move |ctx| {
                Box::pin(async move { crate::fiote::login::serve(cell, identity?, ctx).await })
            });
            return true;
        }
        if let Some(body) = spec.strip_prefix(lince_fiote_castle::session::assistant::PREFIX) {
            let request = serde_json::from_str(body).map_err(|e| e.to_string());
            let entries = self.entries.clone();
            let cell = self.runtime.clone();
            self.runs.start(id, false, move |_| {
                Box::pin(async move { entries.run(cell, request?).await })
            });
            return true;
        }
        if let Some(body) = spec.strip_prefix(lince_fiote_castle::session::voice::INPUT) {
            let op = serde_json::from_str::<lince_fiote_castle::session::voice::Command>(body)
                .map_err(|e| e.to_string());
            let cell = self.runtime.clone();
            let voice = self.voice.clone();
            let entries = self.entries.clone();
            self.runs.start(id, false, move |ctx| {
                Box::pin(async move { voice.run(cell, op?, ctx, entries).await })
            });
            return true;
        }
        if let Some(body) = spec.strip_prefix(THREADS) {
            let query = serde_json::from_str::<serde_json::Value>(body).map_err(|e| e.to_string());
            let cell = self.runtime.clone();
            self.runs.start(id, false, move |ctx| {
                Box::pin(async move { threads(cell, query?, ctx).await })
            });
            return true;
        }
        if let Some(body) = spec.strip_prefix(WATCH) {
            let query = serde_json::from_str::<Watch>(body).map_err(|e| e.to_string());
            let cell = self.runtime.clone();
            self.runs.start(id, false, move |ctx| {
                Box::pin(async move { watch(cell, query?, ctx).await })
            });
            return true;
        }
        let Some((speech, body)) = spec
            .strip_prefix(PREFIX)
            .map(|s| (false, s))
            .or_else(|| spec.strip_prefix(SPEECH).map(|s| (true, s)))
        else {
            return false;
        };
        let cell = self.runtime.clone();
        let body = body.to_owned();
        self.runs.start(id, false, move |ctx| {
            Box::pin(async move {
                if speech {
                    return setup::run(cell, body, ctx).await;
                }
                tokio::time::timeout(Duration::from_secs(120), execute(cell, body))
                    .await
                    .map_err(|_| Arc::<str>::from("Fiote request timed out"))?
            })
        });
        true
    }
}
