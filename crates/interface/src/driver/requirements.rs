//! The requirements written in `Lince.lingua`, each tied to the one case that checks it (`05am`
//! §2). The suite does not start unless: the document reads; every requirement in it maps to
//! exactly one case of the suite; no mapping names a requirement that has gone from the
//! document; and the first case is the mandatory Protein case.

use std::collections::BTreeMap;
use std::path::Path;

use super::case::Case;

const SOURCE_PATH: &str = lingua::LINCE_RECORDS;
const SOURCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/Lince.lingua"
));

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
];

/// What a requirement is, for the tie's check: its id, its Record and its line.
pub type Declared = (String, String, usize);

/// The requirements the document declares.
pub fn declared() -> Result<Vec<Declared>, String> {
    let found = lingua::requirements::discover(Path::new(SOURCE_PATH), SOURCE)
        .map_err(|e| e.to_string())?;
    Ok(found
        .into_iter()
        .map(|r| (r.id, r.record_uid, r.line))
        .collect())
}

/// Each case's requirements (by the case's name), or why the suite may not start.
pub fn tie(
    declared: &[Declared],
    cases: &[Case],
) -> Result<BTreeMap<String, Vec<serde_json::Value>>, String> {
    if cases.first().is_none_or(|c| c.name != MANDATORY) {
        return Err("The mandatory Protein Add filter case must run first".into());
    }
    let mut rules: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    for (id, record, line) in declared {
        let (_, mapped_record, case) = MAPPINGS
            .iter()
            .find(|(mapped, _, _)| mapped == id)
            .ok_or_else(|| format!("{SOURCE_PATH}:{line}: no Laboratory case maps to [{id}]"))?;
        if mapped_record != record {
            return Err(format!(
                "{SOURCE_PATH}:{line}: [{id}] belongs to {record}, expected {mapped_record}"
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
        rules.entry(matched.name.clone()).or_default().push(serde_json::json!({ "source": SOURCE_PATH, "id": id, "record_uid": record, "line": line }));
    }
    for (id, _, _) in MAPPINGS {
        if !declared.iter().any(|(d, _, _)| d == id) {
            return Err(format!(
                "Stale Laboratory mapping for [{id}] in {SOURCE_PATH}"
            ));
        }
    }
    for case in cases {
        if let Some(id) = case.covers.iter().find(|id| {
            !MAPPINGS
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

    fn declared_now() -> Vec<Declared> {
        MAPPINGS
            .iter()
            .map(|(id, record, _)| (id.to_string(), record.to_string(), 1))
            .collect()
    }

    #[test]
    fn the_first_protein_case_and_edit_geometry_cover_the_rules() {
        let cases = [
            case(MANDATORY, &["protein-laboratory", "protein-readable-text"]),
            case("edit_panel_usable_bounds", &["edit-panel-geometry"]),
        ];
        let rules = tie(&declared_now(), &cases).expect("the suite may start");
        assert_eq!(rules[MANDATORY].len(), 2);
        assert_eq!(rules["edit_panel_usable_bounds"].len(), 1);
        let swapped = [cases[1].clone(), cases[0].clone()];
        assert_eq!(
            tie(&declared_now(), &swapped).expect_err("the mandatory case is first"),
            "The mandatory Protein Add filter case must run first"
        );
    }

    #[test]
    fn stale_mappings_and_unmapped_requirements_stop_the_suite() {
        let cases = [
            case(MANDATORY, &["protein-laboratory", "protein-readable-text"]),
            case("edit_panel_usable_bounds", &["edit-panel-geometry"]),
        ];
        let mut more = declared_now();
        more.push(("new-rule".into(), "r_X".into(), 9));
        assert!(
            tie(&more, &cases)
                .expect_err("an unmapped requirement")
                .contains("no Laboratory case maps to [new-rule]")
        );
        let fewer: Vec<Declared> = declared_now()
            .into_iter()
            .filter(|(id, _, _)| id != "edit-panel-geometry")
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
    fn the_bundled_document_declares_what_the_mappings_name() {
        let found = declared().expect("the document reads");
        for (id, _, _) in MAPPINGS {
            assert!(
                found.iter().any(|(d, _, _)| d == id),
                "[{id}] is in the document"
            );
        }
    }
}
