use super::*;
use lince_presentation_models::transfers as model;
use model::Form;
use ui::transfer::Command;
mod outcomes;
mod receipts;
fn encoded(mut f: Form) -> Result<Value, String> {
    if f.step.is_some() {
        model::fields::composer_fields(&mut f);
    }
    let mut data = serde_json::to_value(&f).map_err(strerr)?;
    if f.step == Some(4) {
        data["summary"] = model::review_draft(&f);
    }
    Ok(data)
}
pub(super) async fn snapshot(cell: &CellRuntime) -> Result<Value, String> {
    let mut rows = signed_query(cell, json!({"source":"transfer"})).await?;
    let ctx = rows
        .iter()
        .position(|r| r["kind"] == "transfer_context")
        .map(|i| rows.remove(i))
        .ok_or("Transfer viewer is unavailable")?;
    Ok(
        json!({"context":ctx,"transfers":rows,"presets":model::PRESETS.iter().chain(model::workflows::ACTIVITIES.iter()).collect::<Vec<_>>()}),
    )
}
fn current<'a>(data: &'a Value, id: &str) -> Result<&'a Value, String> {
    data["transfers"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["uid"] == id))
        .ok_or_else(|| "Transfer is no longer available".into())
}
fn scoped_action(payload: &Value) -> Result<Action, String> {
    let key = payload["action"]
        .as_str()
        .ok_or("Transfer action unavailable")?;
    let allowed = matches!(
        key,
        "accept-transfer-invitation"
            | "activate-transfer-occurrence"
            | "address-transfer-invitation"
            | "adopt-transfer-draft"
            | "apply-transfer-application"
            | "assign-transfer-agreement-level"
            | "claim-open-transfer-promise"
            | "compensate-transfer-occurrence-settlement"
            | "complete-transfer-occurrence-claims-bulk"
            | "counteroffer-transfer"
            | "create-reversing-transfer-draft"
            | "create-transfer-draft"
            | "create-transfer-message"
            | "create-transfer-remainder-draft"
            | "create-transfer-thread"
            | "discard-transfer-draft"
            | "propose-transfer-cancellation"
            | "propose-transfer-loan-extension"
            | "record-journey-progress"
            | "record-transfer-outcome"
            | "reject-transfer-invitation"
            | "reopen-transfer-invitation"
            | "reopen-transfer-promise"
            | "revise-transfer-draft"
            | "set-transfer-agreement-level"
            | "set-transfer-occurrence-application-formula"
            | "set-transfer-occurrence-claim"
            | "set-transfer-occurrence-dispute"
            | "set-transfer-private-application-policy"
            | "settle-transfer-occurrence"
            | "transfer-receipt"
            | "withdraw-transfer-invitation"
            | "configure-transfer-delivery"
            | "designate-transfer-executor"
            | "set-transfer-delivery-mode"
            | "enqueue-transfer-delivery"
            | "retry-transfer-delivery"
            | "revoke-transfer-delivery"
            | "refresh-transfer-delivery"
            | "compensate-transfer-application"
            | "apply-transfer-cancellation"
            | "set-record-stock-limit"
            | "set-transfer-child-requirement"
            | "begin-transfer-settlement"
    ) || key == "identity"
        && matches!(
            payload["request"]["kind"].as_str(),
            Some("person_keys" | "preview_person_key" | "accept_person_key")
        )
        || key == "trust-analysis" && payload["request"]["kind"] == "match_suppliers";
    if !allowed {
        return Err("This action is outside the transfer editor".into());
    }
    serde_json::from_value(payload.clone()).map_err(strerr)
}
pub(super) async fn execute(cell: &CellRuntime, cmd: Command) -> Result<Value, String> {
    match cmd {
        Command::Audience {
            source,
            person,
            revision,
            op,
        } => audience(cell, source, person, revision, op).await,
        Command::Karma { record, person, op } => karma(cell, record, person, op).await,
        Command::Compose { person, preset } => encoded(model::composer(&person, &preset)),
        Command::Forms {
            person,
            record,
            discussion,
        } => {
            let snap = snapshot(cell).await?;
            let row = current(&snap, &record)?;
            let mut forms = model::actions::lifecycle_forms(row, &person);
            forms.extend(model::actions::outcome_forms(row, &person));
            for (level, cap, title) in [
                (1, "review", "Checked · ready to agree"),
                (2, "commit", "Agree"),
            ] {
                if model::array(row, "parties").iter().any(|party| {
                    party["actor"] == person
                        && model::capability(party, cap)
                        && party["level"].as_u64().unwrap_or(0) < level
                }) {
                    let mut action =
                        model::actions::action_base(row, "set-transfer-agreement-level", &person);
                    action["level"] = json!(level);
                    let mut form = Form::action(title, action);
                    form.transfer = Some(record.clone());
                    form.revision = row["revision"].as_u64();
                    forms.push(form);
                }
            }
            let request = |party: Option<&str>| {
                receipts::action_form(
                    &person,
                    "Prepare original participation request",
                    json!({"kind":"prepare_participation","transfer":record,"expected_revision":row["revision"],"party":party}),
                )
            };
            forms.push(request(None));
            for party in model::array(row, "parties") {
                if let Some(uid) = party["uid"].as_str() {
                    forms.push(request(Some(uid)));
                }
            }
            if forms
                .iter()
                .any(|form| form.data["action"] == "activate-transfer-occurrence")
            {
                let list = json!({"action":"transfer-receipt","person":person,"request_id":nucleus::new_uid("request"),"request":{"kind":"list"}});
                if let Ok(list) = act(cell, scoped_action(&list)?).await {
                    let authorities = model::array(&list["receipt_list"], "entries")
                        .iter()
                        .filter(|e| !e["participation"].is_null())
                        .filter_map(|e| {
                            Some((
                                e["record"].as_str()?.to_owned(),
                                format!("{} · {}", e["participation"]["organ"], e["record"]),
                            ))
                        })
                        .collect::<Vec<_>>();
                    for f in forms
                        .iter_mut()
                        .filter(|f| f.data["action"] == "activate-transfer-occurrence")
                    {
                        f.field(
                            "/original_authorities",
                            "Original participation approvals",
                            model::FieldKind::Selections(authorities.clone()),
                        );
                    }
                }
            }
            forms.extend(model::transport::journey_forms(row, &person));
            forms.extend(model::transport::parts(row, &person));
            if model::capability(row, "edit") || row["status"] == "draft" {
                forms.push(model::edit(row, false, &person));
            }
            if model::capability(row, "counteroffer") {
                forms.push(model::edit(row, true, &person));
            }
            forms.push(model::matching::form(
                row,
                &person,
                snap["transfers"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                &snap["context"],
            ));
            if model::capability(row, "create_thread") {
                let mut action =
                    model::actions::action_base(row, "create-transfer-thread", &person);
                action["head"] = json!("");
                let mut f = Form::action("New discussion", action);
                f.field("/head", "Discussion title", model::FieldKind::Text);
                forms.push(f);
            }
            for thread in model::array(row, "threads")
                .iter()
                .filter(|_| model::capability(row, "create_message"))
            {
                let mut action =
                    model::actions::action_base(row, "create-transfer-message", &person);
                action["thread"] = thread["uid"].clone();
                action["body"] = json!("");
                action["references"] = json!([]);
                if let Some(body) = discussion.as_ref().filter(|body| {
                    nucleus::simulation::sharing::Shared::parse(body)
                        .is_some_and(|s| s.transfer == record)
                }) {
                    let mut shared = action.clone();
                    shared["body"] = json!(body);
                    let mut f = Form::action(
                        &format!("Share prepared simulation in {}", model::title(thread)),
                        shared,
                    );
                    f.review = json!({"Thread":thread["head"],"Shared fields":body});
                    forms.push(f);
                }
                let mut f = Form::action(&format!("Reply in {}", model::title(thread)), action);
                f.field("/body", "Message", model::FieldKind::Text);
                f.field(
                    "/references",
                    "Referenced Records",
                    model::FieldKind::People,
                );
                forms.push(f);
            }
            for occurrence in model::array(row, "occurrences") {
                forms.extend(outcomes::forms(row, occurrence, &person));
                if model::capability(occurrence, "report_outcome") {
                    forms.push(receipts::prepare_form(row, occurrence, &person));
                }
            }
            Ok(Value::Array(
                forms.into_iter().map(encoded).collect::<Result<_, _>>()?,
            ))
        }
        Command::Pick { query: text, kind } => {
            let mut predicates = vec![json!({"text_contains":text})];
            if !matches!(kind.as_str(), "record" | "concept") {
                predicates.push(json!({"kind_eq":kind}));
            }
            let source = if kind == "concept" {
                "concept"
            } else {
                "record"
            };
            Ok(json!(
                query(cell, json!({"source":source,"where":predicates,"limit":40})).await?
            ))
        }
        Command::ResultForms { person, result } => Ok(Value::Array(
            receipts::choices(&person, &result)
                .into_iter()
                .map(encoded)
                .collect::<Result<_, _>>()?,
        )),
        Command::Edit { form, op } => {
            let mut f: Form = serde_json::from_value(form).map_err(strerr)?;
            f.commit_fields()?;
            match op.as_str() {
                "next" | "previous" => {
                    let current = f.step.ok_or("No wizard step")?;
                    f.step = Some(if op == "next" {
                        (current + 1).min(4)
                    } else {
                        current.saturating_sub(1)
                    });
                    model::bind_preset(&mut f);
                    encoded(f)
                }
                "promise" | "dependency" => {
                    let (key, append) = if op == "promise" {
                        (
                            "promises",
                            model::promise(f.data["creator"].as_str().unwrap_or("")),
                        )
                    } else {
                        ("dependencies", model::dependency())
                    };
                    let rows = f.data[key]
                        .as_array_mut()
                        .ok_or("Draft cannot be extended")?;
                    if rows.len() >= 128 {
                        return Err("Draft limit reached".into());
                    }
                    rows.push(append);
                    encoded(f)
                }
                "review_participation" => {
                    receipts::review_participation_form(&mut f)?;
                    encoded(f)
                }
                "submit" => {
                    if f.data["action"] == model::actions::RECEIVER_FORMULA && f.transfer.is_none()
                    {
                        return Err(
                            "Reopen the occurrence before saving a receiver formula.".into()
                        );
                    }
                    if let Some(uid) = &f.transfer {
                        let snap = snapshot(cell).await?;
                        let transfer = current(&snap, uid)?;
                        if f.data["action"] == model::actions::RECEIVER_FORMULA {
                            model::actions::check_receiver_formula(&f, transfer)?;
                        }
                        if transfer["revision"].as_u64() != f.revision {
                            return Err("The transfer changed. Reopen its current revision before submitting.".into());
                        }
                    }
                    let payload = f.payload()?;
                    let mut result = act(cell, scoped_action(&payload)?).await?;
                    if matches!(
                        payload["action"].as_str(),
                        Some("set-transfer-agreement-level" | "activate-transfer-occurrence")
                    ) {
                        let snap = snapshot(cell).await?;
                        let transfer = current(
                            &snap,
                            payload["transfer"].as_str().ok_or("Missing transfer")?,
                        )?;
                        let confirmed = if payload["action"] == "set-transfer-agreement-level" {
                            model::array(transfer, "parties").iter().any(|party| {
                                party["actor"] == payload["person"]
                                    && party["level"] == payload["level"]
                            })
                        } else {
                            model::array(transfer, "occurrences").iter().any(|row| {
                                !payload["promise"].is_null()
                                    && (row["promise"] == payload["promise"]
                                        || row["promise_uid"] == payload["promise"])
                            })
                        };
                        if !confirmed {
                            return Err("The requested transfer state was not confirmed".into());
                        }
                        if !result.is_object() {
                            result = json!({"result":result});
                        }
                        result["confirmed"] = json!(true);
                    }
                    Ok(result)
                }
                _ => Err("Unknown transfer editor action".into()),
            }
        }
        Command::ReceiptRead { source, person } => {
            granted(cell, &source, Mode::Read, Some(Scope::File))?;
            let bytes = cell
                .engine
                .fetch_bytes(
                    None,
                    &source,
                    (nucleus::transfer::receipt::MAX_BUNDLE_BYTES + 64) as u64,
                )
                .await
                .map_err(strerr)?;
            nucleus::transfer::receipt::Document::parse(
                &bytes,
                nucleus::execution::now().timestamp(),
            )?;
            let raw = std::str::from_utf8(&bytes).map_err(strerr)?;
            let mut f = receipts::action_form(
                &person,
                "Review signed receipt import",
                json!({"kind":"import","document":raw}),
            );
            f.review["Document"] = serde_json::from_str(raw).map_err(strerr)?;
            encoded(f)
        }
        Command::ReceiptSave {
            source,
            person,
            record,
            version,
            review,
        } => {
            granted(cell, &source, Mode::Create, Some(Scope::File))?;
            let request = match version {
                Some(version) => json!({"kind":"export_version","record":record,"version":version}),
                None => json!({"kind":"export","record":record}),
            };
            let result = act(
                cell,
                scoped_action(
                    &json!({"action":"transfer-receipt","person":person,"request":request}),
                )?,
            )
            .await?;
            let raw = result["receipt_export"]
                .as_str()
                .ok_or("Receipt export unavailable")?;
            if serde_json::from_str::<Value>(raw).map_err(strerr)? != review {
                return Err("Receipt changed. Review its current document first.".into());
            }
            nucleus::transfer::receipt::Document::parse(
                raw.as_bytes(),
                nucleus::execution::now().timestamp(),
            )?;
            match cell
                .engine
                .save_file(None, &source, raw.as_bytes().into(), None)
                .await
            {
                engine::file_grants::SaveOutcome::Accepted { .. } => Ok(Value::Null),
                engine::file_grants::SaveOutcome::Changed(e)
                | engine::file_grants::SaveOutcome::Failed(e)
                | engine::file_grants::SaveOutcome::Refused(e) => Err(e),
            }
        }
        Command::SettlementPreview { .. } | Command::BulkCompletionPreview { .. } => {
            Err("A transfer review is followed, not asked once".into())
        }
    }
}

pub(super) async fn preview(cell: &CellRuntime, cmd: Command, ctx: RunCtx) -> Outcome {
    let q = match cmd {
        Command::SettlementPreview {
            occurrence,
            quantity,
        } => {
            if !(quantity.is_finite() && quantity > 0.) {
                return Err("Enter a positive settlement quantity".into());
            }
            json!({"source":"transfer_settlement_preview","where":[{"uid_eq":occurrence},{"quantity_eq":quantity}]})
        }
        Command::BulkCompletionPreview {
            transfer,
            occurrences,
        } => {
            json!({"source":"transfer_bulk_completion_preview","where":[{"uid_eq":transfer},{"occurrence_in":occurrences}]})
        }
        _ => return Err("Unknown transfer review".into()),
    };
    let mut previous = None;
    loop {
        let changed = ctx.changed();
        let row = signed_query(cell, q.clone())
            .await?
            .into_iter()
            .next()
            .unwrap_or(Value::Null);
        if previous.as_ref() != Some(&row) {
            previous = Some(row.clone());
            ctx.progress(Progress {
                partial: Some(Reply::new(ui::Data(Arc::new(row)))),
                ..Default::default()
            });
        }
        tokio::select! {_=changed=>(),_=tokio::time::sleep(Duration::from_secs(5))=>()}
        if ctx.stopped() {
            return Ok(None);
        }
    }
}

async fn audience(
    cell: &CellRuntime,
    source: String,
    person: String,
    revision: u64,
    op: Value,
) -> Result<Value, String> {
    use nucleus::visibility::{Data, plan};
    if op.is_null() {
        let definition = plan::Definition {
            uid: nucleus::new_uid("r"),
            projection_uid: nucleus::new_uid("r"),
            controller_uid: person.clone(),
            source_uid: source.clone(),
            source_revision: revision,
            projection: nucleus::social::PostDraft {
                title: "Request".into(),
                ..Default::default()
            },
            stages: vec![plan::Stage {
                after_ms: 0,
                include: vec![],
            }],
            exclude: vec![],
            expires_at_ms: nucleus::execution::now().timestamp_millis() + 3_600_000,
        };
        let visibility = act(
            cell,
            Action::Visibility {
                request: nucleus::visibility::Command::Context {
                    record_uid: source.clone(),
                    data: Data::Record,
                },
            },
        )
        .await?;
        let saved = act(
            cell,
            Action::Audience {
                request: plan::Command::Inspect {
                    source_uid: source,
                    controller_uid: person,
                },
            },
        )
        .await?;
        return Ok(json!({"definition":definition,"visibility":visibility,"saved":saved}));
    }
    let cmd: plan::Command = serde_json::from_value(op).map_err(strerr)?;
    match &cmd {
        plan::Command::Enable { review, .. }
            if review.definition.source_uid != source
                || review.definition.source_revision != revision
                || review.definition.controller_uid != person =>
        {
            return Err("Review the current source and controller first".into());
        }
        plan::Command::Review { definition }
            if definition.source_uid != source
                || definition.source_revision != revision
                || definition.controller_uid != person =>
        {
            return Err("Audience definition does not match this Transfer".into());
        }
        _ => {}
    }
    act(cell, Action::Audience { request: cmd }).await
}
async fn karma(
    cell: &CellRuntime,
    record: String,
    person: String,
    op: Value,
) -> Result<Value, String> {
    let data = act(
        cell,
        Action::InspectTransferKarma {
            transfer: record.clone(),
            person: Some(person.clone()),
        },
    )
    .await?;
    if op.is_null() {
        return Ok(data);
    }
    if let Some(draft) = op["draft"].as_str() {
        use lince_presentation_models::karma::transfers::{Automation, automation};
        let snap = snapshot(cell).await?;
        let row = current(&snap, &record)?;
        let mode = match draft {
            "reopen" => Automation::Reopen,
            "repeat" => Automation::Repeat,
            _ => return Err("Unknown Transfer rule template".into()),
        };
        let d = automation(row, &person, mode)?;
        return Ok(
            json!({"new":[d.name,d.slug,d.fields[0].text,d.fields[1].text,d.fields[2].text],"edits":[]}),
        );
    }
    let rule = op["rule"].as_str().ok_or("Choose a linked Rule")?;
    let rev = op["revision"].as_i64().ok_or("Refresh the Rule revision")?;
    let paused = op["pause"].as_bool().ok_or("Unknown Rule operation")?;
    if !model::array(&data, "rules")
        .iter()
        .any(|r| r["uid"] == rule && r["revision"] == rev)
    {
        return Err("Rule changed or no longer belongs to the Transfer".into());
    }
    act(
        cell,
        Action::SetRecurrencePaused {
            recurrence: rule.into(),
            expected_revision: rev,
            request_id: nucleus::new_uid("request"),
            paused,
        },
    )
    .await?;
    let refreshed = act(
        cell,
        Action::InspectTransferKarma {
            transfer: record,
            person: Some(person),
        },
    )
    .await?;
    if !model::array(&refreshed, "rules").iter().any(|r| {
        r["uid"] == rule
            && (r["paused"].as_bool() == Some(paused)
                || r["state"]
                    .as_str()
                    .is_some_and(|state| (state == "paused") == paused))
    }) {
        return Err("Rule state was not confirmed".into());
    }
    Ok(refreshed)
}
