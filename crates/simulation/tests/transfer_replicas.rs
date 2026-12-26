mod runtime;

use nucleus::simulation::{
    CheckDefinition, Comparison, Predicate, Quantity, QuantityBasis, ReplayStatus, Verdict,
};
use simulation::scenario::{Cell, Event, Input};

#[test]
fn sibling_cells_receive_loan_terms_and_private_effects_after_offline_recovery() {
    runtime::run(|| async {
        for replicated in [false, true] {
            for corrected in [false, true] {
                let mut scenario =
                    simulation::fixtures::transfer::temporary_loan(replicated, false);
                if corrected {
                    for check in &mut scenario.checks {
                        if check.id.ends_with("-stored") {
                            if let Predicate::Quantity { expected, .. } = &mut check.predicate {
                                expected.value =
                                    nucleus::DecimalValue::parse_inferred("-0.4").unwrap();
                            }
                        }
                        if check.id.ends_with("-during-loan") {
                            check.options.window.until_ms = Some(scenario.start_ms + 4_499);
                        }
                    }
                    for index in 0..2 {
                        let id = format!("correct-once-{index}");
                        scenario.inputs.push(Input {
                            id: id.clone(),
                            cell: "b".into(),
                            at_ms: scenario.start_ms + 4_500 + index,
                            event: Event::Action {
                                invocation: simulation::scenario::Invocation {
                                    id,
                                    actor: None,
                                    action:
                                        engine::actions::Action::CompensateTransferApplication {
                                            application: "$receive-apples".into(),
                                            person: "$beto".into(),
                                            request_id: "correct-group".into(),
                                        },
                                },
                            },
                        });
                    }
                }
                scenario.name = "loan-sibling-recovery".into();
                for (cell, host) in [("c", "a"), ("d", "b")] {
                    scenario.cells.push(Cell {
                        name: cell.into(),
                        seed: Vec::new(),
                        database: None,
                        lingua: Vec::new(),
                    });
                    scenario.inputs.insert(
                        0,
                        Input {
                            id: format!("enrol-{cell}"),
                            cell: cell.into(),
                            at_ms: scenario.start_ms,
                            event: Event::Enrol { peer: host.into() },
                        },
                    );
                    for (index, at) in [4_000, 5_000, 6_000].into_iter().enumerate() {
                        scenario.inputs.push(Input {
                            id: format!("recover-{cell}-{index}"),
                            cell: host.into(),
                            at_ms: scenario.start_ms + at,
                            event: Event::Sync {
                                peer: cell.into(),
                                delay_ms: 1,
                                copies: 2,
                                duplicate_spacing_ms: 2,
                                drop: index == 0,
                            },
                        });
                    }
                    scenario.inputs.push(Input {
                        id: format!("restart-{cell}"),
                        cell: cell.into(),
                        at_ms: scenario.start_ms + 7_000,
                        event: Event::Restart {},
                    });
                }
                for record in ["stock-b", "transport"] {
                    scenario.checks.push(CheckDefinition {
                        id: format!("replica-{record}-expiry"),
                        predicate: Predicate::Quantity {
                            cell: "d".into(),
                            record: format!("${record}"),
                            comparison: Comparison::Equal,
                            expected: Quantity {
                                value: store::exact::integer(-1),
                                unit: None,
                            },
                        },
                        options: nucleus::simulation::CheckOptions {
                            quantity: QuantityBasis::Available,
                            ..Default::default()
                        },
                    });
                }
                scenario.inputs.sort_by_key(|input| input.at_ms);
                let directory = tempfile::tempdir().unwrap();
                let path = directory.path().join("run");
                let mut session = simulation::artifacts::Session::open(
                    scenario,
                    &path,
                    std::path::Path::new("."),
                )
                .await
                .unwrap();
                while match session.step().await {
                    Ok(more) => more,
                    Err(error) => panic!("{error} at {}", directory.keep().display()),
                } {}
                let transfer = session.world.resolve_reference("$routes");
                let canonical =
                    store::transfers::get(&session.world.nodes["a"].engine().store.pool, &transfer)
                        .await
                        .unwrap();
                let replica =
                    store::transfers::get(&session.world.nodes["c"].engine().store.pool, &transfer)
                        .await
                        .unwrap();
                assert!(canonical.is_some());
                assert!(
                    replica.is_some(),
                    "same-Organ sync must include Transfer metadata at {}",
                    directory.keep().display()
                );
                let source = &session.world.nodes["b"].engine().store.pool;
                let target = &session.world.nodes["d"].engine().store.pool;
                async fn count(pool: &store::sqlx::SqlitePool) -> i64 {
                    store::sqlx::query_scalar("SELECT COUNT(*) FROM transfer_private_effect")
                        .fetch_one(pool)
                        .await
                        .unwrap()
                }
                assert!(count(source).await > 0);
                assert_eq!(count(source).await, count(target).await);
                for record in ["$stock-b", "$transport"] {
                    let record = session.world.resolve_reference(record);
                    let expected = if corrected {
                        nucleus::DecimalValue::parse_inferred("-0.4").unwrap()
                    } else {
                        store::exact::zero()
                    };
                    assert_eq!(
                        store::records::quantity(target, &record)
                            .await
                            .unwrap()
                            .unwrap()
                            .exact_numeric_cmp(expected),
                        std::cmp::Ordering::Equal
                    );
                }
                if corrected {
                    let corrections: i64 = store::sqlx::query_scalar("SELECT COUNT(*) FROM fact_origin WHERE json_extract(payload,'$.cause.kind') = 'compensation'").fetch_one(target).await.unwrap();
                    assert_eq!(corrections, 2);
                    let repeated: i64 = store::sqlx::query_scalar(
                        "SELECT COUNT(*) FROM transfer_private_application_correction",
                    )
                    .fetch_one(target)
                    .await
                    .unwrap();
                    assert_eq!(repeated, 1);
                }
                let result = session.finish().await.unwrap();
                assert_eq!(
                    result.result.verdict,
                    Verdict::Passed,
                    "{:?} {:?}",
                    result.result,
                    result.findings
                );
                assert!(matches!(
                    simulation::artifacts::replay(&path, &directory.path().join("replay"))
                        .await
                        .unwrap(),
                    ReplayStatus::Verified { .. }
                ));
            }
        }
    });
}

