//! A real Cell host on an isolated Engine, without a UI or a model daemon.
//! Use the Engine's canonical fixture to provision a signed local Cell.
#[path = "../../engine/tests/support/karma.rs"]
mod karma;

#[cfg(unix)]
#[path = "geist/transfer.rs"]
mod transfer;

#[cfg(target_os = "linux")]
#[path = "geist/room.rs"]
mod room;

use engine::{Engine, actions::Action};
use nucleus::{DecimalValue, geist::Request, karma::rule_field::RuleFieldInput};
use serde_json::{Value, json};
use std::sync::Arc;

async fn host() -> (Arc<Engine>, tempfile::TempDir) {
    let engine = Arc::new(karma::engine().await);
    let cell = store::cells::local(&engine.store.pool)
        .await
        .unwrap()
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    cell::geist::install(&engine, cell.uid, root.path().to_path_buf()).unwrap();
    (engine, root)
}

async fn request(engine: &Engine, value: Value) -> Result<Value, String> {
    let request: Request = serde_json::from_value(value).unwrap();
    engine
        .geist(None, request)
        .await
        .map_err(|error| error.to_string())
}

async fn enable(engine: &Engine, draft: Value) -> Value {
    let saved = request(engine, json!({"do":"install","draft":draft}))
        .await
        .unwrap();
    let binding = &saved["binding"];
    request(
        engine,
        json!({"do":"change","binding":binding,"change":"enable"}),
    )
    .await
    .unwrap();
    binding.clone()
}

