//! Inspect the real simulation Castle setting on the Stage inbox. Opening
//! this private draft must neither run a scenario nor settle any promises.
use super::*;
use crate::{adding::Ext, spaces::components::SIMULATION};
use lince_scene::{Content, NewWorkspace, Scene, SceneOp, Value as SettingValue};
use lince_spaces::simulation::{Draft, Folder};

fn queued(inbox: &mut Ext) -> Draft {
    let mut requests = inbox.queued_additions();
    assert_eq!(requests.len(), 1);
    let request = requests.pop().unwrap();
    assert!(request.groups.is_empty());
    let [item] = request.items.as_slice() else { panic!("expected one Castle") };
    assert!(matches!(&item.placement.content, Content::Native {kind} if &**kind == SIMULATION));
    let [(name, SettingValue::Text(text))] = item.settings.as_slice() else {
        panic!("expected a serialized simulation draft")
    };
    assert_eq!(&**name, "simulation.castle");
    let draft: Draft = serde_json::from_str(text).unwrap();
    assert_eq!(draft.source, Folder::Private);
    assert_eq!(draft.output, Folder::Private);
    assert!(draft.current_database && draft.run.is_none());
    assert_eq!(draft.selected_cell, "current");
    let model: ::simulation::scenario::Scenario = serde_json::from_str(&draft.scenario).unwrap();
    model.validate().unwrap();
    assert_eq!(model.cells.len(), 1);
    assert_eq!(model.cells[0].name, "current");
    assert!(model.cells[0].database.is_none());
    assert_eq!(chrono::DateTime::parse_from_rfc3339(&draft.through).unwrap().timestamp_millis(),
        model.end_ms);
    draft
}

fn commitment(id: &str, amount: &str) -> Value {
    let value = nucleus::DecimalValue::parse_inferred(amount).unwrap();
    json!({"transfer":id,"revision":7,"promise":"shipment","exchange":"goods",
        "person":"client","occurrence":"batch","state":"agreed","unit":"kg",
        "application_record":"private-stock","outgoing":true,"canonical_remaining":value})
}

pub(super) fn exercise(cases: &mut Cases) {
    let dir = tempfile::tempdir().unwrap();
    let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024.,768.]);
    let w = stage.w();
    install_store(w, dir.path());
    let ws = Pid::generate();
    let mut scene = Scene::new();
    scene.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
        workspace: lince_scene::Workspace::new(ws, "Transfers", 0), settings: vec![],
    }))).unwrap();
    let mut feed = crate::workspace::Feed::from_scene(&scene, ws, commands::table(),
        dir.path().join("interface.lingua"));
    feed.placed(ws, 0, Default::default());
    let (mut inbox, adder) = Ext::new(None, 0, ws, None).unwrap();
    let placing = w.ext::<Placing>().unwrap();
    let _operations = crate::workspace::install(w, &placing.workspace, feed, adder.clone());
    w.set_ext(Rc::new(Placing {
        workspace:placing.workspace.clone(), components:placing.components.clone(),
        adder:Some(adder), canvas:Default::default(), view:0, sands:Default::default(),
    }));

    let promise = json!({"transfer":{"uid":"sale","revision":7,
        "promises":[{"uid":"shipment","receiver":"client","giver":"supplier",
            "exchange":"goods","delta":2.5,"unit":"kg"}],
        "private_applications":[{"person":"client","exchange":"goods","record":"private-stock"}]},
        "promise_uid":"shipment","person":"client","assumption":0,"loan":false});
    let balance = json!({"commitments":[commitment("sale","1.25")]});
    let child = commitment("child","3.75");
    let group = json!({"root":"sale","person":"client","rows":[
        {"uid":"sale","children":[{"uid":"child","required":true},{"uid":"optional","required":false}],
            "private_applications":[{"person":"client","balance":balance}]},
        {"uid":"child","private_applications":[
            {"person":"client","balance":{"commitments":[child,child]}},
            {"person":"supplier","balance":{"incomplete":["other account"]}}]}]});

    for (member, args, refusal) in [
        ("promise", promise, "unrelated party"),
        ("balance", balance.clone(), "incomplete commitments"),
        ("group", group, "private required children"),
    ] {
        let call = desktop(&format!("transfer-simulation/{member}"), args);
        let mut bad = call.clone();
        match member {
            "promise" => bad.args["person"] = json!("unrelated"),
            "balance" => bad.args["incomplete"] = json!(["missing"]),
            _ => bad.args["rows"][0]["children_details_hidden"] = json!(true),
        }
        assert!(handle(w, Intent::Check(bad), true).is_err());
        let offer = handle(w, Intent::Check(call.clone()), true).unwrap();
        assert_eq!(offer["review"], true);
        assert_eq!(offer["queued"], false);
        let mut changed = call.clone();
        match member {
            "promise" => changed.args["transfer"]["promises"][0]["delta"] = json!(4),
            "balance" => changed.args["commitments"][0]["revision"] = json!(8),
            _ => changed.args["root"] = json!("child"),
        }
        // Both drafts are valid. Only the reviewed one may reach the inbox.
        let other = handle(w, Intent::Check(changed.clone()), true).unwrap();
        assert_ne!(other["guard"], offer["guard"]);
        assert!(handle(w, apply(&changed, offer["guard"].clone()), true).is_err());
        assert!(inbox.queued_additions().is_empty());
        let done = handle(w, apply(&call, offer["guard"].clone()), true).unwrap();
        assert_eq!(done["outcome"]["queued"], true);
        let draft = queued(&mut inbox);
        assert_eq!(draft.assumptions.len(), if member == "group" { 2 } else { 1 });
        let mut amounts = BTreeMap::new();
        for form in &draft.assumptions {
            assert_eq!(form["person"], "client");
            assert_eq!(form["record"], "private-stock");
            assert_eq!(form["unit"], "kg");
            assert_eq!(form["incoming"], member == "promise");
            assert_eq!(form["source"]["revision"], 7);
            assert_eq!(form["source"]["promise"], "shipment");
            let id = form["source"]["transfer"].as_str().unwrap();
            assert!(amounts.insert(id, form["amount"].as_str().unwrap()).is_none());
        }
        assert_eq!(amounts["sale"], if member == "promise" { "2.5" } else { "1.25" });
        if member == "group" { assert_eq!(amounts["child"], "3.75"); }
        cases.save("transfer-simulation", member,
            json!({"kind":"queued private Simulation Castle","queued":true,
                "receipt":nucleus::json::sha256_hex(&draft.assumptions).unwrap(),
                "refusal":format!("{refusal} and substitution after review")}));
    }
    let call = desktop("transfer-simulation/balance", balance);
    let offer = handle(w, Intent::Check(call.clone()), true).unwrap();
    drop(inbox);
    let error = handle(w, apply(&call, offer["guard"].clone()), true).unwrap_err();
    assert!(error.contains("could not queue"), "{error}");
}
