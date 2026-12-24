//! The Sync Castle's "Sources" section (SV5, SV6, SV37–SV55): the Source view's component with what
//! writes — a preview of what importing a source would create or reuse, its inputs and optional
//! parts, "Add to Cell", updates, the reviewed Karma, and the folder actions (audit, extract,
//! export).
//!
//! It is hosted: [`section`] builds it under a parent the Sync Castle gives, at the place it gives
//! "Sync activity" (`lince_component_hosts::SyncActivity`; the Program builds both there). What it
//! keeps — the address acted on, the selection, the input values, the chosen Record, the shown
//! answer — lives in the scope it is built in and is never saved (SV82). Every action is one run
//! (`runs::InsightRun::OpenSource` to read, `runs::SourceCommand` for the rest); a new one
//! replaces an unanswered one (SV18). The outline is the Source view's (`outline::lines`), one
//! virtual list.

use crate::outline::{self, Line, Preview};
use crate::runs::{InsightRun, SourceAnswer, SourceCommand};
use crate::source::{self, OPEN_LINK, OPEN_RECORD_UID, OPEN_RESOURCE, OPEN_SOURCE};
use lince_content::bus::MutationId;
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look::{self, BODY, DANGER, INK, MUTED, SMALL};
use serde_json::Value as J;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

pub const HEADING: &str = "Sources";
/// The old section heading's size (the Sync Castle's sections are 18 px).
const SECTION: f32 = 18.0;
pub const FOLDER: &str = "Export or ZIP extraction folder";
pub const PREVIEW_FIRST: &str = "Preview the source before adding it to the Cell.";
pub const KARMA_FIRST: &str = "Add the reviewed source before enabling its Karma.";
/// The outline's height in the section, px (SV5 gave it 120; the list needs room for a preview).
pub const OUTLINE_HEIGHT: f32 = 260.0;
/// The longest input value (SV81's limit for a saved one).
pub const MAX_INPUT_CHARS: usize = 256;

/// Emitted by a Source view that browses a source (SV52, "Import through Sync"): the payload is
/// the address it last opened (`Arc<str>`). The Program hands it to [`Handed`] and adds a Sync
/// Castle, whose Sources section opens it.
pub const IMPORT_THROUGH_SYNC: &str = "import-through-sync";

/// An address waiting for the next Sources section that is built (SV52).
#[derive(Default)]
pub struct Handed {
    address: RefCell<Option<Arc<str>>>,
}

impl std::fmt::Debug for Handed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("sources::Handed")
            .field("waiting", &self.address.borrow().is_some())
            .finish()
    }
}

impl Handed {
    /// The next Sources section built opens `address`.
    pub fn give(&self, address: Arc<str>) {
        *self.address.borrow_mut() = Some(address);
    }

    fn take(&self) -> Option<Arc<str>> {
        self.address.borrow_mut().take()
    }
}

/// What one section keeps, in the scope it is built in.
struct Kept {
    item: ItemId,
    scope: ScopeId,
    /// The address field and the folder field.
    field: NodeIdx,
    folder: NodeIdx,
    /// The address last acted on: another one forgets everything below (SV17).
    address: Signal<Arc<str>>,
    status: Signal<Arc<str>>,
    /// The answer shown: a browsed source, a folder, a preview or an audit.
    data: Signal<Option<Rc<J>>>,
    outline: Signal<Rc<outline::State>>,
    /// "Rules and vocabulary" is open (SV43).
    details: Signal<bool>,
    /// The optional parts and files chosen (SV36, SV41).
    selected: Signal<Rc<Vec<String>>>,
    /// The input values chosen (SV38–SV40), and the fields that show them, by input name.
    bindings: RefCell<BTreeMap<String, String>>,
    inputs: RefCell<Vec<(String, NodeIdx)>>,
    /// The chosen Record (SV45) and the reviewed source's binding Record (SV51).
    current: Signal<Option<Arc<str>>>,
    binding: Signal<Option<Arc<str>>>,
    /// The request that is out: an older one's answer is ignored (SV18).
    run: Cell<Option<MutationId>>,
    /// "Add to Cell" is waiting for its preview (SV48).
    pulling: Cell<bool>,
    /// The shown preview is not of the address and inputs as they are now (SV40).
    stale: Cell<bool>,
}

