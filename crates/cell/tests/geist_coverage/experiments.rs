//! Exercise every typed experiment via the shipped engineering entry point.
use super::*;
use lince_laboratory::geist::{
    runtime::{VisitPlan, Will},
    scenarios::{bridge, chair, portable},
};

async fn study(
    engine: &Engine,
    out: &mut Receipts,
    member: &str,
    data: Value,
    invalid: Value,
    reason: &str,
) -> Value {
    let request = |v: Value| json!({"operation":"experiment","study":{(member):v}});
    let result = pair(engine, &request(data), &request(invalid), reason).await;
    record(out, "experiments", member, &result, reason);
    result
}

pub(super) async fn exercise(engine: &Engine, out: &mut Receipts) {
    let drawing = json!(portable::drawings().unwrap().remove(0));
    let mut invalid = drawing.clone();
    invalid["step_ms"] = json!(0);
    let resolved = study(engine, out, "drawing", drawing, invalid, "zero step").await;
    let experiment = resolved["experiment"].clone();
    assert_eq!(experiment, json!(portable::Experiment::example()));
    let mut invalid = experiment.clone();
    invalid["period_ns"] = json!(0);
    let execution = study(
        engine,
        out,
        "experiment",
        experiment.clone(),
        invalid,
        "zero period",
    )
    .await;
    assert_eq!(execution["report"], resolved["report"]);
    assert!(
        !execution["report"]["comparisons"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let frames = &execution["report"]["ordinary"]["frames"];
    let trace = json!({"experiment":experiment,"frames":frames});
    let mut gap = trace.clone();
    gap["frames"].as_array_mut().unwrap().pop();
    let answer = study(
        engine,
        out,
        "trace",
        trace,
        gap,
        "incomplete frame sequence",
    )
    .await;
    assert_eq!(
        answer["verdicts"],
        execution["report"]["ordinary"]["verdicts"]
    );
    let variant = &experiment["variants"][0];
    let role = &variant["roles"][0];
    let mut destination = experiment.clone();
    destination["name"] = json!("Independent destination");
    let transfer = json!({"source":experiment,"variant":variant["name"],"role":role["name"],
        "destination":destination,"destination_variant":variant["name"],"destination_role":role["name"],
        "observe":role["observe"],"control":role["control"]});
    let mut escalated = transfer.clone();
    escalated["control"] = json!(["outside"]);
    let result = study(
        engine,
        out,
        "transfer",
        transfer,
        escalated,
        "control outside destination grant",
    )
    .await;
    assert_eq!(result["experiment"]["name"], destination["name"]);
    let malformed = json!({"operation":"experiment","study":{"unknown_study":{}}});
    assert!(run(engine, &malformed).await.is_err());
    record(
        out,
        "engineering",
        "experiment",
        &execution,
        "unknown experiment type",
    );

    let item = json!({"id":1,"xy_m":[0,0],"listed":true,"excluded":false,"grant":"Granted"});
    let group = json!({"mode":"Inside","half_m":[1,1,1],"margin_m":0.02,
        "remember_ms":1000,"action_budget":8,"bodies":[{"id":1,"incarnation":1,
        "board":{"mass_kg":0.2,"height_m":0.9,"speed_m_s":0.0}}],
        "boundaries":[{"at_ms":0,"elapsed_ms":0,"centre_m":[0,0,1],"members":[item],"ask":[
            {"id":1,"target_m":1,"deliver":1,"valid_ms":40,"wall_budget_ms":50}]},
            {"at_ms":10,"elapsed_ms":5,"centre_m":[0,0,1],"members":[item]}]});
    let mut invalid = group.clone();
    invalid["bodies"][0]["incarnation"] = json!(0);
    let result = study(engine, out, "area", group, invalid, "zero incarnation").await;
    assert_eq!(result["boundaries"].as_array().unwrap().len(), 2);

    let signals =
        json!({"plan":VisitPlan::for_will(Will::Communicating),"wills":["Communicating"]});
    let mut invalid = signals.clone();
    invalid["wills"] = json!([]);
    let result = study(
        engine,
        out,
        "signals",
        signals,
        invalid,
        "no controllers selected",
    )
    .await;
    let row = &result["comparisons"][0];
    assert_eq!(row["checkpoint_equal"], true);
    assert_eq!(row["replay_equal"], true);

    let crossing = json!({"stream":bridge::Stream::default(),"policy":"Central",
        "offsets_m":[0.0],"removed":[]});
    let mut invalid = crossing.clone();
    invalid["placements"] = json!([]);
    let result = study(
        engine,
        out,
        "crossing",
        crossing,
        invalid,
        "both placements and a planner",
    )
    .await;
    assert_eq!(result["traversals"][0].as_array().unwrap().len(), 2);
    let contact = json!({"design":chair::Design::default(),"response":"MovingMass",
        "pushes":[{"floor":"Timber","force_n":20,"height_m":0.6}]});
    let mut invalid = contact.clone();
    invalid["pushes"] = json!([]);
    let result = study(
        engine,
        out,
        "contact",
        contact,
        invalid,
        "empty floor and load set",
    )
    .await;
    let row = &result["comparisons"][0];
    for key in ["assisted", "withdrawn"] {
        assert!(row[key].as_array().is_some_and(|v| v.len() > 1));
    }
    let repair = json!({"outriggers":2,"rubber_feet":4,"stiffeners":2});
    let mut invalid = repair.clone();
    invalid["outriggers"] = json!(-1);
    let result = study(
        engine,
        out,
        "repair",
        repair,
        invalid,
        "negative replacement stock",
    )
    .await;
    assert!(result["simulated_steps"].as_u64().unwrap() > 0);

    let points: Vec<_> = (0..=3000u64)
        .map(|i| chair::Point {
            at_ns: i * 1_000_000,
            ..chair::Point::default()
        })
        .collect();
    let trace = json!({"step_ns":1_000_000,"samples":points});
    let mut gap = trace.clone();
    gap["samples"][2]["at_ns"] = json!(3_000_000);
    let result = study(
        engine,
        out,
        "contact_trace",
        trace,
        gap,
        "out-of-order point",
    )
    .await;
    assert_eq!(result["sampled_limits_pass"], true);
    assert_eq!(result["score"]["steps"], 3000);
}
