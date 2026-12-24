//! Runs keyed by thread and Fiote: several Fiotes reply in one thread, each with its own files,
//! and a message sent while a Fiote is busy waits for it. When that reply ends, the Fiote
//! answers everything that waited in one following reply.

use super::*;

/// The runs in progress, by thread and Fiote.
pub(super) type Runs = HashMap<(String, String), Running>;

/// The most messages that wait for one Fiote in one thread.
const WAITING_LIMIT: usize = 64;

pub(super) trait InThread {
    /// Whether any Fiote is replying in `thread`.
    fn in_thread(&self, thread: &str) -> bool;
}

impl InThread for Runs {
    fn in_thread(&self, thread: &str) -> bool {
        self.keys().any(|(running, _)| running == thread)
    }
}

/// The replies Fiote `fiote` writes now, by thread and Fiote.
pub(super) fn replies_of(running: &Runs, fiote: &str) -> Vec<(String, String)> {
    running
        .iter()
        .filter(|(_, run)| run.record == fiote)
        .map(|(key, _)| key.clone())
        .collect()
}

/// What a run answers.
pub(super) enum Input {
    /// A new message, saved by the run before its reply.
    Create,
    /// Messages already in the thread, oldest first. The reply answers them together.
    Posted(Vec<String>),
}

/// A Fiote addressed by a message, with its configuration.
pub(super) struct Target {
    pub(super) record: store::records::RecordRow,
    pub(super) config: Configuration,
}

/// Whom "automatic" asks to answer one message.
pub(super) enum Automatic {
    /// The Fiote the hierarchy picked, ready to answer.
    Picked(Target),
    /// The Fiote it picked, which cannot answer, and why.
    Unable(String, String),
    /// Why no Fiote could be picked.
    Nobody(String),
}

/// Messages waiting for a busy Fiote, or for a free run.
pub(super) struct Waiting {
    pub(super) thread: String,
    pub(super) fiote: String,
    pub(super) messages: Vec<String>,
}

impl Host {
    /// A run's file for one thread and one Fiote.
    pub(super) fn run_path(&self, prefix: &str, thread: &str, fiote: &str) -> PathBuf {
        self.directory
            .join(format!("{prefix}-{thread}-{fiote}.json"))
    }

    /// Keeps `messages` for Fiote `fiote` in `thread` until it is free.
    pub(super) async fn wait_for(&self, thread: &str, fiote: &str, messages: Vec<String>) {
        let mut waiting = self.waiting.lock().await;
        if let Some(entry) = waiting
            .iter_mut()
            .find(|entry| entry.thread == thread && entry.fiote == fiote)
        {
            for message in messages {
                if !entry.messages.contains(&message) {
                    entry.messages.push(message);
                }
            }
            let excess = entry.messages.len().saturating_sub(WAITING_LIMIT);
            entry.messages = entry.messages.split_off(excess);
        } else {
            waiting.push(Waiting {
                thread: thread.into(),
                fiote: fiote.into(),
                messages,
            });
        }
        drop(waiting);
        self.changes.bump();
    }

    /// Stops every reply in `thread` and clears what waited there. The Fiotes it stopped.
    ///
    /// The runs stay locked until what waited is cleared, so a run ending meanwhile cannot start
    /// a waiting message.
    pub(super) async fn stop_thread(&self, thread: &str) -> Vec<String> {
        let running = self.running.lock().await;
        let mut stopped: Vec<String> = Vec::new();
        for ((replying, fiote), run) in running.iter() {
            if replying == thread {
                let _ = run.stop.send(true);
                stopped.push(fiote.clone());
            }
        }
        self.waiting.lock().await.retain(|entry| {
            if entry.thread != thread {
                return true;
            }
            if !stopped.contains(&entry.fiote) {
                stopped.push(entry.fiote.clone());
            }
            false
        });
        self.end_talk(thread).await;
        drop(running);
        self.changes.bump();
        stopped
    }

    /// Stops Fiote `fiote`'s reply in `thread` and clears what waited for it. Whether there
    /// was anything to stop.
    pub(super) async fn stop_fiote(&self, thread: &str, fiote: &str) -> bool {
        let running = self.running.lock().await;
        let stopped = running
            .get(&(thread.to_string(), fiote.to_string()))
            .map(|run| {
                let _ = run.stop.send(true);
            })
            .is_some();
        let mut waiting = self.waiting.lock().await;
        let before = waiting.len();
        waiting.retain(|entry| entry.thread != thread || entry.fiote != fiote);
        let cleared = waiting.len() != before;
        drop(waiting);
        // Fiotes answering each other stop here too, until a person writes.
        self.end_talk(thread).await;
        drop(running);
        self.changes.bump();
        stopped || cleared
    }

