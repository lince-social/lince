//! Service planning reads immutable duty observations. Only explicit
//! maintenance actions can affect a physical unit or a stock movement.
use super::{
    Castle, Shared, caption,
    studies::{
        self, Field, Inputs, Key,
        forms::{self, Study},
        jobs::Job,
        records::*,
    },
};
use lince_ailuros_project::{
    acceptance::campaign,
    ledger::day::{Day, Draw, Forecast, Offer, Pack, Span, Task},
    scene,
    session::Session,
    units,
};
use lince_content::{rows::NodeIdx, world::World};
use lince_controls::look;
use serde::{Deserialize, Serialize};
use std::rc::Rc;

mod collection;
mod compare;
mod duty;
mod schedules;
mod inspection;
mod reassign;
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Use {
    span: Span,
    unit: String,
    task: Task,
    origin: String,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Config {
    serial: String,
    period: String,
    boundary: String,
    seconds: f64,
    energy: [f64; 4],
    power: [f64; 2],
    efficiency: [f64; 3],
    guard: [f64; 3],
    outages: Vec<Span>,
    windows: Vec<Offer>,
    work: Vec<Use>,
    ambient: Option<f64>,
}
fn rows<const N: usize>(s: &str) -> Result<Vec<[&str; N]>, String> {
    s.split(';')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|row| {
            row.split_whitespace()
                .collect::<Vec<_>>()
                .try_into()
                .map_err(|_| format!("Expected {N} fields in {row:?}."))
        })
        .collect()
}
fn span(a: &str, b: &str) -> Result<Span, String> {
    Ok(Span::new(forms::number(a)?, forms::number(b)?))
}
fn windows(s: &str) -> Result<Vec<Offer>, String> {
    rows(s)?
        .into_iter()
        .map(|[a, b, w]| {
            Ok(Offer {
                span: span(a, b)?,
                watts: forms::number(w)?,
            })
        })
        .collect()
}
fn interval(span: Span) -> String {
    format!("{} {}", span.from, span.until)
}
fn windows_text(windows: &[Offer]) -> String {
    windows
        .iter()
        .map(|v| format!("{} {}", interval(v.span), v.watts))
        .collect::<Vec<_>>()
        .join("; ")
}
fn installation(s: &Session, serial: &str) -> Result<String, String> {
    let id = s
        .scene()
        .installed_at(serial)
        .ok_or_else(|| format!("Choose an installed unit · {serial}"))?;
    if s.service_phase(id)
        .map_err(|e| e.to_string())?
        .is_some_and(|p| !p.in_service())
    {
        return Err(format!(
            "{serial} is out of service. Complete its exchange in Physical units."
        ));
    }
    let (since, index) = s
        .installation_key(id)
        .ok_or("Missing installation record.")?;
    Ok(format!("{id}/{since}/{index}"))
}
impl Config {
    fn resolve(&self, s: &Session, inputs: &mut Inputs) -> Result<Day, String> {
        inputs.add(s, scene::PATH)?;
        if s.bytes_of(lince_ailuros_project::service::PATH).is_some() {
            inputs.add(s, lince_ailuros_project::service::PATH)?
        }
        let pack = Pack {
            serial: self.serial.clone(),
            installation: installation(s, &self.serial)?,
            initial_wh: self.energy[0],
            minimum_wh: self.energy[1],
            capacity_wh: self.energy[2],
            reserve_wh: self.energy[3],
            charge_w: self.power[0],
            output_w: self.power[1],
            charge_eff: self.efficiency[0],
            output_eff: self.efficiency[1],
            self_discharge_w: self.efficiency[2],
        };
        let mut day = Day {
            period: self.period.clone(),
            boundary: self.boundary.clone(),
            seconds: self.seconds,
            pack,
            protected_wh: self.guard,
            unavailable: self.outages.clone(),
            offers: self.windows.clone(),
            loads: vec![],
            recovered: vec![],
        };
        if !self.work.iter().any(|v| v.origin.starts_with("run:")) {
            return Err(
                "Include the measured duty cycle from at least one acceptance observation.".into(),
            );
        }
        for v in &self.work {
            if !v.span.valid(self.seconds) {
                return Err(format!("{} · check the use interval.", v.unit));
            }
            installation(s, &v.unit)?;
            duty::extend(s, self, v, inputs, &mut day)?;
        }
        day.validate()?;
        Ok(day)
    }
}
#[derive(Serialize, Deserialize)]
struct ResultDay {
    day: Day,
    total: Forecast,
}
impl ResultDay {
    fn inspect(&self, q: &str) -> Result<String, String> {
        Ok(match q {
            "" | "summary" => format!(
                "{} at {} · {} · {}\n{}",
                self.day.pack.serial,
                self.day.pack.installation,
                self.day.period,
                self.day.boundary,
                self.total.summary()
            ),
            "units" => self.total.units(),
            "duty" => self
                .day
                .loads
                .iter()
                .take(40)
                .map(|d| {
                    format!(
                        "{} s · {} · {:?} · {} W · {}",
                        interval(d.span),
                        d.unit,
                        d.task,
                        d.watts,
                        d.origin
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            "tasks" => self
                .total
                .tasks
                .iter()
                .map(|(task, d)| {
                    format!(
                        "{task:?} · {:.5} Wh delivered · {:.5} missed",
                        d.served_wh, d.missed_wh
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            _ => {
                let at = forms::number(q)?;
                self.total
                    .rows
                    .iter()
                    .find(|r| r.span.covers(at))
                    .ok_or("Choose a time within the period in seconds.")?
                    .line()
            }
        })
    }
}
struct Service;
impl Study<12> for Service {
    type Config = Config;
    type Output = ResultDay;
    const KIND: &'static str = "endurance";
    const TITLE: &'static str = "Service study";
    fn parse(
        &self,
        _: &Shared,
        [
            serial,
            period,
            boundary,
            duration,
            energy,
            power,
            efficiency,
            guard,
            outages,
            supply,
            loads,
            temp,
        ]: [String; 12],
    ) -> Result<Config, String> {
        let work = rows(&loads)?
            .into_iter()
            .map(|[a, b, unit, task, source]| {
                Ok(Use {
                    span: span(a, b)?,
                    unit: unit.to_owned(),
                    task: Task::parse(task)?,
                    origin: source.to_owned(),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Config {
            serial,
            period,
            boundary,
            seconds: forms::positive(&duration)?,
            energy: forms::vector(&energy)?,
            power: forms::vector(&power)?,
            efficiency: forms::vector(&efficiency)?,
            guard: forms::vector(&guard)?,
            outages: rows(&outages)?
                .into_iter()
                .map(|[a, b]| span(a, b))
                .collect::<Result<_, _>>()?,
            windows: windows(&supply)?,
            work,
            ambient: if temp.is_empty() {
                None
            } else {
                Some(forms::number(&temp)?)
            },
        })
    }
    fn fields(&self, c: &Config) -> [String; 12] {
        [
            c.serial.clone(),
            c.period.clone(),
            c.boundary.clone(),
            c.seconds.to_string(),
            forms::list(c.energy),
            forms::list(c.power),
            forms::list(c.efficiency),
            forms::list(c.guard),
            c.outages
                .iter()
                .copied()
                .map(interval)
                .collect::<Vec<_>>()
                .join("; "),
            windows_text(&c.windows),
            c.work
                .iter()
                .map(|u| {
                    format!(
                        "{} {} {} {}",
                        interval(u.span),
                        u.unit,
                        format!("{:?}", u.task).to_ascii_lowercase(),
                        u.origin
                    )
                })
                .collect::<Vec<_>>()
                .join("; "),
            c.ambient.map(|v| v.to_string()).unwrap_or_default(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, c: Config) -> Result<Job, String> {
        let mut read = key.inputs(s, [])?;
        let day = c.resolve(s, &mut read)?;
        Ok(Box::new(move || {
            let total = day.run()?;
            key.produce(read, "service-day/1", ResultDay { day, total }, vec![])
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Config,
        f: &Field<ResultDay>,
        q: &str,
    ) -> Result<String, String> {
        f.data.inspect(q)
    }
}

fn study(s: &Session, id: &str) -> Result<Field<ResultDay>, String> {
    let k = Key::new(Service::KIND, id)?;
    let f = k.result::<ResultDay>(s)?;
    if f.producer != "service-day/1"
        || installation(s, &f.data.day.pack.serial)? != f.data.day.pack.installation
    {
        return Err("Recalculate for the current pack installation.".into());
    }
    f.data.day.validate()?;
    Ok(f)
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    section(w, body, v, "Service study", |w, panel, v| {
        compare::controls(w, panel, v);
        schedules::controls(w, panel, v);
        inspection::controls(w, panel, v);
        reassign::controls(w, panel, v);
        section(w, panel, v, "Receive recovered stock", |w, page, v| {
            let [removed] = fields(w, page, [("Confirm removed serial", "", 150.)]);
            show(w, page, v, "Observed removal", move |w, s| {
                let m = s
                    .confirmed_recovery(&string(w, removed))
                    .map_err(|e| e.to_string())?;
                Ok(format!(
                    "One module · {} · removed at {} Unix s. Confirm only after physical receipt.",
                    m.installation, m.at_s
                ))
            });
            let v = v.clone();
            crate::driver::inventory_ledger::live::recovery(
                w,
                page,
                Box::new(move |w| {
                    let shared = v
                        .shared(w)
                        .ok_or("Open the project containing the removal.")?;
                    let s = shared.session.borrow();
                    let serial = string(w, removed);
                    let m = s.confirmed_recovery(&serial).map_err(|e| e.to_string())?;
                    let at = i64::try_from(m.at_s)
                        .ok()
                        .and_then(|i| i.checked_mul(1_000_000))
                        .ok_or("Removal time is outside the inventory clock.")?;
                    if at > nucleus::execution::now().timestamp_micros() {
                        return Err("Confirm the physical receipt after removal.".into());
                    }
                    let key = format!("{}\n{}\n{}", m.installation, serial, m.at_s);
                    let digest = lince_ailuros_project::session::sha256_hex(key.as_bytes());
                    Ok((serial, format!("ailuros-recovery-{digest}"), at))
                }),
            );
        });
        let f = forms::panel(
            w,
            panel,
            v,
            Service,
            &[
                "Use seconds from the start of the period. Each charge window gives start, end and W separated by spaces. For outages give start and end. Separate rows with semicolons.",
                "Each duty row gives start, end, installed serial, task and origin separated by spaces. Choose run:NAME for a measured trace, phase:NAME for timeline demand, clock:NAME:device.port for a coupled W or cumulative J output or travel:NAME for a powered study. A trace repeats from its first reading, clipping the final occurrence.",
                "Use work, travel, standby, sleep, wake, reconnect, resume, video, optional, stop, shutdown or save. Inspect units, tasks, duty, summary or a time in seconds.",
            ],
            [
                ("Installed pack serial", "", 150.),
                ("Observed period", "", 180.),
                ("Energy boundary", "", 200.),
                ("Period s", "86400", 105.),
                ("Opening, floor, capacity, reserve Wh", "", 210.),
                ("Max charge, discharge W", "", 145.),
                ("Charge η, discharge η, self-loss W", "", 190.),
                ("Stop, shutdown, save Wh", "0,0,0", 155.),
                ("Pack unavailable s", "", 220.),
                ("Charge windows s s W", "", 240.),
                ("Intervals of use", "", 335.),
                ("Ambient °C", "", 100.),
            ],
            "summary",
        );
        let [serial, second] = fields(
            w,
            panel,
            [("Inspect serial", "", 150.), ("Compare study", "", 135.)],
        );
        show(
            w,
            panel,
            v,
            "Installation and service history",
            move |w, s| {
                let serial = string(w, serial);
                let serial = if serial.is_empty() {
                    string(w, f.entries[0])
                } else {
                    serial
                };
                let mut history = units::describe(s.scene(), &serial);
                for (_, visit) in lince_ailuros_project::ledger::maintenance::history(s, &serial)? {
                    history.push(visit.line())
                }
                if let Some(t) = lince_ailuros_project::ledger::transfer::latest(s,&serial)? {
                    history.push(t.summary());
                }
                if history.is_empty() {
                    return Err("Choose a current or previous physical unit.".into());
                }
                Ok(history.join("\n"))
            },
        );
        show(w, panel, v, "Delivered and missed by unit", move |w, s| {
            let id = string(w, f.id);
            let first = study(s, &id)?;
            let mut result = format!(
                "{id} · {}\n{}",
                first.data.total.units(),
                first.data.total.summary()
            );
            let other = string(w, second);
            if !other.is_empty() {
                let b = study(s, &other)?;
                result.push_str(&format!(
                    "\n{other} · {}\n{}",
                    b.data.total.units(),
                    b.data.total.summary()
                ));
                if b.data.day.loads != first.data.day.loads
                    || b.data.day.seconds != first.data.day.seconds
                    || b.data.day.boundary != first.data.day.boundary
                {
                    result.push_str(
                        "\nDifferent workload, boundaries or duration. Compare these separately.",
                    )
                }
            }
            Ok(result)
        });
    })
}
