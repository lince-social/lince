use super::*;
use lince_laboratory::geist::{
    Digest,
    adoption::{Branch, Manifest, Product},
    site::project,
};
use serde::{Deserialize, Serialize};

use project::Candidate as Trial;
mod exchange;
mod grants;
mod arguments;
mod candidates;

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
    // Empty struct variants honor deny_unknown_fields on internally tagged input.
    Example {},
    Inspect {
        head: Option<Digest>,
    },
    Export {
        head: Digest,
        format: exchange::Format,
    },
    Draft {
        #[serde(deserialize_with = "project_payload")]
        package: Box<project::SitePackage>,
        ledger_branch: u64,
    },
    Page {
        query: project::SiteQuery,
        cursor: Option<project::SiteCursor>,
    },
    Grant {
        head: Digest,
        query: project::SiteQuery,
        until_ms: i64,
        ticket: String,
    },
    Region {
        grant: String,
        cursor: Option<project::SiteCursor>,
    },
    Revoke { grant:String },
    Preview {
        head: Option<Digest>,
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
        #[serde(default, deserialize_with = "project_payload")]
        replay: Option<Box<project::Request>>,
        parent: Option<Digest>,
    },
    Undo {
        head: Digest,
        ticket: String,
    },
}

pub(super) fn commands() -> Value {
    json!({"operations":project::operations(),"commands":["example","inspect","export","draft","page","grant","region","revoke","preview","continue","keep","undo"],
        "arguments":arguments::describe(),
        "input":project::Request::example(),"region":grants::describe(),
        "generation":{
            "offer":{"Generate":{"request":{"prompt":"Place a bench near the garden path",
                "seed":23,"bounds_m":[[22,10,3],[34,18,7]],"assets":["bench"]}}},
            "apply":"Preview the offer first. On a saved site use continue with its exact head, or supply the same head and starting world to preview. Repeat with request.guard from Generated and request.recipe from cache, an author or a provider. Keep only after reviewing the private estimate.",
            "recipe":"place bench as seat size 1.8 0.5 0.6 at 5 3",
            "units":"The box uses east, north, elevation in metres. Sizes and local landmarks use east, up, north from its southwest floor corner. Each landmark supplies centre then size.",
            "relations":["at <x> <z>","against north|south|east|west","near <key or landmark>","on <key>"],
            "refine":"Request another offer with previous_recipe and the original prompt, box, assets and seed. Reuse its placement keys. Conflicting manual edits require review.",
            "limits":{"assets":32,"landmarks":8,"objects":32,"recipe_bytes":8192,"prompt_bytes":1024}
        },
        "projections":["Parts","Nearby","Watershed","Balances","Family","Installation","Observations","Stock","Terrain","Construction","Region"]})
}
pub(super) fn is_read(operation: &Value) -> bool {
    matches!(
        operation.get("do").and_then(Value::as_str),
        Some("inspect" | "page" | "region" | "example" | "export")
    )
}
pub(super) fn review(operation: &Value) -> Result<bool, String> {
    let op: Edit = serde_json::from_value(operation.clone()).map_err(error)?;
    Ok(matches!(op, Edit::Keep { .. } | Edit::Undo { .. } | Edit::Grant { .. } | Edit::Revoke { .. }))
}

fn identity(value: &impl Serialize) -> Result<Digest, String> {
    nucleus::json::sha256(value).map_err(error)
}

/// One admission lock bounds simultaneous cold decodes. Only the compact
/// projections survive the request. A cursor never contains raw scene data.
#[derive(Default)]
pub(super) struct Pages {
    entries: std::collections::VecDeque<((Digest, Digest, Digest), project::SiteIndex)>,
    persisted: std::collections::VecDeque<candidates::Stamp>,
}

