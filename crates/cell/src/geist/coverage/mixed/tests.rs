use super::*;
use engine::{actions::Action, geist::Owner};
use std::sync::atomic::{AtomicU64, Ordering};

async fn host() -> (Arc<Engine>, Arc<Host>, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let host = prepare(&engine, "private".into(), root.path().into()).unwrap();
    (engine, host, root)
}

async fn read(engine: &Engine, actor: Option<&str>, query: &Value) -> Result<Value, String> {
    engine.geist(actor, Request::Discover { owner: "native".into(), query: query.clone() })
        .await.map_err(error)
}

async fn next(engine: &Engine, actor: Option<&str>, query: &Value) -> Value {
    let reply = read(engine, actor, query).await.unwrap();
    assert_eq!(reply["coverage"], "truncated", "{reply}");
    assert!(reply["cursor"].is_string());
    let mut continuation = query.clone();
    continuation["cursor"] = reply["cursor"].clone();
    continuation
}

#[tokio::test]
async fn mixed_discovery_follows_a_saved_read_to_records_automation_and_result_channels() {
    let (engine, _, _root) = host().await;
    let uid = engine.act(Action::CreateRecord { slug: None, kind: nucleus::RecordKind::Plain,
        head: "Inventory".into(), body: "not projected".into(), quantity: 1.0 }, None)
        .await.unwrap().created.unwrap();
    let saved: Request = serde_json::from_value(json!({"do":"install","draft":{
        "name":"Stock correction","budget_ms":30000,"runtime":"rule",
        "reads":{"inventory":{"owner":"protein","member":"record","version":1,
            "subject":uid,"args":{"fields":["uid","head","quantity"],"limit":1}}},
        "actions":[{"call":{"owner":"engine","member":"set-quantity-exact",
            "version":1,"subject":uid,"args":{"amount":"2"}}}],
        "result":{"exists":"/reads/inventory/0"}
    }})).unwrap();
    let installed = engine.geist(None, saved).await.unwrap();
    let binding = &installed["binding"];
    let query = json!({"mixed":[
        {"owner":"geist","saved":{"binding":binding}},
        {"owner":"protein","saved":{"binding":binding,"read":"inventory"}}
    ],"limit":1,"bytes":4096,"skew_ms":5000});
    let first = read(&engine, None, &query).await.unwrap();
    let policy = &first["entries"][0]["projection"];
    assert_eq!(policy["name"], "Stock correction");
    assert_eq!(policy["sources"]["inventory"]["owner"], "protein");
    assert_eq!(policy["channels"][0]["member"], "set-quantity-exact");
    assert_eq!(policy["result"], true);
    assert_eq!(first["kind"], "sampled");
    assert_eq!(first["coverage"], "truncated");
    let mut second = query.clone();
    second["cursor"] = first["cursor"].clone();
    let records = read(&engine, None, &second).await.unwrap();
    assert_eq!(records["revisions"], first["revisions"]);
    assert_eq!(records["coverage"], "complete");
    assert!(records["cursor"].is_null());
    let row = &records["entries"][0]["projection"]["rows"][0];
    assert_eq!(row["uid"], uid);
    assert_eq!(row["head"], "Inventory");
    assert!(row.get("body").is_none());
    assert!(read(&engine, None, &second).await.is_err()); // consumed
    let stale = next(&engine, None, &query).await;
    engine.append_user(&uid, 3.0).await.unwrap();
    assert!(read(&engine, None, &stale).await.unwrap_err().contains(STALE));
    let stale = next(&engine, None, &query).await;
    engine.geist(None, Request::Change { binding: serde_json::from_value(binding.clone()).unwrap(),
        change: Change::Enable }).await.unwrap();
    assert!(read(&engine, None, &stale).await.unwrap_err().contains(STALE));
}

#[derive(Default)]
struct Parts(AtomicU64);

#[async_trait::async_trait]
impl Owner for Parts {
    async fn handle(&self, _: Option<&str>, intent: Intent) -> Result<Value, String> {
        let Intent::Discover(args) = intent else { return Err("Discovery only".into()); };
        if args["slow"] == true { tokio::time::sleep(Duration::from_millis(40)).await; }
        let size = args["size"].as_u64().unwrap_or(4).min(4096) as usize;
        Ok(json!({"revision":self.0.load(Ordering::Relaxed),"part":"a".repeat(size)}))
    }
}

fn parts() -> Value {
    json!({"mixed":[{"owner":"table"},{"owner":"seat"}],"limit":1,"bytes":4096,"skew_ms":5000})
}