/// What an action of the section asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    /// "Open source": browse it (SV7).
    Read,
    /// "Preview import", "Check for updates" (SV47).
    Preview,
    /// Import the shown preview; `true`: "Accept source updates" (SV46, SV49).
    Import(bool),
    /// "Export source references"; `true`: "Export source with media" (SV55).
    Export(bool),
    /// "Audit folder links" (SV53).
    Audit,
    /// "Extract ZIP" (SV54).
    Extract,
}

fn say(w: &mut World, k: &Kept, text: &str) {
    w.set(k.status, Arc::from(text));
}

fn emit(w: &mut World, k: &Kept, event: &str, payload: Arc<str>) {
    let name = w.rt.event_name(event);
    w.emit(k.scope, name, Rc::new(payload));
}

fn shown(w: &mut World, k: &Kept) -> Option<Rc<J>> {
    w.peek(k.data).flatten()
}

/// Whether every listed Record is in the Cell as the source has it (SV46).
fn complete(data: &J) -> bool {
    data["records"]
        .as_array()
        .is_some_and(|records| !records.is_empty() && records.iter().all(|r| r["state"] == "reuse"))
}

/// Whether a listed Record has an update to accept (SV46).
fn updates(data: &J) -> bool {
    data["records"]
        .as_array()
        .is_some_and(|records| records.iter().any(|r| r["state"] == "update_available"))
}

/// Whether the answer is a preview (or a folder, an audit), not a browsed source: the import
/// controls show for it (SV6, SV46).
fn previewed(data: &J) -> bool {
    data["records"].is_array() && data["browsing"] != true
}

fn declares(data: &J, key: &str) -> bool {
    data[key].as_array().is_some_and(|list| !list.is_empty())
}

/// What a proposed rule would do, one line (SV44).
pub fn consequence_label(consequence: &J) -> String {
    let pretty = |v: &J| serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string());
    if consequence["kind"] == "run-action" {
        if let Some(action) = consequence["action"]
            .as_str()
            .and_then(|a| serde_json::from_str::<J>(a).ok())
        {
            if matches!(
                action["action"].as_str(),
                Some("assert-record" | "retract-record")
            ) {
                return format!(
                    "{} {}: #{} {} {}{}",
                    if action["action"] == "assert-record" {
                        "Assert"
                    } else {
                        "Remove"
                    },
                    action["subject"].as_str().unwrap_or("subject"),
                    action["predicate"].as_str().unwrap_or("predicate"),
                    action["quantity"].as_str().unwrap_or(""),
                    action["unit"].as_str().unwrap_or(""),
                    action["object"]
                        .as_str()
                        .map_or(String::new(), |object| format!(" → {object}"))
                );
            }
            if action["action"] == "set-quantity-exact" {
                return format!(
                    "Set {} quantity to {}",
                    action["target"].as_str().unwrap_or("target Record"),
                    action["amount"].as_str().unwrap_or("declared value")
                );
            }
            return pretty(&action);
        }
    }
    if consequence["kind"] == "set-quantity" {
        let value = &consequence["value"];
        return format!(
            "Set target quantity to {}",
            if value.is_null() {
                "the condition's value".to_string()
            } else {
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned)
            }
        );
    }
    pretty(consequence)
}

/// The lines "Rules and vocabulary" shows (SV43, SV44).
pub fn detail_lines(data: &J) -> Vec<String> {
    let mut out = Vec::new();
    for concept in data["vocabulary"].as_array().into_iter().flatten() {
        if let Some(definition) = concept["definition"].as_str().filter(|d| !d.is_empty()) {
            out.push(format!(
                "#{}: {definition}",
                concept["name"].as_str().unwrap_or("Meaning")
            ));
        }
    }
    for rule in data["rules"].as_array().into_iter().flatten() {
        out.push(format!(
            "Proposed Karma: {} · {} · gate {} · carry {}",
            rule["title"].as_str().unwrap_or("Rule"),
            rule["condition"].as_str().unwrap_or("Scheduled condition"),
            rule["gate"].as_str().unwrap_or("always"),
            rule["carry"].as_str().unwrap_or("value")
        ));
        if let Some(cadence) = rule["cadence"].as_str() {
            out.push(format!("Cadence: {cadence}"));
        }
        if let Some(consequences) = rule["consequences"]
            .as_str()
            .and_then(|c| serde_json::from_str::<Vec<J>>(c).ok())
        {
            out.extend(consequences.iter().map(consequence_label));
        }
    }
    out
}

