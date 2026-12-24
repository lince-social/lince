//! All the state of the Content thread, and the API components build with (`02b` §4.1:
//! "Built-in components are Rust functions that create nodes and bindings inside a scope").
//!
//! A component cannot move an item, touch the GPU, keep Record data of its own, call the
//! backend and wait, or hold anything after its scope is gone (`05ah`, last table): it gets
//! rows to build, values to read (the store's cells) and edits to request.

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

/// Builds an item's presentation under its root node, inside the item's scope.
pub type Builder = Rc<dyn Fn(&mut World, ItemId, NodeIdx)>;

/// A registered action: what a click on a control with `Action::Id(id, args)` runs.
pub type ActionFn = Rc<dyn Fn(&mut World, NodeIdx, [u32; 2])>;

/// Where an editable field's text lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldBinding {
    /// The field's own text (a search box, a new task).
    Local,
    /// A Record's field, through its text session (C3).
    Cell { record: RecordId, field: FieldId },
}

/// What a paste answers (`World::paste_as`): the type the clipboard gave (empty when it had none
/// of those asked for) and its bytes.
pub type PasteFn = Box<dyn FnOnce(&mut World, &str, Arc<[u8]>)>;

/// A paste asked for (C-127): the control that asked, the types in preference order, and what
/// runs with the answer (`None`: Ctrl+V in a field, whose text goes into it).
pub struct PendingPaste {
    pub node: NodeIdx,
    pub ver: u32,
    pub mimes: Arc<[Arc<str>]>,
    pub then: Option<PasteFn>,
}

/// The types a field's paste takes as text, in preference order.
pub const TEXT_MIMES: [&str; 3] = [crate::content::TEXT_MIME, "text/plain", "UTF8_STRING"];

/// Whether pasted data of type `mime` is text.
pub fn is_text_mime(mime: &str) -> bool {
    mime.starts_with("text/plain") || matches!(mime, "UTF8_STRING" | "STRING" | "TEXT")
}

/// An editable field node's side data.
pub struct FieldState {
    pub field: crate::text::field::Field,
    pub binding: FieldBinding,
    pub(crate) save_border: Option<u32>,
    pub on_submit: Option<Action>,
    /// Marked when the text or the caret changes ([`World::field_value`]).
    pub changed: crate::reactive::SignalId,
    /// A local field's own undo and redo (a field on a text session uses the session's, C-125).
    pub history: crate::text::undo::TextUndo,
    /// Undo and redo do nothing while held ([`World::hold_field_history`]).
    pub history_held: bool,
    /// The text before the newest undo or redo, and which it was (true: an undo), while nothing
    /// else changed the field: a reset to that text is that step refused (RV56).
    pub before_history: Option<(String, bool)>,
    /// Horizontal displacement of a one-line edit in the last published frame.
    /// Pointer positions, access runs and the input method follow the same origin.
    pub(crate) line_scroll: f32,
    /// A multi-line field's rows: the paragraphs that have a node, and its caret's (C-131).
    pub rows: Option<crate::field_rows::FieldRows>,
}

/// A chunk owner: a node that has its own chunk and inner node (an item root, a list row, an
/// editable field) or a scroll container (its inner node is the Stage-owned content node).
#[derive(Clone, Debug, Default)]
pub struct Owner {
    pub slot: u32,
    /// Parent inner slot, `NONE` for the item's own space.
    pub parent_slot: u32,
    /// Local translation inside the parent node.
    pub xf: [f32; 2],
    /// The `PropPatch::Add` has been sent.
    pub added: bool,
    /// Range of the published chunk, if any.
    pub chunk: Option<lince_wire::ArenaRange>,
    /// Clip slot the owner's content is clipped by (a scroll viewport), 0 = none.
    pub clip: u32,
    pub clip_rect: [f32; 4],
    /// A scroll area's: the clip around it its viewport clip was last sent under.
    pub clip_parent: u32,
    /// Scroll viewport and content size last sent.
    pub scroll: Option<([f32; 4], [f32; 2])>,
    /// The turn the Stage gives the node (`World::spin`), and the one last sent.
    pub spin: Option<Spin>,
    pub spin_sent: Option<Spin>,
    /// The move the Stage eases the node through (`World::ease`), and the one last sent.
    pub ease: Option<Ease>,
    pub ease_sent: Option<Ease>,
}

/// A move the Stage eases an owner node through, once (`World::ease`; `PropPatch::Ease`, stage
/// DS-131): from one transform and opacity to another, on a spring that starts at `epoch`. The
/// two transforms are affines over the node's own box — column major `[c0.x, c0.y, c1.x, c1.y,
/// t.x, t.y]`, px from the node's top-left corner; [`Ease::PLACE`] is the node at its own place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ease {
    /// The node as the move starts.
    pub from: [f32; 6],
    /// The node as it ends: [`Ease::PLACE`] for one that comes to its place.
    pub to: [f32; 6],
    /// Its opacity at the start and at the end; it keeps the second afterwards.
    pub opacity: [f32; 2],
    /// The spring's frequency, per second (1–120): at 12 a move is done in about 0.7 s.
    pub omega: f32,
    /// When the move starts, on `lince_wire::time::now_ns`'s clock.
    pub epoch: lince_wire::Ns,
    /// How far outside its item's box the node's content may show on the way, px.
    pub reach: f32,
}

impl Ease {
    /// The node at its own place: the identity.
    pub const PLACE: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    /// A move by `d` px: the node's own place, shifted.
    pub fn moved(d: [f32; 2]) -> [f32; 6] {
        [1.0, 0.0, 0.0, 1.0, d[0], d[1]]
    }

    /// The node's own place scaled by `k` about point `c` of its box: a dial's band at another
    /// radius is its arc scaled about the dial's centre.
    pub fn scaled(k: f32, c: [f32; 2]) -> [f32; 6] {
        [k, 0.0, 0.0, k, c[0] * (1.0 - k), c[1] * (1.0 - k)]
    }

    /// The node's own place turned by `angle` radians about point `c` of its box, positive
    /// clockwise on the screen.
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

/// A turn at a constant rate that the Stage gives an owner node (`World::spin`; `PropPatch::Spin`,
/// stage DS-94): the angle is `rate` × (now − `epoch`) radians about `pivot`, positive clockwise on
/// the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spin {
    /// The point that stays put, in the node's own box (logical px from its top-left).
    pub pivot: [f32; 2],
    /// Radians per second.
    pub rate: f64,
    /// When the angle is 0, on `lince_wire::time::now_ns`'s clock: the past or the future.
    pub epoch: lince_wire::Ns,
    /// How far from the pivot the node's content reaches, in logical pixels.
    pub radius: f32,
    /// Travel at the radius, in device pixels, between writes.
    pub step_px: f32,
    /// Only the node's origin goes round the pivot; its axes stay, so what it holds is never
    /// drawn turned (a label that goes round with a dial: a node beside the dial, with the dial's
    /// rate, epoch and radius, and the dial's centre as its pivot — given in its own box, so
    /// usually outside it).
    pub upright: bool,
}

/// Where an item takes input on its body (the Stage treats an item as transparent wherever its
/// hit map has no region: a press there falls through to what is below).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BodyHit {
    /// One region over the whole box: a press anywhere hits the item (cards, components, forms).
    Whole,
    /// Only a band of this width along the outline (a Protein Area: its interior is canvas).
    Band(f32),
    /// No body region: only the controls take input.
    None,
}

