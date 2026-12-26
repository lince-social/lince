#[path = "../../engine/tests/support/karma.rs"]
mod karma;

#[cfg(unix)]
#[path = "geist/declarations.rs"]
mod declarations;

#[cfg(unix)]
#[path = "geist/transfer.rs"]
mod transfer;

#[cfg(target_os = "linux")]
#[path = "geist/room.rs"]
mod room;

#[cfg(target_os = "linux")]
#[path = "geist/fiote_turn.rs"]
mod fiote_turn;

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

fn engine_slot(member: &str, args: &Value, path: &str, domain: Value) -> Value {
    json!({
        "name":"Fixed selection","runtime":"rule","reads":{},"budget_ms":30000,
        "actions":[{"call":{"owner":"engine","member":member,"version":1,"args":args},
            "slots":{(path):{"domain":domain,"value":{"read":"/event/value"}}}}]
    })
}

async fn refuse_selector(engine: &Engine, member: &str, args: &Value, path: &str, other: Value) {
    let value = args.pointer(path).unwrap();
    let draft = engine_slot(member, args, path, json!({"choice":[value,other]}));
    let reason = request(engine, json!({"do":"install","draft":draft})).await.unwrap_err();
    assert!(reason.contains("operation or subject"), "{member} {path}: {reason}");
}

#[tokio::test]
async fn engine_selectors_stay_fixed_while_the_record_value_can_change() {
    let (engine, _root) = host().await;
    let stock = record(&engine, "inventory").await;
    let other = record(&engine, "other").await;
    let args = json!({"target":stock,"amount":"0"});
    refuse_selector(&engine, "set-quantity-exact", &args, "/target", json!(other)).await;
    refuse_selector(&engine, "set-quantity-exact", &json!({"target":{"uid":stock},"amount":"0"}),
        "/target/uid", json!(other)).await;
    refuse_selector(&engine, "transition-record", &json!({"subject":stock,"quantity":2}),
        "/subject", json!(other)).await;
    refuse_selector(&engine, "mailbox-retry-saved", &json!({"uid":stock}), "/uid", json!(other)).await;
    let limit = json!({"record":stock,"person":other,"minimum":null,"expected_version":1,
        "request_id":nucleus::new_uid("request")});
    refuse_selector(&engine, "set-record-stock-limit", &limit, "/person", json!(stock)).await;
    refuse_selector(&engine, "set-record-stock-limit", &limit, "/record", json!(other)).await;
    let one = DecimalValue::from_integer(1);
    let group = json!({"changes":{(&stock):one}});
    refuse_selector(&engine, "add-quantity-group-exact", &group, "/changes", json!({(&other):one})).await;

    let range = json!({"min":DecimalValue::from_integer(0),"max":DecimalValue::from_integer(10)});
    let set = |args: &Value| engine_slot("set-quantity-exact", args, "/amount",
        json!({"decimal-text":range}));
    let mut named = set(&json!({"amount":"0"}));
    named["actions"][0]["call"]["subject"] = json!("inventory");
    for draft in [
        named,
        set(&json!({"target":"@inventory","amount":"0"})),
        engine_slot("add-quantity-group-exact", &json!({"changes":{"inventory":one}}),
            "/changes/inventory", json!({"decimal":range})),
    ] {
        let reason = request(&engine, json!({"do":"install","draft":draft})).await.unwrap_err();
        assert!(reason.contains("Record UID"), "{reason}");
    }

    let binding = enable(&engine, set(&args)).await;
    for (target, slug) in [(&stock, "original"), (&other, "inventory")] {
        engine.act(Action::SetSlug { target: target.clone(), slug: Some(slug.into()) }, None)
            .await.unwrap();
    }
    let reply = request(&engine, json!({"do":"invoke","binding":binding,"ticket":"set",
        "event":{"value":"3","target":other}})).await.unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    assert_eq!(level(&engine, &stock).await, DecimalValue::from_integer(3));
    let draft = engine_slot("add-quantity-group-exact", &group, &format!("/changes/{stock}"),
        json!({"decimal":range}));
    request(&engine, json!({"do":"install","draft":draft})).await.unwrap();
    assert_eq!(level(&engine, &other).await, DecimalValue::from_integer(0));

    engine.act(Action::SetQuantityExact { target: "@inventory".into(), amount: "4".into() }, None)
        .await.unwrap();
    assert_eq!(level(&engine, &other).await, DecimalValue::from_integer(4));
    assert_eq!(level(&engine, &stock).await, DecimalValue::from_integer(3));
}

