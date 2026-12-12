//! Stage 092's completion check and the GEN.T01 to GEN.T04 cases a unit test can make, with a
//! scripted worker: no test contacts a model provider.

use super::*;

const OPERATOR: &str = "Local operator";
const FIOTE: &str = "Fiote";
const PROMPT_TEXT: &str =
    "A quiet village square: a kiosk, two benches, two trees and a lantern; keep the fountain.";

/// The worker's first answer: an asset not permitted, an operation and a relation it may not use.
const REFUSED: &str = "place kiosk as kiosk-1 size 3 3 2 against north
place tower as tower-1 size 4 6 4 at 4 4
explode fountain
place bench as bench-1 size 2 0.9 0.6 hanging from kiosk-1
";

/// The worker's repaired answer.
const REPAIRED: &str = "# A quiet village square
place kiosk as kiosk-1 size 3 3 2 against north
place bench as bench-1 size 2 0.9 0.6 near fountain clearance 1
place bench as bench-2 size 2 0.9 0.6 near bench-1 clearance 1
place tree as tree-1 size 2 6 2 at 4 4
place tree as tree-2 size 2 6 2 at 20 4
place lantern as lantern-1 size 0.4 0.8 0.4 on kiosk-1
";

struct Fixture {
    _dir: tempfile::TempDir,
    store: ModelStore,
    desk: Desk,
    ids: VillageSquare,
    room: Room,
    delegation: Text,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let (doc, ids) = village_square();
    let store = ModelStore::create_dir(&dir.path().join("store"), doc).expect("store");
    let room = square_grant(&ids);
    let mut desk = Desk::default();
    let d = desk
        .furnish(&store, OPERATOR, FIOTE, room.clone(), 16)
        .expect("the square delegated");
    Fixture {
        _dir: dir,
        store,
        desk,
        ids,
        room,
        delegation: d.id,
    }
}

/// A worker that refuses first and repairs on the second attempt, recording what it was told.
fn repairing(told: &mut Vec<Job>) -> ScriptedWorker<impl FnMut(&Job) -> Result<Text, Text> + '_> {
    ScriptedWorker {
        capabilities: Capabilities::scripted(),
        script: move |job: &Job| -> Result<Text, Text> {
            told.push(job.clone());
            Ok(Text::from(if job.attempt == 1 {
                REFUSED
            } else {
                REPAIRED
            }))
        },
    }
}

fn object<'a>(c: &'a Candidate, key: &str) -> &'a Generated {
    c.objects
        .iter()
        .find(|o| &*o.key == key)
        .expect("generated")
}

fn metres(at: &[Coordinate; 3]) -> [f64; 3] {
    at.map(|c| c.metres)
}

