use super::*;
use crate::geist::training::Grant;

pub(in crate::geist::lab) struct Running {
    pub(in crate::geist::lab) token: Arc<Cancel>,
    actor: Option<String>,
    binding: Option<Revision>,
}

impl Resources {
    pub(in crate::geist) fn retire(&self, actor: Option<&str>, binding: &Revision) {
        let runs = self.active.lock().unwrap_or_else(|e| e.into_inner());
        for run in runs.values() {
            if run.actor.as_deref() == actor && run.binding.as_ref() == Some(binding) {
                run.token.cancel();
            }
        }
    }
}

/// Own the cancellation signal before submitting the first block. Dropping
/// the dispatch future cannot orphan a worker or leave the job registered.
pub(super) struct Registration {
    key: String,
    runs: Arc<Mutex<Fields<Running>>>,
}

impl Registration {
    pub(super) fn new(
        resources: &Resources,
        key: &str,
        actor: Option<String>,
        grant: Option<&Grant>,
        token: Arc<Cancel>,
    ) -> Result<Self, String> {
        let mut runs = resources.active.lock().unwrap_or_else(|e| e.into_inner());
        if runs.contains_key(key) {
            return Err("Job already running".into());
        }
        runs.insert(
            key.to_owned(),
            Running {
                token,
                actor,
                binding: grant.map(|g| g.binding.clone()),
            },
        );
        Ok(Self {
            key: key.to_owned(),
            runs: resources.active.clone(),
        })
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(run) = self
            .runs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key)
        {
            run.token.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retiring_one_parent_preserves_other_revisions_principals_and_direct_jobs() {
        let engine = Arc::new(Engine::open_memory().await.unwrap());
        let resources = Resources::new(&engine);
        let id = Revision {
            uid: "draft".into(),
            revision: 1,
        };
        let grant = Grant {
            binding: id.clone(),
            epoch: 3,
            ticket: "wake:3:0".into(),
            deadline: 1000,
        };
        let other = Grant {
            binding: Revision {
                revision: 2,
                ..id.clone()
            },
            ..grant.clone()
        };
        let mut jobs = vec![];
        let mut tokens = vec![];
        for (key, actor, scope) in [
            ("bound", None, Some(&grant)),
            ("direct", None, None),
            ("new", None, Some(&other)),
            ("remote", Some("person".to_owned()), Some(&grant)),
        ] {
            let token = Arc::new(Cancel::new().unwrap());
            jobs.push(Registration::new(&resources, key, actor, scope, token.clone()).unwrap());
            tokens.push(token);
        }
        resources.retire(None, &id);
        assert!(tokens[0].is_cancelled());
        assert!(tokens[1..].iter().all(|t| !t.is_cancelled()));
        drop(jobs);
        assert!(tokens.iter().all(|t| t.is_cancelled()));
        assert!(resources.active.lock().unwrap().is_empty());
    }
}
