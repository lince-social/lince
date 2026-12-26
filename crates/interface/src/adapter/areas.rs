mod pending;
pub(crate) use pending::{Pending, pending_layout};

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use engine::actions::Action;
use engine::area_transition::{RecordChanges, TransitionPreview};

use crate::bus::{FieldId, MutationId, MutationOk, RecordId, Value};

static ORIGINS: OnceLock<Mutex<HashMap<String, (u64, String)>>> = OnceLock::new();
const ORIGINS_KEPT: usize = 256;

fn origins() -> std::sync::MutexGuard<'static, HashMap<String, (u64, String)>> {
    ORIGINS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

pub fn set_origin(identity: &str, origin: Option<&str>) {
    let mut map = origins();
    match origin.map(str::trim).filter(|o| !o.is_empty()) {
        Some(origin) => {
            let stamp = map.values().map(|(s, _)| *s).max().unwrap_or(0) + 1;
            map.insert(identity.to_string(), (stamp, origin.to_string()));
            if map.len() > ORIGINS_KEPT {
                let mut stamps: Vec<u64> = map.values().map(|(s, _)| *s).collect();
                stamps.sort_unstable();
                let cut = stamps[stamps.len() / 2];
                map.retain(|_, (s, _)| *s >= cut);
            }
        }
        None => {
            map.remove(identity);
        }
    }
}

pub fn take_origin(identity: &str) -> Option<String> {
    origins().remove(identity).map(|(_, origin)| origin)
}

fn quantity_text(value: &Value) -> Result<String, Arc<str>> {
    match value {
        Value::Int(i) => Ok(format!("={i}")),
        Value::Float(f) if f.is_finite() => Ok(format!("={f}")),
        _ => Err(Arc::from(
            "Property changes inactive. The quantity of this change is not a number.",
        )),
    }
}

fn planar_quantity(op: lince_wire::QuantityOp) -> Result<String, Arc<str>> {
    use lince_wire::QuantityOp::*;
    let (prefix, operand) = match op {
        Set(n) => ("=", n),
        Add(n) => ("+=", n),
        Sub(n) => ("-=", n),
        Mul(n) => ("*=", n),
        Div(n) => ("/=", n),
    };
    let value = nucleus::DecimalValue::from_mantissa(operand.scale() as u8, operand.mantissa())
        .map_err(|e| Arc::<str>::from(e.to_string()))?;
    Ok(format!("{prefix}{value}"))
}

pub(crate) fn digest(preview: &TransitionPreview) -> Result<String, Arc<str>> {
    let payload =
        serde_json::to_vec(preview).map_err(|_| Arc::<str>::from("Invalid Area preview."))?;
    Ok(nucleus::fact::sha256_hex(&payload))
}

pub(crate) fn review_action(target: String, change: &lince_wire::Change) -> Result<Action, String> {
    let mut changes = transition(
        None,
        &change.assert,
        &change.retract,
        &change.assign,
        &change.unassign,
    )
    .map_err(|e| e.to_string())?
    .unwrap_or_default();
    changes.quantity = change
        .quantity
        .map(planar_quantity)
        .transpose()
        .map_err(|e| e.to_string())?;
    if changes.is_empty() || !changes.validate() {
        return Err("Invalid Area change.".into());
    }
    Ok(Action::PreviewAreaTransition {
        target,
        changes,
        constraints: RecordChanges::default(),
    })
}

pub(crate) fn quantity_matches(value: &Value, preview: &TransitionPreview) -> bool {
    observed_quantity(value)
        .zip(nucleus::DecimalValue::parse_inferred(&preview.expected.quantity).ok())
        .is_some_and(|(a, b)| a.exact_numeric_cmp(b).is_eq())
}

fn observed_quantity(value: &Value) -> Option<nucleus::DecimalValue> {
    match value {
        Value::Int(i) => Some(nucleus::DecimalValue::from_integer(i128::from(*i))),
        Value::Float(f) if f.is_finite() => {
            nucleus::DecimalValue::parse_inferred(&f.to_string()).ok()
        }
        _ => None,
    }
}

fn board_concepts(quantity: &Value, changes: &RecordChanges) -> Option<[&'static str; 2]> {
    let ([enter], [leave], [], []) = (
        changes.assert.as_slice(),
        changes.retract.as_slice(),
        changes.assign.as_slice(),
        changes.unassign.as_slice(),
    ) else {
        return None;
    };
    let current = observed_quantity(quantity)?;
    let columns = lince_components::kanban::COLUMNS;
    let (_, _, from) = columns.into_iter().find(|&(_, value, name)| {
        name == leave
            && current
                .exact_numeric_cmp(nucleus::DecimalValue::from_integer(value.into()))
                .is_eq()
    })?;
    let (_, _, to) = columns.into_iter().find(|&(_, value, name)| {
        name == enter && changes.quantity.as_deref() == Some(&format!("={value}"))
    })?;
    (from != to).then_some([from, to])
}

