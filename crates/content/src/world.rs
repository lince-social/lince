use crate::bus::{FieldId, RecordId};
use crate::encode::Encoder;
use crate::list::ListState;
use crate::reactive::{Host, Rt, RtExt, ScopeId};
use crate::rows::{Action, NIL, NodeIdx, NodeKind, Rows, Semantics, TextData, TextSource, dirty};
use crate::store::Store;
use crate::style::{LayoutStyle, Styles, TextStyle, TextStyleId, Visual};
use crate::template::{Instance, Template};
use crate::text::TextSys;
use lince_wire::gpu::NONE;
use lince_wire::{CursorShape, ItemId, Lod, PropPatch, ShellRequest};
use rustc_hash::{FxHashMap, FxHashSet};
use std::rc::Rc;
use std::sync::Arc;

pub type Builder = Rc<dyn Fn(&mut World, ItemId, NodeIdx)>;

pub type ActionFn = Rc<dyn Fn(&mut World, NodeIdx, [u32; 2])>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldBinding {
    Local,
    Cell { record: RecordId, field: FieldId },
}

pub type PasteFn = Box<dyn FnOnce(&mut World, &str, Arc<[u8]>)>;

pub struct PendingPaste {
    pub node: NodeIdx,
    pub ver: u32,
    pub mimes: Arc<[Arc<str>]>,
    pub then: Option<PasteFn>,
}

pub const TEXT_MIMES: [&str; 3] = [crate::content::TEXT_MIME, "text/plain", "UTF8_STRING"];

pub fn is_text_mime(mime: &str) -> bool {
    mime.starts_with("text/plain") || matches!(mime, "UTF8_STRING" | "STRING" | "TEXT")
}

pub struct FieldState {
    pub field: crate::text::field::Field,
    pub binding: FieldBinding,
    pub(crate) save_border: Option<u32>,
    pub on_submit: Option<Action>,
    pub changed: crate::reactive::SignalId,
    pub history: crate::text::undo::TextUndo,
    pub history_held: bool,
    pub before_history: Option<(String, bool)>,
    pub(crate) line_scroll: f32,
    pub rows: Option<crate::field_rows::FieldRows>,
}

#[derive(Clone, Debug, Default)]
pub struct Owner {
    pub slot: u32,
    pub parent_slot: u32,
    pub xf: [f32; 2],
    pub added: bool,
    pub chunk: Option<lince_wire::ArenaRange>,
    pub clip: u32,
    pub clip_rect: [f32; 4],
    pub clip_parent: u32,
    pub scroll: Option<([f32; 4], [f32; 2])>,
    pub spin: Option<Spin>,
    pub spin_sent: Option<Spin>,
    pub ease: Option<Ease>,
    pub ease_sent: Option<Ease>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ease {
    pub from: [f32; 6],
    pub to: [f32; 6],
    pub opacity: [f32; 2],
    pub omega: f32,
    pub epoch: lince_wire::Ns,
    pub reach: f32,
}

impl Ease {
    pub const PLACE: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    pub fn moved(d: [f32; 2]) -> [f32; 6] {
        [1.0, 0.0, 0.0, 1.0, d[0], d[1]]
    }

    pub fn scaled(k: f32, c: [f32; 2]) -> [f32; 6] {
        [k, 0.0, 0.0, k, c[0] * (1.0 - k), c[1] * (1.0 - k)]
    }

