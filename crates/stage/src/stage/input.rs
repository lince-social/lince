//! Input on the Stage: hit testing, presses, gestures, the wheel, focus and the camera that
//! follows it (design: `04c` C12, `02e` Part 10, `05d` §1–9, `05u` #34–#35).
//!
//! ```text
//! pointer event (output, device px)
//!   → the view under it → world point
//!   → hit test, top to bottom over the view's visible rows: a window, an item's region (its
//!     hit map of the content that reached this screen, C12.3; an item is transparent where it
//!     has no region), or the background
//!   → by mode: content press | pan | move | resize | select (input::gesture)
//!   → ordered events (keys, buttons, scrolls) through the router (input::route): to Content as
//!     UiEvent, to programs as ProgramInput, held behind unanswered native input when they cross
//! ```

use super::Stage;
use crate::host::Host;
use crate::input::camera::{Slide, WHEEL_KEEP_NS, wheel_zoom};
use crate::input::gesture::{self, Gesture, Mode, Under};
use crate::input::hits::ItemHits;
use crate::input::route::{Delivery, Ordered, Router};
pub use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row};
use crate::shell::view::Lod;
use crate::time::{Ns, now_ns};
use lince_wire::{CursorShape, FocusRequest, HitMap, ImeState, InputSeq, ItemId, Mods, NodeRef, PointerKind, PointerSource, UiEvent, WindowId, button, hit_flags};
use std::sync::Arc;

/// What a test or driver does with the pointer (`StageCtl::Pointer`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerCtl {
    Motion,
    Press { button: u32 },
    Release { button: u32 },
    /// Wheel steps along x and y (positive y: towards the user, i.e. scroll down / zoom out).
    Wheel { steps: [f32; 2] },
}

/// Input for a program window, for the Compositor to deliver on its seat.
///
/// Every `local` is in the window's own space, logical px: the space of the
/// [`crate::surfaces::TreeSurface`] offsets passed to `map_window` and `set_window_tree`, whose
/// origin is the top-left corner of the window's placement box. It is **not** relative to the
/// root surface's own origin: a point in the root surface is `local − root.offset` (when the
/// box is aligned with the window geometry and the root surface sits at `−frame` in the tree,
/// that adds the frame offset back exactly once, in the glue). The Compositor finds the
/// subsurface or popup under `local` from the same offsets (its `surface_under`) and keeps the
/// pressed surface during an implicit grab.
#[derive(Clone, Debug, PartialEq)]
pub enum ProgramEv {
    Key { keysym: u32, code: u32, pressed: bool, mods: Mods, text: Option<Box<str>> },
    Button { button: u32, pressed: bool, local: [f32; 2] },
    Motion { local: [f32; 2] },
    Wheel { steps: [f32; 2], local: [f32; 2] },
    /// Keyboard focus came (`true`) or went.
    Focus(bool),
}

/// One event for a program window, in the order the Stage decided.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgramInput {
    pub seq: InputSeq,
    pub window: WindowId,
    pub ev: ProgramEv,
    pub time: Ns,
}

/// An ordered event as the router carries it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RoutedEv {
    Key { keysym: u32, code: u32, pressed: bool, repeat: bool, mods: Mods, text: Option<Box<str>> },
    Press { button: u32, node: NodeRef, bind_gen: u32, local: [f32; 2], window_local: [f32; 2] },
    Release { button: u32, node: NodeRef, bind_gen: u32, local: [f32; 2], window_local: [f32; 2] },
    Wheel { steps: [f32; 2], local: [f32; 2] },
}

/// What the pointer is doing between a press and its release.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Grab {
    None,
    /// A press went to a native control: motion and the release follow it (implicit grab).
    Content { item: ItemId, node: NodeRef, bind_gen: u32, button: u32 },
    /// A press went to a program window.
    Program { window: WindowId, button: u32 },
    /// The camera follows the pointer: `anchor` (world) stays under it.
    Pan { view: u32, anchor: [f64; 2] },
    /// The item follows the pointer at the offset of the press.
    Move { row: Row, offset: [f64; 2] },
    /// The named edges follow the pointer.
    Resize { row: Row, edges: u8, start: [f64; 2], size: [f32; 2], pos: [f64; 2] },
    /// A selection rectangle from `start` (world).
    Select { view: u32, start: [f64; 2] },
}

/// The seat: one pointer (the mouse) and the keyboard, with the routing state (C12.1).
#[derive(Debug)]
pub(crate) struct Seat {
    pub router: Router<RoutedEv>,
    pub mode: Mode,
    pub mods: Mods,
    pub output: usize,
    pub pos: [f64; 2],
    pub grab: Grab,
    /// The native region under the pointer that wants motion: (item, node).
    pub hover: Option<(ItemId, NodeRef)>,
    pub cursor: CursorShape,
    /// A started wheel zoom keeps the canvas: (view, until).
    pub wheel_keep: Option<(u32, Ns)>,
    /// The camera slide of each view, and the row it follows.
    pub slides: Vec<Option<(Slide, Row)>>,
    /// The newest input-method state from Content (`Txn::ime`).
    pub ime: Option<ImeState>,
    /// Program input decided this turn, for the protocol front end.
    pub program: Vec<ProgramInput>,
    /// Items that keep two hit maps (the older goes once every output has flipped past it).
    pub two_maps: Vec<ItemId>,
    deliveries: Vec<Delivery<RoutedEv>>,
}

