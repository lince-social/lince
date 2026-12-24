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

pub const WIDTH: f32 = 360.0;
pub const INSET: f32 = 16.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub role: Role,
    pub name: Arc<str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    None,
    Once(NodeIdx),
    Many,
}

pub const FOUND: &str =
    "Try the highlighted action, or use Next to perform it. Skip leaves it unchanged.";
pub const MISSING: &str = "The intended control is unavailable. Interaction is released. Next can prepare the sample again; Skip or Close is always available.";
pub const DOUBLED: &str = "More than one control matches this step. Interaction is released. Choose Free, Skip or Close; guidance will resume when the target is unique.";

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

pub struct TutorialState {
    pub found: Signal<Found>,
    pub highlighted: std::cell::Cell<Option<(ItemId, u32, [f32; 4])>>,
    pub retried: std::cell::Cell<Option<NodeIdx>>,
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

pub const TARGET_MARGIN: f32 = 6.0;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[schemars(description = "How a lesson runs (TU25).")]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Mode {
    Free,
    Assisted,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LessonPage {
    pub page: Arc<str>,
    pub title: Arc<str>,
}

pub const START_ANOTHER: &str = "Start another page";
pub const START_WARNING: &str = "Starting another page discards this disposable example. To retain it, Close and choose Keep first.";
pub const PAGES_MAX_H: f32 = 120.0;
pub const PAGE_ROW_H: f32 = 26.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Lesson {
    pub title: Arc<str>,
    pub mode: Mode,
    pub intro: Option<Arc<str>>,
    pub instructions: Arc<str>,
    pub status: Arc<str>,
    pub can_perform: bool,
    pub next_page: Option<Arc<str>>,
    pub can_retry: bool,
    pub closed_summary: Option<Arc<str>>,
    pub target: Option<Target>,
    pub practice: bool,
    pub samples: Vec<ItemId>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[schemars(description = "What the user chose on the card.")]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum TutorialOp {
    #[schemars(
        description = "Start the lesson at handbook page `page` in `mode` (TU1, TU11: the card's \"Start another\npage\", keeping the running lesson's mode; the palette's practice rows, in Free). A running\nlesson is discarded first (TU2); the Program resolves the page."
    )]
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
