//! Review an exact piece-count takeoff against individually accepted Transfer occurrences.
//! A reduction can propose cancellation of whole unfulfilled occurrences. The existing
//! Transfer operation owns authority checks, revision checks, participant approval and receipts.
use crate::{
    Engine, EngineError,
    actions::{Action, ActionOutcome},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
#[derive(Debug, Serialize, Deserialize)]
pub struct Occurrence {
    pub transfer: String,
    pub occurrence: String,
    pub transfer_revision: u64,
    pub remaining_pieces: u32,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Requirement {
    pub feature: String,
    pub design_revision: String,
    pub required_pieces: u32,
    pub supply: Vec<Occurrence>,
}
#[derive(Debug, Serialize)]
pub struct Review {
    pub accepted_pieces: u64,
    pub delta_pieces: i64,
    pub cancellation_targets: Vec<String>,
    pub unresolved_pieces: i64,
}
impl Requirement {
    pub fn review(&self) -> Result<Review, String> {
        if self.feature.is_empty() || self.design_revision.is_empty() || self.supply.len() > 4096 {
            return Err("invalid source or supply limit".into());
        }
        let mut seen = BTreeSet::new();
        let mut accepted = 0u64;
        for peg in &self.supply {
            if peg.transfer.is_empty()
                || peg.occurrence.is_empty()
                || peg.remaining_pieces == 0
                || !seen.insert(&peg.occurrence)
            {
                return Err("empty, duplicate or invalid supply peg".into());
            }
            accepted += u64::from(peg.remaining_pieces)
        }
        let delta = i64::from(self.required_pieces) - accepted as i64;
        let mut unresolved = delta;
        let mut targets = vec![];
        // The author lists preferred supply first. Release the least preferred whole pegs first.
        for peg in self.supply.iter().rev() {
            let q = i64::from(peg.remaining_pieces);
            if unresolved <= -q {
                targets.push(peg.occurrence.clone());
                unresolved += q
            }
        }
        Ok(Review {
            accepted_pieces: accepted,
            delta_pieces: delta,
            cancellation_targets: targets,
            unresolved_pieces: unresolved,
        })
    }
    pub fn proposed_action(&self, occurrence: &str, actor: &str) -> Result<Action, String> {
        let review = self.review()?;
        if actor.trim().is_empty()
            || !review
                .cancellation_targets
                .iter()
                .any(|id| id == occurrence)
        {
            return Err("select a reviewed whole-occurrence cancellation".into());
        }
        let peg = self
            .supply
            .iter()
            .find(|p| p.occurrence == occurrence)
            .ok_or("missing supply")?;
        let request_id = serde_json::to_string(&(
            "design-reconciliation-v1",
            &self.feature,
            &self.design_revision,
            &peg.transfer,
            &peg.occurrence,
            peg.transfer_revision,
            peg.remaining_pieces,
        ))
        .map_err(|e| e.to_string())?;
        Ok(Action::ProposeTransferCancellation {
            transfer: peg.transfer.clone(),
            occurrence: peg.occurrence.clone(),
            expected_revision: peg.transfer_revision,
            expected_remaining_quantity: nucleus::DecimalValue::from_integer(
                peg.remaining_pieces.into(),
            ),
            request_id,
            person: Some(actor.to_owned()),
        })
    }
    pub async fn submit(
        &self,
        engine: &Engine,
        occurrence: &str,
        actor: String,
        now: DateTime<Utc>,
    ) -> Result<ActionOutcome, EngineError> {
        let action = self
            .proposed_action(occurrence, &actor)
            .map_err(|message| EngineError::Conflict {
                code: "design_reconciliation_review",
                message,
            })?;
        // The participant acts through the action's `person` and the installed signer, as every
        // Transfer participant does; it is not an access principal of this Cell.
        engine.act_at(action, None, now).await
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_preferred_supply_and_retry_identity() {
        let r = Requirement {
            feature: "beam".into(),
            design_revision: "r2".into(),
            required_pieces: 2,
            supply: [("a", 2), ("b", 3)]
                .into_iter()
                .map(|(id, q)| Occurrence {
                    transfer: "T".into(),
                    occurrence: id.into(),
                    transfer_revision: 1,
                    remaining_pieces: q,
                })
                .collect(),
        };
        let v = r.review().unwrap();
        assert_eq!((v.delta_pieces, v.unresolved_pieces), (-3, 0));
        assert_eq!(v.cancellation_targets, vec!["b"]);
        assert!(r.proposed_action("a", "alice").is_err());
        let action = || serde_json::to_string(&r.proposed_action("b", "alice").unwrap()).unwrap();
        assert_eq!(action(), action());
    }
}
