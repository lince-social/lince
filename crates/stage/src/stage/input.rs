mod records;

use super::Stage;
use crate::host::Host;
use crate::host::{CursorImage, CursorUpdate, HostConstraint, HostEvent, OutputDesc};
use crate::input::InputClass;
use crate::input::camera::{Slide, WHEEL_KEEP_NS, wheel_zoom};
use crate::input::gesture::{self, Gesture, Mode, Under};
use crate::input::held::{HeldBack, HeldKey, HeldOld};
use crate::input::hits::ItemHits;
use crate::input::keyboard::{KEY_ESCAPE, Keyboard, KeymapError};
#[cfg(feature = "measure")]
use crate::input::latency::{InputTrace, TRACES, Traced};
use crate::input::programs::confine;
pub use crate::input::programs::{PadGesture, PointerConstraint, TouchPhase};
pub use crate::input::route::Target;
use crate::input::route::{Delivery, Ordered, Router};
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::shell::view::Lod;
use crate::time::{Ns, now_ns};
use lince_wire::{
    CursorShape, FocusRequest, HitMap, ImeState, InputSeq, ItemId, Mods, NodeRef, PenSample,
    PointerKind, PointerSource, UiEvent, WindowId, button, hit_flags,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AxisSource {
    #[default]
    Wheel,
    Finger,
    Continuous,
    WheelTilt,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AxisFrame {
    pub source: AxisSource,
    pub delta: [f32; 2],
    pub steps: [f32; 2],
    pub stop: [bool; 2],
    pub inverted: bool,
}

impl AxisFrame {
    pub const PX_PER_STEP: f32 = 15.0;

    pub fn wheel(steps: [f32; 2]) -> AxisFrame {
        AxisFrame {
            source: AxisSource::Wheel,
            delta: [steps[0] * Self::PX_PER_STEP, steps[1] * Self::PX_PER_STEP],
            steps,
            stop: [false; 2],
            inverted: false,
        }
    }

    pub fn is_wheel(&self) -> bool {
        matches!(self.source, AxisSource::Wheel | AxisSource::WheelTilt)
    }

    pub fn step_equiv(&self) -> [f32; 2] {
        if self.is_wheel() && self.steps != [0.0; 2] {
            self.steps
        } else {
            [
                self.delta[0] / Self::PX_PER_STEP,
                self.delta[1] / Self::PX_PER_STEP,
            ]
        }
    }
}

pub const NO_WINDOW: WindowId = WindowId::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerCtl {
    Motion,
    Press {
        button: u32,
    },
    Release {
        button: u32,
    },
    Wheel {
        steps: [f32; 2],
    },
    Axis(AxisFrame),
    Relative {
        delta: [f64; 2],
        unaccel: [f64; 2],
    },
    Gesture(PadGesture),
    Leave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProgramCursor {
    Hidden,
    Shape(CursorShape),
    Surface(u64),
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ProgramEv {
    #[non_exhaustive]
    Key {
        keysym: u32,
        code: u32,
        pressed: bool,
        mods: Mods,
        text: Option<Box<str>>,
        masks: [u32; 4],
    },
    #[non_exhaustive]
    Button {
        button: u32,
        pressed: bool,
        local: [f32; 2],
    },
    #[non_exhaustive]
    Motion { local: [f32; 2] },
    #[non_exhaustive]
    Leave {},
    #[non_exhaustive]
    PressOutside {},
    #[non_exhaustive]
    Axis { frame: AxisFrame, local: [f32; 2] },
    #[non_exhaustive]
    Focus { gained: bool, masks: [u32; 4] },
    #[non_exhaustive]
    Modifiers { masks: [u32; 4] },
    #[non_exhaustive]
    RelativeMotion {
        delta: [f64; 2],
        unaccel: [f64; 2],
        time_us: u64,
    },
    #[non_exhaustive]
    Touch {
        id: u32,
        phase: TouchPhase,
        local: [f32; 2],
    },
    #[non_exhaustive]
    TouchFrame {},
    #[non_exhaustive]
    Gesture { gesture: PadGesture },
    #[non_exhaustive]
    DragMotion {
        over: Option<WindowId>,
        local: [f32; 2],
        world: [f64; 2],
        output: usize,
    },
    #[non_exhaustive]
    DragRelease {
        over: Option<WindowId>,
        local: [f32; 2],
        world: [f64; 2],
        output: usize,
        button: u32,
        item: Option<ItemId>,
    },
    #[non_exhaustive]
    DragCancel {},
    #[non_exhaustive]
    CanvasDrag {
        offer: Arc<[lince_wire::DragData]>,
        actions: lince_wire::DragActions,
    },
    #[non_exhaustive]
    Close {},
    #[non_exhaustive]
    Selection {
        primary: bool,
        mimes: Option<Arc<[Box<str>]>>,
    },
    #[non_exhaustive]
    SelectionRead {
        ticket: u64,
        primary: bool,
        mime: Box<str>,
        limit: usize,
    },
    #[non_exhaustive]
    Configure {
        serial: u32,
        size: [f32; 2],
        states: crate::shell::sizing::WindowStates,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProgramInput {
    pub seq: InputSeq,
    pub window: WindowId,
    pub ev: ProgramEv,
    pub time: Ns,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RoutedEv {
    Key {
        keysym: u32,
        code: u32,
        pressed: bool,
        repeat: bool,
        mods: Mods,
        text: Option<Box<str>>,
        masks: [u32; 4],
    },
    Press {
        source: PointerSource,
        button: u32,
        node: NodeRef,
        bind_gen: u32,
        local: [f32; 2],
        window_local: [f32; 2],
        pen: Option<PenSample>,
    },
    Release {
        source: PointerSource,
        button: u32,
        node: NodeRef,
        bind_gen: u32,
        local: [f32; 2],
        window_local: [f32; 2],
        pen: Option<PenSample>,
    },
    Touch {
        id: u32,
        phase: TouchPhase,
        local: [f32; 2],
    },
    Axis {
        frame: AxisFrame,
        local: [f32; 2],
        node: NodeRef,
        bind_gen: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Grab {
    None,
    PendingClick {
        button: u32,
        hit: Hit,
        movable: bool,
    },
    Content {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        button: u32,
    },
    Program {
        window: WindowId,
        button: u32,
    },
    Pan {
        view: u32,
        anchor: [f64; 2],
    },
    Look {
        view: u32,
        last: [f64; 2],
    },
    Move {
        row: Row,
        view: u32,
        offset: [f64; 2],
        start: [f64; 2],
    },
    Resize {
        row: Row,
        view: u32,
        edges: u8,
        start: [f64; 2],
        size: [f32; 2],
        pos: [f64; 2],
    },
    Select {
        view: u32,
        start: [f64; 2],
        row: Option<Row>,
    },
    Value {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        button: u32,
        track: lince_wire::ValueTrack,
        rect: [f32; 4],
        space: u32,
        last: [f32; 2],
    },
    PreviewDrag {
        item: ItemId,
        button: u32,
    },
}

pub const MODE_TRIAL_NS: u64 = 15_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModeTrial {
    pub output: usize,
    generation: u64,
    reverting: bool,
    pub before: [u32; 3],
    pub deadline: Ns,
}

#[derive(Debug)]
pub(crate) struct Seat {
    records: records::Gestures,
    pub router: Router<RoutedEv>,
    pub mods: Mods,
    pub output: usize,
    pub pos: [f64; 2],
    pub grab: Grab,
    pub hover: Option<(ItemId, NodeRef)>,
    pub hover_region: Option<(ItemId, NodeRef, u32)>,
    pub cursor: CursorShape,
    pub wheel_keep: Option<(u32, Ns)>,
    pub slides: Vec<Option<(Slide, Row)>>,
    pub ime: Option<ImeState>,
    pub program: Vec<ProgramInput>,
    pub two_maps: Vec<ItemId>,
    pub keyboard: Keyboard,
    pub constraints: std::collections::HashMap<WindowId, PointerConstraint>,
    pub touches: Vec<(u32, TouchAt)>,
    pub canvas_touch: Option<CanvasTouch>,
    pub touched: Vec<WindowId>,
    pub gesture: Option<GestureAt>,
    pub program_drag: bool,
    pub before: Target,
    pub tools: Vec<(u64, ToolState)>,
    pub samples: Vec<(ItemId, NodeRef, Vec<PenSample>)>,
    pub leds: [bool; 3],
    pub unpresentable: Vec<bool>,
    pub mode_trial: Option<ModeTrial>,
    pub arrangement_trial: Option<crate::stage::displays::ArrangementTrial>,
    pub session_inactive: bool,
    pub lid_closed: bool,
    pub cursor_images: std::collections::HashMap<CursorShape, CursorImage>,
    pub cursor_sent: Vec<CursorSent>,
    pub held: Vec<HeldBack>,
    #[cfg(feature = "measure")]
    pub traces: std::collections::VecDeque<InputTrace>,
    pub view_reported: Vec<(u8, f64, bool)>,
    pub value_move: Option<(ItemId, NodeRef, u32, [f32; 2])>,
    pub clips: std::collections::HashMap<u32, (u32, [f32; 4], [f32; 4])>,
    #[cfg(feature = "measure")]
    pub reacted: bool,
    pub selection: crate::shell::select::Selection,
    pub bindings: crate::input::bindings::Bindings,
    pub press_at: [f64; 2],
    press_output: usize,
    pub ptr_cache: Option<PointerCache>,
    pub motion_due: Option<(usize, [f64; 2], Ns)>,
    pub hover_tested: Option<(usize, u64)>,
    pub pointer_focus: Option<WindowId>,
    pub program_cursors: std::collections::HashMap<WindowId, ProgramCursor>,
    pub host_constraint: Option<(usize, HostConstraintSent)>,
    pub host_cursor: Option<HostCursorSent>,
    confine_scratch: Vec<[f64; 4]>,
    pub canvas_drag: Option<ItemId>,
    pub preview_drag: Option<crate::shell::preview_drag::PreviewDrag>,
    pub camera3d: crate::input::camera3d::Camera3dInput,
    pub canvas_drag_over: Option<WindowId>,
    pub canvas_drop: Option<ItemId>,
    pub moving: Vec<(Row, u32, [f64; 2])>,
    pub select_before: Option<Vec<Row>>,
    pub resizing: Vec<(Row, u32, [f64; 2], [f32; 2])>,
    pub configures: Vec<ItemId>,
    pub configure_at: Option<Ns>,
    pub drag_button: u32,
    hand_owner: Option<ItemId>,
    projected_grab: Option<(ItemId, Arc<std::sync::atomic::AtomicBool>)>,
    projected_release: std::sync::Weak<std::sync::atomic::AtomicBool>,
    hand_cursor: Option<(ItemId, usize, [f32; 2])>,
    deliveries: Vec<Delivery<RoutedEv>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HostConstraintSent {
    Lock,
    Confine(Vec<[f64; 4]>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PointerCache {
    pub output: usize,
    pub window: WindowId,
    pub row: Row,
    pub view: u32,
    pub rect: [f64; 4],
    pub above: Vec<[f64; 4]>,
    pub flips: u64,
    pub bounds: [f64; 4],
    pub camera: crate::shell::view::FlatCamera,
}

impl PointerCache {
    fn covers(&self, pos: [f64; 2]) -> bool {
        let inside =
            |r: &[f64; 4]| pos[0] >= r[0] && pos[1] >= r[1] && pos[0] < r[2] && pos[1] < r[3];
        inside(&self.rect) && !self.above.iter().any(inside)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ToolState {
    pub down: Option<TouchAt>,
    pub samples: bool,
    pub slot: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CursorSent {
    pub pos: Option<[f32; 2]>,
    pub shape: Option<CursorShape>,
    pub image: Option<(u64, u64)>,
}

pub type HostCursorSent = (usize, Option<CursorShape>, Option<(u64, u64)>);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TouchAt {
    Window(WindowId),
    Native {
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        focus_on_down: bool,
    },
    Canvas {
        view: u32,
    },
    Pointer,
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CanvasTouch {
    pub view: u32,
    pub points: Vec<(u32, [f64; 2])>,
    pub anchor: [f64; 2],
    pub dist0: f64,
    pub zoom0: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum GestureAt {
    Window(WindowId),
    Kept {
        fingers: u32,
        travel: [f32; 2],
        axis: u8,
        view: Option<u32>,
        speed: f32,
        last: Ns,
    },
    Pinch {
        view: u32,
        anchor: [f64; 2],
        zoom0: f64,
    },
    PinchSpatial {
        view: u32,
        last: f32,
    },
}

impl Seat {
    #[inline(always)]
    pub(crate) fn react(&mut self, moved: bool) {
        #[cfg(feature = "measure")]
        {
            self.reacted |= moved;
        }
        #[cfg(not(feature = "measure"))]
        let _ = moved;
    }
}

impl Default for Seat {
    fn default() -> Self {
        Seat {
            records: Default::default(),
            keyboard: Keyboard::new(),
            constraints: std::collections::HashMap::new(),
            touches: Vec::new(),
            canvas_touch: None,
            touched: Vec::new(),
            gesture: None,
            program_drag: false,
            before: Target::None,
            router: Router::default(),
            mods: Mods::default(),
            output: 0,
            pos: [0.0, 0.0],
            grab: Grab::None,
            hover: None,
            hover_region: None,
            cursor: CursorShape::Default,
            wheel_keep: None,
            slides: Vec::new(),
            ime: None,
            program: Vec::new(),
            two_maps: Vec::new(),
            tools: Vec::new(),
            samples: Vec::new(),
            leds: [false; 3],
            unpresentable: Vec::new(),
            mode_trial: None,
            arrangement_trial: None,
            session_inactive: false,
            lid_closed: false,
            cursor_images: std::collections::HashMap::new(),
            cursor_sent: Vec::new(),
            held: Vec::new(),
            #[cfg(feature = "measure")]
            traces: std::collections::VecDeque::new(),
            view_reported: Vec::new(),
            value_move: None,
            clips: std::collections::HashMap::new(),
            #[cfg(feature = "measure")]
            reacted: false,
            selection: Default::default(),
            bindings: Default::default(),
            press_at: [0.0, 0.0],
            press_output: 0,
            ptr_cache: None,
            motion_due: None,
            hover_tested: None,
            pointer_focus: None,
            program_cursors: std::collections::HashMap::new(),
            host_constraint: None,
            host_cursor: None,
            confine_scratch: Vec::new(),
            canvas_drag: None,
            preview_drag: None,
            camera3d: crate::input::camera3d::Camera3dInput::default(),
            canvas_drag_over: None,
            canvas_drop: None,
            moving: Vec::new(),
            select_before: None,
            resizing: Vec::new(),
            configures: Vec::new(),
            configure_at: None,
            drag_button: 0,
            hand_owner: None,
            projected_grab: None,
            projected_release: std::sync::Weak::new(),
            hand_cursor: None,
            deliveries: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum HandMotion {
    Hover([f32; 2]),
    Pan([f32; 2]),
    Begin([f32; 2]),
    Move([f32; 2]),
    End([f32; 2]),
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HitTest {
    Pointer,
    Wheel,
    Drag,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Hit {
    Background {
        view: u32,
        world: [f64; 2],
    },
    Item {
        view: u32,
        world: [f64; 2],
        row: Row,
        item: ItemId,
        region: Option<(NodeRef, u32, u32, [f32; 2], CursorShape, u32)>,
        local: [f32; 2],
    },
    Window {
        view: u32,
        world: [f64; 2],
        row: Row,
        window: WindowId,
        local: [f32; 2],
    },
}

impl Hit {
    fn view(&self) -> u32 {
        match *self {
            Hit::Background { view, .. } | Hit::Item { view, .. } | Hit::Window { view, .. } => {
                view
            }
        }
    }

    fn world(&self) -> [f64; 2] {
        match *self {
            Hit::Background { world, .. } | Hit::Item { world, .. } | Hit::Window { world, .. } => {
                world
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct HitProbe {
    pub maps: Vec<(u64, Arc<HitMap>)>,
    pub flipped_turn: Vec<u64>,
    pub ime: Option<ImeState>,
    pub focus_item: Option<ItemId>,
    pub focus_window: Option<WindowId>,
    pub in_flight: usize,
    pub held: usize,
    pub overruns: u64,
    pub masks: [u32; 4],
    pub keymap_serial: u64,
}

impl<H: Host> Stage<H> {
    pub(crate) fn view_at(&self, o: usize, pos: [f64; 2]) -> Option<(u32, [f64; 2])> {
        let out = self.outputs.get(o)?;
        for &v in out.views.iter().rev() {
            let view = &self.shell.views[v as usize];
            if view.is_overlay() || !view_contains(view, pos) {
                continue;
            }
            return Some((v, self.view_point(v, pos)));
        }
        None
    }

    pub(crate) fn view_point(&self, v: u32, pos: [f64; 2]) -> [f64; 2] {
        let view = &self.shell.views[v as usize];
        view_point_with(view, &view.camera, pos)
    }

    pub(crate) fn view_of_row(&self, o: usize, row: Row) -> Option<u32> {
        let ws = *self.shell.placements.workspace.get(row as usize)?;
        self.outputs.get(o)?.views.iter().rev().copied().find(|&v| {
            self.shell.views[v as usize].workspace == ws
                && (!self.shell.views[v as usize].preview || self.shell.views[v as usize].is_hole() || self.shell.views[v as usize].portal)
        })
    }

    pub fn add_overlay_view(&mut self, output: usize, workspace: u8) -> u32 {
        let v = self.add_view(output, workspace);
        let view = &mut self.shell.views[v as usize];
        view.kind = crate::shell::view::ViewKind::Overlay;
        view.fit_overlay();
        self.note_screen_workspace(output, workspace);
        v
    }

    pub(crate) fn world_to_item(&self, row: Row, world: [f64; 2]) -> Option<[f32; 2]> {
        let r = self.shell.placements.root(row);
        let origin = [
            r.cell[0] as f64 * 64.0 + r.off[0] as f64,
            r.cell[1] as f64 * 64.0 + r.off[1] as f64,
        ];
        let (a, b, c, d) = (
            r.m0[0] as f64,
            r.m0[1] as f64,
            r.m1[0] as f64,
            r.m1[1] as f64,
        );
        let det = a * d - c * b;
        if det.abs() < 1e-12 {
            return None;
        }
        let (dx, dy) = (world[0] - origin[0], world[1] - origin[1]);
        Some([
            ((d * dx - c * dy) / det) as f32,
            ((a * dy - b * dx) / det) as f32,
        ])
    }

    fn window_overhangs(&self, row: Row) -> bool {
        let ContentRef::Window(w) = self.shell.placements.content[row as usize] else {
            return false;
        };
        self.surfaces
            .windows
            .get(w as usize)
            .is_some_and(|win| win.mapped && win.tree.len() > 1)
    }

    pub(crate) fn window_part_at(&self, row: Row, local: [f32; 2]) -> bool {
        let ContentRef::Window(w) = self.shell.placements.content[row as usize] else {
            return false;
        };
        let Some(win) = self.surfaces.windows.get(w as usize).filter(|w| w.mapped) else {
            return false;
        };
        win.tree.iter().skip(1).any(|t| {
            local[0] >= t.offset[0]
                && local[1] >= t.offset[1]
                && local[0] < t.offset[0] + t.size[0]
                && local[1] < t.offset[1] + t.size[1]
        })
    }

    pub(crate) fn hit(&self, o: usize, pos: [f64; 2]) -> Option<Hit> {
        self.hit_skipping(o, pos, HitTest::Pointer, None, None)
    }

    pub(crate) fn hit_displayed(&self, o: usize, pos: [f64; 2]) -> Option<Hit> {
        self.hit_displayed_for(o, pos, HitTest::Pointer)
    }

    fn hit_displayed_for(&self, o: usize, pos: [f64; 2], test: HitTest) -> Option<Hit> {
        let held = self.seat.held.get(o).filter(|h| !h.is_empty());
        self.hit_skipping(o, pos, test, held, None)
    }

    pub(crate) fn card_drop_hit(
        &self,
        o: usize,
        pos: [f64; 2],
        view: u32,
        card: Row,
    ) -> Option<Hit> {
        let held = self.seat.held.get(o).filter(|h| !h.is_empty());
        self.confined_hit(o, pos)
            .or_else(|| self.hit_skipping(o, pos, HitTest::Pointer, held, Some((view, card))))
    }

    fn hit_skipping(
        &self,
        o: usize,
        pos: [f64; 2],
        test: HitTest,
        held: Option<&HeldBack>,
        skip: Option<(u32, Row)>,
    ) -> Option<Hit> {
        let out = self.outputs.get(o)?;
        if self.shell.switching.slide.is_some_and(|s| s.output == o) {
            return None;
        }
        for &v in out.views.iter().rev() {
            let view = &self.shell.views[v as usize];
            if !view_contains(view, pos)
                || (view.preview
                    && !(view.portal
                        && self.output_mode(o) == Mode::Normal
                        && self.through_pixel(v, pos)))
            {
                continue;
            }
            if held.is_some_and(|h| h.get(HeldKey::ViewWorkspace(v)).is_some()) {
                if view.is_overlay() {
                    continue;
                }
                return Some(Hit::Background {
                    view: v,
                    world: view_point_with(view, &view.camera, pos),
                });
            }
            if self.is_spatial(v) {
                if let Some((_, row)) = skip.filter(|s| s.0 == v) {
                    return Some(self.spatial_hit_inner(o, v, pos, test, held, Some(row)));
                }
                let hit = self.spatial_hit(o, v, pos, test, held);
                if view.preview && matches!(hit, Hit::Background { .. }) {
                    continue;
                }
                return Some(hit);
            }
            let camera = match held.and_then(|h| h.get(HeldKey::Camera(v))) {
                Some(HeldOld::Camera(c)) => c,
                _ => view.camera,
            };
            let world = view_point_with(view, &camera, pos);
            if let Some(h) = self.hit_in_view(o, v, world, test, held) {
                return Some(h);
            }
            if !view.is_overlay() {
                if self.output_mode(o) == Mode::Normal
                    && let Some(hv) = self.hole_view_at(o, pos)
                    && let Some(h) = self.hit_in_view(o, hv, self.view_point(hv, pos), test, held)
                    && (test != HitTest::Wheel
                        || matches!(
                            h,
                            Hit::Item {
                                region: Some(_),
                                ..
                            } | Hit::Window { .. }
                        ))
                {
                    return Some(h);
                }
                return Some(Hit::Background { view: v, world });
            }
        }
        None
    }

    fn hit_in_view(
        &self,
        o: usize,
        view: u32,
        world: [f64; 2],
        test: HitTest,
        held: Option<&HeldBack>,
    ) -> Option<Hit> {
        let pl = &self.shell.placements;
        let v = &self.shell.views[view as usize];
        for vr in v.visible.iter().rev() {
            if vr.lod == Lod::Hidden {
                continue;
            }
            let row = vr.row;
            let i = row as usize;
            if pl.flags[i] & crate::shell::placements::pl_flags::REMOVED != 0
                || pl.workspace[i] != v.workspace
            {
                continue;
            }
            let shown = match held.and_then(|hb| hb.get(HeldKey::Row(row))) {
                Some(HeldOld::Row { pose, half }) => Some((pose, half)),
                _ => None,
            };
            let held_row = shown.is_some();
            let (local, h) = match shown {
                Some((pose, half)) => {
                    let b = crate::shell::placements::bounds_of(&pose, half);
                    if world[0] < b.x0 || world[0] > b.x1 || world[1] < b.y0 || world[1] > b.y1 {
                        continue;
                    }
                    let Some(local) = item_point(&pose, half, world) else {
                        continue;
                    };
                    (local, half)
                }
                None => {
                    if (world[0] < pl.bx0[i]
                        || world[0] > pl.bx1[i]
                        || world[1] < pl.by0[i]
                        || world[1] > pl.by1[i])
                        && !self.window_overhangs(row)
                    {
                        continue;
                    }
                    let Some(local) = self.world_to_item(row, world) else {
                        continue;
                    };
                    (local, pl.half_ext[i])
                }
            };
            if (local[0] < 0.0 || local[1] < 0.0 || local[0] > 2.0 * h[0] || local[1] > 2.0 * h[1])
                && (held_row || !self.window_part_at(row, local))
            {
                continue;
            }
            if pl.clip[i] != 0 && !self.layout_shows(row, local) {
                continue;
            }
            if let Some(hit) = self.hit_content(
                o,
                view,
                world,
                row,
                local,
                self.shell.views[view as usize].level_of(row),
                test,
                held,
            ) {
                return Some(hit);
            }
        }
        None
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the inputs of one hit: where, what, at which level, for what"
    )]
    pub(crate) fn hit_content(
        &self,
        o: usize,
        view: u32,
        world: [f64; 2],
        row: Row,
        local: [f32; 2],
        lod: Lod,
        test: HitTest,
        held: Option<&HeldBack>,
    ) -> Option<Hit> {
        if self.shell.placements.flags[row as usize]
            & (pl_flags::PRESENTATION | pl_flags::DEPARTING)
            != 0
        {
            return None;
        }
        let flipped = self.outputs[o].flipped_turn;
        match self.shell.placements.content[row as usize] {
            ContentRef::Window(window) if !self.surfaces.accepts_input(window, local) => None,
            ContentRef::Window(window) => Some(Hit::Window {
                view,
                world,
                row,
                window,
                local,
            }),
            ContentRef::Native(item) => {
                let map = self
                    .items
                    .get(item as usize)
                    .and_then(|it| it.hits.for_flipped(flipped));
                let edit = self.workspace_mode(self.row_workspace(row)) == Mode::Edit;
                let drag_interior = test == HitTest::Drag
                    && map.is_some_and(|m| m.flags() & hit_flags::DRAG_INTERIOR != 0);
                let below_live = lod < Lod::Live;
                let picker = self.is_picker(item);
                let map = match map {
                    Some(map) if !below_live => map,
                    _ => {
                        if test == HitTest::Wheel && !picker {
                            return None;
                        }
                        let body = match map {
                            Some(map) if !map.is_empty() => {
                                self.region_at(map, local, edit, false, held).is_some()
                            }
                            _ => true,
                        };
                        if !body && !drag_interior {
                            return None;
                        }
                        return Some(Hit::Item {
                            view,
                            world,
                            row,
                            item,
                            region: None,
                            local,
                        });
                    }
                };
                let region = if test == HitTest::Wheel {
                    self.region_at(map, local, edit, true, None)
                        .or_else(|| self.region_at(map, local, edit, false, None))
                } else {
                    self.region_at(map, local, edit, false, held)
                };
                if region.is_none() && !picker && !drag_interior {
                    return None;
                }
                Some(Hit::Item {
                    view,
                    world,
                    row,
                    item,
                    region,
                    local,
                })
            }
            ContentRef::None => None,
        }
    }

    fn has_edit_body(&self, o: usize, item: ItemId) -> bool {
        let flipped = self.outputs[o].flipped_turn;
        self.items
            .get(item as usize)
            .and_then(|it| it.hits.for_flipped(flipped))
            .is_some_and(|m| m.flags() & hit_flags::EDIT_BODY != 0)
    }

    fn edit_grab(&self, o: usize, hit: &Hit) -> bool {
        self.output_mode(o) == Mode::Edit
            && match *hit {
                Hit::Item { item, .. } => !self.has_edit_body(o, item),
                Hit::Window { window, .. } => !self.window_focused_or_panel(window),
                Hit::Background { .. } => false,
            }
    }

    fn region_at(
        &self,
        map: &HitMap,
        p: [f32; 2],
        edit: bool,
        wheel: bool,
        held: Option<&HeldBack>,
    ) -> Option<(NodeRef, u32, u32, [f32; 2], CursorShape, u32)> {
        let scrolls_held = held.filter(|h| h.has_scrolls());
        use crate::scene::nodes::{apply, invert};
        let nodes = &self.nodes;
        let into = |slot: u32, p: [f32; 2]| -> Option<[f32; 2]> {
            if slot == 0 {
                return Some(p);
            }
            nodes
                .composed(slot)
                .and_then(|xf| invert(&xf))
                .map(|inv| apply(&inv, p))
        };
        for r in map.regions().iter().rev() {
            if r.flags & hit_flags::PASS != 0 {
                continue;
            }
            if r.flags & hit_flags::EDIT_BODY != 0 && !edit {
                continue;
            }
            let scrolls = r.flags & (hit_flags::SCROLL_X | hit_flags::SCROLL_Y) != 0;
            let takes = if wheel {
                scrolls || r.flags & hit_flags::WHEEL != 0
            } else {
                !scrolls
            };
            if !takes {
                continue;
            }
            let space = if scrolls {
                nodes.parent_of(r.node).unwrap_or(0)
            } else {
                r.node
            };
            let p = match scrolls_held {
                Some(h) if space != 0 => self.displayed_point(space, p, h),
                _ => p,
            };
            let Some(q) = into(space, p) else {
                continue;
            };
            if r.contains(q) && self.region_unclipped(map, r, p, scrolls_held) {
                return Some((r.target, r.bind_gen, r.flags, q, r.cursor, r.node));
            }
        }
        None
    }

    fn region_unclipped(
        &self,
        map: &HitMap,
        r: &lince_wire::HitRegion,
        p: [f32; 2],
        held: Option<&HeldBack>,
    ) -> bool {
        let mut at = Some(r);
        let mut guard = 0;
        while let Some(reg) = at {
            if reg.clip != 0 && !self.point_in_clip(reg.clip, p, held) {
                return false;
            }
            guard += 1;
            at = if reg.parent == lince_wire::hit::NO_PARENT || guard > 64 {
                None
            } else {
                map.regions().get(reg.parent as usize)
            };
        }
        true
    }

    fn point_in_clip(&self, slot: u32, p: [f32; 2], held: Option<&HeldBack>) -> bool {
        use crate::scene::nodes::{apply, invert};
        let Some(&(node, rect, radii)) = self.seat.clips.get(&slot) else {
            return true;
        };
        let p = match held {
            Some(h) if node != 0 => self.displayed_point(node, p, h),
            _ => p,
        };
        let q = if node == 0 {
            p
        } else {
            match self.nodes.composed(node).and_then(|xf| invert(&xf)) {
                Some(inv) => apply(&inv, p),
                None => return false,
            }
        };
        let r = radii.iter().fold(0.0f32, |a, &b| a.max(b));
        let shape = if r > 0.0 {
            lince_wire::HitShape::RRect(r)
        } else {
            lince_wire::HitShape::Rect
        };
        lince_wire::HitRegion {
            shape,
            ..lince_wire::HitRegion::rect(rect, NodeRef(0), 0, 0, CursorShape::Default)
        }
        .contains(q)
    }

    pub fn hand_dragging(&self, item: ItemId) -> bool {
        self.seat.hand_owner == Some(item)
    }

    pub fn hand_pointing(&self, item: ItemId) -> bool {
        self.seat.hand_cursor.is_some_and(|(owner, ..)| owner == item)
    }

    fn cancel_projected(&mut self) {
        self.end_projected_grab();
        if let Some(live) = std::mem::take(&mut self.seat.projected_release).upgrade() {
            live.store(false, Ordering::Release);
        }
    }

    fn end_projected_grab(&mut self) {
        if let Some((_, live)) = self.seat.projected_grab.take() {
            live.store(false, Ordering::Release);
        }
    }

    pub fn projected_hand(&mut self, item: ItemId, motion: HandMotion) -> Arc<std::sync::atomic::AtomicBool> {
        use std::sync::atomic::AtomicBool;
        match motion {
            HandMotion::Begin(_) if self.seat.grab == Grab::None && self.session_active() => {
                self.cancel_projected();
                let held = Arc::new(AtomicBool::new(true));
                self.seat.projected_grab = Some((item, held.clone()));
                held
            }
            HandMotion::Move(_) | HandMotion::End(_) if self.seat.projected_grab.as_ref()
                .is_some_and(|(id,_)| *id==item) => {
                let live = self.seat.projected_grab.as_ref().unwrap().1.clone();
                if matches!(motion, HandMotion::End(_)) {
                    self.seat.projected_grab = None;
                    self.seat.projected_release = Arc::downgrade(&live);
                }
                live
            }
            HandMotion::Hover(_) => {
                self.end_projected_grab();
                Arc::new(AtomicBool::new(true))
            }
            HandMotion::Cancel => {
                self.cancel_projected();
                Arc::new(AtomicBool::new(true))
            }
            _ => Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn cancel_hand(&mut self) {
        self.cancel_projected();
        self.seat.hand_cursor = None;
        if self.seat.hand_owner.is_some() { self.cancel_manipulation(); }
    }

    pub fn hand_motion(&mut self, item: ItemId, output: usize, motion: HandMotion) {
        if self.hand_pointing(item) { self.seat.hand_cursor = None; }
        let mine = self.seat.hand_owner == Some(item);
        let Some((view, workspace)) = self.item_row(item).and_then(|r| {
            let ws = self.shell.placements.workspace[r as usize];
            self.shell
                .views
                .iter()
                .position(|v| {
                    usize::from(v.output) == output
                        && v.workspace == ws
                        && v.kind == crate::shell::view::ViewKind::Canvas
                })
                .map(|i| (i as u32, ws))
        }) else {
            if mine {
                self.cancel_manipulation();
            }
            return;
        };
        if !self.session_active()
            || self.is_spatial(view)
            || self.seat.program_drag
            || matches!(motion, HandMotion::Cancel)
        {
            if mine {
                self.cancel_manipulation();
            }
            return;
        }
        let v = &self.shell.views[view as usize];
        let target = v.target;
        let extent = [
            f64::from(target.x1 - target.x0),
            f64::from(target.y1 - target.y0),
        ];
        let point = match motion {
            HandMotion::Pan(d) => {
                if self.seat.grab == Grab::None && d.iter().all(|n| n.is_finite()) {
                    let ppu = v.px_per_unit().max(0.0001);
                    let c = v.camera.centre;
                    let z = v.camera.zoom;
                    self.user_camera(
                        view,
                        [
                            c[0] + f64::from(d[0]) * extent[0] / ppu,
                            c[1] + f64::from(d[1]) * extent[1] / ppu,
                        ],
                        z,
                    );
                }
                return;
            }
            HandMotion::Hover(p) | HandMotion::Begin(p) | HandMotion::Move(p) | HandMotion::End(p) => p,
            HandMotion::Cancel => return,
        };
        if !point
            .iter()
            .all(|n| n.is_finite() && (0.0..=1.0).contains(n))
        {
            if mine {
                self.cancel_manipulation();
            }
            return;
        }
        let pos = [
            f64::from(target.x0) + extent[0] * f64::from(point[0]),
            f64::from(target.y0) + extent[1] * f64::from(point[1]),
        ];
        if mine || self.seat.grab == Grab::None {
            self.seat.hand_cursor = Some((item, output, pos.map(|p| p as f32)));
            self.arm_dirty(now_ns());
        }
        match motion {
            HandMotion::Hover(_) if !mine => {}
            HandMotion::Begin(_) if self.seat.grab == Grab::None => {
                let Some(hit) = self.hit_displayed(output, pos) else {
                    return;
                };
                if !self.gate_allows(&hit, Gesture::Move) {
                    return;
                }
                let row = match hit {
                    Hit::Item { row, view: v, .. } | Hit::Window { row, view: v, .. }
                        if v == view =>
                    {
                        row
                    }
                    _ => return,
                };
                if self.shell.placements.workspace[row as usize] != workspace {
                    return;
                }
                let focus = match hit {
                    Hit::Item { item, .. } => Target::Native(item),
                    Hit::Window { window, .. } => Target::Program(window),
                    _ => return,
                };
                self.select_rows(&[row]);
                self.set_focus(focus, false);
                self.seat.hand_cursor = Some((item, output, pos.map(|p| p as f32)));
                let origin = self.shell.placements.resolved[row as usize].pos;
                let world = hit.world();
                self.seat.grab = Grab::Move {
                    row,
                    view,
                    offset: [world[0] - origin[0], world[1] - origin[1]],
                    start: [origin[0], origin[1]],
                };
                self.seat.hand_owner = Some(item);
                self.seat.drag_button = 0;
                self.seat.moving = self.companions(output, row);
                self.begin_placement_drag(row);
                self.lift_result_rows(row);
                self.hold_drag_body(row);
                for k in 0..self.seat.moving.len() {
                    let r = self.seat.moving[k].0;
                    self.hold_drag_body(r);
                }
            }
            HandMotion::Move(_) | HandMotion::End(_)
                if mine && matches!(self.seat.grab,Grab::Move{view:v,..} if v==view) =>
            {
                self.pointer_motion(output, pos, now_ns());
                if matches!(motion, HandMotion::End(_)) {
                    self.seat.hand_owner = None;
                    self.pointer_release(output, pos, 0, now_ns());
                }
            }
            _ => {
                if mine {
                    self.cancel_manipulation();
                }
            }
        }
    }

    pub fn set_session_locked(&mut self, locked: bool) {
        if locked == self.session_locked {
            return;
        }
        if locked {
            let inactive = self.seat.session_inactive;
            self.host_session(false);
            self.seat.session_inactive = inactive;
            self.cancel_projected();
            self.seat.bindings.held_cancel();
            self.seat.touched.clear();
            self.seat.deliveries.clear();
        }
        self.set_focus(Target::None, false);
        self.seat.router = Default::default();
        self.session_locked = locked;
        for out in &mut self.outputs {
            out.lock.window = None;
            out.lock.reset();
            out.damage.add_full();
            out.dirty = true;
        }
        self.arm_dirty(now_ns());
    }

    pub fn lock_workspace(&self, output: usize) -> Option<u8> {
        self.outputs
            .get(output)?
            .views
            .iter()
            .map(|&v| &self.shell.views[v as usize])
            .find(|v| v.is_overlay() && !v.preview)
            .map(|v| v.workspace)
            .or_else(|| self.shown_workspace(output))
    }

    pub fn set_lock_window(&mut self, output: usize, window: Option<WindowId>) {
        let Some(out) = self.outputs.get_mut(output) else {
            return;
        };
        if !self.session_locked || out.lock.window == window {
            return;
        }
        out.lock.window = window;
        out.lock.reset();
        out.damage.add_full();
        out.dirty = true;
        if let Some(row) = window.and_then(|w| self.window_row(w)) {
            self.place_at_layer(row, u8::MAX);
        }
        self.arm_dirty(now_ns());
    }

    pub fn lock_presented(&self) -> bool {
        self.session_locked
            && !self.outputs.is_empty()
            && self
                .outputs
                .iter()
                .all(|o| o.lock.window.is_some() && o.lock.presented)
    }

    fn lock_input(&mut self, window: WindowId, ev: ProgramEv, time: Ns) {
        self.input_seq += 1;
        self.seat.program.push(ProgramInput {
            window,
            ev,
            time,
            seq: self.input_seq,
        });
    }

    pub fn pointer(&mut self, o: usize, pos: [f64; 2], kind: PointerCtl, t_dev: Ns) {
        if o >= self.outputs.len() {
            return;
        }
        if self.session_locked {
            self.seat.output = o;
            self.seat.pos = pos;
            let Some(window) = self.outputs[o].lock.window else {
                return;
            };
            let Some(local) = self.window_local_at(o, pos, window) else {
                return;
            };
            let ev = match kind {
                PointerCtl::Motion | PointerCtl::Relative { .. } => ProgramEv::Motion { local },
                PointerCtl::Press { button } => {
                    self.set_focus(Target::Program(window), false);
                    ProgramEv::Button {
                        button,
                        pressed: true,
                        local,
                    }
                }
                PointerCtl::Release { button } => ProgramEv::Button {
                    button,
                    pressed: false,
                    local,
                },
                PointerCtl::Leave => ProgramEv::Leave {},
                PointerCtl::Wheel { steps } => ProgramEv::Axis {
                    frame: AxisFrame::wheel(steps),
                    local,
                },
                PointerCtl::Axis(frame) => ProgramEv::Axis { frame, local },
                PointerCtl::Gesture(_) => return,
            };
            self.lock_input(window, ev, t_dev);
            return;
        }
        self.guest_host_input(now_ns());
        self.seat.hand_cursor = None;
        if matches!(kind, PointerCtl::Press { .. } | PointerCtl::Leave) { self.cancel_projected(); }
        if self.seat.hand_owner.is_some()
            && matches!(kind, PointerCtl::Press { .. } | PointerCtl::Leave)
        {
            self.cancel_manipulation();
        }
        if self.seat.hand_owner.is_some()
            && matches!(
                kind,
                PointerCtl::Motion | PointerCtl::Relative { .. } | PointerCtl::Release { .. }
            )
        {
            return;
        }
        if !matches!(kind, PointerCtl::Motion | PointerCtl::Relative { .. }) {
            self.flush_motion();
        }
        if matches!(kind, PointerCtl::Leave) {
            self.pointer_left(t_dev);
            self.flush_deliveries();
            self.arm_dirty(now_ns());
            return;
        }
        let pos = match kind {
            PointerCtl::Motion => match self.constrained_motion(o, pos) {
                Some(p) => p,
                None => return,
            },
            PointerCtl::Relative { delta, unaccel } => {
                match self.pointer_relative(o, pos, delta, unaccel, t_dev) {
                    Some(p) if o == self.seat.output && p == self.seat.pos => {
                        self.flush_deliveries();
                        return;
                    }
                    Some(p) => p,
                    None => {
                        self.flush_deliveries();
                        return;
                    }
                }
            }
            _ => pos,
        };
        if matches!(kind, PointerCtl::Motion | PointerCtl::Relative { .. })
            && (o != self.seat.output || pos != self.seat.pos)
        {
            self.pointer_moved_by_user();
        }
        self.seat.output = o;
        self.seat.pos = pos;
        #[cfg(feature = "measure")]
        let (t_stage, seq0, grab0) = (now_ns(), self.input_seq, self.seat.grab);
        #[cfg(feature = "measure")]
        {
            self.seat.reacted = false;
        }
        if matches!(kind, PointerCtl::Motion | PointerCtl::Relative { .. })
            && matches!(self.seat.grab, Grab::None | Grab::Program { .. })
            && !self.seat.program_drag
            && self.confined_motion(o, pos, t_dev)
        {
            self.arm_dirty(now_ns());
            return;
        }
        if matches!(kind, PointerCtl::Motion | PointerCtl::Relative { .. })
            && self.seat.grab == Grab::None
            && !self.seat.program_drag
            && self.hover_motion(o, pos, t_dev)
        {
            self.arm_dirty(now_ns());
            return;
        }
        if self.seat.program_drag {
            match kind {
                PointerCtl::Motion | PointerCtl::Relative { .. } => {
                    self.drag_event(o, pos, None, t_dev)
                }
                PointerCtl::Release { button } => self.drag_event(o, pos, Some(button), t_dev),
                _ => {}
            }
            self.arm_dirty(now_ns());
            return;
        }
        match kind {
            PointerCtl::Motion | PointerCtl::Relative { .. } => self.pointer_motion(o, pos, t_dev),
            PointerCtl::Press { button } => self.pointer_press(o, pos, button, t_dev),
            PointerCtl::Release { button } => self.pointer_release(o, pos, button, t_dev),
            PointerCtl::Wheel { steps } => {
                self.pointer_axis(o, pos, AxisFrame::wheel(steps), t_dev)
            }
            PointerCtl::Axis(frame) => self.pointer_axis(o, pos, frame, t_dev),
            PointerCtl::Gesture(g) => self.pointer_gesture(o, pos, g, t_dev),
            PointerCtl::Leave => {}
        }
        #[cfg(feature = "measure")]
        self.trace_pointer(o, kind, t_dev, t_stage, seq0, grab0);
        self.flush_deliveries();
        self.arm_dirty(now_ns());
    }

    #[cfg(feature = "measure")]
    fn trace_pointer(
        &mut self,
        o: usize,
        kind: PointerCtl,
        t_dev: Ns,
        t_stage: Ns,
        seq0: InputSeq,
        grab0: Grab,
    ) {
        let traced = match kind {
            PointerCtl::Motion | PointerCtl::Relative { .. }
                if self.seat.reacted
                    && matches!(
                        grab0,
                        Grab::Pan { .. }
                            | Grab::Look { .. }
                            | Grab::Move { .. }
                            | Grab::Resize { .. }
                    ) =>
            {
                Some((InputClass::Motion, true))
            }
            PointerCtl::Wheel { .. } | PointerCtl::Axis(_) if self.seat.reacted => {
                Some((InputClass::Wheel, true))
            }
            PointerCtl::Press { .. }
                if self.input_seq > seq0 && matches!(self.seat.grab, Grab::Content { .. }) =>
            {
                Some((InputClass::Button, false))
            }
            _ => None,
        };
        if let Some((class, stage_only)) = traced {
            self.trace(InputTrace {
                seq: self.input_seq,
                class,
                stage_only,
                output: o as u8,
                t_dev,
                t_stage,
                t_routed: now_ns(),
                t_answered: 0,
            });
        }
    }

    fn hover_motion(&mut self, o: usize, pos: [f64; 2], t_dev: Ns) -> bool {
        if let Some((window, local)) = self.cached_window_at(o, pos) {
            self.reveal_hover(None, Some((o, pos)), now_ns());
            self.seat.motion_due = None;
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::Motion { local },
                time: t_dev,
            });
            return true;
        }
        if self.seat.hover_tested == Some((o, self.status.flips[o].load(Ordering::Relaxed))) {
            self.seat.motion_due = Some((o, pos, t_dev));
            return true;
        }
        false
    }

    pub(crate) fn flush_motion(&mut self) {
        if let Some((o, pos, t)) = self.seat.motion_due.take() {
            self.pointer_motion(o, pos, t);
            self.flush_deliveries();
            self.arm_dirty(now_ns());
        }
    }

    fn note_pointer_target(&mut self, o: usize, hit: Option<&Hit>, t_dev: Ns) {
        if self.seat.pointer_focus.is_some_and(|w| self.holds_lock(w)) {
            return;
        }
        let now = match hit {
            Some(&Hit::Window { window, .. }) => Some(window),
            _ => None,
        };
        if let Some(was) = self.seat.pointer_focus
            && now != Some(was)
        {
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window: was,
                ev: ProgramEv::Leave {},
                time: t_dev,
            });
        }
        match hit {
            Some(&Hit::Window {
                view, row, window, ..
            }) => {
                self.seat.pointer_focus = Some(window);
                self.seat.hover_tested = None;
                self.seat.ptr_cache = self.pointer_cache(o, view, row, window);
            }
            _ => {
                self.seat.pointer_focus = None;
                self.seat.ptr_cache = None;
                self.seat.hover_tested = Some((o, self.status.flips[o].load(Ordering::Relaxed)));
            }
        }
    }

    fn cached_window_at(&self, o: usize, pos: [f64; 2]) -> Option<(WindowId, [f32; 2])> {
        let c = self.seat.ptr_cache.as_ref()?;
        if c.output != o
            || c.flips != self.status.flips[o].load(Ordering::Relaxed)
            || !c.covers(pos)
        {
            return None;
        }
        let pl = &self.shell.placements;
        let i = c.row as usize;
        if self.window_row(c.window) != Some(c.row)
            || pl.hidden(c.row)
            || [pl.bx0[i], pl.by0[i], pl.bx1[i], pl.by1[i]] != c.bounds
        {
            return None;
        }
        let v = &self.shell.views[c.view as usize];
        if v.camera != c.camera {
            return None;
        }
        let local = self.world_to_item(c.row, view_point_with(v, &v.camera, pos))?;
        self.surfaces
            .accepts_input(c.window, local)
            .then_some((c.window, local))
    }

    fn pointer_cache(
        &self,
        o: usize,
        view: u32,
        row: Row,
        window: WindowId,
    ) -> Option<PointerCache> {
        use crate::geom::DRect;
        let pl = &self.shell.placements;
        let v = &self.shell.views[view as usize];
        let i = row as usize;
        if v.camera.rot != 0.0 || pl.resolved[i].is_rotated() || self.is_spatial(view) {
            return None;
        }
        let device = |v: &crate::shell::view::View, j: usize| {
            let r = v.device_rect(
                &DRect {
                    x0: pl.bx0[j],
                    y0: pl.by0[j],
                    x1: pl.bx1[j],
                    y1: pl.by1[j],
                },
                0,
            );
            [r.x0 as f64, r.y0 as f64, r.x1 as f64, r.y1 as f64]
        };
        let meets =
            |a: &[f64; 4], b: &[f64; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
        let t = v.target;
        let own = device(v, i);
        let rect = [
            own[0].max(t.x0 as f64),
            own[1].max(t.y0 as f64),
            own[2].min(t.x1 as f64),
            own[3].min(t.y1 as f64),
        ];
        let mut above = Vec::new();
        let k = v.visible.iter().position(|r| r.row == row)?;
        let takes = |r: &crate::shell::view::VisRow| {
            r.lod != Lod::Hidden && pl.content[r.row as usize] != ContentRef::None
        };
        for r in &v.visible[k + 1..] {
            let b = device(v, r.row as usize);
            if takes(r) && meets(&b, &rect) {
                above.push(b);
            }
        }
        let views = &self.outputs[o].views;
        let at = views.iter().position(|&x| x == view)?;
        for &w in &views[at + 1..] {
            let vw = &self.shell.views[w as usize];
            for r in &vw.visible {
                let b = device(vw, r.row as usize);
                if takes(r) && meets(&b, &rect) {
                    above.push(b);
                }
            }
        }
        Some(PointerCache {
            output: o,
            window,
            row,
            view,
            rect,
            above,
            flips: self.status.flips[o].load(Ordering::Relaxed),
            bounds: [pl.bx0[i], pl.by0[i], pl.bx1[i], pl.by1[i]],
            camera: v.camera,
        })
    }

    fn pointer_window(&self, o: usize, pos: [f64; 2]) -> Option<WindowId> {
        if let Grab::Program { window, .. } = self.seat.grab {
            return Some(window);
        }
        if let Some((window, _)) = self.cached_window_at(o, pos) {
            return Some(window);
        }
        if self.seat.hover_tested == Some((o, self.status.flips[o].load(Ordering::Relaxed))) {
            return None;
        }
        match self.hit(o, pos) {
            Some(Hit::Window { window, .. }) => Some(window),
            _ => None,
        }
    }

    fn pointer_relative(
        &mut self,
        o: usize,
        pos: [f64; 2],
        delta: [f64; 2],
        unaccel: [f64; 2],
        t_dev: Ns,
    ) -> Option<[f64; 2]> {
        let window = match self
            .seat
            .pointer_focus
            .filter(|w| self.seat.constraints.contains_key(w))
        {
            Some(w) => Some(w),
            None => self.pointer_window(o, self.seat.pos),
        };
        if let Some(w) = window {
            let ev = ProgramEv::RelativeMotion {
                delta,
                unaccel,
                time_us: t_dev / 1_000,
            };
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window: w,
                ev,
                time: t_dev,
            });
        }
        let Some(w) = window else {
            return Some(pos);
        };
        match self.seat.constraints.get(&w) {
            Some(PointerConstraint::Lock) => None,
            Some(PointerConstraint::Confine { region }) => self.confined_point(o, w, region, pos),
            None => Some(pos),
        }
    }

    fn pointer_program(&self) -> Option<WindowId> {
        match self.seat.grab {
            Grab::Program { window, .. } => Some(window),
            _ => self.seat.pointer_focus,
        }
    }

    fn confining_window(&self) -> Option<WindowId> {
        if self.seat.constraints.is_empty() {
            return None;
        }
        let w = self.pointer_program()?;
        self.seat.constraints.contains_key(&w).then_some(w)
    }

    fn holds_lock(&self, window: WindowId) -> bool {
        matches!(
            self.seat.constraints.get(&window),
            Some(PointerConstraint::Lock)
        )
    }

    fn confined_motion(&mut self, o: usize, pos: [f64; 2], t_dev: Ns) -> bool {
        let Some(w) = self.confining_window() else {
            return false;
        };
        let Some(local) = self.window_local_at(o, pos, w) else {
            return false;
        };
        self.seat.motion_due = None;
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window: w,
            ev: ProgramEv::Motion { local },
            time: t_dev,
        });
        true
    }

    fn confined_hit(&self, o: usize, pos: [f64; 2]) -> Option<Hit> {
        let window = self.confining_window()?;
        let row = self.window_row(window)?;
        let view = self.view_of_row(o, row)?;
        let world = self.view_point(view, pos);
        let local = self.world_to_item(row, world)?;
        let h = self.shell.placements.half_ext[row as usize];
        let inside =
            local[0] >= 0.0 && local[1] >= 0.0 && local[0] <= 2.0 * h[0] && local[1] <= 2.0 * h[1];
        if inside {
            return Some(Hit::Window {
                view,
                world,
                row,
                window,
                local,
            });
        }
        self.holds_lock(window).then(|| Hit::Window {
            view,
            world,
            row,
            window,
            local: [
                local[0].clamp(0.0, 2.0 * h[0]),
                local[1].clamp(0.0, 2.0 * h[1]),
            ],
        })
    }

    pub(crate) fn gate_allows(&self, hit: &Hit, g: Gesture) -> bool {
        let Some(allow) = &self.screen.gate else {
            return true;
        };
        match *hit {
            Hit::Window { .. } => g == Gesture::Content,
            Hit::Background { .. } => g == Gesture::Pan,
            Hit::Item { item, region, .. } => {
                if g == Gesture::Content && region.is_some_and(|r| r.2 & hit_flags::NAVIGATE != 0) {
                    return true;
                }
                match allow.iter().find(|(i, _)| *i == item) {
                    Some((_, None)) => true,
                    Some((_, Some(node))) => {
                        g == Gesture::Content && region.is_some_and(|r| r.0 == *node)
                    }
                    None => false,
                }
            }
        }
    }

    fn constrained_motion(&self, o: usize, pos: [f64; 2]) -> Option<[f64; 2]> {
        let Some(w) = self
            .pointer_program()
            .filter(|_| !self.seat.constraints.is_empty())
        else {
            return Some(pos);
        };
        match self.seat.constraints.get(&w) {
            Some(PointerConstraint::Lock) => None,
            Some(PointerConstraint::Confine { region }) => {
                Some(self.confined_point(o, w, region, pos).unwrap_or(pos))
            }
            None => Some(pos),
        }
    }

    fn confined_point(
        &self,
        o: usize,
        w: WindowId,
        region: &[[f32; 4]],
        pos: [f64; 2],
    ) -> Option<[f64; 2]> {
        let row = self.window_row(w)?;
        let view = self.view_of_row(o, row)?;
        let local = self.world_to_item(row, self.view_point(view, pos))?;
        let h = self.shell.placements.half_ext[row as usize];
        let q = confine(local, region, [2.0 * h[0], 2.0 * h[1]]);
        if q == local {
            return Some(pos);
        }
        Some(self.item_to_device(row, view, q))
    }

    fn item_to_device(&self, row: Row, view: u32, q: [f32; 2]) -> [f64; 2] {
        let r = self.shell.placements.root(row);
        let origin = [
            r.cell[0] as f64 * 64.0 + r.off[0] as f64,
            r.cell[1] as f64 * 64.0 + r.off[1] as f64,
        ];
        let world = [
            origin[0] + r.m0[0] as f64 * q[0] as f64 + r.m1[0] as f64 * q[1] as f64,
            origin[1] + r.m0[1] as f64 * q[0] as f64 + r.m1[1] as f64 * q[1] as f64,
        ];
        let v = &self.shell.views[view as usize];
        let t = v.target;
        let ppu = v.px_per_unit();
        let (s, c) = (v.camera.rot as f64).sin_cos();
        let (dx, dy) = (world[0] - v.camera.centre[0], world[1] - v.camera.centre[1]);
        [
            t.x0 as f64 + t.width() as f64 * 0.5 + (c * dx + s * dy) * ppu,
            t.y0 as f64 + t.height() as f64 * 0.5 + (-s * dx + c * dy) * ppu,
        ]
    }

    fn confine_device_rects(
        &self,
        o: usize,
        w: WindowId,
        region: &[[f32; 4]],
        out: &mut Vec<[f64; 4]>,
    ) {
        let (Some(row), Some(view)) = (
            self.window_row(w),
            self.window_row(w).and_then(|r| self.view_of_row(o, r)),
        ) else {
            return;
        };
        let h = self.shell.placements.half_ext[row as usize];
        let whole = [[0.0, 0.0, 2.0 * h[0], 2.0 * h[1]]];
        let rects: &[[f32; 4]] = if region.is_empty() { &whole } else { region };
        let bounds = |r: &[f32; 4]| {
            let corners = [
                [r[0], r[1]],
                [r[0] + r[2], r[1]],
                [r[0], r[1] + r[3]],
                [r[0] + r[2], r[1] + r[3]],
            ]
            .map(|q| self.item_to_device(row, view, q));
            let x = corners.map(|c| c[0]);
            let y = corners.map(|c| c[1]);
            [
                x.iter().copied().fold(f64::INFINITY, f64::min),
                y.iter().copied().fold(f64::INFINITY, f64::min),
                x.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                y.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            ]
        };
        let shown = bounds(&whole[0]);
        let t = self.shell.views[view as usize].target;
        let clip = [
            shown[0].max(t.x0 as f64),
            shown[1].max(t.y0 as f64),
            shown[2].min(t.x1 as f64),
            shown[3].min(t.y1 as f64),
        ];
        for r in rects {
            let b = bounds(r);
            let b = [
                b[0].max(clip[0]),
                b[1].max(clip[1]),
                b[2].min(clip[2]),
                b[3].min(clip[3]),
            ];
            if b[2] > b[0] && b[3] > b[1] {
                out.push(b);
            }
        }
    }

    fn sync_host_constraint(&mut self) {
        let o = self.seat.output;
        let mut rects = std::mem::take(&mut self.seat.confine_scratch);
        rects.clear();
        let want = match self
            .pointer_program()
            .and_then(|w| self.seat.constraints.get(&w).map(|c| (w, c)))
        {
            Some((_, PointerConstraint::Lock)) => Some(false),
            Some((w, PointerConstraint::Confine { region })) => {
                self.confine_device_rects(o, w, region, &mut rects);
                Some(true)
            }
            None => None,
        };
        let same = match (&self.seat.host_constraint, want) {
            (None, None) => true,
            (Some((was, HostConstraintSent::Lock)), Some(false)) => *was == o,
            (Some((was, HostConstraintSent::Confine(r))), Some(true)) => *was == o && *r == rects,
            _ => false,
        };
        if !same {
            if let Some((was, _)) = self.seat.host_constraint.take()
                && (want.is_none() || was != o)
            {
                self.host.set_pointer_constraint(was, None);
            }
            self.seat.host_constraint = match want {
                Some(false) => {
                    self.host
                        .set_pointer_constraint(o, Some(HostConstraint::Lock));
                    Some((o, HostConstraintSent::Lock))
                }
                Some(true) => {
                    self.host
                        .set_pointer_constraint(o, Some(HostConstraint::Confine(&rects)));
                    Some((o, HostConstraintSent::Confine(rects.clone())))
                }
                None => None,
            };
        }
        self.seat.confine_scratch = rects;
    }

    pub fn set_pointer_constraint(
        &mut self,
        window: WindowId,
        constraint: Option<PointerConstraint>,
    ) {
        self.seat.ptr_cache = None;
        match constraint {
            Some(c) => {
                self.constrain_waiting_motion(window, &c);
                if matches!(c, PointerConstraint::Lock)
                    && matches!(self.seat.grab, Grab::None | Grab::Program { .. })
                {
                    self.seat.pointer_focus = Some(window);
                    if let Some((item, node)) = self.seat.hover.take() {
                        self.send_pointer(item, node, 0, PointerKind::Leave, [0.0, 0.0], now_ns());
                    }
                }
                self.seat.constraints.insert(window, c);
            }
            None => {
                self.seat.constraints.remove(&window);
            }
        }
        self.sync_host_constraint();
    }

    fn constrain_waiting_motion(&mut self, window: WindowId, c: &PointerConstraint) {
        match c {
            PointerConstraint::Lock => self.seat.program.retain(|i| {
                i.window != window
                    || !matches!(i.ev, ProgramEv::Motion { .. } | ProgramEv::Leave { .. })
            }),
            PointerConstraint::Confine { region } => {
                let Some(row) = self.window_row(window) else {
                    return;
                };
                let h = self.shell.placements.half_ext[row as usize];
                for i in self.seat.program.iter_mut().filter(|i| i.window == window) {
                    if let ProgramEv::Motion { local } = &mut i.ev {
                        *local = confine(*local, region, [2.0 * h[0], 2.0 * h[1]]);
                    }
                }
            }
        }
    }

    pub fn set_program_cursor(&mut self, window: WindowId, cursor: ProgramCursor) {
        self.seat.program_cursors.insert(window, cursor);
        self.sync_host_cursor();
    }

    fn hover_region(&mut self, now: Option<(ItemId, NodeRef, u32)>) {
        let was = self.seat.hover_region;
        if was.map(|(i, n, _)| (i, n)) == now.map(|(i, n, _)| (i, n)) {
            return;
        }
        if let Some((item, node, bind_gen)) = was {
            self.send_ui(UiEvent::Hover {
                item,
                node,
                bind_gen,
                on: false,
            });
        }
        if let Some((item, node, bind_gen)) = now {
            self.send_ui(UiEvent::Hover {
                item,
                node,
                bind_gen,
                on: true,
            });
        }
        self.seat.hover_region = now;
    }

    fn pointer_left(&mut self, t_dev: Ns) {
        self.cancel_kanban_drag();
        self.cancel_live_rect();
        if self.seat.grab != Grab::None {
            return;
        }
        self.seat.motion_due = None;
        if let Some((item, node)) = self.seat.hover.take() {
            self.send_pointer(item, node, 0, PointerKind::Leave, [0.0, 0.0], t_dev);
        }
        self.reveal_hover(None, None, now_ns());
        self.tooltip_hover(None);
        self.hover_region(None);
        if self.seat.pointer_focus.is_some_and(|w| self.holds_lock(w)) {
            return;
        }
        self.seat.cursor = CursorShape::Default;
        if let Some(w) = self.seat.pointer_focus.take() {
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window: w,
                ev: ProgramEv::Leave {},
                time: t_dev,
            });
        }
        self.seat.ptr_cache = None;
        self.seat.hover_tested = None;
        self.sync_host_constraint();
    }

    pub(crate) fn input_window_unmapped(&mut self, window: WindowId) {
        self.guest_window_gone(window);
        if let Some(row) = self.window_row(window) {
            self.focus_away(row, Target::None);
            self.stop_following(row);
            self.unselect_row(row);
            self.clear_pin(row);
            self.shell.tiling.forget_row(row);
            self.sizing_forget(row);
        }
        self.window_pins_unmapped(window);
        self.window_parents_unmapped(window);
        self.seat.constraints.remove(&window);
        self.seat.program_cursors.remove(&window);
        if matches!(self.seat.grab, Grab::Program { window: w, .. } if w == window) {
            self.seat.grab = Grab::None;
        }
        if self.seat.pointer_focus == Some(window) {
            self.seat.pointer_focus = None;
            self.seat.ptr_cache = None;
            self.seat.hover_tested = None;
        }
        self.sync_host_constraint();
        self.sync_host_cursor();
    }

    pub fn close_windows(&mut self, windows: &[WindowId]) {
        for &window in windows {
            if self
                .surfaces
                .windows
                .get(window as usize)
                .is_some_and(|w| w.mapped)
            {
                self.seat.program.push(ProgramInput {
                    seq: self.input_seq,
                    window,
                    ev: ProgramEv::Close {},
                    time: now_ns(),
                });
            } else {
                self.counters.requests_ignored += 1;
            }
        }
    }

    pub fn set_program_drag(&mut self, on: bool) {
        self.seat.program_drag = on;
        if !on {
            self.end_canvas_drag(None);
            return;
        }
        self.seat.hover = None;
    }

    fn companions(&self, o: usize, row: Row) -> Vec<(Row, u32, [f64; 2])> {
        let rows: &[Row] = if self.seat.selection.contains(row) {
            self.seat.selection.rows()
        } else {
            match self.shell.groups.of(row) {
                Some(g) => self.shell.groups.members(g),
                None => return Vec::new(),
            }
        };
        let pl = &self.shell.placements;
        rows.iter()
            .copied()
            .filter(|&r| r != row && (r as usize) < pl.flags.len() && !pl.hidden(r))
            .filter_map(|r| {
                let v = self.view_of_row(o, r)?;
                let p = pl.resolved[r as usize].pos;
                Some((r, v, [p[0], p[1]]))
            })
            .collect()
    }

    fn move_companions(&mut self, row: Row, view: u32, start: [f64; 2]) {
        let p = self.shell.placements.resolved[row as usize].pos;
        let v = &self.shell.views[view as usize];
        let (s, c) = (v.camera.rot as f64).sin_cos();
        let k = v.px_per_unit();
        let (dx, dy) = ((p[0] - start[0]) * k, (p[1] - start[1]) * k);
        let dev = [c * dx + s * dy, -s * dx + c * dy];
        for i in 0..self.seat.moving.len() {
            let (r, cv, c0) = self.seat.moving[i];
            let w = &self.shell.views[cv as usize];
            let (s2, c2) = (w.camera.rot as f64).sin_cos();
            let k2 = w.px_per_unit().max(1e-12);
            self.move_row(
                r,
                c0[0] + (c2 * dev[0] - s2 * dev[1]) / k2,
                c0[1] + (s2 * dev[0] + c2 * dev[1]) / k2,
            );
            self.hold_moved(r);
        }
    }

    fn resize_companions(
        &mut self,
        view: u32,
        tl0: [f64; 2],
        size0: [f32; 2],
        tl1: [f64; 2],
        size1: [f32; 2],
    ) {
        let f = [
            f64::from(size1[0]) / f64::from(size0[0]).max(1e-6),
            f64::from(size1[1]) / f64::from(size0[1]).max(1e-6),
        ];
        let fixed =
            |k: usize| ((1.0 - f[k]).abs() > 1e-9).then(|| (tl1[k] - tl0[k] * f[k]) / (1.0 - f[k]));
        let (fx, fy) = (fixed(0), fixed(1));
        let anchor = [fx.unwrap_or(tl0[0]), fy.unwrap_or(tl0[1])];
        let anchor_dev = self.world_to_device(view, anchor);
        let rot = f64::from(self.shell.views[view as usize].camera.rot);
        let now = now_ns();
        for i in 0..self.seat.resizing.len() {
            let (r, w, c0, s0) = self.seat.resizing[i];
            if self.shell.placements.flags[r as usize] & crate::shell::placements::pl_flags::REMOVED
                != 0
            {
                continue;
            }
            let a = if w == view {
                anchor
            } else {
                self.view_point(w, anchor_dev)
            };
            let m = figure_scaling(
                [fx.map_or(1.0, |_| f[0]), fy.map_or(1.0, |_| f[1])],
                f64::from(self.shell.views[w as usize].camera.rot) - rot,
            );
            let d = [c0[0] - a[0], c0[1] - a[1]];
            let c = [
                a[0] + m[0][0] * d[0] + m[0][1] * d[1],
                a[1] + m[1][0] * d[0] + m[1][1] * d[1],
            ];
            let (hw, hh) = (f64::from(s0[0]) * 0.5, f64::from(s0[1]) * 0.5);
            let size = [
                (2.0 * (m[0][0].abs() * hw + m[0][1].abs() * hh)).max(1.0) as f32,
                (2.0 * (m[1][0].abs() * hw + m[1][1].abs() * hh)).max(1.0) as f32,
            ];
            match self.shell.placements.content[r as usize] {
                ContentRef::Native(item) => self.resize_item_quietly(item, size, c, now),
                _ => self.resize_row(r, size, c),
            }
            self.hold_moved(r);
            self.hold_resized(r);
        }
    }

    fn resize_item_quietly(&mut self, item: ItemId, size: [f32; 2], centre: [f64; 2], now: Ns) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        self.hold_back_row(row);
        let old = self.row_text_bounds(row);
        self.damage_row(row, &old);
        let h = self.shell.placements.half_ext[row as usize];
        self.shell.placements.half_ext[row as usize] = [size[0] * 0.5, size[1] * 0.5, h[2]];
        self.move_item(item, centre[0], centre[1]);
        self.selected_resized(row);
        if !self.seat.configures.contains(&item) {
            self.seat.configures.push(item);
        }
        self.seat
            .configure_at
            .get_or_insert(now + CONFIGURE_EVERY_NS);
    }

    pub(crate) fn flush_configures(&mut self, now: bool) {
        let Some(at) = self.seat.configure_at else {
            return;
        };
        if !now && now_ns() < at {
            return;
        }
        self.seat.configure_at = None;
        for item in std::mem::take(&mut self.seat.configures) {
            let Some(row) = self.item_row(item) else {
                continue;
            };
            let h = self.shell.placements.half_ext[row as usize];
            let it = &mut self.items[item as usize];
            it.size_serial += 1;
            let size_serial = it.size_serial;
            self.links.ui_tx.send(UiEvent::Configure {
                item,
                size_serial,
                size: [2.0 * h[0], 2.0 * h[1]],
                px_per_logical: 1.0,
            });
        }
    }

    pub(crate) fn world_to_device(&self, view: u32, w: [f64; 2]) -> [f64; 2] {
        let v = &self.shell.views[view as usize];
        let t = v.target;
        let ppu = v.px_per_unit();
        let (s, c) = (v.camera.rot as f64).sin_cos();
        let (dx, dy) = (w[0] - v.camera.centre[0], w[1] - v.camera.centre[1]);
        [
            t.x0 as f64 + t.width() as f64 * 0.5 + (c * dx + s * dy) * ppu,
            t.y0 as f64 + t.height() as f64 * 0.5 + (-s * dx + c * dy) * ppu,
        ]
    }

    fn rows_inside(&self, view: u32, r: [f64; 4]) -> Vec<Row> {
        let pl = &self.shell.placements;
        let Some(ws) = self
            .shell
            .workspaces
            .get(self.shell.views[view as usize].workspace as usize)
        else {
            return Vec::new();
        };
        ws.z_list
            .iter()
            .copied()
            .filter(|&row| {
                let i = row as usize;
                if pl.hidden(row) || pl.content[i] == ContentRef::None {
                    return false;
                }
                if ws.spatial.is_some() {
                    let [x, y, z] = pl.resolved[i].pos;
                    let floor=self.selection_plane(pl.workspace[i], [x,y,z]);
                    return (z - floor - ws.view3d.working_plane).abs() <= ws.view3d.selection_depth * 0.5
                        && x >= r[0]
                        && x <= r[2]
                        && y >= r[1]
                        && y <= r[3];
                }
                pl.bx0[i] >= r[0] && pl.by0[i] >= r[1] && pl.bx1[i] <= r[2] && pl.by1[i] <= r[3]
            })
            .collect()
    }

    pub(crate) fn damage_world_border(&mut self, ws: u8, r: [f64; 4]) {
        let Some(w) = self.shell.workspaces.get(ws as usize) else {
            return;
        };
        for &v in &w.shown_by {
            let view = &self.shell.views[v as usize];
            let d = view.device_rect(
                &crate::geom::DRect {
                    x0: r[0],
                    y0: r[1],
                    x1: r[2],
                    y1: r[3],
                },
                0,
            );
            let m = 2;
            let strips = [
                crate::geom::IRect {
                    x0: d.x0 - m,
                    y0: d.y0 - m,
                    x1: d.x1 + m,
                    y1: d.y0 + m,
                },
                crate::geom::IRect {
                    x0: d.x0 - m,
                    y0: d.y1 - m,
                    x1: d.x1 + m,
                    y1: d.y1 + m,
                },
                crate::geom::IRect {
                    x0: d.x0 - m,
                    y0: d.y0 - m,
                    x1: d.x0 + m,
                    y1: d.y1 + m,
                },
                crate::geom::IRect {
                    x0: d.x1 - m,
                    y0: d.y0 - m,
                    x1: d.x1 + m,
                    y1: d.y1 + m,
                },
            ];
            let o = view.output as usize;
            let target = view.target;
            let out = &mut self.outputs[o];
            for s in strips {
                out.damage.add(s.intersect(&target), u32::MAX);
            }
            out.dirty = true;
        }
    }

    pub(crate) fn cancel_live_rect(&mut self) {
        if let Some(before) = self.seat.select_before.take() {
            self.set_selected(&before);
            if let Grab::Select { view, .. } = self.seat.grab {
                self.set_live_rect(view, None);
                self.seat.grab = Grab::None;
            }
        }
    }

    pub fn drag_out(
        &mut self,
        item: ItemId,
        node: NodeRef,
        offer: Vec<lince_wire::DragData>,
        actions: lince_wire::DragActions,
    ) {
        let Grab::Content {
            item: held,
            node: pressed,
            bind_gen,
            ..
        } = self.seat.grab
        else {
            self.counters.requests_ignored += 1;
            return;
        };
        if held != item || pressed != node || offer.is_empty() || self.seat.program_drag {
            self.counters.requests_ignored += 1;
            return;
        }
        let t = now_ns();
        self.send_pointer(item, node, bind_gen, PointerKind::Cancel, [0.0, 0.0], t);
        self.seat.grab = Grab::None;
        self.seat.hover = None;
        self.seat.program_drag = true;
        self.seat.canvas_drag = Some(item);
        self.seat.cursor = CursorShape::Grabbing;
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window: NO_WINDOW,
            ev: ProgramEv::CanvasDrag {
                offer: offer.into(),
                actions,
            },
            time: t,
        });
    }

    fn end_canvas_drag(&mut self, dropped: Option<lince_wire::DropAt>) {
        if let Some(item) = self.seat.canvas_drag.take() {
            self.seat.canvas_drag_over = None;
            self.seat.cursor = CursorShape::Default;
            self.send_ui(UiEvent::DragOutEnded { item, dropped });
        }
    }

    fn hold_canvas_drop(&mut self) {
        let Some(item) = self.seat.canvas_drag.take() else {
            return;
        };
        self.seat.canvas_drag_over = None;
        self.seat.cursor = CursorShape::Default;
        if let Some(old) = self.seat.canvas_drop.replace(item) {
            self.send_ui(UiEvent::DragOutFinished {
                item: old,
                action: None,
            });
        }
    }

    pub fn canvas_drag_target(&mut self, action: Option<lince_wire::DropAction>) {
        if self.seat.canvas_drag.is_none() || self.seat.canvas_drag_over.is_none() {
            self.counters.requests_ignored += 1;
            return;
        }
        let shape = match action {
            Some(lince_wire::DropAction::Copy) => CursorShape::Grabbing,
            Some(lince_wire::DropAction::Move) => CursorShape::Move,
            None => CursorShape::NotAllowed,
        };
        if self.seat.cursor != shape {
            self.seat.cursor = shape;
            self.arm_dirty(now_ns());
        }
    }

    pub fn canvas_drag_finished(&mut self, action: Option<lince_wire::DropAction>) {
        let Some(item) = self.seat.canvas_drop.take() else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.send_ui(UiEvent::DragOutFinished { item, action });
    }

    fn drag_event(&mut self, o: usize, pos: [f64; 2], release: Option<u32>, t_dev: Ns) {
        let (over, local, under) = match self.hit(o, pos) {
            Some(Hit::Window { window, local, .. }) => (Some(window), local, None),
            Some(Hit::Item { item, .. }) => (None, [0.0, 0.0], Some(item)),
            _ => (None, [0.0, 0.0], None),
        };
        let world = self.view_at(o, pos).map_or([0.0, 0.0], |(_, w)| w);
        match release {
            None => self.drag_over_previews(o, pos),
            Some(_) => self.drag_left_previews(),
        }
        if self.seat.canvas_drag.is_some() && over != self.seat.canvas_drag_over {
            self.seat.canvas_drag_over = over;
            self.seat.cursor = CursorShape::Grabbing;
        }
        let ev = match release {
            Some(button) => {
                self.activate_output(o);
                self.seat.program_drag = false;
                self.seat.grab = Grab::None;
                ProgramEv::DragRelease {
                    over,
                    local,
                    world,
                    output: o,
                    button,
                    item: under,
                }
            }
            None => ProgramEv::DragMotion {
                over,
                local,
                world,
                output: o,
            },
        };
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window: over.unwrap_or(NO_WINDOW),
            ev,
            time: t_dev,
        });
        if release.is_some() {
            if over.is_some() {
                self.hold_canvas_drop();
            } else {
                self.end_canvas_drag(Some(lince_wire::DropAt {
                    over_item: under,
                    world,
                    output: o as u8,
                }));
            }
        }
    }

    fn pointer_gesture(&mut self, o: usize, pos: [f64; 2], g: PadGesture, t_dev: Ns) {
        if g.is_begin() {
            self.seat.gesture = if let PadGesture::SwipeBegin { fingers } = g
                && g.kept_by_stage()
                && self.shell.switching.gestures.enabled
            {
                Some(GestureAt::Kept {
                    fingers,
                    travel: [0.0; 2],
                    axis: 0,
                    view: self.view_at(o, pos).map(|(v, _)| v),
                    speed: 0.0,
                    last: t_dev,
                })
            } else {
                match self.hit(o, pos) {
                    Some(Hit::Window { window, .. }) => Some(GestureAt::Window(window)),
                    Some(Hit::Background { view, .. })
                        if matches!(g, PadGesture::PinchBegin { .. }) && self.is_spatial(view) =>
                    {
                        Some(GestureAt::PinchSpatial { view, last: 1.0 })
                    }
                    Some(Hit::Background { view, world })
                        if matches!(g, PadGesture::PinchBegin { .. }) =>
                    {
                        Some(GestureAt::Pinch {
                            view,
                            anchor: world,
                            zoom0: self.shell.views[view as usize].camera.zoom,
                        })
                    }
                    _ => None,
                }
            };
        }
        match self.seat.gesture {
            Some(GestureAt::Window(window)) => self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::Gesture { gesture: g },
                time: t_dev,
            }),
            Some(GestureAt::Pinch {
                view,
                anchor,
                zoom0,
            }) => {
                if let PadGesture::PinchUpdate { scale, .. } = g {
                    let v = &self.shell.views[view as usize];
                    let steps = (zoom0 * f64::from(scale.max(1e-3)) / v.camera.zoom).ln()
                        / crate::input::camera::WHEEL_STEP.ln();
                    let (centre, zoom) = wheel_zoom(v.camera.centre, v.camera.zoom, anchor, steps);
                    self.user_camera(view, centre, zoom);
                }
            }
            Some(GestureAt::PinchSpatial { view, last }) => {
                if let PadGesture::PinchUpdate { scale, .. } = g {
                    self.camera_pinch(view, last, scale);
                    self.seat.gesture = Some(GestureAt::PinchSpatial { view, last: scale });
                }
            }
            Some(GestureAt::Kept {
                fingers,
                travel,
                axis,
                view,
                speed,
                last,
            }) => {
                if let PadGesture::SwipeUpdate { delta } = g {
                    let k = self.shell.switching.gestures.sensitivity;
                    let delta = [delta[0] * k, delta[1] * k];
                    let t = [travel[0] + delta[0], travel[1] + delta[1]];
                    let decided = match axis {
                        0 if t[0].abs() >= SWIPE_DECIDE && t[0].abs() >= 1.5 * t[1].abs() => 1,
                        0 if t[1].abs() >= SWIPE_DECIDE && t[1].abs() >= 1.5 * t[0].abs() => 2,
                        a => a,
                    };
                    let along = if decided == 1 { delta[0] } else { delta[1] };
                    let dt = t_dev.saturating_sub(last) as f32 * 1e-9;
                    let speed = if dt > SWIPE_PAUSE_S {
                        0.0
                    } else if dt > 0.0 {
                        0.5 * speed + 0.5 * along / dt
                    } else {
                        speed
                    };
                    self.seat.gesture = Some(GestureAt::Kept {
                        fingers,
                        travel: t,
                        axis: decided,
                        view,
                        speed,
                        last: t_dev,
                    });
                    match (fingers, decided, view) {
                        (3, 1, Some(v)) => {
                            let dx = if axis == 0 { t[0] } else { delta[0] };
                            self.swipe_pan(v, pos, dx);
                        }
                        (3, 2, Some(v)) => self.slide_workspace(v, t[1], speed),
                        _ => {}
                    }
                }
            }
            None => {}
        }
        if g.is_end() {
            if let Some(GestureAt::Kept {
                fingers,
                travel,
                axis: 2,
                speed,
                last,
                ..
            }) = self.seat.gesture
            {
                let cancelled = matches!(g, PadGesture::SwipeEnd { cancelled: true });
                let speed = if t_dev.saturating_sub(last) as f32 * 1e-9 > SWIPE_PAUSE_S {
                    0.0
                } else {
                    speed
                };
                match fingers {
                    3 => self.slide_released(cancelled, speed),
                    4 if !cancelled => self.overview_swipe(o, travel[1], speed),
                    _ => {}
                }
            }
            self.seat.gesture = None;
        }
    }

    fn swipe_pan(&mut self, v: u32, pos: [f64; 2], dx: f32) {
        let scale = f64::from(self.shell.views[v as usize].px_per_logical);
        let a = self.view_point(v, pos);
        let b = self.view_point(v, [pos[0] + f64::from(dx) * scale, pos[1]]);
        let cam = self.shell.views[v as usize].camera;
        self.user_camera(
            v,
            [cam.centre[0] - (b[0] - a[0]), cam.centre[1] - (b[1] - a[1])],
            cam.zoom,
        );
    }

    pub fn touch(&mut self, o: usize, id: u32, phase: TouchPhase, pos: [f64; 2], t_dev: Ns) {
        if self.session_locked {
            if let Some(window) = self.outputs.get(o).and_then(|out| out.lock.window)
                && let Some(local) = self.window_local_at(o, pos, window)
            {
                if phase == TouchPhase::Down {
                    self.set_focus(Target::Program(window), false);
                }
                self.lock_input(window, ProgramEv::Touch { id, phase, local }, t_dev);
                self.lock_input(window, ProgramEv::TouchFrame {}, t_dev);
            }
            return;
        }
        if o >= self.outputs.len() {
            return;
        }
        self.guest_host_input(now_ns());
        if self.seat.program_drag && phase != TouchPhase::Down {
            self.drag_event(
                o,
                pos,
                (phase == TouchPhase::Up).then_some(button::LEFT),
                t_dev,
            );
            self.arm_dirty(now_ns());
            return;
        }
        let now = now_ns();
        let at = match phase {
            TouchPhase::Down => {
                self.activate_output(o);
                let at = match self.hit_displayed(o, pos) {
                    Some(Hit::Window { window, .. }) => TouchAt::Window(window),
                    Some(
                        h @ Hit::Item {
                            item,
                            region: Some((node, bind_gen, flags, ..)),
                            ..
                        },
                    ) if flags & TOUCH_CONTROL != 0 => {
                        if self.gate_allows(&h, Gesture::Content) {
                            TouchAt::Native {
                                item,
                                node,
                                bind_gen,
                                focus_on_down: native_press_focus(true, flags),
                            }
                        } else {
                            TouchAt::Nothing
                        }
                    }
                    Some(Hit::Item { .. })
                        if self.output_mode(o) == Mode::Edit
                            && self.seat.grab == Grab::None
                            && !self
                                .seat
                                .touches
                                .iter()
                                .any(|(_, a)| *a == TouchAt::Pointer) =>
                    {
                        TouchAt::Pointer
                    }
                    Some(h) if !self.shell.views[h.view() as usize].is_overlay() => {
                        TouchAt::Canvas { view: h.view() }
                    }
                    _ => TouchAt::Nothing,
                };
                self.seat.touches.retain(|(t, _)| *t != id);
                self.seat.touches.push((id, at));
                match at {
                    TouchAt::Canvas { view } => self.canvas_touch(view, id, Some(pos)),
                    TouchAt::Pointer => self.pointer_press(o, pos, button::LEFT, t_dev),
                    _ => {}
                }
                at
            }
            TouchPhase::Cancel => {
                for (tid, at) in std::mem::take(&mut self.seat.touches) {
                    match at {
                        TouchAt::Window(window) => {
                            self.seat.program.push(ProgramInput {
                                seq: self.input_seq,
                                window,
                                ev: ProgramEv::Touch {
                                    id: tid,
                                    phase: TouchPhase::Cancel,
                                    local: [0.0, 0.0],
                                },
                                time: t_dev,
                            });
                            if !self.seat.touched.contains(&window) {
                                self.seat.touched.push(window);
                            }
                        }
                        TouchAt::Native {
                            item,
                            node,
                            bind_gen,
                            ..
                        } => self.send_pointer_from(
                            PointerSource::Touch(tid),
                            item,
                            node,
                            bind_gen,
                            PointerKind::Cancel,
                            [0.0, 0.0],
                            t_dev,
                        ),
                        TouchAt::Pointer => self.pointer_release(o, pos, button::LEFT, t_dev),
                        TouchAt::Canvas { .. } | TouchAt::Nothing => {}
                    }
                }
                self.seat.canvas_touch = None;
                self.flush_deliveries();
                return;
            }
            _ => match self.seat.touches.iter().find(|(t, _)| *t == id) {
                Some(&(_, at)) => at,
                None => return,
            },
        };
        if phase == TouchPhase::Up {
            self.seat.touches.retain(|(t, _)| *t != id);
        }
        match at {
            TouchAt::Window(window) => {
                let local = self.window_local_at(o, pos, window).unwrap_or([0.0, 0.0]);
                if !self.seat.touched.contains(&window) {
                    self.seat.touched.push(window);
                }
                if phase == TouchPhase::Motion {
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Touch { id, phase, local },
                        time: t_dev,
                    });
                } else {
                    if phase == TouchPhase::Down {
                        self.set_focus(Target::Program(window), false);
                    }
                    self.input_seq += 1;
                    let ev = Ordered {
                        seq: self.input_seq,
                        time: t_dev,
                        at: Some(Target::Program(window)),
                        ev: RoutedEv::Touch { id, phase, local },
                    };
                    let mut out = std::mem::take(&mut self.seat.deliveries);
                    self.seat.router.route(ev, now, &mut out);
                    self.seat.deliveries = out;
                }
            }
            TouchAt::Native {
                item,
                node,
                bind_gen,
                focus_on_down,
            } => {
                let local = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
                let source = PointerSource::Touch(id);
                match phase {
                    TouchPhase::Motion => self.send_pointer_from(
                        source,
                        item,
                        node,
                        bind_gen,
                        PointerKind::Motion,
                        local,
                        t_dev,
                    ),
                    TouchPhase::Down | TouchPhase::Up => {
                        if phase == TouchPhase::Down && focus_on_down {
                            self.set_focus(Target::Native(item), false);
                        }
                        self.input_seq += 1;
                        let routed = if phase == TouchPhase::Down {
                            RoutedEv::Press {
                                source,
                                button: button::LEFT,
                                node,
                                bind_gen,
                                local,
                                window_local: local,
                                pen: None,
                            }
                        } else {
                            RoutedEv::Release {
                                source,
                                button: button::LEFT,
                                node,
                                bind_gen,
                                local,
                                window_local: local,
                                pen: None,
                            }
                        };
                        let ev = Ordered {
                            seq: self.input_seq,
                            time: t_dev,
                            at: Some(Target::Native(item)),
                            ev: routed,
                        };
                        let mut out = std::mem::take(&mut self.seat.deliveries);
                        self.seat.router.route(ev, now, &mut out);
                        self.seat.deliveries = out;
                    }
                    TouchPhase::Cancel => {}
                }
            }
            TouchAt::Canvas { view } => match phase {
                TouchPhase::Motion => self.canvas_touch(view, id, Some(pos)),
                TouchPhase::Up => self.canvas_touch(view, id, None),
                _ => {}
            },
            TouchAt::Pointer => match phase {
                TouchPhase::Motion => self.pointer_motion(o, pos, t_dev),
                TouchPhase::Up => self.pointer_release(o, pos, button::LEFT, t_dev),
                _ => {}
            },
            TouchAt::Nothing => {}
        }
        self.flush_deliveries();
        self.arm_dirty(now_ns());
    }

    fn canvas_touch(&mut self, view: u32, id: u32, pos: Option<[f64; 2]>) {
        let mut ct = self
            .seat
            .canvas_touch
            .take()
            .filter(|c| c.view == view)
            .unwrap_or(CanvasTouch {
                view,
                points: Vec::new(),
                anchor: [0.0; 2],
                dist0: 0.0,
                zoom0: 1.0,
            });
        let changed = match (ct.points.iter().position(|p| p.0 == id), pos) {
            (Some(k), Some(p)) => {
                ct.points[k].1 = p;
                false
            }
            (Some(k), None) => {
                ct.points.remove(k);
                true
            }
            (None, Some(p)) => {
                ct.points.push((id, p));
                true
            }
            (None, None) => false,
        };
        if ct.points.is_empty() {
            return;
        }
        let (mid, dist) = match ct.points.as_slice() {
            [(_, a)] => (*a, 0.0),
            [(_, a), (_, b), ..] => (
                [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5],
                (a[0] - b[0]).hypot(a[1] - b[1]),
            ),
            [] => return,
        };
        let cam = self.shell.views[view as usize].camera;
        if changed {
            ct.anchor = self.view_point(view, mid);
            ct.dist0 = dist;
            ct.zoom0 = cam.zoom;
        } else {
            let zoom = if ct.dist0 > 1.0 && dist > 0.0 {
                (ct.zoom0 * dist / ct.dist0).clamp(
                    crate::input::camera::ZOOM_MIN,
                    crate::input::camera::ZOOM_MAX,
                )
            } else {
                cam.zoom
            };
            let at_zero = crate::shell::view::FlatCamera {
                centre: [0.0, 0.0],
                zoom,
                ..cam
            };
            let off = view_point_with(&self.shell.views[view as usize], &at_zero, mid);
            let centre = [ct.anchor[0] - off[0], ct.anchor[1] - off[1]];
            if centre != cam.centre || zoom != cam.zoom {
                self.user_camera(view, centre, zoom);
            }
        }
        self.seat.canvas_touch = Some(ct);
    }

    pub fn touch_frame(&mut self) {
        for window in std::mem::take(&mut self.seat.touched) {
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::TouchFrame {},
                time: now_ns(),
            });
        }
    }

    fn pointer_motion(&mut self, o: usize, pos: [f64; 2], t_dev: Ns) {
        if self.record_motion(pos) {
            return;
        }
        if let Grab::PendingClick {
            hit,
            movable,
            button,
        } = self.seat.grab
        {
            if self.released_as_click(pos) {
                return;
            }
            self.seat.grab = Grab::None;
            if !movable || !self.gate_allows(&hit, Gesture::Move) {
                return;
            }
            if let Hit::Item {
                item, row, view, ..
            } = hit
                && self.item_row(item) == Some(row)
                && self.view_of_row(o, row) == Some(view)
            {
                self.press_selection(
                    Gesture::Move,
                    Some(row),
                    self.shell.views[view as usize].is_overlay(),
                    button,
                );
                self.begin_item_move(o, hit, button);
            }
        }
        match self.seat.grab {
            Grab::PendingClick { .. } => return,
            Grab::Look { view, last } => {
                self.camera_look(view, [pos[0] - last[0], pos[1] - last[1]]);
                self.seat.grab = Grab::Look { view, last: pos };
                self.seat.react(true);
            }
            Grab::Pan { view, anchor } => {
                let (_, pos) = self.grab_point(o, pos);
                let world = self.view_point(view, pos);
                let v = &self.shell.views[view as usize];
                let centre = [
                    v.camera.centre[0] + (anchor[0] - world[0]),
                    v.camera.centre[1] + (anchor[1] - world[1]),
                ];
                let zoom = v.camera.zoom;
                self.user_camera(view, centre, zoom);
            }
            Grab::Move {
                row,
                view,
                offset,
                start,
            } => {
                if self.move_kanban_plane(row, view, o, pos) {
                    return;
                }
                self.stop_drag_follow(view, row);
                let (_, pos) = self.grab_point(o, pos);
                let world = self.view_point(view, pos);
                self.move_row(row, world[0] - offset[0], world[1] - offset[1]);
                self.hold_moved(row);
                if let ContentRef::Native(item) = self.shell.placements.content[row as usize] {
                    self.anchors_ride(item);
                }
                if !self.seat.moving.is_empty() {
                    self.move_companions(row, view, start);
                }
            }
            Grab::Resize {
                row,
                view,
                edges,
                start,
                size,
                pos: p0,
            } => {
                let (_, pos) = self.grab_point(o, pos);
                let world = self.view_point(view, pos);
                let s = self.shell.placements.resolved[row as usize].scale.max(1e-6) as f64;
                let d = [
                    ((world[0] - start[0]) / s) as f32,
                    ((world[1] - start[1]) / s) as f32,
                ];
                let minimum = self.control_minimum(row).unwrap_or([48.0, 24.0]);
                let (shift, new) = gesture::resized(size, edges, d, minimum);
                let tl = [
                    p0[0] - size[0] as f64 * 0.5 * s,
                    p0[1] - size[1] as f64 * 0.5 * s,
                ];
                let c = [
                    tl[0] + (shift[0] as f64 + new[0] as f64 * 0.5) * s,
                    tl[1] + (shift[1] as f64 + new[1] as f64 * 0.5) * s,
                ];
                self.resize_row(row, new, c);
                self.hold_moved(row);
                self.hold_resized(row);
                if !self.seat.resizing.is_empty() {
                    let tl1 = [tl[0] + shift[0] as f64 * s, tl[1] + shift[1] as f64 * s];
                    self.resize_companions(view, tl, size, tl1, new);
                }
            }
            Grab::Content {
                item,
                node,
                bind_gen,
                ..
            } => {
                let (o, pos) = self.grab_point(o, pos);
                if let Some(local) = self.item_local_at(o, pos, item) {
                    self.input_seq += 1;
                    let seq = self.input_seq;
                    self.links.ui_tx.send(UiEvent::Pointer {
                        seq,
                        source: PointerSource::Mouse,
                        item,
                        node,
                        bind_gen,
                        kind: PointerKind::Motion,
                        local,
                        mods: self.seat.mods,
                        pen: None,
                        time: t_dev,
                    });
                }
            }
            Grab::Program { window, .. } => {
                let (o, pos) = self.grab_point(o, pos);
                if let Some(local) = self.window_local_at(o, pos, window) {
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Motion { local },
                        time: t_dev,
                    });
                }
            }
            Grab::Select { view, start, .. } => {
                if self.seat.select_before.is_some() || !self.released_as_click(pos) {
                    if self.seat.select_before.is_none() {
                        self.seat.select_before = Some(self.seat.selection.rows().to_vec());
                        self.set_focus(Target::None, false);
                    }
                    let now = self.view_point(view, pos);
                    let rect = if self.spatial.view(view).is_some() {
                        let Some(rect) = self.working_rectangle(view, self.seat.press_at, pos)
                        else {
                            return;
                        };
                        rect
                    } else {
                        [
                            start[0].min(now[0]),
                            start[1].min(now[1]),
                            start[0].max(now[0]),
                            start[1].max(now[1]),
                        ]
                    };
                    let rows = self.with_groups(&self.rows_inside(view, rect));
                    self.set_selected(&rows);
                    self.set_live_rect(view, Some(rect));
                }
            }
            Grab::PreviewDrag { .. } => {}
            Grab::Value {
                item,
                node,
                bind_gen,
                button,
                track,
                rect,
                space,
                last,
            } => {
                let q = self.node_local_at(o, pos, item, space);
                let f = track.fraction(rect, q);
                if f != last {
                    self.seat.grab = Grab::Value {
                        item,
                        node,
                        bind_gen,
                        button,
                        track,
                        rect,
                        space,
                        last: f,
                    };
                    self.move_thumb(item, &track, f);
                    self.seat.value_move = Some((item, node, bind_gen, f));
                    self.seat.react(true);
                }
            }
            Grab::None => {
                let hit = self.hit(o, pos);
                self.seat.motion_due = None;
                self.note_pointer_target(o, hit.as_ref(), t_dev);
                self.pointer_over(match hit {
                    Some(Hit::Item { row, .. } | Hit::Window { row, .. }) => Some(row),
                    _ => None,
                });
                let hit_item = match hit {
                    Some(Hit::Item { item, .. }) => Some(item),
                    _ => None,
                };
                self.reveal_hover(hit_item, Some((o, pos)), now_ns());
                let tip = match hit {
                    Some(Hit::Item {
                        item,
                        region: Some((node, bind_gen, flags, ..)),
                        ..
                    }) if flags & hit_flags::TOOLTIP != 0 => Some((item, node, bind_gen)),
                    _ => None,
                };
                self.tooltip_hover(tip);
                let hovered = match hit {
                    Some(Hit::Item {
                        item,
                        region: Some((node, bind_gen, flags, ..)),
                        ..
                    }) if flags & hit_flags::HOVER != 0 => Some((item, node, bind_gen)),
                    _ => None,
                };
                self.hover_region(hovered);
                let (hover, cursor) = match hit {
                    Some(Hit::Item {
                        item,
                        region: Some((node, _, flags, _, cursor, _)),
                        ..
                    }) => (
                        (flags & hit_flags::WANTS_MOTION != 0).then_some((item, node)),
                        cursor,
                    ),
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
                } else if let (
                    Some((item, node)),
                    Some(Hit::Item {
                        region: Some((_, _, _, q, _, _)),
                        ..
                    }),
                ) = (hover, hit)
                {
                    self.send_pointer(item, node, 0, PointerKind::Motion, q, t_dev);
                }
                if let Some(Hit::Window { window, local, .. }) = hit {
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Motion { local },
                        time: t_dev,
                    });
                }
            }
        }
    }

    pub(crate) fn send_pointer(
        &mut self,
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        kind: PointerKind,
        local: [f32; 2],
        t_dev: Ns,
    ) {
        self.send_pointer_from(
            PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind,
            local,
            t_dev,
        );
    }

    #[allow(clippy::too_many_arguments, reason = "the fields of one pointer event")]
    fn send_pointer_from(
        &mut self,
        source: PointerSource,
        item: ItemId,
        node: NodeRef,
        bind_gen: u32,
        kind: PointerKind,
        local: [f32; 2],
        t_dev: Ns,
    ) {
        self.input_seq += 1;
        let seq = self.input_seq;
        self.links.ui_tx.send(UiEvent::Pointer {
            seq,
            source,
            item,
            node,
            bind_gen,
            kind,
            local,
            mods: self.seat.mods,
            pen: None,
            time: t_dev,
        });
    }

    fn grab_point(&self, o: usize, pos: [f64; 2]) -> (usize, [f64; 2]) {
        let source = self.seat.press_output;
        if o == source {
            return (o, pos);
        }
        let (Some(current), Some(origin)) =
            (self.output_rects().nth(o), self.output_rects().nth(source))
        else {
            return (o, pos);
        };
        let current_scale = f64::from(self.outputs[o].desc.scale);
        let source_scale = f64::from(self.outputs[source].desc.scale);
        let point = std::array::from_fn(|i| {
            (current[i] - origin[i] + pos[i] / current_scale) * source_scale
        });
        (source, point)
    }

    pub(crate) fn item_local_at(&self, o: usize, pos: [f64; 2], item: ItemId) -> Option<[f32; 2]> {
        let row = self.item_row(item)?;
        let world = self.view_point(self.view_of_row(o, row)?, pos);
        self.world_to_item(row, world)
    }

    fn window_local_at(&self, o: usize, pos: [f64; 2], window: WindowId) -> Option<[f32; 2]> {
        let row = self.window_row(window)?;
        let world = self.view_point(self.view_of_row(o, row)?, pos);
        self.world_to_item(row, world)
    }

    pub(super) fn press_hit(&self, o: usize, pos: [f64; 2]) -> Option<Hit> {
        self.press_hit_for(o, pos, HitTest::Pointer)
    }

    fn press_hit_for(&self, o: usize, pos: [f64; 2], test: HitTest) -> Option<Hit> {
        self.confined_hit(o, pos)
            .or_else(|| self.hit_displayed_for(o, pos, test))
    }

    fn pointer_press(&mut self, o: usize, pos: [f64; 2], btn: u32, t_dev: Ns) {
        if matches!(
            self.seat.grab,
            Grab::Move { .. } | Grab::Resize { .. } | Grab::Pan { .. }
        ) {
            return;
        }
        self.activate_output(o);
        self.cancel_kanban_drag();
        self.seat.drag_button = 0;
        let drag = self.seat.bindings.drag(self.seat.mods, btn);
        let test = if (btn == button::RIGHT && self.seat.mods.0 & Mods::CTRL == 0)
            || (btn == button::LEFT && self.output_mode(o) == Mode::Edit)
            || drag.is_some()
        {
            HitTest::Drag
        } else {
            HitTest::Pointer
        };
        let Some(hit) = self.press_hit_for(o, pos, test) else {
            return;
        };
        let view = hit.view();
        if btn==button::LEFT && self.output_mode(o)==Mode::Normal && self.seat.mods.0==0
            && matches!(hit,Hit::Background{..}) && self.is_spatial(view){
            self.approach_click(view,pos);
        }
        let ppu = self.shell.views[view as usize].px_per_unit() as f32;
        let keep_selection = !self.seat.selection.rows().is_empty()
            && matches!(hit, Hit::Item { region: Some((_, _, flags, ..)), .. }
            if flags & hit_flags::KEEP_SELECTION != 0);
        let under = match hit {
            Hit::Background { .. } => Under::Background,
            Hit::Item { row, local, .. } | Hit::Window { row, local, .. } => {
                let h = self.shell.placements.half_ext[row as usize];
                let s = self.shell.placements.resolved[row as usize].scale;
                let (control, handles_right_click) = match hit {
                    Hit::Window { window, .. } => {
                        let interactive = self.window_focused_or_panel(window);
                        (interactive, interactive)
                    }
                    Hit::Item {
                        item,
                        region: Some((_, _, flags, ..)),
                        ..
                    } => (
                        flags & (hit_flags::CLICK | hit_flags::TEXT | hit_flags::FOCUSABLE) != 0
                            && (keep_selection
                                || self.shell.views[view as usize].is_overlay()
                                || self.has_edit_body(o, item)),
                        false,
                    ),
                    _ => (false, false),
                };
                Under::Item {
                    size: [2.0 * h[0], 2.0 * h[1]],
                    at: local,
                    units_per_px: 1.0 / (ppu * s).max(1e-6),
                    tiled: self.shell.tiling.strip_rows.contains(&row),
                    handles_right_click,
                    control,
                }
            }
        };
        let g = if matches!(hit, Hit::Item { row, .. } if self.workspace_control_locked(row)) {
            Gesture::Content
        } else {
            gesture::decide(self.output_mode(o), btn, self.seat.mods, under, drag)
        };
        let menu = btn == button::RIGHT
            && drag.is_none()
            && self.seat.mods.0 & (Mods::CTRL | Mods::ALT | Mods::SHIFT | Mods::SUPER) == 0
            && matches!(hit, Hit::Item {region: Some((_, _, flags, ..)), ..} if flags & hit_flags::CONTEXT != 0);
        if !self.gate_allows(&hit, if menu { Gesture::Content } else { g }) {
            self.counters.inputs_dropped += 1;
            return;
        }
        if self.record_press(hit, btn, pos) {
            return;
        }
        let pick = match hit {
            Hit::Item {
                item,
                region: Some((node, _, flags, ..)),
                ..
            } if btn == button::LEFT => Some((item, node, flags)),
            _ => None,
        };
        self.pick_pressed(
            pick.map_or(0, |p| p.0),
            pick.map_or(NodeRef(0), |p| p.1),
            pick.map_or(0, |p| p.2),
        );
        self.seat.wheel_keep = None;
        let hit_item = match hit {
            Hit::Item { item, local, .. } => Some((item, local)),
            _ => None,
        };
        self.press_dismisses_popups(hit_item);
        if !matches!(hit, Hit::Window { .. })
            && let Target::Program(window) = self.seat.router.focus()
        {
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::PressOutside {},
                time: now_ns(),
            });
        }
        self.tooltips_pressed();
        self.seat.press_at = pos;
        self.seat.press_output = o;
        let move_card = btn == button::LEFT
            && g == Gesture::Content
            && matches!(hit, Hit::Item { row, region, .. }
                if region.map_or_else(
                    || self.shell.placements.flags[row as usize] & pl_flags::ORBIT != 0,
                    |r| r.2 & hit_flags::MOVE_ON_DRAG != 0,
                ) && !self.tiled_member(row) && !self.workspace_control_locked(row));
        if menu || move_card {
            self.input_seq += 1;
            self.seat.grab = Grab::PendingClick {
                hit,
                button: btn,
                movable: move_card || g == Gesture::Move,
            };
            return;
        }
        let pressed_row = match hit {
            Hit::Item { row, .. } | Hit::Window { row, .. } => Some(row),
            Hit::Background { .. } => None,
        };
        self.press_selection(
            g,
            pressed_row,
            self.shell.views[view as usize].is_overlay()
                || (keep_selection && matches!(g, Gesture::Content)),
            btn,
        );
        self.input_seq += 1;
        let seq = self.input_seq;
        match (g, hit) {
            (
                Gesture::Content,
                Hit::Item {
                    item,
                    region: Some((node, bind_gen, flags, q, _, space)),
                    ..
                },
            ) if flags & hit_flags::VALUE != 0 && self.value_track(item, node).is_some() => {
                self.set_focus(Target::Native(item), false);
                if let Some((track, rect)) = self.value_track(item, node) {
                    let f = track.fraction(rect, q);
                    self.seat.grab = Grab::Value {
                        item,
                        node,
                        bind_gen,
                        button: btn,
                        track,
                        rect,
                        space,
                        last: f,
                    };
                    self.move_thumb(item, &track, f);
                    self.links.ui_tx.send(UiEvent::Value {
                        item,
                        node,
                        bind_gen,
                        fraction: f,
                        phase: lince_wire::ValuePhase::Begin,
                    });
                }
            }
            (
                Gesture::Content,
                Hit::Item {
                    item,
                    region,
                    local,
                    ..
                },
            ) => {
                let flags = region.map_or(0, |(_, _, flags, ..)| flags);
                if native_press_focus(self.focus_policy().click, flags) {
                    self.set_focus(Target::Native(item), false);
                }
                let (node, bind_gen, q) = match region {
                    Some((node, bind_gen, _, q, _, _)) => (node, bind_gen, q),
                    None => (NodeRef(0), 0, local),
                };
                self.seat.grab = Grab::Content {
                    item,
                    node,
                    bind_gen,
                    button: btn,
                };
                let ev = Ordered {
                    seq,
                    time: t_dev,
                    at: Some(Target::Native(item)),
                    ev: RoutedEv::Press {
                        source: PointerSource::Mouse,
                        button: btn,
                        node,
                        bind_gen,
                        local: q,
                        window_local: local,
                        pen: None,
                    },
                };
                let now = now_ns();
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
            }
            (Gesture::Content, Hit::Window { window, local, .. }) => {
                if self.focus_policy().click {
                    self.set_focus(Target::Program(window), false);
                }
                self.note_pointer_target(o, Some(&hit), t_dev);
                self.seat.grab = Grab::Program {
                    window,
                    button: btn,
                };
                let ev = Ordered {
                    seq,
                    time: t_dev,
                    at: Some(Target::Program(window)),
                    ev: RoutedEv::Press {
                        source: PointerSource::Mouse,
                        button: btn,
                        node: NodeRef(0),
                        bind_gen: 0,
                        local,
                        window_local: local,
                        pen: None,
                    },
                };
                let now = now_ns();
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
            }
            (Gesture::Pan, _) if self.is_spatial(view) => {
                self.seat.grab = Grab::Look { view, last: pos };
                self.camera_looking(view, true);
            }
            (Gesture::Pan, _) => {
                self.seat.drag_button = btn;
                self.stop_camera_follow(view);
                self.seat.grab = Grab::Pan {
                    view,
                    anchor: self.view_point(view, pos),
                };
            }
            (Gesture::Move, _) => self.begin_item_move(o, hit, btn),
            (
                Gesture::Resize(edges),
                Hit::Item { row, world, .. } | Hit::Window { row, world, .. },
            ) => {
                if self.edit_grab(o, &hit) {
                    self.set_focus(Target::None, false);
                }
                let h = self.shell.placements.half_ext[row as usize];
                let p = self.shell.placements.resolved[row as usize].pos;
                self.seat.grab = Grab::Resize {
                    row,
                    view,
                    edges,
                    start: world,
                    size: [2.0 * h[0], 2.0 * h[1]],
                    pos: [p[0], p[1]],
                };
                self.seat.drag_button = btn;
                let pl = &self.shell.placements;
                self.seat.resizing = self
                    .companions(o, row)
                    .into_iter()
                    .map(|(r, v, c0)| {
                        (
                            r,
                            v,
                            c0,
                            [
                                2.0 * pl.half_ext[r as usize][0],
                                2.0 * pl.half_ext[r as usize][1],
                            ],
                        )
                    })
                    .collect();
                self.begin_placement_drag(row);
                self.lift_result_rows(row);
                self.hold_drag_body(row);
                for k in 0..self.seat.resizing.len() {
                    let r = self.seat.resizing[k].0;
                    self.hold_drag_body(r);
                }
            }
            (Gesture::Select, _) => {
                self.seat.grab = Grab::Select {
                    view,
                    start: hit.world(),
                    row: pressed_row,
                };
            }
            _ => {}
        }
    }

    fn stop_drag_follow(&mut self, view: u32, row: Row) {
        if !self.tiled_member(row)
            && let Some(slide) = self.seat.slides.get_mut(view as usize)
            && slide.is_some_and(|(_, target)| {
                target == row || self.seat.moving.iter().any(|m| m.0 == target)
            })
        {
            *slide = None;
        }
    }

    fn begin_item_move(&mut self, o: usize, hit: Hit, btn: u32) {
        let (Hit::Item {
            row, world, view, ..
        }
        | Hit::Window {
            row, world, view, ..
        }) = hit
        else {
            return;
        };
        if btn == button::RIGHT || self.edit_grab(o, &hit) {
            self.set_focus(Target::None, false);
        }
        let p = self.shell.placements.resolved[row as usize].pos;
        self.seat.grab = Grab::Move {
            row,
            view,
            offset: [world[0] - p[0], world[1] - p[1]],
            start: [p[0], p[1]],
        };
        self.seat.drag_button = btn;
        self.seat.moving = self.companions(o, row);
        self.begin_placement_drag(row);
        if btn == button::LEFT {
            self.kanban_pressed(row, view, self.input_seq, self.seat.press_at);
        }
        self.lift_result_rows(row);
        self.hold_drag_body(row);
        for k in 0..self.seat.moving.len() {
            let r = self.seat.moving[k].0;
            self.hold_drag_body(r);
        }
    }

    pub(crate) fn pointer_release(&mut self, o: usize, pos: [f64; 2], btn: u32, t_dev: Ns) {
        if self.record_release(o, pos, btn) {
            return;
        }
        if btn != 0
            && self.seat.drag_button != 0
            && btn != self.seat.drag_button
            && matches!(
                self.seat.grab,
                Grab::Move { .. } | Grab::Resize { .. } | Grab::Pan { .. }
            )
        {
            return;
        }
        let grab = std::mem::replace(&mut self.seat.grab, Grab::None);
        self.input_seq += 1;
        let seq = self.input_seq;
        let now = now_ns();
        match grab {
            Grab::PendingClick {
                hit,
                button: pressed,
                ..
            } if btn == pressed || btn == 0 => {
                if btn == button::LEFT
                    && self.released_as_click(pos)
                    && let Hit::Item {
                        item,
                        row,
                        region: None,
                        ..
                    } = hit
                    && let Some(
                        current @ Hit::Item {
                            item: target,
                            row: current_row,
                            ..
                        },
                    ) = self.press_hit(o, pos)
                    && (item, row) == (target, current_row)
                    && self.shell.placements.flags[row as usize] & pl_flags::ORBIT != 0
                    && self.gate_allows(&current, Gesture::Content)
                {
                    if self.record_click(row) {
                        return;
                    }
                    self.links.ui_tx.send(UiEvent::PickRecord { item });
                    return;
                }
                let required = if pressed == button::LEFT {
                    hit_flags::MOVE_ON_DRAG
                } else {
                    hit_flags::CONTEXT
                };
                if btn == pressed
                    && self.released_as_click(pos)
                    && let Hit::Item {
                        item,
                        region: Some((node, generation, ..)),
                        ..
                    } = hit
                    && let Some(
                        current @ Hit::Item {
                            item: owner,
                            region: Some((target, bind_gen, flags, q, ..)),
                            ..
                        },
                    ) = self.press_hit(o, pos)
                    && (item, node, generation) == (owner, target, bind_gen)
                    && flags & required != 0
                    && self.gate_allows(&current, Gesture::Content)
                {
                    if pressed == button::LEFT {
                        if self.cards.is_card(item)
                            && let Hit::Item { row, .. } = hit
                            && self.record_click(row)
                        {
                            return;
                        }
                        self.set_focus(Target::Native(item), false);
                        self.pick_released(item, node, true);
                        self.send_pointer(
                            item,
                            node,
                            bind_gen,
                            PointerKind::Press {
                                button: pressed,
                                clicks: 1,
                            },
                            q,
                            t_dev,
                        );
                        self.send_pointer(
                            item,
                            node,
                            bind_gen,
                            PointerKind::Release { button: pressed },
                            q,
                            t_dev,
                        );
                    } else {
                        self.send_pointer(item, node, bind_gen, PointerKind::Context, q, t_dev);
                    }
                }
            }
            Grab::Content {
                item,
                node,
                bind_gen,
                button,
            } if button == btn => {
                let (o, pos) = self.grab_point(o, pos);
                let click = self.released_as_click(pos);
                self.pick_released(item, node, click);
                let local = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
                let ev = Ordered {
                    seq,
                    time: t_dev,
                    at: Some(Target::Native(item)),
                    ev: RoutedEv::Release {
                        source: PointerSource::Mouse,
                        button: btn,
                        node,
                        bind_gen,
                        local,
                        window_local: local,
                        pen: None,
                    },
                };
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
            }
            Grab::Program { window, button } if button == btn => {
                let (source, at) = self.grab_point(o, pos);
                let over = match self.press_hit(o, pos) {
                    Some(Hit::Window {
                        window: id, local, ..
                    }) if id == window => Some(local),
                    _ => None,
                };
                let local = over
                    .filter(|_| source == o)
                    .or_else(|| self.window_local_at(source, at, window))
                    .unwrap_or([0.0, 0.0]);
                let ev = Ordered {
                    seq,
                    time: t_dev,
                    at: Some(Target::Program(window)),
                    ev: RoutedEv::Release {
                        source: PointerSource::Mouse,
                        button: btn,
                        node: NodeRef(0),
                        bind_gen: 0,
                        local,
                        window_local: local,
                        pen: None,
                    },
                };
                let mut out = std::mem::take(&mut self.seat.deliveries);
                self.seat.router.route(ev, now, &mut out);
                self.seat.deliveries = out;
                if over.is_none() && self.confining_window() != Some(window) {
                    self.flush_deliveries();
                    self.pointer_motion(o, pos, t_dev);
                }
            }
            Grab::Value {
                item,
                node,
                bind_gen,
                button,
                last,
                ..
            } if button == btn => {
                self.seat.value_move = None;
                self.links.ui_tx.send(UiEvent::Value {
                    item,
                    node,
                    bind_gen,
                    fraction: last,
                    phase: lince_wire::ValuePhase::End,
                });
            }
            Grab::PreviewDrag { button, .. } if button == btn => {
                self.preview_drag_released(o, pos);
                self.flush_deliveries();
                self.pointer_motion(o, pos, t_dev);
            }
            Grab::Move {
                row, view, start, ..
            } => {
                if btn == button::LEFT && self.seat.drag_button == btn {
                    self.kanban_released(row, view, o, pos);
                } else {
                    self.cancel_kanban_drag();
                }
                self.counters.gestures_ended += 1;
                if self.end_kanban_plane(row) {
                    self.drop_result_rows();
                    return;
                }
                let mut released = vec![row];
                if btn != 0 && self.seat.moving.is_empty() && !self.is_spatial(view) {
                    self.portal_sand_drop(row, [start[0], start[1]]);
                }
                for k in 0..self.seat.moving.len() {
                    let r = self.seat.moving[k].0;
                    released.push(r);
                }
                if let ContentRef::Native(item) = self.shell.placements.content[row as usize]
                    && self.is_owner(item)
                {
                    self.owner_moved(item);
                }
                let p = self.shell.placements.resolved[row as usize].pos;
                let mut changed = Vec::new();
                if p[0] != start[0] || p[1] != start[1] {
                    changed.push((row, start, None));
                }
                for (r, _, c0) in std::mem::take(&mut self.seat.moving) {
                    let q = self.shell.placements.resolved[r as usize].pos;
                    if q[0] != c0[0] || q[1] != c0[1] {
                        if let ContentRef::Native(item) = self.shell.placements.content[r as usize]
                            && self.is_owner(item)
                        {
                            self.owner_moved(item);
                        }
                        changed.push((r, c0, None));
                    }
                }
                let tiled: Vec<Row> = changed
                    .iter()
                    .map(|c| c.0)
                    .filter(|&r| r != row && self.tiled_member(r))
                    .collect();
                changed.retain(|c| !self.tiled_member(c.0));
                if self.tiled_member(row) {
                    self.tile_dropped(row);
                }
                self.tiles_disturbed(&tiled);
                self.finish_placement_drag(&changed);
                for r in released {
                    self.release_body(r);
                }
                self.drop_result_rows();
            }
            Grab::Resize {
                row,
                size,
                pos,
                edges,
                ..
            } => {
                self.counters.gestures_ended += 1;
                self.flush_configures(true);
                let mut released = vec![row];
                released.extend(self.seat.resizing.iter().map(|c| c.0));
                let mut changed = Vec::new();
                let figure = std::iter::once((row, [pos[0], pos[1]], size)).chain(
                    std::mem::take(&mut self.seat.resizing)
                        .into_iter()
                        .map(|(r, _, c0, s0)| (r, c0, s0)),
                );
                let figure: Vec<_> = figure.collect();
                self.flush_window_asks(true);
                for &(r, ..) in &figure {
                    self.window_states_changed(r);
                }
                for (r, p0, s0) in figure {
                    let now = self.wanted_size(r);
                    let p = self.shell.placements.resolved[r as usize].pos;
                    if now == s0 && p[0] == p0[0] && p[1] == p0[1] {
                        continue;
                    }
                    if self.is_graph_body(r) {
                        self.body_resized(r);
                    }
                    if let ContentRef::Native(item) = self.shell.placements.content[r as usize]
                        && self.is_owner(item)
                    {
                        self.owner_moved(item);
                    }
                    changed.push((r, p0, Some(s0)));
                }
                let tiled: Vec<Row> = changed
                    .iter()
                    .map(|c| c.0)
                    .filter(|&r| r != row && self.tiled_member(r))
                    .collect();
                changed.retain(|c| !self.tiled_member(c.0));
                if self.tiled_member(row) {
                    self.tile_resized(row, edges);
                }
                self.tiles_disturbed(&tiled);
                self.finish_placement_drag(&changed);
                for r in released {
                    self.release_body(r);
                }
                self.drop_result_rows();
            }
            Grab::Select { row, view, .. } => {
                self.set_live_rect(view, None);
                if let Some(before) = self.seat.select_before.take() {
                    if before != self.seat.selection.rows() {
                        self.selection_changed();
                    }
                } else if self.released_as_click(pos) {
                    match row {
                        Some(r) => {
                            self.select_rows(&[r]);
                        }
                        None => self.clear_selection(),
                    }
                }
            }
            Grab::Look { view, .. } => self.camera_looking(view, false),
            Grab::Pan { .. } => {
                if btn == button::LEFT
                    && self.output_mode(o) == Mode::Edit
                    && self.released_as_click(pos)
                {
                    self.clear_selection();
                }
            }
            other => {
                if other != Grab::None {
                    self.seat.grab = other;
                }
            }
        }
    }

    pub(crate) fn cancel_manipulation(&mut self) {
        self.cancel_record_input();
        self.cancel_kanban_drag();
        self.seat.hand_cursor = None;
        self.seat.hand_owner = None;
        let mut rows: Vec<Row> = Vec::new();
        match std::mem::replace(&mut self.seat.grab, Grab::None) {
            Grab::Move {
                row, view, start, ..
            } => {
                if self.end_kanban_plane(row) {
                    self.counters.gestures_ended += 1;
                    self.drop_result_rows();
                    return;
                }
                self.move_row(row, start[0], start[1]);
                self.hold_moved(row);
                if let ContentRef::Native(item) = self.shell.placements.content[row as usize] {
                    self.anchors_ride(item);
                }
                if !self.seat.moving.is_empty() {
                    self.move_companions(row, view, start);
                }
                rows.push(row);
                rows.extend(
                    std::mem::take(&mut self.seat.moving)
                        .into_iter()
                        .map(|m| m.0),
                );
            }
            Grab::Resize {
                row,
                view,
                size,
                pos,
                ..
            } => {
                self.resize_row(row, size, pos);
                self.hold_moved(row);
                self.hold_resized(row);
                if !self.seat.resizing.is_empty() {
                    let s = f64::from(self.shell.placements.resolved[row as usize].scale.max(1e-6));
                    let tl = [
                        pos[0] - f64::from(size[0]) * 0.5 * s,
                        pos[1] - f64::from(size[1]) * 0.5 * s,
                    ];
                    self.resize_companions(view, tl, size, tl, size);
                }
                self.flush_configures(true);
                rows.push(row);
                rows.extend(
                    std::mem::take(&mut self.seat.resizing)
                        .into_iter()
                        .map(|m| m.0),
                );
                self.flush_window_asks(true);
                for &r in &rows {
                    self.window_states_changed(r);
                }
            }
            other => {
                self.seat.grab = other;
                return;
            }
        }
        self.counters.gestures_ended += 1;
        self.seat.react(true);
        for &r in &rows {
            self.release_body(r);
        }
        self.tiles_disturbed(&rows);
        self.replay_after_drag();
        self.drop_result_rows();
    }

    fn damage_panel_scroll(&mut self, row: Row, view_id: u32, slot: u32) -> bool {
        use crate::scene::nodes::IDENTITY;

        let pl = &self.shell.placements;
        let i = row as usize;
        let ws = &self.shell.workspaces[pl.workspace[i] as usize];
        let view = &self.shell.views[view_id as usize];
        if ws.shown_by.as_slice() != [view_id]
            || view.kind != crate::shell::view::ViewKind::Overlay
            || pl.resolved[i].is_rotated()
        {
            return false;
        }
        let Some(scroller) = self.nodes.scroller(slot) else {
            return false;
        };
        let parent = self.nodes.parent_of(slot).unwrap_or(0);
        let xf = self.nodes.composed(parent).unwrap_or(IDENTITY);
        if xf[..4] != IDENTITY[..4] {
            return false;
        }
        let [x, y, w, h] = scroller.viewport;
        let scale = f64::from(pl.resolved[i].scale);
        let x0 = pl.bx0[i] + f64::from(x + xf[4]) * scale;
        let y0 = pl.by0[i] + f64::from(y + xf[5]) * scale;
        let world = crate::geom::DRect {
            x0,
            y0,
            x1: x0 + f64::from(w) * scale,
            y1: y0 + f64::from(h) * scale,
        };
        let rect = view.device_rect(&world, 2).intersect(&view.target);
        let out = &mut self.outputs[view.output as usize];
        out.damage.add(rect, pl.z_rank[i]);
        out.dirty = true;
        true
    }

    fn pointer_axis(&mut self, o: usize, pos: [f64; 2], frame: AxisFrame, t_dev: Ns) {
        if self.record_wheel(o, pos, &frame) {
            return;
        }
        let now = now_ns();
        let confined = self.confined_hit(o, pos);
        let kept = self
            .seat
            .wheel_keep
            .filter(|&(_, until)| now < until && confined.is_none())
            .map(|(v, _)| v);
        if frame.stop.iter().any(|&s| s) && frame.delta == [0.0; 2] {
            self.seat.wheel_keep = None;
        }
        let hit = confined.or_else(|| self.hit_skipping(o, pos, HitTest::Wheel, None, None));
        let shift = self.seat.mods.0 & Mods::SHIFT != 0;
        if kept.is_none() {
            match hit {
                Some(Hit::Item {
                    item,
                    view,
                    row,
                    region: Some((_, _, flags, _, _, scroller)),
                    ..
                }) if flags & (hit_flags::SCROLL_X | hit_flags::SCROLL_Y) != 0 => {
                    let screen = &self.shell.views[view as usize];
                    let pose = &self.shell.placements.resolved[row as usize];
                    let pixel_scale = (screen.kind == crate::shell::view::ViewKind::Overlay
                        && !pose.is_rotated()
                        && pose.scale == 1.0)
                        .then_some(screen.px_per_logical);
                    let d = native_scroll(&frame, shift);
                    let mut moved = false;
                    let mut clipped = flags & hit_flags::CLIPPED_SCROLL != 0;
                    for (axis, &delta) in d.iter().enumerate() {
                        if delta == 0.0 {
                            continue;
                        }
                        if let Some(slot) = self.nodes.scroller_for(scroller, axis, delta) {
                            self.hold_back_scroll(item, slot);
                            let crate::stage::Stage { nodes, tables, .. } = self;
                            let mut write = |s: u32, v: crate::scene::types::InnerGpu| {
                                tables.inners.write(s, v)
                            };
                            if nodes
                                .scroll_by(slot, axis, delta, pixel_scale, &mut write)
                                .is_some()
                            {
                                clipped &= slot == scroller;
                                self.queue_scroll_event_pub(item, slot);
                                moved = true;
                            }
                        }
                    }
                    self.seat.react(moved);
                    if moved && !(clipped && self.damage_panel_scroll(row, view, scroller)) {
                        self.damage_row(row, &self.row_text_bounds(row));
                    }
                    return;
                }
                Some(
                    h @ Hit::Item {
                        item,
                        region: Some((node, bind_gen, flags, q, _, _)),
                        ..
                    },
                ) if flags & hit_flags::WHEEL != 0 => {
                    if !self.gate_allows(&h, Gesture::Content) {
                        return;
                    }
                    self.input_seq += 1;
                    let seq = self.input_seq;
                    let ev = Ordered {
                        seq,
                        time: t_dev,
                        at: Some(Target::Native(item)),
                        ev: RoutedEv::Axis {
                            frame,
                            local: q,
                            node,
                            bind_gen,
                        },
                    };
                    let mut out = std::mem::take(&mut self.seat.deliveries);
                    self.seat.router.route(ev, now, &mut out);
                    self.seat.deliveries = out;
                    return;
                }
                Some(Hit::Window { window, local, .. }) => {
                    self.input_seq += 1;
                    let seq = self.input_seq;
                    let ev = Ordered {
                        seq,
                        time: t_dev,
                        at: Some(Target::Program(window)),
                        ev: RoutedEv::Axis {
                            frame,
                            local,
                            node: NodeRef(0),
                            bind_gen: 0,
                        },
                    };
                    let mut out = std::mem::take(&mut self.seat.deliveries);
                    self.seat.router.route(ev, now, &mut out);
                    self.seat.deliveries = out;
                    return;
                }
                Some(Hit::Item { item, .. }) if self.layout_scrolls(item) => {
                    let moved = self.layout_scroll_by(item, native_scroll(&frame, shift));
                    self.seat.react(moved);
                    return;
                }
                Some(Hit::Item { .. }) => return,
                _ => {}
            }
        }
        if kept.is_none()
            && self.layout_has_scrollers()
            && let Some((view, world)) = self.view_at(o, pos)
            && !self.is_spatial(view)
            && let Some(moved) = self.layout_wheel_in(view, world, native_scroll(&frame, shift))
        {
            self.seat.react(moved);
            return;
        }
        let steps = frame.step_equiv()[1];
        if steps == 0.0 {
            return;
        }
        let Some((view, world)) = self.view_at(o, pos) else {
            return;
        };
        let view = kept.unwrap_or(view);
        if self.is_spatial(view) {
            self.camera_wheel(view, steps);
            self.seat.react(true);
            return;
        }
        let v = &self.shell.views[view as usize];
        let (centre, zoom) = wheel_zoom(v.camera.centre, v.camera.zoom, world, -(steps as f64));
        self.user_camera(view, centre, zoom);
        self.seat.wheel_keep = Some((view, now + WHEEL_KEEP_NS));
    }

    pub fn camera_op_for(&mut self, item: ItemId, op: lince_wire::screen::CameraOp) {
        let Some(o) = self.item_row(item).and_then(|row| {
            self.output_of_workspace(self.shell.placements.workspace[row as usize])
        }) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.camera_op(o, op);
    }

    pub fn camera_op(&mut self, o: usize, op: lince_wire::screen::CameraOp) {
        use lince_wire::screen::CameraOp;
        let Some(view) = self.canvas_view(o) else {
            self.counters.requests_ignored += 1;
            return;
        };
        let cam = self.shell.views[view as usize].camera;
        let zoom = |z: f64| {
            if z.is_finite() {
                z.clamp(
                    crate::input::camera::ZOOM_MIN,
                    crate::input::camera::ZOOM_MAX,
                )
            } else {
                cam.zoom
            }
        };
        match op {
            CameraOp::Travel { mode, speed } => {
                self.spatial_travel(view, mode, speed);
                return;
            }
            CameraOp::Recenter => self.user_camera(view, [0.0, 0.0], cam.zoom),
            CameraOp::Zoom(_) | CameraOp::ZoomTo(_) | CameraOp::ResetZoom => {
                let z = match op {
                    CameraOp::Zoom(f) => zoom(cam.zoom * f),
                    CameraOp::ZoomTo(z) => zoom(z),
                    _ => 1.0,
                };
                let ws = self.shell.views[view as usize].workspace;
                if self.workspace_tiled(ws) {
                    self.set_tiled_zoom(ws, z as f32);
                } else {
                    self.user_camera(view, cam.centre, z);
                }
            }
            CameraOp::BringHere => self.bring_here(view),
            CameraOp::Frame {
                rect,
                margin,
                max_zoom,
            } => {
                let v = &self.shell.views[view as usize];
                let px = f64::from(v.px_per_logical.max(0.01));
                let size = [
                    f64::from(v.target.x1 - v.target.x0) / px,
                    f64::from(v.target.y1 - v.target.y0) / px,
                ];
                let fit = ((size[0] - 2.0 * margin) / rect[2])
                    .min((size[1] - 2.0 * margin) / rect[3])
                    .min(max_zoom);
                self.user_camera(
                    view,
                    [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
                    zoom(fit),
                );
            }
        }
        let v = &mut self.shell.views[view as usize];
        v.set_centre(
            v.camera.centre,
            now_ns(),
            !matches!(
                op,
                CameraOp::Zoom(_)
                    | CameraOp::ZoomTo(_)
                    | CameraOp::ResetZoom
                    | CameraOp::Frame { .. }
            ),
        );
    }

    fn bring_here(&mut self, view: u32) {
        let (ws, centre) = {
            let v = &self.shell.views[view as usize];
            let [x, y] = v.camera.centre;
            let off = self.follow_offset(view);
            (v.workspace, [x - off[0], y - off[1]])
        };
        let Some(w) = self.shell.workspaces.get(ws as usize) else {
            return;
        };
        let pl = &self.shell.placements;
        let mut rows: Vec<Row> = w
            .z_list
            .iter()
            .copied()
            .filter(|&r| {
                let i = r as usize;
                let h = pl.half_ext[i];
                let card =
                    matches!(pl.content[i], ContentRef::Native(item) if self.cards.is_card(item));
                !pl.hidden(r)
                    && !matches!(pl.content[i], ContentRef::None)
                    && !card
                    && h[0] > 0.0
                    && h[1] > 0.0
                    && h[0].is_finite()
                    && h[1].is_finite()
            })
            .collect();
        rows.sort_unstable();
        let mut groups = std::collections::HashMap::new();
        let mut bounds = Vec::<crate::geom::DRect>::new();
        let mut members = Vec::with_capacity(rows.len());
        for row in rows {
            let b = pl.bounds(row);
            let k = self
                .shell
                .groups
                .of(row)
                .map_or(bounds.len(), |g| *groups.entry(g).or_insert(bounds.len()));
            if let Some(r) = bounds.get_mut(k) {
                r.x0 = r.x0.min(b.x0);
                r.x1 = r.x1.max(b.x1);
                r.y0 = r.y0.min(b.y0);
                r.y1 = r.y1.max(b.y1);
            } else {
                bounds.push(b);
            }
            members.push((row, k, pl.resolved[row as usize].pos));
        }
        let sizes: Vec<_> = bounds.iter().map(|b| [b.x1 - b.x0, b.y1 - b.y0]).collect();
        let offsets = crate::shell::arrange::gather_offsets(&sizes);
        let mut changed = Vec::with_capacity(members.len());
        for (row, k, p) in members {
            let b = bounds[k];
            let to = [
                centre[0] + offsets[k][0] + (p[0] - (b.x0 + b.x1) * 0.5),
                centre[1] + offsets[k][1] + (p[1] - (b.y0 + b.y1) * 0.5),
            ];
            if p[0] == to[0] && p[1] == to[1] {
                continue;
            }
            self.move_row(row, to[0], to[1]);
            changed.push((row, [p[0], p[1]], None));
            if let ContentRef::Native(item) = self.shell.placements.content[row as usize]
                && self.is_owner(item)
            {
                self.owner_moved(item);
            }
        }
        self.placements_changed_by_user(&changed);
    }

    pub(crate) fn report_canvas_view(&mut self) {
        for o in 0..self.outputs.len() {
            let Some(view) = self.canvas_view(o) else {
                continue;
            };
            let (workspace, zoom) = (
                self.shell.views[view as usize].workspace,
                self.shell.views[view as usize].camera.zoom,
            );
            let tiled = self.workspace_tiled(workspace);
            if self.seat.view_reported.len() <= o {
                self.seat
                    .view_reported
                    .resize(o + 1, (u8::MAX, f64::NAN, false));
            }
            if self.seat.view_reported[o] != (workspace, zoom, tiled) {
                self.seat.view_reported[o] = (workspace, zoom, tiled);
                self.links.ui_tx.send(UiEvent::CanvasView {
                    workspace,
                    output: o as u8,
                    zoom,
                    tiled,
                });
            }
        }
    }

    fn stop_camera_follow(&mut self, view: u32) {
        if let Some(s) = self.seat.slides.get_mut(view as usize) {
            *s = None;
        }
        if self
            .shell
            .focus
            .follow_transfer
            .is_some_and(|(_, to)| self.shell.views[view as usize].workspace == to)
        {
            self.shell.focus.follow_transfer = None;
        }
    }

    fn user_camera(&mut self, view: u32, centre: [f64; 2], zoom: f64) {
        if self.shell.views[view as usize].is_overlay() {
            return;
        }
        self.hold_back_camera(view);
        self.seat.react(true);
        self.stop_camera_follow(view);
        let (centre, zoom) = self.tile_constrain(view, centre).unwrap_or((centre, zoom));
        let now = now_ns();
        let v = &mut self.shell.views[view as usize];
        v.set_zoom(zoom, now);
        v.set_centre(centre, now, false);
        let o = v.output as usize;
        self.outputs[o].damage.add_full();
        self.outputs[o].dirty = true;
    }

    pub(crate) fn move_row(&mut self, row: Row, x: f64, y: f64) {
        self.seat.react(true);
        match self.shell.placements.content[row as usize] {
            ContentRef::Native(item) => self.move_item(item, x, y),
            _ => {
                self.window_moved(row, x, y);
                self.window_children_follow(row, x, y);
                self.hold_back_row(row);
                let h = self.shell.placements.half_ext[row as usize];
                let b = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]);
                self.damage_row(row, &b);
                let pl = &mut self.shell.placements;
                pl.resolved[row as usize].pos[0] = x;
                pl.resolved[row as usize].pos[1] = y;
                pl.refresh_bounds(row);
                self.tables
                    .roots
                    .write(row, self.shell.placements.root(row));
                self.shell
                    .mark_placements_changed(self.shell.placements.workspace[row as usize]);
                self.damage_row(row, &b);
            }
        }
    }

    pub(crate) fn resize_row(&mut self, row: Row, size: [f32; 2], centre: [f64; 2]) {
        self.seat.react(true);
        match self.shell.placements.content[row as usize] {
            ContentRef::Native(item) => {
                self.resize_item(item, size);
                self.move_item(item, centre[0], centre[1]);
            }
            ContentRef::Window(_) => self.resize_window_row(row, size, centre),
            _ => {
                self.hold_back_row(row);
                let old = self.shell.placements.half_ext[row as usize];
                let b = crate::geom::Rect::from_xywh(
                    0.0,
                    0.0,
                    2.0 * old[0].max(size[0] * 0.5),
                    2.0 * old[1].max(size[1] * 0.5),
                );
                self.damage_row(row, &b);
                let pl = &mut self.shell.placements;
                pl.half_ext[row as usize] = [size[0] * 0.5, size[1] * 0.5, old[2]];
                pl.resolved[row as usize].pos[0] = centre[0];
                pl.resolved[row as usize].pos[1] = centre[1];
                pl.refresh_bounds(row);
                self.tables
                    .roots
                    .write(row, self.shell.placements.root(row));
                let ws = self.shell.placements.workspace[row as usize];
                self.shell.mark_placements_changed(ws);
                self.selected_resized(row);
                if self.shell.placements.content[row as usize] == ContentRef::None
                    && let Some(w) = self.shell.workspaces.get_mut(ws as usize)
                {
                    w.proxies.dirty = true;
                }
                self.damage_row(row, &b);
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the fields of one key event, as the keymap resolved it"
    )]
    pub(crate) fn key_event(
        &mut self,
        keysym: u32,
        code: u32,
        pressed: bool,
        repeat: bool,
        mods: Mods,
        text: Option<Box<str>>,
        t_dev: Ns,
    ) -> InputSeq {
        #[cfg(feature = "measure")]
        let t_stage = now_ns();
        self.guest_host_input(now_ns());
        self.seat.mods = mods;
        self.input_seq += 1;
        let seq = self.input_seq;
        if self.session_locked {
            if !repeat
                && let Target::Program(window) = self.seat.router.focus()
                && self.outputs.iter().any(|o| o.lock.window == Some(window))
            {
                self.seat.program.push(ProgramInput {
                    seq,
                    window,
                    time: t_dev,
                    ev: ProgramEv::Key {
                        keysym,
                        code,
                        pressed,
                        mods,
                        text,
                        masks: self.seat.keyboard.masks(),
                    },
                });
            }
            return seq;
        }
        if keysym == KEY_ESCAPE
            && pressed
            && (self.seat.projected_grab.is_some()
                || self.seat.projected_release.strong_count() > 0)
        {
            self.cancel_projected();
            return seq;
        }
        if self.seat.program_drag && keysym == KEY_ESCAPE {
            if pressed {
                self.seat.program_drag = false;
                self.seat.grab = Grab::None;
                self.seat.program.push(ProgramInput {
                    seq,
                    window: NO_WINDOW,
                    ev: ProgramEv::DragCancel {},
                    time: t_dev,
                });
                self.end_canvas_drag(None);
            }
            return seq;
        }
        if keysym == KEY_ESCAPE && matches!(self.seat.grab, Grab::Move { .. } | Grab::Resize { .. })
        {
            if pressed {
                self.cancel_manipulation();
            }
            return seq;
        }
        if self.seat.preview_drag.is_some() && keysym == KEY_ESCAPE {
            if pressed {
                self.end_preview_drag(None);
            }
            return seq;
        }
        let masks = self.seat.keyboard.masks();
        let at = self.key_owner().map(Target::Native);
        #[cfg(feature = "measure")]
        let native = at.is_some() || self.seat.router.focus().is_native();
        let target = at.unwrap_or(self.seat.router.focus());
        if pressed && !repeat && !matches!(keysym, 0xffe1..=0xffee | 0xfe03 | 0xff7e | 0xff7f) {
            self.activate_target(target);
        }
        let to = match target {
            Target::Native(item) => Some(item),
            _ => None,
        };
        self.pick_key(to, keysym, pressed, repeat);
        let ev = Ordered {
            seq,
            time: t_dev,
            at,
            ev: RoutedEv::Key {
                keysym,
                code,
                pressed,
                repeat,
                mods,
                text,
                masks,
            },
        };
        let mut out = std::mem::take(&mut self.seat.deliveries);
        self.seat.router.route(ev, now_ns(), &mut out);
        self.seat.deliveries = out;
        self.flush_deliveries();
        #[cfg(feature = "measure")]
        if pressed && native {
            let output = self.seat.output as u8;
            self.trace(InputTrace {
                seq,
                class: InputClass::Key,
                stage_only: false,
                output,
                t_dev,
                t_stage,
                t_routed: now_ns(),
                t_answered: 0,
            });
        }
        seq
    }

    pub fn raw_key(&mut self, code: u32, pressed: bool, t_dev: Ns) {
        let native = self.key_owner().is_some() || self.seat.router.focus().is_native();
        let r = self.seat.keyboard.key(code, pressed, native);
        if pressed && native {
            self.seat.keyboard.arm_repeat(code, now_ns());
        }
        self.seat.mods = r.mods;
        self.route_key(
            InputClass::Key,
            r.keysym,
            r.code,
            r.pressed,
            false,
            r.mods,
            r.text,
            t_dev,
        );
        self.update_leds();
    }

    pub fn host_modifiers(&mut self, masks: [u32; 4]) {
        if !self.seat.keyboard.set_masks(masks) {
            return;
        }
        self.seat.mods = self.seat.keyboard.mods();
        self.update_leds();
        if let Target::Program(window) = self.seat.router.focus() {
            let masks = self.seat.keyboard.masks();
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::Modifiers { masks },
                time: now_ns(),
            });
        }
    }

    pub fn host_keyboard_left(&mut self, t_dev: Ns) {
        self.cancel_record_input();
        self.cancel_hand();
        self.cancel_live_rect();
        self.switcher_end(false);
        for r in self.seat.keyboard.release_all() {
            self.seat.mods = r.mods;
            self.route_key(
                InputClass::Key,
                r.keysym,
                r.code,
                false,
                false,
                r.mods,
                None,
                t_dev,
            );
        }
    }

    pub fn set_keymap_string(&mut self, text: &str) -> Result<(), KeymapError> {
        self.seat.keyboard.set_keymap(text)?;
        self.seat.mods = self.seat.keyboard.mods();
        Ok(())
    }

    pub fn keymap(&self) -> Option<(u64, Arc<str>)> {
        self.seat.keyboard.keymap()
    }

    pub fn modifier_masks(&self) -> [u32; 4] {
        self.seat.keyboard.masks()
    }

    pub fn set_repeat(&mut self, rate_hz: u32, delay_ms: u32) {
        self.seat.keyboard.repeat = crate::input::keyboard::RepeatInfo {
            rate_hz: rate_hz.min(100),
            delay_ms,
        };
        if rate_hz == 0 {
            self.seat.keyboard.cancel_repeat();
        }
    }

    pub fn set_keyboard_settings(
        &mut self,
        settings: &lince_wire::input::KeyboardSettings,
    ) -> Result<(), String> {
        settings.validate()?;
        self.seat
            .keyboard
            .set_names(&settings.layout, &settings.variant, &settings.options)
            .map_err(|_| "This system has no keyboard layout of that name.".to_string())?;
        self.seat.mods = self.seat.keyboard.mods();
        self.set_repeat(settings.repeat_rate, settings.repeat_delay_ms);
        Ok(())
    }

    pub fn set_absolute_preferences(
        &mut self,
        prefs: &lince_wire::input::AbsolutePreferences,
    ) -> Result<(), String> {
        lince_wire::input::validate_absolute(prefs)?;
        self.host.set_absolute_preferences(prefs);
        Ok(())
    }

    pub fn absolute_devices(&self) -> Option<Vec<crate::host::AbsoluteDevice>> {
        self.host.absolute_devices()
    }

    pub(crate) fn input_deadline(&self) -> Option<Ns> {
        if !self.screen.grants.started {
            return Some(now_ns());
        }
        let d = match (self.seat.router.deadline(), self.seat.keyboard.repeat_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = match (d, self.seat.bindings.held_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = [
            self.reveal_deadline(),
            self.tooltip_deadline(),
            self.seat.configure_at,
            self.release_deadline(),
            self.clipboard_deadline(),
            self.shell.spins.next,
            self.appearance.next,
            self.cards.page_next,
            self.sizing_deadline(),
            self.drag_hover_deadline(),
        ]
        .into_iter()
        .fold(d, |d, x| match (d, x) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        });
        let d = match (d, self.shell.slides.next) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = match (d, self.shell.eases.next) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = match (d, self.seat.mode_trial.map(|t| t.deadline)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = match (d, self.arrangement_trial()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let d = match (d, self.guests_deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if self.links.ui_tx.spilled() > 0 || self.links.dyn_cmd.spilled() > 0 {
            let soon = now_ns() + 1_000_000;
            return Some(d.map_or(soon, |d| d.min(soon)));
        }
        d
    }

    pub fn set_focus(&mut self, to: Target, follow: bool) {
        if !self.session_locked
            && !matches!(to, Target::Program(id) if self.panel_focus(id).is_some())
        {
            self.activate_target(to);
        }
        self.route_focus(to, follow);
    }

    pub(crate) fn route_focus(&mut self, to: Target, follow: bool) {
        if let Target::Program(id) = to
            && self.panel_focus(id) == Some(false)
        {
            return;
        }
        if self.session_locked
            && to != Target::None
            && !self
                .outputs
                .iter()
                .any(|o| o.lock.window.map(Target::Program) == Some(to))
        {
            return;
        }
        let old = self.seat.router.focus();
        if to != Target::None {
            self.camera_keys_released();
        }
        if old != to {
            self.shell.focus.follow_transfer = None;
            if matches!(to, Target::Program(_)) {
                self.cancel_kanban_drag();
            }
            self.seat.before = old;
            self.note_focus_taken(old, to);
            self.seat.keyboard.reset_compose();
            self.seat.keyboard.cancel_repeat();
            if let Target::Native(item) = old {
                self.links.ui_tx.send(UiEvent::Focus {
                    item,
                    gained: false,
                    by_keyboard: follow,
                });
            }
            self.seat.router.set_focus(to);
            if let Target::Native(item) = to {
                self.links.ui_tx.send(UiEvent::Focus {
                    item,
                    gained: true,
                    by_keyboard: follow,
                });
            }
        }
        self.focus = match to {
            Target::Native(item) => Some(item),
            _ => None,
        };
        let Some(row) = self.target_row(to) else {
            return;
        };
        if old == to
            && !follow
            && self
                .shell
                .tiling
                .strips
                .get(&self.row_workspace(row))
                .is_some_and(|s| s.focus == Some(row))
        {
            return;
        }
        if self.tile_focus(row) || follow {
            self.follow_row(row);
        }
    }

    pub(crate) fn follow_row(&mut self, row: Row) {
        let ws = self.shell.placements.workspace[row as usize] as usize;
        let now = now_ns();
        let Some(w) = self.shell.workspaces.get(ws) else {
            return;
        };
        for k in 0..w.shown_by.len() {
            let v = self.shell.workspaces[ws].shown_by[k];
            if self.shell.views[v as usize].is_overlay()
                || matches!(self.seat.grab, Grab::Pan { view, .. } if view == v)
            {
                continue;
            }
            if self.is_spatial(v) {
                self.follow_row_3d(v, row);
                continue;
            }
            if self.seat.slides.len() <= v as usize {
                self.seat.slides.resize(v as usize + 1, None);
            }
            let from = self.shell.views[v as usize].camera.centre;
            let to = self.follow_target(v, row);
            self.seat.slides[v as usize] = Some((Slide::new(from, to, now), row));
            let o = self.shell.views[v as usize].output as usize;
            self.outputs[o].dirty = true;
        }
    }

    pub(crate) fn follows_moved(&mut self) {
        for v in 0..self.seat.slides.len() {
            if self.seat.slides[v].is_some()
                && let Some(view) = self.shell.views.get(v)
                && let Some(out) = self.outputs.get_mut(view.output as usize)
            {
                out.dirty = true;
            }
        }
    }

    fn follow_target(&self, v: u32, row: Row) -> [f64; 2] {
        if let Some(c) = self.tile_follow_target(v, row) {
            return c;
        }
        let p = self.shell.placements.resolved[row as usize].pos;
        let off = self.follow_offset(v);
        [p[0] + off[0], p[1] + off[1]]
    }

    pub(crate) fn slide_centre(&mut self, view: u32, t: Ns) -> Option<[f64; 2]> {
        if self.screen.pins_due
            && self
                .shell
                .views
                .get(view as usize)
                .is_some_and(|v| v.is_overlay())
        {
            self.place_window_pins();
        }
        if let Some(c) = self.workspace_slide_centre(view, t) {
            return Some(c);
        }
        let (mut slide, row) = (*self.seat.slides.get(view as usize)?)?;
        let to = self.follow_target(view, row);
        slide.track(t, to);
        let ppu = self.shell.views[view as usize].px_per_unit();
        let at = slide.at(t);
        let arrived = slide.arrived(t, ppu);
        if arrived {
            slide = Slide::rest(to, t);
        }
        self.seat.slides[view as usize] = Some((slide, row));
        let next = if arrived {
            [slide.x.to, slide.y.to]
        } else {
            at
        };
        if next != self.shell.views[view as usize].camera.centre {
            self.hold_back_camera(view);
        }
        if arrived {
            return Some([slide.x.to, slide.y.to]);
        }
        Some(at)
    }

    pub(crate) fn sliding(&self, view: u32, _t: Ns) -> bool {
        if self.workspace_sliding(view) {
            return true;
        }
        match self.seat.slides.get(view as usize).copied().flatten() {
            Some((s, row)) => {
                let to = self.follow_target(view, row);
                !s.landed() || s.x.to != to[0] || s.y.to != to[1]
            }
            None => false,
        }
    }

    pub(crate) fn apply_txn_input(&mut self, txn: &lince_wire::Txn) {
        #[cfg(feature = "measure")]
        {
            let now = now_ns();
            for t in self.seat.traces.iter_mut().rev() {
                if t.stage_only || t.seq > txn.covers_input {
                    continue;
                }
                if t.t_answered != 0 {
                    break;
                }
                t.t_answered = now;
            }
        }
        if let Some(focused) = txn.focused {
            let to = focused.map_or(Target::None, Target::Native);
            if self.seat.router.focus().is_native() || to.is_native() {
                let from = self.seat.router.focus();
                if from != to {
                    self.seat.keyboard.reset_compose();
                    if !to.is_native() {
                        self.seat.keyboard.cancel_repeat();
                    }
                    self.seat.before = from;
                    self.note_focus_taken(from, to);
                }
                self.seat.router.set_focus(to);
                self.focus = focused;
            }
        }
        if txn.focus_change.is_some() {
            self.seat.keyboard.reset_compose();
            self.seat.keyboard.cancel_repeat();
        }
        if let Some(ime) = &txn.ime {
            if ime.is_some() {
                self.camera_keys_released();
            }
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
            let from = self.seat.router.focus();
            self.note_focus_taken(from, to);
            self.focus = match to {
                Target::Native(i) => Some(i),
                _ => None,
            };
        }
        let mut out = std::mem::take(&mut self.seat.deliveries);
        self.seat
            .router
            .applied(txn.covers_input, change, now_ns(), &mut out);
        self.seat.deliveries = out;
        if let Some(t) = txn.tab_out {
            self.tab_out(t.item, t.back);
        }
        self.flush_deliveries();
    }

    pub(crate) fn push_hit_map(&mut self, item: ItemId, map: Arc<HitMap>, turn: u64) {
        self.seat.ptr_cache = None;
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

    pub(crate) fn hit_maps_flipped(&mut self) {
        if self.seat.two_maps.is_empty() {
            return;
        }
        let min = self
            .outputs
            .iter()
            .map(|o| o.flipped_turn)
            .min()
            .unwrap_or(0);
        let mut k = 0;
        while k < self.seat.two_maps.len() {
            let item = self.seat.two_maps[k];
            let dropped = self
                .items
                .get_mut(item as usize)
                .and_then(|it| it.hits.drop_older_than(min));
            if let Some(m) = dropped {
                self.retire_hit_map(m);
                self.seat.two_maps.swap_remove(k);
            } else {
                k += 1;
            }
        }
    }

    pub(crate) fn input_tick(&mut self) {
        self.flush_motion();
        self.guests_tick(now_ns());
        self.grant_first_items();
        self.slide_tick(now_ns());
        self.recycle_rows();
        self.tiling_tick();
        self.focus_tick();
        self.drag_hover_tick(now_ns());
        self.sizing_tick(now_ns());
        self.window_children_tick();
        self.release_hidden(now_ns());
        self.clipboard_tick(now_ns());
        self.mode_trial_tick(now_ns());
        self.arrangement_trial_tick(now_ns());
        self.switcher_tick();
        self.report_canvas_view();
        self.report_shown();
        if self.seat.router.deadline().is_some_and(|d| now_ns() >= d) {
            let mut out = std::mem::take(&mut self.seat.deliveries);
            if self.seat.router.tick(now_ns(), &mut out) {
                self.counters.input_overruns += 1;
            }
            self.seat.deliveries = out;
            self.flush_deliveries();
        }
        self.flush_hold();
        self.place_popups();
        if !self.shell.previews.list.is_empty() {
            self.place_previews();
        }
        if !self.shell.holes.list.is_empty() {
            self.place_holes();
        }
        if self.seat.preview_drag.is_some() {
            self.preview_drag_tick();
        }
        self.place_tooltips();
        self.place_highlight();
        if self.screen.files.open() {
            self.keep_pickers_on_top();
        }
        self.tooltip_tick(now_ns());
        self.update_reveals(now_ns());
        self.flush_value_move();
        self.flush_configures(false);
        if !self.seat.constraints.is_empty() || self.seat.host_constraint.is_some() {
            self.sync_host_constraint();
        }
        self.sync_host_cursor();
        for (item, node, samples) in std::mem::take(&mut self.seat.samples) {
            self.links.ui_tx.send(UiEvent::PenSamples {
                item,
                node,
                samples,
            });
        }
        self.links.ui_tx.flush();
        self.links.dyn_cmd.flush();
        if self
            .seat
            .keyboard
            .repeat_due()
            .is_some_and(|d| now_ns() >= d)
        {
            if self.key_owner().is_none() && !self.seat.router.focus().is_native() {
                self.seat.keyboard.cancel_repeat();
            } else if let Some((r, due)) = self.seat.keyboard.take_repeat(now_ns()) {
                self.route_key(
                    InputClass::Key,
                    r.keysym,
                    r.code,
                    true,
                    true,
                    r.mods,
                    r.text,
                    due,
                );
            }
        }
        if let Some(command) = self
            .seat
            .bindings
            .take_held(now_ns(), self.seat.keyboard.repeat.rate_hz)
        {
            let seq = self.next_input_seq();
            self.send_ui(UiEvent::Command {
                seq,
                item: None,
                command,
            });
        }
    }

    pub(crate) fn flush_deliveries(&mut self) {
        let out = std::mem::take(&mut self.seat.deliveries);
        for d in &out {
            let Ordered { seq, time, ev, .. } = &d.event;
            match (d.to, ev) {
                (
                    Target::Native(item),
                    RoutedEv::Key {
                        keysym,
                        code,
                        pressed,
                        repeat,
                        mods,
                        text,
                        ..
                    },
                ) => {
                    self.links.ui_tx.send(UiEvent::Key {
                        seq: *seq,
                        item,
                        keysym: *keysym,
                        code: *code,
                        pressed: *pressed,
                        repeat: *repeat,
                        mods: *mods,
                        text: text.clone(),
                        time: *time,
                    });
                }
                (
                    Target::Native(item),
                    RoutedEv::Press {
                        source,
                        button,
                        node,
                        bind_gen,
                        local,
                        pen,
                        ..
                    },
                ) => {
                    self.button_reply.sent(*seq, now_ns());
                    self.links.ui_tx.send(UiEvent::Pointer {
                        seq: *seq,
                        source: *source,
                        item,
                        node: *node,
                        bind_gen: *bind_gen,
                        kind: PointerKind::Press {
                            button: *button,
                            clicks: 1,
                        },
                        local: *local,
                        mods: self.seat.mods,
                        pen: *pen,
                        time: *time,
                    });
                }
                (
                    Target::Native(item),
                    RoutedEv::Release {
                        source,
                        button,
                        node,
                        bind_gen,
                        local,
                        pen,
                        ..
                    },
                ) => {
                    self.button_reply.sent(*seq, now_ns());
                    self.links.ui_tx.send(UiEvent::Pointer {
                        seq: *seq,
                        source: *source,
                        item,
                        node: *node,
                        bind_gen: *bind_gen,
                        kind: PointerKind::Release { button: *button },
                        local: *local,
                        mods: self.seat.mods,
                        pen: *pen,
                        time: *time,
                    });
                }
                (Target::Native(_), RoutedEv::Touch { .. }) => {}
                (
                    Target::Native(item),
                    RoutedEv::Axis {
                        frame,
                        local,
                        node,
                        bind_gen,
                    },
                ) => {
                    let delta = native_scroll(frame, self.seat.mods.has(Mods::SHIFT));
                    self.links.ui_tx.send(UiEvent::Pointer {
                        seq: *seq,
                        source: PointerSource::Mouse,
                        item,
                        node: *node,
                        bind_gen: *bind_gen,
                        kind: PointerKind::Wheel {
                            delta,
                            steps: frame.steps,
                        },
                        local: *local,
                        mods: self.seat.mods,
                        pen: None,
                        time: *time,
                    });
                }
                (Target::Program(window), ev) => {
                    let pe = match ev {
                        RoutedEv::Key { repeat: true, .. } => continue,
                        RoutedEv::Key {
                            keysym,
                            code,
                            pressed,
                            mods,
                            text,
                            masks,
                            ..
                        } => ProgramEv::Key {
                            keysym: *keysym,
                            code: *code,
                            pressed: *pressed,
                            mods: *mods,
                            text: text.clone(),
                            masks: *masks,
                        },
                        RoutedEv::Press {
                            button,
                            window_local,
                            ..
                        } => ProgramEv::Button {
                            button: *button,
                            pressed: true,
                            local: *window_local,
                        },
                        RoutedEv::Release {
                            button,
                            window_local,
                            ..
                        } => ProgramEv::Button {
                            button: *button,
                            pressed: false,
                            local: *window_local,
                        },
                        RoutedEv::Axis { frame, local, .. } => ProgramEv::Axis {
                            frame: *frame,
                            local: *local,
                        },
                        RoutedEv::Touch { id, phase, local } => ProgramEv::Touch {
                            id: *id,
                            phase: *phase,
                            local: *local,
                        },
                    };
                    self.seat.program.push(ProgramInput {
                        seq: *seq,
                        window,
                        ev: pe,
                        time: *time,
                    });
                    if matches!(
                        ev,
                        RoutedEv::Release {
                            source: PointerSource::Mouse,
                            ..
                        }
                    ) && self.pointer_program() != Some(window)
                    {
                        self.seat.program.push(ProgramInput {
                            seq: *seq,
                            window,
                            ev: ProgramEv::Leave {},
                            time: *time,
                        });
                    }
                }
                (Target::None, _) => self.counters.inputs_dropped += 1,
            }
        }
        let mut out = out;
        out.clear();
        self.seat.deliveries = out;
    }

    pub fn hit_probe(&self, item: ItemId) -> HitProbe {
        let focus = self.seat.router.focus();
        HitProbe {
            maps: self
                .items
                .get(item as usize)
                .map(|it| it.hits.versions())
                .unwrap_or_default(),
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
            masks: self.seat.keyboard.masks(),
            keymap_serial: self.seat.keyboard.serial(),
        }
    }

    pub fn take_program_input(&mut self, out: &mut Vec<ProgramInput>) {
        out.append(&mut self.seat.program);
    }

    pub fn flush_links(&mut self) {
        self.links.ui_tx.flush();
        self.links.dyn_cmd.flush();
        self.links.raster_tx.flush();
    }

    pub(crate) fn send_ui(&mut self, ev: UiEvent) {
        self.links.ui_tx.send(ev);
    }

    pub fn set_mods(&mut self, mods: Mods) {
        self.seat.mods = mods;
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn host_event(&mut self, ev: HostEvent) {
        let known = |o: usize, n: usize| o < n;
        let n = self.outputs.len();
        match ev {
            HostEvent::Flip { output, serial, ts } if known(output, n) => {
                self.on_flip(output, serial, ts, false)
            }
            HostEvent::Presented {
                output,
                serial,
                ts,
                seq,
            } if known(output, n) => self.on_presented(output, serial, ts, seq),
            HostEvent::Discarded { output, serial } if known(output, n) => {
                self.on_flip(output, serial, now_ns(), true)
            }
            HostEvent::TargetReady { output } if known(output, n) => {
                self.outputs[output].dirty = true
            }
            HostEvent::Resized {
                output,
                width,
                height,
            } if known(output, n) => self.on_resize(output, width, height),
            HostEvent::Input { class, code, t_dev } => self.on_input(class, code, t_dev),
            #[cfg(not(target_os = "linux"))]
            HostEvent::NativeKey {
                code,
                symbol,
                pressed,
                repeat,
                text,
                t_dev,
            } => {
                let symbol = self.seat.keyboard.resolve(code, symbol, pressed);
                self.route_key(
                    InputClass::Key,
                    symbol,
                    code,
                    pressed,
                    repeat,
                    self.seat.mods,
                    text.map(|c| c.to_string().into_boxed_str()),
                    t_dev,
                );
            }
            HostEvent::Key {
                code,
                pressed,
                t_dev,
            } => self.raw_key(code, pressed, t_dev),
            HostEvent::Modifiers { masks } => self.host_modifiers(masks),
            HostEvent::Keymap => {
                if let Some(text) = self.host.take_keymap()
                    && self.set_keymap_string(&text).is_err()
                {
                    self.counters.requests_ignored += 1;
                }
                self.update_leds();
            }
            HostEvent::Repeat { rate_hz, delay_ms } => self.set_repeat(rate_hz, delay_ms),
            HostEvent::KeyboardLeft => self.host_keyboard_left(now_ns()),
            HostEvent::Pointer {
                output,
                pos,
                kind,
                t_dev,
            } => self.pointer(output, pos, kind, t_dev),
            HostEvent::Close => self.status.close_requested.store(true, Ordering::Relaxed),
            HostEvent::Presentable {
                output,
                presentable,
            } if known(output, n) => self.host_presentable(output, presentable),
            HostEvent::OutputChanged { output } if known(output, n) => {
                self.host_output_changed(output)
            }
            HostEvent::Session { active } => self.host_session(active),
            HostEvent::Touch {
                output,
                id,
                phase,
                pos,
                t_dev,
            } => self.touch(output, id, phase, pos, t_dev),
            HostEvent::TouchFrame => self.touch_frame(),
            HostEvent::Tablet {
                output,
                tool,
                proximity,
                tip,
                pos,
                pressure,
                tilt,
                rotation,
                t_dev,
            } => self.tablet(
                output,
                tool,
                proximity,
                tip,
                pos,
                PenSample {
                    pos: [0.0, 0.0],
                    pressure,
                    tilt,
                    rotation,
                    time: t_dev,
                },
            ),
            HostEvent::Lid { closed } => self.seat.lid_closed = closed,
            _ => self.counters.requests_ignored += 1,
        }
    }

    pub fn take_close_request(&mut self) -> bool {
        self.status.close_requested.swap(false, Ordering::Relaxed)
    }

    pub fn set_host_shown(&mut self, shown: bool, token: Option<&str>) -> crate::host::Shown {
        self.host.set_shown(shown, token)
    }

    pub fn set_output_magnification(&mut self, o: usize, factor: f32) -> Result<(), String> {
        if o >= self.outputs.len() {
            return Err("This display is not connected.".into());
        }
        if !lince_wire::magnify::valid(factor) {
            return Err(format!(
                "A display is magnified between {} and {} times.",
                lince_wire::magnify::MINIMUM,
                lince_wire::magnify::MAXIMUM
            ));
        }
        self.set_output_saved(o, crate::host::OutputChange::Magnification(factor))
    }

    pub fn output_magnification(&self, o: usize) -> f32 {
        self.output_state(o)
            .map_or(lince_wire::magnify::MINIMUM, |state| state.magnification)
    }

    pub fn pointer_output(&self) -> usize {
        self.seat.output
    }

    pub fn output_modes(&self, o: usize) -> Vec<crate::host::OutputMode> {
        self.host.output_modes(o)
    }

    pub fn try_output_mode(
        &mut self,
        o: usize,
        width: u32,
        height: u32,
        refresh_mhz: Option<u32>,
    ) -> Result<crate::host::OutputMode, String> {
        if self.seat.mode_trial.is_some() || self.seat.arrangement_trial.is_some() {
            return Err("A display mode is being tried: keep it or revert it first.".into());
        }
        let modes = self.host.output_modes(o);
        let Some(before) = modes.iter().find(|m| m.current).copied() else {
            return Err("This display host sets no display mode.".into());
        };
        let nearest = |m: &&crate::host::OutputMode| match refresh_mhz {
            Some(rate) => m.refresh_mhz.abs_diff(rate),
            None => u32::MAX - m.refresh_mhz,
        };
        let Some(wanted) = modes
            .iter()
            .filter(|m| m.width == width && m.height == height)
            .min_by_key(nearest)
            .copied()
        else {
            return Err(format!("This display offers no {width}×{height} mode."));
        };
        if wanted.current {
            return Err("This display shows that mode already.".into());
        }
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.seat.mode_trial = Some(ModeTrial {
            output: o,
            generation: NEXT.fetch_add(1, Ordering::Relaxed),
            reverting: false,
            before: [before.width, before.height, before.refresh_mhz],
            deadline: now_ns().saturating_add(MODE_TRIAL_NS),
        });
        if let Err(why) =
            self.host
                .set_output_mode(o, wanted.width, wanted.height, wanted.refresh_mhz)
        {
            self.seat.mode_trial = None;
            return Err(why);
        }
        Ok(wanted)
    }

    pub fn output_mode_trial(&self) -> Option<(usize, Ns)> {
        self.seat.mode_trial.map(|t| (t.output, t.deadline))
    }

    pub fn confirmable_mode_trial(&self) -> Option<(usize, u64, Ns)> {
        self.seat.mode_trial
            .filter(|t| !t.reverting && now_ns() < t.deadline)
            .map(|t| (t.output, t.generation, t.deadline))
    }

    pub fn keep_output_mode(&mut self) -> Option<usize> {
        self.mode_trial_tick(now_ns());
        self.confirmable_mode_trial()?;
        self.seat.mode_trial.take().map(|t| t.output)
    }

    pub fn revert_output_mode(&mut self) -> Result<Option<usize>, String> {
        let Some(trial) = self.seat.mode_trial.take() else {
            return Ok(None);
        };
        let [width, height, refresh_mhz] = trial.before;
        match self
            .host
            .set_output_mode(trial.output, width, height, refresh_mhz)
        {
            Ok(()) => Ok(Some(trial.output)),
            Err(why) => {
                self.seat.mode_trial = Some(ModeTrial {
                    reverting: true,
                    deadline: now_ns().saturating_add(crate::time::NS_PER_SEC),
                    ..trial
                });
                Err(why)
            }
        }
    }

    pub(crate) fn mode_trial_tick(&mut self, now: Ns) {
        if self.seat.mode_trial.is_some_and(|t| now >= t.deadline) {
            let _ = self.revert_output_mode();
        }
    }

    pub(crate) fn host_presentable(&mut self, o: usize, presentable: bool) {
        if self.seat.unpresentable.len() <= o {
            self.seat.unpresentable.resize(o + 1, false);
        }
        let could = !self.seat.unpresentable[o];
        self.seat.unpresentable[o] = !presentable;
        if could != presentable {
            self.activate_output(self.active_output());
        }
        if !presentable {
            self.cancel_screenshot();
            if matches!(
                self.outputs[o].clock.state,
                crate::present::clock::ClockState::Armed { .. }
            ) {
                let action = self.outputs[o].clock.compose_idle();
                self.apply_timer(o, action);
            }
            return;
        }
        if !could {
            self.outputs[o].damage.add_full();
            self.outputs[o].dirty = true;
        }
    }

    pub fn presentable(&self, o: usize) -> bool {
        !self.seat.unpresentable.get(o).copied().unwrap_or(false)
    }

    pub(crate) fn rephase_idle_clock(&mut self, o: usize) {
        if self.outputs[o].clock.state != crate::present::clock::ClockState::Idle {
            return;
        }
        if let Some(t) = self.host.vblank_time(o) {
            let c = &mut self.outputs[o].clock;
            if t > c.last_vblank || !c.phase_known {
                c.last_vblank = t;
                c.phase_known = true;
            }
        }
    }

    pub(crate) fn arm_idle_for_frame(&mut self, o: usize, not_before: Ns) {
        use crate::present::clock::{ClockState, TimerAction};
        if self.outputs[o].clock.state != ClockState::Idle || !self.presentable(o) {
            return;
        }
        let now = now_ns();
        self.rephase_idle_clock(o);
        let ctx = self.arm_ctx(o, now);
        let clock = &mut self.outputs[o].clock;
        let at_once = std::mem::replace(&mut clock.at_once_when_idle, false);
        let mut action = clock.on_damage(&ctx);
        clock.at_once_when_idle = at_once;
        for _ in 0..4 {
            match clock.state {
                ClockState::Armed { target, .. } if target < not_before => {
                    action = clock.compose_deferred(&ctx)
                }
                _ => break,
            }
        }
        self.apply_timer(o, action);
        self.status.idle[o].store(false, Ordering::Relaxed);
        if action != TimerAction::Keep {
            self.run_look_ahead(o, now);
        }
    }

    pub(crate) fn host_output_changed(&mut self, o: usize) {
        self.cancel_screenshot();
        self.activate_output(self.active_output());
        let Some(desc) = self.host.outputs().get(o).cloned() else {
            return;
        };
        let out = &mut self.outputs[o];
        out.lock.reset();
        let resized = out.desc.width != desc.width || out.desc.height != desc.height;
        let rescaled = out.desc.scale != desc.scale;
        if out.desc.period_ns != desc.period_ns {
            out.governor = crate::present::governor::FlatGovernor::new(desc.period_ns, 1.0);
        }
        out.clock.period_ns = desc.period_ns.max(1);
        out.clock.present_latency_ns = desc.present_latency_ns;
        out.clock.at_once_when_idle = desc.shows_at_once_when_idle;
        if let Some(phase) = desc.phase {
            out.clock.last_vblank = phase;
            out.clock.phase_known = true;
        }
        let (w, h, scale) = (desc.width, desc.height, desc.scale);
        out.desc = OutputDesc {
            width: out.desc.width,
            height: out.desc.height,
            ..desc
        };
        if rescaled {
            for k in 0..self.outputs[o].views.len() {
                let v = self.outputs[o].views[k] as usize;
                let ctx = self.text.ctx_for_scale(scale);
                let view = &mut self.shell.views[v];
                view.px_per_logical = scale;
                view.label_ctx = ctx;
                view.placements_changed = true;
                view.list_dirty = true;
            }
        }
        if resized || rescaled {
            self.on_resize(o, w, h);
        } else {
            self.surfaces
                .events
                .push(crate::surfaces::SurfaceEvent::OutputChanged { output: o });
        }
        self.outputs[o].damage.add_full();
        self.outputs[o].dirty = true;
    }

    pub(crate) fn host_session(&mut self, active: bool) {
        if !active {
            self.cancel_screenshot();
            self.cancel_kanban_drag();
        }
        self.seat.session_inactive = !active;
        if active {
            return;
        }
        self.cancel_hand();
        let now = now_ns();
        let (o, pos) = (self.seat.output, self.seat.pos);
        match self.seat.grab {
            Grab::Move { .. } | Grab::Resize { .. } => self.pointer_release(o, pos, 0, now),
            Grab::Content {
                item,
                node,
                bind_gen,
                ..
            } => {
                self.seat.grab = Grab::None;
                self.send_pointer(item, node, bind_gen, PointerKind::Cancel, [0.0, 0.0], now);
            }
            Grab::Program { window, button } => {
                self.seat.grab = Grab::None;
                self.seat.program.push(ProgramInput {
                    seq: self.input_seq,
                    window,
                    ev: ProgramEv::Button {
                        button,
                        pressed: false,
                        local: [0.0, 0.0],
                    },
                    time: now,
                });
            }
            Grab::Value {
                item,
                node,
                bind_gen,
                last,
                ..
            } => {
                self.seat.grab = Grab::None;
                self.seat.value_move = None;
                self.links.ui_tx.send(UiEvent::Value {
                    item,
                    node,
                    bind_gen,
                    fraction: last,
                    phase: lince_wire::ValuePhase::End,
                });
            }
            Grab::Look { view, .. } => {
                self.camera_looking(view, false);
                self.seat.grab = Grab::None;
            }
            Grab::PreviewDrag { .. } => self.end_preview_drag(None),
            Grab::PendingClick { .. } | Grab::Pan { .. } | Grab::Select { .. } | Grab::None => {
                self.seat.grab = Grab::None
            }
        }
        if self.seat.program_drag {
            self.seat.program_drag = false;
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window: NO_WINDOW,
                ev: ProgramEv::DragCancel {},
                time: now,
            });
        }
        if !self.seat.touches.is_empty() && o < self.outputs.len() {
            self.touch(o, 0, TouchPhase::Cancel, pos, now);
        }
        for (_, t) in std::mem::take(&mut self.seat.tools) {
            match t.down {
                Some(TouchAt::Native {
                    item,
                    node,
                    bind_gen,
                    ..
                }) => self.send_pointer(item, node, bind_gen, PointerKind::Cancel, [0.0, 0.0], now),
                Some(TouchAt::Window(window)) => self.seat.program.push(ProgramInput {
                    seq: self.input_seq,
                    window,
                    ev: ProgramEv::Button {
                        button: button::LEFT,
                        pressed: false,
                        local: [0.0, 0.0],
                    },
                    time: now,
                }),
                _ => {}
            }
        }
        self.seat.gesture = None;
        self.seat.wheel_keep = None;
        if let Some((item, node)) = self.seat.hover.take() {
            self.send_pointer(item, node, 0, PointerKind::Leave, [0.0, 0.0], now);
        }
        self.reveal_hover(None, None, now);
        self.seat.keyboard.cancel_repeat();
        self.flush_deliveries();
    }

    pub(crate) fn release_switched(&mut self, view: u32) {
        let now = now_ns();
        let (o, pos) = (self.seat.output, self.seat.pos);
        let gone_item = |s: &Self, item: ItemId| s.item_row(item).is_some_and(|r| !s.row_shown(r));
        let gone_window = |s: &Self, w: WindowId| s.window_row(w).is_some_and(|r| !s.row_shown(r));
        match self.seat.grab {
            Grab::Move { view: v, row, .. } | Grab::Resize { view: v, row, .. }
                if v == view || !self.row_shown(row) =>
            {
                self.pointer_release(o, pos, 0, now)
            }
            Grab::PendingClick { hit, .. } if hit.view() == view => self.seat.grab = Grab::None,
            Grab::Pan { view: v, .. } if v == view => self.seat.grab = Grab::None,
            Grab::Look { view: v, .. } if v == view => {
                self.camera_looking(v, false);
                self.seat.grab = Grab::None;
            }
            Grab::Select { view: v, .. } if v == view => {
                self.cancel_live_rect();
                self.seat.grab = Grab::None;
            }
            Grab::Content {
                item,
                node,
                bind_gen,
                ..
            } if gone_item(self, item) => {
                self.seat.grab = Grab::None;
                self.send_pointer(item, node, bind_gen, PointerKind::Cancel, [0.0, 0.0], now);
            }
            Grab::Program { window, button } if gone_window(self, window) => {
                self.seat.grab = Grab::None;
                self.seat.program.push(ProgramInput {
                    seq: self.input_seq,
                    window,
                    ev: ProgramEv::Button {
                        button,
                        pressed: false,
                        local: [0.0, 0.0],
                    },
                    time: now,
                });
            }
            Grab::Value {
                item,
                node,
                bind_gen,
                last,
                ..
            } if gone_item(self, item) => {
                self.seat.grab = Grab::None;
                self.seat.value_move = None;
                self.links.ui_tx.send(UiEvent::Value {
                    item,
                    node,
                    bind_gen,
                    fraction: last,
                    phase: lince_wire::ValuePhase::End,
                });
            }
            _ => {}
        }
        if self
            .seat
            .canvas_touch
            .as_ref()
            .is_some_and(|c| c.view == view)
        {
            self.seat.canvas_touch = None;
        }
        for k in 0..self.seat.touches.len() {
            let (id, at) = self.seat.touches[k];
            let gone = match at {
                TouchAt::Canvas { view: v } => v == view,
                TouchAt::Pointer => self.seat.grab == Grab::None,
                TouchAt::Native {
                    item,
                    node,
                    bind_gen,
                    ..
                } if gone_item(self, item) => {
                    self.send_pointer_from(
                        PointerSource::Touch(id),
                        item,
                        node,
                        bind_gen,
                        PointerKind::Cancel,
                        [0.0, 0.0],
                        now,
                    );
                    true
                }
                TouchAt::Window(window) if gone_window(self, window) => {
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Touch {
                            id,
                            phase: TouchPhase::Cancel,
                            local: [0.0, 0.0],
                        },
                        time: now,
                    });
                    if !self.seat.touched.contains(&window) {
                        self.seat.touched.push(window);
                    }
                    true
                }
                _ => false,
            };
            if gone {
                self.seat.touches[k].1 = TouchAt::Nothing;
            }
        }
        for k in 0..self.seat.tools.len() {
            let gone = match self.seat.tools[k].1.down {
                Some(TouchAt::Native {
                    item,
                    node,
                    bind_gen,
                    ..
                }) if gone_item(self, item) => {
                    self.send_pointer(item, node, bind_gen, PointerKind::Cancel, [0.0, 0.0], now);
                    true
                }
                Some(TouchAt::Window(window)) if gone_window(self, window) => {
                    self.seat.program.push(ProgramInput {
                        seq: self.input_seq,
                        window,
                        ev: ProgramEv::Button {
                            button: button::LEFT,
                            pressed: false,
                            local: [0.0, 0.0],
                        },
                        time: now,
                    });
                    true
                }
                _ => false,
            };
            if gone {
                self.seat.tools[k].1.down = Some(TouchAt::Nothing);
            }
        }
        match self.seat.gesture {
            Some(GestureAt::Pinch { view: v, .. }) if v == view => self.seat.gesture = None,
            Some(GestureAt::Kept { view: Some(v), .. }) if v == view => {
                if let Some(GestureAt::Kept { view: kept, .. }) = self.seat.gesture.as_mut() {
                    *kept = None;
                }
            }
            _ => {}
        }
        if let Some((item, node)) = self.seat.hover
            && gone_item(self, item)
        {
            self.seat.hover = None;
            self.send_pointer(item, node, 0, PointerKind::Leave, [0.0, 0.0], now);
        }
        self.flush_deliveries();
    }

    pub(crate) fn next_input_seq(&self) -> InputSeq {
        self.input_seq + 1
    }

    pub(crate) fn tell_glue(&mut self, ev: ProgramEv) {
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window: NO_WINDOW,
            ev,
            time: now_ns(),
        });
    }

    pub(crate) fn tell_program(&mut self, window: WindowId, ev: ProgramEv) {
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window,
            ev,
            time: now_ns(),
        });
    }

    pub(crate) fn damage_output(&mut self, o: usize) {
        if let Some(out) = self.outputs.get_mut(o) {
            out.damage.add_full();
            out.dirty = true;
        }
    }

    fn overview_swipe(&mut self, o: usize, travel: f32, speed: f32) {
        let Some(out) = self.outputs.get(o) else {
            return;
        };
        let h = f64::from(out.desc.height) / f64::from(out.desc.scale.max(1e-3));
        let (travel, speed) = (f64::from(travel), f64::from(speed));
        let fast = speed.abs() >= crate::shell::workspaces::FLING_LPX_S && speed * travel > 0.0;
        if travel == 0.0
            || (travel.abs() < self.shell.switching.gestures.commit_travel(h, 1.0) && !fast)
        {
            return;
        }
        let command = if travel > 0.0 {
            lince_wire::screen::command::OPEN_OVERVIEW
        } else {
            lince_wire::screen::command::CLOSE_OVERVIEW
        };
        self.input_seq += 1;
        self.links.ui_tx.send(UiEvent::Command {
            seq: self.input_seq,
            item: None,
            command,
        });
    }

    #[allow(clippy::too_many_arguments, reason = "the fields of one tablet event")]
    pub fn tablet(
        &mut self,
        o: usize,
        tool: u64,
        proximity: Option<bool>,
        tip: Option<bool>,
        pos: [f64; 2],
        pen: PenSample,
    ) {
        if self.session_locked || o >= self.outputs.len() || self.seat.session_inactive {
            return;
        }
        let source = PointerSource::Tablet((tool ^ (tool >> 32)) as u32);
        let k = match self.seat.tools.iter().position(|(t, _)| *t == tool) {
            Some(k) => k,
            None => {
                self.seat.tools.push((tool, ToolState::default()));
                self.seat.tools.len() - 1
            }
        };
        let state = self.seat.tools[k].1;
        let lift = tip == Some(false) || proximity == Some(false);
        if tip == Some(true) && state.down.is_none() {
            let (at, samples, slot) = match self.hit_displayed(o, pos) {
                Some(Hit::Window { window, .. }) => (TouchAt::Window(window), false, 0),
                Some(
                    h @ Hit::Item {
                        item,
                        region: Some((node, bind_gen, flags, _, _, slot)),
                        ..
                    },
                ) if self.gate_allows(&h, Gesture::Content) => (
                    TouchAt::Native {
                        item,
                        node,
                        bind_gen,
                        focus_on_down: native_press_focus(true, flags),
                    },
                    flags & hit_flags::WANTS_SAMPLES != 0,
                    slot,
                ),
                _ => (TouchAt::Nothing, false, 0),
            };
            self.seat.tools[k].1 = ToolState {
                down: Some(at),
                samples,
                slot,
            };
            self.tool_button(o, pos, at, slot, source, true, pen);
        } else if lift && let Some(at) = state.down {
            self.seat.tools[k].1.down = None;
            self.tool_button(o, pos, at, state.slot, source, false, pen);
        } else if let Some(at) = state.down {
            match at {
                TouchAt::Window(window) => {
                    if let Some(local) = self.window_local_at(o, pos, window) {
                        self.seat.program.push(ProgramInput {
                            seq: self.input_seq,
                            window,
                            ev: ProgramEv::Motion { local },
                            time: pen.time,
                        });
                    }
                }
                TouchAt::Native {
                    item,
                    node,
                    bind_gen,
                    ..
                } => {
                    let local = self.node_local_at(o, pos, item, state.slot);
                    let sample = PenSample { pos: local, ..pen };
                    if state.samples {
                        match self
                            .seat
                            .samples
                            .iter_mut()
                            .find(|(i, n, _)| *i == item && *n == node)
                        {
                            Some((_, _, v)) => v.push(sample),
                            None => self.seat.samples.push((item, node, vec![sample])),
                        }
                    } else {
                        self.input_seq += 1;
                        let seq = self.input_seq;
                        self.links.ui_tx.send(UiEvent::Pointer {
                            seq,
                            source,
                            item,
                            node,
                            bind_gen,
                            kind: PointerKind::Motion,
                            local,
                            mods: self.seat.mods,
                            pen: Some(sample),
                            time: pen.time,
                        });
                    }
                }
                TouchAt::Canvas { .. } | TouchAt::Pointer | TouchAt::Nothing => {}
            }
        }
        if proximity == Some(false) {
            self.seat.tools.retain(|(t, _)| *t != tool);
        }
        self.flush_deliveries();
        self.arm_dirty(now_ns());
    }

    #[allow(clippy::too_many_arguments, reason = "the parts of one tool press")]
    fn tool_button(
        &mut self,
        o: usize,
        pos: [f64; 2],
        at: TouchAt,
        slot: u32,
        source: PointerSource,
        down: bool,
        pen: PenSample,
    ) {
        if down {
            self.activate_output(o);
        }
        let (target, node, bind_gen, local, window_local, sample) = match at {
            TouchAt::Window(window) => {
                let local = self.window_local_at(o, pos, window).unwrap_or([0.0, 0.0]);
                (Target::Program(window), NodeRef(0), 0, local, local, None)
            }
            TouchAt::Native {
                item,
                node,
                bind_gen,
                ..
            } => {
                let local = self.node_local_at(o, pos, item, slot);
                let window_local = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
                (
                    Target::Native(item),
                    node,
                    bind_gen,
                    local,
                    window_local,
                    Some(PenSample { pos: local, ..pen }),
                )
            }
            TouchAt::Canvas { .. } | TouchAt::Pointer | TouchAt::Nothing => return,
        };
        if down && !matches!(at, TouchAt::Native { focus_on_down: false, .. }) {
            self.set_focus(target, false);
        }
        self.input_seq += 1;
        let routed = if down {
            RoutedEv::Press {
                source,
                button: button::LEFT,
                node,
                bind_gen,
                local,
                window_local,
                pen: sample,
            }
        } else {
            RoutedEv::Release {
                source,
                button: button::LEFT,
                node,
                bind_gen,
                local,
                window_local,
                pen: sample,
            }
        };
        let ev = Ordered {
            seq: self.input_seq,
            time: pen.time,
            at: Some(target),
            ev: routed,
        };
        let mut out = std::mem::take(&mut self.seat.deliveries);
        self.seat.router.route(ev, now_ns(), &mut out);
        self.seat.deliveries = out;
    }

    fn node_local_at(&self, o: usize, pos: [f64; 2], item: ItemId, slot: u32) -> [f32; 2] {
        use crate::scene::nodes::{apply, invert};
        let p = self.item_local_at(o, pos, item).unwrap_or([0.0, 0.0]);
        if slot == 0 {
            return p;
        }
        self.nodes
            .composed(slot)
            .and_then(|xf| invert(&xf))
            .map_or(p, |inv| apply(&inv, p))
    }

    pub fn switch_session(&mut self, vt: u32) {
        self.host.switch_session(vt);
    }

    pub(crate) fn update_leds(&mut self) {
        let leds = self.seat.keyboard.leds();
        if leds != self.seat.leds {
            self.seat.leds = leds;
            self.host.set_leds(leds[0], leds[1], leds[2]);
        }
    }

    pub fn lid_closed(&self) -> bool {
        self.seat.lid_closed
    }

    pub fn session_active(&self) -> bool {
        !self.seat.session_inactive
    }

    pub fn set_cursor_image(&mut self, shape: CursorShape, image: Option<CursorImage>) {
        match image {
            Some(i) => {
                self.seat.cursor_images.insert(shape, i);
                for sent in &mut self.seat.cursor_sent {
                    if sent.shape == Some(shape) {
                        sent.shape = None;
                    }
                }
            }
            None => {
                self.seat.cursor_images.remove(&shape);
            }
        }
    }

    fn cursor_wanted(&self, o: usize) -> CursorSent {
        if self.session_locked {
            if o != self.seat.output
                || self.seat.session_inactive
                || self.outputs.get(o).is_none_or(|o| o.lock.window.is_none())
            {
                return CursorSent::default();
            }
            return CursorSent {
                pos: Some(self.seat.pos.map(|v| v as f32)),
                shape: Some(CursorShape::Default),
                image: None,
            };
        }
        if let Some((_, output, point)) = self.seat.hand_cursor
            && !self.seat.session_inactive && o < self.outputs.len() && output == o {
            let shape = if self.seat.hand_owner.is_some() { CursorShape::Grabbing }
                else { CursorShape::Default };
            let shape = [shape, CursorShape::Default].into_iter()
                .find(|s| self.seat.cursor_images.contains_key(s));
            return CursorSent { pos: Some(point), shape, image: None };
        }
        if o != self.seat.output || self.seat.session_inactive || o >= self.outputs.len() {
            return CursorSent::default();
        }
        let pos = Some([self.seat.pos[0] as f32, self.seat.pos[1] as f32]);
        if let Some(image) = self.pointer_image() {
            return CursorSent {
                pos,
                shape: None,
                image: Some(image),
            };
        }
        let Some(want) = self.pointer_shape() else {
            return CursorSent::default();
        };
        let shape = if self.seat.cursor_images.contains_key(&want) {
            Some(want)
        } else if self.seat.cursor_images.contains_key(&CursorShape::Default) {
            Some(CursorShape::Default)
        } else {
            None
        };
        CursorSent {
            pos,
            shape,
            image: None,
        }
    }

    fn pointer_image(&self) -> Option<(u64, u64)> {
        let w = self.pointer_program()?;
        let ProgramCursor::Surface(surface) = *self.seat.program_cursors.get(&w)? else {
            return None;
        };
        self.surfaces
            .program_cursor_image(surface)
            .map(|(serial, _)| (surface, serial))
    }

    fn pointer_shape(&self) -> Option<CursorShape> {
        match self.pointer_program() {
            Some(w) => match self.seat.program_cursors.get(&w) {
                Some(ProgramCursor::Hidden) => None,
                Some(ProgramCursor::Shape(s)) => Some(*s),
                Some(ProgramCursor::Surface(_)) | None => Some(CursorShape::Default),
            },
            None => Some(self.seat.cursor),
        }
    }

    fn sync_host_cursor(&mut self) {
        let o = self.seat.output;
        let want = (o, self.pointer_shape(), self.pointer_image());
        if self.seat.host_cursor == Some(want) {
            return;
        }
        let had_image = self
            .seat
            .host_cursor
            .is_some_and(|h| h.0 == o && h.2.is_some());
        self.seat.host_cursor = Some(want);
        if !self.host.has_cursor_plane(o) {
            if let Some((surface, _)) = want.2
                && let Some((_, image)) = self.surfaces.program_cursor_image(surface)
            {
                self.host.set_cursor_image(o, Some(image));
                return;
            }
            if had_image {
                self.host.set_cursor_image(o, None);
            }
        }
        self.host.set_cursor_shape(o, want.1);
    }

    pub fn cursor_pending(&self, o: usize) -> bool {
        self.cursor_wanted(o) != self.seat.cursor_sent.get(o).copied().unwrap_or_default()
    }

    fn cursor_image_for(&self, o: usize, want: CursorSent) -> Option<CursorImage> {
        if let Some((surface, _)) = want.image {
            return Some(self.surfaces.program_cursor_image(surface)?.1.clone());
        }
        want.shape
            .and_then(|s| self.seat.cursor_images.get(&s).cloned())
            .or_else(|| self.host.fallback_cursor(o))
    }

    pub(crate) fn screenshot_pointer(&self, o: usize) -> Option<([i32; 2], CursorImage)> {
        let want = self.cursor_wanted(o);
        let [x, y] = want.pos?;
        let image = self.cursor_image_for(o, want)?;
        let [hx, hy] = image.hotspot;
        let origin = [
            (x.floor() as i32).saturating_sub(hx),
            (y.floor() as i32).saturating_sub(hy),
        ];
        Some((origin, image))
    }

    pub fn take_cursor_update(&mut self, o: usize) -> CursorUpdate {
        let want = self.cursor_wanted(o);
        if self.seat.cursor_sent.len() <= o {
            self.seat.cursor_sent.resize(o + 1, CursorSent::default());
        }
        let sent = self.seat.cursor_sent[o];
        if want == sent {
            return CursorUpdate::Unchanged;
        }
        self.seat.cursor_sent[o] = want;
        let Some([x, y]) = want.pos else {
            return CursorUpdate::Hide;
        };
        if (want.image != sent.image || want.shape != sent.shape || sent.pos.is_none())
            && let Some(i) = self.cursor_image_for(o, want)
        {
            CursorUpdate::Image {
                width: i.width,
                height: i.height,
                hotspot: i.hotspot,
                argb: i.argb,
                x,
                y,
            }
        } else {
            CursorUpdate::Move { x, y }
        }
    }
}

