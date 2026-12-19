//! The verification record of the Ailuros trail (`Verification.lingua`, "For every checklist item
//! in scope, record the source Record and action, owning module, UI entry point, required
//! capability, fixture revision and exact test or trial.").
//!
//! - **The record.** `crates/interface/verification/ailuros.json` ([`RECORD`]) maps each checklist
//!   item to its source Record and action, owning module, UI entry point, required capability and
//!   fixture revision, and to its claims. An item is named by its page and the first 12 hex digits
//!   of the SHA-256 of its text after the mark ([`key`]), so a reworded item is unmapped until it
//!   is mapped again, and a removed one leaves a stale mapping. Neither passes.
//! - **Split into claims.** An item of more than one sentence has two claims or more, or says why
//!   it makes one. Each claim names its exact test (a bundled case, or a Rust test function in a
//!   named file) or its trial in `Trials.lingua`. It also states a positive case, a deliberate
//!   failure, the expected answer and how that answer was obtained independently, units,
//!   tolerance and the evidence to retain. `limits` names the Record whose tighter limits apply.
//!   A test the plan names and nobody has written yet is `planned`, under its exact name: mapped,
//!   and unrun until it exists.
//! - **An example is not authoring.** An item that asks for authoring, building or hardware and
//!   whose claims are all calculations lists what stays `open`.
//! - **In scope.** Every page of the trail that holds a checkbox ([`PAGES`]). An item with no entry
//!   is unmapped; an entry whose item is gone is stale.
//!
//! [`check`] returns every problem, keeping unmapped items apart: the `ailuros` selection refuses a
//! broken record (a stale entry, an empty field, an unknown case) and starts with unmapped items,
//! which [`tally`] counts as missing mappings, so no milestone closes while one is left. The test
//! `every_item_in_scope_is_mapped_with_its_claims` reads the real trail and fails on both.
//! `skeletons_for_unmapped_and_stale_items` (ignored; run it by name) prints an entry to fill for
//! each unmapped item and names each stale one.
//!
//! **Counting** (`Verification.lingua`, "Report required, passed, failed, inconclusive, blocked
//! and unrun counts per operation and evidence type."). [`tally`] gives each claim one status from
//! the evidence at hand ([`Evidence`]): this run's case results, which are current, and a Rust
//! test log (`--tests FILE`, `cargo test` output under a first line `revision ID`), current only
//! when its revision is the one the run states (`--revision ID`); any other is stale and counted
//! outstanding. A refused case is blocked, a case that ended before any step decided is
//! inconclusive, and a planned test not yet written is blocked. The operation is the page, the
//! evidence type the claim's kind. A trial, and an entry marked `optional` with its reason, are
//! listed apart; an optional entry becomes required when the selected design depends on its
//! capability (`--needs`). A milestone (`release`, `unassigned` when none) closes only with every
//! required claim current and passing, zero missing mappings and zero unexplained differences (one
//! test with disagreeing outcomes, unless `explained` gives the reason). Moving an entry to a later
//! release keeps it listed there.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The record, relative to the repository root.
pub const RECORD: &str = "crates/interface/verification/ailuros.json";
/// The trail's pages, relative to the repository root.
#[cfg(test)]
pub const TRAIL: &str = "institute/trails/ailuros";

/// One checklist item of a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub page: String,
    pub line: usize,
    pub text: String,
    /// `page#hash`.
    pub key: String,
    /// The Record the page states, `r_…`.
    pub record: String,
}

/// The record file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub items: Vec<Entry>,
    /// Differences between outcomes of one test that have a stated reason.
    #[serde(default)]
    pub explained: Vec<Explained>,
}

/// A difference with its reason.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Explained {
    pub test: String,
    pub reason: String,
}

/// One mapped item.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub item: String,
    pub record: String,
    pub action: String,
    pub module: String,
    pub ui: String,
    pub capability: String,
    pub fixture: String,
    #[serde(default)]
    pub one_claim: Option<String>,
    #[serde(default)]
    pub open: Vec<String>,
    /// Why this item is optional; required anyway when the design depends on its capability.
    #[serde(default)]
    pub optional: Option<String>,
    /// The milestone that closes on it.
    #[serde(default)]
    pub release: Option<String>,
    pub claims: Vec<Claim>,
}

/// One claim of an item, with its exact test or trial.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub claim: String,
    /// `authoring`, `calculation`, `hardware` or `process`.
    pub kind: String,
    pub test: Test,
    pub positive: String,
    pub failure: String,
    pub expected: String,
    pub independent: String,
    pub units: String,
    pub tolerance: String,
    pub evidence: String,
    #[serde(default)]
    pub limits: Option<String>,
}

/// Where a claim is checked.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Test {
    /// A case bundled with the driver, by its `case` name.
    Case(String),
    /// A Rust test function, by file (relative to the repository root) and name.
    Rust { file: String, name: String },
    /// A trial in `Trials.lingua`, by a phrase it contains.
    Trial(String),
    /// The exact name of a test the plan gives and nobody has written yet: mapped, and counted as
    /// unrun until it exists.
    Planned(String),
}

const KINDS: [&str; 4] = ["authoring", "calculation", "hardware", "process"];

/// `page#` and the first 12 hex digits of the SHA-256 of `text`.
pub fn key(page: &str, text: &str) -> String {
    let digest = Sha256::digest(text.trim().as_bytes());
    let hex: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
    format!("{page}#{hex}")
}

/// The checklist items of one page's text, with the Record its first line states.
pub fn items(page: &str, source: &str) -> Vec<Item> {
    let record = source
        .lines()
        .next()
        .and_then(|first| first.rsplit_once("{ "))
        .map(|(_, uid)| uid.trim().to_owned())
        .unwrap_or_default();
    source
        .lines()
        .enumerate()
        .filter_map(|(i, line)| {
            let text = ["- [ ] ", "- [/] ", "- [x] "]
                .iter()
                .find_map(|mark| line.strip_prefix(*mark))?;
            Some(Item {
                page: page.to_owned(),
                line: i + 1,
                text: text.trim().to_owned(),
                key: key(page, text),
                record: record.clone(),
            })
        })
        .collect()
}

