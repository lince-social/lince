//! The window layout (parity SK91–SK100): the width and row-height cycles, the default opening
//! width, the movement and resize steps, the gaps, how new application windows open, and
//! back-and-forth workspace switching. They are fields of `interface.lingua`, beside the
//! bindings; the Program reads them, hands the Stage what it takes and sets
//! [`Interface::layout`](super::file::Interface).
//!
//! [`summary`] says the active values; [`view`] edits them in a draft of its own. A draft is the
//! text of each field, so a half-typed value stays as typed; its first problem shows at once and
//! Save is refused while there is one. Like the bindings' draft it is reviewed against the file
//! when the active values changed under it ([`super::review`]). The draft is view state: it
//! outlives the page's rows ([`LayoutState`], a World extension).

use super::file::Interface;
use super::review::{self, Conflict, ReviewState, Session};
use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, ACCENT, BODY, INK, MUTED, SMALL};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const TITLE: &str = "Window layout";
pub const HELP: &str = "Cycle in this order. Use 50% or 1/2; thirds stay exact as 1/3 and 2/3. Changes apply after Save.";
/// What the Stage takes of the layout today.
pub const APPLIES: &str = "The resize step applies as soon as it is saved. The width and row-height cycles, the default opening width, the movement step, the gaps, the opening state and back-and-forth switching are kept in the file; applying them is not available yet.";
pub const BACK_NOTE: &str = "When enabled, selecting the current numbered workspace returns to the previous workspace selected in this view. Background activation stays unchanged. History is kept for this session only.";
pub const HEIGHT_NOTE: &str = "A row shares its height. Saving this list leaves current windows unchanged; the row-height command applies the next preset.";
pub const RESIZE_NOTE: &str = "Grow/shrink commands resize one width or a tiled row's height. Free and floating items resize around their center; the step is measured at the current view scale.";
pub const OPENING_NOTE: &str = "Zero removes gaps. Opening state applies to new application windows in Park; authored Sands, dialogs and restored placements keep their own state. Maximized windows restore to their normal width.";
pub const SAVE: &str = "Save window layout";
pub const RELOAD: &str = "Reload active layout values";
pub const REVIEW: &str = "Review draft against file";
pub const CANCEL: &str = "Cancel layout draft";
pub const RELOADED: &str = "Active layout values loaded. Unsaved layout changes were discarded.";
pub const REVIEWED: &str = "Review applied to the draft. Save window layout to activate it.";
pub const CHANGED: &str = "Active layout settings changed. Reload active layout values or Review the draft against the file.";
pub const CHANGED_SAVE: &str = "Active layout settings changed. Reload active layout values or Review the draft against the file before saving.";
pub const UNCHANGED: &str = "The draft is the active layout; there is nothing to save.";
pub const NO_FILE: &str = "The configuration directory is unavailable.";
pub const SAVING: &str = "Saving the window layout…";
pub const SAVED: &str = "Window layout saved.";
pub const BAD_DRAFT: &str =
    "A layout value does not read. Correct it before updating the comparison.";
pub const REVIEW_NAME: &str = "Review window layout";
pub const BAD_RATIO: &str =
    "Use a positive fraction such as 1/3 or a percentage such as 50%, no greater than 100%.";
pub const TOO_PRECISE: &str = "This percentage is too precise; use a fraction such as 1/3.";
pub const BAD_MOVE: &str = "Use a whole movement step from 1 to 10000 canvas units.";
pub const BAD_RESIZE: &str = "Use a whole resize step from 1 to 10000 logical pixels.";
pub const BAD_GAP: &str = "Use a whole gap from 0 to 256.";
pub const BAD_DEFAULT: &str = "Choose a positive default width fraction no greater than one.";
/// The most presets a cycle holds (SK96).
pub const MAX_PRESETS: usize = 32;
/// The most characters a field holds (SK96); the gaps field holds 3.
pub const FIELD_CHARS: usize = 24;

/// A fraction of the work width or height, reduced: numerator over denominator.
pub type Ratio = [u16; 2];

