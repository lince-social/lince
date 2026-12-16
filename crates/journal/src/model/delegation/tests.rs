//! The 02.P03 / 02.W03 cases with a scripted Actor: no test contacts a model provider.

use super::*;
use design::{Boundary, Change, Permission};
use lince_scene::doc::{BracketAssembly, Decimal, Field, bracket_assembly};

fn x(store: &ModelStore, slot: SlotId) -> f64 {
    store.document().placements[&slot].pose.metres()[0]
}

/// `slot`'s coordinates in `store`, `mm` further along X.
fn along(store: &ModelStore, slot: SlotId, mm: i128) -> [Coordinate; 3] {
    let mut metres = store.document().placements[&slot].pose.coordinates();
    metres[0] = match metres[0].typed.and_then(|d| d.rescale(3)) {
        Some(d) => Coordinate::typed(Decimal {
            mantissa: d.mantissa + mm,
            scale: 3,
        }),
        None => Coordinate::binary(metres[0].metres + mm as f64 / 1_000.0),
    };
    metres
}

fn moving(store: &ModelStore, target: SlotId, mm: i128) -> Operation {
    Operation::Move {
        target,
        to: along(store, target, mm),
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    store: ModelStore,
    desk: Desk,
    ids: BracketAssembly,
    delegation: Text,
}

/// The bracket assembly on a new store, and a delegation of its first placement to Fiote.
fn fixture(budget: u32) -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("store");
    let (example, ids) = bracket_assembly();
    let store = ModelStore::create_dir(&path, example).expect("store");
    let mut desk = Desk::default();
    let d = desk
        .delegate(&store, "Local operator", "Fiote", vec![ids.first], budget)
        .expect("delegated");
    Fixture {
        _dir: dir,
        path,
        store,
        desk,
        ids,
        delegation: d.id,
    }
}

