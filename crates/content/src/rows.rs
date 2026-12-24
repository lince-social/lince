//! Components as rows (`02b` §4.1 "Nodes", `05e` §2).
//!
//! A node is not an object: it is a row in a set of columns. Hot columns are dense vectors
//! indexed by [`NodeIdx`]; data only some nodes have (text, an editor, a scroll container, a
//! virtual list, handlers, semantics) lives in sparse side tables keyed by the index. A node's
//! version (`ver`) changes when its slot is freed and when it is rebound to another row of
//! data; hit regions carry it as the binding generation (C12.3).

use crate::style::{LayoutStyleId, TextStyleId, VisualId};
use lince_wire::gpu::NONE;
use lince_wire::{CursorShape, ItemId};
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// Index of a row in the node table.
pub type NodeIdx = u32;
/// "No node".
pub const NIL: NodeIdx = u32::MAX;

/// What a node is (`02b` §4.1, with the tuned design's real nodes for templates).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NodeKind {
    #[default]
    Box,
    /// A label or paragraph.
    Text,
    /// An editable text field.
    Editable,
    /// A scroll container: its content node is a Stage-owned scroll node.
    Scroll,
    /// A virtualising list: only rows near the viewport exist.
    List,
    /// A paragraph of a multi-line field: its glyphs, drawn from the field's layout of it
    /// (`field_rows`, C-131).
    Para,
}

/// Change propagation bits (`02a` §3.1).
pub mod dirty {
    /// Children list changed.
    pub const STRUCT: u8 = 1;
    /// Intrinsic size may have changed.
    pub const MEASURE: u8 = 2;
    /// Position inside the parent may have changed.
    pub const PLACE: u8 = 4;
    /// Prims must be re-encoded.
    pub const PAINT: u8 = 8;
    /// Accessible name, value or state changed.
    pub const SEMANTIC: u8 = 16;
    /// Some descendant has a bit (for traversal).
    pub const CHILD: u8 = 32;
    /// Hit geometry or handlers changed.
    pub const HIT: u8 = 64;
}

/// A node's box, relative to its parent's border box, in logical px.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct LayoutBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Layout caches (`02c` §6.1 `MeasureCache`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct MeasureCache {
    pub nat_w: f32,
    pub nat_w_ok: bool,
    /// Height measured for width `h_for_w`.
    pub nat_h: f32,
    pub h_for_w: f32,
    pub nat_h_ok: bool,
}

/// Where the text of a text node comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum TextSource {
    /// Fixed text (template labels: shaped once per template).
    Static(Arc<str>),
    /// Set by a binding.
    Bound,
}

/// Side data of a `Text` node.
#[derive(Clone, Debug)]
pub struct TextData {
    pub text: Arc<str>,
    pub style: TextStyleId,
    pub source: TextSource,
    /// Laid-out text at the current wrap width; `None` until measured.
    pub layout: Option<Arc<crate::text::TextLayout>>,
    /// Bumped on every text change.
    pub version: u32,
    /// Colour spans over the text (none: all in the style's colour).
    pub spans: Option<crate::text::Spans>,
    /// Ranges in other faces of the family: bold, italic (C-101).
    pub faces: Option<crate::text::Faces>,
    /// Laid out on a grid of monospace cells (a code view's line, a terminal's row).
    pub mono: Option<crate::text::Mono>,
}

/// A built-in component's action.
pub type ActionClosure = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx)>;

/// What a press, click or key on a node does.
#[derive(Clone)]
pub enum Action {
    /// A registered action with two arguments (templates, compositions).
    Id(u32, [u32; 2]),
    /// A closure (built-in components).
    Fn(ActionClosure),
}

impl std::fmt::Debug for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Action::Id(id, a) => write!(f, "Action::Id({id}, {a:?})"),
            Action::Fn(_) => write!(f, "Action::Fn"),
        }
    }
}