/// The card's check: a small fictional scene generated while the fountain is kept; an invalid
/// and unsupported first recipe refused with its details and repaired; the candidate previewed,
/// adopted through the delegation desk, and one generated object edited by hand.
#[test]
fn a_scene_is_generated_around_the_fountain_and_one_object_is_edited_by_hand() {
    let mut f = fixture();
    let landmarks = [fountain(&f.ids)];
    let request = Request {
        prompt: PROMPT_TEXT,
        room: &f.room,
        landmarks: &landmarks,
        seed: Some(92),
    };
    let mut told = Vec::new();
    let mut worker = repairing(&mut told);
    let candidate =
        generate(&f.store, Some(&mut worker as &mut dyn Worker), &request).expect("a candidate");

    // The refused recipe, kept in detail.
    assert_eq!(candidate.attempts, 2);
    assert_eq!(
        candidate.failures,
        vec![
            Text::from("attempt 1: line 2: `tower` is not a permitted asset"),
            Text::from("attempt 1: line 3: unsupported operation `explode`"),
            Text::from("attempt 1: line 4: unsupported relation `hanging`"),
        ]
    );
    drop(worker);
    assert_eq!(told.len(), 2);
    assert_eq!(
        told[0].assets,
        ["Bench", "Tree", "Kiosk", "Lantern"].map(Text::from)
    );
    assert_eq!(told[0].landmarks.len(), 1);
    assert_eq!(&*told[0].landmarks[0].0, "Fountain");
    assert_eq!(told[0].units, "m");
    assert_eq!(
        told[1].failures, candidate.failures,
        "the repair is told why"
    );

    // The envelope: method, inputs, target and provenance.
    assert_eq!(candidate.method.seed, Some(92));
    assert!(candidate.method.reproducible);
    assert_eq!(
        candidate.prompt_revision,
        Revision(digest(PROMPT_TEXT.as_bytes()))
    );
    assert_eq!(&*candidate.recipe, REPAIRED);
    assert_eq!(candidate.target, f.store.revision());
    assert_eq!(candidate.frame, f.ids.square);
    assert!(candidate.objects.iter().all(|o| o.provenance.estimated));

    // Laid out and settled; the fountain is kept clear.
    assert_eq!(candidate.objects.len(), 6);
    assert_eq!(
        candidate.settled,
        Settled {
            floor: 5,
            stacked: 1
        }
    );
    assert_eq!(metres(&object(&candidate, "kiosk-1").at), [12.0, 0.0, 23.0]);
    assert_eq!(metres(&object(&candidate, "bench-1").at), [16.0, 0.0, 12.0]);
    assert_eq!(metres(&object(&candidate, "bench-2").at), [19.0, 0.0, 12.0]);
    assert_eq!(metres(&object(&candidate, "tree-1").at), [4.0, 0.0, 4.0]);
    assert_eq!(metres(&object(&candidate, "tree-2").at), [20.0, 0.0, 4.0]);
    let lantern = object(&candidate, "lantern-1");
    assert_eq!(metres(&lantern.at), [12.0, 3.0, 23.0]);
    assert_eq!(lantern.on.as_deref(), Some("kiosk-1"));
    let well = Footprint::around(12.0, 12.0, FOUNTAIN);
    for o in candidate.objects.iter().filter(|o| o.on.is_none()) {
        let at = metres(&o.at);
        assert!(Footprint::around(at[0], at[2], o.size).apart(&well, CLEARANCE));
    }

    // The native preview: the store is unchanged, the preview holds the scene and the fountain.
    let preview = candidate.preview(&f.store).expect("previewed");
    assert_eq!(f.store.revision(), candidate.target);
    let shown = preview.overlay.document();
    assert_eq!(
        shown.placements.len(),
        f.store.document().placements.len() + 6
    );
    assert!(candidate.landmarks_kept(shown));
    for (_, slot) in &preview.slots {
        assert_eq!(shown.placements[slot].parent, Some(f.ids.square));
    }

    // Adopted through the delegation desk: one receipt an object, in Fiote's name.
    let adopted = candidate
        .adopt(&mut f.desk, &mut f.store, &f.delegation)
        .expect("adopted");
    assert_eq!(adopted.receipts.len(), 6);
    let actor = f.desk.delegation(&f.delegation).expect("delegation").actor;
    assert!(
        adopted
            .receipts
            .iter()
            .all(|d| d.receipt.actor == Some(actor))
    );
    assert!(candidate.landmarks_kept(f.store.document()));
    let bench = adopted
        .slots
        .iter()
        .find(|(k, _)| &**k == "bench-2")
        .map(|(_, s)| *s)
        .expect("bench-2 adopted");
    assert_eq!(
        f.store.document().placements[&bench].definition,
        f.ids.bench
    );

    // One generated object edited by hand.
    let moved = f
        .desk
        .native(
            &mut f.store,
            &Operation::Move {
                target: bench,
                to: [mm(19.0), mm(0.0), mm(14.0)],
            },
        )
        .expect("moved by hand");
    assert_eq!(moved.receipt.actor, None);
    assert_eq!(
        f.store.document().placements[&bench].pose.metres(),
        [19.0, 0.0, 14.0]
    );
    assert!(candidate.landmarks_kept(f.store.document()));

    // A second adoption of the same candidate is stale: the document moved on.
    assert!(matches!(
        candidate.adopt(&mut f.desk, &mut f.store, &f.delegation),
        Err(NotAdopted::Stale)
    ));
}