impl<H: Host> Stage<H> {
    fn outputs_showing(&self, workspace: u8) -> u32 {
        let Some(w) = self.shell.workspaces.get(workspace as usize) else {
            return 0;
        };
        w.shown_by.iter().fold(0, |m, &v| {
            m | 1u32
                .checked_shl(u32::from(self.shell.views[v as usize].output))
                .unwrap_or(0)
        })
    }

    pub(crate) fn hold(&mut self, outputs: u32, key: HeldKey, old: HeldOld) {
        let serial = self.serial;
        for o in 0..self.outputs.len().min(32) {
            if outputs & (1 << o) == 0 {
                continue;
            }
            if self.seat.held.len() <= o {
                self.seat.held.resize_with(o + 1, HeldBack::default);
            }
            self.seat.held[o].record(serial, key, old);
        }
    }

    pub(crate) fn hold_back_row(&mut self, row: Row) {
        if matches!(self.seat.grab, Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row)
        {
            return;
        }
        let Some(&ws) = self.shell.placements.workspace.get(row as usize) else {
            return;
        };
        let outputs = self.outputs_showing(ws);
        if outputs == 0 {
            return;
        }
        let pl = &self.shell.placements;
        let old = HeldOld::Row {
            pose: pl.resolved[row as usize],
            half: pl.half_ext[row as usize],
        };
        self.hold(outputs, HeldKey::Row(row), old);
    }

