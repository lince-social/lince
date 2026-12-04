//! The influence report (IR1–IR36): "Rules affecting a Sand" on the edit panel's General page.
//!
//! For one element, the "Inspected Sand", it explains for each Area of the workspace whether the
//! Area acts on it and why not, and offers the switches that protect Records: pausing the
//! workspace's rules or one Area, and the two limits.
//!
//! The subject is the element selected on the canvas; it stays after the selection is cleared,
//! while it exists (IR3, IR4). Dynamics evaluates: the report asks through Content
//! (`World::explain`) only while it shows and only for its one subject (`05z` §3) — when the
//! subject, the Areas or their states, or the rule settings change, and when the user presses
//! "Evaluate again" (an element that moved tells Content nothing). The rule settings are the
//! Program's ([`Rules`], `Insight::set_rules`): the pause and the two limits show once it gives
//! them. The report is one row per line and per Area, so a row that did not change stays and a
//! control keeps its place and the keyboard focus while the text around it changes (IR16).

use crate::selection::Selection;
use lince_content::content::AreaStatus;
use lince_content::explain::{Influence, InfluenceLine};
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::NodeIdx;
use lince_content::vocab::{AreaId, Conflict, ItemId, PauseReason};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, SMALL};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub const NO_SUBJECT: &str = "Select a Sand to inspect its evaluated rules.";
pub const WAITING: &str = "Waiting for rule evaluation.";
/// An element Dynamics holds no body for: Areas move the cards a view places.
pub const NO_BODY: &str = "No Area of Influence acts on this Sand.";
pub const AGAIN: &str = "Evaluate again";
pub const LIMITS: &str = "Size stays between 0.05 and 20 times its base size. Boundary-change requests and repeated cycles have the limits below.";
pub const NO_AREAS: &str = "No valid Areas are present in this workspace.";

/// The requests the user may allow at once, and the repetitions before an Area pauses (IR19, IR20).
pub const MAX_PENDING: [u32; 3] = [8, 32, 64];
pub const MAX_REPEATS: [u32; 3] = [2, 4, 8];

/// The subject's condition (IR8): the first that applies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Condition {
    ScreenPinned,
    SpacePinned,
    GroupPinned,
    Held,
    ChangePending,
    RulesPaused,
    PhysicsOff,
    #[default]
    PhysicsOn,
}

impl Condition {
    pub fn text(self) -> &'static str {
        match self {
            Condition::ScreenPinned => {
                "Pinned to the screen: forces, sorting, size and boundary changes are suppressed."
            }
            Condition::SpacePinned => {
                "Position pinned in space: forces cannot move this Sand; size rules still apply."
            }
            Condition::GroupPinned => {
                "Another member of this Sand's group is pinned; the group stays fixed."
            }
            Condition::Held => {
                "This Sand or its group is being edited or placed; ordinary movement is temporarily held."
            }
            Condition::ChangePending => {
                "A Record change is pending; physics temporarily holds this Sand or its group."
            }
            Condition::RulesPaused => {
                "Workspace rules are paused: Area effects and boundary changes are stopped."
            }
            Condition::PhysicsOff => {
                "Workspace physics is off: evaluated forces and sorting do not move this Sand."
            }
            Condition::PhysicsOn => "Workspace physics is on.",
        }
    }
}

/// Why an Area does or does not act on the subject (IR12).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Reason {
    #[default]
    Eligible,
    Disabled,
    Paused,
    Filter,
    Reach,
    Outside,
    /// Shielded by the Area of this name; `None` when that Area is gone.
    Immune(Option<Arc<str>>),
    SameGroup,
    Pinned,
    /// Never affected by Areas: a temporary element, or one attached to another.
    Exempt,
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Reason::Eligible => "eligible",
            Reason::Disabled => "Area disabled",
            Reason::Paused => "paused",
            Reason::Filter => "Record does not match the filter",
            Reason::Reach => "outside influence reach",
            Reason::Outside => "outside the Area boundary",
            Reason::Immune(name) => {
                return write!(
                    f,
                    "blocked by immunity from {}",
                    name.as_deref().unwrap_or("removed Area")
                );
            }
            Reason::SameGroup => "Area and Sand belong to the same group",
            Reason::Pinned => "Sand pinned to the screen",
            Reason::Exempt => "Sand is never affected by Areas",
        })
    }
}