pub fn transition(
    quantity: Option<&Value>,
    assert: &[String],
    retract: &[String],
    assign: &[String],
    unassign: &[String],
) -> Result<Option<RecordChanges>, Arc<str>> {
    let names = |all: &[String]| {
        let mut out: Vec<String> = all
            .iter()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect();
        out.sort();
        out.dedup();
        out
    };
    let changes = RecordChanges {
        quantity: None,
        assert: names(assert),
        retract: names(retract),
        assign: names(assign),
        unassign: names(unassign),
    };
    if changes.is_empty() {
        return Ok(None);
    }
    let changes = RecordChanges {
        quantity: quantity.map(quantity_text).transpose()?,
        ..changes
    };
    if !changes.validate() {
        return Err(Arc::from(
            "Property changes inactive. Use up to 16 Assertion names or people, and do not add and remove the same name on one crossing.",
        ));
    }
    Ok(Some(changes))
}

async fn confirm(
    guard: &crate::bus::PlanarTransition,
    mutation: MutationId,
    consume: bool,
) -> Result<(), Arc<str>> {
    let (send, receive) = tokio::sync::oneshot::channel();
    guard.permit.confirm(mutation, consume, move |valid| {
        let _ = send.send(valid);
    });
    match tokio::time::timeout(std::time::Duration::from_secs(2), receive).await {
        Ok(Ok(true)) => Ok(()),
        _ => Err("The Area, task or crossing changed before the move could be applied.".into()),
    }
}

