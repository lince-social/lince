//! The edit panel's Customization page: the theme.
//!
//! - **Appearance:** the colour scheme (Lince Dark, Lince Light, Comfy Pink, Moss), "Reset"
//!   (every value anyone changed goes back to the scheme's), "Export theme…" and "Copy theme".
//! - **Overrides:** whose values the page edits — All Sands, a Sand type, the workspace (its
//!   canvas colours), or one Sand of the workspace or of the selection. A type and a Sand can take
//!   a whole scheme of their own ("Theme for this selection").
//! - **The tokens** of that level, in four sections (Colors, Spacing, Dimensions and shapes, Text
//!   and icons): each with its value, the level it comes from, and Reset. All Sands also has the
//!   canvas pattern.
//! - **The canvas colours** of the workspace: Background and Thin grid, each a swatch with a hex
//!   field, four presets and Reset.
//! - **The tiling window gap** (0–256 px).
//!
//! The theme itself is the World's one value (`lince_controls::theme::Themes`): the page reads it
//! and changes it, what is on screen restyles in place, and the Program saves it. What is the
//! Program's to carry out (a workspace's canvas colours, the tiling gap) leaves as [`Ask`]s
//! ([`Customization::take_asks`]); the Program sets [`Customization::canvas`] and
//! [`Customization::gap`] from what it holds.
//!
//! A value dragged (a colour in the picker, a slider) is applied once it has rested for
//! [`APPLY_AFTER_NS`]: a theme change draws everything again, and every new border colour takes a
//! slot of the Stage's style table for good.

use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual, rgba};
use lince_content::vocab::{FileMode, FileScope, ItemId};
use lince_content::world::{ShellEvent, TimerId, World};
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use lince_controls::theme::{
    self, ColorScheme, ItemStyle, SandStyleKind, TOKENS, ThemeDocument, ThemeSettings, Themes,
    Token, TokenDefinition, TokenOverrides, TokenValue,
};
use lince_controls::{DropdownDef, SliderDef, colour_picker, dropdown, slider};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// How long a dragged value rests before the theme takes it.
pub const APPLY_AFTER_NS: u64 = 200_000_000;
/// The largest tiling window gap, logical px.
pub const MAX_GAP: u16 = 256;
/// The canvas colours' presets.
pub const PRESETS: [(&str, [u8; 3]); 4] = [
    ("Charcoal", [18, 18, 20]),
    ("Slate", [71, 85, 105]),
    ("Paper", [248, 250, 252]),
    ("Indigo", [99, 102, 241]),
];
/// What the canvas colours editor says under its fields.
pub const CANVAS_HINT: &str =
    "Use a color such as #121214 or #ABC. Incomplete colors keep their previous value.";
/// What a tiling gap that does not read is answered with.
pub const GAP_ERROR: &str = "Use a whole gap from 0 to 256 logical pixels.";
/// The sections of the tokens.
pub const SECTIONS: [&str; 4] = [
    "Colors",
    "Spacing",
    "Dimensions and shapes",
    "Text and icons",
];

/// Whose values the page edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// All Sands: the theme's own values.
    All,
    /// A Sand type.
    Kind(SandStyleKind),
    /// The workspace: its canvas colours.
    Workspace,
    /// One Sand.
    Item(ItemId),
}

/// A workspace's own canvas colours (`None`: the theme's).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CanvasColours {
    pub background: Option<[u8; 3]>,
    pub grid: Option<[u8; 3]>,
}

/// What the page asks of the Program.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// Stage workspace `workspace`'s own canvas colours.
    Canvas {
        workspace: u8,
        colours: CanvasColours,
    },
    /// Every workspace's own canvas colours go: the theme's again ("Reset").
    ResetCanvas,
    /// The tiling window gap of every workspace, logical px (at most [`MAX_GAP`]).
    TilingGap(u16),
}

/// What a Stage workspace holds of its own canvas colours, asked of the Program when the editor
/// is built ([`Customization::set_canvas_source`]).
pub type CanvasSource = Rc<dyn Fn(&World, u8) -> CanvasColours>;

struct Pending {
    timer: TimerId,
    scope: Scope,
    token: Token,
    value: TokenValue,
}

