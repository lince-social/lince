use crate::theme::Token;
use lince_content::reactive::RtExt;
use lince_content::rows::{Action, Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::world::{FieldBinding, World};
use std::rc::Rc;
use std::sync::Arc;

mod rows;
pub mod toolbar;
pub use rows::{data_row, progress, table_cells, table_header};

pub use crate::theme::{faded, length, mixed, token};
pub use lince_content::lang::{Token as Tr, tr, tr_text};

pub const INK: u32 = token(Token::Ink);
pub const MUTED: u32 = token(Token::Secondary);
pub const ACCENT: u32 = token(Token::Accent);
pub const DANGER: u32 = token(Token::Error);
pub const WARNING: u32 = token(Token::Warning);
pub const PANEL: u32 = token(Token::Surface);
pub const SURFACE: u32 = token(Token::Surface);
pub const HOVER: u32 = token(Token::Hover);
pub const SELECTED: u32 = token(Token::Selected);
pub const POPOVER: u32 = token(Token::Popover);
pub const OPTION: u32 = token(Token::OptionFill);
pub const OPTION_HOVER: u32 = token(Token::OptionHover);
pub const PRESSED: u32 = token(Token::Pressed);
pub const FOCUS: u32 = token(Token::Focus);
pub const SUCCESS: u32 = token(Token::Success);
pub const CONTROL_FILL: u32 = token(Token::ControlFill);
pub const CONTROL_EDGE: u32 = token(Token::ControlEdge);
pub const PRIMARY_FILL: u32 = mixed(Token::Surface, Token::Accent, 14);
pub const BORDER: u32 = CONTROL_EDGE;
pub const DIVIDER: u32 = token(Token::Divider);
pub const TRACK: u32 = token(Token::CanvasGrid);
pub const TABLE: u32 = token(Token::TableGrid);
pub const SAND_FILL: u32 = token(Token::SandBackground);
pub const SAND_EDGE: u32 = token(Token::SandBorder);
pub const SAND_INK: u32 = token(Token::SandInk);
pub const CONNECTIONS: u32 = token(Token::Connections);
pub const CONNECTION_FILL: u32 = token(Token::ConnectionFill);
pub const SCRIM: u32 = rgba(0, 0, 0, 128);
pub const RADIUS: f32 = length(Token::ControlRoundness);
pub const EDGE: f32 = length(Token::ControlBorder);
pub const SAND_RADIUS: f32 = length(Token::Roundness);
pub const SAND_BORDER: f32 = length(Token::BorderWidth);
pub const TIP_RADIUS: f32 = length(Token::TooltipRoundness);
pub const LINE: f32 = 1.0;

pub const BODY: f32 = 14.0;
pub const SMALL: f32 = 13.0;
pub const STATUS: f32 = 12.0;
pub const INPUT: f32 = 16.0;
pub const TITLE: f32 = 20.0;
pub const LINE_HEIGHT: f32 = 1.2;
pub const ROW_GAP: [f32; 2] = [8.0, 6.0];
pub const COLUMN_GAP: f32 = 8.0;
pub const BUTTON_PAD: [f32; 2] = [8.0, 5.0];
pub const MIN_TARGET: f32 = 24.0;
pub const BUTTON_MIN_H: f32 = 30.0;
pub const FOCUS_PAD: f32 = 4.0;
pub const SECTION: f32 = 18.0;
pub const SUBTITLE: f32 = 15.0;
pub const LEAD: f32 = 16.0;
pub const INPUT_PAD: f32 = 4.0;
pub const INPUT_LINE_HEIGHT: f32 = 1.25;
pub const PANEL_PAD: f32 = 10.0;
pub const PANEL_GAP: f32 = 8.0;
pub const CASTLE_PAD: f32 = 8.0;
pub const CASTLE_GAP: f32 = 6.0;
pub const CHOICE_PAD: [f32; 2] = [10.0, 7.0];
pub const TIP_PAD: f32 = 8.0;

pub fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: LINE_HEIGHT,
        colour,
    }
}

pub fn input_text() -> TextStyle {
    TextStyle {
        face: 0,
        size: INPUT,
        line_height: INPUT_LINE_HEIGHT,
        colour: INK,
    }
}

pub const CONTROL: Visual = Visual {
    fill: CONTROL_FILL,
    border: EDGE,
    border_colour: CONTROL_EDGE,
    radius: RADIUS,
    shadow: None,
};

pub const fn button_visual() -> Visual {
    CONTROL
}

