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
//! - **In scope.** The record's `scope` names the pages it answers for. Every item of those pages
//!   is mapped, and nothing outside them is. A page joins the scope when its owner maps it.
//!
//! [`check`] returns every problem. The test reads the real trail and the real record, so a
//! missing field, an unknown test or an unmapped item fails it.

use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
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
    pub scope: Vec<String>,
    pub items: Vec<Entry>,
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

/// Every problem of `record` against the trail's `items`.
pub fn check(record: &Record, items: &[Item], known: &Known) -> Vec<String> {
    let mut problems = Vec::new();
    let scoped: Vec<&Item> = items
        .iter()
        .filter(|i| record.scope.contains(&i.page))
        .collect();
    let mut mapped: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &record.items {
        *mapped.entry(entry.item.as_str()).or_default() += 1;
    }
    for item in &scoped {
        match mapped.get(item.key.as_str()) {
            None => problems.push(format!(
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
    problems
}

fn short(text: &str) -> String {
    text.chars().take(80).collect()
}

/// The repository's trail, record and the names its tests resolve against.
#[cfg(test)]
pub fn read(root: &Path) -> Result<(Record, Vec<Item>, Vec<String>), String> {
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
    let problems = check(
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
    Ok((record, items_all, problems))
}

/// The record and the pages in its scope, built into the program, so the installed driver checks
/// the same mapping the repository's test does.
const EMBEDDED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/verification/ailuros.json"
));
const PAGES: &[(&str, &str)] = &[
    ("Ailuros.lingua", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/trails/ailuros/Ailuros.lingua"))),
    ("Authoring.lingua", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/trails/ailuros/Authoring.lingua"))),
    ("Commodity.lingua", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/trails/ailuros/Commodity.lingua"))),
    ("Custom.lingua", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/trails/ailuros/Custom.lingua"))),
    ("Performance.lingua", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/trails/ailuros/Performance.lingua"))),
    ("Verification.lingua", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/trails/ailuros/Verification.lingua"))),
];
const TRIALS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/ailuros/Trials.lingua"
));

/// The built-in record checked against the built-in pages and the bundled `cases`, before the
/// `ailuros` selection starts. Rust test names, modules and `limits` Records are checked by
/// [`read`] in the repository's test, where those files are at hand.
pub fn embedded(cases: &BTreeSet<String>) -> Result<Record, Vec<String>> {
    let record: Record =
        serde_json::from_str(EMBEDDED).map_err(|e| vec![format!("{RECORD}: {e}")])?;
    let items: Vec<Item> = PAGES
        .iter()
        .flat_map(|(page, source)| items(page, source))
        .collect();
    let missing: Vec<String> = record
        .scope
        .iter()
        .filter(|page| !PAGES.iter().any(|(p, _)| *p == page.as_str()))
        .map(|page| format!("{page} is in the scope and not built into the driver"))
        .collect();
    if !missing.is_empty() {
        return Err(missing);
    }
    let anything = |_: &str, _: &str| true;
    let any_module = |_: &str| true;
    let problems = check(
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
    if problems.is_empty() {
        Ok(record)
    } else {
        Err(problems)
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
            let (how, name) = match &claim.test {
                Test::Case(n) => ("case", n.clone()),
                Test::Rust { file, name } => ("rust", format!("{file}::{name}")),
                Test::Trial(t) => ("trial", t.clone()),
                Test::Planned(n) => ("planned", n.clone()),
            };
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
        "scope": record.scope,
        "items": record.items.len(),
        "kinds": kinds,
        "tests": tests,
        "claims": claims,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// The real trail against the real record: every item of every page in scope mapped, every
    /// field stated, every test found, and no stale mapping.
    #[test]
    fn every_item_in_scope_is_mapped_with_its_claims() {
        let (record, items, problems) = read(&root()).expect("the trail and record read");
        assert!(!record.scope.is_empty(), "a scope is named");
        assert!(
            items.iter().any(|i| record.scope.contains(&i.page)),
            "the scope names pages that hold items"
        );
        assert!(problems.is_empty(), "{}", problems.join("\n"));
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
        let record = embedded(&cases).unwrap_or_else(|p| panic!("{}", p.join("\n")));
        let summary = summary(&record);
        let claims: usize = record.items.iter().map(|e| e.claims.len()).sum();
        assert_eq!(summary["claims"].as_array().map(Vec::len), Some(claims));
        assert_eq!(summary["items"], serde_json::json!(record.items.len()));
        // Without its cases, every claim a case checks is refused by name.
        let none = BTreeSet::new();
        let refused = embedded(&none).expect_err("no case is bundled");
        assert!(refused.iter().any(|p| p.contains("no bundled case is named ailuros_commodity")));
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
                r#"{{"scope":["{page}"],"items":[{}]}}"#,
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
        assert_eq!(check(&good, &items, &known), Vec::<String>::new());

        let problems = |r: Record| check(&r, &items, &known).join("\n");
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
