//! Converts permitted Transfer projections into private simulation drafts.
use ::simulation::assumptions::TransferSource;
use lince_component_hosts::TransferSimulationRequest as Request;
use lince_spaces::simulation::Draft;
use serde_json::Value;

#[derive(serde::Serialize)]
struct Terms {
    loan: Option<::simulation::loans::Timing>,
    title: String,
    person: String,
    record: String,
    amount: String,
    hours: String,
    unit: String,
    incoming: bool,
    source: Option<TransferSource>,
}
pub(super) fn draft(request: Request) -> ::simulation::Result<Draft> {
    let now = nucleus::execution::now().timestamp_millis();
    match request {
        Request::Balance(balance) => prepare_balance(&balance, now),
        Request::Group { rows, root, person } => {
            prepare_balance(&group_balance(&rows, &root, &person)?, now)
        }
        Request::Promise {
            transfer,
            promise_uid,
            person,
            shared,
            assumption,
            loan,
        } => {
            let promises = transfer["promises"]
                .as_array()
                .ok_or("Transfer items unavailable")?;
            let promise = promises
                .iter()
                .find(|p| p["uid"] == promise_uid)
                .ok_or("The selected item is no longer available")?;
            let shared = shared
                .map(|s| {
                    nucleus::simulation::sharing::Shared::parse(&s)
                        .ok_or("Invalid shared simulation")
                })
                .transpose()?;
            if shared
                .as_ref()
                .is_some_and(|s| assumption >= s.assumptions.len())
            {
                return Err("Choose a shared assumption".into());
            }
            let mut draft = prepare(
                &transfer,
                promise,
                &person,
                shared.as_ref().map(|s| (s, assumption)),
                loan,
            )?;
            if let Some(shared) = shared {
                for (i, a) in shared
                    .assumptions
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != assumption)
                {
                    let other = promises
                        .iter()
                        .find(|p| p["uid"] == a.source.promise)
                        .ok_or("Shared Transfer item unavailable")?;
                    if other["giver"] == person || other["receiver"] == person {
                        draft.assumptions.extend(
                            prepare(&transfer, other, &person, Some((&shared, i)), false)?
                                .assumptions,
                        );
                    }
                }
            }
            Ok(draft)
        }
    }
}
fn prepare(
    transfer: &Value,
    promise: &Value,
    person: &str,
    shared: Option<(&nucleus::simulation::sharing::Shared, usize)>,
    loan_timing: bool,
) -> simulation::Result<Draft> {
    if person.is_empty() {
        return Err("Choose your Person first".into());
    }
    let field = |name: &str| promise[name].as_str().unwrap_or_default();
    let route = &promise["item"]["exchange"];
    let giver = promise["giver"].as_str().or(route["giver"].as_str());
    let receiver = promise["receiver"].as_str().or(route["receiver"].as_str());
    let incoming = if receiver == Some(person) {
        true
    } else if giver == Some(person) {
        false
    } else if giver.is_none() && receiver.is_none() && field("party") == person {
        promise["delta"]
            .as_f64()
            .ok_or("Quantity is not disclosed")?
            > 0.0
    } else {
        return Err("Choose an item where you give or receive".into());
    };
    let now = nucleus::execution::now().timestamp_millis();
    let mut scenario = simulation::fixtures::current_database(now);
    let mut source = transfer["uid"]
        .as_str()
        .zip(transfer["revision"].as_u64())
        .map(|(uid, revision)| {
            Ok::<_, simulation::Error>(TransferSource {
                transfer: uid.into(),
                revision,
                promise: field("uid").into(),
                exchange: promise["exchange"]
                    .as_str()
                    .or(route["uid"].as_str())
                    .ok_or("Choose an item with an exchange route")?
                    .into(),
                occurrence: None,
            })
        })
        .transpose()?;
    let mut amount = promise["delta"]
        .as_f64()
        .ok_or("Quantity is not disclosed")?
        .abs()
        .to_string();
    let mut hours = "24".to_string();
    if let Some((shared, index)) = shared {
        let assumption = shared
            .assumptions
            .get(index)
            .ok_or("Shared assumption unavailable")?;
        if source.as_ref().is_none_or(|source| {
            source.transfer != shared.transfer
                || source.revision != shared.revision
                || source.promise != assumption.source.promise
                || source.exchange != assumption.source.exchange
        }) {
            return Err(
                "Shared assumptions refer to different terms; review the current proposal".into(),
            );
        }
        source = Some(assumption.source.clone());
        amount = assumption.quantity.canonical();
        hours = (assumption.after_ms as f64 / 3_600_000.0).to_string();
        scenario.end_ms = now
            .checked_add(shared.duration_ms)
            .ok_or("Shared duration overflow")?;
    }
    let loan =
        if loan_timing && shared.is_none() && incoming && promise["accepted_loan"].is_object() {
            let accepted = &promise["accepted_loan"];
            let until = accepted["until_ms"]
                .as_i64()
                .ok_or("Loan deadline unavailable")?;
            scenario.end_ms = scenario.end_ms.max(until.saturating_add(86_400_000));
            hours = "0".into();
            Some(simulation::loans::Timing {
                source: nucleus::transfer::loans::Reference {
                    origin: accepted["origin"]
                        .as_str()
                        .ok_or("Loan origin unavailable")?
                        .into(),
                    transfer: transfer["uid"].as_str().ok_or("Loan unavailable")?.into(),
                    exchange: field("exchange").into(),
                },
                accepted_revision: accepted["revision"]
                    .as_u64()
                    .ok_or("Loan agreement unavailable")?,
                person: person.into(),
                until: None,
                returned: None,
            })
        } else {
            None
        };
    if let Some(until) = promise["loan"]["until"]
        .as_str()
        .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
    {
        scenario.end_ms = scenario
            .end_ms
            .max(until.timestamp_millis().saturating_add(86_400_000));
    }
    scenario.checks.clear();
    Ok(Draft {
        scenario: serde_json::to_string_pretty(&scenario)?.into(),
        current_database: true,
        selected_cell: "current".into(),
        through: chrono::DateTime::from_timestamp_millis(scenario.end_ms)
            .ok_or("Simulation end time is invalid")?
            .to_rfc3339(),
        assumptions: vec![serde_json::to_value(Terms {
            loan,
            title: promise["title"]
                .as_str()
                .or(promise["item"]["title"].as_str())
                .unwrap_or("Transfer assumption")
                .into(),
            person: person.into(),
            record: if let Some(record) = transfer["private_applications"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|application| {
                    application["person"] == person
                        && application["exchange"].as_str()
                            == source.as_ref().map(|source| source.exchange.as_str())
                })
                .and_then(|application| application["record"].as_str())
            {
                record.into()
            } else if field("party") == person {
                field("record").into()
            } else {
                String::new()
            },
            amount,
            hours,
            unit: field("unit").into(),
            incoming,
            source,
        })?],
        ..Default::default()
    })
}

