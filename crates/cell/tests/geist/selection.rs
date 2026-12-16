use super::*;

#[tokio::test]
async fn selection_pages_use_owner_and_occurrence_and_release_only_the_chosen_revision() {
    let (engine, _root) = host().await;
    let uid = record(&engine).await;
    let other = record(&engine).await;
    let mut expected = Vec::new();
    for i in 0..11 {
        let subject = if i == 10 { &other } else { &uid };
        let draft = json!({
            "name":format!("Drawer {i}"), "runtime":"rule", "budget_ms":30000,
            "reads":{"before":{"owner":"protein","member":"record","version":1,"subject":subject}},
            "actions":[{"call":{"owner":"engine","member":"set-quantity-exact","version":1,
                "subject":subject,"args":{"amount":"2.50"}}}],
            "result":{"exists":"/reads/before/0"}
        });
        let id = enable(&engine, draft).await;
        if i != 10 {
            expected.push(id["uid"].as_str().unwrap().to_owned());
        }
    }
    expected.sort();
    let mut query = json!({"do":"find","status":"enabled","query":"DRAWER",
        "selection":{"owner":"engine","subject":uid}});
    let first = call(&engine, query.clone()).await.unwrap();
    let rows = first["items"].as_array().unwrap();
    assert_eq!(rows.len(), 8);
    assert!(
        rows.iter()
            .all(|row| row["inputs"] == 0 && row["outputs"] == 1 && row.get("draft").is_none())
    );
    assert_eq!(first["next"], expected[7]);
    query["selection"]["after"] = first["next"].clone();
    let second = call(&engine, query.clone()).await.unwrap();
    assert!(second["next"].is_null());
    let found = rows
        .iter()
        .chain(second["items"].as_array().unwrap())
        .map(|r| r["binding"]["uid"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(found, expected);
    let binding = &rows[0]["binding"];
    let release = json!({"do":"change","binding":binding,"change":"release"});
    let mut wrong = release.clone();
    wrong["binding"]["revision"] = json!(2);
    assert!(call(&engine, wrong).await.is_err());
    assert_eq!(call(&engine, release).await.unwrap()["status"], "released");
    query["selection"] = json!({"owner":"protein","subject":uid});
    query["status"] = json!("released");
    let related = call(&engine, query.clone()).await.unwrap();
    assert_eq!(related["items"].as_array().unwrap().len(), 1);
    assert_eq!(related["items"][0]["binding"], *binding);
    assert_eq!(related["items"][0]["inputs"], 1);
    assert_eq!(related["items"][0]["outputs"], 0);
    for selection in [
        json!({"owner":"desktop","subject":uid}),
        json!({"owner":"engine","subject":other}),
    ] {
        query["selection"] = selection;
        assert_eq!(
            call(&engine, query.clone()).await.unwrap()["items"],
            json!([])
        );
    }
    query["selection"]["subject"] = json!("");
    assert!(call(&engine, query).await.is_err());
    assert_eq!(quantity(&engine, &uid).await, 1.);
    assert_eq!(quantity(&engine, &other).await, 1.);
}
