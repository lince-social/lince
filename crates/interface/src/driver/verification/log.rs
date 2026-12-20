//! Bind libtest output to the owning file. The table includes repeated
//! function names in different modules and even different integration suites.
use super::{Record, Test};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default, PartialEq)]
pub struct Tests {
    pub revision: Option<String>,
    /// One key per exact file and function. An ignored declaration has no outcome.
    pub outcomes: BTreeMap<String, Vec<bool>>,
    /// A terse stream without the cargo target heading can be ambiguous.
    pub unresolved: BTreeSet<String>,
}

struct Owner<'a> {
    file: &'a str,
    package: &'a str,
    integration: Option<&'a str>,
    module: String,
}
impl<'a> Owner<'a> {
    fn new(file: &'a str) -> Self {
        let stem = file.strip_suffix(".rs").unwrap_or(file);
        let relative = stem.strip_prefix("crates/").unwrap_or(stem);
        let package = relative.split('/').next().unwrap_or("");
        let (integration, module) = if let Some((_, suite)) = relative.split_once("/tests/") {
            let (target, submodule) = suite.split_once('/').unwrap_or((suite, ""));
            (Some(target), submodule)
        } else {
            (
                None,
                relative.rsplit_once("/src/").map_or("", |(_, path)| path),
            )
        };
        let module = module.strip_suffix("/mod").unwrap_or(module);
        Self {
            file,
            package,
            integration,
            module: module.replace('/', "::"),
        }
    }

    fn accepts(&self, target: Option<&str>, path: &str, name: &str, unique: bool) -> bool {
        // Reports from a harness which already knows the source file may
        // include its repository-relative name explicitly.
        if path.contains(".rs::") {
            return path == format!("{}::{name}", self.file);
        }
        if let Some(heading) = target {
            let heading = heading.strip_prefix("unittests ").unwrap_or(heading);
            let (source, executable) = heading.split_once(" (").unwrap_or((heading, ""));
            if source.starts_with("crates/")
                && !source.starts_with(&format!("crates/{}/", self.package))
            {
                return false;
            }
            if let Some(suite) = self.integration {
                if source != format!("tests/{suite}.rs")
                    && !source.ends_with(&format!("/tests/{suite}.rs"))
                {
                    return false;
                }
            } else {
                if !source.ends_with("src/lib.rs") && !source.ends_with("src/main.rs") {
                    return false;
                }
                let program = executable
                    .trim_end_matches(')')
                    .rsplit('/')
                    .next()
                    .unwrap_or("");
                if !program.is_empty() {
                    let stem = program.rsplit_once('-').map_or(program, |(p, _)| p);
                    let package = self.package.replace('-', "_");
                    if stem != package && stem != format!("lince_{package}") {
                        return false;
                    }
                }
            }
        }
        if self.module.is_empty() {
            // Integration roots carry no module name in libtest. Do not guess
            // between different owners of an unqualified result.
            return (target.is_some() || unique) && (path == name || path.starts_with("tests::"));
        }
        path.strip_prefix(&self.module)
            .is_some_and(|suffix| suffix.starts_with("::"))
    }
}

/// Read a revision header followed by cargo's target headings and libtest
/// output. An explicit test crates/.../file.rs::function line is also accepted.
pub fn tests(log: &str, record: &Record) -> Tests {
    let mut index = BTreeMap::<&str, BTreeMap<&str, Owner<'_>>>::new();
    for claim in record.items.iter().flat_map(|e| &e.claims) {
        if let Test::Rust { file, name } = &claim.test {
            index
                .entry(name)
                .or_default()
                .entry(file)
                .or_insert_with(|| Owner::new(file));
        }
    }
    let mut result = Tests::default();
    let mut target = None;
    let mut isolated = false;
    let mut pending: Option<String> = None;
    for (line_number, line) in log.lines().enumerate() {
        let line = line.trim();
        if let Some(revision) = line.strip_prefix("revision ") {
            if line_number == 0 && !revision.trim().is_empty() {
                result.revision = Some(revision.trim().to_owned());
            } else if result.revision.as_deref() != Some(revision.trim()) {
                // A concatenated stream may not lend its first revision to later results.
                result.revision = None;
            }
            target = None;
            isolated = false;
            pending = None;
            continue;
        }
        if let Some(heading) = line.strip_prefix("Running ") {
            target = Some(heading.replace('\\', "/"));
            isolated = false;
            pending = None;
            continue;
        }
        if line.starts_with("running ") {
            isolated = line == "running 1 test";
            pending = None;
            continue;
        }
        if line.starts_with("test result:") || line.starts_with("Doc-tests ") {
            // With --nocapture, B43, B54 and the study print observations
            // between the test's name and the verdict. Only an isolated
            // harness summary can disambiguate such a line. A stray "ok"
            // in the worker output or an interrupted run proves nothing.
            if let Some(id) = pending.take() {
                let pass = line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;");
                if pass || line.starts_with("test result: FAILED. 0 passed; 1 failed; 0 ignored;") {
                    result.outcomes.entry(id).or_default().push(pass);
                }
            }
            target = None;
            isolated = false;
            continue;
        }
        let Some((path, outcome)) = line
            .strip_prefix("test ")
            .and_then(|s| s.split_once(" ..."))
        else {
            continue;
        };
        let only = std::mem::take(&mut isolated);
        pending = None;
        let pass = match outcome.trim() {
            "ok" => Some(true),
            "FAILED" => Some(false),
            other if only && !other.starts_with("ignored") => None,
            _ => continue,
        };
        let path = path.trim();
        let name = path.rsplit("::").next().unwrap_or("");
        let Some(owners) = index.get(name) else {
            continue;
        };
        let mut matches = owners
            .values()
            .filter(|o| o.accepts(target.as_deref(), path, name, owners.len() == 1));
        if let Some(only) = matches.next()
            && matches.next().is_none()
        {
            let id = format!("{}::{name}", only.file);
            if let Some(pass) = pass {
                result.outcomes.entry(id).or_default().push(pass);
            } else {
                pending = Some(id);
            }
        } else if owners.len() > 1 {
            result.unresolved.insert(name.to_owned());
        }
    }
    result
}
