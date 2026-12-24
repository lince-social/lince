//! Knowledge sources (O66–O71, round 3): a search of local Records by head, the sources listed and
//! chosen (at most 8; the example collection at start), a search of the chosen sources with each
//! source's completeness, an item read, and "Keep a reference Record". Each is a query whose rows
//! arrive as row changes (O69 changed: no polling); keeping is an action.
//!
//! Archives, imports, storage, previews and saving (O66, O68, O71, B-64): the package field with
//! "Add offline source", the dump imports and "Import portable knowledge"; an offline source's
//! removal and replacement; the temporary storage with its cached items and "Clear my temporary
//! content"; "Preview saving content", "Save reviewed content", "Read saved content offline",
//! "Export knowledge with dependencies", "Review latest source changes" and accepting them.
//! Changes are one action ([`KnowledgeChange`]); what answers with data is one inspection
//! ([`KnowledgeRead`]), its rows shown under the saved-knowledge form.
//!
//! The tab's form is the old editor's, in its order, with the old choosers (the local Concept of
//! a meaning mapping, the Organ that keeps references and saved knowledge, the saved Record).
//!
//! "Open local knowledge file", as the old (`ontology.rs` at `51684cbe`, `KnowledgeLoadFile`): a
//! file chosen in the interface's picker (a grant; no path is named here) is read whole, the
//! package field shows "Loaded <name> (N bytes)" and the file's text is what the package buttons
//! send while the field still shows that line.

use super::more::{ask, rows};
use super::{O, say};
use crate::kit;
use crate::outbox::Action;
use crate::queries::{BoardQuery, Inspect};
use lince_content::bus::{RecordId, SubId, Value};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{FileMode, FileScope};
use lince_content::world::{ShellEvent, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Sources a search may use at once (O69).
pub const MAX_SOURCES: usize = 8;
/// Bytes of search text (O69).
pub const MAX_TEXT: usize = 256;
/// The source chosen at start (O68).
pub const EXAMPLE: &str = "Example knowledge collection";
/// The temporary storage holds at most this many bytes (O68).
pub const STORAGE_LIMIT: u64 = 33_554_432;
/// An archive, a dump or a portable package is at most this long (O71: 4 MiB).
pub const PACKAGE_MAX: usize = 4 * 1024 * 1024;
/// The parts of a source's update that can be accepted (O71): the toggle's label and the
/// backend's name.
pub const UPDATE_FIELDS: [(&str, &str); 5] = [
    ("Title", "title"),
    ("Content", "content"),
    ("Claims", "claims"),
    ("Attribution", "attribution"),
    ("Assets", "assets"),
];
/// The fields the sources' rows carry: a source's, the storage's and a cached item's.
const SOURCE_FIELDS: [&str; 7] = [
    "name",
    "kind",
    "preferred",
    "source",
    "amount",
    "concept_id",
    "revision",
];
/// The fields a knowledge answer's rows carry.
const ANSWER_FIELDS: [&str; 11] = [
    "kind",
    "name",
    "source",
    "revision",
    "visibility",
    "body",
    "message",
    "head",
    "amount",
    "concept_count",
    "permanent",
];
pub const PACKAGE_FIELD: &str = "Archive, dump selection, or portable knowledge package";
pub const NO_PACKAGE: &str = "Paste an archive, a dump or a portable knowledge package first";
pub const PACKAGE_TOO_LONG: &str = "Archives, dumps and packages hold at most 4 MiB";
pub const NO_SAVED: &str = "Name a saved knowledge or reference Record by its identity";
pub const OPEN_FILE: &str = "Open local knowledge file";
pub const FILE_READY: &str = "Knowledge file ready to inspect or import";
/// The old reading's refusal of a file that is not text (`read_to_string`).
pub const NOT_TEXT: &str = "stream did not contain valid UTF-8";

/// The file "Open local knowledge file" loaded (the old `knowledge_file`): the line shown in the
/// package field and the file's text.
type Loaded = Rc<RefCell<Option<(Arc<str>, Arc<str>)>>>;

/// A change of the knowledge sources or of saved knowledge (O66, O71): the text of
/// `outbox::Action::Knowledge`, typed at both ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KnowledgeChange {
    /// "Add offline source": an archive installed as a new offline source.
    InstallArchive { package: Arc<str> },
    /// The archive of offline source `source` (its id) replaced.
    ReplaceArchive { source: Arc<str>, package: Arc<str> },
    /// "Remove offline source (saved Records stay available)".
    RemoveSource { source: Arc<str> },
    /// A dump imported: `format` is "wikidata_json" or "wikipedia_xml", `language` its tag.
    ImportDump {
        format: Arc<str>,
        text: Arc<str>,
        language: Arc<str>,
    },
    /// "Import portable knowledge", into the Organ chosen for kept references and saved
    /// knowledge (its Record), else this Cell's.
    Import {
        package: Arc<str>,
        organ: Option<RecordId>,
    },
    /// "Map as a predicate" / "Map as a unit": the source item's `external` meaning identifier
    /// mapped to local Concept `concept` (`kind` "predicate" or "unit").
    MapMeaning {
        source: Arc<str>,
        external: Arc<str>,
        kind: Arc<str>,
        concept: RecordId,
    },
    /// "Clear my temporary content".
    ClearCache,
    /// "Save reviewed content": the preview's id, from [`KnowledgeRead::PreviewSave`].
    Save { preview: Arc<str> },
    /// "Accept selected source changes", or with `fork` "Create a separate local copy": the
    /// review's id from [`KnowledgeRead::Review`] and the parts chosen ([`UPDATE_FIELDS`]).
    ApplyUpdate {
        review: Arc<str>,
        fields: Vec<Arc<str>>,
        fork: bool,
    },
}

