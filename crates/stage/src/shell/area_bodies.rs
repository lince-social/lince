//! Items a drawn Area makes bodies (the product's `area_effects.rs`: a drawn Area's forces,
//! sorting, size multiplier and immunity act on every item of the canvas, not only on cards;
//! DECISIONS.md DS-130).
//!
//! The rules are Dynamics' (`lince-dynamics`, `areas.rs`) and act on bodies. An owner's cards are
//! bodies already (`stage/cards.rs`); here every other item of the canvas the user placed gets a
//! body **only while a drawn Area that is on can reach it**, and loses it when none can:
//!
//! - **Who:** an element of a canvas workspace that is saved (it has a persistent id), shown, on
//!   the canvas's own layer, lying flat and unscaled, whose box meets the reach of a drawn Area of
//!   its workspace that is on ([`reach_box`]; every such element for a reach that is unlimited).
//!   Never: a program window, a card (its owner's), an owner or an Area element, a container or a
//!   member of one, a tiled workspace's elements, anything pinned to the screen or to a window,
//!   minimised, maximised, fullscreen, a scratch item, a tab strip, or one that ignores input.
//!   An element fixed in the world (`PlacementFlags::WORLD_PINNED`) is a pinned body: it pushes
//!   and is never moved (R27).
//! - **When it is looked at:** when a drawn Area comes, goes, moves or changes, when an element
//!   is added, named, shown, hidden or moved to another workspace, when the user drops one, and
//!   once when the world comes to rest. Each of those is a mark ([`AreaBodies::mark`],
//!   [`AreaBodies::touch`]) looked at once at the end of the turn's `on_mail`
//!   ([`Stage::area_bodies_due`]); the user's drop is looked at at once. Nothing runs per frame,
//!   and with no drawn Area on, every hook is one branch.
//! - **Being a body:** `DynCmd::AddBody` with the element's pose and box; its authority is
//!   `Physics` (it glides like a card) and Dynamics' snapshots move it. The pointer holds it,
//!   releases it and resizes it as it does a graph's card (`Stage::is_graph_body` says yes for
//!   it). A body at rest sleeps in Dynamics: rest costs nothing.
//! - **Leaving:** `DynCmd::RemoveBody`, its authority `Authored` again and the Area's scale gone
//!   at once. A snapshot published before Dynamics dropped the body may still name the row, so
//!   it is finished when Dynamics says the body is gone (`DynEvent::Removed`,
//!   [`Stage::area_bodies_removed`]): scrubbed from the held snapshots, its scale put right again
//!   and its place saved.
//! - **Saving:** where an Area left an element is saved when its world comes to rest and when it
//!   stops being a body: `SetPlacement { Pos }` for those that moved, one batch outside every
//!   undo group (an Area's push is no user action).
//! - **Records:** an Area's forces move only the bodies whose Record its filter allows (R44).
//!   The Program names an element's Record with [`Stage::set_item_record`]; an element with none
//!   is sorted, scaled and shielded, and never pulled.

use crate::host::Host;
use crate::shell::DynState;
use crate::shell::placements::{Authority, ContentRef, Pose, Row, pl_flags};
use crate::stage::Stage;
use crate::stage::input::Grab;
use lince_scene::{PlacementFlags, PlacementValue, SceneOp, TileMode, WorldPos};
use lince_wire::{BodyKind, BodySpec, ItemId, Reach};
use std::collections::HashMap;

/// A body that rests less than this far, in world units, from where it was last saved did not
/// move.
const MOVED: f64 = 0.01;

/// The placement states that keep an element from being a body: it is not where the user put
/// it on the canvas, or it is not to be touched.
const NOT_ON_CANVAS: u32 = PlacementFlags::MINIMISED
    | PlacementFlags::MAXIMISED
    | PlacementFlags::FULLSCREEN
    | PlacementFlags::WINDOWED_FULLSCREEN
    | PlacementFlags::SCRATCH
    | PlacementFlags::NON_INTERACTIVE;

/// One element that is a body for a drawn Area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Enrolled {
    /// What the row showed when it became a body: a row given to something else since is left.
    content: ContentRef,
    /// Its centre, world units, when it became a body or was last saved.
    at: [f64; 2],
}

