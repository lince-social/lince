use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[cfg(test)]
mod sources;
mod log;
pub use log::{Tests, tests};

use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const RECORD: &str = "crates/interface/verification/ailuros.json";
pub const INVENTORY: &str = "crates/interface/verification/ailuros-inventory.json";
const INVENTORY_SOURCE: &str = include_str!("../../verification/ailuros-inventory.json");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    archive: String,
    items: Vec<Item>,
    trials: Vec<String>,
    named_tests: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Progress {
    Uncoded,
    Coded,
    Validated,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub line: usize,
    pub text: String,
    pub key: String,
    pub record: String,
    status: Progress,
}

impl Item {
    fn page(&self) -> &str {
        self.key.split_once('#').map_or("", |(page, _)| page)
    }
}

impl Inventory {
    fn parse(source: &str) -> Result<Self, String> {
        let inventory: Self =
            serde_json::from_str(source).map_err(|e| format!("{INVENTORY}: {e}"))?;
        let mut keys = BTreeSet::new();
        let mut pages = BTreeMap::new();
        for item in &inventory.items {
            let page = item.page();
            if !page.ends_with(".lingua")
                || item.key.ends_with('#')
                || item.line == 0
                || item.record.trim().is_empty()
                || item.text.trim().is_empty()
            {
                return Err(format!("{INVENTORY}: incomplete item {}", item.key));
            }
            if !keys.insert(&item.key) {
                return Err(format!("{INVENTORY}: duplicate item {}", item.key));
            }
            if pages
                .insert(page, &item.record)
                .is_some_and(|uid| uid != &item.record)
            {
                return Err(format!("{INVENTORY}: conflicting Record IDs for {page}"));
            }
        }
        if inventory.items.len() != 365 || pages.len() != 37 {
            return Err(format!("{INVENTORY}: expected 365 requirements on 37 pages"));
        }
        for (label, names) in [
            ("trial", &inventory.trials),
            ("named test", &inventory.named_tests),
        ] {
            let mut seen = BTreeSet::new();
            if names.is_empty()
                || names.iter().any(|name| name.trim().is_empty() || !seen.insert(name))
            {
                return Err(format!("{INVENTORY}: missing or duplicate {label}"));
            }
        }
        Ok(inventory)
    }

    fn records(&self) -> BTreeSet<String> {
        self.items.iter().map(|item| item.record.clone()).collect()
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub items: Vec<Entry>,
    #[serde(default)]
    pub explained: Vec<Explained>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Explained {
    pub test: String,
    pub reason: String,
}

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
    #[serde(default)]
    pub optional: Option<String>,
    #[serde(default)]
    pub release: Option<String>,
    pub claims: Vec<Claim>,
}

impl Entry {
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub claim: String,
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Test {
    Case(String),
    Rust { file: String, name: String },
    Trial(String),
    Planned(String),
}

const KINDS: [&str; 4] = ["authoring", "calculation", "hardware", "process"];

pub struct Known<'a> {
    pub cases: &'a BTreeSet<String>,
    pub rust: &'a dyn Fn(&str, &str) -> bool,
    pub trials: &'a [String],
    pub modules: &'a dyn Fn(&str) -> bool,
    pub records: Option<&'a BTreeSet<String>>,
}

#[derive(Debug, Default)]
pub struct Checked {
    pub unmapped: Vec<String>,
    pub problems: Vec<String>,
}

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
                item.page(),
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
                    if phrase.trim().is_empty() || !known.trials.contains(phrase) =>
                {
                    problems.push(format!("{at}: unknown physical trial “{phrase}”"));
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

#[cfg(test)]
pub fn read(root: &Path) -> Result<(Record, Vec<Item>, Checked), String> {
    let record: Record = serde_json::from_str(
        &std::fs::read_to_string(root.join(RECORD)).map_err(|e| format!("{RECORD}: {e}"))?,
    )
    .map_err(|e| format!("{RECORD}: {e}"))?;
    let inventory = Inventory::parse(
        &std::fs::read_to_string(root.join(INVENTORY)).map_err(|e| format!("{INVENTORY}: {e}"))?,
    )?;
    let records = inventory.records();
    let cases: BTreeSet<String> = std::fs::read_dir(root.join("crates/interface/cases"))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("case ").map(|n| n.trim().to_owned()))
        })
        .collect();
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
        &inventory.items,
        &Known {
            cases: &cases,
            rust: &rust,
            trials: &inventory.trials,
            modules: &modules,
            records: Some(&records),
        },
    );
    Ok((record, inventory.items, checked))
}

