//! What every workspace-tools test shares: a headless Content over the stage double, with the screen
//! layer played by the double's one flat view at zoom 1 (1 logical px = 1 device
//! px, origin at the top left), and the Stage's part of the elements' requests played here: popups
//! placed by `lince_controls::screen::place_popup` next to their controls.

#![allow(dead_code, reason = "each test binary uses a different part of the helpers")]

use lince_controls::screen::{self, Request};
use lince_content::bus::{Body, Envelope, FieldCatalogue, Receipt, Row, Snapshot, Value};
use lince_content::harness::{headless_content, StageDouble, Wait};
use lince_content::rows::{NodeIdx, Role};
use lince_content::text::face_from_bytes;
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, Lod};
use lince_content::world::{Builder, World};
use smallvec::SmallVec;
use std::sync::Arc;

pub const LATO: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"));

/// The Program's interim field numbering (`crates/next/src/fields.rs`).
pub const FIELDS: [(&str, u32); 17] = [
    ("head", 1),
    ("body", 2),
    ("quantity", 3),
    ("kind", 4),
    ("slug", 5),
    ("concept", 6),
    ("unit", 7),
    ("place", 8),
    ("organ", 9),
    ("start_date", 10),
    ("due_date", 11),
    ("created_at", 12),
    ("updated_at", 13),
    ("revision", 14),
    ("assertions", 15),
    ("links", 16),
    ("extension", 17),
];

pub fn field(name: &str) -> u32 {
    FIELDS.iter().find(|(n, _)| *n == name).map(|(_, id)| *id).expect("a known field")
}

/// A stage double and the Stage's part of the elements' requests.
pub struct Rig {
    pub d: StageDouble,
    /// Every request the elements made, in order.
    pub requests: Vec<Request>,
    /// The output's usable rectangle (x, y, w, h): the output less a 40 px bar at the top unless
    /// a test says otherwise.
    pub usable: [f32; 4],
    /// Device px per logical px of the output.
    pub scale: f32,
    /// The Stage's edit mode.
    pub edit: bool,
    /// Pinned elements covering a rectangle, and when they show.
    pub covers: Vec<(ItemId, lince_controls::screen::Visible)>,
    /// The installed tools, told of mode changes as `ShellEvent::Mode` tells them.
    pub ws: Option<lince_tools_workspace::Workspace>,
    /// Camera actions the Stage was asked for.
    pub camera: Vec<lince_controls::screen::CameraOp>,
    /// Items shown by request.
    pub shown: Vec<ItemId>,
    /// Modal items, oldest first.
    pub modal: Vec<ItemId>,
    /// Items taking every key first.
    pub capture: Vec<ItemId>,
    /// The item the tutorial highlights.
    pub highlight: Option<ItemId>,
}

impl Rig {
    /// A stage double over one output of `size` logical px, with the field catalogue.
    pub fn new(size: [f32; 2]) -> Rig {
        let mut db = lince_content::text::FontDb::default();
        db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"));
        let (c, block) = headless_content(Arc::new(db)).expect("headless content");
        let mut d = StageDouble::new(c, block, size);
        d.w().schema = FieldCatalogue::new(&FIELDS);
        // Requests left by an earlier test on this thread are not ours.
        let _ = overlay::take();
        Rig { d, requests: Vec::new(), usable: [0.0, 40.0, size[0], size[1] - 40.0], scale: 1.0, edit: false, covers: Vec::new(), ws: None, camera: Vec::new(), shown: Vec::new(), modal: Vec::new(), capture: Vec::new(), highlight: None }
    }

    pub fn w(&mut self) -> &mut World {
        self.d.w()
    }

    /// Declares item `id` built by `b` and places it at `pos` with `size`, Live.
    pub fn item(&mut self, id: ItemId, title: &str, pos: [f32; 2], size: [f32; 2], b: Builder) {
        self.d.w().add_item(id, title, b);
        self.d.place(id, pos, size, Lod::Live);
        self.pump();
    }

    /// Runs Content to rest, playing the Stage's part of every request it made, until nothing
    /// more happens.
    pub fn pump(&mut self) {
        for _ in 0..16 {
            self.d.pump();
            let reqs = overlay::take();
            if reqs.is_empty() {
                break;
            }
            for r in reqs {
                self.apply(&r);
                self.requests.push(r);
            }
        }
    }

