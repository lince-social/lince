//! Two copies reached from their native sheet paths, right through the
//! prototype and a clean package reopen. Every change uses an editor command.
use super::*;
use crate::driver::ailuros_project::{
    bench::{
        self,
        cables::{self as harness, route},
        samples, wires,
    },
    placement_keys, placements,
};
use lince_ailuros_package::{Limits, read::Archive, write::Expectation};
use lince_ailuros_project::{
    bench::{Command, Tip},
    bindings::{self, Binding},
    cables::{self, Cables},
    connectors::{
        self, Adapter, Change, Connector, Envelope, Evidence, Exact, Frame, Gender, Interior,
    },
    objects::{Discipline, Link},
    service,
};
use lince_scene::{
    doc::Decimal,
    ids::{RevisionId, SlotId},
};

fn apply(s: &mut Session, change: Edit) {
    let p = s.preview(&change).unwrap();
    assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
    s.apply(p).unwrap();
}
fn alter(s: &mut Session, ids: &mut Identities, action: Action) {
    let p = codec::preview(&circuit::kicad_files(s), action, ids).unwrap();
    let change = edit(s, p).unwrap();
    apply(s, change);
}
fn pair() -> (Session, Identities) {
    let (mut s, mut ids) = samples::divider_with_labels(LabelKind::Local);
    let mount = |name: &str, x, ports: &str| Mount {
        file: "0pod.kicad_sch".into(),
        name: name.into(),
        at: [x, 40_000_000],
        ports: pairs(ports).unwrap(),
    };
    alter(
        &mut s,
        &mut ids,
        Action::Extract(
            mount("left", 160_000_000, "IN=R1.1"),
            ["J1", "R1", "R2"].map(str::to_owned).into(),
            pairs("FB=R1.2").unwrap(),
        ),
    );
    alter(
        &mut s,
        &mut ids,
        Action::Place(mount("right", 210_000_000, "IN=left.IN"), "B".into()),
    );
    (s, ids)
}
fn verify_nets(s: &Session) {
    let p = circuit::sheet(s).unwrap();
    let group = |name: &str| p.graph().group_of(p.terminal(name).unwrap()).unwrap();
    let left = p.terminal("R1.2").unwrap();
    let right = p.terminal("BR1.2").unwrap();
    assert_eq!(left.symbol, right.symbol);
    assert_ne!(left.path, right.path);
    for (terminal, reference) in [(left, "J1.2"), (right, "BJ1.2")] {
        let i = group(reference);
        assert_eq!(p.graph().group_of(terminal), Some(i));
        assert!(p.graph().net_names[&i].contains(&format!("{}/FB", terminal.path)));
    }
    assert_ne!(group("J1.2"), group("BJ1.2"));
    assert_ne!(group("J1.3"), group("BJ1.3"));
    assert_eq!(group("J1.1"), group("BJ1.1"));
    assert_eq!(group("R1.1"), group("BR1.1"));
    assert_eq!(p.intended().len(), 5);
    assert_eq!(p.intended().iter().map(BTreeSet::len).sum::<usize>(), 14);
}

fn port() -> Action {
    Action::Port {
        instance: "left".into(),
        from: "IN".into(),
        to: "POWER".into(),
    }
}

fn selected_terminal(s: &Session, label: &str, file: &str, shared: bool) {
    let sheet = circuit::sheet(s).unwrap();
    let terminal = sheet.terminal(label).unwrap();
    let pin = |number: &str| {
        ObjectRef::new(
            s.project().clone(),
            vec![],
            Discipline::Electronics,
            ObjectKey::SheetPin {
                sheet_path: terminal.path.clone(),
                symbol: terminal.symbol.clone(),
                pin: number.into(),
            },
        )
        .unwrap()
    };
    let chosen = pin(&terminal.number);
    assert_eq!(
        s.sheet_member(&chosen.key),
        Some(format!("electronics/{file}"))
    );
    let resolved = s.resolve(&chosen).unwrap();
    assert_eq!(resolved.object, chosen);
    let peers: Vec<_> = resolved
        .links
        .iter()
        .filter_map(|link| match link {
            Link::To {
                relation: "net",
                object,
            } => Some(super::super::terminal_of(s, object).unwrap()),
            _ => None,
        })
        .collect();
    assert_eq!(peers.len(), 2);
    assert!(peers.iter().all(|p| p.path == terminal.path));
    if !shared {
        let want = if label == "R1.2" { "B4" } else { "B13" };
        assert!(resolved.links.iter().any(|link| matches!(link,
            Link::To { relation: "contact", object } if object.key == (ObjectKey::Contact {hole: want.into()})
        )));
    }
    let mut absolute = chosen.clone();
    if let ObjectKey::SheetPin { sheet_path, .. } = &mut absolute.key {
        *sheet_path = format!("/{}{}", sheet.at("/").unwrap().uuid(), terminal.path);
    }
    assert_eq!(super::super::terminal_of(s, &absolute).unwrap(), *terminal);
    assert_eq!(s.sheet_member(&absolute.key), s.sheet_member(&chosen.key));
    assert_eq!(s.resolve(&absolute).unwrap().object, absolute);
    let found = super::super::selected_symbol(s, Some(&chosen.key));
    if shared {
        assert!(found.unwrap_err().contains("Fork"));
    } else {
        assert_eq!(found.unwrap().0, file);
    }
    assert!(s.resolve(&pin("missing")).is_err());
    assert!(super::super::terminal_of(s, &pin("missing")).is_err());
}

