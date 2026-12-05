//! The delay preview (13.T02, 13.M02): a scenario's consequences beside the accepted plan.
//!
//! The evaluator gets the scenario, which reads the base through its snapshot, and a
//! [`Proposals`] sink; it writes nothing else. It sweeps the plan without the scenario's changes
//! and with them, nominally and at the two corners of the declared ranges (D13.9: the earliest
//! and the latest outcomes, about twice the work, no probabilities). The nominal scenario resumes
//! from the base's timelines, so only the events after the change, on the stocks it reaches, are
//! swept again (D13.5). Orders are scheduled through their pick and transport with the plan's
//! calendar (D13.8); the pegging graph names the reason chain and the first limiting input
//! (D13.6); the cost of the delay is the line's idle cost and the orders' late penalties, beside
//! the dates (D13.10). A missing or withheld input makes its result incomplete and says so,
//! without showing what is withheld.

use std::collections::{BTreeMap, VecDeque};

use super::plan::{Corner, Days, EventId, KeyId, Meaning, Node, Plan, Proposals, Scenario, What};
use super::quantity::{Q, money};
use super::sweep::{self, Pick, Resume, Timeline};

/// One sweep of every stock of a plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub timelines: Vec<Timeline>,
}

/// What a stock draws per working day at `corner`: its own consumption and its line's input.
fn draw_of(plan: &Plan, key: KeyId, corner: Corner) -> Option<Q> {
    let mut draw = corner.draw(plan.stocks.get(key)?.draw);
    for l in plan.lines.iter().filter(|l| l.input == key) {
        draw = draw.plus(l.output_per_day.over(corner.yields(l.yields))?)?;
    }
    Some(draw)
}

/// When receipt `event` arrives, in working time, `late` calendar days after its day.
fn arrives(plan: &Plan, event: EventId, late: u32) -> Option<Q> {
    let day = plan.events.get(event)?.day;
    plan.calendar.starts(day.checked_add(late)?)
}

/// A stock's receipts with `delays` at `corner`, by working time then event.
fn receipts_of(
    plan: &Plan,
    key: KeyId,
    delays: &BTreeMap<EventId, Days>,
    corner: Corner,
) -> Option<Vec<(Q, Q, EventId)>> {
    let mut out = Vec::new();
    for (id, e) in plan.events.iter().enumerate() {
        if let (true, What::Receipt { quantity, .. }) = (e.key == key, &e.what) {
            let late = delays.get(&id).map_or(0, |d| d.at(corner));
            out.push((arrives(plan, id, late)?, *quantity, id));
        }
    }
    out.sort_by_key(|r| (r.0, r.2));
    Some(out)
}

/// A line output's orders, by the time they may leave then event.
fn picks_of(plan: &Plan, key: KeyId) -> Option<Vec<Pick>> {
    let mut out = Vec::new();
    for (event, e) in plan.events.iter().enumerate() {
        if let (true, What::Order { quantity, .. }) = (e.key == key, &e.what) {
            out.push(Pick {
                event,
                ships: plan.calendar.starts(e.day)?,
                quantity: *quantity,
            });
        }
    }
    out.sort_by_key(|p| (p.ships, p.event));
    Some(out)
}

/// A timeline kept from an earlier sweep: none of its events swept again.
fn kept(t: &Timeline) -> Timeline {
    Timeline {
        points: t.points.clone(),
        swept: 0,
    }
}

