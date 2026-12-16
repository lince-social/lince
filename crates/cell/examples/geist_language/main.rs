//! Isolated synthetic trial for the Geist language workflow. No account,
//! network provider, downloaded executable, or local model acquisition.
#[cfg(target_os = "linux")]
#[path = "../../../engine/tests/support/karma.rs"]
mod fixture;
#[cfg(target_os = "linux")]
mod experiment;
#[cfg(target_os = "linux")]
mod route;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    if std::env::args().nth(1).as_deref() == Some(lince_worker::CHILD_COMMAND) {
        return lince_worker::child::main_with(lince_laboratory::METHODS);
    }
    assert_eq!(std::env::var("GEIST_LANGUAGE_ISOLATED").as_deref(), Ok("synthetic-zero"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("HOME").as_deref(), Ok("/tmp/home"));
    let revision = std::env::var("LINCE_REVISION").unwrap();
    assert_eq!(revision.len(), 40);
    assert!(revision.bytes().all(|byte| byte.is_ascii_hexdigit()));
    for key in ["HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME",
                "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR"] {
        use std::os::unix::fs::DirBuilderExt;
        let path = std::env::var(key).unwrap();
        assert!(path.starts_with("/tmp/") && !path.contains(".."));
        std::fs::DirBuilder::new().mode(0o700).create(path).unwrap();
    }
    let result = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
        .unwrap()
        .block_on(trial(revision));
    // The workflow keeps only generated measurements with no model files,
    // account state, keys, private archives or conversation history.
    println!("{}", serde_json::to_string(&result).unwrap());
    std::process::ExitCode::SUCCESS
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The local confined Laboratory worker is available on Linux only.");
}

#[cfg(target_os = "linux")]
async fn trial(revision: String) -> serde_json::Value {
    use experiment::{Offer, operator, session, tool};
    use fiote::communication::decision::{Engine, qwen};
    use lince_laboratory::geist::{runtime::Will, worker::{Subject, admission::pressure}};
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    let engine = Arc::new(fixture::engine().await);
    let cell = store::cells::local(&engine.store.pool).await.unwrap().unwrap();
    let root = tempfile::tempdir().unwrap();
    cell::geist::install(&engine, cell.uid, root.path().to_path_buf()).unwrap();
    let room = Offer::new(&engine, Subject::room(Will::Welcome),
        "Welcome visitors", "Greet a visitor in the Welcome room with one push and four flashes.")
        .await;
    let hillside = Offer::new(&engine, Subject::Site(Box::default()),
        "Hillside house planning", "Plan a house on the hillside and compare private site designs.")
        .await;
    let (visitor, denied) = session(&engine, "stranger");
    let (assistant, tools) = session(&engine, "concierge");
    assert_eq!(pressure().admissions, 0);
    for offer in [&room, &hillside] {
        assert_eq!(tool(&denied, offer.invoke("unauthorized")).await["ok"], false);
        let mut stale = offer.invoke("stale");
        stale["binding"]["revision"] = json!(0);
        assert_eq!(tool(&tools, stale).await["ok"], false);
    }
    assert_eq!(pressure().admissions, 0);
    let direct_room = room.direct(&engine).await;
    let direct_plan = hillside.direct(&engine).await;
    assert_eq!(pressure().admissions, 2);

    let raw = Arc::new(Mutex::new(None));
    let model = Engine::from_model(Arc::new(
        qwen::Driver::new("/weights".into()).with_diagnostic(raw.clone())
    ));
    assert!(model.present() && !model.loaded());
    let greeting = "Please greet a visitor in the Welcome room with one push and four flashes.";
    let plan = "Please plan a house on the hillside and compare private site designs.";
    let mut samples = Vec::new();
    for (i, (text, offers, expected, reference)) in [
        (greeting, [&room, &hillside], &room, &direct_room),
        (greeting, [&hillside, &room], &room, &direct_room),
        (plan, [&room, &hillside], &hillside, &direct_plan),
    ].into_iter().enumerate() {
        let generation = i as u64 + 1;
        let ticket = format!("assistant-{generation}");
        let (receipt, choice) = route::run(&model, &tools, text, offers, generation, &ticket)
            .await.unwrap_or_else(|error| panic!("route {generation}: {error}, {:?}", raw.lock().unwrap()));
        assert!(model.loaded() && !model.busy());
        let answer = raw.lock().unwrap().take().expect("No language model output");
        let proof = expected.proof(&receipt);
        assert_eq!(proof, *reference);
        // Cursor reads, retry and replay must all preserve the original result.
        assert_eq!(experiment::read(&tools, tool(&tools, expected.invoke(&ticket)).await).await, receipt);
        let replay = operator(&engine, json!({"do":"replay","binding":expected.binding,
            "ticket":ticket})).await;
        assert_eq!(replay["matches"], true);
        assert_eq!(replay["external_calls"], 0);
        assert_eq!(pressure().admissions, 2 + generation);
        assert_eq!(pressure().active, 0);
        samples.push(json!({
            "ticket":ticket,"input":text,"choice":choice,"raw":answer,
            "experiment":receipt["effects"][0]["experiment"],
            "worker_ms":receipt["effects"][0]["capture"]["elapsed_ms"],
            "enforcement":receipt["effects"][0]["capture"]["enforcement"],
            "proof":proof,"replay":replay["matches"],"replay_calls":replay["external_calls"]
        }));
    }
    for offer in [&room, &hillside] {
        operator(&engine, json!({"do":"change","binding":offer.binding,"change":"disable"})).await;
        assert_eq!(tool(&tools, offer.invoke("revoked")).await["ok"], false);
    }
    drop((tools, assistant, denied, visitor));
    let end = pressure();
    assert_eq!(end.admissions, 5);
    assert_eq!((end.active, end.reserved_bytes, end.reserved_tasks, end.reserved_cores), (0,0,0,0));
    json!({
        "revision":revision,"format":1,"model":model.information(),
        "direct":[direct_room,direct_plan],"fiote":samples,
        "worker_admissions":end.admissions,"active_after":end.active,
        "refused":["wrong conversation","stale revision","disabled binding"],
        "network":"none","inference_spend_usd":0
    })
}
