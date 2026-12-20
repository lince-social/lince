use super::*;
use crate::driver::ailuros_project::power::{drive::powered, timeline};
use lince_ailuros_project::power::timeline::Outcome;

/// Sample-and-hold on elapsed time, independent of the scalar statistic
/// the acceptance criterion used. A lifetime counter cannot supply watts.
pub(super) fn measured(
    s: &Session,
    id: &str,
    v: &Use,
    read: &mut Inputs,
) -> Result<Vec<(f64, f64)>, String> {
    let (r, p) = campaign::observation(s, id)?;
    read.add(s, &campaign::Plan::path(&p.id))?;
    read.add(s, &campaign::Run::path(id))?;
    p.build.unit(&v.unit)?;
    let end = r.duration_ns as f64 * 1e-9;
    match p.rule.unit.as_str() {
        "W" | "mW" => {
            if r.trace[0].ns != 0 {
                return Err(format!("Begin {id} with a power sample at 0 ns."));
            }
            let scale = if p.rule.unit == "W" { 1. } else { 0.001 };
            Ok(r.trace
                .iter()
                .enumerate()
                .filter(|(_, p)| p.ns < r.duration_ns)
                .map(|(i, p)| {
                    (
                        r.trace.get(i + 1).map_or(end, |s| s.ns as f64 * 1e-9),
                        scale * p.value,
                    )
                })
                .collect())
        }
        "Wh" | "J" if r.trace.len() == 1 => {
            let joules = r.trace[0].value * if p.rule.unit == "Wh" { 3600. } else { 1. };
            Ok(vec![(end, joules / end)])
        }
        _ => Err(format!(
            "Use W, mW or one integrated J or Wh measurement for {id}."
        )),
    }
}
fn phase(
    s: &Session,
    name: &str,
    ambient: Option<f64>,
    read: &mut Inputs,
) -> Result<Vec<(f64, f64)>, String> {
    read.include(&Inputs(timeline::inputs(s)?))?;
    let report = timeline::report_in(s, ambient)?;
    match &report
        .scenarios
        .first()
        .ok_or("Calculate the power timeline first.")?
        .outcome
    {
        Outcome::Run(r) => {
            let p = r
                .phases
                .iter()
                .find(|p| p.name == name)
                .ok_or_else(|| format!("No timeline phase {name}."))?;
            if !p.steady.breaches.is_empty()
                || p.start.as_ref().is_some_and(|r| !r.breaches.is_empty())
            {
                return Err(format!("Review the supply limits for {name}."));
            }
            Ok(vec![(p.seconds, p.energy_j / p.seconds)])
        }
        Outcome::Waits(why) => Err(why.join(" · ")),
        Outcome::Fails(why) => Err(why.clone()),
    }
}
pub(super) fn extend(
    s: &Session,
    c: &Config,
    v: &Use,
    read: &mut Inputs,
    day: &mut Day,
) -> Result<(), String> {
    let (kind, id) = v
        .origin
        .split_once(':')
        .ok_or("Use run:NAME, phase:NAME, clock:NAME:device.port or travel:NAME.")?;
    let steps = match kind {
        "run" => measured(s, id, v, read)?,
        "clock" => crate::driver::ailuros_project::power::experiment::native::duty(s, id, read)?,
        "phase" => phase(s, id, c.ambient, read)?,
        "travel" if v.task == Task::Travel => powered::duty_trace(s, id, read)?,
        _ => {
            return Err(
                "Use a measurement, phase, clock output or powered trajectory for travel.".into(),
            );
        }
    };
    if steps.is_empty()
        || steps[0].0 <= 0.
        || steps.windows(2).any(|s| s[0].0 >= s[1].0)
        || steps
            .iter()
            .any(|(at, w)| !at.is_finite() || !w.is_finite() || *w < 0. && kind != "travel")
    {
        return Err(format!(
            "Check the timing and energy direction of {}.",
            v.origin
        ));
    }
    let mut start = v.span.from;
    while start < v.span.until {
        let base = start;
        for &(end, watts) in &steps {
            let until = if steps.len() == 1 {
                v.span.until
            } else {
                (base + end).min(v.span.until)
            };
            if until <= start || day.loads.len() + day.offers.len() + day.recovered.len() >= 100_000
            {
                return Err("The duty resolution exceeds the study budget. Shorten the period or use an integrated observation.".into());
            }
            let span = Span::new(start, until);
            day.loads.push(Draw {
                span,
                unit: v.unit.clone(),
                task: v.task,
                watts: watts.max(0.),
                origin: v.origin.clone(),
            });
            if watts < 0. {
                day.recovered.push(Draw {
                    span,
                    unit: v.unit.clone(),
                    origin: v.origin.clone(),
                    task: Task::Travel,
                    watts: -watts,
                })
            }
            start = until;
            if start >= v.span.until {
                break;
            }
        }
    }
    Ok(())
}
