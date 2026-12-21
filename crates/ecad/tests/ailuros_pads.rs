//! Ailuros 09: typed pad geometry, explicit terminal associations and the schema-2 migration.
use lince_ecad::{
    library::{Manifest, Mapping, import, unmapped},
    prototype::divider_board,
    routing::{View, pick, place_rotated},
    *,
};

/// The Record's `Ailuros.pretty/J1_Test.kicad_mod`: pad 1 is a square, pads 2 and 3 are round,
/// all three are plated through holes on `*.Cu` and `*.Mask`.
const J1_FOOTPRINT: &str = include_str!("fixtures/J1_Test.kicad_mod");

const J1_SYMBOL: &str = include_str!("fixtures/J1_Test.kicad_sym");

/// `Ailuros:R_Test`: two square 1.2 mm surface pads on a 2.54 mm pitch, anchored at pad 1.
const R_FOOTPRINT: &str = r#"(footprint "R_Test"
  (version 20260206)
  (generator "lince")
  (layer "F.Cu")
  (attr smd)
  (pad "1" smd rect (at 0 0) (size 1.2 1.2) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "2" smd rect (at 2.54 0) (size 1.2 1.2) (layers "F.Cu" "F.Mask" "F.Paste")))"#;

const R_SYMBOL: &str = r#"(kicad_symbol_lib (version 20260206) (generator "lince")
  (symbol "R_Test"
    (symbol "R_Test_1_1"
      (pin passive line (at 0 0 0) (length 2.54) (name "A") (number "1"))
      (pin passive line (at 2.54 0 0) (length 2.54) (name "B") (number "2")))))"#;

fn manifest(symbol: &str, footprint: &str, pads: &[(Id, &str, &str)]) -> Manifest {
    Manifest {
        library: "Ailuros".into(),
        revision: "1".into(),
        symbol: symbol.into(),
        footprint: footprint.into(),
        license: "CC-BY-4.0".into(),
        mappings: pads
            .iter()
            .map(|(terminal, pin, pad)| {
                Mapping::one_to_one(*terminal, pin, pad, Role::Passive, true, None)
            })
            .collect(),
    }
}

/// The Record's J1 through the bounded reader: its square first pad and two round pads as typed
/// lands, drills and layer sets, a precise finding for an unmapped contact, and the design
/// reopened with no catalogue. `local_part` itself authors J1 in **New component**
/// (`ailuros_new_component.rs`).
#[test]
fn records_j1_imports_with_typed_pads() {
    let full = manifest("J1_Test", "J1_Test", &[(1, "1", "1"), (2, "2", "2"), (3, "3", "3")]);
    assert_eq!(
        unmapped(&full, J1_SYMBOL, J1_FOOTPRINT).unwrap(),
        vec![],
        "a complete manifest leaves nothing unmapped"
    );
    let part = import(&full, J1_SYMBOL, J1_FOOTPRINT).expect("J1_Test imports");
    assert_eq!(part.terminals.len(), 3);

    // Numbering, sizes, drills and layer sets, each read back from the typed geometry.
    let first = &part.terminals[&1];
    assert_eq!(first.pin, "1");
    assert_eq!(first.pads(), ["1"]);
    assert_eq!(
        first.land(),
        Land::Rect {
            size: [1_800_000, 1_800_000]
        },
        "pad 1 is a square, which a single diameter cannot describe"
    );
    assert_eq!(
        first.hole(),
        Hole::Round {
            diameter: 1_000_000
        }
    );
    assert_eq!(first.drill(), 1_000_000);
    assert_eq!(first.diameter(), 1_800_000, "its inscribed width");
    assert_eq!(first.layers().copper, ["*.Cu"]);
    assert_eq!(first.layers().mask, ["*.Mask"]);
    assert!(first.layers().paste.is_empty());
    assert_eq!(first.side, Side::Both);
    assert_eq!(first.offset, [0, 0]);
    for (id, pin, y) in [(2, "2", 2_540_000), (3, "3", 5_080_000)] {
        let t = &part.terminals[&id];
        assert_eq!(t.pin, pin);
        assert_eq!(
            t.land(),
            Land::Circle {
                diameter: 1_800_000
            }
        );
        assert_eq!(t.drill(), 1_000_000);
        assert_eq!(t.offset, [0, y], "pads 2 and 3 sit on the 2.54 mm pitch");
    }

    // An unmapped contact is a precise finding naming the object and its source location.
    let partial = manifest("J1_Test", "J1_Test", &[(1, "1", "1"), (2, "2", "2")]);
    let findings = unmapped(&partial, J1_SYMBOL, J1_FOOTPRINT).expect("coverage read");
    assert_eq!(findings.len(), 2, "{findings:?}");
    let contact = findings
        .iter()
        .find(|f| f.what == "package contact")
        .expect("the unmapped pad");
    assert_eq!(contact.name, "3");
    assert!(contact.at.starts_with("line "), "{}", contact.at);
    assert!(
        findings
            .iter()
            .any(|f| f.what == "symbol pin" && f.name == "3")
    );
    let refused = import(&partial, J1_SYMBOL, J1_FOOTPRINT).expect_err("coverage is incomplete");
    assert!(refused.contains("3") && refused.contains("line "), "{refused}");

    // Genuinely unsupported geometry is refused with its source location, before any edit.
    let trapezoid = J1_FOOTPRINT.replace("thru_hole rect", "thru_hole trapezoid");
    let err = import(&full, J1_SYMBOL, &trapezoid).expect_err("trapezoid geometry");
    assert!(err.contains("pad 1 at line "), "{err}");
    assert!(err.contains("refusing before a lossy edit"), "{err}");

    // Reopened without the supplier library, the pin map and geometry stand.
    let mut design = divider_board().unwrap().design().clone();
    design.parts.insert(9, part.clone());
    let doc = Document::new(77, design).expect("the authored part validates");
    let saved = doc.save().unwrap();
    let reopened = Document::reopen(&saved).expect("reopens with no catalogue");
    let stored = &reopened.design().parts[&9];
    for id in [1, 2, 3] {
        assert_eq!(stored.terminals[&id].pin, part.terminals[&id].pin);
        assert_eq!(stored.terminals[&id].pad, part.terminals[&id].pad);
        assert_eq!(stored.terminals[&id].land(), part.terminals[&id].land());
        assert_eq!(stored.terminals[&id].hole(), part.terminals[&id].hole());
        assert_eq!(
            stored.terminals[&id].layers(),
            part.terminals[&id].layers()
        );
    }
}

