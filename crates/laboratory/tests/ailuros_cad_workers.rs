use std::path::PathBuf;

use lince_laboratory::bracket::Sketch;
use lince_laboratory::bracket::history::BRACKET;
use lince_laboratory::bracket::kernels::{
    BRACKET_SHAPE, DEPENDENCIES, DRIVERS, RELEASED_DRIVER, Shape, Verdict, analytic_of,
    analytic_plate, compare_approved, compare_shapes_in, select, worker_path,
};
use lince_worker::Cancel;

const STEP: &[u8] = include_bytes!("../data/carrier-plate.step");
const VOLUME_MM3: f64 = 0.01;

#[test]
#[ignore = "needs the CI CAD comparison workers in LINCE_CAD_WORKERS (and OCCT 7.9 libraries)"]
fn brepkit_is_qualified_against_the_closed_form_and_the_occt_reference() {
    let workers = PathBuf::from(
        std::env::var_os("LINCE_CAD_WORKERS")
            .expect("LINCE_CAD_WORKERS names the directory holding the CI's lince-cad-* programs"),
    );
    for slug in ["brepkit", "occt"] {
        assert!(
            workers.join(format!("lince-cad-{slug}")).is_file(),
            "lince-cad-{slug} is missing from {}",
            workers.display()
        );
    }
    let cancel = Cancel::new().expect("a cancel handle");
    let wide = Sketch {
        width: 100.,
        ..BRACKET
    };
    let comparison = compare_shapes_in(
        &workers,
        &[
            Shape {
                name: BRACKET_SHAPE,
                step: STEP,
                plate: BRACKET,
            },
            Shape {
                name: "wide",
                step: STEP,
                plate: wide,
            },
            Shape {
                name: "equal-volume",
                step: STEP,
                plate: Sketch { depth: 32., ..wide },
            },
        ],
        &cancel,
    )
    .expect("the comparison runs");
    for line in &comparison.lines {
        println!("{line}");
    }
    let plate = analytic_plate(BRACKET.width, BRACKET.depth, BRACKET.height, BRACKET.bore);
    let wider = analytic_of(wide).expect("the wide plate's closed form");

    let occt = comparison
        .records
        .get("bracket/occt")
        .expect("the OCCT reference ran");
    let reference = occt
        .volume_mm3
        .expect("OCCT reports the bored plate's volume");
    assert!(
        (reference - plate.volume_mm3).abs() <= VOLUME_MM3,
        "OCCT {reference} mm³ against {} mm³",
        plate.volume_mm3
    );
    assert!(
        (occt.readback_mm3.expect("OCCT reads the STEP back") - plate.volume_mm3).abs()
            <= VOLUME_MM3,
        "OCCT read the carrier plate back as {:?} mm³",
        occt.readback_mm3
    );
    let candidates = comparison.candidates();
    assert!(
        !candidates.contains_key("bracket/occt") && !candidates.contains_key("wide/occt"),
        "the reference is never a candidate"
    );

    let brepkit = comparison
        .records
        .get("bracket/brepkit")
        .expect("brepkit ran");
    assert_eq!(brepkit.driver, "brepkit");
    let q = &comparison.qualifications["bracket/brepkit"];
    println!("brepkit qualification: {q:?}");
    assert!(q.step_readback.passed(), "{q:?}");
    let mismatch = &comparison.qualifications["equal-volume/brepkit"];
    assert!(
        matches!(&mismatch.step_readback, Verdict::Failed(why) if why.contains("dimensions")),
        "{mismatch:?}"
    );
    for (name, verdict) in [
        ("topology", &q.topology),
        ("precision", &q.precision),
        ("STEP readback", &q.step_readback),
        ("redistribution", &q.redistribution),
    ] {
        assert!(
            !matches!(verdict, Verdict::Untested),
            "brepkit's {name} verdict was not decided"
        );
    }
    let within = brepkit.volume_mm3.is_some_and(|volume| {
        (volume - plate.volume_mm3).abs() <= VOLUME_MM3
            && (volume - reference).abs() <= VOLUME_MM3
            && brepkit
                .volume_error_mm3
                .is_some_and(|e| (volume - plate.volume_mm3).abs() <= e)
    });
    assert_eq!(
        q.precision.passed(),
        within,
        "{:?} for {:?} mm³",
        q.precision,
        brepkit.volume_mm3
    );

    let wide_brepkit = comparison
        .records
        .get("wide/brepkit")
        .expect("brepkit ran the wide plate");
    let wide_q = &comparison.qualifications["wide/brepkit"];
    println!("brepkit wide-plate qualification: {wide_q:?}");
    assert!(!matches!(wide_q.precision, Verdict::Untested));
    let wide_within = wide_brepkit.volume_mm3.is_some_and(|volume| {
        (volume - wider.volume_mm3).abs() <= VOLUME_MM3
            && wide_brepkit
                .volume_error_mm3
                .is_some_and(|e| (volume - wider.volume_mm3).abs() <= e)
    });
    let wide_occt = comparison
        .records
        .get("wide/occt")
        .and_then(|r| r.volume_mm3)
        .expect("OCCT bored the wide plate");
    assert!((wide_occt - wider.volume_mm3).abs() <= VOLUME_MM3);
    assert_eq!(
        wide_q.precision.passed(),
        wide_within && wide_brepkit.volume_mm3.is_some_and(|v| (v - wide_occt).abs() <= VOLUME_MM3),
        "{:?} for {:?} mm³",
        wide_q.precision,
        wide_brepkit.volume_mm3
    );
    assert!(
        matches!(&wide_q.step_readback, Verdict::Failed(_)),
        "a STEP of another plate must not pass the readback: {:?}",
        wide_q.step_readback
    );
}

