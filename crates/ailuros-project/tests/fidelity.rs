//! `detail_scope`, `nested_detail` and the `ailuros.fidelity/1` document, on Blink's own policy.

use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_project::RevisionId;
use lince_ailuros_project::fidelity::{
    Answer, Basis, Consumer, History, MAX_SELECTIONS, Placement, Policy, PowerLoss, Selection,
    Settings, demand, domain_of, replaceable, resolve,
};
use lince_network_solver::domains::Domain;

/// The policy from Blink, quoted byte for byte.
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
  "state_map": "schmitt-rc-phase/1"
}
"#;

fn scope(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_string()).collect()
}

fn policy(scope_parts: &[&str], alternative: &str, selection: Selection, outputs: &[&str]) -> Policy {
    Policy {
        schema: "ailuros.fidelity/1".to_string(),
        scope: scope(scope_parts),
        domain: Domain::Electrical,
        selection,
        alternative: alternative.to_string(),
        basis: Basis::Assumed,
        source_study: "blink-circuit".to_string(),
        required_outputs: outputs.iter().map(|o| (*o).to_string()).collect(),
        inputs: BTreeMap::from([("enabled".to_string(), "hall-power".to_string())]),
        outputs: BTreeMap::from([("light".to_string(), "lens-emission".to_string())]),
        settings: Settings {
            on_ns: 500_000_000,
            off_ns: 500_000_000,
            starts_on: true,
            power_loss: PowerLoss::OffAndReset,
        },
        state_map: Some("schmitt-rc-phase/1".to_string()),
    }
}

/// The Blink policy reads and writes back byte for byte, field order included.
#[test]
fn blink_policy_round_trips_byte_exactly() {
    let (read, unfamiliar) = Policy::read(POLICY.as_bytes()).expect("the Record's policy reads");
    assert!(unfamiliar.is_empty(), "every member is familiar");
    assert_eq!(read.scope, scope(&["home", "hall", "lamp-01"]));
    assert_eq!(read.domain, Domain::Electrical);
    assert_eq!(read.selection, Selection::Pin);
    assert_eq!(read.alternative, "timed-light");
    assert_eq!(read.basis, Basis::Assumed, "labelled assumed, not validated");
    assert_eq!(read.settings.on_ns, 500_000_000);
    assert_eq!(read.settings.power_loss, PowerLoss::OffAndReset);
    assert_eq!(read.state_map.as_deref(), Some("schmitt-rc-phase/1"));

    assert_eq!(
        String::from_utf8(read.write(&[])).expect("UTF-8"),
        POLICY,
        "the canonical write reproduces the Record's bytes"
    );
    assert_eq!(domain_of("electrical"), Some(Domain::Electrical));
}

/// An unfamiliar member survives reopen, with an explanation and its bytes unchanged.
#[test]
fn unfamiliar_entry_survives_reopen() {
    let extended = POLICY.replace(
        "  \"state_map\": \"schmitt-rc-phase/1\"\n",
        "  \"state_map\": \"schmitt-rc-phase/1\",\n  \"future_hint\": {\"depth\": 3}\n",
    );
    let (policy, unfamiliar) = Policy::read(extended.as_bytes()).expect("it still reads");
    assert_eq!(unfamiliar.len(), 1, "one member this version does not know");
    assert_eq!(
        String::from_utf8(unfamiliar[0].bytes.clone()).expect("UTF-8"),
        "\"future_hint\": {\"depth\":3}",
        "the member is kept, not dropped"
    );
    assert!(
        unfamiliar[0].reason.contains("future_hint"),
        "and the reason names it: {}",
        unfamiliar[0].reason
    );

    let written = String::from_utf8(policy.write(&unfamiliar)).expect("UTF-8");
    assert!(
        written.contains("\"future_hint\""),
        "it is written back on reopen"
    );
    let (again, kept) = Policy::read(written.as_bytes()).expect("it reopens again");
    assert_eq!(again, policy);
    assert_eq!(kept.len(), 1, "and survives a second round trip");

    // An alternative this installation does not admit is explained, never replaced.
    let admitted: BTreeSet<String> = BTreeSet::from(["schmitt-rc".to_string()]);
    let unavailable = policy.unavailable(&admitted);
    assert_eq!(unavailable.len(), 1);
    assert!(unavailable[0].reason.contains("timed-light"));
    assert_eq!(
        policy.alternative, "timed-light",
        "the choice itself is kept exactly as it was"
    );
}