/// The page's state, kept apart from its rows (a World extension, [`state`]).
pub struct Customization {
    /// Whose values the page edits.
    pub scope: Signal<Scope>,
    /// What the export controls last said.
    pub status: Signal<Arc<str>>,
    /// Each Stage workspace's own canvas colours. The Program sets it; the page sets it too when
    /// it asks, so the editor shows the choice at once.
    pub canvas: Signal<FxHashMap<u8, CanvasColours>>,
    /// The tiling window gap. The Program sets it.
    pub gap: Signal<u16>,
    /// What the Program answered the last gap with (empty: nothing).
    pub gap_status: Signal<Arc<str>>,
    /// Which sections are open.
    open: Signal<[bool; 4]>,
    asks: RefCell<Vec<Ask>>,
    /// A dragged value on its way to the theme.
    pending: RefCell<Option<Pending>>,
    /// The theme document a file was asked for, and the item that asked.
    exporting: RefCell<Option<(ItemId, String)>>,
    source: RefCell<Option<CanvasSource>>,
}

impl std::fmt::Debug for Customization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Customization")
            .field("asks", &self.asks.borrow().len())
            .finish_non_exhaustive()
    }
}

impl Customization {
    /// What the page asked since the last call, for the Program to carry out.
    pub fn take_asks(&self) -> Vec<Ask> {
        std::mem::take(&mut *self.asks.borrow_mut())
    }

    /// Where the canvas colours editor reads what a workspace holds (the Program's).
    pub fn set_canvas_source(&self, source: CanvasSource) {
        *self.source.borrow_mut() = Some(source);
    }

    fn ask(&self, ask: Ask) {
        self.asks.borrow_mut().push(ask);
    }

    fn waits_for(&self, scope: Scope, token: Token) -> bool {
        self.pending
            .borrow()
            .as_ref()
            .is_some_and(|p| p.scope == scope && p.token == token)
    }
}

/// The page's state; made on first use.
pub fn state(w: &mut World) -> Rc<Customization> {
    if let Some(s) = w.ext::<Customization>() {
        return s;
    }
    let root = w.rt.root();
    let s = w.within(root, |w| {
        Rc::new(Customization {
            scope: w.signal(Scope::All),
            status: w.signal(Arc::from("")),
            canvas: w.signal(FxHashMap::default()),
            gap: w.signal(0),
            gap_status: w.signal(Arc::from("")),
            open: w.signal([true, false, false, false]),
            asks: RefCell::new(Vec::new()),
            pending: RefCell::new(None),
            exporting: RefCell::new(None),
            source: RefCell::new(None),
        })
    });
    w.set_ext(s.clone());
    let st = s.clone();
    #[allow(
        clippy::type_complexity,
        reason = "a listener of the shell's events, shared"
    )]
    let listener: Rc<dyn Fn(&mut World, &ShellEvent)> =
        Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
            ShellEvent::FileGranted { item, grants }
                if st
                    .exporting
                    .borrow()
                    .as_ref()
                    .is_some_and(|(i, _)| i == item) =>
            {
                let Some((_, json)) = st.exporting.borrow_mut().take() else {
                    return;
                };
                let Some(g) = grants.first() else { return };
                let name: Arc<str> = Arc::from(&*g.name);
                let id = w.save_file(&g.source, Arc::from(json.into_bytes()), None);
                w.set(st.status, Arc::from("Saving the theme…"));
                let st = st.clone();
                w.on_saved(id, move |w, outcome| {
                    let said: Arc<str> = match outcome {
                        lince_content::bus::SaveOutcome::Accepted { .. } => {
                            format!("Theme exported to {name}").into()
                        }
                        lince_content::bus::SaveOutcome::Changed(m)
                        | lince_content::bus::SaveOutcome::Refused(m)
                        | lince_content::bus::SaveOutcome::Failed(m) => {
                            format!("Could not export theme: {m}").into()
                        }
                    };
                    w.set(st.status, said);
                });
            }
            ShellEvent::FileRefused { item, reason }
                if st
                    .exporting
                    .borrow()
                    .as_ref()
                    .is_some_and(|(i, _)| i == item) =>
            {
                *st.exporting.borrow_mut() = None;
                let said: Arc<str> = if &**reason == lince_content::files::CANCELLED {
                    Arc::from("Theme export cancelled")
                } else {
                    format!("Could not start theme export: {reason}").into()
                };
                w.set(st.status, said);
            }
            _ => {}
        });
    w.within(root, |w| w.on_shell(listener));
    s
}

/// Token `token` at level `scope`: its value and the level that gives it.
fn resolved(themes: &Themes, scope: Scope, token: Token) -> (TokenValue, &'static str) {
    match scope {
        Scope::All | Scope::Workspace => themes.resolve(None, token),
        Scope::Kind(kind) => {
            themes
                .settings_now()
                .resolve(token, Some(kind), &TokenOverrides::default())
        }
        Scope::Item(item) => themes.resolve(Some(item), token),
    }
}

