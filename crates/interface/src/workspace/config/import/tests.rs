use super::*;
use engine::{
    actions::Action,
    file_grants::{Mode, Origin},
};
use nucleus::canvas::declaration::Project;
use serde_json::json;

fn source(grant: &str, scope: Scope) -> Source {
    Source {
        grant: grant.to_string(),
        scope,
        root: None,
        archive: None,
    }
}

fn proposal(picked: Source, template: Template, digest: [u8; 32]) -> Proposal {
    let data = template.bind(&BTreeMap::new()).unwrap();
    Proposal {
        selection: Arc::new(Selection {
            source: picked,
            template,
            digest,
            active: 1,
            canvas: nucleus::new_uid("canvas"),
        }),
        proof: [0; 32],
        request: api::Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: 0,
            mutation: api::Mutation::CreateFrom {
                source: data.render().unwrap(),
            },
        },
        values: BTreeMap::new(),
        summary: setup::summary(&data),
        export: Err("unavailable".into()),
    }
}

#[tokio::test]
async fn folder_review_covers_each_part_and_rechecks_the_picked_scope() {
    let engine = engine::Engine::open_memory().await.unwrap();
    let data = tempfile::tempdir().unwrap();
    let manifest = data.path().join("Workspace.lingua");
    let definition = Definition::parse(include_str!(
        "../../../../../nucleus/examples/Workspace.lingua"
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
    assert!(source(&root, Scope::Folder).read(&engine).await.is_err());
    assert!(source(&grant, Scope::File).read(&engine).await.is_err());
    assert!(source(&grant, Scope::Folder).read(&engine).await.is_err());
    for (path, text) in &project.parts {
        std::fs::write(data.path().join(path), text).unwrap();
    }
    let (text, digest) = source(&grant, Scope::Folder).read(&engine).await.unwrap();
    assert_eq!(text.bind(&BTreeMap::new()).unwrap(), definition);
    let proposal = proposal(source(&grant, Scope::Folder), text, digest);
    let (name, text) = project.parts.last_key_value().unwrap();
    let path = data.path().join(name);
    std::fs::write(&path, format!("{text}\n")).unwrap();
    assert!(
        proposal
            .check(&engine)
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
        assert!(source(&grant, Scope::Folder).read(&engine).await.is_err());
        std::fs::remove_file(&path).unwrap();
    }
    std::fs::write(&path, text).unwrap();
    engine.file_grants.revoke(token);
    assert!(
        proposal
            .check(&engine)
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
    let (loaded, digest) = source(&grant, Scope::File).read(&engine).await.unwrap();
    let proposal = proposal(source(&grant, Scope::File), loaded, digest);
    assert!(proposal.summary.contains("Desk"));
    std::fs::write(&path, text.replace("Desk", "Other")).unwrap();
    assert!(
        proposal
            .check(&engine)
            .await
            .unwrap_err()
            .contains("changed")
    );
    engine.file_grants.revoke(token);
    assert!(source(&grant, Scope::File).read(&engine).await.is_err());
    assert!(
        source("https://example.invalid/desk.lingua", Scope::File)
            .read(&engine)
            .await
            .is_err()
    );
}

fn host(
    engine: &engine::Engine,
) -> (
    Arc<tokio::sync::Mutex<api::State>>,
    tokio::task::JoinHandle<()>,
) {
    let registry = vec![api::Descriptor {
        kind: "todo".into(),
        name: "Todo".into(),
        description: String::new(),
        settings: api::declaration::fields::schema("todo"),
        max_bindings: 32,
        placeable: true,
        configurable: true,
        composable: false,
        unavailable_reason: None,
    }];
    let snapshot = api::Snapshot {
        revision: 0,
        active_workspace: 1,
        workspaces: vec![api::Workspace {
            id: 1,
            name: "Main".into(),
            center: [0., 0.],
            zoom: 1.,
            style: Default::default(),
            environment: Default::default(),
            tiling: None,
            dynamics: Default::default(),
            view: None,
        }],
        placements: vec![],
        next_offset: None,
    };
    let state = Arc::new(tokio::sync::Mutex::new(
        api::State::new(snapshot, registry.clone()).unwrap(),
    ));
    let mut receiver = engine
        .register_canvas(nucleus::new_uid("canvas"), "Test".into(), registry)
        .unwrap();
    let live = state.clone();
    let task = tokio::spawn(async move {
        while let Some(call) = receiver.recv().await {
            let mut state = live.lock().await;
            let mut result = state.handle(&call.request);
            if let Ok(api::Response::Receipt { receipt }) = &mut result {
                state.mark_saved(&receipt.request_id).unwrap();
                receipt.persistence = api::Persistence::Saved;
            }
            call.complete(result).unwrap();
        }
    });
    (state, task)
}

const TEMPLATE: &str = r#"Desk (@desk: 0) { r_8C7KHNCDGDCPJB0B0M9WXCX1RM
} r_8C7KHNCDGDCPJB0B0M9WXCX1RM

Extension @desk "lince.workspace" {
    version 1
    physics true
    inputs { tasks { type "protein" } }
    items [{
        id "queue"
        kind "todo"
        center [12 90]
        size [220 180]
        bindings { protein { input "tasks" } }
    }]
}
"#;

#[tokio::test]
async fn setup_rechecks_authorized_protein_and_canvas_then_preserves_user_edits_on_repeat() {
    let engine = engine::Engine::open_memory().await.unwrap();
    let (state, task) = host(&engine);
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("Desk.lingua");
    std::fs::write(&path, TEMPLATE).unwrap();
    let token = engine
        .file_grants
        .mint(&path, Mode::Read, Scope::File, Origin::Picked, false)
        .unwrap();
    let grant = source(&token.source(""), Scope::File);
    let Step::Setup(selection) = open(&engine, grant.clone(), 1, None).await.unwrap() else {
        panic!()
    };
    assert!(state.lock().await.snapshot.placements.is_empty());
    let values = BTreeMap::from([("tasks".into(), "my-queue".into())]);
    assert!(
        setup::preview(&engine, selection.clone(), values.clone())
            .await
            .is_err()
    );
    let save = |limit| Action::SaveProtein {
        slug: "my-queue".into(),
        head: "My tasks".into(),
        ast: json!({"source":"record","limit":limit}),
    };
    let uid = engine.act(save(3), None).await.unwrap().created.unwrap();
    let stale = setup::preview(&engine, selection.clone(), values.clone())
        .await
        .unwrap();
    assert!(stale.summary.contains(&uid));
    assert!(stale.summary.contains("currently matches"));
    engine.act(save(1), None).await.unwrap();
    assert!(stale.check(&engine).await.unwrap_err().contains("changed"));
    let moved = setup::preview(&engine, selection.clone(), values.clone())
        .await
        .unwrap();
    canvas(
        &engine,
        None,
        api::Request::Mutate {
            expected_revision: 0,
            request_id: nucleus::new_uid("request"),
            mutation: api::Mutation::RenameWorkspace {
                workspace: 1,
                name: "My workspace".into(),
            },
        },
    )
    .await
    .unwrap();
    assert!(moved.check(&engine).await.unwrap_err().contains("changed"));
    assert!(state.lock().await.snapshot.placements.is_empty());
    let reviewed = setup::preview(&engine, selection, values.clone())
        .await
        .unwrap();
    let output = data.path().join("Shared.lingua");
    let target = engine
        .file_grants
        .mint(&output, Mode::Create, Scope::File, Origin::Picked, false)
        .unwrap();
    reviewed
        .export(&engine, target.source(""), data.path().join("managed"))
        .await
        .unwrap();
    let exported = std::fs::read_to_string(&output).unwrap();
    assert!(!exported.contains(&uid));
    assert!(!exported.contains("my-queue"));
    assert!(exported.contains("inputs"));
    assert!(
        reviewed
            .export(&engine, target.source(""), data.path().join("managed"))
            .await
            .is_err()
    );
    assert!(state.lock().await.snapshot.placements.is_empty());
    reviewed.create(&engine).await.unwrap();
    let created = state.lock().await.snapshot.clone();
    assert_eq!(created.placements.len(), 1);
    assert_eq!(created.workspaces.len(), 2);
    assert!(!created.workspaces[1].dynamics.physics);
    assert!(created.workspaces[1].dynamics.rules.paused);
    let api::Component::Native {
        settings, bindings, ..
    } = &created.placements[0].component
    else {
        panic!()
    };
    assert_eq!(settings["todo.protein"], uid);
    assert_eq!(bindings, std::slice::from_ref(&uid));
    let position = [82., 99.];
    canvas(
        &engine,
        None,
        api::Request::Mutate {
            expected_revision: created.revision,
            request_id: nucleus::new_uid("request"),
            mutation: api::Mutation::Move {
                workspace: created.active_workspace,
                placement: created.placements[0].id.clone(),
                position,
            },
        },
    )
    .await
    .unwrap();
    let Step::Setup(again) = open(&engine, grant, created.active_workspace, None)
        .await
        .unwrap()
    else {
        panic!()
    };
    let result = setup::preview(&engine, again, values).await;
    assert!(matches!(result, Err(message) if message.contains("already been set up")));
    let kept = state.lock().await.snapshot.clone();
    assert_eq!(kept.placements.len(), 1);
    assert_eq!(kept.workspaces.len(), 2);
    assert_eq!(kept.placements[0].geometry.position, position);
    task.abort();
}

#[tokio::test]
async fn accepted_renamed_definition_can_be_revisited_or_explicitly_copied() {
    let engine = engine::Engine::open_memory().await.unwrap();
    let (state, worker) = host(&engine);
    let target = state.lock().await.snapshot.active_workspace;
    let file = tempfile::tempdir().unwrap();
    let managed = file.path().join("workspaces");
    std::fs::create_dir(&managed).unwrap();
    let path = managed.join("My desk.lingua");
    let text = include_str!("../../../../../nucleus/examples/Workspace.lingua");
    std::fs::write(&path, text).unwrap();
    let files = Files::open(file.path(), &Scene::new());
    let id = Pid::generate();
    files.track(
        id,
        "My desk.lingua",
        Some(*blake3::hash(text.as_bytes()).as_bytes()),
    );
    let (accepted, digest) = files.accepted(id).unwrap();
    let known = vec![revisit::Known {
        path: accepted,
        digest,
        workspace: target,
    }];
    let choose = |path: &Path| {
        let token = engine
            .file_grants
            .mint(path, Mode::Read, Scope::File, Origin::Picked, false)
            .unwrap();
        (source(&token.source(""), Scope::File), token)
    };
    let (picked, grant) = choose(&path);
    let other = file.path().join("Same UID.lingua");
    std::fs::write(&other, text).unwrap();
    let (untracked, _) = choose(&other);
    assert!(
        revisit::inspect(&engine, &untracked, target, &known)
            .await
            .unwrap()
            .is_none()
    );
    let already = revisit::inspect(&engine, &picked, target, &known)
        .await
        .unwrap()
        .unwrap();
    already.focus(&engine).await.unwrap();
    assert_eq!(state.lock().await.snapshot.revision, 0);
    canvas(
        &engine,
        None,
        api::Request::Mutate {
            expected_revision: 0,
            request_id: nucleus::new_uid("request"),
            mutation: api::Mutation::CreateWorkspace {
                name: "Elsewhere".into(),
            },
        },
    )
    .await
    .unwrap();
    let from = state.lock().await.snapshot.active_workspace;
    assert_ne!(from, target);
    assert!(already.focus(&engine).await.is_err());
    let proposed = revisit::inspect(&engine, &picked, from, &known)
        .await
        .unwrap()
        .unwrap();
    std::fs::write(&path, format!("{text}\n")).unwrap();
    assert!(proposed.focus(&engine).await.is_err());
    std::fs::write(&path, text).unwrap();
    let reopen = revisit::inspect(&engine, &picked, from, &known)
        .await
        .unwrap()
        .unwrap();
    let Step::Review(proposal) = reopen.separate(&engine).await.unwrap() else {
        panic!()
    };
    assert!(proposal.summary.contains("private copy"));
    assert_eq!(state.lock().await.snapshot.workspaces.len(), 2);
    reopen.focus(&engine).await.unwrap();
    let snapshot = state.lock().await.snapshot.clone();
    assert_eq!(snapshot.active_workspace, target);
    assert_eq!(snapshot.workspaces.len(), 2);
    assert!(snapshot.placements.is_empty());
    let stale = revisit::inspect(&engine, &picked, target, &known)
        .await
        .unwrap()
        .unwrap();
    engine.file_grants.revoke(grant);
    assert!(stale.focus(&engine).await.is_err());
    assert!(stale.separate(&engine).await.is_err());
    worker.abort();
}

#[tokio::test]
async fn picked_folder_revisits_only_a_selected_matching_split_project_and_rechecks_all_parts() {
    let engine = engine::Engine::open_memory().await.unwrap();
    let (state, worker) = host(&engine);
    let target = state.lock().await.snapshot.active_workspace;
    let data = tempfile::tempdir().unwrap();
    let managed = data.path().join("workspaces");
    std::fs::create_dir(&managed).unwrap();
    let id = Pid::generate();
    let mut definition = Definition::parse(include_str!(
        "../../../../../nucleus/examples/Workspace.lingua"
    ))
    .unwrap();
    definition.uid = format!("r_{}", id.ulid());
    let project = Project::render(&definition, true).unwrap();
    for (name, text) in &project.parts {
        std::fs::write(managed.join(name), text).unwrap();
    }
    let name = format!("Workspace-{}.lingua", id.ulid());
    std::fs::write(managed.join(&name), &project.root).unwrap();
    std::fs::write(managed.join("Part-orphan.lingua"), "not a project").unwrap();
    std::fs::write(managed.join("file-grants.kept"), "not a project").unwrap();
    std::fs::write(managed.join(".hidden.lingua"), "not a project").unwrap();
    std::fs::write(managed.join("Another desk.lingua"), &project.root).unwrap();
    let token = engine
        .file_grants
        .mint(&managed, Mode::Read, Scope::Folder, Origin::Picked, false)
        .unwrap();
    let picked = source(&token.source(""), Scope::Folder);
    let files = Files::open(data.path(), &Scene::new());
    files.track(id, &name, Some(nucleus::json::sha256(&project).unwrap()));
    let (path, digest) = files.accepted(id).unwrap();
    let known = vec![revisit::Known {
        path,
        digest,
        workspace: target,
    }];
    let roots = picked.roots(&engine).await.unwrap();
    assert_eq!(roots.len(), 2);
    assert_eq!(roots[0].0, "Another desk.lingua");
    assert_eq!(roots[1].0, name);
    assert!(
        revisit::inspect(&engine, &roots[0].1, target, &known)
            .await
            .unwrap()
            .is_none()
    );
    let Step::Revisit(existing) = inspect_source(&engine, roots[1].1.clone(), target, &known)
        .await
        .unwrap()
    else {
        panic!()
    };
    existing.focus(&engine).await.unwrap();
    assert!(matches!(
        existing.separate(&engine).await.unwrap(),
        Step::Review(_)
    ));
    let (part, text) = project.parts.first_key_value().unwrap();
    std::fs::write(managed.join(part), format!("{text}\n")).unwrap();
    assert!(existing.focus(&engine).await.is_err());
    assert!(existing.separate(&engine).await.is_err());
    std::fs::write(managed.join(part), text).unwrap();
    let mut traversal = picked.clone();
    traversal.root = Some("../Workspace.lingua".into());
    assert!(traversal.path(&engine).is_err());
    assert!(traversal.read(&engine).await.is_err());
    engine.file_grants.revoke(token);
    assert!(picked.roots(&engine).await.is_err());
    assert!(existing.focus(&engine).await.is_err());
    assert_eq!(state.lock().await.snapshot.revision, 0);
    worker.abort();
}