impl KnowledgeChange {
    /// The text an action carries.
    pub fn json(&self) -> String {
        use serde_json::json;
        let v = match self {
            KnowledgeChange::InstallArchive { package } => {
                json!({ "install_archive": { "package": &**package } })
            }
            KnowledgeChange::ReplaceArchive { source, package } => {
                json!({ "replace_archive": { "source": &**source, "package": &**package } })
            }
            KnowledgeChange::RemoveSource { source } => {
                json!({ "remove_source": { "source": &**source } })
            }
            KnowledgeChange::ImportDump {
                format,
                text,
                language,
            } => {
                json!({ "import_dump": { "format": &**format, "text": &**text, "language": &**language } })
            }
            KnowledgeChange::Import { package, organ } => {
                json!({ "import": { "package": &**package, "organ": organ } })
            }
            KnowledgeChange::MapMeaning {
                source,
                external,
                kind,
                concept,
            } => {
                json!({ "map_meaning": { "source": &**source, "external": &**external, "kind": &**kind, "concept": concept } })
            }
            KnowledgeChange::ClearCache => json!({ "clear_cache": {} }),
            KnowledgeChange::Save { preview } => json!({ "save": { "preview": &**preview } }),
            KnowledgeChange::ApplyUpdate {
                review,
                fields,
                fork,
            } => {
                json!({ "apply_update": { "review": &**review, "fields": fields.iter().map(|f| &**f).collect::<Vec<&str>>(), "fork": fork } })
            }
        };
        v.to_string()
    }

    /// The change a text names, if it is one.
    pub fn parse(text: &str) -> Option<KnowledgeChange> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let (verb, a) = v.as_object()?.iter().next()?;
        let t = |k: &str| a.get(k).and_then(|x| x.as_str()).map(Arc::<str>::from);
        Some(match verb.as_str() {
            "install_archive" => KnowledgeChange::InstallArchive {
                package: t("package")?,
            },
            "replace_archive" => KnowledgeChange::ReplaceArchive {
                source: t("source")?,
                package: t("package")?,
            },
            "remove_source" => KnowledgeChange::RemoveSource {
                source: t("source")?,
            },
            "import_dump" => KnowledgeChange::ImportDump {
                format: t("format")?,
                text: t("text")?,
                language: t("language")?,
            },
            "import" => KnowledgeChange::Import {
                package: t("package")?,
                organ: a.get("organ").and_then(|o| o.as_u64()),
            },
            "map_meaning" => KnowledgeChange::MapMeaning {
                source: t("source")?,
                external: t("external")?,
                kind: t("kind")?,
                concept: a.get("concept")?.as_u64()?,
            },
            "clear_cache" => KnowledgeChange::ClearCache,
            "save" => KnowledgeChange::Save {
                preview: t("preview")?,
            },
            "apply_update" => KnowledgeChange::ApplyUpdate {
                review: t("review")?,
                fields: a
                    .get("fields")?
                    .as_array()?
                    .iter()
                    .filter_map(|f| f.as_str().map(Arc::<str>::from))
                    .collect(),
                fork: a.get("fork").and_then(|f| f.as_bool()).unwrap_or(false),
            },
            _ => return None,
        })
    }
}