    pub(crate) fn hold_back_scroll(&mut self, item: ItemId, slot: u32) {
        let (Some(s), Some(row)) = (self.nodes.scroller(slot), self.item_row(item)) else {
            return;
        };
        let outputs = self.outputs_showing(self.shell.placements.workspace[row as usize]);
        if outputs != 0 {
            self.hold(outputs, HeldKey::Scroll(slot), HeldOld::Scroll(s.offset));
        }
    }

    pub(crate) fn hold_back_scrolls(&mut self, item: ItemId, props: &[lince_wire::PropPatch]) {
        use lince_wire::PropPatch as P;
        for p in props {
            if let P::Scroll { slot, .. }
            | P::ScrollAdjust { slot, .. }
            | P::ScrollStickEnd { slot, .. }
            | P::ScrollTo { slot, .. } = *p
            {
                self.hold_back_scroll(item, slot);
            }
        }
    }

    pub(crate) fn hold_back_camera(&mut self, view: u32) {
        let Some(v) = self.shell.views.get(view as usize) else {
            return;
        };
        let ws = v.workspace;
        self.window_pins_moved_in(ws);
        if matches!(self.seat.grab, Grab::Pan { view: v, .. } if v == view) {
            return;
        }
        let Some(v) = self.shell.views.get(view as usize) else {
            return;
        };
        let (output, camera) = (u32::from(v.output), v.camera);
        self.hold(
            1u32.checked_shl(output).unwrap_or(0),
            HeldKey::Camera(view),
            HeldOld::Camera(camera),
        );
    }

