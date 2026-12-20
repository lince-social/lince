//! Optional Co-Simulation comparison inside the coupled experiment.
//! Inspecting a model, keeping its port map, and executing it are three
//! separate actions. Authorization is never inferred from a project file.
mod feedback;
mod inspect;
mod plot;
mod trial;

use super::{Castle, Fields, Session};
use crate::driver::ailuros_project as app;
use app::studies::{Key, forms, jobs, records};
use inspect::Candidate;
pub(in crate::driver::ailuros_project) use inspect::{State, granted};
use lince_ailuros_project::{
    fmi::{
        package,
        thermal::{Mapping, Settings, Trace},
    },
    session::Edit,
};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_worker::Cancel;
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};
use trial::{Batch, Experiment, Plan, Sequence, Series, Trial};

#[derive(Clone, Copy)]
struct Form {
    source: Fields,
    name: NodeIdx,
    ports: [NodeIdx; 2],
    params: NodeIdx,
    sequence: NodeIdx,
    selected: NodeIdx,
    run_view: NodeIdx,
    warning_page: NodeIdx,
    heat: [NodeIdx; 3],
    time: [NodeIdx; 3],
    authority: NodeIdx,
}

impl Form {
    fn key(self, w: &mut World) -> Result<Key, String> {
        Key::new("fmi", &records::string(w, self.name))
    }
    fn settings(self, w: &mut World, s: &Session) -> Result<Settings, String> {
        let [initial, capacity, tolerance] = records::values(w, self.heat);
        let [origin, step, off] = records::values(w, self.time);
        let source = self.source.source(w, s)?;
        Ok(Settings {
            source,
            initial_k: forms::number(&initial)?,
            capacity_j_k: forms::positive(&capacity)?,
            tolerance_k: forms::positive(&tolerance)?,
            origin_ns: origin
                .parse()
                .map_err(|_| "Use absolute whole nanoseconds")?,
            interval_ms: step
                .parse()
                .map_err(|_| "Use a positive whole interval in ms")?,
            switch_off_ms: if off.is_empty() {
                None
            } else {
                Some(
                    off.parse()
                        .map_err(|_| "Use whole milliseconds for switch off")?,
                )
            },
        })
    }
    fn mapping(self, w: &mut World) -> Result<Mapping, String> {
        let [power, temperature] = records::values(w, self.ports);
        let mut parameters = BTreeMap::new();
        let raw = records::string(w, self.params);
        if !raw.is_empty() {
            for pair in raw.split(',') {
                let (name, value) = pair
                    .split_once('=')
                    .ok_or("Use name=value pairs separated by commas")?;
                let name = name.trim();
                if name.is_empty()
                    || parameters
                        .insert(name.into(), forms::number(value.trim())?)
                        .is_some()
                {
                    return Err("Name each parameter once".into());
                }
            }
        }
        Ok(Mapping {
            power,
            temperature,
            parameters,
        })
    }
    fn prepare(self, w: &mut World, s: &Session, c: &Candidate) -> Result<Batch, String> {
        let key = self.key(w)?;
        let sequence = Sequence::read(&records::string(w, self.sequence))?;
        let mut runs = vec![];
        let mut plan = Plan {
            sequence,
            runs: vec![],
        };
        let mapping = self.mapping(w)?;
        let authority = records::string(w, self.authority);
        for settings in sequence.settings(&self.settings(w, s)?)? {
            let (experiment, reference, binding) =
                Experiment::plan(&key.id, s, c, settings, mapping.clone(), authority.clone())?;
            plan.runs.push(experiment.clone());
            runs.push(Trial {
                archive: c.archive.clone(),
                experiment,
                binding,
                reference,
            });
        }
        plan.first()?;
        Ok(Batch {
            plan,
            key,
            runs,
            baseline: None,
        })
    }
    fn load(self, w: &mut World, exp: &Experiment) {
        let a = &exp.settings;
        let p = &exp.map;
        let params = p
            .parameters
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        for (field, text) in [
            (self.ports[0], p.power.clone()),
            (self.ports[1], p.temperature.clone()),
            (self.params, params),
            (self.heat[0], a.initial_k.to_string()),
            (self.heat[1], a.capacity_j_k.to_string()),
            (self.heat[2], a.tolerance_k.to_string()),
            (self.time[0], a.origin_ns.to_string()),
            (self.time[1], a.interval_ms.to_string()),
            (
                self.time[2],
                a.switch_off_ms.map(|ms| ms.to_string()).unwrap_or_default(),
            ),
            (self.source.values, a.source.numbers()),
            (
                self.source.recording,
                a.source.recording.clone().unwrap_or_default(),
            ),
            (self.authority, exp.authority.clone()),
        ] {
            w.set_field_text(field, &text)
        }
    }
    fn job(
        self,
        w: &mut World,
        v: &Castle,
        s: &Session,
        repeat: bool,
    ) -> Result<(Batch, app::studies::Inputs), String> {
        let saved = self.key(w)?.read::<Plan>(s)?;
        let first = saved.first()?;
        let c = v.external.candidate().map_err(|_| {
            if package::kept(s, &first.sha256).is_ok() {
                "Inspect packaged FMU before authorizing a run".to_string()
            } else {
                format!("Rerun unavailable · add model SHA-256 {}", first.sha256)
            }
        })?;
        if c.digest != first.sha256 {
            return Err(format!("Wrong archive. Restore SHA-256 {}", first.sha256));
        }
        package::check_run(s, &c.model, &self.key(w)?.id)?;
        let mut batch = self.prepare(w, s, &c)?;
        if batch.plan != saved {
            return Err(
                "The ports, inputs or reviewed use changed. Connect external ports first.".into(),
            );
        }
        let inputs = batch
            .key
            .inputs(s, first.settings.source.recording.clone())?;
        // Preserve the first result for the same frozen inputs even when
        // the operator presses Run a second time. A failed repeat cannot
        // replace the last complete pair.
        if repeat || s.bytes_of(&batch.key.output()).is_some() {
            let prior = batch.key.historical::<Series>(s)?;
            if repeat || prior.inputs.ensure(s).is_ok() {
                if prior.inputs != inputs
                    || !prior.points.is_empty()
                    || prior.data.verify()? != saved
                    || prior.producer != prior.data.producer()?
                {
                    return Err(
                        "Repeat needs the original connection, recording and complete result"
                            .into(),
                    );
                }
                batch.baseline = Some(prior.data);
            }
        }
        Ok((batch, inputs))
    }
}

