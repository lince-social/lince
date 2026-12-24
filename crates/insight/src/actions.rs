use serde_json::{Value as J, json};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InsightAction {
    CheckUpdates,
    AutomaticUpdates { on: bool },
    DownloadUpdate,
    SyncKeep { days: u32 },
    SyncHistory { on: bool },
    SyncClear,
    RecordControl { record: Arc<str>, control: Control },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Quantity(u32),
    Action(u32),
}

impl InsightAction {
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
