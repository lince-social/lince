//! The influence report (IR1–IR36): "Rules affecting a Sand" on the edit panel's General page.
//!
//! For one element, the "Inspected Sand", it explains for each Area of the workspace whether the
//! Area acts on it and why not, and offers the switches that protect Records: pausing the
//! workspace's rules or one Area, and the two limits.
//!
//! The subject is the element selected on the canvas; it stays after the selection is cleared,
//! while it exists (IR3, IR4). The evaluation and the rule settings are not this crate's: the
//! Program gives them through [`Rules`] (`Insight::set_rules`), read only while a report shows
//! and only for its one subject (`05z` §3). Until it does, the section says so. The report is one
//! row per line and per Area, so a row that did not change stays and a control keeps its place and
//! the keyboard focus while the text around it changes (IR16).

use crate::selection::Selection;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub const NO_SUBJECT: &str = "Select a Sand to inspect its evaluated rules.";
pub const WAITING: &str = "Waiting for rule evaluation.";
pub const NOT_AVAILABLE: &str = "Rule evaluation is not available yet.";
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
            Condition::ScreenPinned => "Pinned to the screen: forces, sorting, size and boundary changes are suppressed.",
            Condition::SpacePinned => "Position pinned in space: forces cannot move this Sand; size rules still apply.",
            Condition::GroupPinned => "Another member of this Sand's group is pinned; the group stays fixed.",
            Condition::Held => "This Sand or its group is being edited or placed; ordinary movement is temporarily held.",
            Condition::ChangePending => "A Record change is pending; physics temporarily holds this Sand or its group.",
            Condition::RulesPaused => "Workspace rules are paused: Area effects and boundary changes are stopped.",
            Condition::PhysicsOff => "Workspace physics is off: evaluated forces and sorting do not move this Sand.",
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
            Reason::Immune(name) => return write!(f, "blocked by immunity from {}", name.as_deref().unwrap_or("removed Area")),
            Reason::SameGroup => "Area and Sand belong to the same group",
            Reason::Pinned => "Sand pinned to the screen",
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
    /// It repels (else attracts), by Newton's law (else the simple one).
    pub repel: bool,
    pub newtonian: bool,
    pub motion: Reason,
    pub force: [f64; 3],
    /// Attraction or repulsion is switched on.
    pub attraction: bool,
    pub sorting: Option<Sorting>,
    /// An Area whose scale is not 1: why it does or does not size the subject, and the multiplier.
    pub size: Option<(Reason, f64)>,
    /// Its immunity ("External", "Internal", "All", "Containment", "Isolation") and whether its
    /// boundary contains the subject.
    pub immunity: Option<(Arc<str>, bool)>,
    /// The boundary line of an Area with Record changes (IR14), as the triggers word it.
    pub boundary: Option<Arc<str>>,
    pub paused: bool,
    /// The Area belongs to this canvas's open workspace and may be paused from here (IR21, IR22).
    pub pausable: bool,
}

fn vector(v: [f64; 3]) -> String {
    format!("({:.2}, {:.2}, {:.2})", v[0], v[1], v[2])
}

impl AreaEntry {
    /// The entry's lines (IR11, IR13, IR14): the first names the Area.
    pub fn lines(&self) -> Vec<Arc<str>> {
        let mut out: Vec<Arc<str>> = vec![format!("{}: {} / {}: {}. Force {}.", self.name, if self.repel { "Repel" } else { "Attract" }, if self.newtonian { "Newtonian" } else { "Simple" }, self.motion, vector(self.force)).into()];
        if !self.attraction {
            out.push(Arc::from("Attraction/repulsion is switched off; sorting can still act."));
        }
        if let Some(s) = &self.sorting {
            let slot = s.slot.map_or_else(|| "no slot for this Sand.".to_string(), |slot| format!("slot at {}.", vector(slot)));
            out.push(format!("Sorting: {}{}, strength {:.2}, {slot}", if s.horizontal { "horizontal" } else { "vertical" }, if s.reverse { ", reversed" } else { "" }, s.strength).into());
        }
        if let Some((reason, scale)) = &self.size {
            out.push(format!("Size rule: {reason}; multiplier {scale:.2}.").into());
        }
        if let Some((immunity, inside)) = &self.immunity {
            out.push(format!("Immunity {immunity}; boundary {} this Sand. Other rules above name this Area when it blocks them.", if *inside { "contains" } else { "does not contain" }).into());
        }
        if let Some(boundary) = &self.boundary {
            out.push(boundary.clone());
        }
        out
    }
}

/// The longest force applied (IR9).
pub const FORCE_LIMIT: f64 = 1_000_000.0;

/// The evaluation of one subject (IR7–IR15), plain data.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Evaluation {
    pub condition: Condition,
    /// The size multiplier the Areas give the subject.
    pub size: f64,
    /// Every Area of the subject's workspace, in the order they are evaluated.
    pub areas: Vec<AreaEntry>,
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

