//! The description (DE): a Record's body, written in Markdown, shown and edited inside another
//! component's view (DE1) — the full Record view first (RV32).
//!
//! Three modes in one group, the current one selected (DE5–DE10 changed, X3): "Raw" (the editor),
//! "Pretty" (the rendered body), "Side by side". The editor edits the Record's body through its
//! text session (DE12–DE13: typing shows at once in every view of the Record, other replicas'
//! operations merge in, the draft outlives the view). The rendered body is the body cut into
//! blocks with stable ids (`content::markdown`): a short body as a column of blocks, a long one as
//! a measured virtual list, so only the blocks near the view are laid out (DE20 changed). The body
//! is cut again only while the rendered body shows (DE14) and only around an edit (Content's
//! `markdown::recut`; the first cut of a long body, and a large change, on a worker), and an edit
//! rebuilds only the blocks it changed (DE75–DE77 changed). A task item's box ticks it with one
//! text operation on the body (`05ai` §3; DECISIONS RE-6).
//!
//! What the body holds beyond text — links that open, embedded Records, pictures by their kind
//! of source, diagrams — and the "Transclude…" panel are [`crate::body`]'s, through Content's
//! Markdown hooks. "Draw…" opens the native drawing editor for the current description.

use crate::kit;
use lince_content::bus::{FieldId, RecordId};
use lince_content::markdown::{self, Block, MdLook};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::world::{FieldBinding, World};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The fill of the mode shown: a light accent, as the chosen button of a set is marked elsewhere
/// (the Space Castles' `parts::visual`), a theme reference.
pub const CHOSEN: u32 = lince_controls::look::faded(kit::ACCENT, 72);

/// The longest body the editor holds, in characters (DE12).
pub const BODY_MAX: usize = 65_536;
/// A body of at most this many blocks is rendered as a column in its host; a longer one as a
/// measured virtual list of [`LONG_HEIGHT`].
pub const SHORT_BLOCKS: usize = 64;
/// The rendered height of a long body.
pub const LONG_HEIGHT: f32 = 480.0;

/// A mode button's look: the buttons' frame, filled with [`CHOSEN`] while its mode shows.
pub fn mode_visual(on: bool) -> Visual {
    kit::button_visual(if on { CHOSEN } else { 0 })
}

/// The three modes (DE5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Raw,
    Pretty,
    SideBySide,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Raw, Mode::Pretty, Mode::SideBySide];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Raw => "Raw",
            Mode::Pretty => "Pretty",
            Mode::SideBySide => "Side by side",
        }
    }

    fn shows_editor(self) -> bool {
        self != Mode::Pretty
    }

    fn shows_render(self) -> bool {
        self != Mode::Raw
    }
}

/// How a host shows a description.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DescDef {
    pub record: RecordId,
    /// Whether the body can be edited here (DE2, DE3).
    pub editable: bool,
    /// The editor's height (DE2: 280 in a full view; DE4: 480 in the Shader Castle).
    pub editor_h: f32,
    /// A save-state line above the modes (DE16).
    pub save_state: bool,
}

/// How a body's Markdown looks in a Record view (DE21–DE28).
/// The old description's look (`description/markup.rs`): paragraphs 16 px (headings from it),
/// every run in the card's text colour — bold and italic by face, not by colour —, links in
/// "Accent and focus", inline code on a faint grey, a quote's bar in the accent; code 14 px.
pub fn look(w: &World) -> MdLook {
    MdLook {
        body: kit::text(kit::LEAD, kit::SAND_INK),
        mono: TextStyle {
            face: w.mono_face,
            size: 14.0,
            line_height: 1.35,
            colour: kit::SAND_INK,
        },
        strong: kit::SAND_INK,
        emphasis: kit::SAND_INK,
        link: kit::ACCENT,
        code: kit::SAND_INK,
        muted: kit::MUTED,
        code_fill: lince_controls::look::faded(
            lince_controls::look::mixed(
                lince_controls::theme::Token::Ink,
                lince_controls::theme::Token::Surface,
                8,
            ),
            38,
        ),
        rule: kit::EDGE,
    }
}

/// A change of at most this many bytes is cut again here and now; a larger one on a worker.
const INLINE_CHANGE_BYTES: usize = markdown::INLINE_PARSE_BYTES;

/// How many bytes two texts differ by: what the longer one holds between their common start and
/// their common end (compared 64 bytes at a time, then byte by byte).
fn changed_bytes(a: &str, b: &str) -> usize {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let n = a.len().min(b.len());
    let mut start = 0;
    while start + 64 <= n && a[start..start + 64] == b[start..start + 64] {
        start += 64;
    }
    while start < n && a[start] == b[start] {
        start += 1;
    }
    let (mut end, rest) = (0, n - start);
    while end + 64 <= rest
        && a[a.len() - end - 64..a.len() - end] == b[b.len() - end - 64..b.len() - end]
    {
        end += 64;
    }
    while end < rest && a[a.len() - 1 - end] == b[b.len() - 1 - end] {
        end += 1;
    }
    a.len().max(b.len()) - start - end
}