    fn apply(&mut self, r: &Request) {
        let out = [0.0, 0.0, self.d.output[0], self.d.output[1]];
        match r {
            Request::Popup { popup, anchor, slot, rect, size, side, .. } => {
                let pos = self.d.items.get(anchor).map_or([0.0, 0.0], |i| i.pos);
                let o = self.d.node_origin(*anchor, *slot);
                let screen = [pos[0] + o[0] + rect[0], pos[1] + o[1] + rect[1], rect[2], rect[3]];
                let p = overlay::place_popup(screen, *size, out, *side);
                self.d.place(*popup, [p[0], p[1]], [p[2], p[3]], Lod::Live);
            }
            Request::PopupSize { popup, size } => {
                if self.d.items.contains_key(popup) {
                    self.d.resize(*popup, *size);
                }
            }
            Request::Close { popup } => {
                self.d.items.remove(popup);
                if self.d.focus == Some(*popup) {
                    self.d.focus = None;
                }
            }
            Request::Cover { item, visible, .. } => {
                self.covers.push((*item, *visible));
                self.show_covers();
            }
            Request::SetEditMode(on) => {
                self.edit = *on;
                if let Some(ws) = self.ws.clone() {
                    ws.set_edit_mode(self.d.w(), *on);
                }
                self.show_covers();
            }
            Request::Camera(op) => self.camera.push(*op),
            Request::Highlight { target } => self.highlight = target.map(|t| t.0),
            Request::CaptureKeys { item, on } => {
                self.capture.retain(|i| i != item);
                if *on {
                    self.capture.push(*item);
                }
            }
            Request::Modal { item, on } => {
                self.modal.retain(|i| i != item);
                if *on {
                    self.modal.push(*item);
                }
            }
            Request::Tooltip { item, anchor, slot, rect, size, anchored } => {
                let pos = self.d.items.get(anchor).map_or([0.0, 0.0], |i| i.pos);
                let o = self.d.node_origin(*anchor, *slot);
                let screen = [pos[0] + o[0] + rect[0], pos[1] + o[1] + rect[1], rect[2], rect[3]];
                let p = lince_tools_workspace::tooltip::place_tooltip(screen, *size, out, *anchored);
                self.d.items.remove(item);
                self.d.place(*item, [p[0], p[1]], [p[2], p[3]], Lod::Live);
            }
            Request::Show { item } => {
                if !self.shown.contains(item) {
                    self.shown.push(*item);
                }
                self.show_covers();
                self.d.focus = Some(*item);
            }
            Request::Dismiss { item } => {
                self.shown.retain(|i| i != item);
                self.show_covers();
                // A dismissed tooltip or popup-like item that covers nothing goes too.
                if !self.covers.iter().any(|(i, _)| i == item) && self.d.items.remove(item).is_some() {
                    self.d.demand(*item, Lod::Hidden);
                }
            }
        }
    }

    /// Seeds the default elements as a new workspace's saved scene would hold them (the Program's
    /// part) and places them as the Stage does: each covers the usable rectangle and shows by its
    /// rule; the tooltip is placed by its own requests.
    pub fn seed(&mut self, ws: &lince_tools_workspace::Workspace) -> Seeded {
        use lince_controls::screen::Visible;
        use lince_tools_workspace::{Kind, Show, Workspace};
        self.ws = Some(ws.clone());
        let defaults = Workspace::defaults();
        let ids: Vec<(Kind, ItemId)> = defaults.iter().map(|d| (d.kind, lince_controls::screen::next_item())).collect();
        let id_of = |k: Kind| ids.iter().find(|(x, _)| *x == k).map(|(_, i)| *i).unwrap_or(0);
        for (d, (_, id)) in defaults.iter().zip(&ids) {
            let kind = match d.kind {
                Kind::Overview { .. } => Kind::Overview { monitor: Some(1) },
                k => k,
            };
            self.d.w().add_item(*id, d.title, ws.builder(kind));
            if d.kind == Kind::Tooltip {
                continue;
            }
            let vis = match d.show {
                Show::Always => Visible::Always,
                Show::EditMode => Visible::EditMode,
                Show::OnRequest => Visible::OnRequest,
                Show::RevealedBy(k, ms) => Visible::Reveal { trigger: id_of(k), hide_ms: ms },
            };
            self.covers.push((*id, vis));
        }
        self.show_covers();
        self.pump();
        Seeded {
            corner: id_of(Kind::CornerMark),
            toolbar: id_of(Kind::Toolbar),
            panel: id_of(Kind::EditPanel),
            palette: id_of(Kind::Palette),
            dialog: id_of(Kind::DeleteDialog),
            tooltip: id_of(Kind::Tooltip),
            tutorial: id_of(Kind::Tutorial),
            overview: id_of(Kind::Overview { monitor: None }),
        }
    }