#[test]
#[ignore = "needs all six CAD comparison adapters beside the test executable and OCCT 7.9 libraries"]
fn the_released_kernel_is_selected_on_the_trials_of_all_six_workers() {
    let exe = std::env::current_exe().expect("the test executable");
    let workers = exe.parent().expect("the test executable's directory");
    for (_, slug) in DRIVERS {
        assert!(
            worker_path(workers, slug).is_file(),
            "lince-cad-{slug} is missing from {}",
            workers.display()
        );
    }
    let cancel = Cancel::new().expect("a cancel handle");
    let comparison = compare_approved(STEP, &cancel).expect("the comparison runs");
    for line in &comparison.lines {
        println!("{line}");
    }
    for (slug, record) in comparison.candidates() {
        let dependencies = DEPENDENCIES
            .iter()
            .find(|(s, _)| *s == slug)
            .map_or("unrecorded", |(_, d)| *d);
        println!(
            "{slug}: {} supported · losses {:?} · links {dependencies} · {:?}",
            record.supported_count(),
            record.losses(),
            comparison.qualifications.get(slug)
        );
    }
    for (_, slug) in DRIVERS {
        assert!(
            comparison.records.contains_key(slug),
            "{slug} produced no record: every worker must run"
        );
    }
    let selection = select(&comparison);
    println!("{selection}");
    assert_eq!(
        selection.selected.as_deref(),
        Some(RELEASED_DRIVER),
        "the trials do not support releasing {RELEASED_DRIVER}: {selection}"
    );
}