/// `R_Test`: two square 1.2 mm surface pads on a 2.54 mm pitch, anchored at pad 1.
#[test]
fn r_test_surface_lands() {
    let m = manifest("R_Test", "R_Test", &[(1, "1", "1"), (2, "2", "2")]);
    let part = import(&m, R_SYMBOL, R_FOOTPRINT).expect("R_Test imports");
    for (id, x) in [(1, 0), (2, 2_540_000)] {
        let t = &part.terminals[&id];
        assert_eq!(
            t.land(),
            Land::Rect {
                size: [1_200_000, 1_200_000]
            }
        );
        assert_eq!(t.hole(), Hole::None);
        assert_eq!(t.drill(), 0);
        assert_eq!(t.side, Side::Top);
        assert_eq!(t.layers().copper, ["F.Cu"]);
        assert_eq!(t.layers().paste, ["F.Paste"]);
        assert_eq!(t.offset, [x, 0], "anchored at pad 1");
    }
    // A surface land with a drill is refused at its source, not silently accepted.
    let drilled = R_FOOTPRINT.replace("(size 1.2 1.2) (layers \"F.Cu\"", "(size 1.2 1.2) (drill 1) (layers \"F.Cu\"");
    let err = import(&m, R_SYMBOL, &drilled).expect_err("a surface land takes no drill");
    assert!(err.contains("surface land takes no drill"), "{err}");
    // A chamfered corner is refused at its pad, before it could be read as a plain square.
    let chamfered = R_FOOTPRINT.replacen(
        "(size 1.2 1.2) (layers",
        "(size 1.2 1.2) (chamfer_ratio 0.2) (chamfer top_left) (layers",
        1,
    );
    let err = import(&m, R_SYMBOL, &chamfered).expect_err("a chamfer is not read");
    assert!(
        err.starts_with("pad 1 at line 6 column ")
            && err.ends_with(": chamfered corners are not read; refusing before a lossy edit"),
        "{err}"
    );
    // The same field naming no corner cuts nothing and is read.
    let plain = R_FOOTPRINT.replacen(
        "(size 1.2 1.2) (layers",
        "(size 1.2 1.2) (chamfer_ratio 0.2) (layers",
        1,
    );
    assert!(import(&m, R_SYMBOL, &plain).is_ok());
}

/// The schema-1 reader keeps working: B43 loads, validates and gives the same five nets and the
/// same connectivity, its terminals migrate to typed lands and its placements to free rotations.
#[test]
fn schema_one_migrates_and_schema_three_is_refused() {
    let doc = Document::reopen(include_bytes!("fixtures/b43.json")).expect("B43 still loads");
    assert_eq!(doc.schema(), 2, "it is migrated as it is read");
    let names: Vec<&str> = doc
        .design()
        .nets
        .values()
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(names, ["VCC", "GND", "STIM", "TIMER", "DRIVE"]);
    doc.design().validate().expect("B43 validates");
    let d1 = Pin {
        instance: 5,
        terminal: 1,
    };
    let c = routing::connectivity(doc.design(), routing::B43_DRIVE).expect("connectivity");
    assert!(c.connected(), "DRIVE stays routed through its via");
    assert_eq!(
        routing::cross_select(doc.design(), d1).unwrap().copper.len(),
        3
    );

    // A schema-1 terminal becomes Land::Circle with a round hole and the layer set its side implies.
    let t = &doc.design().parts[&1].terminals[&1];
    assert_eq!(
        t.land(),
        Land::Circle {
            diameter: 1_000_000
        }
    );
    assert_eq!(t.hole(), Hole::Round { diameter: 400_000 });
    assert_eq!(t.layers().copper, ["*.Cu"]);
    assert_eq!(t.diameter(), 1_000_000);
    assert_eq!(t.drill(), 400_000);

    // A schema-1 instance migrates its quarter turns into the free rotation.
    let mut record: serde_json::Value =
        serde_json::from_slice(include_bytes!("fixtures/b43.json")).unwrap();
    record["design"]["instances"]["1"]["quarter_turns"] = serde_json::json!(1);
    let turned = Document::reopen(&serde_json::to_vec(&record).unwrap()).expect("schema 1");
    let i = &turned.design().instances[&1];
    assert_eq!(i.rotation_mdeg, 90_000);
    assert_eq!(i.quarter_turns, 1);
    assert_eq!(i.quarter_turn().unwrap(), 1);
    assert!(!i.mirrored);

    // Schema 3 is refused outright.
    record["schema"] = serde_json::json!(3);
    let err = Document::reopen(&serde_json::to_vec(&record).unwrap()).expect_err("schema 3");
    assert!(err.contains("unsupported document revision"), "{err}");
}

/// A free rotation places pads where the trigonometry says, `pick` finds them there, and a
/// mirrored placement reports the other face. A non-quarter rotation has no quarter turn.
#[test]
fn free_rotation_and_mirrored_side() {
    let mut doc = divider_board().unwrap();
    let r2 = Pin {
        instance: 3,
        terminal: 2,
    };
    assert_eq!(
        doc.design().select(r2).unwrap().board_at,
        [30_000_000, 10_080_000],
        "the quarter turn of the accepted card"
    );
    assert_eq!(doc.design().pad_side(r2), Some(Side::Bottom));
    assert_eq!(
        doc.design().pad_side(Pin {
            instance: 1,
            terminal: 1
        }),
        Some(Side::Both),
        "a plated through hole reaches both faces"
    );

    let revision = doc.revision();
    doc.edit(revision, |d| {
        place_rotated(d, 3, [30_000_000, 7_540_000], 30_000, true)
    })
    .expect("30 degrees on the back");
    let i = &doc.design().instances[&3];
    assert_eq!(i.rotation_mdeg, 30_000);
    assert!(i.quarter_turn().is_err(), "30 degrees is not a quarter turn");
    assert!(i.mirrored);

    // 2.54 mm at 30 degrees: (2.199705, 1.270000) mm from the anchor.
    let at = doc.design().select(r2).unwrap().board_at;
    let expected = [32_199_705, 8_810_000];
    for k in 0..2 {
        assert!(
            (at[k] - expected[k]).abs() <= 2,
            "pad at {at:?} nm, expected {expected:?} nm"
        );
    }
    assert_eq!(
        pick(
            doc.design(),
            &View::Board {
                at,
                side: Side::Bottom
            },
            0
        ),
        Some(r2),
        "the rotated land is picked on the face it is on"
    );
    assert_eq!(
        pick(
            doc.design(),
            &View::Board {
                at,
                side: Side::Top
            },
            0
        ),
        None,
        "and not on the other one"
    );
    assert_eq!(doc.design().pad_side(r2), Some(Side::Bottom));
    let outline = doc.design().pad_outline(r2).expect("a real pad polygon");
    assert_eq!(outline.len(), 4, "a square land has four corners");
}

