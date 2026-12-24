//! Accessibility (`02f` Part 16, `05h` §8).
//!
//! The tree is a projection of the same rows that are laid out and drawn (X1): there is no
//! second model to keep in step. With no client attached the only cost is the dirty marks the
//! rows already carry (X2). Attached, the first turn builds the whole tree from Live rows and
//! stored titles; later turns send only the nodes whose semantics changed, with their parent.
//! Node ids are stable: a hash of the item, the path of the row inside it and, inside a virtual
//! list, the row index rather than the recycled row's position (R17).
//!
//! A test session also keeps an index from (role, name) to rows, so `find` is a lookup.

/// The notice for the accessibility library used by the native interface.
pub const ACCESSKIT_NOTICE: &str = include_str!("../licenses/accesskit-MIT.txt");

use crate::rows::{NIL, NodeIdx, Role};
use crate::world::World;
use accesskit::{Node, NodeId, Toggled, Tree, TreeId, TreeUpdate};
use lince_wire::ItemId;
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use smallvec::SmallVec;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

const ROOT: NodeId = NodeId(1);

/// Text runs' ids (C-110): the top two bits set; an item's id has the top bit only (and fits 33
/// bits), a row's hash has it clear.
const RUN_BASE: u64 = 0xC000_0000_0000_0000;

fn ak_role(r: Role) -> accesskit::Role {
    match r {
        Role::Group => accesskit::Role::Group,
        Role::Label => accesskit::Role::Label,
        Role::Button => accesskit::Role::Button,
        Role::TextInput => accesskit::Role::TextInput,
        Role::CheckBox => accesskit::Role::CheckBox,
        Role::List => accesskit::Role::List,
        Role::ListItem => accesskit::Role::ListItem,
        Role::Window => accesskit::Role::Window,
        Role::Image => accesskit::Role::Image,
        Role::Slider => accesskit::Role::Slider,
        Role::ComboBox => accesskit::Role::ComboBox,
        Role::Dialog => accesskit::Role::Dialog,
        Role::TabList => accesskit::Role::TabList,
        Role::Tab => accesskit::Role::Tab,
    }
}

/// The accessibility tree of the Content thread, while a client or a test is attached.
#[derive(Debug, Default)]
pub struct Access {
    /// Keep the (role, name) index for the test protocol.
    pub test: bool,
    /// Give texts their runs (C-110, C-117) — what a screen reader reads by character and word.
    /// Every client does; the test protocol only when a test asks ([`Access::attach_reader`]),
    /// so a measurement taken with the protocol attached is not charged for them (C-130).
    pub runs: bool,
    index: FxHashMap<(Role, Arc<str>), SmallVec<[NodeIdx; 2]>>,
    named: FxHashMap<NodeIdx, (Role, Arc<str>)>,
    /// The version (`Rows::ver`) of each named row when it was named: a row freed and its slot
    /// used again in the same turn is live but another row, and leaves the index.
    named_ver: FxHashMap<NodeIdx, u32>,
    /// Updates for the adapter (its own thread), oldest first.
    pub updates: Vec<TreeUpdate>,
    built: bool,
    pub nodes_sent: u64,
    /// Values of nodes with a value, for `Wait::Value` and tests: a field's text (while the test
    /// protocol is attached), a slider's text, a combo box's choice, a label's text.
    pub values: FxHashMap<NodeIdx, Arc<str>>,
    /// AccessKit node id → row and its version, for actions from assistive technology.
    by_id: FxHashMap<u64, (NodeIdx, u32)>,
    /// `Rows::frees` when gone rows were last swept.
    swept_frees: u64,
    /// The last text run id given out.
    run_seq: u64,
    /// `World::items_gen` when the root's children were last sent, and the items they named.
    items_gen: u64,
    tree_items: FxHashSet<ItemId>,
}

impl Access {
    /// Attaches a client (with texts' runs), or the test protocol (`test`: the name index, no
    /// runs).
    pub fn attach(test: bool) -> Access {
        Access {
            test,
            runs: !test,
            ..Default::default()
        }
    }