fn action(
    w: &mut World,
    parent: NodeIdx,
    v: &Rc<Castle>,
    label: &'static str,
    act: impl Fn(&mut World, &Rc<Castle>, &Rc<app::Shared>) -> Result<(), String> + 'static,
) {
    let view = v.clone();
    look::button(w, parent, label, move |w| {
        let Some(shared) = view.shared(w) else {
            return view.say(w, "Open a project first");
        };
        if let Err(why) = act(w, &view, &shared) {
            view.say(w, format!("{label} refused · {why}"))
        }
    });
}

fn inspection(w: &mut World, section: NodeIdx, v: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let view = v.clone();
    look::button(w, row, "Add external model", move |w| {
        inspect::choose(w, &view)
    });
    action(w, row, v, "Remove local FMU", move |w, v, _| {
        v.external.disconnect();
        v.external.changed(w);
        v.say(
            w,
            "Local model disconnected. Stored results remain available.",
        );
        Ok(())
    });
    let page = forms::input(w, row, "Variable page", "1", 55.);
    let view = v.clone();
    app::value(w, section, "External model", move |w| {
        let _ = w.get(view.attached);
        let _ = w.get(view.external.version);
        Arc::from(
            view.external
                .candidate()
                .map(|c| c.header())
                .unwrap_or_else(|_| {
                    "No external model selected · native experiments available".into()
                }),
        )
    });
    let view = v.clone();
    app::value(w, section, "External variables", move |w| {
        let _ = w.get(view.attached);
        let _ = w.get(view.external.version);
        let page = forms::text(w, page).trim().parse().unwrap_or(0);
        Arc::from(
            view.external
                .candidate()
                .and_then(|c| c.variables(page))
                .unwrap_or_else(|e| e),
        )
    });
}

