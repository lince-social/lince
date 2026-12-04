//! Instinct's runs (`lince_instinct::runs`), answered by the adapter: the handbook import's
//! preview and import, the daily habit's preview and import, the habit task's quantity followed,
//! and its completion. Each is an engine action of the local owner session whose data becomes the
//! reply the component's contract names, its lines already written; a refusal is the run's error.
//!
//! An import that was sent is never cut half-way: it runs on a task of its own, so a Stop ends
//! the run and the import still finishes or fails as a whole (the component's notice says so, I38).

use std::sync::Arc;
use std::time::Duration;

use lince_instinct::runs::{
    HabitForm, HabitImported, HabitObject, HabitPreview, HabitTask, ImportPreview, ImportRecord,
    Imported, InstinctRun,
};
use serde_json::{Value as J, json};

use super::runs::{Outcome, Run, RunCtx, Work};
use crate::bus::{Progress, Reply};

/// The habit task's quantity is read again at most this often while the Cell's data keeps changing.
const TASK_EVERY: Duration = Duration::from_secs(1);

/// Instinct's run parser, for `runs::RUNNERS`: `None` for another component's spec.
pub fn run(
    spec: &str,
    _record: Option<&str>,
    _uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    Some(InstinctRun::parse(spec)?.map(|run| Box::new(Asked(run)) as Box<dyn Run>))
}

/// One of Instinct's runs, ready to start.
struct Asked(InstinctRun);

fn refused(e: impl std::fmt::Display) -> Arc<str> {
    Arc::from(e.to_string())
}

/// The action's data, as the local owner session.
async fn act(
    engine: &engine::Engine,
    action: engine::actions::Action,
) -> Result<Option<J>, Arc<str>> {
    engine
        .act(action, None)
        .await
        .map(|outcome| outcome.data)
        .map_err(refused)
}

/// The action on a task of its own, so that stopping the run never cuts it half-way.
async fn act_whole(
    engine: Arc<engine::Engine>,
    action: engine::actions::Action,
) -> Result<Option<J>, Arc<str>> {
    tokio::spawn(async move { act(&engine, action).await })
        .await
        .map_err(refused)?
}

/// The backend's habit input of a form; a zone it does not read is the run's refusal.
fn input(form: &HabitForm) -> Result<engine::karma_habits::Input, Arc<str>> {
    serde_json::from_value(json!({ "time": &*form.time, "timezone": &*form.zone, "gap": form.gap.name(), "fold": form.fold.name() })).map_err(|_| Arc::from("timezone must be a canonical IANA-style identifier"))
}

fn objects(objects: &[engine::karma_habits::Object]) -> Vec<HabitObject> {
    objects
        .iter()
        .map(|o| HabitObject {
            kind: Arc::from(o.kind.as_str()),
            uid: Arc::from(o.uid.as_str()),
            name: Arc::from(o.name.as_str()),
            slug: Arc::from(o.slug.as_str()),
            exists: o.exists,
        })
        .collect()
}

/// A quantity as the Cell writes it.
fn quantity(v: &J) -> Option<Arc<str>> {
    let text = match v {
        J::String(s) => s.clone(),
        J::Number(n) => n.to_string(),
        _ => return None,
    };
    Some(
        nucleus::DecimalValue::parse_inferred(&text)
            .map_or_else(|_| Arc::from(text.as_str()), |d| Arc::from(d.to_string())),
    )
}