    /// The test protocol attached as a screen reader is: the name index and texts' runs.
    pub fn attach_reader() -> Access {
        Access {
            test: true,
            runs: true,
            ..Default::default()
        }
    }

    /// Rows with the role and name, newest first.
    pub fn find(&self, role: Role, name: &str) -> Option<NodeIdx> {
        self.index
            .get(&(role, Arc::from(name)))
            .and_then(|v| v.last().copied())
    }

    pub fn find_all(&self, role: Role, name: &str) -> Vec<NodeIdx> {
        self.index
            .get(&(role, Arc::from(name)))
            .map(|v| v.to_vec())
            .unwrap_or_default()
    }

    /// The row an AccessKit node id stands for (a placement's id stands for its item's root).
    pub fn resolve(&self, id: NodeId) -> Option<NodeIdx> {
        self.by_id.get(&id.0).map(|e| e.0)
    }

    /// The id a row is known by in the tree, if it is in it (tests, and whatever speaks for an
    /// assistive technology).
    pub fn id_of(&self, n: NodeIdx) -> Option<NodeId> {
        self.by_id
            .iter()
            .find(|(_, v)| v.0 == n)
            .map(|(k, _)| NodeId(*k))
    }

    /// The role and name a row is known by.
    pub fn name_of(&self, n: NodeIdx) -> Option<&(Role, Arc<str>)> {
        self.named.get(&n)
    }

    /// One turn's update: the whole tree the first time, then the changed rows.
    pub fn update(&mut self, w: &mut World) {
        let dirty: Vec<NodeIdx> = w.sem_dirty.drain().collect();
        if w.rows.frees != self.swept_frees {
            self.swept_frees = w.rows.frees;
            let current = |n: NodeIdx, ver: Option<u32>| {
                w.rows.is_live(n) && ver == w.rows.ver.get(n as usize).copied()
            };
            let gone: Vec<NodeIdx> = self
                .named
                .keys()
                .copied()
                .filter(|n| !current(*n, self.named_ver.get(n).copied()))
                .collect();
            for n in gone {
                self.unindex(n);
                self.values.remove(&n);
            }
            if !self.by_id.is_empty() {
                self.by_id.retain(|_, (n, v)| current(*n, Some(*v)));
            }
        }
        let mut nodes: Vec<(NodeId, Node)> = Vec::new();
        if !self.built {
            self.built = true;
            self.items_gen = w.items_gen;
            let items = self.root_items(w);
            let mut root = Node::new(accesskit::Role::Window);
            root.set_children(items.iter().map(|i| item_id(*i)).collect::<Vec<_>>());
            nodes.push((ROOT, root));
            for i in items {
                self.item_subtree(w, i, &mut nodes);
            }
        } else {
            if self.items_gen != w.items_gen {
                self.items_gen = w.items_gen;
                let old = std::mem::take(&mut self.tree_items);
                let items = self.root_items(w);
                let mut root = Node::new(accesskit::Role::Window);
                root.set_children(items.iter().map(|i| item_id(*i)).collect::<Vec<_>>());
                nodes.push((ROOT, root));
                for i in items {
                    if !old.contains(&i) {
                        self.item_subtree(w, i, &mut nodes);
                    }
                }
            }
            let mut seen: FxHashSet<NodeIdx> = FxHashSet::default();
            let mut items: FxHashSet<ItemId> = FxHashSet::default();
            for n in dirty {
                if !w.rows.is_live(n)
                    || w.items
                        .get(&w.rows.item[n as usize])
                        .is_some_and(|i| i.presentational)
                {
                    continue;
                }
                let up = semantic_parent(w, n);
                for x in [Some(n), up].into_iter().flatten() {
                    if seen.insert(x) {
                        if x == w
                            .items
                            .get(&w.rows.item[x as usize])
                            .map_or(NIL, |i| i.root)
                        {
                            items.insert(w.rows.item[x as usize]);
                        } else if is_semantic(w, x) {
                            self.push_node(w, x, &mut nodes);
                        }
                    }
                }
            }
            for i in items {
                let it = &w.items[&i];
                nodes.push((item_id(i), self.item_node(w, i, it.root)));
            }
        }
        if nodes.is_empty() {
            return;
        }
        self.nodes_sent += nodes.len() as u64;
        let focus = w.focus.map_or(ROOT, |(_, n)| node_id(w, n));
        let tree = if self.updates.is_empty() && self.nodes_sent == nodes.len() as u64 {
            Some(Tree::new(ROOT))
        } else {
            None
        };
        self.updates.push(TreeUpdate {
            nodes,
            tree,
            tree_id: TreeId::ROOT,
            focus,
        });
        if self.updates.len() > 64 {
            self.updates.drain(..self.updates.len() - 64);
        }
    }

