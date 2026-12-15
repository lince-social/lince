// non-lean-yet

use std::cell::RefCell;

use nucleus::DecimalValue;
use serde::{Deserialize, Serialize};
use store::sqlx::Row;

use crate::{Engine, EngineError};

mod effects;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reading {
    pub function: String,
    pub reference: String,
    pub window_seconds: Option<i64>,
    pub depth: usize,
    pub value: Option<DecimalValue>,
    pub error: Option<String>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Evaluation {
    pub readings: Vec<Reading>,
    pub computed: Option<DecimalValue>,
    pub gate_passed: Option<bool>,
    pub carried: Option<DecimalValue>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Evidence {
    pub target: String,
    pub source: Option<String>,
    pub bindings: Vec<nucleus::karma::ConditionBinding>,
    pub gate: Option<nucleus::karma::Gate>,
    pub carry: Option<nucleus::karma::Carry>,
    pub consequences: nucleus::karma::Consequences,
    pub inputs: Option<Vec<String>>,
    pub evaluation: Evaluation,
}

tokio::task_local! {
    pub(crate) static CAPTURE: RefCell<Evidence>;
}

/// Resolve authored slugs through the same bindings as the Condition. This
/// prevents a renamed Record or an alias reused by another Record from
/// supplying a value to an already-saved consequence.
pub(crate) fn bound_reference(bindings: &[nucleus::karma::ConditionBinding], function: &str, name: &str) -> String {
    use nucleus::expr::{HAS_ASSERTION, assertion_binding, binding_reading};
    name.split('|').enumerate().map(|(i, part)| {
        let reading = if function == HAS_ASSERTION { assertion_binding(i) } else { binding_reading(function) };
        bindings.iter().find(|b| b.reading == reading && b.authored == part)
            .map_or_else(|| part.to_owned(), |b| b.target.as_str().to_owned())
    }).collect::<Vec<_>>().join("|")
}

pub(crate) fn validate_geist_arguments(binding:&nucleus::karma::GeistBinding,
    condition:Option<&store::recurrence::RuleCondition>) -> Result<(), EngineError> {
    for (name, input) in &binding.inputs {
        if let nucleus::karma::GeistInput::Reading { function, reference, window_seconds } = input {
            let missing = || EngineError::Consequence(format!("Choose a Condition reading for {name}"));
            let rule = condition.ok_or_else(missing)?;
            let bound = bound_reference(&rule.bindings, function, reference);
            let condition = rule.parsed().map_err(|_| missing())?;
            if !condition.reads_ref().iter().any(|t|t.func==*function && t.slug==bound && t.dur_secs==*window_seconds) {
                return Err(missing());
            }
        }
    }
    Ok(())
}

/// Resolve only demanded inputs. A short-circuited reading is unavailable
/// even when another occurrence has a saved sample for the same reference.
pub(crate) fn geist_arguments(
    binding: &nucleus::karma::GeistBinding, carry: Option<DecimalValue>,
) -> Result<std::collections::BTreeMap<String, nucleus::karma::LiteralValue>, EngineError> {
    use nucleus::karma::{GeistInput,LiteralValue};
    let mut fields = std::collections::BTreeMap::new();
    if binding.inputs.is_empty() {
        if let Some(value) = carry { fields.insert("result".into(), LiteralValue::Decimal { value }); }
        return Ok(fields);
    }
    for (name, input) in &binding.inputs {
        let missing = || EngineError::Consequence(format!("Missing frozen Rule input {name}"));
        let value = match input {
            GeistInput::Literal { value } => value.clone(),
            GeistInput::Carry => LiteralValue::Decimal { value: carry.ok_or_else(missing)? },
            GeistInput::Reading { function, reference, window_seconds } => {
                let value = CAPTURE.try_with(|state| {
                    let snapshot = state.borrow();
                    let bound = bound_reference(&snapshot.bindings, function, reference);
                    snapshot.evaluation.readings.iter()
                        .find(|r| r.depth == 0 && &r.function == function && r.reference == bound
                            && &r.window_seconds == window_seconds).and_then(|r| r.value)
                }).ok().flatten().ok_or_else(missing)?;
                LiteralValue::Decimal { value }
            }
        };
        fields.insert(name.clone(),value);
    }
    Ok(fields)
}

pub(crate) fn reading(
    function: &str,
    reference: &str,
    window_seconds: Option<i64>,
    depth: usize,
    result: &Result<DecimalValue, EngineError>,
) {
    let _ = CAPTURE.try_with(|capture| {
        capture.borrow_mut().evaluation.readings.push(Reading {
            function: function.into(),
            reference: reference.into(),
            window_seconds,
            depth,
            value: result.as_ref().ok().copied(),
            error: result.as_ref().err().map(ToString::to_string),
        });
    });
}

pub(crate) fn decision(computed: DecimalValue, gate_passed: bool, carried: Option<DecimalValue>) {
    let _ = CAPTURE.try_with(|capture| {
        let mut capture = capture.borrow_mut();
        capture.evaluation.computed = Some(computed);
        capture.evaluation.gate_passed = Some(gate_passed);
        capture.evaluation.carried = carried;
    });
}

pub(crate) fn computed(value: DecimalValue) {
    let _ = CAPTURE.try_with(|capture| capture.borrow_mut().evaluation.computed = Some(value));
}

pub(crate) async fn persist(
    connection: &mut store::sqlx::SqliteConnection,
    rule: &store::recurrence::Recurrence,
    event: &crate::rule_runtime::RuleEvent,
) -> Result<(), EngineError> {
    let Ok(evidence) = CAPTURE.try_with(|capture| {
        let _encoding = nucleus::performance::Span::new("karma-evidence-encoding");
        nucleus::performance::add("karma-evidence-encodings", 1);
        let encoded = serde_json::to_string(&*capture.borrow());
        if let Ok(encoded) = &encoded {
            nucleus::performance::add("karma-evidence-encoded-bytes", encoded.len() as u64);
        }
        encoded
    }) else {
        return Ok(());
    };
    store::sqlx::query("INSERT OR IGNORE INTO karma_rule_evidence VALUES (?, ?, ?, ?, ?)")
        .bind(&event.id)
        .bind(&rule.uid)
        .bind(rule.revision)
        .bind(event.attempt)
        .bind(evidence.map_err(EngineError::Json)?)
        .execute(connection)
        .await?;
    Ok(())
}

impl Engine {
    pub(crate) async fn capture_rule_evidence(
        &self,
        rule: &store::recurrence::Recurrence,
    ) -> Evidence {
        let mut inputs = match &rule.condition {
            None => Some(Vec::new()),
            Some(condition) => match condition.parsed() {
                Ok(condition) => self
                    .karma_condition_records(condition, rule.actor_uid.as_deref())
                    .await
                    .ok(),
                Err(_) => None,
            },
        };
        if let Some(inputs) = &mut inputs {
            inputs.extend(
                rule.consequences
                    .iter()
                    .filter_map(nucleus::karma::Consequence::geist_signal)
                    .map(str::to_owned),
            );
        }
        Evidence {
            target: crate::karma_transfer_effects::target(rule).into(),
            source: rule
                .condition
                .as_ref()
                .map(|condition| condition.source.clone()),
            bindings: rule
                .condition
                .as_ref()
                .map(|condition| condition.bindings.clone())
                .unwrap_or_default(),
            gate: rule
                .condition
                .as_ref()
                .map(|condition| condition.gate.clone()),
            carry: rule
                .condition
                .as_ref()
                .map(|condition| condition.carry.clone()),
            consequences: rule.consequences.clone(),
            inputs,
            evaluation: Evaluation::default(),
        }
    }

    pub(crate) async fn inspect_karma_history(
        &self,
        rule_uid: &str,
        limit: u32,
        actor: Option<&str>,
    ) -> Result<serde_json::Value, EngineError> {
        self.require_permission(actor, "frequency:read").await?;
        if !(1..=100).contains(&limit) {
            return Err(crate::karma_preview::invalid(
                "Choose 1–100 Rule applications",
            ));
        }
        self.refuse_unreadable(actor, &[rule_uid.into()]).await?;
        let rows = {
            let _read = nucleus::performance::Span::new("karma-history-application-read");
            store::sqlx::query("SELECT a.*, e.evidence FROM karma_rule_application a LEFT JOIN karma_rule_evidence e USING(event_id, rule_uid, rule_revision, attempt) WHERE a.rule_uid = ? ORDER BY a.at DESC, a.rowid DESC LIMIT ?")
                .bind(rule_uid).bind(limit).fetch_all(&self.store.pool).await?
        };
        nucleus::performance::add("karma-history-applications-read", rows.len() as u64);
        let mut applications = Vec::new();
        for row in rows {
            let evidence: Option<&str> = row.try_get("evidence")?;
            let evidence = evidence
                .map(serde_json::from_str::<Evidence>)
                .transpose()
                .map_err(EngineError::Json)?;
            let Some(evidence) = evidence else {
                applications.push(serde_json::json!({"event": row.try_get::<&str, _>("event_id")?, "revision": row.try_get::<i64, _>("rule_revision")?, "evidence": null, "unavailable": "No evaluation evidence was recorded for this application"}));
                continue;
            };
            let inputs = evidence.inputs.as_ref().ok_or_else(|| {
                EngineError::Forbidden("This historical evaluation has unavailable inputs".into())
            })?;
            self.refuse_unreadable_karma_inputs(actor, inputs).await?;
            self.refuse_unreadable_karma_inputs(actor, std::slice::from_ref(&evidence.target))
                .await?;
            let event: &str = row.try_get("event_id")?;
            let revision: i64 = row.try_get("rule_revision")?;
            let attempt: i64 = row.try_get("attempt")?;
            let effects = effects::read(
                &self.store.pool,
                event,
                rule_uid,
                revision,
                &evidence.consequences,
            )
            .await?;
            applications.push(serde_json::json!({"event": event, "revision": revision, "attempt": attempt, "status": row.try_get::<&str, _>("status")?, "reason": row.try_get::<Option<&str>, _>("reason")?, "at": row.try_get::<&str, _>("at")?, "intended_at": row.try_get::<&str, _>("intended_at")?, "frequency": row.try_get::<Option<&str>, _>("frequency_uid")?, "evidence": evidence, "effects": effects}));
        }
        Ok(serde_json::json!({"rule": rule_uid, "applications": applications}))
    }
}
