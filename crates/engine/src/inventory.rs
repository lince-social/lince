//! Actor-scoped lot inventory entry points for accepted work and table refreshes.
use crate::{Engine, EngineError};
use nucleus::inventory::{Bucket, Lot, Operation};
use store::inventory::{self, Receipt};

impl Engine {
    /// The session supplies the authenticated Actor and origin Cell independently of the body.
    pub async fn accept_inventory(
        &self,
        actor: &str,
        cell: &str,
        op: &Operation,
    ) -> Result<Receipt, EngineError> {
        let mut tx = store::write_tx(&self.store.pool).await?;
        self.require_permission_on(&mut tx, Some(actor), "record:update")
            .await?;
        let targets = vec![op.stock.resource.clone(), op.evidence.clone()];
        let graph = crate::access::policy_graph_on(&mut tx, &targets)
            .await
            .map_err(crate::record_policy::denied)?;
        let readable = self.readable_on(&mut tx, Some(actor), &graph).await?;
        if actor != op.stock.owner || targets.iter().any(|r| !readable.contains(r)) {
            return Err(EngineError::Forbidden(
                "Inventory or evidence unavailable".into(),
            ));
        }
        let checkpoint = self
            .record_checkpoint_on(
                &mut tx,
                Some(actor),
                vec![op.stock.resource.clone()],
                protein::authority::Operation::Update,
            )
            .await?;
        let receipt = inventory::accept_on(
            &mut tx,
            actor,
            cell,
            op,
            nucleus::execution::now().timestamp_micros(),
        )
        .await?;
        if receipt.replay {
            tx.rollback().await?;
        } else {
            if let Some(checkpoint) = checkpoint {
                checkpoint
                    .bounded()
                    .finish(
                        &mut tx,
                        std::collections::BTreeSet::from([protein::authority::Property::Quantity]),
                    )
                    .await?;
            }
            tx.commit().await?;
            self.notify_query_changed();
        }
        Ok(receipt)
    }

    /// Minimal owner projection for tables. Source receipts, prices and other owners' balances
    /// stay private. Callers can use watch_general_query_changes to refresh.
    pub async fn inventory_quantity(
        &self,
        actor: &str,
        lot: &Lot,
        bucket: &Bucket,
    ) -> Result<i128, EngineError> {
        let mut tx = self.store.pool.begin().await?;
        let targets = vec![lot.resource.clone()];
        let graph = crate::access::policy_graph_on(&mut tx, &targets)
            .await
            .map_err(crate::record_policy::denied)?;
        if actor != lot.owner
            || !self
                .readable_on(&mut tx, Some(actor), &graph)
                .await?
                .contains(&lot.resource)
        {
            return Err(EngineError::Forbidden("Inventory unavailable".into()));
        }
        Ok(inventory::balance_on(&mut tx, lot, bucket).await?)
    }
}
