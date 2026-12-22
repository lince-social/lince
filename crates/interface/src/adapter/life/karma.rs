//! The Karma Castle's panels (`lince_life::karma`), answered by the adapter: its live lists
//! (the execution line, scheduled changes, commands, devices), its questions (suggestions, what a
//! field's tokens name, a rule's history, a local date's resolutions, a device's token) and its
//! changes (schedules, commands, device access).
//!
//! What reads the rule language is the view-model crate's (`lince_presentation_models::karma`),
//! used as it is: the suggestion catalogue, the Transfer elements and their names, the schedule
//! drafts. Numbers are written here as the Cell writes them (`nucleus::DecimalValue`), ids named
//! and dates written out, so the component reads plain JSON.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use engine::actions::Action;
use lince_life::karma::{EXECUTION, ailuros, commands, hint, history, schedules, suggest};
use lince_presentation_models::karma as model;
use nucleus::karma::rule_field::RuleFieldKind;
use serde_json::{Value as J, json};

use super::super::computed::Event;

fn failed(e: impl std::fmt::Display) -> Arc<str> {
    Arc::from(e.to_string())
}

fn text<'a>(v: &'a J, key: &str) -> &'a str {
    v.get(key).and_then(J::as_str).unwrap_or("")
}

/// Content's Record id of a uid, as text: the adapter's interner gives a uid its row key
/// (`rows::Interner`), so a component can name a Record a JSON cell mentions.
pub fn id_text(uid: &str) -> String {
    nucleus::rows::key_of(uid).0.to_string()
}

fn rfc3339_ms(ms: i64) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(ms).map(|d| d.to_rfc3339())
}

async fn protein_rows(engine: &engine::Engine, query: J) -> Result<Vec<J>, String> {
    let protein: protein::Protein = serde_json::from_value(query).map_err(|e| e.to_string())?;
    protein::execute(&engine.store, &protein)
        .await
        .map_err(|e| e.to_string())
}

/// The Cell's answer to an action that reads: its data.
async fn read(engine: &engine::Engine, action: Action) -> Result<J, String> {
    Ok(engine
        .act(action, None)
        .await
        .map_err(|e| e.to_string())?
        .data
        .unwrap_or(J::Null))
}

/// Whether a change from the Cell may change live list `what`; `None`: not one of Karma's.
pub fn concerns(what: &str, event: &Event<'_>) -> Option<bool> {
    match what {
        w if w == schedules::SCHEDULES => Some(event.data()),
        w if w == EXECUTION || w == commands::COMMANDS || w == ailuros::DEVICES => {
            Some(matches!(event, Event::Sync(_)))
        }
        _ => None,
    }
}

/// The rows of live list `what`; `None`: not one of Karma's.
pub async fn rows(engine: &engine::Engine, what: &str) -> Option<Result<Vec<J>, String>> {
    Some(match what {
        w if w == EXECUTION => Ok(vec![execution(engine).await]),
        w if w == schedules::SCHEDULES => schedule_rows(engine).await,
        w if w == commands::COMMANDS => command_rows(engine).await,
        w if w == ailuros::DEVICES => device_rows(engine).await,
        _ => return None,
    })
}

/// Whether Karma runs on this Cell (K8): the roster's answer, or why it could not be asked.
async fn execution(engine: &engine::Engine) -> J {
    let data = match read(engine, Action::RosterStatus).await {
        Ok(data) => {
            let k = data.get("karma").cloned().unwrap_or(J::Null);
            let failure = k.get("runtime_failure").cloned().unwrap_or(J::Null);
            json!({ "executing": k.get("executing") == Some(&J::Bool(true)), "reason": k.get("reason").and_then(J::as_str), "failure": failure.get("message").and_then(J::as_str), "retrying": failure.get("retrying") == Some(&J::Bool(true)) })
        }
        Err(e) => json!({ "error": e }),
    };
    json!({ "uid": "life:karma-execution", "life_data": data })
}

