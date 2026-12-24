//! The "Native component" inspector (the edit panel's "Edit native component"; EL-65): the parts
//! of the selected element, one chosen and looked at, and the edits of an instance — its text,
//! its layout, its tokens, removing, duplicating, undoing, saving it as a library component.
//!
//! **What it is built over.** An element exposes its parts as rows: every row
//! of it with a role and a name is a part ([`parts`]: its role, name, text and laid-out size).
//! The inspector lists them from Content's own rows, a page at a time, and shows the chosen
//! one. That half needs nothing else and is always there.
//!
//! **Canvas authoring.** Changing a part belongs to the canvas host (authored
//! edits with receipts, the component library), which the components reach through [`Host`] (a World
//! extension). Each edit leaves as a [`Command`] and its answer is the status line. The desktop installs the same Canvas
//! submitter for a manual edit and for a reviewed desktop command. A detached inspector
//! still works for reading, and refuses an edit when it has no host.
//!
//! The panel is an ordinary element made when first asked for ([`open`], which the Program
//! calls for `Op::EditComponent`), pinned to the screen; its state is kept apart from its rows.

use crate::item::ItemControls;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Pose, ScreenPin, Visible, layer};
use lince_content::world::{Builder, DeclareAt, World};
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub const TITLE: &str = "Native component";
pub const NAME: &str = "Component name";
pub const DEFAULT_NAME: &str = "My component";
pub const REFRESH: &str = "Refresh";
pub const APPLY: &str = "Apply changes";
pub const RESET: &str = "Reset part";
pub const REMOVE: &str = "Remove part";
pub const DUPLICATE: &str = "Duplicate";
pub const UNDO: &str = "Undo";
pub const SAVE: &str = "Save component";
pub const CLOSE: &str = "Close";
pub const FIRST: &str = "First parts";
pub const NEXT: &str = "Next parts";
pub const PROPERTIES: &str = "Part properties";
pub const PART_TEXT: &str = "Part text";
pub const HINT: &str =
    "Select a part. Edits apply to this instance; saving creates a library component.";
pub const REFRESHED: &str = "Refreshed.";
pub const NO_PARTS: &str =
    "This element shows no parts now. Bring it into view at a readable size, then refresh.";
pub const GONE: &str = "The placement was removed.";
pub const SELECT_PART: &str = "Select a part first.";
/// Said for every edit while no canvas host is installed.
pub const NOT_YET: &str = "Editing a native component's parts is not available yet. The parts shown are the ones the element exposes.";
/// Parts listed at a time.
pub const PAGE: usize = 12;
/// The panel's box and where it is pinned: the bottom-right corner, 16 px in.
pub const SIZE: [f32; 2] = [360.0, 560.0];
pub const PIN: ScreenPin = ScreenPin {
    anchor: [1.0, 1.0],
    offset: [-16.0, -16.0],
    scale: 1.0,
};
/// The longest text a part's editor or a property's field takes.
pub const MAX_TEXT: usize = 4096;

/// A part of an element: one of its rows that has a role and a name.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub node: NodeIdx,
    pub role: Arc<str>,
    pub name: Arc<str>,
    pub text: Option<Arc<str>>,
    /// Its laid-out size in logical px, once it was laid out.
    pub size: Option<[f32; 2]>,
}

/// A property of a part ("Part properties").
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Property {
    /// Its children flow in a row (`true`) or a column.
    Row(bool),
    Wrap(bool),
    Show(bool),
    /// A token's value for this part; `None` inherits it again.
    Token {
        token: String,
        value: Option<String>,
    },
    /// Pixels or "auto".
    Dimensions {
        width: String,
        height: String,
    },
    /// "Add flow group inside this part".
    AddFlowGroup,
}

/// An edit of the inspected element, for the canvas host; a part is named by its name.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Command {
    /// The chosen part's text as edited.
    Apply {
        part: Arc<str>,
        text: String,
    },
    Reset {
        part: Arc<str>,
    },
    Remove {
        part: Arc<str>,
    },
    Duplicate,
    Undo,
    /// Save the element as a library component of this name.
    Save {
        name: String,
    },
    Set {
        part: Arc<str>,
        property: Property,
    },
}

/// Carries an edit of an element out and answers with the status line.
pub type Run = dyn Fn(&mut World, ItemId, Command) -> Result<Arc<str>, Arc<str>>;

/// The canvas host's part. With none installed every edit says it is not available yet.
#[derive(Clone)]
pub struct Host {
    pub run: Rc<Run>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("component::Host")
    }
}