pub const fn option_visual(selected: bool) -> Visual {
    Visual {
        fill: if selected { SELECTED } else { CONTROL_FILL },
        border_colour: if selected { ACCENT } else { CONTROL_EDGE },
        ..button_visual()
    }
}

pub fn set_button_selected(w: &mut World, n: NodeIdx, selected: bool) {
    w.set_visual(n, option_visual(selected));
    if let Some(sem) = w.rows.semantics.get_mut(&n)
        && sem.selected != Some(selected)
    {
        sem.selected = Some(selected);
        w.sem_dirty.insert(n);
    }
}

pub fn bind_button_selection(
    w: &mut World,
    n: NodeIdx,
    selected: impl Fn(&mut World) -> bool + 'static,
) {
    let hover = w.signal(false);
    w.on_hover(n, move |w, _, over| w.set(hover, over));
    w.effect(move |w| {
        let chosen = selected(w);
        let hovered = w.get(hover);
        let fill = if chosen || hovered {
            choice_fill(chosen, hovered)
        } else {
            CONTROL_FILL
        };
        let item = w.rows.item[n as usize];
        w.track_theme();
        let theme = w.theme_of(item);
        let ink = theme.readable_text_on(INK, if fill == 0 { SAND_FILL } else { fill });
        let scope = w.styles.scope_of(item);
        let style = w.styles.intern_text_in(scope, text(BODY, ink));
        w.set_text_style(n, style);
        w.set_visual(
            n,
            Visual {
                fill,
                border_colour: if chosen { ACCENT } else { BORDER },
                ..button_visual()
            },
        );
        if let Some(sem) = w.rows.semantics.get_mut(&n)
            && sem.selected != Some(chosen)
        {
            sem.selected = Some(chosen);
            w.sem_dirty.insert(n);
        }
    });
}

fn field_frame(w: &mut World, parent: NodeIdx, layout: LayoutStyle) -> NodeIdx {
    let frame = w.node(parent, NodeKind::Box, layout, field_visual());
    w.effect(move |w| {
        let active = w.focus_tracked().is_some_and(|mut n| {
            if !w.fields.contains_key(&n) {
                return false;
            }
            while n != lince_content::rows::NIL {
                if n == frame {
                    return true;
                }
                n = w.rows.parent[n as usize];
            }
            false
        });
        w.set_visual(
            frame,
            Visual {
                border_colour: if active { FOCUS } else { CONTROL_EDGE },
                ..field_visual()
            },
        );
    });
    frame
}

pub fn field_row(w: &mut World, parent: NodeIdx) -> NodeIdx {
    field_frame(
        w,
        parent,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .pad_xy(4., 2.)
            .gap(2.)
            .align(Align::Start, Align::Centre),
    )
}