    pub(crate) fn held_back_flipped(&mut self, o: usize, serial: u64) {
        if let Some(h) = self.seat.held.get_mut(o) {
            h.flipped(serial);
        }
    }

    fn displayed_point(&self, space: u32, p: [f32; 2], held: &HeldBack) -> [f32; 2] {
        use crate::scene::nodes::{apply, invert};
        let mut chain = [0u32; 32];
        let (mut n, mut s) = (0, space);
        while s != 0 && n < chain.len() {
            chain[n] = s;
            n += 1;
            s = self.nodes.parent_of(s).unwrap_or(0);
        }
        let mut p = p;
        for &s in chain[..n].iter().rev() {
            let (Some(sc), Some(HeldOld::Scroll(old))) =
                (self.nodes.scroller(s), held.get(HeldKey::Scroll(s)))
            else {
                continue;
            };
            let parent = self.nodes.parent_of(s).unwrap_or(0);
            let to_parent = if parent == 0 {
                None
            } else {
                self.nodes.composed(parent)
            };
            let q = match to_parent.and_then(|xf| invert(&xf)) {
                Some(inv) => apply(&inv, p),
                None => p,
            };
            let q = [q[0] + old[0] - sc.offset[0], q[1] + old[1] - sc.offset[1]];
            p = to_parent.map_or(q, |xf| apply(&xf, q));
        }
        p
    }
}

