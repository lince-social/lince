use nucleus::execution::now;
use sqlx::{Row, SqlitePool, query, query_as, query_scalar, sqlite::SqliteRow};

use crate::StoreError;

#[derive(Debug, Clone, PartialEq)]
pub struct Configuration {
    pub name: String,
    pub language: String,
    pub timezone: i64,
    pub style: String,
    pub show_command_notifications: bool,
    pub command_notification_seconds: f64,
    pub delete_confirmation: bool,
    pub sand_delete_confirmation: bool,
    pub error_toast_seconds: f64,
    pub keybinding_mode: i64,
    pub transfer_reservation_default: String,
    pub transfer_application_formula: String,
    pub transfer_remainder_policy: String,
    pub interface_close_suspends: bool,
    pub interface_storage: InterfaceStorage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterfaceStorage {
    pub snapshot_seconds: u64,
    pub history_seconds: u64,
    pub history_count: usize,
}

impl Default for InterfaceStorage {
    fn default() -> Self {
        Self {
            snapshot_seconds: 30,
            history_seconds: 300,
            history_count: 10,
        }
    }
}

impl InterfaceStorage {
    pub fn validate(self) -> Result<Self, StoreError> {
        if !(1..=86400).contains(&self.snapshot_seconds)
            || !(self.snapshot_seconds..=604800).contains(&self.history_seconds)
            || !(1..=100).contains(&self.history_count)
        {
            return Err(invalid_storage());
        }
        Ok(self)
    }

