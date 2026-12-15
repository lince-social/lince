use super::*;

fn stamp() -> Stamp {
    Stamp { hinge: 5, generation: 1, positive_axis: [0, 0, 1], origin: 4, time_ns: PERIOD_NS }
}

#[test]
fn text_is_payload_only_and_missing_input_is_not_zero() {
    let s = stamp();
    let a = decode(s, s, Sample::Joint { angle_rad: 10_f64.to_radians(), speed_rad_s: -PI / 6. }).unwrap();
    let text = br#"{"angle_deg":10,"speed_deg_s":-30}"#;
    let b = decode(s, s, Sample::Text(text)).unwrap();
    for (x, y) in a.into_iter().zip(b) {
        assert!((x - y).abs() < 1e-12);
    }
    for changed in [
        Stamp { time_ns: 0, ..s }, Stamp { generation: 2, ..s },
        Stamp { positive_axis: [0, 0, -1], ..s }, Stamp { origin: 99, ..s },
        Stamp { hinge: 0, ..s },
    ] {
        assert!(decode(s, changed, Sample::Text(text)).is_err());
    }
    for bad in [
        r#"{"angle_deg":10}"#, r#"{"angle_deg":10,"speed":-30}"#,
        r#"{"angle_deg":10,"speed_deg_s":0,"time_ns":0}"#,
        r#"{"angle_deg":0,"angle_deg":2,"speed_deg_s":0}"#,
        r#"{"angle_deg":181,"speed_deg_s":0}"#, "[10,-30]",
    ] {
        assert!(decode(s, s, Sample::Text(bad.as_bytes())).is_err());
    }
    assert!(decode(s, s, Sample::Joint { angle_rad: 0., speed_rad_s: f64::NAN }).is_err());
    assert_eq!(decode(s, s, Sample::Text(br#"{"angle_deg":0,"speed_deg_s":0}"#)).unwrap(), [0., 0.]);
}

#[test]
fn settling_checkpoints_preserve_optimizer_and_withhold_the_exam() {
    let mut request = Request { seed: 7, epochs: 2, resume: None };
    let first = request.clone().run(|| false).unwrap();
    assert!(!first.complete);
    let mut checkpoint = first.checkpoint;
    assert!(Evaluation { checkpoint: checkpoint.clone() }.run(|| false).is_err());
    let bytes = serde_json::to_vec(&checkpoint).unwrap();
    request.resume = Some(serde_json::from_slice(&bytes).unwrap());
    let second = request.clone().run(|| false).unwrap();
    assert!(second.complete);
    assert_eq!(second.model.bytes().unwrap(), request.clone().run(|| false).unwrap().model.bytes().unwrap());
    checkpoint.params[0] += 0.1;
    request.resume = Some(checkpoint);
    assert!(request.run(|| false).is_err());
}

#[test]
fn settling_selection_runs_both_routes_and_reloads_on_each_seed() {
    for seed in SEEDS {
        let mut request = Request { seed, epochs: 20, resume: None };
        let report = loop {
            let result = request.clone().run(|| false).unwrap();
            if result.complete {
                break result;
            }
            request.resume = Some(result.checkpoint);
        };
        let mut saved = project(seed, 20).unwrap();
        saved.install(report.model, description(seed, report.best_epoch)).unwrap();
        report.checkpoint.verify(&saved, 20).unwrap();
        let report = Evaluation { checkpoint: report.checkpoint }.run(|| false).unwrap();
        assert_eq!(report.acceptance.len(), 4);
        assert_eq!(report.stress.len(), 2);
        for pair in report.acceptance {
            assert!(!pair.passive.passed);
            assert!(pair.damping.passed);
            assert_eq!(pair.trained.physics_steps, 10_000);
            assert_eq!(pair.trained.decisions, 500);
            assert_eq!(pair.trained.requests.len(),500);
            assert!(pair.trained.requests.iter().all(|r|r.raw_nm==Some(r.applied_nm)
                && !r.saturated && r.text_nm.is_some()));
            assert!(pair.passive.requests.iter().all(|r|r.raw_nm.is_none()));
            assert_eq!(pair.trained.violations, 0);
            assert!(pair.trained.max_feature_error <= 1e-6);
            assert!(pair.trained.max_normalized_torque_error <= 1e-6);
            assert!(pair.trained.max_path_error.into_iter().all(|e| e <= 1e-4));
            assert_eq!(pair.trained.path_digest, pair.reloaded.path_digest);
            assert!(pair.trained.passed, "{:?}", pair.trained.first_failure);
        }
        assert!(report.complete);
    }
}