#[test]
#[ignore = "needs the Brepkit comparison adapter, with its cad.solids/1 method, in LINCE_CAD_WORKERS"]
fn the_released_kernel_builds_the_solid_features_to_their_closed_forms() {
    use lince_laboratory::bracket::solids;
    use lince_world::cad::edit::{self, Change};
    use lince_world::cad::history::{self as cad, FeatureId, History};
    use lince_world::cad::sketch;
    use std::f64::consts::PI;

    fn add(history: &mut History, change: Change) -> FeatureId {
        let id = history.next_id();
        let preview = edit::preview(history, &change).expect("a change the part can take");
        assert!(preview.acceptable(), "{preview}");
        *history = preview.candidate;
        id
    }
    fn solid(history: &mut History, command: &str) -> FeatureId {
        let change = edit::parse_solid(history, command).expect(command);
        add(history, change)
    }
    fn draw(history: &mut History, plane: FeatureId, ops: &[&str]) -> FeatureId {
        let drawing = add(history, Change::Drawing { plane });
        for op in ops {
            let op = sketch::parse_op(op).expect(op);
            add(
                history,
                Change::Draw {
                    drawing,
                    op,
                    suppress: Vec::new(),
                },
            );
        }
        drawing
    }

    let workers = PathBuf::from(
        std::env::var_os("LINCE_CAD_WORKERS")
            .expect("LINCE_CAD_WORKERS names the directory holding the CI's lince-cad-* programs"),
    );
    let mut part = edit::new_part("carrier").expect("a blank part");
    let base = part.features[0].id;
    let outline = draw(
        &mut part,
        base,
        &["line 0,0 80,0", "line 80,0 80,40", "line 80,40 0,40", "line 0,40 0,0"],
    );
    solid(&mut part, &format!("extrude {} 8 as plate", outline.0));
    solid(&mut part, "round plate/edge:p1 2");
    let side = solid(&mut part, "datum plane side at 0,20,0 tilt 90");
    let profile = draw(
        &mut part,
        side,
        &["line 40,8 46,8", "line 46,8 46,20", "line 46,20 40,20", "line 40,20 40,8"],
    );
    solid(&mut part, &format!("revolve {} about e4 as boss", profile.0));
    let carrier = solid(&mut part, "union plate boss as carrier");
    let hole = solid(&mut part, "drill plate/face:top 10 at 20,20");
    solid(&mut part, &format!("pattern {}/face:bore 2 40", hole.0));
    let circle = draw(&mut part, base, &["circle 120,20 r 5"]);
    let pin = solid(&mut part, &format!("extrude {} 10 as pin", circle.0));
    solid(&mut part, "shell pin/face:top 1");
    solid(&mut part, "datum plane far at 0,100,0 tilt 90");
    let strip = solid(
        &mut part,
        "sheet far thickness 2 width 40 length 60 k 0.44 as strip",
    );
    solid(&mut part, "flange strip length 30 radius 3 angle 90");
    let section = solid(&mut part, "section side as mid");
    let built = cad::rebuild(&part).expect("the part rebuilds");

    let cancel = Cancel::new().expect("a cancel handle");
    let e = solids::evaluate_with(&worker_path(&workers, RELEASED_DRIVER), &built.program, &cancel)
        .expect("the released kernel evaluates every step");
    assert_eq!(e.kernel, RELEASED_DRIVER);

    let corner = 4. * (1. - PI / 4.);
    let expected = [
        (
            carrier,
            25_600. - 8. * corner + 432. * PI - 400. * PI,
            624.,
            1e-6,
        ),
        (pin, 250. * PI - 144. * PI, 28., 0.),
        (strip, 40. * 2. * (90. + 4. * PI / 2.), 0., 1e-6),
    ];
    let key = cad::body_key;
    for (body, volume, area, relative) in expected {
        let measured = e.body(&key(body)).expect("every body is measured");
        let limit = (relative * volume).max(VOLUME_MM3);
        assert!(
            (measured.volume_mm3 - volume).abs() <= limit,
            "body {body}: {} mm³ against {volume} mm³ (limit {limit})",
            measured.volume_mm3
        );
        let cut = e.section(&key(section), &key(body)).expect("every section is measured");
        assert!(
            (cut - area).abs() <= (relative * area).max(1e-3),
            "section through {body}: {cut} mm² against {area} mm²"
        );
    }
}

#[test]
#[ignore = "needs the Brepkit comparison adapter in LINCE_CAD_WORKERS"]
fn a_bored_plate_keeps_both_rims_when_either_cap_is_opened() {
    use lince_laboratory::bracket::solids;
    use lince_world::cad::{history::rebuild, solid::Step};
    use std::f64::consts::PI;

    let workers = released_workers();
    let cancel = Cancel::new().expect("a cancel handle");
    let shell = |z: f64, wall: f64| {
        let mut program = rebuild(&centred_carrier(18.)).unwrap().program;
        program.steps.push(Step::Shell {
            body: program.steps[0].body().to_owned(),
            face_point: [20., 0., z],
            face_normal: [0., 0., if z == 8. { 1. } else { -1. }],
            thickness_mm: wall,
        });
        solids::evaluate_with(&worker_path(&workers, RELEASED_DRIVER), &program, &cancel)
    };
    let original = 8. * (80. * 40. - 81. * PI);
    let removed = 6.5 * (77. * 37. - 10.5 * 10.5 * PI);
    let expected = original - removed;
    for (z, centre) in [(8., 4.75), (0., 3.25)] {
        let answer = shell(z, 1.5).unwrap();
        let [plate] = answer.bodies.as_slice() else { panic!("expected one shelled body") };
        let centroid = (4. * original - centre * removed) / expected;
        assert!((plate.volume_mm3 - expected).abs() <= VOLUME_MM3, "{}", plate.volume_mm3);
        assert!((plate.centroid_mm[2] - centroid).abs() < 0.01, "{:?}", plate.centroid_mm);
    }
    assert!(shell(8., 5.5).is_err_and(|why| why.contains("merge its two rims")));
}

