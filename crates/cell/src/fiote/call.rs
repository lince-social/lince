//! Call input is shared, untrusted conversation. It never inherits a personal
//! agent's tools, filesystem grants, instructions or private thread history.
use super::{Action, Host, Message, MessageState, Secret};
use serde_json::Value;

impl Host {
    pub fn call_epoch(&self) -> u64 {
        self.call_epoch.load(std::sync::atomic::Ordering::Acquire)
    }

    pub async fn call_choices(&self) -> Result<Vec<(String, String, String, bool)>, String> {
        let mut choices = Vec::new();
        for choice in self.fiote_choices().await? {
            let (model, native) = match self.load(&choice.record)? {
                Some(config) if !config.settings.enabled => continue,
                Some(config) if config.agent.is_none() => (config.settings.model, true),
                _ => (
                    "Use local notes or choose a multimodal endpoint".to_owned(),
                    false,
                ),
            };
            choices.push((choice.record, choice.title, model, native));
        }
        Ok(choices)
    }

    pub async fn call_preferences(&self, uid: &str, save: Option<Value>) -> Result<Value, String> {
        if !nucleus::valid_uid(uid, "r") {
            return Err("Unknown Fiote".into());
        }
        let slot = format!("call-profile-{uid}");
        if let Some(value) = save {
            let json = value.to_string();
            if json.len() > 8192 {
                return Err("Call profile is too large".into());
            }
            self.credentials.put(slot, Secret(json)).await?;
            return Ok(value);
        }
        self.credentials
            .key(&slot)
            .await?
            .map_or(Ok(Value::Null), |s| {
                serde_json::from_str(&s.0)
                    .map_err(|_| "Cannot read this Fiote's call settings".into())
            })
    }

    pub async fn call_answer(
        &self,
        target: &str,
        policy: String,
        text: String,
        pictures: Vec<String>,
    ) -> Result<String, String> {
        let message = if pictures.is_empty() {
            Message::User(text)
        } else {
            Message::RichUser {
                text,
                content: pictures
                    .into_iter()
                    .enumerate()
                    .map(|(i, data)| nucleus::message::MessagePart::Attachment {
                        name: format!("frame-{i}.jpg"),
                        mime_type: "image/jpeg".into(),
                        data,
                    })
                    .collect(),
            }
        };
        self.with_voice_provider(target, |provider| async move {
            if let Message::RichUser { content, .. } = &message {
                provider.validate_content(content)?;
            }
            let reply = provider.complete(&policy, &[message], &[]).await?;
            if !reply.calls.is_empty() {
                return Err("A call cannot grant tool access.".into());
            }
            Ok(reply.text)
        })
        .await
    }

    pub async fn check_call_agent(&self, target: &str) -> Result<(), String> {
        self.record(target).await?;
        if self.load(target)?.is_some_and(|s| !s.settings.enabled)
            || store::records::get_extension(&self.engine.store.pool, target, "lince.fiote")
                .await
                .map_err(|e| e.to_string())?
                .is_none()
        {
            return Err("This Fiote is disabled or no longer available.".into());
        }
        Ok(())
    }

    /// Only the local user's explicit button can initiate a personal tool-enabled task.
    pub async fn call_task(&self, target: String, text: String) -> Result<String, String> {
        let result = self
            .assistant_send(fiote::assistant::EntryRequest {
                request_id: nucleus::new_uid("task"),
                target: Some(target),
                text,
                content: vec![],
            })
            .await?;
        result
            .thread
            .ok_or_else(|| "Check the task in Fiote.".into())
    }

    pub async fn save_call_transcript(&self, thread: &str, body: String) -> Result<String, String> {
        let record = self.record(thread).await?;
        self.engine
            .act(
                Action::CreateRecord {
                    slug: None,
                    kind: nucleus::RecordKind::Plain,
                    head: format!("Call transcript · {}", record.head),
                    body,
                    quantity: 0.0,
                },
                None,
            )
            .await
            .map_err(|e| e.to_string())?
            .created
            .ok_or_else(|| "Transcript was not saved.".into())
    }

    pub async fn call_post(
        &self,
        thread: String,
        target: String,
        body: String,
    ) -> Result<(), String> {
        self.check_call_agent(&target).await?;
        // Private-conversation transport signs messages as the owner's identity.
        // Keep the bot attribution and feedback guard even through that transport.
        let author = self.record(&target).await?;
        let name: String = author
            .head
            .chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect();
        let body = format!("[Fiote · {name}] {body}");
        self.engine
            .act(
                Action::CreateMessage {
                    thread,
                    author: Some(target),
                    body,
                    state: MessageState::Finished,
                    parent: None,
                    references: vec![],
                    content: vec![],
                },
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// New human chat only. The first read sets the boundary without returning history.
    /// The cursor keeps edits and deletions from reactivating old requests.
    pub async fn call_chat(
        &self,
        thread: &str,
        after: &mut Option<(String, String)>,
    ) -> Result<Vec<(String, String)>, String> {
        let pool = &self.engine.store.pool;
        let Some(predicate) = store::concepts::resolve(pool, "message-in")
            .await
            .map_err(|e| e.to_string())?
        else {
            after.get_or_insert_with(Default::default);
            return Ok(Vec::new());
        };
        let start = after.is_none();
        let (at, id) = after.clone().unwrap_or_default();
        let rows:Vec<(String,String,String,String)>=store::sqlx::query_as(
            "SELECT m.created_at,m.uid,json_extract(e.fds,'$.author'),substr(m.body,1,4096)
            FROM record m JOIN record_extension e ON e.record_uid=m.uid AND e.namespace='lince.message'
            WHERE m.kind='message' AND m.deleted_at IS NULL AND (m.created_at,m.uid)>(?1,?2)
              AND m.body NOT LIKE '[Fiote · %' AND m.quantity_mantissa!='0' AND m.quantity_mantissa NOT LIKE '-%'
              AND json_extract(e.fds,'$.state')='finished' AND json_type(e.fds,'$.author')='text'
              AND EXISTS (SELECT 1 FROM record_assertion_link a WHERE a.subject_uid=m.uid
                  AND a.target_uid=?3 AND a.retracted_at IS NULL AND (a.predicate_uid=?4 OR a.predicate_uid IN
                     (SELECT c.concept_uid FROM vocabulary_feature f JOIN vocabulary_role_concept c
                         ON c.role_uid=f.role_uid WHERE f.feature=?5)))
              AND NOT EXISTS (SELECT 1 FROM record_extension x WHERE
                 (x.record_uid=json_extract(e.fds,'$.author') AND x.namespace='lince.fiote')
                 OR (x.record_uid=m.uid AND x.namespace='lince.tool-call'))
            ORDER BY m.created_at DESC,m.uid DESC LIMIT 48")
            .bind(&at).bind(&id).bind(thread).bind(&predicate).bind(predicate.strip_prefix("feature:"))
            .fetch_all(pool).await.map_err(|e|e.to_string())?;
        if let Some((time, uid, _, _)) = rows.first() {
            *after = Some((time.clone(), uid.clone()));
        }
        if start {
            after.get_or_insert_with(Default::default);
            return Ok(Vec::new());
        }
        Ok(rows
            .into_iter()
            .rev()
            .map(|(_, _, author, text)| (author, text))
            .collect())
    }
}
