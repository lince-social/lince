//! End-to-end fixtures for the two Karma dispatch paths. The host is a
//! deterministic inference boundary, all queueing and Record writes are real.

mod support;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use chrono::Utc;
use engine::{
    Engine, EngineError,
    actions::Action,
    karma_geist::{Host, Invocation, Producer, Reply},
};
use nucleus::{
    DecimalValue,
    karma::{
        Cadence, CandidateRoute, Consequence, GeistBinding, GeistOperation, GeistSignal,
        InputBinding, InputSource, LiteralValue, LocalId, NodeAst, NodeOperation, OutputRef,
        PortContract, ProgramAst, ProgramSchema, ReferenceKind, ResolvedReference, Sensitivity,
        Slug, TriggerSource, TypedUid, ValueType,
    },
};
use store::karma::programs::{ActivateProgramInput, CreateProgramInput, ProgramMutationCommit};

#[derive(Default)]
struct Forecast {
    seen: Mutex<Vec<Invocation>>,
}

#[async_trait::async_trait]
impl Host for Forecast {
    async fn invoke(&self, engine: &Engine, request: &Invocation) -> Result<Reply, EngineError> {
        engine.revalidate_karma_geist(request).await?;
        self.seen.lock().unwrap().push(request.clone());
        Ok(Reply {
            receipt: format!("karma:{}", request.id),
            value: Some(DecimalValue::from_integer(7)),
            confidence_ppm: Some(950_000),
        })
    }
}

fn binding(signal: Option<String>) -> GeistBinding {
    GeistBinding {
        inputs: Default::default(), epoch: None,
        uid: "inventory.predict".into(),
        revision: 7,
        operation: GeistOperation::Decide,
        budget_ms: 60_000,
        review: signal.is_none(),
        signal: signal.map(|uid| GeistSignal {
            uid,
            unit: None,
            minimum_confidence_ppm: 900_000,
            ttl_ms: 120_000,
        }),
    }
}

