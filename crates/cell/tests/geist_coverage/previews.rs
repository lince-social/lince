//! Preview only. A signed, private peer lets the move owner resolve the
//! intended recipient. Instinct's process-wide publication is opened by a
//! fresh child, so no existing handbook or user setting participates.
use super::*;
use management::Receipts;

pub(super) async fn record_move(receipts: &mut Receipts) {
    let (engine, _home) = host().await;
    signed_cell::authorize(&engine).await;
    let peer = signed_cell::engine().await;
    let target = engine.adopt_introduction(&peer.introduction().await.unwrap(), 1).await.unwrap();
    let pool = &engine.store.pool;
    let record = store::records::create(pool, store::records::NewRecord {
        slug: Some("move-fixture"), kind: nucleus::RecordKind::Plain,
        head: "Private sample", body: "Move preview", quantity: store::exact::zero(),
    }).await.unwrap().uid;
    let args = json!({"record":record,"target":target});
    let call = json!({"owner":"engine","version":1,"member":"preview-record-move","args":args});
    let query = json!({"do":"read","call":call});
    assert!(send(&engine, query.clone()).await.is_err());
    store::organs::set_trust(pool, &target, "known").await.unwrap();
    let roster = peer.roster_of(&target).await.unwrap().unwrap();
    engine.adopt_roster(&roster).await.unwrap();
    store::organs::set_sync_policy(pool, &target, true, true).await.unwrap();
    let action = Action::PreviewRecordMove { record, target: target.clone() };
    let proof = review::run_action(&engine, "preview-record-move", action, args).await.unwrap();
    store::organs::set_sync_policy(pool, &target, true, false).await.unwrap();
    store::organs::set_trust(pool, &target, "blocked").await.unwrap();
    assert!(send(&engine, query).await.is_err());
    receipts.insert("engine/preview-record-move".into(), proof);
}

pub(super) const INSTINCT_CHILD: &str = "--private-instinct-preview";

pub(super) async fn instinct(receipts: &mut Receipts) {
    let home = tempfile::tempdir().unwrap();
    let publication = home.path().join("Instinct.lingua");
    std::fs::write(&publication,
        "Private preview (@private-preview: 0, is #chapter, #instinct) {\nPrivate sample.\n}\n"
    ).unwrap();
    let child = tokio::process::Command::new(std::env::current_exe().unwrap())
        .kill_on_drop(true)
        .arg(INSTINCT_CHILD)
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("XDG_STATE_HOME", home.path())
        .env("XDG_DATA_HOME", home.path())
        .env("XDG_CACHE_HOME", home.path())
        .env("LINCE_CONTENT", &publication)
        .stderr(std::process::Stdio::inherit())
        .output().await.unwrap();
    assert!(child.status.success(), "isolated handbook preview: {}", child.status);
    let proof: Value = serde_json::from_slice(&child.stdout).unwrap();
    assert_eq!(proof["kind"], "paired native reading");
    receipts.insert("engine/preview-instinct".into(), proof);
}

pub(super) async fn instinct_child() {
    let (engine, _home) = host().await;
    let before = engine.preview_instinct(None).await.unwrap();
    assert_eq!(before.created, 1);
    assert!(before.conflicts.is_empty());
    let proof = review::run_action(&engine, "preview-instinct", Action::PreviewInstinct, json!({}))
        .await.unwrap();
    let after = engine.preview_instinct(None).await.unwrap();
    assert_eq!(before.fingerprint, after.fingerprint);
    assert_eq!(after.created, 1);
    println!("{proof}");
}
