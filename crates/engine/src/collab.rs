// non-lean-yet
// Scope: const MAX_OPEN_DOCS, const COMPACT_OPS, const COMPACT_ATOMS, struct OpenDoc.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 177, 191, 226,
//   504, 643.
// - [review: §5 Errors] If exported, use a typed error with preserved causes. Sites encode_update:
//   String (50).
// - [review: §5 Panics] Prove runtime index bounds or use checked access on fallible input. Sites
//   808.
// - [Clippy probe: clippy::as_conversions] Use From or TryFrom when it preserves the conversion
//   contract. Sites 491.
// - [Clippy probe: clippy::clone_on_ref_ptr] Make shared ownership explicit at retained clones.
//   Sites 191, 226.
// - [Clippy probe: clippy::collapsible_if] this `if` statement can be collapsed. Sites 308, 309.
// - [Clippy probe: clippy::expect_used] Check the stated invariant and handle reachable failures.
//   Sites 65, 168, 808.
// - [Clippy probe: clippy::indexing_slicing] Verify bounds or use checked access on fallible
//   inputs. Sites 312, 313, 808.
// - [Clippy probe: clippy::manual_let_else] this could be rewritten as `let...else`. Sites 408.
// - [Clippy probe: clippy::missing_errors_doc] State the observable failure cases for exported
//   functions. Sites 43, 50, 230, 252, 358, 363, 367, 373, 396, 604, 614, 649, 657, 755, 782.
// - [rustc probe: missing_debug_implementations] type does not implement `std::fmt::Debug`;
//   consider adding `#[derive(Debug)]` or a manual implementation. Sites 22.
// - [rustc probe: missing_docs] Document the externally visible contracts where applicable. Sites
//   22, 27, 39, 43, 50, 230, 252, 358, 363, 367, 373, 396, 604, 614, 649, 657, 755, 782, 793.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use loro::{ExportMode, LoroDoc, VersionVector};
use protein::authority::Property;

use crate::collab_guard::{AcceptedDoc, GuardError, Limits, PreparedDelta};
use crate::error::EngineError;

const MAX_OPEN_DOCS: usize = 64;
const COMPACT_OPS: i64 = 100;
const COMPACT_ATOMS: usize = 64 * 1024;

struct OpenDoc {
    doc: Arc<AcceptedDoc>,
    last_used: u64,
}

#[derive(Default)]
pub struct DocRegistry {
    docs: HashMap<String, OpenDoc>,
    tick: u64,
    /// Bumped whenever a document leaves the cache for a write, a write
    /// caches its result, or a document is invalidated. A load that overlaps
    /// any of these is not cached, so a stale document can never be.
    writes: u64,
}

pub fn limits() -> Limits {
    Limits {
        peers: 4096,
        delta_atoms: 1_048_576,
        ..Limits::default()
    }
}

fn refused(error: impl std::fmt::Display) -> EngineError {
    EngineError::Consequence(format!("Collaborative edit refused: {error}"))
}

pub fn encode_version(version: &VersionVector) -> String {
    B64.encode(version.encode())
}

pub fn decode_version(value: &str) -> Result<VersionVector, EngineError> {
    if value.len() > 128 * 1024 {
        return Err(refused("document version is too large"));
    }
    VersionVector::decode(&B64.decode(value).map_err(refused)?).map_err(refused)
}

pub fn encode_update(document: &LoroDoc, before: &VersionVector) -> Result<String, String> {
    let delta = document
        .export_json_updates_without_peer_compression(before, &document.oplog_vv())
        .map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec(&delta).map_err(|error| error.to_string())?;
    if bytes.len() > limits().delta_bytes {
        return Err("Edit exceeds the change size limit".into());
    }
    Ok(B64.encode(bytes))
}

impl crate::Engine {
    pub(crate) fn invalidate_record_doc(&self, uid: &str) {
        let mut registry = self.collab_docs.lock().expect("document registry");
        registry.writes = registry.writes.wrapping_add(1);
        registry.docs.remove(uid);
    }

