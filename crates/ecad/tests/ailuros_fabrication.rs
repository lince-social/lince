//! Ailuros 19: one selected manufacturing delivery, its independent readback, and the reasons a
//! release is blocked while editing stays available.
use lince_ecad::{
    Hole, Land, Point, Side,
    fabrication::{export, export_ipc2581, export_stack},
    fabrication_review::{
        ChordBound, MAX_CIRCLE_CHORDS, MAX_MACRO_BYTES, MAX_MACRO_PRIMITIVES, MAX_MACROS,
        MAX_OUTLINE_VERTICES, MAX_REGIONS, MAX_SAGITTA_NM, MAX_SAGITTA_RADIUS_NM,
        MIN_CIRCLE_CHORDS, ReadLimits, Readback, blocks_release, circle_chords, compare,
        readback_ipc2581,
    },
    prototype::divider_board,
    routing::Layers,
};
use std::collections::BTreeSet;
use std::fmt::Write;

fn names(pins: &[&str]) -> BTreeSet<String> {
    pins.iter().map(|p| (*p).to_string()).collect()
}
fn delivery() -> (lince_ecad::Document, String) {
    let doc = divider_board().expect("the accepted card");
    let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided())
        .expect("the IPC-2581C delivery");
    (doc, xml)
}
fn read(xml: &str) -> Readback {
    readback_ipc2581(xml, ReadLimits::default()).expect("the delivery reads back")
}

/// `workshop_delivery`: three placements, three plated component holes, one via and the three
/// connected groups, read back from the generated IPC-2581C by an independent reader.
#[test]
fn workshop_delivery() {
    let (doc, xml) = delivery();
    assert!(xml.contains("revision=\"C\""), "revision C");
    assert!(xml.contains("xmlns=\"http://webstds.ipc.org/2581\""));
    let back = read(&xml);

    assert_eq!(
        back.placements,
        vec![
            ("J1".to_string(), [10_000_000, -5_000_000], 0, Side::Top),
            ("R1".to_string(), [21_000_000, -5_000_000], 270_000, Side::Bottom),
            ("R2".to_string(), [30_000_000, -7_540_000], 270_000, Side::Bottom),
        ],
        "three placements, with the export's own reversed y and every turn reversed with it: \
         a mirrored quarter turn is 90 + 180 = 270 under IPC-2581C's rotate-then-mirror-x rule"
    );
    assert_eq!(back.holes.len(), 3, "three plated component holes");
    assert!(
        back.holes.iter().all(|(_, hole, plated)| *plated
            && *hole
                == Hole::Round {
                    diameter: 1_000_000
                }),
        "each 1 mm and plated: {:?}",
        back.holes
    );
    assert_eq!(back.vias.len(), 1, "one via");
    assert_eq!(back.vias[0].1, Hole::Round { diameter: 400_000 });
    assert_eq!(back.vias[0].0, [16_000_000, -7_540_000]);
    assert_eq!(back.groups.len(), 3, "three connected groups");

    // Which copper layer each delivered pad stands on. R1 and R2 are mirrored onto the back, so
    // their surface lands are features of the back layer alone; J1's plated holes stand on both.
    // Copper this document put on the front would leave each of those lands its own group.
    let layers_of = |pin: &str| -> Vec<usize> {
        back.pads
            .iter()
            .filter(|(name, _, _)| name == pin)
            .map(|(_, _, layer)| *layer)
            .collect()
    };
    for pin in ["R1.1", "R1.2", "R2.1", "R2.2"] {
        assert_eq!(layers_of(pin), vec![1], "{pin} is a land of the back layer");
    }
    for pin in ["J1.1", "J1.2", "J1.3"] {
        assert_eq!(
            layers_of(pin),
            vec![0, 1],
            "{pin} passes through the board and stands on both"
        );
    }

    // The net attributes the file declares, each component pin counted once per net even though
    // both faces report the same plated contact.
    assert_eq!(back.nets.len(), 3);
    assert_eq!(back.nets["VIN"], names(&["J1.1", "R1.1"]));
    assert_eq!(back.nets["SENSE"], names(&["J1.2", "R1.2", "R2.1"]));
    assert_eq!(back.nets["RET"], names(&["J1.3", "R2.2"]));
    // And the groups reconstructed from the copper itself agree with them.
    let physical: BTreeSet<BTreeSet<String>> = back.groups.iter().cloned().collect();
    let declared: BTreeSet<BTreeSet<String>> = back.nets.values().cloned().collect();
    assert_eq!(physical, declared);

    // Two BOM groups, of one and two populated references.
    let mut quantities: Vec<&str> = xml
        .match_indices("quantity=\"")
        .map(|(at, _)| {
            let rest = &xml[at + 10..];
            &rest[..rest.find('"').unwrap()]
        })
        .collect();
    quantities.sort();
    assert_eq!(quantities, ["1", "2"]);

    assert_eq!(
        blocks_release(&back, &doc, true, "sha256:source", "sha256:source"),
        vec![],
        "a reviewed, unchanged delivery publishes"
    );
}

/// The two deliberate faults both fail even when the summaries still match: a part reflected
/// about its unchanged origin, and a copper path broken with its net attributes untouched.
#[test]
fn a_reflected_part_and_a_broken_path_both_block() {
    let (mut doc, xml) = delivery();

    // R1 reflected across the horizontal axis through its unchanged origin.
    let reflected = xml.replace("x=\"21\" y=\"-7.54\"", "x=\"21\" y=\"-2.46\"");
    assert_ne!(reflected, xml, "the reflection rewrote one pad");
    let back = read(&reflected);
    assert_eq!(back.placements.len(), 3, "the placement summary still matches");
    assert_eq!(back.holes.len(), 3);
    assert_eq!(back.vias.len(), 1);
    assert_eq!(
        back.nets["SENSE"],
        names(&["J1.2", "R1.2", "R2.1"]),
        "and so do the net assignments"
    );
    let blocked = blocks_release(&back, &doc, true, "sha", "sha");
    assert!(
        blocked
            .iter()
            .any(|b| b.reason.contains("away from the accepted placement")
                && b.objects.contains(&"R1.2".to_string())),
        "the transformed pad centre disagrees: {blocked:?}"
    );

    // A copper path broken with no change to any net attribute.
    let broken = xml.replace(
        "<Features><Line startX=\"21\" startY=\"-7.54\" endX=\"30\" endY=\"-7.54\"><LineDesc lineEnd=\"ROUND\" lineWidth=\"0.25\"/></Line></Features>",
        "",
    );
    assert_ne!(broken, xml, "the break removed one line");
    let back = read(&broken);
    assert_eq!(
        back.nets["SENSE"],
        names(&["J1.2", "R1.2", "R2.1"]),
        "net assignments alone cannot prove physical continuity"
    );
    assert_eq!(back.groups.len(), 4, "the copper now falls into four groups");
    let blocked = blocks_release(&back, &doc, true, "sha", "sha");
    assert!(
        blocked
            .iter()
            .any(|b| b.reason.contains("does not carry the continuity")),
        "{blocked:?}"
    );

    // Editing the source is still available throughout.
    let revision = doc.revision();
    doc.edit(revision, |d| {
        d.nets.get_mut(&2).ok_or("SENSE")?.name = "SENSE".into();
        Ok(())
    })
    .expect("a blocked release never aborts the document");
}

