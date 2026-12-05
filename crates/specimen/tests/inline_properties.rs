use lince_specimen::{
    crystal::{Number, read_cif},
    properties::{
        Evidence,
        density::{Parameter, derive},
        elastic::Stiffness,
    },
};
use std::collections::BTreeMap;

fn evidence() -> Evidence {
    Evidence {
        specimen_revision: "synthetic-v1".into(),
        data_source: "authored calibration".into(),
        conditions: "ideal, unloaded reference cell".into(),
    }
}
fn measured(v: f64, s: f64) -> Number {
    Number {
        value: v,
        uncertainty: Some(s),
    }
}
fn close(a: f64, b: f64, t: f64) {
    assert!((a - b).abs() < t, "{a} versus {b}, tolerance {t}");
}
const CELL: &str = include_str!("data/cell.cif");

#[test]
fn ideal_density_uses_single_cell_orbits_and_propagates_systematic_mass_errors() {
    let exact_others = CELL
        .replace("_cell_length_b 5\n", "_cell_length_b 5(0)\n")
        .replace("_cell_length_c 8\n", "_cell_length_c 8(0)\n")
        .replace(" 90\n", " 90(0)\n")
        .replace(" 120\n", " 120(0)\n")
        .replace("0 0 0 1\n", "0 0 0 1(0)\n")
        .replace(".1 .2 .5\n", ".1 .2 .50(2)\n");
    let mut cell = read_cif(&exact_others).unwrap();
    let masses = BTreeMap::from([(6, measured(12., 0.1)), (8, measured(16., 0.2))]);
    let d = derive(&cell, evidence(), &masses).unwrap();
    // One special site and a half-occupied two-member orbit at gamma=120°.
    let unit = 1000. / (0.602214076 * 100. * 3_f64.sqrt());
    close(d.kg_m3, 28. * unit, 1e-10);
    let sigma = unit
        * (0.1_f64.powi(2)
            + 0.2_f64.powi(2)
            + (32_f64 * 0.02).powi(2)
            + (28_f64 * 0.1 / 5.).powi(2))
        .sqrt();
    close(d.independent_std_kg_m3.unwrap(), sigma, 1e-9);
    let mode = BTreeMap::from([
        (Parameter::MolarMass(6), 0.1),
        (Parameter::MolarMass(8), -0.1),
    ]);
    close(d.correlated_std_kg_m3(&[mode]).unwrap(), 0., 1e-12);
    cell.edit_site("O1", [".25", ".1", ".2"], Some(".25"))
        .unwrap();
    let next = derive(
        &cell,
        Evidence {
            specimen_revision: "synthetic-v2".into(),
            ..evidence()
        },
        &masses,
    )
    .unwrap();
    close(next.kg_m3, 20. * unit, 1e-10);
    assert!(next.independent_std_kg_m3.is_none());
    assert!(derive(&cell, evidence(), &BTreeMap::new()).is_err());
    assert!(cell.set_cell(["0", "1", "1", "90", "90", "90"]).is_err());
}

const ID: [[f64; 3]; 3] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

#[test]
fn isotropic_control_and_first_order_uncertainties() {
    // Lamé lambda=20 GPa and G=30 GPa. All stiffnesses share a 1% scale error.
    let input = Stiffness::measured_cubic([80., 20., 30.], "GPa", &[[0.8, 0.2, 0.3]]).unwrap();
    let report = input.report(ID, evidence()).unwrap();
    let estimates = report.random;
    for m in [
        estimates.voigt,
        estimates.reuss,
        estimates.hill,
        estimates.hashin_shtrikman.unwrap()[0],
        estimates.hashin_shtrikman.unwrap()[1],
        estimates.self_consistent.unwrap(),
    ] {
        close(m.bulk_pa / 1e9, 40., 1e-10);
        close(m.shear_pa / 1e9, 30., 1e-10);
        close(m.young_pa / 1e9, 72., 1e-10);
        close(m.poisson, 0.2, 1e-12);
    }
    let std = report.random_std.unwrap();
    close(std.hill.bulk_pa / 1e9, 0.4, 1e-10);
    close(std.self_consistent.unwrap().shear_pa / 1e9, 0.3, 1e-10);
    close(std.hashin_shtrikman.unwrap()[0].poisson, 0., 1e-12);
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let rotated = input
        .rotate([[h, -h, 0.], [h, h, 0.], [0., 0., 1.]])
        .unwrap();
    close(rotated.kelvin_pa()[5][5] / 1e9, 60., 1e-10);
    close(rotated.kelvin_std_pa().unwrap()[5][5] / 1e9, 0.6, 1e-10);
    assert!(Stiffness::cubic(1., 1., 1., "GPa").is_err());
    assert!(Stiffness::cubic(2., 1., 1., "K").is_err());
    assert!(input.rotate([[-1., 0., 0.], ID[1], ID[2]]).is_err());
    assert!(input.rotate([[1., 0.1, 0.], ID[1], ID[2]]).is_err());
}

#[test]
fn texture_is_an_orientation_average_of_tensors() {
    let mut c = [[0.; 6]; 6];
    for (i, v) in [60., 120., 90., 10., 20., 30.].into_iter().enumerate() {
        c[i][i] = v;
    }
    let input = Stiffness::engineering(c, "GPa").unwrap();
    let turn = [[0., -1., 0.], [1., 0., 0.], [0., 0., 1.]];
    let out = input.average_texture(&[(ID, 1.), (turn, 1.)]).unwrap();
    close(out.tensors.voigt_pa[0][0] / 1e9, 90., 1e-10);
    close(out.tensors.reuss_pa[0][0] / 1e9, 80., 1e-10);
    close(out.tensors.hill_pa[0][0] / 1e9, 85., 1e-10);
    assert!(out.standard_uncertainties.is_none());
    assert!(input.random_aggregate().unwrap().hashin_shtrikman.is_none());
    assert!(input.average_texture(&[(turn, -1.)]).is_err());
}