/// Sweeps every stock of `plan` with `delays` at `corner`. Given `base`, a sweep of the same plan
/// at the same corner without these delays, each stock resumes where it first differs from
/// `base`, and a stock nothing changed keeps its timeline.
pub fn run(
    plan: &Plan,
    delays: &BTreeMap<EventId, Days>,
    corner: Corner,
    base: Option<&Run>,
) -> Option<Run> {
    let mut timelines: Vec<Option<Timeline>> = vec![None; plan.stocks.len()];
    for (key, stock) in plan.stocks.iter().enumerate() {
        if plan.lines.iter().any(|l| l.output == key) {
            continue;
        }
        let receipts = receipts_of(plan, key, delays, corner)?;
        let draw = draw_of(plan, key, corner)?;
        let resume = match base {
            None => None,
            Some(b) => {
                let earlier = base_earlier(plan, key, delays, corner)?;
                let base_line = b.timelines.get(key)?;
                match earlier {
                    None => {
                        timelines[key] = Some(kept(base_line));
                        continue;
                    }
                    Some(at) => Some(Resume {
                        base: base_line,
                        at,
                    }),
                }
            }
        };
        timelines[key] = Some(sweep::drawn(stock.opening, draw, &receipts, resume)?);
    }
    for line in &plan.lines {
        let key = line.output;
        let opening = plan.stocks.get(key)?.opening;
        let idle = sweep::idle(timelines.get(line.input)?.as_ref()?);
        let picks = picks_of(plan, key)?;
        let resume = match base {
            None => None,
            Some(b) => {
                let base_idle = sweep::idle(b.timelines.get(line.input)?);
                let base_line = b.timelines.get(key)?;
                match sweep::first_difference(&base_idle, &idle) {
                    None => {
                        timelines[key] = Some(kept(base_line));
                        continue;
                    }
                    Some(at) => Some(Resume {
                        base: base_line,
                        at,
                    }),
                }
            }
        };
        timelines[key] = Some(sweep::made(
            opening,
            line.output_per_day,
            &idle,
            &picks,
            resume,
        )?);
    }
    Some(Run {
        timelines: timelines.into_iter().collect::<Option<Vec<_>>>()?,
    })
}

/// The earliest old or new time of a receipt of stock `key` that `delays` move: where its
/// sweep resumes. `Some(None)`: nothing of this stock moves.
fn base_earlier(
    plan: &Plan,
    key: KeyId,
    delays: &BTreeMap<EventId, Days>,
    corner: Corner,
) -> Option<Option<Q>> {
    let mut earliest: Option<Q> = None;
    for (&id, d) in delays {
        if plan.events.get(id)?.key != key {
            continue;
        }
        let at = arrives(plan, id, 0)?.min(arrives(plan, id, d.at(corner))?);
        earliest = Some(earliest.map_or(at, |e| e.min(at)));
    }
    Some(earliest)
}

/// An activity of an order's chain (D13.8): it starts once released and once the activities it
/// follows finish; `days` working days long, `None` when not declared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub name: String,
    pub days: Option<u32>,
    pub after: Vec<usize>,
    pub release: Q,
}

/// An activity's earliest start and finish and its slack against the due date, in working time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub start: Q,
    pub finish: Q,
    pub slack: Q,
}

/// The critical-path passes over `acts` (each follows only earlier ones): forward for the
/// earliest starts, backward from `due` for the latest; slack is their difference. Refused,
/// naming it, when an activity has no declared duration.
pub fn schedule(acts: &[Activity], due: Q) -> Result<Vec<Slot>, String> {
    let overflow = || "the schedule overflows".to_string();
    let mut days = Vec::with_capacity(acts.len());
    let mut start: Vec<Q> = Vec::with_capacity(acts.len());
    let mut finish: Vec<Q> = Vec::with_capacity(acts.len());
    for (i, a) in acts.iter().enumerate() {
        let d = a
            .days
            .ok_or_else(|| format!("{} has no declared duration", a.name))?;
        let mut s = a.release;
        for &j in &a.after {
            let before = *finish
                .get(j)
                .filter(|_| j < i)
                .ok_or("an activity follows a later one")?;
            s = s.max(before);
        }
        let d = Q::int(i128::from(d));
        days.push(d);
        start.push(s);
        finish.push(s.plus(d).ok_or_else(overflow)?);
    }
    let mut latest = vec![due; acts.len()];
    for i in (0..acts.len()).rev() {
        let latest_start = latest[i].minus(days[i]).ok_or_else(overflow)?;
        for &j in &acts[i].after {
            latest[j] = latest[j].min(latest_start);
        }
    }
    (0..acts.len())
        .map(|i| {
            let slack = latest[i]
                .minus(days[i])
                .and_then(|ls| ls.minus(start[i]))
                .ok_or_else(overflow)?;
            Ok(Slot {
                start: start[i],
                finish: finish[i],
                slack,
            })
        })
        .collect()
}

/// An order as a run leaves it: when it was picked, and its transport's slot or why it has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub picked: Option<Q>,
    pub arrival: Result<Slot, String>,
}

impl Outcome {
    /// Working days late at the customer.
    pub fn late(&self) -> Result<Q, String> {
        let slot = self.arrival.as_ref().map_err(String::clone)?;
        if slot.slack < Q::ZERO {
            Q::ZERO
                .minus(slot.slack)
                .ok_or_else(|| "overflow".to_string())
        } else {
            Ok(Q::ZERO)
        }
    }
}

