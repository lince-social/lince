use crate::style::{LayoutStyleId, TextStyleId, VisualId};
use lince_wire::gpu::NONE;
use lince_wire::{CursorShape, ItemId};
use rustc_hash::FxHashMap;
use std::sync::Arc;

pub type NodeIdx = u32;
pub const NIL: NodeIdx = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NodeKind {
    #[default]
    Box,
    Text,
    Editable,
    Scroll,
    List,
    Para,
}

pub mod dirty {
    pub const STRUCT: u8 = 1;
    pub const MEASURE: u8 = 2;
    pub const PLACE: u8 = 4;
    pub const PAINT: u8 = 8;
    pub const SEMANTIC: u8 = 16;
    pub const CHILD: u8 = 32;
    pub const HIT: u8 = 64;
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct LayoutBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct MeasureCache {
    pub nat_w: f32,
    pub nat_w_ok: bool,
    pub nat_h: f32,
    pub h_for_w: f32,
    pub nat_h_ok: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TextSource {
    Static(Arc<str>),
    Bound,
}

#[derive(Clone, Debug)]
pub struct TextData {
    pub text: Arc<str>,
    pub style: TextStyleId,
    pub source: TextSource,
    pub layout: Option<Arc<crate::text::TextLayout>>,
    pub version: u32,
    pub spans: Option<crate::text::Spans>,
    pub faces: Option<crate::text::Faces>,
    pub mono: Option<crate::text::Mono>,
}

pub type ActionClosure = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx)>;

#[derive(Clone)]
pub enum Action {
    Id(u32, [u32; 2]),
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

pub type KeyHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, u32, bool) -> bool>;
pub type WheelHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, [f32; 2])>;
pub type KeyModsHandler =
    std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, u32, lince_wire::Mods, bool) -> bool>;

pub type PressHandler =
    std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, [f32; 2], u8, lince_wire::Mods)>;
pub type ValueHandler =
    std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, [f32; 2], lince_wire::ValuePhase)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ValueSpec {
    pub axes: [bool; 2],
    pub steps: [u32; 2],
    pub thumb: Option<NodeIdx>,
}

pub type TextHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, &str) -> bool>;

pub type HoverHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, bool)>;
pub type ContextHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, Option<[f32; 2]>)>;

pub type PasteHandler = std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, &str, Arc<[u8]>)>;

#[derive(Clone, Default)]
pub struct Handlers {
    pub selectable: Option<NodeIdx>,
    pub selected: Option<std::ops::Range<usize>>,
    pub click: Option<Action>,
    pub focusable: bool,
    pub drag: bool,
    pub cursor: CursorShape,
    pub key: Option<KeyHandler>,
    #[expect(
        clippy::type_complexity,
        reason = "a host's callback, spelled where it is installed"
    )]
    pub key_release: Option<std::rc::Rc<dyn Fn(&mut crate::world::World, NodeIdx, u32)>>,
    pub wheel: Option<WheelHandler>,
    pub key_mods: Option<KeyModsHandler>,
    pub tooltip: Option<Arc<str>>,
    pub context: Option<ContextHandler>,
    pub press: Option<PressHandler>,
    pub text: Option<TextHandler>,
    pub value: Option<(ValueSpec, ValueHandler)>,
    pub tooltip_anchored: bool,
    pub edit_body: bool,
    pub pick: bool,
    pub drag_out: Option<crate::drag::DragOutFn>,
    pub drag_end: Option<crate::drag::DragEndFn>,
    pub preview_drag: Option<crate::drag::PreviewDragFn>,
    pub preview_hear: Option<crate::drag::PreviewHearFn>,
    pub navigates: bool,
    pub keep_selection: bool,
    pub keep_focus: bool,
    pub hover: Option<HoverHandler>,
    pub paste: Option<(Arc<[Arc<str>]>, PasteHandler)>,
    pub held: Option<crate::held::HeldFn>,
    pub focus_ring: bool,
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
    Image,
    Slider,
    ComboBox,
    Dialog,
    TabList,
    Tab,
}

#[derive(Clone, Debug, Default)]
pub struct Semantics {
    pub role: Role,
    pub name: Option<Arc<str>>,
    pub checked: Option<bool>,
    pub disabled: bool,
    pub secret: bool,
    pub set: Option<(u32, u32)>,
    pub live: Option<Live>,
    pub expanded: Option<bool>,
    pub selected: Option<bool>,
    pub value: Option<Arc<str>>,
    pub range: Option<[f64; 4]>,
    pub modal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Live {
    Polite,
    Assertive,
}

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
    pub inner: Vec<u32>,
    pub boundary: Vec<NodeIdx>,
    pub clip: Vec<u32>,
    pub live: Vec<bool>,
    free: Vec<NodeIdx>,
    count: usize,
    pub frees: u64,
    pub text: FxHashMap<NodeIdx, TextData>,
    pub handlers: FxHashMap<NodeIdx, Handlers>,
    pub declarations: FxHashMap<NodeIdx, &'static std::panic::Location<'static>>,
    pub part_keys: FxHashMap<NodeIdx, Arc<str>>,
    pub semantics: FxHashMap<NodeIdx, Semantics>,
    pub instance: FxHashMap<NodeIdx, u32>,
}

impl Rows {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn is_live(&self, n: NodeIdx) -> bool {
        self.live.get(n as usize).copied().unwrap_or(false)
    }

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

    pub fn content_boundary(&self, n: NodeIdx) -> NodeIdx {
        let i = n as usize;
        if self.inner[i] != NONE || matches!(self.kind[i], NodeKind::Scroll | NodeKind::List) {
            n
        } else {
            self.boundary[i]
        }
    }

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

    pub fn children(&self, n: NodeIdx) -> Children<'_> {
        Children {
            rows: self,
            cur: self.first[n as usize],
        }
    }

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

    pub fn root_of(&self, mut n: NodeIdx) -> NodeIdx {
        while self.parent[n as usize] != NIL {
            n = self.parent[n as usize];
        }
        n
    }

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

    pub fn text_style(&self, n: NodeIdx) -> Option<TextStyleId> {
        self.text.get(&n).map(|t| t.style)
    }
}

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
