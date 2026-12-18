//! Ailuros 04 "Evaluate the brepkit adapter against analytical shapes and the optional OCCT
//! reference. Qualify topology, precision, STEP readback and redistribution before selecting a
//! kernel for release", with the workers CI builds.
//!
//! Prerequisite: the `lince-cad-brepkit` and `lince-cad-occt` programs, built from their own
//! manifests under `cad-workers/` (as the CI job "CAD comparison worker" builds them), in one
//! directory named by `LINCE_CAD_WORKERS`; the OCCT one needs the OCCT data-exchange libraries it
//! was built against. The `cad-workers` job of `.github/workflows/ailuros.yml` does all of this
//! and runs this test.
//!
//! Two analytical shapes are compared. The carrier plate's STEP is read back as the carrier plate
//! itself, so every verdict is decided against its closed form. The same STEP under a wider plate
//! is a second analytical shape: each adapter builds and bores that wider plate natively, so its
//! precision is decided against the wider closed form, while its STEP readback must fail, because
//! the solid read back is the carrier plate, not the wider one.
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

use lince_laboratory::bracket::Sketch;
use lince_laboratory::bracket::history::BRACKET;
use lince_laboratory::bracket::kernels::{
    BRACKET_SHAPE, Shape, Verdict, analytic_of, analytic_plate, compare_shapes_in,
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
        ],
        &cancel,
    )
    .expect("the comparison runs");
    for line in &comparison.lines {
        println!("{line}");
    }
    let plate = analytic_plate(BRACKET.width, BRACKET.depth, BRACKET.height, BRACKET.bore);
    let wider = analytic_of(wide).expect("the wide plate's closed form");

    // The reference reaches the closed form on its own: (3200 − 25π) × 8 mm³.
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

    // brepkit ran every operation, and each of its four verdicts was decided on evidence: none
    // is left untested. Whether each passed is the finding this check reports.
    let brepkit = comparison
        .records
        .get("bracket/brepkit")
        .expect("brepkit ran");
    assert_eq!(brepkit.driver, "brepkit");
    let q = &comparison.qualifications["bracket/brepkit"];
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

    // The wider plate: brepkit's precision is decided against the wider closed form, and its
    // readback fails, because the solid it read back is the carrier plate.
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
