//! Turn-based seeded dungeon shared by the native Kamalie Castle and opt-in Area.
pub const SIDE: usize = 9;
pub const GOAL: (usize, usize) = (SIDE - 2, SIDE - 2);

#[derive(Clone, PartialEq)]
pub struct Room {
    floor: [[bool; SIDE]; SIDE],
    actor: (usize, usize),
}

impl Room {
    pub fn actor(&self) -> (usize, usize) {
        self.actor
    }

    pub fn generate(mut seed: u64) -> Self {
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

    pub fn step(&mut self, dx: isize, dy: isize) {
        let x = self.actor.0.wrapping_add_signed(dx);
        let y = self.actor.1.wrapping_add_signed(dy);
        if self.actor != GOAL && self.floor.get(y).and_then(|row| row.get(x)) == Some(&true) {
            self.actor = (x, y);
        }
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