async fn setup(engine: &Engine, target: &str) -> (String, String) {
    let stock = support::plain(engine, "stock", 0.0).await;
    let signal = engine
        .act(
            Action::CreateSignal {
                slug: "forecast".into(),
                head: "Forecast".into(),
                source_kind: "geist".into(),
                schedule: String::new(),
                source: serde_json::to_string(&Producer {
                    arguments:Default::default(),
                    uid: "inventory.predict".into(),
                    revision: 7,
                    budget_ms: 60_000,
                    ttl_ms: 120_000,
                    unit: None,
                    minimum_confidence_ppm: 900_000,
                })
                .unwrap(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    support::declare_rule(
        engine,
        target,
        Cadence::every_days(1),
        &Utc::now().to_rfc3339(),
        Some("@stock"),
        Some(">=2"),
        Some("value"),
        vec![Consequence::InvokeGeist {
            binding: binding(Some(signal.clone())),
        }],
    )
    .await;
    (stock, signal)
}

#[tokio::test]
async fn threshold_crossing_publishes_one_dated_sample_and_wakes_a_second_rule() {
    let engine = support::karma::engine().await;
    let host = Arc::new(Forecast::default());
    let target = support::plain(&engine, "target", 0.0).await;
    let (stock, signal) = setup(&engine, &target).await;
    support::declare_rule(
        &engine,
        &target,
        Cadence::every_days(1),
        &Utc::now().to_rfc3339(),
        Some("signal(@forecast)"),
        Some(">=7"),
        Some("value"),
        vec![Consequence::SetQuantity { value: None }],
    )
    .await;
    engine.append_user(&stock, 1.0).await.unwrap();
    assert!(engine.run_due_effects().await.unwrap().is_empty());
    engine.append_user(&stock, 1.0).await.unwrap();
    // The worker must retain an intent even if Cell startup is incomplete.
    assert!(engine.run_due_effects().await.unwrap().is_empty());
    engine.set_karma_geist_host(host.clone());
    let effects = engine.run_due_effects().await.unwrap();
    assert_eq!(effects.len(), 1);
    assert!(effects[0].ok, "{}", effects[0].result);
    assert!(engine.run_due_effects().await.unwrap().is_empty());
    let amount = store::facts::level(&engine.store.pool, &target)
        .await
        .unwrap();
    assert_eq!(amount, DecimalValue::from_integer(7));
    let now = Utc::now().timestamp_millis();
    let sample = store::karma::events::signal(&engine.store.pool, &signal, None, now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sample.0, amount);
    assert!(
        store::karma::events::signal(&engine.store.pool, &signal, None, now + 120_000)
            .await
            .unwrap()
            .is_none()
    );
    let calls = host.seen.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, target);
    assert_eq!(
        calls[0].inputs["result"],
        LiteralValue::Decimal {
            value: DecimalValue::from_integer(2)
        }
    );
}

#[tokio::test]
async fn disabled_device_rejects_a_delivery_queued_while_enabled() {
    let engine = support::karma::engine().await;
    let host = Arc::new(Forecast::default());
    let target = support::plain(&engine, "target", 0.0).await;
    let (stock, signal) = setup(&engine, &target).await;
    engine.append_user(&stock, 2.0).await.unwrap();
    engine
        .act(
            Action::SetCellConfig {
                namespace: "lince.karma-runtime".into(),
                fds: serde_json::json!({"running": false}),
            },
            None,
        )
        .await
        .unwrap();
    engine.set_karma_geist_host(host.clone());
    let effects = engine.run_due_effects().await.unwrap();
    assert_eq!(effects.len(), 1);
    assert!(!effects[0].ok);
    assert!(host.seen.lock().unwrap().is_empty());
    assert!(
        store::karma::events::signal(&engine.store.pool, &signal, None, i64::MAX)
            .await
            .unwrap()
            .is_none()
    );
}

fn reference(kind: ReferenceKind, uid: &str) -> ResolvedReference {
    ResolvedReference {
        target: TypedUid::new(kind, uid).unwrap(),
        display_slug: None,
    }
}

fn id(text: &str) -> LocalId {
    LocalId::new(text).unwrap()
}

fn port(value_type: ValueType) -> PortContract {
    PortContract {
        value_type,
        sensitivity: Sensitivity::Private,
        freshness: None,
    }
}

fn program(slug: &str, source: TriggerSource, inputs: Vec<(&str, InputSource)>) -> ProgramAst {
    let template = Slug::new("forecast.act").unwrap();
    let route = CandidateRoute::Act;
    let output = |name: &str| OutputRef {
        node: id(name),
        port: id("out"),
    };
    let mut nodes = BTreeMap::from([(
        id("when"),
        NodeAst {
            inputs: Default::default(),
            outputs: [(id("out"), port(ValueType::Bool))].into(),
            operation: NodeOperation::Trigger {
                source,
                output: id("out"),
            },
        },
    )]);
    let mut bindings = BTreeMap::from([(
        id("guard"),
        InputBinding {
            source: output("when"),
            expected_type: ValueType::Bool,
        },
    )]);
    let mut fields = BTreeMap::new();
    let mut types = BTreeMap::new();
    for (name, source) in inputs {
        let ty = ValueType::Decimal { scale: 0 };
        nodes.insert(
            id(name),
            NodeAst {
                inputs: Default::default(),
                outputs: [(id("out"), port(ty.clone()))].into(),
                operation: NodeOperation::Input {
                    source,
                    output: id("out"),
                },
            },
        );
        bindings.insert(
            id(name),
            InputBinding {
                source: output(name),
                expected_type: ty.clone(),
            },
        );
        fields.insert(id(name), id(name));
        types.insert(id(name), ty);
    }
    nodes.insert(
        id("route"),
        NodeAst {
            inputs: bindings,
            outputs: [(
                id("out"),
                port(ValueType::Datum {
                    value: Box::new(ValueType::Candidate {
                        route,
                        template: template.clone(),
                        fields: types,
                    }),
                }),
            )]
            .into(),
            operation: NodeOperation::RouteCandidate {
                condition: id("guard"),
                output: id("out"),
                route,
                template,
                fields,
            },
        },
    );
    ProgramAst {
        schema: ProgramSchema::V1,
        slug: Slug::new(slug).unwrap(),
        purpose: "Exercise a pinned forecast on a frozen event".into(),
        tags: Default::default(),
        parameters: Default::default(),
        nodes,
        outputs: [(id("result"), output("route"))].into(),
        required_capabilities: Default::default(),
    }
}

async fn activate(engine: &Engine, ast: ProgramAst, target: &str) -> String {
    let result = engine
        .create_karma_program(
            CreateProgramInput {
                request_id: nucleus::new_uid("req"),
                program: ast,
                owner_person_uid: None,
                actor_person_uid: None,
            },
            Utc::now(),
        )
        .await
        .unwrap();
    let ProgramMutationCommit::Committed { handle, .. } = result else {
        panic!("missing Program")
    };
    let uid = handle.record_uid;
    engine
        .activate_karma_program(
            ActivateProgramInput {
                request_id: nucleus::new_uid("req"),
                program_uid: uid.clone(),
                expected_handle_revision: handle.handle_revision,
                revision_hash: handle.head_revision_hash,
                actor_person_uid: None,
            },
            Utc::now(),
        )
        .await
        .unwrap();
    engine
        .bind_karma_geist(None, &uid, "forecast.act", target, Some(binding(None)))
        .await
        .unwrap();
    uid
}

async fn drain(engine: &Engine) {
    for _ in 0..16 {
        engine.advance_karma_time(Utc::now()).await.unwrap();
        if !store::karma::runs::has_pending_occurrences(&engine.store.pool)
            .await
            .unwrap()
        {
            return;
        }
    }
    panic!("typed occurrence queue failed to drain");
}

#[tokio::test]
async fn manual_retry_is_deduplicated_and_revocation_invalidates_queued_work() {
    let engine = support::karma::engine().await;
    let host = Arc::new(Forecast::default());
    engine.set_karma_geist_host(host.clone());
    let target = support::plain(&engine, "target", 0.0).await;
    let uid = activate(
        &engine,
        program("manual.forecast", TriggerSource::Manual, vec![]),
        &target,
    )
    .await;
    let hash = engine
        .trigger_karma_program(None, &uid, "once")
        .await
        .unwrap();
    assert_eq!(
        engine
            .trigger_karma_program(None, &uid, "once")
            .await
            .unwrap(),
        hash
    );
    drain(&engine).await;
    assert!(engine.run_due_effects().await.unwrap()[0].ok);
    assert_eq!(host.seen.lock().unwrap().len(), 1);
    let ticket = format!("karma:{}", host.seen.lock().unwrap()[0].id);
    engine
        .revalidate_karma_geist_review(None, "inventory.predict", 7, &ticket)
        .await
        .unwrap();
    assert!(
        engine
            .revalidate_karma_geist_review(None, "inventory.predict", 8, &ticket)
            .await
            .is_err()
    );
    engine
        .trigger_karma_program(None, &uid, "twice")
        .await
        .unwrap();
    drain(&engine).await;
    engine
        .bind_karma_geist(None, &uid, "forecast.act", &target, None)
        .await
        .unwrap();
    assert!(
        engine
            .revalidate_karma_geist_review(None, "inventory.predict", 7, &ticket)
            .await
            .is_err()
    );
    let effects = engine.run_due_effects().await.unwrap();
    assert_eq!(effects.len(), 1);
    assert!(!effects[0].ok);
    assert_eq!(host.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn changing_the_source_before_dispatch_supersedes_the_old_result() {
    let engine = support::karma::engine().await;
    let host = Arc::new(Forecast::default());
    engine.set_karma_geist_host(host.clone());
    let target = support::plain(&engine, "target", 0.0).await;
    let (stock, _) = setup(&engine, &target).await;
    engine.append_user(&stock, 2.0).await.unwrap();
    engine.append_user(&stock, -1.0).await.unwrap();
    let effects = engine.run_due_effects().await.unwrap();
    assert_eq!(effects.len(), 1);
    assert!(!effects[0].ok);
    assert!(host.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn program_freezes_triggering_signal_and_captured_fact_before_effect_dispatch() {
    let engine = support::karma::engine().await;
    let host = Arc::new(Forecast::default());
    engine.set_karma_geist_host(host.clone());
    let target = support::plain(&engine, "target", 0.0).await;
    let (stock, signal) = setup(&engine, &target).await;
    let fact = engine.append_user(&stock, 1.0).await.unwrap().remove(0);
    let signal = reference(ReferenceKind::Signal, &signal);
    let ast = program(
        "signal.actor",
        TriggerSource::Signal {
            signal: signal.clone(),
        },
        vec![
            ("prediction", InputSource::Signal { signal }),
            (
                "sample",
                InputSource::CapturedFact {
                    fact: reference(ReferenceKind::Fact, &fact.uid),
                },
            ),
        ],
    );
    let uid = activate(&engine, ast, &target).await;
    engine.append_user(&stock, 1.0).await.unwrap();
    assert!(engine.run_due_effects().await.unwrap()[0].ok);
    drain(&engine).await;
    assert!(engine.run_due_effects().await.unwrap()[0].ok);
    let calls = host.seen.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].rule, uid);
    assert_eq!(
        calls[1].inputs["sample"],
        LiteralValue::Decimal {
            value: DecimalValue::from_integer(1)
        }
    );
    assert_eq!(
        calls[1].inputs["prediction"],
        LiteralValue::Decimal {
            value: DecimalValue::from_integer(7)
        }
    );
}

#[tokio::test]
async fn committed_fact_decision_and_sync_are_delivered_once_without_a_frequency() {
    let engine = support::karma::engine().await;
    let host = Arc::new(Forecast::default());
    engine.set_karma_geist_host(host.clone());
    let source = support::plain(&engine, "observed", 0.0).await;
    let remote = support::plain(&engine, "remote", 0.0).await;
    let target = support::plain(&engine, "result", 0.0).await;
    let decision = store::misc::create_decision(
        &engine.store.pool,
        &source,
        "question",
        "Plan?",
        &serde_json::json!(["yes", "no"]),
    )
    .await
    .unwrap();
    let watch = activate(
        &engine,
        program(
            "observe.stock",
            TriggerSource::Fact {
                record: Some(reference(ReferenceKind::Record, &source)),
                concept: None,
            },
            vec![],
        ),
        &target,
    )
    .await;
    let answer = activate(
        &engine,
        program(
            "observe.answer",
            TriggerSource::Decision {
                decision: reference(ReferenceKind::Decision, &decision),
            },
            vec![],
        ),
        &target,
    )
    .await;
    let sync = activate(
        &engine,
        program("observe.sync", TriggerSource::Sync, vec![]),
        &target,
    )
    .await;
    engine.append_user(&source, 1.0).await.unwrap();
    store::misc::answer_decision(&engine.store.pool, &decision, "yes")
        .await
        .unwrap();
    let mut change = nucleus::NewFact::quantity(
        remote,
        DecimalValue::from_integer(1),
        nucleus::Cause {
            kind: nucleus::CauseKind::Sync,
            uid: None,
        },
    );
    change.uid = Some(nucleus::new_uid("f"));
    engine.append(change.clone(), Utc::now()).await.unwrap();
    assert!(engine.append(change, Utc::now()).await.unwrap().is_empty());
    drain(&engine).await;
    let results = engine.run_due_effects().await.unwrap();
    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|effect| effect.ok));
    let calls = host.seen.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .map(|call| call.rule.clone())
            .collect::<Vec<_>>(),
        [watch, answer, sync]
    );
}

#[tokio::test]
async fn a_receipt_can_activate_a_second_binding_but_a_cycle_has_a_terminal_outcome() {
    let engine = support::karma::engine().await;
    let host = Arc::new(Forecast::default());
    engine.set_karma_geist_host(host.clone());
    let target = support::plain(&engine, "target", 0.0).await;
    let (stock, _) = setup(&engine, &target).await;
    let receiver = activate(
        &engine,
        program(
            "on.receipt",
            TriggerSource::Receipt {
                receipt: reference(ReferenceKind::Receipt, &target),
            },
            vec![],
        ),
        &target,
    )
    .await;
    engine.append_user(&stock, 2.0).await.unwrap();
    assert!(engine.run_due_effects().await.unwrap()[0].ok);
    drain(&engine).await;
    assert!(engine.run_due_effects().await.unwrap()[0].ok);
    drain(&engine).await;
    assert!(engine.run_due_effects().await.unwrap().is_empty());
    let failures: i64 = store::sqlx::query_scalar(
        "SELECT count(*) FROM effect_queue WHERE kind = 'geist' AND status = 'failed' AND result = 'Karma feedback cycle'"
    ).fetch_one(&engine.store.pool).await.unwrap();
    assert_eq!(failures, 1);
    let calls = host.seen.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].rule, receiver);
    assert_eq!(calls[1].ancestry[0], calls[0].rule);
}

