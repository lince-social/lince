//! Independent evidence for a symmetric free start. The powered result
//! resolves both contacts and both windings at each exchange interval. Its
//! reference has no contact iteration, thermal mesh or exchange interval.
use super::*;
use crate::driver::ailuros_project::part::loads::winding;
use lince_ailuros_project::coupled::{recipe::Stimulus, replay};
use lince_network_solver::motor::reference::FreeRoll;
use lince_world::transient_heat::Slab;

struct Refinement;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Choice {
    powered: String,
    heat: [String; 2],
    bounds: [f64; 4],
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    known: String,
    reference: String,
    steps: Vec<Row>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    ns: u64,
    observed: [f64; 4],
    errors: [f64; 4],
    passed: bool,
    source_j: f64,
}
impl Row {
    fn line(&self) -> String {
        format!(
            "{} ns · {} · peak {:.8} A · end {:.8} rad/s · mean rise {:.8} K · residual {:.10} J · source {:.8} J\nWorst absolute errors {:.9?}",
            self.ns,
            if self.passed {
                "within bounds"
            } else {
                "outside bounds"
            },
            self.observed[0],
            self.observed[1],
            self.observed[2],
            self.observed[3],
            self.source_j,
            self.errors
        )
    }
}

#[derive(Clone, Copy)]
pub(super) struct Body {
    pub slab: Slab,
    pub nodes: usize,
    pub start: f64,
    pub face: usize,
}
impl From<&winding::Winding> for Body {
    fn from(w: &winding::Winding) -> Self {
        Self {
            slab: w.slab,
            nodes: w.nodes,
            start: w.start,
            face: w.face,
        }
    }
}
impl Body {
    pub fn advance(&self, before: &[f64], w: f64, dt: f64) -> Result<Vec<f64>, String> {
        let mut q = [0.; 2];
        q[self.face] = w;
        Ok(self.slab.advance_with_faces(before, dt, q)?.temperature)
    }
}
pub(super) fn bind(
    s: &Session,
    read: &mut Inputs,
    rig: &Rig,
    heat: &[String; 2],
) -> Result<[winding::Winding; 2], String> {
    if heat[0] == heat[1] || rig.drives[0].winding_site.slot == rig.drives[1].winding_site.slot {
        return Err("Choose distinct windings and thermal studies.".into());
    }
    let mut load = |i: usize| {
        winding::read(
            s,
            &heat[i],
            &rig.drives[i].winding_site.point("winding", 0, 0.),
            read,
        )
    };
    Ok([load(0)?, load(1)?])
}

fn reference(c: &Spec, rig: &Rig, heat: [Body; 2]) -> Result<FreeRoll, String> {
    c.check()?;
    if c.step % 4 != 0 || c.step < 400 || c.steps > 2500 {
        return Err(
            "Use a step divisible by four of at least 400 ns and no more than 2500 base steps."
                .into(),
        );
    }
    let floor = rig.base.floor;
    let base = rig.base.chassis;
    let [left, right, tail] = base.sites_m;
    let a = rig.axle;
    let [w, b] = a.wheels;
    let duty = c.duty(0);
    if c.commands.len() != 1
        || duty[0] != duty[1]
        || duty[0] <= 0.
        || floor.slope_deg != 0.
        || floor.rolling != 0.
        || floor.threshold.is_some()
        || [
            left[0],
            right[0],
            tail[1],
            left[1] + right[1],
            base.centre_m[1],
        ]
        .iter()
        .any(|v| v.abs() > 1e-8)
        || [
            (w.winding_ohm, b.winding_ohm),
            (w.lead_ohm, b.lead_ohm),
            (w.henry, b.henry),
            (w.k, b.k),
            (w.drag, b.drag),
            (w.inertia, b.inertia),
            (heat[0].slab.capacity(), heat[1].slab.capacity()),
        ]
        .iter()
        .any(|(a, b)| (a - b).abs() > 1e-10 * a.abs().max(b.abs()))
        || heat
            .iter()
            .any(|t| t.slab.film != 0. || t.slab.emissivity != 0.)
    {
        return Err("The free-roll reference requires equal drives and one constant forward duty, centred mass and caster, wheels on the axle, a flat unresisted floor and insulated windings of equal heat capacity.".into());
    }
    Ok(FreeRoll {
        source: a.supply_v,
        other: a.other_a,
        common: a.shared_ohm,
        lead: w.lead_ohm,
        copper: w.winding_ohm,
        winding_h: w.henry,
        k: w.k,
        drag: w.drag,
        effective_inertia: w.inertia + 0.5 * base.kg * base.radius_m.powi(2),
        duty: duty[0],
        capacity: heat[0].slab.capacity(),
    })
}

