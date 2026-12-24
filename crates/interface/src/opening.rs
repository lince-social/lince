use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::bus::{FieldId, RecordId, SubDemand, SubId};
use lince_content::reactive::RtExt;
use lince_content::world::World;
use nucleus::window_opening::{Properties, Rule};

use crate::adapter::rows::Interner;
use crate::adding::Adder;

pub const REAPPLY: &str = "window.reapply-opening";
pub const MAX_RULES: usize = nucleus::window_opening::MAX_RULES;
pub(crate) const NOT_LOADED: &str = "is loading or is not a Record of this Cell";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub uid: Arc<str>,
    pub title: Arc<str>,
    pub rule: Result<Rule, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    #[allow(
        dead_code,
        reason = "read by the opening rules' list (chunk 5d: which rule matched) once it is installed"
    )]
    pub uid: Arc<str>,
    pub title: Arc<str>,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    pub properties: Properties,
    pub matched: Option<Match>,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    pub name: String,
    pub app_id: String,
    pub dialog: bool,
    pub decision: Decision,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub rules: Vec<Listed>,
}

impl Catalog {
    pub fn decide(&self, app_id: Option<&str>, title: Option<&str>) -> Decision {
        let metadata = serde_json::json!({ "head": title.unwrap_or_default(), "app_id": app_id.unwrap_or_default() });
        let mut decision = Decision::default();
        for listed in &self.rules {
            match &listed.rule {
                Ok(rule) if rule.matches(&metadata) => {
                    decision.properties = rule.properties.clone();
                    decision.matched = Some(Match {
                        uid: listed.uid.clone(),
                        title: listed.title.clone(),
                        revision: rule.revision,
                    });
                    break;
                }
                Ok(_) => {}
                Err(why) => {
                    decision.warning = Some(format!(
                        "Opening rule {} is unavailable: {why}",
                        listed.title
                    ));
                    break;
                }
            }
        }
        decision
    }
}

pub fn parse(extension: &str) -> Result<Rule, String> {
    let rule: Rule = serde_json::from_str(extension).map_err(|e| e.to_string())?;
    rule.validate()?;
    Ok(rule)
}

pub fn order_of(doc: &serde_json::Map<String, serde_json::Value>) -> Vec<Arc<str>> {
    let Some(list) = doc
        .get("opening_rules")
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    let uids: Vec<Arc<str>> = list
        .iter()
        .filter_map(serde_json::Value::as_str)
        .map(Arc::from)
        .collect();
    let distinct: std::collections::BTreeSet<&Arc<str>> = uids.iter().collect();
    if uids.len() != list.len()
        || uids.len() > MAX_RULES
        || distinct.len() != uids.len()
        || uids.iter().any(|uid| !nucleus::valid_uid(uid, "r"))
    {
        eprintln!(
            "lince-interface: interface settings: opening_rules must name up to {MAX_RULES} distinct Records"
        );
        return Vec::new();
    }
    uids
}

pub fn read_order(path: &Path) -> Vec<Arc<str>> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| crate::commands::fields(&bytes).ok())
        .map(|doc| order_of(&doc))
        .unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    pub catalog: Catalog,
    #[allow(
        dead_code,
        reason = "read by the opening rules' list (chunk 5d) once it is installed"
    )]
    pub unlisted: Vec<Listed>,
}

pub struct Installed {
    sub: SubId,
    extension: Option<FieldId>,
    head: Option<FieldId>,
    uids: Arc<Mutex<Interner>>,
    order: RefCell<Vec<Arc<str>>>,
    sent: RefCell<Option<Catalog>>,
    rows: RefCell<Rows>,
    adder: Option<Adder>,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Installed")
            .field("sub", &self.sub)
            .field("order", &self.order.borrow().len())
            .finish_non_exhaustive()
    }
}

const MOST: u32 = 1_024;

pub fn install(
    w: &mut World,
    uids: Arc<Mutex<Interner>>,
    order: Vec<Arc<str>>,
    adder: Option<Adder>,
) {
    let sub = w.own_sub();
    let (extension, head) = (w.schema.id("extension"), w.schema.id("head"));
    let fields: Arc<[FieldId]> = [extension, head].into_iter().flatten().collect();
    w.subscribe(
        sub,
        Arc::from(crate::adapter::opening::query(
            crate::adapter::opening::RULE,
        )),
        SubDemand {
            live: true,
            window: 0..MOST,
            fields,
            keys_only: false,
        },
    );
    let installed = Rc::new(Installed {
        sub,
        extension,
        head,
        uids,
        order: RefCell::new(order),
        sent: RefCell::new(None),
        rows: RefCell::new(Rows::default()),
        adder,
    });
    w.set_ext(installed.clone());
    let root = w.rt.root();
    w.within(root, |w| {
        w.effect(move |w| {
            let rows = read(w, &installed);
            installed.took(rows);
            w.untrack(crate::desktop_settings::opening_changed);
        });
    });
}

impl Installed {
    fn took(&self, rows: Rows) {
        if self.sent.borrow().as_ref() != Some(&rows.catalog) {
            if let Some(adder) = &self.adder {
                adder.opening(rows.catalog.clone());
            }
            *self.sent.borrow_mut() = Some(rows.catalog.clone());
        }
        *self.rows.borrow_mut() = rows;
    }
}

