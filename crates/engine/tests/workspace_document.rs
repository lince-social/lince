//! Stage 010: the existing workspace policy decides who joins a workspace's tiny model
//! document, and as what. An identified editor is admitted through the editors' audience and
//! the person's permissions; a restricted visitor only when the policy turns visitors on; no
//! principal reaches the trusted local authority; a policy change takes access away at once.

#![cfg(test)]

use engine::{
    Engine,
    actions::Action,
    workspace_sync::{Change, Client, Command, DocumentPrincipal, DocumentRole, Request},
};
use serde_json::{Value, json};

async fn act(
    engine: &Engine,
    command: Command,
    actor: Option<&str>,
) -> Result<engine::actions::ActionOutcome, engine::EngineError> {
    engine
        .act(
            Action::Workspace {
                request: Request {
                    client: Client::default(),
                    command,
                },
            },
            actor.map(str::to_owned),
        )
        .await
}

fn policy(visitors: bool) -> Value {
    let mut policy = json!({"required_capabilities":[],"ceiling":{"read":{"all":[]},"grants":[]}});
    if visitors {
        policy["visitors"] = json!(true);
    }
    policy
}

async fn person(engine: &Engine, head: &str, role: Option<&str>) -> String {
    let uid = store::records::create(
        &engine.store.pool,
        store::records::NewRecord {
            slug: None,
            kind: nucleus::RecordKind::Person,
            head,
            body: "",
            quantity: store::exact::zero(),
        },
    )
    .await
    .unwrap()
    .uid;
    if let Some(role) = role {
        engine
            .act(
                Action::AssignRoles {
                    person: uid.clone(),
                    roles: vec![role.into()],
                    expected_revision: 0,
                },
                None,
            )
            .await
            .unwrap();
    }
    uid
}

async fn workspace(engine: &Engine, name: &str, visitors: bool) -> String {
    act(
        engine,
        Command::Create {
            name: name.into(),
            policy: policy(visitors),
        },
        None,
    )
    .await
    .unwrap()
    .created
    .unwrap()
}

async fn revision(engine: &Engine, workspace: &str) -> i64 {
    act(
        engine,
        Command::Inspect {
            workspace: workspace.into(),
            permitted_view: false,
        },
        None,
    )
    .await
    .unwrap()
    .data
    .unwrap()["revision"]
        .as_i64()
        .unwrap()
}

#[tokio::test]
async fn the_workspace_policy_admits_an_identified_editor_and_visitors_only_when_on() {
    let engine = Engine::open_memory().await.unwrap();
    let role = store::auth::ensure_role(&engine.store.pool, "Editor")
        .await
        .unwrap();
    for key in ["record:read", "workspace:read", "workspace:update"] {
        let (subject, operation) = key.split_once(':').unwrap();
        let permission = store::auth::ensure_permission(&engine.store.pool, subject, operation)
            .await
            .unwrap();
        store::auth::grant(&engine.store.pool, role, permission)
            .await
            .unwrap();
    }
    let editor = person(&engine, "Editor", Some("Editor")).await;
    let stranger = person(&engine, "Stranger", None).await;
    let private = workspace(&engine, "Private", false).await;
    let open = workspace(&engine, "Open", true).await;

    // The identified editor, through the editors' audience and its own permissions.
    let access = engine
        .workspace_document_access(&DocumentPrincipal::Identified(editor.clone()), &private)
        .await
        .unwrap();
    assert_eq!(access.role, DocumentRole::Editor);
    assert_eq!(access.epoch, revision(&engine, &private).await);
    assert_eq!(access.document, None);

    // A person without the workspace's permissions, an empty actor and an unknown one: none of
    // them falls back to the trusted local authority.
    for actor in [stranger.as_str(), "", "r_00000000000000000000000000"] {
        assert!(
            engine
                .workspace_document_access(&DocumentPrincipal::Identified(actor.into()), &private)
                .await
                .is_err(),
            "{actor:?} was admitted"
        );
    }

    // Visitors: refused while the policy keeps them off, admitted once it turns them on.
    assert!(matches!(
        engine
            .workspace_document_access(&DocumentPrincipal::Visitor, &private)
            .await,
        Err(engine::EngineError::Forbidden(_))
    ));
    assert_eq!(
        engine
            .workspace_document_access(&DocumentPrincipal::Visitor, &open)
            .await
            .unwrap()
            .role,
        DocumentRole::Visitor
    );

    // A policy that takes editing from everyone: the editor reads on, at a new epoch, and the
    // visitors of the open workspace lose access when it turns them off.
    let mut viewers_only = policy(false);
    viewers_only["editors"] = json!({"everyone": false, "actors": [], "roles": []});
    for (ws, next) in [(&private, viewers_only), (&open, policy(false))] {
        let pending = act(
            &engine,
            Command::Propose {
                workspace: ws.clone(),
                request_id: nucleus::new_uid("request"),
                base_revision: revision(&engine, ws).await,
                change: Change::Policy { policy: next },
            },
            None,
        )
        .await
        .unwrap()
        .data
        .unwrap();
        act(
            &engine,
            Command::Review {
                workspace: ws.clone(),
                proposal: pending["proposal"].as_str().unwrap().into(),
                request_id: nucleus::new_uid("request"),
                expected_revision: revision(&engine, ws).await,
                approve: true,
            },
            None,
        )
        .await
        .unwrap();
    }
    let after = engine
        .workspace_document_access(&DocumentPrincipal::Identified(editor.clone()), &private)
        .await
        .unwrap();
    assert_eq!(after.role, DocumentRole::Viewer);
    assert!(after.epoch > access.epoch);
    assert!(
        engine
            .workspace_document_access(&DocumentPrincipal::Visitor, &open)
            .await
            .is_err()
    );
}
