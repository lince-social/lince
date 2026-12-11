//! Turn-based seeded dungeon shared by the native Kamalie Castle and opt-in Area.
pub const SIDE: usize = 9;
pub const GOAL: (usize, usize) = (SIDE - 2, SIDE - 2);

#[derive(Clone, PartialEq)]
pub struct Room {
    floor: [[bool; SIDE]; SIDE],
    actor: (usize, usize),
    accepted: u32,
    route: u64,
}

impl Room {
    pub fn actor(&self) -> (usize, usize) {
        self.actor
    }

    pub fn generate(mut seed: u64) -> Self {
        let mut room = Self {
            floor: [[false; SIDE]; SIDE],
            actor: (1, 1),
            accepted: 0,
            route: seed,
        };
        room.floor[1][1] = true;
        let mut stack = vec![(1usize, 1usize)];
        while let Some(&(x, y)) = stack.last() {
            let mut candidates = Vec::new();
            for (dx, dy) in [(0, 2), (0, -2), (2, 0), (-2, 0)] {
                let nx = x.wrapping_add_signed(dx);
                let ny = y.wrapping_add_signed(dy);
                if nx < SIDE - 1 && ny < SIDE - 1 && !room.floor[ny][nx] {
                    candidates.push((nx, ny));
                }
            }
            if candidates.is_empty() {
                stack.pop();
            } else {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let (nx, ny) = candidates[(seed >> 32) as usize % candidates.len()];
                room.floor[(y + ny) / 2][(x + nx) / 2] = true;
                room.floor[ny][nx] = true;
                stack.push((nx, ny));
            }
        }
        room
    }

    pub fn step(&mut self, dx: isize, dy: isize) {
        let x = self.actor.0.wrapping_add_signed(dx);
        let y = self.actor.1.wrapping_add_signed(dy);
        if self.actor != GOAL && self.floor.get(y).and_then(|row| row.get(x)) == Some(&true) {
            self.actor = (x, y);
            self.accepted += 1;
            self.route = self.route.wrapping_mul(0x100000001b3) ^ (y * SIDE + x) as u64;
        }
    }

    /// A replay signature of room entities and accepted movement, excluding desktop IDs.
    pub fn signature(&self) -> (u64, u32, u64) {
        let entities = self
            .floor
            .iter()
            .flatten()
            .fold(0u64, |h, &p| h.wrapping_mul(31) ^ u64::from(p));
        (
            entities ^ (self.actor.1 * SIDE + self.actor.0) as u64,
            self.accepted,
            self.route,
        )
    }

    pub fn neighbour(&self) -> Option<(usize, usize)> {
        [(1, 0), (0, 1), (-1, 0), (0, -1)]
            .into_iter()
            .find_map(|(dx, dy)| {
                let mut next = self.clone();
                next.step(dx, dy);
                (next.actor != self.actor).then_some(next.actor)
            })
    }

    pub fn row(&self, y: usize) -> String {
        (0..SIDE)
            .map(|x| {
                if (x, y) == self.actor {
                    '●'
                } else if (x, y) == GOAL {
                    '◇'
                } else if self.floor[y][x] {
                    '·'
                } else {
                    '■'
                }
            })
            .collect()
    }
}

