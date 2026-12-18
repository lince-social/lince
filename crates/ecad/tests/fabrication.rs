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
/// copper on two lands, and every delivery carries both: the second under its own pad name and
/// on the terminal's net, in the copper, the mask, the test records and the IPC-2581 document.
#[test]
fn a_terminal_with_a_second_contact_is_delivered_by_every_format() {
    use lince_ecad::{
        Contact, Land, LayerSet,
        fabrication_review::{ReadLimits, compare, readback_ipc2581},
        routing::Layers,
    };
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
    let files = export(&doc, doc.revision()).expect("both lands are delivered");
    // U4 sits unturned at (34, 18) mm: its own land there, the exposed pad 3 mm further down the
    // board's y at (34, 21) mm, both written y up and both unconnected.
    for (pin, at) in [
        ("1", "X34000000Y-18000000D03*"),
        ("EP", "X34000000Y-21000000D03*"),
    ] {
        let flash = format!("%TO.N,N/C*%\n%TO.P,U4,{pin}*%\n{at}\n");
        assert!(files["top.gbr"].contains(&flash), "{flash} on the front");
        assert!(
            !files["bottom.gbr"].contains(&format!("%TO.P,U4,{pin}*%")),
            "U4.{pin} is a front land only"
        );
        assert!(
            files["mask-top.gbr"].contains(at),
            "the front mask opens over U4.{pin}"
        );
    }
    // The second contact's own test record: a 2 by 1 mm surface land probed from the front.
    let netlist = &files["netlist.d356"];
    let record = "327N/C              U4    -EP         A01X+034000Y-021000X2000Y1000R000 S0";
    assert!(
        netlist.lines().any(|l| l == record),
        "{record} in\n{netlist}"
    );
    let nets = read_netlist(netlist).expect("the records read back");
    assert_eq!(nets[&("U4".to_string(), "EP".to_string())], "N/C");
    compare(&doc, &files).expect("the independent reader finds both lands");

    let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided())
        .expect("so does the IPC-2581 document");
    assert!(
        xml.contains("<PinRef componentRef=\"U4\" pin=\"EP\"/>"),
        "{xml}"
    );
    let back = readback_ipc2581(&xml, ReadLimits::default()).expect("the document reads back");
    assert!(
        back.pads
            .contains(&("U4.EP".to_string(), [34_000_000, -21_000_000], 0)),
        "{:?}",
        back.pads
    );
}

/// `G_Test`: a ground function on symbol pins 3 and 5, and a shield lug on pin 1.
const G_SYMBOL: &str = r#"(kicad_symbol_lib (version 20260206) (generator "lince")
  (symbol "G_Test"
    (symbol "G_Test_1_1"
      (pin passive line (at 0 5.08 0) (length 2.54) (name "SH") (number "1"))
      (pin power_in line (at 0 0 0) (length 2.54) (name "GND") (number "3"))
      (pin power_in line (at 0 2.54 0) (length 2.54) (name "GND") (number "5")))))"#;