/// An item's presentation (`02b` §4.2 "Activation by demand").
pub struct Item {
    /// Lazily identified by a local owner when no permanent placement exists.
    /// Never saved in a scene or reused when this item is replaced.
    pub live_identity: std::cell::OnceCell<u128>,
    pub id: ItemId,
    pub root: NodeIdx,
    pub scope: Option<ScopeId>,
    pub size: [f32; 2],
    pub size_serial: u32,
    pub px_per_logical: f32,
    pub demand: Lod,
    /// The content scale the views show the item at (from `Demand`): pictures are sent at it.
    pub scale: f32,
    pub builder: Option<Builder>,
    /// Published Live chunk owners, in paint order.
    pub chunks: Vec<NodeIdx>,
    /// Range of the published summary chunk.
    pub summary: Option<lince_wire::ArenaRange>,
    /// The stored title: the summary label and the accessible name of the placement.
    pub title: Arc<str>,
    /// The Record the item shows, when it shows one (a card): its title is the summary.
    pub record: Option<RecordId>,
    /// The data-bound view whose result row this item places.
    pub owner: Option<ItemId>,
    /// Where the item's body takes input.
    pub body: BodyHit,
    /// Nothing in it is for assistive technology (a backdrop drawn under another element that
    /// says it all): it is left out of the accessibility tree ([`World::set_presentational`]).
    pub presentational: bool,
    /// Inner slots of the summary chunk (identity, label) and its clip.
    pub summary_slots: Option<(u32, u32, u32)>,
    /// The box size and corner rounding the summary's clip was made for (made again when either
    /// changes).
    pub summary_clip: Option<([f32; 2], bool)>,
    pub summary_dirty: bool,
    /// Natural size of the content (an axis whose root style is `Fit`), and the one sent last.
    pub natural: Option<[f32; 2]>,
    pub natural_sent: Option<[f32; 2]>,
    /// Props to send with the next update (removals, clips).
    pub props: Vec<PropPatch>,
    /// Content laid out for `size_serial` not yet published.
    pub serial_dirty: bool,
    /// Live demand ended at this time; released 2 s later.
    pub release_at: Option<u64>,
    /// When its Live demand began on the monotonic display clock, for the promotion dwell.
    pub live_at: Option<u64>,
    /// Marked when the size changes, made by the first tracked read ([`World::item_size`]).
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

/// Counters for the turn records, tests and measurements.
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

/// A component's timer ([`World::after`]).
pub type TimerId = u64;

#[cfg(feature = "measure")]
static TIMER_COUNTS: std::sync::Mutex<std::collections::BTreeMap<(&'static str, u32, u32), u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Fired callbacks by scheduling site. Does not count cancelled timers.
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

/// The state of the Content thread.
pub struct World {
    pub mounted_windows: FxHashMap<lince_wire::WindowId, u8>,
    pub rt: Rt<World>,
    pub rows: Rows,
    pub styles: Styles,
    pub text: TextSys,
    pub fields: FxHashMap<NodeIdx, FieldState>,
    pub store: Store,
    pub items: FxHashMap<ItemId, Item>,
    /// Counts the items coming and going, and their presentational marks: the accessibility tree
    /// sends its root again when it changed.
    pub items_gen: u64,
    pub lists: FxHashMap<NodeIdx, ListState>,
    pub templates: Vec<Rc<Template>>,
    pub instances: Vec<Option<Instance>>,
    pub(crate) instance_free: Vec<u32>,
    /// The registered action every template's logic clicks go through (`template::Click::Logic`).
    pub(crate) tpl_click: Option<u32>,
    pub actions: Vec<ActionFn>,
    pub enc: Encoder,
    pub owners: FxHashMap<NodeIdx, Owner>,
    /// Content's keyboard focus inside native content (C12.1: the Stage's focus names the item).
    pub focus: Option<(ItemId, NodeIdx)>,
    /// The press being held: (item, node, button); its release acts on it.
    pub pressed: Option<(ItemId, NodeIdx)>,
    /// Owners to re-encode.
    pub paint_dirty: FxHashSet<NodeIdx>,
    pub layout_dirty: FxHashSet<ItemId>,
    pub hit_dirty: FxHashSet<ItemId>,
    pub sem_dirty: FxHashSet<NodeIdx>,
    /// Owners whose position inside their parent may have changed.
    pub moved_owners: FxHashSet<NodeIdx>,
    /// What the Stage still holds of items removed this turn ([`World::remove_item`]), to go in
    /// the turn's transaction before any other update.
    pub(crate) gone: Vec<lince_wire::ItemUpdate>,
    pub(crate) layout_resized: FxHashSet<NodeIdx>,
    /// Plain scroll areas whose content size may have changed (a direct child moved, was resized
    /// or went, or the area's own width changed): measured again when their item is published.
    pub(crate) scroll_extents: FxHashSet<NodeIdx>,
    /// The item whose presentation is being built.
    pub building: Option<ItemId>,
    pub ime_dirty: bool,
    /// Native selections offered to the Stage, by id.
    pub selections: FxHashMap<u32, Arc<str>>,
    pub(crate) binary_selections: FxHashMap<u32, (Arc<str>, Arc<[u8]>)>,
    /// Pastes asked for and not answered yet, by the input that asked (C-127).
    pub pastes: FxHashMap<lince_wire::InputSeq, PendingPaste>,
    pub next_selection: u32,
    /// Shell requests for the next transaction. Only Content's own methods push them (C-112):
    /// built-in code asks through the World's typed calls, so no code outside the core can send
    /// the Stage a request the core has not vetted (a picker's choice, a gate, a removal).
    pub(crate) shell: Vec<ShellRequest>,
    // (request index, control) for popups opened before this turn's layout.
    popup_anchors: Vec<(usize, NodeIdx)>,
    pub now_ns: u64,
    /// The step in progress (a turn with the input before it, C-123): when it began (0: no step,
    /// no limit), the list rows it built and the time building them took.
    pub step_started: u64,
    pub step_rows: u32,
    pub step_build_ns: u64,
    /// What a list row has cost lately after it was built and laid out (its encoding), per row,
    /// averaged over steps: how many rows a step can still build within
    /// [`crate::list::STEP_NS`].
    pub row_post_ns: u64,
    pub stats: WorldStats,
    /// Messages for a status line (refusals, warnings).
    pub notices: Vec<Arc<str>>,
    pub(crate) save_feedback: crate::save_feedback::Feedback,
    /// Record field names → ids, from the Program.
    pub schema: crate::bus::FieldCatalogue,
    /// Placements owned by data-bound views, by owner item.
    pub placed: FxHashMap<ItemId, crate::place::Owned>,
    /// Commands for Dynamics (rules, receipts, resumes), sent after each turn.
    pub dyn_out: Vec<lince_wire::DynCmd>,
    /// Marked when the Stage answers placements (items spawned, Areas named).
    pub(crate) placed_sig: Option<crate::reactive::SignalId>,
    /// What the Stage said about items not declared yet (C-44).
    pub early: FxHashMap<ItemId, Early>,
    /// Inert copies shown only as pictures ([`World::set_inert`]).
    pub(crate) inert: rustc_hash::FxHashSet<ItemId>,
    /// Items declared with Live demand already given: Content queues their builds.
    pub wants_build: Vec<ItemId>,
    /// Named user operations: reported by components, asked for or forbidden by the tutorial.
    pub ops: Operations,
    /// Per item, the scope of what lives as long as the item and not only its rows (C-50).
    kept: FxHashMap<ItemId, ScopeId>,
    /// Stick-to-end intents of plain scroll nodes, sent with their next update.
    pub(crate) scroll_sticks: FxHashMap<NodeIdx, bool>,
    /// What each Area of Influence is doing, from Dynamics (absent: active).
    pub area_status: FxHashMap<lince_wire::dynamics::AreaId, crate::content::AreaStatus>,
    area_sig: Option<crate::reactive::SignalId>,
    /// The native item the Stage's keyboard focus is on, as Content last heard or said.
    pub stage_focus: Option<ItemId>,
    /// A focus hand-over to another item, for the next transaction (`Txn::focused`).
    pub focus_moved: Option<Option<ItemId>>,
    /// The focus came by keyboard (Tab, arrows, a key handler): the focused control shows the
    /// focus ring (`05d` §14). A press clears it.
    pub focus_by_keyboard: bool,
    /// Set while a key is handled, so a focus move it makes counts as by keyboard.
    pub(crate) in_key: bool,
    /// One-shot scroll request for a control whose bounds may still be changing.
    pub(crate) pending_reveal: Option<NodeIdx>,
    /// The items a component made modal (`World::modal`): `Tab` wraps inside them instead of leaving
    /// (stage DS-58).
    pub(crate) modals: Vec<ItemId>,
    /// Items that keep `Tab` within themselves without being modal ([`World::keep_tab`]).
    pub(crate) tab_kept: Vec<ItemId>,
    focus_sig: Option<crate::reactive::SignalId>,
    /// Whether anything — a native item or a program's window — holds the Stage's keyboard
    /// (`UiEvent::KeyboardHeld`), and its signal ([`World::keyboard_held`]).
    keyboard_held: bool,
    held_sig: Option<crate::reactive::SignalId>,
    /// The focus ring's look: drawn around the focused control, outside its box.
    pub focus_ring: Visual,
    /// How far outside its control's box the focus ring is drawn (`Handlers::ring_offset` for
    /// one control): the old `Outline::offset`, 2 px.
    pub focus_ring_offset: f32,
    /// The monospace face components use for code they show inside other text (a description's code
    /// block): the Program sets it to its monospace family's face; 0 until then.
    pub mono_face: crate::text::FaceId,
    /// The interface's language: the computations that follow it, its own script ([`crate::lang`]).
    pub(crate) lang: crate::lang::Lang,
    /// Command handlers by command id, run in input order ([`World::on_command`]).
    commands: FxHashMap<u32, Vec<(u64, CommandFn)>>,
    /// Shell event listeners ([`World::on_shell`]).
    shell_listeners: Vec<(u64, ShellFn)>,
    next_handler: u64,
    /// Paints other than a solid fill, by node ([`World::set_paint`]).
    pub paints: FxHashMap<NodeIdx, Paint>,
    /// Items encoded to show over their shader effect ([`World::set_over_effect`], `over_effect`).
    pub over_effect: FxHashSet<ItemId>,
    /// Straight strokes drawn over a node's box, by node ([`World::set_strokes`]).
    pub strokes: FxHashMap<NodeIdx, Rc<[Stroke]>>,
    /// Item ids the Stage granted Content (`UiEvent::ItemBlock`), oldest first: (first, count,
    /// next unused), for the elements it declares itself.
    pub item_blocks: std::collections::VecDeque<(ItemId, u32, u32)>,
    /// Pictures: decoded versions, the Stage's slots for them, the nodes that show them.
    pub images: crate::image::Images,
    /// Media nodes: the streams the Stage shows in image slots ([`World::media`]).
    pub media: crate::media::Medias,
    /// Items with a size serial, props or a summary to publish: what `publish` looks at besides
    /// the dirty rows, so a turn costs what changed, not the number of items.
    pub items_dirty: FxHashSet<ItemId>,
    /// Items built as soon as they are asked for, with no promotion dwell (C-61): elements
    /// Content placed itself (declared, pinned, covering, filling, popups) and those a component
    /// marked with `set_immediate`. The dwell is for cards that only sweep through a view in
    /// motion; these appear by request, not by motion.
    pub immediate: FxHashSet<ItemId>,
    /// Code views, by their list node.
    pub code_views: FxHashMap<NodeIdx, crate::code::CodeView>,
    /// The caret and selection a monospace line draws, by its text node.
    pub line_marks: FxHashMap<NodeIdx, crate::code::LineMarks>,
    /// Other editors' cursors and selections in the texts shown (`remote_cursors`).
    pub remote_cursors: crate::remote_cursors::RemoteCursors,
    pub code_stats: crate::code::CodeStats,
    /// Work off the Content thread (`World::job`).
    pub jobs: crate::jobs::Jobs,
    /// The input being handled (keys, presses): what a paste request is ordered after.
    pub input_seq: lince_wire::InputSeq,
    /// The tooltip setting (`World::tooltip_setting`), made on first use.
    tooltip_sig: Option<crate::reactive::Signal<bool>>,
    /// The local time zone, from the Program ([`World::set_local_time`]; `None`: UTC), and the
    /// signal that moves when it is given again ([`World::local_offset_s`] reads it).
    local_offsets: Option<LocalOffsets>,
    local_sig: Option<crate::reactive::Signal<u32>>,
    /// Terminal views, by their node.
    pub terms: FxHashMap<NodeIdx, crate::term::TermView>,
    /// Terminal row nodes: the view and what each draws (a ring row, a history line).
    pub term_rows: FxHashMap<NodeIdx, crate::term::TermRow>,
    /// Terminal screens' boxes, to their views.
    pub(crate) term_screens: FxHashMap<NodeIdx, NodeIdx>,
    /// Plain scroll containers' scroll-into-view intents (content rects), sent with their
    /// next update.
    pub(crate) scroll_tos: FxHashMap<NodeIdx, [f32; 4]>,
    /// The glyph tables of terminal cells, by text style.
    pub term_tables: FxHashMap<crate::style::TextStyleId, crate::text::CellTable>,
    /// The ring rows a terminal take copied (kept for the next take).
    pub(crate) term_changed: Vec<u16>,
    pub term_stats: crate::term::TermStats,
    /// The Content thread's wake, for producers on other threads (a terminal's emulator).
    pub wake: Option<Arc<lince_wire::Wake>>,
    /// What runs at the end of a turn in which component code ran ([`World::on_turn_end`]).
    pub(crate) turn_end: Vec<TurnEndHook>,
    /// Components' timers ([`World::after`]), in no order: a few at most.
    timers: Vec<Timer>,
    timer_seq: TimerId,
    /// Shared state components register by type ([`World::set_ext`]), for code that gets only the
    /// World (work posted from another thread).
    exts: FxHashMap<std::any::TypeId, Rc<dyn std::any::Any>>,
    /// The file picker's opener and its open sessions (`World::pick_file`).
    pub files: crate::files::Files,
    /// A press that may become a drag out of the canvas, and the drag out under way.
    pub drags: crate::drag::Drags,
    /// The tutorial's gate ([`World::gate`]) and the popups it may reach.
    pub(crate) gate: crate::gate::Gate,
    /// Live previews of workspaces the Stage draws over nodes ([`World::preview`]).
    pub(crate) previews: crate::previews::Previews,
    /// Scroll containers that share one offset ([`World::share_scroll`]).
    pub scroll_groups: crate::scroll::ScrollGroups,
    /// The multi-line fields of each item: they show their paragraphs as rows (C-131).
    pub(crate) area_fields: FxHashMap<ItemId, smallvec::SmallVec<[NodeIdx; 1]>>,
    /// Those to look at this turn: changed, laid out, scrolled, or owing rows.
    pub(crate) area_touched: Vec<NodeIdx>,
    /// Those that owe rows to the next steps (C-123).
    pub(crate) area_owed: Vec<NodeIdx>,
    /// The offsets of plain scroll nodes as the Stage last reported them, by inner slot.
    pub(crate) scroll_offsets: FxHashMap<u32, [f32; 2]>,
    /// What changed height above what a plain scroll node shows, for its next update:
    /// (content y, change).
    pub(crate) scroll_adjusts: FxHashMap<NodeIdx, Vec<(f32, f32)>>,
}

/// The local time zone, from the Program ([`World::set_local_time`]): an instant's offset from UTC
/// (ms since 1970 → seconds east of UTC), daylight saving time included. Content has no time-zone
/// database of its own.
pub type LocalOffsets = Rc<dyn Fn(i64) -> i32>;

/// What the Program runs at the end of a turn in which component code ran ([`World::on_turn_end`]).
pub type TurnEndHook = std::rc::Rc<dyn Fn(&mut World)>;

/// Where an element Content declares itself is placed ([`World::declare`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeclareAt {
    pub workspace: u8,
    /// Its centre.
    pub pose: lince_wire::dynamics::Pose,
    /// Logical px; it is laid out for this size at once.
    pub size: [f32; 2],
    /// Its stacking layer (`vocab::layer`; 0: the canvas).
    pub layer: u8,
}

/// What runs once when an item is declared ([`World::add_bound_item`]).
pub type Binder = Rc<dyn Fn(&mut World, ItemId)>;

/// What a command handler gets: the item the command is for, if any, and its input sequence.
pub type CommandFn = Rc<dyn Fn(&mut World, Option<ItemId>, lince_wire::InputSeq)>;
/// What a shell event listener gets.
pub type ShellFn = Rc<dyn Fn(&mut World, &ShellEvent)>;

/// What the shell tells components (`05d`): content's own words, never wire's.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ShellEvent {
    /// A window left its mount. A later mount of the same window is a new
    /// placement and does not inherit bindings to the previous one.
    WindowUnmounted { window: lince_wire::WindowId },
    AreaCrossing {
        item: ItemId,
        change: lince_wire::dynamics::AreaChange,
    },
    /// A placement's Areas changed without a crossing (a body added inside an Area, an Area
    /// drawn or changed over it): membership only; what counts crossings ignores it.
    AreaMembership {
        item: ItemId,
        change: lince_wire::dynamics::AreaChange,
    },
    /// A press outside a popup's chain and its anchor closed the popup.
    PopupDismissed { popup: ItemId },
    /// A control with a tooltip was entered or reached by keyboard (`on`: show it now, there is no
    /// hover delay, TT10), or left. `text` and `anchored` are the control's (`Handlers::tooltip`,
    /// `Handlers::tooltip_anchored`), when it still exists with `bind_gen`.
    Tooltip {
        item: ItemId,
        node: NodeIdx,
        bind_gen: u32,
        on: bool,
        by_keyboard: bool,
        text: Option<Arc<str>>,
        anchored: bool,
    },
    /// Edit mode on or off.
    Mode { edit: bool },
    /// Delete these items and close these program windows (the shared "delete the selection"
    /// command; the windows go through [`World::close_windows`] once confirmed, stage DS-48).
    DeleteRequest {
        items: Vec<ItemId>,
        windows: Vec<lince_wire::WindowId>,
    },
    /// The zoom of the canvas a workspace shows (the corner controls' readout).
    CanvasZoom { workspace: u8, zoom: f64 },
    /// Output `output`'s canvas shows the Stage's workspace `workspace` now: at start and after
    /// every switch, whoever made it (the Program, a bound command, a swipe; stage DS-54).
    WorkspaceShown { output: u8, workspace: u8 },
    /// An output that shows `item` at Live presented a frame at `time` (a vblank, `CLOCK_MONOTONIC`
    /// ns) and presents one every `interval` ns: the answer to [`World::request_frame`] (stage
    /// DS-34). What `item` drew before `time` is on screen; what it drew after makes a later vblank.
    Frame { item: ItemId, time: u64, interval: u64 },
    /// The actual flip containing a specific Content update.
    Presented { item: ItemId, stamp: u64, time: u64 },
    /// The selection changed: its items in the order they were selected, and its program
    /// windows, both empty when cleared (for the edit panel; no element is told it is selected;
    /// a window that unmaps leaves it, stage DS-48).
    Selection {
        items: Vec<ItemId>,
        windows: Vec<lince_wire::WindowId>,
    },
    /// Files the user granted component `item` in the interface's picker
    /// ([`World::pick_file`]): the sources to fetch and save through, none naming a path.
    FileGranted {
        item: ItemId,
        grants: Vec<lince_wire::FileGrant>,
    },
    /// What component `item` asked of the picker was refused: the picker closed without a choice
    /// ([`crate::files::CANCELLED`]), no picker could open, or the choice could not be granted.
    FileRefused { item: ItemId, reason: Box<str> },
    /// A Stage command (`vocab::command`, run with [`World::stage_command`]) was refused:
    /// `reason` names the rule that failed, for the user to read (a group of one item).
    CommandRefused { command: u32, reason: Arc<str> },
    /// Content dragged out of item `from` ended on the canvas (`World::drag_out`): a native drop
    /// of `data` onto the element under the release (`at.over_item`), or onto the canvas at
    /// `at.world`.
    Dropped {
        from: ItemId,
        at: lince_wire::DropAt,
        data: Vec<lince_wire::DragData>,
    },
    /// The check of effect `effect`'s program finished for the source whose
    /// `lince_wire::source_revision` is `revision` (F5; stage DS-83): no findings, it passed; else
    /// each with its line and column. The code editor showing that text marks the lines.
    EffectChecked {
        effect: u64,
        revision: u64,
        diagnostics: Vec<lince_wire::EffectDiagnostic>,
    },
    /// Local texture `id` could not be drawn, for `why` (`lince_wire::UiEvent::TextureFailed`).
    TextureFailed { id: Arc<str>, why: Arc<str> },
    /// A compact group of tiles on `workspace` has these members, `active` the one shown (an
    /// index of `members`); no members: the group ended. For the element that shows its tabs
    /// ([`World::tab_strip`]; stage DS-87).
    TileGroup {
        workspace: u8,
        group: u32,
        members: Vec<lince_wire::Placed>,
        active: u32,
    },
    /// The most-recently-used switcher's session opened, moved or closed, for the element that
    /// lists it (stage DS-89).
    Switcher(lince_wire::SwitcherEvent),
    /// The elements and program windows marked as scratch, in the order they are called,
    /// whenever the set changes (stage DS-88): for the element that lists them.
    Scratch { items: Vec<lince_wire::Placed> },
    /// What the Stage holds of the placement [`World::follow_subject`] follows: its saved flags,
    /// whether it or another selected element is grouped, whether every selected element is in
    /// its group.
    Subject {
        item: ItemId,
        flags: u32,
        grouped: bool,
        one_group: bool,
    },
}

