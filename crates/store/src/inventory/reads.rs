use super::*;
use nucleus::inventory::LotPrice;

async fn account(
    db: &mut SqliteConnection,
    lot: &Lot,
    bucket: &Bucket,
) -> Result<Option<(i64, String)>, StoreError> {
    sqlx::query_as("SELECT a.id,CAST(a.balance AS TEXT) FROM inventory_account a JOIN inventory_unit u USING(resource)
        WHERE resource=? AND lot=? AND location=? AND owner=? AND custodian=? AND bucket=? AND u.unit=? AND u.scale=?")
        .bind(&lot.resource).bind(&lot.lot).bind(&lot.location).bind(&lot.owner).bind(&lot.custodian)
        .bind(json(bucket)?).bind(&lot.unit).bind(i64::from(lot.scale)).fetch_optional(db).await
}

pub async fn balance(pool: &SqlitePool, lot: &Lot, bucket: &Bucket) -> Result<i128, StoreError> {
    balance_on(&mut *pool.acquire().await?, lot, bucket).await
}
pub async fn balance_on(
    db: &mut SqliteConnection,
    lot: &Lot,
    bucket: &Bucket,
) -> Result<i128, StoreError> {
    account(db, lot, bucket)
        .await?
        .map_or(Ok(0), |(_, raw)| raw.parse().map_err(invalid))
}

/// Effective and learned timestamps are inclusive UTC microseconds.
pub async fn as_of(
    pool: &SqlitePool,
    lot: &Lot,
    bucket: &Bucket,
    effective: i64,
    learned: i64,
) -> Result<i128, StoreError> {
    let mut tx = pool.begin().await?;
    let Some((id, _)) = account(&mut tx, lot, bucket).await? else {
        return Ok(0);
    };
    let revision: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(revision),0) FROM inventory_event WHERE learned_at<=?",
    )
    .bind(learned)
    .fetch_one(&mut *tx)
    .await?;
    let (seq, initial): (i64,String) = sqlx::query_as("SELECT seq,CAST(balance AS TEXT) FROM inventory_checkpoint WHERE account=? AND revision<=? AND max_effective<=? ORDER BY seq DESC LIMIT 1")
        .bind(id).bind(revision).bind(effective).fetch_optional(&mut *tx).await?.unwrap_or((0,String::from("0")));
    let mut total: i128 = initial.parse().map_err(invalid)?;
    let mut cursor = seq;
    loop {
        let page:Vec<(i64,String)> = sqlx::query_as("SELECT p.seq,CAST(p.delta AS TEXT) FROM inventory_posting p JOIN inventory_event e USING(revision)
            WHERE account=? AND p.seq>? AND p.revision<=? AND effective_at<=? ORDER BY p.seq LIMIT 256")
            .bind(id).bind(cursor).bind(revision).bind(effective).fetch_all(&mut *tx).await?;
        if page.is_empty() {
            break;
        }
        for (seq, delta) in page {
            cursor = seq;
            total = total
                .checked_add(delta.parse().map_err(invalid)?)
                .ok_or_else(|| invalid("historical balance overflow"))?;
        }
    }
    Ok(total)
}

#[derive(Clone, Debug)]
pub struct Origin {
    pub lot: String,
    pub request: String,
    pub evidence: String,
    pub price: Option<LotPrice>,
}

/// Follow the immutable production chain to the supplier's accepted receipt.
pub async fn origins(
    pool: &SqlitePool,
    owner: &str,
    resource: &str,
    lot: &str,
) -> Result<Vec<Origin>, StoreError> {
    let rows:Vec<(String,String,Option<String>)>=sqlx::query_as(
        "WITH RECURSIVE chain(lot,parent,rev,price,depth) AS (
          SELECT lot,parent,first_revision,price,0 FROM inventory_origin WHERE owner=? AND resource=? AND lot=?
          UNION ALL SELECT o.lot,o.parent,o.first_revision,o.price,c.depth+1 FROM inventory_origin o JOIN chain c ON o.lot=c.parent WHERE o.owner=? AND o.resource=?
         ) SELECT lot,payload,price FROM chain JOIN inventory_event e ON e.revision=chain.rev ORDER BY depth")
        .bind(owner).bind(resource).bind(lot).bind(owner).bind(resource).fetch_all(pool).await?;
    rows.into_iter()
        .map(|(lot, payload, price)| {
            let (_, _, op): (String, String, Operation) =
                serde_json::from_str(&payload).map_err(invalid)?;
            Ok(Origin {
                lot,
                request: op.request,
                evidence: op.evidence,
                price: price
                    .map(|p| serde_json::from_str(&p))
                    .transpose()
                    .map_err(invalid)?,
            })
        })
        .collect()
}
