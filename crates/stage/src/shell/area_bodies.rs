use crate::host::Host;
use crate::shell::DynState;
use crate::shell::placements::{Authority, ContentRef, Pose, Row, pl_flags};
use crate::stage::Stage;
use crate::stage::input::Grab;
use lince_scene::{PlacementFlags, PlacementValue, SceneOp, TileMode, WorldPos};
use lince_wire::{BodyKind, BodySpec, ItemId, Reach};
use std::collections::HashMap;

const MOVED: f64 = 0.01;

const NOT_ON_CANVAS: u32 = PlacementFlags::MINIMISED
    | PlacementFlags::MAXIMISED
    | PlacementFlags::FULLSCREEN
    | PlacementFlags::WINDOWED_FULLSCREEN
    | PlacementFlags::SCRATCH
    | PlacementFlags::NON_INTERACTIVE;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Enrolled {
    content: ContentRef,
    at: [f64; 2],
}

#[derive(Debug, Default)]
pub(crate) struct AreaBodies {
    pub rows: HashMap<Row, Enrolled>,
    leaving: HashMap<Row, Enrolled>,
    records: HashMap<ItemId, u64>,
    pub on: Vec<u8>,
    dirty: Vec<u8>,
    awake: bool,
    pub counts: [u64; 3],
}

impl AreaBodies {
    pub(crate) fn mark(&mut self, ws: u8) {
        if !self.dirty.contains(&ws) {
            self.dirty.push(ws);
        }
    }

    pub(crate) fn touch(&mut self, ws: u8) {
        if !self.on.is_empty() && self.on.contains(&ws) && !self.dirty.contains(&ws) {
            self.dirty.push(ws);
        }
    }

    pub(crate) fn record(&self, item: ItemId) -> Option<u64> {
        self.records.get(&item).copied()
    }

    pub(crate) fn is_body(&self, row: Row) -> bool {
        self.rows.contains_key(&row) || self.leaving.contains_key(&row)
    }

    pub(crate) fn forget(&mut self, row: Row, item: ItemId) -> bool {
        self.records.remove(&item);
        self.leaving.remove(&row);
        self.rows.remove(&row).is_some()
    }
}

pub(crate) fn reach_box(
    centre: [f64; 2],
    half: [f64; 2],
    reach: Reach,
    scale: f64,
) -> Option<[f64; 4]> {
    let grown = match reach {
        Reach::Unlimited => return None,
        Reach::Square { radius } => {
            let side = half[0].max(half[1]) + (radius * scale).max(0.0);
            [side, side]
        }
        Reach::Shape { radius } => [
            half[0] + (radius * scale).max(0.0),
            half[1] + (radius * scale).max(0.0),
        ],
    };
    Some([
        centre[0] - grown[0],
        centre[1] - grown[1],
        centre[0] + grown[0],
        centre[1] + grown[1],
    ])
}

