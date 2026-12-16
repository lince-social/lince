//! Replay the typed schedule lifecycle against an in-memory engine. Use
//! the revision and activation returned by that engine for each next step.
use super::*;
use management::Receipts;
use nucleus::karma::{
    Cadence, CadenceStep, DurationBinding, DurationMs, FrequencyAst, FrequencyCadenceAst,
    FrequencyParameterDefinition, FrequencyParameterValue, LocalId, Slug, TimestampMs,
};
use store::karma::frequencies::{get_activation, get_handle, get_revision, FrequencyHandleRow};

fn interval() -> LocalId {
    LocalId::new("interval").unwrap()
}

fn definition(period: i64) -> FrequencyAst {
    let anchor = TimestampMs::parse_canonical("2030-01-01T00:00:00.000Z").unwrap();
    let mut spec = nucleus::karma::simple_frequency::frequency_from_cadence(
        Slug::new("private-schedule").unwrap(), "Private receipt fixture".to_owned(),
        &Cadence::every(CadenceStep { minutes: 1, ..Default::default() }), anchor,
    ).unwrap();
    spec.parameters.insert(interval(), FrequencyParameterDefinition::Duration {
        default: DurationMs::new(period),
        minimum: DurationMs::new(60_000),
        maximum: DurationMs::new(600_000),
    });
    spec.cadence = FrequencyCadenceAst::Elapsed {
        interval: DurationBinding::Parameter { parameter: interval() }, anchor,
    };
    spec
}

async fn change(
    engine: &Engine,
    receipts: &mut Receipts,
    action: Action,
    prior: Option<&FrequencyHandleRow>,
) -> FrequencyHandleRow {
    let name = json!(action)["action"].as_str().unwrap().to_owned();
    let effect = records::execute(engine, action).await;
    let uid = match prior {
        Some(row) => row.record_uid.as_str(),
        None => effect["created"].as_str().unwrap(),
    };
    let row = get_handle(&engine.store.pool, uid).await.unwrap().unwrap();
    assert_eq!(row.record_uid, uid);
    assert!(row.handle_revision > prior.map_or(0, |r| r.handle_revision), "{name}");
    let receipt = json!({"kind":"operator approved private schedule",
        "digest":nucleus::json::sha256_hex(&(effect, &row)).unwrap(),
        "refusal":"extra action field and repeated approval"});
    assert!(receipts.insert(format!("engine/{name}"), receipt).is_none());
    row
}

async fn check_period(engine: &Engine, handle: &FrequencyHandleRow, expected: i64) {
    let hash = handle.active_activation_hash.as_ref().unwrap();
    let row = get_activation(&engine.store.pool, hash).await.unwrap().unwrap();
    assert_eq!(row.epoch.definition_revision_hash(), &handle.head_revision_hash);
    assert_eq!(row.epoch.effective_parameters()[&interval()], FrequencyParameterValue::Duration {
        value: DurationMs::new(expected),
    });
}

pub(super) async fn exercise(receipts: &mut Receipts) {
    let (engine, _home) = host().await;
    signed_cell::authorize(&engine).await;
    engine.install_karma_runtime_config(
        engine::karma_runtime::KarmaDeadlineDirectorConfig::for_host(
            "private-frequency-coverage".into(),
        ).unwrap(),
    ).unwrap();
    let created = change(&engine, receipts, Action::CreateKarmaFrequency {
        request_id: "private-create".into(), frequency: definition(60_000),
        owner_person_uid: None,
    }, None).await;
    let uid = created.record_uid.clone();
    let revised = change(&engine, receipts, Action::ReviseKarmaFrequency {
        request_id: "private-revise".into(), frequency_uid: uid.clone(),
        expected_handle_revision: created.handle_revision, frequency: definition(120_000),
    }, Some(&created)).await;
    for (row, expected) in [(&created, 60_000), (&revised, 120_000)] {
        let stored = get_revision(&engine.store.pool, &row.head_revision_hash).await.unwrap().unwrap();
        assert_eq!(stored.frequency, definition(expected));
    }
    let saved = change(&engine, receipts, Action::SaveKarmaFrequency {
        request_id: "private-save".into(), frequency_uid: Some(uid.clone()),
        expected_handle_revision: Some(revised.handle_revision), frequency: definition(180_000),
        restart: true,
    }, Some(&revised)).await;
    check_period(&engine, &saved, 180_000).await;
    let changed = change(&engine, receipts, Action::SetKarmaFrequencyParameters {
        request_id: "private-set".into(), frequency_uid: uid.clone(),
        expected_handle_revision: saved.handle_revision,
        expected_active_revision_hash: saved.active_revision_hash.clone().unwrap(),
        parameter_overrides: [(interval(), FrequencyParameterValue::Duration {
            value: DurationMs::new(240_000),
        })].into_iter().collect(),
    }, Some(&saved)).await;
    check_period(&engine, &changed, 240_000).await;
    let reset = change(&engine, receipts, Action::ResetKarmaFrequencyParameters {
        request_id: "private-reset".into(), frequency_uid: uid,
        expected_handle_revision: changed.handle_revision,
        expected_active_revision_hash: changed.active_revision_hash.clone().unwrap(),
    }, Some(&changed)).await;
    check_period(&engine, &reset, 180_000).await;
    assert_ne!(saved.active_activation_hash, reset.active_activation_hash);
}
