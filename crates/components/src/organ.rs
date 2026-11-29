//! The Organ component library (CC13 of `PARITY-compositions.md`): the components saved in this
//! Organ, Records of kind Sand whose body is a composition document (`composition::FORMAT`).
//!
//! The library lists them through a query of its own (the Backend answers
//! `{"source":"record","where":[{"kind_eq":"sand"}]}` with a watch), inspects one (its document
//! checked on a worker: name, parts, origin), deletes one (an ordinary Record deletion), saves a
//! composition into the Organ (an allowlisted `create-record` action of kind Sand, checked here
//! first, CC17) and asks the Program to add one to the canvas as a composition item — a separate
//! step, as the product's. A contact's published packages are browsed through the Backend's
//! `sand-packages` catalogue; one is shown through its manifest — what it asks for (its
//! permissions), its licences and credits — before it can be received into this Organ (kept
//! private), and added to the canvas from the list of the Organ's own components (C-100).

use crate::composition::{self, MAX_BYTES};
use lince_content::bus::{MutationId, RecordId, SubDemand, SubId};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::store::ReceiptState;
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The query of the Organ's own components (bodies can be large: the field mask names three).
pub const QUERY: &str = r#"{"source":"record","where":[{"kind_eq":"sand"}],"fields":["uid","head","body"]}"#;

/// The catalogue of packages contacts published (the Backend's `sand-packages`): a row per
/// package, by its row id.
pub const PACKAGES: &str = r#"{"source":"sand-packages","organ":null,"offset":0}"#;

/// The fields of a catalogue row.
pub const PACKAGE_FIELDS: [&str; 8] = ["name", "kind", "author", "execution", "public", "origin_verified", "origin", "version"];

/// The fields of a package's manifest besides a catalogue row's: what it asks for, its licences,
/// its credits, its payload (the composition document).
pub const MANIFEST_FIELDS: [&str; 5] = ["name", "permissions", "licenses", "credits", "payload"];

/// One package's manifest, by its catalogue row id.
pub fn package_query(package: u64) -> String {
    format!(r#"{{"source":"sand-package","package":{package}}}"#)
}

/// The action that receives a package into this Organ (kept private; added to the canvas as a
/// separate step).
pub fn receive_action(package: u64) -> String {
    format!(r#"{{"action":"sand-package","operation":"receive","package":{package}}}"#)
}

use crate::look::{INK, MUTED};

/// What an Organ library item is (plain data): the subscription the Program numbered for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrganDef {
    pub sub: SubId,
}

/// What the user asked of the Program from the library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrganOp {
    /// Place a composition item with this document at the camera's centre.
    Add { name: Arc<str>, body: Arc<str> },
}

/// What the library knows of an inspected component: its document's name, parts and origin, or
/// why it cannot be shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Inspected {
    Checking,
    Ok { name: Arc<str>, parts: usize, origin: Option<Arc<str>>, bytes: usize },
    Rejected(Arc<str>),
}

/// A component's document as checked: its name, its parts, where it came from.
type Checked = (Arc<str>, usize, Option<Arc<str>>);

/// The library's model, shared with the Program.
pub struct Organ {
    /// What happened last.
    pub status: Signal<Option<Arc<str>>>,
    /// The inspected component and what is known of it.
    pub open: Signal<Option<(RecordId, Inspected)>>,
    /// The newest save, deletion or receipt of a package, followed to its receipt.
    pub pending: Signal<Option<(MutationId, &'static str)>>,
    /// The package shown (its catalogue row id) and the subscription of its manifest.
    pub package: Signal<Option<(u64, SubId)>>,
    ops: RefCell<Vec<OrganOp>>,
}

impl std::fmt::Debug for Organ {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Organ").finish_non_exhaustive()
    }
}

