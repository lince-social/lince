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
        self.require_login_actor_on(&mut tx, actor).await?;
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

    /// The authenticated owner can share a single quantity with a reader.
    /// Removing a grant never requires the viewer to remain active.
    pub async fn share_inventory_quantity(
        &self,
        actor: &str,
        viewer: &str,
        lot: &Lot,
        bucket: &Bucket,
        grant: bool,
    ) -> Result<(), EngineError> {
        if actor != lot.owner || actor == viewer || !nucleus::valid_uid(viewer, "r") {
            return Err(EngineError::Forbidden("Inventory unavailable".into()));
        }
        let mut tx = store::write_tx(&self.store.pool).await?;
        self.require_login_actor_on(&mut tx, actor).await?;
        self.require_permission_on(&mut tx, Some(actor), "record:update")
            .await?;
        if grant {
            let graph = crate::access::policy_graph_on(&mut tx, &[lot.resource.clone()])
                .await
                .map_err(crate::record_policy::denied)?;
            for person in [actor, viewer] {
                if !self
                    .readable_on(&mut tx, Some(person), &graph)
                    .await?
                    .contains(&lot.resource)
                {
                    return Err(EngineError::Forbidden("Inventory unavailable".into()));
                }
            }
        }
        let sql = if grant {
            "INSERT OR IGNORE INTO inventory_quantity_grant(owner,viewer,stock,bucket) VALUES(?,?,?,?)"
        } else {
            "DELETE FROM inventory_quantity_grant WHERE owner=? AND viewer=? AND stock=? AND bucket=?"
        };
        let changes = store::sqlx::query(sql)
            .bind(actor)
            .bind(viewer)
            .bind(serde_json::to_string(lot)?)
            .bind(serde_json::to_string(bucket)?)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        if changes > 0 {
            self.notify_query_changed();
        }
        Ok(())
    }

    /// Owner-only lot lineage. No prices or receipt payloads leave the store.
    pub async fn inventory_lineage(
        &self,
        actor: &str,
        lot: &Lot,
    ) -> Result<Vec<String>, EngineError> {
        let mut tx = self.store.pool.begin().await?;
        self.require_login_actor_on(&mut tx, actor).await?;
        let graph = crate::access::policy_graph_on(&mut tx, &[lot.resource.clone()])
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
        let lots=store::sqlx::query_scalar::<_,String>("WITH RECURSIVE chain(lot,parent,depth) AS (
            SELECT lot,parent,0 FROM inventory_origin WHERE owner=? AND resource=? AND lot=?
            UNION ALL SELECT o.lot,o.parent,c.depth+1 FROM inventory_origin o JOIN chain c ON o.lot=c.parent
            WHERE o.owner=? AND o.resource=? AND c.depth<128) SELECT lot FROM chain ORDER BY depth")
            .bind(actor).bind(&lot.resource).bind(&lot.lot).bind(actor).bind(&lot.resource).fetch_all(&mut *tx).await?;
        if lots.len() > 128 {
            return Err(EngineError::Consequence("Invalid inventory lineage".into()));
        }
        Ok(lots)
    }

    /// Minimal quantity projection for tables. Source receipts, prices and other owners' balances
    /// stay private. Callers can use watch_general_query_changes to refresh.
    pub async fn inventory_quantity(
        &self,
        actor: &str,
        lot: &Lot,
        bucket: &Bucket,
    ) -> Result<i128, EngineError> {
        let mut tx = self.store.pool.begin().await?;
        self.require_login_actor_on(&mut tx, actor).await?;
        let targets = vec![lot.resource.clone()];
        let graph = crate::access::policy_graph_on(&mut tx, &targets)
            .await
            .map_err(crate::record_policy::denied)?;
        if actor != lot.owner {
            let allowed:bool=store::sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM inventory_quantity_grant WHERE owner=? AND viewer=? AND stock=? AND bucket=?)")
                .bind(&lot.owner).bind(actor).bind(serde_json::to_string(lot)?).bind(serde_json::to_string(bucket)?)
                .fetch_one(&mut *tx).await?;
            if !allowed
                || !self
                    .readable_on(&mut tx, Some(&lot.owner), &graph)
                    .await?
                    .contains(&lot.resource)
            {
                return Err(EngineError::Forbidden("Inventory unavailable".into()));
            }
        }
        if !self
            .readable_on(&mut tx, Some(actor), &graph)
            .await?
            .contains(&lot.resource)
        {
            return Err(EngineError::Forbidden("Inventory unavailable".into()));
        }
        Ok(inventory::balance_on(&mut tx, lot, bucket).await?)
    }
}
