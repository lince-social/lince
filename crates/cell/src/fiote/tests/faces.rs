//! Faces: a Fiote's chosen picture kept in this Cell's Fiote folder, a person's published
//! avatar this Cell holds, and the local person's own id.

use super::threads::{add_fiote, always, list, person, row, settle};
use super::*;
use fiote::config::{ParticipantKind, ThreadQuery};

fn photo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fiote/photo.png")
}

async fn picture(host: &Host, record: &str, picture: Option<PathBuf>) -> Result<Status, String> {
    host.handle(Request::Picture {
        record: record.into(),
        picture,
    })
    .await
}

#[tokio::test]
async fn a_fiote_picture_is_copied_into_the_fiote_folder_and_shown_on_its_face() {
    let (host, _, root, design, thread) = fixture(false).await;
    let status = picture(&host, &design, Some(photo())).await.unwrap();
    assert_eq!(status.saved.as_deref(), Some("Saved"));
    let kept = PathBuf::from(status.picture.clone().unwrap());
    assert!(kept.is_absolute());
    assert!(kept.starts_with(host.directory.join("pictures")));
    assert_eq!(
        std::fs::read(&kept).unwrap(),
        std::fs::read(photo()).unwrap()
    );
    // The Fiote's page and its face in a thread show the same picture.
    assert_eq!(
        host.handle(Request::Inspect {
            record: design.clone()
        })
        .await
        .unwrap()
        .picture,
        status.picture
    );
    host.send(&thread, "Hello").await.unwrap().unwrap();
    wait(&host).await;
    let rows = list(&host, ThreadQuery::default()).await;
    let face = row(&rows, &thread)
        .participants
        .iter()
        .find(|someone| someone.id == design)
        .unwrap()
        .clone();
    assert_eq!(face.kind, ParticipantKind::Fiote);
    assert_eq!(face.picture, status.picture);

    // What is not a picture of at most 2 MiB, or not a file, is refused and changes nothing.
    let text = root.path().join("note.png");
    std::fs::write(&text, "not a picture").unwrap();
    let large = root.path().join("large.png");
    let mut bytes = std::fs::read(photo()).unwrap();
    bytes.resize(2 * 1024 * 1024 + 1, 0);
    std::fs::write(&large, bytes).unwrap();
    for refused in [
        text,
        large,
        PathBuf::from("relative.png"),
        root.path().into(),
    ] {
        assert!(picture(&host, &design, Some(refused)).await.is_err());
    }
    assert!(picture(&host, &thread, Some(photo())).await.is_err());
    assert_eq!(host.fiote_picture(&design), status.picture);

    // None clears it, and the copy goes.
    let status = picture(&host, &design, None).await.unwrap();
    assert_eq!(status.picture, None);
    assert!(!kept.exists());
}

#[tokio::test]
async fn a_person_shows_the_avatar_of_their_published_profile_and_the_list_names_me() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    let gabriel = person(&host, "Gabriel").await;
    let avatar = std::fs::read(photo()).unwrap();
    let hash = nucleus::fact::sha256_hex(&avatar);
    store::sqlx::query(
        "INSERT INTO social_public_asset (hash, bytes, width, height, touched_at) VALUES (?, ?, 128, 96, 0)",
    )
    .bind(&hash)
    .bind(&avatar)
    .execute(&host.engine.store.pool)
    .await
    .unwrap();
    store::records::set_extension_raw(
        &host.engine.store.pool,
        &gabriel,
        nucleus::social::PROFILE_NAMESPACE,
        &json!({"published": {"state": "active", "fields": {"name": "Gabriel", "avatar": hash}}}),
    )
    .await
    .unwrap();
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![always(&design), always(&research)],
    })
    .await
    .unwrap();
    let mut session = local(&host);
    session.handle(send(&thread, "Hello")).await;
    host.engine
        .act(
            Action::CreateMessage {
                content: Vec::new(),
                thread: thread.clone(),
                body: "Hi from Gabriel".into(),
                author: Some(gabriel.clone()),
                state: MessageState::Finished,
                parent: None,
                references: Vec::new(),
            },
            None,
        )
        .await
        .unwrap();
    settle(&host).await;
    let listed = host
        .handle(Request::ThreadList {
            query: ThreadQuery::default(),
        })
        .await
        .unwrap()
        .thread_list
        .unwrap();
    // The local person's own messages are known by this id.
    let me = listed.me.clone().unwrap();
    let mine = store::records::get_extension(
        &host.engine.store.pool,
        &rows(&host, &thread)
            .await
            .iter()
            .find(|message| message.body == "Hello")
            .unwrap()
            .uid,
        "lince.message",
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(mine["author"], me);
    assert_eq!(
        host.handle(Request::Inspect { record: design })
            .await
            .unwrap()
            .me,
        Some(me)
    );
    let face = row(&listed.rows, &thread)
        .participants
        .iter()
        .find(|someone| someone.id == gabriel)
        .unwrap()
        .clone();
    assert_eq!(face.kind, ParticipantKind::Person);
    let shown = PathBuf::from(face.picture.unwrap());
    assert!(shown.is_absolute());
    assert_eq!(std::fs::read(shown).unwrap(), avatar);
    // A Fiote without a chosen picture shows its initials.
    let research_face = row(&listed.rows, &thread)
        .participants
        .iter()
        .find(|someone| someone.id == research)
        .unwrap()
        .clone();
    assert_eq!(research_face.picture, None);
}
