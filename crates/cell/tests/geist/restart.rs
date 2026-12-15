//! Stop between a durable first effect and recovery of the second. Use the
//! real SQLite Record owner and a new process for the interrupted attempt.
use super::*;
use std::{fs, path::Path, process::Command};
use store::sqlx;

const CHILD: &str = "LINCE_GEIST_RESTART_FIXTURE";
const INTERRUPTED: i32 = 73;

async fn reopen(root: &Path) -> Arc<Engine> {
    let url = format!("sqlite://{}", root.join("cell.sqlite").display());
    let engine = Arc::new(Engine::open(&url).await.unwrap());
    cell::geist::install(&engine, "private".into(), root.join("controller")).unwrap();
    engine
}

async fn history(engine: &Engine, binding: &Value) -> Value {
    let rows = call(engine, json!({"do":"history","binding":binding})).await.unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    rows[0].clone()
}

async fn interrupt(root: &Path) -> ! {
    let engine = reopen(root).await;
    let left = record(&engine).await;
    let right = record(&engine).await;
    assert_ne!(left, right);
    let action = |uid: &str, amount: &str| json!({"call":{"owner":"engine","version":1,
        "member":"set-quantity-exact","subject":uid,"args":{"amount":amount}}});
    let mut graph = json!(nucleus::geist::graph::Graph::direct());
    graph["retain"] = json!(true);
    graph["groups"] = json!([{"key":"inventory","actions":[0,1],"atomic":false,
        "lifetime":"once","retry_unapplied":true}]);
    let binding = enable(&engine, json!({
        "name":"Inventory update","budget_ms":30000,"reads":{},"runtime":{"graph":graph},
        "actions":[action(&left,"2.50"),action(&right,"4.50")],
    })).await;
    let invoke = json!({"do":"invoke","binding":binding,"ticket":"count","review":true});
    assert_eq!(call(&engine, invoke.clone()).await.unwrap()["status"], "proposed");
    // Refuse the second append inside its own transaction. Both actions
    // were already valid and reviewed. No substitute owner or fake receipt.
    let pool = &engine.store.pool;
    sqlx::query("CREATE TABLE fixture_blocked(uid TEXT PRIMARY KEY)").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO fixture_blocked VALUES (?)").bind(&right).execute(pool).await.unwrap();
    sqlx::query("CREATE TRIGGER block_second BEFORE INSERT ON fact
        WHEN NEW.record_uid IN (SELECT uid FROM fixture_blocked)
        BEGIN SELECT RAISE(ABORT, 'fixture append unavailable'); END")
        .execute(pool).await.unwrap();
    let approve = json!({"do":"review","binding":binding,"ticket":"count","accept":true});
    assert!(call(&engine, approve).await.is_err());
    let partial = history(&engine, &binding).await;
    assert_eq!(partial["status"], "uncertain", "{partial}");
    assert_eq!(partial["effects"], 1);
    assert_eq!(partial["dispositions"][0]["receipt"], 0);
    assert_eq!(partial["dispositions"][1]["attempts"], 1);
    assert_eq!(partial["dispositions"][1]["id"], partial["uncertain_destination"]);
    assert_eq!(quantity(&engine, &left).await, 2.5);
    assert_eq!(quantity(&engine, &right).await, 1.);
    let observed = json!({"left":left,"right":right,"invoke":invoke,"partial":partial});
    fs::write(root.join("before.json"), serde_json::to_vec(&observed).unwrap()).unwrap();
    // Skip normal destructors, pool close and cache teardown.
    std::process::exit(INTERRUPTED);
}

#[tokio::test]
async fn interrupted_native_delivery_reopens_only_the_unacknowledged_record() {
    if let Ok(nonce) = std::env::var(CHILD) {
        let root = std::env::current_dir().unwrap();
        assert!(root.file_name().unwrap().to_str().unwrap().starts_with("geist-restart-"));
        assert_eq!(fs::read_to_string(root.join("private")).unwrap(), nonce);
        interrupt(&root).await;
    }
    let root = tempfile::Builder::new().prefix("geist-restart-").tempdir().unwrap();
    let nonce = nucleus::new_uid("test");
    fs::write(root.path().join("private"), &nonce).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "restart::interrupted_native_delivery_reopens_only_the_unacknowledged_record",
            "--nocapture", "--test-threads=1"])
        .current_dir(root.path()).env(CHILD, nonce).output().unwrap();
    assert_eq!(child.status.code(), Some(INTERRUPTED), "{} {}",
        String::from_utf8_lossy(&child.stdout), String::from_utf8_lossy(&child.stderr));
    let observed: Value = serde_json::from_slice(&fs::read(root.path().join("before.json")).unwrap()).unwrap();
    let left = observed["left"].as_str().unwrap();
    let right = observed["right"].as_str().unwrap();
    let invoke = &observed["invoke"];
    let binding = &invoke["binding"];
    let engine = reopen(root.path()).await;
    let partial = history(&engine, binding).await;
    assert_eq!(partial, observed["partial"]);
    assert_eq!(quantity(&engine, left).await, 2.5);
    assert_eq!(quantity(&engine, right).await, 1.);
    let mut conflicting = invoke.clone();
    conflicting["event"] = json!({"amount":"99"});
    assert!(call(&engine, conflicting).await.is_err());
    assert!(call(&engine, invoke.clone()).await.is_err());
    assert_eq!(history(&engine, binding).await, partial);

    sqlx::query("DROP TRIGGER block_second").execute(&engine.store.pool).await.unwrap();
    // A repeated first write would undo this independent operator change.
    engine.append_user(left, 1.).await.unwrap();
    let retry = json!({"do":"redeliver","binding":binding,"ticket":"count",
        "evidence":"First Record persisted, second transaction rolled back"});
    let done = call(&engine, retry.clone()).await.unwrap();
    assert_eq!(done["status"], "committed");
    for i in 0..2 {
        let child = &done["children"][i];
        assert_eq!(child["key"], partial["dispositions"][i]["id"]);
        assert_eq!(child["attempts"].as_array().unwrap().len(), i+1);
        assert_eq!(child["receipt"], i);
    }
    assert_eq!(quantity(&engine, left).await, 3.5);
    assert_eq!(quantity(&engine, right).await, 4.5);
    assert!(call(&engine, retry).await.is_err());
    engine.store.pool.close().await;
    drop(engine);
    let engine = reopen(root.path()).await;
    assert_eq!(call(&engine, invoke.clone()).await.unwrap(), done);
    let replay = call(&engine, json!({"do":"replay","binding":binding,"ticket":"count"})).await.unwrap();
    assert_eq!(replay["matches"], true);
    assert_eq!(replay["external_calls"], 0);
    assert_eq!(quantity(&engine, left).await, 3.5);
    assert_eq!(quantity(&engine, right).await, 4.5);
    engine.store.pool.close().await;
}
