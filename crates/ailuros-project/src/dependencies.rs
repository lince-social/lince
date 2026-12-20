//! The Openness review: what a dependency obliges, who decided to accept it, and which operation
//! stops working without it.
//!
//! **Three independent decisions, never one.** Permission to *include* a payload, *availability*
//! of a tool, and proof that an *independent procedure* works are different questions with
//! different answers ([`ItemStatus`]). A model whose bytes travel with the package can still be
//! unusable; a tool that is installed can still be unredistributable; and a dependency that is
//! both present and installed still proves nothing about whether a builder could complete the
//! operation without it.
//!
//! **Three separate uses, never one.** Running a tool, incorporating its code or assets, and
//! redistributing the tool are assessed separately ([`Use`]). The review is keyed by item id, the
//! version or digest it was reviewed at, the use, and the affected operation, because the same
//! library can be fine to run and impossible to ship.
//!
//! **Never infer acceptance from an open-source label.** A detected licence name is evidence to
//! review, not a decision. Nothing here is accepted without an explicit recorded [`Decision`] with
//! the obligations it accepts, who recorded it and the evidence behind it. [`Review::record`] is
//! the only way in.
//!
//! **Which obligations block.** [`ObligationKind::FieldOfUse`], [`ObligationKind::Royalty`],
//! [`ObligationKind::Approval`], [`ObligationKind::Subscription`] and [`ObligationKind::Account`]
//! are the five that would give someone else control over building, modifying, repairing, selling
//! or sharing the design, so they block adoption from [`Phase::Custom`] onward unless an
//! independently tested replacement has passed. [`ObligationKind::RetainNotice`],
//! [`ObligationKind::ShareSource`] and [`ObligationKind::Attribution`] are duties that travel with
//! the payload: they do not block, and a shared copy must carry them ([`Shared::notices`]).
//! [`ObligationKind::Unknown`] blocks, because unverified terms stay unknown.
//!
//! **Private contracts stay out of the portable copy.** [`Review::record`] refuses any obligation
//! text carrying an absolute path, a home-directory reference or a drive prefix, so the inventory
//! cannot leak a local path, a credential or confidential terms into a shared package.

pub mod cargo;
pub mod discovery;
pub mod replacement;
mod permissions;
pub mod privacy;
pub mod bindings;
pub use permissions::{Permissions, Purpose};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use lince_ailuros_package::dependencies::{Inventory, Item};

use crate::objects::{ObjectKey, ObjectRef};
use crate::{Error, RevisionId};

/// The schema `requirements/decisions.json` carries.
pub const DECISIONS_SCHEMA: &str = "ailuros.decisions/1";

/// How far the design has got, which decides what blocks adoption.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    /// Use the equipment and software under their terms, and record any limits on reuse and
    /// sharing. Nothing blocks here; the decision is revisited before it is carried forward.
    Commodity,
    /// A builder must be able to complete the operation with independently available inputs and
    /// tools. Unresolved terms or an untested way around a restriction block adoption.
    Custom,
}

/// Which of the three assessments a review entry is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Use {
    /// Running the tool or model locally.
    Run,
    /// Incorporating its code, data or assets into the design.
    Incorporate,
    /// Redistributing it to someone else.
    Redistribute,
}

impl Use {
    /// The lowercase id used in keys and reports.
    pub fn id(self) -> &'static str {
        match self {
            Use::Run => "run",
            Use::Incorporate => "incorporate",
            Use::Redistribute => "redistribute",
        }
    }
}

/// Every use, in declaration order.
pub const USES: [Use; 3] = [Use::Run, Use::Incorporate, Use::Redistribute];

impl fmt::Display for Use {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// What a dependency obliges, sorted into the kinds that block and the kinds that travel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObligationKind {
    /// Keep a copyright notice with the copied files.
    RetainNotice,
    /// Offer the corresponding source of the covered files.
    ShareSource,
    /// Credit the origin where the covered work is used.
    Attribution,
    /// The terms restrict what the design may be used for.
    FieldOfUse,
    /// A payment is owed per unit, per seat or per sale.
    Royalty,
    /// Someone outside the project must permit the build, modification, repair, sale or sharing.
    Approval,
    /// A paid subscription is required for the operation to work at all.
    Subscription,
    /// A vendor account, licence server or key is required.
    Account,
    /// The terms have not been established. Unverified terms stay unknown.
    Unknown,
}