#[tokio::test]
async fn workspace_sharing_requires_direct_review_and_prevents_delegated_replay() {
    use engine::workspace_sync::{Change, Client, Command, Request as Sharing};
    let (engine, _root) = host().await;
    let draft_id = nucleus::new_uid("draft");
    let args = json!({"request":Sharing {
        client: Client::default(),
        command: Command::SaveDraft {
            uid: draft_id.clone(), host: None, workspace: nucleus::new_uid("workspace"),
            base_revision: 1, change: Change::Rename { name: "Private draft".into() },
        },
    }});
    refuse_selector(&engine, "workspace", &args, "/request/command/workspace",
        json!(nucleus::new_uid("workspace"))).await;
    let draft = json!({"name":"Save draft","runtime":"rule","reads":{},"budget_ms":30000,
        "actions":[{"call":{"owner":"engine","member":"workspace","version":1,"args":args}}]});
    let mut conversation = draft.clone();
    conversation["fiotes"] = json!(["assistant"]);
    assert!(request(&engine, json!({"do":"install","draft":conversation})).await.is_err());
    let mut rule = draft.clone();
    record(&engine, "inventory").await;
    record(&engine, "plan").await;
    rule["karma"] = json!([save(&engine, None, "@inventory", "@plan = 0").await]);
    assert!(request(&engine, json!({"do":"install","draft":rule})).await.is_err());
    let binding = enable(&engine, draft).await;
    let invoke = json!({"do":"invoke","binding":binding,"ticket":"save"});
    let review = json!({"do":"review","binding":binding,"ticket":"save","accept":true});
    let agent = engine::operation_origin::ExternalAgent {
        id: nucleus::new_uid("mcp"), write: true, manage_commands: true, execute_commands: true,
    };
    assert!(agent.scope(request(&engine, invoke.clone())).await.is_err());
    let pending = request(&engine, invoke.clone()).await.unwrap();
    assert_eq!(pending["status"], "proposed");
    assert!(agent.scope(request(&engine, review.clone())).await.is_err());
    assert!(engine::operation_origin::fiote("assistant", "thread",
        request(&engine, review.clone())).await.is_err());
    let approved = request(&engine, review).await.unwrap();
    assert_eq!(approved["status"], "committed");
    assert_eq!(approved["effects"][0]["created"], draft_id);
    assert_eq!(request(&engine, invoke.clone()).await.unwrap(), approved);
    for delegated in [invoke, json!({"do":"replay","binding":binding,"ticket":"save"}),
        json!({"do":"inspect","binding":binding}), json!({"do":"history","binding":binding})] {
        assert!(agent.scope(request(&engine, delegated)).await.is_err());
    }
}

