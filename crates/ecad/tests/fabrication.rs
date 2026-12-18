use lince_ecad::{Document, Pin, Side, fabrication::*};
#[test]
fn pcb_export_roundtrip() {
    let d = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    let f = export(&d, 1).unwrap();
    let nets = read_netlist(&f["netlist.d356"]).unwrap();
    for (&id, i) in &d.design().instances {
        for (&t, term) in &d.design().parts[&i.part].terminals {
            let n = d
                .design()
                .select(Pin {
                    instance: id,
                    terminal: t,
                })
                .unwrap()
                .net;
            assert_eq!(
                nets[&(i.label.clone(), term.pin.clone())],
                n.map(|j| d.design().nets[&j].name.as_str())
                    .unwrap_or("N/C")
            );
        }
    }
    // The drill file states y up, as KiCad's does: the hole at (2, 2) mm is drilled at Y-2.
    assert!(f["plated.xnc"].contains("X2.000000Y-2.000000"));
    assert!(f["top.gbr"].contains("%TO.N,VCC*%"));
    assert!(export(&d, 0).is_err());
}

/// `b43` places nothing mirrored, and every one of its terminals is a plated hole through the
/// board, whose copper reaches the whole stack from either face. Nothing a mirror can change
/// reaches this card, so its delivery is byte for byte the one published before a mirrored
/// placement was accounted for anywhere. Both ends of that are asserted: the design, where every
/// land's delivered face equals the face it states, and the artworks, where every land is flashed
/// on those faces and on no other.
#[test]
fn b43_carries_no_mirrored_placement_so_its_delivery_is_unchanged() {
    let doc = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    let d = doc.design();
    assert!(
        d.instances.values().all(|i| !i.mirrored),
        "no occurrence of b43 is mirrored"
    );
    assert_eq!(d.nets.len(), 5, "and it still gives its five nets");
    for (&instance, i) in &d.instances {
        for (&terminal, t) in &d.parts[&i.part].terminals {
            assert!(
                t.hole().through(),
                "{} pin {} is a hole through the board",
                i.label,
                t.pin
            );
            assert_eq!(
                d.pad_side(Pin { instance, terminal }),
                Some(t.layers().side()),
                "and the mirror is the identity on it"
            );
        }
    }
    let files = export(&doc, doc.revision()).unwrap();
    // The flash is found by label and pin, so neither key is needed here.
    for i in d.instances.values() {
        for t in d.parts[&i.part].terminals.values() {
            let flash = format!("%TO.P,{},{}*%", i.label, t.pin);
            let side = t.layers().side();
            let both = t.hole().through() || side == Side::Both;
            assert_eq!(
                files["top.gbr"].contains(&flash),
                both || side == Side::Top,
                "{flash} on the front"
            );
            assert_eq!(
                files["bottom.gbr"].contains(&flash),
                both || side == Side::Bottom,
                "{flash} on the back"
            );
        }
    }
}

#[test]
fn b43_copper_drills_and_assembly_are_independent_of_net_labels() {
    use lince_ecad::fabrication_review::compare;
    let doc = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    let files = export(&doc, doc.revision()).unwrap();
    let review = compare(&doc, &files).unwrap();
    assert_eq!(
        (review.holes, review.packages, review.terminals, review.nets),
        (13, 6, 12, 5)
    );

    // Cut either copper layer without changing TO.N or IPC. Then separately
    // corrupt provenance, via plating, tool size and assembly instructions.
    for (name, from, to, reason) in [
        (
            "top.gbr",
            "X10000000Y-2000000D01",
            "X9000000Y-2000000D01",
            "open copper",
        ),
        (
            "bottom.gbr",
            "X25000000Y-10000000D01",
            "X24000000Y-10000000D01",
            "open copper",
        ),
        ("bottom.gbr", "TO.P,J1,1", "TO.P,J1,2", "incorrect TO.P"),
        ("top.gbr", "TO.N,VCC", "TO.N,GND", "TO.N differs"),
        ("plated.xnc", "X17.000000", "X17.001000", "plated hole"),
        ("plated.xnc", "T2C0.400000", "T2C0.401000", "plated hole"),
        ("bom.csv", "Output_PTH", "Power_PTH", "BOM group"),
        (
            "placement.csv",
            "25.000000",
            "25.001000",
            "placement differs",
        ),
        ("placement.csv", ",0,Top", ",90,Top", "placement differs"),
    ] {
        let mut altered = files.clone();
        altered.insert(name.into(), files[name].replacen(from, to, 1));
        let err = compare(&doc, &altered).err().expect(name);
        assert!(err.contains(reason), "{name}: {err}");
    }
}

#[test]
fn unsupported_last_pad_or_inexact_placement_refuses_the_whole_export() {
    let doc = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    for diameter in [400_000, 10_000_000] {
        let mut design = doc.design().clone();
        let part = design.parts.values_mut().next_back().unwrap();
        part.terminals.values_mut().next_back().unwrap().diameter = diameter;
        let bad = Document::new(2, design).unwrap();
        assert!(
            export(&bad, bad.revision())
                .unwrap_err()
                .contains("unsupported IPC pad")
        );
    }
    let mut design = doc.design().clone();
    design.instances.values_mut().next_back().unwrap().board_at[0] += 1;
    let bad = Document::new(3, design).unwrap();
    assert!(
        export(&bad, bad.revision())
            .unwrap_err()
            .contains("exact IPC")
    );
}

