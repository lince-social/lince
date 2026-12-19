//! Ailuros 04 · "Build solids by extrusion, revolution, Boolean operations, drilling, rounding,
//! shelling and patterns. Support several bodies, named datums and sections. Extend the sheet
//! metal tools to relate a folded carrier and its flat drawing to the same bends and stock."
//!
//! Every part here is built from a blank part through the Part editor's own changes: drawings
//! through [`Change::Draw`], every solid feature through [`edit::parse_solid`] (the `Solid
//! command` field), each previewed and accepted only when acceptable. What is checked is the
//! feature history (the design authority) and the kernel-neutral program it lowers into, against
//! closed forms worked by hand below, never read back from the code under test:
//!
//! - an 80 × 40 mm rectangle encloses 3,200 mm²;
//! - a 6 × 12 mm rectangle 0 to 6 mm from its axis encloses 72 mm² with its centroid 3 mm from the
//!   axis, so by Pappus it turns into 2π × 3 × 72 = 432π mm³ (a Ø12 × 12 mm cylinder: π 6² 12);
//! - a circle of radius 5 encloses 25π mm²;
//! - a sheet of thickness t, flanges Lᵢ and bends (Rᵢ, θᵢ) folds to a section of
//!   t (Σ Lᵢ + Σ |θᵢ| (Rᵢ + t/2)) and flattens to a blank Σ Lᵢ + Σ |θᵢ| (Rᵢ + K t) long, each bend
//!   line half way through its allowance;
//! - the 04 bracket (80 × 40 × 8 mm, Ø10 bore, four 4 mm rounds, 2 mm shell, top scale 1.1) has
//!   an outline of 3200 − 64 (1 − π/4) mm² and a pocket section of 2736 − 16 (1 − π/4) mm² at its
//!   base, both growing as f(z)² with f(z) = 1 + z/80.
//!
//! The kernel's own volumes for these parts are checked in
//! `crates/laboratory/tests/ailuros_cad_workers.rs`, in the `cad-workers` job.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

use lince_world::cad::edit::{self, Change};
use lince_world::cad::history::{
    self as cad, FeatureId, FeatureKind, History, Parameter, Reference,
};
use lince_world::cad::sketch;
use lince_world::cad::solid::{BooleanOp, Step};

/// Previews `change` as the Part editor does, requires it to be acceptable and accepts it.
/// Returns the identity a new feature gets from it.
fn add(history: &mut History, change: Change) -> FeatureId {
    let id = history.next_id();
    let preview = edit::preview(history, &change).expect("a change the part can take");
    assert!(preview.acceptable(), "{preview}");
    *history = preview.candidate;
    id
}

/// One `Solid command`, accepted.
fn solid(history: &mut History, command: &str) -> FeatureId {
    let change = edit::parse_solid(history, command).expect(command);
    add(history, change)
}

/// Why a `Solid command` the editor reads fails to evaluate: it may not be accepted.
fn fails(history: &History, command: &str) -> String {
    let change = edit::parse_solid(history, command).expect(command);
    let preview = edit::preview(history, &change).expect(command);
    assert!(!preview.acceptable(), "{command} should fail");
    cad::describe(preview.failures())
}

