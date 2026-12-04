//! What every workspace-components test shares: a headless Content over the stage double, with the screen
//! layer played by the double's one flat view at zoom 1 (1 logical px = 1 device
//! px, origin at the top left), and the Stage's part of the elements' requests played here: popups
//! placed by `lince_controls::screen::place_popup` next to their controls.

#![allow(
    dead_code,
    reason = "each test binary uses a different part of the helpers"
)]

use lince_content::bus::{Body, Envelope, FieldCatalogue, Receipt, Row, Snapshot, Value};
use lince_content::harness::{StageDouble, Wait, headless_content};
use lince_content::rows::{NodeIdx, Role};
use lince_content::text::face_from_bytes;
use lince_content::text::keys::keysym;
use lince_content::vocab::Visible;
use lince_content::vocab::{ItemId, Lod};
use lince_content::world::{Builder, World};
use lince_wire::ShellRequest;
use smallvec::SmallVec;
use std::sync::Arc;

pub const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

/// The Program's interim field numbering (`crates/interface/src/fields.rs`).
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
    FIELDS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, id)| *id)
        .expect("a known field")
}

/// A stage double and the Stage's part of the elements' requests.
pub struct Rig {
    pub d: StageDouble,
    /// The output's usable rectangle (x, y, w, h): the output less a 40 px bar at the top unless
    /// a test says otherwise.
    pub usable: [f32; 4],
    /// Device px per logical px of the output.
    pub scale: f32,
    /// The Stage's edit mode.
    pub edit: bool,
    /// Pinned elements covering a rectangle, and when they show.
    pub covers: Vec<(ItemId, Cover)>,
    /// The installed components, told of mode changes as `ShellEvent::Mode` tells them.
    pub ws: Option<lince_workspace::Workspace>,
    /// Camera actions the Stage was asked for.
    pub camera: Vec<lince_content::vocab::CameraOp>,
    /// Items shown by request.
    pub shown: Vec<ItemId>,
    /// Pinned elements covering the whole output rather than the usable rectangle.
    pub output_cover: Vec<ItemId>,
    /// Elements pinned to the screen.
    pub pins: Vec<Pin>,
    /// Modal items, oldest first.
    pub modal: Vec<ItemId>,
    /// Items taking every key first.
    pub capture: Vec<ItemId>,
    /// The item the tutorial highlights.
    pub highlight: Option<ItemId>,
    /// The Stage's selection, in the order it was made (`select`), and its program windows
    /// (`select_with`, stage DS-48).
    pub selection: Vec<ItemId>,
    pub selection_windows: Vec<lince_wire::WindowId>,
    /// The program windows Content asked the Stage to close (`ShellRequest::CloseWindows`).
    pub closed_windows: Vec<lince_wire::WindowId>,
    /// The tooltip shown, the control it names (item, node) and whether it is anchored, as the
    /// Stage holds them.
    pub tip: Option<(ItemId, ItemId, u32, bool)>,
    /// The Stage commands Content ran (`World::stage_command`).
    pub commands: Vec<u32>,
    /// Open file-picker sessions (stage DS-42): (picker, requester).
    pub sessions: Vec<(ItemId, ItemId)>,
    /// What pickers handed the Stage (`FilePicked`), in order.
    pub picked: Vec<(ItemId, Vec<std::path::PathBuf>)>,
    /// The picker sessions that closed (`FilePickerClosed`), in order.
    pub picker_closed: Vec<ItemId>,
    /// The tutorial's cut-out the Stage was last asked for (`ShellRequest::Highlight`).
    pub cut_out: Option<(ItemId, u32, [f32; 4])>,
    /// `ShellRequest::HideTooltip` requests.
    pub tips_hidden: u32,
    /// The tutorial's gate the Stage holds (`ShellRequest::Gate`, stage DS-52), and how many
    /// times it was sent.
    pub gate: Option<Vec<(ItemId, Option<lince_wire::NodeRef>)>>,
    pub gates_sent: u32,
    /// Elements Content declared (`ShellRequest::Declare`): item and workspace, in order.
    pub declares: Vec<(ItemId, u8)>,
    /// Pins Content asked for (`ShellRequest::Pin`), in order.
    pub pin_requests: Vec<(ItemId, Option<lince_content::vocab::ScreenPin>)>,
    /// The live previews the Stage holds (`ShellRequest::Preview`, stage DS-76), by element and
    /// key: the slot, the box in its space, the clip and the workspace.
    pub previews: std::collections::BTreeMap<(ItemId, u32), Preview>,
    /// Stacking layers Content asked for (`ShellRequest::Layer`), in order.
    pub layers: Vec<(ItemId, u8)>,
    /// Elements pinned to program windows (`ShellRequest::PinToWindow`, stage DS-74): element,
    /// window, anchor and offset, in order.
    pub window_pins: Vec<(ItemId, lince_wire::WindowId, [f32; 2], [f32; 2])>,
    /// Drags onto live previews Content asked the Stage to take (`ShellRequest::PreviewDrag`,
    /// stage DS-81): element, control, the element carried and the follower, in order.
    pub preview_drags: Vec<(ItemId, u32, ItemId, Option<ItemId>)>,
    /// The bands the Stage keeps for tab strips (`ShellRequest::TabStrip`, stage DS-87): element,
    /// group and height, in order.
    pub tab_strips: Vec<(ItemId, u32, f32)>,
    /// Each compact group's tile on the rig's output (x, y, width), set with `resize_tile`; a
    /// strip is placed in a band at its top. A group without one has [`TILE`].
    pub tiles: std::collections::BTreeMap<u32, [f32; 3]>,
    /// What Content asked the Stage to show (`ShellRequest::Activate`, stage DS-89), in order.
    pub activated: Vec<lince_wire::Placed>,
}

