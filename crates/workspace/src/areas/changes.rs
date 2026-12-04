//! An Area's Record changes (parity AR88, AR90–AR99; `01b` R40–R43): what a Record's quantity,
//! Assertions and people become when one of its Sands crosses the Area's outline, on entry and
//! on exit.
//!
//! - **The model** ([`Changes`], [`Crossing`]) is part of the Area's [`Spec`], as the user typed
//!   it: a quantity operation ("5", "+=1", "-=1", "*=2", "/=2"; blank keeps the quantity) and up
//!   to 16 names of Assertions and people, never one both added and removed on one crossing.
//! - **Deciding a crossing is the physics thread's** (`lince-dynamics`' triggers: overlapping
//!   Areas combined, conflicts, the cycle limit, a change waiting for the Cell). [`follow`] gives
//!   it the rules ([`rules`], through `World::set_area_rules`) while the Area is configured, and
//!   keeps [`Entry::standing`]: whether the changes are enabled, or the reason they are not
//!   ([`Standing`]).
//! - **The Cell's part** — its preview of each change against the Record as it stands, then that
//!   preview applied — is the Program's adapter's (`Request::Change`); a refusal comes back as
//!   [`Standing::Refused`], which stops the Area until the user resumes it.
//! - **The panel's section** ([`section`]): "Record changes" with its status line, the switch,
//!   "Resume Record changes", and the five fields of each crossing. A field is applied on Enter;
//!   a text that is not accepted stays, marked, changes nothing and keeps the changes inactive
//!   until it is fixed or put back with Escape.
//!
//! The Records the changes apply to are the ones the Area's filter matches: without a filter
//! there is nothing to enable.

use super::{Areas, Entry, Spec};
use lince_content::content::AreaStatus;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::text::keys::keysym;
use lince_content::vocab::{
    AreaRules, Conflict, Decimal, PauseReason, QuantityOp, RecordSet, Rule,
};
use lince_content::world::World;
use lince_controls::look::{self, BODY, DANGER, INK, MUTED, SMALL};
use std::rc::Rc;
use std::sync::Arc;

/// Names one crossing may hold, Assertions and people together (R40).
pub const MAX_NAMES: usize = 16;
/// The longest name, and the longest quantity operation, in bytes.
pub const MAX_NAME: usize = 128;
/// The section's heading.
pub const HEADING: &str = "Record changes";
pub const ON_ENTRY: &str = "On entry";
pub const ON_EXIT: &str = "On exit";
pub const RESUME: &str = "Resume Record changes";
/// What a field says of a text it did not take.
pub const NOT_SAVED: &str = "Not saved. Use a decimal quantity and up to 16 Assertion names or people. Do not add and remove the same name on one crossing.";
/// The section's first lines.
pub const ABOUT: &str = "Changes apply to the Records the Area's filter matches when their Sands cross the outline, with or without physics. Copies of one Record count together. Configured changes work automatically while the Area and its Record changes are on.";

/// The quantity operations: the button's symbol, the prefix the field holds, the name.
pub const OPERATIONS: [(&str, &str, &str); 5] = [
    ("=", "", "Set"),
    ("+", "+=", "Add"),
    ("−", "-=", "Subtract"),
    ("×", "*=", "Multiply"),
    ("÷", "/=", "Divide"),
];

/// A quantity operation's index in [`OPERATIONS`] and its operand, as typed.
pub fn split_quantity(text: &str) -> (usize, &str) {
    let text = text.trim();
    for (i, (_, prefix, _)) in OPERATIONS.iter().enumerate().skip(1) {
        if let Some(operand) = text.strip_prefix(prefix) {
            return (i, operand.trim());
        }
    }
    (0, text.strip_prefix('=').unwrap_or(text).trim())
}

/// The quantity operation a field's text names. `None`: blank, or not one (a number that does
/// not read, a division by zero, a text too long).
pub fn quantity(text: &str) -> Option<QuantityOp> {
    if text.len() > MAX_NAME {
        return None;
    }
    let (operation, operand) = split_quantity(text);
    let d = Decimal::parse(operand)?;
    match operation {
        1 => Some(QuantityOp::Add(d)),
        2 => Some(QuantityOp::Sub(d)),
        3 => Some(QuantityOp::Mul(d)),
        4 => (!d.is_zero()).then_some(QuantityOp::Div(d)),
        _ => Some(QuantityOp::Set(d)),
    }
}