pub(crate) fn figure_scaling(f: [f64; 2], theta: f64) -> [[f64; 2]; 2] {
    let (s, c) = theta.sin_cos();
    [
        [c * c * f[0] + s * s * f[1], c * s * (f[1] - f[0])],
        [c * s * (f[1] - f[0]), s * s * f[0] + c * c * f[1]],
    ]
}

fn view_point_with(
    view: &crate::shell::view::View,
    camera: &crate::shell::view::FlatCamera,
    pos: [f64; 2],
) -> [f64; 2] {
    let t = view.target;
    let ppu = camera.zoom * view.px_per_logical as f64;
    let (cx, cy) = (
        t.x0 as f64 + t.width() as f64 * 0.5,
        t.y0 as f64 + t.height() as f64 * 0.5,
    );
    let (u, w) = ((pos[0] - cx) / ppu, (pos[1] - cy) / ppu);
    let (s, c) = (camera.rot as f64).sin_cos();
    [
        camera.centre[0] + c * u - s * w,
        camera.centre[1] + s * u + c * w,
    ]
}

fn item_point(
    pose: &crate::shell::placements::Pose,
    half: [f32; 3],
    world: [f64; 2],
) -> Option<[f32; 2]> {
    let (origin, m0, m1) = crate::shell::placements::frame_of(pose, half);
    let (a, b, c, d) = (m0[0] as f64, m0[1] as f64, m1[0] as f64, m1[1] as f64);
    let det = a * d - c * b;
    if det.abs() < 1e-12 {
        return None;
    }
    let (dx, dy) = (world[0] - origin[0], world[1] - origin[1]);
    Some([
        ((d * dx - c * dy) / det) as f32,
        ((a * dy - b * dx) / det) as f32,
    ])
}

