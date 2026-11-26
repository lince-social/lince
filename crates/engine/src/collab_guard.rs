// non-lean-yet
// Scope: struct Limits, enum GuardError, struct AcceptedDoc, struct PreparedDelta.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 189, 211, 266,
//   314, 352, 815, 838, 856.
// - [review: §5 Errors] Check discarded error causes and preserve useful context. Sites 127, 141,
//   183, 217, 228, 234, 240, 256, 265, 312, 361, 508, 520, 563, 685, 766, 926, 1027, 1045, 1073,
//   1137, 1154.
// - [review: §5 Panics] Prove runtime index bounds or use checked access on fallible input. Sites
//   943.
// - [review: §5 Panics] Verify panic isolation boundary and preserve the failure contract. Sites
//   496, 500.
// - [Clippy probe: clippy::as_conversions] Use From or TryFrom when it preserves the conversion
//   contract. Sites 174, 185, 337, 441, 581, 592, 595, 646, 687, 717, 729, 735, 744, 746, 773, 828,
//   829, 837, 840, 843, 852, 855, 859, 861, 878, 889, 905, 980, 1903, 2594.
// - [Clippy probe: clippy::cast_possible_truncation] Prove the bounds or use a checked conversion.
//   Sites 337, 744, 837, 840, 843, 852, 855, 859, 861, 878, 905, 980.
// - [Clippy probe: clippy::cast_sign_loss] Prove the sign or preserve behavior with an explicit
//   conversion. Sites 687, 717, 744, 746, 773, 828, 829, 889.
// - [Clippy probe: clippy::collapsible_if] this `if` statement can be collapsed. Sites 940.
// - [Clippy probe: clippy::exhaustive_enums] Review whether public API evolution requires
//   non_exhaustive. Sites 51.
// - [Clippy probe: clippy::indexing_slicing] Verify bounds or use checked access on fallible
//   inputs. Sites 943, 1318, 1324, 1696, 1714, 1803, 1809, 1820, 1826, 1827, 1839, 1840, 1852,
//   1857, 1864, 1865, 1885, 1889, 1895, 1896, 1915, 1916, 1922, 1933, 1935, 1948, 1953, 1955, 1956,
//   1957, 1958, 1959, 1980, 1986, 2024, 2110, 2129, 2155, 2161, 2408, 2411, 2428, 2437, 2446, 2447,
//   2448, 2449, 2470, 2482, 2488, 2489, 2506, 2512, 2513, 2514, 2515, 2516, 2517, 2524, 2525, 2526,
//   2541, 2542, 2543, 2544, 2545, 2546, 2569.
// - [Clippy probe: clippy::manual_let_else] this could be rewritten as `let...else`. Sites 1548.
// - [Clippy probe: clippy::map_err_ignore] Preserve relevant causes and context at the boundary.
//   Sites 127, 141, 183, 217, 228, 234, 240, 256, 265, 312, 361, 508, 520, 563, 685, 766, 926,
//   1027, 1045, 1073, 1137, 1154.
// - [Clippy probe: clippy::missing_errors_doc] State the observable failure cases for exported
//   functions. Sites 102, 106, 134, 214, 220, 249, 279, 403.
// - [Clippy probe: clippy::panic] `panic` should not be present in production code. Sites 1549.
// - [Clippy probe: clippy::rc_buffer] Check whether a shared slice or str suffices. Sites 87, 88.
// - [Clippy probe: clippy::redundant_clone] Move or borrow at the marked sites and check later
//   uses. Sites 1954, 2341.
// - [rustc probe: missing_debug_implementations] type does not implement `std::fmt::Debug`;
//   consider adding `#[derive(Debug)]` or a manual implementation. Sites 82, 92.
// - [rustc probe: missing_docs] Document the externally visible contracts where applicable. Sites
//   16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61,
//   62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 82, 92, 102, 106, 134, 198, 202, 206, 210, 214, 220,
//   249, 279, 399, 403, 407, 411, 415, 419, 423, 427, 431, 435.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use loro::{
    ContainerID, ContainerType, ExportMode, Frontiers, ID, IdSpan, JsonChange, JsonOp,
    JsonOpContent, JsonSchema, JsonTextOp, LoroDoc, LoroValue, VersionVector,
};
use protein::authority::Property;
use serde::de::{Error as _, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub delta_bytes: usize,
    pub delta_changes: usize,
    pub delta_operations: usize,
    pub delta_atoms: usize,
    pub delta_dependencies: usize,
    pub peers: usize,
    pub text_bytes: usize,
    pub message_bytes: usize,
    pub history_changes: usize,
    pub history_atoms: usize,
    pub history_bytes: usize,
    pub snapshot_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            delta_bytes: 2 * 1024 * 1024,
            delta_changes: 256,
            delta_operations: 4096,
            delta_atoms: 65_536,
            delta_dependencies: 4096,
            peers: 64,
            text_bytes: 1024 * 1024,
            message_bytes: 4096,
            history_changes: 16_384,
            history_atoms: 1_048_576,
            history_bytes: 16 * 1024 * 1024,
            snapshot_bytes: 16 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardError {
    InvalidLimits,
    Limit(&'static str),
    InvalidJson,
    UnsupportedSchema,
    InvalidId,
    InvalidCounter,
    InvalidDependency,
    InvalidDeleteTarget,
    OverlappingChanges,
    ConflictingOperation,
    UnsupportedContainer,
    UnsupportedOperation,
    Forbidden(Property),
    PendingDependencies,
    UncommittedState,
    DetachedState,
    ShallowState,
    InvalidState,
    ImportRefused,
    ExportRefused,
}

impl fmt::Display for GuardError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "collaborative delta refused: {self:?}")
    }
}

impl std::error::Error for GuardError {}

pub struct AcceptedDoc {
    doc: LoroDoc,
    version: VersionVector,
    validated_limits: Limits,
    history_text_json_bytes: usize,
    /// The exact length of the whole history as JSON, the measure the history
    /// byte limit applies to, kept up to date by in-place applies. Exporting a
    /// snapshot flushes Loro's change store, which can merge adjacent changes
    /// and so shorten this JSON: every real export measures it again.
    history_bytes: AtomicUsize,
    /// The number of changes in that JSON history.
    history_changes: AtomicUsize,
    head: Arc<String>,
    body: Arc<String>,
    /// Exported when first needed: at compaction or for a joining client.
    snapshot: OnceLock<Vec<u8>>,
}

pub struct PreparedDelta {
    candidate: AcceptedDoc,
    base_version: VersionVector,
    normalized_delta: Vec<u8>,
    touched_properties: BTreeSet<Property>,
    duplicate: bool,
    new_atoms: usize,
}

impl AcceptedDoc {
    pub fn empty(limits: &Limits) -> Result<Self, GuardError> {
        Self::from_document(LoroDoc::new(), limits)
    }

    pub fn from_trusted_text(head: &str, body: &str, limits: &Limits) -> Result<Self, GuardError> {
        validate_limits(limits)?;
        let text_bytes = bounded_sum(head.len(), body.len(), limits.text_bytes, "text bytes")?;
        bounded(text_bytes, limits.history_bytes, "history bytes")?;
        let atoms = bounded_sum(
            head.chars().count(),
            body.chars().count(),
            limits.history_atoms,
            "history atoms",
        )?;
        bounded(
            usize::from(atoms != 0),
            limits.history_changes,
            "history changes",
        )?;
        let doc = LoroDoc::new();
        for (root, text) in [("head", head), ("body", body)] {
            let container = doc.get_text(root);
            if !text.is_empty() {
                container
                    .insert(0, text)
                    .map_err(|_| GuardError::InvalidState)?;
            }
        }
        doc.commit();
        Self::from_document(doc, limits)
    }

    pub fn from_trusted_snapshot(bytes: &[u8], limits: &Limits) -> Result<Self, GuardError> {
        Self::from_trusted_parts(bytes, &[], limits)
    }

    /// A trusted snapshot and the trusted updates logged after it (this
    /// Cell's own accepted operations), imported together, then validated
    /// and measured once: the document [`AcceptedDoc::from_trusted_snapshot`]
    /// followed by [`AcceptedDoc::prepare_replica`] of each update makes,
    /// without a candidate per update (each of which validated, imported
    /// again and measured the whole history).
    pub fn from_trusted_parts(
        snapshot: &[u8],
        updates: &[Vec<u8>],
        limits: &Limits,
    ) -> Result<Self, GuardError> {
        validate_limits(limits)?;
        bounded(snapshot.len(), limits.snapshot_bytes, "snapshot bytes")?;
        for update in updates {
            bounded(update.len(), limits.snapshot_bytes, "replica bytes")?;
        }
        let doc = import_snapshot(snapshot)?;
        let doc = if updates.is_empty() {
            doc
        } else {
            isolate_import(doc, |doc| {
                for update in updates {
                    let status = doc.import(update).map_err(|_| GuardError::ImportRefused)?;
                    if status.pending.is_some_and(|pending| !pending.is_empty()) {
                        return Err(GuardError::PendingDependencies);
                    }
                }
                Ok(())
            })?
        };
        validate_document(&doc, limits, None)?;
        let history = doc
            .export_json_updates_without_peer_compression(&VersionVector::default(), &doc.oplog_vv())
            .map_err(|_| GuardError::ExportRefused)?;
        let reconstructed = import_complete(LoroDoc::new(), history)?;
        Self::from_document(reconstructed, limits)
    }

    fn from_document(doc: LoroDoc, limits: &Limits) -> Result<Self, GuardError> {
        Self::from_document_with_text_json_bytes(doc, limits, None, None)
    }

    fn from_document_with_text_json_bytes(
        doc: LoroDoc,
        limits: &Limits,
        history_text_json_bytes: Option<usize>,
        previous: Option<(&Self, &BTreeSet<Property>)>,
    ) -> Result<Self, GuardError> {
        let _building = crate::performance::Span::new("record-guard-candidate-build");
        validate_limits(limits)?;
        let measured = measure_document(&doc, limits, history_text_json_bytes)?;
        let history_text_json_bytes = measured.text_bytes;
        let materialize = |property, field: &str| {
            if let Some((previous, touched)) = previous
                && !touched.contains(&property)
            {
                let text = match property {
                    Property::Head => &previous.head,
                    Property::Body => &previous.body,
                    _ => unreachable!("only text roots are materialized"),
                };
                crate::performance::add("record-canonical-fields-reused", 1);
                return Arc::clone(text);
            }
            let text = doc.get_text(field).to_string();
            crate::performance::add(
                "record-canonical-text-bytes-materialized",
                text.len() as u64,
            );
            Arc::new(text)
        };
        let head = materialize(Property::Head, "head");
        let body = materialize(Property::Body, "body");
        let exporting = crate::performance::Span::new("record-canonical-snapshot-export");
        let snapshot = doc
            .export(ExportMode::Snapshot)
            .map_err(|_| GuardError::ExportRefused)?;
        drop(exporting);
        crate::performance::add("record-canonical-snapshot-bytes", snapshot.len() as u64);
        bounded(snapshot.len(), limits.snapshot_bytes, "snapshot bytes")?;
        let (history_bytes, history_changes) = if measured.changes == 0 {
            (measured.encoded_bytes, 0)
        } else {
            history_sizes(&doc)?
        };
        Ok(Self {
            version: doc.oplog_vv(),
            validated_limits: limits.clone(),
            history_text_json_bytes,
            history_bytes: AtomicUsize::new(history_bytes),
            history_changes: AtomicUsize::new(history_changes),
            doc,
            head,
            body,
            snapshot: OnceLock::from(snapshot),
        })
    }