impl super::Adapter {
    #[expect(
        clippy::too_many_arguments,
        reason = "the fields of Request::Change, destructured"
    )]
    pub(super) async fn area_change(
        &mut self,
        session: &mut transport::Session,
        id: MutationId,
        record: RecordId,
        quantity: Option<(FieldId, Value)>,
        assert: &[String],
        retract: &[String],
        assign: &[String],
        unassign: &[String],
        planar: Option<crate::bus::PlanarTransition>,
    ) {
        let mut changes = match transition(
            quantity.as_ref().map(|(_, v)| v),
            assert,
            retract,
            assign,
            unassign,
        ) {
            Ok(Some(changes)) => changes,
            Ok(None) if planar.is_some() => RecordChanges::default(),
            Ok(None) => {
                match quantity {
                    Some((field, value)) => {
                        self.edit(session, id, record, field, value, Vec::new())
                            .await
                    }
                    None => self.receipt(
                        id,
                        Ok(MutationOk {
                            record_rev: 0,
                            warnings: Vec::new(),
                            created: None,
                        }),
                    ),
                }
                return;
            }
            Err(why) => {
                self.receipt(id, Err(why));
                return;
            }
        };
        if let Some(guard) = &planar {
            match guard.operation.map(planar_quantity).transpose() {
                Ok(operation) => changes.quantity = operation,
                Err(why) => {
                    self.receipt(id, Err(why));
                    return;
                }
            }
        }
        let Some(target) = super::lock(&self.interner)
            .uid(record)
            .map(|u| u.to_string())
        else {
            self.receipt(
                id,
                Err(Arc::from(
                    "Property changes inactive. Boundary changes require a local Record.",
                )),
            );
            return;
        };
        let result = self
            .area_transition(id, target, changes, planar.as_ref())
            .await;
        self.receipt(id, result);
    }

    async fn area_transition(
        &mut self,
        mutation: MutationId,
        target: String,
        changes: RecordChanges,
        planar: Option<&crate::bus::PlanarTransition>,
    ) -> Result<MutationOk, Arc<str>> {
        let persistent = planar.map_or(Ok(true), |g| g.permit.persistent())?;
        let writer = self.area_writer.as_ref().filter(|_| persistent);
        let defaults = planar
            .filter(|g| persistent && g.permit.is_board())
            .and_then(|guard| board_concepts(&guard.quantity, &changes));
        let preview = Action::PreviewAreaTransition {
            target,
            changes,
            constraints: RecordChanges::default(),
        };
        let engine = &self.runtime.engine;
        let mut outcome = engine.act(preview.clone(), None).await;
        if let (Some(columns), Err(engine::EngineError::UnknownRecord(missing))) =
            (defaults, &outcome)
            && columns.contains(&missing.as_str())
        {
            for name in columns {
                if store::concepts::resolve(&engine.store.pool, name)
                    .await
                    .map_err(|e| Arc::<str>::from(e.to_string()))?
                    .is_none()
                {
                    let guard = planar.ok_or("Area confirmation missing.")?;
                    confirm(guard, mutation, false).await?;
                    engine
                        .act(
                            Action::CreateConcept {
                                lingua: "g_local".into(),
                                name: name.into(),
                                parents: Vec::new(),
                            },
                            None,
                        )
                        .await
                        .map_err(|e| Arc::<str>::from(e.to_string()))?;
                }
            }
            outcome = engine.act(preview, None).await;
        }
        let outcome = outcome.map_err(|e| {
            Arc::<str>::from(format!(
                "Property changes inactive. Change was not confirmed: {e}"
            ))
        })?;
        let preview: TransitionPreview = outcome
            .data
            .and_then(|data| serde_json::from_value(data).ok())
            .ok_or_else(|| {
                Arc::<str>::from(
                    "Property changes inactive. The Cell did not return a valid change preview.",
                )
            })?;
        if let Some(guard) = planar
            && (guard.operation.is_some() || guard.permit.is_board())
        {
            if !quantity_matches(&guard.quantity, &preview) {
                return Err("The task quantity changed during the move.".into());
            }
        }
        let review = planar.and_then(|g| g.permit.review());
        if let Some(approved) = review
            && (!approved.valid() || approved.digest() != Some(digest(&preview)?.as_str()))
        {
            return Err("The approved Area change expired or the Record changed. Inspect the layout and Record.".into());
        }
        let request_id = if let Some(writer) = writer {
            let link = review
                .map(|approved| {
                    let (row, record) = planar
                        .and_then(|g| g.permit.crossing_row())
                        .ok_or("Missing held Record.")?;
                    Ok::<_, Arc<str>>((row, record, approved.clone()))
                })
                .transpose()?;
            writer.prepare(link, &preview).await?
        } else if let Some(approved) = review {
            if persistent {
                return Err("The Area journal is unavailable.".into());
            }
            approved.id().to_string()
        } else {
            nucleus::new_uid("area")
        };
        if let Some(guard) = planar
            && let Err(e) = confirm(guard, mutation, true).await
        {
            if let Some(writer) = writer {
                writer.finish(&request_id).await;
            }
            return Err(e);
        }
        let apply = Action::ApplyAreaTransition {
            request_id: request_id.clone(),
            preview,
        };
        let outcome = self.runtime.engine.act(apply, None).await;
        if let Some(writer) = writer {
            writer.finish(&request_id).await;
        }
        match outcome {
            Ok(outcome) => Ok(MutationOk {
                record_rev: 0,
                warnings: outcome.warnings.into_iter().map(Arc::from).collect(),
                created: None,
            }),
            Err(e) => Err(Arc::from(format!(
                "Property changes inactive. Change was not confirmed: {e}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(all: &[&str]) -> Vec<String> {
        all.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn only_a_standard_board_move_can_supply_missing_column_concepts() {
        let mut changes = transition(
            Some(&Value::Int(-4)),
            &names(&["review"]),
            &names(&["wip"]),
            &[],
            &[],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            board_concepts(&Value::Int(-3), &changes),
            Some(["wip", "review"])
        );
        assert_eq!(board_concepts(&Value::Int(-2), &changes), None);
        changes.assert = names(&["custom"]);
        assert_eq!(board_concepts(&Value::Int(-3), &changes), None);
        changes.assert = names(&["next"]);
        assert_eq!(board_concepts(&Value::Int(-3), &changes), None);
        changes.assert = names(&["review"]);
        changes.assign = names(&["ana"]);
        assert_eq!(board_concepts(&Value::Int(-3), &changes), None);
    }

    #[test]
    fn a_change_with_names_is_the_cells_transition() {
        let changes = transition(
            Some(&Value::Int(-4)),
            &names(&[" review ", "next", "review"]),
            &names(&["todo"]),
            &[],
            &names(&["ana"]),
        )
        .expect("valid")
        .expect("a transition");
        assert_eq!(changes.quantity.as_deref(), Some("=-4"));
        assert_eq!(changes.assert, names(&["next", "review"]));
        assert_eq!(
            (&changes.retract, &changes.unassign),
            (&names(&["todo"]), &names(&["ana"]))
        );
        assert!(changes.validate());
        let half = transition(Some(&Value::Float(0.5)), &names(&["next"]), &[], &[], &[])
            .expect("valid")
            .expect("a transition");
        assert_eq!(half.quantity.as_deref(), Some("=0.5"));
    }

    #[test]
    fn a_quantity_alone_is_journaled_and_a_contradiction_is_refused() {
        assert_eq!(
            transition(Some(&Value::Int(1)), &[], &names(&[" "]), &[], &[]),
            Ok(None)
        );
        assert!(transition(None, &names(&["next"]), &names(&["next"]), &[], &[]).is_err());
        assert!(
            transition(
                Some(&Value::Float(f64::NAN)),
                &names(&["next"]),
                &[],
                &[],
                &[]
            )
            .is_err()
        );
    }

    #[test]
    fn a_file_origin_is_taken_once_by_its_creation() {
        set_origin("r_area_origin_test", Some(" personal "));
        assert_eq!(
            take_origin("r_area_origin_test").as_deref(),
            Some("personal")
        );
        assert_eq!(take_origin("r_area_origin_test"), None);
        set_origin("r_area_origin_test", Some("shared"));
        set_origin("r_area_origin_test", None);
        assert_eq!(take_origin("r_area_origin_test"), None);
    }
}
