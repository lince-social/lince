//! The look the controls and the workspace components share, and the small parts they are made of: colours, text styles,
//! labels, buttons, text inputs, status lines. Every control has a role and a name (X3), so screen
//! readers and the test protocol find it; buttons take the keyboard (Tab reaches them, Enter and
//! Space press them, Content's defaults).
//!
//! Colours are references to the theme's tokens ([`crate::theme`]): constants, used wherever a
//! literal was, that Content resolves against the theme and resolves again when it changes, in
//! place. In every colour scheme they keep every text at a contrast of at least 3.0 against the
//! surface it sits on (`05am` §4). A component's own colour is [`token`], [`mixed`] or [`faded`].

use crate::theme::Token;
use lince_content::reactive::RtExt;
use lince_content::rows::{Action, Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::world::{FieldBinding, World};
use std::rc::Rc;
use std::sync::Arc;

mod rows;
pub use rows::{data_row, progress, table_cells, table_header};

pub use crate::theme::{faded, length, mixed, token};
/// A label in the interface's language: `look::tr(look::Tr::Save)`, from the product's catalogue
/// (`lince_content::lang`). A label the catalogue has no key for is plain English text; a name
/// that comes as English text (a table of constants) goes through `look::tr_text`.
pub use lince_content::lang::{Token as Tr, tr, tr_text};

/// Text and icons ("Interface text and icons"). Inside a Sand or a Castle it is the Sand's text
/// colour ("Sand text"), as the old interface's text was: Content's table for a styled item
/// gives this slot the item's Sand text (`theme::table`).
pub const INK: u32 = token(Token::Ink);
/// A step back from primary text, still resolved against the item's own surface.
pub const MUTED: u32 = mixed(Token::Ink, Token::Surface, 2);
/// Focus, active actions and deliberate decoration.
pub const ACCENT: u32 = token(Token::Accent);
/// Errors and destructive controls.
pub const DANGER: u32 = token(Token::Error);
/// Warnings.
pub const WARNING: u32 = token(Token::Warning);
/// A panel's background ("Panel background").
pub const PANEL: u32 = token(Token::Surface);
/// Menus, dropdowns, popups, tooltips, icon buttons: the old ones were "Panel background" too.
pub const SURFACE: u32 = token(Token::Surface);
/// The foreground stays Ink for both selected and ordinary rows. Tint the
/// surface toward it slightly, independently of the user's accent colour.
pub const SELECTED: u32 = mixed(Token::Surface, Token::Ink, 3);
/// Resting edges are quieter than the focus ring.
pub const BORDER: u32 = mixed(Token::Surface, Token::Ink, 8);
/// Dividers carry no interaction.
pub const DIVIDER: u32 = mixed(Token::Surface, Token::Ink, 3);
/// A slider's track and its value box's border ("Canvas grid", as the old slider's).
pub const TRACK: u32 = token(Token::CanvasGrid);
/// A table's lines ("Table grid").
pub const TABLE: u32 = token(Token::TableGrid);
/// A Sand's or Castle's frame: "Sand background", "Sand border", "Sand text".
pub const SAND_FILL: u32 = token(Token::SandBackground);
pub const SAND_EDGE: u32 = token(Token::SandBorder);
pub const SAND_INK: u32 = token(Token::SandInk);
/// Edit mode's connections ("Edit mode connections", "Edit mode connection fill").
pub const CONNECTIONS: u32 = token(Token::Connections);
pub const CONNECTION_FILL: u32 = token(Token::ConnectionFill);
/// The screen behind a modal: black at half opacity, the old interface's own literal (it had no
/// token for it).
pub const SCRIM: u32 = rgba(0, 0, 0, 128);
/// A control's corner radius ("Button roundness") and border thickness ("Control border
/// thickness"), for a `Visual`.
pub const RADIUS: f32 = length(Token::ControlRoundness);
pub const EDGE: f32 = length(Token::ControlBorder);
/// A Sand's or Castle's corner radius ("Sand roundness") and border ("Sand border thickness").
pub const SAND_RADIUS: f32 = length(Token::Roundness);
pub const SAND_BORDER: f32 = length(Token::BorderWidth);
/// A tooltip's corner radius ("Tooltip roundness").
pub const TIP_RADIUS: f32 = length(Token::TooltipRoundness);
/// The thin line the old panels, menus and tooltips were drawn with (a literal 1 px there).
pub const LINE: f32 = 1.0;

/// A button's label (the old 14 px).
pub const BODY: f32 = 14.0;
/// A field's caption (the old 13 px).
pub const SMALL: f32 = 13.0;
/// Compact panel status lines.
pub const STATUS: f32 = 12.0;
/// A field's text (the old editors' 16 px).
pub const INPUT: f32 = 16.0;
/// A panel's or Castle's title (the old 20 px).
pub const TITLE: f32 = 20.0;
/// The old line height: Bevy's default, 1.2 times the size.
pub const LINE_HEIGHT: f32 = 1.2;
/// A panel row's gaps: 8 between controls, 6 between wrapped lines (the old `controls::row`).
pub const ROW_GAP: [f32; 2] = [8.0, 6.0];
/// A column's gap (the old `controls::column`).
pub const COLUMN_GAP: f32 = 8.0;
/// A button's padding (8 × 5) and least height (30, its border inside), the old
/// `sand_panel::button`'s: the old File Explorer Castle's buttons measure 30 px.
pub const BUTTON_PAD: [f32; 2] = [8.0, 5.0];
pub const BUTTON_MIN_H: f32 = 30.0;
/// Clearance for Content's outside focus ring on scrolling form edges.
pub const FOCUS_PAD: f32 = 4.0;
/// Headings embedded in compact boards and lists.
pub const SECTION: f32 = 18.0;
pub const SUBTITLE: f32 = 15.0;
/// Emphasised text within a panel.
pub const LEAD: f32 = 16.0;
/// A one-line field's padding (the old `single_line_editor`'s 4) and line height (20 px of 16): with
/// its 1 px border, 30 px, as the old File Explorer Castle's fields measure.
pub const INPUT_PAD: f32 = 4.0;
pub const INPUT_LINE_HEIGHT: f32 = 1.25;
/// A panel's padding and gap (the old `sand_panel::frame`: 10 and 8).
pub const PANEL_PAD: f32 = 10.0;
pub const PANEL_GAP: f32 = 8.0;
/// A Castle's frame: padding 8, gap 6 (the old Castles').
pub const CASTLE_PAD: f32 = 8.0;
pub const CASTLE_GAP: f32 = 6.0;
/// A menu's or dropdown's choice: padding 10 × 7 (the old dropdown's).
pub const CHOICE_PAD: [f32; 2] = [10.0, 7.0];
/// A tooltip's padding (8) and text (14), the old tooltip's.
pub const TIP_PAD: f32 = 8.0;

/// A text style of the shared face, at the old line height.
pub fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: LINE_HEIGHT,
        colour,
    }
}

