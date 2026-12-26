use super::*;
use tokio::net::TcpStream;

struct Service {
    listener: TcpListener,
    session: Session,
    client: ChatGpt,
}

impl Service {
    async fn new(saved: Account) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let session = Session {
            auth: Auth::at(&base).unwrap(),
            store: Arc::new(MemoryCredential(Mutex::new(saved.encode().unwrap()))),
            lock: Default::default(),
        };
        let client = provider_with_session(&format!("{base}/v1/"), session.clone());
        Self {
            listener,
            session,
            client,
        }
    }

    async fn receive(&self, route: &str, token: Option<&str>) -> (TcpStream, Value) {
        let (mut socket, _) =
            tokio::time::timeout(std::time::Duration::from_secs(5), self.listener.accept())
                .await
                .unwrap()
                .unwrap();
        let (headers, body) = read(&mut socket).await;
        assert!(headers.starts_with(route), "{headers}");
        let bearer = headers.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim())
        });
        assert_eq!(bearer, token.map(|t| format!("Bearer {t}")).as_deref());
        (socket, body)
    }

    async fn renew(&self) {
        let (socket, _) = self.receive("POST /api/accounts/oauth/token ", None).await;
        respond(
            socket,
            200,
            json!({
                "access_token":"new-access", "refresh_token":"rotated", "expires_in":3600,
                "token_type":"Bearer"
            }),
        )
        .await;
    }

    async fn saved(&self) -> Account {
        Account::decode(&self.session.store.read().await.unwrap()).unwrap()
    }
}

async fn respond(mut socket: TcpStream, status: u16, value: Value) {
    let body = value.to_string();
    let head = format!(
        "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    socket.write_all(head.as_bytes()).await.unwrap();
    socket.write_all(body.as_bytes()).await.unwrap();
}

fn current() -> Account {
    Account::decode(&account()).unwrap()
}

fn now() -> u64 {
    chrono::Utc::now().timestamp() as u64
}

#[tokio::test]
async fn refreshes_inside_five_minutes_and_preserves_access_only_sessions() {
    let mut saved = current();
    saved.expires_at = now() + 240;
    let api = Service::new(saved.clone()).await;
    let (result, ()) = tokio::join!(api.session.token(), api.renew());
    assert_eq!(result.unwrap().0, "new-access");
    assert_eq!(api.saved().await.refresh_token.0, "rotated");
    saved.refresh_token = Secret::default();
    let ephemeral = Service::new(saved).await;
    assert_eq!(ephemeral.session.token().await.unwrap().0, "fixture-access");
}

#[tokio::test]
async fn simultaneous_unauthorized_requests_share_one_rotation() {
    let api = Service::new(current()).await;
    let server = async {
        let (a, _) = api.receive("GET /v1/models ", Some("fixture-access")).await;
        let (b, _) = api.receive("GET /v1/models ", Some("fixture-access")).await;
        respond(a, 401, json!({"error":"invalid_token"})).await;
        respond(b, 401, json!({"error":{"code":"token_expired"}})).await;
        api.renew().await;
        for _ in 0..2 {
            let (socket, _) = api.receive("GET /v1/models ", Some("new-access")).await;
            respond(socket, 200, json!({"models":[]})).await;
        }
    };
    let (first, second, ()) = tokio::join!(api.client.models(), api.client.models(), server);
    assert!(first.unwrap().is_empty());
    assert!(second.unwrap().is_empty());
    assert_eq!(api.saved().await.refresh_token.0, "rotated");
}

#[tokio::test]
async fn permission_and_plan_refusals_do_not_trigger_renewal() {
    for (status, code) in [
        (401, "subscription_sharing_usage_limit_exceeded"),
        (401, "insufficient_scope"),
        (403, "forbidden"),
    ] {
        let api = Service::new(current()).await;
        let server = async {
            let (socket, _) = api.receive("GET /v1/models ", Some("fixture-access")).await;
            respond(socket, status, json!({"error":{"code":code}})).await;
        };
        let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(api.client.models(), server)
        })
        .await
        .unwrap();
        let detail = result.unwrap_err();
        assert!(detail.contains(code));
        let failure = fiote::config::Failure::of_reply(&detail);
        assert_eq!(failure.repair, fiote::config::Repair::Retry);
        assert!(
            failure
                .reason
                .contains(if status == 401 && code.starts_with("subscription_") {
                    "usage limit"
                } else {
                    "permission"
                })
        );
        assert_eq!(api.saved().await.refresh_token.0, "fixture-refresh");
    }
}