/// How a box is painted, when not with its visual's solid fill (`05d`: the colour picker).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    Solid,
    /// Saturation along x and value along y for one hue (degrees).
    PickerHsv {
        hue: f32,
    },
    /// Every hue along the longer side.
    PickerHue,
    /// A linear gradient from `from` to `to` (premultiplied literals, as `style::rgba` makes)
    /// along `angle`, radians: 0 from left to right, π/2 from top to bottom (the colour picker's
    /// channel tracks, CP4). It takes the visual's corners; the visual must draw (a fill or a
    /// border) for the box to be painted at all. Exact when one end is opaque or fully
    /// transparent; two half-transparent ends are approximated. The Stage draws gradients only
    /// behind its gate of unvalidated GPU paths (`lince_wire::unvalidated`, render's DR-89):
    /// without it the box shows `to` alone.
    Gradient {
        from: u32,
        to: u32,
        angle: f32,
    },
}

/// A straight stroke from `a` to `b` in a node's box space, `width` logical px wide, in
/// `colour` (premultiplied literal, as `style::rgba` makes). Its ends are square.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub width: f32,
    pub colour: u32,
}

/// Named user operations (`05ah` #35: "completing and undoing are operations the tutorial can
/// ask for or forbid"). A component checks [`World::operation_allowed`] before it acts and reports
/// what it did with [`World::report_operation`]; the Program's tutorial sets `forbidden` and
/// takes `done`.
#[derive(Clone, Debug, Default)]
pub struct Operations {
    pub forbidden: FxHashSet<Arc<str>>,
    /// Performed since the Program last took them: (item, operation), in order.
    pub done: Vec<(ItemId, Arc<str>)>,
}

