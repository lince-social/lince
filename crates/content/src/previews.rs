use crate::rows::{NIL, NodeIdx, NodeKind};
use crate::world::World;
use lince_wire::{ItemId, ShellRequest};
use rustc_hash::FxHashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rec {
    node: NodeIdx,
    ver: u32,
    workspace: u8,
    part: Option<[f32; 4]>,
    sent: Option<(u32, [f32; 4], u32)>,
    held: bool,
}

#[derive(Debug, Default)]
pub struct Previews {
    list: FxHashMap<(ItemId, u32), Rec>,
}

impl Previews {
    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

impl World {
    pub fn preview(&mut self, n: NodeIdx, key: u32, workspace: Option<u8>) {
        self.preview_of(n, key, workspace, None);
    }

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

    pub fn preview_sent(&self, item: ItemId, key: u32) -> Option<Option<(u32, [f32; 4], u32)>> {
        self.previews.list.get(&(item, key)).map(|r| r.sent)
    }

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