/// A key on a focused node: (keysym, repeat) → whether it was used.
pub type KeyHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, u32, bool) -> bool>;
/// What a node does with the wheel: (world, node, steps along x and y).
pub type WheelHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, [f32; 2])>;
/// A key with its modifiers while the node has focus: (world, node, keysym, mods, repeat);
/// `true` when it used the key. Tried before [`Handlers::key`].
pub type KeyModsHandler =
    std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, u32, lince_wire::Mods, bool) -> bool>;

/// A press on a node, with the point in the node's own box (logical px), the click count and the
/// modifiers: (world, node, point, clicks, mods). A code view puts its caret there.
pub type PressHandler =
    std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, [f32; 2], u8, lince_wire::Mods)>;
/// A value control dragged by the Stage (`hit_flags::VALUE`): (world, node, fraction of the track
/// along x and y, phase). `Begin` at the press (the value jumps to the pointer), `Move` at most
/// once per Stage turn, `End` at the release.
pub type ValueHandler =
    std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, [f32; 2], lince_wire::ValuePhase)>;

/// How a value control's track maps the pointer (`lince_wire::ValueTrack`): the axes it follows,
/// its steps, and the thumb the Stage moves during a drag, an owner node (its own transform)
/// inside the track. The thumb travels the track's padding box: at fraction 0 its near edge
/// touches the start, at 1 its far edge the end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ValueSpec {
    pub axes: [bool; 2],
    /// Steps of each axis (0: continuous).
    pub steps: [u32; 2],
    pub thumb: Option<NodeIdx>,
}

/// Typed text while a node has focus: what the Stage's keymap and input method made of the keys
/// (dead keys and compose done there; no control characters), and pasted text (line breaks and
/// tabs included). `true` when it used the text.
pub type TextHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, &str) -> bool>;

/// The pointer entered (`true`) or left (`false`) the node's region (`hit_flags::HOVER`).
pub type HoverHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, bool)>;
pub type ContextHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, Option<[f32; 2]>)>;

/// Pasted data a field takes besides text (a composer's picture): the types it asks the
/// clipboard for, in preference order, and what it does with the data of one of them, given its
/// type (C-127).
pub type PasteHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, &str, Arc<[u8]>)>;

