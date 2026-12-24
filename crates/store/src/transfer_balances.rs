use std::{
    collections::{BTreeMap, HashMap},
    fmt::Display,
};

use nucleus::DecimalValue;
use serde::Serialize;
use sqlx::{Row, SqliteConnection, SqlitePool};

use crate::{StoreError, exact};

mod commitment;
mod inputs;
mod occurrence;
mod promise;

use inputs::{Inputs, record_ids};

fn invalid(error: impl Display) -> StoreError {
    StoreError::Protocol(error.to_string())
}

#[derive(Clone, Debug, Serialize)]
pub struct Commitment {
    pub transfer: String,
    pub title: String,
    pub revision: u64,
    pub promise: String,
    pub exchange: String,
    pub occurrence: Option<String>,
    pub person: String,
    pub record: String,
    pub application_record: String,
    pub unit: Option<String>,
    pub canonical_remaining: DecimalValue,
    pub private_remaining: DecimalValue,
    pub outgoing: bool,
    pub reserved: DecimalValue,
    pub state: String,
    pub due: Option<String>,
    pub alternative_group: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Balance {
    pub actual: DecimalValue,
    pub available: DecimalValue,
    pub reserved: DecimalValue,
    pub surplus: DecimalValue,
    pub can_offer: DecimalValue,
    pub commitments: Vec<Commitment>,
    pub incomplete: Vec<String>,
}

pub fn reserved_for<'a>(
    commitments: impl IntoIterator<Item = &'a Commitment>,
) -> Result<DecimalValue, StoreError> {
    let mut reservations = Vec::new();
    let mut alternatives: BTreeMap<_, BTreeMap<_, _>> = BTreeMap::new();
    for commitment in commitments {
        if let Some(group) = &commitment.alternative_group {
            let (amount, active) = alternatives
                .entry((group.as_str(), commitment.person.as_str()))
                .or_default()
                .entry(commitment.transfer.as_str())
                .or_insert((exact::zero(), false));
            *amount = exact::sum_exact([*amount, commitment.reserved])?;
            *active |= matches!(commitment.state.as_str(), "active" | "kept");
        } else {
            reservations.push(commitment.reserved);
        }
    }
    for choices in alternatives.into_values() {
        if choices.values().any(|(_, active)| *active) {
            reservations.extend(
                choices
                    .into_values()
                    .filter(|(_, active)| *active)
                    .map(|(amount, _)| amount),
            );
        } else {
            reservations.push(
                choices
                    .into_values()
                    .map(|(amount, _)| amount)
                    .max_by(|left, right| left.exact_numeric_cmp(*right))
                    .unwrap_or_else(exact::zero),
            );
        }
    }
    exact::sum_exact(reservations)
}

pub async fn read(pool: &SqlitePool, record: &str) -> Result<Balance, StoreError> {
    let mut tx = pool.begin().await?;
    let balance = read_on(&mut tx, record).await?;
    tx.rollback().await?;
    Ok(balance)
}

pub async fn read_on(
    connection: &mut SqliteConnection,
    record: &str,
) -> Result<Balance, StoreError> {
    let resource = sqlx::query(
        "SELECT quantity_mantissa, quantity_scale FROM record WHERE uid = ? AND deleted_at IS NULL",
    )
    .bind(record)
    .fetch_one(&mut *connection)
    .await?;
    let actual = exact::read_decimal(&resource, "quantity")?;
    let inputs = Inputs::load(connection, &record_ids(&[record])?).await?;
    inputs
        .scope(connection, &[record])
        .await?
        .balance_on(connection, record, actual)
        .await
}

pub async fn read_many(
    pool: &SqlitePool,
    records: &[&str],
) -> Result<HashMap<String, Balance>, StoreError> {
    if records.is_empty() {
        return Ok(HashMap::new());
    }
    let ids = record_ids(records)?;
    let mut tx = pool.begin().await?;
    let rows = sqlx::query(
        "SELECT uid, quantity_mantissa, quantity_scale FROM record
         WHERE deleted_at IS NULL AND uid IN (SELECT value FROM json_each(?))",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    let mut actuals = HashMap::<String, _>::with_capacity(rows.len());
    for row in rows {
        actuals.insert(row.get("uid"), exact::read_decimal(&row, "quantity")?);
    }
    if records.iter().any(|record| !actuals.contains_key(*record)) {
        return Err(StoreError::RowNotFound);
    }
    let inputs = Inputs::load(&mut tx, &ids).await?;
    let mut scope = inputs.scope(&mut tx, records).await?;
    let mut balances = HashMap::with_capacity(actuals.len());
    for (record, actual) in actuals {
        let balance = scope.balance_on(&mut tx, &record, actual).await?;
        balances.insert(record, balance);
    }
    tx.rollback().await?;
    Ok(balances)
}