#[test]
fn sheet_instances() {
    let (mut s, mut ids) = pair();
    verify_nets(&s);
    selected_terminal(&s, "BR1.2", "0pod.kicad_sch", true);
    let why = codec::preview(&circuit::kicad_files(&s), port(), &mut ids).unwrap_err();
    assert!(why.contains("Fork"));
    let pin = circuit::sheet(&s)
        .unwrap()
        .terminal("R1.2")
        .unwrap()
        .clone();
    alter(
        &mut s,
        &mut ids,
        Action::Rename("left".into(), "sensor".into()),
    );
    verify_nets(&s);
    let p = circuit::sheet(&s).unwrap();
    assert_eq!(p.terminal("R1.2").unwrap(), &pin);
    let trace = codec::trace(&p, "R1.1").unwrap();
    assert!(trace.contains("sensor") && trace.contains("right"));

    // The child sorts first, and only the right-hand resistor is seated.
    // Duplicating it must avoid R1 and R2 on the left, then place the new
    // symbol in the parent without rewriting the shared drawing.
    samples::seat_at(&mut s, &mut ids, "BR1", "B1").unwrap();
    let (layout, contacts) = circuit::bench(&s).unwrap().unwrap();
    let before = s.bytes_of("electronics/0pod.kicad_sch").unwrap().to_vec();
    let duplicate =
        wires::plan_duplicate(&s, &layout, &contacts, "B1:B4", "C10", &mut ids).unwrap();
    apply(&mut s, duplicate.edit);
    let updated = circuit::sheet(&s).unwrap();
    assert_eq!(updated.terminal("R3.2").unwrap().path, "/");
    assert_eq!(
        updated.terminal("BR1.2").unwrap(),
        p.terminal("BR1.2").unwrap()
    );
    assert_eq!(s.bytes_of("electronics/0pod.kicad_sch").unwrap(), before);
    let (_, contacts) = circuit::bench(&s).unwrap().unwrap();
    assert_eq!(contacts.socket_of("R3", "2"), Some("C13"));
}

fn placed(s: &mut Session, name: &str) -> (RevisionId, SlotId) {
    let project = s.project().clone();
    let (design, mut slots) = placements::place_in(s, &project, None, name, 1).unwrap();
    let ObjectKey::Definition(id) = design.key else {
        panic!()
    };
    let ObjectKey::Placement(slot) = slots.remove(0).key else {
        panic!()
    };
    (id, slot)
}

