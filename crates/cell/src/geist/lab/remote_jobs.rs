//! A bridge client submits exactly one authorized block at a time. Never
//! enter the local autonomous training loop for a remote Start or Resume.
use super::*;
use crate::geist::remote::Block;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const IDLE_MS: i64 = 60_000;
static WATCHERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(64);

#[derive(Serialize, Deserialize)]
struct Cursor {
    instance: String,
    from: u64,
    request: String,
    provider: Option<String>,
    completed: Option<u64>,
    until: i64,
}

impl Cursor {
    fn accepts(&self, block: &Block, current: u64) -> bool {
        // A lost response leaves the caller at the submitted cursor. If it
        // saved the reply before disconnecting it has the completed cursor.
        self.instance == block.instance
            && (self.from == block.cursor || self.completed == Some(block.cursor))
            && self.owns(current)
    }

    fn owns(&self, current: u64) -> bool {
        match self.completed {
            Some(n) => n == current,
            // The queue records submission and a final checkpoint separately.
            None => current > self.from && current <= self.from.saturating_add(2),
        }
    }
}

// The private worker uses its own non-delegated principal. Coordinate with
// the same Linux job driver that can also own this queue via a local call.
fn job_lease(store: &Private, id: &str) -> Result<std::fs::File, String> {
    let key = digest(&(None::<&str>, id))?;
    store.lock(&format!("job/{key}"))
}

fn cursor(state: &Value) -> Result<u64, String> {
    state["cursor"]
        .as_u64()
        .ok_or_else(|| "Missing worker job cursor".into())
}

async fn execute(
    store: &Private,
    op: Operation,
    provider: Option<(String, String)>,
) -> Result<Value, String> {
    store
        .run(move |s, l, c| {
            let endpoint = if let Some((name, grant)) = provider {
                let path = s.endpoint(&name)?;
                if s.provider_key(&name)? != grant {
                    return Err("The remote training provider changed before dispatch".into());
                }
                Some(Endpoint::new(path, 300_000)?)
            } else {
                None
            };
            s.queue()?.execute(op, l, c, endpoint.as_ref())
        })
        .await
}

async fn snapshot(store: &Private, id: &str, after: u64) -> Result<Value, String> {
    let mut value = execute(
        store,
        Operation::Inspect {
            id: id.to_owned(),
            after,
        },
        None,
    )
    .await?;
    if let Some(obj) = value.as_object_mut() {
        obj.remove("events");
        obj.remove("pool");
    }
    Ok(value)
}

// One cheap watchdog per active job, across all local processes. An orphan
// can never advance by itself. Pause its visible status after the grace period.
fn watch(store: &Private, id: String, key: String, file: PathBuf) -> Result<(), String> {
    let Ok(lease) = store.lock(&format!("remote-watch/{key}")) else {
        return Ok(());
    };
    let permit = WATCHERS
        .try_acquire()
        .map_err(|_| "Too many remote training jobs")?;
    let store = store.clone();
    tokio::spawn(async move {
        let (_lease, _permit) = (lease, permit);
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let Ok(_exclusive) = store.lock(&format!("remote-block/{key}")) else {
                continue;
            };
            let Ok(Some(record)) = archive::load::<Cursor>(&file) else {
                break;
            };
            if record.until == 0 {
                break;
            }
            if record.until > now() {
                continue;
            }
            let Ok(_owner) = job_lease(&store, &id) else {
                continue;
            };
            if let Ok(state) = snapshot(&store, &id, record.from).await
                && state["status"] == "Running"
                && cursor(&state).is_ok_and(|n| record.owns(n))
            {
                let _ = execute(&store, Operation::Pause { id }, None).await;
            }
            break;
        }
    });
    Ok(())
}

