//! Saving is never refused because something is running: a reply being written finishes as it
//! started, and what was saved applies from the next reply, which the saved words say.

use super::*;
use fiote::connection::{Connection, Profile, Request as ConnectionRequest};

const NEXT: &str = "Saved. Applies from the next reply.";

/// Pretends Fiote `fiote` writes a reply in `thread`, as a run does.
async fn writing(host: &Host, thread: &str, fiote: &str) {
    let (stop, _) = watch::channel(false);
    host.running.lock().await.insert(
        (thread.into(), fiote.into()),
        Running {
            shutdown: Default::default(),
            record: fiote.into(),
            stop,
        },
    );
}

async fn connections(host: &Host, record: &str, request: ConnectionRequest) -> Status {
    host.handle(Request::Connections {
        record: record.into(),
        request,
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn every_setting_is_saved_during_a_reply_and_applies_from_the_next_one() {
    let (host, _, _root, record, thread) = fixture(false).await;
    let original = host.load(&record).unwrap().unwrap().settings;
    connections(
        &host,
        &record,
        ConnectionRequest::Save {
            profile: Profile {
                id: "work".into(),
                name: "Work key".into(),
                connection: Connection::Model {
                    settings: original.clone(),
                },
            },
        },
    )
    .await;
    connections(
        &host,
        &record,
        ConnectionRequest::Save {
            profile: Profile {
                id: "outside".into(),
                name: "Outside program".into(),
                connection: Connection::External,
            },
        },
    )
    .await;
    writing(&host, &thread, &record).await;

    // The folder.
    let folder = tempfile::tempdir().unwrap();
    let status = host
        .handle(Request::WorkingDirectory {
            record: record.clone(),
            directory: folder.path().into(),
        })
        .await
        .unwrap();
    assert_eq!(status.saved.as_deref(), Some(NEXT));
    assert_eq!(
        status.working_directory.configured.canonicalize().unwrap(),
        folder.path().canonicalize().unwrap()
    );

    // Choosing a connection, an outside program, and none.
    let status = connections(
        &host,
        &record,
        ConnectionRequest::Select {
            id: "work".into(),
            api_key: None,
        },
    )
    .await;
    assert_eq!(status.saved.as_deref(), Some(NEXT));
    let status = connections(
        &host,
        &record,
        ConnectionRequest::Select {
            id: "outside".into(),
            api_key: None,
        },
    )
    .await;
    assert_eq!(status.saved.as_deref(), Some(NEXT));
    assert_eq!(
        status.connections.profiles.selected.as_deref(),
        Some("outside")
    );
    assert!(
        host.load(&record)
            .unwrap()
            .unwrap()
            .settings
            .provider
            .0
            .is_empty()
    );
    let status = connections(&host, &record, ConnectionRequest::Deselect).await;
    assert_eq!(status.saved.as_deref(), Some(NEXT));
    assert!(status.connections.profiles.selected.is_none());

    // Signing out of an account.
    let native = Settings {
        enabled: true,
        provider: fiote::config::ProviderKind(fiote::communication::auth::PROVIDER.into()),
        model: "fixture-model".into(),
        ..Default::default()
    };
    host.save_native_profile(&record, &native).await.unwrap();
    let account = fiote::communication::auth::Account {
        client_id: "oaiapp_fixture".into(),
        subject: "fixture".into(),
        email: None,
        host_id: "urn:uuid:fixture".into(),
        access_token: Secret("fixture-access".into()),
        refresh_token: Secret::default(),
        id_token: Secret::default(),
        scopes: vec!["chatgpt.tokens.use.direct".into()],
        expires_at: u64::MAX,
    };
    host.credentials
        .put(credentials::slot(&native), account.encode().unwrap())
        .await
        .unwrap();
    let status = connections(
        &host,
        &record,
        ConnectionRequest::Logout {
            id: "native".into(),
        },
    )
    .await;
    assert_eq!(
        status.saved.as_deref(),
        Some("Signed out. Applies from the next reply.")
    );
    assert!(
        status
            .connections
            .check
            .unwrap()
            .detail
            .contains("Signed out")
    );

    // An agent program that is not connected cannot sign out, but not because of the reply.
    let error = host
        .handle(Request::AgentLogout {
            record: record.clone(),
        })
        .await
        .unwrap_err();
    assert!(!error.contains("Stop"), "{error}");

    // The reply is untouched, and once it ends a save applies at once.
    assert!(host.running.lock().await.in_thread(&thread));
    host.running.lock().await.clear();
    let status = host
        .handle(Request::Configure {
            record: record.clone(),
            settings: original,
            api_key: None,
        })
        .await
        .unwrap();
    assert_eq!(status.saved.as_deref(), Some("Saved"));
}

#[tokio::test]
async fn another_fiotes_reply_does_not_change_the_words_of_a_save() {
    let (host, _, _root, record, thread) = fixture(false).await;
    let other = host
        .handle(Request::Create {
            head: "Research".into(),
        })
        .await
        .unwrap()
        .record;
    writing(&host, &thread, &other).await;
    let folder = tempfile::tempdir().unwrap();
    let status = host
        .handle(Request::WorkingDirectory {
            record,
            directory: folder.path().into(),
        })
        .await
        .unwrap();
    assert_eq!(status.saved.as_deref(), Some("Saved"));
}