/// The tile of a compact group the rig was told nothing about (x, y, width).
pub const TILE: [f32; 3] = [100.0, 100.0, 400.0];

impl Rig {
    /// A stage double over one output of `size` logical px, with the field catalogue.
    pub fn new(size: [f32; 2]) -> Rig {
        let mut db = lince_content::text::FontDb::default();
        db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"));
        let (c, block) = headless_content(Arc::new(db)).expect("headless content");
        let mut d = StageDouble::new(c, block, size);
        d.w().schema = FieldCatalogue::new(&FIELDS);
        Rig {
            d,
            usable: [0.0, 40.0, size[0], size[1] - 40.0],
            scale: 1.0,
            edit: false,
            covers: Vec::new(),
            ws: None,
            camera: Vec::new(),
            shown: Vec::new(),
            output_cover: Vec::new(),
            pins: Vec::new(),
            modal: Vec::new(),
            capture: Vec::new(),
            highlight: None,
            selection: Vec::new(),
            selection_windows: Vec::new(),
            closed_windows: Vec::new(),
            tip: None,
            commands: Vec::new(),
            sessions: Vec::new(),
            picked: Vec::new(),
            picker_closed: Vec::new(),
            cut_out: None,
            tips_hidden: 0,
            gate: None,
            gates_sent: 0,
            declares: Vec::new(),
            pin_requests: Vec::new(),
            previews: Default::default(),
            layers: Vec::new(),
            window_pins: Vec::new(),
            preview_drags: Vec::new(),
            tab_strips: Vec::new(),
            tiles: Default::default(),
            activated: Vec::new(),
        }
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
            let shell: Vec<ShellRequest> = std::mem::take(&mut self.d.shell);
            if shell.is_empty() {
                break;
            }
            for r in shell {
                self.apply(r);
            }
        }
    }

    /// The Stage's side of one request.
    fn apply(&mut self, r: ShellRequest) {
        let out = [0.0, 0.0, self.d.output[0], self.d.output[1]];
        match r {
            ShellRequest::Popup {
                popup,
                anchor,
                slot,
                rect,
                size,
                side,
                ..
            } => {
                let pos = self.d.items.get(&anchor).map_or([0.0, 0.0], |i| i.pos);
                let o = self.d.node_origin(anchor, slot);
                let screen = [
                    pos[0] + o[0] + rect[0],
                    pos[1] + o[1] + rect[1],
                    rect[2],
                    rect[3],
                ];
                let p = lince_controls::screen::place_popup(screen, size, out, side);
                self.put(popup, p);
            }
            ShellRequest::ClosePopup { popup } => self.hide(popup),
            ShellRequest::CloseWindows { windows } => self.closed_windows.extend(windows),
            ShellRequest::Tooltip {
                item,
                anchor,
                node,
                slot,
                rect,
                size,
                anchored,
            } => {
                let pos = self.d.items.get(&anchor).map_or([0.0, 0.0], |i| i.pos);
                let o = self.d.node_origin(anchor, slot);
                let screen = [
                    pos[0] + o[0] + rect[0],
                    pos[1] + o[1] + rect[1],
                    rect[2],
                    rect[3],
                ];
                let p = lince_wire::screen::place_tooltip(screen, size, out, anchored);
                self.put(item, p);
                self.tip = Some((item, anchor, node.0, anchored));
            }
            ShellRequest::Command { command } => {
                self.commands.push(command);
                if command == lince_content::vocab::command::DELETE_SELECTION
                    && !(self.selection.is_empty() && self.selection_windows.is_empty())
                {
                    self.d.send(lince_wire::UiEvent::DeleteRequest {
                        items: self.selection.clone(),
                        windows: self.selection_windows.clone(),
                    });
                }
            }
            ShellRequest::Visible { item, visible } => {
                self.shown.retain(|i| *i != item);
                if visible == Visible::Shown(true) {
                    self.shown.push(item);
                    self.d.focus = Some(item);
                }
                if visible == Visible::Shown(false) && !self.covers.iter().any(|(i, _)| *i == item)
                {
                    self.hide(item);
                    if self.tip.is_some_and(|t| t.0 == item) {
                        self.tip = None;
                    }
                }
                self.show_covers();
            }
            ShellRequest::Dismiss { item } => {
                self.shown.retain(|i| *i != item);
                if !self.covers.iter().any(|(i, _)| *i == item) {
                    self.hide(item);
                }
                self.show_covers();
            }
            ShellRequest::FilePicker {
                picker, requester, ..
            } => {
                self.sessions.retain(|s| s.0 != picker);
                self.sessions.push((picker, requester));
                self.put(picker, out);
                self.modal.retain(|i| *i != picker);
                self.modal.push(picker);
                self.d.focus = Some(picker);
            }
            ShellRequest::FilePicked { picker, paths } => self.picked.push((picker, paths)),
            ShellRequest::FilePickerClosed { picker } => {
                self.sessions.retain(|s| s.0 != picker);
                self.modal.retain(|i| *i != picker);
                self.picker_closed.push(picker);
            }
            ShellRequest::Highlight { target } => {
                self.cut_out = target;
                self.highlight = target.map(|t| t.0);
            }
            ShellRequest::Gate { allow } => {
                self.gate = allow;
                self.gates_sent += 1;
            }
            ShellRequest::HideTooltip => {
                self.tips_hidden += 1;
                if let Some((tip, _, _, _)) = self.tip.take() {
                    self.hide(tip);
                }
            }
            ShellRequest::SetEditMode(on) => {
                self.edit = on;
                self.d.send(lince_wire::UiEvent::Mode { edit: on });
                self.show_covers();
            }
            ShellRequest::Modal { item, on } => {
                self.modal.retain(|i| *i != item);
                if on {
                    self.modal.push(item);
                }
            }
            ShellRequest::Camera { op, .. } => self.camera.push(op),
            ShellRequest::Declare {
                item, workspace, ..
            } => self.declares.push((item, workspace)),
            ShellRequest::Fill {
                item,
                fill: Some(rect),
            } if !self.covers.iter().any(|(i, _)| *i == item) => {
                self.covers.push((item, Cover::OnRequest));
                if rect == lince_content::vocab::CoverRect::Output {
                    self.output_cover.push(item);
                }
                self.show_covers();
            }
            ShellRequest::Layer { item, layer } => self.layers.push((item, layer)),
            ShellRequest::PinToWindow {
                item,
                window,
                anchor,
                offset,
            } => {
                self.window_pins.push((item, window, anchor, offset));
                let size = self.d.items.get(&item).map_or([420.0, 76.0], |i| {
                    if i.size[0] > 0.0 {
                        i.size
                    } else {
                        [420.0, 76.0]
                    }
                });
                let top = [
                    440.0 * (window % 2) as f32 + 220.0,
                    120.0 + 100.0 * (window / 2) as f32,
                ];
                let r = [
                    top[0] - anchor[0] * size[0] + offset[0],
                    top[1] - anchor[1] * size[1] + offset[1],
                    size[0],
                    size[1],
                ];
                self.put(item, r);
            }
            ShellRequest::Preview {
                item,
                key,
                slot,
                rect,
                clip,
                workspace,
            } => match workspace {
                Some(ws) => {
                    self.previews.insert((item, key), (slot, rect, clip, ws));
                }
                None => {
                    self.previews.remove(&(item, key));
                }
            },
            ShellRequest::Pin { item, pin } => self.pin_requests.push((item, pin)),
            ShellRequest::TabStrip {
                item,
                group,
                height,
            } => {
                self.tab_strips.retain(|t| t.0 != item && t.1 != group);
                self.tab_strips.push((item, group, height));
                let [x, y, width] = self.tiles.get(&group).copied().unwrap_or(TILE);
                self.put(item, [x, y, width, height]);
            }
            ShellRequest::Activate { target } => self.activated.push(target),
            ShellRequest::PreviewDrag {
                item,
                node,
                carry,
                follower,
            } => self.preview_drags.push((item, node.0, carry, follower)),
            ShellRequest::CaptureKeys { item, on } => {
                self.capture.retain(|i| *i != item);
                if on {
                    self.capture.push(item);
                }
            }
            _ => {}
        }
    }

    /// Places `item` at `r` (x, y, w, h), keeping what the Stage already holds for it (its chunks
    /// and hit maps, which may have arrived before the placement).
    fn put(&mut self, item: ItemId, r: [f32; 4]) {
        let known = self.d.items.get(&item).map(|i| (i.size, i.serial));
        match known {
            Some((size, serial)) => {
                if let Some(it) = self.d.items.get_mut(&item) {
                    it.pos = [r[0], r[1]];
                    it.level = Lod::Live;
                }
                if size != [r[2], r[3]] {
                    let serial = serial + 1;
                    if let Some(it) = self.d.items.get_mut(&item) {
                        it.size = [r[2], r[3]];
                        it.serial = serial;
                    }
                    self.d.send(lince_wire::UiEvent::Configure {
                        item,
                        size_serial: serial,
                        size: [r[2], r[3]],
                        px_per_logical: 1.0,
                    });
                }
                self.d.demand(item, Lod::Live);
            }
            None => self.d.place(item, [r[0], r[1]], [r[2], r[3]], Lod::Live),
        }
    }

    fn hide(&mut self, item: ItemId) {
        if self.d.items.remove(&item).is_some() {
            self.d.demand(item, Lod::Hidden);
        }
        if self.d.focus == Some(item) {
            self.d.focus = None;
        }
    }

    /// Seeds the default elements as a new workspace's saved scene would hold them (the Program's
    /// part) and places them as the Stage does: each covers the usable rectangle and shows by its
    /// rule; the tooltip is placed by its own requests.
    pub fn seed(&mut self, ws: &lince_workspace::Workspace) -> Seeded {
        use lince_workspace::{Kind, Show, Workspace};
        self.ws = Some(ws.clone());
        let defaults = Workspace::defaults();
        let ids: Vec<(Kind, ItemId)> = defaults
            .iter()
            .map(|d| (d.kind, lince_controls::screen::next_item()))
            .collect();
        let id_of = |k: Kind| {
            ids.iter()
                .find(|(x, _)| *x == k)
                .map(|(_, i)| *i)
                .unwrap_or(0)
        };
        for (d, (_, id)) in defaults.iter().zip(&ids) {
            let kind = match d.kind {
                Kind::Overview { .. } => Kind::Overview { monitor: Some(1) },
                k => k,
            };
            ws.declare(self.d.w(), *id, kind, d.title, 0);
            let placement = d.placement;
            if placement == lince_workspace::Placement::Popup {
                continue;
            }
            let vis = match d.show {
                Show::Always | Show::RevealedBy(..) => Cover::Always,
                Show::EditMode => Cover::EditMode,
                Show::OnRequest => Cover::OnRequest,
            };
            self.covers.push((*id, vis));
            match placement {
                lince_workspace::Placement::Fill(lince_content::vocab::CoverRect::Output) => {
                    self.output_cover.push(*id)
                }
                lince_workspace::Placement::Pin { pin, size } => self.pins.push((*id, pin, size)),
                _ => {}
            }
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
        let u = self.usable;
        for (item, vis) in self.covers.clone() {
            let shown = match vis {
                Cover::Always => true,
                Cover::EditMode => self.edit,
                Cover::OnRequest => self.shown.contains(&item),
            };
            let placed = self.d.items.contains_key(&item);
            let hidden = self.d.items.get(&item).is_some_and(|i| i.pos[0] < -1e5);
            let r = if self.output_cover.contains(&item) {
                [0.0, 0.0, self.d.output[0], self.d.output[1]]
            } else if let Some(&(_, pin, size)) = self.pins.iter().find(|p| p.0 == item) {
                let r = pin.place(size, u);
                let (w, h) = (r[2].min(u[2]), r[3].min(u[3]));
                [
                    r[0].clamp(u[0], u[0] + u[2] - w),
                    r[1].clamp(u[1], u[1] + u[3] - h),
                    w,
                    h,
                ]
            } else {
                u
            };
            let unplaced = self
                .d
                .items
                .get(&item)
                .is_some_and(|i| i.size == [0.0, 0.0]);
            if shown && (hidden || unplaced || !placed) {
                if self.d.items.contains_key(&item) {
                    if let Some(it) = self.d.items.get_mut(&item) {
                        it.pos = [-1.0, -1.0];
                    }
                    self.put(item, r);
                } else {
                    self.d.place(item, [r[0], r[1]], [r[2], r[3]], Lod::Live);
                }
                if self.scale != 1.0 {
                    self.d.send(lince_wire::UiEvent::Configure {
                        item,
                        size_serial: 2,
                        size: [r[2], r[3]],
                        px_per_logical: self.scale,
                    });
                    if let Some(it) = self.d.items.get_mut(&item) {
                        it.serial = 2;
                    }
                }
            } else if !shown && placed && !hidden {
                if let Some(it) = self.d.items.get_mut(&item) {
                    it.pos = [-1e6, -1e6];
                }
                self.d.demand(item, Lod::Hidden);
                if self.d.focus == Some(item) {
                    self.d.focus = None;
                }
            }
        }
    }

    /// The test protocol's `find`, failing the test when the control is not there.
    pub fn find(&self, role: Role, name: &str) -> NodeIdx {
        self.d
            .find(role, name)
            .unwrap_or_else(|| panic!("no {role:?} named {name:?}"))
    }

    pub fn has(&self, role: Role, name: &str) -> bool {
        self.d.find(role, name).is_some()
    }

    /// Clicks the control by role and name through the hit test, then plays the Stage's part.
    pub fn click(&mut self, role: Role, name: &str) {
        if let Err(e) = self.d.click(role, name) {
            let n = self.d.find(role, name);
            let r = n.and_then(|n| self.d.node_rect(n));
            let item = n.map(|n| self.d.c.w.rows.item[n as usize]);
            let at = r.map(|r| [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]);
            let hit = at.and_then(|p| self.d.hit(p)).map(|h| (h.0, h.1));
            let boxes: Vec<_> = self
                .d
                .items
                .iter()
                .filter(|(_, i)| i.pos[0] > -1e5)
                .map(|(id, i)| (*id, i.pos, i.size))
                .collect();
            let what = hit.map(|(_, t)| {
                (
                    self.d.c.w.rows.kind[t.0 as usize],
                    self.d.c.w.text_of(t.0),
                    self.d
                        .c
                        .w
                        .rows
                        .semantics
                        .get(&t.0)
                        .map(|s| (s.role, s.name.clone())),
                )
            });
            panic!(
                "click {name:?}: {e}; control {n:?} of item {item:?} at {r:?}; hit {hit:?} = {what:?}; items {boxes:?}"
            );
        }
        self.pump();
    }

    /// A press and release of `clicks` clicks (2: a double click) at the centre of row `n`,
    /// through the hit test.
    pub fn click_n(&mut self, n: NodeIdx, clicks: u8) {
        let r = self.d.node_rect(n).expect("the row has a box");
        let (item, node, bind_gen, local, _) = self
            .d
            .hit([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5])
            .expect("something to press");
        self.d.focus = Some(item);
        let ev = |kind| lince_wire::UiEvent::Pointer {
            seq: 0,
            source: lince_wire::PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind,
            local,
            mods: lince_wire::Mods(0),
            pen: None,
            time: 0,
        };
        self.d.send(ev(lince_wire::PointerKind::Press {
            button: lince_wire::button::LEFT,
            clicks,
        }));
        self.d.send(ev(lince_wire::PointerKind::Release {
            button: lince_wire::button::LEFT,
        }));
        self.pump();
    }

    /// Clicks row `n` at the centre of its box, through the hit test.
    pub fn click_node(&mut self, n: NodeIdx) {
        let r = self.d.node_rect(n).expect("the row has a box");
        assert!(
            self.d.click_at([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]),
            "nothing to press at row {n}"
        );
        self.pump();
    }

    /// Every row with the role and name, oldest first.
    pub fn find_all(&self, role: Role, name: &str) -> Vec<NodeIdx> {
        self.d
            .c
            .access
            .as_ref()
            .map(|a| a.find_all(role, name))
            .unwrap_or_default()
    }

    /// Replaces a field's text as an assistive technology does (select all, then the text).
    pub fn set_value(&mut self, role: Role, name: &str, text: &str) {
        let n = self.find(role, name);
        let item = self.d.c.w.rows.item[n as usize];
        self.d.send(lince_wire::UiEvent::Access {
            item,
            node: lince_wire::NodeRef(n),
            action: lince_wire::AccessAction::SetValue(text.into()),
        });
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
        self.d.send(lince_wire::UiEvent::Pointer {
            seq: 0,
            source: lince_wire::PointerSource::Mouse,
            item,
            node: lince_wire::NodeRef(n),
            bind_gen,
            kind: lince_wire::PointerKind::Wheel {
                delta: [0.0, steps * 24.0],
                steps: [0.0, steps],
            },
            local: [0.0, 0.0],
            mods: lince_wire::Mods(0),
            pen: None,
            time: 0,
        });
        self.pump();
    }

    /// The value (text) of the named label or field.
    pub fn value(&self, role: Role, name: &str) -> String {
        let n = self.find(role, name);
        self.d
            .c
            .access
            .as_ref()
            .and_then(|a| a.values.get(&n))
            .map(|v| v.to_string())
            .unwrap_or_default()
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
        self.d
            .find(role, name)
            .is_some_and(|n| self.focused() == Some(n))
    }

    pub fn wait(&mut self, w: Wait) {
        self.d.wait(w, 8).unwrap_or_else(|e| panic!("{e}"));
    }

    /// Whether the control's text is readable (`05am` §4); prints why not.
    pub fn readable(&mut self, role: Role, name: &str) -> bool {
        let n = self.find(role, name);
        let r = self.d.readable(n);
        if r.verdict.is_err() {
            eprintln!(
                "{name:?} is not readable: {r:?} at {:?}",
                self.d.node_rect(n)
            );
        }
        r.verdict.is_ok()
    }

    /// The text of the first label under `n` (a dropdown's caption).
    pub fn text_of(&self, n: NodeIdx) -> String {
        self.d
            .c
            .w
            .text_of(n)
            .map(|t| t.to_string())
            .unwrap_or_default()
    }

    /// Whether an item is placed and shown.
    pub fn shown(&self, item: ItemId) -> bool {
        self.d.items.get(&item).is_some_and(|i| i.pos[0] > -1e5)
    }

    /// Popups open now (placed in the double).
    pub fn popups(&self) -> Vec<ItemId> {
        let mut v: Vec<ItemId> = self
            .d
            .items
            .keys()
            .copied()
            .filter(|i| *i >= lince_controls::screen::ITEM_BASE)
            .collect();
        v.sort_unstable();
        v
    }

    /// The device box of a placed item.
    pub fn item_box(&self, item: ItemId) -> Option<[f32; 4]> {
        self.d
            .items
            .get(&item)
            .map(|i| [i.pos[0], i.pos[1], i.size[0], i.size[1]])
    }

    /// The Stage's selection becomes `items` (`UiEvent::Selection`, stage DS-35).
    pub fn select(&mut self, items: &[ItemId]) {
        self.select_with(items, &[]);
    }

    /// Selects items and program windows, as the Stage reports a selection (stage DS-48).
    pub fn select_with(&mut self, items: &[ItemId], windows: &[lince_wire::WindowId]) {
        self.selection = items.to_vec();
        self.selection_windows = windows.to_vec();
        self.d.send(lince_wire::UiEvent::Selection {
            items: items.to_vec(),
            windows: windows.to_vec(),
        });
        self.pump();
    }

    /// The pointer enters control `n` (`on`) or leaves it, as the Stage tells Content of a control
    /// with a tooltip; leaving hides the tooltip shown for it, as the Stage does.
    pub fn hover_tip(&mut self, n: NodeIdx, on: bool) {
        let item = self.d.c.w.rows.item[n as usize];
        let bind_gen = self.d.c.w.rows.ver[n as usize];
        if !on
            && let Some((tip, anchor, node, _)) = self.tip
            && anchor == item
            && node == n
        {
            self.hide(tip);
            self.tip = None;
        }
        self.d.send(lince_wire::UiEvent::Tooltip {
            item,
            node: lince_wire::NodeRef(n),
            bind_gen,
            on,
            by_keyboard: false,
        });
        self.pump();
    }

    /// A press anywhere: the Stage hides every tooltip and says so (stage DS-32).
    pub fn press_hides_tip(&mut self) {
        if let Some((tip, anchor, node, _)) = self.tip.take() {
            self.hide(tip);
            self.d.send(lince_wire::UiEvent::Tooltip {
                item: anchor,
                node: lince_wire::NodeRef(node),
                bind_gen: 0,
                on: false,
                by_keyboard: false,
            });
            self.pump();
        }
    }

    /// The Stage tells a compact group (`UiEvent::TileGroup`, stage DS-87): its members in order
    /// and the index of the one shown.
    pub fn tile_group(
        &mut self,
        workspace: u8,
        group: u32,
        members: &[lince_wire::Placed],
        active: u32,
    ) {
        self.d.send(lince_wire::UiEvent::TileGroup {
            workspace,
            group,
            members: members.to_vec(),
            active,
        });
        self.pump();
    }

    /// Compact group `group` ended: the Stage says so, hides the strip in its band and dismisses
    /// it.
    pub fn end_group(&mut self, workspace: u8, group: u32) {
        self.d.send(lince_wire::UiEvent::TileGroup {
            workspace,
            group,
            members: Vec::new(),
            active: 0,
        });
        if let Some(k) = self.tab_strips.iter().position(|t| t.1 == group) {
            let (item, ..) = self.tab_strips.remove(k);
            self.hide(item);
            self.d
                .send(lince_wire::UiEvent::PopupDismissed { popup: item });
        }
        self.pump();
    }

    /// The Stage arranges group `group`'s tile at `tile` (x, y, width): its strip follows.
    pub fn resize_tile(&mut self, group: u32, tile: [f32; 3]) {
        self.tiles.insert(group, tile);
        if let Some(&(item, _, height)) = self.tab_strips.iter().find(|t| t.1 == group) {
            self.put(item, [tile[0], tile[1], tile[2], height]);
        }
        self.pump();
    }

    /// The Stage tells the switcher's session (`UiEvent::Switcher`, stage DS-89).
    pub fn switcher(&mut self, ev: lince_wire::SwitcherEvent) {
        self.d.send(lince_wire::UiEvent::Switcher(ev));
        self.pump();
    }

    /// The Stage's drag of value control `n` (stage DS-33): the press at the first fraction, the
    /// pointer through the others, the release at the last; Content runs to rest after each.
    pub fn drag_value(&mut self, n: NodeIdx, fractions: &[[f32; 2]]) {
        let item = self.d.c.w.rows.item[n as usize];
        let bind_gen = self.d.c.w.rows.ver[n as usize];
        let last = fractions.len().saturating_sub(1);
        for (i, &fraction) in fractions.iter().enumerate() {
            let phase = if i == 0 {
                lince_wire::ValuePhase::Begin
            } else if i == last {
                lince_wire::ValuePhase::End
            } else {
                lince_wire::ValuePhase::Move
            };
            self.d.send(lince_wire::UiEvent::Value {
                item,
                node: lince_wire::NodeRef(n),
                bind_gen,
                fraction,
                phase,
            });
            self.pump();
        }
    }
}