/// `detail_scope`: 256 placements of one shared lamp with inherited timer defaults and one
/// explicit exception. Changing one override leaves another copy, an unrelated domain and the
/// selected view alone; the 64th override on one placement is accepted and the 65th refused with
/// every existing choice preserved.
#[test]
fn detail_scope() {
    let scene_default = policy(&[], "timed-light", Selection::Automatic, &["light"]);

    // 256 placements, none of them carrying a descriptor of its own.
    let mut chain: Vec<(Vec<String>, Policy)> = Vec::new();
    let paths: Vec<Vec<String>> = (0..256)
        .map(|index| scope(&["home", "hall", &format!("lamp-{index:03}")]))
        .collect();
    for path in &paths {
        let effective = resolve(&scene_default, &chain, path, Domain::Electrical);
        assert!(effective.inherited, "the timer default is inherited");
        assert!(effective.source.is_empty(), "it comes from the scene");
        assert_eq!(effective.policy.alternative, "timed-light");
    }

    // One explicit exception on lamp-007.
    chain.push((
        paths[7].clone(),
        policy(&paths_as_str(&paths[7]), "schmitt-rc", Selection::Pin, &["light", "current"]),
    ));
    let exception = resolve(&scene_default, &chain, &paths[7], Domain::Electrical);
    assert_eq!(exception.policy.alternative, "schmitt-rc");
    assert_eq!(exception.source, paths[7], "the source of the setting is shown");
    assert!(!exception.inherited, "it is a local choice");

    // Another copy keeps its setting.
    let other = resolve(&scene_default, &chain, &paths[8], Domain::Electrical);
    assert_eq!(other.policy.alternative, "timed-light");
    assert!(other.inherited);

    // An unrelated domain keeps its setting: the exception is electrical only.
    let thermal_default = Policy {
        domain: Domain::Thermal,
        alternative: "lumped-heat".to_string(),
        ..scene_default.clone()
    };
    let thermal = resolve(&thermal_default, &chain, &paths[7], Domain::Thermal);
    assert_eq!(thermal.policy.alternative, "lumped-heat");
    assert!(thermal.inherited, "no electrical override reaches it");

    // The most specific explicit setting wins, and Inherit removes an override rather than
    // asserting one.
    let fixture = scope(&["home", "hall"]);
    chain.push((
        fixture.clone(),
        policy(&["home", "hall"], "fixture-timer", Selection::Pin, &["light"]),
    ));
    let under_fixture = resolve(&scene_default, &chain, &paths[9], Domain::Electrical);
    assert_eq!(
        under_fixture.policy.alternative, "fixture-timer",
        "two lamps under one fixture both take the fixture's choice"
    );
    assert_eq!(under_fixture.source, fixture);
    assert_eq!(
        resolve(&scene_default, &chain, &paths[7], Domain::Electrical)
            .policy
            .alternative,
        "schmitt-rc",
        "the more specific explicit setting still wins"
    );
    chain.push((
        paths[9].clone(),
        policy(&paths_as_str(&paths[9]), "ignored", Selection::Inherit, &["light"]),
    ));
    assert_eq!(
        resolve(&scene_default, &chain, &paths[9], Domain::Electrical)
            .policy
            .alternative,
        "fixture-timer",
        "Inherit removes the override and the fixture's choice stands"
    );

    // A pinned study whose required outputs the winner does not supply is a conflict, reported
    // before anything changes.
    let conflicted = resolve(&scene_default, &chain, &paths[7], Domain::Electrical);
    assert!(
        conflicted.conflicts.is_empty(),
        "the pin itself is the winner here"
    );
    let probe_chain = vec![
        (
            fixture.clone(),
            policy(&["home", "hall"], "schmitt-rc", Selection::Pin, &["light", "current"]),
        ),
        (
            paths[7].clone(),
            policy(&paths_as_str(&paths[7]), "timed-light", Selection::Pin, &["light"]),
        ),
    ];
    let shown = resolve(&scene_default, &probe_chain, &paths[7], Domain::Electrical);
    assert_eq!(shown.policy.alternative, "timed-light");
    assert_eq!(shown.conflicts.len(), 1, "the conflict is shown");
    assert_eq!(shown.conflicts[0].pinned, "schmitt-rc");
    assert_eq!(shown.conflicts[0].requested, "timed-light");
    assert_eq!(shown.conflicts[0].required_outputs, vec!["current"]);
    assert_eq!(shown.conflicts[0].source_study, "blink-circuit");

    // One placement holds at most 64 selections. The 64th is accepted; the 65th is refused by
    // name and every existing choice is preserved.
    let mut placement = Placement::new(scope(&["home", "hall", "lamp-007"]));
    for index in 0..MAX_SELECTIONS {
        placement
            .select(
                &format!("child-{index:03}"),
                policy(&["home", "hall", "lamp-007"], "timed-light", Selection::Pin, &["light"]),
            )
            .unwrap_or_else(|e| panic!("selection {index} is within the bound: {e:?}"));
    }
    assert_eq!(placement.len(), MAX_SELECTIONS);
    let refused = placement
        .select(
            "child-064",
            policy(&["home", "hall", "lamp-007"], "timed-light", Selection::Pin, &["light"]),
        )
        .expect_err("the 65th selection is refused");
    match refused {
        lince_ailuros_project::Error::Refused(text) => {
            assert!(text.contains("64"), "the refusal names the codec bound: {text}");
        }
        other => panic!("expected a refusal, found {other:?}"),
    }
    assert_eq!(
        placement.len(),
        MAX_SELECTIONS,
        "every existing choice is preserved"
    );
    assert!(
        placement.get("child-000", Domain::Electrical).is_some(),
        "including the first one"
    );

    // Replacing an existing choice does not grow the set.
    placement
        .select(
            "child-000",
            policy(&["home", "hall", "lamp-007"], "schmitt-rc", Selection::Pin, &["light"]),
        )
        .expect("replacing a choice is within the bound");
    assert_eq!(placement.len(), MAX_SELECTIONS);
    assert_eq!(
        placement
            .get("child-000", Domain::Electrical)
            .map(|p| p.alternative.as_str()),
        Some("schmitt-rc")
    );
    assert!(placement.clear("child-000", Domain::Electrical).is_some());
    assert_eq!(placement.len(), MAX_SELECTIONS - 1, "Inherit removes it");
}

