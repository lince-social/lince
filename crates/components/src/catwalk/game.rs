use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Ready,
    Playing(Instant),
    Won(Duration),
    Lost(Duration, usize),
}

impl Phase {
    pub fn finished(self) -> bool {
        matches!(self, Self::Won(_) | Self::Lost(..))
    }

    pub fn elapsed(self) -> Duration {
        match self {
            Self::Ready => Duration::ZERO,
            Self::Playing(start) => start.elapsed(),
            Self::Won(time) | Self::Lost(time, _) => time,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Face {
    Covered,
    Flag,
    Open(u8),
    Mine,
    Detonated,
    WrongFlag,
}

#[derive(Clone, Copy, Default)]
struct Tile {
    mine: bool,
    flagged: bool,
    open: bool,
    nearby: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Grid {
    pub cols: usize,
    pub rows: usize,
}

impl Grid {
    pub fn len(self) -> usize {
        self.cols * self.rows
    }

    pub fn centre(self) -> usize {
        self.rows / 2 * self.cols + self.cols / 2
    }

    fn neighbours(self, i: usize) -> impl Iterator<Item = usize> + Clone {
        let (x, y) = (i % self.cols, i / self.cols);
        let xs = x.saturating_sub(1)..=(x + 1).min(self.cols - 1);
        (y.saturating_sub(1)..=(y + 1).min(self.rows - 1))
            .flat_map(move |row| xs.clone().map(move |col| row * self.cols + col))
            .filter(move |&j| j != i)
    }
}

pub(super) struct Game {
    pub grid: Grid,
    pub phase: Phase,
    pub changed_tiles: Vec<usize>,
    tiles: Vec<Tile>,
    mines: usize,
    flags: usize,
    opened: usize,
}

impl Game {
    pub fn new(grid: Grid) -> Self {
        Self {
            grid,
            phase: Phase::Ready,
            changed_tiles: Vec::new(),
            tiles: vec![Tile::default(); grid.len()],
            mines: (grid.len() + 3) / 6,
            flags: 0,
            opened: 0,
        }
    }

    pub fn remaining(&self) -> isize {
        self.mines as isize - self.flags as isize
    }

    pub fn face(&self, i: usize) -> Face {
        let tile = self.tiles[i];
        if let Phase::Lost(_, hit) = self.phase {
            if i == hit {
                return Face::Detonated;
            }
            if tile.mine && !tile.flagged {
                return Face::Mine;
            }
            if !tile.mine && tile.flagged {
                return Face::WrongFlag;
            }
        }
        if tile.open {
            Face::Open(tile.nearby)
        } else if tile.flagged {
            Face::Flag
        } else {
            Face::Covered
        }
    }

    fn start(&mut self) {
        if self.phase == Phase::Ready {
            self.phase = Phase::Playing(Instant::now());
        }
    }

    fn plant(&mut self, first: usize) {
        let mut candidates: Vec<_> = (0..self.grid.len()).filter(|&i| i != first).collect();
        let protected = self.grid.neighbours(first).collect::<Vec<_>>();
        if candidates.len() >= self.mines + protected.len() {
            candidates.retain(|i| !protected.contains(i));
        }
        fastrand::shuffle(&mut candidates);
        for &i in &candidates[..self.mines] {
            self.tiles[i].mine = true;
            for j in self.grid.neighbours(i) {
                self.tiles[j].nearby += 1;
            }
        }
    }

    fn open_safe(&mut self, i: usize) {
        let tile = &mut self.tiles[i];
        if !tile.open && !tile.flagged {
            tile.open = true;
            self.opened += 1;
            self.changed_tiles.push(i);
        }
    }

    pub fn reveal(&mut self, i: usize) {
        if self.phase.finished() || self.face(i) != Face::Covered {
            return;
        }
        self.start();
        if self.opened == 0 {
            self.plant(i);
        }
        if self.tiles[i].mine {
            self.phase = Phase::Lost(self.phase.elapsed(), i);
            return;
        }
        let mut next = self.changed_tiles.len();
        self.open_safe(i);
        while let Some(&j) = self.changed_tiles.get(next) {
            next += 1;
            if self.tiles[j].nearby == 0 {
                for neighbour in self.grid.neighbours(j) {
                    self.open_safe(neighbour);
                }
            }
        }
        if self.opened + self.mines == self.grid.len() {
            self.phase = Phase::Won(self.phase.elapsed());
            for tile in &mut self.tiles {
                tile.flagged = tile.mine;
            }
            self.flags = self.mines;
        }
    }

    fn flag(&mut self, i: usize) {
        if self.phase.finished() || self.tiles[i].open {
            return;
        }
        self.start();
        let tile = &mut self.tiles[i];
        tile.flagged = !tile.flagged;
        self.changed_tiles.push(i);
        if tile.flagged {
            self.flags += 1;
        } else {
            self.flags -= 1;
        }
    }

    pub fn space(&mut self, i: usize) {
        if self.phase.finished() {
            return;
        }
        let Face::Open(n) = self.face(i) else {
            return self.flag(i);
        };
        let around = self.grid.neighbours(i);
        if n > 0 && around.clone().filter(|&j| self.tiles[j].flagged).count() == usize::from(n) {
            for j in around {
                self.reveal(j);
            }
        }
    }

    pub fn hint(&mut self) -> Option<usize> {
        if self.phase.finished() {
            return None;
        }
        let i = (0..self.grid.len())
            .filter(|&i| !self.tiles[i].open && !self.tiles[i].mine)
            .min_by_key(|&i| {
                let preferred = if self.opened == 0 {
                    i == self.grid.centre()
                } else {
                    self.grid.neighbours(i).any(|j| self.tiles[j].open)
                };
                (self.tiles[i].flagged, !preferred)
            })?;
        if self.tiles[i].flagged {
            self.flag(i);
        }
        self.reveal(i);
        Some(i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_lock_the_grid_but_the_first_reveal_is_safe() {
        for size in [3, 4, 16, 32] {
            let grid = Grid {
                cols: size,
                rows: size,
            };
            for i in [0, grid.centre(), grid.len() - 1] {
                let mut game = Game::new(grid);
                game.space(1);
                assert!(matches!(game.phase, Phase::Playing(_)));
                game.reveal(1);
                assert_eq!(game.opened, 0);
                game.reveal(i);
                assert!(matches!(game.face(i), Face::Open(_)));
                assert_eq!(game.face(1), Face::Flag);
                if size >= 4 {
                    assert_eq!(game.face(i), Face::Open(0));
                    assert!(game.opened > 1);
                }
                assert_eq!(
                    game.tiles.iter().filter(|t| t.mine).count(),
                    (size * size + 3) / 6
                );
            }
        }
    }

    fn corner() -> Game {
        let mut game = Game::new(Grid { cols: 3, rows: 3 });
        game.start();
        game.tiles[0].open = true;
        game.opened = 1;
        for i in [1, 8] {
            game.tiles[i].mine = true;
            for j in game.grid.neighbours(i) {
                game.tiles[j].nearby += 1;
            }
        }
        game
    }

    #[test]
    fn a_number_clears_neighbours_only_with_the_exact_flag_count() {
        let mut game = corner();
        game.space(0);
        assert_eq!(game.opened, 1);
        game.space(1);
        game.space(3);
        game.space(0);
        assert_eq!(game.opened, 1);
        game.space(3);
        assert_eq!(game.opened, 1);
        game.space(0);
        assert_eq!(game.face(1), Face::Flag);
        assert_eq!(game.face(3), Face::Open(1));
        assert_eq!(game.face(4), Face::Open(2));
        assert_eq!(game.face(8), Face::Covered);
    }

    #[test]
    fn a_bad_flag_exposes_a_mine_and_freezes_play_and_time() {
        let mut game = corner();
        game.space(3);
        game.space(0);
        let end = game.phase;
        assert!(matches!(end, Phase::Lost(_, 1)));
        game.space(3);
        game.reveal(4);
        assert_eq!(game.hint(), None);
        assert_eq!(game.face(1), Face::Detonated);
        assert_eq!(game.face(3), Face::WrongFlag);
        assert_eq!(game.face(8), Face::Mine);
        assert_eq!(game.face(4), Face::Covered);
        assert_eq!(game.phase, end);
        assert_eq!(game.phase.elapsed(), end.elapsed());
    }

    #[test]
    fn hints_reveal_safe_tiles_and_can_finish_with_a_misplaced_flag() {
        let mut game = Game::new(Grid { cols: 18, rows: 14 });
        game.flag(1);
        assert_eq!(game.hint(), Some(game.grid.centre()));
        for _ in 0..game.grid.len() {
            if let Some(i) = game.hint() {
                assert!(matches!(game.face(i), Face::Open(_)));
            } else {
                break;
            }
        }
        assert!(matches!(game.phase, Phase::Won(_)));
        assert_eq!(game.remaining(), 0);
        assert_eq!(game.opened + game.mines, game.grid.len());
        assert!(game.tiles.iter().all(|t| t.flagged == t.mine));
    }
}