pub(crate) fn meets(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

pub(crate) fn reached(reaches: &[Option<[f64; 4]>], b: &[f64; 4]) -> bool {
    reaches.iter().any(|r| match r {
        None => true,
        Some(a) => meets(a, b),
    })
}

impl<H: Host> Stage<H> {
    pub fn set_item_record(&mut self, item: ItemId, record: Option<u64>) {
        let b = &mut self.shell.area_bodies;
        let changed = match record {
            Some(r) => b.records.insert(item, r) != Some(r),
            None => b.records.remove(&item).is_some(),
        };
        if changed
            && let Some(row) = self.item_row(item)
            && self.shell.area_bodies.rows.contains_key(&row)
        {
            self.body_record(row, record);
        }
    }

    pub fn area_bodies(&self) -> (usize, [u64; 3]) {
        (
            self.shell.area_bodies.rows.len(),
            self.shell.area_bodies.counts,
        )
    }

    pub(crate) fn area_row_in_hand(&self, row: Row) -> bool {
        matches!(self.seat.grab, Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row)
            || self.seat.moving.iter().any(|m| m.0 == row)
            || self.seat.resizing.iter().any(|m| m.0 == row)
    }

    pub(crate) fn area_body_eligible(&self, row: Row, enrolled: bool) -> bool {
        let pl = &self.shell.placements;
        let i = row as usize;
        if i >= pl.flags.len()
            || pl.flags[i]
                & (pl_flags::REMOVED
                    | pl_flags::HIDDEN
                    | pl_flags::PINNED
                    | pl_flags::ANCHORED
                    | pl_flags::DRAWN_AREA)
                != 0
        {
            return false;
        }
        let ContentRef::Native(item) = pl.content[i] else {
            return false;
        };
        let pose = pl.resolved[i];
        if !enrolled
            && (pl.authority[i] != Authority::Authored
                || (pose.scale - 1.0).abs() > 1e-6
                || pose.is_rotated()
                || pose.pos[2] != 0.0)
        {
            return false;
        }
        if self.shell.tiling.bits(row) & NOT_ON_CANVAS != 0
            || self.shell.tiling.strip_rows.contains(&row)
        {
            return false;
        }
        self.saved.pid(row).is_some()
            && self.row_layer(row) == 0
            && !self.cards.is_card(item)
            && !self.is_owner(item)
            && self.backing_pair(row).is_none()
    }

    pub(crate) fn hold_drag_body(&mut self, row: Row) {
        let i = row as usize;
        if !self.is_graph_body(row)
            && let ContentRef::Native(item) = self.shell.placements.content[i]
            && self.shell.area_bodies.record(item).is_some()
            && self
                .shell
                .area_bodies
                .on
                .contains(&self.shell.placements.workspace[i])
            && self.area_body_eligible(row, false)
        {
            self.area_body_enrol(row);
        }
        if self.is_graph_body(row) {
            let placing = self.shell.area_bodies.is_body(row)
                && (self.workspace_mode(self.row_workspace(row))
                    == crate::input::gesture::Mode::Edit
                    || matches!(self.seat.grab, Grab::Resize { .. }));
            self.hold_body(row, placing);
        }
    }

    fn area_body_enrol(&mut self, row: Row) {
        let i = row as usize;
        let pl = &self.shell.placements;
        let (pose, h, content) = (pl.resolved[i], pl.half_ext[i], pl.content[i]);
        let kind = if self.shell.tiling.bits(row) & PlacementFlags::WORLD_PINNED != 0 {
            BodyKind::Pinned
        } else {
            BodyKind::Dynamic
        };
        let group = self.shell.groups.of(row);
        let b = &mut self.shell.area_bodies;
        let at = b
            .leaving
            .remove(&row)
            .map_or([pose.pos[0], pose.pos[1]], |e| e.at);
        b.rows.insert(row, Enrolled { content, at });
        b.counts[0] += 1;
        let record = match content {
            ContentRef::Native(item) => b.records.get(&item).copied(),
            _ => None,
        };
        let body = BodySpec {
            pose: Pose { scale: 1.0, ..pose },
            size: [f64::from(2.0 * h[0]), f64::from(2.0 * h[1])],
            kind,
            group,
            record,
            source: None,
            flags: 0,
        };
        self.body_enrolled(row, body);
    }

    pub(crate) fn area_body_leave(&mut self, row: Row) {
        let Some(e) = self.shell.area_bodies.rows.remove(&row) else {
            return;
        };
        self.shell.area_bodies.leaving.insert(row, e);
        self.shell.area_bodies.counts[1] += 1;
        self.body_dismissed(row);
        for s in self.snaps.iter_mut().flatten() {
            s.poses.retain(|p| p.0 != row);
        }
        if (self.shell.placements.resolved[row as usize].scale - 1.0).abs() > 1e-6 {
            self.set_area_scale(row, 1.0);
        }
    }

    pub(crate) fn area_body_leave_item(&mut self, item: ItemId) {
        if self.shell.area_bodies.rows.is_empty() {
            return;
        }
        if let Some(row) = self.item_row(item) {
            self.area_body_leave(row);
        }
    }

    pub(crate) fn area_bodies_leave(&mut self, ws: u8) {
        if self.shell.area_bodies.rows.is_empty() {
            return;
        }
        let pl = &self.shell.placements;
        let mut rows: Vec<Row> = self
            .shell
            .area_bodies
            .rows
            .keys()
            .copied()
            .filter(|&r| pl.workspace.get(r as usize) == Some(&ws))
            .collect();
        rows.sort_unstable();
        for row in rows {
            self.area_body_leave(row);
        }
    }

    pub(crate) fn area_body_placed(&mut self, row: Row) {
        if self.shell.area_bodies.rows.contains_key(&row) {
            self.body_resized(row);
            self.body_placed(row);
        } else if let Some(&ws) = self.shell.placements.workspace.get(row as usize) {
            self.shell.area_bodies.touch(ws);
        }
    }

    pub(crate) fn area_bodies_removed(&mut self, rows: &[Row]) {
        if self.shell.area_bodies.leaving.is_empty() {
            return;
        }
        let mut ops = Vec::new();
        for &row in rows {
            let Some(e) = self.shell.area_bodies.leaving.remove(&row) else {
                continue;
            };
            let i = row as usize;
            let pl = &self.shell.placements;
            if i >= pl.flags.len()
                || pl.flags[i] & pl_flags::REMOVED != 0
                || pl.content[i] != e.content
                || self.is_graph_card(row)
            {
                continue;
            }
            for s in self.snaps.iter_mut().flatten() {
                s.poses.retain(|p| p.0 != row);
            }
            if self.tiled_member(row) {
                self.shell.tiling.touch(self.shell.placements.workspace[i]);
                continue;
            }
            if (self.shell.placements.resolved[i].scale - 1.0).abs() > 1e-6 {
                self.set_area_scale(row, 1.0);
            }
            self.area_body_saved(row, e.at, &mut ops);
        }
        self.area_bodies_save(ops);
    }

    fn area_body_saved(&self, row: Row, at: [f64; 2], ops: &mut Vec<SceneOp>) -> [f64; 2] {
        let i = row as usize;
        let p = self.shell.placements.resolved[i].pos;
        if ((p[0] - at[0]).abs() < MOVED && (p[1] - at[1]).abs() < MOVED)
            || self.tiled_member(row)
            || self.is_screen_workspace(self.shell.placements.workspace[i])
        {
            return at;
        }
        if let Some(pid) = self.saved.pid(row) {
            ops.push(SceneOp::SetPlacement {
                pid,
                value: PlacementValue::Pos(WorldPos::from_units([p[0], p[1], p[2]])),
            });
        }
        [p[0], p[1]]
    }

    fn area_bodies_save(&mut self, ops: Vec<SceneOp>) {
        self.shell.area_bodies.counts[2] += ops.len() as u64;
        self.save_unattended(ops);
    }

    fn area_body_look(&mut self, row: Row, reaches: &[Option<[f64; 4]>]) {
        let i = row as usize;
        let pl = &self.shell.placements;
        if i >= pl.flags.len() {
            return;
        }
        let enrolled = self.shell.area_bodies.rows.contains_key(&row);
        let wanted = reached(reaches, &[pl.bx0[i], pl.by0[i], pl.bx1[i], pl.by1[i]])
            && self.area_body_eligible(row, enrolled);
        if wanted == enrolled || self.area_row_in_hand(row) || self.awaits_layout(row) {
            return;
        }
        if wanted {
            self.area_body_enrol(row);
        } else {
            self.area_body_leave(row);
        }
    }

    fn area_bodies_review(&mut self, ws: u8) {
        let tiled = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .is_some_and(|s| s.mode != TileMode::Off);
        let reaches = if tiled || self.is_screen_workspace(ws) {
            Vec::new()
        } else {
            self.drawn_reaches(ws)
        };
        self.shell.area_bodies.on.retain(|&w| w != ws);
        if reaches.is_empty() {
            self.area_bodies_leave(ws);
            return;
        }
        self.shell.area_bodies.on.push(ws);
        let rows: Vec<Row> = self
            .shell
            .workspaces
            .get(ws as usize)
            .map_or_else(Vec::new, |w| w.z_list.clone());
        for row in rows {
            self.area_body_look(row, &reaches);
        }
    }

    pub(crate) fn area_bodies_dropped(&mut self, rows: &[super::saved::Origin]) {
        if self.shell.area_bodies.on.is_empty() {
            return;
        }
        let mut reaches: Option<(u8, Vec<Option<[f64; 4]>>)> = None;
        for &(row, ..) in rows {
            let Some(&ws) = self.shell.placements.workspace.get(row as usize) else {
                continue;
            };
            if !self.shell.area_bodies.on.contains(&ws) {
                continue;
            }
            let p = self.shell.placements.resolved[row as usize].pos;
            if let Some(e) = self.shell.area_bodies.rows.get_mut(&row) {
                e.at = [p[0], p[1]];
            }
            if reaches.as_ref().is_none_or(|r| r.0 != ws) {
                reaches = Some((ws, self.drawn_reaches(ws)));
            }
            if let Some((_, r)) = &reaches {
                self.area_body_look(row, r);
            }
        }
    }

    fn area_bodies_rest(&mut self) {
        let mut ops = Vec::new();
        for ws in self.shell.area_bodies.on.clone() {
            let reaches = self.drawn_reaches(ws);
            let pl = &self.shell.placements;
            let mut rows: Vec<Row> = self
                .shell
                .area_bodies
                .rows
                .keys()
                .copied()
                .filter(|&r| pl.workspace.get(r as usize) == Some(&ws))
                .collect();
            rows.sort_unstable();
            for row in rows {
                if self.area_row_in_hand(row) || self.awaits_layout(row) {
                    continue;
                }
                let Some(at) = self.shell.area_bodies.rows.get(&row).map(|e| e.at) else {
                    continue;
                };
                let now = self.area_body_saved(row, at, &mut ops);
                if let Some(e) = self.shell.area_bodies.rows.get_mut(&row) {
                    e.at = now;
                }
                self.area_body_look(row, &reaches);
            }
        }
        self.area_bodies_save(ops);
    }

    pub(crate) fn area_bodies_due(&mut self) -> bool {
        let b = &self.shell.area_bodies;
        if b.dirty.is_empty() && b.rows.is_empty() && !b.awake {
            return false;
        }
        let mut any = false;
        for ws in std::mem::take(&mut self.shell.area_bodies.dirty) {
            self.area_bodies_review(ws);
            any = true;
        }
        let awake = self.shell.area_bodies.on.iter().any(|&ws| {
            self.shell
                .workspaces
                .get(ws as usize)
                .is_some_and(|w| w.dynamics == DynState::Awake)
        });
        let was = std::mem::replace(&mut self.shell.area_bodies.awake, awake);
        if was && !awake {
            self.area_bodies_rest();
            any = true;
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn an_edit_drop_stays_put_even_if_edit_mode_closes_before_the_receipt() {
        use crate::harness::{NullStageConfig, spawn_null};
        use lince_wire::DynCmd;

        let (ends, _content, mut dynamics) = lince_wire::channels().unwrap();
        let (stage, _, row) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let item = s
                .add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [120., 80., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            let row = s.item_row(item).unwrap();
            s.area_body_enrol(row);
            s.set_workspace_edit_mode(ws, true);
            s.hold_drag_body(row);
            s.set_workspace_edit_mode(ws, false);
            s.finish_body(row, true);
            s.hold_drag_body(row);
            s.finish_body(row, true);
            s.flush_links();
            row
        })
        .unwrap();
        let drops: Vec<_> = std::iter::from_fn(|| dynamics.cmd_rx.recv())
            .filter(|cmd| matches!(cmd, DynCmd::DropAtRest { .. } | DynCmd::Release { .. }))
            .collect();
        assert_eq!(drops, [DynCmd::DropAtRest { row }, DynCmd::Release { row }]);
        stage.stop().unwrap();
    }

    #[test]
    fn a_reach_is_the_rectangle_grown_by_its_radius_in_world_units() {
        let (c, h) = ([50.0, 20.0], [100.0, 50.0]);
        assert_eq!(reach_box(c, h, Reach::Unlimited, 2.0), None);
        assert_eq!(
            reach_box(c, h, Reach::Shape { radius: 10.0 }, 2.0),
            Some([-70.0, -50.0, 170.0, 90.0])
        );
        assert_eq!(
            reach_box(c, h, Reach::Square { radius: 10.0 }, 2.0),
            Some([-70.0, -100.0, 170.0, 140.0])
        );
        assert_eq!(
            reach_box(c, h, Reach::Shape { radius: -5.0 }, 1.0),
            Some([-50.0, -30.0, 150.0, 70.0])
        );
    }

    #[test]
    fn a_box_is_reached_when_it_meets_a_reach_or_one_is_everywhere() {
        let near = [0.0, 0.0, 10.0, 10.0];
        assert!(meets(&near, &[10.0, 10.0, 20.0, 20.0]), "touching counts");
        assert!(!meets(&near, &[10.5, 0.0, 20.0, 10.0]));
        assert!(!reached(&[], &near), "no drawn Area reaches nothing");
        assert!(reached(&[Some([100.0, 100.0, 200.0, 200.0]), None], &near));
        assert!(!reached(&[Some([100.0, 100.0, 200.0, 200.0])], &near));
        assert!(reached(
            &[
                Some([100.0, 100.0, 200.0, 200.0]),
                Some([5.0, 5.0, 6.0, 6.0])
            ],
            &near
        ));
    }

    #[test]
    fn a_touch_marks_only_a_workspace_with_a_drawn_area_on() {
        let mut b = AreaBodies::default();
        b.touch(3);
        assert!(
            b.dirty.is_empty(),
            "no drawn Area anywhere: nothing is marked"
        );
        b.mark(3);
        b.mark(3);
        assert_eq!(b.dirty, vec![3]);
        b.dirty.clear();
        b.on.push(3);
        b.touch(4);
        b.touch(3);
        b.touch(3);
        assert_eq!(b.dirty, vec![3]);
    }

    #[test]
    fn a_forgotten_row_keeps_nothing_and_says_whether_dynamics_holds_its_body() {
        let mut b = AreaBodies::default();
        let e = Enrolled {
            content: ContentRef::Native(7),
            at: [1.0, 2.0],
        };
        b.rows.insert(5, e);
        b.leaving.insert(6, e);
        b.records.insert(7, 42);
        assert!(b.is_body(5) && b.is_body(6) && !b.is_body(9));
        assert!(b.forget(5, 7), "a body: its RemoveBody is still to send");
        assert!(!b.forget(6, 8), "leaving: its RemoveBody was sent");
        assert!(!b.is_body(5) && !b.is_body(6) && b.records.is_empty());
    }
}
