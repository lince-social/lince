//! A native registered Laboratory method can participate without a new
//! Subject variant. The worker retains its own codec and input validation.
use super::worker::admission::{Block, LAB};
use lince_worker::{
    Cancel, ContentDir, Input, Job, JobResult, Launcher, Outcome, Request, Requirement, SealedBlob,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Deserialize)]
#[serde(untagged)]
enum Data {
    Text(String),
    Bytes(Vec<u8>),
}

impl Data {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Text(s) => s.as_bytes(),
            Self::Bytes(b) => b,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Study {
    method: String,
    input: Data,
    parameters: Data,
    #[serde(default)]
    trust_local: bool,
}

impl Study {
    pub fn validate(&self, local: bool) -> Result<(), String> {
        if !crate::METHODS.iter().any(|m| m.name == self.method) {
            return Err("Choose a method from the Laboratory registry".into());
        }
        if self.input.bytes().len() > 32 << 20 || self.parameters.bytes().len() > 1 << 20 {
            return Err("Bound the native input to 32 MiB and parameters to 1 MiB".into());
        }
        if self.trust_local && !local {
            return Err("Only a local operator may accept reduced worker enforcement".into());
        }
        Ok(())
    }

    pub fn run(
        self,
        launcher: &Launcher,
        cancel: &Cancel,
        directory: &Path,
        local: bool,
    ) -> Result<Value, String> {
        self.validate(local)?;
        let mut block = Block::acquire(launcher, cancel)?;
        let source = blake3::hash(self.input.bytes()).to_hex().to_string();
        let parameters = blake3::hash(self.parameters.bytes()).to_hex().to_string();
        let input =
            SealedBlob::from_bytes("study", self.input.bytes()).map_err(|e| e.to_string())?;
        let mut store = ContentDir::new(directory).map_err(|e| e.to_string())?;
        let request = Request {
            name: "geist-study".into(),
            job: Job::StoredMethod {
                name: self.method.clone(),
                input: 0,
                parameters: self.parameters.bytes().to_vec(),
            },
            inputs: vec![Input::Sealed(input)],
            limits: LAB,
            readable: vec![],
            requirement: if self.trust_local {
                Requirement::LabelTrusted
            } else {
                Requirement::Confined
            },
        };
        let (report, usage) = block.run(request, cancel, &mut store);
        if cancel.is_cancelled() {
            return Err("Study cancelled".into());
        }
        let enforcement = report.enforcement.as_ref().map(|e| e.trust().words());
        let bytes = match report.outcome {
            Outcome::Completed(JobResult::Method { name, answer, .. }) if name == self.method => {
                answer
            }
            Outcome::Completed(JobResult::Failed(reason)) => return Err(reason),
            other => return Err(other.words()),
        };
        let [file] = report.adopted.as_slice() else {
            return Err("Missing study result".into());
        };
        if file.name != "answer" || bytes.as_slice() != file.hash.as_bytes() {
            return Err("Malformed study receipt".into());
        }
        Ok(
            json!({"method":self.method,"input":source,"parameters":parameters,
            "output":file.hash.to_hex().to_string(),"bytes":file.len,"usage":usage,"enforcement":enforcement}),
        )
    }
}

/// Return bytes exactly as emitted by the owning study. The digest, never a
/// caller-supplied path, selects the file inside the principal's content store.
pub fn page(directory: &Path, output: &str, offset: u64, limit: usize) -> Result<Value, String> {
    let id = blake3::Hash::from_hex(output).map_err(|e| e.to_string())?;
    let root = ContentDir::new(directory).map_err(|e| e.to_string())?;
    let mut file = std::fs::File::open(root.path_of(&id)).map_err(|e| e.to_string())?;
    let length = file.metadata().map_err(|e| e.to_string())?.len();
    if offset > length || !(1..=262144).contains(&limit) {
        return Err("Choose a page within the stored answer".into());
    }
    let mut bytes = vec![0; (length - offset).min(limit as u64) as usize];
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    let next = offset + bytes.len() as u64;
    if offset == 0 && next == length && blake3::hash(&bytes) != id {
        return Err("Changed study answer".into());
    }
    Ok(
        json!({"output":output,"offset":offset,"next":next,"length":length,"bytes":bytes,
        "text":std::str::from_utf8(&bytes).ok(),"done":next==length}),
    )
}