/// A field's text style: 16 px Ink on a 20 px line, the old editors'.
pub fn input_text() -> TextStyle {
    TextStyle {
        face: 0,
        size: INPUT,
        line_height: INPUT_LINE_HEIGHT,
        colour: INK,
    }
}

/// Shared geometry for resting controls. Focus is drawn separately by Content.
pub const fn button_visual() -> Visual {
    Visual {
        fill: 0,
        border: EDGE,
        border_colour: BORDER,
        radius: RADIUS,
        shadow: None,
    }
}

/// A button with a lasting selected or checked state. Focus remains a
/// separate ring and does not affect the selected fill.
pub const fn option_visual(selected: bool) -> Visual {
    Visual {
        fill: if selected { SELECTED } else { 0 },
        border_colour: if selected { INK } else { BORDER },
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

pub const fn field_visual() -> Visual {
    Visual {
        radius: 0.0,
        ..button_visual()
    }
}

pub const fn control_visual() -> Visual {
    Visual {
        fill: SURFACE,
        ..button_visual()
    }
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

/// The frame of a Sand or a Castle on the canvas: "Sand background", "Sand border" at "Sand
/// border thickness", "Sand roundness" (the old interface gave every canvas item this frame).
pub const fn sand_visual() -> Visual {
    Visual {
        fill: SAND_FILL,
        border: SAND_BORDER,
        border_colour: SAND_EDGE,
        radius: SAND_RADIUS,
        shadow: None,
    }
}

/// A Castle's own frame inside its Sand: "Panel background", square corners (the old Castles').
pub const fn castle_visual() -> Visual {
    panel_visual()
}

/// A row of controls.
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

/// A wrapping row of controls, the old panels' (`controls::row`): the width of its parent, 8
/// between controls, 6 between lines, each line's controls centred on it.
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

/// A column the width of its parent, 8 between its children (the old `controls::column`).
pub fn stack(w: &mut World, parent: NodeIdx) -> NodeIdx {
    column(w, parent, COLUMN_GAP)
}

/// A panel filling `parent`: "Panel background", padding 10, 8 between its parts, clipped, a
/// 20 px Ink title, and under it the body this returns (a column that takes the rest, 8 between
/// its children). The old `sand_panel::frame`.
pub fn frame(w: &mut World, parent: NodeIdx, title: &str) -> NodeIdx {
    titled(w, parent, title, PANEL_PAD, PANEL_GAP)
}

/// A Castle's frame filling `parent`: "Panel background", square, padding 8, 6 between its
/// parts, a 20 px Ink title, and the body this returns (6 between its children). The old Castles'.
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

/// A scrollable form body inside a Castle. Narrow windows and enlarged text
/// must still leave the last action reachable.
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

/// A preferred display width. This never changes what the editor accepts.
#[derive(Clone, Copy)]
pub enum FieldWidth {
    Full,
    Columns(usize),
}

impl FieldWidth {
    /// Older form declarations supply a sample, not a type. Only a scalar
    /// sample suggests a compact field. Never resize from the user's draft.
    pub fn for_sample(sample: &str) -> Self {
        if sample.parse::<f64>().is_ok_and(f64::is_finite) {
            Self::Columns(16.max(sample.len()))
        } else {
            Self::Full
        }
    }
}

/// A caption stays visible, including any unit, even when the field is empty.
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

/// One-line field with a localised caption, a stable accessible name and
/// the editor's default input limit.
#[track_caller]
pub fn named_field(w: &mut World, parent: NodeIdx, caption: &str, name: &str) -> NodeIdx {
    // A wrapping line must never strand the caption on the previous line
    // or interleave a group of captions with unrelated answers.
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

/// A compact field with a stable accessible name and an explicit visible
/// unit. The unit never enters the editable text or the field's parser.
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
            // Only the cap is in resolved pixels. Content scales the padding.
            let cap = columns as f32 * INPUT * 0.65 * theme.font()
                + 2.0 * (INPUT_PAD * theme.padding() + theme.length(EDGE));
            w.set_layout(field, layout.max_w(cap.ceil()));
        });
    }
    field
}