    pub fn head(&self) -> &str {
        &self.head
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    /// The document as a snapshot, exported on first use after an in-place
    /// change.
    pub fn snapshot(&self) -> &[u8] {
        self.snapshot.get_or_init(|| {
            let _exporting = crate::performance::Span::new("record-canonical-snapshot-export");
            let snapshot = self
                .doc
                .export(ExportMode::Snapshot)
                .expect("an accepted document exports a snapshot");
            if let Ok((bytes, changes)) = history_sizes(&self.doc) {
                self.history_bytes.store(bytes, Ordering::Release);
                self.history_changes.store(changes, Ordering::Release);
            }
            snapshot
        })
    }

    pub fn version(&self) -> VersionVector {
        self.version.clone()
    }

    pub fn export_updates(&self, version: &VersionVector) -> Result<Vec<u8>, GuardError> {
        self.doc
            .export(ExportMode::updates(version))
            .map_err(|_| GuardError::ExportRefused)
    }

    pub fn prepare_text(
        &self,
        peer: u64,
        head: Option<&str>,
        body: Option<&str>,
        limits: &Limits,
    ) -> Result<PreparedDelta, GuardError> {
        let doc = import_snapshot(self.snapshot())?;
        doc.set_peer_id(peer).map_err(|_| GuardError::InvalidId)?;
        for (field, value) in [("head", head), ("body", body)] {
            if let Some(value) = value {
                bounded(value.len(), limits.text_bytes, "text bytes")?;
                doc.get_text(field)
                    .update(value, loro::UpdateOptions::default())
                    .map_err(|_| GuardError::InvalidState)?;
            }
        }
        doc.commit();
        let schema = doc
            .export_json_updates_without_peer_compression(&self.version, &doc.oplog_vv())
            .map_err(|_| GuardError::ExportRefused)?;
        self.prepare_delta_with_candidate(
            &encode_bounded(&schema, limits.delta_bytes, "delta bytes")?,
            &both_properties(),
            limits,
            Some(doc),
        )
    }

    pub fn prepare_replica(
        &self,
        bytes: &[u8],
        limits: &Limits,
    ) -> Result<PreparedDelta, GuardError> {
        bounded(bytes.len(), limits.snapshot_bytes, "replica bytes")?;
        let doc = isolate_import(import_snapshot(self.snapshot())?, |doc| {
            let status = doc.import(bytes).map_err(|_| GuardError::ImportRefused)?;
            if status.pending.is_some_and(|pending| !pending.is_empty()) {
                return Err(GuardError::PendingDependencies);
            }
            Ok(())
        })?;
        validate_document(&doc, limits, None)?;
        let schema = doc
            .export_json_updates_without_peer_compression(&self.version, &doc.oplog_vv())
            .map_err(|_| GuardError::ExportRefused)?;
        let mut admission = limits.clone();
        admission.delta_bytes = limits.history_bytes;
        admission.delta_changes = limits.history_changes;
        admission.delta_operations = limits.history_atoms;
        admission.delta_atoms = limits.history_atoms;
        admission.delta_dependencies = limits.history_atoms;
        self.prepare_delta(
            &encode_bounded(&schema, admission.delta_bytes, "replica delta bytes")?,
            &both_properties(),
            &admission,
        )
    }

    pub fn prepare_delta(
        &self,
        raw_json: &[u8],
        selected_grant_properties: &BTreeSet<Property>,
        limits: &Limits,
    ) -> Result<PreparedDelta, GuardError> {
        self.prepare_delta_with_candidate(raw_json, selected_grant_properties, limits, None)
    }

    fn prepare_delta_with_candidate(
        &self,
        raw_json: &[u8],
        selected_grant_properties: &BTreeSet<Property>,
        limits: &Limits,
        authored: Option<LoroDoc>,
    ) -> Result<PreparedDelta, GuardError> {
        validate_limits(limits)?;
        bounded(raw_json.len(), limits.delta_bytes, "delta bytes")?;
        bounded(self.snapshot().len(), limits.snapshot_bytes, "snapshot bytes")?;
        let base_validation = crate::performance::Span::new("record-guard-base-validation");
        let history_text_json_bytes = if self.validated_limits != *limits
            || self.doc.oplog_vv() != self.version
            || self.doc.get_pending_txn_len() != 0
            || self.doc.is_detached()
            || self.doc.is_shallow()
        {
            validate_document(&self.doc, limits, None)?
        } else {
            crate::performance::add("record-guard-bases-reused", 1);
            self.history_text_json_bytes
        };
        drop(base_validation);
        let raw: RawSchema =
            serde_json::from_slice(raw_json).map_err(|_| GuardError::InvalidJson)?;
        let schema = raw.into_schema(limits)?;
        let base_version = self.version.clone();
        let inspection = inspect_schema(
            &schema,
            selected_grant_properties,
            limits,
            false,
            &base_version,
        )?;
        verify_known_operations(&self.doc, &schema, &base_version)?;
        verify_delete_targets(&self.doc, &schema, &base_version)?;
        let new_atoms = novel_atoms(&schema, &base_version)?;
        let expected_atoms = bounded_sum(
            self.doc.len_ops(),
            new_atoms,
            limits.history_atoms,
            "history atoms",
        )?;
        bounded_sum(
            self.doc.len_changes(),
            schema
                .changes
                .iter()
                .filter(|change| {
                    change.id.counter + change.op_len() as i32
                        > base_version.get(&change.id.peer).copied().unwrap_or(0)
                })
                .count(),
            limits.history_changes,
            "history changes",
        )?;
        let candidate = if let Some(candidate) = authored {
            candidate
        } else {
            let _importing = crate::performance::Span::new("record-guard-candidate-import");
            let candidate = import_snapshot(self.snapshot())?;
            if candidate.oplog_vv() != base_version {
                return Err(GuardError::InvalidState);
            }
            import_complete(candidate, schema.clone())?
        };
        if candidate.len_ops() != expected_atoms {
            return Err(GuardError::InvalidState);
        }
        let version = candidate.oplog_vv();
        verify_known_operations(&candidate, &schema, &version)?;
        let normalized = candidate
            .export_json_updates_without_peer_compression(&base_version, &version)
            .map_err(|_| GuardError::ExportRefused)?;
        let normalized_inspection = inspect_schema(
            &normalized,
            selected_grant_properties,
            limits,
            false,
            &base_version,
        )?;
        if !normalized_inspection.touched.is_subset(&inspection.touched) {
            return Err(GuardError::InvalidState);
        }
        let normalized_delta = encode_bounded(&normalized, limits.delta_bytes, "delta bytes")?;
        let normalized_metadata_bytes =
            metadata_bytes(normalized, limits.delta_bytes, "delta bytes")?;
        let added_text_bytes = normalized_delta
            .len()
            .checked_sub(normalized_metadata_bytes)
            .ok_or(GuardError::InvalidState)?;
        let history_text_json_bytes = history_text_json_bytes
            .checked_add(added_text_bytes)
            .ok_or(GuardError::Limit("history bytes"))?;
        Ok(PreparedDelta {
            new_atoms,
            duplicate: version == base_version,
            candidate: Self::from_document_with_text_json_bytes(
                candidate,
                limits,
                Some(history_text_json_bytes),
                Some((self, &normalized_inspection.touched)),
            )?,
            base_version,
            normalized_delta,
            touched_properties: inspection.touched,
        })
    }
}

/// The last stored change of one peer before an in-place apply, as the
/// whole-history JSON shows it: where it starts, and its encoded length.
struct Boundary {
    peer: u64,
    start: i32,
    bytes: usize,
    changes: usize,
}

impl AcceptedDoc {
    /// Applies a client's delta to this document in place: the same checks
    /// as [`AcceptedDoc::prepare_delta`], without copying the document,
    /// re-validating its whole history or exporting a snapshot. The history
    /// byte limit stays exact: the length of the history as JSON is kept, and
    /// only the changes the delta touched are measured again.
    ///
    /// On an error the document may already hold the delta: discard it.
    pub fn apply_delta(
        mut self,
        raw_json: &[u8],
        selected_grant_properties: &BTreeSet<Property>,
        limits: &Limits,
    ) -> Result<PreparedDelta, GuardError> {
        validate_limits(limits)?;
        bounded(raw_json.len(), limits.delta_bytes, "delta bytes")?;
        self.revalidate_if_needed(limits)?;
        let raw: RawSchema =
            serde_json::from_slice(raw_json).map_err(|_| GuardError::InvalidJson)?;
        let schema = raw.into_schema(limits)?;
        let base_version = self.version.clone();
        let inspection = inspect_schema(
            &schema,
            selected_grant_properties,
            limits,
            false,
            &base_version,
        )?;
        verify_known_operations(&self.doc, &schema, &base_version)?;
        verify_delete_targets(&self.doc, &schema, &base_version)?;
        let new_atoms = novel_atoms(&schema, &base_version)?;
        let expected_atoms = bounded_sum(
            self.doc.len_ops(),
            new_atoms,
            limits.history_atoms,
            "history atoms",
        )?;
        let novel_changes: Vec<&JsonChange> = schema
            .changes
            .iter()
            .filter(|change| {
                change.id.counter + change.op_len() as i32
                    > base_version.get(&change.id.peer).copied().unwrap_or(0)
            })
            .collect();
        bounded_sum(
            self.doc.len_changes(),
            novel_changes.len(),
            limits.history_changes,
            "history changes",
        )?;
        let peers: BTreeSet<u64> = novel_changes.iter().map(|change| change.id.peer).collect();
        let boundaries = boundaries(&self.doc, &base_version, &peers)?;
        let applying = crate::performance::Span::new("record-guard-in-place-import");
        let doc = std::mem::replace(&mut self.doc, LoroDoc::new());
        self.doc = import_complete(doc, schema.clone())?;
        drop(applying);
        if self.doc.len_ops() != expected_atoms {
            return Err(GuardError::InvalidState);
        }
        let version = self.doc.oplog_vv();
        verify_known_operations(&self.doc, &schema, &version)?;
        self.settle(
            base_version,
            &boundaries,
            selected_grant_properties,
            inspection.touched,
            new_atoms,
            limits,
        )
    }

    /// Authors a text change of this document in place, as the given peer:
    /// the Cell's own edit of a Record's title or body. The same limits as
    /// [`AcceptedDoc::prepare_text`], without copying the document.
    ///
    /// On an error the document may already hold the change: discard it.
    pub fn author_text(
        mut self,
        peer: u64,
        head: Option<&str>,
        body: Option<&str>,
        limits: &Limits,
    ) -> Result<PreparedDelta, GuardError> {
        validate_limits(limits)?;
        self.revalidate_if_needed(limits)?;
        let base_version = self.version.clone();
        let atoms = self.doc.len_ops();
        let boundaries = boundaries(&self.doc, &base_version, &BTreeSet::from([peer]))?;
        self.doc
            .set_peer_id(peer)
            .map_err(|_| GuardError::InvalidId)?;
        for (field, value) in [("head", head), ("body", body)] {
            if let Some(value) = value {
                bounded(value.len(), limits.text_bytes, "text bytes")?;
                self.doc
                    .get_text(field)
                    .update(value, loro::UpdateOptions::default())
                    .map_err(|_| GuardError::InvalidState)?;
            }
        }
        self.doc.commit();
        let new_atoms = self
            .doc
            .len_ops()
            .checked_sub(atoms)
            .ok_or(GuardError::InvalidState)?;
        bounded(self.doc.len_ops(), limits.history_atoms, "history atoms")?;
        let touched = [(Property::Head, head), (Property::Body, body)]
            .into_iter()
            .filter(|(_, value)| value.is_some())
            .map(|(property, _)| property)
            .collect();
        self.settle(
            base_version,
            &boundaries,
            &both_properties(),
            touched,
            new_atoms,
            limits,
        )
    }

    /// Runs the full validation again when the document was validated under
    /// other limits or is in a state the cached sizes do not describe.
    fn revalidate_if_needed(&mut self, limits: &Limits) -> Result<(), GuardError> {
        if self.validated_limits != *limits
            || self.doc.oplog_vv() != self.version
            || self.doc.get_pending_txn_len() != 0
            || self.doc.is_detached()
            || self.doc.is_shallow()
        {
            let measured = measure_document(&self.doc, limits, None)?;
            self.history_text_json_bytes = measured.text_bytes;
            *self.history_bytes.get_mut() = measured.encoded_bytes;
            *self.history_changes.get_mut() = measured.changes;
            self.validated_limits = limits.clone();
        } else {
            crate::performance::add("record-guard-bases-reused", 1);
        }
        Ok(())
    }

