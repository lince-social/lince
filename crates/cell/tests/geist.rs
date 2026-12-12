//! Public Cell entry points only. Exercise two native owners and one owner
//! unknown to the Cell at compile time. No fixtures share the operator's data.
use engine::{
    Engine,
    actions::Action,
    geist::{Intent, Owner},
};
use nucleus::geist::Request;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

async fn host() -> (Arc<Engine>, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    cell::geist::install(&engine, "private".into(), root.path().to_owned()).unwrap();
    (engine, root)
}

async fn call(engine: &Engine, v: Value) -> Result<Value, String> {
    let req: Request = serde_json::from_value(v).map_err(|e| e.to_string())?;
    engine.geist(None, req).await.map_err(|e| e.to_string())
}

async fn enable(engine: &Engine, draft: Value) -> Value {
    let saved = call(engine, json!({"do":"install","draft":draft}))
        .await
        .unwrap();
    assert_eq!(saved["status"], "inert");
    let id = &saved["binding"];
    assert!(
        call(
            engine,
            json!({"do":"invoke","binding":id,"ticket":"disabled"})
        )
        .await
        .is_err()
    );
    call(
        engine,
        json!({"do":"change","change":"enable","binding":id}),
    )
    .await
    .unwrap();
    id.clone()
}

async fn record(engine: &Engine) -> String {
    engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: "Inventory".into(),
                body: String::new(),
                quantity: 1.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap()
}

async fn quantity(engine: &Engine, id: &str) -> f64 {
    store::records::quantity(&engine.store.pool, id)
        .await
        .unwrap()
        .unwrap()
        .to_f64()
}

#[tokio::test]
async fn native_query_to_exact_change_is_reviewable_replayable_and_idempotent() {
    let (engine, _root) = host().await;
    let uid = record(&engine).await;
    let draft = json!({
        "name":"Stock correction","budget_ms":30000,"runtime":"rule",
        "reads":{"before":{"owner":"protein","member":"record","version":1,"subject":uid}},
        "initial":{"n":0},"memory":{"n":{"add":[{"read":"/memory/n"},{"literal":1}]}},
        "actions":[{"call":{"owner":"engine","member":"set-quantity-exact","version":1,"subject":uid,"args":{"amount":"1"}},
        "slots":{"/amount":{"domain":{"choice":["1","1.25","2.50"]},"value":{"read":"/event/value"}}}}],
        "result":{"exists":"/reads/before/0"}
    });
    let preview = call(
        &engine,
        json!({"do":"preview","draft":draft,"event":{"value":"1.25"}}),
    )
    .await
    .unwrap();
    assert_eq!(preview["decision"]["result"], true);
    assert_eq!(quantity(&engine, &uid).await, 1.);
    let id = enable(&engine, draft).await;
    let ask = json!({"do":"invoke","binding":id,"event":{"value":"2.50"},"ticket":"correct","review":true});
    let proposal = call(&engine, ask.clone()).await.unwrap();
    assert_eq!(proposal["status"], "proposed");
    assert_eq!(quantity(&engine, &uid).await, 1.);
    let confirm = json!({"do":"review","binding":id,"ticket":"correct","accept":true});
    let outcome = call(&engine, confirm.clone()).await.unwrap();
    assert_eq!(outcome["status"], "committed");
    assert_eq!(quantity(&engine, &uid).await, 2.5);
    assert_eq!(call(&engine, ask.clone()).await.unwrap(), outcome);
    assert!(call(&engine, confirm).await.is_err());
    let mut conflict = ask;
    conflict["event"]["value"] = json!("1");
    assert!(call(&engine, conflict).await.is_err());
    let replay = call(
        &engine,
        json!({"do":"replay","binding":id,"ticket":"correct"}),
    )
    .await
    .unwrap();
    assert_eq!(replay["matches"], true);
    assert_eq!(replay["external_calls"], 0);
    let state = call(&engine, json!({"do":"inspect","binding":id}))
        .await
        .unwrap();
    assert_eq!(state["memory"]["n"], 1.);
    assert_eq!(state["sequence"], 1);
}

