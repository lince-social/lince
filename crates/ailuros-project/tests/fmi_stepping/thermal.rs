//! Deterministic protocol peer, typed ports and the actual network solver.
//! No compiler, shared object or model service is involved in this case.
use super::*;
use lince_ailuros_package::{Limits, Role, read::Archive};
use lince_ailuros_project::{
    fmi::{
        Fmu,
        thermal::{Mapping, Settings, Trace},
    },
    session::{Expectation, SaveOutcome, Seed, Session},
};

fn bind_body() -> Mapping {
    Mapping {
        power: "dissipation".into(),
        temperature: "temperature".into(),
        parameters: BTreeMap::from([("capacity".into(), 10.)]),
    }
}

fn deterministic(
    trace: &Trace,
    fmu: &Fmu,
    session: &Session,
    scratch: &std::path::Path,
    name: &str,
    lost: Option<f64>,
) -> FmuDomain {
    let map = bind_body();
    let binding = trace.connect(session.project(), name, fmu, &map).unwrap();
    let (host, _) = model_host(Offered::default(), lost);
    let run = Run {
        parameters: map.parameters,
        binary: "test/insulated-body".into(),
        platform: "synthetic".into(),
        binary_digest: "test-only".into(),
        recipe: scratch.join(format!("{name}.jsonl")),
    };
    FmuDomain::open(fmu, &binding, host, &run).unwrap()
}

