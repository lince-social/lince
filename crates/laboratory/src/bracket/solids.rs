//! The one worker method a part's solids are evaluated under (Ailuros 04, "Build solids by
//! extrusion, revolution, Boolean operations, drilling, rounding, shelling and patterns…").
//!
//! A part's feature history lowers itself into a kernel-neutral [`Program`]
//! (`lince_world::cad::history::Built::program`). [`evaluate`] sends it, sealed, to the released
//! kernel's worker program beside the application ([`kernels::RELEASED_DRIVER`],
//! [`kernels::worker_path`]) under [`METHOD`], confined and bounded exactly as every kernel trial
//! runs ([`kernels`]' `dispatch` with `Limits::CAD_KERNEL`), and checks the [`Evaluation`] it
//! answers against the program before anyone reads it.
//!
//! The worker side is [`solids_method`]: it reads and checks the program, hands it to a
//! [`SolidKernel`] and checks its answer the same way. Changing the kernel is implementing that
//! trait in another worker and naming it in [`kernels::RELEASED_DRIVER`]; the part, the program
//! and the answer stay as they are.
use std::path::Path;

use lince_worker::{Cancel, Launcher};
use lince_world::cad::solid::{Evaluation, Program};

use super::kernels;

pub use lince_world::cad::solid::METHOD;

/// The largest program a worker accepts, bytes.
pub const MAX_PROGRAM_BYTES: usize = 16 * 1024 * 1024;

/// Evaluates `program` with the released kernel installed beside the running application.
pub fn evaluate(program: &Program, cancel: &Cancel) -> Result<Evaluation, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.parent().ok_or("application directory unavailable")?;
    evaluate_in(root, program, cancel)
}

/// [`evaluate`] with the released kernel's worker looked for in `workers`: what a check of a
/// released worker runs.
pub fn evaluate_in(
    workers: &Path,
    program: &Program,
    cancel: &Cancel,
) -> Result<Evaluation, String> {
    program.check()?;
    if program.steps.is_empty() {
        return Err("the part has no solid to evaluate".into());
    }
    let input = program.to_json();
    if input.len() > MAX_PROGRAM_BYTES {
        return Err(format!(
            "the part's solid program is {} bytes, above the {MAX_PROGRAM_BYTES} a worker reads",
            input.len()
        ));
    }
    let path = kernels::worker_path(workers, kernels::RELEASED_DRIVER);
    if !path.is_file() {
        return Err(format!(
            "the solid evaluator {} is not installed beside Lince",
            path.display()
        ));
    }
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::new(&path, vec![lince_worker::CHILD_COMMAND.into()], scratch.path());
    let answer = kernels::dispatch(&launcher, METHOD, &input, &[], cancel)?;
    Evaluation::from_json(&answer, program)
}

/// A kernel that evaluates a [`Program`] inside a worker.
pub trait SolidKernel {
    /// The kernel's name and version, as the answer states them.
    fn identity(&self) -> (String, String);
    /// Runs every step in order and measures every body the program leaves and every section of
    /// it. A step the kernel cannot do is refused by its number and kind, never skipped.
    fn run(&mut self, program: &Program) -> Result<Evaluation, String>;
}

