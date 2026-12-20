//! Reuse a single measured load history and the same mechanical credits.
//! Each source starts again with the recorded opening state.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sources {
    base: String,
    desk: Vec<Offer>,
    dock: String,
    input: String,
    collector: collection::Collector,
}
#[derive(Serialize, Deserialize)]
struct Comparison {
    heading: String,
    desk: Forecast,
    pack: Forecast,
    dock: Forecast,
}

fn one_source(mut rows: Vec<Offer>, seconds: f64) -> Result<Vec<Offer>, String> {
    rows.sort_by(|a, b| a.span.from.total_cmp(&b.span.from));
    if rows.is_empty()
        || rows.windows(2).any(|w| w[0].span.overlaps(w[1].span))
        || rows
            .iter()
            .any(|r| !r.span.valid(seconds) || !(0.0..=1e9).contains(&r.watts))
    {
        return Err(
            "Enter non-overlapping measured or assumed source windows inside the period.".into(),
        );
    }
    Ok(rows)
}

fn external(s: &Session, c: &Sources, d: &Day, read: &mut Inputs) -> Result<Vec<Offer>, String> {
    campaign::label("external source", &c.dock)?;
    let Some(id) = c.input.strip_prefix("run:") else {
        return one_source(windows(&c.input)?, d.seconds);
    };
    if d.loads.iter().any(|u| u.origin == c.input) {
        return Err("A trace already counted as load cannot also be a source.".into());
    }
    let u = Use {
        unit: c.dock.clone(),
        origin: c.input.clone(),
        span: Span::new(0., d.seconds),
        task: Task::Standby,
    };
    let series = duty::measured(s, id, &u, read)?;
    if series
        .last()
        .is_none_or(|(end, _)| (*end - d.seconds).abs() > 1e-8 * d.seconds)
    {
        return Err(
            "Measure the external source across the whole period or enter separate windows.".into(),
        );
    }
    let mut start = 0.;
    let mut offers = Vec::new();
    for (end, watts) in series {
        let until = end.min(d.seconds);
        offers.push(Offer {
            span: Span::new(start, until),
            watts,
        });
        start = until;
    }
    one_source(offers, d.seconds)
}
/// Remove only the configurable external windows, keeping the signed
/// credits tied to actual travel steps. Refuse any inconsistent recipe.
pub(super) fn baseline(s: &Session, base: &str, inputs: &mut Inputs) -> Result<Day, String> {
    let f = study(s, base)?;
    let c = f.key.read::<Config>(s)?;
    inputs.add(s, &f.key.output())?;
    inputs.include(&f.inputs)?;
    let mut d = f.data.day;
    if !d.offers.starts_with(&c.windows) {
        return Err("Review the charge history and recalculate.".into());
    }
    d.offers.drain(..c.windows.len());
    Ok(d)
}
fn scope(d: &Day, base: &str) -> String {
    let measured = d
        .loads
        .iter()
        .filter(|u| u.origin.starts_with("run:"))
        .map(|u| u.task)
        .collect::<BTreeSet<_>>();
    let missing = [
        Task::Work,
        Task::Travel,
        Task::Standby,
        Task::Sleep,
        Task::Wake,
        Task::Reconnect,
        Task::Resume,
    ]
    .into_iter()
    .filter(|t| !measured.contains(t))
    .map(|t| format!("{t:?}"))
    .collect::<Vec<_>>();
    let coverage = if missing.is_empty() {
        "Measured duty and restart intervals".to_owned()
    } else {
        format!("Without separate measurements for {}", missing.join(", "))
    };
    format!(
        "Workload {base} · {} · {} s · {} · pack {} at {}\n{coverage}\nThe desk and dock feed the same removable pack. Input is gross energy available at the bus. The pack-only case has no external charging. Projections only.",
        d.period, d.seconds, d.boundary, d.pack.serial, d.pack.installation
    )
}
fn details(f: &Forecast, q: &str) -> Result<String, String> {
    match q {
        "" | "summary" => Ok(f.summary()),
        "units" => Ok(f.units()),
        "tasks" => Ok(f
            .tasks
            .iter()
            .map(|(t, v)| {
                format!(
                    "{t:?} · {:.6} Wh delivered · {:.6} Wh missed over {:.3} s",
                    v.served_wh, v.missed_wh, v.missed_s
                )
            })
            .collect::<Vec<_>>()
            .join("\n")),
        _ => {
            let at = forms::number(q)?;
            Ok(f.rows
                .iter()
                .find(|r| r.span.covers(at))
                .ok_or("Enter seconds inside the period.")?
                .line())
        }
    }
}
fn forecasts(
    mut d: Day,
    c: &Sources,
    desk: Vec<Offer>,
    dock: Vec<Offer>,
) -> Result<Comparison, String> {
    let mut heading = scope(&d, &c.base);
    let brake = d
        .recovered
        .iter()
        .map(|v| v.watts * v.span.seconds() / 3600.)
        .sum::<f64>();
    heading.push_str(&format!(
        "\nConditional drive return before availability limits · {brake:.6} Wh"
    ));
    let offset = d.offers.len();
    let pack = d.run()?;
    d.offers.extend(desk);
    let desk = d.run()?;
    d.offers.truncate(offset);
    d.offers.extend(dock);
    let burden = c.collector.apply(&mut d, &c.dock)?;
    heading.push_str(&format!("\n{burden}"));
    let dock = d.run()?;
    Ok(Comparison {
        heading,
        desk,
        pack,
        dock,
    })
}