/// Names typed in a field, separated by commas: trimmed, sorted, each once.
pub fn names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// What one crossing does to a Record (R40), as the user typed it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Crossing {
    /// The quantity operation; blank keeps the quantity.
    pub quantity: String,
    /// Assertions added and removed, by name.
    pub assert: Vec<String>,
    pub retract: Vec<String>,
    /// People assigned and unassigned, by Record slug or identity.
    pub assign: Vec<String>,
    pub unassign: Vec<String>,
}

impl Crossing {
    pub fn is_empty(&self) -> bool {
        self.quantity.trim().is_empty()
            && self.assert.is_empty()
            && self.retract.is_empty()
            && self.assign.is_empty()
            && self.unassign.is_empty()
    }

    fn all_names(&self) -> impl Iterator<Item = &String> {
        self.assert
            .iter()
            .chain(&self.retract)
            .chain(&self.assign)
            .chain(&self.unassign)
    }

    /// Whether the crossing is one the rules accept (R40): a quantity that reads, at most
    /// [`MAX_NAMES`] names, each of 1 to [`MAX_NAME`] bytes without a comma, none both added and
    /// removed.
    pub fn valid(&self) -> bool {
        (self.quantity.trim().is_empty() || quantity(&self.quantity).is_some())
            && self.all_names().count() <= MAX_NAMES
            && self
                .all_names()
                .all(|n| !n.trim().is_empty() && n.len() <= MAX_NAME && !n.contains(','))
            && !self.assert.iter().any(|n| self.retract.contains(n))
            && !self.assign.iter().any(|n| self.unassign.contains(n))
    }

    /// The rule the physics thread decides with; `None` for a crossing that changes nothing.
    pub fn rule(&self) -> Option<Rule> {
        if self.is_empty() {
            return None;
        }
        Some(Rule {
            quantity: quantity(&self.quantity),
            assert: self.assert.clone(),
            retract: self.retract.clone(),
            assign: self.assign.clone(),
            unassign: self.unassign.clone(),
        })
    }

    /// The crossing in one line, as the Area's behaviour summary says it: "quantity -1, +#next,
    /// -#todo, assign ana, unassign bob".
    pub fn describe(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.quantity.trim().is_empty() {
            parts.push(format!("quantity {}", self.quantity.trim()));
        }
        parts.extend(self.assert.iter().map(|n| format!("+#{n}")));
        parts.extend(self.retract.iter().map(|n| format!("-#{n}")));
        parts.extend(self.assign.iter().map(|n| format!("assign {n}")));
        parts.extend(self.unassign.iter().map(|n| format!("unassign {n}")));
        parts.join(", ")
    }
}

/// An Area's Record changes: on entry and on exit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub enter: Crossing,
    pub leave: Crossing,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.enter.is_empty() && self.leave.is_empty()
    }

    pub fn valid(&self) -> bool {
        self.enter.valid() && self.leave.valid()
    }

    pub fn crossing(&self, enter: bool) -> &Crossing {
        if enter { &self.enter } else { &self.leave }
    }

    pub fn crossing_mut(&mut self, enter: bool) -> &mut Crossing {
        if enter {
            &mut self.enter
        } else {
            &mut self.leave
        }
    }
}

/// One field of a crossing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Quantity,
    Assert,
    Retract,
    Assign,
    Unassign,
}

