//! A rule's row in the list: its place, title, whether it is enabled and its revision — or why
//! it does not read — and its controls: Edit, Open Record, Enable or Disable, Earlier, Later,
//! Remove from list.

use super::model::{Ask, RuleState};
use super::{editor, references};
use crate::model::{Change, Section};
use crate::state::Shared;
use crate::ui;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, INK, SMALL};
use std::rc::Rc;
use std::sync::Arc;

/// What a row says: "2. Terminals · enabled · revision 3".
pub fn line(index: usize, title: &str, state: &RuleState) -> String {
    let (enabled, status) = match state {
        RuleState::Rule { revision, rule } => (rule.enabled, format!("revision {revision}")),
        RuleState::Invalid(why) => (false, why.to_string()),
        RuleState::Loading => (false, look::tr(look::Tr::Loading).to_string()),
    };
    format!(
        "{}. {title} · {} · {status}",
        index + 1,
        if enabled { "enabled" } else { "disabled" }
    )
}

/// The row of the rule `key` names (its uid and its title); a rule whose title changes gets a new
/// row, so its controls are named after what it is called now.
pub fn row(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>, key: &(Arc<str>, Arc<str>)) -> NodeIdx {
    let (uid, title) = key.clone();
    let col = look::column(w, parent, 2.0);
    let (order, rules) = (sh.opening.order, sh.opening.rules);
    let (shown, name) = (uid.clone(), title.clone());
    look::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        INK,
        &format!("Opening rule {title}"),
        move |w| {
            let index = w
                .with(order, |o| o.iter().position(|current| *current == shown))
                .unwrap_or(0);
            w.with(rules, |r| {
                Arc::from(line(index, &name, &references::state(r, &shown)))
            })
        },
    );
    let actions = look::wrap_row(w, col);
    let (s, id) = (sh.clone(), uid.clone());
    ui::button(
        w,
        actions,
        look::tr(look::Tr::Edit),
        &format!("Edit rule {title}"),
        move |w| editor::open(w, &s, &id),
    );
    let (s, id) = (sh.clone(), uid.clone());
    ui::button(
        w,
        actions,
        "Open Record",
        &format!("Open the Record of rule {title}"),
        move |w| s.send(w, Change::Opening(Ask::OpenRecord(id.clone()))),
    );
    let (s, id, shown) = (sh.clone(), uid.clone(), uid.clone());
    look::bound_button(
        w,
        actions,
        &format!("Enable or disable rule {title}"),
        move |w| {
            w.with(rules, |r| {
                Arc::from(if references::state(r, &shown).enabled() {
                    "Disable"
                } else {
                    "Enable"
                })
            })
        },
        move |w| {
            let state = w.peek(rules).map(|r| references::state(&r, &id));
            match state {
                Some(RuleState::Rule { rule, .. }) => {
                    s.say(w, Section::Opening, "Saving rule…");
                    s.send(
                        w,
                        Change::Opening(Ask::Enable {
                            uid: id.clone(),
                            enabled: !rule.enabled,
                        }),
                    );
                }
                _ => s.say(
                    w,
                    Section::Opening,
                    "Load a valid opening rule before changing its enabled state.",
                ),
            }
        },
    );
    let (s, id) = (sh.clone(), uid.clone());
    ui::button(
        w,
        actions,
        "Earlier",
        &format!("Move rule {title} earlier"),
        move |w| super::move_rule(w, &s, &id, false),
    );
    let (s, id) = (sh.clone(), uid.clone());
    ui::button(
        w,
        actions,
        "Later",
        &format!("Move rule {title} later"),
        move |w| super::move_rule(w, &s, &id, true),
    );
    let (s, id) = (sh.clone(), uid);
    ui::button(
        w,
        actions,
        "Remove from list",
        &format!("Remove rule {title} from the list"),
        move |w| super::remove(w, &s, &id),
    );
    col
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opening::model::Rule;

    #[test]
    fn a_row_says_its_place_title_state_and_revision() {
        let mut rule = Rule::starting(0, "x");
        assert_eq!(
            line(
                1,
                "Terminals",
                &RuleState::Rule {
                    revision: 3,
                    rule: rule.clone()
                }
            ),
            "2. Terminals · enabled · revision 3"
        );
        rule.enabled = false;
        assert_eq!(
            line(0, "Terminals", &RuleState::Rule { revision: 4, rule }),
            "1. Terminals · disabled · revision 4"
        );
        assert_eq!(
            line(0, "r_x", &RuleState::Loading),
            "1. r_x · disabled · Loading…"
        );
        assert_eq!(
            line(0, "Old", &RuleState::Invalid(Arc::from("it does not read"))),
            "1. Old · disabled · it does not read"
        );
    }
}
