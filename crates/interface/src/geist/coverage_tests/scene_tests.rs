//! A saved bracket, real Stage workspace and registered scene endpoint.
//! A preview, accepted Design edit and transfer back to the original are
//! three distinct operations. Only the last one changes the open journal.
use super::*;
use design_tests::{call, read};
use lince_scene::{NewWorkspace, Scene, SceneOp};
use nucleus::canvas::{
    Request as Canvas, Response,
    scene::operation::{Edit, Inspection, Operation, Receipt, Request as SceneRequest},
};

fn proof(receipt: &impl serde::Serialize, reason: &str) -> Value {
    json!({"kind":"mounted workspace scene","refusal":reason,
        "receipt":nucleus::json::sha256_hex(receipt).unwrap()})
}

async fn invoke(
    engine: &engine::Engine,
    workspace: u64,
    query: SceneRequest,
) -> Result<Response, String> {
    let action = engine::actions::Action::Canvas {
        canvas: None,
        request: Canvas::Scene { workspace, query },
    };
    let result = engine.act(action, None).await.map_err(|e| e.to_string())?;
    serde_json::from_value(result.data.ok_or("missing scene response")?).map_err(|e| e.to_string())
}

async fn inspect(engine: &engine::Engine, workspace: u64) -> Inspection {
    let response = invoke(engine, workspace, SceneRequest::Inspect)
        .await
        .unwrap();
    let Response::Scene { inspection } = response else {
        panic!("missing open scene")
    };
    assert!(inspection.editable);
    inspection
}

async fn submit(
    engine: &engine::Engine,
    workspace: u64,
    current: &Inspection,
    operation: Operation,
) -> Receipt {
    let edit = Edit {
        request_id: nucleus::new_uid("request"),
        document: current.document.clone(),
        expected: current.revision.clone(),
        operation,
    };
    let change = SceneRequest::Submit { edit: edit.clone() };
    let Response::SceneReceipt { receipt } =
        invoke(engine, workspace, change.clone()).await.unwrap()
    else {
        panic!("expected a publication receipt")
    };
    assert_eq!(receipt.edit, edit);
    let Response::SceneReceipt { receipt: again } =
        invoke(engine, workspace, change).await.unwrap()
    else {
        panic!("missing idempotent replay")
    };
    assert_eq!(again, receipt);
    receipt
}