pub fn message_box(w: &mut World, parent: NodeIdx) -> (NodeIdx, NodeIdx) {
    let container = field_frame(
        w,
        parent,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .pad_xy(5., 4.)
            .gap(4.)
            .align(Align::Start, Align::End),
    );
    let input = w.node(container, NodeKind::Box, column_layout(), Visual::NONE);
    let actions = w.node(
        container,
        NodeKind::Box,
        LayoutStyle::row()
            .pad_xy(0., 2.)
            .gap(2.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    (input, actions)
}

pub fn field_action(w: &mut World, n: NodeIdx) {
    hover_visual(
        w,
        n,
        Visual::NONE,
        Visual {
            fill: SELECTED,
            radius: RADIUS,
            ..Visual::NONE
        },
    );
}

pub fn send_arrow(w: &mut World, b: NodeIdx, ready: impl Fn(&mut World) -> bool + 'static) {
    field_action(w, b);
    let ready = w.memo(ready);
    w.effect(move |w| {
        let on = w.read(ready);
        w.untrack(|w| {
            crate::icon::glyph(
                w,
                b,
                crate::icon::Icon::ArrowUp,
                18.,
                if on { MUTED } else { faded(MUTED, 104) },
            );
            if let Some(sem) = w.rows.semantics.get_mut(&b) {
                sem.disabled = !on;
                w.sem_dirty.insert(b);
            }
        });
    });
}

pub fn menu_option(w: &mut World, node: NodeIdx, border: bool) {
    let rest = Visual {
        fill: OPTION,
        border: if border { LINE } else { 0. },
        border_colour: OPTION_HOVER,
        radius: RADIUS,
        ..Visual::NONE
    };
    w.set_visual(node, rest);
    hover_visual(
        w,
        node,
        rest,
        Visual {
            fill: OPTION_HOVER,
            border_colour: PRESSED,
            ..rest
        },
    );
}

pub const fn field_visual() -> Visual {
    CONTROL
}

pub const fn control_visual() -> Visual {
    CONTROL
}

pub const fn panel_visual() -> Visual {
    Visual {
        fill: PANEL,
        ..Visual::NONE
    }
}

pub const fn floating_visual() -> Visual {
    Visual {
        border: LINE,
        border_colour: BORDER,
        ..panel_visual()
    }
}

pub const fn tip_visual() -> Visual {
    Visual {
        radius: TIP_RADIUS,
        ..floating_visual()
    }
}

pub const fn sand_visual() -> Visual {
    Visual {
        fill: SAND_FILL,
        border: SAND_BORDER,
        border_colour: SAND_EDGE,
        radius: SAND_RADIUS,
        shadow: None,
    }
}

pub const fn castle_visual() -> Visual {
    panel_visual()
}

pub fn row(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .gap(gap)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

pub fn wrap_row(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(ROW_GAP[0], ROW_GAP[1])
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

pub fn form_column(w: &mut World, parent: NodeIdx, min_width: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        column_layout().min_w(min_width).gap(COLUMN_GAP),
        Visual::NONE,
    )
}

pub fn stack(w: &mut World, parent: NodeIdx) -> NodeIdx {
    column(w, parent, COLUMN_GAP)
}

pub fn frame(w: &mut World, parent: NodeIdx, title: &str) -> NodeIdx {
    titled(w, parent, title, PANEL_PAD, PANEL_GAP)
}

pub fn castle_frame(w: &mut World, parent: NodeIdx, title: &str) -> NodeIdx {
    titled(w, parent, title, CASTLE_PAD, CASTLE_GAP)
}

fn titled(w: &mut World, parent: NodeIdx, title: &str, pad: f32, gap: f32) -> NodeIdx {
    let f = w.node(
        parent,
        NodeKind::Box,
        column_layout()
            .h(Sizing::Fill(1.0))
            .pad(pad)
            .gap(gap)
            .clip(),
        castle_visual(),
    );
    if !title.is_empty() {
        heading(w, f, title);
    }
    w.node(
        f,
        NodeKind::Box,
        column_layout().h(Sizing::Fill(1.0)).gap(gap),
        Visual::NONE,
    )
}

pub fn split_view(
    w: &mut World,
    parent: NodeIdx,
    first: (NodeIdx, LayoutStyle),
    second: (NodeIdx, LayoutStyle),
    breakpoint: f32,
) {
    let item = w.rows.item[parent as usize];
    w.effect(move |w| {
        w.track_theme();
        let narrow = w.item_size(item)[0] < breakpoint * w.theme_of(item).font();
        let layout = if narrow {
            LayoutStyle::column()
        } else {
            LayoutStyle::row()
        };
        w.set_layout(
            parent,
            layout
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .gap(COLUMN_GAP)
                .clip(),
        );
        for (node, wide) in [first, second] {
            w.set_layout(
                node,
                if narrow {
                    wide.w(Sizing::Fill(1.)).h(Sizing::Fill(1.))
                } else {
                    wide
                },
            );
        }
    });
}

pub fn form_body(w: &mut World, frame: NodeIdx) -> NodeIdx {
    w.node(
        frame,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(CASTLE_GAP)
            .pad(FOCUS_PAD)
            .scroll_y(),
        Visual::NONE,
    )
}

#[derive(Clone, Copy)]
pub enum FieldWidth {
    Full,
    Columns(usize),
}

impl FieldWidth {
    pub fn for_sample(sample: &str) -> Self {
        if sample.parse::<f64>().is_ok_and(f64::is_finite) {
            Self::Columns(16.max(sample.len()))
        } else {
            Self::Full
        }
    }
}

#[track_caller]
pub fn field(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    value: &str,
    max_chars: usize,
) -> NodeIdx {
    sized_field(w, parent, caption, value, max_chars, FieldWidth::Full)
}

#[track_caller]
pub fn named_field(w: &mut World, parent: NodeIdx, caption: &str, name: &str) -> NodeIdx {
    let parent = match w.layout_of(parent).dir {
        Dir::Row | Dir::Wrap => column(w, parent, INPUT_PAD),
        _ => parent,
    };
    paragraph(w, parent, SMALL, INK, caption);
    local_input(w, parent, LayoutStyle::default().w(Sizing::Fill(1.0)), name)
}

#[track_caller]
pub fn sized_field(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    value: &str,
    max_chars: usize,
    width: FieldWidth,
) -> NodeIdx {
    named_sized_field(w, parent, caption, caption, value, max_chars, width)
}

#[track_caller]
pub fn named_sized_field(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    name: &str,
    value: &str,
    max_chars: usize,
    width: FieldWidth,
) -> NodeIdx {
    let field = named_field(w, parent, caption, name);
    initialise_input(w, field, value, max_chars);
    if let FieldWidth::Columns(columns) = width {
        let layout = LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .pad(INPUT_PAD)
            .min_h(BUTTON_MIN_H);
        let item = w.rows.item[field as usize];
        w.effect(move |w| {
            w.track_theme();
            let theme = w.theme_of(item);
            let cap = columns as f32 * INPUT * 0.65 * theme.font()
                + 2.0 * (INPUT_PAD * theme.padding() + theme.length(EDGE));
            w.set_layout(field, layout.max_w(cap.ceil()));
        });
    }
    field
}

pub fn column(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        column_layout().gap(gap),
        Visual::NONE,
    )
}

pub fn column_layout() -> LayoutStyle {
    LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .align(Align::Stretch, Align::Start)
}

#[track_caller]
pub fn label(w: &mut World, parent: NodeIdx, size: f32, colour: u32, s: &str) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default(), text(size, colour), s);
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    n
}