/// A question about temporary or saved knowledge, answered with rows (O68, O71): the text of
/// `queries::Inspect::Knowledge`, typed at both ends. A Record is named by its id (the adapter
/// names it by its uid, [`KnowledgeRead::record`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KnowledgeRead {
    /// An item of the temporary storage, read offline: an `item` row and its `claim` rows, as a
    /// source's item read.
    Cached { source: Arc<str>, item: Arc<str> },
    /// What saving an item would hold: a `preview` row (`body` the preview's id, `amount` its
    /// bytes, `concept_count` the required pieces still missing, `permanent` true when it can be
    /// saved). `optional` are related item ids to save with it; `organ` the Organ chosen to keep
    /// it (its Record), else this Cell's.
    PreviewSave {
        source: Arc<str>,
        item: Arc<str>,
        optional: Vec<Arc<str>>,
        organ: Option<RecordId>,
    },
    /// A Record's saved content, read offline: an `item` row and its `claim` rows.
    Saved { record: RecordId },
    /// A Record's knowledge with what it depends on, as a portable package: a `package` row
    /// (`body`).
    Export { record: RecordId },
    /// The latest changes of a saved item's source: a `review` row (`body` the review's id,
    /// `head` the saved and the incoming revision, `message` what changed at the source and
    /// locally).
    Review { record: RecordId },
}

impl KnowledgeRead {
    /// The text an inspection carries.
    pub fn json(&self) -> String {
        use serde_json::json;
        let v = match self {
            KnowledgeRead::Cached { source, item } => {
                json!({ "cached": { "source": &**source, "item": &**item } })
            }
            KnowledgeRead::PreviewSave {
                source,
                item,
                optional,
                organ,
            } => {
                json!({ "preview_save": { "source": &**source, "item": &**item, "optional": optional.iter().map(|o| &**o).collect::<Vec<&str>>(), "organ": organ } })
            }
            KnowledgeRead::Saved { record } => json!({ "saved": { "record": record } }),
            KnowledgeRead::Export { record } => json!({ "export": { "record": record } }),
            KnowledgeRead::Review { record } => json!({ "review": { "record": record } }),
        };
        v.to_string()
    }

    /// The question a text names, if it is one.
    pub fn parse(text: &str) -> Option<KnowledgeRead> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let (verb, a) = v.as_object()?.iter().next()?;
        let t = |k: &str| a.get(k).and_then(|x| x.as_str()).map(Arc::<str>::from);
        Some(match verb.as_str() {
            "cached" => KnowledgeRead::Cached {
                source: t("source")?,
                item: t("item")?,
            },
            "preview_save" => KnowledgeRead::PreviewSave {
                source: t("source")?,
                item: t("item")?,
                optional: a
                    .get("optional")?
                    .as_array()?
                    .iter()
                    .filter_map(|o| o.as_str().map(Arc::<str>::from))
                    .collect(),
                organ: a.get("organ").and_then(|o| o.as_u64()),
            },
            "saved" => KnowledgeRead::Saved {
                record: a.get("record")?.as_u64()?,
            },
            "export" => KnowledgeRead::Export {
                record: a.get("record")?.as_u64()?,
            },
            "review" => KnowledgeRead::Review {
                record: a.get("record")?.as_u64()?,
            },
            _ => return None,
        })
    }

    /// The Record the question names, which the adapter names by its uid: the saved knowledge or
    /// reference Record, or the Organ a preview is made for.
    pub fn record(&self) -> Option<RecordId> {
        match self {
            KnowledgeRead::Saved { record }
            | KnowledgeRead::Export { record }
            | KnowledgeRead::Review { record } => Some(*record),
            KnowledgeRead::PreviewSave { organ, .. } => *organ,
            KnowledgeRead::Cached { .. } => None,
        }
    }
}

/// Sends a knowledge change; a refusal replaces the status when it comes (O73, O74).
fn change(w: &mut World, o: &Rc<O>, c: KnowledgeChange) {
    o.outbox.send(
        w,
        Action::Knowledge {
            change: c.json().into(),
        },
    );
    say(w, o, "Saved");
}

/// Asks for the sources again: they answer once per question (O68).
fn list_sources(w: &mut World, sources: SubId) {
    ask(
        w,
        sources,
        Some(BoardQuery::KnowledgeSources),
        &SOURCE_FIELDS,
    );
}

/// Asks a knowledge question on `answer`; its rows show under the saved-knowledge form.
fn question(w: &mut World, answer: SubId, read: KnowledgeRead) {
    ask(
        w,
        answer,
        Some(BoardQuery::Inspect(Inspect::Knowledge {
            read: read.json().into(),
        })),
        &ANSWER_FIELDS,
    );
}

/// The package field's text, when it holds one of an allowed length; else the status says why not.
/// While it shows the line of a loaded file, the file's text (the old `knowledge_package`).
fn package_text(w: &mut World, o: &Rc<O>, package: NodeIdx, loaded: &Loaded) -> Option<Arc<str>> {
    let mut text: Arc<str> = w
        .field_text(package)
        .map(Arc::from)
        .unwrap_or_else(|| Arc::from(""));
    if let Some((_, raw)) = loaded.borrow().as_ref().filter(|(label, _)| *label == text) {
        text = raw.clone();
    }
    if text.trim().is_empty() {
        say(w, o, NO_PACKAGE);
        return None;
    }
    if text.len() > PACKAGE_MAX {
        say(w, o, PACKAGE_TOO_LONG);
        return None;
    }
    Some(text)
}

