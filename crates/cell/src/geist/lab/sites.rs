use super::*;
use lince_laboratory::geist::{
    Digest,
    adoption::{Branch, Manifest, Product},
    site::project,
};
use serde::{Deserialize, Serialize};

use project::Candidate as Trial;

// The internally tagged command buffers JSON keys as strings. Decode its
// project payload with serde_json's map-key handling so native u64 identities
// survive the round trip through the Cell, including nested ledger entries.
fn project_payload<'de, D, T>(reader: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    serde_json::from_value(Value::deserialize(reader)?).map_err(serde::de::Error::custom)
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case", deny_unknown_fields)]
enum Edit {
    Example,
    Inspect {
        head: Option<Digest>,
    },
    Preview {
        #[serde(deserialize_with = "project_payload")]
        input: Box<project::Request>,
    },
    Continue {
        head: Digest,
        #[serde(deserialize_with = "project_payload")]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_commands_keep_numeric_part_and_revision_keys() {
        let id = (1u64 << 53) + 1;
        let mut world = project::World::empty("studio", "east north up", 1);
        let part = project::Part::proxy(id, "Column", [1., 2., 3.], [1., 1., 6.]);
        let change = project::Geometry::revise(&part, |p| p.centre_m[0] = 4.).unwrap();
        world.parts.insert(id, part);
        let input =
            project::Request::new(world, vec![project::Operation::InspectPart { part: id }]);
        let preview = json!({"do":"preview","input":input});
        assert!(!review(&preview).unwrap());
        let Edit::Preview { input } = serde_json::from_value(preview).unwrap() else {
            panic!("Expected a preview");
        };
        let initial = project::execute(*input, || false).unwrap();
        let head: Digest = [7; 32];
        let mut resume = json!({"do":"continue","head":head,
            "operations":[project::Operation::Edit(change)]});
        assert!(!review(&resume).unwrap());
        let Edit::Continue { operations, .. } = serde_json::from_value(resume.clone()).unwrap() else {
            panic!("Expected a continuation");
        };
        let updated = project::execute(initial.next(operations), || false).unwrap();
        assert_eq!(initial.world.parts[&id].revision, 1);
        assert_eq!(updated.world.parts[&id].revision, 2);
        assert_eq!(updated.world.parts[&id].centre_m[0], 4.);
        resume["operations"][0]["Edit"]["remove"] = json!({"unknown":1});
        assert!(review(&resume).is_err());
    }
}
