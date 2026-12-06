//! Authoritative, append-only lot movements and indexed running balances.
use nucleus::inventory::{Bucket, Lot, Movement, Operation, Posting};
use sqlx::{SqliteConnection, SqlitePool};

use crate::{StoreError, write_tx};

pub mod offline;
mod reads;
pub use reads::{Origin, as_of, balance, balance_on, origins};

fn invalid(reason: impl std::fmt::Display) -> StoreError {
    StoreError::Protocol(reason.to_string())
}

fn json(value: &impl serde::Serialize) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(invalid)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub revision: i64,
    pub replay: bool,
}

/// The caller supplies the authenticated owner and origin Cell after transport verification.
pub async fn accept(
    pool: &SqlitePool,
    owner: &str,
    cell: &str,
    op: &Operation,
    learned_at: i64,
) -> Result<Receipt, StoreError> {
    let mut tx = write_tx(pool).await?;
    let receipt = accept_on(&mut tx, owner, cell, op, learned_at).await?;
    if receipt.replay {
        tx.rollback().await?;
    } else {
        tx.commit().await?;
    }
    Ok(receipt)
}

/// Apply inside the caller's immediate transaction so access checks and balances share a snapshot.
/// The caller must roll back on error.
pub async fn accept_on(
    db: &mut SqliteConnection,
    owner: &str,
    cell: &str,
    op: &Operation,
    learned_at: i64,
) -> Result<Receipt, StoreError> {
    if owner != op.stock.owner || cell.trim().is_empty() {
        return Err(invalid("inventory authority mismatch"));
    }
    if let Movement::Reserve {
        from_cell: Some(granted),
        ..
    } = &op.movement
        && granted != cell
    {
        return Err(invalid("allotment belongs to another Cell"));
    }
    let lines = op.postings().map_err(invalid)?;
    let payload = json(&(owner, cell, op))?;
    if let Some((revision, original)) = sqlx::query_as::<_, (i64, String)>(
        "SELECT revision,payload FROM inventory_event WHERE owner=? AND request=?",
    )
    .bind(owner)
    .bind(&op.request)
    .fetch_optional(&mut *db)
    .await?
    {
        if original != payload {
            return Err(invalid("request already accepted with different content"));
        }
        return Ok(Receipt {
            revision,
            replay: true,
        });
    }
    crate::transfer_stock::require_current_writer_on(db).await?;
    let stock = &op.stock;
    sqlx::query("INSERT INTO inventory_unit VALUES(?,?,?) ON CONFLICT DO NOTHING")
        .bind(&stock.resource)
        .bind(&stock.unit)
        .bind(i64::from(stock.scale))
        .execute(&mut *db)
        .await?;
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM inventory_unit WHERE resource=? AND unit=? AND scale=?)",
    )
    .bind(&stock.resource)
    .bind(&stock.unit)
    .bind(i64::from(stock.scale))
    .fetch_one(&mut *db)
    .await?;
    if !valid {
        return Err(invalid("resource unit or scale disagrees with declaration"));
    }
    let revision = sqlx::query("INSERT INTO inventory_event(owner,request,payload,effective_at,learned_at) VALUES(?,?,?,?,MAX(?,COALESCE((SELECT learned_at FROM inventory_event ORDER BY revision DESC LIMIT 1),?)))")
        .bind(owner).bind(&op.request).bind(payload).bind(op.effective_at).bind(learned_at).bind(learned_at)
        .execute(&mut *db).await?.last_insert_rowid();
    match &op.movement {
        Movement::Receive { price } => {
            let price = price.as_ref().map(json).transpose()?;
            sqlx::query("INSERT INTO inventory_origin(owner,resource,lot,first_revision,price) VALUES(?,?,?,?,?) ON CONFLICT DO NOTHING")
                .bind(owner).bind(&stock.resource).bind(&stock.lot).bind(revision).bind(&price).execute(&mut *db).await?;
            let matches: bool = sqlx::query_scalar("SELECT parent IS NULL AND price IS ? FROM inventory_origin WHERE owner=? AND resource=? AND lot=?")
                .bind(price).bind(owner).bind(&stock.resource).bind(&stock.lot).fetch_one(&mut *db).await?;
            if !matches {
                return Err(invalid("supplier lot origin or price conflicts"));
            }
        }
        Movement::Produce { output_lot, .. } => {
            sqlx::query(
                "INSERT INTO inventory_origin(owner,resource,lot,parent,first_revision) VALUES(?,?,?,?,?) ON CONFLICT DO NOTHING",
            )
            .bind(owner).bind(&stock.resource)
            .bind(output_lot)
            .bind(&stock.lot)
            .bind(revision)
            .execute(&mut *db)
            .await?;
            let matches: bool = sqlx::query_scalar(
                "SELECT parent IS ? FROM inventory_origin WHERE owner=? AND resource=? AND lot=?",
            )
            .bind(&stock.lot)
            .bind(owner)
            .bind(&stock.resource)
            .bind(output_lot)
            .fetch_one(&mut *db)
            .await?;
            if !matches {
                return Err(invalid("output lot already has a different origin"));
            }
        }
        _ => {}
    }
    for line in lines {
        apply_line(db, revision, op.effective_at, line).await?;
    }
    Ok(Receipt {
        revision,
        replay: false,
    })
}

async fn apply_line(
    db: &mut SqliteConnection,
    revision: i64,
    effective: i64,
    line: Posting,
) -> Result<(), StoreError> {
    let lot = &line.stock;
    let bucket = json(&line.bucket)?;
    let (account, previous, count, max_time): (i64,String,i64,i64) = sqlx::query_as(
        "INSERT INTO inventory_account(resource,lot,location,owner,custodian,bucket) VALUES(?,?,?,?,?,?)
         ON CONFLICT(resource,lot,location,owner,custodian,bucket) DO UPDATE SET bucket=excluded.bucket
         RETURNING id, CAST(balance AS TEXT),entries,max_effective")
        .bind(&lot.resource).bind(&lot.lot).bind(&lot.location).bind(&lot.owner).bind(&lot.custodian).bind(bucket)
        .fetch_one(&mut *db).await?;
    let total = previous
        .parse::<i128>()
        .map_err(invalid)?
        .checked_add(line.delta)
        .ok_or_else(|| invalid("balance exceeds signed 128-bit range"))?;
    if total < 0 && line.bucket != Bucket::Supplier {
        return Err(invalid("insufficient eligible lot balance"));
    }
    let count = count + 1;
    let max_time = max_time.max(effective);
    // ANY columns preserve the type of the bound value. Wide values reach SQLite only as text.
    sqlx::query(
        "UPDATE inventory_account SET balance=COALESCE(?,?),entries=?,max_effective=? WHERE id=?",
    )
    .bind(i64::try_from(total).ok())
    .bind(total.to_string())
    .bind(count)
    .bind(max_time)
    .bind(account)
    .execute(&mut *db)
    .await?;
    let seq = sqlx::query(
        "INSERT INTO inventory_posting(revision,account,delta) VALUES(?,?,COALESCE(?,?))",
    )
    .bind(revision)
    .bind(account)
    .bind(i64::try_from(line.delta).ok())
    .bind(line.delta.to_string())
    .execute(&mut *db)
    .await?
    .last_insert_rowid();
    if count % 256 == 0 {
        sqlx::query("INSERT INTO inventory_checkpoint SELECT id,?,?,max_effective,balance FROM inventory_account WHERE id=?")
            .bind(seq).bind(revision).bind(account).execute(db).await?;
    }
    Ok(())
}