use lince_content::{
    reactive::RtExt,
    rows::{NodeIdx, NodeKind},
    style::{Dir, LayoutStyle, Visual, rgba},
    vocab::ItemId,
    world::World,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

#[derive(Default)]
struct CallPanels(RefCell<BTreeMap<u8, ItemId>>);

pub fn register_call_panel(w: &mut World, workspace: u8, item: ItemId) {
    let panels = w.ext::<CallPanels>().unwrap_or_else(|| {
        let panels = Rc::new(CallPanels::default());
        w.set_ext(panels.clone());
        panels
    });
    panels.0.borrow_mut().insert(workspace, item);
}

pub fn forget_call_panels(w: &World, items: &[ItemId]) {
    if let Some(panels) = w.ext::<CallPanels>() {
        panels
            .0
            .borrow_mut()
            .retain(|_, item| !items.contains(item));
    }
}

pub(crate) fn call_panel(w: &World, workspace: u8) -> Option<ItemId> {
    let panels = w.ext::<CallPanels>()?;
    let item = panels.0.borrow().get(&workspace).copied()?;
    w.items.contains_key(&item).then_some(item)
}

/// Retained tiles shared by both adapters. Each tile has a masonry/floor
/// background and a single movable marker. Only changed tiles are dirtied.
/// No animation timer or input polling survives a lost focus or disposal.
pub fn draw(
    w: &mut World,
    parent: NodeIdx,
    size: f32,
    read: impl Fn(&mut World) -> Option<(Room, Vec<(usize, usize)>)> + 'static,
) -> NodeIdx {
    let board = w.owner_node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..Default::default()
        }
        .fixed(size, size)
        .clip(),
        Visual {
            fill: rgba(16, 21, 30, 255),
            radius: 8.,
            ..Visual::NONE
        },
    );
    let step = size / SIDE as f32;
    let mut cells = Vec::new();
    for y in 0..SIDE {
        for x in 0..SIDE {
            let tile = w.node(
                board,
                NodeKind::Box,
                LayoutStyle {
                    dir: Dir::Free,
                    free_pos: [x as f32 * step + 1., y as f32 * step + 1.],
                    ..Default::default()
                }
                .fixed(step - 2., step - 2.),
                Visual::NONE,
            );
            let mark = w.node(
                tile,
                NodeKind::Box,
                LayoutStyle {
                    free_pos: [step * 0.22 - 1.; 2],
                    ..Default::default()
                }
                .fixed(step * 0.56, step * 0.56),
                Visual::NONE,
            );
            cells.push((tile, mark));
        }
    }
    let mut previous = vec![None; cells.len()];
    w.effect(move |w| {
        let game = read(w);
        let focus = w.focus_tracked() == Some(board);
        for (i, &(tile, mark)) in cells.iter().enumerate() {
            let (x, y) = (i % SIDE, i / SIDE);
            let state = game.as_ref().map(|(r, obstacles)| {
                let marker = if r.actor == (x, y) {
                    if focus { 1 } else { 2 }
                } else if obstacles.contains(&(x, y)) {
                    3
                } else if GOAL == (x, y) {
                    4
                } else {
                    0
                };
                (r.floor[y][x], marker)
            });
            if previous[i] == state {
                continue;
            }
            previous[i] = state;
            let Some((floor, marker)) = state else {
                w.set_visual(tile, Visual::NONE);
                w.set_visual(mark, Visual::NONE);
                continue;
            };
            let wall = if (x + y) % 2 == 0 {
                rgba(68, 88, 116, 255)
            } else {
                rgba(63, 80, 108, 255)
            };
            w.set_visual(
                tile,
                Visual {
                    fill: if floor { rgba(30, 41, 56, 255) } else { wall },
                    border: if floor { 0. } else { 1. },
                    border_colour: rgba(102, 125, 149, 255),
                    radius: step * 0.10,
                    ..Visual::NONE
                },
            );
            let (colour, outline, radius) = match marker {
                1 => (rgba(108, 238, 214, 255), rgba(218, 255, 252, 255), step),
                2 => (rgba(125, 173, 184, 255), rgba(192, 216, 229, 255), step),
                3 => (rgba(207, 89, 74, 255), rgba(255, 168, 126, 255), 2.),
                4 => (rgba(75, 55, 23, 255), rgba(255, 208, 88, 255), step * 0.18),
                _ => (0, 0, 0.),
            };
            w.set_visual(
                mark,
                Visual {
                    fill: colour,
                    border_colour: outline,
                    border: if marker == 0 { 0. } else { step * 0.08 },
                    radius,
                    ..Visual::NONE
                },
            );
        }
    });
    board
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_seed_reaches_the_exit_and_restarts_at_the_entrance() {
        for seed in 0..64 {
            let room = Room::generate(seed);
            let mut pending = vec![room.actor];
            let mut seen = [[false; SIDE]; SIDE];
            while let Some((x, y)) = pending.pop() {
                if seen[y][x] {
                    continue;
                }
                seen[y][x] = true;
                let mut actor = room.clone();
                for (dx, dy) in [(0, 1), (0, -1), (1, 0), (-1, 0)] {
                    actor.actor = (x, y);
                    actor.step(dx, dy);
                    pending.push(actor.actor);
                }
            }
            assert!(seen[GOAL.1][GOAL.0]);
            assert!(room == Room::generate(seed));
        }
    }
}