/// The window layout as the file holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Values {
    pub width_presets: Vec<Ratio>,
    pub height_presets: Vec<Ratio>,
    pub default_width: Ratio,
    /// Canvas units, 1 to 10,000.
    pub move_step: u32,
    /// Logical px, 1 to 10,000.
    pub resize_step: u32,
    /// 0 to 256.
    pub gaps: u16,
    /// New application windows open maximized.
    pub maximized: bool,
    pub back_and_forth: bool,
}

impl Default for Values {
    fn default() -> Values {
        let cycle = vec![[1, 1], [1, 2], [1, 3], [2, 3]];
        Values {
            width_presets: cycle.clone(),
            height_presets: cycle,
            default_width: [1, 2],
            move_step: 64,
            resize_step: 64,
            gaps: 0,
            maximized: false,
            back_and_forth: false,
        }
    }
}

fn in_range(r: Ratio) -> bool {
    r[0] > 0 && r[0] <= r[1]
}

fn same(a: Ratio, b: Ratio) -> bool {
    u32::from(a[0]) * u32::from(b[1]) == u32::from(b[0]) * u32::from(a[1])
}

fn cycle(presets: &[Ratio]) -> String {
    presets
        .iter()
        .map(|r| ratio_text(*r))
        .collect::<Vec<_>>()
        .join(" → ")
}

impl Values {
    /// The rules of SK96: the refusal of the first one broken.
    pub fn validate(&self) -> Result<(), String> {
        if self.gaps > 256 {
            return Err(BAD_GAP.into());
        }
        if !in_range(self.default_width) {
            return Err(BAD_DEFAULT.into());
        }
        if !(1..=10_000).contains(&self.resize_step) {
            return Err(BAD_RESIZE.into());
        }
        if !(1..=10_000).contains(&self.move_step) {
            return Err(BAD_MOVE.into());
        }
        for (name, presets) in [
            ("Width", &self.width_presets),
            ("Row height", &self.height_presets),
        ] {
            if presets.is_empty()
                || presets.len() > MAX_PRESETS
                || presets.iter().any(|r| !in_range(*r))
            {
                return Err(format!(
                    "Choose 1–32 positive {} fractions no greater than one.",
                    name.to_lowercase()
                ));
            }
            if presets
                .iter()
                .enumerate()
                .any(|(i, a)| presets[i + 1..].iter().any(|b| same(*a, *b)))
            {
                return Err(format!("{name} presets must not repeat the same fraction."));
            }
        }
        Ok(())
    }

    /// The summary line (SK91).
    pub fn summary(&self) -> String {
        format!(
            "Width cycle: {} · Row height cycle: {} · Resize step: {} px · Default width: {} · Gaps: {} · New applications: {} · Back-and-forth: {}",
            cycle(&self.width_presets),
            cycle(&self.height_presets),
            self.resize_step,
            ratio_text(self.default_width),
            self.gaps,
            opening_text(self.maximized),
            on_off(self.back_and_forth),
        )
    }
}

fn opening_text(maximized: bool) -> &'static str {
    if maximized { "Maximized" } else { "Normal" }
}

fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

/// Reads a fraction (SK95): "1/3", "2 / 6", "50%", "12,5%", "0.5", ".25"; reduced; above 0 and
/// at most 100 %; at most 6 decimals and 8 digits in each part.
pub fn ratio(text: &str) -> Result<Ratio, String> {
    fn integer(text: &str) -> Option<u64> {
        if text.is_empty() || text.len() > 8 || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok()
    }
    let bad = || BAD_RATIO.to_string();
    let text = text.trim();
    if text.len() > 32 {
        return Err(bad());
    }
    let percent = text.ends_with('%');
    let text = text
        .strip_suffix('%')
        .unwrap_or(text)
        .trim()
        .replace(',', ".");
    let (mut numerator, mut denominator) = if let Some((n, d)) = text.split_once('/') {
        (
            integer(n.trim()).ok_or_else(bad)?,
            integer(d.trim()).ok_or_else(bad)?,
        )
    } else if let Some((whole, fraction)) = text.split_once('.') {
        if fraction.is_empty() || fraction.len() > 6 {
            return Err(bad());
        }
        let denominator = 10u64.pow(fraction.len() as u32);
        let whole = if whole.is_empty() {
            0
        } else {
            integer(whole).ok_or_else(bad)?
        };
        (
            whole * denominator + integer(fraction).ok_or_else(bad)?,
            denominator,
        )
    } else {
        (integer(&text).ok_or_else(bad)?, 1)
    };
    if percent {
        denominator *= 100;
    }
    if numerator == 0 || denominator == 0 || numerator > denominator {
        return Err(bad());
    }
    let (mut a, mut b) = (numerator, denominator);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    numerator /= a;
    denominator /= a;
    Ok([
        u16::try_from(numerator).map_err(|_| bad())?,
        u16::try_from(denominator).map_err(|_| TOO_PRECISE.to_string())?,
    ])
}