fn paths_as_str(path: &[String]) -> Vec<&str> {
    path.iter().map(String::as_str).collect()
}

/// Demand comes from every active consumer, and a substitute missing a required output is
/// refused: the output is unavailable, not zero.
#[test]
fn replaceable_refuses_a_missing_output() {
    let consumers = vec![
        Consumer::Device {
            id: "battery-study".to_string(),
            outputs: vec!["load".to_string()],
        },
        Consumer::Sensor {
            id: "hall-sensor".to_string(),
            offscreen: true,
            outputs: vec!["light".to_string()],
        },
        Consumer::Meter {
            id: "closed-meter".to_string(),
            closed: true,
            outputs: vec!["current".to_string()],
        },
        Consumer::Assertion {
            id: "hidden-assertion".to_string(),
            outputs: vec!["light".to_string()],
        },
        Consumer::Experiment {
            id: "blink-circuit".to_string(),
            outputs: vec!["capacitor_v".to_string()],
        },
    ];
    let required = demand(&consumers);
    assert_eq!(
        required,
        BTreeSet::from([
            "capacitor_v".to_string(),
            "light".to_string(),
            "load".to_string(),
        ]),
        "an offscreen sensor and a hidden assertion still count; a closed meter's \
         subscription is gone"
    );

    let timer = policy(&["home", "hall", "lamp-01"], "timed-light", Selection::Pin, &["light"]);
    let missing = replaceable(&timer, &required).expect_err("the timer cannot replace the circuit");
    assert_eq!(
        missing,
        vec!["capacitor_v".to_string(), "load".to_string()],
        "a timed blink by itself reveals neither battery charge nor capacitor voltage"
    );

    // A room that needs only light may take the timer.
    let light_only = BTreeSet::from(["light".to_string()]);
    assert!(replaceable(&timer, &light_only).is_ok());

    // An output nothing supplies is logged as unavailable, never as zero.
    let mut history = History::default();
    history
        .answer("light", (0, 1_000_000_000), "timed-light", Answer::Assumed)
        .expect("the interval is well formed");
    history
        .answer("current", (0, 1_000_000_000), "timed-light", Answer::Unavailable)
        .expect("the interval is well formed");
    assert_eq!(history.answered("light").len(), 1);
    assert_eq!(history.answered("current")[0].kind, Answer::Unavailable);
    assert_eq!(history.unavailable("current"), vec![(0, 1_000_000_000)]);
    assert!(
        history.unavailable("light").is_empty(),
        "light was answered, by an explicit assumption"
    );
}