#[test]
fn fmi_thermal_comparison() {
    const INPUT: &str = "experiments/body.study.json";
    const OUTPUT: &str = "experiments/body.field.json";
    let scratch = tempfile::tempdir().unwrap();
    let (mut s, _) = Session::new_project_in(scratch.path(), "Housing", Seed::Sheet).unwrap();
    let xml = description(false, false);
    let archive = pack(&[("modelDescription.xml", xml.as_bytes())]);
    let fmu = read_fmu(&archive, ReadLimits::DEFAULT).unwrap();
    let settings = Settings {
        switch_off_ms: Some(350),
        origin_ns: 2_000_000_003,
        ..Settings::default()
    };
    let reference = settings.reference(&s).unwrap();
    let volts = describe(
        xml.replace("unit=\"W\"", "unit=\"V\"").as_bytes(),
        ReadLimits::DEFAULT,
    )
    .unwrap();
    let why = reference
        .connect(s.project(), "body", &volts, &bind_body())
        .unwrap_err();
    assert!(why.contains('V') && why.contains('W'), "{why}");
    let mut model = deterministic(&reference, &fmu, &s, scratch.path(), "body", None);
    let trace = reference.clone().compare(&mut model, || false).unwrap();
    assert_eq!(
        trace.schedule().unwrap(),
        [0, 100, 200, 300, 350, 400, 500, 600, 700, 800, 900, 1000]
    );
    assert_eq!(trace.points[4].at_ns, settings.origin_ns + 350 * MS);
    assert_eq!(trace.points[4].watts, Some(0.0));
    for p in &trace.points {
        let held_ns = (p.at_ns - settings.origin_ns).min(350 * MS);
        let hand = 300. + 0.08 * held_ns as f64 / 1e9;
        assert!((p.native_k - hand).abs() < 1e-9);
        assert!((p.external_k.unwrap() - hand).abs() < 1e-9);
    }
    let end = trace.points.last().unwrap();
    assert!((end.dissipated_j - 0.28).abs() < 1e-10);
    assert!((end.external_k.unwrap() - 300.028).abs() < 1e-9);
    let bytes=serde_json::to_vec(&serde_json::json!({
        "schema":"ailuros.study/1","data":{"source":settings,"model_sha256":fmu.provenance.sha256,"map":bind_body()}
    })).unwrap();
    s.stage_source(INPUT, bytes, Role::Source).unwrap();
    let result = serde_json::to_vec(&serde_json::json!({
        "schema":"ailuros.field/1","data":trace,
        "producer":"test host/1", "inputs":{(INPUT):s.sources()[INPUT].digest},
        "replay":std::fs::read_to_string(scratch.path().join("body.jsonl")).unwrap()
    }))
    .unwrap();
    s.stage_derived(
        OUTPUT,
        result.clone(),
        vec![INPUT.into()],
        "test host/1".into(),
    )
    .unwrap();
    let mut gone = deterministic(&reference, &fmu, &s, scratch.path(), "lost", Some(0.45));
    let refused = reference.clone().compare(&mut gone, || false).unwrap_err();
    assert!(refused.contains(LOST), "{refused}");
    assert_eq!(gone.now(), settings.origin_ns + 400 * MS);
    let mut cancelled = deterministic(&reference, &fmu, &s, scratch.path(), "cancel", None);
    assert!(
        reference
            .compare(&mut cancelled, || true)
            .unwrap_err()
            .contains("cancelled")
    );
    assert_eq!(s.bytes_of(OUTPUT), Some(result.as_slice()));

    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("Housing.ailuros");
    // Only the result and the replay are embedded in this project.
    assert!(matches!(
        s.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let mut zip = Archive::from_bytes(std::fs::read(path).unwrap()).unwrap();
    let recipient = tempfile::tempdir().unwrap();
    let (mut offline, _) = Session::open_in(recipient.path(), &mut zip, Limits::DEFAULT).unwrap();
    offline.set_capabilities(vec![]);
    assert!(!offline.sources().keys().any(|path| path.ends_with(".fmu")));
    let stored: serde_json::Value =
        serde_json::from_slice(offline.bytes_of(OUTPUT).unwrap()).unwrap();
    let recovered: Trace = serde_json::from_value(stored["data"].clone()).unwrap();
    assert_eq!(recovered.schedule().unwrap(), trace.schedule().unwrap());
    assert!((recovered.points[4].external_k.unwrap() - 300.028).abs() < 1e-9);
    assert_eq!(offline.sources()[OUTPUT].inputs, [INPUT]);
    assert!(
        stored["replay"]
            .as_str()
            .unwrap()
            .contains(fmu.provenance.sha256.as_ref().unwrap())
    );
}

#[test]
fn the_source_available_body_uses_the_same_loss_input_at_three_communication_rates() {
    let scratch = tempfile::tempdir().unwrap();
    let (s, _) = Session::new_project_in(scratch.path(), "Battery", Seed::Sheet).unwrap();
    let xml = include_bytes!("../../../worker/tests/fmu/modelDescription.xml");
    let description = include_bytes!("../../../worker/tests/fmu/buildDescription.xml");
    let sources = include_bytes!("../../../worker/tests/fmu/insulated_body.c");
    let archive = pack(&[
        ("modelDescription.xml", xml),
        ("sources/buildDescription.xml", description),
        ("sources/insulated_body.c", sources),
    ]);
    let fmu = read_fmu(&archive, ReadLimits::DEFAULT).unwrap();
    assert!(fmu.rights.source_available);
    let no_code = pack(&[
        ("modelDescription.xml", xml),
        ("sources/buildDescription.xml", description),
    ]);
    assert!(
        !read_fmu(&no_code, ReadLimits::DEFAULT)
            .unwrap()
            .rights
            .source_available
    );
    let mut map = bind_body();
    map.power = "power".into();
    for interval_ms in [100, 50, 25] {
        let settings = Settings {
            interval_ms,
            ..Settings::default()
        };
        let trace = settings.reference(&s).unwrap();
        let binding = trace.connect(s.project(), "body", &fmu, &map).unwrap();
        assert!((binding.initial_inputs["power"] - 0.8).abs() < 1e-9);
        let (host, model) = model_host(BOTH, None);
        let mut domain = FmuDomain::open(
            &fmu,
            &binding,
            host,
            &Run {
                parameters: map.parameters.clone(),
                binary: "synthetic".into(),
                binary_digest: "synthetic".into(),
                platform: "test".into(),
                recipe: scratch.path().join(format!("held-{interval_ms}.jsonl")),
            },
        )
        .unwrap();
        assert!((model.lock().unwrap().body.power - 0.8).abs() < 1e-9);
        assert_eq!(domain.now(), 0);
        let solved = trace.compare(&mut domain, || false).unwrap();
        let last = solved.points.last().unwrap();
        assert_eq!(solved.points.len(), (1000 / interval_ms + 1) as usize);
        assert!((last.native_k - 300.08).abs() < 1e-9);
        assert!((last.external_k.unwrap() - last.native_k).abs() <= settings.tolerance_k);
        assert!((last.dissipated_j - 0.8).abs() < 1e-9);
    }
}

#[test]
fn a_fixed_step_stops_before_execution_if_an_edge_would_be_lost() {
    let scratch = tempfile::tempdir().unwrap();
    let (s, _) = Session::new_project_in(scratch.path(), "Battery", Seed::Sheet).unwrap();
    let mut fmu = describe(description(false, false).as_bytes(), ReadLimits::DEFAULT).unwrap();
    let mut original = None;
    for interval_ms in [100, 50, 25] {
        let trace = Settings {
            switch_off_ms: Some(350),
            interval_ms,
            ..Settings::default()
        }
        .reference(&s)
        .unwrap();
        let times = trace.schedule().unwrap();
        let at = times.binary_search(&350).unwrap();
        assert_eq!(times[at - 1], if interval_ms == 25 { 325 } else { 300 });
        assert_eq!(times[at + 1], if interval_ms == 25 { 375 } else { 400 });
        assert!((trace.points[at].dissipated_j - 0.28).abs() < 1e-10);
        assert!(
            trace.points[at..trace.points.len() - 1]
                .iter()
                .all(|p| p.watts == Some(0.))
        );
        fmu.capabilities.can_handle_variable_step = false;
        let planned = trace.connect(s.project(), "body", &fmu, &bind_body());
        if interval_ms == 100 {
            let why = planned.unwrap_err();
            assert!(why.contains("350 ms") && why.contains("400 ms"));
            original = Some((trace.clone(), at));
        } else {
            assert_eq!(planned.unwrap().schedule_ms, times);
        }
        fmu.capabilities.can_handle_variable_step = true;
        let mut worker = deterministic(
            &trace,
            &fmu,
            &s,
            scratch.path(),
            &format!("switched{interval_ms}"),
            None,
        );
        let result = trace.compare(&mut worker, || false).unwrap();
        assert!((result.points.last().unwrap().external_k.unwrap() - 300.028).abs() < 1e-9);
    }
    let (trace, i) = original.unwrap();
    let mut missing = trace.clone();
    missing.points.remove(i);
    assert!(missing.audit().is_err());
    let mut wrong = trace;
    wrong.points[i].watts = Some(0.8);
    assert!(wrong.audit().is_err());
}

#[test]
fn direct_or_unknown_return_paths_stop_before_solving_a_reviewed_joint_group() {
    use lince_ailuros_project::fmi::{
        Feedthrough,
        thermal::feedback::{Reviewed, inspect},
    };
    let scratch = tempfile::tempdir().unwrap();
    let (s, _) = Session::new_project_in(scratch.path(), "Feedback", Seed::Sheet).unwrap();
    let xml = description(false, false);
    let archive = pack(&[
        ("modelDescription.xml", xml.as_bytes()),
        (
            "sources/buildDescription.xml",
            include_bytes!("../../../worker/tests/fmu/buildDescription.xml"),
        ),
        (
            "sources/insulated_body.c",
            include_bytes!("../../../worker/tests/fmu/insulated_body.c"),
        ),
    ]);
    let fmu = read_fmu(&archive, ReadLimits::DEFAULT).unwrap();
    let map = bind_body();
    let mut series = vec![];
    for switch_off_ms in [None, Some(350)] {
        for interval_ms in [100, 50, 25] {
            let t = Settings {
                interval_ms,
                switch_off_ms,
                origin_ns: 391,
                ..Settings::default()
            }
            .reference(&s)
            .unwrap();
            let mut d = deterministic(
                &t,
                &fmu,
                &s,
                scratch.path(),
                &format!("case-{}", series.len()),
                None,
            );
            series.push(t.compare(&mut d, || false).unwrap());
        }
    }
    let all = series.iter().collect::<Vec<_>>();
    let alpha = 0.0039;
    for dependency in [
        Feedthrough::Unknown,
        Feedthrough::Declared(vec![map.power.clone()]),
    ] {
        let mut model = fmu.clone();
        model
            .dependencies
            .insert(map.temperature.clone(), dependency);
        assert!(
            inspect(&model, &map)
                .unwrap_err()
                .contains("algebraic loop")
        );
        assert!(Reviewed::new(&model, &map, &all, alpha).is_err());
    }
    assert!(Reviewed::new(&fmu, &map, &all[..3], alpha).is_err());
    let review = Reviewed::new(&fmu, &map, &all, alpha).unwrap();
    let mut solution = review.solve().unwrap();
    assert!(solution.held[1].watts > 0.8);
    assert!(solution.held.last().unwrap().kelvin > 300.08);
    assert!(solution.held.last().unwrap().rail_v < 4.6);
    let edge = &solution.switched[14];
    assert_eq!(edge.at_ns, 350 * MS + 391);
    assert!(edge.stored_j > 0.28);
    assert!(edge.watts.abs() < 1e-10);
    assert!((edge.kelvin - solution.switched.last().unwrap().kelvin).abs() < 1e-9);
    solution.held[1].ohms = solution.held[0].ohms;
    assert!(Reviewed::audit(&all, alpha, &solution).is_err());
    series[0].points[3].external_k = Some(380.);
    assert!(Reviewed::new(&fmu, &map, &series.iter().collect::<Vec<_>>(), alpha).is_err());
}

/// A local execution grant permits a thermal experiment, never adoption
/// of an unreviewed model. Verify the two exports with a fresh reader.
#[test]
fn an_external_fmu_exports_for_review_and_only_the_reviewed_revision_is_adopted() {
    use lince_ailuros_package::Inventory;
    use lince_ailuros_project::{
        dependencies::{Change, Decision},
        fmi::{Redistribute, package},
        session::{Edit, sha256_hex},
    };
    const INVENTORY: &str = "requirements/dependencies.json";
    let output = tempfile::tempdir().unwrap();
    let (mut s, _) = Session::new_project("Housing", Seed::Sheet).unwrap();
    let xml = description(false, false).replacen(
        "<fmiModelDescription ", "<fmiModelDescription license=\"MIT\" ", 1,
    );
    let bytes = pack(&[("modelDescription.xml", xml.as_bytes())]);
    let fmu = read_fmu(&bytes, ReadLimits::DEFAULT).unwrap();
    let hash = sha256_hex(&bytes);
    let id = package::id(&hash);
    let connect = package::register(&s, &fmu, "housing").unwrap().unwrap();
    let proposal = s.preview(&connect).unwrap();
    s.apply(proposal).unwrap();
    package::check_run(&s, &fmu, "housing").unwrap();
    assert!(package::keep(&s, &fmu, &bytes).is_err());
    let pending = output.path().join("Pending.ailuros");
    let result = s.save_revision(&pending, Expectation::absent()).unwrap();
    let SaveOutcome::Blocked { receipt: Some(first), blocked } = result else {
        panic!("a pending decision needs a written receipt and an adoption refusal");
    };
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].operation, "repeat FMI comparison housing");
    assert_eq!(blocked[0].item, id);
    assert_eq!(blocked[0].terms, "MIT");
    assert!(blocked[0].reason.contains("no decision"));
    assert_eq!(first.sha256, sha256_hex(&std::fs::read(&pending).unwrap()));
    assert_eq!(s.exported().unwrap().0, first.revision);
    assert!(s.base().is_none() && s.unsaved().is_empty());
    let open = |path: &std::path::Path| {
        Session::open(&mut Archive::open_path(path).unwrap(), Limits::DEFAULT).unwrap().0
    };
    let mut approved = open(&pending);
    assert!(approved.review().decision(&id).is_none());
    assert!(approved.verified_review().releasable(approved.base().unwrap()).is_err());
    assert!(approved.bytes_of(&package::path(&hash)).is_none());

    // The reviewer has the fixture's source, keeps the archive external
    // and records that decision against the exact inspected digest.
    let inventory = Inventory::from_json(approved.bytes_of(INVENTORY).unwrap()).unwrap();
    let mut item = inventory.items.into_iter().find(|item| item.id == id).unwrap();
    assert!(!item.included);
    assert_eq!(item.sha256.as_deref(), Some(hash.as_str()));
    item.source = "in-tree insulated-body test fixture".into();
    item.redistribution = Redistribute::NotBundled.id().into();
    for change in [
        Change::Add(Box::new(item)),
        Change::Record(Box::new(Decision::accept(&id, "Fixture reviewer"))),
    ] {
        let proposal = approved.preview(&Edit::Dependency(change)).unwrap();
        approved.apply(proposal).unwrap();
    }
    let reviewed = output.path().join("Reviewed.ailuros");
    let saved = approved.save_revision(&reviewed, Expectation::absent()).unwrap();
    let SaveOutcome::Saved { receipt, revision } = saved else {
        panic!("the explicit decision must allow adoption of the reviewed revision");
    };
    assert_ne!(revision.0, first.revision);
    assert_eq!(approved.base(), Some(&revision));
    assert_eq!(receipt.sha256, sha256_hex(&std::fs::read(&reviewed).unwrap()));
    let recipient = open(&reviewed);
    assert_eq!(recipient.base(), Some(&revision));
    assert_eq!(recipient.review().recorded_at(&id), Some(hash.as_str()));
    recipient.verified_review().releasable(&revision).unwrap();
    assert!(recipient.bytes_of(&package::path(&hash)).is_none());
    assert!(open(&pending).review().decision(&id).is_none());
}

