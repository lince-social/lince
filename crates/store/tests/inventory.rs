use nucleus::inventory::{Bucket, Lot, LotPrice, Movement, Operation};
use store::{
    Store,
    inventory::{self, offline},
};

fn lot() -> Lot {
    Lot {
        resource: "grain".into(),
        unit: "kg".into(),
        scale: 3,
        lot: "supplier-17".into(),
        location: "mill".into(),
        owner: "co-op".into(),
        custodian: "miller".into(),
    }
}

fn operation(id: &str, stock: &Lot, quantity: u64, movement: Movement, day: i64) -> Operation {
    Operation {
        request: id.into(),
        evidence: format!("evidence-{id}"),
        effective_at: day,
        stock: stock.clone(),
        quantity,
        movement,
    }
}

fn receipt(id: &str, lot: &Lot, n: u64) -> Operation {
    operation(
        id,
        lot,
        n,
        Movement::Receive {
            price: Some(LotPrice {
                currency: "BRL".into(),
                currency_scale: 2,
                minor_cost: 500,
                per_minor_units: 1000,
            }),
        },
        1,
    )
}

fn reserve(id: &str, lot: &Lot, n: u64, cell: Option<&str>) -> Operation {
    operation(
        id,
        lot,
        n,
        Movement::Reserve {
            order: "order-1".into(),
            from_cell: cell.map(str::to_owned),
        },
        2,
    )
}

async fn accept(s: &Store, op: &Operation, learned: i64) -> inventory::Receipt {
    inventory::accept(&s.pool, &op.stock.owner, "host", op, learned)
        .await
        .unwrap()
}

#[tokio::test]
async fn race_grind_deliver_trace_and_correct() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("inventory.sqlite").display());
    let s = Store::open(&url).await.unwrap();
    let raw = lot();
    accept(&s, &receipt("receipt", &raw, 100), 1).await;
    let a = reserve("a", &raw, 61, None);
    let b = reserve("b", &raw, 61, None);
    let (a, b) = tokio::join!(
        inventory::accept(&s.pool, "co-op", "host", &a, 2),
        inventory::accept(&s.pool, "co-op", "host", &b, 2)
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let mill = operation(
        "mill",
        &raw,
        61,
        Movement::Produce {
            order: "order-1".into(),
            output_lot: "batch".into(),
            yield_num: 4,
            yield_den: 5,
        },
        3,
    );
    assert_eq!(
        mill.postings()
            .unwrap()
            .iter()
            .filter(|l| l.bucket == Bucket::Rounding)
            .count(),
        2
    );
    accept(&s, &mill, 3).await;
    let output = Lot {
        lot: "batch".into(),
        ..raw.clone()
    };
    assert_eq!(
        inventory::balance(&s.pool, &output, &Bucket::Available)
            .await
            .unwrap(),
        49
    );
    assert_eq!(
        inventory::balance(&s.pool, &raw, &Bucket::Loss)
            .await
            .unwrap(),
        12
    );
    accept(&s, &reserve("reserve-output", &output, 20, None), 4).await;
    let deliver = operation(
        "delivery",
        &output,
        7,
        Movement::Deliver {
            order: "order-1".into(),
        },
        5,
    );
    let first = accept(&s, &deliver, 5).await;
    let replay = accept(&s, &deliver, 6).await;
    assert!(replay.replay);
    assert_eq!(first.revision, replay.revision);
    assert_eq!(
        inventory::balance(&s.pool, &output, &Bucket::Reserved("order-1".into()))
            .await
            .unwrap(),
        13
    );
    let lineage = inventory::origins(&s.pool, "co-op", "grain", "batch")
        .await
        .unwrap();
    assert_eq!(
        lineage.iter().map(|o| o.lot.as_str()).collect::<Vec<_>>(),
        ["batch", "supplier-17"]
    );
    assert_eq!(lineage[1].evidence, "evidence-receipt");
    assert_eq!(
        lineage[1].price.as_ref().unwrap().value(100),
        Some((50000, 1000))
    );
    let correction = operation("short", &raw, 3, Movement::Return, 1);
    accept(&s, &correction, 8).await;
    for (effective, learned, expected) in [(1, 7, 100), (1, 8, 97), (9, 7, 39), (9, 8, 36)] {
        assert_eq!(
            inventory::as_of(&s.pool, &raw, &Bucket::Available, effective, learned)
                .await
                .unwrap(),
            expected
        );
    }
    let unbalanced:i64=store::sqlx::query_scalar("SELECT COUNT(*) FROM (SELECT revision FROM inventory_posting GROUP BY revision HAVING SUM(delta) != 0)")
        .fetch_one(&s.pool).await.unwrap();
    assert_eq!(unbalanced, 0);
}

