//! What the user chose in a Trust Castle, as typed: the form every question carries to the
//! Program's adapter (`crate::runs`), and the patch the adapter answers with when a reply fills
//! fields (a saved query loaded, a claim revised, custody settings read).
//!
//! One source of truth: [`TEXTS`] and [`FLAGS`] name each text and each choice once, with its
//! default; [`T`] and [`F`] index them on both sides. A form is plain JSON:
//! `{"t": {key: text}, "f": {key: state}, "rules": [..], "measurements": [..], ..}`; a patch has
//! the same shape with only what changes.

use serde_json::{Map, Value as J, json};
use std::sync::Arc;

/// A text of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum T {
    Person,
    Contact,
    Readers,
    Term,
    Revision,
    Import,
    Anchor,
    Depth,
    Excluded,
    Subject,
    IdentityBudget,
    Weight0,
    Weight1,
    Weight2,
    Weight3,
    Cap0,
    Cap1,
    From,
    Until,
    Name,
    Concept,
    Unit,
    ClaimTitle,
    ClaimAmount,
    ClaimId,
    ClaimRevision,
    ClaimAsOf,
    ClaimImport,
    Recipe,
    RecipeRevision,
    PermitDays,
    Refresh,
    RootSubject,
    RootDocument,
    ServingSource,
    ServingTerm,
    CustodyStorage,
    CustodyItems,
    CustodyTerm,
}

/// Each text: its key, its default and the most characters it takes.
pub const TEXTS: [(&str, &str, usize); 39] = [
    ("person", "", 128),
    ("contact", "", 128),
    ("readers", "", 4096),
    ("term", "30", 8),
    ("revision", "0", 24),
    ("import", "", 32_768),
    ("anchor", "", 128),
    ("depth", "3", 4),
    ("excluded", "", 4096),
    ("subject", "", 128),
    ("identity_budget", "1024", 8),
    ("weight_need_linked", "1", 128),
    ("weight_receiver", "0.5", 128),
    ("weight_giver", "0.1", 128),
    ("weight_decay", "0.5", 128),
    ("cap_issuer", "", 128),
    ("cap_first_contact", "", 128),
    ("from", "", 40),
    ("until", "", 40),
    ("name", "My evidence analysis", 256),
    ("concept", "", 128),
    ("unit", "", 128),
    ("claim_title", "Contribution history claim", 256),
    ("claim_amount", "", 128),
    ("claim_id", "", 128),
    ("claim_revision", "0", 24),
    ("claim_as_of", "", 40),
    ("claim_import", "", 32_768),
    ("recipe", "", 128),
    ("recipe_revision", "0", 24),
    ("permit_days", "30", 8),
    ("refresh", "60", 8),
    ("root_subject", "", 128),
    ("root_document", "", 16_384),
    ("serving_source", "", 128),
    ("serving_term", "86400", 12),
    ("custody_storage", "8388608", 12),
    ("custody_items", "256", 8),
    ("custody_term", "31536000", 12),
];

/// A choice of the form: a switch (0 or 1) or one of a few states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum F {
    ContactOrgan,
    IssuerOrgan,
    Public,
    Withdrawn,
    AsOrgan,
    AnchorOrgan,
    Unilateral,
    SubjectOrgan,
    Receiving,
    People,
    AllVisible,
    Paths,
    Level0,
    Level1,
    Level2,
    /// 0 experience, 1 credential, 2 recommendation.
    ClaimCategory,
    ClaimExact,
    /// 0 quantity, 1 reporting occurrences, 2 positive occurrences.
    ClaimMetric,
    ClaimWithdrawn,
    RecipeEnabled,
    /// 0 receipt, 1 contact, 2 claim.
    ServingKind,
    ServingRecipe,
    CustodyEnabled,
    CustodyForwarding,
    IncludeContacts,
}

