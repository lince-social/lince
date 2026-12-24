pub mod record;

use super::elastic::{Moduli, Stiffness};
use super::material::{Imported, OriginalValue, Property, Source};
use crate::Result;

pub const GRAINS_ACROSS: f64 = 10.;

pub const NAMES: [&str; 3] = ["youngs_modulus", "shear_modulus", "bulk_modulus"];

pub fn elastic(
    stiffness: &Stiffness,
    constants: &str,
    run: &str,
    revision: &str,
    valid_k: (f64, f64),
    grain_m: f64,
) -> Result<Vec<Imported>> {
    if run.trim().is_empty() {
        return Err("name the specimen run the prediction comes from".into());
    }
    if constants.trim().is_empty() {
        return Err("state the grain's elastic constants as the specimen gives them".into());
    }
    if !((grain_m * GRAINS_ACROSS).is_finite() && grain_m > 0.) {
        return Err(format!("{grain_m} m is no grain size"));
    }
    let bounds = stiffness.random_aggregate()?;
    let spread = stiffness.random_aggregate_std()?;
    let pick = |m: &Moduli, i: usize| match i {
        0 => m.young_pa,
        1 => m.shear_pa,
        _ => m.bulk_pa,
    };
    let smallest = grain_m * GRAINS_ACROSS;
    let mut out = Vec::new();
    for (i, name) in NAMES.iter().enumerate() {
        let (voigt, reuss, hill) = (
            pick(&bounds.voigt, i),
            pick(&bounds.reuss, i),
            pick(&bounds.hill, i),
        );
        let own = spread.as_ref().map_or(0., |s| pick(&s.hill, i));
        let uncertainty = (0.5 * (voigt - reuss)).hypot(own);
        let si = Property::new(
            name,
            "Pa",
            hill,
            uncertainty,
            valid_k,
            Source::Specimen {
                run: run.trim().to_owned(),
            },
            revision,
        )?;
        out.push(Imported {
            si,
            original: OriginalValue {
                text: constants.trim().to_owned(),
                unit: "Pa".to_owned(),
                preparation: format!(
                    "Hill average of the Voigt bound {voigt:.4e} Pa (uniform strain) and the \
                     Reuss bound {reuss:.4e} Pa (uniform stress) over randomly oriented, \
                     equiaxed grains with no texture"
                ),
                orientation: None,
                limits: format!(
                    "length scale: grains of {:.3e} m; holds for features at least {:.3e} m \
                     across ({GRAINS_ACROSS} grains), not for a single grain or a textured part",
                    grain_m, smallest
                ),
            },
        });
    }
    Ok(out)
}
