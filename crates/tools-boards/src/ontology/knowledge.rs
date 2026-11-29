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
//! Not built: "Open local knowledge file" (the package is pasted), meaning mapping.

use super::more::{ask, rows};
use super::{say, O};
use crate::kit;
use crate::outbox::Action;
use crate::queries::{BoardQuery, Inspect};
use lince_content::bus::{RecordId, SubId, Value};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::{FieldBinding, World};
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
pub const UPDATE_FIELDS: [(&str, &str); 5] = [("Title", "title"), ("Content", "content"), ("Claims", "claims"), ("Attribution", "attribution"), ("Assets", "assets")];
/// The fields the sources' rows carry: a source's, the storage's and a cached item's.
const SOURCE_FIELDS: [&str; 7] = ["name", "kind", "preferred", "source", "amount", "concept_id", "revision"];
/// The fields a knowledge answer's rows carry.
const ANSWER_FIELDS: [&str; 11] = ["kind", "name", "source", "revision", "visibility", "body", "message", "head", "amount", "concept_count", "permanent"];
pub const PACKAGE_FIELD: &str = "Archive, dump selection, or portable knowledge package";
pub const NO_PACKAGE: &str = "Paste an archive, a dump or a portable knowledge package first";
pub const PACKAGE_TOO_LONG: &str = "Archives, dumps and packages hold at most 4 MiB";
pub const NO_SAVED: &str = "Name a saved knowledge or reference Record by its identity";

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
    ImportDump { format: Arc<str>, text: Arc<str>, language: Arc<str> },
    /// "Import portable knowledge", into this Cell's Organ.
    Import { package: Arc<str> },
    /// "Clear my temporary content".
    ClearCache,
    /// "Save reviewed content": the preview's id, from [`KnowledgeRead::PreviewSave`].
    Save { preview: Arc<str> },
    /// "Accept selected source changes", or with `fork` "Create a separate local copy": the
    /// review's id from [`KnowledgeRead::Review`] and the parts chosen ([`UPDATE_FIELDS`]).
    ApplyUpdate { review: Arc<str>, fields: Vec<Arc<str>>, fork: bool },
}

impl KnowledgeChange {
    /// The text an action carries.
    pub fn json(&self) -> String {
        use serde_json::json;
        let v = match self {
            KnowledgeChange::InstallArchive { package } => json!({ "install_archive": { "package": &**package } }),
            KnowledgeChange::ReplaceArchive { source, package } => json!({ "replace_archive": { "source": &**source, "package": &**package } }),
            KnowledgeChange::RemoveSource { source } => json!({ "remove_source": { "source": &**source } }),
            KnowledgeChange::ImportDump { format, text, language } => json!({ "import_dump": { "format": &**format, "text": &**text, "language": &**language } }),
            KnowledgeChange::Import { package } => json!({ "import": { "package": &**package } }),
            KnowledgeChange::ClearCache => json!({ "clear_cache": {} }),
            KnowledgeChange::Save { preview } => json!({ "save": { "preview": &**preview } }),
            KnowledgeChange::ApplyUpdate { review, fields, fork } => json!({ "apply_update": { "review": &**review, "fields": fields.iter().map(|f| &**f).collect::<Vec<&str>>(), "fork": fork } }),
        };
        v.to_string()
    }

    /// The change a text names, if it is one.
    pub fn parse(text: &str) -> Option<KnowledgeChange> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let (verb, a) = v.as_object()?.iter().next()?;
        let t = |k: &str| a.get(k).and_then(|x| x.as_str()).map(Arc::<str>::from);
        Some(match verb.as_str() {
            "install_archive" => KnowledgeChange::InstallArchive { package: t("package")? },
            "replace_archive" => KnowledgeChange::ReplaceArchive { source: t("source")?, package: t("package")? },
            "remove_source" => KnowledgeChange::RemoveSource { source: t("source")? },
            "import_dump" => KnowledgeChange::ImportDump { format: t("format")?, text: t("text")?, language: t("language")? },
            "import" => KnowledgeChange::Import { package: t("package")? },
            "clear_cache" => KnowledgeChange::ClearCache,
            "save" => KnowledgeChange::Save { preview: t("preview")? },
            "apply_update" => KnowledgeChange::ApplyUpdate { review: t("review")?, fields: a.get("fields")?.as_array()?.iter().filter_map(|f| f.as_str().map(Arc::<str>::from)).collect(), fork: a.get("fork").and_then(|f| f.as_bool()).unwrap_or(false) },
            _ => return None,
        })
    }
}

