//! Durable Cell-local allotment. Install only a grant verified by the authority's transport.
use super::*;

pub async fn install(
    pool: &SqlitePool,
    local_cell: &str,
    grant: &Operation,
) -> Result<(), StoreError> {
    grant.postings().map_err(invalid)?;
    if !matches!(&grant.movement,Movement::Grant{cell} if cell == local_cell) {
        return Err(invalid("grant names another Cell"));
    }
    let payload = json(grant)?;
    let mut tx = write_tx(pool).await?;
    sqlx::query("INSERT INTO inventory_wallet VALUES(?,?,?,?) ON CONFLICT DO NOTHING")
        .bind(&grant.stock.owner)
        .bind(&grant.request)
        .bind(&payload)
        .bind(grant.quantity.to_string())
        .execute(&mut *tx)
        .await?;
    let existing: String =
        sqlx::query_scalar("SELECT payload FROM inventory_wallet WHERE owner=? AND grant_id=?")
            .bind(&grant.stock.owner)
            .bind(&grant.request)
            .fetch_one(&mut *tx)
            .await?;
    if existing != payload {
        return Err(invalid("grant identity conflict"));
    }
    tx.commit().await
}

pub async fn reserve(
    pool: &SqlitePool,
    local_cell: &str,
    grant_id: &str,
    op: &Operation,
) -> Result<(), StoreError> {
    op.postings().map_err(invalid)?;
    if !matches!(&op.movement,Movement::Reserve{from_cell:Some(cell),..} if cell == local_cell) {
        return Err(invalid("invalid offline reservation"));
    }
    let payload = json(op)?;
    let mut tx = write_tx(pool).await?;
    if let Some((id, old)) = sqlx::query_as::<_, (String, String)>(
        "SELECT grant_id,payload FROM inventory_outbox WHERE owner=? AND request=?",
    )
    .bind(&op.stock.owner)
    .bind(&op.request)
    .fetch_optional(&mut *tx)
    .await?
    {
        if id != grant_id || old != payload {
            return Err(invalid("offline request conflict"));
        }
        return tx.rollback().await;
    }
    let (raw, remaining): (String, String) = sqlx::query_as(
        "SELECT payload,remaining FROM inventory_wallet WHERE owner=? AND grant_id=?",
    )
    .bind(&op.stock.owner)
    .bind(grant_id)
    .fetch_one(&mut *tx)
    .await?;
    let grant: Operation = serde_json::from_str(&raw).map_err(invalid)?;
    if grant.stock != op.stock
        || !matches!(grant.movement,Movement::Grant{cell} if cell==local_cell)
    {
        return Err(invalid("offline grant scope mismatch"));
    }
    let left = remaining
        .parse::<u64>()
        .map_err(invalid)?
        .checked_sub(op.quantity)
        .ok_or_else(|| invalid("offline allotment exhausted"))?;
    sqlx::query("UPDATE inventory_wallet SET remaining=? WHERE owner=? AND grant_id=?")
        .bind(left.to_string())
        .bind(&op.stock.owner)
        .bind(grant_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO inventory_outbox(owner,request,grant_id,payload) VALUES(?,?,?,?)")
        .bind(&op.stock.owner)
        .bind(&op.request)
        .bind(grant_id)
        .bind(payload)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

pub async fn pending(
    pool: &SqlitePool,
    owner: &str,
    limit: u16,
) -> Result<Vec<Operation>, StoreError> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT payload FROM inventory_outbox WHERE owner=? AND acknowledged=0 ORDER BY rowid LIMIT ?",
    )
    .bind(owner).bind(i64::from(limit))
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|s| serde_json::from_str(&s).map_err(invalid))
        .collect()
}

/// Called after acceptance (including an exact replay) at the authority.
pub async fn acknowledge(pool: &SqlitePool, op: &Operation) -> Result<(), StoreError> {
    let changed = sqlx::query(
        "UPDATE inventory_outbox SET acknowledged=1 WHERE owner=? AND request=? AND payload=?",
    )
    .bind(&op.stock.owner)
    .bind(&op.request)
    .bind(json(op)?)
    .execute(pool)
    .await?;
    if changed.rows_affected() != 1 {
        return Err(invalid("acknowledgement does not match queued request"));
    }
    Ok(())
}