/// The Transfers and the acting Person, as the rule language's Transfer elements read them.
async fn transfers(engine: &engine::Engine) -> (Vec<J>, Option<String>) {
    let rows = protein_rows(engine, json!({ "source": "transfer", "fields": ["uid", "slug", "head", "parties", "promises", "karma_state"] })).await.unwrap_or_default();
    let acting = rows
        .iter()
        .find(|r| text(r, "kind") == "transfer_context")
        .and_then(|r| r.get("acting_person"))
        .and_then(J::as_str)
        .map(str::to_string);
    (
        rows.into_iter()
            .filter(|r| text(r, "kind") != "transfer_context")
            .collect(),
        acting,
    )
}

/// The scheduled changes (K71–K73), each with the draft that edits it, and a new schedule's draft
/// with the Transfer consequences the acting Person may schedule (K78).
async fn schedule_rows(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let data = read(engine, Action::InspectKarmaSchedules { schedule: None }).await?;
    let mut out: Vec<J> = data
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(schedule_row)
        .collect();
    let (rows, acting) = transfers(engine).await;
    let names = model::transfers::Labels::new(&rows);
    let templates: Vec<J> =
        model::transfers::elements(RuleFieldKind::Consequence, &rows, acting.as_deref())
            .into_iter()
            .map(|e| json!({ "label": names.label(&e), "text": e }))
            .collect();
    out.push(json!({ "uid": "life:schedule-new", "life_data": { "new": serde_json::to_value(model::schedules::Draft::default()).unwrap_or(J::Null), "templates": templates } }));
    Ok(out)
}

fn schedule_row(s: &J) -> Option<J> {
    let uid = s.get("uid")?.as_str()?;
    let boundaries: Vec<J> = s
        .get("boundaries")
        .and_then(J::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|b| {
            let status = b.get("status").and_then(J::as_str).unwrap_or("unknown");
            json!({
                "uid": b.get("uid").and_then(J::as_str),
                "purpose": b.get("input").and_then(|i| i.get("purpose")).and_then(J::as_str).unwrap_or("change"),
                "at": b.get("intended_at_ms").and_then(J::as_i64).and_then(rfc3339_ms),
                "status": status,
                "reason": b.get("reason").and_then(J::as_str),
                "rule": b.get("rule").and_then(J::as_str).map(id_text),
                "retry": b.get("current") == Some(&J::Bool(true)) && matches!(status, "failed" | "blocked") && b.get("uid").is_some_and(J::is_string),
            })
        })
        .collect();
    let mut data = json!({ "name": s.get("name").and_then(J::as_str).unwrap_or("Schedule"), "revision": s.get("revision").and_then(J::as_i64).unwrap_or(0), "cancelled": s.get("cancelled") == Some(&J::Bool(true)), "boundaries": boundaries });
    match model::schedules::Draft::from_value(s)
        .and_then(|d| serde_json::to_value(d).map_err(|e| e.to_string()))
    {
        Ok(draft) => data["edit"] = draft,
        Err(why) => data["edit_error"] = J::String(why),
    }
    Some(json!({ "uid": uid, "life_data": data }))
}

