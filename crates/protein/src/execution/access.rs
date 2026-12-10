//! Source permissions and the scope of readable Records for a query.

use crate::{
    Protein, ProteinError, Source, matching_records_for, read_rules, record_schema, role_authority,
};
use std::collections::HashSet;
use store::{Store, auth::principal};

pub(super) async fn readable_records(
    store: &Store,
    subject: Option<&str>,
) -> Result<Option<HashSet<String>>, ProteinError> {
    let Some(subject) = subject else {
        return Ok(None);
    };
    let mut allowed = role_authority::readable(store, subject).await?;
    if let Some(narrowed) = read_filter_targets(store, subject, &allowed).await? {
        allowed.retain(|uid| narrowed.contains(uid));
    }
    Ok(Some(allowed))
}

async fn read_filter_targets(
    store: &Store,
    person_uid: &str,
    ceiling: &HashSet<String>,
) -> Result<Option<HashSet<String>>, ProteinError> {
    let Some(predicate) = read_rules::effective_predicate(store, person_uid).await? else {
        return Ok(None);
    };
    let narrowed = Protein {
        source: Source::Record,
        filter: vec![predicate],
        fields: None,
        include: Default::default(),
        aggregate: None,
        order: vec![],
        limit: None,
    };
    let roots = matching_records_for::<Option<String>>(
        store,
        &narrowed,
        Some(ceiling),
        Some(person_uid),
        record_schema::predicates_require_body(&narrowed.filter),
    )
    .await?
    .into_iter()
    .map(|row| row.uid)
    .filter(|uid| ceiling.contains(uid))
    .collect::<Vec<_>>();
    Ok(Some(
        role_authority::with_conversations(store, &roots, ceiling).await?,
    ))
}

fn source_permission(source: Source) -> Option<&'static str> {
    match source {
        Source::Record
        | Source::Fact
        | Source::Timeline
        | Source::Calendar
        | Source::Schedule
        | Source::Entry
        | Source::Assertion => Some("record:read"),
        Source::Promise
        | Source::Transfer
        | Source::TransferSettlementPreview
        | Source::TransferBulkCompletionPreview => Some("transfer:read"),
        Source::Frequency | Source::Recurrence | Source::KarmaRule => Some("frequency:read"),
        Source::Karma => Some("karma:read"),
        Source::Decision | Source::Concept | Source::Lingua | Source::Nearby | Source::Auth => None,
    }
}

pub(super) async fn can_read_source(
    store: &Store,
    subject: Option<&str>,
    source: Source,
) -> Result<bool, ProteinError> {
    let (Some(subject), Some(permission)) = (subject, source_permission(source)) else {
        return Ok(true);
    };
    Ok(principal(&store.pool, subject)
        .await?
        .is_some_and(|user| user.permits(permission)))
}
