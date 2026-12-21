//! Operator grants for local MCP clients. The catalogue and dispatch share
//! one allowlist. New Actions stay private until their effects are reviewed.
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
    pub karma: bool,
    pub manage_commands: bool,
    pub execute_commands: bool,
    /// None means all Records. An empty selection never means all.
    pub records: Option<Vec<String>>,
}

impl Permissions {
    pub fn validate(&self) -> Result<(), String> {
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
        // Inspect the actual deserialized Action, never a name supplied separately.
        let wire = serde_json::to_value(action).map_err(error)?;
        if !self.allows(wire["action"].as_str().unwrap_or_default()) {
            return Err("This Action is outside the paired agent's permissions.".into());
        }
        match action {
            Action::CreateRecord { kind, .. } if *kind != RecordKind::Plain =>
                return Err("Use create-record for plain Records and the dedicated Actions for other objects.".into()),
            // A previously saved program may already have active readers or schedules.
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
        // Constrain the query before execution, including lookups by UID.
        // Nested reads, graph predicates and aggregates could cross the selection.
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