impl ObligationKind {
    /// The lowercase id used in reports.
    pub fn id(self) -> &'static str {
        match self {
            ObligationKind::RetainNotice => "retain-notice",
            ObligationKind::ShareSource => "share-source",
            ObligationKind::Attribution => "attribution",
            ObligationKind::FieldOfUse => "field-of-use",
            ObligationKind::Royalty => "royalty",
            ObligationKind::Approval => "approval",
            ObligationKind::Subscription => "subscription",
            ObligationKind::Account => "account",
            ObligationKind::Unknown => "unknown",
        }
    }

    /// The kind an [`ObligationKind::id`] names.
    pub fn from_id(id: &str) -> Option<ObligationKind> {
        [
            ObligationKind::RetainNotice,
            ObligationKind::ShareSource,
            ObligationKind::Attribution,
            ObligationKind::FieldOfUse,
            ObligationKind::Royalty,
            ObligationKind::Approval,
            ObligationKind::Subscription,
            ObligationKind::Account,
            ObligationKind::Unknown,
        ]
        .into_iter()
        .find(|kind| kind.id() == id)
    }

    /// Whether this obligation blocks adoption from [`Phase::Custom`] onward.
    ///
    /// The five control obligations do, and so does [`ObligationKind::Unknown`]: paying for
    /// components, materials, labour, testing and fabrication is compatible with independence, but
    /// needing someone else's permission is not, and not knowing is not either.
    pub fn blocks(self) -> bool {
        matches!(
            self,
            ObligationKind::FieldOfUse
                | ObligationKind::Royalty
                | ObligationKind::Approval
                | ObligationKind::Subscription
                | ObligationKind::Account
                | ObligationKind::Unknown
        )
    }

    /// Whether this obligation travels with the payload into a shared copy.
    pub fn travels(self) -> bool {
        matches!(
            self,
            ObligationKind::RetainNotice
                | ObligationKind::ShareSource
                | ObligationKind::Attribution
        )
    }

    /// Why this kind blocks, in a builder's words.
    pub fn why(self) -> &'static str {
        match self {
            ObligationKind::FieldOfUse => "the terms restrict what the design may be used for",
            ObligationKind::Royalty => "a royalty is owed on the design",
            ObligationKind::Approval => "an outside party must permit the operation",
            ObligationKind::Subscription => "the operation needs a paid subscription",
            ObligationKind::Account => {
                "the operation needs a vendor account, key or licence server"
            }
            ObligationKind::Unknown => "the terms have not been established",
            ObligationKind::RetainNotice => "a copyright notice must travel with the copied files",
            ObligationKind::ShareSource => "the corresponding source must be offered",
            ObligationKind::Attribution => "the origin must be credited",
        }
    }
}

impl fmt::Display for ObligationKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// One duty a dependency imposes, with exactly which files and acts it covers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Obligation {
    /// Which duty this is.
    pub kind: ObligationKind,
    /// The package-relative paths and the acts it covers. Never empty: an obligation that covers
    /// nothing in particular is an obligation nobody can discharge.
    pub covers: Vec<String>,
    /// The duty in the terms' own words, with no local path and no credential.
    pub text: String,
}

impl Obligation {
    /// A duty covering the given paths or acts.
    pub fn new(kind: ObligationKind, covers: &[&str], text: &str) -> Obligation {
        Obligation {
            kind,
            covers: covers.iter().map(|one| (*one).to_owned()).collect(),
            text: text.to_owned(),
        }
    }
}

/// A builder's recorded decision on one item's obligations.
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    /// The inventory item this decides.
    pub item: String,
    /// The duties this decision accepts, each with what it covers.
    pub obligations: Vec<Obligation>,
    /// Whether the duties are accepted. `false` records a deliberate refusal, which is as useful
    /// as an acceptance and is not the same as no decision at all.
    pub accepted: bool,
    /// Who recorded it. An empty name is refused: a decision with no author is not a decision.
    pub recorded_by: String,
    /// The checks under `evidence/` that support it, and the dependency items they relied on.
    pub evidence: Vec<ObjectRef>,
}

impl Decision {
    /// An acceptance with no obligations and no evidence, for the simplest case.
    pub fn accept(item: &str, recorded_by: &str) -> Decision {
        Decision {
            item: item.to_owned(),
            obligations: Vec::new(),
            accepted: true,
            recorded_by: recorded_by.to_owned(),
            evidence: Vec::new(),
        }
    }

    /// An inventory reference links two decisions. It cannot by itself answer
    /// the technical question for which a replacement is mandatory.
    fn has_proof(&self) -> bool {
        self.evidence.iter().any(|e| !matches!(&e.key, ObjectKey::Dependency { .. }))
    }

    /// The uses this decision covers.
    ///
    /// Running and incorporating are covered by any acceptance. Redistribution is covered only
    /// when no accepted obligation blocks: a field-of-use limit, a royalty, an approval, a
    /// subscription or an account means the payload does not travel, whatever the rest of the
    /// decision says.
    pub fn covers(&self, which: Use) -> bool {
        match which {
            Use::Run | Use::Incorporate => true,
            Use::Redistribute => !self
                .obligations
                .iter()
                .any(|obligation| obligation.kind.blocks()),
        }
    }
}

/// An operation that cannot proceed, and the dependency responsible.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Blocked {
    /// The inventory item responsible.
    pub item: String,
    /// The operation that becomes unavailable.
    pub operation: String,
    /// Why, in a builder's words.
    pub reason: String,
    /// The terms the item is offered under, as declared: shown beside the operation before
    /// anyone adopts it, so the cost of keeping it is read where the decision is made.
    pub terms: String,
    /// How to remove it, substitute a different part or run the missing comparison.
    pub replacement: Option<String>,
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Blocked {
            item,
            operation,
            reason,
            terms,
            replacement,
        } = self;
        write!(f, "{operation}: {reason} ({item}, terms: {terms})")?;
        if let Some(replacement) = replacement {
            write!(f, "; replacement: {replacement}")?;
        }
        Ok(())
    }
}

/// Yes, no, or not established. An unverified answer is never a yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tri {
    /// Established affirmatively.
    Yes,
    /// Established negatively.
    No,
    /// Not established. Unverified terms stay unknown.
    Unknown,
}

/// The three independent decisions about one item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemStatus {
    /// Is there permission to include this payload in the package?
    pub included: Tri,
    /// Is the tool actually available to run here?
    pub available: Tri,
    /// Has an independent procedure been shown to work without it?
    pub independent: Tri,
}

impl ItemStatus {
    /// Nothing established yet.
    pub const UNKNOWN: ItemStatus = ItemStatus {
        included: Tri::Unknown,
        available: Tri::Unknown,
        independent: Tri::Unknown,
    };
}

