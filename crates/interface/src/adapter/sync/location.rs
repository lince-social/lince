use super::*;
use nucleus::location::{self, Invitation};
use ui::location::Command;
pub(super) async fn execute(
    cell: &CellRuntime,
    cmd: Command,
    practice: bool,
) -> Result<Value, String> {
    let request = match cmd {
        Command::Place { record, lat, lon } => {
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                return Err("Enter valid coordinates".into());
            }
            act(
                cell,
                Action::SetPlace {
                    target: record.clone(),
                    lat,
                    lon,
                    address: None,
                },
            )
            .await?;
            return act(
                cell,
                Action::SavedLocation {
                    request: nucleus::vocabulary::SavedLocationCommand::Inspect { record },
                },
            )
            .await;
        }
        Command::Saved(v) => {
            return act(
                cell,
                Action::SavedLocation {
                    request: serde_json::from_value(v).map_err(strerr)?,
                },
            )
            .await;
        }
        Command::Authenticate {
            node,
            record,
            person,
            expected,
            username,
            password,
        } => {
            let who = cell
                .authenticate_location_device(
                    &node,
                    &record,
                    &person,
                    expected.as_deref(),
                    username,
                    password,
                )
                .await?;
            return Ok(json!({"person":who}));
        }
        Command::Resolve { reference, person } => {
            let (inv, who) = resolve(&reference, &person)?;
            return Ok(
                json!({"reference":reference,"record":inv.record_uid,"authority":inv.authority_node_id,"person":who,"recipient":inv.grant.map(|g|g.recipient)}),
            );
        }
        Command::Reference { .. } | Command::FollowController { .. } => {
            return Err("Open a location subscription".into());
        }
        Command::Live(v) => serde_json::from_value(v).map_err(strerr)?,
        Command::Publish {
            person,
            record,
            session,
            sequence,
            lat,
            lon,
        } => location::Command::Publish {
            person,
            record_uid: record,
            session_uid: session,
            fix: location::Fix {
                latitude: lat,
                longitude: lon,
                sequence,
                captured_at_ms: nucleus::execution::now().timestamp_millis(),
                capture_age_ms: 0,
                accuracy_metres: None,
            },
        },
    };
    if practice
        && matches!(&request,location::Command::Configure{settings}|location::Command::Handover{settings,..} if settings.source_kind==location::SourceKind::Device)
    {
        return Err("Choose a manual location source in a practice Cell".into());
    }
    let preview = if let location::Command::PrepareInvitation {
        person,
        recipient,
        record_uid,
        duration_seconds,
        radius_metres,
    } = &request
    {
        Some((
            person.clone(),
            recipient.clone(),
            record_uid.clone(),
            *duration_seconds,
            *radius_metres,
        ))
    } else {
        None
    };
    let authority = if let Some((_, _, record, _, _)) = &preview {
        Some(
            cell.engine
                .location_authority(record)
                .await
                .map_err(strerr)?,
        )
    } else {
        None
    };
    let sent = std::time::Instant::now();
    let mut result = act(cell, Action::Location { request }).await?;
    if let Some((issuer, recipient, record, seconds, radius)) = preview {
        let invite: Invitation =
            serde_json::from_value(result["invitation"].clone()).map_err(strerr)?;
        invite.validate()?;
        if Some(&invite.authority_node_id) != authority.as_ref()
            || invite.record_uid != record
            || invite.grant.as_ref().is_none_or(|g| {
                g.issuer != issuer || g.recipient != recipient || g.radius_metres != radius
            })
        {
            return Err("Location invitation did not match the reviewed scope".into());
        }
        let ms = result["remaining_millis"]
            .as_u64()
            .filter(|ms| *ms <= u64::from(seconds) * 1000)
            .ok_or("Invalid invitation lifetime")?
            .saturating_sub(sent.elapsed().as_millis() as u64);
        if ms == 0 {
            return Err("Location invitation expired".into());
        }
        result["remaining_millis"] = json!(ms);
        result["reference"] = json!(invite.reference()?);
    }
    Ok(result)
}

fn resolve(raw: &str, person: &str) -> Result<(Invitation, String), String> {
    let invitation = Invitation::parse(raw)?;
    let who = if let Some(g) = &invitation.grant {
        if !person.is_empty() && person != g.recipient {
            return Err("This invitation belongs to another Person".into());
        }
        g.recipient.clone()
    } else {
        person.to_owned()
    };
    Ok((invitation, who))
}

pub(super) async fn observe(
    cell: &CellRuntime,
    reference: Option<String>,
    record: String,
    person: String,
    ctx: RunCtx,
) -> Outcome {
    let (invitation, person) = match reference {
        Some(raw) => {
            let (i, p) = resolve(&raw, &person)?;
            (Some(i), p)
        }
        None => (None, person),
    };
    while !ctx.stopped() {
        let request = match &invitation {
            Some(inv) if inv.grant.is_some() => location::Command::ObserveInvitation {
                person: person.clone(),
                invitation: inv.clone(),
            },
            Some(inv) => location::Command::Observe {
                person: person.clone(),
                record_uid: inv.record_uid.clone(),
                node_id: inv.authority_node_id.clone(),
            },
            None => location::Command::View {
                person: person.clone(),
                record_uid: record.clone(),
            },
        };
        let read = act(cell, Action::Location { request });
        let response = tokio::time::timeout(Duration::from_secs(4), read)
            .await
            .map_err(|_| "Location read timed out")??;
        let mut view: location::View = serde_json::from_value(response).map_err(strerr)?;
        let started = std::time::Instant::now();
        let mut elapsed = 0;
        loop {
            let age = started.elapsed().as_millis() as u64;
            view.elapse(age - elapsed);
            elapsed = age;
            ctx.progress(Progress {
                partial: Some(Reply::new(ui::Data(Arc::new(json!(&view))))),
                ..Default::default()
            });
            if ctx.stopped() || view.remaining_millis == Some(0) {
                return Ok(None);
            }
            if elapsed >= 3000 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(
                view.remaining_millis.unwrap_or(1000).clamp(1, 1000),
            ))
            .await;
        }
        ctx.progress(Progress {
            partial: Some(Reply::new(ui::Data(Arc::new(Value::Null)))),
            ..Default::default()
        });
    }
    Ok(None)
}
