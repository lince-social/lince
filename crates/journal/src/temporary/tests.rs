use super::*;
use crate::{
    Config, DirStorage, Journal, JournalCore, Options, Storage, recover,
    testkit::{MemStorage, Rng},
};
use lince_scene::{
    Area, Batch, Group, MaterialSpec, NewPlacement, NewWorkspace, Output, Placement, Workspace,
    WorkspaceValue, WorldPos, ZAt,
};
use std::time::Duration;

const PERSONAL: Pid = Pid(1000);
const SCRATCH: Pid = Pid(2000);
const OTHER: Pid = Pid(3000);
const ITEM: Pid = Pid(2001);
const RECEIPT: &str = "canvas.receipt.volatile-receipt";
const PENDING: &str = "workspace.pending-crossing.100-123";
const SECRET: &str = "volatile-layout-title";

fn workspace(pid: Pid) -> SceneOp {
    let temporary = pid != PERSONAL;
    SceneOp::AddWorkspace(Box::new(NewWorkspace {
        workspace: Workspace::new(pid, if temporary { SECRET } else { "Personal" }, 0),
        settings: if temporary {
            vec![(KEY.into(), Value::Bool(true))]
        } else {
            vec![]
        },
    }))
}

fn set(pid: Pid, key: &str, value: Option<Value>) -> SceneOp {
    SceneOp::Setting {
        pid,
        key: key.into(),
        value,
    }
}

fn note(pid: Pid, key: &str) -> SceneOp {
    set(pid, key, Some(Value::Text(SECRET.into())))
}

fn layout() -> Vec<SceneOp> {
    let group = Pid(2002);
    let mut p = Placement::new(ITEM, SCRATCH, Content::Area, WorldPos::ORIGIN, [150., 200.]);
    p.group = Some(group);
    vec![
        workspace(SCRATCH),
        SceneOp::AddGroup {
            group: Box::new(Group {
                pid: group,
                parent: None,
                name: Some(SECRET.into()),
                orientation: None,
            }),
            settings: vec![("private".into(), Value::Text(SECRET.into()))],
        },
        SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            at: ZAt::Top,
            area: Some(Area::new(ITEM)),
            settings: vec![("private".into(), Value::Text(SECRET.into()))],
        })),
        SceneOp::SetMaterial(Box::new(MaterialSpec::new(Pid(2003), SCRATCH))),
        note(Pid::NIL, RECEIPT),
        note(Pid::NIL, PENDING),
    ]
}

fn push<S: Storage>(core: &mut JournalCore<S>, group: u64, ops: Vec<SceneOp>) -> usize {
    let n = ops.len();
    let (written, result) = core.push(1, 1, &Batch { group, ops });
    result.unwrap();
    assert!(written.rejected.is_empty(), "{:?}", written.rejected);
    assert_eq!(written.written, n);
    written.persisted
}

fn core() -> JournalCore<MemStorage> {
    JournalCore::open(MemStorage::new(Default::default()), Config::default(), 0)
        .unwrap()
        .0
}

fn assert_clean(bytes: &[u8]) {
    for s in [KEY, RECEIPT, PENDING, SECRET] {
        assert!(
            !bytes.windows(s.len()).any(|w| w == s.as_bytes()),
            "{s} reached durable bytes"
        );
    }
}

