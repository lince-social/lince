use super::{Feed, Op, Shared, World};
use crate::canvas_host::inspector;
use engine::{Engine, actions::Action};
use nucleus::canvas::{self as api, Mutation, Request, Response};

#[derive(serde::Serialize)]
pub(crate) struct Plan {
    canvas: String,
    active: u64,
    prior_name: Option<String>,
    pub(crate) mutation: Mutation,
}

impl Plan {
    fn from_feed(feed: &Feed, op: &Op, canvas: String) -> Result<Self, String> {
        let active = feed
            .workspaces
            .iter()
            .find(|s| s.pid == feed.active && s.trashed.is_none())
            .ok_or("Open a local workspace.")?
            .canvas_id;
        let (mutation, prior_name) = match op {
            Op::CreateWorkspace => {
                if feed.workspaces.len() >= crate::spaces::MAX_PLACED {
                    return Err(format!(
                        "At most {} workspaces can be kept.",
                        crate::spaces::MAX_PLACED
                    ));
                }
                (
                    Mutation::CreateWorkspace {
                        name: feed.new_name(),
                    },
                    None,
                )
            }
            Op::RenameWorkspace { id, name } => {
                let space = feed
                    .workspaces
                    .get(*id as usize)
                    .filter(|s| s.trashed.is_none())
                    .ok_or("Choose an open workspace.")?;
                (
                    Mutation::RenameWorkspace {
                        workspace: space.canvas_id,
                        name: name.trim().into(),
                    },
                    Some(space.name.to_string()),
                )
            }
            _ => return Err("Choose creation or rename.".into()),
        };
        Ok(Self {
            canvas,
            active,
            prior_name,
            mutation,
        })
    }

    pub(crate) fn resolve(w: &World, engine: &Engine, op: &Op) -> Result<Self, String> {
        let canvases = engine.connected_canvases();
        let [canvas] = canvases.as_slice() else {
            return Err("Open one local canvas to edit workspaces.".into());
        };
        let shared = w.ext::<Shared>().ok_or("No local workspaces.")?;
        let feed = shared.feed.borrow();
        if w.gated() || crate::lesson::temporary_workspace(w, feed.active) {
            return Err("Open an unlocked personal workspace.".into());
        }
        Self::from_feed(&feed, op, canvas.id.clone())
    }

    pub(crate) async fn inspect(&self, engine: &Engine) -> Result<u64, String> {
        let Response::Snapshot { snapshot } = canvas(
            engine,
            Some(self.canvas.clone()),
            Request::Inspect {
                workspace: Some(self.active),
                selected_only: false,
                offset: 0,
                limit: 1,
            },
        )
        .await?
        else {
            return Err("Missing workspace snapshot.".into());
        };
        if snapshot.active_workspace != self.active {
            return Err("The active workspace changed.".into());
        }
        match &self.mutation {
            Mutation::RenameWorkspace { workspace, .. } => {
                let current = snapshot
                    .workspaces
                    .iter()
                    .find(|ws| ws.id == *workspace)
                    .ok_or("The workspace closed.")?;
                if self.prior_name.as_ref() != Some(&current.name) {
                    return Err("The workspace name changed. Inspect it again.".into());
                }
            }
            Mutation::CreateWorkspace { name } => {
                if snapshot.workspaces.iter().any(|ws| ws.name == *name) {
                    return Err("The proposed name is already in use.".into());
                }
            }
            _ => return Err("Invalid workspace edit.".into()),
        }
        Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: snapshot.revision,
            mutation: self.mutation.clone(),
        }
        .validate()?;
        Ok(snapshot.revision)
    }

    pub(crate) async fn commit(
        self,
        engine: &Engine,
        revision: u64,
        request_id: String,
    ) -> Result<api::Receipt, String> {
        let Response::Receipt { receipt } = canvas(
            engine,
            Some(self.canvas),
            Request::Mutate {
                request_id,
                expected_revision: revision,
                mutation: self.mutation,
            },
        )
        .await?
        else {
            return Err("Missing workspace receipt.".into());
        };
        Ok(receipt)
    }
}

pub(super) async fn canvas(
    engine: &Engine,
    target: Option<String>,
    request: Request,
) -> Result<Response, String> {
    let result = engine
        .act(
            Action::Canvas {
                canvas: target,
                request,
            },
            None,
        )
        .await
        .map_err(|e| e.to_string())?;
    serde_json::from_value(result.data.ok_or("Missing workspace response.")?)
        .map_err(|e| e.to_string())
}

pub(super) fn submit(w: &mut World, op: &Op) {
    let Some((runtime, engine)) = inspector::backend(w) else {
        w.notices.push("The workspace service is opening.".into());
        return;
    };
    let plan = match Plan::resolve(w, &engine, op) {
        Ok(plan) => plan,
        Err(e) => {
            w.notices.push(e.into());
            return;
        }
    };
    let poster = w.poster();
    let creation = matches!(op, Op::CreateWorkspace);
    runtime.spawn(async move {
        let result = async {
            let revision = plan.inspect(&engine).await?;
            plan.commit(&engine, revision, nucleus::new_uid("request"))
                .await
        }
        .await;
        poster.post(move |w: &mut World| match result {
            Ok(receipt) => {
                if creation {
                    w.report_operation(0, "create a workspace");
                }
                if receipt.persistence != api::Persistence::Saved {
                    w.notices
                        .push("Workspace changed. Waiting for the journal.".into());
                }
            }
            Err(error) => w.notices.push(error.into()),
        });
    });
}
