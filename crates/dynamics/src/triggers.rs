//! Record triggers as a pure decision (`05z` §6, R40–R43).
//!
//! A world reports one [`RecordMove`] per settled move of a Record: the Areas it left, the ones
//! it entered, and every Area it is inside afterwards (a Record is inside while any of its
//! cards is). [`decide`] turns it into a change request to write through the ordinary edit
//! path, or a reason to write nothing. It reads the state and changes nothing;
//! [`TriggerState::commit`] records what was decided. Nothing here depends on the physics
//! engine (DECISIONS.md D-15).

use lince_wire::{
    AreaId, AreaRules, Change, Conflict, Edge, PauseReason, QuantityOp, RecordKey, Row, Rule,
    TICK_HZ,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The message of a suspension by conflict (`05z` §6).
pub const CONFLICT_MESSAGE: &str =
    "Property changes inactive. Overlapping Areas request conflicting Record changes.";
/// The message of a pause by repeated crossings.
pub const CYCLE_MESSAGE: &str = "Area paused: repeated boundary cycle for this Record. Review the forces and entry/exit changes before resuming.";
/// Names one rule may hold, concepts and people together (R40).
pub const MAX_NAMES: usize = 16;
/// The window of the cycle limit: 10 seconds (R42).
pub const CYCLE_WINDOW_TICKS: u64 = 10 * TICK_HZ as u64;
/// Remembered pairs of Area and Record (`05z` §6).
pub const MEMORY_LIMIT: usize = 4_096;

/// One settled move of one Record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordMove {
    pub tick: u64,
    pub record: RecordKey,
    /// The card whose move caused it.
    pub row: Row,
    /// Sorted.
    pub left: Vec<AreaId>,
    /// Sorted.
    pub entered: Vec<AreaId>,
    /// Every Area the Record is inside after the move, sorted.
    pub inside: Vec<AreaId>,
    /// Settled on the release of a held card.
    pub released: bool,
}

/// Why a rule is not accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuleError {
    TooManyNames(usize),
    AddedAndRemoved(String),
    DivisionByZero,
}

/// R40: at most 16 names in all, never one both added and removed, no division by zero.
pub fn validate_rule(rule: &Rule) -> Result<(), RuleError> {
    let n = rule.assert.len() + rule.retract.len() + rule.assign.len() + rule.unassign.len();
    if n > MAX_NAMES {
        return Err(RuleError::TooManyNames(n));
    }
    for (add, remove) in [
        (&rule.assert, &rule.retract),
        (&rule.assign, &rule.unassign),
    ] {
        if let Some(x) = add.iter().find(|x| remove.contains(x)) {
            return Err(RuleError::AddedAndRemoved(x.clone()));
        }
    }
    if let Some(QuantityOp::Div(d)) = rule.quantity
        && d.is_zero()
    {
        return Err(RuleError::DivisionByZero);
    }
    Ok(())
}

/// What the decision needs to look up.
pub trait RuleBook {
    fn rules(&self, area: AreaId) -> Option<&AreaRules>;
    /// The Record matches the Area's change filter. For a Record leaving: whether it was
    /// eligible while inside (R43).
    fn eligible(&self, area: AreaId, record: RecordKey, edge: Edge) -> bool;
}

/// Workspace settings of the triggers (R42).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriggerSettings {
    /// Applications of the same direction, for one Area and one Record, within the window,
    /// after which the next pauses the Area: 4 by default, 2–16.
    pub cycle_limit: u32,
    /// Rule changes that may wait for the backend: 64 by default, 1–64.
    pub pending_limit: u32,
    /// All rules of the workspace paused.
    pub paused: bool,
    pub window_ticks: u64,
    pub memory_limit: usize,
}

impl Default for TriggerSettings {
    fn default() -> Self {
        TriggerSettings {
            cycle_limit: 4,
            pending_limit: 64,
            paused: false,
            window_ticks: CYCLE_WINDOW_TICKS,
            memory_limit: MEMORY_LIMIT,
        }
    }
}

