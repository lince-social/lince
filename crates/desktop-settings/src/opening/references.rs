//! The Records the list names. The order is a list of Record uids; what each is — its title, its
//! rule, why it does not read — is found among the rule Records the Program read: those of the
//! saved order first, then the others. A uid found in neither is still loading, or names no
//! opening-rule Record.

use super::model::{RuleRow, RuleState, Rules};
use std::sync::Arc;

/// The rule Record `uid` names.
pub fn resolve<'a>(rules: &'a Rules, uid: &str) -> Option<&'a RuleRow> {
    rules
        .listed
        .iter()
        .chain(&rules.unlisted)
        .find(|row| &*row.uid == uid)
}

/// What the Record `uid` names holds; loading when it is not among the rule Records read.
pub fn state(rules: &Rules, uid: &str) -> RuleState {
    resolve(rules, uid).map_or(RuleState::Loading, |row| row.state.clone())
}

/// The title of the Record `uid` names; its uid until it is read.
pub fn title(rules: &Rules, uid: &Arc<str>) -> Arc<str> {
    resolve(rules, uid).map_or_else(|| uid.clone(), |row| row.title.clone())
}

/// The rule Records the draft `order` does not name, as (uid, title): what "Add" offers.
pub fn addable(rules: &Rules, order: &[Arc<str>]) -> Vec<(Arc<str>, Arc<str>)> {
    let mut found: Vec<(Arc<str>, Arc<str>)> = Vec::new();
    for row in rules.unlisted.iter().chain(&rules.listed) {
        if !order.contains(&row.uid)
            && !found.iter().any(|(uid, _)| *uid == row.uid)
            && !matches!(row.state, RuleState::Loading)
        {
            found.push((row.uid.clone(), row.title.clone()));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opening::model::Rule;

    fn row(uid: &str, title: &str, state: RuleState) -> RuleRow {
        RuleRow {
            uid: Arc::from(uid),
            title: Arc::from(title),
            state,
        }
    }

    #[test]
    fn a_uid_is_found_among_the_listed_and_the_other_rule_records() {
        let rule = RuleState::Rule {
            revision: 2,
            rule: Rule::starting(0, "x"),
        };
        let rules = Rules {
            listed: vec![
                row("r_a", "Editors", rule.clone()),
                row("r_gone", "r_gone", RuleState::Loading),
            ],
            unlisted: vec![row("r_b", "Terminals", rule.clone())],
        };
        assert_eq!(title(&rules, &Arc::from("r_b")), Arc::from("Terminals"));
        assert_eq!(title(&rules, &Arc::from("r_c")), Arc::from("r_c"));
        assert_eq!(state(&rules, "r_c"), RuleState::Loading);
        assert_eq!(state(&rules, "r_a"), rule);
        assert_eq!(
            addable(&rules, &[Arc::from("r_a")]),
            vec![(Arc::from("r_b"), Arc::from("Terminals"))]
        );
        assert_eq!(
            addable(&rules, &[]),
            vec![
                (Arc::from("r_b"), Arc::from("Terminals")),
                (Arc::from("r_a"), Arc::from("Editors"))
            ]
        );
    }
}
