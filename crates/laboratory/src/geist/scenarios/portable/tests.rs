use super::*;
use crate::geist::scenarios::study::Study;
use serde_json::json;

#[test]
fn chair_policy_moves_to_a_different_owner_only_after_review_and_releases_it() {
    let seat = drawings()
        .unwrap()
        .into_iter()
        .find(|d| d.name == "Seat disturbance")
        .unwrap();
    let mut table = seat.clone();
    table.name = "Workshop table".into();
    table.assumptions = "Fixed feet, rotational inertia 8 kg m² and a 0.6 m lever arm.".into();
    table.dynamics = "m0=x1+0.01*(0.6*x2-x3-120*x0-10*x1)/8; x0+0.01*m0,m0,x2".into();
    table.readings[2].0 = "rail force".into();
    table.actions[0].0 = "foot brace".into();
    // A second identical load after release separates active stabilization
    // from any permanent change to the structure.
    table.events = vec![
        (10, "rail force".into(), 20.),
        (30, "rail force".into(), -20.),
        (190, "rail force".into(), 20.),
        (210, "rail force".into(), -20.),
    ];
    table.variants = BTreeMap::from([(
        "Support".into(),
        vec![Rule {
            actor: "table".into(),
            read: vec!["rail force".into()],
            change: vec!["foot brace".into()],
            text: "0*x0".into(),
            gate: false,
        }],
    )]);
    let target = table.resolve().unwrap();
    let original = run(&target, || false).unwrap();
    assert!(original.comparisons[0].frames[10].after[1] > 0.);
    let mut transfer = Transfer {
        source: seat.resolve().unwrap(),
        variant: "Counter".into(),
        role: "chair".into(),
        destination: target.clone(),
        destination_variant: "Support".into(),
        destination_role: "table".into(),
        observe: vec!["rail force".into()],
        control: vec!["foot brace".into()],
        accepted_assumptions: None,
    };
    let evaluate = |t: &Transfer| {
        serde_json::from_value::<Study>(json!({"transfer":t}))
            .unwrap()
            .evaluate()
    };
    assert!(evaluate(&transfer).unwrap_err().contains("assumptions"));
    transfer.accepted_assumptions = Some(target.assumptions.clone());
    let mut wheeled = transfer.clone();
    wheeled.destination.assumptions = "Free rolling casters. No fixed contact.".into();
    assert!(evaluate(&wheeled).unwrap_err().contains("assumptions"));
    let mut unsafe_range = transfer.clone();
    unsafe_range.destination.start.schema.inputs[2].max = 200.;
    assert!(
        evaluate(&unsafe_range)
            .unwrap_err()
            .contains("operating range")
    );
    let mut wrong_units = transfer.clone();
    wrong_units.destination.start.schema.inputs[2].unit = "kN".into();
    assert!(evaluate(&wrong_units).unwrap_err().contains("units"));
    let mut smaller_actuator = transfer.clone();
    smaller_actuator.destination.start.schema.outputs[0].max = 10.;
    assert!(evaluate(&smaller_actuator).is_err());

    let result = evaluate(&transfer).unwrap();
    let experiment: Experiment = serde_json::from_value(result["experiment"].clone()).unwrap();
    let report: Report = serde_json::from_value(result["report"].clone()).unwrap();
    assert_eq!(report.assumptions, target.assumptions);
    assert_eq!(report.comparisons.len(), 2);
    let active = &report.comparisons[0];
    let released = &report.comparisons[1];
    assert_eq!(active.frames[10].actions[0].actor, "table");
    assert_eq!(active.frames[10].actions[0].readings, [20.]);
    assert_eq!(active.frames[10].levels, [12.]);
    assert_eq!(active.frames[190].levels, [12.]);
    assert!(active.feasible);
    assert!(active.frames.iter().all(|f| f.after[0].abs() < 1e-12));
    assert_eq!(released.withdrew_at, Some(150));
    assert_eq!(released.frames[10].levels, [12.]);
    assert!(
        released.frames[150..]
            .iter()
            .all(|f| f.actions.is_empty() && f.levels == [0.])
    );
    assert!((released.frames[190].after[1] - 0.015).abs() < 1e-12);
    assert_eq!(
        score(&experiment, &released.frames).unwrap().len(),
        target.criteria.len()
    );
    assert_eq!(
        run(&transfer.destination, || false).unwrap().source,
        original.source
    );
}