/// What a shared copy must exclude, and which derived data then needs review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shared {
    /// Item ids whose payloads must not travel: unresolved, restricted or unreviewed.
    pub excluded: Vec<String>,
    /// Operations and derived data that depended on an excluded item and now need review.
    pub needs_review: Vec<String>,
    /// The notices that must travel with what does ship.
    pub notices: Vec<Obligation>,
}

/// A typed change to the inventory or to the decisions recorded against it.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Add or replace one inventory item.
    Add(Box<Item>),
    /// Remove one inventory item and every decision that depended on it.
    Remove {
        /// The item id to remove.
        item: String,
    },
    /// Record a builder's decision on one item's obligations.
    Record(Box<Decision>),
    /// Record a decision and the exact acts its author assessed.
    Authorize(Box<Decision>, Permissions),
    /// An input changed: drop this item's decision and the decisions that depended on it.
    Invalidate {
        /// The item whose input changed.
        item: String,
    },
}

/// One reviewed combination: an item at a version or digest, for one use, affecting one operation.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    /// The inventory item id.
    pub item: String,
    /// The version or digest it was reviewed at. Changing it revisits the decision.
    pub at: String,
    /// Which of the three uses.
    pub which: Use,
    /// The operation this entry affects.
    pub operation: String,
}

/// What the inventory says about one reviewed combination.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    /// Includes provenance, supplier, version, terms, uses and obligations declared by the item.
    input: String,
    kind: String,
    discovered: bool,
    redistributable: bool,
    requires_notice: bool,
    private: bool,
    /// Whether the bytes travel inside the package.
    included: bool,
    /// A local decision alone cannot lift the model distributor’s restriction.
    private_model: bool,
    /// Whether the dependency itself can be obtained.
    obtainable: bool,
    /// Whether the terms are still unknown or unverified.
    unresolved: bool,
    /// The licence or agreement as declared.
    license: String,
    /// The replacement path, when one has been identified.
    alternative: Option<String>,
    /// Why the declaration stands as recorded.
    reason: Option<String>,
}

/// The Openness review of one project revision.
#[derive(Clone, Debug, Default)]
pub struct Review {
    entries: BTreeMap<Key, Entry>,
    /// The version or digest each item currently stands at.
    at: BTreeMap<String, String>,
    /// Package members identified by digest, retained across replacements at the same path.
    payloads: BTreeMap<String, BTreeSet<String>>,
    /// The decision recorded for each item, by item id.
    decisions: BTreeMap<String, Decision>,
    /// Each citation is about a particular file, role and derivation.
    /// Changing the bytes at the same path cannot renew a decision.
    source_pins: BTreeMap<String, BTreeMap<String, String>>,
    permissions: BTreeMap<String, Permissions>,
    /// The version or digest each decision was recorded against.
    recorded_at: BTreeMap<String, String>,
    /// item -> the items whose decisions cite it as evidence.
    dependents: BTreeMap<String, BTreeSet<String>>,
}

pub(crate) fn declaration_pin(item: &lince_ailuros_package::Item) -> String {
    let mut canonical = item.clone();
    canonical.affects.sort();
    canonical.affects.dedup();
    crate::session::sha256_hex(&serde_json::to_vec(&canonical).expect("string inventory fields"))
}

impl Review {
    /// An empty review.
    pub fn new() -> Review {
        Review::default()
    }

    /// Build the review from a declared inventory.
    ///
    /// Each item contributes one entry per use and per affected operation. The inventory does not
    /// say which of the three uses a revision makes of an item, so every use starts open and a
    /// recorded decision closes the ones a builder has actually assessed. An item carrying a digest
    /// is keyed by that digest, otherwise by its pinned revision: the Record asks for the version
    /// *or* digest, and a digest is the stronger of the two.
    pub fn from_inventory(inv: &Inventory) -> Review {
        let mut review = Review::new();
        for item in &inv.items {
            let at = item.sha256.clone().unwrap_or_else(|| item.revision.clone());
            let entry = Entry {
                input: declaration_pin(item),
                kind: item.kind.clone(),
                discovered: item.origin == "project dependency scan",
                redistributable: permissions::permits(&item.redistribution),
                requires_notice: item.redistribution.to_ascii_lowercase().contains(" with "),
                private: !privacy::portable_item(item),
                included: item.included,
                private_model: item.kind.starts_with("fmi3-") && item.redistribution != "permitted",
                obtainable: !matches!(
                    item.source.trim().to_ascii_lowercase().as_str(),
                    "unavailable" | "none" | ""
                ),
                unresolved: item.is_unresolved(),
                license: item.license.clone(),
                alternative: item.alternative.clone(),
                reason: item.reason.clone(),
            };
            review.at.insert(item.id.clone(), at.clone());
            for operation in &item.affects {
                for which in USES {
                    review.entries.insert(
                        Key {
                            item: item.id.clone(),
                            at: at.clone(),
                            which,
                            operation: operation.clone(),
                        },
                        entry.clone(),
                    );
                }
            }
        }
        review
    }

    /// The item ids in the review, sorted.
    pub fn items(&self) -> Vec<&str> {
        self.at.keys().map(String::as_str).collect()
    }

    /// Every reviewed combination, sorted.
    pub fn keys(&self) -> Vec<&Key> {
        self.entries.keys().collect()
    }

    /// The operations one item affects, sorted.
    pub fn operations(&self, item: &str) -> Vec<&str> {
        self.item_entries(item)
            .take_while(|(k, _)| k.which == Use::Run)
            .map(|(key, _)| key.operation.as_str())
            .collect()
    }

