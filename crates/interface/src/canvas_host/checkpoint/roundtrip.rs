use super::*;

pub(crate) async fn pass(
    root: &Path,
    home: Pid,
    engine: Arc<Engine>,
    reader: Sender,
) -> (Sender, io::Result<()>) {
    let sources = crate::workspace::config::Files::open(root, &Scene::new());
    let mut service = Service {
        sources,
        poster: None,
        status: Default::default(),
        files: Files::open(root).unwrap(),
        reader,
        runtime: Handle::current(),
        engine,
        canvas: uid("canvas", home),
    };
    tokio::task::spawn_blocking(move || {
        let result = service.pass(false, None);
        (service.reader, result)
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn an_unrecognized_workspace_never_dispatches_without_an_accepted_baseline() {
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let home = Pid::generate();
    let (journal, _, mut lanes) =
        lince_journal::Journal::open(&root.path().join("journal"), Default::default()).unwrap();
    let mut reader = lanes.pop().unwrap();
    reader.push(lince_scene::Batch {
        group: 0,
        ops: vec![lince_scene::SceneOp::AddWorkspace(Box::new(
            lince_scene::NewWorkspace {
                workspace: lince_scene::Workspace::new(home, "Desk", 0),
                settings: vec![],
            },
        ))],
    });
    reader.flush_blocking(TIMEOUT).unwrap();
    let (reader, result) = pass(root.path(), home, engine.clone(), reader).await;
    result.unwrap();
    let path = root
        .path()
        .join("workspaces")
        .join(format!("Workspace-{}.lingua", home.ulid()));
    let mut doc = Definition::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc.name = "Incoming".into();
    let incoming = doc.render().unwrap();
    std::fs::write(&path, &incoming).unwrap();
    std::fs::remove_file(
        root.path()
            .join("workspaces/.accepted")
            .join(format!("{}.base", home.ulid())),
    )
    .unwrap();
    let (mut reader, result) = pass(root.path(), home, engine, reader).await;
    assert!(result.unwrap_err().to_string().contains("requires review"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), incoming);
    let scene = reader.read_scene().recv_timeout(TIMEOUT).unwrap();
    assert_eq!(scene.workspaces[&home].name.as_ref(), "Desk");
    drop(reader);
    drop(lanes);
    journal.close();
}

pub(crate) fn receipts(scene: &Scene, home: Pid) -> Vec<api::KeptReceipt> {
    let index = snapshot::Index::new(scene).unwrap();
    let view = crate::canvas_host::View {
        output: 0,
        active: Some(home),
        selected: Default::default(),
        locked: false,
    };
    let snapshot = snapshot::capture(scene, &index, &view).unwrap();
    crate::canvas_host::history::recover(
        scene,
        snapshot,
        Arc::new(crate::canvas_host::factories::registry()),
    )
    .unwrap()
    .kept_receipts()
}
