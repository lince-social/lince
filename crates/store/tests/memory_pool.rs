//! An interrupted read must not discard the only connection to an in-memory Cell.
use store::Store;

#[tokio::test]
async fn cancelling_checkout_preserves_the_initialized_cell() {
    let store = Store::open_memory().await.unwrap();
    let pool = &store.pool;
    assert_eq!(pool.options().get_max_connections(), 1);
    assert!(!pool.options().get_test_before_acquire());
    sqlx::query("CREATE TEMP TABLE retained AS SELECT 47 AS marker")
        .execute(pool)
        .await
        .unwrap();
    for _ in 0..32 {
        // Drop the first checkout after one poll, including any pending
        // handoff. A new connection would lose the schema and the marker.
        tokio::select! {
            biased;
            connection = pool.acquire() => drop(connection.unwrap()),
            () = std::future::ready(()) => {}
        }
        let marker: i64 = sqlx::query_scalar("SELECT marker FROM retained")
            .fetch_one(pool).await.unwrap();
        assert_eq!(marker, 47);
    }
    sqlx::query("SELECT 1 FROM record LIMIT 1").fetch_optional(pool).await.unwrap();
}