/// A handbook import's preview from the action's data (I34); `None` when it carries no
/// fingerprint.
fn import_preview(data: &J) -> Option<ImportPreview> {
    let text = |v: &J, k: &str| Arc::<str>::from(v.get(k).and_then(J::as_str).unwrap_or(""));
    let list = |k: &str| {
        data.get(k)
            .and_then(J::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
    };
    let records = list("records")
        .iter()
        .map(|r| {
            let projection = r.get("projection").unwrap_or(&J::Null);
            let assertions: Vec<String> = projection
                .get("assertions")
                .and_then(J::as_array)
                .into_iter()
                .flatten()
                .map(|a| {
                    let is = if a.get("identity").and_then(J::as_bool) == Some(true) {
                        "is "
                    } else {
                        ""
                    };
                    let object = a
                        .get("object")
                        .and_then(|o| o.get("title"))
                        .and_then(J::as_str)
                        .map(|t| format!(" → {t}"))
                        .unwrap_or_default();
                    let amount = a
                        .get("quantity")
                        .and_then(J::as_str)
                        .map(|q| format!(": {q}"))
                        .unwrap_or_default();
                    let unit = a
                        .get("unit")
                        .and_then(J::as_str)
                        .map(|u| format!(" @{u}"))
                        .unwrap_or_default();
                    format!(
                        "{is}#{}{object}{amount}{unit}",
                        a.get("predicate").and_then(J::as_str).unwrap_or("")
                    )
                })
                .collect();
            let quantity = match projection.get("quantity").and_then(J::as_array) {
                Some(q) => format!(
                    "{}{}",
                    q.first().and_then(J::as_str).unwrap_or("0"),
                    q.get(1)
                        .and_then(J::as_str)
                        .map(|u| format!(" @{u}"))
                        .unwrap_or_default()
                ),
                None => "No quantity".to_string(),
            };
            ImportRecord {
                head: text(r, "head"),
                slug: text(r, "slug"),
                uid: text(projection, "uid"),
                quantity: Arc::from(quantity),
                assertions: Arc::from(assertions.join(", ")),
                body: text(r, "body"),
            }
        })
        .collect();
    Some(ImportPreview {
        fingerprint: Arc::from(data.get("fingerprint")?.as_str()?),
        created: data.get("created").and_then(J::as_u64).unwrap_or(0),
        reused: data.get("reused").and_then(J::as_u64).unwrap_or(0),
        conflicts: list("conflicts")
            .iter()
            .filter_map(J::as_str)
            .map(Arc::from)
            .collect(),
        records,
        vocabulary: text(data, "vocabulary"),
        concepts: data
            .get("concepts")
            .and_then(J::as_object)
            .into_iter()
            .flatten()
            .map(|(name, uid)| {
                (
                    Arc::from(name.as_str()),
                    Arc::from(uid.as_str().unwrap_or("")),
                )
            })
            .collect(),
    })
}

/// The daily habit's preview from the backend's (I51).
fn habit_preview(p: &engine::karma_habits::Preview) -> HabitPreview {
    HabitPreview {
        fingerprint: Arc::from(p.fingerprint.as_str()),
        first_local: Arc::from(p.first_local.to_string()),
        zone: Arc::from(p.input.timezone.as_str()),
        first_utc: chrono::DateTime::from_timestamp_millis(p.first_at_ms)
            .map_or_else(|| Arc::from("unavailable"), |d| Arc::from(d.to_rfc3339())),
        objects: objects(&p.objects),
        imported: p.imported,
        quantity: p
            .current_quantity
            .as_ref()
            .map(|q| Arc::from(q.to_string())),
        conflicts: p.conflicts.iter().map(|c| Arc::from(c.as_str())).collect(),
    }
}

/// The quantity of the Record whose uid is `record`; none when it is gone.
async fn task_quantity(
    engine: &engine::Engine,
    record: &str,
) -> Result<Option<Arc<str>>, Arc<str>> {
    let query = json!({ "source": "record", "where": [{ "uid_eq": record }], "fields": ["uid", "quantity"], "limit": 1 });
    let protein: protein::Protein = serde_json::from_value(query).map_err(refused)?;
    let rows = protein::execute(&engine.store, &protein)
        .await
        .map_err(refused)?;
    Ok(rows
        .first()
        .and_then(|r| r.get("quantity"))
        .and_then(quantity))
}

impl Run for Asked {
    /// The two previews are previews (at most four at once); a followed quantity waits for the
    /// Cell's data most of its life and would hold a preview's turn.
    fn preview(&self) -> bool {
        matches!(
            self.0,
            InstinctRun::PreviewImport | InstinctRun::PreviewHabit(_)
        )
    }

    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work {
        use engine::actions::Action;
        Box::pin(async move {
            let done: Outcome = match self.0 {
                InstinctRun::PreviewImport => {
                    let data = act(&engine, Action::PreviewInstinct).await?;
                    let preview = data
                        .as_ref()
                        .and_then(import_preview)
                        .ok_or_else(|| Arc::<str>::from("No import preview returned."))?;
                    Ok(Some(Reply::new(preview)))
                }
                InstinctRun::Import { fingerprint } => {
                    let data = act_whole(
                        engine,
                        Action::ImportInstinct {
                            fingerprint: fingerprint.to_string(),
                        },
                    )
                    .await?
                    .unwrap_or(J::Null);
                    let count = |k: &str| data.get(k).and_then(J::as_u64).unwrap_or(0);
                    Ok(Some(Reply::new(Imported {
                        created: count("created"),
                        reused: count("reused"),
                    })))
                }
                InstinctRun::PreviewHabit(form) => {
                    let data = act(
                        &engine,
                        Action::PreviewKarmaHabit {
                            input: input(&form)?,
                        },
                    )
                    .await?
                    .ok_or_else(|| Arc::<str>::from("No import preview returned"))?;
                    let preview: engine::karma_habits::Preview =
                        serde_json::from_value(data).map_err(refused)?;
                    Ok(Some(Reply::new(habit_preview(&preview))))
                }
                InstinctRun::ImportHabit { form, preview } => {
                    let action = Action::ImportKarmaHabit {
                        input: input(&form)?,
                        expected_preview: preview.to_string(),
                        request_id: nucleus::new_uid("habit-import"),
                    };
                    let data = act_whole(engine, action)
                        .await?
                        .ok_or_else(|| Arc::<str>::from("No import result returned"))?;
                    let imported: engine::karma_habits::Imported =
                        serde_json::from_value(data).map_err(refused)?;
                    Ok(Some(Reply::new(HabitImported {
                        objects: objects(&imported.objects),
                        quantity: Arc::from(imported.quantity_at_import.to_string()),
                    })))
                }
                InstinctRun::HabitTask { record } => {
                    let mut shown: Option<Option<Arc<str>>> = None;
                    loop {
                        let read = std::time::Instant::now();
                        let now = task_quantity(&engine, &record).await?;
                        if shown.as_ref() != Some(&now) {
                            ctx.progress(Progress {
                                partial: Some(Reply::new(HabitTask {
                                    quantity: now.clone(),
                                })),
                                ..Default::default()
                            });
                            shown = Some(now);
                        }
                        ctx.changed().await;
                        tokio::time::sleep(TASK_EVERY.saturating_sub(read.elapsed())).await;
                    }
                }
                InstinctRun::CompleteHabit { record } => {
                    act_whole(
                        engine,
                        Action::SetQuantityExact {
                            target: record.to_string(),
                            amount: "0".into(),
                        },
                    )
                    .await?;
                    Ok(None)
                }
            };
            done
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_import_previews_lines_are_written_as_the_reader_shows_them() {
        let data = json!({
            "fingerprint": "f1", "created": 2, "reused": 1, "conflicts": ["Welcome (@welcome): the slug belongs to another Record."],
            "records": [
                {"head": "Welcome", "slug": "welcome", "body": "Hello.", "projection": {"uid": "r_1", "quantity": ["1", "page"], "assertions": [
                    {"predicate": "instinct", "identity": true, "object": null, "quantity": null, "unit": null},
                    {"predicate": "part-of", "identity": false, "object": {"title": "Lince", "uid": "r_0"}, "quantity": "2", "unit": "step"}]}},
                {"head": "Plain", "slug": null, "body": "", "projection": {"uid": "r_2", "quantity": null, "assertions": []}}],
            "vocabulary": "v_1", "concepts": {"instinct": "c_1"}
        });
        let p = import_preview(&data).expect("a preview");
        assert_eq!(
            (p.created, p.reused, p.conflicts.len(), p.records.len()),
            (2, 1, 1, 2)
        );
        assert_eq!(&*p.records[0].quantity, "1 @page");
        assert_eq!(
            &*p.records[0].assertions,
            "is #instinct, #part-of → Lince: 2 @step"
        );
        assert_eq!(
            (&*p.records[1].quantity, &*p.records[1].slug),
            ("No quantity", "")
        );
        assert_eq!(p.concepts, vec![(Arc::from("instinct"), Arc::from("c_1"))]);
        assert!(
            import_preview(&json!({"created": 1, "reused": 0})).is_none(),
            "an import's answer is not a preview"
        );
    }

    #[test]
    fn instincts_specs_are_read_and_others_left_alone() {
        let uid = |_: u64| None;
        assert!(matches!(
            run(&InstinctRun::PreviewImport.spec(), None, &uid),
            Some(Ok(_))
        ));
        assert!(run(r#"{"life":"simulate"}"#, None, &uid).is_none());
        assert!(
            super::super::runs::parse(
                &InstinctRun::HabitTask {
                    record: "r_1".into()
                }
                .spec(),
                None,
                &uid
            )
            .is_some_and(|r| r.is_ok()),
            "listed in runs::RUNNERS"
        );
        assert_eq!(
            quantity(&json!("0.0"))
                .as_deref()
                .map(lince_instinct::runs::is_zero),
            Some(true)
        );
        assert!(input(&HabitForm::default()).is_ok());
    }
}