    /// Finishes an in-place change: checks the new operations as the delta
    /// path does, brings the exact history sizes up to date from the touched
    /// changes alone, enforces every history limit, and refreshes the texts.
    fn settle(
        mut self,
        base_version: VersionVector,
        boundaries: &[Boundary],
        selected_grant_properties: &BTreeSet<Property>,
        touched: BTreeSet<Property>,
        new_atoms: usize,
        limits: &Limits,
    ) -> Result<PreparedDelta, GuardError> {
        let _settling = crate::performance::Span::new("record-guard-in-place-settle");
        let version = self.doc.oplog_vv();
        let normalized = self
            .doc
            .export_json_updates_without_peer_compression(&base_version, &version)
            .map_err(|_| GuardError::ExportRefused)?;
        let normalized_inspection = inspect_schema(
            &normalized,
            selected_grant_properties,
            limits,
            false,
            &base_version,
        )?;
        if !normalized_inspection.touched.is_subset(&touched) {
            return Err(GuardError::InvalidState);
        }
        let normalized_delta = encode_bounded(&normalized, limits.delta_bytes, "delta bytes")?;
        let normalized_metadata_bytes =
            metadata_bytes(normalized, limits.delta_bytes, "delta bytes")?;
        let added_text_bytes = normalized_delta
            .len()
            .checked_sub(normalized_metadata_bytes)
            .ok_or(GuardError::InvalidState)?;
        let history_text_json_bytes = self
            .history_text_json_bytes
            .checked_add(added_text_bytes)
            .ok_or(GuardError::Limit("history bytes"))?;
        let mut history_bytes = *self.history_bytes.get_mut();
        let mut history_changes = *self.history_changes.get_mut();
        // The whole history is a header, its changes, and a separator
        // between each two: replace the touched changes by what they became.
        for boundary in boundaries {
            let (bytes, changes) =
                measure_changes(&self.doc, &version, boundary.peer, boundary.start)?;
            let after = history_changes
                .checked_sub(boundary.changes)
                .and_then(|remaining| remaining.checked_add(changes))
                .ok_or(GuardError::InvalidState)?;
            history_bytes = history_bytes
                .checked_add(bytes + separators(after))
                .and_then(|total| total.checked_sub(boundary.bytes + separators(history_changes)))
                .ok_or(GuardError::InvalidState)?;
            history_changes = after;
        }
        bounded(history_bytes, limits.history_bytes, "history bytes")?;
        bounded(self.doc.len_changes(), limits.history_changes, "history changes")?;
        bounded(version.len(), limits.peers, "peers")?;
        bounded_sum(
            self.doc.get_text("head").len_utf8(),
            self.doc.get_text("body").len_utf8(),
            limits.text_bytes,
            "text bytes",
        )?;
        for (property, field) in [(Property::Head, "head"), (Property::Body, "body")] {
            if normalized_inspection.touched.contains(&property) {
                let text = Arc::new(self.doc.get_text(field).to_string());
                crate::performance::add(
                    "record-canonical-text-bytes-materialized",
                    text.len() as u64,
                );
                match property {
                    Property::Head => self.head = text,
                    _ => self.body = text,
                }
            }
        }
        self.history_text_json_bytes = history_text_json_bytes;
        *self.history_bytes.get_mut() = history_bytes;
        *self.history_changes.get_mut() = history_changes;
        self.snapshot = OnceLock::new();
        let duplicate = version == base_version;
        self.version = version;
        crate::performance::add("record-guard-in-place-applies", 1);
        Ok(PreparedDelta {
            new_atoms,
            duplicate,
            candidate: self,
            base_version,
            normalized_delta,
            touched_properties: touched,
        })
    }
}

/// The exact length of a document's whole history as JSON, and its number
/// of changes.
fn history_sizes(doc: &LoroDoc) -> Result<(usize, usize), GuardError> {
    let history = doc
        .export_json_updates_without_peer_compression(&VersionVector::default(), &doc.oplog_vv())
        .map_err(|_| GuardError::ExportRefused)?;
    let bytes = serde_json::to_vec(&history)
        .map_err(|_| GuardError::ExportRefused)?
        .len();
    Ok((bytes, history.changes.len()))
}

/// The JSON separators between `changes` entries of a history.
fn separators(changes: usize) -> usize {
    changes.saturating_sub(1)
}

/// For each peer about to receive changes, its last stored change as the
/// whole-history JSON encodes it, so that after the apply only that change
/// and the new ones are measured.
fn boundaries(
    doc: &LoroDoc,
    version: &VersionVector,
    peers: &BTreeSet<u64>,
) -> Result<Vec<Boundary>, GuardError> {
    let mut boundaries = Vec::with_capacity(peers.len());
    for &peer in peers {
        let end = version.get(&peer).copied().unwrap_or(0);
        if end == 0 {
            boundaries.push(Boundary {
                peer,
                start: 0,
                bytes: 0,
                changes: 0,
            });
            continue;
        }
        let start = doc
            .get_change(ID::new(peer, end - 1))
            .ok_or(GuardError::InvalidState)?
            .id
            .counter;
        let (bytes, changes) = measure_changes(doc, version, peer, start)?;
        boundaries.push(Boundary {
            peer,
            start,
            bytes,
            changes,
        });
    }
    Ok(boundaries)
}

/// The encoded length and number of the changes of one peer from `start`
/// to `version`, exactly as they appear in the whole-history JSON.
fn measure_changes(
    doc: &LoroDoc,
    version: &VersionVector,
    peer: u64,
    start: i32,
) -> Result<(usize, usize), GuardError> {
    let end = version.get(&peer).copied().unwrap_or(0);
    if end <= start {
        return Ok((0, 0));
    }
    let mut from = version.clone();
    from.insert(peer, start);
    let part = doc
        .export_json_updates_without_peer_compression(&from, version)
        .map_err(|_| GuardError::ExportRefused)?;
    let mut bytes = 0usize;
    for change in &part.changes {
        if change.id.peer != peer {
            return Err(GuardError::InvalidState);
        }
        bytes = bytes
            .checked_add(serde_json::to_vec(change).map_err(|_| GuardError::ExportRefused)?.len())
            .ok_or(GuardError::Limit("history bytes"))?;
    }
    Ok((bytes, part.changes.len()))
}

impl PreparedDelta {
    pub fn new_atoms(&self) -> usize {
        self.new_atoms
    }

    pub fn export_updates(&self, version: &VersionVector) -> Result<Vec<u8>, GuardError> {
        self.candidate.export_updates(version)
    }

    pub fn head(&self) -> &str {
        self.candidate.head()
    }

    pub fn body(&self) -> &str {
        self.candidate.body()
    }

    pub fn snapshot(&self) -> &[u8] {
        self.candidate.snapshot()
    }

    pub fn base_version(&self) -> &VersionVector {
        &self.base_version
    }

    pub fn normalized_delta(&self) -> &[u8] {
        &self.normalized_delta
    }

    pub fn touched_properties(&self) -> &BTreeSet<Property> {
        &self.touched_properties
    }

    pub fn is_duplicate(&self) -> bool {
        self.duplicate
    }

