// non-lean-yet
// Scope: struct Queue, struct Entry.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 143, 205, 217,
//   219, 227, 228, 268, 270, 300, 337, 345.
// - [review: §5 Errors] If exported, use a typed error with preserved causes. Sites load: String
//   (22).
// - [review: §5 Panics] Prove runtime index bounds or use checked access on fallible input. Sites
//   143, 168, 174, 193, 194, 228, 280, 281, 287, 288, 299, 300.
// - [Clippy probe: clippy::collapsible_if] this `if` statement can be collapsed. Sites 92, 105,
//   106, 107, 112, 117, 120, 151.
// - [Clippy probe: clippy::indexing_slicing] Verify bounds or use checked access on fallible
//   inputs. Sites 105, 106, 143, 168, 174, 193, 194, 228, 280, 281, 287, 288, 299, 300.
// - [Clippy probe: clippy::map_unwrap_or] called `map(<f>).unwrap_or_else(<g>)` on a `Result`
//   value. Sites 341.
// - [Clippy probe: clippy::wildcard_imports] Use explicit imports while preserving framework and
//   test conventions. Sites 1.
// - [rustc probe: missing_docs] Document the externally visible contracts where applicable. Sites
//   51.
// - [rustc probe: unreachable_pub] unreachable `pub` item. Sites 22.

use super::*;
use fiote::config::TaskSession;
use serde_json::json;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Queue {
    cursor: i64,
    entries: Vec<Entry>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    assertion: String,
    fiote: String,
    task: String,
    thread: Option<String>,
    state: String,
    detail: String,
}

impl Queue {
    pub fn load(directory: &Path) -> Result<Self, String> {
        let mut queue: Self = match std::fs::read(directory.join("assignments.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error.to_string()),
        };
        for entry in &mut queue.entries {
            if entry.state == "running" {
                entry.state = "interrupted".into();
                entry.detail =
                    "The Cell stopped. Inspect completed changes before retrying.".into();
            }
        }
        Ok(queue)
    }
}

impl Host {
    pub(super) async fn stop_queued_assignments(&self) -> Result<(), String> {
        let mut queue = self.assignments.lock().await;
        for entry in &mut queue.entries {
            if matches!(entry.state.as_str(), "queued" | "waiting") {
                entry.state = "interrupted".into();
                entry.detail = "Stopped by you before starting.".into();
            }
        }
        save(&self.directory.join("assignments.json"), &*queue)
    }

    pub fn spawn_assignments(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let weak = Arc::downgrade(self);
        let mut facts = self.engine.subscribe();
        let mut changes = self.engine.watch_general_query_changes();
        let wake = self.assignment_wake.clone();
        tokio::spawn(async move {
            // While work is in flight the queue is looked at every second, as before. With none it
            // waits: new facts assign work, actions queue activations (a change), and the Host wakes
            // it for the rest (crate::pace).
            loop {
                let Some(host) = weak.upgrade() else { break };
                let mut busy = 0;
                match host.assignment_tick().await {
                    Ok(active) => busy += usize::from(active),
                    Err(error) => tracing::warn!(%error, "Fiote assignment dispatch failed"),
                }
                match host.activation_tick().await {
                    Ok(active) => busy += usize::from(active),
                    Err(error) => tracing::warn!(%error, "Fiote activation dispatch failed"),
                }
                drop(host);
                let rest = if busy > 0 { std::time::Duration::from_secs(1) } else { crate::pace::IDLE_CEILING };
                let woken = tokio::select! {
                    received = facts.recv() => !matches!(received, Err(tokio::sync::broadcast::error::RecvError::Closed)),
                    changed = changes.changed() => changed.is_ok(),
                    () = wake.notified() => true,
                    () = tokio::time::sleep(rest) => continue,
                };
                if !woken {
                    break;
                }
                // What comes together is one pass.
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                while facts.try_recv().is_ok() {}
            }
        })
    }

    pub(super) async fn assignment_tick(&self) -> Result<bool, String> {
        self.engine
            .access_scope(true, async {
                self.assignment_tick_inner()
                    .await
                    .map_err(engine::EngineError::Consequence)
            })
            .await
            .map_err(|e| e.to_string())
    }