/// Sets (`Some`) or resets (`None`) token `token` at level `scope`. `false` when the value is
/// outside the token's range or the level holds no tokens.
fn apply(w: &mut World, scope: Scope, token: Token, value: Option<TokenValue>) -> bool {
    let themes = theme::themes(w);
    match scope {
        Scope::All => themes.update(w, |s| match value {
            Some(v) => {
                s.global.set(token, v);
            }
            None => {
                s.global.0.remove(&token);
            }
        }),
        Scope::Kind(kind) => themes.update(w, |s| match value {
            Some(v) => {
                s.kinds.entry(kind).or_default().set(token, v);
            }
            None => {
                if let Some(own) = s.kinds.get_mut(&kind) {
                    own.0.remove(&token);
                    if own.0.is_empty() {
                        s.kinds.remove(&kind);
                    }
                }
            }
        }),
        Scope::Item(item) => {
            let mut style = themes.item(item);
            match value {
                Some(v) => {
                    style.own.set(token, v);
                }
                None => {
                    style.own.0.remove(&token);
                }
            }
            themes.set_item(w, item, style)
        }
        Scope::Workspace => false,
    }
}

/// Applies a value at once: a pending value of the same token is dropped, another's applied first.
fn now(
    w: &mut World,
    st: &Rc<Customization>,
    scope: Scope,
    token: Token,
    value: Option<TokenValue>,
) {
    let due = st.pending.borrow_mut().take();
    if let Some(p) = due {
        w.cancel_timer(p.timer);
        if (p.scope, p.token) != (scope, token) {
            apply(w, p.scope, p.token, Some(p.value));
        }
    }
    apply(w, scope, token, value);
}

fn set_scope(w: &mut World, st: &Customization, scope: Scope) {
    let pending = st.pending.borrow_mut().take();
    if let Some(p) = pending {
        w.cancel_timer(p.timer);
        apply(w, p.scope, p.token, Some(p.value));
    }
    w.set(st.scope, scope);
}

pub(crate) fn select_sand(w: &mut World, item: ItemId) {
    let st = state(w);
    set_scope(w, &st, Scope::Item(item));
    let mut sections = w.peek(st.open).unwrap_or_default();
    sections[0] = true;
    w.set(st.open, sections);
}

/// Applies a dragged value once it has rested ([`APPLY_AFTER_NS`]).
fn later(w: &mut World, st: &Rc<Customization>, scope: Scope, token: Token, value: TokenValue) {
    let due = st.pending.borrow_mut().take();
    if let Some(p) = due {
        w.cancel_timer(p.timer);
        if (p.scope, p.token) != (scope, token) {
            apply(w, p.scope, p.token, Some(p.value));
        }
    }
    let s = st.clone();
    let timer = w.after(APPLY_AFTER_NS, move |w| {
        let due = s.pending.borrow_mut().take();
        if let Some(p) = due {
            apply(w, p.scope, p.token, Some(p.value));
        }
    });
    *st.pending.borrow_mut() = Some(Pending {
        timer,
        scope,
        token,
        value,
    });
}

/// The section a token is shown in ([`SECTIONS`]).
fn section_of(token: Token) -> usize {
    match token {
        Token::Spacing | Token::Padding | Token::ClockLabelGap | Token::GridSpacing => 1,
        Token::FontSize | Token::IconSize | Token::IconPadding => 3,
        _ if token.definition().range.is_none() => 0,
        _ => 2,
    }
}

/// Whether level `scope` shows token `token`.
fn shown(scope: Scope, token: Token) -> bool {
    match scope {
        Scope::All => token != Token::CanvasPattern,
        Scope::Kind(_) | Scope::Item(_) => !token.is_canvas(),
        Scope::Workspace => false,
    }
}

/// The page, under `page` (a column of the edit panel `item`, on Stage workspace `workspace`).
pub fn page(w: &mut World, page: NodeIdx, m: &Rc<Model>, item: ItemId, workspace: u8) {
    let st = state(w);
    let themes = theme::themes(w);
    appearance(w, page, &st, &themes, item);
    overrides(w, page, m, &st, &themes);
    let holder = look::column(w, page, 8.0);
    let (s, t) = (st.clone(), themes.clone());
    w.effect(move |w| {
        let scope = match w.get(s.scope) {
            Scope::Item(i) if !w.items.contains_key(&i) => Scope::All,
            scope => scope,
        };
        w.untrack(|w| level(w, holder, &s, &t, scope, workspace));
    });
}

