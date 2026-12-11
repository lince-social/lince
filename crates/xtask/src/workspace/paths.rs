//! `cargo xtask workspace paths [plan-file-or-directory]`: every code path the plan's Records name
//! must exist in the tree (stage 005a, D01.5).
//!
//! A code path is a code span such as `` `crates/stage/src/gpu/device.rs` `` whose first component
//! is a directory at the repository's root; what follows `::`, `#`, a glob or a placeholder is not
//! part of it, nor a `:LINE` suffix. A Markdown link to a file outside the plan is checked too.
//!
//! The architecture Record's name table lists the old names on purpose: the paths of its first
//! column are retired, and that Record may name them anywhere. Elsewhere a retired name fails like
//! any other missing path.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::Result;

/// The plan the command checks when none is given: one file since the plan's directory was
/// folded into it.
pub(super) const PLAN: &str = "institute/trails/Workspace.lingua";
/// The Record that holds the name table.
const ARCHITECTURE: &str = "Workspace-Architecture.lingua";
/// The name table's heading.
const NAME_TABLE: &str = "## Names in older text";

/// A path a Record names that the tree does not have.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Missing {
    pub record: PathBuf,
    pub line: usize,
    pub path: String,
}

/// What a check found.
#[derive(Debug, Default)]
pub(super) struct Report {
    pub records: usize,
    pub named: usize,
    pub missing: Vec<Missing>,
}

/// Checks every `.lingua` Record under `plan`, a file or a directory, against the tree at `root`.
pub(super) fn check(root: &Path, plan: &Path) -> Result<Report> {
    let tops = top_directories(root)?;
    let mut records = Vec::new();
    collect(plan, &mut records)?;
    records.sort();
    let retired = match records.iter().find(|r| r.ends_with(ARCHITECTURE)) {
        Some(architecture) => retired_names(&read(architecture)?, &tops),
        None => BTreeSet::new(),
    };
    let mut report = Report::default();
    for record in &records {
        let text = read(record)?;
        let is_architecture = record.ends_with(ARCHITECTURE);
        let mut in_table = false;
        report.records += 1;
        for (index, line) in text.lines().enumerate() {
            if line.starts_with("## ") {
                in_table = is_architecture && line.trim_end() == NAME_TABLE;
            }
            if in_table {
                continue;
            }
            for path in code_paths(line, &tops) {
                report.named += 1;
                let exempt = is_architecture && retired.iter().any(|old| retired_name(&path, old));
                if !exempt && !root.join(&path).exists() {
                    report.missing.push(Missing {
                        record: record.strip_prefix(root).unwrap_or(record).to_path_buf(),
                        line: index + 1,
                        path,
                    });
                }
            }
            for target in link_targets(line) {
                let Some(path) = outside_link(root, plan, record, target) else {
                    continue;
                };
                report.named += 1;
                if !path.exists() {
                    report.missing.push(Missing {
                        record: record.strip_prefix(root).unwrap_or(record).to_path_buf(),
                        line: index + 1,
                        path: target.to_owned(),
                    });
                }
            }
        }
    }
    Ok(report)
}

/// Prints the report; an error when a path is missing.
pub(super) fn run(root: &Path, plan: &Path) -> Result<()> {
    let report = check(root, plan)?;
    for m in &report.missing {
        println!(
            "{}:{}: no such path: {}",
            m.record.display(),
            m.line,
            m.path
        );
    }
    println!(
        "checked {} Records: {} code paths named, {} missing",
        report.records,
        report.named,
        report.missing.len()
    );
    if report.missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} code paths named by the plan do not exist",
            report.missing.len()
        ))
    }
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    if dir.is_file() {
        out.push(dir.to_path_buf());
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "lingua") {
            out.push(path);
        }
    }
    Ok(())
}

/// The directories at the repository's root that a code path may start with.
fn top_directories(root: &Path) -> Result<BTreeSet<String>> {
    let entries = fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let mut tops = BTreeSet::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() && name != ".git" && name != "target" {
            tops.insert(name);
        }
    }
    Ok(tops)
}

/// The code paths in one line, in order.
fn code_paths(line: &str, tops: &BTreeSet<String>) -> Vec<String> {
    line.split('`')
        .skip(1)
        .step_by(2)
        .filter_map(|span| code_path(span, tops))
        .collect()
}

/// A code span's path, when it names one.
fn code_path(span: &str, tops: &BTreeSet<String>) -> Option<String> {
    if span.contains(char::is_whitespace) || !span.contains('/') {
        return None;
    }
    let first = span.split('/').next()?;
    if !tops.contains(first) {
        return None;
    }
    let end = ["::", "#", "*", "<", "{"]
        .iter()
        .filter_map(|cut| span.find(cut))
        .min()
        .unwrap_or(span.len());
    let mut path = span[..end].trim_end_matches('/');
    if let Some((head, tail)) = path.rsplit_once(':')
        && !tail.is_empty()
        && tail.bytes().all(|b| b.is_ascii_digit())
    {
        path = head;
    }
    (!path.is_empty()).then(|| path.to_owned())
}

/// Whether `path` is the retired name `old`, inside it, or a folder that holds it (the governing
/// sentence names `crates/park` for the table's `crates/park/src/presentation/`).
fn retired_name(path: &str, old: &str) -> bool {
    path.starts_with(old) || old.starts_with(&format!("{path}/"))
}

