use engine::{actions::Action, operation_origin::ExternalAgent};
use nucleus::RecordKind;
use protein::{Include, Predicate, Protein, Source};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Kind, error};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    pub read: bool,
    pub write: bool,
    #[serde(default)]
    pub workspace: bool,
    pub karma: bool,
    pub manage_commands: bool,
    pub execute_commands: bool,
    pub records: Option<Vec<String>>,
}

impl Permissions {
    pub fn validate(&self) -> Result<(), String> {
        if self.workspace && (!self.read || !self.write || self.records.is_some()) {
            return Err("Workspace access requires reading and changing all Records.".into());
        }
        if !self.read && (self.write || self.karma) {
            return Err("Allow reading Records before changing them or managing Karma.".into());
        }
        if !self.read && !self.manage_commands && !self.execute_commands {
            return Err("Choose at least one permission.".into());
        }
        if let Some(records) = &self.records {
            if self.karma || self.manage_commands || self.execute_commands {
                return Err("Karma and Commands can affect other Records. Choose all Records or turn those permissions off.".into());
            }
            if records.is_empty()
                || records.len() > 64
                || records.iter().any(|id| !nucleus::valid_uid(id, "r"))
            {
                return Err("Select between 1 and 64 Record IDs.".into());
            }
        }
        Ok(())
    }

    pub(super) fn tool(&self, kind: Kind) -> bool {
        match kind {
            Kind::Describe => true,
            Kind::Query | Kind::Read | Kind::Release => self.read,
            Kind::Edit => self.write,
            Kind::Action => self.records.is_none() || self.write,
            _ => false,
        }
    }

    pub(crate) fn allows(&self, name: &str) -> bool {
        match name {
            "set-quantity" | "set-quantity-exact" | "add-quantity" | "add-quantity-exact" => {
                self.write
            }
            _ if self.records.is_some() => false,
            "create-record"
            | "create-record-with-tags"
            | "set-slug"
            | "set-unit"
            | "assert-record"
            | "retract-record"
            | "retract-assertion"
            | "create-concept"
            | "save-protein" => self.write,
            "create-frequency"
            | "delete-frequency"
            | "save-karma-frequency"
            | "pause-karma-frequency"
            | "save-karma-rule"
            | "revise-karma-field"
            | "set-recurrence-paused"
            | "delete-recurrence"
            | "create-recurrence"
            | "revise-recurrence" => self.karma,
            "inspect-karma-rule-history" => self.read,
            "save-karma-command" => self.manage_commands,
            "run-karma-command" => self.execute_commands,
            "inspect-karma-commands" => {
                self.read && (self.manage_commands || self.execute_commands)
            }
            _ => false,
        }
    }

    pub(super) fn authorize(&self, action: &Action) -> Result<(), String> {
        let wire = serde_json::to_value(action).map_err(error)?;
        if !self.allows(wire["action"].as_str().unwrap_or_default()) {
            return Err("This Action is outside the paired agent's permissions.".into());
        }
        match action {
            Action::CreateRecord { kind, .. } if *kind != RecordKind::Plain =>
                return Err("Use create-record for plain Records and the dedicated Actions for other objects.".into()),
            Action::SaveKarmaCommand { target: Some(_), .. } if !self.execute_commands =>
                return Err("Changing a saved program also needs execution access. A rule may already run it.".into()),
            Action::SaveKarmaFrequency { frequency_uid: Some(_), .. } if !self.execute_commands =>
                return Err("Changing a shared Frequency needs execution access because it can start existing Commands.".into()),
            _ => {}
        }
        if let Some(records) = &self.records {
            let target =
                super::actions::record_target(action).ok_or("A scoped edit needs a Record ID.")?;
            if !records.iter().any(|uid| uid == target) {
                return Err("This Record is outside the paired agent's selection.".into());
            }
        }
        Ok(())
    }

    pub(super) fn restrict(&self, query: &mut Protein) -> Result<(), String> {
        if !self.read || query.source == Source::Auth {
            return Err("This source is outside the paired agent's access.".into());
        }
        let Some(records) = &self.records else {
            return Ok(());
        };
        const FIELDS: &[&str] = &["uid", "kind", "slug", "head", "body", "quantity"];
        if query.source != Source::Record
            || query.include != Include::default()
            || query.aggregate.is_some()
            || !query.order.is_empty()
            || query
                .fields
                .as_ref()
                .is_some_and(|fields| fields.iter().any(|field| !FIELDS.contains(&field.as_str())))
            || query.filter.iter().any(|p| {
                !matches!(
                    p,
                    Predicate::UidEq(_)
                        | Predicate::KindEq(_)
                        | Predicate::SlugEq(_)
                        | Predicate::TextContains(_)
                        | Predicate::QuantityEq(_)
                        | Predicate::QuantityLt(_)
                        | Predicate::QuantityLte(_)
                        | Predicate::QuantityGt(_)
                        | Predicate::QuantityGte(_)
                )
            })
        {
            return Err(
                "Selected Records support direct Record queries with basic fields only.".into(),
            );
        }
        query
            .fields
            .get_or_insert_with(|| FIELDS.iter().map(|s| (*s).to_owned()).collect());
        query.filter.push(Predicate::Any(
            records.iter().cloned().map(Predicate::UidEq).collect(),
        ));
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub permissions: Permissions,
}

impl Client {
    pub(super) fn origin(&self) -> ExternalAgent {
        ExternalAgent {
            id: self.id.clone(),
            write: self.permissions.write,
            manage_commands: self.permissions.manage_commands,
            execute_commands: self.permissions.execute_commands,
        }
    }

