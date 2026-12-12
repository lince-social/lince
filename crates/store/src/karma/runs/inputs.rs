//! Read only the boundary of a matching Program. No provider or live model is
//! called here. Replay always consumes the resulting frozen literal values.

use std::collections::BTreeSet;

use nucleus::karma::{PortContract, ProgramAst, TimestampMs, TriggerSource, ValueType};

use super::{
    BTreeMap, DateTime, ExternalInputResolver, InputSource, KarmaOccurrenceRow,
    KarmaOccurrenceSource, LiteralValue, LocalId, NodeOperation, ProgramEpochMember,
    ProgramRunBlockCode, ReferenceKind, SqlitePool, StoreError, Utc, record_quantity_value,
};

const MISSING: ProgramRunBlockCode = ProgramRunBlockCode::InputSourceUnresolved;

pub(super) async fn freeze(
    pool: &SqlitePool,
    occurrence: &KarmaOccurrenceRow,
    member: &ProgramEpochMember,
    program: &ProgramAst,
    resolver: Option<&dyn ExternalInputResolver>,
    now: DateTime<Utc>,
    boundary: &mut BTreeMap<LocalId, LiteralValue>,
) -> Result<Option<ProgramRunBlockCode>, StoreError> {
    let Some(handle) = crate::karma::programs::get_handle(pool, &member.program_uid).await? else {
        return Ok(Some(MISSING));
    };
    let actor = handle.owner_person_uid.as_deref();
    let mut reads = BTreeSet::new();
    if let KarmaOccurrenceSource::Event { event } = &occurrence.envelope.source {
        reads.insert(event.subject.clone());
    }
    let mut facts = BTreeMap::new();
    for node in program.nodes.values() {
        let NodeOperation::Input { source, .. } = &node.operation else {
            continue;
        };
        let reference = match source {
            InputSource::Parameter { .. } => continue,
            InputSource::RecordQuantity { record } => record,
            InputSource::SavedProtein { view } => view,
            InputSource::Signal { signal } => signal,
            InputSource::CapturedFact { fact } => {
                let Some(value) = crate::facts::get(pool, fact.target.as_str()).await? else {
                    return Ok(Some(MISSING));
                };
                reads.insert(value.record_uid.clone());
                facts.insert(fact.target.as_str(), value);
                continue;
            }
        };
        reads.insert(reference.target.as_str().to_string());
    }
    if !reads.is_empty() {
        let allowed = match resolver {
            Some(resolver) => {
                resolver
                    .permits_reads(actor, &reads.into_iter().collect::<Vec<_>>())
                    .await
            }
            None => actor.is_none(),
        };
        if !allowed {
            return Ok(Some(MISSING));
        }
    }
    let now_ms = now.timestamp_millis();
    // A trigger without a corresponding numeric Input still cannot activate
    // a model on a failed, expired or future-dated producer result.
    let mut samples = BTreeMap::new();
    if let KarmaOccurrenceSource::Event { event } = &occurrence.envelope.source
        && event.is_signal()
    {
        for node in program.nodes.values() {
            if let NodeOperation::Trigger {
                source: TriggerSource::Signal { signal },
                output,
            } = &node.operation
                && signal.target.as_str() == event.subject
            {
                let sample = match samples.get(event.subject.as_str()) {
                    Some(sample) => *sample,
                    None => {
                        let Some(sample) = crate::karma::events::signal(
                            pool,
                            &event.subject,
                            Some(&event.source),
                            now_ms,
                        )
                        .await?
                        else {
                            return Ok(Some(MISSING));
                        };
                        samples.insert(event.subject.as_str(), sample);
                        sample
                    }
                };
                if node
                    .outputs
                    .get(output)
                    .is_none_or(|port| !fresh(port, sample.1, now_ms))
                {
                    return Ok(Some(MISSING));
                }
            }
        }
    }
    for (id, node) in &program.nodes {
        let NodeOperation::Input { source, output } = &node.operation else {
            continue;
        };
        let Some(port) = node.outputs.get(output) else {
            return Ok(Some(MISSING));
        };
        let value = match source {
            InputSource::Parameter { .. } => continue,
            InputSource::RecordQuantity { record } => {
                match record_quantity_value(pool, record.target.as_str()).await? {
                    Ok(value) => exact_scale(value, &port.value_type),
                    Err(code) => return Ok(Some(code)),
                }
            }
            InputSource::SavedProtein { view } => match resolver {
                Some(resolver) => resolver
                    .saved_protein_for(actor, view.target.as_str())
                    .await?
                    .and_then(|value| exact_scale(value, &port.value_type)),
                None => None,
            },
            InputSource::Signal { signal } => {
                let uid = signal.target.as_str();
                let sample = match &occurrence.envelope.source {
                    KarmaOccurrenceSource::Event { event }
                        if event.is_signal() && event.subject == uid =>
                    {
                        Some(event.source.as_str())
                    }
                    _ => None,
                };
                let value = match samples.get(uid) {
                    Some(value) => Some(*value),
                    None => {
                        let value = crate::karma::events::signal(pool, uid, sample, now_ms).await?;
                        if let Some(value) = value {
                            samples.insert(uid, value);
                        }
                        value
                    }
                };
                match value {
                    Some((value, at)) if fresh(port, at, now_ms) => {
                        measure(pool, uid, value, &port.value_type).await?
                    }
                    _ => None,
                }
            }
            InputSource::CapturedFact { fact } => {
                let Some(captured) = facts.get(fact.target.as_str()) else {
                    return Ok(Some(MISSING));
                };
                let at = captured.at.timestamp_millis();
                if !fresh(port, at, now_ms) {
                    return Ok(Some(MISSING));
                }
                match &port.value_type {
                    ValueType::Timestamp => TimestampMs::from_millis(at)
                        .ok()
                        .map(|value| LiteralValue::Timestamp { value }),
                    ValueType::Reference {
                        target: ReferenceKind::Fact,
                    } => Some(LiteralValue::Reference {
                        value: fact.clone(),
                    }),
                    ty => measure(pool, &captured.record_uid, captured.delta, ty).await?,
                }
            }
        };
        let Some(value) = value else {
            return Ok(Some(MISSING));
        };
        boundary.insert(id.clone(), value);
    }
    Ok(None)
}

