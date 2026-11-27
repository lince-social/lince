//! The actions the Record tools send that are not field writes: the contract with the Program's
//! adapter, typed, with one source of truth. A tool sends `World::action(record, &action.json())`;
//! the adapter reads it back with [`RecordAction::parse`] and carries it out
//! (`crates/next/src/adapter/records.rs`); the receipt names what it made. Every action is one
//! JSON object under the key `"records"`, so it never collides with another crate's actions.

use lince_content::bus::RecordId;
use serde_json::{json, Value as J};

/// An action of the Record tools.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordAction {
    /// Assigns `person` to `record` (`on`), or takes the assignment back, through the assignment
    /// meaning's assertion (RV42): the adapter refuses with "Assignment meaning unavailable;
    /// inspect feature meanings" when the meaning is not bound.
    Assign { record: RecordId, person: RecordId, on: bool },
}

impl RecordAction {
    /// The JSON a `Request::Action` carries.
    pub fn json(&self) -> String {
        let v = match self {
            RecordAction::Assign { record, person, on } => json!({ "records": { "assign": { "record": record, "person": person, "on": on } } }),
        };
        v.to_string()
    }

    /// The Record action a `Request::Action`'s text names, if it is one.
    pub fn parse(text: &str) -> Option<RecordAction> {
        let v: J = serde_json::from_str(text).ok()?;
        let body = v.get("records")?.as_object()?;
        let (verb, args) = body.iter().next()?;
        let id = |k: &str| args.get(k).and_then(J::as_u64);
        match verb.as_str() {
            "assign" => Some(RecordAction::Assign { record: id("record")?, person: id("person")?, on: args.get("on")?.as_bool()? }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_round_trips() {
        let all = [RecordAction::Assign { record: 7, person: u64::MAX, on: true }, RecordAction::Assign { record: 7, person: 9, on: false }];
        for a in all {
            assert_eq!(RecordAction::parse(&a.json()), Some(a.clone()), "{}", a.json());
        }
        assert_eq!(RecordAction::parse(r#"{"assert":{"record":7}}"#), None, "another crate's action");
        assert_eq!(RecordAction::parse("not json"), None);
    }
}
