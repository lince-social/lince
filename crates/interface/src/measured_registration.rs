use crate::place_form::Form;
use lince_world::registration::{Control, Point, Scale, register};

const FORM: Form = Form {
    fields: &[
        ("Source model and local frame", "Model A"),
        ("Target frame (metres)", "Bench"),
        (
            "Control pairs (x y z X Y Z sigma; separate with semicolons)",
            "0 0 0 3 5 7 .01; 1 0 0 3 7 7 .01; 0 1 0 1 5 7 .01; 0 0 1 3 5 9 .01",
        ),
        ("Independent check pairs", "1 2 3 -1 7 13 .01"),
        ("Metres per source unit or estimate", "estimate"),
    ],
    actions: &["Register model"],
    apply: evaluate,
};
pub(super) fn pairs(input: &str) -> Result<Vec<Control>, String> {
    input
        .split(';')
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            let v = s
                .split_whitespace()
                .map(str::parse::<f64>)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Expected finite numeric coordinates".to_string())?;
            let [x, y, z, a, b, c, sigma] = v[..] else {
                return Err("Expected seven values per control".into());
            };
            Ok(Control {
                local: Point::new(x, y, z),
                target_m: Point::new(a, b, c),
                sigma_m: sigma,
            })
        })
        .collect()
}
pub(super) fn evaluate(_: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    if v[0].trim().is_empty() || v[1].trim().is_empty() {
        return Err("Name both coordinate frames".into());
    }
    let controls = pairs(&v[2])?;
    let held = pairs(&v[3])?;
    let scale = if v[4].trim() == "estimate" {
        Scale::Estimate
    } else {
        Scale::Known(
            v[4].trim()
                .parse()
                .map_err(|_| "Invalid metres per source unit")?,
        )
    };
    let r = register(&controls, &held, scale)?;
    let prediction: Vec<_> = held
        .iter()
        .map(|p| r.estimate.position_covariance(p.local).trace().sqrt())
        .collect();
    Ok((
        v.to_vec(),
        format!(
            "Estimated {} → {} · {:.8} m/unit\nRotation {}\nSource centre {} · target centre {} m\nFit residuals (m) {:?}\nLeave one out (m) {:?}\nIndependent residuals (m) {:?}\nPredicted position RMS (m) {:?}",
            v[0],
            v[1],
            r.estimate.scale,
            r.estimate.rotation,
            r.estimate.centre,
            r.estimate.target_centre_m,
            r.fit_residual_m,
            r.leave_one_out_m,
            r.withheld_residual_m,
            prediction
        ),
    ))
}

crate::place_form::declare_form!(
    "measured_registration",
    "Measured registration",
    "Align a model to measured coordinates and inspect independent check points."
);