/// An Area's sorting, with the slot it gives the subject (IR13).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sorting {
    pub horizontal: bool,
    pub reverse: bool,
    pub strength: f64,
    pub slot: Option<[f64; 3]>,
}

/// One Area's entry of the report (IR11–IR14).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AreaEntry {
    /// The Area, as the Program names it to pause it.
    pub area: u64,
    pub name: Arc<str>,
    pub motion: Reason,
    /// Its force on the subject, when the evaluation gives one.
    pub pull: Option<Pull>,
    pub sorting: Option<Sorting>,
    /// An Area whose scale is not 1: why it does or does not size the subject, and the multiplier.
    pub size: Option<(Reason, f64)>,
    /// Its immunity ("External", "Internal", "All", "Containment", "Isolation") and whether its
    /// boundary contains the subject.
    pub immunity: Option<(Arc<str>, bool)>,
    /// The Area's boundary contains the subject, when no immunity line says it.
    pub inside: Option<bool>,
    /// The boundary line of an Area with Record changes (IR14), as the triggers word it.
    pub boundary: Option<Arc<str>>,
    /// Why the Area stopped by itself (a conflict, a repeated cycle), as the user reads it.
    pub stopped: Option<Arc<str>>,
    pub paused: bool,
    /// The Program can pause and resume the Area ([`RuleChange::PauseArea`]; IR21, IR22). An Area
    /// that is paused and not pausable is resumed through Content (`World::resume_area`).
    pub pausable: bool,
}

/// An Area's force on the subject (IR11).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Pull {
    /// It repels (else attracts), by Newton's law (else the simple one).
    pub repel: bool,
    pub newtonian: bool,
    pub force: [f64; 3],
    /// Attraction or repulsion is switched on.
    pub on: bool,
}

fn vector(v: [f64; 3]) -> String {
    format!("({:.2}, {:.2}, {:.2})", v[0], v[1], v[2])
}

impl AreaEntry {
    /// The entry's lines (IR11, IR13, IR14): the first names the Area.
    pub fn lines(&self) -> Vec<Arc<str>> {
        let mut out: Vec<Arc<str>> = vec![match &self.pull {
            Some(p) => format!(
                "{}: {} / {}: {}. Force {}.",
                self.name,
                if p.repel { "Repel" } else { "Attract" },
                if p.newtonian { "Newtonian" } else { "Simple" },
                self.motion,
                vector(p.force)
            )
            .into(),
            None => format!("{}: {}.", self.name, self.motion).into(),
        }];
        if self.pull.is_some_and(|p| !p.on) {
            out.push(Arc::from(
                "Attraction/repulsion is switched off; sorting can still act.",
            ));
        }
        if let Some(s) = &self.sorting {
            let slot = s.slot.map_or_else(
                || "no slot for this Sand.".to_string(),
                |slot| format!("slot at {}.", vector(slot)),
            );
            out.push(
                format!(
                    "Sorting: {}{}, strength {:.2}, {slot}",
                    if s.horizontal {
                        "horizontal"
                    } else {
                        "vertical"
                    },
                    if s.reverse { ", reversed" } else { "" },
                    s.strength
                )
                .into(),
            );
        }
        if let Some((reason, scale)) = &self.size {
            out.push(format!("Size rule: {reason}; multiplier {scale:.2}.").into());
        }
        if let Some((immunity, inside)) = &self.immunity {
            out.push(format!("Immunity {immunity}; boundary {} this Sand. Other rules above name this Area when it blocks them.", if *inside { "contains" } else { "does not contain" }).into());
        }
        if let (Some(inside), None) = (self.inside, &self.immunity) {
            out.push(Arc::from(if inside {
                "Boundary contains this Sand."
            } else {
                "Boundary does not contain this Sand."
            }));
        }
        if let Some(boundary) = &self.boundary {
            out.push(boundary.clone());
        }
        if let Some(stopped) = &self.stopped {
            out.push(stopped.clone());
        }
        out
    }
}

