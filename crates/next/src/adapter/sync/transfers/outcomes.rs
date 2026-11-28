use super::*;
use model::{FieldKind,array,capability,text};
use nucleus::transfer::outcome::{Measure,Request,Role};
fn action_form, fn statement_form, fn previous_versions, fn render.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 130, 147, 153,
//   167, 237.
// - [review: §5 Panics] Resolve unwrap receivers and propagate or handle failure where reachable.
//   Sites unwrap (239).

use super::*;
use model::FieldKind;
use nucleus::transfer::outcome::{Measure, Request, Role};
use ui::{Command, button, row};

fn action_form(
    transfer: &Value,
    occurrence: &Value,
    person: &str,
    title: &str,
    request: Value,
) -> Form {
    let mut form = Form::action(
        title,
        json!({
            "action":"record-transfer-outcome",
            "occurrence":occurrence["uid"],
            "expected_revision":transfer["revision"],
            "person":person,
            "request":request,
        }),
    );
    form.transfer = transfer["uid"].as_str().map(str::to_owned);
    form.revision = transfer["revision"].as_u64();
    form.review = json!({
        "scope":"Private outcome Record, with access initially granted only to its author.",
        "effect":"This report does not confirm completion, settle the Transfer or change private Record quantities.",
        "history":"Corrections append a signed version. Previous statements remain available.",
    });
    form
}

pub(super) fn statement_form(
    transfer: &Value,
    occurrence: &Value,
    person: &str,
    title: &str,
    request: Request,
) -> Form {
    let mut form = action_form(transfer, occurrence, person, title, json!(request));
    form.field(
        "/request/amount",
        "Actual amount (exact decimal)",
        FieldKind::Text,
    );
    form
}

fn previous_versions<'a>(
    entries: &'a [Value],
    person: &str,
    kind: &str,
    measure: &Value,
) -> Vec<Option<&'a Value>> {
    let matches: Vec<_> = entries
        .iter()
        .filter(|entry| {
            let content = &entry["evidence"]["content"];
            let previous_measure = if kind == "need_binding" {
                &content["terms"]["measure"]
            } else {
                &content["measure"]
            };
            entry["superseded"] != true
                && entry["evidence"]["author"].as_str() == Some(person)
                && content["kind"] == kind
                && previous_measure == measure
        })
        .map(Some)
        .collect();
    if matches.is_empty() {
        vec![None]
    } else {
        matches
    }
}

pub(super) fn forms(transfer:&Value,occurrence:&Value,person:&str)->Vec<Form>{
    let mut forms=Vec::new();
    let history = &occurrence["outcomes"];
    let entries = array(history, "entries");
    let can_report = capability(occurrence, "report_outcome");
    let role = if occurrence["giver"].as_str() == Some(person) {
        Some(Role::Giver)
    } else if occurrence["receiver"].as_str() == Some(person) {
        Some(Role::Receiver)
    } else {
        None
    };
    if can_report && role == Some(Role::Receiver) {
        for option in array(occurrence, "need_outcome_options") {
            for previous in previous_versions(
                entries,
                person,
                "need_binding",
                &option["terms"]["measure"],
            ) {
                let request = json!({"kind":"bind_need","selection":option["terms"]["selection"],"expected_measure":option["terms"]["measure"],
                    "supersedes":previous.map(|entry| entry["evidence"]["record"].clone())});
                let mut form = action_form(
                    transfer,
                    occurrence,
                    person,
                    "Review requested outcome",
                    request,
                );
                form.review["requested"] = option["terms"].clone();
                form.review["previous_version"] = previous.cloned().unwrap_or(Value::Null);
                let suffix = previous
                    .map(|entry| format!(" · correct {}", text(&entry["evidence"], "record")))
                    .unwrap_or_default();
                form.title=format!("Bind Need · {}{suffix}",text(option,"label"));forms.push(form);
            }
        }
    }
    if can_report && let Some(role) = role {
        for option in array(occurrence, "outcome_measure_options") {
            let Ok(measure) = serde_json::from_value::<Measure>(option["measure"].clone()) else {
                continue;
            };
            for previous in previous_versions(entries, person, "statement", &option["measure"]) {
                let request = Request::State {
                    role,
                    measure: measure.clone(),
                    amount: "0".into(),
                    withdrawn: false,
                    need_binding: option["need_binding"].as_str().map(str::to_owned),
                    supersedes: previous
                        .and_then(|entry| entry["evidence"]["record"].as_str())
                        .map(str::to_owned),
                };
                let title = if role == Role::Receiver {
                    "Report received amount"
                } else {
                    "Report delivered amount"
                };
                let mut form = statement_form(transfer, occurrence, person, title, request);
                form.review["meaning"] = option.clone();
                form.review["previous_version"] = previous.cloned().unwrap_or(Value::Null);
                let suffix = previous
                    .map(|entry| format!(" · correct {}", text(&entry["evidence"], "record")))
                    .unwrap_or_default();
                form.title=format!("{title} · {}{suffix}",text(option,"label"));forms.push(form);
            }
        }
    }

    for entry in entries{
        let evidence=&entry["evidence"];let content=&evidence["content"];
        if can_report&&evidence["author"]==person&&content["kind"]=="statement"&&entry["superseded"]!=true&&content["withdrawn"]!=true{
            let mut request=content.clone();
            if let Some(obj)=request.as_object_mut(){obj.remove("quantity");}
            request["kind"]=json!("state");request["amount"]=json!("0");request["withdrawn"]=json!(true);request["supersedes"]=evidence["record"].clone();
            let mut f=action_form(transfer,occurrence,person,"Withdraw this report",request);f.review["previous_version"]=entry.clone();forms.push(f);
        }
    }
    forms
}
