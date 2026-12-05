//! Import the licensed 113 model into a revision-pinned external worker and compare DC outputs.
use lince_laboratory::opamp::{METHOD, SOURCE};
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Limits, Outcome, Request,
    Requirement, SealedBlob,
};
pub fn run(swapped: bool) -> Result<(String, String), String> {
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(scratch.path()).map_err(|e| e.to_string())?;
    let limits = Limits::IMPORTER;
    let lease = Budget::new(limits.memory, limits.cores)
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
    let request = Request {
        name: "opa2-dc-reference".into(),
        job: Job::Method {
            name: METHOD.into(),
            input: 0,
            parameters: serde_json::to_vec(&swapped).map_err(|e| e.to_string())?,
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("opa2-rev2", SOURCE).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: Vec::new(),
        requirement: Requirement::Confined,
    };
    let report = launcher.run(
        request,
        lease,
        &Cancel::new().map_err(|e| e.to_string())?,
        &mut Discard,
    );
    let Outcome::Completed(JobResult::Method { answer, .. }) = &report.outcome else {
        return Err(report.outcome.words());
    };
    let values: [f64; 2] = serde_json::from_slice(answer).map_err(|e| e.to_string())?;
    let ok = (values[0] - 2.).abs() < 1e-9 && (values[1] + 1.).abs() < 1e-9;
    Ok((
        if ok {
            "Electrical reference matches"
        } else {
            "Terminal discrepancy"
        }
        .into(),
        format!(
            "OPA2-DIP8 rev 2 · {METHOD} · pin 1 {:.6} V (expected 2 V) · pin 7 {:.6} V (expected −1 V) · unloaded DC, gain 100000",
            values[0], values[1]
        ),
    ))
}
