//! The AccessKit adapter thread (`05n` §1, `02f` §16): the platform side of Content's
//! accessibility tree, on AT-SPI over D-Bus through AccessKit's Unix adapter.
//!
//! Content sends each turn's update through `BusEnds::access`: the whole tree once, then only the
//! nodes that changed. This thread keeps the whole tree, because an assistive technology may start
//! at any time and AccessKit then asks for all of it; while none is active the adapter builds
//! nothing and the thread only merges updates. Actions from assistive technology go straight into
//! Content's ring (`BusEnds::access_actions`), from AccessKit's own thread as they arrive; Content
//! resolves its node ids and runs them through the handlers input uses.

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use accesskit::{
    ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, Node, NodeId, Tree,
    TreeId, TreeUpdate,
};

/// The whole tree as the updates so far make it.
#[derive(Debug, Default)]
pub struct TreeMirror {
    nodes: HashMap<NodeId, Node>,
    tree: Option<Tree>,
    focus: Option<NodeId>,
    /// AccessKit asked for the tree before the first update: the next update it gets must be
    /// the whole tree.
    pending_full: bool,
}

impl TreeMirror {
    pub fn apply(&mut self, update: &TreeUpdate) {
        if let Some(t) = &update.tree {
            self.tree = Some(t.clone());
        }
        for (id, node) in &update.nodes {
            self.nodes.insert(*id, node.clone());
        }
        self.focus = Some(update.focus);
    }

    /// The whole tree as one update: the nodes reachable from the root, children that were never
    /// sent left out; nodes no longer reachable are dropped from the mirror. `None` before the
    /// first update.
    pub fn full(&mut self) -> Option<TreeUpdate> {
        let tree = self.tree.clone()?;
        let mut reached: HashSet<NodeId> = HashSet::with_capacity(self.nodes.len());
        let mut nodes = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![tree.root];
        while let Some(id) = stack.pop() {
            if !reached.insert(id) {
                continue;
            }
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            let children = node.children();
            if children.iter().all(|c| self.nodes.contains_key(c)) {
                nodes.push((id, node.clone()));
            } else {
                let mut n = node.clone();
                n.set_children(
                    children
                        .iter()
                        .copied()
                        .filter(|c| self.nodes.contains_key(c))
                        .collect::<Vec<_>>(),
                );
                nodes.push((id, n));
            }
            stack.extend(children.iter().rev().copied());
        }
        self.nodes.retain(|id, _| reached.contains(id));
        let focus = self
            .focus
            .filter(|f| self.nodes.contains_key(f))
            .unwrap_or(tree.root);
        Some(TreeUpdate {
            nodes,
            tree: Some(tree),
            tree_id: TreeId::ROOT,
            focus,
        })
    }
}

fn lock(m: &Mutex<TreeMirror>) -> MutexGuard<'_, TreeMirror> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the thread saw, for the record of a run.
#[derive(Debug, Default)]
pub struct AccessStats {
    pub updates: AtomicU64,
    pub nodes: AtomicU64,
    pub activations: AtomicU64,
    pub deactivations: AtomicU64,
    pub actions: AtomicU64,
    /// Nodes of the whole tree when the thread stopped.
    pub tree_nodes: AtomicU64,
}

enum Msg {
    Update(TreeUpdate),
    Stop,
}

/// The running thread.
pub struct Access {
    tx: mpsc::Sender<Msg>,
    join: Option<thread::JoinHandle<()>>,
    pub stats: Arc<AccessStats>,
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Access").finish_non_exhaustive()
    }
}

struct Activation {
    mirror: Arc<Mutex<TreeMirror>>,
    stats: Arc<AccessStats>,
}

impl ActivationHandler for Activation {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.stats.activations.fetch_add(1, Ordering::Relaxed);
        let mut m = lock(&self.mirror);
        let full = m.full();
        m.pending_full = full.is_none();
        full
    }
}

struct Actions {
    tx: Option<lince_wire::Sender<ActionRequest>>,
    stats: Arc<AccessStats>,
}

impl ActionHandler for Actions {
    fn do_action(&mut self, request: ActionRequest) {
        self.stats.actions.fetch_add(1, Ordering::Relaxed);
        if let Some(tx) = &mut self.tx {
            tx.send(request);
            tx.flush();
        }
    }
}

struct Deactivation {
    stats: Arc<AccessStats>,
}

impl DeactivationHandler for Deactivation {
    fn deactivate_accessibility(&mut self) {
        self.stats.deactivations.fetch_add(1, Ordering::Relaxed);
    }
}