impl<H: Host> Stage<H> {
    fn value_track(
        &self,
        item: ItemId,
        node: NodeRef,
    ) -> Option<(lince_wire::ValueTrack, [f32; 4])> {
        let o = self.seat.output;
        let flipped = self.outputs.get(o)?.flipped_turn;
        let map = self.items.get(item as usize)?.hits.for_flipped(flipped)?;
        let track = *map.value_of(node)?;
        let r = map
            .regions()
            .iter()
            .find(|r| r.target == node && r.flags & hit_flags::VALUE != 0)?;
        Some((track, r.rect))
    }

    fn move_thumb(&mut self, item: ItemId, track: &lince_wire::ValueTrack, f: [f32; 2]) {
        use crate::scene::nodes::{compose, invert};
        if track.thumb == 0 {
            return;
        }
        let Some(own) = self.nodes.composed(track.thumb) else {
            return;
        };
        let parent = self.nodes.parent_of(track.thumb).unwrap_or(0);
        let local = if parent == 0 {
            Some(own)
        } else {
            self.nodes
                .composed(parent)
                .and_then(|p| invert(&p))
                .map(|inv| compose(&inv, &own))
        };
        let Some(local) = local else {
            return;
        };
        let t = track.thumb_at(f, [local[4], local[5]]);
        let xf = [local[0], local[1], local[2], local[3], t[0], t[1]];
        let crate::stage::Stage { nodes, tables, .. } = self;
        let mut write = |s: u32, v: crate::scene::types::InnerGpu| tables.inners.write(s, v);
        nodes.set_local(track.thumb, xf, &mut write);
        if let Some(row) = self.item_row(item) {
            let h = self.shell.placements.half_ext[row as usize];
            self.damage_row(
                row,
                &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]),
            );
        }
    }

    pub(crate) fn flush_value_move(&mut self) {
        if let Some((item, node, bind_gen, fraction)) = self.seat.value_move.take() {
            self.links.ui_tx.send(UiEvent::Value {
                item,
                node,
                bind_gen,
                fraction,
                phase: lince_wire::ValuePhase::Move,
            });
        }
    }

    #[cfg(feature = "measure")]
    fn trace(&mut self, t: InputTrace) {
        if self.seat.traces.len() >= TRACES {
            self.seat.traces.pop_front();
        }
        self.seat.traces.push_back(t);
    }

    #[cfg(feature = "measure")]
    pub fn input_latency(&self) -> Traced {
        let recs: Vec<Vec<crate::measure::FrameRec>> = self
            .outputs
            .iter()
            .map(|o| o.recs.iter().copied().collect())
            .collect();
        self.seat
            .traces
            .iter()
            .map(|t| (*t, recs.get(t.output as usize).and_then(|r| t.split(r))))
            .collect()
    }
}