#[test]
fn the_released_evaluator_ships_its_agpl_licence_and_source_offer() {
    let manifest = include_str!("../Cargo.toml");
    let licence = include_str!("../../../institute/packaging/licenses/AGPL-3.0-only.txt");
    let offer = include_str!("../../../institute/packaging/licenses/SOURCE.txt");
    let note = include_str!("../../../institute/packaging/licenses/RELEASE-NOTE.md");
    let pins: Vec<&str> = manifest
        .lines()
        .filter(|l| l.starts_with("brepkit-"))
        .filter_map(|l| l.split("\"=").nth(1)?.split('"').next())
        .collect();
    assert_eq!(pins.len(), 5, "{manifest}");
    assert!(pins.iter().all(|v| *v == pins[0]), "{pins:?}");
    let version = pins[0];
    assert!(
        licence.contains("GNU AFFERO GENERAL PUBLIC LICENSE") && licence.contains("Version 3, 19 November 2007"),
        "the licence file is the AGPL version 3 text"
    );
    for (name, text) in [("SOURCE.txt", offer), ("RELEASE-NOTE.md", note)] {
        for needed in [
            "Linux",
            "AGPL-3.0-only",
            &format!("Brepkit {version}"),
            "revision",
        ] {
            assert!(text.contains(needed), "{name} does not state {needed:?}");
        }
    }
    assert!(offer.contains("lince-source.tar.gz"));
    assert!(note.contains("share/licenses/lince/AGPL-3.0-only.txt"));
    assert!(
        DEPENDENCIES
            .iter()
            .any(|(slug, links)| *slug == RELEASED_DRIVER && links.contains(version)),
        "kernels::DEPENDENCIES names the pinned version"
    );
}