    pub fn into_accepted_after_commit(self) -> AcceptedDoc {
        self.candidate
    }
}

fn validate_limits(limits: &Limits) -> Result<(), GuardError> {
    if limits.history_atoms > i32::MAX as usize
        || limits.delta_atoms > limits.history_atoms
        || limits.delta_changes > limits.history_changes
        || limits.delta_bytes > limits.history_bytes
        || limits.peers == 0
        || limits.history_bytes == 0
        || limits.snapshot_bytes == 0
    {
        return Err(GuardError::InvalidLimits);
    }
    Ok(())
}

fn bounded(value: usize, maximum: usize, name: &'static str) -> Result<(), GuardError> {
    if value > maximum {
        Err(GuardError::Limit(name))
    } else {
        Ok(())
    }
}

fn bounded_sum(
    left: usize,
    right: usize,
    maximum: usize,
    name: &'static str,
) -> Result<usize, GuardError> {
    let sum = left.checked_add(right).ok_or(GuardError::Limit(name))?;
    bounded(sum, maximum, name)?;
    Ok(sum)
}

fn both_properties() -> BTreeSet<Property> {
    BTreeSet::from([Property::Head, Property::Body])
}

fn container_property(container: &ContainerID) -> Result<Property, GuardError> {
    match container {
        ContainerID::Root {
            name,
            container_type: ContainerType::Text,
        } => match name.as_str() {
            "head" => Ok(Property::Head),
            "body" => Ok(Property::Body),
            _ => Err(GuardError::UnsupportedContainer),
        },
        _ => Err(GuardError::UnsupportedContainer),
    }
}

fn isolate_import(
    doc: LoroDoc,
    import: impl FnOnce(&LoroDoc) -> Result<(), GuardError>,
) -> Result<LoroDoc, GuardError> {
    let result =
        catch_unwind(AssertUnwindSafe(|| import(&doc))).unwrap_or(Err(GuardError::ImportRefused));
    match result {
        Ok(()) => Ok(doc),
        Err(error) => {
            let _ = catch_unwind(AssertUnwindSafe(|| drop(doc)));
            Err(error)
        }
    }
}

fn import_snapshot(bytes: &[u8]) -> Result<LoroDoc, GuardError> {
    isolate_import(LoroDoc::new(), |doc| {
        let status = doc.import(bytes).map_err(|_| GuardError::ImportRefused)?;
        if status.pending.is_some_and(|pending| !pending.is_empty()) {
            return Err(GuardError::PendingDependencies);
        }
        Ok(())
    })
}

fn import_complete(doc: LoroDoc, schema: JsonSchema) -> Result<LoroDoc, GuardError> {
    isolate_import(doc, |doc| {
        let status = doc
            .import_json_updates(schema)
            .map_err(|_| GuardError::ImportRefused)?;
        if status.pending.is_some_and(|pending| !pending.is_empty()) {
            return Err(GuardError::PendingDependencies);
        }
        Ok(())
    })
}

/// What a full validation measured of a document's history.
struct Measured {
    text_bytes: usize,
    encoded_bytes: usize,
    changes: usize,
}

fn validate_document(
    doc: &LoroDoc,
    limits: &Limits,
    history_text_json_bytes: Option<usize>,
) -> Result<usize, GuardError> {
    measure_document(doc, limits, history_text_json_bytes).map(|measured| measured.text_bytes)
}

fn measure_document(
    doc: &LoroDoc,
    limits: &Limits,
    history_text_json_bytes: Option<usize>,
) -> Result<Measured, GuardError> {
    if doc.get_pending_txn_len() != 0 {
        return Err(GuardError::UncommittedState);
    }
    if doc.is_detached() {
        return Err(GuardError::DetachedState);
    }
    if doc.is_shallow() {
        return Err(GuardError::ShallowState);
    }
    bounded(doc.len_ops(), limits.history_atoms, "history atoms")?;
    bounded(doc.len_changes(), limits.history_changes, "history changes")?;
    bounded(doc.oplog_vv().len(), limits.peers, "peers")?;
    let LoroValue::Map(roots) = doc.get_value() else {
        return Err(GuardError::InvalidState);
    };
    for value in roots.values() {
        let LoroValue::Container(container) = value else {
            return Err(GuardError::InvalidState);
        };
        container_property(container)?;
    }
    bounded_sum(
        doc.get_text("head").len_utf8(),
        doc.get_text("body").len_utf8(),
        limits.text_bytes,
        "text bytes",
    )?;
    let _history = crate::performance::Span::new("record-guard-history-validation");
    let history = doc
        .export_json_updates_without_peer_compression(&VersionVector::default(), &doc.oplog_vv())
        .map_err(|_| GuardError::ExportRefused)?;
    inspect_schema(
        &history,
        &both_properties(),
        limits,
        true,
        &VersionVector::default(),
    )?;
    verify_delete_targets(doc, &history, &doc.oplog_vv())?;
    let changes = history.changes.len();
    let _encoding = crate::performance::Span::new("record-guard-history-encoding");
    let (text_bytes, encoded_bytes) = if let Some(text_bytes) = history_text_json_bytes {
        let metadata_bytes = metadata_bytes(history, limits.history_bytes, "history bytes")?;
        let encoded_bytes = bounded_sum(
            metadata_bytes,
            text_bytes,
            limits.history_bytes,
            "history bytes",
        )?;
        crate::performance::add("record-guard-history-reused-text-bytes", text_bytes as u64);
        (text_bytes, encoded_bytes)
    } else {
        let text_bytes = text_json_bytes(&history, limits.history_bytes, "history bytes")?;
        let metadata_bytes = metadata_bytes(history, limits.history_bytes, "history bytes")?;
        let encoded_bytes = bounded_sum(
            metadata_bytes,
            text_bytes,
            limits.history_bytes,
            "history bytes",
        )?;
        crate::performance::add("record-guard-history-bytes", encoded_bytes as u64);
        (text_bytes, encoded_bytes)
    };
    crate::performance::add("record-guard-history-validated-bytes", encoded_bytes as u64);
    Ok(Measured {
        text_bytes,
        encoded_bytes,
        changes,
    })
}

struct Inspection {
    touched: BTreeSet<Property>,
}

fn inspect_schema(
    schema: &JsonSchema,
    permitted: &BTreeSet<Property>,
    limits: &Limits,
    history: bool,
    accepted: &VersionVector,
) -> Result<Inspection, GuardError> {
    if schema.schema_version != 1 || schema.peers.is_some() {
        return Err(GuardError::UnsupportedSchema);
    }
    let (max_changes, max_operations, max_atoms, max_dependencies) = if history {
        (
            limits.history_changes,
            limits.history_atoms,
            limits.history_atoms,
            limits.history_bytes,
        )
    } else {
        (
            limits.delta_changes,
            limits.delta_operations,
            limits.delta_atoms,
            limits.delta_dependencies,
        )
    };
    bounded(schema.changes.len(), max_changes, "changes")?;
    let mut peers = accepted.keys().copied().collect::<BTreeSet<_>>();
    for id in schema.start_version.iter() {
        inspect_id(id, limits)?;
        peers.insert(id.peer);
        if id.counter >= accepted.get(&id.peer).copied().unwrap_or(0) {
            return Err(GuardError::InvalidDependency);
        }
    }
    bounded(schema.start_version.len(), limits.peers, "frontiers")?;
    let mut operations = 0;
    let mut atoms = 0;
    let mut dependencies = 0;
    let mut touched = BTreeSet::new();
    let mut intervals: BTreeMap<u64, Vec<(i32, i32)>> = BTreeMap::new();
    for change in &schema.changes {
        inspect_id(change.id, limits)?;
        peers.insert(change.id.peer);
        bounded(change.lamport as usize, limits.history_atoms, "lamport")?;
        bounded(
            change.msg.as_ref().map_or(0, String::len),
            limits.message_bytes,
            "message bytes",
        )?;
        if change.ops.is_empty() {
            return Err(GuardError::InvalidCounter);
        }
        dependencies = bounded_sum(
            dependencies,
            change.deps.len(),
            max_dependencies,
            "dependencies",
        )?;
        let mut distinct_deps = BTreeSet::new();
        for dep in &change.deps {
            inspect_id(*dep, limits)?;
            peers.insert(dep.peer);
            if !distinct_deps.insert(dep.peer)
                || (dep.peer == change.id.peer && dep.counter >= change.id.counter)
            {
                return Err(GuardError::InvalidDependency);
            }
        }
        let mut counter = change.id.counter;
        for op in &change.ops {
            operations = bounded_sum(operations, 1, max_operations, "operations")?;
            let property = container_property(&op.container)?;
            if !permitted.contains(&property) {
                return Err(GuardError::Forbidden(property));
            }
            touched.insert(property);
            if op.counter != counter {
                return Err(GuardError::InvalidCounter);
            }
            let len = inspect_text_op(&op.content, limits, &mut peers)?;
            atoms = bounded_sum(atoms, len, max_atoms, "atoms")?;
            counter = counter
                .checked_add(i32::try_from(len).map_err(|_| GuardError::InvalidCounter)?)
                .ok_or(GuardError::InvalidCounter)?;
            bounded(counter as usize, limits.history_atoms, "counter")?;
        }
        intervals
            .entry(change.id.peer)
            .or_default()
            .push((change.id.counter, counter));
    }
    bounded(peers.len(), limits.peers, "peers")?;
    for (peer, spans) in &mut intervals {
        spans.sort_unstable();
        let mut known = accepted.get(peer).copied().unwrap_or(0);
        let mut prior_end = None;
        for &(start, end) in spans.iter() {
            if prior_end.is_some_and(|prior| start < prior) {
                return Err(GuardError::OverlappingChanges);
            }
            if start > known {
                return Err(GuardError::InvalidCounter);
            }
            known = known.max(end);
            prior_end = Some(end);
        }
    }
    Ok(Inspection { touched })
}

fn inspect_id(id: ID, limits: &Limits) -> Result<(), GuardError> {
    if id.counter < 0 {
        return Err(GuardError::InvalidCounter);
    }
    bounded(id.counter as usize, limits.history_atoms, "counter")
}

fn inspect_text_op(
    content: &JsonOpContent,
    limits: &Limits,
    peers: &mut BTreeSet<u64>,
) -> Result<usize, GuardError> {
    let len = match content {
        JsonOpContent::Text(JsonTextOp::Insert { pos, text }) => {
            bounded(text.len(), limits.history_bytes, "insert bytes")?;
            let len = text.chars().count();
            bounded_sum(*pos as usize, len, limits.history_atoms, "position")?;
            len
        }
        JsonOpContent::Text(JsonTextOp::Delete { pos, len, start_id }) => {
            inspect_id(*start_id, limits)?;
            peers.insert(start_id.peer);
            let len_abs = len.unsigned_abs() as usize;
            let (start, end) = if *len > 0 {
                (i64::from(*pos), i64::from(*pos) + i64::from(*len))
            } else {
                (i64::from(*pos) + 1 + i64::from(*len), i64::from(*pos) + 1)
            };
            if start < 0 || end < start {
                return Err(GuardError::InvalidCounter);
            }
            bounded(end as usize, limits.history_atoms, "position")?;
            bounded_sum(
                start_id.counter as usize,
                len_abs,
                limits.history_atoms,
                "delete counter",
            )?;
            len_abs
        }
        _ => return Err(GuardError::UnsupportedOperation),
    };
    if len == 0 {
        return Err(GuardError::InvalidCounter);
    }
    Ok(len)
}

fn novel_atoms(schema: &JsonSchema, accepted: &VersionVector) -> Result<usize, GuardError> {
    schema.changes.iter().try_fold(0usize, |total, change| {
        let end = change
            .id
            .counter
            .checked_add(i32::try_from(change.op_len()).map_err(|_| GuardError::InvalidCounter)?)
            .ok_or(GuardError::InvalidCounter)?;
        let start = change
            .id
            .counter
            .max(accepted.get(&change.id.peer).copied().unwrap_or(0));
        total
            .checked_add(end.saturating_sub(start).max(0) as usize)
            .ok_or(GuardError::InvalidCounter)
    })
}

#[derive(Debug, PartialEq, Eq)]
enum AtomContent {
    Insert { pos: u32, character: char },
    Delete { pos: i32, target: ID },
}

#[derive(Debug, PartialEq, Eq)]
struct Atom {
    counter: i32,
    container: ContainerID,
    content: AtomContent,
    metadata: AtomMetadata,
}

#[derive(Debug, PartialEq, Eq)]
struct AtomMetadata {
    lamport: u32,
    timestamp: i64,
    message: Option<Arc<str>>,
    dependencies: BTreeSet<ID>,
}

fn atom_metadata(
    change: &JsonChange,
    counter: i32,
    message: &Option<Arc<str>>,
) -> Result<AtomMetadata, GuardError> {
    let offset = counter
        .checked_sub(change.id.counter)
        .and_then(|offset| u32::try_from(offset).ok())
        .ok_or(GuardError::InvalidCounter)?;
    Ok(AtomMetadata {
        lamport: change
            .lamport
            .checked_add(offset)
            .ok_or(GuardError::InvalidCounter)?,
        timestamp: change.timestamp,
        message: message.clone(),
        dependencies: if offset == 0 {
            change.deps.iter().copied().collect()
        } else {
            BTreeSet::from([ID::new(change.id.peer, counter - 1)])
        },
    })
}

fn atoms_in(change: &JsonChange, start: i32, end: i32) -> Result<Vec<Atom>, GuardError> {
    let mut atoms = Vec::new();
    let message = change.msg.as_deref().map(Arc::<str>::from);
    for op in &change.ops {
        let from = start.saturating_sub(op.counter).max(0) as usize;
        let to = (end.saturating_sub(op.counter).max(0) as usize).min(op.content.op_len());
        if from >= to {
            continue;
        }
        match &op.content {
            JsonOpContent::Text(JsonTextOp::Insert { pos, text }) => {
                for (index, character) in text.chars().enumerate().take(to).skip(from) {
                    atoms.push(Atom {
                        counter: op.counter + index as i32,
                        container: op.container.clone(),
                        content: AtomContent::Insert {
                            pos: *pos + index as u32,
                            character,
                        },
                        metadata: atom_metadata(change, op.counter + index as i32, &message)?,
                    });
                }
            }
            JsonOpContent::Text(JsonTextOp::Delete { pos, len, start_id }) => {
                for index in from..to {
                    let (position, offset) = if *len > 0 {
                        (*pos, index)
                    } else {
                        (*pos - index as i32, len.unsigned_abs() as usize - index - 1)
                    };
                    atoms.push(Atom {
                        counter: op.counter + index as i32,
                        container: op.container.clone(),
                        content: AtomContent::Delete {
                            pos: position,
                            target: ID::new(start_id.peer, start_id.counter + offset as i32),
                        },
                        metadata: atom_metadata(change, op.counter + index as i32, &message)?,
                    });
                }
            }
            _ => return Err(GuardError::UnsupportedOperation),
        }
    }
    Ok(atoms)
}

fn verify_known_operations(
    doc: &LoroDoc,
    schema: &JsonSchema,
    accepted: &VersionVector,
) -> Result<(), GuardError> {
    for change in &schema.changes {
        let start = change.id.counter;
        let end = (start + change.op_len() as i32)
            .min(accepted.get(&change.id.peer).copied().unwrap_or(0));
        if end <= start {
            continue;
        }
        let submitted = atoms_in(change, start, end)?;
        let mut known = Vec::new();
        for existing in doc.export_json_in_id_span(IdSpan::new(change.id.peer, start, end)) {
            known.extend(atoms_in(&existing, start, end)?);
        }
        known.sort_unstable_by_key(|atom| atom.counter);
        if known != submitted || known.len() != (end - start) as usize {
            return Err(GuardError::ConflictingOperation);
        }
    }
    Ok(())
}

fn verify_delete_targets(
    doc: &LoroDoc,
    schema: &JsonSchema,
    accepted: &VersionVector,
) -> Result<(), GuardError> {
    let mut incoming: BTreeMap<u64, Vec<(i32, i32, &JsonOp)>> = BTreeMap::new();
    for change in &schema.changes {
        let known = accepted.get(&change.id.peer).copied().unwrap_or(0);
        for op in &change.ops {
            let end = op.counter + op.content.op_len() as i32;
            if end > known {
                incoming
                    .entry(change.id.peer)
                    .or_default()
                    .push((op.counter, end, op));
            }
        }
    }
    for spans in incoming.values_mut() {
        spans.sort_unstable_by_key(|span| span.0);
    }
    for change in &schema.changes {
        for op in &change.ops {
            let JsonOpContent::Text(JsonTextOp::Delete { len, start_id, .. }) = &op.content else {
                continue;
            };
            let start = start_id.counter;
            let end = start
                .checked_add(
                    i32::try_from(len.unsigned_abs())
                        .map_err(|_| GuardError::InvalidDeleteTarget)?,
                )
                .ok_or(GuardError::InvalidDeleteTarget)?;
            let known = accepted.get(&start_id.peer).copied().unwrap_or(0);
            let mut covered = Vec::new();
            if start < known {
                for existing in
                    doc.export_json_in_id_span(IdSpan::new(start_id.peer, start, end.min(known)))
                {
                    for origin in &existing.ops {
                        cover_insert(origin, &op.container, start, end.min(known), &mut covered)?;
                    }
                }
            }
            if end > known {
                if let Some(ops) = incoming.get(&start_id.peer) {
                    let first = ops.partition_point(|span| span.1 <= start.max(known));
                    for &(from, to, origin) in ops[first..].iter().take_while(|span| span.0 < end) {
                        if origin.container != op.container
                            || !matches!(
                                origin.content,
                                JsonOpContent::Text(JsonTextOp::Insert { .. })
                            )
                        {
                            return Err(GuardError::InvalidDeleteTarget);
                        }
                        covered.push((from.max(start).max(known), to.min(end)));
                    }
                }
            }
            covered.sort_unstable();
            let mut through = start;
            for (from, to) in covered {
                if from != through {
                    return Err(GuardError::InvalidDeleteTarget);
                }
                through = to;
            }
            if through != end {
                return Err(GuardError::InvalidDeleteTarget);
            }
        }
    }
    Ok(())
}

fn cover_insert(
    origin: &JsonOp,
    container: &ContainerID,
    start: i32,
    end: i32,
    covered: &mut Vec<(i32, i32)>,
) -> Result<(), GuardError> {
    let from = start.max(origin.counter);
    let to = end.min(origin.counter + origin.content.op_len() as i32);
    if from >= to {
        return Ok(());
    }
    if &origin.container != container
        || !matches!(
            origin.content,
            JsonOpContent::Text(JsonTextOp::Insert { .. })
        )
    {
        return Err(GuardError::InvalidDeleteTarget);
    }
    covered.push((from, to));
    Ok(())
}

struct CappedWriter<W> {
    output: W,
    written: usize,
    maximum: usize,
}

impl<W: Write> Write for CappedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.maximum.saturating_sub(self.written) {
            return Err(io::Error::other("JSON byte limit"));
        }
        self.output.write_all(bytes)?;
        self.written += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encode_bounded(
    value: &impl Serialize,
    maximum: usize,
    name: &'static str,
) -> Result<Vec<u8>, GuardError> {
    let mut writer = CappedWriter {
        output: Vec::new(),
        written: 0,
        maximum,
    };
    serde_json::to_writer(&mut writer, value).map_err(|_| GuardError::Limit(name))?;
    Ok(writer.output)
}

fn text_json_bytes(
    schema: &JsonSchema,
    maximum: usize,
    name: &'static str,
) -> Result<usize, GuardError> {
    let mut writer = CappedWriter {
        output: io::sink(),
        written: 0,
        maximum,
    };
    let mut delimiters = 0usize;
    for change in &schema.changes {
        for op in &change.ops {
            if let JsonOpContent::Text(JsonTextOp::Insert { text, .. }) = &op.content {
                serde_json::to_writer(&mut writer, text).map_err(|_| GuardError::Limit(name))?;
                delimiters = delimiters.checked_add(2).ok_or(GuardError::Limit(name))?;
            }
        }
    }
    writer
        .written
        .checked_sub(delimiters)
        .ok_or(GuardError::InvalidState)
}

fn metadata_bytes(
    mut schema: JsonSchema,
    maximum: usize,
    name: &'static str,
) -> Result<usize, GuardError> {
    for change in &mut schema.changes {
        for op in &mut change.ops {
            if let JsonOpContent::Text(JsonTextOp::Insert { text, .. }) = &mut op.content {
                text.clear();
            }
        }
    }
    let mut writer = CappedWriter {
        output: io::sink(),
        written: 0,
        maximum,
    };
    serde_json::to_writer(&mut writer, &schema).map_err(|_| GuardError::Limit(name))?;
    Ok(writer.written)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSchema {
    schema_version: u8,
    start_version: RawFrontiers,
    peers: (),
    changes: Vec<RawChange>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawChange {
    id: String,
    timestamp: i64,
    deps: Vec<String>,
    lamport: u32,
    msg: Option<String>,
    ops: Vec<RawOp>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOp {
    container: String,
    content: RawTextOp,
    counter: i32,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum RawTextOp {
    Insert {
        pos: u32,
        text: String,
    },
    Delete {
        pos: i32,
        len: i32,
        start_id: String,
    },
}

struct RawFrontiers(BTreeMap<u64, i32>);

impl<'de> Deserialize<'de> for RawFrontiers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FrontiersVisitor;

        impl<'de> Visitor<'de> for FrontiersVisitor {
            type Value = RawFrontiers;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("unique canonical peer counters")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut frontiers = BTreeMap::new();
                while let Some((peer, counter)) = map.next_entry::<String, i32>()? {
                    let parsed = peer
                        .parse::<u64>()
                        .map_err(|_| A::Error::custom("invalid peer"))?;
                    if parsed.to_string() != peer || frontiers.insert(parsed, counter).is_some() {
                        return Err(A::Error::custom("duplicate or noncanonical peer"));
                    }
                }
                Ok(RawFrontiers(frontiers))
            }
        }

        deserializer.deserialize_map(FrontiersVisitor)
    }
}

fn parse_id(raw: &str, limits: &Limits) -> Result<ID, GuardError> {
    if raw.len() > 32 {
        return Err(GuardError::InvalidId);
    }
    let id = ID::try_from(raw).map_err(|_| GuardError::InvalidId)?;
    if id.to_string() != raw {
        return Err(GuardError::InvalidId);
    }
    inspect_id(id, limits)?;
    Ok(id)
}

impl RawSchema {
    fn into_schema(self, limits: &Limits) -> Result<JsonSchema, GuardError> {
        let Self {
            schema_version,
            start_version,
            peers: (),
            changes,
        } = self;
        if schema_version != 1 {
            return Err(GuardError::UnsupportedSchema);
        }
        bounded(changes.len(), limits.delta_changes, "changes")?;
        bounded(start_version.0.len(), limits.peers, "frontiers")?;
        let mut operation_count = 0;
        let mut dependency_count = 0;
        let mut converted = Vec::with_capacity(changes.len());
        for change in changes {
            operation_count = bounded_sum(
                operation_count,
                change.ops.len(),
                limits.delta_operations,
                "operations",
            )?;
            dependency_count = bounded_sum(
                dependency_count,
                change.deps.len(),
                limits.delta_dependencies,
                "dependencies",
            )?;
            let mut ops = Vec::with_capacity(change.ops.len());
            for op in change.ops {
                let container = match op.container.as_str() {
                    "cid:root-head:Text" => ContainerID::new_root("head", ContainerType::Text),
                    "cid:root-body:Text" => ContainerID::new_root("body", ContainerType::Text),
                    _ => return Err(GuardError::UnsupportedContainer),
                };
                let content = match op.content {
                    RawTextOp::Insert { pos, text } => JsonTextOp::Insert { pos, text },
                    RawTextOp::Delete { pos, len, start_id } => JsonTextOp::Delete {
                        pos,
                        len,
                        start_id: parse_id(&start_id, limits)?,
                    },
                };
                ops.push(JsonOp {
                    content: JsonOpContent::Text(content),
                    container,
                    counter: op.counter,
                });
            }
            converted.push(JsonChange {
                id: parse_id(&change.id, limits)?,
                timestamp: change.timestamp,
                deps: change
                    .deps
                    .iter()
                    .map(|raw| parse_id(raw, limits))
                    .collect::<Result<_, _>>()?,
                lamport: change.lamport,
                msg: change.msg,
                ops,
            });
        }
        Ok(JsonSchema {
            schema_version,
            start_version: Frontiers::from_iter(
                start_version
                    .0
                    .into_iter()
                    .map(|(peer, counter)| ID::new(peer, counter)),
            ),
            peers: None,
            changes: converted,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn accepted(head: &str, body: &str) -> AcceptedDoc {
        let doc = LoroDoc::new();
        doc.set_peer_id(1).unwrap();
        if !head.is_empty() {
            doc.get_text("head").insert(0, head).unwrap();
        }
        if !body.is_empty() {
            doc.get_text("body").insert(0, body).unwrap();
        }
        doc.commit();
        AcceptedDoc::from_trusted_snapshot(
            &doc.export(ExportMode::Snapshot).unwrap(),
            &Limits::default(),
        )
        .unwrap()
    }

    fn client(accepted: &AcceptedDoc, peer: u64) -> LoroDoc {
        let doc = LoroDoc::new();
        doc.import(accepted.snapshot()).unwrap();
        doc.set_peer_id(peer).unwrap();
        doc
    }

    fn assert_history_size_oracle(accepted: &AcceptedDoc) {
        let history = accepted.doc.export_json_updates_without_peer_compression(
            &VersionVector::default(),
            &accepted.version(),
        ).unwrap();
        let encoded_bytes = serde_json::to_vec(&history).unwrap().len();
        let text_bytes: usize = history
            .changes
            .iter()
            .flat_map(|change| &change.ops)
            .filter_map(|op| match &op.content {
                JsonOpContent::Text(JsonTextOp::Insert { text, .. }) => {
                    Some(serde_json::to_vec(text).unwrap().len() - 2)
                }
                _ => None,
            })
            .sum();
        assert_eq!(accepted.history_text_json_bytes, text_bytes);
        assert_eq!(
            accepted.history_bytes.load(Ordering::Acquire),
            encoded_bytes,
            "the kept history length is exact"
        );
        assert_eq!(accepted.history_changes.load(Ordering::Acquire), history.changes.len());
        assert_eq!(
            metadata_bytes(history, usize::MAX, "history bytes").unwrap() + text_bytes,
            encoded_bytes,
        );
        for maximum in [encoded_bytes - 1, encoded_bytes, encoded_bytes + 1] {
            let limits = Limits {
                history_bytes: maximum,
                delta_bytes: maximum.min(Limits::default().delta_bytes),
                ..Limits::default()
            };
            let predicted = validate_document(&accepted.doc, &limits, Some(text_bytes));
            let fresh = validate_document(&accepted.doc, &limits, None);
            assert_eq!(predicted, fresh);
            if maximum < encoded_bytes {
                assert_eq!(predicted, Err(GuardError::Limit("history bytes")));
            } else {
                assert_eq!(predicted, Ok(text_bytes));
            }
        }
    }

    #[test]
    fn collab_guard_incremental_history_bytes_match_full_json_across_unicode_edits() {
        let controls: String = (0..32).map(char::from).collect();
        let values = [
            controls.as_str(),
            "\"\\/é新👩‍💻עברית",
            "\n\t\r\u{0008}\u{000c}",
        ];
        let mut base = accepted("Head\"", "Body\\é");
        assert_history_size_oracle(&base);
        for index in 0..36 {
            let editor = client(&base, [1, 7, 9][index % 3]);
            let field = if index % 2 == 0 { "head" } else { "body" };
            let text = editor.get_text(field);
            if index % 4 == 3 && text.len_unicode() > 0 {
                text.delete(0, 1).unwrap();
            } else {
                text.insert(text.len_unicode(), values[index % values.len()])
                    .unwrap();
            }
            let raw = delta(&editor, &base.version());
            let prepared = base
                .prepare_delta(&raw, &both_properties(), &Limits::default())
                .unwrap();
            assert_history_size_oracle(&prepared.candidate);
            let replay =
                AcceptedDoc::from_trusted_snapshot(prepared.snapshot(), &Limits::default())
                    .unwrap();
            assert_eq!(
                prepared.candidate.history_text_json_bytes,
                replay.history_text_json_bytes
            );
            base = prepared.into_accepted_after_commit();
        }
    }

    #[test]
    fn collab_guard_incremental_history_bytes_preserve_concurrent_and_duplicate_updates() {
        let base = accepted("H\n", "é\"👩‍💻");
        let first = client(&base, 7);
        first.get_text("body").insert(0, "\0新").unwrap();
        let first = delta(&first, &base.version());
        let second = client(&base, 9);
        second.get_text("head").insert(0, "\\\r").unwrap();
        let second = delta(&second, &base.version());
        let after_first = base
            .prepare_delta(&first, &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        let after_second = after_first
            .prepare_delta(&second, &both_properties(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        assert_history_size_oracle(&after_second);
        for raw in [&first, &second] {
            let replay = after_second
                .prepare_delta(raw, &both_properties(), &Limits::default())
                .unwrap();
            assert!(replay.is_duplicate());
            assert_history_size_oracle(&replay.candidate);
            assert_eq!(
                replay.candidate.history_text_json_bytes,
                after_second.history_text_json_bytes,
            );
        }
    }

    #[test]
    fn in_place_applies_keep_the_exact_history_length_through_merged_changes() {
        let controls: String = (0..32).map(char::from).collect();
        let values = [controls.as_str(), "\"\\/é新👩‍💻עברית", "x", " ", "\n\t\r"];
        let mut base = accepted("Head\"", &"Body\\é ".repeat(64));
        let mut editors: Vec<LoroDoc> = [7u64, 9].iter().map(|peer| client(&base, *peer)).collect();
        for index in 0..60 {
            let editor = &editors[index % 2];
            let field = if index % 3 == 0 { "head" } else { "body" };
            let text = editor.get_text(field);
            if index % 5 == 4 && text.len_unicode() > 1 {
                text.delete(text.len_unicode() - 1, 1).unwrap();
            } else {
                text.insert(text.len_unicode(), values[index % values.len()]).unwrap();
            }
            let raw = delta(editor, &base.version());
            let reference = base
                .prepare_delta(&raw, &both_properties(), &Limits::default())
                .unwrap();
            let prepared = base
                .apply_delta(&raw, &both_properties(), &Limits::default())
                .unwrap();
            assert_history_size_oracle(&prepared.candidate);
            assert_eq!(prepared.normalized_delta(), reference.normalized_delta());
            assert_eq!(prepared.head(), reference.head());
            assert_eq!(prepared.body(), reference.body());
            base = prepared.into_accepted_after_commit();
            for other in &mut editors {
                other.import(base.snapshot()).unwrap();
            }
        }
        let replay = AcceptedDoc::from_trusted_snapshot(base.snapshot(), &Limits::default()).unwrap();
        let _ = base.snapshot();
        assert_eq!(
            replay.history_bytes.load(Ordering::Acquire),
            base.history_bytes.load(Ordering::Acquire)
        );
        assert_eq!(replay.body(), base.body());
    }

    #[test]
    fn in_place_authoring_merges_and_stays_exact() {
        let mut base = accepted("Title", &"words ".repeat(200));
        for round in 0..40 {
            let body = format!("{}{}", base.body(), if round % 4 == 3 { " " } else { "y" });
            let head = (round % 10 == 9).then(|| format!("Title {round}"));
            let reference = base
                .prepare_text(77, head.as_deref(), Some(&body), &Limits::default())
                .unwrap();
            let prepared = base
                .author_text(77, head.as_deref(), Some(&body), &Limits::default())
                .unwrap();
            assert_history_size_oracle(&prepared.candidate);
            assert_eq!(prepared.body(), body);
            assert_eq!(prepared.body(), reference.body());
            base = prepared.into_accepted_after_commit();
        }
        let unchanged = base.body().to_owned();
        let same = base.author_text(77, None, Some(&unchanged), &Limits::default()).unwrap();
        assert!(same.is_duplicate());
        assert_history_size_oracle(&same.candidate);
    }

    #[test]
    fn in_place_applies_enforce_the_exact_history_limit_and_the_grants() {
        let base = accepted("H", &"\0\"é".repeat(128));
        let editor = client(&base, 7);
        editor.get_text("body").insert(0, "\n\\👩‍💻").unwrap();
        let raw = delta(&editor, &base.version());
        let actual = base
            .prepare_delta(&raw, &body_only(), &Limits::default())
            .unwrap()
            .candidate
            .history_bytes
            .load(Ordering::Acquire);
        for maximum in [actual - 1, actual] {
            let limits = Limits {
                history_bytes: maximum,
                delta_bytes: maximum,
                ..Limits::default()
            };
            let cached = AcceptedDoc::from_trusted_snapshot(base.snapshot(), &limits).unwrap();
            let applied = cached.apply_delta(&raw, &body_only(), &limits);
            if maximum < actual {
                assert!(matches!(applied, Err(GuardError::Limit("history bytes"))));
            } else {
                assert_history_size_oracle(&applied.unwrap().candidate);
            }
        }
        let title = client(&base, 8);
        title.get_text("head").insert(0, "x").unwrap();
        let raw = delta(&title, &base.version());
        let cached = AcceptedDoc::from_trusted_snapshot(base.snapshot(), &Limits::default()).unwrap();
        assert!(cached.apply_delta(&raw, &body_only(), &Limits::default()).is_err());
    }

    #[test]
    fn collab_guard_incremental_history_bytes_enforce_the_exact_cached_limit() {
        let base = accepted("H", &"\0\"é".repeat(128));
        let editor = client(&base, 7);
        editor.get_text("body").insert(0, "\n\\👩‍💻").unwrap();
        let raw = delta(&editor, &base.version());
        let candidate = base
            .prepare_delta(&raw, &body_only(), &Limits::default())
            .unwrap();
        let history = candidate
            .candidate
            .doc
            .export_json_updates_without_peer_compression(
                &VersionVector::default(),
                &candidate.candidate.version(),
            ).unwrap();
        let actual = serde_json::to_vec(&history).unwrap().len();
        for maximum in [actual - 1, actual] {
            let limits = Limits {
                history_bytes: maximum,
                delta_bytes: maximum,
                ..Limits::default()
            };
            let cached = AcceptedDoc::from_trusted_snapshot(base.snapshot(), &limits).unwrap();
            let prepared = cached.prepare_delta(&raw, &body_only(), &limits);
            if maximum < actual {
                assert!(matches!(prepared, Err(GuardError::Limit("history bytes"))));
            } else {
                assert_history_size_oracle(&prepared.unwrap().candidate);
            }
        }
    }

    #[test]
    fn authored_text_candidates_match_guarded_replay_without_changing_the_base() {
        for peer in [1, 7] {
            for (head, body) in [
                (None, None),
                (Some(""), Some("")),
                (Some("Before é"), None),
                (Some("新 title 👩‍💻"), Some("α before 👩‍💻 עברית after")),
            ] {
                let base = accepted("Before é", "Before 👩‍💻 body");
                let snapshot = base.snapshot().to_vec();
                let prepared = base
                    .prepare_text(peer, head, body, &Limits::default())
                    .unwrap();
                let replay = base
                    .prepare_delta(
                        prepared.normalized_delta(),
                        &both_properties(),
                        &Limits::default(),
                    )
                    .unwrap();
                assert_eq!(prepared.head(), head.unwrap_or("Before é"));
                assert_eq!(prepared.body(), body.unwrap_or("Before 👩‍💻 body"));
                assert_eq!(prepared.head(), replay.head());
                assert_eq!(prepared.body(), replay.body());
                assert_eq!(prepared.base_version(), replay.base_version());
                assert_eq!(prepared.candidate.version(), replay.candidate.version());
                assert_eq!(prepared.normalized_delta(), replay.normalized_delta());
                assert_eq!(prepared.touched_properties(), replay.touched_properties());
                assert_eq!(prepared.is_duplicate(), replay.is_duplicate());
                assert_eq!(prepared.new_atoms(), replay.new_atoms());
                if prepared.is_duplicate() {
                    assert_eq!(prepared.new_atoms(), 0);
                }
                let reopened = LoroDoc::new();
                reopened.import(prepared.snapshot()).unwrap();
                assert_eq!(reopened.get_text("head").to_string(), prepared.head());
                assert_eq!(reopened.get_text("body").to_string(), prepared.body());
                assert_eq!(base.snapshot(), snapshot);
                assert_eq!(base.head(), "Before é");
                assert_eq!(base.body(), "Before 👩‍💻 body");
            }
        }
    }

    #[test]
    fn authored_text_candidates_still_enforce_admission_and_output_limits() {
        let base = accepted("H", "b");
        let snapshot = base.snapshot().to_vec();
        for limits in [
            Limits {
                peers: 1,
                ..Limits::default()
            },
            Limits {
                delta_bytes: 8,
                ..Limits::default()
            },
            Limits {
                delta_changes: 0,
                ..Limits::default()
            },
            Limits {
                delta_operations: 0,
                ..Limits::default()
            },
            Limits {
                delta_atoms: 1,
                ..Limits::default()
            },
            Limits {
                text_bytes: 3,
                ..Limits::default()
            },
            Limits {
                history_atoms: 6,
                delta_atoms: 6,
                ..Limits::default()
            },
            Limits {
                snapshot_bytes: 1,
                ..Limits::default()
            },
        ] {
            assert!(
                base.prepare_text(7, Some("AA"), Some("BB"), &limits)
                    .is_err(),
                "{limits:?}"
            );
            assert_eq!(base.snapshot(), snapshot);
            assert_eq!(base.head(), "H");
            assert_eq!(base.body(), "b");
        }
        let prepared = base
            .prepare_text(7, Some("AA"), Some("BB"), &Limits::default())
            .unwrap();
        assert_eq!(prepared.head(), "AA");
        assert_eq!(prepared.body(), "BB");
    }

    fn delta(doc: &LoroDoc, base: &VersionVector) -> Vec<u8> {
        doc.commit();
        serde_json::to_vec(&doc.export_json_updates_without_peer_compression(base, &doc.oplog_vv()).unwrap())
            .unwrap()
    }

    fn body_only() -> BTreeSet<Property> {
        BTreeSet::from([Property::Body])
    }

    fn insertion() -> Value {
        json!({
            "schema_version": 1,
            "start_version": {},
            "peers": null,
            "changes": [{
                "id": "0@7", "timestamp": 0, "deps": [], "lamport": 0, "msg": null,
                "ops": [{
                    "container": "cid:root-body:Text", "counter": 0,
                    "content": {"type": "insert", "pos": 0, "text": "x"}
                }]
            }]
        })
    }

    fn bytes(value: &Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    fn refusal(
        accepted: &AcceptedDoc,
        raw: &[u8],
        permitted: &BTreeSet<Property>,
        limits: &Limits,
    ) -> GuardError {
        let version = accepted.version();
        let actual_version = accepted.doc.oplog_vv();
        let head = accepted.head().to_owned();
        let body = accepted.body().to_owned();
        let state = accepted.doc.get_deep_value();
        let snapshot = accepted.snapshot().to_vec();
        let error = match accepted.prepare_delta(raw, permitted, limits) {
            Ok(_) => panic!("expected refusal"),
            Err(error) => error,
        };
        assert_eq!(accepted.version(), version);
        assert_eq!(accepted.doc.oplog_vv(), actual_version);
        assert_eq!(accepted.head(), head);
        assert_eq!(accepted.body(), body);
        assert_eq!(accepted.doc.get_deep_value(), state);
        assert_eq!(accepted.snapshot(), snapshot);
        assert_eq!(accepted.doc.get_pending_txn_len(), 0);
        error
    }

    #[test]
    fn collab_guard_body_candidate_is_provisional_until_consumed() {
        let accepted = accepted("Title", "old");
        let client = client(&accepted, 7);
        client.get_text("body").insert(3, " new").unwrap();
        let prepared = accepted
            .prepare_delta(
                &delta(&client, &accepted.version()),
                &body_only(),
                &Limits::default(),
            )
            .unwrap();
        assert_eq!(accepted.body(), "old");
        assert_eq!(prepared.head(), "Title");
        assert_eq!(prepared.body(), "old new");
        assert_eq!(prepared.touched_properties(), &body_only());
        assert_eq!(prepared.base_version(), &accepted.version());
        assert!(!prepared.is_duplicate());
        let replacement = prepared.into_accepted_after_commit();
        assert_eq!(replacement.body(), "old new");
        assert_eq!(accepted.body(), "old");
    }

    #[test]
    fn collab_guard_concurrent_real_loro_body_edits_converge() {
        let base = accepted("T", "abc");
        let alice = client(&base, 2);
        let bob = client(&base, 3);
        alice.get_text("body").insert(1, "😀").unwrap();
        bob.get_text("body").insert(1, "é").unwrap();
        let alice_delta = delta(&alice, &base.version());
        let bob_delta = delta(&bob, &base.version());
        let alice_first = base
            .prepare_delta(&alice_delta, &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        let both_a = alice_first
            .prepare_delta(&bob_delta, &body_only(), &Limits::default())
            .unwrap();
        let bob_first = base
            .prepare_delta(&bob_delta, &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        let both_b = bob_first
            .prepare_delta(&alice_delta, &body_only(), &Limits::default())
            .unwrap();
        assert_eq!(both_a.body(), both_b.body());
        assert!(both_a.body().contains('😀'));
        assert!(both_a.body().contains('é'));
        assert_eq!(both_a.candidate.version(), both_b.candidate.version());
        assert_eq!(base.body(), "abc");
    }

    #[test]
    fn collab_guard_exact_duplicate_keeps_footprint_and_has_no_new_operations() {
        let base = accepted("", "");
        let raw = bytes(&insertion());
        let updated = base
            .prepare_delta(&raw, &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        let duplicate = updated
            .prepare_delta(&raw, &body_only(), &Limits::default())
            .unwrap();
        assert!(duplicate.is_duplicate());
        assert_eq!(duplicate.body(), "x");
        assert_eq!(duplicate.touched_properties(), &body_only());
        let normalized: JsonSchema = serde_json::from_slice(duplicate.normalized_delta()).unwrap();
        assert!(normalized.changes.is_empty());
        assert_eq!(duplicate.candidate.version(), updated.version());
    }

    #[test]
    fn collab_guard_forbidden_head_and_mixed_batches_leave_accepted_unchanged() {
        let base = accepted("title", "body");
        let client = client(&base, 7);
        client.get_text("head").insert(0, "new ").unwrap();
        client.get_text("body").insert(0, "new ").unwrap();
        assert_eq!(
            refusal(
                &base,
                &delta(&client, &base.version()),
                &body_only(),
                &Limits::default(),
            ),
            GuardError::Forbidden(Property::Head)
        );
    }

    #[test]
    fn collab_guard_canceled_head_edit_still_requires_head_permission() {
        let base = accepted("title", "body");
        let client = client(&base, 7);
        client.get_text("head").insert(0, "x").unwrap();
        client.commit();
        client.get_text("head").delete(0, 1).unwrap();
        client.get_text("body").insert(0, "new ").unwrap();
        let raw = delta(&client, &base.version());
        assert_eq!(client.get_text("head").to_string(), "title");
        assert_eq!(
            refusal(&base, &raw, &body_only(), &Limits::default()),
            GuardError::Forbidden(Property::Head)
        );
        let permitted = base
            .prepare_delta(&raw, &both_properties(), &Limits::default())
            .unwrap();
        assert_eq!(permitted.head(), "title");
        assert_eq!(permitted.touched_properties(), &both_properties());
    }

    #[test]
    fn collab_guard_empty_grant_never_authorizes_duplicate_writes() {
        let raw = bytes(&insertion());
        let base = accepted("", "")
            .prepare_delta(&raw, &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        assert_eq!(
            refusal(&base, &raw, &BTreeSet::new(), &Limits::default()),
            GuardError::Forbidden(Property::Body)
        );
    }

    #[test]
    fn collab_guard_unknown_nested_and_wrong_type_containers_are_refused() {
        let base = accepted("", "");
        for container in [
            "cid:root-secret:Text",
            "cid:root-body:Map",
            "cid:0@7:Text",
            "cid:root-body/child:Text",
            "cid:root-Head:Text",
        ] {
            let mut raw = insertion();
            raw["changes"][0]["ops"][0]["container"] = json!(container);
            assert_eq!(
                refusal(&base, &bytes(&raw), &both_properties(), &Limits::default()),
                GuardError::UnsupportedContainer
            );
        }
    }

    #[test]
    fn collab_guard_styles_and_nontext_operations_are_refused() {
        let base = accepted("", "");
        for content in [
            json!({"type": "mark_end"}),
            json!({"type": "mark", "start": 0, "end": 1, "style_key": "bold", "style_value": true, "info": 0}),
            json!({"type": "insert", "pos": 0, "value": ["x"]}),
            json!({"type": "set", "key": "head", "value": "x"}),
        ] {
            let mut raw = insertion();
            raw["changes"][0]["ops"][0]["content"] = content;
            assert_eq!(
                refusal(&base, &bytes(&raw), &both_properties(), &Limits::default()),
                GuardError::InvalidJson
            );
        }
    }

    #[test]
    fn collab_guard_unknown_fields_at_every_schema_level_are_refused() {
        let base = accepted("", "");
        for path in [
            "",
            "/changes/0",
            "/changes/0/ops/0",
            "/changes/0/ops/0/content",
        ] {
            let mut raw = insertion();
            raw.pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert("unexpected".into(), json!(true));
            assert_eq!(
                refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
                GuardError::InvalidJson
            );
        }
    }

    #[test]
    fn collab_guard_duplicate_fields_including_null_and_frontiers_are_refused() {
        let base = accepted("", "");
        let raw = String::from_utf8(bytes(&insertion())).unwrap();
        for (from, to) in [
            (
                "\"schema_version\":1",
                "\"schema_version\":1,\"schema_version\":1",
            ),
            ("\"peers\":null", "\"peers\":null,\"peers\":null"),
            ("\"msg\":null", "\"msg\":null,\"msg\":null"),
            ("\"counter\":0", "\"counter\":0,\"counter\":0"),
            ("\"text\":\"x\"", "\"text\":\"x\",\"text\":\"y\""),
            (
                "\"type\":\"insert\"",
                "\"type\":\"insert\",\"type\":\"insert\"",
            ),
            (
                "\"start_version\":{}",
                "\"start_version\":{\"7\":0,\"7\":0}",
            ),
        ] {
            assert!(raw.contains(from));
            assert_eq!(
                refusal(
                    &base,
                    raw.replacen(from, to, 1).as_bytes(),
                    &body_only(),
                    &Limits::default(),
                ),
                GuardError::InvalidJson
            );
        }
    }

    #[test]
    fn collab_guard_binary_snapshots_updates_and_non_json_are_not_client_deltas() {
        let base = accepted("title", "body");
        let client = client(&base, 7);
        client.get_text("body").insert(0, "x").unwrap();
        for raw in [
            base.snapshot().to_vec(),
            client.export(ExportMode::all_updates()).unwrap(),
            b"{broken".to_vec(),
            vec![0xff, 0xfe],
            b"null".to_vec(),
            b"[]".to_vec(),
        ] {
            assert_eq!(
                refusal(&base, &raw, &body_only(), &Limits::default()),
                GuardError::InvalidJson
            );
        }
    }

    #[test]
    fn collab_guard_version_and_peer_compression_are_refused() {
        let base = accepted("", "");
        let mut raw = insertion();
        raw["schema_version"] = json!(2);
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::UnsupportedSchema
        );
        raw = insertion();
        raw["peers"] = json!(["7"]);
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::InvalidJson
        );
    }

    #[test]
    fn collab_guard_missing_dependencies_never_remain_in_accepted_state() {
        let base = accepted("", "");
        let mut raw = insertion();
        raw["changes"][0]["deps"] = json!(["0@99"]);
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::PendingDependencies
        );
        let mut later = insertion();
        later["changes"][0]["id"] = json!("0@99");
        later["changes"][0]["ops"][0]["content"]["text"] = json!("z");
        let prepared = base
            .prepare_delta(&bytes(&later), &body_only(), &Limits::default())
            .unwrap();
        assert_eq!(prepared.body(), "z");
        assert_eq!(prepared.candidate.doc.len_ops(), 1);
    }

    #[test]
    fn collab_guard_pending_head_cannot_be_smuggled_through_body_permission() {
        let base = accepted("", "");
        let mut raw = insertion();
        raw["changes"][0]["deps"] = json!(["0@99"]);
        raw["changes"][0]["ops"][0]["container"] = json!("cid:root-head:Text");
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::Forbidden(Property::Head)
        );
    }

    #[test]
    fn collab_guard_bad_ids_counters_and_noncontiguous_operations_are_refused() {
        let base = accepted("", "");
        for id in ["-1@7", "00@7", "0@+7", "0@07", "0@18446744073709551616"] {
            let mut raw = insertion();
            raw["changes"][0]["id"] = json!(id);
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default());
        }
        for counter in [-1, 1, i32::MAX] {
            let mut raw = insertion();
            raw["changes"][0]["ops"][0]["counter"] = json!(counter);
            assert_eq!(
                refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
                GuardError::InvalidCounter
            );
        }
        let mut raw = insertion();
        raw["changes"][0]["id"] = json!("1@7");
        raw["changes"][0]["ops"][0]["counter"] = json!(1);
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::InvalidCounter
        );
    }

    #[test]
    fn collab_guard_zero_length_overflow_and_invalid_delete_ranges_are_refused() {
        let base = accepted("", "");
        for content in [
            json!({"type":"insert", "pos":0, "text":""}),
            json!({"type":"insert", "pos":u32::MAX, "text":"x"}),
            json!({"type":"delete", "pos":0, "len":0, "start_id":"0@1"}),
            json!({"type":"delete", "pos":0, "len":i32::MIN, "start_id":"0@1"}),
            json!({"type":"delete", "pos":-1, "len":1, "start_id":"0@1"}),
            json!({"type":"delete", "pos":0, "len":-2, "start_id":"0@1"}),
            json!({"type":"delete", "pos":0, "len":1, "start_id":"2147483647@1"}),
        ] {
            let mut raw = insertion();
            raw["changes"][0]["ops"][0]["content"] = content;
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default());
        }
        let mut raw = insertion();
        raw["changes"][0]["ops"] = json!([]);
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::InvalidCounter
        );
        let mut raw = insertion();
        raw["changes"][0]["id"] = json!("2147483647@7");
        raw["changes"][0]["ops"][0]["counter"] = json!(i32::MAX);
        assert_eq!(
            refusal(
                &base,
                &bytes(&raw),
                &body_only(),
                &Limits {
                    history_atoms: i32::MAX as usize,
                    ..Limits::default()
                },
            ),
            GuardError::InvalidCounter
        );
    }

    #[test]
    fn collab_guard_overlapping_changes_and_dependency_cycles_are_refused() {
        let base = accepted("", "");
        let mut raw = insertion();
        let change = raw["changes"][0].clone();
        raw["changes"].as_array_mut().unwrap().push(change);
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::OverlappingChanges
        );
        let mut raw = insertion();
        raw["changes"][0]["deps"] = json!(["0@7"]);
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::InvalidDependency
        );
    }

    #[test]
    fn collab_guard_malformed_text_positions_are_refused_without_poisoning_accepted() {
        let base = accepted("", "");
        let mut raw = insertion();
        raw["changes"][0]["ops"][0]["content"]["pos"] = json!(100);
        refusal(&base, &bytes(&raw), &body_only(), &Limits::default());
        raw["changes"][0]["ops"][0]["content"] =
            json!({"type":"delete", "pos":0, "len":1, "start_id":"0@99"});
        refusal(&base, &bytes(&raw), &body_only(), &Limits::default());
        let valid = base
            .prepare_delta(&bytes(&insertion()), &body_only(), &Limits::default())
            .unwrap();
        assert_eq!(valid.body(), "x");
    }

    #[test]
    fn collab_guard_split_unicode_operation_replay_matches_known_atoms() {
        let base = accepted("", "");
        let mut raw = insertion();
        raw["changes"][0]["ops"][0]["content"]["text"] = json!("a😀é");
        let updated = base
            .prepare_delta(&bytes(&raw), &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        let first = raw["changes"][0]["ops"][0].clone();
        let mut second = first.clone();
        raw["changes"][0]["ops"][0]["content"]["text"] = json!("a");
        second["counter"] = json!(1);
        second["content"]["pos"] = json!(1);
        second["content"]["text"] = json!("😀é");
        raw["changes"][0]["ops"]
            .as_array_mut()
            .unwrap()
            .push(second);
        let duplicate = updated
            .prepare_delta(&bytes(&raw), &body_only(), &Limits::default())
            .unwrap();
        assert_history_size_oracle(&updated);
        assert_history_size_oracle(&duplicate.candidate);
        assert!(duplicate.is_duplicate());
        assert_eq!(duplicate.body(), "a😀é");
    }

    #[test]
    fn collab_guard_changed_payload_at_known_loro_id_is_a_conflict_not_saved() {
        let raw = bytes(&insertion());
        let base = accepted("", "")
            .prepare_delta(&raw, &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        let mut altered = insertion();
        altered["changes"][0]["ops"][0]["content"]["text"] = json!("y");
        assert_eq!(
            refusal(&base, &bytes(&altered), &body_only(), &Limits::default()),
            GuardError::ConflictingOperation
        );
        altered = insertion();
        altered["changes"][0]["ops"][0]["container"] = json!("cid:root-head:Text");
        assert_eq!(
            refusal(
                &base,
                &bytes(&altered),
                &both_properties(),
                &Limits::default()
            ),
            GuardError::ConflictingOperation
        );
    }

    #[test]
    fn collab_guard_unicode_partial_overlap_compares_atoms_not_bytes_or_utf16() {
        let base = accepted("", "");
        let client = client(&base, 7);
        client.get_text("body").insert(0, "a😀").unwrap();
        let first_delta = delta(&client, &base.version());
        let first = base
            .prepare_delta(&first_delta, &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        client.get_text("body").insert(2, "éZ").unwrap();
        let full = delta(&client, &base.version());
        let prepared = first
            .prepare_delta(&full, &body_only(), &Limits::default())
            .unwrap();
        assert_history_size_oracle(&first);
        assert_history_size_oracle(&prepared.candidate);
        assert_eq!(prepared.body(), "a😀éZ");
        assert_eq!(prepared.candidate.doc.len_ops(), 4);
        let duplicate = prepared
            .into_accepted_after_commit()
            .prepare_delta(&full, &body_only(), &Limits::default())
            .unwrap();
        assert_history_size_oracle(&duplicate.candidate);
        assert!(duplicate.is_duplicate());
        let mut altered: Value = serde_json::from_slice(&full).unwrap();
        altered["changes"][0]["ops"][0]["content"]["text"] = json!("a😈");
        assert_eq!(
            refusal(&first, &bytes(&altered), &body_only(), &Limits::default()),
            GuardError::ConflictingOperation
        );
    }

    #[test]
    fn collab_guard_reverse_delete_and_partial_replay_preserve_target_ids() {
        let base = accepted("", "a😀éZ");
        let client = client(&base, 7);
        client.get_text("body").delete(3, 1).unwrap();
        client.get_text("body").delete(2, 1).unwrap();
        let first_raw = delta(&client, &base.version());
        let first = base
            .prepare_delta(&first_raw, &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        assert_eq!(first.body(), "a😀");
        client.get_text("body").delete(1, 1).unwrap();
        let full = delta(&client, &base.version());
        let schema: JsonSchema = serde_json::from_slice(&full).unwrap();
        assert!(schema.changes.iter().flat_map(|c| &c.ops).any(|op| {
            matches!(&op.content, JsonOpContent::Text(JsonTextOp::Delete { len, .. }) if *len < 0)
        }));
        let prepared = first
            .prepare_delta(&full, &body_only(), &Limits::default())
            .unwrap();
        assert_history_size_oracle(&first);
        assert_history_size_oracle(&prepared.candidate);
        assert_eq!(prepared.body(), "a");
        assert!(
            prepared
                .into_accepted_after_commit()
                .prepare_delta(&full, &body_only(), &Limits::default())
                .unwrap()
                .is_duplicate()
        );
    }

    #[test]
    fn collab_guard_input_bytes_are_bounded_before_json_parsing() {
        let base = accepted("", "");
        let limits = Limits {
            delta_bytes: 1,
            ..Limits::default()
        };
        assert_eq!(
            refusal(&base, b"not JSON", &body_only(), &limits),
            GuardError::Limit("delta bytes")
        );
    }

    #[test]
    fn collab_guard_preimport_change_operation_atom_and_metadata_limits() {
        let base = accepted("", "");
        let raw = bytes(&insertion());
        for (limits, expected) in [
            (
                Limits {
                    delta_changes: 0,
                    ..Limits::default()
                },
                "changes",
            ),
            (
                Limits {
                    delta_operations: 0,
                    ..Limits::default()
                },
                "operations",
            ),
            (
                Limits {
                    delta_atoms: 0,
                    ..Limits::default()
                },
                "atoms",
            ),
        ] {
            assert_eq!(
                refusal(&base, &raw, &body_only(), &limits),
                GuardError::Limit(expected)
            );
        }
        let mut raw = insertion();
        raw["changes"][0]["msg"] = json!("xx");
        assert_eq!(
            refusal(
                &base,
                &bytes(&raw),
                &body_only(),
                &Limits {
                    message_bytes: 1,
                    ..Limits::default()
                }
            ),
            GuardError::Limit("message bytes")
        );
    }

    #[test]
    fn collab_guard_preimport_dependency_peer_frontier_and_counter_limits() {
        let base = accepted("", "");
        let mut raw = insertion();
        raw["changes"][0]["deps"] = json!(["0@99"]);
        assert_eq!(
            refusal(
                &base,
                &bytes(&raw),
                &body_only(),
                &Limits {
                    delta_dependencies: 0,
                    ..Limits::default()
                }
            ),
            GuardError::Limit("dependencies")
        );
        assert_eq!(
            refusal(
                &base,
                &bytes(&raw),
                &body_only(),
                &Limits {
                    peers: 1,
                    ..Limits::default()
                }
            ),
            GuardError::Limit("peers")
        );
        raw = insertion();
        raw["start_version"] = json!({"7": 0});
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::InvalidDependency
        );
        raw = insertion();
        raw["changes"][0]["lamport"] = json!(u32::MAX);
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::Limit("lamport")
        );
    }

    #[test]
    fn collab_guard_output_text_and_history_limits_discard_candidates() {
        let base = accepted("T", "a");
        let client = client(&base, 7);
        client.get_text("body").insert(1, "bc").unwrap();
        let raw = delta(&client, &base.version());
        assert_eq!(
            refusal(
                &base,
                &raw,
                &body_only(),
                &Limits {
                    text_bytes: 3,
                    ..Limits::default()
                }
            ),
            GuardError::Limit("text bytes")
        );
        assert_eq!(
            refusal(
                &base,
                &raw,
                &body_only(),
                &Limits {
                    history_atoms: 3,
                    delta_atoms: 3,
                    ..Limits::default()
                }
            ),
            GuardError::Limit("history atoms")
        );
    }

    #[test]
    fn collab_guard_full_snapshot_retains_history_and_does_not_reset_budget() {
        let base = accepted("", "");
        let client = client(&base, 7);
        client.get_text("body").insert(0, "xx").unwrap();
        client.get_text("body").delete(0, 2).unwrap();
        let prepared = base
            .prepare_delta(
                &delta(&client, &base.version()),
                &body_only(),
                &Limits::default(),
            )
            .unwrap();
        assert_eq!(prepared.body(), "");
        let loaded =
            AcceptedDoc::from_trusted_snapshot(prepared.snapshot(), &Limits::default()).unwrap();
        assert_eq!(loaded.doc.len_ops(), 4);
        let limits = Limits {
            history_atoms: 3,
            delta_atoms: 3,
            ..Limits::default()
        };
        assert!(matches!(
            AcceptedDoc::from_trusted_snapshot(prepared.snapshot(), &limits),
            Err(GuardError::Limit("history atoms"))
        ));
    }

    #[test]
    fn collab_guard_snapshot_constructor_refuses_unsupported_history_and_shallow_state() {
        let doc = LoroDoc::new();
        doc.get_text("secret").insert(0, "x").unwrap();
        doc.get_text("secret").delete(0, 1).unwrap();
        doc.commit();
        assert!(matches!(
            AcceptedDoc::from_trusted_snapshot(
                &doc.export(ExportMode::Snapshot).unwrap(),
                &Limits::default()
            ),
            Err(GuardError::UnsupportedContainer)
        ));
        let base = accepted("title", "body");
        let shallow = base.doc.export(ExportMode::StateOnly(None)).unwrap();
        assert!(matches!(
            AcceptedDoc::from_trusted_snapshot(&shallow, &Limits::default()),
            Err(GuardError::ShallowState)
        ));
    }

    #[test]
    fn collab_guard_detached_and_uncommitted_states_are_refused_before_implicit_commit() {
        let base = accepted("", "body");
        base.doc.detach();
        assert!(matches!(
            base.prepare_delta(&bytes(&insertion()), &body_only(), &Limits::default()),
            Err(GuardError::DetachedState)
        ));
        let base = accepted("", "body");
        let before = base.version();
        base.doc.get_text("body").insert(0, "pending").unwrap();
        let pending_len = base.doc.get_pending_txn_len();
        let pending_version = base.doc.oplog_vv();
        assert!(pending_len > 0);
        assert!(matches!(
            base.prepare_delta(&bytes(&insertion()), &body_only(), &Limits::default()),
            Err(GuardError::UncommittedState)
        ));
        assert_eq!(base.doc.get_pending_txn_len(), pending_len);
        assert_eq!(base.doc.oplog_vv(), pending_version);
        assert_eq!(base.version(), before);
    }

    #[test]
    fn collab_guard_changed_limits_validate_the_base_before_a_shrinking_candidate() {
        let base = accepted("T", "ab😀é");
        let editor = client(&base, 7);
        editor.get_text("body").delete(0, 4).unwrap();
        let raw = delta(&editor, &base.version());
        assert_eq!(
            base.prepare_delta(&raw, &body_only(), &Limits::default())
                .unwrap()
                .body(),
            ""
        );
        assert_eq!(
            refusal(
                &base,
                &raw,
                &body_only(),
                &Limits {
                    text_bytes: 3,
                    ..Limits::default()
                }
            ),
            GuardError::Limit("text bytes")
        );
    }

    #[test]
    fn collab_guard_unchanged_limits_still_validate_the_new_candidate() {
        let limits = Limits {
            text_bytes: 3,
            ..Limits::default()
        };
        let base = AcceptedDoc::from_trusted_text("T", "a", &limits).unwrap();
        let editor = client(&base, 7);
        editor.get_text("body").insert(1, "bc").unwrap();
        assert_eq!(
            refusal(
                &base,
                &delta(&editor, &base.version()),
                &body_only(),
                &limits
            ),
            GuardError::Limit("text bytes")
        );
    }

    #[test]
    fn collab_guard_changed_internal_revision_cannot_reuse_its_validation() {
        let base = accepted("T", "body");
        base.doc.get_text("secret").insert(0, "x").unwrap();
        base.doc.commit();
        assert_ne!(base.doc.oplog_vv(), base.version());
        assert_eq!(
            refusal(
                &base,
                &bytes(&insertion()),
                &body_only(),
                &Limits::default()
            ),
            GuardError::UnsupportedContainer
        );
    }

    #[test]
    fn collab_guard_reused_and_fresh_base_validation_preserve_the_same_candidate() {
        let limits = Limits::default();
        let fresh_limits = Limits {
            message_bytes: limits.message_bytes - 1,
            ..limits.clone()
        };
        for (head, body) in [("", ""), ("Té", "a😀éZ")] {
            let base = accepted(head, body);
            let original = base.snapshot().to_vec();
            let editor = client(&base, 7);
            editor.get_text("body").insert(0, "👩‍💻").unwrap();
            let raw = delta(&editor, &base.version());
            let reused = base.prepare_delta(&raw, &body_only(), &limits).unwrap();
            let fresh = base
                .prepare_delta(&raw, &body_only(), &fresh_limits)
                .unwrap();
            assert_eq!(reused.head(), fresh.head());
            assert_eq!(reused.body(), fresh.body());
            assert_eq!(reused.normalized_delta(), fresh.normalized_delta());
            assert_eq!(reused.candidate.version(), fresh.candidate.version());
            assert_eq!(reused.touched_properties(), fresh.touched_properties());
            assert_eq!(reused.new_atoms(), fresh.new_atoms());
            assert_eq!(reused.is_duplicate(), fresh.is_duplicate());
            assert_eq!(
                reused.candidate.doc.get_deep_value(),
                fresh.candidate.doc.get_deep_value()
            );
            let reopened = AcceptedDoc::from_trusted_snapshot(reused.snapshot(), &limits).unwrap();
            assert_eq!(reopened.head(), fresh.head());
            assert_eq!(reopened.body(), fresh.body());
            assert_eq!(reopened.version(), fresh.candidate.version());
            assert_eq!(base.snapshot(), original);
            assert_eq!(base.head(), head);
            assert_eq!(base.body(), body);
        }
    }

    #[test]
    fn collab_guard_normalized_delta_and_trusted_snapshot_reconstruct_candidate() {
        let base = accepted("T", "a");
        let editor = client(&base, 7);
        editor.get_text("body").insert(1, "😀").unwrap();
        let prepared = base
            .prepare_delta(
                &delta(&editor, &base.version()),
                &body_only(),
                &Limits::default(),
            )
            .unwrap();
        let receiver = client(&base, 9);
        let schema: JsonSchema = serde_json::from_slice(prepared.normalized_delta()).unwrap();
        receiver.import_json_updates(schema).unwrap();
        assert_eq!(receiver.get_text("body").to_string(), prepared.body());
        let loaded =
            AcceptedDoc::from_trusted_snapshot(prepared.snapshot(), &Limits::default()).unwrap();
        assert_eq!(loaded.body(), prepared.body());
        assert_eq!(loaded.version(), prepared.candidate.version());
    }

    #[test]
    fn collab_guard_body_delete_cannot_name_accepted_head_atoms_in_either_direction() {
        for reverse in [false, true] {
            let base = accepted("H😀", "bc");
            let editor = client(&base, 7);
            if reverse {
                editor.get_text("body").delete(1, 1).unwrap();
                editor.get_text("body").delete(0, 1).unwrap();
            } else {
                editor.get_text("body").delete(0, 1).unwrap();
            }
            let mut raw: Value = serde_json::from_slice(&delta(&editor, &base.version())).unwrap();
            raw["changes"][0]["ops"][0]["content"]["start_id"] = json!("0@1");
            if reverse {
                assert!(
                    raw["changes"][0]["ops"][0]["content"]["len"]
                        .as_i64()
                        .unwrap()
                        < 0
                );
            }
            assert_eq!(
                refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
                GuardError::InvalidDeleteTarget
            );
        }
    }

    #[test]
    fn collab_guard_delete_targets_must_be_same_root_incoming_insertions() {
        let base = accepted("", "");
        let mut raw = insertion();
        raw["changes"][0]["ops"] = json!([
            {"container":"cid:root-head:Text", "counter":0, "content":{"type":"insert", "pos":0, "text":"H"}},
            {"container":"cid:root-body:Text", "counter":1, "content":{"type":"insert", "pos":0, "text":"B"}},
            {"container":"cid:root-body:Text", "counter":2, "content":{"type":"delete", "pos":0, "len":1, "start_id":"0@7"}}
        ]);
        assert_eq!(
            refusal(&base, &bytes(&raw), &both_properties(), &Limits::default()),
            GuardError::InvalidDeleteTarget
        );
        raw["changes"][0]["ops"][2]["content"]["start_id"] = json!("1@7");
        let valid = base
            .prepare_delta(&bytes(&raw), &both_properties(), &Limits::default())
            .unwrap();
        assert_eq!(valid.head(), "H");
        assert_eq!(valid.body(), "");
        assert_eq!(valid.touched_properties(), &both_properties());
        let updated = valid.into_accepted_after_commit();
        let mut invalid = insertion();
        invalid["changes"][0]["id"] = json!("0@8");
        invalid["changes"][0]["deps"] = json!(["2@7"]);
        invalid["changes"][0]["lamport"] = json!(3);
        invalid["changes"][0]["ops"][0]["content"] =
            json!({"type":"delete", "pos":0, "len":1, "start_id":"2@7"});
        assert_eq!(
            refusal(&updated, &bytes(&invalid), &body_only(), &Limits::default()),
            GuardError::InvalidDeleteTarget
        );
    }

    #[test]
    fn collab_guard_known_change_metadata_conflicts_are_not_successful_retries() {
        let base = accepted("", "")
            .prepare_delta(&bytes(&insertion()), &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        for (field, value) in [
            ("timestamp", json!(1)),
            ("lamport", json!(1)),
            ("msg", json!("changed")),
            ("deps", json!(["0@99"])),
        ] {
            let mut raw = insertion();
            raw["changes"][0][field] = value;
            assert_eq!(
                refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
                GuardError::ConflictingOperation
            );
        }
    }

    #[test]
    fn collab_guard_new_metadata_must_survive_normalization_exactly() {
        let base = accepted("", "");
        let mut raw = insertion();
        raw["changes"][0]["lamport"] = json!(42);
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::ConflictingOperation
        );
        raw = insertion();
        raw["changes"][0]["timestamp"] = json!(7);
        raw["changes"][0]["msg"] = json!("retained");
        let updated = base
            .prepare_delta(&bytes(&raw), &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        assert_history_size_oracle(&updated);
        assert!(
            updated
                .prepare_delta(&bytes(&raw), &body_only(), &Limits::default())
                .unwrap()
                .is_duplicate()
        );
    }

    #[test]
    fn collab_guard_retained_timestamp_metadata_matches_normalized_history() {
        let mut first = insertion();
        first["changes"][0]["timestamp"] = json!(10);
        let base = accepted("", "")
            .prepare_delta(&bytes(&first), &body_only(), &Limits::default())
            .unwrap()
            .into_accepted_after_commit();
        let mut next = insertion();
        next["changes"][0]["id"] = json!("1@7");
        next["changes"][0]["deps"] = json!(["0@7"]);
        next["changes"][0]["lamport"] = json!(1);
        next["changes"][0]["timestamp"] = json!(11);
        next["changes"][0]["ops"][0]["counter"] = json!(1);
        next["changes"][0]["ops"][0]["content"]["pos"] = json!(1);
        let prepared = base
            .prepare_delta(&bytes(&next), &body_only(), &Limits::default())
            .unwrap();
        assert_eq!(prepared.body(), "xx");
        let normalized: JsonSchema = serde_json::from_slice(prepared.normalized_delta()).unwrap();
        assert_eq!(normalized.changes.len(), 1);
        assert_eq!(normalized.changes[0].timestamp, 11);
        assert_eq!(normalized.changes[0].lamport, 1);
        assert_eq!(normalized.changes[0].deps, vec![ID::new(7, 0)]);
        let updated = prepared.into_accepted_after_commit();
        assert_history_size_oracle(&updated);
        assert!(
            updated
                .prepare_delta(&bytes(&next), &body_only(), &Limits::default())
                .unwrap()
                .is_duplicate()
        );
    }

    #[test]
    fn collab_guard_valid_first_invalid_second_import_cannot_poison_accepted() {
        let base = accepted("", "");
        let mut raw = insertion();
        let mut second = raw["changes"][0].clone();
        second["id"] = json!("0@8");
        second["deps"] = json!(["0@7"]);
        second["lamport"] = json!(1);
        second["ops"][0]["content"]["pos"] = json!(100);
        raw["changes"].as_array_mut().unwrap().push(second);
        assert_eq!(
            refusal(&base, &bytes(&raw), &body_only(), &Limits::default()),
            GuardError::ImportRefused
        );
        let valid = base
            .prepare_delta(&bytes(&insertion()), &body_only(), &Limits::default())
            .unwrap();
        assert_eq!(valid.body(), "x");
        assert_eq!(valid.candidate.doc.len_ops(), 1);
    }

    #[test]
    fn collab_guard_poisoned_candidate_cleanup_releases_owned_resources() {
        for _ in 0..3 {
            let doc = LoroDoc::new();
            let lifetime = Arc::new(());
            let weak = Arc::downgrade(&lifetime);
            doc.subscribe_root(Arc::new(move |_| {
                let _ = &lifetime;
            }))
            .detach();
            let mut raw = insertion();
            raw["changes"][0]["ops"][0]["content"]["pos"] = json!(100);
            let schema: JsonSchema = serde_json::from_value(raw).unwrap();
            assert!(weak.upgrade().is_some());
            assert!(matches!(
                import_complete(doc, schema),
                Err(GuardError::ImportRefused)
            ));
            assert!(weak.upgrade().is_none());
        }
        let base = accepted("", "");
        let valid = base
            .prepare_delta(&bytes(&insertion()), &body_only(), &Limits::default())
            .unwrap();
        assert_eq!(valid.body(), "x");
    }

    #[test]
    fn collab_guard_invalid_limit_configurations_fail_before_preparation() {
        let base = accepted("", "");
        for limits in [
            Limits {
                peers: 0,
                ..Limits::default()
            },
            Limits {
                history_atoms: i32::MAX as usize + 1,
                ..Limits::default()
            },
            Limits {
                delta_atoms: 1_048_577,
                ..Limits::default()
            },
            Limits {
                delta_changes: 16_385,
                ..Limits::default()
            },
            Limits {
                delta_bytes: 17 * 1024 * 1024,
                ..Limits::default()
            },
            Limits {
                history_bytes: 0,
                ..Limits::default()
            },
            Limits {
                snapshot_bytes: 0,
                ..Limits::default()
            },
        ] {
            assert_eq!(
                refusal(&base, &bytes(&insertion()), &body_only(), &limits),
                GuardError::InvalidLimits
            );
        }
    }

    #[test]
    fn collab_guard_candidate_history_change_and_byte_overflow_is_recoverable() {
        let base = accepted("", &"a".repeat(2048));
        let editor = client(&base, 7);
        editor.get_text("body").insert(0, "x").unwrap();
        let raw = delta(&editor, &base.version());
        assert_eq!(
            refusal(
                &base,
                &raw,
                &body_only(),
                &Limits {
                    history_changes: 1,
                    delta_changes: 1,
                    ..Limits::default()
                }
            ),
            GuardError::Limit("history changes")
        );
        let history = base.doc.export_json_updates_without_peer_compression(
            &VersionVector::default(),
            &base.version(),
        ).unwrap();
        let history_bytes = serde_json::to_vec(&history).unwrap().len();
        assert!(raw.len() < history_bytes);
        assert_eq!(
            refusal(
                &base,
                &raw,
                &body_only(),
                &Limits {
                    history_bytes,
                    delta_bytes: history_bytes,
                    ..Limits::default()
                }
            ),
            GuardError::Limit("history bytes")
        );
        assert!(
            base.prepare_delta(&raw, &body_only(), &Limits::default())
                .is_ok()
        );
    }

    #[test]
    fn collab_guard_candidate_snapshot_and_normalized_output_expansion_are_bounded() {
        let base = accepted("", "ab");
        let editor = client(&base, 7);
        let text: String = (0x400..0x800).filter_map(char::from_u32).collect();
        editor.get_text("body").insert(0, &text).unwrap();
        let raw = delta(&editor, &base.version());
        let unrestricted = base
            .prepare_delta(&raw, &body_only(), &Limits::default())
            .unwrap();
        assert!(unrestricted.snapshot().len() > base.snapshot().len());
        assert_eq!(
            refusal(
                &base,
                &raw,
                &body_only(),
                &Limits {
                    snapshot_bytes: unrestricted.snapshot().len() - 1,
                    ..Limits::default()
                }
            ),
            GuardError::Limit("snapshot bytes")
        );
        let raw = bytes(&insertion());
        let unrestricted = base
            .prepare_delta(&raw, &body_only(), &Limits::default())
            .unwrap();
        assert!(unrestricted.normalized_delta().len() > raw.len());
        assert_eq!(
            refusal(
                &base,
                &raw,
                &body_only(),
                &Limits {
                    delta_bytes: raw.len(),
                    ..Limits::default()
                }
            ),
            GuardError::Limit("delta bytes")
        );
    }
}
