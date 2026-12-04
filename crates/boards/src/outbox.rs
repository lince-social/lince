//! Backend actions the boards send that are not field writes — assertions, threads, a Stop — and
//! their receipts. Each goes out as Content's generic `Request::Action` (`World::action`), its
//! action a small JSON object the Program translates into the engine's action
//! ([`Action::json`]), and its answer is read from Content's tracked receipts (`World::receipt`).
//! The outbox also keeps what it sent, for tests and diagnostics.

use lince_content::bus::{MutationId, RecordId};
use lince_content::store::ReceiptState;
use lince_content::world::World;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::sync::Arc;

/// An action on the backend.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Asserts on `record` (`Mutation::Assertion`): a concept by name, or the exact concept when
    /// `pinned` names it; an optional target (a Record's slug or id) or address; an exact amount
    /// and a unit. The same concept and target again changes that assertion (E34).
    Assert {
        record: RecordId,
        concept: Arc<str>,
        pinned: Option<Arc<str>>,
        target: Option<Arc<str>>,
        address: Option<Arc<str>>,
        amount: Option<Arc<str>>,
        unit: Option<Arc<str>>,
    },
    /// Retracts one assertion of `record` (`Mutation::RetractAssertion`).
    Retract {
        record: RecordId,
        assertion: RecordId,
    },
    /// Sets the quantity of `concept`'s assertion on `record` to `position`, adding the
    /// assertion when missing (`Mutation::NumberAssertion`, A36).
    Number {
        record: RecordId,
        concept: Arc<str>,
        position: u32,
    },
    /// A thread attached to `record` (`Action::CreateThread`, T26).
    CreateThread { record: RecordId, title: Arc<str> },
    /// A finished message in `thread` (`Action::CreateMessage`, T37).
    CreateMessage { thread: RecordId, body: Arc<str> },
    /// Asks the assistant writing in `thread` to stop (`FioteRequest::Stop`, T76).
    Stop { thread: RecordId },
    /// A private Lingua named `name` (`Command::CreateVocabulary`, O24), owned by the Organ
    /// chosen ("Organ (create or adopt into)"); `None`: this Cell's Organ.
    CreateLingua {
        name: Arc<str>,
        organ: Option<RecordId>,
    },
    /// A concept in `lingua` (`Action::CreateConcept`, O39).
    CreateConcept { lingua: RecordId, name: Arc<str> },
    /// Makes `concept` the main identity of `record` (`Action::SetIdentity`, O49).
    SetIdentity { record: RecordId, concept: RecordId },
    /// A term of `concept` (`Command::AddTerm`, O59); `language` empty: every language.
    AddTerm {
        concept: RecordId,
        name: Arc<str>,
        language: Arc<str>,
        preferred: bool,
        personal: bool,
    },
    /// A new definition version of `concept` (`Command::ReviseDefinition`, O57).
    ReviseDefinition {
        concept: RecordId,
        definition: Arc<str>,
    },
    /// A finished message in `thread` with what plain [`Action::CreateMessage`] cannot carry
    /// (T37, T46–T66): its mentions as byte ranges of `body` and their Records (the adapter writes
    /// them as `[text](record:uid)`, `threads::mentions::encode`), its content parts as the
    /// backend's `MessagePart` JSON, and literal text (the body sent as a plain text part, never a
    /// command, T65).
    PostMessage {
        thread: RecordId,
        body: Arc<str>,
        mentions: Vec<(u32, u32, RecordId)>,
        parts: Vec<Value>,
        literal: bool,
    },
    /// Publishes `lingua` at the revision shown (`Command::Publish`, O29).
    Publish { lingua: RecordId },
    /// Withdraws a publication (`Command::Withdraw`, O30).
    Withdraw { publication: RecordId },
    /// Adopts a publication into the Organ chosen, `None` this Cell's (`Command::Adopt`, O31).
    Adopt {
        publication: RecordId,
        organ: Option<RecordId>,
    },
    /// Adopts a pasted Vocabulary package into the Organ chosen, `None` this Cell's
    /// (`Command::AdoptPackage`, O31).
    AdoptPackage {
        package: Arc<str>,
        organ: Option<RecordId>,
    },
    /// Adds a translation package's reviewed terms (`Command::ImportTranslations`, O35).
    ImportTranslations { package: Arc<str> },
    /// The display language, per Person when signed in (`Command::SetLanguage`, O62).
    SetLanguage { language: Arc<str> },
    /// The terminology context (`Command::SetTerminologyContext`, O51, O63).
    SetContext { context: Arc<str> },
    /// Uses a visible term of `concept` in this context (`Command::PreferTerm`, O63).
    PreferTerm { concept: RecordId, term: RecordId },
    /// Uses typed wording for `concept` in this context (`Command::UseWording`, O63).
    UseWording {
        concept: RecordId,
        wording: Arc<str>,
    },
    /// Hides or shows a shared source term in this context (`Command::HideTerm`, O63).
    HideTerm { term: RecordId, hidden: bool },
    /// Restores `concept`'s original wording in this context (`Command::RestoreOriginal`, O63).
    RestoreOriginal { concept: RecordId },
    /// Returns `concept` to automatic wording (`Command::ResetTerminology`, O63).
    ResetWording { concept: RecordId },
    /// Applies a reviewed change of a feature's meaning (`Command::BindFeature`, O64).
    BindFeature {
        feature: Arc<str>,
        concept: RecordId,
        enabled: bool,
        write: bool,
    },
    /// A distinct meaning in `lingua` from a term, its language and a definition
    /// (`Command::CreateConcept`, O56).
    CreateMeaning {
        lingua: RecordId,
        name: Arc<str>,
        language: Arc<str>,
        definition: Arc<str>,
    },
    /// Keeps a knowledge item as a reference Record (O71) in `organ` (the Organ chosen for kept
    /// references and saved knowledge), else this Cell's Organ.
    KeepReference {
        source: Arc<str>,
        item: Arc<str>,
        organ: Option<RecordId>,
    },
    /// A change of the knowledge sources or of saved knowledge (O66, O71), as
    /// `ontology::KnowledgeChange::json` writes it.
    Knowledge { change: Arc<str> },
    /// A new group from `thread`'s call window, inviting `organs` (M47); the receipt names the group.
    InviteGroup {
        thread: RecordId,
        name: Arc<str>,
        organs: Vec<RecordId>,
    },
}