#[test]
fn transient_receipts_undo_and_output_history_never_reach_recovery() {
    let mut journal = core();
    assert_eq!(push(&mut journal, 1, vec![workspace(PERSONAL)]), 1);
    let durable = journal.next_seq();
    assert_eq!(push(&mut journal, 2, layout()), 0);
    assert!(is(journal.scene(), SCRATCH));
    assert!(
        journal
            .scene()
            .settings
            .contains_key(&(Pid::NIL, RECEIPT.into()))
    );
    assert_eq!(push(&mut journal, 3, vec![note(ITEM, "draft")]), 0);
    assert!(journal.undo(2, 2, false).0.is_some());
    assert!(
        !journal
            .scene()
            .settings
            .contains_key(&(ITEM, "draft".into()))
    );
    assert!(journal.undo(2, 2, true).0.is_some());
    assert!(
        journal
            .scene()
            .settings
            .contains_key(&(ITEM, "draft".into()))
    );
    assert_eq!(journal.next_seq(), durable);
    assert!(journal.version() > durable);
    assert_eq!(push(&mut journal, 0, vec![set(Pid::NIL, PENDING, None)]), 0);
    assert_eq!(
        push(
            &mut journal,
            0,
            vec![SceneOp::SetOutput {
                key: "display".into(),
                output: Some(Box::new(Output {
                    workspace: Some(PERSONAL),
                    history: vec![SCRATCH]
                })),
            }]
        ),
        1
    );
    let scene = journal.persistent_scene();
    assert_eq!(scene.workspaces.len(), 1);
    assert!(scene.settings.is_empty());
    assert!(scene.outputs["display"].history.is_empty());
    assert!(
        scene.placements.is_empty()
            && scene.areas.is_empty()
            && scene.groups.is_empty()
            && scene.materials.is_empty()
    );
    scene.check().unwrap();
    journal.sync_now(&|| 3).unwrap();
    let disk = journal.storage().snapshot_of_disk();
    let recovered = recover(&MemStorage::new(disk.process_crash())).unwrap();
    assert_eq!(recovered.scene, scene);
    assert!(recovered.notices.is_empty());
    for seq in journal.storage().list().unwrap().segments {
        assert_clean(&journal.storage().read_segment(seq).unwrap());
    }
    let snapshot = journal.start_snapshot(4, 4).unwrap().1.unwrap();
    assert_eq!(snapshot.scene, scene);
    assert_clean(&snapshot.encode());
}

#[test]
fn keep_is_a_durable_copy_of_only_the_chosen_layout_without_transient_history() {
    let mut journal = core();
    push(&mut journal, 1, vec![workspace(PERSONAL)]);
    push(&mut journal, 2, layout());
    push(&mut journal, 3, vec![workspace(OTHER)]);
    assert!(journal.keep_temporary(SCRATCH, 2, 2).is_err());
    assert!(is(journal.scene(), SCRATCH));
    journal.sync_now(&|| 3).unwrap();
    journal.keep_temporary(SCRATCH, 4, 4).unwrap();
    assert!(!is(journal.scene(), SCRATCH));
    assert!(is(journal.scene(), OTHER));
    let expected = journal.persistent_scene();
    assert!(expected.placements.contains_key(&ITEM));
    assert!(!expected.workspaces.contains_key(&OTHER));
    assert!(expected.settings_of(Pid::NIL).next().is_none());
    let disk = journal.storage().snapshot_of_disk();
    for seed in 1..=20 {
        let recovered = recover(&MemStorage::new(disk.crash(&mut Rng::new(seed)))).unwrap();
        assert!(recovered.notices.is_empty(), "{:?}", recovered.notices);
        assert_eq!(recovered.scene, expected);
    }
    assert_eq!(push(&mut journal, 4, vec![note(ITEM, "after")]), 1);
    assert_eq!(push(&mut journal, 5, vec![note(OTHER, "after")]), 0);
    journal.sync_now(&|| 5).unwrap();
    let recovered = recover(journal.storage()).unwrap();
    assert!(recovered.notices.is_empty());
    assert_eq!(recovered.scene, journal.persistent_scene());
}

#[test]
fn a_failed_keep_keeps_the_live_layout_and_does_not_publish_it_to_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let storage = DirStorage::open(dir.path()).unwrap();
    let (mut journal, _) = JournalCore::open(storage, Config::default(), 0).unwrap();
    push(&mut journal, 1, layout());
    let seq = journal.next_seq();
    std::fs::create_dir(dir.path().join(format!("snapshot-{seq:020}.tmp"))).unwrap();
    assert!(journal.keep_temporary(SCRATCH, 2, 2).is_err());
    assert!(is(journal.scene(), SCRATCH));
    assert_eq!(journal.next_seq(), seq);
    assert_eq!(journal.persistent_scene(), Scene::new());
    assert_eq!(recover(journal.storage()).unwrap().scene, Scene::new());
}

