//! The look and the small controls every board shares: colours, text styles, a frame, titles,
//! buttons, text inputs and status lines. Each control has a role and a name (X3), so screen
//! readers and the test protocol find it; buttons take the keyboard (Tab reaches them, Enter
//! and Space press them).

use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{Action, Live, NodeIdx, NodeKind, Role, Semantics, dirty};
use lince_content::style::{Align, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::world::{FieldBinding, World};
use lince_controls::look;
use lince_controls::theme::{Token, length, token};
use std::rc::Rc;
use std::sync::Arc;

/// A label in the interface's language: `kit::tr(kit::Tr::Save)`, from the product's catalogue
/// (`lince_content::lang`). A label the catalogue has no key for is plain English text; a name
/// that comes as English text (a table of constants) goes through `kit::tr_text`.
pub use lince_content::lang::{Token as Tr, tr, tr_text};

/// Text.
pub const INK: u32 = look::INK;
/// Secondary text: counts, hints, ids.
pub const MUTED: u32 = look::MUTED;
/// Controls.
pub const ACCENT: u32 = look::ACCENT;
/// Errors and destructive controls.
pub const DANGER: u32 = look::DANGER;
/// A component's frame.
pub const PANEL: u32 = look::PANEL;
/// Lists, fields, cards.
pub const SURFACE: u32 = look::SURFACE;
/// The selected row.
pub const SELECTED: u32 = look::SELECTED;
/// Field borders and separators.
pub const BORDER: u32 = look::BORDER;
/// A rule and a quote's bar: lighter than a field's border.
pub const EDGE: u32 = look::mixed(Token::Surface, Token::Ink, 3);
/// Emphasised text: between the text and the secondary text.
pub const EMPHASIS: u32 = look::mixed(Token::Ink, Token::Surface, 3);
/// Inline code.
pub const CODE: u32 = look::WARNING;
/// A code block's background: two steps off the panel.
pub const CODE_FILL: u32 = look::mixed(Token::Surface, Token::Ink, 2);

/// A text style of the shared face.
pub fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: 1.3,
        colour,
    }
}

/// The product's panel background ("Panel background"), as the old Castles, cards and controls
/// took it: the token itself, not a step off it.
pub const BACKGROUND: u32 = token(Token::Surface);
/// The canvas background ("Canvas background"): the body of a Castle that shows Records.
pub const CANVAS: u32 = token(Token::CanvasBackground);
/// A control's border thickness ("Control border thickness") and corner radius ("Button
/// roundness"), for a `Visual`.
pub const CONTROL_BORDER: f32 = length(Token::ControlBorder);
pub const CONTROL_RADIUS: f32 = length(Token::ControlRoundness);

/// The frame a Castle draws its rows in, as the product's Castle frame: a column filling the
/// item on the panel background, 8 px padding, 6 px between rows, square.
pub fn frame(w: &mut World, root: NodeIdx) -> NodeIdx {
    w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(8.0)
            .gap(6.0)
            .clip(),
        Visual {
            fill: BACKGROUND,
            ..Visual::NONE
        },
    )
}

/// A Castle's header: its title, then its controls, 6 px apart, centred on the title.
pub fn header(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(6.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

/// The look of the product's buttons: no fill of their own, the accent border at the control
/// border thickness, the button roundness.
pub const fn button_visual() -> Visual {
    Visual {
        fill: 0,
        border: CONTROL_BORDER,
        border_colour: ACCENT,
        radius: CONTROL_RADIUS,
        shadow: None,
    }
}

/// The look of the product's cards and floating panels: the panel background, a 1 px accent
/// border, square.
pub const fn card_visual() -> Visual {
    Visual {
        fill: BACKGROUND,
        border: 1.0,
        border_colour: ACCENT,
        radius: 0.0,
        shadow: None,
    }
}

/// `l` with `x` px of padding left and right and `y` px top and bottom.
pub fn pad_xy(l: LayoutStyle, x: f32, y: f32) -> LayoutStyle {
    LayoutStyle {
        padding: [x, y, x, y],
        ..l
    }
}

/// A button's layout: 8 × 4 px padding, at least 30 px tall.
pub fn button_layout(l: LayoutStyle) -> LayoutStyle {
    LayoutStyle {
        min: [l.min[0], 30.0],
        align: [l.align[0], Align::Centre],
        ..pad_xy(l, 8.0, 4.0)
    }
}

/// A button's box.
fn button_box(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        button_layout(LayoutStyle::row()),
        button_visual(),
    )
}

/// A component's title.
pub fn title(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let t = w.label(parent, LayoutStyle::default(), text(18.0, INK), s);
    w.semantics(
        t,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    t
}

/// A row of controls.
pub fn row(w: &mut World, parent: NodeIdx, gap: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)).gap(gap),
        Visual::NONE,
    )
}

/// A fixed label with a role and a name.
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

/// A label kept current by a computation, named `name` for the test protocol (its text is its
/// value).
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