/// How the backend answered an action.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Applied; the Record it made, if any.
    Accepted(Option<RecordId>),
    Refused(Arc<str>),
}

fn opt(s: &Option<Arc<str>>) -> Value {
    s.as_deref().map_or(Value::Null, Value::from)
}

impl Action {
    /// The Record the action is about (the request's `record`).
    pub fn record(&self) -> Option<RecordId> {
        match self {
            Action::Assert { record, .. }
            | Action::Retract { record, .. }
            | Action::Number { record, .. }
            | Action::CreateThread { record, .. } => Some(*record),
            Action::CreateMessage { thread, .. }
            | Action::Stop { thread }
            | Action::PostMessage { thread, .. } => Some(*thread),
            Action::CreateLingua { .. } => None,
            Action::CreateConcept { lingua, .. } => Some(*lingua),
            Action::SetIdentity { record, .. } => Some(*record),
            Action::AddTerm { concept, .. } | Action::ReviseDefinition { concept, .. } => {
                Some(*concept)
            }
            Action::Publish { lingua } | Action::CreateMeaning { lingua, .. } => Some(*lingua),
            Action::Withdraw { publication } | Action::Adopt { publication, .. } => {
                Some(*publication)
            }
            Action::PreferTerm { concept, .. }
            | Action::UseWording { concept, .. }
            | Action::RestoreOriginal { concept }
            | Action::ResetWording { concept }
            | Action::BindFeature { concept, .. } => Some(*concept),
            Action::HideTerm { term, .. } => Some(*term),
            Action::AdoptPackage { .. }
            | Action::ImportTranslations { .. }
            | Action::SetLanguage { .. }
            | Action::SetContext { .. }
            | Action::KeepReference { .. }
            | Action::Knowledge { .. } => None,
            Action::InviteGroup { thread, .. } => Some(*thread),
        }
    }