    /// The recorded decision for one item, if a builder has recorded one.
    pub fn decision(&self, item: &str) -> Option<&Decision> {
        self.decisions.get(item)
    }

    /// The licence or agreement `item` is declared under, to show beside the operations it
    /// affects and the replacement path a [`Blocked`] names.
    pub fn terms(&self, item: &str) -> Option<&str> {
        self.entry_of(item).map(|entry| entry.license.as_str())
    }

    /// The version or digest the decision on `item` was recorded against.
    pub fn recorded_at(&self, item: &str) -> Option<&str> {
        self.recorded_at.get(item).map(String::as_str)
    }

    /// `requirements/decisions.json`: every recorded decision, with its obligations, its evidence
    /// and the version or digest it was recorded against, so a decision taken on an earlier
    /// revision of an item still reads as one after the project is reopened.
    ///
    /// Evidence travels as the text form of each [`ObjectRef`], a durable identity and never a
    /// path, so the document carries no machine-local information.
    pub fn decisions_document(&self) -> Result<Vec<u8>, Error> {
        let mut entries = Vec::new();
        for (item, decision) in &self.decisions {
            let obligations: Vec<serde_json::Value> = decision
                .obligations
                .iter()
                .map(|obligation| {
                    serde_json::json!({
                        "kind": obligation.kind.id(),
                        "covers": obligation.covers,
                        "text": obligation.text,
                    })
                })
                .collect();
            entries.push(serde_json::json!({
                "item": decision.item,
                "at": self.recorded_at.get(item),
                "input": self.entry_of(item).map(|entry| &entry.input),
                "uses": self.permissions(item),
                "sources": self.source_pins.get(item),
                "accepted": decision.accepted,
                "recorded_by": decision.recorded_by,
                "obligations": obligations,
                "evidence": decision
                    .evidence
                    .iter()
                    .map(ObjectRef::to_string)
                    .collect::<Vec<_>>(),
            }));
        }
        let document = serde_json::json!({
            "schema": DECISIONS_SCHEMA,
            "decisions": entries,
            "payloads": self.payloads,
        });
        let mut text = serde_json::to_string_pretty(&document)
            .map_err(|error| Error::Io(error.to_string()))?;
        text.push('\n');
        Ok(text.into_bytes())
    }