/// The longest force applied (IR9).
pub const FORCE_LIMIT: f64 = 1_000_000.0;

/// The evaluation of one subject (IR7–IR15), plain data.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Evaluation {
    /// The subject's condition, when the evaluation knows it.
    pub condition: Option<Condition>,
    /// The size multiplier the Areas give the subject, when the evaluation gives one.
    pub size: Option<f64>,
    /// Every Area of the subject's workspace, in the order they are evaluated.
    pub areas: Vec<AreaEntry>,
    /// What to say in place of [`NO_AREAS`] when there is no Area to list.
    pub note: Option<Arc<str>>,
    /// The workspace settings error, if any (IR15).
    pub settings_error: Option<Arc<str>>,
}

/// The rule settings of a workspace (IR18–IR20).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleSettings {
    pub paused: bool,
    pub max_pending: u32,
    pub max_repeats: u32,
}

/// A change the report's controls ask for (IR18–IR21).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleChange {
    PauseWorkspace(bool),
    MaxPending(u32),
    MaxRepeats(u32),
    PauseArea { area: u64, paused: bool },
}

/// What the Program gives the report: the workspace's rule settings, and an evaluation of its own
/// if it has a fuller one than Dynamics' answer. The reads are tracked, so the report follows
/// them.
pub trait Rules {
    /// The Program's own evaluation of `subject` on `workspace`'s canvas. `None` (the default):
    /// the report shows what Dynamics answers through Content ([`evaluate`]).
    fn evaluation(
        &self,
        _w: &mut World,
        _workspace: u8,
        _subject: ItemId,
    ) -> Option<Rc<Evaluation>> {
        None
    }
    fn settings(&self, w: &mut World, workspace: u8) -> RuleSettings;
    fn change(&self, w: &mut World, workspace: u8, change: RuleChange);
}

/// What the report keeps apart from the panel's rows.
pub struct State {
    scope: ScopeId,
    selection: Rc<Selection>,
    rules: RefCell<Option<Rc<dyn Rules>>>,
    /// Marked when the rules are given, so a report built before shows its controls.
    given: Signal<bool>,
    /// Counts the presses of "Evaluate again".
    again: Signal<u32>,
    /// Each canvas's subject, by the Stage's workspace: it stays when the selection is cleared.
    subjects: RefCell<HashMap<u8, Signal<Option<ItemId>>>>,
}

impl State {
    /// Made once, in `scope`, which outlives every page.
    pub fn new(w: &mut World, scope: ScopeId, selection: Rc<Selection>) -> State {
        let (given, again) = w.within(scope, |w| (w.signal(false), w.signal(0u32)));
        State {
            scope,
            selection,
            rules: RefCell::default(),
            given,
            again,
            subjects: RefCell::default(),
        }
    }

    /// The Program's rules, given before a report is built (a page is built each time its tab
    /// is chosen, so one built later finds them).
    pub fn set_rules(&self, rules: Rc<dyn Rules>) {
        *self.rules.borrow_mut() = Some(rules);
    }

    /// The Program's rules, given at any time: a report that shows gets its rule controls.
    pub fn give_rules(&self, w: &mut World, rules: Rc<dyn Rules>) {
        self.set_rules(rules);
        w.set_always(self.given, true);
    }

    /// The Program's rules, tracked on their being given.
    fn rules(&self, w: &mut World) -> Option<Rc<dyn Rules>> {
        w.get(self.given);
        self.rules.borrow().clone()
    }

    fn subject_signal(&self, w: &mut World, workspace: u8) -> Signal<Option<ItemId>> {
        if let Some(s) = self.subjects.borrow().get(&workspace) {
            return *s;
        }
        let s = w.within(self.scope, |w| w.signal(None));
        self.subjects.borrow_mut().insert(workspace, s);
        s
    }

    /// The subject of `workspace`'s canvas, tracked (IR3, IR4): the element selected last, kept
    /// while it exists.
    pub fn subject(&self, w: &mut World, workspace: u8) -> Option<ItemId> {
        let kept = self.subject_signal(w, workspace);
        if let Some(item) = self.selection.first(w) {
            w.set(kept, Some(item));
            return Some(item);
        }
        w.get(kept).filter(|i| w.items.contains_key(i))
    }
}

