// non-lean-yet

use std::{
    path::Path,
    ptr::NonNull,
    str::FromStr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use libsqlite3_sys::{
    SQLITE_DONE, SQLITE_OK, sqlite3_backup, sqlite3_backup_finish, sqlite3_backup_init,
    sqlite3_backup_pagecount, sqlite3_backup_step, sqlite3_errcode,
};
use sqlx::{
    Connection, SqliteConnection, SqlitePool,
    sqlite::{LockedSqliteHandle, SqliteConnectOptions, SqliteJournalMode, SqliteSynchronous},
};

use crate::{Store, StoreError};

struct Cancellation(Arc<AtomicBool>);

impl Drop for Cancellation {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

struct Backup(NonNull<sqlite3_backup>);

impl Backup {
    fn finish(self) -> i32 {
        let handle = self.0;
        std::mem::forget(self);
        // SAFETY: `handle` is still live, and forgetting `self` prevents a second finish in Drop.
        unsafe { sqlite3_backup_finish(handle.as_ptr()) }
    }
}

impl Drop for Backup {
    fn drop(&mut self) {
        // SAFETY: This is the unfinished handle created by sqlite3_backup_init.
        unsafe {
            sqlite3_backup_finish(self.0.as_ptr());
        }
    }
}

fn failed(code: i32) -> StoreError {
    StoreError::Protocol(format!("database snapshot failed with SQLite code {code}"))
}

fn copy_pages(
    source: &mut LockedSqliteHandle<'_>,
    destination: &mut LockedSqliteHandle<'_>,
    cancelled: &AtomicBool,
) -> Result<(), StoreError> {
    let source = source.as_raw_handle();
    let destination = destination.as_raw_handle();
    // SAFETY: The distinct connections stay locked for the whole copy and both names are C strings.
    let handle = unsafe {
        sqlite3_backup_init(
            destination.as_ptr(),
            c"main".as_ptr(),
            source.as_ptr(),
            c"main".as_ptr(),
        )
    };
    let backup = Backup(NonNull::new(handle).ok_or_else(|| {
        // SAFETY: The destination remains locked, and the failed init left no live backup.
        let code = unsafe { sqlite3_errcode(destination.as_ptr()) };
        failed(code)
    })?);
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(StoreError::Protocol("database snapshot cancelled".into()));
        }
        // SAFETY: `backup` owns the live handle and both connections are still locked.
        match unsafe { sqlite3_backup_step(backup.0.as_ptr(), 256) } {
            SQLITE_DONE => break,
            SQLITE_OK => {}
            code => return Err(failed(code)),
        }
    }
    // SAFETY: The successful step completed the copy without freeing the handle.
    let pages = unsafe { sqlite3_backup_pagecount(backup.0.as_ptr()) };
    let code = backup.finish();
    if code != SQLITE_OK {
        return Err(failed(code));
    }
    nucleus::performance::add("store-snapshot-pages", pages.max(0) as u64);
    Ok(())
}

impl Store {
    /// Makes a disposable, independently writable copy for simulation. Returns `None` when
    /// the database image exceeds `max_bytes`. No durability is promised for this copy.
    ///
    /// # Errors
    ///
    /// Returns an error if SQLite cannot read or copy the snapshot.
    pub async fn snapshot_in_memory(&self, max_bytes: u64) -> Result<Option<Store>, StoreError> {
        // Measure and copy the same read transaction, including committed WAL pages.
        let mut source = self.pool.begin().await?;
        let (size, pages): (u32, u32) =
            sqlx::query_as("SELECT page_size, page_count FROM pragma_page_size, pragma_page_count")
                .fetch_one(&mut *source)
                .await?;
        if u64::from(size) * u64::from(pages) > max_bytes {
            source.rollback().await?;
            return Ok(None);
        }
        let options = SqliteConnectOptions::from_str("sqlite::memory:")?
            .page_size(size)
            .foreign_keys(true);
        let pool = crate::database::single_connection_pool()
            .connect_with(options)
            .await?;
        let mut destination = pool.acquire().await?;
        let cancelled = Arc::new(AtomicBool::new(false));
        let _cancellation = Cancellation(cancelled.clone());
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            runtime.block_on(async move {
                let _work = nucleus::performance::Span::new("store-snapshot-copy-worker-await");
                let copied = {
                    let mut from = source.lock_handle().await?;
                    let mut to = destination.lock_handle().await?;
                    copy_pages(&mut from, &mut to, &cancelled)
                };
                source.rollback().await?;
                copied
            })
        })
        .await
        .map_err(|error| {
            StoreError::Protocol(format!("database snapshot worker failed: {error}"))
        })??;
        Ok(Some(Store::from_pool(pool)))
    }
}

pub(super) async fn snapshot(pool: &SqlitePool, path: &Path) -> Result<(), StoreError> {
    path.to_str()
        .ok_or_else(|| StoreError::Protocol("snapshot path is not UTF-8".into()))?;
    let source = pool.acquire().await?;
    let reserved = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    let path = path.to_owned();
    let cancelled = Arc::new(AtomicBool::new(false));
    let _cancellation = Cancellation(cancelled.clone());
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        runtime.block_on(async move {
            let _work = nucleus::performance::Span::new("store-snapshot-copy-worker-await");
            let mut source = source;
            let options = SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(false)
                .journal_mode(SqliteJournalMode::Delete)
                .synchronous(SqliteSynchronous::Full);
            let mut destination = SqliteConnection::connect_with(&options).await?;
            let outcome = async {
                let mut transaction = source.begin().await?;
                let copied = async {
                    sqlx::query("SELECT rootpage FROM sqlite_schema LIMIT 1")
                        .fetch_optional(&mut *transaction)
                        .await?;
                    let mut source = transaction.lock_handle().await?;
                    let mut destination = destination.lock_handle().await?;
                    copy_pages(&mut source, &mut destination, &cancelled)
                }
                .await;
                let released = transaction.rollback().await;
                copied?;
                released?;
                Ok::<_, StoreError>(())
            }
            .await;
            let closed = destination.close().await;
            outcome?;
            closed?;
            reserved.sync_all()?;
            Ok(())
        })
    })
    .await
    .map_err(|error| StoreError::Protocol(format!("database snapshot worker failed: {error}")))?
}
