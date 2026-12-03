// non-lean-yet
// Scope: struct WireOp, struct OpBatch, fn outgoing_pages, struct Introduction.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 43, 156, 191,
//   471, 605, 606, 626, 733, 767, 847, 884, 910, 985, 986, 989, 994, 997, 1025, 1125, 1128, 1213,
//   1237, 1252, 1297, 1305, 1316, 1401, 1404, 1405, 1408, 1490, 1504, 1511, 1521, 1544, 1549, 1596,
//   1716.
// - [review: §4 API] Check public bool parameters for a named mode or distinct operations. Sites
//   prune_op_log:dry_run (1379).
// - [review: §5 Panics] Prove runtime index bounds or use checked access on fallible input. Sites
//   1125, 1127, 1128.
// - [Clippy probe: clippy::as_conversions] Use From or TryFrom when it preserves the conversion
//   contract. Sites 1321.
// - [Clippy probe: clippy::collapsible_if] this `if` statement can be collapsed. Sites 67, 68, 72,
//   184, 315, 327, 329, 375, 382, 571, 657.
// - [Clippy probe: clippy::exhaustive_enums] Review whether public API evolution requires
//   non_exhaustive. Sites 1104.
// - [Clippy probe: clippy::indexing_slicing] Verify bounds or use checked access on fallible
//   inputs. Sites 79, 1125, 1127, 1128.
// - [Clippy probe: clippy::map_unwrap_or] called `map(<f>).unwrap_or(<a>)` on an `Option` value.
//   Sites 109.
// - [Clippy probe: clippy::match_same_arms] these match arms have identical bodies. Sites 1480,
//   1481.
// - [Clippy probe: clippy::missing_errors_doc] State the observable failure cases for exported
//   functions. Sites 58, 100, 116, 154, 175, 266, 1057, 1071, 1111, 1379, 1383, 1415, 1465.
// - [rustc probe: missing_debug_implementations] type does not implement `std::fmt::Debug`;
//   consider adding `#[derive(Debug)]` or a manual implementation. Sites 1451, 1459.
// - [rustc probe: missing_docs] Document the externally visible contracts where applicable. Sites
//   9, 10, 11, 12, 13, 14, 15, 16, 17, 19, 23, 24, 25, 58, 100, 116, 154, 175, 266, 1048, 1049,
//   1050, 1051, 1052, 1053, 1057, 1071, 1093, 1094, 1095, 1096, 1097, 1098, 1099, 1100, 1104, 1105,
//   1106, 1107, 1111, 1379, 1383, 1415, 1451, 1452, 1453, 1454, 1455, 1459, 1460, 1461, 1465.

use nucleus::{Cause, CauseKind, Fact, NewFact};
use serde::{Deserialize, Serialize};
use store::sync_ops::{self, OpKind, OpRow};