pub type Hits = ItemHits;

fn view_contains(view: &crate::shell::view::View, pos: [f64; 2]) -> bool {
    let t = view.target;
    pos[0] >= t.x0 as f64 && pos[1] >= t.y0 as f64 && pos[0] < t.x1 as f64 && pos[1] < t.y1 as f64
}

pub const LINE_PX: f32 = 24.0;

const SWIPE_DECIDE: f32 = 12.0;

const SWIPE_PAUSE_S: f32 = 0.1;

const TOUCH_CONTROL: u32 = hit_flags::CLICK
    | hit_flags::TEXT
    | hit_flags::FOCUSABLE
    | hit_flags::VALUE
    | hit_flags::WANTS_SAMPLES
    | hit_flags::PICK;

fn native_press_focus(click: bool, flags: u32) -> bool {
    flags & (hit_flags::TEXT | hit_flags::FOCUSABLE) != 0
        || (click && flags & hit_flags::KEEP_FOCUS == 0)
}

const CONFIGURE_EVERY_NS: Ns = 16_666_667;

pub fn native_scroll(frame: &AxisFrame, shift: bool) -> [f32; 2] {
    if !frame.is_wheel() {
        return frame.delta;
    }
    let s = frame.step_equiv();
    let d = [s[0] * LINE_PX, s[1] * LINE_PX];
    if shift && d[1] != 0.0 { [d[1], 0.0] } else { d }
}