/// Order `event` in `run`.
pub fn outcome(plan: &Plan, run: &Run, event: EventId) -> Option<Outcome> {
    let e = plan.events.get(event)?;
    let What::Order {
        to, transport, due, ..
    } = &e.what
    else {
        return None;
    };
    let picked = run.timelines.get(e.key)?.picked(event);
    let due = plan.calendar.starts(*due)?;
    let arrival = match picked {
        None => Err("not made within the plan".to_string()),
        Some(p) => {
            let acts = [
                Activity {
                    name: format!("Pick for {to}"),
                    days: Some(0),
                    after: Vec::new(),
                    release: p,
                },
                Activity {
                    name: format!("Transport to {to}"),
                    days: *transport,
                    after: vec![0],
                    release: Q::ZERO,
                },
            ];
            schedule(&acts, due).and_then(|slots| {
                slots
                    .last()
                    .copied()
                    .ok_or_else(|| "nothing scheduled".to_string())
            })
        }
    };
    Some(Outcome { picked, arrival })
}

/// The working days a line stands idle before the horizon.
fn idle_within(idle: &[(Q, Option<Q>)], horizon: Q) -> Option<Q> {
    let mut total = Q::ZERO;
    for &(a, b) in idle {
        if a < horizon {
            let end = b.map_or(horizon, |b| b.min(horizon));
            total = total.plus(end.minus(a)?)?;
        }
    }
    Some(total)
}

/// What the scenario costs against the base: the lines' idle days before the horizon at their
/// idle cost, and each order's extra lateness at its penalty, in minor currency units; and the
/// parts that cannot be priced, and why.
pub fn cost(plan: &Plan, base: &Run, scenario: &Run) -> Option<(Q, Vec<String>)> {
    let horizon = Q::int(i128::from(plan.horizon));
    let mut cents = Q::ZERO;
    let mut incomplete = Vec::new();
    for line in &plan.lines {
        let days = |r: &Run| {
            r.timelines
                .get(line.input)
                .and_then(|t| idle_within(&sweep::idle(t), horizon))
        };
        let extra = days(scenario)?.minus(days(base)?)?;
        match line.idle_cost {
            Some(c) => cents = cents.plus(extra.times(c)?)?,
            None if extra != Q::ZERO => {
                incomplete.push(format!("{}'s idle cost is not declared", line.name));
            }
            None => {}
        }
    }
    for (id, e) in plan.events.iter().enumerate() {
        let What::Order { penalty, .. } = &e.what else {
            continue;
        };
        let (was, now) = (outcome(plan, base, id)?, outcome(plan, scenario, id)?);
        match (was.late(), now.late()) {
            (Ok(was), Ok(now)) => {
                let extra = now.minus(was)?;
                match penalty {
                    Some(p) => cents = cents.plus(extra.times(*p)?)?,
                    None if extra != Q::ZERO => {
                        incomplete.push(format!("{}'s late penalty is not declared", e.name));
                    }
                    None => {}
                }
            }
            (Err(why), _) | (_, Err(why)) => {
                incomplete.push(format!("{} lateness unknown: {why}", e.name));
            }
        }
    }
    Some((cents, incomplete))
}

/// Every node the change at `from` reaches along relations that supply or consume, with the
/// node it was reached from (D13.6). A relation that merely relates propagates nothing.
pub fn reached(plan: &Plan, from: Node) -> BTreeMap<Node, Option<Node>> {
    let mut seen = BTreeMap::from([(from, None)]);
    let mut queue = VecDeque::from([from]);
    while let Some(n) = queue.pop_front() {
        for r in plan
            .relations
            .iter()
            .filter(|r| r.from == n && r.meaning != Meaning::Relates)
        {
            if !seen.contains_key(&r.to) {
                seen.insert(r.to, Some(n));
                queue.push_back(r.to);
            }
        }
    }
    seen
}

/// The chain from `to` back to the change it was reached from.
fn chain(seen: &BTreeMap<Node, Option<Node>>, to: Node) -> Vec<Node> {
    let mut out = vec![to];
    let mut at = to;
    while let Some(Some(back)) = seen.get(&at) {
        if out.contains(back) {
            break;
        }
        out.push(*back);
        at = *back;
    }
    out
}

