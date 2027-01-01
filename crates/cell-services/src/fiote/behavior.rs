use super::*;
use fiote::config::{Behavior, FioteChoice, Project, PromptSource};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

enum Seed {
    Live(String),
    Deleted,
    Missing,
}

fn joined(sources: &[PromptSource]) -> String {
    sources
        .iter()
        .map(|source| source.body.as_str())
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl Host {
    pub(super) async fn session_owner(&self, record: &str, thread: &str) -> Result<String, String> {
        if let Some(fiote) = self.conversation_fiote(record, thread).await? {
            if fiote != record && self.is_fiote(record).await? {
                return Ok(record.into());
            }
            return Ok(fiote);
        }
        if let Some(task) =
            store::records::get_extension(&self.engine.store.pool, thread, "lince.fiote-task")
                .await
                .map_err(|e| e.to_string())?
        {
            if task["task"] != record && task["fiote"] != record {
                return Err("This task session does not belong to the requested Record.".into());
            }
            return task["fiote"]
                .as_str()
                .map(str::to_string)
                .ok_or("Missing task Fiote.".into());
        }
        Ok(record.to_string())
    }

    pub(super) fn instruction_path(&self, thread: &str, fiote: &str) -> Result<PathBuf, String> {
        if !nucleus::valid_uid(thread, "r") || !nucleus::valid_uid(fiote, "r") {
            return Err("Choose a valid thread Record.".into());
        }
        Ok(self.run_path("instructions", thread, fiote))
    }

    pub(super) fn instruction_snapshot(
        &self,
        thread: &str,
        fiote: &str,
    ) -> Result<Option<serde_json::Value>, String> {
        match std::fs::read(self.instruction_path(thread, fiote)?) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| e.to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    pub(super) async fn thread_fiote(&self, thread: &str) -> Result<String, String> {
        self.thread_fiote_of(thread)
            .await?
            .ok_or_else(|| "No Fiote answers in this thread. Choose one in Participants.".into())
    }

    pub(super) async fn selected_fiote(&self, thread: &str, record: &str) -> Result<bool, String> {
        self.checked_thread(thread).await?;
        if record.is_empty() || record == "automatic" {
            return Ok(false);
        }
        let recipients = self.stored_recipients(thread)?.unwrap_or_default();
        if recipients.iter().any(|r| r.id == record) {
            return self.is_fiote(record).await;
        }
        if recipients.iter().any(|r| r.id == "automatic") {
            return Ok(self
                .intake_selection()
                .await?
                .is_some_and(|i| i.record == record));
        }
        Ok(false)
    }

    pub(super) async fn session_target(
        &self,
        thread: &str,
        record: Option<String>,
    ) -> Result<String, String> {
        let Some(record) = record else {
            return self.thread_fiote(thread).await;
        };
        if self.selected_fiote(thread, &record).await?
            || self.thread_fiote_of(thread).await?.as_deref() == Some(&record)
        {
            Ok(record)
        } else {
            Err("Choose a Fiote in this thread.".into())
        }
    }

    pub(super) async fn thread_fiote_of(&self, thread: &str) -> Result<Option<String>, String> {
        if !nucleus::valid_uid(thread, "r") {
            return Err("Choose a valid thread identifier.".into());
        }
        self.checked_thread(thread).await?;
        for recipient in self.stored_recipients(thread)?.unwrap_or_default() {
            if self.is_fiote(&recipient.id).await? {
                return Ok(Some(recipient.id));
            }
        }
        self.named_fiote(thread).await
    }

    pub(super) async fn named_fiote(&self, thread: &str) -> Result<Option<String>, String> {
        let pool = &self.engine.store.pool;
        let mut named = None;
        for (namespace, field) in [
            ("lince.fiote-task", "fiote"),
            (laboratory::NAMESPACE, "record"),
            ("lince.fiote-activation", "fiote"),
        ] {
            if let Some(value) = store::records::get_extension(pool, thread, namespace)
                .await
                .map_err(|error| error.to_string())?
                && let Some(fiote) = value[field].as_str()
            {
                named = Some(fiote.to_string());
                break;
            }
        }
        let Some(named) = named else {
            return Ok(None);
        };
        let Some(thread_of) = store::concepts::resolve(pool, "thread-of")
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        Ok(
            store::assertions::objects_from_subject(pool, thread, &thread_of)
                .await
                .map_err(|error| error.to_string())?
                .iter()
                .any(|parent| parent.uid == named)
                .then_some(named),
        )
    }

    pub(super) async fn behavior(&self, record: &str) -> Result<Behavior, String> {
        let config = store::records::get_extension(&self.engine.store.pool, record, "lince.fiote")
            .await
            .map_err(|error| error.to_string())?
            .unwrap_or_default();
        Ok(Behavior {
            prompt_parent: self
                .engine
                .fiote_parent(record)
                .await
                .map_err(|error| error.to_string())?,
            run_assigned: config["run_assigned"].as_bool().unwrap_or(false),
        })
    }

    pub(super) async fn fiote_choices(&self) -> Result<Vec<FioteChoice>, String> {
        let rows: Vec<(String, String, Option<String>)> = store::sqlx::query_as("SELECT r.uid, r.head, r.slug FROM record r JOIN record_extension e ON e.record_uid = r.uid WHERE e.namespace = 'lince.fiote' AND r.deleted_at IS NULL ORDER BY r.head, r.uid LIMIT 10001")
            .fetch_all(&self.engine.store.pool).await.map_err(|e| e.to_string())?;
        if rows.len() > 10_000 {
            return Err("Fiote discovery supports up to 10,000 Fiotes. Narrow the local hierarchy before using assistant discovery.".into());
        }
        let mut parents = match store::vocabulary::feature_read(&self.engine.store.pool, "ancestry")
            .await
            .map_err(|e| e.to_string())?
        {
            Some(predicate) => {
                let records: Vec<&str> = rows.iter().map(|(record, ..)| record.as_str()).collect();
                store::assertions::object_uids_from_subjects(
                    &self.engine.store.pool,
                    &records,
                    &predicate,
                )
                .await
                .map_err(|e| e.to_string())?
            }
            None => HashMap::new(),
        };
        let listed: std::collections::HashSet<String> =
            rows.iter().map(|(record, ..)| record.clone()).collect();
        Ok(rows
            .into_iter()
            .map(|(record, title, slug)| FioteChoice {
                slug,
                parent: parents
                    .remove(&record)
                    .filter(|parents| parents.len() == 1)
                    .and_then(|parents| parents.into_iter().next())
                    .filter(|parent| listed.contains(parent)),
                record,
                title,
                dashboard: None,
            })
            .collect())
    }

    pub(super) async fn dashboard_status(&self, record: &str) -> Result<Status, String> {
        let mut status = self.status(record).await?;
        let working: std::collections::HashSet<_> = self
            .running
            .lock()
            .await
            .values()
            .map(|run| run.record.clone())
            .collect();
        let mut signed_in = HashMap::new();
        for choice in &mut status.fiotes {
            let Ok(config) = self.load(&choice.record) else {
                continue;
            };
            let mut ready = false;
            let enabled = config
                .as_ref()
                .is_some_and(|config| config.settings.enabled);
            if let Some(config) = &config
                && config.settings.enabled
            {
                if let Some(agent) = &config.agent {
                    ready = !agent.requires_node()
                        && self
                            .agents
                            .info(&choice.record)
                            .await
                            .is_some_and(|info| info["connectionCheck"]["ready"] == true);
                } else if let Ok(method) = self.catalog.method(&config.settings) {
                    ready = if method.kind == fiote::adapters::AuthKind::None {
                        true
                    } else {
                        let slot = credentials::slot(&config.settings);
                        if let Some(&present) = signed_in.get(&slot) {
                            present
                        } else {
                            let present = self
                                .credentials
                                .key(&slot)
                                .await
                                .is_ok_and(|key| key.is_some());
                            signed_in.insert(slot, present);
                            present
                        }
                    };
                }
            }
            let (model, reasoning, fast) = match config {
                Some(Configuration {
                    agent: Some(agent), ..
                }) => (
                    agent
                        .options
                        .get("model")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned),
                    None,
                    false,
                ),
                Some(Configuration { settings, .. }) => (
                    (!settings.model.is_empty()).then_some(settings.model),
                    settings.reasoning,
                    settings.fast,
                ),
                None => (None, None, false),
            };
            choice.dashboard = Some(fiote::config::DashboardState {
                ready,
                model,
                reasoning,
                fast,
                working: working.contains(&choice.record),
                enabled,
            });
        }
        Ok(status)
    }

    pub(super) async fn prepare(&self, record: &str) -> Result<(), String> {
        self.engine
            .access_scope(true, async {
                self.prepare_inner(record)
                    .await
                    .map_err(engine::EngineError::Consequence)
            })
            .await
            .map_err(words)
    }

    async fn prepare_inner(&self, record: &str) -> Result<(), String> {
        let _guard = self.preparation.lock().await;
        self.record(record).await?;
        let root = self.seed_hierarchy().await?;
        if store::records::get_extension(&self.engine.store.pool, record, "lince.fiote")
            .await
            .map_err(|e| e.to_string())?
            .is_none()
        {
            self.engine
                .act(
                    Action::ConfigureFiote {
                        target: record.into(),
                        prompt_parent: root,
                        run_assigned: true,
                    },
                    None,
                )
                .await
                .map_err(|e| e.to_string())?;
        }
        if let Some(mut config) = self.load(record)? {
            if config.author != record {
                config.author = record.into();
                save(&self.path(record)?, &config)?;
            }
        }
        Ok(())
    }

    async fn seed_record(&self, path: &Path) -> Result<Seed, String> {
        let record = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<String>(&bytes).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        let Some(record) = record.filter(|uid| nucleus::valid_uid(uid, "r")) else {
            return Ok(Seed::Missing);
        };
        let state: Option<(bool, bool)> = store::sqlx::query_as(
            "SELECT r.deleted_at IS NOT NULL, e.record_uid IS NOT NULL
               FROM record r LEFT JOIN record_extension e ON e.record_uid = r.uid AND e.namespace = 'lince.fiote'
              WHERE r.uid = ?",
        )
        .bind(&record)
        .fetch_optional(&self.engine.store.pool)
        .await
        .map_err(|error| error.to_string())?;
        match state {
            Some((true, _)) => Ok(Seed::Deleted),
            Some((false, true)) => Ok(Seed::Live(record)),
            _ => Ok(Seed::Missing),
        }
    }

    pub(super) async fn seed_hierarchy(&self) -> Result<Option<String>, String> {
        let path = self.directory.join("default-fiote.json");
        let root = if let Seed::Live(root) = self.seed_record(&path).await? {
            root
        } else {
            if self.intake_selection().await?.is_some() {
                return Ok(None);
            }
            let root = self
                .engine
                .act(
                    Action::CreateAgent {
                        head: "Lince Fiote".into(),
                        operated_by: None,
                    },
                    None,
                )
                .await
                .map_err(|e| e.to_string())?
                .created
                .ok_or("Could not create the shared Fiote.")?;
            self.engine
                .act(
                    Action::EditRecordText {
                        target: root.clone(),
                        head: None,
                        body: Some(fiote::prompt::DEFAULT.into()),
                    },
                    None,
                )
                .await
                .map_err(|e| e.to_string())?;
            self.engine
                .act(
                    Action::ConfigureFiote {
                        target: root.clone(),
                        prompt_parent: None,
                        run_assigned: false,
                    },
                    None,
                )
                .await
                .map_err(|e| e.to_string())?;
            save(&path, &root)?;
            root
        };
        self.seed_development(&root).await?;
        Ok(Some(root))
    }

    pub(super) async fn directory(&self) -> Result<String, String> {
        self.engine
            .access_scope(true, async {
                let _guard = self.preparation.lock().await;
                self.seed_hierarchy()
                    .await
                    .map_err(engine::EngineError::Consequence)?;
                self.intake_selection()
                    .await
                    .map_err(engine::EngineError::Consequence)?
                    .map(|selection| selection.record)
                    .ok_or_else(|| {
                        engine::EngineError::Consequence(
                            "No Fiotes exist. Create a Fiote to use the assistant.".into(),
                        )
                    })
            })
            .await
            .map_err(words)
    }

    async fn seed_development(&self, root: &str) -> Result<(), String> {
        let path = self.directory.join("development-fiote.json");
        match self.seed_record(&path).await? {
            Seed::Live(record) if record != root => return Ok(()),
            Seed::Deleted => return Ok(()),
            _ => {}
        }
        let record = self
            .engine
            .act(
                Action::CreateAgent {
                    head: "Development Fiote".into(),
                    operated_by: None,
                },
                None,
            )
            .await
            .map_err(|e| e.to_string())?
            .created
            .ok_or("Could not create the development Fiote.")?;
        self.engine
            .act(
                Action::EditRecordText {
                    target: record.clone(),
                    head: None,
                    body: Some(fiote::prompt::DEVELOPMENT.into()),
                },
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
        self.engine
            .act(
                Action::ConfigureFiote {
                    target: record.clone(),
                    prompt_parent: Some(root.into()),
                    run_assigned: true,
                },
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
        self.fiote_thread(&record, "Thread 1").await?;
        save(&path, &record)
    }

    pub(super) async fn record_threads(
        &self,
        record: &str,
    ) -> Result<Vec<store::records::RecordRow>, String> {
        match store::concepts::resolve(&self.engine.store.pool, "thread-of")
            .await
            .map_err(|e| e.to_string())?
        {
            Some(predicate) => {
                store::assertions::subjects_pointing_to(&self.engine.store.pool, &predicate, record)
                    .await
                    .map_err(|e| e.to_string())
            }
            None => Ok(Vec::new()),
        }
    }

    pub(super) async fn prompt_sources(&self, record: &str) -> Result<Vec<PromptSource>, String> {
        let mut visited = BTreeSet::new();
        let mut next = Some(record.to_string());
        let mut sources = Vec::new();
        let mut bytes = 0;
        while let Some(uid) = next {
            if !visited.insert(uid.clone()) || visited.len() > 32 {
                return Err("Prompt ancestry contains a cycle or exceeds 32 Records.".into());
            }
            let row = self.record(&uid).await?;
            bytes += row.body.len() + row.head.len();
            if bytes > 64 * 1024 {
                return Err(
                    "Inherited instructions exceed 64 KiB. Shorten the prompt Records.".into(),
                );
            }
            let revision = Sha256::digest(row.body.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            sources.push(PromptSource {
                record: uid.clone(),
                title: row.head,
                body: row.body,
                revision,
            });
            next = self.behavior(&uid).await?.prompt_parent;
        }
        sources.reverse();
        Ok(sources)
    }

    pub(super) async fn refresh_instructions(
        &self,
        record: &str,
        thread: &str,
    ) -> Result<(), String> {
        self.engine
            .access_scope(true, async {
                self.refresh_instructions_inner(record, thread)
                    .await
                    .map_err(engine::EngineError::Consequence)
            })
            .await
            .map_err(words)
    }

    async fn refresh_instructions_inner(&self, record: &str, thread: &str) -> Result<(), String> {
        let running = self.running.lock().await;
        if running.contains_key(&(thread.to_string(), record.to_string())) {
            return Err("Stop or finish this turn before updating its instructions.".into());
        }
        if !self
            .record_threads(record)
            .await?
            .iter()
            .any(|row| row.uid == thread)
            && self.conversation_fiote(record, thread).await?.as_deref() != Some(record)
            && !self
                .stored_recipients(thread)?
                .is_some_and(|recipients| recipients.iter().any(|kept| kept.id == record))
            && self.instruction_snapshot(thread, record)?.is_none()
        {
            return Err("This thread does not belong to this Fiote.".into());
        }
        self.pin_instructions(record, thread).await?;
        self.agents.close_thread(thread, record).await;
        let path = self.run_path("agent-session", thread, record);
        if path.exists() {
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    async fn pin_instructions(
        &self,
        record: &str,
        thread: &str,
    ) -> Result<serde_json::Value, String> {
        let sources = self.prompt_sources(record).await?;
        let system = joined(&sources);
        let value = serde_json::json!({"fiote":record,"sources":sources,"system":system});
        if serde_json::to_vec(&value).map_err(|e| e.to_string())?.len() > 96 * 1024 {
            return Err("The instruction snapshot exceeds 96 KiB.".into());
        }
        let revisions: Vec<_> = sources
            .iter()
            .map(|source| (source.record.as_str(), source.revision.as_str()))
            .collect();
        self.engine
            .record_fiote_session(thread, record, &revisions)
            .await
            .map_err(|e| e.to_string())?;
        save(&self.instruction_path(thread, record)?, &value)?;
        Ok(value)
    }

    pub(super) async fn session_instructions(
        &self,
        record: &str,
        thread: &str,
    ) -> Result<String, String> {
        let value = match self.instruction_snapshot(thread, record)? {
            Some(value) if value["fiote"] == record => value,
            Some(_) => return Err("This session is pinned to another Fiote.".into()),
            None => self.pin_instructions(record, thread).await?,
        };
        for source in value["sources"]
            .as_array()
            .ok_or("Missing instruction sources.")?
        {
            self.record(source["record"].as_str().ok_or("Missing prompt Record.")?)
                .await?;
        }
        let sources: Vec<PromptSource> =
            serde_json::from_value(value["sources"].clone()).map_err(|e| e.to_string())?;
        Ok(joined(&sources))
    }

    pub(super) async fn startup_context(
        &self,
        thread: &str,
        project: Option<&Project>,
        library: &skills::Library,
        scope: Option<ProjectScope>,
    ) -> Result<Vec<(String, String)>, String> {
        let mut inputs =
            if project.is_some_and(|p| p.policy.goal == fiote::config::ProjectGoal::Investigate) {
                Vec::new()
            } else {
                library.startup()?
            };
        if scope.is_some_and(|access| access != ProjectScope::Unrestricted) && project.is_none() {
            inputs.retain(|(label, _)| label != "Skill using-skills");
        }
        if let Some(handoff) =
            store::records::get_extension(&self.engine.store.pool, thread, "lince.fiote-handoff")
                .await
                .map_err(|e| e.to_string())?
        {
            inputs.push(("Delegated conversation".into(), handoff.to_string()));
        }
        if let Some(task) =
            store::records::get_extension(&self.engine.store.pool, thread, "lince.fiote-task")
                .await
                .map_err(|e| e.to_string())?
        {
            let uid = task["task"].as_str().ok_or("Missing task Record.")?;
            let row = self.record(uid).await?;
            inputs.push((
                format!("Assigned task Record {uid}"),
                format!("{}\n{}", row.head, row.body),
            ));
        }
        if let Some(project) = project {
            use fiote::config::ProjectGoal;
            let mut details = format!(
                "{}\nAccess: {}.",
                project.directory.display(),
                project.effective_access()
            );
            details.push_str(match project.policy.goal {
                ProjectGoal::Requested => "",
                ProjectGoal::Investigate => " Investigate only. Report evidence and uncertainties without changing files.",
                ProjectGoal::Implement => " Make the requested edit and review the diff.",
                ProjectGoal::Verify => " Implement, check, repair and rerun relevant tests when allowed.",
                ProjectGoal::Complete => " Implement, verify, repair and deliver only as authorized. Distinguish local changes from publication.",
            });
            if project.effective_access() == "commands" {
                details.push_str(match scope.unwrap_or_default() {
                    ProjectScope::Folder => " Commands are confined to the project, offline.",
                    ProjectScope::Bypass => " Commands can also read visible sibling folders. Write only inside this project. Offline.",
                    ProjectScope::Unrestricted => " Commands run with full host access, including files outside this folder and the network.",
                });
            }
            inputs.push(("Working directory".into(), details));
            if library.options.project_guidance
                && let Some(guidance) = fiote::tools::project_guidance(&project.directory)?
            {
                inputs.push(("Project guidance from AGENTS.md".into(), guidance));
            }
        }
        Ok(inputs)
    }

    pub(super) async fn conversation_fiote(
        &self,
        record: &str,
        thread: &str,
    ) -> Result<Option<String>, String> {
        let Some(value) =
            store::records::get_extension(&self.engine.store.pool, thread, "lince.fiote-session")
                .await
                .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        if session_fiotes(&value).iter().any(|fiote| fiote == record) {
            return Ok(Some(record.into()));
        }
        let Some(fiote) = value["fiote"].as_str() else {
            return Ok(None);
        };
        if self
            .record_threads(record)
            .await?
            .iter()
            .any(|row| row.uid == thread)
        {
            return Ok(Some(fiote.into()));
        }
        Ok(None)
    }

    pub(super) async fn thread_participant(
        &self,
        thread: &str,
        fiote: &str,
    ) -> Result<bool, String> {
        if self.selected_fiote(thread, fiote).await?
            || self.thread_fiote_of(thread).await?.as_deref() == Some(fiote)
        {
            return Ok(true);
        }
        Ok(
            store::records::get_extension(&self.engine.store.pool, thread, "lince.fiote-session")
                .await
                .map_err(|e| e.to_string())?
                .is_some_and(|value| session_fiotes(&value).iter().any(|kept| kept == fiote)),
        )
    }
}

pub(super) fn session_fiotes(value: &serde_json::Value) -> Vec<String> {
    value["fiotes"]
        .as_object()
        .map(|fiotes| fiotes.keys().cloned().collect())
        .unwrap_or_default()
}