/// 02.P03, the allowed case, and the card's check: Fiote inspects, creates and moves an allowed
/// occurrence; the returned ids and receipts carry the executing Actor and the delegator; the
/// operator then undoes, edits and saves natively, and after a reopen the receipts, the
/// identities and undo are still there.
#[test]
fn fiote_creates_and_moves_an_allowed_occurrence_and_the_operator_continues_natively() {
    let mut f = fixture(3);
    let d = f
        .desk
        .delegation(&f.delegation)
        .expect("delegation")
        .clone();
    assert_eq!(&*d.delegator, "Local operator");
    assert_eq!(&*d.agent, "Fiote");
    assert_eq!(d.source, f.store.revision());

    let seen = f
        .desk
        .inspect(&f.store, Some(&f.delegation))
        .expect("inspect");
    assert_eq!(seen.targets.len(), 1, "only its scope is readable");
    assert_eq!(seen.targets[0].slot, f.ids.first);
    assert_eq!(&*seen.targets[0].name, "Bracket assembly");
    let native = f.desk.inspect(&f.store, None).expect("inspect");
    assert_eq!(native.targets.len(), 2);
    for a in &seen.available {
        assert!(
            native.available.contains(a),
            "the Actor sees the native operations, limited to its scope"
        );
    }

    let source = f.ids.first;
    let at = along(&f.store, source, 250);
    let mut fiote = Scripted(move |ask: &Ask| -> Result<Operation, Text> {
        assert!(ask.offer.targets.iter().any(|t| t.slot == source));
        Ok(Operation::PlaceCopy { source, at })
    });
    let made = f
        .desk
        .delegate_with(
            &mut f.store,
            &f.delegation,
            Some(&mut fiote as &mut dyn Actor),
        )
        .expect("Fiote's copy is accepted");
    let copy = made.done.created[0];
    assert_eq!(
        made.done.receipt.actor,
        Some(d.actor),
        "the executing Actor"
    );
    assert_eq!(made.done.delegation.as_ref(), Some(&f.delegation));
    assert_eq!(
        f.desk.by_actor(d.actor).map(|d| &*d.delegator),
        Some("Local operator"),
        "and its delegator"
    );
    assert_eq!(
        f.store.receipt(&made.done.receipt.request),
        Some(&made.done.receipt)
    );
    assert_eq!(x(&f.store, copy), 0.25);

    // The Actor moves its copy: it reads the copy's id from its own receipt in the offer.
    let ask = f.desk.ask(&f.store, &f.delegation).expect("asked");
    let mine = ask.offer.receipts.last().expect("its receipt").created[0];
    assert_eq!(mine, copy);
    assert!(
        ask.offer.targets.iter().any(|t| t.slot == mine),
        "its copy joined the scope"
    );
    let op = moving(&f.store, mine, 100);
    let moved = f
        .desk
        .answer(&mut f.store, &ask.request, &op)
        .expect("Fiote's move is accepted");
    assert_eq!(moved.changed, vec![copy]);
    assert!((x(&f.store, copy) - 0.35).abs() < 1e-12);

    // Native continuation: the operator undoes Fiote's move, edits the copy and saves.
    let offer = f.desk.inspect(&f.store, None).expect("inspect");
    let undo = Operation::Undo {
        request: moved.receipt.request.clone(),
    };
    assert!(offer.available.contains(&Available::of(&undo)));
    let undone = f
        .desk
        .native(&mut f.store, &undo)
        .expect("native undo of Fiote's move");
    assert_eq!(undone.receipt.actor, None, "the local operator");
    assert_eq!(x(&f.store, copy), 0.25);
    let op = moving(&f.store, copy, 50);
    let edit = f
        .desk
        .native(&mut f.store, &op)
        .expect("native edit of Fiote's copy");
    let desk_file = f.path.join("delegations");
    f.desk.save(&desk_file).expect("saved");
    f.store.snapshot().expect("snapshot");
    let revision = f.store.revision();
    let receipts: Vec<Receipt> = f.desk.history().iter().map(|d| d.receipt.clone()).collect();
    drop(f.store);

    let (mut store, _) = ModelStore::open_dir(&f.path).expect("reopened");
    let mut desk = Desk::open(&desk_file).expect("delegations read back");
    assert_eq!(store.revision(), revision);
    for r in &receipts {
        assert_eq!(
            store.receipt(&r.request),
            Some(r),
            "receipts survive the reopen"
        );
    }
    assert_eq!(
        desk.by_actor(d.actor).map(|d| (&*d.agent, &*d.delegator)),
        Some(("Fiote", "Local operator"))
    );
    assert_eq!(desk.delegation(&f.delegation).map(|d| d.used), Some(2));
    desk.native(
        &mut store,
        &Operation::Undo {
            request: edit.receipt.request.clone(),
        },
    )
    .expect("native undo continues after the reopen");
    assert_eq!(x(&store, copy), 0.25);
}

/// 02.P03: a captured target outside the scope, given by the Actor or moved out of the scope's
/// frame after the request was captured, is refused and changes nothing.
#[test]
fn a_target_outside_the_scope_is_refused() {
    let mut f = fixture(3);
    let before = f.store.revision();
    let second = f.ids.second;
    let outside = moving(&f.store, second, 100);
    let mut fiote = Scripted(move |_: &Ask| -> Result<Operation, Text> { Ok(outside.clone()) });
    let refused = f
        .desk
        .delegate_with(
            &mut f.store,
            &f.delegation,
            Some(&mut fiote as &mut dyn Actor),
        )
        .expect_err("outside the scope");
    assert!(matches!(refused, Refused::OutOfScope(s) if s == second));
    assert_eq!(f.store.revision(), before);

    // The second placement posed in the first's frame is in scope through its parent.
    let early = f
        .desk
        .ask(&f.store, &f.delegation)
        .expect("before the reparent");
    f.store
        .accept(&Edit {
            request: Text::from("parent-in"),
            actor: None,
            ops: vec![DocOp::Reparent {
                slot: second,
                from: None,
                to: Some(f.ids.first),
            }],
        })
        .expect("reparented");
    let newly_visible = moving(&f.store, second, 100);
    assert!(
        matches!(
            f.desk.answer(&mut f.store, &early.request, &newly_visible),
            Err(Refused::Unavailable)
        ),
        "the original offer did not include the second placement"
    );
    let ask = f.desk.ask(&f.store, &f.delegation).expect("asked");
    assert!(ask.offer.targets.iter().any(|t| t.slot == second));
    // Captured in scope, then moved out of the scope's frame before the answer.
    f.store
        .accept(&Edit {
            request: Text::from("parent-out"),
            actor: None,
            ops: vec![DocOp::Reparent {
                slot: second,
                from: Some(f.ids.first),
                to: None,
            }],
        })
        .expect("reparented back");
    let before = f.store.revision();
    let op = moving(&f.store, second, 100);
    let refused = f
        .desk
        .answer(&mut f.store, &ask.request, &op)
        .expect_err("the scope is checked again on acceptance");
    assert!(matches!(refused, Refused::OutOfScope(_)));
    assert_eq!(f.store.revision(), before);
    assert_eq!(f.desk.delegation(&f.delegation).map(|d| d.used), Some(0));
}

