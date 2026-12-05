//! The 02.P03 / 02.W03 cases with a scripted Actor: no test contacts a model provider.

use super::*;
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
    let op = moving(&f.store, f.ids.first, 100);
    let done = f
        .desk
        .answer(&mut f.store, &ask.request, &op)
        .expect("lands");
    let again = f
        .desk
        .answer(&mut f.store, &ask.request, &op)
        .expect("a retry returns the receipt");
    assert_eq!(again.receipt, done.receipt);
    assert!(matches!(
        f.desk.ask(&f.store, &f.delegation),
        Err(Refused::Spent)
    ));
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