#[tokio::test]
async fn a_rejected_chat_replays_the_original_input_once() {
    let api = Service::new(current()).await;
    let server = async {
        let (socket, original) = api
            .receive("POST /v1/responses ", Some("fixture-access"))
            .await;
        respond(socket, 401, json!({"error":{"code":"invalid_token"}})).await;
        api.renew().await;
        let (socket, retried) = api.receive("POST /v1/responses ", Some("new-access")).await;
        assert_eq!(retried, original);
        respond(
            socket,
            200,
            completed("Recovered", false)["response"].clone(),
        )
        .await;
    };
    let messages = [Message::User("Continue".into())];
    let (answer, ()) = tokio::join!(api.client.complete("Instructions", &messages, &[]), server);
    assert_eq!(answer.unwrap().text, "Recovered");
}

#[tokio::test]
async fn compaction_stops_after_one_rejection_of_the_renewed_token() {
    let api = Service::new(current()).await;
    let server = async {
        for key in ["fixture-access", "new-access"] {
            let (socket, _) = api.receive("POST /v1/responses/compact ", Some(key)).await;
            respond(socket, 401, json!({"error":"invalid_token"})).await;
            if key == "fixture-access" {
                api.renew().await;
            }
        }
    };
    let messages = [Message::User("Continue".into())];
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(
            api.client
                .compact("Instructions", &messages, &fiote::provider::DiscardText),
            server
        )
    })
    .await
    .unwrap();
    assert!(result.unwrap_err().contains("HTTP 401"));
}

#[tokio::test]
async fn a_late_unauthorized_response_cannot_send_to_another_account() {
    let api = Service::new(current()).await;
    let server = async {
        let (socket, _) = api
            .receive("POST /v1/responses ", Some("fixture-access"))
            .await;
        let mut switched = current();
        switched.subject = "someone-else".into();
        switched.access_token = Secret("different-access".into());
        api.session
            .store
            .replace(&account(), switched.encode().unwrap())
            .await
            .unwrap();
        respond(socket, 401, json!({"error":"invalid_token"})).await;
    };
    let messages = [Message::User("Private".into())];
    let (result, ()) = tokio::join!(api.client.complete("Instructions", &messages, &[]), server);
    assert!(result.unwrap_err().contains("account changed"));
    assert_eq!(api.saved().await.access_token.0, "different-access");
}

#[tokio::test]
async fn failed_renewal_keeps_the_saved_session_and_distinguishes_revocation() {
    for (status, code, expected) in [
        (503, "temporarily_unavailable", "Retry later"),
        (400, "invalid_grant", "Continue with ChatGPT again"),
    ] {
        let mut saved = current();
        saved.expires_at = now() - 86400;
        let api = Service::new(saved.clone()).await;
        let server = async {
            let (socket, _) = api.receive("POST /api/accounts/oauth/token ", None).await;
            respond(socket, status, json!({"error":code})).await;
        };
        let (result, ()) = tokio::join!(api.session.token(), server);
        assert!(result.unwrap_err().contains(expected));
        assert_eq!(
            api.session.store.read().await.unwrap().0,
            saved.encode().unwrap().0
        );
        if status == 503 {
            let (result, ()) = tokio::join!(api.session.token(), api.renew());
            assert_eq!(result.unwrap().0, "new-access");
        }
    }
}