/// 02.P03: a superseded request, a cancelled one, an absent or failing provider and a revoked
/// delegation's late answer change nothing, and the native controls keep working.
#[test]
fn revoked_superseded_cancelled_and_absent_change_nothing_and_native_editing_continues() {
    let mut f = fixture(3);
    let copy = Operation::PlaceCopy {
        source: f.ids.first,
        at: along(&f.store, f.ids.first, 250),
    };

    // Superseded: a newer request replaces the waiting one.
    let first = f.desk.ask(&f.store, &f.delegation).expect("asked");
    let second = f.desk.ask(&f.store, &f.delegation).expect("asked again");
    assert_eq!(f.desk.pending().len(), 1);
    let before = f.store.revision();
    assert!(matches!(
        f.desk.answer(&mut f.store, &first.request, &copy),
        Err(Refused::Superseded)
    ));
    assert_eq!(f.store.revision(), before);

    // Cancelled: the second request's late answer.
    f.desk.cancel(&second.request).expect("cancelled");
    assert!(matches!(
        f.desk.answer(&mut f.store, &second.request, &copy),
        Err(Refused::Cancelled)
    ));
    assert_eq!(f.store.revision(), before);

    // Absent provider: nothing is asked, nothing waits, native editing is complete.
    assert!(matches!(
        f.desk.delegate_with(&mut f.store, &f.delegation, None),
        Err(Refused::NoProvider)
    ));
    assert!(f.desk.pending().is_empty());
    let op = moving(&f.store, f.ids.second, 100);
    f.desk
        .native(&mut f.store, &op)
        .expect("native move without a provider");

    // A provider that fails: its request is cancelled, nothing applies.
    let mut failing =
        Scripted(|_: &Ask| -> Result<Operation, Text> { Err(Text::from("the network is down")) });
    let before = f.store.revision();
    assert!(matches!(
        f.desk.delegate_with(
            &mut f.store,
            &f.delegation,
            Some(&mut failing as &mut dyn Actor)
        ),
        Err(Refused::Provider(_))
    ));
    assert!(f.desk.pending().is_empty());
    assert_eq!(f.store.revision(), before);

    // Revoked while the provider waits: the operator keeps editing, the late answer is refused.
    let waiting = f.desk.ask(&f.store, &f.delegation).expect("asked");
    let op = moving(&f.store, f.ids.second, 100);
    f.desk
        .native(&mut f.store, &op)
        .expect("native move while the provider waits");
    f.desk.revoke(&f.delegation).expect("revoked");
    let before = f.store.revision();
    assert!(matches!(
        f.desk.answer(&mut f.store, &waiting.request, &copy),
        Err(Refused::Revoked)
    ));
    assert!(matches!(
        f.desk.ask(&f.store, &f.delegation),
        Err(Refused::Revoked)
    ));
    assert!(matches!(
        f.desk.inspect(&f.store, Some(&f.delegation)),
        Err(Refused::Revoked)
    ));
    assert_eq!(f.store.revision(), before);
    assert!(
        f.desk.history().iter().all(|d| d.delegation.is_none()),
        "no delegated edit applied"
    );
    assert!((x(&f.store, f.ids.second) - 0.7).abs() < 1e-12);
}

