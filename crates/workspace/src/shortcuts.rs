use crate::keys::{self, Bindings, Chord, CommandDef, ModKey, Scope};
use crate::model::{Model, Op};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::rc::Rc;
use std::sync::Arc;

pub mod file;
mod grid;
pub mod layout;
pub mod page;
pub mod pointer;
pub(crate) mod quick;
pub mod reference;
pub mod review;

pub use grid::ROW_H;

pub const MAX_SEARCH: usize = 120;

pub const CAPTURE: &str = "Press the combination. Escape cancels capture.";
pub const REVIEW: &str = "Review the combination, then Validate (Enter) or Cancel (Escape).";
pub const ADDED: &str = "Shortcut added to draft. Save to apply.";
pub const CANCELLED: &str = "Capture cancelled. The draft is unchanged.";
pub const UNBOUND_MSG: &str = "Binding removed in draft.";
pub const DEFAULT_MSG: &str = "Default restored in draft.";
pub const ALL_DEFAULTS: &str =
    "All command defaults restored in draft. Review changes before Save.";
pub const MOD_CHANGED: &str = "Mod changed in draft. Review any overlapping combinations.";
pub const RELOADED: &str = "Active bindings loaded. Unsaved binding changes were discarded.";
pub const FINISH_CAPTURE: &str = "Validate or cancel the captured combination first.";

pub struct EditorState {
    pub draft: Signal<Bindings>,
    pub base: Signal<Bindings>,
    pub capturing: Signal<Option<(Arc<str>, Option<Chord>)>>,
    pub message: Signal<Arc<str>>,
    pub affected_only: Signal<bool>,
    pub affected: Signal<Vec<Arc<str>>>,
    initialized: std::cell::Cell<bool>,
    pub item: std::cell::Cell<ItemId>,
    pub review: Rc<review::ReviewState>,
}

impl EditorState {
    pub fn new(w: &mut World) -> EditorState {
        EditorState {
            draft: w.signal(Bindings::default()),
            base: w.signal(Bindings::default()),
            capturing: w.signal(None),
            message: w.signal(Arc::from("")),
            affected_only: w.signal(false),
            affected: w.signal(Vec::new()),
            initialized: std::cell::Cell::new(false),
            item: std::cell::Cell::new(0),
            review: Rc::new(review::ReviewState::new(w)),
        }
    }

    pub fn begin(&self, w: &mut World, active: Bindings) {
        self.initialized.set(true);
        w.set(self.affected_only, false);
        w.set(self.draft, active.clone());
        w.set(self.base, active);
        w.set(self.affected, Vec::new());
        if w.peek(self.capturing).flatten().is_some() {
            end_capture(w, self);
        }
        self.review.close(w);
    }
}

fn say(w: &mut World, st: &EditorState, msg: &str) {
    w.set(st.message, Arc::from(msg));
}

fn mark_affected(w: &mut World, st: &EditorState, cmds: &[CommandDef]) {
    let d = w.peek(st.draft).unwrap_or_default();
    let base = w.peek(st.base).unwrap_or_default();
    let conflicts = d.conflicts(cmds);
    let affected = cmds
        .iter()
        .filter(|c| d.changed(&base, c) || conflicts.iter().any(|ids| ids.contains(&c.id)))
        .map(|c| c.id.clone())
        .collect();
    w.set(st.affected, affected);
}