    /// Takes new assignments from the facts after the cursor and moves the queue on; whether work
    /// is in flight (facts were read, or entries are queued or running).
    async fn assignment_tick_inner(&self) -> Result<bool, String> {
        let mut queue = self.assignments.lock().await;
        let facts: Vec<(i64, String)> = store::sqlx::query_as(
            "SELECT rowid, uid FROM fact WHERE rowid > ? ORDER BY rowid LIMIT 256",
        )
        .bind(queue.cursor)
        .fetch_all(&self.engine.store.pool)
        .await
        .map_err(|e| e.to_string())?;
        // Nothing new and nothing to move on: nothing to read or save.
        if facts.is_empty() && !queue.entries.iter().any(|entry| matches!(entry.state.as_str(), "queued" | "waiting" | "running")) {
            return Ok(false);
        }
        let scanned = !facts.is_empty();
        let predicate = store::concepts::resolve(&self.engine.store.pool, "assigned-to")
            .await
            .map_err(|e| e.to_string())?;
        for (cursor, uid) in facts {
            if let Some(fact) = store::facts::get(&self.engine.store.pool, &uid)
                .await
                .map_err(|e| e.to_string())?
            {
                if matches!(
                    fact.cause.kind,
                    nucleus::CauseKind::UserEdit | nucleus::CauseKind::Action
                ) {
                    let value = fact
                        .payload
                        .as_deref()
                        .and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok())
                        .unwrap_or_default();
                    if value["changed"] == true && value["operation"] == "add" {
                        if let Some(assertion) = value["assertion"].as_str() {
                            if !queue
                                .entries
                                .iter()
                                .any(|entry| entry.assertion == assertion)
                            {
                                if let Some(row) =
                                    store::assertions::get(&self.engine.store.pool, assertion)
                                        .await
                                        .map_err(|e| e.to_string())?
                                {
                                    if row.retracted_at.is_none()
                                        && predicate.as_deref() == Some(&row.predicate_uid)
                                    {
                                        if let Some(fiote) = row.object_uid {
                                            if self.behavior(&fiote).await?.run_assigned {
                                                queue.entries.push(Entry {
                                                    assertion: assertion.into(),
                                                    fiote,
                                                    task: row.subject_uid,
                                                    thread: None,
                                                    state: "queued".into(),
                                                    detail: String::new(),
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            queue.cursor = cursor;
        }
        save(&self.directory.join("assignments.json"), &*queue)?;
        for index in 0..queue.entries.len() {
            let entry = queue.entries[index].clone();
            if entry.state == "running" {
                if let Some(thread) = entry.thread.as_ref() {
                    let assigned =
                        store::assertions::get(&self.engine.store.pool, &entry.assertion)
                            .await
                            .map_err(|e| e.to_string())?
                            .is_some_and(|row| row.retracted_at.is_none());
                    if !assigned || !self.behavior(&entry.fiote).await?.run_assigned {
                        if let Some(run) = self.running.lock().await.get(thread) {
                            let _ = run.stop.send(true);
                        }
                    }
                    if !self.running.lock().await.contains_key(thread) {
                        let messages = self.history(thread, &entry.fiote).await?;
                        let interrupted = messages
                            .iter()
                            .rev()
                            .find_map(|message| match message {
                                Message::Assistant { text, .. } => {
                                    Some(text.starts_with("[Interrupted turn]"))
                                }
                                _ => None,
                            })
                            .unwrap_or(false);
                        queue.entries[index].state = if interrupted {
                            "interrupted"
                        } else {
                            "finished"
                        }
                        .into();
                        queue.entries[index].detail = if interrupted {
                            "The turn stopped; inspect its messages before retrying."
                        } else {
                            "The model finished its turn. See the thread for its report."
                        }
                        .into();
                    }
                }
                continue;
            }
            if entry.state != "queued" && entry.state != "waiting" {
                continue;
            }
            let assertion = store::assertions::get(&self.engine.store.pool, &entry.assertion)
                .await
                .map_err(|e| e.to_string())?;
            if assertion.is_none_or(|row| row.retracted_at.is_some())
                || !self.behavior(&entry.fiote).await?.run_assigned
            {
                queue.entries[index].state = "cancelled".into();
                queue.entries[index].detail =
                    "Assignment removed or automatic work disabled.".into();
                continue;
            }
            let thread = if let Some(thread) = entry.thread {
                thread
            } else {
                let thread = self
                    .engine
                    .act(
                        Action::CreateThread {
                            target: entry.task.clone(),
                            head: String::new(),
                        },
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?
                    .created
                    .ok_or("Could not create task thread.")?;
                self.engine
                    .act(
                        Action::AssertRecord {
                            subject: thread.clone(),
                            predicate: "thread-of".into(),
                            object: Some(entry.fiote.clone()),
                            quantity: None,
                            unit: None,
                        },
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                self.engine.act(Action::SetExtension { target: thread.clone(), namespace: "lince.fiote-task".into(), fds: json!({"fiote":entry.fiote,"task":entry.task,"assignment":entry.assertion}) }, None).await.map_err(|e| e.to_string())?;
                queue.entries[index].thread = Some(thread.clone());
                save(&self.directory.join("assignments.json"), &*queue)?;
                thread
            };
            let config = self.load(&entry.fiote)?;
            let unavailable = match config {
                None => Some("Use /login on this Fiote to configure its connection."),
                Some(config) if !config.settings.enabled => {
                    Some("This Fiote's connection is disabled.")
                }
                Some(config) => {
                    let requires = config.agent.as_ref().map_or_else(
                        || {
                            self.catalog
                                .method(&config.settings)
                                .map_or(true, |method| {
                                    method.kind != fiote::adapters::AuthKind::None
                                })
                        },
                        |_| false,
                    );
                    if requires
                        && self
                            .credentials
                            .key(&credentials::slot(&config.settings))
                            .await?
                            .is_none()
                    {
                        Some("Connect this provider to start this assignment.")
                    } else {
                        None
                    }
                }
            };
            if let Some(reason) = unavailable {
                if entry.detail != reason {
                    self.engine
                        .act(
                            Action::CreateMessage {
                                content: Vec::new(),
                                thread: thread.clone(),
                                body: format!("Waiting to start: {reason}"),
                                author: Some(entry.fiote.clone()),
                                state: MessageState::Finished,
                                parent: None,
                                references: Vec::new(),
                            },
                            None,
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                }
                queue.entries[index].state = "waiting".into();
                queue.entries[index].detail = reason.into();
                continue;
            }
            if self.running.lock().await.len() >= 8 {
                continue;
            }
            queue.entries[index].state = "running".into();
            queue.entries[index].detail.clear();
            save(&self.directory.join("assignments.json"), &*queue)?;
            let message = format!(
                "Work on assigned task Record {}. Read its current description and properties, follow your inherited instructions, and report your progress and result in this thread.",
                entry.task
            );
            if let Err(error) = self
                .send(&thread, &message)
                .await
                .and_then(|outcome| outcome.ok_or("No enabled Fiote owns this session.".into()))
            {
                queue.entries[index].state = "failed".into();
                queue.entries[index].detail = error.clone();
                self.engine
                    .act(
                        Action::CreateMessage {
                            content: Vec::new(),
                            thread,
                            body: format!("Fiote could not start this assignment: {error}"),
                            author: Some(entry.fiote),
                            state: MessageState::Finished,
                            parent: None,
                            references: vec![],
                        },
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
            }
        }
        save(&self.directory.join("assignments.json"), &*queue)?;
        // Waiting entries are not work: configuring their connection wakes the worker.
        Ok(scanned || queue.entries.iter().any(|entry| matches!(entry.state.as_str(), "queued" | "running")))
    }

    pub(super) async fn retry_assignment(&self, record: &str, thread: &str) -> Result<(), String> {
        let mut queue = self.assignments.lock().await;
        if self.running.lock().await.contains_key(thread) {
            return Err("This task is already running.".into());
        }
        let entry = queue
            .entries
            .iter_mut()
            .find(|entry| entry.fiote == record && entry.thread.as_deref() == Some(thread))
            .ok_or("No assignment owns this thread.")?;
        entry.state = "queued".into();
        entry.detail.clear();
        save(&self.directory.join("assignments.json"), &*queue)?;
        self.assignment_wake.notify_one();
        Ok(())
    }

    /// Fiote `record`'s task sessions as the queue holds them, with no query (for
    /// [`Host::live_digest`]).
    pub(super) async fn task_entries(&self, record: &str) -> String {
        let queue = self.assignments.lock().await;
        let entries: Vec<&Entry> = queue.entries.iter().filter(|entry| entry.fiote == record).collect();
        serde_json::to_string(&entries).unwrap_or_default()
    }

    pub(super) async fn task_sessions(&self, record: &str) -> Result<Vec<TaskSession>, String> {
        let entries = self.assignments.lock().await.entries.clone();
        let mut result = Vec::new();
        for entry in entries.into_iter().filter(|entry| entry.fiote == record) {
            if let Some(thread) = entry.thread {
                let title = self
                    .record(&entry.task)
                    .await
                    .map(|row| row.head)
                    .unwrap_or_else(|_| entry.task.clone());
                result.push(TaskSession {
                    thread,
                    task: entry.task,
                    title,
                    state: entry.state,
                    detail: entry.detail,
                });
            }
        }
        Ok(result)
    }
}
