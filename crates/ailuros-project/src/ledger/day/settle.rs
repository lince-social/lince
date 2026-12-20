//! Piecewise-constant power at the DC bus. A supplier serves coincident
//! demand first. Only surplus crosses the charging converter. A deficit
//! uses the discharge converter or expires at the end of this interval.
use super::*;
#[derive(Clone, Copy)]
enum Event {
    Use(usize),
    Supply(usize),
    Off,
    End,
}
#[derive(Default)]
struct Active {
    loads: BTreeSet<(Task, usize)>,
    watts: f64,
    critical: f64,
    off: usize,
    supply: f64,
    sources: usize,
}
impl Active {
    fn change(&mut self, d: &Day, event: Event, start: bool) {
        let sign = if start { 1. } else { -1. };
        match event {
            Event::Use(i) => {
                let u = &d.loads[i];
                if start {
                    self.loads.insert((u.task, i));
                } else {
                    self.loads.remove(&(u.task, i));
                }
                self.watts = (self.watts + sign * u.watts).max(0.);
                if u.task.protected() {
                    self.critical = (self.critical + sign * u.watts).max(0.)
                }
                if self.loads.is_empty() {
                    self.watts = 0.;
                    self.critical = 0.
                }
            }
            Event::Supply(i) => {
                self.supply = (self.supply + sign * d.offers[i].watts).max(0.);
                if start {
                    self.sources += 1
                } else {
                    self.sources -= 1
                }
                if self.sources == 0 {
                    self.supply = 0.
                }
            }
            Event::Off => {
                if start {
                    self.off += 1
                } else {
                    self.off -= 1
                }
            }
            Event::End => (),
        }
    }
}

#[derive(Clone, Copy)]
struct Flow {
    served: f64,
    discharge: f64,
    loss: f64,
    unused: f64,
    rate: f64,
}
fn flow(p: &Pack, protected: f64, at: f64, on: &Active) -> Flow {
    let direct = on.supply.min(on.watts);
    let surplus = on.supply - direct;
    let available = if on.off > 0 || at <= p.minimum_wh {
        0.
    } else if at <= protected {
        on.critical
    } else {
        on.watts
    };
    let discharge = (available - direct).max(0.).min(p.output_w);
    let mut charge = if on.off > 0 {
        0.
    } else {
        surplus.min(p.charge_w)
    };
    if at >= p.capacity_wh {
        charge = charge.min(p.self_discharge_w / p.charge_eff)
    }
    let into = charge * p.charge_eff;
    let leak = if at <= p.minimum_wh {
        p.self_discharge_w.min(into)
    } else {
        p.self_discharge_w
    };
    let withdrawn = discharge / p.output_eff;
    let rate = into - withdrawn - leak;
    Flow {
        served: direct + discharge,
        discharge,
        loss: leak + (charge - into) + (withdrawn - discharge),
        unused: (surplus - charge).max(0.),
        rate: if at >= p.capacity_wh && rate > 0. {
            0.
        } else {
            rate
        },
    }
}
fn credit(d: &mut Demand, dt: f64, wanted: f64, served: f64) {
    d.active_s += dt;
    d.served_wh += served * dt / 3600.;
    d.missed_wh += (wanted - served) * dt / 3600.;
    if wanted > served + 1e-10 {
        d.missed_s += dt
    }
}
/// The next exact crossing. No fixed integration step can move an outage or
/// a one-second demand to the wrong side of a storage boundary.
fn segment(
    d: &Day,
    a: &Active,
    span: Span,
    total: &mut Forecast,
    budget: &mut usize,
) -> Result<(), String> {
    let p = &d.pack;
    let guard = p.minimum_wh + d.protected_wh.iter().sum::<f64>() / p.output_eff;
    let targets = [
        p.minimum_wh,
        guard.min(p.reserve_wh),
        p.reserve_wh,
        p.capacity_wh,
    ];
    let mut now = span.from;
    while now < span.until {
        *budget = budget
            .checked_sub(1 + a.loads.len())
            .ok_or("Too many simultaneous load transitions in this duty cycle.")?;
        let pre = total.closing_wh;
        let flow = flow(p, guard, pre, a);
        let bound = if flow.rate > 0. {
            targets.iter().copied().find(|v| *v > pre)
        } else if flow.rate < 0. {
            targets.iter().rev().copied().find(|v| *v < pre)
        } else {
            None
        };
        let hit = bound.and_then(|v| {
            let until = now + (v - pre) * 3600. / flow.rate;
            (until <= span.until).then_some((until, v))
        });
        let (until, end) = hit.unwrap_or_else(|| {
            (
                span.until,
                (pre + flow.rate * (span.until - now) / 3600.).clamp(p.minimum_wh, p.capacity_wh),
            )
        });
        if until <= now {
            // Crossing closer than the representable time resolution.
            if end == pre {
                return Err("The storage clock cannot resolve this interval.".into());
            }
            total.closing_wh = end;
            continue;
        }
        let dt = until - now;
        let hours = dt / 3600.;
        let row = Row {
            span: Span::new(now, until),
            online: a.off == 0,
            gross_wh: a.supply * hours,
            served_wh: flow.served * hours,
            missed_wh: (a.watts - flow.served).max(0.) * hours,
            losses_wh: flow.loss * hours,
            unused_wh: flow.unused * hours,
            closing_wh: end,
        };
        if (pre + end) * 0.5 < p.reserve_wh {
            total.below_reserve_s += dt
        }
        let mut left = flow.served;
        // Units may work concurrently on one task. Its energy adds, but its
        // duration and time in deficit count each elapsed interval once.
        let mut loads = a.loads.iter().peekable();
        while let Some(&(task, _)) = loads.peek().copied() {
            let mut wanted = 0.;
            let mut delivered = 0.;
            while let Some(&(_, id)) = loads.next_if(|(t, _)| *t == task) {
                let draw = &d.loads[id];
                let served = left.min(draw.watts);
                left = (left - served).max(0.);
                wanted += draw.watts;
                delivered += served;
                credit(
                    total.by_unit.entry(draw.unit.clone()).or_default(),
                    dt,
                    draw.watts,
                    served,
                );
            }
            if task == Task::Travel && wanted > delivered + 1e-10 {
                total.first_missed_travel_s.get_or_insert(now);
            }
            credit(total.tasks.entry(task).or_default(), dt, wanted, delivered);
        }
        let spent = [Task::Stop, Task::Shutdown, Task::Save]
            .into_iter()
            .zip(d.protected_wh)
            .map(|(t, cap)| total.tasks.get(&t).map_or(0., |u| u.served_wh.min(cap)))
            .sum::<f64>();
        let margin =
            (end - p.minimum_wh) * p.output_eff + spent - d.protected_wh.iter().sum::<f64>();
        total.guard_margin_wh = total.guard_margin_wh.min(margin);
        total.gross_wh += row.gross_wh;
        total.served_wh += row.served_wh;
        total.missed_wh += row.missed_wh;
        total.losses_wh += row.losses_wh;
        total.unused_wh += row.unused_wh;
        total.delivered_from_pack_wh += flow.discharge * hours;
        total.closing_wh = row.closing_wh;
        total.rows.push(row);
        if total.rows.len() > 120_000 {
            return Err("Reduce the service horizon or combine constant-power samples.".into());
        }
        now = until;
    }
    Ok(())
}