    pub(crate) async fn stage_record_text_on(
        &self,
        tx: &mut store::sqlx::Transaction<'_, store::sqlx::Sqlite>,
        uid: &str,
        head: Option<&str>,
        body: Option<&str>,
    ) -> Result<(), EngineError> {
        let (previous_head, previous_body): (String, String) = store::sqlx::query_as(
            "SELECT head,body FROM record WHERE uid=? AND deleted_at IS NULL",
        )
        .bind(uid)
        .fetch_one(&mut **tx)
        .await?;
        if body.is_some()
            && (nucleus::component::Document::decode(&previous_body).is_ok()
                || nucleus::canvas::Document::decode(&previous_body).is_ok())
        {
            return Err(refused(
                "Use the composition editor to change an executable document",
            ));
        }
        let stored: Option<(Vec<u8>, i64)> =
            store::sqlx::query_as("SELECT snapshot,through_seq FROM record_doc WHERE record_uid=?")
                .bind(uid)
                .fetch_optional(&mut **tx)
                .await?;
        let through = stored.as_ref().map_or(0, |row| row.1);
        let tail: Vec<String> = store::sqlx::query_scalar("SELECT value FROM sync_op WHERE tbl='record' AND uid=? AND kind IN ('crdt','snapshot') AND seq>? AND value IS NOT NULL ORDER BY seq").bind(uid).bind(through).fetch_all(&mut **tx).await?;
        let has_history = stored.is_some() || !tail.is_empty();
        let updates = tail
            .iter()
            .map(|encoded| B64.decode(encoded).map_err(refused))
            .collect::<Result<Vec<_>, _>>()?;
        // As `load_accepted_doc`: the snapshot and the operations after it at once.
        let accepted = if let Some((snapshot, _)) = stored {
            AcceptedDoc::from_trusted_parts(&snapshot, &updates, &limits()).map_err(refused)?
        } else if updates.is_empty() {
            let doc = LoroDoc::new();
            doc.set_peer_id(seed_peer_id(uid, &previous_head, &previous_body))
                .map_err(refused)?;
            doc.get_text("head")
                .insert(0, &previous_head)
                .map_err(refused)?;
            doc.get_text("body")
                .insert(0, &previous_body)
                .map_err(refused)?;
            doc.commit();
            AcceptedDoc::from_trusted_snapshot(
                &doc.export(ExportMode::Snapshot).map_err(refused)?,
                &limits(),
            )
            .map_err(refused)?
        } else {
            let empty = LoroDoc::new().export(ExportMode::Snapshot).map_err(refused)?;
            AcceptedDoc::from_trusted_parts(&empty, &updates, &limits()).map_err(refused)?
        };
        let cell: String = store::sqlx::query_scalar(
            "SELECT uid FROM record WHERE slug='local-cell' AND kind='device'",
        )
        .fetch_one(&mut **tx)
        .await?;
        let prepared = accepted
            .prepare_text(seed_peer_id(&cell, "author", uid), head, body, &limits())
            .map_err(refused)?;
        let beginning = VersionVector::default();
        let delta = prepared
            .export_updates(if has_history {
                prepared.base_version()
            } else {
                &beginning
            })
            .map_err(refused)?;
        store::sqlx::query(
            "UPDATE record SET head=?,body=?,updated_at=? WHERE uid=? AND deleted_at IS NULL",
        )
        .bind(prepared.head())
        .bind(prepared.body())
        .bind(nucleus::execution::now().to_rfc3339())
        .bind(uid)
        .execute(&mut **tx)
        .await?;
        store::sync_ops::log_local_tx(
            tx,
            "record",
            uid,
            "",
            store::sync_ops::OpKind::Crdt,
            Some(B64.encode(delta)),
        )
        .await?;
        let seq: i64 = store::sqlx::query_scalar("SELECT COALESCE(MAX(seq),0) FROM sync_op")
            .fetch_one(&mut **tx)
            .await?;
        store::record_docs::put_on(tx, uid, prepared.snapshot(), seq).await?;
        Ok(())
    }

    fn cache_doc(&self, uid: &str, doc: Arc<AcceptedDoc>) {
        let mut registry = self.collab_docs.lock().expect("document registry");
        registry.writes = registry.writes.wrapping_add(1);
        Self::insert_doc(&mut registry, uid, doc);
    }