pub fn paragraph(w: &mut World, parent: NodeIdx, size: f32, colour: u32, s: &str) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        text(size, colour),
        s,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    n
}

#[track_caller]
pub fn value_label(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    size: f32,
    colour: u32,
    name: &str,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let n = w.bound_label(parent, l, text(size, colour), f);
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    n
}

pub fn name_tag(w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
    let tag = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .pad(5.)
            .gap(5.)
            .align(Align::Start, Align::Centre),
        Visual {
            fill: SELECTED,
            radius: RADIUS,
            ..Visual::NONE
        },
    );
    label(w, tag, SMALL, ACCENT, "●");
    let text: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect();
    label(
        w,
        tag,
        BODY,
        INK,
        if text.is_empty() { "Guest" } else { &text },
    );
    tag
}

#[track_caller]
pub fn status(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    live_label(w, parent, name, text(SMALL, MUTED), f)
}

fn live_label(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    style: TextStyle,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let n = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        style,
        f,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(name.into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    n
}

pub fn copyable_output(w: &mut World, label: NodeIdx) {
    w.copyable_text(label, move |w| {
        if let Some(value) = w.rows.text.get(&label).map(|data| data.text.clone()) {
            w.copy_text(&value);
        }
    });
    w.selectable_block(label, label);
}

pub fn report(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    live_output(w, parent, name, text(SMALL, MUTED), f)
}

pub fn live_output(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    style: TextStyle,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let n = live_label(w, parent, name, style, f);
    copyable_output(w, n);
    n
}

#[track_caller]
pub fn make_button(
    w: &mut World,
    n: NodeIdx,
    name: Option<Arc<str>>,
    f: impl Fn(&mut World) + 'static,
) {
    w.on_click(n, Action::Fn(Rc::new(move |w: &mut World, _| f(w))));
    w.rows.handlers.entry(n).or_default().focusable = true;
    w.semantics(
        n,
        Semantics {
            role: Role::Button,
            name,
            ..Default::default()
        },
    );
}

pub const HOVER_TINT: u32 = HOVER;

pub fn hover_group(w: &mut World, root: NodeIdx) -> lince_content::reactive::Signal<bool> {
    fn bind(
        w: &mut World,
        n: NodeIdx,
        hover: lince_content::reactive::Signal<bool>,
        root: NodeIdx,
    ) {
        if n == root || w.rows.handlers.get(&n).is_some_and(|h| h.click.is_some()) {
            w.on_hover(n, move |w, _, over| w.set(hover, over));
        }
        for child in w.rows.children(n).collect::<Vec<_>>() {
            bind(w, child, hover, root);
        }
    }
    let hover = w.signal(false);
    bind(w, root, hover, root);
    hover
}

pub fn hover_visual(w: &mut World, n: NodeIdx, rest: Visual, hovered: Visual) {
    w.on_hover(n, move |w, n, on| {
        w.set_visual(n, if on { hovered } else { rest })
    });
}

pub const TINT: u32 = mixed(Token::Surface, Token::Accent, 3);
pub const SUBTLE: u32 = mixed(Token::Surface, Token::Ink, 1);

pub fn flat_button(w: &mut World, n: NodeIdx, fill: u32) {
    let rest = Visual {
        fill,
        radius: RADIUS,
        ..Visual::NONE
    };
    w.set_visual(n, rest);
    hover_visual(
        w,
        n,
        rest,
        Visual {
            fill: HOVER,
            ..rest
        },
    );
}

pub fn flat_choice(w: &mut World, n: NodeIdx, selected: impl Fn(&mut World) -> bool + 'static) {
    let hover = w.signal(false);
    w.on_hover(n, move |w, _, over| w.set(hover, over));
    w.effect(move |w| {
        let chosen = selected(w);
        let over = w.get(hover);
        w.set_visual(
            n,
            Visual {
                fill: choice_fill(chosen, over),
                radius: RADIUS,
                border: if chosen { EDGE } else { 0. },
                border_colour: ACCENT,
                ..Visual::NONE
            },
        );
        if let Some(sem) = w.rows.semantics.get_mut(&n)
            && sem.selected != Some(chosen)
        {
            sem.selected = Some(chosen);
            w.sem_dirty.insert(n);
        }
    });
}

pub const fn choice_fill(chosen: bool, hovered: bool) -> u32 {
    match (chosen, hovered) {
        (true, _) => SELECTED,
        (false, true) => HOVER,
        (false, false) => 0,
    }
}

pub fn choice(
    w: &mut World,
    row: NodeIdx,
    selected: impl Fn(&mut World) -> bool + 'static,
    cursor: impl Fn(&mut World) -> bool + 'static,
    preview: impl Fn(&mut World, bool) + 'static,
) {
    let mark = choice_mark(w, row);
    let hover = w.signal(false);
    w.on_hover(row, move |w, _, over| {
        w.set(hover, over);
        preview(w, over);
    });
    w.effect(move |w| {
        let chosen = selected(w);
        let over = w.get(hover);
        let active = cursor(w);
        w.track_theme();
        paint_choice(w, row, mark, chosen, over, active);
    });
}

pub(crate) fn choice_mark(w: &mut World, row: NodeIdx) -> NodeIdx {
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default().fixed(3.0, BODY),
        Visual::NONE,
    )
}

