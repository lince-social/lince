//! A design Keep is local to its native journal. A subsequent explicit
//! pivot transfer uses the open Workspace's canvas broker and receipt. It
//! never writes the Workspace folder behind its session or its undo stack.
use super::*;
use engine::actions::Action;
use nucleus::canvas::{
    Request as Canvas, Response,
    scene::operation::{Edit, Operation as Change, Request as Scene},
};

impl Work {
    fn canvas(&self, request: Canvas) -> Result<Response, String> {
        self.cancelled()?;
        let action = Action::Canvas {
            canvas: None,
            request,
        };
        let result = tokio::runtime::Handle::current()
            .block_on(self.engine.act(action, None))
            .map_err(error)?;
        serde_json::from_value(result.data.ok_or("Missing Workspace response")?).map_err(error)
    }

    pub(super) fn writeback(
        &self,
        model: &ModelStore,
        head: Digest,
        s: &Selection,
        world: &project::World,
    ) -> Result<Value, String> {
        let part = self.args.part.ok_or("Choose a captured placement ID")?;
        let key = s
            .occurrence(part)
            .filter(|k| k.path.is_empty())
            .ok_or("Select a direct Workspace placement")?;
        let reference = world.parts.get(&part).ok_or("Unknown design part")?;
        if !matches!(&reference.origin, project::Origin::Document { .. })
            || world.owner != s.world.owner
        {
            return Err("Choose one of the original Workspace placements".into());
        }
        let original: String = load(&self.dir.join("workspace.json"))?;
        let Response::Snapshot { snapshot } = self.canvas(Canvas::Inspect {
            workspace: None,
            selected_only: false,
            offset: 0,
            limit: 1,
        })?
        else {
            return Err("Workspace unavailable".into());
        };
        let workspace = snapshot.active_workspace;
        let invoke = |query| self.canvas(Canvas::Scene { workspace, query });
        let Response::Scene { inspection } = invoke(Scene::Inspect)? else {
            return Err("Missing open scene".into());
        };
        if !inspection.editable || inspection.document.as_str() != original.as_str() {
            return Err("Reopen the original saved Workspace without pending edits".into());
        }
        let id = store::workspace_scene::model::text("slot", key.placement.pid());
        let row = inspection
            .placements
            .iter()
            .find(|p| p.handle.slot.as_str() == id.as_str())
            .ok_or("Original placement changed")?;
        let [x, y, z] = model
            .document()
            .frame(key.placement)
            .map_err(error)?
            .metres();
        let decimal = |n: f64| nucleus::DecimalValue::parse_inferred(&n.to_string()).map_err(error);
        let metres = [decimal(x)?, decimal(y)?, decimal(z)?];
        let expected = match &self.decision {
            Decision::Apply { guard, .. } => {
                serde_json::from_value(guard["expected"].clone()).map_err(error)?
            }
            _ => inspection.revision.clone(),
        };
        let seed = digest(&("workspace-move/1", self.actor, head, &self.call, &expected))?;
        let request_id = format!(
            "request_{}",
            Pid(u128::from_le_bytes(
                seed[..16]
                    .try_into()
                    .map_err(|_| "Invalid operation identity")?
            ))
            .ulid()
        );
        let edit = Edit {
            request_id,
            document: inspection.document,
            expected,
            operation: Change::Move {
                target: row.handle.clone(),
                metres,
            },
        };
        edit.validate()?;
        let guard = json!({"head":head,"edit":name(&edit)?,"expected":edit.expected,"workspace":workspace,"revision":model.revision().0});
        match &self.decision {
            Decision::Check => {
                if row.metres == metres {
                    return Err("The Workspace placement is already at this position".into());
                }
                Ok(
                    json!({"review":true,"guard":guard,"workspace":workspace,"placement":row.name,"from":row.metres,"pivot_m":metres,
                    "effect":"Copy only this pivot position in metres. The original scene keeps its own editable definition and history."}),
                )
            }
            Decision::Apply {
                guard: approved, ..
            } if &guard == approved => {
                let Response::SceneReceipt { receipt } = invoke(Scene::Submit { edit })? else {
                    return Err("Missing original scene receipt".into());
                };
                Ok(json!({"receipt":receipt,"workspace":workspace,"head":head}))
            }
            _ => Err("The reviewed Workspace position changed".into()),
        }
    }
}
