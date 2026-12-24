//! Public Cell entry points only. Exercise two native owners and one owner
//! unknown to the Cell at compile time. No fixtures share the operator's data.
#[path = "geist/lifecycle.rs"]
mod lifecycle;
#[path = "geist/selection.rs"]
mod selection;
#[cfg(target_os = "linux")]
#[path = "geist/restart.rs"]
mod restart;
#[cfg(target_os = "linux")]
#[path = "geist/teaching.rs"]
mod teaching;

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
            Intent::Describe(_) => Ok(json!({"version":1,"members":["sample","write"]})),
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
    let before = call(&engine, json!({"do":"coverage"})).await.unwrap();
    assert_eq!(before["extensions"]["extension"]["status"], "described");
    assert_eq!(
        before["extensions"]["extension"]["members"],
        json!(["sample", "write"])
    );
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
    let after = call(&engine, json!({"do":"coverage"})).await.unwrap();
    assert!(after["extensions"].get("extension").is_none());
    assert_eq!(before["declared"], after["declared"]);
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
    for (family, key) in [
        ("jobs", "Wait"),
        ("model", "infer_artifact"),
        ("model", "study_output"),
        ("model", "library"),
        ("model", "Controller"),
        ("model", "controller"),
        ("engineering", "replace-body"),
        ("engineering-edits", "route"),
        ("ecad-prototype", "Seat"),
        ("ecad-fork", "ModelPin"),
    ] {
        let row = &result["families"][family];
        assert!(row["declared"].as_array().unwrap().iter().any(|s| s == key));
        #[cfg(target_os = "linux")]
        assert_eq!(row["status"], "described", "{family} {row}");
    }
    #[cfg(target_os = "linux")]
    for (family, minimum) in [
        ("jobs",45), ("methods",4), ("model",41), ("site",41), ("site-edits",23),
        ("engineering",34), ("engineering-edits",24), ("experiments",19),
        ("ecad-prototype",14), ("ecad-fork",8),
        ("form-ops",28), ("form-triggers",2), ("port-conversions",1),
        ("form-effects",8), ("laboratory-members",14),
    ] {
        let fields=&result["families"][family]["field_comparison"];
        assert!(fields["checked_native_signatures"].as_u64().unwrap() >= minimum, "{family} {fields}");
        assert_eq!(fields["unresolved"],0,"{family} {fields}");
    }
    assert!(result["handlers"]["shared"]["cell/src/geist/decisions.rs"].is_array());
    for family in [
        "bench", "design", "studio", "controller", "controller-file", "controller-service",
        "media-request", "speech", "video", "call", "call-start",
    ] {
        assert_eq!(result["families"][family]["status"], "unavailable");
        assert!(
            !result["families"][family]["declared"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(
        result["by_owner"]["desktop"]["declared"],
        result["by_owner"]["desktop"]["unavailable"]
    );
    for key in ["declared", "described", "missing", "unavailable"] {
        let total: u64 = result["by_owner"]
            .as_object()
            .unwrap()
            .values()
            .map(|row| row[key].as_u64().unwrap())
            .sum();
        assert_eq!(result[key], total);
    }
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

// Exercise the public reconciliation path with a client that reports the
// right number of entries, but shadows a real route with an unrelated one.
struct Catalogue(Value);

#[async_trait::async_trait]
impl Owner for Catalogue {
    async fn handle(&self, _: Option<&str>, request: Intent) -> Result<Value, String> {
        match request {
            Intent::Describe(None) => Ok(self.0.clone()),
            _ => panic!("Coverage must never attempt a control or inspect an instance"),
        }
    }
}

#[tokio::test]
async fn source_slots_reject_substitutions_duplicates_and_incompatible_clients() {
    let (engine, _root) = host().await;
    let source = call(
        &engine,
        json!({"do":"describe","owner":"native","member":"items"}),
    )
    .await
    .unwrap();
    let count = source["fields"].as_object().unwrap().len();
    assert!(count > 2);
    let mut kinds = (0..count)
        .map(|i| format!("unfamiliar-{i}"))
        .collect::<Vec<_>>();
    let mut resolved = None;
    for entry in source["fields"].as_object().unwrap().values() {
        if let Some(key) = entry["resolved"].as_str() {
            let slot = entry["slot"].as_u64().unwrap() as usize;
            kinds[slot] = key.into();
            resolved = Some(slot);
        }
    }
    let item = |kind: &str| json!({"kind":kind,"create":{"owner":"desktop","member":"workspace/add-item","version":1,"args":{"kind":kind}}});
    let rows = kinds.iter().rev().map(|k| item(k)).collect::<Vec<_>>();
    let mut catalog = json!({"version":1,"native":{"items":kinds},"items":rows});
    let attach = |name: &str, v: &Value| {
        engine
            .behaviors
            .attach(name.into(), Arc::new(Catalogue(v.clone())))
            .unwrap()
    };
    let lease = attach("desktop", &catalog);
    let clean = call(&engine, json!({"do":"coverage"})).await.unwrap();
    assert_eq!(clean["families"]["items"]["status"], "described");
    drop(lease);
    // Even a full set of member names is insufficient when the only
    // argument is an unresolvable reference. Repair just that reference.
    let mut unresolved = catalog.clone();
    unresolved["insight-update"] = json!({"oneOf":[
        {"properties":{"op":{"const":"check"}}},
        {"properties":{"op":{"const":"download-and-restart"}}},
        {"properties":{"op":{"const":"automatic"},"on":{"$ref":"#/$defs/flag"}}}
    ]});
    let lease=attach("desktop",&unresolved);
    let report=call(&engine,json!({"do":"coverage"})).await.unwrap();
    let row=&report["families"]["insight-update"];
    assert_eq!(row["status"],"unresolved","{row}");
    assert_eq!(row["field_comparison"]["unresolved"],1);
    assert_eq!(row["unmatched"],json!(["automatic"]));
    assert_eq!(row["evidence"]["described"],2);
    drop(lease);
    unresolved["insight-update"]["$defs"]=json!({"flag":{"type":"boolean"}});
    let lease=attach("desktop",&unresolved);
    let report=call(&engine,json!({"do":"coverage"})).await.unwrap();
    let row=&report["families"]["insight-update"];
    assert_eq!(row["status"],"described","{row}");
    assert_eq!(row["evidence"]["described"],3);
    drop(lease);
    let mut wrong_type = catalog.clone();
    wrong_type["controls"] = json!({"oneOf":[{"properties":{
        "op":{"const":"text"},"args":{"properties":{"text":{"type":"integer"}}}
    }}]});
    let incompatible = attach("desktop", &wrong_type);
    let result = call(&engine, json!({"do":"coverage"})).await.unwrap();
    let mismatches = &result["families"]["controls"]["field_comparison"]["wrongly_typed"];
    assert_eq!(mismatches["text"].as_array().unwrap().len(), 1);
    drop(incompatible);
    let mut indirect = wrong_type.clone();
    indirect["controls"]["$defs"]=json!({"bad":{"type":"integer"}});
    indirect["controls"]["oneOf"][0]["properties"]["args"]["properties"]["text"]=
        json!({"anyOf":[{"type":"null"},{"$ref":"#/$defs/bad"}]});
    let incompatible=attach("desktop",&indirect);
    let result=call(&engine,json!({"do":"coverage"})).await.unwrap();
    let fields=&result["families"]["controls"]["field_comparison"];
    assert_eq!(fields["wrongly_typed"]["text"].as_array().unwrap().len(),1);
    drop(incompatible);
    let slot = resolved.expect("At least one independently resolved store entry");
    let mut forged = catalog.clone();
    forged["native"]["items"][slot] = json!("substitution");
    forged["items"][count-1-slot] = item("substitution");
    let spoof = attach("desktop", &forged);
    let refused = call(&engine,json!({"do":"coverage"})).await.unwrap();
    assert_eq!(refused["families"]["items"]["status"],"invalid");
    drop(spoof);
    catalog["items"][0] = item("unrelated");
    catalog["items"][1]["create"]["args"]["kind"] = json!("another-target");
    let lease = attach("desktop", &catalog);
    let wrong = call(&engine, json!({"do":"coverage"})).await.unwrap();
    let row = &wrong["families"]["items"];
    assert_eq!(row["status"], "invalid");
    assert_eq!(row["additional"], json!(["unrelated"]));
    assert_eq!(row["invalid"], json!([kinds[count - 2]]));
    assert_eq!(row["unmatched_count"], 2);
    drop(lease);
    catalog["items"][0] = item(&kinds[0]);
    let lease = attach("desktop", &catalog);
    let _bad = attach("bad-extension", &json!({"version":2,"members":["x","x"]}));
    let duplicate = call(&engine, json!({"do":"coverage"})).await.unwrap();
    assert_eq!(duplicate["status"], "inconsistent");
    assert_eq!(
        duplicate["families"]["items"]["duplicate"],
        json!([kinds[0]])
    );
    assert_eq!(duplicate["unclassified"], json!(["bad-extension"]));
    drop(lease);
    catalog["version"] = json!(3);
    let _stale = attach("desktop", &catalog);
    let stale = call(&engine, json!({"do":"coverage"})).await.unwrap();
    assert_eq!(stale["families"]["items"]["status"], "stale");
    assert_eq!(stale["families"]["items"]["unmatched_count"], count);
    assert_eq!(stale["declared"], clean["declared"]);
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

#[tokio::test]
async fn native_index_pages_declared_operations_without_mounting_the_owner() {
    let (engine, _root) = host().await;
    let lookup = |query: Value| json!({"do":"discover","owner":"native","query":query});
    let page = call(&engine, lookup(json!({"owner":"desktop","limit":1})))
        .await
        .unwrap();
    assert_eq!(page["entries"].as_array().unwrap().len(), 1);
    assert_eq!(page["entries"][0]["owner"], "desktop");
    let mut next = page["next_query"].clone();
    assert_eq!(next["inventory"], page["inventory"]);
    let second = call(&engine, lookup(next.clone())).await.unwrap();
    assert_ne!(page["entries"][0]["key"], second["entries"][0]["key"]);
    next["inventory"] = json!("obsolete");
    assert!(call(&engine, lookup(next)).await.is_err());
    let detail = call(
        &engine,
        lookup(json!({"family":"engineering-edits","member":"place"})),
    )
    .await
    .unwrap();
    assert_eq!(detail["routes"]["engineering-edits"]["owner"], "laboratory");
    assert!(detail["entries"][0]["fields"]["quarter_turns"].is_string());
    assert!(
        engine
            .behaviors
            .attach("native".into(), Arc::new(NewFeature::default()))
            .is_err()
    );
}

#[tokio::test]
async fn graph_motion_and_media_have_independent_versioned_source_rows() {
    let (engine, _root) = host().await;
    let coverage = call(&engine, json!({"do":"coverage"})).await.unwrap();
    for (family, member, owner) in [
        ("graph-sources","event","geist"),
        ("graph-channels","owner","geist"),
        ("state-boundaries","effect","geist"),
        ("group-selectors","query","desktop"),
        ("desktop-reads","bench/group","desktop"),
        ("desktop-reads","bench/position","desktop"),
        ("bench","bench/target","desktop"),
        ("bench","bench/group","desktop"),
        ("processors","provider","geist"),
        ("conversions","crossing","geist"),
        ("lifetimes","sequence","geist"),
        ("media-formats","audio","geist"),
        ("delivery","window","geist"),
        ("karma-inputs","reading","engine"),
        ("karma-actions","decide","engine"),
        ("motions","add_momentum","desktop"),
        ("desktop-reads","event","desktop"),
        ("desktop-events","activated","desktop"),
        ("media","media/start","desktop"),
        ("bench","bench/motion","desktop"),
        ("experiments","drawing","laboratory"),
    ] {
        let data = &coverage["families"][family];
        assert_eq!(data["owner"], owner);
        if matches!(owner, "geist" | "engine") {
            assert_eq!(data["status"], "described", "{family}: {data}");
        }
        let page = call(&engine, json!({"do":"discover","owner":"native","query":{
            "family":family,"member":member,"inventory":coverage["inventory"]
        }})).await.unwrap();
        assert_eq!(page["entries"].as_array().unwrap().len(), 1);
        let row = &page["entries"][0];
        assert_eq!(row["owner"], owner);
        assert_eq!(row["version"], 1);
        assert_eq!(row["contract"]["verification"]["fixture"], "unmeasured");
        if family == "motions" {
            assert_eq!(row["contract"]["arguments"]["impulse_ns"]["unit"], "N·s");
        }
    }
}

#[derive(Default)]
struct GroupService(AtomicU64);

#[async_trait::async_trait]
impl Owner for GroupService {
    async fn handle(&self, actor: Option<&str>, request: Intent) -> Result<Value, String> {
        assert!(actor.is_none());
        match request {
            Intent::Describe(_) => Ok(json!({"version":1,"members":["bench/group"]})),
            Intent::Discover(_) => Ok(json!({"subjects":["fixture"]})),
            Intent::Read(call) => Ok(call.args["_records"].clone()),
            Intent::Check(call) => Ok(json!({"guard":call.args["_records"],"review":true})),
            Intent::Apply { call,guard,.. } if guard.is_array() && guard == call.args["_records"] => {
                self.0.fetch_add(1,Ordering::AcqRel);
                Ok(json!({"accepted":guard}))
            }
            Intent::Apply { .. } => Err("Changed selection".into()),
            Intent::Release(_) => Ok(Value::Null),
        }
    }
}

#[tokio::test]
async fn protein_group_reselects_on_review_and_refuses_caller_supplied_members() {
    let (engine, _root) = host().await;
    let service = Arc::new(GroupService::default());
    let _lease = engine.behaviors.attach("desktop".into(),service.clone()).unwrap();
    let first = record(&engine).await;
    let op = json!({"owner":"desktop","member":"bench/group","version":1,"subject":"fixture",
        "args":{"selection":"*","group":{"id":"live","listed":"query"},
            "subscription":{"query":{"source":"record"},"capacity":4095}}});
    let read = json!({"do":"read","call":op});
    let visible = call(&engine,read.clone()).await.unwrap();
    assert!(visible.as_array().unwrap().contains(&json!(first)));
    let mut fake = read.clone();
    fake["call"]["args"]["_records"] = json!([first]);
    assert!(call(&engine,fake).await.is_err());

    let id = enable(&engine, json!({"name":"Live group","runtime":"rule","budget_ms":30000,
        "reads":{},"actions":[{"call":op,"review":true}]})).await;
    let run = |ticket:&str| json!({"do":"invoke","binding":id,"ticket":ticket,"review":true});
    let accept = |ticket:&str| json!({"do":"review","binding":id,"ticket":ticket,"accept":true});
    assert_eq!(call(&engine,run("before")).await.unwrap()["status"],"proposed");
    let second = record(&engine).await;
    assert!(call(&engine,read).await.unwrap().as_array().unwrap().contains(&json!(second)));
    assert!(call(&engine,accept("before")).await.is_err());
    assert_eq!(service.0.load(Ordering::Acquire),0);
    assert_eq!(call(&engine,run("after")).await.unwrap()["status"],"proposed");
    let receipt = call(&engine,accept("after")).await.unwrap();
    assert_eq!(receipt["status"],"committed");
    assert_eq!(call(&engine,run("after")).await.unwrap(),receipt);
    // An invocation retry can read its receipt. An approval is single-use
    // and cannot reverse a previous decline or target the next proposal.
    assert!(call(&engine, accept("after")).await.is_err());
    assert_eq!(
        call(&engine, run("decline")).await.unwrap()["status"],
        "proposed"
    );
    assert!(call(&engine, accept("after")).await.is_err());
    let mut decline = accept("decline");
    decline["accept"] = json!(false);
    assert_eq!(call(&engine, decline).await.unwrap()["status"], "declined");
    assert!(call(&engine, accept("decline")).await.is_err());
    assert_eq!(service.0.load(Ordering::Acquire),1);
}
