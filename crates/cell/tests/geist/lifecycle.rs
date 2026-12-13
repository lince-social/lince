use super::*;

#[tokio::test]
async fn replacement_with_an_identical_guard_cannot_adopt_or_release_old_work() {
    let (engine, _root) = host().await;
    let feature = Arc::new(NewFeature::default());
    let first = engine
        .behaviors
        .attach("drawing".into(), feature.clone())
        .unwrap();
    let id = enable(
        &engine,
        json!({
            "name":"Move the guide","budget_ms":30000,"runtime":"rule","reads":{},
            "actions":[{"call":{"owner":"drawing","member":"write","version":1,"args":{"level":4}}}]
        }),
    )
    .await;
    let invoke = |key: &str| json!({"do":"invoke","binding":id,"ticket":key});
    let accept = |key: &str| json!({"do":"review","binding":id,"ticket":key,"accept":true});
    call(&engine, invoke("before")).await.unwrap();
    drop(first);
    // The same Arc, same address, same contract and same owner guard, but a
    // different registration. Pointer equality alone cannot detect this.
    let _new = engine
        .behaviors
        .attach("drawing".into(), feature.clone())
        .unwrap();
    assert!(call(&engine, accept("before")).await.is_err());
    assert_eq!(feature.effect.load(Ordering::Acquire), 0);
    for change in ["pause", "resume"] {
        call(&engine, json!({"do":"change","binding":id,"change":change}))
            .await
            .unwrap();
    }
    assert_eq!(feature.releases.load(Ordering::Acquire), 0);
    call(&engine, invoke("live")).await.unwrap();
    call(&engine, accept("live")).await.unwrap();
    assert_eq!(feature.effect.load(Ordering::Acquire), 4);
    call(&engine, invoke("pending")).await.unwrap();
    call(
        &engine,
        json!({"do":"change","binding":id,"change":"release"}),
    )
    .await
    .unwrap();
    assert!(call(&engine, invoke("pending")).await.is_err());
    assert!(call(&engine, accept("pending")).await.is_err());
    let history = call(&engine, json!({"do":"history","binding":id}))
        .await
        .unwrap();
    assert_eq!(history[0]["status"], "rejected");
    assert_eq!(history[1]["status"], "committed");
    assert_eq!(history[2]["status"], "withdrawn");
    assert_eq!(feature.releases.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn replacing_only_the_observer_with_an_equal_value_invalidates_the_proposal() {
    let (engine, _root) = host().await;
    let before = engine
        .behaviors
        .attach("meter".into(), Arc::new(NewFeature::default()))
        .unwrap();
    let target = record(&engine).await;
    let id = enable(
        &engine,
        json!({
            "name":"Reading","budget_ms":30000,"runtime":"rule",
            "reads":{"a":{"owner":"meter","member":"sample","version":1}},
            "actions":[{"call":{"owner":"engine","member":"set-quantity-exact","version":1,
                "subject":target,"args":{"amount":"5"}}}]
        }),
    )
    .await;
    let ask = |key: &str| json!({"do":"invoke","ticket":key,"binding":id,"review":true});
    let accept = |key: &str| json!({"do":"review","ticket":key,"binding":id,"accept":true});
    call(&engine, ask("old")).await.unwrap();
    drop(before);
    let _new = engine
        .behaviors
        .attach("meter".into(), Arc::new(NewFeature::default()))
        .unwrap();
    assert!(call(&engine, accept("old")).await.is_err());
    assert_eq!(quantity(&engine, &target).await, 1.);
    // A fresh decision can resolve the compatible contract after reconnect.
    call(&engine, ask("new")).await.unwrap();
    call(&engine, accept("new")).await.unwrap();
    assert_eq!(quantity(&engine, &target).await, 5.);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_training_action_pins_its_operator_selected_provider_through_review() {
    let (engine, root) = host().await;
    let _trainer = tokio::net::UnixListener::bind(root.path().join("fit")).unwrap();
    let attach = json!({"do":"provider","name":"trainer","socket":root.path().join("fit")});
    call(&engine, attach.clone()).await.unwrap();
    let draft = json!({
        "name":"Fit","budget_ms":30000,"reads":{},"runtime":"rule",
        "actions":[{"call":{"owner":"laboratory","member":"train","version":1,
            "args":{"provider":"trainer","operation":{"Start":{"id":"project"}}}}}]
    });
    let id = enable(&engine, draft.clone()).await;
    let ticket = "train";
    call(
        &engine,
        json!({"do":"invoke","binding":id,"ticket":ticket,"review":true}),
    )
    .await
    .unwrap();
    call(&engine, attach).await.unwrap();
    assert!(
        call(
            &engine,
            json!({"do":"review","binding":id,"ticket":ticket,"accept":true})
        )
        .await
        .is_err()
    );
    let history = call(&engine, json!({"do":"history","binding":id}))
        .await
        .unwrap();
    assert_eq!(history[0]["effects"], 0);
    assert_eq!(history[0]["status"], "rejected");
    let mut unpinned = draft;
    unpinned["actions"][0]["slots"] = json!({"/provider":{"domain":{"choice":["trainer"]},
        "value":{"literal":"trainer"}}});
    assert!(
        call(&engine, json!({"do":"validate","draft":unpinned}))
            .await
            .is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cancellation_and_interruption_retire_provider_tickets_without_resending() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        time::{Duration, timeout},
    };
    let (engine, root) = host().await;
    let socket = root.path().join("local");
    let server = tokio::net::UnixListener::bind(&socket).unwrap();
    call(
        &engine,
        json!({"do":"provider","name":"local","socket":socket}),
    )
    .await
    .unwrap();
    let feature = Arc::new(NewFeature::default());
    let _lease = engine
        .behaviors
        .attach("meter".into(), feature.clone())
        .unwrap();
    let id = enable(
        &engine,
        json!({
            "name":"Read one sensor","budget_ms":30000,
            "reads":{"value":{"owner":"meter","member":"sample","version":1}},
            "runtime":{"structured":{"provider":"local","inputs":{"x":{"read":"/reads/value"}},
                "outputs":{"ok":"boolean"}}},"result":{"read":"/model/ok"}
        }),
    )
    .await;
    let invoke = |key: &str| json!({"do":"invoke","ticket":key,"binding":id});
    let wait = Duration::from_secs(5);
    for ticket in ["paused", "lost", "stale"] {
        let host = engine.clone();
        let request = invoke(ticket);
        let job = tokio::spawn(async move { call(&host, request).await });
        let (mut stream, _) = timeout(wait, server.accept()).await.unwrap().unwrap();
        let mut bytes = vec![0; stream.read_u32().await.unwrap() as usize];
        stream.read_exact(&mut bytes).await.unwrap();
        let frame: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(frame["inputs"]["x"], 0);
        assert!(
            timeout(wait, call(&engine, invoke(ticket)))
                .await
                .unwrap()
                .is_err()
        );
        match ticket {
            "paused" => {
                call(
                    &engine,
                    json!({"do":"change","binding":id,"change":"pause"}),
                )
                .await
                .unwrap();
                assert!(timeout(wait, job).await.unwrap().unwrap().is_err());
                call(
                    &engine,
                    json!({"do":"change","binding":id,"change":"resume"}),
                )
                .await
                .unwrap();
            }
            "lost" => {
                job.abort();
                let _ = job.await;
            }
            _ => {
                feature.epoch.fetch_add(1, Ordering::AcqRel);
                let response = serde_json::to_vec(&json!({"version":1,"nonce":frame["nonce"],
                    "outputs":{"ok":true}}))
                .unwrap();
                stream.write_u32(response.len() as u32).await.unwrap();
                stream.write_all(&response).await.unwrap();
                assert!(timeout(wait, job).await.unwrap().unwrap().is_err());
            }
        }
        assert!(
            timeout(wait, call(&engine, invoke(ticket)))
                .await
                .unwrap()
                .is_err()
        );
        let head = call(&engine, json!({"do":"inspect","binding":id}))
            .await
            .unwrap();
        assert!(head["pending"].is_null());
    }
    let history = call(&engine, json!({"do":"history","binding":id}))
        .await
        .unwrap();
    assert_eq!(history[0]["status"], "withdrawn");
    assert_eq!(history[1]["status"], "withdrawn");
    assert_eq!(history[2]["status"], "rejected");
}