/// A fraction as shown (SK95): a whole percentage when that is exact, else the fraction.
pub fn ratio_text(r: Ratio) -> String {
    let (n, d) = (u32::from(r[0]) * 100, u32::from(r[1]));
    if d != 0 && n % d == 0 {
        format!("{}%", n / d)
    } else {
        format!("{}/{}", r[0], r[1])
    }
}

/// The draft: each field's text as typed, and the two toggles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub widths: Vec<String>,
    pub heights: Vec<String>,
    pub default_width: String,
    pub move_step: String,
    pub resize_step: String,
    pub gaps: String,
    pub maximized: bool,
    pub back_and_forth: bool,
}

impl Draft {
    pub fn of(v: &Values) -> Draft {
        Draft {
            widths: v.width_presets.iter().map(|r| ratio_text(*r)).collect(),
            heights: v.height_presets.iter().map(|r| ratio_text(*r)).collect(),
            default_width: ratio_text(v.default_width),
            move_step: v.move_step.to_string(),
            resize_step: v.resize_step.to_string(),
            gaps: v.gaps.to_string(),
            maximized: v.maximized,
            back_and_forth: v.back_and_forth,
        }
    }

    /// The values the draft says, or its first problem (SK95, SK96, SK99).
    pub fn candidate(&self) -> Result<Values, String> {
        let presets = |texts: &[String], prefix: &str| {
            texts
                .iter()
                .enumerate()
                .map(|(i, t)| ratio(t).map_err(|e| format!("{prefix} {}: {e}", i + 1)))
                .collect::<Result<Vec<Ratio>, String>>()
        };
        let v = Values {
            width_presets: presets(&self.widths, "Preset")?,
            height_presets: presets(&self.heights, "Row height preset")?,
            default_width: ratio(&self.default_width).map_err(|e| format!("Default width: {e}"))?,
            move_step: self
                .move_step
                .trim()
                .parse()
                .map_err(|_| BAD_MOVE.to_string())?,
            resize_step: self
                .resize_step
                .trim()
                .parse()
                .map_err(|_| BAD_RESIZE.to_string())?,
            gaps: self.gaps.trim().parse().map_err(|_| BAD_GAP.to_string())?,
            maximized: self.maximized,
            back_and_forth: self.back_and_forth,
        };
        v.validate()?;
        Ok(v)
    }

    fn text_mut(&mut self, slot: Slot) -> Option<&mut String> {
        match slot {
            Slot::Preset(Kind::Width, i) => self.widths.get_mut(i),
            Slot::Preset(Kind::Height, i) => self.heights.get_mut(i),
            Slot::DefaultWidth => Some(&mut self.default_width),
            Slot::MoveStep => Some(&mut self.move_step),
            Slot::ResizeStep => Some(&mut self.resize_step),
            Slot::Gaps => Some(&mut self.gaps),
        }
    }
}

/// The two cycles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Width,
    Height,
}

impl Kind {
    fn heading(self) -> &'static str {
        match self {
            Kind::Width => "Horizontal width presets",
            Kind::Height => "Tiled row height presets",
        }
    }

    /// As the accessible names say it (SK97).
    fn noun(self) -> &'static str {
        match self {
            Kind::Width => "width preset",
            Kind::Height => "row height preset",
        }
    }

    fn label(self, n: usize) -> String {
        match self {
            Kind::Width => format!("Width preset {n}"),
            Kind::Height => format!("Row height preset {n}"),
        }
    }

    fn add(self) -> &'static str {
        match self {
            Kind::Width => "Add preset",
            Kind::Height => "Add row height preset",
        }
    }

    fn reset(self) -> &'static str {
        match self {
            Kind::Width => "Reset widths",
            Kind::Height => "Reset row heights",
        }
    }

    fn list(self, d: &mut Draft) -> &mut Vec<String> {
        match self {
            Kind::Width => &mut d.widths,
            Kind::Height => &mut d.heights,
        }
    }
}

