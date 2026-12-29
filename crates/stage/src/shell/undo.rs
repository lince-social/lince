use crate::host::Host;
use crate::shell::moves::{Moved, MovedPlacement, WorkspaceMove};
use crate::shell::placements::{ContentRef, Row};
use crate::stage::Stage;
use crate::stage::input::Grab;
use crate::time::now_ns;
use lince_scene::{Content, NewPlacement, Pid, PlacementValue, SceneOp, Visibility, ZAt};
use lince_wire::ItemId;
use lince_wire::screen::{ScreenPin, Visible};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UndoRequest {
    pub redo: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplaySkip {
    UnknownPid(Pid),
    NotOnStage,
    Refused(&'static str),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Replayed {
    pub applied: Vec<usize>,
    pub skipped: Vec<(usize, ReplaySkip)>,
    pub shown: bool,
    pub workspaces: Vec<u8>,
}

impl Replayed {
    fn touched(&mut self, seen: (u8, bool)) {
        if !self.workspaces.contains(&seen.0) {
            self.workspaces.push(seen.0);
        }
        self.shown |= seen.1;
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn ask_undo(&mut self, redo: bool) {
        if matches!(self.seat.grab, Grab::Move { .. } | Grab::Resize { .. }) {
            let (o, pos) = (self.seat.output, self.seat.pos);
            self.pointer_release(o, pos, 0, now_ns());
        }
        self.shell.undo.push(UndoRequest { redo });
    }

    pub fn take_undo_requests(&mut self) -> Vec<UndoRequest> {
        std::mem::take(&mut self.shell.undo)
    }

    pub fn replay(&mut self, ops: &[SceneOp]) -> Replayed {
        let mut out = Replayed::default();
        for (i, op) in ops.iter().enumerate() {
            match self.replay_op(op, &mut out) {
                Ok(()) => out.applied.push(i),
                Err(skip) => out.skipped.push((i, skip)),
            }
        }
        out
    }

    pub fn remove_unsaved(&mut self, pids: &[Pid]) -> Vec<ItemId> {
        let mut items = Vec::new();
        for &pid in pids {
            let Some(row) = self.saved.row_of(pid) else {
                continue;
            };
            match self.shell.placements.content[row as usize] {
                ContentRef::Native(item) => {
                    if let Some(owner) = self.cards.unmake_member(item) {
                        self.forget_pid(row);
                        self.cards_rearranged(owner);
                    } else if !items.contains(&item) {
                        items.push(item);
                    }
                }
                ContentRef::Window(_) | ContentRef::None => {
                    self.forget_pid(row);
                }
            }
        }
        self.remove_items_unsaved(&items);
        items
    }

    fn replay_op(&mut self, op: &SceneOp, out: &mut Replayed) -> Result<(), ReplaySkip> {
        match op {
            SceneOp::SetPlacement {
                value:
                    PlacementValue::Summary(_) | PlacementValue::Content(_) | PlacementValue::Room(_),
                ..
            } => Err(ReplaySkip::NotOnStage),
            SceneOp::SetPlacement { pid, value } => {
                let row = self
                    .saved
                    .row_of(*pid)
                    .ok_or(ReplaySkip::UnknownPid(*pid))?;
                if matches!(
                    value,
                    PlacementValue::Natural(_) | PlacementValue::Pos(_) | PlacementValue::Pin(_)
                ) {
                    if self.awaits_layout(row) {
                        return Ok(());
                    }
                    if self.area_row_in_hand(row) {
                        self.defer_geometry(*pid, value);
                        return Ok(());
                    }
                }
                let before = self.seen(row);
                self.replay_value(row, value)?;
                self.saved.remember(*pid, value);
                out.touched(before);
                out.touched(self.seen(row));
                Ok(())
            }
            SceneOp::Stack { pid, workspace, at } => {
                let row = self
                    .saved
                    .row_of(*pid)
                    .ok_or(ReplaySkip::UnknownPid(*pid))?;
                let to = self
                    .saved
                    .ws_of(*workspace)
                    .ok_or(ReplaySkip::UnknownPid(*workspace))?;
                let before = self.seen(row);
                self.replay_stack(row, *pid, to, *workspace, at)?;
                out.touched(before);
                out.touched(self.seen(row));
                Ok(())
            }
            SceneOp::AddGroup { .. } | SceneOp::RemoveGroup(_) | SceneOp::SetGroup(_) => Ok(()),
            SceneOp::AddPlacement(np) => self.replay_member(np, out),
            SceneOp::SetWorkspace {
                pid,
                value: lince_scene::WorkspaceValue::Arrangement(a),
            } => {
                let ws = self.saved.ws_of(*pid).ok_or(ReplaySkip::UnknownPid(*pid))?;
                self.set_arrangement(ws, a);
                out.touched((ws, self.output_of_workspace(ws).is_some()));
                Ok(())
            }
            _ => Err(ReplaySkip::NotOnStage),
        }
    }

    fn seen(&self, row: Row) -> (u8, bool) {
        let ws = self.shell.placements.workspace[row as usize];
        (
            self.row_workspace(row),
            !self.shell.placements.hidden(row) && self.output_of_workspace(ws).is_some(),
        )
    }

    fn replay_value(&mut self, row: Row, value: &PlacementValue) -> Result<(), ReplaySkip> {
        match value {
            PlacementValue::Pos(p) => {
                if !p.is_finite() {
                    return Err(ReplaySkip::Refused("a position that is not finite"));
                }
                self.replay_pos(row, p.to_units());
            }
            PlacementValue::Natural(n) => {
                if !(n[0] > 0.0 && n[1] > 0.0 && n[0].is_finite() && n[1].is_finite()) {
                    return Err(ReplaySkip::Refused(
                        "a size that is not positive and finite",
                    ));
                }
                self.replay_natural(row, *n);
            }
            PlacementValue::Depth(d) => {
                if !(d.is_finite() && *d >= 0.0) {
                    return Err(ReplaySkip::Refused(
                        "a depth that is not finite and positive",
                    ));
                }
                self.repose_row(row, |_, h| h[2] = d * 0.5);
            }
            PlacementValue::Orientation(q) => {
                let q = q.unwrap_or(lince_scene::IDENTITY);
                let n = q.iter().map(|c| c * c).sum::<f32>().sqrt();
                if !(n.is_finite() && n > 1e-6) {
                    return Err(ReplaySkip::Refused("an orientation that is not a rotation"));
                }
                let q = q.map(|c| c / n);
                self.replay_body(row, |s| s.repose_row(row, |pose, _| pose.rot = q));
                self.owner_changed(row);
            }
            PlacementValue::Pin(p) => match p {
                Some(p) => {
                    let pin = ScreenPin {
                        anchor: p.anchor,
                        offset: p.offset,
                        scale: p.scale,
                    };
                    if !pin.is_valid() {
                        return Err(ReplaySkip::Refused("a pin that is not valid"));
                    }
                    self.pin_row(row, Some(pin));
                }
                None => self.pin_row(row, None),
            },
            PlacementValue::Flags(f) => self.apply_scene_flags(row, f.0, true),
            PlacementValue::Visibility(v) => {
                let visible = match *v {
                    Visibility::Always => Visible::Always,
                    Visibility::EditMode => Visible::EditMode,
                    Visibility::OnDemand => Visible::Shown(false),
                    Visibility::Reveal { trigger, hide_ms } => {
                        let t = self
                            .saved
                            .row_of(trigger)
                            .ok_or(ReplaySkip::UnknownPid(trigger))?;
                        let (ContentRef::Native(item), ContentRef::Native(by)) = (
                            self.shell.placements.content[row as usize],
                            self.shell.placements.content[t as usize],
                        ) else {
                            return Err(ReplaySkip::Refused("only an element reveals an element"));
                        };
                        self.set_reveal(item, by, hide_ms);
                        return Ok(());
                    }
                };
                self.set_row_visible(row, visible);
            }
            PlacementValue::Layer(l) => self.set_row_layer(row, *l),
            PlacementValue::Group(g) => self.replay_group(row, *g),
            PlacementValue::Summary(_) | PlacementValue::Content(_) | PlacementValue::Room(_) => {
                return Err(ReplaySkip::NotOnStage);
            }
        }
        Ok(())
    }

    fn replay_body(&mut self, row: Row, change: impl FnOnce(&mut Self)) {
        change(self);
        if self.is_graph_body(row) {
            self.restore_body(row);
        }
    }

    fn replay_pos(&mut self, row: Row, p: [f64; 3]) {
        if self.set_tile_authored(row, Some(p), None)
            || self.is_screen_workspace(self.shell.placements.workspace[row as usize])
        {
            return;
        }
        self.replay_body(row, |s| {
            let at = s.shell.placements.resolved[row as usize].pos;
            if at[2] != p[2] {
                s.repose_row(row, |pose, _| pose.pos[2] = p[2]);
            }
            let (target, _) = s.wanted_box(row);
            s.move_row(row, p[0] + (at[0] - target[0]), p[1] + (at[1] - target[1]));
        });
        self.owner_changed(row);
    }

    fn replay_natural(&mut self, row: Row, n: [f32; 2]) {
        if self.set_tile_authored(row, None, Some(n)) {
            return;
        }
        let (centre, _) = self.wanted_box(row);
        let pinned = self.is_screen_workspace(self.shell.placements.workspace[row as usize]);
        self.replay_body(row, |s| s.resize_row(row, n, centre));
        if pinned {
            self.place_resized_pin(row);
        }
        if self.is_graph_body(row) {
            self.body_resized(row);
        }
        self.owner_changed(row);
    }

    fn owner_changed(&mut self, row: Row) {
        if let ContentRef::Native(item) = self.shell.placements.content[row as usize]
            && self.is_owner(item)
        {
            self.owner_moved(item);
        }
    }

    fn repose_row(
        &mut self,
        row: Row,
        change: impl FnOnce(&mut crate::shell::placements::Pose, &mut [f32; 3]),
    ) {
        self.hold_back_row(row);
        let h = self.shell.placements.half_ext[row as usize];
        let b = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]);
        self.damage_row(row, &b);
        let pl = &mut self.shell.placements;
        let i = row as usize;
        change(&mut pl.resolved[i], &mut pl.half_ext[i]);
        pl.refresh_bounds(row);
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        self.shell
            .mark_placements_changed(self.shell.placements.workspace[i]);
        self.damage_row(row, &b);
        if let ContentRef::Native(item) = self.shell.placements.content[i] {
            self.publish_card_plane(item);
        }
    }

    pub(crate) fn place_row_box(
        &mut self,
        row: Row,
        pose: crate::shell::placements::Pose,
        half: [f32; 3],
    ) {
        let i = row as usize;
        if self.shell.placements.resolved[i] != pose || self.shell.placements.half_ext[i] != half {
            self.repose_row(row, |p, h| {
                *p = pose;
                *h = half;
            });
        }
    }

    pub fn restore_item_group(&mut self, item: ItemId, pid: Pid) {
        if let Some(row) = self.item_row(item) {
            self.replay_group(row, Some(pid));
        }
    }

    fn replay_group(&mut self, row: Row, group: Option<Pid>) {
        match group {
            Some(pid) => {
                let g = match self.shell.groups.with_pid(pid) {
                    Some(g) => {
                        self.shell.groups.join(row, g);
                        g
                    }
                    None => self.shell.groups.make(&[row], Some(pid)),
                };
                self.set_body_group(row, Some(g));
            }
            None => {
                if self.shell.groups.leave(row).is_some() {
                    self.set_body_group(row, None);
                }
            }
        }
    }

    fn replay_stack(
        &mut self,
        row: Row,
        pid: Pid,
        to: u8,
        to_pid: Pid,
        at: &ZAt,
    ) -> Result<(), ReplaySkip> {
        if self.row_workspace(row) != to {
            let what = match self.shell.placements.content[row as usize] {
                ContentRef::Native(item) => Moved::Item(item),
                ContentRef::Window(window) => Moved::Window(window),
                ContentRef::None => {
                    return Err(ReplaySkip::Refused("a placement that shows nothing"));
                }
            };
            self.carry_out_workspace_move(&WorkspaceMove {
                command: 0,
                to,
                to_pid: Some(to_pid),
                landing: None,
                placements: vec![MovedPlacement {
                    what,
                    pid: Some(pid),
                }],
            });
        }
        let ws = self.shell.placements.workspace[row as usize];
        self.screen.order_layers(&mut self.shell, ws);
        let Some(w) = self.shell.workspaces.get(ws as usize) else {
            return Ok(());
        };
        let layer = self.row_layer(row);
        let others: Vec<Row> = w.z_list.iter().copied().filter(|&r| r != row).collect();
        let below = others
            .iter()
            .filter(|&&r| self.row_layer(r) < layer)
            .count();
        let top = others
            .iter()
            .filter(|&&r| self.row_layer(r) <= layer)
            .count();
        let index = match at {
            ZAt::Top => top,
            ZAt::Bottom => below,
            ZAt::Above(q) => match self
                .saved
                .row_of(*q)
                .and_then(|q| others.iter().position(|&r| r == q))
            {
                Some(k) => (k + 1).clamp(below, top),
                None => top,
            },
        };
        self.shell.place_in_stack(row, index);
        let h = self.shell.placements.half_ext[row as usize];
        self.damage_row(
            row,
            &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]),
        );
        Ok(())
    }

    fn replay_member(&mut self, np: &NewPlacement, out: &mut Replayed) -> Result<(), ReplaySkip> {
        let p = &np.placement;
        if self.saved.row_of(p.pid).is_some() {
            return Err(ReplaySkip::Refused("already placed"));
        }
        let Content::Member { owner, key, .. } = &p.content else {
            return Err(ReplaySkip::NotOnStage);
        };
        let Some(ContentRef::Native(owner)) = self
            .saved
            .row_of(*owner)
            .map(|r| self.shell.placements.content[r as usize])
        else {
            return Err(ReplaySkip::NotOnStage);
        };
        let Some(card) = self.cards.card(owner, *key) else {
            return Err(ReplaySkip::NotOnStage);
        };
        let Some(row) = self.item_row(card) else {
            return Err(ReplaySkip::NotOnStage);
        };
        if !(p.pos.is_finite() && p.natural.iter().all(|v| v.is_finite() && *v > 0.0)) {
            return Err(ReplaySkip::Refused("a position or size that is not finite"));
        }
        let before = self.seen(row);
        let _ = self.cards.make_member(card);
        let [x, y, _] = p.pos.to_units();
        self.saved.set_pid(row, p.pid, ([x, y], p.natural));
        self.replay_natural(row, p.natural);
        self.replay_pos(row, p.pos.to_units());
        out.touched(before);
        out.touched(self.seen(row));
        Ok(())
    }
}

impl<H: Host> Stage<H> {
    pub fn presentation_item(
        &mut self,
        workspace: u8,
        pid: Pid,
        pose: lince_wire::Pose,
        half: [f32; 3],
    ) -> Option<ItemId> {
        let item = self.add_item_quiet(
            workspace,
            pose,
            half,
            0,
            crate::shell::placements::Authority::Authored,
        )?;
        self.set_item_pid(item, pid);
        if let Some(row) = self.item_row(item) {
            self.shell.placements.flags[row as usize] |=
                crate::shell::placements::pl_flags::PRESENTATION;
        }
        self.set_item_flags(
            item,
            lince_scene::PlacementFlags(
                lince_scene::PlacementFlags::NON_INTERACTIVE
                    | lince_scene::PlacementFlags::FLOATING,
            ),
        );
        Some(item)
    }

    pub fn place_presentation(&mut self, item: ItemId, pose: lince_wire::Pose, half: [f32; 3]) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        let i = row as usize;
        if self.shell.placements.flags[i] & crate::shell::placements::pl_flags::PRESENTATION == 0 {
            return;
        }
        self.place_row_box(row, pose, half);
    }
}