    fn insert_doc(registry: &mut DocRegistry, uid: &str, doc: Arc<AcceptedDoc>) {
        registry.tick = registry.tick.wrapping_add(1);
        let last_used = registry.tick;
        registry.docs.insert(uid.into(), OpenDoc { doc, last_used });
        if registry.docs.len() > MAX_OPEN_DOCS {
            let oldest = registry
                .docs
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(uid, _)| uid.clone());
            if let Some(oldest) = oldest {
                registry.docs.remove(&oldest);
            }
        }
    }

    async fn accepted_doc(&self, uid: &str) -> Result<Arc<AcceptedDoc>, EngineError> {
        let writes = {
            let mut registry = self.collab_docs.lock().map_err(refused)?;
            registry.tick = registry.tick.wrapping_add(1);
            let tick = registry.tick;
            if let Some(entry) = registry.docs.get_mut(uid) {
                entry.last_used = tick;
                return Ok(entry.doc.clone());
            }
            registry.writes
        };
        let doc = Arc::new(self.load_accepted_doc(uid).await?);
        let mut registry = self.collab_docs.lock().map_err(refused)?;
        if registry.writes == writes {
            Self::insert_doc(&mut registry, uid, doc.clone());
        }
        Ok(doc)
    }

    /// The accepted document of a Record, owned, for a change made in place.
    /// It leaves the cache: until the change commits, a reader that needs the
    /// document loads the committed state again, and if the change fails the
    /// document is dropped. When another holder still shares the cached copy,
    /// the document is loaded from the database instead.
    async fn take_accepted_doc(&self, uid: &str) -> Result<AcceptedDoc, EngineError> {
        let cached = {
            let mut registry = self.collab_docs.lock().map_err(refused)?;
            registry.writes = registry.writes.wrapping_add(1);
            registry.docs.remove(uid).map(|entry| entry.doc)
        };
        if let Some(doc) = cached {
            match Arc::try_unwrap(doc) {
                Ok(doc) => return Ok(doc),
                Err(shared) => drop(shared),
            }
        }
        crate::performance::add("record-accepted-document-reloads", 1);
        self.load_accepted_doc(uid).await
    }

    async fn load_accepted_doc(&self, uid: &str) -> Result<AcceptedDoc, EngineError> {
        let stored = store::record_docs::get(&self.store.pool, uid).await?;
        let through = stored.as_ref().map_or(0, |row| row.through_seq);
        let tail = store::record_docs::doc_tail(&self.store.pool, uid, through).await?;
        let updates = tail
            .iter()
            .map(|(_, encoded)| B64.decode(encoded).map_err(refused))
            .collect::<Result<Vec<_>, _>>()?;
        // The snapshot and the operations logged after it are this Cell's own
        // accepted state: imported together, then validated and measured once.
        if let Some(stored) = stored {
            return AcceptedDoc::from_trusted_parts(&stored.snapshot, &updates, &limits())
                .map_err(refused);
        }
        if !updates.is_empty() {
            let empty = LoroDoc::new().export(ExportMode::Snapshot).map_err(refused)?;
            return AcceptedDoc::from_trusted_parts(&empty, &updates, &limits()).map_err(refused);
        }
        // No history yet: the document is seeded from the Record's text.
        let record = store::records::text(&self.store.pool, uid)
            .await?
            .ok_or_else(|| EngineError::UnknownRecord(uid.into()))?;
        let doc = LoroDoc::new();
        doc.set_peer_id(seed_peer_id(uid, &record.head, &record.body))
            .map_err(refused)?;
        for (key, text) in [("head", record.head), ("body", record.body)] {
            doc.get_text(key).insert(0, &text).map_err(refused)?;
        }
        doc.commit();
        let snapshot = doc.export(ExportMode::Snapshot).map_err(refused)?;
        let accepted = AcceptedDoc::from_trusted_snapshot(&snapshot, &limits()).map_err(refused)?;
        store::record_docs::put(&self.store.pool, uid, accepted.snapshot(), 0).await?;
        Ok(accepted)
    }

    pub async fn may_read_record(
        &self,
        subject: Option<&str>,
        uid: &str,
    ) -> Result<bool, EngineError> {
        let Some(subject) = subject else {
            return Ok(true);
        };
        let query = protein::Protein {
            source: protein::Source::Record,
            filter: vec![protein::Predicate::UidEq(uid.into())],
            fields: Some(vec!["uid".into()]),
            include: Default::default(),
            aggregate: None,
            order: vec![],
            limit: Some(1),
        };
        Ok(!protein::execute_for(&self.store, &query, Some(subject))
            .await?
            .is_empty())
    }

    pub async fn record_text_permissions(
        &self,
        actor: Option<&str>,
        uid: &str,
    ) -> Result<BTreeSet<Property>, EngineError> {
        if store::records::get_extension(
            &self.store.pool,
            uid,
            nucleus::social::requests::MESSAGE_NAMESPACE,
        )
        .await?
        .is_some()
        {
            return Ok(BTreeSet::new());
        }
        self.record_property_permissions(
            actor,
            uid,
            BTreeSet::from([Property::Head, Property::Body]),
        )
        .await
    }

    pub(crate) async fn record_property_permissions(
        &self,
        actor: Option<&str>,
        uid: &str,
        requested: BTreeSet<Property>,
    ) -> Result<BTreeSet<Property>, EngineError> {
        if actor.is_some()
            && store::sqlx::query_scalar::<_, bool>(
                crate::record_policy::LOCAL_AUTOMATION_RECORD_QUERY,
            )
            .bind(uid)
            .bind(uid)
            .fetch_one(&self.store.pool)
            .await?
        {
            return Ok(BTreeSet::new());
        }
        self.authorize_action(
            &crate::actions::Action::EditRecordText {
                target: uid.into(),
                head: None,
                body: None,
            },
            actor,
        )
        .await?;
        self.reject_direct_transfer_record_mutation(uid).await?;
        if !self.may_read_record(actor, uid).await? {
            return Err(EngineError::Forbidden("Record is no longer visible".into()));
        }
        let record = store::records::routing(&self.store.pool, uid)
            .await?
            .ok_or_else(|| EngineError::UnknownRecord(uid.into()))?;
        if record.kind == "message" {
            if let Some(metadata) =
                store::records::get_extension(&self.store.pool, uid, "lince.message").await?
            {
                if metadata["state"] == "writing"
                    && actor.is_some_and(|actor| metadata["operator"].as_str() != Some(actor))
                {
                    return Err(EngineError::Forbidden(
                        "Only the message's writer may change it while it is being written".into(),
                    ));
                }
            }
        }
        let both = requested;
        let Some(actor) = actor else {
            return Ok(both);
        };
        let Some(policy) = protein::role_authority::policy_for(
            &self.store,
            actor,
            Some(protein::authority::Operation::Update),
        )
        .await?
        else {
            return Ok(both);
        };
        let mut allowed = BTreeSet::new();
        for grant in policy.grants {
            if grant.operation != protein::authority::Operation::Update {
                continue;
            }
            let query = protein::Protein {
                source: protein::Source::Record,
                filter: vec![protein::Predicate::UidEq(uid.into()), grant.selector],
                fields: Some(vec!["uid".into()]),
                include: Default::default(),
                aggregate: None,
                order: vec![],
                limit: Some(1),
            };
            if !protein::execute_for(&self.store, &query, Some(actor))
                .await?
                .is_empty()
            {
                allowed.extend(grant.properties.intersection(&both).cloned());
            }
        }
        Ok(allowed)
    }

    pub async fn doc_text(&self, uid: &str) -> Result<(String, String), EngineError> {
        let doc = self.accepted_doc(uid).await?;
        Ok((doc.head().into(), doc.body().into()))
    }

    pub async fn collab_snapshot(&self, uid: &str) -> Result<String, EngineError> {
        Ok(self.collab_state(uid).await?.0)
    }

    pub async fn collab_state(&self, uid: &str) -> Result<(String, String), EngineError> {
        let _serial = self.import_lock.lock().await;
        let doc = self.accepted_doc(uid).await?;
        Ok((B64.encode(doc.snapshot()), encode_version(&doc.version())))
    }

    pub async fn collab_since(
        &self,
        uid: &str,
        version: &str,
    ) -> Result<Option<(String, String)>, EngineError> {
        let version = decode_version(version)?;
        let waiting = crate::performance::Span::new("collab-delta-lock-wait");
        let _serial = self.import_lock.lock().await;
        drop(waiting);
        let doc = {
            let _lookup = crate::performance::Span::new("collab-delta-document-await");
            self.accepted_doc(uid).await?
        };
        if doc.version() == version {
            return Ok(None);
        }
        let _export = crate::performance::Span::new("collab-delta-export");
        Ok(Some((
            B64.encode(doc.export_updates(&version).map_err(refused)?),
            encode_version(&doc.version()),
        )))
    }

    pub async fn collab_version(&self, uid: &str) -> Result<String, EngineError> {
        Ok(encode_version(&self.accepted_doc(uid).await?.version()))
    }

    pub(crate) async fn text_update_is_saved(
        &self,
        uid: &str,
        update: &str,
    ) -> Result<bool, EngineError> {
        if update.len() > limits().snapshot_bytes * 2 {
            return Ok(false);
        }
        let raw = match B64.decode(update) {
            Ok(raw) => raw,
            Err(_) => return Ok(false),
        };
        let doc = self.accepted_doc(uid).await?;
        Ok(doc
            .prepare_replica(&raw, &limits())
            .is_ok_and(|prepared| prepared.is_duplicate()))
    }

    async fn persist_text(
        &self,
        uid: &str,
        prepared: PreparedDelta,
        publish: bool,
        actor: Option<&str>,
        incoming: Option<(&crate::sync::WireOp, Option<&str>)>,
        receipt: Option<(&str, &str)>,
    ) -> Result<Option<nucleus::Fact>, EngineError> {
        let _persistence = crate::performance::Span::new("record-canonical-persist-await");
        let operation = receipt
            .map(|(id, _)| crate::performance::Operation::new(id))
            .unwrap_or_default();
        if prepared.is_duplicate() && incoming.is_none() && receipt.is_none() {
            self.cache_doc(uid, Arc::new(prepared.into_accepted_after_commit()));
            return Ok(None);
        }
        let publish = publish && !prepared.is_duplicate();
        let candidate = &prepared;
        let composition = crate::performance::Span::new("record-composition-check-await");
        let previous_body = store::records::body(&self.store.pool, uid).await?;
        if let Some(previous_body) = &previous_body
            && let Ok(previous) = nucleus::component::Document::decode(previous_body)
        {
            let document =
                nucleus::component::Document::decode(candidate.body()).map_err(refused)?;
            if previous.composition.origin.is_some()
                && previous.composition.origin != document.composition.origin
            {
                return Err(refused(
                    "A saved generated composition must retain its origin",
                ));
            }
            let component = nucleus::component::ComponentState::Composition {
                composition: document.composition,
            };
            self.resolve_component_records(&component).await?;
            if publish {
                self.authorize_component(&component, actor).await?;
            }
        }
        if let Some(previous_body) = &previous_body
            && let Ok(previous) = nucleus::canvas::Document::decode(previous_body)
        {
            let mut document =
                nucleus::canvas::Document::decode(candidate.body()).map_err(refused)?;
            if previous.component.origin().is_some()
                && previous.component.origin() != document.component.origin()
            {
                return Err(refused(
                    "A saved generated composition must retain its origin",
                ));
            }
            let registry = self.canvas_registry()?;
            document
                .component
                .validate(&registry, false)
                .map_err(refused)?;
            self.resolve_canvas_component(&mut document.component, actor)
                .await?;
        }
        drop(previous_body);
        drop(composition);
        let has_history: bool = store::sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sync_op WHERE tbl = 'record' AND uid = ? AND kind IN ('crdt', 'snapshot'))").bind(uid).fetch_one(&self.store.pool).await?;
        let beginning = VersionVector::default();
        let exporting = crate::performance::Span::new("record-canonical-delta-export");
        let delta = candidate
            .export_updates(if has_history {
                prepared.base_version()
            } else {
                &beginning
            })
            .map_err(refused)?;
        drop(exporting);
        crate::performance::add("record-canonical-delta-bytes", delta.len() as u64);
        let relay = if let Some((op, _)) = incoming {
            let local = store::cells::local(&self.store.pool).await?;
            let organ_uid = store::records::organ_uid(&self.store.pool, uid).await?;
            !prepared.is_duplicate()
                && local.is_some_and(|local| {
                    op.organ_uid != local.organ_uid
                        && organ_uid.as_deref() == Some(local.organ_uid.as_str())
                })
        } else {
            false
        };
        let signer_wait = crate::performance::Span::new("record-signer-wait");
        let signer = self.signer.lock().await.clone();
        drop(signer_wait);
        let now = nucleus::execution::now();
        let beginning = crate::performance::Span::new("record-canonical-begin-await");
        crate::performance::add("record-canonical-begins", 1);
        operation.mark("record-edit-transaction-queued");
        let mut tx = store::write_tx(&self.store.pool).await?;
        operation.mark("record-edit-transaction-granted");
        drop(beginning);
        let body = crate::performance::Span::new("record-canonical-transaction-body-await");
        let checkpoint = self
            .record_checkpoint_on(
                &mut tx,
                actor,
                vec![uid.into()],
                protein::authority::Operation::Update,
            )
            .await?;
        if let Some((id, payload)) = receipt {
            let original: Option<String> = store::sqlx::query_scalar(
                "SELECT payload FROM record_change_receipt WHERE actor = ? AND change_uid = ?",
            )
            .bind(actor.unwrap_or(""))
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(original) = original {
                if original != payload {
                    return Err(refused("Change identity was already used for another edit"));
                }
                return Ok(None);
            }
            let result = serde_json::json!({"change_id":id,"state":"saved"}).to_string();
            store::sqlx::query("INSERT INTO record_change_receipt (actor, change_uid, record_uid, payload, result) VALUES (?, ?, ?, ?, ?)")
                .bind(actor.unwrap_or("")).bind(id).bind(uid).bind(payload).bind(result).execute(&mut *tx).await?;
        }
        if let Some((op, root)) = incoming {
            store::sqlx::query("INSERT OR IGNORE INTO sync_op (tbl, uid, field, kind, value, hlc, actor_cell, organ_uid, replica_root) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(&op.tbl).bind(&op.uid).bind(&op.field).bind(&op.kind).bind(&op.value)
                .bind(op.hlc).bind(&op.actor_cell).bind(&op.organ_uid).bind(root).execute(&mut *tx).await?;
        }
        store::sqlx::query("UPDATE record SET head = ?, body = ?, updated_at = ? WHERE uid = ? AND deleted_at IS NULL")
            .bind(candidate.head()).bind(candidate.body()).bind(now.to_rfc3339()).bind(uid)
            .execute(&mut *tx).await?
            .rows_affected().checked_sub(1).ok_or_else(|| EngineError::UnknownRecord(uid.into()))?;
        if publish || relay {
            store::sync_ops::log_local_tx(
                &mut tx,
                "record",
                uid,
                "",
                store::sync_ops::OpKind::Crdt,
                Some(B64.encode(&delta)),
            )
            .await?;
        }
        let compact = if prepared.new_atoms() >= COMPACT_ATOMS {
            true
        } else {
            store::record_docs::compaction_due_on(&mut tx, uid, COMPACT_OPS).await?
        };
        if compact {
            let seq: i64 = store::sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) FROM sync_op")
                .fetch_one(&mut *tx)
                .await?;
            store::record_docs::put_on(&mut tx, uid, candidate.snapshot(), seq).await?;
        }
        let fact = if publish {
            crate::append::append_one_in_transaction(
                &mut tx,
                nucleus::NewFact {
                    uid: None,
                    record_uid: uid.into(),
                    delta: nucleus::fact::zero_delta(),
                    at: None,
                    actor_uid: actor.map(str::to_owned),
                    cause: nucleus::Cause::user_edit(),
                    payload: Some("{\"collab\":true}".into()),
                },
                now,
                signer.as_ref(),
            )
            .await?
        } else {
            None
        };
        if let Some(checkpoint) = checkpoint {
            checkpoint.finish(&mut tx, Default::default()).await?;
        }
        drop(body);
        let committing = crate::performance::Span::new("record-canonical-commit-await");
        operation.mark("record-edit-commit-started");
        tx.commit().await?;
        operation.mark("record-edit-committed");
        drop(committing);
        crate::performance::add("record-canonical-commits", 1);
        self.cache_doc(uid, Arc::new(prepared.into_accepted_after_commit()));
        Ok(fact)
    }

    pub async fn write_record_text(
        &self,
        uid: &str,
        head: Option<&str>,
        body: Option<&str>,
    ) -> Result<(), EngineError> {
        self.write_record_text_as(uid, head, body, None).await?;
        Ok(())
    }

    pub async fn write_record_text_as(
        &self,
        uid: &str,
        head: Option<&str>,
        body: Option<&str>,
        actor: Option<&str>,
    ) -> Result<Vec<nucleus::Fact>, EngineError> {
        let permissions = self.record_text_permissions(actor, uid).await?;
        if (head.is_some() && !permissions.contains(&Property::Head))
            || (body.is_some() && !permissions.contains(&Property::Body))
        {
            return Err(EngineError::Forbidden(
                "This text property is not writable".into(),
            ));
        }
        let _serial = self.import_lock.lock().await;
        let cell = store::cells::local(&self.store.pool)
            .await?
            .ok_or_else(|| refused("local Cell is unavailable"))?;
        let doc = self.take_accepted_doc(uid).await?;
        let peer = seed_peer_id(&cell.uid, "author", uid);
        let prepared = doc
            .author_text(peer, head, body, &limits())
            .map_err(refused)?;
        let fact = self
            .persist_text(uid, prepared, true, actor, None, None)
            .await?;
        drop(_serial);
        if let Some(fact) = &fact {
            self.observe_committed_fact(fact.clone(), nucleus::execution::now())
                .await?;
        }
        Ok(fact.into_iter().collect())
    }

    pub async fn apply_client_crdt_update(
        &self,
        uid: &str,
        update: &str,
    ) -> Result<(), EngineError> {
        self.apply_client_crdt_update_as(uid, update, None).await
    }

    pub async fn apply_client_crdt_update_as(
        &self,
        uid: &str,
        update: &str,
        actor: Option<&str>,
    ) -> Result<(), EngineError> {
        self.apply_text_change_as(uid, update, actor, None)
            .await
            .map(|_| ())
    }

    pub(crate) async fn apply_text_change_as(
        &self,
        uid: &str,
        update: &str,
        actor: Option<&str>,
        receipt: Option<(&str, &str)>,
    ) -> Result<Vec<nucleus::Fact>, EngineError> {
        self.access_scope(true, async {
            let permission_check = crate::performance::Span::new("record-text-permissions-await");
            let permissions = self.record_text_permissions(actor, uid).await?;
            drop(permission_check);
            if let Some((id, payload)) = receipt {
                // A change applied before (a request repeated, an edit journaled before a
                // restart) has its stored result: answered without loading the document.
                let original: Option<String> = store::sqlx::query_scalar(
                    "SELECT payload FROM record_change_receipt WHERE actor = ? AND change_uid = ?",
                )
                .bind(actor.unwrap_or(""))
                .bind(id)
                .fetch_optional(&self.store.pool)
                .await?;
                if let Some(original) = original {
                    if original != payload {
                        return Err(refused("Change identity was already used for another edit"));
                    }
                    return Ok(Vec::new());
                }
            }
            if update.len() > limits().delta_bytes * 2 {
                return Err(refused("edit is too large"));
            }
            let raw = B64.decode(update).map_err(refused)?;
            let waiting = crate::performance::Span::new("record-import-lock-wait");
            let _serial = self.import_lock.lock().await;
            drop(waiting);
            let held = crate::performance::Span::new("record-import-lock-hold-await");
            let lookup = crate::performance::Span::new("record-accepted-document-await");
            let doc = self.take_accepted_doc(uid).await?;
            drop(lookup);
            let preparation = crate::performance::Span::new("record-canonical-prepare");
            let prepared = doc
                .apply_delta(&raw, &permissions, &limits())
                .map_err(refused)?;
            drop(preparation);
            let fact = self
                .persist_text(uid, prepared, true, actor, None, receipt)
                .await?;
            drop(_serial);
            drop(held);
            if let Some(fact) = fact {
                self.observe_committed_fact(fact, nucleus::execution::now())
                    .await
            } else {
                Ok(Vec::new())
            }
        })
        .await
    }

    pub(crate) async fn apply_remote_crdt(
        &self,
        uid: &str,
        update: &str,
        _was_snapshot: bool,
    ) -> Result<Result<(), String>, EngineError> {
        if update.len() > limits().snapshot_bytes * 2 {
            return Ok(Err("document is too large".into()));
        }
        let raw = match B64.decode(update) {
            Ok(raw) => raw,
            Err(error) => return Ok(Err(error.to_string())),
        };
        let doc = self.accepted_doc(uid).await?;
        let prepared = match doc.prepare_replica(&raw, &limits()) {
            Ok(prepared) => prepared,
            Err(error) => return Ok(Err(error.to_string())),
        };
        self.persist_text(uid, prepared, false, None, None, None)
            .await?;
        Ok(Ok(()))
    }

    pub(crate) async fn import_text_op(
        &self,
        op: &crate::sync::WireOp,
        root: Option<&str>,
    ) -> Result<bool, EngineError> {
        let update = op
            .value
            .as_deref()
            .ok_or_else(|| refused("missing text operations"))?;
        if update.len() > limits().snapshot_bytes * 2 {
            return Err(refused("document is too large"));
        }
        let doc = self.accepted_doc(&op.uid).await?;
        let prepared = doc
            .prepare_replica(&B64.decode(update).map_err(refused)?, &limits())
            .map_err(refused)?;
        let changed = !prepared.is_duplicate();
        self.persist_text(&op.uid, prepared, false, None, Some((op, root)), None)
            .await?;
        Ok(changed)
    }

    pub async fn compact_doc(&self, uid: &str) -> Result<bool, EngineError> {
        if store::sync_apply::record_deleted(&self.store.pool, uid).await? != Some(false) {
            return Ok(false);
        }
        let doc = self.accepted_doc(uid).await?;
        let seq = store::sync_ops::max_seq(&self.store.pool).await?;
        store::record_docs::put(&self.store.pool, uid, doc.snapshot(), seq).await?;
        let cell = store::cells::local(&self.store.pool)
            .await?
            .ok_or_else(|| refused("Local Cell is unavailable"))?;
        store::sync_ops::append(
            &self.store.pool,
            "record",
            uid,
            "",
            store::sync_ops::OpKind::Snapshot,
            Some(&B64.encode(doc.snapshot())),
            nucleus::hlc::next(),
            &cell.uid,
            &cell.organ_uid,
            None,
            None,
        )
        .await?;
        Ok(true)
    }

    pub async fn compact_stale_docs(&self) -> Result<usize, EngineError> {
        self.compact_changed_docs(false).await
    }

    pub(super) async fn compact_changed_docs(&self, bounded: bool) -> Result<usize, EngineError> {
        let _serial = self.import_lock.lock().await;
        use std::sync::atomic::Ordering::Relaxed;
        let after = self.compaction_checked_seq.load(Relaxed);
        let through = store::sync_ops::max_seq(&self.store.pool).await?;
        if through == after {
            return Ok(0);
        }
        // A dense backlog yields between passes. Sparse journals skip non-document operations.
        let through = if bounded {
            store::sqlx::query_scalar::<_, i64>(
                "SELECT seq FROM sync_op INDEXED BY sync_crdt_seq
                 WHERE tbl='record' AND kind='crdt' AND seq > ? AND seq <= ?
                 ORDER BY seq LIMIT 1 OFFSET 63"
            ).bind(after).bind(through).fetch_optional(&self.store.pool).await?.unwrap_or(through)
        } else { through };
        let stale = store::record_docs::compaction_candidates(
            &self.store.pool, after, through, COMPACT_OPS,
        ).await?;
        let mut count = 0;
        for uid in stale {
            count += usize::from(self.compact_doc(&uid).await?);
        }
        self.compaction_checked_seq.store(through, Relaxed);
        Ok(count)
    }

    pub fn close_record_doc(&self, uid: &str) {
        if let Ok(mut registry) = self.collab_docs.lock() {
            registry.docs.remove(uid);
        }
    }
}

fn seed_peer_id(uid: &str, head: &str, body: &str) -> u64 {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for value in [uid, head, body] {
        hasher.update(value.as_bytes());
        hasher.update([0]);
    }
    let digest = hasher.finalize();
    u64::from_le_bytes(digest[..8].try_into().expect("peer identity")) | 1
}

impl From<GuardError> for EngineError {
    fn from(error: GuardError) -> Self {
        refused(error)
    }
}