/// A delayed answer that read a pose the operator moved since is a conflict and changes nothing;
/// one that read nothing that changed lands though a native edit landed meanwhile. A retry
/// returns its receipt; a spent budget refuses further requests.
#[test]
fn a_delayed_answer_lands_only_when_what_it_read_is_unchanged() {
    let mut f = fixture(1);
    let ask = f.desk.ask(&f.store, &f.delegation).expect("asked");
    let late = moving(&f.store, f.ids.first, 100);
    let first = moving(&f.store, f.ids.first, 30);
    f.desk
        .native(&mut f.store, &first)
        .expect("the operator moves it first");
    let before = f.store.revision();
    let refused = f
        .desk
        .answer(&mut f.store, &ask.request, &late)
        .expect_err("stale");
    let pose = Field::Pose(f.ids.first);
    assert!(matches!(
        &refused,
        Refused::Store(Refusal::Conflict { changed })
            if changed.iter().any(|c| c.field == pose)
    ));
    assert_eq!(f.store.revision(), before);

    let ask = f.desk.ask(&f.store, &f.delegation).expect("asked");
    let apart = moving(&f.store, f.ids.second, 30);
    f.desk
        .native(&mut f.store, &apart)
        .expect("an edit that does not touch it");
    let unrelated = f.store.document().placements[&f.ids.second].clone();
    let op = moving(&f.store, f.ids.first, 100);
    let done = f
        .desk
        .answer(&mut f.store, &ask.request, &op)
        .expect("lands");
    assert_eq!(f.store.document().placements[&f.ids.second], unrelated);
    let accepted = f.store.document().clone();
    let revision = f.store.revision();
    let again = f
        .desk
        .answer(&mut f.store, &ask.request, &op)
        .expect("a retry returns the receipt");
    assert_eq!(again.receipt, done.receipt);
    assert_eq!(f.store.revision(), revision);
    assert_eq!(f.store.document(), &accepted);
    assert!(matches!(
        f.desk.ask(&f.store, &f.delegation),
        Err(Refused::Spent)
    ));
}

#[test]
fn deleting_a_delegated_occurrence_retires_its_delayed_move_without_spending_an_edit() {
    let mut f = fixture(3);
    let create = Operation::PlaceCopy {
        source: f.ids.first,
        at: along(&f.store, f.ids.first, 250),
    };
    let request = f.desk.ask(&f.store, &f.delegation).unwrap().request;
    let made = f.desk.answer(&mut f.store, &request, &create).unwrap();
    let target = made.created[0];
    let waiting = f.desk.ask(&f.store, &f.delegation).unwrap();
    let late = moving(&f.store, target, 100);
    assert!(waiting.offer.available.contains(&Available::of(&late)));

    // The operator removes the copy through the same journal, then edits
    // another placement while the old actor still holds its original offer.
    f.desk
        .native(&mut f.store, &Operation::Undo { request })
        .unwrap();
    assert!(!f.store.document().placements.contains_key(&target));
    let edit = moving(&f.store, f.ids.second, 30);
    f.desk.native(&mut f.store, &edit).unwrap();
    let kept = f.store.document().clone();
    let seen = f.store.seen();
    assert!(matches!(
        f.desk.answer(&mut f.store, &waiting.request, &late),
        Err(Refused::OutOfScope(slot)) if slot == target
    ));
    assert!(matches!(
        f.desk.answer(&mut f.store, &waiting.request, &late),
        Err(Refused::Expired)
    ));
    assert_eq!(f.store.seen(), seen);
    assert_eq!(f.store.document(), &kept);
    assert!(f.store.receipt(&waiting.request).is_none());
    assert_eq!(f.desk.delegation(&f.delegation).unwrap().used, 1);
    assert!(f.desk.pending().is_empty());
}

