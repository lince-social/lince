use crate::edit::{PanelState, Tab};
use crate::model::{Model, Op};
use lince_content::bus::{RecordId, SubDemand, SubId, Value};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, Visible, command};
use lince_content::world::{BodyHit, Builder, FieldBinding, World};
use lince_controls::look::{self, BODY, INK};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub const FIELD_NAME: &str = "Operation: enter @slug or /command";
pub const CATALOGUE: &str = "catalogue: every Record's slug and head";
pub const FIELD: [f32; 2] = [520.0, 40.0];
pub const FIELD_TEXT: f32 = 22.0;
pub const MAX_RECORDS: usize = 6;
pub const PANEL_MAX_H: f32 = 280.0;
pub const PANEL_PAD: f32 = 8.0;

pub const LOADING: &str = "Loading Records…";
pub const NO_MATCHES: &str = "No matches. Enter an exact @slug or /command.";
pub const EXACT: &str = "Enter an exact @slug or /command. Tab completes a suggestion.";
pub const SETTING: &str = "Setting quantity to zero…";

pub const HELP: &str = "Operation reference\n@slug: set a Record’s quantity to zero.\n/: find commands.\nUp / Down: choose a suggestion.\nTab or click: complete the input.\nEnter: send the operation.\nEscape: leave Operation.\n/help: open keyboard shortcuts and the interaction reference.";

pub const STAGE_COMMANDS: [(&str, &str, &str, u32); 1] = [(
    "/selection/delete",
    "Delete selected Sands or Castles",
    "Delete",
    command::DELETE_SELECTION,
)];

pub const COMMANDS: [(&str, &str, Tab); 4] = [
    (
        "/help",
        "Open keyboard shortcuts and the interaction reference",
        Tab::Shortcuts,
    ),
    ("/store", "Open the Sand store", Tab::Store),
    ("/workspaces", "Open workspaces", Tab::Workspaces),
    ("/park", "Open Park status and controls", Tab::Park),
];

pub const PRACTICE: &str = "/help/practice/";

#[derive(Clone, Debug, PartialEq)]
pub struct CommandRow {
    pub path: Arc<str>,
    pub label: Arc<str>,
    pub binding: Arc<str>,
    pub scope: Arc<str>,
    pub unavailable: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub text: Arc<str>,
    pub row: Arc<str>,
}

pub type Catalogue = Vec<(Arc<str>, Arc<str>, RecordId)>;

pub struct PaletteState {
    pub sub: SubId,
    pub item: Cell<ItemId>,
    field: Cell<NodeIdx>,
    status: Signal<Arc<str>>,
    highlight: Signal<usize>,
}

impl PaletteState {
    pub fn new(w: &mut World, sub: SubId) -> PaletteState {
        PaletteState {
            sub,
            item: Cell::new(0),
            field: Cell::new(lince_content::rows::NIL),
            status: w.signal(Arc::from("")),
            highlight: w.signal(0),
        }
    }

    pub fn field(&self) -> Option<NodeIdx> {
        let f = self.field.get();
        (f != lince_content::rows::NIL).then_some(f)
    }
}

pub fn catalogue(w: &mut World, sub: SubId) -> Catalogue {
    let (Some(slug), head) = (w.schema.id("slug"), w.schema.id("head")) else {
        return Vec::new();
    };
    let keys = w.sub_keys(sub);
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    let mut out: Catalogue = Vec::with_capacity(keys.len());
    for k in keys {
        let r = recs.get(&k).copied().unwrap_or(k);
        let s = match w.cell(r, slug) {
            Value::None => continue,
            v => v.display(),
        };
        let s: Arc<str> = Arc::from(s.strip_prefix('@').unwrap_or(&s));
        if s.is_empty() {
            continue;
        }
        let title = head
            .map(|h| w.cell(r, h))
            .filter(|v| !matches!(v, Value::None))
            .map(|v| v.display())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| s.clone());
        out.push((s, title, r));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.cmp(&b.2)));
    out
}

