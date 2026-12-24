use lince_content::bus::RecordId;
use serde_json::{Value as J, json};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordAction {
    Assign {
        record: RecordId,
        person: RecordId,
        on: bool,
    },
    Create {
        identity: Arc<str>,
        head: Arc<str>,
        body: Arc<str>,
        slug: Option<Arc<str>>,
        quantity: Option<Arc<str>>,
        start: Option<Arc<str>>,
        due: Option<Arc<str>>,
        estimate: Option<Arc<str>>,
        assertions: Vec<DraftAssertion>,
        assignees: Vec<Arc<str>>,
        logs: Vec<(Arc<str>, Option<Arc<str>>)>,
    },
    CreateCommand {
        head: Arc<str>,
        slug: Option<Arc<str>>,
        script: Arc<str>,
    },
    SaveSchema {
        schema: Option<u64>,
        revision: u64,
        definition: Arc<str>,
    },
    SaveProtein {
        slug: Arc<str>,
        name: Arc<str>,
        query: Arc<str>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftAssertion {
    pub predicate: Arc<str>,
    pub object: Option<Arc<str>>,
    pub quantity: Option<Arc<str>>,
    pub unit: Option<Arc<str>>,
}

impl DraftAssertion {
    pub fn from_entry(entry: &str) -> Option<DraftAssertion> {
        let v: J = serde_json::from_str(entry).ok()?;
        let text = |k: &str| {
            v.get(k)
                .and_then(J::as_str)
                .filter(|t| !t.is_empty())
                .map(Arc::from)
        };
        Some(DraftAssertion {
            predicate: text("pinned").or_else(|| text("concept"))?,
            object: text("target").or_else(|| text("address")),
            quantity: text("amount"),
            unit: text("unit"),
        })
    }
}

impl RecordAction {
    pub fn json(&self) -> String {
        let v = match self {
            RecordAction::Assign { record, person, on } => {
                json!({ "records": { "assign": { "record": record, "person": person, "on": on } } })
            }
            RecordAction::Create {
                identity,
                head,
                body,
                slug,
                quantity,
                start,
                due,
                estimate,
                assertions,
                assignees,
                logs,
            } => json!({ "records": { "create": {
                "identity": &**identity, "head": &**head, "body": &**body, "slug": slug.as_deref(), "quantity": quantity.as_deref(),
                "start": start.as_deref(), "due": due.as_deref(), "estimate": estimate.as_deref(),
                "assertions": assertions.iter().map(|a| json!({ "predicate": &*a.predicate, "object": a.object.as_deref(), "quantity": a.quantity.as_deref(), "unit": a.unit.as_deref() })).collect::<Vec<_>>(),
                "assignees": assignees.iter().map(|a| &**a).collect::<Vec<_>>(),
                "logs": logs.iter().map(|(s, e)| json!([&**s, e.as_deref()])).collect::<Vec<_>>(),
            } } }),
            RecordAction::CreateCommand { head, slug, script } => {
                json!({ "records": { "create_command": { "head": &**head, "slug": slug.as_deref(), "script": &**script } } })
            }
            RecordAction::SaveSchema {
                schema,
                revision,
                definition,
            } => {
                json!({ "records": { "save_schema": { "schema": schema, "revision": revision, "definition": &**definition } } })
            }
            RecordAction::SaveProtein { slug, name, query } => {
                json!({ "records": { "save_protein": { "slug": &**slug, "name": &**name, "query": &**query } } })
            }
        };
        v.to_string()
    }

    pub fn parse(text: &str) -> Option<RecordAction> {
        let v: J = serde_json::from_str(text).ok()?;
        let body = v.get("records")?.as_object()?;
        let (verb, args) = body.iter().next()?;
        let id = |k: &str| args.get(k).and_then(J::as_u64);
        let text = |k: &str| args.get(k).and_then(J::as_str).map(Arc::from);
        match verb.as_str() {
            "assign" => Some(RecordAction::Assign {
                record: id("record")?,
                person: id("person")?,
                on: args.get("on")?.as_bool()?,
            }),
            "create" => Some(RecordAction::Create {
                identity: text("identity")?,
                head: text("head")?,
                body: text("body")?,
                slug: text("slug"),
                quantity: text("quantity"),
                start: text("start"),
                due: text("due"),
                estimate: text("estimate"),
                assertions: args
                    .get("assertions")
                    .and_then(J::as_array)
                    .map(|all| {
                        let part = |a: &J, k: &str| a.get(k).and_then(J::as_str).map(Arc::from);
                        all.iter()
                            .filter_map(|a| {
                                Some(DraftAssertion {
                                    predicate: part(a, "predicate")?,
                                    object: part(a, "object"),
                                    quantity: part(a, "quantity"),
                                    unit: part(a, "unit"),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                assignees: args
                    .get("assignees")?
                    .as_array()?
                    .iter()
                    .filter_map(|a| a.as_str().map(Arc::from))
                    .collect(),
                logs: args
                    .get("logs")?
                    .as_array()?
                    .iter()
                    .filter_map(|l| {
                        Some((
                            Arc::from(l.get(0)?.as_str()?),
                            l.get(1).and_then(J::as_str).map(Arc::from),
                        ))
                    })
                    .collect(),
            }),
            "create_command" => Some(RecordAction::CreateCommand {
                head: text("head")?,
                slug: text("slug"),
                script: text("script")?,
            }),
            "save_schema" => Some(RecordAction::SaveSchema {
                schema: id("schema"),
                revision: id("revision")?,
                definition: text("definition")?,
            }),
            "save_protein" => Some(RecordAction::SaveProtein {
                slug: text("slug")?,
                name: text("name")?,
                query: text("query")?,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_round_trips() {
        let needs = DraftAssertion {
            predicate: "c_needs".into(),
            object: Some("r_dairy".into()),
            quantity: Some("2".into()),
            unit: None,
        };
        let create = RecordAction::Create {
            identity: "r_new".into(),
            head: " Buy milk ".into(),
            body: "".into(),
            slug: Some("milk".into()),
            quantity: None,
            start: Some("2026-11-28".into()),
            due: None,
            estimate: Some("30".into()),
            assertions: vec![needs],
            assignees: vec!["@ana".into()],
            logs: vec![("2026-11-27T09:00:00-03:00".into(), None)],
        };
        let new_schema = RecordAction::SaveSchema {
            schema: None,
            revision: 0,
            definition: r#"{"name":"Task","fields":[]}"#.into(),
        };
        let saved_schema = RecordAction::SaveSchema {
            schema: Some(42),
            revision: 3,
            definition: r#"{"name":"Task \"2\"","fields":[]}"#.into(),
        };
        let protein = RecordAction::SaveProtein {
            slug: "open-tasks".into(),
            name: "Open tasks".into(),
            query: r#"{"source":"record","where":[]}"#.into(),
        };
        let command = RecordAction::CreateCommand {
            head: "Build".into(),
            slug: Some("build".into()),
            script: "make -j4\n".into(),
        };
        let unnamed = RecordAction::CreateCommand {
            head: "Command".into(),
            slug: None,
            script: "".into(),
        };
        let all = [
            RecordAction::Assign {
                record: 7,
                person: u64::MAX,
                on: true,
            },
            RecordAction::Assign {
                record: 7,
                person: 9,
                on: false,
            },
            create,
            command,
            unnamed,
            new_schema,
            saved_schema,
            protein,
        ];
        for a in all {
            assert_eq!(
                RecordAction::parse(&a.json()),
                Some(a.clone()),
                "{}",
                a.json()
            );
        }
        assert_eq!(
            RecordAction::parse(r#"{"assert":{"record":7}}"#),
            None,
            "another crate's action"
        );
        assert_eq!(RecordAction::parse("not json"), None);
    }

    #[test]
    fn a_draft_editors_entry_is_an_assertion_to_create_with() {
        let pinned = DraftAssertion::from_entry(
            r#"{"concept":"needs","pinned":"c_needs","target":"r_dairy","address":null,"amount":"2","unit":null}"#,
        );
        assert_eq!(
            pinned,
            Some(DraftAssertion {
                predicate: "c_needs".into(),
                object: Some("r_dairy".into()),
                quantity: Some("2".into()),
                unit: None
            })
        );
        let named = DraftAssertion::from_entry(
            r#"{"concept":"see","pinned":null,"target":null,"address":"https://example.org","amount":null,"unit":null}"#,
        );
        assert_eq!(
            named.map(|a| (a.predicate, a.object)),
            Some(("see".into(), Some("https://example.org".into())))
        );
        assert_eq!(
            DraftAssertion::from_entry(r#"{"concept":"","pinned":null}"#),
            None,
            "no concept: nothing to assert"
        );
    }
}