/// A text field of the draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Preset(Kind, usize),
    DefaultWidth,
    MoveStep,
    ResizeStep,
    Gaps,
}

fn back_and_forth(d: &mut Draft) -> &mut bool {
    &mut d.back_and_forth
}

fn maximized(d: &mut Draft) -> &mut bool {
    &mut d.maximized
}

/// The layout editor's state, kept apart from its rows (a World extension, [`LayoutState::of`]).
pub struct LayoutState {
    draft: RefCell<Draft>,
    /// The values the draft began from (a change underneath is shown, SK99).
    pub base: Signal<Values>,
    /// Changed when the rows must be built again from the draft: a row added, removed or moved,
    /// a reload, a review applied.
    generation: Signal<u32>,
    /// Changed at every edit: the status and the toggles' captions follow.
    edits: Signal<u32>,
    pub message: Signal<Arc<str>>,
    /// The field that takes the keyboard when the rows are built next (SK97).
    focus: Cell<Option<Slot>>,
    pub review: Rc<ReviewState>,
    started: Cell<bool>,
}

impl std::fmt::Debug for LayoutState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayoutState")
            .field("draft", &self.draft.borrow())
            .finish_non_exhaustive()
    }
}

fn bump(w: &mut World, s: Signal<u32>) {
    let v = w.peek(s).unwrap_or(0);
    w.set(s, v.wrapping_add(1));
}

