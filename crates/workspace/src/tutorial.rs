//! The tutorial's card (`05ac` §8, parity TU): the lesson's card at the top left of the
//! output, above everything except the call UI, and the highlight the Stage draws.
//!
//! Lessons, their steps, progress and the practice workspace are the Program's; the Program sets
//! what the card shows ([`Lesson`]) and takes what the user chose ([`TutorialOp`]). The highlight —
//! a dimmed layer with a cut-out that follows the target item through its placement record — is
//! the Stage's (`World::highlight`, stage DS-41), and so is `Ctrl+Shift+Escape`, caught in
//! the session scope before anything else can take it.

use crate::model::{Model, Op};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Action, Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{BodyHit, Builder, World};
use lince_controls::look::{self, ACCENT, BODY, INK, MUTED, SMALL};
use std::rc::Rc;
use std::sync::Arc;

/// The card's width, or 48 % of the output (TU6).
pub const WIDTH: f32 = 360.0;
/// Its distance from the output's top-left corner.
pub const INSET: f32 = 16.0;

/// What a step points at: the control with this role and accessible name (TU13–TU15). The Program
/// sets it while the step waits for the user; the card finds it and asks for the cut-out.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub role: Role,
    pub name: Arc<str>,
}

/// How a step's target stands: not found, found once (the control), or more than once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    None,
    Once(NodeIdx),
    Many,
}

/// The status line of a ready step whose target is found once, missing, or doubled (TU22–TU24).
pub const FOUND: &str =
    "Try the highlighted action, or use Next to perform it. Skip leaves it unchanged.";
pub const MISSING: &str = "The intended control is unavailable. Interaction is released. Next can prepare the sample again; Skip or Close is always available.";
pub const DOUBLED: &str = "More than one control matches this step. Interaction is released. Choose Free, Skip or Close; guidance will resume when the target is unique.";

/// The controls `t` names on what is shown (Live elements only), stopping at the second (TU15:
/// only a target found exactly once is highlighted). One pass over the rows' semantics.
pub fn find(w: &World, t: &Target) -> Found {
    let mut found = None;
    let shown = look::tr_text(&t.name);
    for (&n, s) in &w.rows.semantics {
        if s.role != t.role
            || !w.rows.is_live(n)
            || !w
                .items
                .get(&w.rows.item[n as usize])
                .is_some_and(|it| it.is_live())
        {
            continue;
        }
        let named = match &s.name {
            Some(name) => **name == *t.name || **name == *shown,
            None => w.text_of(n).is_some_and(|x| *x == *t.name || *x == *shown),
        };
        if named {
            if found.is_some() {
                return Found::Many;
            }
            found = Some(n);
        }
    }
    found.map_or(Found::None, Found::Once)
}

/// The step's target as last found, kept apart from the card's rows.
pub struct TutorialState {
    pub found: Signal<Found>,
    /// The region the cut-out was last asked for (`World::region_of`).
    pub highlighted: std::cell::Cell<Option<(ItemId, u32, [f32; 4])>>,
    /// The control found before it was laid out, looked at again in the next turn.
    pub retried: std::cell::Cell<Option<NodeIdx>>,
    /// The control last brought into view.
    pub scrolled: std::cell::Cell<Option<NodeIdx>>,
}

impl TutorialState {
    pub fn new(w: &mut World) -> TutorialState {
        TutorialState {
            found: w.signal(Found::None),
            highlighted: std::cell::Cell::new(None),
            retried: std::cell::Cell::new(None),
            scrolled: std::cell::Cell::new(None),
        }
    }
}

/// The room kept around a step's target when the panels around it scroll it into view (TU14).
pub const TARGET_MARGIN: f32 = 6.0;

/// How a lesson runs (TU25).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Mode {
    Free,
    Assisted,
}

/// A handbook page a lesson starts from (TU1, TU11), as the Program lists them in the
/// handbook's order: the card's "Start another page" pane and the palette's practice rows.
#[derive(Clone, Debug, PartialEq)]
pub struct LessonPage {
    /// The page's slug: an authored start, a lesson's subject or one of its steps.
    pub page: Arc<str>,
    pub title: Arc<str>,
}