/// What the Stage said about an item before Content heard of it (C-44). The Stage makes a
/// spawned card's placement, and configures it, before `Spawned` reaches Content; the Program
/// may declare an item after the Stage configured or demanded its placement.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Early {
    /// The newest `Configure`: size serial, size, device px per logical px.
    pub config: Option<(u32, [f32; 2], f32)>,
    /// The newest `Demand`.
    pub demand: Option<Lod>,
}

/// Installed by the workspace. None is the canvas outside every Area.
pub struct EventFence {
    pub allows:fn(&World, Option<ItemId>, Option<ItemId>) -> bool,
    /// Track membership and policy changes when previewing named recipients.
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

    /// A row whose scope is disposed: its slot, chunk and clip go back through the Stage (G5),
    /// and nothing can act on it any more (its version moves).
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
                border_colour: crate::theme::colour(crate::theme::slot::ACCENT),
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

    /// Declares a native item and how its presentation is built. Nothing is built until the
    /// views ask for it (Live demand).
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

    /// Shows item `id` with another builder (an editor that opened another file): built, its rows
    /// are made again at once by the new builder, in the same turn, so no frame shows it empty;
    /// what it keeps for its life (C-50) stays.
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

    /// Declares an item whose component binds data that must live whether or not the item is shown
    /// (a Protein Area's query and the placements it makes, C-50): `binder` runs now, once, and
    /// what it makes in the item's kept scope lives until the item is removed; `builder` builds
    /// the rows when the views ask for them.
    pub fn add_bound_item(&mut self, id: ItemId, title: &str, builder: Builder, binder: Binder) {
        self.add_item(id, title, builder);
        binder(self, id);
    }

    /// Builds an item's presentation: a root row and whatever the builder makes, all owned by
    /// one scope (`02b` §4.2 "Live → build nodes ... bind signals, lay out, encode").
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

    /// Disposes an item's presentation (rows, bindings, chunks, demand); its settings, its text
    /// sessions with unsaved edits and its stored title stay (`05e` §11).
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

    /// The scope of what lives as long as `item` and not only while it has rows (C-50): its view
    /// state, the data binding of an Area whose cards are shown while its own box is not. Made
    /// on first use; disposed by [`World::remove_item`].
    /// Leaves item `item` out of the accessibility tree (`on`), or puts it back: an element with
    /// nothing to say — a backdrop drawn under another element that says it all.
    pub fn set_presentational(&mut self, item: ItemId, on: bool) {
        if let Some(it) = self.items.get_mut(&item)
            && it.presentational != on
        {
            it.presentational = on;
            self.items_gen += 1;
        }
    }

