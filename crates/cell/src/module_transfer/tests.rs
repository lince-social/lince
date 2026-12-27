use super::*;
use crate::Cell;
use engine::actions::Action;
use lince_journal::{
    DirStorage, Journal,
    scene::{
        Pid, SceneOp, Workspace,
        op::{Batch, NewWorkspace},
    },
};
use nucleus::{Cause, NewFact, RecordKind, execution::Execution};
use store::Store;

fn url(root: &Path) -> String {
    format!("sqlite://{}", root.join("lince.db").display())
}
async fn cell(root: &Path, seed: u8) -> Cell {
    let execution = Execution::new([seed; 32], 1_781_500_000_000).unwrap();
    let store = Store::open(&url(root)).await.unwrap();
    Cell::isolated(store, &execution, [seed; 32]).await.unwrap()
}
fn request(to: &Path, unit: &str) -> Request {
    Request {
        destination: to.to_owned(),
        proposal: Proposal {
            replacement: "host".into(),
            sockets: vec![Requirement {
                placement: "host".into(),
                identity: unit.into(),
                port: "rack-1".into(),
                capabilities: ["host".into()].into(),
                permitted: Default::default(),
                drivers: ["gpu".into()].into(),
                minimum_kbps: 1000,
            }],
        },
    }
}
async fn no_writer(root: &Path) {
    assert!(!writer::inspect(root).unwrap().may_write());
    assert!(Store::open(&url(root)).await.is_err());
    assert!(DirStorage::open(&root.join("scene")).is_err());
}
async fn edit(cell: &Cell, uid: &str, delta: f64) {
    cell.runtime().engine.append_user(uid, delta).await.unwrap();
}
async fn saved(cell: &Cell, uid: &str) -> String {
    store::records::quantity(&cell.runtime().store.pool, uid)
        .await
        .unwrap()
        .unwrap()
        .to_string()
}
async fn starting_cell(root: &Path) -> (Cell, String, Ticket) {
    let original = cell(root, 12).await;
    let owner = &original.runtime().engine;
    let uid = owner
        .act(
            Action::CreateRecord {
                slug: Some("encoder".into()),
                kind: RecordKind::Plain,
                head: "Encoder".into(),
                body: String::new(),
                quantity: 0.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    edit(&original, &uid, 41.).await;
    let ticket = owner.module_writer().unwrap().unwrap();
    let (journal, _, mut senders) = Journal::open(&root.join("scene"), Default::default()).unwrap();
    senders[0].push(Batch::one(SceneOp::AddWorkspace(Box::new(NewWorkspace {
        workspace: Workspace::new(Pid(81), "Encoder", 0),
        settings: Vec::new(),
    }))));
    drop(senders);
    journal.close_for_exchange().unwrap();
    (original, uid, ticket)
}
#[tokio::test]
async fn module_transfer() {
    let desk = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let (a, b) = (desk.path(), base.path());
    let (original, uid, old_ticket) = starting_cell(a).await;
    let old = original.runtime().engine.clone();
    assert!(
        prepare(a, request(b, "base")).await.is_err(),
        "must drain the Store"
    );
    original.shutdown().await;
    let partial = {
        let pair =
            Exchange::begin(a, b, digest(&json(&request(b, "base").proposal).unwrap())).unwrap();
        let dir = save_dir(&pair).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("records.sqlite"), b"interrupted").unwrap();
        pair.movement().unwrap().transfer.id.clone()
    };
    no_writer(a).await;
    no_writer(b).await;
    assert!(retire(a, b, &partial).await.is_err());
    cancel(a, b, &partial).unwrap();
    no_writer(b).await;
    let resumed = cell(a, 12).await;
    assert_eq!(saved(&resumed, &uid).await, "41");
    edit(&resumed, &uid, 1.).await;
    resumed.shutdown().await;

    let id = prepare(a, request(b, "base")).await.unwrap();
    no_writer(a).await;
    no_writer(b).await;
    let before = writer::inspect(a).unwrap().outgoing.unwrap();
    assert_eq!(before.transfer.state, TransferState::SnapshotTaken);
    retire(a, b, &id).await.unwrap();
    no_writer(a).await;
    no_writer(b).await;
    let after = writer::inspect(a).unwrap().outgoing.unwrap();
    assert_eq!(after.transfer.state, TransferState::WriterRetired);
    assert_eq!(before.transfer.snapshot, after.transfer.snapshot);
    assert!(cancel(a, b, &id).is_err());
    let granted = accept_on_bench(a, b, &id, "base").await;
    assert_eq!(granted.generation.0, old_ticket.generation.0 + 1);
    no_writer(a).await;
    let replacement = cell(b, 13).await;
    assert_eq!(saved(&replacement, &uid).await, "42");
    let scene = lince_journal::recover(&DirStorage::open(&b.join("scene")).unwrap()).unwrap();
    assert!(scene.scene.workspaces.contains_key(&Pid(81)));
    assert!(old.append_user(&uid, 900.).await.is_err());
    let late = NewFact::quantity_f64(&uid, 900., Cause::user_edit());
    assert!(
        replacement
            .runtime()
            .engine
            .append_from_module(&old_ticket, late, nucleus::execution::now())
            .await
            .is_err()
    );
    assert_eq!(saved(&replacement, &uid).await, "42");
    replacement.shutdown().await;
    assert!(
        Exchange::resume(a, b, &id).is_err(),
        "the same handoff cannot be accepted twice"
    );
}

#[tokio::test]
async fn no_credentials_or_commands_and_an_altered_asset_prevents_retirement() {
    let desk = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let (a, b) = (desk.path(), base.path());
    let (original, _, _) = starting_cell(a).await;
    let pool = &original.runtime().store.pool;
    store::sqlx::query("INSERT INTO effect_queue(uid,kind,payload,created_at) VALUES('pending','device','{}','2026-01-01')").execute(pool).await.unwrap();
    fs::create_dir(a.join("keys")).unwrap();
    fs::write(a.join("keys/local"), b"scratch key").unwrap();
    fs::write(a.join("file-grants.kept"), b"private").unwrap();
    fs::create_dir_all(a.join("assets/fixture")).unwrap();
    fs::write(a.join("assets/fixture/source.glb"), b"static model bytes").unwrap();
    original.shutdown().await;
    let id = prepare(a, request(b, "base")).await.unwrap();
    let dir = b.join(CONTROL).join(&id);
    assert!(!dir.join("keys").exists() && !dir.join("file-grants.kept").exists());
    let db = Store::open_readonly(&dir.join("records.sqlite"))
        .await
        .unwrap();
    let count:i64=store::sqlx::query_scalar("SELECT (SELECT count(*) FROM effect_queue)+(SELECT count(*) FROM role_permission)+(SELECT count(*) FROM identity_key)").fetch_one(&db.pool).await.unwrap();
    assert_eq!(count, 0);
    db.shutdown().await;
    fs::write(dir.join("assets/fixture/source.glb"), b"edited model bytes").unwrap();
    assert!(retire(a, b, &id).await.is_err());
    no_writer(b).await;
    cancel(a, b, &id).unwrap();
    assert_eq!(
        fs::read(a.join("assets/fixture/source.glb")).unwrap(),
        b"static model bytes"
    );
    assert!(writer::inspect(a).unwrap().may_write());
}

fn restart_with(id: &str) -> restart::Restart {
    use engine::ailuros::modules::{Device, Inventory, Link};
    restart::Restart {
        boot: "bench-cold-boot".into(),
        at: 500,
        seen: Inventory {
            devices: vec![Device {
                identity: Some(id.into()),
                port: "rack-1".into(),
                link: Link::BuiltIn,
                capabilities: ["host".into()].into(),
                drivers: ["gpu".into()].into(),
                kbps: Some(1000),
                running: Default::default(),
            }],
            unavailable: vec![],
        },
    }
}
#[tokio::test]
async fn cold_restore_checks_the_actual_machine_and_remains_read_only() {
    let desk = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let (a, b) = (desk.path(), base.path());
    let (original, _, _) = starting_cell(a).await;
    original.shutdown().await;
    let id = prepare(a, request(b, "base")).await.unwrap();
    retire(a, b, &id).await.unwrap();
    assert!(restore(a, b, &id, false, None).await.is_err());
    let pair = Exchange::resume(a, b, &id).unwrap();
    let mut warm = restart_with("base");
    warm.boot = restart::boot().unwrap();
    assert!(restart::review(&pair, warm).await.is_err());
    let mismatch = restart::review(&pair, restart_with("other")).await.unwrap();
    assert!(!mismatch.matched);
    assert!(
        mismatch
            .discrepancies
            .iter()
            .any(|s| s.contains("Missing host"))
    );
    let identified = restart::review(&pair, restart_with("base")).await.unwrap();
    assert!(identified.matched);
    drop(pair);
    no_writer(a).await;
    no_writer(b).await;
    assert!(!b.join("lince.db").exists());
}

fn confirmation(review: &Review) -> Approval {
    Approval {
        review: review.token().unwrap(),
        authorize_writer: true,
        checks: vec![Calibration {
            identity: review.identity.clone(),
            quantity: "supply".into(),
            unit: "V".into(),
            expected: 5.,
            measured: 4.99,
            tolerance: 0.03,
        }],
    }
}
async fn accept_on_bench(a: &Path, b: &Path, id: &str, unit: &str) -> Ticket {
    let mut pair = Exchange::resume(a, b, id).unwrap();
    let review = restart::review(&pair, restart_with(unit)).await.unwrap();
    let approval = confirmation(&review);
    restart::approve(&mut pair, &approval, || Ok(restart_with(unit)))
        .await
        .unwrap()
}
#[tokio::test]
async fn activation_needs_a_current_inventory_calibration_and_owner_decision() {
    let desk = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let (a, b) = (desk.path(), base.path());
    let (original, _, _) = starting_cell(a).await;
    original.shutdown().await;
    let id = prepare(a, request(b, "base")).await.unwrap();
    retire(a, b, &id).await.unwrap();
    let mut pair = Exchange::resume(a, b, &id).unwrap();
    let review = restart::review(&pair, restart_with("base")).await.unwrap();
    let mut approval = confirmation(&review);
    approval.authorize_writer = false;
    assert!(
        restart::approve(&mut pair, &approval, || Ok(restart_with("base")))
            .await
            .is_err()
    );
    approval.authorize_writer = true;
    approval.checks[0].measured = 4.1;
    assert!(
        restart::approve(&mut pair, &approval, || Ok(restart_with("base")))
            .await
            .is_err()
    );
    let current = confirmation(&review);
    assert!(
        restart::approve(&mut pair, &current, || Ok(restart_with("changed")))
            .await
            .is_err()
    );
    assert!(
        restart::approve(&mut pair, &current, || {
            let mut later = restart_with("base");
            later.at += 901;
            Ok(later)
        })
        .await
        .is_err()
    );
    drop(pair);
    no_writer(a).await;
    no_writer(b).await;
    let next = accept_on_bench(a, b, &id, "base").await;
    assert_eq!(next.generation.0, 2);
    assert!(Exchange::resume(a, b, &id).is_err());
}

#[tokio::test]
async fn returning_without_acceptance_also_changes_generation() {
    let desk = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let (a, b) = (desk.path(), base.path());
    let (original, uid, ticket) = starting_cell(a).await;
    original.shutdown().await;
    let first = prepare(a, request(b, "other")).await.unwrap();
    cancel_disconnected(a, &first).unwrap();
    let id = prepare(a, request(b, "other")).await.unwrap();
    retire(a, b, &id).await.unwrap();
    assert!(cancel_disconnected(a, &id).is_err());
    let obsolete = {
        let pair = Exchange::resume(a, b, &id).unwrap();
        confirmation(&restart::review(&pair, restart_with("other")).await.unwrap())
    };
    plan_return(a, b, &id, request(a, "desk").proposal)
        .await
        .unwrap();
    {
        let mut pair = Exchange::resume(a, b, &id).unwrap();
        assert!(
            restart::approve(&mut pair, &obsolete, || Ok(restart_with("other")))
                .await
                .is_err()
        );
    }
    no_writer(a).await;
    no_writer(b).await;
    let new = accept_on_bench(a, b, &id, "desk").await;
    assert_eq!(new.endpoint, ticket.endpoint);
    assert_eq!(new.generation.0, ticket.generation.0 + 1);
    no_writer(b).await;
    let reopened = cell(a, 14).await;
    assert_eq!(saved(&reopened, &uid).await, "41");
    assert!(
        reopened
            .runtime()
            .engine
            .append_from_module(
                &ticket,
                NewFact::quantity_f64(&uid, 900., Cause::user_edit()),
                nucleus::execution::now()
            )
            .await
            .is_err()
    );
    reopened.shutdown().await;
}

async fn activity(pool: &store::sqlx::SqlitePool) -> (i64, i64) {
    store::sqlx::query_as(
        "SELECT (SELECT count(*) FROM karma_grant)+(SELECT count(*) FROM person_access)
      +(SELECT count(*) FROM local_capability)+(SELECT count(*) FROM signal_endpoint)
      +(SELECT count(*) FROM replica_grant)+(SELECT count(*) FROM signal_endpoint_token),
      (SELECT count(*) FROM karma_command_invocation)+(SELECT count(*) FROM effect_queue)",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}
#[tokio::test]
async fn module_transfer_returns_the_new_hosts_edit_without_inherited_control() {
    let desk = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let (a, b) = (desk.path(), base.path());
    let (original, uid, first) = starting_cell(a).await;
    original.shutdown().await;
    let id = prepare(a, request(b, "base")).await.unwrap();
    retire(a, b, &id).await.unwrap();
    {
        let pair = Exchange::resume(a, b, &id).unwrap();
        let mut duplicate = restart_with("base");
        let mut extra = duplicate.seen.devices[0].clone();
        extra.port = "rack-2".into();
        duplicate.seen.devices.push(extra);
        let conflict = restart::review(&pair, duplicate).await.unwrap();
        assert!(!conflict.matched && conflict.report().unwrap().contains("Duplicate identity"));
        let mut degraded = restart_with("base");
        degraded.seen.devices[0].drivers.clear();
        degraded.seen.devices[0].kbps = Some(100);
        let failed = restart::review(&pair, degraded).await.unwrap();
        let text = failed.report().unwrap();
        assert!(
            !failed.matched && text.contains("missing driver gpu") && text.contains("100 kbit/s")
        );
    }
    no_writer(a).await;
    no_writer(b).await;
    let second = accept_on_bench(a, b, &id, "base").await;
    assert_eq!(second.generation.0, 2);
    let db = Store::open_readonly(&b.join("lince.db")).await.unwrap();
    assert_eq!(activity(&db.pool).await, (0, 0));
    db.shutdown().await;
    let replacement = cell(b, 13).await;
    let engine = &replacement.runtime().engine;
    assert!(engine.authorized_modules().await.unwrap().is_empty());
    assert_eq!(activity(&engine.store.pool).await, (0, 0));
    edit(&replacement, &uid, 8.).await;
    assert_eq!(saved(&replacement, &uid).await, "49");
    replacement.shutdown().await;
    assert!(Exchange::resume(a, b, &id).is_err());
    assert!(prepare(a, request(b, "base")).await.is_err());
    plan_return(b, a, &id, request(a, "desk").proposal)
        .await
        .unwrap();
    let back = writer::inspect(b).unwrap().outgoing.unwrap().transfer.id;
    assert_ne!(id, back);
    no_writer(a).await;
    no_writer(b).await;
    retire(b, a, &back).await.unwrap();
    let last = accept_on_bench(b, a, &back, "desk").await;
    assert_eq!(last.generation.0, 3);
    assert_eq!(last.endpoint, first.endpoint);
    no_writer(b).await;
    let returned = cell(a, 14).await;
    assert_eq!(saved(&returned, &uid).await, "49");
    for stale in [first, second] {
        let change = NewFact::quantity_f64(&uid, 1., Cause::user_edit());
        assert!(
            returned
                .runtime()
                .engine
                .append_from_module(&stale, change, nucleus::execution::now())
                .await
                .is_err()
        );
    }
    assert_eq!(saved(&returned, &uid).await, "49");
    returned.shutdown().await;
}

#[tokio::test]
async fn a_model_snapshot_with_no_remaining_chunks_cannot_retire_the_writer() {
    use lince_journal::{model::ModelStore, scene::doc::Document};
    let desk = tempfile::tempdir().unwrap();
    let replacement = tempfile::tempdir().unwrap();
    let (a, b) = (desk.path(), replacement.path());
    let (original, uid, _) = starting_cell(a).await;
    let model = a.join("models/controller");
    drop(ModelStore::create_dir(&model, Document::new()).unwrap());
    original.shutdown().await;
    fs::rename(model.join("chunks"), a.join("parked-chunks")).unwrap();
    assert!(prepare(a, request(b, "base")).await.is_err());
    let partial = writer::inspect(a).unwrap().outgoing.unwrap().transfer;
    assert_eq!(partial.state, TransferState::Proposed);
    assert!(partial.snapshot.is_none());
    cancel(a, b, &partial.id).unwrap();
    fs::rename(a.join("parked-chunks"), model.join("chunks")).unwrap();
    let id = prepare(a, request(b, "base")).await.unwrap();
    retire(a, b, &id).await.unwrap();
    accept_on_bench(a, b, &id, "base").await;
    let restored = cell(b, 13).await;
    assert_eq!(saved(&restored, &uid).await, "41");
    let (_, opened) = ModelStore::open_dir(&b.join("models/controller")).unwrap();
    assert!(opened.notices.is_empty());
    restored.shutdown().await;
}

#[tokio::test]
async fn a_transfer_keeps_fact_positions_and_the_compacted_change_cursor() {
    use store::sqlx::{query, query_as};
    let desk = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let (a, b) = (desk.path(), base.path());
    let (cell, _, _) = starting_cell(a).await;
    let pool = &cell.runtime().store.pool;
    let latest = "SELECT rowid,uid FROM fact ORDER BY rowid DESC LIMIT 1";
    query("UPDATE fact SET rowid=rowid+1000 WHERE rowid=(SELECT max(rowid) FROM fact)")
        .execute(pool)
        .await
        .unwrap();
    query("DELETE FROM sqlite_sequence WHERE name='record_change'")
        .execute(pool)
        .await
        .unwrap();
    query("INSERT INTO sqlite_sequence(name,seq) VALUES('record_change', 250000)")
        .execute(pool)
        .await
        .unwrap();
    let last: (i64, String) = query_as(latest).fetch_one(pool).await.unwrap();
    assert!(last.0 > 1000);
    cell.shutdown().await;
    let id = prepare(a, request(b, "base")).await.unwrap();
    let copy = b.join(CONTROL).join(&id).join("records.sqlite");
    let saved = Store::open_readonly(&copy).await.unwrap();
    assert_eq!(
        query_as::<_, (i64, String)>(latest)
            .fetch_one(&saved.pool)
            .await
            .unwrap(),
        last
    );
    let (cursor,): (i64,) = query_as("SELECT seq FROM sqlite_sequence WHERE name='record_change'")
        .fetch_one(&saved.pool)
        .await
        .unwrap();
    assert_eq!(cursor, 250000);
    saved.shutdown().await;
    cancel(a, b, &id).unwrap();
}

#[tokio::test]
async fn module_transfer_seals_all_referenced_workspace_parts_and_excludes_local_recovery_and_grants()
 {
    use nucleus::canvas::declaration::{Definition, Project};
    let desk = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let (a, b) = (desk.path(), base.path());
    let (original, _, _) = starting_cell(a).await;
    original.shutdown().await;
    let mut definition =
        Definition::parse(include_str!("../../../nucleus/examples/Workspace.lingua")).unwrap();
    definition.uid = format!("r_{}", Pid(81).ulid());
    let project = Project::render(&definition, true).unwrap();
    let folder = a.join("workspaces");
    fs::create_dir_all(folder.join(".accepted")).unwrap();
    let manifest = format!("Workspace-{}.lingua", Pid(81).ulid());
    fs::write(folder.join("My desk.lingua"), &project.root).unwrap();
    fs::write(
        folder.join(format!(".accepted/{}.base", Pid(81).ulid())),
        project.archive("My desk.lingua").unwrap(),
    )
    .unwrap();
    for (name, part) in &project.parts {
        fs::write(folder.join(name), part).unwrap();
    }
    fs::write(folder.join(".accepted/original.base"), b"private").unwrap();
    fs::write(folder.join("Part-orphan.lingua"), b"orphan").unwrap();
    fs::write(folder.join("file-grants.kept"), b"permissions").unwrap();
    let id = prepare(a, request(b, "base")).await.unwrap();
    let staged = b.join(CONTROL).join(&id).join("workspaces");
    assert!(staged.join(&manifest).is_file());
    assert!(!staged.join("My desk.lingua").exists());
    assert!(!staged.join(".accepted").exists());
    assert_eq!(
        fs::read_dir(&staged).unwrap().count(),
        project.parts.len() + 1
    );
    let (name, part) = project.parts.first_key_value().unwrap();
    fs::write(staged.join(name), format!("{part}\n")).unwrap();
    assert!(retire(a, b, &id).await.is_err());
    fs::write(staged.join(name), part).unwrap();
    retire(a, b, &id).await.unwrap();
    accept_on_bench(a, b, &id, "base").await;
    let folder = b.join("workspaces");
    assert_eq!(
        fs::read_dir(&folder).unwrap().count(),
        project.parts.len() + 1
    );
    let restored = Project::read(fs::read_to_string(folder.join(manifest)).unwrap(), |name| {
        fs::read_to_string(folder.join(name)).map_err(|e| e.to_string())
    })
    .unwrap();
    assert_eq!(restored, (project, definition));
}
