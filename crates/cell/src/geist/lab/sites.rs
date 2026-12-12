use super::*;
use lince_laboratory::geist::{
    Digest,
    adoption::{Branch, Manifest, Product},
    site::project,
};
use serde::{Deserialize, Serialize};

use project::Candidate as Trial;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case", deny_unknown_fields)]
enum Edit {
    Example,
    Inspect {
        head: Option<Digest>,
    },
    Preview {
        input: Box<project::Request>,
    },
    Continue {
        head: Digest,
        operations: Vec<project::Operation>,
    },
    Keep {
        candidate: String,
        ticket: String,
    },
    Undo {
        head: Digest,
        ticket: String,
    },
}

pub(super) fn commands() -> Value {
    json!({"operations":project::operations(),"commands":["example","inspect","preview","continue","keep","undo"],"input":project::Request::example()})
}
pub(super) fn is_read(operation: &Value) -> bool {
    matches!(
        operation.get("do").and_then(Value::as_str),
        Some("inspect" | "example")
    )
}
pub(super) fn review(operation: &Value) -> Result<bool, String> {
    let op: Edit = serde_json::from_value(operation.clone()).map_err(error)?;
    Ok(matches!(op, Edit::Keep { .. } | Edit::Undo { .. }))
}

fn identity(value: &impl Serialize) -> Result<Digest, String> {
    nucleus::json::sha256(value).map_err(error)
}

impl Context<'_> {
    pub(in crate::geist) async fn site(
        &self,
        branch: String,
        operation: Value,
    ) -> Result<Value, String> {
        if branch.trim().is_empty() || branch.len() > 512 {
            return Err("Choose a scenario branch".into());
        }
        let edit: Edit = serde_json::from_value(operation).map_err(error)?;
        if !matches!(edit, Edit::Inspect { .. } | Edit::Example) {
            self.engine
                .require_permission(self.actor, "record:update")
                .await
                .map_err(error)?;
        }
        let principal = self.actor.map(str::to_owned);
        let actor = identity(&(&self.host.cell, &principal, &branch))?;
        let service = self.host.resources.engine.clone();
        let handle = tokio::runtime::Handle::current();
        self.store
            .run(move |store, launcher, cancel| {
                let path = store.0.join("sites").join(digest(&branch)?);
                let validate = |m: &Manifest| {
                    if m.actor != actor || cancel.is_cancelled() {
                        return Err("Adoption cancelled or owner changed".into());
                    }
                    let engine = service.upgrade().ok_or("Cell went away")?;
                    handle
                        .block_on(engine.require_permission(principal.as_deref(), "record:update"))
                        .map_err(error)
                };
                let mut journal = Branch::open(&path)?;
                let parent = journal.head()?;
                let input = match edit {
                    Edit::Example => return Ok(json!(project::Request::example())),
                    Edit::Inspect { head } => {
                        let Some(revision) = head.or(parent) else {
                            return Ok(json!({"head":null}));
                        };
                        let manifest = journal.manifest(revision)?;
                        if manifest.actor != actor {
                            return Err("Invalid owner".into());
                        }
                        let state = if manifest.products.contains_key(&Product::Empty) {
                            None
                        } else {
                            Some(project::Reply::load(&journal, revision)?)
                        };
                        return Ok(json!({"head":revision,"manifest":manifest,"state":state}));
                    }
                    Edit::Keep { candidate, ticket } => {
                        if ticket.trim().is_empty() {
                            return Err("Supply an adoption ticket".into());
                        }
                        let trial: Trial = archive::load(&store.artifact(&candidate)?)?
                            .ok_or("Missing scenario candidate")?;
                        if trial.branch != branch || digest(&trial)? != candidate {
                            return Err("Stale or damaged candidate".into());
                        }
                        let transaction = identity(&(actor, ticket))?;
                        let parent = trial.parent;
                        let next = trial.verify(launcher, cancel)?.keep(
                            &mut journal,
                            actor,
                            transaction,
                            validate,
                        )?;
                        return Ok(json!({"head":next,"parent":parent,"candidate":candidate}));
                    }
                    Edit::Undo { head, ticket } => {
                        if ticket.trim().is_empty() {
                            return Err("Supply an undo ticket".into());
                        }
                        let next =
                            journal.restore(head, actor, identity(&(actor, ticket))?, validate)?;
                        return Ok(json!({"head":next,"undid":head}));
                    }
                    Edit::Preview { input } => *input,
                    Edit::Continue { head, operations } => {
                        if parent != Some(head) || journal.manifest(head)?.actor != actor {
                            return Err("Refresh the current scenario".into());
                        }
                        project::Reply::load(&journal, head)?.next(operations)
                    }
                };
                drop(journal);
                let reply = project::run(launcher, &input, cancel)?;
                let trial = Trial {
                    input,
                    reply,
                    parent,
                    branch,
                };
                let candidate = digest(&trial)?;
                archive::write(&store.artifact(&candidate)?, &trial)?;
                Ok(json!({"candidate":candidate,"parent":parent,"state":trial.reply}))
            })
            .await
    }
}