/// What the inspector keeps apart from its rows (a World extension, made at first use).
#[derive(Debug)]
pub struct State {
    /// The panel while it exists, and the Stage workspace it was made in.
    pub item: Cell<Option<ItemId>>,
    workspace: Cell<u8>,
    /// The element inspected.
    pub target: Signal<Option<ItemId>>,
    /// Marked by "Refresh" and after an edit: the parts are read again.
    pub rev: Signal<u32>,
    /// The chosen part and the first part listed.
    pub selected: Signal<Option<NodeIdx>>,
    pub offset: Signal<usize>,
    pub status: Signal<Arc<str>>,
    /// The chosen part's text editor, while it is built.
    editor: Cell<Option<NodeIdx>>,
}

/// The inspector's state, made under the root scope the first time it is asked for.
pub fn state(w: &mut World) -> Rc<State> {
    if let Some(s) = w.ext::<State>() {
        return s;
    }
    let root = w.rt.root();
    let s = w.within(root, |w| {
        Rc::new(State {
            item: Cell::new(None),
            workspace: Cell::new(0),
            target: w.signal(None),
            rev: w.signal(0),
            selected: w.signal(None),
            offset: w.signal(0),
            status: w.signal(Arc::from(HINT)),
            editor: Cell::new(None),
        })
    });
    w.set_ext(s.clone());
    s
}

/// The parts element `item` exposes now: its live rows with a role and a name (or a text), in
/// the order they were made. An element that is not built has none.
pub fn parts(w: &World, item: ItemId) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for (&n, s) in &w.rows.semantics {
        if w.rows.item[n as usize] != item || !w.rows.is_live(n)
            || s.secret || w.fields.get(&n).is_some_and(|field|field.field.secret) {
            continue;
        }
        let text: Option<Arc<str>> = w.text_of(n).map(|t| Arc::from(&*t));
        let Some(name) = s.name.clone().or_else(|| text.clone()) else {
            continue;
        };
        let size = w.region_of(n).map(|r| [r.2[2], r.2[3]]);
        out.push(Part {
            node: n,
            role: format!("{:?}", s.role).into(),
            name,
            text,
            size,
        });
    }
    out.sort_by_key(|p| p.node);
    out
}

/// A part's line in the list: "{role} · {name}".
pub fn part_line(p: &Part) -> String {
    format!("{} · {}", p.role, crate::edit::cut(&p.name, 40))
}

/// A part's details under the list.
pub fn part_details(p: &Part) -> String {
    let size = match p.size {
        Some([w, h]) => format!("{w:.0} × {h:.0} px"),
        None => "not laid out yet".to_string(),
    };
    format!("{}\nName {}\nSize {size}", p.role, p.name)
}

/// Opens the inspector on element `target` (the Program, for `Op::EditComponent`): the panel is
/// made if it is not there, in the workspace the first output shows.
pub fn open(w: &mut World, target: ItemId) {
    let st = state(w);
    if !w.items.contains_key(&target) {
        w.notices.push(Arc::from(GONE));
        return;
    }
    let workspace = w
        .ext::<ItemControls>()
        .map_or(0, |t| t.model.notice_workspace(w));
    if let Some(item) = st.item.get()
        && st.workspace.get() != workspace
    {
        w.dismiss(item);
        w.remove_item(item);
        st.item.set(None);
    }
    w.set(st.target, Some(target));
    w.set(st.selected, None);
    w.set(st.offset, 0);
    w.set(st.status, Arc::from(HINT));
    refresh(w, &st);
    match st.item.get() {
        Some(item) => w.set_visible(item, Visible::Shown(true)),
        None => {
            let item = w
                .alloc_item()
                .unwrap_or_else(lince_controls::screen::next_item);
            st.item.set(Some(item));
            st.workspace.set(workspace);
            w.declare(
                item,
                TITLE,
                builder(st.clone()),
                DeclareAt {
                    workspace,
                    pose: Pose::flat(0.0, 0.0),
                    size: SIZE,
                    layer: layer::PANEL,
                },
            );
            w.pin(item, Some(PIN));
            w.set_visible(item, Visible::Shown(true));
        }
    }
}

/// Hides the inspector; what was typed in it goes with its rows.
pub fn close(w: &mut World) {
    let st = state(w);
    w.set(st.target, None);
    if let Some(item) = st.item.get() {
        w.set_visible(item, Visible::Shown(false));
    }
}

fn refresh(w: &mut World, st: &State) {
    let n = w.peek(st.rev).unwrap_or(0).wrapping_add(1);
    w.set(st.rev, n);
}

/// Sends an edit to the canvas host and says its answer; without a host, that it is not
/// available yet.
fn act(w: &mut World, st: &State, command: Command) {
    let Some(target) = w.peek(st.target).flatten() else {
        return;
    };
    let said: Arc<str> = match w.ext::<Host>() {
        Some(host) => match (host.run)(w, target, command) {
            Ok(said) | Err(said) => said,
        },
        None => Arc::from(NOT_YET),
    };
    // Dispatch is not acceptance. Redrawing here would destroy the draft
    // on either an immediate refusal or an outstanding canvas request.
    w.set(st.status, said);
}

