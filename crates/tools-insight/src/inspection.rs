//! Inspection (IN1–IN46): the five toggles on the edit panel's General page and what they show of
//! the inspected element.
//!
//! Each canvas has its own toggles, off at every start and never saved (IN2). With "Click: on" the
//! element selected on the canvas is the inspected one (IN6, IN35: the Stage's selection is the
//! click's choice, and the keyboard's too); leaving edit mode or turning "Click" off lets it go
//! (IN3, IN7). With "Hover: on" and nothing inspected by click, the element whose control the
//! pointer is over (or the keyboard is on) is inspected while it is (IN5) — as far as Content
//! hears it: the Stage tells of controls with help text, never of the element's bare body; the
//! panel that shows the toggles is never inspected by hovering it (IN6).
//! Its wiring — each control with what triggers it, and its tooltips (IN21, IN29–IN32)
//! — is listed under the toggles, read once when the element or a toggle changes: an idle canvas
//! costs nothing. The marks over the canvas itself (IN11–IN28) need the Stage to draw them and
//! are not built (`PARITY.md`).

use crate::selection::Selection;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{NIL, NodeIdx, Role};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::rows::NodeKind;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look::{self, INK, MUTED, SMALL};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// The toggles, in order (IN1).
pub const LABELS: [&str; 5] = ["Click", "Hover", "Groups", "Events", "Hidden"];
const CLICK: usize = 0;
const HOVER: usize = 1;

pub const CHOOSE: &str = "Select an element on the canvas to inspect it.";
pub const CHOOSE_HOVER: &str = "Move the pointer over a control of an element to inspect it.";
pub const NO_MARKS: &str = "Outlines and connection lines over the canvas are not available yet.";
/// The most connections listed for one element.
pub const SHOWN: usize = 24;

/// What Inspection keeps apart from the panel's rows.
pub struct State {
    scope: ScopeId,
    selection: Rc<Selection>,
    /// Each canvas's toggles, by the Stage's workspace.
    toggles: RefCell<HashMap<u8, Signal<[bool; 5]>>>,
    /// The elements that show the toggles now (the edit panel): hovering them inspects nothing.
    hosts: RefCell<Vec<ItemId>>,
}

impl State {
    pub fn new(scope: ScopeId, selection: Rc<Selection>) -> State {
        State { scope, selection, toggles: RefCell::default(), hosts: RefCell::default() }
    }

    /// The toggles of `workspace`'s canvas: all off the first time they are asked for (IN2).
    pub fn toggles(&self, w: &mut World, workspace: u8) -> Signal<[bool; 5]> {
        if let Some(t) = self.toggles.borrow().get(&workspace) {
            return *t;
        }
        let t = w.within(self.scope, |w| w.signal([false; 5]));
        self.toggles.borrow_mut().insert(workspace, t);
        t
    }

    /// The inspected element of `workspace`'s canvas, tracked, while edit mode is on (IN3): the
    /// selected element with "Click" on (IN6, IN7); else, with "Hover" on, the element whose
    /// control the pointer is over (IN5).
    pub fn inspected(&self, w: &mut World, workspace: u8) -> Option<ItemId> {
        let t = self.toggles(w, workspace);
        let on = w.get(t);
        if !w.get(self.selection.edit) {
            return None;
        }
        if on[CLICK]
            && let Some(item) = self.selection.first(w)
        {
            return Some(item);
        }
        if !on[HOVER] {
            return None;
        }
        w.get(self.selection.hovered).filter(|i| w.items.contains_key(i) && !self.hosts.borrow().contains(i))
    }
}

/// The wiring of `item` (IN21, IN29–IN32): each control with what triggers it, and each tooltip,
/// in tree order, at most [`SHOWN`]. Read from its rows as they are now; nothing runs.
pub fn connections(w: &World, item: ItemId) -> Vec<Arc<str>> {
    let mut out: Vec<Arc<str>> = Vec::new();
    let Some(root) = w.items.get(&item).map(|i| i.root).filter(|r| *r != NIL) else { return out };
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Some(h) = w.rows.handlers.get(&n) {
            let sem = w.rows.semantics.get(&n);
            let name = || sem.and_then(|s| s.name.clone()).or_else(|| w.text_of(n)).filter(|t| !t.is_empty());
            if h.click.is_some() {
                out.push(format!("{} Clicked", name().as_deref().unwrap_or("Button")).into());
            }
            if h.value.is_some() {
                out.push(Arc::from("Slider changed number"));
            }
            if sem.is_some_and(|s| s.role == Role::TextInput) {
                out.push(format!("{} Text Changed", name().as_deref().unwrap_or("Field")).into());
            }
            if let Some(tip) = &h.tooltip {
                out.push(format!("Tooltip: {tip}").into());
            }
        }
        if out.len() >= SHOWN {
            out.truncate(SHOWN);
            break;
        }
        let at = stack.len();
        stack.extend(w.rows.children(n));
        stack[at..].reverse();
    }
    out
}

/// Builds the five toggles under `row` for `workspace`'s canvas, and under them what they show.
pub fn toggles(w: &mut World, st: &Rc<State>, row: NodeIdx, workspace: u8) {
    let t = st.toggles(w, workspace);
    // The element these toggles are shown in is never inspected by hovering it (IN6); it is
    // forgotten when these rows go.
    let host = w.rows.item[row as usize];
    st.hosts.borrow_mut().push(host);
    let hosts = st.clone();
    w.on_cleanup(move |_| {
        let mut h = hosts.hosts.borrow_mut();
        if let Some(i) = h.iter().position(|i| *i == host) {
            h.swap_remove(i);
        }
    });
    let col = look::column(w, row, 4.0);
    let line = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
    for (k, label) in LABELS.into_iter().enumerate() {
        look::toggle(w, line, move |w| format!("{label}: {}", if w.get(t)[k] { "on" } else { "off" }).into(), move |w| {
            let mut now = w.untrack(|w| w.get(t));
            now[k] = !now[k];
            w.set(t, now);
        });
    }
    let st1 = st.clone();
    let shown = look::column(w, col, 2.0);
    look::keyed(
        w,
        shown,
        move |w| {
            let on = w.get(t);
            let mut lines: Vec<(Arc<str>, bool)> = Vec::new();
            if !w.get(st1.selection.edit) {
                return lines;
            }
            if on[CLICK] || on[HOVER] {
                match st1.inspected(w, workspace) {
                    None => lines.push((Arc::from(if on[CLICK] { CHOOSE } else { CHOOSE_HOVER }), false)),
                    Some(item) => w.untrack(|w| {
                        let title = w.items.get(&item).map(|i| i.title.clone()).unwrap_or_default();
                        lines.push((format!("Inspecting: {}", if title.is_empty() { "Element" } else { &*title }).into(), true));
                        lines.extend(connections(w, item).into_iter().map(|c| (c, false)));
                        // The tutorial's name for it (`World::report_operation`).
                        w.report_operation(item, "inspect a control");
                    }),
                }
            }
            if on[HOVER + 1..].iter().any(|b| *b) {
                lines.push((Arc::from(NO_MARKS), false));
            }
            lines
        },
        |w, parent, (line, head): &(Arc<str>, bool)| look::paragraph(w, parent, SMALL, if *head { INK } else { MUTED }, line),
    );
}