/// "ships Tue 15 Dec, arrives Thu 17 Dec[, 2.00 working days late]".
fn said(plan: &Plan, o: &Outcome) -> String {
    let when = |t: Q| plan.calendar.when(t);
    match (&o.arrival, o.picked) {
        (Ok(slot), _) => {
            let late = match o.late() {
                Ok(l) if l.is_positive() => format!(", {} working days late", l.fixed(2)),
                _ => String::new(),
            };
            format!(
                "ships {}, arrives {}{late}",
                when(slot.start),
                when(slot.finish)
            )
        }
        (Err(why), Some(p)) => format!("ships {}, arrival unknown: {why}", when(p)),
        (Err(why), None) => why.clone(),
    }
}

/// "on time", "5.15 working days late" or "unknown".
fn lateness(o: &Outcome) -> String {
    match o.late() {
        Ok(l) if l.is_positive() => format!("{} working days late", l.fixed(2)),
        Ok(_) => "on time".to_string(),
        Err(_) => "unknown".to_string(),
    }
}

/// A stock before the horizon: "never short, 10 t on Tue 29 Dec" or "out Mon 14 Dec, 2.00
/// working days at zero, 30 t on Tue 29 Dec".
fn state(plan: &Plan, key: KeyId, t: &Timeline) -> Option<String> {
    let horizon = Q::int(i128::from(plan.horizon));
    let unit = plan.stocks.get(key)?.unit;
    let end = format!(
        "{} on {}",
        unit.show(t.at(horizon)?),
        plan.calendar.when(horizon)
    );
    Some(match t.first_out(horizon) {
        None => format!("never short, {end}"),
        Some(out) => format!(
            "out {}, {} working days at zero, {end}",
            plan.calendar.when(out),
            idle_within(&sweep::idle(t), horizon)?.fixed(2)
        ),
    })
}