fn install_adapter(s: &mut Session) -> SlotId {
    let (design, slot) = placed(s, "Keyed breakout");
    let evidence = Evidence {
        source: "Measured adapter".into(),
        revision: 1,
    };
    let mm = |mantissa| Exact(Decimal { mantissa, scale: 3 });
    let face = |name: &str, gender, pins: &str| {
        Edit::Connector(Change::Define(Connector {
            design,
            name: name.into(),
            gender,
            keyed: true,
            frame: Frame {
                origin: [mm(0); 3],
                turn: [mm(0); 3],
            },
            contacts: connectors::parse_contacts(pins, &evidence).unwrap(),
            mechanics: Default::default(),
            terms: Default::default(),
        }))
    };
    apply(
        s,
        Edit::Batch(vec![
            face(
                "P",
                Gender::Plug,
                "1 VIN supply; 2 RET return; 3 FB signal-in",
            ),
            face(
                "J",
                Gender::Socket,
                "1 VIN supply; 2 FB signal-out; 3 RET return",
            ),
            Edit::Connector(Change::Envelope(Envelope {
                design,
                min: [mm(-5), mm(-5), mm(0)],
                max: [mm(5), mm(5), mm(6)],
                interior: Interior::Unknown,
                evidence: evidence.clone(),
            })),
            Edit::Connector(Change::Adapter(Adapter {
                design,
                host_side: "P".into(),
                candidate_side: "J".into(),
                mass: connectors::parse_limits("mass=12 g range=11..13", &evidence)
                    .unwrap()
                    .remove(0),
                losses: vec![],
                delay: None,
                failure_modes: vec!["contact wear".into()],
            })),
        ]),
    );
    slot
}
fn route_cable(s: &mut Session) {
    let slot = install_adapter(s);
    for face in ["J", "P"] {
        let cable = harness::author_in(
            s,
            [
                "H1",
                face,
                "left",
                "J1",
                "100",
                "no",
                "1:R1.1>J1.1; 2:R2.2>J1.3 return 1; 3:R1.2>J1.2",
            ],
        )
        .unwrap();
        apply(
            s,
            Edit::Source {
                path: cables::PATH.into(),
                bytes: cable.write().unwrap(),
            },
        );
        let plan = route::plan(s, "H1", slot);
        if face == "J" {
            assert!(plan.is_err());
        } else {
            apply(s, plan.unwrap());
        }
    }
}

fn binding(s: &Session, label: &str) -> (String, String) {
    let sheet = circuit::sheet(s).unwrap();
    let desired = sheet.terminal(label).unwrap();
    s.sources()
        .iter()
        .find_map(|(path, f)| {
            if path != bindings::ONE_PATH && !path.starts_with(bindings::DIR_PATH) {
                return None;
            }
            let b = Binding::read(&f.bytes).ok()?;
            (b.sheet_pin().as_ref() == Some(desired)).then(|| (path.clone(), b.occurrence))
        })
        .unwrap()
}
const RESULT: &str = "experiments/right-divider.tsv";

fn keep_right(s: &mut Session) -> SlotId {
    let (_, slot) = placed(s, "Right header");
    let (_, occ) = binding(s, "BJ1.1");
    assert_ne!(binding(s, "J1.1").1, occ);
    let name = placement_keys::named(s.scene(), slot, &occ).unwrap();
    apply(s, Edit::Scene(name));
    apply(
        s,
        Edit::Service {
            slot,
            at: 17,
            action: service::Action::Fit("right-82".into()),
        },
    );
    let r: serde_json::Value = serde_json::from_slice(s.bytes_of(samples::MODEL).unwrap()).unwrap();
    let ohms = r["elements"][0]["ohms"]["value"].as_f64().unwrap();
    let v = 5. * ohms / (ohms + ohms);
    let deps = vec![
        samples::MODEL.into(),
        binding(s, "BR1.2").0,
        binding(s, "BR2.1").0,
    ];
    s.stage_derived(
        RESULT,
        format!("BR1.2\t{v} V\n").into_bytes(),
        deps,
        "ideal-divider 1".into(),
    )
    .unwrap();
    slot
}

/// Reconnect two actual jumper ends via a spare socket. Three guarded moves
/// form one edit, so a half-swapped cable cannot be saved by this operation.
fn swap(s: &mut Session) {
    let cables = Cables::read(s.bytes_of(cables::PATH)).unwrap();
    let legs = &cables.routes["H1"].conductors;
    let [a, b] = ["2", "3"].map(|n| legs[n].jumper);
    let (layout, contacts) = circuit::bench(s).unwrap().unwrap();
    let hole = |id| contacts.ends_of(&layout.jumpers[&id].part).unwrap()[1].clone();
    let reconnect = |id, hole| {
        Edit::Bench(Command::Reconnect {
            id,
            tip: Tip::End,
            hole,
        })
    };
    apply(
        s,
        Edit::Batch(vec![
            reconnect(a, "E30".into()),
            reconnect(b, hole(a)),
            reconnect(a, hole(b)),
        ]),
    );
}