/// What resolves a claim's test: case names, Rust test functions by file, and the trials' text.
pub struct Known<'a> {
    pub cases: &'a BTreeSet<String>,
    pub rust: &'a dyn Fn(&str, &str) -> bool,
    pub trials: &'a str,
    pub modules: &'a dyn Fn(&str) -> bool,
    /// The Records a claim's `limits` may name; `None` where the pages are not at hand.
    pub records: Option<&'a BTreeSet<String>>,
}

/// What [`check`] found: items with no entry, and every other problem.
#[derive(Debug, Default)]
pub struct Checked {
    /// `page:line (key): text` of each item with no entry.
    pub unmapped: Vec<String>,
    pub problems: Vec<String>,
}

/// Every problem of `record` against the trail's `items`.
pub fn check(record: &Record, items: &[Item], known: &Known) -> Checked {
    let mut unmapped = Vec::new();
    let mut problems = Vec::new();
    let scoped: Vec<&Item> = items.iter().collect();
    let mut mapped: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &record.items {
        *mapped.entry(entry.item.as_str()).or_default() += 1;
    }
    for item in &scoped {
        match mapped.get(item.key.as_str()) {
            None => unmapped.push(format!(
                "{}:{} is not mapped ({}): {}",
                item.page,
                item.line,
                item.key,
                short(&item.text)
            )),
            Some(n) if *n > 1 => problems.push(format!("{} is mapped {n} times", item.key)),
            _ => {}
        }
    }
    for entry in &record.items {
        let at = &entry.item;
        let Some(item) = scoped.iter().find(|i| i.key == *at) else {
            problems.push(format!(
                "{at} names no item of a page in scope: a stale mapping"
            ));
            continue;
        };
        if entry.record != item.record {
            problems.push(format!(
                "{at}: its page states Record {}, not {}",
                item.record, entry.record
            ));
        }
        for (field, value) in [
            ("action", &entry.action),
            ("module", &entry.module),
            ("ui", &entry.ui),
            ("capability", &entry.capability),
            ("fixture", &entry.fixture),
        ] {
            if value.trim().is_empty() {
                problems.push(format!("{at}: {field} is empty"));
            }
        }
        if !entry.module.trim().is_empty() && !(known.modules)(entry.module.as_str()) {
            problems.push(format!("{at}: module {} is not in the repository", entry.module));
        }
        if entry.claims.is_empty() {
            problems.push(format!("{at}: no claim"));
        }
        let sentences = item
            .text
            .split(". ")
            .filter(|s| !s.trim().is_empty())
            .count();
        if sentences > 1 && entry.claims.len() < 2 && entry.one_claim.is_none() {
            problems.push(format!(
                "{at}: {sentences} sentences in one claim; split it or say why it makes one"
            ));
        }
        let asks_making = ["author", "draw", "build", "hardware", "physical", "purchased", "real "]
            .iter()
            .any(|w| item.text.to_lowercase().contains(w));
        if asks_making
            && !entry.claims.is_empty()
            && entry.claims.iter().all(|c| c.kind == "calculation")
            && entry.open.is_empty()
        {
            problems.push(format!(
                "{at}: only calculations answer an item that asks for authoring or hardware; list \
                 what stays open"
            ));
        }
        for (n, claim) in entry.claims.iter().enumerate() {
            let at = format!("{at} claim {}", n + 1);
            for (field, value) in [
                ("claim", &claim.claim),
                ("positive", &claim.positive),
                ("failure", &claim.failure),
                ("expected", &claim.expected),
                ("independent", &claim.independent),
                ("units", &claim.units),
                ("tolerance", &claim.tolerance),
                ("evidence", &claim.evidence),
            ] {
                if value.trim().is_empty() {
                    problems.push(format!("{at}: {field} is empty"));
                }
            }
            if !KINDS.contains(&claim.kind.as_str()) {
                problems.push(format!("{at}: kind {} is not one of {KINDS:?}", claim.kind));
            }
            match &claim.test {
                Test::Case(name) if !known.cases.contains(name) => {
                    problems.push(format!("{at}: no bundled case is named {name}"));
                }
                Test::Rust { file, name } if !(known.rust)(file.as_str(), name.as_str()) => {
                    problems.push(format!("{at}: {file} has no test fn {name}"));
                }
                Test::Trial(phrase)
                    if phrase.trim().is_empty() || !known.trials.contains(phrase.as_str()) =>
                {
                    problems.push(format!("{at}: Trials.lingua does not say “{phrase}”"));
                }
                Test::Planned(name) if name.trim().is_empty() => {
                    problems.push(format!("{at}: a planned test needs its exact name"));
                }
                _ => {}
            }
            if let (Some(limits), Some(records)) = (&claim.limits, known.records)
                && !records.contains(limits)
            {
                problems.push(format!("{at}: limits name no Record {limits}"));
            }
        }
    }
    Checked { unmapped, problems }
}

fn short(text: &str) -> String {
    text.chars().take(80).collect()
}