const EMBEDDED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/verification/ailuros.json"
));
pub fn embedded(cases: &BTreeSet<String>) -> Result<(Record, Inventory, Vec<String>), Vec<String>> {
    let record: Record =
        serde_json::from_str(EMBEDDED).map_err(|e| vec![format!("{RECORD}: {e}")])?;
    let inventory = Inventory::parse(INVENTORY_SOURCE).map_err(|error| vec![error])?;
    let records = inventory.records();
    let anything = |_: &str, _: &str| true;
    let any_module = |_: &str| true;
    let checked = check(
        &record,
        &inventory.items,
        &Known {
            cases,
            rust: &anything,
            trials: &inventory.trials,
            modules: &any_module,
            records: Some(&records),
        },
    );
    if checked.problems.is_empty() {
        Ok((record, inventory, checked.unmapped))
    } else {
        Err(checked.problems)
    }
}

pub fn summary(record: &Record, inventory: &Inventory) -> serde_json::Value {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut tests: BTreeMap<&str, usize> = BTreeMap::new();
    let mut claims = Vec::new();
    let locations: BTreeMap<_, _> = inventory
        .items
        .iter()
        .map(|item| (item.key.as_str(), item))
        .collect();
    let pages: BTreeSet<_> = inventory.items.iter().map(Item::page).collect();
    for entry in &record.items {
        for claim in &entry.claims {
            *kinds.entry(claim.kind.as_str()).or_default() += 1;
            let (how, name) = named(&claim.test);
            *tests.entry(how).or_default() += 1;
            let recipe = serde_json::to_vec(&(
                &entry.item, &entry.record, &entry.fixture, &claim.positive, &claim.failure,
                how, &name,
            )).expect("strings in a fixture recipe");
            let source = locations.get(entry.item.as_str()).copied();
            claims.push(serde_json::json!({
                "item": entry.item,
                "page": source.map(Item::page),
                "line": source.map(|item| item.line),
                "inventory_status": source.map(|item| item.status),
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
        "inventory": INVENTORY,
        "archive": inventory.archive,
        "pages": pages,
        "items": record.items.len(),
        "kinds": kinds,
        "tests": tests,
        "claims": claims,
    })
}

fn named(test: &Test) -> (&'static str, String) {
    match test {
        Test::Case(n) => ("case", n.clone()),
        Test::Rust { file, name } => ("rust", format!("{file}::{name}")),
        Test::Trial(t) => ("trial", t.clone()),
        Test::Planned(n) => ("planned", n.clone()),
    }
}

pub struct Evidence<'a> {
    pub cases: &'a [serde_json::Value],
    pub tests: Option<&'a Tests>,
    pub revision: Option<&'a str>,
    pub needs: &'a BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Passed,
    Failed,
    Inconclusive(String),
    Blocked(String),
    Unrun,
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

const TRIAL: &str = "a separate physical trial that requires a person to confirm it";

pub(super) fn missing_observation(case: &serde_json::Value) -> Option<&str> {
    if let Some(why) = case["uncredited"].as_str() {
        return Some(why);
    }
    case["steps"].as_array()?.iter().find_map(|step| {
        step["skipped"].as_str().or_else(|| step["detail"]["skipped"].as_str())
    })
}

fn observed_failure(case: &serde_json::Value) -> bool {
    let comparison = &case["paired"]["comparison"];
    case["failure"]["line"].is_number()
        || (comparison["measurement_complete"] == true
            && (comparison["state"] == "review"
                || comparison["authoring"]["repeated_increases"]
                    .as_array()
                    .is_some_and(|flags| !flags.is_empty())))
}

fn outcomes(test: &Test, evidence: &Evidence) -> (String, Vec<bool>) {
    match test {
        Test::Case(name) => (
            name.clone(),
            evidence
                .cases
                .iter()
                .filter(|r| r["case"].as_str() == Some(name.as_str()))
                .filter(|r| r["refused"] != serde_json::json!(true))
                .filter_map(|r| match r["passed"].as_bool() {
                    Some(true) if missing_observation(r).is_none() => Some(true),
                    Some(false) if observed_failure(r) => Some(false),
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
            } else if observed_failure(r) {
                Status::Failed
            } else {
                Status::Inconclusive(reason)
            }
        }
    }
}

fn operation(key: &str) -> &str {
    key.split_once('#')
        .map_or(key, |(page, _)| page)
        .trim_end_matches(".lingua")
}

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
    let mut items = BTreeMap::new();
    let mut differences = Vec::new();
    let mut explained = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for entry in &record.items {
        let release = entry.release.as_deref().unwrap_or("unassigned");
        let milestone = milestones.entry(release).or_default();
        milestone.2.push(entry.item.as_str());
        let (mut required, mut passed) = (0usize, 0usize);
        let mut conflicts = BTreeSet::new();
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
            required += 1;
            if standing == Status::Passed {
                passed += 1;
            } else {
                outstanding.push(serde_json::json!({
                    "item": entry.item, "release": release, "claim": claim.claim, "test": name,
                    "status": standing.word(), "why": standing.why(),
                }));
            }
            let (test, results) = outcomes(&claim.test, evidence);
            if results.contains(&true) && results.contains(&false) {
                let reason = record.explained.iter().find(|e| e.test == test);
                if reason.is_none() {
                    conflicts.insert(test.clone());
                }
                if !seen.insert(test.clone()) {
                    continue;
                }
                match reason {
                    Some(e) => explained
                        .push(serde_json::json!({ "test": test, "outcomes": results, "reason": e.reason })),
                    None => differences.push(serde_json::json!({ "test": test, "outcomes": results })),
                }
            }
        }
        milestone.0 += required;
        milestone.1 += passed;
        items.insert(&entry.item, serde_json::json!({
            "required": required,
            "passed": passed,
            "conflicts": conflicts,
            "complete": required > 0 && passed == required && conflicts.is_empty()
                && evidence.revision.is_some_and(|s| !s.trim().is_empty()) && unknown.is_empty(),
        }));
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
        "items": items,
        "outstanding": outstanding,
        "optional": optional,
        "missing_mappings": unmapped,
        "differences": differences,
        "explained": explained,
        "milestones": milestones,
    })
}

pub fn build() -> serde_json::Value {
    serde_json::json!({
        "program": env!("CARGO_PKG_NAME"),
        "version": env!("CARGO_PKG_VERSION"),
        "revision": utils::build_info::stamped_revision(),
        "optimized": !cfg!(debug_assertions),
    })
}

const PRIVATE: [&str; 8] = [
    "grant", "grants", "token", "secret", "password", "credential", "account", "home",
];

fn local(text: &str) -> bool {
    let t = text.trim();
    t.starts_with('/')
        || t.starts_with("file:")
        || t.starts_with('~')
        || t.as_bytes().get(1..3) == Some(&b":\\"[..])
        || t.contains("/home/")
        || t.contains("/tmp/")
}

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

pub fn sha256(bytes: &[u8]) -> String {
    lince_ailuros_project::session::sha256_hex(bytes)
}

pub(super) fn finish_sha256(hash: Sha256) -> String {
    use std::fmt::Write;
    let mut encoded = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(encoded, "{byte:02x}").expect("writing to a String");
    }
    encoded
}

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

    #[test]
    fn every_item_in_scope_is_mapped_with_its_claims() {
        let (_, items, checked) = read(&root()).expect("the inventory and record read");
        assert!(!items.is_empty(), "the inventory holds items");
        let mut all = checked.problems;
        all.extend(checked.unmapped);
        assert!(all.is_empty(), "{}", all.join("\n"));
    }

    #[test]
    fn every_named_test_has_its_rust_check() {
        let inventory = Inventory::parse(INVENTORY_SOURCE).unwrap();
        let names: BTreeSet<_> = inventory.named_tests.iter().map(String::as_str).collect();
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
        let undecided = serde_json::json!({ "case": "c", "passed": false, "failure": { "reason": "no record" } });
        assert!(reproduce(0, "c", &sha256(b""), &[], &[], &undecided)["first_divergence"].is_null());
    }

    #[test]
    fn the_inventory_preserves_the_independent_requirements_and_trial_catalog() {
        let (_, items, _) = read(&root()).expect("the inventory and record read");
        let inventory = Inventory::parse(INVENTORY_SOURCE).unwrap();
        assert_eq!(inventory.items, items);
        assert_eq!(items.len(), 365);
        assert_eq!(items.iter().map(Item::page).collect::<BTreeSet<_>>().len(), 37);
        assert_eq!(inventory.named_tests.len(), 73);
        assert_eq!(inventory.trials.len(), 32);
        let record: Record = serde_json::from_str(EMBEDDED).unwrap();
        let mut counts = [0; 3];
        for claim in record.items.iter().flat_map(|entry| &entry.claims) {
            match &claim.test {
                Test::Rust { .. } => counts[0] += 1,
                Test::Case(_) => counts[1] += 1,
                Test::Trial(_) => counts[2] += 1,
                Test::Planned(_) => panic!("unimplemented claim"),
            }
        }
        assert_eq!(counts, [1120, 290, 36]);
    }

    #[test]
    fn independent_ids_survive_wording_changes_but_refuse_duplicate_or_missing_items() {
        let mut data: serde_json::Value = serde_json::from_str(INVENTORY_SOURCE).unwrap();
        let first = data["items"][0]["key"].clone();
        data["items"][0]["text"] = "A revised description with a new link.".into();
        let revised = Inventory::parse(&data.to_string()).unwrap();
        assert_eq!(revised.items[0].key, first.as_str().unwrap());
        data["items"][1]["key"] = first;
        assert!(Inventory::parse(&data.to_string()).unwrap_err().contains("duplicate item"));
        data["items"].as_array_mut().unwrap().remove(1);
        assert!(Inventory::parse(&data.to_string()).unwrap_err().contains("365 requirements"));
    }

    #[test]
    #[ignore = "prints skeleton entries for the record; run it by name"]
    fn skeletons_for_unmapped_and_stale_items() {
        let (record, items, _) = read(&root()).expect("the inventory and record read");
        let mapped: BTreeSet<&str> = record.items.iter().map(|e| e.item.as_str()).collect();
        let keys: BTreeSet<&str> = items.iter().map(|i| i.key.as_str()).collect();
        let claim = serde_json::json!({
            "claim": "", "kind": "", "test": { "planned": "" }, "positive": "", "failure": "",
            "expected": "", "independent": "", "units": "", "tolerance": "", "evidence": "",
        });
        let mut skeletons = Vec::new();
        for item in items.iter().filter(|i| !mapped.contains(i.key.as_str())) {
            eprintln!("unmapped {}:{} {}", item.page(), item.line, item.text);
            skeletons.push(serde_json::json!({
                "item": item.key, "record": item.record, "action": "", "module": "", "ui": "",
                "capability": "", "fixture": "", "claims": [claim.clone(), claim.clone()],
            }));
        }
        for entry in record.items.iter().filter(|e| !keys.contains(e.item.as_str())) {
            eprintln!("stale {} ({}): its item ID is absent from the inventory", entry.item, entry.action);
        }
        println!("{:#}", serde_json::Value::Array(skeletons));
    }

    #[test]
    fn every_ailuros_case_and_item_has_an_automated_claim() {
        let cases = crate::driver::suite::bundled().expect("every bundled case reads");
        let names = cases.iter().map(|case| case.name.clone()).collect();
        let (record, _, unmapped) =
            embedded(&names).unwrap_or_else(|errors| panic!("{}", errors.join("\n")));
        assert!(unmapped.is_empty(), "unmapped requirements: {unmapped:?}");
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

    #[test]
    fn the_built_in_record_checks_against_the_bundled_cases() {
        let cases: BTreeSet<String> = crate::driver::suite::bundled()
            .expect("every bundled case reads")
            .into_iter()
            .map(|c| c.name)
            .collect();
        let (record, inventory, unmapped) =
            embedded(&cases).unwrap_or_else(|p| panic!("{}", p.join("\n")));
        let summary = summary(&record, &inventory);
        let claims: usize = record.items.iter().map(|e| e.claims.len()).sum();
        assert_eq!(summary["claims"].as_array().map(Vec::len), Some(claims));
        assert_eq!(summary["items"], serde_json::json!(record.items.len()));
        assert_eq!(summary["inventory"], INVENTORY);
        assert_eq!(summary["archive"], inventory.archive);
        for row in summary["claims"].as_array().unwrap() {
            assert!(row["line"].is_number() && row["page"].is_string());
            assert!(row["inventory_status"].is_string());
            assert_eq!(row["fixture_recipe_sha256"].as_str().unwrap().len(), 64);
            for key in [
                "record", "action", "module", "ui", "capability", "fixture", "claim", "kind",
                "name", "positive", "failure", "expected", "independent", "units", "tolerance",
                "evidence", "limits", "release",
            ] {
                assert!(row[key].as_str().is_some_and(|v| !v.trim().is_empty()), "{key} · {row}");
            }
        }
        assert_eq!(record.items.len() + unmapped.len(), inventory.items.len(), "every item mapped or listed");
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
        assert_eq!(t["items"]["13-circuits.lingua#a"]["required"], 5);
        assert_eq!(t["items"]["13-circuits.lingua#a"]["passed"], 2);
        assert_eq!(t["items"]["13-circuits.lingua#a"]["complete"], false);
        assert_eq!(t["items"]["22-logic.lingua#b"]["complete"], false);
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
        let t = at(Some(&old), &none);
        assert_eq!(row(&t, "process")["stale"], 1);
        assert_eq!(row(&t, "process")["passed"], 0);
        assert_eq!(row(&at(None, &none), "process")["unrun"], 1);
        let logic: BTreeSet<String> = ["logic".to_owned()].into();
        let t = at(Some(&current), &logic);
        assert_eq!(t["counts"]["22-logic"]["calculation"]["blocked"], 1);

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
        assert_eq!(open["items"]["13-circuits.lingua#a"]["complete"], true);
        let unpinned = tally(&passing, &[], &Evidence { revision: None, ..ev });
        assert_eq!(unpinned["items"]["13-circuits.lingua#a"]["complete"], false);
        let mut measured = serde_json::json!({
            "case": "good", "passed": false,
            "paired": {"comparison": {"measurement_complete": true, "state": "repeat"}}
        });
        let report = |cases: &[serde_json::Value]| tally(&passing, &[], &Evidence { cases, ..ev });
        let key = "13-circuits.lingua#a";
        let noise = report(std::slice::from_ref(&measured));
        assert_eq!(noise["outstanding"][0]["status"], "inconclusive");
        measured["paired"]["comparison"]["authoring"] =
            serde_json::json!({"repeated_increases": ["bench-1/undo/elapsed_ns"]});
        let rejected = report(std::slice::from_ref(&measured));
        assert_eq!(rejected["outstanding"][0]["status"], "failed");
        let rerun = report(&[measured, results[0].clone()]);
        assert_eq!(rerun["items"][key]["conflicts"][0], "good");
        assert_eq!(rerun["items"][key]["complete"], false);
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
        assert_eq!(t["items"]["13-circuits.lingua#a"]["conflicts"][0], "good");
        assert_eq!(t["items"]["13-circuits.lingua#a"]["complete"], false);
        assert_eq!(t["milestones"]["commodity"]["closes"], false);
        let mut reasoned = passing;
        reasoned.explained.push(Explained { test: "good".into(), reason: "a flaky clock".into() });
        let t = tally(&reasoned, &[], &ev);
        assert_eq!(t["explained"][0]["reason"], "a flaky clock");
        assert_eq!(t["items"]["13-circuits.lingua#a"]["complete"], true);
        assert_eq!(t["milestones"]["commodity"]["closes"], true);
    }

    #[test]
    fn each_rule_of_the_record_fails_on_its_own() {
        let items = ["Build it. Then measure it.", "Check one thing"]
            .into_iter()
            .enumerate()
            .map(|(n, text)| Item {
                key: format!("Page.lingua#{n}"),
                record: "r_PAGE".into(),
                line: n + 2,
                text: text.into(),
                status: Progress::Coded,
            })
            .collect::<Vec<_>>();
        let cases: BTreeSet<String> = ["good_case".to_owned()].into();
        let records: BTreeSet<String> = ["r_PAGE".to_owned()].into();
        let rust = |_: &str, name: &str| name == "good_fn";
        let modules = |m: &str| m == "crates/x";
        let known = Known {
            cases: &cases,
            rust: &rust,
            trials: &["a bench trial".into()],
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
        let p = problems(parse(vec![entry(&k0, "r_PAGE", vec![
            claim("hardware", r#"{"trial":"bench"}"#)], "")]));
        assert!(p.contains("unknown physical trial"), "{p}");
        let p = problems(parse(vec![entry("Page.lingua#000000000000", "r_PAGE", vec![
            claim("process", r#"{"case":"good_case"}"#)], "")]));
        assert!(p.contains("is not mapped") && p.contains("stale mapping"), "{p}");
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