fn compare(s: &Session, slot: SlotId, wrong: bool) {
    verify_nets(s);
    selected_terminal(s, "R1.2", "fork.kicad_sch", false);
    selected_terminal(s, "BR1.2", "0pod.kicad_sch", false);
    let built = circuit::bind(s).unwrap();
    let right = built.sheet.terminal("BR1.2").unwrap();
    let left = built.sheet.terminal("R1.2").unwrap();
    assert!(built.realized.as_ref().unwrap().unknown.is_empty());
    let changed: BTreeSet<_> = built
        .divergences
        .iter()
        .map(|d| {
            assert_eq!(d.pin.path, left.path);
            assert_ne!(d.pin.path, right.path);
            built.sheet.label(&d.pin).unwrap()
        })
        .collect();
    let expected = if wrong {
        BTreeSet::from(["J1.2", "J1.3", "R1.2", "R2.1", "R2.2"].map(str::to_owned))
    } else {
        BTreeSet::new()
    };
    assert_eq!(changed, expected);
    let readings = route::comparison(s).unwrap();
    assert_eq!(
        readings.matches("differs").count(),
        if wrong { 2 } else { 0 },
        "{readings}"
    );
    assert!(readings.lines().next().unwrap().ends_with("agrees"));
    assert_eq!(
        readings.matches("agrees").count(),
        if wrong { 1 } else { 3 }
    );
    let (_, c) = circuit::bench(s).unwrap().unwrap();
    for (reference, pin, hole) in [
        ("BJ1", "1", "A10"),
        ("BJ1", "2", "A13"),
        ("BJ1", "3", "A16"),
        ("BR1", "1", "B10"),
        ("BR1", "2", "B13"),
        ("BR2", "1", "C13"),
        ("BR2", "2", "C16"),
    ] {
        assert_eq!(c.socket_of(reference, pin), Some(hole));
    }
    assert_eq!(s.bytes_of(RESULT).unwrap(), b"BR1.2\t2.5 V\n");
    assert!(!s.stale_derivations().contains_key(RESULT));
    assert_eq!(
        s.scene().placements[&slot].key.as_deref(),
        Some(binding(s, "BJ1.1").1.as_str())
    );
    assert_eq!(s.scene().installed_at("right-82"), Some(slot));
    let h = s.scene().history_of("right-82");
    assert_eq!(h.len(), 1);
    assert_eq!((h[0].0, h[0].1.from, h[0].1.to), (slot, 17, None));
}

#[test]
fn sheet_instances_fork() {
    let (mut s, mut ids) = pair();
    for (part, hole) in [
        ("J1", "A18"),
        ("R1", "B1"),
        ("R2", "C4"),
        ("BJ1", "A10"),
        ("BR1", "B10"),
        ("BR2", "C13"),
    ] {
        samples::seat_at(&mut s, &mut ids, part, hole).unwrap();
    }
    let (layout, contacts) = circuit::bench(&s).unwrap().unwrap();
    apply(
        &mut s,
        wires::plan_new(&layout, &contacts, "D1", &[], "D10")
            .unwrap()
            .edit,
    );
    let right = keep_right(&mut s);
    let before = circuit::sheet(&s).unwrap();
    let pin = before.terminal("BR1.2").unwrap().clone();
    let stable = before.at("/").unwrap().sheets()[0].ports[0].uuid.clone();
    alter(
        &mut s,
        &mut ids,
        Action::Fork("left".into(), "fork.kicad_sch".into()),
    );
    alter(&mut s, &mut ids, port());
    let after = circuit::sheet(&s).unwrap();
    assert_eq!(before.intended(), after.intended());
    let parent = after.at("/").unwrap().sheets();
    assert_eq!(parent[0].ports[0].uuid, stable);
    assert_eq!(parent[0].ports[0].name, "POWER");
    assert_eq!(parent[1].ports[0].name, "IN");
    assert_eq!(after.terminal("BR1.2").unwrap(), &pin);
    assert_eq!(
        after.at(&pin.path).unwrap().source().file(),
        "0pod.kicad_sch"
    );
    route_cable(&mut s);
    compare(&s, right, false);
    let drawings = circuit::kicad_files(&s);
    swap(&mut s);
    compare(&s, right, true);
    assert_eq!(circuit::kicad_files(&s), drawings);
    alter(
        &mut s,
        &mut ids,
        Action::Rename("left".into(), "control".into()),
    );
    compare(&s, right, true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Pods.ailuros");
    s.save_revision(&path, Expectation::absent()).unwrap();
    drop(s);
    let mut a = Archive::open_path(&path).unwrap();
    let (mut clean, _) = Session::open(&mut a, Limits::DEFAULT).unwrap();
    clean.install_writer(Discipline::Bench, bench::writer);
    compare(&clean, right, true);
    let reopened = circuit::sheet(&clean).unwrap();
    assert_eq!(reopened.terminal("BR1.2").unwrap(), &pin);
    assert!(
        codec::inventory(&reopened)
            .unwrap()
            .contains("Root/control")
    );
    swap(&mut clean);
    compare(&clean, right, false);
    swap(&mut clean);
    compare(&clean, right, true);
}