    /// Starts what waited, as runs free up. Called when a run ends.
    pub(super) fn dispatch_waiting(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let result = self
                .engine
                .access_scope(true, async {
                    self.dispatch_waiting_inner()
                        .await
                        .map_err(engine::EngineError::Consequence)
                })
                .await;
            if let Err(error) = result {
                tracing::warn!(%error, "Could not start a waiting Fiote reply");
            }
        })
    }

    async fn dispatch_waiting_inner(&self) -> Result<(), String> {
        let mut running = self.running.lock().await;
        while running.len() < 8 {
            let next = {
                let mut waiting = self.waiting.lock().await;
                waiting
                    .iter()
                    .position(|entry| {
                        !running.contains_key(&(entry.thread.clone(), entry.fiote.clone()))
                    })
                    .map(|index| waiting.remove(index))
            };
            let Some(next) = next else {
                break;
            };
            self.changes.bump();
            if next.messages.is_empty() {
                continue;
            }
            if let Err(error) = Box::pin(self.start_waiting(&mut running, &next)).await {
                self.failed_reply(&next.thread, &next.fiote, next.messages.last(), &error)
                    .await;
            }
        }
        Ok(())
    }

    /// One reply from Fiote `waiting.fiote` to every message that waited for it. What another
    /// Fiote wrote comes with its name.
    pub(super) async fn start_waiting(
        &self,
        running: &mut Runs,
        waiting: &Waiting,
    ) -> Result<(), String> {
        let config = self
            .load(&waiting.fiote)?
            .ok_or("Configure this Fiote before it can answer.")?;
        if !config.settings.enabled {
            return Err("This Fiote is off and did not answer.".into());
        }
        let record = self.record(&waiting.fiote).await?;
        let mut bodies = Vec::new();
        let mut content = Vec::new();
        for message in &waiting.messages {
            let row = self.record(message).await?;
            let author =
                store::records::get_extension(&self.engine.store.pool, message, "lince.message")
                    .await
                    .map_err(|error| error.to_string())?
                    .and_then(|metadata| metadata["author"].as_str().map(str::to_string));
            let mut text = row.body;
            if let Some(author) = author
                && author != config.author
                && self.is_fiote(&author).await?
            {
                text = format!("{} wrote:\n{text}", self.record(&author).await?.head);
            }
            bodies.push(text);
            content.extend(
                store::message_content::load(&self.engine.store.pool, message)
                    .await
                    .map_err(|error| error.to_string())?,
            );
        }
        if nucleus::message::validate(&content).is_err() {
            content.clear();
        }
        let body = bodies.join("\n\n");
        Box::pin(self.start_run(
            running,
            Target { record, config },
            &waiting.thread,
            &body,
            &content,
            None,
            Input::Posted(waiting.messages.clone()),
        ))
        .await
        .map(|_| ())
    }

    /// Saves, in place of a reply, why Fiote `fiote` could not answer `parent`: the thread shows
    /// it as failed until the Fiote is asked again.
    pub(super) async fn failed_reply(
        &self,
        thread: &str,
        fiote: &str,
        parent: Option<&String>,
        error: &str,
    ) {
        let author = self
            .load(fiote)
            .ok()
            .flatten()
            .map_or_else(|| fiote.to_string(), |config| config.author);
        let result = async {
            let reply = self
                .engine
                .act(
                    Action::CreateMessage {
                        content: Vec::new(),
                        thread: thread.into(),
                        body: String::new(),
                        author: Some(author),
                        state: MessageState::Writing,
                        parent: parent.cloned(),
                        references: Vec::new(),
                    },
                    None,
                )
                .await?
                .created
                .ok_or_else(|| engine::EngineError::Consequence("No reply was created.".into()))?;
            self.engine
                .act(
                    Action::ReviseMessage {
                        message: reply,
                        body: format!("Fiote could not answer: {error}"),
                        state: MessageState::Interrupted,
                    },
                    None,
                )
                .await
        }
        .await;
        if let Err(error) = result {
            tracing::warn!(%error, "Could not save why a Fiote did not answer");
        }
    }

    /// Asks Fiote `fiote` again in `thread`: one run answering the message its last reply
    /// answered and what people wrote after it, posted once. Repeated
    /// requests while that reply is running or waiting coalesce.
    pub(super) async fn ask_again(&self, thread: &str, fiote: &str) -> Result<(), String> {
        self.engine
            .access_scope(true, async {
                self.ask_again_inner(thread, fiote)
                    .await
                    .map_err(engine::EngineError::Consequence)
            })
            .await
            .map_err(words)
    }

    async fn ask_again_inner(&self, thread: &str, fiote: &str) -> Result<(), String> {
        if !nucleus::valid_uid(thread, "r") || !nucleus::valid_uid(fiote, "r") {
            return Err("Choose a valid thread and Fiote.".into());
        }
        if self.record(thread).await?.kind != RecordKind::Thread.as_str() {
            return Err("Choose a thread for this conversation.".into());
        }
        let config = self
            .load(fiote)?
            .ok_or("Configure this Fiote before asking it again.")?;
        if !config.settings.enabled {
            return Err("Turn this Fiote on before asking it again.".into());
        }
        // Serialize the lookup with dispatch. A double click during a
        // provider repair must never enqueue the running prompt a second time.
        let mut running = self.running.lock().await;
        let key = (thread.to_owned(), fiote.to_owned());
        if running.get(&key).is_some_and(|run| !*run.stop.borrow()) {
            return Ok(());
        }
        let messages = self.unanswered(thread, &config.author).await?;
        if messages.is_empty() {
            return Err("Nothing in this thread waits for this Fiote's answer.".into());
        }
        let queued = self
            .waiting
            .lock()
            .await
            .iter()
            .any(|q| q.thread == thread && q.fiote == fiote);
        if running.contains_key(&key) || running.len() >= 8 || queued {
            self.wait_for(thread, fiote, messages).await;
            return Ok(());
        }
        let next = Waiting {
            thread: thread.into(),
            fiote: fiote.into(),
            messages,
        };
        Box::pin(self.start_waiting(&mut running, &next)).await
    }

    /// What Fiote `author` is asked again in `thread`, oldest first: the message its latest reply
    /// answered and what people (not Fiotes) wrote after it. With no reply of its own, the latest
    /// message a person wrote.
    async fn unanswered(&self, thread: &str, author: &str) -> Result<Vec<String>, String> {
        let pool = &self.engine.store.pool;
        let Some(message_in) = store::concepts::resolve(pool, "message-in")
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(Vec::new());
        };
        let reply_to = store::concepts::resolve(pool, "reply-to")
            .await
            .map_err(|error| error.to_string())?;
        let replied: Option<Option<String>> = store::sqlx::query_scalar(
            "SELECT (SELECT r.object_uid FROM record_assertion r
                      WHERE r.subject_uid = m.uid AND r.predicate_uid = ?3
                        AND r.retracted_at IS NULL AND r.object_uid IS NOT NULL
                      LIMIT 1)
               FROM record_assertion a
               JOIN record m ON m.uid = a.subject_uid AND m.kind = 'message' AND m.deleted_at IS NULL
               JOIN record_extension e ON e.record_uid = m.uid AND e.namespace = 'lince.message'
              WHERE a.object_uid = ?1 AND a.predicate_uid = ?2 AND a.retracted_at IS NULL
                AND json_extract(e.fds, '$.author') = ?4
                AND NOT EXISTS (SELECT 1 FROM record_extension t
                                 WHERE t.record_uid = m.uid AND t.namespace = 'lince.tool-call')
              ORDER BY m.created_at DESC, m.uid DESC LIMIT 1",
        )
        .bind(thread)
        .bind(&message_in)
        .bind(reply_to.as_deref().unwrap_or_default())
        .bind(author)
        .fetch_optional(pool)
        .await
        .map_err(|error| error.to_string())?;
        // Messages by people: their author is no Fiote, and they are no tool step.
        let people = "FROM record_assertion a
               JOIN record m ON m.uid = a.subject_uid AND m.kind = 'message' AND m.deleted_at IS NULL
               JOIN record_extension e ON e.record_uid = m.uid AND e.namespace = 'lince.message'
              WHERE a.object_uid = ?1 AND a.predicate_uid = ?2 AND a.retracted_at IS NULL
                AND NOT EXISTS (SELECT 1 FROM record_extension f
                                 WHERE f.record_uid = json_extract(e.fds, '$.author')
                                   AND f.namespace = 'lince.fiote')
                AND NOT EXISTS (SELECT 1 FROM record_extension t
                                 WHERE t.record_uid = m.uid AND t.namespace = 'lince.tool-call')";
        let Some(Some(parent)) = replied else {
            let latest: Option<String> = store::sqlx::query_scalar(store::sqlx::AssertSqlSafe(
                format!("SELECT m.uid {people} ORDER BY m.created_at DESC, m.uid DESC LIMIT 1"),
            ))
            .bind(thread)
            .bind(&message_in)
            .fetch_optional(pool)
            .await
            .map_err(|error| error.to_string())?;
            return Ok(latest.into_iter().collect());
        };
        let after: Vec<String> = store::sqlx::query_scalar(store::sqlx::AssertSqlSafe(format!(
            "SELECT m.uid {people}
                AND (m.created_at, m.uid) > (SELECT p.created_at, p.uid FROM record p WHERE p.uid = ?3)
              ORDER BY m.created_at, m.uid LIMIT {}",
            WAITING_LIMIT - 1
        )))
        .bind(thread)
        .bind(&message_in)
        .bind(&parent)
        .fetch_all(pool)
        .await
        .map_err(|error| error.to_string())?;
        Ok(std::iter::once(parent).chain(after).collect())
    }

    /// Ends the run `stop` belongs to: forgets it, unless a newer run took its place, and starts
    /// what waited.
    pub(super) async fn run_ended(&self, run: &(String, String), stop: &watch::Sender<bool>) {
        {
            let mut running = self.running.lock().await;
            if running
                .get(run)
                .is_some_and(|current| current.stop.same_channel(stop))
            {
                running.remove(run);
            }
        }
        self.changes.bump();
        if !self.waiting.lock().await.is_empty() {
            self.dispatch_waiting().await;
        }
    }

    /// The Fiote the hierarchy picks for a message sent to "automatic", as the assistant entry
    /// picks one, held to what that entry requires: configured, on, and no Node.js launcher.
    pub(super) async fn automatic_target(&self) -> Result<Automatic, String> {
        let Some(intake) = self.intake_selection().await? else {
            return Ok(Automatic::Nobody("there is no Fiote to pick.".into()));
        };
        let record = self.record(&intake.record).await?;
        let reason = match self.load(&intake.record)? {
            None => "No model was set when you sent this message.".into(),
            Some(config) if !config.settings.enabled => {
                format!("{}, the Fiote picked for it, is off.", record.head)
            }
            Some(config)
                if config
                    .agent
                    .as_ref()
                    .is_some_and(|agent| agent.requires_node()) =>
            {
                format!(
                    "{}, the Fiote picked for it, uses a Node.js launcher, which is not supported.",
                    record.head
                )
            }
            Some(config) => return Ok(Automatic::Picked(Target { record, config })),
        };
        Ok(Automatic::Unable(intake.record, reason))
    }

    /// Apply this speaker's settings and return whether it must answer without tools.
    /// Read both from the same snapshot, even if the person changes them during a turn.
    pub(super) async fn apply_thread_choice(
        &self,
        thread: &str,
        fiote: &str,
        config: &mut Configuration,
    ) -> Result<bool, String> {
        let Some(choice) = self.thread_choice(thread, fiote)? else {
            return Ok(false);
        };
        if let Some(agent) = &mut config.agent {
            if choice.chat_only {
                return Err("Chat only requires a model account. Turn it off in Thread details before using an agent program.".into());
            }
            if !choice.model.is_empty() {
                agent
                    .options
                    .insert("model".into(), serde_json::Value::String(choice.model));
            }
            return Ok(false);
        }
        if choice.uses_own_model() {
            return Ok(choice.chat_only);
        }
        if !choice.account.is_empty() && choice.account != credentials::slot(&config.settings) {
            let account = self.account_settings(&choice.account).await?.ok_or(
                "The account chosen for this thread is no longer on this computer. Choose another in the thread's choices.",
            )?;
            config.settings.provider = account.provider;
            config.settings.auth_method = account.auth_method;
            config.settings.endpoint = account.endpoint;
            config.settings.account = account.account;
        }
        if !choice.model.is_empty() {
            config.settings.model = choice.model;
        }
        // An explicit model choice keeps Automatic as well as a named level.
        // Following the Fiote's own settings returned above.
        config.settings.reasoning = choice.reasoning;
        config.settings.fast = choice.fast;
        self.catalog.validate(&mut config.settings)?;
        Ok(choice.chat_only)
    }

    /// The settings of a model account, by its credential slot, as a Fiote saved or uses them.
    async fn account_settings(&self, account: &str) -> Result<Option<Settings>, String> {
        for choice in self.fiote_choices().await? {
            if let Some(config) = self.load(&choice.record).ok().flatten()
                && config.agent.is_none()
                && credentials::slot(&config.settings) == account
            {
                return Ok(Some(config.settings));
            }
            let Ok(saved) = self.profiles(&choice.record) else {
                continue;
            };
            for profile in saved.entries {
                if let fiote::connection::Connection::Model { settings } = profile.connection
                    && credentials::slot(&settings) == account
                {
                    return Ok(Some(settings));
                }
            }
        }
        Ok(None)
    }
}