struct Compare;
impl Study<8> for Compare {
    type Config = Sources;
    type Output = Comparison;
    const KIND: &'static str = "supply";
    const TITLE: &'static str = "Compare supplies";
    fn parse(
        &self,
        _: &Shared,
        [base, desk, dock, input, size, currency, model, route]: [String; 8],
    ) -> Result<Sources, String> {
        Ok(Sources {
            base,
            desk: windows(&desk)?,
            dock,
            input,
            collector: collection::Collector {
                size: forms::vector(&size)?,
                currency,
                model: forms::vector(&model)?,
                route,
            },
        })
    }
    fn fields(&self, c: &Sources) -> [String; 8] {
        [
            c.base.clone(),
            windows_text(&c.desk),
            c.dock.clone(),
            c.input.clone(),
            forms::list(c.collector.size),
            c.collector.currency.clone(),
            forms::list(c.collector.model),
            c.collector.route.clone(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, c: Sources) -> Result<Job, String> {
        let mut read = key.inputs(s, [])?;
        let d = baseline(s, &c.base, &mut read)?;
        let desk = one_source(c.desk.clone(), d.seconds)?;
        let dock = external(s, &c, &d, &mut read)?;
        Ok(Box::new(move || {
            let comparison = forecasts(d, &c, desk, dock)?;
            key.produce(read, "service-sources/1", comparison, vec![])
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        c: &Sources,
        f: &Field<Comparison>,
        q: &str,
    ) -> Result<String, String> {
        let r = &f.data;
        Ok(format!(
            "{}\nDesk · {}\nRemovable pack · {}\n{} · {}",
            r.heading,
            details(&r.desk, q)?,
            details(&r.pack, q)?,
            c.dock,
            details(&r.dock, q)?
        ))
    }
}

pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    section(w, body, v, "Compare complete periods", |w, panel, v| {
        forms::panel(
            w,
            panel,
            v,
            Compare,
            &[
                "Choose a service study. Each alternative replaces its external charge windows and keeps the same duty, losses, reserve and pack outages.",
                "Enter start, end and available DC watts per row separated by semicolons. For measured dock input, use the source serial and run:NAME over the whole period.",
                "For the collector, enter installed mass, projected area, price and currency. Use stationary for a dock. For a carried source enter start s, end s, path m and rise m per travel segment. Use negative rise downhill.",
                "Inspect summary, tasks, units or an elapsed time in seconds.",
            ],
            [
                ("Service study", "", 125.),
                ("Desk supply s s W", "", 220.),
                ("Intermittent source", "", 150.),
                ("Dock windows or measured run", "", 240.),
                ("Added kg, m², price", "", 180.),
                ("Currency", "", 90.),
                (
                    "Rolling coefficient, Cd, air kg/m³, drive η",
                    "0,0,1.225,1",
                    215.,
                ),
                ("Route s s m m", "stationary", 245.),
            ],
            "tasks",
        );
        withheld(w, panel, v);
    })
}

fn against(s: &Session, base: &str, id: &str) -> Result<(String, Day), String> {
    let field = Key::new(Service::KIND, base)?.historical::<ResultDay>(s)?;
    let r = field.data;
    let d = r.day;
    d.validate()?;
    let (run, plan) = campaign::observation(s, id)?;
    let (slot, unit) = plan.build.unit(&d.pack.serial)?;
    if field.producer != "service-day/1"
        || plan.mode != campaign::Mode::HeldOut
        || plan.rule.unit != "Wh"
        || plan.rule.quantity.trim().to_ascii_lowercase() != "closing storage"
        || run.trace.last().is_none_or(|v| v.ns != run.duration_ns)
        || (run.duration_ns as f64 * 1e-9 - d.seconds).abs() > 1e-8 * d.seconds
        || format!("{slot}/{}/{}", unit.installed, unit.exchange) != d.pack.installation
        || field.inputs.0.contains_key(&campaign::Run::path(id))
    {
        return Err("Choose an independent held-out run measuring closing storage in Wh at the end of this period on the forecast installation.".into());
    }
    let sample = run.trace.last().ok_or("Missing closing reading.")?;
    let error = sample.value - r.total.closing_wh;
    let state = if field.inputs.ensure(s).is_ok() {
        "current"
    } else {
        "historical · inputs have changed"
    };
    Ok((
        format!(
            "{base} · {state} · {} · {} · {} s at {}\n{}/{} · {} · actual {} · {} · compare this workload and boundary before drawing conclusions\nForecast {:.6} Wh · observed {:.6} ± {:.6} Wh · observed minus predicted {:+.6} Wh",
            d.pack.serial,
            d.period,
            d.seconds,
            d.boundary,
            id,
            plan.workload,
            run.recorded,
            run.actual,
            plan.procedure,
            r.total.closing_wh,
            sample.value,
            sample.error,
            error
        ),
        d,
    ))
}
fn assumptions(a: &Day, b: &Day) -> String {
    let changes = [
        (
            "pack installation",
            a.pack.installation != b.pack.installation || a.pack.serial != b.pack.serial,
        ),
        ("starting charge", a.pack.initial_wh != b.pack.initial_wh),
        (
            "usable storage",
            a.pack.minimum_wh != b.pack.minimum_wh || a.pack.capacity_wh != b.pack.capacity_wh,
        ),
        (
            "reserve",
            a.pack.reserve_wh != b.pack.reserve_wh || a.protected_wh != b.protected_wh,
        ),
        (
            "conversion losses",
            a.pack.output_eff != b.pack.output_eff || a.pack.charge_eff != b.pack.charge_eff,
        ),
        (
            "self-discharge",
            a.pack.self_discharge_w != b.pack.self_discharge_w,
        ),
        (
            "power limits",
            a.pack.output_w != b.pack.output_w || a.pack.charge_w != b.pack.charge_w,
        ),
        ("supply", a.offers != b.offers || a.recovered != b.recovered),
        ("outages", a.unavailable != b.unavailable),
        ("duty", a.loads != b.loads),
        ("period", a.period != b.period || a.seconds != b.seconds),
        ("boundary", a.boundary != b.boundary),
    ]
    .into_iter()
    .filter_map(|(name, changed)| changed.then_some(name))
    .collect::<Vec<_>>();
    if changes.is_empty() {
        "Identical service assumptions.".into()
    } else {
        format!("Changed assumptions · {}", changes.join(", "))
    }
}
fn withheld(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    caption(
        w,
        body,
        "For an independent check, use a held-out run for closing storage in Wh including the final reading. Keep a separate service study for each installation.",
    );
    let names = fields(
        w,
        body,
        [
            ("Forecast", "", 120.),
            ("Held-out run", "", 125.),
            ("Replacement forecast", "", 135.),
            ("Repeat run", "", 125.),
        ],
    );
    show(w, body, v, "Withheld service period", move |w, s| {
        let [a, first, b, repeat] = values(w, names);
        let (mut text, before) = against(s, &a, &first)?;
        if !b.is_empty() || !repeat.is_empty() {
            let (other, after) = against(s, &b, &repeat)?;
            if before.pack.serial == after.pack.serial {
                return Err("Identify the exchanged pack and its new observation.".into());
            }
            text.push_str(&format!("\n{other}\n{}", assumptions(&before, &after)));
        }
        Ok(text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supply_comparison_restarts_at_one_charge_and_marks_missing_restart_costs() {
        let mut d = Day {
            period: "morning".into(),
            boundary: "DC bus".into(),
            seconds: 7200.,
            pack: Pack {
                serial: "pack-1".into(),
                installation: "slot/1/0".into(),
                initial_wh: 1.,
                minimum_wh: 0.,
                reserve_wh: 0.,
                capacity_wh: 5.,
                charge_w: 10.,
                output_w: 10.,
                output_eff: 1.,
                charge_eff: 1.,
                self_discharge_w: 0.,
            },
            loads: vec![Draw {
                span: Span::new(0., 3600.),
                unit: "display".into(),
                task: Task::Work,
                origin: "run:work".into(),
                watts: 4.,
            }],
            recovered: vec![],
            offers: vec![],
            unavailable: vec![],
            protected_wh: [0.; 3],
        };
        let c = Sources {
            base: "duty".into(),
            desk: windows("0 3600 4").unwrap(),
            dock: "charger".into(),
            input: "3600 7200 4".into(),
            collector: collection::Collector {
                size: [1., 0.1, 2.],
                currency: "BRL".into(),
                model: [0.01, 0.2, 1., 1.],
                route: "stationary".into(),
            },
        };
        let desk = one_source(c.desk.clone(), d.seconds).unwrap();
        let dock = one_source(windows(&c.input).unwrap(), d.seconds).unwrap();
        let cmp = forecasts(d.clone(), &c, desk, dock).unwrap();
        for (result, served, missed, closing) in [
            (&cmp.desk, 4., 0., 1.),
            (&cmp.pack, 1., 3., 0.),
            (&cmp.dock, 1., 3., 4.),
        ] {
            assert!((result.served_wh - served).abs() < 1e-8);
            assert!((result.missed_wh - missed).abs() < 1e-8);
            assert!((result.closing_wh - closing).abs() < 1e-8);
            assert!(result.residual().abs() < 1e-8);
        }
        assert!(cmp.heading.contains("Wake, Reconnect, Resume"));
        let overlapping = windows("0 3500 2; 3000 3600 3").unwrap();
        assert!(one_source(overlapping, d.seconds).is_err());
        let previous = d.clone();
        d.pack.installation = "slot/2/1".into();
        d.pack.capacity_wh = 4.;
        assert_eq!(
            assumptions(&previous, &d),
            "Changed assumptions · pack installation, usable storage"
        );
    }
}
