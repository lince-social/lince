use std::collections::BTreeMap;

use nucleus::{DecimalValue, sync::PERSONAL_FILE_ORIGIN};
use serde_json::{Value, json};
use store::{
    Store,
    cells::LOCAL_CELL_SLUG,
    exact::parse_decimal,
    records::{RecordBody, RecordRow, RecordSelection, read},
    sqlx::{QueryBuilder, Sqlite},
};

use crate::{
    AggregateOp, GroupBy, Predicate, Protein, ProteinError, record_order, sources::activity::TOTAL,
};

#[derive(Default)]
struct Filter<'a> {
    kinds: Vec<Vec<&'a str>>,
    origins: Vec<&'a str>,
    quantities: Vec<(&'a Predicate, bool)>,
}

impl<'a> Filter<'a> {
    fn push(&mut self, predicate: &'a Predicate) -> Option<()> {
        match predicate {
            Predicate::All(children) => {
                for child in children {
                    self.push(child)?;
                }
            }
            Predicate::KindEq(kind) => self.kinds.push(vec![kind]),
            Predicate::Any(children) if !children.is_empty() => {
                let kinds = children
                    .iter()
                    .map(|child| match child {
                        Predicate::KindEq(kind) => Some(kind.as_str()),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?;
                self.kinds.push(kinds);
            }
            Predicate::FileOriginEq(origin) => self.origins.push(origin),
            other => {
                let (test, negated) = if let Predicate::Not(child) = other {
                    (child.as_ref(), true)
                } else {
                    (other, false)
                };
                if !matches!(
                    test,
                    Predicate::QuantityLt(_)
                        | Predicate::QuantityLte(_)
                        | Predicate::QuantityGt(_)
                        | Predicate::QuantityGte(_)
                        | Predicate::QuantityEq(_)
                ) {
                    return None;
                }
                self.quantities.push((test, negated));
            }
        }
        Some(())
    }

    fn compile(query: &'a Protein) -> Option<Self> {
        let mut filter = Self::default();
        for p in &query.filter {
            filter.push(p)?;
        }
        Some(filter)
    }

    fn selection(&self, columns: &'static str) -> QueryBuilder<'_, Sqlite> {
        let mut sql = QueryBuilder::new(columns);
        sql.push(" FROM record WHERE deleted_at IS NULL AND slug IS NOT ")
            .push_bind(LOCAL_CELL_SLUG);
        for kinds in &self.kinds {
            sql.push(" AND kind IN (");
            let mut params = sql.separated(",");
            for kind in kinds {
                params.push_bind(*kind);
            }
            sql.push(")");
        }
        for origin in &self.origins {
            sql.push(" AND COALESCE(file_origin, ")
                .push_bind(PERSONAL_FILE_ORIGIN)
                .push(") = ")
                .push_bind(*origin);
        }
        sql
    }

    fn accepts(&self, value: DecimalValue) -> bool {
        self.quantities.iter().all(|(test, negated)| {
            crate::record_predicates::quantity_matches(test, value) != *negated
        })
    }
}

pub(super) async fn limited<Body: RecordBody>(
    store: &Store,
    query: &Protein,
    with_body: bool,
) -> Result<Option<Vec<RecordRow<Body>>>, ProteinError> {
    let Some(limit) = query.limit else {
        return Ok(None);
    };
    if query.aggregate.is_some()
        || !query.order.is_empty()
        || query.include.record_after.is_some()
        || query.include.trail_root.is_some()
    {
        return Ok(None);
    }
    let Some(filter) = Filter::compile(query) else {
        return Ok(None);
    };
    let mut tx = store.pool.begin().await?;
    let mut keys = Vec::new();
    if filter.quantities.is_empty() {
        let mut sql = filter.selection("SELECT head, uid");
        let rows = sql
            .build_query_as::<(String, String)>()
            .fetch_all(&mut *tx)
            .await?;
        keys.extend(
            rows.into_iter()
                .map(|(head, uid)| (head.to_lowercase(), uid)),
        );
    } else {
        let mut sql = filter.selection("SELECT head, uid, quantity_mantissa, quantity_scale");
        let rows = sql
            .build_query_as::<(String, String, String, i64)>()
            .fetch_all(&mut *tx)
            .await?;
        for (head, uid, mantissa, scale) in rows {
            if filter.accepts(parse_decimal(&mantissa, scale)?) {
                keys.push((head.to_lowercase(), uid));
            }
        }
    }
    if keys.len() > limit {
        keys.select_nth_unstable(limit);
        keys.truncate(limit);
    }
    let ids = keys.iter().map(|(_, uid)| uid.as_str()).collect::<Vec<_>>();
    let rows = read(&mut *tx, RecordSelection::Uids(&ids), with_body).await?;
    tx.commit().await?;
    Ok(Some(record_order::records(store, rows, &[]).await?))
}

pub(super) async fn counts(
    store: &Store,
    query: &Protein,
) -> Result<Option<Vec<Value>>, ProteinError> {
    let Some(aggregate) = &query.aggregate else {
        return Ok(None);
    };
    if aggregate.op != AggregateOp::Count || !matches!(aggregate.by, GroupBy::Kind | GroupBy::Total)
    {
        return Ok(None);
    }
    let Some(filter) = Filter::compile(query) else {
        return Ok(None);
    };
    let mut sql = filter.selection(
        "SELECT kind, COALESCE(unit_uid,''), quantity_mantissa, quantity_scale, COUNT(*)",
    );
    sql.push(" GROUP BY kind, COALESCE(unit_uid,''), quantity_mantissa, quantity_scale");
    let groups = sql
        .build_query_as::<(String, String, String, i64, i64)>()
        .fetch_all(&store.pool)
        .await?;
    let mut counts = BTreeMap::new();
    for (kind, unit, mantissa, scale, n) in groups {
        if filter.accepts(parse_decimal(&mantissa, scale)?) {
            let key = if aggregate.by == GroupBy::Kind {
                kind
            } else {
                TOTAL.to_owned()
            };
            *counts.entry((key, unit)).or_insert(0_i64) += n;
        }
    }
    Ok(Some(counts.into_iter().map(|((group,unit),count)| {
        json!({"group":group,"unit_uid":(!unit.is_empty()).then_some(unit),"count":count})
    }).collect()))
}