/// What an audit found (SV53): the count line, then one line per issue and per unchecked link.
pub fn audit_lines(data: &J) -> Vec<String> {
    let audit = &data["audit"];
    if !audit.is_object() {
        return Vec::new();
    }
    let mut out = vec![format!(
        "Checked {} documents and {} links",
        audit["documents"], audit["links"]
    )];
    out.extend(
        audit["issues"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(audit["unchecked"].as_array().into_iter().flatten())
            .filter_map(|i| i.as_str().map(str::to_owned)),
    );
    out
}

/// The field's address and the typed input values become what the next action uses (SV17, SV40):
/// another address forgets the selection, the inputs, the chosen Record, the content and the
/// outline state; a changed input value is kept, an emptied one removed, and either makes the
/// shown preview stale.
fn capture(w: &mut World, k: &Kept) {
    let typed: Arc<str> = look::field_text(w, k.field).into();
    let old = w.peek(k.address).unwrap_or_else(|| Arc::from(""));
    if *typed != *old {
        w.set(k.address, typed);
        w.set(k.selected, Rc::default());
        k.bindings.borrow_mut().clear();
        w.set(k.current, None);
        w.set(k.binding, None);
        w.set(k.data, None);
        w.set(k.outline, Rc::default());
        w.set(k.details, false);
        k.pulling.set(false);
        k.stale.set(true);
        return;
    }
    let fields: Vec<(String, NodeIdx)> = k.inputs.borrow().clone();
    let mut changed = false;
    for (name, field) in fields {
        let value = look::field_text(w, field);
        let mut bindings = k.bindings.borrow_mut();
        if value.is_empty() {
            changed |= bindings.remove(&name).is_some();
        } else if bindings.get(&name) != Some(&value) {
            bindings.insert(name, value);
            changed = true;
        }
    }
    if changed {
        w.set(k.current, None);
        w.set(k.binding, None);
        k.stale.set(true);
    }
}

/// Does `what` with the address in the field (SV47–SV55).
fn act(w: &mut World, k: &Rc<Kept>, what: Act) {
    capture(w, k);
    let uri = w.peek(k.address).unwrap_or_else(|| Arc::from(""));
    if uri.is_empty() {
        k.pulling.set(false);
        say(w, k, source::HINT);
        return;
    }
    let selected = w.peek(k.selected).map(|s| (*s).clone()).unwrap_or_default();
    let bindings = k.bindings.borrow().clone();
    let destination: Arc<str> = look::field_text(w, k.folder).into();
    let run = match what {
        Act::Read => InsightRun::OpenSource { address: uri },
        Act::Preview => InsightRun::Source(SourceCommand::Preview {
            uri,
            selected,
            bindings,
            refresh: true,
        }),
        Act::Import(update) => {
            let revision = shown(w, k)
                .filter(|_| !k.stale.get())
                .and_then(|d| d["revision"].as_str().map(Arc::<str>::from));
            let Some(revision) = revision else {
                k.pulling.set(false);
                say(w, k, PREVIEW_FIRST);
                return;
            };
            InsightRun::Source(SourceCommand::Import {
                uri,
                selected,
                bindings,
                revision,
                update,
            })
        }
        Act::Export(media) => InsightRun::Source(SourceCommand::Export {
            uri,
            selected,
            destination,
            media,
        }),
        Act::Audit => InsightRun::Source(SourceCommand::Audit { uri }),
        Act::Extract => InsightRun::Source(SourceCommand::Extract { uri, destination }),
    };
    send(w, k, run);
}

fn send(w: &mut World, k: &Rc<Kept>, run: InsightRun) {
    say(w, k, source::WORKING);
    let id = w.run(Some(k.item), None, &run.spec());
    k.run.set(Some(id));
    let k = k.clone();
    w.on_run_end(id, move |w, state| {
        if k.run.get() != Some(id) || !w.rt.scope_alive(k.scope) {
            return;
        }
        k.run.set(None);
        match state {
            RunState::Done(Some(reply)) => match reply.get::<SourceAnswer>() {
                Some(answer) => {
                    let data = answer.0.clone();
                    answered(w, &k, &data);
                }
                None => {
                    k.pulling.set(false);
                    say(w, &k, "The source could not be read.");
                }
            },
            RunState::Failed(why) => {
                k.pulling.set(false);
                say(w, &k, source::plain(why));
            }
            _ => {
                k.pulling.set(false);
                say(w, &k, source::HINT);
            }
        }
    });
}

/// "Add to Cell" (SV48): imports the shown preview when it is ready; otherwise previews, and
/// imports as soon as the preview is ready with no conflicts. Nothing while a request is out.
fn pull(w: &mut World, k: &Rc<Kept>) {
    capture(w, k);
    if k.pulling.get() || k.run.get().is_some() {
        return;
    }
    if !k.stale.get() && shown(w, k).is_some_and(|d| d["ready"] == true) {
        act(w, k, Act::Import(false));
    } else {
        k.pulling.set(true);
        act(w, k, Act::Preview);
    }
}

/// What an answer says of the reviewed binding and the chosen Record (SV45, SV51).
fn review(w: &mut World, k: &Kept, data: &J) {
    if data["browsing"] == true {
        w.set(k.current, None);
        w.set(k.binding, None);
    }
    let preview = data["records"].is_array();
    if preview {
        w.set(
            k.binding,
            data["binding"]
                .as_str()
                .filter(|_| data["binding_ready"] == true)
                .map(Arc::<str>::from),
        );
    } else if let Some(binding) = data["binding"].as_str() {
        w.set(k.binding, Some(Arc::from(binding)));
    }
    if w.peek(k.current).flatten().is_none()
        && let Some(root) = data["root"].as_str()
        && (!preview
            || data["records"].as_array().is_some_and(|records| {
                records
                    .iter()
                    .any(|r| r["uid"] == root && r["state"] != "create")
            }))
    {
        w.set(k.current, Some(Arc::from(root)));
    }
}

/// What the backend answered: something another component shows (SV10, SV12), or a source, a folder,
/// a preview, an audit, an import, an export, an extraction or an activation.
fn answered(w: &mut World, k: &Rc<Kept>, data: &J) {
    if let Some(uid) = data["local_record"].as_str() {
        k.pulling.set(false);
        emit(w, k, OPEN_RECORD_UID, uid.into());
        say(
            w,
            k,
            "This reference is a Record of this Cell: its view was opened.",
        );
        return;
    }
    if let Some(uri) = data["web"].as_str() {
        k.pulling.set(false);
        emit(w, k, OPEN_LINK, uri.into());
        say(
            w,
            k,
            "This reference is a web page: it was opened as a link.",
        );
        return;
    }
    if data["resource"].is_object() {
        k.pulling.set(false);
        emit(w, k, OPEN_RESOURCE, data["resource"].to_string().into());
        say(
            w,
            k,
            "This reference is a media file: it opens in its own component.",
        );
        return;
    }
    review(w, k, data);
    if let Some(entry) = data["entry"].as_str() {
        let address: Arc<str> = match data["fragment"].as_str().filter(|f| !f.is_empty()) {
            Some(fragment) if !entry.contains('#') => format!("{entry}#{fragment}").into(),
            _ => entry.into(),
        };
        if address.chars().count() <= source::MAX_ADDRESS_CHARS {
            w.set_field_text(k.field, &address);
            w.set(k.address, address);
        }
    }
    if data["extracted"] == true {
        act(w, k, Act::Read);
        return;
    }
    if outline::browsable(data) {
        let pulling = k.pulling.replace(false);
        if let Some(resolved) = data["bindings"].as_object() {
            let mut bindings = k.bindings.borrow_mut();
            for (name, value) in resolved {
                if let Some(value) = value.as_str() {
                    bindings.insert(name.clone(), value.to_owned());
                }
            }
        }
        w.set(k.data, Some(Rc::new(data.clone())));
        k.stale.set(false);
        if pulling && data["ready"] == true && !declares(data, "conflicts") {
            act(w, k, Act::Import(false));
            return;
        }
    } else if data["preview"].is_object() {
        act(w, k, Act::Preview);
        return;
    } else if let Some(rules) = data["rules"].as_array() {
        say(
            w,
            k,
            &format!("Reviewed Karma enabled: {} rules.", rules.len()),
        );
        return;
    }
    say(w, k, source::READY);
}

/// Adds an optional part or a file to the selection, or removes it, then previews (SV36, SV41).
fn select(w: &mut World, k: &Rc<Kept>, uri: &str) {
    capture(w, k);
    let mut selected = w.peek(k.selected).map(|s| (*s).clone()).unwrap_or_default();
    match selected.iter().position(|s| s == uri) {
        Some(at) => {
            selected.remove(at);
        }
        None => selected.push(uri.to_string()),
    }
    w.set(k.selected, Rc::new(selected));
    w.set(k.current, None);
    w.set(k.binding, None);
    act(w, k, Act::Preview);
}

/// Opens `uri` in this section (SV33, SV36): another source, so what was chosen goes (SV17).
fn browse(w: &mut World, k: &Rc<Kept>, uri: &str) {
    w.set_field_text(k.field, uri);
    act(w, k, Act::Read);
}

fn change(w: &mut World, k: &Kept, f: impl FnOnce(&mut outline::State)) {
    let mut state = w.peek(k.outline).map(|s| (*s).clone()).unwrap_or_default();
    f(&mut state);
    w.set(k.outline, Rc::new(state));
}

/// One line's rows under `row`.
fn line_rows(w: &mut World, row: NodeIdx, k: &Rc<Kept>, line: Line) {
    match line {
        Line::Doc {
            key,
            depth,
            title,
            children,
            open,
            preview,
            previewing,
        } => {
            if depth > 0 {
                w.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::default().w(Sizing::Fixed(f32::from(depth) * 16.0)),
                    Visual::NONE,
                );
            }
            if children {
                let (k1, key1) = (k.clone(), key.clone());
                let name: Arc<str> = format!(
                    "{} children of {title}",
                    if open { "Collapse" } else { "Expand" }
                )
                .into();
                let toggle = look::button(w, row, if open { "▾" } else { "▸" }, move |w| {
                    change(w, &k1, |s| s.toggle(&key1))
                });
                w.semantics(
                    toggle,
                    Semantics {
                        role: Role::Button,
                        name: Some(name.clone()),
                        expanded: Some(open),
                        ..Default::default()
                    },
                );
                look::tip(w, toggle, &name, false);
            }
            let label = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(BODY, INK),
                &title,
            );
            w.semantics(
                label,
                Semantics {
                    role: Role::ListItem,
                    name: Some(title.clone()),
                    ..Default::default()
                },
            );
            look::tip(w, label, &title, false);
            if preview != Preview::None {
                let (k1, key1) = (k.clone(), key.clone());
                let name: Arc<str> = format!("Preview {title}").into();
                let eye = look::button(w, row, "👁", move |w| match preview {
                    Preview::File => emit(w, &k1, OPEN_SOURCE, Arc::<str>::from(&*key1)),
                    _ => change(w, &k1, |s| s.preview(&key1)),
                });
                w.semantics(
                    eye,
                    Semantics {
                        role: Role::Button,
                        name: Some(name.clone()),
                        expanded: (preview == Preview::Records).then_some(previewing),
                        ..Default::default()
                    },
                );
                look::tip(w, eye, &name, false);
            }
        }
        Line::Notice => {
            look::paragraph(w, row, SMALL, DANGER, outline::REVIEW);
        }
        Line::Title(text) => {
            let n = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(look::SUBTITLE, INK),
                &text,
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some(text),
                    ..Default::default()
                },
            );
        }
        Line::Body(text) => {
            look::paragraph(w, row, BODY, INK, &text);
        }
        Line::Tag(text) => {
            look::paragraph(w, row, SMALL, MUTED, &text);
        }
        Line::Link { label, uri } => {
            let (k1, uri1) = (k.clone(), uri.clone());
            let link = look::button(w, row, &label, move |w| browse(w, &k1, &uri1));
            look::tip(w, link, &uri, false);
        }
        Line::Record { uid } => {
            let (k1, uid1) = (k.clone(), uid.clone());
            look::button(w, row, "Open Record", move |w| {
                emit(w, &k1, OPEN_RECORD_UID, uid1.clone())
            });
            let k1 = k.clone();
            look::button(w, row, "Select Record", move |w| {
                w.set(k1.current, Some(uid.clone()))
            });
        }
        Line::File { uri } => {
            let (k1, uri1) = (k.clone(), uri.clone());
            look::button(w, row, "Open file", move |w| browse(w, &k1, &uri1));
            let k1 = k.clone();
            look::button(w, row, "Select file", move |w| select(w, &k1, &uri));
        }
        Line::Resource { label, resource } => source::media_block(w, row, &label, resource),
    }
}