impl Part {
    pub const ALL: [Part; 5] = [
        Part::Quantity,
        Part::Assert,
        Part::Retract,
        Part::Assign,
        Part::Unassign,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Part::Quantity => "Quantity",
            Part::Assert => "Add Assertions",
            Part::Retract => "Remove Assertions",
            Part::Assign => "Assign people",
            Part::Unassign => "Unassign people",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Part::Quantity => {
                "Set or calculate quantity on this crossing. Blank keeps it unchanged. Division by zero, overflow, and inexact results are rejected."
            }
            Part::Assert => {
                "Add Assertion names separated by commas. Remove them on the opposite crossing for a temporary Assertion."
            }
            Part::Retract => {
                "Remove Assertion names separated by commas. Add them on the opposite crossing to restore them."
            }
            Part::Assign => "Assign people by Record slug or UID, separated by commas.",
            Part::Unassign => "Unassign people by Record slug or UID, separated by commas.",
        }
    }

    /// The field's text for a crossing.
    pub fn text(self, c: &Crossing) -> String {
        match self {
            Part::Quantity => c.quantity.clone(),
            Part::Assert => c.assert.join(", "),
            Part::Retract => c.retract.join(", "),
            Part::Assign => c.assign.join(", "),
            Part::Unassign => c.unassign.join(", "),
        }
    }

    /// Puts a field's text into a crossing.
    pub fn set(self, c: &mut Crossing, text: &str) {
        match self {
            Part::Quantity => c.quantity = text.trim().to_string(),
            Part::Assert => c.assert = names(text),
            Part::Retract => c.retract = names(text),
            Part::Assign => c.assign = names(text),
            Part::Unassign => c.unassign = names(text),
        }
    }

    /// The field's bit in [`Entry::bad_drafts`].
    fn bit(self, enter: bool) -> u16 {
        let i = Part::ALL.iter().position(|p| *p == self).unwrap_or(0) as u16;
        1 << (i + if enter { 0 } else { 5 })
    }
}

/// Where an Area's Record changes stand: enabled, or the reason they are inactive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Standing {
    /// Nothing to enable: no filter, or no entry or exit change.
    #[default]
    Unconfigured,
    /// The user switched the Area's Record changes off.
    SwitchedOff,
    /// The Area itself is off.
    AreaOff,
    /// The authored Kanban Area is outside the frame its crossing solver can use.
    UnsupportedPlane,
    /// A field of the section holds a text that was not accepted.
    Draft,
    /// The Program has no Cell to save a change to.
    NoCell,
    /// Configured and checked; the Stage has not named the Area to the physics thread yet.
    Preview,
    /// Crossings from now on change matching Records.
    Enabled,
    /// Overlapping Areas asked for contradicting changes (R41).
    Conflict,
    /// The Cell refused a change (R22).
    Refused,
    /// Paused: a Record crossed back and forth too often (R42).
    Cycle,
    /// Paused: too many crossings are remembered.
    Memory,
}

impl Standing {
    /// Where the changes of `spec` stand. `drafts`: a field holds a text that was not accepted;
    /// `cell`: there is a Cell to save to; `named`: the physics thread knows the Area; `status`:
    /// what it says of the Area.
    pub fn of(spec: &Spec, drafts: bool, cell: bool, named: bool, status: &AreaStatus) -> Standing {
        if !spec.changes_on {
            return Standing::SwitchedOff;
        }
        if drafts {
            return Standing::Draft;
        }
        if spec.changes.is_empty() || !spec.changes.valid() || spec.filter.trim().is_empty() {
            return Standing::Unconfigured;
        }
        if !spec.enabled {
            return Standing::AreaOff;
        }
        if !cell {
            return Standing::NoCell;
        }
        if !named {
            return Standing::Preview;
        }
        match status {
            AreaStatus::Active => Standing::Enabled,
            AreaStatus::Suspended(Conflict::Refused) => Standing::Refused,
            AreaStatus::Suspended(_) => Standing::Conflict,
            AreaStatus::Paused(PauseReason::Cycle) => Standing::Cycle,
            AreaStatus::Paused(_) => Standing::Memory,
        }
    }

    /// Whether the physics thread holds the Area's rules in this state.
    pub fn configured(self) -> bool {
        !matches!(
            self,
            Standing::Unconfigured
                | Standing::SwitchedOff
                | Standing::AreaOff
                | Standing::UnsupportedPlane
                | Standing::Draft
                | Standing::NoCell
        )
    }

    /// Whether "Resume Record changes" applies.
    pub fn resumable(self) -> bool {
        matches!(
            self,
            Standing::Conflict | Standing::Refused | Standing::Cycle | Standing::Memory
        )
    }