/// Native and delegated effects compared through the same validation boundary: the same move
/// from the same document gives the same document and revision, whoever asks.
#[test]
fn the_same_move_has_the_same_effect_native_or_delegated() {
    let (example, ids) = bracket_assembly();
    let dir = tempfile::tempdir().expect("temp dir");
    let mut native =
        ModelStore::create_dir(&dir.path().join("native"), example.clone()).expect("store");
    let mut agent = ModelStore::create_dir(&dir.path().join("agent"), example).expect("store");
    let op = moving(&native, ids.first, 120);
    let mut by_hand = Desk::default();
    let a = by_hand.native(&mut native, &op).expect("native");
    let mut desk = Desk::default();
    let d = desk
        .delegate(&agent, "Local operator", "Fiote", vec![ids.first], 1)
        .expect("delegated");
    let mut fiote = Scripted(move |_: &Ask| -> Result<Operation, Text> { Ok(op.clone()) });
    let b = desk
        .delegate_with(&mut agent, &d.id, Some(&mut fiote as &mut dyn Actor))
        .expect("delegated move");
    assert_eq!(a.ops, b.done.ops, "the same planned ops");
    assert_eq!(native.document(), agent.document());
    assert_eq!(native.revision(), agent.revision());
    assert_ne!(
        a.receipt.actor, b.done.receipt.actor,
        "only the actor differs"
    );
}

/// The desk file reads back whole and refuses a damaged one.
#[test]
fn the_desk_reads_back_and_refuses_damage() {
    let f = fixture(2);
    let bytes = f.desk.encode();
    assert_eq!(Desk::decode(&bytes).as_ref(), Ok(&f.desk));
    let mut bad = bytes.clone();
    let last = bad.len() - 5;
    bad[last] ^= 1;
    assert!(Desk::decode(&bad).is_err());
}

#[test]
fn changed_reply_cannot_claim_an_earlier_receipt() {
    let mut f = fixture(2);
    let ask = f.desk.ask(&f.store, &f.delegation).unwrap();
    let op = moving(&f.store, f.ids.first, 120);
    let done = f.desk.answer(&mut f.store, &ask.request, &op).unwrap();
    let different = moving(&f.store, f.ids.first, 1);
    assert!(matches!(
        f.desk.answer(&mut f.store, &ask.request, &different),
        Err(Refused::Invalid(_))
    ));
    assert_eq!(
        f.desk
            .answer(&mut f.store, &ask.request, &op)
            .unwrap()
            .receipt,
        done.receipt
    );
    assert_eq!(f.store.receipts().count(), 1);
}

const AT: Boundary = Boundary {
    branch: [7; 32],
    epoch: 1,
    step: 20,
    grant: 1,
};

fn bracket_move(f: &Fixture, request: &str, at: Boundary) -> design::Prepared {
    let first = f.ids.first;
    let from = f.store.document().placements[&first].pose;
    let mut coordinates = from.coordinates();
    assert_eq!(coordinates[0].metres, 0.0);
    coordinates[0] = Coordinate::typed(Decimal {
        mantissa: 120,
        scale: 3,
    });
    f.desk
        .offer_design(
            &f.store,
            Some(request),
            vec![first],
            vec![Permission::Placement],
            at,
        )
        .unwrap()
        .prepare(
            &f.store,
            &[Change::Move(first, Box::new(from.moved_to(coordinates)))],
            &[],
        )
        .unwrap()
}

#[test]
fn design_rechecks_step_and_revocation_after_preview() {
    let mut f = fixture(2);
    let before = f.store.document().clone();
    let ask = f.desk.ask(&f.store, &f.delegation).unwrap();
    let prepared = bracket_move(&f, &ask.request, AT);
    for late in [
        Boundary { step: 21, ..AT },
        Boundary { epoch: 2, ..AT },
        Boundary { grant: 2, ..AT },
        Boundary {
            branch: [8; 32],
            ..AT
        },
    ] {
        assert!(matches!(
            f.desk.keep_design(&mut f.store, &prepared, late),
            Err(Refused::Expired)
        ));
    }
    f.desk.revoke(&f.delegation).unwrap();
    assert!(matches!(
        f.desk.keep_design(&mut f.store, &prepared, AT),
        Err(Refused::Revoked)
    ));
    assert_eq!(f.store.document(), &before);
    assert_eq!(f.desk.delegation(&f.delegation).unwrap().used, 0);
    assert_eq!(f.store.receipts().count(), 0);
}