/// Each choice: its key, its default and how many states it has.
pub const FLAGS: [(&str, usize, usize); 25] = [
    ("contact_organ", 0, 2),
    ("issuer_organ", 0, 2),
    ("public", 0, 2),
    ("withdrawn", 0, 2),
    ("as_organ", 0, 2),
    ("anchor_organ", 0, 2),
    ("unilateral", 0, 2),
    ("subject_organ", 0, 2),
    ("receiving", 0, 2),
    ("people", 0, 2),
    ("all_visible", 0, 2),
    ("paths", 0, 2),
    ("level_need_linked", 1, 2),
    ("level_receiver", 0, 2),
    ("level_giver", 0, 2),
    ("claim_category", 0, 3),
    ("claim_exact", 0, 2),
    ("claim_metric", 0, 3),
    ("claim_withdrawn", 0, 2),
    ("recipe_enabled", 0, 2),
    ("serving_kind", 0, 3),
    ("serving_recipe", 0, 2),
    ("custody_enabled", 0, 2),
    ("custody_forwarding", 0, 2),
    ("include_contacts", 0, 2),
];

/// What a condition applies to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Target,
    Intermediary,
    Issuer,
    Counterparty,
    Endpoint,
    Serving,
    CustodySender,
    CustodyReader,
    CustodyForwardPeer,
}

impl Scope {
    pub const ALL: [Scope; 9] = [
        Scope::Target,
        Scope::Intermediary,
        Scope::Issuer,
        Scope::Counterparty,
        Scope::Endpoint,
        Scope::Serving,
        Scope::CustodySender,
        Scope::CustodyReader,
        Scope::CustodyForwardPeer,
    ];

    pub fn key(self) -> &'static str {
        [
            "target",
            "intermediary",
            "issuer",
            "counterparty",
            "endpoint",
            "serving",
            "custody_sender",
            "custody_reader",
            "custody_forward_peer",
        ][self as usize]
    }

    /// What the user reads.
    pub fn caption(self) -> &'static str {
        [
            "Path target",
            "Path intermediary",
            "Original evidence issuer",
            "Transfer counterparty",
            "Remote query endpoint",
            "Evidence query reader",
            "Custody sender",
            "Custody reader",
            "Evidence forwarding peer",
        ][self as usize]
    }

    pub fn parse(key: &str) -> Option<Scope> {
        Scope::ALL.into_iter().find(|s| s.key() == key)
    }
}

/// One condition: typed identities (empty: any), known or unknown contacts (0 either, 1 known,
/// 2 unknown), and an optional Organ proximity range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub scope: Scope,
    pub exclusion: bool,
    pub identities: String,
    pub known: u8,
    pub lower: String,
    pub upper: String,
    pub lower_inclusive: bool,
    pub upper_inclusive: bool,
}

impl Rule {
    pub fn new(scope: Scope, exclusion: bool) -> Rule {
        Rule {
            scope,
            exclusion,
            identities: String::new(),
            known: 0,
            lower: String::new(),
            upper: String::new(),
            lower_inclusive: true,
            upper_inclusive: true,
        }
    }

    pub fn to_json(&self) -> J {
        json!({ "scope": self.scope.key(), "exclusion": self.exclusion, "identities": self.identities, "known": self.known, "lower": self.lower, "upper": self.upper, "lower_inclusive": self.lower_inclusive, "upper_inclusive": self.upper_inclusive })
    }

    pub fn from_json(v: &J) -> Option<Rule> {
        let text = |k: &str| v.get(k).and_then(J::as_str).unwrap_or("").to_string();
        let flag = |k: &str, default: bool| v.get(k).and_then(J::as_bool).unwrap_or(default);
        Some(Rule {
            scope: Scope::parse(v.get("scope")?.as_str()?)?,
            exclusion: flag("exclusion", false),
            identities: text("identities"),
            known: v
                .get("known")
                .and_then(J::as_u64)
                .filter(|k| *k < 3)
                .unwrap_or(0) as u8,
            lower: text("lower"),
            upper: text("upper"),
            lower_inclusive: flag("lower_inclusive", true),
            upper_inclusive: flag("upper_inclusive", true),
        })
    }
}