impl TriggerSettings {
    fn cycle_limit(&self) -> usize {
        self.cycle_limit.clamp(2, 16) as usize
    }

    fn pending_limit(&self) -> usize {
        self.pending_limit.clamp(1, 64) as usize
    }
}

/// The answer for one move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// No rule fires.
    Nothing,
    /// Write this change through the edit path.
    Write(Change),
    /// Nothing is written; every Area involved is suspended with [`CONFLICT_MESSAGE`].
    Suspend {
        areas: Vec<AreaId>,
        conflict: Conflict,
    },
    /// Nothing is written; the Area is paused until the user resumes it.
    Pause { area: AreaId, reason: PauseReason },
    /// A change for this Record is still waiting, or the workspace's limit is reached: settle
    /// this move afterwards (R42, R43).
    Defer,
}

/// What the triggers of one workspace remember.
#[derive(Clone, Debug, Default)]
pub struct TriggerState {
    /// Ticks of the applied crossings per (Area, Record, direction), within the window.
    history: BTreeMap<(AreaId, RecordKey, Edge), VecDeque<u64>>,
    /// Records with a change waiting for the backend, and the rules that made it.
    pending: BTreeMap<RecordKey, Vec<(AreaId, Edge)>>,
    paused: BTreeMap<AreaId, PauseReason>,
    suspended: BTreeMap<AreaId, Conflict>,
    deferred: VecDeque<RecordMove>,
}

fn union_sorted(into: &mut Vec<String>, from: &[String]) {
    for x in from {
        if let Err(i) = into.binary_search(x) {
            into.insert(i, x.clone());
        }
    }
}

fn first_common(a: &[String], b: &[String]) -> Option<String> {
    a.iter().find(|x| b.contains(x)).cloned()
}

fn other(e: Edge) -> Edge {
    match e {
        Edge::Enter => Edge::Exit,
        Edge::Exit => Edge::Enter,
    }
}

/// The decision for one move of one Record (R41–R43). Pure: reads `state`, changes nothing.
pub fn decide(
    state: &TriggerState,
    mv: &RecordMove,
    book: &dyn RuleBook,
    settings: &TriggerSettings,
) -> Decision {
    if settings.paused {
        return Decision::Nothing;
    }
    let rec = mv.record;
    let usable = |a: AreaId| -> Option<&AreaRules> {
        let r = book.rules(a)?;
        (r.enabled && !state.paused.contains_key(&a) && !state.suspended.contains_key(&a))
            .then_some(r)
    };
    let mut fired: Vec<(AreaId, Edge, &Rule)> = Vec::new();
    for &a in &mv.left {
        if let Some(rule) = usable(a).and_then(|r| r.leaving.as_ref())
            && book.eligible(a, rec, Edge::Exit)
        {
            fired.push((a, Edge::Exit, rule));
        }
    }
    for &a in &mv.entered {
        if let Some(rule) = usable(a).and_then(|r| r.entry.as_ref())
            && book.eligible(a, rec, Edge::Enter)
        {
            fired.push((a, Edge::Enter, rule));
        }
    }
    if fired.is_empty() {
        return Decision::Nothing;
    }
    if state.pending.contains_key(&rec) || state.pending.len() >= settings.pending_limit() {
        return Decision::Defer;
    }
    for &(a, edge, _) in &fired {
        let key = (a, rec, edge);
        let recent = state.history.get(&key).map_or(0, |q| {
            q.iter()
                .filter(|&&t| t + settings.window_ticks > mv.tick)
                .count()
        });
        if recent >= settings.cycle_limit() {
            return Decision::Pause {
                area: a,
                reason: PauseReason::Cycle,
            };
        }
        let known =
            state.history.contains_key(&key) || state.history.contains_key(&(a, rec, other(edge)));
        if !known && pairs(state) >= settings.memory_limit {
            return Decision::Pause {
                area: a,
                reason: PauseReason::Memory,
            };
        }
    }
    let entry_sets_quantity = fired
        .iter()
        .any(|f| f.1 == Edge::Enter && f.2.quantity.is_some());
    let mut change = Change {
        record: rec,
        quantity: None,
        assert: Vec::new(),
        retract: Vec::new(),
        assign: Vec::new(),
        unassign: Vec::new(),
        fired: Vec::new(),
    };
    let mut involved: Vec<AreaId> = fired.iter().map(|f| f.0).collect();
    let mut conflict = None;
    for &(a, edge, rule) in &fired {
        change.fired.push((a, edge));
        if let Some(q) = rule.quantity
            && !(edge == Edge::Exit && entry_sets_quantity)
        {
            match change.quantity {
                None => change.quantity = Some(q),
                Some(prev) if prev == q => {}
                Some(_) => conflict = conflict.or(Some(Conflict::Quantity)),
            }
        }
        union_sorted(&mut change.assert, &rule.assert);
        union_sorted(&mut change.retract, &rule.retract);
        union_sorted(&mut change.assign, &rule.assign);
        union_sorted(&mut change.unassign, &rule.unassign);
    }
    if conflict.is_none() {
        conflict = first_common(&change.assert, &change.retract)
            .map(Conflict::Concept)
            .or_else(|| first_common(&change.assign, &change.unassign).map(Conflict::Person));
    }
    if conflict.is_none() {
        for &a in &mv.inside {
            if mv.entered.binary_search(&a).is_ok() {
                continue;
            }
            let Some(entry) = usable(a).and_then(|r| r.entry.as_ref()) else {
                continue;
            };
            if !book.eligible(a, rec, Edge::Enter) {
                continue;
            }
            let quantity =
                matches!((change.quantity, entry.quantity), (Some(x), Some(y)) if x != y);
            let names = first_common(&change.assert, &entry.retract).is_some()
                || first_common(&change.retract, &entry.assert).is_some()
                || first_common(&change.assign, &entry.unassign).is_some()
                || first_common(&change.unassign, &entry.assign).is_some();
            if quantity || names {
                involved.push(a);
                conflict = Some(Conflict::StillInside(a));
                break;
            }
        }
    }
    if let Some(conflict) = conflict {
        involved.sort_unstable();
        involved.dedup();
        return Decision::Suspend {
            areas: involved,
            conflict,
        };
    }
    Decision::Write(change)
}