/// The status line and the lines of the preview of `scenario`. What it proposes goes to
/// `proposals`; nothing else is written.
pub fn evaluate(scenario: &Scenario, proposals: &mut Proposals) -> Option<(String, Vec<String>)> {
    let plan = scenario.base().plan();
    let delays = scenario.delays();
    let none = BTreeMap::new();
    let base = run(plan, &none, Corner::Nominal, None)?;
    let nominal = run(plan, delays, Corner::Nominal, Some(&base))?;
    let corners = [Corner::Earliest, Corner::Latest]
        .into_iter()
        .map(|c| Some((run(plan, &none, c, None)?, run(plan, delays, c, None)?)))
        .collect::<Option<Vec<_>>>()?;
    let horizon = Q::int(i128::from(plan.horizon));
    let mut lines = Vec::new();
    let mut reach: BTreeMap<Node, Option<Node>> = BTreeMap::new();
    let mut changed = Vec::new();

    for (&id, days) in delays {
        let e = plan.events.get(id)?;
        let What::Receipt { quantity, from } = &e.what else {
            continue;
        };
        let stock = plan.stocks.get(e.key)?;
        lines.push(format!(
            "Scenario · {} from {from} ({} {}) · {} days late: {} instead of {} · declared {} to \
             {} days",
            e.name,
            stock.unit.show(*quantity),
            stock.resource,
            days.nominal,
            plan.calendar.date(e.day.checked_add(days.nominal)?),
            plan.calendar.date(e.day),
            days.low,
            days.high
        ));
        proposals.propose(format!("Expedite {} from {from}", e.name));
        for (n, back) in reached(plan, Node::Event(id)) {
            reach.entry(n).or_insert(back);
        }
        changed.push(Node::Event(id));
    }
    // The summary (limit, cost, swept) is shown right after this head, the detail after it.
    let detail_from = lines.len();

    // Stocks: the plan beside the scenario.
    for (key, stock) in plan.stocks.iter().enumerate() {
        if reach.contains_key(&Node::Stock(key)) {
            lines.push(format!(
                "{} · plan: {} · scenario: {}",
                stock.name(),
                state(plan, key, base.timelines.get(key)?)?,
                state(plan, key, nominal.timelines.get(key)?)?
            ));
        } else {
            lines.push(format!(
                "{} · untouched: no supplying or consuming relation reaches it from the change",
                stock.name()
            ));
        }
    }

    // Orders: dates and lateness, with the earliest and latest outcomes.
    let mut later = 0usize;
    for (id, e) in plan.events.iter().enumerate() {
        let What::Order { quantity, to, .. } = &e.what else {
            continue;
        };
        if !reach.contains_key(&Node::Event(id)) {
            continue;
        }
        let unit = plan.stocks.get(e.key)?.unit;
        let (was, now) = (outcome(plan, &base, id)?, outcome(plan, &nominal, id)?);
        let range = corners
            .iter()
            .map(|(_, s)| outcome(plan, s, id).map(|o| lateness(&o)))
            .collect::<Option<Vec<_>>>()?;
        lines.push(format!(
            "{} · {} to {to} · plan: {} · scenario: {} · earliest {}, latest {}",
            e.name,
            unit.show(*quantity),
            said(plan, &was),
            said(plan, &now),
            range.first()?,
            range.last()?
        ));
        if now.picked.is_none_or(|n| was.picked.is_some_and(|w| n > w)) {
            later = later.checked_add(1)?;
            let path = chain(&reach, Node::Event(id));
            let names: Vec<String> = path.iter().map(|n| plan.name_of(*n)).collect();
            lines.push(format!("Reason · {}", names.join(" ← ")));
        }
    }

    // The first limiting input: the first stock on the way from the change that now runs out
    // earlier than in the plan.
    let summary_from = lines.len();
    let mut limiting: Option<(KeyId, Q)> = None;
    for (key, _) in plan.stocks.iter().enumerate() {
        if !reach.contains_key(&Node::Stock(key)) {
            continue;
        }
        let (was, now) = (
            base.timelines.get(key)?.first_out(horizon),
            nominal.timelines.get(key)?.first_out(horizon),
        );
        if let Some(now) = now
            && was.is_none_or(|w| now < w)
            && limiting.is_none_or(|(_, t)| now < t)
        {
            limiting = Some((key, now));
        }
    }
    let limiting_text = match limiting {
        Some((key, t)) => {
            let name = plan.stocks.get(key)?.name();
            let when = plan.calendar.when(t);
            lines.push(format!("First limiting input · {name}, out {when}"));
            for s in plan.substitutes.iter().filter(|s| s.key == key) {
                let text = match (s.qualified, s.quantity) {
                    (false, _) => format!("Substitute · {}: excluded, not qualified", s.name),
                    (true, None) => {
                        proposals.propose(format!("Ask about {}: its stock is withheld", s.name));
                        format!(
                            "Substitute · {}: withheld by its owner (a private input), not \
                             counted; the substitution is incomplete",
                            s.name
                        )
                    }
                    (true, Some(q)) => {
                        let shown = plan.stocks.get(key)?.unit.show(q);
                        proposals.propose(format!("Order {shown} of {} for review", s.name));
                        format!("Substitute · {}: could supply {shown}, proposed", s.name)
                    }
                };
                lines.push(text);
            }
            format!("{name} out {when}")
        }
        None => {
            lines.push("First limiting input · none: no stock runs out earlier".to_string());
            "no stock runs out earlier".to_string()
        }
    };

    // The cost of the delay, beside the dates.
    let (cents, incomplete) = cost(plan, &base, &nominal)?;
    let bounds = corners
        .iter()
        .map(|(b, s)| cost(plan, b, s).map(|c| c.0))
        .collect::<Option<Vec<_>>>()?;
    let (early, late) = (*bounds.first()?, *bounds.last()?);
    let missing = if incomplete.is_empty() {
        String::new()
    } else {
        format!(" · incomplete: {}", incomplete.join("; "))
    };
    lines.push(format!(
        "Cost of the delay · {} {} (earliest {}, latest {}){missing}",
        money(cents),
        plan.currency,
        money(early),
        money(late)
    ));

    // Only what follows the change, on the stocks it reaches, was swept again.
    let mut swept = 0usize;
    let mut per_stock = Vec::new();
    for (key, stock) in plan.stocks.iter().enumerate() {
        let own = plan.events.iter().filter(|e| e.key == key).count();
        let again = nominal.timelines.get(key)?.swept;
        swept = swept.checked_add(again)?;
        per_stock.push(format!("{} {again} of {own}", stock.name()));
    }
    let events = plan.events.len();
    lines.push(format!(
        "Swept again · {swept} of {events} events: {}",
        per_stock.join(", ")
    ));
    let summary: Vec<String> = lines.drain(summary_from..).collect();
    let detail: Vec<String> = lines.drain(detail_from..).collect();
    lines.extend(summary);
    lines.extend(detail);
    for p in proposals.all() {
        lines.push(format!("Proposal (not sent) · {}", p.text));
    }

    let subject = changed
        .first()
        .map_or_else(String::new, |n| plan.name_of(*n));
    let late_days = delays.values().next().map_or(0, |d| d.nominal);
    let status = format!(
        "Delay preview: {subject} {late_days} days late; {limiting_text}; {later} orders later; \
         cost {} {} ({} to {}){}; swept {swept} of {events} events",
        money(cents),
        plan.currency,
        money(early),
        money(late),
        if incomplete.is_empty() {
            ""
        } else {
            ", incomplete"
        }
    );
    Some((status, lines))
}