/// A column filling its parent's width.
pub fn column(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        column_layout().gap(gap),
        Visual::NONE,
    )
}

/// A column the width of its parent whose children are as wide as it (the old columns: Bevy's
/// `align_items` stretched by default, so a button in a column was the column's width).
pub fn column_layout() -> LayoutStyle {
    LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .align(Align::Stretch, Align::Start)
}

/// A fixed label with a role and a name.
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

/// A label that wraps inside its parent's width.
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

/// A label kept current by a computation, named `name` for the test protocol (its text is its
/// value).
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

/// A status line: named `name`, its text its value, announced politely when it changes.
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

/// Opt a plain, non-interactive readout into text selection. With no
/// selection, Ctrl+C copies its current contents, including line breaks.
pub fn copyable_output(w: &mut World, label: NodeIdx) {
    w.copyable_text(label, move |w| {
        if let Some(value) = w.rows.text.get(&label).map(|data| data.text.clone()) {
            w.copy_text(&value);
        }
    });
    w.selectable_block(label, label);
}

/// A live, selectable result. Keep secrets and draggable controls separate.
pub fn report(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    live_output(w, parent, name, text(SMALL, MUTED), f)
}

/// Keep the type role of the surrounding board or list while sharing the
/// same live announcement, selection and copy behaviour as a form report.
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

/// Makes `n` a focusable button named `name` that runs `f`.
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

/// The tint a control takes while the pointer is over it.
pub const HOVER_TINT: u32 = faded(ACCENT, 36);

/// A hover highlight: `n` looks `hovered` while the pointer is over it and `rest` otherwise. The
/// Stage tells Content only when the pointer enters and leaves (`World::on_hover`, Content's
/// C-119): nothing per motion.
pub fn hover_visual(w: &mut World, n: NodeIdx, rest: Visual, hovered: Visual) {
    w.on_hover(n, move |w, n, on| {
        w.set_visual(n, if on { hovered } else { rest })
    });
}