/// At most this many conditions per scope.
pub const MAX_RULES: usize = 64;

/// What the form holds beyond texts and choices: values the Cell gave, kept as it wrote them and
/// sent back unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    /// The exact activity definitions an analysis is limited to (none: all permitted meanings).
    pub measurements: Vec<J>,
    /// Path-only exclusions a loaded query carried.
    pub path_exclusions: Vec<J>,
    /// The public proof sources and contact subjects added to the next remote questions.
    pub receipt_sources: Vec<J>,
    pub contact_subjects: Vec<J>,
    /// The profile claim being inspected (a signed claim document).
    pub snapshot: Option<J>,
    /// The version of the custody settings last read.
    pub custody_version: Option<u64>,
    /// This Cell's Organ, from the identity choices.
    pub organ: Arc<str>,
}

const LISTS: [&str; 4] = [
    "measurements",
    "path_exclusions",
    "receipt_sources",
    "contact_subjects",
];

impl Lists {
    fn list(&mut self, i: usize) -> &mut Vec<J> {
        match i {
            0 => &mut self.measurements,
            1 => &mut self.path_exclusions,
            2 => &mut self.receipt_sources,
            _ => &mut self.contact_subjects,
        }
    }

    /// Takes what `patch` names; whether anything changed.
    pub fn apply(&mut self, patch: &J) -> bool {
        let before = self.clone();
        for (i, key) in LISTS.iter().enumerate() {
            if let Some(v) = patch.get(*key).and_then(J::as_array) {
                *self.list(i) = v.clone();
            }
        }
        if let Some(v) = patch.get("snapshot") {
            self.snapshot = (!v.is_null()).then(|| v.clone());
        }
        if let Some(v) = patch.get("custody_version") {
            self.custody_version = v.as_u64();
        }
        if let Some(v) = patch.get("organ").and_then(J::as_str) {
            self.organ = v.into();
        }
        *self != before
    }
}

/// The whole form, as a question carries it.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub texts: Vec<Arc<str>>,
    pub flags: Vec<usize>,
    pub rules: Vec<Rule>,
    pub lists: Lists,
}

impl Default for Form {
    fn default() -> Self {
        Form {
            texts: TEXTS.iter().map(|t| Arc::from(t.1)).collect(),
            flags: FLAGS.iter().map(|f| f.1).collect(),
            rules: Vec::new(),
            lists: Lists::default(),
        }
    }
}

impl Form {
    /// Text `t` as typed.
    pub fn t(&self, t: T) -> &str {
        self.texts.get(t as usize).map_or("", |s| &**s)
    }

    /// Choice `f`'s state.
    pub fn n(&self, f: F) -> usize {
        self.flags.get(f as usize).copied().unwrap_or(0)
    }

    /// Whether switch `f` is on.
    pub fn on(&self, f: F) -> bool {
        self.n(f) != 0
    }

    pub fn rules_of(&self, scope: Scope) -> impl Iterator<Item = &Rule> {
        self.rules.iter().filter(move |r| r.scope == scope)
    }

    pub fn to_json(&self) -> J {
        let texts: Map<String, J> = TEXTS
            .iter()
            .zip(&self.texts)
            .map(|(t, v)| (t.0.to_string(), J::from(&**v)))
            .collect();
        let flags: Map<String, J> = FLAGS
            .iter()
            .zip(&self.flags)
            .map(|(f, v)| (f.0.to_string(), J::from(*v)))
            .collect();
        let l = &self.lists;
        json!({ "t": texts, "f": flags, "rules": self.rules.iter().map(Rule::to_json).collect::<Vec<_>>(), "measurements": l.measurements, "path_exclusions": l.path_exclusions, "receipt_sources": l.receipt_sources, "contact_subjects": l.contact_subjects, "snapshot": l.snapshot, "custody_version": l.custody_version, "organ": &*l.organ })
    }

