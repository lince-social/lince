//! Alternatives always branch from the same measured baseline.
//! Only a human can adopt a proposal. No alternative edits the machine.
use super::day::{Day, Draw, Offer, Pack, Span, Task};
use serde::{Deserialize, Serialize};

pub enum Change {
    Video {
        original: f64,
        proposed: f64,
        fixed_fraction: f64,
    },
    Defer {
        by_s: f64,
    },
    Return {
        leg: Vec<Draw>,
        charge: Offer,
    },
    Exchange {
        window: Span,
        replacement: Pack,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OptionReport {
    pub label: String,
    pub instruction: String,
    pub accounts: Vec<String>,
    pub missed_wh: f64,
    pub below_s: f64,
    pub objections: Vec<String>,
}
impl OptionReport {
    pub fn summary(&self) -> String {
        let ok = if self.objections.is_empty() {
            "Protected work covered.".into()
        } else {
            format!("Cannot offer · {}", self.objections.join(" · "))
        };
        format!(
            "{} · {}\n{}\n{ok}",
            self.label,
            self.instruction,
            self.accounts.join("\n")
        )
    }
    pub fn proposal(&self, base: &Self, assumptions: &str) -> Result<String, String> {
        if !self.objections.is_empty() {
            return Err(self.objections.join(" · "));
        }
        if assumptions.trim().is_empty() {
            return Err("State the schedule assumptions.".into());
        }
        Ok(format!(
            "{}\n{}\nIf declined, continue the original schedule · {:.6} Wh missed ({:+.6} Wh versus proposal), {:.3} s below reserve ({:+.3} s)\n{}",
            self.summary(),
            assumptions,
            base.missed_wh,
            base.missed_wh - self.missed_wh,
            base.below_s,
            base.below_s - self.below_s,
            base.accounts.join("\n")
        ))
    }
}
fn report(
    base: &Day,
    label: &str,
    instruction: String,
    segments: &[&Day],
    dock_arrival_s: Option<f64>,
) -> Result<OptionReport, String> {
    let mut result = OptionReport {
        label: label.into(),
        instruction,
        accounts: vec![],
        missed_wh: 0.,
        below_s: 0.,
        objections: vec![],
    };
    let mut used = [0.; 3];
    for part in segments {
        let f = part.run()?;
        if let Some((miss, arrival)) = f.first_missed_travel_s.zip(dock_arrival_s)
            && miss < arrival
        {
            return Err(format!(
                "Travel demand is unmet at {miss} s before arrival at {arrival} s. Dock charging is unavailable."
            ));
        }
        result.missed_wh += f.missed_wh;
        result.below_s += f.below_reserve_s;
        if f.guard_margin_wh < -1e-9 {
            result.objections.push(format!(
                "{} falls {:.6} Wh short of the remaining protected budget.",
                part.pack.serial, -f.guard_margin_wh
            ))
        }
        for (i, task) in [Task::Stop, Task::Shutdown, Task::Save]
            .into_iter()
            .enumerate()
        {
            if let Some(u) = f.tasks.get(&task) {
                used[i] += u.served_wh + u.missed_wh;
                if u.missed_wh > 1e-10 {
                    result.objections.push(format!(
                        "{task:?} misses {:.6} Wh on {}.",
                        u.missed_wh, part.pack.serial
                    ))
                }
            }
        }
        result.accounts.push(format!(
            "{} · {:.3} s · minimum protected margin {:.6} Wh\n{}",
            part.pack.serial,
            part.seconds,
            f.guard_margin_wh,
            f.summary()
        ));
    }
    for (i, label) in ["Stopping", "Shutdown", "Data preservation"]
        .into_iter()
        .enumerate()
    {
        if base.protected_wh[i] <= 0. || used[i] > base.protected_wh[i] + 1e-10 {
            result.objections.push(format!(
                "{label} uses {:.6} Wh. Reserve a positive budget covering this work.",
                used[i]
            ))
        }
    }
    Ok(result)
}
pub fn unchanged(d: &Day) -> Result<OptionReport, String> {
    report(
        d,
        "Baseline",
        "Keep the measured schedule.".into(),
        &[d],
        None,
    )
}
fn clip(window: Span, span: Span) -> Option<Span> {
    span.overlaps(window).then(|| {
        Span::new(
            span.from.max(window.from) - window.from,
            span.until.min(window.until) - window.from,
        )
    })
}
fn part(d: &Day, window: Span, pack: Pack) -> Day {
    let draw = |rows: &[Draw]| {
        rows.iter()
            .filter_map(|u| {
                Some(Draw {
                    span: clip(window, u.span)?,
                    ..u.clone()
                })
            })
            .collect::<Vec<_>>()
    };
    Day {
        period: d.period.clone(),
        boundary: d.boundary.clone(),
        seconds: window.seconds(),
        pack,
        unavailable: d
            .unavailable
            .iter()
            .filter_map(|s| clip(window, *s))
            .collect(),
        offers: d
            .offers
            .iter()
            .filter_map(|v| {
                Some(Offer {
                    span: clip(window, v.span)?,
                    watts: v.watts,
                })
            })
            .collect(),
        loads: draw(&d.loads),
        recovered: draw(&d.recovered),
        protected_wh: d.protected_wh,
    }
}
pub fn project(d: &Day, change: Change) -> Result<OptionReport, String> {
    d.validate()?;
    let mut after = d.clone();
    match change {
        Change::Video {
            original,
            proposed,
            fixed_fraction,
        } => {
            if !original.is_finite()
                || !(0. < proposed && proposed < original)
                || !(0.0..=1.).contains(&fixed_fraction)
            {
                return Err(
                    "Reduce to a positive frame rate and enter a fixed power fraction from 0 to 1."
                        .into(),
                );
            }
            let factor = fixed_fraction + (1. - fixed_fraction) * proposed / original;
            let mut spans = Vec::new();
            for u in after.loads.iter_mut().filter(|u| u.task == Task::Video) {
                u.watts *= factor;
                spans.push(u.span);
            }
            let start = spans
                .iter()
                .map(|s| s.from)
                .reduce(f64::min)
                .ok_or("No video interval to adjust.")?;
            report(
                d,
                "Video",
                format!(
                    "From {start} s reduce all video intervals from {original} to {proposed} frames/s. Fixed power fraction {fixed_fraction}, with the remainder proportional to rate."
                ),
                &[&after],
                None,
            )
        }
        Change::Defer { by_s } => {
            if !(by_s > 0. && by_s < d.seconds) {
                return Err("Enter positive postponement within the period.".into());
            }
            let mut count = 0;
            for u in after.loads.iter_mut().filter(|u| u.task == Task::Optional) {
                count += 1;
                u.span = Span::new(u.span.from + by_s, u.span.until + by_s);
                if !u.span.valid(d.seconds) {
                    return Err("The postponed work would fall outside the period. Extend it to include completion.".into());
                }
            }
            if count == 0 {
                return Err("No optional work to move.".into());
            }
            report(
                d,
                "Postpone",
                format!(
                    "Start all optional intervals {by_s} s later and keep their full durations."
                ),
                &[&after],
                None,
            )
        }
        Change::Return { leg, charge } => {
            let first = leg
                .first()
                .ok_or("Price the return journey using measured travel.")?;
            if leg.last().is_none_or(|u| u.span.until != charge.span.from)
                || leg.windows(2).any(|w| w[0].span.until != w[1].span.from)
                || leg.iter().any(|u| {
                    u.task != Task::Travel || u.unit != first.unit || !u.origin.starts_with("run:")
                })
                || leg.iter().all(|u| u.watts == 0.)
                || charge.watts <= 0.
                || d.offers.iter().any(|v| v.span.overlaps(charge.span))
            {
                return Err(
                    "Use one continuous powered return, then a separate charging window.".into(),
                );
            }
            let route = Span::new(first.span.from, charge.span.until);
            if d.loads
                .iter()
                .any(|u| u.task == Task::Travel && u.span.overlaps(route))
            {
                return Err("Scheduled travel conflicts with the return or dock stay.".into());
            }
            let instruction = format!(
                "Return at {} s using {} on {}. Dock at {} s until {} s at {} W.",
                route.from,
                first.origin,
                first.unit,
                charge.span.from,
                charge.span.until,
                charge.watts
            );
            after.loads.extend(leg);
            after.offers.push(charge);
            report(d, "Dock", instruction, &[&after], Some(charge.span.from))
        }
        Change::Exchange {
            window,
            replacement,
        } => {
            replacement.check()?;
            if !window.valid(d.seconds)
                || window.from == 0.
                || window.until >= d.seconds
                || replacement.serial == d.pack.serial
                || d.loads.iter().any(|u| {
                    u.span.overlaps(window) && (u.task.protected() || u.task == Task::Travel)
                })
                || d.unavailable.iter().any(|u| u.overlaps(window))
            {
                return Err("Choose a different available pack and a stationary exchange interval away from protected work and outages.".into());
            }
            let mut before = part(d, Span::new(0., window.until), d.pack.clone());
            before.unavailable.push(window);
            let instruction = format!(
                "Isolate the pack at {} s, fit {} at {} s with {} Wh on arrival and {} Wh capacity. Account for both packs separately. During exchange only an external supply can serve the load.",
                window.from,
                replacement.serial,
                window.until,
                replacement.initial_wh,
                replacement.capacity_wh
            );
            let second = part(d, Span::new(window.until, d.seconds), replacement);
            report(d, "Exchange", instruction, &[&before, &second], None)
        }
    }
}