impl Access {
    /// Starts the thread. With `platform`, AccessKit's Unix adapter runs on it (it needs a D-Bus
    /// session bus); without, the thread only keeps the tree (headless runs, tests). Actions go
    /// into `actions`, Content's ring.
    pub fn start(
        platform: bool,
        actions: Option<lince_wire::Sender<ActionRequest>>,
    ) -> io::Result<Access> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let stats = Arc::new(AccessStats::default());
        let s = Arc::clone(&stats);
        let join = thread::Builder::new()
            .name("access".into())
            .spawn(move || {
                let mirror = Arc::new(Mutex::new(TreeMirror::default()));
                let mut adapter = platform.then(|| {
                    let mut a = accesskit_unix::Adapter::new(
                        Activation {
                            mirror: Arc::clone(&mirror),
                            stats: Arc::clone(&s),
                        },
                        Actions {
                            tx: actions,
                            stats: Arc::clone(&s),
                        },
                        Deactivation {
                            stats: Arc::clone(&s),
                        },
                    );
                    a.update_window_focus_state(true);
                    a
                });
                while let Ok(msg) = rx.recv() {
                    match msg {
                        Msg::Update(update) => {
                            s.updates.fetch_add(1, Ordering::Relaxed);
                            s.nodes
                                .fetch_add(update.nodes.len() as u64, Ordering::Relaxed);
                            let full = {
                                let mut m = lock(&mirror);
                                m.apply(&update);
                                if m.pending_full {
                                    m.pending_full = false;
                                    m.full()
                                } else {
                                    None
                                }
                            };
                            if let Some(a) = &mut adapter {
                                let update = full.unwrap_or(update);
                                a.update_if_active(move || update);
                            }
                        }
                        Msg::Stop => break,
                    }
                }
                let nodes = lock(&mirror).full().map_or(0, |u| u.nodes.len());
                s.tree_nodes.store(nodes as u64, Ordering::Relaxed);
            })?;
        Ok(Access {
            tx,
            join: Some(join),
            stats,
        })
    }

    /// Content's sink (`BusEnds::access`): never blocks.
    pub fn sink(&self) -> Box<dyn FnMut(TreeUpdate) + Send> {
        let tx = self.tx.clone();
        Box::new(move |u| {
            let _ = tx.send(Msg::Update(u));
        })
    }

    /// Stops the thread after the updates already sent.
    pub fn stop(mut self) -> Arc<AccessStats> {
        let _ = self.tx.send(Msg::Stop);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        Arc::clone(&self.stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use accesskit::Role;

    fn node(role: Role, children: &[u64]) -> Node {
        let mut n = Node::new(role);
        n.set_children(children.iter().map(|c| NodeId(*c)).collect::<Vec<_>>());
        n
    }

    fn ids(u: &TreeUpdate) -> Vec<u64> {
        let mut v: Vec<u64> = u.nodes.iter().map(|(id, _)| id.0).collect();
        v.sort_unstable();
        v
    }

    #[test]
    fn the_mirror_answers_with_the_whole_tree_after_partial_updates() {
        let mut m = TreeMirror::default();
        assert!(m.full().is_none(), "nothing before the first update");
        m.apply(&TreeUpdate {
            nodes: vec![
                (NodeId(1), node(Role::Window, &[2, 3])),
                (NodeId(2), node(Role::Group, &[4])),
                (NodeId(3), node(Role::Group, &[])),
                (NodeId(4), node(Role::Button, &[])),
            ],
            tree: Some(Tree::new(NodeId(1))),
            tree_id: TreeId::ROOT,
            focus: NodeId(4),
        });
        m.apply(&TreeUpdate {
            nodes: vec![
                (NodeId(2), node(Role::Group, &[5])),
                (NodeId(5), node(Role::Label, &[])),
            ],
            tree: None,
            tree_id: TreeId::ROOT,
            focus: NodeId(4),
        });
        let full = m.full().expect("a tree");
        assert_eq!(
            ids(&full),
            [1, 2, 3, 5],
            "the button is no longer reachable"
        );
        assert_eq!(
            full.focus,
            NodeId(1),
            "focus on a node that is gone falls back to the root"
        );
        assert_eq!(full.tree.map(|t| t.root), Some(NodeId(1)));
        m.apply(&TreeUpdate {
            nodes: vec![(NodeId(3), node(Role::Group, &[9]))],
            tree: None,
            tree_id: TreeId::ROOT,
            focus: NodeId(5),
        });
        let full = m.full().expect("a tree");
        assert_eq!(ids(&full), [1, 2, 3, 5]);
        let three = full
            .nodes
            .iter()
            .find(|(id, _)| id.0 == 3)
            .map(|(_, n)| n.children().to_vec());
        assert_eq!(three, Some(Vec::new()));
        assert_eq!(full.focus, NodeId(5));
    }

    #[test]
    fn without_the_platform_the_thread_keeps_the_tree() {
        let access = Access::start(false, None).expect("the thread starts");
        let mut sink = access.sink();
        sink(TreeUpdate {
            nodes: vec![
                (NodeId(1), node(Role::Window, &[2])),
                (NodeId(2), node(Role::Label, &[])),
            ],
            tree: Some(Tree::new(NodeId(1))),
            tree_id: TreeId::ROOT,
            focus: NodeId(1),
        });
        sink(TreeUpdate {
            nodes: vec![(NodeId(2), node(Role::Label, &[]))],
            tree: None,
            tree_id: TreeId::ROOT,
            focus: NodeId(2),
        });
        let stats = access.stop();
        assert_eq!(stats.updates.load(Ordering::Relaxed), 2);
        assert_eq!(stats.nodes.load(Ordering::Relaxed), 3);
        assert_eq!(stats.tree_nodes.load(Ordering::Relaxed), 2);
    }
}
