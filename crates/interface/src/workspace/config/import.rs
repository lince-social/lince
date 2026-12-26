use super::*;
use crate::canvas_host::inspector;
use engine::actions::Action;
use engine::file_grants::{GrantToken, Mode, Origin, Scope};
use lince_content::vocab::{FileMode, FileScope};
use lince_controls::look;
use nucleus::canvas::declaration::{Definition, Project};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Proposal {
    source: String,
    scope: Scope,
    digest: blake3::Hash,
    revision: u64,
    active: u64,
    summary: String,
}

fn folder(path: &Path) -> Result<(String, blake3::Hash), String> {
    if path.canonicalize().map_err(|e| e.to_string())? != path {
        return Err("The workspace folder moved.".into());
    }
    let dir = private::root(path).map_err(|e| e.to_string())?;
    let mut hash = blake3::Hasher::new();
    let mut remaining = api::MAX_BYTES;
    let mut read = |name: &str| -> Result<String, String> {
        let file =
            private::read(&dir, name).map_err(|_| format!("Missing workspace file {name}."))?;
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err("Expected an ordinary workspace file.".into());
        }
        let mut text = String::new();
        file.take(remaining as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        remaining = remaining
            .checked_sub(text.len())
            .ok_or("The combined project exceeds the 256 KiB copy limit.")?;
        hash.update(name.as_bytes());
        hash.update(&(text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
        Ok(text)
    };
    let root = read("Workspace.lingua")?;
    let (_, definition) = Project::read(root, read)?;
    Ok((definition.render()?, hash.finalize()))
}

async fn source(
    engine: &engine::Engine,
    grant: &str,
    scope: Scope,
) -> Result<(String, blake3::Hash), String> {
    let id = grant
        .strip_prefix("file:")
        .and_then(GrantToken::parse)
        .ok_or("Choose a local workspace.")?;
    let verify = || {
        engine
            .file_grants
            .grant(id)
            .filter(|g| g.mode == Mode::Read && g.scope == scope && g.origin == Origin::Picked)
    };
    let approved = verify().ok_or("Choose a workspace in the local picker.")?;
    let contents = match scope {
        Scope::File => {
            let bytes = engine
                .fetch_bytes(None, grant, api::MAX_BYTES as u64)
                .await
                .map_err(|e| e.to_string())?;
            (
                std::str::from_utf8(&bytes)
                    .map_err(|_| "Choose a UTF-8 Lingua file.")?
                    .into(),
                blake3::hash(&bytes),
            )
        }
        Scope::Folder => {
            let path = approved.path.clone();
            tokio::task::spawn_blocking(move || folder(&path))
                .await
                .map_err(|e| e.to_string())??
        }
    };
    if verify() != Some(approved) {
        return Err("The file grant changed.".into());
    }
    Ok(contents)
}

async fn canvas(engine: &engine::Engine, request: api::Request) -> Result<api::Response, String> {
    let result = engine
        .act(
            Action::Canvas {
                canvas: None,
                request,
            },
            None,
        )
        .await
        .map_err(|e| e.to_string())?;
    serde_json::from_value(result.data.ok_or("Missing workspace response.")?)
        .map_err(|e| e.to_string())
}

fn summarize(text: &str) -> Result<String, String> {
    let definition = Definition::parse(text)?;
    let request = api::Request::Mutate {
        request_id: nucleus::new_uid("request"),
        expected_revision: 0,
        mutation: api::Mutation::CreateFrom {
            source: text.into(),
        },
    };
    request.validate()?;
    definition.copy(&nucleus::new_uid("request"))?;
    let mut kinds = BTreeMap::<&str, usize>::new();
    let mut records = std::collections::BTreeSet::new();
    for item in &definition.layout.items {
        *kinds.entry(&item.kind).or_default() += 1;
        records.extend(&item.bindings);
    }
    let kinds = kinds
        .into_iter()
        .map(|(kind, n)| format!("{n} × {kind}"))
        .collect::<Vec<_>>()
        .join(", ");
    let records = records
        .into_iter()
        .map(|id: &String| id.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "Create a private copy of “{}” with {} items ({kinds}). {} Rules and Areas start paused. Application slots wait for matching windows. The original files stay separate.",
        definition.name,
        definition.layout.items.len(),
        if records.is_empty() {
            "No Record references.".into()
        } else {
            format!("Uses existing Records {records}.")
        }
    ))
}

async fn review(
    engine: &engine::Engine,
    grant: String,
    scope: Scope,
    active: u64,
) -> Result<Proposal, String> {
    let (text, digest) = source(engine, &grant, scope).await?;
    let summary = tokio::task::spawn_blocking(move || summarize(&text))
        .await
        .map_err(|e| e.to_string())??;
    let api::Response::Snapshot { snapshot } = canvas(
        engine,
        api::Request::Inspect {
            workspace: Some(active),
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
        return Err("The active workspace changed.".into());
    }
    Ok(Proposal {
        source: grant,
        scope,
        digest,
        revision: snapshot.revision,
        active,
        summary,
    })
}

async fn create(engine: &engine::Engine, proposal: &Proposal) -> Result<(), String> {
    let (source, digest) = source(engine, &proposal.source, proposal.scope).await?;
    if digest != proposal.digest {
        return Err("The file changed. Review it again.".into());
    }
    let mutation = api::Mutation::CreateFrom { source };
    let request = api::Request::Mutate {
        request_id: nucleus::new_uid("request"),
        expected_revision: proposal.revision,
        mutation,
    };
    let api::Response::Receipt { receipt } = canvas(engine, request).await? else {
        return Err("Missing workspace receipt.".into());
    };
    if receipt.persistence != api::Persistence::Saved {
        return Err("Copy created. Journal confirmation is pending.".into());
    }
    Ok(())
}

pub(super) fn mount(w: &mut World, parent: lince_sync::Node) {
    let item = w.rows.item[parent as usize];
    let prompt = w.signal(None::<Arc<Proposal>>);
    let working = w.signal(false);
    let active = |w: &World| crate::workspace::canvas_id(w, crate::workspace::active(w)?);
    for (label, kind, scope) in [
        ("Review a .lingua workspace", FileScope::File, Scope::File),
        (
            "Review a folder containing Workspace.lingua",
            FileScope::Folder,
            Scope::Folder,
        ),
    ] {
        lince_sync::picker(
            w,
            parent,
            label,
            item,
            FileMode::Read,
            kind,
            move |w, grant, _| {
                if w.gated() || w.cell_source(item).is_some() || w.get(working) {
                    return;
                }
                let Some((runtime, engine)) = inspector::backend(w) else {
                    return;
                };
                let Some(ws) = active(w) else { return };
                w.set(prompt, None);
                w.set(working, true);
                let grant = grant.to_string();
                let poster = w.poster();
                runtime.spawn(async move {
                    let result = review(&engine, grant, scope, ws).await;
                    poster.post(move |w: &mut World| {
                        if !w.rt.signal_alive(working.id) {
                            return;
                        }
                        w.set(working, false);
                        if w.gated() || active(w) != Some(ws) || w.cell_source(item).is_some() {
                            return;
                        }
                        match result {
                            Ok(p) => w.set(prompt, Some(Arc::new(p))),
                            Err(e) => w.notices.push(e.into()),
                        }
                    });
                });
            },
        );
    }
    w.effect(move |w| {
        if w.get(working) {
            look::label(w, parent, look::SMALL, look::MUTED, "Checking workspace…");
            return;
        }
        let Some(proposal) = w.get(prompt) else {
            return;
        };
        look::paragraph(w, parent, look::BODY, look::INK, &proposal.summary);
        let row = look::wrap_row(w, parent);
        look::button(w, row, "Create private copy", move |w| {
            if w.gated()
                || w.cell_source(item).is_some()
                || active(w) != Some(proposal.active)
                || w.get(working)
                || w.get(prompt).as_ref() != Some(&proposal)
            {
                return;
            }
            let Some((runtime, engine)) = inspector::backend(w) else {
                return;
            };
            let poster = w.poster();
            let proposal = proposal.clone();
            w.set(prompt, None);
            w.set(working, true);
            runtime.spawn(async move {
                let result = create(&engine, &proposal).await;
                poster.post(move |w: &mut World| {
                    if w.rt.signal_alive(working.id) {
                        w.set(working, false);
                    }
                    match result {
                        Ok(()) => w.notices.push("Private workspace created.".into()),
                        Err(e) => w.notices.push(e.into()),
                    }
                });
            });
        });
        look::button(w, row, "Cancel", move |w| w.set(prompt, None));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn folder_review_covers_each_part_and_rechecks_the_picked_scope() {
        let engine = engine::Engine::open_memory().await.unwrap();
        let data = tempfile::tempdir().unwrap();
        let manifest = data.path().join("Workspace.lingua");
        let definition = Definition::parse(include_str!(
            "../../../../nucleus/examples/Workspace.lingua"
        ))
        .unwrap();
        let project = Project::render(&definition, true).unwrap();
        std::fs::write(&manifest, &project.root).unwrap();
        let register = |path: &Path, scope| {
            engine
                .file_grants
                .mint(path, Mode::Read, scope, Origin::Picked, false)
                .unwrap()
        };
        let root = register(&manifest, Scope::File).source("");
        let token = register(data.path(), Scope::Folder);
        let grant = token.source("");
        assert!(source(&engine, &root, Scope::Folder).await.is_err());
        assert!(source(&engine, &grant, Scope::File).await.is_err());
        assert!(source(&engine, &grant, Scope::Folder).await.is_err());
        for (path, text) in &project.parts {
            std::fs::write(data.path().join(path), text).unwrap();
        }
        let (text, digest) = source(&engine, &grant, Scope::Folder).await.unwrap();
        assert_eq!(Definition::parse(&text).unwrap(), definition);
        let proposal = Proposal {
            source: grant.clone(),
            scope: Scope::Folder,
            digest,
            revision: 0,
            active: 1,
            summary: summarize(&text).unwrap(),
        };
        let (name, text) = project.parts.last_key_value().unwrap();
        let path = data.path().join(name);
        std::fs::write(&path, format!("{text}\n")).unwrap();
        assert!(
            create(&engine, &proposal)
                .await
                .unwrap_err()
                .contains("changed")
        );
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            let part = outside.path().join("other.lingua");
            std::fs::write(&part, text).unwrap();
            std::fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(&part, &path).unwrap();
            assert!(source(&engine, &grant, Scope::Folder).await.is_err());
            std::fs::remove_file(&path).unwrap();
        }
        std::fs::write(&path, text).unwrap();
        engine.file_grants.revoke(token);
        assert!(
            create(&engine, &proposal)
                .await
                .unwrap_err()
                .contains("picker")
        );
    }

    #[tokio::test]
    async fn read_only_choice_rejects_changed_bytes_and_withdrawn_grants_before_dispatch() {
        let engine = engine::Engine::open_memory().await.unwrap();
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join("Desk.lingua");
        let text = r#"Desk (@desk: 0) { r_8C7KHNCDGDCPJB0B0M9WXCX1RM
} r_8C7KHNCDGDCPJB0B0M9WXCX1RM

Extension @desk "lince.workspace" {
    version 1
    physics false
    items []
}
"#;
        std::fs::write(&path, text).unwrap();
        let token = engine
            .file_grants
            .mint(&path, Mode::Read, Scope::File, Origin::Picked, false)
            .unwrap();
        let grant = token.source("");
        let (loaded, digest) = source(&engine, &grant, Scope::File).await.unwrap();
        let summary = summarize(&loaded).unwrap();
        assert!(summary.contains("Desk"));
        let proposal = Proposal {
            source: grant.clone(),
            scope: Scope::File,
            digest,
            revision: 0,
            active: 1,
            summary,
        };
        std::fs::write(&path, text.replace("Desk", "Other")).unwrap();
        assert!(
            create(&engine, &proposal)
                .await
                .unwrap_err()
                .contains("changed")
        );
        engine.file_grants.revoke(token);
        assert!(source(&engine, &grant, Scope::File).await.is_err());
        assert!(
            source(&engine, "https://example.invalid/desk.lingua", Scope::File)
                .await
                .is_err()
        );
    }
}