/// The report's lines above the Areas (IR7–IR10): the combined force is the sum of the Areas'
/// forces, cut to [`FORCE_LIMIT`]; forces oppose one another when their sum is shorter than half
/// the sum of their lengths.
pub fn header(e: &Evaluation) -> Vec<Arc<str>> {
    let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let (mut sum, mut lengths) = ([0.0f64; 3], 0.0f64);
    for p in e.areas.iter().filter_map(|a| a.pull) {
        for (s, f) in sum.iter_mut().zip(p.force) {
            *s += f;
        }
        lengths += length(p.force);
    }
    let raw = length(sum);
    let capped = raw > FORCE_LIMIT;
    let force = if capped {
        sum.map(|c| c / raw * FORCE_LIMIT)
    } else {
        sum
    };
    let mut out: Vec<Arc<str>> = vec![Arc::from("Inspected Sand")];
    out.extend(e.condition.map(|c| Arc::from(c.text())));
    let pulled = e
        .areas
        .iter()
        .any(|a| a.pull.is_some())
        .then(|| format!("Combined force: {}.", vector(force)));
    let sized = e.size.map(|size| format!("Size multiplier: {size:.2}."));
    let measures: Vec<String> = pulled.into_iter().chain(sized).collect();
    if !measures.is_empty() {
        out.push(measures.join(" ").into());
    }
    if lengths > 0.0 && raw < 0.5 * lengths {
        out.push(Arc::from(
            "Some forces oppose one another. Pause an Area to isolate its effect.",
        ));
    }
    if capped {
        out.push(Arc::from("Combined force was limited to 1000000."));
    }
    out.push(Arc::from(LIMITS));
    out
}

/// How the report names Area `area`: its owner's title, with its place among the owner's Areas
/// when there are several; "Area {id}" for one Content was not told the owner of. Tracked on the
/// Stage's naming of Areas.
fn area_name(w: &mut World, area: AreaId) -> Arc<str> {
    let placed = w.placed_signal();
    w.track_signal(placed);
    let Some((owner, key)) = w.area_owner(area) else {
        return format!("Area {area}").into();
    };
    let title = w
        .items
        .get(&owner)
        .map(|i| i.title.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| Arc::from("Area"));
    let mut keys: Vec<u32> = w
        .placed
        .get(&owner)
        .map(|o| o.areas.keys().copied().collect())
        .unwrap_or_default();
    if keys.len() < 2 {
        return title;
    }
    keys.sort_unstable();
    format!(
        "{title}, Area {}",
        keys.iter().position(|k| *k == key).map_or(1, |i| i + 1)
    )
    .into()
}

/// Why an Area stopped by itself (`05z` §6, R22, R42), as the user reads it.
pub fn stopped(status: &AreaStatus) -> Option<Arc<str>> {
    Some(Arc::from(match status {
        AreaStatus::Active => return None,
        AreaStatus::Suspended(Conflict::Refused) => {
            "Property changes inactive. The backend refused a Record change."
        }
        AreaStatus::Suspended(_) => {
            "Property changes inactive. Overlapping Areas request conflicting Record changes."
        }
        AreaStatus::Paused(PauseReason::Cycle) => {
            "Paused: the same boundary change repeated too often within 10 seconds."
        }
        AreaStatus::Paused(PauseReason::Memory) => {
            "Paused: too many pairs of Area and Record to remember."
        }
    }))
}