/// A mirrored bottom placement, a missing review and a changed source each block publication with
/// a distinct reason, and the last accepted delivery still publishes.
#[test]
fn each_refusal_has_its_own_reason() {
    let (doc, xml) = delivery();
    let accepted = read(&xml);

    let r1 = xml
        .lines()
        .find(|l| l.contains("<Component refDes=\"R1\""))
        .expect("R1 is placed");
    assert!(
        r1.contains("layerRef=\"B.Cu\""),
        "R1 sits on the back: {r1}"
    );
    let mirrored = read(&xml.replace(r1, &r1.replace("layerRef=\"B.Cu\"", "layerRef=\"F.Cu\"")));
    let faces = blocks_release(&mirrored, &doc, true, "sha", "sha");
    assert!(
        faces
            .iter()
            .any(|b| b.reason.contains("a mirrored bottom placement")
                && b.objects == ["R1".to_string()]),
        "{faces:?}"
    );

    let unreviewed = blocks_release(&accepted, &doc, false, "sha", "sha");
    assert_eq!(unreviewed.len(), 1);
    assert!(
        unreviewed[0].reason.contains("review has not been recorded"),
        "{:?}",
        unreviewed[0]
    );

    let changed = blocks_release(&accepted, &doc, true, "sha:new", "sha:published");
    assert_eq!(changed.len(), 1);
    assert!(
        changed[0].reason.contains("source changed after the review"),
        "{:?}",
        changed[0]
    );
    assert_eq!(changed[0].objects, ["sha:new", "sha:published"]);

    assert_eq!(
        blocks_release(&accepted, &doc, true, "sha", "sha"),
        vec![],
        "the last accepted delivery is restored and publishes"
    );
}

#[test]
fn workshop_readback_preserves_utf8_names_and_bounds_their_bytes() {
    let (_, xml) = delivery();
    let renamed = xml.replace("J1", "Jação_Ω_&amp;_六");
    let back = read(&renamed);
    assert!(back.placements.iter().any(|p| p.0 == "Jação_Ω_&_六"));
    assert!(back.nets.values().any(|pins| pins.contains("Jação_Ω_&_六.1")));
    let limits = ReadLimits { max_bytes: renamed.chars().count(), ..Default::default() };
    assert!(readback_ipc2581(&renamed, limits).unwrap_err().contains("byte read limit"));
    for bad in ["\u{1}", "&#1;", "\u{ffff}"] {
        assert!(readback_ipc2581(&xml.replace("J1", bad), ReadLimits::default()).is_err());
    }
    let other = renamed.replace("UTF-8", "ISO-8859-1");
    assert!(readback_ipc2581(&other, ReadLimits::default()).unwrap_err().contains("expected UTF-8"));
}

/// The reader is bounded and refuses what it will not implement: an oversized document, excessive
/// depth, too many elements, a doctype declaration and an entity reference.
#[test]
fn the_bounded_reader_refuses_what_it_will_not_implement() {
    let (_, xml) = delivery();
    let refuse = |text: &str, limits: ReadLimits, expected: &str| {
        let err = readback_ipc2581(text, limits).expect_err(expected);
        assert!(err.contains(expected), "{err}");
    };
    refuse(
        &xml,
        ReadLimits {
            max_bytes: 64,
            ..Default::default()
        },
        "byte read limit",
    );
    refuse(
        &xml,
        ReadLimits {
            max_depth: 2,
            ..Default::default()
        },
        "element depth limit",
    );
    refuse(
        &xml,
        ReadLimits {
            max_elements: 3,
            ..Default::default()
        },
        "element limit",
    );
    refuse(
        &xml.replace(
            "<IPC-2581",
            "<!DOCTYPE IPC-2581 SYSTEM \"ipc2581.dtd\">\n<IPC-2581",
        ),
        ReadLimits::default(),
        "doctype declaration or DTD refused",
    );
    refuse(
        &xml.replace("<Bom name=\"assembly\">", "<Bom name=\"assembly\">&ext;"),
        ReadLimits::default(),
        "entity reference refused",
    );
    refuse(
        &xml.replace("revision=\"C\"", "revision=\"B\""),
        ReadLimits::default(),
        "unsupported IPC-2581 revision",
    );
    refuse(
        &xml.replace(" xmlns=\"http://webstds.ipc.org/2581\"", ""),
        ReadLimits::default(),
        "does not declare the IPC-2581 namespace",
    );
    refuse(
        &xml.replace("</IPC-2581>", ""),
        ReadLimits::default(),
        "unclosed element",
    );
    // An external entity declaration travels inside a doctype, so the doctype refusal covers it.
    refuse(
        &xml.replace(
            "<IPC-2581",
            "<!DOCTYPE IPC-2581 [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]>\n<IPC-2581",
        ),
        ReadLimits::default(),
        "doctype declaration or DTD refused",
    );
    // One attribute value past the per-value bound.
    refuse(
        &xml,
        ReadLimits {
            max_attr_bytes: 2,
            ..Default::default()
        },
        "past the 2 byte limit",
    );
    // A close tag that does not match the open one is an error, not silence.
    refuse(
        &xml.replace("</IPC-2581>", "</Gerber>"),
        ReadLimits::default(),
        "closed by",
    );
}

/// The defect this reader was rewritten to fix: a delivery whose reference needs an XML escape is
/// read, not refused. An entity nothing defines is still refused, by name.
#[test]
fn an_escaped_ampersand_reads_back_and_an_unknown_entity_does_not() {
    let (_, xml) = delivery();

    let escaped = xml.replace("<Component refDes=\"R1\"", "<Component refDes=\"R&amp;D-1\"");
    assert_ne!(escaped, xml, "the escape rewrote one reference");
    let back = readback_ipc2581(&escaped, ReadLimits::default())
        .expect("a well-formed &amp; is read, not refused");
    assert!(
        back.placements
            .iter()
            .any(|(reference, _, _, _)| reference == "R&D-1"),
        "&amp; resolved to & in the reference: {:?}",
        back.placements
    );

    let unknown = xml.replace("<Component refDes=\"R1\"", "<Component refDes=\"&nope;\"");
    let why = readback_ipc2581(&unknown, ReadLimits::default())
        .expect_err("an entity nothing defines is refused");
    assert!(why.contains("&nope;"), "the refusal names the entity: {why}");
}

/// The Gerber profile keeps its two-layer file set and extends to a deeper stack with its job
/// file; the independent review reconstructs the card from the delivered files.
#[test]
fn the_delivered_files_review_on_two_layers_and_extend_beyond_them() {
    let doc = divider_board().unwrap();
    let files = export(&doc, doc.revision()).expect("the two-layer delivery");
    let expected: BTreeSet<&str> = [
        "top.gbr",
        "bottom.gbr",
        "mask-top.gbr",
        "mask-bottom.gbr",
        "profile.gbr",
        "plated.xnc",
        "netlist.d356",
        "placement.csv",
        "bom.csv",
        "revision.txt",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        files.keys().map(String::as_str).collect::<BTreeSet<&str>>(),
        expected,
        "the legacy file set is unchanged"
    );
    assert!(
        // y up and the turn reversed with it, as KiCad's own position file states a placement.
        files["placement.csv"].contains("\"R1\",\"R_Test\",21.000000,-5.000000,270,Bottom"),
        "{}",
        files["placement.csv"]
    );
    assert!(
        files["top.gbr"].contains("%ADD10R,1.800000X1.800000*%")
            || files["top.gbr"].contains("R,1.800000X1.800000"),
        "the square first pad is a rectangular aperture"
    );
    // The reviewer is the independent reader: it takes the faces from the document and the
    // delivery from the files, so a mirrored land written onto the wrong artwork is a missing
    // flash to it. A clean review of this card is the proof that both agree about R1 and R2.
    let review = compare(&doc, &files).expect("the delivery reviews");
    assert_eq!(
        (review.packages, review.holes, review.terminals, review.nets),
        (3, 4, 7, 3),
        "three packages, four plated holes, seven terminals, three nets"
    );
    assert_eq!(
        review.mask_openings, 10,
        "and the two masks are read as well: three lands opened on both faces, four on one"
    );

    // Beyond two layers: one artwork per copper layer, plus the Gerber X2 job file.
    let four = Layers::stack(
        ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
    )
    .unwrap();
    let deep = export_stack(&doc, doc.revision(), &four).expect("a four-layer delivery");
    for name in [
        "top.gbr",
        "inner-2-In1.Cu.gbr",
        "inner-3-In2.Cu.gbr",
        "bottom.gbr",
        "job.gbrjob",
    ] {
        assert!(deep.contains_key(name), "missing {name}");
    }
    assert!(deep["job.gbrjob"].contains("Gerber X2"), "the selected dialect");
    assert!(
        deep["job.gbrjob"].contains("millimetres"),
        "and the coordinate convention"
    );
    assert!(deep["revision.txt"].contains("F.Cu In1.Cu In2.Cu B.Cu"));
    assert!(
        export_stack(&doc, doc.revision(), &Layers::two_sided()).is_ok(),
        "the two-layer stack is the same delivery plus its job file"
    );
    assert!(
        export(&doc, doc.revision() + 1).is_err(),
        "a stale revision is refused"
    );
}

