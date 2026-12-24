use crate::{
    StoreError,
    exact::{read_decimal, zero},
    records::{NewRecord, create_with_uid_on},
};
use nucleus::RecordKind;
use sqlx::{Row, SqlitePool, query};
use std::fmt;

pub struct NewSignal<'a> {
    pub slug: &'a str,
    pub head: &'a str,
    pub source_kind: &'a str,
    pub source: &'a str,
    pub schedule: &'a str,
}

impl fmt::Debug for NewSignal<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewSignal")
            .field("slug", &self.slug)
            .field("source_kind", &self.source_kind)
            .finish_non_exhaustive()
    }
}

pub async fn create_signal(pool: &SqlitePool, new: NewSignal<'_>) -> Result<String, StoreError> {
    create_signal_for(pool, new, None, None).await
}

pub async fn create_signal_for(
    pool: &SqlitePool,
    new: NewSignal<'_>,
    actor: Option<&str>,
    unit: Option<&str>,
) -> Result<String, StoreError> {
    let mut tx = crate::write_tx(pool).await?;
    let organ: String = sqlx::query_scalar(
        "SELECT uid FROM record WHERE slug = ? AND kind = 'organ' AND deleted_at IS NULL",
    )
    .bind(crate::organs::LOCAL_ORGAN_SLUG)
    .fetch_one(&mut *tx)
    .await?;
    let rec = create_with_uid_on(
        &mut tx,
        &nucleus::new_uid("r"),
        NewRecord {
            slug: Some(new.slug),
            kind: RecordKind::Signal,
            head: new.head,
            body: "",
            quantity: zero(),
        },
        &organ,
        None,
    )
    .await?;
    if unit.is_some() {
        crate::records::set_unit_on(&mut tx, &rec.uid, unit).await?;
    }
    query("INSERT INTO signal (record_uid, source_kind, source, schedule, actor_uid) VALUES (?, ?, ?, ?, ?)")
        .bind(&rec.uid)
        .bind(new.source_kind)
        .bind(new.source)
        .bind(new.schedule)
        .bind(actor)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(rec.uid)
}

#[derive(Debug, Clone)]
pub struct SignalRow {
    pub record_uid: String,
    pub actor_uid: Option<String>,
    pub source_kind: String,
    pub source: String,
    pub schedule: String,
    pub last_sampled_at: Option<String>,
    pub current_value: f64,
}

pub async fn list_signals(pool: &SqlitePool) -> Result<Vec<SignalRow>, StoreError> {
    query(
        "SELECT s.record_uid, s.actor_uid, s.source_kind, s.source, s.schedule, s.last_sampled_at, r.quantity_mantissa, r.quantity_scale
         FROM signal s JOIN record r ON r.uid = s.record_uid WHERE r.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM signal_stream v WHERE v.signal_uid = s.record_uid)",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|r| {
        Ok(SignalRow {
            record_uid: r.try_get("record_uid")?,
            actor_uid: r.try_get("actor_uid")?,
            source_kind: r.try_get("source_kind")?,
            source: r.try_get("source")?,
            schedule: r.try_get("schedule")?,
            last_sampled_at: r.try_get("last_sampled_at")?,
            current_value: read_decimal(&r, "quantity")?.to_f64(),
        })
    })
    .collect()
}