/// A question about temporary or saved knowledge, answered with rows (O68, O71): the text of
/// `queries::Inspect::Knowledge`, typed at both ends. A Record is named by its identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KnowledgeRead {
    /// An item of the temporary storage, read offline: an `item` row and its `claim` rows, as a
    /// source's item read.
    Cached { source: Arc<str>, item: Arc<str> },
    /// What saving an item would hold: a `preview` row (`body` the preview's id, `amount` its
    /// bytes, `concept_count` the required pieces still missing, `permanent` true when it can be
    /// saved). `optional` are related item ids to save with it.
    PreviewSave { source: Arc<str>, item: Arc<str>, optional: Vec<Arc<str>> },
    /// A Record's saved content, read offline: an `item` row and its `claim` rows.
    Saved { record: Arc<str> },
    /// A Record's knowledge with what it depends on, as a portable package: a `package` row
    /// (`body`).
    Export { record: Arc<str> },
    /// The latest changes of a saved item's source: a `review` row (`body` the review's id,
    /// `head` the saved and the incoming revision, `message` what changed at the source and
    /// locally).
    Review { record: Arc<str> },
}

impl KnowledgeRead {
    /// The text an inspection carries.
    pub fn json(&self) -> String {
        use serde_json::json;
        let v = match self {
            KnowledgeRead::Cached { source, item } => json!({ "cached": { "source": &**source, "item": &**item } }),
            KnowledgeRead::PreviewSave { source, item, optional } => json!({ "preview_save": { "source": &**source, "item": &**item, "optional": optional.iter().map(|o| &**o).collect::<Vec<&str>>() } }),
            KnowledgeRead::Saved { record } => json!({ "saved": { "record": &**record } }),
            KnowledgeRead::Export { record } => json!({ "export": { "record": &**record } }),
            KnowledgeRead::Review { record } => json!({ "review": { "record": &**record } }),
        };
        v.to_string()
    }

    /// The question a text names, if it is one.
    pub fn parse(text: &str) -> Option<KnowledgeRead> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let (verb, a) = v.as_object()?.iter().next()?;
        let t = |k: &str| a.get(k).and_then(|x| x.as_str()).map(Arc::<str>::from);
        Some(match verb.as_str() {
            "cached" => KnowledgeRead::Cached { source: t("source")?, item: t("item")? },
            "preview_save" => KnowledgeRead::PreviewSave { source: t("source")?, item: t("item")?, optional: a.get("optional")?.as_array()?.iter().filter_map(|o| o.as_str().map(Arc::<str>::from)).collect() },
            "saved" => KnowledgeRead::Saved { record: t("record")? },
            "export" => KnowledgeRead::Export { record: t("record")? },
            "review" => KnowledgeRead::Review { record: t("record")? },
            _ => return None,
        })
    }
}

/// Sends a knowledge change; a refusal replaces the status when it comes (O73, O74).
fn change(w: &mut World, o: &Rc<O>, c: KnowledgeChange) {
    o.outbox.send(w, Action::Knowledge { change: c.json().into() });
    say(w, o, "Saved");
}

/// Asks for the sources again: they answer once per question (O68).
fn list_sources(w: &mut World, sources: SubId) {
    ask(w, sources, Some(BoardQuery::KnowledgeSources), &SOURCE_FIELDS);
}

/// Asks a knowledge question on `answer`; its rows show under the saved-knowledge form.
fn question(w: &mut World, answer: SubId, read: KnowledgeRead) {
    ask(w, answer, Some(BoardQuery::Inspect(Inspect::Knowledge { read: read.json().into() })), &ANSWER_FIELDS);
}