/// "Appearance": the scheme, Reset, and the export controls.
fn appearance(
    w: &mut World,
    page: NodeIdx,
    st: &Rc<Customization>,
    themes: &Rc<Themes>,
    item: ItemId,
) {
    let head = look::row(w, page, 8.0);
    look::label(w, head, BODY, INK, look::tr(look::Tr::Appearance));
    let (s, t) = (st.clone(), themes.clone());
    look::button(w, head, look::tr(look::Tr::Reset), move |w| {
        let due = s.pending.borrow_mut().take();
        if let Some(p) = due {
            w.cancel_timer(p.timer);
        }
        let scheme = t.settings_now().scheme;
        t.set(
            w,
            ThemeSettings {
                scheme,
                ..Default::default()
            },
        );
        for (i, style) in t.styled() {
            t.set_item(
                w,
                i,
                ItemStyle {
                    kind: style.kind,
                    own: TokenOverrides::default(),
                },
            );
        }
        s.ask(Ask::ResetCanvas);
        w.set(s.canvas, FxHashMap::default());
    });
    look::label(w, page, SMALL, MUTED, "Theme");
    let (t1, t2) = (themes.clone(), themes.clone());
    dropdown(
        w,
        page,
        DropdownDef {
            name: "Theme",
            placeholder: "",
        },
        |_| {
            ColorScheme::ALL
                .iter()
                .map(|s| Arc::from(s.name()))
                .collect()
        },
        move |w| {
            let scheme = t1.settings(w).scheme;
            ColorScheme::ALL.iter().position(|s| *s == scheme)
        },
        move |w, i| {
            if let Some(scheme) = ColorScheme::ALL.get(i).copied() {
                t2.update(w, |s| s.scheme = scheme);
            }
        },
    );
    let row = look::row(w, page, 8.0);
    let (s, t) = (st.clone(), themes.clone());
    look::button(
        w,
        row,
        "Export theme…",
        move |w| match ThemeDocument::export(&t.settings_now()) {
            Ok(json) => {
                *s.exporting.borrow_mut() = Some((item, json));
                w.set(s.status, Arc::from("Choose where to save the theme…"));
                w.pick_file(item, FileMode::Create, FileScope::File, false);
            }
            Err(e) => w.set(s.status, Arc::from(e)),
        },
    );
    let (s, t) = (st.clone(), themes.clone());
    look::button(w, row, "Copy theme", move |w| {
        match ThemeDocument::export(&t.settings_now()) {
            Ok(json) => {
                w.copy_text(&json);
                w.set(s.status, Arc::from("Theme JSON copied"));
            }
            Err(e) => w.set(s.status, Arc::from(e)),
        }
    });
    look::paragraph(
        w,
        page,
        SMALL,
        MUTED,
        "Export colors, sizes, borders and Sand type settings as JSON.",
    );
    look::paragraph(
        w,
        page,
        SMALL,
        MUTED,
        "Individual Sand and workspace overrides stay in the workspace.",
    );
    let status = st.status;
    look::status(w, page, "Theme export status", move |w| w.get(status));
}

/// The Sands the Overrides menu offers: the workspace's, then the selection's others.
fn sands(w: &mut World, m: &Rc<Model>) -> Vec<(ItemId, Arc<str>)> {
    let mut out: Vec<(ItemId, Arc<str>)> = w.with(m.placed, |p| {
        p.iter().map(|p| (p.item, p.name.clone())).collect()
    });
    let selection = w.get(m.selection);
    for item in selection {
        if out.iter().all(|(i, _)| *i != item)
            && let Some(title) = w.items.get(&item).map(|i| i.title.clone())
        {
            out.push((item, title));
        }
    }
    out
}

/// The levels the Overrides menu offers, in its order.
fn levels(w: &mut World, m: &Rc<Model>) -> Vec<(Scope, Arc<str>)> {
    let mut out: Vec<(Scope, Arc<str>)> = vec![(Scope::All, Arc::from("All Sands"))];
    out.extend(
        SandStyleKind::ALL
            .iter()
            .map(|k| (Scope::Kind(*k), Arc::from(k.name()))),
    );
    out.push((Scope::Workspace, Arc::from(look::tr(look::Tr::Workspace))));
    out.extend(
        sands(w, m)
            .into_iter()
            .map(|(i, name)| (Scope::Item(i), name)),
    );
    out
}

