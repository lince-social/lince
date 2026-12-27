use super::*;
use crate::area_transition::RecordChanges;
use store::sqlx::query_as;

pub(super) fn references(
    hosted: &Hosted,
    change: &Change,
    crossings: &BTreeMap<String, RecordChanges>,
) -> Option<BTreeSet<String>> {
    let mut records = change_records(change);
    let target = match change {
        Change::Move { element, .. }
        | Change::Resize { element, .. }
        | Change::Remove { element }
        | Change::Configure { element, .. }
        | Change::Area { element, .. }
        | Change::Invoke { element, .. } => Some(element),
        _ => None,
    };
    if let Some(id) = target {
        let previous = hosted.layout.elements.iter().find(|e| &e.id == id)?;
        let _: ControlFlow<()> =
            adapters::visit_component_records(&previous.component, &mut |uid| {
                records.insert(uid.to_owned());
                ControlFlow::Continue(())
            });
        if let Some(area) = hosted.layout.areas.get(id) {
            records.extend(area.assign.iter().chain(&area.unassign).cloned());
        }
    }
    for (uid, area) in crossings {
        records.insert(uid.clone());
        records.extend(area.assign.iter().chain(&area.unassign).cloned());
    }
    Some(records)
}

pub(super) fn identity<'a>(
    person: &'a str,
    actor: Option<&str>,
    readable: &BTreeSet<String>,
) -> Option<&'a str> {
    (person.is_empty() || actor.is_none() || actor == Some(person) || readable.contains(person))
        .then_some(person)
}

fn scope(raw: Option<&str>) -> Result<Option<BTreeSet<String>>, EngineError> {
    Ok(raw.map(serde_json::from_str).transpose()?)
}

impl Engine {
    pub(super) async fn require_change_access_on(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        actor: Option<&str>,
        workspace: &str,
        proposal: &str,
    ) -> Result<(), EngineError> {
        if actor.is_none() {
            return Ok(());
        }
        let denied = || invalid("Proposal references unavailable Records");
        let row: Option<(Option<String>, String, String)> = query_as(
            "SELECT record_scope,change,status FROM workspace_change WHERE workspace_uid=? AND uid=?",
        )
        .bind(workspace)
        .bind(proposal)
        .fetch_optional(&mut **tx)
        .await?;
        let (raw, change, state) = row.ok_or_else(denied)?;
        let mut records = scope(raw.as_deref())?.ok_or_else(denied)?;
        match serde_json::from_str::<Change>(&change)? {
            Change::RestoreRecord { record, .. } if state == "pending" => {
                records.remove(&record);
            }
            Change::CreateRecord { draft, .. } if state == "applied" => {
                records.insert(draft.uid);
            }
            _ => (),
        }
        if records.is_empty() {
            return Ok(());
        }
        let graph = crate::access::policy_graph_on(tx, &[])
            .await
            .map_err(crate::record_policy::denied)?;
        if !records.is_subset(&self.readable_on(tx, actor, &graph).await?) {
            return Err(denied());
        }
        Ok(())
    }

    pub(super) async fn workspace_history(
        &self,
        actor: Option<&str>,
        workspace: &str,
        before: Option<&str>,
    ) -> Result<Value, EngineError> {
        let mut tx = self.store.pool.begin().await?;
        let hosted = load(&mut tx, workspace).await?;
        self.workspace_admission_on(&mut tx, actor, &hosted).await?;
        self.workspace_permission_on(&mut tx, actor, &hosted, "workspace:access_control")
            .await?;
        let graph = crate::access::policy_graph_on(&mut tx, &[])
            .await
            .map_err(crate::record_policy::denied)?;
        let readable = self.readable_on(&mut tx, actor, &graph).await?;
        type HistoryRow = (
            String,
            String,
            i64,
            Option<i64>,
            String,
            String,
            Option<String>,
            String,
            Option<String>,
        );
        let rows: Vec<HistoryRow> =
            query_as("SELECT uid,actor_uid,base_revision,applied_revision,change,status,reviewed_by,created_at,record_scope
                      FROM workspace_change WHERE workspace_uid = ? AND (? IS NULL OR uid < ?) ORDER BY uid DESC LIMIT 64")
            .bind(workspace).bind(before).bind(before).fetch_all(&mut *tx).await?;
        let mut next_cursor = rows.get(63).map(|row| row.0.clone());
        let mut last_scanned = None;
        let mut bytes = 0;
        let mut changes = Vec::new();
        let mut filter = None;
        for (uid, author, base, revision, change, state, reviewer, at, raw) in rows {
            if !changes.is_empty() && bytes + change.len() + 1024 > 1048576 {
                next_cursor = last_scanned;
                break;
            }
            last_scanned = Some(uid.clone());
            let parsed: Change = serde_json::from_str(&change)?;
            if let Some(actor) = actor {
                let Some(records) = scope(raw.as_deref())? else {
                    continue;
                };
                if !records.is_subset(&readable) {
                    continue;
                }
                if let Change::CreateRecord { draft, .. } = &parsed {
                    if state == "applied" && !readable.contains(&draft.uid) {
                        continue;
                    }
                    if filter.is_none() {
                        filter = Some(
                            protein::read_rules::effective_predicate_on(&mut tx, actor).await?,
                        );
                    }
                    if let Some(Some(selector)) = &filter {
                        let mut family = std::collections::HashSet::new();
                        for assertion in &draft.assertions {
                            family.extend(
                                store::concepts::ancestors_including_on(
                                    &mut tx,
                                    &assertion.predicate,
                                )
                                .await?,
                            );
                        }
                        if draft.matches(selector, &family, draft.validate()?) != Some(true) {
                            continue;
                        }
                    }
                }
            }
            let author = identity(&author, actor, &readable);
            let reviewer = reviewer
                .as_deref()
                .and_then(|id| identity(id, actor, &readable));
            bytes += change.len() + 1024;
            changes.push(json!({"uid":uid,"actor":author,"base_revision":base,"revision":revision,"change":parsed,"status":state,"reviewed_by":reviewer,"created_at":at}));
        }
        tx.commit().await?;
        Ok(json!({"changes":changes,"next_cursor":next_cursor}))
    }
}
