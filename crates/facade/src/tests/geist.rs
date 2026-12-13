//! Exercise the browser route with the same cookies and Record permissions as /live.
use super::{Facade, State, fixture, record, user};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use std::path::PathBuf;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Browser {
    client: Client,
    origin: String,
    _server: Facade,
    _scratch: Scratch,
}

impl Browser {
    async fn open(state: &State) -> Self {
        let path = std::env::temp_dir().join(format!("facade-geist-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        let scratch = Scratch(path);
        cell::geist::install(&state.cell.engine, "fixture".into(), scratch.0.clone()).unwrap();
        let server = Facade::start(state.cell.clone(), "127.0.0.1:0")
            .await
            .unwrap();
        Self {
            client: Client::new(),
            origin: format!("http://{}", server.address),
            _server: server,
            _scratch: scratch,
        }
    }

    fn post(&self, path: &str) -> RequestBuilder {
        self.client
            .post(format!("{}{path}", self.origin))
            .header("Origin", &self.origin)
    }

    async fn login(&self, username: &str) -> String {
        let response = self
            .post("/login")
            .json(&json!({"username":username,"password":"facade-test-password"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        response.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }

    async fn request(&self, cookie: &str, body: Value, expected: u16) -> Value {
        let response = self
            .post("/geist")
            .header("Cookie", cookie)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.headers()["cache-control"], "no-store");
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        assert_eq!(status, expected, "{} returned {text}", body["do"]);
        if status == 200 {
            serde_json::from_str(&text).unwrap()
        } else {
            Value::String(text)
        }
    }
}

#[tokio::test]
async fn private_bindings_follow_the_authenticated_person_across_browser_sessions() {
    let state = fixture().await;
    let one = user(&state, "first-writer", true).await;
    let two = user(&state, "second-writer", true).await;
    let browser = Browser::open(&state).await;
    let list = json!({"do":"list"});
    let anonymous = browser.post("/geist").json(&list).send().await.unwrap();
    assert_eq!(anonymous.status(), 401);
    let first = browser.login(&one.username).await;
    let second = browser.login(&two.username).await;
    let install = json!({"do":"install","draft":{
        "name":"Private sensor","runtime":"rule","reads":{},"budget_ms":30000,
        "result":{"read":"/event/reading"}
    }});
    let foreign = browser
        .client
        .post(format!("{}/geist", browser.origin))
        .header("Origin", "https://elsewhere.invalid")
        .header("Cookie", &first)
        .json(&install)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), 403);
    assert_eq!(browser.request(&first, list.clone(), 200).await, json!([]));
    let saved = browser.request(&first, install.clone(), 200).await;
    assert_eq!(saved["status"], "inert");
    let id = &saved["binding"];
    let change = |op: &str| json!({"do":"change","change":op,"binding":id});
    // This valid event also exercises the larger route-specific JSON limit.
    let reading = "private measurement".repeat(512);
    let invoke = json!({"do":"invoke","binding":id,"ticket":"sample",
        "event":{"reading":reading}});
    browser.request(&first, invoke.clone(), 422).await;
    browser.request(&first, change("enable"), 200).await;
    let receipt = browser.request(&first, invoke.clone(), 200).await;
    assert_eq!(receipt["status"], "passed");
    assert_eq!(receipt["decision"]["result"], reading);
    assert_eq!(browser.request(&first, invoke, 200).await, receipt);

    let replay = json!({"do":"replay","binding":id,"ticket":"sample"});
    let history = json!({"do":"history","binding":id});
    assert_eq!(browser.request(&second, list.clone(), 200).await, json!([]));
    for command in [
        json!({"do":"inspect","binding":id}),
        json!({"do":"invoke","binding":id,"ticket":"sample"}),
        replay.clone(),
        history.clone(),
        change("release"),
    ] {
        let error = browser.request(&second, command, 422).await;
        assert!(!error.as_str().unwrap().contains("private measurement"));
    }
    let other = browser.request(&second, install, 200).await;
    assert_ne!(other["binding"], *id);
    browser
        .post("/logout")
        .header("Cookie", &first)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    browser.request(&first, change("disable"), 401).await;
    browser.request(&first, replay.clone(), 401).await;
    let fresh = browser.login(&one.username).await;
    let owned = browser.request(&fresh, list.clone(), 200).await;
    assert_eq!(owned.as_array().unwrap().len(), 1);
    assert_eq!(owned[0]["binding"], *id);
    assert_eq!(owned[0]["status"], "enabled");
    assert_eq!(browser.request(&fresh, replay, 200).await["matches"], true);
    let released = browser.request(&fresh, change("release"), 200).await;
    assert_eq!(released["status"], "released");
    let next = json!({"do":"invoke","binding":id,"ticket":"next","event":{"reading":1}});
    browser.request(&fresh, next, 422).await;
    let records = browser.request(&fresh, history, 200).await;
    assert_eq!(records.as_array().unwrap().len(), 1);
    assert_eq!(records[0]["ticket"], "sample");
    let remaining = browser.request(&second, list, 200).await;
    assert_eq!(remaining, json!([other]));
}

#[tokio::test]
async fn review_rechecks_record_permission_after_the_writer_loses_access() {
    let state = fixture().await;
    let target = record(&state, "Stock").await;
    let writer = user(&state, "stock-writer", true).await;
    let pool = &state.cell.store.pool;
    store::visibility::grant(pool, "actor", Some(&writer.uid), &target)
        .await
        .unwrap();
    let browser = Browser::open(&state).await;
    let cookie = browser.login(&writer.username).await;
    let install = json!({"do":"install","draft":{
        "name":"Adjust stock","runtime":"rule","reads":{},"budget_ms":30000,
        "actions":[{"review":true,"call":{"owner":"engine","version":1,
            "member":"set-quantity-exact","subject":target,"args":{"amount":"3"}},
            "slots":{"/amount":{"domain":{"choice":["3","4"]},"value":{"read":"/event/amount"}}}}]
    }});
    let saved = browser.request(&cookie, install, 200).await;
    let id = &saved["binding"];
    let enable = json!({"do":"change","binding":id,"change":"enable"});
    browser.request(&cookie, enable, 200).await;
    let quantity = || store::records::quantity(pool, &target);
    for (ticket, amount, status) in [("approved", "3", 200), ("withdrawn", "4", 422)] {
        let invoke = json!({"do":"invoke","ticket":ticket,"binding":id,"event":{"amount":amount}});
        let before = quantity().await.unwrap().unwrap();
        let pending = browser.request(&cookie, invoke, 200).await;
        assert_eq!(pending["status"], "proposed");
        assert_eq!(quantity().await.unwrap().unwrap(), before);
        if ticket == "withdrawn" {
            let update = store::auth::ensure_permission(pool, "record", "update")
                .await
                .unwrap();
            store::auth::revoke(pool, writer.role_id, update)
                .await
                .unwrap();
        }
        let accept = json!({"do":"review","binding":id,"ticket":ticket,"accept":true});
        browser.request(&cookie, accept, status).await;
        assert_eq!(quantity().await.unwrap().unwrap().to_string(), "3");
    }
    let history = json!({"do":"history","binding":id});
    let entries = browser.request(&cookie, history, 200).await;
    assert_eq!(entries[0]["status"], "committed");
    assert_eq!(entries[1]["status"], "rejected");
    assert_eq!(entries[1]["effects"], 0);
}