/// The D-356 access digits of one pin: the two columns after the `A`, read beside the reference
/// and the pin at the columns `read_netlist` itself reads them at. `00` is accessible from either
/// face, `01` from the front only and `02` from the back only.
fn access(netlist: &str, reference: &str, pin: &str) -> String {
    let record = netlist
        .lines()
        .find(|l| l.len() > 41 && l[20..26].trim_end() == reference && l[27..31].trim_end() == pin)
        .unwrap_or_else(|| panic!("no test record for {reference} pin {pin} in\n{netlist}"));
    assert_eq!(
        &record[38..39],
        "A",
        "the access field opens with A: {record}"
    );
    record[39..41].to_string()
}

/// The D-356 `R` digits of one pin: the three columns after the `R`, which state the land's
/// orientation in whole degrees. The record's columns are the fixed ones `read_netlist` reads,
/// so this reads the field rather than searching the line for it.
fn stated_turn(netlist: &str, reference: &str, pin: &str) -> String {
    let record = netlist
        .lines()
        .find(|l| l.len() > 71 && l[20..26].trim_end() == reference && l[27..31].trim_end() == pin)
        .unwrap_or_else(|| panic!("no test record for {reference} pin {pin} in\n{netlist}"));
    assert_eq!(
        &record[67..68],
        "R",
        "the rotation field opens with R: {record}"
    );
    record[68..71].to_string()
}

/// How many openings one mask artwork carries: a mask states nothing but its openings.
fn openings(artwork: &str) -> usize {
    artwork.matches("D03*").count()
}

/// A mirrored package sits on the back of the board, so its surface lands are copper and mask on
/// the back and on nothing in front. R1 and R2 of the accepted card are mirrored and state their
/// lands on `F.Cu`, `F.Mask` and `F.Paste` in their own package; J1 is unmirrored and its lands
/// pass through the board. The delivery has to put each where the part actually is, and the
/// placement list and the test records have to say the same thing as the artworks.
#[test]
fn a_mirrored_surface_land_is_delivered_on_the_back_face() {
    let doc = divider_board().expect("the accepted card");
    let files = export(&doc, doc.revision()).expect("the two-layer delivery");
    let d = doc.design();

    // What the packages themselves state, which is the front: the flip is the placement's.
    for label in ["R1", "R2"] {
        let i = d
            .instances
            .values()
            .find(|i| i.label == label)
            .unwrap_or_else(|| panic!("no occurrence {label}"));
        assert!(i.mirrored, "{label} is mirrored onto the back");
        for t in d.parts[&i.part].terminals.values() {
            assert!(!t.hole().through(), "{label} carries surface lands");
            assert_eq!(t.layers().copper, ["F.Cu"], "stated on the front");
            assert_eq!(t.layers().mask, ["F.Mask"]);
            assert_eq!(t.layers().paste, ["F.Paste"]);
        }
    }

    // Their copper is delivered on the back artwork, and none of it on the front.
    for pin in ["R1,1", "R1,2", "R2,1", "R2,2"] {
        let flash = format!("%TO.P,{pin}*%");
        assert!(
            files["bottom.gbr"].contains(&flash),
            "{pin} is copper on the back: {}",
            files["bottom.gbr"]
        );
        assert!(
            !files["top.gbr"].contains(&flash),
            "and nothing of {pin} is on the front: {}",
            files["top.gbr"]
        );
    }
    // Including the aperture that states the 1.2 mm square land, on the back copper and the back
    // mask alone. An unmirrored land is untouched: J1's own apertures stay on the front.
    const MIRRORED_LAND: &str = "R,1.200000X1.200000";
    for name in ["bottom.gbr", "mask-bottom.gbr"] {
        assert!(
            files[name].contains(MIRRORED_LAND),
            "{name}: {}",
            files[name]
        );
    }
    for name in ["top.gbr", "mask-top.gbr"] {
        assert!(
            !files[name].contains(MIRRORED_LAND),
            "{name}: {}",
            files[name]
        );
    }
    for pin in ["J1,1", "J1,2", "J1,3"] {
        let flash = format!("%TO.P,{pin}*%");
        assert!(
            files["top.gbr"].contains(&flash) && files["bottom.gbr"].contains(&flash),
            "{pin} passes through the board and is copper on both faces"
        );
    }

    // The mask follows the copper: three through-hole lands opened on both faces, and the four
    // mirrored surface lands opened on the back only.
    assert_eq!(
        openings(&files["mask-top.gbr"]),
        3,
        "{}",
        files["mask-top.gbr"]
    );
    assert_eq!(
        openings(&files["mask-bottom.gbr"]),
        7,
        "{}",
        files["mask-bottom.gbr"]
    );

    // This profile writes no paste artwork at all, and says so in the revision note; the face a
    // mirrored land's paste belongs to is the back, with its copper and its mask.
    assert!(
        files.keys().all(|name| !name.contains("paste")),
        "the profile carries no paste stencil: {:?}",
        files.keys().collect::<Vec<_>>()
    );
    assert!(files["revision.txt"].contains("No paste"));

    // The placement list states the face the body sits on, and the test records the face a probe
    // reaches. Both agree with the artworks above.
    for label in ["R1", "R2"] {
        assert!(
            files["placement.csv"]
                .lines()
                .any(|l| l.starts_with(&format!("\"{label}\",")) && l.ends_with(",Bottom")),
            "{label} is placed on the bottom: {}",
            files["placement.csv"]
        );
    }
    assert!(
        files["placement.csv"]
            .lines()
            .any(|l| l.starts_with("\"J1\",") && l.ends_with(",Top")),
        "J1 is placed on the top: {}",
        files["placement.csv"]
    );
    let netlist = &files["netlist.d356"];
    for (reference, pin) in [("R1", "1"), ("R1", "2"), ("R2", "1"), ("R2", "2")] {
        assert_eq!(
            access(netlist, reference, pin),
            "02",
            "{reference} pin {pin} is probed from the back, where its copper is"
        );
    }
    for pin in ["1", "2", "3"] {
        assert_eq!(
            access(netlist, "J1", pin),
            "00",
            "a plated hole is probed from either face"
        );
    }

    // And the independent reader agrees, which is the whole claim: it takes each land's face from
    // the document and finds the delivered flash on that artwork.
    compare(&doc, &files).expect("the mirrored card reviews clean");
}

/// The ten legacy file names, in the order the two-layer delivery is published.
const LEGACY_FILES: [&str; 10] = [
    "top.gbr",
    "bottom.gbr",
    "mask-top.gbr",
    "mask-bottom.gbr",
    "profile.gbr",
    "plated.xnc",
    "netlist.d356",
    "placement.csv",
    "bom.csv",
    "revision.txt",
];

/// The body of the aperture macro named `name`, without its `%AM` header and closing `%`.
fn aperture_macro(artwork: &str, name: &str) -> String {
    let head = format!("%AM{name}*\n");
    let at = artwork
        .find(&head)
        .unwrap_or_else(|| panic!("no macro {name} in\n{artwork}"));
    let rest = &artwork[at + head.len()..];
    let end = rest.find("%\n").expect("an unterminated aperture macro");
    rest[..end].to_string()
}

/// The `%ADD` definition of the first aperture whose text starts with `prefix`.
fn aperture_definition(artwork: &str, prefix: &str) -> String {
    artwork
        .lines()
        .filter_map(|l| l.strip_prefix("%ADD")?.strip_suffix("*%"))
        .map(|d| d.trim_start_matches(|c: char| c.is_ascii_digit()).to_owned())
        .find(|d| d.starts_with(prefix))
        .unwrap_or_else(|| panic!("no aperture starting {prefix} in\n{artwork}"))
}

/// Millimetre text as nanometres, for reading a macro or a region back.
fn nm(text: &str) -> i64 {
    (text.trim().parse::<f64>().expect("a millimetre number") * 1e6).round() as i64
}