/// "Overrides": whose values the page edits, and a whole scheme for a type or a Sand.
fn overrides(
    w: &mut World,
    page: NodeIdx,
    m: &Rc<Model>,
    st: &Rc<Customization>,
    themes: &Rc<Themes>,
) {
    look::label(w, page, SMALL, MUTED, "Overrides");
    let (m1, m2, m3) = (m.clone(), m.clone(), m.clone());
    let (scope, s) = (st.scope, st.clone());
    dropdown(
        w,
        page,
        DropdownDef {
            name: "Overrides",
            placeholder: "All Sands",
        },
        move |w| levels(w, &m1).into_iter().map(|(_, name)| name).collect(),
        move |w| {
            let now = w.get(scope);
            levels(w, &m2).iter().position(|(l, _)| *l == now)
        },
        move |w, i| {
            let chosen = w.untrack(|w| levels(w, &m3).get(i).map(|(l, _)| *l));
            if let Some(l) = chosen {
                set_scope(w, &s, l);
            }
        },
    );
    let holder = look::column(w, page, 4.0);
    let (s, t) = (st.clone(), themes.clone());
    w.effect(move |w| {
        let scope = w.get(s.scope);
        let kind = match scope {
            Scope::Kind(kind) => Some(kind),
            Scope::Item(item) => t.item(item).kind,
            Scope::All | Scope::Workspace => return,
        };
        look::label(w, holder, SMALL, MUTED, "Theme for this selection");
        let (s, t) = (s.clone(), t.clone());
        dropdown(
            w,
            holder,
            DropdownDef {
                name: "Theme for this selection",
                placeholder: "Inherit or apply a preset",
            },
            |_| {
                std::iter::once(Arc::from("Inherit global theme"))
                    .chain(ColorScheme::ALL.iter().map(|s| Arc::from(s.name())))
                    .collect()
            },
            |_| None,
            move |w, i| {
                let preset = i
                    .checked_sub(1)
                    .and_then(|i| ColorScheme::ALL.get(i).copied())
                    .map(|scheme| ThemeSettings {
                        scheme,
                        ..Default::default()
                    });
                let due = s.pending.borrow_mut().take();
                if let Some(p) = due {
                    w.cancel_timer(p.timer);
                }
                let values: Vec<(Token, Option<TokenValue>)> = TOKENS
                    .iter()
                    .map(|d| d.token)
                    .filter(|t| !t.is_canvas() && !matches!(t, Token::Width | Token::Height))
                    .map(|token| {
                        (
                            token,
                            preset
                                .as_ref()
                                .map(|p| p.resolve(token, kind, &TokenOverrides::default()).0),
                        )
                    })
                    .collect();
                match scope {
                    Scope::Kind(kind) => {
                        t.update(w, |s| {
                            for (token, value) in &values {
                                match value {
                                    Some(v) => {
                                        s.kinds.entry(kind).or_default().set(*token, *v);
                                    }
                                    None => {
                                        if let Some(own) = s.kinds.get_mut(&kind) {
                                            own.0.remove(token);
                                        }
                                    }
                                }
                            }
                            if s.kinds.get(&kind).is_some_and(|own| own.0.is_empty()) {
                                s.kinds.remove(&kind);
                            }
                        });
                    }
                    Scope::Item(item) => {
                        let mut style = t.item(item);
                        for (token, value) in &values {
                            match value {
                                Some(v) => {
                                    style.own.set(*token, *v);
                                }
                                None => {
                                    style.own.0.remove(token);
                                }
                            }
                        }
                        t.set_item(w, item, style);
                    }
                    Scope::All | Scope::Workspace => {}
                }
            },
        );
    });
}

/// What level `scope` holds.
fn level(
    w: &mut World,
    holder: NodeIdx,
    st: &Rc<Customization>,
    themes: &Rc<Themes>,
    scope: Scope,
    workspace: u8,
) {
    match scope {
        Scope::Workspace => canvas(w, holder, st, themes, workspace),
        _ => {
            if scope == Scope::All {
                pattern(w, holder, st, themes);
            }
            for (k, title) in SECTIONS.into_iter().enumerate() {
                let open = st.open;
                look::toggle(
                    w,
                    holder,
                    move |w| format!("{} {title}", if w.get(open)[k] { "▾" } else { "▸" }).into(),
                    move |w| {
                        let mut now = w.peek(open).unwrap_or_default();
                        now[k] = !now[k];
                        w.set(open, now);
                    },
                );
                let body = look::column(w, holder, 10.0);
                let (s, t) = (st.clone(), themes.clone());
                w.effect(move |w| {
                    if !w.get(open)[k] {
                        return;
                    }
                    w.untrack(|w| {
                        let definitions = TOKENS
                            .iter()
                            .filter(|d| shown(scope, d.token) && section_of(d.token) == k);
                        let sand_color = |d: &&TokenDefinition| {
                            matches!(scope, Scope::Item(_))
                                && matches!(
                                    d.token,
                                    Token::SandBackground | Token::SandBorder | Token::SandInk
                                )
                        };
                        for d in definitions
                            .clone()
                            .filter(sand_color)
                            .chain(definitions.filter(|d| !sand_color(d)))
                        {
                            token_row(w, body, &s, &t, scope, d);
                        }
                    });
                });
            }
        }
    }
}