impl Default for Seat {
    fn default() -> Self {
        Seat {
            router: Router::default(),
            mode: Mode::Normal,
            mods: Mods::default(),
            output: 0,
            pos: [0.0, 0.0],
            grab: Grab::None,
            hover: None,
            cursor: CursorShape::Default,
            wheel_keep: None,
            slides: Vec::new(),
            ime: None,
            program: Vec::new(),
            two_maps: Vec::new(),
            deliveries: Vec::new(),
        }
    }
}

/// What a hit test found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Hit {
    Background { view: u32, world: [f64; 2] },
    /// A native item: its region (if one is under the point) and the point in item space.
    /// `region`: (target, binding generation, flags, point in the region's space, cursor, the
    /// region's inner node).
    Item { view: u32, world: [f64; 2], row: Row, item: ItemId, region: Option<(NodeRef, u32, u32, [f32; 2], CursorShape, u32)>, local: [f32; 2] },
    Window { view: u32, world: [f64; 2], row: Row, window: WindowId, local: [f32; 2] },
}

impl Hit {
    fn view(&self) -> u32 {
        match *self {
            Hit::Background { view, .. } | Hit::Item { view, .. } | Hit::Window { view, .. } => view,
        }
    }

    fn world(&self) -> [f64; 2] {
        match *self {
            Hit::Background { world, .. } | Hit::Item { world, .. } | Hit::Window { world, .. } => world,
        }
    }
}

/// What the Stage holds about an item's hit maps and the input state (tests).
#[derive(Clone, Debug, Default)]
pub struct HitProbe {
    /// The item's hit maps with the Content turn of each, newest first.
    pub maps: Vec<(u64, Arc<HitMap>)>,
    /// Per output, the newest Content turn contained in the last frame that flipped.
    pub flipped_turn: Vec<u64>,
    /// The newest input-method state Content sent.
    pub ime: Option<ImeState>,
    /// Keyboard focus: a native item, a program window, or none.
    pub focus_item: Option<ItemId>,
    pub focus_window: Option<WindowId>,
    pub in_flight: usize,
    pub held: usize,
    pub overruns: u64,
}

impl<H: Host> Stage<H> {
    // ── geometry ────────────────────────────────────────────────────────────────────────────

    /// The view of output `o` under device point `pos`, and the world point there.
    pub(crate) fn view_at(&self, o: usize, pos: [f64; 2]) -> Option<(u32, [f64; 2])> {
        let out = self.outputs.get(o)?;
        // The topmost view whose rectangle contains the point (views are listed bottom up).
        for &v in out.views.iter().rev() {
            let view = &self.shell.views[v as usize];
            let t = view.target;
            if pos[0] < t.x0 as f64 || pos[1] < t.y0 as f64 || pos[0] >= t.x1 as f64 || pos[1] >= t.y1 as f64 {
                continue;
            }
            let ppu = view.px_per_unit();
            let (cx, cy) = (t.x0 as f64 + t.width() as f64 * 0.5, t.y0 as f64 + t.height() as f64 * 0.5);
            let (u, w) = ((pos[0] - cx) / ppu, (pos[1] - cy) / ppu);
            let (s, c) = (view.camera.rot as f64).sin_cos();
            let world = [view.camera.centre[0] + c * u - s * w, view.camera.centre[1] + s * u + c * w];
            return Some((v, world));
        }
        None
    }

    /// A world point in the item space of placement `row` (top-left origin, item units).
    pub(crate) fn world_to_item(&self, row: Row, world: [f64; 2]) -> Option<[f32; 2]> {
        let r = self.shell.placements.root(row);
        let origin = [r.cell[0] as f64 * 64.0 + r.off[0] as f64, r.cell[1] as f64 * 64.0 + r.off[1] as f64];
        // Columns of item → world (scale included).
        let (a, b, c, d) = (r.m0[0] as f64, r.m0[1] as f64, r.m1[0] as f64, r.m1[1] as f64);
        let det = a * d - c * b;
        if det.abs() < 1e-12 {
            return None;
        }
        let (dx, dy) = (world[0] - origin[0], world[1] - origin[1]);
        Some([((d * dx - c * dy) / det) as f32, ((a * dy - b * dx) / det) as f32])
    }

    /// Hit test at device point `pos` of output `o` (`05d` §1): top to bottom over the visible
    /// rows of the view under it. A native item is tested against its hit map of the content
    /// that has reached this output (C12.3).
    pub(crate) fn hit(&self, o: usize, pos: [f64; 2]) -> Option<Hit> {
        self.hit_for(o, pos, false)
    }