impl LayoutState {
    /// The program's one; made at the first call, in a scope of its own under the root.
    pub fn of(w: &mut World) -> Rc<LayoutState> {
        if let Some(s) = w.ext::<LayoutState>() {
            return s;
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let s = w.within(scope, |w| {
            Rc::new(LayoutState {
                draft: RefCell::new(Draft::of(&Values::default())),
                base: w.signal(Values::default()),
                generation: w.signal(0),
                edits: w.signal(0),
                message: w.signal(Arc::from("")),
                focus: Cell::new(None),
                review: Rc::new(ReviewState::new(w)),
                started: Cell::new(false),
            })
        });
        w.set_ext(s.clone());
        s
    }

    /// The draft as it stands.
    pub fn draft(&self) -> Draft {
        self.draft.borrow().clone()
    }

    /// Starts the draft again from `active`.
    fn load(&self, w: &mut World, active: Values, message: &str) {
        *self.draft.borrow_mut() = Draft::of(&active);
        w.set(self.base, active);
        self.rebuilt(w, None);
        w.set(self.message, Arc::from(message));
    }

    /// An edit: the status follows, and the last message goes (SK99).
    fn edited(&self, w: &mut World) {
        bump(w, self.edits);
        w.set(self.message, Arc::from(""));
    }

    /// The rows are built again, the keyboard going to `focus`.
    fn rebuilt(&self, w: &mut World, focus: Option<Slot>) {
        self.focus.set(focus);
        bump(w, self.generation);
        self.edited(w);
    }
}

/// The summary (SK91): the heading, the active values, and the width of the selected item while
/// one is selected.
pub fn summary(w: &mut World, parent: NodeIdx, m: &Rc<Model>) {
    let file = Interface::of(w);
    look::label(w, parent, BODY, INK, TITLE);
    let layout = file.layout;
    look::value_label(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        MUTED,
        "Window layout summary",
        move |w| w.with(layout, |v| v.summary()).into(),
    );
    let selection = m.selection;
    look::value_label(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        MUTED,
        "Focused width",
        move |w| match w.with(selection, |s| s.first().copied()) {
            Some(item) => {
                format!("Focused width: {} logical px", w.item_size(item)[0].round()).into()
            }
            None => Arc::from(""),
        },
    );
}

/// The editor under `page`: the summary, the draft's fields, its status, the review while one is
/// open, and Save, Reload, Review, Cancel (SK92–SK94).
pub fn view(w: &mut World, page: NodeIdx, m: &Rc<Model>) {
    let file = Interface::of(w);
    let st = LayoutState::of(w);
    let layout = file.layout;
    if !st.started.replace(true) {
        let active = w.peek(layout).unwrap_or_default();
        st.load(w, active, "");
    }
    summary(w, page, m);
    look::paragraph(w, page, SMALL, MUTED, HELP);
    look::paragraph(w, page, SMALL, MUTED, APPLIES);
    let body = look::column(w, page, 6.0);
    let s = st.clone();
    w.effect(move |w| {
        w.with(s.generation, |_| ());
        w.untrack(|w| rows(w, body, &s));
    });
    let s = st.clone();
    w.effect(move |w| {
        let active = w.get(layout);
        w.untrack(|w| {
            if s.draft.borrow().candidate().ok().as_ref() == Some(&active) {
                w.set(s.base, active);
                if w.peek(s.message).is_some_and(|m| &*m == SAVING) {
                    w.set(s.message, Arc::from(SAVED));
                }
            }
        });
    });
    let s = st.clone();
    look::status(w, page, "Window layout status", move |w| {
        w.with(s.edits, |_| ());
        let (active, base, message) = (w.get(layout), w.get(s.base), w.get(s.message));
        let problem = match s.draft.borrow().candidate() {
            Err(e) => Some(e),
            Ok(c) if active != base && c != active => Some(CHANGED.to_string()),
            Ok(_) => None,
        };
        let mut parts: Vec<String> = problem.into_iter().collect();
        if !message.is_empty() {
            parts.push(message.to_string());
        }
        parts.join(" ").into()
    });
    review::section(w, page, &st.review);
    let row = look::row(w, page, 6.0);
    let (s, f) = (st.clone(), file.clone());
    look::button(w, row, SAVE, move |w| {
        let candidate = s.draft.borrow().candidate();
        let c = match candidate {
            Ok(c) => c,
            Err(e) => return w.set(s.message, Arc::from(e)),
        };
        let active = w.peek(layout).unwrap_or_default();
        if c == active {
            return w.set(s.message, Arc::from(UNCHANGED));
        }
        if w.peek(s.base).as_ref() != Some(&active) {
            return w.set(s.message, Arc::from(CHANGED_SAVE));
        }
        let said = if f.save_layout(w, c) { SAVING } else { NO_FILE };
        w.set(s.message, Arc::from(said));
    });
    let s = st.clone();
    look::button(w, row, RELOAD, move |w| {
        s.review.close(w);
        let active = w.peek(layout).unwrap_or_default();
        s.load(w, active, RELOADED);
    });
    let s = st.clone();
    look::button(w, row, REVIEW, move |w| match session(w, &s, layout) {
        Ok(found) => s.review.show(w, found, ""),
        Err(why) => w.set(s.message, Arc::from(why)),
    });
    let s = st.clone();
    look::button(w, row, CANCEL, move |w| {
        s.review.close(w);
        let active = w.peek(layout).unwrap_or_default();
        s.load(w, active, "");
    });
}

/// The draft's fields, built from the draft as it stands.
fn rows(w: &mut World, body: NodeIdx, st: &Rc<LayoutState>) {
    let draft = st.draft();
    let focus = st.focus.take();
    look::label(w, body, BODY, INK, "Workspace navigation");
    flag(
        w,
        body,
        st,
        "Back-and-forth workspace switching",
        ["Off", "On"],
        back_and_forth,
    );
    look::paragraph(w, body, SMALL, MUTED, BACK_NOTE);
    presets(w, body, st, &draft.widths, focus, Kind::Width);
    presets(w, body, st, &draft.heights, focus, Kind::Height);
    single(
        w,
        body,
        st,
        "Default opening width",
        Slot::DefaultWidth,
        &draft.default_width,
        focus,
    );
    single(
        w,
        body,
        st,
        "Free / floating movement step",
        Slot::MoveStep,
        &draft.move_step,
        focus,
    );
    single(
        w,
        body,
        st,
        "Resize step",
        Slot::ResizeStep,
        &draft.resize_step,
        focus,
    );
    look::paragraph(w, body, SMALL, MUTED, RESIZE_NOTE);
    single(w, body, st, "Window gaps", Slot::Gaps, &draft.gaps, focus);
    flag(
        w,
        body,
        st,
        "New application windows",
        ["Normal", "Maximized"],
        maximized,
    );
    look::paragraph(w, body, SMALL, MUTED, OPENING_NOTE);
}

/// A toggle of the draft: "{caption}: {state}".
fn flag(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<LayoutState>,
    caption: &'static str,
    states: [&'static str; 2],
    of: fn(&mut Draft) -> &mut bool,
) {
    let (shown, edits, flipped) = (st.clone(), st.edits, st.clone());
    look::toggle(
        w,
        parent,
        move |w| -> Arc<str> {
            w.with(edits, |_| ());
            let on = *of(&mut shown.draft.borrow_mut());
            format!("{caption}: {}", states[usize::from(on)]).into()
        },
        move |w| {
            {
                let mut d = flipped.draft.borrow_mut();
                let on = of(&mut d);
                *on = !*on;
            }
            flipped.edited(w);
        },
    );
}

/// The draft follows what is typed in `field`.
fn follow(w: &mut World, st: &Rc<LayoutState>, field: NodeIdx, slot: Slot) {
    let s = st.clone();
    w.effect(move |w| {
        let Some((text, _)) = w.field_value(field) else {
            return;
        };
        let changed = {
            let mut d = s.draft.borrow_mut();
            match d.text_mut(slot) {
                Some(t) if **t == *text => false,
                Some(t) => {
                    *t = text.to_string();
                    true
                }
                None => false,
            }
        };
        if changed {
            w.untrack(|w| s.edited(w));
        }
    });
}

/// A field of its own under its caption; the gaps field holds 3 characters (SK96).
fn single(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<LayoutState>,
    caption: &str,
    slot: Slot,
    value: &str,
    focus: Option<Slot>,
) {
    look::label(w, parent, BODY, INK, caption);
    let max = if slot == Slot::Gaps { 3 } else { FIELD_CHARS };
    let f = look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fixed(160.0)).pad(4.0),
        caption,
        value,
        max,
    );
    follow(w, st, f, slot);
    if focus == Some(slot) {
        w.set_focus(Some(f));
    }
}