/// Geist 01/04/16. The ordinary native command and the explicitly authorized
/// redesign must agree down to the typed decimal and the order of the inverse.
#[test]
fn a_delegated_bracket_design_matches_the_native_move_and_replays_once() {
    let mut f = fixture(1);
    let initial = f.store.document().clone();
    let mut direct =
        ModelStore::create_dir(&f._dir.path().join("direct"), initial.clone()).unwrap();
    let first = f.ids.first;
    let second = f.ids.second;
    let mut to = initial.placements[&first].pose.coordinates();
    let exact = Decimal {
        mantissa: 120,
        scale: 3,
    };
    to[0] = Coordinate::typed(exact);
    let op = Operation::Move { target: first, to };
    let native = Desk::default().native(&mut direct, &op).unwrap();

    let changes = f.store.subscribe();
    let ask = f.desk.ask(&f.store, &f.delegation).unwrap();
    assert!(ask.offer.available.contains(&Available::of(&op)));
    let prepared = bracket_move(&f, &ask.request, AT);
    let elsewhere = Boundary {
        branch: [9; 32],
        ..AT
    };
    let another_trial = bracket_move(&f, &ask.request, elsewhere);
    assert_eq!(prepared.request(), &*ask.request);
    assert_eq!(prepared.operations(), native.ops.as_slice());
    assert_eq!(prepared.preview(), direct.document());
    assert_eq!(f.store.document(), &initial);
    assert!(changes.try_recv().is_err());

    let done = f.desk.keep_design(&mut f.store, &prepared, AT).unwrap();
    assert_eq!(native.receipt.actor, None);
    assert_eq!(done.receipt.actor, Some(ask.actor));
    assert_eq!(done.delegation.as_ref(), Some(&f.delegation));
    assert_eq!(done.changed, vec![first]);
    assert_eq!(done.ops, native.ops);
    assert_eq!(f.store.document(), direct.document());
    assert_eq!(f.store.revision(), direct.revision());
    let placed = &f.store.document().placements;
    assert_eq!(placed[&first].pose.typed[0], Some(exact));
    assert_eq!(placed[&first].pose.metres(), [0.12, 0.0, 0.0]);
    assert_eq!(placed[&second], initial.placements[&second]);
    assert_eq!(changes.try_recv().unwrap().writes, vec![Field::Pose(first)]);
    assert!(f.desk.pending().is_empty());
    assert!(matches!(
        f.desk.keep_design(&mut f.store, &another_trial, elsewhere),
        Err(Refused::Invalid(_))
    ));
    assert!(matches!(
        f.desk.answer(&mut f.store, &ask.request, &op),
        Err(Refused::Invalid(_))
    ));
    assert_eq!(
        f.desk.keep_design(&mut f.store, &prepared, AT).unwrap(),
        done
    );
    assert!(changes.try_recv().is_err());
    assert_eq!(f.store.seen(), done.receipt.seq);

    let desk_file = f.path.join("delegations");
    f.desk.save(&desk_file).unwrap();
    f.store.snapshot().unwrap();
    drop(f.store);
    let (mut reopened, _) = ModelStore::open_dir(&f.path).unwrap();
    let mut desk = Desk::open(&desk_file).unwrap();
    assert_eq!(
        desk.keep_design(&mut reopened, &prepared, AT).unwrap(),
        done
    );
    assert_eq!(desk.history(), std::slice::from_ref(&done));
    assert_eq!(desk.delegation(&f.delegation).unwrap().used, 1);
    assert_eq!(reopened.receipts().count(), 1);
    let undone = desk
        .native(
            &mut reopened,
            &Operation::Undo {
                request: ask.request,
            },
        )
        .unwrap();
    assert_eq!(undone.ops, doc::inverses(&native.ops));
    assert_eq!(reopened.document(), &initial);
}

