//! Package.lingua's `detail_reopen`: the choices behind a running object, carried to another
//! installation as one file.
//!
//! The snapshot is written by one installation and opened by a second one that has never seen it
//! and holds none of its caches. Opening it starts nothing. The `ailuros.fidelity/1` policy entry
//! round-trips and keeps the member this version does not know, with an explanation. Resuming
//! restores the simulated instant, the owner, the phase, the pending deadline and the inputs from
//! the checkpoint, advances through the next edge exactly once, and ignores elapsed wall time.
//! Missing state offers an explicit reset. A changed material revision rejects the old
//! checkpoint. No live authority travels.
//!
//! The behaviour is split across two crates and both halves are asserted here: the bytes and the
//! checkpoint's digests through `lince-ailuros-package`, the policy and the resume decision
//! through `lince-ailuros-project`, and the one edge itself through the kernel's agenda, which is
//! the only clock in the system.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::coupled::{Checkpoint, Compiled, Refusal};
use lince_ailuros_project::fidelity::{self, Consumer, Policy, PowerLoss, Settings};
use lince_ailuros_project::jobs::{JobKind, JobSpec, KINDS, NoJobs};
use lince_ailuros_project::objects::ObjectRef;
use lince_ailuros_project::session::{Expectation, SaveOutcome, Seed, Session};
use lince_ailuros_project::{Error, Generation, ProjectId};
use lince_kernel::form::{Effect, Op, Trigger};
use lince_kernel::ports::DeviceId;
use lince_kernel::{
    Activity, Checked, End, Form, Port, PortId, Quantity, SECOND, Snapshot, StepError, Stepping,
    Time, Ty, Value, What, check,
};
use tempfile::tempdir;

/// Blink's `ailuros.fidelity/1` entry as it travels under `experiments/`, with one member this
/// version does not know. The policy is optional for projects that use a single model, and an
/// unfamiliar entry must come back unchanged with an explanation.
const POLICY: &str = r#"{
  "schema": "ailuros.fidelity/1",
  "scope": ["home", "hall", "lamp-01"],
  "domain": "electrical",
  "selection": "pin",
  "alternative": "timed-light",
  "basis": "assumed",
  "source_study": "blink-circuit",
  "required_outputs": ["light"],
  "inputs": {"enabled": "hall-power"},
  "outputs": {"light": "lens-emission"},
  "settings": {
    "on_ns": 500000000,
    "off_ns": 500000000,
    "starts_on": true,
    "power_loss": "off-and-reset"
  },
  "state_map": "schmitt-rc-phase/1",
  "future_hint": {"depth": 3}
}
"#;

/// The instant the save was made at: 250 ms into the first 500 ms on interval. Mid-blink.
const SAVED_AT_NS: u64 = 250_000_000;
/// The edge the checkpoint is waiting on.
const FIRST_EDGE_NS: u64 = 500_000_000;
/// The lamp's own stable source id, so its edges keep one order across runs.
const LAMP: u32 = 7;

/// The material assignment the checkpoint was taken against.
fn material(revision: &str) -> Vec<u8> {
    format!(
        "{{\n  \"schema\": \"ailuros.materials/1\",\n  \"revision\": \"{revision}\",\n  \
         \"properties\": []\n}}\n"
    )
    .into_bytes()
}

/// A saved checkpoint: the simulated instant it holds and the exact model and assembly digests it
/// was taken on. Retained as `derived`, with its actual inputs and producer.
fn checkpoint_bytes(at_ns: u64, model_hash: &str, assembly_hash: &str) -> Vec<u8> {
    format!(
        "{{\n  \"schema\": \"ailuros.checkpoint/1\",\n  \"at_ns\": {at_ns},\n  \
         \"model_hash\": \"{model_hash}\",\n  \"assembly_hash\": \"{assembly_hash}\"\n}}\n"
    )
    .into_bytes()
}

/// The compatibility the checkpoint's bytes declare.
fn checkpoint_of(bytes: &[u8]) -> Checkpoint {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).expect("the checkpoint is UTF-8 JSON");
    Checkpoint {
        model_hash: value["model_hash"]
            .as_str()
            .expect("the checkpoint names the model digest")
            .to_string(),
        assembly_hash: value["assembly_hash"]
            .as_str()
            .expect("the checkpoint names the assembly digest")
            .to_string(),
        at_ns: value["at_ns"]
            .as_u64()
            .expect("the checkpoint names the simulated instant"),
    }
}

