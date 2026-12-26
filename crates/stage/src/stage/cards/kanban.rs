mod flat;
mod spatial;
use super::*;
use crate::shell::placements::{ContentRef, pl_flags};
use lince_scene::Pid;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq)]
pub struct ColumnArea {
    pub owner: ItemId,
    pub key: u32,
    pub id: AreaId,
    pub spec: AreaSpec,
    pub frame: Option<Pose>,
    pub oriented: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardPoint {
    pub row: Row,
    pub owner: ItemId,
    pub item: ItemId,
    pub key: u64,
    pub record: u64,
    pub centre: [f64; 3],
    pub areas: Vec<ColumnArea>,
    pub picked: Option<(ItemId, [f64; 3])>,
}

#[derive(Clone, Debug)]
pub struct CardGesture {
    pub press: u64,
    pub point: CardPoint,
    pub released: bool,
    pub alive: Arc<AtomicBool>,
    pub deadline: Instant,
}

#[derive(Clone)]
pub struct Observer {
    pub contains: fn(&ColumnArea, [f64; 3]) -> bool,
    pub post: Arc<dyn Fn(CardGesture) + Send + Sync>,
}

impl std::fmt::Debug for Observer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KanbanObserver").finish_non_exhaustive()
    }
}

struct Column {
    board: Pid,
    observe: Observer,
}

struct Drag {
    view: u32,
    row: Row,
    board: Pid,
    gesture: CardGesture,
}

#[derive(Default)]
pub(super) struct Watch {
    columns: HashMap<ItemId, Column>,
    planes: HashMap<ItemId, spatial::Plane>,
    flat_edges: HashMap<ItemId, bool>,
    held_plane: Option<spatial::HeldPlane>,
    drag: Option<Drag>,
    released: Option<(Pid, u32, Arc<AtomicBool>)>,
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch")
            .field("columns", &self.columns.len())
            .finish_non_exhaustive()
    }
}

impl<H: Host> Stage<H> {
    pub fn watch_kanban_column(&mut self, owner: ItemId, board: Pid, observer: Option<Observer>) {
        if self
            .cards
            .kanban
            .drag
            .as_ref()
            .is_some_and(|d| d.board == board)
            || self
                .cards
                .kanban
                .released
                .as_ref()
                .is_some_and(|r| r.0 == board)
        {
            self.cancel_kanban_drag();
        }
        if let Some(observe) = observer {
            self.cards
                .kanban
                .columns
                .insert(owner, Column { board, observe });
        } else {
            self.cards.kanban.columns.remove(&owner);
        }
    }

    pub(crate) fn cancel_kanban_view(&mut self, view: u32) {
        if self
            .cards
            .kanban
            .drag
            .as_ref()
            .is_some_and(|d| d.view == view)
            || self
                .cards
                .kanban
                .released
                .as_ref()
                .is_some_and(|r| r.1 == view)
        {
            self.cancel_kanban_drag();
        }
    }

    pub(crate) fn cancel_kanban_owner(&mut self, item: ItemId) {
        if self.cards.kanban.columns.contains_key(&item) {
            self.cancel_kanban_drag();
        }
    }

    pub(crate) fn cancel_kanban_drag(&mut self) {
        if let Some((_, _, alive)) = self.cards.kanban.released.take() {
            alive.store(false, Ordering::Release);
        }
        if let Some(drag) = self.cards.kanban.drag.take() {
            drag.gesture.alive.store(false, Ordering::Release);
            self.restore_kanban_plane();
        }
    }