async fn record(engine: &Engine, slug: &str) -> String {
    engine
        .act(
            Action::CreateRecord {
                slug: Some(slug.to_owned()),
                kind: nucleus::RecordKind::Plain,
                head: slug.into(),
                body: String::new(),
                quantity: 0.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap()
}

async fn save(engine: &Engine, rule: Option<&str>, source: &str, consequence: &str) -> String {
    let expected_revision = match rule {
        Some(uid) => Some(
            store::recurrence::get(&engine.store.pool, uid)
                .await
                .unwrap()
                .unwrap()
                .revision,
        ),
        None => None,
    };
    engine
        .act(
            Action::SaveKarmaRule {
                identity: None,
                rule: rule.map(str::to_owned),
                expected_revision,
                fields: [source, ">=2", consequence]
                    .map(|s| RuleFieldInput::Text { source: s.into() }),
                request_id: nucleus::new_uid("request"),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap()
}

async fn outcome(engine: &Engine) -> String {
    let receipts = engine.run_due_effects().await.unwrap();
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert!(receipts[0].ok, "{}", receipts[0].result);
    assert_eq!(receipts[0].kind, "geist");
    assert!(receipts[0].result.starts_with("karma:sha256:"));
    receipts[0].result.clone()
}

async fn level(engine: &Engine, uid: &str) -> DecimalValue {
    store::facts::level(&engine.store.pool, uid).await.unwrap()
}

#[tokio::test]
async fn saved_rule_carries_exact_input_into_signal_and_second_rule_once() {
    let (engine, _root) = host().await;
    let stock = record(&engine, "inventory").await;
    let plan = record(&engine, "plan").await;
    // Install the local grant for a stable Rule UID, then choose the producer
    // and attach the checked revision through the same fields an editor saves.
    let rule = save(&engine, None, "@inventory", "@plan = 0").await;
    let binding = enable(
        &engine,
        json!({
            "name":"Carry inventory","runtime":"rule","budget_ms":30000,
            "karma":[rule],"reads":{},"result":{"read":"/event/inputs/result/value"},
            "confidence_ppm":{"literal":950000}
        }),
    )
    .await;
    let producer = json!({
        "uid":binding["uid"],"revision":binding["revision"],"budget_ms":30000,
        "ttl_ms":120000,"minimum_confidence_ppm":900000
    });
    let signal = engine
        .act(
            Action::CreateSignal {
                head: "Forecast".into(),
                slug: "forecast".into(),
                source_kind: "geist".into(),
                source: producer.to_string(),
                schedule: String::new(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let activation = json!({
        "uid":binding["uid"],"revision":binding["revision"],"budget_ms":30000,
        "operation":"decide","review":false,
        "signal":{"uid":signal,"ttl_ms":120000,"minimum_confidence_ppm":900000}
    });
    assert_eq!(
        save(
            &engine,
            Some(&rule),
            "@inventory",
            &format!("@plan: geist({activation})")
        )
        .await,
        rule
    );
    save(&engine, None, "signal(@forecast)", "@plan").await;
    engine.append_user(&stock, 1.).await.unwrap();
    assert!(engine.run_due_effects().await.unwrap().is_empty());
    engine.append_user(&stock, 1.).await.unwrap();
    let ticket = outcome(&engine).await;
    assert_eq!(level(&engine, &signal).await, DecimalValue::from_integer(2));
    assert_eq!(level(&engine, &plan).await, DecimalValue::from_integer(2));
    let replay = request(
        &engine,
        json!({"do":"replay","binding":binding,"ticket":ticket}),
    )
    .await
    .unwrap();
    assert_eq!(replay["matches"], true);
    assert_eq!(replay["external_calls"], 0);
    assert!(engine.run_due_effects().await.unwrap().is_empty());
    let count: i64 = store::sqlx::query_scalar(
        "SELECT count(*) FROM fact WHERE record_uid=? AND cause_kind='signal'",
    )
    .bind(signal)
    .fetch_one(&engine.store.pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn direct_review_uses_the_completed_effect_and_refuses_a_disabled_cell() {
    let (engine, _root) = host().await;
    let stock = record(&engine, "inventory").await;
    let plan = record(&engine, "plan").await;
    let rule = save(&engine, None, "@inventory", "@plan = 0").await;
    let binding=enable(&engine,json!({
        "name":"Adopt plan","runtime":"rule","budget_ms":30000,"karma":[rule],"reads":{},
        "actions":[{"call":{"owner":"engine","version":1,"member":"set-quantity-exact","subject":plan,"args":{"amount":"9"}}}]
    })).await;
    let activation = json!({"uid":binding["uid"],"revision":binding["revision"],
        "operation":"decide","review":true,"budget_ms":30000});
    save(
        &engine,
        Some(&rule),
        "@inventory",
        &format!("@plan: geist({activation})"),
    )
    .await;
    engine.append_user(&stock, 2.).await.unwrap();
    let ticket = outcome(&engine).await;
    let review =
        |ticket: &str| json!({"do":"review","binding":binding,"ticket":ticket,"accept":true});
    assert_eq!(level(&engine, &plan).await, DecimalValue::from_integer(0));
    assert!(
        request(
            &engine,
            json!({"do":"invoke","binding":binding,"ticket":ticket})
        )
        .await
        .is_err()
    );
    let accepted = request(&engine, review(&ticket)).await.unwrap();
    assert_eq!(accepted["status"], "committed");
    assert!(request(&engine, review(&ticket)).await.is_err());
    assert_eq!(level(&engine, &plan).await, DecimalValue::from_integer(9));
    engine.append_user(&stock, 1.).await.unwrap();
    let next = outcome(&engine).await;
    assert_ne!(ticket, next);
    engine
        .act(
            Action::SetCellConfig {
                namespace: "lince.karma-runtime".into(),
                fds: json!({"running":false}),
            },
            None,
        )
        .await
        .unwrap();
    assert!(request(&engine, review(&next)).await.is_err());
    let history = request(&engine, json!({"do":"history","binding":binding}))
        .await
        .unwrap();
    assert_eq!(history[0]["effects"], 1);
    assert_eq!(history[1]["status"], "rejected");
    assert_eq!(history[1]["effects"], 0);
}

fn conversation(
    engine: &Arc<Engine>,
    thread: &str,
) -> (transport::native::NativeTools, fiote::tools::Registry) {
    let tools = transport::Session::local(
        engine.clone(),
        Arc::new(transport::LaneHub::new()),
        nucleus::new_uid("fiote"),
    )
    .into_native_tools(transport::native::Context {
        agent: "assistant".into(),
        record: "assistant".into(),
        thread: thread.into(),
    });
    let mut registry = fiote::tools::Registry::default();
    tools.register(&mut registry);
    (tools, registry)
}

async fn tool(registry: &fiote::tools::Registry, command: Value) -> Value {
    registry
        .run("lince_geist", json!({"request":command.to_string()}))
        .await
}

#[tokio::test]
async fn conversation_invokes_the_real_owner_but_cannot_rewrite_a_karma_grant() {
    let (engine, _root) = host().await;
    let stock = record(&engine, "inventory").await;
    record(&engine, "plan").await;
    let rule = save(&engine, None, "@inventory", "@plan = 0").await;
    let private = enable(
        &engine,
        json!({
            "name":"Automatic only","runtime":"rule","budget_ms":30000,"karma":[rule],
            "reads":{},"result":{"literal":42}
        }),
    )
    .await;
    let activation = json!({"uid":private["uid"],"revision":private["revision"],
        "operation":"decide","review":true,"budget_ms":30000});
    save(
        &engine,
        Some(&rule),
        "@inventory",
        &format!("@plan: geist({activation})"),
    )
    .await;
    let delegated = enable(
        &engine,
        json!({
            "name":"Set stock","runtime":"rule","budget_ms":30000,"fiotes":["first"],"reads":{},
            "actions":[{"call":{"owner":"engine","version":1,"member":"set-quantity-exact",
            "subject":stock,"args":{"amount":"3"}}}]
        }),
    )
    .await;
    let (connection, first) = conversation(&engine, "first");
    let (_other, second) = conversation(&engine, "second");
    let listed = tool(&first, json!({"do":"list"})).await;
    assert_eq!(listed["result"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["result"][0]["binding"], delegated);
    let invoke = json!({"do":"invoke","binding":delegated,"ticket":"dispatch"});
    assert_eq!(tool(&second, invoke.clone()).await["ok"], false);
    let reply = tool(&first, invoke.clone()).await;
    assert_eq!(reply["result"]["status"], "committed", "{reply}");
    assert_eq!(tool(&first, invoke.clone()).await, reply);
    assert_eq!(level(&engine, &stock).await, DecimalValue::from_integer(3));
    // An ordinary permitted edit still activates the owner's saved policy.
    let receipt = outcome(&engine).await;
    for command in [
        json!({"do":"change","binding":delegated,"change":"disable"}),
        json!({"do":"invoke","binding":private,"ticket":"private"}),
        json!({"do":"review","binding":private,"ticket":receipt,"accept":true}),
        json!({"do":"read","call":{"owner":"geist","member":"inspect","version":1,"args":{"binding":private}}}),
        json!({"do":"install","replace":delegated,"draft":{
            "name":"Replacement","runtime":"rule","budget_ms":1000,
            "fiotes":["assistant"],"reads":{},"result":{"literal":1}
        }}),
    ] {
        let response = tool(&first, command.clone()).await;
        assert_eq!(response["ok"], false, "{command} returned {response}");
    }
    let mut unreviewed = activation;
    unreviewed["review"] = json!(false);
    let current = store::recurrence::get(&engine.store.pool, &rule)
        .await
        .unwrap()
        .unwrap();
    let action = Action::SaveKarmaRule {
        rule: Some(rule.clone()),
        expected_revision: Some(current.revision),
        identity: None,
        fields: [
            "@inventory".into(),
            ">=2".into(),
            format!("@plan: geist({unreviewed})"),
        ]
        .map(|source| RuleFieldInput::Text { source }),
        request_id: nucleus::new_uid("request"),
    };
    let refused = first.run("lince_action", json!({
        "action":serde_json::to_string(&action).unwrap(),"read_ids":[],"request_id":"reassign"
    })).await;
    assert_eq!(refused["ok"], false, "{refused}");
    let kept = store::recurrence::get(&engine.store.pool, &rule)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept.revision, current.revision);
    let denied = tool(
        &first,
        json!({"do":"train","operation":{"Prepare":{
            "demonstrations":[{"binding":private,"ticket":receipt}]
        }}}),
    )
    .await;
    assert!(
        denied["error"].as_str().unwrap().contains("operator"),
        "{denied}"
    );
    let external = tool(
        &first,
        json!({"do":"model","task":{"infer_artifact":{"service":{
            "provider":"unapproved","inputs":[],"outputs":[]
        }}}}),
    )
    .await;
    assert!(
        external["error"]
            .as_str()
            .unwrap()
            .contains("approved binding"),
        "{external}"
    );
    connection.close().await;
    assert_eq!(tool(&first, invoke).await["ok"], false);
}

#[tokio::test]
async fn oversized_fiote_receipt_is_paged_once_and_does_not_cross_sessions() {
    let (engine, _root) = host().await;
    let content = "🦀".repeat(40_000);
    let binding = enable(
        &engine,
        json!({
            "name":"Report","runtime":"rule","budget_ms":30000,"reads":{},
            "fiotes":["assistant"],"result":{"literal":content}
        }),
    )
    .await;
    let (_one, first) = conversation(&engine, "first");
    let (_two, second) = conversation(&engine, "second");
    let mut response = tool(
        &first,
        json!({"do":"invoke","binding":binding,"ticket":"paged"}),
    )
    .await;
    let mut buffer = String::new();
    loop {
        assert_eq!(response["ok"], true, "{response}");
        let part = &response["result"];
        assert_eq!(part["offset"], buffer.len());
        buffer.push_str(part["json_chunk"].as_str().unwrap());
        if part["next"].is_null() {
            break;
        }
        let next = part["next"].clone();
        assert_eq!(tool(&second, next.clone()).await["ok"], false);
        response = tool(&first, next.clone()).await;
        assert_eq!(tool(&first, next).await["ok"], false);
    }
    let receipt: Value = serde_json::from_str(&buffer).unwrap();
    assert_eq!(receipt["decision"]["result"], content);
    let head = request(&engine, json!({"do":"inspect","binding":binding}))
        .await
        .unwrap();
    assert_eq!(head["sequence"], 1);
}
