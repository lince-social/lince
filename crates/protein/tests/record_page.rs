#[path = "support/record_scale.rs"]
mod scale;

use protein::execute;
use scale::{request, seed};
use store::{Store, sqlx::query};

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