pub(crate) fn paint_choice(
    w: &mut World,
    row: NodeIdx,
    mark: NodeIdx,
    chosen: bool,
    over: bool,
    active: bool,
) {
    let fill = match (chosen, over) {
        (true, _) => PRESSED,
        (false, true) => OPTION_HOVER,
        _ => OPTION,
    };
    let theme = w.theme_of(w.rows.item[row as usize]);
    let ink = theme.readable_text_on(INK, if fill == 0 { SURFACE } else { fill });
    w.set_visual(
        row,
        Visual {
            fill,
            radius: RADIUS,
            border: LINE,
            border_colour: if active {
                ink
            } else if chosen || over {
                PRESSED
            } else {
                OPTION_HOVER
            },
            shadow: None,
        },
    );
    w.set_visual(
        mark,
        Visual {
            fill: if chosen { ink } else { 0 },
            radius: 1.5,
            ..Visual::NONE
        },
    );
    if let Some(sem) = w.rows.semantics.get_mut(&row)
        && sem.selected != Some(chosen)
    {
        sem.selected = Some(chosen);
        w.sem_dirty.insert(row);
    }
}

pub fn button_layout() -> LayoutStyle {
    button_size(LayoutStyle::default())
}

pub fn button_size(layout: LayoutStyle) -> LayoutStyle {
    layout
        .pad_xy(BUTTON_PAD[0], BUTTON_PAD[1])
        .min_h(layout.min[1].max(BUTTON_MIN_H))
}

#[track_caller]
pub fn button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    named_button(w, parent, s, s, f)
}

#[track_caller]
pub fn named_button(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = w.label(parent, button_layout(), text(BODY, INK), caption);
    w.set_visual(n, button_visual());
    make_button(w, n, (!name.is_empty()).then(|| name.into()), f);
    n
}

pub fn guarded_button(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    disabled: lince_content::reactive::Signal<bool>,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    action_button(w, parent, caption, disabled, ActionStyle::Normal, f)
}

#[derive(Clone, Copy)]
pub enum ActionStyle {
    Normal,
    Primary,
    Destructive,
}