/// "Open local knowledge file" (the old `KnowledgeLoadFile`): one file chosen in the interface's
/// picker at a time, read whole (at most the package's 4 MiB); the package field then shows
/// "Loaded <name> (N bytes)" and the status "Knowledge file ready to inspect or import". A closed
/// picker changes nothing; a refusal or a file that does not read is said in the status.
fn open_file(w: &mut World, body: NodeIdx, o: &Rc<O>, package: NodeIdx, loaded: &Loaded) {
    let busy = Rc::new(Cell::new(false));
    let reading: Signal<Option<(u64, Arc<str>)>> = w.signal(None);
    let (item, b2) = (o.item, busy.clone());
    crate::ontology::panel_button(w, body, OPEN_FILE, move |w| {
        if !b2.replace(true) {
            w.pick_file(item, FileMode::Read, FileScope::File, false);
        }
    });
    let (o2, b2) = (o.clone(), busy.clone());
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
        ShellEvent::FileGranted { item, grants } if *item == o2.item && b2.get() => {
            match grants.first() {
                Some(g) => {
                    let id = w.fetch(&g.source, PACKAGE_MAX as u64);
                    w.set(reading, Some((id, Arc::from(&*g.name))));
                }
                None => b2.set(false),
            }
        }
        ShellEvent::FileRefused { item, reason }
            if *item == o2.item
                && b2.replace(false)
                && &**reason != lince_content::files::CANCELLED =>
        {
            say(w, &o2, reason);
        }
        _ => {}
    }));
    let (o2, loaded) = (o.clone(), loaded.clone());
    w.effect(move |w| {
        let Some((id, name)) = w.get(reading) else {
            return;
        };
        let Some(result) = w.fetched(id) else { return };
        w.untrack(|w| {
            w.cancel_fetch(id);
            w.set(reading, None);
            busy.set(false);
            match result.map(|bytes| String::from_utf8(bytes.to_vec())) {
                Ok(Ok(text)) => {
                    let label: Arc<str> =
                        Arc::from(format!("Loaded {name} ({} bytes)", text.len()));
                    w.set_field_text(package, &label);
                    *loaded.borrow_mut() = Some((label, Arc::from(text)));
                    say(w, &o2, FILE_READY);
                }
                Ok(Err(_)) => say(w, &o2, NOT_TEXT),
                Err(reason) => say(w, &o2, &reason),
            }
        });
    });
    w.on_cleanup(move |w| {
        if let Some((id, _)) = w.peek(reading).flatten() {
            w.cancel_fetch(id);
        }
    });
}

/// The value of `field` in the first row of kind `kind` that `sub` holds, if it is not blank.
fn held(w: &mut World, sub: SubId, kind: &str, field: &str) -> Option<Arc<str>> {
    w.untrack(|w| {
        for r in rows(w, sub) {
            if &*t(w, r, "kind") == kind {
                let value = t(w, r, field);
                return (!value.is_empty()).then_some(value);
            }
        }
        None
    })
}

fn t(w: &mut World, r: RecordId, name: &str) -> Arc<str> {
    w.schema
        .id(name)
        .map(|f| w.cell(r, f).display())
        .unwrap_or_default()
}

fn flag(w: &mut World, r: RecordId, name: &str) -> bool {
    w.schema
        .id(name)
        .is_some_and(|f| w.cell(r, f) == Value::Bool(true))
}

/// A row of the old Sand panel's buttons, each sending `f` with its own argument.
fn buttons<A: Copy + 'static>(
    w: &mut World,
    body: NodeIdx,
    all: &[(&str, A)],
    f: impl Fn(&mut World, A) + Clone + 'static,
) {
    let row = crate::ontology::panel_row(w, body);
    for (label, a) in all {
        let (f, a) = (f.clone(), *a);
        crate::ontology::panel_button(w, row, label, move |w| f(w, a));
    }
}