    /// Makes item `item` an inert copy, shown only as a picture (the store's gallery: a live
    /// miniature of each component, `World::preview_part`): left out of the accessibility tree,
    /// never given Content's focus, and its component told so ([`World::is_inert`]) so that it starts
    /// nothing — no session, device, network or saving — and needs no more than its empty look.
    /// Pointer input never reaches it: it lives in a workspace no canvas shows, and previews are
    /// never hit. Mark it before declaring it.
    pub fn set_inert(&mut self, item: ItemId) {
        self.inert.insert(item);
        self.set_presentational(item, true);
    }

    /// Whether item `item` is an inert copy ([`World::set_inert`]): a component's builder starts
    /// nothing for it.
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

    /// Closes an item (the user closed it, or its workspace went): its rows, its kept scope, the
    /// placements it owns, the subscriptions it opened ([`World::open_query`],
    /// [`World::hold_query`]) and the runs it started ([`World::run`]) go with it.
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

    /// Removes these elements for good (the delete dialog confirmed, an element closed itself):
    /// their rows and queries go, and an owner's cards' rows with it, as [`World::remove_item`]
    /// does; then `ShellRequest::Remove` goes in the same transaction, so a removal is never half
    /// done. The Stage hides the placements for good, removes an owner's cards with it, and saves
    /// the removal itself as one undo group (stage DS-36): nothing else is sent or saved here.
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

    /// Runs a Stage command as its key binding would (`ShellRequest::Command`; a button, the
    /// palette): `screen::command::DELETE_SELECTION` gathers the selection and answers with
    /// `ShellEvent::DeleteRequest`.
    pub fn stage_command(&mut self, command: u32) {
        self.shell.push(ShellRequest::Command { command });
    }

    /// The tutorial's cut-out (stage DS-41): the output that shows control `rect` of inner slot
    /// `slot` of item `anchor` (as its hit region names it, [`World::region_of`]) is dimmed except
    /// over the control, following it; `None` takes the dim away, a new target replaces the old.
    pub fn highlight(&mut self, target: Option<(ItemId, u32, [f32; 4])>) {
        self.shell.push(ShellRequest::Highlight { target });
    }

    /// Borrow a live screen panel without changing its saved placement.
    pub fn trial_hud(&mut self, owner: ItemId, panel: Option<ItemId>) {
        self.shell.push(ShellRequest::TrialHud { owner, panel });
    }

    /// Zero faces the room camera, signed steps turn in 15 degrees, None unmounts.
    pub fn mount_window(&mut self, window: lince_wire::WindowId, turn: Option<i8>) {
        self.shell.push(ShellRequest::MountWindow { window, turn });
    }

    /// Closes these program windows, as the user confirmed (the delete dialog's Delete for the
    /// windows of `ShellEvent::DeleteRequest`): each program is asked to close and may ask to
    /// save first; its window goes when it unmaps (stage DS-48).
    pub fn close_windows(&mut self, windows: Vec<lince_wire::WindowId>) {
        if !windows.is_empty() {
            self.shell.push(ShellRequest::CloseWindows { windows });
        }
    }

    /// Hides every tooltip shown, as a press does (stage DS-41): the one of the control under the
    /// pointer comes back once the pointer has left the control and returned.
    pub fn hide_tooltip(&mut self) {
        self.shell.push(ShellRequest::HideTooltip);
    }

    /// Runs `f` once at the end of every turn in which component code ran — a handler of input or of a
    /// shell event, a backend message, a worker's result, a computation, a build — before layout
    /// and publication, so what it changes goes out in the same transaction. Never at rest (a
    /// turn runs only when something arrived), and not for a turn that only took a terminal's
    /// rows or applied the Stage's bookkeeping. With no hook, a turn pays one emptiness test.
    pub fn on_turn_end(&mut self, f: TurnEndHook) {
        self.turn_end.push(f);
    }

    /// Runs `f` once on the Content thread, `delay_ns` from now, in a turn (C-109). Content's
    /// loop parks until the earliest timer, so a pending timer costs one wake when it is due and
    /// nothing before. For a change the user is meant to see happen by itself (a notice that goes
    /// after a while), never for polling or animation: what moves at the frame rate is the
    /// Stage's. Not tied to a scope: `f` finds out for itself whether what it acts on is still
    /// there, or the code that made it cancels it ([`World::cancel_timer`]).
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

    /// Cancels timer `id` if it has not run.
    pub fn cancel_timer(&mut self, id: TimerId) {
        self.timers.retain(|t| t.id != id);
    }

    /// When the earliest timer is due (`now_ns` time).
    pub fn next_timer(&self) -> Option<u64> {
        self.timers
            .iter()
            .filter(|t| t.active(&self.rt))
            .map(|t| t.due)
            .min()
    }

    /// Runs the timers due at `now`, earliest first, and says whether any ran. Content's turn
    /// calls it; a test may pass a later time to run timers early.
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

    /// Replaces an item's root layout style (its sizing on the canvas).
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

    /// A row under `parent`, owned by the current scope.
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

    /// A row with its own chunk and inner node: moving it never re-encodes it, and changing it
    /// re-encodes only it (`02c` §6.2: list items, fields, repaint boundaries).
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

    /// The Stage turns owner node `n` — one made by [`World::owner_node`], with its own chunk and
    /// inner node — at a constant rate, or stops (`None`: it rests at its own place again). The
    /// node is encoded once, as at angle 0: while it turns nothing is encoded or sent again, the
    /// Stage writes its transform when the turn would show (`PropPatch::Spin`, stage DS-94), and
    /// its hit regions turn with it. Nothing for a node that is no owner.
    pub fn spin(&mut self, n: NodeIdx, spin: Option<Spin>) {
        if let Some(o) = self.owners.get_mut(&n)
            && o.spin != spin
        {
            o.spin = spin;
            self.moved_owners.insert(n);
        }
    }

    /// The Stage eases owner node `n` — one made by [`World::owner_node`] — through a move, once
    /// (`PropPatch::Ease`, stage DS-131): the node is encoded once, as at its own place, and
    /// the Stage writes its transform and its opacity on the way; nothing is encoded or sent
    /// again. `None`: it rests at its own place, opaque. A new ease replaces the one under way;
    /// a node the Stage turns ([`World::spin`]) is not eased. Nothing for a node that is no
    /// owner.
    pub fn ease(&mut self, n: NodeIdx, ease: Option<Ease>) {
        if let Some(o) = self.owners.get_mut(&n)
            && o.ease != ease
        {
            o.ease = ease;
            self.moved_owners.insert(n);
        }
    }

    /// The inner slot of owner node `n`, for a request that names a node of the item
    /// (`AnchoredLayout::node`): 0, the item's own space, for a node that is no owner.
    pub fn inner_slot(&self, n: NodeIdx) -> u32 {
        self.owners.get(&n).map_or(0, |o| o.slot)
    }

    /// A chunk-owner row of `kind` under `parent`, before its child `before`, owned by scope
    /// `s`: a row made later than the scope that built its parent (a multi-line field's
    /// paragraph, C-131). Its parent places it; it takes no part in layout, hit testing or the
    /// accessibility tree.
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

    /// A label with fixed text (shaped once per distinct text through the word cache).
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

    /// A label whose text a computation keeps up to date (it re-runs when what it read changes).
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

    /// A label with colour spans of its own, kept up to date by a computation (syntax colours,
    /// a link, the matches of a search): it re-runs when what it read changes.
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

    /// Sets a label's text and its colour spans.
    /// The byte of label `n`'s text whose character is drawn at `point`, a point in the node's
    /// own box as a press handler gets it (`Handlers::press`); none where no character is drawn,
    /// and for a node that is not a laid-out label of proportional text. The text is laid out
    /// again for the question (`TextSys::byte_at`): ask on a press, never per frame.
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

    /// Sets the ranges of a text node shown in other faces of its family (bold, italic: C-101);
    /// `None` shows it all in its style's face.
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

    /// An editable field. Bound to a cell, its text is the cell's (through the field's text
    /// session); a change made elsewhere reaches it in the same turn.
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

    /// Only a live button with an action takes the pressed tint. Its base visual
    /// can still change (hover, selection, theme) while the pointer is down.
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

    pub(crate) fn cancel_press(&mut self) {
        self.repaint_press();
        if let Some((_, node)) = self.pressed.take() {
            self.native_event(node, crate::NativeEvent::Cancelled);
        }
    }

    /// Makes a node clickable.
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

    /// Sets a node's semantics.
    #[track_caller]
    pub fn semantics(&mut self, n: NodeIdx, s: Semantics) {
        self.rows
            .declarations
            .entry(n)
            .or_insert(std::panic::Location::caller());
        self.rows.semantics.insert(n, s);
        self.sem_dirty.insert(n);
    }

