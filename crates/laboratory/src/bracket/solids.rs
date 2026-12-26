use std::path::Path;

use lince_worker::{Cancel, Launcher};
use lince_world::cad::exchange::{
    self as exchange, ExportAnswer, ExportRequest, ImportReport, ImportRequest, Imported, MAX_STEP_BYTES, hex,
};
use lince_world::cad::solid::{Evaluation, Program};
use sha2::{Digest, Sha256};

use super::kernels;

pub use lince_world::cad::exchange::{EXPORT_METHOD, IMPORT_METHOD};
pub use lince_world::cad::solid::METHOD;

pub const MAX_PROGRAM_BYTES: usize = 16 * 1024 * 1024;

pub fn evaluate(program: &Program, cancel: &Cancel) -> Result<Evaluation, String> {
    evaluate_with(&executable()?, program, cancel)
}

pub fn evaluate_with(
    executable: &Path,
    program: &Program,
    cancel: &Cancel,
) -> Result<Evaluation, String> {
    program.check()?;
    program.attached()?;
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
    let answer = run_released(executable, METHOD, &input, &[], cancel)?;
    Evaluation::from_json(&answer, program)
}

fn run_released(
    executable: &Path,
    method: &str,
    input: &[u8],
    parameters: &[u8],
    cancel: &Cancel,
) -> Result<Vec<u8>, String> {
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::new(executable, vec![lince_worker::CHILD_COMMAND.into()], scratch.path());
    kernels::dispatch(&launcher, method, input, parameters, cancel)
}

fn executable() -> Result<std::path::PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

pub fn import(file: &str, bytes: &[u8], cancel: &Cancel) -> Result<ImportReport, String> {
    import_with(&executable()?, file, bytes, cancel)
}

pub fn import_with(
    executable: &Path,
    file: &str,
    bytes: &[u8],
    cancel: &Cancel,
) -> Result<ImportReport, String> {
    if bytes.len() > MAX_STEP_BYTES {
        return Err(format!(
            "{file} is {} bytes, above the {MAX_STEP_BYTES} an import reads",
            bytes.len()
        ));
    }
    let request = ImportRequest::new(file, &hex(&Sha256::digest(bytes)))?;
    let answer = run_released(executable, IMPORT_METHOD, bytes, &request.to_json(), cancel)?;
    let report: ImportReport = serde_json::from_slice(&answer)
        .map_err(|e| format!("unreadable import report: {e}"))?;
    report.check(&request)?;
    Ok(report)
}

pub fn export(request: &ExportRequest, cancel: &Cancel) -> Result<ExportAnswer, String> {
    export_with(&executable()?, request, cancel)
}

pub fn export_with(
    executable: &Path,
    request: &ExportRequest,
    cancel: &Cancel,
) -> Result<ExportAnswer, String> {
    request.check()?;
    let input = request.to_json();
    if input.len() > MAX_PROGRAM_BYTES {
        return Err(format!(
            "the part's export request is {} bytes, above the {MAX_PROGRAM_BYTES} a worker reads",
            input.len()
        ));
    }
    let answer = run_released(executable, EXPORT_METHOD, &input, &[], cancel)?;
    ExportAnswer::from_json(&answer, request)
}

#[derive(Debug)]
pub enum ImportFailure {
    Missing(String),
    Unsupported(String),
}

impl std::fmt::Display for ImportFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(message) | Self::Unsupported(message) => f.write_str(message),
        }
    }
}

pub trait ExchangeKernel {
    fn identity(&self) -> (String, String);
    fn import(&mut self, request: &ImportRequest, text: &str) -> Result<Imported, ImportFailure>;
    fn export(&mut self, request: &ExportRequest) -> Result<ExportAnswer, String>;
}

