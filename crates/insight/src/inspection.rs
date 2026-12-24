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
//! costs nothing.
//!
//! The marks over the canvas itself (IN11–IN28) are drawn by the Stage from what [`marks`] asks
//! (`World::set_overlay`): the inspected element's outline, each wired control's outline with a
//! leader to a label that names its connection, every element's outline with "Groups", every
//! element's wiring with "Events", and the outline of each element that does not show with
//! "Hidden". They are sent when a toggle, the inspected element or edit mode changes. The Stage
//! draws them only behind its gate of unvalidated GPU paths (`World::overlay_drawn`); the panel
//! says so otherwise.

use crate::selection::Selection;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::NodeKind;
use lince_content::rows::{NIL, NodeIdx, Role};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{ItemId, OverlayAt, OverlayShape};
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
const GROUPS: usize = 2;
const EVENTS: usize = 3;
const HIDDEN: usize = 4;

pub const CHOOSE: &str = "Select an element on the canvas to inspect it.";
pub const CHOOSE_HOVER: &str = "Move the pointer over a control of an element to inspect it.";
pub const NO_MARKS: &str = "Outlines and connection lines over the canvas are not available yet.";
/// The most connections listed for one element.
pub const SHOWN: usize = 24;
/// The most connections marked over one canvas ("Events" marks every element's).
pub const MARKED: usize = 192;
/// How far beside its control a connection's label starts, in the element's units: the length of
/// the leader between them.
const LEADER: f32 = 18.0;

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
        State {
            scope,
            selection,
            toggles: RefCell::default(),
            hosts: RefCell::default(),
        }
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
        w.get(self.selection.hovered)
            .filter(|i| w.items.contains_key(i) && !self.hosts.borrow().contains(i))
    }
}

/// One connection of an element's wiring: what it says, and the box of the control it belongs
/// to, in the element's own units from its top-left corner (x, y, width, height; a scroller's
/// offset is the Stage's and is not in it).
#[derive(Clone, Debug, PartialEq)]
pub struct Wire {
    pub text: Arc<str>,
    pub rect: [f32; 4],
}

/// The wiring of `item` (IN21, IN29–IN32): each control with what triggers it, and each tooltip,
/// in tree order, at most `most`. Read from its rows as they are now; nothing runs.
pub fn wires(w: &World, item: ItemId, most: usize) -> Vec<Wire> {
    let mut out: Vec<Wire> = Vec::new();
    let Some(root) = w.items.get(&item).map(|i| i.root).filter(|r| *r != NIL) else {
        return out;
    };
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Some(h) = w.rows.handlers.get(&n) {
            let sem = w.rows.semantics.get(&n);
            let name = || {
                sem.and_then(|s| s.name.clone())
                    .or_else(|| w.text_of(n))
                    .filter(|t| !t.is_empty())
            };
            let (at, b) = (w.pos_in(n, root), w.rows.lbox[n as usize]);
            let rect = [at[0], at[1], b.w, b.h];
            if h.click.is_some() {
                out.push(Wire {
                    text: format!("{} Clicked", name().as_deref().unwrap_or("Button")).into(),
                    rect,
                });
            }
            if h.value.is_some() {
                out.push(Wire {
                    text: Arc::from("Slider changed number"),
                    rect,
                });
            }
            if sem.is_some_and(|s| s.role == Role::TextInput) {
                out.push(Wire {
                    text: format!("{} Text Changed", name().as_deref().unwrap_or("Field")).into(),
                    rect,
                });
            }
            if let Some(tip) = &h.tooltip {
                out.push(Wire {
                    text: format!("Tooltip: {tip}").into(),
                    rect,
                });
            }
        }
        if out.len() >= most {
            out.truncate(most);
            break;
        }
        let at = stack.len();
        stack.extend(w.rows.children(n));
        stack[at..].reverse();
    }
    out
}

/// The wiring of `item` as the panel lists it: each connection's text, at most [`SHOWN`].
pub fn connections(w: &World, item: ItemId) -> Vec<Arc<str>> {
    wires(w, item, SHOWN)
        .into_iter()
        .map(|wire| wire.text)
        .collect()
}

/// The marks of `item`'s wiring (IN14–IN24): each wired control outlined, with a leader to a label
/// beside it that names the connection; several connections of one control are listed under each
/// other. At most `left` connections, which it counts down.
fn wiring_marks(w: &World, item: ItemId, left: &mut usize, shapes: &mut Vec<OverlayShape>) {
    let mut last: Option<[f32; 4]> = None;
    let mut same = 0u32;
    for wire in wires(w, item, (*left).min(SHOWN)) {
        let [x, y, bw, bh] = wire.rect;
        if !(x.is_finite() && y.is_finite() && bw.is_finite() && bh.is_finite()) {
            continue;
        }
        if last == Some(wire.rect) {
            same += 1;
        } else {
            same = 0;
            last = Some(wire.rect);
            let (from, to) = ([x + bw, y + 0.5 * bh], [x + bw + LEADER, y + 0.5 * bh]);
            shapes.push(OverlayShape::Outline {
                item,
                rect: Some(wire.rect),
                colour: look::CONNECTIONS,
            });
            shapes.push(OverlayShape::Line {
                a: OverlayAt::point(item, from),
                b: OverlayAt::point(item, to),
                colour: look::CONNECTIONS,
                arrow: false,
            });
        }
        let at = OverlayAt::point(item, [x + bw + LEADER, y + 0.5 * bh]);
        shapes.push(OverlayShape::Label {
            at,
            offset: [3.0, -8.0 + 15.0 * same as f32],
            text: wire.text,
            colour: INK,
        });
        *left = left.saturating_sub(1);
    }
}