/// GEN.T02: a worker that never gives a valid recipe is stopped after its repairs with every
/// detail kept; an absent worker, a worker that takes no prompt, a relation it does not advertise
/// and a contradictory landmark are refused before or at validation.
#[test]
fn invalid_and_unsupported_recipes_and_requests_are_refused() {
    let f = fixture();
    let landmarks = [fountain(&f.ids)];
    let request = Request {
        prompt: PROMPT_TEXT,
        room: &f.room,
        landmarks: &landmarks,
        seed: None,
    };
    let mut stubborn = ScriptedWorker {
        capabilities: Capabilities::scripted(),
        script: |_: &Job| -> Result<Text, Text> { Ok(Text::from(REFUSED)) },
    };
    match generate(&f.store, Some(&mut stubborn as &mut dyn Worker), &request) {
        Err(Failed::Exhausted { attempts, failures }) => {
            assert_eq!(attempts, MAX_REPAIRS + 1);
            assert_eq!(failures.len(), 9);
            assert!(failures[8].starts_with("attempt 3: line 4"));
        }
        other => panic!("expected the attempts to run out, got {other:?}"),
    }

    assert_eq!(
        generate(&f.store, None, &request).map(|c| c.attempts),
        Err(Failed::NoWorker)
    );

    let mut blind = ScriptedWorker {
        capabilities: Capabilities {
            modalities: Vec::new(),
            ..Capabilities::scripted()
        },
        script: |_: &Job| -> Result<Text, Text> { Ok(Text::from(REPAIRED)) },
    };
    assert!(matches!(
        generate(&f.store, Some(&mut blind as &mut dyn Worker), &request),
        Err(Failed::Unsupported(_))
    ));

    let mut flat = ScriptedWorker {
        capabilities: Capabilities {
            relations: vec![Text::from("at"), Text::from("against"), Text::from("near")],
            ..Capabilities::scripted()
        },
        script: |_: &Job| -> Result<Text, Text> { Ok(Text::from(REPAIRED)) },
    };
    match generate(&f.store, Some(&mut flat as &mut dyn Worker), &request) {
        Err(Failed::Exhausted { failures, .. }) => assert_eq!(
            &*failures[0],
            "attempt 1: line 7: relation `on` is not advertised by the worker"
        ),
        other => panic!("expected the relation to be refused, got {other:?}"),
    }

    let huge = [Landmark {
        slot: f.ids.fountain,
        size: [30.0, 2.0, 30.0],
    }];
    let contradictory = Request {
        landmarks: &huge,
        ..request
    };
    let mut worker = ScriptedWorker {
        capabilities: Capabilities::scripted(),
        script: |_: &Job| -> Result<Text, Text> { Ok(Text::from(REPAIRED)) },
    };
    assert!(matches!(
        generate(
            &f.store,
            Some(&mut worker as &mut dyn Worker),
            &contradictory
        ),
        Err(Failed::Invalid(_))
    ));
}

/// DWC.4: a position the worker gives on top of the landmark is moved clear of it by the
/// solver; a piece too large for its support, or above the box, is refused at its line.
#[test]
fn the_solver_keeps_clear_of_the_landmark_and_refuses_what_cannot_settle() {
    let f = fixture();
    let assets = permitted(f.store.document(), &f.room);
    let names = [Text::from("Fountain")];
    let capabilities = Capabilities::scripted();
    let steps = parse(
        "place tree as tree-1 size 2 6 2 at 12 12\n",
        &capabilities,
        &assets,
        &names,
        f.room.size(),
    )
    .expect("valid");
    let well = Footprint::around(12.0, 12.0, FOUNTAIN);
    let (laid, settled) =
        solve(&steps, &f.room, &[(Text::from("Fountain"), well)]).expect("laid out");
    assert_eq!(
        settled,
        Settled {
            floor: 1,
            stacked: 0
        }
    );
    assert!(laid[0].footprint.apart(&well, CLEARANCE));
    assert_eq!(
        laid[0].footprint.middle(),
        (8.5, 12.0),
        "the nearest clear spot"
    );

    let steps = parse(
        "place kiosk as k size 3 3 2 at 4 4\nplace tree as t size 4 6 4 on k\n",
        &capabilities,
        &assets,
        &names,
        f.room.size(),
    )
    .expect("valid");
    let problems = solve(&steps, &f.room, &[]).expect_err("too large for the kiosk");
    assert_eq!(problems[0].to_string(), "line 2: it does not fit on `k`");

    let problems = parse(
        "place tree as t size 2 9 2 at 4 4\nplace bench as t size 2 1 1 at 8 8\n",
        &capabilities,
        &assets,
        &names,
        f.room.size(),
    )
    .expect_err("taller than the box");
    assert_eq!(
        problems[0].to_string(),
        "line 1: size `9` is not a positive length within the box"
    );
    assert_eq!(problems.len(), 1, "the second line is valid alone");
}