/// The chosen value remains distinct even under the pointer.
pub const fn choice_fill(chosen: bool, hovered: bool) -> u32 {
    match (chosen, hovered) {
        (true, true) => mixed(Token::Surface, Token::Ink, 4),
        (true, false) => SELECTED,
        (false, true) => mixed(Token::Surface, Token::Ink, 1),
        (false, false) => 0,
    }
}

/// Decorate a choice before adding its label. Keep the saved value visible
/// even under the pointer or while the keyboard explores another option.
/// A virtual list has one focus target and supplies its own cursor. Ordinary
/// rows get the native focus ring from Content.
pub fn choice(
    w: &mut World,
    row: NodeIdx,
    selected: impl Fn(&mut World) -> bool + 'static,
    cursor: impl Fn(&mut World) -> bool + 'static,
    preview: impl Fn(&mut World, bool) + 'static,
) {
    let mark = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default().fixed(3.0, BODY),
        Visual::NONE,
    );
    let hover = w.signal(false);
    w.on_hover(row, move |w, _, over| {
        w.set(hover, over);
        preview(w, over);
    });
    w.effect(move |w| {
        let chosen = selected(w);
        let over = w.get(hover);
        let active = cursor(w);
        let fill = choice_fill(chosen, over);
        w.track_theme();
        let theme = w.theme_of(w.rows.item[row as usize]);
        let ink = theme.readable_on(INK, if fill == 0 { SURFACE } else { fill });
        w.set_visual(
            row,
            Visual {
                fill,
                radius: RADIUS,
                // Reserve the same space in every state so the label stays put.
                border: LINE,
                border_colour: if active { ink } else { 0 },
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
    });
}

/// The layout of a text button: padding 8 × 5, at least 30 high (the old `sand_panel::button`).
pub fn button_layout() -> LayoutStyle {
    button_size(LayoutStyle::default())
}

/// Keep the caller's direction, width and any larger minimum.
pub fn button_size(layout: LayoutStyle) -> LayoutStyle {
    layout
        .pad_xy(BUTTON_PAD[0], BUTTON_PAD[1])
        .min_h(layout.min[1].max(BUTTON_MIN_H))
}

/// A button named by its text. The label carries the frame so `w.text_of` reads it.
#[track_caller]
pub fn button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    named_button(w, parent, s, s, f)
}

/// A translated or shortened caption can have a separate accessible name.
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

/// Disable an action while its operation is outstanding. Check again at
/// dispatch so two presses in one event batch cannot start duplicate work.
pub fn guarded_button(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    disabled: lince_content::reactive::Signal<bool>,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = button(w, parent, caption, move |w| {
        if w.peek(disabled) == Some(false) {
            f(w);
        }
    });
    w.effect(move |w| {
        let off = w.get(disabled);
        let scope = w.styles.scope_of(w.rows.item[n as usize]);
        let style = w
            .styles
            .intern_text_in(scope, text(BODY, if off { MUTED } else { INK }));
        w.set_text_style(n, style);
        if let Some(sem) = w.rows.semantics.get_mut(&n) {
            sem.disabled = off;
            w.sem_dirty.insert(n);
        }
        w.set_visual(
            n,
            Visual {
                border_colour: if off { DIVIDER } else { BORDER },
                ..button_visual()
            },
        );
    });
    n
}

/// A bordered button at layout `l`, its label centred (the old buttons, at a size of the
/// caller's).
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

/// A button whose label a computation keeps current, under a fixed accessible name (the old
/// button's look).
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

/// A two-state setting with a stable accessible name. The caption names
/// the current state, so colour is never the only cue.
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

/// A link-like text button with no frame: a 14 px accent label, padding 4 (for a row of choices
/// inside a line of text; the old buttons all had frames, so prefer [`button`]).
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

/// A one-line text input of its own (not bound to a Record), at most `max_chars` characters,
/// starting with `initial`. The caller can provide custom padding.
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

/// An empty editor using Content's default limit. The accessible name can
/// stay stable when the application translates its visible caption.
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

/// A case-insensitive local filter. Field notifications include caret and
/// focus moves, so only invalidate the results when the query itself changes.
pub fn filter_text(w: &mut World, field: NodeIdx) -> lince_content::reactive::Memo<String> {
    w.memo(move |w| {
        w.field_value(field)
            .map(|(text, _)| text.trim().to_lowercase())
            .unwrap_or_default()
    })
}