    /// The action as the Program reads it: `{"<name>": {...}}`, Records as Content's ids (the
    /// Program maps them to uids).
    pub fn json(&self) -> String {
        let v = match self {
            Action::Assert {
                record,
                concept,
                pinned,
                target,
                address,
                amount,
                unit,
            } => {
                json!({ "assert": { "record": record, "concept": &**concept, "pinned": opt(pinned), "target": opt(target), "address": opt(address), "amount": opt(amount), "unit": opt(unit) } })
            }
            Action::Retract { record, assertion } => {
                json!({ "retract": { "record": record, "assertion": assertion } })
            }
            Action::Number {
                record,
                concept,
                position,
            } => {
                json!({ "number": { "record": record, "concept": &**concept, "position": position } })
            }
            Action::CreateThread { record, title } => {
                json!({ "create_thread": { "record": record, "title": &**title } })
            }
            Action::CreateMessage { thread, body } => {
                json!({ "create_message": { "thread": thread, "body": &**body } })
            }
            Action::Stop { thread } => json!({ "stop": { "thread": thread } }),
            Action::CreateLingua { name, organ } => {
                json!({ "create_lingua": { "name": &**name, "organ": organ } })
            }
            Action::CreateConcept { lingua, name } => {
                json!({ "create_concept": { "lingua": lingua, "name": &**name } })
            }
            Action::SetIdentity { record, concept } => {
                json!({ "set_identity": { "record": record, "concept": concept } })
            }
            Action::AddTerm {
                concept,
                name,
                language,
                preferred,
                personal,
            } => {
                json!({ "add_term": { "concept": concept, "name": &**name, "language": &**language, "preferred": preferred, "personal": personal } })
            }
            Action::ReviseDefinition {
                concept,
                definition,
            } => {
                json!({ "revise_definition": { "concept": concept, "definition": &**definition } })
            }
            Action::PostMessage {
                thread,
                body,
                mentions,
                parts,
                literal,
            } => {
                json!({ "post_message": { "thread": thread, "body": &**body, "mentions": mentions.iter().map(|(a, b, r)| json!([a, b, r])).collect::<Vec<_>>(), "parts": parts, "literal": literal } })
            }
            Action::Publish { lingua } => json!({ "publish": { "lingua": lingua } }),
            Action::Withdraw { publication } => {
                json!({ "withdraw": { "publication": publication } })
            }
            Action::Adopt { publication, organ } => {
                json!({ "adopt": { "publication": publication, "organ": organ } })
            }
            Action::AdoptPackage { package, organ } => {
                json!({ "adopt_package": { "package": &**package, "organ": organ } })
            }
            Action::ImportTranslations { package } => {
                json!({ "import_translations": { "package": &**package } })
            }
            Action::SetLanguage { language } => {
                json!({ "set_language": { "language": &**language } })
            }
            Action::SetContext { context } => json!({ "set_context": { "context": &**context } }),
            Action::PreferTerm { concept, term } => {
                json!({ "prefer_term": { "concept": concept, "term": term } })
            }
            Action::UseWording { concept, wording } => {
                json!({ "use_wording": { "concept": concept, "wording": &**wording } })
            }
            Action::HideTerm { term, hidden } => {
                json!({ "hide_term": { "term": term, "hidden": hidden } })
            }
            Action::RestoreOriginal { concept } => {
                json!({ "restore_original": { "concept": concept } })
            }
            Action::ResetWording { concept } => json!({ "reset_wording": { "concept": concept } }),
            Action::BindFeature {
                feature,
                concept,
                enabled,
                write,
            } => {
                json!({ "bind_feature": { "feature": &**feature, "concept": concept, "enabled": enabled, "write": write } })
            }
            Action::CreateMeaning {
                lingua,
                name,
                language,
                definition,
            } => {
                json!({ "create_meaning": { "lingua": lingua, "name": &**name, "language": &**language, "definition": &**definition } })
            }
            Action::KeepReference {
                source,
                item,
                organ,
            } => {
                json!({ "keep_reference": { "source": &**source, "item": &**item, "organ": organ } })
            }
            Action::Knowledge { change } => json!({ "knowledge": { "change": &**change } }),
            Action::InviteGroup {
                thread,
                name,
                organs,
            } => json!({ "invite_group": { "thread": thread, "name": &**name, "organs": organs } }),
        };
        v.to_string()
    }