pub fn action_button(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    disabled: lince_content::reactive::Signal<bool>,
    style: ActionStyle,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = button(w, parent, caption, move |w| {
        if w.peek(disabled) == Some(false) {
            f(w);
        }
    });
    bind_action_style(w, n, style, move |w| w.get(disabled));
    n
}

pub fn bind_action_style(
    w: &mut World,
    n: NodeIdx,
    style: ActionStyle,
    disabled: impl Fn(&mut World) -> bool + 'static,
) {
    w.effect(move |w| {
        let off = disabled(w);
        let item = w.rows.item[n as usize];
        let (fill, border_colour, colour) = match (off, style) {
            (true, _) => (0, DIVIDER, MUTED),
            (false, ActionStyle::Normal) => (CONTROL_FILL, CONTROL_EDGE, INK),
            (false, ActionStyle::Primary) => (PRIMARY_FILL, ACCENT, INK),
            (false, ActionStyle::Destructive) => (CONTROL_FILL, DANGER, DANGER),
        };
        let scope = w.styles.scope_of(item);
        let style = w.styles.intern_text_in(scope, text(BODY, colour));
        w.set_text_style(n, style);
        if let Some(sem) = w.rows.semantics.get_mut(&n) {
            sem.disabled = off;
            w.sem_dirty.insert(n);
        }
        w.set_visual(
            n,
            Visual {
                fill,
                border_colour,
                ..button_visual()
            },
        );
    });
}

pub fn primary_button(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = button(w, parent, caption, f);
    bind_action_style(w, n, ActionStyle::Primary, |_| false);
    n
}

pub fn page_header(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    back: Option<impl Fn(&mut World) + 'static>,
) -> NodeIdx {
    let bar = row(w, parent, COLUMN_GAP);
    if let Some(back) = back {
        let n =
            crate::icon::icon_button(w, bar, crate::icon::Icon::Previous, tr_text("Back"), back);
        w.set_navigates(n, true);
    }
    let label = heading(w, bar, title);
    w.set_layout(label, LayoutStyle::default().w(Sizing::Fill(1.)));
    bar
}

pub fn section_heading(w: &mut World, parent: NodeIdx, caption: &str) -> NodeIdx {
    let bar = row(w, parent, COLUMN_GAP);
    let name = label(w, bar, SUBTITLE, INK, caption);
    w.node(
        bar,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(LINE)),
        Visual {
            fill: DIVIDER,
            ..Visual::NONE
        },
    );
    name
}

#[track_caller]
pub fn boxed_button(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        l.align(Align::Centre, Align::Centre),
        button_visual(),
    );
    w.label(b, LayoutStyle::default(), text(BODY, INK), s);
    make_button(w, b, Some(s.into()), f);
    b
}

#[track_caller]
pub fn bound_button(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = w.bound_label(parent, button_layout(), text(BODY, INK), label);
    w.set_visual(n, button_visual());
    make_button(w, n, (!name.is_empty()).then(|| name.into()), f);
    n
}

#[track_caller]
pub fn toggle_button(
    w: &mut World,
    parent: NodeIdx,
    flag: lince_content::reactive::Signal<bool>,
    name: &str,
    off: &str,
    on: &str,
) -> NodeIdx {
    let captions: [Arc<str>; 2] = [off.into(), on.into()];
    let value = w.memo(move |w| captions[usize::from(w.get(flag))].clone());
    let button = bound_button(
        w,
        parent,
        name,
        move |w| w.read(value),
        move |w| {
            if let Some(current) = w.peek(flag) {
                w.set(flag, !current);
            }
        },
    );
    w.effect(move |w| {
        let checked = w.get(flag);
        let caption = w.read(value);
        w.set_visual(button, option_visual(checked));
        if let Some(sem) = w.rows.semantics.get_mut(&button) {
            sem.checked = Some(checked);
            sem.value = Some(caption);
            w.sem_dirty.insert(button);
        }
    });
    button
}

#[track_caller]
pub fn text_button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default().pad(INPUT_PAD).min_h(BUTTON_MIN_H),
        text(BODY, ACCENT),
        s,
    );
    make_button(w, n, Some(s.into()), f);
    n
}

#[track_caller]
pub fn input(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    name: &str,
    initial: &str,
    max_chars: usize,
) -> NodeIdx {
    let f = local_input(w, parent, l, name);
    initialise_input(w, f, initial, max_chars);
    f
}

fn initialise_input(w: &mut World, f: NodeIdx, initial: &str, max_chars: usize) {
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = max_chars;
    }
    if !initial.is_empty() {
        w.set_field_text(f, initial);
    }
}