/// Exact source decimals scale to nanometres or are refused by name: no unapproved rounding and
/// no overflow reaches the coordinate domain.
#[test]
fn exact_nanometres_or_a_named_refusal() {
    assert_eq!(exact_nm("10").unwrap(), 10_000_000);
    assert_eq!(exact_nm("7.54").unwrap(), 7_540_000);
    assert_eq!(exact_nm("-7.54").unwrap(), -7_540_000);
    assert_eq!(exact_nm("0.000001").unwrap(), 1);
    let rounding = exact_nm("0.0000001").expect_err("finer than a nanometre");
    assert!(rounding.contains("would need rounding"), "{rounding}");
    assert!(rounding.contains("original bytes stay intact"), "{rounding}");
    let overflow = exact_nm("1001").expect_err("past the board frame");
    assert!(overflow.contains("board frame"), "{overflow}");
    assert!(exact_nm("1.2.3").is_err());
    assert!(exact_nm("").is_err());
    // The worked example's J1.2 is exactly these nanometres.
    let doc = divider_board().unwrap();
    assert_eq!(
        doc.design()
            .select(Pin {
                instance: 1,
                terminal: 2
            })
            .unwrap()
            .board_at,
        [10_000_000, 7_540_000]
    );
}

/// The occurrence's own typed fields: two occurrences of one part carry their own nominal
/// values, the mirror is skipped when empty, and the migration never invents one.
#[test]
fn an_occurrence_projects_its_own_value() {
    let mut doc = lince_ecad::prototype::divider_sheet().unwrap();
    let part = doc.design().instances[&2].part;
    assert_eq!(
        doc.design().instances[&3].part,
        part,
        "R1 and R2 are two occurrences of one part"
    );
    assert_eq!(doc.design().instances[&2].value(), Some("1k"));
    assert_eq!(doc.design().instances[&3].value(), Some("1k"));
    assert_eq!(
        doc.design().instances[&1].value(),
        None,
        "a connector states no component value"
    );

    // One occurrence takes a different value; its sibling is untouched.
    let revision = doc.revision();
    doc.edit(revision, |d| {
        d.instances
            .get_mut(&3)
            .ok_or("R2")?
            .properties
            .insert(VALUE.into(), "2k".into());
        Ok(())
    })
    .expect("the projected field is editable in memory");
    assert_eq!(doc.design().instances[&2].value(), Some("1k"));
    assert_eq!(doc.design().instances[&3].value(), Some("2k"));
    assert_eq!(
        doc.design().instances[&2].part,
        doc.design().instances[&3].part,
        "and they are still one part"
    );

    // The mirror survives the round trip.
    let reopened = Document::reopen(&doc.save().unwrap()).expect("reopens");
    assert_eq!(reopened.design().instances[&3].value(), Some("2k"));
    assert_eq!(
        reopened.design().instances[&3].property("Value"),
        Some("2k")
    );

    // An occurrence that states nothing writes nothing, so schema-1 and earlier schema-2
    // records are byte-identical, and the migration never invents a value.
    let b43 = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    for i in b43.design().instances.values() {
        assert!(i.properties.is_empty(), "migration invents no property");
        assert_eq!(i.value(), None);
    }
    let encoded = serde_json::to_value(b43.design()).unwrap();
    assert!(
        encoded["instances"]["1"].get("properties").is_none(),
        "an empty projection is not written: {}",
        encoded["instances"]["1"]
    );

    // The projection is bounded like everything else in the subset.
    let mut design = doc.design().clone();
    let wide = design.instances.get_mut(&3).unwrap();
    for n in 0..=MAX_PROPERTIES {
        wide.properties.insert(format!("field{n}"), "x".into());
    }
    let err = Document::new(9, design).expect_err("past the property budget");
    assert!(err.contains("unsupported property set"), "{err}");
}

/// An occurrence holds two independent poses. Turning its symbol on the sheet moves its pin
/// anchors and nothing else; the board pose is untouched. A sheet admits quarter turns only, so
/// anything else is refused by name, and an occurrence that states no sheet rotation writes no
/// field, which is why every schema-1 and earlier schema-2 document is unchanged in and out.
#[test]
fn the_sheet_pose_turns_on_its_own() {
    let mut doc = lince_ecad::prototype::divider_sheet().unwrap();
    let sense = Pin {
        instance: 1,
        terminal: 2,
    };
    let before = doc.design().select(sense).expect("J1.2");
    assert_eq!(before.schematic_at, [0, 2_540_000], "where the sheet draws it");
    let board_before = before.board_at;

    let revision = doc.revision();
    doc.edit(revision, |d| {
        d.instances.get_mut(&1).ok_or("J1")?.symbol_rotation_mdeg = 90_000;
        Ok(())
    })
    .expect("a quarter turn on the sheet");
    let after = doc.design().select(sense).expect("J1.2 after the turn");
    assert_eq!(
        after.schematic_at,
        [-2_540_000, 0],
        "the pin anchor follows the sheet rotation"
    );
    assert_eq!(after.board_at, board_before, "and the board pose is untouched");
    assert_eq!(
        doc.design().instances[&1].rotation_mdeg,
        0,
        "turning a symbol never turns its package"
    );
    assert_eq!(doc.design().instances[&1].symbol_quarter_turn().unwrap(), 1);
    assert_eq!(
        pick(doc.design(), &View::Schematic([-2_540_000, 0]), 0),
        Some(sense),
        "and picking follows the rotated anchor"
    );
    assert_eq!(
        pick(doc.design(), &View::Schematic([0, 2_540_000]), 0),
        None,
        "nothing is left where the symbol used to be drawn"
    );

    // The sheet format admits 0, 90, 180 and 270 and nothing between them.
    let revision = doc.revision();
    let err = doc
        .edit(revision, |d| {
            d.instances.get_mut(&1).ok_or("J1")?.symbol_rotation_mdeg = 45_000;
            Ok(())
        })
        .expect_err("45 degrees is not a quarter turn");
    assert!(err.contains("J1") && err.contains("quarter turn"), "{err}");

    // The turn survives the round trip.
    let reopened = Document::reopen(&doc.save().unwrap()).expect("reopens");
    assert_eq!(reopened.design().instances[&1].symbol_rotation_mdeg, 90_000);

    // An occurrence that states no sheet rotation writes no field, in a new document and in a
    // migrated schema-1 one.
    let plain = lince_ecad::prototype::divider_sheet().unwrap();
    let encoded = serde_json::to_value(plain.design()).unwrap();
    assert!(
        encoded["instances"]["1"]
            .get("symbol_rotation_mdeg")
            .is_none(),
        "an unturned sheet pose is not written: {}",
        encoded["instances"]["1"]
    );
    let b43 = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    assert!(
        b43.design()
            .instances
            .values()
            .all(|i| i.symbol_rotation_mdeg == 0),
        "schema 1 migrates the sheet rotation as zero"
    );
    assert!(
        serde_json::to_value(b43.design()).unwrap()["instances"]["1"]
            .get("symbol_rotation_mdeg")
            .is_none(),
        "so a migrated document is byte-identical in and out"
    );
}