fn pairs(state: &TriggerState) -> usize {
    let mut n = 0;
    let mut last: Option<(AreaId, RecordKey)> = None;
    for &(a, r, _) in state.history.keys() {
        if last != Some((a, r)) {
            n += 1;
            last = Some((a, r));
        }
    }
    n
}

impl TriggerState {
    /// Records a decision taken for `mv`.
    pub fn commit(&mut self, mv: &RecordMove, decision: &Decision, settings: &TriggerSettings) {
        self.history.retain(|_, q| {
            while q
                .front()
                .is_some_and(|&t| t + settings.window_ticks <= mv.tick)
            {
                q.pop_front();
            }
            !q.is_empty()
        });
        match decision {
            Decision::Nothing => {}
            Decision::Write(change) => {
                for &(a, edge) in &change.fired {
                    self.history
                        .entry((a, change.record, edge))
                        .or_default()
                        .push_back(mv.tick);
                }
                self.pending.insert(change.record, change.fired.clone());
            }
            Decision::Suspend { areas, conflict } => {
                for &a in areas {
                    self.suspended.insert(a, conflict.clone());
                }
            }
            Decision::Pause { area, reason } => {
                self.paused.insert(*area, *reason);
            }
            Decision::Defer => self.deferred.push_back(mv.clone()),
        }
    }

    /// The backend answered for a Record's change. A refusal suspends the Areas whose rules made
    /// it (R22); the card's value returns on Content's side. Returns those Areas.
    pub fn completed(&mut self, record: RecordKey, accepted: bool) -> Vec<AreaId> {
        let fired = self.pending.remove(&record).unwrap_or_default();
        if accepted {
            return Vec::new();
        }
        let mut areas: Vec<AreaId> = fired.iter().map(|f| f.0).collect();
        areas.sort_unstable();
        areas.dedup();
        for &a in &areas {
            self.suspended.insert(a, Conflict::Refused);
        }
        areas
    }