#[test]
fn a_prepared_design_retains_its_base_and_earliest_explicit_reads() {
    use crate::model::Read;
    let mut f = fixture(1);
    let ask = f.desk.ask(&f.store, &f.delegation).unwrap();
    let prepared = bracket_move(&f, &ask.request, AT);
    let second = f.ids.second;
    let concurrent = moving(&f.store, second, 15);
    let other = f.desk.native(&mut f.store, &concurrent).unwrap();
    assert!(matches!(
        f.desk.keep_design(&mut f.store, &prepared, AT),
        Err(Refused::Store(Refusal::Stale { expected, current }))
            if expected == ask.offer.revision && current == other.receipt.revision
    ));
    // A new preview cannot make an older support observation fresh by declaring
    // a second read of the same field at the new log position.
    let first = f.ids.first;
    let native = f
        .desk
        .offer_design(&f.store, None, vec![first], vec![Permission::Placement], AT)
        .unwrap();
    let support = Field::Pose(second);
    let reads = [
        Read {
            field: support.clone(),
            seen: f.store.seen(),
        },
        Read {
            field: support.clone(),
            seen: ask.offer.seen,
        },
    ];
    let to = prepared.preview().placements[&first].pose;
    assert!(matches!(
        native.prepare(&f.store, &[Change::Move(first, Box::new(to))], &reads),
        Err(Refused::Store(Refusal::Conflict { changed }))
            if changed.len() == 1 && changed[0].field == support
                && changed[0].seen == ask.offer.seen && changed[0].by == other.receipt.seq
    ));
    assert_eq!(f.store.revision(), other.receipt.revision);
    assert_eq!(x(&f.store, first), 0.0);
    assert_eq!(f.desk.delegation(&f.delegation).unwrap().used, 0);
    assert_eq!(f.store.receipts().count(), 1);
}

#[test]
fn a_scoped_shoulder_drive_keeps_the_solved_pose_and_relation_as_one_edit() {
    use lince_scene::doc::relation;
    let (before, ids) = relation::arm_mechanism();
    let dir = tempfile::tempdir().unwrap();
    let mut store = ModelStore::create_dir(&dir.path().join("arm"), before.clone()).unwrap();
    let mut desk = Desk::default();
    let grant = desk
        .delegate(&store, "Owner", "Geist", vec![ids.arm], 1)
        .unwrap();
    let events = store.subscribe();
    let ask = desk.ask(&store, &grant.id).unwrap();
    let preview = |changes: &[Change]| {
        desk.offer_design(
            &store,
            Some(&ask.request),
            vec![ids.arm],
            vec![Permission::Coordinate],
            AT,
        )
        .unwrap()
        .prepare(&store, changes, &[])
    };
    let drive = |value| Change::Drive(ids.arm, "Shoulder".into(), value);
    let angle = relation::SHOULDER_LIMITS.upper;
    assert!(matches!(
        preview(&[Change::RemoveJoint(ids.arm, "Shoulder".into())]),
        Err(Refused::OutOfScope(s)) if s == ids.arm
    ));
    assert!(matches!(
        preview(&[Change::Move(ids.base, Box::new(Pose::IDENTITY))]),
        Err(Refused::OutOfScope(s)) if s == ids.base
    ));
    assert!(matches!(
        preview(&[drive(angle), drive(2.0)]),
        Err(Refused::Unavailable)
    ));
    assert!(matches!(
        preview(&[Change::KeepPose(ids.arm, "Shoulder".into(), angle)]),
        Err(Refused::Unavailable)
    ));
    assert!(matches!(
        preview(&[drive(angle)])
            .unwrap()
            .with_local_note("forged inverse"),
        Err(Refused::Unavailable)
    ));
    let prepared = preview(&[drive(angle)]).unwrap();
    let native = relation::pose(
        &before,
        ids.arm,
        "Shoulder",
        angle,
        relation::Writer::Author,
    )
    .unwrap();
    assert_eq!(prepared.operations(), native.as_slice());
    assert!(matches!(
        prepared.operations(),
        [DocOp::Relate { .. }, DocOp::Move { .. }]
    ));
    assert_eq!(store.document(), &before);
    assert_eq!(store.receipts().count(), 0);
    assert!(events.try_recv().is_err());

    let done = desk.keep_design(&mut store, &prepared, AT).unwrap();
    assert_eq!(done.receipt.actor, Some(grant.actor));
    assert_eq!(done.changed, vec![ids.arm]);
    assert_eq!(desk.delegation(&grant.id).unwrap().used, 1);
    let published = events.try_recv().unwrap();
    assert_eq!(published.ops, native);
    assert_eq!(published.slots(), vec![ids.arm]);
    assert!(published.writes.contains(&Field::Pose(ids.arm)));
    assert!(published.writes.contains(&Field::Relations(ids.arm)));
    assert!(events.try_recv().is_err());
    let model = store.document();
    assert_eq!(model, prepared.preview());
    assert_eq!(model.placements[&ids.arm].relations[0].value, angle);
    assert!(relation::residual(model, ids.arm) < relation::TOLERANCE);
    let carriage = model.frame(ids.carriage).unwrap().metres();
    assert!(carriage[0].abs() < 1e-9);
    assert!((carriage[1] - relation::CARRIAGE_STOP).abs() < 1e-9);
    assert!((carriage[2] - relation::SHOULDER_HEIGHT).abs() < 1e-9);
    assert_eq!(
        model.placements[&ids.carriage],
        before.placements[&ids.carriage]
    );

    let undo = Operation::Undo {
        request: done.receipt.request,
    };
    assert_eq!(
        desk.native(&mut store, &undo).unwrap().ops,
        doc::inverses(&native)
    );
    assert_eq!(store.document(), &before);
}