/// The repository's trail, record and the names its tests resolve against.
#[cfg(test)]
pub fn read(root: &Path) -> Result<(Record, Vec<Item>, Checked), String> {
    let record: Record = serde_json::from_str(
        &std::fs::read_to_string(root.join(RECORD)).map_err(|e| format!("{RECORD}: {e}"))?,
    )
    .map_err(|e| format!("{RECORD}: {e}"))?;
    let mut items_all = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(root.join(TRAIL))
        .map_err(|e| format!("{TRAIL}: {e}"))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "lingua"))
        .collect();
    entries.sort();
    let mut records = BTreeSet::new();
    for path in &entries {
        let page = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let source = std::fs::read_to_string(path).map_err(|e| format!("{page}: {e}"))?;
        let found = items(&page, &source);
        if let Some(first) = found.first() {
            records.insert(first.record.clone());
        }
        items_all.extend(found);
    }
    let cases: BTreeSet<String> = std::fs::read_dir(root.join("crates/interface/cases"))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("case ").map(|n| n.trim().to_owned()))
        })
        .collect();
    let trials = std::fs::read_to_string(root.join(TRAIL).join("Trials.lingua")).unwrap_or_default();
    let rust = |file: &str, name: &str| {
        std::fs::read_to_string(root.join(file))
            .is_ok_and(|t| t.contains(&format!("fn {name}()")))
    };
    let modules = |module: &str| root.join(module).exists();
    let checked = check(
        &record,
        &items_all,
        &Known {
            cases: &cases,
            rust: &rust,
            trials: &trials,
            modules: &modules,
            records: Some(&records),
        },
    );
    Ok((record, items_all, checked))
}

/// The record and the pages in its scope, built into the program, so the installed driver checks
/// the same mapping the repository's test does.
const EMBEDDED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/verification/ailuros.json"
));
macro_rules! page {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../institute/trails/ailuros/",
                $name
            )),
        )
    };
}

/// Every page of the trail that holds a checkbox, built in.
pub const PAGES: &[(&str, &str)] = &[
    page!("01-project.lingua"),
    page!("02-interfaces.lingua"),
    page!("03-bench.lingua"),
    page!("04-solids.lingua"),
    page!("05-assembly.lingua"),
    page!("06-materials.lingua"),
    page!("07-structures.lingua"),
    page!("08-dynamics.lingua"),
    page!("09-components.lingua"),
    page!("10-schematics.lingua"),
    page!("11-boards.lingua"),
    page!("12-power.lingua"),
    page!("13-circuits.lingua"),
    page!("14-firmware.lingua"),
    page!("15-computing.lingua"),
    page!("16-sensing.lingua"),
    page!("17-simulation.lingua"),
    page!("18-control.lingua"),
    page!("19-manufacturing.lingua"),
    page!("20-acceptance.lingua"),
    page!("21-endurance.lingua"),
    page!("22-logic.lingua"),
    page!("23-silicon.lingua"),
    page!("Ailuros.lingua"),
    page!("Authoring.lingua"),
    page!("Behavior.lingua"),
    page!("Blink.lingua"),
    page!("Commodity.lingua"),
    page!("Custom.lingua"),
    page!("Fidelity.lingua"),
    page!("FMI.lingua"),
    page!("Openness.lingua"),
    page!("Package.lingua"),
    page!("Performance.lingua"),
    page!("Potentiometer.lingua"),
    page!("Verification.lingua"),
    page!("Workbench.lingua"),
];
const TRIALS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/ailuros/Trials.lingua"
));

/// The built-in record checked against the built-in pages and the bundled `cases`, before the
/// `ailuros` selection starts. Rust test names, modules and `limits` Records are checked by
/// [`read`] in the repository's test, where those files are at hand. Unmapped items do not refuse
/// the selection; they come back to be counted.
pub fn embedded(cases: &BTreeSet<String>) -> Result<(Record, Vec<Item>, Vec<String>), Vec<String>> {
    let record: Record =
        serde_json::from_str(EMBEDDED).map_err(|e| vec![format!("{RECORD}: {e}")])?;
    let items: Vec<Item> = PAGES
        .iter()
        .flat_map(|(page, source)| items(page, source))
        .collect();
    let anything = |_: &str, _: &str| true;
    let any_module = |_: &str| true;
    let checked = check(
        &record,
        &items,
        &Known {
            cases,
            rust: &anything,
            trials: TRIALS,
            modules: &any_module,
            records: None,
        },
    );
    if checked.problems.is_empty() {
        Ok((record, items, checked.unmapped))
    } else {
        Err(checked.problems)
    }
}

/// The record as a report reads it: items and claims by kind, and each claim with its test, so a
/// planned test or a trial is visible as what it is rather than absent.
pub fn summary(record: &Record) -> serde_json::Value {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut tests: BTreeMap<&str, usize> = BTreeMap::new();
    let mut claims = Vec::new();
    for entry in &record.items {
        for claim in &entry.claims {
            *kinds.entry(claim.kind.as_str()).or_default() += 1;
            let (how, name) = named(&claim.test);
            *tests.entry(how).or_default() += 1;
            claims.push(serde_json::json!({
                "item": entry.item,
                "record": entry.record,
                "claim": claim.claim,
                "kind": claim.kind,
                "test": how,
                "name": name,
            }));
        }
    }
    serde_json::json!({
        "source": RECORD,
        "pages": PAGES.iter().map(|(page, _)| *page).collect::<Vec<_>>(),
        "items": record.items.len(),
        "kinds": kinds,
        "tests": tests,
        "claims": claims,
    })
}

/// How a test is checked, and its name.
fn named(test: &Test) -> (&'static str, String) {
    match test {
        Test::Case(n) => ("case", n.clone()),
        Test::Rust { file, name } => ("rust", format!("{file}::{name}")),
        Test::Trial(t) => ("trial", t.clone()),
        Test::Planned(n) => ("planned", n.clone()),
    }
}

/// The outcomes of a `cargo test` log, by test function name, with the revision it states.
#[derive(Debug, Default, PartialEq)]
pub struct Tests {
    /// The first line's `revision ID`, if any.
    pub revision: Option<String>,
    /// `true` for `ok`, `false` for `FAILED`, by the last segment of the test's path. An ignored
    /// test is not listed: it did not run.
    pub outcomes: BTreeMap<String, Vec<bool>>,
}