/// The package field's text, when it holds one of an allowed length; else the status says why not.
fn package_text(w: &mut World, o: &Rc<O>, package: NodeIdx) -> Option<Arc<str>> {
    let text: Arc<str> = w.field_text(package).map(Arc::from).unwrap_or_else(|| Arc::from(""));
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

/// The package field with the dump language and what is done with them (O66): "Add offline
/// source", the two dump imports and "Import portable knowledge". Returns the package field.
fn archives(w: &mut World, body: NodeIdx, o: &Rc<O>, sources: SubId) -> NodeIdx {
    kit::label(w, body, 13.0, kit::INK, PACKAGE_FIELD);
    // 120 px of the package, scrolling inside its own border (a dump keeps its line breaks, which
    // the product's one-line editor could not show).
    let holder = w.node(body, NodeKind::Scroll, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(120.0)).scroll_y(), kit::field_visual());
    let package = w.field(holder, LayoutStyle { min: [0.0, 118.0], ..LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0) }, Visual::NONE, kit::text(13.0, kit::INK), FieldBinding::Local, true);
    w.semantics(package, Semantics { role: Role::TextInput, name: Some(PACKAGE_FIELD.into()), ..Default::default() });
    if let Some(fs) = w.fields.get_mut(&package) {
        fs.field.max_chars = PACKAGE_MAX;
    }
    let language = crate::ontology::field(w, body, "Dump language (en, pt, ar, …)", 16);
    w.set_field_text(language, "en");
    let acts = crate::ontology::panel_row(w, body);
    type Make = fn(Arc<str>, Arc<str>) -> KnowledgeChange;
    let buttons: [(&str, Make); 4] = [
        ("Add offline source", |package, _| KnowledgeChange::InstallArchive { package }),
        ("Import Wikidata JSON", |text, language| KnowledgeChange::ImportDump { format: "wikidata_json".into(), text, language }),
        ("Import Wikipedia XML", |text, language| KnowledgeChange::ImportDump { format: "wikipedia_xml".into(), text, language }),
        ("Import portable knowledge", |package, _| KnowledgeChange::Import { package }),
    ];
    for (label, make) in buttons {
        let o2 = o.clone();
        kit::button(w, acts, label, move |w| {
            let Some(text) = package_text(w, &o2, package) else { return };
            let tag = kit::field_text(w, language);
            change(w, &o2, make(text, Arc::from(if tag.is_empty() { "en" } else { tag.as_str() })));
            list_sources(w, sources);
        });
    }
    package
}