    /// The items the root names, ascending: every item but the presentational ones (they are
    /// remembered as the tree's).
    fn root_items(&mut self, w: &World) -> Vec<ItemId> {
        let mut items: Vec<ItemId> = w
            .items
            .values()
            .filter(|i| !i.presentational)
            .map(|i| i.id)
            .collect();
        items.sort_unstable();
        self.tree_items = items.iter().copied().collect();
        items
    }

    fn item_subtree(&mut self, w: &mut World, item: ItemId, out: &mut Vec<(NodeId, Node)>) {
        let root = w.items.get(&item).map_or(NIL, |i| i.root);
        out.push((item_id(item), self.item_node(w, item, root)));
        if root == NIL {
            return;
        }
        let mut stack: Vec<NodeIdx> = w.rows.children(root).collect();
        while let Some(n) = stack.pop() {
            if is_semantic(w, n) {
                self.push_node(w, n, out);
            }
            stack.extend(w.rows.children(n));
        }
    }

    /// Row `n`'s node, and a text's runs with it (C-110): a screen reader reads a field's or a
    /// label's characters, words and lines, and follows a field's caret. A secret field shows
    /// nothing of its text.
    fn push_node(&mut self, w: &mut World, n: NodeIdx, out: &mut Vec<(NodeId, Node)>) {
        let id = node_id(w, n);
        let mut node = self.node(w, n);
        let role = w.rows.semantics.get(&n).map(|s| (s.role, s.secret));
        if !self.runs {
        } else if role == Some((Role::Label, false)) {
            self.push_label_runs(w, n, id, &mut node, out);
        } else if role == Some((Role::TextInput, false)) && w.fields.contains_key(&n) {
            let root = w.rows.root_of(n);
            let p = w.pos_in(n, root);
            let l = w.layout_of(n);
            let origin = [p[0] + l.padding[0] - w.fields[&n].line_scroll, p[1] + l.padding[1]];
            let mut update = TreeUpdate {
                nodes: Vec::new(),
                tree: None,
                tree_id: TreeId::ROOT,
                focus: ROOT,
            };
            let World { fields, text, .. } = w;
            if let Some(fs) = fields.get_mut(&n) {
                let seq = &mut self.run_seq;
                let paras = fs.rows.as_ref().map(|v| v.range());
                fs.field.access_runs(
                    text,
                    paras,
                    &mut update,
                    &mut node,
                    || {
                        *seq += 1;
                        NodeId(RUN_BASE | *seq)
                    },
                    origin,
                );
            }
            let ver = w.rows.ver[n as usize];
            for (run, _) in &update.nodes {
                self.by_id.insert(run.0, (n, ver));
            }
            out.extend(update.nodes);
        }
        out.push((id, node));
    }