/// The elements drawn Areas made bodies.
#[derive(Debug, Default)]
pub(crate) struct AreaBodies {
    /// The bodies, by row.
    pub rows: HashMap<Row, Enrolled>,
    /// Bodies that stopped being one, until Dynamics says they are gone.
    leaving: HashMap<Row, Enrolled>,
    /// The Record each element shows, as the Program named it.
    records: HashMap<ItemId, u64>,
    /// The workspaces that hold a drawn Area that is on, as the last look found them.
    pub on: Vec<u8>,
    /// The workspaces to look at again at the end of the turn.
    dirty: Vec<u8>,
    /// A world with such bodies was moving when last looked at.
    awake: bool,
    /// Elements made bodies, bodies let go, and places saved.
    pub counts: [u64; 3],
}

impl AreaBodies {
    /// A drawn Area of `ws` came, went, moved or changed (or `ws` may hold one now): the
    /// workspace is looked at again at the end of the turn.
    pub(crate) fn mark(&mut self, ws: u8) {
        if !self.dirty.contains(&ws) {
            self.dirty.push(ws);
        }
    }

    /// Something of `ws` changed that may change who is a body: looked at again at the end of the
    /// turn, when a drawn Area is on there. One branch when none is on anywhere.
    pub(crate) fn touch(&mut self, ws: u8) {
        if !self.on.is_empty() && self.on.contains(&ws) && !self.dirty.contains(&ws) {
            self.dirty.push(ws);
        }
    }

    /// Whether `row` is a body for a drawn Area, or was one Dynamics has not yet said is gone.
    pub(crate) fn is_body(&self, row: Row) -> bool {
        self.rows.contains_key(&row) || self.leaving.contains_key(&row)
    }

    /// Element `item` on `row` goes for good: nothing is kept of it. Whether it was a body
    /// Dynamics still holds (its `RemoveBody` is the caller's to send).
    pub(crate) fn forget(&mut self, row: Row, item: ItemId) -> bool {
        self.records.remove(&item);
        self.leaving.remove(&row);
        self.rows.remove(&row).is_some()
    }
}

/// Where a drawn Area can move or sort items, as a box in world units (x0, y0, x1, y1): the
/// Area's rectangle (`centre` and `half`, world units) grown by its reach, whose radius is in
/// the owner's units (`scale` world units each); `None` for one that reaches everywhere. Never
/// smaller than what Dynamics takes: a square reach is the larger half-side plus the radius both
/// ways, and a drawn shape lies inside its rectangle.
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