    /// The status line.
    pub fn title(self) -> &'static str {
        match self {
            Standing::Enabled => "Property changes enabled",
            Standing::Preview => "Preview",
            Standing::Cycle | Standing::Memory => "Area paused",
            _ => "Property changes inactive",
        }
    }

    /// The reason under the status line.
    pub fn reason(self) -> &'static str {
        match self {
            Standing::Unconfigured => {
                "Choose a filter and at least one valid entry or exit change."
            }
            Standing::SwitchedOff => "Boundary changes switched off.",
            Standing::AreaOff => {
                "Property changes inactive. The Area is off; turn it on to change Records."
            }
            Standing::UnsupportedPlane => {
                "Record crossings need a local workspace Area. Screen-pinned Areas cannot receive a card crossing."
            }
            Standing::Draft => {
                "Property changes inactive after an edit that was not saved. Fix the marked field, or press Escape in it."
            }
            Standing::NoCell => "Connect to a Cell to enable property changes.",
            Standing::Preview => {
                "Preview ready. Enabled property changes allow future crossings to change matching Records. Records already inside stay unchanged until they cross a boundary."
            }
            Standing::Enabled => {
                "Property changes enabled for future crossings. Settings and permissions are checked automatically."
            }
            Standing::Conflict => {
                "Property changes inactive. Overlapping Areas request conflicting Record changes."
            }
            Standing::Refused => {
                "Property changes inactive. A change was not confirmed by the Cell. Check the Records before property changes resume."
            }
            Standing::Cycle => {
                "Area paused: repeated boundary cycle for this Record. Review the forces and entry/exit changes before resuming."
            }
            Standing::Memory => {
                "Area paused: the bounded crossing history is full. Resume after reviewing the rules."
            }
        }
    }
}

/// The rules the physics thread decides the Area's crossings with: its entry and leaving
/// rules, for the Records of `filter`. `None` when neither crossing changes anything.
pub fn rules(spec: &Spec, filter: Option<Arc<RecordSet>>) -> Option<AreaRules> {
    let (entry, leaving) = (spec.changes.enter.rule(), spec.changes.leave.rule());
    if entry.is_none() && leaving.is_none() {
        return None;
    }
    Some(AreaRules {
        entry,
        leaving,
        enabled: true,
        filter,
    })
}

/// The lines the Area's behaviour summary says of its Record changes: one per crossing that
/// changes something, while the changes are switched on.
pub fn summary(spec: &Spec) -> Vec<String> {
    let mut lines = Vec::new();
    if !spec.changes_on {
        return lines;
    }
    lines.extend(
        [true, false]
            .into_iter()
            .filter_map(|enter| crossing_summary(spec, enter)),
    );
    lines
}

/// The summary line of the Record changes on entry (`enter`) or on exit, `None` without any.
pub fn crossing_summary(spec: &Spec, enter: bool) -> Option<String> {
    let c = spec.changes.crossing(enter);
    (!c.is_empty()).then(|| {
        format!(
            "{} · {}",
            if enter { ON_ENTRY } else { ON_EXIT },
            c.describe()
        )
    })
}

/// Follows the Record changes of the Area of `e`, in the current scope (the Program calls it
/// once per Area, under the scope the Area keeps): its rules go to the physics thread while the
/// changes are configured and are taken back when they are not, and [`Entry::standing`] says
/// where they stand. `matches` gives the Records the Area's filter matches (tracked), `None`
/// for every Record.
pub fn follow(
    w: &mut World,
    e: &Entry,
    mut matches: impl FnMut(&mut World) -> Option<Arc<RecordSet>> + 'static,
) {
    let (item, spec, bad, standing) = (e.item, e.spec, e.bad_drafts, e.standing);
    let mut sent = false;
    w.effect(move |w| {
        let s = w.get(spec);
        let drafts = w.get(bad) != 0;
        let _ = w.placed_signal();
        let area = w.area_id(item, 0);
        let status = match area {
            Some(a) => w.area_status(a),
            None => AreaStatus::Active,
        };
        let cell = w.schema.id("quantity").is_some();
        let now = Standing::of(&s, drafts, cell, area.is_some(), &status);
        let wanted = if now.configured() {
            rules(&s, matches(w))
        } else {
            None
        };
        if w.peek(standing) != Some(now) {
            w.set(standing, now);
        }
        if wanted.is_some() || sent {
            sent = wanted.is_some();
            w.untrack(|w| {
                w.set_area_rules(item, 0, wanted);
            });
        }
    });
}

