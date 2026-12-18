//! Fiotes answering each other in a thread. When a Fiote's finished reply mentions another Fiote,
//! that Fiote answers it too, in the same thread, within a budget that a person's message renews:
//! at most four such replies after each message of a person, never a Fiote answering itself, and
//! the same two Fiotes at most twice in a row. Stop ends it until a person writes again.

use super::*;

/// The most Fiote-to-Fiote replies after one message of a person.
pub(super) const TALK_LIMIT: u8 = 4;

/// The most replies in a row between the same two Fiotes.
const PAIR_LIMIT: u8 = 2;

/// One thread's talk since a person last wrote there.
#[derive(Default)]
pub(super) struct Talk {
    used: u8,
    /// The two Fiotes of the latest reply, in order.
    pair: Option<(String, String)>,
    /// Replies in a row between them.
    streak: u8,
    /// Stop ended it.
    ended: bool,
}

impl Talk {
    /// Everything it holds, for a thread's digest.
    pub(super) fn digest(&self) -> (u8, Option<(String, String)>, u8, bool) {
        (self.used, self.pair.clone(), self.streak, self.ended)
    }
}

impl Talk {
    /// Whether `to` may answer the mention of `from`, counting the reply if it may.
    fn admit(&mut self, from: &str, to: &str) -> bool {
        if self.ended || from == to || self.used >= TALK_LIMIT {
            return false;
        }
        let pair = if from < to {
            (from.to_string(), to.to_string())
        } else {
            (to.to_string(), from.to_string())
        };
        let streak = if self.pair.as_ref() == Some(&pair) {
            self.streak + 1
        } else {
            1
        };
        if streak > PAIR_LIMIT {
            return false;
        }
        self.pair = Some(pair);
        self.streak = streak;
        self.used += 1;
        true
    }
}

impl Host {
    /// A person wrote in `thread`: its Fiotes may answer each other again.
    pub(super) async fn person_wrote(&self, thread: &str) {
        self.talks.lock().await.remove(thread);
    }

    /// Stop ended the talk in `thread` until a person writes there again.
    pub(super) async fn end_talk(&self, thread: &str) {
        self.talks
            .lock()
            .await
            .entry(thread.to_string())
            .or_default()
            .ended = true;
    }

    /// Stop ended every talk.
    pub(super) async fn end_all_talk(&self) {
        for talk in self.talks.lock().await.values_mut() {
            talk.ended = true;
        }
    }

    /// The Fiote-to-Fiote replies `thread` used since a person last wrote, and the most it may
    /// use, while that talk goes on.
    pub(super) async fn talk_budget(&self, thread: &str) -> Option<(u8, u8)> {
        self.talks
            .lock()
            .await
            .get(thread)
            .filter(|talk| talk.used > 0 && !talk.ended)
            .map(|talk| (talk.used, TALK_LIMIT))
    }

    /// After Fiote `fiote`'s reply ended in `message` with the text `body`, each Fiote the text
    /// mentions answers that message, within the thread's budget. Boxed: a run that ends calls
    /// it, and it may start runs.
    pub(super) fn talk_after<'a>(
        &'a self,
        thread: &'a str,
        fiote: &'a str,
        message: &'a str,
        body: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let result = self
                .engine
                .access_scope(true, async {
                    self.talk_inner(thread, fiote, message, body)
                        .await
                        .map_err(engine::EngineError::Consequence)
                })
                .await;
            if let Err(error) = result {
                tracing::warn!(%error, "A mentioned Fiote could not answer another Fiote");
            }
        })
    }

    async fn talk_inner(
        &self,
        thread: &str,
        fiote: &str,
        message: &str,
        body: &str,
    ) -> Result<(), String> {
        let references = mentions::references(body);
        if references.is_empty() {
            return Ok(());
        }
        // Laboratory, task and delegated threads keep the Fiotes they were made for.
        for namespace in [
            laboratory::NAMESPACE,
            "lince.fiote-task",
            "lince.fiote-handoff",
        ] {
            if store::records::get_extension(&self.engine.store.pool, thread, namespace)
                .await
                .map_err(|error| error.to_string())?
                .is_some()
            {
                return Ok(());
            }
        }
        let mut addressed: Vec<String> = Vec::new();
        for reference in references.iter().take(16) {
            let Some(record) = self.talk_reference(reference).await? else {
                continue;
            };
            if record == fiote || addressed.contains(&record) {
                continue;
            }
            if self
                .load(&record)
                .ok()
                .flatten()
                .is_some_and(|config| config.settings.enabled)
            {
                addressed.push(record);
            }
        }
        if addressed.is_empty() {
            return Ok(());
        }
        let mut running = self.running.lock().await;
        for other in addressed {
            let admitted = self
                .talks
                .lock()
                .await
                .entry(thread.to_string())
                .or_default()
                .admit(fiote, &other);
            if !admitted {
                continue;
            }
            if running.contains_key(&(thread.to_string(), other.clone())) || running.len() >= 8 {
                self.wait_for(thread, &other, vec![message.to_string()])
                    .await;
                continue;
            }
            let next = Waiting {
                thread: thread.into(),
                fiote: other.clone(),
                messages: vec![message.to_string()],
            };
            if let Err(error) = Box::pin(self.start_waiting(&mut running, &next)).await {
                self.failed_reply(thread, &other, Some(&message.to_string()), &error)
                    .await;
            }
        }
        Ok(())
    }

    /// The Fiote a mention in a Fiote's reply names, by Record, slug or exact title. A mention
    /// of anything else, or of a title two Fiotes share, names none.
    async fn talk_reference(&self, reference: &str) -> Result<Option<String>, String> {
        let pool = &self.engine.store.pool;
        let uid = match store::records::resolve(pool, reference)
            .await
            .map_err(|error| error.to_string())?
        {
            Some(record) => record.uid,
            None => {
                let ids: Vec<String> = store::sqlx::query_scalar(
                    "SELECT r.uid FROM record r
                       JOIN record_extension e ON e.record_uid = r.uid AND e.namespace = 'lince.fiote'
                      WHERE r.deleted_at IS NULL AND r.head = ? LIMIT 2",
                )
                .bind(reference)
                .fetch_all(pool)
                .await
                .map_err(|error| error.to_string())?;
                match ids.as_slice() {
                    [only] => only.clone(),
                    _ => return Ok(None),
                }
            }
        };
        Ok(self.is_fiote(&uid).await?.then_some(uid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talk_stops_at_its_budget_and_the_same_two_at_twice_in_a_row() {
        let mut talk = Talk::default();
        assert!(
            !talk.admit("design", "design"),
            "a Fiote never answers itself"
        );
        assert!(talk.admit("design", "research"));
        assert!(talk.admit("research", "design"));
        assert!(
            !talk.admit("design", "research"),
            "the same two, a third time"
        );
        assert!(talk.admit("design", "writer"));
        assert!(talk.admit("writer", "research"));
        assert!(
            !talk.admit("research", "design"),
            "four replies after one message"
        );
        assert_eq!(talk.used, TALK_LIMIT);
        let mut stopped = Talk {
            ended: true,
            ..Default::default()
        };
        assert!(!stopped.admit("design", "research"));
    }
}
