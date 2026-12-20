//! Scheduling is separate from dispatch and stock management. No live
//! delegate exists on this path.
use super::*;
use crate::driver::ailuros_project::{project, shared_of};
use lince_ailuros_project::ledger::{
    maintenance,
    policy::{self, Change, OptionReport},
};
use lince_life::karma::ailuros::service as karma;
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Schedule {
    base: String,
    frames: String,
    delay: String,
    dock: String,
    swap: String,
    initial: String,
    assumptions: String,
}
#[derive(Serialize, Deserialize)]
struct StudyResult {
    base: OptionReport,
    choices: BTreeMap<String, Result<OptionReport, String>>,
    assumptions: String,
}
impl StudyResult {
    fn describe(&self, key: &str) -> Result<String, String> {
        let one = |name: &str, x: &Result<OptionReport, String>| match x {
            Ok(o) => o.summary(),
            Err(e) => format!("{name} · {e}"),
        };
        if key == "all" || key.is_empty() {
            return Ok(format!(
                "{}\n{}\n{}",
                self.assumptions,
                self.base.summary(),
                self.choices
                    .iter()
                    .map(|(k, v)| one(k, v))
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
        Ok(one(
            key,
            self.choices
                .get(key)
                .ok_or("Select video, postpone, dock, exchange or all.")?,
        ))
    }
    fn proposal(&self, key: &str) -> Result<String, String> {
        self.choices
            .get(key)
            .ok_or("Choose one available schedule.")?
            .as_ref()
            .map_err(Clone::clone)?
            .proposal(&self.base, &self.assumptions)
    }
}
fn dock(
    s: &Session,
    c: &Config,
    d: &Day,
    spec: &str,
    inputs: &mut Inputs,
) -> Result<Change, String> {
    let [a, b, end, watts, unit, run] = spec
        .split_whitespace()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(
            |_| "Price the return with start, arrival, departure, dock W, serial and measured run.",
        )?;
    installation(s, unit)?;
    let span = span(a, b)?;
    let charge = Offer {
        span: Span::new(span.until, forms::number(end)?),
        watts: forms::positive(watts)?,
    };
    if !span.valid(d.seconds) || !charge.span.valid(d.seconds) {
        return Err("Use an in-period return and docking interval.".into());
    }
    let u = Use {
        span,
        unit: unit.into(),
        origin: format!("run:{run}"),
        task: Task::Travel,
    };
    let mut day = d.clone();
    day.loads.clear();
    duty::extend(s, c, &u, inputs, &mut day)?;
    Ok(Change::Return {
        leg: day.loads,
        charge,
    })
}
fn exchange(
    s: &Session,
    spec: &str,
    settings: &str,
    inputs: &mut Inputs,
) -> Result<Change, String> {
    let [a, b, id] = spec
        .split_whitespace()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "Choose exchange start, end and spare inspection.")?;
    let (visit, _) = maintenance::read(s, id)?;
    inputs.add(s, &maintenance::Visit::path(id))?;
    let closed = s
        .confirmed_recovery(&visit.serial)
        .map_err(|e| e.to_string())?;
    if visit.installation != closed.installation || visit.at > closed.at_s {
        return Err("Choose a capacity reading from the spare's last fitting.".into());
    }
    let [
        initial_wh,
        minimum_wh,
        reserve_wh,
        charge_w,
        output_w,
        charge_eff,
        output_eff,
        self_discharge_w,
    ] = forms::vector(settings)?;
    let replacement = Pack {
        serial: visit.serial,
        installation: format!("proposed after {}", visit.installation),
        capacity_wh: visit
            .capacity_wh
            .ok_or("Measure the spare's capacity before planning an exchange.")?,
        initial_wh,
        minimum_wh,
        reserve_wh,
        charge_w,
        output_w,
        charge_eff,
        output_eff,
        self_discharge_w,
    };
    Ok(Change::Exchange {
        window: span(a, b)?,
        replacement,
    })
}
struct Options;
impl Study<7> for Options {
    type Config = Schedule;
    type Output = StudyResult;
    const KIND: &'static str = "schedule";
    const TITLE: &'static str = "Service schedules";
    const BUDGET_MS: u64 = 12_000;
    fn parse(
        &self,
        _: &Shared,
        [base, frames, delay, dock, swap, initial, assumptions]: [String; 7],
    ) -> Result<Schedule, String> {
        campaign::label("service assumptions", &assumptions)?;
        Ok(Schedule {
            base,
            frames,
            delay,
            dock,
            swap,
            initial,
            assumptions,
        })
    }
    fn fields(&self, c: &Schedule) -> [String; 7] {
        [
            c.base.clone(),
            c.frames.clone(),
            c.delay.clone(),
            c.dock.clone(),
            c.swap.clone(),
            c.initial.clone(),
            c.assumptions.clone(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, c: Schedule) -> Result<Job, String> {
        let f = study(s, &c.base)?;
        let config = f.key.read::<Config>(s)?;
        let mut inputs = key.inputs(s, [f.key.output()])?;
        inputs.include(&f.inputs)?;
        let day = f.data.day;
        campaign::label("service assumptions", &c.assumptions)?;
        let assumptions = format!(
            "Workload {} · {} · {} s · {} · starting {} Wh in {} · {} Wh reserve · protected Wh for stopping, shutdown and saving {:?} · {}",
            c.base,
            day.period,
            day.seconds,
            day.boundary,
            day.pack.initial_wh,
            day.pack.serial,
            day.pack.reserve_wh,
            day.protected_wh,
            c.assumptions
        );
        let candidates = [
            (
                "video",
                forms::vector(&c.frames).map(|[original, proposed, fixed_fraction]| {
                    Change::Video {
                        original,
                        proposed,
                        fixed_fraction,
                    }
                }),
            ),
            (
                "postpone",
                forms::positive(&c.delay).map(|by_s| Change::Defer { by_s }),
            ),
            ("dock", dock(s, &config, &day, &c.dock, &mut inputs)),
            ("exchange", exchange(s, &c.swap, &c.initial, &mut inputs)),
        ];
        Ok(Box::new(move || {
            let base = policy::unchanged(&day)?;
            let choices = candidates
                .into_iter()
                .map(|(k, v)| {
                    (
                        k.to_string(),
                        v.and_then(|change| policy::project(&day, change)),
                    )
                })
                .collect();
            key.produce(
                inputs,
                "endurance-policy/1",
                StudyResult {
                    base,
                    choices,
                    assumptions,
                },
                vec![],
            )
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Schedule,
        f: &Field<StudyResult>,
        q: &str,
    ) -> Result<String, String> {
        f.data.describe(q)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    study: String,
    option: String,
    digest: String,
    text: String,
    adopted: bool,
}
fn offer(
    w: &mut World,
    shared: &Rc<Shared>,
    id: &str,
    option: String,
    record: &str,
) -> Result<String, String> {
    let source = Key::new(Options::KIND, id)?;
    let target = Key::new("schedule-decision", record)?;
    let s = shared.session.borrow();
    if s.bytes_of(&target.path()).is_some() {
        return Err("Keep the previous decision and choose a fresh decision name.".into());
    }
    let field = source.result::<StudyResult>(&s)?;
    if field.producer != "endurance-policy/1" {
        return Err("Review the schedule producer.".into());
    }
    let mut pins = field.inputs;
    pins.add(&s, &source.output())?;
    let digest = pins.0[&source.output()].clone();
    let text = format!(
        "{} · {} · {}\n{}",
        s.display(),
        id,
        option,
        field.data.proposal(&option)?
    );
    drop(s);
    let weak = Rc::downgrade(shared);
    karma::offer(
        w,
        karma::Proposal {
            text: text.clone(),
            decide: Box::new(move |w, adopted| {
                let view = weak
                    .upgrade()
                    .ok_or("The project closed. Review a new proposal.")?;
                if !shared_of(w, &view.project).is_some_and(|now| Rc::ptr_eq(&now, &view)) {
                    return Err("The project changed. Review its current schedule.".into());
                }
                let mut s = view.session.borrow_mut();
                pins.ensure(&s)?;
                if s.bytes_of(&target.path()).is_some() {
                    return Err("This decision was already recorded.".into());
                }
                let decision = Decision {
                    study: source.id.clone(),
                    option: option.clone(),
                    digest: digest.clone(),
                    text: text.clone(),
                    adopted,
                };
                let edit = target.edit(&decision)?;
                let preview = s.preview(&edit).map_err(|e| e.to_string())?;
                s.apply(preview).map_err(|e| e.to_string())?;
                *view.work.contents.borrow_mut() = project::staged_contents(&s);
                drop(s);
                view.changed(w);
                Ok(format!(
                    "{} · decision {} recorded. No action dispatched.\n{}",
                    if adopted {
                        "Adopted for manual use"
                    } else {
                        "Declined"
                    },
                    target.id,
                    text
                ))
            }),
        },
    );
    Ok("Review the proposed schedule in Karma under Ailuros Signals.".into())
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    section(w, body, v, "Compare schedule changes", |w, panel, v| {
        let f = forms::panel(
            w,
            panel,
            v,
            Options,
            &[
                "Compare alternatives against one service study. Leave unavailable choices blank. Enter positive stop, shutdown and save reserves in the service study before offering a choice.",
                "For return give start s, arrival s, departure s, dock W, travel unit serial and run name. For exchange give start s, end s and a capacity inspection of a removed spare.",
                "Spare settings are opening Wh, floor Wh, reserve Wh, maximum charge W, output W, charging efficiency, output efficiency and self-discharge W.",
                "Inspect all, video, postpone, dock or exchange.",
            ],
            [
                ("Service study", "", 130.),
                ("Current fps, proposed fps, fixed fraction", "", 180.),
                ("Delay optional work s", "", 120.),
                ("Dock trip", "", 250.),
                ("Exchange", "", 210.),
                ("Spare settings", "", 230.),
                ("Schedule assumptions", "", 260.),
            ],
            "all",
        );
        let [opt, id] = fields(
            w,
            panel,
            [("Offer choice", "", 125.), ("Decision name", "", 140.)],
        );
        let ask = v.clone();
        look::button(w, panel, "Offer schedule in Karma", move |w| {
            let Some(shared) = ask.shared(w) else {
                return ask.say(w, "Open the project first.");
            };
            let [study, option, record] = values(w, [f.id, opt, id]);
            let answer = offer(w, &shared, &study, option, &record).unwrap_or_else(|e| e);
            ask.say(w, answer)
        });
        show(w, panel, v, "Schedule decision", move |w, s| {
            let d = Key::new("schedule-decision", &string(w, id))?.read::<Decision>(s)?;
            let k = Key::new(Options::KIND, &d.study)?;
            let state = if s
                .sources()
                .get(&k.output())
                .is_some_and(|r| r.digest == d.digest)
                && k.result::<StudyResult>(s).is_ok()
            {
                "current"
            } else {
                "historical"
            };
            Ok(format!(
                "{} · {state}\n{}",
                if d.adopted { "Adopted" } else { "Declined" },
                d.text
            ))
        });
    })
}