/// A track that passes the corner of J1's square first pad, on the front copper the pad's
/// plated hole also reaches. Its line is `x - y = 7.1` mm, which is 0.3 mm beyond the corner
/// at (10.9, 4.1) mm and 2.1 mm beyond the pad centre at (10, 5) mm.
fn past_the_corner(d: &mut Design) -> Result<()> {
    d.board.copper.insert(
        7,
        Copper::new(
            3,
            [11_500_000, 4_400_000],
            Shape::Track {
                end: [10_600_000, 3_500_000],
                width: 250_000,
                side: Side::Top,
            },
        ),
    );
    Ok(())
}

/// Clearance is measured against the real land. A rectangular pad reaches further at its corner
/// than its inscribed width says, so a track that would actually short it is a finding with the
/// true corner distance, where the same pad taken as a circle passes.
#[test]
fn a_clearance_is_measured_at_the_real_corner() {
    use lince_ecad::rules::{Limits, Object, Rule, check};
    let limits = Limits {
        clearance: 200_000,
        min_width: 200_000,
        min_drill: 250_000,
        min_ring: 100_000,
        edge: 300_000,
    };
    let vin = Pin {
        instance: 1,
        terminal: 1,
    };
    let corner = |report: &lince_ecad::rules::Report| {
        report
            .findings
            .iter()
            .find(|f| {
                f.rule == Rule::Clearance
                    && f.objects.contains(&Object::Pin(vin))
                    && f.objects.contains(&Object::Copper(7))
            })
            .cloned()
    };

    let mut doc = divider_board().unwrap();
    let revision = doc.revision();
    doc.edit(revision, past_the_corner)
        .expect("a track past the corner");
    let report = check(&doc, limits, &[]).expect("checked");
    let found = corner(&report)
        .unwrap_or_else(|| panic!("no corner clearance in {:?}", report.findings));
    let measured = found.measured_nm.expect("a measured distance");
    // 0.3 mm across the diagonal is 212132.034 nm to the corner, less the track's half width.
    assert!(
        (measured - 87_132.034).abs() < 0.1,
        "the corner distance is {measured} nm"
    );
    assert_eq!(found.limit_nm, Some(limits.clearance));
    assert!(
        measured < limits.clearance as f64,
        "which is inside the clearance"
    );

    // The same pad taken as a circle of its inscribed width would have passed: its centre is
    // 1484924 nm from the track, leaving 459924 nm once both radii are removed.
    let mut design = divider_board().unwrap().design().clone();
    design
        .parts
        .get_mut(&lince_ecad::prototype::J1_TEST)
        .expect("J1_Test")
        .terminals
        .get_mut(&1)
        .expect("the square first pad")
        .land = Land::Circle {
        diameter: 1_800_000,
    };
    let mut round = Document::new(78, design).expect("the same card with a round first pad");
    let revision = round.revision();
    round
        .edit(revision, past_the_corner)
        .expect("the same track");
    assert_eq!(
        round.design().parts[&lince_ecad::prototype::J1_TEST].terminals[&1].land(),
        Land::Circle {
            diameter: 1_800_000
        },
        "the land really is a circle of the inscribed width"
    );
    let rounded = check(&round, limits, &[]).expect("checked");
    assert!(
        corner(&rounded).is_none(),
        "the inscribed width understates the copper and lets the design through: {:?}",
        rounded.findings
    );
}

// ------------------------------------------------- the land orientation a Gerber artwork states

/// The accepted card with one more surface occurrence whose single land is `land`, turned
/// `land_mdeg` on its own. The occurrence is placed unturned and unmirrored, so the land's
/// orientation in the board frame is exactly `land_mdeg`.
fn turned_card(land: Land, land_mdeg: i32) -> Document {
    let mut doc = divider_board().expect("the accepted card");
    let revision = doc.revision();
    doc.edit(revision, |d| {
        d.parts.insert(
            9,
            Part {
                library: "Ailuros".into(),
                version: "1".into(),
                license: "CC-BY-4.0".into(),
                symbol: "Turned".into(),
                footprint: "Turned".into(),
                terminals: std::collections::BTreeMap::from([(
                    1,
                    Terminal {
                        label: "1".into(),
                        pin: "1".into(),
                        pad: "1".into(),
                        pins: vec!["1".into()],
                        role: Role::Passive,
                        offset: [0, 0],
                        diameter: land.min_extent(),
                        side: Side::Top,
                        layers: LayerSet::for_side(&Side::Top),
                        land: land.clone(),
                        hole: Hole::None,
                        rotation_mdeg: land_mdeg,
                        ..Terminal::default()
                    },
                )]),
            },
        );
        d.instances.insert(
            4,
            Instance::placed(9, 1, "U4".into(), [0, 0], [35_000_000, 20_000_000]),
        );
        Ok(())
    })
    .expect("the turned occurrence is authored");
    doc
}

/// The body of the aperture macro named `name`: the text between `%AM<name>*` and the `%` that
/// closes it.
fn macro_body(artwork: &str, name: &str) -> String {
    let head = format!("%AM{name}*\n");
    let at = artwork
        .find(&head)
        .unwrap_or_else(|| panic!("no macro {name} in\n{artwork}"));
    let rest = &artwork[at + head.len()..];
    let end = rest.find("%\n").expect("an unterminated aperture macro");
    rest[..end].to_string()
}

