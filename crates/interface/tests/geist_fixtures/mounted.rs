//! The post-install owner keeps exclusive authority over the gesture.
//! Replay admitted strokes through a real mounted button and the native event path.
use super::*;
use lince_content::{harness::{headless_content, StageDouble}, rows::{Action, Role}, vocab::Lod};
use lince_controls::look;
use std::{rc::Rc, sync::mpsc};

pub(super) fn source() -> nucleus::geist::Call {
    nucleus::geist::Call {
        owner: "hoist".into(), member: "event".into(), version: 1,
        subject: "private-control".into(), part: vec!["raise".into()], args: Value::Null,
    }
}

pub(super) fn guard() -> Value {
    json!({"events":["activated"], "incarnation":"fresh"})
}

#[tokio::test]
async fn post_install_control_has_the_same_native_effect_as_headless_rule() {
    let index = include_bytes!("../../../laboratory/tests/fixtures/geist/v2/manifest.json");
    let data = decode(&graph::decode(index).unwrap()).unwrap();
    let story = &data["script"];
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let dir = tempfile::tempdir().unwrap();
    cell::geist::install(&engine, "private".into(), dir.path().to_owned()).unwrap();
    let owner = Arc::new(Hoist::default());
    let lease = engine.behaviors.attach("hoist".into(), owner.clone()).unwrap();
    let emitter = lease.emitter();
    let control = lease.emitter();
    let (send, queue) = mpsc::channel();
    let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [720., 540.]);
    stage.w().add_item(1, "Stroke", Rc::new(move |w, _, root| {
        let panel = look::column(w, root, 8.);
        let field = look::field(w, panel, "Stroke (mm)", "250", 16);
        let (control, send) = (control.clone(), send.clone());
        let registered = w.register_action(Rc::new(move |w, _, _| {
            let stroke: Value = serde_json::from_str(w.field_text(field).unwrap()).unwrap();
            let event = control.capture(source(), guard(), "activated", json!({"stroke":stroke})).unwrap();
            send.send(event).unwrap();
        }));
        let button = look::button(w, panel, "Raise", |_| {});
        w.on_click(button, Action::Id(registered, [0,0]));
    }));
    stage.place(1, [0.,0.], [500.,360.], Lod::Live);
    stage.attach();
    stage.pump();
    let input = stage.find(Role::TextInput, "Stroke (mm)").unwrap();

    // The desktop gesture supplies freshness. Units, conversion and owner
    // admission are unchanged from the simulation-clock connection.
    let mut live = data["binding"].clone();
    live["budget_ms"] = json!(15000);
    live["actions"][0]["call"]["subject"] = story["aliases"][0]["instance"].clone();
    live["reads"]["button"] = json!(source());
    let graph = &mut live["runtime"]["graph"];
    graph["retain"] = json!(true);
    graph["trigger"] = json!({"source":"button", "event":"activated", "max_age_ms":15000,
        "fields":{"stroke":{"number":{"min":0,"max":500,"unit":"mm"}}}});
    let slot = &mut graph["nodes"]["rack"]["inputs"]["source"];
    slot.as_object_mut().unwrap().remove("timing");
    slot["source"]["path"] = json!("/payload/stroke");
    let saved = run(&engine, json!({"do":"install","draft":live})).await;
    let binding = &saved["binding"];
    run(&engine, json!({"do":"change","binding":binding,"change":"enable"})).await;
    let mut trace = Vec::new();
    let mut previous = None;
    for e in story["events"].as_array().unwrap() {
        let decision = e["decision"].as_str().unwrap();
        if matches!(decision, "retired" | "budget") { continue; }
        let text = e["mm"].to_string();
        stage.w().enter_field(input, &text, true).unwrap();
        assert_eq!(stage.w().field_text(input),Some(text.as_str()));
        stage.pump();
        stage.click(Role::Button, "Raise").unwrap();
        let mut event = queue.try_recv().unwrap();
        assert!(queue.try_recv().is_err());
        if decision == "replay" {
            let (id, at) = previous.take().unwrap();
            event.occurrence = id;
            event.at_ms = at;
        } else if decision == "expired" {
            event.expires_at_ms = Some(event.at_ms);
        } else {
            previous = Some((event.occurrence.clone(), event.at_ms));
        }
        let receipts = emitter.deliver(&engine, event).await.unwrap();
        let row = &receipts[0];
        let effects = owner.0.lock().unwrap();
        match decision {
            "apply" => {
                assert_eq!(row["status"], "committed", "{receipts}");
                trace.push(json!([e["id"], e["at_ns"], effects.last().unwrap()]));
            }
            "replay" => assert_eq!(row["status"], "committed", "{receipts}"),
            "expired" | "malformed" | "range" => assert!(row["refused"].is_string(), "{receipts}"),
            _ => panic!("Unexpected input decision"),
        }
        assert_eq!(effects.len(), trace.len());
    }
    stage.click(Role::Button, "Raise").unwrap();
    let pending = queue.try_recv().unwrap();
    stage.w().remove_item(1);
    drop(lease);
    assert!(emitter.deliver(&engine, pending).await.is_err());
    assert_eq!(json!(trace), story["receipts"]);
    let measured = owner.0.lock().unwrap().iter().sum::<f64>();
    assert_eq!(json!(measured), story["final"]["height_m"]);
    println!("GEIST_MOUNTED {}", json!({"trace":trace,"measured":measured}));
}
