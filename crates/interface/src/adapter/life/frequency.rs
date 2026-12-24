use engine::actions::Action;
use lince_life::frequency::{DELETE, FREQUENCIES, SAVE};
use lince_presentation_models::frequency as model;
use nucleus::karma::FrequencyCadenceAst;
use serde_json::{Value as J, json};

use super::super::computed::Event;

pub fn concerns(what: &str, event: &Event<'_>) -> Option<bool> {
    (what == FREQUENCIES).then(|| matches!(event, Event::Sync(_)))
}

pub async fn rows(engine: &engine::Engine, what: &str) -> Option<Result<Vec<J>, String>> {
    if what != FREQUENCIES {
        return None;
    }
    let read = async {
        let protein: protein::Protein =
            serde_json::from_value(json!({ "source": "frequency" })).map_err(|e| e.to_string())?;
        let rows = protein::execute(&engine.store, &protein)
            .await
            .map_err(|e| e.to_string())?;
        rows.iter().map(row).collect::<Result<Vec<J>, String>>()
    };
    Some(read.await)
}

fn beat_text(at_ms: i64) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(at_ms).map(|d| {
        d.with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S%.3f %:z")
            .to_string()
    })
}

fn row(r: &J) -> Result<J, String> {
    let f: model::Frequency = serde_json::from_value(r.clone()).map_err(|e| e.to_string())?;
    let zone = match &f.definition.cadence {
        FrequencyCadenceAst::Calendar { timezone, .. } => Some(timezone.as_str().to_string()),
        _ => None,
    };
    Ok(json!({
        "uid": f.uid,
        "slug": f.slug,
        "quantity": f.quantity.to_string(),
        "life_data": {
            "name": f.definition.purpose,
            "revision": f.handle_revision,
            "status": f.status,
            "schedule": model::schedule(&f),
            "next_at_ms": f.next_at_ms,
            "next": f.next_at_ms.and_then(beat_text),
            "edit": serde_json::to_value(model::Draft::edit(&f)).unwrap_or(J::Null),
            "edit_date": model::model::edit_date(&f),
            "zone": zone,
        },
    }))
}

pub fn change(what: &str, form: &J, record: Option<String>) -> Option<Result<Action, String>> {
    Some(match what {
        w if w == SAVE => serde_json::from_value::<model::Draft>(form.clone())
            .map_err(|_| "Frequency draft is too large or incomplete".to_string())
            .and_then(|draft| {
                let frequency = draft.definition()?;
                let restart = draft
                    .original_fields
                    .as_ref()
                    .is_none_or(|fields| fields[2..] != draft.fields[2..])
                    || draft.original_weekdays != draft.weekdays;
                Ok(Action::SaveKarmaFrequency {
                    request_id: nucleus::new_uid("frequency-edit"),
                    frequency_uid: draft.uid.clone(),
                    expected_handle_revision: draft.revision,
                    frequency,
                    restart,
                })
            }),
        w if w == DELETE => match record {
            Some(frequency) => Ok(Action::DeleteFrequency { frequency }),
            None => Err("nothing here is called that".into()),
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_becomes_the_cells_save() {
        let draft = lince_life::frequency::new_draft(1_795_773_600_000);
        let mut filled = draft.clone();
        filled["fields"] = json!([
            "practice-clock",
            "A one-minute practice clock",
            "1 minute",
            "2026-11-27T10:01:00.000Z"
        ]);
        match change(SAVE, &filled, None) {
            Some(Ok(Action::SaveKarmaFrequency {
                frequency_uid: None,
                expected_handle_revision: None,
                restart: true,
                frequency,
                ..
            })) => assert_eq!(frequency.purpose, "A one-minute practice clock"),
            other => panic!("{other:?}"),
        }
        let mut bad = filled.clone();
        bad["fields"][2] = json!("1.5 seconds");
        assert!(
            matches!(change(SAVE, &bad, None), Some(Err(e)) if e == "Give each amount a time unit, such as 1 day + 10s + 100ms")
        );
        assert!(
            matches!(change(SAVE, &draft, None), Some(Err(_))),
            "an empty slug is refused"
        );
        assert!(
            matches!(change(DELETE, &json!({}), Some("r_f".into())), Some(Ok(Action::DeleteFrequency { frequency })) if frequency == "r_f")
        );
        assert!(change("karma.save-schedule", &json!({}), None).is_none());
    }
}