pub fn suggest(
    text: &str,
    cat: &Catalogue,
    commands: &[CommandRow],
    pages: &[crate::tutorial::LessonPage],
) -> Vec<Suggestion> {
    let t = text.trim();
    if let Some(prefix) = t.strip_prefix('@') {
        let start = cat.partition_point(|e| &*e.0 < prefix);
        return cat[start..]
            .iter()
            .take_while(|e| e.0.starts_with(prefix))
            .take(MAX_RECORDS)
            .map(|(s, title, _)| Suggestion {
                text: format!("@{s}").into(),
                row: format!("@{s} — {title}").into(),
            })
            .collect();
    }
    if t.starts_with('/') {
        let own = COMMANDS
            .iter()
            .filter(|(p, _, _)| p.starts_with(t))
            .map(|(p, d, _)| Suggestion {
                text: Arc::from(*p),
                row: format!("{p} — {d}").into(),
            });
        let stage = STAGE_COMMANDS
            .iter()
            .filter(|(p, ..)| p.starts_with(t))
            .map(|(p, d, b, _)| Suggestion {
                text: Arc::from(*p),
                row: format!("{p} — {d} · {b}").into(),
            });
        let desk = commands
            .iter()
            .filter(|c| {
                c.path.starts_with(t)
                    && !STAGE_COMMANDS.iter().any(|s| *s.0 == *c.path)
                    && (pages.is_empty() || !c.path.starts_with(PRACTICE))
            })
            .map(|c| Suggestion {
                text: c.path.clone(),
                row: format!("{} — {} · {}", c.path, c.label, c.binding).into(),
            });
        let practice = pages
            .iter()
            .map(|p| (format!("{PRACTICE}{}", p.page), p))
            .filter(|(path, _)| path.starts_with(t))
            .map(|(path, p)| Suggestion {
                row: format!("{path} — Practice: {}", p.title).into(),
                text: path.into(),
            });
        return own.chain(stage).chain(desk).chain(practice).collect();
    }
    Vec::new()
}

fn demand(w: &World) -> SubDemand {
    let fields: Vec<_> = ["slug", "head"]
        .iter()
        .filter_map(|f| w.schema.id(f))
        .collect();
    SubDemand {
        live: true,
        window: 0..u32::MAX,
        fields: fields.into(),
        keys_only: false,
    }
}

fn loaded(w: &World, sub: SubId) -> bool {
    w.store.subs.get(&sub).is_some_and(|s| s.rev > 0)
}

pub fn open(w: &mut World, st: &PaletteState) {
    let item = st.item.get();
    w.set_visible(item, Visible::Shown(true));
    w.build_item(item);
    if let Some(f) = st.field() {
        w.set_focus(Some(f));
    }
}

pub fn close(w: &mut World, st: &PaletteState) {
    if let Some(f) = st.field() {
        w.set_field_text(f, "");
    }
    w.set(st.status, Arc::from(""));
    w.set(st.highlight, 0);
    w.dismiss(st.item.get());
}