#[track_caller]
pub fn local_input(w: &mut World, parent: NodeIdx, l: LayoutStyle, name: &str) -> NodeIdx {
    let l = if l.padding == [0.0; 4] {
        l.pad(INPUT_PAD)
    } else {
        l
    };
    let l = if matches!(l.size[1], Sizing::Fit) {
        l.min_h(l.min[1].max(BUTTON_MIN_H))
    } else {
        l
    };
    let f = w.field(
        parent,
        l,
        field_visual(),
        input_text(),
        FieldBinding::Local,
        false,
    );
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    f
}

pub fn filter_text(w: &mut World, field: NodeIdx) -> lince_content::reactive::Memo<String> {
    w.memo(move |w| {
        w.field_value(field)
            .map(|(text, _)| text.trim().to_lowercase())
            .unwrap_or_default()
    })
}

pub fn scrolling_input(
    w: &mut World,
    holder: NodeIdx,
    layout: LayoutStyle,
    edge: Visual,
    text: TextStyle,
    height_limit: f32,
) -> NodeIdx {
    w.node(
        holder,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        edge,
    );
    let viewport = w.node(
        holder,
        NodeKind::Scroll,
        LayoutStyle {
            max: [f32::INFINITY, height_limit],
            ..LayoutStyle::column().w(Sizing::Fill(1.0)).scroll_y()
        },
        Visual::NONE,
    );
    w.field(
        viewport,
        layout,
        Visual {
            border: edge.border,
            ..Visual::NONE
        },
        text,
        FieldBinding::Local,
        true,
    )
}

pub fn field_text(w: &World, f: NodeIdx) -> String {
    w.field_text(f)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn sync_field(w: &mut World, field: NodeIdx, text: &str) {
    if w.field_text(field).is_some_and(|old| old != text) {
        w.set_field_text(field, text);
    }
}

#[track_caller]
pub fn on_submit(w: &mut World, f: NodeIdx, action: impl Fn(&mut World) + 'static) {
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| action(w))));
    }
}

#[track_caller]
pub fn on_key(
    w: &mut World,
    n: NodeIdx,
    f: impl Fn(&mut World, NodeIdx, u32, bool) -> bool + 'static,
) {
    let h = w.rows.handlers.entry(n).or_default();
    h.focusable = true;
    h.key = Some(Rc::new(f));
}

pub fn block_input(w: &mut World, n: NodeIdx) {
    w.rows.handlers.entry(n).or_default();
    let item = w.rows.item[n as usize];
    w.hit_dirty.insert(item);
}

pub fn edit_body(w: &mut World, n: NodeIdx) {
    w.rows.handlers.entry(n).or_default().edit_body = true;
    let item = w.rows.item[n as usize];
    w.hit_dirty.insert(item);
}

pub fn tip(w: &mut World, n: NodeIdx, text: &str, anchored: bool) {
    let h = w.rows.handlers.entry(n).or_default();
    h.tooltip = Some(text.into());
    h.tooltip_anchored = anchored;
    let item = w.rows.item[n as usize];
    w.hit_dirty.insert(item);
}

pub fn tip_label(
    w: &mut World,
    control: NodeIdx,
    l: LayoutStyle,
    style: TextStyle,
    anchored: bool,
    mut f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    tip(w, control, "", anchored);
    w.bound_label(control, l, style, move |w| {
        let t = f(w);
        w.rows.handlers.entry(control).or_default().tooltip = Some(t.clone());
        t
    })
}

pub const INFO: f32 = 16.0;

pub fn help(w: &mut World, row: NodeIdx, help: impl Into<Arc<str>>) {
    let help: Arc<str> = help.into();
    if help.trim().is_empty() {
        return;
    }
    w.effect(move |w| {
        if !w.tooltip_setting() {
            return;
        }
        w.untrack(|w| {
            let mark = crate::icon::glyph(w, row, crate::icon::Icon::Info, INFO, INK);
            make_button(w, mark, Some(format!("Info: {help}").into()), |_w| {});
            tip(w, mark, &help, false);
        });
    });
}

pub fn say(w: &mut World, s: lince_content::reactive::Signal<Arc<str>>, msg: &str) {
    w.set(s, Arc::from(msg));
}