/// One token of level `scope`: its name, its value and where it comes from, its control, Reset.
fn token_row(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<Customization>,
    themes: &Rc<Themes>,
    scope: Scope,
    def: &'static TokenDefinition,
) {
    let token = def.token;
    let group = look::column(w, parent, 4.0);
    look::label(w, group, BODY, INK, def.name);
    let note = w.signal(Arc::<str>::from(""));
    let t = themes.clone();
    look::status(w, group, &format!("{} source", def.name), move |w| {
        let said = w.get(note);
        if !said.is_empty() {
            return said;
        }
        t.track(w);
        let (value, from) = resolved(&t, scope, token);
        format!("{} · {from}", value.display()).into()
    });
    let row = look::wrap_row(w, group);
    let mut numeric = None;
    match resolved(themes, scope, token).0 {
        TokenValue::Color(c) => {
            let value = w.signal(c);
            colour_picker(w, row, def.name, value, !token.is_canvas());
            let (s, t) = (st.clone(), themes.clone());
            w.effect(move |w| {
                t.track(w);
                if s.waits_for(scope, token) {
                    return;
                }
                if let TokenValue::Color(c) = resolved(&t, scope, token).0 {
                    w.set(value, c);
                }
            });
            let (s, t) = (st.clone(), themes.clone());
            w.effect(move |w| {
                let v = TokenValue::Color(w.get(value));
                if resolved(&t, scope, token).0 != v && token.accepts(v) {
                    w.untrack(|w| later(w, &s, scope, token, v));
                }
            });
        }
        TokenValue::Number(n) => {
            let field = look::input(
                w,
                row,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .max_w(160.0)
                    .min_w(84.0),
                def.name,
                &TokenValue::Number(n).display(),
                24,
            );
            numeric = Some(field);
            let s = st.clone();
            look::on_submit(w, field, move |w| {
                match token.parse(&look::field_text(w, field)) {
                    Some(v) => {
                        w.set(note, Arc::from(""));
                        now(w, &s, scope, token, Some(v));
                    }
                    None => {
                        let said: Arc<str> = match def.range {
                            Some((min, max)) => format!("{min}–{max}").into(),
                            None => Arc::from("Invalid value"),
                        };
                        w.set(note, said);
                    }
                }
            });
            let dragged = w.signal(f64::from(n));
            let range = def.range.map(|(min, max)| {
                SliderDef::new(
                    f64::from(min),
                    f64::from(max),
                    if token == Token::GridThickness {
                        0.5
                    } else {
                        1.0
                    },
                    1,
                    "",
                )
            });
            let has_slider = match &range {
                Some(r) => slider(
                    w,
                    group,
                    &format!("{} slider", def.name),
                    r.clone(),
                    dragged,
                )
                .is_some(),
                None => false,
            };
            let (s, t) = (st.clone(), themes.clone());
            let mut previous = n;
            w.effect(move |w| {
                t.track(w);
                if s.waits_for(scope, token) {
                    return;
                }
                if let TokenValue::Number(n) = resolved(&t, scope, token).0 {
                    // A change of another token must not replace a partial
                    // number or clear this field's selection.
                    if n == previous {
                        return;
                    }
                    previous = n;
                    look::sync_field(w, field, &TokenValue::Number(n).display());
                    w.set(note, "".into());
                    w.set(dragged, f64::from(n));
                }
            });
            if let (true, Some(range)) = (has_slider, range) {
                let (s, t) = (st.clone(), themes.clone());
                w.effect(move |w| {
                    let v = w.get(dragged);
                    let TokenValue::Number(n) = resolved(&t, scope, token).0 else {
                        return;
                    };
                    if (v - f64::from(n)).abs() < 1e-6 || range.snap(f64::from(n)) == Some(v) {
                        return;
                    }
                    let value = TokenValue::Number(v as f32);
                    if token.accepts(value) {
                        w.untrack(|w| later(w, &s, scope, token, value));
                    }
                });
            }
        }
    }
    let s = st.clone();
    let t = themes.clone();
    look::button(w, row, look::tr(look::Tr::Reset), move |w| {
        w.set(note, Arc::from(""));
        now(w, &s, scope, token, None);
        if let Some(field) = numeric {
            look::sync_field(w, field, &resolved(&t, scope, token).0.display());
        }
    });
}