fn results(w: &mut World, section: NodeIdx, v: &Rc<Castle>, form: Form) {
    let graph = w.signal(None::<Arc<Trace>>);
    let display = v.clone();
    let note = w.signal(Arc::<str>::from("No comparison"));
    w.effect(move |w| {
        let _ = w.get(display.external.version);
        let name = forms::text(w, form.name);
        let loaded = (|| -> Result<(String, Trace), String> {
            let shared = display.shared(w).ok_or("Open a project first")?;
            let _ = w.get(shared.turn);
            if let Some((t, inputs)) = display.external.native.borrow().as_ref() {
                for id in [form.source.values, form.source.recording] {
                    let _ = w.field_value(id);
                }
                let s = shared.session.borrow();
                let current = inputs.ensure(&s).is_ok()
                    && form.settings(w, &s).ok().as_ref() == Some(&t.settings);
                return Ok((
                    if current {
                        "Native housing · network solver · insulated body".into()
                    } else {
                        "Previous native run · inputs changed".into()
                    },
                    t.clone(),
                ));
            }
            let key = Key::new("fmi", name.trim())?;
            let s = shared.session.borrow();
            let field = key.historical::<Series>(&s)?;
            let plan = field.data.verify()?;
            if field.producer != field.data.producer()? || !field.points.is_empty() {
                return Err("Unknown thermal trace producer or unexpected samples".into());
            }
            let series = field.data;
            let selected = forms::text(w, form.selected)
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|i| i.checked_sub(1));
            let repeated = match forms::text(w, form.run_view).trim() {
                "original" => false,
                "repeat" => true,
                _ => return Err("Choose original or repeat for the comparison trace".into()),
            };
            let page = forms::text(w, form.warning_page)
                .trim()
                .parse()
                .unwrap_or(0);
            let report = series.select(
                selected.ok_or("Choose a comparison run starting at 1")?,
                repeated,
            )?;
            let which = if repeated {
                "Latest repeat"
            } else {
                "Original"
            };
            let basis = if field.inputs.ensure(&s).is_err()
                || key.read::<Plan>(&s).as_ref() != Ok(&plan)
                || key
                    .inputs(&s, plan.first()?.settings.source.recording.clone())
                    .as_ref()
                    != Ok(&field.inputs)
            {
                "Historical · inputs changed"
            } else if !series.current() {
                "Historical · solver version changed"
            } else {
                "Recorded comparison"
            };
            let availability = if display
                .external
                .candidate()
                .is_ok_and(|c| c.digest == report.experiment.sha256)
            {
                "Archive matched · review use before running".to_owned()
            } else if package::kept(&s, &report.experiment.sha256).is_ok() {
                "Archive in project · choose Inspect packaged FMU before running".to_owned()
            } else {
                format!(
                    "Rerun unavailable · add model SHA-256 {}",
                    report.experiment.sha256
                )
            };
            Ok((
                format!(
                    "{basis} · {availability}\nOriginal runs\n{}\n{}\n{which} · {}",
                    series.summary(),
                    series.repeat_text(),
                    report.summary(page)
                ),
                report.trace.clone(),
            ))
        })();
        match loaded {
            Ok((text, t)) => {
                w.set(note, Arc::from(text));
                w.set(graph, Some(Arc::new(t)))
            }
            Err(e) => {
                w.set(note, Arc::from(e));
                w.set(graph, None)
            }
        }
    });
    app::value(w, section, "FMI comparison", move |w| w.get(note));
    plot::chart(w, section, graph);
}

pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>, source: Fields) {
    let section = app::group(w, body, "External housing comparison");
    look::paragraph(
        w,
        section,
        look::SMALL,
        look::MUTED,
        "The loop above supplies its solved loss in watts. Compare one insulated body with a second model using the same held inputs. Leave switch off blank for a constant load. Inspection never runs the model.",
    );
    inspection(w, section, v);
    let [name, params] = records::fields(
        w,
        section,
        [
            ("FMI experiment", "housing", 120.),
            ("FMU parameters", "", 240.),
        ],
    );
    let [sequence, selected] = records::fields(
        w,
        section,
        [
            ("Comparison sequence", "single", 125.),
            ("Comparison run", "1", 68.),
        ],
    );
    let [run_view, warning_page] = records::fields(
        w,
        section,
        [
            ("Comparison trace", "original", 105.),
            ("Warning page", "1", 70.),
        ],
    );
    let form = Form {
        run_view,
        warning_page,
        sequence,
        selected,
        source,
        name,
        params,
        ports: records::fields(
            w,
            section,
            [
                ("FMU power input W", "power", 156.),
                ("FMU temperature output K", "temperature", 156.),
            ],
        ),
        heat: records::fields(
            w,
            section,
            [
                ("Initial housing K", "300", 94.),
                ("Housing capacity J/K", "10", 102.),
                ("Temperature tolerance K", "0.001", 104.),
            ],
        ),
        time: records::fields(
            w,
            section,
            [
                ("FMI origin ns", "0", 135.),
                ("Communication ms", "100", 86.),
                ("Switch off ms", "", 86.),
            ],
        ),
        authority: records::fields(w, section, [("Local execution authority", "", 370.)])[0],
    };
    look::paragraph(
        w,
        section,
        look::SMALL,
        look::MUTED,
        "Choose single for one interval, rates for 100, 50 and 25 ms, or both for those three intervals with a held load followed by a switch at 350 ms. Specify parameters in declared units, for example capacity=10. Record a public reference to the approval for local execution. Keep any confidential terms separate. Authorize and run executes this exact FMU in a confined worker. A saved connection never starts code. Repeat keeps the original and latest complete run. Choose original or repeat to inspect the values, versions and warnings.",
    );
    let row = look::wrap_row(w, section);
    action(w, row, v, "Run native housing", move |w, v, shared| {
        let s = shared.session.borrow();
        let t = form.settings(w, &s)?.reference(&s)?;
        let mut inputs = app::studies::Inputs::default();
        if let Some(path) = &t.settings.source.recording {
            inputs.add(&s, path)?
        }
        drop(s);
        v.external.native.replace(Some((t, inputs)));
        v.external.changed(w);
        v.say(w, "Native housing completed without an FMU");
        Ok(())
    });
    action(w, row, v, "Connect external ports", move |w, v, shared| {
        let c = v.external.candidate()?;
        let s = shared.session.borrow();
        let batch = form.prepare(w, &s, &c)?;
        let mut edits = Vec::new();
        if let Some(edit) = package::register(&s, &c.model, &batch.key.id)? {
            edits.push(edit);
        }
        if batch.key.read::<Plan>(&s).as_ref() != Ok(&batch.plan) {
            edits.push(batch.key.edit(&batch.plan)?);
        }
        drop(s);
        if edits.is_empty() {
            v.say(w, "Saved connection and inventory already match this model");
            return Ok(());
        }
        app::apply_edit(w, v, shared, "Connect external ports", Edit::Batch(edits));
        Ok(())
    });
    action(
        w,
        row,
        v,
        "Load external connection",
        move |w, v, shared| {
            let plan = form.key(w)?.read::<Plan>(&shared.session.borrow())?;
            let exp = plan.first()?;
            form.load(w, exp);
            w.set_field_text(form.sequence, plan.sequence.name());
            w.set_field_text(form.selected, "1");
            w.set_field_text(form.run_view, "original");
            w.set_field_text(form.warning_page, "1");
            v.external.native.take();
            v.external.changed(w);
            v.say(
                w,
                format!("Loaded connection · {}. No FMU was executed.", exp.text()),
            );
            Ok(())
        },
    );
    action(w, row, v, "Keep reviewed FMU", move |w, v, shared| {
        let s = shared.session.borrow();
        let plan = form.key(w)?.read::<Plan>(&s)?;
        let c = v.external.candidate()?;
        if c.digest != plan.first()?.sha256 {
            return Err("Choose the archive saved in this connection".into());
        }
        let edit = package::keep(&s, &c.model, &c.archive)?;
        drop(s);
        app::apply_edit(w, v, shared, "Keep reviewed FMU", edit);
        Ok(())
    });
    action(w, row, v, "Inspect packaged FMU", move |w, v, shared| {
        let s = shared.session.borrow();
        let plan = form.key(w)?.read::<Plan>(&s)?;
        let archive = Arc::<[u8]>::from(package::kept(&s, &plan.first()?.sha256)?);
        drop(s);
        inspect::stored(w, v, archive);
        Ok(())
    });
    for (label, repeat) in [
        ("Authorize and run FMU", false),
        ("Authorize repeat FMU", true),
    ] {
        action(w, row, v, label, move |w, v, shared| {
            if v.external
                .cancel
                .borrow()
                .as_ref()
                .is_some_and(|c| Arc::strong_count(c) > 1)
            {
                return Err("This view already has an active comparison".into());
            }
            let (trial, inputs) = form.job(w, v, &shared.session.borrow(), repeat)?;
            let cancel = Arc::new(Cancel::new().map_err(|e| e.to_string())?);
            let gate = cancel.clone();
            v.external.cancel.replace(Some(cancel.clone()));
            v.external.native.take();
            v.external.changed(w);
            jobs::submit_if(
                w,
                v,
                shared,
                "FMI comparison",
                190_000 * trial.runs.len() as u64,
                move || trial.run(inputs, cancel),
                move || !gate.is_cancelled(),
            );
            Ok(())
        });
    }
    action(w, row, v, "Cancel FMU run", move |w, v, _| {
        v.external.stop();
        v.say(w, "Cancellation requested · previous complete result kept");
        Ok(())
    });
    records::show(w, section, v, "External connections", move |w, s| {
        let key = Key::new("fmi", forms::text(w, name).trim())?;
        key.read::<Plan>(s)?.text()
    });
    records::show(w, section, v, "FMU inventory", move |w, s| {
        let plan = Key::new("fmi", forms::text(w, name).trim())?.read::<Plan>(s)?;
        let hash = &plan.first()?.sha256;
        let id = package::id(hash);
        let status = if package::kept(s, hash).is_ok() {
            format!("Intact archive at {}", package::path(hash))
        } else {
            "Archive external · accept incorporation in Project → Dependencies before using Keep reviewed FMU".into()
        };
        let decision = match s.review().decision(&id) {
            Some(d) if d.accepted => "accepted",
            Some(_) => "refused",
            None => "pending",
        };
        Ok(format!("{id} · decision {decision} · {status}"))
    });
    results(w, section, v, form);
    feedback::controls(w, section, v, form);
}