    /// Restore the decisions a [`Review::decisions_document`] holds onto a review built from the
    /// same revision's inventory.
    ///
    /// Each decision goes through [`Review::record`], so one that names an item the inventory no
    /// longer declares, or carries a local path, is refused by name. The version it was recorded
    /// against is kept as written: a decision on an earlier revision of the item stays one to
    /// revisit. Nothing is restored unless every decision is.
    pub fn restore_decisions(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let refused = |why: String| Error::Refused(format!("requirements/decisions.json: {why}"));
        let document: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|e| refused(e.to_string()))?;
        if document["schema"] != DECISIONS_SCHEMA {
            return Err(refused(format!("the schema is not {DECISIONS_SCHEMA}")));
        }
        let entries = document["decisions"]
            .as_array()
            .ok_or_else(|| refused("no decisions list".to_owned()))?;
        let text = |entry: &serde_json::Value, field: &str| -> Result<String, Error> {
            entry[field]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| refused(format!("a decision has no {field}")))
        };
        let mut restored = self.clone();
        if let Some(payloads) = document.get("payloads") {
            let bindings: BTreeMap<String, BTreeSet<String>> =
                serde_json::from_value(payloads.clone()).map_err(|e| refused(e.to_string()))?;
            for (item, paths) in bindings {
                if !restored.at.contains_key(&item) {
                    return Err(refused(format!("unknown payload owner {item}")));
                }
                for path in &paths {
                    lince_ailuros_package::PackagePath::read(path)
                        .map_err(|e| refused(e.to_string()))?;
                }
                restored.payloads.entry(item).or_default().extend(paths);
            }
        }
        let mut stale = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for entry in entries {
            let item = text(entry, "item")?;
            if !seen.insert(item.clone()) {
                return Err(refused(format!("duplicate decision on {item}")));
            }
            if restored.entry_of(&item).map(|e| e.input.as_str()) != entry["input"].as_str() {
                stale.insert(item.clone());
            }
            let mut obligations = Vec::new();
            for obligation in entry["obligations"].as_array().into_iter().flatten() {
                let id = text(obligation, "kind")?;
                let kind = ObligationKind::from_id(&id)
                    .ok_or_else(|| refused(format!("{item}: no obligation kind {id}")))?;
                let covers: Vec<String> = obligation["covers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|one| one.as_str().map(str::to_owned))
                    .collect();
                obligations.push(Obligation {
                    kind,
                    covers,
                    text: text(obligation, "text")?,
                });
            }
            let mut evidence = Vec::new();
            for one in entry["evidence"].as_array().into_iter().flatten() {
                let one = one
                    .as_str()
                    .ok_or_else(|| refused(format!("{item}: evidence is not a reference")))?;
                evidence.push(ObjectRef::from_text(one)?);
            }
            let uses: Permissions = serde_json::from_value(entry["uses"].clone())
                .map_err(|_| refused(format!("missing or invalid uses of {item}")))?;
            restored.record_for(Decision {
                item: item.clone(),
                obligations,
                accepted: entry["accepted"]
                    .as_bool()
                    .ok_or_else(|| refused(format!("{item}: accepted is not a boolean")))?,
                recorded_by: text(entry, "recorded_by")?,
                evidence,
            }, uses)?;
            if !entry["sources"].is_null() {
                let pins: BTreeMap<String, String> = serde_json::from_value(entry["sources"].clone())
                    .map_err(|_| refused(format!("invalid evidence pins on {item}")))?;
                for (path, pin) in &pins {
                    if !restored.decisions[&item].evidence.iter().any(|e| e.path() == Some(path.as_str()))
                        || pin.len() != 64 || !pin.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(refused(format!("unknown or invalid source citation for {item}")));
                    }
                }
                restored.source_pins.insert(item.clone(), pins);
            }
            if let Some(at) = entry["at"].as_str() {
                restored.recorded_at.insert(item, at.to_owned());
            }
        }
        for id in stale {
            restored.invalidate(&id);
        }
        *self = restored;
        Ok(())
    }

    /// Three independent decisions, never one: permission to include a payload, availability of a
    /// tool, and proof that an independent procedure works.
    ///
    /// An item nobody has recorded a decision for is `Unknown` on all three, whatever its licence
    /// field says. A detected licence name is evidence to review, not an answer.
    pub fn status(&self, item: &str) -> ItemStatus {
        let Some(entry) = self.entry_of(item) else {
            return ItemStatus::UNKNOWN;
        };
        let decision = self.decisions.get(item);
        let current = self.recorded_at.get(item) == self.at.get(item);
        let included =
            match decision {
                Some(decision)
                    if current && decision.accepted && decision.covers(Use::Incorporate) =>
                {
                    if entry.included { Tri::Yes } else { Tri::No }
                }
                Some(decision) if current && !decision.accepted => Tri::No,
                _ => Tri::Unknown,
            };
        let available = match decision {
            _ if !entry.obtainable => Tri::No,
            Some(decision) if current && decision.accepted && decision.covers(Use::Run) => Tri::Yes,
            Some(decision) if current && !decision.accepted => Tri::No,
            _ => Tri::Unknown,
        };
        let independent = match decision {
            Some(decision) if current && decision.accepted && decision.has_proof() => {
                Tri::Yes
            }
            _ if entry.alternative.is_none() => Tri::No,
            _ => Tri::Unknown,
        };
        ItemStatus {
            included,
            available,
            independent,
        }
    }

    fn pin(file: &crate::session::Staged) -> String {
        let identity = (&file.digest, file.role.as_str(), &file.basis);
        crate::session::sha256_hex(&serde_json::to_vec(&identity).expect("string evidence identity"))
    }

    /// Freeze only this decision's citations, including those staged by an
    /// earlier operation in the same edit. An absent file supplies no pin.
    pub(crate) fn pin_sources<'a>(
        &mut self,
        item: &str,
        member: impl Fn(&str) -> Option<&'a crate::session::Staged>,
    ) {
        let Some(decision) = self.decisions.get(item) else { return };
        let pins = decision.evidence.iter().filter_map(|e| {
            let path = e.path()?;
            Some((path.to_owned(), Self::pin(member(path)?)))
        }).collect();
        if self.source_pins.get(item).is_some_and(|old| old != &pins) {
            // Same citation text, new bytes or producing tool. The author
            // renewed this decision, not the approvals that cite it.
            self.invalidate_from(item, true);
        }
        self.source_pins.insert(item.to_owned(), pins);
    }

    /// Remember ownership independently of permission, even before the first decision.
    pub(crate) fn bind_payload(&mut self, path: &str, digest: &str) {
        for (item, at) in &self.at {
            if at == digest {
                self.payloads.entry(item.clone()).or_default().insert(path.to_owned());
            }
        }
    }

    /// An old approval cannot authorize new bytes at a known path. Also check every
    /// declaration for these bytes, including copies staged under a different name.
    pub(crate) fn withheld_by<'a>(
        &'a self,
        path: &'a str,
        digest: &'a str,
        shared: &'a Shared,
    ) -> impl Iterator<Item = &'a str> {
        self.at.iter().filter_map(move |(item, at)| {
            let blocked = if at == digest {
                shared.excluded.contains(item) || self.status(item).included != Tri::Yes
            } else {
                self.payloads.get(item).is_some_and(|paths| paths.contains(path))
            };
            blocked.then_some(item.as_str())
        })
    }

    /// The item whose recorded decision permits including a payload with these exact bytes.
    ///
    /// A payload is authorized only by content: an item declared at this SHA-256 whose current
    /// decision accepts incorporating it and whose bytes travel ([`ItemStatus::included`] is
    /// [`Tri::Yes`]). A name, a licence label or a decision for other bytes authorizes nothing.
    pub fn authorizes_payload(&self, sha256: &str) -> Option<&str> {
        self.at
            .iter()
            .find(|(item, at)| at.as_str() == sha256 && self.status(item).included == Tri::Yes)
            .map(|(item, _)| item.as_str())
    }

    /// Review the currently staged dependencies. References to other items create
    /// invalidation edges, and cannot by themselves prove an independent run.
    pub(crate) fn verified_for(&self, session: &crate::session::Session, holds: impl Fn(&ObjectRef) -> bool) -> Self {
        let mut review = self.clone();
        let mut changed = BTreeSet::new();
        let stale = session.stale_derivations();
        for (id, paths) in &self.payloads {
            let mut present = false;
            let changed_payload = paths.iter().any(|path| {
                let Some(file) = session.sources().get(path) else { return false };
                present = true;
                self.at.get(id) != Some(&file.digest) || stale.contains_key(path)
            });
            if changed_payload || !present && !paths.is_empty() && self.entry_of(id).is_some_and(|e| e.included) {
                changed.insert(id.clone());
            }
        }
        if self.entries.values().any(|entry| entry.discovered) {
            let scan = discovery::Catalog::scan(session);
            for id in self.at.keys() {
                if self.entry_of(id).is_some_and(|entry| entry.discovered)
                    && (!scan.candidates.contains_key(id) || scan.unresolved.contains(id)) {
                    changed.insert(id.clone());
                }
            }
        }
        for (item, decision) in &mut review.decisions {
            let citations = self.source_pins.get(item);
            if citations.is_some_and(|pins| pins.iter().any(|(path, pin)| {
                session.sources().get(path).is_none_or(|f| Self::pin(f) != *pin)
                    || stale.contains_key(path)
            })) {
                changed.insert(item.clone());
            }
            let service = self.entry_of(item).is_some_and(|e| e.kind == "service");
            decision.evidence.retain(|object| {
                if !holds(object) || object.path().is_some_and(|path| {
                    citations.is_none_or(|pins| !pins.contains_key(path))
                }) {
                    return false;
                }
                if matches!(&object.key, ObjectKey::Dependency { .. }) {
                    return true;
                }
                if let ObjectKey::Source { path } = &object.key
                    && path.starts_with(replacement::PREFIX)
                {
                    return replacement::holds(session, item, path);
                }
                !service
            });
        }
        for id in changed {
            review.invalidate(&id);
        }
        review
    }

    /// Retain only proof a recipient can inspect. If a cited source
    /// changed or was withheld, later decisions that cite it also expire.
    pub(crate) fn for_delivery(&self, members: &BTreeMap<String, crate::session::Staged>) -> Self {
        let mut copy = self.clone();
        for (item, pins) in &self.source_pins {
            if pins.iter().any(|(path, pin)| members.get(path).is_none_or(|file| Self::pin(file) != *pin)) {
                copy.invalidate(item);
            }
        }
        for d in copy.decisions.values_mut() {
            d.evidence.retain(|r| match &r.key {
                ObjectKey::Source { path } => members.contains_key(path),
                ObjectKey::Dependency { .. } => true,
                _ => false,
            });
        }
        copy
    }

    /// This review with each decision's evidence narrowed to the references `holds` accepts.
    ///
    /// A reference is not a result: what adoption and release may count is evidence that exists
    /// and still passes now, which only the session holding the project can say.
    pub fn with_evidence_that(&self, holds: impl Fn(&ObjectRef) -> bool) -> Review {
        let mut review = self.clone();
        for decision in review.decisions.values_mut() {
            decision.evidence.retain(|evidence| holds(evidence));
        }
        review
    }

    /// Check adoption before applying a Custom choice.
    ///
    /// [`Phase::Commodity`] blocks nothing: the equipment and software are used under their terms
    /// and the limits are recorded for the next review. [`Phase::Custom`] blocks an item with no
    /// recorded decision, a refused decision, unresolved terms, or a control obligation with no
    /// independently tested replacement. Every block names the operation that becomes unavailable
    /// and how to remove, substitute or re-verify the dependency.
    pub fn adoptable(&self, phase: Phase) -> Result<(), Vec<Blocked>> {
        if phase == Phase::Commodity {
            return Ok(());
        }
        let mut blocked = Vec::new();
        for (key, entry) in &self.entries {
            if key.which == Use::Redistribute {
                // Redistribution is a release question, not an adoption question.
                continue;
            }
            let decision = self.decisions.get(&key.item);
            let current = self.recorded_at.get(&key.item) == Some(&key.at);
            let reason = match decision {
                None => Some(
                    "no decision on its obligations has been recorded; an open-source label is \
                     evidence to review, not an acceptance"
                        .to_owned(),
                ),
                Some(_) if !current => Some(format!(
                    "the recorded decision covers another version, not {}",
                    key.at
                )),
                Some(decision) if !decision.accepted => {
                    Some("the recorded decision refuses its obligations".to_owned())
                }
                Some(_) if entry.unresolved => Some(format!(
                    "the terms are still {}; unverified terms stay unknown",
                    entry.license
                )),
                Some(decision) if entry.kind == "service" && !decision.has_proof()
                    && !decision.obligations.iter().any(|o| o.kind.blocks()) => {
                    Some("The required service has no passing independent replacement.".into())
                }
                Some(decision) => decision
                    .obligations
                    .iter()
                    .find(|obligation| obligation.kind.blocks())
                    .filter(|_| !decision.has_proof())
                    .map(|obligation| {
                        format!(
                            "{} and no independent procedure has been shown to pass without it",
                            obligation.kind.why()
                        )
                    }),
            };
            if let Some(reason) = reason {
                blocked.push(Blocked {
                    item: key.item.clone(),
                    operation: key.operation.clone(),
                    reason,
                    terms: entry.license.clone(),
                    replacement: entry
                        .alternative
                        .clone()
                        .or_else(|| entry.reason.clone().map(|why| format!("recorded: {why}"))),
                });
            }
        }
        // Acceptance is withheld when the last way to perform an operation is gone (Openness,
        // "Withhold acceptance if the last way to verify, fabricate or repair the design
        // disappears"). A way is an item serving the operation that can still be obtained,
        // travels inside the package, or whose current decision cites an independent procedure
        // that passed. Each item responsible is named beside the operation.
        let mut ways: BTreeMap<&str, Vec<(&Key, &Entry, bool)>> = BTreeMap::new();
        for (key, entry) in &self.entries {
            if key.which != Use::Run {
                continue;
            }
            let current = self.recorded_at.get(&key.item) == Some(&key.at);
            let proven = self.decisions.get(&key.item).is_some_and(|decision| {
                current && decision.accepted && decision.has_proof()
            });
            ways.entry(key.operation.as_str()).or_default().push((
                key,
                entry,
                entry.obtainable || entry.included || proven,
            ));
        }
        for (operation, serving) in ways {
            if serving.iter().any(|(_, _, way)| *way) {
                continue;
            }
            for (key, entry, _) in serving {
                if blocked
                    .iter()
                    .any(|one| one.item == key.item && one.operation == operation)
                {
                    continue;
                }
                blocked.push(Blocked {
                    item: key.item.clone(),
                    operation: operation.to_owned(),
                    reason: format!(
                        "the last way to {operation} is gone: {} can no longer be obtained, does \
                         not travel with the project, and no independent procedure has passed \
                         without it",
                        key.item
                    ),
                    terms: entry.license.clone(),
                    replacement: entry.alternative.clone(),
                });
            }
        }
        finish(blocked)
    }

    /// Check release against the exact selected revision.
    ///
    /// Adoption is necessary but not sufficient: a release additionally requires that every
    /// decision was recorded against the exact version or digest the revision ships, and that an
    /// item whose obligations block carries the evidence of the replacement run. A decision
    /// recorded for an earlier version of the same item blocks the release and says so.
    pub fn releasable(&self, revision: &RevisionId) -> Result<(), Vec<Blocked>> {
        let mut blocked = match self.adoptable(Phase::Custom) {
            Ok(()) => Vec::new(),
            Err(reasons) => reasons,
        };
        for (item, at) in &self.at {
            let Some(recorded) = self.recorded_at.get(item) else {
                continue;
            };
            if recorded == at {
                continue;
            }
            for operation in self.operations(item) {
                blocked.push(Blocked {
                    item: item.clone(),
                    operation: operation.to_owned(),
                    reason: format!(
                        "revision {revision} ships {item} at {at} but the decision was recorded at \
                         {recorded}; revisit it before releasing"
                    ),
                    terms: self.terms(item).unwrap_or("undeclared").to_owned(),
                    replacement: self
                        .entry_of(item)
                        .and_then(|entry| entry.alternative.clone()),
                });
            }
        }
        blocked.sort();
        blocked.dedup();
        finish(blocked)
    }

    /// Record a builder's decision on one item's obligations.
    ///
    /// Refuses an item the inventory does not declare, an unnamed author, an obligation that
    /// covers nothing, and any obligation text carrying an absolute path, a home-directory
    /// reference or a drive prefix — a private contract must not reach the portable copy.
    pub fn record(&mut self, decision: Decision) -> Result<(), Error> {
        // A citation update retains the decision's stated acts. A record entered by the
        // inventory API can cover a project payload only, never a tool or factory delivery.
        let uses = self.permissions.get(&decision.item).copied()
            .unwrap_or(Permissions { project: true, ..Permissions::default() });
        self.record_for(decision, uses)
    }

    /// Private work is always separate from each recorded form of distribution.
    pub fn record_for(&mut self, decision: Decision, uses: Permissions) -> Result<(), Error> {
        let Some(at) = self.at.get(&decision.item).cloned() else {
            return Err(Error::Refused(format!(
                "{} is not declared in requirements/dependencies.json, so there is nothing to \
                 decide about",
                decision.item
            )));
        };
        if decision.recorded_by.trim().is_empty() {
            return Err(Error::Refused(format!(
                "the decision on {} names no author; a decision with no author is not a decision",
                decision.item
            )));
        }
        for obligation in &decision.obligations {
            if obligation.covers.is_empty() {
                return Err(Error::Refused(format!(
                    "the {} obligation on {} covers no file or act, so nobody can discharge it",
                    obligation.kind, decision.item
                )));
            }
            if let Some(found) = absolute_path_in(&obligation.text) {
                return Err(Error::Refused(format!(
                    "the {} obligation on {} carries the local path {found}; private contracts and \
                     machine-local paths stay out of the portable copy",
                    obligation.kind, decision.item
                )));
            }
            for covered in &obligation.covers {
                if let Some(found) = absolute_path_in(covered) {
                    return Err(Error::Refused(format!(
                        "the {} obligation on {} covers the local path {found}; use a \
                         package-relative path",
                        obligation.kind, decision.item
                    )));
                }
            }
        }
        // Replacing a citation must also forget its old reverse edges.
        if self.decisions.get(&decision.item).is_some_and(|old|
            old != &decision || self.permissions(&decision.item) != uses) {
            self.invalidate(&decision.item);
        }
        for object in &decision.evidence {
            if let ObjectKey::Dependency { id } = &object.key
                && id != &decision.item
            {
                self.dependents
                    .entry(id.clone())
                    .or_default()
                    .insert(decision.item.clone());
            }
        }
        self.permissions.insert(decision.item.clone(), uses);
        self.recorded_at.insert(decision.item.clone(), at);
        self.decisions.insert(decision.item.clone(), decision);
        Ok(())
    }

    /// What a shared copy must exclude, and which derived data then needs review.
    ///
    /// An item is excluded when its terms are unresolved, when no decision permits redistributing
    /// it, or when the decision refuses it. Everything those items affect goes to
    /// [`Shared::needs_review`], so the recipient is told which operation became unavailable
    /// instead of discovering it. The notices are the duties that travel with what does ship; none
    /// of them can carry a local path, because [`Review::record`] refuses one.
    pub fn shareable(&self) -> Shared {
        self.for_recipient(Purpose::Project)
    }

    pub fn for_recipient(&self, purpose: Purpose) -> Shared {
        let mut excluded: BTreeSet<String> = BTreeSet::new();
        let mut needs_review: BTreeSet<String> = BTreeSet::new();
        let mut notices: Vec<Obligation> = Vec::new();
        for item in self.at.keys() {
            let decision = self.decisions.get(item);
            let tool = self.entry_of(item).is_some_and(|e| e.kind == "tool-binary");
            let permitted = match purpose {
                Purpose::Bundle if !tool => self.approved(item, Purpose::Project)
                    || self.approved(item, Purpose::Bundle),
                Purpose::Private => false,
                _ => self.approved(item, purpose),
            };
            if !permitted {
                excluded.insert(item.clone());
                // An external service never travels. A portable, independently
                // repeated procedure can serve its operation without it.
                if self.entry_of(item).is_some_and(|e| e.kind == "service" && !e.included && !e.private && !e.unresolved)
                    && self.status(item).independent == Tri::Yes
                    && decision.is_some_and(privacy::portable_decision)
                {
                    continue;
                }
                for operation in self.operations(item) {
                    needs_review.insert(operation.to_owned());
                }
                continue;
            }
            if let Some(decision) = decision {
                for obligation in &decision.obligations {
                    if obligation.kind.travels() {
                        notices.push(obligation.clone());
                    }
                }
            }
        }
        notices.sort();
        notices.dedup();
        Shared {
            excluded: excluded.into_iter().collect(),
            needs_review: needs_review.into_iter().collect(),
            notices,
        }
    }

    /// A changed input invalidates only dependent decisions.
    ///
    /// Drops the decision on `item` and, transitively, every decision whose evidence cited `item`
    /// as a dependency. Returns the item ids whose decisions were dropped, sorted, so a builder
    /// sees exactly what must be decided again — and, just as importantly, sees that nothing else
    /// moved.
    pub fn invalidate(&mut self, item: &str) -> Vec<String> {
        self.invalidate_from(item, false)
    }

    fn invalidate_from(&mut self, item: &str, keep_item: bool) -> Vec<String> {
        let mut dropped: BTreeSet<String> = BTreeSet::new();
        let mut pending = vec![item.to_owned()];
        while let Some(current) = pending.pop() {
            if !dropped.insert(current.clone()) {
                continue;
            }
            if let Some(dependents) = self.dependents.get(&current) {
                pending.extend(dependents.iter().cloned());
            }
        }
        if keep_item {
            dropped.remove(item);
        }
        let mut invalidated = Vec::new();
        for one in &dropped {
            if self.decisions.remove(one).is_some() {
                self.recorded_at.remove(one);
                self.permissions.remove(one);
                self.source_pins.remove(one);
                invalidated.push(one.clone());
            }
        }
        self.dependents.retain(|key, targets| {
            targets.retain(|id| !dropped.contains(id));
            !dropped.contains(key) && !targets.is_empty()
        });
        invalidated
    }

    /// Apply one typed change.
    pub fn apply(&mut self, change: Change) -> Result<Vec<String>, Error> {
        match change {
            Change::Add(item) => {
                let id = item.id.clone();
                let inventory = Inventory::new(vec![*item]);
                let added = Review::from_inventory(&inventory);
                let moved = added.entry_of(&id) != self.entry_of(&id)
                    || added.at.get(&id) != self.at.get(&id);
                self.entries.retain(|key, _| key.item != id);
                self.entries.extend(added.entries);
                self.at.extend(added.at);
                // The digest can stay fixed while supplier, version or use changes.
                Ok(if moved {
                    self.invalidate(&id)
                } else {
                    Vec::new()
                })
            }
            Change::Remove { item } => {
                let invalidated = self.invalidate(&item);
                self.entries.retain(|key, _| key.item != item);
                self.at.remove(&item);
                self.payloads.remove(&item);
                self.dependents.remove(&item);
                Ok(invalidated)
            }
            Change::Authorize(decision, uses) => {
                self.record_for(*decision, uses)?;
                Ok(Vec::new())
            }
            Change::Record(decision) => {
                self.record(*decision)?;
                Ok(Vec::new())
            }
            Change::Invalidate { item } => Ok(self.invalidate(&item)),
        }
    }

    /// Any entry for one item, which every entry of that item shares.
    fn item_entries<'a>(&'a self, item: &str) -> impl Iterator<Item = (&'a Key, &'a Entry)> + use<'a> {
        let start = Key {
            item: item.to_owned(), at: String::new(), which: Use::Run, operation: String::new(),
        };
        let id = start.item.clone();
        self.entries.range(start..).take_while(move |(key, _)| key.item == id)
    }

    fn entry_of(&self, item: &str) -> Option<&Entry> {
        self.item_entries(item).next().map(|(_, entry)| entry)
    }
}

/// `Ok(())` for an empty list, the list otherwise.
fn finish(blocked: Vec<Blocked>) -> Result<(), Vec<Blocked>> {
    if blocked.is_empty() {
        Ok(())
    } else {
        Err(blocked)
    }
}

/// The first absolute path, home reference or drive prefix in `text`, if there is one.
///
/// A shared inventory must never leak a local path or a credential, so this is checked on the way
/// in rather than on the way out: a decision that carries one is refused outright.
pub fn absolute_path_in(text: &str) -> Option<String> {
    for word in text.split(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
        let word = word.trim_end_matches(|c: char| matches!(c, ',' | ';' | '.' | ')'));
        if word.is_empty() {
            continue;
        }
        if word.starts_with('/') || word.starts_with("~/") || word.starts_with("\\\\") {
            return Some(word.to_owned());
        }
        let bytes = word.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/')
        {
            return Some(word.to_owned());
        }
    }
    None
}