#[derive(Default)]
struct NewFeature {
    epoch: AtomicU64,
    effect: AtomicU64,
    releases: AtomicU64,
}

#[async_trait::async_trait]
impl Owner for NewFeature {
    async fn handle(&self, actor: Option<&str>, request: Intent) -> Result<Value, String> {
        if actor.is_some() {
            return Err("Private channel".into());
        }
        let current = json!(self.epoch.load(Ordering::Acquire));
        match request {
            Intent::Describe(_) => Ok(json!({"members":["sample","write"]})),
            Intent::Discover(_) => Ok(json!({"subjects":["part-a"]})),
            Intent::Read(_) => Ok(current),
            Intent::Check(_) => Ok(json!({"guard":current,"review":true})),
            Intent::Apply { call, guard, .. } if guard == current => {
                let amount = call.args["level"].as_u64().ok_or("Invalid level")?;
                self.effect.store(amount, Ordering::Release);
                if amount == 13 {
                    return Err("Lost acknowledgment".into());
                }
                Ok(json!({"accepted":amount}))
            }
            Intent::Apply { .. } => Err("Replaced".into()),
            Intent::Release(_) => {
                self.releases.fetch_add(1, Ordering::Relaxed);
                Ok(Value::Null)
            }
        }
    }
}

#[tokio::test]
async fn unrelated_extension_rechecks_target_and_handles_lost_acknowledgement() {
    let (engine, _root) = host().await;
    let feature = Arc::new(NewFeature::default());
    let lease = engine
        .behaviors
        .attach("extension".into(), feature.clone())
        .unwrap();
    let draft = json!({"name":"Delegated","runtime":"rule","budget_ms":10000,
        "reads":{},"actions":[{"call":{"owner":"extension","member":"write","version":1,"subject":"part-a",
        "args":{"level":0}},"slots":{"/level":{"value":{"read":"/event"},"domain":{"integer":{"min":0,"max":20}}}}}]});
    let id = enable(&engine, draft).await;
    let run = |ticket: &str, n: u64| json!({"do":"invoke","ticket":ticket,"binding":id,"event":n});
    let accept = |ticket: &str| json!({"do":"review","ticket":ticket,"binding":id,"accept":true});
    assert!(call(&engine, run("bad", 99)).await.is_err());
    assert_eq!(
        call(&engine, run("old", 5)).await.unwrap()["status"],
        "proposed"
    );
    feature.epoch.fetch_add(1, Ordering::AcqRel);
    assert!(call(&engine, accept("old")).await.is_err());
    assert_eq!(feature.effect.load(Ordering::Acquire), 0);
    call(&engine, run("lost", 13)).await.unwrap();
    assert!(call(&engine, accept("lost")).await.is_err());
    assert!(call(&engine, run("lost", 13)).await.is_err());
    assert_eq!(feature.effect.swap(4, Ordering::AcqRel), 13);
    let evidence = json!({"do":"reconcile","binding":id,"ticket":"lost","applied":true,"evidence":"Observed level 13 at owner"});
    assert_eq!(
        call(&engine, evidence).await.unwrap()["status"],
        "committed"
    );
    call(&engine, run("lost", 13)).await.unwrap();
    assert_eq!(feature.effect.load(Ordering::Acquire), 4);
    for change in ["pause", "resume", "release"] {
        call(&engine, json!({"do":"change","binding":id,"change":change}))
            .await
            .unwrap();
    }
    assert_eq!(feature.releases.load(Ordering::Acquire), 2);
    drop(lease);
    assert!(
        call(
            &engine,
            json!({"do":"change","binding":id,"change":"enable"})
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn source_inventory_is_stable_when_a_client_is_missing() {
    let (engine, _root) = host().await;
    let result = call(&engine, json!({"do":"coverage"})).await.unwrap();
    for family in [
        "engine", "protein", "karma", "canvas", "mutation", "scene", "geist",
    ] {
        let row = &result["families"][family];
        assert_eq!(
            row["status"], "described",
            "{family} {:?}",
            row["unmatched"]
        );
        assert!(row["declared"].as_array().is_some_and(|v| !v.is_empty()));
    }
    assert_eq!(result["families"]["workspace"]["status"], "unavailable");
    assert_eq!(result["execution"], "unmeasured");
    assert!(
        call(
            &engine,
            json!({"do":"describe","owner":"engine","member":"create-record"})
        )
        .await
        .is_ok()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn structured_peer_gets_only_selected_channels_and_replay_is_offline() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (engine, root) = host().await;
    let socket = root.path().join("model");
    let server = tokio::net::UnixListener::bind(&socket).unwrap();
    let peer = tokio::spawn(async move {
        let (mut stream, _) = server.accept().await.unwrap();
        let mut bytes = vec![0; stream.read_u32().await.unwrap() as usize];
        stream.read_exact(&mut bytes).await.unwrap();
        let req: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(req["inputs"], json!({"meter":2}));
        assert!(!req.to_string().contains("undisclosed"));
        let reply =
            serde_json::to_vec(&json!({"nonce":req["nonce"],"version":1,"outputs":{"label":"ok"}}))
                .unwrap();
        stream.write_u32(reply.len() as u32).await.unwrap();
        stream.write_all(&reply).await.unwrap();
    });
    call(
        &engine,
        json!({"do":"provider","name":"local","socket":socket}),
    )
    .await
    .unwrap();
    let id=enable(&engine,json!({"name":"Classification","budget_ms":30000,"reads":{},
        "runtime":{"structured":{"provider":"local","inputs":{"meter":{"read":"/event/x"}},"outputs":{"label":{"choice":["ok","hold"]}}}},
        "result":{"read":"/model/label"}})).await;
    let run = json!({"do":"invoke","ticket":"read","binding":id,"event":{"x":2,"internal":"undisclosed"}});
    assert_eq!(
        call(&engine, run).await.unwrap()["decision"]["result"],
        "ok"
    );
    peer.await.unwrap();
    call(
        &engine,
        json!({"do":"provider","name":"local","socket":null}),
    )
    .await
    .unwrap();
    let replay = call(&engine, json!({"do":"replay","ticket":"read","binding":id}))
        .await
        .unwrap();
    assert_eq!(replay["matches"], true);
    assert!(
        call(
            &engine,
            json!({"do":"invoke","ticket":"again","binding":id,"event":{"x":2}})
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn another_behavior_is_an_owner_but_approval_never_is() {
    let (engine, _root) = host().await;
    let child = enable(
        &engine,
        json!({"name":"meter","budget_ms":10000,"runtime":"rule",
        "reads":{},"result":{"read":"/event/value"}}),
    )
    .await;
    let draft = json!({"name":"outer","budget_ms":30000,"runtime":"rule",
        "reads":{"child":{"owner":"geist","member":"inspect","version":1,"args":{"binding":child}}},
        "actions":[{"call":{"owner":"geist","member":"invoke","version":1,
            "args":{"binding":child,"event":{"value":42}}}}]});
    let outer = enable(&engine, draft.clone()).await;
    let request = json!({"do":"invoke","binding":outer,"ticket":"try"});
    let first = call(&engine, request.clone()).await.unwrap();
    assert_eq!(first["effects"][0]["result"], 42);
    assert_eq!(first["effects"][0]["binding"], child);
    assert_eq!(call(&engine, request).await.unwrap(), first);
    assert!(
        call(
            &engine,
            json!({"do":"invoke","ticket":first["effects"][0]["ticket"],
        "binding":child,"event":{"value":42}})
        )
        .await
        .is_err()
    );
    let mut escalating = draft;
    escalating["actions"][0]["call"] = json!({"owner":"geist","member":"change","version":1,
        "args":{"binding":child,"change":"enable"}});
    assert!(
        call(&engine, json!({"do":"install","draft":escalating}))
            .await
            .is_err()
    );
    call(
        &engine,
        json!({"do":"change","binding":child,"change":"release"}),
    )
    .await
    .unwrap();
    assert!(
        call(
            &engine,
            json!({"do":"invoke","binding":outer,"ticket":"again"})
        )
        .await
        .is_err()
    );
}
