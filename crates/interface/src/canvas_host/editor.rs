use super::{Host, NewItem, Pid, Scene, SceneOp, api, history, snapshot};
use std::sync::Arc;
use tokio::runtime::Handle;

impl Host {
    pub(super) fn commit_editor(
        &mut self,
        (owner, workspace): (api::Editor, Pid),
        version: u64,
        mut ops: Vec<SceneOp>,
        refresh: Vec<NewItem>,
        scene: &Scene,
        live: Box<dyn FnOnce() -> bool + Send>,
    ) -> Result<bool, String> {
        if ops.is_empty() || ops.len() > 4096 {
            return Err("Submit one bounded editor change.".into());
        }
        let view = self.adder.canvas_view().ok_or("The canvas is closed.")?;
        let view = self.await_reply(view)?;
        if view.locked || view.active != Some(workspace) {
            return Err("Open and unlock the editor's workspace.".into());
        }
        let index = snapshot::Index::new(scene)?;
        let id = snapshot::workspace_id(scene, workspace);
        if index.spaces.get(&id) != Some(&workspace) {
            return Err("Choose a local workspace.".into());
        }
        let mut next = self.synchronized(scene, &view, &index)?;
        let mut bytes = Vec::new();
        let mut proposed = scene.clone();
        for op in &ops {
            lince_journal::codec::Writer { buf: &mut bytes }.put(op);
            if bytes.len() > 4 << 20 {
                return Err("Editor change exceeds 4 MiB.".into());
            }
            proposed.apply(op).map_err(|e| e.to_string())?;
        }
        proposed.check().map_err(|e| e.to_string())?;
        let result = snapshot::capture(&proposed, &snapshot::Index::new(&proposed)?, &view)?;
        let request = api::Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: next.snapshot.revision,
            mutation: api::Mutation::OwnerEdit {
                workspace: id,
                owner,
                digest: *blake3::hash(&bytes).as_bytes(),
            },
        };
        let engine = self.cell.engine.clone();
        let editor = self.editor.clone();
        let receipt = Handle::current().block_on(editor.act(&engine, request, |call| {
            let mut receipt = next.accept_owner_edit(&call.request, result)?;
            ops.extend(history::record(scene, &next, &index));
            let checked = Arc::clone(&call);
            let durable = self.commit(
                version,
                ops,
                refresh,
                scene,
                Box::new(move || !checked.is_cancelled() && live()),
            )?;
            if durable {
                next.mark_saved(&receipt.request_id)?;
                receipt.persistence = api::Persistence::Saved;
            }
            self.state = Some(next);
            Ok(receipt)
        }))?;
        Ok(receipt.persistence == api::Persistence::Saved)
    }
}