    /// The typed action of a `Request::Action`'s JSON, as [`Action::json`] writes it: the
    /// Program's adapter parses with this before mapping to the engine's actions.
    pub fn parse(s: &str) -> Option<Action> {
        let v: Value = serde_json::from_str(s).ok()?;
        let top = v.as_object()?;
        if top.len() != 1 {
            return None;
        }
        let (tag, a) = top.iter().next()?;
        let text = |k: &str| a.get(k).and_then(Value::as_str).map(Arc::from);
        let opt = |k: &str| match a.get(k) {
            Some(Value::Null) => Some(None),
            Some(Value::String(s)) => Some(Some(Arc::from(s.as_str()))),
            _ => None,
        };
        let id = |k: &str| a.get(k).and_then(Value::as_u64);
        let flag = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(false);
        Some(match tag.as_str() {
            "assert" => Action::Assert {
                record: id("record")?,
                concept: text("concept")?,
                pinned: opt("pinned")?,
                target: opt("target")?,
                address: opt("address")?,
                amount: opt("amount")?,
                unit: opt("unit")?,
            },
            "retract" => Action::Retract {
                record: id("record")?,
                assertion: id("assertion")?,
            },
            "number" => Action::Number {
                record: id("record")?,
                concept: text("concept")?,
                position: u32::try_from(id("position")?).ok()?,
            },
            "create_thread" => Action::CreateThread {
                record: id("record")?,
                title: text("title")?,
            },
            "create_message" => Action::CreateMessage {
                thread: id("thread")?,
                body: text("body")?,
            },
            "stop" => Action::Stop {
                thread: id("thread")?,
            },
            "create_lingua" => Action::CreateLingua {
                name: text("name")?,
                organ: id("organ"),
            },
            "create_concept" => Action::CreateConcept {
                lingua: id("lingua")?,
                name: text("name")?,
            },
            "set_identity" => Action::SetIdentity {
                record: id("record")?,
                concept: id("concept")?,
            },
            "add_term" => Action::AddTerm {
                concept: id("concept")?,
                name: text("name")?,
                language: text("language")?,
                preferred: flag("preferred"),
                personal: flag("personal"),
            },
            "revise_definition" => Action::ReviseDefinition {
                concept: id("concept")?,
                definition: text("definition")?,
            },
            "post_message" => {
                let mentions = a
                    .get("mentions")?
                    .as_array()?
                    .iter()
                    .map(|m| {
                        let m = m.as_array()?;
                        Some((
                            u32::try_from(m.first()?.as_u64()?).ok()?,
                            u32::try_from(m.get(1)?.as_u64()?).ok()?,
                            m.get(2)?.as_u64()?,
                        ))
                    })
                    .collect::<Option<Vec<_>>>()?;
                Action::PostMessage {
                    thread: id("thread")?,
                    body: text("body")?,
                    mentions,
                    parts: a.get("parts")?.as_array()?.clone(),
                    literal: flag("literal"),
                }
            }
            "publish" => Action::Publish {
                lingua: id("lingua")?,
            },
            "withdraw" => Action::Withdraw {
                publication: id("publication")?,
            },
            "adopt" => Action::Adopt {
                publication: id("publication")?,
                organ: id("organ"),
            },
            "adopt_package" => Action::AdoptPackage {
                package: text("package")?,
                organ: id("organ"),
            },
            "import_translations" => Action::ImportTranslations {
                package: text("package")?,
            },
            "set_language" => Action::SetLanguage {
                language: text("language")?,
            },
            "set_context" => Action::SetContext {
                context: text("context")?,
            },
            "prefer_term" => Action::PreferTerm {
                concept: id("concept")?,
                term: id("term")?,
            },
            "use_wording" => Action::UseWording {
                concept: id("concept")?,
                wording: text("wording")?,
            },
            "hide_term" => Action::HideTerm {
                term: id("term")?,
                hidden: flag("hidden"),
            },
            "restore_original" => Action::RestoreOriginal {
                concept: id("concept")?,
            },
            "reset_wording" => Action::ResetWording {
                concept: id("concept")?,
            },
            "bind_feature" => Action::BindFeature {
                feature: text("feature")?,
                concept: id("concept")?,
                enabled: flag("enabled"),
                write: flag("write"),
            },
            "create_meaning" => Action::CreateMeaning {
                lingua: id("lingua")?,
                name: text("name")?,
                language: text("language")?,
                definition: text("definition")?,
            },
            "keep_reference" => Action::KeepReference {
                source: text("source")?,
                item: text("item")?,
                organ: a.get("organ").and_then(Value::as_u64),
            },
            "knowledge" => Action::Knowledge {
                change: text("change")?,
            },
            "invite_group" => Action::InviteGroup {
                thread: id("thread")?,
                name: text("name")?,
                organs: a
                    .get("organs")?
                    .as_array()?
                    .iter()
                    .map(Value::as_u64)
                    .collect::<Option<Vec<_>>>()?,
            },
            _ => return None,
        })
    }
}

/// What the boards sent.
#[derive(Default)]
pub struct Outbox {
    sent: RefCell<Vec<(MutationId, Action)>>,
}

impl Outbox {
    pub fn new() -> Outbox {
        Outbox::default()
    }

    /// Sends an action as `Request::Action`; returns its id (its receipt's).
    pub fn send(&self, w: &mut World, a: Action) -> MutationId {
        let id = w.action(a.record(), &a.json());
        self.sent.borrow_mut().push((id, a));
        id
    }

    /// The actions sent since the last call, in order.
    pub fn take(&self) -> Vec<(MutationId, Action)> {
        std::mem::take(&mut *self.sent.borrow_mut())
    }

    /// The actions sent and not yet taken.
    pub fn pending(&self) -> Vec<(MutationId, Action)> {
        self.sent.borrow().clone()
    }