/// A cut that landed: the text, and its blocks.
type Cut = (Arc<str>, Arc<[Block]>);

/// The blocks of `record`'s body, cut while `wanted` reads true. The first cut is of the whole
/// body: here and now when it is short, on a worker when it is long. After it, an edit is cut
/// again only around its change (`markdown::recut`, Content's C-126: blocks outside the change keep
/// their ids, so only the changed blocks get new rows): here and now when the change is small, on
/// the worker when it is large. One job at a time; the newest text wins.
fn blocks(
    w: &mut World,
    record: RecordId,
    body: FieldId,
    wanted: impl Fn(&mut World) -> bool + 'static,
) -> Signal<Arc<[Block]>> {
    let out: Signal<Arc<[Block]>> = w.signal(Arc::from([]));
    let job: Rc<std::cell::Cell<Option<lince_content::jobs::JobId>>> = Rc::default();
    let last: Rc<RefCell<Option<Cut>>> = Rc::default();
    w.effect(move |w| {
        if !wanted(w) {
            return;
        }
        let t = w.cell(record, body).display();
        if let Some(j) = job.take() {
            w.cancel_job(j);
        }
        let before = last.borrow().clone();
        let inline = match &before {
            Some((src, _)) if **src == *t => return,
            Some((src, _)) => changed_bytes(src, &t) <= INLINE_CHANGE_BYTES,
            None => t.len() <= markdown::INLINE_PARSE_BYTES,
        };
        let cut = move |t: &str| -> Arc<[Block]> {
            match &before {
                Some((src, old)) => Arc::from(markdown::recut(src, old, t)),
                None => Arc::from(markdown::parse(t)),
            }
        };
        if inline {
            let b = cut(&t);
            *last.borrow_mut() = Some((t, b.clone()));
            if w.peek(out).as_deref() != Some(&*b) {
                w.set_always(out, b);
            }
        } else {
            let (j2, l2, t2) = (job.clone(), last.clone(), t.clone());
            let id = w.job(
                move || cut(&t),
                move |w: &mut World, b: Arc<[Block]>| {
                    j2.set(None);
                    *l2.borrow_mut() = Some((t2, b.clone()));
                    w.set_always(out, b);
                },
            );
            job.set(Some(id));
        }
    });
    out
}