/// The "Start another page" pane's name, and what it says before its pages (TU11).
pub const START_ANOTHER: &str = "Start another page";
pub const START_WARNING: &str = "Starting another page discards this disposable example. To retain it, Close and choose Keep first.";
/// The pane's list holds at most this much of the card's height (TU11), one row of
/// [`PAGE_ROW_H`] per page; only the rows in view exist.
pub const PAGES_MAX_H: f32 = 120.0;
pub const PAGE_ROW_H: f32 = 26.0;

/// What the card shows, set by the Program.
#[derive(Clone, Debug, PartialEq)]
pub struct Lesson {
    pub title: Arc<str>,
    pub mode: Mode,
    /// The subject's introduction, unless the step is the subject itself (TU8).
    pub intro: Option<Arc<str>>,
    /// The step's instructions (TU9).
    pub instructions: Arc<str>,
    /// The status line (TU22–TU24).
    pub status: Arc<str>,
    /// The step names an operation: "Perform this sample action" is offered (TU10).
    pub can_perform: bool,
    /// The page after this one, when the lesson is finished (TU10).
    pub next_page: Option<Arc<str>>,
    /// The last attempt failed: "Retry" is offered.
    pub can_retry: bool,
    /// The lesson was closed: the summary and Keep / Discard (TU30).
    pub closed_summary: Option<Arc<str>>,
    /// What the ready step points at (TU13–TU15): with it, the status line says whether it is
    /// found once, missing or doubled (TU22–TU24), and the cut-out follows it.
    pub target: Option<Target>,
    /// The practice workspace is the one shown: the cut-out (and Assisted's gating) only then
    /// (TU15, TU28).
    pub practice: bool,
    /// The lesson's own sample objects, usable while Assisted gates the rest (TU26).
    pub samples: Vec<ItemId>,
}

/// What the user chose on the card.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum TutorialOp {
    /// Start the lesson at handbook page `page` in `mode` (TU1, TU11: the card's "Start another
    /// page", keeping the running lesson's mode; the palette's practice rows, in Free). A running
    /// lesson is discarded first (TU2); the Program resolves the page.
    Start {
        page: Arc<str>,
        mode: Mode,
    },
    Mode(Mode),
    Close,
    Perform,
    Next,
    Skip,
    Continue,
    Retry,
    Keep,
    Discard,
}

/// The card's builder: nothing while no lesson runs.
pub fn card(model: Rc<Model>, found: Signal<Found>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle {
                padding: [INSET; 4],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
            },
        );
        let holder = w.node(
            root,
            NodeKind::Box,
            LayoutStyle {
                max: [WIDTH, f32::INFINITY],
                ..LayoutStyle::column().w(Sizing::Fill(0.48))
            },
            Visual::NONE,
        );
        let m = model.clone();
        w.effect(move |w| {
            let Some(l) = w.get(m.lesson) else { return };
            let card = w.node(
                holder,
                NodeKind::Scroll,
                LayoutStyle {
                    max: [f32::INFINITY, 720.0],
                    ..LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .pad(12.0)
                        .gap(8.0)
                        .scroll_y()
                },
                look::floating_visual(),
            );
            w.semantics(
                card,
                Semantics {
                    role: Role::Group,
                    name: Some("Tutorial".into()),
                    ..Default::default()
                },
            );
            look::block_input(w, card);
            let op = |m: &Rc<Model>, o: TutorialOp| {
                let m = m.clone();
                move |_w: &mut World| m.push(Op::Tutorial(o.clone()))
            };
            let top = look::row(w, card, 6.0);
            look::button(w, top, "Free", op(&m, TutorialOp::Mode(Mode::Free)));
            look::button(w, top, "Assisted", op(&m, TutorialOp::Mode(Mode::Assisted)));
            look::button(w, top, look::tr(look::Tr::Close), op(&m, TutorialOp::Close));
            look::label(w, card, look::LEAD, INK, &l.title);
            let mode = if l.mode == Mode::Free {
                "Free"
            } else {
                "Assisted"
            };
            look::paragraph(
                w,
                card,
                SMALL,
                MUTED,
                &format!("{mode} · disposable practice. Close offers Keep or Discard."),
            );
            if let Some(intro) = &l.intro {
                look::paragraph(w, card, SMALL, MUTED, intro);
            }
            if let Some(summary) = &l.closed_summary {
                look::paragraph(w, card, BODY, INK, summary);
                let row = look::row(w, card, 6.0);
                look::button(w, row, "Keep practice", op(&m, TutorialOp::Keep));
                look::button(w, row, "Discard practice", op(&m, TutorialOp::Discard));
                return;
            }
            let ins = look::paragraph(w, card, BODY, INK, &l.instructions);
            w.semantics(
                ins,
                Semantics {
                    role: Role::Label,
                    name: Some("Practice instructions".into()),
                    ..Default::default()
                },
            );
            let line: Arc<str> = match (l.target.as_ref().filter(|_| l.practice), w.get(found)) {
                (None, _) => l.status.clone(),
                (Some(_), Found::Once(_)) => Arc::from(FOUND),
                (Some(_), Found::None) => Arc::from(MISSING),
                (Some(_), Found::Many) => Arc::from(DOUBLED),
            };
            let st = w.label(
                card,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(SMALL, MUTED),
                &line,
            );
            w.semantics(
                st,
                Semantics {
                    role: Role::Label,
                    name: Some("Tutorial status".into()),
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
            let row = look::column(w, card, 4.0);
            if l.can_perform {
                look::button(
                    w,
                    row,
                    "Perform this sample action",
                    op(&m, TutorialOp::Perform),
                );
            }
            look::button(w, row, look::tr(look::Tr::Next), op(&m, TutorialOp::Next));
            look::button(w, row, "Skip", op(&m, TutorialOp::Skip));
            if let Some(p) = &l.next_page {
                look::button(
                    w,
                    row,
                    &format!("Continue: {p}"),
                    op(&m, TutorialOp::Continue),
                );
            }
            if l.can_retry {
                look::button(w, row, look::tr(look::Tr::Retry), op(&m, TutorialOp::Retry));
            }
            let pages = w.get(m.lesson_pages);
            if !pages.is_empty() {
                start_another(w, card, &m, Rc::new(pages), l.mode);
            }
        });
    })
}