/// One line of Dynamics' answer as the report's entry: the first reason in the order the checks
/// run (IR12). `rules_paused`: the workspace's rules are paused.
pub fn entry(
    line: &InfluenceLine,
    name: Arc<str>,
    shield: impl FnOnce(AreaId) -> Arc<str>,
    status: &AreaStatus,
    rules_paused: bool,
) -> AreaEntry {
    let paused = matches!(status, AreaStatus::Paused(_));
    let motion = match line.influence {
        Influence::Active => Reason::Eligible,
        Influence::Exempt => Reason::Exempt,
        Influence::Inactive if paused || rules_paused => Reason::Paused,
        Influence::Inactive => Reason::Disabled,
        Influence::Immune { shield: by } => Reason::Immune(Some(shield(by))),
        Influence::OutOfReach => Reason::Reach,
        Influence::NoMatch => Reason::Filter,
    };
    AreaEntry {
        area: u64::from(line.area),
        name,
        motion,
        inside: Some(line.inside),
        stopped: stopped(status),
        paused: *status != AreaStatus::Active,
        ..Default::default()
    }
}

/// The evaluation of `subject` from Dynamics' newest answer (`World::influence`), tracked on the
/// answer, the Areas' names and states and the rule settings; `None` before the first answer.
pub fn evaluate(
    w: &mut World,
    rules: Option<&Rc<dyn Rules>>,
    workspace: u8,
    subject: ItemId,
) -> Option<Rc<Evaluation>> {
    let lines = w.influence(subject)?;
    let rules_paused = rules.is_some_and(|r| r.settings(w, workspace).paused);
    let areas: Vec<AreaEntry> = lines
        .iter()
        .map(|l| {
            let (name, status) = (area_name(w, l.area), w.area_status(l.area));
            entry(l, name, |by| area_name(w, by), &status, rules_paused)
        })
        .collect();
    let note = areas.is_empty().then(|| Arc::from(NO_BODY));
    Some(Rc::new(Evaluation {
        condition: rules_paused.then_some(Condition::RulesPaused),
        size: None,
        areas,
        note,
        settings_error: None,
    }))
}

/// The evaluation the report shows: the Program's own if it has one, else Dynamics' answer.
fn evaluation(
    w: &mut World,
    rules: Option<&Rc<dyn Rules>>,
    workspace: u8,
    subject: ItemId,
) -> Option<Rc<Evaluation>> {
    rules
        .and_then(|r| r.evaluation(w, workspace, subject))
        .or_else(|| evaluate(w, rules, workspace, subject))
}

/// What the section shows as text, one row each: (line, small).
fn lines(w: &mut World, st: &State, workspace: u8) -> Vec<(Arc<str>, bool)> {
    let Some(subject) = st.subject(w, workspace) else {
        return vec![(Arc::from(NO_SUBJECT), false)];
    };
    let rules = st.rules(w);
    let title = w.untrack(|w| {
        w.items
            .get(&subject)
            .map(|i| i.title.clone())
            .unwrap_or_default()
    });
    let named: Arc<str> = format!(
        "Inspected Sand: {}",
        if title.is_empty() { "Element" } else { &*title }
    )
    .into();
    let Some(e) = evaluation(w, rules.as_ref(), workspace, subject) else {
        return vec![(named, false), (Arc::from(WAITING), false)];
    };
    let mut out: Vec<(Arc<str>, bool)> = vec![(named, false)];
    out.extend(
        header(&e)
            .into_iter()
            .skip(1)
            .filter(|l| rules.is_some() || &**l != LIMITS)
            .map(|l| (l, false)),
    );
    for a in &e.areas {
        out.extend(a.lines().into_iter().enumerate().map(|(i, l)| (l, i > 0)));
    }
    if e.areas.is_empty() {
        out.push((e.note.clone().unwrap_or_else(|| Arc::from(NO_AREAS)), false));
    }
    if let Some(error) = &e.settings_error {
        out.push((error.clone(), false));
    }
    out
}

/// A control of the report (IR18–IR21).
#[derive(Clone, Debug, PartialEq)]
enum Control {
    Again,
    Workspace,
    PendingNow,
    Pending(u32),
    RepeatsNow,
    Repeats(u32),
    /// An Area to pause or resume: its id, its name, and whether the Program does it.
    Area(u64, Arc<str>, bool),
}