/// The rounded-rectangle land the shaped card carries: 2 mm by 1 mm on a 0.25 mm corner.
fn rounded() -> Land {
    Land::RoundRect {
        size: [2_000_000, 1_000_000],
        radius: 250_000,
    }
}
/// The outlined land the shaped card carries: a convex five-vertex ring with a peaked top.
fn outlined() -> Land {
    Land::Polygon {
        outline: vec![
            [-600_000, -600_000],
            [600_000, -600_000],
            [600_000, 600_000],
            [0, 900_000],
            [-600_000, 600_000],
        ],
    }
}

/// The card with one more occurrence carrying `first` and `second` as its two lands, and one
/// filled 3 by 2 mm copper region on the back at `pour`, poured on net `pour_net`.
fn card(first: Land, second: Land, pour: Point, pour_net: u64) -> lince_ecad::Document {
    turned_card(first, second, pour, pour_net, 0)
}

/// That same card with its first land turned `first_mdeg` thousandths of a degree in its package,
/// which is the orientation the land then has on the board: the occurrence is unturned.
fn turned_card(
    first: Land,
    second: Land,
    pour: Point,
    pour_net: u64,
    first_mdeg: i32,
) -> lince_ecad::Document {
    let mut doc = divider_board().expect("the accepted card");
    let revision = doc.revision();
    doc.edit(revision, |d| {
        let terminal =
            |pin: &str, offset: lince_ecad::Point, land: lince_ecad::Land, mdeg: i32| {
                lince_ecad::Terminal {
                    label: pin.into(),
                    pin: pin.into(),
                    pad: pin.into(),
                    pins: vec![pin.into()],
                    role: lince_ecad::Role::Passive,
                    offset,
                    diameter: land.min_extent(),
                    side: Side::Top,
                    layers: lince_ecad::LayerSet::for_side(&Side::Top),
                    land,
                    hole: Hole::None,
                    rotation_mdeg: mdeg,
                    ..lince_ecad::Terminal::default()
                }
            };
        d.parts.insert(
            9,
            lince_ecad::Part {
                library: "Ailuros".into(),
                version: "1".into(),
                license: "CC-BY-4.0".into(),
                symbol: "Shaped".into(),
                footprint: "Shaped".into(),
                terminals: std::collections::BTreeMap::from([
                    (1, terminal("1", [0, 0], first.clone(), first_mdeg)),
                    (2, terminal("2", [0, 2_000_000], second.clone(), 0)),
                ]),
            },
        );
        d.instances.insert(
            4,
            lince_ecad::Instance::placed(9, 1, "U4".into(), [0, 0], [35_000_000, 20_000_000]),
        );
        d.board.copper.insert(
            8,
            lince_ecad::Copper::new(
                pour_net,
                pour,
                lince_ecad::Shape::Region {
                    outline: vec![
                        [0, 0],
                        [3_000_000, 0],
                        [3_000_000, 2_000_000],
                        [0, 2_000_000],
                    ],
                    side: Side::Bottom,
                },
            ),
        );
        Ok(())
    })
    .expect("the shaped occurrence and the pour are authored");
    doc
}

/// The card with one more occurrence carrying a rounded-rectangle land and an outlined land,
/// and one filled copper region on the back.
fn shaped_card() -> lince_ecad::Document {
    card(rounded(), outlined(), [34_000_000, 2_000_000], 3)
}

/// That card's extra occurrence turned `placement_mdeg` on the board and mirrored or not, with a
/// 2 by 1 mm rectangular land turned `land_mdeg` inside its own package. The two angles compose
/// into the one orientation the land has on the board, and the mirror reverses the land's own.
fn oriented_card(land_mdeg: i32, placement_mdeg: i32, mirrored: bool) -> lince_ecad::Document {
    let mut doc = turned_card(
        Land::Rect {
            size: [2_000_000, 1_000_000],
        },
        outlined(),
        [34_000_000, 2_000_000],
        3,
        land_mdeg,
    );
    let revision = doc.revision();
    doc.edit(revision, |d| {
        let i = d.instances.get_mut(&4).ok_or("the shaped occurrence")?;
        i.rotation_mdeg = placement_mdeg;
        i.mirrored = mirrored;
        Ok(())
    })
    .expect("the occurrence takes its board pose");
    doc
}

/// Gerber X2 carries every land this crate holds. A rounded rectangle is an aperture macro of
/// two centre lines and four corner circles; an outlined land is an aperture macro with an
/// outline primitive whose vertex list closes; a filled region is `G36` … `G37`. The ten legacy
/// file names and every aperture the writer already emitted are untouched.
#[test]
fn every_land_and_every_region_is_written_as_gerber() {
    // Nothing about the accepted card changes: the same ten files, the same apertures, and no
    // macro or region anywhere in them.
    let card = divider_board().unwrap();
    let plain = export(&card, card.revision()).expect("the two-layer delivery");
    assert_eq!(
        plain.keys().map(String::as_str).collect::<BTreeSet<&str>>(),
        LEGACY_FILES.into_iter().collect::<BTreeSet<&str>>(),
        "the legacy file set is unchanged"
    );
    assert!(
        plain["top.gbr"].contains("%ADD10R,1.800000X1.800000*%"),
        "the square first pad keeps its rectangular aperture"
    );
    assert!(
        plain["top.gbr"].contains("%ADD11C,1.800000*%"),
        "and the round land keeps its circular aperture byte for byte"
    );
    for (name, text) in &plain {
        assert!(
            !text.contains("%AM") && !text.contains("G36*"),
            "{name} needs no macro and no region"
        );
    }

    let doc = shaped_card();
    let files = export(&doc, doc.revision()).expect("the shaped delivery");
    assert_eq!(
        files.keys().map(String::as_str).collect::<BTreeSet<&str>>(),
        LEGACY_FILES.into_iter().collect::<BTreeSet<&str>>(),
        "a rounded land, an outlined land and a pour keep the same ten names"
    );
    let top = &files["top.gbr"];
    assert!(
        top.contains("%ADD10R,1.800000X1.800000*%") && top.contains("%ADD11C,1.800000*%"),
        "the apertures that already existed are unchanged"
    );

    // The rounded rectangle: one shared macro, instantiated with width, height, corner radius
    // and board orientation.
    let rounded = aperture_macro(top, "LINCERNDRECT");
    let primitives: Vec<&str> = rounded.lines().collect();
    assert_eq!(primitives.len(), 6, "two centre lines and four corners: {rounded}");
    assert!(
        primitives[..2].iter().all(|p| p.starts_with("21,1,")),
        "centre line primitives: {rounded}"
    );
    assert!(
        primitives[2..].iter().all(|p| p.starts_with("1,1,")),
        "corner circle primitives: {rounded}"
    );
    assert!(
        primitives.iter().all(|p| p.ends_with("*")),
        "every primitive is terminated: {rounded}"
    );
    assert_eq!(
        aperture_definition(top, "LINCERNDRECT"),
        "LINCERNDRECT,2.000000X1.000000X0.250000X0",
        "2 mm by 1 mm, a 0.25 mm corner, unturned on the board"
    );

    // The outlined land: its own macro, an outline primitive, and a vertex list that closes
    // on the extent the land actually has.
    let name = aperture_definition(top, "LINCEOUT");
    let outlined = aperture_macro(top, &name);
    let fields: Vec<&str> = outlined
        .trim_end()
        .trim_end_matches('*')
        .split(',')
        .collect();
    assert_eq!(fields[0], "4", "an outline primitive");
    assert_eq!(fields[1], "1", "exposed");
    assert_eq!(fields[2], "5", "five vertices");
    let last = fields.len() - 1;
    assert_eq!(fields[last], "0", "no macro rotation");
    let points: Vec<[i64; 2]> = fields[3..last]
        .chunks(2)
        .map(|p| [nm(p[0]), nm(p[1])])
        .collect();
    assert_eq!(points.len(), 6, "five vertices and the repeated first one");
    assert_eq!(points[0], points[5], "the contour closes");
    let span = |k: usize| {
        points.iter().map(|p| p[k]).max().unwrap() - points.iter().map(|p| p[k]).min().unwrap()
    };
    assert_eq!([span(0), span(1)], [1_200_000, 1_500_000], "the land's own extent");

    // The filled region: a contour between G36 and G37, with no aperture of its own.
    let bottom = &files["bottom.gbr"];
    let start = bottom.find("G36*\n").expect("a region opens");
    let end = bottom.find("G37*\n").expect("a region closes");
    assert!(start < end, "G36 precedes G37");
    let contour: Vec<(&str, [i64; 2])> = bottom[start + 5..end]
        .lines()
        .map(|l| {
            let (body, op) = l.split_at(l.len() - 4);
            let (x, y) = body
                .trim_start_matches('X')
                .split_once('Y')
                .expect("an artwork position");
            (op, [x.parse().unwrap(), y.parse().unwrap()])
        })
        .collect();
    assert_eq!(contour.len(), 5, "four corners and the closing draw");
    assert_eq!(contour[0].0, "D02*", "the contour starts with a move");
    assert!(
        contour[1..].iter().all(|(op, _)| *op == "D01*"),
        "and continues in draws"
    );
    assert_eq!(
        contour[0].1, contour[4].1,
        "the contour returns to where it started"
    );
    assert_eq!(
        contour[0].1,
        [34_000_000, -2_000_000],
        "at the pour's own origin, (34, 2) mm on the board, y up in the artwork"
    );
    assert!(
        !bottom[start..end].contains("D1"),
        "a region selects no aperture"
    );
}