pub fn import_method(
    kernel: &mut dyn ExchangeKernel,
    input: &[u8],
    parameters: &[u8],
) -> Result<Vec<u8>, String> {
    if input.len() > MAX_STEP_BYTES {
        return Err("a STEP file comes within its size bound".into());
    }
    let request: ImportRequest = serde_json::from_slice(parameters)
        .map_err(|e| format!("unreadable import request: {e}"))?;
    request.check()?;
    if hex(&Sha256::digest(input)) != request.sha256 {
        return Err(format!("the bytes sent are not the version of {} named", request.file));
    }
    let text = std::str::from_utf8(input)
        .map_err(|_| format!("{} is not a STEP text file", request.file))?;
    if !text.trim_start().starts_with("ISO-10303-21;") {
        return Err(format!(
            "{} is not a STEP exchange file (ISO 10303-21)",
            request.file
        ));
    }
    let (name, version) = kernel.identity();
    let mut report = ImportReport {
        schema: exchange::SCHEMA.into(),
        kernel: name,
        version,
        file_schema: String::new(),
        solids: 0,
        unsupported: Vec::new(),
        missing: Vec::new(),
        ignored: Vec::new(),
        imported: None,
    };
    match exchange::survey(text) {
        Err(e) => {
            report.file_schema = exchange::file_schema(text);
            report.missing.push(format!("readable STEP instances: {e}"));
        }
        Ok(survey) => {
            report.solids = survey.solids;
            report.unsupported = survey.unsupported_list();
            report.missing = survey.missing_list();
            report.ignored = survey.ignored_list();
            report.file_schema = survey.file_schema;
            if report.solids > 1 {
                report.unsupported.push(format!(
                    "{} solids in one file: an import reads one solid, so export each alone",
                    report.solids
                ));
            }
        }
    }
    if report.unsupported.is_empty() && report.missing.is_empty() {
        match kernel.import(&request, text) {
            Ok(imported) if imported.kernel != report.kernel || imported.version != report.version => {
                return Err("the imported geometry names another kernel".into());
            }
            Ok(imported) => report.imported = Some(imported),
            Err(ImportFailure::Unsupported(reason)) => report.unsupported.push(reason),
            Err(ImportFailure::Missing(reason)) => report.missing.push(reason),
        }
    }
    report.check(&request)?;
    Ok(report.to_json())
}

pub fn export_method(
    kernel: &mut dyn ExchangeKernel,
    input: &[u8],
    parameters: &[u8],
) -> Result<Vec<u8>, String> {
    if !parameters.is_empty() || input.len() > MAX_PROGRAM_BYTES {
        return Err("an export request comes alone, within its size bound".into());
    }
    let request = ExportRequest::from_json(input)?;
    let answer = kernel.export(&request)?;
    let (name, version) = kernel.identity();
    if answer.kernel != name || answer.version != version {
        return Err("the kernel's export names another kernel".into());
    }
    answer.check(&request)?;
    let bytes = answer.to_json();
    if bytes.len() > lince_worker::child::MAX_ANSWER {
        return Err(format!(
            "the export is {} bytes, more than one answer carries: choose a coarser tessellation \
             tolerance, or export the STEP and the 3MF build apart",
            bytes.len()
        ));
    }
    Ok(bytes)
}

pub trait SolidKernel {
    fn identity(&self) -> (String, String);
    fn run(&mut self, program: &Program) -> Result<Evaluation, String>;
}

pub fn solids_method(
    kernel: &mut dyn SolidKernel,
    input: &[u8],
    parameters: &[u8],
) -> Result<Vec<u8>, String> {
    if !parameters.is_empty() || input.len() > MAX_PROGRAM_BYTES {
        return Err("a solid program comes alone, within its size bound".into());
    }
    let program = Program::from_json(input)?;
    program.attached()?;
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

    #[test]
    fn cancellation_prevents_launching_the_evaluator() {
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
        cancel.cancel();
        assert_eq!(evaluate(&program, &cancel).unwrap_err(), "CAD run cancelled");
        assert!(evaluate(&Program::default(), &cancel).is_err());
    }
}
