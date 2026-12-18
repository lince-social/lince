//! Ailuros 04 · "Let people select a plane, draw and trim lines, arcs and circles, constrain
//! distances, angles, tangencies and symmetry, and name dimensions with units. Show remaining
//! freedoms directly on the sketch. Identify a conflicting constraint set and offer reversible
//! repairs."
//!
//! The route is the Part editor's own: a blank part, a plane chosen, `Change::Drawing` on it and
//! one `Change::Draw` per typed command, each previewed with [`edit::preview`] and accepted only
//! when acceptable. Every expected position is a hand calculation:
//!
//! - an 80 × 40 mm rectangle fixed at the origin, its width named `width_mm`, has its corners at
//!   (0, 0), (80, 0), (80, 40) and (0, 40); renamed to 100 mm, the far corners move to x = 100;
//! - a Ø10 circle tangent to the top side of the 100 × 40 mm rectangle, its centre on the
//!   rectangle's vertical axis of symmetry, has its centre at (50, 35);
//! - a circle of radius 5 about (20, 20) trimmed against the line y = 20 keeps the arc between
//!   (25, 20) and (15, 20);
//! - a 60° line of 50 mm from the origin ends at (25, 25√3).

use lince_world::cad::edit::{self, Change};
use lince_world::cad::history::{self as cad, FeatureId, FeatureKind, Parameter};
use lince_world::cad::sketch::{self, Op};

const LENGTH_MM: f64 = 0.001;

fn accept(history: &mut cad::History, change: Change) -> edit::Preview {
    let preview = edit::preview(history, &change).expect("a change the part can take");
    assert!(preview.acceptable(), "{preview}");
    *history = preview.candidate.clone();
    preview
}

fn draw(history: &mut cad::History, drawing: FeatureId, command: &str) -> edit::Preview {
    let op = sketch::parse_op(command).expect(command);
    accept(
        history,
        Change::Draw {
            drawing,
            op,
            suppress: Vec::new(),
        },
    )
}

fn solved(history: &cad::History, drawing: FeatureId) -> (sketch::Drawing, sketch::Analysis) {
    let d = history.drawings[&drawing].clone();
    let a = sketch::analyse(&d, &|p: &Parameter, unit: &str| {
        edit::drawing_value(history, p, unit)
    })
    .expect("a drawing that solves");
    (d, a)
}

fn at(a: &sketch::Analysis, point: usize, want: [f64; 2]) {
    let got = a.points[point];
    assert!(
        (got[0] - want[0]).abs() <= LENGTH_MM && (got[1] - want[1]).abs() <= LENGTH_MM,
        "p{} at {got:?}, not {want:?}",
        point + 1
    );
}