/// The action that saves a composition into the Organ as a Sand Record.
pub fn create_action(name: &str, body: &str) -> String {
    let esc = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    format!(r#"{{"action":"create-record","kind":"sand","head":{},"body":{}}}"#, esc(name), esc(body))
}

impl Organ {
    /// The model, in Content's root scope.
    pub fn new(w: &mut World) -> Rc<Organ> {
        let root = w.rt().root();
        let o = w.within(root, |w| Organ { status: w.signal(None), open: w.signal(None), pending: w.signal(None), package: w.signal(None), ops: RefCell::new(Vec::new()) });
        let o = Rc::new(o);
        w.set_ext(o.clone());
        o
    }

    /// What the user asked since the Program last looked.
    pub fn take_ops(&self) -> Vec<OrganOp> {
        std::mem::take(&mut *self.ops.borrow_mut())
    }

    /// Saves `body`, a composition document, into the Organ under `name`: it is checked first
    /// (the limits of CC1–CC8, CC17), on this thread only when short.
    pub fn save(&self, w: &mut World, name: &str, body: &str) -> Result<MutationId, Arc<str>> {
        let name = crate::castles::check_name(name).map_err(Arc::from)?;
        if body.len() > MAX_BYTES {
            return Err(Arc::from("A component is at most 256 KiB"));
        }
        composition::decode(body).map_err(Arc::<str>::from)?;
        let id = w.action(None, &create_action(&name, body));
        w.set(self.pending, Some((id, "Saved to the Organ")));
        Ok(id)
    }

    /// Deletes a component (its Record).
    pub fn delete(&self, w: &mut World, record: RecordId) {
        let id = w.delete_record(record);
        w.set(self.pending, Some((id, "Deleted")));
        if w.peek(self.open).flatten().is_some_and(|(r, _)| r == record) {
            w.set(self.open, None);
        }
    }

    /// Checks a component's document on a worker and shows what it is.
    pub fn inspect(self: &Rc<Self>, w: &mut World, record: RecordId, body: Arc<str>) {
        w.set(self.open, Some((record, Inspected::Checking)));
        let me = self.clone();
        let bytes = body.len();
        w.job(
            move || {
                let origin = serde_json::from_str::<composition::Document>(&body).ok().and_then(|d| d.composition.origin).map(|o| Arc::<str>::from(format!("agent {} · conversation {}", o.agent, o.thread)));
                composition::decode(&body).map(|c| (c.name.clone(), c.parts.len(), origin)).map_err(Arc::<str>::from)
            },
            move |w: &mut World, r: Result<Checked, Arc<str>>| {
            let still = w.peek(me.open).flatten().is_some_and(|(o, _)| o == record);
            if still {
                let shown = match r {
                    Ok((name, parts, origin)) => Inspected::Ok { name, parts, origin, bytes },
                    Err(e) => Inspected::Rejected(e),
                };
                w.set(me.open, Some((record, shown)));
            }
        },
        );
    }

    /// Asks the Program to add a component to the canvas.
    pub fn add(&self, name: Arc<str>, body: Arc<str>) {
        self.ops.borrow_mut().push(OrganOp::Add { name, body });
    }

    /// Shows package `package` (a catalogue row id) of library item `item`: its manifest is asked
    /// for (a query of the item), replacing the one shown before.
    pub fn show_package(&self, w: &mut World, item: ItemId, package: u64) {
        if let Some((_, old)) = w.peek(self.package).flatten() {
            w.unsubscribe(old);
        }
        let sub = w.own_sub();
        let fields: Vec<_> = MANIFEST_FIELDS.iter().chain(PACKAGE_FIELDS.iter()).filter_map(|f| w.schema.id(f)).collect();
        w.open_query(item, sub, Arc::from(package_query(package)), SubDemand { live: true, window: 0..1, fields: fields.into(), keys_only: false });
        w.set(self.package, Some((package, sub)));
    }

    /// Receives the package shown: only once its manifest — what it asks for — has been shown.
    pub fn receive(&self, w: &mut World) -> Option<MutationId> {
        let (package, sub) = w.peek(self.package).flatten()?;
        manifest(w, sub)?;
        let id = w.action(None, &receive_action(package));
        w.set(self.pending, Some((id, "Received into the Organ: add it to the canvas from the list above")));
        Some(id)
    }
}

/// What a package's manifest says, once it has landed: its name, what it asks for, its licences
/// and its credits (tracked reads).
fn manifest(w: &mut World, sub: SubId) -> Option<[Arc<str>; 4]> {
    let key = *w.sub_keys(sub).first()?;
    let record = w.sub_record(sub, key)?;
    let field = |w: &mut World, name: &str| w.schema.id(name).map(|f| w.cell(record, f).display()).unwrap_or_else(|| Arc::from(""));
    Some([field(w, "name"), field(w, "permissions"), field(w, "licenses"), field(w, "credits")])
}

/// What a package asks for, as the library shows it before receiving.
pub fn asks_for(permissions: &str) -> String {
    let inner = permissions.trim().trim_start_matches('[').trim_end_matches(']').replace('"', "");
    let each: Vec<&str> = inner.split(',').map(str::trim).filter(|p| !p.is_empty()).collect();
    if each.is_empty() { "It asks for no permissions.".to_string() } else { format!("It asks for: {}.", each.join(", ")) }
}

/// A contact's packages: the catalogue, each with Show; the package shown, with what it asks for,
/// its licences and credits, and Receive once that has been shown.
fn packages(w: &mut World, item: ItemId, col: NodeIdx, organ: &Rc<Organ>) {
    // The old "Public Sands and Castles" section, first in the library.
    let heading = w.label(col, LayoutStyle::default(), text(18.0, INK), "Public Sands and Castles");
    w.semantics(heading, Semantics { role: Role::Label, name: Some("packages".into()), ..Default::default() });
    w.label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), text(14.0, INK), "Choose an Organ contact to browse its published packages. Saved and received packages start private. Receiving preserves a package in your library; adding it to the canvas is a separate action.");
    let psub = w.own_sub();
    let fields: Vec<_> = PACKAGE_FIELDS.iter().filter_map(|f| w.schema.id(f)).collect();
    w.open_query(item, psub, Arc::from(PACKAGES), SubDemand { live: true, window: 0..u32::MAX, fields: fields.into(), keys_only: false });
    let list = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
    let o = organ.clone();
    w.effect(move |w| {
        let keys = w.sub_keys(psub);
        if keys.is_empty() {
            w.label(list, LayoutStyle::default(), text(13.0, MUTED), "No packages from contacts.");
            return;
        }
        for key in keys.iter().copied() {
            let Some(record) = w.sub_record(psub, key) else {
                continue;
            };
            let get = |w: &mut World, name: &str| w.schema.id(name).map(|f| w.store.peek(record, f).display()).unwrap_or_else(|| Arc::from(""));
            let (name, author, version, verified) = (get(w, "name"), get(w, "author"), get(w, "version"), get(w, "origin_verified"));
            let r = w.node(list, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0), Visual::NONE);
            let by = if author.is_empty() { String::new() } else { format!(" by {author}") };
            let v = if version.is_empty() { String::new() } else { format!(" · {version}") };
            let checked = if &*verified == "true" { " · origin verified" } else { "" };
            let line = w.label(r, LayoutStyle::default().w(Sizing::Fill(1.0)), text(13.0, INK), &format!("{name}{by}{v}{checked}"));
            w.semantics(line, Semantics { role: Role::Label, name: Some(name.clone()), ..Default::default() });
            let o1 = o.clone();
            button(w, r, "Show", &format!("Show package {name}"), move |w| o1.show_package(w, item, key));
        }
    });
    // The package shown: what it asks for before anything else, then licences and credits.
    let shown = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
    let o = organ.clone();
    w.effect(move |w| {
        let Some((_, sub)) = w.get(o.package) else {
            return;
        };
        let Some([name, permissions, licenses, credits]) = manifest(w, sub) else {
            w.label(shown, LayoutStyle::default(), text(12.0, MUTED), "Loading the package…");
            return;
        };
        let asks = w.label(shown, LayoutStyle::default().w(Sizing::Fill(1.0)), text(13.0, INK), &format!("“{name}”. {}", asks_for(&permissions)));
        w.semantics(asks, Semantics { role: Role::Label, name: Some("asks for".into()), ..Default::default() });
        for (what, v) in [("Licences", licenses), ("Credits", credits)] {
            if !v.trim().is_empty() {
                let l = w.label(shown, LayoutStyle::default().w(Sizing::Fill(1.0)), text(12.0, MUTED), &format!("{what}: {v}"));
                w.semantics(l, Semantics { role: Role::Label, name: Some(what.to_lowercase().into()), ..Default::default() });
            }
        }
        let o1 = o.clone();
        button(w, shown, "Receive", &format!("Receive {name}"), move |w| {
            o1.receive(w);
        });
    });
}