/// The saved commands with their last runs (K100).
async fn command_rows(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let data = read(engine, Action::InspectKarmaCommands).await?;
    Ok(data
        .get("commands")
        .and_then(J::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(command_row)
        .collect())
}

fn command_row(c: &J) -> Option<J> {
    let uid = c.get("uid")?.as_str()?;
    let configuration = c.get("configuration").cloned().unwrap_or(J::Null);
    let history: Vec<J> = c
        .get("history")
        .and_then(J::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|run| {
            let said = ["error", "value", "stdout"].iter().find_map(|k| run.get(*k).and_then(J::as_str)).unwrap_or("");
            json!({ "at": text(run, "at"), "status": text(run, "status"), "text": said, "stderr": text(run, "stderr") })
        })
        .collect();
    Some(json!({
        "uid": uid,
        "slug": c.get("slug").and_then(J::as_str),
        "head": c.get("head").and_then(J::as_str),
        "life_data": {
            "uid": uid,
            "revision": c.get("revision").and_then(J::as_i64).unwrap_or(0),
            "shell": text(&configuration, "kind") == "shell",
            "script": configuration.get("script").and_then(J::as_str),
            "program": configuration.get("program").and_then(J::as_str),
            "arguments": configuration.get("arguments").filter(|a| a.is_array()),
            "host": c.get("host").and_then(J::as_str),
            "unlimited": c.get("unlimited") == Some(&J::Bool(true)),
            "sample": c.get("sample").and_then(J::as_str),
            "latest_numeric": c.get("latest_numeric"),
            "history": history,
        },
    }))
}

/// The devices (K110), and the server's identity with the Signals' stream settings.
async fn device_rows(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let data = read(
        engine,
        Action::SignalEndpoints {
            request: engine::signal_endpoints::Request::Inspect,
        },
    )
    .await?;
    let endpoints = serde_json::from_value::<Vec<store::signal_endpoints::Endpoint>>(
        data.get("endpoints").cloned().unwrap_or(J::Null),
    )
    .map_err(|_| "Could not read device access; refresh to retry".to_string())?;
    let now = chrono::Utc::now().timestamp();
    let mut out: Vec<J> = endpoints.iter().map(|e| device_row(e, now)).collect();
    out.push(json!({ "uid": "life:signal-audience", "life_data": { "audience": text(&data, "audience"), "streams": data.get("streams").cloned().unwrap_or(J::Null) } }));
    Ok(out)
}

/// One device's row; `now` in Unix seconds.
pub fn device_row(e: &store::signal_endpoints::Endpoint, now: i64) -> J {
    json!({
        "uid": e.uid,
        "life_data": {
            "name": e.name,
            "revision": e.revision,
            "uid": e.uid,
            "public_key": e.public_key,
            "signal_uid": e.signal_uid,
            "signal_id": id_text(&e.signal_uid),
            "enabled": e.enabled,
            "expired": e.expires_at <= now,
            "credential_epoch": e.credential_epoch,
            "cooldown_seconds": e.cooldown_seconds,
            "minimum": e.minimum,
            "maximum": e.maximum,
            "expires_at": chrono::DateTime::from_timestamp(e.expires_at, 0).map(|at| at.to_rfc3339()).unwrap_or_default(),
            "last_sequence": e.last_sequence,
            "last_received": e.last_received_at.and_then(rfc3339_ms),
        },
    })
}

/// What suggestions and names read of the Cell, kept a moment: a keystroke asks again, and the
/// lists are the same for a whole word.
struct Lists {
    at: Instant,
    rules: Arc<Vec<model::Rule>>,
    records: Arc<Vec<J>>,
    frequencies: Arc<Vec<J>>,
    transfers: Arc<Vec<J>>,
    acting: Option<String>,
}

/// How long the lists stand before they are read again.
const LISTS_FOR: Duration = Duration::from_secs(1);
static LISTS: Mutex<Option<Arc<Lists>>> = Mutex::new(None);

async fn rules(engine: &engine::Engine) -> Vec<model::Rule> {
    protein_rows(engine, json!({ "source": "karma_rule" }))
        .await
        .unwrap_or_default()
        .iter()
        .filter_map(|r| serde_json::from_value::<model::Rule>(r.clone()).ok())
        .collect()
}

async fn lists(engine: &engine::Engine) -> Arc<Lists> {
    if let Some(l) = LISTS
        .lock()
        .ok()
        .and_then(|l| l.clone())
        .filter(|l| l.at.elapsed() < LISTS_FOR)
    {
        return l;
    }
    let records = protein_rows(engine, json!({ "source": "record", "fields": ["uid", "slug", "head", "quantity", "numeric_extensions"], "include": { "numeric_extensions": true } })).await.unwrap_or_default();
    let frequencies = protein_rows(engine, json!({ "source": "frequency" }))
        .await
        .unwrap_or_default();
    let (transfers, acting) = transfers(engine).await;
    let l = Arc::new(Lists {
        at: Instant::now(),
        rules: Arc::new(rules(engine).await),
        records: Arc::new(records),
        frequencies: Arc::new(frequencies),
        transfers: Arc::new(transfers),
        acting,
    });
    if let Ok(mut slot) = LISTS.lock() {
        *slot = Some(Arc::clone(&l));
    }
    l
}

/// The suggestions for a field (K36–K42): up to 12 shared fields to link, 16 elements and 16
/// Transfer entries for the text before the caret.
fn suggestions(l: &Lists, kind: RuleFieldKind, before: &str) -> J {
    let mut found = model::suggestions(kind, before, &l.rules, &l.records, &l.frequencies);
    let tail = model::suggestion_tail(before);
    let names = model::transfers::Labels::new(&l.transfers);
    found.extend(
        model::transfers::elements(kind, &l.transfers, l.acting.as_deref())
            .into_iter()
            .filter(|e| {
                e.to_lowercase().contains(&tail) || names.label(e).to_lowercase().contains(&tail)
            })
            .take(16)
            .map(model::Suggestion::Element),
    );
    let entries: Vec<J> = found
        .into_iter()
        .map(|s| match s {
            model::Suggestion::Shared(field) => json!({ "label": format!("Link · {}", field.source), "text": field.source, "link": [field.uid, field.revision] }),
            model::Suggestion::Element(element) => json!({ "label": names.label(&model::element_label(&element, &l.records)), "text": element }),
        })
        .collect();
    json!({ "entries": entries })
}

/// A Frequency's next beat in the device's time (K46): "2026-09-20 09:00:00 -03:00".
fn beat_text(next_at_ms: i64) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(next_at_ms).map(|d| {
        d.with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S %:z")
            .to_string()
    })
}