/// A description of `def.record` under `parent`, in the mode `mode` holds (view state the host
/// keeps). Returns its column.
pub fn description(w: &mut World, parent: NodeIdx, def: DescDef, mode: Signal<Mode>) -> NodeIdx {
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    w.semantics(
        col,
        Semantics {
            role: Role::Group,
            name: Some("Description".into()),
            ..Default::default()
        },
    );
    let Some(body) = w.schema.id("body") else {
        return col;
    };
    let record = def.record;
    if def.save_state {
        kit::value_label(
            w,
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            12.0,
            kit::MUTED,
            "Description save state",
            move |w| Arc::from(w.save_status_tracked(record, body).label()),
        );
    }
    let tabs = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(6.0, 6.0),
        Visual::NONE,
    );
    w.semantics(
        tabs,
        Semantics {
            role: Role::TabList,
            name: Some("Description mode".into()),
            ..Default::default()
        },
    );
    for m in Mode::ALL {
        let b = w.node(
            tabs,
            NodeKind::Box,
            lince_controls::look::button_size(LayoutStyle::row()).align(
                lince_content::style::Align::Start,
                lince_content::style::Align::Centre,
            ),
            kit::button_visual(0),
        );
        w.label(
            b,
            LayoutStyle::default(),
            kit::text(kit::BODY, kit::SAND_INK),
            m.label(),
        );
        w.on_click(
            b,
            lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| w.set(mode, m))),
        );
        w.rows.handlers.entry(b).or_default().focusable = true;
        kit::tip(w, b, m.label());
        w.effect(move |w| {
            let on = w.get(mode) == m;
            w.set_visual(b, mode_visual(on));
            w.semantics(
                b,
                Semantics {
                    role: Role::Tab,
                    name: Some(m.label().into()),
                    selected: Some(on),
                    ..Default::default()
                },
            );
        });
    }
    let transclude = Rc::new(crate::body::Panels::new(w));
    if def.editable {
        if let Some(draw) = w.ext::<lince_component_hosts::DrawingDescription>() {
            (draw.0)(w, col, tabs, record);
        }
        let t = transclude.clone();
        let b = kit::plain_button(w, tabs, "Transclude…", 14.0, "Transclude…", move |w| {
            t.add(w)
        });
        w.set_layout(b, lince_controls::look::button_layout());
        w.set_visual(b, kit::button_visual(0));
        kit::tip(w, b, "Transclude…");
    }
    if let Some(hooks) = w.ext::<crate::body::Body>() {
        hooks.root(w.rows.item[col as usize], record);
    }
    let look = look(w);
    let blocks = blocks(w, record, body, move |w| w.get(mode).shows_render());
    let on_task: Option<markdown::TaskFn> = def.editable.then(|| {
        Rc::new(move |w: &mut World, b: &Block| {
            let src = w.store.peek(record, body).display();
            if let Some((r, s)) = markdown::toggle_task(&src, b) {
                w.edit_text(record, body, r.start, r.len(), s);
            }
        }) as markdown::TaskFn
    });
    let content = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)).gap(12.0),
        Visual::NONE,
    );
    let long = w.memo(move |w| w.get(blocks).len() > SHORT_BLOCKS);
    w.effect(move |w| {
        let m = w.get(mode);
        let is_long = w.read(long);
        if m.shows_editor() {
            if def.editable {
                let scroll = w.node(
                    content,
                    NodeKind::Scroll,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(def.editor_h))
                        .scroll_y(),
                    kit::editor_visual(),
                );
                let f = w.field(
                    scroll,
                    LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0),
                    Visual::NONE,
                    kit::text(kit::BODY, kit::SAND_INK),
                    FieldBinding::Cell {
                        record,
                        field: body,
                    },
                    true,
                );
                w.semantics(
                    f,
                    Semantics {
                        role: Role::TextInput,
                        name: Some("Description".into()),
                        ..Default::default()
                    },
                );
                if let Some(fs) = w.fields.get_mut(&f) {
                    fs.field.max_chars = BODY_MAX;
                }
            } else {
                let t = w.bound_label(
                    content,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    kit::text(kit::BODY, kit::SAND_INK),
                    move |w| w.cell(record, body).display(),
                );
                lince_controls::look::copyable_output(w, t);
                w.semantics(
                    t,
                    Semantics {
                        role: Role::Label,
                        name: Some("Description source".into()),
                        ..Default::default()
                    },
                );
            }
        }
        if m.shows_render() {
            let holder = w.node(
                content,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            w.semantics(
                holder,
                Semantics {
                    role: Role::Group,
                    name: Some("Rendered description".into()),
                    ..Default::default()
                },
            );
            let copy = move |w: &mut World| {
                let source = w.store.peek(record, body).display();
                w.copy_text(&source);
            };
            if is_long {
                w.markdown_list_with_copy(
                    holder,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(LONG_HEIGHT.max(def.editor_h))),
                    Visual::NONE,
                    blocks,
                    look,
                    on_task.clone(),
                    Some(Rc::new(copy)),
                );
            } else {
                w.copyable_text(holder, copy);
                let column = w.node(
                    holder,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .gap(look.body.size * 0.45),
                    Visual::NONE,
                );
                let on_task = on_task.clone();
                kit::keyed(
                    w,
                    column,
                    move |w| w.get(blocks).iter().map(|b| b.id).collect(),
                    move |w, parent, id| {
                        let shown = w.peek(blocks).unwrap_or_else(|| Arc::from([]));
                        match shown.iter().find(|b| b.id == id) {
                            Some(b) => {
                                let row = w.md_block(parent, b, &look, on_task.clone());
                                w.selectable_block(holder, row);
                                row
                            }
                            None => {
                                w.node(parent, NodeKind::Box, LayoutStyle::default(), Visual::NONE)
                            }
                        }
                    },
                );
            }
        }
    });
    if def.editable {
        crate::body::panels(w, col, record, body, BODY_MAX, &transclude);
    }
    col
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_shown_takes_a_light_accent_fill() {
        assert_eq!(
            mode_visual(true).fill,
            lince_controls::look::faded(lince_controls::look::ACCENT, 72)
        );
        assert_eq!(mode_visual(false).fill, 0);
        assert_eq!(
            Visual {
                fill: 0,
                ..mode_visual(true)
            },
            mode_visual(false)
        );
    }

    #[test]
    fn changed_bytes_is_what_lies_between_the_common_start_and_end() {
        assert_eq!(changed_bytes("", ""), 0);
        assert_eq!(changed_bytes("abc", "abc"), 0);
        assert_eq!(changed_bytes("abc", "abxc"), 1, "a byte typed");
        assert_eq!(changed_bytes("abxc", "abc"), 1, "a byte removed");
        assert_eq!(
            changed_bytes("aaa", "aaaa"),
            1,
            "the common start and end never overlap"
        );
        let long = "x".repeat(1_000);
        let edited = format!("{}yy{}", &long[..500], &long[500..]);
        assert_eq!(
            changed_bytes(&long, &edited),
            2,
            "an edit in the middle of a long text"
        );
        assert_eq!(
            changed_bytes(&long, &"z".repeat(1_000)),
            1_000,
            "everything replaced"
        );
        assert_eq!(changed_bytes("", &long), 1_000);
    }
}
