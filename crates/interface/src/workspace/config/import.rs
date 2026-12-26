use super::*;
use crate::canvas_host::inspector;
use engine::actions::Action;
use engine::file_grants::{GrantToken, Mode, Origin, Scope};
use lince_content::vocab::{FileMode, FileScope};
use lince_controls::look;
use nucleus::canvas::declaration::Definition;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Proposal {
    source: String,
    digest: blake3::Hash,
    revision: u64,
    active: u64,
    summary: String,
}

async fn source(engine: &engine::Engine, grant: &str) -> Result<Arc<[u8]>, String> {
    let id = grant
        .strip_prefix("file:")
        .and_then(GrantToken::parse)
        .ok_or("Choose one local Lingua file.")?;
    let verify = || {
        engine.file_grants.grant(id).filter(|g| {
            g.mode == Mode::Read && g.scope == Scope::File && g.origin == Origin::Picked
        })
    };
    let approved = verify().ok_or("Choose a workspace file in the local file picker.")?;
    let bytes = engine
        .fetch_bytes(None, grant, api::MAX_BYTES as u64)
        .await
        .map_err(|e| e.to_string())?;
    if verify() != Some(approved) {
        return Err("The file grant changed.".into());
    }
    Ok(bytes)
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

fn summarize(raw: &[u8]) -> Result<String, String> {
    let text = std::str::from_utf8(raw).map_err(|_| "Choose a UTF-8 Lingua file.")?;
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
        "Create a private copy of “{}” with {} items ({kinds}). {} Rules and Areas start paused. Application slots wait for matching windows. The selected file stays separate.",
        definition.name,
        definition.layout.items.len(),
        if records.is_empty() {
            "No Record references.".into()
        } else {
            format!("Uses existing Records {records}.")
        }
    ))
}

async fn review(engine: &engine::Engine, grant: String, active: u64) -> Result<Proposal, String> {
    let bytes = source(engine, &grant).await?;
    let digest = blake3::hash(&bytes);
    let summary = tokio::task::spawn_blocking(move || summarize(&bytes))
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
        digest,
        revision: snapshot.revision,
        active,
        summary,
    })
}

async fn create(engine: &engine::Engine, proposal: &Proposal) -> Result<(), String> {
    let bytes = source(engine, &proposal.source).await?;
    if blake3::hash(&bytes) != proposal.digest {
        return Err("The file changed. Review it again.".into());
    }
    let mutation = api::Mutation::CreateFrom {
        source: std::str::from_utf8(&bytes)
            .map_err(|e| e.to_string())?
            .into(),
    };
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
    lince_sync::picker(
        w,
        parent,
        "Review a .lingua workspace",
        item,
        FileMode::Read,
        FileScope::File,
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
                let result = review(&engine, grant, ws).await;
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
        let bytes = source(&engine, &grant).await.unwrap();
        let summary = summarize(&bytes).unwrap();
        assert!(summary.contains("Desk"));
        let proposal = Proposal {
            source: grant.clone(),
            digest: blake3::hash(&bytes),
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
        assert!(source(&engine, &grant).await.is_err());
        assert!(
            source(&engine, "https://example.invalid/desk.lingua")
                .await
                .is_err()
        );
    }
}
