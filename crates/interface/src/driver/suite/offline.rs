//! Identify the file this process actually executes, before any project,
//! model or personal library is opened. Keep this in the trial report and
//! the driver's transfer record, outside the design being exchanged.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read};

pub(super) fn begin(case: &mut super::case::Case) -> Result<Value, String> {
    let mut installation = record(image()?);
    if case.steps.iter().any(|l| l.text.contains("{fresh}")) {
        // Chosen after reading the executable. A recorded trial can be
        // reproduced by substituting the reported nonce in its recipe.
        let mut id = [0; 8];
        getrandom::fill(&mut id).map_err(|e| e.to_string())?;
        let fresh = format!("{:016x}", u64::from_be_bytes(id));
        fill(case, &fresh)?;
        installation["fresh_id"] = json!(fresh);
    }
    Ok(installation)
}

fn fill(case: &mut super::case::Case, fresh: &str) -> Result<(), String> {
    use super::case::{State, Step};
    let apply = |s: &mut String| *s = s.replace("{fresh}", fresh);
    for line in &mut case.steps {
        if !line.text.contains("{fresh}") {
            continue;
        }
        match &mut line.step {
            Step::Type(s) | Step::Expect(_, State::Value(s)) => apply(s),
            Step::Archive(_, Some((member, pattern))) => {
                apply(member);
                apply(pattern);
            }
            _ => return Err(format!("Unsupported fresh identity on line {}", line.line)),
        }
        apply(&mut line.text);
    }
    Ok(())
}

fn image() -> Result<String, String> {
    lince_worker::seccomp::offline_interface()?;
    // The installation pathname can be replaced while the suite is
    // running. This handle still names the image the kernel started.
    digest(std::path::Path::new("/proc/self/exe"))
}

/// Read outside measured phases. The parent fingerprints both executables
/// before a comparison, including when the program is not an offline case.
pub(super) fn digest(path: &std::path::Path) -> Result<String, String> {
    let mut file = File::open(path)
        .map_err(|e| format!("Cannot identify the installed executable · {e}"))?;
    let m = file.metadata().map_err(|e| e.to_string())?;
    if !m.is_file() || m.len() == 0 {
        return Err("No executable file is available for this trial.".into());
    }
    let mut buffer = vec![0; 128 * 1024];
    let mut hash = Sha256::new();
    let mut left = m.len();
    while left > 0 {
        let n = left.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..n])
            .map_err(|e| format!("Incomplete executable · {e}"))?;
        hash.update(&buffer[..n]);
        left -= n as u64;
    }
    if file.read(&mut buffer[..1]).map_err(|e| e.to_string())? != 0 {
        return Err("The executable changed while it was read.".into());
    }
    Ok(super::super::verification::finish_sha256(hash))
}

const MODE: &str = "local IPC only";

pub(super) fn record(sha256: String) -> Value {
    json!({"sha256":sha256,"network":MODE})
}

pub(super) fn valid(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(super) fn compare<'a>(report: &'a Value, inputs: &[Value]) -> Result<&'a str, String> {
    let hash = report["sha256"]
        .as_str()
        .filter(|s| valid(s))
        .ok_or("Missing installed executable digest")?;
    if report["network"] != MODE {
        return Err("The installation did not record offline mode.".into());
    }
    for input in inputs {
        if input["executable_sha256"].as_str() != Some(hash) {
            return Err(format!(
                "The installed executable ({hash}) differs from the one that supplied {} ({})",
                input["path"], input["executable_sha256"]
            ));
        }
    }
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_project_inputs_must_name_the_running_image() {
        let a = "ab".repeat(32);
        let b = "cd".repeat(32);
        let report = record(a.clone());
        let project = json!({"path":"P.ailuros","executable_sha256":a});
        assert_eq!(compare(&report, std::slice::from_ref(&project)).unwrap(), a);
        assert!(compare(&record(b), &[project]).is_err());
        assert!(compare(&report, &[json!({"path":"P.ailuros"})]).is_err());
        assert!(compare(&json!({"sha256":a}), &[]).is_err());
        assert!(compare(&record("short".into()), &[]).is_err());
    }
}

#[cfg(test)]
mod identity_tests {
    use super::super::case::{Step, parse};
    use super::*;
    #[test]
    fn the_author_has_a_clean_library_and_a_single_new_identity() {
        let mut case = parse(
            "author.case",
            r#"case author
recipient
offline
type "knob-{fresh}"
wait for label "Model" value "knob-{fresh}*"
archive "knob.ailuros" holds "models/knob-{fresh}.json" value "*knob-{fresh}*"
"#,
        )
        .unwrap();
        fill(&mut case, "137b").unwrap();
        assert_eq!(case.steps[0].step, Step::Type("knob-137b".into()));
        assert_eq!(
            case.steps[2].step,
            Step::Archive(
                "knob.ailuros".into(),
                Some(("models/knob-137b.json".into(), "*knob-137b*".into()))
            )
        );
        for head in [
            "offline",
            "recipient\noffline\nprovider scripted",
            "recipient\noffline\nprovider \"foo\"",
        ] {
            assert!(parse("bad.case", &format!("{head}\nkey Tab\n")).is_err());
        }
    }
}