#[tokio::test]
async fn offline_wallet_reconnect_and_retry() {
    let host = Store::open_memory().await.unwrap();
    let cell = Store::open_memory().await.unwrap();
    let raw = lot();
    accept(&host, &receipt("stock", &raw, 9), 1).await;
    let grant = operation(
        "grant",
        &raw,
        5,
        Movement::Grant {
            cell: "field".into(),
        },
        2,
    );
    accept(&host, &grant, 2).await;
    offline::install(&cell.pool, "field", &grant).await.unwrap();
    let request = reserve("field-request", &raw, 4, Some("field"));
    offline::reserve(&cell.pool, "field", "grant", &request)
        .await
        .unwrap();
    offline::install(&cell.pool, "field", &grant).await.unwrap();
    offline::reserve(&cell.pool, "field", "grant", &request)
        .await
        .unwrap();
    assert!(
        offline::reserve(
            &cell.pool,
            "field",
            "grant",
            &reserve("excess", &raw, 2, Some("field"))
        )
        .await
        .is_err()
    );
    assert!(
        inventory::accept(&host.pool, "co-op", "other", &request, 3)
            .await
            .is_err()
    );
    let queue = offline::pending(&cell.pool, "co-op", 10).await.unwrap();
    assert_eq!(queue.as_slice(), std::slice::from_ref(&request));
    for replay in [false, true] {
        assert_eq!(
            inventory::accept(&host.pool, "co-op", "field", &queue[0], 3)
                .await
                .unwrap()
                .replay,
            replay
        );
    }
    offline::acknowledge(&cell.pool, &request).await.unwrap();
    assert!(
        offline::pending(&cell.pool, "co-op", 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        inventory::balance(&host.pool, &raw, &Bucket::Allotted("field".into()))
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn scales_overflow_and_namespace_isolation() {
    let s = Store::open_memory().await.unwrap();
    let raw = lot();
    let wide = receipt("shared", &raw, u64::MAX);
    accept(&s, &wide, 1).await;
    assert_eq!(
        inventory::balance(&s.pool, &raw, &Bucket::Available)
            .await
            .unwrap(),
        i128::from(u64::MAX)
    );
    assert!(
        inventory::accept(&s.pool, "co-op", "host", &receipt("shared", &raw, 42), 2)
            .await
            .is_err()
    );
    let other = Lot {
        owner: "other".into(),
        ..raw.clone()
    };
    let mut own = receipt("shared", &other, 42);
    own.evidence = "private".into();
    accept(&s, &own, 2).await;
    assert_eq!(
        inventory::origins(&s.pool, "other", "grain", "supplier-17")
            .await
            .unwrap()[0]
            .evidence,
        "private"
    );
    let wrong = Lot {
        scale: 0,
        ..raw.clone()
    };
    assert!(
        inventory::accept(&s.pool, "co-op", "host", &receipt("bad", &wrong, 42), 2)
            .await
            .is_err()
    );
    assert_eq!(
        inventory::as_of(&s.pool, &raw, &Bucket::Available, 1, 1)
            .await
            .unwrap(),
        i128::from(u64::MAX)
    );
}

#[tokio::test]
#[ignore = "isolated D13.13 million-posting measurement"]
async fn million_postings() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("inventory.sqlite").display());
    let store = Store::open(&url).await.unwrap();
    let stock = lot();
    let start = std::time::Instant::now();
    for n in 0..500_000 {
        accept(&store, &receipt(&format!("supplier-{n}"), &stock, 1), n).await;
    }
    let commits = start.elapsed();
    let read = std::time::Instant::now();
    assert_eq!(
        inventory::balance(&store.pool, &stock, &Bucket::Available)
            .await
            .unwrap(),
        500_000
    );
    let balance = read.elapsed();
    let rows: i64 = store::sqlx::query_scalar("SELECT COUNT(*) FROM inventory_posting")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(rows, 1_000_000);
    assert_eq!(
        inventory::as_of(&store.pool, &stock, &Bucket::Available, 1, 499_900)
            .await
            .unwrap(),
        499_901
    );
    eprintln!("postings={rows} commits={commits:?} balance_read={balance:?}");
}