#[tokio::test]
async fn canvas_slots_move_the_selected_placement_without_retargeting_the_request() {
    use nucleus::canvas::{Component, Descriptor, Geometry, Mutation, Placement, Request as Query,
        Snapshot, State, Workspace};
    let (engine, _root) = host().await;
    let uid = record(&engine, "inventory").await;
    let canvas = nucleus::new_uid("canvas");
    let placement = nucleus::new_uid("placement");
    let other = nucleus::new_uid("placement");
    let mut receiver = engine.register_canvas(canvas.clone(), "Private".into(),
        Vec::<Descriptor>::new()).unwrap();
    let tile = |id: &str| Placement {
        id: id.into(), workspace: 1, selected: false, group: None, metadata: Default::default(),
        component: Component::Builtin { state: nucleus::component::ComponentState::Record {
            record: uid.clone(), mode: Default::default(), start_call: None,
        }},
        geometry: Geometry { position: [10., 20.], size: [220., 180.] },
    };
    let mut state = State::new(Snapshot {
        revision: 0, active_workspace: 1, next_offset: None,
        workspaces: vec![Workspace { id: 1, name: "Main".into(), center: [0.; 2], zoom: 1., tiling: None, dynamics: Default::default(), environment: Default::default(), style: Default::default(), view: None }],
        placements: vec![tile(&placement), tile(&other)],
    }, Vec::<Descriptor>::new()).unwrap();
    let task = tokio::spawn(async move {
        while let Some(call) = receiver.recv().await {
            if !call.is_cancelled() {
                let result = state.handle(&call.request);
                call.complete(result).unwrap();
            }
        }
    });
    let args = json!({"canvas":canvas,"request":Query::Mutate {
        request_id: nucleus::new_uid("request"), expected_revision: 0,
        mutation: Mutation::Move { placement: placement.clone(), workspace: 1, position: [10., 20.] },
    }});
    let mut changed = args["request"].clone();
    changed["mutation"]["placement"] = json!(other);
    for (path, replacement) in [
        ("/canvas", json!(nucleus::new_uid("canvas"))),
        ("/request", changed.clone()),
        ("/request/operation", json!("inspect")),
        ("/request/mutation", changed["mutation"].clone()),
        ("/request/mutation/placement", json!(other)),
        ("/request/mutation/workspace", json!(2)),
        ("/request/mutation/operation", json!("remove")),
    ] {
        refuse_selector(&engine, "canvas", &args, path, replacement).await;
    }
    let mut palette=args.clone();
    palette["request"]["mutation"]=json!(Mutation::Batch{mutations:vec![
        Mutation::SetToken{workspace:1,placement:Some(placement.clone()),theme:None,
            token:"SandBackground".into(),value:Some("#1155AA".into())},
        Mutation::SetDynamics{workspace:1,value:Default::default()},
    ]});
    for (path,other) in [
        ("/request/mutation/mutations/0/token",json!("SandInk")),
        ("/request/mutation/mutations/0/placement",json!(other)),
        ("/request/mutation/mutations/1/value/rules/paused",json!(true)),
        ("/request/expected_revision",json!(3)),
    ] {
        refuse_selector(&engine,"canvas",&palette,path,other).await;
    }
    let motion = |args: &Value| engine_slot("canvas", args, "/request/mutation/position/0",
        json!({"number":{"min":-500.0,"max":500.0,"unit":"px"}}));
    let implicit = motion(&json!({"request":args["request"]}));
    let refused = request(&engine, json!({"do":"install","draft":implicit})).await.unwrap_err();
    assert!(refused.contains("fixed Canvas UID"), "{refused}");
    let binding = enable(&engine, motion(&args)).await;
    let reply = request(&engine, json!({"do":"invoke","binding":binding,"ticket":"move",
        "event":{"value":75.0,"placement":other}})).await.unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    let again = json!({"do":"invoke","binding":binding,"ticket":"move-again","event":{"value":85.0}});
    let reply = request(&engine, again.clone()).await.unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    request(&engine, again).await.unwrap();
    let snapshot = request(&engine, json!({"do":"read","call":{"owner":"engine","member":"canvas",
        "version":1,"args":{"request":Query::Inspect {
            workspace: None, selected_only: false, offset: 0, limit: 10,
        }}}})).await.unwrap();
    let observed: Snapshot = serde_json::from_value(snapshot["data"]["snapshot"].clone()).unwrap();
    assert_eq!(observed.revision, 2);
    for (id, x) in [(placement.clone(), 85.), (other.clone(), 10.)] {
        let tile = observed.placements.iter().find(|p| p.id == id).unwrap();
        assert_eq!(tile.geometry.position, [x, 20.]);
    }
    let set = json!({"canvas":canvas,"request":Query::Mutate {
        request_id:nucleus::new_uid("request"),expected_revision:0,
        mutation: Mutation::SetToken { workspace:1, placement:Some(placement.clone()),theme:None,
            token:"SandBackground".into(),value:Some("#1155AA".into()) },
    }});
    let paint = enable(&engine,engine_slot("canvas",&set,"/request/mutation/value",
        json!({"choice":["#1155AA","#102030"]}))).await;
    let proposed=request(&engine,json!({"do":"invoke","binding":paint,"ticket":"paint",
        "event":{"value":"#102030","placement":other}})).await.unwrap();
    assert_eq!(proposed["status"],"proposed","{proposed}");
    let read = json!({"do":"read","call":{"owner":"engine","member":"canvas",
        "version":1,"args":{"canvas":canvas,"request":Query::Inspect {
            workspace:Some(1),selected_only:false,offset:0,limit:10,
        }}}});
    assert_eq!(request(&engine,read.clone()).await.unwrap()["data"]["snapshot"]["revision"],2);
    let approved=request(&engine,json!({"do":"review","binding":paint,"ticket":"paint","accept":true})).await.unwrap();
    assert_eq!(approved["status"],"committed","{approved}");
    let painted=request(&engine,read.clone()).await.unwrap();
    let state:Snapshot=serde_json::from_value(painted["data"]["snapshot"].clone()).unwrap();
    assert_eq!(state.revision,3);
    assert_eq!(state.placements[0].metadata.tokens["SandBackground"],"#102030");
    assert!(state.placements[1].metadata.tokens.is_empty());

    let plan=record(&engine,"plan").await;
    let rule=save(&engine,None,"@inventory","@plan = 0").await;
    let lighting=enable(&engine,json!({
        "name":"Reading light","runtime":"rule","budget_ms":30000,"karma":[rule],"reads":{},
        "actions":[{"call":{"owner":"engine","version":1,"member":"canvas","args":set}}]
    })).await;
    let activation=json!({"uid":lighting["uid"],"revision":lighting["revision"],
        "operation":"decide","review":true,"budget_ms":30000});
    save(&engine,Some(&rule),"@inventory",&format!("@plan: geist({activation})")).await;
    engine.append_user(&uid,1.).await.unwrap();
    assert!(engine.run_due_effects().await.unwrap().is_empty());
    assert_eq!(request(&engine,read.clone()).await.unwrap()["data"]["snapshot"]["revision"],3);
    engine.append_user(&uid,1.).await.unwrap();
    let ticket=outcome(&engine).await;
    assert_eq!(request(&engine,read.clone()).await.unwrap()["data"]["snapshot"]["revision"],3);
    let approved=request(&engine,json!({"do":"review","binding":lighting,"ticket":ticket,"accept":true})).await.unwrap();
    assert_eq!(approved["status"],"committed","{approved}");
    let painted=request(&engine,read).await.unwrap();
    let state:Snapshot=serde_json::from_value(painted["data"]["snapshot"].clone()).unwrap();
    assert_eq!(state.revision,4);
    assert_eq!(state.placements[0].metadata.tokens["SandBackground"],"#1155AA");
    assert!(state.placements[1].metadata.tokens.is_empty());
    assert_eq!(level(&engine,&plan).await,DecimalValue::from_integer(0));
    task.abort();
}