    /// Hit test for the wheel (`wheel`) or for presses and hover. A region that scrolls
    /// (`SCROLL_X`/`SCROLL_Y`) catches the wheel only: it names the scroller node and covers its
    /// whole viewport, in the scroller's unscrolled viewport space (its parent's space), and
    /// presses and hover pass through it to the regions below.
    pub(crate) fn hit_for(&self, o: usize, pos: [f64; 2], wheel: bool) -> Option<Hit> {
        let (view, world) = self.view_at(o, pos)?;
        let flipped = self.outputs[o].flipped_turn;
        let pl = &self.shell.placements;
        let v = &self.shell.views[view as usize];
        for vr in v.visible.iter().rev() {
            if vr.lod == Lod::Hidden {
                continue;
            }
            let row = vr.row;
            let i = row as usize;
            if world[0] < pl.bx0[i] || world[0] > pl.bx1[i] || world[1] < pl.by0[i] || world[1] > pl.by1[i] {
                continue;
            }
            let Some(local) = self.world_to_item(row, world) else {
                continue;
            };
            let h = pl.half_ext[i];
            if local[0] < 0.0 || local[1] < 0.0 || local[0] > 2.0 * h[0] || local[1] > 2.0 * h[1] {
                continue;
            }
            match pl.content[i] {
                ContentRef::Window(window) => return Some(Hit::Window { view, world, row, window, local }),
                ContentRef::Native(item) => {
                    let region = self.items.get(item as usize).and_then(|it| it.hits.for_flipped(flipped)).and_then(|map| self.region_at(map, local, wheel));
                    // A native item is transparent wherever its hit map has no region: the test
                    // continues down the rows (a relation Area under its cards leaves its interior
                    // to the background; a card is opaque through its body region).
                    if region.is_none() {
                        continue;
                    }
                    return Some(Hit::Item { view, world, row, item, region, local });
                }
                ContentRef::None => continue,
            }
        }
        Some(Hit::Background { view, world })
    }

    /// The topmost region of `map` under the item-space point `p` (later regions lie above
    /// earlier ones), for the wheel or for presses and hover.
    fn region_at(&self, map: &HitMap, p: [f32; 2], wheel: bool) -> Option<(NodeRef, u32, u32, [f32; 2], CursorShape, u32)> {
        use crate::scene::nodes::{apply, invert};
        let nodes = &self.nodes;
        // Item space → the space of node `slot` (0: the item's own space).
        let into = |slot: u32, p: [f32; 2]| -> Option<[f32; 2]> {
            if slot == 0 {
                return Some(p);
            }
            nodes.composed(slot).and_then(|xf| invert(&xf)).map(|inv| apply(&inv, p))
        };
        for r in map.regions().iter().rev() {
            if r.flags & hit_flags::PASS != 0 {
                continue;
            }
            let scrolls = r.flags & (hit_flags::SCROLL_X | hit_flags::SCROLL_Y) != 0;
            if scrolls != wheel {
                continue;
            }
            // A scroll region lives in its scroller's viewport space: the scroller's parent.
            let space = if scrolls { nodes.parent_of(r.node).unwrap_or(0) } else { r.node };
            let Some(q) = into(space, p) else {
                continue;
            };
            if r.contains(q) {
                return Some((r.target, r.bind_gen, r.flags, q, r.cursor, r.node));
            }
        }
        None
    }

    // ── pointer ─────────────────────────────────────────────────────────────────────────────

    /// A pointer event on output `o` at device point `pos` (`StageCtl::Pointer`, and the
    /// display-plane host's input).
    pub fn pointer(&mut self, o: usize, pos: [f64; 2], kind: PointerCtl, t_dev: Ns) {
        if o >= self.outputs.len() {
            return;
        }
        self.seat.output = o;
        self.seat.pos = pos;
        match kind {
            PointerCtl::Motion => self.pointer_motion(o, pos, t_dev),
            PointerCtl::Press { button } => self.pointer_press(o, pos, button, t_dev),
            PointerCtl::Release { button } => self.pointer_release(o, pos, button, t_dev),
            PointerCtl::Wheel { steps } => self.pointer_wheel(o, pos, steps, t_dev),
        }
        self.flush_deliveries();
        self.arm_dirty(now_ns());
    }