/// An element pinned to the screen: (item, pin, natural size).
pub type Pin = (ItemId, lince_content::vocab::ScreenPin, [f32; 2]);

/// When the Stage shows a pinned element that covers the usable rectangle (the rig's part of the
/// placements the Program seeds; revealing by hover is not played: such an element shows).
/// A live preview as the Stage holds it: the slot, the box in its space, the clip, the workspace.
pub type Preview = (u32, [f32; 4], u32, u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    Always,
    EditMode,
    OnRequest,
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
    let mut v: SmallVec<[(u32, Value); 8]> =
        values.iter().map(|(n, x)| (field(n), x.clone())).collect();
    v.sort_by_key(|x| x.0);
    Row {
        key: record,
        record,
        rev: 1,
        values: v,
    }
}

/// The backend's first answer to subscription `sub`.
pub fn snapshot(d: &mut StageDouble, sub: u32, rev: u64, rows: Vec<Row>) {
    let keys: Vec<u64> = rows.iter().map(|r| r.key).collect();
    let n = keys.len() as u32;
    d.c.bus.push_back(Envelope {
        stamp: rev,
        body: Body::Snapshot(Box::new(Snapshot {
            sub,
            rev,
            total: n,
            keys: Arc::from(keys),
            window: 0..n,
            rows: Arc::from(rows),
        })),
    });
}

/// The receipt of mutation `id`: accepted, or refused with `reason`.
pub fn receipt(d: &mut StageDouble, stamp: u64, id: u64, reason: Option<&str>) {
    let result = match reason {
        None => Ok(lince_content::bus::MutationOk {
            record_rev: stamp,
            warnings: Vec::new(),
            created: None,
        }),
        Some(r) => Err(Arc::from(r)),
    };
    d.c.bus.push_back(Envelope {
        stamp,
        body: Body::Receipt(Receipt::Mutation { id, result }),
    });
}

/// The id of the newest field edit Content sent to the backend.
pub fn last_mutation(rig: &Rig) -> u64 {
    rig.d
        .c
        .w
        .store
        .out
        .iter()
        .rev()
        .find_map(|r| match r {
            lince_content::bus::Request::Mutate { id, .. } => Some(*id),
            _ => None,
        })
        .expect("an edit was sent")
}

/// Computations run while Content handles what is queued, to rest.
pub fn runs(rig: &mut Rig) -> u64 {
    let r0 = rig.d.c.w.rt.stats.runs;
    rig.pump();
    rig.d.c.w.rt.stats.runs - r0
}
