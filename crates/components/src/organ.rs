//! The Organ component library (CC13 of `PARITY-compositions.md`): the components saved in this
//! Organ, Records of kind Sand whose body is a composition document (`composition::FORMAT`).
//!
//! The library lists them through a query of its own (the Backend answers
//! `{"source":"record","where":[{"kind_eq":"sand"}]}` with a watch), inspects one (its document
//! checked on a worker: name, parts, origin), deletes one (an ordinary Record deletion), saves a
//! composition into the Organ (an allowlisted `create-record` action of kind Sand, checked here
//! first, CC17) and asks the Program to add one to the canvas as a composition item — a separate
//! step, as the product's. A contact's published packages (list, inspect, receive with licence
//! and credits) come as the Backend's `SandPackage` operations land.

use crate::composition::{self, MAX_BYTES};
use lince_content::bus::{MutationId, RecordId, SubDemand, SubId};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{Action, Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::store::ReceiptState;
use lince_content::style::{rgba, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The query of the Organ's own components (bodies can be large: the field mask names three).
pub const QUERY: &str = r#"{"source":"record","where":[{"kind_eq":"sand"}],"fields":["uid","head","body"]}"#;

const INK: u32 = rgba(30, 32, 38, 255);
const MUTED: u32 = rgba(100, 104, 112, 255);
const PANEL: u32 = rgba(248, 248, 250, 255);
const BUTTON: u32 = rgba(232, 234, 240, 255);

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
    /// The newest save or deletion, followed to its receipt.
    pub pending: Signal<Option<(MutationId, &'static str)>>,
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
        let o = w.within(root, |w| Organ { status: w.signal(None), open: w.signal(None), pending: w.signal(None), ops: RefCell::new(Vec::new()) });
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
}

fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle { face: 0, size, line_height: 1.3, colour }
}

fn button(w: &mut World, parent: NodeIdx, label: &str, name: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let b = w.node(parent, NodeKind::Box, LayoutStyle::row().pad(6.0), Visual { fill: BUTTON, radius: 4.0, ..Visual::NONE });
    w.label(b, LayoutStyle::default(), text(13.0, INK), label);
    w.semantics(b, Semantics { role: Role::Button, name: Some(Arc::from(name)), ..Default::default() });
    w.on_click(b, Action::Fn(Rc::new(move |w: &mut World, _| f(w))));
    b
}

/// The library: the Organ's components, each with Inspect, Add to the canvas and Delete; what an
/// inspected one is; what happened last.
pub fn organ_tool(def: OrganDef, organ: Rc<Organ>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let sub = def.sub;
        let fields: Vec<_> = ["head", "body"].iter().filter_map(|f| w.schema.id(f)).collect();
        w.open_query(item, sub, Arc::from(QUERY), SubDemand { live: true, window: 0..u32::MAX, fields: fields.into(), keys_only: false });
        let (head, body) = (w.schema.id("head"), w.schema.id("body"));
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(12.0).gap(8.0), Visual { fill: PANEL, radius: 6.0, ..Visual::NONE });
        let title = w.label(col, LayoutStyle::default(), text(16.0, INK), "Organ components");
        w.semantics(title, Semantics { role: Role::Label, name: Some("Organ components".into()), ..Default::default() });
        let list = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
        let o = organ.clone();
        // Rows made again when the membership changes; names and bodies read from the cells.
        w.effect(move |w| {
            let keys = w.sub_keys(sub);
            if keys.is_empty() {
                w.label(list, LayoutStyle::default(), text(13.0, MUTED), "No components in this Organ yet.");
                return;
            }
            let records: Vec<RecordId> = w.store.subs.get(&sub).map(|s| keys.iter().filter_map(|k| s.records.get(k).copied()).collect()).unwrap_or_default();
            for record in records {
                let r = w.node(list, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0), Visual::NONE);
                let name = head.map(|f| w.store.peek(record, f).display()).unwrap_or_else(|| Arc::from(""));
                let label = w.bound_label(r, LayoutStyle::default().w(Sizing::Fill(1.0)), text(13.0, INK), move |w| head.map(|f| w.cell(record, f).display()).unwrap_or_else(|| Arc::from("")));
                w.semantics(label, Semantics { role: Role::Label, name: Some(name.clone()), ..Default::default() });
                let o1 = o.clone();
                button(w, r, "Inspect", &format!("Inspect {name}"), move |w| {
                    let b = body.map(|f| w.store.peek(record, f).display()).unwrap_or_else(|| Arc::from(""));
                    o1.inspect(w, record, b);
                });
                let o2 = o.clone();
                button(w, r, "Add to the canvas", &format!("Add {name}"), move |w| {
                    let b = body.map(|f| w.store.peek(record, f).display()).unwrap_or_else(|| Arc::from(""));
                    let n = head.map(|f| w.store.peek(record, f).display()).unwrap_or_else(|| Arc::from(""));
                    o2.add(n.clone(), b);
                    w.set(o2.status, Some(Arc::from(format!("Adding “{n}” to the canvas"))));
                });
                let o3 = o.clone();
                button(w, r, "Delete", &format!("Delete {name}"), move |w| o3.delete(w, record));
            }
        });
        // The inspected component.
        let o = organ.clone();
        let shown = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), text(12.0, MUTED), move |w| {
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
        // What happened last: the newest save or deletion to its receipt, else the status.
        let o = organ.clone();
        let status = w.bound_label(col, LayoutStyle::default(), text(12.0, MUTED), move |w| {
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