/// Saved knowledge (O71): the Record named, the item read previewed and saved, saved content
/// read offline, exported with what it depends on, its source's changes reviewed and accepted;
/// every answer's rows under the form.
fn saved(w: &mut World, body: NodeIdx, o: &Rc<O>, reading: Signal<Option<(Arc<str>, Arc<str>)>>, answer: SubId, package: NodeIdx) {
    w.on_cleanup(move |w| crate::threads::unsubscribe(w, answer));
    kit::label(w, body, 13.0, kit::INK, "Saved knowledge");
    let record = crate::ontology::field(w, body, "Saved knowledge or reference Record", 256);
    let optional = crate::ontology::field(w, body, "Related item ids to save with it", 1024);
    let acts = crate::ontology::panel_row(w, body);
    let o2 = o.clone();
    kit::button(w, acts, "Preview saving content", move |w| {
        let Some((source, item)) = w.peek(reading).flatten() else { return say(w, &o2, "Read a source item first") };
        let optional = kit::field_text(w, optional).split(',').map(str::trim).filter(|id| !id.is_empty()).map(Arc::<str>::from).collect();
        question(w, answer, KnowledgeRead::PreviewSave { source, item, optional });
    });
    let o2 = o.clone();
    kit::button(w, acts, "Save reviewed content", move |w| match held(w, answer, "preview", "body") {
        Some(preview) => change(w, &o2, KnowledgeChange::Save { preview }),
        None => say(w, &o2, "Review a complete save preview first"),
    });
    type Ask = fn(Arc<str>) -> KnowledgeRead;
    let asks: [(&str, Ask); 3] = [
        ("Read saved content offline", |record| KnowledgeRead::Saved { record }),
        ("Export knowledge with dependencies", |record| KnowledgeRead::Export { record }),
        ("Review latest source changes", |record| KnowledgeRead::Review { record }),
    ];
    let more = crate::ontology::panel_row(w, body);
    for (label, make) in asks {
        let o2 = o.clone();
        kit::button(w, more, label, move |w| {
            let named = kit::field_text(w, record);
            if named.is_empty() {
                return say(w, &o2, NO_SAVED);
            }
            question(w, answer, make(Arc::from(named.as_str())));
        });
    }
    // The parts of a source's update to accept, each chosen or not.
    let picked: Signal<Vec<&'static str>> = w.signal(Vec::new());
    let parts = crate::ontology::panel_row(w, body);
    w.effect(move |w| {
        let now = w.get(picked);
        for (label, name) in UPDATE_FIELDS {
            let on = now.contains(&name);
            let text = format!("{label}{}", if on { " · selected" } else { "" });
            let b = kit::button(w, parts, &text, move |w| {
                let mut p = w.peek(picked).unwrap_or_default();
                match p.iter().position(|x| *x == name) {
                    Some(i) => {
                        p.remove(i);
                    }
                    None => p.push(name),
                }
                w.set(picked, p);
            });
            w.semantics(b, Semantics { role: Role::Button, name: Some(label.into()), selected: Some(on), ..Default::default() });
        }
    });
    let accept = crate::ontology::panel_row(w, body);
    for (label, fork) in [("Accept selected source changes", false), ("Create a separate local copy", true)] {
        let o2 = o.clone();
        kit::button(w, accept, label, move |w| {
            let Some(review) = held(w, answer, "review", "body") else { return say(w, &o2, "Review a source update first") };
            let fields = w.peek(picked).unwrap_or_default().into_iter().map(Arc::<str>::from).collect();
            change(w, &o2, KnowledgeChange::ApplyUpdate { review, fields, fork });
        });
    }
    // What the last question answered.
    let view = w.node(body, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
    w.semantics(view, Semantics { role: Role::Group, name: Some("Saved knowledge result".into()), ..Default::default() });
    w.effect(move |w| {
        if let Some(reason) = w.store.subs.get(&answer).and_then(|s| s.closed.clone()) {
            kit::label(w, view, 12.0, kit::DANGER, &reason);
        }
        for r in rows(w, answer) {
            match &*t(w, r, "kind") {
                "item" => {
                    let title = t(w, r, "name");
                    let source = format!("Source: {} · revision {} · {}", t(w, r, "source"), t(w, r, "revision"), t(w, r, "visibility"));
                    let content: String = t(w, r, "body").chars().take(16_000).collect();
                    let license = format!("License: {}", t(w, r, "message"));
                    kit::label(w, view, 14.0, kit::INK, &title);
                    kit::label(w, view, 12.0, kit::INK, &source);
                    kit::label(w, view, 12.0, kit::INK, &content);
                    kit::label(w, view, 12.0, kit::INK, &license);
                }
                "claim" => {
                    let claim = t(w, r, "head");
                    kit::label(w, view, 12.0, kit::INK, &claim);
                }
                "preview" => {
                    let ready = if flag(w, r, "permanent") { "ready to save" } else { "read the missing content first" };
                    let line = format!("Save preview: {} bytes · {} required missing pieces · {ready}", t(w, r, "amount"), t(w, r, "concept_count"));
                    kit::label(w, view, 13.0, kit::INK, &line);
                }
                "package" => {
                    // The portable package goes where packages are pasted, to be copied from.
                    let text = t(w, r, "body");
                    w.untrack(|w| w.set_field_text(package, &text));
                    kit::label(w, view, 13.0, kit::INK, "The portable package is in the package field");
                }
                "review" => {
                    let update = format!("Source update {}", t(w, r, "head"));
                    let changes = t(w, r, "message");
                    kit::label(w, view, 14.0, kit::INK, &update);
                    kit::label(w, view, 12.0, kit::INK, &changes);
                }
                _ => {}
            }
        }
    });
}

fn t(w: &mut World, r: RecordId, name: &str) -> Arc<str> {
    w.schema.id(name).map_or_else(|| Arc::from(""), |f| w.cell(r, f).display())
}

fn flag(w: &mut World, r: RecordId, name: &str) -> bool {
    w.schema.id(name).is_some_and(|f| w.cell(r, f) == Value::Bool(true))
}

/// The Knowledge sources tab.
pub(super) fn knowledge(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    let (local, sources, search, item) = (w.own_sub(), w.own_sub(), w.own_sub(), w.own_sub());
    w.on_cleanup(move |w| {
        for s in [local, sources, search, item] {
            crate::threads::unsubscribe(w, s);
        }
    });
    let chosen: Signal<Vec<Arc<str>>> = w.signal(vec![Arc::from(EXAMPLE)]);
    let reading: Signal<Option<(Arc<str>, Arc<str>)>> = w.signal(None);
    let field = crate::ontology::field(w, body, "Search local Records and selected knowledge sources", 1024);
    // O67: local Records whose head holds the text, as it is typed (not while composing).
    w.effect(move |w| {
        let text = w.field_value(field).map(|(t, _)| t.trim().to_string()).unwrap_or_default();
        if w.untrack(|w| w.fields.get(&field).is_some_and(|f| f.field.is_composing())) {
            return;
        }
        w.untrack(|w| ask(w, local, (!text.is_empty()).then(|| BoardQuery::HeadSearch { text: text.as_str().into() }), &["head"]));
    });
    kit::label(w, body, 13.0, kit::INK, "Local Records");
    let local_list = w.node(body, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
    w.semantics(local_list, Semantics { role: Role::List, name: Some("Local Records".into()), ..Default::default() });
    w.effect(move |w| {
        for r in rows(w, local).into_iter().take(30) {
            let l = format!("{} · {r}", t(w, r, "head"));
            kit::label(w, local_list, 12.0, kit::INK, &l);
        }
    });
    let acts = crate::ontology::panel_row(w, body);
    // What a knowledge question answers (a cached or saved item, a preview, a package, a review).
    let answer = w.own_sub();
    kit::button(w, acts, "List sources", move |w| list_sources(w, sources));
    let o2 = o.clone();
    kit::button(w, acts, "Search selected sources", move |w| {
        let text = kit::field_text(w, field);
        let picked = w.peek(chosen).unwrap_or_default();
        if picked.is_empty() || picked.len() > MAX_SOURCES || text.is_empty() || text.len() > MAX_TEXT {
            return say(w, &o2, "Searching needs 1–8 sources and text of at most 256 bytes");
        }
        ask(w, search, Some(BoardQuery::KnowledgeSearch { text: text.as_str().into(), sources: picked }), &["kind", "name", "source", "permanent", "concept_id"]);
        say(w, &o2, "Loading knowledge…");
    });
    kit::button(w, acts, "Cancel loading", move |w| ask(w, search, None, &[]));
    let o2 = o.clone();
    kit::button(w, acts, "Clear my temporary content", move |w| {
        change(w, &o2, KnowledgeChange::ClearCache);
        list_sources(w, sources);
    });
    // O66: archives and imports.
    let package = archives(w, body, o, sources);
    // O68: the sources, each chosen or not (at most 8).
    let src_list = w.node(body, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
    w.semantics(src_list, Semantics { role: Role::List, name: Some("Knowledge sources".into()), ..Default::default() });
    let o2 = o.clone();
    w.effect(move |w| {
        let picked = w.get(chosen);
        for r in rows(w, sources) {
            // The storage's rows come with the sources' (below).
            let row_kind = t(w, r, "kind");
            if matches!(&*row_kind, "storage" | "cached") {
                continue;
            }
            // An offline source can be removed, or take the archive in the package field (O68).
            if &*row_kind == "offline" {
                let id = t(w, r, "source");
                let (o4, removed) = (o2.clone(), id.clone());
                kit::button(w, src_list, "Remove offline source (saved Records stay available)", move |w| {
                    change(w, &o4, KnowledgeChange::RemoveSource { source: removed.clone() });
                    list_sources(w, sources);
                });
                let o4 = o2.clone();
                kit::button(w, src_list, "Replace this source's archive", move |w| {
                    let Some(text) = package_text(w, &o4, package) else { return };
                    change(w, &o4, KnowledgeChange::ReplaceArchive { source: id.clone(), package: text });
                    list_sources(w, sources);
                });
            }
            let name = t(w, r, "name");
            let kind = if &*t(w, r, "kind") == "offline" { "offline source" } else { "online source" };
            let on = picked.contains(&name);
            let label = format!("{name} · {kind}{}", if on { " · selected" } else { "" });
            let o3 = o2.clone();
            let b = kit::button(w, src_list, &label, move |w| {
                let mut p = w.peek(chosen).unwrap_or_default();
                if let Some(i) = p.iter().position(|x| *x == name) {
                    p.remove(i);
                } else if p.len() >= MAX_SOURCES {
                    return say(w, &o3, "Searching needs 1–8 sources and text of at most 256 bytes");
                } else {
                    p.push(name.clone());
                }
                w.set(chosen, p);
            });
            w.semantics(b, Semantics { role: Role::Button, name: Some(label.as_str().into()), selected: Some(on), ..Default::default() });
        }
    });
    // O68: the temporary storage and what it holds; a cached item reads offline.
    let storage = w.node(body, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
    w.semantics(storage, Semantics { role: Role::List, name: Some("Temporary storage".into()), ..Default::default() });
    w.effect(move |w| {
        let mut shown = 0;
        for r in rows(w, sources) {
            match &*t(w, r, "kind") {
                "storage" => {
                    let line = format!("Temporary storage: {} of {STORAGE_LIMIT} bytes", t(w, r, "amount"));
                    kit::label(w, storage, 12.0, kit::INK, &line);
                }
                "cached" if shown < 30 => {
                    shown += 1;
                    let (title, source, id, revision) = (t(w, r, "name"), t(w, r, "source"), t(w, r, "concept_id"), t(w, r, "revision"));
                    kit::button(w, storage, &format!("Read cached: {title} · {revision}"), move |w| question(w, answer, KnowledgeRead::Cached { source: source.clone(), item: id.clone() }));
                }
                _ => {}
            }
        }
    });
    // O69: each source's completeness, then up to 30 results; a result reads its item.
    let results = w.node(body, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
    w.semantics(results, Semantics { role: Role::List, name: Some("Knowledge results".into()), ..Default::default() });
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
                    let done = if flag(w, r, "permanent") { "results complete" } else { "more results available" };
                    let l = format!("{} · {done}", t(w, r, "name"));
                    kit::label(w, results, 12.0, kit::INK, &l);
                }
                "result" if shown < 30 => {
                    shown += 1;
                    let (title, source, id) = (t(w, r, "name"), t(w, r, "source"), t(w, r, "concept_id"));
                    kit::button(w, results, &title, move |w| {
                        w.set(reading, Some((source.clone(), id.clone())));
                        ask(w, item, Some(BoardQuery::Inspect(Inspect::KnowledgeItem { source: source.clone(), item: id.clone() })), &["kind", "name", "source", "revision", "visibility", "body", "message", "head"]);
                    });
                }
                _ => {}
            }
        }
    });
    // O70: the item read; "Keep a reference Record" (O71).
    let view = w.node(body, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0), Visual::NONE);
    w.semantics(view, Semantics { role: Role::Group, name: Some("Knowledge item".into()), ..Default::default() });
    let o2 = o.clone();
    w.effect(move |w| {
        let Some((source, id)) = w.get(reading) else { return };
        for r in rows(w, item) {
            match &*t(w, r, "kind") {
                "item" => {
                    let title = t(w, r, "name");
                    let source = format!("Source: {} · revision {} · {}", t(w, r, "source"), t(w, r, "revision"), t(w, r, "visibility"));
                    let content: String = t(w, r, "body").chars().take(16_000).collect();
                    let license = format!("License: {}", t(w, r, "message"));
                    kit::label(w, view, 14.0, kit::INK, &title);
                    kit::label(w, view, 12.0, kit::INK, &source);
                    kit::label(w, view, 12.0, kit::INK, &content);
                    kit::label(w, view, 12.0, kit::INK, &license);
                }
                "claim" => {
                    let claim = t(w, r, "head");
                    kit::label(w, view, 12.0, kit::INK, &claim);
                }
                _ => {}
            }
        }
        let o3 = o2.clone();
        kit::button(w, view, "Keep a reference Record", move |w| {
            o3.outbox.send(w, Action::KeepReference { source: source.clone(), item: id.clone() });
            say(w, &o3, "Saved");
        });
    });
    // O71: saved knowledge.
    saved(w, body, o, reading, answer, package);
}