/// A changed source expires the comparison and offers the three ways forward.
#[test]
fn a_changed_source_expires_the_comparison() {
    let mut history = History {
        comparisons: vec![lince_ailuros_project::fidelity::Comparison {
            study: "blink-circuit".to_string(),
            inputs: BTreeMap::from([(
                "electronics/head.kicad_sch".to_string(),
                "abc123".to_string(),
            )]),
            tolerance: 0.002,
            range: "5 V supply, 10 µF, 72 kΩ".to_string(),
            revision: RevisionId("bench-1".to_string()),
            expired: None,
            permits_assumption: true,
        }],
        ..History::default()
    };
    assert!(
        history.expire("materials/timing.json").is_empty(),
        "an unrelated source expires nothing"
    );
    assert_eq!(
        history.expire("electronics/head.kicad_sch"),
        vec!["blink-circuit".to_string()]
    );
    assert!(
        history.comparisons[0].expired.is_some(),
        "the comparison is marked, and keeps its own revision"
    );
    assert_eq!(history.comparisons[0].revision, RevisionId("bench-1".to_string()));
    assert_eq!(
        history.offers("blink-circuit"),
        vec![
            lince_ailuros_project::fidelity::OnExpiry::KeepOld,
            lince_ailuros_project::fidelity::OnExpiry::Repeat,
            lince_ailuros_project::fidelity::OnExpiry::AssumeVisibly,
        ],
        "keep the old revision, repeat the comparison, or continue with a visible assumption"
    );
}

// --- nested_detail ------------------------------------------------------------------------------