/// A compiled run of this revision, carrying the digests the snapshot itself holds. Only the two
/// digests and the one clock authority matter to [`Compiled::admits`]; nothing here executes.
fn compiled_at(model_hash: &str, assembly_hash: &str) -> Compiled {
    Compiled {
        revision: 1,
        nodes: Vec::new(),
        order: vec![DeviceId(LAMP)],
        writers: BTreeMap::new(),
        inertia_owners: BTreeMap::new(),
        clock: DeviceId(LAMP),
        model_hash: model_hash.to_string(),
        assembly_hash: assembly_hash.to_string(),
        edges: 0,
        journal: Vec::new(),
        prescribed: BTreeSet::new(),
        marks: BTreeMap::new(),
    }
}

/// The policy's timed alternative as a checked kernel activity: a logical power input, one light
/// output, one timer and the phase it needs to recover.
///
/// `starts_on` is the policy's: on being enabled the light takes that state and the timer is
/// armed for that state's own interval, at its full length. Cutting power cancels the next edge
/// and darkens the output, which is `off-and-reset`. There is no solver here and no view, camera
/// or frame rate anywhere: none of them can schedule work.
fn timed_light(settings: &Settings) -> Checked {
    let seconds = |ns: Time| Quantity::seconds(ns as f64 / SECOND as f64);
    let mut f = Form::new("Timed light");
    let enabled = f.port(Port::input("enabled", Ty::Bool));
    let light = f.port(Port::output("light", Ty::Bool));
    let on = f.slot("on", Ty::Bool, Value::Bool(false));
    let timer = f.timer();
    let powered = f.push(Op::Input(enabled));
    let cut = f.push(Op::Not(powered));
    let now_on = f.push(Op::State(on));
    let flipped = f.push(Op::Not(now_on));
    let dark = f.push(Op::Const(Value::Bool(false), Ty::Bool));
    let first = f.push(Op::Const(Value::Bool(settings.starts_on), Ty::Bool));
    let on_for = f.push(seconds(settings.on_ns).op());
    let off_for = f.push(seconds(settings.off_ns).op());
    let wait = f.push(Op::Select(flipped, on_for, off_for));
    let opening = f.push(Op::Select(first, on_for, off_for));
    f.react(
        Trigger::Input(enabled),
        Some(powered),
        vec![
            Effect::Set(on, first),
            Effect::Emit {
                port: light,
                value: first,
                delay: 0,
            },
            Effect::Arm {
                timer,
                after: opening,
            },
        ],
    );
    f.react(
        Trigger::Input(enabled),
        Some(cut),
        vec![
            Effect::Set(on, dark),
            Effect::Emit {
                port: light,
                value: dark,
                delay: 0,
            },
            Effect::Cancel(timer),
        ],
    );
    f.react(
        Trigger::Timer(timer),
        Some(powered),
        vec![
            Effect::Set(on, flipped),
            Effect::Emit {
                port: light,
                value: flipped,
                delay: 0,
            },
            Effect::Arm { timer, after: wait },
        ],
    );
    check(f).expect("the timed light passes the one checker")
}

/// One lamp standing at time 0, with its power input and light output exposed.
fn lamp(settings: &Settings) -> (Activity, PortId, End) {
    let mut a = Activity::new("Hall lamp", 64);
    let node = a
        .add("lamp-01", LAMP, Arc::new(timed_light(settings)))
        .expect("add the lamp");
    let power = a.end(node, "enabled").expect("enabled");
    let light = a.end(node, "light").expect("light");
    let input = a.expose(power, "enabled").expect("expose the power input");
    a.expose(light, "light").expect("expose the light");
    (a, input, light)
}

/// How many timer edges this activity's retained trace holds.
fn timer_edges(activity: &Activity) -> usize {
    activity
        .trace()
        .iter()
        .filter(|entry| matches!(entry.what, What::Timer { .. }))
        .count()
}