#[test]
fn a_joint_replacement_requires_both_endpoints_and_author_attribution() {
    use lince_scene::doc::relation;
    let (before, ids) = relation::arm_mechanism();
    let dir = tempfile::tempdir().unwrap();
    let mut store = ModelStore::create_dir(&dir.path().join("arm"), before.clone()).unwrap();
    let mut desk = Desk::default();
    let grant = desk
        .delegate(&store, "Owner", "Geist", vec![ids.base], 1)
        .unwrap();
    let ask = desk.ask(&store, &grant.id).unwrap();
    let preview = |targets, changes: &[Change]| {
        desk.offer_design(
            &store,
            Some(&ask.request),
            targets,
            vec![Permission::Topology],
            AT,
        )
        .unwrap()
        .prepare(&store, changes, &[])
    };
    let remove = || Change::RemoveJoint(ids.arm, "Shoulder".into());
    assert!(matches!(
        preview(vec![ids.arm], &[remove()]),
        Err(Refused::OutOfScope(s)) if s == ids.base
    ));
    let mut replacement = before.placements[&ids.arm].relations[0].clone();
    replacement.name = "Pivot".into();
    replacement.writer = relation::Writer::Dynamics;
    let both = vec![ids.arm, ids.base];
    assert!(matches!(
        preview(
            both.clone(),
            &[
                remove(),
                Change::AddJoint(ids.arm, Box::new(replacement.clone()))
            ]
        ),
        Err(Refused::Unavailable)
    ));
    assert_eq!(store.document(), &before);
    replacement.writer = relation::Writer::Author;
    let prepared = preview(
        both,
        &[
            remove(),
            Change::AddJoint(ids.arm, Box::new(replacement.clone())),
        ],
    )
    .unwrap();
    let done = desk.keep_design(&mut store, &prepared, AT).unwrap();
    assert_eq!(
        store.document().placements[&ids.arm].relations,
        vec![replacement]
    );
    assert_eq!(done.changed, vec![ids.arm]);
    assert_eq!(store.receipts().count(), 1);
    desk.native(
        &mut store,
        &Operation::Undo {
            request: ask.request,
        },
    )
    .unwrap();
    assert_eq!(store.document(), &before);
}

#[test]
fn a_copy_requires_the_observed_source_and_does_not_spend_on_rejection() {
    let mut f = fixture(1);
    let ask = f.desk.ask(&f.store, &f.delegation).unwrap();
    let copy = Operation::PlaceCopy {
        source: f.ids.first,
        at: along(&f.store, f.ids.first, 60),
    };
    let edit = moving(&f.store, f.ids.first, 10);
    f.desk.native(&mut f.store, &edit).unwrap();
    let after = f.store.document().clone();
    assert!(matches!(
        f.desk.answer(&mut f.store, &ask.request, &copy),
        Err(Refused::Store(Refusal::Stale { .. }))
    ));
    assert_eq!(f.store.document(), &after);
    assert_eq!(f.desk.delegation(&f.delegation).unwrap().left(), 1);
}