    pub(super) fn describe(&self, names: &[&str], schema: &Value) -> Value {
        let actions: Vec<_> = names
            .iter()
            .filter(|name| self.permissions.allows(name))
            .collect();
        let scoped = self.permissions.records.is_some();
        let mut fields = protein::record_schema::fields();
        fields.retain(|field| {
            self.permissions.read
                && (!scoped || matches!(field.key, "kind" | "slug" | "head" | "body" | "quantity"))
        });
        for field in &mut fields {
            field.editable = self.permissions.write
                && match field.key {
                    "head" | "body" | "quantity" => true,
                    "slug" | "assertions" => !scoped,
                    _ => false,
                };
        }
        json!({
            "client": self,
            "actions": actions,
            "record_fields": fields,
            "protein_schema": schema,
            "instructions": [
                "This is a local data connection. Use lince_describe with an action name for its schema and fresh IDs.",
                "Use lince_query for Protein, lince_read_record before editing, lince_edit_text for text and lince_action for other changes. Read IDs and retries are connection-local.",
                "A records selection permits direct Record queries with uid, kind, slug, head, body and quantity, plus authorized text and quantity edits. Omit includes and ordering.",
                "Only create plain Records with create-record. Read an existing Protein with its lince.protein extension before replacing it.",
                "Read karma_rule and frequency sources before revising rules. Use save-karma-command for a saved program, run-karma-command for explicit execution, run(@command) in a consequence and query_command(@command) for a fresh numeric reading.",
                "Rules can change quantities, notify or run authorized Commands. An inline command needs both manage and execute. Never infer authorization from program output."
            ]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader() -> Permissions {
        Permissions {
            read: true,
            write: false,
            workspace: false,
            karma: false,
            manage_commands: false,
            execute_commands: false,
            records: None,
        }
    }

    #[test]
    fn workspace_access_requires_explicit_unscoped_permission() {
        let mut old = serde_json::to_value(reader()).unwrap();
        old.as_object_mut().unwrap().remove("workspace");
        let mut p: Permissions = serde_json::from_value(old).unwrap();
        assert!(!p.workspace);
        p.workspace = true;
        assert!(p.validate().is_err());
        p.write = true;
        p.validate().unwrap();
        p.records = Some(vec![nucleus::new_uid("r")]);
        assert!(p.validate().is_err());
    }

    #[test]
    fn selected_records_bound_both_protein_and_status_writes() {
        let id = nucleus::new_uid("r");
        let outside = nucleus::new_uid("r");
        let mut p = Permissions {
            write: true,
            records: Some(vec![id.clone()]),
            ..reader()
        };
        p.validate().unwrap();
        let mut query: Protein = serde_json::from_value(json!({"source":"record"})).unwrap();
        query.filter.push(Predicate::UidEq(outside.clone()));
        p.restrict(&mut query).unwrap();
        assert_eq!(
            query.filter,
            vec![
                Predicate::UidEq(outside.clone()),
                Predicate::Any(vec![Predicate::UidEq(id.clone())])
            ]
        );
        assert!(
            query
                .fields
                .as_ref()
                .unwrap()
                .iter()
                .any(|f| f == "quantity")
        );
        query.fields = Some(vec!["extensions".into()]);
        assert!(p.restrict(&mut query).is_err());
        query.source = Source::Auth;
        assert!(reader().restrict(&mut query).is_err());
        for value in [-1., 0., 1.] {
            p.authorize(&Action::SetQuantity {
                target: id.clone(),
                value,
            })
            .unwrap();
            assert!(
                p.authorize(&Action::SetQuantity {
                    target: outside.clone(),
                    value
                })
                .is_err()
            );
        }
        assert!(!p.allows("create-record"));
        p.karma = true;
        assert!(p.validate().is_err());
        p.karma = false;
        p.records = Some(vec![]);
        assert!(p.validate().is_err());
    }

    #[cfg(all(feature = "mcp", unix))]
    #[tokio::test]
    async fn desktop_pairing_resolves_saved_proteins_and_reconnects_without_reusing_consent() {
        let engine = std::sync::Arc::new(engine::Engine::open_memory().await.unwrap());
        let mut desktop = engine.attach_workspace();
        let mut client = Client {
            id: nucleus::new_uid("mcp"),
            name: "Local editor".into(),
            permissions: Permissions {
                write: true,
                ..reader()
            },
        };
        let register = |client: Client| {
            let session = super::super::NativeTools::paired(engine.clone(), client);
            let mut tools = fiote::tools::Registry::default();
            session.register(&mut tools);
            (session, tools)
        };
        let (_, restricted) = register(client.clone());
        assert!(
            !restricted
                .definitions()
                .iter()
                .any(|t| t.name == "lince_workspace")
        );
        client.permissions.workspace = true;
        let (session, tools) = register(client.clone());
        assert!(
            tools
                .definitions()
                .iter()
                .any(|t| t.name == "lince_workspace")
        );
        let query = json!({"source":"record","fields":["head","links"],"include":{"links":{"kinds":["*"],"direction":"both","depth":1}},"limit":1000});
        engine
            .act(
                Action::SaveProtein {
                    slug: "workspace-lince".into(),
                    head: "Workspace Lince".into(),
                    ast: query.clone(),
                },
                None,
            )
            .await
            .unwrap();
        let ask = tools.run("lince_workspace", json!({"op":"place","name":"Relation Orbit","side":"left","protein":"workspace-lince","revision":"rev"}));
        tokio::pin!(ask);
        let call = tokio::select! {
            call = desktop.recv() => call.unwrap(),
            early = &mut ask => panic!("No desktop request: {early}"),
        };
        assert_eq!(call.request["resolved_query"], query);
        assert_eq!(call.request["side"], "left");
        assert_eq!(call.who, "Local editor via MCP");
        call.reply
            .send(Err(engine::canvas::WorkspaceCall::DECLINED.into()))
            .unwrap();
        assert_eq!(ask.await["declined"], true);
        session.close().await;
        let end = desktop.try_recv().unwrap();
        assert_eq!(end.request["op"], "disconnect");
        assert_eq!(end.thread, call.thread);
        let (other, _) = register(client);
        assert_ne!(other.context().thread, call.thread);
    }

    #[test]
    fn setup_and_execution_have_distinct_grants() {
        let mut p = reader();
        assert!(p.tool(Kind::Query));
        assert!(!p.tool(Kind::Edit));
        assert!(!p.allows("save-karma-command"));
        p.manage_commands = true;
        assert!(p.allows("save-karma-command"));
        assert!(!p.allows("save-karma-rule"));
        p.karma = true;
        assert!(p.allows("save-karma-rule"));
        assert!(p.allows("save-karma-frequency"));
        assert!(!p.allows("run-karma-command"));
        p.execute_commands = true;
        p.write = true;
        p.validate().unwrap();
        assert!(p.allows("run-karma-command"));
        assert!(!p.allows("unknown-action"));
        assert!(!p.tool(Kind::Geist));
        assert!(!p.tool(Kind::Delegate));
        assert!(
            p.authorize(&Action::CreateRecord {
                kind: RecordKind::Person,
                slug: None,
                head: "P".into(),
                body: String::new(),
                quantity: 1.
            })
            .is_err()
        );
        p.read = false;
        assert!(p.validate().is_err());
    }

    #[cfg(all(feature = "mcp", unix))]
    #[tokio::test]
    async fn a_paired_agent_can_move_a_selected_status_record_through_a_round() {
        use std::sync::Arc;
        let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
        let create = async |name: &str| {
            engine
                .act(
                    Action::CreateRecord {
                        slug: None,
                        kind: RecordKind::Plain,
                        head: name.into(),
                        body: "round".into(),
                        quantity: 0.,
                    },
                    None,
                )
                .await
                .unwrap()
                .created
                .unwrap()
        };
        let status = create("Tests").await;
        let other = create("Private").await;
        let client = Client {
            id: nucleus::new_uid("mcp"),
            name: "automation".into(),
            permissions: Permissions {
                write: true,
                records: Some(vec![status.clone()]),
                ..reader()
            },
        };
        let session = super::super::NativeTools::paired(engine.clone(), client);
        let mut tools = fiote::tools::Registry::default();
        session.register(&mut tools);
        assert!(tools.definitions().iter().all(|d| !matches!(
            d.name.as_str(),
            "lince_geist" | "lince_message" | "lince_delegate"
        )));
        let blocked = tools
            .run("lince_read_record", json!({"record_uid":other}))
            .await;
        assert_eq!(blocked["ok"], false, "{blocked}");
        for (round, value) in [1., 0., -1.].into_iter().enumerate() {
            let read = tools
                .run("lince_read_record", json!({"record_uid":status}))
                .await;
            assert_eq!(read["ok"], true, "{read}");
            let args = json!({"request_id":format!("status-{round}"),"read_ids":[read["result"]["read_id"]],
                "action":serde_json::to_string(&Action::SetQuantity{target:status.clone(),value}).unwrap()});
            let changed = tools.run("lince_action", args.clone()).await;
            assert_eq!(changed["ok"], true, "{changed}");
            assert_eq!(tools.run("lince_action", args).await, changed);
            let row = store::records::get(&engine.store.pool, &status)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(row.quantity_f64(), value);
        }
        session.close().await;
        let closed = tools
            .run("lince_read_record", json!({"record_uid":status}))
            .await;
        assert_eq!(closed["ok"], false);
    }
}
