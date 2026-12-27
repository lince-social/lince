use super::game::{Face, Game, Grid, Phase};
use super::{Board, art};
use lince_content::effect_preview::Preview;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::theme::Theme;
use lince_content::world::World;
use lince_controls::look::{self, DANGER, INK, SURFACE, faded, mixed, token};
use lince_controls::theme::Token;
use std::rc::Rc;

const FIELD: u32 = mixed(Token::Surface, Token::Ink, 2);

pub(super) fn field(w: &mut World, area: NodeIdx) -> NodeIdx {
    let preview = Preview {
        text: include_str!("reflection.wgsl").into(),
        size: [160, 120],
        frozen: false,
        effect: 0,
    };
    let layout = LayoutStyle::default();
    let base = Visual {
        fill: FIELD,
        ..Visual::NONE
    };
    if let Some(node) = w.effect_preview(area, layout, base, &preview) {
        if let Some(media) = w.media.nodes.get_mut(&node) {
            media.transparent = true;
        }
        node
    } else {
        w.node(area, NodeKind::Box, layout, base)
    }
}

fn number(n: u8) -> u32 {
    let colour = match n {
        1 => Token::Accent,
        2 => Token::ClockEvent,
        3 => Token::Error,
        4 => Token::ClockOverlap,
        5 => Token::Warning,
        6 => Token::Connections,
        7 => Token::ClockPresent,
        _ => Token::Ink,
    };
    mixed(colour, Token::Ink, if n == 1 { 7 } else { 4 })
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
    light: bool,
    open: u32,
}

impl Metrics {
    pub fn new(w: &World, board: NodeIdx, side: f32) -> Self {
        Self::for_theme(w.theme_of(w.rows.item[board as usize]), side)
    }

    fn for_theme(theme: &Theme, side: f32) -> Self {
        let surface = theme.colour(SURFACE).to_le_bytes();
        let [r, g, b, _] = surface.map(f32::from);
        let light = 0.299 * r + 0.587 * g + 0.114 * b >= 128.;
        let open = if light {
            let alpha = surface[3];
            u32::from_le_bytes(surface.map(|c| c + alpha.saturating_sub(c).div_ceil(10)))
        } else {
            FIELD
        };
        Self {
            side,
            font: theme.font(),
            light,
            open,
        }
    }

    fn cell(self, face: Face, hot: bool) -> Visual {
        let fill = match face {
            Face::Open(_) if hot && self.light => mixed(Token::Surface, Token::Ink, 1),
            Face::Open(_) if hot => look::TRACK,
            Face::Open(_) => self.open,
            Face::Covered if self.light && hot => faded(INK, 40),
            Face::Covered if self.light => faded(mixed(Token::CanvasGrid, Token::Ink, 4), 64),
            Face::Covered => faded(SURFACE, if hot { 196 } else { 232 }),
            Face::Flag => mixed(Token::Surface, Token::Warning, 1),
            Face::Mine | Face::WrongFlag => mixed(Token::Surface, Token::Error, 1),
            Face::Detonated => mixed(Token::Surface, Token::Error, 8),
        };
        let border_colour = if hot {
            mixed(Token::Accent, Token::Ink, 8)
        } else if matches!(face, Face::Open(_)) {
            mixed(Token::Surface, Token::Ink, 1)
        } else if face == Face::Covered && !self.light {
            look::TRACK
        } else {
            SURFACE
        };
        Visual {
            fill,
            border_colour,
            border: (self.side / 30.).min(0.5),
            ..Visual::NONE
        }
    }
}

pub(super) struct Tile {
    pub node: NodeIdx,
    label: NodeIdx,
    last: Option<(Metrics, Face, bool)>,
}

