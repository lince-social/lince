use std::collections::{BTreeMap, BTreeSet};

use nucleus::{DecimalValue, RecordKind};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessSnapshotLimits {
    pub records: usize,
    pub concepts: usize,
    pub concept_parents: usize,
    pub assertions: usize,
    pub places: usize,
    pub roles: usize,
    pub visibility_rules: usize,
    pub linguas: usize,
    pub lingua_concepts: usize,
    pub message_drafts: usize,
    pub targets: usize,
    pub extensions: usize,
    pub row_bytes: usize,
    pub metadata_bytes: usize,
    pub content_bytes: usize,
}

impl Default for AccessSnapshotLimits {
    fn default() -> Self {
        Self {
            records: 4096,
            concepts: 4096,
            concept_parents: 65536,
            assertions: 32768,
            places: 4096,
            roles: 4096,
            visibility_rules: 32768,
            linguas: 4096,
            lingua_concepts: 65536,
            message_drafts: 4096,
            targets: 256,
            extensions: 4096,
            row_bytes: 1024 * 1024,
            metadata_bytes: 16 * 1024 * 1024,
            content_bytes: 16 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordMetadata {
    pub uid: String,
    pub kind: RecordKind,
    pub organ_uid: Option<String>,
    pub deleted: bool,
    pub replica_root: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptMetadata {
    pub uid: String,
    pub name: String,
    pub origin_organ: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptParentMetadata {
    pub concept_uid: String,
    pub parent_uid: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssertionRole {
    Ordinary,
    Identity,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AssertionMetadata {
    pub uid: String,
    pub subject_uid: String,
    pub predicate_uid: String,
    pub object_uid: Option<String>,
    pub object_uri: Option<String>,
    pub role: AssertionRole,
    pub quantity: Option<DecimalValue>,
    pub unit_uid: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinguaVisibility {
    Private,
    Shared,
    Public,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinguaMetadata {
    pub uid: String,
    pub name: String,
    pub owner_organ: Option<String>,
    pub visibility: LinguaVisibility,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinguaConceptMetadata {
    pub lingua_uid: String,
    pub concept_uid: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisibilitySubject {
    Public,
    Actor(String),
    Organ(String),
    Role(i64),
    Unsupported {
        kind: String,
        uid: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisibilityTarget {
    Record(String),
    Concept(String),
    Place(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibilityGrant {
    Visible,
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibilityRuleMetadata {
    pub uid: String,
    pub subject: VisibilitySubject,
    pub target: VisibilityTarget,
    pub field: Option<String>,
    pub grant: VisibilityGrant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MessageDraftMetadata {
    pub record_uid: String,
    pub author_uid: String,
    pub operator_uid: String,
    pub thread_uid: Option<String>,
    pub metadata: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AccessMetadataSnapshot {
    pub records: Vec<RecordMetadata>,
    pub concepts: Vec<ConceptMetadata>,
    pub concept_parents: Vec<ConceptParentMetadata>,
    pub assertions: Vec<AssertionMetadata>,
    pub resolved_links: BTreeMap<String, String>,
    pub places: BTreeSet<String>,
    pub role_ids: BTreeSet<i64>,
    pub visibility_rules: Vec<VisibilityRuleMetadata>,
    pub linguas: Vec<LinguaMetadata>,
    pub lingua_concepts: Vec<LinguaConceptMetadata>,
    pub message_drafts: Vec<MessageDraftMetadata>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionContent {
    pub version: i64,
    pub fields: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TargetRecordContent {
    pub uid: String,
    pub kind: RecordKind,
    pub organ_uid: Option<String>,
    pub deleted: bool,
    pub replica_root: Option<String>,
    pub slug: Option<String>,
    pub head: String,
    pub body: String,
    pub quantity: DecimalValue,
    pub unit_uid: Option<String>,
    pub place_uid: Option<String>,
    pub extensions: BTreeMap<String, ExtensionContent>,
}