/// The import controls, the count line with the outline's toggles, and the conflicts (SV20,
/// SV42, SV46), for the shown answer.
fn controls(w: &mut World, parent: NodeIdx, k: &Rc<Kept>, data: &J) {
    if previewed(data) {
        let row = look::row(w, parent, 8.0);
        if complete(data) {
            look::label(w, row, BODY, INK, "In Cell");
            let k1 = k.clone();
            look::button(w, row, "Check for updates", move |w| {
                act(w, &k1, Act::Preview)
            });
        } else {
            let k1 = k.clone();
            look::button(w, row, "Add to Cell", move |w| pull(w, &k1));
        }
        if updates(data) {
            let k1 = k.clone();
            look::button(w, row, "Accept source updates", move |w| {
                act(w, &k1, Act::Import(true))
            });
        }
    }
    let count = outline::records(data);
    if count > 0 {
        let row = look::row(w, parent, 8.0);
        look::label(
            w,
            row,
            SMALL,
            MUTED,
            &format!("{count} Records · expand to explore, preview to read"),
        );
        let (k1, k2) = (k.clone(), k.clone());
        look::toggle(
            w,
            row,
            move |w| {
                Arc::from(if w.get(k1.outline).all() {
                    "Collapse all"
                } else {
                    "Expand all"
                })
            },
            move |w| change(w, &k2, |s| s.set_all(!s.all())),
        );
        if declares(data, "rules") || declares(data, "vocabulary") {
            let k1 = k.clone();
            let details = k.details;
            let toggle = look::button(w, row, "Rules and vocabulary", move |w| {
                let open = w.peek(k1.details).unwrap_or(false);
                w.set(k1.details, !open);
            });
            w.effect(move |w| {
                let open = w.get(details);
                w.semantics(
                    toggle,
                    Semantics {
                        role: Role::Button,
                        name: Some("Rules and vocabulary".into()),
                        expanded: Some(open),
                        ..Default::default()
                    },
                );
            });
        }
    }
    for conflict in data["conflicts"].as_array().into_iter().flatten() {
        look::paragraph(w, parent, SMALL, DANGER, &conflict.to_string());
    }
}