/// The marks over `workspace`'s canvas (IN11–IN28) for the toggles and the inspected element as
/// they are now, tracked as [`State::inspected`] is; the rows are read as they are, untracked.
/// Nothing outside edit mode (IN3). The Stage leaves out a shape whose element is not on that
/// canvas, so "Events" may name every element Content holds.
pub fn marks(w: &mut World, st: &State, workspace: u8) -> Vec<OverlayShape> {
    let t = st.toggles(w, workspace);
    let on = w.get(t);
    let mut shapes = Vec::new();
    if !w.get(st.selection.edit) {
        return shapes;
    }
    let inspected = if on[CLICK] || on[HOVER] {
        st.inspected(w, workspace)
    } else {
        None
    };
    w.untrack(|w| {
        if on[GROUPS] {
            shapes.push(OverlayShape::Outlines {
                colour: look::CONNECTIONS,
                hidden: false,
            });
        }
        if on[HIDDEN] {
            shapes.push(OverlayShape::Outlines {
                colour: look::CONNECTIONS,
                hidden: true,
            });
        }
        let mut left = MARKED;
        if on[EVENTS] {
            let mut items: Vec<ItemId> = w
                .items
                .keys()
                .copied()
                .filter(|i| !st.hosts.borrow().contains(i))
                .collect();
            items.sort_unstable();
            for item in items {
                if left == 0 {
                    break;
                }
                wiring_marks(w, item, &mut left, &mut shapes);
            }
        } else if let Some(item) = inspected {
            wiring_marks(w, item, &mut left, &mut shapes);
        }
        if let Some(item) = inspected {
            shapes.push(OverlayShape::Outline {
                item,
                rect: None,
                colour: look::CONNECTIONS,
            });
        }
    });
    shapes
}

/// Builds the five toggles under `row` for `workspace`'s canvas, and under them what they show.
pub fn toggles(w: &mut World, st: &Rc<State>, row: NodeIdx, workspace: u8) {
    let t = st.toggles(w, workspace);
    let host = w.rows.item[row as usize];
    st.hosts.borrow_mut().push(host);
    let hosts = st.clone();
    w.on_cleanup(move |_| {
        let mut h = hosts.hosts.borrow_mut();
        if let Some(i) = h.iter().position(|i| *i == host) {
            h.swap_remove(i);
        }
    });
    let st2 = st.clone();
    w.effect(move |w| {
        let shapes = marks(w, &st2, workspace);
        w.untrack(|w| w.set_overlay(host, Some(workspace), shapes));
    });
    w.on_cleanup(move |w| w.set_overlay(host, Some(workspace), Vec::new()));
    let col = look::column(w, row, 4.0);
    let line = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(6.0, 4.0),
        Visual::NONE,
    );
    for (k, label) in LABELS.into_iter().enumerate() {
        let b = w.bound_label(
            line,
            LayoutStyle::default().pad(5.0),
            look::text(look::STATUS, look::INK),
            move |w| {
                format!(
                    "{label}: {}",
                    if w.get(t)[k] {
                        look::tr(look::Tr::On)
                    } else {
                        look::tr(look::Tr::Off)
                    }
                )
                .into()
            },
        );
        w.set_visual(
            b,
            Visual {
                fill: look::SURFACE,
                border_colour: look::ACCENT,
                border: look::EDGE,
                radius: look::RADIUS,
                shadow: None,
            },
        );
        look::make_button(w, b, None, move |w| {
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
                    None => lines.push((
                        Arc::from(if on[CLICK] { CHOOSE } else { CHOOSE_HOVER }),
                        false,
                    )),
                    Some(item) => w.untrack(|w| {
                        let title = w
                            .items
                            .get(&item)
                            .map(|i| i.title.clone())
                            .unwrap_or_default();
                        lines.push((
                            format!(
                                "Inspecting: {}",
                                if title.is_empty() { "Element" } else { &*title }
                            )
                            .into(),
                            true,
                        ));
                        lines.extend(connections(w, item).into_iter().map(|c| (c, false)));
                        w.report_operation(item, "inspect a control");
                    }),
                }
            }
            if on.iter().any(|b| *b) && !w.overlay_drawn() {
                lines.push((Arc::from(NO_MARKS), false));
            }
            lines
        },
        |w, parent, (line, head): &(Arc<str>, bool)| {
            look::paragraph(w, parent, SMALL, if *head { INK } else { MUTED }, line)
        },
    );
}
