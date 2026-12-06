//! Files imported by the inspector pass through the same bounded importer as pasted evidence.
use lince_laboratory::material_import::METHOD;
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Limits, Outcome, Request,
    Requirement, SealedBlob,
};
pub fn import(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    run_method(METHOD, bytes)
}
pub(crate) fn run_method(method: &str, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if bytes.len() > 1024 * 1024 {
        return Err("method input exceeds 1 MiB".into());
    }
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(scratch.path()).map_err(|e| e.to_string())?;
    let limits = Limits::IMPORTER;
    let lease = Budget::new(limits.memory, limits.cores)
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
    let request = Request {
        name: method.into(),
        job: Job::Method {
            name: method.into(),
            input: 0,
            parameters: vec![],
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("method-input", &bytes).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: vec![],
        requirement: Requirement::Confined,
    };
    let report = launcher.run(
        request,
        lease,
        &Cancel::new().map_err(|e| e.to_string())?,
        &mut Discard,
    );
    match report.outcome {
        Outcome::Completed(JobResult::Method { answer, .. }) => Ok(answer),
        e => Err(e.words()),
    }
}