/// The divider card with one more occurrence, `U4` at (34, 18) mm turned `turn_mdeg`: one
/// surface terminal per `(offset, land, land turn)`, every one left unconnected.
fn with_lands(turn_mdeg: i32, lands: &[(lince_ecad::Point, lince_ecad::Land, i32)]) -> Document {
    use lince_ecad::{Instance, LayerSet, Part, Role, Terminal};
    let mut doc = lince_ecad::prototype::divider_board().expect("the accepted card");
    let revision = doc.revision();
    doc.edit(revision, |d| {
        let terminals = lands
            .iter()
            .enumerate()
            .map(|(k, (offset, land, turn))| {
                let number = (k + 1).to_string();
                let terminal = Terminal {
                    label: number.clone(),
                    pin: number.clone(),
                    pad: number.clone(),
                    pins: vec![number],
                    role: Role::Passive,
                    offset: *offset,
                    rotation_mdeg: *turn,
                    diameter: land.min_extent(),
                    side: Side::Top,
                    layers: LayerSet::for_side(&Side::Top),
                    land: land.clone(),
                    ..Terminal::default()
                };
                (k as u64 + 1, terminal)
            })
            .collect();
        d.parts.insert(
            9,
            Part {
                library: "Ailuros".into(),
                version: "1".into(),
                license: "CC-BY-4.0".into(),
                symbol: "Probe".into(),
                footprint: "Probe".into(),
                terminals,
            },
        );
        let mut i = Instance::placed(9, 1, "U4".into(), [0, 0], [34_000_000, 18_000_000]);
        i.rotation_mdeg = turn_mdeg;
        d.instances.insert(4, i);
        Ok(())
    })
    .expect("the occurrence is authored");
    doc
}

/// IPC-D-356 states a test point to 1 µm. A land that the board turns 30° is rarely on whole
/// micrometres, so its point is rounded, as KiCad rounds its own; the export is refused only
/// where rounding changes what the record says: a point carried off the land it tests, or two
/// distinct points stated as one. Each refusal names the pads.
#[test]
fn a_test_point_is_rounded_to_the_micrometre_unless_that_changes_what_it_tests() {
    use lince_ecad::Land;
    let rect = |w: i64, h: i64| Land::Rect { size: [w, h] };

    // 3 mm out along a part turned 30°: (34 + 3 cos 30°, 18 + 3 sin 30°) = (36.598076, 19.5) mm,
    // stated y up at the nearest micrometre.
    let doc = with_lands(30_000, &[([3_000_000, 0], rect(2_000_000, 1_000_000), 0)]);
    let files = export(&doc, doc.revision()).expect("a turned land is delivered");
    let record = files["netlist.d356"]
        .lines()
        .find(|l| l.contains("U4    -1"))
        .expect("U4.1 is tested")
        .to_owned();
    assert!(
        record.contains("X+036598Y-019500"),
        "36.598076 mm rounds to 36598 µm: {record}"
    );

    // A land 1 µm wide turned 45°, its centre 0.45 µm off the grid on both axes the wrong way:
    // the nearest micrometre lies 0.64 µm across a land only 0.5 µm either side of its centre.
    let doc = with_lands(0, &[([450, -450], rect(3_000, 1_000), 45_000)]);
    let why = export(&doc, doc.revision()).expect_err("a probe rounded off its land");
    assert!(
        why.contains("U4.1") && why.contains("off its land"),
        "the refusal names the pad: {why}"
    );
    // The same land on the grid's other side of its centre rounds onto it, and is delivered.
    let doc = with_lands(0, &[([450, 450], rect(3_000, 1_000), 45_000)]);
    export(&doc, doc.revision()).expect("rounding along the land keeps the probe on it");

    // Two lands 0.4 µm apart both round to (34, -18) mm: one point cannot test two pads.
    let dot = Land::Circle { diameter: 1_000 };
    let doc = with_lands(
        0,
        &[([100, 0], dot.clone(), 0), ([-300, 0], dot.clone(), 0)],
    );
    let why = export(&doc, doc.revision()).expect_err("two test points made one");
    assert!(
        why.contains("U4.1") && why.contains("U4.2") && why.contains("same"),
        "the refusal names both pads: {why}"
    );
    // Apart by a whole micrometre they stay two points.
    let doc = with_lands(0, &[([100, 0], dot.clone(), 0), ([-900, 0], dot, 0)]);
    export(&doc, doc.revision()).expect("two points a micrometre apart stay two");
}

/// A terminal that joins two package contacts, as a ground repeated on an exposed pad does, is
/// copper on two lands. Every delivery here states one land per terminal, so both refuse it and
/// name the contact rather than leave its copper off the board.
#[test]
fn a_terminal_with_a_second_contact_is_refused_by_every_delivery() {
    use lince_ecad::{Contact, Land, LayerSet, routing::Layers};
    let pad = Land::Rect {
        size: [2_000_000, 1_000_000],
    };
    let mut doc = with_lands(0, &[([0, 0], pad.clone(), 0)]);
    let revision = doc.revision();
    doc.edit(revision, |d| {
        let t = d.parts.get_mut(&9).unwrap().terminals.get_mut(&1).unwrap();
        t.extra.push(Contact {
            pad: "EP".into(),
            offset: [0, 3_000_000],
            land: pad,
            layers: LayerSet::for_side(&Side::Top),
            ..Contact::default()
        });
        Ok(())
    })
    .expect("the exposed pad joins terminal 1");
    let why = export(&doc, doc.revision()).expect_err("the artwork would miss the exposed pad");
    assert!(
        why.contains("U4 pin 1") && why.contains("EP"),
        "the refusal names the contact: {why}"
    );
    let why = export_ipc2581(&doc, doc.revision(), &Layers::two_sided())
        .expect_err("so would the IPC-2581 document");
    assert!(why.contains("EP"), "the refusal names the contact: {why}");
}
