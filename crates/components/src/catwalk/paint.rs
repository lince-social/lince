use super::Board;
use super::game::{Face, Game, Grid, Phase};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::world::{Stroke, World};
use lince_controls::look::{self, ACCENT, DANGER, INK, SURFACE, WARNING, mixed, token};
use lince_controls::theme::Token;
use std::rc::Rc;

fn strokes(face: Face, side: f32, ink: u32) -> Rc<[Stroke]> {
    let mut lines = Vec::new();
    let mut line = |[x, y]: [f32; 2], [u, v]: [f32; 2], width, colour| {
        lines.push(Stroke {
            a: [x * side, y * side],
            b: [u * side, v * side],
            width: width * side,
            colour,
        });
    };
    match face {
        Face::Flag | Face::WrongFlag => {
            line([0.34, 0.22], [0.34, 0.78], 0.07, ink);
            line([0.24, 0.78], [0.54, 0.78], 0.07, ink);
            line([0.36, 0.26], [0.72, 0.38], 0.09, ink);
            line([0.36, 0.38], [0.7, 0.38], 0.13, ink);
            line([0.36, 0.50], [0.72, 0.38], 0.09, ink);
            if face == Face::WrongFlag {
                line([0.2, 0.8], [0.8, 0.2], 0.1, DANGER);
            }
        }
        Face::Mine | Face::Detonated => {
            for [x, y] in [[0.33, 0.], [0., 0.33], [0.23, 0.23], [-0.23, 0.23]] {
                line([0.5 - x, 0.5 - y], [0.5 + x, 0.5 + y], 0.065, ink);
            }
            line([0.49, 0.5], [0.51, 0.5], 0.42, ink);
            line([0.42, 0.42], [0.44, 0.42], 0.08, SURFACE);
        }
        _ => {}
    }
    lines.into()
}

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
pub(super) struct Metrics {
    side: f32,
    font: f32,
    radius: f32,
}

impl Metrics {
    pub fn new(w: &World, board: NodeIdx, side: f32) -> Self {
        let theme = w.theme_of(w.rows.item[board as usize]);
        Self {
            side,
            font: theme.font(),
            radius: theme.length(look::RADIUS).min(side * 0.2),
        }
    }
}

pub(super) struct Tile {
    pub node: NodeIdx,
    label: NodeIdx,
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
            last: None,
        }
    }

    pub fn draw(&mut self, w: &mut World, metrics: Metrics, face: Face, hot: bool) {
        let side = metrics.side;
        let state = (metrics, face, hot);
        if self.last == Some(state) {
            return;
        }
        let fill = match face {
            Face::Open(_) => SURFACE,
            Face::Flag => mixed(Token::Surface, Token::Warning, 3),
            Face::Detonated => DANGER,
            Face::Mine | Face::WrongFlag => mixed(Token::Surface, Token::Error, 3),
            Face::Covered if hot => mixed(Token::Surface, Token::Accent, 7),
            Face::Covered => look::SELECTED,
        };
        w.set_visual(
            self.node,
            Visual {
                fill,
                border: (side / 20.).min(look::LINE),
                border_colour: if hot {
                    ACCENT
                } else if matches!(face, Face::Open(_)) {
                    look::TRACK
                } else {
                    SURFACE
                },
                radius: metrics.radius,
                ..Visual::NONE
            },
        );
        let last = self.last.replace(state);
        if last.is_some_and(|(m, f, _)| m == metrics && f == face) {
            return;
        }
        w.set_layout(
            self.node,
            LayoutStyle::column()
                .fixed(side, side)
                .align(Align::Centre, Align::Centre),
        );
        let ink = match face {
            Face::Flag => WARNING,
            Face::Mine => DANGER,
            Face::Detonated => SURFACE,
            _ => INK,
        };
        if !matches!(face, Face::Covered | Face::Open(_)) || w.strokes.contains_key(&self.node) {
            w.set_strokes(self.node, strokes(face, side, ink));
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

fn button(
    w: &mut World,
    bar: NodeIdx,
    height: Signal<f32>,
    name: &str,
    action: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let button = w.node(
        bar,
        NodeKind::Box,
        LayoutStyle::row(),
        look::button_visual(),
    );
    let label = w.label(
        button,
        LayoutStyle::default(),
        look::text(look::BODY, INK),
        name,
    );
    look::make_button(w, button, Some(name.into()), action);
    look::hover_visual(w, button, look::button_visual(), look::option_visual(true));
    w.effect(move |w| {
        w.track_theme();
        let h = w.get(height);
        w.set_layout(
            button,
            LayoutStyle::row()
                .fixed(h * 1.7, h)
                .align(Align::Centre, Align::Centre),
        );
        style(w, label, h * 0.44, INK);
    });
    button
}

pub(super) fn toolbar(
    w: &mut World,
    bar: NodeIdx,
    board: Rc<Board>,
    height: Signal<f32>,
    reset: Signal<()>,
) {
    let icon = w.node(bar, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
    let counter = board.clone();
    let count = look::value_label(
        w,
        bar,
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
    w.node(
        bar,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(0.05))
            .max_w(look::COLUMN_GAP),
        Visual::NONE,
    );
    let clock = board.clone();
    let phase = w.memo(move |w| {
        w.get(clock.changed);
        clock.game.borrow().phase
    });
    let tick = w.signal(());
    let time = look::value_label(
        w,
        bar,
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
    w.node(
        bar,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.)),
        Visual::NONE,
    );
    let slot = w.node(
        bar,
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
                let h = w.get(height);
                style(w, label, h * 0.5, ink);
            });
        } else {
            let hints = hints.clone();
            let hint = button(w, slot, height, "Hint", move |w| {
                let i = hints.game.borrow_mut().hint();
                w.set_focus(Some(hints.node));
                w.set(hints.cursor, i);
                w.notify(hints.changed.id);
            });
            look::tip(w, hint, "Reveal a safe square", false);
        }
    });
    button(w, bar, height, "Reset", move |w| {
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
        let h = w.get(height);
        let row = LayoutStyle::row().align(Align::Centre, Align::Centre);
        w.set_layout(
            bar,
            row.w(Sizing::Fill(1.)).h(Sizing::Fixed(h)).gap(h * 0.16),
        );
        w.set_layout(slot, row.fixed(h * 1.7, h));
        w.set_layout(icon, row.fixed(h * 0.85, h * 0.85));
        w.set_strokes(icon, strokes(Face::Mine, h * 0.85, look::MUTED));
        for n in [count, time] {
            style(w, n, h * 0.5, INK);
        }
    });
}