    /// A form from its JSON: what is missing or unreadable is the default.
    pub fn from_json(v: &J) -> Form {
        let mut f = Form::default();
        for (key, text) in patch_texts(v) {
            f.texts[key as usize] = text.into();
        }
        for (key, state) in patch_flags(v) {
            f.flags[key as usize] = state;
        }
        if let Some(rules) = patch_rules(v) {
            f.rules = rules;
        }
        f.lists.apply(v);
        f
    }
}

/// The texts a form or a patch names, by index.
pub fn patch_texts(v: &J) -> Vec<(usize, &str)> {
    let Some(t) = v.get("t").and_then(J::as_object) else {
        return Vec::new();
    };
    TEXTS
        .iter()
        .enumerate()
        .filter_map(|(i, (key, _, _))| Some((i, t.get(*key)?.as_str()?)))
        .collect()
}

/// The choices a form or a patch names, by index, each within its states.
pub fn patch_flags(v: &J) -> Vec<(usize, usize)> {
    let Some(f) = v.get("f").and_then(J::as_object) else {
        return Vec::new();
    };
    FLAGS
        .iter()
        .enumerate()
        .filter_map(|(i, (key, _, states))| {
            let s = f.get(*key)?;
            let n = s
                .as_u64()
                .map(|n| n as usize)
                .or_else(|| s.as_bool().map(usize::from))?;
            (n < *states).then_some((i, n))
        })
        .collect()
}

/// The conditions a form or a patch gives, when it gives them (they replace the form's).
pub fn patch_rules(v: &J) -> Option<Vec<Rule>> {
    Some(
        v.get("rules")?
            .as_array()?
            .iter()
            .filter_map(Rule::from_json)
            .collect(),
    )
}

/// A patch's text entry.
pub fn text_patch(entries: &[(T, &str)]) -> J {
    let m: Map<String, J> = entries
        .iter()
        .map(|(t, v)| (TEXTS[*t as usize].0.to_string(), J::from(*v)))
        .collect();
    J::Object(m)
}

/// A patch's choice entry.
pub fn flag_patch(entries: &[(F, usize)]) -> J {
    let m: Map<String, J> = entries
        .iter()
        .map(|(f, v)| (FLAGS[*f as usize].0.to_string(), J::from(*v)))
        .collect();
    J::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_round_trips_and_a_patch_names_only_what_changes() {
        let mut f = Form::default();
        assert_eq!(f.t(T::Term), "30");
        assert_eq!(
            f.t(T::CustodyTerm),
            "31536000",
            "the tables and the indexes are in step"
        );
        assert!(f.on(F::Level0) && !f.on(F::IncludeContacts));
        f.texts[T::Person as usize] = "r_me".into();
        f.flags[F::ClaimMetric as usize] = 2;
        f.rules.push(Rule {
            identities: "organ:r_x".into(),
            known: 2,
            upper: "4".into(),
            upper_inclusive: false,
            ..Rule::new(Scope::CustodyReader, true)
        });
        f.lists
            .measurements
            .push(json!({ "meaning": { "concept_uid": "c_1" } }));
        f.lists.custody_version = Some(7);
        f.lists.organ = "r_organ".into();
        assert_eq!(Form::from_json(&f.to_json()), f);
        let patch = json!({ "t": text_patch(&[(T::Depth, "5")]), "f": flag_patch(&[(F::Paths, 1), (F::ClaimMetric, 9)]), "snapshot": { "statement": {} } });
        assert_eq!(patch_texts(&patch), [(T::Depth as usize, "5")]);
        assert_eq!(
            patch_flags(&patch),
            [(F::Paths as usize, 1)],
            "a state outside the choice is dropped"
        );
        assert_eq!(
            patch_rules(&patch),
            None,
            "no conditions named: the form's stay"
        );
        let mut lists = f.lists.clone();
        assert!(lists.apply(&patch) && lists.snapshot.is_some() && lists.measurements.len() == 1);
    }
}