    fn read(row: &SqliteRow) -> Result<Self, StoreError> {
        Ok(Self {
            snapshot_seconds: storage_limit(row.try_get::<i64, _>("interface_snapshot_seconds")?)?,
            history_seconds: storage_limit(row.try_get::<i64, _>("interface_history_seconds")?)?,
            history_count: storage_limit(row.try_get::<i64, _>("interface_history_count")?)?,
        })
    }
}

fn storage_limit<T>(value: impl TryInto<T>) -> Result<T, StoreError> {
    value.try_into().map_err(|_| invalid_storage())
}

fn invalid_storage() -> StoreError {
    StoreError::Protocol("invalid interface snapshot or history settings".into())
}

pub async fn interface_storage(pool: &SqlitePool) -> Result<InterfaceStorage, StoreError> {
    ensure_default(pool).await?;
    let row = query("SELECT interface_snapshot_seconds, interface_history_seconds, interface_history_count FROM configuration WHERE id = 1")
        .fetch_one(pool).await?;
    InterfaceStorage::read(&row)?.validate()
}

pub async fn set_interface_storage(
    pool: &SqlitePool,
    settings: InterfaceStorage,
) -> Result<(), StoreError> {
    settings.validate()?;
    ensure_default(pool).await?;
    query("UPDATE configuration SET interface_snapshot_seconds = ?, interface_history_seconds = ?, interface_history_count = ?, updated_at = ? WHERE id = 1")
        .bind(storage_limit::<i64>(settings.snapshot_seconds)?)
        .bind(storage_limit::<i64>(settings.history_seconds)?)
        .bind(storage_limit::<i64>(settings.history_count)?)
        .bind(now().to_rfc3339())
        .execute(pool).await?;
    Ok(())
}

pub async fn ensure_default(pool: &SqlitePool) -> Result<(), StoreError> {
    query("INSERT OR IGNORE INTO configuration (id, created_at, updated_at) VALUES (1, ?, ?)")
        .bind(now().to_rfc3339())
        .bind(now().to_rfc3339())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn attention_budget(pool: &SqlitePool) -> Result<i64, StoreError> {
    ensure_default(pool).await?;
    query_scalar("SELECT attention_budget_per_day FROM configuration WHERE id = 1")
        .fetch_one(pool)
        .await
}

pub async fn set_attention_budget(pool: &SqlitePool, per_day: i64) -> Result<(), StoreError> {
    ensure_default(pool).await?;
    query("UPDATE configuration SET attention_budget_per_day = ? WHERE id = 1")
        .bind(per_day)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_language(pool: &SqlitePool, language: &str) -> Result<(), StoreError> {
    ensure_default(pool).await?;
    query("UPDATE configuration SET language = ? WHERE id = 1")
        .bind(language)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get(pool: &SqlitePool) -> Result<Option<Configuration>, StoreError> {
    query("SELECT * FROM configuration WHERE id = 1")
        .try_map(|row: SqliteRow| {
            let notification_seconds = row.try_get("command_notification_seconds")?;
            Ok(Configuration {
                name: row.try_get("name")?,
                language: row.try_get("language")?,
                timezone: row.try_get("timezone")?,
                style: row.try_get("style")?,
                show_command_notifications: notification_seconds > 0.0,
                command_notification_seconds: notification_seconds,
                delete_confirmation: row.try_get("delete_confirmation")?,
                sand_delete_confirmation: row.try_get("sand_delete_confirmation")?,
                error_toast_seconds: row.try_get("error_toast_seconds")?,
                keybinding_mode: row.try_get("keybinding_mode")?,
                transfer_reservation_default: row.try_get("transfer_reservation_default")?,
                transfer_application_formula: row.try_get("transfer_application_formula")?,
                transfer_remainder_policy: row.try_get("transfer_remainder_policy")?,
                interface_close_suspends: row.try_get("interface_close_suspends")?,
                interface_storage: InterfaceStorage::read(&row)?,
            })
        })
        .fetch_optional(pool)
        .await
}

pub async fn language(pool: &SqlitePool) -> Result<Option<String>, StoreError> {
    query_scalar("SELECT language FROM configuration WHERE id = 1")
        .fetch_optional(pool)
        .await
}

pub async fn interface_close_suspends(pool: &SqlitePool) -> Result<bool, StoreError> {
    ensure_default(pool).await?;
    query_scalar("SELECT interface_close_suspends FROM configuration WHERE id = 1")
        .fetch_one(pool)
        .await
}

pub async fn set_interface_close_suspends(
    pool: &SqlitePool,
    enabled: bool,
) -> Result<(), StoreError> {
    ensure_default(pool).await?;
    query("UPDATE configuration SET interface_close_suspends = ?, updated_at = ? WHERE id = 1")
        .bind(i64::from(enabled))
        .bind(now().to_rfc3339())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn transfer_reservation_default(pool: &SqlitePool) -> Result<String, StoreError> {
    ensure_default(pool).await?;
    query_scalar("SELECT transfer_reservation_default FROM configuration WHERE id = 1")
        .fetch_one(pool)
        .await
}

pub async fn set_transfer_reservation_default(
    pool: &SqlitePool,
    reserve_from: &str,
) -> Result<(), StoreError> {
    if !matches!(reserve_from, "none" | "proposed" | "agreed" | "active") {
        return Err(StoreError::Protocol(format!(
            "unknown reservation point `{reserve_from}`"
        )));
    }
    ensure_default(pool).await?;
    query(
        "UPDATE configuration
         SET transfer_reservation_default = ?, updated_at = ? WHERE id = 1",
    )
    .bind(reserve_from)
    .bind(now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn transfer_application_formula(pool: &SqlitePool) -> Result<String, StoreError> {
    Ok(
        query_scalar("SELECT transfer_application_formula FROM configuration WHERE id = 1")
            .fetch_optional(pool)
            .await?
            .unwrap_or_else(|| "incoming()".into()),
    )
}

pub async fn set_transfer_application_formula(
    pool: &SqlitePool,
    formula: &str,
) -> Result<(), StoreError> {
    let formula = formula.trim();
    if formula.is_empty() || formula.chars().count() > 2_000 {
        return Err(StoreError::Protocol(
            "application formula must contain 1 to 2000 characters".into(),
        ));
    }
    ensure_default(pool).await?;
    query(
        "UPDATE configuration
         SET transfer_application_formula = ?, updated_at = ? WHERE id = 1",
    )
    .bind(formula)
    .bind(now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn transfer_remainder_policy(pool: &SqlitePool) -> Result<String, StoreError> {
    Ok(
        query_scalar("SELECT transfer_remainder_policy FROM configuration WHERE id = 1")
            .fetch_optional(pool)
            .await?
            .unwrap_or_else(|| "visible".into()),
    )
}

pub async fn set_transfer_remainder_policy(
    pool: &SqlitePool,
    policy: &str,
) -> Result<(), StoreError> {
    if !matches!(policy, "visible" | "local_draft") {
        return Err(StoreError::Protocol(format!(
            "unknown Transfer remainder policy `{policy}`"
        )));
    }
    ensure_default(pool).await?;
    query(
        "UPDATE configuration
         SET transfer_remainder_policy = ?, updated_at = ? WHERE id = 1",
    )
    .bind(policy)
    .bind(now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn deletion_confirmations(pool: &SqlitePool) -> Result<(bool, bool), StoreError> {
    ensure_default(pool).await?;
    query_as("SELECT sand_delete_confirmation, delete_confirmation FROM configuration WHERE id = 1")
        .fetch_one(pool)
        .await
}

pub async fn set_deletion_confirmation(
    pool: &SqlitePool,
    records: bool,
    enabled: bool,
) -> Result<(bool, bool), StoreError> {
    ensure_default(pool).await?;
    let statement = if records {
        "UPDATE configuration SET delete_confirmation = ?, updated_at = ? WHERE id = 1"
    } else {
        "UPDATE configuration SET sand_delete_confirmation = ?, updated_at = ? WHERE id = 1"
    };
    query(statement)
        .bind(enabled)
        .bind(now().to_rfc3339())
        .execute(pool)
        .await?;
    deletion_confirmations(pool).await
}