pub(super) fn tiles(w: &mut World, node: NodeIdx, grid: Grid, side: Signal<f32>) -> Vec<Tile> {
    let mut tiles = Vec::with_capacity(grid.len());
    let mut rows = Vec::with_capacity(grid.rows);
    let layer = LayoutStyle {
        dir: Dir::Free,
        ..LayoutStyle::default()
    };
    for row in 0..grid.rows {
        let owner = w.owner_node(node, NodeKind::Box, layer, Visual::NONE);
        let line = w.node(owner, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
        rows.push(line);
        for col in 0..grid.cols {
            let i = row * grid.cols + col;
            tiles.push(Tile::new(w, line, grid, i));
        }
    }
    w.effect(move |w| {
        let side = w.get(side);
        w.set_layout(
            node,
            layer.fixed(side * grid.cols as f32, side * grid.rows as f32),
        );
        for (row, &line) in rows.iter().enumerate() {
            w.set_layout(
                line,
                LayoutStyle {
                    free_pos: [0., row as f32 * side],
                    ..LayoutStyle::row()
                },
            );
        }
    });
    tiles
}

impl Tile {
    fn new(w: &mut World, board: NodeIdx, grid: Grid, i: usize) -> Self {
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
        let last = self.last.replace(state);
        let cell = metrics.cell(face, hot);
        w.set_visual(self.node, cell);
        if last.is_some_and(|(m, f, _)| m == metrics && f == face) {
            return;
        }
        if last.is_none_or(|(m, _, _)| m.side != side) {
            w.set_layout(
                self.node,
                LayoutStyle::column()
                    .fixed(side, side)
                    .align(Align::Centre, Align::Centre),
            );
        }
        let size = side * 0.76;
        if matches!(face, Face::Open(1..)) {
            w.set_layout(self.label, LayoutStyle::default());
        } else {
            w.set_layout(self.label, LayoutStyle::default().fixed(size, size));
        }
        if !matches!(face, Face::Covered | Face::Open(_)) {
            w.set_strokes(self.label, art::tile(face, size, cell.fill));
        } else if w.strokes.contains_key(&self.label) {
            w.set_strokes(self.label, Rc::from([]));
        }
        let text = if let Face::Open(n @ 1..) = face {
            style(w, self.label, side * 0.58, number(n));
            n.to_string()
        } else {
            String::new()
        };
        if !text.is_empty() || last.is_some_and(|(_, f, _)| matches!(f, Face::Open(1..))) {
            w.set_text(self.label, text.as_str().into());
        }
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
}

impl Bar {
    pub fn new(width: f32, h: f32, spacing: f32) -> Self {
        Self {
            h,
            wide: width >= h * (9. + spacing),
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
    look::hover_visual(
        w,
        button,
        Visual::NONE,
        Visual {
            fill: mixed(Token::Surface, Token::Ink, 1),
            ..Visual::NONE
        },
    );
    w.effect(move |w| {
        w.track_theme();
        let bar = w.get(size);
        let h = bar.h;
        w.set_layout(
            button,
            LayoutStyle::row()
                .fixed(bar.button_width(), h)
                .gap(if bar.wide { h * 0.08 } else { 0. })
                .align(Align::Centre, Align::Centre),
        );
        let side = h * 0.58;
        w.set_layout(glyph, LayoutStyle::default().fixed(side, side));
        let strokes = match tool {
            Tool::Hint => art::bulb(side),
            Tool::Reset => art::reset(side),
        };
        w.set_strokes(glyph, strokes);
        w.set_text(label, if bar.wide { name } else { "" }.into());
        style(w, label, h * 0.44, look::MUTED);
    });
}

pub(super) fn toolbar(
    w: &mut World,
    bar: NodeIdx,
    board: Rc<Board>,
    size: Signal<Bar>,
    reset: Signal<()>,
) {
    let stats = w.owner_node(bar, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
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
    button(w, actions, size, Tool::Reset, move |w| {
        let grid = board.game.borrow().grid;
        *board.game.borrow_mut() = Game::new(grid);
        board.release();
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
        w.set_layout(space, row.fixed(h * 0.42, 0.));
        let side = h * 0.63;
        w.set_layout(mine, row.fixed(side, side));
        w.set_strokes(mine, art::mine(side, art::MUTED, SURFACE));
        w.set_layout(watch, row.fixed(side, side));
        w.set_strokes(watch, art::clock(side));
        for n in [count, time] {
            style(w, n, h * 0.48, INK);
        }
        w.set_layout(
            actions,
            row.w(Sizing::Fit)
                .align(Align::End, Align::Centre)
                .gap(h * 0.18),
        );
        w.set_layout(slot, row.fixed(dims.button_width(), h));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_controls::theme::{ColorScheme, ThemeSettings, TokenOverrides, table};

    #[test]
    fn covered_tiles_stay_darker_and_numbers_keep_their_colours() {
        for scheme in ColorScheme::ALL {
            let settings = ThemeSettings {
                scheme,
                ..Default::default()
            };
            let theme = table(&settings, None, &TokenOverrides::default());
            let metrics = Metrics::for_theme(&theme, 30.);
            let brightness = |colour| {
                let [r, g, b, _] = theme.colour(colour).to_le_bytes().map(f32::from);
                0.299 * r + 0.587 * g + 0.114 * b
            };
            for hot in [false, true] {
                let covered = theme.colour(metrics.cell(Face::Covered, hot).fill);
                let alpha = f32::from(covered.to_le_bytes()[3]) / 255.;
                let shade = brightness(covered) + (1. - alpha) * brightness(FIELD);
                let open = metrics.cell(Face::Open(0), hot).fill;
                assert!(shade < brightness(open), "{scheme:?}, hover {hot}");
                for n in 1..=8 {
                    assert_eq!(
                        theme.readable_text_on(number(n), open),
                        theme.colour(number(n)),
                        "{scheme:?}, hover {hot}, number {n}"
                    );
                }
            }
        }
    }
}