/// Handlers of a node: what its hit region does.
#[derive(Clone, Default)]
pub struct Handlers {
    pub selectable: Option<NodeIdx>,
    pub selected: Option<std::ops::Range<usize>>,
    pub click: Option<Action>,
    pub focusable: bool,
    pub drag: bool,
    pub cursor: CursorShape,
    /// Keys while the node has focus, before the defaults (Tab, Enter, Space, Escape).
    pub key: Option<KeyHandler>,
    /// A key released while this node owns keyboard focus.
    #[expect(
        clippy::type_complexity,
        reason = "a host's callback, spelled where it is installed"
    )]
    pub key_release: Option<std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, u32)>>,
    /// The wheel over the node, in wheel steps (x, y): its region asks the Stage for wheels.
    pub wheel: Option<WheelHandler>,
    /// Keys with their modifiers (Shift+Tab inside a dialog), before `key`.
    pub key_mods: Option<KeyModsHandler>,
    /// A tooltip the Stage shows for the region after a hover or a keyboard focus.
    pub tooltip: Option<Arc<str>>,
    /// A context menu for this node and its descendants. The callback receives
    /// the hit node and the position within it, or no position for a keyboard request.
    pub context: Option<ContextHandler>,
    /// A press with its point (a code view's caret).
    pub press: Option<PressHandler>,
    /// Typed text and input-method commits while the node has focus, after `key_mods` and `key`
    /// declined the key.
    pub text: Option<TextHandler>,
    /// A value control: its track (axes, steps, thumb) and what a drag does.
    pub value: Option<(ValueSpec, ValueHandler)>,
    /// Its tooltip never times out (the canvas corner toolbars, TT13).
    pub tooltip_anchored: bool,
    /// The element's body in edit mode only (stage DS-38): its region carries
    /// `hit_flags::EDIT_BODY`. In edit mode a press there selects and moves the element; outside
    /// edit mode the pointer passes through. Use it for the frame beneath a toolbar's or a
    /// panel's controls.
    pub edit_body: bool,
    /// A confirm control of the interface's file picker (stage DS-42); the Stage honours it on
    /// an open picker only. Published as `hit_flags::PICK` only while the node's item is a picker
    /// with an open session (`World::pick_file`): no other element, no composition, carries it.
    pub pick: bool,
    /// What the control is dragged out of the canvas as, built when a press on it has travelled
    /// 5 px (`World::drag_out`, stage DS-43).
    pub drag_out: Option<crate::drag::DragOutFn>,
    /// Where its drag out ended.
    pub drag_end: Option<crate::drag::DragEndFn>,
    /// What a drag of the control onto a live preview moves and shows, built when a press on it
    /// has travelled 5 px (`World::preview_drag`, stage DS-81).
    pub preview_drag: Option<crate::drag::PreviewDragFn>,
    /// Where that drag is, and its end.
    pub preview_hear: Option<crate::drag::PreviewHearFn>,
    /// The control only navigates — the camera, a zoom, opening edit mode or one of its tabs,
    /// following a link (`World::set_navigates`): its region carries `hit_flags::NAVIGATE`, so it
    /// stays usable on any element while the tutorial's gate holds (TU26, stage DS-52).
    pub navigates: bool,
    /// Clicks here act on the selected objects, even on a canvas placement.
    pub keep_selection: bool,
    /// Keep the keyboard on the owning field when pressing a non-focusable
    /// control in a separate item, such as its completion list.
    pub keep_focus: bool,
    /// The pointer entering and leaving the region (`World::on_hover`): it carries
    /// `hit_flags::HOVER`, and the Stage says when the hovered region changes, never per motion.
    pub hover: Option<HoverHandler>,
    /// Ctrl+V in the field asks the clipboard for these types first, then text; data of one of
    /// them goes to the handler, text into the field (`World::on_paste`, C-127).
    pub paste: Option<(Arc<[Arc<str>]>, PasteHandler)>,
    /// What hears a press held on the control: its start, the pointer's travel, its end
    /// (`World::on_held`).
    pub held: Option<crate::held::HeldFn>,
    /// The focus ring shows whenever the control has the focus, not only when the keyboard
    /// brought it (the old Overview's buttons).
    pub focus_ring: bool,
    /// How far outside the control its focus ring is drawn, when not the World's
    /// (`World::focus_ring_offset`): the old Square's 4 px.
    pub ring_offset: Option<f32>,
}

impl std::fmt::Debug for Handlers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handlers")
            .field("click", &self.click)
            .field("focusable", &self.focusable)
            .field("key", &self.key.is_some())
            .finish_non_exhaustive()
    }
}

/// Accessible role (`02f` §16.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Role {
    #[default]
    Group,
    Label,
    Button,
    TextInput,
    CheckBox,
    List,
    ListItem,
    Window,
    /// A picture; its name is the alternative text.
    Image,
    /// A value along a range (`Semantics::range`, `value` as its text).
    Slider,
    /// A field or button that opens a list of choices (`Semantics::expanded`).
    ComboBox,
    /// A dialog (`Semantics::modal`).
    Dialog,
    TabList,
    /// A tab of a tab list (`Semantics::selected`).
    Tab,
}

/// Semantics of a node (`02f` §16.1 `Semantics`).
#[derive(Clone, Debug, Default)]
pub struct Semantics {
    pub role: Role,
    /// Static name; when `None` and the node (or its first text descendant) has text, the text
    /// is the name.
    pub name: Option<Arc<str>>,
    pub checked: Option<bool>,
    pub disabled: bool,
    pub secret: bool,
    /// Position in set and set size (virtual lists, X3).
    pub set: Option<(u32, u32)>,
    /// Changes are announced to assistive technology (a status line, a toast).
    pub live: Option<Live>,
    /// A combo box or a disclosure: whether its list is open.
    pub expanded: Option<bool>,
    /// A tab, an option: whether it is the selected one.
    pub selected: Option<bool>,
    /// The value of a control that is not a text field (a slider's text, a combo box's choice);
    /// `Wait::Value` reads it.
    pub value: Option<Arc<str>>,
    /// A slider's value, minimum, maximum and step.
    pub range: Option<[f64; 4]>,
    /// A dialog that keeps input to itself while open.
    pub modal: bool,
}