/// A local multi-line field in a free box with room for a placeholder.
/// Cap the viewport, leaving the full editor inside it so keyboard navigation
/// can reveal the caret. The outline stays put when the text scrolls.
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

/// The committed text of a field, trimmed.
pub fn field_text(w: &World, f: NodeIdx) -> String {
    w.field_text(f)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Same text means the current selection, composition and undo history
/// already describe the right value. Avoid replacing it on a refresh.
pub fn sync_field(w: &mut World, field: NodeIdx, text: &str) {
    if w.field_text(field).is_some_and(|old| old != text) {
        w.set_field_text(field, text);
    }
}

/// Runs `action` when Enter is pressed in field `f` (not while composing, not on key repeat).
#[track_caller]
pub fn on_submit(w: &mut World, f: NodeIdx, action: impl Fn(&mut World) + 'static) {
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| action(w))));
    }
}

/// Gives `n` a key handler (it runs before Content's defaults; return `true` when the key was
/// used) and makes it focusable.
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

/// A region that takes presses without acting on them: the canvas below does not get them (a
/// panel's background, a dialog's card). It is the element's body: in edit mode a press there moves
/// the element, while a press on a control (a CLICK, TEXT or FOCUSABLE region) reaches the control.
/// For an opaque frame, solid in both modes (stage DS-38); see-through gaps take [`edit_body`].
pub fn block_input(w: &mut World, n: NodeIdx) {
    w.rows.handlers.entry(n).or_default();
    let item = w.rows.item[n as usize];
    w.hit_dirty.insert(item);
}

/// The element's body in edit mode only (stage DS-38, `hit_flags::EDIT_BODY`): over `n` (a
/// toolbar's row, whose gaps between its controls show the canvas), in edit mode a press selects
/// and moves the element and its edges resize it, and outside edit mode the pointer passes through
/// to what lies below. Its region comes before its children's, so the controls on it stay above
/// it and keep their presses in both modes.
pub fn edit_body(w: &mut World, n: NodeIdx) {
    w.rows.handlers.entry(n).or_default().edit_body = true;
    let item = w.rows.item[n as usize];
    w.hit_dirty.insert(item);
}

/// Gives control `n` a tooltip: the tooltip element shows `text` when the pointer enters the control
/// or the keyboard reaches it (`05ac` §5, TT2); `anchored`: it never times out (the toolbar's
/// controls, CC12, TT13). The text is the control's name, as its accessible name is (TT1).
pub fn tip(w: &mut World, n: NodeIdx, text: &str, anchored: bool) {
    let h = w.rows.handlers.entry(n).or_default();
    h.tooltip = Some(text.into());
    h.tooltip_anchored = anchored;
    let item = w.rows.item[n as usize];
    w.hit_dirty.insert(item);
}

/// A caption of control `control` kept current by a computation, which is also the control's
/// tooltip (a toggle that reads "Tiling on": TT1, a new label changes both): one computation for
/// both. Only the text changes, read when the tooltip shows, so the hit map is not rebuilt.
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

/// The info mark's side (TT6).
pub const INFO: f32 = 16.0;

/// Help for a control, shown through an info mark only while the tooltip setting is on (TT4–TT8,
/// `World::tooltip_setting`, off by default): a 16 × 16 mark appended to `row` (call this right
/// after the control, so the mark follows it), a button in the Tab order named "Info: {text}"
/// whose tooltip is the help; pressing it does nothing to the control (TT7). With the setting off
/// nothing is built and the layout is unchanged; turning it off takes every mark away (TT8).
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

/// A signal-backed message for a status line, set from handlers.
pub fn say(w: &mut World, s: lince_content::reactive::Signal<Arc<str>>, msg: &str) {
    w.set(s, Arc::from(msg));
}

/// A button whose text a computation keeps current and whose accessible name is that text (a
/// toggle that reads "Tiling on" or "Tiling off").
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

/// A section heading, or a panel's or Castle's title: 20 px Ink (the old `frame`'s title).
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

/// Children of `parent` kept in step with a list of keys: a key that appears gets its rows,
/// built by `build` in a scope of its own; a key that goes has its scope disposed; a key that
/// stays keeps its rows (and the text, caret and focus of its fields), moved into place, not
/// rebuilt. Everything belongs to the scope this is called in.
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
