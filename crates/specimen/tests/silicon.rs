//! Cubic silicon, crystallographic axes [100], [010], [001]. Values in GPa
//! from L. Zhang, R. Barrett, P. Cloetens, C. Detlefs and M. Sanchez del Rio,
//! J. Synchrotron Rad. 21, 507–517 (2014), section 2, citing Mason (1958).
//! <https://doi.org/10.1107/S1600577514004962> (CC Attribution). The fixture
//! uses the three reported scalar constants only. Rotation and aggregate
//! reference values below were calculated independently from cubic identities.
use lince_specimen::properties::elastic::Stiffness;

fn close_gpa(actual_pa: f64, reference_gpa: f64) {
    assert!(
        (actual_pa / 1e9 - reference_gpa).abs() < 1e-8,
        "expected {reference_gpa} GPa, got {} GPa",
        actual_pa / 1e9
    );
}

#[test]
fn silicon_cube_and_110_orientation() {
    let cube = Stiffness::cubic(165.7, 63.9, 79.6, "GPa").unwrap();
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let turned = cube
        .rotate([[h, -h, 0.0], [h, h, 0.0], [0.0, 0.0, 1.0]])
        .unwrap();
    let c = turned.kelvin_pa();
    // C'1111 = (C11+C12)/2 + C44, C'1122 = (C11+C12)/2 - C44.
    close_gpa(c[0][0], 194.4);
    close_gpa(c[0][1], 35.2);
    close_gpa(c[2][2], 165.7);

    // For a random cubic aggregate, K=(C11+2*C12)/3. Shear irreducible
    // modes (C11-C12)/2 and C44 have multiplicities two and three.
    for stiffness in [cube, turned] {
        let aggregate = stiffness.random_aggregate().unwrap();
        close_gpa(aggregate.voigt.bulk_pa, 97.83333333333333);
        close_gpa(aggregate.reuss.bulk_pa, 97.83333333333333);
        close_gpa(aggregate.voigt.shear_pa, 68.12);
        close_gpa(aggregate.reuss.shear_pa, 64.95094581596665);
        close_gpa(aggregate.hill.shear_pa, 66.53547290798332);
        let [lo, hi] = aggregate
            .hashin_shtrikman
            .expect("random cubic polycrystal");
        assert!(aggregate.reuss.shear_pa < lo.shear_pa && lo.shear_pa < hi.shear_pa);
        assert!(hi.shear_pa < aggregate.voigt.shear_pa);
    }
}
