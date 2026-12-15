//! Register a single synthetic workspace with the Engine. Scene requests
//! are handled by the same open editor, cancellation and journal protocol
//! as a live desktop. Only the surrounding canvas snapshot stays fixed.
use super::*;
use lince_content::jobs::Poster;

pub(crate) fn start(
    engine: &engine::Engine,
    poster: Poster,
    scene: Scene,
    ws: Pid,
) -> (u64, JoinHandle<()>) {
    let registry = Arc::new(factories::registry());
    let view = View {
        active: Some(ws),
        locked: false,
        selected: Default::default(),
    };
    let snapshot =
        snapshot::capture(&scene, &snapshot::Index::new(&scene).unwrap(), &view).unwrap();
    let workspace = snapshot.active_workspace;
    let mut receiver = engine
        .register_canvas(
            uid("canvas", ws),
            "Private design check".into(),
            registry.clone(),
        )
        .unwrap();
    let mut state = api::State::new(snapshot, registry).unwrap();
    let worker = tokio::spawn(async move {
        while let Some(call) = receiver.recv().await {
            if call.is_cancelled() {
                continue;
            }
            let call = Arc::new(call);
            let result = match &call.request {
                api::Request::Scene {
                    workspace: target,
                    query,
                } if *target == workspace => {
                    let (reply, read) = mpsc::channel();
                    let task = crate::scene_doc::canvas::Task {
                        workspace: ws,
                        query: query.clone(),
                        origin: call.context.origin.clone(),
                        call: Arc::downgrade(&call),
                        canvas: crate::scene_doc::bridge::Canvas {
                            active: Some(ws),
                            scene: Some(crate::scene_doc::bridge::Rows::from(scene.clone())),
                            ..Default::default()
                        },
                        reply,
                    };
                    poster.post(move |w| crate::scene_doc::canvas::dispatch(w, task));
                    tokio::task::spawn_blocking(move || read.recv_timeout(Duration::from_secs(10)))
                        .await
                        .unwrap()
                        .expect("scene result")
                }
                api::Request::Scene { .. } => Err("The selected workspace changed".into()),
                query => state.handle(query),
            };
            let Ok(call) = Arc::try_unwrap(call) else {
                panic!("editor retained a completed request")
            };
            if !call.is_cancelled() {
                call.complete(result).unwrap();
            }
        }
    });
    (workspace, worker)
}
