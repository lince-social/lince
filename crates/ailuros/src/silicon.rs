// non-lean-yet

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Redistribute {
    Permitted,
    NotBundled,
    Unverified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub revision: String,
    pub sha384: Option<String>,
    pub licence: String,
    pub redistribute: Redistribute,
    pub shareable: bool,
}

impl Item {
    pub fn present(&self) -> bool {
        self.sha384.is_some()
    }

    pub fn may_share(&self) -> bool {
        self.shareable && self.redistribute == Redistribute::Permitted
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessInputs {
    pub kit: Item,
    pub libraries: Vec<Item>,
    pub rules: Vec<Item>,
    pub corners: Vec<Item>,
}

impl Default for Item {
    fn default() -> Self {
        Self {
            id: "unnamed".into(),
            revision: "unknown".into(),
            sha384: None,
            licence: "unreviewed".into(),
            redistribute: Redistribute::Unverified,
            shareable: false,
        }
    }
}

fn checks(role: Role) -> &'static [&'static str] {
    match role {
        Role::Kit => &[
            "floorplan",
            "power-distribution",
            "placement",
            "clock-distribution",
            "routing",
            "design-rule-check",
            "layout-versus-schematic",
            "parasitic-extraction",
            "layout-exchange",
        ],
        Role::Library => &[
            "synthesis",
            "logical-equivalence",
            "static-timing-analysis",
            "power-analysis",
        ],
        Role::Rules => &["design-rule-check", "layout-versus-schematic"],
        Role::Corner => &["static-timing-analysis", "signoff-timing", "thermal"],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Kit,
    Library,
    Rules,
    Corner,
}

impl ProcessInputs {
    fn roles(&self) -> Vec<(Role, &Item)> {
        let mut roles = vec![(Role::Kit, &self.kit)];
        roles.extend(self.libraries.iter().map(|item| (Role::Library, item)));
        roles.extend(self.rules.iter().map(|item| (Role::Rules, item)));
        roles.extend(self.corners.iter().map(|item| (Role::Corner, item)));
        roles
    }

    pub fn items(&self) -> Vec<&Item> {
        self.roles().into_iter().map(|(_, item)| item).collect()
    }
}

pub fn unavailable_without(inputs: &ProcessInputs) -> Vec<(String, Vec<&'static str>)> {
    inputs
        .roles()
        .into_iter()
        .filter(|(_, item)| !item.present())
        .map(|(role, item)| (item.id.clone(), checks(role).to_vec()))
        .collect()
}

pub fn shareable(inputs: &ProcessInputs) -> Result<Vec<&Item>, Vec<&Item>> {
    let items = inputs.items();
    let restricted: Vec<&Item> = items
        .iter()
        .copied()
        .filter(|item| !item.may_share())
        .collect();
    if restricted.is_empty() {
        Ok(items)
    } else {
        Err(restricted)
    }
}

pub fn invalidate_timing(changed: &str) -> Vec<&'static str> {
    match changed {
        "constraints" | "sdc" => vec![
            "static-timing-analysis",
            "signoff-timing",
            "clock-distribution",
            "timing-reports-by-corner",
            "power-analysis",
        ],
        "netlist" => vec![
            "logical-equivalence",
            "placement",
            "routing",
            "static-timing-analysis",
            "signoff-timing",
            "parasitic-extraction",
            "timing-reports-by-corner",
            "layout-versus-schematic",
        ],
        "liberty" | "library" => vec![
            "synthesis",
            "static-timing-analysis",
            "signoff-timing",
            "timing-reports-by-corner",
            "power-analysis",
        ],
        "parasitics" | "spef" => vec![
            "static-timing-analysis",
            "signoff-timing",
            "timing-reports-by-corner",
        ],
        "layout" | "def" | "gdsii" => vec![
            "design-rule-check",
            "layout-versus-schematic",
            "parasitic-extraction",
            "signoff-timing",
            "layout-exchange",
        ],
        "corner" => vec!["signoff-timing", "timing-reports-by-corner", "thermal"],
        _ => Vec::new(),
    }
}

pub fn permitted_in_release(inputs: &ProcessInputs) -> Vec<String> {
    let mut permitted = BTreeSet::new();
    for item in inputs.items() {
        if item.may_share() && item.present() {
            permitted.insert(item.id.clone());
        }
    }
    if inputs.kit.may_share() && inputs.kit.present() {
        for generated in [
            "release/layout.oas",
            "release/layout-readback.json",
            "release/top-cell.json",
        ] {
            permitted.insert(generated.to_owned());
        }
    }
    permitted.into_iter().collect()
}

pub fn stage_folder(stage: &str) -> Option<&'static str> {
    match stage {
        "source" | "constraints" | "testbench" | "netlist" => Some("logic/"),
        "layout" | "lef" | "def" | "gdsii" | "oasis" | "layer-map" => Some("layout/"),
        "parasitics" | "spef" | "timing-report" | "connectivity" | "geometry" => {
            Some("verification/")
        }
        "delivery" => Some("release/"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, present: bool, redistribute: Redistribute, shareable: bool) -> Item {
        Item {
            id: id.to_owned(),
            revision: "1".into(),
            sha384: present.then(|| "b".repeat(96)),
            licence: "test-library".into(),
            redistribute,
            shareable,
        }
    }

    fn inputs() -> ProcessInputs {
        ProcessInputs {
            kit: item("kit", true, Redistribute::Permitted, true),
            libraries: vec![item("liberty-tt", true, Redistribute::Permitted, true)],
            rules: vec![item("drc-deck", true, Redistribute::Permitted, true)],
            corners: vec![item("ss-125c", true, Redistribute::Permitted, true)],
        }
    }

    #[test]
    fn removing_the_kit_names_exactly_its_checks() {
        let mut inputs = inputs();
        assert!(unavailable_without(&inputs).is_empty());
        inputs.kit.sha384 = None;
        let missing = unavailable_without(&inputs);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].0, "kit");
        assert!(missing[0].1.contains(&"design-rule-check"));
        assert!(!missing[0].1.contains(&"synthesis"));
    }

    #[test]
    fn a_restricted_input_cannot_enter_a_shared_package() {
        let mut inputs = inputs();
        assert_eq!(shareable(&inputs).unwrap().len(), 4);
        inputs.libraries[0].redistribute = Redistribute::NotBundled;
        let restricted = shareable(&inputs).unwrap_err();
        assert_eq!(restricted.len(), 1);
        assert_eq!(restricted[0].id, "liberty-tt");
        assert!(!permitted_in_release(&inputs).contains(&"liberty-tt".to_owned()));
        assert!(permitted_in_release(&inputs).contains(&"kit".to_owned()));
    }

    #[test]
    fn a_changed_constraint_invalidates_dependent_timing_evidence() {
        let dependent = invalidate_timing("constraints");
        assert!(dependent.contains(&"static-timing-analysis"));
        assert!(dependent.contains(&"signoff-timing"));
        assert!(!dependent.contains(&"design-rule-check"));
        assert!(invalidate_timing("mechanical").is_empty());
        assert_eq!(stage_folder("constraints"), Some("logic/"));
        assert_eq!(stage_folder("spef"), Some("verification/"));
        assert_eq!(stage_folder("gdsii"), Some("layout/"));
    }
}