/// Reads a `cargo test` log: `test a::b::name ... ok` and `... FAILED` lines.
pub fn tests(log: &str) -> Tests {
    let revision = log
        .lines()
        .next()
        .and_then(|first| first.trim().strip_prefix("revision "))
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty());
    let mut outcomes: BTreeMap<String, Vec<bool>> = BTreeMap::new();
    for line in log.lines() {
        let Some(rest) = line.trim().strip_prefix("test ") else {
            continue;
        };
        let Some((path, outcome)) = rest.rsplit_once(" ... ") else {
            continue;
        };
        let passed = match outcome.trim() {
            "ok" => true,
            "FAILED" => false,
            _ => continue,
        };
        let name = path.trim().rsplit("::").next().unwrap_or_default().to_owned();
        outcomes.entry(name).or_default().push(passed);
    }
    Tests { revision, outcomes }
}

/// What a run knows when it counts.
pub struct Evidence<'a> {
    /// This run's case results (`case`, `passed`, `refused`, `failure.line`): current.
    pub cases: &'a [serde_json::Value],
    /// A Rust test log, if one was given.
    pub tests: Option<&'a Tests>,
    /// The revision this run is for (`--revision`).
    pub revision: Option<&'a str>,
    /// The capabilities the selected design depends on (`--needs`).
    pub needs: &'a BTreeSet<String>,
}

/// One claim's standing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Passed,
    Failed,
    Inconclusive(String),
    Blocked(String),
    Unrun,
    /// A result for another revision: outstanding for this one.
    Stale(String),
    Optional(String),
}

impl Status {
    fn word(&self) -> &'static str {
        match self {
            Status::Passed => "passed",
            Status::Failed => "failed",
            Status::Inconclusive(_) => "inconclusive",
            Status::Blocked(_) => "blocked",
            Status::Unrun => "unrun",
            Status::Stale(_) => "stale",
            Status::Optional(_) => "optional",
        }
    }

    fn why(&self) -> Option<&str> {
        match self {
            Status::Inconclusive(w) | Status::Blocked(w) | Status::Stale(w) | Status::Optional(w) => {
                Some(w)
            }
            _ => None,
        }
    }
}

const TRIAL: &str = "a trial in Trials.lingua: a person closes it, no agent can, and delivery never \
                     counts it";

/// One test's outcomes from every source that reported it, in order.
fn outcomes(test: &Test, evidence: &Evidence) -> (String, Vec<bool>) {
    match test {
        Test::Case(name) => (
            name.clone(),
            evidence
                .cases
                .iter()
                .filter(|r| r["case"].as_str() == Some(name.as_str()))
                .filter(|r| r["refused"] != serde_json::json!(true))
                // Only runs a step decided: a pass, or a failure at a line.
                .filter_map(|r| match r["passed"].as_bool() {
                    Some(true) => Some(true),
                    Some(false) if r["failure"]["line"].is_number() => Some(false),
                    _ => None,
                })
                .collect(),
        ),
        Test::Rust { name, .. } | Test::Planned(name) => (
            name.clone(),
            evidence
                .tests
                .and_then(|t| t.outcomes.get(name))
                .cloned()
                .unwrap_or_default(),
        ),
        Test::Trial(t) => (t.clone(), Vec::new()),
    }
}

/// The status of one claim of `entry`.
pub fn status(entry: &Entry, claim: &Claim, evidence: &Evidence) -> Status {
    if let Some(reason) = &entry.optional
        && !evidence.needs.contains(&entry.capability)
    {
        return Status::Optional(reason.clone());
    }
    let from_log = |name: &str, missing: Status| -> Status {
        let Some(log) = evidence.tests else {
            return missing;
        };
        let Some(seen) = log.outcomes.get(name) else {
            return missing;
        };
        match (log.revision.as_deref(), evidence.revision) {
            (Some(at), Some(now)) if at == now => {}
            (at, now) => {
                return Status::Stale(format!(
                    "the test log is for revision {}, this run for {}",
                    at.unwrap_or("(unstated)"),
                    now.unwrap_or("(unstated)")
                ));
            }
        }
        if seen.iter().all(|p| *p) {
            Status::Passed
        } else {
            Status::Failed
        }
    };
    match &claim.test {
        Test::Trial(_) => Status::Optional(TRIAL.to_owned()),
        Test::Planned(name) => from_log(
            name,
            Status::Blocked(format!("the planned test {name} is not written yet")),
        ),
        Test::Rust { name, .. } => from_log(name, Status::Unrun),
        Test::Case(name) => {
            let Some(r) = evidence
                .cases
                .iter()
                .rev()
                .find(|r| r["case"].as_str() == Some(name.as_str()))
            else {
                return Status::Unrun;
            };
            let reason = r["failure"]["reason"].as_str().unwrap_or("").to_owned();
            if r["refused"] == serde_json::json!(true) {
                Status::Blocked(reason)
            } else if r["passed"] == serde_json::json!(true) {
                Status::Passed
            } else if r["failure"]["line"].is_number() {
                Status::Failed
            } else {
                Status::Inconclusive(reason)
            }
        }
    }
}

/// The operation an item belongs to: its page without `.lingua`.
fn operation(key: &str) -> &str {
    key.split_once('#')
        .map_or(key, |(page, _)| page)
        .trim_end_matches(".lingua")
}

