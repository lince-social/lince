//! What these components ask the backend to do, typed: a page sends [`InsightAction::to_json`] with
//! `World::action`, the Program's adapter reads it with [`InsightAction::parse`] and answers with
//! the action's receipt (a refusal carries the backend's reason).

use serde_json::{Value as J, json};
use std::sync::Arc;

/// An action of the Insight components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InsightAction {
    /// Ask the update service to check now (IF13).
    CheckUpdates,
    /// Switch automatic installing (IF14).
    AutomaticUpdates { on: bool },
    /// Download, verify and install the update the last check found (IF15).
    DownloadUpdate,
    /// The sync history keeps `days` days; its entry limit and whether it is stored stay (IF37).
    SyncKeep { days: u32 },
    /// Store the sync history, or stop storing it (IF37).
    SyncHistory { on: bool },
    /// Delete the stored sync history (IF37).
    SyncClear,
    /// Apply a control the Record `record` (its uid) declares (SV71): the adapter reads the
    /// Record's own list and applies the control at that place, nothing the component wrote.
    RecordControl { record: Arc<str>, control: Control },
}

/// A control a Record declares for its source card (SV71), by its place in the Record's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// Set the Record's quantity to the declared value exactly.
    Quantity(u32),
    /// Apply the declared change (an assertion, a retraction or an exact quantity).
    Action(u32),
}

impl InsightAction {
    /// The action as the text `World::action` carries.
    pub fn to_json(&self) -> String {
        match self {
            InsightAction::CheckUpdates => json!({ "insight": "check-updates" }),
            InsightAction::AutomaticUpdates { on } => {
                json!({ "insight": "automatic-updates", "on": on })
            }
            InsightAction::DownloadUpdate => json!({ "insight": "download-update" }),
            InsightAction::SyncKeep { days } => json!({ "insight": "sync-keep", "days": days }),
            InsightAction::SyncHistory { on } => json!({ "insight": "sync-history", "on": on }),
            InsightAction::SyncClear => json!({ "insight": "sync-clear" }),
            InsightAction::RecordControl {
                record,
                control: Control::Quantity(index),
            } => json!({ "insight": "record-control", "record": &**record, "quantity": index }),
            InsightAction::RecordControl {
                record,
                control: Control::Action(index),
            } => json!({ "insight": "record-control", "record": &**record, "change": index }),
        }
        .to_string()
    }

    /// The Insight action `text` names, if it is one.
    pub fn parse(text: &str) -> Option<InsightAction> {
        let v: J = serde_json::from_str(text).ok()?;
        let on = || v.get("on").and_then(J::as_bool);
        Some(match v.get("insight")?.as_str()? {
            "check-updates" => InsightAction::CheckUpdates,
            "automatic-updates" => InsightAction::AutomaticUpdates { on: on()? },
            "download-update" => InsightAction::DownloadUpdate,
            "sync-keep" => InsightAction::SyncKeep {
                days: u32::try_from(v.get("days")?.as_u64()?).ok()?,
            },
            "sync-history" => InsightAction::SyncHistory { on: on()? },
            "sync-clear" => InsightAction::SyncClear,
            "record-control" => {
                let index = |key: &str| {
                    v.get(key)
                        .and_then(J::as_u64)
                        .and_then(|i| u32::try_from(i).ok())
                };
                let control = match (index("quantity"), index("change")) {
                    (Some(i), None) => Control::Quantity(i),
                    (None, Some(i)) => Control::Action(i),
                    _ => return None,
                };
                InsightAction::RecordControl {
                    record: v.get("record")?.as_str().filter(|r| !r.is_empty())?.into(),
                    control,
                }
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_round_trips() {
        let all = [
            InsightAction::CheckUpdates,
            InsightAction::AutomaticUpdates { on: true },
            InsightAction::AutomaticUpdates { on: false },
            InsightAction::DownloadUpdate,
            InsightAction::SyncKeep { days: 30 },
            InsightAction::SyncHistory { on: true },
            InsightAction::SyncClear,
            InsightAction::RecordControl {
                record: "rec_1".into(),
                control: Control::Quantity(2),
            },
            InsightAction::RecordControl {
                record: "rec_1".into(),
                control: Control::Action(0),
            },
        ];
        for a in all {
            assert_eq!(
                InsightAction::parse(&a.to_json()).as_ref(),
                Some(&a),
                "{}",
                a.to_json()
            );
        }
        assert_eq!(
            InsightAction::parse(
                r#"{"insight":"record-control","record":"rec_1","quantity":1,"change":1}"#
            ),
            None
        );
        assert_eq!(
            InsightAction::parse(r#"{"insight":"record-control","record":"","quantity":1}"#),
            None
        );
        assert_eq!(InsightAction::parse(r#"{"life":"timer"}"#), None);
        assert_eq!(InsightAction::parse(r#"{"insight":"sync-keep"}"#), None);
    }
}