fn exact_scale(value: LiteralValue, ty: &ValueType) -> Option<LiteralValue> {
    match (value, ty) {
        (LiteralValue::Decimal { value }, ValueType::Decimal { scale }) => value
            .rescale(*scale)
            .map(|value| LiteralValue::Decimal { value }),
        (
            LiteralValue::Quantity { amount, unit },
            ValueType::Quantity {
                scale,
                unit: expected,
            },
        ) if &unit == expected => amount
            .rescale(*scale)
            .map(|amount| LiteralValue::Quantity { amount, unit }),
        (LiteralValue::Decimal { value }, ValueType::I64) => value
            .rescale(0)
            .and_then(|value| i64::try_from(value.mantissa()).ok())
            .map(|value| LiteralValue::I64 { value }),
        (value, _) => Some(value),
    }
}

fn fresh(port: &PortContract, at: i64, now: i64) -> bool {
    now >= at
        && port
            .freshness
            .is_none_or(|limit| now.saturating_sub(at) <= limit.get())
}

async fn measure(
    pool: &SqlitePool,
    uid: &str,
    amount: nucleus::DecimalValue,
    ty: &ValueType,
) -> Result<Option<LiteralValue>, StoreError> {
    let Some(record) = crate::records::get(pool, uid).await? else {
        return Ok(None);
    };
    Ok(match ty {
        ValueType::Decimal { scale } if record.unit_uid.is_none() => amount
            .rescale(*scale)
            .map(|value| LiteralValue::Decimal { value }),
        ValueType::Quantity { scale, unit }
            if record.unit_uid.as_deref() == Some(unit.as_str()) =>
        {
            amount.rescale(*scale).map(|amount| LiteralValue::Quantity {
                amount,
                unit: unit.clone(),
            })
        }
        ValueType::I64 if record.unit_uid.is_none() => amount
            .rescale(0)
            .and_then(|value| i64::try_from(value.mantissa()).ok())
            .map(|value| LiteralValue::I64 { value }),
        _ => None,
    })
}