    /// Places every covering item that should show now over the usable rectangle, and hides the
    /// others (Live demand ends; Content keeps their rows for 2 s).
    fn show_covers(&mut self) {
        use lince_controls::screen::Visible;
        let u = self.usable;
        for (item, vis) in self.covers.clone() {
            let shown = match vis {
                Visible::Always | Visible::Reveal { .. } => true,
                Visible::EditMode => self.edit,
                Visible::OnRequest => self.shown.contains(&item),
            };
            let placed = self.d.items.contains_key(&item);
            if shown && !placed {
                self.d.place(item, [u[0], u[1]], [u[2], u[3]], Lod::Live);
                if self.scale != 1.0 {
                    self.d.send(lince_wire::UiEvent::Configure { item, size_serial: 2, size: [u[2], u[3]], px_per_logical: self.scale });
                    if let Some(it) = self.d.items.get_mut(&item) {
                        it.serial = 2;
                    }
                }
            } else if !shown && placed {
                self.d.demand(item, Lod::Hidden);
                self.d.items.remove(&item);
                if self.d.focus == Some(item) {
                    self.d.focus = None;
                }
            }
        }
    }

    /// The test protocol's `find`, failing the test when the control is not there.
    pub fn find(&self, role: Role, name: &str) -> NodeIdx {
        self.d.find(role, name).unwrap_or_else(|| panic!("no {role:?} named {name:?}"))
    }

    pub fn has(&self, role: Role, name: &str) -> bool {
        self.d.find(role, name).is_some()
    }

    /// Clicks the control by role and name through the hit test, then plays the Stage's part.
    pub fn click(&mut self, role: Role, name: &str) {
        self.d.click(role, name).unwrap_or_else(|e| panic!("click {name:?}: {e}"));
        self.pump();
    }

    /// Clicks row `n` at the centre of its box, through the hit test.
    pub fn click_node(&mut self, n: NodeIdx) {
        let r = self.d.node_rect(n).expect("the row has a box");
        assert!(self.d.click_at([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]), "nothing to press at row {n}");
        self.pump();
    }

    /// Every row with the role and name, oldest first.
    pub fn find_all(&self, role: Role, name: &str) -> Vec<NodeIdx> {
        self.d.c.access.as_ref().map(|a| a.find_all(role, name)).unwrap_or_default()
    }

    /// Replaces a field's text as an assistive technology does (select all, then the text).
    pub fn set_value(&mut self, role: Role, name: &str, text: &str) {
        let n = self.find(role, name);
        let item = self.d.c.w.rows.item[n as usize];
        self.d.send(lince_wire::UiEvent::Access { item, node: lince_wire::NodeRef(n), action: lince_wire::AccessAction::SetValue(text.into()) });
        self.pump();
    }

    /// Gives row `n` the keyboard, as a press on it would.
    pub fn focus(&mut self, n: NodeIdx) {
        let item = self.d.c.w.rows.item[n as usize];
        self.d.focus = Some(item);
        self.d.c.w.set_focus(Some(n));
        self.pump();
    }

    /// The wheel over row `n`, `steps` wheel steps down, through Content's wheel handlers.
    pub fn wheel_on(&mut self, n: NodeIdx, steps: f32) {
        let item = self.d.c.w.rows.item[n as usize];
        let bind_gen = self.d.c.w.rows.ver[n as usize];
        self.d.send(lince_wire::UiEvent::Pointer { seq: 0, source: lince_wire::PointerSource::Mouse, item, node: lince_wire::NodeRef(n), bind_gen, kind: lince_wire::PointerKind::Wheel { delta: [0.0, steps * 24.0], steps: [0.0, steps] }, local: [0.0, 0.0], mods: lince_wire::Mods(0), pen: None, time: 0 });
        self.pump();
    }

    /// The value (text) of the named label or field.
    pub fn value(&self, role: Role, name: &str) -> String {
        let n = self.find(role, name);
        self.d.c.access.as_ref().and_then(|a| a.values.get(&n)).map(|v| v.to_string()).unwrap_or_default()
    }