/// The chosen part's name, or the status line says to choose one.
fn chosen(w: &mut World, st: &State) -> Option<Arc<str>> {
    let found = w
        .peek(st.target)
        .flatten()
        .zip(w.peek(st.selected).flatten())
        .and_then(|(target, node)| {
            parts(w, target)
                .into_iter()
                .find(|p| p.node == node)
                .map(|p| p.name)
        });
    if found.is_none() {
        w.set(st.status, Arc::from(SELECT_PART));
    }
    found
}

fn builder(st: Rc<State>) -> Builder {
    Rc::new(move |w: &mut World, _item: ItemId, root: NodeIdx| {
        w.set_layout(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
        );
        let card = w.node(
            root,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(look::PANEL_PAD)
                .gap(look::CASTLE_GAP)
                .scroll_y(),
            look::floating_visual(),
        );
        w.semantics(
            card,
            Semantics {
                role: Role::Group,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        look::block_input(w, card);
        look::heading(w, card, TITLE);
        let name = look::field(w, card, NAME, DEFAULT_NAME, 128);
        let row = look::wrap_row(w, card);
        let s = st.clone();
        look::button(w, row, REFRESH, move |w| {
            refresh(w, &s);
            w.set(s.status, Arc::from(REFRESHED));
        });
        let s = st.clone();
        look::button(w, row, APPLY, move |w| {
            let Some(part) = chosen(w, &s) else { return };
            let text = s
                .editor
                .get()
                .map(|f| look::field_text(w, f))
                .unwrap_or_default();
            act(w, &s, Command::Apply { part, text });
        });
        let s = st.clone();
        look::button(w, row, RESET, move |w| {
            if let Some(part) = chosen(w, &s) {
                act(w, &s, Command::Reset { part });
            }
        });
        let row = look::wrap_row(w, card);
        let s = st.clone();
        look::button(w, row, REMOVE, move |w| {
            if let Some(part) = chosen(w, &s) {
                act(w, &s, Command::Remove { part });
            }
        });
        let s = st.clone();
        look::button(w, row, DUPLICATE, move |w| act(w, &s, Command::Duplicate));
        let s = st.clone();
        look::button(w, row, UNDO, move |w| act(w, &s, Command::Undo));
        let row = look::wrap_row(w, card);
        let s = st.clone();
        look::button(w, row, SAVE, move |w| {
            let name = look::field_text(w, name);
            act(w, &s, Command::Save { name });
        });
        look::button(w, row, CLOSE, close);
        let status = st.status;
        look::report(w, card, "Native component status", move |w| w.get(status));
        let holder = look::column(w, card, 4.0);
        let s = st.clone();
        w.effect(move |w| {
            let Some(target) = w.get(s.target) else {
                return;
            };
            w.with(s.rev, |_| ());
            let offset = w.get(s.offset);
            let s = s.clone();
            w.untrack(|w| draw(w, holder, &s, target, offset));
        });
    })
}

fn draw(w: &mut World, holder: NodeIdx, st: &Rc<State>, target: ItemId, offset: usize) {
    st.editor.set(None);
    let all = parts(w, target);
    if all.is_empty() {
        look::paragraph(w, holder, SMALL, MUTED, NO_PARTS);
        return;
    }
    let offset = offset.min(all.len().saturating_sub(1)) / PAGE * PAGE;
    let list = look::column(w, holder, 2.0);
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Parts".into()),
            ..Default::default()
        },
    );
    look::table_header(w, list, "Part", "Size (px)");
    for p in all.iter().skip(offset).take(PAGE) {
        let (choice, node) = (st.selected, p.node);
        let size: Arc<str> = p.size.map_or_else(
            || "Waiting for layout".into(),
            |[w, h]| format!("{w:.0} × {h:.0}").into(),
        );
        look::data_row(
            w,
            list,
            &part_line(p),
            move |_| size.clone(),
            move |w| w.get(choice) == Some(node),
            move |w| w.set(choice, Some(node)),
        );
    }
    if all.len() > PAGE {
        let pages = look::wrap_row(w, holder);
        let first = st.offset;
        look::button(w, pages, FIRST, move |w| w.set(first, 0));
        if offset + PAGE < all.len() {
            look::button(w, pages, NEXT, move |w| w.set(first, offset + PAGE));
        }
    }
    // Changing the selection must keep the row that owns keyboard focus.
    // Only the editor and details depend on which part is selected.
    let st = st.clone();
    w.effect(move |w| {
        st.editor.set(None);
        let Some(p) = w
            .get(st.selected)
            .and_then(|n| all.iter().find(|p| p.node == n))
        else {
            return;
        };
        w.untrack(|w| {
            let details = look::paragraph(w, holder, SMALL, MUTED, &part_details(p));
            look::copyable_output(w, details);
            let editor = look::field(
                w,
                holder,
                PART_TEXT,
                p.text.as_deref().unwrap_or(""),
                MAX_TEXT,
            );
            st.editor.set(Some(editor));
            properties(w, holder, &st, p.name.clone());
        });
    });
}