#[test]
fn only_the_transfer_executor_sends_a_shared_pending_envelope() {
    runtime::run(shared_pending_envelope);
}

async fn shared_pending_envelope() {
    use nucleus::simulation::Observation;
    let mut scenario = simulation::fixtures::transfer::sale();
    scenario.checks.clear();
    scenario.cells.push(Cell {
        name: "laptop".into(),
        seed: Vec::new(),
        database: None,
        lingua: Vec::new(),
    });
    scenario
        .inputs
        .retain(|i| i.id != "restart" && i.id != "send");
    scenario.inputs.insert(
        0,
        Input {
            id: "enrol".into(),
            cell: "laptop".into(),
            at_ms: scenario.start_ms,
            event: Event::Enrol { peer: "a".into() },
        },
    );
    scenario.inputs.push(Input {
        id: "replicate".into(),
        cell: "a".into(),
        at_ms: scenario.start_ms + 700,
        event: Event::Sync {
            peer: "laptop".into(),
            delay_ms: 1,
            copies: 1,
            duplicate_spacing_ms: 0,
            drop: false,
        },
    });
    let send_at = scenario.start_ms + 800;
    for name in ["laptop", "a"] {
        scenario.inputs.push(Input {
            id: format!("send-{name}"),
            cell: name.into(),
            at_ms: send_at,
            event: Event::TransferDelivery {
                peer: "b".into(),
                delay_ms: 1,
                copies: 1,
                duplicate_spacing_ms: 0,
                drop: false,
            },
        });
    }

    let directory = tempfile::tempdir().unwrap();
    let mut world = simulation::world::World::open(scenario, directory.path())
        .await
        .unwrap();
    while world.next_ms().is_some_and(|time| time < send_at) {
        assert!(Box::pin(world.step()).await.unwrap());
    }
    let sender = &world.nodes["a"];
    let laptop = &world.nodes["laptop"];
    let source = &sender.engine().store.pool;
    let other = &laptop.engine().store.pool;
    let now = sender.execution.now();
    let pending = store::transfer_delivery::outbox_due(source, now, 32)
        .await
        .unwrap();
    let [row] = pending.as_slice() else {
        panic!("one pending sale")
    };
    let policy = store::transfer_delivery::policy(source, &row.delivery_uid)
        .await
        .unwrap()
        .unwrap();
    store::sqlx::query(
        "INSERT INTO transfer_delivery_policy (uid, transfer_uid, origin_organ_uid, recipient_person_uid,
         recipient_organ_uid, mode, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(uid) DO NOTHING"
    )
    .bind(&policy.uid).bind(&policy.transfer_uid).bind(&policy.origin_organ_uid)
    .bind(&policy.recipient_person_uid).bind(&policy.recipient_organ_uid).bind(policy.mode.as_str())
    .bind(&policy.created_at).bind(&policy.updated_at).execute(other).await.unwrap();
    let envelope = serde_json::from_str(&row.payload).unwrap();
    store::transfer_delivery::enqueue(other, &row.delivery_uid, &envelope, now)
        .await
        .unwrap();
    let executor = store::cells::local(source).await.unwrap().unwrap().uid;
    for pool in [source, other] {
        let queued = store::transfer_delivery::outbox_due(pool, now, 32)
            .await
            .unwrap();
        assert_eq!(queued[0].envelope_uid, row.envelope_uid);
        store::executor::designate(pool, &policy.transfer_uid, Some(&executor))
            .await
            .unwrap();
    }
    assert!(
        cell::transfer::prepare_envelope(laptop.cell.runtime(), row)
            .await
            .unwrap()
            .is_none()
    );
    let trace_start = world.trace.len();
    while Box::pin(world.step()).await.unwrap() {}
    let arrivals: Vec<_> = world.trace[trace_start..]
        .iter()
        .filter_map(|event| match &event.observation {
            Observation::TransferReceived {
                from,
                receipt: false,
                ..
            } if event.cell == "b" => Some(from.as_str()),
            Observation::MessageRefused { .. } => panic!("unexpected refusal: {event:?}"),
            _ => None,
        })
        .collect();
    assert_eq!(arrivals, ["a"]);
    for (cell, expected) in [("a", "sent"), ("laptop", "queued")] {
        let (status, attempts): (String, i64) = store::sqlx::query_as(
            "SELECT status, attempts FROM transfer_delivery_outbox WHERE envelope_uid = ?",
        )
        .bind(&row.envelope_uid)
        .fetch_one(&world.nodes[cell].engine().store.pool)
        .await
        .unwrap();
        assert_eq!(status, expected);
        if cell == "laptop" {
            assert_eq!(attempts, 0);
        }
    }
}