/// Twice the shoelace area of a closed ring, exactly, in square nanometres.
fn double_area(points: &[[i64; 2]]) -> i128 {
    let mut total = 0i128;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        total += i128::from(a[0]) * i128::from(b[1]) - i128::from(b[0]) * i128::from(a[1]);
    }
    total.abs()
}

/// The vertices of the outline aperture macro `name` carries, without its repeated first point.
fn outline_vertices(artwork: &str, name: &str) -> Vec<[i64; 2]> {
    let body = aperture_macro(artwork, name);
    let fields: Vec<&str> = body.trim_end().trim_end_matches('*').split(',').collect();
    let last = fields.len() - 1;
    let mut points: Vec<[i64; 2]> = fields[3..last]
        .chunks(2)
        .map(|p| [nm(p[0]), nm(p[1])])
        .collect();
    assert_eq!(points.first(), points.last(), "the contour closes");
    points.pop();
    points
}

/// The independent review reads back what the writer now emits. The accepted card, which has
/// neither a macro nor a region, reviews exactly as it did before any of this existed.
#[test]
fn the_shaped_delivery_reads_back_and_reviews() {
    let plain = divider_board().unwrap();
    let delivered = export(&plain, plain.revision()).unwrap();
    for (name, text) in &delivered {
        assert!(
            !text.contains("%AM") && !text.contains("G36*"),
            "{name} carries no macro and no region"
        );
    }
    let before = compare(&plain, &delivered).expect("the accepted card reviews");
    assert_eq!(
        (before.packages, before.holes, before.terminals, before.nets),
        (3, 4, 7, 3),
        "a delivery with no macro and no region reviews exactly as it always did"
    );
    assert_eq!(before.mask_openings, 10, "masks included");

    let doc = shaped_card();
    let files = export(&doc, doc.revision()).expect("the shaped delivery");
    let review = compare(&doc, &files).expect("the shaped delivery reviews");
    assert_eq!(
        (review.packages, review.holes, review.terminals, review.nets),
        (4, 4, 9, 3),
        "four packages, four plated holes, nine terminals, the three groups intact"
    );
    assert_eq!(
        review.mask_openings, 12,
        "the two shaped lands are opened over as well, by the very same macros"
    );

    // Both shaped lands are flashed at their own pad centres, as macro apertures.
    let top = &files["top.gbr"];
    assert!(
        top.contains("X35000000Y-20000000D03*") && top.contains("X35000000Y-22000000D03*"),
        "the two shaped pads are flashed where the occurrence puts them, y up"
    );
    // The rounded land keeps the extent it was authored with: the reconstruction is compared
    // against the document itself, so moving the flash or changing any macro argument is caught.
    for (from, to) in [
        (
            "LINCERNDRECT,2.000000X1.000000X0.250000X0",
            "LINCERNDRECT,2.100000X1.000000X0.250000X0",
        ),
        (
            "LINCERNDRECT,2.000000X1.000000X0.250000X0",
            "LINCERNDRECT,2.000000X1.000000X0.300000X0",
        ),
        ("X35000000Y-20000000D03*", "X35100000Y-20000000D03*"),
    ] {
        let mut altered = files.clone();
        altered.insert("top.gbr".into(), top.replacen(from, to, 1));
        assert_ne!(altered["top.gbr"], *top, "the mutation rewrote {from}");
        let why = compare(&doc, &altered).err().expect(from);
        assert!(why.contains("incorrect TO.P or land"), "{from}: {why}");
    }
}

/// Where a rounded rectangle degenerates the writer states it exactly, and the reader reads back
/// the shape the writer meant: no corner at all is a rectangle, and a corner of half the narrow
/// side is a stadium.
#[test]
fn a_degenerate_rounded_land_reads_back_as_the_shape_it_is() {
    for (radius, definition) in [(0, "R,2.000000X1.000000"), (500_000, "O,2.000000X1.000000")] {
        let doc = card(
            Land::RoundRect {
                size: [2_000_000, 1_000_000],
                radius,
            },
            outlined(),
            [34_000_000, 2_000_000],
            3,
        );
        let files = export(&doc, doc.revision()).expect("the degenerate delivery");
        assert!(
            files["top.gbr"].contains(&format!("{definition}*%")),
            "a corner radius of {radius} nm is written {definition}: {}",
            files["top.gbr"]
        );
        assert!(
            !files["top.gbr"].contains("LINCERNDRECT"),
            "{definition} needs no aperture macro"
        );
        let review = compare(&doc, &files).expect("the degenerate land reviews");
        assert_eq!((review.packages, review.terminals, review.nets), (4, 9, 3));
    }
}

/// An outlined land round trips through its own aperture macro, non-convex ones included. The
/// vertices are carried on the micrometre grid both ways, so the tolerance on the reconstructed
/// area is zero: it is the authored area exactly.
#[test]
fn an_outlined_land_round_trips_even_when_it_is_not_convex() {
    let notched = Land::Polygon {
        outline: vec![
            [-600_000, -600_000],
            [600_000, -600_000],
            [600_000, 600_000],
            [0, 0],
            [-600_000, 600_000],
        ],
    };
    for land in [outlined(), notched] {
        let Land::Polygon { outline } = land.clone() else {
            unreachable!("both lands are outlined")
        };
        let doc = card(rounded(), land, [34_000_000, 2_000_000], 3);
        let files = export(&doc, doc.revision()).expect("the outlined delivery");
        let top = &files["top.gbr"];
        let vertices = outline_vertices(top, &aperture_definition(top, "LINCEOUT"));
        // The artwork states y up, so each vertex is the authored one reflected, which reverses
        // the ring's turning sense but never its size.
        let up: Vec<[i64; 2]> = outline.iter().map(|&[x, y]| [x, -y]).collect();
        assert_eq!(
            vertices, up,
            "the delivered vertex list is the authored ring, y up"
        );
        assert_eq!(
            double_area(&vertices),
            double_area(&outline),
            "and so the reconstructed area is the authored one, to the nanometre"
        );
        let review = compare(&doc, &files).expect("the outlined land reviews");
        assert_eq!((review.packages, review.terminals, review.nets), (4, 9, 3));
    }
}