#[test]
#[ignore = "needs the Brepkit comparison adapter, with its cad.solids/1 method, in LINCE_CAD_WORKERS"]
fn the_released_kernel_reports_a_split_face_and_the_chosen_descendant() {
    use lince_laboratory::bracket::solids;
    use lince_world::cad::edit::{self, Change};
    use lince_world::cad::history::{self as cad, FeatureId, History, Reference};
    use lince_world::cad::sketch;
    use lince_world::cad_history::Match;
    use std::f64::consts::PI;

    fn add(history: &mut History, change: Change) {
        let preview = edit::preview(history, &change).expect("a change the part can take");
        assert!(preview.acceptable(), "{preview}");
        *history = preview.candidate;
    }
    fn draw(history: &mut History, ops: &[&str]) {
        let drawing = history.next_id();
        add(history, Change::Drawing { plane: FeatureId(1) });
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
    }
    fn solid(history: &mut History, command: &str) {
        let change = edit::parse_solid(history, command).expect(command);
        add(history, change);
    }

    let workers = PathBuf::from(
        std::env::var_os("LINCE_CAD_WORKERS")
            .expect("LINCE_CAD_WORKERS names the directory holding the CI's lince-cad-* programs"),
    );
    let mut part = edit::new_part("slotted").expect("a blank part");
    draw(&mut part, &["line 0,0 80,0", "line 80,0 80,40", "line 80,40 0,40", "line 0,40 0,0"]);
    solid(&mut part, "extrude 2 8 as plate");
    draw(&mut part, &["line 35,-5 45,-5", "line 45,-5 45,45", "line 45,45 35,45", "line 35,45 35,-5"]);
    solid(&mut part, "extrude 4 8 as slot");
    solid(&mut part, "subtract plate slot as cut");
    solid(&mut part, "drill plate/face:top 6 at 20,20");
    let top = Reference::new(FeatureId(3), "face", "top");

    let cancel = Cancel::new().expect("a cancel handle");
    let built = cad::evaluate(&part).expect("the slotted plate evaluates");
    assert_eq!(
        built.program.faces.iter().map(|w| w.reference.as_str()).collect::<Vec<_>>(),
        ["3/face:top"]
    );
    let e = solids::evaluate_with(&worker_path(&workers, RELEASED_DRIVER), &built.program, &cancel)
        .expect("the released kernel evaluates every step");
    let m = e.face("3/face:top").expect("the top is answered");
    assert!(matches!(m.matched(), Match::Split(ref s) if s.len() == 2), "{m:?}");
    let [left, right] = m.descendants.as_slice() else {
        panic!("two descendants: {m:?}");
    };
    assert!((left.area_mm2 - (1_400. - 9. * PI)).abs() <= 0.02, "{left:?}");
    assert!((right.area_mm2 - 1_400.).abs() <= 0.02, "{right:?}");
    for (d, x) in [(left, [0., 35.]), (right, [45., 80.])] {
        let [px, py, pz] = d.point_mm;
        assert!(px > x[0] && px < x[1] && py > 0. && py < 40., "{d:?}");
        assert!((pz - 8.).abs() <= 1e-9, "{d:?}");
    }
    assert_eq!(m.chosen, None);

    let chosen = edit::propose(
        &part,
        &Change::Choose {
            reference: top.clone(),
            at_mm: Some(right.point_mm),
        },
    )
    .expect("a point on the right descendant");
    let built = cad::evaluate(&chosen).expect("it evaluates");
    assert_eq!(built.anchor_mm(&top), Some(right.point_mm));
    let e = solids::evaluate_with(&worker_path(&workers, RELEASED_DRIVER), &built.program, &cancel).expect("evaluated again");
    assert_eq!(e.face("3/face:top").expect("answered").chosen, Some(1));
}

fn released_workers() -> PathBuf {
    PathBuf::from(
        std::env::var_os("LINCE_CAD_WORKERS")
            .expect("LINCE_CAD_WORKERS names the directory holding the CI's lince-cad-* programs"),
    )
}

fn centred_carrier(bore: f64) -> lince_world::cad::history::History {
    use lince_world::cad::edit::{self, Change};
    use lince_world::cad::history::FeatureId;
    use lince_world::cad::sketch;

    let mut part = edit::new_part("carrier").expect("a blank part");
    let add = |part: &mut lince_world::cad::history::History, change: Change| {
        let preview = edit::preview(part, &change).expect("a change the part can take");
        assert!(preview.acceptable(), "{preview}");
        *part = preview.candidate;
    };
    let outline = part.next_id();
    add(&mut part, Change::Drawing { plane: FeatureId(1) });
    for op in ["line -40,-20 40,-20", "line 40,-20 40,20", "line 40,20 -40,20", "line -40,20 -40,-20"] {
        add(
            &mut part,
            Change::Draw {
                drawing: outline,
                op: sketch::parse_op(op).expect(op),
                suppress: Vec::new(),
            },
        );
    }
    for command in [
        format!("extrude {} 8 as plate", outline.0),
        format!("drill plate/face:top {bore} at 0,0"),
    ] {
        let change = edit::parse_solid(&part, &command).expect(&command);
        add(&mut part, change);
    }
    part
}

fn numbers(text: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut quoted = false;
    let mut word = String::new();
    let mut after_hash = false;
    for c in text.chars().chain(std::iter::once(',')) {
        if c == '\'' {
            quoted = !quoted;
            continue;
        }
        if quoted {
            continue;
        }
        if c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'E' {
            word.push(c);
        } else {
            if !word.is_empty() && !after_hash {
                if let Ok(v) = word.parse::<f64>() {
                    out.push(v);
                }
            }
            word.clear();
            after_hash = c == '#';
        }
    }
    out
}