    pub fn turned(angle: f64, c: [f32; 2]) -> [f32; 6] {
        let (s, k) = angle.sin_cos();
        let (s, k) = (s as f32, k as f32);
        [
            k,
            s,
            -s,
            k,
            c[0] - (k * c[0] - s * c[1]),
            c[1] - (s * c[0] + k * c[1]),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spin {
    pub pivot: [f32; 2],
    pub rate: f64,
    pub epoch: lince_wire::Ns,
    pub radius: f32,
    pub step_px: f32,
    pub upright: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BodyHit {
    Whole,
    Band(f32),
    None,
}

pub struct Item {
    pub live_identity: std::cell::OnceCell<u128>,
    pub id: ItemId,
    pub root: NodeIdx,
    pub scope: Option<ScopeId>,
    pub size: [f32; 2],
    pub size_serial: u32,
    pub px_per_logical: f32,
    pub demand: Lod,
    pub scale: f32,
    pub builder: Option<Builder>,
    pub chunks: Vec<NodeIdx>,
    pub summary: Option<lince_wire::ArenaRange>,
    pub title: Arc<str>,
    pub record: Option<RecordId>,
    pub owner: Option<ItemId>,
    pub body: BodyHit,
    pub presentational: bool,
    pub summary_slots: Option<(u32, u32, u32)>,
    pub summary_clip: Option<([f32; 2], bool)>,
    pub summary_dirty: bool,
    pub natural: Option<[f32; 2]>,
    pub natural_sent: Option<[f32; 2]>,
    pub props: Vec<PropPatch>,
    pub serial_dirty: bool,
    pub release_at: Option<u64>,
    pub live_at: Option<u64>,
    pub size_sig: Option<crate::reactive::SignalId>,
    pub(crate) demand_sig: Option<crate::reactive::SignalId>,
}

impl Item {
    pub fn new(id: ItemId, title: &str) -> Self {
        Item {
            id,
            live_identity: Default::default(),
            root: NIL,
            scope: None,
            size: [0.0, 0.0],
            size_serial: 0,
            px_per_logical: 1.0,
            scale: 1.0,
            demand: Lod::Hidden,
            builder: None,
            chunks: Vec::new(),
            summary: None,
            title: title.into(),
            record: None,
            owner: None,
            body: BodyHit::Whole,
            presentational: false,
            summary_slots: None,
            summary_clip: None,
            summary_dirty: false,
            natural: None,
            natural_sent: None,
            props: Vec::new(),
            serial_dirty: false,
            release_at: None,
            live_at: None,
            size_sig: None,
            demand_sig: None,
        }
    }

    pub fn is_live(&self) -> bool {
        self.root != NIL
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldStats {
    pub nodes_built: u64,
    pub layouts: u64,
    pub text_layouts: u64,
    pub chunks_encoded: u64,
    pub prims_encoded: u64,
    pub hit_maps: u64,
    pub presses_dropped: u64,
    pub items_built: u64,
    pub items_released: u64,
}

pub type TimerId = u64;

#[cfg(feature = "measure")]
static TIMER_COUNTS: std::sync::Mutex<std::collections::BTreeMap<(&'static str, u32, u32), u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(feature = "measure")]
pub fn fired_timers() -> std::collections::BTreeMap<String, u64> {
    TIMER_COUNTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|((file, line, column), v)| (format!("{file}:{line}:{column}"), *v))
        .collect()
}

struct Timer {
    #[cfg(feature = "measure")]
    from: &'static std::panic::Location<'static>,
    due: u64,
    id: TimerId,
    needs_readers: Option<crate::reactive::SignalId>,
    f: Box<dyn FnOnce(&mut World)>,
}

impl Timer {
    fn active(&self, rt: &Rt<World>) -> bool {
        self.needs_readers.is_none_or(|s| !rt.readers(s).is_empty())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Location {
    pub output: u8,
    pub workspace: u8,
}

pub struct World {
    pub location: Location,
    edit_modes: FxHashMap<u8, crate::reactive::Signal<bool>>,
    pub mounted_windows: FxHashMap<lince_wire::WindowId, u8>,
    pub rt: Rt<World>,
    pub rows: Rows,
    pub styles: Styles,
    pub text: TextSys,
    pub fields: FxHashMap<NodeIdx, FieldState>,
    pub store: Store,
    pub items: FxHashMap<ItemId, Item>,
    pub items_gen: u64,
    pub lists: FxHashMap<NodeIdx, ListState>,
    pub templates: Vec<Rc<Template>>,
    pub instances: Vec<Option<Instance>>,
    pub(crate) instance_free: Vec<u32>,
    pub(crate) tpl_click: Option<u32>,
    pub actions: Vec<ActionFn>,
    pub enc: Encoder,
    pub owners: FxHashMap<NodeIdx, Owner>,
    pub focus: Option<(ItemId, NodeIdx)>,
    pub pressed: Option<(ItemId, NodeIdx)>,
    pub paint_dirty: FxHashSet<NodeIdx>,
    pub layout_dirty: FxHashSet<ItemId>,
    pub hit_dirty: FxHashSet<ItemId>,
    pub sem_dirty: FxHashSet<NodeIdx>,
    pub moved_owners: FxHashSet<NodeIdx>,
    pub(crate) gone: Vec<lince_wire::ItemUpdate>,
    pub(crate) layout_resized: FxHashSet<NodeIdx>,
    pub(crate) scroll_extents: FxHashSet<NodeIdx>,
    pub building: Option<ItemId>,
    pub ime_dirty: bool,
    pub(crate) primary: Option<(u32, String)>,
    pub selections: FxHashMap<u32, Arc<str>>,
    pub(crate) binary_selections: FxHashMap<u32, (Arc<str>, Arc<[u8]>)>,
    pub pastes: FxHashMap<lince_wire::InputSeq, PendingPaste>,
    pub next_selection: u32,
    pub(crate) shell: Vec<ShellRequest>,
    popup_anchors: Vec<(usize, NodeIdx)>,
    pub now_ns: u64,
    pub step_started: u64,
    pub step_rows: u32,
    pub step_build_ns: u64,
    pub row_post_ns: u64,
    pub stats: WorldStats,
    pub notices: Vec<Arc<str>>,
    pub(crate) save_feedback: crate::save_feedback::Feedback,
    pub schema: crate::bus::FieldCatalogue,
    pub placed: FxHashMap<ItemId, crate::place::Owned>,
    pub dyn_out: Vec<lince_wire::DynCmd>,
    pub(crate) placed_sig: Option<crate::reactive::SignalId>,
    pub early: FxHashMap<ItemId, Early>,
    pub(crate) inert: rustc_hash::FxHashSet<ItemId>,
    pub wants_build: Vec<ItemId>,
    pub ops: Operations,
    kept: FxHashMap<ItemId, ScopeId>,
    pub(crate) scroll_sticks: FxHashMap<NodeIdx, bool>,
    pub area_status: FxHashMap<lince_wire::dynamics::AreaId, crate::content::AreaStatus>,
    area_sig: Option<crate::reactive::SignalId>,
    pub stage_focus: Option<ItemId>,
    pub focus_moved: Option<Option<ItemId>>,
    pub focus_by_keyboard: bool,
    pub(crate) in_key: bool,
    pub(crate) pending_reveal: Option<NodeIdx>,
    pub(crate) modals: Vec<ItemId>,
    pub(crate) tab_kept: Vec<ItemId>,
    focus_sig: Option<crate::reactive::SignalId>,
    keyboard_held: bool,
    held_sig: Option<crate::reactive::SignalId>,
    pub focus_ring: Visual,
    pub focus_ring_offset: f32,
    pub mono_face: crate::text::FaceId,
    pub(crate) lang: crate::lang::Lang,
    commands: FxHashMap<u32, Vec<(u64, CommandFn)>>,
    shell_listeners: Vec<(u64, ShellFn)>,
    next_handler: u64,
    pub paints: FxHashMap<NodeIdx, Paint>,
    pub over_effect: FxHashSet<ItemId>,
    pub strokes: FxHashMap<NodeIdx, Rc<[Stroke]>>,
    pub item_blocks: std::collections::VecDeque<(ItemId, u32, u32)>,
    pub images: crate::image::Images,
    pub media: crate::media::Medias,
    pub items_dirty: FxHashSet<ItemId>,
    pub immediate: FxHashSet<ItemId>,
    pub code_views: FxHashMap<NodeIdx, crate::code::CodeView>,
    pub line_marks: FxHashMap<NodeIdx, crate::code::LineMarks>,
    pub remote_cursors: crate::remote_cursors::RemoteCursors,
    pub code_stats: crate::code::CodeStats,
    pub jobs: crate::jobs::Jobs,
    pub input_seq: lince_wire::InputSeq,
    tooltip_sig: Option<crate::reactive::Signal<bool>>,
    local_offsets: Option<LocalOffsets>,
    local_sig: Option<crate::reactive::Signal<u32>>,
    pub terms: FxHashMap<NodeIdx, crate::term::TermView>,
    pub term_rows: FxHashMap<NodeIdx, crate::term::TermRow>,
    pub(crate) term_screens: FxHashMap<NodeIdx, NodeIdx>,
    pub(crate) scroll_tos: FxHashMap<NodeIdx, [f32; 4]>,
    pub term_tables: FxHashMap<crate::style::TextStyleId, crate::text::CellTable>,
    pub(crate) term_changed: Vec<u16>,
    pub term_stats: crate::term::TermStats,
    pub wake: Option<Arc<lince_wire::Wake>>,
    pub(crate) turn_end: Vec<TurnEndHook>,
    timers: Vec<Timer>,
    timer_seq: TimerId,
    exts: FxHashMap<std::any::TypeId, Rc<dyn std::any::Any>>,
    pub files: crate::files::Files,
    pub drags: crate::drag::Drags,
    pub(crate) gate: crate::gate::Gate,
    pub(crate) previews: crate::previews::Previews,
    pub scroll_groups: crate::scroll::ScrollGroups,
    pub(crate) area_fields: FxHashMap<ItemId, smallvec::SmallVec<[NodeIdx; 1]>>,
    pub(crate) area_touched: Vec<NodeIdx>,
    pub(crate) area_owed: Vec<NodeIdx>,
    pub(crate) scroll_offsets: FxHashMap<u32, [f32; 2]>,
    pub(crate) scroll_adjusts: FxHashMap<NodeIdx, Vec<(f32, f32)>>,
}

pub type LocalOffsets = Rc<dyn Fn(i64) -> i32>;

pub type TurnEndHook = std::rc::Rc<dyn Fn(&mut World)>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeclareAt {
    pub workspace: u8,
    pub pose: lince_wire::dynamics::Pose,
    pub size: [f32; 2],
    pub layer: u8,
}

pub type Binder = Rc<dyn Fn(&mut World, ItemId)>;

pub type CommandFn = Rc<dyn Fn(&mut World, Option<ItemId>, lince_wire::InputSeq)>;
pub type ShellFn = Rc<dyn Fn(&mut World, &ShellEvent)>;

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ShellEvent {
    RecordInput(lince_wire::event::RecordInput),
    WindowUnmounted { window: lince_wire::WindowId },
    AreaCrossing {
        item: ItemId,
        change: lince_wire::dynamics::AreaChange,
    },
    AreaMembership {
        item: ItemId,
        change: lince_wire::dynamics::AreaChange,
    },
    PopupDismissed { popup: ItemId },
    Tooltip {
        item: ItemId,
        node: NodeIdx,
        bind_gen: u32,
        on: bool,
        by_keyboard: bool,
        text: Option<Arc<str>>,
        anchored: bool,
    },
    Mode {
        workspace: u8,
        edit: bool,
    },
    DeleteRequest {
        items: Vec<ItemId>,
        windows: Vec<lince_wire::WindowId>,
    },
    CanvasView { workspace: u8, zoom: f64, tiled: bool },
    DoorReturn {
        output: u8,
        workspace: u8,
        index: usize,
        from: u8,
        pose: lince_wire::scale::SurfacePose,
    },
    DoorObservers {
        workspace: u8,
        views: std::sync::Arc<[lince_wire::scale::SurfaceObserver]>,
    },
    SurfaceAim {workspace:u8, target:Option<[f32;2]>},
    SurfaceObservers { workspace:u8, views: std::sync::Arc<[lince_wire::scale::SurfaceObserver]> },
    SurfaceView { workspace:u8, pose: Option<lince_wire::scale::SurfacePose>, centre:[f64;2], zoom:f64 },
    TravelChanged { workspace: u8, mode: lince_wire::screen::SpatialTravel, speed: f64 },
    VisitWorkspace { workspace: u8, target: Arc<lince_wire::cards::HostedArrival> },
    WorkspaceShown { output: u8, workspace: u8 },
    WorkspaceActive { output: u8, workspace: u8 },
    Frame { item: ItemId, time: u64, interval: u64 },
    Presented { item: ItemId, stamp: u64, time: u64 },
    Selection {
        items: Vec<ItemId>,
        windows: Vec<lince_wire::WindowId>,
        workspace: Option<u8>,
    },
    FileGranted {
        item: ItemId,
        grants: Vec<lince_wire::FileGrant>,
    },
    FileRefused { item: ItemId, reason: Box<str> },
    CommandRefused { command: u32, reason: Arc<str> },
    Dropped {
        from: ItemId,
        at: lince_wire::DropAt,
        data: Vec<lince_wire::DragData>,
    },
    EffectChecked {
        effect: u64,
        revision: u64,
        diagnostics: Vec<lince_wire::EffectDiagnostic>,
    },
    TextureFailed { id: Arc<str>, why: Arc<str> },
    TileGroup {
        workspace: u8,
        group: u32,
        members: Vec<lince_wire::Placed>,
        active: u32,
    },
    Switcher(lince_wire::SwitcherEvent),
    Scratch { items: Vec<lince_wire::Placed> },
    Subject {
        item: ItemId,
        flags: u32,
        grouped: bool,
        one_group: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    Solid,
    PickerHsv {
        hue: f32,
    },
    PickerHue,
    Gradient {
        from: u32,
        to: u32,
        angle: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub width: f32,
    pub colour: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Operations {
    pub forbidden: FxHashSet<Arc<str>>,
    pub done: Vec<(ItemId, Arc<str>)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Early {
    pub config: Option<(u32, [f32; 2], f32)>,
    pub demand: Option<Lod>,
}

pub struct EventFence {
    pub allows:fn(&World, Option<ItemId>, Option<ItemId>) -> bool,
    pub watch:fn(&mut World),
}

impl Host for World {
    fn allows_delivery(&self, from: Option<ItemId>, to: Option<ItemId>) -> bool {
        from == to
            || self
                .ext::<EventFence>()
                .is_none_or(|f| (f.allows)(self, from, to))
    }

    fn rt(&mut self) -> &mut Rt<World> {
        &mut self.rt
    }

    fn rt_ref(&self) -> &Rt<World> {
        &self.rt
    }

    fn release_node(&mut self, n: u32) {
        if !self.rows.is_live(n) {
            return;
        }
        let item = self.rows.item[n as usize];
        let parent = self.rows.parent[n as usize];
        if let Some(o) = self.owners.get(&n) {
            self.scroll_offsets.remove(&o.slot);
        }
        if let Some(o) = self.owners.remove(&n)
            && let Some(it) = self.items.get_mut(&item)
        {
            if o.added {
                it.props.push(PropPatch::Remove { slot: o.slot });
                self.items_dirty.insert(item);
            } else {
                self.enc.unused_inner(o.slot);
            }
            if o.clip != 0
                && matches!(
                    self.rows.kind[n as usize],
                    NodeKind::Scroll | NodeKind::List
                )
            {
                it.props.push(PropPatch::RemoveClip { slot: o.clip });
                self.items_dirty.insert(item);
            }
        }
        if let Some(c) = self.enc.clips.remove(&n)
            && let Some(it) = self.items.get_mut(&item)
        {
            it.props.push(PropPatch::RemoveClip { slot: c.slot });
            self.items_dirty.insert(item);
        }
        self.forget_save_deadline(n);
        if self.fields.remove(&n).is_some_and(|fs| fs.rows.is_some())
            && let Some(v) = self.area_fields.get_mut(&item)
        {
            v.retain(|f| *f != n);
            if v.is_empty() {
                self.area_fields.remove(&item);
            }
            self.area_owed.retain(|f| *f != n);
            self.area_touched.retain(|f| *f != n);
        }
        self.scroll_adjusts.remove(&n);
        self.paints.remove(&n);
        self.strokes.remove(&n);
        self.image_node_released(n);
        self.media_node_released(n);
        self.scroll_sticks.remove(&n);
        self.line_marks.remove(&n);
        self.code_views.remove(&n);
        self.terms.remove(&n);
        self.term_rows.remove(&n);
        self.term_screens.remove(&n);
        self.scroll_tos.remove(&n);
        if self.pending_reveal == Some(n) {
            self.pending_reveal = None;
        }
        self.scroll_groups.released(n);
        if let Some(l) = self.lists.remove(&n) {
            crate::list::release(self, l);
        }
        if self.focus.is_some_and(|f| f.1 == n) {
            self.focus = None;
            self.ime_dirty = true;
        }
        if self.pressed.is_some_and(|p| p.1 == n) {
            self.native_event(n, crate::NativeEvent::Cancelled);
            self.pressed = None;
        }
        self.scroll_extents.remove(&n);
        if parent != NIL && self.rows.is_live(parent) {
            self.scroll_extent_changed(parent);
            self.rows.mark(parent, dirty::STRUCT | dirty::MEASURE);
            self.paint_dirty.insert(self.rows.content_boundary(parent));
            self.layout_dirty.insert(item);
        }
        self.paint_dirty.remove(&n);
        self.moved_owners.remove(&n);
        self.sem_dirty.remove(&n);
        self.hit_dirty.insert(item);
        self.rows.free_node(n);
    }
}

impl World {
    pub fn new(text: TextSys, styles: Styles, enc: Encoder) -> Self {
        World {
            rt: Rt::new(),
            location: Location::default(),
            edit_modes: FxHashMap::default(),
            mounted_windows: FxHashMap::default(),
            rows: Rows::new(),
            styles,
            text,
            fields: FxHashMap::default(),
            store: Store::default(),
            items: FxHashMap::default(),
            items_gen: 0,
            lists: FxHashMap::default(),
            templates: Vec::new(),
            instances: Vec::new(),
            instance_free: Vec::new(),
            tpl_click: None,
            actions: Vec::new(),
            enc,
            owners: FxHashMap::default(),
            focus: None,
            pressed: None,
            paint_dirty: FxHashSet::default(),
            layout_dirty: FxHashSet::default(),
            hit_dirty: FxHashSet::default(),
            sem_dirty: FxHashSet::default(),
            moved_owners: FxHashSet::default(),
            gone: Vec::new(),
            layout_resized: FxHashSet::default(),
            scroll_extents: FxHashSet::default(),
            building: None,
            ime_dirty: false,
            primary: None,
            selections: FxHashMap::default(),
            binary_selections: FxHashMap::default(),
            pastes: FxHashMap::default(),
            next_selection: 1,
            shell: Vec::new(),
            popup_anchors: Vec::new(),
            now_ns: 0,
            step_started: 0,
            step_rows: 0,
            step_build_ns: 0,
            row_post_ns: crate::list::ROW_POST_NS,
            stats: WorldStats::default(),
            notices: Vec::new(),
            save_feedback: Default::default(),
            schema: crate::bus::FieldCatalogue::default(),
            placed: FxHashMap::default(),
            dyn_out: Vec::new(),
            placed_sig: None,
            early: FxHashMap::default(),
            inert: Default::default(),
            wants_build: Vec::new(),
            ops: Operations::default(),
            kept: FxHashMap::default(),
            scroll_sticks: FxHashMap::default(),
            area_status: FxHashMap::default(),
            area_sig: None,
            stage_focus: None,
            focus_moved: None,
            focus_by_keyboard: false,
            in_key: false,
            pending_reveal: None,
            modals: Vec::new(),
            tab_kept: Vec::new(),
            focus_sig: None,
            keyboard_held: false,
            held_sig: None,
            focus_ring: Visual {
                fill: 0,
                border_colour: crate::theme::colour(crate::theme::slot::FOCUS),
                border: 2.0,
                radius: crate::theme::length(crate::theme::slot::CONTROL_ROUNDNESS),
                shadow: None,
            },
            focus_ring_offset: 2.0,
            mono_face: 0,
            lang: crate::lang::Lang::new(),
            commands: FxHashMap::default(),
            shell_listeners: Vec::new(),
            next_handler: 1,
            paints: FxHashMap::default(),
            over_effect: FxHashSet::default(),
            strokes: FxHashMap::default(),
            item_blocks: std::collections::VecDeque::new(),
            images: crate::image::Images::default(),
            media: crate::media::Medias::default(),
            items_dirty: FxHashSet::default(),
            immediate: FxHashSet::default(),
            code_views: FxHashMap::default(),
            line_marks: FxHashMap::default(),
            remote_cursors: Default::default(),
            code_stats: Default::default(),
            jobs: Default::default(),
            input_seq: 0,
            tooltip_sig: None,
            local_offsets: None,
            local_sig: None,
            terms: FxHashMap::default(),
            term_rows: FxHashMap::default(),
            term_screens: FxHashMap::default(),
            scroll_tos: FxHashMap::default(),
            area_fields: FxHashMap::default(),
            area_touched: Vec::new(),
            area_owed: Vec::new(),
            scroll_offsets: FxHashMap::default(),
            scroll_adjusts: FxHashMap::default(),
            term_tables: FxHashMap::default(),
            term_changed: Vec::new(),
            term_stats: Default::default(),
            wake: None,
            turn_end: Vec::new(),
            timers: Vec::new(),
            timer_seq: 0,
            exts: FxHashMap::default(),
            files: Default::default(),
            drags: Default::default(),
            gate: Default::default(),
            previews: Default::default(),
            scroll_groups: Default::default(),
        }
    }

    pub fn add_item(&mut self, id: ItemId, title: &str, builder: Builder) {
        let mut it = Item::new(id, title);
        it.builder = Some(builder);
        it.presentational = self.is_inert(id);
        if let Some(e) = self.early.remove(&id) {
            if let Some((serial, size, ppl)) = e.config {
                it.size = size;
                it.size_serial = serial;
                it.px_per_logical = ppl;
                it.serial_dirty = true;
                self.items_dirty.insert(id);
            }
            if let Some(level) = e.demand {
                it.demand = level;
                it.summary_dirty = level >= Lod::Summary;
                self.items_dirty.insert(id);
                if level == Lod::Live {
                    self.wants_build.push(id);
                }
            }
        }
        self.items.insert(id, it);
        self.items_gen += 1;
    }

    pub fn set_builder(&mut self, id: ItemId, builder: Builder) {
        let Some(it) = self.items.get_mut(&id) else {
            return;
        };
        it.builder = Some(builder);
        if it.is_live() {
            self.release_item(id);
            self.build_item(id);
        }
    }

    pub fn add_bound_item(&mut self, id: ItemId, title: &str, builder: Builder, binder: Binder) {
        self.add_item(id, title, builder);
        binder(self, id);
    }

    pub fn build_item(&mut self, id: ItemId) {
        let Some(it) = self.items.get(&id) else {
            return;
        };
        if it.is_live() {
            return;
        }
        let Some(builder) = it.builder.clone() else {
            return;
        };
        let root_scope = self.rt.root();
        let scope = self.new_scope_in(root_scope);
        self.rt.mark_item(scope, id);
        if self.cell_source(id).is_some() {
            self.store.cell_scopes.insert(scope, id);
        }
        let saved = self.building.replace(id);
        let root = self.within(scope, |w| {
            let root = w.owner_node(
                NIL,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(crate::style::Sizing::Fill(1.0))
                    .h(crate::style::Sizing::Fill(1.0)),
                Visual::NONE,
            );
            builder(w, id, root);
            if w.items.get(&id).is_some_and(|it| it.record.is_some())
                && let Some(inset) = w.ext::<crate::effect_preview::RecordInset>()
            {
                let mut previous = 0.;
                w.effect(move |w| {
                    let north = (inset.0)(w, id);
                    if north != previous {
                        let mut style = w.styles.l_src(w.rows.lstyle[root as usize]);
                        style.padding[1] = (style.padding[1] - previous).max(0.) + north;
                        w.set_layout(root, style);
                        previous = north;
                    }
                });
            }
            root
        });
        self.building = saved;
        let it = self.items.get_mut(&id).expect("checked above");
        it.root = root;
        it.scope = Some(scope);
        it.serial_dirty = true;
        self.items_dirty.insert(id);
        self.layout_dirty.insert(id);
        self.hit_dirty.insert(id);
        self.stats.items_built += 1;
    }

    pub fn release_item(&mut self, id: ItemId) {
        let Some(it) = self.items.get_mut(&id) else {
            return;
        };
        let Some(scope) = it.scope.take() else {
            return;
        };
        it.root = NIL;
        self.dispose(scope);
        self.store.cell_scopes.remove(&scope);
        self.layout_dirty.remove(&id);
        self.hit_dirty.insert(id);
        self.stats.items_released += 1;
        self.pause_owned(id, true);
    }

    pub fn set_presentational(&mut self, item: ItemId, on: bool) {
        if let Some(it) = self.items.get_mut(&item)
            && it.presentational != on
        {
            it.presentational = on;
            self.items_gen += 1;
        }
    }

    pub fn set_inert(&mut self, item: ItemId) {
        self.inert.insert(item);
        self.set_presentational(item, true);
    }

    pub fn is_inert(&self, item: ItemId) -> bool {
        !self.inert.is_empty() && self.inert.contains(&item)
    }

    pub fn kept_scope(&mut self, item: ItemId) -> ScopeId {
        if let Some(&s) = self.kept.get(&item)
            && self.rt.scope_alive(s)
        {
            return s;
        }
        let root = self.rt.root();
        let s = self.new_scope_in(root);
        self.rt.mark_item(s, item);
        if self.cell_source(item).is_some() {
            self.store.cell_scopes.insert(s, item);
        }
        self.kept.insert(item, s);
        s
    }

    pub fn remove_item(&mut self, id: ItemId) {
        self.forget_item_theme(id);
        self.summary_picture_gone(id);
        self.release_item(id);
        if let Some(s) = self.kept.remove(&id) {
            self.dispose(s);
            self.store.cell_scopes.remove(&s);
        }
        if let Some(keys) = self
            .placed
            .get(&id)
            .map(|o| o.items.keys().copied().collect::<Vec<u64>>())
        {
            self.despawn(id, keys);
        }
        self.placed.remove(&id);
        let mut owned: Vec<crate::bus::SubId> = self
            .store
            .subs
            .iter()
            .filter(|(_, s)| s.owner == Some(id))
            .map(|(k, _)| *k)
            .collect();
        owned.sort_unstable();
        for sub in owned {
            self.unsubscribe(sub);
        }
        self.runs_owner_removed(id);
        if let Some(it) = self.items.get_mut(&id)
            && (!it.chunks.is_empty() || !it.props.is_empty())
        {
            let chunks = (0..it.chunks.len() as u32)
                .rev()
                .map(|slot| lince_wire::ChunkPatch::Remove { slot })
                .collect();
            let hit =
                (!it.chunks.is_empty()).then(|| std::sync::Arc::new(lince_wire::HitMap::empty()));
            self.gone.push(lince_wire::ItemUpdate {
                item: id,
                chunks,
                props: std::mem::take(&mut it.props),
                hit,
                ..Default::default()
            });
        }
        self.store.cell_sources.remove(&id);
        self.items.remove(&id);
        self.items_gen += 1;
        self.early.remove(&id);
        self.inert.remove(&id);
        self.immediate.remove(&id);
        self.items_dirty.remove(&id);
        self.wants_build.retain(|i| *i != id);
        self.picker_gone(id);
        self.gate_popup_closed(id);
    }

    pub fn remove(&mut self, items: &[ItemId]) {
        if items.is_empty() {
            return;
        }
        for &i in items {
            if let Some(o) = self.placed.remove(&i) {
                let mut cards: Vec<ItemId> = o.items.values().copied().collect();
                cards.sort_unstable();
                for c in cards {
                    self.remove_item(c);
                }
            }
            self.remove_item(i);
        }
        self.shell.push(ShellRequest::Remove {
            items: items.to_vec(),
        });
    }

    pub fn stage_command(&mut self, command: u32) {
        self.shell.push(ShellRequest::Command { command });
    }

    pub fn highlight(&mut self, target: Option<(ItemId, u32, [f32; 4])>) {
        self.shell.push(ShellRequest::Highlight { target });
    }

    pub fn trial_hud(&mut self, owner: ItemId, panel: Option<ItemId>) {
        self.shell.push(ShellRequest::TrialHud { owner, panel });
    }

    pub fn mount_window(&mut self, window: lince_wire::WindowId, turn: Option<i8>) {
        self.shell.push(ShellRequest::MountWindow { window, turn });
    }

    pub fn close_windows(&mut self, windows: Vec<lince_wire::WindowId>) {
        if !windows.is_empty() {
            self.shell.push(ShellRequest::CloseWindows { windows });
        }
    }

    pub fn hide_tooltip(&mut self) {
        self.shell.push(ShellRequest::HideTooltip);
    }

    pub fn on_turn_end(&mut self, f: TurnEndHook) {
        self.turn_end.push(f);
    }

    #[cfg_attr(feature = "measure", track_caller)]
    pub fn after(&mut self, delay_ns: u64, f: impl FnOnce(&mut World) + 'static) -> TimerId {
        self.schedule(delay_ns, None, f)
    }

    #[cfg_attr(feature = "measure", track_caller)]
    fn schedule(
        &mut self,
        delay_ns: u64,
        needs_readers: Option<crate::reactive::SignalId>,
        f: impl FnOnce(&mut World) + 'static,
    ) -> TimerId {
        self.timer_seq += 1;
        let id = self.timer_seq;
        self.timers.push(Timer {
            #[cfg(feature = "measure")]
            from: std::panic::Location::caller(),
            due: lince_wire::now_ns().saturating_add(delay_ns),
            id,
            needs_readers,
            f: Box::new(f),
        });
        id
    }

    pub fn cancel_timer(&mut self, id: TimerId) {
        self.timers.retain(|t| t.id != id);
    }

    pub fn next_timer(&self) -> Option<u64> {
        self.timers
            .iter()
            .filter(|t| t.active(&self.rt))
            .map(|t| t.due)
            .min()
    }

    pub fn run_timers(&mut self, now: u64) -> bool {
        let ready = |t: &Timer| t.due <= now && t.active(&self.rt);
        if !self.timers.iter().any(ready) {
            return false;
        }
        let mut due = Vec::new();
        let mut k = 0;
        while k < self.timers.len() {
            if ready(&self.timers[k]) {
                due.push(self.timers.swap_remove(k));
            } else {
                k += 1;
            }
        }
        due.sort_unstable_by_key(|t| (t.due, t.id));
        for t in due {
            #[cfg(feature = "measure")]
            if let Ok(mut counts) = TIMER_COUNTS.try_lock() {
                *counts
                    .entry((t.from.file(), t.from.line(), t.from.column()))
                    .or_default() += 1;
            }
            (t.f)(self);
        }
        true
    }

    pub fn set_root_style(&mut self, id: ItemId, l: LayoutStyle, v: Visual) {
        let Some(root) = self.items.get(&id).map(|i| i.root) else {
            return;
        };
        if root == NIL {
            return;
        }
        let scope = self.styles.scope_of(id);
        let (lid, vid) = (
            self.styles.intern_layout_in(scope, l),
            self.styles.intern_visual_in(scope, v),
        );
        self.rows.lstyle[root as usize] = lid;
        self.rows.vstyle[root as usize] = vid;
        self.rows.mark(root, dirty::MEASURE);
        self.layout_dirty.insert(id);
        self.paint_dirty.insert(root);
    }

    fn item_of(&self, parent: NodeIdx) -> ItemId {
        if parent != NIL {
            self.rows.item[parent as usize]
        } else {
            self.building.unwrap_or(0)
        }
    }

    fn attach(&mut self, parent: NodeIdx, n: NodeIdx) {
        let item = self.rows.item[n as usize];
        if parent != NIL {
            self.rows.append(parent, n);
            self.rows.mark(parent, dirty::STRUCT | dirty::MEASURE);
        }
        self.own_node(n);
        self.layout_dirty.insert(item);
        self.hit_dirty.insert(item);
        self.sem_dirty.insert(n);
        self.paint_dirty.insert(self.rows.boundary[n as usize]);
        if self.owners.contains_key(&n) {
            self.paint_dirty.insert(n);
            self.moved_owners.insert(n);
        }
        self.stats.nodes_built += 1;
    }

    pub fn node(&mut self, parent: NodeIdx, kind: NodeKind, l: LayoutStyle, v: Visual) -> NodeIdx {
        let item = self.item_of(parent);
        let scope = self.styles.scope_of(item);
        let (lid, vid) = (
            self.styles.intern_layout_in(scope, l),
            self.styles.intern_visual_in(scope, v),
        );
        let n = self.rows.alloc(kind, item, lid, vid);
        if matches!(kind, NodeKind::Scroll | NodeKind::List) {
            self.make_owner(n);
        }
        self.attach(parent, n);
        n
    }

    pub fn owner_node(
        &mut self,
        parent: NodeIdx,
        kind: NodeKind,
        l: LayoutStyle,
        v: Visual,
    ) -> NodeIdx {
        let item = self.item_of(parent);
        let scope = self.styles.scope_of(item);
        let (lid, vid) = (
            self.styles.intern_layout_in(scope, l),
            self.styles.intern_visual_in(scope, v),
        );
        let n = self.rows.alloc(kind, item, lid, vid);
        self.make_owner(n);
        self.attach(parent, n);
        n
    }

    pub fn spin(&mut self, n: NodeIdx, spin: Option<Spin>) {
        if let Some(o) = self.owners.get_mut(&n)
            && o.spin != spin
        {
            o.spin = spin;
            self.moved_owners.insert(n);
        }
    }

    pub fn ease(&mut self, n: NodeIdx, ease: Option<Ease>) {
        if let Some(o) = self.owners.get_mut(&n)
            && o.ease != ease
        {
            o.ease = ease;
            self.moved_owners.insert(n);
        }
    }

    pub fn inner_slot(&self, n: NodeIdx) -> u32 {
        self.owners.get(&n).map_or(0, |o| o.slot)
    }

    pub(crate) fn owner_node_before(
        &mut self,
        parent: NodeIdx,
        before: NodeIdx,
        kind: NodeKind,
        s: crate::reactive::ScopeId,
    ) -> NodeIdx {
        let item = self.rows.item[parent as usize];
        let (lid, vid) = (
            self.styles.intern_layout(LayoutStyle::default()),
            self.styles.intern_visual(Visual::NONE),
        );
        let n = self.rows.alloc(kind, item, lid, vid);
        self.make_owner(n);
        self.rows.insert_before(parent, n, before);
        self.rows.mark(parent, dirty::STRUCT);
        self.own_node_in(s, n);
        self.paint_dirty.insert(n);
        self.moved_owners.insert(n);
        self.stats.nodes_built += 1;
        n
    }

    fn make_owner(&mut self, n: NodeIdx) {
        let slot = self.enc.alloc_inner();
        self.rows.inner[n as usize] = slot;
        self.owners.insert(
            n,
            Owner {
                slot,
                parent_slot: NONE,
                ..Default::default()
            },
        );
    }

    pub fn label(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        style: TextStyle,
        text: &str,
    ) -> NodeIdx {
        let (style, text): (TextStyle, Arc<str>) = self
            .lang
            .native(style, text)
            .unwrap_or_else(|| (style, text.into()));
        let ts = self
            .styles
            .intern_text_in(self.styles.scope_of(self.item_of(parent)), style);
        let n = self.node(parent, NodeKind::Text, l, Visual::NONE);
        self.rows.text.insert(
            n,
            TextData {
                text: text.clone(),
                style: ts,
                source: TextSource::Static(text),
                layout: None,
                version: 0,
                spans: None,
                faces: None,
                mono: None,
            },
        );
        n
    }

    pub fn bound_label(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        style: TextStyle,
        f: impl FnMut(&mut World) -> Arc<str> + 'static,
    ) -> NodeIdx {
        let ts = self
            .styles
            .intern_text_in(self.styles.scope_of(self.item_of(parent)), style);
        let n = self.node(parent, NodeKind::Text, l, Visual::NONE);
        self.rows.text.insert(
            n,
            TextData {
                text: Arc::from(""),
                style: ts,
                source: TextSource::Bound,
                layout: None,
                version: 0,
                spans: None,
                faces: None,
                mono: None,
            },
        );
        let mut f = f;
        self.effect(move |w| {
            let t = f(w);
            w.set_text(n, t);
        });
        n
    }

    pub fn bound_rich_label(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        style: TextStyle,
        f: impl FnMut(&mut World) -> (Arc<str>, Option<crate::text::Spans>) + 'static,
    ) -> NodeIdx {
        let ts = self
            .styles
            .intern_text_in(self.styles.scope_of(self.item_of(parent)), style);
        let n = self.node(parent, NodeKind::Text, l, Visual::NONE);
        self.rows.text.insert(
            n,
            TextData {
                text: Arc::from(""),
                style: ts,
                source: TextSource::Bound,
                layout: None,
                version: 0,
                spans: None,
                faces: None,
                mono: None,
            },
        );
        let mut f = f;
        self.effect(move |w| {
            let (t, s) = f(w);
            w.set_rich_text(n, t, s);
        });
        n
    }

    pub fn label_byte_at(&mut self, n: NodeIdx, point: [f32; 2]) -> Option<usize> {
        let td = self.rows.text.get(&n)?;
        if td.mono.is_some() {
            return None;
        }
        let wrap = td.layout.as_ref()?.wrap;
        let (text, style, faces) = (td.text.clone(), *self.styles.t(td.style), td.faces.clone());
        let l = self.layout_of(n);
        self.text.byte_at(
            &text,
            &style,
            wrap,
            faces.as_deref().unwrap_or(&[]),
            [point[0] - l.padding[0], point[1] - l.padding[1]],
        )
    }

    pub fn set_text_faces(&mut self, n: NodeIdx, faces: Option<crate::text::Faces>) {
        let Some(td) = self.rows.text.get_mut(&n) else {
            return;
        };
        if td.faces == faces {
            return;
        }
        td.faces = faces;
        td.layout = None;
        td.version = td.version.wrapping_add(1);
        let item = self.rows.item[n as usize];
        self.rows.mark(n, dirty::MEASURE);
        self.layout_dirty.insert(item);
        self.paint_dirty.insert(self.rows.boundary[n as usize]);
    }

    pub fn set_rich_text(&mut self, n: NodeIdx, text: Arc<str>, spans: Option<crate::text::Spans>) {
        let Some(td) = self.rows.text.get_mut(&n) else {
            return;
        };
        if td.text == text && td.spans == spans {
            return;
        }
        let same_text = td.text == text;
        td.spans = spans;
        if same_text {
            td.layout = None;
            td.version = td.version.wrapping_add(1);
            let item = self.rows.item[n as usize];
            self.rows.mark(n, dirty::MEASURE);
            self.layout_dirty.insert(item);
            self.paint_dirty.insert(self.rows.boundary[n as usize]);
            return;
        }
        self.set_text(n, text);
    }

    #[track_caller]
    pub fn field(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        v: Visual,
        style: TextStyle,
        binding: FieldBinding,
        multiline: bool,
    ) -> NodeIdx {
        let n = self.owner_node(parent, NodeKind::Editable, l, v);
        self.rows
            .declarations
            .insert(n, std::panic::Location::caller());
        self.init_field(n, style, binding, multiline);
        n
    }

    pub(crate) fn pressed_button(&self, n: NodeIdx) -> bool {
        self.pressed.is_some_and(|(_, node)| node == n)
            && self.rows.handlers.get(&n).is_some_and(|h| h.click.is_some())
            && self.rows.semantics.get(&n).is_some_and(|s| s.role == crate::rows::Role::Button)
    }

    pub(crate) fn repaint_press(&mut self) {
        if let Some((_, n)) = self.pressed && self.pressed_button(n) {
            self.paint_dirty.insert(self.rows.boundary[n as usize]);
        }
    }

    pub fn cancel_press(&mut self) {
        self.repaint_press();
        if let Some((_, node)) = self.pressed.take() {
            self.native_event(node, crate::NativeEvent::Cancelled);
        }
    }

    #[track_caller]
    pub fn on_click(&mut self, n: NodeIdx, action: Action) {
        if self.pressed.is_some_and(|p| p.1 == n) {
            self.cancel_press();
        }
        let h = self.rows.handlers.entry(n).or_default();
        self.rows
            .declarations
            .entry(n)
            .or_insert(std::panic::Location::caller());
        h.click = Some(action);
        if h.cursor == CursorShape::Default {
            h.cursor = CursorShape::Pointer;
        }
        self.rows.ver[n as usize] = self.rows.ver[n as usize].wrapping_add(1);
        self.hit_dirty.insert(self.rows.item[n as usize]);
    }

    #[track_caller]
    pub fn semantics(&mut self, n: NodeIdx, s: Semantics) {
        self.rows
            .declarations
            .entry(n)
            .or_insert(std::panic::Location::caller());
        self.rows.semantics.insert(n, s);
        self.sem_dirty.insert(n);
    }

    pub fn set_edges(&mut self, owner: ItemId, pairs: &[(ItemId, ItemId)], colour: u32) {
        let colour = self.theme_of(owner).colour(colour);
        let edges = pairs
            .iter()
            .map(|&(a, b)| lince_wire::EdgeSpec {
                a,
                b,
                style: lince_wire::StyleId(0),
                colour,
                flags: lince_wire::prim_flags::ARROW_B,
            })
            .collect();
        self.shell.push(ShellRequest::SetEdges { owner, edges });
    }

    pub fn set_edges_coloured(&mut self, owner: ItemId, edges: &[(ItemId, ItemId, u32)]) {
        let edges = edges
            .iter()
            .map(|&(a, b, colour)| lince_wire::EdgeSpec {
                a,
                b,
                style: lince_wire::StyleId(0),
                colour: self.theme_of(owner).colour(colour),
                flags: lince_wire::prim_flags::ARROW_B,
            })
            .collect();
        self.shell.push(ShellRequest::SetEdges { owner, edges });
    }

    pub fn set_overlay(
        &mut self,
        owner: ItemId,
        workspace: Option<u8>,
        mut shapes: Vec<lince_wire::OverlayShape>,
    ) {
        for shape in shapes.iter_mut() {
            let colour = shape.colour_mut();
            *colour = self.theme_of(owner).colour(*colour);
        }
        self.shell.push(ShellRequest::SetOverlay {
            owner,
            workspace,
            shapes,
        });
    }

    pub fn overlay_drawn(&self) -> bool {
        lince_wire::unvalidated::allows(lince_wire::unvalidated::path::OVERLAY)
    }

    pub fn register_action(&mut self, f: ActionFn) -> u32 {
        self.actions.push(f);
        (self.actions.len() - 1) as u32
    }

    pub fn set_text(&mut self, n: NodeIdx, text: Arc<str>) {
        let Some(td) = self.rows.text.get_mut(&n) else {
            return;
        };
        if td.text == text {
            return;
        }
        if let Some(h) = self.rows.handlers.get_mut(&n)
            && let Some(range) = &h.selected
            && td.text.get(..range.end) != text.get(..range.end)
        {
            h.selected = None;
        }
        td.text = text;
        td.layout = None;
        td.version = td.version.wrapping_add(1);
        self.rows.mark(n, dirty::MEASURE);
        let item = self.rows.item[n as usize];
        self.layout_dirty.insert(item);
        self.paint_dirty.insert(self.rows.boundary[n as usize]);
        self.sem_dirty.insert(n);
    }

    pub fn set_visual(&mut self, n: NodeIdx, v: Visual) {
        let vid = self
            .styles
            .intern_visual_in(self.styles.scope_of(self.rows.item[n as usize]), v);
        let old = self.rows.vstyle[n as usize];
        if old == vid {
            return;
        }
        self.rows.vstyle[n as usize] = vid;
        self.paint_dirty.insert(self.rows.boundary[n as usize]);
        if self.styles.v(old).border != self.styles.v(vid).border {
            self.rows
                .mark(n, dirty::MEASURE | dirty::PLACE | dirty::HIT);
            self.layout_dirty.insert(self.rows.item[n as usize]);
        }
    }

    #[inline]
    pub fn layout_of(&self, n: NodeIdx) -> crate::style::LayoutStyle {
        let mut l = *self.styles.l(self.rows.lstyle[n as usize]);
        let b = self.styles.v(self.rows.vstyle[n as usize]).border;
        if b > 0.0 {
            for p in &mut l.padding {
                *p += b;
            }
        }
        l
    }

    pub fn set_layout(&mut self, n: NodeIdx, l: LayoutStyle) {
        let lid = self
            .styles
            .intern_layout_in(self.styles.scope_of(self.rows.item[n as usize]), l);
        if self.rows.lstyle[n as usize] == lid {
            return;
        }
        self.rows.lstyle[n as usize] = lid;
        self.rows
            .mark(n, dirty::MEASURE | dirty::PLACE | dirty::HIT);
        self.layout_dirty.insert(self.rows.item[n as usize]);
        self.paint_dirty.insert(self.rows.boundary[n as usize]);
    }

    pub fn operation_allowed(&self, op: &str) -> bool {
        !self.ops.forbidden.contains(op)
    }

    pub fn report_operation(&mut self, item: ItemId, op: &str) {
        self.ops.done.push((item, op.into()));
    }

    pub fn field_text(&self, n: NodeIdx) -> Option<&str> {
        self.fields.get(&n).map(|f| f.field.text())
    }

    pub fn field_value(&mut self, n: NodeIdx) -> Option<(Arc<str>, usize)> {
        let fs = self.fields.get(&n)?;
        let (sig, text, caret) = (
            fs.changed,
            Arc::from(fs.field.text()),
            fs.field.selection_bytes().0,
        );
        self.track_signal(sig);
        Some((text, caret))
    }

    pub fn set_field_text(&mut self, n: NodeIdx, text: &str) {
        let World {
            fields, text: sys, ..
        } = self;
        let Some(fs) = fields.get_mut(&n) else {
            return;
        };
        match fs.before_history.take() {
            Some((before, undone)) if before == text => {
                let _ = if undone {
                    fs.history.redo()
                } else {
                    fs.history.undo()
                };
            }
            _ => fs.history.clear(),
        }
        fs.field.replace_text(sys, text);
        self.field_changed(n);
    }

    pub(crate) fn field_edited(&mut self, n: NodeIdx, sp: &crate::text::field::Splice) {
        let Some(fs) = self.fields.get_mut(&n) else {
            return;
        };
        match fs.binding {
            FieldBinding::Cell { record, field } => {
                self.edit_text(record, field, sp.at, sp.delete, &sp.insert);
            }
            FieldBinding::Local => {
                fs.history
                    .record(sp.at, &sp.removed, &sp.insert, lince_wire::now_ns());
                fs.before_history = None;
            }
        }
    }

    pub(crate) fn field_history(&mut self, n: NodeIdx, undo: bool) {
        let Some(fs) = self.fields.get_mut(&n) else {
            return;
        };
        if fs.history_held {
            return;
        }
        let binding = fs.binding;
        let step = match binding {
            FieldBinding::Cell { record, field } => self
                .store
                .sessions
                .get_mut(&(record, field))
                .and_then(|s| if undo { s.undo_edit() } else { s.redo_edit() }),
            FieldBinding::Local => {
                let before = fs.field.text().to_string();
                let step = if undo {
                    fs.history.undo()
                } else {
                    fs.history.redo()
                };
                if step.is_some() {
                    fs.before_history = Some((before, undo));
                }
                step
            }
        };
        let Some((at, delete, insert)) = step else {
            return;
        };
        let e = {
            let World { fields, text, .. } = &mut *self;
            fields
                .get_mut(&n)
                .map(|fs| fs.field.apply_splice(text, at, delete, &insert))
        };
        if let (Some(crate::text::field::Edit::Text(sp)), FieldBinding::Cell { record, field }) =
            (e, binding)
        {
            self.edit_text_from_history(record, field, sp.at, sp.delete, &sp.insert);
        }
        self.field_changed(n);
    }

    pub fn hold_field_history(&mut self, n: NodeIdx, held: bool) {
        if let Some(fs) = self.fields.get_mut(&n) {
            fs.history_held = held;
        }
    }

    pub fn rebind(&mut self, n: NodeIdx) {
        if !self.rows.is_live(n) {
            return;
        }
        self.rows.rebind(n);
        self.hit_dirty.insert(self.rows.item[n as usize]);
    }

    pub fn set_text_style(&mut self, n: NodeIdx, style: TextStyleId) {
        if let Some(td) = self.rows.text.get_mut(&n)
            && td.style != style
        {
            td.style = style;
            td.layout = None;
            self.rows.mark(n, dirty::MEASURE);
            self.layout_dirty.insert(self.rows.item[n as usize]);
            self.paint_dirty.insert(self.rows.boundary[n as usize]);
        }
    }

    pub fn field_changed(&mut self, n: NodeIdx) {
        if !self.rows.is_live(n) {
            return;
        }
        if let Some(s) = self.fields.get(&n).map(|f| f.changed) {
            self.notify(s);
        }
        if self.fields.get(&n).is_some_and(|f| f.rows.is_some()) {
            crate::field_rows::sync(self, n);
        } else {
            if let Some(fs) = self.fields.get_mut(&n) {
                let _ = fs.field.area_mut().take_changes();
            }
            self.rows.mark(n, dirty::MEASURE);
            self.layout_dirty.insert(self.rows.item[n as usize]);
            self.paint_dirty.insert(n);
        }
        self.sem_dirty.insert(n);
        if self.focus.is_some_and(|f| f.1 == n) {
            self.ime_dirty = true;
        }
    }

    pub(crate) fn moved(&mut self, c: NodeIdx) {
        if self.owners.contains_key(&c) {
            self.moved_owners.insert(c);
        } else if self.rows.first[c as usize] != NIL {
            let mut stack: smallvec::SmallVec<[NodeIdx; 16]> = self.rows.children(c).collect();
            while let Some(n) = stack.pop() {
                if self.owners.contains_key(&n) {
                    self.moved_owners.insert(n);
                } else {
                    stack.extend(self.rows.children(n));
                }
            }
        }
        self.scroll_extent_changed(self.rows.parent[c as usize]);
        let b = self.rows.boundary[c as usize];
        if b != c {
            self.paint_dirty.insert(b);
        }
        if self.may_hit(c) {
            self.hit_dirty.insert(self.rows.item[c as usize]);
        }
    }

    pub(crate) fn resized(&mut self, n: NodeIdx) {
        self.paint_dirty.insert(self.rows.boundary[n as usize]);
        self.scroll_extent_changed(n);
        self.scroll_extent_changed(self.rows.parent[n as usize]);
        if !self.images.nodes.is_empty() && self.images.nodes.contains_key(&n) {
            self.images.ask = true;
        }
        if self.owners.contains_key(&n) {
            self.paint_dirty.insert(n);
            self.moved_owners.insert(n);
        }
        if self.may_hit(n) {
            self.hit_dirty.insert(self.rows.item[n as usize]);
        }
    }

    #[inline]
    fn scroll_extent_changed(&mut self, n: NodeIdx) {
        if n != NIL && self.rows.kind[n as usize] == NodeKind::Scroll {
            self.scroll_extents.insert(n);
        }
    }

    fn may_hit(&self, n: NodeIdx) -> bool {
        let i = n as usize;
        (self.rows.first[i] != NIL
            && (self.term_screens.is_empty() || !self.term_screens.contains_key(&n)))
            || self.rows.handlers.contains_key(&n)
            || matches!(
                self.rows.kind[i],
                NodeKind::Scroll | NodeKind::List | NodeKind::Editable
            )
            || self
                .items
                .get(&self.rows.item[i])
                .is_some_and(|it| it.root == n)
    }

    pub fn pos_in(&self, mut n: NodeIdx, owner: NodeIdx) -> [f32; 2] {
        let mut p = [0.0f32, 0.0];
        while n != owner && n != NIL {
            let b = self.rows.lbox[n as usize];
            p[0] += b.x;
            p[1] += b.y;
            n = self.rows.parent[n as usize];
        }
        p
    }

    pub fn node_local(&self, n: NodeIdx, local: [f32; 2]) -> [f32; 2] {
        let root = self
            .items
            .get(&self.rows.item[n as usize])
            .map_or(NIL, |i| i.root);
        if n == root {
            return local;
        }
        let p = self.pos_in(n, self.space_of(n));
        [local[0] - p[0], local[1] - p[1]]
    }

    pub fn space_of(&self, n: NodeIdx) -> NodeIdx {
        let p = self.rows.parent[n as usize];
        if p == NIL {
            n
        } else {
            self.rows.content_boundary(p)
        }
    }

    pub fn reveal_after_layout(&mut self, n: NodeIdx) {
        if self.rows.is_live(n) {
            self.pending_reveal = Some(n);
        }
    }

    pub fn focus_field(&mut self, n: NodeIdx) {
        self.set_focus(Some(n));
        if self.focus.is_some_and(|(_, field)| field == n) {
            if self.fields.get(&n).is_some_and(|fs| !fs.field.multiline) {
                self.reveal_after_layout(n);
            }
            self.reveal_caret(n);
        }
    }

    pub fn set_focus(&mut self, to: Option<NodeIdx>) {
        if to.is_some_and(|n| !self.gate_allows(n) || self.input_clipped(n)) {
            return;
        }
        if to.is_some_and(|n| self.rows.is_live(n) && self.is_inert(self.rows.item[n as usize])) {
            return;
        }
        let new = to
            .filter(|n| self.rows.is_live(*n))
            .map(|n| (self.rows.item[n as usize], n));
        if let Some((item, _)) = new
            && self.stage_focus != Some(item)
        {
            self.stage_focus = Some(item);
            self.focus_moved = Some(Some(item));
        }
        let by_keyboard = self.in_key;
        if new == self.focus {
            if self.focus_by_keyboard != by_keyboard && new.is_some() {
                self.repaint_focus_ring(new.map(|f| f.1));
                self.focus_by_keyboard = by_keyboard;
                self.repaint_focus_ring(new.map(|f| f.1));
            }
            return;
        }
        let old = self.focus.map(|f| f.1);
        if self.pending_reveal == old {
            self.pending_reveal = None;
        }
        if by_keyboard
            && let Some((_, n)) = new
            && self.fields.get(&n).is_none_or(|fs| !fs.field.multiline)
        {
            self.reveal_after_layout(n);
        }
        if let Some(node) = old && self.pressed.is_some_and(|p| p.1 == node) {
            self.cancel_press();
        }
        self.repaint_focus_ring(old);
        self.focus_by_keyboard = by_keyboard;
        self.repaint_focus_ring(new.map(|f| f.1));
        if let Some(s) = self.focus_sig {
            self.notify(s);
        }
        if let Some((_, old)) = self.focus
            && let Some(fs) = self.fields.get_mut(&old)
        {
            fs.field.focused = false;
            if fs.field.is_composing() {
                let World { fields, text, .. } = self;
                if let Some(fs) = fields.get_mut(&old) {
                    fs.field.ime(
                        text,
                        &lince_wire::ImeEvent::Preedit {
                            text: "".into(),
                            cursor: None,
                        },
                    );
                }
            }
            self.field_changed(old);
        }
        self.focus = new;
        if let Some((_, n)) = new {
            let World { fields, text, .. } = &mut *self;
            if let Some(fs) = fields.get_mut(&n) {
                fs.field.focused = true;
                fs.field.caret_to_end(text);
                if by_keyboard {
                    self.reveal_caret(n);
                }
                self.field_changed(n);
            }
        }
        self.ime_dirty = true;
        if let Some(n) = to {
            self.sem_dirty.insert(n);
        }
    }

    pub fn keyboard_held(&mut self) -> bool {
        let s = match self.held_sig {
            Some(s) => s,
            None => {
                let root = self.rt.root();
                let s = self.within(root, |w| w.signal(())).id;
                self.held_sig = Some(s);
                s
            }
        };
        self.track_signal(s);
        self.keyboard_held
    }

    pub fn set_keyboard_held(&mut self, on: bool) {
        if self.keyboard_held != on {
            self.keyboard_held = on;
            if let Some(s) = self.held_sig {
                self.notify(s);
            }
        }
    }

    pub fn focus_tracked(&mut self) -> Option<NodeIdx> {
        let s = match self.focus_sig {
            Some(s) => s,
            None => {
                let root = self.rt.root();
                let s = self.within(root, |w| w.signal(())).id;
                self.focus_sig = Some(s);
                s
            }
        };
        self.track_signal(s);
        self.focus.map(|f| f.1)
    }

    pub(crate) fn ring_extent(&self, n: NodeIdx) -> f32 {
        self.focus_ring.border
            + self
                .rows
                .handlers
                .get(&n)
                .and_then(|h| h.ring_offset)
                .unwrap_or(self.focus_ring_offset)
    }

    pub(crate) fn shows_ring_when_focused(&self, n: NodeIdx) -> bool {
        self.focus_by_keyboard || self.rows.handlers.get(&n).is_some_and(|h| h.focus_ring)
    }

    fn repaint_focus_ring(&mut self, n: Option<NodeIdx>) {
        if let Some(n) = n
            && self.rows.is_live(n)
            && self.shows_ring_when_focused(n)
        {
            self.paint_dirty.insert(self.rows.boundary[n as usize]);
        }
    }

    pub fn on_command(&mut self, command: u32, f: CommandFn) {
        let id = self.next_handler;
        self.next_handler += 1;
        self.commands.entry(command).or_default().push((id, f));
        self.on_cleanup(move |w| {
            if let Some(v) = w.commands.get_mut(&command) {
                v.retain(|(i, _)| *i != id);
            }
        });
    }

    pub fn request_frame(&mut self, item: ItemId) {
        self.shell.push(ShellRequest::FrameRequest { item });
    }

    pub fn watch_presentation(&mut self, item: ItemId, stamp: u64) {
        self.shell.push(ShellRequest::WatchPresentation { item, stamp });
    }

    pub fn on_shell(&mut self, f: ShellFn) {
        let id = self.next_handler;
        self.next_handler += 1;
        self.shell_listeners.push((id, f));
        self.on_cleanup(move |w| w.shell_listeners.retain(|(i, _)| *i != id));
    }

    pub(crate) fn command(
        &mut self,
        command: u32,
        item: Option<ItemId>,
        seq: lince_wire::InputSeq,
    ) {
        let hs: Vec<CommandFn> = self
            .commands
            .get(&command)
            .map(|v| v.iter().map(|(_, f)| f.clone()).collect())
            .unwrap_or_default();
        for f in hs {
            f(self, item, seq);
        }
    }

    pub fn shell_event(&mut self, ev: &ShellEvent) {
        match *ev {
            ShellEvent::WorkspaceActive { output, workspace } => {
                self.location = Location { output, workspace };
            }
            ShellEvent::Mode { workspace, edit } => {
                let mode = self.edit_signal(workspace);
                self.set(mode, edit);
            }
            _ => {}
        }
        let ls: Vec<ShellFn> = self
            .shell_listeners
            .iter()
            .map(|(_, f)| f.clone())
            .collect();
        for f in ls {
            f(self, ev);
        }
    }

    pub fn cover(
        &mut self,
        item: ItemId,
        output: u8,
        rect: lince_wire::screen::CoverRect,
        layer: u8,
    ) {
        self.immediate.insert(item);
        self.shell.push(ShellRequest::Cover {
            item,
            output,
            rect,
            layer,
        });
    }

    pub fn set_visible(&mut self, item: ItemId, visible: lince_wire::screen::Visible) {
        self.shell.push(ShellRequest::Visible { item, visible });
    }

    pub fn reveal(&mut self, item: ItemId, trigger: ItemId, hide_ms: u32) {
        self.shell.push(ShellRequest::Reveal {
            item,
            trigger,
            hide_ms,
        });
    }

    pub fn popup(
        &mut self,
        popup: ItemId,
        anchor: NodeIdx,
        size: [f32; 2],
        side: lince_wire::screen::PopupSide,
        layer: u8,
    ) -> bool {
        self.popup_at(popup, anchor, None, size, side, layer)
    }

    pub fn popup_at(
        &mut self,
        popup: ItemId,
        anchor: NodeIdx,
        point: Option<[f32; 2]>,
        size: [f32; 2],
        side: lince_wire::screen::PopupSide,
        layer: u8,
    ) -> bool {
        let Some((item, slot, mut rect)) = self.region_of(anchor) else {
            return false;
        };
        self.immediate.insert(popup);
        if let Some([x, y]) = point {
            rect = [rect[0] + x, rect[1] + y, 1., 1.];
        } else {
            self.popup_anchors.push((self.shell.len(), anchor));
        }
        self.shell.push(ShellRequest::Popup {
            popup,
            anchor: item,
            slot,
            rect,
            size,
            side,
            layer,
        });
        self.gate_popup_opened(popup, anchor);
        true
    }

    pub(crate) fn resolve_popup_anchors(&mut self) {
        while let Some((index, node)) = self.popup_anchors.pop() {
            let region = self.region_of(node);
            if let Some(ShellRequest::Popup {
                anchor, slot, rect, ..
            }) = self.shell.get_mut(index)
                && let Some((item, space, bounds)) = region
                && *anchor == item
            {
                *slot = space;
                *rect = bounds;
            }
        }
    }

    pub fn set_immediate(&mut self, item: ItemId, on: bool) {
        if on {
            self.immediate.insert(item);
        } else {
            self.immediate.remove(&item);
        }
    }

    pub fn close_popup(&mut self, popup: ItemId) {
        self.shell.push(ShellRequest::ClosePopup { popup });
        self.gate_popup_closed(popup);
    }

    pub fn edit_signal(&mut self, workspace: u8) -> crate::reactive::Signal<bool> {
        if let Some(&mode) = self.edit_modes.get(&workspace) {
            return mode;
        }
        let mode = self.within(self.rt.root(), |w| w.signal(false));
        self.edit_modes.insert(workspace, mode);
        mode
    }

    pub fn is_editing(&self, workspace: u8) -> bool {
        self.edit_modes
            .get(&workspace)
            .is_some_and(|&mode| self.peek(mode) == Some(true))
    }

    pub fn set_edit_mode(&mut self, on: bool) {
        self.set_workspace_edit_mode(self.location.workspace, on);
    }

    pub fn set_workspace_edit_mode(&mut self, workspace: u8, on: bool) {
        self.shell.push(ShellRequest::SetEditMode { workspace, on });
    }

    pub fn workspace_surface(&mut self,workspace:u8,surface:Option<Arc<lince_wire::scale::WorkspaceSurface>>) {
        self.shell.push(ShellRequest::WorkspaceSurface{workspace,surface});
    }

    pub fn control_size(&mut self, item: ItemId, size: [f32; 2]) {
        self.shell.push(ShellRequest::ControlSize { item, size });
    }

    pub fn workspace_control(
        &mut self,
        item: ItemId,
        control: lince_wire::screen::WorkspaceControl,
    ) {
        self.shell
            .push(ShellRequest::WorkspaceControl { item, control });
    }

    pub fn edit_workspace_controls(&mut self, workspace: Option<u8>) {
        self.shell
            .push(ShellRequest::EditWorkspaceControls(workspace));
    }

    pub fn dismiss(&mut self, item: ItemId) {
        self.shell.push(ShellRequest::Dismiss { item });
    }

    pub fn modal(&mut self, item: ItemId, on: bool) {
        self.modals.retain(|&m| m != item);
        if on {
            self.modals.push(item);
        }
        self.shell.push(ShellRequest::Modal { item, on });
    }

    pub fn keep_tab(&mut self, item: ItemId, on: bool) {
        self.tab_kept.retain(|&i| i != item);
        if on {
            self.tab_kept.push(item);
        }
    }

    pub fn capture_keys(&mut self, item: ItemId, on: bool) {
        self.shell.push(ShellRequest::CaptureKeys { item, on });
    }

    pub fn alloc_item(&mut self) -> Option<ItemId> {
        while let Some((first, count, next)) = self.item_blocks.front_mut() {
            if *next < *count {
                let id = *first + *next;
                *next += 1;
                return Some(id);
            }
            self.item_blocks.pop_front();
        }
        None
    }

    pub(crate) fn grant_items(&mut self, first: ItemId, count: u32) {
        self.item_blocks.push_back((first, count, 0));
    }

    pub fn declare(&mut self, item: ItemId, title: &str, builder: Builder, at: DeclareAt) {
        let DeclareAt {
            workspace,
            pose,
            size,
            layer,
        } = at;
        self.declared(item, title, builder, size);
        self.shell.push(ShellRequest::Declare {
            item,
            workspace,
            pose,
            size,
            layer,
        });
    }

    pub fn declare_beside(
        &mut self,
        item: ItemId,
        title: &str,
        builder: Builder,
        beside: ItemId,
        at: DeclareAt,
    ) {
        let DeclareAt {
            workspace,
            pose,
            size,
            layer,
        } = at;
        self.declared(item, title, builder, size);
        self.shell.push(ShellRequest::DeclareBeside {
            item,
            beside,
            workspace,
            pose,
            size,
            layer,
        });
    }

    fn declared(&mut self, item: ItemId, title: &str, builder: Builder, size: [f32; 2]) {
        self.immediate.insert(item);
        if !self.items.contains_key(&item) {
            self.add_item(item, title, builder);
        }
        if let Some(it) = self.items.get_mut(&item) {
            if it.size != size {
                it.size = size;
                if it.root != NIL {
                    self.rows.mark(it.root, dirty::MEASURE);
                }
                self.layout_dirty.insert(item);
            }
            it.size_serial = 1;
            it.serial_dirty = true;
        }
        self.items_dirty.insert(item);
    }

    pub fn pin(&mut self, item: ItemId, pin: Option<lince_wire::screen::ScreenPin>) {
        if pin.is_some() {
            self.immediate.insert(item);
        }
        self.shell.push(ShellRequest::Pin { item, pin });
    }

    pub fn pin_to_window(
        &mut self,
        item: ItemId,
        window: lince_wire::WindowId,
        anchor: [f32; 2],
        offset: [f32; 2],
    ) {
        self.immediate.insert(item);
        self.shell.push(ShellRequest::PinToWindow {
            item,
            window,
            anchor,
            offset,
        });
    }

    pub fn tab_strip(&mut self, item: ItemId, group: u32, height: f32) {
        self.immediate.insert(item);
        self.shell.push(ShellRequest::TabStrip {
            item,
            group,
            height,
        });
    }

    pub fn activate(&mut self, target: lince_wire::Placed) {
        self.shell.push(ShellRequest::Activate { target });
    }

    pub fn select(&mut self, items: Vec<ItemId>) {
        self.shell.push(ShellRequest::Select { items });
    }

    pub fn follow_subject(&mut self, item: Option<ItemId>) {
        self.shell.push(ShellRequest::Subject { item });
    }

    pub fn join_tile(&mut self, members: Vec<lince_wire::Placed>, into: lince_wire::Placed) {
        self.shell.push(ShellRequest::JoinTile { members, into });
    }

    pub fn fill(&mut self, item: ItemId, fill: Option<lince_wire::screen::CoverRect>) {
        if fill.is_some() {
            self.immediate.insert(item);
        }
        self.shell.push(ShellRequest::Fill { item, fill });
    }

    pub fn show_tooltip(
        &mut self,
        tip: ItemId,
        control: NodeIdx,
        size: [f32; 2],
        anchored: bool,
    ) -> bool {
        let Some((anchor, slot, rect)) = self.region_of(control) else {
            return false;
        };
        self.immediate.insert(tip);
        self.shell.push(ShellRequest::Tooltip {
            item: tip,
            anchor,
            node: lince_wire::NodeRef(control),
            slot,
            rect,
            size,
            anchored,
        });
        true
    }

    pub fn tooltip_setting(&mut self) -> bool {
        let s = self.tooltip_sig();
        self.get(s)
    }

    pub fn set_tooltip_setting(&mut self, on: bool) {
        let s = self.tooltip_sig();
        self.set(s, on);
    }

    pub fn local_offset_s(&mut self, ms: i64) -> i32 {
        let s = self.local_sig();
        let _ = self.get(s);
        self.local_offsets.as_ref().map_or(0, |f| f(ms))
    }

    pub fn local_ms(&mut self, ms: i64) -> i64 {
        ms.saturating_add(i64::from(self.local_offset_s(ms)) * 1000)
    }

    pub fn set_local_time(&mut self, offsets: LocalOffsets) {
        self.local_offsets = Some(offsets);
        let s = self.local_sig();
        let v = self.peek(s).unwrap_or(0);
        self.set(s, v.wrapping_add(1));
    }

    #[cfg_attr(feature = "measure", track_caller)]
    pub fn check_local_time_after(&mut self, delay_ns: u64, f: impl FnOnce(&mut World) + 'static) {
        let signal = self.local_sig();
        self.schedule(delay_ns, Some(signal.id), f);
    }

    fn local_sig(&mut self) -> crate::reactive::Signal<u32> {
        if let Some(s) = self.local_sig {
            return s;
        }
        let root = self.rt.root();
        let s = self.within(root, |w| w.signal(0u32));
        self.local_sig = Some(s);
        s
    }

    fn tooltip_sig(&mut self) -> crate::reactive::Signal<bool> {
        if let Some(s) = self.tooltip_sig {
            return s;
        }
        let root = self.rt.root();
        let s = self.within(root, |w| w.signal(false));
        self.tooltip_sig = Some(s);
        s
    }

    pub(crate) fn publish_primary(&mut self, n: NodeIdx) {
        let Some((_, text)) = self.fields.get(&n).and_then(|fs| fs.field.selected()) else {
            return;
        };
        let id = self.next_selection;
        self.next_selection += 1;
        self.primary = Some((id, text));
        self.shell.push(ShellRequest::SetPrimary {
            id,
            mimes: vec![crate::content::TEXT_MIME.into()],
        });
    }

    pub(crate) fn paste_primary(&mut self, n: NodeIdx) {
        self.ask_paste(
            n,
            TEXT_MIMES.iter().map(|m| Arc::from(*m)).collect(),
            None,
            true,
        );
    }

    pub fn copy_text(&mut self, text: &str) {
        let id = self.next_selection;
        self.next_selection += 1;
        self.binary_selections
            .retain(|&older, _| id.wrapping_sub(older) < 4);
        self.selections.insert(id, text.into());
        if self.selections.len() > 4 {
            let oldest = *self.selections.keys().min().unwrap_or(&id);
            self.selections.remove(&oldest);
        }
        self.shell.push(ShellRequest::SetSelection {
            id,
            mimes: vec![crate::content::TEXT_MIME.into()],
        });
    }

    pub fn paste(&mut self, item: ItemId) {
        self.shell.push(ShellRequest::Paste {
            item,
            seq: self.input_seq,
            mimes: Vec::new(),
        });
    }

    pub fn copy_bytes(&mut self, mime: &str, data: Arc<[u8]>) {
        let id = self.next_selection;
        self.next_selection += 1;
        self.binary_selections
            .retain(|&older, _| id.wrapping_sub(older) < 4);
        self.binary_selections.insert(id, (mime.into(), data));
        self.shell.push(ShellRequest::SetSelection {
            id,
            mimes: vec![mime.into()],
        });
    }

    pub fn paste_as(
        &mut self,
        n: NodeIdx,
        mimes: &[&str],
        then: impl FnOnce(&mut World, &str, Arc<[u8]>) + 'static,
    ) {
        if !self.rows.is_live(n) {
            return;
        }
        let mimes: Arc<[Arc<str>]> = mimes.iter().map(|m| Arc::from(*m)).collect();
        self.ask_paste(n, mimes, Some(Box::new(then)), false);
    }

    pub fn on_paste(
        &mut self,
        n: NodeIdx,
        mimes: &[&str],
        f: impl Fn(&mut World, NodeIdx, &str, Arc<[u8]>) + 'static,
    ) {
        let mimes: Arc<[Arc<str>]> = mimes.iter().map(|m| Arc::from(*m)).collect();
        self.rows.handlers.entry(n).or_default().paste = Some((mimes, Rc::new(f)));
    }

    pub(crate) fn paste_into_field(&mut self, n: NodeIdx) {
        let own = self
            .rows
            .handlers
            .get(&n)
            .and_then(|h| h.paste.as_ref())
            .map(|p| p.0.clone());
        let mimes: Arc<[Arc<str>]> = own
            .iter()
            .flat_map(|m| m.iter().cloned())
            .chain(TEXT_MIMES.iter().map(|m| Arc::from(*m)))
            .collect();
        self.ask_paste(n, mimes, None, false);
    }

    fn ask_paste(
        &mut self,
        n: NodeIdx,
        mimes: Arc<[Arc<str>]>,
        then: Option<PasteFn>,
        primary: bool,
    ) {
        let (item, seq) = (self.rows.item[n as usize], self.input_seq);
        let wanted: Vec<Box<str>> = mimes.iter().map(|m| Box::from(&**m)).collect();
        self.pastes.insert(
            seq,
            PendingPaste {
                node: n,
                ver: self.rows.ver[n as usize],
                mimes,
                then,
            },
        );
        if self.pastes.len() > 16
            && let Some(oldest) = self.pastes.keys().min().copied()
        {
            self.pastes.remove(&oldest);
        }
        self.shell.push(if primary {
            ShellRequest::PastePrimary {
                item,
                seq,
                mimes: wanted,
            }
        } else {
            ShellRequest::Paste {
                item,
                seq,
                mimes: wanted,
            }
        });
    }

    pub fn paste_mimes(&self, seq: lince_wire::InputSeq) -> Option<Arc<[Arc<str>]>> {
        self.pastes.get(&seq).map(|p| p.mimes.clone())
    }

    pub(crate) fn pasted(
        &mut self,
        seq: lince_wire::InputSeq,
        mime: &str,
        data: Arc<[u8]>,
    ) -> Option<Option<(NodeIdx, String)>> {
        let p = self.pastes.remove(&seq)?;
        let n = p.node;
        if !self.rows.is_live(n) || self.rows.ver[n as usize] != p.ver {
            return Some(None);
        }
        if let Some(then) = p.then {
            then(self, mime, data);
            return Some(None);
        }
        if mime.is_empty() || !self.accepts_input(n) {
            return Some(None);
        }
        if is_text_mime(mime) {
            return Some(Some((n, String::from_utf8_lossy(&data).into_owned())));
        }
        let handler = self
            .rows
            .handlers
            .get(&n)
            .and_then(|h| h.paste.clone())
            .filter(|(m, _)| m.iter().any(|x| &**x == mime));
        if let Some((_, f)) = handler {
            f(self, n, mime, data);
        }
        Some(None)
    }

    pub fn camera(&mut self, item: ItemId, op: lince_wire::screen::CameraOp) {
        self.shell.push(ShellRequest::Camera { item, op });
    }

    pub fn set_layer(&mut self, item: ItemId, layer: u8) {
        self.shell.push(ShellRequest::Layer { item, layer });
    }

    pub fn layout_bounds(&self, n: NodeIdx) -> Option<([f32; 4], [f32; 4])> {
        if !self.rows.is_live(n) {
            return None;
        }
        let item = self.rows.item[n as usize];
        let it = self.items.get(&item).filter(|it| it.is_live())?;
        let b = self.rows.lbox[n as usize];
        let mut bounds = [0., 0., b.w, b.h];
        let mut clipped = bounds;
        let mut child = n;
        loop {
            let root = child == it.root;
            let mut limit = it.size;
            let mut clip = root;
            if !root {
                let b = self.rows.lbox[child as usize];
                let parent = self.rows.parent[child as usize];
                if !self.rows.is_live(parent) || self.rows.item[parent as usize] != item {
                    return None;
                }
                let i = parent as usize;
                let scroll = matches!(self.rows.kind[i], NodeKind::Scroll | NodeKind::List);
                let offset = if scroll {
                    self.scroll_groups
                        .group_of(parent)
                        .and_then(|group| self.scroll_groups.offset(group))
                        .or_else(|| self.lists.get(&parent).map(|list| [0., list.offset]))
                        .or_else(|| self.scroll_offsets.get(&self.rows.inner[i]).copied())
                        .unwrap_or_default()
                } else {
                    [0., 0.]
                };
                for (axis, pos) in [b.x, b.y].into_iter().enumerate() {
                    bounds[axis] += pos - offset[axis];
                    clipped[axis] += pos - offset[axis];
                }
                clip = scroll || self.layout_of(parent).overflow[0] == crate::style::Overflow::Clip;
                let viewport = self.rows.lbox[i];
                limit = [viewport.w, viewport.h];
                child = parent;
            }
            if clip {
                for axis in 0..2 {
                    let hi = (clipped[axis] + clipped[axis + 2]).min(limit[axis]);
                    clipped[axis] = clipped[axis].max(0.);
                    clipped[axis + 2] = (hi - clipped[axis]).max(0.);
                }
            }
            if root {
                return bounds
                    .iter()
                    .chain(&clipped)
                    .all(|v| v.is_finite())
                    .then_some((bounds, clipped));
            }
        }
    }

    pub fn region_of(&self, n: NodeIdx) -> Option<(ItemId, u32, [f32; 4])> {
        if !self.rows.is_live(n) || self.input_clipped(n) {
            return None;
        }
        let item = self.rows.item[n as usize];
        let root = self.items.get(&item).map(|i| i.root)?;
        let space = if n == root { root } else { self.space_of(n) };
        let slot = if n == root || space == root {
            0
        } else {
            self.rows.inner[space as usize]
        };
        let pos = if n == root {
            [0.0, 0.0]
        } else {
            self.pos_in(n, space)
        };
        let b = self.rows.lbox[n as usize];
        Some((item, slot, [pos[0], pos[1], b.w, b.h]))
    }

    pub fn set_paint(&mut self, n: NodeIdx, p: Paint) {
        let changed = if p == Paint::Solid {
            self.paints.remove(&n).is_some()
        } else {
            self.paints.insert(n, p) != Some(p)
        };
        if changed && self.rows.is_live(n) {
            self.paint_dirty.insert(self.rows.boundary[n as usize]);
        }
    }

    pub fn set_strokes(&mut self, n: NodeIdx, strokes: Rc<[Stroke]>) {
        let changed = if strokes.is_empty() {
            self.strokes.remove(&n).is_some()
        } else {
            self.strokes.insert(n, strokes);
            true
        };
        if changed && self.rows.is_live(n) {
            self.paint_dirty.insert(self.rows.boundary[n as usize]);
        }
    }

    pub fn focus_order(&self, item: ItemId) -> Vec<NodeIdx> {
        let Some(root) = self.items.get(&item).map(|i| i.root).filter(|r| *r != NIL) else {
            return Vec::new();
        };
        self.focus_order_under(root)
    }

    pub(crate) fn collapses_input(&self, n: NodeIdx) -> bool {
        use crate::style::{Overflow, Sizing};
        if self.rows.parent[n as usize] == NIL
            && self
                .items
                .get(&self.rows.item[n as usize])
                .is_some_and(|it| it.root != NIL && it.root != n)
        {
            return true;
        }
        let l = self.styles.l(self.rows.lstyle[n as usize]);
        (0..2).any(|axis| {
            l.overflow[axis] != Overflow::Visible
                && (l.max[axis] <= 0.
                    || matches!(l.size[axis], Sizing::Fixed(v) if v <= 0. && l.min[axis] <= 0.))
        })
    }

    fn input_clipped(&self, mut n: NodeIdx) -> bool {
        while n != NIL && self.rows.is_live(n) {
            if self.collapses_input(n) {
                return true;
            }
            n = self.rows.parent[n as usize];
        }
        false
    }

    pub(crate) fn accepts_input(&self, mut n: NodeIdx) -> bool {
        if !self.rows.is_live(n) {
            return false;
        }
        while n != NIL {
            if self.collapses_input(n) || self.rows.semantics.get(&n).is_some_and(|s| s.disabled) {
                return false;
            }
            n = self.rows.parent[n as usize];
        }
        true
    }

    pub fn focus_order_under(&self, root: NodeIdx) -> Vec<NodeIdx> {
        if !self.rows.is_live(root) {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if self.collapses_input(n)
                || (self.rows.semantics.get(&n).is_some_and(|s| s.disabled)
                    && !self.focus.is_some_and(|(_, focused)| focused == n))
            {
                continue;
            }
            if self.rows.handlers.get(&n).is_some_and(|h| h.focusable) && self.gate_allows(n) {
                out.push(n);
            }
            if let Some(list) = self.lists.get(&n) {
                stack.extend(list.ordered_roots().rev());
            } else {
                let kids: Vec<NodeIdx> = self.rows.children(n).collect();
                stack.extend(kids.into_iter().rev());
            }
        }
        out
    }

    pub fn text_of(&self, n: NodeIdx) -> Option<Arc<str>> {
        if let Some(t) = self.rows.text.get(&n) {
            return Some(self.lang.spoken(&t.text));
        }
        if let Some(f) = self.fields.get(&n) {
            return Some(Arc::from(f.field.text()));
        }
        let mut stack: Vec<NodeIdx> = self.rows.children(n).collect();
        stack.reverse();
        while let Some(c) = stack.pop() {
            if let Some(t) = self.rows.text.get(&c) {
                return Some(self.lang.spoken(&t.text));
            }
            let mut k: Vec<NodeIdx> = self.rows.children(c).collect();
            k.reverse();
            stack.extend(k);
        }
        None
    }

    pub fn summary_title(&mut self, record: RecordId, title: Arc<str>, _rev: u64) {
        let ids: Vec<ItemId> = self
            .items
            .values()
            .filter(|i| i.record == Some(record))
            .map(|i| i.id)
            .collect();
        for id in ids {
            if let Some(it) = self.items.get_mut(&id)
                && it.title != title
            {
                it.title = title.clone();
                it.summary_dirty = true;
                self.items_dirty.insert(id);
            }
        }
    }

    pub fn draft_loaded(&mut self, record: RecordId, field: FieldId, text: Arc<str>) {
        let nodes: Vec<NodeIdx> = self
            .fields
            .iter()
            .filter(|(_, f)| f.binding == FieldBinding::Cell { record, field })
            .map(|(n, _)| *n)
            .collect();
        for n in nodes {
            let edits = {
                let World {
                    fields, text: sys, ..
                } = self;
                let Some(fs) = fields.get_mut(&n) else {
                    continue;
                };
                fs.field.draft_loaded(sys, &text)
            };
            for e in edits {
                if let crate::text::field::Edit::Text(sp) = e {
                    self.edit_text(record, field, sp.at, sp.delete, &sp.insert);
                }
            }
            self.field_changed(n);
        }
    }

    pub fn area_status(
        &mut self,
        area: lince_wire::dynamics::AreaId,
    ) -> crate::content::AreaStatus {
        let s = self.area_signal();
        self.track_signal(s);
        self.area_status
            .get(&area)
            .cloned()
            .unwrap_or(crate::content::AreaStatus::Active)
    }

    pub fn area_id(&self, owner: ItemId, key: u32) -> Option<lince_wire::dynamics::AreaId> {
        self.placed
            .get(&owner)
            .and_then(|o| o.areas.get(&key))
            .map(|a| a.1)
    }

    pub fn set_area_status(
        &mut self,
        area: lince_wire::dynamics::AreaId,
        status: crate::content::AreaStatus,
    ) {
        let changed = if status == crate::content::AreaStatus::Active {
            self.area_status.remove(&area).is_some()
        } else {
            self.area_status.insert(area, status.clone()) != Some(status)
        };
        if changed {
            let s = self.area_signal();
            self.notify(s);
        }
    }

    pub fn resume_area(&mut self, area: lince_wire::dynamics::AreaId) {
        self.set_area_status(area, crate::content::AreaStatus::Active);
        self.dyn_out.push(lince_wire::DynCmd::Resume { area });
    }

    fn area_signal(&mut self) -> crate::reactive::SignalId {
        match self.area_sig {
            Some(s) => s,
            None => {
                let root = self.rt.root();
                let s = self.within(root, |w| w.signal(())).id;
                self.area_sig = Some(s);
                s
            }
        }
    }

    pub fn set_ext<T: 'static>(&mut self, v: Rc<T>) {
        self.exts.insert(std::any::TypeId::of::<T>(), v);
    }

    pub fn ext<T: 'static>(&self) -> Option<Rc<T>> {
        self.exts
            .get(&std::any::TypeId::of::<T>())
            .cloned()
            .and_then(|v| v.downcast::<T>().ok())
    }

    pub fn item_size(&mut self, item: ItemId) -> [f32; 2] {
        let Some(it) = self.items.get(&item) else {
            return [0.0, 0.0];
        };
        let (size, sig) = (it.size, it.size_sig);
        let s = match sig {
            Some(s) => s,
            None => {
                let scope = self.kept_scope(item);
                let s = self.within(scope, |w| w.signal(())).id;
                if let Some(it) = self.items.get_mut(&item) {
                    it.size_sig = Some(s);
                }
                s
            }
        };
        self.track_signal(s);
        size
    }

    pub fn item_demand(&mut self, item: ItemId) -> (Lod, f32) {
        let Some(it) = self.items.get(&item) else {
            return (Lod::Hidden, 0.);
        };
        let (level, scale, signal) = (it.demand, it.scale, it.demand_sig);
        let signal = signal.unwrap_or_else(|| {
            let scope = self.kept_scope(item);
            let signal = self.within(scope, |w| w.signal(())).id;
            if let Some(it) = self.items.get_mut(&item) {
                it.demand_sig = Some(signal);
            }
            signal
        });
        self.track_signal(signal);
        (level, scale)
    }

    pub fn placed_signal(&mut self) -> crate::reactive::SignalId {
        let s = match self.placed_sig {
            Some(s) => s,
            None => {
                let root = self.rt.root();
                let s = self.within(root, |w| w.signal(())).id;
                self.placed_sig = Some(s);
                s
            }
        };
        self.track_signal(s);
        s
    }

    pub fn instance(&self, id: u32) -> Option<&Instance> {
        self.instances.get(id as usize).and_then(|i| i.as_ref())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::style::rgba;
    use lince_wire::{FontInstGpu, GlyphInfo, PlainTable, Style};

    pub fn world() -> World {
        let text = crate::text::tests::text_sys();
        let (_, styles) = PlainTable::new::<Style>(4096);
        let (_, st) = styles.split_at(lince_wire::slots::STAGE_STYLES);
        let _ = (FontInstGpu::default(), GlyphInfo::default());
        let styles = Styles::new(
            st,
            TextStyle {
                face: 0,
                size: 14.0,
                line_height: 1.3,
                colour: rgba(20, 20, 20, 255),
            },
        );
        World::new(text, styles, Encoder::headless().0)
    }

    #[test]
    fn the_local_offset_is_the_programs_and_what_reads_it_follows_a_new_zone() {
        let mut w = world();
        assert_eq!(w.local_offset_s(0), 0, "UTC until the Program gives a zone");
        let seen = Rc::new(std::cell::Cell::new(0i64));
        let s = seen.clone();
        w.effect(move |w| s.set(w.local_ms(3_600_000)));
        w.flush();
        assert_eq!(seen.get(), 3_600_000);
        w.set_local_time(Rc::new(|ms| if ms >= 0 { -10_800 } else { -7_200 }));
        w.flush();
        assert_eq!(
            seen.get(),
            3_600_000 - 10_800_000,
            "the computation ran again with the new zone"
        );
        assert_eq!(w.local_offset_s(-1), -7_200);
    }
}