#[tokio::test]
async fn saved_rule_carries_exact_input_into_signal_and_second_rule_once() {
    let (engine, _root) = host().await;
    let stock = record(&engine, "inventory").await;
    let plan = record(&engine, "plan").await;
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

#[tokio::test]
async fn two_named_projections_share_one_decision_and_persist_once() {
    let (engine, _root)=host().await;
    let mut graph=json!(nucleus::geist::graph::Graph::direct());
    graph["retain"]=json!(true);
    for (k,v) in [("score",3),("distance",7)] {
        graph["nodes"]["activation"]["processor"]["fields"][k]=json!({"literal":v});
        graph["nodes"]["activation"]["outputs"][k]=json!({
            "domain":{"integer":{"min":0,"max":10}},"unit":"1","meaning":k,"delivery":"value"});
        graph["exports"][k]=json!({"node":"activation","port":k});
    }
    let mut draft=json!({"name":"Named outputs","reads":{},"budget_ms":30000,
        "result":{"read":"/model/score"},"runtime":{"graph":graph},
        "confidence_ppm":{"literal":980000}});
    let before=enable(&engine,draft.clone()).await;
    let mut signals=vec![];
    for (name, value) in [("score",3),("distance",7)] {
        let reply=request(&engine,json!({"do":"output-signal","binding":before,
            "output":name,"draft":draft,"head":name,"slug":name,"ttl_ms":120000,
            "minimum_confidence_ppm":940000})).await.unwrap();
        assert_eq!(reply["requires_update"],true);
        signals.push((reply["signal"].as_str().unwrap().to_owned(),value));
        draft=reply["draft"].clone();
    }
    let plan=request(&engine,json!({"do":"revision-plan","binding":before,"draft":draft})).await.unwrap();
    let saved=request(&engine,json!({"do":"switch","binding":before,"draft":draft,
        "approval":plan["approval"]})).await.unwrap();
    let binding=&saved["binding"];
    request(&engine,json!({"do":"change","binding":binding,"change":"enable"})).await.unwrap();
    let event=json!({"do":"invoke","binding":binding,"ticket":"one"});
    let result=request(&engine,event.clone()).await.unwrap();
    assert_eq!(result["effects"][0]["signals"].as_array().unwrap().len(),2);
    assert_eq!(request(&engine,event).await.unwrap(),result);
    for (uid,value) in signals {
        assert_eq!(level(&engine,&uid).await,DecimalValue::from_integer(value));
        let rows:i64=store::sqlx::query_scalar("SELECT count(*) FROM fact WHERE record_uid=? AND cause_kind='signal'")
            .bind(&uid).fetch_one(&engine.store.pool).await.unwrap();
        assert_eq!(rows,1);
    }
}

#[tokio::test]
async fn a_rule_supplies_only_selected_named_fields() {
    let (engine,_root)=host().await;
    let stock=record(&engine,"inventory").await;
    let _=record(&engine,"plan").await;
    let binding=enable(&engine,json!({"name":"Typed input","reads":{},"runtime":"rule","budget_ms":30000,
        "result":{"read":"/event/inputs"}})).await;
    let rule=request(&engine,json!({"do":"rule","binding":binding,"condition":"@inventory + 1",
        "threshold":">=3","target":"plan","operation":"decide","review":false,
        "ticket":nucleus::new_uid("request"),
        "inputs":{"stock":{"from":"reading","function":"quantity","reference":"inventory"},
            "total":{"from":"carry"},"label":{"from":"literal","value":{"kind":"text","value":"units"}}}
    })).await.unwrap();
    assert_eq!(rule["allowed"],true);
    engine.append_user(&stock,2.).await.unwrap();
    let ticket=outcome(&engine).await;
    let reply=request(&engine,json!({"do":"replay","binding":binding,"ticket":ticket})).await.unwrap();
    let inputs=&reply["trace"]["decision"]["result"];
    assert_eq!(inputs["label"]["value"],"units");
    assert_eq!(inputs["stock"]["value"],json!(DecimalValue::from_integer(2)));
    assert_eq!(inputs["total"]["value"],json!(DecimalValue::from_integer(3)));
    assert_eq!(inputs.as_object().unwrap().len(),3);
}


#[tokio::test]
async fn fresh_operand_uses_the_frozen_quantity_once_without_writing_a_sample() {
    let (engine,_root)=host().await;
    let stock=record(&engine,"inventory").await;
    let target=record(&engine,"projection").await;
    let mut graph=json!(nucleus::geist::graph::Graph::direct());
    let field=json!({"domain":{"decimal":{"min":DecimalValue::from_integer(0),
        "max":DecimalValue::from_integer(100)}},"meaning":"Stock","unit":"1","delivery":"value"});
    graph["retain"]=json!(true);
    graph["nodes"]["stock"]=json!({"version":1,
        "processor":{"kind":"convert","conversion":{"kind":"identity"}},
        "inputs":{"prior":{"source":{"from":"event","path":"/inputs/stock/value"},"field":field}},
        "outputs":{"value":field}});
    graph["exports"]["estimate"]=json!({"node":"stock","port":"value"});
    let binding=enable(&engine,json!({"name":"Current stock","reads":{},"runtime":{"graph":graph},
        "budget_ms":30000,"result":{"read":"/model/estimate"}})).await;
    let reply=request(&engine,json!({"do":"output-signal","binding":binding,
        "slug":"estimate","head":"Estimate","ttl_ms":30000,
        "arguments":{"stock":{"from":"reading","function":"quantity","reference":"inventory"}}}))
        .await.unwrap();
    let signal=reply["signal"].as_str().unwrap();
    let rule=save(&engine,None,"@inventory + query_geist(@estimate) + query_geist(@estimate)",
        "@projection").await;
    let revision=store::recurrence::get(&engine.store.pool,&rule).await.unwrap().unwrap().revision;
    let link=|allow:bool|json!({"do":"link-rule","binding":binding,"rule":rule,"revision":revision,"allow":allow});
    request(&engine,link(true)).await.unwrap();
    engine.append_user(&stock,2.).await.unwrap();
    let ticket=outcome(&engine).await;
    let receipt=request(&engine,json!({"do":"replay","binding":binding,"ticket":ticket})).await.unwrap();
    assert_eq!(receipt["trace"]["decision"]["result"],json!(DecimalValue::from_integer(2)));
    assert_eq!(level(&engine,&target).await,DecimalValue::from_integer(6));
    assert!(engine.run_due_effects().await.unwrap().is_empty());
    let count:i64=store::sqlx::query_scalar("SELECT count(*) FROM fact WHERE record_uid=? AND cause_kind='signal'")
        .bind(signal).fetch_one(&engine.store.pool).await.unwrap();
    assert_eq!(count,0);
    request(&engine,link(false)).await.unwrap();
    engine.append_user(&stock,1.).await.unwrap();
    let denied=engine.run_due_effects().await.unwrap();
    assert!(denied.iter().all(|d|!d.ok));
    assert_eq!(level(&engine,&target).await,DecimalValue::from_integer(6));
}