#[test]
#[ignore = "needs the Brepkit comparison adapter and the OCCT reference in LINCE_CAD_WORKERS"]
fn the_released_kernel_exports_the_carrier_plate_as_ap242_and_a_rechecked_3mf() {
    use lince_laboratory::bracket::solids;
    use lince_world::cad::exchange::{self as x, BuildSettings, ExportRequest};
    use lince_world::cad::history as cad;
    use std::f64::consts::PI;

    let workers = released_workers();
    let cancel = Cancel::new().expect("a cancel handle");
    let exact = (3_200. - 25. * PI) * 8.;
    let part = centred_carrier(10.);
    let revision = part.revision();
    let built = cad::rebuild(&part).expect("the plate rebuilds");
    let request = ExportRequest {
        schema: x::SCHEMA.into(),
        part: "carrier".into(),
        revision: revision.clone(),
        program: built.program.clone(),
        step: true,
        build: Some(BuildSettings::parse("0.01", "+x", "production, materials").expect("settings")),
    };
    let answer = solids::export_with(&worker_path(&workers, RELEASED_DRIVER), &request, &cancel).expect("the plate exports");
    assert_eq!(answer.kernel, RELEASED_DRIVER);
    let [body] = answer.bodies.as_slice() else {
        panic!("one body: {:?}", answer.bodies);
    };
    assert!((body.volume_mm3 - exact).abs() <= VOLUME_MM3, "{} mm³", body.volume_mm3);
    for (k, want) in [0., 0., 4.].into_iter().enumerate() {
        assert!((body.centroid_mm[k] - want).abs() <= 0.001, "{:?}", body.centroid_mm);
    }
    assert!(answer.model_precision_mm <= 0.001);

    let step = answer.step.as_ref().expect("the STEP export");
    assert_eq!(x::file_schema(&step.text), x::AP242_SCHEMA);
    assert_eq!(x::revision_of(&step.text).as_deref(), Some(revision.as_str()));
    assert!(!step.text.contains("TRIANGULATED") && !step.text.contains("TESSELLATED"));
    let all = x::entities(&step.text).expect("instances");
    let by_id: std::collections::BTreeMap<u64, &x::Entity> = all.iter().map(|e| (e.id, e)).collect();
    let cylinders: Vec<&x::Entity> = all.iter().filter(|e| e.kind == "CYLINDRICAL_SURFACE").collect();
    let [cylinder] = cylinders.as_slice() else {
        panic!("one cylindrical surface, the bore: {} found", cylinders.len());
    };
    let radius = *numbers(&cylinder.text).last().expect("a radius");
    assert!((2. * radius - 10.).abs() <= 0.001, "bore Ø{} mm", 2. * radius);
    let placement = by_id[&cylinder.refs()[0]];
    let direction = numbers(&by_id[&placement.refs()[1]].text);
    assert!(
        direction.len() == 3 && direction[0].abs() < 1e-9 && direction[1].abs() < 1e-9
            && (direction[2].abs() - 1.).abs() < 1e-9,
        "the bore's axis {direction:?}"
    );
    assert_eq!(step.surfaces.get("CYLINDRICAL_SURFACE"), Some(&1));
    answer
        .step_faithful()
        .expect("the evaluator returned a STEP export")
        .expect("brepkit reads its export back as the plate");
    let back: f64 = step.readback.iter().map(|b| b.volume_mm3).sum();
    assert!((back - exact).abs() <= VOLUME_MM3, "read back {back} mm³");

    let comparison = compare_shapes_in(
        &workers,
        &[Shape {
            name: "exported",
            step: step.text.as_bytes(),
            plate: BRACKET,
        }],
        &cancel,
    )
    .expect("the comparison runs");
    let occt = comparison
        .records
        .get("occt")
        .and_then(|r| r.readback_mm3)
        .expect("OCCT reads the AP242 file");
    assert!((occt - exact).abs() <= VOLUME_MM3, "OCCT read {occt} mm³");

    let build = answer.build.as_ref().expect("the 3MF build");
    let bytes = x::unhex(&build.hex).expect("the build's bytes");
    assert!(bytes.starts_with(b"PK"), "a 3MF package is a ZIP");
    assert_eq!(build.extensions, ["production"]);
    let r = &build.recheck;
    println!("{}", r.summary());
    assert!(r.passed(), "{}", r.summary());
    assert_eq!(r.unit, "millimeter");
    let slack = 0.01 + 0.001;
    for (k, want) in [[-4., 4.], [-20., 20.], [0., 80.]].into_iter().enumerate() {
        for s in 0..2 {
            assert!((r.extent_mm[k][s] - want[s]).abs() <= slack, "{:?}", r.extent_mm);
        }
    }
    assert!((r.volume_mm3 - exact).abs() <= r.volume_bound_mm3, "{}", r.summary());
    let cut = |x: f64| 320. - if x.abs() < 5. { 16. * (25. - x * x).sqrt() } else { 0. };
    for (layer, x) in r.layers.iter().zip([-19.896, 0.104, 20.104]) {
        assert!((layer.exact_area_mm2 - cut(x)).abs() <= 0.001, "{layer:?} against {}", cut(x));
        assert!((layer.mesh_area_mm2 - cut(x)).abs() <= layer.bound_mm2 + 0.001, "{layer:?}");
    }

    let wider = centred_carrier(12.);
    assert_ne!(wider.revision(), revision);
    let again = ExportRequest {
        revision: wider.revision(),
        program: cad::rebuild(&wider).expect("rebuilds").program,
        build: None,
        ..request
    };
    let answer = solids::export_with(&worker_path(&workers, RELEASED_DRIVER), &again, &cancel).expect("the wider bore exports");
    let text = &answer.step.as_ref().expect("STEP").text;
    assert_eq!(x::revision_of(text), Some(wider.revision()));
    let wider_exact = (3_200. - 36. * PI) * 8.;
    assert!((answer.volume_mm3().0 - wider_exact).abs() <= VOLUME_MM3);
}