/// A filled region round trips carrying its own net, and a region poured over a pad of another
/// net is reported as the short it is. This is the case no review of this delivery could reach
/// before regions were read at all.
#[test]
fn a_region_round_trips_with_its_net_and_a_pour_over_another_net_is_a_short() {
    // A pour on RET that reaches the RET track.
    let doc = card(rounded(), outlined(), [20_000_000, 9_000_000], 3);
    let files = export(&doc, doc.revision()).expect("the poured delivery");
    assert!(
        files["bottom.gbr"].contains("%TO.N,RET*%\nG36*\n"),
        "the region carries its net attribute: {}",
        files["bottom.gbr"]
    );
    let review = compare(&doc, &files).expect("a pour on its own net reviews");
    assert_eq!(
        (review.packages, review.holes, review.terminals, review.nets),
        (4, 4, 9, 3),
        "the pour joins the net it declares and the three groups stand"
    );

    // The same pour laid over R1's VIN pad, still declaring RET.
    let doc = card(rounded(), outlined(), [20_000_000, 4_000_000], 3);
    let files = export(&doc, doc.revision()).expect("the shorted delivery");
    let why = compare(&doc, &files)
        .err()
        .expect("copper poured over another net is a short");
    assert!(
        why.contains("short") && why.contains("RET") && why.contains("VIN"),
        "the refusal names both nets: {why}"
    );
}

/// The Gerber reader is bounded and refuses by name every construct it does not implement.
#[test]
fn the_gerber_reader_refuses_what_it_will_not_read() {
    const HEADER: &str = "%FSLAX46Y46*%\n%MOMM*%\n%TF.FileFunction,Copper,L1,Top*%\n%LPD*%\n";
    const POUR: &str = "%TO.N,RET*%\nG36*\nX1000000Y1000000D02*\nX2000000Y1000000D01*\nX2000000Y2000000D01*\nX1000000Y1000000D01*\nG37*\n%TD*%\n";
    let doc = shaped_card();
    let files = export(&doc, doc.revision()).expect("the shaped delivery");
    let top = files["top.gbr"].clone();
    let bottom = files["bottom.gbr"].clone();
    let refuse = |name: &str, text: String, expected: &str| {
        assert_ne!(
            text, files[name],
            "the mutation for {expected} rewrote {name}"
        );
        let mut altered = files.clone();
        altered.insert(name.into(), text);
        let why = compare(&doc, &altered).err().expect(expected);
        assert!(why.contains(expected), "{expected}: {why}");
    };
    let with_macro = |body: String| top.replacen(HEADER, &format!("{HEADER}{body}"), 1);

    // A contour that never returns to where it started, and a flash where only draws belong.
    refuse(
        "bottom.gbr",
        bottom.replacen("X34000000Y-2000000D01*", "X34000000Y-2500000D01*", 1),
        "does not close on its first point",
    );
    refuse(
        "bottom.gbr",
        bottom.replacen("G36*\n", "G36*\nX35000000Y3000000D03*\n", 1),
        "inside a G36 region",
    );
    // A primitive this reader does not implement, and an unexposed one, are refused by name
    // rather than guessed at; so is an %ADD of a macro the artwork never defines.
    refuse(
        "top.gbr",
        top.replacen("21,1,", "22,1,", 1),
        "primitive 22 is not implemented",
    );
    refuse("top.gbr", top.replacen("21,1,", "21,0,", 1), "exposure 0");
    refuse(
        "top.gbr",
        top.replacen("%AMLINCERNDRECT*", "%AMLINCEOTHER*", 1),
        "no aperture macro of this artwork defines",
    );

    // Each bound, named by what was exceeded.
    let mut fills = String::new();
    for i in 0..MAX_MACROS {
        write!(fills, "%AMLINCEFILL{i}*\n1,1,1.000000,0,0,0*\n%\n").unwrap();
    }
    refuse("top.gbr", with_macro(fills), "macro limit");
    refuse(
        "top.gbr",
        with_macro(format!(
            "%AMLINCELONG*\n1,1,1.000000,0,0,{}*\n%\n",
            "0".repeat(MAX_MACRO_BYTES)
        )),
        "byte body limit",
    );
    refuse(
        "top.gbr",
        with_macro(format!(
            "%AMLINCEMANY*\n{}%\n",
            "1,1,1.000000,0,0,0*\n".repeat(MAX_MACRO_PRIMITIVES + 1)
        )),
        "primitive limit",
    );
    refuse(
        "top.gbr",
        top.replacen("4,1,5,", &format!("4,1,{},", MAX_OUTLINE_VERTICES + 1), 1),
        "vertex limit",
    );
    refuse(
        "bottom.gbr",
        bottom.replacen(
            "G01*\n",
            &format!("G01*\n{}", POUR.repeat(MAX_REGIONS + 1)),
            1,
        ),
        "region limit",
    );
}

/// Restate the aperture that the flash line `at` selects in `artwork` as the aperture macro
/// `name`, whose body is `body`. The D-code is read out of the artwork itself, so this does not
/// depend on how the writer chose to state that land.
fn restate(artwork: &str, at: &str, name: &str, body: &str) -> String {
    let lines: Vec<&str> = artwork.lines().collect();
    let flash = lines
        .iter()
        .position(|l| *l == at)
        .unwrap_or_else(|| panic!("no flash {at} in\n{artwork}"));
    let tool = lines[..flash]
        .iter()
        .rev()
        .find(|l| l.starts_with('D') && l.ends_with('*'))
        .expect("the flash selects an aperture");
    let head = format!("%ADD{}", tool.trim_start_matches('D').trim_end_matches('*'));
    let old = lines
        .iter()
        .find(|l| {
            l.strip_prefix(&head)
                .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
        })
        .expect("the selected aperture is defined")
        .to_string();
    let restated = artwork.replacen(&format!("{old}\n"), &format!("{head}{name}*%\n"), 1);
    assert_ne!(restated.as_str(), artwork, "the aperture {old} was restated");
    restated.replacen("%LPD*%\n", &format!("%LPD*%\n%AM{name}*\n{body}%\n"), 1)
}

/// A land turned in the board frame is delivered as a centre-line macro, and this reader
/// reconstructs its extent and its orientation out of that macro: a turned rectangle is one
/// centre line, a turned stadium is a centre-line core with a circle capping each end at a radius
/// of half the narrow side. Both are compared against the document's own parameters, so changing
/// the stated width or the stated rotation by one step is caught.
#[test]
fn a_turned_land_reads_back_from_its_centre_line_macro() {
    // The artwork states y up, so the land turned 30 degrees on the board is flashed at
    // (35, -20) mm and turned 330 degrees there, as KiCad writes a land it stores at -30.
    const FLASH: &str = "X35000000Y-20000000D03*";
    for (land, name, body) in [
        (
            Land::Rect {
                size: [2_000_000, 1_000_000],
            },
            "LINCETURNEDRECT",
            "21,1,2.000000,1.000000,0,0,330*\n".to_string(),
        ),
        (
            Land::Oval {
                size: [2_000_000, 1_000_000],
            },
            "LINCETURNEDOVAL",
            concat!(
                "21,1,1.000000,1.000000,0,0,330*\n",
                "1,1,1.000000,0.500000,0.000000,330*\n",
                "1,1,1.000000,-0.500000,0.000000,330*\n",
            )
            .to_string(),
        ),
    ] {
        let doc = turned_card(land, outlined(), [34_000_000, 2_000_000], 3, 30_000);
        let plain = export(&doc, doc.revision()).expect("the turned delivery");
        // The copper and the mask both state the land, so both are restated: an axis-aligned
        // opening would not cover a land turned thirty degrees, and the review says so.
        let stated = |files: &lince_ecad::fabrication::Files, body: &str| {
            let mut out = files.clone();
            for artwork in ["top.gbr", "mask-top.gbr"] {
                out.insert(artwork.into(), restate(&files[artwork], FLASH, name, body));
            }
            out
        };
        let files = stated(&plain, &body);
        let review = compare(&doc, &files).unwrap_or_else(|why| {
            panic!("the turned land reads back from {name}: {why}\n{}", files["top.gbr"])
        });
        assert_eq!(
            (review.packages, review.terminals, review.nets, review.mask_openings),
            (4, 9, 3, 12),
            "the turned land reviews with its own mask opening over it"
        );

        // One step of extent and one step of orientation are both caught.
        for (from, to) in [
            ("2.000000,1.000000,0,0,330*", "2.100000,1.000000,0,0,330*"),
            ("1.000000,1.000000,0,0,330*", "1.100000,1.000000,0,0,330*"),
            (",0,0,330*", ",0,0,331*"),
        ] {
            if !body.contains(from) {
                continue;
            }
            let altered = stated(&plain, &body.replacen(from, to, 1));
            let why = compare(&doc, &altered)
                .err()
                .unwrap_or_else(|| panic!("{name}: {from} became {to} unnoticed"));
            // Either the reconstruction no longer matches the land, or the altered primitives no
            // longer make a union this reader will prove convex. Both name the defect.
            assert!(
                why.contains("incorrect TO.P or land") || why.contains(name),
                "{name}: {from} became {to}: {why}"
            );
        }
    }
}