/// A button of the draft's rows that changes the draft and has the rows built again, the
/// keyboard going where `act` says; shown and announced as disabled when it cannot act (SK97).
fn action(
    w: &mut World,
    row: NodeIdx,
    st: &Rc<LayoutState>,
    caption: &str,
    name: String,
    enabled: bool,
    act: impl Fn(&mut Draft) -> Option<Slot> + 'static,
) {
    let b = w.label(
        row,
        LayoutStyle::default().pad(4.0),
        look::text(BODY, if enabled { ACCENT } else { MUTED }),
        caption,
    );
    let s = st.clone();
    look::make_button(w, b, Some(name.into()), move |w| {
        if !enabled {
            return;
        }
        let focus = act(&mut s.draft.borrow_mut());
        s.rebuilt(w, focus);
    });
    if !enabled && let Some(sem) = w.rows.semantics.get_mut(&b) {
        sem.disabled = true;
    }
}

/// One cycle (SK93, SK97): a row per preset with Up, Down and Remove, then Add and Reset.
fn presets(
    w: &mut World,
    body: NodeIdx,
    st: &Rc<LayoutState>,
    texts: &[String],
    focus: Option<Slot>,
    kind: Kind,
) {
    look::label(w, body, BODY, INK, kind.heading());
    if kind == Kind::Height {
        look::paragraph(w, body, SMALL, MUTED, HEIGHT_NOTE);
    }
    let n = texts.len();
    for (i, text) in texts.iter().enumerate() {
        let row = look::row(w, body, 6.0);
        let f = look::input(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fixed(120.0)).pad(4.0),
            &kind.label(i + 1),
            text,
            FIELD_CHARS,
        );
        follow(w, st, f, Slot::Preset(kind, i));
        if focus == Some(Slot::Preset(kind, i)) {
            w.set_focus(Some(f));
        }
        action(
            w,
            row,
            st,
            look::tr(look::Tr::Up),
            format!("Move up {} {}", kind.noun(), i + 1),
            i > 0,
            move |d| {
                kind.list(d).swap(i, i - 1);
                Some(Slot::Preset(kind, i - 1))
            },
        );
        action(
            w,
            row,
            st,
            "Down",
            format!("Move down {} {}", kind.noun(), i + 1),
            i + 1 < n,
            move |d| {
                kind.list(d).swap(i, i + 1);
                Some(Slot::Preset(kind, i + 1))
            },
        );
        action(
            w,
            row,
            st,
            look::tr(look::Tr::Remove),
            format!("Remove {} {}", kind.noun(), i + 1),
            n > 1,
            move |d| {
                let list = kind.list(d);
                list.remove(i);
                Some(Slot::Preset(kind, i.min(list.len().saturating_sub(1))))
            },
        );
    }
    let row = look::row(w, body, 6.0);
    action(
        w,
        row,
        st,
        kind.add(),
        kind.add().to_string(),
        n < MAX_PRESETS,
        move |d| {
            let list = kind.list(d);
            list.push(String::new());
            Some(Slot::Preset(kind, list.len() - 1))
        },
    );
    action(
        w,
        row,
        st,
        kind.reset(),
        kind.reset().to_string(),
        true,
        move |d| {
            let fresh = Draft::of(&Values::default());
            match kind {
                Kind::Width => {
                    d.widths = fresh.widths;
                    d.default_width = fresh.default_width;
                    d.move_step = fresh.move_step;
                }
                Kind::Height => d.heights = fresh.heights,
            }
            None
        },
    );
}