#[test]
fn lince_checks_step_support_before_asking_for_geometry() {
    use lince_laboratory::bracket::solids::{ExchangeKernel, ImportFailure, import_method};
    use lince_world::cad::exchange::{
        ExportAnswer, ExportRequest, ImportReport, ImportRequest, Imported, hex,
    };
    use sha2::{Digest, Sha256};

    struct Reader;

    impl ExchangeKernel for Reader {
        fn identity(&self) -> (String, String) {
            ("reader".into(), "1".into())
        }

        fn import(&mut self, _: &ImportRequest, _: &str) -> Result<Imported, ImportFailure> {
            Err(ImportFailure::Missing("geometry requested".into()))
        }

        fn export(&mut self, _: &ExportRequest) -> Result<ExportAnswer, String> {
            unreachable!()
        }
    }

    let read = |bytes: &[u8]| {
        let request = ImportRequest::new("mechanical/imports/plate.step", &hex(&Sha256::digest(bytes)))
            .expect("valid request");
        let answer = import_method(&mut Reader, bytes, &request.to_json()).expect("import report");
        serde_json::from_slice::<ImportReport>(&answer).expect("readable report")
    };
    let report = read(STEP);
    assert_eq!(report.missing, ["geometry requested"]);
    let offset = std::str::from_utf8(STEP)
        .unwrap()
        .replace("#32 = PLANE('',#33);", "#32 = OFFSET_SURFACE('',#33,1.,.F.);");
    let report = read(offset.as_bytes());
    assert!(report.unsupported.iter().any(|s| s.starts_with("OFFSET_SURFACE")));
    assert!(report.missing.is_empty());
    assert!(report.imported.is_none());
}