    /// The arrows of a data-bound view between the items of linked rows (`05y` §7, C13).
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

    /// [`World::set_edges`] with a colour per arrow (a relation view's colour rules).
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

    /// Replaces what item `owner` has the Stage draw around the items of a workspace
    /// ([`lince_wire::OverlayShape`]: a relation's name on its arrow, Inspection's outlines,
    /// connection lines and labels). Content knows no positions: a shape names the items it hangs
    /// on and the Stage places it every frame. `workspace` is the Stage's workspace they are drawn
    /// in; `None` is the workspace of the first item they name. The shapes' colours are Content's
    /// (a reference to the theme is resolved here). An empty list takes the owner's shapes away;
    /// an owner calls that when it is cleaned up.
    ///
    /// Nothing is drawn unless the gate of unvalidated GPU paths is open ([`World::overlay_drawn`]).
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

    /// Whether the Stage draws overlays ([`World::set_overlay`]): a component says "not available"
    /// otherwise.
    pub fn overlay_drawn(&self) -> bool {
        lince_wire::unvalidated::allows(lince_wire::unvalidated::path::OVERLAY)
    }

    /// Registers an action; returns its id.
    pub fn register_action(&mut self, f: ActionFn) -> u32 {
        self.actions.push(f);
        (self.actions.len() - 1) as u32
    }

