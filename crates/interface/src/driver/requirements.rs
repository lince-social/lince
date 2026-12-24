//! The requirements written in the trails' Records, each tied to the one case that checks it
//! (`05am` §2). The suite does not start unless: every document reads; every requirement in them
//! maps to exactly one case of the suite; no mapping names a requirement that has gone from its
//! document, repeats one, or names the wrong Record; and the first case is the mandatory Protein
//! case.
//!
//! **Two documents.** [`SOURCES`] names each one with its text, so a declaration keeps the path it
//! came from and that path travels into the report ([`report`]). Both are tied: `Lince.lingua`
//! states three requirements, and `Ailuros.lingua` ([`AILUROS_RECORDS`], Record
//! [`AILUROS_RECORD`]) states five. Its uid was minted by `lingua uids --write`, which is the only
//! thing that may assign one — a uid is derived from the whole source, so it is written once and
//! then carried, and a later edit of the document never moves it.
//!
//! [`PROPOSED`] is empty and stays as the seam for the next document whose Record has no uid yet:
//! a requirement listed there is reported `proposed` rather than `tied`, its case carries no
//! `covers` line, and [`activate_proposed`] names exactly what is missing. A partial journey is
//! never credited to a full requirement, so the switch is always one change: the rows move into
//! [`MAPPINGS`] with their assigned uid and the `covers` lines appear together.
//!
//! **Journeys.** A tied case may be only the first part of what its requirement asks
//! ([`JOURNEYS`]): the project's round trip saves, and the case after it reopens in a new process.
//! A selection that holds the first part without the rest after it does not start, and the report
//! credits a requirement only when every case of its journey ran in order and passed.

use std::collections::BTreeMap;
use std::path::Path;

use super::case::Case;

const SOURCE_PATH: &str = lingua::LINCE_RECORDS;
const SOURCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/Lince.lingua"
));

/// The Ailuros Record: the document stating the five requirements of the engineering trail.
pub const AILUROS_RECORDS: &str = "institute/trails/final/ailuros/Ailuros.lingua";
const AILUROS_SOURCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/Ailuros.lingua"
));

/// Every document whose Records state requirements, with its text: a declaration keeps the path it
/// was read from, so a report names the document as well as the requirement.
pub const SOURCES: &[(&str, &str)] = &[(SOURCE_PATH, SOURCE), (AILUROS_RECORDS, AILUROS_SOURCE)];

/// What `lingua` says of a Record that states a requirement without a stable UID: the document is
/// written, the identity it would be tied under is not assigned yet.
#[cfg(test)]
const WITHOUT_UID: &str = "needs a stable Record UID";

/// The case every selection of the suite runs first.
pub const MANDATORY: &str = "protein_area_filter_visible_and_selectable";

/// Requirement id, the Record that states it, the case that checks it.
const MAPPINGS: &[(&str, &str, &str)] = &[
    (
        "protein-readable-text",
        "r_04PESBG43ASBNW30QDN8KQPARV",
        MANDATORY,
    ),
    (
        "protein-laboratory",
        "r_04PESBG43ASBNW30QDN8KQPARV",
        MANDATORY,
    ),
    (
        "edit-panel-geometry",
        "r_5FH4XFDNTBBBYKZNZG3GP2M7VM",
        "edit_panel_usable_bounds",
    ),
    (
        "ailuros-project-format",
        AILUROS_RECORD,
        "ailuros_project_round_trip",
    ),
    (
        "ailuros-native-bench",
        AILUROS_RECORD,
        "ailuros_native_bench",
    ),
    (
        "ailuros-component-behavior",
        AILUROS_RECORD,
        "ailuros_component_behavior",
    ),
    (
        "ailuros-simulation-detail",
        AILUROS_RECORD,
        "ailuros_simulation_detail",
    ),
    (
        "ailuros-independence",
        AILUROS_RECORD,
        "ailuros_independent_build",
    ),
];