pub(super) fn integrate(d: &Day) -> Result<Forecast, String> {
    let mut events = vec![(d.seconds, false, Event::End)];
    let mut add = |v: Span, e: Event| {
        events.push((v.from, true, e));
        events.push((v.until, false, e));
    };
    for (i, u) in d.loads.iter().enumerate() {
        add(u.span, Event::Use(i))
    }
    for (i, s) in d.offers.iter().enumerate() {
        add(s.span, Event::Supply(i))
    }
    for &span in &d.unavailable {
        add(span, Event::Off)
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut total = Forecast {
        guard_margin_wh: (d.pack.initial_wh - d.pack.minimum_wh) * d.pack.output_eff
            - d.protected_wh.iter().sum::<f64>(),
        opening_wh: d.pack.initial_wh,
        closing_wh: d.pack.initial_wh,
        ..Forecast::default()
    };
    let mut active = Active::default();
    let mut budget = 4_000_000;
    let mut time = 0.;
    for (at, start, event) in events {
        if at > time {
            segment(d, &active, Span::new(time, at), &mut total, &mut budget)?
        }
        active.change(d, event, start);
        time = at;
    }
    let residual = total.residual();
    if !residual.is_finite() || residual.abs() > 1e-8 * (1. + total.gross_wh + total.opening_wh) {
        return Err(format!("Energy account does not close · {residual:.8} Wh."));
    }
    for (unit, demand) in &total.by_unit {
        if demand.missed_wh > 1e-9 {
            total.service.insert(format!(
                "{unit} needs {:.5} Wh more during its demand windows",
                demand.missed_wh
            ));
        }
    }
    if total.below_reserve_s > 0. {
        total.service.insert(format!(
            "{} needs earlier charging or replacement",
            d.pack.serial
        ));
    }
    Ok(total)
}