#[test]
fn a_drawing_is_constrained_trimmed_and_repaired_on_a_chosen_plane() {
    let mut part = edit::new_part("carrier").expect("a new part");
    let plane = part.features[0].id;
    accept(&mut part, Change::Drawing { plane });
    let drawing = part
        .features
        .iter()
        .find(|f| f.kind == FeatureKind::Drawing)
        .expect("the drawing")
        .id;
    // A rough rectangle, drawn end to end.
    for command in [
        "line 0,0 75,2",
        "line 75,2 78,37",
        "line 78,37 1,42",
        "line 1,42 0,0",
    ] {
        draw(&mut part, drawing, command);
    }
    let (_, a) = solved(&part, drawing);
    assert_eq!(a.freedoms, 8, "four free points");
    accept(
        &mut part,
        Change::Dimension {
            name: "width_mm".into(),
            value: Parameter::typed("80", "mm").unwrap(),
        },
    );
    for command in [
        "fix p1 = 0, 0",
        "horizontal e1",
        "vertical e2",
        "horizontal e3",
        "vertical e4",
        "distance p1 p2 = width_mm",
    ] {
        draw(&mut part, drawing, command);
    }
    let (d, a) = solved(&part, drawing);
    // The height is still free: p3 and p4 can move, and e2, e3 and e4 with them.
    assert_eq!(a.freedoms, 1);
    assert!(a.free_points.contains(&2) && a.free_points.contains(&3));
    assert!(!a.free_points.contains(&0) && !a.free_points.contains(&1));
    assert!(a.freedoms_text(&d).starts_with("1 freedom(s) left · free: p3, p4"));
    draw(&mut part, drawing, "distance p2 p3 = 40 mm");
    let (_, a) = solved(&part, drawing);
    assert_eq!(a.freedoms, 0);
    for (point, want) in [[0., 0.], [80., 0.], [80., 40.], [0., 40.]].into_iter().enumerate() {
        at(&a, point, want);
    }
    // The named width drives the drawing: renamed to 100 mm, the far side follows.
    accept(
        &mut part,
        Change::Dimension {
            name: "width_mm".into(),
            value: Parameter::typed("100", "mm").unwrap(),
        },
    );
    let (_, a) = solved(&part, drawing);
    at(&a, 1, [100., 0.]);
    at(&a, 2, [100., 40.]);
    let built = cad::evaluate(&part).unwrap();
    assert!(built.driven["width_mm"].contains(&drawing));

    // A second width contradicts the first: not acceptable, the set named, repairs offered.
    let conflicting = Change::Draw {
        drawing,
        op: sketch::parse_op("distance p4 p3 = 98 mm").unwrap(),
        suppress: Vec::new(),
    };
    let preview = edit::preview(&part, &conflicting).unwrap();
    assert!(!preview.acceptable());
    assert!(preview.to_string().contains("contradict one another"), "{preview}");
    // k6 is the named width, k8 the new one.
    assert!(preview.sketch_repairs.contains(&5) && preview.sketch_repairs.contains(&7));
    // Repaired by suppressing the named width: acceptable, the width now 98 mm.
    accept(
        &mut part,
        Change::Draw {
            drawing,
            op: sketch::parse_op("distance p4 p3 = 98 mm").unwrap(),
            suppress: vec![5],
        },
    );
    let (_, a) = solved(&part, drawing);
    at(&a, 2, [98., 40.]);
    // The repair is reversible: restoring k6 brings the conflict back, so it is not accepted…
    let restore = edit::preview(
        &part,
        &Change::Draw {
            drawing,
            op: Op::Restore(5),
            suppress: Vec::new(),
        },
    )
    .unwrap();
    assert!(!restore.acceptable());
    // …and restoring it while suppressing the new width returns the drawing to 100 mm.
    accept(
        &mut part,
        Change::Draw {
            drawing,
            op: Op::Restore(5),
            suppress: vec![7],
        },
    );
    let (_, a) = solved(&part, drawing);
    at(&a, 2, [100., 40.]);

    // A circle tangent to the top side, its centre on the vertical axis of symmetry.
    draw(&mut part, drawing, "line 50,-5 50,45");
    draw(&mut part, drawing, "circle 47,30 r 4");
    for command in [
        "symmetric p1 p2 about e5",
        "radius e6 = 5 mm",
        "tangent e3 e6",
        "on p7 e5",
    ] {
        draw(&mut part, drawing, command);
    }
    let (d, a) = solved(&part, drawing);
    let centre = match d.curves[5] {
        sketch::Curve::Circle { centre, .. } => centre,
        other => panic!("{other:?}"),
    };
    at(&a, centre, [50., 35.]);

    // A circle trimmed against a line through it: the upper piece goes, the lower arc stays,
    // its new ends held on the line.
    draw(&mut part, drawing, "line 10,20 30,20");
    draw(&mut part, drawing, "circle 20,20 r 5");
    let round = part.drawings[&drawing].curves.len() - 1;
    draw(&mut part, drawing, &format!("trim e{} at 20,25", round + 1));
    let (d, a) = solved(&part, drawing);
    match d.curves[round] {
        sketch::Curve::Arc { start, end, .. } => {
            at(&a, start, [15., 20.]);
            at(&a, end, [25., 20.]);
        }
        other => panic!("{other:?}"),
    }

    // An angle on a line of its own.
    draw(&mut part, drawing, "line 0,0 30,40");
    let line = part.drawings[&drawing].curves.len();
    for command in [
        format!("distance p1 p{} = 50 mm", part.drawings[&drawing].points.len()),
        format!("angle e1 e{line} = 60 deg"),
    ] {
        draw(&mut part, drawing, &command);
    }
    let (d, a) = solved(&part, drawing);
    at(&a, d.points.len() - 1, [25., 25. * 3f64.sqrt()]);

    // Saved and reopened, the drawing is the same, every constraint with its authored text.
    let reopened = cad::from_json(&part.to_json()).expect("the saved part");
    assert_eq!(reopened.drawings, part.drawings);
    assert_eq!(reopened.to_json(), part.to_json());
    // The drawing publishes each curve as an edge of the plane's height.
    let built = cad::evaluate(&reopened).unwrap();
    assert!(built.references.contains(&cad::Reference::new(drawing, "edge", "e1")));
}