fn names(cmds: &[CommandDef], ids: &[Arc<str>]) -> String {
    ids.iter()
        .filter_map(|id| {
            cmds.iter()
                .find(|c| c.id == *id)
                .map(|c| c.name.to_string())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn start_capture(w: &mut World, st: &EditorState, item: ItemId, id: Arc<str>) {
    if st.item.get() != item && w.peek(st.capturing).flatten().is_some() {
        end_capture(w, st);
    }
    st.item.set(item);
    w.set(st.capturing, Some((id, None)));
    say(w, st, CAPTURE);
    w.capture_keys(st.item.get(), true);
}

pub(crate) fn cancel_for(w: &mut World, st: &EditorState, item: ItemId) {
    if st.item.get() == item && w.peek(st.capturing).flatten().is_some() {
        end_capture(w, st);
        say(w, st, CANCELLED);
    }
}

fn end_capture(w: &mut World, st: &EditorState) {
    w.set(st.capturing, None);
    w.capture_keys(st.item.get(), false);
}

pub fn capture_key(
    w: &mut World,
    st: &EditorState,
    m: &Model,
    keysym: u32,
    mods: lince_content::vocab::Mods,
    repeat: bool,
) -> bool {
    if w.peek(st.capturing).flatten().is_none() {
        return false;
    }
    if !repeat {
        let mk = w.peek(st.draft).map(|d| d.mod_key).unwrap_or_default();
        if let Some(chord) = keys::chord_of(keysym, mods.0, mk) {
            capture(w, st, m, chord);
        }
    }
    true
}

pub fn capture(w: &mut World, st: &EditorState, m: &Model, chord: Chord) {
    let Some((id, cand)) = w.peek(st.capturing).flatten() else {
        return;
    };
    if chord.mods == 0 && &*chord.key == "Escape" {
        end_capture(w, st);
        return say(w, st, CANCELLED);
    }
    if chord.mods == 0 && &*chord.key == "Enter" && cand.is_some() {
        return validate(w, st, m);
    }
    let cmds = w.peek(m.command_table).unwrap_or_default();
    let Some(cmd) = cmds.iter().find(|c| c.id == id).cloned() else {
        return;
    };
    let mk = w.peek(st.draft).map(|d| d.mod_key).unwrap_or_default();
    if let Err(e) = keys::check(&chord, cmd.scope, cmd.mouse, mk) {
        w.set(st.capturing, Some((id, None)));
        return say(w, st, e);
    }
    let mut trial = w.peek(st.draft).unwrap_or_default();
    trial.set.insert(id.clone(), Some(chord.clone()));
    let others = trial.others(&cmds, &id);
    w.set(st.capturing, Some((id, Some(chord))));
    if others.is_empty() {
        say(w, st, REVIEW);
    } else {
        say(
            w,
            st,
            &format!(
                "Combination also used by: {}. Validate to resolve these together in the draft.",
                names(&cmds, &others)
            ),
        );
    }
}

pub fn validate(w: &mut World, st: &EditorState, m: &Model) {
    let Some((id, Some(chord))) = w.peek(st.capturing).flatten() else {
        return;
    };
    let mut d = w.peek(st.draft).unwrap_or_default();
    d.set.insert(id, Some(chord));
    w.set(st.draft, d.clone());
    end_capture(w, st);
    let cmds = w.peek(m.command_table).unwrap_or_default();
    mark_affected(w, st, &cmds);
    if !d.conflicts(&cmds).is_empty() {
        w.set(st.affected_only, true);
    }
    say(w, st, ADDED);
}

pub fn problem(d: &Bindings, cmds: &[CommandDef]) -> Option<String> {
    let conflicts = d.conflicts(cmds);
    for c in cmds {
        if let Some(ch) = d.of(c)
            && let Err(e) = keys::check(&ch, c.scope, c.mouse, d.mod_key)
        {
            return Some(format!("{}: {e}", c.name));
        }
        if let Some(group) = conflicts.iter().find(|ids| ids.contains(&c.id)) {
            let others = group
                .iter()
                .filter(|id| **id != c.id)
                .cloned()
                .collect::<Vec<_>>();
            return Some(format!(
                "{} has a conflicting shortcut: {}",
                c.name,
                names(cmds, &others)
            ));
        }
    }
    None
}

fn haystacks(w: &mut World, st: &EditorState, m: &Model) -> Rc<Vec<(CommandDef, String)>> {
    let mut cmds = w.get(m.command_table);
    cmds.sort_by_key(|c| (grid::group(c).0, c.default.is_none()));
    let d = w.get(st.draft);
    Rc::new(
        cmds.into_iter()
            .map(|c| {
                let combo = d.of(&c).map_or_else(|| "Unbound".to_string(), |x| x.text());
                let hay = format!(
                    "{} {} {} {} {} {}",
                    c.name,
                    look::tr_text(&c.name),
                    c.id,
                    c.scope.label(),
                    grid::group(&c).1,
                    combo
                )
                .to_lowercase();
                (c, hay)
            })
            .collect(),
    )
}

fn filtered(
    w: &mut World,
    st: &EditorState,
    scope: Signal<Option<Scope>>,
    query: Memo<String>,
    hays: Memo<Rc<Vec<(CommandDef, String)>>>,
) -> Rc<Vec<CommandDef>> {
    let hays = w.read(hays);
    let q = w.read(query);
    let scope = w.get(scope);
    let only = w.get(st.affected_only);
    let affected = w.get(st.affected);
    Rc::new(
        hays.iter()
            .filter(|(c, hay)| {
                hay.contains(&q)
                    && if only {
                        affected.contains(&c.id)
                    } else {
                        scope.is_none_or(|v| c.scope == v)
                    }
            })
            .map(|(c, _)| c.clone())
            .collect(),
    )
}

fn capture_bar(w: &mut World, page: NodeIdx, m: &Rc<Model>, st: &Rc<EditorState>, item: ItemId) {
    let page = look::column(w, page, 0.);
    let (s, m1) = (st.clone(), m.clone());
    w.effect(move |w| {
        let Some((id, cand)) = w.get(s.capturing) else {
            return;
        };
        if s.item.get() != item {
            return;
        }
        let scroll = w.node(
            page,
            NodeKind::Scroll,
            LayoutStyle {
                max: [f32::INFINITY, 156.],
                ..LayoutStyle::column().w(Sizing::Fill(1.)).scroll_y()
            },
            Visual::NONE,
        );
        w.reveal_after_layout(scroll);
        let cap = look::column(w, scroll, 4.);
        let name = w
            .with(m1.command_table, |v| {
                v.iter().find(|c| c.id == id).map(|c| c.name.clone())
            })
            .unwrap_or_default();
        let mouse = w.with(m1.command_table, |v| {
            v.iter().any(|c| c.id == id && c.mouse)
        });
        let shown = cand
            .as_ref()
            .map_or_else(|| pointer::prompt(mouse).to_string(), Chord::text);
        look::paragraph(w, cap, BODY, INK, &format!("{name}: {shown}"));
        let r = look::row(w, cap, 6.0);
        let (s2, m2) = (s.clone(), m1.clone());
        let v = look::named_button(w, r, "Validate", "Validate combination", move |w| {
            validate(w, &s2, &m2)
        });
        if cand.is_none()
            && let Some(sem) = w.rows.semantics.get_mut(&v)
        {
            sem.disabled = true;
        }
        let s3 = s.clone();
        look::named_button(w, r, "Cancel", "Cancel capture", move |w| {
            end_capture(w, &s3);
            say(w, &s3, CANCELLED);
        });
        if mouse {
            pointer::choices(w, cap, &s, &m1);
        }
    });
}

fn options(w: &mut World, page: NodeIdx, m: &Rc<Model>, st: &Rc<EditorState>) {
    look::paragraph(
        w,
        page,
        SMALL,
        MUTED,
        "Bindings are shared across workspaces. Resolve duplicate combinations before saving. Text editing, Tab and Escape are reserved in native controls.",
    );
    let row = look::wrap_row(w, page);
    let (s, m1) = (st.clone(), m.clone());
    look::button(w, row, "Restore all defaults in draft", move |w| {
        let mut d = w.peek(s.draft).unwrap_or_default();
        d.set.clear();
        w.set(s.draft, d);
        let cmds = w.peek(m1.command_table).unwrap_or_default();
        mark_affected(w, &s, &cmds);
        say(w, &s, ALL_DEFAULTS);
    });
    let (s, m1) = (st.clone(), m.clone());
    look::button(w, row, "Review draft against file", move |w| {
        review::bindings(w, &s, &m1)
    });
    let (s, m1) = (st.clone(), m.clone());
    look::button(w, row, "Cancel draft", move |w| {
        let active = w.peek(m1.bindings).unwrap_or_default();
        s.begin(w, active);
        say(w, &s, "");
    });

    review::section(w, page, &st.review);
    file::section(w, page);
}

fn footer(
    w: &mut World,
    page: NodeIdx,
    m: &Rc<Model>,
    st: &Rc<EditorState>,
    advanced: Signal<bool>,
    wide: bool,
) {
    let (s, m1) = (st.clone(), m.clone());
    look::status(w, page, "Shortcuts status", move |w| {
        let d = w.get(s.draft);
        let cmds = w.get(m1.command_table);
        let msg = w.get(s.message);
        let mut parts: Vec<String> = Vec::new();
        if w.get(m1.bindings) != w.get(s.base) {
            parts.push("Active bindings changed. Reload active bindings or Review the draft against the file.".into());
        } else if let Some(p) = problem(&d, &cmds) {
            parts.push(p);
        }
        if !msg.is_empty() && !parts.iter().any(|p| p == msg.as_ref()) {
            parts.push(msg.to_string());
        }
        if w.get(s.affected_only) {
            parts.push("showing affected commands".into());
        }
        let mut t = parts.join(" · ");
        if t.is_empty() {
            t = "Select a shortcut to change it. Save applies across workspaces.".into();
        }
        t.into()
    });
    let row = if wide {
        look::row(w, page, 8.)
    } else {
        look::wrap_row(w, page)
    };
    let (s1, m1) = (st.clone(), m.clone());
    look::toggle(
        w,
        row,
        move |w| format!("Mod: {}", w.with(s1.draft, |d| d.mod_key.label())).into(),
        {
            let s = st.clone();
            move |w| {
                let mut d = w.peek(s.draft).unwrap_or_default();
                d.mod_key = if d.mod_key == ModKey::Super {
                    ModKey::Alt
                } else {
                    ModKey::Super
                };
                let cmds = w.peek(m1.command_table).unwrap_or_default();
                if let Some(e) = cmds.iter().find_map(|c| {
                    d.of(c)
                        .and_then(|ch| keys::check(&ch, c.scope, c.mouse, d.mod_key).err())
                }) {
                    return say(w, &s, e);
                }
                w.set(s.draft, d);
                mark_affected(w, &s, &cmds);
                say(w, &s, MOD_CHANGED);
            }
        },
    );

    let s = st.clone();
    let more = look::button(w, row, "Options", move |w| {
        if w.peek(s.capturing).flatten().is_some() {
            return say(w, &s, FINISH_CAPTURE);
        }
        w.set(advanced, !w.peek(advanced).unwrap_or_default());
    });
    look::flat_choice(w, more, move |w| w.get(advanced));
    if wide {
        w.node(
            row,
            NodeKind::Box,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            Visual::NONE,
        );
    }
    let (s, m1) = (st.clone(), m.clone());
    look::named_button(w, row, "Reload", "Reload active bindings", move |w| {
        if w.peek(s.capturing).flatten().is_some() {
            return say(
                w,
                &s,
                "Validate or cancel the captured combination before reloading.",
            );
        }
        let active = w.peek(m1.bindings).unwrap_or_default();
        s.begin(w, active);
        say(w, &s, RELOADED);
    });
    let (s, m1) = (st.clone(), m.clone());
    let save = look::named_button(w, row, "Save", "Save all changes", move |w| {
        if w.peek(s.capturing).flatten().is_some() {
            return say(w, &s, FINISH_CAPTURE);
        }
        let d = w.peek(s.draft).unwrap_or_default();
        let cmds = w.peek(m1.command_table).unwrap_or_default();
        if w.peek(m1.bindings) != w.peek(s.base) {
            return say(
                w,
                &s,
                "Active bindings changed. Reload active bindings or Review the draft against the file before saving.",
            );
        }
        if let Some(p) = problem(&d, &cmds) {
            return say(w, &s, &p);
        }
        m1.push(Op::SaveBindings(d));
    });

    look::bind_action_style(w, save, look::ActionStyle::Primary, |_| false);
}

fn filters(
    w: &mut World,
    page: NodeIdx,
    st: &EditorState,
    scope: Signal<Option<Scope>>,
    cols: usize,
) -> (NodeIdx, Memo<String>) {
    let row = look::row(w, page, 6.);
    let scopes = if cols == 1 {
        w.node(
            page,
            NodeKind::Box,
            LayoutStyle::wrap().w(Sizing::Fill(1.)).gap(2.),
            Visual::NONE,
        )
    } else {
        row
    };
    let only = st.affected_only;
    for (caption, value) in [
        ("All", None),
        ("Park", Some(Scope::Park)),
        ("Desktop", Some(Scope::Desktop)),
        ("3D", Some(Scope::Canvas3d)),
        ("Interface", Some(Scope::Interface)),
    ] {
        let button = look::button(w, scopes, caption, move |w| {
            w.set(scope, value);
            w.set(only, false);
        });
        w.set_layout(button, LayoutStyle::default().pad_xy(6., 5.));
        look::flat_choice(w, button, move |w| !w.get(only) && w.get(scope) == value);
    }
    let affected = look::named_button(w, scopes, "Changed", "All / affected commands", move |w| {
        w.set(only, !w.peek(only).unwrap_or_default());
    });
    w.set_layout(affected, LayoutStyle::default().pad_xy(6., 5.));
    look::flat_choice(w, affected, move |w| w.get(only));
    lince_controls::icon::glyph(w, row, lince_controls::icon::Icon::Search, 16., MUTED);
    let search = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fill(1.)).pad(4.),
        "Search command names, scopes or key combinations",
        "",
        MAX_SEARCH,
    );
    w.effect(move |w| {
        if w.get(only) {
            w.set_field_text(search, "");
        }
    });
    (row, look::filter_text(w, search))
}

pub fn editor(
    w: &mut World,
    page: NodeIdx,
    m: &Rc<Model>,
    st: &Rc<EditorState>,
    item: ItemId,
    list_h: Option<f32>,
    initial: Option<Scope>,
) {
    let (s, bindings) = (st.clone(), m.bindings);
    w.effect(move |w| {
        let active = w.get(bindings);
        let base = w.peek(s.base).unwrap_or_default();
        let draft = w.peek(s.draft).unwrap_or_default();
        if !s.initialized.get() || (active != base && (draft == base || draft == active)) {
            let saved = draft != base && draft == active;
            s.begin(w, active);
            say(w, &s, if saved { "Shortcuts saved." } else { "" });
        }
    });
    let s = st.clone();
    w.on_cleanup(move |w| cancel_for(w, &s, item));
    let cols = w.memo(move |w| match w.item_size(item)[0] {
        width if width >= 1000. => 3,
        width if width >= 680. => 2,
        _ => 1,
    });
    let scope = w.signal(initial);
    let advanced = w.signal(false);
    let (s, model) = (st.clone(), m.clone());
    let hays = w.memo(move |w| haystacks(w, &s, &model));
    let (s, model) = (st.clone(), m.clone());
    w.effect(move |w| {
        let cols = w.read(cols);
        let more = w.get(advanced);
        w.untrack(|w| {
            if more {
                let scroll = w.node(
                    page,
                    NodeKind::Scroll,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.))
                        .h(list_h.map_or(Sizing::Fill(1.), Sizing::Fixed))
                        .scroll_y(),
                    Visual::NONE,
                );
                let body = look::column(w, scroll, 8.);
                options(w, body, &model, &s);
            } else {
                let (row, query) = filters(w, page, &s, scope, cols);
                capture_bar(w, page, &model, &s, item);
                let (s, model) = (s.clone(), model.clone());
                let state = s.clone();
                let shown = w.memo(move |w| filtered(w, &state, scope, query, hays));
                w.bound_label(
                    row,
                    LayoutStyle::default(),
                    look::text(SMALL, MUTED),
                    move |w| match w.read(shown).len() {
                        1 => "1 command".into(),
                        n => format!("{n} commands").into(),
                    },
                );
                grid::show(w, page, &model, &s, shown, cols, list_h);
                w.effect(move |w| {
                    if w.read(shown).is_empty() {
                        look::paragraph(w, page, BODY, MUTED, "No matching shortcuts");
                    }
                });
            }
            footer(w, page, &model, &s, advanced, cols > 1);
        });
    });
}
