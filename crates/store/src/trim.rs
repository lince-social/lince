//! The file-backed Store's own trimmer of idle connections (the owner's decision of 27 November:
//! no memory or idle threads the desktop does not need at rest).
//!
//! A file-backed Store has a pool of up to four connections. Each has its own page cache, schema,
//! cached statements and worker thread, and a burst of work opens them. With sqlx's defaults they
//! stayed for ten idle minutes, and then sqlx's reaper closed all of them, the warm one too.
//!
//! Here sqlx's reaper is off (no idle timeout, no maximum lifetime) and the Store trims by itself:
//!
//! - Every release of a connection is stamped by the pool's `after_release` ([`Releases`]).
//! - One task per pool ([`run`]) rests on a `Notify`. A release wakes it; it waits until [`IDLE`]
//!   has passed since the last release, then closes idle connections while more than one is open
//!   and asks the one that stays to give back its page cache (`PRAGMA shrink_memory`, which frees
//!   only pages SQLite can read again). Then it rests: no timer runs while the Store is not used.
//!
//! What it never does:
//!
//! - It never closes a connection in use: `Pool::try_acquire` hands out only an idle one.
//! - It never closes the last connection, so the warm one stays. The pool's idle queue is first
//!   in, first out, so the connections unused longest close first.
//! - It never touches `synchronous`, the journal mode or a transaction.
//! - It never keeps the pool open. The task holds the pool only through [`Trim`], weakly; the
//!   Store's handles hold `Trim`. When they are gone, or the pool is closed, the task ends.