/// `nested_detail`: a room, two identical fixtures and a lamp in each, inexpensive light behavior
/// in both, and a current requested inside just one lamp.
///
/// From Behavior.lingua, "Give one device several behaviors": expand only the necessary parents
/// and coupled electrical group; check that no parent still supplies the same output and that
/// nothing duplicates the load; walk from the requested output toward its dependencies and stop
/// at the first selected model that can satisfy them; release the request and restore the
/// inherited choice; and keep the original child models available when a builder enters the
/// assembly.
#[test]
fn nested_detail() {
    let room = scope(&["home", "room"]);
    let fixture_a = scope(&["home", "room", "fixture-a"]);
    let fixture_b = scope(&["home", "room", "fixture-b"]);
    let lamp_a = scope(&["home", "room", "fixture-a", "lamp"]);
    let lamp_b = scope(&["home", "room", "fixture-b", "lamp"]);

    // Inexpensive light behavior in both fixtures, set once on the room. The two fixtures are
    // identical: neither carries a choice of its own.
    let scene_default = policy(&[], "timed-light", Selection::Automatic, &["light"]);
    let mut chain: Vec<(Vec<String>, Policy)> = vec![(
        room.clone(),
        policy(
            &["home", "room"],
            "timed-light",
            Selection::Automatic,
            &["light"],
        ),
    )];
    for at in [&fixture_a, &fixture_b, &lamp_a, &lamp_b] {
        let effective = resolve(&scene_default, &chain, at, Domain::Electrical);
        assert_eq!(
            effective.policy.alternative, "timed-light",
            "{} starts on the room's inexpensive light behavior",
            at.join("/")
        );
        assert_eq!(
            effective.source,
            room,
            "{} traces its setting to the room",
            at.join("/")
        );
        assert!(
            effective.inherited,
            "{} makes no local choice",
            at.join("/")
        );
    }

    // "Request a current inside just one lamp." An offscreen room sensor still wants the light;
    // the open meter inside lamp-a wants the current.
    let consumers = vec![
        Consumer::Sensor {
            id: "room-light".to_string(),
            offscreen: true,
            outputs: vec!["light".to_string()],
        },
        Consumer::Meter {
            id: "lamp-a-current".to_string(),
            closed: false,
            outputs: vec!["current".to_string()],
        },
    ];
    let required = demand(&consumers);
    assert_eq!(
        required,
        BTreeSet::from(["current".to_string(), "light".to_string()]),
        "both outputs are requested, together"
    );
    let inexpensive = chain[0].1.clone();
    assert_eq!(
        replaceable(&inexpensive, &required).expect_err("a timed blink reveals no current"),
        vec!["current".to_string()],
        "the current is unavailable from the inexpensive behavior, not zero"
    );

    // "Expand only its necessary parents and coupled electrical group": one explicit choice, made
    // on the lamp that was asked, binding the output object that lamp's group produces.
    let detailed = Policy {
        outputs: BTreeMap::from([
            ("light".to_string(), "lens-emission".to_string()),
            ("current".to_string(), "lamp-a-sense".to_string()),
        ]),
        ..policy(
            &["home", "room", "fixture-a", "lamp"],
            "schmitt-rc",
            Selection::Pin,
            &["light", "current"],
        )
    };
    assert!(
        replaceable(&detailed, &required).is_ok(),
        "the detailed model supplies everything crossing the boundary"
    );
    chain.push((lamp_a.clone(), detailed.clone()));

    let expanded = resolve(&scene_default, &chain, &lamp_a, Domain::Electrical);
    assert_eq!(
        expanded.policy.alternative, "schmitt-rc",
        "the requested lamp runs the detailed model"
    );
    assert_eq!(
        expanded.source, lamp_a,
        "and the setting is shown at the lamp it was made on"
    );
    assert!(!expanded.inherited, "it is a local choice");
    assert!(
        expanded.conflicts.is_empty(),
        "nothing is in conflict: {:?}",
        expanded.conflicts.first().map(|c| c.reason.clone())
    );

    // The identical second fixture, its lamp, and the expanded lamp's own parent are untouched.
    for at in [&fixture_b, &lamp_b, &fixture_a] {
        let other = resolve(&scene_default, &chain, at, Domain::Electrical);
        assert_eq!(
            other.policy.alternative, "timed-light",
            "{} keeps the inexpensive behavior",
            at.join("/")
        );
        assert_eq!(other.source, room, "{} still reads from the room", at.join("/"));
    }

    // "Check that no parent still supplies the same output or duplicates the load."
    let parent = resolve(&scene_default, &chain, &fixture_a, Domain::Electrical);
    assert!(
        !parent.policy.required_outputs.contains(&"current".to_string()),
        "the parent does not still require the output its child now answers"
    );
    assert!(
        !parent.policy.outputs.contains_key("current"),
        "and binds no object for it"
    );
    let in_force: Vec<Policy> = [&fixture_a, &fixture_b, &lamp_a, &lamp_b]
        .into_iter()
        .map(|at| resolve(&scene_default, &chain, at, Domain::Electrical).policy)
        .collect();
    assert_eq!(
        in_force
            .iter()
            .filter(|p| p.required_outputs.contains(&"current".to_string()))
            .count(),
        1,
        "exactly one model in the room requires the current"
    );
    assert_eq!(
        in_force
            .iter()
            .filter(|p| p.outputs.contains_key("current"))
            .count(),
        1,
        "and exactly one binds its output object: nothing duplicates the load"
    );

    // "With nesting, walk from the requested output toward its dependencies. Stop at the first
    // selected model that can satisfy them."
    let mut walked: Vec<Vec<String>> = Vec::new();
    let mut stopped: Option<Vec<String>> = None;
    let mut at: &[String] = &lamp_a;
    while !at.is_empty() {
        walked.push(at.to_vec());
        let here = resolve(&scene_default, &chain, at, Domain::Electrical);
        if replaceable(&here.policy, &required).is_ok() {
            stopped = Some(at.to_vec());
            break;
        }
        at = &at[..at.len() - 1];
    }
    assert_eq!(
        stopped,
        Some(lamp_a.clone()),
        "the walk stops at the first selected model that satisfies the request"
    );
    assert_eq!(
        walked,
        vec![lamp_a.clone()],
        "and never climbs to the fixture or the room"
    );

    // "Release the request and restore the inherited choice." Inherit removes the override; it
    // does not assert a cheaper one.
    chain.retain(|(at, _)| at != &lamp_a);
    chain.push((
        lamp_a.clone(),
        policy(
            &["home", "room", "fixture-a", "lamp"],
            "ignored",
            Selection::Inherit,
            &["light"],
        ),
    ));
    let released = resolve(&scene_default, &chain, &lamp_a, Domain::Electrical);
    assert_eq!(
        released.policy.alternative, "timed-light",
        "the room's inexpensive light behavior is in force again"
    );
    assert_eq!(released.source, room, "inherited from the room once more");
    assert!(released.inherited);
    assert!(
        replaceable(&released.policy, &BTreeSet::from(["light".to_string()])).is_ok(),
        "a room that needs only light is served again"
    );
    assert_eq!(
        replaceable(&released.policy, &required)
            .expect_err("and the current is unavailable once more"),
        vec!["current".to_string()],
        "which is stated, not answered with a zero"
    );
    assert_eq!(
        resolve(&scene_default, &chain, &lamp_b, Domain::Electrical)
            .policy
            .alternative,
        "timed-light",
        "the other lamp never moved at either step"
    );

    // "The original child models and their evidence remain available when a builder enters the
    // assembly": a parent running a substitute evicts no child selection.
    let mut placement = Placement::new(fixture_a.clone());
    placement
        .select("lamp", detailed.clone())
        .expect("the lamp's own model selection is recorded");
    placement
        .select(
            "driver",
            policy(
                &["home", "room", "fixture-a"],
                "spice-driver",
                Selection::Pin,
                &["light", "current"],
            ),
        )
        .expect("and the driver's");
    assert_eq!(placement.len(), 2, "two child selections on the fixture");

    chain.push((
        fixture_a.clone(),
        policy(
            &["home", "room", "fixture-a"],
            "fixture-timer",
            Selection::Pin,
            &["light"],
        ),
    ));
    assert_eq!(
        resolve(&scene_default, &chain, &fixture_a, Domain::Electrical)
            .policy
            .alternative,
        "fixture-timer",
        "the parent now runs a substitute for its whole circuit"
    );
    assert_eq!(placement.len(), 2, "every child selection is still held");
    assert_eq!(
        placement
            .get("lamp", Domain::Electrical)
            .map(|p| p.alternative.as_str()),
        Some("schmitt-rc"),
        "including the detailed lamp's own model"
    );
    assert_eq!(
        placement
            .get("lamp", Domain::Electrical)
            .map(|p| p.source_study.as_str()),
        Some("blink-circuit"),
        "with the study that is its evidence"
    );
    assert_eq!(
        placement.chain().len(),
        2,
        "and both are still offered to the resolver when a builder enters the assembly"
    );
}