/// The fields a review compares, as the review names them.
const FIELDS: [&str; 8] = [
    "width presets",
    "row height presets",
    "default width",
    "movement step",
    "resize step",
    "window gaps",
    "new application windows",
    "back-and-forth workspace switching",
];

fn field_text(v: &Values, i: usize) -> String {
    match i {
        0 => cycle(&v.width_presets),
        1 => cycle(&v.height_presets),
        2 => ratio_text(v.default_width),
        3 => v.move_step.to_string(),
        4 => v.resize_step.to_string(),
        5 => v.gaps.to_string(),
        6 => opening_text(v.maximized).to_string(),
        _ => on_off(v.back_and_forth).to_string(),
    }
}

fn copy_field(to: &mut Values, from: &Values, i: usize) {
    match i {
        0 => to.width_presets = from.width_presets.clone(),
        1 => to.height_presets = from.height_presets.clone(),
        2 => to.default_width = from.default_width,
        3 => to.move_step = from.move_step,
        4 => to.resize_step = from.resize_step,
        5 => to.gaps = from.gaps,
        6 => to.maximized = from.maximized,
        _ => to.back_and_forth = from.back_and_forth,
    }
}

/// `mine` and `theirs` merged over `base`, field by field: the result with every conflict left
/// at `mine`, and the conflicting fields.
fn merge(base: &Values, mine: &Values, theirs: &Values) -> (Values, Vec<usize>) {
    let mut merged = mine.clone();
    let mut conflicts = Vec::new();
    for i in 0..FIELDS.len() {
        let (b, m, t) = (
            field_text(base, i),
            field_text(mine, i),
            field_text(theirs, i),
        );
        match review::three_way(&b, &m, &t) {
            Some(value) if value == t => copy_field(&mut merged, theirs, i),
            Some(_) => {}
            None => conflicts.push(i),
        }
    }
    (merged, conflicts)
}