/// The `%ADD` definition of the first aperture whose text starts with `prefix`.
fn aperture_text(artwork: &str, prefix: &str) -> String {
    artwork
        .lines()
        .filter_map(|l| l.strip_prefix("%ADD")?.strip_suffix("*%"))
        .map(|d| {
            d.trim_start_matches(|c: char| c.is_ascii_digit())
                .to_owned()
        })
        .find(|d| d.starts_with(prefix))
        .unwrap_or_else(|| panic!("no aperture starting {prefix} in\n{artwork}"))
}

/// The front copper artwork of a card carrying one land turned `land_mdeg` on the board.
fn turned_top(land: Land, land_mdeg: i32) -> String {
    let doc = turned_card(land, land_mdeg);
    let files =
        lince_ecad::fabrication::export(&doc, doc.revision()).expect("the turned delivery exports");
    files["top.gbr"].clone()
}

/// Gerber's `R` and `O` apertures are axis-aligned by definition, so a rectangular or oval land
/// that sits at any other angle is written as an aperture macro that states the turn: the
/// rotation is never dropped. A land on a multiple of a quarter turn keeps the standard
/// aperture it always had, with width and height swapped on the odd multiples.
#[test]
fn a_turned_rectangular_land_becomes_a_macro_that_carries_its_orientation() {
    let rect = Land::Rect {
        size: [2_000_000, 1_000_000],
    };

    // 30 degrees: one centre-line primitive, instantiated with the real orientation. The
    // artwork states y up, so the board's 30 degrees is 330 there, as KiCad writes a land it
    // stores at -30.
    let top = turned_top(rect.clone(), 30_000);
    assert_eq!(
        aperture_text(&top, "LINCERECT"),
        "LINCERECT,2.000000X1.000000X330",
        "2 mm by 1 mm turned 30 degrees on the board: {top}"
    );
    assert_eq!(
        macro_body(&top, "LINCERECT"),
        "21,1,$1,$2,0,0,$3*\n",
        "one centre line of the full width and height, turned: {top}"
    );
    assert!(
        !top.contains("R,2.000000X1.000000"),
        "and no axis-aligned rectangle is written beside it: {top}"
    );

    // The quarter turns keep the standard aperture, with the axes swapped on the odd ones.
    for (mdeg, definition) in [
        (0, "R,2.000000X1.000000"),
        (90_000, "R,1.000000X2.000000"),
        (180_000, "R,2.000000X1.000000"),
        (270_000, "R,1.000000X2.000000"),
    ] {
        let top = turned_top(rect.clone(), mdeg);
        assert!(
            top.contains(&format!("{definition}*%")),
            "{mdeg} mdeg is written {definition}: {top}"
        );
        assert!(
            !top.contains("LINCERECT"),
            "an axis-aligned rectangle needs no aperture macro: {top}"
        );
    }

    // A land turned by the placement rather than by itself is the same land on the board, and
    // is written the same way.
    let mut doc = turned_card(rect, 0);
    let revision = doc.revision();
    doc.edit(revision, |d| {
        place_rotated(d, 4, [35_000_000, 20_000_000], 30_000, false)
    })
    .expect("the occurrence turns 30 degrees");
    let placed = lince_ecad::fabrication::export(&doc, doc.revision()).expect("the delivery");
    assert_eq!(
        aperture_text(&placed["top.gbr"], "LINCERECT"),
        "LINCERECT,2.000000X1.000000X330",
        "the placement turn reaches the aperture exactly as the land's own does"
    );
}

/// A turned oval is the rectangular core between its two round ends: one centre line and two
/// circles of the narrow side, every one of them carrying the turn. An axis-aligned one keeps
/// the standard `O` aperture.
#[test]
fn a_turned_oval_land_becomes_a_core_and_two_ends() {
    let oval = Land::Oval {
        size: [2_000_000, 1_000_000],
    };
    let top = turned_top(oval.clone(), 30_000);
    assert_eq!(
        aperture_text(&top, "LINCEOVAL"),
        "LINCEOVAL,2.000000X1.000000X330",
        "the long side, the narrow side and the real orientation: {top}"
    );
    assert_eq!(
        macro_body(&top, "LINCEOVAL"),
        concat!(
            "21,1,$1-$2,$2,0,0,$3*\n",
            "1,1,$2,$1/2-$2/2,0,$3*\n",
            "1,1,$2,0-$1/2+$2/2,0,$3*\n"
        ),
        "the core and the two ends: {top}"
    );
    let body = macro_body(&top, "LINCEOVAL");
    let codes: Vec<&str> = body.lines().filter_map(|p| p.split(',').next()).collect();
    assert_eq!(
        codes,
        ["21", "1", "1"],
        "one centre line and two circles, in that order: {body}"
    );

    // A tall oval is the same macro with the quarter turn that lays it down folded in, so one
    // geometry is one macro however the land states it.
    let tall = turned_top(
        Land::Oval {
            size: [1_000_000, 2_000_000],
        },
        30_000,
    );
    assert_eq!(
        aperture_text(&tall, "LINCEOVAL"),
        "LINCEOVAL,2.000000X1.000000X60",
        "a tall oval turned 30 degrees is the same stadium at 120 degrees on the board, which \
         the y-up artwork states as -120, the same stadium as 60: {tall}"
    );

    // The quarter turns keep the standard aperture, with the axes swapped on the odd ones.
    for (mdeg, definition) in [
        (0, "O,2.000000X1.000000"),
        (90_000, "O,1.000000X2.000000"),
        (270_000, "O,1.000000X2.000000"),
    ] {
        let top = turned_top(oval.clone(), mdeg);
        assert!(
            top.contains(&format!("{definition}*%")),
            "{mdeg} mdeg is written {definition}: {top}"
        );
        assert!(
            !top.contains("%AM"),
            "an axis-aligned oval needs no aperture macro: {top}"
        );
    }

    // An oval whose sides are equal is a circle: `O` states it exactly at any angle, so no
    // degenerate core is ever written.
    let round = turned_top(
        Land::Oval {
            size: [1_000_000, 1_000_000],
        },
        30_000,
    );
    assert!(
        round.contains("O,1.000000X1.000000*%") && !round.contains("%AM"),
        "a round oval is the standard stadium of equal sides: {round}"
    );
}