/// A tied case that is only the first part of its journey, then the cases that finish it, in the
/// order they run. `ailuros_project_round_trip` saves the project and `ailuros_project_reopen`
/// reopens it in a process of its own: [ailuros-project-format] asks for both, so the first half
/// alone is a partial journey. The bench, unfamiliar part, lamp checkpoint and local replacement
/// also need the offline recipient. A selection that omits a recipient or runs it out of order
/// is refused before it starts ([`tie`]). Credit needs both cases to pass in order ([`report`]).
const JOURNEYS: &[(&str, &[&str])] = &[
    ("ailuros_project_round_trip", &["ailuros_project_reopen"]),
    ("ailuros_native_bench", &["ailuros_native_bench_reopen"]),
    ("ailuros_component_behavior", &["ailuros_component_behavior_reopen"]),
    ("ailuros_simulation_detail", &["ailuros_simulation_detail_reopen"]),
    ("ailuros_independent_build", &["ailuros_independent_build_reopen"]),
];

/// The cases that check a requirement tied to `case`, in the order they must run: the case itself,
/// then the rest of its journey.
fn journey(case: &str) -> Vec<&str> {
    let mut path = vec![case];
    if let Some((_, rest)) = JOURNEYS.iter().find(|(head, _)| *head == case) {
        path.extend(rest.iter().copied());
    }
    path
}

/// Whether a run credits a tie: every case of its journey ran, in its order, and passed. A first
/// half that passed on its own credits nothing, and so does a selection that ran none of them.
fn credited(path: &[&str], ran: &[serde_json::Value]) -> bool {
    let mut from = 0;
    path.iter().all(|case| {
        let at = ran[from..]
            .iter()
            .position(|r| r["case"].as_str() == Some(*case));
        match at {
            Some(i) if ran[from + i]["passed"].as_bool() == Some(true)
                && super::verification::missing_observation(&ran[from + i]).is_none() =>
            {
                from += i + 1;
                true
            }
            _ => false,
        }
    })
}

/// The Record of `Ailuros.lingua`, assigned through `lingua uids --write`. Its five requirements
/// are tied above; a uid depends on the whole source, so it is minted once and then carried.
const AILUROS_RECORD: &str = "r_3GWVNS7CR7DSMGT4NQ26GKJ8D3";

/// The ties waiting for a Record UID: requirement id, the Record that states it (empty while the
/// UID is unassigned) and the case that will check it.
///
/// Empty today — every tie is assigned. It stays as the seam for the next document whose Record
/// has no uid yet. A row here is **not** in [`MAPPINGS`] on purpose: a mapping with an empty or
/// wrong Record UID is refused before a selection executes ([`tie`]), and a case carries no
/// `covers` line for a proposed id, so passing it credits nothing to the requirement.
const PROPOSED: &[(&str, &str, &str)] = &[];

/// What a requirement is, for the tie's check: its id, its Record, its line and the document it
/// was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    pub id: String,
    pub record_uid: String,
    pub line: usize,
    pub source: &'static str,
}

/// A tie that is written and waiting for its Record UID, with where its document states it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposed {
    pub id: &'static str,
    /// Empty until Lingua assigns the Record's UID.
    pub record_uid: &'static str,
    pub case: &'static str,
    pub source: &'static str,
    /// The line of the document that states it, when it can be found there.
    pub line: Option<usize>,
}

/// Whether a document's requirements are all proposed: its ties are written in [`PROPOSED`] and
/// none of them is in [`MAPPINGS`], so nothing a selection checks depends on it and a failure to
/// read it may not stop one. [`activate_proposed`] reports that failure instead.
fn proposed_source(path: &str) -> bool {
    PROPOSED
        .iter()
        .any(|(id, _, _)| !MAPPINGS.iter().any(|(mapped, _, _)| mapped == id))
        && path == AILUROS_RECORDS
}

/// The requirements the documents declare, each with the document it came from.
///
/// The document whose ties are still proposed declares nothing here, read or unread: while its
/// Record has no stable UID `lingua` cannot name it, and none of the five is tied, so a selection
/// may start without them. Every failure to read a tied document stops the suite, as it always
/// did.
pub fn declared() -> Result<Vec<Declared>, String> {
    let mut all: Vec<Declared> = Vec::new();
    for (path, text) in SOURCES {
        if proposed_source(path) {
            continue;
        }
        let found =
            lingua::requirements::discover(Path::new(path), text).map_err(|e| e.to_string())?;
        all.extend(found.into_iter().map(|r| Declared {
            id: r.id,
            record_uid: r.record_uid,
            line: r.line,
            source: path,
        }));
    }
    Ok(all)
}