/// Counts per operation and evidence type, optional work apart, each milestone with whether it
/// closes and why not, and the differences between outcomes of one test.
pub fn tally(record: &Record, unmapped: &[String], evidence: &Evidence) -> serde_json::Value {
    const COLUMNS: [&str; 7] = [
        "required",
        "passed",
        "failed",
        "inconclusive",
        "blocked",
        "unrun",
        "stale",
    ];
    let zero = || COLUMNS.iter().map(|c| (*c, 0usize)).collect::<BTreeMap<_, _>>();
    let mut counts: BTreeMap<&str, BTreeMap<&str, BTreeMap<&str, usize>>> = BTreeMap::new();
    let mut optional = Vec::new();
    let mut outstanding = Vec::new();
    let mut milestones: BTreeMap<&str, (usize, usize, Vec<&str>)> = BTreeMap::new();
    let mut differences = Vec::new();
    let mut explained = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for entry in &record.items {
        let release = entry.release.as_deref().unwrap_or("unassigned");
        let milestone = milestones.entry(release).or_default();
        milestone.2.push(entry.item.as_str());
        for claim in &entry.claims {
            let standing = status(entry, claim, evidence);
            let (_, name) = named(&claim.test);
            if let Status::Optional(reason) = &standing {
                optional.push(serde_json::json!({
                    "item": entry.item, "claim": claim.claim, "test": name, "reason": reason,
                }));
                continue;
            }
            let row = counts
                .entry(operation(&entry.item))
                .or_default()
                .entry(claim.kind.as_str())
                .or_insert_with(zero);
            *row.entry("required").or_default() += 1;
            *row.entry(standing.word()).or_default() += 1;
            milestone.0 += 1;
            if standing == Status::Passed {
                milestone.1 += 1;
            } else {
                outstanding.push(serde_json::json!({
                    "item": entry.item, "release": release, "claim": claim.claim, "test": name,
                    "status": standing.word(), "why": standing.why(),
                }));
            }
            let (test, results) = outcomes(&claim.test, evidence);
            if results.iter().any(|p| *p) && results.iter().any(|p| !*p) && seen.insert(test.clone())
            {
                match record.explained.iter().find(|e| e.test == test) {
                    Some(e) => explained
                        .push(serde_json::json!({ "test": test, "outcomes": results, "reason": e.reason })),
                    None => differences.push(serde_json::json!({ "test": test, "outcomes": results })),
                }
            }
        }
    }
    let milestones: BTreeMap<&str, serde_json::Value> = milestones
        .into_iter()
        .map(|(release, (required, passed, items))| {
            let mut why = Vec::new();
            if required == 0 {
                why.push("no required check is mapped to it".to_owned());
            }
            if passed < required {
                why.push(format!("{} of {required} required checks are not current and passing", required - passed));
            }
            if !unmapped.is_empty() {
                why.push(format!("{} items have no mapping", unmapped.len()));
            }
            if !differences.is_empty() {
                why.push(format!("{} unexplained differences", differences.len()));
            }
            (
                release,
                serde_json::json!({
                    "required": required,
                    "passed": passed,
                    "closes": why.is_empty(),
                    "why_not": why,
                    // Every item stays listed under its release, whichever release it moved to.
                    "items": items,
                }),
            )
        })
        .collect();
    serde_json::json!({
        "revision": evidence.revision,
        "tests_revision": evidence.tests.and_then(|t| t.revision.as_deref()),
        "needs": evidence.needs,
        "counts": counts,
        "outstanding": outstanding,
        "optional": optional,
        "missing_mappings": unmapped,
        "differences": differences,
        "explained": explained,
        "milestones": milestones,
    })
}

/// This program's identity: its package version, the revision it was built from when the build
/// stated one (`LINCE_REVISION`), and whether it is an optimized build.
pub fn build() -> serde_json::Value {
    serde_json::json!({
        "program": env!("CARGO_PKG_NAME"),
        "version": env!("CARGO_PKG_VERSION"),
        "revision": option_env!("LINCE_REVISION"),
        "optimized": !cfg!(debug_assertions),
    })
}

/// Keys whose values are local grants or private inputs: never stored, whatever they hold.
const PRIVATE: [&str; 8] = [
    "grant", "grants", "token", "secret", "password", "credential", "account", "home",
];

/// Whether `text` names a place on this machine: an absolute path or a file URL.
fn local(text: &str) -> bool {
    let t = text.trim();
    t.starts_with('/')
        || t.starts_with("file:")
        || t.starts_with('~')
        || t.as_bytes().get(1..3) == Some(&b":\\"[..])
        || t.contains("/home/")
        || t.contains("/tmp/")
}