/// A board with no turned land exports exactly as it did before the turn was carried at all.
/// Every land the accepted card holds is a square or a circle, so turning each of them through
/// a quarter turn cannot move a single byte of any artwork: only the IPC test record, which
/// states the rotation in a field of its own, records the turn.
#[test]
fn the_accepted_card_exports_byte_identically() {
    use lince_ecad::fabrication::export;

    let card = divider_board().expect("the accepted card");
    let plain = export(&card, card.revision()).expect("the two-layer delivery");
    for (name, text) in &plain {
        assert!(
            !text.contains("%AM"),
            "{name} needs no aperture macro: {text}"
        );
    }
    // Every aperture of every artwork is one of the three standard ones.
    for (name, text) in &plain {
        for definition in text
            .lines()
            .filter_map(|l| l.strip_prefix("%ADD")?.strip_suffix("*%"))
            .map(|d| {
                d.trim_start_matches(|c: char| c.is_ascii_digit())
                    .to_owned()
            })
        {
            assert!(
                definition.starts_with("C,")
                    || definition.starts_with("R,")
                    || definition.starts_with("O,"),
                "{name} states {definition}, which is not a standard aperture"
            );
        }
    }
    assert!(
        plain["top.gbr"].contains("%ADD10R,1.800000X1.800000*%"),
        "the square first pad keeps its rectangular aperture byte for byte"
    );
    assert!(
        plain["top.gbr"].contains("%ADD11C,1.800000*%"),
        "and the round land keeps its circular aperture byte for byte"
    );

    // Turning every land a quarter turn leaves every artwork byte-identical.
    let mut turned = divider_board().expect("the accepted card");
    let revision = turned.revision();
    turned
        .edit(revision, |d| {
            for part in d.parts.values_mut() {
                for terminal in part.terminals.values_mut() {
                    terminal.rotation_mdeg = 90_000;
                }
            }
            Ok(())
        })
        .expect("a quarter turn on every land");
    let after = export(&turned, turned.revision()).expect("the turned delivery");
    for name in ["top.gbr", "bottom.gbr", "mask-top.gbr", "mask-bottom.gbr"] {
        assert_eq!(
            after[name], plain[name],
            "{name} is byte-identical: every land of this card is a square or a circle"
        );
    }
    assert_ne!(
        after["netlist.d356"], plain["netlist.d356"],
        "only the IPC record, which states the rotation in a field of its own, records the turn"
    );
}

/// `U_Test`: a symbol split into a signal unit and a ground unit, on a package with a repeated
/// ground, an exposed thermal pad and a contact left unconnected by design.
const U_SYMBOL: &str = r#"(kicad_symbol_lib (version 20260206) (generator "lince")
  (symbol "U_Test"
    (symbol "U_Test_1_1"
      (pin input line (at 0 0 0) (length 2.54) (name "IN") (number "1"))
      (pin output line (at 0 2.54 0) (length 2.54) (name "OUT") (number "2")))
    (symbol "U_Test_2_1"
      (pin power_in line (at 0 0 0) (length 2.54) (name "GND") (number "3"))
      (pin power_in line (at 0 2.54 0) (length 2.54) (name "GND") (number "5")))))"#;

const U_FOOTPRINT: &str = r#"(footprint "U_Test"
  (version 20260206)
  (generator "lince")
  (layer "F.Cu")
  (attr smd)
  (pad "1" smd rect (at -1.5 -1) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "2" smd rect (at -1.5 1) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "3" smd rect (at 1.5 1) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "4" smd rect (at 1.5 0) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "5" smd rect (at 1.5 -1) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "EP" smd rect (at 0 0) (size 1.6 2) (layers "F.Cu" "F.Mask")))"#;

fn association(terminal: Id, pins: &[&str], pads: &[&str], role: Role, unit: u8) -> Mapping {
    Mapping {
        terminal,
        pins: pins.iter().map(|p| p.to_string()).collect(),
        pads: pads.iter().map(|p| p.to_string()).collect(),
        role,
        required: true,
        model_pin: None,
        unused: false,
        unit: Some(unit),
    }
}