    /// New text for a text node: measured, laid out and re-encoded this turn only if it differs.
    pub fn set_text(&mut self, n: NodeIdx, text: Arc<str>) {
        let Some(td) = self.rows.text.get_mut(&n) else {
            return;
        };
        if td.text == text {
            return;
        }
        // Streaming output can grow while someone is selecting it. Keep the
        // offsets only if the prefix through the selection is unchanged.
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

    /// New look for a node: re-encoded, laid out again only when its border's width changed (a
    /// border takes room in its box; a colour rule, `05e` §4, is never laid out).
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

    /// Node `n`'s layout style as layout and drawing use it: its padding inset by its border's
    /// width, which takes room inside its box (the box model the old interface's values were
    /// authored for: a 16 px field on a 20 px line, padding 4 and a 1 px border is 30 px tall).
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

    /// New layout style for a node: laid out again this turn. An item root that is `Fit` on an
    /// axis reports its natural size on that axis, and the Stage resizes the placement (a card
    /// as tall as its content).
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

    /// Whether the named operation may be performed now (the tutorial may forbid it).
    pub fn operation_allowed(&self, op: &str) -> bool {
        !self.ops.forbidden.contains(op)
    }

    /// `item` performed the named operation.
    pub fn report_operation(&mut self, item: ItemId, op: &str) {
        self.ops.done.push((item, op.into()));
    }

    /// The committed text of an editable field.
    pub fn field_text(&self, n: NodeIdx) -> Option<&str> {
        self.fields.get(&n).map(|f| f.field.text())
    }

    /// The committed text of an editable field and its caret (a byte offset), tracked: a
    /// computation that reads it re-runs when either changes (a completion list, a live search).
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

    /// Replaces an editable field's text (clearing it after a send, restoring a draft).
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

    /// The user changed field `n`'s text by `sp`: a field on a text session edits the session (a
    /// step of its history); a local field records the step itself (C-125).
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

    /// Undoes (`undo`) or redoes the newest step of field `n`'s own history — its session's, or
    /// its own for a local field — unless it is held: the step's edit is applied to the field as
    /// an ordinary text change, recorded as no new step (C-125).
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

    /// Holds a field's undo and redo (`held`: Ctrl+Z and Ctrl+Shift+Z do nothing, the chord still
    /// the field's) while a change of it waits (RV56), or lets them go (C-125).
    pub fn hold_field_history(&mut self, n: NodeIdx, held: bool) {
        if let Some(fs) = self.fields.get_mut(&n) {
            fs.history_held = held;
        }
    }

    /// A row now shows other data (a list row whose index holds another Record): presses aimed
    /// at what it showed before do nothing (C12.3). Moves the binding generation of `n` and of
    /// everything under it.
    pub fn rebind(&mut self, n: NodeIdx) {
        if !self.rows.is_live(n) {
            return;
        }
        self.rows.rebind(n);
        self.hit_dirty.insert(self.rows.item[n as usize]);
    }

    /// New text style for a text node.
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

    /// A field's text, caret or preedit changed: re-encode its chunk; its size may change.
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

    /// Layout moved node `c` inside its parent.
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

    /// Layout changed the size of node `n`.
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

    /// `n`, if it is a plain scroll area, measures its content again when next published.
    #[inline]
    fn scroll_extent_changed(&mut self, n: NodeIdx) {
        if n != NIL && self.rows.kind[n as usize] == NodeKind::Scroll {
            self.scroll_extents.insert(n);
        }
    }

    /// Whether a change to `n`'s box can change its item's hit map: a leaf without handlers has
    /// no region (a line of text whose width a keystroke changed), so its map stays.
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

    /// The position of `n` in the space of its chunk owner (`owner` exclusive).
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

    /// The owner whose space `n`'s box is drawn in: the owner of its parent's content.
    /// A point the Stage gave in the space of `n`'s hit region (`UiEvent::Pointer::local`) in
    /// `n`'s own box.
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

    /// Reveal a control using the bounds from this turn's layout. When several
    /// keys arrive together only the final destination needs to be visible.
    pub fn reveal_after_layout(&mut self, n: NodeIdx) {
        if self.rows.is_live(n) {
            self.pending_reveal = Some(n);
        }
    }

    /// Return to a text field and show its insertion point after layout. A click on
    /// Back can restore a long draft just as a keyboard shortcut can. Pointer presses
    /// inside the editor use `set_focus` and place the caret at the click themselves.
    pub fn focus_field(&mut self, n: NodeIdx) {
        self.set_focus(Some(n));
        if self.focus.is_some_and(|(_, field)| field == n) {
            if self.fields.get(&n).is_some_and(|fs| !fs.field.multiline) {
                self.reveal_after_layout(n);
            }
            self.reveal_caret(n);
        }
    }

    /// Moves Content's focus to `n` (or nowhere). Leaving a field ends its composition. A node
    /// in another item than the one the Stage's focus is on hands the keyboard focus over: the
    /// Stage's focus follows with the next transaction (a notification opening its thread).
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
                // On the same control the ring can disappear as well as appear.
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
        // Multiline fields reveal the caret as their rows are placed.
        if by_keyboard
            && let Some((_, n)) = new
            && self.fields.get(&n).is_none_or(|fs| !fs.field.multiline)
        {
            self.reveal_after_layout(n);
        }
        if let Some(node) = old && self.pressed.is_some_and(|p| p.1 == node) {
            self.cancel_press();
        }
        // A pointer move between ordinary buttons has no ring to remove.
        // A keyboard ring on the previous control must still be erased.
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

    /// The focused control, tracked: a computation that reads it re-runs on every focus change
    /// (a dropdown closes when the focus leaves it and its menu).
    /// Whether anything holds the Stage's keyboard — a native item or a program's window — read
    /// as a tracked value: the toolbar's "Focus" / "Unfocus" follows it.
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

    /// The Stage says whether anything holds its keyboard (`UiEvent::KeyboardHeld`).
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

    /// Runs `f` when the Stage delivers command `command` (a shared shortcut, a menu entry), in
    /// input order: what it builds is there for the keys queued behind the command (`05d` §7).
    /// Goes with the scope that registers it.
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

    /// Asks to hear, once, when an output that shows `item` at Live presents a frame: components
    /// hear [`ShellEvent::Frame`] (`ShellRequest::FrameRequest`, stage DS-34). A second request
    /// before the answer is the same request. Nothing is asked while no output shows the item.
    pub fn request_frame(&mut self, item: ItemId) {
        self.shell.push(ShellRequest::FrameRequest { item });
    }

    /// Ask for the presentation time of this turn, only on an actual
    /// presented frame. If several writes coalesce, the latest stamp wins.
    pub fn watch_presentation(&mut self, item: ItemId, stamp: u64) {
        self.shell.push(ShellRequest::WatchPresentation { item, stamp });
    }

    /// Runs `f` for every shell event (a dismissed popup, a tooltip, the edit mode). Goes with
    /// the scope that registers it.
    pub fn on_shell(&mut self, f: ShellFn) {
        let id = self.next_handler;
        self.next_handler += 1;
        self.shell_listeners.push((id, f));
        self.on_cleanup(move |w| w.shell_listeners.retain(|(i, _)| *i != id));
    }

    /// Delivers a command to its handlers.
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

    /// Delivers a shell event to the listeners.
    pub fn shell_event(&mut self, ev: &ShellEvent) {
        let ls: Vec<ShellFn> = self
            .shell_listeners
            .iter()
            .map(|(_, f)| f.clone())
            .collect();
        for f in ls {
            f(self, ev);
        }
    }

    /// An element keeps the output's usable rectangle or the whole output as its box, in `layer`
    /// (`vocab::layer`), with a `Configure` on every change.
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

    /// When an element is shown: always, exactly in edit mode, or shown or hidden by request.
    pub fn set_visible(&mut self, item: ItemId, visible: lince_wire::screen::Visible) {
        self.shell.push(ShellRequest::Visible { item, visible });
    }

    /// Shown while the pointer is over `trigger` or the item, hidden `hide_ms` after it leaves
    /// (the corner toolbar).
    pub fn reveal(&mut self, item: ItemId, trigger: ItemId, hide_ms: u32) {
        self.shell.push(ShellRequest::Reveal {
            item,
            trigger,
            hide_ms,
        });
    }

    /// Opens item `popup` (`size` logical px) against control `anchor`, on `side`, in `layer`;
    /// the Stage keeps it there while the control moves. False if the control is gone.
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

    /// A point within an already displayed anchor keeps a menu next to the
    /// pointer even when the text under it is taller than the viewport.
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

    /// Initial focus can open a popup while the anchor still has a zero box.
    /// Resolve both its space and its bounds after layout without changing request order.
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

    /// Whether `item` is built as soon as a view asks for it (`on`), with no promotion dwell:
    /// for an element that must be live whenever it is shown (a toolbar shown by a reveal, a
    /// dialog). Elements Content declares, pins, covers, fills or opens as popups are already.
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

    /// Edit mode on or off; every component hears `ShellEvent::Mode` when the Stage confirms.
    pub fn set_edit_mode(&mut self, on: bool) {
        self.shell.push(ShellRequest::SetEditMode(on));
    }

    /// Hides a shown item and gives the keyboard focus back to what had it before.
    pub fn dismiss(&mut self, item: ItemId) {
        self.shell.push(ShellRequest::Dismiss { item });
    }

    /// A modal item (a dialog, Overview) takes the keys while `on`.
    pub fn modal(&mut self, item: ItemId, on: bool) {
        self.modals.retain(|&m| m != item);
        if on {
            self.modals.push(item);
        }
        self.shell.push(ShellRequest::Modal { item, on });
    }

    /// While `on`, `Tab` past the item's last control (and `Shift+Tab` past its first) wraps
    /// inside it instead of moving the keyboard to the next element (C-115): a panel that holds
    /// the keyboard until Escape, as a popup does — the keys still go where the Stage's focus is,
    /// and nothing else is held, unlike [`World::modal`].
    pub fn keep_tab(&mut self, item: ItemId, on: bool) {
        self.tab_kept.retain(|&i| i != item);
        if on {
            self.tab_kept.push(item);
        }
    }

    /// The item takes every key first while `on` (the shortcut editor).
    pub fn capture_keys(&mut self, item: ItemId, on: bool) {
        self.shell.push(ShellRequest::CaptureKeys { item, on });
    }

    /// A fresh item id from the blocks the Stage granted (the oldest first), so a component can declare
    /// a popup or a toast with no round trip ([`World::declare`]); `None` until the Stage grants
    /// a block, or when every granted id is used (the Stage grants more when half are left).
    /// Keep a closed popup's id for the next popup: rows are not recycled.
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

    /// The Stage granted item ids (`UiEvent::ItemBlock`).
    pub(crate) fn grant_items(&mut self, first: ItemId, count: u32) {
        self.item_blocks.push_back((first, count, 0));
    }

    /// Declares an element Content places itself, with no round trip (an id from
    /// [`World::alloc_item`]): its placement is made in `workspace`, centred at `pose`, `size`
    /// logical px, in `layer` (0: the canvas), shown; it is laid out for `size` at once. Its rows
    /// are built when the views ask for them, or at once with `build_item` (a palette that must
    /// take the next key). Declaring an id again places the same element anew.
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

    /// [`World::declare`] in the workspace element `beside` is in, so an element filling the output
    /// shows over the output that shows `beside` (a question about it); in `at.workspace` when the
    /// Stage has no placement for `beside`. Content need not know where `beside` is.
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

    /// Content's side of a declared element: an item laid out for `size`, built on request.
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

    /// Pins an element to the screen (`Some`: drawn in the screen layer of the output that shows
    /// its workspace, placed by the pin, not scaled by the canvas) or puts it back on the canvas.
    /// Applied, not saved: the element's own UI saves the scene's pin.
    pub fn pin(&mut self, item: ItemId, pin: Option<lince_wire::screen::ScreenPin>) {
        if pin.is_some() {
            self.immediate.insert(item);
        }
        self.shell.push(ShellRequest::Pin { item, pin });
    }

    /// Places element `item` against program window `window` (stage DS-74): the point at
    /// fraction `anchor` of the element's box sits at fraction `anchor` of the window's box as
    /// the window shows, plus `offset` logical px (`[0.5, 0]` and `[0, -h / 2]` centre an element
    /// `h` tall on the window's top edge), kept inside the output, at the element's own size, in
    /// the screen layer of the output that shows the window. It follows the window and hides
    /// with it; when the window unmaps (or is not mapped) the Stage hides the element and components
    /// hear `ShellEvent::PopupDismissed` for it. A pin, a fill or a popup replaces it; nothing is
    /// saved. Make the element shown before pinning it, so a window already gone hides it.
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

    /// Makes element `item` the tab strip of compact group `group` (`ShellEvent::TileGroup`): the
    /// Stage keeps it in a band `height` logical px tall at the top of the group's tile and hides
    /// it for good when the group ends (components hear `ShellEvent::PopupDismissed` for it). It is
    /// built as soon as it is asked for: a strip is pressed the moment it shows (stage DS-87).
    pub fn tab_strip(&mut self, item: ItemId, group: u32, height: f32) {
        self.immediate.insert(item);
        self.shell.push(ShellRequest::TabStrip {
            item,
            group,
            height,
        });
    }

    /// Shows an element or a program window and gives it the keyboard, as choosing it in the
    /// switcher does (a tab, a switcher's row, a window list; stage DS-89).
    pub fn activate(&mut self, target: lince_wire::Placed) {
        self.shell.push(ShellRequest::Activate { target });
    }

    /// The selection becomes `items` (an element a component just made, as the old Areas tab's "Add
    /// square" selected its Area).
    pub fn select(&mut self, items: Vec<ItemId>) {
        self.shell.push(ShellRequest::Select { items });
    }

    /// Follows element `item`'s placement (`None`: none): components hear `ShellEvent::Subject` at once
    /// and whenever its flags or its group change (Item controls, the item action bar).
    pub fn follow_subject(&mut self, item: Option<ItemId>) {
        self.shell.push(ShellRequest::Subject { item });
    }

    /// Joins tiles into one compact group: each of `members` that is a tile of `into`'s
    /// workspace leaves its tile and joins `into`'s, in the order given, as one saved action;
    /// what is not such a tile is skipped (a tab strip's "Add compact members"; stage DS-87).
    pub fn join_tile(&mut self, members: Vec<lince_wire::Placed>, into: lince_wire::Placed) {
        self.shell.push(ShellRequest::JoinTile { members, into });
    }

    /// The element's box fills the usable rectangle or the whole output (`None`: its own box).
    pub fn fill(&mut self, item: ItemId, fill: Option<lince_wire::screen::CoverRect>) {
        if fill.is_some() {
            self.immediate.insert(item);
        }
        self.shell.push(ShellRequest::Fill { item, fill });
    }

    /// Shows element `tip` (`size` logical px) as the tooltip of control `control`: the Stage puts
    /// it in the screen's tooltip layer, centred above the control and following it, and hides it
    /// on a press, when the pointer leaves the control, and after 10 s unless `anchored`. The tip
    /// takes no pointer (give it `BodyHit::None` and no handlers). False if the control is gone.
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

    /// Whether the tooltip setting is on (tracked): the help of ordinary controls shows through an
    /// info mark beside them only while it is (TT4–TT8); off by default and never saved.
    pub fn tooltip_setting(&mut self) -> bool {
        let s = self.tooltip_sig();
        self.get(s)
    }

    pub fn set_tooltip_setting(&mut self, on: bool) {
        let s = self.tooltip_sig();
        self.set(s, on);
    }

    /// The local time zone's offset from UTC at instant `ms` (ms since 1970), in seconds east of
    /// UTC: what a clock time is shown in. Tracked: a computation that reads it runs again when
    /// the Program gives the zone again ([`World::set_local_time`]). 0 (UTC) until it gives one.
    pub fn local_offset_s(&mut self, ms: i64) -> i32 {
        let s = self.local_sig();
        let _ = self.get(s);
        self.local_offsets.as_ref().map_or(0, |f| f(ms))
    }

    /// Instant `ms` (ms since 1970) moved by the local offset at it: its UTC fields (day, hour,
    /// minute) are the local wall clock's. Tracked, as [`World::local_offset_s`].
    pub fn local_ms(&mut self, ms: i64) -> i64 {
        ms.saturating_add(i64::from(self.local_offset_s(ms)) * 1000)
    }

    /// The Program's local time zone: at start, and again whenever it may have changed (the
    /// device's zone set anew, a daylight saving change), so what shows a clock time follows.
    pub fn set_local_time(&mut self, offsets: LocalOffsets) {
        self.local_offsets = Some(offsets);
        let s = self.local_sig();
        let v = self.peek(s).unwrap_or(0);
        self.set(s, v.wrapping_add(1));
    }

    /// Check for a zone change only while a computation depends on local time.
    /// A check that came due with no readers runs when a reader returns.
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

    /// Puts `text` on the clipboard: the Stage offers it to every program as the selection.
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

    /// Asks the Stage for the clipboard's text, ordered after the input being handled; it arrives
    /// at the focused field, or at the focused node's text handler (`Handlers::text`), line breaks
    /// and all.
    pub fn paste(&mut self, item: ItemId) {
        self.shell.push(ShellRequest::Paste {
            item,
            seq: self.input_seq,
            mimes: Vec::new(),
        });
    }

    /// Offer encoded bytes under their MIME type using the same selection protocol as text.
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

    /// Asks for the clipboard's content for control `n` (a "Paste image" button): the first of
    /// `mimes` (in preference order) the clipboard offers, read by the Stage; then `then` runs with
    /// its type and bytes — or with an empty type and no bytes when the clipboard offers none of
    /// them ("Clipboard unavailable."). Nothing runs if the control is gone meanwhile (C-127).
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
        self.ask_paste(n, mimes, Some(Box::new(then)));
    }