fn read(w: &mut World, i: &Installed) -> Rows {
    let keys = w.sub_keys(i.sub);
    let mut found: Vec<(RecordId, Listed)> = Vec::with_capacity(keys.len());
    for key in keys {
        let record = w
            .store
            .subs
            .get(&i.sub)
            .and_then(|s| s.records.get(&key).copied())
            .unwrap_or(key);
        let extension = i
            .extension
            .map(|f| w.cell(record, f).display())
            .unwrap_or_default();
        let title = i
            .head
            .map(|f| w.cell(record, f).display())
            .unwrap_or_default();
        let Some(uid) = i
            .uids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .uid(record)
            .cloned()
        else {
            continue;
        };
        found.push((
            record,
            Listed {
                uid,
                title,
                rule: parse(&extension),
            },
        ));
    }
    let order = i.order.borrow();
    let rules = order
        .iter()
        .map(|uid| {
            found
                .iter()
                .find(|(_, l)| l.uid == *uid)
                .map(|(_, l)| l.clone())
                .unwrap_or_else(|| Listed {
                    uid: uid.clone(),
                    title: uid.clone(),
                    rule: Err(NOT_LOADED.into()),
                })
        })
        .collect();
    let mut unlisted: Vec<Listed> = found
        .into_iter()
        .map(|(_, l)| l)
        .filter(|l| !order.contains(&l.uid))
        .collect();
    unlisted.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.uid.cmp(&b.uid)));
    Rows {
        catalog: Catalog { rules },
        unlisted,
    }
}

#[allow(
    dead_code,
    reason = "called by the opening rules' list and editor (chunk 5d) once they are installed"
)]
pub fn rows(w: &World) -> Rows {
    w.ext::<Installed>()
        .map(|i| i.rows.borrow().clone())
        .unwrap_or_default()
}

#[allow(
    dead_code,
    reason = "called by the opening rules' list and editor (chunk 5d) once they are installed"
)]
pub fn set_order(w: &mut World, order: Vec<Arc<str>>) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    *i.order.borrow_mut() = order;
    let rows = w.untrack(|w| read(w, &i));
    i.took(rows);
}

#[allow(
    dead_code,
    reason = "called by the opening rules' list and editor (chunk 5d) once they are installed"
)]
pub fn save(
    w: &mut World,
    record: RecordId,
    rule: &Rule,
) -> Result<lince_content::bus::MutationId, String> {
    rule.validate()?;
    let action = serde_json::json!({ "action": "save-opening", "namespace": crate::adapter::opening::RULE, "extension": rule });
    Ok(w.action(Some(record), &action.to_string()))
}

pub fn refresh(w: &mut World) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let fields: Arc<[FieldId]> = [i.extension, i.head].into_iter().flatten().collect();
    w.subscribe(
        i.sub,
        Arc::from(crate::adapter::opening::query(
            crate::adapter::opening::RULE,
        )),
        SubDemand {
            live: true,
            window: 0..MOST,
            fields,
            keys_only: false,
        },
    );
}

pub fn record_of(w: &World, uid: &str) -> Option<RecordId> {
    let i = w.ext::<Installed>()?;
    Some(
        i.uids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .id(uid),
    )
}

pub fn uid_of(w: &World, record: RecordId) -> Option<Arc<str>> {
    let i = w.ext::<Installed>()?;
    i.uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .uid(record)
        .cloned()
}

pub fn reapply(w: &mut World) -> bool {
    let Some(i) = w.ext::<Installed>() else {
        return false;
    };
    let Some(adder) = &i.adder else { return false };
    let command = crate::commands::table()
        .iter()
        .position(|c| &*c.id == REAPPLY)
        .and_then(|index| u16::try_from(index).ok())
        .map_or(0, lince_wire::screen::command::program);
    adder.reapply_opening(command, w.poster())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nucleus::window_opening::Dimension;

    fn rule(app_id: &str, properties: Properties) -> Rule {
        let condition = nucleus::property_rule::PropertyRule {
            property: nucleus::property_rule::Property::ApplicationId,
            value: app_id.into(),
        };
        Rule {
            revision: 1,
            enabled: true,
            match_all: true,
            conditions: vec![condition],
            properties,
        }
    }

    fn listed(uid: &str, rule: Result<Rule, String>) -> Listed {
        Listed {
            uid: Arc::from(uid),
            title: Arc::from(uid),
            rule,
        }
    }

    #[test]
    fn the_first_matching_rule_decides_and_a_broken_rule_stops_the_walk() {
        let wide = Properties {
            width: Some(Dimension::Pixels(1200)),
            ..Properties::default()
        };
        let floating = Properties {
            floating: Some(true),
            ..Properties::default()
        };
        let catalog = Catalog {
            rules: vec![
                listed("r-1", Ok(rule("org.editor", wide.clone()))),
                listed("r-2", Ok(rule("org.term", floating.clone()))),
                listed("r-3", Ok(rule("org.term", wide.clone()))),
            ],
        };
        let d = catalog.decide(Some("org.term"), Some("Terminal"));
        assert_eq!(d.properties, floating);
        assert_eq!(d.matched.map(|m| m.uid), Some(Arc::from("r-2")));
        assert_eq!(catalog.decide(Some("org.other"), None), Decision::default());
        let broken = Catalog {
            rules: vec![
                listed("r-0", Err("it does not read".into())),
                listed("r-2", Ok(rule("org.term", floating))),
            ],
        };
        let d = broken.decide(Some("org.term"), None);
        assert!(d.matched.is_none() && d.warning.is_some());
    }

    #[test]
    fn the_order_is_the_documents_distinct_uids_or_nothing() {
        let doc = |v: serde_json::Value| v.as_object().cloned().expect("an object");
        assert!(order_of(&doc(serde_json::json!({}))).is_empty());
        assert!(
            order_of(&doc(
                serde_json::json!({ "opening_rules": ["not a uid", 4] })
            ))
            .is_empty()
        );
    }
}