pub fn switch_as(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    words: Option<&str>,
    on: impl FnMut(&mut World) -> bool + 'static,
    flip: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(8.)
            .min_h(BUTTON_MIN_H)
            .pad_xy(if words.is_some() { 8. } else { 4. }, 0.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    hover_visual(
        w,
        b,
        Visual::NONE,
        Visual {
            fill: HOVER,
            radius: RADIUS,
            ..Visual::NONE
        },
    );
    let track = w.node(
        b,
        NodeKind::Box,
        LayoutStyle::row().fixed(34., 20.).pad(3.),
        Visual::NONE,
    );
    w.node(
        track,
        NodeKind::Box,
        LayoutStyle::default().fixed(14., 14.),
        Visual {
            fill: SURFACE,
            radius: 7.,
            ..Visual::NONE
        },
    );
    let on = w.memo(on);
    match words {
        Some(words) => {
            w.label(b, LayoutStyle::default(), text(BODY, INK), words);
        }
        None => {
            w.bound_label(b, LayoutStyle::default(), text(BODY, INK), move |w| {
                Arc::from(if w.read(on) { "On" } else { "Off" })
            });
        }
    }
    make_button(w, b, Some(name.into()), flip);
    let name: Arc<str> = name.into();
    w.effect(move |w| {
        let checked = w.read(on);
        w.untrack(|w| {
            w.set_layout(
                track,
                LayoutStyle::row().fixed(34., 20.).pad(3.).align(
                    if checked { Align::End } else { Align::Start },
                    Align::Centre,
                ),
            );
            w.set_visual(
                track,
                Visual {
                    fill: if checked {
                        mixed(Token::SandBackground, Token::Ink, 13)
                    } else {
                        mixed(Token::SandBackground, Token::Ink, 9)
                    },
                    radius: 10.,
                    ..Visual::NONE
                },
            );
            w.semantics(
                b,
                Semantics {
                    role: Role::CheckBox,
                    name: Some(name.clone()),
                    checked: Some(checked),
                    ..Default::default()
                },
            );
        });
    });
    b
}

pub fn toggle(
    w: &mut World,
    parent: NodeIdx,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = w.bound_label(parent, button_layout(), text(BODY, INK), label);
    w.set_visual(n, button_visual());
    make_button(w, n, None, f);
    n
}

pub fn heading(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default(), text(TITLE, INK), s);
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    n
}

pub fn keyed<K: Clone + PartialEq + 'static>(
    w: &mut World,
    parent: NodeIdx,
    mut keys: impl FnMut(&mut World) -> Vec<K> + 'static,
    build: impl Fn(&mut World, NodeIdx, &K) -> NodeIdx + 'static,
) {
    use lince_content::reactive::ScopeId;
    let host = w.current_scope();
    let mut shown: Vec<(K, ScopeId, NodeIdx)> = Vec::new();
    w.effect(move |w| {
        let want = keys(w);
        w.untrack(|w| {
            let mut kept: Vec<(K, ScopeId, NodeIdx)> = Vec::with_capacity(want.len());
            for (k, s, n) in shown.drain(..) {
                if want.contains(&k) {
                    kept.push((k, s, n));
                } else if w.rt.scope_alive(s) {
                    w.dispose(s);
                }
            }
            let mut next: Vec<(K, ScopeId, NodeIdx)> = Vec::with_capacity(want.len());
            for k in &want {
                if next.iter().any(|e| e.0 == *k) {
                    continue;
                }
                match kept.iter().position(|x| x.0 == *k) {
                    Some(j) => next.push(kept.swap_remove(j)),
                    None => {
                        let s = w.new_scope_in(host);
                        let n = w.within(s, |w| build(w, parent, k));
                        next.push((k.clone(), s, n));
                    }
                }
            }
            let order: Vec<NodeIdx> = next
                .iter()
                .map(|e| e.2)
                .filter(|n| w.rows.is_live(*n))
                .collect();
            let actual: Vec<NodeIdx> = w
                .rows
                .children(parent)
                .filter(|c| order.contains(c))
                .collect();
            if actual != order {
                for &n in &order {
                    w.rows.detach(n);
                    w.rows.append(parent, n);
                    w.rows.mark(n, lince_content::rows::dirty::PLACE);
                    if w.owners.contains_key(&n) {
                        w.moved_owners.insert(n);
                    }
                }
                let item = w.rows.item[parent as usize];
                w.rows.mark(
                    parent,
                    lince_content::rows::dirty::STRUCT | lince_content::rows::dirty::MEASURE,
                );
                let b = w.rows.content_boundary(parent);
                w.paint_dirty.insert(b);
                w.layout_dirty.insert(item);
                w.hit_dirty.insert(item);
            }
            shown = next;
        });
    });
}
