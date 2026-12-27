mod art;
mod game;
mod paint;

use game::{Face, Game, Grid, Phase};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Action, NodeIdx, NodeKind, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use smallvec::SmallVec;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy)]
struct Fit {
    grid: Grid,
    pitch: f32,
    width: f32,
    height: f32,
    bar: paint::Bar,
}

impl Fit {
    fn measure(w: &mut World, item: ItemId, frame: NodeIdx) -> Self {
        w.track_theme();
        let [width, height] = w.item_size(item);
        let layout = w.layout_of(frame);
        let [left, top, right, bottom] = layout.padding;
        let width = (width - left - right).max(0.);
        let height = (height - top - bottom - layout.gap[1]).max(0.);
        let theme = w.theme_of(item);
        let font = theme.font();
        let bar = (32. * font)
            .max(look::MIN_TARGET)
            .min(width / (6.5 + theme.spacing()))
            .min(height / 3.);
        let height = height - bar;
        let pitch = (look::BUTTON_MIN_H * font).max(look::MIN_TARGET);
        let count = |space: f32| (space / pitch).floor().clamp(3., 128.) as usize;
        let grid = Grid {
            cols: count(width),
            rows: count(height),
        };
        Self {
            grid,
            pitch,
            width,
            height,
            bar: paint::Bar::new(width, bar, theme.spacing()),
        }
    }

    fn side(self, game: &Game) -> f32 {
        let fit = (self.width / game.grid.cols as f32).min(self.height / game.grid.rows as f32);
        if game.phase == Phase::Ready {
            fit.min(self.pitch)
        } else {
            fit
        }
    }
}

struct Board {
    game: Rc<RefCell<Game>>,
    node: NodeIdx,
    cursor: Signal<Option<usize>>,
    changed: Signal<()>,
    held: Cell<bool>,
    pending_flags: RefCell<SmallVec<[usize; 4]>>,
}

impl Board {
    fn release(&self) {
        self.held.set(false);
        self.pending_flags.borrow_mut().clear();
    }

    fn apply_space(&self, w: &mut World, current: Option<usize>) {
        let mut flags = self.pending_flags.borrow_mut();
        if flags.is_empty() && current.is_none() {
            return;
        }
        let mut game = self.game.borrow_mut();
        let phase = game.phase;
        for i in flags.drain(..).chain(current) {
            game.space(i);
        }
        if !game.changed_tiles.is_empty() || game.phase != phase {
            w.notify(self.changed.id);
        }
    }

    fn enter(&self, w: &mut World, i: usize) {
        if w.get(self.cursor) == Some(i) {
            return;
        }
        w.set(self.cursor, Some(i));
        if self.held.get() && w.focus.is_some_and(|(_, n)| n == self.node) {
            let face = self.game.borrow().face(i);
            match face {
                Face::Covered | Face::Flag => self.pending_flags.borrow_mut().push(i),
                Face::Open(1..) => self.apply_space(w, Some(i)),
                _ => {}
            }
        }
    }

    fn reveal(&self, w: &mut World, i: usize) {
        self.apply_space(w, None);
        w.set_focus(Some(self.node));
        w.set(self.cursor, Some(i));
        self.game.borrow_mut().reveal(i);
        w.notify(self.changed.id);
    }

    fn key(&self, w: &mut World, key: u32, repeat: bool) -> bool {
        let grid = self.game.borrow().grid;
        let current = w.get(self.cursor);
        let i = current.unwrap_or_else(|| grid.centre());
        match key {
            keysym::SPACE => {
                if !repeat && !self.held.replace(true) && current.is_some() {
                    self.apply_space(w, Some(i));
                }
            }
            keysym::RETURN => {
                if !repeat {
                    self.reveal(w, i);
                }
            }
            keysym::LEFT | keysym::RIGHT | keysym::UP | keysym::DOWN => {
                let next = match key {
                    keysym::LEFT if !i.is_multiple_of(grid.cols) => i - 1,
                    keysym::RIGHT if !(i + 1).is_multiple_of(grid.cols) => i + 1,
                    keysym::UP if i >= grid.cols => i - grid.cols,
                    keysym::DOWN if i + grid.cols < grid.len() => i + grid.cols,
                    _ => i,
                };
                self.enter(w, next);
            }
            _ => return false,
        }
        true
    }

