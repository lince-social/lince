use super::game::{Face, Game, Grid, Phase};
use super::{Board, art};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::world::{Paint, World};
use lince_controls::look::{self, ACCENT, DANGER, INK, SURFACE, WARNING, faded, mixed, token};
use lince_controls::theme::Token;
use std::rc::Rc;

fn number(n: u8) -> u32 {
    match n {
        1 => mixed(Token::Accent, Token::Ink, 6),
        2 => token(Token::ClockEvent),
        3 => DANGER,
        4 => token(Token::ClockOverlap),
        5 => WARNING,
        6 => look::CONNECTIONS,
        7 => token(Token::ClockPresent),
        _ => INK,
    }
}

fn style(w: &mut World, node: NodeIdx, size: f32, colour: u32) {
    let item = w.rows.item[node as usize];
    let scope = w.styles.scope_of(item);
    let text = look::text(size / w.theme_of(item).font(), colour);
    let id = w.styles.intern_text_in(scope, text);
    w.set_text_style(node, id);
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    top: u32,
    bottom: u32,
    base: u32,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Metrics {
    side: f32,
    font: f32,
    radius: f32,
    keys: [Key; 2],
}

impl Metrics {
    pub fn new(w: &World, board: NodeIdx, side: f32) -> Self {
        let theme = w.theme_of(w.rows.item[board as usize]);
        let [r, g, b, _] = theme.colour(SURFACE).to_le_bytes().map(f32::from);
        let light = 0.299 * r + 0.587 * g + 0.114 * b >= 128.;
        let keys = [4, 5].map(|tint| {
            let shade = |amount| mixed(Token::Surface, Token::Accent, amount);
            let (top, base) = if light {
                (shade(tint - 1), shade(tint + 2))
            } else {
                (
                    mixed(Token::CanvasGrid, Token::Accent, tint + 1),
                    shade(tint - 2),
                )
            };
            Key {
                top: theme.colour(top),
                bottom: theme.colour(shade(tint)),
                base,
            }
        });
        Self {
            keys,
            side,
            font: theme.font(),
            radius: theme.length(look::RADIUS).clamp(side * 0.15, side * 0.23),
        }
    }

    fn edge(self) -> f32 {
        (self.side / 24.).min(look::LINE)
    }

    fn depth(self) -> f32 {
        (self.side / 15.).min(3.)
    }

    fn raised(self, face: Face, hot: bool, alternate: bool) -> (Visual, Paint) {
        let mut paint = Paint::Solid;
        let (fill, rim, base) = match face {
            Face::Flag => (mixed(Token::Surface, Token::Warning, 3), WARNING, WARNING),
            Face::Mine | Face::WrongFlag => (
                mixed(Token::Surface, Token::Error, 3),
                mixed(Token::Surface, Token::Error, 6),
                DANGER,
            ),
            Face::Detonated => (DANGER, DANGER, DANGER),
            Face::Covered if hot => (mixed(Token::Surface, Token::Accent, 10), ACCENT, ACCENT),
            Face::Covered => {
                let key = self.keys[usize::from(alternate)];
                paint = Paint::Gradient {
                    from: key.top,
                    to: key.bottom,
                    angle: std::f32::consts::FRAC_PI_2,
                };
                (key.bottom, key.bottom, key.base)
            }
            Face::Open(_) => return (Visual::NONE, paint),
        };
        let visual = Visual {
            fill,
            radius: self.radius,
            border: self.edge(),
            border_colour: if hot {
                mixed(Token::Accent, Token::Ink, 7)
            } else {
                rim
            },
            shadow: Some(([0., self.depth(), 0., 0.], base)),
        };
        (visual, paint)
    }
}

pub(super) struct Tile {
    pub node: NodeIdx,
    label: NodeIdx,
    alternate: bool,
    last: Option<(Metrics, Face, bool)>,
}

impl Tile {
    pub fn new(w: &mut World, board: NodeIdx, grid: Grid, i: usize) -> Self {
        let node = w.node(board, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
        let label = w.label(
            node,
            LayoutStyle::default(),
            look::text(look::BODY, INK),
            "",
        );
        w.semantics(
            node,
            Semantics {
                role: Role::Button,
                name: Some(
                    format!("Row {}, column {}", i / grid.cols + 1, i % grid.cols + 1).into(),
                ),
                ..Default::default()
            },
        );
        Self {
            node,
            label,
            alternate: (i / grid.cols + i % grid.cols) % 2 == 1,
            last: None,
        }
    }

    pub fn draw(&mut self, w: &mut World, metrics: Metrics, face: Face, hot: bool) {
        let side = metrics.side;
        let state = (metrics, face, hot);
        if self.last == Some(state) {
            return;
        }
        let last = self.last.replace(state);
        let open = matches!(face, Face::Open(_));
        let gap = (side / 15.).min(4.);
        let size = side - gap;
        let ground = if open {
            Visual {
                fill: if hot {
                    mixed(Token::Surface, Token::Accent, 2)
                } else {
                    SURFACE
                },
                border: metrics.edge(),
                border_colour: if hot { ACCENT } else { faded(INK, 14) },
                ..Visual::NONE
            }
        } else {
            Visual::NONE
        };
        w.set_visual(self.node, ground);
        let (key, paint) = metrics.raised(face, hot, self.alternate);
        w.set_paint(self.label, paint);
        w.set_visual(self.label, key);
        if (!open && (hot || face != Face::Covered)) || w.strokes.contains_key(&self.label) {
            w.set_strokes(self.label, art::tile(face, hot, size));
        }
        if last.is_some_and(|(m, f, _)| m == metrics && f == face) {
            return;
        }
        let cell = LayoutStyle::column().fixed(side, side);
        if open {
            w.set_layout(self.node, cell.align(Align::Centre, Align::Centre));
            w.set_layout(self.label, LayoutStyle::default());
        } else {
            w.set_layout(
                self.node,
                LayoutStyle {
                    dir: Dir::Free,
                    ..cell
                },
            );
            w.set_layout(
                self.label,
                LayoutStyle {
                    free_pos: [gap / 2.; 2],
                    ..LayoutStyle::default().fixed(size, size - metrics.depth())
                },
            );
        }
        let text = if let Face::Open(n @ 1..) = face {
            style(w, self.label, side * 0.62, number(n));
            n.to_string()
        } else {
            String::new()
        };
        w.set_text(self.label, text.as_str().into());
        let value = match face {
            Face::Covered => "Covered",
            Face::Flag => "Flagged",
            Face::Mine => "Mine",
            Face::Detonated => "Mine hit",
            Face::WrongFlag => "Incorrect flag",
            Face::Open(0) => "Empty",
            Face::Open(_) => &text,
        };
        if let Some(sem) = w.rows.semantics.get_mut(&self.node) {
            sem.value = Some(value.into());
            w.sem_dirty.insert(self.node);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Bar {
    h: f32,
    wide: bool,
    cat: bool,
}

impl Bar {
    pub fn new(width: f32, h: f32, spacing: f32) -> Self {
        Self {
            h,
            wide: width >= h * (10.5 + spacing),
            cat: width >= h * (8.5 + spacing),
        }
    }

    fn button_width(self) -> f32 {
        self.h * if self.wide { 2.45 } else { 1.2 }
    }
}

#[derive(Clone, Copy)]
enum Tool {
    Hint,
    Reset,
}

fn button(
    w: &mut World,
    bar: NodeIdx,
    size: Signal<Bar>,
    tool: Tool,
    action: impl Fn(&mut World) + 'static,
) {
    let button = w.node(bar, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let (name, tip) = match tool {
        Tool::Hint => ("Hint", "Reveal a safe square"),
        Tool::Reset => ("Reset", "Reset"),
    };
    let glyph = w.node(button, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
    let label = w.label(
        button,
        LayoutStyle::default(),
        look::text(look::BODY, INK),
        "",
    );
    look::make_button(w, button, Some(name.into()), action);
    look::tip(w, button, tip, false);
    let hovered = w.signal(false);
    w.on_hover(button, move |w, _, over| w.set(hovered, over));
    w.effect(move |w| {
        w.track_theme();
        let over = w.get(hovered);
        let bar = w.get(size);
        let h = bar.h;
        let fill = match tool {
            Tool::Hint => mixed(Token::Surface, Token::Accent, if over { 5 } else { 3 }),
            Tool::Reset => mixed(Token::Surface, Token::Ink, if over { 3 } else { 1 }),
        };
        let radius = w
            .theme_of(w.rows.item[button as usize])
            .length(look::RADIUS)
            .clamp(h * 0.25, h * 0.5);
        w.set_visual(
            button,
            Visual {
                fill,
                radius,
                ..Visual::NONE
            },
        );
        w.set_layout(
            button,
            LayoutStyle::row()
                .fixed(bar.button_width(), h)
                .gap(if bar.wide { h * 0.08 } else { 0. })
                .align(Align::Centre, Align::Centre),
        );
        let side = h * 0.65;
        w.set_layout(glyph, LayoutStyle::default().fixed(side, side));
        let strokes = match tool {
            Tool::Hint => art::bulb(side),
            Tool::Reset => art::reset(side, fill),
        };
        w.set_strokes(glyph, strokes);
        w.set_text(label, if bar.wide { name } else { "" }.into());
        style(w, label, h * 0.45, INK);
    });
}

pub(super) fn toolbar(
    w: &mut World,
    bar: NodeIdx,
    board: Rc<Board>,
    size: Signal<Bar>,
    reset: Signal<()>,
) {
    let stats = w.node(bar, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let mine = w.node(stats, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
    let counter = board.clone();
    let count = look::value_label(
        w,
        stats,
        LayoutStyle::default(),
        look::LEAD,
        INK,
        "Mines remaining",
        move |w| {
            w.get(counter.changed);
            counter.game.borrow().remaining().to_string().into()
        },
    );
    look::tip(w, count, "Mines minus flags", false);
    let space = w.node(stats, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
    let watch = w.node(stats, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
    let clock = board.clone();
    let phase = w.memo(move |w| {
        w.get(clock.changed);
        clock.game.borrow().phase
    });
    let tick = w.signal(());
    let time = look::value_label(
        w,
        stats,
        LayoutStyle::default(),
        look::LEAD,
        INK,
        "Elapsed time",
        move |w| {
            let phase = w.read(phase);
            w.get(tick);
            let elapsed = phase.elapsed();
            if matches!(phase, Phase::Playing(_)) {
                let timer = w.after(
                    1_000_000_000 - u64::from(elapsed.subsec_nanos()),
                    move |w| w.notify(tick.id),
                );
                w.on_cleanup(move |w| w.cancel_timer(timer));
            }
            let seconds = elapsed.as_secs();
            format!("{:02}:{:02}", seconds / 60, seconds % 60).into()
        },
    );
    let cat = w.node(bar, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
    let actions = w.node(bar, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let slot = w.node(
        actions,
        NodeKind::Box,
        LayoutStyle::row().align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let hints = board.clone();
    let result = w.memo(move |w| match w.read(phase) {
        Phase::Won(_) => Some(("Won", token(Token::ClockEvent))),
        Phase::Lost(..) => Some(("Lost", DANGER)),
        _ => None,
    });
    w.effect(move |w| {
        if let Some((status, ink)) = w.read(result) {
            let label = w.label(
                slot,
                LayoutStyle::default(),
                look::text(look::LEAD, ink),
                status,
            );
            w.semantics(
                label,
                Semantics {
                    role: Role::Label,
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
            w.effect(move |w| {
                w.track_theme();
                let h = w.get(size).h;
                style(w, label, h * 0.5, ink);
            });
        } else {
            let hints = hints.clone();
            button(w, slot, size, Tool::Hint, move |w| {
                let i = hints.game.borrow_mut().hint();
                w.set_focus(Some(hints.node));
                w.set(hints.cursor, i);
                w.notify(hints.changed.id);
            });
        }
    });
    let cursor = board.cursor;
    let game = board.game.clone();
    let gaze = w.memo(move |w| {
        let cols = game.borrow().grid.cols;
        w.get(cursor).map_or(0., |i| {
            let column = (i % cols) as f32;
            (column / (cols - 1) as f32 - 0.5) * 3.
        })
    });
    button(w, actions, size, Tool::Reset, move |w| {
        let grid = board.game.borrow().grid;
        *board.game.borrow_mut() = Game::new(grid);
        board.held.set(false);
        w.set(board.cursor, None);
        w.set_focus(Some(board.node));
        w.notify(reset.id);
        w.notify(board.changed.id);
    });
    w.effect(move |w| {
        w.track_theme();
        let dims = w.get(size);
        let h = dims.h;
        let row = LayoutStyle::row().align(Align::Centre, Align::Centre);
        w.set_layout(bar, row.w(Sizing::Fill(1.)).h(Sizing::Fixed(h)));
        w.set_layout(
            stats,
            row.w(Sizing::Fill(1.))
                .align(Align::Start, Align::Centre)
                .gap(h * 0.1),
        );
        w.set_layout(count, LayoutStyle::default().min_w(h * 0.6));
        w.set_layout(space, row.fixed(h * 0.25, 0.));
        let side = h * 0.75;
        w.set_layout(mine, row.fixed(side, side));
        w.set_strokes(mine, art::mine(side, DANGER, SURFACE));
        w.set_layout(watch, row.fixed(side, side));
        w.set_strokes(watch, art::clock(side));
        for n in [count, time] {
            style(w, n, h * 0.5, INK);
        }
        w.set_layout(
            actions,
            row.w(if dims.cat {
                Sizing::Fill(1.)
            } else {
                Sizing::Fit
            })
            .align(Align::End, Align::Centre)
            .gap(h * 0.18),
        );
        w.set_layout(slot, row.fixed(dims.button_width(), h));
    });
    w.effect(move |w| {
        let dims = w.get(size);
        let h = if dims.cat { dims.h } else { 0. };
        w.set_layout(cat, LayoutStyle::default().fixed(h, h));
        let strokes = if dims.cat {
            art::cat(h, w.read(phase), w.read(gaze))
        } else {
            Rc::from([])
        };
        w.set_strokes(cat, strokes);
    });
}