async fn edit_scene(engine: &engine::Engine, workspace: u64, cases: &mut Cases) {
    let initial = inspect(engine, workspace).await;
    assert_eq!(initial.placements.len(), 1);
    assert!(
        invoke(engine, workspace + 1, SceneRequest::Inspect)
            .await
            .is_err()
    );
    let view = proof(&initial, "wrong workspace");
    cases.save("canvas", "scene", view.clone());
    cases.save("scene", "inspect", view);
    let source = initial.placements[0].handle.clone();
    let mut bad = source.clone();
    bad.slot = serde_json::from_value(json!(nucleus::new_uid("slot"))).unwrap();
    let stale = |current: &Inspection, operation| SceneRequest::Submit {
        edit: Edit {
            request_id: nucleus::new_uid("request"),
            document: current.document.clone(),
            expected: current.revision.clone(),
            operation,
        },
    };
    assert!(
        invoke(
            engine,
            workspace,
            stale(&initial, Operation::PlaceCopy { source: bad })
        )
        .await
        .is_err()
    );
    let copy = submit(
        engine,
        workspace,
        &initial,
        Operation::PlaceCopy {
            source: source.clone(),
        },
    )
    .await;
    let placed = inspect(engine, workspace).await;
    assert_eq!(placed.placements.len(), 2);
    assert_ne!(placed.revision, initial.revision);
    assert_eq!(placed.revision, copy.revision);
    let copied = proof(&copy, "nonexistent placement handle");
    cases.save("scene", "submit", copied.clone());
    cases.save("scene-operations", "place-copy", copied);
    let receipt = |request_id| SceneRequest::Receipt {
        document: copy.edit.document.clone(),
        request_id,
    };
    assert!(
        invoke(engine, workspace, receipt(nucleus::new_uid("request")))
            .await
            .is_err()
    );
    let Response::SceneReceipt { receipt: stored } =
        invoke(engine, workspace, receipt(copy.edit.request_id.clone()))
            .await
            .unwrap()
    else {
        panic!("receipt was not retained")
    };
    assert_eq!(stored, copy);
    cases.save("scene", "receipt", proof(&stored, "unknown request id"));
    assert!(
        invoke(
            engine,
            workspace,
            stale(
                &placed,
                Operation::Undo {
                    request_id: nucleus::new_uid("request")
                }
            )
        )
        .await
        .is_err()
    );
    let undone = submit(
        engine,
        workspace,
        &placed,
        Operation::Undo {
            request_id: copy.edit.request_id,
        },
    )
    .await;
    let before = inspect(engine, workspace).await;
    assert_eq!(before.placements, initial.placements);
    cases.save(
        "scene-operations",
        "undo",
        proof(&undone, "missing operation to undo"),
    );

    let owner = engine.behaviors.owner("design").unwrap();
    let subject = "private workspace fork";
    let fork = json!({"workspace":true,"bounds":[[-50,-50,-50],[50,50,50]],"proxy_m":[1.,1.,1.]});
    let captured = read(owner.as_ref(), call(subject, "capture", fork.clone())).await;
    let parts = captured["world"]["parts"].as_object().unwrap();
    let (part, row) = parts
        .iter()
        .next()
        .expect("a placement from the saved bracket");
    let part = part.parse::<u64>().unwrap();
    let next = row["centre_m"][0].as_f64().unwrap() + 1.25;
    let mut args = fork.clone();
    args["fields"] = json!([{"name":"east","quantity":{"Centre":{"part":part,"axis":0}},
        "write":[-100.,100.]}]);
    args["commands"] = json!([{"port":0,"value":next}]);
    let keep = call(subject, "keep", args);
    // Keep has its own independent receipt in the Design group.
    let saved = design_tests::publish(owner.as_ref(), &mut Cases::default(), keep, "fork").await;
    assert_eq!(inspect(engine, workspace).await, before);
    let transfer = call(
        subject,
        "writeback",
        json!({"part":part,"head":saved["head"],
        "bounds":fork["bounds"],"proxy_m":fork["proxy_m"]}),
    );
    let result = design_tests::publish(owner.as_ref(), cases, transfer, "transfer one pivot").await;
    let outcome: Receipt = serde_json::from_value(result["receipt"].clone()).unwrap();
    let Operation::Move { target, metres } = outcome.edit.operation.clone() else {
        panic!("expected a move")
    };
    assert_eq!(target, source);
    let after = inspect(engine, workspace).await;
    assert_eq!(after.placements[0].metres, metres);
    assert_ne!(after.placements[0].metres, before.placements[0].metres);
    assert_eq!(after.placements.len(), 1);
    assert!(
        invoke(
            engine,
            workspace,
            stale(
                &before,
                Operation::Move {
                    target,
                    metres: before.placements[0].metres.clone()
                }
            )
        )
        .await
        .is_err()
    );
    cases.save(
        "scene-operations",
        "move",
        proof(&outcome, "stale scene revision"),
    );
    submit(
        engine,
        workspace,
        &after,
        Operation::Undo {
            request_id: outcome.edit.request_id,
        },
    )
    .await;
    assert_eq!(
        inspect(engine, workspace).await.placements,
        initial.placements
    );
}

pub(super) async fn exercise(stage: &mut StageDouble, engine: &engine::Engine, cases: &mut Cases) {
    let dir = tempfile::tempdir().unwrap();
    let ws = Pid::generate();
    let mut scene = Scene::new();
    scene
        .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: lince_scene::Workspace::new(ws, "Mounted", 0),
            settings: vec![],
        })))
        .unwrap();
    let (send, _content, _dynamics) = lince_wire::channels().unwrap();
    let (runner, _grants, adder) =
        lince_stage::harness::spawn_null_with(Default::default(), send, move |s| {
            let canvas = s.add_workspace();
            let view = s.add_view(0, canvas);
            s.set_camera(view, [0., 0.], 1.);
            s.set_workspace_pid(canvas, ws);
            let (mut ext, adder) = crate::adding::Ext::new(None, canvas, ws, None).unwrap();
            ext.spaces_mut()
                .placed(ws, canvas, lince_scene::Cameras::default());
            ext.spaces_mut().set_order(s, &[ws]);
            (adder, ext)
        })
        .unwrap();
    let w = stage.w();
    let feed = crate::workspace::Feed::from_scene(
        &scene,
        ws,
        crate::commands::table(),
        dir.path().join("keys.lingua"),
    );
    let components = w.ext::<Placing>().unwrap().workspace.clone();
    let _command = crate::workspace::install(w, &components, feed, adder.clone());
    crate::scene_doc::install(w, Default::default(), Some(adder), dir.path());
    crate::scene_doc::mount_saved_for_test(w, ws, dir.path());
    let (workspace, broker) =
        crate::canvas_host::mounted_tests::start(engine, w.poster(), scene, ws);
    let work = edit_scene(engine, workspace, cases);
    tokio::pin!(work);
    loop {
        tokio::select! {
            ()=&mut work=>break,
            _=tokio::time::sleep(Duration::from_millis(1))=>{stage.pump();}
        }
    }
    broker.abort();
    assert!(broker.await.unwrap_err().is_cancelled());
    runner.stop().unwrap();
}