#[test]
fn discarding_forgets_undo_and_late_watcher_writes_cannot_recreate_the_layout() {
    let mut journal = core();
    push(&mut journal, 1, vec![workspace(PERSONAL)]);
    push(&mut journal, 2, layout());
    push(&mut journal, 3, vec![note(ITEM, "draft")]);
    push(
        &mut journal,
        4,
        vec![set(SCRATCH, "workspace.trashed", Some(Value::Int(0)))],
    );
    assert_eq!(journal.scene(), &journal.persistent_scene());
    assert_eq!(journal.scene().workspaces.len(), 1);
    assert!(
        !journal
            .push(2, 2, &Batch::one(note(ITEM, "late")))
            .0
            .rejected
            .is_empty()
    );
    assert_eq!(journal.undo(3, 3, false).0.unwrap().group, 1);
    assert_eq!(journal.scene(), &Scene::new());
    assert_eq!(journal.undo(4, 4, false).0, None);
}

#[test]
fn stale_requests_and_mixed_lifetimes_fail_before_recording_any_part() {
    let mut journal = core();
    push(&mut journal, 1, vec![workspace(PERSONAL)]);
    push(&mut journal, 2, layout());
    let initial = journal.scene().clone();
    for op in [
        set(SCRATCH, KEY, None),
        set(PERSONAL, KEY, Some(Value::Bool(true))),
        set(
            PERSONAL,
            "target",
            Some(Value::List(vec![Value::Pid(ITEM)].into())),
        ),
        SceneOp::Stack {
            pid: ITEM,
            workspace: PERSONAL,
            at: ZAt::Top,
        },
        note(ITEM, "private"),
    ] {
        let batch = Batch {
            group: 3,
            ops: vec![
                SceneOp::SetWorkspace {
                    pid: PERSONAL,
                    value: WorkspaceValue::Name("Changed".into()),
                },
                op,
            ],
        };
        let pushed = journal.push(3, 3, &batch).0;
        assert!(!pushed.rejected.is_empty());
        assert_eq!(journal.scene(), &initial);
    }
}

#[test]
fn a_live_version_changes_on_temporary_edits_without_dirtying_project_files() {
    let (journal, _, mut lanes) =
        Journal::open_with(MemStorage::new(Default::default()), Options::default()).unwrap();
    let lane = &mut lanes[0];
    let wait = Duration::from_secs(5);
    let (before, _) = lane.read_version().recv_timeout(wait).unwrap();
    assert!(
        !lane
            .commit_status(
                before,
                Box::new(|| true),
                Batch {
                    group: 1,
                    ops: layout()
                }
            )
            .recv_timeout(wait)
            .unwrap()
            .unwrap()
    );
    assert!(
        lane.commit(before, Box::new(|| true), Batch::one(workspace(PERSONAL)))
            .recv_timeout(wait)
            .unwrap()
            .is_err()
    );
    let (current, live) = lane.read_version().recv_timeout(wait).unwrap();
    let (confirmed, persistent) = lane.read_persistent_version().recv_timeout(wait).unwrap();
    assert!(current > before && current == confirmed);
    assert!(live.placements.contains_key(&ITEM));
    assert_eq!(persistent, Scene::new());
    assert!(!lane.checkpoint_due(before, true));
    assert_eq!(lane.workspace_sequence(), 0);
    lane.flush_blocking(wait).unwrap();
    lane.keep_temporary(SCRATCH)
        .recv_timeout(wait)
        .unwrap()
        .unwrap();
    assert!(lane.checkpoint_due(confirmed, false));
    assert!(lane.workspace_changed_since(SCRATCH, confirmed));
    assert!(
        lane.read_persistent_version()
            .recv_timeout(wait)
            .unwrap()
            .1
            .placements
            .contains_key(&ITEM)
    );
    journal.close();
}

