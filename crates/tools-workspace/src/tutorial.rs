//! The tutorial's card (`05ac` §8, parity TU): the lesson's card at the top left of the
//! output, above everything except the call UI, and the highlight the Stage draws.
//!
//! Lessons, their steps, progress and the practice workspace are the Program's; the Program sets
//! what the card shows ([`Lesson`]) and takes what the user chose ([`TutorialOp`]). The highlight —
//! a dimmed layer with a cut-out that follows the target item through its placement record — is
//! the Stage's ([`lince_controls::screen::Request::Highlight`]), and so is `Ctrl+Shift+Escape`, caught in
//! the session scope before anything else can take it.

use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use crate::model::{Model, Op};
use lince_content::reactive::RtExt;
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{BodyHit, Builder, World};
use std::rc::Rc;
use std::sync::Arc;

/// The card's width, or 48 % of the output (TU6).
pub const WIDTH: f32 = 360.0;
/// Its distance from the output's top-left corner.
pub const INSET: f32 = 16.0;

/// How a lesson runs (TU25).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Free,
    Assisted,
}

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
}

/// What the user chose on the card.
#[derive(Clone, Debug, PartialEq)]
pub enum TutorialOp {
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
pub fn card(model: Rc<Model>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(root, LayoutStyle { padding: [INSET; 4], ..LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)) });
        let holder = w.node(root, NodeKind::Box, LayoutStyle { max: [WIDTH, f32::INFINITY], ..LayoutStyle::column().w(Sizing::Fill(0.48)) }, Visual::NONE);
        let m = model.clone();
        w.effect(move |w| {
            let Some(l) = w.get(m.lesson) else { return };
            let card = w.node(holder, NodeKind::Scroll, LayoutStyle { max: [f32::INFINITY, 720.0], ..LayoutStyle::column().w(Sizing::Fill(1.0)).pad(12.0).gap(8.0).scroll_y() }, look::floating_visual());
            w.semantics(card, Semantics { role: Role::Group, name: Some("Tutorial".into()), ..Default::default() });
            look::block_input(w, card);
            let op = |m: &Rc<Model>, o: TutorialOp| {
                let m = m.clone();
                move |_w: &mut World| m.push(Op::Tutorial(o.clone()))
            };
            let top = look::row(w, card, 6.0);
            look::button(w, top, "Free", op(&m, TutorialOp::Mode(Mode::Free)));
            look::button(w, top, "Assisted", op(&m, TutorialOp::Mode(Mode::Assisted)));
            look::button(w, top, "Close", op(&m, TutorialOp::Close));
            look::label(w, card, 16.0, INK, &l.title);
            let mode = if l.mode == Mode::Free { "Free" } else { "Assisted" };
            look::paragraph(w, card, SMALL, MUTED, &format!("{mode} · disposable practice. Close offers Keep or Discard."));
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
            w.semantics(ins, Semantics { role: Role::Label, name: Some("Practice instructions".into()), ..Default::default() });
            let st = w.label(card, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(SMALL, MUTED), &l.status);
            w.semantics(st, Semantics { role: Role::Label, name: Some("Tutorial status".into()), live: Some(Live::Polite), ..Default::default() });
            // One button per line: the card is narrow (TU6).
            let row = look::column(w, card, 4.0);
            if l.can_perform {
                look::button(w, row, "Perform this sample action", op(&m, TutorialOp::Perform));
            }
            look::button(w, row, "Next", op(&m, TutorialOp::Next));
            look::button(w, row, "Skip", op(&m, TutorialOp::Skip));
            if let Some(p) = &l.next_page {
                look::button(w, row, &format!("Continue: {p}"), op(&m, TutorialOp::Continue));
            }
            if l.can_retry {
                look::button(w, row, "Retry", op(&m, TutorialOp::Retry));
            }
        });
    })
}
