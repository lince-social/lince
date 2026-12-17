//! Private engineering candidates, evaluated by the production worker.
use super::*;
use lince_laboratory::geist::engineering::{document::METHOD, examples};
use management::Receipts;

fn record(out: &mut Receipts, family: &str, member: &str, value: &Value, refusal: &str) {
    assert!(
        out.insert(
            format!("{family}/{member}"),
            json!({
                "kind":"engineering study through Cell and the registered worker",
                "refusal":refusal, "receipt":nucleus::json::sha256_hex(value).unwrap()
            })
        )
        .is_none()
    );
}

async fn run(engine: &Engine, input: &Value) -> Result<Value, String> {
    let receipt = send(
        engine,
        json!({"do":"model","task":{"study":{
            "method":METHOD.name,"input":{"json":input},"parameters":"",
            "inline_json":true,"trust_local":true
        }}}),
    )
    .await?;
    assert_eq!(receipt["method"], METHOD.name);
    assert_eq!(receipt["output"].as_str().unwrap().len(), 64);
    assert!(
        receipt["result"].is_object(),
        "Expected bounded JSON from {input}"
    );
    Ok(receipt["result"].clone())
}

async fn pair(engine: &Engine, input: &Value, invalid: &Value, reason: &str) -> Value {
    let valid = run(engine, input)
        .await
        .unwrap_or_else(|e| panic!("{reason}, valid study: {e}"));
    let denial = run(engine, invalid).await.expect_err(reason);
    assert!(!denial.is_empty(), "{reason}");
    valid
}

/// An edit's value as the stored document writes it: read and written in the current ecad
/// schema, which spells out fields an older input leaves implicit.
fn current(op: &str, value: &Value) -> Value {
    fn through<T: serde::de::DeserializeOwned + serde::Serialize>(value: &Value) -> Value {
        serde_json::to_value(
            serde_json::from_value::<T>(value.clone()).expect("a valid edit value"),
        )
        .unwrap()
    }
    match (op, value) {
        (_, Value::Null) => Value::Null,
        ("part", v) => through::<lince_ecad::Part>(v),
        ("instance", v) => through::<lince_ecad::Instance>(v),
        ("module", v) => through::<lince_ecad::Module>(v),
        ("net", v) => through::<lince_ecad::Net>(v),
        ("wire", v) => through::<lince_ecad::Wire>(v),
        (_, v) => v.clone(),
    }
}

async fn panel_board(engine: &Engine) -> Value {
    let input = examples::board();
    let mut broken = input.clone();
    broken["edits"][3]["route"]["steps"][0]["Track"]["to"][0] = json!(8_000_000);
    let result = pair(engine, &input, &broken, "signal trace no longer meets R1").await;
    // The stored document is written in the current schema, which spells out fields an older
    // input leaves implicit. Compare against the input read and written the same way.
    let before = &serde_json::to_value(
        serde_json::from_value::<lince_ecad::Design>(input["source"]["design"].clone())
            .expect("the example is a valid design"),
    )
    .unwrap();
    let after = &result["document"]["design"];
    assert_eq!(result["revision"], 2);
    assert_eq!(after["parts"], before["parts"]);
    assert_eq!(after["nets"], before["nets"]);
    assert_eq!(after["wires"], before["wires"]);
    assert_eq!(after["instances"]["1"], before["instances"]["1"]);
    assert_eq!(after["instances"]["2"]["label"], "R1");
    let x = |d: &Value| d["instances"]["2"]["board_at"][0].as_i64().unwrap();
    assert_eq!(x(after) - x(before), 1_000_000);
    for (i, net) in ["1", "2"].into_iter().enumerate() {
        let measurements = &result["nets"][net];
        assert_eq!(measurements["before"]["connected"], true);
        assert_eq!(measurements["after"]["connected"], true);
        let start = &measurements["before"]["forms"];
        let end = &measurements["after"]["forms"];
        assert!((start["length_m"].as_f64().unwrap() - 0.008).abs() < 1e-12);
        assert!((end["length_m"].as_f64().unwrap() - 0.009).abs() < 1e-12);
        assert!((end["resistance"].as_f64().unwrap()
            / start["resistance"].as_f64().unwrap() - 9. / 8.).abs() < 1e-12);
        let cross = &result["pins"][i];
        assert_eq!(cross["pin"], input["pins"][i]);
        assert_eq!(cross["package"], "R1");
        assert_eq!(cross["footprint_pad"], net);
        assert_eq!(cross["model_pin"], net);
        assert_eq!(cross["board_at"][0], 11_000_000);
    }
    assert_eq!(result["rules_pass"], true);
    assert_eq!(result["response"]["resistance_agrees"], true);
    assert_eq!(result["response"]["capacitance_agrees"], true);
    assert_eq!(result["electrical_pass"], true);
    let mut restricted = input.clone();
    restricted["limits"]["clearance"] = json!(3_100_000);
    let failed = run(engine, &restricted).await.unwrap();
    assert_eq!(failed["rules_pass"], false);
    assert_eq!(failed["electrical_pass"], false);
    assert!(failed["findings"].as_array().unwrap().iter().any(|f| {
        f["rule"] == "Clearance" && f["measured_nm"] == 3_000_000.
    }));
    let mut changed = input;
    changed["source_digest"] = result["source_digest"].clone();
    changed["source"]["design"]["instances"]["2"]["label"] = json!("External");
    assert!(run(engine, &changed).await.unwrap_err().contains("outside this study"));
    result
}

