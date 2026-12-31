use std::collections::HashSet;

use nucleus::{performance::Span, sync::PERSONAL_FILE_ORIGIN};
use store::{
    Store,
    cells::LOCAL_CELL_SLUG,
    records::{RecordBody, RecordRow, RecordSelection, read},
    sqlx::Error::Protocol,
};

use crate::record_links::Graph;
use crate::{Predicate, Protein, ProteinError, record_order, record_predicates, record_schema};

pub async fn matching_records(
    store: &Store,
    protein: &Protein,
    visible: Option<&HashSet<String>>,
) -> Result<Vec<RecordRow>, ProteinError> {
    matching_records_for::<String>(store, protein, visible, None, true).await
}

pub(crate) async fn matching_records_for<Body: RecordBody>(
    store: &Store,
    protein: &Protein,
    visible: Option<&HashSet<String>>,
    subject: Option<&str>,
    with_body: bool,
) -> Result<Vec<RecordRow<Body>>, ProteinError> {
    record_predicates::validate(&protein.filter)?;
    let predicates = protein.filter.as_slice();
    let uids = if matches!(predicates, [Predicate::UidEq(_) | Predicate::SlugEq(_)]) {
        None
    } else {
        predicates.iter().find_map(required_uids)
    };
    let selection = match (predicates, uids.as_deref()) {
        ([Predicate::UidEq(uid)], _) => RecordSelection::Uid(uid),
        ([Predicate::SlugEq(slug)], _) => RecordSelection::Token(slug),
        (_, Some(uids)) => RecordSelection::Uids(uids),
        _ => predicates
            .iter()
            .find_map(|predicate| match predicate {
                Predicate::KindEq(kind) => Some(RecordSelection::Kind(kind)),
                Predicate::FileOriginEq(origin) => Some(RecordSelection::FileOrigin(
                    (origin != PERSONAL_FILE_ORIGIN).then_some(origin.as_str()),
                )),
                _ => None,
            })
            .unwrap_or(RecordSelection::All),
    };
    let all = read(&store.pool, selection, with_body).await?;
    let ctx = record_predicates::Context::prepare(store, &protein.filter, visible, subject).await?;
    let _matching = Span::new("protein-record-predicate-matching");
    let mut rows = Vec::new();
    for r in all {
        if visible.is_some_and(|v| !v.contains(&r.uid)) {
            continue;
        }
        if ctx.matches_record(&r)? {
            rows.push(r);
        }
    }
    Ok(rows)
}

pub async fn matching_among(
    store: &Store,
    protein: &Protein,
    among: &HashSet<String>,
) -> Result<HashSet<String>, ProteinError> {
    if among.is_empty() {
        return Ok(HashSet::new());
    }
    Ok(matching_records_for::<Option<String>>(
        store,
        protein,
        Some(among),
        None,
        record_schema::predicates_require_body(&protein.filter),
    )
    .await?
    .into_iter()
    .map(|row| row.uid)
    .collect())
}

pub async fn select_records(
    store: &Store,
    protein: &Protein,
    visible: Option<&HashSet<String>>,
) -> Result<Vec<RecordRow>, ProteinError> {
    select_records_for::<String>(store, protein, visible, None, true, &mut None).await
}

pub(super) async fn select_records_for<Body: RecordBody>(
    store: &Store,
    protein: &Protein,
    visible: Option<&HashSet<String>>,
    subject: Option<&str>,
    with_body: bool,
    graph: &mut Option<Graph>,
) -> Result<Vec<RecordRow<Body>>, ProteinError> {
    if visible.is_none()
        && let Some(rows) = super::page::limited(store, protein, with_body).await?
    {
        return Ok(rows);
    }
    let mut rows =
        matching_records_for::<Body>(store, protein, visible, subject, with_body).await?;
    rows.retain(|row| row.slug.as_deref() != Some(LOCAL_CELL_SLUG));
    if protein.aggregate.is_none() {
        rows = record_order::records(store, rows, &protein.order).await?;
        if let Some(root) = &protein.include.trail_root {
            let token = root.trim().trim_start_matches('@');
            let start = rows.iter().position(|r| r.uid == token)
                .or_else(|| rows.iter().position(|r| r.slug.as_deref() == Some(token)))
                .ok_or_else(|| Protocol("Trail root is outside the matching Records. Check the slug, UID and filters.".into()))?;
            let seed = rows[start].uid.clone();
            let settings = protein
                .include
                .links
                .as_ref()
                .ok_or_else(|| Protocol("Include links to follow a trail".into()))?;
            let graph = graph.insert(Graph::load(store, settings, subject).await?);
            let uids = rows.iter().map(|row| row.uid.as_str()).collect::<Vec<_>>();
            let distance = graph.distances(&uids, start, settings.direction);
            let mut ranked = rows.into_iter().zip(distance).collect::<Vec<_>>();
            ranked.sort_by_cached_key(|(row, hops)| {
                let fill = if *hops == usize::MAX {
                    nucleus::rows::key_of(&format!("{seed}/{}", row.uid)).0
                } else {
                    0
                };
                (*hops, fill)
            });
            rows = ranked.into_iter().map(|(row, _)| row).collect();
        }
        if let Some(after) = &protein.include.record_after {
            let position = rows
                .iter()
                .position(|row| &row.uid == after)
                .ok_or_else(|| {
                    Protocol("This page changed. Press Refresh to return to the first page.".into())
                })?;
            rows.drain(..=position);
        }
        if let Some(limit) = protein.limit {
            rows.truncate(limit);
        }
    }
    Ok(rows)
}

fn required_uids(predicate: &Predicate) -> Option<Vec<&str>> {
    match predicate {
        Predicate::UidEq(uid) => Some(vec![uid]),
        Predicate::Any(children) => children
            .iter()
            .map(|child| {
                let Predicate::UidEq(uid) = child else {
                    return None;
                };
                Some(uid.as_str())
            })
            .collect::<Option<HashSet<_>>>()
            .map(|uids| uids.into_iter().collect()),
        _ => None,
    }
}