/// Replaces every local grant, private input and local path in `value` with `"(redacted)"` and
/// returns where, as JSON pointers. Package paths (`electronics/divider.kicad_sch`) stay.
pub fn redact(value: &mut serde_json::Value) -> Vec<String> {
    fn walk(value: &mut serde_json::Value, at: &str, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, inner) in map.iter_mut() {
                    let here = format!("{at}/{}", key.replace('~', "~0").replace('/', "~1"));
                    if PRIVATE.contains(&key.to_lowercase().as_str()) && !inner.is_null() {
                        *inner = serde_json::json!("(redacted)");
                        out.push(here);
                    } else {
                        walk(inner, &here, out);
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for (i, inner) in items.iter_mut().enumerate() {
                    walk(inner, &format!("{at}/{i}"), out);
                }
            }
            serde_json::Value::String(text) if local(text) => {
                *text = "(redacted)".to_owned();
                out.push(at.to_owned());
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(value, "", &mut out);
    out
}

/// Lowercase hexadecimal SHA-256.
pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// What a test run reproduces from, for one case result of a drive report: kept in the report,
/// never in a design. The recipe is the case, by name and digest; the read set the fixtures it
/// was given, each with its digest; then this build, the providers it configured, its place in
/// the run's order, the seed (none: a case takes no random input), the first failing step as the
/// expected and observed values and the first divergence, and each picture it left by digest.
/// Local paths are redacted.
pub fn reproduce(
    order: usize,
    case: &str,
    source: &[u8],
    read: &[(String, String)],
    providers: &[String],
    result: &serde_json::Value,
) -> serde_json::Value {
    let failure = &result["failure"];
    let decided = failure["line"].is_number();
    let artifacts: BTreeMap<String, String> = result["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|step| step["picture"].as_str())
        .filter_map(|path| {
            let bytes = std::fs::read(path).ok()?;
            let name = Path::new(path).file_name()?.to_string_lossy().into_owned();
            Some((name, sha256(&bytes)))
        })
        .collect();
    let mut record = serde_json::json!({
        "order": order,
        "recipe": { "case": case, "sha256": sha256(source) },
        "fixture": sha256(source),
        "read": read.iter().map(|(name, digest)| serde_json::json!({ "input": name, "sha256": digest })).collect::<Vec<_>>(),
        "build": build(),
        "providers": providers,
        "seed": serde_json::Value::Null,
        "passed": result["passed"],
        "expected": if decided { failure["step"].clone() } else { serde_json::Value::Null },
        "observed": if decided { failure["reason"].clone() } else { serde_json::Value::Null },
        "first_divergence": if decided {
            serde_json::json!({ "line": failure["line"], "step": failure["step"], "reason": failure["reason"] })
        } else {
            serde_json::Value::Null
        },
        "artifacts": artifacts,
    });
    let redacted = redact(&mut record);
    record["redacted"] = serde_json::json!(redacted);
    record
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// The real trail against the real record: every item of every page with a checkbox mapped,
    /// every field stated, every test found, and no stale mapping. Until every owner's entries are
    /// filled this fails, naming each unmapped item.
    #[test]
    fn every_item_in_scope_is_mapped_with_its_claims() {
        let (_, items, checked) = read(&root()).expect("the trail and record read");
        assert!(!items.is_empty(), "the trail holds items");
        let mut all = checked.problems;
        all.extend(checked.unmapped);
        assert!(all.is_empty(), "{}", all.join("\n"));
    }

    /// Local grants, private inputs and local paths are redacted wherever they stand, and named
    /// by pointer; package paths stay.
    #[test]
    fn local_grants_private_inputs_and_local_paths_are_redacted_and_named() {
        let mut value = serde_json::json!({
            "read": { "electronics/divider.kicad_sch": "ab12" },
            "settings": { "grant": "folder 7", "parameters": { "out": "/home/someone/out.csv" } },
            "notes": ["kept in file:///tmp/x", "a package path: bench/contacts.csv"],
            "Token": null,
        });
        let mut redacted = redact(&mut value);
        redacted.sort();
        assert_eq!(redacted, vec!["/notes/0", "/settings/grant", "/settings/parameters/out"]);
        assert_eq!(value["read"]["electronics/divider.kicad_sch"], "ab12");
        assert_eq!(value["settings"]["grant"], "(redacted)");
        assert_eq!(value["notes"][1], "a package path: bench/contacts.csv");
        assert!(value["Token"].is_null(), "nothing to redact");
    }

    /// A case result's reproduction record: the case and its fixtures by digest, this build, its
    /// providers, its order, no seed, and its first failing step as expected, observed and first
    /// divergence, with each picture by digest and no local path.
    #[test]
    fn a_case_result_keeps_what_reproduces_it() {
        let dir = std::env::temp_dir().join(format!("lince-reproduce-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let picture = dir.join("before.png");
        std::fs::write(&picture, b"png").expect("a picture");
        let result = serde_json::json!({
            "case": "c", "passed": false,
            "steps": [{ "line": 3, "picture": picture.to_string_lossy() }],
            "failure": { "line": 4, "step": "wait for label \"V\" value \"2.5\"", "reason": "it read 2.4" },
        });
        let read = [("Divider.ailuros".to_owned(), sha256(b"card"))];
        let record = reproduce(2, "c", b"case c", &read, &["ngspice".to_owned()], &result);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(record["order"], 2);
        assert_eq!(record["fixture"], serde_json::json!(sha256(b"case c")));
        assert_eq!(record["read"][0]["sha256"], serde_json::json!(sha256(b"card")));
        assert_eq!(record["build"]["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(record["providers"][0], "ngspice");
        assert!(record["seed"].is_null());
        assert_eq!(record["expected"], "wait for label \"V\" value \"2.5\"");
        assert_eq!(record["observed"], "it read 2.4");
        assert_eq!(record["first_divergence"]["line"], 4);
        assert_eq!(record["artifacts"]["before.png"], serde_json::json!(sha256(b"png")));
        assert!(!record.to_string().contains(&dir.to_string_lossy().to_string()));
        // A run that never reached a deciding step has no divergence to name.
        let undecided = serde_json::json!({ "case": "c", "passed": false, "failure": { "reason": "no record" } });
        assert!(reproduce(0, "c", b"", &[], &[], &undecided)["first_divergence"].is_null());
    }

    /// The built-in pages are exactly the trail's pages that hold a checkbox, so no page escapes
    /// the mapping.
    #[test]
    fn the_built_in_pages_are_every_page_with_a_checkbox() {
        let (_, items, _) = read(&root()).expect("the trail and record read");
        let with_items: BTreeSet<&str> = items.iter().map(|i| i.page.as_str()).collect();
        let built: BTreeSet<&str> = PAGES.iter().map(|(p, _)| *p).collect();
        assert_eq!(built, with_items);
        assert!(!built.contains("Trials.lingua"), "Trials holds no checkbox");
    }

    /// Prints an entry to fill for each unmapped item, and names each stale entry. Run it by name:
    /// `cargo test -p lince-interface skeletons_for_unmapped_and_stale_items -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "prints skeleton entries for the record; run it by name"]
    fn skeletons_for_unmapped_and_stale_items() {
        let (record, items, _) = read(&root()).expect("the trail and record read");
        let mapped: BTreeSet<&str> = record.items.iter().map(|e| e.item.as_str()).collect();
        let keys: BTreeSet<&str> = items.iter().map(|i| i.key.as_str()).collect();
        let claim = serde_json::json!({
            "claim": "", "kind": "", "test": { "planned": "" }, "positive": "", "failure": "",
            "expected": "", "independent": "", "units": "", "tolerance": "", "evidence": "",
        });
        let mut skeletons = Vec::new();
        for item in items.iter().filter(|i| !mapped.contains(i.key.as_str())) {
            eprintln!("unmapped {}:{} {}", item.page, item.line, item.text);
            skeletons.push(serde_json::json!({
                "item": item.key, "record": item.record, "action": "", "module": "", "ui": "",
                "capability": "", "fixture": "", "claims": [claim.clone(), claim.clone()],
            }));
        }
        for entry in record.items.iter().filter(|e| !keys.contains(e.item.as_str())) {
            eprintln!("stale {} ({}): its item was reworded or removed", entry.item, entry.action);
        }
        println!("{:#}", serde_json::Value::Array(skeletons));
    }

    /// The record built into the driver agrees with the bundled cases, and its summary names
    /// every claim with how it is checked.
    #[test]
    fn the_built_in_record_checks_against_the_bundled_cases() {
        let cases: BTreeSet<String> = crate::driver::suite::bundled()
            .expect("every bundled case reads")
            .into_iter()
            .map(|c| c.name)
            .collect();
        let (record, items, unmapped) =
            embedded(&cases).unwrap_or_else(|p| panic!("{}", p.join("\n")));
        let summary = summary(&record);
        let claims: usize = record.items.iter().map(|e| e.claims.len()).sum();
        assert_eq!(summary["claims"].as_array().map(Vec::len), Some(claims));
        assert_eq!(summary["items"], serde_json::json!(record.items.len()));
        assert_eq!(record.items.len() + unmapped.len(), items.len(), "every item mapped or listed");
        // Without its cases, every claim a case checks is refused by name.
        let none = BTreeSet::new();
        let refused = embedded(&none).expect_err("no case is bundled");
        assert!(refused.iter().any(|p| p.contains("no bundled case is named ailuros_commodity")));
    }

    /// A test log reads its revision and each outcome by the test's own name.
    #[test]
    fn a_test_log_reads_its_revision_and_each_outcome() {
        let log = "revision abc123\n\nrunning 3 tests\ntest driver::x::tests::one ... ok\n\
                   test driver::x::tests::two ... FAILED\ntest driver::x::tests::three ... \
                   ignored\ntest driver::y::tests::one ... ok\n";
        let read = tests(log);
        assert_eq!(read.revision.as_deref(), Some("abc123"));
        assert_eq!(read.outcomes["one"], vec![true, true]);
        assert_eq!(read.outcomes["two"], vec![false]);
        assert!(!read.outcomes.contains_key("three"), "an ignored test did not run");
        assert_eq!(tests("test a ... ok\n").revision, None);
    }

    /// Each status from its own evidence, counted per operation and kind; optional work apart; a
    /// milestone closes only when everything required is current and passing with nothing
    /// unmapped and no unexplained difference.
    #[test]
    fn counts_per_operation_and_kind_and_a_milestone_closes_only_when_all_is_current() {
        let claim = |kind: &str, test: &str| {
            format!(
                r#"{{"claim":"c","kind":"{kind}","test":{test},"positive":"p","failure":"f",
                "expected":"e","independent":"i","units":"V","tolerance":"1 mV","evidence":"r"}}"#
            )
        };
        let record: Record = serde_json::from_str(&format!(
            r#"{{"items":[
              {{"item":"13-circuits.lingua#a","record":"r","action":"a","module":"m","ui":"u",
                "capability":"solve","fixture":"f","release":"commodity","claims":[{},{},{},{},{},{}]}},
              {{"item":"22-logic.lingua#b","record":"r","action":"a","module":"m","ui":"u",
                "capability":"logic","fixture":"f","optional":"logic is investigated later",
                "release":"commodity","claims":[{}]}}
            ]}}"#,
            claim("calculation", r#"{"case":"good"}"#),
            claim("calculation", r#"{"case":"broken"}"#),
            claim("authoring", r#"{"case":"refused"}"#),
            claim("authoring", r#"{"case":"crashed"}"#),
            claim("process", r#"{"rust":{"file":"f.rs","name":"unit"}}"#),
            claim("hardware", r#"{"trial":"on the bench"}"#),
            claim("calculation", r#"{"planned":"logic_comparison"}"#),
        ))
        .expect("a record");
        let results = [
            serde_json::json!({ "case": "good", "passed": true }),
            serde_json::json!({ "case": "broken", "passed": false, "failure": { "line": 4, "reason": "wrong" } }),
            serde_json::json!({ "case": "refused", "passed": false, "refused": true, "failure": { "reason": "its producer failed" } }),
            serde_json::json!({ "case": "crashed", "passed": false, "failure": { "reason": "the program did not run" } }),
        ];
        let current = tests("revision r2\ntest m::unit ... ok\n");
        let old = tests("revision r1\ntest m::unit ... ok\n");
        let none = BTreeSet::new();
        let at = |log: Option<&Tests>, needs: &BTreeSet<String>| {
            tally(
                &record,
                &[],
                &Evidence { cases: &results, tests: log, revision: Some("r2"), needs },
            )
        };
        let t = at(Some(&current), &none);
        let row = |t: &serde_json::Value, kind: &str| t["counts"]["13-circuits"][kind].clone();
        assert_eq!(row(&t, "calculation")["required"], 2);
        assert_eq!(row(&t, "calculation")["passed"], 1);
        assert_eq!(row(&t, "calculation")["failed"], 1);
        assert_eq!(row(&t, "authoring")["blocked"], 1);
        assert_eq!(row(&t, "authoring")["inconclusive"], 1);
        assert_eq!(row(&t, "process")["passed"], 1);
        assert!(t["counts"]["13-circuits"].get("hardware").is_none(), "a trial is apart");
        assert!(t["counts"].get("22-logic").is_none(), "optional work is apart");
        let reasons: Vec<&str> =
            t["optional"].as_array().unwrap().iter().filter_map(|o| o["reason"].as_str()).collect();
        assert!(reasons.contains(&TRIAL) && reasons.contains(&"logic is investigated later"));
        assert_eq!(t["milestones"]["commodity"]["closes"], false);
        // A log for another revision is stale: outstanding, never passed.
        let t = at(Some(&old), &none);
        assert_eq!(row(&t, "process")["stale"], 1);
        assert_eq!(row(&t, "process")["passed"], 0);
        // Without a log a Rust claim is unrun.
        assert_eq!(row(&at(None, &none), "process")["unrun"], 1);
        // A design that depends on logic makes the optional item required; its planned test is
        // blocked until written.
        let logic: BTreeSet<String> = ["logic".to_owned()].into();
        let t = at(Some(&current), &logic);
        assert_eq!(t["counts"]["22-logic"]["calculation"]["blocked"], 1);

        // All current and passing closes; one unmapped item or one unexplained difference keeps
        // it open.
        let passing: Record = serde_json::from_str(&format!(
            r#"{{"items":[{{"item":"13-circuits.lingua#a","record":"r","action":"a","module":"m",
            "ui":"u","capability":"solve","fixture":"f","release":"commodity","claims":[{}]}}]}}"#,
            claim("calculation", r#"{"case":"good"}"#),
        ))
        .expect("a record");
        let ev = Evidence { cases: &results, tests: Some(&current), revision: Some("r2"), needs: &none };
        assert_eq!(tally(&passing, &[], &ev)["milestones"]["commodity"]["closes"], true);
        let open = tally(&passing, &["X.lingua:3 is not mapped".to_owned()], &ev);
        assert_eq!(open["milestones"]["commodity"]["closes"], false);
        let twice = [
            serde_json::json!({ "case": "good", "passed": false, "failure": { "line": 2 } }),
            serde_json::json!({ "case": "good", "passed": true }),
        ];
        let ev = Evidence { cases: &twice, tests: None, revision: Some("r2"), needs: &none };
        let t = tally(&passing, &[], &ev);
        assert_eq!(t["differences"][0]["test"], "good");
        assert_eq!(t["milestones"]["commodity"]["closes"], false);
        let mut reasoned = passing;
        reasoned.explained.push(Explained { test: "good".into(), reason: "a flaky clock".into() });
        let t = tally(&reasoned, &[], &ev);
        assert_eq!(t["explained"][0]["reason"], "a flaky clock");
        assert_eq!(t["milestones"]["commodity"]["closes"], true);
    }

    /// Each rule fails on its own: an unmapped item, a stale mapping, an empty field, an unknown
    /// test, an unsplit item, a calculation standing for authoring and a wrong Record.
    #[test]
    fn each_rule_of_the_record_fails_on_its_own() {
        let page = "Page.lingua";
        let source = "Page (@p: 0) { r_PAGE\n- [ ] Build it. Then measure it.\n- [/] Check one thing\n";
        let items = items(page, source);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].record, "r_PAGE");
        let cases: BTreeSet<String> = ["good_case".to_owned()].into();
        let records: BTreeSet<String> = ["r_PAGE".to_owned()].into();
        let rust = |_: &str, name: &str| name == "good_fn";
        let modules = |m: &str| m == "crates/x";
        let known = Known {
            cases: &cases,
            rust: &rust,
            trials: "a bench trial",
            modules: &modules,
            records: Some(&records),
        };
        let claim = |kind: &str, test: &str| {
            format!(
                r#"{{"claim":"c","kind":"{kind}","test":{test},"positive":"p","failure":"f",
                "expected":"e","independent":"i","units":"V","tolerance":"1 mV","evidence":"r"}}"#
            )
        };
        let entry = |key: &str, record: &str, claims: Vec<String>, extra: &str| {
            format!(
                r#"{{"item":"{key}","record":"{record}","action":"a","module":"crates/x","ui":"u",
                "capability":"c","fixture":"f",{extra}"claims":[{}]}}"#,
                claims.join(",")
            )
        };
        let parse = |entries: Vec<String>| -> Record {
            serde_json::from_str(&format!(
                r#"{{"items":[{}]}}"#,
                entries.join(",")
            ))
            .expect("a record")
        };
        let (k0, k1) = (items[0].key.clone(), items[1].key.clone());
        let good = parse(vec![
            entry(&k0, "r_PAGE", vec![
                claim("authoring", r#"{"case":"good_case"}"#),
                claim("hardware", r#"{"trial":"a bench trial"}"#),
            ], ""),
            entry(&k1, "r_PAGE", vec![claim("process", r#"{"rust":{"file":"f.rs","name":"good_fn"}}"#)], ""),
        ]);
        let checked = check(&good, &items, &known);
        assert!(checked.problems.is_empty() && checked.unmapped.is_empty(), "{checked:?}");

        let problems = |r: Record| {
            let c = check(&r, &items, &known);
            [c.problems, c.unmapped].concat().join("\n")
        };
        // Unmapped, and a stale key.
        let p = problems(parse(vec![entry("Page.lingua#000000000000", "r_PAGE", vec![
            claim("process", r#"{"case":"good_case"}"#)], "")]));
        assert!(p.contains("is not mapped") && p.contains("stale mapping"), "{p}");
        // Unknown tests, an unsplit item, a calculation standing for building, a wrong Record.
        let p = problems(parse(vec![
            entry(&k0, "r_OTHER", vec![claim("calculation", r#"{"case":"missing"}"#)], ""),
            entry(&k1, "r_PAGE", vec![claim("process", r#"{"rust":{"file":"f.rs","name":"nope"}}"#)], ""),
        ]));
        for wanted in [
            "no bundled case is named missing",
            "has no test fn nope",
            "split it or say why",
            "list what stays open",
            "states Record r_PAGE, not r_OTHER",
        ] {
            assert!(p.contains(wanted), "{wanted} in {p}");
        }
        // An empty field and an unknown kind.
        let empty = parse(vec![
            entry(&k0, "r_PAGE", vec![claim("authoring", r#"{"case":"good_case"}"#),
                claim("guess", r#"{"case":"good_case"}"#)], ""),
            entry(&k1, "r_PAGE", vec![claim("process", r#"{"case":"good_case"}"#)], "")
                .replace(r#""ui":"u""#, r#""ui":"""#),
        ]);
        let p = problems(empty);
        assert!(p.contains("ui is empty") && p.contains("kind guess"), "{p}");
    }
}
