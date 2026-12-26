use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Known {
    pub path: PathBuf,
    pub digest: [u8; 32],
    pub workspace: u64,
}

pub(super) fn known(w: &World) -> Vec<Known> {
    let Some(sh) = w.ext::<Shared>() else {
        return Vec::new();
    };
    let feed = sh.feed.borrow();
    let Some(files) = &feed.config_files else {
        return Vec::new();
    };
    feed.workspaces
        .iter()
        .filter(|ws| {
            !ws.temporary && ws.stage.is_some() && ws.trashed.is_none() && ws.config_error.is_none()
        })
        .filter_map(|ws| {
            let (path, digest) = files.accepted(ws.pid)?;
            Some(Known {
                path,
                digest,
                workspace: ws.canvas_id,
            })
        })
        .collect()
}

pub(super) struct Revisit {
    file: Known,
    source: Source,
    canvas: String,
    name: String,
    active: u64,
    revision: u64,
}

async fn matches(
    engine: &engine::Engine,
    source: &Source,
    expected: &Known,
) -> Result<bool, String> {
    let approved = source.check(engine)?;
    if approved.path != expected.path {
        return Ok(false);
    }
    let bytes = engine
        .fetch_bytes(None, &source.grant, api::declaration::MAX_SOURCE as u64)
        .await
        .map_err(|e| e.to_string())?;
    Ok(source.check(engine)? == approved && blake3::hash(&bytes).as_bytes() == &expected.digest)
}

async fn state(
    engine: &engine::Engine,
    canvas_id: &str,
    workspace: u64,
    active: u64,
) -> Result<(u64, String), String> {
    if local_canvas(engine)? != canvas_id {
        return Err("The local canvas changed. Review again.".into());
    }
    let api::Response::Snapshot { snapshot } = canvas(
        engine,
        Some(canvas_id.into()),
        api::Request::Inspect {
            workspace: Some(workspace),
            selected_only: false,
            offset: 0,
            limit: 1,
        },
    )
    .await?
    else {
        return Err("Missing workspace inspection.".into());
    };
    if snapshot.active_workspace != active {
        return Err("The active workspace changed. Review again.".into());
    }
    let name = snapshot
        .workspaces
        .iter()
        .find(|ws| ws.id == workspace)
        .ok_or("The workspace closed.")?
        .name
        .clone();
    Ok((snapshot.revision, name))
}

pub(super) async fn inspect(
    engine: &engine::Engine,
    file: &Source,
    active: u64,
    known: &[Known],
) -> Result<Option<Revisit>, String> {
    if file.archive.is_some() || file.scope != Scope::File || known.is_empty() {
        return Ok(None);
    }
    let path = file.check(engine)?.path;
    let mut entries = known.iter().filter(|entry| entry.path == path);
    let Some(entry) = entries.next() else {
        return Ok(None);
    };
    if entries.next().is_some() {
        return Err("Several workspaces claim this file. Check the local files.".into());
    }
    if !matches(engine, file, entry).await? {
        return Ok(None);
    }
    let canvas = local_canvas(engine)?;
    let (revision, name) = state(engine, &canvas, entry.workspace, active).await?;
    Ok(Some(Revisit {
        file: entry.clone(),
        source: file.clone(),
        canvas,
        name,
        active,
        revision,
    }))
}

impl Revisit {
    pub(super) async fn focus(&self, engine: &engine::Engine) -> Result<Step, String> {
        let target = self.file.workspace;
        let (revision, name) = state(engine, &self.canvas, target, self.active).await?;
        if revision != self.revision
            || name != self.name
            || !matches(engine, &self.source, &self.file).await?
        {
            return Err("The saved workspace changed. Review it again.".into());
        }
        if self.active == target {
            return Ok(Step::Done("This workspace is already open."));
        }
        let api::Response::Receipt { receipt } = canvas(
            engine,
            Some(self.canvas.clone()),
            api::Request::Mutate {
                request_id: nucleus::new_uid("request"),
                expected_revision: self.revision,
                mutation: api::Mutation::SwitchWorkspace { workspace: target },
            },
        )
        .await?
        else {
            return Err("Missing workspace receipt.".into());
        };
        if receipt.workspace != Some(target) {
            return Err("The workspace did not open.".into());
        }
        Ok(Step::Done("Opened the existing workspace."))
    }

    pub(super) async fn separate(&self, engine: &engine::Engine) -> Result<Step, String> {
        open(
            engine,
            self.source.clone(),
            self.active,
            Some(self.file.digest),
        )
        .await
    }

    pub(super) fn controls(
        self: &Arc<Self>,
        panel: Panel,
        w: &mut World,
        parent: lince_sync::Node,
        step: Arc<Step>,
    ) {
        lince_sync::note(
            w,
            parent,
            &format!(
                "“{}” already uses this saved file. Open the current workspace with its latest edits, or review the saved file for a new private copy.",
                self.name
            ),
        );
        let existing = self.clone();
        let selected = step.clone();
        look::button(w, parent, "Open existing workspace", move |w| {
            if panel.active(w) != Some(existing.active) {
                return;
            }
            if !known(w).contains(&existing.file) {
                w.notices
                    .push("The workspace file changed. Review it again.".into());
                return;
            }
            let existing = existing.clone();
            panel.run(w, Some(&selected), move |engine, _| async move {
                existing.focus(&engine).await
            });
        });
        let existing = self.clone();
        look::button(w, parent, "Review a separate copy", move |w| {
            if panel.active(w) != Some(existing.active) {
                return;
            }
            let existing = existing.clone();
            panel.run(w, Some(&step), move |engine, _| async move {
                existing.separate(&engine).await
            });
        });
    }
}