/// A macro whose union is genuinely not convex — two squares side by side — is refused with its
/// own name, never hulled. The hull would state copper between the two squares that the delivery
/// does not carry, and an overstatement in a reviewer hides the very short it invents.
#[test]
fn a_macro_whose_union_is_not_convex_is_refused_by_name() {
    const SPLIT: &str = concat!(
        "%AMLINCESPLIT*\n",
        "21,1,1.000000,1.000000,-2.000000,0.000000,0*\n",
        "21,1,1.000000,1.000000,2.000000,0.000000,0*\n",
        "%\n",
        "%ADD99LINCESPLIT*%\n",
    );
    let doc = shaped_card();
    let files = export(&doc, doc.revision()).expect("the shaped delivery");
    let mut altered = files.clone();
    altered.insert(
        "top.gbr".into(),
        files["top.gbr"].replacen("%LPD*%\n", &format!("%LPD*%\n{SPLIT}"), 1),
    );
    assert_ne!(altered["top.gbr"], files["top.gbr"], "the macro was spliced in");
    let why = compare(&doc, &altered)
        .err()
        .expect("two separated squares are not one convex land");
    assert!(
        why.contains("LINCESPLIT") && why.contains("not proved convex"),
        "the refusal names the macro and the reason: {why}"
    );

    // The rounded land of the same delivery is the one union this reader does prove, so it is
    // still read exactly rather than refused with it.
    assert!(
        compare(&doc, &files).is_ok(),
        "the rounded-rectangle construction is still proved"
    );
}

/// The solder mask is read back by the same reader and measured against the copper it has to open
/// over: a missing opening, an opening on the wrong face, an opening smaller than its land and an
/// opening over no land at all are each reported, and the usual larger opening is accepted.
#[test]
fn the_solder_mask_is_read_back_and_measured_against_the_copper() {
    let doc = divider_board().unwrap();
    let files = export(&doc, doc.revision()).expect("the two-layer delivery");
    let review = compare(&doc, &files).expect("the delivery reviews with its masks");
    assert_eq!(
        review.mask_openings, 10,
        "three through-hole lands opened on both faces, four surface lands on one"
    );
    let reviewed = |name: &str, text: String| {
        assert_ne!(text, files[name], "the mutation rewrote {name}");
        let mut altered = files.clone();
        altered.insert(name.into(), text);
        compare(&doc, &altered)
    };
    let top = files["mask-top.gbr"].clone();
    let bottom = files["mask-bottom.gbr"].clone();
    // J1 pad 1 sits at (10, 5) mm, (10, -5) in the y-up artwork, and has a hole through the
    // board: it needs an opening on both faces, and losing either one is reported against the
    // face that lost it.
    const PAD: &str = "X10000000Y-5000000D03*\n";
    let why = reviewed("mask-top.gbr", top.replacen(PAD, "", 1))
        .err()
        .expect("a land the top mask never opens over");
    assert!(why.contains("the top mask has no opening over"), "{why}");
    let why = reviewed("mask-bottom.gbr", bottom.replacen(PAD, "", 1))
        .err()
        .expect("a through-hole land needs the back opening too");
    assert!(why.contains("the bottom mask has no opening over"), "{why}");

    // An opening inside its own land is a defect; the larger opening an expansion leaves is not.
    let why = reviewed("mask-top.gbr", top.replacen("C,1.800000", "C,1.600000", 1))
        .err()
        .expect("an opening smaller than the land it exposes");
    assert!(why.contains("does not cover the land of"), "{why}");
    let wider = reviewed("mask-top.gbr", top.replacen("C,1.800000", "C,2.000000", 1))
        .expect("an opening larger than its land is the expansion a shop applies");
    assert_eq!(wider.mask_openings, 10);

    // An opening over nothing bares copper nobody asked to bare.
    let why = reviewed(
        "mask-top.gbr",
        top.replacen("M02*\n", "X5000000Y-20000000D03*\nM02*\n", 1),
    )
    .err()
    .expect("an opening over no land at all");
    assert!(why.contains("covers no land"), "{why}");
}

/// The mask artworks are bounded exactly as the copper ones are, and each refusal names what was
/// exceeded.
#[test]
fn the_mask_reader_is_bounded_like_the_copper_reader() {
    const OPENING: &str = "G36*\nX1000000Y1000000D02*\nX2000000Y1000000D01*\nX2000000Y2000000D01*\nX1000000Y1000000D01*\nG37*\n";
    let doc = shaped_card();
    let files = export(&doc, doc.revision()).expect("the shaped delivery");
    let mask = files["mask-top.gbr"].clone();
    let refuse = |text: String, expected: &str| {
        assert_ne!(text, mask, "the mutation for {expected} rewrote the mask");
        let mut altered = files.clone();
        altered.insert("mask-top.gbr".into(), text);
        let why = compare(&doc, &altered).err().expect(expected);
        assert!(why.contains(expected), "{expected}: {why}");
    };
    let with_macro = |body: String| mask.replacen("%LPD*%\n", &format!("%LPD*%\n{body}"), 1);
    let mut fills = String::new();
    for i in 0..MAX_MACROS {
        write!(fills, "%AMLINCEMASK{i}*\n1,1,1.000000,0,0,0*\n%\n").unwrap();
    }
    refuse(with_macro(fills), "macro limit");
    refuse(
        with_macro(format!(
            "%AMLINCEMASKLONG*\n1,1,1.000000,0,0,{}*\n%\n",
            "0".repeat(MAX_MACRO_BYTES)
        )),
        "byte body limit",
    );
    refuse(
        mask.replacen(
            "G01*\n",
            &format!("G01*\n{}", OPENING.repeat(MAX_REGIONS + 1)),
            1,
        ),
        "region limit",
    );
}

/// Every `Pad` of an IPC-2581 document that carries `reference`.`pin`'s `PinRef`: one per copper
/// layer the land is on.
fn ipc2581_pads<'a>(xml: &'a str, reference: &str, pin: &str) -> Vec<&'a str> {
    let marker = format!("<PinRef componentRef=\"{reference}\" pin=\"{pin}\"/>");
    xml.lines()
        .filter(|l| l.contains("<Pad>") && l.contains(&marker))
        .collect()
}