#[test]
fn reveal_triggers_tiling_and_new_groups_cannot_retain_volatile_references() {
    let mut journal = core();
    let stable = Pid(1001);
    let item = Placement::new(
        stable,
        PERSONAL,
        Content::Empty,
        WorldPos::ORIGIN,
        [100., 120.],
    );
    push(
        &mut journal,
        1,
        vec![
            workspace(PERSONAL),
            SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: item.clone(),
                at: ZAt::Top,
                area: None,
                settings: vec![],
            })),
        ],
    );
    push(&mut journal, 2, layout());
    let initial = journal.scene().clone();
    let mut new = item;
    new.pid = Pid(1002);
    new.visibility = Visibility::Reveal {
        trigger: ITEM,
        hide_ms: 500,
    };
    let bad = SceneOp::SetPlacement {
        pid: stable,
        value: PlacementValue::Visibility(new.visibility),
    };
    for op in [
        bad,
        SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: new,
            at: ZAt::Top,
            area: None,
            settings: vec![],
        })),
        SceneOp::SetWorkspace {
            pid: PERSONAL,
            value: WorkspaceValue::Arrangement(Box::new(Arrangement {
                focus: Some(ITEM),
                ..Default::default()
            })),
        },
        SceneOp::AddGroup {
            group: Box::new(Group {
                pid: Pid(1003),
                parent: None,
                orientation: None,
                name: Some("Visible group".into()),
            }),
            settings: vec![("target".into(), Value::Pid(ITEM))],
        },
    ] {
        let (pushed, result) = journal.push(2, 2, &Batch::one(op));
        result.unwrap();
        assert!(!pushed.rejected.is_empty());
        assert_eq!(pushed.persisted, 0);
        assert_eq!(&initial, journal.scene());
    }
    journal.sync_now(&|| 3).unwrap();
    assert_eq!(
        recover(journal.storage()).unwrap().scene,
        journal.persistent_scene()
    );
}

#[test]
fn shutdown_flushes_persistent_changes_and_excludes_scratch_data_from_every_recovery_file() {
    let dir = tempfile::tempdir().unwrap();
    let storage = DirStorage::open(dir.path()).unwrap();
    let (journal, _, mut lanes) = Journal::open_with(storage, Options::default()).unwrap();
    let lane = &mut lanes[0];
    lane.push(Batch::one(workspace(PERSONAL)));
    lane.push(Batch {
        group: 2,
        ops: layout(),
    });
    lane.push(Batch::one(note(ITEM, "last-draft")));
    lane.push(Batch::one(SceneOp::SetWorkspace {
        pid: PERSONAL,
        value: WorkspaceValue::Name("Saved on close".into()),
    }));
    lane.request_snapshot();
    assert!(lane.pump());
    journal.close_for_exchange().unwrap();
    let storage = DirStorage::open(dir.path()).unwrap();
    let recovered = recover(&storage).unwrap();
    assert!(recovered.notices.is_empty(), "{:?}", recovered.notices);
    assert_eq!(recovered.scene.workspaces.len(), 1);
    assert_eq!(
        &*recovered.scene.workspaces[&PERSONAL].name,
        "Saved on close"
    );
    assert!(recovered.scene.placements.is_empty());
    assert!(recovered.scene.settings.is_empty());
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            assert_clean(&std::fs::read(path).unwrap());
        }
    }
}

#[test]
fn temporary_edits_cannot_shadow_global_preferences_or_durable_receipts() {
    let mut journal = core();
    push(&mut journal, 1, vec![workspace(PERSONAL)]);
    let key = "canvas.receipt.permanent";
    push(
        &mut journal,
        0,
        vec![set(Pid::NIL, key, Some(Value::Int(8)))],
    );
    push(&mut journal, 2, layout());
    let original = journal.scene().clone();
    for global in [
        note(Pid::NIL, "user.setting"),
        note(Pid::NIL, key),
        SceneOp::SetOutput {
            key: "display".into(),
            output: Some(Box::new(Output {
                workspace: Some(PERSONAL),
                history: vec![],
            })),
        },
    ] {
        let batch = Batch {
            group: 3,
            ops: vec![note(ITEM, "draft"), global],
        };
        let pushed = journal.push(3, 3, &batch).0;
        assert!(!pushed.rejected.is_empty());
        assert_eq!(journal.scene(), &original);
    }
    assert_eq!(
        journal.persistent_scene().settings[&(Pid::NIL, key.into())],
        Value::Int(8)
    );
}