/// The first-column paths of the name table: the retired names.
fn retired_names(architecture: &str, tops: &BTreeSet<String>) -> BTreeSet<String> {
    let mut in_table = false;
    let mut out = BTreeSet::new();
    for line in architecture.lines() {
        if line.starts_with("## ") {
            in_table = line.trim_end() == NAME_TABLE;
            continue;
        }
        if !in_table || !line.starts_with('|') {
            continue;
        }
        let first_column = line.split('|').nth(1).unwrap_or("");
        for span in first_column.split('`').skip(1).step_by(2) {
            // "crates/workspace_model (proposed)": the words after the path are not part of it.
            let span = span.split_whitespace().next().unwrap_or("");
            if let Some(path) = code_path(span, tops) {
                out.insert(path);
            }
        }
    }
    out
}

/// The targets of the Markdown links in one line.
fn link_targets(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find("](") {
        rest = &rest[at + 2..];
        let Some(end) = rest.find(')') else { break };
        out.push(&rest[..end]);
        rest = &rest[end..];
    }
    out
}

/// A relative link to a file outside the plan (not another Record): where it points. Records,
/// anchors in this Record and web links are the Lingua checker's.
fn outside_link(root: &Path, plan: &Path, record: &Path, target: &str) -> Option<PathBuf> {
    if target.contains("://") || target.starts_with('#') || target.starts_with("mailto:") {
        return None;
    }
    let file = target.split('#').next()?;
    if file.is_empty() || file.ends_with(".lingua") {
        return None;
    }
    let joined = record.parent()?.join(file);
    let mut path = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                path.pop();
            }
            Component::CurDir => {}
            other => path.push(other),
        }
    }
    (path.starts_with(root) && !path.starts_with(plan)).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tops() -> BTreeSet<String> {
        ["crates", "institute"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    #[test]
    fn a_code_span_names_a_path_up_to_an_item_a_glob_or_a_line() {
        let t = tops();
        assert_eq!(
            code_paths(
                "see `crates/stage/src/gpu/device.rs:232` and `crates/world/src/splat/`",
                &t
            ),
            ["crates/stage/src/gpu/device.rs", "crates/world/src/splat"]
        );
        assert_eq!(
            code_paths(
                "`crates/wire/src/dynamics.rs::Force`, `crates/*/Cargo.toml`",
                &t
            ),
            ["crates/wire/src/dynamics.rs", "crates"]
        );
        assert!(
            code_paths(
                "`terrain.rs`, `…/native/`, `cargo xtask workspace`, `a/b`",
                &t
            )
            .is_empty()
        );
    }

    #[test]
    fn the_name_table_gives_the_retired_names() {
        let text = "## Names in older text\n\n| Older | Now |\n| --- | --- |\n\
                    | `crates/park/src/presentation/`, `nested/` | `crates/compositor` |\n\
                    | `crates/workspace_model (proposed)` | Not created |\n\
                    ## Next\n| `crates/other` | x |\n";
        let names = retired_names(text, &tops());
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            ["crates/park/src/presentation", "crates/workspace_model"]
        );
    }

    #[test]
    fn links_to_records_and_the_web_are_not_checked_here() {
        let root = Path::new("/repo");
        let plan = Path::new("/repo/institute/trails/workspace");
        let record = Path::new("/repo/institute/trails/workspace/contracts/A.lingua");
        assert_eq!(
            outside_link(
                root,
                plan,
                record,
                "../../../fixtures/workspace/stage01/profile.json"
            ),
            Some(PathBuf::from(
                "/repo/institute/fixtures/workspace/stage01/profile.json"
            ))
        );
        assert_eq!(
            outside_link(root, plan, record, "../stages/005a-x.lingua#a"),
            None
        );
        assert_eq!(
            outside_link(root, plan, record, "https://example.org/a.json"),
            None
        );
        assert_eq!(outside_link(root, plan, record, "#anchor"), None);
    }

    #[test]
    fn a_missing_path_is_reported_with_its_record_and_line() {
        let dir = std::env::temp_dir().join(format!("lince-paths-{}", std::process::id()));
        let plan = dir.join("plan");
        fs::create_dir_all(plan.join("stages")).unwrap();
        fs::create_dir_all(dir.join("crates/real/src")).unwrap();
        fs::write(dir.join("crates/real/src/lib.rs"), "").unwrap();
        fs::write(
            plan.join(ARCHITECTURE),
"## Names in older text\n| `crates/gone/sub/` | `crates/real` |\n## Rule\nOld text says `crates/gone/sub/a.rs` and `crates/gone`.\n",
        )
        .unwrap();
        fs::write(
            plan.join("stages/S.lingua"),
"Uses `crates/real/src/lib.rs`.\nAnd `crates/gone/sub/a.rs` and `crates/real/src/missing.rs`.\n",
        )
        .unwrap();
        let report = check(&dir, &plan).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(report.records, 2);
        let missing: Vec<_> = report
            .missing
            .iter()
            .map(|m| (m.line, m.path.as_str()))
            .collect();
        assert_eq!(
            missing,
            [
                (2, "crates/gone/sub/a.rs"),
                (2, "crates/real/src/missing.rs")
            ]
        );
    }
}
