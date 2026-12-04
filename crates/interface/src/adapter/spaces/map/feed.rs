//! One permission-scoped feed per mounted map. Dropping its run drops pending
//! requests, including observers of references that have just been replaced.
use super::{Outcome, Progress, Reply, RunCtx};
use engine::actions::Action;
use futures::{StreamExt, stream};
use lince_map::Coordinate;
use lince_spaces::map::feed::{Marker, Page, Scope};
use nucleus::{
    location::{Command, Context, Invitation, Status, View},
    vocabulary::{LocationCandidate, SavedLocation, SavedLocationCommand},
};
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};

async fn request(engine: &engine::Engine, action: Action) -> Result<Value, String> {
    tokio::time::timeout(Duration::from_secs(10), engine.act(action, None))
        .await
        .map_err(|_| "Map location request timed out")?
        .map_err(|e| e.to_string())?
        .data
        .ok_or("Location unavailable".into())
}
fn saved(record: &str, c: LocationCandidate) -> Option<Marker> {
    let point = Coordinate {
        latitude: c.latitude,
        longitude: c.longitude,
    };
    (point.valid()
        && c.radius_metres
            .is_none_or(nucleus::place::valid_area_radius))
    .then(|| Marker {
        record: record.into(),
        point,
        radius: c.radius_metres,
        live: false,
        until: None,
    })
}
async fn live(
    engine: &engine::Engine,
    s: &Scope,
    record: &str,
    invitation: Option<&Invitation>,
) -> Result<Option<Marker>, String> {
    let execute = |cmd| request(engine, Action::Location { request: cmd });
    let start = Instant::now();
    let mut view = if let Some(i) = invitation {
        serde_json::from_value::<View>(
            execute(Command::ObserveInvitation {
                person: s.person.clone(),
                invitation: i.clone(),
            })
            .await?,
        )
    } else if let Some(node) = &s.authority {
        serde_json::from_value(
            execute(Command::Observe {
                person: s.person.clone(),
                record_uid: record.into(),
                node_id: node.clone(),
            })
            .await?,
        )
    } else {
        let context: Context = serde_json::from_value(
            execute(Command::Context {
                person: s.person.clone(),
                record_uid: record.into(),
            })
            .await?,
        )
        .map_err(|e| e.to_string())?;
        if s.person.is_empty() {
            serde_json::from_value(
                execute(Command::Observe {
                    person: String::new(),
                    record_uid: record.into(),
                    node_id: context.authority_node_id,
                })
                .await?,
            )
        } else {
            Ok(context.view)
        }
    }
    .map_err(|e| e.to_string())?;
    view.elapse(start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
    if view.record_uid != record
        || !matches!(view.status, Status::Live | Status::Stale)
        || view
            .radius_metres
            .is_some_and(|r| !nucleus::place::valid_area_radius(r))
    {
        return Ok(None);
    }
    let (Some(remaining), Some(age), Some(fix)) = (view.remaining_millis, view.age_ms, view.fix)
    else {
        return Ok(None);
    };
    let ttl = remaining.min(
        nucleus::location::MAX_FIX_AGE_MS
            .unsigned_abs()
            .saturating_sub(age),
    );
    let point = Coordinate {
        latitude: fix.latitude,
        longitude: fix.longitude,
    };
    Ok((ttl > 0 && point.valid()).then(|| Marker {
        record: record.into(),
        point,
        radius: view.radius_metres,
        live: true,
        until: Some(Instant::now() + Duration::from_millis(ttl)),
    }))
}
fn post(ctx: &RunCtx, page: &Page) {
    ctx.progress(Progress {
        partial: Some(Reply::new(Arc::new(page.clone()))),
        ..Default::default()
    });
}

async fn names(engine: &engine::Engine, s: &Scope) -> Result<Page, String> {
    let mut page = Page::default();
    if s.authority.is_some() {
        page.names = s.records.iter().map(|r| (r.clone(), r.clone())).collect();
        return Ok(page);
    }
    let b = s.bounds;
    let bounds = [b.west, b.south, b.east, b.north];
    let generation = nucleus::new_uid("map-page");
    let mut after = s.after.clone();
    let mut seen = HashSet::new();
    for _ in 0..16 {
        let data = request(
            engine,
            Action::SavedLocation {
                request: SavedLocationCommand::Page {
                    records: s.records.clone(),
                    query: s.query.clone(),
                    after: after.clone(),
                    generation: generation.clone(),
                    bounds,
                },
            },
        )
        .await?;
        if data["generation"].as_str() != Some(&generation) {
            return Err("Location page changed".into());
        }
        let features = data["features"].as_array().ok_or("Invalid location page")?;
        if features.len() > 128 {
            return Err("Location page exceeds its limit".into());
        }
        for feature in features {
            let Some(record) = feature["record"]
                .as_str()
                .filter(|u| nucleus::valid_uid(u, "r"))
            else {
                continue;
            };
            if seen.insert(record.to_owned()) {
                page.names.push((
                    record.to_owned(),
                    feature["head"].as_str().unwrap_or("Record").to_owned(),
                ));
            }
            if s.saved {
                if let Ok(candidate) =
                    serde_json::from_value::<LocationCandidate>(feature["location"].clone())
                {
                    if let Some(m) = saved(record, candidate) {
                        page.markers.push(m);
                    }
                }
            }
        }
        let next = data["next_after"].as_str().map(str::to_owned);
        if next.is_none() {
            return Ok(page);
        }
        if next == after {
            return Err("Location page cursor did not advance".into());
        }
        after = next;
    }
    page.next = after;
    Ok(page)
}
pub(super) async fn watch(engine: Arc<engine::Engine>, scope: Scope, ctx: RunCtx) -> Outcome {
    if !scope.bounds.valid()
        || scope.records.len() > 10_000
        || scope.records.iter().any(|s| !nucleus::valid_uid(s, "r"))
        || (scope.records.is_empty() && scope.query.is_none())
        || (!scope.person.is_empty() && !nucleus::valid_uid(&scope.person, "r"))
        || scope
            .authority
            .as_ref()
            .is_some_and(|id| id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err("Invalid map scope".into());
    }
    let invitation = scope
        .invitation
        .as_deref()
        .map(Invitation::parse)
        .transpose()?;
    if let Some(i) = &invitation {
        if scope.records.as_slice() != [i.record_uid.as_str()]
            || scope.authority.as_ref() != Some(&i.authority_node_id)
            || i.grant
                .as_ref()
                .is_some_and(|g| g.recipient != scope.person)
        {
            return Err("The location reference does not match this map".into());
        }
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    loop {
        let mut page = names(&engine, &scope).await?;
        post(&ctx, &page);
        let mut records = Vec::new();
        let mut seen = HashSet::new();
        for uid in scope
            .records
            .iter()
            .chain(page.names.iter().map(|(u, _)| u))
        {
            if seen.insert(uid) {
                records.push(uid.as_str());
            }
        }
        let observed =
            scope.live || scope.authority.is_some() && scope.saved && invitation.is_none();
        if observed {
            let mut observations = stream::iter(records)
                .map(|uid| {
                    let (scope, engine, inv) = (&scope, &*engine, invitation.as_ref());
                    async move {
                        let mut changes = vec![];
                        if let Some(node) = scope
                            .authority
                            .as_ref()
                            .filter(|_| scope.saved && inv.is_none())
                        {
                            let data = request(
                                engine,
                                Action::SavedLocation {
                                    request: SavedLocationCommand::Observe {
                                        record: uid.into(),
                                        node_id: node.clone(),
                                    },
                                },
                            )
                            .await;
                            let c = data
                                .ok()
                                .and_then(|d| serde_json::from_value::<SavedLocation>(d).ok())
                                .filter(|v| v.record_uid == uid)
                                .and_then(|v| v.selected)
                                .and_then(|v| saved(uid, v));
                            changes.extend(c);
                        }
                        if scope.live {
                            changes.extend(live(engine, scope, uid, inv).await.ok().flatten());
                        }
                        changes
                    }
                })
                .buffer_unordered(2);
            let mut last = Instant::now();
            while let Some(markers) = observations.next().await {
                page.markers.extend(markers);
                if last.elapsed() >= Duration::from_millis(100) {
                    post(&ctx, &page);
                    last = Instant::now();
                }
            }
        }
        post(&ctx, &page);
        if observed {
            tokio::select! {_=ctx.changed()=>(),_=tokio::time::sleep(Duration::from_secs(5))=>()}
        } else {
            ctx.changed().await;
        }
    }
}