/// The ties written and waiting for their Record UID, with the line of their document.
pub fn proposed() -> Vec<Proposed> {
    PROPOSED
        .iter()
        .map(|(id, record_uid, case)| Proposed {
            id,
            record_uid,
            case,
            source: AILUROS_RECORDS,
            line: stated_at(AILUROS_SOURCE, id),
        })
        .collect()
}

/// The line of `source` that states requirement `id` (`|> [id] …`).
fn stated_at(source: &str, id: &str) -> Option<usize> {
    let marker = format!("[{id}]");
    source.lines().enumerate().find_map(|(i, line)| {
        let line = line.trim_start();
        (line.starts_with("|>") && line.contains(&marker)).then_some(i + 1)
    })
}

/// Why a proposed tie cannot be tied yet, naming what is missing; `Ok(())` once every one of them
/// has its Record UID and its document declares it under that UID — which is the state today,
/// [`PROPOSED`] being empty.
///
/// The moment Lingua assigns a UID this is one table edit: put the [`PROPOSED`] rows in
/// [`MAPPINGS`] with the assigned UID and add each case's `covers` line in the same change.
#[cfg(test)]
pub fn activate_proposed() -> Result<(), String> {
    if let Some((id, _, case)) = PROPOSED.iter().find(|(_, uid, _)| uid.is_empty()) {
        return Err(format!(
            "{AILUROS_RECORDS}: [{id}] has no stable Record UID, so {case} may not say it covers it: assign the Record's UID through Lingua, then move the five proposed rows into the mappings and add their covers lines together"
        ));
    }
    // Every proposed row has a UID now: the document itself must read, and read with those UIDs.
    let mut found = Vec::new();
    for (path, text) in SOURCES {
        let read = lingua::requirements::discover(Path::new(path), text).map_err(|e| {
            if e.message.contains(WITHOUT_UID) {
                format!("{e}: assign it through Lingua before the five ties are activated")
            } else {
                e.to_string()
            }
        })?;
        found.extend(read.into_iter().map(|r| Declared {
            id: r.id,
            record_uid: r.record_uid,
            line: r.line,
            source: path,
        }));
    }
    for (id, record, case) in PROPOSED {
        match found.iter().find(|d| d.id == *id) {
            None => {
                return Err(format!(
                    "{AILUROS_RECORDS}: [{id}] is not declared any more, so {case} has nothing to cover"
                ));
            }
            Some(d) if d.record_uid != *record => {
                return Err(format!(
                    "{}:{}: [{id}] belongs to {}, expected {record}",
                    d.source, d.line, d.record_uid
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Each case's requirements (by the case's name), or why the suite may not start.
pub fn tie(
    declared: &[Declared],
    cases: &[Case],
) -> Result<BTreeMap<String, Vec<serde_json::Value>>, String> {
    tie_with(MAPPINGS, declared, cases)
}

/// [`tie`] over a given table of mappings, so each refusal has a test of its own.
fn tie_with(
    mappings: &[(&str, &str, &str)],
    declared: &[Declared],
    cases: &[Case],
) -> Result<BTreeMap<String, Vec<serde_json::Value>>, String> {
    if cases.first().is_none_or(|c| c.name != MANDATORY) {
        return Err("The mandatory Protein Add filter case must run first".into());
    }
    // A duplicate or an unassigned Record stops the selection before any case runs: a requirement
    // tied twice, or tied to a Record that has no UID, is no tie at all.
    for (i, (id, record, case)) in mappings.iter().enumerate() {
        if let Some((other, _, _)) = mappings[..i].iter().find(|(seen, _, _)| seen == id) {
            return Err(format!(
                "Two Laboratory mappings name [{other}], which must be tied to exactly one case"
            ));
        }
        if record.is_empty() {
            return Err(format!(
                "[{id}] has no Record UID, so {case} may not be tied to it: see the proposed ties"
            ));
        }
    }
    for (head, _) in JOURNEYS {
        if !mappings.iter().any(|(_, _, case)| case == head) {
            return Err(format!(
                "Stale Laboratory journey: no mapping ties a requirement to {head}"
            ));
        }
    }
    for (i, d) in declared.iter().enumerate() {
        if let Some(other) = declared[..i].iter().find(|seen| seen.id == d.id) {
            return Err(format!(
                "{}:{}: [{}] is declared again, after {}:{}",
                d.source, d.line, d.id, other.source, other.line
            ));
        }
    }
    let mut rules: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    for d in declared {
        let (source, id, line) = (d.source, &d.id, d.line);
        let (_, mapped_record, case) = mappings
            .iter()
            .find(|(mapped, _, _)| *mapped == id)
            .ok_or_else(|| format!("{source}:{line}: no Laboratory case maps to [{id}]"))?;
        if *mapped_record != d.record_uid {
            return Err(format!(
                "{source}:{line}: [{id}] belongs to {}, expected {mapped_record}",
                d.record_uid
            ));
        }
        let mut matching = cases.iter().filter(|c| c.name == *case);
        let matched = matching
            .next()
            .filter(|_| matching.next().is_none())
            .ok_or_else(|| {
                format!("[{id}] requires exactly one selected Laboratory case named {case}")
            })?;
        if !matched.covers.iter().any(|c| c == id) {
            return Err(format!(
                "{}: the case does not say it covers [{id}]",
                matched.path
            ));
        }
        // A journey's later cases run once each, after the one before, in this selection: a
        // partial journey is never offered as the whole requirement.
        let path = journey(case);
        let mut last = cases
            .iter()
            .position(|c| c.name == *case)
            .unwrap_or_default();
        for (step, next) in path.iter().enumerate().skip(1) {
            let at: Vec<usize> = cases
                .iter()
                .enumerate()
                .filter(|(_, c)| c.name == *next)
                .map(|(i, _)| i)
                .collect();
            match at[..] {
                [i] if i > last => last = i,
                _ => {
                    return Err(format!(
                        "[{id}] is checked by {}: {next} must run exactly once, after {}, in the \
                         same selection",
                        path.join(" then "),
                        path[step - 1]
                    ));
                }
            }
        }
        // What any case of the journey says it does not establish: a pass credits nothing then.
        let open: Vec<&String> = cases
            .iter()
            .filter(|c| path.contains(&c.name.as_str()))
            .flat_map(|c| &c.open)
            .collect();
        rules.entry(matched.name.clone()).or_default().push(serde_json::json!({
            "source": source,
            "id": id,
            "record_uid": d.record_uid,
            "line": line,
            "journey": path,
            "open": open,
        }));
    }
    for (id, _, _) in mappings {
        if !declared.iter().any(|d| d.id == *id) {
            return Err(format!("Stale Laboratory mapping for [{id}]"));
        }
    }
    for case in cases {
        if let Some(id) = case.covers.iter().find(|id| {
            !mappings
                .iter()
                .any(|(mapped, _, c)| mapped == *id && *c == case.name)
        }) {
            return Err(format!(
                "{}: the case covers [{id}], which no mapping ties to it",
                case.path
            ));
        }
    }
    Ok(rules)
}

/// Every requirement the run knows of, tied and proposed alike: its document, its id, its Record,
/// its line, the case that checks it, the journey of cases it needs and which of the two it is.
/// `ran` is the cases' results in the order they ran (empty when nothing ran): a tie is
/// `credited` only when its whole journey is there, in order, and passed ([`credited`]). A reader
/// sees at a glance what is credited and what is only written down.
pub fn report(
    rules: &BTreeMap<String, Vec<serde_json::Value>>,
    ran: &[serde_json::Value],
) -> serde_json::Value {
    let mut out: Vec<serde_json::Value> = Vec::new();
    for (case, tied) in rules {
        for rule in tied {
            let path: Vec<&str> = rule["journey"]
                .as_array()
                .map(|p| p.iter().filter_map(serde_json::Value::as_str).collect())
                .unwrap_or_else(|| vec![case.as_str()]);
            // A journey that says what it does not establish is partial: never credited.
            let partial = rule["open"].as_array().is_some_and(|o| !o.is_empty());
            let whole = !partial && credited(&path, ran);
            out.push(serde_json::json!({
                "source": rule.get("source"),
                "id": rule.get("id"),
                "record_uid": rule.get("record_uid"),
                "line": rule.get("line"),
                "case": case,
                "journey": path,
                "open": rule.get("open"),
                "credited": whole,
                "state": "tied",
            }));
        }
    }
    for p in proposed() {
        out.push(serde_json::json!({
            "source": p.source,
            "id": p.id,
            "record_uid": p.record_uid,
            "line": p.line,
            "case": p.case,
            "credited": false,
            "state": "proposed",
        }));
    }
    out.sort_by(|a, b| {
        (a["state"].as_str(), a["id"].as_str()).cmp(&(b["state"].as_str(), b["id"].as_str()))
    });
    serde_json::json!(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(name: &str, covers: &[&str]) -> Case {
        let mut c =
            super::super::case::parse(&format!("{name}.case"), "key Tab\n").expect("a case");
        c.name = name.into();
        c.covers = covers.iter().map(|s| s.to_string()).collect();
        c
    }

    fn at(id: &str, record: &str, line: usize) -> Declared {
        Declared {
            id: id.into(),
            record_uid: record.into(),
            line,
            source: SOURCE_PATH,
        }
    }

    /// The document that states a requirement of `record`.
    fn stated_in(record: &str) -> &'static str {
        if record == AILUROS_RECORD {
            AILUROS_RECORDS
        } else {
            SOURCE_PATH
        }
    }

    fn declared_now() -> Vec<Declared> {
        MAPPINGS
            .iter()
            .map(|(id, record, _)| Declared {
                source: stated_in(record),
                ..at(id, record, 1)
            })
            .collect()
    }

    /// Every case a mapping names, each claiming exactly its own requirements, the mandatory one
    /// first.
    fn tied_cases() -> Vec<Case> {
        let mut cases = vec![
            case(MANDATORY, &["protein-laboratory", "protein-readable-text"]),
            case("edit_panel_usable_bounds", &["edit-panel-geometry"]),
        ];
        for (id, record, name) in MAPPINGS {
            if *record == AILUROS_RECORD {
                cases.push(case(name, &[id]));
                for next in &journey(name)[1..] {
                    cases.push(case(next, &[]));
                }
            }
        }
        cases
    }

    #[test]
    fn the_first_protein_case_and_edit_geometry_cover_the_rules() {
        let cases = tied_cases();
        let rules = tie(&declared_now(), &cases).expect("the suite may start");
        assert_eq!(rules[MANDATORY].len(), 2);
        assert_eq!(rules["edit_panel_usable_bounds"].len(), 1);
        assert_eq!(
            rules[MANDATORY][0]["source"],
            serde_json::json!(SOURCE_PATH)
        );
        let mut swapped = cases.clone();
        swapped.swap(0, 1);
        assert_eq!(
            tie(&declared_now(), &swapped).expect_err("the mandatory case is first"),
            "The mandatory Protein Add filter case must run first"
        );
    }

    #[test]
    fn stale_mappings_and_unmapped_requirements_stop_the_suite() {
        let cases = tied_cases();
        let mut more = declared_now();
        more.push(at("new-rule", "r_X", 9));
        assert!(
            tie(&more, &cases)
                .expect_err("an unmapped requirement")
                .contains("no Laboratory case maps to [new-rule]")
        );
        let fewer: Vec<Declared> = declared_now()
            .into_iter()
            .filter(|d| d.id != "edit-panel-geometry")
            .collect();
        assert!(
            tie(&fewer, &cases)
                .expect_err("a stale mapping")
                .contains("Stale Laboratory mapping for [edit-panel-geometry]")
        );
        assert!(
            tie(&declared_now(), &cases[..1])
                .expect_err("a requirement without its case")
                .contains("exactly one selected Laboratory case")
        );
    }

    #[test]
    fn a_duplicate_declaration_or_mapping_and_a_wrong_record_stop_the_suite() {
        let cases = tied_cases();
        // The same requirement declared by two documents: neither tie is the tie.
        let mut twice = declared_now();
        twice.push(Declared {
            id: "edit-panel-geometry".into(),
            record_uid: "r_5FH4XFDNTBBBYKZNZG3GP2M7VM".into(),
            line: 12,
            source: AILUROS_RECORDS,
        });
        let e = tie(&twice, &cases).expect_err("a duplicate declaration");
        assert!(
            e.contains("[edit-panel-geometry] is declared again") && e.contains(AILUROS_RECORDS),
            "{e}"
        );
        // Two mappings naming one requirement.
        let doubled = [
            MAPPINGS[0],
            MAPPINGS[1],
            MAPPINGS[2],
            (
                "edit-panel-geometry",
                "r_5FH4XFDNTBBBYKZNZG3GP2M7VM",
                MANDATORY,
            ),
        ];
        let e = tie_with(&doubled, &declared_now(), &cases).expect_err("a duplicate mapping");
        assert!(
            e.contains("Two Laboratory mappings name [edit-panel-geometry]"),
            "{e}"
        );
        // A mapping whose Record is not the one the document states.
        let e = tie(
            &[
                at("protein-readable-text", "r_04PESBG43ASBNW30QDN8KQPARV", 1),
                at("protein-laboratory", "r_04PESBG43ASBNW30QDN8KQPARV", 2),
                at("edit-panel-geometry", "r_ELSEWHERE", 3),
            ],
            &cases,
        )
        .expect_err("a wrong Record");
        assert!(
            e.contains("[edit-panel-geometry] belongs to r_ELSEWHERE"),
            "{e}"
        );
        // A row whose Record has no uid: refused before any case runs. The five Ailuros ties are
        // assigned now, so this is the seam itself, exercised with a synthetic row.
        let unassigned = [
            MAPPINGS[0],
            MAPPINGS[1],
            MAPPINGS[2],
            ("ailuros-native-bench", "", "ailuros_native_bench"),
        ];
        let e = tie_with(&unassigned, &declared_now(), &cases).expect_err("an unassigned Record");
        assert!(
            e.contains("[ailuros-native-bench] has no Record UID"),
            "{e}"
        );
    }

    #[test]
    fn a_case_may_not_claim_a_requirement_no_mapping_ties_to_it() {
        let mut cases = tied_cases();
        cases[1] = case(
            "edit_panel_usable_bounds",
            &["edit-panel-geometry", "ailuros-native-bench"],
        );
        let e = tie(&declared_now(), &cases).expect_err("a claimed requirement");
        assert!(
            e.contains("the case covers [ailuros-native-bench], which no mapping ties to it"),
            "{e}"
        );
    }

    #[test]
    fn the_bundled_documents_declare_what_the_mappings_name() {
        let found = declared().expect("every document reads");
        for (id, record, _) in MAPPINGS {
            assert!(found.iter().any(|d| d.id == *id), "[{id}] is in a document");
            // Each requirement is read from the document whose Record states it, exactly once.
            let sources: Vec<&str> = found
                .iter()
                .filter(|d| d.id == *id)
                .map(|d| d.source)
                .collect();
            assert_eq!(sources, [stated_in(record)], "[{id}]");
        }
    }

    #[test]
    fn the_five_ailuros_ties_are_tied_to_the_record_that_states_them() {
        // The Record's uid was minted by `lingua uids --write`; the five moved into the mappings
        // and their cases gained `covers` in the same change, so nothing is proposed any more.
        assert!(
            PROPOSED.is_empty(),
            "the seam is empty: every tie is assigned"
        );
        assert!(proposed().is_empty());
        activate_proposed().expect("every tie has its Record uid and every document reads");

        let found = declared().expect("every document reads");
        let five = [
            "ailuros-project-format",
            "ailuros-native-bench",
            "ailuros-component-behavior",
            "ailuros-simulation-detail",
            "ailuros-independence",
        ];
        for id in five {
            let declared = found
                .iter()
                .find(|d| d.id == id)
                .unwrap_or_else(|| panic!("{AILUROS_RECORDS} states [{id}]"));
            assert_eq!(declared.source, AILUROS_RECORDS);
            assert_eq!(declared.record_uid, AILUROS_RECORD);
            let (_, record, _) = MAPPINGS
                .iter()
                .find(|(mapped, _, _)| *mapped == id)
                .unwrap_or_else(|| panic!("[{id}] is tied"));
            assert_eq!(*record, AILUROS_RECORD, "[{id}] names its own Record");
        }
        // Three from `Lince.lingua` and five from `Ailuros.lingua`, every one tied.
        let rules = tie(&declared_now(), &tied_cases()).expect("the suite may start");
        let report = report(&rules, &[]);
        let rows = report.as_array().expect("the requirements");
        assert_eq!(rows.len(), 8);
        let states: Vec<&str> = rows.iter().filter_map(|r| r["state"].as_str()).collect();
        assert_eq!(states.iter().filter(|s| **s == "tied").count(), 8);
        assert_eq!(states.iter().filter(|s| **s == "proposed").count(), 0);
        for row in rows {
            assert!(row["source"].is_string() && row["case"].is_string());
            assert_ne!(row["record_uid"], serde_json::json!(""));
        }
    }

    #[test]
    fn a_partial_journey_is_refused_before_the_selection_and_never_credited() {
        let cases = tied_cases();
        let head = "ailuros_project_round_trip";
        let rest = "ailuros_project_reopen";
        let at_case = |name: &str| cases.iter().position(|c| c.name == name).expect("a case");
        let refused = "[ailuros-project-format] is checked by ailuros_project_round_trip then \
                       ailuros_project_reopen: ailuros_project_reopen must run exactly once, after \
                       ailuros_project_round_trip, in the same selection";
        // The first half without the second: refused before any case runs.
        let mut half = cases.clone();
        half.remove(at_case(rest));
        assert_eq!(tie(&declared_now(), &half).expect_err("half a journey"), refused);
        // The second half before the first, and the second half twice.
        let mut reversed = cases.clone();
        reversed.swap(at_case(head), at_case(rest));
        assert_eq!(tie(&declared_now(), &reversed).expect_err("out of order"), refused);
        let mut twice = cases.clone();
        twice.push(case(rest, &[]));
        assert_eq!(tie(&declared_now(), &twice).expect_err("run twice"), refused);

        // The whole journey selected: the tie keeps its document, Record and journey.
        let rules = tie(&declared_now(), &cases).expect("the suite may start");
        let ran = |results: &[(&str, bool)]| -> Vec<serde_json::Value> {
            results
                .iter()
                .map(|(case, passed)| serde_json::json!({ "case": case, "passed": passed }))
                .collect()
        };
        let row = |results: &[(&str, bool)], id: &str| -> serde_json::Value {
            let listed = report(&rules, &ran(results));
            let rows = listed.as_array().expect("the requirements").clone();
            rows.into_iter()
                .find(|r| r["id"] == serde_json::json!(id))
                .unwrap_or_else(|| panic!("[{id}] is reported"))
        };
        let format = row(&[], "ailuros-project-format");
        assert_eq!(format["source"], serde_json::json!(AILUROS_RECORDS));
        assert_eq!(format["record_uid"], serde_json::json!(AILUROS_RECORD));
        assert_eq!(format["journey"], serde_json::json!([head, rest]));
        assert_eq!(format["credited"], serde_json::json!(false), "nothing ran");
        // The first half passed alone, the second failed, or they ran out of order: no credit.
        for results in [
            &[(head, true)][..],
            &[(head, true), (rest, false)][..],
            &[(head, false), (rest, true)][..],
            &[(rest, true), (head, true)][..],
        ] {
            let format = row(results, "ailuros-project-format");
            assert_eq!(format["credited"], serde_json::json!(false), "{results:?}");
        }
        let mut skipped = ran(&[(head, true), (rest, true)]);
        skipped[0]["steps"] = serde_json::json!([{"detail":{"skipped":"no picture"}}]);
        assert!(!credited(&[head, rest], &skipped));
        // Both halves, in order, passed: the requirement is credited, even with cases between.
        let whole = [(head, true), ("ailuros_native_bench", false), (rest, true)];
        let format = row(&whole, "ailuros-project-format");
        assert_eq!(format["credited"], serde_json::json!(true));
        let bench = "ailuros_native_bench";
        let reopen = "ailuros_native_bench_reopen";
        for (results, expected) in [
            (&[(bench, true)][..], false),
            (&[(reopen, true), (bench, true)][..], false),
            (&[(bench, true), (reopen, false)][..], false),
            (&[(bench, false), (reopen, true)][..], false),
            (&[(bench, true), (reopen, true)][..], true),
        ] {
            let entry = row(results, "ailuros-native-bench");
            assert_eq!(entry["journey"], serde_json::json!([bench, reopen]));
            assert_eq!(entry["credited"], serde_json::json!(expected), "{results:?}");
        }

        // The other three producers also have a separate offline proof.
        for (id, first, reopen) in [
            ("ailuros-component-behavior", "ailuros_component_behavior", "ailuros_component_behavior_reopen"),
            ("ailuros-simulation-detail", "ailuros_simulation_detail", "ailuros_simulation_detail_reopen"),
            ("ailuros-independence", "ailuros_independent_build", "ailuros_independent_build_reopen"),
        ] {
            let mut partial = tied_cases();
            partial.retain(|case| case.name != reopen);
            assert!(tie(&declared_now(), &partial).unwrap_err().contains(reopen));
            for (results, expected) in [
                (&whole[..], false),
                (&[(first, false)][..], false),
                (&[(first, true)][..], false),
                (&[(reopen, true), (first, true)][..], false),
                (&[(first, true), (reopen, false)][..], false),
                (&[(first, false), (reopen, true)][..], false),
                (&[(first, true), (reopen, true)][..], true),
            ] {
                let entry = row(results, id);
                assert_eq!(entry["journey"], serde_json::json!([first, reopen]));
                assert_eq!(entry["credited"], serde_json::json!(expected), "{id}: {results:?}");
            }
        }
    }

    #[test]
    fn a_case_that_states_what_it_does_not_establish_credits_nothing() {
        let mut cases = tied_cases();
        let detail = cases
            .iter()
            .position(|c| c.name == "ailuros_simulation_detail")
            .expect("the case");
        cases[detail].open = vec!["the reopen in a new process".into()];
        let rules = tie(&declared_now(), &cases).expect("a partial case still runs");
        let ran = [
            serde_json::json!({ "case": "ailuros_simulation_detail", "passed": true }),
            serde_json::json!({ "case": "ailuros_simulation_detail_reopen", "passed": true }),
        ];
        let listed = report(&rules, &ran);
        let row = listed
            .as_array()
            .and_then(|r| r.iter().find(|r| r["id"] == "ailuros-simulation-detail"))
            .expect("reported")
            .clone();
        assert_eq!(row["open"], serde_json::json!(["the reopen in a new process"]));
        assert_eq!(row["credited"], serde_json::json!(false), "a partial journey");
        // The same pass with nothing left open is credited.
        cases[detail].open.clear();
        let rules = tie(&declared_now(), &cases).expect("the suite may start");
        let listed = report(&rules, &ran);
        let row = listed
            .as_array()
            .and_then(|r| r.iter().find(|r| r["id"] == "ailuros-simulation-detail"))
            .expect("reported")
            .clone();
        assert_eq!(row["credited"], serde_json::json!(true));
        // An open part on the second half of a journey leaves the first half's tie uncredited.
        let reopen = cases
            .iter()
            .position(|c| c.name == "ailuros_project_reopen")
            .expect("the case");
        cases[reopen].open = vec!["the board".into()];
        let rules = tie(&declared_now(), &cases).expect("the suite may start");
        let ran = [
            serde_json::json!({ "case": "ailuros_project_round_trip", "passed": true }),
            serde_json::json!({ "case": "ailuros_project_reopen", "passed": true }),
        ];
        let listed = report(&rules, &ran);
        let row = listed
            .as_array()
            .and_then(|r| r.iter().find(|r| r["id"] == "ailuros-project-format"))
            .expect("reported")
            .clone();
        assert_eq!(row["credited"], serde_json::json!(false));
    }
}
