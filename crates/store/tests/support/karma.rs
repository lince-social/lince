use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use chrono::{DateTime, TimeZone, Utc};
use nucleus::karma::{
    CandidateRoute, CapabilitySet, DurationBinding, DurationMs, FrequencyAst, FrequencyCadenceAst,
    FrequencyParameterDefinition, FrequencySchema, FrequencyTimerAst, InactiveGapPolicy,
    InputBinding, LocalId, MissedPolicy, NodeAst, NodeOperation, OutputRef, OverloadPolicy,
    PortContract, ProgramAst, ProgramSchema, ProofStatus, ReferenceKind, RephasePolicy,
    ResolvedReference, Sensitivity, Slug, TimestampMs, TriggerSource, TypedUid, ValueType,
    prove_program,
};
use store::Store;
use store::karma::frequencies::{
    ActivateFrequencyInput, CreateFrequencyInput, FrequencyHandleRow, FrequencyMutationCommit,
    activate as activate_frequency, create as create_frequency,
};
use store::karma::programs::{
    ActivateProgramInput, CreateProgramInput, ProgramHandleRow, ProgramMutationCommit,
    activate as activate_program, create as create_program,
};

pub(super) async fn active_frequency(store: &Store, now: DateTime<Utc>) -> FrequencyHandleRow {
    active_frequency_definition(store, frequency(), now).await
}

pub(super) async fn active_frequency_definition(
    store: &Store,
    frequency: FrequencyAst,
    now: DateTime<Utc>,
) -> FrequencyHandleRow {
    let created = committed_frequency(
        create_frequency(
            &store.pool,
            CreateFrequencyInput {
                request_id: "create-run-frequency".to_string(),
                frequency,
                owner_person_uid: None,
                actor_person_uid: None,
            },
            now,
            |_| None,
        )
        .await
        .unwrap(),
    );
    committed_frequency(
        activate_frequency(
            &store.pool,
            ActivateFrequencyInput {
                request_id: "activate-run-frequency".to_string(),
                frequency_uid: created.record_uid,
                expected_handle_revision: 1,
                revision_hash: created.head_revision_hash,
                parameter_overrides: BTreeMap::new(),
                actor_person_uid: None,
            },
            now,
            |_| None,
        )
        .await
        .unwrap(),
    )
}

pub(super) async fn active_program(
    store: &Store,
    slug: &str,
    frequency_uid: &str,
    request_suffix: &str,
    now: DateTime<Utc>,
) -> ProgramHandleRow {
    active_program_definition(store, program(slug, frequency_uid), request_suffix, now).await
}

pub(super) async fn active_program_definition(
    store: &Store,
    program: ProgramAst,
    request_suffix: &str,
    now: DateTime<Utc>,
) -> ProgramHandleRow {
    let created = committed_program(
        create_program(
            &store.pool,
            CreateProgramInput {
                request_id: format!("create-{request_suffix}"),
                program,
                owner_person_uid: None,
                actor_person_uid: None,
            },
            now,
            |_| None,
        )
        .await
        .unwrap(),
    );
    committed_program(
        activate_program(
            &store.pool,
            ActivateProgramInput {
                request_id: format!("activate-{request_suffix}"),
                program_uid: created.record_uid,
                expected_handle_revision: 1,
                revision_hash: created.head_revision_hash,
                actor_person_uid: None,
            },
            now,
            |_| None,
        )
        .await
        .unwrap(),
    )
}

pub(super) fn program(slug: &str, frequency_uid: &str) -> ProgramAst {
    let trigger = id("trigger");
    let event = id("event");
    let program = ProgramAst {
        schema: ProgramSchema::V1,
        slug: Slug::new(slug).unwrap(),
        purpose: "Evaluate a frozen Frequency occurrence without effects".to_string(),
        tags: BTreeSet::new(),
        parameters: BTreeMap::new(),
        nodes: BTreeMap::from([(
            trigger.clone(),
            NodeAst {
                inputs: BTreeMap::new(),
                outputs: BTreeMap::from([(
                    event.clone(),
                    PortContract {
                        value_type: ValueType::Bool,
                        sensitivity: Sensitivity::Private,
                        freshness: None,
                    },
                )]),
                operation: NodeOperation::Trigger {
                    source: TriggerSource::Frequency {
                        frequency: ResolvedReference {
                            target: TypedUid::new(ReferenceKind::Frequency, frequency_uid).unwrap(),
                            display_slug: None,
                        },
                    },
                    output: event.clone(),
                },
            },
        )]),
        outputs: BTreeMap::from([(
            event.clone(),
            OutputRef {
                node: trigger,
                port: event,
            },
        )]),
        required_capabilities: CapabilitySet::default(),
    };
    assert_eq!(prove_program(&program).status, ProofStatus::Accepted);
    program
}