/// The canvas pattern (All Sands): how much of the grid shows, 0–100 %.
fn pattern(w: &mut World, parent: NodeIdx, st: &Rc<Customization>, themes: &Rc<Themes>) {
    let token = Token::CanvasPattern;
    let head = look::row(w, parent, 8.0);
    look::label(w, head, BODY, INK, "Pattern");
    let s = st.clone();
    look::button(w, head, look::tr(look::Tr::Reset), move |w| {
        now(w, &s, Scope::All, token, None)
    });
    let t = themes.clone();
    look::status(w, parent, "Pattern source", move |w| {
        t.track(w);
        let (value, from) = resolved(&t, Scope::All, token);
        format!("{} % · {from}", value.display()).into()
    });
    let TokenValue::Number(n) = resolved(themes, Scope::All, token).0 else {
        return;
    };
    let dragged = w.signal(f64::from(n));
    let range = SliderDef::new(0.0, 100.0, 5.0, 0, "%");
    if slider(w, parent, "Pattern", range.clone(), dragged).is_none() {
        return;
    }
    let (s, t) = (st.clone(), themes.clone());
    w.effect(move |w| {
        t.track(w);
        if s.waits_for(Scope::All, token) {
            return;
        }
        if let TokenValue::Number(n) = resolved(&t, Scope::All, token).0 {
            w.set(dragged, f64::from(n));
        }
    });
    let (s, t) = (st.clone(), themes.clone());
    w.effect(move |w| {
        let v = w.get(dragged);
        let TokenValue::Number(n) = resolved(&t, Scope::All, token).0 else {
            return;
        };
        if (v - f64::from(n)).abs() < 1e-6 || range.snap(f64::from(n)) == Some(v) {
            return;
        }
        let value = TokenValue::Number(v as f32);
        if token.accepts(value) {
            w.untrack(|w| later(w, &s, Scope::All, token, value));
        }
    });
}