/// The rotation the `Xform` of every such pad states, in degrees as written; `0` where a pad
/// carries no `Xform`, which is how the schema states an unturned one. Every layer must agree.
fn stated_pad_rotation(xml: &str, reference: &str, pin: &str) -> String {
    let pads = ipc2581_pads(xml, reference, pin);
    assert!(!pads.is_empty(), "{reference}.{pin} is delivered: {xml}");
    let turns: BTreeSet<String> = pads
        .iter()
        .map(|pad| {
            pad.split_once("<Xform rotation=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .map_or("0".to_owned(), |(r, _)| r.to_owned())
        })
        .collect();
    assert_eq!(
        turns.len(),
        1,
        "{reference}.{pin}: one angle on every layer: {pads:?}"
    );
    turns.into_iter().next().unwrap()
}

/// **The orientation an IPC-2581 pad states is the land's orientation on the board**, never the
/// one the land carries inside its own footprint: the placement's turn with the land's own, the
/// land's own reversed where the package is mirrored. The document reverses y for every
/// position, so it states that orientation reversed too, in the same frame as the pad's centre.
/// The primitive (`RectCenter` `width` by `height`) stays the land's own axis-aligned extent,
/// because the pad's `Xform` is what turns it (IPC-2581C: `Pad` is `Xform`, `Location`, feature).
#[test]
fn a_placed_land_states_its_board_orientation() {
    // A 2 by 1 mm land on an occurrence turned a quarter turn, unmirrored: 0 + 90 = 90 on the
    // board, stated as -90 = 270 in the y-reversed document.
    let doc = oriented_card(0, 90_000, false);
    let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("the delivery");
    assert_eq!(
        stated_pad_rotation(&xml, "U4", "1"),
        "270",
        "turned by the placement, reversed with y: {xml}"
    );
    assert!(
        ipc2581_pads(&xml, "U4", "1")
            .iter()
            .all(|pad| pad.contains("<RectCenter width=\"2\" height=\"1\"/>")),
        "the land's own extent: {xml}"
    );

    // The same land turned thirty degrees inside its package, on that same quarter turn: 120 on
    // the board, 240 in the document.
    let doc = oriented_card(30_000, 90_000, false);
    let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("the delivery");
    assert_eq!(
        stated_pad_rotation(&xml, "U4", "1"),
        "240",
        "90 and 30 compose on the front: {xml}"
    );

    // Mirrored onto the back, the land's own turn runs the other way: 90 - 30 = 60 on the
    // board, 300 in the document.
    let doc = oriented_card(30_000, 90_000, true);
    let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("the delivery");
    // One angle on every layer, so it is neither the unmirrored 240 nor the board angle
    // unreversed, 60, which turns the land the wrong way.
    assert_eq!(
        stated_pad_rotation(&xml, "U4", "1"),
        "300",
        "a mirrored placement states the mirrored orientation: {xml}"
    );
}

/// The independent reader is the thing that catches a wrong stated orientation: it reads the
/// attribute back beside the pad and [`blocks_release`] compares it against the orientation it
/// re-derives from the document. Nothing else can — every position, face, net attribute and
/// reconstructed island of a delivery with the wrong angle is unchanged.
#[test]
fn the_readback_compares_the_stated_pad_orientation_against_the_document() {
    let (doc, xml) = delivery();
    let back = read(&xml);

    // R1 and R2 are mirrored quarter turns, so their lands point ninety degrees round on the
    // board, which the y-reversed document states as 270; J1 is neither mirrored nor turned.
    let stated: BTreeSet<(String, i32)> = back.pad_rotations.iter().cloned().collect();
    for pin in ["J1.1", "J1.2", "J1.3"] {
        assert!(stated.contains(&(pin.to_string(), 0)), "{pin}: {stated:?}");
    }
    for pin in ["R1.1", "R1.2", "R2.1", "R2.2"] {
        assert!(
            stated.contains(&(pin.to_string(), 270_000)),
            "{pin}: {stated:?}"
        );
    }
    assert_eq!(stated.len(), 7, "seven lands, each with one stated angle");
    assert_eq!(
        blocks_release(&back, &doc, true, "sha", "sha"),
        vec![],
        "the delivery states every land's board orientation, so it publishes"
    );

    // The same rule in the Gerber set's IPC-D-356 test records, whose `R` field is the same
    // quantity: the land's extent is stated unturned and `R` turns it. Those records state y up
    // as this document does, but `R` turns clockwise there, as KiCad writes it (`R330` for a land
    // turned 30 degrees counter-clockwise), so the land that is 270 here is 90 there.
    let files = export(&doc, doc.revision()).expect("the two-layer delivery");
    let netlist = &files["netlist.d356"];
    for (reference, pin) in [("R1", "1"), ("R1", "2"), ("R2", "1"), ("R2", "2")] {
        assert_eq!(
            stated_turn(netlist, reference, pin),
            "090",
            "{reference} pin {pin} is a mirrored quarter turn on the board"
        );
    }
    for pin in ["1", "2", "3"] {
        assert_eq!(
            stated_turn(netlist, "J1", pin),
            "000",
            "J1 pin {pin} is neither mirrored nor turned"
        );
    }

    // The defect, written as a mutation of that correct export: R1 pad 1 restated with the angle
    // the land has inside its own footprint, which is what an exporter that forgets the placement
    // writes. R1's land is square, so the copper our reconstruction turns by the attribute is the
    // same square either way, and only the comparison against the document can see it.
    // An unturned pad carries no `Xform`, so the land's footprint angle, 0, is its absence.
    assert_eq!(stated_pad_rotation(&xml, "R1", "1"), "270");
    let mut altered = xml.clone();
    for pad in ipc2581_pads(&xml, "R1", "1") {
        assert!(
            pad.contains("<RectCenter width=\"1.2\" height=\"1.2\"/>"),
            "{pad}"
        );
        altered = altered.replace(pad, &pad.replace("<Xform rotation=\"270\"/>", ""));
    }
    assert_ne!(altered, xml, "the mutation restated R1 pad 1");
    let wrong = read(&altered);
    assert_eq!(wrong.pads, back.pads, "every pad centre is untouched");
    assert_eq!(wrong.nets, back.nets, "and so is every net attribute");
    assert_eq!(wrong.groups, back.groups, "and so is the copper they join");
    let blocked = blocks_release(&wrong, &doc, true, "sha", "sha");
    assert_eq!(blocked.len(), 1, "one reason, and it is the angle: {blocked:?}");
    assert_eq!(blocked[0].objects, ["R1.1".to_string()], "named by its pad");
    assert!(
        blocked[0].reason.contains("states a 0 mdeg")
            && blocked[0].reason.contains("270000 mdeg"),
        "the stated angle and the one the land really has: {}",
        blocked[0].reason
    );
}

/// The reviewer's circle approximation is bounded in **absolute** terms. The chord count adapts to
/// the radius, so the sagitta stays under half a micrometre whether the land is a tenth of a
/// millimetre across or ten millimetres; it is always a multiple of four, so the four axis
/// extremes stay vertices and an unrotated round land keeps its authored extent exactly; and where
/// the documented vertex ceiling binds first, the reader says which bound applied instead of
/// letting a pathological radius explode the vertex count.
#[test]
fn the_circle_approximation_holds_half_a_micrometre_at_every_radius() {
    let sagitta = |radius: i64, chords: usize| {
        radius as f64 * (1. - (std::f64::consts::PI / chords as f64).cos())
    };
    for radius in [100_000i64, 1_000_000, 10_000_000] {
        let (chords, bound) = circle_chords(radius);
        assert_eq!(
            chords % 4,
            0,
            "{radius} nm takes {chords} chords, a multiple of four"
        );
        assert!(
            (MIN_CIRCLE_CHORDS..=MAX_CIRCLE_CHORDS).contains(&chords),
            "{radius} nm takes {chords} chords, inside the floor and the ceiling"
        );
        assert_eq!(
            bound,
            ChordBound::Sagitta,
            "{radius} nm is settled by the sagitta, not the ceiling"
        );
        assert!(
            sagitta(radius, chords) <= MAX_SAGITTA_NM as f64,
            "{radius} nm: {chords} chords fall {} nm short, past the {MAX_SAGITTA_NM} nm bound",
            sagitta(radius, chords)
        );
        assert!(
            chords == MIN_CIRCLE_CHORDS || sagitta(radius, chords - 4) > MAX_SAGITTA_NM as f64,
            "{radius} nm: {chords} is the least multiple of four that holds the bound"
        );
    }

    // The bound still holds at the radius the ceiling is documented to reach.
    let (chords, bound) = circle_chords(MAX_SAGITTA_RADIUS_NM);
    assert_eq!(bound, ChordBound::Sagitta);
    assert!(sagitta(MAX_SAGITTA_RADIUS_NM, chords) <= MAX_SAGITTA_NM as f64);

    // Past it the ceiling binds, and the reader reports that rather than growing without end.
    let wide = MAX_SAGITTA_RADIUS_NM * 4;
    let (chords, bound) = circle_chords(wide);
    assert_eq!(chords, MAX_CIRCLE_CHORDS, "the count stops at the ceiling");
    assert_eq!(chords % 4, 0, "which is itself a multiple of four");
    assert_eq!(
        bound,
        ChordBound::Ceiling,
        "and the ceiling is named as the bound that applied"
    );
    assert!(
        sagitta(wide, chords) > MAX_SAGITTA_NM as f64,
        "which is exactly why it has to be named"
    );
}