    /// Moves that were deferred and may now be decided, in order.
    pub fn take_ready(&mut self, settings: &TriggerSettings) -> Vec<RecordMove> {
        let mut ready = Vec::new();
        let mut keep = VecDeque::new();
        let mut taken: BTreeSet<RecordKey> = BTreeSet::new();
        while let Some(mv) = self.deferred.pop_front() {
            let free = !self.pending.contains_key(&mv.record)
                && !taken.contains(&mv.record)
                && self.pending.len() + taken.len() < settings.pending_limit();
            if free {
                taken.insert(mv.record);
                ready.push(mv);
            } else {
                keep.push_back(mv);
            }
        }
        self.deferred = keep;
        ready
    }

    /// The user resumes a paused or suspended Area.
    pub fn resume(&mut self, area: AreaId) {
        self.paused.remove(&area);
        self.suspended.remove(&area);
        self.history.retain(|k, _| k.0 != area);
    }

    pub fn paused(&self, area: AreaId) -> Option<PauseReason> {
        self.paused.get(&area).copied()
    }

    pub fn suspended(&self, area: AreaId) -> Option<&Conflict> {
        self.suspended.get(&area)
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    pub fn deferred(&self) -> usize {
        self.deferred.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::Decimal;
    use std::collections::HashMap;

    struct Book {
        rules: HashMap<AreaId, AreaRules>,
        ineligible: Vec<(AreaId, RecordKey)>,
    }

    impl RuleBook for Book {
        fn rules(&self, area: AreaId) -> Option<&AreaRules> {
            self.rules.get(&area)
        }
        fn eligible(&self, area: AreaId, record: RecordKey, _edge: Edge) -> bool {
            !self.ineligible.contains(&(area, record))
        }
    }

    fn rule(q: Option<QuantityOp>, assert: &[&str], retract: &[&str]) -> Rule {
        Rule {
            quantity: q,
            assert: assert.iter().map(|s| s.to_string()).collect(),
            retract: retract.iter().map(|s| s.to_string()).collect(),
            ..Rule::default()
        }
    }

    fn set(v: i64) -> Option<QuantityOp> {
        Some(QuantityOp::Set(Decimal::int(v)))
    }

    fn rules(entry: Option<Rule>, leaving: Option<Rule>) -> AreaRules {
        AreaRules {
            entry,
            leaving,
            enabled: true,
            filter: None,
        }
    }

    /// The Kanban of `05z` §6: "Todo" (1) sets 0 and retracts "todo" on leaving; "Review" (2)
    /// sets −4 and asserts "review" on entry.
    fn kanban() -> Book {
        let mut r = HashMap::new();
        r.insert(
            1,
            rules(
                Some(rule(set(1), &["todo"], &[])),
                Some(rule(set(0), &[], &["todo"])),
            ),
        );
        r.insert(2, rules(Some(rule(set(-4), &["review"], &[])), None));
        Book {
            rules: r,
            ineligible: Vec::new(),
        }
    }

    fn mv(
        record: RecordKey,
        tick: u64,
        left: &[AreaId],
        entered: &[AreaId],
        inside: &[AreaId],
    ) -> RecordMove {
        RecordMove {
            tick,
            record,
            row: 1,
            left: left.to_vec(),
            entered: entered.to_vec(),
            inside: inside.to_vec(),
            released: true,
        }
    }

    #[test]
    fn a_kanban_move_is_one_change_and_the_value_entered_wins() {
        let d = decide(
            &TriggerState::default(),
            &mv(7, 100, &[1], &[2], &[2]),
            &kanban(),
            &TriggerSettings::default(),
        );
        let Decision::Write(c) = d else {
            panic!("{d:?}")
        };
        assert_eq!(
            c.quantity,
            set(-4),
            "the column left sets 0, the column entered sets −4: −4 wins"
        );
        assert_eq!(c.retract, vec!["todo".to_string()]);
        assert_eq!(c.assert, vec!["review".to_string()]);
        assert_eq!(c.fired, vec![(1, Edge::Exit), (2, Edge::Enter)]);
    }

    #[test]
    fn a_change_that_contradicts_itself_suspends_every_area_involved() {
        let mut book = kanban();
        book.rules
            .insert(3, rules(Some(rule(None, &[], &["review"])), None));
        let d = decide(
            &TriggerState::default(),
            &mv(7, 100, &[1], &[2, 3], &[2, 3]),
            &book,
            &TriggerSettings::default(),
        );
        assert_eq!(
            d,
            Decision::Suspend {
                areas: vec![1, 2, 3],
                conflict: Conflict::Concept("review".into())
            }
        );
        book.rules
            .insert(3, rules(Some(rule(set(9), &[], &[])), None));
        let d = decide(
            &TriggerState::default(),
            &mv(7, 100, &[], &[2, 3], &[2, 3]),
            &book,
            &TriggerSettings::default(),
        );
        assert!(
            matches!(
                d,
                Decision::Suspend {
                    conflict: Conflict::Quantity,
                    ..
                }
            ),
            "{d:?}"
        );
        book.rules
            .insert(3, rules(Some(rule(set(-4), &[], &[])), None));
        assert!(
            matches!(
                decide(
                    &TriggerState::default(),
                    &mv(7, 100, &[], &[2, 3], &[2, 3]),
                    &book,
                    &TriggerSettings::default()
                ),
                Decision::Write(_)
            ),
            "the same quantity twice agrees"
        );
    }

    #[test]
    fn a_change_against_an_area_still_containing_the_record_suspends() {
        let mut book = kanban();
        book.rules
            .insert(5, rules(Some(rule(None, &["todo"], &[])), None));
        let d = decide(
            &TriggerState::default(),
            &mv(7, 100, &[1], &[2], &[2, 5]),
            &book,
            &TriggerSettings::default(),
        );
        assert_eq!(
            d,
            Decision::Suspend {
                areas: vec![1, 2, 5],
                conflict: Conflict::StillInside(5)
            }
        );
    }

    #[test]
    fn repeated_crossings_pause_the_area_until_resumed() {
        let book = kanban();
        let settings = TriggerSettings::default();
        let mut s = TriggerState::default();
        for k in 0..4u64 {
            let m = mv(7, 100 + k * 120, &[], &[2], &[2]);
            let d = decide(&s, &m, &book, &settings);
            assert!(matches!(d, Decision::Write(_)), "crossing {k}: {d:?}");
            s.commit(&m, &d, &settings);
            s.completed(7, true);
        }
        let m = mv(7, 100 + 4 * 120, &[], &[2], &[2]);
        let d = decide(&s, &m, &book, &settings);
        assert_eq!(
            d,
            Decision::Pause {
                area: 2,
                reason: PauseReason::Cycle
            }
        );
        s.commit(&m, &d, &settings);
        assert_eq!(s.paused(2), Some(PauseReason::Cycle));
        assert_eq!(
            decide(&s, &mv(7, 100_000, &[], &[2], &[2]), &book, &settings),
            Decision::Nothing,
            "paused until resumed"
        );
        s.resume(2);
        assert!(matches!(
            decide(&s, &mv(7, 100_000, &[], &[2], &[2]), &book, &settings),
            Decision::Write(_)
        ));
        let mut s = TriggerState::default();
        for k in 0..10u64 {
            let m = mv(8, k * 1_300, &[], &[2], &[2]);
            let d = decide(&s, &m, &book, &settings);
            assert!(matches!(d, Decision::Write(_)), "{k}: {d:?}");
            s.commit(&m, &d, &settings);
            s.completed(8, true);
        }
    }

    #[test]
    fn a_record_with_a_waiting_change_settles_its_next_crossing_afterwards() {
        let book = kanban();
        let settings = TriggerSettings::default();
        let mut s = TriggerState::default();
        let first = mv(7, 10, &[1], &[2], &[2]);
        let d = decide(&s, &first, &book, &settings);
        s.commit(&first, &d, &settings);
        let second = mv(7, 20, &[2], &[1], &[1]);
        let d2 = decide(&s, &second, &book, &settings);
        assert_eq!(d2, Decision::Defer);
        s.commit(&second, &d2, &settings);
        assert!(s.take_ready(&settings).is_empty(), "still waiting");
        assert!(s.completed(7, true).is_empty());
        assert_eq!(s.take_ready(&settings), vec![second]);
    }

    #[test]
    fn the_workspace_limit_of_waiting_changes() {
        let book = kanban();
        let settings = TriggerSettings {
            pending_limit: 2,
            ..TriggerSettings::default()
        };
        let mut s = TriggerState::default();
        for rec in 0..2 {
            let m = mv(rec, 1, &[], &[2], &[2]);
            let d = decide(&s, &m, &book, &settings);
            s.commit(&m, &d, &settings);
        }
        assert_eq!(
            decide(&s, &mv(9, 1, &[], &[2], &[2]), &book, &settings),
            Decision::Defer
        );
    }

    #[test]
    fn eligibility_enabled_rules_and_paused_workspace() {
        let mut book = kanban();
        book.ineligible.push((2, 7));
        let settings = TriggerSettings::default();
        let Decision::Write(c) = decide(
            &TriggerState::default(),
            &mv(7, 1, &[1], &[2], &[2]),
            &book,
            &settings,
        ) else {
            panic!()
        };
        assert_eq!(
            c.quantity,
            set(0),
            "not matching the change filter: only the leaving rule"
        );
        assert_eq!(c.fired, vec![(1, Edge::Exit)]);
        book.rules.get_mut(&1).unwrap().enabled = false;
        assert_eq!(
            decide(
                &TriggerState::default(),
                &mv(7, 1, &[1], &[2], &[2]),
                &book,
                &settings
            ),
            Decision::Nothing
        );
        let paused = TriggerSettings {
            paused: true,
            ..settings
        };
        assert_eq!(
            decide(
                &TriggerState::default(),
                &mv(8, 1, &[], &[2], &[2]),
                &kanban(),
                &paused
            ),
            Decision::Nothing
        );
    }

    #[test]
    fn a_refusal_suspends_the_areas_whose_rules_made_the_change() {
        let book = kanban();
        let settings = TriggerSettings::default();
        let mut s = TriggerState::default();
        let m = mv(7, 1, &[1], &[2], &[2]);
        let d = decide(&s, &m, &book, &settings);
        s.commit(&m, &d, &settings);
        assert_eq!(s.completed(7, false), vec![1, 2]);
        assert_eq!(s.suspended(1), Some(&Conflict::Refused));
        assert_eq!(
            decide(&s, &mv(7, 2, &[1], &[2], &[2]), &book, &settings),
            Decision::Nothing
        );
    }

    #[test]
    fn rule_validation() {
        assert_eq!(
            validate_rule(&rule(Some(QuantityOp::Div(Decimal::int(0))), &[], &[])),
            Err(RuleError::DivisionByZero)
        );
        assert_eq!(
            validate_rule(&rule(None, &["a"], &["a"])),
            Err(RuleError::AddedAndRemoved("a".into()))
        );
        let many: Vec<String> = (0..17).map(|i| i.to_string()).collect();
        assert_eq!(
            validate_rule(&Rule {
                assert: many,
                ..Rule::default()
            }),
            Err(RuleError::TooManyNames(17))
        );
        assert!(validate_rule(&rule(set(1), &["a"], &["b"])).is_ok());
    }

    #[test]
    fn the_memory_of_pairs_is_bounded() {
        let book = kanban();
        let settings = TriggerSettings {
            memory_limit: 3,
            ..TriggerSettings::default()
        };
        let mut s = TriggerState::default();
        for rec in 0..3 {
            let m = mv(rec, 1, &[], &[2], &[2]);
            let d = decide(&s, &m, &book, &settings);
            s.commit(&m, &d, &settings);
            s.completed(rec, true);
        }
        assert_eq!(
            decide(&s, &mv(99, 2, &[], &[2], &[2]), &book, &settings),
            Decision::Pause {
                area: 2,
                reason: PauseReason::Memory
            }
        );
    }
}