/// A drawing on `plane`, drawn one command at a time.
fn draw(history: &mut History, plane: FeatureId, ops: &[&str]) -> FeatureId {
    let drawing = add(history, Change::Drawing { plane });
    for op in ops {
        add(
            history,
            Change::Draw {
                drawing,
                op: sketch::parse_op(op).expect(op),
                suppress: Vec::new(),
            },
        );
    }
    drawing
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

#[test]
fn solids_extrude_revolve_combine_drill_round_shell_pattern_and_section() {
    let mut part = edit::new_part("carrier").expect("a blank part");
    let base = part.features[0].id;

    // A plate drawn and extruded; a boss drawn on a named upright datum through the plate's
    // middle and turned about its own edge; the two made one.
    let outline = draw(
        &mut part,
        base,
        &["line 0,0 80,0", "line 80,0 80,40", "line 80,40 0,40", "line 0,40 0,0"],
    );
    let plate = solid(&mut part, &format!("extrude {} 8 as plate", outline.0));
    let side = solid(&mut part, "datum plane side at 0,20,0 tilt 90");
    let profile = draw(
        &mut part,
        side,
        &["line 40,8 46,8", "line 46,8 46,20", "line 46,20 40,20", "line 40,20 40,8"],
    );
    let boss = solid(&mut part, &format!("revolve {} about e4 as boss", profile.0));
    let carrier = solid(&mut part, "union plate boss as carrier");
    // A Ø10 hole through the plate's top face, a second as its pattern copy, a round on the
    // plate's corner edge and a section along the datum.
    let hole = solid(&mut part, "drill plate/face:top 10 at 20,20");
    let pattern = solid(&mut part, &format!("pattern {}/face:bore 2 40", hole.0));
    solid(&mut part, "round plate/edge:p1 2");
    let section = solid(&mut part, "section side as mid");
    // A second body nothing combines: a Ø10 pin, shelled to a 1 mm wall from its top.
    let circle = draw(&mut part, base, &["circle 120,20 r 5"]);
    let pin = solid(&mut part, &format!("extrude {} 10 as pin", circle.0));
    solid(&mut part, "shell pin/face:top 1");

    let built = cad::rebuild(&part).expect("the part rebuilds");

    // Several bodies: the carrier and the pin; the plate and the boss went into the carrier.
    assert_eq!(built.bodies, BTreeSet::from([carrier, pin]));
    assert_eq!(built.merged_into.get(&plate), Some(&carrier));
    assert_eq!(built.merged_into.get(&boss), Some(&carrier));
    assert_eq!(
        built.program.live_bodies().expect("a consistent program"),
        BTreeSet::from([cad::body_key(carrier), cad::body_key(pin)])
    );
    assert_eq!(part.named("carrier"), Some(carrier));
    assert_eq!(part.named("side"), Some(side));

    // The named datum stands upright through y = 20, facing −y.
    let datum = built.frames[&Reference::new(side, "plane", "base")];
    assert_eq!(datum.origin, [0., 20., 0.]);
    assert_eq!(datum.normal, [0., -1., 0.]);

    let steps = &built.program.steps;
    assert_eq!(steps.len(), 8, "{steps:?}");
    // The plate: 80 × 40 mm, 8 mm high, on the base plane.
    let Step::Extrude {
        body,
        region,
        height_mm,
        top_scale,
        ..
    } = &steps[0]
    else {
        panic!("{:?}", steps[0]);
    };
    assert_eq!(body, &cad::body_key(plate));
    assert!((region.area() - 3_200.).abs() < 1e-9);
    assert_eq!((*height_mm, *top_scale), (8., 1.));
    // The boss: 72 mm² turned a full turn about the line x = 40 of the upright datum, its
    // centroid 3 mm from it, so Pappus gives 432π mm³ (π × 6² × 12).
    let Step::Revolve {
        region,
        axis_origin,
        axis_direction,
        angle_deg,
        ..
    } = &steps[1]
    else {
        panic!("{:?}", steps[1]);
    };
    assert!((region.area() - 72.).abs() < 1e-9);
    assert_eq!(
        (*axis_origin, *axis_direction, *angle_deg),
        ([40., 20.], [0., -1.], 360.)
    );
    let [cx, _] = region.centroid();
    let pappus = 2. * PI * (cx - 40.).abs() * region.area();
    assert!((pappus - 432. * PI).abs() < 1e-9, "{pappus}");
    assert_eq!(
        steps[2],
        Step::Boolean {
            body: cad::body_key(carrier),
            operation: BooleanOp::Union,
            target: cad::body_key(plate),
            tool: cad::body_key(boss),
        }
    );
    // Both holes drill the carrier straight down from the plate's top face, through.
    for (step, x) in [(&steps[3], 20.), (&steps[4], 60.)] {
        assert_eq!(
            *step,
            Step::Hole {
                body: cad::body_key(carrier),
                origin: [x, 20., 8.],
                direction: [0., 0., -1.],
                diameter_mm: 10.,
                depth_mm: None,
            }
        );
    }
    // The round finds the plate's corner edge half way up it.
    assert_eq!(
        steps[5],
        Step::Fillet {
            body: cad::body_key(carrier),
            edge_point: [0., 0., 4.],
            radius_mm: 2.,
        }
    );
    let Step::Extrude { region, .. } = &steps[6] else {
        panic!("{:?}", steps[6]);
    };
    assert!((region.area() - 25. * PI).abs() < 1e-9);
    let Step::Shell {
        body,
        face_point,
        face_normal,
        thickness_mm,
    } = &steps[7]
    else {
        panic!("{:?}", steps[7]);
    };
    assert_eq!(body, &cad::body_key(pin));
    assert!(near(*face_point, [120., 20., 10.]), "{face_point:?}");
    assert_eq!((*face_normal, *thickness_mm), ([0., 0., 1.], 1.));
    // The section cuts every body along the datum.
    assert_eq!(built.sections, vec![section]);
    assert_eq!(built.program.sections.len(), 1);
    assert_eq!(built.program.sections[0].origin, [0., 20., 0.]);
    assert_eq!(built.program.sections[0].normal, [0., -1., 0.]);

    // Both holes are mounts of the part, the pattern's copy included.
    let mounts = edit::mounts(&part, &built);
    for reference in [
        Reference::new(hole, "face", "bore"),
        Reference::new(pattern, "face", "bore-1"),
    ] {
        assert!(
            mounts
                .iter()
                .any(|m| m.reference == reference && m.what == "hole Ø10 mm"),
            "{reference} is a mount"
        );
    }

    // Saved and reopened, names and all, byte for byte.
    let bytes = part.to_json();
    let reopened = cad::from_json(&bytes).expect("the saved part reads back");
    assert_eq!(reopened, part);
    assert_eq!(reopened.to_json(), bytes);
    assert_eq!(cad::rebuild(&reopened).expect("it rebuilds"), built);
}

#[test]
fn solid_features_refuse_what_they_cannot_build() {
    let mut part = edit::new_part("carrier").expect("a blank part");
    let base = part.features[0].id;
    let outline = draw(
        &mut part,
        base,
        &["line 0,0 80,0", "line 80,0 80,40", "line 80,40 0,40", "line 0,40 0,0"],
    );
    solid(&mut part, &format!("extrude {} 8 as plate", outline.0));
    let circle = draw(&mut part, base, &["circle 120,20 r 5"]);
    solid(&mut part, &format!("extrude {} 10 as pin", circle.0));

    // An outline that does not close is no profile.
    let open = draw(&mut part, base, &["line 0,60 10,60", "line 10,60 10,70"]);
    let why = fails(&part, &format!("extrude {} 5", open.0));
    assert!(why.contains("open at"), "{why}");

    // A profile across its axis cannot turn.
    let side = solid(&mut part, "datum plane side at 0,20,0 tilt 90");
    solid(&mut part, "datum axis spin at 40,20,0");
    let across = draw(
        &mut part,
        side,
        &["line 36,8 46,8", "line 46,8 46,20", "line 46,20 36,20", "line 36,20 36,8"],
    );
    let why = fails(&part, &format!("revolve {} about spin", across.0));
    assert!(why.contains("crosses the axis"), "{why}");
    // An axis outside the drawing's plane is refused by name.
    solid(&mut part, "datum axis level at 0,0,4 tilt 90 turn 90");
    let why = fails(&part, &format!("revolve {} about level", across.0));
    assert!(why.contains("does not lie in the plane"), "{why}");

    // A body already combined cannot be combined again.
    solid(&mut part, "union plate pin as both");
    let lid = draw(
        &mut part,
        base,
        &["line 0,50 5,50", "line 5,50 5,55", "line 5,55 0,55", "line 0,55 0,50"],
    );
    solid(&mut part, &format!("extrude {} 2 as lid", lid.0));
    let why = fails(&part, "union plate lid");
    assert!(why.contains("already combined into"), "{why}");

    // A name names one feature; a malformed name is refused before anything is evaluated.
    let taken = edit::parse_solid(&part, &format!("extrude {} 3 as plate", lid.0)).expect("read");
    assert!(edit::preview(&part, &taken).is_err());
    let malformed =
        edit::parse_solid(&part, &format!("extrude {} 3 as Plate", lid.0)).expect("read");
    assert!(edit::preview(&part, &malformed).is_err());
    // An unknown name is no feature.
    assert!(edit::parse_solid(&part, "union plate nothing").is_err());
    // A command the editor cannot read says how to type one.
    let unread = edit::parse_solid(&part, "spin plate").unwrap_err().to_string();
    assert!(unread.contains("not a solid command"), "{unread}");
    assert!(unread.contains("datum plane NAME"), "{unread}");
    assert!(edit::parse_solid(&part, "drill plate/face:top 4").is_err());
}

#[test]
fn a_folded_sheet_and_its_flat_drawing_follow_the_same_bends_and_stock() {
    let mut part = edit::new_part("bracket").expect("a blank part");
    solid(&mut part, "datum plane side tilt 90");
    let sheet = solid(
        &mut part,
        "sheet side thickness 2 width 40 length 60 k 0.44 as strip",
    );
    let up = solid(&mut part, "flange strip length 30 radius 3 angle 90");
    solid(&mut part, "flange strip length 20 radius 2 angle -45");

    // By hand, K = 0.44: bends of 90° about R 3 and −45° about R 2.
    let allowances = |t: f64| [(3. + 0.44 * t) * PI / 2., (2. + 0.44 * t) * PI / 4.];
    let flat_length = |t: f64| {
        let [a1, a2] = allowances(t);
        60. + 30. + 20. + a1 + a2
    };
    let stations = |t: f64| {
        let [a1, a2] = allowances(t);
        [60. + a1 / 2., 60. + a1 + 30. + a2 / 2.]
    };
    let folded_area = |t: f64| t * (110. + (3. + t / 2.) * PI / 2. + (2. + t / 2.) * PI / 4.);

    let built = cad::rebuild(&part).expect("the sheet rebuilds");
    let strip = &built.sheets[&sheet];
    assert_eq!(strip.flanges, vec![60., 30., 20.]);
    let flat = strip.flat().expect("a flat pattern");
    assert!((flat.length - flat_length(2.)).abs() < 1e-9, "{}", flat.length);
    assert_eq!(flat.bends.len(), 2);
    for (line, at) in flat.bends.iter().zip(stations(2.)) {
        assert!((line.station - at).abs() < 1e-9, "{} against {at}", line.station);
    }
    let folded = strip.folded().expect("a folded section");
    assert!(
        (folded.area() - folded_area(2.)).abs() < 1e-9,
        "{}",
        folded.area()
    );
    // The flat drawing: the blank's four edges and one line per bend, at the same stations.
    let drawing = strip.flat_drawing().expect("a flat drawing");
    assert_eq!(drawing.curves.len(), 6);
    assert!((drawing.points[1][0] - flat_length(2.)).abs() < 1e-9);
    assert!((drawing.points[4][0] - stations(2.)[0]).abs() < 1e-9);
    assert!((drawing.points[6][0] - stations(2.)[1]).abs() < 1e-9);
    // The folded body the kernel builds is that same section, across the stock's width.
    let Step::Extrude {
        body,
        region,
        height_mm,
        ..
    } = &built.program.steps[0]
    else {
        panic!("{:?}", built.program.steps[0]);
    };
    assert_eq!(body, &cad::body_key(sheet));
    assert_eq!(*height_mm, 40.);
    assert_eq!(region, &folded);

    // Thicker stock moves both the folded section and the blank: one statement, two views.
    add(
        &mut part,
        Change::Parameter {
            feature: sheet,
            name: "thickness_mm".into(),
            value: Parameter::typed("3", "mm").expect("mm"),
        },
    );
    let thicker = cad::rebuild(&part).expect("the thicker sheet rebuilds");
    let strip = &thicker.sheets[&sheet];
    assert!((strip.flat().expect("flat").length - flat_length(3.)).abs() < 1e-9);
    assert!((strip.folded().expect("folded").area() - folded_area(3.)).abs() < 1e-9);

    // A flange continues the free end only.
    let mut parameters = BTreeMap::new();
    for (key, text, unit) in [
        ("length_mm", "10", "mm"),
        ("radius_mm", "2", "mm"),
        ("angle_deg", "90", "deg"),
    ] {
        parameters.insert(key.to_owned(), Parameter::typed(text, unit).expect(unit));
    }
    let change = Change::Feature {
        kind: FeatureKind::Flange,
        inputs: vec![Reference::new(up, "edge", "end")],
        parameters,
        name: None,
    };
    let preview = edit::preview(&part, &change).expect("well formed");
    assert!(!preview.acceptable());
    let why = cad::describe(preview.failures());
    assert!(why.contains("free end"), "{why}");
    // And states its bend in full: no default angle stands in for the builder's.
    assert!(edit::parse_solid(&part, "flange strip length 10 radius 2").is_err());
}

/// The plain plate's closed form and the program the kernel gets are the same part: the 04
/// bracket's rounds and pocket shape the lowered outline and pocket exactly as the closed form
/// counts them, and its bore widens with the taper.
#[test]
fn the_plain_plate_lowers_to_its_closed_form() {
    let mut part = edit::new_part("bracket").expect("a blank part");
    let base = part.features[0].id;
    let mm = |text: &str| Parameter::typed(text, "mm").expect("mm");
    add(
        &mut part,
        Change::Sketch {
            plane: base,
            width: mm("80"),
            depth: mm("40"),
        },
    );
    let body = add(&mut part, Change::Extrude { height: mm("8") });
    add(
        &mut part,
        Change::Parameter {
            feature: body,
            name: "top_scale".into(),
            value: Parameter::typed("1.1", "1").expect("a ratio"),
        },
    );
    add(
        &mut part,
        Change::Hole {
            face: "top".into(),
            diameter: mm("10"),
            x: mm("0"),
            y: mm("0"),
        },
    );
    for edge in ["left-front", "right-front", "right-back", "left-back"] {
        solid(&mut part, &format!("round {}/edge:{edge} 4", body.0));
    }
    solid(&mut part, &format!("shell {}/face:top 2", body.0));
    let built = cad::rebuild(&part).expect("the bracket rebuilds");

    // (outline − 25π) ∫₀⁸ f² − (pocket − 25π) ∫₂⁸ f², the bore inside the pocket.
    let f2 = |a: f64, b: f64| ((1. + b / 80.).powi(3) - (1. + a / 80.).powi(3)) * 80. / 3.;
    let outline = 3_200. - 64. * (1. - PI / 4.);
    let pocket = 2_736. - 16. * (1. - PI / 4.);
    let closed = (outline - 25. * PI) * f2(0., 8.) - (pocket - 25. * PI) * f2(2., 8.);
    assert!(
        (built.solid.volume_mm3 - closed).abs() < 1e-6,
        "{} against {closed}",
        built.solid.volume_mm3
    );

    let extrusions: Vec<(&str, f64, f64, f64, f64)> = built
        .program
        .steps
        .iter()
        .filter_map(|s| match s {
            Step::Extrude {
                body,
                frame,
                region,
                height_mm,
                top_scale,
            } => Some((
                body.as_str(),
                frame.origin[2],
                region.area(),
                *height_mm,
                *top_scale,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(extrusions.len(), 3, "{extrusions:?}");
    let key = cad::body_key(body);
    // The outline with its four rounds, a frustum to 1.1 at the top.
    let (b, z, area, h, s) = extrusions[0];
    assert_eq!((b, z, h), (key.as_str(), 0., 8.));
    assert!((area - outline).abs() < 1e-9, "{area}");
    assert!((s - 1.1).abs() < 1e-12);
    // The bore: a cone over the whole height, Ø10 at the base.
    let (_, z, area, h, s) = extrusions[1];
    assert_eq!((z, h), (0., 8.));
    assert!((area - 25. * PI).abs() < 1e-9, "{area}");
    assert!((s - 1.1).abs() < 1e-12);
    // The pocket: from the 2 mm floor, its section the base pocket grown by f(2)² = 1.025².
    let (_, z, area, h, s) = extrusions[2];
    assert_eq!((z, h), (2., 6.));
    assert!((area - pocket * 1.025 * 1.025).abs() < 1e-9, "{area}");
    assert!((s - 1.1 / 1.025).abs() < 1e-12);
    assert_eq!(
        built.program.live_bodies().expect("consistent"),
        BTreeSet::from([key])
    );
}