#[cfg(test)]
mod tests {
    use super::super::plan::{Accepted, S1, S1_LATE, SPARES, b14};
    use super::*;

    fn q(n: i128) -> Q {
        Q::int(n)
    }

    fn delayed(event: EventId) -> BTreeMap<EventId, Days> {
        BTreeMap::from([(event, S1_LATE)])
    }

    #[test]
    fn a_delay_sweeps_again_only_what_follows_it_and_matches_a_full_sweep() {
        let plan = b14();
        let base = run(&plan, &BTreeMap::new(), Corner::Nominal, None).unwrap();
        let resumed = run(&plan, &delayed(S1), Corner::Nominal, Some(&base)).unwrap();
        let full = run(&plan, &delayed(S1), Corner::Nominal, None).unwrap();
        for (r, f) in resumed.timelines.iter().zip(&full.timelines) {
            assert_eq!(r.points, f.points);
        }
        let swept: Vec<usize> = resumed.timelines.iter().map(|t| t.swept).collect();
        assert_eq!(swept, vec![2, 2, 0]);
        let all: Vec<usize> = full.timelines.iter().map(|t| t.swept).collect();
        assert_eq!(all, vec![3, 3, 1]);
    }

    #[test]
    fn the_delay_matches_the_independent_quantity_and_calendar_case() {
        // 13.X01: 30 t on hand at the shipment's day, 10 t a day, five working days late: a
        // two-day input gap. Seven calendar days from Wednesday are five working days.
        let plan = b14();
        let base = run(&plan, &BTreeMap::new(), Corner::Nominal, None).unwrap();
        let s = run(&plan, &delayed(S1), Corner::Nominal, Some(&base)).unwrap();
        let mineral = &s.timelines[0];
        assert_eq!(base.timelines[0].at(q(2)), Some(q(90_000)));
        assert_eq!(mineral.at(q(2)), Some(q(30_000)));
        assert_eq!(mineral.first_out(q(15)), Some(q(5)));
        assert_eq!(sweep::idle(mineral)[0], (q(5), Some(q(7))));
        assert_eq!(base.timelines[0].first_out(q(15)), None);
        // O1 waits for the line: picked two working days later, two days late at the Harbour.
        let (was, now) = (
            outcome(&plan, &base, 4).unwrap(),
            outcome(&plan, &s, 4).unwrap(),
        );
        assert_eq!((was.picked, now.picked), (Some(q(6)), Some(q(8))));
        assert_eq!((was.late(), now.late()), (Ok(Q::ZERO), Ok(q(2))));
        // O2 has no declared transport: its arrival is incomplete, not guessed.
        assert!(outcome(&plan, &s, 5).unwrap().late().is_err());
        // Cost: two idle days at 1,200.00 and two late days at 250.00.
        let (cents, incomplete) = cost(&plan, &base, &s).unwrap();
        assert_eq!(cents, q(290_000));
        assert_eq!(incomplete.len(), 1);
    }

    #[test]
    fn the_declared_ranges_bound_the_outcome() {
        let plan = b14();
        let corner = |c| {
            let b = run(&plan, &BTreeMap::new(), c, None).unwrap();
            let s = run(&plan, &delayed(S1), c, None).unwrap();
            let late = outcome(&plan, &s, 4).unwrap().late().unwrap();
            (cost(&plan, &b, &s).unwrap().0, late, s)
        };
        let (early, early_late, _) = corner(Corner::Earliest);
        let (late, late_late, s) = corner(Corner::Latest);
        assert_eq!((early, early_late), (Q::ZERO, Q::ZERO));
        assert_eq!(s.timelines[0].first_out(q(15)), Q::new(50, 13));
        assert_eq!(late_late, Q::new(67, 13).unwrap());
        assert_eq!(late, Q::new(5_515_000, 13).unwrap());
    }