fn compare(
    c: &Spec,
    rig: &Rig,
    heat: [Body; 2],
    bounds: [f64; 4],
    valid: impl Fn(usize, f64) -> Result<(), String>,
) -> Result<Evidence, String> {
    let model = reference(c, rig, heat)?;
    let independent = model.resolve(c.end() as f64 * 1e-9, bounds)?;
    let reference = format!(
        "Independent rolling equations · explicit RK4, {} steps · load {} A · equivalent inertia {} kg m² per wheel · {} J/K per winding\nPeak {:.9} A · end {:.9} rad/s · rise {:.9} K · residual {:.10} J · source {:.9} J",
        independent.steps,
        model.other,
        model.effective_inertia,
        model.capacity,
        independent.peak_a,
        independent.speed_rad_s,
        independent.rise_k,
        independent.balance_j,
        independent.source_j
    );
    let mut steps = vec![];
    for scale in [1u32, 2, 4] {
        let mut c = c.clone();
        c.step /= u64::from(scale);
        c.steps *= scale;
        let dt = c.step as f64 * 1e-9;
        let (trace, points) = run(&c, rig)?;
        trace.require_complete(&c)?;
        let end = trace.frames.last().ok_or("Missing travel sample.")?;
        if end.ns != c.end()
            || trace
                .frames
                .iter()
                .any(|f| f.ground.slip || f.ground.velocity[2].abs() > 1e-5)
        {
            return Err(format!(
                "At {} ns exchange the assembly slipped, turned or left the supported range. The free-roll reference cannot judge it.",
                c.step
            ));
        }
        let mut peak = [0f64; 2];
        let mut profiles = heat.map(|p| vec![p.start; p.nodes]);
        for (frame, row) in trace.frames.iter().skip(1).zip(points.chunks_exact(5)) {
            for side in 0..2 {
                peak[side] = peak[side].max(frame.amps[side].abs());
                let input = &row[2 + 2 * side];
                if input.at_ns != frame.ns || input.site != ["left-winding", "right-winding"][side]
                {
                    return Err("Unaligned winding samples.".into());
                }
                profiles[side] = heat[side].advance(
                    &profiles[side],
                    input.loss_w.ok_or("Missing winding heat.")?,
                    dt,
                )?;
                for &x in &profiles[side] {
                    valid(side, x)?;
                }
            }
        }
        let rise = [0, 1].map(|i| Slab::mean(&profiles[i]) - heat[i].start);
        let mut b = trace.budget;
        // Bring translation inside the comparison boundary. Do not
        // subtract traction work in addition to the resulting kinetic energy.
        b.work.retain(|term| term.name == "other loads");
        b.stored_change.push(Term::new(
            "chassis motion",
            0.5 * rig.base.chassis.kg * end.ground.speed_m_s.powi(2),
            0.,
        ));
        for (side, label) in ["left", "right"].iter().enumerate() {
            let loss = format!("{label} winding");
            b.into_thermal.push(loss.clone());
            b.thermal_inputs.push(loss);
            b.stored_change.push(Term::new(
                &format!("{label} storage"),
                rise[side] * heat[side].slab.capacity(),
                0.,
            ));
        }
        let residual = b.check()?.residual_j;
        let source_j = b.supplied[0].joules;
        let worst = |v: [f64; 2], target: f64| (v[0] - target).abs().max((v[1] - target).abs());
        let errors = [
            worst(peak, independent.peak_a),
            worst(end.omega, independent.speed_rad_s),
            worst(rise, independent.rise_k),
            (residual - independent.balance_j)
                .abs()
                .max(residual.abs())
                .max((source_j - independent.source_j).abs()),
        ];
        steps.push(Row {
            ns: c.step,
            observed: [peak[0].max(peak[1]), end.omega[0], rise[0], residual],
            source_j,
            passed: errors.iter().zip(bounds).all(|(&v, t)| v <= t),
            errors,
        });
    }
    Ok(Evidence {
        known: String::new(),
        reference,
        steps,
    })
}
impl Study<4> for Refinement {
    type Config = Choice;
    type Output = Evidence;
    const KIND: &'static str = "refinement";
    const TITLE: &'static str = "Exchange refinement";
    const BUDGET_MS: u64 = 60000;
    fn parse(&self, _: &Shared, [powered, l, r, t]: [String; 4]) -> Result<Choice, String> {
        let bounds = forms::vector(&t)?;
        if bounds.iter().any(|&x| x <= 0.) {
            return Err("Choose four positive absolute error limits.".into());
        }
        Ok(Choice {
            powered,
            heat: [l, r],
            bounds,
        })
    }
    fn fields(&self, c: &Choice) -> [String; 4] {
        [
            c.powered.clone(),
            c.heat[0].clone(),
            c.heat[1].clone(),
            forms::list(c.bounds),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, choice: Choice) -> Result<Job, String> {
        let k = Key::new(Run::KIND, &choice.powered)?;
        let c = k.read::<Spec>(s)?;
        let mut read = key.inputs(s, [k.path()])?;
        let rig = Rig::read(s, &c, &mut read)?;
        let windings = bind(s, &mut read, &rig, &choice.heat)?;
        let known = Stimulus::default().input(s)?;
        Ok(Box::new(move || {
            let load = replay::run(known, "known-5v-load")?;
            let b = &load.budget;
            for (v, target) in [
                (b.supplied[0].joules, 10.),
                (b.work[0].joules, 9.2),
                (b.losses[0].joules, 0.8),
            ] {
                if (v - target).abs() > 0.001 {
                    return Err(format!("Known load disagrees · {v} J vs {target} J."));
                }
            }
            let mut proof = compare(
                &c,
                &rig,
                [0, 1].map(|i| Body::from(&windings[i])),
                choice.bounds,
                |i, k| windings[i].admit(k),
            )?;
            proof.known = format!(
                "Known load · 5 V, 2 A, 0.2 Ω, 1 s · {:.7} J in · {:.7} J delivered · {:.7} J lost · 0.001 J limits",
                b.supplied[0].joules, b.work[0].joules, b.losses[0].joules
            );
            key.produce(read, "exchange-refinement/1", proof, vec![])
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        c: &Choice,
        f: &Field<Evidence>,
        q: &str,
    ) -> Result<String, String> {
        let t = &f.data;
        let mut rows = vec![
            t.known.clone(),
            t.reference.clone(),
            format!(
                "Preset limits {:?} · A, rad/s, K, J including source energy",
                c.bounds
            ),
        ];
        rows.extend(
            t.steps
                .iter()
                .filter(|r| q == "all" || q.is_empty() || r.ns.to_string() == q)
                .map(Row::line),
        );
        if rows.len() == 3 {
            return Err("Choose all or an exchange interval in ns.".into());
        }
        Ok(rows.join("\n"))
    }
}

pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    forms::panel(
        w,
        body,
        v,
        Refinement,
        &[
            "Compare a known load, then a symmetric powered start with two insulated, matched windings. Use one constant forward duty and a level floor with zero rolling resistance. Powered travel provides the coarsest interval.",
            "Compare this step, half and quarter steps with an independent rolling reference. Set bounds before running. Inspect all or the interval in ns. Reported errors cover both wheels and total supplied energy.",
        ],
        [
            ("Powered travel source", "first", 115.),
            ("Left winding heat", "left", 100.),
            ("Right winding heat", "right", 100.),
            ("Limits A, rad/s, K, J", "0.005,0.01,0.001,0.01", 220.),
        ],
        "all",
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exchange_halves_twice_with_the_end_time_and_load_held() {
        let (mut c, rig) = super::super::tests::fixture();
        c.step = 4_000_000;
        c.steps = 125;
        let heat = Body {
            slab: Slab {
                length: 0.002,
                area: 0.1,
                k: 20.,
                density: 1000.,
                cp: 500.,
                source_w: 0.,
                ambient: 300.,
                film: 0.,
                emissivity: 0.,
            },
            nodes: 5,
            start: 300.,
            face: 1,
        };
        let e = compare(&c, &rig, [heat; 2], [0.005, 0.01, 0.001, 0.01], |_, _| {
            Ok(())
        })
        .unwrap();
        assert_eq!(
            e.steps.iter().map(|r| r.ns).collect::<Vec<_>>(),
            [4000000, 2000000, 1000000]
        );
        assert!(e.steps[2].passed);
        assert!(e.steps[2].errors[1] < e.steps[0].errors[1]);
    }
}