/// The "Start another page" pane (TU11): its name and warning, then one button per handbook page
/// in a list of at most [`PAGES_MAX_H`] that builds only the rows in view; a page starts in the
/// running lesson's mode (TU11: "Continue and Start another page keep the current mode").
fn start_another(
    w: &mut World,
    card: NodeIdx,
    m: &Rc<Model>,
    pages: Rc<Vec<LessonPage>>,
    mode: Mode,
) {
    let pane = w.node(
        card,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    w.semantics(
        pane,
        Semantics {
            role: Role::Group,
            name: Some(START_ANOTHER.into()),
            ..Default::default()
        },
    );
    look::label(w, pane, SMALL, INK, START_ANOTHER);
    look::paragraph(w, pane, SMALL, MUTED, START_WARNING);
    let (p, m) = (pages.clone(), m.clone());
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
        let row = w.owner_node(
            list,
            NodeKind::Box,
            LayoutStyle {
                padding: [4.0, 0.0, 4.0, 0.0],
                ..LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(PAGE_ROW_H))
                    .align(Align::Start, Align::Centre)
            },
            Visual::NONE,
        );
        let label = w.label(
            row,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(BODY, ACCENT),
            "",
        );
        let p2 = p.clone();
        w.effect(move |w| {
            let i = w.get(index) as usize;
            w.untrack(|w| {
                let title = p2
                    .get(i)
                    .map_or_else(|| Arc::from(""), |pg| pg.title.clone());
                w.set_text(label, title.clone());
                w.semantics(
                    row,
                    Semantics {
                        role: Role::Button,
                        name: Some(title),
                        set: Some((i as u32 + 1, p2.len() as u32)),
                        ..Default::default()
                    },
                );
            });
        });
        let (p3, m2) = (p.clone(), m.clone());
        w.on_click(
            row,
            Action::Fn(Rc::new(move |w: &mut World, _n: NodeIdx| {
                let i = w.peek(index).unwrap_or(0) as usize;
                if let Some(pg) = p3.get(i) {
                    m2.push(Op::Tutorial(TutorialOp::Start {
                        page: pg.page.clone(),
                        mode,
                    }));
                }
            })),
        );
        w.rows.handlers.entry(row).or_default().focusable = true;
        row
    });
    let n = pages.len();
    let h = (n as f32 * PAGE_ROW_H).min(PAGES_MAX_H);
    let list = w.list(
        pane,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(h)),
        Visual::NONE,
        ListDef {
            count: n as u32,
            row_h: PAGE_ROW_H,
            estimate: None,
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Handbook pages".into()),
            ..Default::default()
        },
    );
}