    #[test]
    fn the_preview_names_the_limit_its_cost_and_leaves_the_ledger_alone() {
        let accepted = Accepted::new(b14()).unwrap();
        let before = accepted.inspect();
        let mut scenario = Scenario::branch(accepted.snapshot());
        scenario.delay(S1, S1_LATE).unwrap();
        let mut proposals = Proposals::default();
        let (status, lines) = evaluate(&scenario, &mut proposals).unwrap();
        assert_eq!(
            status,
            "Delay preview: Shipment S1 7 days late; Mineral at Plant out Mon 14 Dec; 2 orders \
             later; cost 2,900.00 EUR (0.00 to 4,242.31), incomplete; swept 4 of 7 events"
        );
        let has = |l: &str| lines.iter().any(|x| x == l);
        assert!(
            has(
                "Scenario · Shipment S1 from Quarry A (60 t Mineral) · 7 days late: Wed 16 Dec \
                 instead of Wed 9 Dec · declared 3 to 9 days"
            ),
            "{lines:#?}"
        );
        assert!(has(
            "Mineral at Plant · plan: never short, 10 t on Tue 29 Dec · scenario: out Mon 14 \
             Dec, 2.00 working days at zero, 30 t on Tue 29 Dec"
        ));
        assert!(has(
            "Product at Plant · plan: never short, 56 t on Tue 29 Dec · scenario: never short, \
             40 t on Tue 29 Dec"
        ));
        assert!(has(
            "Spare parts at Workshop · untouched: no supplying or consuming relation reaches it \
             from the change"
        ));
        assert!(has(
            "Order O1 · 43 t to Harbour · plan: ships Tue 15 Dec, arrives Thu 17 Dec · scenario: \
             ships Thu 17 Dec, arrives Mon 21 Dec, 2.00 working days late · earliest on time, \
             latest 5.15 working days late"
        ));
        assert!(has(
            "Reason · Order O1 ← Product at Plant ← Line 1 ← Mineral at Plant ← Shipment S1"
        ));
        assert!(has(
            "First limiting input · Mineral at Plant, out Mon 14 Dec"
        ));
        assert!(has(
            "Substitute · Mineral from Supplier B: withheld by its owner (a private input), not \
             counted; the substitution is incomplete"
        ));
        assert!(has(
            "Substitute · Mineral from Supplier C: excluded, not qualified"
        ));
        assert!(has(
            "Cost of the delay · 2,900.00 EUR (earliest 0.00, latest 4,242.31) · incomplete: \
             Order O2 lateness unknown: Transport to Mill has no declared duration"
        ));
        assert!(has(
            "Swept again · 4 of 7 events: Mineral at Plant 2 of 3, Product at Plant 2 of 3, \
             Spare parts at Workshop 0 of 1"
        ));
        assert!(has(
            "Proposal (not sent) · Expedite Shipment S1 from Quarry A"
        ));
        // Withheld details are not shown: no quantity of Supplier B's appears anywhere.
        assert!(
            !lines
                .iter()
                .any(|l| l.contains("Supplier B") && l.chars().any(|c| c.is_ascii_digit()))
        );
        assert_eq!(proposals.all().len(), 2);
        assert_eq!(scenario.discard(), 1);
        assert_eq!(accepted.inspect(), before);
    }

    #[test]
    fn an_unrelated_relation_propagates_nothing() {
        let plan = b14();
        let reach = reached(&plan, Node::Event(6));
        assert!(reach.contains_key(&Node::Stock(SPARES)));
        assert!(!reach.contains_key(&Node::Line(0)));
        assert!(!reach.contains_key(&Node::Stock(0)));
    }

    #[test]
    fn the_critical_path_carries_slack_and_refuses_a_missing_duration() {
        let acts = [
            Activity {
                name: "Pick".into(),
                days: Some(0),
                after: vec![],
                release: q(8),
            },
            Activity {
                name: "Transport".into(),
                days: Some(2),
                after: vec![0],
                release: Q::ZERO,
            },
        ];
        let slots = schedule(&acts, q(8)).unwrap();
        assert_eq!(slots[1].finish, q(10));
        assert_eq!(slots[0].slack, q(-2));
        let mut missing = acts.clone();
        missing[1].days = None;
        assert_eq!(
            schedule(&missing, q(8)),
            Err("Transport has no declared duration".to_string())
        );
    }
}