#[test]
#[ignore = "needs the Brepkit comparison adapter in LINCE_CAD_WORKERS"]
fn the_released_kernel_imports_a_foreign_solid_and_builds_on_it() {
    use lince_laboratory::bracket::solids;
    use lince_world::cad::edit::{self, Change};
    use lince_world::cad::exchange as x;
    use lince_world::cad::history::{self as cad, FeatureId};
    use sha2::{Digest, Sha256};
    use std::f64::consts::PI;

    let workers = released_workers();
    let cancel = Cancel::new().expect("a cancel handle");
    let exact = (3_200. - 25. * PI) * 8.;
    let file = "mechanical/imports/carrier-occt.step";
    let report = solids::import_with(&worker_path(&workers, RELEASED_DRIVER), file, STEP, &cancel).expect("the import runs");
    println!("{}", report.summary());
    let imported = report.imported.clone().expect("the plate imports");
    assert!(report.unsupported.is_empty() && report.missing.is_empty());
    assert_eq!(imported.sha256, x::hex(&Sha256::digest(STEP)));
    assert!((imported.volume_mm3 - exact).abs() <= VOLUME_MM3, "{}", imported.summary());
    for (k, want) in [0., 0., 4.].into_iter().enumerate() {
        assert!((imported.centroid_mm[k] - want).abs() <= 0.001, "{:?}", imported.centroid_mm);
    }
    let [bore] = imported.cylinders.as_slice() else {
        panic!("one cylinder: {:?}", imported.cylinders);
    };
    assert!((2. * bore.radius_mm - 10.).abs() <= 0.001 && (bore.direction[2].abs() - 1.).abs() < 1e-9);
    assert_eq!(imported.faces.len(), 6, "{}", imported.faces_text());
    let top = imported
        .faces
        .iter()
        .find(|f| (f.frame.normal[2] - 1.).abs() < 1e-9 && (f.frame.origin[2] - 8.).abs() < 1e-6)
        .expect("the top face, facing up at z = 8");
    assert!(top.outline.is_some(), "the top's outline is exact");

    let mut part = edit::new_part("adapter").expect("a blank part");
    for change in [
        Change::Import {
            name: "foreign".into(),
            imported: imported.clone(),
        },
        edit::parse_solid(&part_after_import(&imported), &format!("drill foreign/face:{} 6 at 20,10", top.tag))
            .expect("a drill"),
    ] {
        let preview = edit::preview(&part, &change).expect("a change the part can take");
        assert!(preview.acceptable(), "{preview}");
        part = preview.candidate;
    }
    let built = cad::rebuild(&part).expect("the adapter rebuilds");
    let mut program = built.program.clone();
    program
        .attach(&|f: &str| (f == file).then(|| (STEP.to_vec(), x::hex(&Sha256::digest(STEP)))))
        .expect("the recorded version attaches");
    let e = solids::evaluate_with(&worker_path(&workers, RELEASED_DRIVER), &program, &cancel).expect("the kernel builds on the import");
    let drilled = e.body(&cad::body_key(FeatureId(2))).expect("the imported body").volume_mm3;
    assert!(
        (drilled - (exact - 9. * PI * 8.)).abs() <= VOLUME_MM3,
        "{drilled} mm³ against {}",
        exact - 9. * PI * 8.
    );

    let text = std::str::from_utf8(STEP).expect("text");
    assert!(text.contains("#32 = PLANE('',#33);"));
    let offset = text.replace("#32 = PLANE('',#33);", "#32 = OFFSET_SURFACE('',#33,1.,.F.);");
    let report = solids::import_with(&worker_path(&workers, RELEASED_DRIVER), file, offset.as_bytes(), &cancel).expect("it runs");
    assert!(report.imported.is_none());
    assert!(report.unsupported.iter().any(|u| u.starts_with("OFFSET_SURFACE")), "{}", report.summary());

    let mesh_only = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n\
        #1=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));\n\
        #2=TRIANGULATED_FACE('',#1,0,(),$,(1,2,3),((1,2,3)));\n\
        #3=TESSELLATED_SHELL('',(#2),$);\nENDSEC;\nEND-ISO-10303-21;\n";
    let report = solids::import_with(&worker_path(&workers, RELEASED_DRIVER), file, mesh_only.as_bytes(), &cancel).expect("it runs");
    assert!(report.imported.is_none());
    assert!(report.missing.iter().any(|m| m.contains("closed solid")), "{}", report.summary());
}

fn part_after_import(imported: &lince_world::cad::exchange::Imported) -> lince_world::cad::history::History {
    use lince_world::cad::edit::{self, Change};
    let part = edit::new_part("adapter").expect("a blank part");
    edit::propose(
        &part,
        &Change::Import {
            name: "foreign".into(),
            imported: imported.clone(),
        },
    )
    .expect("the import is taken")
}