    fn pointer_motion(&mut self, o: usize, pos: [f64; 2], t_dev: Ns) {
        match self.seat.grab {
            Grab::Pan { view, anchor } => {
                // Keep the anchor under the pointer.
                if let Some((_, world)) = self.view_at(o, pos) {
                    let v = &self.shell.views[view as usize];
                    let centre = [v.camera.centre[0] + (anchor[0] - world[0]), v.camera.centre[1] + (anchor[1] - world[1])];
                    let zoom = v.camera.zoom;
                    self.user_camera(view, centre, zoom);
                }
            }
            Grab::Move { row, offset } => {
                if let Some((_, world)) = self.view_at(o, pos) {
                    self.move_row(row, world[0] - offset[0], world[1] - offset[1]);
                }
            }
            Grab::Resize { row, edges, start, size, pos: p0 } => {
                if let Some((_, world)) = self.view_at(o, pos) {
                    let s = self.shell.placements.resolved[row as usize].scale.max(1e-6) as f64;
                    let d = [((world[0] - start[0]) / s) as f32, ((world[1] - start[1]) / s) as f32];
                    let (shift, new) = gesture::resized(size, edges, d, [48.0, 24.0]);
                    // New centre: the old top-left plus the shift, plus half the new size.
                    let tl = [p0[0] - size[0] as f64 * 0.5 * s, p0[1] - size[1] as f64 * 0.5 * s];
                    let c = [tl[0] + (shift[0] as f64 + new[0] as f64 * 0.5) * s, tl[1] + (shift[1] as f64 + new[1] as f64 * 0.5) * s];
                    self.resize_row(row, new, c);
                }
            }
            Grab::Content { item, node, bind_gen, .. } => {
                // The implicit grab: motion goes to the pressed control (drags, sliders).
                if let Some(local) = self.item_local_at(o, pos, item) {
                    self.input_seq += 1;
                    let seq = self.input_seq;
                    self.links.ui_tx.send(UiEvent::Pointer { seq, source: PointerSource::Mouse, item, node, bind_gen, kind: PointerKind::Motion, local, mods: self.seat.mods, pen: None, time: t_dev });
                }
            }
            Grab::Program { window, .. } => {
                if let Some(local) = self.window_local_at(o, pos, window) {
                    self.seat.program.push(ProgramInput { seq: self.input_seq, window, ev: ProgramEv::Motion { local }, time: t_dev });
                }
            }
            Grab::Select { .. } => {}
            Grab::None => {
                let hit = self.hit(o, pos);
                let (hover, cursor) = match hit {
                    Some(Hit::Item { item, region: Some((node, _, flags, _, cursor, _)), .. }) => ((flags & hit_flags::WANTS_MOTION != 0).then_some((item, node)), cursor),
                    _ => (None, CursorShape::Default),
                };
                self.seat.cursor = cursor;
                if hover != self.seat.hover {
                    if let Some((item, node)) = self.seat.hover {
                        self.send_pointer(item, node, 0, PointerKind::Leave, [0.0, 0.0], t_dev);
                    }
                    if let Some((item, node)) = hover {
                        let local = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
                        self.send_pointer(item, node, 0, PointerKind::Enter, local, t_dev);
                    }
                    self.seat.hover = hover;
                } else if let (Some((item, node)), Some(Hit::Item { region: Some((_, _, _, q, _, _)), .. })) = (hover, hit) {
                    self.send_pointer(item, node, 0, PointerKind::Motion, q, t_dev);
                }
                if let Some(Hit::Window { window, local, .. }) = hit {
                    self.seat.program.push(ProgramInput { seq: self.input_seq, window, ev: ProgramEv::Motion { local }, time: t_dev });
                }
            }
        }
    }

    fn send_pointer(&mut self, item: ItemId, node: NodeRef, bind_gen: u32, kind: PointerKind, local: [f32; 2], t_dev: Ns) {
        self.input_seq += 1;
        let seq = self.input_seq;
        self.links.ui_tx.send(UiEvent::Pointer { seq, source: PointerSource::Mouse, item, node, bind_gen, kind, local, mods: self.seat.mods, pen: None, time: t_dev });
    }

    fn item_local_at(&self, o: usize, pos: [f64; 2], item: ItemId) -> Option<[f32; 2]> {
        let (_, world) = self.view_at(o, pos)?;
        self.world_to_item(self.item_row(item)?, world)
    }

    fn window_local_at(&self, o: usize, pos: [f64; 2], window: WindowId) -> Option<[f32; 2]> {
        let (_, world) = self.view_at(o, pos)?;
        self.world_to_item(self.window_row(window)?, world)
    }

    fn pointer_press(&mut self, o: usize, pos: [f64; 2], btn: u32, t_dev: Ns) {
        let Some(hit) = self.hit(o, pos) else {
            return;
        };
        // A press ends a wheel zoom's hold on the canvas.
        self.seat.wheel_keep = None;
        let view = hit.view();
        let ppu = self.shell.views[view as usize].px_per_unit() as f32;
        let under = match hit {
            Hit::Background { .. } => Under::Background,
            Hit::Item { row, local, .. } | Hit::Window { row, local, .. } => {
                let h = self.shell.placements.half_ext[row as usize];
                let s = self.shell.placements.resolved[row as usize].scale;
                Under::Item { size: [2.0 * h[0], 2.0 * h[1]], at: local, units_per_px: 1.0 / (ppu * s).max(1e-6), tiled: false, window: matches!(hit, Hit::Window { .. }) }
            }
        };
        let g = gesture::decide(self.seat.mode, btn, self.seat.mods, under);
        self.input_seq += 1;
        let seq = self.input_seq;
        match (g, hit) {
            (Gesture::Content, Hit::Item { item, region, local, .. }) => {
                // Click-to-focus, decided by the Stage inside the handler of this press (C12.2).
                self.set_focus(Target::Native(item), false);
                let (node, bind_gen, q) = match region {
                    Some((node, bind_gen, _, q, _, _)) => (node, bind_gen, q),
                    // The item's body, outside every region: the item itself.
                    None => (NodeRef(0), 0, local),
                };
                self.seat.grab = Grab::Content { item, node, bind_gen, button: btn };
                let ev = Ordered { seq, time: t_dev, at: Some(Target::Native(item)), ev: RoutedEv::Press { button: btn, node, bind_gen, local: q, window_local: local } };
                let now = now_ns();
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
            }
            (Gesture::Content, Hit::Window { window, local, .. }) => {
                self.set_focus(Target::Program(window), false);
                self.seat.grab = Grab::Program { window, button: btn };
                let ev = Ordered { seq, time: t_dev, at: Some(Target::Program(window)), ev: RoutedEv::Press { button: btn, node: NodeRef(0), bind_gen: 0, local, window_local: local } };
                let now = now_ns();
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
            }
            (Gesture::Pan, _) => {
                self.seat.grab = Grab::Pan { view, anchor: hit.world() };
            }
            (Gesture::Move, Hit::Item { row, world, .. } | Hit::Window { row, world, .. }) => {
                if btn == button::RIGHT {
                    // The content's press is cancelled and keyboard focus is cleared (`05d` §3).
                    self.set_focus(Target::None, false);
                }
                let p = self.shell.placements.resolved[row as usize].pos;
                self.seat.grab = Grab::Move { row, offset: [world[0] - p[0], world[1] - p[1]] };
            }
            (Gesture::Resize(edges), Hit::Item { row, world, .. } | Hit::Window { row, world, .. }) => {
                let h = self.shell.placements.half_ext[row as usize];
                let p = self.shell.placements.resolved[row as usize].pos;
                self.seat.grab = Grab::Resize { row, edges, start: world, size: [2.0 * h[0], 2.0 * h[1]], pos: [p[0], p[1]] };
            }
            (Gesture::Select, _) => {
                self.seat.grab = Grab::Select { view, start: hit.world() };
            }
            _ => {}
        }
    }

