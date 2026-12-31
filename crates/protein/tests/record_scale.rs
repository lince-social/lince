use protein::{Protein, execute};
use serde_json::{from_value, json, to_vec};
use std::{
    env::var,
    hash::{DefaultHasher, Hash, Hasher},
    time::Instant,
};
use store::{Store, sqlx::query};

async fn seed(store: &Store, records: i64, degree: i64) {
    let mut tx = store.pool.begin().await.unwrap();
    query("WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n < ?)
           INSERT INTO record(uid, slug, kind, head, body, quantity_mantissa, created_at, updated_at)
           SELECT printf('r_%026d', n), printf('sample-%d', n),
                  CASE n % 4 WHEN 0 THEN 'rule' ELSE 'plain' END,
                  printf('Sample %05d', (n * 7919) % ?), printf('Notes %d %.*c', n, 1024, 'x'),
                  CAST((n % 101) - 50 AS TEXT), '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'
           FROM seq")
        .bind(records).bind(records).execute(&mut *tx).await.unwrap();
    for i in 0..=degree {
        let predicate = format!("c_{i:026}");
        query("INSERT INTO concept(uid, canonical_name, created_at) VALUES(?, ?, '2026-01-01T00:00:00Z')")
            .bind(&predicate).bind(format!("sample-{i}")).execute(&mut *tx).await.unwrap();
        query(
            "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n < ?)
               INSERT INTO record_assertion(uid, subject_uid, predicate_uid, object_uid, created_at)
               SELECT printf('a_%026d', n + ? * ?), printf('r_%026d', n), ?,
                      CASE WHEN ? > 0 THEN printf('r_%026d', 1 + (n-1 + ? * 43) % ?) END,
                      '2026-01-01T00:00:00Z' FROM seq",
        )
        .bind(records)
        .bind(i)
        .bind(records)
        .bind(&predicate)
        .bind(i)
        .bind(i)
        .bind(records)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
}

fn request(mode: &str, changes: usize) -> Protein {
    let mut q = json!({"source":"record", "limit":500});
    let filters = if mode == "count" {
        q["aggregate"] = json!({"op":"count","by":"kind"});
        changes - 1
    } else {
        if mode == "graph" {
            q["include"] = json!({"links":{"kinds":["*"],"depth":1}});
        }
        changes
    };
    if filters > 0 {
        let mut predicates = vec![json!({"kind_eq":"plain"})];
        if filters >= 2 {
            predicates.push(json!({"quantity_gte":"-25"}));
        }
        for i in 2..filters {
            predicates.push(json!({"not":{"quantity_eq":(i*3 - 5).to_string()}}));
        }
        q["where"] = json!([{"all":predicates}]);
    }
    from_value(q).unwrap()
}

#[tokio::test]
#[ignore = "file-backed Protein scale matrix for optimized builds"]
async fn record_scale() {
    let dir = var("LINCE_SCALE_DIR").unwrap();
    for (n, degree) in [(500, 0), (5000, 2), (15000, 0), (15000, 3), (15000, 10)] {
        let store = Store::open(&format!("sqlite://{dir}/{n}-{degree}.db"))
            .await
            .unwrap();
        seed(&store, n, degree).await;
        for mode in ["records", "graph", "count"] {
            for changes in [1, 2, 10, 20] {
                let q = request(mode, changes);
                let mut samples = Vec::new();
                let mut reference = None;
                for _ in 0..6 {
                    let start = Instant::now();
                    let rows = execute(&store, &q).await.unwrap();
                    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
                    assert!(!rows.is_empty());
                    if n >= 5000 && mode != "count" {
                        assert_eq!(rows.len(), 500);
                    }
                    if mode == "graph" && degree > 0 {
                        assert_eq!(
                            rows[0]["links"].as_array().unwrap().len(),
                            degree as usize * 2
                        );
                    }
                    let mut hash = DefaultHasher::new();
                    to_vec(&rows).unwrap().hash(&mut hash);
                    let check = (rows.len(), hash.finish());
                    assert_eq!(*reference.get_or_insert(check), check);
                    samples.push(elapsed);
                }
                let first = samples.remove(0);
                samples.sort_by(f64::total_cmp);
                let (rows, hash) = reference.unwrap();
                println!(
                    "SCALE records={n} links={} mode={mode} changes={changes} rows={rows} hash={hash:016x} first_ms={first:.2} median_ms={:.2} max_ms={:.2}",
                    n * degree,
                    samples[2],
                    samples[4]
                );
            }
        }
        store.pool.close().await;
    }
}

#[tokio::test]
async fn bounded_records_match_general_selection_and_binary_link_order() {
    use protein::Predicate;
    use store::assertions::{all_binary, binary_touching};
    let store = Store::open("sqlite::memory:").await.unwrap();
    seed(&store, 60, 3).await;
    query("UPDATE record SET head = 'Ångström', quantity_mantissa='90071992547409935',quantity_scale=1 WHERE slug IN ('sample-2','sample-3')")
        .execute(&store.pool).await.unwrap();
    query("UPDATE record SET head = 'ångström' WHERE slug='sample-1'")
        .execute(&store.pool)
        .await
        .unwrap();
    for mode in ["records", "graph", "count"] {
        for changes in [1, 2, 10, 20] {
            let mut fast = request(mode, changes);
            fast.limit = Some(11);
            let mut reference = fast.clone();
            reference
                .filter
                .push(Predicate::Not(Box::new(Predicate::UidEq("missing".into()))));
            assert_eq!(
                execute(&store, &fast).await.unwrap(),
                execute(&store, &reference).await.unwrap()
            );
        }
    }
    let all = all_binary(&store.pool).await.unwrap();
    let ids = [all[0].subject_uid.as_str(), all[0].object_uid.as_str()];
    for kinds in [
        None,
        Some(vec![all[0].predicate_uid.clone()]),
        Some(Vec::new()),
    ] {
        let page = binary_touching(&store.pool, &ids, kinds.as_deref())
            .await
            .unwrap();
        let expected = all
            .iter()
            .filter(|a| {
                (ids.contains(&a.subject_uid.as_str()) || ids.contains(&a.object_uid.as_str()))
                    && kinds.as_ref().is_none_or(|k| k.contains(&a.predicate_uid))
            })
            .map(|a| &a.uid)
            .collect::<Vec<_>>();
        assert_eq!(page.iter().map(|a| &a.uid).collect::<Vec<_>>(), expected);
    }
}