use crate::Engine;
use crate::error::EngineError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireOp {
    pub tbl: String,
    pub uid: String,
    pub field: String,
    pub kind: String,
    pub value: Option<String>,
    pub hlc: i64,
    pub actor_cell: String,
    pub organ_uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact: Option<Fact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpBatch {
    pub from_organ: String,
    pub ops: Vec<WireOp>,
}

fn outgoing_pages(batch: OpBatch) -> Result<Vec<OpBatch>, EngineError> {
    let mut pages = Vec::new();
    let mut page = OpBatch {
        from_organ: batch.from_organ,
        ops: Vec::new(),
    };
    let overhead = nucleus::json::encoded_len(&page)?;
    let mut bytes = overhead;
    for op in batch.ops {
        let size = nucleus::json::encoded_len(&op)? + usize::from(!page.ops.is_empty());
        if !page.ops.is_empty()
            && (bytes.saturating_add(size) > crate::mailbox::MAX_BUNDLE_BYTES / 2
                || page.ops.len() == 128)
        {
            pages.push(OpBatch {
                from_organ: page.from_organ.clone(),
                ops: std::mem::take(&mut page.ops),
            });
            bytes = overhead;
        }
        bytes = bytes.saturating_add(size);
        page.ops.push(op);
    }
    if !page.ops.is_empty() {
        pages.push(page);
    }
    Ok(pages)
}

impl Engine {
    pub async fn hydrate_ops(&self, rows: Vec<OpRow>) -> Result<Vec<WireOp>, EngineError> {
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let fact = if row.kind == "fact" {
                store::facts::get(&self.store.pool, &row.uid).await?
            } else {
                None
            };
            let mut value = row.value;
            if row.tbl == "record_assertion" && row.kind == "set" {
                if let Some(mut assertion) = value
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                {
                    if let Some(predicate_uid) = assertion
                        .get("predicate_uid")
                        .and_then(|item| item.as_str())
                    {
                        if let Some(name) =
                            store::concepts::canonical_name(&self.store.pool, predicate_uid).await?
                        {
                            assertion["predicate_name"] = serde_json::Value::String(name);
                            value = Some(assertion.to_string());
                        }
                    }
                }
            }
            out.push(WireOp {
                tbl: row.tbl,
                uid: row.uid,
                field: row.field,
                kind: row.kind,
                value,
                hlc: row.hlc,
                actor_cell: row.actor_cell,
                organ_uid: row.organ_uid,
                fact,
            });
        }
        Ok(out)
    }

    pub async fn ops_after(
        &self,
        after: i64,
        limit: i64,
    ) -> Result<(Vec<WireOp>, i64), EngineError> {
        let Some(local) = store::organs::local(&self.store.pool).await? else {
            return Ok((Vec::new(), after));
        };
        let rows = sync_ops::after(&self.store.pool, &local.uid, after, limit).await?;
        let head = rows
            .last()
            .map(|row| row.seq)
            .unwrap_or(sync_ops::max_seq(&self.store.pool).await?.max(after));
        Ok((self.hydrate_ops(rows).await?, head))
    }

    pub async fn import_grant_batch(
        &self,
        root: &str,
        batch: &OpBatch,
    ) -> Result<usize, EngineError> {
        let own = store::organs::local(&self.store.pool)
            .await?
            .is_some_and(|organ| organ.uid == batch.from_organ);
        if !own && !store::replica::is_accepted(&self.store.pool, root, &batch.from_organ).await? {
            return Err(EngineError::Consequence(format!(
                "no accepted grant on {root} for organ {}",
                batch.from_organ
            )));
        }
        for op in &batch.ops {
            let existing = match op.tbl.as_str() {
                "record" => store::replica::root_of(&self.store.pool, &op.uid).await?,
                _ => store::replica::root_for_op(&self.store.pool, &op.tbl, &op.uid).await?,
            };
            let known_row = store::records::get(&self.store.pool, &op.uid)
                .await?
                .is_some();
            if (known_row || existing.is_some()) && existing.as_deref() != Some(root) {
                store::organs::quarantine(
                    &self.store.pool,
                    &batch.from_organ,
                    "grant channel targeted a record outside its root",
                    &serde_json::to_string(op).unwrap_or_default(),
                )
                .await?;
                return Err(EngineError::Consequence(
                    "grant channel targeted a record outside its root".into(),
                ));
            }
        }
        self.import_ops(batch, Some(root)).await
    }

    pub async fn import_op_batch(&self, batch: &OpBatch) -> Result<usize, EngineError> {
        let normal = OpBatch {
            from_organ: batch.from_organ.clone(),
            ops: batch
                .ops
                .iter()
                .filter(|op| op.tbl != crate::social::history::TABLE)
                .cloned()
                .collect(),
        };
        let mut imported = self.import_ops(&normal, None).await?;
        for op in batch
            .ops
            .iter()
            .filter(|op| op.tbl == crate::social::history::TABLE)
        {
            imported += self.import_own_conversation(&batch.from_organ, op).await?;
        }
        Ok(imported)
    }

    pub async fn batch_is_saved(&self, batch: &OpBatch) -> Result<bool, EngineError> {
        if !batch
            .ops
            .iter()
            .any(|op| op.tbl == crate::social::history::TABLE)
        {
            return self.plain_batch_is_saved(batch).await;
        }
        for op in &batch.ops {
            if op.tbl == crate::social::history::TABLE {
                if !self.own_conversation_saved(op).await? {
                    return Ok(false);
                }
            }
        }
        let normal = OpBatch {
            from_organ: batch.from_organ.clone(),
            ops: batch
                .ops
                .iter()
                .filter(|op| op.tbl != crate::social::history::TABLE)
                .cloned()
                .collect(),
        };
        self.plain_batch_is_saved(&normal).await
    }

    pub(crate) async fn plain_batch_is_saved(&self, batch: &OpBatch) -> Result<bool, EngineError> {
        for op in &batch.ops {
            if op.tbl == "transfer_replication" {
                if !self.transfer_transaction_saved(op).await? {
                    return Ok(false);
                }
                continue;
            }
            let exists: bool = store::sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sync_op WHERE actor_cell = ? AND hlc = ? AND tbl = ? AND uid = ? AND field = ? AND kind = ?)")
                .bind(&op.actor_cell).bind(op.hlc).bind(&op.tbl).bind(&op.uid).bind(&op.field).bind(&op.kind)
                .fetch_one(&self.store.pool).await?;
            if !exists {
                return Ok(false);
            }
            if op.tbl == "record" && matches!(op.kind.as_str(), "crdt" | "snapshot") {
                let Some(value) = op.value.as_deref() else {
                    return Ok(false);
                };
                if !self.text_update_is_saved(&op.uid, value).await? {
                    return Ok(false);
                }
            } else if op.kind == "fact" {
                let Some(fact) = &op.fact else {
                    return Ok(false);
                };
                let saved: bool = store::sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM fact WHERE uid = ? AND record_uid = ?)",
                )
                .bind(&op.uid)
                .bind(&fact.record_uid)
                .fetch_one(&self.store.pool)
                .await?;
                if !saved {
                    return Ok(false);
                }
            } else if op.tbl == "record_assertion" {
                let saved: Option<String> = store::sqlx::query_scalar(
                    "SELECT value FROM sync_op WHERE actor_cell = ? AND hlc = ?",
                )
                .bind(&op.actor_cell)
                .bind(op.hlc)
                .fetch_one(&self.store.pool)
                .await?;
                let normalize = |raw: Option<&str>| {
                    let mut value = json_value(raw);
                    if let Some(object) = value.as_object_mut() {
                        object.remove("predicate_name");
                    }
                    value
                };
                if normalize(saved.as_deref()) != normalize(op.value.as_deref()) {
                    return Ok(false);
                }
            } else {
                let matches: bool = store::sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sync_op WHERE actor_cell = ? AND hlc = ? AND value IS ?)")
                    .bind(&op.actor_cell).bind(op.hlc).bind(&op.value).fetch_one(&self.store.pool).await?;
                if !matches {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    pub async fn import_mailed_batch(
        &self,
        opened: &crate::seal::OpenedBundle,
    ) -> Result<usize, EngineError> {
        match store::roster::organ_holding_cell(&self.store.pool, &opened.from_cell).await? {
            Some(holder) if holder == opened.batch.from_organ => {}
            Some(_) => {
                return Err(EngineError::Consequence(
                    "mailed batch claims an Organ that does not own the Cell that signed it".into(),
                ));
            }
            None => {
                return Err(EngineError::Consequence(
                    "mailed batch was signed by a Cell no roster we hold names".into(),
                ));
            }
        }
        match &opened.root {
            Some(root) => self.import_grant_batch(root, &opened.batch).await,
            None => self.import_op_batch(&opened.batch).await,
        }
    }

    async fn inadmissible(
        &self,
        batch: &OpBatch,
        op: &WireOp,
    ) -> Result<Option<&'static str>, EngineError> {
        if op.organ_uid != batch.from_organ {
            return Ok(Some("op claims an Organ other than the sending one"));
        }
        if !nucleus::hlc::within_drift(op.hlc) {
            return Ok(Some("op is stamped too far in the future"));
        }
        let existing: Option<(String, String, String, String, Option<String>)> =
            store::sqlx::query_as(
                "SELECT tbl, uid, field, kind, value FROM sync_op WHERE actor_cell = ? AND hlc = ?",
            )
            .bind(&op.actor_cell)
            .bind(op.hlc)
            .fetch_optional(&self.store.pool)
            .await?;
        if let Some((tbl, uid, field, kind, value)) = existing {
            if tbl != op.tbl || uid != op.uid || field != op.field || kind != op.kind {
                return Ok(Some("operation identity was reused for a different change"));
            }
            if !matches!(kind.as_str(), "crdt" | "snapshot" | "fact") {
                let normalize = |raw: Option<&str>| {
                    let mut value = json_value(raw);
                    if tbl == "record_assertion" {
                        if let Some(object) = value.as_object_mut() {
                            object.remove("predicate_name");
                        }
                    }
                    value
                };
                if normalize(value.as_deref()) != normalize(op.value.as_deref()) {
                    return Ok(Some("operation identity has conflicting content"));
                }
            }
        }
        if op.tbl == "record" && matches!(op.field.as_str(), "quantity" | "unit_uid" | "organ_uid")
        {
            if let Some(limit) = store::transfer_stock::get(&self.store.pool, &op.uid).await? {
                if limit.writer != op.actor_cell {
                    return Ok(Some(
                        "stock change comes from a Cell without stock authority",
                    ));
                }
            }
        }
        if op.tbl == "record_extension" && store::people::is_standing_field(&op.field) {
            let ours = store::organs::local(&self.store.pool)
                .await?
                .is_some_and(|organ| organ.uid == batch.from_organ);
            if !ours {
                return Ok(Some(
                    "only this Organ's own Cells may set a Person's standing",
                ));
            }
        }
        if nucleus::social::private_sync_field(&op.tbl, &op.field)
            && store::organs::local(&self.store.pool)
                .await?
                .is_none_or(|organ| organ.uid != batch.from_organ)
        {
            return Ok(Some(
                "private state is synchronized only within its own Organ",
            ));
        }
        if let Some(signed) = self.roster_of(&batch.from_organ).await? {
            if op.tbl == "data_visibility"
                && !signed.roster.cells.iter().any(|cell| {
                    cell.cell_uid == op.actor_cell && cell.may(crate::roster::CAP_WRITE)
                })
            {
                return Ok(Some(
                    "only an authorized writing Cell may synchronize visibility policy",
                ));
            }
            if !signed
                .roster
                .cells
                .iter()
                .any(|cell| cell.cell_uid == op.actor_cell)
            {
                return Ok(Some("op claims a Cell that is not in the sender's roster"));
            }
        } else {
            if let Some(holder) =
                store::roster::organ_holding_cell(&self.store.pool, &op.actor_cell).await?
            {
                if holder != batch.from_organ {
                    return Ok(Some("op claims a Cell that belongs to another Organ"));
                }
            }
            if let Some(ours) = store::cells::local(&self.store.pool).await? {
                if ours.uid == op.actor_cell {
                    return Ok(Some("op claims this Cell as its author"));
                }
            }
        }
        Ok(None)
    }

    async fn log_incoming(
        &self,
        op: &WireOp,
        kind: OpKind,
        from: Option<&str>,
        replica_root: Option<&str>,
    ) -> Result<bool, EngineError> {
        let logged = sync_ops::append(
            &self.store.pool,
            &op.tbl,
            &op.uid,
            &op.field,
            kind,
            op.value.as_deref(),
            op.hlc,
            &op.actor_cell,
            &op.organ_uid,
            from,
            replica_root,
        )
        .await?
        .is_some();
        if logged {
            nucleus::hlc::observe(op.hlc);
        }
        Ok(logged)
    }

    async fn note_overwrite(
        &self,
        op: &WireOp,
        from_organ: &str,
        displaced_by: Option<&str>,
    ) -> Result<(), EngineError> {
        let pool = &self.store.pool;
        let displaced = match op.field.as_str() {
            "head" | "body" | "slug" | "kind" => {
                let sql = format!("SELECT {} AS v FROM record WHERE uid = ?", op.field);
                store::sqlx::query(store::sqlx::AssertSqlSafe(sql))
                    .bind(&op.uid)
                    .fetch_optional(pool)
                    .await?
                    .and_then(|r| store::sqlx::Row::get::<Option<String>, _>(&r, "v"))
            }
            _ => None,
        };
        let ours = store::organs::local(pool).await?.map(|organ| organ.uid);
        let displaced_local = match (displaced_by, &ours) {
            (Some(author), Some(ours)) => author == ours.as_str(),
            _ => false,
        };
        store::record_changes::note_remote_win(
            pool,
            &op.uid,
            &op.field,
            from_organ,
            displaced.as_deref(),
            displaced_local,
        )
        .await?;
        Ok(())
    }

    async fn import_ops(
        &self,
        batch: &OpBatch,
        replica_root: Option<&str>,
    ) -> Result<usize, EngineError> {
        use nucleus::sync::{Activity, Direction, Instance, Outcome, Summary, Update};
        self.sync_service
            .run(
                &self.store,
                Activity {
                    instance: Instance::peer(&batch.from_organ, replica_root),
                    direction: Direction::Incoming,
                    update: Update::Incremental,
                },
                self.import_ops_inner(batch, replica_root),
                |(count, subjects)| {
                    let mut summary = Summary::new(Outcome::Applied, *count);
                    summary.subjects = subjects.clone();
                    summary
                },
            )
            .await
            .map(|(count, _)| count)
    }

    async fn import_ops_inner(
        &self,
        batch: &OpBatch,
        replica_root: Option<&str>,
    ) -> Result<(usize, Vec<String>), EngineError> {
        let mut accept: Option<Vec<String>> = None;
        let mut general_disabled = false;
        if let Some(contact) = store::organs::contact(&self.store.pool, &batch.from_organ).await? {
            if contact.trust == "blocked" {
                return Err(EngineError::Consequence(format!(
                    "organ {} is blocked",
                    batch.from_organ
                )));
            }
            general_disabled = !contact.sync_in;
            accept = contact.accept_fields;
        }
        if let Some(reason) = store::contact_rate::backing_off(
            &self.store.pool,
            &batch.from_organ,
            store::contact_rate::RateKind::Refusal,
        )
        .await?
        {
            return Err(EngineError::Consequence(reason));
        }
        let ours = store::organs::local(&self.store.pool)
            .await?
            .is_some_and(|organ| organ.uid == batch.from_organ);
        if !ours && replica_root.is_none() && general_disabled {
            return Err(EngineError::Forbidden(
                "General replication from this contact is disabled".into(),
            ));
        }
        if !ours && self.roster_of(&batch.from_organ).await?.is_none() {
            store::organs::mark_awaiting_roster(&self.store.pool, &batch.from_organ).await?;
            if store::organs::awaiting_roster_longer_than(
                &self.store.pool,
                &batch.from_organ,
                chrono::Duration::days(crate::ROSTER_GRACE_DAYS),
            )
            .await?
            {
                return Err(EngineError::Consequence(format!(
                    "no device list for organ {} — reconnect to it to finish pairing",
                    batch.from_organ
                )));
            }
        } else {
            store::organs::clear_awaiting_roster(&self.store.pool, &batch.from_organ).await?;
        }
        let _import = self.import_lock.lock().await;
        let signature_keys = if ours && replica_root.is_none() {
            self.transfer_signature_keys(&batch.ops, &batch.from_organ)
                .await?
        } else {
            std::collections::BTreeMap::new()
        };
        let pool = &self.store.pool;
        let from = Some(batch.from_organ.as_str());
        let mut applied = 0usize;
        let mut touched: Vec<String> = Vec::new();
        let mut received_parents = std::collections::BTreeMap::new();
        let mut karma_definitions: Vec<String> = Vec::new();
        for op in &batch.ops {
            if op.tbl == "transfer_replication" {
                if replica_root.is_some() {
                    return Err(EngineError::Forbidden(
                        "private Transfer transactions cannot use an individual grant".into(),
                    ));
                }
                if self
                    .import_transfer_transaction(op, &batch.from_organ)
                    .await?
                {
                    applied += 1;
                }
                continue;
            }
            if !store::sync_ops::op_in_scope(&op.tbl, &op.kind, &op.field, accept.as_deref()) {
                continue;
            }
            if let Some(refusal) = self.inadmissible(batch, op).await? {
                store::organs::quarantine(
                    pool,
                    &batch.from_organ,
                    refusal,
                    &serde_json::to_string(op).unwrap_or_default(),
                )
                .await?;
                continue;
            }
            if replica_root.is_none() {
                if store::replica::root_for_op(pool, &op.tbl, &op.uid)
                    .await?
                    .is_some()
                {
                    store::organs::quarantine(
                        pool,
                        &batch.from_organ,
                        "general feed targeted an individually-replicated record",
                        &serde_json::to_string(op).unwrap_or_default(),
                    )
                    .await?;
                    continue;
                }
            }
            let Some(kind) = OpKind::parse(&op.kind) else {
                store::organs::quarantine(
                    pool,
                    &batch.from_organ,
                    "unknown op kind",
                    &serde_json::to_string(op).unwrap_or_default(),
                )
                .await?;
                continue;
            };
            let before = applied;
            match (op.tbl.as_str(), kind) {
                ("fact", OpKind::Fact) => {
                    if self
                        .import_fact_op(op, &batch.from_organ, replica_root, &signature_keys)
                        .await?
                    {
                        applied += 1;
                        if let Some(fact) = &op.fact {
                            touched.push(fact.record_uid.clone());
                            received_parents.insert(fact.record_uid.clone(), fact.uid.clone());
                        }
                    }
                }
                ("record", OpKind::Set) if op.field.starts_with("property:") => {
                    if store::sync_apply::record_deleted(pool, &op.uid).await? == Some(true) {
                        continue;
                    }
                    store::sync_apply::ensure_record_stub(
                        pool,
                        &op.uid,
                        "plain",
                        &op.organ_uid,
                        replica_root,
                        Some(op.hlc),
                    )
                    .await?;
                    match self.import_property_op(op, replica_root).await {
                        Ok(true) => {
                            applied += 1;
                            touched.push(op.uid.clone());
                        }
                        Ok(false) => {}
                        Err(error) => {
                            store::organs::quarantine(
                                pool,
                                &batch.from_organ,
                                &error.to_string(),
                                &serde_json::to_string(op).unwrap_or_default(),
                            )
                            .await?;
                        }
                    }
                }
                ("record", OpKind::Set) => {
                    let prior =
                        sync_ops::latest_hlc_for_field(pool, "record", &op.uid, &op.field).await?;
                    let displaced_by = match prior {
                        Some(_) => {
                            sync_ops::latest_author_for_field(pool, "record", &op.uid, &op.field)
                                .await?
                        }
                        None => None,
                    };
                    let tomb = sync_ops::latest_hlc_for_field(pool, "record", &op.uid, "").await?;
                    if !self.log_incoming(op, kind, from, replica_root).await? {
                        continue;
                    }
                    if op.hlc <= prior.unwrap_or(i64::MIN) {
                        continue;
                    }
                    if let Some(tomb) = tomb {
                        if op.hlc <= tomb {
                            continue;
                        }
                    }
                    if prior.is_some() {
                        self.note_overwrite(op, &batch.from_organ, displaced_by.as_deref())
                            .await?;
                    }
                    let outcome = self
                        .materialise(Materialise {
                            op,
                            kind,
                            replica_root,
                            undelete: tomb.is_some(),
                        })
                        .await?;
                    let outcome = outcome.unwrap_or_default();
                    applied += outcome.applied;
                    touched.extend(outcome.touched);
                }
                ("record", OpKind::Tombstone) => {
                    let prior = sync_ops::latest_hlc_for_field(pool, "record", &op.uid, "").await?;
                    let latest_set =
                        sync_ops::latest_set_hlc_for_row(pool, "record", &op.uid).await?;
                    if !self.log_incoming(op, kind, from, replica_root).await? {
                        continue;
                    }
                    if op.hlc <= prior.unwrap_or(i64::MIN) {
                        continue;
                    }
                    if op.hlc > latest_set.unwrap_or(i64::MIN) {
                        let outcome = self
                            .materialise(Materialise {
                                op,
                                kind,
                                replica_root,
                                undelete: false,
                            })
                            .await?;
                        let outcome = outcome.unwrap_or_default();
                        applied += outcome.applied;
                        touched.extend(outcome.touched);
                    }
                }
                ("data_visibility", OpKind::Set)
                | ("record_extension", OpKind::Set | OpKind::Tombstone)
                | ("record_assertion", OpKind::Set | OpKind::Tombstone)
                | ("concept", OpKind::Set | OpKind::Tombstone) => {
                    let field = if op.tbl == "record_assertion" {
                        ""
                    } else {
                        &op.field
                    };
                    let prior =
                        sync_ops::latest_hlc_for_field(pool, &op.tbl, &op.uid, field).await?;
                    if !self.log_incoming(op, kind, from, replica_root).await? {
                        continue;
                    }
                    if op.hlc <= prior.unwrap_or(i64::MIN) {
                        continue;
                    }
                    let outcome = self
                        .materialise(Materialise {
                            op,
                            kind,
                            replica_root,
                            undelete: false,
                        })
                        .await?;
                    let outcome = outcome.unwrap_or_default();
                    applied += outcome.applied;
                    touched.extend(outcome.touched);
                    if op.tbl == "record_extension"
                        && store::karma::sync::is_definition_field(&op.field)
                    {
                        karma_definitions.push(op.uid.clone());
                    }
                }
                ("record", OpKind::Crdt | OpKind::Snapshot) => {
                    if op.value.is_none() {
                        store::organs::quarantine(
                            pool,
                            &batch.from_organ,
                            "collab op without a payload",
                            &serde_json::to_string(op).unwrap_or_default(),
                        )
                        .await?;
                        continue;
                    }
                    match store::sync_apply::record_deleted(pool, &op.uid).await? {
                        Some(true) => continue,
                        Some(false) => {}
                        None => {
                            store::sync_apply::ensure_record_stub(
                                pool,
                                &op.uid,
                                "plain",
                                &op.organ_uid,
                                replica_root,
                                Some(op.hlc),
                            )
                            .await?;
                        }
                    }
                    match self.import_text_op(op, replica_root).await {
                        Ok(changed) => {
                            nucleus::hlc::observe(op.hlc);
                            if changed {
                                applied += 1;
                                touched.push(op.uid.clone());
                            }
                        }
                        Err(EngineError::Consequence(reason)) => {
                            store::organs::quarantine(
                                pool,
                                &batch.from_organ,
                                &reason,
                                &serde_json::to_string(op).unwrap_or_default(),
                            )
                            .await?;
                        }
                        Err(other) => return Err(other),
                    }
                }
                _ => {
                    store::organs::quarantine(
                        pool,
                        &batch.from_organ,
                        "op kind does not fit its table",
                        &serde_json::to_string(op).unwrap_or_default(),
                    )
                    .await?;
                }
            }
            if applied > before {
                self.relay_record_change(op, kind, replica_root).await?;
            }
        }
        if !karma_definitions.is_empty() {
            let ours = store::organs::local(pool)
                .await?
                .is_some_and(|organ| organ.uid == batch.from_organ);
            if ours {
                karma_definitions.sort();
                karma_definitions.dedup();
                for record_uid in karma_definitions {
                    if let Err(error) =
                        store::karma::sync::import_definition(pool, &record_uid).await
                    {
                        store::organs::quarantine(
                            pool,
                            &batch.from_organ,
                            "published Karma definition refused",
                            &format!("{record_uid}: {error}"),
                        )
                        .await?;
                    }
                }
            }
        }
        drop(_import);
        if applied > 0 {
            self.notify_karma_deadline_change();
        }
        touched.sort();
        touched.dedup();
        let subjects = touched.iter().take(32).cloned().collect();
        for record_uid in touched {
            if store::records::get_extension(
                pool,
                &record_uid,
                nucleus::social::requests::MESSAGE_NAMESPACE,
            )
            .await?
            .is_some()
            {
                continue;
            }
            if store::records::get(pool, &record_uid).await?.is_some() {
                let parent = received_parents.get(&record_uid).cloned();
                let append = self.append(
                    NewFact {
                        uid: None,
                        record_uid,
                        delta: nucleus::fact::zero_delta(),
                        at: None,
                        actor_uid: None,
                        cause: Cause {
                            kind: CauseKind::Sync,
                            uid: Some(batch.from_organ.clone()),
                        },
                        payload: Some("{\"sync\":true}".to_string()),
                    },
                    nucleus::execution::now(),
                );
                let result = if let Some(parent) = parent {
                    crate::rule_runtime::RECEIVED_PARENT
                        .scope(parent, append)
                        .await
                } else {
                    append.await
                };
                if let Err(error @ EngineError::ExecutionLimit(_)) = result {
                    return Err(error);
                }
            }
        }
        Ok((applied, subjects))
    }

    async fn relay_record_change(
        &self,
        op: &WireOp,
        kind: OpKind,
        root: Option<&str>,
    ) -> Result<(), EngineError> {
        if !matches!(kind, OpKind::Set | OpKind::Tombstone) || op.field.starts_with("property:") {
            return Ok(());
        }
        let Some(local) = store::cells::local(&self.store.pool).await? else {
            return Ok(());
        };
        if op.organ_uid == local.organ_uid {
            return Ok(());
        }
        let subject: Option<String> = match op.tbl.as_str() {
            "record" | "record_extension" => Some(op.uid.clone()),
            "record_assertion" => {
                store::sqlx::query_scalar("SELECT subject_uid FROM record_assertion WHERE uid = ?")
                    .bind(&op.uid)
                    .fetch_optional(&self.store.pool)
                    .await?
            }
            _ => None,
        };
        let Some(subject) = subject else {
            return Ok(());
        };
        let target = root.unwrap_or(&subject);
        let owner: Option<String> =
            store::sqlx::query_scalar("SELECT organ_uid FROM record WHERE uid = ?")
                .bind(target)
                .fetch_optional(&self.store.pool)
                .await?
                .flatten();
        if owner.as_deref() == Some(local.organ_uid.as_str()) {
            store::sync_ops::log_local(
                &self.store.pool,
                &op.tbl,
                &op.uid,
                &op.field,
                kind,
                op.value.clone(),
            )
            .await?;
        }
        Ok(())
    }

    async fn import_fact_op(
        &self,
        op: &WireOp,
        from_organ: &str,
        root: Option<&str>,
        signature_keys: &std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    ) -> Result<bool, EngineError> {
        let pool = &self.store.pool;
        let Some(fact) = &op.fact else {
            store::organs::quarantine(
                pool,
                from_organ,
                "fact op without its fact",
                &serde_json::to_string(op).unwrap_or_default(),
            )
            .await?;
            return Ok(false);
        };
        if fact.uid != op.uid {
            return Err(EngineError::Consequence(
                "Fact identity differs from its operation".into(),
            ));
        }
        if !nucleus::fact::verify_chain_step(fact) {
            store::organs::quarantine(
                pool,
                from_organ,
                "chain step does not verify",
                &serde_json::to_string(fact).unwrap_or_default(),
            )
            .await?;
            return Ok(false);
        }
        if fact.signature.is_some()
            && !crate::trust::verify_fact(&self.store, fact)
                .await
                .unwrap_or(false)
            && !fact.signature.as_ref().is_some_and(|signature| {
                fact.actor_uid
                    .as_ref()
                    .and_then(|actor| signature_keys.get(actor))
                    .is_some_and(|keys| {
                        keys.iter().any(|key| {
                            crate::roster::verify_with(key, fact.hash.as_bytes(), signature)
                        })
                    })
            })
        {
            store::organs::quarantine(
                pool,
                from_organ,
                "signature does not verify",
                &serde_json::to_string(fact).unwrap_or_default(),
            )
            .await?;
            return Ok(false);
        }
        nucleus::hlc::observe(op.hlc);
        store::sync_apply::ensure_record_stub(
            pool,
            &fact.record_uid,
            "plain",
            &op.organ_uid,
            root,
            Some(op.hlc),
        )
        .await?;
        let imported = NewFact {
            uid: Some(fact.uid.clone()),
            record_uid: fact.record_uid.clone(),
            delta: fact.delta,
            at: Some(fact.at),
            actor_uid: fact.actor_uid.clone(),
            cause: Cause {
                kind: CauseKind::Sync,
                uid: Some(from_organ.to_string()),
            },
            payload: fact.payload.clone(),
        };
        let mut news = imported;
        let signer = self.signer.lock().await.clone();
        let mut tx = store::write_tx(&self.store.pool).await?;
        store::sqlx::query("INSERT OR IGNORE INTO sync_op (tbl, uid, field, kind, value, hlc, actor_cell, organ_uid, replica_root) VALUES ('fact', ?, '', 'fact', NULL, ?, ?, ?, ?)")
            .bind(&op.uid).bind(op.hlc).bind(&op.actor_cell).bind(&op.organ_uid).bind(root).execute(&mut *tx).await?;
        if store::facts::exists(&mut tx, &fact.uid).await? {
            let existing = store::facts::get_in_transaction(&mut tx, &fact.uid).await?;
            if existing.is_some_and(|existing| {
                existing.cause.kind != CauseKind::Sync && existing.hash != fact.hash
            }) {
                return Err(EngineError::Consequence(
                    "Fact identity was reused with different original evidence".into(),
                ));
            }
            let imported: bool = store::sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM fact_origin WHERE fact_uid = ?)",
            )
            .bind(&fact.uid)
            .fetch_one(&mut *tx)
            .await?;
            if imported {
                store::facts::retain_origin(&mut tx, fact, &op.organ_uid, &op.actor_cell).await?;
            }
            tx.commit().await?;
            return Ok(false);
        }
        news.actor_uid.get_or_insert_with(|| {
            signer
                .as_ref()
                .map(|s| s.actor_uid.clone())
                .unwrap_or_default()
        });
        let prev = store::facts::last_hash(&mut tx).await?;
        let mut sealed = nucleus::fact::seal(news, &prev, nucleus::execution::now());
        sealed.signature = None;
        store::facts::insert(&mut tx, &sealed).await?;
        store::facts::retain_origin(&mut tx, fact, &op.organ_uid, &op.actor_cell).await?;
        store::records::bump_imported_quantity(
            &mut tx,
            &sealed.record_uid,
            sealed.delta,
            &nucleus::execution::now().to_rfc3339(),
            &op.actor_cell,
        )
        .await?;
        tx.commit().await?;
        let _ = self.bus.send(sealed);
        Ok(true)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Introduction {
    pub organ_uid: String,
    pub slug: Option<String>,
    pub head: String,
    pub base_url: String,
    pub keys: Vec<(String, String)>,
}