/// Terminal associations that are not one-to-one: a split symbol, a repeated ground, an exposed
/// thermal pad on that ground and a contact intentionally left unused. Each is explicit in the
/// manifest, survives a save and reopen, and nothing is inferred from a matching number.
#[test]
fn split_units_repeated_grounds_an_exposed_pad_and_an_unused_contact() {
    let unused = Mapping {
        terminal: 4,
        pins: Vec::new(),
        pads: vec!["4".into()],
        role: Role::Passive,
        required: true,
        model_pin: None,
        unused: true,
        unit: None,
    };
    let full = Manifest {
        library: "Ailuros".into(),
        revision: "1".into(),
        symbol: "U_Test".into(),
        footprint: "U_Test".into(),
        license: "CC-BY-4.0".into(),
        mappings: vec![
            association(1, &["1"], &["1"], Role::Input, 1),
            association(2, &["2"], &["2"], Role::Output, 1),
            association(3, &["3", "5"], &["3", "5", "EP"], Role::Supply, 2),
            unused.clone(),
        ],
    };
    assert_eq!(unmapped(&full, U_SYMBOL, U_FOOTPRINT).unwrap(), vec![]);
    let part = import(&full, U_SYMBOL, U_FOOTPRINT).expect("U_Test imports");
    assert_eq!(part.terminals.len(), 4, "four functions, not six contacts");

    // The split symbol: each terminal keeps the unit it is drawn in.
    assert_eq!(part.terminals[&1].unit, Some(1));
    assert_eq!(part.terminals[&3].unit, Some(2));
    // One ground function on two symbol pins and three package contacts, the exposed pad
    // among them with its own land.
    let ground = &part.terminals[&3];
    assert_eq!(ground.symbol_pins(), ["3", "5"]);
    assert_eq!(ground.pads(), ["3", "5", "EP"]);
    let contacts = ground.contacts();
    assert_eq!(contacts[0].offset, [1_500_000, 1_000_000]);
    assert_eq!(contacts[1].offset, [1_500_000, -1_000_000]);
    let exposed = contacts[2];
    assert_eq!(exposed.pad, "EP");
    assert_eq!(exposed.offset, [0, 0]);
    assert_eq!(
        *exposed.land,
        Land::Rect {
            size: [1_600_000, 2_000_000]
        }
    );
    assert!(
        exposed.layers.paste.is_empty(),
        "the exposed pad states no paste"
    );
    // The unused contact has a terminal, no symbol pin, and no check asks for it.
    let open = &part.terminals[&4];
    assert!(open.unused && !open.required);
    assert!(open.symbol_pins().is_empty());
    assert_eq!(open.pads(), ["4"]);

    // Every association is explicit: leaving the exposed pad out is a finding at its line, not
    // a guess from a matching name.
    let mut partial = full.clone();
    partial.mappings[2].pads.pop();
    let findings = unmapped(&partial, U_SYMBOL, U_FOOTPRINT).unwrap();
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(
        (findings[0].what, findings[0].name.as_str()),
        ("package contact", "EP")
    );
    assert!(findings[0].at.starts_with("line "), "{}", findings[0].at);
    // A ground pin is not an input, whichever unit draws it.
    let mut wrong = full.clone();
    wrong.mappings[2].role = Role::Input;
    let err = import(&wrong, U_SYMBOL, U_FOOTPRINT).expect_err("an incompatible role");
    assert!(
        err.contains("symbol pin 3") && err.contains("incompatible pin role"),
        "{err}"
    );
    // A different part can own the same number. The diagnostic belongs to our second unit,
    // even if the number in that unit uses a bare atom.
    let two_parts = U_SYMBOL
        .replace(r#"(number "3")"#, "(number  3)")
        .replace(r#"(symbol "U_Test""#, concat!(
            r#"(symbol "Other" (pin passive line (number "3")))"#, "\n  ", r#"(symbol "U_Test""#
        ));
    let err = import(&wrong, &two_parts, U_FOOTPRINT).unwrap_err();
    assert!(err.contains("symbol pin 3 at line 8 column "), "{err}");
    // A stated unit is checked against the unit the symbol draws the pin in: GND is drawn in
    // unit 2 (`U_Test_2_1`), so a manifest placing it in unit 1 is refused at the pin.
    let mut misplaced = full.clone();
    misplaced.mappings[2].unit = Some(1);
    let err = import(&misplaced, U_SYMBOL, U_FOOTPRINT).expect_err("a pin in another unit");
    assert!(
        err.contains("symbol pin 3") && err.contains("drawn in unit 2, not in unit 1"),
        "{err}"
    );
    // And a contact that is neither mapped nor marked unused keeps the part off the board.
    let mut silent = full.clone();
    silent.mappings[3].unused = false;
    let err = import(&silent, U_SYMBOL, U_FOOTPRINT).expect_err("a contact with no pin");
    assert!(err.contains("mark it unused"), "{err}");

    // Saved and reopened with no library, the associations stand.
    let mut design = divider_board().unwrap().design().clone();
    design.parts.insert(9, part.clone());
    let doc = Document::new(78, design).expect("the part validates");
    let reopened = Document::reopen(&doc.save().unwrap()).expect("reopens");
    let stored = &reopened.design().parts[&9];
    for id in [1, 2, 3, 4] {
        let (a, b) = (&stored.terminals[&id], &part.terminals[&id]);
        assert_eq!(a.symbol_pins(), b.symbol_pins(), "terminal {id} pins");
        assert_eq!(a.pads(), b.pads(), "terminal {id} contacts");
        assert_eq!(a.unit, b.unit, "terminal {id} unit");
        assert_eq!(a.unused, b.unused, "terminal {id} unused");
    }
    assert_eq!(stored.terminals[&3].extra, part.terminals[&3].extra);
}

#[test]
fn pad_contact_uses_the_drawn_corner_radius_and_rejects_exact_tangency() {
    use lince_ecad::kicad::component::ComponentDraft;
    let mut draft = ComponentDraft::new("U_Test", "U").unwrap();
    draft.add_pad_with_ratio("1", "smd", "roundrect", "0", "0", "2", "2", "", "0.5").unwrap();
    // The two discs of radius 1 mm are exactly 2 mm apart for (1.2, 1.6).
    // Move one nm farther. The bounding boxes still overlap, the copper does not.
    let add = |draft: &mut ComponentDraft, y: &str, ratio: &str| {
        draft.add_pad_with_ratio("2", "smd", "roundrect", "1.2", y, "2", "2", "", ratio)
    };
    assert!(add(&mut draft, "1.6", "0.5").unwrap_err().contains("touch"));
    assert!(add(&mut draft, "1.600001", "0").unwrap_err().contains("touch"));
    assert!(add(&mut draft, "1.600001", "0.x").is_err());
    assert_eq!(draft.pads.len(), 1);
    add(&mut draft, "1.600001", "0.5").unwrap();
    assert_eq!(draft.pads.len(), 2);
}