/// What the tokens of a rule's field name (K46, K47, K49): each read from the Record the rule
/// bound it to, a consequence's from the rule's target.
async fn names(engine: &engine::Engine, rule: Option<&str>, form: &J) -> J {
    let field = form.get("field").and_then(J::as_u64).unwrap_or(0);
    let rule = match rule {
        Some(uid) => rules(engine).await.into_iter().find(|r| r.uid == uid),
        None => None,
    };
    let frequencies = protein_rows(engine, json!({ "source": "frequency" }))
        .await
        .unwrap_or_default();
    let mut out = Vec::new();
    for token in form
        .get("tokens")
        .and_then(J::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(J::as_str)
        .take(hint::MAX_READINGS)
    {
        let slug = token.trim_start_matches('@');
        let bound = rule.as_ref().and_then(|r| {
            if field == 2 {
                (!r.record.is_empty()).then(|| r.record.clone())
            } else {
                r.bindings
                    .iter()
                    .find(|b| b.authored == slug)
                    .map(|b| b.target.as_str().to_string())
            }
        });
        let name = bound.as_deref().unwrap_or(slug);
        if let Some(f) = frequencies
            .iter()
            .find(|f| text(f, "uid") == name || text(f, "slug") == name)
        {
            let next = f.get("next_at_ms").and_then(J::as_i64);
            out.push(json!({ "kind": "frequency", "next_at_ms": next, "next": next.and_then(beat_text), "status": f.get("status").and_then(J::as_str).unwrap_or("inactive") }));
            continue;
        }
        let by = if name.starts_with("r_") {
            json!({ "uid_eq": name })
        } else {
            json!({ "slug_eq": name })
        };
        let found = protein_rows(engine, json!({ "source": "record", "where": [by], "fields": ["uid", "slug", "head", "quantity"], "limit": 1 })).await.unwrap_or_default();
        out.push(match found.first() {
            Some(r) => json!({ "kind": "record", "head": r.get("head").and_then(J::as_str).filter(|h| !h.is_empty()).unwrap_or(name), "quantity": r.get("quantity").and_then(J::as_str) }),
            None => json!({ "kind": "unavailable" }),
        });
    }
    json!({ "names": out })
}

/// A reading's source as the rule bound it (K49): each token replaced by the Record the rule's
/// saved bindings give it.
pub async fn bound(engine: &engine::Engine, rule: &str, source: &str) -> String {
    match rules(engine).await.into_iter().find(|r| r.uid == rule) {
        Some(r) => model::bound_reading(&r, source),
        None => source.to_string(),
    }
}

fn quantity(v: &J) -> String {
    serde_json::from_value::<nucleus::DecimalValue>(v.clone())
        .map_or_else(|_| "unavailable".into(), |q| q.to_string())
}

/// A rule's applications as lines (K68), newest first as the Cell lists them.
pub fn history_lines(data: &J) -> J {
    let apps: Vec<J> = data
        .get("applications")
        .and_then(J::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|a| {
            let evidence = a.get("evidence").cloned().unwrap_or(J::Null);
            let evaluation = evidence.get("evaluation").cloned().unwrap_or(J::Null);
            let mut lines = vec![format!(
                "{} · revision {} · {}",
                text(a, "at"),
                a.get("revision").unwrap_or(&J::Null),
                a.get("status").and_then(J::as_str).unwrap_or("unavailable")
            )];
            if let Some(source) = evidence.get("source").and_then(J::as_str) {
                lines.push(format!("Condition: {source}"));
            }
            for r in evaluation
                .get("readings")
                .and_then(J::as_array)
                .map_or(&[][..], Vec::as_slice)
            {
                let value = r.get("error").and_then(J::as_str).map_or_else(
                    || quantity(r.get("value").unwrap_or(&J::Null)),
                    str::to_string,
                );
                lines.push(format!(
                    "{}(@{}) = {value}",
                    r.get("function").and_then(J::as_str).unwrap_or("reading"),
                    text(r, "reference")
                ));
            }
            if evaluation.get("computed").is_some_and(|c| !c.is_null()) {
                let passed = evaluation.get("gate_passed") == Some(&J::Bool(true));
                lines.push(format!(
                    "Computed {} · Threshold {} · carried {}",
                    quantity(&evaluation["computed"]),
                    if passed { "passed" } else { "blocked" },
                    quantity(evaluation.get("carried").unwrap_or(&J::Null))
                ));
            }
            if let Some(reason) = a
                .get("reason")
                .and_then(J::as_str)
                .or_else(|| a.get("unavailable").and_then(J::as_str))
            {
                lines.push(reason.to_string());
            }
            for e in a
                .get("effects")
                .and_then(J::as_array)
                .map_or(&[][..], Vec::as_slice)
            {
                lines.push(format!(
                    "Consequence {} · attempt {} · {}",
                    e.get("position").unwrap_or(&J::Null),
                    e.get("attempt").unwrap_or(&J::Null),
                    e.get("status").and_then(J::as_str).unwrap_or("unavailable")
                ));
                if let Some(reason) = e.get("reason").and_then(J::as_str) {
                    lines.push(reason.to_string());
                }
            }
            J::from(lines)
        })
        .collect();
    json!({ "applications": apps })
}

/// The installed time-zone rules that resolve a local date (K77), each as the date a draft holds.
async fn resolve(engine: &engine::Engine, form: &J) -> Result<J, Arc<str>> {
    use model::schedules::{DateDraft, DateKind};
    use nucleus::karma::scheduled_change::DateInput;
    let draft = DateDraft {
        kind: DateKind::Local,
        value: text(form, "date").to_string(),
        timezone: text(form, "timezone").to_string(),
        gap: serde_json::from_value(form.get("gap").cloned().unwrap_or(J::Null)).map_err(failed)?,
        fold: serde_json::from_value(form.get("fold").cloned().unwrap_or(J::Null))
            .map_err(failed)?,
        ..DateDraft::default()
    };
    let DateInput::Local {
        date,
        timezone,
        gap,
        fold,
        ..
    } = draft.input().map_err(failed)?
    else {
        return Ok(json!({ "choices": [] }));
    };
    let data = read(
        engine,
        Action::PreviewKarmaScheduleDates {
            date,
            timezone,
            gap,
            fold,
        },
    )
    .await
    .map_err(failed)?;
    let choices: Vec<J> = data
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(|c| {
            let input = serde_json::from_value::<DateInput>(c.get("date")?.clone()).ok()?;
            let at = c.get("at_ms").and_then(J::as_i64).and_then(rfc3339_ms).unwrap_or_else(|| "Unknown date".into());
            Some(json!({ "label": format!("Use {at} · timezone rules {}", text(c, "rules")), "date": serde_json::to_value(DateDraft::from_input(&input)).ok()? }))
        })
        .collect();
    Ok(json!({ "choices": choices }))
}

/// The Cell's answer to question `what` about `record`; `None`: not one of Karma's.
pub async fn answer(
    engine: &engine::Engine,
    what: &str,
    form: &J,
    record: Option<&str>,
) -> Option<Result<J, Arc<str>>> {
    Some(match what {
        w if w == suggest::SUGGEST => {
            let kind = RuleFieldKind::ALL
                .get(form.get("kind").and_then(J::as_u64).unwrap_or(0) as usize)
                .copied()
                .unwrap_or(RuleFieldKind::Condition);
            Ok(suggestions(&*lists(engine).await, kind, text(form, "text")))
        }
        w if w == hint::NAMES => Ok(names(engine, record, form).await),
        w if w == history::HISTORY => match record {
            Some(rule) => {
                let limit = form
                    .get("limit")
                    .and_then(J::as_u64)
                    .map_or(10, |l| l.clamp(1, 100) as u32);
                read(
                    engine,
                    Action::InspectKarmaRuleHistory {
                        rule: rule.to_string(),
                        limit,
                    },
                )
                .await
                .map(|data| {
                    if data.is_null() {
                        J::Null
                    } else {
                        history_lines(&data)
                    }
                })
                .map_err(failed)
            }
            None => Err(Arc::from("Rule not found")),
        },
        w if w == schedules::RESOLVE => resolve(engine, form).await,
        w if w == ailuros::ISSUE => match record {
            Some(endpoint) => {
                let request = engine::signal_endpoints::Request::IssueToken {
                    endpoint: endpoint.to_string(),
                    expected_revision: form.get("revision").and_then(J::as_i64).unwrap_or(0),
                };
                read(engine, Action::SignalEndpoints { request }).await.map(|data| json!({ "token": data.get("issued_token").and_then(|t| t.get("token")).and_then(J::as_str) })).map_err(failed)
            }
            None => Err(Arc::from("Choose a device first")),
        },
        _ => return None,
    })
}

/// The engine action of change `what` on `record`; `None`: not one of Karma's.
pub fn change(what: &str, form: &J, record: Option<String>) -> Option<Result<Action, String>> {
    let request_id = || nucleus::new_uid("op");
    let revision = || form.get("revision").and_then(J::as_i64);
    let flag = |key: &str| form.get(key) == Some(&J::Bool(true));
    Some(match what {
        w if w == schedules::SAVE => {
            serde_json::from_value::<model::schedules::Draft>(form.clone())
                .map_err(|_| "Enter a schedule name and valid fields".to_string())
                .and_then(|draft| {
                    let boundaries = draft.inputs()?;
                    Ok(Action::SaveKarmaSchedule {
                        schedule: draft.uid.clone(),
                        expected_revision: draft.revision,
                        name: draft.name.clone(),
                        boundaries,
                        request_id: request_id(),
                    })
                })
        }
        w if w == schedules::CANCEL => match (record, revision()) {
            (Some(schedule), Some(expected_revision)) => Ok(Action::CancelKarmaSchedule {
                schedule,
                expected_revision,
                request_id: request_id(),
            }),
            _ => Err("Schedule not found".into()),
        },
        w if w == schedules::RETRY => {
            match (record, revision(), form.get("boundary").and_then(J::as_str)) {
                (Some(schedule), Some(expected_revision), Some(boundary)) => {
                    Ok(Action::RetryKarmaSchedule {
                        schedule,
                        expected_revision,
                        boundary: boundary.to_string(),
                        request_id: request_id(),
                    })
                }
                _ => Err("Current boundary not found".into()),
            }
        }
        w if w == commands::SAVE => {
            let configuration = if flag("shell") {
                Ok(nucleus::command::Command::Shell {
                    script: text(form, "script").to_string(),
                })
            } else {
                serde_json::from_str(text(form, "arguments"))
                    .map(|arguments| nucleus::command::Command::Process {
                        program: text(form, "script").to_string(),
                        arguments,
                    })
                    .map_err(|e| format!("Arguments must be a JSON list of strings: {e}"))
            };
            configuration.map(|configuration| Action::SaveKarmaCommand {
                target: record,
                expected_revision: revision(),
                slug: text(form, "slug").to_string(),
                head: text(form, "head").to_string(),
                configuration,
                host: Some(text(form, "host"))
                    .filter(|h| !h.is_empty())
                    .map(str::to_string),
                unlimited: flag("unlimited"),
            })
        }
        w if w == commands::RUN => match record {
            Some(command) => Ok(Action::RunKarmaCommand {
                command,
                request_id: nucleus::new_uid("command-run"),
                numeric: flag("numeric"),
            }),
            None => Err("Command was deleted".into()),
        },
        w if w == ailuros::SAVE => match form.get("cooldown_seconds").and_then(J::as_i64) {
            Some(cooldown_seconds) => Ok(Action::SignalEndpoints {
                request: engine::signal_endpoints::Request::Save {
                    endpoint: record,
                    expected_revision: revision(),
                    name: text(form, "name").to_string(),
                    public_key: text(form, "public_key").to_string(),
                    signal_slug: text(form, "signal_slug").to_string(),
                    enabled: flag("enabled"),
                    cooldown_seconds,
                    minimum: text(form, "minimum").to_string(),
                    maximum: text(form, "maximum").to_string(),
                    expires_at: text(form, "expires_at").to_string(),
                },
            }),
            None => Err("Cooldown must be an integer number of seconds".into()),
        },
        w if w == ailuros::ENABLE => match (record, revision()) {
            (Some(endpoint), Some(expected_revision)) => Ok(Action::SignalEndpoints {
                request: engine::signal_endpoints::Request::SetEnabled {
                    endpoint,
                    expected_revision,
                    enabled: flag("enabled"),
                },
            }),
            _ => Err("Choose a device first".into()),
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_history_is_written_as_lines_with_the_cells_numbers() {
        let data = json!({"applications":[
            {"at":"2030-01-01","revision":3,"status":"blocked","evidence":{"source":"@stock * 2","evaluation":{"computed":{"value":"4","scale":0},"gate_passed":false,"carried":null,"readings":[{"function":"quantity","reference":"r_stock","value":{"value":"2","scale":0}}]}}},
            {"revision":4,"status":"failed","reason":"price is unavailable","evidence":{"evaluation":{"readings":[{"function":"extension","reference":"r_stock","error":"missing property"}]}},"effects":[{"position":0,"attempt":2,"status":"failed","reason":"refused"}]}
        ]});
        let v = history_lines(&data);
        let first: Vec<&str> = v["applications"][0]
            .as_array()
            .map(|l| l.iter().filter_map(J::as_str).collect())
            .unwrap_or_default();
        assert_eq!(first[0], "2030-01-01 · revision 3 · blocked");
        assert_eq!(first[1], "Condition: @stock * 2");
        assert_eq!(first[2], "quantity(@r_stock) = 2");
        assert!(
            first[3].starts_with("Computed 4 · Threshold blocked"),
            "{}",
            first[3]
        );
        let second: Vec<&str> = v["applications"][1]
            .as_array()
            .map(|l| l.iter().filter_map(J::as_str).collect())
            .unwrap_or_default();
        assert_eq!(
            second,
            [
                " · revision 4 · failed",
                "extension(@r_stock) = missing property",
                "price is unavailable",
                "Consequence 0 · attempt 2 · failed",
                "refused"
            ]
        );
    }

    #[test]
    fn schedules_commands_and_devices_become_rows() {
        let s = schedule_row(&json!({"uid":"s_1","name":"Winter","revision":2,"cancelled":false,"boundaries":[{"uid":"b_1","input":{"purpose":"start"},"intended_at_ms":0,"status":"failed","reason":"no price","rule":"k_1","current":true}]})).expect("a row");
        assert_eq!(
            (
                s["life_data"]["name"].as_str(),
                s["life_data"]["revision"].as_i64()
            ),
            (Some("Winter"), Some(2))
        );
        let b = &s["life_data"]["boundaries"][0];
        assert_eq!(
            (
                b["purpose"].as_str(),
                b["at"].as_str(),
                b["retry"].as_bool(),
                b["rule"].as_str()
            ),
            (
                Some("start"),
                Some("1970-01-01T00:00:00+00:00"),
                Some(true),
                Some(id_text("k_1").as_str())
            )
        );
        assert!(
            s["life_data"]["edit_error"].is_string(),
            "a boundary without its input cannot be edited"
        );
        let c = command_row(&json!({"uid":"r_c","slug":"practice-number","head":"A fixed practice number","revision":1,"configuration":{"kind":"shell","script":"printf '7\\n'"},"unlimited":false,"sample":"7","history":[{"at":"t","status":"completed","value":"7","stdout":"7\n","stderr":""}]})).expect("a row");
        assert_eq!(
            (
                c["life_data"]["shell"].as_bool(),
                c["life_data"]["history"][0]["text"].as_str()
            ),
            (Some(true), Some("7"))
        );
    }

    #[test]
    fn changes_become_the_cells_actions() {
        assert!(matches!(
            change(
                schedules::CANCEL,
                &json!({"revision": 4}),
                Some("s_1".into())
            ),
            Some(Ok(Action::CancelKarmaSchedule {
                expected_revision: 4,
                ..
            }))
        ));
        assert!(matches!(
            change(schedules::CANCEL, &json!({"revision": 4}), None),
            Some(Err(_))
        ));
        let save = json!({"revision": null, "slug": "practice-number", "head": "A fixed practice number", "shell": true, "script": "printf '7\\n'", "arguments": "[]", "host": "", "unlimited": false});
        assert!(matches!(
            change(commands::SAVE, &save, None),
            Some(Ok(Action::SaveKarmaCommand {
                target: None,
                host: None,
                unlimited: false,
                configuration: nucleus::command::Command::Shell { .. },
                ..
            }))
        ));
        let bad = json!({"shell": false, "script": "echo", "arguments": "not json"});
        assert!(
            matches!(change(commands::SAVE, &bad, None), Some(Err(e)) if e.starts_with("Arguments must be a JSON list of strings: "))
        );
        assert!(matches!(
            change(commands::RUN, &json!({"numeric": true}), Some("r_c".into())),
            Some(Ok(Action::RunKarmaCommand { numeric: true, .. }))
        ));
        assert!(matches!(
            change(ailuros::SAVE, &json!({"cooldown_seconds": "x"}), None),
            Some(Err(_))
        ));
        assert!(
            change("frequency.save", &json!({}), None).is_none(),
            "another component's change"
        );
    }
}
