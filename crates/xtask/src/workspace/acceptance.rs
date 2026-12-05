//! Stage 110's content-addressed mixed-session acceptance gate.
use crate::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileRef {
    path: PathBuf,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Workflow {
    workflow: String,
    owner: String,
    evidence: FileRef,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    workflows: Vec<Workflow>,
    session: FileRef,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Measurement {
    profile: String,
    contracts: Vec<FileRef>,
    fixtures: Vec<FileRef>,
    assertions: Vec<Assertion>,
    cold_ns: u64,
    warm_ns: u64,
    mixed_ns: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assertion {
    name: String,
    owner: String,
    passed: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    profile: String,
    budget: FileRef,
    memory_peak: u64,
    postings: u64,
    occurrences: u64,
    scales: Vec<u32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Budget {
    profile: String,
    memory_limit: u64,
    max_slowdown: BTreeMap<String, f64>,
}
#[derive(Serialize)]
struct Finding {
    workflow: String,
    owner: String,
    message: String,
}

fn file(root: &Path, path: &Path) -> Result<File> {
    let p = root
        .join(path)
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !p.starts_with(root) {
        return Err(format!("Outside evidence root: {}", path.display()));
    }
    File::open(&p).map_err(|e| e.to_string())
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        write!(&mut result, "{byte:02x}").expect("writing to a string");
    }
    result
}
fn digest(root: &Path, r: &FileRef) -> Result<()> {
    let mut input = file(root, &r.path)?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = input.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    if hex(&hash.finalize()) != r.sha256 {
        return Err(format!("Stale SHA-256 for {}", r.path.display()));
    }
    Ok(())
}
fn load<T: serde::de::DeserializeOwned>(root: &Path, r: &FileRef) -> Result<T> {
    // Parse the very bytes whose digest is checked.
    let mut bytes = Vec::new();
    file(root, &r.path)?
        .take(4_194_305)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 4_194_304 {
        return Err("Evidence JSON size limit".into());
    }
    if hex(&Sha256::digest(&bytes)) != r.sha256 {
        return Err(format!("Stale evidence {}", r.path.display()));
    }
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}
pub(super) fn run(root: &Path, manifest: &Path) -> Result<()> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let m: Manifest = serde_json::from_slice(&fs::read(manifest).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let mut results = Vec::<Finding>::new();
    let mut seen = BTreeSet::new();
    let mut fail = |flow: &str, owner: &str, why: String| {
        results.push(Finding {
            workflow: flow.into(),
            owner: owner.into(),
            message: why,
        })
    };
    let session = load::<Session>(&root, &m.session);
    let mut budgets = BTreeMap::new();
    let profile = match session {
        Ok(s) => {
            match load::<Budget>(&root, &s.budget) {
                Ok(budget) => {
                    if budget.profile != s.profile
                        || budget.memory_limit == 0
                        || s.memory_peak == 0
                        || s.memory_peak > budget.memory_limit
                    {
                        fail(
                            "session",
                            "110",
                            "Invalid profile or excessive whole-session peak".into(),
                        );
                    }
                    budgets = budget.max_slowdown;
                }
                Err(e) => fail("session", "005a", e),
            }
            if s.postings < 1_000_000
                || s.occurrences < 100_000
                || ![10, 100].iter().all(|n| s.scales.contains(n))
            {
                fail(
                    "session",
                    "110",
                    "Missing required stress counts or showcase scales".into(),
                );
            }
            Some(s.profile)
        }
        Err(e) => {
            fail("session", "110", e);
            None
        }
    };
    let required: BTreeSet<_> = (1..=10).map(|n| format!("15.W{n:02}")).collect();
    for w in m.workflows {
        if !required.contains(&w.workflow) || !seen.insert(w.workflow.clone()) {
            fail(
                &w.workflow,
                &w.owner,
                "Duplicate or unknown workflow".into(),
            );
            continue;
        }
        let evidence: Measurement = match load(&root, &w.evidence) {
            Ok(e) => e,
            Err(e) => {
                fail(&w.workflow, &w.owner, e);
                continue;
            }
        };
        if evidence.contracts.is_empty() || evidence.fixtures.is_empty() {
            fail(
                &w.workflow,
                &w.owner,
                "Missing contract or fixture provenance".into(),
            );
        }
        for r in evidence.contracts.iter().chain(&evidence.fixtures) {
            if let Err(e) = digest(&root, r) {
                fail(&w.workflow, &w.owner, e);
            }
        }
        if evidence.profile.is_empty() || Some(&evidence.profile) != profile.as_ref() {
            fail(
                &w.workflow,
                &w.owner,
                "Profile differs from mixed session".into(),
            );
        }
        let max_slowdown = budgets.get(&w.workflow).copied().unwrap_or(0.);
        if evidence.warm_ns == 0
            || evidence.cold_ns == 0
            || evidence.mixed_ns == 0
            || !max_slowdown.is_finite()
            || max_slowdown <= 0.
            || evidence.mixed_ns as f64 / evidence.warm_ns as f64 > max_slowdown
        {
            fail(
                &w.workflow,
                &w.owner,
                "Missing measurements or mixed slowdown over budget".into(),
            );
        }
        if evidence.assertions.is_empty() {
            fail(&w.workflow, &w.owner, "No workflow assertions".into());
        }
        for a in evidence.assertions {
            if !a.passed {
                fail(&w.workflow, &a.owner, a.name);
            }
        }
    }
    for id in required.difference(&seen) {
        fail(id, "110", "Missing workflow evidence".into());
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&results).map_err(|e| e.to_string())?
    );
    if !results.is_empty() {
        return Err(format!("{} open acceptance findings", results.len()));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modified_fixture_is_stale() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut seal = FileRef {
            path: "Cargo.toml".into(),
            sha256: hex(&Sha256::digest(include_bytes!("../../Cargo.toml"))),
        };
        digest(root, &seal).unwrap();
        seal.sha256 = hex(&Sha256::digest(b"previous contents"));
        assert!(digest(root, &seal).unwrap_err().contains("Stale"));
    }
}