/// How a changing node is announced (`02f` §16.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Live {
    /// When the user is idle (a status line, a toast).
    Polite,
    /// At once (an error that needs attention now).
    Assertive,
}

/// The node table.
#[derive(Default)]
pub struct Rows {
    pub parent: Vec<NodeIdx>,
    pub first: Vec<NodeIdx>,
    pub last: Vec<NodeIdx>,
    pub next: Vec<NodeIdx>,
    pub prev: Vec<NodeIdx>,
    pub kind: Vec<NodeKind>,
    pub lstyle: Vec<LayoutStyleId>,
    pub vstyle: Vec<VisualId>,
    pub dirty: Vec<u8>,
    pub lbox: Vec<LayoutBox>,
    pub cache: Vec<MeasureCache>,
    pub item: Vec<ItemId>,
    pub ver: Vec<u32>,
    /// Inner slot when the node is a paint boundary (owns a chunk and a transform node). A
    /// scroll container's inner slot is its Stage-owned content node.
    pub inner: Vec<u32>,
    /// The paint boundary whose chunk draws this node.
    pub boundary: Vec<NodeIdx>,
    /// Clip slot when the node clips its descendants.
    pub clip: Vec<u32>,
    pub live: Vec<bool>,
    free: Vec<NodeIdx>,
    count: usize,
    /// Rows freed since the start: a reader that keeps rows (the accessibility tree) sweeps
    /// for gone rows only when this moved, not every turn.
    pub frees: u64,
    pub text: FxHashMap<NodeIdx, TextData>,
    pub handlers: FxHashMap<NodeIdx, Handlers>,
    /// Original declaration and optional owner-supplied part key. Removed
    /// with the row. No runtime index is exported as a durable identity.
    pub declarations: FxHashMap<NodeIdx, &'static std::panic::Location<'static>>,
    pub part_keys: FxHashMap<NodeIdx, Arc<str>>,
    pub semantics: FxHashMap<NodeIdx, Semantics>,
    /// Template instance a node is the root of.
    pub instance: FxHashMap<NodeIdx, u32>,
}

impl Rows {
    pub fn new() -> Self {
        Self::default()
    }

    /// Live rows.
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn is_live(&self, n: NodeIdx) -> bool {
        self.live.get(n as usize).copied().unwrap_or(false)
    }

    /// A new detached row.
    pub fn alloc(
        &mut self,
        kind: NodeKind,
        item: ItemId,
        lstyle: LayoutStyleId,
        vstyle: VisualId,
    ) -> NodeIdx {
        self.count += 1;
        if let Some(n) = self.free.pop() {
            let i = n as usize;
            self.parent[i] = NIL;
            self.first[i] = NIL;
            self.last[i] = NIL;
            self.next[i] = NIL;
            self.prev[i] = NIL;
            self.kind[i] = kind;
            self.lstyle[i] = lstyle;
            self.vstyle[i] = vstyle;
            self.dirty[i] = dirty::MEASURE | dirty::PAINT | dirty::SEMANTIC | dirty::HIT;
            self.lbox[i] = LayoutBox::default();
            self.cache[i] = MeasureCache::default();
            self.item[i] = item;
            self.inner[i] = NONE;
            self.boundary[i] = n;
            self.clip[i] = NONE;
            self.live[i] = true;
            return n;
        }
        let n = self.parent.len() as NodeIdx;
        self.parent.push(NIL);
        self.first.push(NIL);
        self.last.push(NIL);
        self.next.push(NIL);
        self.prev.push(NIL);
        self.kind.push(kind);
        self.lstyle.push(lstyle);
        self.vstyle.push(vstyle);
        self.dirty
            .push(dirty::MEASURE | dirty::PAINT | dirty::SEMANTIC | dirty::HIT);
        self.lbox.push(LayoutBox::default());
        self.cache.push(MeasureCache::default());
        self.item.push(item);
        self.ver.push(0);
        self.inner.push(NONE);
        self.boundary.push(n);
        self.clip.push(NONE);
        self.live.push(true);
        n
    }