#[test]
fn reject_a_malformed_corner_before_either_reader_changes_the_land() {
    use lince_ecad::kicad::footprint::FootprintFile;
    let full = manifest("R_Test", "R_Test", &[(1, "1", "1"), (2, "2", "2")]);
    let footprint = |field: &str| R_FOOTPRINT.replacen(
        "smd rect (at 0 0) (size 1.2 1.2)",
        &format!("smd roundrect (at 0 0) (size 1.2 0.800003) {field}"),
        1,
    );
    for bad in [
        "(roundrect_rratio 0.bad)", "(roundrect_rratio -0.3)",
        "(roundrect_rratio 0.25 0.1)", "(roundrect_rratio 0.500000000000000001)",
        "(roundrect_rratio 0.2) (roundrect_rratio 0.3)", "(roundrect_rratio)",
        "(roundrect_rratio 9999999999999999999999)",
    ] {
        let original = footprint(bad).replacen(r#"(pad "1""#, "(pad  1", 1);
        let why = import(&full, R_SYMBOL, &original).unwrap_err();
        assert!(why.contains("pad 1 at line 6 column 3") && why.contains("corner ratio"), "{why}");
        let why = FootprintFile::parse("sensor.kicad_mod", original.as_bytes()).unwrap_err();
        assert!(why.contains("sensor.kicad_mod:6") && why.contains("corner ratio"), "{why}");
    }
    let source = footprint("(roundrect_rratio 0.4)");
    // Multiply before rounding. 800003 × 0.4 = 320001.2 nm.
    let part = import(&full, R_SYMBOL, &source).unwrap();
    assert_eq!(part.terminals[&1].land(), Land::RoundRect {
        size: [1_200_000, 800_003], radius: 320_001,
    });
    let native = FootprintFile::parse("sensor.kicad_mod", source.as_bytes()).unwrap();
    assert_eq!(native.bytes(), source.as_bytes());
    let pad = native.footprint().pad("1").unwrap();
    assert_eq!(pad.shape.corner_radius(pad.size).unwrap(), 320_001);
}

/// A `roundrect` pad keeps its real size and the corner radius KiCad derives from its ratio, the
/// ratio times the short side, with KiCad's 0.25 where none is stated. A ratio past one half
/// describes no rounded rectangle and is refused at its pad's line.
#[test]
fn a_rounded_rectangle_keeps_its_size_and_corner_radius() {
    let rounded = R_FOOTPRINT
        .replace(
            r#"(pad "1" smd rect (at 0 0) (size 1.2 1.2)"#,
            r#"(pad "1" smd roundrect (at 0 0) (size 1.2 0.8) (roundrect_rratio 0.1)"#,
        )
        .replace(
            r#"(pad "2" smd rect (at 2.54 0) (size 1.2 1.2)"#,
            r#"(pad "2" smd roundrect (at 2.54 0) (size 0.6 1.2)"#,
        );
    let full = manifest("R_Test", "R_Test", &[(1, "1", "1"), (2, "2", "2")]);
    let part = import(&full, R_SYMBOL, &rounded).expect("rounded lands import");
    assert_eq!(
        part.terminals[&1].land(),
        Land::RoundRect {
            size: [1_200_000, 800_000],
            radius: 80_000
        },
        "0.1 of the 0.8 mm side"
    );
    assert_eq!(
        part.terminals[&2].land(),
        Land::RoundRect {
            size: [600_000, 1_200_000],
            radius: 150_000
        },
        "KiCad's default 0.25 of the 0.6 mm side"
    );
    assert_eq!(
        part.terminals[&2].diameter(),
        600_000,
        "its inscribed width"
    );

    let flat = rounded.replace("(roundrect_rratio 0.1)", "(roundrect_rratio 0.6)");
    let err = import(&full, R_SYMBOL, &flat).expect_err("no rounded rectangle has that ratio");
    assert!(
        err.contains("pad 1 at line ") && err.contains("corner ratio"),
        "{err}"
    );
}

/// `U_Test` with its four functions, as the split-unit test above states them.
fn u_manifest() -> Manifest {
    Manifest {
        library: "Ailuros".into(),
        revision: "1".into(),
        symbol: "U_Test".into(),
        footprint: "U_Test".into(),
        license: "CC-BY-4.0".into(),
        mappings: vec![
            association(1, &["1"], &["1"], Role::Input, 1),
            association(2, &["2"], &["2"], Role::Output, 1),
            association(3, &["3", "5"], &["3", "5", "EP"], Role::Supply, 2),
            Mapping {
                terminal: 4,
                pins: Vec::new(),
                pads: vec!["4".into()],
                role: Role::Passive,
                required: true,
                model_pin: None,
                unused: true,
                unit: None,
            },
        ],
    }
}

/// Every package contact of a terminal is copper to the checks and to picking, not only its
/// first pad. U1 stands unturned at (20, 18) mm, so each land's board centre is its footprint
/// offset added to that: EP at (20, 18), pad 5 at (21.5, 17), pad 4 at (21.5, 18).
#[test]
fn every_contact_of_a_terminal_is_checked_and_picked() {
    use lince_ecad::rules::{Limits, Object, Rule, check};
    let part = import(&u_manifest(), U_SYMBOL, U_FOOTPRINT).expect("U_Test imports");
    let mut design = divider_board().unwrap().design().clone();
    design.parts.insert(9, part);
    let first = design.instances[&1].clone();
    let mut u1 = Instance::placed(
        9,
        first.module,
        "U1".into(),
        [first.schematic_at[0], first.schematic_at[1] + 20_000_000],
        [20_000_000, 18_000_000],
    );
    u1.migrate();
    design.instances.insert(9, u1);
    let ground = Pin {
        instance: 9,
        terminal: 3,
    };
    let top = |at: Point| View::Board { at, side: Side::Top };

    // The exposed pad and the repeated ground both pick the ground terminal; the unused contact
    // picks its own; the back face has none of these surface lands.
    assert_eq!(pick(&design, &top([20_000_000, 18_000_000]), 0), Some(ground));
    assert_eq!(pick(&design, &top([21_500_000, 17_000_000]), 0), Some(ground));
    assert_eq!(
        pick(&design, &top([21_500_000, 18_000_000]), 0),
        Some(Pin {
            instance: 9,
            terminal: 4
        })
    );
    assert_eq!(
        pick(
            &design,
            &View::Board {
                at: [20_000_000, 18_000_000],
                side: Side::Bottom
            },
            0
        ),
        None
    );

    let limits = Limits {
        clearance: 200_000,
        min_width: 200_000,
        min_drill: 250_000,
        min_ring: 100_000,
        edge: 300_000,
    };
    let mut doc = Document::new(78, design).expect("the card with U1 validates");
    // The contacts of one terminal are never a short or a clearance against each other, and the
    // nearest foreign lands stand 0.4 mm off the exposed pad, outside the 0.2 mm clearance.
    let quiet = check(&doc, limits, &[]).expect("checked");
    assert!(
        !quiet.findings.iter().any(|f| {
            matches!(f.rule, Rule::Short | Rule::Clearance)
                && f.objects.iter().any(|o| matches!(o, Object::Pin(p) if p.instance == 9))
        }),
        "{:?}",
        quiet.findings
    );

    // A track of another net across the exposed pad alone is a short on the ground terminal:
    // the first pad is 1.5 mm away, so only the exposed pad's own copper can find it.
    let revision = doc.revision();
    doc.edit(revision, |d| {
        d.board.copper.insert(
            50,
            Copper::new(
                1,
                [19_600_000, 18_000_000],
                Shape::Track {
                    end: [20_400_000, 18_000_000],
                    width: 250_000,
                    side: Side::Top,
                },
            ),
        );
        Ok(())
    })
    .expect("a track across the exposed pad");
    let report = check(&doc, limits, &[]).expect("checked");
    assert!(
        report.findings.iter().any(|f| f.rule == Rule::Short
            && f.objects.contains(&Object::Pin(ground))
            && f.objects.contains(&Object::Copper(50))),
        "{:?}",
        report.findings
    );
}