    fn pointer_release(&mut self, o: usize, pos: [f64; 2], btn: u32, t_dev: Ns) {
        let grab = std::mem::replace(&mut self.seat.grab, Grab::None);
        self.input_seq += 1;
        let seq = self.input_seq;
        let now = now_ns();
        match grab {
            Grab::Content { item, node, bind_gen, button } if button == btn => {
                let local = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
                let ev = Ordered { seq, time: t_dev, at: Some(Target::Native(item)), ev: RoutedEv::Release { button: btn, node, bind_gen, local, window_local: local } };
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
            }
            Grab::Program { window, button } if button == btn => {
                let local = self.window_local_at(o, pos, window).unwrap_or([0.0, 0.0]);
                let ev = Ordered { seq, time: t_dev, at: Some(Target::Program(window)), ev: RoutedEv::Release { button: btn, node: NodeRef(0), bind_gen: 0, local, window_local: local } };
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
            }
            Grab::Move { row, .. } | Grab::Resize { row, .. } => {
                self.counters.gestures_ended += 1;
                // A derived card the user moved or resized becomes a member (`05y`, the Program's
                // saved overrides).
                if let ContentRef::Native(item) = self.shell.placements.content[row as usize] {
                    self.card_changed_by_user(item);
                }
            }
            other => {
                // A release of another button keeps the grab.
                if !matches!(other, Grab::Pan { .. } | Grab::Select { .. } | Grab::None) {
                    self.seat.grab = other;
                }
            }
        }
    }