/// The review of the layout draft against the active values, or the draft's problem.
fn session(w: &mut World, st: &Rc<LayoutState>, layout: Signal<Values>) -> Result<Session, String> {
    let mine = st.draft.borrow().candidate()?;
    let base = w.peek(st.base).unwrap_or_default();
    let theirs = w.peek(layout).unwrap_or_default();
    let (merged, fields) = merge(&base, &mine, &theirs);
    let conflicts = fields
        .iter()
        .map(|&i| Conflict {
            title: Arc::from(FIELDS[i]),
            mine: field_text(&mine, i).into(),
            theirs: field_text(&theirs, i).into(),
        })
        .collect();
    let (s, draft, active) = (st.clone(), mine.clone(), theirs.clone());
    let fresh: review::Fresh = Rc::new(move |w: &mut World| {
        s.draft.borrow().candidate().ok().as_ref() == Some(&draft)
            && w.peek(layout).as_ref() == Some(&active)
    });
    let s = st.clone();
    let apply: review::Apply = Rc::new(move |w: &mut World, chosen: &[bool]| {
        let mut result = merged.clone();
        for (&i, &use_mine) in fields.iter().zip(chosen) {
            copy_field(&mut result, if use_mine { &mine } else { &theirs }, i);
        }
        s.load(w, theirs.clone(), "");
        *s.draft.borrow_mut() = Draft::of(&result);
        w.set(s.message, Arc::from(REVIEWED));
    });
    let s = st.clone();
    let again: review::Again =
        Rc::new(move |w: &mut World| session(w, &s, layout).map_err(|_| BAD_DRAFT));
    Ok(Session {
        name: REVIEW_NAME,
        conflicts,
        fresh,
        apply,
        again,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractions_read_in_every_form_and_are_reduced() {
        assert_eq!(ratio("1/3"), Ok([1, 3]));
        assert_eq!(ratio(" 2 / 6 "), Ok([1, 3]));
        assert_eq!(ratio("50%"), Ok([1, 2]));
        assert_eq!(ratio("12,5%"), Ok([1, 8]));
        assert_eq!(ratio("0.5"), Ok([1, 2]));
        assert_eq!(ratio(".25"), Ok([1, 4]));
        assert_eq!(ratio("100%"), Ok([1, 1]));
        for bad in [
            "",
            "0",
            "3/2",
            "101%",
            "1/0",
            "a",
            "0.1234567",
            "123456789/1",
        ] {
            assert_eq!(ratio(bad), Err(BAD_RATIO.to_string()), "{bad}");
        }
        assert_eq!(ratio("0.000001%"), Err(TOO_PRECISE.to_string()));
        assert_eq!(
            (
                ratio_text([1, 2]).as_str(),
                ratio_text([1, 3]).as_str(),
                ratio_text([1, 1]).as_str()
            ),
            ("50%", "1/3", "100%")
        );
    }

    #[test]
    fn the_defaults_are_the_products_and_say_their_summary() {
        let v = Values::default();
        assert_eq!(v.validate(), Ok(()));
        assert_eq!(
            v.summary(),
            "Width cycle: 100% → 50% → 1/3 → 2/3 · Row height cycle: 100% → 50% → 1/3 → 2/3 · Resize step: 64 px · Default width: 50% · Gaps: 0 · New applications: Normal · Back-and-forth: Off"
        );
        assert_eq!(Draft::of(&v).candidate(), Ok(v));
    }

    #[test]
    fn a_drafts_first_problem_is_said_with_its_field() {
        let mut d = Draft::of(&Values::default());
        d.widths[1] = "three".into();
        assert_eq!(d.candidate(), Err(format!("Preset 2: {BAD_RATIO}")));
        d.widths[1] = "100%".into();
        assert_eq!(
            d.candidate(),
            Err("Width presets must not repeat the same fraction.".to_string())
        );
        d.widths[1] = "50%".into();
        d.heights.clear();
        assert_eq!(
            d.candidate(),
            Err("Choose 1–32 positive row height fractions no greater than one.".to_string())
        );
        let mut d = Draft::of(&Values::default());
        d.gaps = "257".into();
        assert_eq!(d.candidate(), Err(BAD_GAP.to_string()));
        d.gaps = "8".into();
        d.resize_step = "0".into();
        assert_eq!(d.candidate(), Err(BAD_RESIZE.to_string()));
        d.resize_step = "32".into();
        d.move_step = "many".into();
        assert_eq!(d.candidate(), Err(BAD_MOVE.to_string()));
    }

    #[test]
    fn a_review_merges_fields_changed_on_one_side_and_keeps_the_rest_for_a_choice() {
        let base = Values::default();
        let mine = Values {
            gaps: 8,
            resize_step: 32,
            ..base.clone()
        };
        let theirs = Values {
            maximized: true,
            resize_step: 128,
            ..base.clone()
        };
        let (merged, conflicts) = merge(&base, &mine, &theirs);
        assert_eq!(
            (merged.gaps, merged.maximized),
            (8, true),
            "each side's own change"
        );
        assert_eq!(conflicts, [4], "the resize step waits for a choice");
        assert_eq!(merged.resize_step, 32, "left at the draft's until chosen");
    }
}
