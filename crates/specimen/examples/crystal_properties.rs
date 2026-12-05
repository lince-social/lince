//! Inline derivation replay for the two independent stage 133/134 fixtures.
use lince_specimen::{
    crystal::{Number, read_cif},
    properties::{Evidence, density, elastic::Stiffness},
};
use std::collections::BTreeMap;

fn main() -> Result<(), String> {
    let crystal = read_cif(include_str!("../tests/data/cell.cif"))?;
    let mass = |value| Number {
        value,
        uncertainty: None,
    };
    let carbon_oxygen = BTreeMap::from([(6, mass(12.0)), (8, mass(16.0))]);
    let density = density::derive(
        &crystal,
        Evidence {
            specimen_revision: "cell.cif · stage 049 fixture".into(),
            data_source: "synthetic carbon/oxygen site masses, 12 and 16 g/mol".into(),
            conditions: "stated nonorthogonal unit cell at its CIF reference conditions".into(),
        },
        &carbon_oxygen,
    )?;
    println!("{density}");

    let silicon = Stiffness::cubic(165.7, 63.9, 79.6, "GPa")?;
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let axes = [[h, -h, 0.], [h, h, 0.], [0., 0., 1.]];
    let result = silicon.report(
        axes,
        Evidence {
            specimen_revision: "silicon · 2014 tabulation".into(),
            data_source:
                "Zhang et al., J. Synchrotron Rad. 21, 507–517. DOI 10.1107/S1600577514004962"
                    .into(),
            conditions: "linear cubic silicon, [110] orientation and random aggregate comparison"
                .into(),
        },
    )?;
    print!("{result}");
    Ok(())
}