/// The Knowledge sources tab, as the old editor (`ontology/ui.rs` at `51684cbe`, its tab 5): the
/// form's rows in the old order — the search and its controls; the package (the old one-line
/// editor), "Add offline source", the dump language and the imports; the related ids; the meaning
/// mapping (a local Concept, the external identifier, "Map as a predicate" / "Map as a unit"); the
/// Organ and the Record (the old dropdowns, shared with the other tabs' choosers as the old slots
/// were); what is done with saved knowledge; the parts of a source's update to accept — then what
/// the questions answer, as the old list under the editor.
pub(super) fn knowledge(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    let (local, sources, search, item, answer) = (
        w.own_sub(),
        w.own_sub(),
        w.own_sub(),
        w.own_sub(),
        w.own_sub(),
    );
    w.on_cleanup(move |w| {
        for s in [local, sources, search, item, answer] {
            crate::threads::unsubscribe(w, s);
        }
    });
    let chosen: Signal<Vec<Arc<str>>> = w.signal(vec![Arc::from(EXAMPLE)]);
    let reading: Signal<Option<(Arc<str>, Arc<str>)>> = w.signal(None);
    let loaded: Loaded = Rc::default();
    let field = crate::ontology::field(
        w,
        body,
        "Search local Records and selected knowledge sources",
        1024,
    );
    w.effect(move |w| {
        let text = w
            .field_value(field)
            .map(|(t, _)| t.trim().to_string())
            .unwrap_or_default();
        if w.untrack(|w| w.fields.get(&field).is_some_and(|f| f.field.is_composing())) {
            return;
        }
        w.untrack(|w| {
            ask(
                w,
                local,
                (!text.is_empty()).then(|| BoardQuery::HeadSearch {
                    text: text.as_str().into(),
                }),
                &["head"],
            )
        });
    });
    #[derive(Clone, Copy)]
    enum Find {
        List,
        Search,
        Cancel,
        Clear,
    }
    let (o2, l2) = (o.clone(), loaded.clone());
    buttons(
        w,
        body,
        &[
            ("List sources", Find::List),
            ("Search selected sources", Find::Search),
            ("Cancel loading", Find::Cancel),
            ("Clear my temporary content", Find::Clear),
        ],
        move |w, f| match f {
            Find::List => list_sources(w, sources),
            Find::Search => {
                let text = kit::field_text(w, field);
                let picked = w.peek(chosen).unwrap_or_default();
                if picked.is_empty()
                    || picked.len() > MAX_SOURCES
                    || text.is_empty()
                    || text.len() > MAX_TEXT
                {
                    return say(
                        w,
                        &o2,
                        "Searching needs 1–8 sources and text of at most 256 bytes",
                    );
                }
                ask(
                    w,
                    search,
                    Some(BoardQuery::KnowledgeSearch {
                        text: text.as_str().into(),
                        sources: picked,
                    }),
                    &["kind", "name", "source", "permanent", "concept_id"],
                );
                say(w, &o2, "Loading knowledge…");
            }
            Find::Cancel => ask(w, search, None, &[]),
            Find::Clear => {
                change(w, &o2, KnowledgeChange::ClearCache);
                l2.borrow_mut().take();
                list_sources(w, sources);
            }
        },
    );
    let package = crate::ontology::field(w, body, PACKAGE_FIELD, PACKAGE_MAX);
    open_file(w, body, o, package, &loaded);
    let (o2, l2) = (o.clone(), loaded.clone());
    crate::ontology::panel_button(w, body, "Add offline source", move |w| {
        let Some(package) = package_text(w, &o2, package, &l2) else {
            return;
        };
        change(w, &o2, KnowledgeChange::InstallArchive { package });
        list_sources(w, sources);
    });
    let language = crate::ontology::field(w, body, "Dump language (en, pt, ar, …)", 16);
    w.set_field_text(language, "en");
    #[derive(Clone, Copy)]
    enum Import {
        Wikidata,
        Wikipedia,
        Replace,
        Portable,
    }
    let (o2, l2) = (o.clone(), loaded.clone());
    let organ = o.st.organ;
    buttons(
        w,
        body,
        &[
            ("Import Wikidata JSON selection", Import::Wikidata),
            ("Import Wikipedia XML selection", Import::Wikipedia),
            ("Replace selected offline archive", Import::Replace),
            ("Import portable knowledge", Import::Portable),
        ],
        move |w, i| {
            let c = match i {
                Import::Replace => {
                    let picked = w.peek(chosen).unwrap_or_default();
                    let offline = rows(w, sources).into_iter().find(|r| {
                        &*t(w, *r, "kind") == "offline" && picked.contains(&t(w, *r, "name"))
                    });
                    let Some(source) = offline.map(|r| t(w, r, "source")) else {
                        return say(w, &o2, "Select the offline source to replace");
                    };
                    let Some(package) = package_text(w, &o2, package, &l2) else {
                        return;
                    };
                    KnowledgeChange::ReplaceArchive { source, package }
                }
                Import::Portable => {
                    let Some(package) = package_text(w, &o2, package, &l2) else {
                        return;
                    };
                    KnowledgeChange::Import {
                        package,
                        organ: w.peek(organ).flatten(),
                    }
                }
                Import::Wikidata | Import::Wikipedia => {
                    let Some(text) = package_text(w, &o2, package, &l2) else {
                        return;
                    };
                    let tag = kit::field_text(w, language);
                    let format = if matches!(i, Import::Wikidata) {
                        "wikidata_json"
                    } else {
                        "wikipedia_xml"
                    };
                    KnowledgeChange::ImportDump {
                        format: format.into(),
                        text,
                        language: Arc::from(if tag.is_empty() { "en" } else { tag.as_str() }),
                    }
                }
            };
            change(w, &o2, c);
            list_sources(w, sources);
        },
    );
    let optional = crate::ontology::field(
        w,
        body,
        "Optional related item and asset IDs to save (comma separated)",
        1024,
    );
    super::chooser(
        w,
        body,
        o,
        "Local Concept for an explicit source meaning mapping",
        super::Source::Concepts,
        o.st.concept,
    );
    let external = crate::ontology::field(
        w,
        body,
        "External meaning identifier (from the source item)",
        256,
    );
    let o2 = o.clone();
    let concept = o.st.concept;
    buttons(
        w,
        body,
        &[
            ("Map as a predicate", "predicate"),
            ("Map as a unit", "unit"),
        ],
        move |w, kind| {
            let Some((source, _)) = w.peek(reading).flatten() else {
                return say(w, &o2, "Read the source item before mapping a meaning");
            };
            let Some(concept) = w.peek(concept).flatten() else {
                return say(w, &o2, "Choose a local Concept");
            };
            let external = kit::field_text(w, external);
            if external.trim().is_empty() {
                return say(w, &o2, "Enter the external meaning identifier");
            }
            change(
                w,
                &o2,
                KnowledgeChange::MapMeaning {
                    source,
                    external: external.trim().into(),
                    kind: kind.into(),
                    concept,
                },
            );
        },
    );
    super::chooser(
        w,
        body,
        o,
        "Organ for kept references and saved knowledge",
        super::Source::Organs,
        o.st.organ,
    );
    super::chooser(
        w,
        body,
        o,
        "Saved knowledge or reference Record",
        super::Source::Records,
        o.st.history,
    );
    #[derive(Clone, Copy)]
    enum Keep {
        Reference,
        Preview,
        Save,
        Saved,
        Export,
        Review,
    }
    let o2 = o.clone();
    let record = o.st.history;
    let all = [
        ("Keep a reference Record", Keep::Reference),
        ("Preview saving content", Keep::Preview),
        ("Save reviewed content", Keep::Save),
        ("Read saved content offline", Keep::Saved),
        ("Export knowledge with dependencies", Keep::Export),
        ("Review latest source changes", Keep::Review),
    ];
    buttons(w, body, &all, move |w, k| {
        let organ = w.peek(organ).flatten();
        match k {
            Keep::Reference | Keep::Preview => {
                let Some((source, item)) = w.peek(reading).flatten() else {
                    return say(w, &o2, "Read a source item first");
                };
                if matches!(k, Keep::Reference) {
                    o2.outbox.send(
                        w,
                        Action::KeepReference {
                            source,
                            item,
                            organ,
                        },
                    );
                    say(w, &o2, "Saved");
                } else {
                    let optional = kit::field_text(w, optional)
                        .split(',')
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .map(Arc::<str>::from)
                        .collect();
                    question(
                        w,
                        answer,
                        KnowledgeRead::PreviewSave {
                            source,
                            item,
                            optional,
                            organ,
                        },
                    );
                }
            }
            Keep::Save => match held(w, answer, "preview", "body") {
                Some(preview) => change(w, &o2, KnowledgeChange::Save { preview }),
                None => say(w, &o2, "Review a complete save preview first"),
            },
            Keep::Saved | Keep::Export | Keep::Review => {
                let Some(record) = w.peek(record).flatten() else {
                    return say(w, &o2, NO_SAVED);
                };
                let read = match k {
                    Keep::Saved => KnowledgeRead::Saved { record },
                    Keep::Export => KnowledgeRead::Export { record },
                    _ => KnowledgeRead::Review { record },
                };
                question(w, answer, read);
            }
        }
    });
    kit::label(
        w,
        body,
        kit::SMALL,
        kit::INK,
        "Choose changes to accept after reviewing the source",
    );
    let picked: Signal<Vec<&'static str>> = w.signal(Vec::new());
    let parts = crate::ontology::panel_row(w, body);
    w.effect(move |w| {
        let now = w.get(picked);
        for (label, name) in UPDATE_FIELDS {
            let on = now.contains(&name);
            let b = crate::ontology::panel_button(w, parts, label, move |w| {
                let mut p = w.peek(picked).unwrap_or_default();
                match p.iter().position(|x| *x == name) {
                    Some(i) => {
                        p.remove(i);
                    }
                    None => p.push(name),
                }
                w.set(picked, p);
            });
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(label.into()),
                    selected: Some(on),
                    ..Default::default()
                },
            );
        }
    });
    let o2 = o.clone();
    buttons(
        w,
        body,
        &[
            ("Accept selected source changes", false),
            ("Create a separate local copy", true),
        ],
        move |w, fork| {
            let Some(review) = held(w, answer, "review", "body") else {
                return say(w, &o2, "Review a source update first");
            };
            let fields = w
                .peek(picked)
                .unwrap_or_default()
                .into_iter()
                .map(Arc::<str>::from)
                .collect();
            change(
                w,
                &o2,
                KnowledgeChange::ApplyUpdate {
                    review,
                    fields,
                    fork,
                },
            );
        },
    );

    kit::label(w, body, kit::SMALL, kit::INK, "Local Records");
    let local_list = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.semantics(
        local_list,
        Semantics {
            role: Role::List,
            name: Some("Local Records".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        for r in rows(w, local).into_iter().take(30) {
            let l = format!("{} · {r}", t(w, r, "head"));
            kit::label(w, local_list, kit::STATUS, kit::INK, &l);
        }
    });
    let src_list = crate::ontology::panel_row(w, body);
    w.semantics(
        src_list,
        Semantics {
            role: Role::List,
            name: Some("Knowledge sources".into()),
            ..Default::default()
        },
    );
    let o2 = o.clone();
    w.effect(move |w| {
        let picked = w.get(chosen);
        for r in rows(w, sources) {
            let row_kind = t(w, r, "kind");
            if matches!(&*row_kind, "storage" | "cached") {
                continue;
            }
            let name = t(w, r, "name");
            let kind = if &*row_kind == "offline" {
                "offline source"
            } else {
                "online source"
            };
            let on = picked.contains(&name);
            let label = format!("{name} · {kind}{}", if on { " · selected" } else { "" });
            let (o3, n2) = (o2.clone(), name.clone());
            let b = crate::ontology::panel_button(w, src_list, &label, move |w| {
                let mut p = w.peek(chosen).unwrap_or_default();
                if let Some(i) = p.iter().position(|x| *x == n2) {
                    p.remove(i);
                } else if p.len() >= MAX_SOURCES {
                    return say(
                        w,
                        &o3,
                        "Searching needs 1–8 sources and text of at most 256 bytes",
                    );
                } else {
                    p.push(n2.clone());
                }
                w.set(chosen, p);
            });
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(label.as_str().into()),
                    selected: Some(on),
                    ..Default::default()
                },
            );
            if &*row_kind == "offline" {
                let (o4, removed) = (o2.clone(), t(w, r, "source"));
                crate::ontology::panel_button(
                    w,
                    src_list,
                    "Remove offline source (saved Records stay available)",
                    move |w| {
                        change(
                            w,
                            &o4,
                            KnowledgeChange::RemoveSource {
                                source: removed.clone(),
                            },
                        );
                        list_sources(w, sources);
                    },
                );
            }
        }
    });
    let storage = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.semantics(
        storage,
        Semantics {
            role: Role::List,
            name: Some("Temporary storage".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let mut shown = 0;
        for r in rows(w, sources) {
            match &*t(w, r, "kind") {
                "storage" => {
                    let line = format!(
                        "Temporary storage: {} of {STORAGE_LIMIT} bytes",
                        t(w, r, "amount")
                    );
                    kit::label(w, storage, kit::STATUS, kit::INK, &line);
                }
                "cached" if shown < 30 => {
                    shown += 1;
                    let (title, source, id, revision) = (
                        t(w, r, "name"),
                        t(w, r, "source"),
                        t(w, r, "concept_id"),
                        t(w, r, "revision"),
                    );
                    crate::ontology::panel_button(
                        w,
                        storage,
                        &format!("Read cached: {title} · {revision}"),
                        move |w| {
                            question(
                                w,
                                answer,
                                KnowledgeRead::Cached {
                                    source: source.clone(),
                                    item: id.clone(),
                                },
                            )
                        },
                    );
                }
                _ => {}
            }
        }
    });
    let results = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.semantics(
        results,
        Semantics {
            role: Role::List,
            name: Some("Knowledge results".into()),
            ..Default::default()
        },
    );
    let o2 = o.clone();
    w.effect(move |w| {
        let rs = rows(w, search);
        let closed = w.store.subs.get(&search).and_then(|s| s.closed.clone());
        let loaded = w.store.subs.get(&search).is_some_and(|s| s.rev > 0);
        w.untrack(|w| {
            let status = match (&closed, loaded) {
                (Some(_), _) => Some(Arc::from("Knowledge source unavailable")),
                (None, true) => Some(Arc::from("Knowledge loaded")),
                _ => None,
            };
            if let Some(s) = status
                && w.peek(o2.st.status).as_deref() == Some("Loading knowledge…")
            {
                w.set(o2.st.status, s);
            }
        });
        let mut shown = 0;
        for r in rs {
            match &*t(w, r, "kind") {
                "source" => {
                    let done = if flag(w, r, "permanent") {
                        "results complete"
                    } else {
                        "more results available"
                    };
                    let l = format!("{} · {done}", t(w, r, "name"));
                    kit::label(w, results, kit::STATUS, kit::INK, &l);
                }
                "result" if shown < 30 => {
                    shown += 1;
                    let (title, source, id) =
                        (t(w, r, "name"), t(w, r, "source"), t(w, r, "concept_id"));
                    crate::ontology::panel_button(w, results, &title, move |w| {
                        w.set(reading, Some((source.clone(), id.clone())));
                        ask(
                            w,
                            item,
                            Some(BoardQuery::Inspect(Inspect::KnowledgeItem {
                                source: source.clone(),
                                item: id.clone(),
                            })),
                            &[
                                "kind",
                                "name",
                                "source",
                                "revision",
                                "visibility",
                                "body",
                                "message",
                                "head",
                            ],
                        );
                    });
                }
                _ => {}
            }
        }
    });
    item_view(w, body, item, "Knowledge item", Some(reading));
    answers(w, body, answer, package);
}

