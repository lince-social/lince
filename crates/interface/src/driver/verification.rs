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
//!   and blocked until it exists.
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

#[cfg(test)]
mod sources;
mod log;
pub use log::{Tests, tests};

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The record, relative to the repository root.
pub const RECORD: &str = "crates/interface/verification/ailuros.json";
/// The trail's pages, relative to the repository root.
#[cfg(test)]
pub const TRAIL: &str = "institute/trails/final/ailuros";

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

impl Entry {
    // Capability descriptions often span several clauses, including commas.
    // Both the group and the exact item are safe, stable CLI arguments.
    fn group(&self) -> &str {
        let page = operation(&self.item);
        match page.split_once('-') {
            Some((n, rest)) if n.bytes().all(|b| b.is_ascii_digit()) => rest,
            _ => page,
        }
    }

    fn selected_by(&self, need: &str) -> bool {
        need == self.item || need == self.capability ||
            need.eq_ignore_ascii_case(operation(&self.item)) || need.eq_ignore_ascii_case(self.group())
    }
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
    /// blocked until it exists.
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
        for (field, value) in [
            ("one_claim", entry.one_claim.as_deref()),
            ("optional", entry.optional.as_deref()),
            ("release", entry.release.as_deref()),
        ] {
            if value.is_some_and(|s| s.trim().is_empty()) {
                problems.push(format!("{at}: {field} is empty"));
            }
        }
        if entry.open.iter().any(|reason| reason.trim().is_empty()) {
            problems.push(format!("{at}: an open obligation needs a reason"));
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
        let mut unique = BTreeSet::new();
        for (n, claim) in entry.claims.iter().enumerate() {
            let at = format!("{at} claim {}", n + 1);
            if !unique.insert((claim.kind.as_str(), claim.claim.trim(), named(&claim.test))) {
                problems.push(format!("{at}: duplicate claim and test"));
            }
            if claim.positive.trim() == claim.failure.trim() {
                problems.push(format!("{at}: the deliberate failure must differ from the positive case"));
            }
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
    let mut explained = BTreeSet::new();
    for difference in &record.explained {
        if difference.test.trim().is_empty() || difference.reason.trim().is_empty()
            || !explained.insert(&difference.test)
        {
            problems.push(format!("Invalid or repeated explanation for {}", difference.test));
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
    let declarations = sources::index(root, &record)?;
    let rust = |file: &str, name: &str| {
        declarations.get(file).is_some_and(|tests| tests.contains(name))
    };
    let modules = |module: &str| {
        let path = Path::new(module);
        path.starts_with("crates") && path.components().all(|c| matches!(c, std::path::Component::Normal(_)))
            && root.join(path).exists()
    };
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
                "/../../institute/trails/final/ailuros/",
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
    "/../../institute/trails/final/ailuros/Trials.lingua"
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
    let locations: BTreeMap<_, _> = PAGES.iter()
        .flat_map(|(page, source)| items(page, source))
        .map(|item| (item.key, (item.page, item.line)))
        .collect();
    for entry in &record.items {
        for claim in &entry.claims {
            *kinds.entry(claim.kind.as_str()).or_default() += 1;
            let (how, name) = named(&claim.test);
            *tests.entry(how).or_default() += 1;
            // Digest the declared recipe independently of any evidence a
            // run might later produce. Actual case and artifact digests
            // live with that run in reproduce().
            let recipe = serde_json::to_vec(&(
                &entry.item, &entry.record, &entry.fixture, &claim.positive, &claim.failure,
                how, &name,
            )).expect("strings in a fixture recipe");
            let source = locations.get(&entry.item);
            claims.push(serde_json::json!({
                "item": entry.item,
                "page": source.map(|(page, _)| page),
                "line": source.map(|(_, line)| line),
                "record": entry.record,
                "action": entry.action,
                "module": entry.module,
                "ui": entry.ui,
                "capability": entry.capability,
                "needs_group": entry.group().to_ascii_lowercase(),
                "fixture": entry.fixture,
                "fixture_recipe_sha256": sha256(&recipe),
                "release": entry.release,
                "optional": entry.optional,
                "open": entry.open,
                "one_claim": entry.one_claim,
                "claim": claim.claim,
                "kind": claim.kind,
                "test": how,
                "name": name,
                "positive": claim.positive,
                "failure": claim.failure,
                "expected": claim.expected,
                "independent": claim.independent,
                "units": claim.units,
                "tolerance": claim.tolerance,
                "evidence": claim.evidence,
                "limits": claim.limits.as_ref().unwrap_or(&entry.record),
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

/// A null output can complete all the controls of a journey while leaving
/// its visual assertion open. The host's success is still useful, but
/// credit for the claim needs a run with the missing observation.
pub(super) fn missing_observation(case: &serde_json::Value) -> Option<&str> {
    if let Some(why) = case["uncredited"].as_str() {
        return Some(why);
    }
    case["steps"].as_array()?.iter().find_map(|step| {
        step["skipped"].as_str().or_else(|| step["detail"]["skipped"].as_str())
    })
}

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
                    Some(true) if missing_observation(r).is_none() => Some(true),
                    Some(false) if r["failure"]["line"].is_number() => Some(false),
                    _ => None,
                })
                .collect(),
        ),
        Test::Rust { .. } => {
            let (_, id) = named(test);
            let seen = evidence.tests.and_then(|t| t.outcomes.get(&id)).cloned().unwrap_or_default();
            (id, seen)
        }
        Test::Planned(name) => (name.clone(), Vec::new()),
        Test::Trial(t) => (t.clone(), Vec::new()),
    }
}

/// The status of one claim of `entry`.
pub fn status(entry: &Entry, claim: &Claim, evidence: &Evidence) -> Status {
    if let Some(reason) = &entry.optional
        && !evidence.needs.iter().any(|need| entry.selected_by(need))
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
        Test::Planned(name) => Status::Blocked(format!("the planned test {name} is not written yet")),
        Test::Rust { name, .. } => {
            let missing = if evidence.tests.is_some_and(|t| t.unresolved.contains(name)) {
                Status::Inconclusive(format!("No unique source for {name}. Retain the test target headings."))
            } else {
                Status::Unrun
            };
            from_log(&named(&claim.test).1, missing)
        }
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
                missing_observation(r)
                    .map(|reason| Status::Inconclusive(reason.to_owned()))
                    .unwrap_or(Status::Passed)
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
    let unknown: Vec<_> = evidence.needs.iter()
        .filter(|need| !record.items.iter().any(|entry| entry.selected_by(need)))
        .collect();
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
                    "needs_group": entry.group().to_ascii_lowercase(), "capability": entry.capability,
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
            if !unknown.is_empty() {
                why.push(format!("Unknown capability selections {unknown:?}"));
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
        "unresolved_tests": evidence.tests.map(|t| &t.unresolved),
        "needs": evidence.needs,
        "unknown_needs": unknown,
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
    lince_ailuros_project::session::sha256_hex(bytes)
}

/// A streaming digest in the same lowercase representation as the manifest.
pub(super) fn finish_sha256(hash: Sha256) -> String {
    use std::fmt::Write;
    let mut encoded = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(encoded, "{byte:02x}").expect("writing to a String");
    }
    encoded
}

/// Stream staged executables and generated databases before launching the case.
pub(super) fn file_sha256(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(finish_sha256(hash));
        }
        hash.update(&buffer[..n]);
    }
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
    source_sha256: &str,
    read: &[(String, String)],
    providers: &[String],
    result: &serde_json::Value,
) -> serde_json::Value {
    let failure = &result["failure"];
    let decided = failure["line"].is_number();
    let steps = result["steps"].as_array().into_iter().flatten();
    let checks: Vec<_> = steps.clone()
        .filter_map(|step| {
            let comparison = step["detail"].get("comparison")?.as_object()?;
            Some(serde_json::json!({
                "line": step["line"], "comparison": comparison,
            }))
        })
        .collect();
    // Successful snapshots are step details. Failure screenshots live with
    // the list of divergences, including those after the first failure.
    let artifacts: BTreeMap<String, String> = steps
        .flat_map(|step| [step["picture"].as_str(), step["detail"]["picture"].as_str()])
        .chain(result["failures"].as_array().into_iter().flatten().map(|f| f["picture"].as_str()))
        .flatten()
        .filter_map(|path| {
            let path = Path::new(path);
            let name = path.file_name()?.to_string_lossy().into_owned();
            Some((name, file_sha256(path).ok()?))
        })
        .collect();
    let mut record = serde_json::json!({
        "order": order,
        "recipe": { "case": case, "sha256": source_sha256 },
        "fixture": source_sha256,
        "read": read.iter().map(|(name, digest)| serde_json::json!({ "input": name, "sha256": digest })).collect::<Vec<_>>(),
        "build": build(),
        "providers": providers,
        "seed": serde_json::Value::Null,
        "passed": result["passed"],
        "expected": if decided {
            failure.get("expected").unwrap_or(&failure["step"]).clone()
        } else {
            serde_json::Value::Null
        },
        "observed": if decided { failure["reason"].clone() } else { serde_json::Value::Null },
        "first_divergence": if decided {
            serde_json::json!({ "line": failure["line"], "step": failure["step"], "reason": failure["reason"] })
        } else {
            serde_json::Value::Null
        },
        "checks": checks,
        "artifacts": artifacts,
    });
    if decided && failure["paired"].is_object() {
        record["first_divergence"]["paired"] = failure["paired"].clone();
    }
    if result["installation"].is_object() {
        record["build"]["installation"] = result["installation"].clone();
    }
    if result["received"].is_array() {
        record["transfers"] = result["received"].clone();
    }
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

    /// The operations table includes cases that have no checkbox of their own.
    /// Installed journeys have their own bindings in the driver suite. Here
    /// the Rust references must name a declared test in its owning source.
    #[test]
    fn every_named_test_has_its_rust_check() {
        let page = |name: &str| PAGES.iter().find(|(p,_)| *p == name).unwrap().1;
        let quoted = |line: &'static str| line.split('`').skip(1).step_by(2);
        let mut names: BTreeSet<&str> = page("Verification.lingua").lines()
            .filter(|line| line.starts_with("| [") || line.starts_with("| Optional ["))
            .filter_map(|line| line.split('|').nth(2))
            .flat_map(quoted)
            .collect();
        let extra = page("Authoring.lingua").lines()
            .find(|line| line.contains("tests with no checkbox of their own")).unwrap();
        names.extend(quoted(extra.split_once("their own:").unwrap().1.split_once(". Use").unwrap().0));
        // Separate reference checks outside the operation table.
        names.extend(["fmi_thermal_comparison", "sheet_instances", "study_limits", "independent_handoff"]);
        names.extend(quoted(page("11-boards.lingua")).filter(|s| s.contains('_') && s.len() > 35
            && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')));
        assert!(names.contains("bench_wrong_row") && names.contains("silicon_review"));
        let mut record: Record = serde_json::from_str(EMBEDDED).unwrap();
        for entry in &mut record.items {
            entry.claims.retain(|claim| matches!(&claim.test, Test::Rust { name, .. } if names.contains(name.as_str())));
        }
        let declarations = sources::index(&root(), &record).unwrap();
        let found = |wanted: &str| record.items.iter().flat_map(|e| &e.claims).any(|c| {
            matches!(&c.test, Test::Rust { file, name } if name == wanted
                && declarations.get(file).is_some_and(|tests| tests.contains(wanted)))
        });
        let missing: Vec<_> = names.into_iter().filter(|n| !found(n)).collect();
        assert!(missing.is_empty(), "Missing named Rust checks · {missing:?}");
        assert!(!found("example_unimplemented_check"));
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
        let snapshot = dir.join("focus.png");
        let failure = dir.join("failed-line-4.png");
        std::fs::write(&snapshot, b"focus").unwrap();
        std::fs::write(&failure, b"failure").unwrap();
        let result = serde_json::json!({
            "case": "c", "passed": false,
            "steps": [
                { "line": 1, "detail": { "comparison": { "expected": 2.5, "observed": 2.49, "within": 0.02 } } },
                { "line": 2, "detail": { "picture": snapshot } },
                { "line": 3, "picture": picture.to_string_lossy() },
            ],
            "failures": [{ "line": 4, "picture": failure }],
            "failure": { "line": 4, "step": "wait for label \"V\" value \"2.5\"", "reason": "it read 2.4" },
        });
        let read = [("Divider.ailuros".to_owned(), sha256(b"card"))];
        let record = reproduce(2, "c", &sha256(b"case c"), &read, &["ngspice".to_owned()], &result);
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
        assert_eq!(record["artifacts"]["focus.png"], sha256(b"focus"));
        assert_eq!(record["artifacts"]["failed-line-4.png"], sha256(b"failure"));
        assert_eq!(record["checks"][0]["line"], 1);
        assert_eq!(record["checks"][0]["comparison"]["observed"], 2.49);
        assert_eq!(record["checks"][0]["comparison"]["within"], 0.02);
        assert!(!record.to_string().contains(&dir.to_string_lossy().to_string()));
        // A run that never reached a deciding step has no divergence to name.
        let undecided = serde_json::json!({ "case": "c", "passed": false, "failure": { "reason": "no record" } });
        assert!(reproduce(0, "c", &sha256(b""), &[], &[], &undecided)["first_divergence"].is_null());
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

    /// Resolution in the other direction matters too. A passing recipient
    /// or provider test outside the record cannot support a checklist item,
    /// and a failure there cannot reopen its check.
    #[test]
    fn every_ailuros_case_and_item_has_an_automated_claim() {
        let cases = crate::driver::suite::bundled().expect("every bundled case reads");
        let names = cases.iter().map(|case| case.name.clone()).collect();
        let (record, _, unmapped) =
            embedded(&names).unwrap_or_else(|errors| panic!("{}", errors.join("\n")));
        assert!(unmapped.is_empty(), "unmapped checkboxes: {unmapped:?}");
        let mut covered = BTreeSet::new();
        for entry in &record.items {
            let mut automated = false;
            for claim in &entry.claims {
                match &claim.test {
                    Test::Case(name) => {
                        covered.insert(name.as_str());
                        automated = true;
                    }
                    Test::Rust { .. } => automated = true,
                    Test::Trial(_) => {}
                    Test::Planned(name) => panic!("{} still awaits {name}", entry.item),
                }
            }
            assert!(automated, "{} needs an automated check", entry.item);
        }
        let missing: Vec<_> = cases.iter()
            .filter(|case| case.name.starts_with("ailuros_")
                || case.tags.iter().any(|tag| tag == "ailuros" || tag.starts_with("ailuros-")))
            .filter(|case| !covered.contains(case.name.as_str()))
            .map(|case| &case.name)
            .collect();
        assert!(missing.is_empty(), "unmapped drive cases: {missing:?}");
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
        for row in summary["claims"].as_array().unwrap() {
            assert!(row["line"].is_number() && row["page"].is_string());
            assert_eq!(row["fixture_recipe_sha256"].as_str().unwrap().len(), 64);
            for key in [
                "record", "action", "module", "ui", "capability", "fixture", "claim", "kind",
                "name", "positive", "failure", "expected", "independent", "units", "tolerance",
                "evidence", "limits", "release",
            ] {
                assert!(row[key].as_str().is_some_and(|v| !v.trim().is_empty()), "{key} · {row}");
            }
        }
        assert_eq!(record.items.len() + unmapped.len(), items.len(), "every item mapped or listed");
        // Without its cases, every claim a case checks is refused by name.
        let none = BTreeSet::new();
        let refused = embedded(&none).expect_err("no case is bundled");
        assert!(refused.iter().any(|p| p.contains("no bundled case is named ailuros_commodity")));
    }

    #[test]
    fn a_test_log_reads_its_revision_and_each_outcome() {
        let record: Record = serde_json::from_str(EMBEDDED).unwrap();
        let log = "revision abc123\n\
            Running tests/fidelity.rs (target/debug/deps/fidelity-1234)\n\
            test detail_scope ... ok\n\
            test detail_scope ... ok\n\
            test nested_detail ... ignored\n\
            Running tests/ailuros_terminals.rs (target/debug/deps/ailuros_terminals-abcd)\n\
            test detail_scope ... FAILED\n\
            Running unittests crates/interface/src/lib.rs (target/debug/deps/lince_interface-1234)\n\
            test driver::ailuros_project::library::behavior::refresh::tests::family_update ... ok\n\
            test driver::other::tests::family_update ... FAILED\n";
        let read = tests(log, &record);
        assert_eq!(read.revision.as_deref(), Some("abc123"));
        assert_eq!(read.outcomes["crates/ailuros-project/tests/fidelity.rs::detail_scope"], [true, true]);
        assert_eq!(read.outcomes["crates/scene/tests/ailuros_terminals.rs::detail_scope"], [false]);
        let supplier = "crates/ecad/tests/ailuros_family.rs::family_update";
        assert!(!read.outcomes.contains_key(supplier));
        assert_eq!(read.outcomes.len(), 3);
        let terse = tests("test detail_scope ... ok\n", &record);
        assert!(terse.outcomes.is_empty() && terse.unresolved.contains("detail_scope"));
        assert_eq!(terse.revision, None);
        let mixed = tests(&format!("{log}revision another\ntest {supplier} ... ok\n"), &record);
        assert_eq!(mixed.revision, None);
        assert_eq!(mixed.outcomes[supplier], [true]);
    }

    #[test]
    fn isolated_cost_logs_require_a_complete_matching_harness_summary() {
        let record: Record = serde_json::from_str(EMBEDDED).unwrap();
        let start = "revision abc123\n\
            Running tests/b43.rs (target/release/deps/b43-1234)\n\
            running 1 test\n\
            test b43_frame_budget ... B43 copies=1 elapsed=49.172µs\n\
            B43 copies=10 elapsed=599.547µs\nok\n";
        let passed = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 6 filtered out\n";
        let failed = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 6 filtered out\n";
        let id = "crates/ecad/tests/b43.rs::b43_frame_budget";
        let read = |s: &str| tests(s, &record).outcomes;
        assert_eq!(read(&format!("{start}{passed}"))[id], [true]);
        assert_eq!(read(&format!("{start}{failed}"))[id], [false]);
        assert!(read(start).is_empty());
        assert!(read(&format!("{start}Running tests/other.rs\n{passed}")).is_empty());
        let group = start.replace("running 1 test", "running 2 tests");
        assert!(read(&format!("{group}{passed}")).is_empty());
        let ignored = start.replace("B43 copies=1", "ignored, needs a release,");
        assert!(read(&format!("{ignored}{passed}")).is_empty());
        let split = start.replace(" ... B43", " ... \nB43");
        assert_eq!(read(&format!("{split}{passed}"))[id], [true]);
    }

    #[test]
    fn optional_capabilities_have_comma_free_selectors() {
        let record: Record = serde_json::from_str(EMBEDDED).unwrap();
        let one = |name: &str| record.items.iter().find(|e| {
            e.optional.is_some() && e.selected_by(name) && e.capability.contains(',')
        }).unwrap();
        let logic = one("logic");
        let chip = one("silicon");
        let model = one("fmi");
        let capability = |e: &Entry, needs: &BTreeSet<String>| {
            let required = e.claims.iter().find(|c| matches!(&c.test, Test::Rust { .. } | Test::Case(_))).unwrap();
            status(e, required, &Evidence { cases: &[], tests: None, revision: None, needs })
        };
        let selected = BTreeSet::from(["logic".into(), "fmi".into()]);
        assert_eq!(capability(logic, &selected), Status::Unrun);
        assert_eq!(capability(model, &selected), Status::Unrun);
        assert!(matches!(capability(chip, &selected), Status::Optional(_)));
        let exact = BTreeSet::from([chip.item.clone()]);
        assert_eq!(capability(chip, &exact), Status::Unrun);
        let unknown = BTreeSet::from(["silcon".into()]);
        let totals = tally(&record, &[], &Evidence { cases: &[], tests: None, revision: None, needs: &unknown });
        assert_eq!(totals["unknown_needs"], serde_json::json!(["silcon"]));
    }

    #[test]
    fn a_measured_deadline_failure_is_decisive_but_a_missing_frame_trace_is_inconclusive() {
        use crate::driver::{ailuros_project::workload, case};
        use serde_json::json;

        let case = case::parse(
            "w.case",
            "workload begin \"ailuros.workspace-interaction\"\nworkload end \"ailuros.workspace-interaction\"",
        ).unwrap();
        let record: Record = serde_json::from_value(json!({"items":[{
            "item":"Performance.lingua#a","record":"r","action":"a","module":"m","ui":"u",
            "capability":"solve","fixture":"f","release":"commodity","claims":[{
                "claim":"deadline","kind":"process","test":{"case":"w"},"positive":"p","failure":"f",
                "expected":"e","independent":"i","units":"callbacks","tolerance":"1%","evidence":"r"
            }]
        }]})).unwrap();
        let entry = &record.items[0];
        let needs = BTreeSet::new();
        for (tracing, complete) in [(true, true), (false, true), (false, false), (true, false)] {
            let mut run = json!({"case":"w","passed":true,"steps":[{"line":2,"detail":{
                "workload":"ailuros.workspace-interaction","t1_ns":10,"ms":8.,"cpu_ms":4.,
                "instrumentation":"off","on_time":899,"late":11,"unknown":u8::from(!complete)
            }}]});
            if tracing {
                let row = &mut run["steps"][0]["detail"];
                row["instrumentation"] = json!("on");
                row["events"] = json!(1);
                row["jobs"] = json!(0);
                row["frames"] = json!({
                    "on_time_fraction":899. / 910., "complete":complete, "passed":false
                });
            }
            workload::check(&case, &mut run, tracing, true);
            assert_eq!(run["passed"], false);
            let evidence = Evidence {
                cases: std::slice::from_ref(&run),
                tests: None,
                revision: None,
                needs: &needs,
            };
            let verdict = status(entry, &entry.claims[0], &evidence);
            let replay = reproduce(0, "w", "digest", &[], &[], &run);
            if complete {
                assert_eq!(verdict, Status::Failed);
                assert_eq!(replay["first_divergence"]["line"], 2);
                assert!(replay["expected"].as_str().unwrap().contains("99%"));
                assert!(replay["observed"].as_str().unwrap().contains("workspace"));
            } else {
                assert!(matches!(verdict, Status::Inconclusive(_)));
                assert!(replay["first_divergence"].is_null());
            }
        }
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
        let current = tests("revision r2\ntest f.rs::unit ... ok\n", &record);
        let old = tests("revision r1\ntest f.rs::unit ... ok\n", &record);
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
        let skipped = [serde_json::json!({
            "case": "good", "passed": true,
            "steps": [{ "detail": { "skipped": "this host gives no picture" } }]
        })];
        let partial = tally(&passing, &[], &Evidence { cases: &skipped, ..ev });
        assert_eq!(row(&partial, "calculation")["inconclusive"], 1);
        assert_eq!(partial["milestones"]["commodity"]["closes"], false);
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
