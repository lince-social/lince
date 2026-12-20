//! Compare controller policy only. Both variants consume the exact same
//! assembly, floor, input history, temperatures and encoder quantization.
//! The design choice names the comparison digest and has no live window.
use super::*;
use crate::driver::ailuros_project::apply_edit;
use lince_ailuros_project::session::Edit;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Pair {
    names: [String; 2],
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metric {
    name: String,
    period: u64,
    peak: f64,
    effort: f64,
    rms: f64,
    missed: u64,
    saturated_ns: u64,
    duration: u64,
    report: String,
    complete: bool,
}
impl Metric {
    fn line(&self) -> String {
        format!(
            "{} · {} ns updates · {} ns observed · {}\nRMS tracking error {:.7} rad/s · {:.6} A peak winding · {:.6} J from source · {} ns saturated · {} missed updates\n{}",
            self.name,
            self.period,
            self.duration,
            if self.complete {
                "completed"
            } else {
                "incomplete"
            },
            self.rms,
            self.peak,
            self.effort,
            self.saturated_ns,
            self.missed,
            self.report
        )
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Comparison {
    assumptions: String,
    scores: [Metric; 2],
}
fn compatible(a: &Plan, b: &Plan) -> Result<(), String> {
    if a.powered != b.powered
        || a.heat != b.heat
        || a.encoder != b.encoder
        || a.route != b.route
        || a.missed != b.missed
    {
        return Err("Keep the same powered assembly, floor, payload, thermal sources, route, encoder scales and missed update times for both controllers.".into());
    }
    if a == b {
        return Err("Choose two different controller settings.".into());
    }
    Ok(())
}
fn score(name: &str, p: &Plan, m: &Model, record: Record) -> Result<Metric, String> {
    let mut integral = 0.;
    let mut saturated_ns = 0;
    let l = p.limits(&m.rig, m.identity)?;
    // Evaluate both variants against the delivered route, including any
    // time spent ramping or stopped, not against their filtered targets.
    for (i, t) in record.ticks.iter().enumerate() {
        let end = record.ticks.get(i + 1).map_or(record.end_ns, |v| v.ns);
        if t.saturated.contains(&true) {
            saturated_ns += end - t.ns
        }
        let mut start = t.ns;
        let mut cuts = p
            .route
            .iter()
            .flat_map(|r| [r.delivered, r.until])
            .filter(|&ns| ns > t.ns && ns < end)
            .collect::<Vec<_>>();
        cuts.push(end);
        cuts.sort_unstable();
        cuts.dedup();
        for ns in cuts {
            let goal = p
                .route
                .iter()
                .rev()
                .find(|r| r.delivered <= start)
                .filter(|r| r.issued <= start && start < r.until)
                .map(|r| {
                    let half = 0.5 * l.track_m * r.yaw_rad_s;
                    [
                        (r.forward_mm_s * 1e-3 - half) / l.radius_m[0],
                        (r.forward_mm_s * 1e-3 + half) / l.radius_m[1],
                    ]
                })
                .unwrap_or([0.; 2]);
            for side in 0..2 {
                integral += (t.speed[side] - goal[side]).powi(2) * (ns - start) as f64
            }
            start = ns;
        }
    }
    let effort = record.budget.supplied.iter().map(|v| v.joules).sum();
    let rms = (integral / (2. * record.end_ns as f64)).sqrt();
    if !rms.is_finite() {
        return Err("Tracking error outside the supported range.".into());
    }
    Ok(Metric {
        name: name.into(),
        period: l.period_ns,
        peak: record.winding_peak,
        effort,
        rms,
        missed: p.missed.iter().filter(|&&t| t <= record.end_ns).count() as u64,
        saturated_ns,
        duration: record.end_ns,
        complete: record.complete && record.end_ns == m.c.end(),
        report: record.transitions.join("\n"),
    })
}

struct Compare;
impl Study<2> for Compare {
    type Config = Pair;
    type Output = Comparison;
    const KIND: &'static str = "policies";
    const TITLE: &'static str = "Compare controllers";
    const BUDGET_MS: u64 = 90000;
    fn parse(&self, _: &Shared, names: [String; 2]) -> Result<Pair, String> {
        if names[0] == names[1] {
            return Err("Choose two saved Controller studies.".into());
        }
        Ok(Pair { names })
    }
    fn fields(&self, c: &Pair) -> [String; 2] {
        c.names.clone()
    }
    fn prepare(&self, s: &Session, k: Key, c: Pair) -> Result<Job, String> {
        let first = Key::new(Controller::KIND, &c.names[0])?;
        let second = Key::new(Controller::KIND, &c.names[1])?;
        let a = first.read::<Plan>(s)?;
        let b = second.read::<Plan>(s)?;
        compatible(&a, &b)?;
        let mut read = k.inputs(s, [first.path(), second.path()])?;
        let (base, loads) = model(s, &a, &mut read)?;
        Ok(Box::new(move || {
            let evaluate = |p: &Plan, name: &str| -> Result<Metric, String> {
                let (r, _) = simulate(p, &base, |i, k| loads[i].admit(k))?;
                score(name, p, &base, r)
            };
            let assumptions = format!(
                "{} · {} kg · floor {:?} · {} requests · {} ns exchange · same encoder scale, samples held between updates",
                a.powered,
                base.rig.base.chassis.kg,
                base.rig.base.floor,
                a.route.len(),
                base.c.step
            );
            let scores = [evaluate(&a, &c.names[0])?, evaluate(&b, &c.names[1])?];
            k.produce(
                read,
                "controller-comparison/1",
                Comparison {
                    assumptions,
                    scores,
                },
                vec![],
            )
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Pair,
        f: &Field<Comparison>,
        q: &str,
    ) -> Result<String, String> {
        let mut rows = vec![f.data.assumptions.clone()];
        for score in &f.data.scores {
            if q == "both" || q.is_empty() || score.name == q {
                rows.push(score.line())
            }
        }
        if rows.len() == 1 {
            return Err("Inspect both or one controller name.".into());
        }
        Ok(rows.join("\n"))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Adoption {
    comparison: String,
    controller: String,
    digest: String,
}

fn adopt(s: &Session, name: &str, side: usize, typed: [String; 2]) -> Result<Edit, String> {
    let k = Key::new(Compare::KIND, name)?;
    let c = k.read::<Pair>(s)?;
    if c.names != typed {
        return Err("Reload or save and run the edited comparison first.".into());
    }
    let field = k.result::<Comparison>(s)?;
    if field.data.scores.iter().any(|v| !v.complete) {
        return Err("Both controllers must reach the end of the comparison.".into());
    }
    let digest = sha256_hex(s.bytes_of(&k.output()).ok_or("Run the comparison first.")?);
    let controller = c.names.get(side).ok_or("Select one controller.")?.clone();
    Key::new("adopted", name)?.edit(&Adoption {
        comparison: k.id,
        controller,
        digest,
    })
}
pub(super) fn selected(s: &Session, name: &str, read: &mut Inputs) -> Result<String, String> {
    let k = Key::new("adopted", name)?;
    let a = k.read::<Adoption>(s)?;
    let trial = Key::new(Compare::KIND, name)?;
    let f = trial.result::<Comparison>(s)?;
    let bytes = s
        .bytes_of(&trial.output())
        .ok_or("Missing comparison result.")?;
    if a.comparison != name
        || a.digest != sha256_hex(bytes)
        || f.data.scores.iter().any(|score| !score.complete)
        || !f
            .data
            .scores
            .iter()
            .any(|score| score.complete && score.name == a.controller)
    {
        return Err("Review both controllers again before adopting a design.".into());
    }
    read.add(s, &k.path())?;
    read.add(s, &trial.output())?;
    read.include(&f.inputs)?;
    Ok(a.controller)
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    let f = forms::panel(
        w,
        body,
        v,
        Compare,
        &[
            "Compare two saved controller variants against the same delivered request history. Edit gains, limits, filtering and update periods in Controller. Inspect both or a name. Adoption records a design choice only.",
        ],
        [
            ("First controller", "first", 115.),
            ("Second controller", "second", 115.),
        ],
        "both",
    );
    let row = look::wrap_row(w, f.section);
    for (side, label) in ["Adopt first", "Adopt second"].into_iter().enumerate() {
        let view = v.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = view.shared(w) else {
                return view.say(w, "Open an assembly first.");
            };
            let edit = adopt(
                &shared.session.borrow(),
                look::field_text(w, f.id).trim(),
                side,
                f.entries
                    .map(|id| look::field_text(w, id).trim().to_owned()),
            );
            match edit {
                Ok(e) => apply_edit(w, &view, &shared, "Adopt compared controller", e),
                Err(e) => view.say(w, e),
            }
        });
    }
    let view = v.clone();
    look::status(w, f.section, "Adopted controller", move |w| {
        let Some(shared) = view.shared(w) else {
            return Arc::from("No controller selected.");
        };
        let _ = w.get(shared.turn);
        let name = forms::text(w, f.id);
        Arc::from(
            match selected(
                &shared.session.borrow(),
                name.trim(),
                &mut Inputs::default(),
            ) {
                Ok(choice) => format!("{choice} adopted in {} · simulation only", name.trim()),
                Err(e) => format!("No current adoption · {e}"),
            },
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_controllers_preserves_plant_and_exposes_a_missed_update() {
        let (mut a, m) = super::super::tests::fixture();
        a.missed.push(20_000_000);
        let mut b = a.clone();
        b.tuning[0] *= 2.;
        compatible(&a, &b).unwrap();
        let (one, _) = simulate(&a, &m, |_, _| Ok(())).unwrap();
        let (two, _) = simulate(&b, &m, |_, _| Ok(())).unwrap();
        assert_eq!(one.ticks[2].missed, 1);
        assert!((2. * one.ticks[0].duty[0] - two.ticks[0].duty[0]).abs() < 0.001);
        assert_eq!(score("a", &a, &m, one).unwrap().missed, 1);
        b.powered = "heavier".into();
        assert!(compatible(&a, &b).is_err());
    }
}