/// "Part properties": the layout, a token, the dimensions and a new flow group of the chosen
/// part, each an edit for the canvas host.
fn properties(w: &mut World, holder: NodeIdx, st: &Rc<State>, part: Arc<str>) {
    look::label(w, holder, BODY, INK, PROPERTIES);
    let set = |w: &mut World, parent: NodeIdx, caption: &str, property: Property| {
        let (s, part) = (st.clone(), part.clone());
        look::button(w, parent, caption, move |w| {
            act(
                w,
                &s,
                Command::Set {
                    part: part.clone(),
                    property: property.clone(),
                },
            )
        });
    };
    let row = look::wrap_row(w, holder);
    set(w, row, "Row", Property::Row(true));
    set(w, row, "Column", Property::Row(false));
    set(w, row, "Wrap", Property::Wrap(true));
    set(w, row, "No wrap", Property::Wrap(false));
    set(w, row, "Show", Property::Show(true));
    set(w, row, "Hide", Property::Show(false));
    let row = look::wrap_row(w, holder);
    let token = look::field(w, row, "Token", "FontSize", 64);
    let value = look::field(w, row, "Value", "16", 64);
    let row = look::wrap_row(w, holder);
    let (s, p) = (st.clone(), part.clone());
    look::button(w, row, "Set token", move |w| {
        let (token, value) = (look::field_text(w, token), look::field_text(w, value));
        act(
            w,
            &s,
            Command::Set {
                part: p.clone(),
                property: Property::Token {
                    token,
                    value: Some(value),
                },
            },
        );
    });
    let (s, p) = (st.clone(), part.clone());
    look::button(w, row, "Inherit token", move |w| {
        let token = look::field_text(w, token);
        act(
            w,
            &s,
            Command::Set {
                part: p.clone(),
                property: Property::Token { token, value: None },
            },
        );
    });
    let row = look::wrap_row(w, holder);
    let width = look::sized_field(
        w,
        row,
        "Width (px or auto)",
        "auto",
        16,
        look::FieldWidth::Columns(12),
    );
    let height = look::sized_field(
        w,
        row,
        "Height (px or auto)",
        "auto",
        16,
        look::FieldWidth::Columns(12),
    );
    let (s, p) = (st.clone(), part.clone());
    look::button(w, holder, "Set dimensions", move |w| {
        let (width, height) = (look::field_text(w, width), look::field_text(w, height));
        act(
            w,
            &s,
            Command::Set {
                part: p.clone(),
                property: Property::Dimensions { width, height },
            },
        );
    });
    set(
        w,
        holder,
        "Add flow group inside this part",
        Property::AddFlowGroup,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_and_pending_edits_leave_the_editor_mounted() {
        let (mut content, _block) = lince_content::harness::headless_content(Arc::new(
            lince_content::text::FontDb::default(),
        ))
        .unwrap();
        let w = &mut content.w;
        let st = state(w);
        w.set(st.target, Some(1));
        let apply = Command::Apply {
            part: "Title".into(),
            text: "Relief shift".into(),
        };
        let rev = w.get(st.rev);
        act(w, &st, apply.clone());
        assert_eq!(&*w.get(st.status), NOT_YET);
        assert_eq!(w.get(st.rev), rev);
        for result in [Err(Arc::<str>::from("Refused")), Ok(Arc::from("Pending"))] {
            w.set_ext(Rc::new(Host {
                run: Rc::new(move |_, _, _| result.clone()),
            }));
            act(w, &st, apply.clone());
            assert_eq!(w.get(st.rev), rev);
        }
    }

    #[test]
    fn a_part_reads_its_role_name_and_size() {
        let mut p = Part {
            node: 7,
            role: "Button".into(),
            name: "Add task".into(),
            text: None,
            size: Some([120.4, 32.0]),
        };
        assert_eq!(part_line(&p), "Button · Add task");
        assert_eq!(part_details(&p), "Button\nName Add task\nSize 120 × 32 px");
        p.size = None;
        assert_eq!(
            part_details(&p),
            "Button\nName Add task\nSize not laid out yet"
        );
    }
}