impl Engine {
    pub async fn introduction(&self) -> Result<Introduction, EngineError> {
        let organ = store::organs::local(&self.store.pool)
            .await?
            .ok_or_else(|| EngineError::Consequence("no local organ".into()))?;
        let keys = crate::trust::keys_of(&self.store, &organ.uid).await?;
        Ok(Introduction {
            organ_uid: organ.uid,
            slug: organ.slug,
            head: organ.head,
            base_url: organ.base_url,
            keys,
        })
    }

    pub async fn adopt_introduction(
        &self,
        intro: &Introduction,
        proximity: u32,
    ) -> Result<String, EngineError> {
        let uid = store::organs::add_contact(
            &self.store.pool,
            &intro.organ_uid,
            intro.slug.as_deref(),
            &intro.head,
            &intro.base_url,
            proximity,
        )
        .await?;
        for (key_id, public_key) in &intro.keys {
            crate::trust::adopt_key(&self.store, &intro.organ_uid, key_id, public_key).await?;
        }
        Ok(uid)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenPromiseExport {
    pub promise_uid: String,
    pub concept: Option<String>,
    pub unit: Option<String>,
    pub delta: f64,
    pub window_start: Option<String>,
    pub window_end: Option<String>,
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    Mailed,
    Failed(String),
}

#[derive(Default, Debug)]
pub(crate) struct OutboxSchedule {
    pub cursor: Option<String>,
    last_push: std::collections::HashMap<String, tokio::time::Instant>,
}

pub(crate) enum OutboxScope<'a> {
    All,
    Scheduled(&'a mut OutboxSchedule),
    Live { records: &'a [String], contacts: &'a [String] },
}

impl Engine {
    pub async fn drain_outbox<F, Fut>(&self, send: F) -> Result<usize, EngineError>
    where
        F: FnMut(store::organs::Contact, Option<String>, OpBatch) -> Fut,
        Fut: std::future::Future<Output = Delivery>,
    {
        self.drain_outbox_window(OutboxScope::All, send).await
    }

    pub(crate) async fn drain_outbox_window<F, Fut>(&self, scope: OutboxScope<'_>, mut send: F) -> Result<usize, EngineError>
    where
        F: FnMut(store::organs::Contact, Option<String>, OpBatch) -> Fut,
        Fut: std::future::Future<Output = Delivery>,
    {
        let pool = &self.store.pool;
        let Some(from_organ) = store::organs::local(pool).await?.map(|o| o.uid) else {
            return Ok(0);
        };
        let live = matches!(&scope, OutboxScope::Live { .. });
        if !live { crate::share::reconcile_all(self).await?; }
        let mut schedule = None;
        let due = match scope {
            OutboxScope::All => sync_ops::outbox_due(pool).await?,
            OutboxScope::Scheduled(state) => {
                let rows = sync_ops::outbox_window(pool, state.cursor.as_deref()).await?;
                state.cursor = rows.last().map(|row| row.contact_organ.clone());
                state.last_push.retain(|_, last| last.elapsed().as_secs() < 300);
                schedule = Some(state);
                rows
            }
            OutboxScope::Live { records, contacts } => {
                store::sqlx::query_as(
                    "SELECT * FROM sync_outbox INDEXED BY sync_live_outbox WHERE tbl='record' AND kind='crdt'
                     AND uid IN (SELECT value FROM json_each(?))
                     AND contact_organ IN (SELECT value FROM json_each(?))
                     ORDER BY contact_organ,seq LIMIT 64"
                ).bind(serde_json::to_string(records)?).bind(serde_json::to_string(contacts)?)
                    .fetch_all(pool).await?
            }
        };
        let mut sent = 0usize;
        let mut index = 0usize;
        while index < due.len() {
            let contact_uid = due[index].contact_organ.clone();
            let mut rows = Vec::new();
            while index < due.len() && due[index].contact_organ == contact_uid {
                rows.push(due[index].clone());
                index += 1;
            }
            let Some(contact) = store::organs::contact(pool, &contact_uid).await? else {
                sync_ops::outbox_clear_contact(pool, &contact_uid).await?;
                continue;
            };
            if contact.trust == "blocked" {
                sync_ops::outbox_clear_contact(pool, &contact_uid).await?;
                continue;
            }
            if let Some(state) = schedule.as_deref_mut() {
                let interval = contact.catchup_interval_secs.clamp(5, 300) as u64;
                if state.last_push.get(&contact_uid).is_some_and(|last| last.elapsed().as_secs() < interval) {
                    continue;
                }
                state.last_push.insert(contact_uid.clone(), tokio::time::Instant::now());
            }
            if live {
                if contact.delivery() == store::organs::Delivery::Mailbox { continue; }
                crate::share::reconcile_contact(self, &contact).await?;
            }
            let feed = crate::share::open_feed(self, &contact).await?;
            let mut holdings = crate::share::Holdings::default();
            let mut log_rows = Vec::new();
            let mut kept = Vec::new();
            let sequences: Vec<_> = rows.iter().map(|row| row.seq).collect();
            let mut operations = std::collections::HashMap::new();
            for page in sequences.chunks(128) {
                let ops: Vec<sync_ops::OpRow> = store::sqlx::query_as("SELECT * FROM sync_op WHERE seq IN (SELECT value FROM json_each(?))")
                    .bind(serde_json::to_string(page)?).fetch_all(pool).await?;
                operations.extend(ops.into_iter().map(|op| (op.seq, op)));
            }
            for row in rows {
                match operations.remove(&row.seq) {
                    Some(op)
                        if !feed.held_deletion(&op.tbl, &op.uid, &op.field, &op.kind, op.value.as_deref())
                            && store::visibility::op_hidden_from(
                            pool,
                            &feed.hidden,
                            &op.tbl,
                            &op.uid,
                        )
                        .await? =>
                    {
                        sync_ops::outbox_delete(pool, &row).await?;
                    }
                    Some(op) if !contact.sync_out && op.replica_root.is_none() => {
                        sync_ops::outbox_delete(pool, &row).await?;
                    }
                    Some(op)
                        if contact_uid != from_organ
                            && op.tbl == "record_extension"
                            && store::karma::sync::is_definition_field(&op.field) =>
                    {
                        sync_ops::outbox_delete(pool, &row).await?;
                    }
                    Some(op)
                        if contact_uid != from_organ
                            && nucleus::social::private_sync_field(&op.tbl, &op.field) =>
                    {
                        sync_ops::outbox_delete(pool, &row).await?;
                    }
                    Some(op)
                        if contact_uid != from_organ
                            && op.tbl == "record_extension"
                            && store::people::is_standing_field(&op.field) =>
                    {
                        sync_ops::outbox_delete(pool, &row).await?;
                    }
                    Some(op)
                        if op.replica_root.is_none()
                            && !store::sync_ops::op_in_scope(
                                &op.tbl,
                                op.kind.as_str(),
                                &op.field,
                                contact.scope_fields.as_deref(),
                            ) =>
                    {
                        sync_ops::outbox_delete(pool, &row).await?;
                    }
                    Some(op) => {
                        if op.replica_root.is_none() {
                            match crate::share::feed_carries(self, &feed, &op).await? {
                                None => {
                                    sync_ops::outbox_delete(pool, &row).await?;
                                    continue;
                                }
                                Some(records) => holdings.note(&op, records),
                            }
                        }
                        log_rows.push(op);
                        kept.push(row);
                    }
                    None => sync_ops::outbox_delete(pool, &row).await?,
                }
            }
            if kept.is_empty() {
                continue;
            }
            log_rows.sort_by_key(|op| op.seq);
            let mut roots: Vec<Option<String>> = Vec::new();
            for op in &log_rows {
                if !roots.contains(&op.replica_root) {
                    roots.push(op.replica_root.clone());
                }
            }
            let mut outcome = Delivery::Sent;
            let mut delivered_text = Vec::new();
            'roots: for root in roots {
                let slice: Vec<_> = log_rows
                    .iter()
                    .filter(|op| op.replica_root == root)
                    .cloned()
                    .collect();
                let mut operations = self.hydrate_ops(slice).await?;
                for op in &mut operations {
                    if op.tbl == "record" && matches!(op.kind.as_str(), "crdt" | "snapshot") {
                        let version: Option<String> = store::sqlx::query_scalar("SELECT version FROM record_doc_delivery WHERE record_uid = ? AND contact_organ = ?")
                            .bind(&op.uid).bind(&contact_uid).fetch_optional(pool).await?;
                        let version = version.unwrap_or_else(|| {
                            crate::collab::encode_version(&loro::VersionVector::default())
                        });
                        if let Some((update, next_version)) =
                            self.collab_since(&op.uid, &version).await?
                        {
                            op.kind = "crdt".into();
                            op.value = Some(update);
                            delivered_text.push((op.uid.clone(), next_version));
                        } else {
                            op.value = None;
                        }
                    }
                }
                operations.retain(|op| {
                    !(op.tbl == "record"
                        && matches!(op.kind.as_str(), "crdt" | "snapshot")
                        && op.value.is_none())
                });
                if operations.is_empty() {
                    continue;
                }
                let batch = OpBatch {
                    from_organ: from_organ.clone(),
                    ops: operations,
                };
                for batch in outgoing_pages(batch)? {
                    let current = store::organs::contact(pool, &contact_uid).await?;
                    let current = match current {
                        Some(contact)
                            if contact.trust != "blocked"
                                && (root.is_some() || contact.sync_out)
                                && (contact_uid == from_organ
                                    || match root.as_deref() {
                                        Some(root) => {
                                            store::replica::is_accepted(pool, root, &contact_uid)
                                                .await?
                                        }
                                        None => true,
                                    }) =>
                        {
                            contact
                        }
                        _ => {
                            outcome = Delivery::Failed(
                                "The contact or conversation no longer permits delivery".into(),
                            );
                            break 'roots;
                        }
                    };
                    let hidden = self.outgoing_hidden_from_organ(&contact_uid).await?;
                    for op in &batch.ops {
                        if !(op.fact.is_none() && feed.held_deletion(&op.tbl, &op.uid, &op.field, &op.kind, op.value.as_deref()))
                            && store::visibility::op_hidden_from(pool, &hidden, &op.tbl, &op.uid).await?
                        {
                            outcome = Delivery::Failed(
                                "Record permissions changed before delivery".into(),
                            );
                            break 'roots;
                        }
                    }
                    use nucleus::sync::{Activity, Direction, Instance, Outcome, Summary, Update};
                    let activity = Activity {
                        instance: Instance::peer(&contact_uid, root.as_deref()),
                        direction: Direction::Outgoing,
                        update: Update::Incremental,
                    };
                    let count = batch.ops.len();
                    let subjects = batch.ops.iter().map(|op| op.uid.clone()).take(32).collect();
                    let Ok(delivered) = self
                        .sync_service
                        .run(
                            &self.store,
                            activity,
                            async {
                                Ok::<_, std::convert::Infallible>(
                                    send(current, root.clone(), batch).await,
                                )
                            },
                            |delivery| {
                                let (outcome, message) = match delivery {
                                    Delivery::Sent => (Outcome::Delivered, None),
                                    Delivery::Mailed => (
                                        Outcome::Pending,
                                        Some("Waiting in the mailbox for the destination".into()),
                                    ),
                                    Delivery::Failed(reason) => {
                                        (Outcome::Failed, Some(reason.clone()))
                                    }
                                };
                                Summary {
                                    outcome,
                                    count: count as u64,
                                    subjects,
                                    message,
                                }
                            },
                        )
                        .await;
                    match delivered {
                        Delivery::Sent => {}
                        Delivery::Mailed => {
                            if outcome == Delivery::Sent {
                                outcome = Delivery::Mailed;
                            }
                        }
                        failed @ Delivery::Failed(_) => {
                            outcome = failed;
                            break 'roots;
                        }
                    }
                }
            }
            match outcome {
                Delivery::Sent => {
                    for (uid, version) in &delivered_text {
                        let mut tx = store::write_tx(pool).await?;
                        let previous: Option<String> = store::sqlx::query_scalar("SELECT version FROM record_doc_delivery WHERE record_uid = ? AND contact_organ = ?").bind(uid).bind(&contact_uid).fetch_optional(&mut *tx).await?;
                        let mut acknowledged = crate::collab::decode_version(version)?;
                        if let Some(previous) = previous {
                            acknowledged.merge(&crate::collab::decode_version(&previous)?);
                        }
                        store::sqlx::query("INSERT INTO record_doc_delivery (record_uid, contact_organ, version) VALUES (?, ?, ?) ON CONFLICT(record_uid, contact_organ) DO UPDATE SET version = excluded.version")
                            .bind(uid).bind(&contact_uid).bind(crate::collab::encode_version(&acknowledged)).execute(&mut *tx).await?;
                        tx.commit().await?;
                    }
                    // A live edit can pass an older queued delivery. General catch-up
                    // advances the contiguous acknowledgement when that delivery lands.
                    if !live && let Some(high) = kept.iter().map(|row| row.seq).max() {
                        store::organs::advance_peer_acked_seq(pool, &contact_uid, high).await?;
                    }
                    crate::share::note_delivery(self, &contact_uid, &holdings).await?;
                    for row in &kept {
                        sync_ops::outbox_delete(pool, row).await?;
                    }
                    sent += 1;
                }
                Delivery::Mailed => {
                    for row in &kept {
                        sync_ops::outbox_delete(pool, row).await?;
                    }
                    store::organs::mark_mailed(pool, &contact_uid).await?;
                    sent += 1;
                }
                Delivery::Failed(_) => {
                    let attempted: Vec<_> = kept.iter().map(|row| row.seq).collect();
                    store::sqlx::query("UPDATE sync_outbox SET attempts=attempts+1 WHERE contact_organ=? AND seq IN (SELECT value FROM json_each(?))")
                        .bind(&contact_uid).bind(serde_json::to_string(&attempted)?).execute(pool).await?;
                }
            }
        }
        Ok(sent)
    }

    pub async fn prune_op_log(&self, dry_run: bool) -> Result<sync_ops::PruneReport, EngineError> {
        Ok(sync_ops::prune(&self.store.pool, dry_run).await?)
    }

    pub async fn open_promise_export(
        &self,
        subject: &str,
    ) -> Result<Vec<OpenPromiseExport>, EngineError> {
        let visible = store::visibility::visible_targets(&self.store.pool, subject).await?;
        let mut out = Vec::new();
        for p in store::misc::list_promises(&self.store.pool).await? {
            if p.state != nucleus::PromiseState::Open || p.party_uid.is_none() {
                continue;
            }
            let Some(record_uid) = &p.record_uid else {
                continue;
            };
            if !visible.contains(record_uid) {
                continue;
            }
            let record = store::records::get(&self.store.pool, record_uid).await?;
            out.push(OpenPromiseExport {
                promise_uid: p.uid.clone(),
                concept: record
                    .as_ref()
                    .and_then(|r| r.identity_predicate_uid.clone()),
                unit: record.as_ref().and_then(|r| r.unit_uid.clone()),
                delta: p.delta,
                window_start: None,
                window_end: p.window_end.clone(),
                confidence: 0.5,
            });
        }
        Ok(out)
    }

    pub async fn refresh_discovery(
        &self,
        organ_uid: &str,
        fetched: Vec<OpenPromiseExport>,
    ) -> Result<usize, EngineError> {
        let contact = store::organs::contact(&self.store.pool, organ_uid)
            .await?
            .ok_or_else(|| EngineError::UnknownRecord(organ_uid.into()))?;
        if contact.trust == "blocked" {
            return Err(EngineError::Consequence(format!(
                "organ {organ_uid} is blocked"
            )));
        }
        let mut stored = 0;
        for open in fetched {
            store::senses::upsert_remote_open(
                &self.store.pool,
                &store::senses::RemoteOpenRow {
                    promise_uid: open.promise_uid,
                    organ: organ_uid.to_string(),
                    proximity: contact.proximity,
                    concept: open.concept,
                    unit: open.unit,
                    delta: open.delta,
                    window_start: open.window_start,
                    window_end: open.window_end,
                    confidence: open.confidence,
                },
            )
            .await?;
            stored += 1;
        }
        Ok(stored)
    }
}

pub struct Materialise<'a> {
    pub op: &'a WireOp,
    pub kind: OpKind,
    pub replica_root: Option<&'a str>,
    pub undelete: bool,
}

#[derive(Default)]
pub struct Materialised {
    pub applied: usize,
    pub touched: Vec<String>,
}

impl Engine {
    pub async fn materialise(
        &self,
        m: Materialise<'_>,
    ) -> Result<Option<Materialised>, EngineError> {
        let pool = &self.store.pool;
        let Materialise {
            op,
            kind,
            replica_root,
            undelete,
        } = m;
        let stamp = store::sync_apply::Stamp {
            tbl: &op.tbl,
            uid: &op.uid,
            field: match (op.tbl.as_str(), kind) {
                ("record", OpKind::Tombstone) => "",
                ("record_assertion", _) => "",
                _ => &op.field,
            },
            hlc: op.hlc,
        };
        let mut out = Materialised::default();
        match (op.tbl.as_str(), kind) {
            ("data_visibility", OpKind::Set) => {
                let data: nucleus::visibility::Data =
                    serde_json::from_value(serde_json::Value::String(op.field.clone()))?;
                let saved: nucleus::visibility::SavedPolicy =
                    serde_json::from_value(json_value(op.value.as_deref()))?;
                store::sync_apply::ensure_record_stub(
                    pool,
                    &op.uid,
                    "plain",
                    &op.organ_uid,
                    replica_root,
                    Some(op.hlc),
                )
                .await?;
                store::data_visibility::import(pool, &op.uid, data, &saved).await?;
                out.applied += 1;
                out.touched.push(op.uid.clone());
            }
            ("record", OpKind::Set) if op.field.starts_with("property:") => {
                if store::sync_apply::record_deleted(pool, &op.uid).await? != Some(true)
                    && self.materialise_property_op(op).await?
                {
                    out.applied += 1;
                    out.touched.push(op.uid.clone());
                }
            }
            ("record", OpKind::Set) => {
                if (op.field == "head" || op.field == "body")
                    && store::record_docs::has_crdt_history(pool, &op.uid).await?
                {
                    if undelete {
                        store::sync_apply::undelete_record(pool, &op.uid, stamp).await?;
                        out.applied += 1;
                        out.touched.push(op.uid.clone());
                    }
                    return Ok(Some(out));
                }
                let value = json_value(op.value.as_deref());
                store::sync_apply::ensure_record_stub(
                    pool,
                    &op.uid,
                    if op.field == "kind" {
                        value.as_str().unwrap_or("plain")
                    } else {
                        "plain"
                    },
                    &op.organ_uid,
                    replica_root,
                    Some(op.hlc),
                )
                .await?;
                store::sync_apply::set_record_field(
                    pool, &op.uid, &op.field, &value, undelete, stamp,
                )
                .await?;
                out.applied += 1;
                out.touched.push(op.uid.clone());
            }
            ("record", OpKind::Tombstone) => {
                store::sync_apply::tombstone_record(pool, &op.uid, stamp).await?;
                out.applied += 1;
                out.touched.push(op.uid.clone());
            }
            ("record_extension", OpKind::Set | OpKind::Tombstone) => {
                store::sync_apply::ensure_record_stub(
                    pool,
                    &op.uid,
                    "plain",
                    &op.organ_uid,
                    replica_root,
                    Some(op.hlc),
                )
                .await?;
                match op.field.rsplit_once('.') {
                    Some((namespace, key)) => match kind {
                        OpKind::Set => {
                            store::sync_apply::set_extension_key(
                                pool,
                                &op.uid,
                                namespace,
                                key,
                                json_value(op.value.as_deref()),
                                stamp,
                            )
                            .await?;
                        }
                        _ => {
                            store::sync_apply::tombstone_extension_key(
                                pool, &op.uid, namespace, key, stamp,
                            )
                            .await?;
                        }
                    },
                    None => {
                        store::sync_apply::set_extension_whole(
                            pool,
                            &op.uid,
                            &op.field,
                            &json_value(op.value.as_deref()),
                            stamp,
                        )
                        .await?;
                    }
                }
                if op.field == "work" || op.field.starts_with("work.") {
                    self.project_work_registers(&op.uid).await?;
                }
                out.applied += 1;
                out.touched.push(op.uid.clone());
            }
            ("record_assertion", OpKind::Set) => {
                let Some(value) = op
                    .value
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                else {
                    return Ok(Some(out));
                };
                if let Some(subject) = value.get("subject_uid").and_then(|v| v.as_str()) {
                    store::sync_apply::ensure_record_stub(
                        pool,
                        subject,
                        "plain",
                        &op.organ_uid,
                        replica_root,
                        Some(op.hlc),
                    )
                    .await?;
                    out.touched.push(subject.to_string());
                }
                store::sync_apply::upsert_assertion(pool, &op.uid, &value, stamp).await?;
                out.applied += 1;
            }
            ("record_assertion", OpKind::Tombstone) => {
                store::sync_apply::retract_assertion(pool, &op.uid, stamp).await?;
                out.applied += 1;
            }
            ("concept", OpKind::Set) => {
                if op.field == "feature_binding" {
                    let local = store::organs::local(pool)
                        .await?
                        .is_some_and(|organ| organ.uid == op.organ_uid);
                    if local {
                        let binding: nucleus::vocabulary::FeatureBinding =
                            serde_json::from_str(op.value.as_deref().unwrap_or(""))?;
                        if binding.write_concept_uid != op.uid {
                            return Err(EngineError::Consequence(
                                "Feature binding identity mismatch".into(),
                            ));
                        }
                        let mut tx = store::write_tx(pool).await?;
                        let previous =
                            store::vocabulary::feature_binding_on(&mut tx, &binding.feature)
                                .await?;
                        if binding.revision > previous.revision {
                            store::vocabulary::bind_feature_on(
                                &mut tx,
                                &binding,
                                previous.revision,
                            )
                            .await?;
                            store::sqlx::query("UPDATE vocabulary_role SET revision=? WHERE uid=(SELECT role_uid FROM vocabulary_feature WHERE feature=?)").bind(binding.revision).bind(&binding.feature).execute(&mut *tx).await?;
                        }
                        tx.commit().await?;
                        out.applied += 1;
                        self.notify_query_changed();
                    }
                    return Ok(Some(out));
                }
                if op.field == "location_binding" {
                    if op.uid != nucleus::vocabulary::TOPOS_UID {
                        return Err(EngineError::Consequence(
                            "Unknown saved location binding role".into(),
                        ));
                    }
                    let local = store::organs::local(pool)
                        .await?
                        .is_some_and(|organ| organ.uid == op.organ_uid);
                    if local {
                        let binding: nucleus::vocabulary::LocationBinding =
                            serde_json::from_str(op.value.as_deref().unwrap_or(""))?;
                        store::vocabulary::apply_location_binding(pool, &binding).await?;
                        out.applied += 1;
                        self.notify_query_changed();
                    }
                    return Ok(Some(out));
                }
                if op.field == "vocabulary" {
                    let dictionary: nucleus::vocabulary::Dictionary =
                        serde_json::from_str(op.value.as_deref().unwrap_or(""))?;
                    if dictionary.source.concept_uid != op.uid {
                        return Err(EngineError::Consequence(
                            "Vocabulary dictionary identity mismatch".into(),
                        ));
                    }
                    let local = store::organs::local(pool)
                        .await?
                        .is_some_and(|local| local.uid == op.organ_uid);
                    store::vocabulary::apply_dictionary(pool, &dictionary, &op.organ_uid, local)
                        .await?;
                    out.applied += 1;
                    self.notify_query_changed();
                    return Ok(Some(out));
                }
                let name = op
                    .value
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                if !name.is_empty() {
                    store::sync_apply::upsert_concept(pool, &op.uid, &name, &op.organ_uid, stamp)
                        .await?;
                }
                out.applied += 1;
            }
            ("concept", OpKind::Tombstone) => {
                store::sync_apply::delete_concept(pool, &op.uid, stamp).await?;
                out.applied += 1;
            }
            ("record", OpKind::Crdt | OpKind::Snapshot) => {
                let value = op.value.as_deref().unwrap_or_default();
                match self
                    .apply_remote_crdt(&op.uid, value, matches!(kind, OpKind::Snapshot))
                    .await?
                {
                    Ok(()) => {
                        out.applied += 1;
                        out.touched.push(op.uid.clone());
                    }
                    Err(reason) => return Err(EngineError::Consequence(reason)),
                }
            }
            _ => return Ok(None),
        }
        Ok(Some(out))
    }
}

fn json_value(raw: Option<&str>) -> serde_json::Value {
    raw.and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(serde_json::Value::Null)
}