use std::{
    sync::{
        Arc, Weak,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

use sqlx::{SqlitePool, pool::CloseEvent, sqlite::SqlitePoolOptions};
use tokio::{sync::Notify, time::Instant};

/// How long after the last release the idle connections are closed.
const IDLE: Duration = Duration::from_secs(30);

/// What the pool's `after_release` and the trimmer share: when the pool was last used.
struct Releases {
    /// The times below count from here. Tokio's clock, the one the trimmer sleeps by.
    epoch: Instant,
    /// When a connection was last released by anyone but the trimmer, in milliseconds since
    /// `epoch`.
    last_ms: AtomicU64,
    /// How many such releases there were.
    count: AtomicU64,
    /// Releases of the trimmer's own that are still to come. They are not use of the Store:
    /// [`Releases::released`] passes over that many.
    own: AtomicU32,
    /// Wakes the trimmer from its rest.
    wake: Notify,
}

impl Releases {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// A connection went back to the pool.
    fn released(&self) {
        // The trimmer's own release, of the connection it keeps and has just shrunk. Counting it
        // would wake the trimmer again after every trim, for ever. If a user's release takes this
        // pass instead, the trimmer's own is counted in its place a moment later: one of the two
        // is always counted, so a use is never missed.
        let mut own = self.own.load(Ordering::SeqCst);
        while own > 0 {
            match self
                .own
                .compare_exchange(own, own - 1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return,
                Err(now) => own = now,
            }
        }
        // The time before the count: a trimmer that has seen this release in the count then
        // reads a time at least as late as this release's.
        self.last_ms.fetch_max(self.now_ms(), Ordering::SeqCst);
        self.count.fetch_add(1, Ordering::SeqCst);
        // With the trimmer resting this wakes it; otherwise it leaves one permit, which costs
        // the trimmer one look at the count.
        self.wake.notify_one();
    }

    /// How long ago the last release was.
    fn idle_for(&self) -> Duration {
        Duration::from_millis(
            self.now_ms()
                .saturating_sub(self.last_ms.load(Ordering::SeqCst)),
        )
    }
}

/// A trimmer prepared for a pool that is not connected yet.
pub(crate) struct Prepared(Arc<Releases>);

/// The pool options with sqlx's reaper turned off and every release reported to the trimmer.
///
/// sqlx's reaper runs every `min(idle_timeout, max_lifetime)`, closes every idle connection past
/// the timeout and reopens up to `min_connections`: it cannot keep one warm connection. With both
/// unset and `min_connections` at its default of 0 it is never started.
pub(crate) fn prepare(options: SqlitePoolOptions) -> (SqlitePoolOptions, Prepared) {
    let releases = Arc::new(Releases {
        epoch: Instant::now(),
        last_ms: AtomicU64::new(0),
        count: AtomicU64::new(0),
        own: AtomicU32::new(0),
        wake: Notify::new(),
    });
    let reported = Arc::clone(&releases);
    let options = options
        .idle_timeout(None)
        .max_lifetime(None)
        .after_release(move |_connection, _meta| {
            reported.released();
            // The connection always goes back to the pool: closing is the trimmer's.
            Box::pin(async { Ok(true) })
        });
    (options, Prepared(releases))
}

impl Prepared {
    /// Starts the trimmer of `pool` (the pool connected with the prepared options) on the current
    /// runtime, and gives what keeps it working. `None` outside a runtime, which sqlx does not
    /// allow either; the pool then keeps its connections.
    pub(crate) fn start(self, pool: &SqlitePool) -> Option<Arc<Trim>> {
        self.start_after(pool, IDLE)
    }

    fn start_after(self, pool: &SqlitePool, idle: Duration) -> Option<Arc<Trim>> {
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        let trim = Arc::new(Trim { pool: pool.clone() });
        runtime.spawn(run(
            Arc::downgrade(&trim),
            self.0,
            pool.close_event(),
            idle,
        ));
        Some(trim)
    }
}

/// Keeps a pool's trimmer working. The Store's handles hold it; the trimmer's task holds it
/// weakly, so the task never keeps a pool open that nobody else uses.
#[derive(Debug)]
pub(crate) struct Trim {
    pool: SqlitePool,
}

/// The trimmer's task: see the module.
async fn run(trim: Weak<Trim>, releases: Arc<Releases>, mut closed: CloseEvent, idle: Duration) {
    // The count of releases this task has trimmed after.
    let mut handled = 0;
    loop {
        // At rest: no timer, only the wait for a release, or for the pool to close (which also
        // happens when its last handle is dropped).
        while releases.count.load(Ordering::SeqCst) == handled {
            tokio::select! {
                () = &mut closed => return,
                () = releases.wake.notified() => {}
            }
        }
        // In a burst: wait until `idle` has passed since its last release.
        let seen = loop {
            // The count before the time (see `Releases::released`).
            let seen = releases.count.load(Ordering::SeqCst);
            let idle_for = releases.idle_for();
            if idle_for >= idle {
                break seen;
            }
            tokio::select! {
                () = &mut closed => return,
                () = tokio::time::sleep(idle - idle_for) => {}
            }
        };
        // The Store's handles are gone: nobody is left to trim for.
        let Some(trim) = trim.upgrade() else { return };
        trim_pool(&trim.pool, &releases).await;
        // A release during the trim leaves the count ahead of `seen`: the loop goes round again
        // and trims `idle` after it.
        handled = seen;
    }
}

/// Closes the idle connections beyond one, then has the one that stays give back its page cache.
async fn trim_pool(pool: &SqlitePool, releases: &Releases) {
    // `try_acquire` hands out only a connection that is idle (and none once the pool is closed),
    // taking the one released longest ago. The loop ends at one connection, idle or in use.
    while pool.size() > 1 {
        let Some(connection) = pool.try_acquire() else {
            break;
        };
        // An error leaves the connection closed all the same: the pool has counted it out.
        let _ = connection.close().await;
    }
    // More than one left means the others are in use: a burst has begun, and its last release
    // brings the trimmer back. One left and idle: it keeps its schema and statements and gives
    // back the pages of its cache, which it reads again when it needs them.
    if pool.size() == 1
        && let Some(mut connection) = pool.try_acquire()
    {
        let _ = sqlx::query("PRAGMA shrink_memory")
            .persistent(false)
            .execute(&mut *connection)
            .await;
        // Dropping the connection gives it back through `after_release`, like any other.
        releases.own.fetch_add(1, Ordering::SeqCst);
        drop(connection);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};

    /// Waits up to 20 s for `done`: every wait here is for an event, never for a fixed time.
    async fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn idle_connections_close_down_to_the_warm_one_and_nothing_runs_at_rest() {
        let directory = tempfile::tempdir().unwrap();
        let connect = SqliteConnectOptions::new()
            .filename(directory.path().join("trim.sqlite"))
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal);
        let (options, prepared) = prepare(SqlitePoolOptions::new().max_connections(4));
        let pool = options.connect_with(connect).await.unwrap();
        let releases = Arc::clone(&prepared.0);
        let idle = Duration::from_millis(200);
        let trim = prepared.start_after(&pool, idle).expect("inside a runtime");
        sqlx::query("CREATE TABLE kept (value INTEGER NOT NULL)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO kept (value) VALUES (7)")
            .execute(&pool)
            .await
            .unwrap();

        // A burst opens every connection.
        let mut burst = Vec::new();
        for _ in 0..4 {
            burst.push(pool.acquire().await.unwrap());
        }
        assert_eq!(pool.size(), 4);
        // While they are in use the trimmer closes nothing, however long that lasts.
        tokio::time::sleep(idle * 3).await;
        assert_eq!(pool.size(), 4, "a connection in use is never closed");
        drop(burst);

        // After the idle period one connection is left, idle, and the data is as it was.
        until("the idle connections to close", || pool.size() == 1 && pool.num_idle() == 1).await;
        let kept: i64 = sqlx::query_scalar("SELECT value FROM kept")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(kept, 7);

        // At rest: the trimmer's own release was passed over, and nothing counts or runs.
        until("the last trim to end", || {
            pool.size() == 1 && pool.num_idle() == 1 && releases.own.load(Ordering::SeqCst) == 0
        })
        .await;
        tokio::time::sleep(idle * 3).await;
        let rested = releases.count.load(Ordering::SeqCst);
        tokio::time::sleep(idle * 5).await;
        assert_eq!(releases.count.load(Ordering::SeqCst), rested, "no release at rest");
        assert_eq!(releases.own.load(Ordering::SeqCst), 0);
        assert_eq!((pool.size(), pool.num_idle()), (1, 1), "the warm connection stays");

        // A later burst is trimmed again.
        let mut burst = Vec::new();
        for _ in 0..3 {
            burst.push(pool.acquire().await.unwrap());
        }
        assert_eq!(pool.size(), 3);
        drop(burst);
        until("the second burst's connections to close", || pool.size() == 1).await;

        // The task ends with the pool: the closure in the pool's options and this test are then
        // the only holders of the shared state.
        drop(trim);
        pool.close().await;
        until("the trimmer's task to end", || Arc::strong_count(&releases) == 2).await;
    }
}