pub fn palette(model: Rc<Model>, panel: Rc<PanelState>, st: Rc<PaletteState>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        st.item.set(item);
        let sub = st.sub;
        let d = demand(w);
        w.open_query(item, sub, Arc::from(CATALOGUE), d);
        let cat: Memo<Catalogue> = w.memo(move |w| catalogue(w, sub));
        let width = w.items.get(&item).map_or(1280.0, |i| i.size[0]);
        w.set_layout(
            root,
            LayoutStyle {
                padding: [0.0, width * 0.1, 0.0, 0.0],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .align(Align::Centre, Align::Start)
            },
        );
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle {
                max: [FIELD[0], f32::INFINITY],
                ..LayoutStyle::column().w(Sizing::Fill(0.94))
            },
            Visual::NONE,
        );
        look::edit_body(w, col);
        let frow = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .gap(4.0)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        let f = w.field(
            frow,
            LayoutStyle {
                padding: [6.0; 4],
                ..LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(FIELD[1]))
            },
            Visual {
                fill: look::PANEL,
                ..look::field_visual()
            },
            look::text(FIELD_TEXT, INK),
            FieldBinding::Local,
            false,
        );
        w.semantics(
            f,
            Semantics {
                role: Role::TextInput,
                name: Some(FIELD_NAME.into()),
                ..Default::default()
            },
        );
        if let Some(fs) = w.fields.get_mut(&f) {
            fs.field.max_chars = 1024;
        }
        st.field.set(f);
        look::help(w, frow, HELP);
        let text = w.memo(move |w| w.field_value(f).map(|v| v.0).unwrap_or_default());
        let m = model.clone();
        let sugg: Memo<Vec<Suggestion>> = w.memo(move |w| {
            let t = w.read(text);
            let c = w.read(cat);
            let cmds = w.get(m.commands);
            let pages = w.get(m.lesson_pages);
            suggest(&t, &c, &cmds, &pages)
        });
        let s1 = st.clone();
        let mut last_text: Arc<str> = Arc::from("");
        let mut last_pick: Option<Arc<str>> = None;
        w.effect(move |w| {
            let t = w.read(text);
            let v = w.read(sugg);
            w.untrack(|w| {
                if t != last_text {
                    last_text = t.clone();
                    w.set(s1.status, Arc::from(""));
                    w.set(s1.highlight, 0);
                } else if let Some(p) = &last_pick {
                    let at = v.iter().position(|s| &s.text == p).unwrap_or(0);
                    w.set(s1.highlight, at);
                }
                let h = w.peek(s1.highlight).unwrap_or(0);
                last_pick = v.get(h).map(|s| s.text.clone());
            });
        });
        let panel_node = w.node(col, NodeKind::Box, panel_layout(false), Visual::NONE);
        look::block_input(w, panel_node);
        let s2 = st.clone();
        w.effect(move |w| {
            let v = w.read(sugg);
            let t = w.read(text);
            let msg = w.get(s2.status);
            let loading = t.trim().starts_with('@') && !loaded(w, sub);
            let line: Arc<str> = if !msg.is_empty() {
                msg
            } else if loading {
                Arc::from(LOADING)
            } else if t.trim().starts_with('@') && v.iter().any(|s| &*s.text == t.trim()) {
                format!("Enter sets the quantity of {} to zero.", t.trim()).into()
            } else if v.is_empty() && !t.trim().is_empty() {
                Arc::from(NO_MATCHES)
            } else {
                Arc::from("")
            };
            if v.is_empty() && line.is_empty() {
                w.set_visual(panel_node, Visual::NONE);
                w.set_layout(panel_node, panel_layout(false));
                return;
            }
            w.set_visual(panel_node, look::floating_visual());
            w.set_layout(panel_node, panel_layout(true));
            if !v.is_empty() {
                let list = w.node(
                    panel_node,
                    NodeKind::Scroll,
                    LayoutStyle {
                        max: [f32::INFINITY, PANEL_MAX_H - 2.0 * (PANEL_PAD + look::LINE)],
                        ..LayoutStyle::column()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fit)
                            .gap(4.0)
                            .scroll_y()
                    },
                    Visual::NONE,
                );
                w.semantics(
                    list,
                    Semantics {
                        role: Role::List,
                        name: Some("Operation suggestions".into()),
                        ..Default::default()
                    },
                );
                suggestion_rows(w, &s2, list, &v);
            }
            if !line.is_empty() {
                let l = w.label(
                    panel_node,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    look::text(BODY, INK),
                    &line,
                );
                w.semantics(
                    l,
                    Semantics {
                        role: Role::Label,
                        name: Some("Operation status".into()),
                        live: Some(Live::Polite),
                        ..Default::default()
                    },
                );
            }
        });
        let (st4, m4, p4) = (st.clone(), model.clone(), panel.clone());
        look::on_key(w, f, move |w, n, ks, repeat| {
            let composing = w.fields.get(&n).is_some_and(|fs| fs.field.is_composing());
            if composing || repeat {
                return matches!(
                    ks,
                    keysym::RETURN | keysym::TAB | keysym::UP | keysym::DOWN | keysym::ESCAPE
                ) && repeat;
            }
            let v = w.untrack(|w| w.read(sugg));
            let h = w.peek(st4.highlight).unwrap_or(0);
            match ks {
                keysym::DOWN | keysym::UP if !v.is_empty() => {
                    let k = v.len();
                    let next = if ks == keysym::DOWN {
                        (h + 1) % k
                    } else {
                        (h + k - 1) % k
                    };
                    w.set(st4.highlight, next);
                }
                keysym::DOWN | keysym::UP => {}
                keysym::TAB => {
                    if let Some(s) = v.get(h) {
                        let t = s.text.clone();
                        complete(w, &st4, &t);
                    }
                }
                keysym::RETURN => enter(w, &st4, &m4, &p4, cat),
                keysym::ESCAPE => close(w, &st4),
                _ => return false,
            }
            true
        });
        let s5 = st.clone();
        w.on_cleanup(move |_w| s5.field.set(lince_content::rows::NIL));
        w.set_focus(Some(f));
    })
}