    fn kanban_point(&self, row: Row, view: u32) -> Option<(Pid, CardPoint)> {
        let view_data = self.shell.views.get(view as usize)?;
        let spatial = self.is_spatial(view);
        if view_data.preview
            || view_data.is_hole()
            || view_data.is_overlay()
            || !self.seat.moving.is_empty()
            || self.is_graph_body(row)
            || self.tiled_member(row)
        {
            return None;
        }
        let slots = &self.shell.placements;
        let eligible = |r: usize| {
            let pose = slots.resolved[r];
            slots.workspace[r] == view_data.workspace
                && slots.flags[r] & pl_flags::LIVE_SLOT != 0
                && slots.flags[r]
                    & (pl_flags::HIDDEN | pl_flags::REMOVED | pl_flags::PINNED | pl_flags::ANCHORED)
                    == 0
                && (spatial || (pose.pos[2] == 0.0 && !pose.is_rotated()))
                && pose.pos.iter().all(|x| x.is_finite())
                && pose.rot.iter().all(|x| x.is_finite())
                && pose.scale.is_finite()
                && pose.scale > 0.0
        };
        if !eligible(row as usize) {
            return None;
        }
        let ContentRef::Native(item) = slots.content[row as usize] else {
            return None;
        };
        let owner = *self.cards.owner_of.get(&item)?;
        let board = self.cards.kanban.columns.get(&owner)?.board;
        if !eligible(self.item_row(owner)? as usize) {
            return None;
        }
        let card = self
            .cards
            .owners
            .get(&owner)?
            .cards
            .iter()
            .find(|c| c.item == item && !c.member)?;
        if self.cards.owners.values().any(|o| {
            o.cards.iter().any(|c| {
                c.item != item
                    && c.record == card.record
                    && self
                        .item_row(c.item)
                        .is_some_and(|r| slots.workspace[r as usize] == view_data.workspace)
            })
        }) {
            return None;
        }
        let mut areas = Vec::new();
        if spatial {
            for (&item, plane) in &self.cards.kanban.planes {
                let Some(r) = self.item_row(item) else {
                    continue;
                };
                if slots.workspace[r as usize] != view_data.workspace || !eligible(r as usize) {
                    continue;
                }
                if let Some((id, frame, spec)) = &plane.installed {
                    if *frame != slots.resolved[r as usize] || !spec.active {
                        continue;
                    }
                    if areas.len() >= 256 {
                        return None;
                    }
                    areas.push(ColumnArea {
                        owner: item,
                        key: 0,
                        id: *id,
                        spec: spec.clone(),
                        frame: Some(*frame),
                        oriented: true,
                    });
                }
            }
        }
        for (&area_owner, group) in &self.cards.owners {
            let Some(r) = self.item_row(area_owner) else {
                continue;
            };
            if slots.workspace[r as usize] != view_data.workspace {
                continue;
            }
            for (key, id, definition) in &group.areas {
                let Some(spec) = self.inner_area(area_owner, definition) else {
                    continue;
                };
                if !spec.active {
                    continue;
                }
                if areas.len() >= 256 {
                    return None;
                }
                if !spatial
                    && self
                        .cards
                        .kanban
                        .columns
                        .get(&area_owner)
                        .is_some_and(|c| c.board == board)
                    && !eligible(r as usize)
                {
                    return None;
                }
                if spatial
                    && self.cards.kanban.columns.contains_key(&area_owner)
                    && let Some(area) = self.flat_kanban_area(area_owner, *key, *id, definition)
                {
                    areas.push(area);
                } else {
                    areas.push(ColumnArea {
                        owner: area_owner,
                        key: *key,
                        id: *id,
                        spec,
                        frame: None,
                        oriented: false,
                    });
                }
            }
        }
        if spatial && !areas.iter().any(|a| a.owner == owner && a.frame.is_some()) {
            return None;
        }
        areas.sort_unstable_by_key(|a| a.id);
        Some((
            board,
            CardPoint {
                row,
                owner,
                item,
                key: card.key,
                record: card.record,
                centre: slots.resolved[row as usize].pos,
                areas,
                picked: None,
            },
        ))
    }

    pub(crate) fn kanban_pressed(&mut self, row: Row, view: u32, press: u64, pos: [f64; 2]) {
        let Some((board, mut point)) = self.kanban_point(row, view) else {
            return;
        };
        if self.is_spatial(view) {
            let Some((held, centre, pointer)) = self.pickup_kanban_plane(board, &point, view, pos)
            else {
                return;
            };
            point.centre = centre;
            point.picked = Some((point.owner, pointer));
            self.stop_row_slide(row);
            self.cards.kanban.held_plane = Some(held);
        }
        let gesture = CardGesture {
            press,
            point,
            released: false,
            alive: Arc::new(AtomicBool::new(true)),
            deadline: Instant::now() + Duration::from_secs(30),
        };
        (self.cards.kanban.columns[&gesture.point.owner].observe.post)(gesture.clone());
        self.cards.kanban.drag = Some(Drag {
            view,
            row,
            board,
            gesture,
        });
    }

    pub(crate) fn kanban_released(&mut self, row: Row, view: u32, output: usize, pos: [f64; 2]) {
        let Some(mut drag) = self.cards.kanban.drag.take() else {
            return;
        };
        let next = self.kanban_point(row, view).and_then(|(board, mut p)| {
            if let Some(held) = &self.cards.kanban.held_plane {
                let (owner, _, centre, pointer) =
                    self.kanban_plane_target(held, view, output, pos)?;
                p.centre = centre;
                p.picked = Some((owner, pointer));
            }
            Some((board, p))
        });
        let accepted = drag.row == row
            && drag.view == view
            && Instant::now() < drag.gesture.deadline
            && self.view_at(output, pos).is_some_and(|(v, _)| v == view)
            && next.as_ref().is_some_and(|(board, p)| {
                *board == drag.board
                    && p.item == drag.gesture.point.item
                    && p.owner == drag.gesture.point.owner
                    && p.key == drag.gesture.point.key
                    && p.record == drag.gesture.point.record
                    && p.areas == drag.gesture.point.areas
                    && p.centre != drag.gesture.point.centre
            });
        if accepted && let Some((_, point)) = next {
            if point.picked.is_none()
                && point.areas.iter().any(|area| {
                    area.key == 0
                        && area.owner != point.owner
                        && self
                            .cards
                            .kanban
                            .columns
                            .get(&area.owner)
                            .is_some_and(|column| {
                                column.board == drag.board
                                    && (column.observe.contains)(area, point.centre)
                            })
                })
            {
                let [x, y, _] = drag.gesture.point.centre;
                self.stop_row_slide(row);
                self.move_item(point.item, x, y);
            }
            drag.gesture.released = true;
            drag.gesture.point = point;
            self.cards.kanban.released = Some((drag.board, view, drag.gesture.alive.clone()));
            let observe = &self.cards.kanban.columns[&drag.gesture.point.owner].observe;
            (observe.post)(drag.gesture);
        } else {
            drag.gesture.alive.store(false, Ordering::Release);
        }
    }
}