impl Pages {
    fn page(
        &mut self, actor: Digest, head: Digest, query: project::SiteQuery,
        cursor: Option<project::SiteCursor>, load: impl FnOnce() -> Result<project::Reply, String>,
        cancel: &Cancel,
    ) -> Result<Value, String> {
        let key = (actor, head, identity(&query)?);
        self.entries.retain(|((owner, revision, _), index)| {
            !index.expired() && (*owner != actor || *revision == head)
        });
        let existing = self.entries.iter().position(|(k, _)| k == &key);
        if let Some(i) = existing {
            if let Some(entry) = self.entries.remove(i) {
                self.entries.push_back(entry);
            }
        } else {
            if cursor.is_some() {
                return Err("Site selection expired. Start a new page".into());
            }
            let index = project::SiteIndex::new(actor, head, &load()?, &query, || cancel.is_cancelled())?;
            while self.entries.len() >= 16 || self.entries.iter().map(|(_, p)| p.bytes()).sum::<usize>()
                + index.bytes() > 48 << 20
            {
                self.entries.pop_front().ok_or("Site index exceeds available memory")?;
            }
            self.entries.push_back((key, index));
        }
        let index = &self.entries.back().ok_or("Unavailable site projection")?.1;
        let page = index.page(actor, head, &query, cursor, existing.is_some())?;
        serde_json::to_value(page).map_err(error)
    }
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
        if !matches!(edit, Edit::Inspect { .. } | Edit::Example {} | Edit::Page { .. } | Edit::Export { .. } | Edit::Region { .. }) {
            self.engine
                .require_permission(self.actor, "record:update")
                .await
                .map_err(error)?;
        }
        let principal = self.actor.map(str::to_owned);
        let actor = identity(&(&self.host.cell, &principal, &branch))?;
        let service = self.host.resources.engine.clone();
        let pages = self.host.resources.pages.clone();
        #[cfg(any(debug_assertions, feature = "placement-test"))]
        let test_worker = self.host.site_test_worker.get().cloned();
        let handle = tokio::runtime::Handle::current();
        self.store
            .run(move |store, launcher, cancel| {
                #[cfg(any(debug_assertions, feature = "placement-test"))]
                let test_launcher = test_worker.map(|worker| Launcher::new(
                    worker, vec![lince_worker::CHILD_COMMAND.into()], store.0.join("scratch"),
                ));
                #[cfg(any(debug_assertions, feature = "placement-test"))]
                let launcher = test_launcher.as_ref().unwrap_or(launcher);
                let path = store.0.join("sites").join(digest(&branch)?);
                let update = || {
                    let engine = service.upgrade().ok_or("Cell went away")?;
                    handle
                        .block_on(engine.require_permission(principal.as_deref(), "record:update"))
                        .map_err(error)
                };
                let validate = |m: &Manifest| {
                    if m.actor != actor || cancel.is_cancelled() {
                        return Err("Adoption cancelled or owner changed".into());
                    }
                    update()
                };
                let mut journal = Branch::open(&path)?;
                let parent = journal.head()?;
                let read = || {
                    let engine=service.upgrade().ok_or("Unavailable site")?;
                    handle.block_on(engine.require_permission(principal.as_deref(),"record:read")).map_err(error)
                };
                let input = match edit {
                    Edit::Example {} => return Ok(json!(project::Request::example())),
                    Edit::Grant{head,query,until_ms,ticket}=>{
                        read()?;
                        if parent!=Some(head){return Err("Refresh the current site".into());}
                        let manifest=journal.manifest(head)?;
                        validate(&manifest)?;
                        if manifest.products.contains_key(&Product::Empty){return Err("Unavailable site".into());}
                        return grants::grant(&store,actor,head,query,until_ms,&ticket,||{
                            read()?;
                            validate(&manifest)?;
                            if journal.head()?!=Some(head){return Err("Refresh the current site".into());}
                            Ok(())
                        });
                    }
                    Edit::Revoke{grant}=>{
                        let mut pages=pages.lock().map_err(error)?;
                        return grants::revoke(&store,&mut pages,actor,&grant);
                    }
                    Edit::Region{grant,cursor}=>{
                        let mut pages=pages.lock().map_err(error)?;
                        let head=parent.ok_or("Unavailable region")?;
                        return grants::region(&store,&mut pages,actor,head,&grant,cursor,cancel,
                            ||project::Reply::load(&journal,head),
                            ||{
                                read()?;
                                if journal.head()?!=Some(head) || journal.manifest(head)?.actor!=actor {
                                    return Err("Unavailable region".into());
                                }
                                Ok(())
                            }
                        );
                    }
                    Edit::Export { head, format } => {
                        let permission = || {
                            let engine = service.upgrade().ok_or("Unavailable site")?;
                            handle.block_on(engine.require_permission(principal.as_deref(), "record:read"))
                                .map_err(error)
                        };
                        permission()?;
                        if parent != Some(head) || journal.manifest(head)?.actor != actor {
                            return Err("Open the current site before exporting".into());
                        }
                        let state = project::Reply::load(&journal, head)?;
                        let value = exchange::export(state,head,format,cancel)?;
                        permission()?;
                        if cancel.is_cancelled() || journal.head()? != Some(head) {
                            return Err("The site changed while exporting".into());
                        }
                        return Ok(value);
                    }
                    Edit::Draft { package, ledger_branch } => {
                        if parent.is_some() {
                            return Err("Choose a new private branch to preview the archived site".into());
                        }
                        package.draft(branch.clone(), ledger_branch)?
                    }
                    Edit::Page { query, cursor } => {
                        let permission = || {
                            let engine = service.upgrade().ok_or("Unavailable site")?;
                            handle.block_on(engine.require_permission(principal.as_deref(), "record:read"))
                                .map_err(error)
                        };
                        permission()?;
                        let head = parent.ok_or("Unavailable site")?;
                        let manifest = journal.manifest(head)?;
                        if manifest.actor != actor || manifest.products.contains_key(&Product::Empty) {
                            return Err("Unavailable site".into());
                        }
                        let value = pages.lock().map_err(error)?.page(
                            actor, head, query, cursor, || project::Reply::load(&journal, head), cancel,
                        )?;
                        permission()?;
                        if cancel.is_cancelled() || journal.head()? != Some(head) {
                            return Err("Site projection changed".into());
                        }
                        return Ok(value);
                    }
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
                    Edit::Keep { candidate, ticket, replay, parent: reviewed_parent } => {
                        if ticket.trim().is_empty() {
                            return Err("Supply an adoption ticket".into());
                        }
                        let verified = if let Some(request) = replay {
                            if !request.contains_frames() {
                                return Err("Choose a frame-backed preview for replay".into());
                            }
                            project::Verified::preview(
                                launcher, cancel, branch.clone(), reviewed_parent, *request,
                            )?
                        } else {
                            let trial: Trial = archive::load(&store.artifact(&candidate)?)?
                                .ok_or("Missing candidate. Replay frame-backed previews from their source")?;
                            if trial.branch != branch || digest(&trial)? != candidate {
                                return Err("Stale or damaged candidate".into());
                            }
                            trial.verify(launcher, cancel)?
                        };
                        let trial = verified.candidate();
                        if digest(trial)? != candidate {
                            return Err("Stale or damaged candidate".into());
                        }
                        let transaction = identity(&(actor, ticket))?;
                        let parent = trial.parent;
                        let next = verified.keep(
                            &mut journal,
                            actor,
                            transaction,
                            validate,
                        )?;
                        return Ok(json!({"head":next,"parent":parent,"candidate":candidate,
                            "frame_replay":trial.input.contains_frames()}));
                    }
                    Edit::Undo { head, ticket } => {
                        if ticket.trim().is_empty() {
                            return Err("Supply an undo ticket".into());
                        }
                        let next =
                            journal.restore(head, actor, identity(&(actor, ticket))?, validate)?;
                        return Ok(json!({"head":next,"undid":head}));
                    }
                    Edit::Preview { head, input } => {
                        // A detached project can carry valid placement guards of
                        // its own. Bind the offer to the actual saved selection
                        // before exposing it to a potentially slow generator.
                        let generates = input.steps.iter()
                            .any(|s| matches!(s.operation, project::Operation::Generate { .. }));
                        if (generates || head.is_some()) && head != parent {
                            return Err("Refresh the current scenario".into());
                        }
                        if generates && let Some(root) = head {
                            read()?;
                            let manifest = journal.manifest(root)?;
                            validate(&manifest)?;
                            if !manifest.products.contains_key(&Product::Empty)
                                && identity(&project::Reply::load(&journal, root)?.world)?
                                    != identity(&input.world)?
                            {
                                return Err("Refresh the original placement scene".into());
                            }
                        }
                        *input
                    }
                    Edit::Continue { head, operations } => {
                        if parent != Some(head) || journal.manifest(head)?.actor != actor {
                            return Err("Refresh the current scenario".into());
                        }
                        project::Reply::load(&journal, head)?.next(operations)
                    }
                };
                drop(journal);
                let reply = project::run(launcher, &input, cancel)?;
                if input.steps.iter().any(|s| matches!(s.operation, project::Operation::Generate { .. })) {
                    update()?;
                    read()?;
                    if cancel.is_cancelled() || Branch::open(&path)?.head()? != parent {
                        return Err("Placement cancelled or site changed".into());
                    }
                }
                let trial = Trial {
                    input,
                    reply,
                    parent,
                    branch,
                };
                let candidate = digest(&trial)?;
                let frame_replay = trial.input.contains_frames();
                if !frame_replay {
                    candidates::persist(&pages, &store.artifact(&candidate)?, actor, &candidate, &trial)?;
                }
                Ok(json!({"candidate":candidate,"parent":parent,"state":trial.reply,
                    "frame_replay":frame_replay}))
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_commands_keep_numeric_part_and_revision_keys() {
        assert_eq!(review(&json!({"do":"example"})).unwrap(),false);
        assert!(review(&json!({"do":"example","head":null})).is_err());
        let id = (1u64 << 53) + 1;
        let mut world = project::World::empty("studio", "east north up", 1);
        let part = project::Part::proxy(id, "Column", [1., 2., 3.], [1., 1., 6.]);
        let change = project::Geometry::revise(&part, |p| p.centre_m[0] = 4.).unwrap();
        world.parts.insert(id, part);
        let input =
            project::Request::new(world, vec![project::Operation::InspectPart { part: id }]);
        let preview = json!({"do":"preview","input":input});
        assert!(!review(&preview).unwrap());
        let Edit::Preview { input, .. } = serde_json::from_value(preview).unwrap() else {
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