/// The rows of a knowledge item read on `sub` (an `item` row and its `claim` rows), shown while
/// `reading` names one (when given).
#[expect(
    clippy::type_complexity,
    reason = "a signal of the shown values, spelled where it is read"
)]
fn item_view(
    w: &mut World,
    body: NodeIdx,
    sub: SubId,
    name: &str,
    reading: Option<Signal<Option<(Arc<str>, Arc<str>)>>>,
) {
    let view = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.semantics(
        view,
        Semantics {
            role: Role::Group,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        if reading.is_some_and(|r| w.get(r).is_none()) {
            return;
        }
        for r in rows(w, sub) {
            item_rows(w, view, r);
        }
    });
}

/// One row of a knowledge answer about an item: its title, source, content and license, or a claim.
fn item_rows(w: &mut World, view: NodeIdx, r: RecordId) {
    match &*t(w, r, "kind") {
        "item" => {
            let title = t(w, r, "name");
            let source = format!(
                "Source: {} · revision {} · {}",
                t(w, r, "source"),
                t(w, r, "revision"),
                t(w, r, "visibility")
            );
            let content: String = t(w, r, "body").chars().take(16_000).collect();
            let license = format!("License: {}", t(w, r, "message"));
            kit::label(w, view, kit::BODY, kit::INK, &title);
            kit::label(w, view, kit::STATUS, kit::INK, &source);
            kit::label(w, view, kit::STATUS, kit::INK, &content);
            kit::label(w, view, kit::STATUS, kit::INK, &license);
        }
        "claim" => {
            let claim = t(w, r, "head");
            kit::label(w, view, kit::STATUS, kit::INK, &claim);
        }
        _ => {}
    }
}