    fn pointer_wheel(&mut self, o: usize, pos: [f64; 2], steps: [f32; 2], t_dev: Ns) {
        let now = now_ns();
        // A started zoom keeps the canvas for 250 ms after its last step.
        let kept = self.seat.wheel_keep.filter(|&(_, until)| now < until).map(|(v, _)| v);
        // The wheel is caught by a scroll region first; otherwise what a press would hit.
        let hit = match self.hit_for(o, pos, true) {
            Some(h @ Hit::Item { .. }) => Some(h),
            _ => self.hit(o, pos),
        };
        let shift = self.seat.mods.0 & Mods::SHIFT != 0;
        if kept.is_none() {
            match hit {
                Some(Hit::Item { item, region: Some((_, _, flags, _, _, scroller)), .. }) if flags & (hit_flags::SCROLL_X | hit_flags::SCROLL_Y) != 0 => {
                    // 24 px per line; Shift turns a vertical wheel horizontal (`05d` §9).
                    let (axis, lines) = if shift || steps[1] == 0.0 { (0, if steps[1] != 0.0 { steps[1] } else { steps[0] }) } else { (1, steps[1]) };
                    let delta = lines * 24.0;
                    // The region names the scroller node; from it, the nearest scroller outward
                    // that can still move takes the step. At its limit the wheel stops there.
                    if let Some(slot) = self.nodes.scroller_for(scroller, axis, delta) {
                        let crate::stage::Stage { nodes, tables, .. } = self;
                        let mut write = |s: u32, v: crate::scene::types::InnerGpu| tables.inners.write(s, v);
                        nodes.update_scroller(
                            slot,
                            |s| {
                                let mut o = s.offset;
                                o[axis] += delta;
                                s.offset = s.clamp(o);
                            },
                            &mut write,
                        );
                        self.queue_scroll_event_pub(item, slot);
                        if let Some(row) = self.item_row(item) {
                            let b = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * self.shell.placements.half_ext[row as usize][0], 2.0 * self.shell.placements.half_ext[row as usize][1]);
                            self.damage_row(row, &b);
                        }
                    }
                    // At the end it stops; it never turns into a zoom.
                    return;
                }
                Some(Hit::Window { window, local, .. }) => {
                    self.input_seq += 1;
                    let seq = self.input_seq;
                    let ev = Ordered { seq, time: t_dev, at: Some(Target::Program(window)), ev: RoutedEv::Wheel { steps, local } };
                    let mut out = std::mem::take(&mut self.seat.deliveries);
                    self.seat.router.route(ev, now, &mut out);
                    self.seat.deliveries = out;
                    return;
                }
                Some(Hit::Item { .. }) => return, // over an item's content that does not scroll: nothing
                _ => {}
            }
        }
        // Zoom around the point under the pointer: × 1.2 per step, wheel up zooms in.
        let Some((view, world)) = self.view_at(o, pos) else {
            return;
        };
        let view = kept.unwrap_or(view);
        let v = &self.shell.views[view as usize];
        let (centre, zoom) = wheel_zoom(v.camera.centre, v.camera.zoom, world, -(steps[1] as f64));
        self.user_camera(view, centre, zoom);
        self.seat.wheel_keep = Some((view, now + WHEEL_KEEP_NS));
    }

    /// A camera change that the user made: it ends a focus slide (the follow is released).
    fn user_camera(&mut self, view: u32, centre: [f64; 2], zoom: f64) {
        if let Some(s) = self.seat.slides.get_mut(view as usize) {
            *s = None;
        }
        let now = now_ns();
        let v = &mut self.shell.views[view as usize];
        v.set_zoom(zoom, now);
        // While the zoom changes the centre is not quantised (it would wobble the pivot).
        v.set_centre(centre, now, false);
        let o = v.output as usize;
        self.outputs[o].damage.add_full();
        self.outputs[o].dirty = true;
    }

    /// Moves a placement so its centre is at (x, y): item or window.
    fn move_row(&mut self, row: Row, x: f64, y: f64) {
        match self.shell.placements.content[row as usize] {
            ContentRef::Native(item) => self.move_item(item, x, y),
            _ => {
                let h = self.shell.placements.half_ext[row as usize];
                let b = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]);
                self.damage_row(row, &b);
                let pl = &mut self.shell.placements;
                pl.resolved[row as usize].pos[0] = x;
                pl.resolved[row as usize].pos[1] = y;
                pl.refresh_bounds(row);
                self.tables.roots.write(row, self.shell.placements.root(row));
                self.shell.mark_placements_changed(self.shell.placements.workspace[row as usize]);
                self.damage_row(row, &b);
            }
        }
    }

    /// Gives a placement a new box size and centre: an item gets a `Configure`, a window a new
    /// size (its tree stays; the Compositor configures the program).
    fn resize_row(&mut self, row: Row, size: [f32; 2], centre: [f64; 2]) {
        match self.shell.placements.content[row as usize] {
            ContentRef::Native(item) => {
                self.resize_item(item, size);
                self.move_item(item, centre[0], centre[1]);
            }
            _ => {
                let old = self.shell.placements.half_ext[row as usize];
                let b = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * old[0].max(size[0] * 0.5), 2.0 * old[1].max(size[1] * 0.5));
                self.damage_row(row, &b);
                let pl = &mut self.shell.placements;
                pl.half_ext[row as usize] = [size[0] * 0.5, size[1] * 0.5, old[2]];
                pl.resolved[row as usize].pos[0] = centre[0];
                pl.resolved[row as usize].pos[1] = centre[1];
                pl.refresh_bounds(row);
                self.tables.roots.write(row, self.shell.placements.root(row));
                self.shell.mark_placements_changed(self.shell.placements.workspace[row as usize]);
                self.damage_row(row, &b);
            }
        }
    }

    // ── keys and focus ──────────────────────────────────────────────────────────────────────

    /// A resolved key: to the keyboard focus, through the router (F1, F2, the barrier).
    #[allow(clippy::too_many_arguments, reason = "the fields of one key event, as the keymap resolved it")]
    pub(crate) fn key_event(&mut self, keysym: u32, code: u32, pressed: bool, repeat: bool, mods: Mods, text: Option<Box<str>>, t_dev: Ns) -> InputSeq {
        self.seat.mods = mods;
        self.input_seq += 1;
        let seq = self.input_seq;
        let ev = Ordered { seq, time: t_dev, at: None, ev: RoutedEv::Key { keysym, code, pressed, repeat, mods, text } };
        let mut out = std::mem::take(&mut self.seat.deliveries);
        self.seat.router.route(ev, now_ns(), &mut out);
        self.seat.deliveries = out;
        self.flush_deliveries();
        seq
    }

    /// Moves keyboard focus (the Stage decides: a click, a binding). With `follow`, the camera
    /// slides to the item on a spring and tracks it (`05u` #35).
    pub fn set_focus(&mut self, to: Target, follow: bool) {
        let old = self.seat.router.focus();
        if old != to {
            match old {
                Target::Native(item) => self.links.ui_tx.send(UiEvent::Focus { item, gained: false, by_keyboard: follow }),
                Target::Program(window) => self.seat.program.push(ProgramInput { seq: self.input_seq, window, ev: ProgramEv::Focus(false), time: now_ns() }),
                Target::None => {}
            }
            self.seat.router.set_focus(to);
            match to {
                Target::Native(item) => self.links.ui_tx.send(UiEvent::Focus { item, gained: true, by_keyboard: follow }),
                Target::Program(window) => self.seat.program.push(ProgramInput { seq: self.input_seq, window, ev: ProgramEv::Focus(true), time: now_ns() }),
                Target::None => {}
            }
        }
        self.focus = match to {
            Target::Native(item) => Some(item),
            _ => None,
        };
        if follow {
            let row = match to {
                Target::Native(item) => self.item_row(item),
                Target::Program(w) => self.window_row(w),
                Target::None => None,
            };
            if let Some(row) = row {
                self.follow_row(row);
            }
        }
    }

    /// The views that show `row` slide to it.
    fn follow_row(&mut self, row: Row) {
        let ws = self.shell.placements.workspace[row as usize] as usize;
        let p = self.shell.placements.resolved[row as usize].pos;
        let now = now_ns();
        let Some(w) = self.shell.workspaces.get(ws) else {
            return;
        };
        for k in 0..w.shown_by.len() {
            let v = self.shell.workspaces[ws].shown_by[k];
            if self.seat.slides.len() <= v as usize {
                self.seat.slides.resize(v as usize + 1, None);
            }
            let from = self.shell.views[v as usize].camera.centre;
            self.seat.slides[v as usize] = Some((Slide::new(from, [p[0], p[1]], now), row));
            let o = self.shell.views[v as usize].output as usize;
            self.outputs[o].dirty = true;
        }
    }

    /// Compose step 3 for a view's slide: the camera's centre at `t`, tracking the item.
    /// Returns `Some(centre)` while the slide moves the camera.
    pub(crate) fn slide_centre(&mut self, view: u32, t: Ns) -> Option<[f64; 2]> {
        let (mut slide, row) = (*self.seat.slides.get(view as usize)?)?;
        let p = self.shell.placements.resolved[row as usize].pos;
        slide.track(t, [p[0], p[1]]);
        let ppu = self.shell.views[view as usize].px_per_unit();
        let at = slide.at(t);
        let arrived = slide.arrived(t, ppu);
        self.seat.slides[view as usize] = Some((slide, row));
        if arrived {
            return Some([slide.x.to, slide.y.to]);
        }
        Some(at)
    }

    /// Whether a view's slide still moves (the output needs frames for it).
    pub(crate) fn sliding(&self, view: u32, t: Ns) -> bool {
        match self.seat.slides.get(view as usize).copied().flatten() {
            Some((s, row)) => {
                let p = self.shell.placements.resolved[row as usize].pos;
                let ppu = self.shell.views[view as usize].px_per_unit();
                !s.arrived(t, ppu) || s.x.to != p[0] || s.y.to != p[1]
            }
            None => false,
        }
    }

    // ── transactions ────────────────────────────────────────────────────────────────────────

    /// A transaction's input part (C12.2): hit maps, the focus Content reports, a hand-off of
    /// focus away from native content, the input-method state, and what it covers.
    pub(crate) fn apply_txn_input(&mut self, txn: &lince_wire::Txn) {
        if let Some(focused) = txn.focused {
            // Content moved focus inside native content: the record follows.
            let to = focused.map_or(Target::None, Target::Native);
            if self.seat.router.focus().is_native() || to.is_native() {
                self.seat.router.set_focus(to);
                self.focus = focused;
            }
        }
        if let Some(ime) = &txn.ime {
            self.seat.ime = ime.clone();
        }
        let change = txn.focus_change.map(|fc| {
            let to = match fc.to {
                FocusRequest::Item(i) => Target::Native(i),
                FocusRequest::Window(w) => Target::Program(w),
                FocusRequest::Previous => self.seat.router.previous(),
                FocusRequest::None => Target::None,
            };
            (to, fc.at_seq)
        });
        if let Some((to, _)) = change {
            self.focus = match to {
                Target::Native(i) => Some(i),
                _ => None,
            };
        }
        let mut out = std::mem::take(&mut self.seat.deliveries);
        self.seat.router.applied(txn.covers_input, change, now_ns(), &mut out);
        self.seat.deliveries = out;
        self.flush_deliveries();
    }

    /// A new hit map for an item, from Content's turn `turn`.
    pub(crate) fn push_hit_map(&mut self, item: ItemId, map: Arc<HitMap>, turn: u64) {
        let Some(it) = self.items.get_mut(item as usize) else {
            return;
        };
        if let Some(old) = it.hits.push(map, turn) {
            self.retire_hit_map(old);
        }
        if !self.seat.two_maps.contains(&item) {
            self.seat.two_maps.push(item);
        }
    }

    /// An output flipped: the older hit maps every output has flipped past go back to Content.
    pub(crate) fn hit_maps_flipped(&mut self) {
        if self.seat.two_maps.is_empty() {
            return;
        }
        let min = self.outputs.iter().map(|o| o.flipped_turn).min().unwrap_or(0);
        let mut k = 0;
        while k < self.seat.two_maps.len() {
            let item = self.seat.two_maps[k];
            let dropped = self.items.get_mut(item as usize).and_then(|it| it.hits.drop_older_than(min));
            if let Some(m) = dropped {
                self.retire_hit_map(m);
                self.seat.two_maps.swap_remove(k);
            } else {
                k += 1;
            }
        }
    }

    /// The barrier's 50 ms: held events go on without Content's answer (an overrun record).
    pub(crate) fn input_tick(&mut self) {
        if self.seat.router.deadline().is_some_and(|d| now_ns() >= d) {
            let mut out = std::mem::take(&mut self.seat.deliveries);
            if self.seat.router.tick(now_ns(), &mut out) {
                self.counters.input_overruns += 1;
            }
            self.seat.deliveries = out;
            self.flush_deliveries();
        }
    }

    /// Sends what the router decided: native events to Content, program events to the
    /// protocol front end.
    pub(crate) fn flush_deliveries(&mut self) {
        let out = std::mem::take(&mut self.seat.deliveries);
        for d in &out {
            let Ordered { seq, time, ev, .. } = &d.event;
            match (d.to, ev) {
                (Target::Native(item), RoutedEv::Key { keysym, code, pressed, repeat, mods, text }) => {
                    self.links.ui_tx.send(UiEvent::Key { seq: *seq, item, keysym: *keysym, code: *code, pressed: *pressed, repeat: *repeat, mods: *mods, text: text.clone(), time: *time });
                }
                (Target::Native(item), RoutedEv::Press { button, node, bind_gen, local, .. }) => {
                    self.links.ui_tx.send(UiEvent::Pointer { seq: *seq, source: PointerSource::Mouse, item, node: *node, bind_gen: *bind_gen, kind: PointerKind::Press { button: *button, clicks: 1 }, local: *local, mods: self.seat.mods, pen: None, time: *time });
                }
                (Target::Native(item), RoutedEv::Release { button, node, bind_gen, local, .. }) => {
                    self.links.ui_tx.send(UiEvent::Pointer { seq: *seq, source: PointerSource::Mouse, item, node: *node, bind_gen: *bind_gen, kind: PointerKind::Release { button: *button }, local: *local, mods: self.seat.mods, pen: None, time: *time });
                }
                (Target::Native(item), RoutedEv::Wheel { steps, local }) => {
                    self.links.ui_tx.send(UiEvent::Pointer { seq: *seq, source: PointerSource::Mouse, item, node: NodeRef(0), bind_gen: 0, kind: PointerKind::Wheel { delta: [steps[0] * 24.0, steps[1] * 24.0], steps: *steps }, local: *local, mods: self.seat.mods, pen: None, time: *time });
                }
                (Target::Program(window), ev) => {
                    // Key repeats among re-sent keys are dropped (C12.2).
                    let pe = match ev {
                        RoutedEv::Key { repeat: true, .. } if d.redelivered => continue,
                        RoutedEv::Key { keysym, code, pressed, mods, text, .. } => ProgramEv::Key { keysym: *keysym, code: *code, pressed: *pressed, mods: *mods, text: text.clone() },
                        RoutedEv::Press { button, window_local, .. } => ProgramEv::Button { button: *button, pressed: true, local: *window_local },
                        RoutedEv::Release { button, window_local, .. } => ProgramEv::Button { button: *button, pressed: false, local: *window_local },
                        RoutedEv::Wheel { steps, local } => ProgramEv::Wheel { steps: *steps, local: *local },
                    };
                    self.seat.program.push(ProgramInput { seq: *seq, window, ev: pe, time: *time });
                }
                (Target::None, _) => self.counters.inputs_dropped += 1,
            }
        }
        let mut out = out;
        out.clear();
        self.seat.deliveries = out;
    }

    /// What the Stage holds about an item's hit maps and the input state.
    pub fn hit_probe(&self, item: ItemId) -> HitProbe {
        let focus = self.seat.router.focus();
        HitProbe {
            maps: self.items.get(item as usize).map(|it| it.hits.versions()).unwrap_or_default(),
            flipped_turn: self.outputs.iter().map(|o| o.flipped_turn).collect(),
            ime: self.seat.ime.clone(),
            focus_item: match focus {
                Target::Native(i) => Some(i),
                _ => None,
            },
            focus_window: match focus {
                Target::Program(w) => Some(w),
                _ => None,
            },
            in_flight: self.seat.router.in_flight(),
            held: self.seat.router.held(),
            overruns: self.seat.router.overruns,
        }
    }

    /// Takes the program input decided so far, for the protocol front end.
    pub fn take_program_input(&mut self, out: &mut Vec<ProgramInput>) {
        out.append(&mut self.seat.program);
    }

    /// The pointer mode of the canvas.
    pub fn set_mode(&mut self, mode: Mode) {
        self.seat.mode = mode;
    }

    /// The modifier state (from the keymap).
    pub fn set_mods(&mut self, mods: Mods) {
        self.seat.mods = mods;
    }
}

/// Hit maps of an item: the field of `ItemContent`.
pub type Hits = ItemHits;