    /// A read-only text's runs (C-110): a label's text as it is laid out — a paragraph, a
    /// Markdown block, a code line on its cells — as `TextRun` children of its node. Their ids
    /// follow from the label's and their place, so a label sent again keeps them.
    fn push_label_runs(
        &mut self,
        w: &mut World,
        n: NodeIdx,
        id: NodeId,
        node: &mut Node,
        out: &mut Vec<(NodeId, Node)>,
    ) {
        let Some(td) = w.rows.text.get(&n) else {
            return;
        };
        let Some(wrap) = td.layout.as_ref().map(|l| l.wrap) else {
            return;
        };
        if td.text.is_empty() {
            return;
        }
        let (text, style, faces, mono) = (
            td.text.clone(),
            *w.styles.t(td.style),
            td.faces.clone(),
            td.mono,
        );
        let root = w.rows.root_of(n);
        let p = w.pos_in(n, root);
        let l = w.layout_of(n);
        let origin = [p[0] + l.padding[0], p[1] + l.padding[1]];
        let mut update = TreeUpdate {
            nodes: Vec::new(),
            tree: None,
            tree_id: TreeId::ROOT,
            focus: ROOT,
        };
        let mut k = 0u64;
        let next = || {
            k += 1;
            NodeId(run_id(id, k))
        };
        match mono {
            Some(m) => w
                .text
                .mono_access_runs(&text, &style, m, &mut update, node, next, origin),
            None => w.text.access_runs(
                &text,
                &style,
                wrap,
                faces.as_deref().unwrap_or(&[]),
                &mut update,
                node,
                next,
                origin,
            ),
        }
        let ver = w.rows.ver[n as usize];
        for (run, _) in &update.nodes {
            self.by_id.insert(run.0, (n, ver));
        }
        out.extend(update.nodes);
    }

    /// The placement node: named from the stored title, so a dormant item is present too.
    fn item_node(&mut self, w: &World, item: ItemId, root: NodeIdx) -> Node {
        if root != NIL {
            self.by_id
                .insert(item_id(item).0, (root, w.rows.ver[root as usize]));
        }
        let mut node = Node::new(accesskit::Role::Group);
        if let Some(it) = w.items.get(&item) {
            node.set_label(&*it.title);
            node.set_bounds(accesskit::Rect {
                x0: 0.0,
                y0: 0.0,
                x1: it.size[0] as f64,
                y1: it.size[1] as f64,
            });
        }
        if root != NIL {
            node.set_children(
                semantic_children(w, root)
                    .into_iter()
                    .map(|c| node_id(w, c))
                    .collect::<Vec<_>>(),
            );
        }
        node
    }

    fn node(&mut self, w: &World, n: NodeIdx) -> Node {
        self.by_id
            .insert(node_id(w, n).0, (n, w.rows.ver[n as usize]));
        let sem = w.rows.semantics.get(&n).cloned().unwrap_or_default();
        let rows =
            sem.role == Role::TextInput && w.fields.get(&n).is_some_and(|f| f.rows.is_some());
        let mut node = Node::new(if rows {
            accesskit::Role::MultilineTextInput
        } else {
            ak_role(sem.role)
        });
        let name: Option<Arc<str>> = match sem.role {
            Role::TextInput => sem.name.clone(),
            _ => sem.name.clone().or_else(|| w.text_of(n)),
        };
        if let Some(nm) = &name {
            node.set_label(&**nm);
        }
        if sem.role == Role::TextInput {
            let text = w.fields.get(&n).map_or("", |f| f.field.text());
            if !sem.secret && !rows {
                node.set_value(text);
            }
            if self.test {
                self.values
                    .insert(n, Arc::from(if sem.secret { "" } else { text }));
            }
        } else if let Some(v) = &sem.value {
            node.set_value(&**v);
            self.values.insert(n, v.clone());
        } else if sem.role == Role::Label
            && let Some(t) = w.text_of(n)
        {
            self.values.insert(n, t);
        }
        if let Some(e) = sem.expanded {
            node.set_expanded(e);
        }
        if let Some(sel) = sem.selected {
            node.set_selected(sel);
        }
        if let Some([v, lo, hi, step]) = sem.range {
            node.set_numeric_value(v);
            node.set_min_numeric_value(lo);
            node.set_max_numeric_value(hi);
            if step > 0.0 {
                node.set_numeric_value_step(step);
            }
        }
        if sem.modal {
            node.set_modal();
        }
        match sem.live {
            Some(crate::rows::Live::Polite) => node.set_live(accesskit::Live::Polite),
            Some(crate::rows::Live::Assertive) => node.set_live(accesskit::Live::Assertive),
            None => {}
        }
        if let Some(c) = sem.checked {
            node.set_toggled(if c { Toggled::True } else { Toggled::False });
        }
        if sem.disabled {
            node.set_disabled();
        }
        if let Some((pos, size)) = sem.set {
            node.set_position_in_set(pos as usize);
            node.set_size_of_set(size as usize);
        }
        if !sem.disabled && w.rows.handlers.get(&n).is_some_and(|h| h.click.is_some()) {
            node.add_action(accesskit::Action::Click);
        }
        if w.rows.handlers.get(&n).is_some_and(|h| h.focusable) {
            node.add_action(accesskit::Action::Focus);
        }
        let root = w.rows.root_of(n);
        let p = w.pos_in(n, root);
        let b = w.rows.lbox[n as usize];
        node.set_bounds(accesskit::Rect {
            x0: p[0] as f64,
            y0: p[1] as f64,
            x1: (p[0] + b.w) as f64,
            y1: (p[1] + b.h) as f64,
        });
        node.set_children(
            semantic_children(w, n)
                .into_iter()
                .map(|c| node_id(w, c))
                .collect::<Vec<_>>(),
        );
        if self.test {
            self.unindex(n);
            if let Some(nm) = name {
                self.index
                    .entry((sem.role, nm.clone()))
                    .or_default()
                    .push(n);
                self.named.insert(n, (sem.role, nm));
                self.named_ver.insert(n, w.rows.ver[n as usize]);
            }
        }
        node
    }