/// What the last saved-knowledge question answered on `answer`: an item, a save preview, a
/// portable package (put in the package field, to be copied from) or a source's update.
fn answers(w: &mut World, body: NodeIdx, answer: SubId, package: NodeIdx) {
    let view = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.semantics(
        view,
        Semantics {
            role: Role::Group,
            name: Some("Saved knowledge result".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        if let Some(reason) = w.store.subs.get(&answer).and_then(|s| s.closed.clone()) {
            kit::label(w, view, kit::STATUS, kit::DANGER, &reason);
        }
        for r in rows(w, answer) {
            match &*t(w, r, "kind") {
                "item" | "claim" => item_rows(w, view, r),
                "preview" => {
                    let ready = if flag(w, r, "permanent") {
                        "ready to save"
                    } else {
                        "read the missing content first"
                    };
                    let line = format!(
                        "Save preview: {} bytes · {} required missing pieces · {ready}",
                        t(w, r, "amount"),
                        t(w, r, "concept_count")
                    );
                    kit::label(w, view, kit::SMALL, kit::INK, &line);
                }
                "package" => {
                    let text = t(w, r, "body");
                    w.untrack(|w| w.set_field_text(package, &text));
                    kit::label(
                        w,
                        view,
                        kit::SMALL,
                        kit::INK,
                        "The portable package is in the package field",
                    );
                }
                "review" => {
                    let update = format!("Source update {}", t(w, r, "head"));
                    let changes = t(w, r, "message");
                    kit::label(w, view, kit::BODY, kit::INK, &update);
                    kit::label(w, view, kit::STATUS, kit::INK, &changes);
                }
                _ => {}
            }
        }
    });
}
