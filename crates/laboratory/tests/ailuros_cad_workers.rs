//! Ailuros 04 "Evaluate the brepkit adapter against analytical shapes and the optional OCCT
//! reference. Qualify topology, precision, STEP readback and redistribution before selecting a
//! kernel for release", with the workers CI builds.
//!
//! Prerequisite: the `lince-cad-brepkit` and `lince-cad-occt` programs of the CI job "CAD
//! comparison worker" (`.github/workflows/stage-checks.yml`), unpacked into one directory named
//! by `LINCE_CAD_WORKERS`; the OCCT one needs OCCT 7.9 on `LD_LIBRARY_PATH`.
//!
//! The STEP input is `data/carrier-plate.step`: the carrier plate of 04 (80 × 40 × 8 mm with a
//! 10 mm through bore on its axis) written by Open CASCADE 7.6's own STEP processor, a tool
//! outside both adapters and outside this repository's code, with the DRAW script
//!
//! ```text
//! pload MODELING DATAEXCHANGE
//! box b -40 -20 0 80 40 8
//! pcylinder c 5 8
//! bcut plate b c
//! newmodel
//! stepwrite a plate carrier-plate.step
//! ```

use std::path::PathBuf;

use lince_laboratory::bracket::history::BRACKET;
use lince_laboratory::bracket::kernels::{
    BRACKET_SHAPE, Verdict, analytic_plate, compare_shapes_in,
};
use lince_worker::Cancel;

const STEP: &[u8] = include_bytes!("../data/carrier-plate.step");
/// 04's limit on the volume against the closed form, mm³.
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
    let comparison = compare_shapes_in(&workers, &[(BRACKET_SHAPE, STEP)], &cancel)
        .expect("the comparison runs");
    for line in &comparison.lines {
        println!("{line}");
    }
    let plate = analytic_plate(BRACKET.width, BRACKET.depth, BRACKET.height, BRACKET.bore);

    // The reference reaches the closed form on its own: (3200 − 25π) × 8 mm³.
    let occt = comparison
        .records
        .get("occt")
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
        !comparison.candidates().contains_key("occt"),
        "the reference is never a candidate"
    );

    // brepkit ran every operation, and each of its four verdicts was decided on evidence: none
    // is left untested. Whether each passed is the finding this check reports.
    let brepkit = comparison.records.get("brepkit").expect("brepkit ran");
    assert_eq!(brepkit.driver, "brepkit");
    let q = &comparison.qualifications["brepkit"];
    println!("brepkit qualification: {q:?}");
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
    // Its precision verdict agrees with its own volume against both the closed form and OCCT.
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
}