    fn bind(self: &Rc<Self>, w: &mut World, root: NodeIdx) {
        let board = self.clone();
        look::on_key(w, self.node, move |w, _, key, repeat| {
            board.key(w, key, repeat)
        });
        let board = self.clone();
        w.rows.handlers.entry(root).or_default().key = Some(Rc::new(move |w, _, key, repeat| {
            if w.focus.is_some() || repeat || key != keysym::SPACE {
                return false;
            }
            w.set_focus(Some(board.node));
            board.key(w, key, repeat)
        }));
        let board = self.clone();
        w.rows.handlers.entry(self.node).or_default().key_release =
            Some(Rc::new(move |_, _, key| {
                if key == keysym::SPACE {
                    board.release();
                }
            }));
        let board = self.clone();
        w.effect(move |w| {
            if w.focus_tracked() != Some(board.node) {
                board.release();
            } else if w.focus_by_keyboard && w.peek(board.cursor) == Some(None) {
                w.set(board.cursor, Some(board.game.borrow().grid.centre()));
            }
        });
        let board = self.clone();
        w.effect(move |w| {
            w.get(board.cursor);
            board.apply_space(w, None);
        });
    }

    fn tiles(self: &Rc<Self>, w: &mut World, grid: Grid, side: Signal<f32>) {
        let mut tiles = paint::tiles(w, self.node, grid, side);
        for (i, tile) in tiles.iter().enumerate() {
            let board = self.clone();
            w.on_click(
                tile.node,
                Action::Fn(Rc::new(move |w, _| board.reveal(w, i))),
            );
            let board = self.clone();
            w.on_hover(tile.node, move |w, _, over| {
                if over {
                    board.enter(w, i);
                } else if w.get(board.cursor) == Some(i) {
                    w.set(board.cursor, None);
                }
            });
        }
        let board = self.clone();
        let mut previous = None;
        let mut hot = None;
        w.effect(move |w| {
            let side = w.get(side);
            let cursor = w.get(board.cursor);
            w.get(board.changed);
            w.track_theme();
            let mut game = board.game.borrow_mut();
            if game.grid != grid {
                return;
            }
            let metrics = paint::Metrics::new(w, board.node, side);
            let next = cursor.filter(|_| !game.phase.finished());
            let state = (metrics, game.phase);
            if previous.replace(state) != Some(state) {
                for (i, tile) in tiles.iter_mut().enumerate() {
                    tile.draw(w, metrics, game.face(i), next == Some(i));
                }
            } else {
                for i in game.changed_tiles.iter().copied().chain(hot).chain(next) {
                    tiles[i].draw(w, metrics, game.face(i), next == Some(i));
                }
            }
            game.changed_tiles.clear();
            hot = next;
        });
    }
}

pub fn castle() -> Builder {
    let games = PerItem::default();
    Rc::new(move |w, item, root| {
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(look::CASTLE_PAD)
                .gap(look::CASTLE_GAP)
                .clip(),
            look::castle_visual(),
        );
        let bar = w.node(frame, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
        let area = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .align(Align::Centre, Align::Centre),
            Visual::NONE,
        );
        let node = paint::field(w, area);
        w.semantics(node, Semantics {
            name: Some("Catwalk. Move with arrows, reveal with Enter, flag or clear neighbours with Space.".into()),
            ..Default::default()
        });
        let fit = Fit::measure(w, item, frame);
        let game = games.get_or_make(w, item, |_| RefCell::new(Game::new(fit.grid)));
        let grid = w.signal(game.borrow().grid);
        let side = w.signal(fit.side(&game.borrow()));
        let toolbar = w.signal(fit.bar);
        let reset = w.signal(());
        let board = Rc::new(Board {
            game,
            node,
            cursor: w.signal(None),
            changed: w.signal(()),
            held: Cell::new(false),
            pending_flags: RefCell::default(),
        });
        board.bind(w, root);
        let resize = board.clone();
        w.effect(move |w| {
            w.get(reset);
            let fit = Fit::measure(w, item, frame);
            let mut game = resize.game.borrow_mut();
            if game.phase == Phase::Ready && game.grid != fit.grid {
                *game = Game::new(fit.grid);
                w.set(resize.cursor, None);
                w.set(grid, fit.grid);
                w.notify(resize.changed.id);
            }
            w.set(side, fit.side(&game));
            w.set(toolbar, fit.bar);
        });
        paint::toolbar(w, bar, board.clone(), toolbar, reset);
        w.effect(move |w| {
            let grid = w.get(grid);
            w.untrack(|w| board.tiles(w, grid, side));
        });
    })
}