    /// The answer to action `id`, if any, tracked: a computation reading it re-runs when the
    /// answer arrives.
    pub fn outcome(&self, w: &mut World, id: MutationId) -> Option<Outcome> {
        match w.receipt(id)? {
            ReceiptState::Accepted { created, .. } => Some(Outcome::Accepted(created)),
            ReceiptState::Refused(m) => Some(Outcome::Refused(m)),
            ReceiptState::Pending | ReceiptState::Journaled => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_are_small_json_objects() {
        let a = Action::Assert {
            record: 7,
            concept: "cost".into(),
            pinned: None,
            target: None,
            address: None,
            amount: Some("12.5".into()),
            unit: Some("kg".into()),
        };
        assert_eq!(
            a.json(),
            r#"{"assert":{"record":7,"concept":"cost","pinned":null,"target":null,"address":null,"amount":"12.5","unit":"kg"}}"#
        );
        assert_eq!(
            Action::CreateMessage {
                thread: 3,
                body: "a \"b\"\n".into()
            }
            .json(),
            r#"{"create_message":{"thread":3,"body":"a \"b\"\n"}}"#
        );
        assert_eq!(Action::Stop { thread: 3 }.record(), Some(3));
    }

    #[test]
    fn every_action_round_trips_through_its_json() {
        let all = [
            Action::Assert {
                record: 7,
                concept: "saved \"geo\" place".into(),
                pinned: Some("c_2".into()),
                target: Some("project".into()),
                address: None,
                amount: Some("-2.5".into()),
                unit: None,
            },
            Action::Retract {
                record: 7,
                assertion: 101,
            },
            Action::Number {
                record: 4,
                concept: "c_10".into(),
                position: 3,
            },
            Action::CreateThread {
                record: 7,
                title: "Thread 2".into(),
            },
            Action::CreateMessage {
                thread: 201,
                body: "Hello\nthere ☕".into(),
            },
            Action::Stop { thread: 201 },
            Action::CreateLingua {
                name: "Kitchen".into(),
                organ: None,
            },
            Action::CreateLingua {
                name: "Garden".into(),
                organ: Some(8),
            },
            Action::CreateConcept {
                lingua: 3,
                name: "meal".into(),
            },
            Action::SetIdentity {
                record: 9,
                concept: 5,
            },
            Action::AddTerm {
                concept: 5,
                name: "onde".into(),
                language: "pt-br".into(),
                preferred: true,
                personal: false,
            },
            Action::ReviseDefinition {
                concept: 5,
                definition: "A place.".into(),
            },
            Action::PostMessage {
                thread: 201,
                body: "Hi @ana".into(),
                mentions: vec![(3, 7, 9)],
                parts: vec![json!({ "kind": "text", "text": "x" })],
                literal: false,
            },
            Action::Publish { lingua: 3 },
            Action::Withdraw { publication: 30 },
            Action::Adopt {
                publication: 30,
                organ: Some(8),
            },
            Action::AdoptPackage {
                package: "{\"format\":1}".into(),
                organ: None,
            },
            Action::ImportTranslations {
                package: "{}".into(),
            },
            Action::SetLanguage {
                language: "pt-br".into(),
            },
            Action::SetContext {
                context: "Kitchen".into(),
            },
            Action::PreferTerm {
                concept: 5,
                term: 50,
            },
            Action::UseWording {
                concept: 5,
                wording: "lugar".into(),
            },
            Action::HideTerm {
                term: 50,
                hidden: true,
            },
            Action::RestoreOriginal { concept: 5 },
            Action::ResetWording { concept: 5 },
            Action::BindFeature {
                feature: "thread".into(),
                concept: 5,
                enabled: true,
                write: true,
            },
            Action::CreateMeaning {
                lingua: 3,
                name: "bank".into(),
                language: "en".into(),
                definition: "A river's edge.".into(),
            },
            Action::KeepReference {
                source: "wikidata-en".into(),
                item: "Q42".into(),
                organ: Some(60),
            },
            Action::KeepReference {
                source: "wikidata-en".into(),
                item: "Q42".into(),
                organ: None,
            },
            Action::Knowledge {
                change: r#"{"clear_cache":{}}"#.into(),
            },
            Action::InviteGroup {
                thread: 201,
                name: "Group conversation".into(),
                organs: vec![5, 6],
            },
        ];
        for a in all {
            assert_eq!(Action::parse(&a.json()), Some(a.clone()), "{}", a.json());
        }
        assert_eq!(Action::parse(r#"{"unknown":{}}"#), None);
        assert_eq!(Action::parse("not json"), None);
    }
}