async fn panel_die(engine: &Engine) -> Value {
    let input = examples::die();
    let mut broken = input.clone();
    broken["layout"]["resistor"]["contacts"][1][0] = json!(49);
    broken["process"]["vias"][1]["at"][0] = json!(49);
    let result = pair(engine, &input, &broken, "contact moved off the end bar").await;
    let extraction = &result["extraction"];
    assert_eq!(extraction["area_nm2"], 50_000);
    assert_eq!(extraction["sheet_ohm"], 500.);
    assert_eq!(extraction["contacts_ohm"], 4.);
    assert_eq!(result["response"]["series_ohm"], 504.);
    assert_eq!(result["response"]["capacitance_agrees"], true);
    assert_eq!(result["response"]["resistance_agrees"], true);
    assert_eq!(result["electrical_pass"], true);
    let mut changed = input;
    changed["layout"]["cuts"] = json!([[10,0,20,3]]);
    let other = run(engine, &changed).await.unwrap();
    assert!(other["response"]["series_ohm"].as_f64().unwrap() > 504.);
    assert_eq!(other["electrical_pass"], false);
    result
}

// Start from a checked-in board, independently for each edit. An unchanged
// digest or a dropped edit is a failure, even if the method returned success.
async fn board(engine: &Engine, out: &mut Receipts) {
    let source: Value =
        serde_json::from_slice(include_bytes!("../../../ecad/tests/fixtures/b43.json")).unwrap();
    let mut query = json!({"operation":"board","source":source,"revision":source["revision"],
        "limits":{"clearance":200000,"min_width":200000,"min_drill":250000,"min_ring":100000,"edge":300000}});
    let mut stale = query.clone();
    stale["revision"] = json!(0);
    let base = pair(engine, &query, &stale, "board revision has advanced").await;
    assert_eq!(base["source_digest"], base["digest"]);
    assert_eq!(base["revision"], source["revision"]);
    let moved = panel_board(engine).await;
    record(out, "engineering", "board", &json!([base,moved]), "stale revision or disconnected trace");
    query["source_digest"] = base["digest"].clone();
    let design = &source["design"];
    let mut part = design["parts"]["1"].clone();
    part["version"] = json!("2");
    let pin = json!({"instance":1,"terminal":1});
    let mut net = design["nets"]["1"].clone();
    net["name"] = json!("Supply");
    let mut instance = design["instances"]["1"].clone();
    instance["label"] = json!("Input");
    let mut track = design["board"]["copper"]["1"].clone();
    track["shape"]["Track"]["width"] = json!(350000);
    let mut route = json!({"net":1,"from":[2000000,2000000],
        "steps":[{"Track":{"to":[10000000,2000000],"side":"Top","width":360000}}]});
    let good_route = route.clone();
    route["steps"] = json!([]);
    let edits = [
        (
            json!({"op":"part","id":1,"value":part}),
            json!({"op":"part","id":1}),
            "cannot remove a pinned part",
        ),
        (
            json!({"op":"module","id":2,"value":{"parent":1,"ports":{}}}),
            json!({"op":"module","id":2,"value":{"parent":2,"ports":{}}}),
            "module cycle",
        ),
        (
            json!({"op":"instance","id":1,"value":instance}),
            json!({"op":"instance","id":1}),
            "cannot delete a connected instance",
        ),
        (
            json!({"op":"net","id":1,"value":net}),
            json!({"op":"net","id":1}),
            "cannot leave copper and wires on a missing net",
        ),
        (
            json!({"op":"wire","id":1,"value":{"net":1,"path":[[1000000,1000000],[8000000,9000000]]}}),
            json!({"op":"wire","id":1,"value":{"net":1,"path":[]}}),
            "empty wire",
        ),
        (
            json!({"op":"copper","id":1,"value":track}),
            json!({"op":"copper","id":98765}),
            "unknown copper identity",
        ),
        (
            json!({"op":"outline","min":[0,0],"max":[31000000,14000000]}),
            json!({"op":"outline","min":[0,0],"max":[0,14000000]}),
            "zero width board",
        ),
        (
            json!({"op":"assign","instance":1,"part":99}),
            json!({"op":"assign","instance":1,"part":999}),
            "unknown replacement part",
        ),
        (
            json!({"op":"place","instance":1,"at":[3000000,1000000],"quarter_turns":0}),
            json!({"op":"place","instance":1,"at":[3000000,1000000],"quarter_turns":4}),
            "invalid rotation",
        ),
        (
            json!({"op":"disconnect","pin":pin}),
            json!({"op":"disconnect","pin":{"instance":1,"terminal":999}}),
            "unconnected pin",
        ),
        (
            json!({"op":"connect","pin":pin,"net":2}),
            json!({"op":"connect","pin":pin,"net":999}),
            "unknown destination net",
        ),
        (
            json!({"op":"unroute","net":1}),
            json!({"op":"unroute","net":999}),
            "unknown net",
        ),
        (
            json!({"op":"route","route":good_route}),
            json!({"op":"route","route":route}),
            "empty route",
        ),
    ];
    for (edit, invalid, reason) in edits {
        let op = edit["op"].as_str().unwrap();
        let mut prefix = match op {
            "assign" => vec![json!({"op":"part","id":99,"value":part})],
            "route" => vec![json!({"op":"unroute","net":1})],
            _ => vec![],
        };
        let mut request = query.clone();
        prefix.push(edit.clone());
        request["edits"] = json!(prefix);
        *prefix.last_mut().unwrap() = invalid;
        let mut rejected = query.clone();
        rejected["edits"] = json!(prefix);
        let result = pair(engine, &request, &rejected, reason).await;
        assert_eq!(result["source_digest"], base["digest"]);
        assert_ne!(result["digest"], base["digest"], "{op}");
        assert_eq!(result["revision"], 2);
        let candidate = &result["document"]["design"];
        match op {
            "assign" => assert_eq!(candidate["instances"]["1"]["part"], 99),
            "place" => assert_eq!(candidate["instances"]["1"]["board_at"], edit["at"]),
            "connect" | "disconnect" => {
                let attached = |id: &str| {
                    candidate["nets"][id]["pins"]
                        .as_array()
                        .unwrap()
                        .contains(&pin)
                };
                assert!(!attached("1"));
                assert_eq!(attached("2"), op == "connect");
            }
            "route" | "unroute" => {
                let paths: Vec<_> = candidate["board"]["copper"]
                    .as_object()
                    .unwrap()
                    .values()
                    .filter(|item| item["net"] == 1)
                    .collect();
                if op == "route" {
                    assert_eq!(paths.len(), 1);
                    assert_eq!(paths[0]["shape"]["Track"]["width"], 360000);
                } else {
                    assert!(paths.is_empty());
                }
            }
            "copper" => assert_eq!(candidate["board"]["copper"]["1"], edit["value"]),
            "outline" => assert_eq!(candidate["board"]["max"], edit["max"]),
            _ => {
                let table = format!("{op}s");
                let id = edit["id"].to_string();
                assert_eq!(
                    candidate[table.as_str()][id.as_str()],
                    current(op, &edit["value"]),
                    "{op}"
                );
            }
        }
        record(out, "engineering-edits", op, &result, reason);
    }
}