/// The status line of a component: named "status", its text its value, announced politely to
/// assistive technology when it changes (`05ah` step 2).
pub fn status(
    w: &mut World,
    parent: NodeIdx,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let n = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        text(12.0, INK),
        f,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some("status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    n
}

fn make_button(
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

/// A button with a fixed label, as the product's Castle buttons: a bordered box (8 × 4 px
/// padding, at least 30 px tall) around a 14 px label; its accessible name is the label.
pub fn button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = button_box(w, parent);
    w.label(b, LayoutStyle::default(), text(14.0, INK), s);
    make_button(w, b, Some(s.into()), f);
    b
}

/// A button whose label a computation keeps current, under a fixed accessible name.
pub fn bound_button(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = button_box(w, parent);
    w.bound_label(b, LayoutStyle::default(), text(14.0, INK), label);
    make_button(w, b, Some(name.into()), f);
    b
}

/// A button named by its own (changing) text, as list rows' title buttons are: the product's
/// bordered button, laid out by `l` (its padding and minimum height are the button's).
pub fn text_button(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    style: TextStyle,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(parent, NodeKind::Box, button_layout(l), button_visual());
    let ll = if matches!(l.size[0], Sizing::Fill(_)) {
        LayoutStyle::default().w(Sizing::Fill(1.0))
    } else {
        LayoutStyle::default()
    };
    w.bound_label(b, ll, style, label);
    make_button(w, b, None, f);
    b
}

/// The look of an editable field, as the product's editors: no fill of their own, the accent
/// border at the control border thickness, square.
pub fn field_visual() -> Visual {
    Visual {
        fill: 0,
        border: CONTROL_BORDER,
        border_colour: ACCENT,
        radius: 0.0,
        shadow: None,
    }
}

/// A one-line text input of its own (not bound to a Record), at most `max_chars` characters: the
/// product's single-line editor (16 px text on 20 px lines, 4 px padding).
pub fn input(w: &mut World, parent: NodeIdx, name: &str, max_chars: usize) -> NodeIdx {
    let f = w.field(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
        field_visual(),
        TextStyle {
            line_height: 1.25,
            ..text(16.0, INK)
        },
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
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = max_chars;
    }
    f
}

thread_local! {
    /// The workspace each output shows (`ShellEvent::WorkspaceShown`): where a dialog goes.
    static SHOWN: std::cell::RefCell<Vec<(u8, u8)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Follows which workspace each output shows (once, at [`crate::Boards::install`]).
pub fn follow_shown(w: &mut World) {
    let root = w.rt.root();
    w.within(root, |w| {
        w.on_shell(Rc::new(
            |_w: &mut World, ev: &lince_content::world::ShellEvent| {
                if let lince_content::world::ShellEvent::WorkspaceShown { output, workspace } = ev {
                    SHOWN.with(|s| {
                        let mut s = s.borrow_mut();
                        s.retain(|(o, _)| o != output);
                        s.push((*output, *workspace));
                    });
                }
            },
        ));
    });
}

/// The width of a dialog's card, or 95 % of the output, as the product's.
pub const DIALOG_WIDTH: f32 = 400.0;

/// The product's dialog over the whole output (the threads' deletion question): the screen
/// behind at the old scrim (black at 50 %), the card in its middle — 400 px wide or 95 % of the
/// output, the panel background, square, 16 px of padding, 12 px between its rows — filled by
/// `build`; modal, so it takes the keyboard and the Stage remembers where it was. It shows over the
/// output that shows element `about` (the old one opened on the root of the output its thread was
/// on); over the first output's workspace when the Stage does not place `about`. Returns the
/// element, for [`close_dialog`].
pub fn dialog(
    w: &mut World,
    title: &str,
    about: lince_content::vocab::ItemId,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> Option<lince_content::vocab::ItemId> {
    use lince_content::vocab::{CoverRect, Pose, Visible, layer};
    let item = w
        .alloc_item()
        .unwrap_or_else(lince_controls::screen::next_item);
    let workspace = SHOWN.with(|s| {
        s.borrow()
            .iter()
            .min_by_key(|(o, _)| *o)
            .map_or(0, |(_, ws)| *ws)
    });
    let name: Arc<str> = Arc::from(title);
    let builder: lince_content::world::Builder =
        Rc::new(move |w: &mut World, _item, root: NodeIdx| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .align(Align::Centre, Align::Centre),
            );
            w.set_visual(
                root,
                Visual {
                    fill: look::SCRIM,
                    ..Visual::NONE
                },
            );
            let card = w.node(
                root,
                NodeKind::Box,
                LayoutStyle {
                    max: [DIALOG_WIDTH, f32::INFINITY],
                    ..LayoutStyle::column()
                        .w(Sizing::Fill(0.95))
                        .pad(16.0)
                        .gap(12.0)
                },
                Visual {
                    fill: BACKGROUND,
                    ..Visual::NONE
                },
            );
            w.semantics(
                card,
                Semantics {
                    role: Role::Dialog,
                    name: Some(name.clone()),
                    modal: true,
                    ..Default::default()
                },
            );
            look::block_input(w, card);
            build(w, card);
        });
    w.declare_beside(
        item,
        title,
        builder,
        about,
        lince_content::world::DeclareAt {
            workspace,
            pose: Pose::flat(0.0, 0.0),
            size: [DIALOG_WIDTH, 240.0],
            layer: layer::TUTORIAL,
        },
    );
    w.fill(item, Some(CoverRect::Output));
    w.set_visible(item, Visible::Shown(true));
    w.modal(item, true);
    w.build_item(item);
    Some(item)
}

/// Closes a [`dialog`]: the keyboard goes back to what had it.
pub fn close_dialog(w: &mut World, item: lince_content::vocab::ItemId) {
    w.modal(item, false);
    w.dismiss(item);
    w.remove_item(item);
}

/// The committed text of a field, trimmed.
pub fn field_text(w: &World, f: NodeIdx) -> String {
    w.field_text(f)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Replaces a field's text (clearing it after a send).
pub fn set_field_text(w: &mut World, f: NodeIdx, s: &str) {
    w.set_field_text(f, s);
}

/// Runs `action` when Enter is pressed in field `f` (not while composing, not on key repeat:
/// the field reports Enter only then).
pub fn on_submit(w: &mut World, f: NodeIdx, action: impl Fn(&mut World) + 'static) {
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.on_submit = Some(Action::Fn(Rc::new(move |w: &mut World, _| action(w))));
    }
}

/// The rows of subscription `sub`, as Records, tracked.
pub fn sub_rows(
    w: &mut World,
    sub: lince_content::bus::SubId,
) -> Vec<lince_content::bus::RecordId> {
    let keys = w.sub_keys(sub);
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    keys.into_iter()
        .map(|k| recs.get(&k).copied().unwrap_or(k))
        .collect()
}

/// A signal created outside every item's scope: view state that survives the item being
/// released and rebuilt (PORTING §5).
pub fn kept<T: 'static>(w: &mut World, scope: ScopeId, v: T) -> Signal<T> {
    w.within(scope, |w| w.signal(v))
}

