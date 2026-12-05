//! Read one "fit|check x y z X Y Z sigma" control per line, target in metres.
use lince_world::registration::{Control, Point, Scale, register};
use std::io::{self, BufRead};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let scale = match std::env::args().nth(1).as_deref() {
        None | Some("estimate") => Scale::Estimate,
        Some(s) => Scale::Known(s.parse()?),
    };
    let mut fit = Vec::new();
    let mut check = Vec::new();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut fields = line.split_whitespace();
        let list = match fields.next() {
            None => continue,
            Some("fit") => &mut fit,
            Some("check") => &mut check,
            _ => return Err("expected fit or check".into()),
        };
        let values: Vec<f64> = fields.map(str::parse).collect::<Result<_, _>>()?;
        let [x, y, z, a, b, c, s] = values[..] else {
            return Err("expected seven values".into());
        };
        list.push(Control {
            local: Point::new(x, y, z),
            target_m: Point::new(a, b, c),
            sigma_m: s,
        });
    }
    let r = register(&fit, &check, scale)?;
    println!(
        "Estimated model-to-physical transform; scale {} m/unit, rotation {}, source centre {}, target centre {} m",
        r.estimate.scale, r.estimate.rotation, r.estimate.centre, r.estimate.target_centre_m
    );
    println!(
        "Fit residuals (m): {:?}\nLeave-one-out (m): {:?}",
        r.fit_residual_m, r.leave_one_out_m
    );
    for (point, error) in check.iter().zip(r.withheld_residual_m) {
        println!(
            "Check error {error} m, predicted RMS {} m",
            r.estimate.position_covariance(point.local).trace().sqrt()
        );
    }
    Ok(())
}
