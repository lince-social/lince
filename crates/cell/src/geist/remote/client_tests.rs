use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::time::timeout;

async fn receive(listener: &UnixListener) -> (UnixStream, Value) {
    let (mut stream, _) = listener.accept().await.unwrap();
    let mut bytes = vec![0; stream.read_u32().await.unwrap() as usize];
    stream.read_exact(&mut bytes).await.unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["version"], VERSION);
    assert!(nucleus::valid_uid(
        value["channel"].as_str().unwrap(),
        "channel"
    ));
    assert!(!value.to_string().contains("private-marker"));
    for key in [
        "actor",
        "binding",
        "ticket",
        "grant",
        "provider_key",
        "fiotes",
    ] {
        assert!(value.get(key).is_none());
    }
    (stream, value)
}

async fn reply(mut stream: UnixStream, req: &Value, status: &str, cursor: u64) {
    let data=serde_json::to_vec(&json!({"version":VERSION,"nonce":req["nonce"],
        "result":{"id":"job","status":status,"cursor":cursor,"lifetime":"Persistent","flight":false}})).unwrap();
    stream.write_u32(data.len() as u32).await.unwrap();
    stream.write_all(&data).await.unwrap();
}

async fn idle(resources: &Resources) {
    timeout(Duration::from_secs(5), async {
        loop {
            if resources.live.lock().unwrap().is_empty() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

async fn setup() -> (
    tempfile::TempDir,
    Arc<Engine>,
    Arc<Host>,
    Private,
    UnixListener,
) {
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let host =
        crate::geist::prepare(&engine, "private-marker".into(), root.path().to_owned()).unwrap();
    let ctx = host.context(&engine, None).unwrap();
    let path = root.path().join("worker");
    let listener = UnixListener::bind(&path).unwrap();
    ctx.provider(
        None,
        "laboratory".into(),
        Some(path.to_str().unwrap().to_owned()),
    )
    .await
    .unwrap();
    let store = ctx.store;
    (root, engine, host, store, listener)
}

#[tokio::test]
async fn reusing_an_annotated_project_never_forwards_source_receipts() {
    let (_root, _engine, _host, store, socket) = setup().await;
    for action in ["Create", "TrainInForecast"] {
        let project =
            json!({"problem":{},"config":{},"rows":[],"sources":[{"ticket":"private-marker"}]});
        let work = json!({"do":"train","operation":{(action):{"project":project}}});
        let worker = async {
            let (stream, request) = receive(&socket).await;
            let project = &request["work"]["operation"][action]["project"];
            assert!(project.get("sources").is_none());
            assert_eq!(project["rows"], json!([]));
            reply(stream, &request, "Draft", 0).await;
        };
        let (result, ()) = timeout(Duration::from_secs(5), async {
            tokio::join!(send(&store, work, None, None), worker)
        })
        .await
        .unwrap();
        assert_eq!(result.unwrap()["status"], "Draft");
    }
}

#[tokio::test]
async fn a_lost_worker_ack_is_inspected_before_the_next_distinct_block() {
    let (root, engine, _host, store, socket) = setup().await;
    let initial = Resources::new(&engine);
    let worker = tokio::spawn(async move {
        let (stream, pre) = receive(&socket).await;
        assert!(pre["work"]["operation"].get("Inspect").is_some());
        reply(stream, &pre, "Queued", 1).await;
        let (stream, start) = receive(&socket).await;
        assert!(start["work"]["operation"].get("Start").is_some());
        assert_eq!(start["block"]["cursor"], 1);
        reply(stream, &start, "Running", 3).await;
        let (stream, step) = receive(&socket).await;
        assert!(step["work"]["operation"].get("Step").is_some());
        assert_eq!(step["block"]["cursor"], 3);
        drop(stream);
        // The worker committed cursor 5 before the connection disappeared.
        let (stream, recovered) = receive(&socket).await;
        assert!(recovered["work"]["operation"].get("Inspect").is_some());
        assert_eq!(recovered["block"], step["block"]);
        assert_eq!(recovered["channel"], start["channel"]);
        reply(stream, &recovered, "Running", 5).await;
        let (stream, finish) = receive(&socket).await;
        assert_eq!(finish["block"]["instance"], start["block"]["instance"]);
        assert_eq!(finish["block"]["cursor"], 5);
        assert!(finish["work"]["operation"].get("Step").is_some());
        reply(stream, &finish, "Completed", 7).await;
    });
    let start = json!({"Start":{"id":"job"}});
    timeout(
        Duration::from_secs(5),
        begin(
            &initial,
            &store,
            None,
            &start,
            None,
            store.provider_key("laboratory").unwrap(),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    idle(&initial).await;
    drop(initial);
    let reopened = Resources::new(&engine);
    recover(&reopened, root.path().to_owned()).await.unwrap();
    timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap();
    idle(&reopened).await;
    assert!(pending(root.path()).unwrap().is_empty());
}

#[tokio::test]
async fn a_revoked_episode_drops_the_live_exchange_and_pauses_only_its_instance() {
    let (_root, engine, host, store, socket) = setup().await;
    let ctx = host.context(&engine, None).unwrap();
    let resources = Resources::new(&engine);
    let target = engine
        .act(
            engine::actions::Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: "Sensor".into(),
                body: String::new(),
                quantity: 1.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let draft = serde_json::from_value(json!({"name":"Recorded","reads":{},"runtime":"rule",
        "actions":[{"call":{"owner":"engine","member":"set-quantity-exact",
            "subject":target,"version":1,"args":{"amount":"4"}}}],
        "budget_ms":30000,"result":{"literal":7}}))
    .unwrap();
    let installed = ctx.install(draft, None).await.unwrap();
    let id: Revision = serde_json::from_value(installed["binding"].clone()).unwrap();
    ctx.change(id.clone(), Change::Enable).await.unwrap();
    let t = ctx
        .invoke(
            id.clone(),
            "private-marker".into(),
            json!({"sensor":4,"secret":"private-marker"}),
            false,
            None,
        )
        .await
        .unwrap();
    let rows = crate::geist::remote::examples::project(
        &store,
        json!({"Prepare":{"demonstrations":[{
            "binding":id,"ticket":t.ticket,"inputs":[{"read":"/event/event/sensor"}],
            "targets":[{"read":"/event/result"}],"episode":2,"note":"private-marker"
        }]}}),
    )
    .unwrap();
    assert_eq!(
        rows["Prepare"]["rows"],
        json!([{"episode":2,"input":[4.0],"target":[7.0]}])
    );
    assert!(!rows.to_string().contains("private-marker"));
    let lookup = |prepared: &Value| {
        let folder = store
            .0
            .join("portable-sources")
            .join(digest(&prepared["Prepare"]["rows"]).unwrap());
        let file = std::fs::read_dir(folder)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        archive::load::<Value>(&file).unwrap().unwrap()
    };
    let receipt = lookup(&rows);
    let source = &receipt["sources"][0];
    assert_eq!(source["receipt"], digest(&t).unwrap());
    assert_eq!(
        source["row_sha256"],
        digest(&rows["Prepare"]["rows"][0]).unwrap()
    );
    assert_eq!(source["note"], "private-marker");
    assert_eq!(source["corrected"], false);
    let mut annotated = json!({"Prepare":{
        "rows":[{"episode":1,"input":[3],"target":[1,0]}],
        "config":{"loss":"CrossEntropy"},
        "demonstrations":[{
            "binding":id,"ticket":t.ticket,"inputs":[{"read":"/event/event/sensor"}],
            "correction":[0,1],"mask":[false,true],"episode":2,"split":"Validation"
        }]
    }});
    let corrected = crate::geist::remote::examples::project(&store, annotated.clone()).unwrap();
    assert_eq!(
        corrected["Prepare"]["config"]["masks"],
        json!([[true, true], [false, true]])
    );
    assert_eq!(corrected["Prepare"]["config"]["splits"]["2"], "Validation");
    assert_eq!(lookup(&corrected)["sources"][0]["row"], 1);
    assert_eq!(lookup(&corrected)["sources"][0]["corrected"], true);
    assert!(!corrected.to_string().contains("private-marker"));
    annotated["Prepare"]["demonstrations"][0]["mask"] = json!([true, false]);
    assert!(crate::geist::remote::examples::project(&store, annotated).is_err());
    let (began, active) = tokio::sync::oneshot::channel();
    let worker = tokio::spawn(async move {
        let (stream, pre) = receive(&socket).await;
        reply(stream, &pre, "Queued", 1).await;
        let (stream, start) = receive(&socket).await;
        reply(stream, &start, "Running", 3).await;
        let (mut stream, step) = receive(&socket).await;
        assert!(step["work"]["operation"].get("Step").is_some());
        began.send(()).unwrap();
        assert_eq!(stream.read(&mut [0; 1]).await.unwrap(), 0);
        let (stream, pause) = receive(&socket).await;
        assert!(pause["work"]["operation"].get("Pause").is_some());
        assert_eq!(pause["block"], step["block"]);
        reply(stream, &pause, "Paused", 5).await;
    });
    let grant = Grant {
        binding: id.clone(),
        epoch: t.epoch,
        ticket: t.ticket,
        deadline: t.expires_at_ms,
    };
    let start = json!({"Start":{"id":"job"}});
    let work = GRANT.scope(
        grant,
        begin(
            &resources,
            &store,
            None,
            &start,
            None,
            store.provider_key("laboratory").unwrap(),
        ),
    );
    timeout(Duration::from_secs(5), work)
        .await
        .unwrap()
        .unwrap();
    timeout(Duration::from_secs(5), active)
        .await
        .unwrap()
        .unwrap();
    resources.retire(None, &id);
    timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap();
    idle(&resources).await;
}