/// Children of `parent` kept in step with a list of keys (a few dozen at most: toasts, open
/// sections). A key that appears gets its rows, built by `build` in a scope of its own; a key
/// that goes has its scope disposed; a key that moves keeps its rows, which are moved, not
/// rebuilt. Unchanged keys cost nothing. Everything belongs to the scope this is called in.
pub fn keyed<K: Copy + Eq + std::hash::Hash + 'static>(
    w: &mut World,
    parent: NodeIdx,
    keys: impl FnMut(&mut World) -> Vec<K> + 'static,
    build: impl Fn(&mut World, NodeIdx, K) -> NodeIdx + 'static,
) {
    keyed_before(w, parent, Rc::new(std::cell::Cell::new(None)), keys, build);
}

/// [`keyed`], the rows kept before `tail` once it is set (the chip flow's input, always last).
pub fn keyed_before<K: Copy + Eq + std::hash::Hash + 'static>(
    w: &mut World,
    parent: NodeIdx,
    tail: Rc<std::cell::Cell<Option<NodeIdx>>>,
    mut keys: impl FnMut(&mut World) -> Vec<K> + 'static,
    build: impl Fn(&mut World, NodeIdx, K) -> NodeIdx + 'static,
) {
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
            let mut actual: Vec<NodeIdx> = kept.iter().map(|e| e.2).collect();
            let mut next: Vec<(K, ScopeId, NodeIdx)> = Vec::with_capacity(want.len());
            for k in &want {
                if next.iter().any(|e| e.0 == *k) {
                    continue;
                }
                match kept.iter().position(|x| x.0 == *k) {
                    Some(j) => next.push(kept.swap_remove(j)),
                    None => {
                        let s = w.new_scope_in(host);
                        let n = w.within(s, |w| build(w, parent, *k));
                        actual.push(n);
                        next.push((*k, s, n));
                    }
                }
            }
            let wanted: Vec<NodeIdx> = next.iter().map(|e| e.2).collect();
            let tail = tail.get().filter(|t| w.rows.is_live(*t));
            let tail_last = tail.is_none_or(|t| w.rows.children(parent).last() == Some(t));
            if actual != wanted || !tail_last {
                reorder(w, parent, wanted.into_iter().chain(tail));
            }
            shown = next;
        });
    });
}

/// Puts the given children of `parent` in this order, after any other children. Owners move
/// without being re-encoded.
fn reorder(w: &mut World, parent: NodeIdx, order: impl Iterator<Item = NodeIdx>) {
    let order: Vec<NodeIdx> = order.filter(|n| w.rows.is_live(*n)).collect();
    for &n in &order {
        w.rows.detach(n);
        w.rows.append(parent, n);
        w.rows.mark(n, dirty::PLACE);
        if w.owners.contains_key(&n) {
            w.moved_owners.insert(n);
        }
    }
    let item = w.rows.item[parent as usize];
    w.rows.mark(parent, dirty::STRUCT | dirty::MEASURE);
    let b = w.rows.content_boundary(parent);
    w.paint_dirty.insert(b);
    w.layout_dirty.insert(item);
    w.hit_dirty.insert(item);
}