    /// Field `n` takes pasted data of `mimes` besides text (a composer's picture): Ctrl+V asks the
    /// clipboard for these types first, then text; data of one of them goes to `f`, text into the
    /// field as before (C-127).
    pub fn on_paste(
        &mut self,
        n: NodeIdx,
        mimes: &[&str],
        f: impl Fn(&mut World, NodeIdx, &str, Arc<[u8]>) + 'static,
    ) {
        let mimes: Arc<[Arc<str>]> = mimes.iter().map(|m| Arc::from(*m)).collect();
        self.rows.handlers.entry(n).or_default().paste = Some((mimes, Rc::new(f)));
    }

    /// Ctrl+V in field `n`: the clipboard as the field's own types, then as text (C-127).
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
        self.ask_paste(n, mimes, None);
    }

    fn ask_paste(&mut self, n: NodeIdx, mimes: Arc<[Arc<str>]>, then: Option<PasteFn>) {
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
        self.shell.push(ShellRequest::Paste {
            item,
            seq,
            mimes: wanted,
        });
    }

    /// The types paste `seq` asked for, in preference order (the Stage double; the wire's when
    /// `ShellRequest::Paste` carries them).
    pub fn paste_mimes(&self, seq: lince_wire::InputSeq) -> Option<Arc<[Arc<str>]>> {
        self.pastes.get(&seq).map(|p| p.mimes.clone())
    }

    /// The answer to a paste (`UiEvent::Paste`): to whatever asked, by the input that asked —
    /// `paste_as`'s function, or the field (its text, or its own types' handler). `false` when no
    /// paste of this input is known (the caller's text path takes it).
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
        // The field might have closed or become read-only while the
        // clipboard request was outstanding.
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

    /// Moves the camera of the canvas element `item` is on (its workspace's canvas, or the canvas
    /// under the screen it is pinned to): recentre, zoom, reset, bring the elements here.
    pub fn camera(&mut self, item: ItemId, op: lince_wire::screen::CameraOp) {
        self.shell.push(ShellRequest::Camera { item, op });
    }

    /// The element's stacking layer (`vocab::layer` holds the usual values).
    pub fn set_layer(&mut self, item: ItemId, layer: u8) {
        self.shell.push(ShellRequest::Layer { item, layer });
    }

    /// Item-local logical layout and the portion inside every ancestor clip.
    /// Uses the last known scroll positions. This does not measure the final
    /// composited pixels, rounded corners or occlusion by other placements.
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
                // Match encode::node_clip, which clips both axes together.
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

    /// Where control `n` is as its hit region names it: its item, the inner slot its box lives
    /// in (0: the item's own space) and the box in that slot's space.
    pub fn region_of(&self, n: NodeIdx) -> Option<(ItemId, u32, [f32; 4])> {
        if !self.rows.is_live(n) {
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

    /// Paints a node's box otherwise than with its visual's fill (the colour picker's square and
    /// hue strip); `Paint::Solid` goes back to the fill.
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

    /// Draws `strokes` over node `n`'s box, after its fill and before its children: straight
    /// segments in the node's own box space (a dial's track, its bands and ticks, a clock's hand;
    /// `05ab` §1 "a custom drawing node"). Replacing them repaints the chunk that draws the node;
    /// an empty list removes them. Strokes take no input: a press handler finds what is under its
    /// point.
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

    /// Focusable nodes of an item, in tree order (Tab order, `02e` §10.2 "Focus"); while the
    /// tutorial's gate holds, only those it allows (TU26: the rest leave the Tab order).
    pub fn focus_order(&self, item: ItemId) -> Vec<NodeIdx> {
        let Some(root) = self.items.get(&item).map(|i| i.root).filter(|r| *r != NIL) else {
            return Vec::new();
        };
        self.focus_order_under(root)
    }

    // Check the authored constraint, not the last measured size. A new
    // editor can receive focus before its first layout. A zero-size anchor
    // can still have visible children outside it unless it clips them.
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

    // Restoring focus can precede the same turn's re-enable effect. A
    // disabled target still cannot act, even if it has just regained focus.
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

    /// Keyboard targets in a subtree, for example the first result of a search.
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

    /// Text of a text, field or the first text below a node: the accessible name of controls
    /// without a static one.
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

    /// The stored title of the items showing `record` changed (`05f` §11): their summary
    /// chunks are rebuilt only if the revision is newer.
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

    /// The draft of a session has loaded: fields bound to it apply their held input (R19).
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

    /// Tracks the Stage's answers to placements: a computation that reads it re-runs when items
    /// are spawned or Areas named.
    /// What an Area of Influence is doing (`05z` §6, R22), tracked: a computation that reads it
    /// re-runs when Dynamics suspends or pauses the Area, or the user resumes it.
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

    /// The Dynamics Area that the Stage made for Area `key` of `owner`, once named.
    pub fn area_id(&self, owner: ItemId, key: u32) -> Option<lince_wire::dynamics::AreaId> {
        self.placed
            .get(&owner)
            .and_then(|o| o.areas.get(&key))
            .map(|a| a.1)
    }

    /// Dynamics suspended or paused an Area, or it is active again.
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

    /// The user resumes a suspended or paused Area: its rules apply again.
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

    /// Registers shared state of type `T` (one per type): what a component's model is to code that has
    /// only the World, such as work posted from another thread ([`World::poster`]).
    pub fn set_ext<T: 'static>(&mut self, v: Rc<T>) {
        self.exts.insert(std::any::TypeId::of::<T>(), v);
    }

    /// The shared state of type `T`, if registered.
    pub fn ext<T: 'static>(&self) -> Option<Rc<T>> {
        self.exts
            .get(&std::any::TypeId::of::<T>())
            .cloned()
            .and_then(|v| v.downcast::<T>().ok())
    }

    /// The size the Stage gave item `item` (its placement's box, logical px): a tracked read, so a
    /// computation that reads it runs again when the item is resized (a composition's own Area).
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

    /// Current detail and display scale, tracked for features with a distance policy.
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

    /// A template instance.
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