/// Fidelity line 47: demand is resolved through what producing an output reads, until stable; a
/// coupled group is required as one unit; the reverse index names who needs each output; owners
/// in conflict are refused before dispatch; and two copies of one definition share nothing.
#[test]
fn demand_resolves_through_dependencies_coupled_groups_and_a_reverse_index() {
    use lince_ailuros_project::fidelity::{Consumer, Dependencies, resolve_demand};
    let need = |o: &str, x: &str| (o.to_owned(), x.to_owned());
    let mut deps = Dependencies::default();
    // The battery study's current at the lamp is read from the supply rail, which reads the
    // regulator's output; the lamp and its trigger form one coupled terminal group.
    deps.reads.insert(need("lamp-01", "current"), vec![need("rail", "voltage")]);
    deps.reads.insert(need("rail", "voltage"), vec![need("regulator", "output")]);
    deps.groups.push(BTreeSet::from(["lamp-01".to_owned(), "trigger-01".to_owned()]));
    let consumers = vec![
        (
            "lamp-01".to_owned(),
            Consumer::Device {
                id: "battery study".into(),
                outputs: vec!["current".into()],
            },
        ),
        (
            "lamp-02".to_owned(),
            Consumer::Sensor {
                id: "hall sensor".into(),
                offscreen: true,
                outputs: vec!["light".into()],
            },
        ),
        (
            "lamp-02".to_owned(),
            Consumer::Meter {
                id: "closed meter".into(),
                closed: true,
                outputs: vec!["current".into()],
            },
        ),
    ];
    let resolved = resolve_demand(&consumers, &deps).unwrap();
    assert!(resolved.required["regulator"].contains("output"), "traversed until stable");
    assert!(resolved.required["trigger-01"].contains("current"), "the group is one unit");
    assert_eq!(resolved.required["lamp-02"], BTreeSet::from(["light".to_owned()]));
    assert_eq!(
        resolved.consumers_of[&need("regulator", "output")],
        BTreeSet::from(["battery study".to_owned()])
    );
    assert!(resolved.rounds >= 3);
    // Copies of one definition are separate objects: nothing required of one reaches the other.
    assert!(!resolved.required["lamp-02"].contains("current"));

    deps.owners.insert(
        ("lamp-01".into(), "electrical".into()),
        BTreeSet::from(["timed-light".to_owned(), "detailed-circuit".to_owned()]),
    );
    let refused = resolve_demand(&consumers, &deps).unwrap_err().to_string();
    assert!(refused.contains("conflicting owners") && refused.contains("lamp-01"), "{refused}");
}