pub(super) fn candidate_program(frequency_uid: &str) -> ProgramAst {
    let mut value = program("run.candidate", frequency_uid);
    value.purpose = "Propose one action for each occurrence".into();
    value.nodes.insert(
        id("candidate"),
        NodeAst {
            inputs: BTreeMap::from([(
                id("condition"),
                InputBinding {
                    source: OutputRef {
                        node: id("trigger"),
                        port: id("event"),
                    },
                    expected_type: ValueType::Bool,
                },
            )]),
            outputs: BTreeMap::from([(
                id("proposal"),
                PortContract {
                    value_type: ValueType::Datum {
                        value: Box::new(ValueType::Candidate {
                            route: CandidateRoute::Act,
                            template: Slug::new("test.act").unwrap(),
                            fields: BTreeMap::new(),
                        }),
                    },
                    sensitivity: Sensitivity::Private,
                    freshness: None,
                },
            )]),
            operation: NodeOperation::RouteCandidate {
                condition: id("condition"),
                output: id("proposal"),
                route: CandidateRoute::Act,
                template: Slug::new("test.act").unwrap(),
                fields: BTreeMap::new(),
            },
        },
    );
    value.outputs = BTreeMap::from([(
        id("proposal"),
        OutputRef {
            node: id("candidate"),
            port: id("proposal"),
        },
    )]);
    assert_eq!(prove_program(&value).status, ProofStatus::Accepted);
    value
}

pub(super) fn frequency() -> FrequencyAst {
    FrequencyAst {
        schema: FrequencySchema::V1,
        slug: Slug::new("run.frequency").unwrap(),
        purpose: "Produce deterministic run test occurrences".to_string(),
        tags: BTreeSet::new(),
        parameters: BTreeMap::from([(
            id("interval"),
            FrequencyParameterDefinition::Duration {
                default: DurationMs::new(1_000),
                minimum: DurationMs::new(1),
                maximum: DurationMs::new(10_000),
            },
        )]),
        cadence: FrequencyCadenceAst::Elapsed {
            interval: DurationBinding::Parameter {
                parameter: id("interval"),
            },
            anchor: timestamp(),
        },
        timer: FrequencyTimerAst {
            required_resolution: duration(1),
            max_lateness: duration(10),
            coalesce_window: duration(0),
        },
        missed: MissedPolicy::Replay {
            max: NonZeroU32::new(8).unwrap(),
        },
        inactive_gap: InactiveGapPolicy::SkipToNextAnchor,
        rephase: RephasePolicy::PreserveAnchor,
        overload: OverloadPolicy::PauseAndAsk,
    }
}

fn committed_frequency(commit: FrequencyMutationCommit) -> FrequencyHandleRow {
    match commit {
        FrequencyMutationCommit::Committed { handle, .. } => handle,
        other => panic!("expected committed Frequency mutation, got {other:?}"),
    }
}

pub(super) fn committed_program(commit: ProgramMutationCommit) -> ProgramHandleRow {
    match commit {
        ProgramMutationCommit::Committed { handle, .. } => handle,
        other => panic!("expected committed Program mutation, got {other:?}"),
    }
}

pub(super) fn id(value: &str) -> LocalId {
    LocalId::new(value).unwrap()
}

pub(super) fn duration(milliseconds: i64) -> DurationBinding {
    DurationBinding::Literal {
        value: DurationMs::new(milliseconds),
    }
}

pub(super) fn timestamp() -> TimestampMs {
    TimestampMs::parse_canonical("2026-07-22T12:00:00.000Z").unwrap()
}

pub(super) fn instant() -> DateTime<Utc> {
    Utc.timestamp_millis_opt(timestamp().as_millis())
        .single()
        .unwrap()
}