fn group_balance(rows: &[Value], root: &str, person: &str) -> simulation::Result<Value> {
    let mut pending = vec![root.to_string()];
    let mut selected = std::collections::BTreeSet::new();
    let mut commitments = std::collections::BTreeMap::new();
    let mut incomplete = Vec::new();
    while let Some(uid) = pending.pop() {
        if !selected.insert(uid.clone()) {
            continue;
        }
        let row = rows
            .iter()
            .find(|row| row["uid"] == uid)
            .ok_or("Open the required children before simulating this group")?;
        if row["children_details_hidden"] == true {
            return Err(
                "Some required parts are private; simulate the parts you can review individually"
                    .into(),
            );
        }
        for child in row["children"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|child| child["required"] == true)
        {
            pending.push(
                child["uid"]
                    .as_str()
                    .ok_or("Required child is unavailable")?
                    .into(),
            );
        }
        for application in row["private_applications"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|application| application["person"] == person)
        {
            let balance = &application["balance"];
            if !balance.is_object() {
                return Err("Choose your private Records before simulating the group".into());
            }
            incomplete.extend(
                balance["incomplete"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            for commitment in balance["commitments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|commitment| {
                    commitment["transfer"] == uid && commitment["person"] == person
                })
            {
                let key = serde_json::to_string(&serde_json::json!([
                    commitment["transfer"],
                    commitment["exchange"],
                    commitment["occurrence"],
                    commitment["person"]
                ]))?;
                commitments.insert(key, commitment.clone());
            }
        }
    }
    let mut alternatives = std::collections::BTreeMap::new();
    for commitment in commitments
        .values()
        .filter(|commitment| !matches!(commitment["state"].as_str(), Some("active" | "kept")))
    {
        if let Some(group) = commitment["alternative_group"].as_str() {
            let transfer = commitment["transfer"].as_str().unwrap_or_default();
            if alternatives
                .insert(group, transfer)
                .is_some_and(|prior| prior != transfer)
            {
                return Err("Choose one alternative before simulating the group".into());
            }
        }
    }
    Ok(
        serde_json::json!({"selected_transfers": selected, "commitments": commitments.into_values().collect::<Vec<_>>(), "incomplete":incomplete}),
    )
}

fn prepare_balance(balance: &Value, now: i64) -> simulation::Result<Draft> {
    if balance["incomplete"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty())
    {
        return Err("Review the incomplete commitments before selecting a future scenario".into());
    }
    let mut forms = Vec::new();
    let mut horizon = 86_400_000;
    for commitment in balance["commitments"].as_array().into_iter().flatten() {
        let selected = commitment["transfer"] == balance["selected_transfer"]
            || balance["selected_transfers"]
                .as_array()
                .is_some_and(|rows| rows.contains(&commitment["transfer"]));
        if commitment["alternative_group"].is_string()
            && !selected
            && !matches!(commitment["state"].as_str(), Some("active" | "kept"))
        {
            continue;
        }
        if !selected
            && !matches!(
                commitment["state"].as_str(),
                Some("agreed" | "active" | "kept")
            )
        {
            continue;
        }
        let field = |name: &str| commitment[name].as_str().unwrap_or_default().to_string();
        let after = commitment["due"]
            .as_str()
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map_or(86_400_000, |at| {
                at.timestamp_millis().saturating_sub(now).max(0)
            });
        horizon = horizon.max(after);
        let amount: nucleus::DecimalValue =
            serde_json::from_value(commitment["canonical_remaining"].clone())?;
        forms.push(serde_json::to_value(Terms {
            loan: None,
            title: field("title"),
            person: field("person"),
            record: commitment["application_record"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| field("record")),
            amount: amount.to_string(),
            hours: (after as f64 / 3_600_000.0).to_string(),
            unit: field("unit"),
            incoming: commitment["outgoing"] == false,
            source: Some(TransferSource {
                transfer: field("transfer"),
                revision: commitment["revision"].as_u64().unwrap_or(0),
                promise: field("promise"),
                exchange: field("exchange"),
                occurrence: commitment["occurrence"].as_str().map(str::to_string),
            }),
        })?);
    }
    if forms.is_empty() {
        return Err("There are no remaining changes for this scenario".into());
    }
    let mut scenario = simulation::fixtures::current_database(now);
    scenario.end_ms = now
        .checked_add(horizon)
        .ok_or("Future date is out of range")?;
    scenario.checks.clear();
    Ok(Draft {
        scenario: serde_json::to_string_pretty(&scenario)?.into(),
        current_database: true,
        selected_cell: "current".into(),
        through: chrono::DateTime::from_timestamp_millis(scenario.end_ms)
            .ok_or("Future date is out of range")?
            .to_rfc3339(),
        assumptions: forms,
        ..Default::default()
    })
}
