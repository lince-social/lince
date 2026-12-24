use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::store::ReceiptState;
use lince_content::world::World;
use lince_desktop_settings::model::Section;
use lince_desktop_settings::opening::model as page;
use nucleus::property_rule::{Property, PropertyRule};
use nucleus::window_opening::{Dimension, Properties, Rule};
use serde_json::Value;

use super::Installed;
use crate::opening::{self, Listed};

fn dimension(d: Dimension) -> page::Dimension {
    match d {
        Dimension::Fraction(parts) => page::Dimension::Fraction(parts),
        Dimension::Pixels(size) => page::Dimension::Pixels(size),
    }
}

fn dimension_of(d: page::Dimension) -> Dimension {
    match d {
        page::Dimension::Fraction(parts) => Dimension::Fraction(parts),
        page::Dimension::Pixels(size) => Dimension::Pixels(size),
    }
}

fn preferences(p: &Properties) -> page::Preferences {
    page::Preferences {
        workspace: p.workspace,
        output: p.output.clone(),
        width: p.width.map(dimension),
        height: p.height.map(dimension),
        floating: p.floating,
        maximized: p.maximized,
        focus: p.focus,
    }
}

fn properties(p: &page::Preferences) -> Properties {
    Properties {
        workspace: p.workspace,
        output: p.output.clone(),
        width: p.width.map(dimension_of),
        height: p.height.map(dimension_of),
        floating: p.floating,
        maximized: p.maximized,
        focus: p.focus,
    }
}

fn place(property: Property) -> u8 {
    Property::ALL
        .iter()
        .position(|p| *p == property)
        .and_then(|at| u8::try_from(at).ok())
        .unwrap_or(0)
}

fn shown(rule: &Rule) -> page::Rule {
    page::Rule {
        enabled: rule.enabled,
        match_all: rule.match_all,
        conditions: rule
            .conditions
            .iter()
            .map(|c| page::Condition {
                property: place(c.property),
                value: c.value.clone(),
            })
            .collect(),
        preferences: preferences(&rule.properties),
    }
}