#[cfg(test)]
mod tests {
    use super::figure_scaling;

    #[cfg(target_os = "linux")]
    #[test]
    fn canvas_pan_starts_from_the_current_camera_before_the_previous_frame_flips() {
        use super::PointerCtl;
        use crate::harness::{NullStageConfig, spawn_null};

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            s.set_camera(view, [700., -120.], 2.);
            let button = lince_wire::button::LEFT;
            s.pointer(0, [400., 240.], PointerCtl::Press { button }, 1);
            s.pointer(0, [440., 260.], PointerCtl::Motion, 2);
            s.pointer(0, [440., 260.], PointerCtl::Release { button }, 3);
            assert_eq!(s.view_camera(view), Some(([680., -130.], 2.)));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn canvas_pan_across_outputs_uses_the_original_monitor_coordinates() {
        use super::PointerCtl;
        use crate::harness::{NullStageConfig, spawn_null};

        let mut cfg = NullStageConfig::default();
        let mut second = cfg.outputs[0].clone();
        second.name = "External".into();
        second.scale = 2.;
        cfg.outputs.push(second);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(cfg, ends, |s| {
            let (a, b) = (s.add_workspace(), s.add_workspace());
            let view = s.add_view(0, a);
            s.add_view(1, b);
            s.set_camera(view, [0., 0.], 1.);
            s.held_back_flipped(0, u64::MAX);
            let button = lince_wire::button::LEFT;
            s.pointer(0, [780., 100.], PointerCtl::Press { button }, 1);
            s.pointer(0, [799., 100.], PointerCtl::Motion, 2);
            s.pointer(1, [20., 200.], PointerCtl::Motion, 3);
            s.pointer(1, [20., 200.], PointerCtl::Release { button }, 4);
            assert_eq!(s.view_camera(view), Some(([-30., 0.], 1.)));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn canvas_pan_supersedes_a_delayed_workspace_transfer_but_keeps_explicit_focus() {
        use super::{PointerCtl, Target};
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::Pose;
        use lince_scene::{Pid, SceneOp, ZAt};

        let mut cfg = NullStageConfig::default();
        let mut second = cfg.outputs[0].clone();
        second.name = "External".into();
        cfg.outputs.push(second);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(cfg, ends, |s| {
            let (a, b) = (s.add_workspace(), s.add_workspace());
            s.add_view(0, a);
            let view = s.add_view(1, b);
            s.set_workspace_pid(a, Pid(1));
            s.set_workspace_pid(b, Pid(2));
            let window = s
                .map_window(a, Pose::flat(600., 70.), [120., 80.], &[])
                .unwrap();
            s.set_window_pid(window, Pid(3));
            s.set_focus(Target::Program(window), false);
            assert!(s.ask_window_move(0, window, b));
            let movement = s.take_workspace_moves().pop().unwrap();
            s.set_gesture_sink(|_| {});
            assert!(s.submit_workspace_move(&movement));
            let button = lince_wire::button::LEFT;
            s.pointer(1, [400., 240.], PointerCtl::Press { button }, 1);
            s.pointer(1, [460., 250.], PointerCtl::Motion, 2);
            s.pointer(1, [460., 250.], PointerCtl::Release { button }, 3);
            let camera = s.view_camera(view);
            s.replay(&[SceneOp::Stack {
                pid: Pid(3),
                workspace: Pid(2),
                at: ZAt::Top,
            }]);
            assert_eq!(s.row_workspace(s.window_row(window).unwrap()), b);
            assert_eq!(s.keyboard_target(), Target::Program(window));
            assert!(
                s.slide_centre(view, crate::time::now_ns() + 1_000_000_000)
                    .is_none()
            );
            assert_eq!(s.view_camera(view), camera);
            s.set_focus(Target::Program(window), true);
            assert!(
                s.slide_centre(view, crate::time::now_ns() + 1_000_000_000)
                    .is_some()
            );
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn pressing_a_completion_keeps_its_query_even_under_click_to_focus() {
        use super::native_press_focus;
        use lince_wire::hit_flags::{CLICK, FOCUSABLE, KEEP_FOCUS, TEXT};

        for click in [false, true] {
            assert!(!native_press_focus(click, CLICK | KEEP_FOCUS));
            assert_eq!(native_press_focus(click, CLICK), click);
            assert_eq!(native_press_focus(click, 0), click);
            assert!(native_press_focus(click, CLICK | FOCUSABLE));
            assert!(native_press_focus(click, TEXT));
        }
    }

    #[test]
    fn clicking_an_already_focused_partial_tile_keeps_the_displayed_pointer_position() {
        use super::{PointerCtl, ProgramEv, Target};
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::Pose;
        use lince_wire::{button, screen::command};

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let [left, middle, _] = [-200., 200., 600.].map(|x| {
                s.map_window(ws, Pose::flat(x, 0.), [400., 480.], &[])
                    .unwrap()
            });
            let target = Target::Program(left);
            s.set_focus(target, false);
            s.tiling_command(command::LAYOUT_COLUMNS);
            for input in std::mem::take(&mut s.seat.program) {
                if let ProgramEv::Configure { serial, size, .. } = input.ev {
                    s.set_window_tree(input.window, size, &[]);
                    s.window_configured(input.window, serial);
                }
            }
            s.user_camera(view, [120., 0.], 1.);
            s.seat.held.clear();
            let w = &s.shell.workspaces[ws as usize];
            s.shell.views[view as usize].update(
                &s.shell.placements,
                &w.members,
                &w.z_list,
                |_| None,
                &mut Vec::new(),
            );
            let at = [120., 240.];
            let button = button::LEFT;
            s.pointer(0, at, PointerCtl::Motion, 1);
            assert_eq!(s.seat.pointer_focus, Some(left));
            for pending_pan in [false, true] {
                s.seat.program.clear();
                s.pointer(0, at, PointerCtl::Press { button }, 2);
                assert!(
                    s.slide_centre(view, crate::time::now_ns() + 1_000_000_000)
                        .is_none()
                );
                assert_eq!(s.view_camera(view), Some(([120., 0.], 1.)));
                if pending_pan {
                    s.user_camera(view, [320., 0.], 1.);
                }
                s.pointer(0, at, PointerCtl::Release { button }, 3);
                assert_eq!(s.keyboard_target(), target);
                assert_eq!(s.seat.pointer_focus, Some(left));
                assert_eq!(s.seat.program.len(), 2);
                for (i, pressed) in s.seat.program.iter().zip([true, false]) {
                    assert_eq!(i.window, left);
                    assert!(matches!(
                        i.ev,
                        ProgramEv::Button { pressed: p, local, .. }
                            if p == pressed && local == [240., 240.]
                    ));
                }
            }
            s.set_focus(target, true);
            assert_eq!(s.shell.tiling.strips[&ws].strip_x, 0.);
            s.set_focus(Target::Program(middle), false);
            assert_eq!(s.shell.tiling.strips[&ws].focus, s.window_row(middle));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn orbit_proxies_pick_on_click_and_move_on_drag_without_panning() {
        use super::{Hit, PointerCtl, pl_flags};
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::{Authority, Pose};
        use crate::shell::view::Lod;
        use lince_wire::{UiEvent, button};
        for zoom in [0.25, 0.1] {
            let (ends, mut content, _dynamics) = lince_wire::channels().unwrap();
            let (stage, _grants, node) = spawn_null(NullStageConfig::default(), ends, move |s| {
                let ws = s.add_workspace();
                let view = s.add_view(0, ws);
                s.set_camera(view, [0., 0.], zoom);
                let start = [300., 200.];
                let [x, y] = s.view_point(view, start);
                let item = s
                    .add_item(ws, Pose::flat(x, y), [11., 11., 0.], 0, Authority::Authored)
                    .unwrap();
                let row = s.item_row(item).unwrap();
                s.shell.placements.flags[row as usize] |= pl_flags::ORBIT;
                let workspace = &s.shell.workspaces[ws as usize];
                let visible = &mut s.shell.views[view as usize];
                visible.update(
                    &s.shell.placements,
                    &workspace.members,
                    &workspace.z_list,
                    |_| None,
                    &mut Vec::new(),
                );
                assert_eq!(visible.visible[0].lod, Lod::Proxy);
                s.held_back_flipped(0, s.serial + 1);
                assert!(matches!(
                    s.press_hit(0, start),
                    Some(Hit::Item { item: target, region: None, .. }) if target == item
                ));
                let camera = s.view_camera(view).unwrap();
                let end = [330., 220.];
                let expected = s.view_point(view, end);
                let button = button::LEFT;
                s.pointer(0, start, PointerCtl::Press { button }, 1);
                s.pointer(0, start, PointerCtl::Release { button }, 2);
                s.pointer(0, start, PointerCtl::Press { button }, 3);
                s.pointer(0, end, PointerCtl::Motion, 4);
                s.pointer(0, end, PointerCtl::Release { button }, 5);
                assert_eq!(s.view_camera(view).unwrap(), camera);
                assert_eq!(s.shell.placements.resolved[row as usize].pos[..2], expected);
                s.held_back_flipped(0, s.serial + 1);
                assert!(matches!(s.press_hit(0, start), Some(Hit::Background { .. })));
                s.pointer(0, start, PointerCtl::Press { button }, 6);
                s.pointer(0, end, PointerCtl::Motion, 7);
                s.pointer(0, end, PointerCtl::Release { button }, 8);
                assert_ne!(s.view_camera(view).unwrap(), camera);
                item
            })
            .unwrap();
            stage.stop().unwrap();
            let picks = std::iter::from_fn(|| content.ui_rx.recv())
                .filter_map(|ev| match ev {
                    UiEvent::PickRecord { item } => Some(item),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(picks, [node]);
        }
    }

    #[test]
    fn a_banded_area_passes_through_clicks_and_scrolls_but_moves_on_right_drag() {
        use super::{Hit, HitTest, PointerCtl};
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::{Authority, Pose};
        use crate::shell::view::{Lod, VisRow};
        use lince_wire::{CursorShape, HitMap, HitRegion, NodeRef, button, hit_flags};

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let start = [300., 200.];
            let [x, y] = s.view_point(view, start);
            let item = s
                .add_item(ws, Pose::flat(x, y), [100., 50., 0.], 0, Authority::Authored)
                .unwrap();
            let row = s.item_row(item).unwrap();
            s.shell.views[view as usize].visible.push(VisRow {
                row,
                lod: Lod::Live,
                occluded: false,
            });
            let edge = HitRegion::rect(
                [0., 0., 200., 8.],
                NodeRef(0),
                0,
                hit_flags::DRAG | hit_flags::DRAG_INTERIOR,
                CursorShape::Default,
            );
            s.push_hit_map(item, HitMap::new(vec![edge]).into(), 0);
            for test in [HitTest::Pointer, HitTest::Wheel] {
                assert!(matches!(
                    s.press_hit_for(0, start, test),
                    Some(Hit::Background { .. })
                ));
            }
            let camera = s.view_camera(view).unwrap();
            let end = [330., 220.];
            let expected = s.view_point(view, end);
            let button = button::RIGHT;
            s.pointer(0, start, PointerCtl::Press { button }, 1);
            s.pointer(0, end, PointerCtl::Motion, 2);
            s.pointer(0, end, PointerCtl::Release { button }, 3);
            assert_eq!(s.view_camera(view).unwrap(), camera);
            assert_eq!(s.shell.placements.resolved[row as usize].pos[..2], expected);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn going_inactive_cancels_a_hand_drag_back_to_its_start() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::{Authority, Pose};

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, (ended, owner, pos)) =
            spawn_null(NullStageConfig::default(), ends, |s| {
                let ws = s.add_workspace();
                let view = s.add_view(0, ws);
                let item = s
                    .add_item(
                        ws,
                        Pose::flat(10.0, 20.0),
                        [100.0, 50.0, 0.0],
                        0,
                        Authority::Authored,
                    )
                    .unwrap();
                let row = s.item_row(item).unwrap();
                s.seat.grab = super::Grab::Move {
                    row,
                    view,
                    offset: [0.0, 0.0],
                    start: [10.0, 20.0],
                };
                s.seat.hand_owner = Some(item);
                s.move_row(row, 60.0, 70.0);
                s.host_session(false);
                let p = s.shell.placements.resolved[row as usize].pos;
                (
                    matches!(s.seat.grab, super::Grab::None),
                    s.seat.hand_owner,
                    [p[0], p[1]],
                )
            })
            .unwrap();
        stage.stop().unwrap();
        assert!(ended, "the grab ended");
        assert_eq!(owner, None, "no hand holds anything");
        assert_eq!(pos, [10.0, 20.0], "the item went back to where the hand took it");
    }

    #[test]
    fn keyboard_focus_loss_rejects_a_projected_release_and_clears_the_hand_cursor() {
        use super::HandMotion::*;
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::placements::{Authority, Pose};
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, results) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0,ws);
            let item=s.add_item(ws,Pose::flat(0.,0.),[10.,10.,0.],0,Authority::Authored).unwrap();
            let p=[0.5,0.45];
            s.hand_motion(item,0,Hover(p));
            let visible=s.hand_pointing(item);
            let begin=s.projected_hand(item, Begin(p));
            let accepted=begin.load(super::Ordering::Acquire);
            let queued = s.projected_hand(item, End(p));
            s.projected_hand(item, Hover(p));
            assert!(queued.load(super::Ordering::Acquire));
            s.host_keyboard_left(1);
            assert!(!queued.load(super::Ordering::Acquire));
            let release=s.projected_hand(item, End(p));
            (visible,accepted,s.hand_pointing(item),begin.load(super::Ordering::Acquire),release.load(super::Ordering::Acquire))
        }).unwrap();
        stage.stop().unwrap();
        assert_eq!(results,(true,true,false,false,false));
    }

    #[test]
    fn panel_scroll_damages_its_translated_viewport() {
        use crate::geom::IRect;
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::scene::{nodes::IDENTITY, types::NONE};
        use crate::shell::placements::{Authority, Pose};

        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, rects) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_overlay_view(0, ws);
            let item = s
                .add_item(
                    ws,
                    Pose::flat(400.0, 240.0),
                    [400.0, 240.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            let row = s.item_row(item).unwrap();
            let mut parent = IDENTITY;
            parent[4..].copy_from_slice(&[16.0, 55.0]);
            let mut write = |_, _| {};
            s.nodes
                .add(300, item, row, NONE, parent, 0, 1.0, &mut write);
            s.nodes
                .add(301, item, row, 300, IDENTITY, 0, 1.0, &mut write);
            s.nodes
                .set_scroller(301, [4.0, 3.0, 380.0, 280.0], [380.0, 900.0], &mut write);
            s.outputs[0].damage.current.clear();
            s.damage_panel_scroll(row, view, 301);
            s.outputs[0].damage.current.rects().to_vec()
        })
        .unwrap();
        stage.stop().unwrap();
        assert_eq!(rects.len(), 1);
        assert_eq!(rects[0].rect, IRect::new(18, 56, 402, 340));
    }

    fn close(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(x, y)| (x - y).abs() < 1e-12)
    }

    #[test]
    fn a_figures_scaling_turns_with_the_views_difference() {
        assert!(
            close(figure_scaling([2.0, 0.5], 0.0), [[2.0, 0.0], [0.0, 0.5]]),
            "views that turn alike"
        );
        assert!(
            close(
                figure_scaling([2.0, 0.5], std::f64::consts::FRAC_PI_2),
                [[0.5, 0.0], [0.0, 2.0]]
            ),
            "a quarter turn swaps the axes"
        );
        assert!(
            close(
                figure_scaling([2.0, 1.0], std::f64::consts::FRAC_PI_4),
                [[1.5, -0.5], [-0.5, 1.5]]
            ),
            "45°"
        );
    }
}