/// Builds the report's text and controls under `section` for `workspace`'s canvas.
pub fn report(w: &mut World, st: &Rc<State>, section: NodeIdx, workspace: u8) {
    let asks = st.clone();
    w.effect(move |w| {
        let Some(subject) = asks.subject(w, workspace) else {
            return;
        };
        let placed = w.placed_signal();
        w.track_signal(placed);
        let _ = w.area_status(0);
        if let Some(rules) = asks.rules(w) {
            let _ = rules.settings(w, workspace);
        }
        w.get(asks.again);
        w.untrack(|w| w.explain(subject));
    });
    let st1 = st.clone();
    let text = look::column(w, section, 2.0);
    look::keyed(
        w,
        text,
        move |w| lines(w, &st1, workspace),
        |w, parent, (line, small): &(Arc<str>, bool)| {
            look::paragraph(w, parent, if *small { SMALL } else { BODY }, INK, line)
        },
    );
    let (st1, st2) = (st.clone(), st.clone());
    let controls = look::column(w, section, 4.0);
    look::keyed(
        w,
        controls,
        move |w| {
            let rules = st1.rules(w);
            let subject = st1.subject(w, workspace);
            let mut out = Vec::new();
            if subject.is_some() {
                out.push(Control::Again);
            }
            if rules.is_some() {
                out.extend([Control::Workspace, Control::PendingNow]);
                out.extend(MAX_PENDING.map(Control::Pending));
                out.push(Control::RepeatsNow);
                out.extend(MAX_REPEATS.map(Control::Repeats));
            }
            if let Some(e) = subject.and_then(|s| evaluation(w, rules.as_ref(), workspace, s)) {
                out.extend(
                    e.areas
                        .iter()
                        .filter(|a| a.pausable || a.paused)
                        .map(|a| Control::Area(a.area, a.name.clone(), a.pausable)),
                );
            }
            out
        },
        move |w, parent, control: &Control| {
            let st = st2.clone();
            let rules = st2.rules.borrow().clone();
            let ruled = |build: &dyn Fn(&mut World, Rc<dyn Rules>, Rc<dyn Rules>) -> NodeIdx,
                         w: &mut World| match &rules {
                Some(r) => build(w, r.clone(), r.clone()),
                None => look::column(w, parent, 0.0),
            };
            match control.clone() {
                Control::Again => look::button(w, parent, AGAIN, move |w| {
                    let n = w.untrack(|w| w.get(st.again));
                    w.set(st.again, n.wrapping_add(1));
                }),
                Control::Workspace => ruled(
                    &|w, read, act| {
                        look::toggle(
                            w,
                            parent,
                            move |w| {
                                Arc::from(if read.settings(w, workspace).paused {
                                    "Resume workspace rules"
                                } else {
                                    "Pause workspace rules"
                                })
                            },
                            move |w| {
                                let paused = w.untrack(|w| act.settings(w, workspace).paused);
                                act.change(w, workspace, RuleChange::PauseWorkspace(!paused));
                            },
                        )
                    },
                    w,
                ),
                Control::PendingNow => ruled(
                    &|w, read, _| {
                        look::value_label(
                            w,
                            parent,
                            Default::default(),
                            BODY,
                            INK,
                            "In-flight Record changes",
                            move |w| {
                                format!(
                                    "In-flight Record changes: {} maximum",
                                    read.settings(w, workspace).max_pending
                                )
                                .into()
                            },
                        )
                    },
                    w,
                ),
                Control::Pending(n) => ruled(
                    &|w, _, act| {
                        look::button(w, parent, &format!("Allow up to {n} requests"), move |w| {
                            act.change(w, workspace, RuleChange::MaxPending(n))
                        })
                    },
                    w,
                ),
                Control::RepeatsNow => {
                    ruled(
                        &|w, read, _| {
                            look::value_label(
                                w,
                                parent,
                                Default::default(),
                                BODY,
                                INK,
                                "Cycle limit",
                                move |w| {
                                    format!("Cycle limit: {} identical crossings per Record in 10 seconds", read.settings(w, workspace).max_repeats).into()
                                },
                            )
                        },
                        w,
                    )
                }
                Control::Repeats(n) => ruled(
                    &|w, _, act| {
                        look::button(
                            w,
                            parent,
                            &format!("Pause after {n} repetitions"),
                            move |w| act.change(w, workspace, RuleChange::MaxRepeats(n)),
                        )
                    },
                    w,
                ),
                Control::Area(area, name, pausable) => {
                    let read = rules.clone();
                    let paused = move |w: &mut World| {
                        st.subject(w, workspace)
                            .and_then(|s| evaluation(w, read.as_ref(), workspace, s))
                            .is_some_and(|e| e.areas.iter().any(|a| a.area == area && a.paused))
                    };
                    let now = paused.clone();
                    look::toggle(
                        w,
                        parent,
                        move |w| {
                            format!(
                                "{} {name}",
                                if paused(w) {
                                    look::tr(look::Tr::Resume)
                                } else {
                                    look::tr(look::Tr::Pause)
                                }
                            )
                            .into()
                        },
                        move |w| {
                            let paused = w.untrack(|w| now(w));
                            match (&rules, pausable) {
                                (Some(act), true) => act.change(
                                    w,
                                    workspace,
                                    RuleChange::PauseArea {
                                        area,
                                        paused: !paused,
                                    },
                                ),
                                _ if paused => {
                                    w.resume_area(AreaId::try_from(area).unwrap_or(AreaId::MAX))
                                }
                                _ => {}
                            }
                        },
                    )
                }
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull() -> AreaEntry {
        AreaEntry {
            area: 1,
            name: "Pull".into(),
            pull: Some(Pull {
                force: [3.0, 0.0, 4.0],
                on: true,
                ..Default::default()
            }),
            pausable: true,
            ..Default::default()
        }
    }

    fn forced(force: [f64; 3]) -> AreaEntry {
        AreaEntry {
            pull: Some(Pull {
                force,
                on: true,
                ..Default::default()
            }),
            ..pull()
        }
    }

    #[test]
    fn the_header_reads_as_the_product_writes_it() {
        let e = Evaluation {
            condition: Some(Condition::PhysicsOn),
            size: Some(2.0),
            areas: vec![pull()],
            ..Default::default()
        };
        let h = header(&e);
        assert_eq!(&*h[0], "Inspected Sand", "IR7");
        assert_eq!(&*h[1], "Workspace physics is on.", "IR8");
        assert_eq!(
            &*h[2],
            "Combined force: (3.00, 0.00, 4.00). Size multiplier: 2.00."
        );
        assert_eq!(&*h[3], LIMITS, "IR10");
        let h = header(&Evaluation {
            condition: Some(Condition::PhysicsOn),
            size: Some(1.0),
            areas: vec![pull(), forced([-3.0, 0.0, -3.5])],
            ..Default::default()
        });
        assert_eq!(
            &*h[3],
            "Some forces oppose one another. Pause an Area to isolate its effect."
        );
        let h = header(&Evaluation {
            condition: Some(Condition::PhysicsOn),
            size: Some(1.0),
            areas: vec![forced([2.0e6, 0.0, 0.0])],
            ..Default::default()
        });
        assert_eq!(
            &*h[2],
            "Combined force: (1000000.00, 0.00, 0.00). Size multiplier: 1.00."
        );
        assert_eq!(&*h[3], "Combined force was limited to 1000000.");
    }

    #[test]
    fn a_header_says_only_what_the_evaluation_gives() {
        let plain = AreaEntry {
            area: 1,
            name: "Board".into(),
            ..Default::default()
        };
        let h = header(&Evaluation {
            areas: vec![plain],
            ..Default::default()
        });
        assert_eq!(
            h.iter().map(|l| &**l).collect::<Vec<_>>(),
            vec!["Inspected Sand", LIMITS]
        );
        let h = header(&Evaluation {
            condition: Some(Condition::RulesPaused),
            ..Default::default()
        });
        assert_eq!(&*h[1], Condition::RulesPaused.text());
    }

    #[test]
    fn an_areas_entry_names_what_stops_it() {
        assert_eq!(
            &*pull().lines()[0],
            "Pull: Attract / Simple: eligible. Force (3.00, 0.00, 4.00).",
            "IR11"
        );
        let shielded = AreaEntry {
            motion: Reason::Immune(Some("Shield".into())),
            pull: Some(Pull {
                repel: true,
                newtonian: true,
                force: [0.0; 3],
                on: false,
            }),
            sorting: Some(Sorting {
                horizontal: true,
                reverse: true,
                strength: 1.5,
                slot: None,
            }),
            size: Some((Reason::Paused, 1.0)),
            immunity: Some(("External".into(), true)),
            boundary: Some("Boundary changes switched off.".into()),
            ..pull()
        };
        let l = shielded.lines();
        assert_eq!(
            &*l[0],
            "Pull: Repel / Newtonian: blocked by immunity from Shield. Force (0.00, 0.00, 0.00).",
            "IR12, IR32"
        );
        assert_eq!(
            &*l[1],
            "Attraction/repulsion is switched off; sorting can still act."
        );
        assert_eq!(
            &*l[2],
            "Sorting: horizontal, reversed, strength 1.50, no slot for this Sand."
        );
        assert_eq!(&*l[3], "Size rule: paused; multiplier 1.00.");
        assert_eq!(
            &*l[4],
            "Immunity External; boundary contains this Sand. Other rules above name this Area when it blocks them."
        );
        assert_eq!(&*l[5], "Boundary changes switched off.", "IR14");
        assert_eq!(
            Reason::Immune(None).to_string(),
            "blocked by immunity from removed Area"
        );
    }

    #[test]
    fn dynamics_answer_becomes_the_first_reason_in_the_order_of_its_checks() {
        let line = |influence, inside| InfluenceLine {
            area: 4,
            influence,
            inside,
        };
        let shield = |by: AreaId| Arc::<str>::from(format!("Area {by}"));
        let active = AreaStatus::Active;
        let e = entry(
            &line(Influence::Active, true),
            "Board".into(),
            shield,
            &active,
            false,
        );
        assert_eq!(
            (e.area, e.motion.clone(), e.inside, e.paused),
            (4, Reason::Eligible, Some(true), false)
        );
        assert_eq!(
            e.lines().iter().map(|l| &**l).collect::<Vec<_>>(),
            vec!["Board: eligible.", "Boundary contains this Sand."]
        );
        assert_eq!(
            entry(
                &line(Influence::Exempt, false),
                "Board".into(),
                shield,
                &active,
                false
            )
            .motion,
            Reason::Exempt
        );
        assert_eq!(
            entry(
                &line(Influence::OutOfReach, false),
                "Board".into(),
                shield,
                &active,
                false
            )
            .motion,
            Reason::Reach
        );
        assert_eq!(
            entry(
                &line(Influence::NoMatch, true),
                "Board".into(),
                shield,
                &active,
                false
            )
            .motion,
            Reason::Filter
        );
        assert_eq!(
            entry(
                &line(Influence::Immune { shield: 9 }, true),
                "Board".into(),
                shield,
                &active,
                false
            )
            .motion,
            Reason::Immune(Some("Area 9".into()))
        );
        assert_eq!(
            entry(
                &line(Influence::Inactive, true),
                "Board".into(),
                shield,
                &active,
                false
            )
            .motion,
            Reason::Disabled
        );
        assert_eq!(
            entry(
                &line(Influence::Inactive, true),
                "Board".into(),
                shield,
                &active,
                true
            )
            .motion,
            Reason::Paused
        );
        let cycled = AreaStatus::Paused(PauseReason::Cycle);
        let e = entry(
            &line(Influence::Inactive, true),
            "Board".into(),
            shield,
            &cycled,
            false,
        );
        assert!(
            e.paused && e.motion == Reason::Paused && !e.pausable,
            "resumed through Content"
        );
        assert_eq!(
            &**e.lines().last().unwrap(),
            "Paused: the same boundary change repeated too often within 10 seconds."
        );
        let e = entry(
            &line(Influence::Active, true),
            "Board".into(),
            shield,
            &AreaStatus::Suspended(Conflict::Quantity),
            false,
        );
        assert!(e.paused && e.motion == Reason::Eligible);
        assert_eq!(
            e.stopped.as_deref(),
            Some(
                "Property changes inactive. Overlapping Areas request conflicting Record changes."
            )
        );
    }
}