fn panel_layout(shown: bool) -> LayoutStyle {
    LayoutStyle {
        max: [f32::INFINITY, PANEL_MAX_H],
        ..LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .gap(4.0)
            .pad(if shown { PANEL_PAD } else { 0.0 })
    }
}

fn suggestion_rows(w: &mut World, st: &Rc<PaletteState>, list: NodeIdx, v: &[Suggestion]) {
    let n = v.len() as u32;
    for (i, s) in v.iter().enumerate() {
        let h = st.highlight;
        let row = w.node(
            list,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .pad(6.0)
                .align(Align::Start, Align::Centre),
            look::button_visual(),
        );
        let caption = s.row.clone();
        w.bound_label(
            row,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(BODY, INK),
            move |w| {
                if w.get(h) == i {
                    format!("› {caption}").into()
                } else {
                    caption.clone()
                }
            },
        );
        w.effect(move |w| {
            let on = w.get(h) == i;
            if let Some(sem) = w.rows.semantics.get_mut(&row) {
                sem.checked = Some(on);
            }
            w.sem_dirty.insert(row);
        });
        let (st3, completion) = (st.clone(), s.text.clone());
        look::make_button(w, row, Some(s.row.clone()), move |w| {
            complete(w, &st3, &completion)
        });
        if let Some(sem) = w.rows.semantics.get_mut(&row) {
            sem.set = Some((i as u32 + 1, n));
        }
    }
}

fn complete(w: &mut World, st: &PaletteState, text: &str) {
    if let Some(f) = st.field() {
        w.set_field_text(f, text);
        w.set_focus(Some(f));
    }
}

fn enter(
    w: &mut World,
    st: &Rc<PaletteState>,
    m: &Model,
    panel: &PanelState,
    cat: Memo<Catalogue>,
) {
    let Some(f) = st.field() else { return };
    let t = look::field_text(w, f);
    if let Some((_, _, tab)) = COMMANDS.iter().find(|(p, _, _)| *p == t) {
        close(w, st);
        w.set(panel.tab, *tab);
        w.set_edit_mode(true);
        return;
    }
    if let Some(&(_, _, _, id)) = STAGE_COMMANDS.iter().find(|(p, ..)| *p == t) {
        close(w, st);
        w.stage_command(id);
        return;
    }
    if let Some(page) = t.strip_prefix(PRACTICE)
        && w.with(m.lesson_pages, |p| p.iter().any(|p| *p.page == *page))
    {
        close(w, st);
        m.push(Op::Tutorial(crate::tutorial::TutorialOp::Start {
            page: page.into(),
            mode: crate::tutorial::Mode::Free,
        }));
        return;
    }
    if t.starts_with('/') {
        let cmds = w.peek(m.commands).unwrap_or_default();
        match cmds.iter().find(|c| *c.path == *t) {
            Some(c) => match &c.unavailable {
                None => {
                    close(w, st);
                    m.push(Op::RunCommand(c.path.clone()));
                }
                Some(reason) => w.set(st.status, reason.clone()),
            },
            None => w.set(st.status, Arc::from(EXACT)),
        }
        return;
    }
    let found = t.strip_prefix('@').and_then(|slug| {
        let c = w.untrack(|w| w.read(cat));
        c.iter().find(|e| &*e.0 == slug).map(|e| (e.0.clone(), e.2))
    });
    let (Some((slug, record)), Some(q), true) = (found, w.schema.id("quantity"), loaded(w, st.sub))
    else {
        return w.set(st.status, Arc::from(EXACT));
    };
    let id = w.mutate(record, q, Value::Int(0));
    w.set(st.status, Arc::from(SETTING));
    let s = st.clone();
    w.on_receipt(id, move |w, r| {
        let msg: Arc<str> = match r {
            Ok(()) => format!("@{slug}: quantity set to zero.").into(),
            Err(e) => format!("Change not confirmed: {e}").into(),
        };
        w.set(s.status, msg);
    });
}
