use crate::rows::{NIL, NodeIdx, NodeKind};
use crate::world::World;
use lince_wire::{ItemId, ShellRequest};
use rustc_hash::FxHashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rec {
    interactive: bool,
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
        self.preview_of(n, key, workspace, None, false);
    }

    pub fn preview_part(&mut self, n: NodeIdx, key: u32, workspace: u8, part: [f32; 4]) {
        self.preview_of(n, key, Some(workspace), Some(part), false);
    }

    pub fn portal_part(&mut self, n: NodeIdx, key: u32, workspace: u8, part: [f32; 4]) {
        self.preview_of(n, key, Some(workspace), Some(part), true);
    }

    fn preview_of(
        &mut self,
        n: NodeIdx,
        key: u32,
        workspace: Option<u8>,
        part: Option<[f32; 4]>,
        interactive: bool,
    ) {
        if !self.rows.is_live(n) {
            return;
        }
        let item = self.rows.item[n as usize];
        match workspace {
            Some(ws) => {
                let ver = self.rows.ver[n as usize];
                let fresh = Rec {
                    interactive,
                    node: n,
                    ver,
                    workspace: ws,
                    part,
                    sent: None,
                    held: false,
                };
                let rec = self.previews.list.entry((item, key)).or_insert(fresh);
                if rec.interactive != interactive
                    || (rec.node, rec.ver, rec.workspace, rec.part) != (n, ver, ws, part)
                {
                    let held = rec.held || rec.sent.is_some();
                    *rec = Rec { held, ..fresh };
                }
            }
            None => self.withdraw_preview(item, key, true),
        }
    }

    fn withdraw_preview(&mut self, item: ItemId, key: u32, forget: bool) {
        let Some(rec) = self.previews.list.get_mut(&(item, key)) else {
            return;
        };
        let visible = rec.sent.is_some() || rec.held;
        rec.sent = None;
        rec.held = false;
        if forget {
            self.previews.list.remove(&(item, key));
        }
        if visible {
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
        let mut withdraw = Vec::new();
        let mut send: Vec<(ItemId, u32, u32, [f32; 4], u32, u8, Option<[f32; 4]>)> = Vec::new();
        for (&(item, key), rec) in &self.previews.list {
            let n = rec.node;
            if !self.rows.is_live(n)
                || self.rows.ver[n as usize] != rec.ver
                || self.rows.item[n as usize] != item
            {
                withdraw.push((item, key, true));
                continue;
            }
            let Some((_, slot, rect)) = self.region_of(n).filter(|r| r.2[2] > 0.0 && r.2[3] > 0.0)
            else {
                if rec.sent.is_some() || rec.held {
                    withdraw.push((item, key, false));
                }
                continue;
            };
            let clip = self.clip_around(n);
            if rec.sent != Some((slot, rect, clip)) {
                send.push((item, key, slot, rect, clip, rec.workspace, rec.part));
            }
        }
        for (item, key, forget) in withdraw {
            self.withdraw_preview(item, key, forget);
        }
        for (item, key, slot, rect, clip, ws, part) in send {
            if let Some(r) = self.previews.list.get_mut(&(item, key)) {
                r.sent = Some((slot, rect, clip));
                r.held = false;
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
                self.shell.push(ShellRequest::PreviewPart {
                    item,
                    key,
                    part,
                    interactive: self.previews.list[&(item, key)].interactive,
                });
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
