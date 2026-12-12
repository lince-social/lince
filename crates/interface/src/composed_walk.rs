//! A local support composition uses the same brick spans and upright-capsule queries as the field editor.
use crate::place_form::Form;
use lince_world::{
    field::{
        DistanceField, Edit, Frame, Op, Shape,
        extract::Products,
        query::{Figure, Route, walk},
    },
    math::Vec3,
};
use serde_json::Value;
const FORM: Form = Form {
    fields: &[
        (
            "Layers (metres, boxes by centre and half-size)",
            r#"[["ground","support",[0,0,-0.3],[5,2,0.3]],["bridge","support",[0,0,2.6],[1,2,0.2]],["wall","support",[2,0,1.5],[0.25,2,1.5]],["opening","opening",[2,0,1.3],[0.5,0.75,1.4]],["step","support",[3.5,0,0.1],[0.75,0.8,0.1]],["imagery","appearance",[6,0,0],[1,2,0.1]]]"#,
        ),
        ("Feet XYZ (m)", "[-4,0,0]"),
        ("Destination XY (m)", "[4,0]"),
        (
            "Capsule radius, height, step, max slope degrees",
            "[0.25,1.7,0.35,45]",
        ),
    ],
    actions: &["Inspect support at feet", "Walk to destination"],
    apply,
};
fn vector(v: &Value) -> Result<Vec3, String> {
    let a: [f32; 3] = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
    if a.iter().any(|x| !x.is_finite() || x.abs() > 100.) {
        return Err("Coordinate outside the 100 m local review volume".into());
    }
    Ok(Vec3::from_array(a))
}
fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    let layers: Vec<(String, String, Value, Value)> =
        serde_json::from_str(&v[0]).map_err(|e| e.to_string())?;
    if layers.len() > 64 {
        return Err("Select at most 64 support layers".into());
    }
    let xyz: Value = serde_json::from_str(&v[1]).map_err(|e| e.to_string())?;
    let feet = vector(&xyz)?;
    let to: [f32; 2] = serde_json::from_str(&v[2]).map_err(|e| e.to_string())?;
    if to.iter().any(|x| !x.is_finite() || x.abs() > 100.) {
        return Err("Destination outside local volume".into());
    }
    let [radius, height, step, slope]: [f32; 4] =
        serde_json::from_str(&v[3]).map_err(|e| e.to_string())?;
    if !(0.1..=1.).contains(&radius)
        || !(2. * radius..=4.).contains(&height)
        || !(0.05..=1.).contains(&step)
        || !(0.0..=80.).contains(&slope)
    {
        return Err("Invalid capsule dimensions or walk limits".into());
    }
    let figure = Figure {
        radius,
        height,
        step,
        min_up: slope.to_radians().cos(),
    };
    let sample = 0.125;
    let mut work = 0.;
    let mut field = DistanceField::new(Frame::default(), sample);
    let mut visible = Vec::new();
    let mut support = Vec::new();
    for (id, role, c, h) in layers {
        let centre = vector(&c)?;
        let half = vector(&h)?;
        if half.x <= 0. || half.y <= 0. || half.z <= 0. {
            return Err("Each box needs positive half-sizes".into());
        }
        let op = match role.as_str() {
            "support" => {
                support.push(id);
                Op::Add
            }
            "opening" => Op::Protect,
            "appearance" => {
                visible.push(id);
                continue;
            }
            _ => return Err("Use support, opening or appearance".into()),
        };
        let d = half * (2. / sample) + Vec3::new(24., 24., 24.);
        work += d.x * d.y * d.z;
        if work > 4_000_000. {
            return Err("Selected support exceeds the local review budget".into());
        }
        field.apply(Edit {
            op,
            shape: Shape::Box { centre, half },
        });
    }
    let mut products = Products::new();
    products.update(&mut field);
    let mut next = v.to_vec();
    let spans = field.walkable(feet.x, feet.y, &figure);
    let mut report = format!(
        "Supported layers {support:?}; appearance only {visible:?}. Walkable spans at feet {spans:?}. Static support triangles {}.",
        products.triangle_count()
    );
    if action == "Walk to destination" {
        let result = walk(
            &field,
            &products,
            &figure,
            &Route {
                from: [feet.x, feet.y],
                to,
                start_z: feet.z,
                stride: 0.125,
                fall: 0.5,
            },
        );
        if let Some(rest) = result.path.last() {
            next[1] = serde_json::to_string(&rest.feet.to_array()).map_err(|e| e.to_string())?
        }
        report.push_str(&format!(
            " Supported samples {}. {}. Final feet {}",
            result.path.len(),
            result.blocked.unwrap_or("Destination reached"),
            next[1]
        ));
    }
    Ok((next, report))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_clearances_match_the_support_field_within_five_centimetres() {
        let layers: Vec<(String, String, Value, Value)> =
            serde_json::from_str(FORM.fields[0].1).unwrap();
        let mut field = DistanceField::new(Frame::default(), 0.125);
        for (_, role, c, h) in layers {
            let op = match role.as_str() {
                "support" => Op::Add,
                "opening" => Op::Protect,
                "appearance" => continue,
                other => panic!("unexpected layer {other}"),
            };
            field.apply(Edit {
                op,
                shape: Shape::Box {
                    centre: vector(&c).unwrap(),
                    half: vector(&h).unwrap(),
                },
            });
        }
        let near = |got: f32, expected: f32| {
            assert!(
                (got - expected).abs() <= 0.05,
                "{got} m, expected {expected} m"
            );
        };
        let bridge = field.column(0, 0);
        near(bridge[0].floor, 0.);
        near(bridge[0].ceiling, 2.4);
        let centre = Vec3::new(2., 0., 1.);
        let distance = |dir| field.ray(centre, dir, 3.).unwrap().0;
        near(distance(Vec3::Y) + distance(-Vec3::Y), 1.5);
        near(centre.z + distance(Vec3::Z), 2.7);
        assert!(field.column(48, 0).is_empty());
    }

    #[test]
    fn underpass_and_appearance_gap() {
        let mut v = FORM
            .fields
            .iter()
            .map(|(_, s)| s.to_string())
            .collect::<Vec<_>>();
        let (mut n, report) = apply(FORM.actions[1], &v).unwrap();
        assert!(report.contains("Destination reached"), "{report}");
        let feet: [f32; 3] = serde_json::from_str(&n[1]).unwrap();
        assert!((feet[2] - 0.2).abs() <= 0.05, "{report}");
        n[2] = "[6,0]".into();
        assert!(
            !apply(FORM.actions[1], &n)
                .unwrap()
                .1
                .contains("Destination reached")
        );
        v[1] = "[0,0,0]".into();
        let spans = apply(FORM.actions[0], &v).unwrap().1;
        assert!(spans.matches("Span").count() >= 2, "{spans}");
    }
}

crate::place_form::declare_form!(
    "composed_walk",
    "Walk a composed place",
    "Generate support from authored solid layers, inspect stacked spans and walk a capsule."
);