    /// The boundary that draws the children of `n`: `n` itself when it has its own chunk or is
    /// a scroll container, else the one that draws `n`.
    pub fn content_boundary(&self, n: NodeIdx) -> NodeIdx {
        let i = n as usize;
        if self.inner[i] != NONE || matches!(self.kind[i], NodeKind::Scroll | NodeKind::List) {
            n
        } else {
            self.boundary[i]
        }
    }

    /// Appends `child` as the last child of `parent`.
    pub fn append(&mut self, parent: NodeIdx, child: NodeIdx) {
        let (p, c) = (parent as usize, child as usize);
        if self.inner[c] == NONE || matches!(self.kind[c], NodeKind::Scroll | NodeKind::List) {
            self.boundary[c] = self.content_boundary(parent);
        }
        self.parent[c] = parent;
        self.prev[c] = self.last[p];
        self.next[c] = NIL;
        if self.last[p] != NIL {
            let l = self.last[p] as usize;
            self.next[l] = child;
        } else {
            self.first[p] = child;
        }
        self.last[p] = child;
        self.dirty[p] |= dirty::STRUCT;
    }

    /// Inserts `child` among `parent`'s children just before `before` (when `before` is not a
    /// child of `parent`: at the end).
    pub fn insert_before(&mut self, parent: NodeIdx, child: NodeIdx, before: NodeIdx) {
        if before == NIL || self.parent.get(before as usize).copied() != Some(parent) {
            return self.append(parent, child);
        }
        let (p, c, b) = (parent as usize, child as usize, before as usize);
        if self.inner[c] == NONE || matches!(self.kind[c], NodeKind::Scroll | NodeKind::List) {
            self.boundary[c] = self.content_boundary(parent);
        }
        let prev = self.prev[b];
        self.parent[c] = parent;
        self.prev[c] = prev;
        self.next[c] = before;
        self.prev[b] = child;
        if prev != NIL {
            self.next[prev as usize] = child;
        } else {
            self.first[p] = child;
        }
        self.dirty[p] |= dirty::STRUCT;
    }

    /// Detaches `n` from its parent.
    pub fn detach(&mut self, n: NodeIdx) {
        let i = n as usize;
        let p = self.parent[i];
        if p == NIL {
            return;
        }
        let (pr, nx) = (self.prev[i], self.next[i]);
        if pr != NIL {
            self.next[pr as usize] = nx;
        } else {
            self.first[p as usize] = nx;
        }
        if nx != NIL {
            self.prev[nx as usize] = pr;
        } else {
            self.last[p as usize] = pr;
        }
        self.parent[i] = NIL;
        self.prev[i] = NIL;
        self.next[i] = NIL;
        self.dirty[p as usize] |= dirty::STRUCT;
    }

    /// Frees a row: detaches it, bumps its version (old hit regions stop matching) and drops
    /// its side data. Children must have been freed or detached already.
    pub fn free_node(&mut self, n: NodeIdx) {
        if !self.is_live(n) {
            return;
        }
        self.detach(n);
        let i = n as usize;
        let mut c = self.first[i];
        while c != NIL {
            let nx = self.next[c as usize];
            self.parent[c as usize] = NIL;
            self.prev[c as usize] = NIL;
            self.next[c as usize] = NIL;
            c = nx;
        }
        self.first[i] = NIL;
        self.last[i] = NIL;
        self.live[i] = false;
        self.ver[i] = self.ver[i].wrapping_add(1);
        self.text.remove(&n);
        self.handlers.remove(&n);
        self.declarations.remove(&n);
        self.part_keys.remove(&n);
        self.semantics.remove(&n);
        self.instance.remove(&n);
        self.free.push(n);
        self.count -= 1;
        self.frees += 1;
    }

