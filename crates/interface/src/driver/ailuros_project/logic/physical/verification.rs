//! Keep the raw worker reports, projected die geometry, source inputs
//! and circuit claims together for reopening and independent review.
use super::*;
use chip::verification::{Frozen, Report, power::Budget};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub study: String,
    pub budget: Budget,
}
pub(super) struct Verify;
pub(super) fn freeze(s: &Session, c: &Config) -> Result<Frozen, String> {
    let (saved, plan, read) = jobs::input(s, &c.study)?;
    let work = Key::new(Native::KIND, &saved.case.measured)?
        .read::<Spec>(s)?
        .vectors(s)?;
    Frozen::read(s, &c.study, &saved.choice, plan, read, work, c.budget)
}
impl Study<7> for Verify {
    type Config = Config;
    type Output = Report;
    const KIND: &'static str = "silicon-review";
    const TITLE: &'static str = "Silicon review";
    const BUDGET_MS: u64 = 180_000;
    fn parse(
        &self,
        _: &Shared,
        [study, ambient, theta, rail, load, reserve, limit]: [String; 7],
    ) -> Result<Config, String> {
        campaign::name(&study)?;
        let budget = Budget {
            ambient_c: forms::number(&ambient)?,
            k_per_w: forms::number(&theta)?,
            power_mw: forms::number(&rail)?,
            output_load_ff: forms::number(&load)?,
            reserve_percent: forms::number(&reserve)?,
            junction_limit_c: forms::number(&limit)?,
        };
        budget.check()?;
        Ok(Config { study, budget })
    }
    fn fields(&self, c: &Config) -> [String; 7] {
        let b = c.budget;
        [
            c.study.clone(),
            b.ambient_c.to_string(),
            b.k_per_w.to_string(),
            b.power_mw.to_string(),
            b.output_load_ff.to_string(),
            b.reserve_percent.to_string(),
            b.junction_limit_c.to_string(),
        ]
    }
    fn prepare(&self, s: &Session, k: Key, c: Config) -> Result<Job, String> {
        let analysis = freeze(s, &c)?;
        let mut inputs = k.inputs(s, [])?;
        inputs.include(&Inputs(analysis.inputs.0.clone()))?;
        Ok(Box::new(move || {
            let report = analysis.compare()?;
            let text = report.summary();
            let mut output = k.produce(inputs, "silicon-review/1", report, vec![])?;
            let path = chip::product(
                &c.study,
                "verification",
                &format!("comparison-{}.txt", k.id),
            )?;
            output.files.push((path, text.into_bytes()));
            Ok(output)
        }))
    }
    fn inspect(
        &self,
        s: &Session,
        c: &Config,
        r: &Field<Report>,
        q: &str,
    ) -> Result<String, String> {
        if c.study != r.data.study {
            return Err("Review the block identity.".into());
        }
        match q {
            "" | "summary" => Ok(r.data.summary()),
            "activity" => Ok(r
                .data
                .activity
                .as_ref()
                .map(|a| {
                    a.transitions
                        .iter()
                        .map(|(n, k)| format!("{n} · {k} rises / {} cycles", a.pairs))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_else(|| "Resolve connectivity first.".into())),
            _ => r.data.inspect(s, q),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Trace {
    pub study: String,
    review: String,
    pub gate: Option<String>,
    pub at: [u32; 2],
    pub details: String,
    pub inputs: Inputs,
}

fn choose(
    w: &mut World,
    v: &Rc<Castle>,
    form: forms::Form<7>,
    physical: forms::Form<9>,
    kind: &str,
    n: NodeIdx,
) -> Option<Trace> {
    let res = (|| -> Result<_, String> {
        let shared = v.shared(w).ok_or("Open the project.")?;
        let s = shared.session.borrow();
        let key = Key::new(Verify::KIND, &string(w, form.id))?;
        let field = key.result::<Report>(&s)?;
        let review = field.data;
        let (mapped, config, mapping) = report(&s, physical, w)?;
        if mapped.id != review.study || config.choice != review.choice {
            return Err(format!("Load physical study {}.", review.study));
        }
        let mut inputs = field.inputs;
        if !inputs.0.contains_key(&mapped.output()) || field.producer != "silicon-review/1" {
            return Err("Repeat the silicon review on this mapped block.".into());
        }
        inputs.add(&s, &key.output())?;
        let plan = &mapping.data.plan;
        let (gate, id, at, details) = if kind == "geometry" {
            let i = string(w, n)
                .parse::<usize>()
                .map_err(|_| "Use a finding index starting at 1.")?;
            let f = i
                .checked_sub(1)
                .and_then(|j| review.survey.findings.get(j))
                .ok_or("No such geometric finding.")?;
            let owner = |object: &str| {
                let part = object.split_once('/').map(|p| p.0)?;
                if let Some(g) = plan.gates.iter().find(|g| g.name == part) {
                    return Some(g.name.clone());
                }
                let piece = review.survey.pieces.iter().find(|p| p.id == object)?;
                let signal = review.signals.get(&piece.expected)?;
                if let Some(g) = plan.gates.iter().find(|g| g.to == *signal) {
                    return Some(g.name.clone());
                }
                // A primary input may feed several gates. Do not silently
                // attribute a whole clock tree to its first register.
                let mut loads = plan.gates.iter().filter(|g| g.from.contains(signal));
                let first = loads.next()?;
                loads.next().is_none().then(|| first.name.clone())
            };
            (
                owner(&f.object).or_else(|| f.related.as_deref().and_then(owner)),
                f.object.clone(),
                f.at,
                format!(
                    "Geometry {i} · {:?} · {} · {} · {}",
                    f.kind,
                    f.object,
                    f.related.as_deref().unwrap_or(""),
                    f.detail
                ),
            )
        } else {
            let (corner, path) = review
                .corners
                .iter()
                .filter_map(|c| {
                    let path = match kind {
                        "setup" => c.timing.setup.first(),
                        _ => c.timing.hold.first(),
                    }?;
                    Some((&c.point.corner, path))
                })
                .min_by(|(_, a), (_, b)| {
                    a.met
                        .cmp(&b.met)
                        .then_with(|| a.slack_ns.total_cmp(&b.slack_ns))
                })
                .ok_or("No timing path.")?;
            let gate = &plan.gates[plan.select(&path.end)?];
            let at = *review
                .endpoints
                .get(&path.end)
                .ok_or("No routed endpoint location.")?;
            let raw = chip::product(
                &review.study,
                "verification",
                &format!("timing-{corner}.rpt"),
            )?;
            if !inputs.0.contains_key(&raw) {
                return Err("Timing path is missing the underlying report.".into());
            }
            (
                Some(gate.name.clone()),
                gate.name.clone(),
                at,
                format!(
                    "{kind} · {} → {} · {:.6} ns · {raw} L{}",
                    path.start, path.end, path.slack_ns, path.line
                ),
            )
        };
        let details = format!("Review {} · {details} · {at:?} nm", key.id);
        Ok((
            id,
            Trace {
                study: review.study,
                review: key.id,
                gate,
                at,
                details,
                inputs,
            },
        ))
    })();
    match res {
        Ok((id, t)) => {
            if let Some(gate) = &t.gate {
                w.set_field_text(physical.query, gate);
            }
            w.set_field_text(form.query, &id);
            v.say(w, t.details.as_str());
            Some(t)
        }
        Err(e) => {
            v.say(w, e);
            None
        }
    }
}
pub(super) fn controls(
    w: &mut World,
    panel: NodeIdx,
    v: &Rc<Castle>,
    physical: forms::Form<9>,
    notes: FindingFields,
) {
    section(
        w,
        panel,
        v,
        "Extracted circuit and corner checks",
        move |w, panel, v| {
            let form = forms::panel(
                w,
                panel,
                v,
                Verify,
                &[
                    "Select the reviewed geometry for each used cell and an inverter in Physical design. Include all clock buffers. Run the layout and timing jobs before comparing. Repeating the measured pairs at clock rate gives a switching estimate.",
                    "Inspect summary, activity, a net, instance, finding object or x,y in die nm. The thermal model uses one heat path to ambient. Match the maximum output load in the clock constraints.",
                ],
                [
                    ("Physical study", "first", 135.),
                    ("Ambient °C", "25", 95.),
                    ("K/W", "40", 95.),
                    ("Available mW", "5", 110.),
                    ("SDC output fF", "6", 120.),
                    ("Power reserve %", "20", 110.),
                    ("Junction limit °C", "85", 125.),
                ],
                "summary",
            );
            let [n] = fields(w, panel, [("Finding number", "1", 125.)]);
            let row = look::wrap_row(w, panel);
            let selected = w.signal(None::<Trace>);
            for (label, kind) in [
                ("Select geometry finding", "geometry"),
                ("Worst setup to gate", "setup"),
                ("Worst hold to gate", "hold"),
            ] {
                let view = v.clone();
                look::button(w, row, label, move |w| {
                    let trace = choose(w, &view, form, physical, kind, n);
                    if let Some(gate) = trace.as_ref().and_then(|t| t.gate.as_deref()) {
                        w.set_field_text(notes.instance, gate);
                    }
                    w.set(selected, trace)
                });
            }
            action(w, row, v, "Attach review finding to logic", move |w, s| {
                let t = w
                    .get(selected)
                    .ok_or("Select a geometry or timing finding first.")?;
                if string(w, form.id) != t.review {
                    return Err("Select a finding from this review.".into());
                }
                lince_ailuros_project::study::portable::Attempt::check(s, Verify::KIND, &t.review)?;
                attach(w, s, physical, notes, Some(&t))
            });
            look::status(w, panel, "Selected evidence", move |w| {
                Arc::from(match w.get(selected) {
                    Some(t) => format!(
                        "{} · {}",
                        t.details,
                        t.gate.as_deref().unwrap_or("no unique logic gate")
                    ),
                    None => "Select a finding here and enter a finding name and note above.".into(),
                })
            });
            show(w, panel, v, "Current or historical review", move |w, s| {
                let k = Key::new(Verify::KIND, &string(w, form.id))?;
                let old = k.historical::<Report>(s)?;
                if let Err(e) = old.inputs.ensure(s) {
                    return Ok(format!("Historical · {e}\n{}", old.data.summary()));
                }
                let n = old.data.survey.findings.len();
                Ok(format!(
                    "{n} individually selectable geometric findings · {} operating points · use Physical design to attach a source finding",
                    old.data.corners.len()
                ))
            });
        },
    );
}
