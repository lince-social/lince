//! Live previews of workspaces that the Stage draws over a node (`ShellRequest::Preview`, stage
//! DS-76, DS-77; Overview's cards, `05ac` §3, `05t` §8). A component names the node and the workspace
//! ([`World::preview`]); the core sends where the node is once it is laid out and encoded — its
//! inner slot, its box in that slot's space and the clip that cuts it (a scrolled list's
//! viewport) — and sends it again only when one of them changes. A node that goes takes its
//! preview with it; `None` takes it away. The Stage fits the workspace into the box, follows the
//! node as it moves and scrolls, draws it just above the element and asks Content for nothing.
//!
//! Cost: nothing while no preview exists; with previews, one lookup of each node's box per
//! published turn, and a request only when a box, a slot or a clip changed (C-113).

use crate::rows::{NIL, NodeIdx, NodeKind};
use crate::world::World;
use lince_wire::{ItemId, ShellRequest};
use rustc_hash::FxHashMap;

/// A preview a component asked for, and what was sent for it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rec {
    node: NodeIdx,
    /// The node's version when it was named: a freed and reused row is another node.
    ver: u32,
    workspace: u8,
    /// The part of the workspace it shows, built ([`World::preview_part`]); `None`: all of it.
    part: Option<[f32; 4]>,
    /// The slot, box and clip last sent; `None` until the node was first laid out.
    sent: Option<(u32, [f32; 4], u32)>,
    /// Sent for an earlier node of the same key and not taken away: the Stage still holds it.
    held: bool,
}

/// The previews components asked for, by element and key.
#[derive(Debug, Default)]
pub struct Previews {
    list: FxHashMap<(ItemId, u32), Rec>,
}

impl Previews {
    /// How many previews are asked for (tests, measuring).
    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

impl World {
    /// Asks the Stage to draw canvas workspace `workspace` live over node `n` (`None`: no
    /// longer), fitted into the node's box as the element shows it, cut by the scroll viewport
    /// or clip around the node, and drawn just above the element — so draw what must lie over
    /// the preview (buttons, outlines) in an element stacked above this one (stage DS-77). `key`
    /// tells the element's previews apart. Nothing is built for the workspace: the Stage draws
    /// its rows as they are. The node is sent once it is laid out, and again whenever its box,
    /// slot or clip changes; when it goes, the preview goes with it (C-113).
    pub fn preview(&mut self, n: NodeIdx, key: u32, workspace: Option<u8>) {
        self.preview_of(n, key, workspace, None);
    }

    /// [`World::preview`] of only `part` of canvas workspace `workspace` (x, y, w, h in its world
    /// units): the Stage fits the part into the node's box with no margin, never enlarged past
    /// zoom 1, and builds the rows it shows (`ShellRequest::PreviewPart`) — a live miniature of
    /// an item of a workspace no canvas shows (the store's gallery). The Stage keeps at most
    /// `stage::shell::previews::MAX_SHOWN` previews on an output; one scrolled out of its clip is
    /// taken off and what it built is released.
    pub fn preview_part(&mut self, n: NodeIdx, key: u32, workspace: u8, part: [f32; 4]) {
        self.preview_of(n, key, Some(workspace), Some(part));
    }

    fn preview_of(&mut self, n: NodeIdx, key: u32, workspace: Option<u8>, part: Option<[f32; 4]>) {
        if !self.rows.is_live(n) {
            return;
        }
        let item = self.rows.item[n as usize];
        match workspace {
            Some(ws) => {
                let ver = self.rows.ver[n as usize];
                let fresh = Rec {
                    node: n,
                    ver,
                    workspace: ws,
                    part,
                    sent: None,
                    held: false,
                };
                let rec = self.previews.list.entry((item, key)).or_insert(fresh);
                if (rec.node, rec.ver, rec.workspace, rec.part) != (n, ver, ws, part) {
                    let held = rec.held || rec.sent.is_some();
                    *rec = Rec { held, ..fresh };
                }
            }
            None => {
                if self
                    .previews
                    .list
                    .remove(&(item, key))
                    .is_some_and(|r| r.sent.is_some() || r.held)
                {
                    self.shell.push(ShellRequest::Preview {
                        item,
                        key,
                        slot: 0,
                        rect: [0.0; 4],
                        clip: 0,
                        workspace: None,
                    });
                }
            }
        }
    }

    /// Whether element `item` has preview `key` asked for, and the slot, box and clip last sent
    /// for it (tests).
    pub fn preview_sent(&self, item: ItemId, key: u32) -> Option<Option<(u32, [f32; 4], u32)>> {
        self.previews.list.get(&(item, key)).map(|r| r.sent)
    }

    /// After a turn's layout and encoding: each preview whose node's slot, box or clip changed is
    /// sent again; one whose node went is taken away. Nothing while no preview exists.
    #[expect(
        clippy::type_complexity,
        reason = "one preview's fields, sent as they are"
    )]
    pub(crate) fn flush_previews(&mut self) {
        if self.previews.list.is_empty() {
            return;
        }
        let mut gone: Vec<(ItemId, u32)> = Vec::new();
        let mut send: Vec<(ItemId, u32, u32, [f32; 4], u32, u8, Option<[f32; 4]>)> = Vec::new();
        for (&(item, key), rec) in &self.previews.list {
            let n = rec.node;
            if !self.rows.is_live(n)
                || self.rows.ver[n as usize] != rec.ver
                || self.rows.item[n as usize] != item
            {
                gone.push((item, key));
                continue;
            }
            let Some((_, slot, rect)) = self.region_of(n).filter(|r| r.2[2] > 0.0 && r.2[3] > 0.0)
            else {
                continue;
            };
            let clip = self.clip_around(n);
            if rec.sent != Some((slot, rect, clip)) {
                send.push((item, key, slot, rect, clip, rec.workspace, rec.part));
            }
        }
        for k in gone {
            if self
                .previews
                .list
                .remove(&k)
                .is_some_and(|r| r.sent.is_some() || r.held)
            {
                self.shell.push(ShellRequest::Preview {
                    item: k.0,
                    key: k.1,
                    slot: 0,
                    rect: [0.0; 4],
                    clip: 0,
                    workspace: None,
                });
            }
        }
        for (item, key, slot, rect, clip, ws, part) in send {
            if let Some(r) = self.previews.list.get_mut(&(item, key)) {
                r.sent = Some((slot, rect, clip));
            }
            self.shell.push(ShellRequest::Preview {
                item,
                key,
                slot,
                rect,
                clip,
                workspace: Some(ws),
            });
            if let Some(part) = part {
                self.shell
                    .push(ShellRequest::PreviewPart { item, key, part });
            }
        }
    }

    /// The clip that cuts node `n`'s box as drawn: the viewport of the nearest scroll container
    /// around it, or the box of the nearest node that clips its children (0: none). Known once
    /// the item has been encoded.
    pub fn clip_around(&self, n: NodeIdx) -> u32 {
        let root = self
            .items
            .get(&self.rows.item[n as usize])
            .map_or(NIL, |i| i.root);
        let mut a = self.rows.parent[n as usize];
        while a != NIL {
            if matches!(
                self.rows.kind[a as usize],
                NodeKind::Scroll | NodeKind::List
            ) {
                if let Some(o) = self.owners.get(&a)
                    && o.clip != 0
                {
                    return o.clip;
                }
            } else if let Some(c) = self.enc.clips.get(&a) {
                return c.slot;
            }
            if a == root {
                break;
            }
            a = self.rows.parent[a as usize];
        }
        0
    }
}