    /// A key with no modifiers, to the focused item.
    pub fn press(&mut self, ks: u32) {
        self.d.press(ks);
        self.pump();
    }

    pub fn key(&mut self, ks: u32, mods: lince_wire::Mods) {
        self.d.press_key(ks, mods);
        self.pump();
    }

    pub fn tab(&mut self) {
        self.press(keysym::TAB);
    }

    /// Types text through the input method's commit path.
    pub fn text(&mut self, s: &str) {
        self.d.text(s);
        self.pump();
    }

    /// The node with keyboard focus inside native content.
    pub fn focused(&self) -> Option<NodeIdx> {
        self.d.c.w.focus.map(|f| f.1)
    }

    pub fn focused_is(&self, role: Role, name: &str) -> bool {
        self.d.find(role, name).is_some_and(|n| self.focused() == Some(n))
    }

    pub fn wait(&mut self, w: Wait) {
        self.d.wait(w, 8).unwrap_or_else(|e| panic!("{e}"));
    }

    /// Whether the control's text is readable (`05am` §4); prints why not.
    pub fn readable(&mut self, role: Role, name: &str) -> bool {
        let n = self.find(role, name);
        let r = self.d.readable(n);
        if r.verdict.is_err() {
            eprintln!("{name:?} is not readable: {r:?} at {:?}", self.d.node_rect(n));
        }
        r.verdict.is_ok()
    }

    /// The text of the first label under `n` (a dropdown's caption).
    pub fn text_of(&self, n: NodeIdx) -> String {
        self.d.c.w.text_of(n).map(|t| t.to_string()).unwrap_or_default()
    }

    /// Popups open now (placed in the double).
    pub fn popups(&self) -> Vec<ItemId> {
        let mut v: Vec<ItemId> = self.d.items.keys().copied().filter(|i| *i >= overlay::ITEM_BASE).collect();
        v.sort_unstable();
        v
    }

    /// The device box of a placed item.
    pub fn item_box(&self, item: ItemId) -> Option<[f32; 4]> {
        self.d.items.get(&item).map(|i| [i.pos[0], i.pos[1], i.size[0], i.size[1]])
    }
}

/// The default elements' items, once seeded.
#[derive(Clone, Copy, Debug)]
pub struct Seeded {
    pub corner: ItemId,
    pub toolbar: ItemId,
    pub panel: ItemId,
    pub palette: ItemId,
    pub dialog: ItemId,
    pub tooltip: ItemId,
    pub tutorial: ItemId,
    pub overview: ItemId,
}

/// A row of a Record with these named values.
pub fn row(record: u64, values: &[(&str, Value)]) -> Row {
    let mut v: SmallVec<[(u32, Value); 8]> = values.iter().map(|(n, x)| (field(n), x.clone())).collect();
    v.sort_by_key(|x| x.0);
    Row { key: record, record, rev: 1, values: v }
}

/// The backend's first answer to subscription `sub`.
pub fn snapshot(d: &mut StageDouble, sub: u32, rev: u64, rows: Vec<Row>) {
    let keys: Vec<u64> = rows.iter().map(|r| r.key).collect();
    let n = keys.len() as u32;
    d.c.bus.push_back(Envelope { stamp: rev, body: Body::Snapshot(Box::new(Snapshot { sub, rev, total: n, keys: Arc::from(keys), window: 0..n, rows: Arc::from(rows) })) });
}

/// The receipt of mutation `id`: accepted, or refused with `reason`.
pub fn receipt(d: &mut StageDouble, stamp: u64, id: u64, reason: Option<&str>) {
    let result = match reason {
        None => Ok(lince_content::bus::MutationOk { record_rev: stamp, warnings: Vec::new(), created: None }),
        Some(r) => Err(Arc::from(r)),
    };
    d.c.bus.push_back(Envelope { stamp, body: Body::Receipt(Receipt::Mutation { id, result }) });
}

/// The id of the newest field edit Content sent to the backend.
pub fn last_mutation(rig: &Rig) -> u64 {
    rig.d.c.w.store.out.iter().rev().find_map(|r| match r {
        lince_content::bus::Request::Mutate { id, .. } => Some(*id),
        _ => None,
    }).expect("an edit was sent")
}

/// Computations run while Content handles what is queued, to rest.
pub fn runs(rig: &mut Rig) -> u64 {
    let r0 = rig.d.c.w.rt.stats.runs;
    rig.pump();
    rig.d.c.w.rt.stats.runs - r0
}