    /// Children of `n`, in order.
    pub fn children(&self, n: NodeIdx) -> Children<'_> {
        Children {
            rows: self,
            cur: self.first[n as usize],
        }
    }

    /// Sets bits on `n` and `CHILD` on every ancestor.
    pub fn mark(&mut self, n: NodeIdx, bits: u8) {
        if !self.is_live(n) {
            return;
        }
        self.dirty[n as usize] |= bits;
        let mut p = self.parent[n as usize];
        while p != NIL && self.dirty[p as usize] & dirty::CHILD == 0 {
            self.dirty[p as usize] |= dirty::CHILD;
            p = self.parent[p as usize];
        }
    }

    /// The item root above `n`.
    pub fn root_of(&self, mut n: NodeIdx) -> NodeIdx {
        while self.parent[n as usize] != NIL {
            n = self.parent[n as usize];
        }
        n
    }

    /// Bumps the version of `n` and every descendant: a recycled row now shows other data, so
    /// a press aimed at its old content must not land (C12.3).
    pub fn rebind(&mut self, n: NodeIdx) {
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            self.ver[x as usize] = self.ver[x as usize].wrapping_add(1);
            self.dirty[x as usize] |= dirty::HIT;
            let mut c = self.first[x as usize];
            while c != NIL {
                stack.push(c);
                c = self.next[c as usize];
            }
        }
    }

    /// Text style of a text node.
    pub fn text_style(&self, n: NodeIdx) -> Option<TextStyleId> {
        self.text.get(&n).map(|t| t.style)
    }
}

/// Iterator over a node's children.
pub struct Children<'a> {
    rows: &'a Rows,
    cur: NodeIdx,
}

impl Iterator for Children<'_> {
    type Item = NodeIdx;

    fn next(&mut self) -> Option<NodeIdx> {
        if self.cur == NIL {
            return None;
        }
        let c = self.cur;
        self.cur = self.rows.next[c as usize];
        Some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_detach_and_free_keep_links_consistent() {
        let mut r = Rows::new();
        let root = r.alloc(NodeKind::Box, 1, LayoutStyleId(0), VisualId(0));
        let a = r.alloc(NodeKind::Box, 1, LayoutStyleId(0), VisualId(0));
        let b = r.alloc(NodeKind::Text, 1, LayoutStyleId(0), VisualId(0));
        let c = r.alloc(NodeKind::Box, 1, LayoutStyleId(0), VisualId(0));
        r.append(root, a);
        r.append(root, b);
        r.append(root, c);
        assert_eq!(r.children(root).collect::<Vec<_>>(), vec![a, b, c]);
        r.detach(b);
        assert_eq!(r.children(root).collect::<Vec<_>>(), vec![a, c]);
        let v = r.ver[a as usize];
        r.free_node(a);
        assert_eq!(r.children(root).collect::<Vec<_>>(), vec![c]);
        assert_ne!(r.ver[a as usize], v, "a freed row's version moves");
        let d = r.alloc(NodeKind::Box, 1, LayoutStyleId(0), VisualId(0));
        assert_eq!(d, a, "slots are reused");
        assert_eq!(r.len(), 4);
    }

    #[test]
    fn mark_walks_up_only_until_a_marked_ancestor() {
        let mut r = Rows::new();
        let root = r.alloc(NodeKind::Box, 1, LayoutStyleId(0), VisualId(0));
        let a = r.alloc(NodeKind::Box, 1, LayoutStyleId(0), VisualId(0));
        let b = r.alloc(NodeKind::Box, 1, LayoutStyleId(0), VisualId(0));
        r.append(root, a);
        r.append(a, b);
        r.dirty.iter_mut().for_each(|d| *d = 0);
        r.mark(b, dirty::PAINT);
        assert_eq!(r.dirty[b as usize], dirty::PAINT);
        assert_eq!(r.dirty[a as usize], dirty::CHILD);
        assert_eq!(r.dirty[root as usize], dirty::CHILD);
    }
}