#[tokio::test]
async fn restart_after_receipt_commit_does_not_repeat_model_or_sample() {
    let engine = Arc::new(support::karma::engine().await);
    let host = Arc::new(Forecast::default());
    engine.set_karma_geist_host(host.clone());
    let target = support::plain(&engine, "target", 0.0).await;
    let (stock, signal) = setup(&engine, &target).await;
    engine.append_user(&stock, 2.0).await.unwrap();
    let issued = engine.run_due_effects().await.unwrap().remove(0);
    assert!(issued.ok);
    store::sqlx::query("UPDATE effect_queue SET status = 'running' WHERE uid = ?")
        .bind(&issued.uid)
        .execute(&engine.store.pool)
        .await
        .unwrap();
    let worker = engine.clone().start_effect_worker();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let status: String =
                store::sqlx::query_scalar("SELECT status FROM effect_queue WHERE uid = ?")
                    .bind(&issued.uid)
                    .fetch_one(&engine.store.pool)
                    .await
                    .unwrap();
            if status == "done" {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    worker.abort();
    let samples: i64 = store::sqlx::query_scalar(
        "SELECT count(*) FROM fact WHERE record_uid = ? AND cause_kind = 'signal'",
    )
    .bind(&signal)
    .fetch_one(&engine.store.pool)
    .await
    .unwrap();
    assert_eq!(samples, 1);
    assert_eq!(host.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn fresh_calculation_is_lazy_and_memoized_without_signal_publication() {
    let engine = support::karma::engine().await;
    let host=Arc::new(Forecast::default());
    engine.set_karma_geist_host(host.clone());
    let source=support::plain(&engine,"inventory",0.).await;
    let target=support::plain(&engine,"destination",0.).await;
    let signal=engine.act(Action::CreateSignal {
        slug:"estimate".into(),head:"Estimate".into(),source_kind:"geist".into(),schedule:String::new(),
        source:serde_json::to_string(&Producer{uid:"inventory.predict".into(),revision:7,budget_ms:60_000,
            ttl_ms:120_000,unit:None,minimum_confidence_ppm:900_000,
            arguments:BTreeMap::from([("stock".into(),nucleus::karma::GeistInput::Reading{
                function:"quantity".into(),reference:"inventory".into(),window_seconds:None})])}).unwrap(),
    },None).await.unwrap().created.unwrap();
    support::declare_rule(&engine,&target,Cadence::every_days(1),&Utc::now().to_rfc3339(),
        Some("@inventory * (query_geist(@estimate) + query_geist(@estimate))"),
        Some("!=0"),Some("value"),vec![Consequence::SetQuantity{value:None}]).await;
    let other=support::plain(&engine,"skipped",0.).await;
    support::declare_rule(&engine,&other,Cadence::every_days(1),&Utc::now().to_rfc3339(),
        Some("@inventory < 0 && query_geist(@estimate) > 0"),Some("!=0"),Some("value"),
        vec![Consequence::SetQuantity{value:None}]).await;
    engine.append_user(&source,2.).await.unwrap();
    let effects=engine.run_due_effects().await.unwrap();
    assert_eq!(effects.len(),1,"{effects:?}");
    assert!(effects[0].ok,"{}",effects[0].result);
    assert!(engine.run_due_effects().await.unwrap().is_empty());
    assert_eq!(host.seen.lock().unwrap().len(),1);
    assert_eq!(host.seen.lock().unwrap()[0].inputs["stock"],
        LiteralValue::Decimal{value:DecimalValue::from_integer(2)});
    assert_eq!(store::facts::level(&engine.store.pool,&target).await.unwrap(),DecimalValue::from_integer(28));
    assert_eq!(store::facts::level(&engine.store.pool,&other).await.unwrap(),DecimalValue::from_integer(0));
    assert!(store::karma::events::signal(&engine.store.pool,&signal,None,Utc::now().timestamp_millis())
        .await.unwrap().is_none());
}


#[tokio::test]
async fn startup_owner_boundary_and_job_events_freeze_one_matching_generation() {
    use nucleus::karma::occurrence::EventKind;
    let engine=support::karma::engine().await;
    let host=Arc::new(Forecast::default());
    engine.set_karma_geist_host(host.clone());
    let target=support::plain(&engine,"goal",0.).await;
    for (label,kind,trigger) in [
        ("owner", EventKind::Owner,TriggerSource::Owner{channel:id("sample")}),
        ("timer", EventKind::Boundary,TriggerSource::Boundary{channel:id("sample")}),
        ("job", EventKind::Job,TriggerSource::Job{channel:id("sample")}),
    ] {
        activate(&engine,program(&format!("test.{label}"),trigger,vec![]),&target).await;
        let at=Utc::now();
        assert!(!store::karma::events::host_event(&engine.store.pool,Some("other"),kind,"sample",label,at)
            .await.unwrap());
        assert!(store::karma::events::host_event(&engine.store.pool,None,kind,"sample",label,at)
            .await.unwrap());
        drain(&engine).await;
        assert!(!store::karma::events::host_event(&engine.store.pool,None,kind,"sample",label,Utc::now())
            .await.unwrap());
        let effects=engine.run_due_effects().await.unwrap();
        assert_eq!(effects.len(),1,"{effects:?}");
        assert!(effects[0].ok,"{}",effects[0].result);
    }
    activate(&engine,program("test.startup",TriggerSource::Startup,vec![]),&target).await;
    engine.fire_karma_startup("boot_1",Utc::now()).await.unwrap();
    engine.fire_karma_startup("boot_1",Utc::now()).await.unwrap();
    drain(&engine).await;
    assert_eq!(engine.run_due_effects().await.unwrap().len(),1);
    assert_eq!(host.seen.lock().unwrap().len(),4);
}