/// Its package: the ground on surface pads 3 and 5 and on the exposed pad `EP`, which states
/// copper and mask but no paste; the shield lug on plated holes 1 and 6.
const G_FOOTPRINT: &str = r#"(footprint "G_Test"
  (version 20260206)
  (generator "lince")
  (layer "F.Cu")
  (attr smd)
  (pad "1" thru_hole circle (at -3 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask"))
  (pad "3" smd rect (at 1.5 1) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "5" smd rect (at 1.5 -1) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "6" thru_hole circle (at -3 3) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask"))
  (pad "EP" smd rect (at 0 0) (size 1.6 2) (layers "F.Cu" "F.Mask")))"#;

fn mapping(
    terminal: lince_ecad::Id,
    pins: &[&str],
    pads: &[&str],
    role: lince_ecad::Role,
) -> lince_ecad::library::Mapping {
    lince_ecad::library::Mapping {
        terminal,
        pins: pins.iter().map(|p| p.to_string()).collect(),
        pads: pads.iter().map(|p| p.to_string()).collect(),
        role,
        required: true,
        model_pin: None,
        unused: false,
        unit: None,
    }
}

/// The divider card with `G_Test` imported through its manifest and placed as U4, unturned on
/// the front at (34, 18) mm: terminal 1 joins pads 3, 5 and `EP` on a net `GND` of its own,
/// terminal 2 joins lugs 1 and 6 on `SHIELD`.
fn with_grounded_part() -> Document {
    use lince_ecad::{
        Instance, Net, Role,
        library::{Manifest, import},
        prototype::divider_board,
    };
    use std::collections::BTreeSet;
    let manifest = Manifest {
        library: "Ailuros".into(),
        revision: "1".into(),
        symbol: "G_Test".into(),
        footprint: "G_Test".into(),
        license: "CC-BY-4.0".into(),
        mappings: vec![
            mapping(1, &["3", "5"], &["3", "5", "EP"], Role::Supply),
            mapping(2, &["1"], &["1", "6"], Role::Passive),
        ],
    };
    let part = import(&manifest, G_SYMBOL, G_FOOTPRINT).expect("G_Test imports");
    assert_eq!(part.terminals[&1].pads(), ["3", "5", "EP"]);
    assert!(
        part.terminals[&1].extra[1].layers.paste.is_empty(),
        "the exposed pad states no paste"
    );
    assert_eq!(part.terminals[&2].pads(), ["1", "6"]);
    let mut doc = divider_board().expect("the accepted card");
    let revision = doc.revision();
    doc.edit(revision, |d| {
        d.parts.insert(9, part);
        d.instances.insert(
            4,
            Instance::placed(9, 1, "U4".into(), [0, 0], [34_000_000, 18_000_000]),
        );
        let net = |name: &str, terminal| Net {
            name: name.into(),
            pins: BTreeSet::from([Pin {
                instance: 4,
                terminal,
            }]),
        };
        d.nets.insert(4, net("GND", 1));
        d.nets.insert(5, net("SHIELD", 2));
        Ok(())
    })
    .expect("U4 is placed with both functions on their nets");
    doc
}

/// The D-code an artwork defines `definition` under, as `D<n>`.
fn tool(artwork: &str, definition: &str) -> String {
    let line = artwork
        .lines()
        .find(|l| l.starts_with("%ADD") && l.ends_with(&format!("{definition}*%")))
        .unwrap_or_else(|| panic!("no aperture {definition} in\n{artwork}"));
    format!("D{}", &line[4..line.len() - definition.len() - 2])
}

/// Every package contact of every terminal reaches every output: a ground joining pads 3 and 5
/// and the exposed pad `EP`, and a shield lug repeated on a second plated hole. Every value below
/// is worked out by hand from the footprint: U4 is unturned at (34, 18) mm, so a pad stands at
/// that point plus its footprint position, and every format writes it y up.
#[test]
fn an_exposed_pad_and_a_repeated_ground_reach_every_output() {
    use lince_ecad::{
        fabrication_review::{ReadLimits, blocks_release, compare, readback_ipc2581},
        routing::Layers,
    };
    use std::collections::BTreeSet;
    let doc = with_grounded_part();
    let files = export(&doc, doc.revision()).expect("every contact is delivered");

    // Copper. EP at (34, 18) mm is flashed on the front with its own 1.6 by 2 mm rectangle and
    // the ground's net; pads 3 and 5 at (35.5, 19) and (35.5, 17) mm beside it.
    let top = &files["top.gbr"];
    let ep = tool(top, "R,1.600000X2.000000");
    let flash = format!("{ep}*\n%TO.N,GND*%\n%TO.P,U4,EP*%\nX34000000Y-18000000D03*\n");
    assert!(top.contains(&flash), "{flash} in\n{top}");
    for (pin, at) in [
        ("3", "X35500000Y-19000000D03*"),
        ("5", "X35500000Y-17000000D03*"),
    ] {
        let flash = format!("%TO.N,GND*%\n%TO.P,U4,{pin}*%\n{at}\n");
        assert!(top.contains(&flash), "{flash} on the front");
    }
    // A surface land is front copper only; the lugs at (31, 18) and (31, 21) mm pass through.
    for pin in ["3", "5", "EP"] {
        assert!(
            !files["bottom.gbr"].contains(&format!("%TO.P,U4,{pin}*%")),
            "U4.{pin} is a front land only"
        );
    }
    for (pin, at) in [
        ("1", "X31000000Y-18000000D03*"),
        ("6", "X31000000Y-21000000D03*"),
    ] {
        for artwork in ["top.gbr", "bottom.gbr"] {
            let flash = format!("%TO.N,SHIELD*%\n%TO.P,U4,{pin}*%\n{at}\n");
            assert!(files[artwork].contains(&flash), "{flash} on {artwork}");
        }
    }

    // Mask. EP states F.Mask, so the front mask opens over it with the same rectangle, and the
    // back mask does not.
    let mask = &files["mask-top.gbr"];
    let opening = format!(
        "{}*\nX34000000Y-18000000D03*\n",
        tool(mask, "R,1.600000X2.000000")
    );
    assert!(mask.contains(&opening), "{opening} in\n{mask}");
    assert!(!files["mask-bottom.gbr"].contains("X34000000Y-18000000D03*"));
    // Paste. EP states none, and this profile writes no paste artwork for any land.
    assert!(
        files.keys().all(|name| !name.contains("paste")),
        "{:?}",
        files.keys()
    );

    // IPC-D-356A. One record per contact, every ground contact on GND: surface lands (327)
    // probed from the front (A01) at their own centres, sized by their own lands; the lugs as
    // 1 mm plated holes (317, D1000P) probed from either face (A00), sized 1.7 mm round.
    let netlist = &files["netlist.d356"];
    for record in [
        "327GND              U4    -3          A01X+035500Y-019000X0600Y0400R000 S0",
        "327GND              U4    -5          A01X+035500Y-017000X0600Y0400R000 S0",
        "327GND              U4    -EP         A01X+034000Y-018000X1600Y2000R000 S0",
        "317SHIELD           U4    -1    D1000PA00X+031000Y-018000X1700Y0000R000 S0",
        "317SHIELD           U4    -6    D1000PA00X+031000Y-021000X1700Y0000R000 S0",
    ] {
        assert!(
            netlist.lines().any(|l| l == record),
            "{record} in\n{netlist}"
        );
    }
    let nets = read_netlist(netlist).expect("the records read back");
    for (pin, net) in [
        ("3", "GND"),
        ("5", "GND"),
        ("EP", "GND"),
        ("1", "SHIELD"),
        ("6", "SHIELD"),
    ] {
        assert_eq!(nets[&("U4".to_string(), pin.to_string())], net, "U4.{pin}");
    }

    // Drill. The repeated lug is drilled with the 1 mm tool beside the first.
    let drill = &files["plated.xnc"];
    let header = drill
        .lines()
        .find(|l| l.starts_with('T') && l.ends_with("C1.000000"))
        .expect("a 1 mm tool");
    let hits = drill
        .split(&format!("\n{}\n", &header[..header.find('C').unwrap()]))
        .nth(1)
        .expect("the 1 mm hits");
    for hit in ["X31.000000Y-18.000000\n", "X31.000000Y-21.000000\n"] {
        assert!(hits.contains(hit), "{hit} in\n{drill}");
    }

    // The independent review finds every land, hole and mask opening it expects: the divider's
    // three packages, four holes, seven terminals and three nets, plus U4, its two lugs, its two
    // terminals and GND and SHIELD; ten mask openings plus five on the front and two on the back.
    let review = compare(&doc, &files).expect("the delivery reviews with every contact");
    assert_eq!(
        (review.packages, review.holes, review.terminals, review.nets),
        (4, 6, 9, 5)
    );
    assert_eq!(review.mask_openings, 17);

    // IPC-2581. Each contact is a pad of its own with its own name, the lug's hole a hole of its
    // own, and the release review neither misses a pad nor finds the ground split.
    let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided())
        .expect("the IPC-2581C delivery");
    assert!(
        xml.contains("<Hole name=\"U4.6\" diameter=\"1\" platingStatus=\"PLATED\" plusTol=\"0\" minusTol=\"0\" x=\"31\" y=\"-21\"/>"),
        "{xml}"
    );
    let back = readback_ipc2581(&xml, ReadLimits::default()).expect("the delivery reads back");
    for pad in [
        ("U4.EP", [34_000_000, -18_000_000], 0),
        ("U4.5", [35_500_000, -17_000_000], 0),
        ("U4.6", [31_000_000, -21_000_000], 1),
    ] {
        assert!(
            back.pads.contains(&(pad.0.to_string(), pad.1, pad.2)),
            "{pad:?} in {:?}",
            back.pads
        );
    }
    assert_eq!(
        back.nets["GND"],
        BTreeSet::from(["U4.3", "U4.5", "U4.EP"].map(String::from))
    );
    assert_eq!(
        blocks_release(&back, &doc, true, "sha", "sha"),
        vec![],
        "no pad is missing and no ground is split"
    );
}
