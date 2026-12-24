use std::{
    sync::{
        Arc, Weak,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

use sqlx::{SqlitePool, pool::CloseEvent, sqlite::SqlitePoolOptions};
use tokio::{sync::Notify, time::Instant};

const IDLE: Duration = Duration::from_secs(30);

struct Releases {
    epoch: Instant,
    last_ms: AtomicU64,
    count: AtomicU64,
    own: AtomicU32,
    wake: Notify,
}

impl Releases {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn released(&self) {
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
        self.last_ms.fetch_max(self.now_ms(), Ordering::SeqCst);
        self.count.fetch_add(1, Ordering::SeqCst);
        self.wake.notify_one();
    }

    fn idle_for(&self) -> Duration {
        Duration::from_millis(
            self.now_ms()
                .saturating_sub(self.last_ms.load(Ordering::SeqCst)),
        )
    }
}

pub(crate) struct Prepared(Arc<Releases>);

pub(crate) fn prepare(options: SqlitePoolOptions) -> (SqlitePoolOptions, Prepared) {
    let releases = Arc::new(Releases {
        epoch: Instant::now(),
        last_ms: AtomicU64::new(0),
        count: AtomicU64::new(0),
        own: AtomicU32::new(0),
        wake: Notify::new(),
    });
    let reported = Arc::clone(&releases);
    let options =
        options
            .idle_timeout(None)
            .max_lifetime(None)
            .after_release(move |_connection, _meta| {
                reported.released();
                Box::pin(async { Ok(true) })
            });
    (options, Prepared(releases))
}

impl Prepared {
    pub(crate) fn start(self, pool: &SqlitePool) -> Option<Arc<Trim>> {
        self.start_after(pool, IDLE)
    }

    fn start_after(self, pool: &SqlitePool, idle: Duration) -> Option<Arc<Trim>> {
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        let trim = Arc::new(Trim { pool: pool.clone() });
        runtime.spawn(run(Arc::downgrade(&trim), self.0, pool.close_event(), idle));
        Some(trim)
    }
}

#[derive(Debug)]
pub(crate) struct Trim {
    pool: SqlitePool,
}

async fn run(trim: Weak<Trim>, releases: Arc<Releases>, mut closed: CloseEvent, idle: Duration) {
    let mut handled = 0;
    loop {
        while releases.count.load(Ordering::SeqCst) == handled {
            tokio::select! {
                () = &mut closed => return,
                () = releases.wake.notified() => {}
            }
        }
        let seen = loop {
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
        let Some(trim) = trim.upgrade() else { return };
        trim_pool(&trim.pool, &releases).await;
        handled = seen;
    }
}

async fn trim_pool(pool: &SqlitePool, releases: &Releases) {
    while pool.size() > 1 {
        let Some(connection) = pool.try_acquire() else {
            break;
        };
        let _ = connection.close().await;
    }
    if pool.size() == 1
        && let Some(mut connection) = pool.try_acquire()
    {
        let _ = sqlx::query("PRAGMA shrink_memory")
            .persistent(false)
            .execute(&mut *connection)
            .await;
        releases.own.fetch_add(1, Ordering::SeqCst);
        drop(connection);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};

    async fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {what}"
            );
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

        let mut burst = Vec::new();
        for _ in 0..4 {
            burst.push(pool.acquire().await.unwrap());
        }
        assert_eq!(pool.size(), 4);
        tokio::time::sleep(idle * 3).await;
        assert_eq!(pool.size(), 4, "a connection in use is never closed");
        drop(burst);

        until("the idle connections to close", || {
            pool.size() == 1 && pool.num_idle() == 1
        })
        .await;
        let kept: i64 = sqlx::query_scalar("SELECT value FROM kept")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(kept, 7);

        until("the last trim to end", || {
            pool.size() == 1 && pool.num_idle() == 1 && releases.own.load(Ordering::SeqCst) == 0
        })
        .await;
        tokio::time::sleep(idle * 3).await;
        let rested = releases.count.load(Ordering::SeqCst);
        tokio::time::sleep(idle * 5).await;
        assert_eq!(
            releases.count.load(Ordering::SeqCst),
            rested,
            "no release at rest"
        );
        assert_eq!(releases.own.load(Ordering::SeqCst), 0);
        assert_eq!(
            (pool.size(), pool.num_idle()),
            (1, 1),
            "the warm connection stays"
        );

        let mut burst = Vec::new();
        for _ in 0..3 {
            burst.push(pool.acquire().await.unwrap());
        }
        assert_eq!(pool.size(), 3);
        drop(burst);
        until("the second burst's connections to close", || {
            pool.size() == 1
        })
        .await;

        drop(trim);
        pool.close().await;
        until("the trimmer's task to end", || {
            Arc::strong_count(&releases) == 2
        })
        .await;
    }
}