/// Text on the old line height; the library's labels were 14 px and its title 18 px
/// (`custom_castle/library/ui.rs` at `51684cbe`).
fn text(size: f32, colour: u32) -> TextStyle {
    let size = if size >= 15.0 { TITLE } else { LABEL };
    TextStyle { face: 0, size, line_height: 1.2, colour }
}
const TITLE: f32 = 18.0;
const LABEL: f32 = 14.0;

/// The old panel button (14 px in the accent border, padded 8 × 5, 30 high).
fn button(w: &mut World, parent: NodeIdx, label: &str, name: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    crate::parts::named_button(w, parent, label, name, f)
}

/// The library, in the old order (`custom_castle/library/ui.rs` and `packages.rs` at `51684cbe`):
/// "Public Sands and Castles" (a contact's packages, each shown before it is received), then
/// "Organ components" — "Library: Local Organ", what happened last, each component as an old
/// panel button ("Selected: …" once chosen; choosing one inspects it), "No components in this
/// Organ." while there is none, and the row "Add independent local copy", "Delete component" for
/// the chosen one; what the chosen one is.
pub fn organ_tool(def: OrganDef, organ: Rc<Organ>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let sub = def.sub;
        let fields: Vec<_> = ["head", "body"].iter().filter_map(|f| w.schema.id(f)).collect();
        w.open_query(item, sub, Arc::from(QUERY), SubDemand { live: true, window: 0..u32::MAX, fields: fields.into(), keys_only: false });
        let (head, body) = (w.schema.id("head"), w.schema.id("body"));
        // The old panel Sand's frame: the Sand's look, padded 10, 8 between its parts.
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(crate::parts::PANEL_PAD).gap(crate::parts::GAP).clip(), crate::look::card_visual());
        packages(w, item, col, &organ);
        let title = w.label(col, LayoutStyle::default(), text(18.0, INK), "Organ components");
        w.semantics(title, Semantics { role: Role::Label, name: Some("Organ components".into()), ..Default::default() });
        w.label(col, LayoutStyle::default(), text(14.0, INK), "Library: Local Organ");
        // What happened last: the newest save or deletion to its receipt, else the status.
        let o = organ.clone();
        let status = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), text(14.0, INK), move |w| {
            if let Some((id, done)) = w.get(o.pending) {
                match w.receipt(id) {
                    Some(ReceiptState::Pending) | Some(ReceiptState::Journaled) => return Arc::from("Working…"),
                    Some(ReceiptState::Accepted { .. }) => return Arc::from(done),
                    Some(ReceiptState::Refused(why)) => return why,
                    None => {}
                }
            }
            w.get(o.status).unwrap_or_else(|| Arc::from(""))
        });
        w.semantics(status, Semantics { role: Role::Label, live: Some(Live::Polite), ..Default::default() });
        let list = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(crate::parts::GAP), Visual::NONE);
        let o = organ.clone();
        // Buttons made again when the membership or the choice changes; names and bodies read
        // from the cells.
        w.effect(move |w| {
            let keys = w.sub_keys(sub);
            let chosen = w.get(o.open).map(|(r, _)| r);
            if keys.is_empty() {
                w.label(list, LayoutStyle::default(), text(14.0, INK), "No components in this Organ.");
                return;
            }
            let records: Vec<RecordId> = w.store.subs.get(&sub).map(|s| keys.iter().filter_map(|k| s.records.get(k).copied()).collect()).unwrap_or_default();
            for record in records {
                let name = head.map(|f| w.store.peek(record, f).display()).filter(|n| !n.is_empty()).unwrap_or_else(|| Arc::from("Component"));
                let caption = if chosen == Some(record) { format!("Selected: {name}") } else { name.to_string() };
                let o1 = o.clone();
                button(w, list, &caption, &format!("Select {name}"), move |w| {
                    let b = body.map(|f| w.store.peek(record, f).display()).unwrap_or_else(|| Arc::from(""));
                    o1.inspect(w, record, b);
                });
            }
        });
        // The chosen component's controls.
        let controls = w.node(col, NodeKind::Box, LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(crate::parts::ROW_GAP[0], crate::parts::ROW_GAP[1]), Visual::NONE);
        let o = organ.clone();
        button(w, controls, "Add independent local copy", "Add independent local copy", move |w| {
            let Some((record, _)) = w.peek(o.open).flatten() else {
                w.set(o.status, Some(Arc::from("Select a component first")));
                return;
            };
            let b = body.map(|f| w.store.peek(record, f).display()).unwrap_or_else(|| Arc::from(""));
            let n = head.map(|f| w.store.peek(record, f).display()).unwrap_or_else(|| Arc::from(""));
            o.add(n.clone(), b);
            w.set(o.status, Some(Arc::from(format!("Adding “{n}” to the canvas"))));
        });
        let o = organ.clone();
        button(w, controls, "Delete component", "Delete component", move |w| {
            match w.peek(o.open).flatten() {
                Some((record, _)) => o.delete(w, record),
                None => w.set(o.status, Some(Arc::from("Select a component first"))),
            }
        });
        // The chosen component.
        let o = organ.clone();
        let shown = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), text(14.0, INK), move |w| {
            Arc::from(match w.get(o.open) {
                None => String::new(),
                Some((_, Inspected::Checking)) => "Checking…".to_string(),
                Some((_, Inspected::Ok { name, parts, origin, bytes })) => {
                    let from = origin.map(|o| format!(", from {o}")).unwrap_or_default();
                    format!("“{name}”: {parts} parts, {} KB{from}", bytes.div_ceil(1024))
                }
                Some((_, Inspected::Rejected(why))) => format!("This component cannot be shown: {why}"),
            })
        });
        w.semantics(shown, Semantics { role: Role::Label, name: Some("inspected".into()), ..Default::default() });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_create_action_escapes_its_text() {
        let a = create_action("Day \"counter\"", "{\"format\":\"x\"}\n");
        let v: serde_json::Value = serde_json::from_str(&a).expect("valid JSON");
        assert_eq!(v["action"], "create-record");
        assert_eq!(v["kind"], "sand");
        assert_eq!(v["head"], "Day \"counter\"");
        assert_eq!(v["body"], "{\"format\":\"x\"}\n");
    }
}