    fn unindex(&mut self, n: NodeIdx) {
        self.named_ver.remove(&n);
        if let Some(k) = self.named.remove(&n)
            && let Some(v) = self.index.get_mut(&k)
        {
            v.retain(|x| *x != n);
            if v.is_empty() {
                self.index.remove(&k);
            }
        }
    }
}

fn is_semantic(w: &World, n: NodeIdx) -> bool {
    w.rows.semantics.contains_key(&n)
}

/// The nearest semantic rows below `n`.
fn semantic_children(w: &World, n: NodeIdx) -> Vec<NodeIdx> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeIdx> = w.rows.children(n).collect();
    stack.reverse();
    while let Some(c) = stack.pop() {
        if is_semantic(w, c) {
            out.push(c);
        } else {
            let mut k: Vec<NodeIdx> = w.rows.children(c).collect();
            k.reverse();
            stack.extend(k);
        }
    }
    out
}

fn semantic_parent(w: &World, n: NodeIdx) -> Option<NodeIdx> {
    let mut p = w.rows.parent[n as usize];
    while p != NIL {
        if is_semantic(w, p) || w.rows.parent[p as usize] == NIL {
            return Some(p);
        }
        p = w.rows.parent[p as usize];
    }
    None
}

/// The id of a label's `k`-th text run: Content's run space (the top two bits), from the label's
/// id and the run's place.
fn run_id(label: NodeId, k: u64) -> u64 {
    let mut h = FxHasher::default();
    label.0.hash(&mut h);
    k.hash(&mut h);
    RUN_BASE | (h.finish() & !RUN_BASE)
}

fn item_id(item: ItemId) -> NodeId {
    NodeId(0x8000_0000_0000_0000 | item as u64)
}

/// A stable id: the item, then the row's path (inside a list, the row index).
fn node_id(w: &World, n: NodeIdx) -> NodeId {
    let mut h = FxHasher::default();
    w.rows.item[n as usize].hash(&mut h);
    let mut x = n;
    while x != NIL {
        let p = w.rows.parent[x as usize];
        if p == NIL {
            break;
        }
        let key = match w
            .lists
            .get(&p)
            .and_then(|l| l.rows.iter().find(|(_, r)| r.root == x).map(|(i, _)| *i))
        {
            Some(i) => 0x1_0000_0000u64 | i as u64,
            None => w.rows.children(p).position(|c| c == x).unwrap_or(0) as u64,
        };
        key.hash(&mut h);
        x = p;
    }
    NodeId((h.finish() & 0x7FFF_FFFF_FFFF_FFFF) | 2)
}
