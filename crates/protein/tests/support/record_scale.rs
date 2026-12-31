use protein::Protein;
use serde_json::{from_value, json};
use store::{Store, sqlx::query};
pub async fn seed(store: &Store, records: i64, degree: i64) {
    let mut tx = store.pool.begin().await.unwrap();
    query(
        "INSERT INTO record(uid, kind, head, organ_uid, created_at, updated_at)
           VALUES(printf('r_%026d',0), 'organ', 'Scale fixture', printf('r_%026d',0),
           '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    query("WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n < ?)
           INSERT INTO record(uid, slug, kind, head, body, quantity_mantissa, organ_uid, created_at, updated_at)
           SELECT printf('r_%026d', n), printf('sample-%d', n),
                  CASE n % 4 WHEN 0 THEN 'rule' ELSE 'plain' END,
                  printf('Sample %05d', (n * 7919) % ?), printf('Notes %d %.*c', n, 1024, 'x'),
                  CAST((n % 101) - 50 AS TEXT), printf('r_%026d',0), '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'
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

pub fn request(mode: &str, changes: usize) -> Protein {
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