#[tokio::test]
async fn mixed_discovery_pins_order_budget_live_owners_and_members_outside_the_next_page() {
    let (engine, host, _root) = host().await;
    let table = Arc::new(Parts::default());
    let _t = engine.behaviors.attach("table".into(), table.clone()).unwrap();
    let chair = engine.behaviors.attach("seat".into(), Arc::new(Parts::default())).unwrap();
    let q = parts();
    for (field, changed) in [("bytes", json!(2048)), ("skew_ms", json!(500)), ("limit", json!(2))] {
        let mut invalid = next(&engine, None, &q).await;
        invalid[field] = changed;
        assert!(read(&engine, None, &invalid).await.unwrap_err().contains(STALE));
    }
    let mut reordered = next(&engine, None, &q).await;
    reordered["mixed"].as_array_mut().unwrap().reverse();
    assert!(read(&engine, None, &reordered).await.unwrap_err().contains(STALE));
    let mut changed = next(&engine, None, &q).await;
    changed["mixed"][1]["query"] = json!({"name":"different"});
    assert!(read(&engine, None, &changed).await.unwrap_err().contains(STALE));
    let stale = next(&engine, None, &q).await;
    table.0.fetch_add(1, Ordering::Relaxed);
    assert!(read(&engine, None, &stale).await.unwrap_err().contains(STALE));
    let remount = next(&engine, None, &q).await;
    drop(chair);
    let seat = engine.behaviors.attach("seat".into(), Arc::new(Parts::default())).unwrap();
    assert!(read(&engine, None, &remount).await.unwrap_err().contains(STALE));
    let expired = next(&engine, None, &q).await;
    // Advance only this private continuation's expiry, no wall-clock sleeps.
    host.discovery.0.lock().unwrap()[0].expires = Instant::now();
    assert!(read(&engine, None, &expired).await.unwrap_err().contains(STALE));
    let mut clipped = parts();
    clipped["limit"] = json!(2);
    clipped["bytes"] = json!(1024);
    for part in clipped["mixed"].as_array_mut().unwrap() {
        part["query"] = json!({"size":420});
    }
    let small = read(&engine, None, &clipped).await.unwrap();
    assert_eq!(small["coverage"], "truncated");
    assert_eq!(small["entries"].as_array().unwrap().len(), 1);
    assert!(nucleus::json::encoded_len(&small).unwrap() <= 1024);
    clipped["mixed"][0]["query"]["size"] = json!(2048);
    assert!(read(&engine, None, &clipped).await.unwrap_err().contains(SMALLER));
    let mut slow = parts();
    slow["mixed"][1]["query"] = json!({"slow":true});
    slow["skew_ms"] = json!(1);
    assert!(read(&engine, None, &slow).await.unwrap_err().contains(STALE));
    let absent = next(&engine, None, &q).await;
    drop(seat);
    assert!(read(&engine, None, &absent).await.unwrap_err().contains(UNAVAILABLE));
}

#[tokio::test]
async fn mixed_discovery_never_crosses_principals_hosts_or_a_reissued_grant() {
    let (engine, _host, _root) = host().await;
    let pool = &engine.store.pool;
    let role = store::auth::ensure_role(pool, "observer").await.unwrap();
    let read_id = store::auth::ensure_permission(pool, "record", "read").await.unwrap();
    store::auth::grant(pool, role, read_id).await.unwrap();
    let user = |name| store::auth::create_person_login(pool, "Observer", name, "fixture", role);
    let alice = user("alice").await.unwrap();
    let bob = user("bob").await.unwrap();
    let _t = engine.behaviors.attach("table".into(), Arc::new(Parts::default())).unwrap();
    let _s = engine.behaviors.attach("seat".into(), Arc::new(Parts::default())).unwrap();
    let query = parts();
    let open = next(&engine, Some(&alice), &query).await;
    assert!(read(&engine, Some(&bob), &open).await.unwrap_err().contains(STALE));
    assert!(read(&engine, None, &open).await.unwrap_err().contains(STALE));
    let (other, _, _storage) = host().await;
    assert!(read(&other, None, &open).await.unwrap_err().contains(STALE));
    assert_eq!(read(&engine, Some(&alice), &open).await.unwrap()["coverage"], "complete");
    let stale = next(&engine, Some(&alice), &query).await;
    let before = store::auth::person_access(pool, &alice).await.unwrap().unwrap();
    let changed = store::auth::compare_and_set_read_filter(pool, &alice, Some("[]"), before.revision)
        .await.unwrap();
    store::auth::compare_and_set_read_filter(pool, &alice, None, changed.revision).await.unwrap();
    assert!(read(&engine, Some(&alice), &stale).await.unwrap_err().contains(STALE));
    let restored = next(&engine, Some(&alice), &query).await;
    store::auth::revoke(pool, role, read_id).await.unwrap();
    store::auth::grant(pool, role, read_id).await.unwrap();
    assert!(read(&engine, Some(&alice), &restored).await.unwrap_err().contains(STALE));
    for _ in 0..MAX_CALLER { let _ = next(&engine, Some(&alice), &query).await; }
    assert!(read(&engine, Some(&alice), &query).await.is_err());
    let independent = next(&engine, Some(&bob), &query).await;
    assert_eq!(read(&engine, Some(&bob), &independent).await.unwrap()["coverage"], "complete");
    store::auth::revoke(pool, role, read_id).await.unwrap();
    assert!(read(&engine, Some(&alice), &query).await.is_err());
}
