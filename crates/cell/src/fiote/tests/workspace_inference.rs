//! Exercise the actual configured-thread boundary with a local provider only.
use super::*;
use fiote::provider::{SceneCapabilities, SceneSeed};
use tokio::sync::Notify;

#[derive(Default)]
struct Recorder {
    sent: std::sync::Mutex<Vec<(String, Option<u64>)>>,
    dispatched: Notify,
    resume: Notify,
}

#[async_trait::async_trait]
impl Provider for Recorder {
    fn scene_capabilities(&self) -> SceneCapabilities {
        SceneCapabilities {
            operations: Some(&["place"]),
            seed: SceneSeed::RequestOnly,
        }
    }
    async fn complete(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
    ) -> Result<Reply, String> {
        panic!("The workspace must pass its sampling options to the adapter")
    }
    async fn complete_seeded(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
        seed: Option<u64>,
    ) -> Result<Reply, String> {
        assert!(tools.is_empty());
        assert!(!system.contains("This is my prompt"));
        let [Message::User(text)] = messages else {
            panic!("Unexpected history, tools or attachments")
        };
        self.sent.lock().unwrap().push((text.clone(), seed));
        if text == "pause" {
            self.dispatched.notify_one();
            self.resume.notified().await;
        }
        Ok(Reply {
            text: text.clone(),
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn one_shot_requests_forward_the_seed_and_enforce_the_reply_byte_limit() {
    let (mut host, _, _root, record, thread) = fixture(false).await;
    let provider = Arc::new(Recorder::default());
    Arc::get_mut(&mut host).unwrap().provider = Some(provider.clone());
    let model = host.workspace_model(&thread).await.unwrap();
    assert_eq!(model.agent, record);
    assert!(host.workspace_delegator(&record, &model).await.is_err());
    assert!(host.workspace_delegator(&thread, &model).await.is_err());
    let caps = host.workspace_scene_capabilities(&model).await.unwrap();
    assert_eq!(caps.seed, SceneSeed::RequestOnly);
    assert_eq!(caps.operations.unwrap(), ["place"]);
    let prompt = "place bench as seat size 2 1 1 at 3 4";
    for _ in 0..2 {
        let reply = host
            .workspace_reply_checked(&model, prompt, &[], Some(92), || async { Ok(()) })
            .await
            .unwrap();
        assert_eq!(reply, prompt);
    }
    assert_eq!(
        *provider.sent.lock().unwrap(),
        vec![(prompt.to_string(), Some(92)); 2]
    );
    let full = "é".repeat(4096);
    assert_eq!(
        host.workspace_reply(&model, &full, &[]).await.unwrap(),
        full
    );
    assert!(
        host.workspace_reply(&model, &format!("{full}x"), &[])
            .await
            .is_err()
    );
    assert!(
        host.workspace_reply(&model, &"x".repeat(16385), &[])
            .await
            .is_err()
    );
    assert_eq!(provider.sent.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn dispatch_refuses_revoked_grants_and_rejects_a_late_answer_from_a_changed_model() {
    let (mut host, script, _root, record, thread) = fixture(false).await;
    let model = host.workspace_model(&thread).await.unwrap();
    let result = host
        .workspace_reply_checked(&model, "one frame", &[], None, || async {
            Err("thumbnail expired".into())
        })
        .await;
    assert_eq!(result.unwrap_err(), "thumbnail expired");
    assert!(script.observed.lock().unwrap().is_empty());
    assert!(
        host.workspace_reply(&model, "create a file", &[])
            .await
            .is_err()
    );
    assert!(!_root.path().join("hello.txt").exists());
    let provider = Arc::new(Recorder::default());
    Arc::get_mut(&mut host).unwrap().provider = Some(provider.clone());
    let change = async {
        provider.dispatched.notified().await;
        let mut config = host.load(&record).unwrap().unwrap();
        config.settings.model = "different-receiver".into();
        save(&host.path(&record).unwrap(), &config).unwrap();
        provider.resume.notify_one();
    };
    let (answer, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(host.workspace_reply(&model, "pause", &[]), change)
    })
    .await
    .unwrap();
    assert!(answer.unwrap_err().contains("connection changed"));
    assert!(
        host.workspace_reply(&model, "send again", &[])
            .await
            .is_err()
    );
    assert_eq!(provider.sent.lock().unwrap().len(), 1);
}
