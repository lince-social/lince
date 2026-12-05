//! A turn-based Kamalie room drawn on the host's retained surface. Each Castle
//! has its own seed, actor and scoped state; drawing and input use the host loop.
use std::rc::Rc;

use lince_content::reactive::RtExt;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;

use crate::store::{ComponentKinds, Entry};

const KIND: &str = "game.kamalie";
const SIDE: usize = 9;
const GOAL: (usize, usize) = (SIDE - 2, SIDE - 2);

pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Kamalie",
    description: "Explore a seeded dungeon room with the arrow keys.",
    size: [400.0, 430.0],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    seeded: "game.kamalie.seeded",
    starting: |_| Vec::new(),
    seed_ops: |_, _| Vec::new(),
};

#[derive(Clone, PartialEq)]
struct Room {
    floor: [[bool; SIDE]; SIDE],
    actor: (usize, usize),
}

impl Room {
    fn generate(mut seed: u64) -> Self {
        let mut room = Self {
            floor: [[false; SIDE]; SIDE],
            actor: (1, 1),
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

    fn step(&mut self, dx: isize, dy: isize) {
        let x = self.actor.0.wrapping_add_signed(dx);
        let y = self.actor.1.wrapping_add_signed(dy);
        if self.actor != GOAL && self.floor.get(y).and_then(|row| row.get(x)) == Some(&true) {
            self.actor = (x, y);
        }
    }

    fn row(&self, y: usize) -> String {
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

fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    _: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let seed = settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Int(n) if k.as_ref() == "kamalie.seed" => Some(*n as u64),
            _ => None,
        })
        .unwrap_or(27);
    let scope = w.kept_scope(item);
    let room = w.within(scope, |w| w.signal(Room::generate(seed)));
    w.add_item(
        item,
        title,
        Rc::new(move |w, item, root| {
            let panel = look::column(w, root, 4.0);
            let bar = look::row(w, panel, 8.0);
            let handle = w.label(
                bar,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(22.0, look::INK),
                "Kamalie",
            );
            w.rows.handlers.entry(handle).or_default().drag = true;
            let close = w.label(
                bar,
                LayoutStyle::default(),
                look::text(16.0, look::ACCENT),
                "Close",
            );
            look::make_button(w, close, Some("Close Kamalie".into()), move |w| {
                w.remove(&[item])
            });
            let board = look::column(w, panel, 0.0);
            for y in 0..SIDE {
                w.bound_label(
                    board,
                    LayoutStyle::default(),
                    look::text(22.0, look::INK),
                    move |w| w.get(room).row(y).into(),
                );
            }
            look::make_button(w, board, Some("Play Kamalie".into()), move |w| {
                w.set_focus(Some(board))
            });
            look::on_key(w, board, move |w, _, key, _| {
                let mut state = w.get(room);
                match key {
                    0xff51 => state.step(-1, 0),
                    0xff52 => state.step(0, -1),
                    0xff53 => state.step(1, 0),
                    0xff54 => state.step(0, 1),
                    0x52 | 0x72 => state = Room::generate(seed),
                    0xff1b => {
                        w.set_focus(None);
                        return true;
                    }
                    _ => return false,
                }
                w.set(room, state);
                true
            });
            w.bound_label(
                panel,
                LayoutStyle::default(),
                look::text(15.0, look::INK),
                move |w| {
                    if w.get(room).actor == GOAL {
                        "Room finished. Press R to restart."
                    } else if w.focus_tracked() == Some(board) {
                        "Reach ◇ with the arrow keys. R restarts. Esc releases focus."
                    } else {
                        "Click the room to play."
                    }
                    .into()
                },
            );
        }),
    );
    true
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
