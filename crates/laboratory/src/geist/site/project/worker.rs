//! Scenario workers receive a sealed snapshot. Publication and live editor
//! access remain in the owner process after reply verification.
use super::{INPUT_LIMIT, OUTPUT_LIMIT, Reply, Request, execute, fingerprint};
use crate::geist::{digest, encode, worker::admission};
use lince_worker::{
    Cancel, ContentDir, Input, Job, JobResult, Launcher, Outcome, Requirement, SealedBlob,
};
use std::io::Read;

const NAME: &str = "laboratory.geist.project/1";
pub const METHOD: lince_worker::Method = lince_worker::Method {
    name: NAME,
    run: evaluate,
};

fn evaluate(bytes: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() as u64 > INPUT_LIMIT || parameters != digest(bytes) {
        return Err("invalid scenario envelope".into());
    }
    let request: Request = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let reply = execute(request, || false)?;
    if reply.source.as_slice() != parameters {
        return Err("noncanonical scenario envelope".into());
    }
    encode(&reply)
}

pub fn run(launcher: &Launcher, request: &Request, cancel: &Cancel) -> Result<Reply, String> {
    if cancel.is_cancelled() {
        return Err("project cancelled".into());
    }
    let limits = admission::LAB;
    let mut block = admission::Block::acquire(launcher, cancel)?;
    let (source, _) = fingerprint(request, INPUT_LIMIT)?;
    let input = SealedBlob::from_bytes("scenario", &encode(request)?).map_err(|e| e.to_string())?;
    let job = lince_worker::Request {
        name: "geist-project".into(),
        job: Job::StoredMethod {
            name: NAME.into(),
            input: 0,
            parameters: source.to_vec(),
        },
        inputs: vec![Input::Sealed(input)],
        limits,
        readable: Vec::new(),
        requirement: Requirement::LabelTrusted,
    };
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut store = ContentDir::new(temp.path()).map_err(|e| e.to_string())?;
    let (result, _) = block.run(job, cancel, &mut store);
    if cancel.is_cancelled() {
        return Err("project cancelled".into());
    }
    let answer = match result.outcome {
        Outcome::Completed(JobResult::Method { name, answer, .. }) if name == NAME => answer,
        Outcome::Completed(JobResult::Failed(reason)) => return Err(reason),
        other => return Err(other.words()),
    };
    let [file] = result.adopted.as_slice() else {
        return Err("expected one verified project".into());
    };
    if file.name != "answer" || file.len > OUTPUT_LIMIT || answer.as_slice() != file.hash.as_bytes()
    {
        return Err("invalid scenario artifact".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&file.kept)
        .map_err(|e| e.to_string())?
        .take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != file.len || digest(&bytes).as_slice() != answer.as_slice() {
        return Err("scenario artifact changed".into());
    }
    let reply: Reply = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if reply.source != source
        || cancel.is_cancelled()
        || reply.receipts.len() != request.steps.len()
    {
        return Err("retired or incomplete project".into());
    }
    reply.world.validate()?;
    Ok(reply)
}