/// The declared inputs (SV38, SV39): a field per input, holding the chosen value, and under it
/// one button per person who may be chosen.
fn inputs(w: &mut World, parent: NodeIdx, k: &Rc<Kept>, data: &J) {
    let Some(parameters) = data["parameters"].as_object() else {
        return;
    };
    for (name, input) in parameters {
        let value = k
            .bindings
            .borrow()
            .get(name)
            .cloned()
            .or_else(|| data["bindings"][name].as_str().map(str::to_owned))
            .unwrap_or_default();
        let caption = input["label"]
            .as_str()
            .filter(|l| !l.is_empty())
            .unwrap_or(name.as_str());
        look::label(w, parent, SMALL, MUTED, caption);
        let field = look::input(
            w,
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            caption,
            &value,
            MAX_INPUT_CHARS,
        );
        k.inputs.borrow_mut().push((name.clone(), field));
        let people = look::row(w, parent, 6.0);
        for person in data["actors"].as_array().into_iter().flatten() {
            let Some(uid) = person["uid"].as_str() else {
                continue;
            };
            let (k1, name1, uid1) = (k.clone(), name.clone(), uid.to_string());
            look::button(
                w,
                people,
                person["title"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .unwrap_or(uid),
                move |w| {
                    w.set_field_text(field, &uid1);
                    k1.bindings.borrow_mut().insert(name1.clone(), uid1.clone());
                    w.set(k1.current, None);
                    w.set(k1.binding, None);
                    k1.stale.set(true);
                    act(w, &k1, Act::Preview);
                },
            );
        }
    }
}

/// The optional parts as checkboxes (SV41); required ones are not shown.
fn options(w: &mut World, parent: NodeIdx, k: &Rc<Kept>, data: &J, selected: &[String]) {
    if data["options"].as_array().is_some_and(|parts| {
        parts.iter().any(|o| {
            o["label"]
                .as_str()
                .is_some_and(|s| s.starts_with("Health · "))
        })
    }) {
        look::paragraph(
            w,
            parent,
            SMALL,
            INK,
            "Select only the Health modules you want, or leave all unchecked for the full Medicine course.",
        );
    }
    for option in data["options"].as_array().into_iter().flatten() {
        if option["required"] == true {
            continue;
        }
        let Some(uri) = option["uri"].as_str() else {
            continue;
        };
        let on = selected.iter().any(|s| s == uri);
        let label = option["label"]
            .as_str()
            .filter(|l| !l.is_empty())
            .unwrap_or(uri);
        let (k1, uri1) = (k.clone(), uri.to_string());
        let n = look::button(
            w,
            parent,
            &format!("{} {label}", if on { "☑" } else { "☐" }),
            move |w| select(w, &k1, &uri1),
        );
        w.semantics(
            n,
            Semantics {
                role: Role::CheckBox,
                name: Some(label.into()),
                checked: Some(on),
                ..Default::default()
            },
        );
    }
}

/// Builds the Sources section under `parent` (SV5). `handed`: an address a Source view gave for
/// the next section built, which opens it (SV52).
pub fn section(w: &mut World, handed: &Handed, parent: NodeIdx) {
    let item = w.rows.item[parent as usize];
    let scope = w.current_scope();
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    look::label(w, col, SECTION, INK, HEADING);
    look::label(w, col, SMALL, MUTED, source::CAPTION);
    let first = handed.take();
    let field = look::input(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        source::CAPTION,
        first.as_deref().unwrap_or(""),
        source::MAX_ADDRESS_CHARS,
    );
    let open_slot = look::wrap_row(w, col);
    let status_slot = look::column(w, col, 0.0);
    let controls_slot = look::column(w, col, 4.0);
    let head_slot = look::column(w, col, 4.0);
    let inputs_slot = look::column(w, col, 4.0);
    let options_slot = look::column(w, col, 2.0);
    let list_slot = look::column(w, col, 0.0);
    let details_slot = look::column(w, col, 2.0);
    let karma_slot = look::column(w, col, 0.0);
    look::label(w, col, SMALL, MUTED, FOLDER);
    let folder = look::input(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        FOLDER,
        "",
        source::MAX_ADDRESS_CHARS,
    );
    let actions = look::wrap_row(w, col);
    let k = Rc::new(Kept {
        item,
        scope,
        field,
        folder,
        address: w.signal(Arc::from("")),
        status: w.signal(Arc::from(source::HINT)),
        data: w.signal(None),
        outline: w.signal(Rc::default()),
        details: w.signal(false),
        selected: w.signal(Rc::default()),
        bindings: RefCell::default(),
        inputs: RefCell::default(),
        current: w.signal(None),
        binding: w.signal(None),
        run: Cell::new(None),
        pulling: Cell::new(false),
        stale: Cell::new(true),
    });
    let k1 = k.clone();
    look::on_submit(w, field, move |w| act(w, &k1, Act::Read));
    let k1 = k.clone();
    look::button(w, open_slot, "Open source", move |w| act(w, &k1, Act::Read));
    let k1 = k.clone();
    let status = w.bound_label(
        status_slot,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(SMALL, MUTED),
        move |w| w.get(k1.status),
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("Sources status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(data) = w.get(k1.data) else { return };
        let k = k1.clone();
        w.untrack(|w| controls(w, controls_slot, &k, &data));
    });
    let k1 = k.clone();
    w.effect(move |w| {
        let data = w.get(k1.data);
        let current = w.get(k1.current);
        let k = k1.clone();
        w.untrack(|w| {
            for (i, line) in data
                .as_deref()
                .map(audit_lines)
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                look::paragraph(w, head_slot, if i == 0 { BODY } else { SMALL }, INK, line);
            }
            if let Some(uid) = current {
                look::button(w, head_slot, "Open imported Record", move |w| {
                    emit(w, &k, OPEN_RECORD_UID, uid.clone())
                });
            }
        });
    });
    let k1 = k.clone();
    w.effect(move |w| {
        let data = w.get(k1.data);
        k1.inputs.borrow_mut().clear();
        let Some(data) = data else { return };
        let k = k1.clone();
        w.untrack(|w| inputs(w, inputs_slot, &k, &data));
    });
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(data) = w.get(k1.data) else { return };
        let selected = w.get(k1.selected);
        let k = k1.clone();
        w.untrack(|w| options(w, options_slot, &k, &data, &selected));
    });
    let k1 = k.clone();
    let lines = w.memo(move |w| {
        let state = w.get(k1.outline);
        Rc::new(
            w.get(k1.data)
                .map(|d| outline::lines(&d, &state))
                .unwrap_or_default(),
        )
    });
    let k0 = k.clone();
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
        let k = k0.clone();
        let row = w.owner_node(
            list,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .gap(4.0)
                .pad(2.0)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        let line = w.memo(move |w| {
            let i = w.get(index) as usize;
            w.read(lines).get(i).cloned()
        });
        w.effect(move |w| {
            let Some(line) = w.read(line) else { return };
            let k = k.clone();
            w.untrack(|w| line_rows(w, row, &k, line));
        });
        row
    });
    let list = w.list(
        list_slot,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(OUTLINE_HEIGHT)),
        Visual {
            fill: look::SURFACE,
            radius: 4.0,
            ..Visual::NONE
        },
        ListDef {
            count: 0,
            row_h: 26.0,
            estimate: Some(&|_| 26.0),
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Sources outline".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let n = w.read(lines).len() as u32;
        w.set_list_count(list, n);
    });
    let k1 = k.clone();
    w.effect(move |w| {
        if !w.get(k1.details) {
            return;
        }
        let Some(data) = w.get(k1.data) else { return };
        w.untrack(|w| {
            for line in detail_lines(&data) {
                look::paragraph(w, details_slot, SMALL, INK, &line);
            }
        });
    });
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(data) = w.get(k1.data) else { return };
        let Some(binding) = w.get(k1.binding) else {
            return;
        };
        if !declares(&data, "rules") {
            return;
        }
        let k = k1.clone();
        w.untrack(|w| {
            look::button(w, karma_slot, "Enable reviewed Karma", move |w| {
                if w.peek(k.binding).flatten().as_deref() != Some(&*binding) {
                    say(w, &k, KARMA_FIRST);
                    return;
                }
                send(
                    w,
                    &k,
                    InsightRun::Source(SourceCommand::Activate {
                        record: binding.clone(),
                    }),
                );
            });
        });
    });
    for (label, what) in [
        ("Audit folder links", Act::Audit),
        ("Preview import", Act::Preview),
        ("Extract ZIP", Act::Extract),
        ("Export source references", Act::Export(false)),
        ("Export source with media", Act::Export(true)),
    ] {
        let k1 = k.clone();
        look::button(w, actions, label, move |w| act(w, &k1, what));
    }
    if first.is_some() {
        act(w, &k, Act::Read);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_import_controls_follow_the_records_states() {
        let new = json!({"records": [{"state": "create"}, {"state": "reuse"}]});
        assert!(
            previewed(&new) && !complete(&new) && !updates(&new),
            "SV46: Add to Cell"
        );
        let in_cell = json!({"records": [{"state": "reuse"}]});
        assert!(complete(&in_cell), "SV46: In Cell");
        let changed = json!({"records": [{"state": "reuse"}, {"state": "update_available"}]});
        assert!(
            !complete(&changed) && updates(&changed),
            "SV46: Accept source updates"
        );
        assert!(
            !complete(&json!({"records": []})),
            "an empty list is not In Cell"
        );
        assert!(
            !previewed(&json!({"browsing": true, "records": []})),
            "SV6: a browsed source only reads"
        );
    }

    #[test]
    fn proposed_consequences_name_the_action_and_its_target() {
        let assert = json!({"kind": "run-action", "action": json!({"action": "assert-record", "subject": "me", "predicate": "did", "quantity": "1", "unit": "h", "object": "task"}).to_string()});
        assert_eq!(consequence_label(&assert), "Assert me: #did 1 h → task");
        let exact = json!({"kind": "run-action", "action": json!({"action": "set-quantity-exact", "target": "r_1", "amount": "3"}).to_string()});
        assert_eq!(consequence_label(&exact), "Set r_1 quantity to 3");
        assert_eq!(
            consequence_label(&json!({"kind": "set-quantity", "value": null})),
            "Set target quantity to the condition's value"
        );
        assert_eq!(
            consequence_label(&json!({"kind": "set-quantity", "value": "2"})),
            "Set target quantity to 2"
        );
    }

    #[test]
    fn rules_and_vocabulary_read_as_lines() {
        let data = json!({
            "vocabulary": [{"name": "did", "definition": "was done"}, {"name": "empty", "definition": ""}],
            "rules": [{"title": "daily", "condition": "at 9", "cadence": "every day", "consequences": json!([{"kind": "set-quantity", "value": "1"}]).to_string()}],
        });
        assert_eq!(
            detail_lines(&data),
            [
                "#did: was done",
                "Proposed Karma: daily · at 9 · gate always · carry value",
                "Cadence: every day",
                "Set target quantity to 1"
            ]
        );
    }

    #[test]
    fn an_audit_lists_its_issues_and_unchecked_links() {
        let data = json!({"audit": {"documents": 2, "links": 5, "issues": ["a.lingua: broken"], "unchecked": ["https://example.invalid"]}, "records": []});
        assert_eq!(
            audit_lines(&data),
            [
                "Checked 2 documents and 5 links",
                "a.lingua: broken",
                "https://example.invalid"
            ]
        );
        assert!(audit_lines(&json!({"records": []})).is_empty());
    }
}