/// The worker side of [`METHOD`]: `input` is the program's JSON and `parameters` must be empty.
/// The program is checked before the kernel sees it and the answer after, so a worker never
/// answers for another program, a body it did not measure or a section it left out.
pub fn solids_method(
    kernel: &mut dyn SolidKernel,
    input: &[u8],
    parameters: &[u8],
) -> Result<Vec<u8>, String> {
    if !parameters.is_empty() || input.len() > MAX_PROGRAM_BYTES {
        return Err("a solid program comes alone, within its size bound".into());
    }
    let program = Program::from_json(input)?;
    let evaluation = kernel.run(&program)?;
    let (name, version) = kernel.identity();
    if evaluation.kernel != name || evaluation.version != version {
        return Err("the kernel's answer names another kernel".into());
    }
    evaluation.check(&program)?;
    Ok(evaluation.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::cad::solid::{
        BodyMeasure, Frame, Region, SCHEMA, SectionMeasure, SectionPlane, Step,
    };

    /// A stand-in that measures a prism by its closed form, to test the method's own checks.
    struct Prism {
        drop_section: bool,
    }

    impl SolidKernel for Prism {
        fn identity(&self) -> (String, String) {
            ("prism".into(), "1".into())
        }
        fn run(&mut self, program: &Program) -> Result<Evaluation, String> {
            let Some(Step::Extrude {
                region, height_mm, ..
            }) = program.steps.first()
            else {
                return Err("step 1: only an extrusion".into());
            };
            let mut sections = Vec::new();
            if !self.drop_section {
                sections.push(SectionMeasure {
                    section: "9".into(),
                    body: "2".into(),
                    area_mm2: region.area(),
                });
            }
            Ok(Evaluation {
                schema: SCHEMA.into(),
                kernel: "prism".into(),
                version: "1".into(),
                bodies: vec![BodyMeasure {
                    body: "2".into(),
                    volume_mm3: region.area() * height_mm,
                    volume_error_mm3: 0.,
                    area_mm2: 1.,
                    centroid_mm: [0.; 3],
                    extent_mm: [[0.; 2]; 3],
                }],
                sections,
                faces: Vec::new(),
            })
        }
    }

    /// The method answers only for the program it was given: a section left out, a stray
    /// parameter or a malformed program is refused.
    #[test]
    fn the_solid_method_checks_the_program_and_the_answer() {
        let program = Program {
            steps: vec![Step::Extrude {
                body: "2".into(),
                frame: Frame::BASE,
                region: Region::rectangle(80., 40.),
                height_mm: 8.,
                top_scale: 1.,
            }],
            sections: vec![SectionPlane {
                section: "9".into(),
                origin: [0., 0., 4.],
                normal: [0., 0., 1.],
            }],
            ..Program::default()
        };
        let input = program.to_json();
        let answer = solids_method(&mut Prism { drop_section: false }, &input, &[])
            .expect("a prism is measured");
        let e = Evaluation::from_json(&answer, &program).expect("a checked answer");
        // 80 × 40 × 8 mm by hand.
        assert_eq!(e.body("2").map(|b| b.volume_mm3), Some(25_600.));
        assert_eq!(e.section("9", "2"), Some(3_200.));
        assert!(solids_method(&mut Prism { drop_section: true }, &input, &[]).is_err());
        assert!(solids_method(&mut Prism { drop_section: false }, &input, b"x").is_err());
        let mut bad = program.clone();
        bad.steps.push(Step::Hole {
            body: "7".into(),
            origin: [0.; 3],
            direction: [0., 0., -1.],
            diameter_mm: 10.,
            depth_mm: None,
        });
        assert!(
            solids_method(&mut Prism { drop_section: false }, &bad.to_json(), &[])
                .unwrap_err()
                .contains("body 7 does not exist")
        );
    }

    /// With no worker installed the evaluation is refused by name, never answered.
    #[test]
    fn an_absent_evaluator_is_named() {
        let empty = tempfile::tempdir().expect("a folder");
        let cancel = Cancel::new().expect("a cancel handle");
        let program = Program {
            steps: vec![Step::Extrude {
                body: "2".into(),
                frame: Frame::BASE,
                region: Region::rectangle(10., 10.),
                height_mm: 1.,
                top_scale: 1.,
            }],
            ..Program::default()
        };
        let why = evaluate_in(empty.path(), &program, &cancel).unwrap_err();
        assert!(why.contains("lince-cad-brepkit"), "{why}");
        assert!(why.contains("not installed"), "{why}");
        assert!(evaluate_in(empty.path(), &Program::default(), &cancel).is_err());
    }
}