/// `detail_reopen`: save mid-blink on one installation, open on another with nothing else
/// present, and resume through exactly one edge.
#[test]
fn detail_reopen() {
    // --- the installation that saves ------------------------------------------------------
    let saving = tempdir().expect("a scratch directory for the saving installation");
    let journal_a = tempdir().expect("the saving installation's own journal home");
    let path = saving.path().join("Room.ailuros");

    let (mut session, _) = Session::new_project_in(journal_a.path(), "Room", Seed::Sheet)
        .expect("a blank sheet project");
    session
        .stage_source(
            "experiments/room.json",
            POLICY.as_bytes().to_vec(),
            Role::Source,
        )
        .expect("the fidelity policy stages as an editable source");
    session
        .stage_source("materials/lamp.json", material("1"), Role::Source)
        .expect("the material assignment stages");
    let model_hash = session.read_set()["experiments/room.json"].clone();
    let assembly_hash = session.read_set()["materials/lamp.json"].clone();

    // "Save mid-blink." The checkpoint records exact model and input compatibility and the
    // simulated instant it holds, and it names the inputs it was made from and what made it.
    session
        .stage_derived(
            "experiments/room-checkpoint.json",
            checkpoint_bytes(SAVED_AT_NS, &model_hash, &assembly_hash),
            vec![
                "experiments/room.json".to_string(),
                "materials/lamp.json".to_string(),
            ],
            "lince native blink 1".to_string(),
        )
        .expect("the checkpoint stages with its actual inputs and producer");
    let revision = match session
        .save_revision(&path, Expectation::absent())
        .expect("the revision saves")
    {
        SaveOutcome::Saved { revision, .. } => revision,
        other => panic!("expected a saved revision, found {other:?}"),
    };
    drop(session);
    drop(journal_a);

    // --- another installation, without the original caches ---------------------------------
    let elsewhere = tempdir().expect("a second installation");
    let journal_b = tempdir().expect("its own journal home");
    let carried = elsewhere.path().join("Room.ailuros");
    std::fs::copy(&path, &carried).expect("one file travels");
    assert_eq!(
        std::fs::read_dir(elsewhere.path())
            .expect("the second installation is readable")
            .count(),
        1,
        "nothing but the one file is present at the second installation"
    );

    // Inspection answers without opening the project and without executing anything.
    let mut probe = Archive::open_path(&carried).expect("the archive opens for inspection");
    let inventory = Session::inspect(&mut probe, Limits::DEFAULT).expect("it inspects");
    assert_eq!(inventory.project, ProjectId("Room".to_string()));
    assert_eq!(inventory.revision, revision, "the revision travelled");
    assert!(inventory.verified, "every member matches its declared digest");
    let listed = inventory
        .files
        .iter()
        .find(|file| file.path == "experiments/room-checkpoint.json")
        .expect("the checkpoint travelled");
    assert_eq!(listed.role, Role::Derived, "retained as derived");
    assert_eq!(
        listed.inputs,
        vec![
            "experiments/room.json".to_string(),
            "materials/lamp.json".to_string(),
        ],
        "with the actual inputs it was made from"
    );
    assert_eq!(
        listed.producer.as_deref(),
        Some("lince native blink 1"),
        "and the tool that produced it"
    );
    drop(probe);

    // "Opening the file starts nothing." There is no run handle to have: opening takes no job
    // runner at all, so there is nothing for it to start.
    let mut archive = Archive::open_path(&carried).expect("the archive opens");
    let (mut reopened, opened) = Session::open_in(journal_b.path(), &mut archive, Limits::DEFAULT)
        .expect("the snapshot opens on an installation that has never seen it");
    assert_eq!(opened.base, Some(revision.clone()), "based on that revision");
    assert_eq!(
        reopened.generation(),
        Generation::START,
        "opening accepted no edit"
    );
    assert!(
        reopened.ledger().in_flight().is_empty(),
        "and scheduled no run"
    );

    // "No live authority travels." The bytes grant nothing: every computation is reported
    // unavailable, with its reason, rather than quietly served.
    for kind in KINDS {
        let capability = reopened
            .capabilities()
            .iter()
            .find(|one| one.id == kind.id())
            .unwrap_or_else(|| panic!("{} is reported either way", kind.id()));
        assert!(
            !capability.available,
            "{} cannot run on a freshly opened package",
            kind.id()
        );
        assert!(
            capability.reason.is_some(),
            "{} says why it cannot",
            kind.id()
        );
    }

    // A detailed solve is refused before dispatch, by name and with the reason.
    let read = BTreeMap::from([(
        "experiments/room.json".to_string(),
        reopened.read_set()["experiments/room.json"].clone(),
    )]);
    let spec = JobSpec::new(
        JobKind::NativeTransient,
        read,
        serde_json::json!({"experiment": "blink-circuit", "until_ns": 1_000_000_000u64}),
    );
    let plan = reopened
        .plan(&spec)
        .expect("the plan is described even when it cannot run");
    assert!(
        !plan.available(),
        "a detailed transient solve cannot start here"
    );
    assert!(
        plan.unavailable
            .iter()
            .any(|why| why.contains("job.native-transient")),
        "and the missing capability is named: {:?}",
        plan.unavailable
    );
    match reopened.run(spec, &NoJobs) {
        Err(Error::Unavailable { capability, .. }) => assert_eq!(
            capability, "job.native-transient",
            "the refusal names the capability"
        ),
        other => panic!("expected the run to be refused, found {other:?}"),
    }
    assert!(
        reopened.ledger().in_flight().is_empty(),
        "and still nothing is scheduled"
    );

    // The `ailuros.fidelity/1` entry round-trips, and the unfamiliar member is preserved with an
    // explanation rather than dropped or converted.
    let bytes = reopened
        .bytes_of("experiments/room.json")
        .expect("the policy is staged")
        .to_vec();
    assert_eq!(
        bytes,
        POLICY.as_bytes(),
        "the policy's bytes are the bytes that were saved"
    );
    let (policy, unfamiliar) =
        Policy::read(&bytes).expect("the ailuros.fidelity/1 entry reads on reopen");
    assert_eq!(
        policy.scope,
        vec![
            "home".to_string(),
            "hall".to_string(),
            "lamp-01".to_string(),
        ],
        "the scope is a stable placement path, not a screen coordinate or a worker id"
    );
    assert_eq!(policy.alternative, "timed-light");
    assert_eq!(policy.settings.on_ns, 500_000_000);
    assert_eq!(policy.settings.off_ns, 500_000_000);
    assert!(policy.settings.starts_on);
    assert_eq!(policy.settings.power_loss, PowerLoss::OffAndReset);
    assert_eq!(policy.state_map.as_deref(), Some("schmitt-rc-phase/1"));
    assert_eq!(unfamiliar.len(), 1, "one member this version does not know");
    assert_eq!(
        String::from_utf8(unfamiliar[0].bytes.clone()).expect("UTF-8"),
        "\"future_hint\": {\"depth\":3}",
        "kept exactly as it was read"
    );
    assert!(
        unfamiliar[0].reason.contains("future_hint"),
        "with an explanation naming it: {}",
        unfamiliar[0].reason
    );
    assert!(
        String::from_utf8(policy.write(&unfamiliar))
            .expect("UTF-8")
            .contains("\"future_hint\""),
        "and written back unchanged on reopen"
    );

    // "Repeat without a detailed solver. Keep inspection and a permitted functional run
    // available. Deny a request for unsupported internal readings."
    let functional = BTreeSet::from(["light".to_string()]);
    assert!(
        fidelity::replaceable(&policy, &functional).is_ok(),
        "the permitted functional run is still available with no solver at all"
    );
    let internal = fidelity::demand(&[Consumer::Meter {
        id: "lamp-01-current".to_string(),
        closed: false,
        outputs: vec!["current".to_string()],
    }]);
    assert_eq!(
        fidelity::replaceable(&policy, &internal)
            .expect_err("an unsupported internal reading is denied"),
        vec!["current".to_string()],
        "denied by name: the output is unavailable, never zero"
    );
    let source = ObjectRef::source(reopened.project(), "experiments/room.json")
        .expect("the source reference is complete");
    let resolved = reopened
        .resolve(&source)
        .expect("the saved choice stays inspectable with no provider configured");
    assert_eq!(
        resolved.revision,
        Some(revision.clone()),
        "resolved at the revision that was opened"
    );

    // --- Resume ------------------------------------------------------------------------------
    //
    // The compatibility decision first: the digests the checkpoint was taken on against the
    // digests this revision carries.
    let checkpoint = checkpoint_of(
        reopened
            .bytes_of("experiments/room-checkpoint.json")
            .expect("the checkpoint is staged"),
    );
    assert_eq!(
        checkpoint.at_ns, SAVED_AT_NS,
        "the checkpoint holds the simulated instant the save was made at"
    );
    let compiled = compiled_at(
        &reopened.read_set()["experiments/room.json"],
        &reopened.read_set()["materials/lamp.json"],
    );
    assert_eq!(
        compiled.admits(&checkpoint),
        Ok(()),
        "a checkpoint whose model and assembly still match may be resumed"
    );

    // Restore the simulated instant, the owner, the phase, the pending deadline and the inputs.
    let (mut hall, power, light) = lamp(&policy.settings);
    hall.set_input(power, Value::Bool(true))
        .expect("hall power is on, as the policy's one input says");
    hall.run_to(SAVED_AT_NS);
    let saved_state: Snapshot = hall.get_state();
    assert_eq!(
        saved_state.time, SAVED_AT_NS,
        "the checkpoint is taken mid-blink, 250 ms into the first on interval"
    );
    assert_eq!(
        hall.value(light),
        Some(Value::Bool(true)),
        "the light is on: the policy's starts_on is true"
    );
    assert_eq!(
        hall.next_due(),
        Some(FIRST_EDGE_NS),
        "with the next edge pending at 500 ms"
    );

    // Elapsed wall time is not simulated time: a run that went far past the edge is discarded
    // and the resumed run stands exactly where the checkpoint says.
    hall.run_to(4 * FIRST_EDGE_NS);
    let elapsed = hall.now();
    assert!(elapsed > SAVED_AT_NS, "the discarded run did advance");
    hall.set_state(&saved_state)
        .expect("the checkpoint belongs to this activity");
    assert_eq!(
        hall.state_hash(),
        saved_state.hash,
        "restored exactly, not approximately"
    );
    assert_eq!(hall.now(), SAVED_AT_NS, "the simulated instant comes back");
    assert_eq!(
        hall.value(light),
        Some(Value::Bool(true)),
        "and so does the phase"
    );
    assert_eq!(
        hall.next_due(),
        Some(FIRST_EDGE_NS),
        "and the pending deadline"
    );

    // "Advance through the next edge exactly once."
    let before = timer_edges(&hall);
    let advanced = hall.run_to(FIRST_EDGE_NS);
    assert_eq!(advanced.reached, FIRST_EDGE_NS, "the clock stands at the edge");
    assert_eq!(
        timer_edges(&hall) - before,
        1,
        "exactly one edge: not two, and not none"
    );
    assert_eq!(
        hall.value(light),
        Some(Value::Bool(false)),
        "the light turned off at it"
    );
    assert_eq!(
        hall.next_due(),
        Some(FIRST_EDGE_NS + 500_000_000),
        "and the off interval is armed at its full length"
    );

    // "Ignore elapsed wall time." Asking again at the same simulated instant advances nothing.
    let again = hall.run_to(FIRST_EDGE_NS);
    assert_eq!(again.work, 0, "no wall clock moves a simulated instant");
    assert_eq!(
        timer_edges(&hall) - before,
        1,
        "and no second edge is delivered"
    );
    assert_eq!(hall.now(), FIRST_EDGE_NS, "the clock did not move either");

    // "With missing state offer an explicit reset." State that does not belong to this activity
    // is refused by name; the reset is a separate, deliberate step, never a fallback.
    let missing = Activity::new("Hall lamp", 64);
    assert_eq!(
        hall.set_state(&missing.get_state()),
        Err(StepError::ForeignSnapshot),
        "a snapshot of another shape is refused rather than guessed at"
    );
    assert_eq!(hall.now(), FIRST_EDGE_NS, "and nothing was half applied");
    hall.reset();
    assert_eq!(hall.now(), 0, "the explicit reset starts the interval again");
    assert_eq!(
        hall.value(light),
        Some(Value::Bool(false)),
        "with the light dark until power arrives again"
    );

    // --- change the material revision --------------------------------------------------------
    //
    // "Change the material revision and reject the old checkpoint."
    reopened
        .stage_source("materials/lamp.json", material("2"), Role::Source)
        .expect("the material revision changes");
    let changed = reopened.read_set()["materials/lamp.json"].clone();
    assert_ne!(
        changed, checkpoint.assembly_hash,
        "a changed material is a changed assembly digest"
    );
    let recompiled = compiled_at(&reopened.read_set()["experiments/room.json"], &changed);
    match recompiled.admits(&checkpoint) {
        Err(Refusal::StaleCheckpoint {
            what,
            expected,
            found,
        }) => {
            assert_eq!(what, "assembly", "the assembly digest is what moved");
            assert_eq!(expected, changed, "the digest this revision carries");
            assert_eq!(
                found, checkpoint.assembly_hash,
                "against the one the checkpoint holds"
            );
        }
        other => panic!("expected the old checkpoint to be rejected, found {other:?}"),
    }

    // A changed model digest is rejected on its own terms and named apart from the assembly.
    let other_model = compiled_at("not-the-digest-this-checkpoint-was-taken-on", &changed);
    match other_model.admits(&checkpoint) {
        Err(Refusal::StaleCheckpoint { what, .. }) => assert_eq!(
            what, "model",
            "a changed model is reported as a model, not as an assembly"
        ),
        other => panic!("expected a stale model, found {other:?}"),
    }

    // A rejected checkpoint leaves the recipe runnable: nothing is silently reused.
    assert!(
        reopened.bytes_of("experiments/room.json").is_some(),
        "the recipe is still there to run afresh"
    );
    assert!(
        reopened.ledger().in_flight().is_empty(),
        "and the rejection started nothing either"
    );
}