/// What the Program gives the report: the evaluation Dynamics makes for one element, and the
/// workspace's rule settings. Both reads are tracked, so the report follows them.
pub trait Rules {
    /// The evaluation of `subject` on `workspace`'s canvas; `None` before its first answer.
    fn evaluation(&self, w: &mut World, workspace: u8, subject: ItemId) -> Option<Rc<Evaluation>>;
    fn settings(&self, w: &mut World, workspace: u8) -> RuleSettings;
    fn change(&self, w: &mut World, workspace: u8, change: RuleChange);
}

/// What the report keeps apart from the panel's rows.
pub struct State {
    scope: ScopeId,
    selection: Rc<Selection>,
    rules: RefCell<Option<Rc<dyn Rules>>>,
    /// Each canvas's subject, by the Stage's workspace: it stays when the selection is cleared.
    subjects: RefCell<HashMap<u8, Signal<Option<ItemId>>>>,
}

impl State {
    pub fn new(scope: ScopeId, selection: Rc<Selection>) -> State {
        State { scope, selection, rules: RefCell::default(), subjects: RefCell::default() }
    }

    pub fn set_rules(&self, rules: Rc<dyn Rules>) {
        *self.rules.borrow_mut() = Some(rules);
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
    for a in &e.areas {
        for (s, f) in sum.iter_mut().zip(a.force) {
            *s += f;
        }
        lengths += length(a.force);
    }
    let raw = length(sum);
    let capped = raw > FORCE_LIMIT;
    let force = if capped { sum.map(|c| c / raw * FORCE_LIMIT) } else { sum };
    let mut out: Vec<Arc<str>> = vec![Arc::from("Inspected Sand"), Arc::from(e.condition.text()), format!("Combined force: {}. Size multiplier: {:.2}.", vector(force), e.size).into()];
    if lengths > 0.0 && raw < 0.5 * lengths {
        out.push(Arc::from("Some forces oppose one another. Pause an Area to isolate its effect."));
    }
    if capped {
        out.push(Arc::from("Combined force was limited to 1000000."));
    }
    out.push(Arc::from(LIMITS));
    out
}

/// What the section shows as text, one row each: (line, small).
fn lines(w: &mut World, st: &State, workspace: u8) -> Vec<(Arc<str>, bool)> {
    let Some(subject) = st.subject(w, workspace) else { return vec![(Arc::from(NO_SUBJECT), false)] };
    let Some(rules) = st.rules.borrow().clone() else {
        let title = w.untrack(|w| w.items.get(&subject).map(|i| i.title.clone()).unwrap_or_default());
        return vec![(format!("Inspected Sand: {}", if title.is_empty() { "Element" } else { &*title }).into(), false), (Arc::from(NOT_AVAILABLE), false)];
    };
    let Some(e) = rules.evaluation(w, workspace, subject) else { return vec![(Arc::from(WAITING), false)] };
    let mut out: Vec<(Arc<str>, bool)> = header(&e).into_iter().map(|l| (l, false)).collect();
    for a in &e.areas {
        out.extend(a.lines().into_iter().enumerate().map(|(i, l)| (l, i > 0)));
    }
    if e.areas.is_empty() {
        out.push((Arc::from(NO_AREAS), false));
    }
    if let Some(error) = &e.settings_error {
        out.push((error.clone(), false));
    }
    out
}

/// A control of the report (IR18–IR21).
#[derive(Clone, Debug, PartialEq)]
enum Control {
    Workspace,
    PendingNow,
    Pending(u32),
    RepeatsNow,
    Repeats(u32),
    Area(u64, Arc<str>),
}

/// Builds the report's text and controls under `section` for `workspace`'s canvas.
pub fn report(w: &mut World, st: &Rc<State>, section: NodeIdx, workspace: u8) {
    let st1 = st.clone();
    let text = look::column(w, section, 2.0);
    look::keyed(w, text, move |w| lines(w, &st1, workspace), |w, parent, (line, small): &(Arc<str>, bool)| look::paragraph(w, parent, if *small { SMALL } else { BODY }, if *small { MUTED } else { INK }, line));
    // The controls, once the Program gives the rules: a control keeps its row while its label
    // changes (IR16).
    let (st1, st2) = (st.clone(), st.clone());
    let controls = look::column(w, section, 4.0);
    look::keyed(
        w,
        controls,
        move |w| {
            let Some(rules) = st1.rules.borrow().clone() else { return Vec::new() };
            let mut out = vec![Control::Workspace, Control::PendingNow];
            out.extend(MAX_PENDING.map(Control::Pending));
            out.push(Control::RepeatsNow);
            out.extend(MAX_REPEATS.map(Control::Repeats));
            if let Some(subject) = st1.subject(w, workspace)
                && let Some(e) = rules.evaluation(w, workspace, subject)
            {
                out.extend(e.areas.iter().filter(|a| a.pausable).map(|a| Control::Area(a.area, a.name.clone())));
            }
            out
        },
        move |w, parent, control: &Control| {
            let Some(rules) = st2.rules.borrow().clone() else { return look::column(w, parent, 0.0) };
            let (read, act, st) = (rules.clone(), rules.clone(), st2.clone());
            match control.clone() {
                Control::Workspace => look::toggle(w, parent, move |w| Arc::from(if read.settings(w, workspace).paused { "Resume workspace rules" } else { "Pause workspace rules" }), move |w| {
                    let paused = w.untrack(|w| act.settings(w, workspace).paused);
                    act.change(w, workspace, RuleChange::PauseWorkspace(!paused));
                }),
                Control::PendingNow => look::value_label(w, parent, Default::default(), BODY, INK, "In-flight Record changes", move |w| format!("In-flight Record changes: {} maximum", read.settings(w, workspace).max_pending).into()),
                Control::Pending(n) => look::button(w, parent, &format!("Allow up to {n} requests"), move |w| act.change(w, workspace, RuleChange::MaxPending(n))),
                Control::RepeatsNow => look::value_label(w, parent, Default::default(), BODY, INK, "Cycle limit", move |w| format!("Cycle limit: {} identical crossings per Record in 10 seconds", read.settings(w, workspace).max_repeats).into()),
                Control::Repeats(n) => look::button(w, parent, &format!("Pause after {n} repetitions"), move |w| act.change(w, workspace, RuleChange::MaxRepeats(n))),
                Control::Area(area, name) => {
                    let paused = move |w: &mut World| st.subject(w, workspace).and_then(|s| read.evaluation(w, workspace, s)).is_some_and(|e| e.areas.iter().any(|a| a.area == area && a.paused));
                    let now = paused.clone();
                    look::toggle(w, parent, move |w| format!("{} {name}", if paused(w) { "Resume" } else { "Pause" }).into(), move |w| {
                        let paused = w.untrack(|w| now(w));
                        act.change(w, workspace, RuleChange::PauseArea { area, paused: !paused });
                    })
                }
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull() -> AreaEntry {
        AreaEntry { area: 1, name: "Pull".into(), force: [3.0, 0.0, 4.0], attraction: true, pausable: true, ..Default::default() }
    }

    #[test]
    fn the_header_reads_as_the_product_writes_it() {
        let e = Evaluation { size: 2.0, areas: vec![pull()], ..Default::default() };
        let h = header(&e);
        assert_eq!(&*h[0], "Inspected Sand", "IR7");
        assert_eq!(&*h[1], "Workspace physics is on.", "IR8");
        assert_eq!(&*h[2], "Combined force: (3.00, 0.00, 4.00). Size multiplier: 2.00.");
        assert_eq!(&*h[3], LIMITS, "IR10");
        // IR9: two forces that nearly cancel, and a sum over the limit.
        let push = AreaEntry { force: [-3.0, 0.0, -3.5], ..pull() };
        let h = header(&Evaluation { size: 1.0, areas: vec![pull(), push], ..Default::default() });
        assert_eq!(&*h[3], "Some forces oppose one another. Pause an Area to isolate its effect.");
        let huge = AreaEntry { force: [2.0e6, 0.0, 0.0], ..pull() };
        let h = header(&Evaluation { size: 1.0, areas: vec![huge], ..Default::default() });
        assert_eq!(&*h[2], "Combined force: (1000000.00, 0.00, 0.00). Size multiplier: 1.00.");
        assert_eq!(&*h[3], "Combined force was limited to 1000000.");
    }

    #[test]
    fn an_areas_entry_names_what_stops_it() {
        assert_eq!(&*pull().lines()[0], "Pull: Attract / Simple: eligible. Force (3.00, 0.00, 4.00).", "IR11");
        let shielded = AreaEntry {
            repel: true,
            newtonian: true,
            motion: Reason::Immune(Some("Shield".into())),
            force: [0.0; 3],
            attraction: false,
            sorting: Some(Sorting { horizontal: true, reverse: true, strength: 1.5, slot: None }),
            size: Some((Reason::Paused, 1.0)),
            immunity: Some(("External".into(), true)),
            boundary: Some("Boundary changes switched off.".into()),
            ..pull()
        };
        let l = shielded.lines();
        assert_eq!(&*l[0], "Pull: Repel / Newtonian: blocked by immunity from Shield. Force (0.00, 0.00, 0.00).", "IR12, IR32");
        assert_eq!(&*l[1], "Attraction/repulsion is switched off; sorting can still act.");
        assert_eq!(&*l[2], "Sorting: horizontal, reversed, strength 1.50, no slot for this Sand.");
        assert_eq!(&*l[3], "Size rule: paused; multiplier 1.00.");
        assert_eq!(&*l[4], "Immunity External; boundary contains this Sand. Other rules above name this Area when it blocks them.");
        assert_eq!(&*l[5], "Boundary changes switched off.", "IR14");
        assert_eq!(Reason::Immune(None).to_string(), "blocked by immunity from removed Area");
    }
}