#[test]
fn local_fmu_is_pinned_externally_then_kept_whole_and_withheld_from_a_recipient() {
    use lince_ailuros_package::Inventory;
    use lince_ailuros_project::{
        dependencies::{Change, Decision},
        fmi::package,
        session::Edit,
    };
    const INVENTORY: &str = "requirements/dependencies.json";
    let scratch = tempfile::tempdir().unwrap();
    let (mut s, _) = Session::new_project_in(scratch.path(), "Housing", Seed::Sheet).unwrap();
    let xml = description(false, false);
    let bytes = pack(&[
        ("modelDescription.xml", xml.as_bytes()),
        ("resources/table", b"thermal calibration"),
    ]);
    let model = read_fmu(&bytes, ReadLimits::DEFAULT).unwrap();
    let hash = model.provenance.sha256.as_deref().unwrap();
    let item = package::id(hash);
    let member = package::path(hash);
    let connect = package::register(&s, &model, "bench").unwrap().unwrap();
    let add = s.preview(&connect).unwrap();
    s.apply(add).unwrap();
    assert!(package::register(&s, &model, "bench").unwrap().is_none());
    let inventory = Inventory::from_json(s.bytes_of(INVENTORY).unwrap()).unwrap();
    let entry = inventory.items.iter().find(|i| i.id == item).unwrap();
    assert_eq!(entry.sha256.as_deref(), Some(hash));
    assert!(!entry.included);
    assert!(s.bytes_of(&member).is_none());
    assert!(package::keep(&s, &model, &bytes).is_err());
    assert!(
        s.preview(&Edit::Source {
            path: member.clone(),
            bytes: bytes.clone()
        })
        .is_err()
    );
    let mut refusal = Decision::accept(&item, "Reviewer");
    refusal.accepted = false;
    let deny = s
        .preview(&Edit::Dependency(Change::Record(Box::new(refusal))))
        .unwrap();
    s.apply(deny).unwrap();
    assert!(package::check_run(&s, &model, "bench").is_err());
    let accept = s
        .preview(&Edit::Dependency(Change::Record(Box::new(
            Decision::accept(&item, "Reviewer"),
        ))))
        .unwrap();
    s.apply(accept).unwrap();
    package::check_run(&s, &model, "bench").unwrap();
    let changed = pack(&[
        ("modelDescription.xml", xml.as_bytes()),
        ("resources/table", b"changed"),
    ]);
    let other = read_fmu(&changed, ReadLimits::DEFAULT).unwrap();
    assert!(package::keep(&s, &model, &changed).is_err());
    assert!(package::keep(&s, &other, &changed).is_err());
    let keep = s
        .preview(&package::keep(&s, &model, &bytes).unwrap())
        .unwrap();
    s.apply(keep).unwrap();
    assert_eq!(package::kept(&s, hash).unwrap(), bytes.as_slice());
    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("Housing.ailuros");
    // Incorporation into a draft cannot resolve the missing license.
    assert!(!s.verified_review().approved(&item, lince_ailuros_project::dependencies::Purpose::Project));
    assert!(matches!(
        s.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Blocked { receipt: Some(_), .. })
    ));
    let mut zip = Archive::from_bytes(std::fs::read(path).unwrap()).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let (s, _) = Session::open_in(elsewhere.path(), &mut zip, Limits::DEFAULT).unwrap();
    let copy = s.recipient_copy();
    assert!(!copy.members.contains_key(&member));
    assert!(copy.withheld.contains(&(member.clone(), item.clone())));
    let inv = Inventory::from_json(&copy.members[INVENTORY].bytes).unwrap();
    assert!(inv.items.iter().any(|i| i.id == item && !i.included));
    assert_eq!(package::kept(&s, hash).unwrap(), bytes.as_slice());
    let own = Inventory::from_json(s.bytes_of(INVENTORY).unwrap()).unwrap();
    assert!(own.items.iter().any(|i| i.id == item && i.included));
}