pub(super) fn stored(rule: &page::Rule, revision: u64) -> Result<Rule, String> {
    let conditions = rule
        .conditions
        .iter()
        .map(|c| {
            Property::ALL
                .get(usize::from(c.property))
                .map(|property| PropertyRule {
                    property: *property,
                    value: c.value.clone(),
                })
                .ok_or_else(|| "A condition names a property that does not exist.".to_string())
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Rule {
        revision,
        enabled: rule.enabled,
        match_all: rule.match_all,
        conditions,
        properties: properties(&rule.preferences),
    })
}

fn row(l: &Listed) -> page::RuleRow {
    let state = match &l.rule {
        Ok(rule) => page::RuleState::Rule {
            revision: rule.revision,
            rule: shown(rule),
        },
        Err(why) if why == opening::NOT_LOADED => page::RuleState::Loading,
        Err(why) => page::RuleState::Invalid(Arc::from(why.as_str())),
    };
    page::RuleRow {
        uid: l.uid.clone(),
        title: l.title.clone(),
        state,
    }
}

fn say(w: &mut World, me: &Installed, text: &str) {
    me.component.say(w, Section::Opening, text);
}

pub(super) fn refresh(w: &mut World) {
    let Some(me) = w.ext::<Installed>() else {
        return;
    };
    let rows = opening::rows(w);
    me.component.set_opening_rules(
        w,
        page::Rules {
            listed: rows.catalog.rules.iter().map(row).collect(),
            unlisted: rows.unlisted.iter().map(row).collect(),
        },
    );
}

pub(super) fn choices(w: &mut World, me: &Installed) {
    let properties: Vec<Arc<str>> = Property::ALL.iter().map(|p| Arc::from(p.name())).collect();
    let workspaces: Vec<(u64, Arc<str>)> = crate::workspace::named(w)
        .into_iter()
        .filter_map(|(pid, name)| Some((u64::try_from(pid.0).ok().filter(|n| *n > 0)?, name)))
        .collect();
    me.component.set_opening_choices(
        w,
        page::Choices {
            properties,
            application: place(Property::ApplicationId),
            workspaces,
        },
    );
}

pub(super) fn probed(w: &mut World, found: Option<Vec<opening::Probe>>) {
    let Some(me) = w.ext::<Installed>() else {
        return;
    };
    let matched = found.map(|windows| {
        windows
            .into_iter()
            .map(|p| page::Matched {
                name: Arc::from(p.name),
                app_id: Arc::from(p.app_id),
                rule: p.decision.matched.map(|m| (m.uid, m.title, m.revision)),
                requested: preferences(&p.decision.properties),
                warning: if p.dialog {
                    Some(Arc::from(
                        "a dialog takes no rule: it opens over its parent.",
                    ))
                } else {
                    p.decision.warning.map(Arc::from)
                },
            })
            .collect()
    });
    me.component.set_opening_matched(w, matched);
}

pub(super) fn carry_out(w: &mut World, me: &Rc<Installed>, ask: page::Ask) {
    use page::Ask;
    match ask {
        Ask::Choices => choices(w, me),
        Ask::Refresh => {
            opening::refresh(w);
            say(w, me, "Rule Records asked for again.");
        }
        Ask::ReloadOrder => order(w, me, None),
        Ask::SaveOrder(uids) => order(w, me, Some(uids)),
        Ask::OpenRecord(uid) => open_record(w, &uid),
        Ask::Enable { uid, enabled } => enable(w, me, uid, enabled),
        Ask::Save {
            uid,
            name,
            base,
            rule,
        } => save(w, me, uid, &name, base, &rule),
        Ask::Probe => {
            let poster = w.poster();
            if !me
                .adder
                .as_ref()
                .is_some_and(|adder| adder.opening_probe(poster))
            {
                me.component.set_opening_matched(w, None);
            }
        }
        Ask::Reapply => {
            if !opening::reapply(w) {
                say(w, me, crate::desktop::NO_COMPOSITOR);
            }
        }
    }
}

fn open_record(w: &mut World, uid: &str) {
    let Some(record) = opening::record_of(w, uid) else {
        return;
    };
    let (root, name) = (
        w.rt.root(),
        w.rt.event_name(lince_records::view::OPEN_RECORD),
    );
    w.emit(root, name, Rc::new(record));
}

fn order(w: &mut World, me: &Rc<Installed>, save: Option<Vec<Arc<str>>>) {
    if let Some(uids) = &save
        && (uids.len() > opening::MAX_RULES || uids.iter().any(|uid| !nucleus::valid_uid(uid, "r")))
    {
        return say(
            w,
            me,
            "The rule order names up to 256 Records by their UIDs.",
        );
    }
    let (path, poster, saving) = (
        crate::commands::bindings_path(&me.data),
        w.poster(),
        save.is_some(),
    );
    let spawned = std::thread::Builder::new()
        .name("opening-order".into())
        .stack_size(512 << 10)
        .spawn(move || {
            let written = match save {
                Some(uids) if uids.is_empty() => {
                    crate::commands::update_fields(&path, |doc| drop(doc.remove("opening_rules")))
                }
                Some(uids) => crate::commands::update_fields(&path, |doc| {
                    drop(
                        doc.insert(
                            "opening_rules".into(),
                            Value::Array(
                                uids.iter()
                                    .map(|uid| Value::String(uid.to_string()))
                                    .collect(),
                            ),
                        ),
                    )
                }),
                None => Ok(()),
            };
            let order = opening::read_order(&path);
            poster.post(move |w: &mut World| {
                opening::set_order(w, order);
                refresh(w);
                let Some(me) = w.ext::<Installed>() else {
                    return;
                };
                let said = match (saving, written) {
                    (true, Ok(())) => {
                        "Rule order saved. New windows are decided by it from now on.".to_string()
                    }
                    (false, Ok(())) => "Active rule order loaded.".to_string(),
                    (_, Err(why)) => format!("Not saved: {why}"),
                };
                say(w, &me, &said);
            });
        });
    if spawned.is_err() {
        say(w, me, "Not saved: the settings could not be written now.");
    }
}

#[derive(Clone, Copy)]
enum Then {
    List,
    Editor { link: bool },
}

fn answer(w: &mut World, me: &Installed, then: Then, result: Result<(Arc<str>, u64), String>) {
    match (then, result) {
        (Then::Editor { .. }, result) => me.component.opening_saved(w, result),
        (Then::List, Ok(_)) => say(
            w,
            me,
            "Rule Record saved. New windows use the accepted preferences.",
        ),
        (Then::List, Err(why)) => say(w, me, &why),
    }
}

fn store(w: &mut World, me: &Rc<Installed>, uid: Arc<str>, rule: Rule, then: Then) {
    let sent = opening::record_of(w, &uid)
        .ok_or_else(|| "The opening rules are not available in this run.".to_string())
        .and_then(|record| opening::save(w, record, &rule));
    let id = match sent {
        Ok(id) => id,
        Err(why) => return answer(w, me, then, Err(why)),
    };
    let (me, revision) = (me.clone(), rule.revision);
    w.on_receipt(id, move |w: &mut World, result: Result<(), Arc<str>>| {
        let result = match (result, then) {
            (Ok(()), _) => Ok((uid.clone(), revision)),
            (Err(why), Then::List) => Err(format!("{why} Record: {uid}.")),
            (Err(why), Then::Editor { .. }) => {
                Err(format!("{why} Record: {uid}. Your draft is kept."))
            }
        };
        if result.is_ok() && matches!(then, Then::Editor { link: true }) {
            link(w, &me, uid.clone());
        }
        answer(w, &me, then, result);
    });
}

fn link(w: &mut World, me: &Rc<Installed>, uid: Arc<str>) {
    let mut uids: Vec<Arc<str>> = opening::rows(w)
        .catalog
        .rules
        .into_iter()
        .map(|l| l.uid)
        .collect();
    if uids.contains(&uid) {
        return;
    }
    if uids.len() >= opening::MAX_RULES {
        return say(
            w,
            me,
            "Record saved. The rule list is full: add its UID after removing another rule from the list.",
        );
    }
    uids.push(uid);
    order(w, me, Some(uids));
}

fn enable(w: &mut World, me: &Rc<Installed>, uid: Arc<str>, enabled: bool) {
    let rows = opening::rows(w);
    let found = rows
        .catalog
        .rules
        .iter()
        .chain(&rows.unlisted)
        .find(|l| l.uid == uid)
        .and_then(|l| l.rule.as_ref().ok().cloned());
    let Some(mut rule) = found else {
        return say(
            w,
            me,
            "Load a valid opening rule before changing its enabled state.",
        );
    };
    let Some(revision) = rule.revision.checked_add(1) else {
        return say(w, me, "The rule revision is exhausted.");
    };
    rule.enabled = enabled;
    rule.revision = revision;
    store(w, me, uid, rule, Then::List);
}

fn save(
    w: &mut World,
    me: &Rc<Installed>,
    uid: Option<Arc<str>>,
    name: &str,
    base: u64,
    rule: &page::Rule,
) {
    let checked = base
        .checked_add(1)
        .ok_or_else(|| "The Record revision is exhausted.".to_string())
        .and_then(|revision| stored(rule, revision))
        .and_then(|rule| rule.validate().map(|()| rule));
    let rule = match checked {
        Ok(rule) => rule,
        Err(why) => return me.component.opening_saved(w, Err(why)),
    };
    let Some(uid) = uid else {
        let action =
            serde_json::json!({ "action": "create-record", "kind": "plain", "head": name });
        let id = w.action(None, &action.to_string());
        let me = me.clone();
        return w.on_receipt(id, move |w: &mut World, result: Result<(), Arc<str>>| {
            let made = match (result, w.untrack(|w| w.receipt(id))) {
                (Ok(()), Some(ReceiptState::Accepted { created: Some(record), .. })) => opening::uid_of(w, record).ok_or_else(|| "The new rule Record has no identity yet. Refresh rule Records, then add it to the list.".to_string()),
                (Err(why), _) => Err(format!("The rule Record was not made: {why}")),
                _ => Err("The rule Record was not made.".to_string()),
            };
            match made {
                Ok(uid) => store(w, &me, uid, rule, Then::Editor { link: true }),
                Err(why) => me.component.opening_saved(w, Err(why)),
            }
        });
    };
    store(w, me, uid, rule, Then::Editor { link: false });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule() -> Rule {
        Rule {
            revision: 4,
            enabled: true,
            match_all: false,
            conditions: vec![
                PropertyRule {
                    property: Property::ApplicationId,
                    value: "org.term".into(),
                },
                PropertyRule {
                    property: Property::Title,
                    value: "Notes".into(),
                },
            ],
            properties: Properties {
                workspace: Some(2),
                output: Some("DP-1".into()),
                width: Some(Dimension::Pixels(1200)),
                height: Some(Dimension::Fraction([1, 2])),
                floating: Some(true),
                maximized: None,
                focus: Some(false),
            },
        }
    }

    #[test]
    fn a_rule_reads_back_from_what_the_editor_holds() {
        let product = rule();
        let held = shown(&product);
        assert_eq!(held.conditions[0].property, place(Property::ApplicationId));
        assert_eq!(stored(&held, 4), Ok(product.clone()));
        let next = stored(&held, 5).expect("a rule");
        assert_eq!(next.revision, 5);
        assert!(next.validate().is_ok());
        let mut wrong = held;
        wrong.conditions[0].property = 200;
        assert!(stored(&wrong, 5).is_err());
    }

    #[test]
    fn a_row_says_whether_its_record_is_loaded_reads_or_is_a_rule() {
        let listed = |rule: Result<Rule, String>| Listed {
            uid: Arc::from("r_a"),
            title: Arc::from("Terminals"),
            rule,
        };
        assert!(matches!(
            row(&listed(Ok(rule()))).state,
            page::RuleState::Rule { revision: 4, .. }
        ));
        assert_eq!(
            row(&listed(Err(opening::NOT_LOADED.into()))).state,
            page::RuleState::Loading
        );
        assert_eq!(
            row(&listed(Err("it does not read".into()))).state,
            page::RuleState::Invalid(Arc::from("it does not read"))
        );
    }
}