/// The canvas colours of Stage workspace `workspace`: Background and Thin grid, each a swatch
/// with a hex field, the presets and Reset. A colour the workspace has not chosen is the theme's.
fn canvas(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<Customization>,
    themes: &Rc<Themes>,
    workspace: u8,
) {
    let source = st.source.borrow().clone();
    if let Some(source) = source {
        let held = source(w, workspace);
        let mut all = w.peek(st.canvas).unwrap_or_default();
        if all.get(&workspace).copied().unwrap_or_default() != held {
            if held == CanvasColours::default() {
                all.remove(&workspace);
            } else {
                all.insert(workspace, held);
            }
            w.set(st.canvas, all);
        }
    }
    let head = look::row(w, parent, 8.0);
    look::label(w, head, BODY, INK, "Canvas colors");
    let s = st.clone();
    look::button(w, head, look::tr(look::Tr::Reset), move |w| {
        set_canvas(w, &s, workspace, CanvasColours::default())
    });
    for (name, token, grid) in [
        ("Background", Token::CanvasBackground, false),
        ("Thin grid", Token::CanvasGrid, true),
    ] {
        let group = look::column(w, parent, 4.0);
        look::label(w, group, SMALL, MUTED, name);
        let own = move |c: &CanvasColours| if grid { c.grid } else { c.background };
        let colour_now = {
            let (s, t) = (st.clone(), themes.clone());
            move |w: &mut World, tracked: bool| -> [u8; 4] {
                let chosen = if tracked {
                    w.with(s.canvas, |m| m.get(&workspace).and_then(own))
                } else {
                    w.peek(s.canvas)
                        .and_then(|m| m.get(&workspace).and_then(own))
                };
                if tracked {
                    t.track(w);
                }
                match (chosen, t.resolve(None, token).0) {
                    (Some([r, g, b]), _) => [r, g, b, 255],
                    (None, TokenValue::Color([r, g, b, _])) => [r, g, b, 255],
                    (None, TokenValue::Number(_)) => [0, 0, 0, 255],
                }
            }
        };
        let first = colour_now(w, false);
        let value = w.signal(first);
        colour_picker(w, group, name, value, false);
        let tracked_now = colour_now.clone();
        w.effect(move |w| {
            let c = tracked_now(w, true);
            w.set(value, c);
        });
        let s = st.clone();
        w.effect(move |w| {
            let [r, g, b, _] = w.get(value);
            w.untrack(|w| {
                if colour_now(w, false) != [r, g, b, 255] {
                    let mut colours = w
                        .peek(s.canvas)
                        .and_then(|m| m.get(&workspace).copied())
                        .unwrap_or_default();
                    if grid {
                        colours.grid = Some([r, g, b]);
                    } else {
                        colours.background = Some([r, g, b]);
                    }
                    set_canvas(w, &s, workspace, colours);
                }
            });
        });
        let presets = look::row(w, group, 6.0);
        for (preset, rgb) in PRESETS {
            let s = st.clone();
            let b = w.node(
                presets,
                NodeKind::Box,
                LayoutStyle::row()
                    .gap(4.0)
                    .pad(2.0)
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            w.node(
                b,
                NodeKind::Box,
                LayoutStyle::default().fixed(14.0, 14.0),
                Visual {
                    fill: rgba(rgb[0], rgb[1], rgb[2], 255),
                    border: 1.0,
                    border_colour: look::BORDER,
                    ..Visual::NONE
                },
            );
            w.label(
                b,
                LayoutStyle::default(),
                look::text(SMALL, look::ACCENT),
                preset,
            );
            look::make_button(w, b, Some(format!("{name}: {preset}").into()), move |w| {
                let mut colours = w
                    .peek(s.canvas)
                    .and_then(|m| m.get(&workspace).copied())
                    .unwrap_or_default();
                if grid {
                    colours.grid = Some(rgb);
                } else {
                    colours.background = Some(rgb);
                }
                set_canvas(w, &s, workspace, colours);
            });
        }
    }
    look::paragraph(w, parent, SMALL, MUTED, CANVAS_HINT);
}

/// The workspace's own canvas colours: shown at once, and asked of the Program.
fn set_canvas(w: &mut World, st: &Rc<Customization>, workspace: u8, colours: CanvasColours) {
    let mut all = w.peek(st.canvas).unwrap_or_default();
    if all.get(&workspace).copied().unwrap_or_default() == colours {
        return;
    }
    if colours == CanvasColours::default() {
        all.remove(&workspace);
    } else {
        all.insert(workspace, colours);
    }
    w.set(st.canvas, all);
    st.ask(Ask::Canvas { workspace, colours });
}

/// The tiling window gap, first in "Window layout and spacing" (the old
/// `customization::layout::panel`, its parts 6 apart): a field and a slider, saved with its
/// button.
pub fn gap(w: &mut World, parent: NodeIdx) {
    let st = &state(w);
    let page = look::column(w, parent, 6.0);
    let first = w.peek(st.gap).unwrap_or(0);
    let field = look::sized_field(
        w,
        page,
        "Tiling window gap (0–256 logical pixels)",
        &first.to_string(),
        8,
        look::FieldWidth::Columns(8),
    );
    let dragged = w.signal(f64::from(first));
    if slider(
        w,
        page,
        "Tiling window gap",
        SliderDef::new(0.0, f64::from(MAX_GAP), 1.0, 0, " px"),
        dragged,
    )
    .is_some()
    {
        let mut seen = f64::from(first);
        w.effect(move |w| {
            let v = w.get(dragged);
            if v != seen {
                seen = v;
                look::sync_field(w, field, &format!("{v:.0}"));
            }
        });
    }
    let held = st.gap;
    let mut seen = first;
    w.effect(move |w| {
        let g = w.get(held);
        if g != seen {
            seen = g;
            look::sync_field(w, field, &g.to_string());
            w.set(dragged, f64::from(g));
        }
    });
    look::paragraph(
        w,
        page,
        SMALL,
        MUTED,
        "Zero places tiled windows edge to edge. Save applies the gap to every workspace and keeps it after restart.",
    );
    let status = st.gap_status;
    look::status(w, page, "Tiling window gap status", move |w| w.get(status));
    let s = st.clone();
    let save = move |w: &mut World| match look::field_text(w, field)
        .parse::<u16>()
        .ok()
        .filter(|g| *g <= MAX_GAP)
    {
        Some(g) => {
            w.set(s.gap_status, Arc::from(""));
            w.set(s.gap, g);
            s.ask(Ask::TilingGap(g));
        }
        None => w.set(s.gap_status, Arc::from(GAP_ERROR)),
    };
    let on_enter = save.clone();
    look::on_submit(w, field, on_enter);
    look::button(w, page, "Save tiling window gap", save);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_token_has_a_section_and_the_levels_show_their_own() {
        for d in TOKENS {
            assert!(section_of(d.token) < SECTIONS.len());
            assert!(!shown(Scope::Workspace, d.token));
            assert_eq!(
                shown(Scope::Kind(SandStyleKind::Square), d.token),
                !d.token.is_canvas()
            );
        }
        assert!(!shown(Scope::All, Token::CanvasPattern));
        assert!(shown(Scope::All, Token::CanvasBackground));
        assert_eq!(section_of(Token::Accent), 0);
        assert_eq!(section_of(Token::Padding), 1);
        assert_eq!(section_of(Token::Roundness), 2);
        assert_eq!(section_of(Token::FontSize), 3);
    }
}