impl Context<'_> {
    /// A worker process may have exited before its idle guard could run.
    /// Inspect restores that guard, or closes an interrupted generation at
    /// its saved checkpoint. It never submits another training block.
    pub(in crate::geist) async fn recover_remote_cursor(
        &self,
        operation: &Value,
    ) -> Result<(), String> {
        // A malformed read must not recover or pause a real job.
        let Operation::Inspect { id, .. } =
            serde_json::from_value(operation.clone()).map_err(error)?
        else {
            return Err("Choose a training job to inspect".into());
        };
        let id = id.as_str();
        let key = digest(&id)?;
        let Ok(_exclusive) = self.store.lock(&format!("remote-block/{key}")) else {
            return Ok(());
        };
        let file = self.store.0.join("worker-cursors").join(&key);
        let Some(saved) = archive::load::<Cursor>(&file)? else {
            return Ok(());
        };
        if saved.until == 0 {
            return Ok(());
        }
        let Ok(_owner) = job_lease(&self.store, id) else {
            return Ok(());
        };
        let state = snapshot(&self.store, id, saved.from).await?;
        if state["status"] != "Running" || !saved.owns(cursor(&state)?) {
            return Ok(());
        }
        if saved.completed.is_none() || saved.until <= now() {
            execute(&self.store, Operation::Pause { id: id.to_owned() }, None).await?;
        } else {
            watch(&self.store, id.to_owned(), key, file)?;
        }
        Ok(())
    }

    pub(in crate::geist) async fn remote_block(
        &self,
        block: Block,
        operation: Value,
        provider: Option<String>,
    ) -> Result<Value, String> {
        if !nucleus::valid_uid(&block.instance, "run") {
            return Err("Invalid worker job instance".into());
        }
        let op: Operation = serde_json::from_value(operation).map_err(error)?;
        let id = match &op {
            Operation::Start { id }
            | Operation::Resume { id }
            | Operation::Step { id }
            | Operation::Inspect { id, .. }
            | Operation::Pause { id } => id.clone(),
            _ => return Err("Unsupported worker cursor operation".into()),
        };
        let key = digest(&id)?;
        let _lease = self.store.lock(&format!("remote-block/{key}"))?;
        let _owner = job_lease(&self.store, &id)?;
        let file = self.store.0.join("worker-cursors").join(&key);
        let prior = archive::load::<Cursor>(&file)?;
        let same = prior.as_ref().filter(|p| p.instance == block.instance);
        let state = snapshot(&self.store, &id, block.cursor).await?;
        let current = cursor(&state)?;
        if matches!(op, Operation::Inspect { .. } | Operation::Pause { .. }) {
            let saved = same.ok_or("The remote job belongs to a different activation")?;
            if !saved.accepts(&block, current) {
                return Err("The remote job revision changed".into());
            }
            if state["status"] == "Running"
                && (matches!(op, Operation::Pause { .. })
                    || saved.completed.is_none()
                    || saved.until <= now())
            {
                return execute(&self.store, Operation::Pause { id }, None).await;
            }
            return Ok(state);
        }
        let request = digest(&(&op, &provider))?;
        if let Some(old) = same
            && old.from == block.cursor
        {
            if old.request != request || old.completed != Some(current) {
                return Err(
                    "Conflicting or interrupted worker block. Inspect its checkpoint".into(),
                );
            }
            return Ok(state);
        }
        if block.cursor != current {
            return Err("The requested worker cursor is stale".into());
        }
        let grant = provider
            .as_deref()
            .map(|p| self.store.provider_key(p))
            .transpose()?;
        if matches!(op, Operation::Step { .. }) {
            let prior = same.ok_or("Start this remote job first")?;
            if prior.provider != grant
                || prior.completed != Some(current)
                || prior.until <= now()
                || state["status"] != "Running"
                || state["flight"] == true
            {
                return Err("Renew this training activation from an inspected checkpoint".into());
            }
        } else if same.is_some()
            || !match &op {
                Operation::Start { .. } => {
                    matches!(state["status"].as_str(), Some("Draft" | "Queued"))
                }
                Operation::Resume { .. } => {
                    matches!(state["status"].as_str(), Some("Paused" | "Failed"))
                }
                _ => false,
            }
        {
            return Err("Choose the current training job state".into());
        }
        let selected = provider.zip(grant.clone());
        watch(&self.store, id, key, file.clone())?;
        let mut record = Cursor {
            instance: block.instance,
            from: current,
            request,
            provider: grant,
            completed: None,
            until: now().saturating_add(IDLE_MS),
        };
        archive::write(&file, &record)?;
        let result = execute(&self.store, op, selected).await?;
        record.completed = Some(cursor(&result)?);
        record.until = if result["status"] == "Running" {
            now().saturating_add(IDLE_MS)
        } else {
            0
        };
        archive::write(&file, &record)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_submitted_or_acknowledged_block_can_recover_or_pause() {
        let mut saved = Cursor {
            instance: "one".into(),
            from: 3,
            request: String::new(),
            provider: None,
            completed: Some(5),
            until: 100,
        };
        let block = |cursor| Block {
            instance: "one".into(),
            cursor,
        };
        assert!(saved.accepts(&block(3), 5));
        assert!(saved.accepts(&block(5), 5));
        assert!(!saved.accepts(&block(1), 5));
        assert!(!saved.accepts(&block(3), 6));
        assert!(!saved.accepts(
            &Block {
                instance: "other".into(),
                cursor: 3
            },
            5
        ));
        saved.completed = None;
        assert!(saved.accepts(&block(3), 4));
        assert!(!saved.accepts(&block(5), 4));
    }
}