/// Sets or clears a field's bit in the Area's unaccepted drafts.
fn mark(w: &mut World, bad: Signal<u16>, bit: u16, on: bool) {
    let now = w.peek(bad).unwrap_or(0);
    let next = if on { now | bit } else { now & !bit };
    if next != now {
        w.set(bad, next);
    }
}

/// One field of a crossing: applied on Enter; a text that is not accepted stays with
/// [`NOT_SAVED`] under it and keeps the changes inactive; Escape puts the Area's value back;
/// the field follows the value when it changes elsewhere. Returns the field and what applies
/// its text.
#[allow(
    clippy::type_complexity,
    reason = "the field and what applies its text"
)]
fn field(
    w: &mut World,
    parent: NodeIdx,
    areas: &Rc<Areas>,
    e: &Entry,
    enter: bool,
    part: Part,
) -> (NodeIdx, Rc<dyn Fn(&mut World)>) {
    let crossing = if enter { ON_ENTRY } else { ON_EXIT };
    let name = format!("{crossing} · {}", part.label());
    look::label(w, parent, SMALL, MUTED, part.label());
    let (spec, bad, bit, item) = (e.spec, e.bad_drafts, part.bit(enter), e.item);
    let read = move |s: &Spec| part.text(s.changes.crossing(enter));
    let start = w.peek(spec).map(|s| read(&s)).unwrap_or_default();
    let f = look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
        &name,
        &start,
        2_048,
    );
    look::tip(w, f, part.help(), false);
    let err = w.signal(Arc::<str>::from(""));
    let line = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(SMALL, DANGER),
        move |w| w.get(err),
    );
    w.semantics(
        line,
        Semantics {
            role: Role::Label,
            name: Some(format!("{name} error").into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let a = areas.clone();
    let apply: Rc<dyn Fn(&mut World)> = Rc::new(move |w: &mut World| {
        let text = look::field_text(w, f);
        let mut taken = false;
        let valid = a.edit(w, item, |s| {
            let mut next = s.changes.crossing(enter).clone();
            part.set(&mut next, &text);
            if next.valid() {
                *s.changes.crossing_mut(enter) = next;
                taken = true;
            }
        });
        let ok = taken && valid;
        w.set(err, Arc::from(if ok { "" } else { NOT_SAVED }));
        mark(w, bad, bit, !ok);
    });
    let on_enter = apply.clone();
    look::on_submit(w, f, move |w| on_enter(w));
    look::on_key(w, f, move |w, n, ks, _repeat| {
        if ks == keysym::ESCAPE {
            let v = w.peek(spec).map(|s| read(&s)).unwrap_or_default();
            w.set_field_text(n, &v);
            w.set(err, Arc::from(""));
            mark(w, bad, bit, false);
            return true;
        }
        false
    });
    let mut shown = start;
    w.effect(move |w| {
        let v = w.with(spec, read);
        if v != shown {
            shown = v.clone();
            w.untrack(|w| w.set_field_text(f, &v));
            w.set(err, Arc::from(""));
        }
    });
    w.on_cleanup(move |w| mark(w, bad, bit, false));
    (f, apply)
}

/// The body of the "Record changes" section of the Area of `e`, under `parent` (the Areas tab's
/// collapsible section, titled [`HEADING`]).
pub fn section(w: &mut World, parent: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    look::paragraph(w, parent, SMALL, MUTED, ABOUT);
    let (item, spec, standing) = (e.item, e.spec, e.standing);
    let a = areas.clone();
    look::toggle(
        w,
        parent,
        move |w| {
            Arc::from(if w.with(spec, |s| s.changes_on) {
                "Record changes: On"
            } else {
                "Record changes: Off"
            })
        },
        move |w| {
            a.edit(w, item, |s| s.changes_on = !s.changes_on);
        },
    );
    let title = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(BODY, INK),
        move |w| Arc::from(w.get(standing).title()),
    );
    w.semantics(
        title,
        Semantics {
            role: Role::Label,
            name: Some("Record changes status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    look::status(w, parent, "Record changes reason", move |w| {
        Arc::from(w.get(standing).reason())
    });
    let holder = look::column(w, parent, 2.0);
    w.effect(move |w| {
        if !w.get(standing).resumable() {
            return;
        }
        w.untrack(|w| {
            look::button(w, holder, RESUME, move |w| {
                if let Some(area) = w.area_id(item, 0) {
                    w.resume_area(area);
                }
            });
        });
    });
    for (enter, heading) in [(true, ON_ENTRY), (false, ON_EXIT)] {
        look::label(w, parent, BODY, INK, heading);
        for part in Part::ALL {
            let (f, apply) = field(w, parent, areas, e, enter, part);
            if part != Part::Quantity {
                continue;
            }
            let row = look::row(w, parent, 8.0);
            for (symbol, prefix, operation) in OPERATIONS {
                let apply = apply.clone();
                let b = look::button(w, row, symbol, move |w| {
                    let text = look::field_text(w, f);
                    let operand = match split_quantity(&text) {
                        (_, operand) if Decimal::parse(operand).is_some() => operand.to_string(),
                        _ => "0".to_string(),
                    };
                    w.set_field_text(f, &format!("{prefix}{operand}"));
                    apply(w);
                });
                w.semantics(
                    b,
                    Semantics {
                        role: Role::Button,
                        name: Some(format!("{heading} · {operation} quantity").into()),
                        ..Default::default()
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::areas::Outline;

    fn crossing(quantity: &str, assert: &[&str], retract: &[&str]) -> Crossing {
        Crossing {
            quantity: quantity.to_string(),
            assert: assert.iter().map(|n| n.to_string()).collect(),
            retract: retract.iter().map(|n| n.to_string()).collect(),
            ..Crossing::default()
        }
    }

    #[test]
    fn ar_a_quantity_operation_reads_its_prefix_and_its_number() {
        assert_eq!(
            quantity("-3.125"),
            Some(QuantityOp::Set(Decimal::new(-3125, 3)))
        );
        assert_eq!(quantity("=5"), Some(QuantityOp::Set(Decimal::int(5))));
        assert_eq!(quantity("+= 1"), Some(QuantityOp::Add(Decimal::int(1))));
        assert_eq!(quantity("-=2"), Some(QuantityOp::Sub(Decimal::int(2))));
        assert_eq!(quantity("*=0.5"), Some(QuantityOp::Mul(Decimal::new(5, 1))));
        assert_eq!(quantity("/=4"), Some(QuantityOp::Div(Decimal::int(4))));
        assert_eq!(quantity("/=0"), None, "division by zero");
        assert_eq!(quantity("NaN"), None);
        assert_eq!(quantity(""), None);
        assert_eq!(split_quantity(" *= 2 "), (3, "2"));
    }

    #[test]
    fn ar_names_are_trimmed_sorted_and_unique() {
        assert_eq!(names("bob, alice , ,alice"), vec!["alice", "bob"]);
        assert!(names(" , ").is_empty());
    }

    #[test]
    fn ar_a_crossing_takes_sixteen_names_and_never_adds_and_removes_one() {
        assert!(crossing("-1", &["next"], &["todo"]).valid());
        assert!(
            !crossing("soon", &[], &[]).valid(),
            "a quantity that does not read"
        );
        assert!(
            !crossing("", &["next"], &["next"]).valid(),
            "added and removed"
        );
        let many: Vec<String> = (0..17).map(|i| format!("n{i}")).collect();
        assert!(
            !Crossing {
                assert: many.clone(),
                ..Crossing::default()
            }
            .valid()
        );
        assert!(
            Crossing {
                assert: many[..16].to_vec(),
                ..Crossing::default()
            }
            .valid()
        );
        assert!(
            !Crossing {
                assign: vec!["x".repeat(129)],
                ..Crossing::default()
            }
            .valid()
        );
        assert!(Crossing::default().is_empty() && Crossing::default().rule().is_none());
    }

    #[test]
    fn ar_a_crossing_is_said_in_one_line_and_becomes_a_rule() {
        let mut c = crossing("-2", &["next"], &["todo"]);
        c.assign = vec!["ana".into()];
        c.unassign = vec!["bob".into()];
        assert_eq!(
            c.describe(),
            "quantity -2, +#next, -#todo, assign ana, unassign bob"
        );
        let rule = c.rule().expect("a rule");
        assert_eq!(rule.quantity, Some(QuantityOp::Set(Decimal::int(-2))));
        assert_eq!(
            (rule.assert, rule.retract, rule.assign, rule.unassign),
            (
                vec!["next".to_string()],
                vec!["todo".to_string()],
                vec!["ana".to_string()],
                vec!["bob".to_string()]
            )
        );
        let mut spec = Spec::new(Outline::Square);
        spec.changes.enter = c;
        assert_eq!(
            summary(&spec),
            vec!["On entry · quantity -2, +#next, -#todo, assign ana, unassign bob"]
        );
        spec.changes_on = false;
        assert!(summary(&spec).is_empty());
    }

    #[test]
    fn ar_each_reason_the_changes_are_inactive() {
        let active = AreaStatus::Active;
        let mut spec = Spec::new(Outline::Square);
        assert_eq!(
            Standing::of(&spec, false, true, true, &active),
            Standing::Unconfigured,
            "nothing to do"
        );
        spec.changes.enter = crossing("-1", &[], &[]);
        assert_eq!(
            Standing::of(&spec, false, true, true, &active),
            Standing::Unconfigured,
            "no filter"
        );
        spec.filter = Arc::from("{\"source\":\"record\"}");
        assert_eq!(
            Standing::of(&spec, false, true, true, &active),
            Standing::Enabled
        );
        assert_eq!(
            Standing::of(&spec, true, true, true, &active),
            Standing::Draft
        );
        assert_eq!(
            Standing::of(&spec, false, false, true, &active),
            Standing::NoCell
        );
        assert_eq!(
            Standing::of(&spec, false, true, false, &active),
            Standing::Preview
        );
        assert_eq!(
            Standing::of(
                &spec,
                false,
                true,
                true,
                &AreaStatus::Suspended(Conflict::Refused)
            ),
            Standing::Refused
        );
        assert_eq!(
            Standing::of(
                &spec,
                false,
                true,
                true,
                &AreaStatus::Suspended(Conflict::Quantity)
            ),
            Standing::Conflict
        );
        assert_eq!(
            Standing::of(
                &spec,
                false,
                true,
                true,
                &AreaStatus::Paused(PauseReason::Cycle)
            ),
            Standing::Cycle
        );
        assert_eq!(
            Standing::of(
                &spec,
                false,
                true,
                true,
                &AreaStatus::Paused(PauseReason::Memory)
            ),
            Standing::Memory
        );
        spec.enabled = false;
        assert_eq!(
            Standing::of(&spec, false, true, true, &active),
            Standing::AreaOff
        );
        spec.changes_on = false;
        assert_eq!(
            Standing::of(&spec, false, true, true, &active),
            Standing::SwitchedOff
        );
        assert!(Standing::Refused.configured() && Standing::Refused.resumable());
        assert!(Standing::Enabled.configured() && !Standing::Enabled.resumable());
        assert!(!Standing::Draft.configured());
        assert_eq!(
            (
                Standing::Enabled.title(),
                Standing::Preview.title(),
                Standing::NoCell.title()
            ),
            (
                "Property changes enabled",
                "Preview",
                "Property changes inactive"
            )
        );
        assert_eq!(
            Standing::NoCell.reason(),
            "Connect to a Cell to enable property changes."
        );
    }

    #[test]
    fn ar_the_rules_carry_both_crossings_and_the_filters_records() {
        let mut spec = Spec::new(Outline::Square);
        assert_eq!(rules(&spec, None), None);
        spec.changes.leave = crossing("0", &[], &["todo"]);
        let set = Arc::new(RecordSet::from_query_order([7u64, 9]));
        let r = rules(&spec, Some(set.clone())).expect("rules");
        assert!(r.enabled && r.entry.is_none());
        assert_eq!(
            r.leaving.map(|l| (l.quantity, l.retract)),
            Some((
                Some(QuantityOp::Set(Decimal::int(0))),
                vec!["todo".to_string()]
            ))
        );
        assert_eq!(r.filter, Some(set));
    }
}
