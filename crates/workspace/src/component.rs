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
pub const NOT_YET: &str = "Editing a native component's parts is not available yet. The parts shown are the ones the element exposes.";
pub const PAGE: usize = 12;
pub const SIZE: [f32; 2] = [360.0, 560.0];
pub const PIN: ScreenPin = ScreenPin {
    anchor: [1.0, 1.0],
    offset: [-16.0, -16.0],
    scale: 1.0,
};
pub const MAX_TEXT: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub node: NodeIdx,
    pub role: Arc<str>,
    pub name: Arc<str>,
    pub text: Option<Arc<str>>,
    pub size: Option<[f32; 2]>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[schemars(description = "A property of a part (\"Part properties\").")]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Property {
    #[schemars(description = "Its children flow in a row (`true`) or a column.")]
    Row(bool),
    BindPaint {
        token: String,
        input: String,
        choices: Vec<String>,
        ttl_ms: u32,
    },
    PausePaint {
        token: String,
        paused: bool,
    },
    UnbindPaint {
        token: String,
    },
    Wrap(bool),
    Show(bool),
    #[schemars(description = "A token's value for this part; `None` inherits it again.")]
    Token {
        token: String,
        value: Option<String>,
    },
    #[schemars(description = "Pixels or \"auto\".")]
    Dimensions {
        width: String,
        height: String,
    },
    #[schemars(description = "\"Add flow group inside this part\".")]
    AddFlowGroup,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[schemars(
    description = "An edit of the inspected element, for the canvas host; a part is named by its name."
)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Command {
    #[schemars(description = "The chosen part's text as edited.")]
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
    #[schemars(description = "Save the element as a library component of this name.")]
    Save {
        name: String,
    },
    Set {
        part: Arc<str>,
        property: Property,
    },
}

#[derive(Debug)]
pub struct PaintInfo(pub fn(&World, ItemId, NodeIdx) -> Option<Vec<String>>);

pub type Run = dyn Fn(&mut World, ItemId, Command) -> Result<Arc<str>, Arc<str>>;

#[derive(Clone)]
pub struct Host {
    pub run: Rc<Run>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("component::Host")
    }
}

#[derive(Debug)]
pub struct State {
    pub item: Cell<Option<ItemId>>,
    workspace: Cell<u8>,
    pub target: Signal<Option<ItemId>>,
    pub rev: Signal<u32>,
    pub selected: Signal<Option<NodeIdx>>,
    pub offset: Signal<usize>,
    pub status: Signal<Arc<str>>,
    editor: Cell<Option<NodeIdx>>,
}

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

pub fn parts(w: &World, item: ItemId) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for (&n, s) in &w.rows.semantics {
        if w.rows.item[n as usize] != item
            || !w.rows.is_live(n)
            || s.secret
            || w.fields.get(&n).is_some_and(|field| field.field.secret)
        {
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

pub fn part_line(p: &Part) -> String {
    format!("{} · {}", p.role, crate::edit::cut(&p.name, 40))
}

pub fn part_details(p: &Part) -> String {
    let size = match p.size {
        Some([w, h]) => format!("{w:.0} × {h:.0} px"),
        None => "not laid out yet".to_string(),
    };
    format!("{}\nName {}\nSize {size}", p.role, p.name)
}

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
    w.set(st.status, said);
}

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
            if let Some(info) = w.ext::<PaintInfo>()
                && let Some(lines) = (info.0)(w, target, p.node)
            {
                paint(w, holder, &st, p.name.clone(), lines);
            }
        });
    });
}

fn paint(w: &mut World, holder: NodeIdx, st: &Rc<State>, part: Arc<str>, lines: Vec<String>) {
    let holder = look::column(w, holder, 4.0);
    w.part_key(holder, "geist-authority");
    look::label(w, holder, BODY, INK, "Live paint");
    for line in lines {
        look::paragraph(w, holder, SMALL, MUTED, &line);
    }
    look::paragraph(
        w,
        holder,
        SMALL,
        MUTED,
        "Choose SandBackground or SandBorder. A local Geist approval lets the named input select one of these colors until timeout. Setting the token pauses the binding.",
    );
    let token = look::field(w, holder, "Paint token", "SandBackground", 32);
    let input = look::field(w, holder, "Input", "overdue", 64);
    let colors = look::field(
        w,
        holder,
        "Allowed colors, separated by commas",
        "#BA372D",
        160,
    );
    let duration = look::field(w, holder, "Duration in milliseconds", "10000", 6);
    let row = look::wrap_row(w, holder);
    for label in ["Bind", "Pause", "Resume", "Unbind"] {
        let (s, part) = (st.clone(), part.clone());
        look::button(w, row, label, move |w| {
            let token = look::field_text(w, token).trim().to_owned();
            let property = match label {
                "Bind" => Property::BindPaint {
                    token,
                    input: look::field_text(w, input).trim().to_owned(),
                    choices: look::field_text(w, colors)
                        .split(',')
                        .map(|s| s.trim().to_owned())
                        .collect(),
                    ttl_ms: look::field_text(w, duration)
                        .trim()
                        .parse()
                        .unwrap_or_default(),
                },
                "Unbind" => Property::UnbindPaint { token },
                _ => Property::PausePaint {
                    token,
                    paused: label == "Pause",
                },
            };
            act(
                w,
                &s,
                Command::Set {
                    part: part.clone(),
                    property,
                },
            );
        });
    }
}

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
    look::label(w, holder, BODY, INK, "Set background to Accent to follow the theme. Inherit clears one property.");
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
