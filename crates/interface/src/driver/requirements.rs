use std::collections::BTreeMap;
use std::path::Path;

use super::case::Case;

const SOURCE_PATH: &str = lingua::LINCE_RECORDS;
const SOURCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/Lince.lingua"
));

pub const AILUROS_RECORDS: &str = "institute/trails/reference/ailuros/Ailuros.lingua";
const AILUROS_SOURCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/reference/ailuros/Ailuros.lingua"
));

pub const SOURCES: &[(&str, &str)] = &[(SOURCE_PATH, SOURCE), (AILUROS_RECORDS, AILUROS_SOURCE)];

#[cfg(test)]
const WITHOUT_UID: &str = "needs a stable Record UID";

pub const MANDATORY: &str = "protein_area_filter_visible_and_selectable";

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

const JOURNEYS: &[(&str, &[&str])] = &[
    ("ailuros_project_round_trip", &["ailuros_project_reopen"]),
    ("ailuros_native_bench", &["ailuros_native_bench_reopen"]),
    ("ailuros_component_behavior", &["ailuros_component_behavior_reopen"]),
    ("ailuros_simulation_detail", &["ailuros_simulation_detail_reopen"]),
    ("ailuros_independent_build", &["ailuros_independent_build_reopen"]),
];

fn journey(case: &str) -> Vec<&str> {
    let mut path = vec![case];
    if let Some((_, rest)) = JOURNEYS.iter().find(|(head, _)| *head == case) {
        path.extend(rest.iter().copied());
    }
    path
}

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

const AILUROS_RECORD: &str = "r_3GWVNS7CR7DSMGT4NQ26GKJ8D3";

const PROPOSED: &[(&str, &str, &str)] = &[];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    pub id: String,
    pub record_uid: String,
    pub line: usize,
    pub source: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposed {
    pub id: &'static str,
    pub record_uid: &'static str,
    pub case: &'static str,
    pub source: &'static str,
    pub line: Option<usize>,
}

fn proposed_source(path: &str) -> bool {
    PROPOSED
        .iter()
        .any(|(id, _, _)| !MAPPINGS.iter().any(|(mapped, _, _)| mapped == id))
        && path == AILUROS_RECORDS
}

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

fn stated_at(source: &str, id: &str) -> Option<usize> {
    let marker = format!("[{id}]");
    source.lines().enumerate().find_map(|(i, line)| {
        let line = line.trim_start();
        (line.starts_with("|>") && line.contains(&marker)).then_some(i + 1)
    })
}

#[cfg(test)]
pub fn activate_proposed() -> Result<(), String> {
    if let Some((id, _, case)) = PROPOSED.iter().find(|(_, uid, _)| uid.is_empty()) {
        return Err(format!(
            "{AILUROS_RECORDS}: [{id}] has no stable Record UID, so {case} may not say it covers it: assign the Record's UID through Lingua, then move the five proposed rows into the mappings and add their covers lines together"
        ));
    }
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

pub fn tie(
    declared: &[Declared],
    cases: &[Case],
) -> Result<BTreeMap<String, Vec<serde_json::Value>>, String> {
    tie_with(MAPPINGS, declared, cases)
}

fn tie_with(
    mappings: &[(&str, &str, &str)],
    declared: &[Declared],
    cases: &[Case],
) -> Result<BTreeMap<String, Vec<serde_json::Value>>, String> {
    if cases.first().is_none_or(|c| c.name != MANDATORY) {
        return Err("The mandatory Protein Add filter case must run first".into());
    }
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
        let mut half = cases.clone();
        half.remove(at_case(rest));
        assert_eq!(tie(&declared_now(), &half).expect_err("half a journey"), refused);
        let mut reversed = cases.clone();
        reversed.swap(at_case(head), at_case(rest));
        assert_eq!(tie(&declared_now(), &reversed).expect_err("out of order"), refused);
        let mut twice = cases.clone();
        twice.push(case(rest, &[]));
        assert_eq!(tie(&declared_now(), &twice).expect_err("run twice"), refused);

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
        cases[detail].open.clear();
        let rules = tie(&declared_now(), &cases).expect("the suite may start");
        let listed = report(&rules, &ran);
        let row = listed
            .as_array()
            .and_then(|r| r.iter().find(|r| r["id"] == "ailuros-simulation-detail"))
            .expect("reported")
            .clone();
        assert_eq!(row["credited"], serde_json::json!(true));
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