#[test]
fn seeded_repair_requests_are_repeatable_and_revoked_previews_cannot_edit() {
    let mut f = fixture();
    let landmarks = [fountain(&f.ids)];
    let request = Request {
        prompt: PROMPT_TEXT,
        room: &f.room,
        landmarks: &landmarks,
        seed: Some(92),
    };
    let before = (f.store.revision(), f.store.seen());
    let repeat = || {
        let mut calls = Vec::new();
        let mut worker = ScriptedWorker {
            capabilities: Capabilities::scripted(),
            script: |job: &Job| -> Result<Text, Text> {
                calls.push(job.clone());
                Ok(Text::from(if job.attempt < 3 { REFUSED } else { REPAIRED }))
            },
        };
        let preview = generate(&f.store, Some(&mut worker), &request).unwrap();
        drop(worker);
        assert_eq!(calls.len(), 3);
        for (i, job) in calls.iter().enumerate() {
            assert_eq!(job.seed, Some(92));
            assert_eq!(job.attempt as usize, i + 1);
            assert_eq!(job.failures.len(), i * 3);
            assert_eq!(
                job.assets,
                ["Bench", "Tree", "Kiosk", "Lantern"].map(Text::from)
            );
            assert_eq!(job.landmarks.len(), 1);
            assert_eq!(&*job.landmarks[0].0, "Fountain");
        }
        (preview, calls)
    };
    let (preview, calls) = repeat();
    assert_eq!(repeat(), (preview.clone(), calls));
    f.desk.revoke(&f.delegation).unwrap();
    assert!(
        preview
            .adopt(&mut f.desk, &mut f.store, &f.delegation)
            .is_err()
    );
    assert_eq!((f.store.revision(), f.store.seen()), before);
    assert!(f.desk.history().is_empty());
    assert!(preview.landmarks_kept(f.store.document()));
}

#[test]
fn exact_object_and_byte_limits_and_an_invalid_final_repair() {
    let f = fixture();
    let landmarks = [fountain(&f.ids)];
    let request = Request {
        prompt: PROMPT_TEXT,
        room: &f.room,
        landmarks: &landmarks,
        seed: Some(92),
    };
    let assets = permitted(f.store.document(), &f.room);
    let check = |recipe: &str| {
        parse(
            recipe,
            &Capabilities::scripted(),
            &assets,
            &[Text::from("Fountain")],
            f.room.size(),
        )
    };
    let objects: String = (0..32)
        .map(|i| format!("place bench as b-{i} size 2 1 1 at 3 4\n"))
        .collect();
    assert_eq!(check(&objects).unwrap().len(), 32);
    let extra = format!("{objects}place bench as extra size 2 1 1 at 3 4\n");
    assert!(check(&extra).is_err());
    let padded = format!("{objects}#{}", "x".repeat(8192 - objects.len() - 1));
    assert!(check(&padded).is_ok());
    let over = format!("{padded}x");
    assert!(check(&over).is_err());
    let before = (f.store.revision(), f.store.seen());
    let mut calls = 0;
    let mut worker = ScriptedWorker {
        capabilities: Capabilities::scripted(),
        script: |job: &Job| -> Result<Text, Text> {
            calls += 1;
            Ok(Text::from(match job.attempt {
                1 => extra.as_str(),
                2 => over.as_str(),
                3 => REFUSED,
                _ => panic!("exceeded two repairs"),
            }))
        },
    };
    assert!(matches!(
        generate(&f.store, Some(&mut worker), &request),
        Err(Failed::Exhausted { attempts: 3, .. })
    ));
    drop(worker);
    assert_eq!(calls, 3);
    assert_eq!((f.store.revision(), f.store.seen()), before);
    assert!(f.desk.history().is_empty());
}
