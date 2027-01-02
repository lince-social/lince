pub(in crate::adapter) mod acoustic;
mod entry;
pub(super) mod iris;
mod setup;
pub(super) use entry::Entries;
pub(in crate::adapter) use listening::Event;
use std::time::Instant;
mod audio;
mod listening;
pub(in crate::adapter) mod speaking;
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
    if let WorkingDirectory { directory, .. } | ThreadProject { directory, .. } = &mut request {
        granted(&cell, directory, engine::file_grants::Scope::Folder)?;
    }
    if let cell::FioteRequest::Activate { request_id, .. } = &mut request
        && request_id.is_empty()
    {
        *request_id = nucleus::new_uid("fiote-run");
    }
    let replacing = match &request {
        Picture { record, .. } => Some(record.clone()),
        _ => None,
    };
    let status = transport::fiote::Service::handle(&**host, request).await?;
    if let Some(uid) = replacing {
        use lince_fiote_castle::session::iris::{Appearance, SCHEMA};
        let pool = &cell.engine.store.pool;
        if let Some(value) = store::records::get_extension(pool, &uid, SCHEMA)
            .await
            .map_err(|e| e.to_string())?
        {
            let mut appearance: Appearance =
                serde_json::from_value(value).map_err(|e| e.to_string())?;
            if appearance.portrait.take().is_some() {
                store::records::set_extension(
                    pool,
                    &uid,
                    SCHEMA,
                    &serde_json::to_value(appearance).map_err(|e| e.to_string())?,
                )
                .await
                .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(Some(Reply::new(snapshot(status)?)))
}

const SETTLE: Duration = Duration::from_millis(150);
const TICK: Duration = Duration::from_secs(1);

async fn settle(
    records: &mut engine::GeneralQueryChanges,
    changes: &mut tokio::sync::watch::Receiver<u64>,
) {
    tokio::time::sleep(SETTLE).await;
    let _ = tokio::time::timeout(Duration::ZERO, records.changed()).await;
    changes.borrow_and_update();
}

async fn digest(host: &cell::fiote::Host, record: &str, thread: &[String]) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    if record.is_empty() && thread.is_empty() {
        return None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if !record.is_empty() {
        host.live_digest(record).await.hash(&mut hasher);
    }
    for thread in thread {
        host.thread_digest(thread).await.hash(&mut hasher);
    }
    Some(hasher.finish())
}

async fn same(
    host: &cell::fiote::Host,
    record: &str,
    thread: &[String],
    seen: Option<u64>,
) -> bool {
    match seen {
        Some(seen) => digest(host, record, thread).await == Some(seen),
        None => false,
    }
}

async fn watch(cell: cell::CellRuntime, query: Watch, ctx: super::runs::RunCtx) -> Outcome {
    let host = cell
        .fiote
        .as_deref()
        .ok_or("Fiote is unavailable in this Cell")?;
    let thread = if query.thread.is_empty() {
        Vec::new()
    } else {
        vec![query.thread.clone()]
    };
    let restored_record =
        (!query.thread.is_empty() && !query.record.is_empty()).then(|| query.record.clone());
    let request = if !query.thread.is_empty() && !query.participant.is_empty() {
        cell::FioteRequest::InspectParticipant {
            thread: query.thread,
            record: query.participant,
        }
    } else if !query.thread.is_empty() {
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
    let mut records = cell.engine.watch_general_query_changes();
    let mut changes = host.changes();
    let mut presence = cell.engine.presence.changes();
    let (mut stored, mut live, mut present) = (true, true, !thread.is_empty());
    loop {
        if ctx.stopped() {
            return Ok(None);
        }
        let seen = digest(host, &record, &thread).await;
        let writing = writers(&cell.engine, &thread);
        ctx.asked();
        let status = match transport::fiote::Service::handle(host, request.clone()).await {
            Ok(status) => status,
            Err(error) => {
                let uid = match &request {
                    cell::FioteRequest::InspectThread { thread }
                    | cell::FioteRequest::InspectParticipant { thread, .. } => thread,
                    cell::FioteRequest::Inspect { record }
                    | cell::FioteRequest::InspectDashboard { record } => record,
                    _ => return Err(error.into()),
                };
                if matches!(
                    store::records::exists(&cell.engine.store.pool, uid).await,
                    Ok(false)
                ) {
                    let record_missing = match &restored_record {
                        Some(id) => matches!(
                            store::records::exists(&cell.engine.store.pool, id).await,
                            Ok(false)
                        ),
                        None => thread.is_empty(),
                    };
                    return Ok(Some(Reply::new(
                        lince_fiote_castle::session::MissingTarget { record_missing },
                    )));
                }
                return Err(error.into());
            }
        };
        let moving = status.login_pending
            || !status.running.is_empty()
            || status.participants.iter().any(|person| person.replying);
        let answered = status.record.clone();
        let next = snapshot(status)?;
        if previous.as_ref() != Some(&next) {
            ctx.progress(crate::bus::Progress {
                partial: Some(Reply::new(next.clone())),
                ..Default::default()
            });
            previous = Some(next);
        }
        if answered != record {
            record = answered;
            continue;
        }
        let tick = tokio::time::sleep(TICK);
        tokio::pin!(tick);
        loop {
            tokio::select! {
                changed = records.changed(), if stored => {
                    if changed.is_err() {
                        stored = false;
                        continue;
                    }
                    break;
                }
                changed = changes.changed(), if live => {
                    if changed.is_err() {
                        live = false;
                        continue;
                    }
                    if !same(host, &record, &thread, seen).await {
                        break;
                    }
                }
                changed = presence.changed(), if present => {
                    if changed.is_err() {
                        present = false;
                        continue;
                    }
                    if writers(&cell.engine, &thread) != writing {
                        break;
                    }
                }
                () = &mut tick, if moving || !writing.is_empty() => {
                    let kept = !moving || same(host, &record, &thread, seen).await;
                    if !kept || writers(&cell.engine, &thread) != writing {
                        break;
                    }
                    tick.as_mut().reset(tokio::time::Instant::now() + TICK);
                }
                else => return Ok(None),
            }
        }
        settle(&mut records, &mut changes).await;
        presence.borrow_and_update();
    }
}

fn listed(visible: &serde_json::Value) -> Vec<String> {
    visible["thread_list"]["rows"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["thread"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn writers(cell: &engine::Engine, threads: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = cell
        .presence
        .cursors_for(threads.iter().map(String::as_str))
        .into_iter()
        .flat_map(|(thread, cursors)| {
            cursors
                .into_iter()
                .filter(|cursor| cursor.property == engine::presence::WRITING)
                .map(move |cursor| (thread.to_owned(), cursor.session))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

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
    let mut records = cell.engine.watch_general_query_changes();
    let mut changes = host.changes();
    let mut presence = cell.engine.presence.changes();
    let (mut stored, mut live, mut present) = (true, true, true);
    let mut previous = None;
    loop {
        if ctx.stopped() {
            return Ok(None);
        }
        ctx.asked();
        let status = transport::fiote::Service::handle(host, request.clone()).await?;
        let next = snapshot(status)?;
        let threads = listed(&next.visible);
        let writing = writers(&cell.engine, &threads);
        if previous.as_ref() != Some(&next) {
            ctx.progress(crate::bus::Progress {
                partial: Some(Reply::new(next.clone())),
                ..Default::default()
            });
            previous = Some(next);
        }
        let tick = tokio::time::sleep(TICK);
        tokio::pin!(tick);
        loop {
            tokio::select! {
                changed = records.changed(), if stored => {
                    if changed.is_err() {
                        stored = false;
                        continue;
                    }
                    break;
                }
                changed = changes.changed(), if live => {
                    if changed.is_err() {
                        live = false;
                        continue;
                    }
                    break;
                }
                changed = presence.changed(), if present => {
                    if changed.is_err() {
                        present = false;
                        continue;
                    }
                    if writers(&cell.engine, &threads) != writing {
                        break;
                    }
                }
                () = &mut tick, if !writing.is_empty() => {
                    if writers(&cell.engine, &threads) != writing {
                        break;
                    }
                    tick.as_mut().reset(tokio::time::Instant::now() + TICK);
                }
                else => return Ok(None),
            }
        }
        settle(&mut records, &mut changes).await;
        presence.borrow_and_update();
    }
}

impl Adapter {
    pub(super) fn fiote_run(&mut self, id: MutationId, spec: &str) -> bool {
        if let Some(body) = spec.strip_prefix(lince_fiote_castle::session::iris::PREFIX) {
            let cell = self.runtime.clone();
            let body = body.to_owned();
            self.runs
                .start(id, false, move |_| Box::pin(iris::execute(cell, body)));
            return true;
        }
        #[cfg(unix)]
        if let Some(body) = spec.strip_prefix(lince_fiote_castle::session::MCP) {
            let request = serde_json::from_str(body).map_err(|e| e.to_string());
            let cell = self.runtime.clone();
            self.runs.start(id, false, move |_| {
                Box::pin(async move {
                    let host = cell
                        .fiote
                        .as_ref()
                        .ok_or("Fiote is unavailable in this Cell")?;
                    let (clients, copy) = host.external_agents(request?).await?;
                    Ok(Some(Reply::new(lince_fiote_castle::session::McpReply {
                        clients,
                        clipboard: copy.as_ref().map(|secret| Arc::from(secret.0.as_str())),
                    })))
                })
            });
            return true;
        }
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
        if let Some(body) = spec.strip_prefix(lince_fiote_castle::session::HISTORY) {
            let enabled = serde_json::from_str::<bool>(body).map_err(|e| e.to_string());
            let cell = self.runtime.clone();
            self.runs.start(id, false, move |_| {
                Box::pin(async move {
                    let host = cell
                        .fiote
                        .as_ref()
                        .ok_or("Fiote is unavailable in this Cell")?;
                    let enabled = enabled?;
                    host.set_plan_history(enabled)?;
                    Ok(Some(Reply::new(enabled)))
                })
            });
            return true;
        }
        if let Some(body) = spec.strip_prefix(lince_fiote_castle::session::BRANCHES) {
            let request = serde_json::from_str::<lince_fiote_castle::session::Branches>(body)
                .map_err(|e| e.to_string());
            let cell = self.runtime.clone();
            self.runs.start(id, false, move |_| {
                Box::pin(async move {
                    let host = cell
                        .fiote
                        .as_ref()
                        .ok_or("Fiote is unavailable in this Cell")?;
                    let request = request?;
                    let choices = host
                        .local_branches(
                            &request.thread,
                            request.fiote,
                            std::path::Path::new(&request.directory),
                            &request.current,
                            request.switch.as_deref(),
                        )
                        .await?;
                    Ok(Some(Reply::new(choices)))
                })
            });
            return true;
        }
        if let Some(thread) = spec.strip_prefix(lince_fiote_castle::session::STREAM) {
            let cell = self.runtime.clone();
            let thread = thread.to_owned();
            self.runs.start(id, false, move |ctx| {
                Box::pin(async move {
                    let host = cell
                        .fiote
                        .as_ref()
                        .ok_or("Fiote is unavailable in this Cell")?;
                    let mut feed = host.live_replies(&thread);
                    let reader = feed.clone();
                    let read: lince_fiote_castle::session::ReadReplies =
                        Arc::new(move || reader.snapshot());
                    while !ctx.stopped() {
                        ctx.progress(crate::bus::Progress {
                            partial: Some(Reply::new(read.clone())),
                            ..Default::default()
                        });
                        feed.changed().await;
                    }
                    Ok(None)
                })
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