pub(super) async fn exercise(out: &mut Receipts) {
    let (engine, _home) = host().await;
    board(&engine, out).await;
    for (request, field, invalid, reason) in [
        (
            serde_json::from_str::<Value>(include_str!(
                "../../../laboratory/tests/fixtures/geist/v1/die-process.json"
            )).unwrap(),
            "tolerance_ohm",
            json!(-1.0),
            "negative tolerance",
        ),
        (
            examples::fastener(),
            "length_mm",
            json!(20.0),
            "fastener exceeds pocket",
        ),
        (
            json!({"operation":"replace-body","body":{"mass_kg":1.0,"inertia":[1.0,1.0,1.0],
            "center_m":[0.,0.,0.],"velocity_m_s":[2.,0.,0.],"spin_rad_s":[0.,0.,0.]},
            "mass_kg":2.0,"inertia":[2.,2.,2.],"center_m":[0.,0.,0.]}),
            "mass_kg",
            json!(0.0),
            "singular replacement",
        ),
        (
            json!({"operation":"beam","grain_rad":0.0,"load_n":11.0,"length_m":1.0,"width_m":0.1,"depth_m":0.1}),
            "depth_m",
            json!(0.0),
            "zero depth section",
        ),
        (
            json!({"operation":"reach","radius_m":1.0,"payload_kg":2.0,"acceleration_rad_s2":3.0,"limit_nm":5.0}),
            "limit_nm",
            json!(0.0),
            "invalid torque limit",
        ),
    ] {
        let op = request["operation"].as_str().unwrap();
        let mut rejected = request.clone();
        rejected[field] = invalid;
        let result = pair(&engine, &request, &rejected, reason).await;
        match op {
            "bolt" => {
                assert_eq!(result["occurrence"]["face"],8);
                let fit=&result["fit"];
                assert_eq!(fit["face"],8);
                assert_eq!(fit["spare_length_mm"],2.);
                assert_eq!(fit["slip_margin_n"],15.);
                assert_eq!(fit["folding_clearance_mm"],1.);
                assert_eq!(fit["holds_under_assumptions"],true);
                let rebuild = &result["assembly"];
                assert_eq!(rebuild["invalidated"], json!(["cut","joint","load"]));
                let placements = &rebuild["document"]["placements"];
                assert_eq!(placements[0]["name"], request["assembly"]["selection"]);
                assert_eq!(placements[0]["length_override_mm"],12.);
                assert_eq!(placements[1], request["assembly"]["placements"][1]);
                assert_eq!(rebuild["products"][0]["fit"], *fit);
                assert_eq!(rebuild["products"][1]["bolt"]["length_mm"],10.);
                assert_eq!(rebuild["stock"]["remaining_mm"],8.);
                let mut changed=request.clone();
                changed["assembly"]["selection"]=placements[1]["name"].clone();
                assert!(run(&engine,&changed).await.unwrap_err().contains("Named mounting face"));
                changed=request.clone();
                changed["assembly"]["available_mm"]=json!(21.);
                assert!(run(&engine,&changed).await.unwrap_err().contains("Insufficient shank stock"));
                changed=request.clone();
                changed["assembly"]["placements"][1]["name"]=placements[0]["name"].clone();
                assert!(run(&engine,&changed).await.unwrap_err().contains("unique named mounting face"));
                let mut changed=request.clone();
                changed["joint"]["fold"]["pivot_mm"][0]=json!(12.);
                let conflict=run(&engine,&changed).await.unwrap();
                assert_eq!(conflict["fit"]["folding_clearance_mm"],-1.);
                assert_eq!(conflict["fit"]["holds_under_assumptions"],false);
                changed["chosen"]=Value::Null;
                assert!(run(&engine,&changed).await.is_err());
            }
            "beam" => assert!((result["deflection_m"].as_f64().unwrap() - 4e-5).abs() < 1e-12),
            "die" => {
                assert_eq!(result["matches_reference"], true);
                assert_eq!(result["electrical_pass"], true);
                assert_eq!(result["response"]["capacitance_agrees"], true);
                assert_eq!(result["response"]["series_ohm"], 509.5);
                let output = result["response"]["dc_out_v"].as_f64().unwrap();
                assert!((output - 10_000. / (10_000. + 50. + 509.5)).abs() < 1e-12);
                let panel = panel_die(&engine).await;
                record(out, "engineering", op, &json!([result,panel]), "negative tolerance or broken contact");
                continue;
            }
            "reach" => {
                assert_eq!(result["required_nm"], 6.0);
                assert_eq!(result["feasible"], false);
            }
            "replace-body" => assert_eq!(result["body"]["velocity_m_s"][0], 1.0),
            _ => unreachable!(),
        }
        record(out, "engineering", op, &result, reason);
    }
    experiments::exercise(&engine, out).await;
    ecad::exercise(&engine, out).await;
}

#[path = "ecad.rs"]
mod ecad;

#[path = "experiments.rs"]
mod experiments;