/// Whether boxes `a` and `b` (x0, y0, x1, y1) meet; touching counts.
pub(crate) fn meets(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// Whether one of `reaches` (a box each; `None`: everywhere) takes box `b`.
pub(crate) fn reached(reaches: &[Option<[f64; 4]>], b: &[f64; 4]) -> bool {
    reaches.iter().any(|r| match r {
        None => true,
        Some(a) => meets(a, b),
    })
}

impl<H: Host> Stage<H> {
    /// The Record element `item` shows (`None`: none): what an Area's filter is asked about
    /// before its forces move the element (R44). Kept until the element goes; a body hears of a
    /// change at once.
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

    /// How many elements drawn Areas hold as bodies now, and since the start: elements made
    /// bodies, bodies let go, places saved.
    pub fn area_bodies(&self) -> (usize, [u64; 3]) {
        (
            self.shell.area_bodies.rows.len(),
            self.shell.area_bodies.counts,
        )
    }

    /// Whether the pointer has `row`: it is dragged or resized, alone or with what it moves.
    fn area_row_in_hand(&self, row: Row) -> bool {
        matches!(self.seat.grab, Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row)
            || self.seat.moving.iter().any(|m| m.0 == row)
            || self.seat.resizing.iter().any(|m| m.0 == row)
    }

    /// Whether `row` may be a body for a drawn Area (the module's "Who", but for the reach).
    /// `enrolled`: it is one already, so its authority and the Area's scale on it are its body's.
    pub(crate) fn area_body_eligible(&self, row: Row, enrolled: bool) -> bool {
        let pl = &self.shell.placements;
        let i = row as usize;
        if i >= pl.flags.len()
            || pl.flags[i]
                & (pl_flags::REMOVED | pl_flags::HIDDEN | pl_flags::PINNED | pl_flags::ANCHORED)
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
    }

    /// `row` becomes a body of its workspace's world, where and as large as it is.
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

    /// `row` stops being a body for a drawn Area: it is an authored placement again, unscaled.
    /// Nothing for a row that is none.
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

    /// [`Stage::area_body_leave`] for the element `item`: it became something a drawn Area never
    /// moves (an owner, a card, a container or a member of one). One branch while there is no
    /// body.
    pub(crate) fn area_body_leave_item(&mut self, item: ItemId) {
        if self.shell.area_bodies.rows.is_empty() {
            return;
        }
        if let Some(row) = self.item_row(item) {
            self.area_body_leave(row);
        }
    }

    /// Every body of workspace `ws` stops being one (its last drawn Area went or was switched
    /// off, it is tiled now).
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

    /// The Stage put `row` somewhere itself, maybe at another size (an element declared again):
    /// a body rests there, its collider as large; any other element of a workspace with a drawn
    /// Area on is looked at again at the end of the turn.
    pub(crate) fn area_body_placed(&mut self, row: Row) {
        if self.shell.area_bodies.rows.contains_key(&row) {
            self.body_resized(row);
            self.body_placed(row);
        } else if let Some(&ws) = self.shell.placements.workspace.get(row as usize) {
            self.shell.area_bodies.touch(ws);
        }
    }

    /// `DynEvent::Removed`: of these rows, those that stopped being bodies for a drawn Area are
    /// finished — no snapshot names them from now on, so the Area's scale a late one may have
    /// written again goes, and where each rests is saved. A row tiled meanwhile has its tiles
    /// arranged again instead. One branch while none is leaving.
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

    /// The operation that saves where `row` rests, appended to `ops` when that is not `at`, where
    /// it was last saved; where it rests. Tiling and the screen write no position of their own.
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

    /// The places Areas left elements at, saved as one batch that is no undo step.
    fn area_bodies_save(&mut self, ops: Vec<SceneOp>) {
        self.shell.area_bodies.counts[2] += ops.len() as u64;
        self.save_unattended(ops);
    }

    /// Looks at one row against the reaches of its workspace's drawn Areas: it becomes a body, or
    /// stops being one. A row the pointer has is left as it is until it is dropped.
    fn area_body_look(&mut self, row: Row, reaches: &[Option<[f64; 4]>]) {
        let i = row as usize;
        let pl = &self.shell.placements;
        if i >= pl.flags.len() {
            return;
        }
        let enrolled = self.shell.area_bodies.rows.contains_key(&row);
        let wanted = reached(reaches, &[pl.bx0[i], pl.by0[i], pl.bx1[i], pl.by1[i]])
            && self.area_body_eligible(row, enrolled);
        if wanted == enrolled || self.area_row_in_hand(row) {
            return;
        }
        if wanted {
            self.area_body_enrol(row);
        } else {
            self.area_body_leave(row);
        }
    }

    /// Looks at workspace `ws` whole: with no drawn Area on there (or tiled, or a screen's), its
    /// bodies are let go; else every element in reach is a body and every body out of reach is
    /// let go. O(the owners + the workspace's rows), on the events the module names.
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

    /// The user moved or resized these placements (a gesture's end, a size step): each is looked
    /// at now, and where the user left a body is where it was last saved (the action saved it).
    /// One branch while no drawn Area is on.
    pub(crate) fn area_bodies_dropped(&mut self, rows: &[(Row, bool)]) {
        if self.shell.area_bodies.on.is_empty() {
            return;
        }
        let mut reaches: Option<(u8, Vec<Option<[f64; 4]>>)> = None;
        for &(row, _) in rows {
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

    /// The worlds with bodies came to rest: where each body rests is saved, and one no drawn
    /// Area reaches any more is let go.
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
                if self.area_row_in_hand(row) {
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

    /// Once per turn, at the end of `on_mail`: the workspaces marked since are looked at again,
    /// and when the worlds that hold bodies have come to rest, their places are saved. Returns
    /// whether something was done. One branch while no workspace is marked and there is no body.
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
