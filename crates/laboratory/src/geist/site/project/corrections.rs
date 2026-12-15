//! Corrections are additional, balanced transactions. A later survey cannot
//! edit an earlier weighing or repair an already consumed descendant in place.
use super::{Change, Digest, Geometry, World, digest, label};
use crate::geist::site::stock::{Boundary, Receipt};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    pub prior_transaction: u64,
    pub prior_receipt: Digest,
    pub evidence: Digest,
    pub reason: String,
    pub expected_ledger: u64,
    pub at_s: u64,
    pub change: Change,
    pub edit: Geometry,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adjustment {
    pub prior_transaction: u64,
    pub prior_receipt: Digest,
    pub evidence: Digest,
    pub reason: String,
    pub transaction: u64,
    pub receipt: Digest,
    pub request: Digest,
}

fn linked(a: &Receipt, b: &Change) -> bool {
    a.change.outputs.iter().any(|product| {
        b.inputs.iter().any(|p| p.lot == product.lot.id && product.lot.grams.contains_key(&p.component))
    })
}

impl World {
    pub(super) fn correct(&mut self, c: Correction) -> Result<(Adjustment, bool), String> {
        let request = digest(&c)?;
        let transaction = c.change.transaction;
        if let Some(prior) = self.corrections.get(&transaction) {
            return if prior.request == request {
                Ok((prior.clone(), false))
            } else {
                Err("Correction transaction already has a different payload".into())
            };
        }
        let ledger = self.ledger.as_ref().ok_or("Missing inventory")?;
        let posted = ledger.postings().iter().find(|r| r.change.transaction == c.prior_transaction)
            .ok_or("Select a posted material receipt")?;
        if !label(&c.reason) || c.evidence == [0; 32]
            || digest(posted)? != c.prior_receipt
            || !matches!(c.change.boundary, Boundary::Internal)
            || !linked(posted, &c.change)
            || ledger.revision() != c.expected_ledger
            || ledger.pending().any(|p| p.transaction == transaction)
        {
            return Err("Reconcile current stock against the original receipt and independent evidence".into());
        }
        // A smaller measured beam must locate the missing fraction, a
        // larger beam draws from additional permitted stock. Normal holds,
        // destination capacity and geometry checks still apply.
        self.lease(c.expected_ledger, c.at_s, c.change.clone())?;
        self.post(c.at_s, &c.change, c.edit)?;
        let receipt = self.stock()?.postings().last()
            .filter(|r| r.change.transaction == transaction)
            .ok_or("Correction did not post an independent receipt")?;
        let adjustment = Adjustment {
            prior_transaction: c.prior_transaction,
            prior_receipt: c.prior_receipt,
            evidence: c.evidence,
            reason: c.reason,
            transaction, receipt: digest(receipt)?, request,
        };
        self.corrections.insert(transaction, adjustment.clone());
        self.validate_corrections()?;
        Ok((adjustment, true))
    }

    pub(super) fn validate_corrections(&self) -> Result<(), String> {
        if self.corrections.is_empty() {
            return Ok(());
        }
        let ledger = self.ledger.as_ref().ok_or("Correction without a ledger")?;
        let mut seen = BTreeMap::<u64, &Receipt>::new();
        let mut checked = 0;
        for r in ledger.postings() {
            if let Some(c) = self.corrections.get(&r.change.transaction) {
                let prior = seen.get(&c.prior_transaction).ok_or("Missing correction source")?;
                if c.transaction != r.change.transaction || digest(*prior)? != c.prior_receipt
                    || digest(r)? != c.receipt || c.evidence == [0; 32] || !label(&c.reason)
                    || c.request == [0; 32] || !linked(prior, &r.change)
                    || !matches!(r.change.boundary, Boundary::Internal)
                {
                    return Err("Corrected material evidence or source chain changed".into());
                }
                checked += 1;
            }
            seen.insert(r.change.transaction, r);
        }
        if checked != self.corrections.len() {
            return Err("Missing or duplicate correction receipt".into());
        }
        Ok(())
    }
}
