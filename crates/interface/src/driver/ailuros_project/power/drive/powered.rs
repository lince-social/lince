//! Two selected physical paths, one supply and one mechanical base.
//! The motor equation sees the contact reaction at the current step.
//! Wheel spin is never integrated a second time by the chassis.
mod detail;
mod timed;
mod refine;
mod rehearse;
pub(in crate::driver::ailuros_project) mod controller;
use super::*;
use crate::driver::ailuros_project::assembly::motion::powered::{self as moving, Base};
use lince_dynamics::jointed::ground::{Powered, Prediction};
use lince_network_solver::motor::powered::{Axle, Energy, State, Wheel};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Command {
    ns: u64,
    duty: [f64; 2],
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Spec {
    motion: String,
    drives: [String; 2],
    henry: [f64; 2],
    drag: [f64; 2],
    step: u64,
    steps: u32,
    commands: Vec<Command>,
    common: Site,
}
impl Spec {
    fn parse(
        s: &Session,
        [motion, left, right, henry, drag, times, command, common]: [String; 8],
    ) -> Result<Self, String> {
        let (step, steps) = times
            .split_once(',')
            .ok_or("Give step ns,number of steps.")?;
        let step = step
            .trim()
            .parse::<u64>()
            .map_err(|_| "Use an integer step in ns.")?;
        let steps = steps
            .trim()
            .parse::<u32>()
            .map_err(|_| "Use an integer number of steps.")?;
        let mut commands = vec![];
        for row in command.split(';').map(str::trim).filter(|r| !r.is_empty()) {
            let parts = row.split_whitespace().collect::<Vec<_>>();
            let [ns, l, r] = parts.as_slice() else {
                return Err("Give ns and two bridge duty ratios per command.".into());
            };
            let ns = ns.parse().map_err(|_| "Use a whole command time in ns.")?;
            commands.push(Command {
                ns,
                duty: [forms::number(l)?, forms::number(r)?],
            });
        }
        let c = Self {
            motion,
            drives: [left, right],
            henry: forms::vector(&henry)?,
            drag: forms::vector(&drag)?,
            step,
            steps,
            commands,
            common: Site::parse(s, &common)?,
        };
        c.check()?;
        Ok(c)
    }
    fn check(&self) -> Result<(), String> {
        if self.drives[0] == self.drives[1] {
            return Err("Choose distinct left and right winding sources.".into());
        }
        if !(100..=50_000_000).contains(&self.step) || !(1..=10000).contains(&self.steps) {
            return Err("Choose 1 to 10,000 steps of 100 ns to 50 ms.".into());
        }
        if self.commands.first().is_none_or(|c| c.ns != 0)
            || self.commands.windows(2).any(|c| c[0].ns >= c[1].ns)
            || self.commands.iter().any(|x| {
                x.ns >= self.end()
                    || x.ns % self.step != 0
                    || !x.duty.iter().all(|v| (-1.0..=1.).contains(v))
            })
        {
            return Err("Start at zero and increase command times on step boundaries before the end. Each duty is between -1 and 1.".into());
        }
        Ok(())
    }
    fn end(&self) -> u64 {
        self.step * u64::from(self.steps)
    }
    fn duty(&self, ns: u64) -> [f64; 2] {
        self.commands[self.commands.partition_point(|p| p.ns <= ns) - 1].duty
    }
}

#[derive(Clone)]
struct Rig {
    base: Base,
    axle: Axle,
    drives: [Selection; 2],
    common: Site,
    labels: Vec<String>,
}
impl Rig {
    fn read(s: &Session, c: &Spec, inputs: &mut Inputs) -> Result<Self, String> {
        c.check()?;
        let base = moving::resolve(s, &c.motion, inputs)?;
        let mut load = |id: &str| -> Result<(Selection, Path), String> {
            let k = Key::new(Stand::KIND, id)?;
            let drive = k.read::<Selection>(s)?;
            inputs.add(s, &k.path())?;
            let path = drive.electrical(s, inputs)?;
            Ok((drive, path))
        };
        let (left, a) = load(&c.drives[0])?;
        let (right, b) = load(&c.drives[1])?;
        if left.load == right.load || left.winding_site == right.winding_site {
            return Err("Each winding and its heat location must have its own identity.".into());
        }
        let consumers = a.consumers.iter().collect::<BTreeSet<_>>();
        if consumers != b.consumers.iter().collect::<BTreeSet<_>>()
            || !a.consumers.contains(&left.load)
            || !a.consumers.contains(&right.load)
            || a.drive.supply_volts != b.drive.supply_volts
        {
            return Err(
                "Connect two distinct declared loads to the same source and return nodes.".into(),
            );
        }
        inputs.add(s, &c.common.member(s)?)?;
        let power = super::super::power_of(s)?;
        let mut other_a = 0.;
        for name in consumers {
            if name != &left.load && name != &right.load {
                other_a += power
                    .load_of(name)
                    .ok_or_else(|| format!("No demand recorded for {name}."))?
                    .amps;
            }
        }
        let path = |name: &str| -> Result<_, String> {
            let path = compile_in(s, name)?;
            let mut values = BTreeMap::new();
            for (side, ids) in [(true, path.graph.supply), (false, path.graph.returns)] {
                for key in ids {
                    let ohms = path
                        .graph
                        .segments
                        .get(&key)
                        .ok_or("Missing path segment.")?
                        .ohms;
                    if values.insert(key, (side, ohms)).is_some() {
                        return Err(format!("The path for {name} visits a segment twice."));
                    }
                }
            }
            Ok(values)
        };
        let paths = [path(&left.load)?, path(&right.load)?];
        let mut shared_ohm = 0.;
        let mut labels = vec![base.report.clone()];
        for (key, &value) in &paths[0] {
            if let Some(other) = paths[1].get(key) {
                if *other != value {
                    return Err(format!("The two paths disagree about {}.", hole_of(key)));
                }
                shared_ohm += value.1;
                labels.push(format!("Shared {} · {} Ω", hole_of(key), value.1));
            }
        }
        let wheels = [a.drive, b.drive]
            .into_iter()
            .enumerate()
            .map(|(i, d)| Wheel {
                winding_ohm: d.winding_ohms,
                lead_ohm: (d.loop_ohms - shared_ohm).max(0.),
                henry: c.henry[i],
                k: d.newton_metres_per_amp,
                inertia: base.spin[i],
                drag: c.drag[i],
            })
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| "Two wheels required.")?;
        let axle = Axle {
            supply_v: a.drive.supply_volts,
            shared_ohm,
            other_a,
            wheels,
        };
        axle.check()?;
        if axle.supply_v <= axle.shared_ohm * axle.other_a {
            return Err("Auxiliary demand collapses the shared supply before either motor starts.".into());
        }
        for (i, drive) in [&left, &right].iter().enumerate() {
            let w = axle.wheels[i];
            let scale = w.henry / (w.lead_ohm + w.winding_ohm + 2. * shared_ohm);
            if c.step as f64 * 1e-9 > scale * 0.5 {
                return Err(format!(
                    "Resolve the startup of {} with an exchange interval no longer than {:.0} ns.",
                    drive.load,
                    scale * 5e8
                ));
            }
            labels.push(format!(
                "{} drives {} · {} H · {} N m s drag · {} Ω private lead · {} kg m²",
                drive.load, base.wheels[i], w.henry, w.drag, w.lead_ohm, w.inertia
            ))
        }
        labels.push(format!("Other demand {other_a} A at branch split · {} V through {shared_ohm} Ω shared · averaged ideal bridges, zero duty shorts the winding.",axle.supply_v));
        Ok(Self {
            base,
            axle,
            drives: [left, right],
            common: c.common.clone(),
            labels,
        })
    }
    fn advance(
        &self,
        s: State,
        prior: &Prediction,
        t: u64,
        duty: [f64; 2],
    ) -> Result<(lince_network_solver::motor::powered::Step, Prediction), String> {
        let boundary = self.axle.boundary(s, t, duty)?;
        let response = Powered {
            initial: s.speed,
            free: boundary.free_speed,
            response: boundary.response,
        };
        let dt = (t - s.ns) as f64 * 1e-9;
        let ground = self.base.advance(prior, dt, response)?;
        let torque = ground
            .traction_n
            .map(|force| force * self.base.chassis.radius_m);
        let step = self.axle.step(s, t, duty, torque)?;
        if (0..2).any(|i| {
            (ground.pose.wheel_angle_rad[i] - step.state.angle[i]).abs()
                > 1e-8 * (1. + step.state.angle[i].abs())
        }) {
            return Err(format!(
                "Shaft and contact angles diverged at {t} ns. Reduce the step."
            ));
        }
        Ok((step, ground))
    }
    fn heat(&self, at: u64, energy: &Energy, dt: f64, points: &mut Vec<Point>) {
        points.push(self.common.point("shared", at, energy.common / dt));
        for (i, name) in ["left", "right"].iter().enumerate() {
            let drive = &self.drives[i];
            points.push(
                drive
                    .loop_site
                    .point(&format!("{name}-lead"), at, energy.leads[i] / dt),
            );
            points.push(drive.winding_site.point(
                &format!("{name}-winding"),
                at,
                energy.winding[i] / dt,
            ));
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Frame {
    ns: u64,
    /// Signed gross source energy during the interval ending here.
    source_j:f64,
    /// Decrease in stored and delivered mechanical/electromagnetic work.
    returned_j:f64,
    duty: [f64; 2],
    amps: [f64; 2],
    omega: [f64; 2],
    rail_v: f64,
    source_a: f64,
    ground: Prediction,
}
impl Frame {
    fn text(&self) -> String {
        let g = self.ground;
        format!(
            "{} ns · duty {:?} · winding {:.6?} A · {:.6?} rad/s · rail {:.6} V · source {:.6} A\nAxle {:.5?} mm · {:.6} m/s · heading {:.7} rad · wheel travel {:.4} mm · body travel {:.4} mm\nTraction {:.6?} N · slip {:.6?} m/s · normal loads {:.6?} N · camera direction {:.6?}",
            self.ns,
            self.duty,
            self.amps,
            self.omega,
            self.rail_v,
            self.source_a,
            g.pose.at_m.map(|x| x * 1000.),
            g.speed_m_s,
            g.pose.heading_rad,
            g.pose.wheel_travel_m * 1000.,
            g.pose.body_travel_m * 1000.,
            g.traction_n,
            g.slip_m_s,
            g.forces_n.map(|f| f[2]),
            g.sight
        )
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Travel {
    summary: String,
    complete: bool,
    owners: Vec<String>,
    frames: Vec<Frame>,
    budget: Budget,
    warnings: Vec<String>,
}
impl Travel {
    fn require_complete(&self, spec: &Spec) -> Result<(), String> {
        spec.check()?;
        if !self.complete || self.frames.len() != spec.steps as usize + 1
            || self.frames.iter().enumerate().any(|(i, f)| {
                f.ns != i as u64 * spec.step || f.rail_v <= 0. || f.ground.tipping
                    || f.ground.separated.contains(&true)
            })
            || self.budget.check()?.closure != Closure::Numerical
        {
            return Err(format!("The trajectory lost support, power or a complete interval. {}", self.summary));
        }
        Ok(())
    }
}

fn budget(energy: Energy, until: u64) -> Result<Budget, String> {
    let term = |name: &str, x: f64| Term::new(name, x, 0.);
    let mut b = Budget {
        boundary: "Source, both motor windings and wheel spin to ground traction".into(),
        interval_s: (0., until as f64 * 1e-9),
        supplied: vec![term("source", energy.source)],
        stored_change: vec![],
        work: vec![term("other loads", energy.auxiliary)],
        losses: vec![term("shared loop", energy.common)],
        into_thermal: vec![],
        thermal_inputs: vec![],
        numerical_tolerance_j: 1e-7 * (1. + energy.source.abs()),
    };
    for (i, side) in ["left", "right"].iter().enumerate() {
        b.stored_change
            .push(term(&format!("{side} induction"), energy.magnetic[i]));
        b.stored_change
            .push(term(&format!("{side} spin"), energy.spin[i]));
        b.work
            .push(term(&format!("{side} traction"), energy.shaft_work[i]));
        for (label, loss) in [
            ("lead", energy.leads[i]),
            ("winding", energy.winding[i]),
            ("drag", energy.drag[i]),
        ] {
            b.losses.push(term(&format!("{side} {label}"), loss));
        }
    }
    let checked = b.check()?;
    if checked.closure != Closure::Numerical {
        return Err(checked.text());
    }
    Ok(b)
}
fn run(c: &Spec, rig: &Rig) -> Result<(Travel, Vec<Point>), String> {
    let mut s = State::default();
    let mut total = Energy::default();
    let mut points = Vec::new();
    let dt = c.step as f64 * 1e-9;
    let mut ground = rig.base.initial(dt)?;
    let mut frames = vec![Frame {
        ns: 0,
        source_j:0.,
        returned_j:0.,
        duty: c.duty(0),
        amps: s.amps,
        omega: s.speed,
        rail_v: rig.axle.supply_v - rig.axle.shared_ohm * rig.axle.other_a,
        source_a: rig.axle.other_a,
        ground,
    }];
    let mut warnings = Vec::new();
    let mut peak = rig.axle.other_a;
    let mut started = None;
    let mut slip = None;
    let mut start_fault = false;
    let mut low = false;
    for _ in 0..c.steps {
        let duty = c.duty(s.ns);
        let (step, g) = rig.advance(s, &ground, s.ns + c.step, duty)?;
        s = step.state;
        ground = g;
        total.add(&step.energy);
        peak = peak.max(step.source_a.abs());
        let rail = step.rail_v;
        let below = rig.drives.iter().any(|d| rail < d.threshold);
        if low != below {
            warnings.push(format!(
                "{} ns · rail {rail:.6} V · {:.6} A total · {}",
                s.ns,
                step.source_a,
                if below {
                    "below a selected limit"
                } else {
                    "within both limits"
                }
            ));
            low = below;
        }
        if ground.slip {
            slip.get_or_insert(s.ns);
        }
        if started.is_none() && ground.speed_m_s > rig.base.contact.slip_tolerance {
            started = Some(s.ns)
        }
        rig.heat(s.ns, &step.energy, dt, &mut points);
        frames.push(Frame {
            ns: s.ns,
            source_j:step.energy.source,
            returned_j:(-[step.energy.shaft_work,step.energy.spin,step.energy.magnetic].into_iter().flatten().sum::<f64>()).max(0.),
            duty,
            amps: s.amps,
            omega: s.speed,
            rail_v: rail,
            source_a: step.source_a,
            ground,
        });
        if ground.separated.contains(&true) || ground.tipping || rail <= 0. || step.mid_rail_v <= 0.
        {
            warnings.push(format!("{} ns · stopped prediction at separation {:?}, tipping {} or rail collapse {rail:.6} V",s.ns,ground.separated,ground.tipping));
            start_fault = true;
            break;
        }
    }
    let budget = budget(total, s.ns)?;
    let verdict = if start_fault {
        "Start assessment incomplete".into()
    } else if let Some(t) = started {
        format!(
            "Chassis motion above {} m/s at {t} ns",
            rig.base.contact.slip_tolerance
        )
    } else {
        "No chassis start above the motion threshold in the selected interval".into()
    };
    let first = slip.map_or_else(
        || "No slip detected".into(),
        |ns| format!("First slip at {ns} ns"),
    );
    let summary = format!(
        "{verdict} · {first} · peak sampled source {peak:.6} A · {} warnings\n{}\n{}\nSimulated direct drive · camera {} sight direction only. No frame reliability claim.",
        warnings.len(),
        frames.last().ok_or("No motion frames.")?.text(),
        budget.check()?.text(),
        rig.base.camera
    );
    Ok((
        Travel {
            summary,
            complete: !start_fault && s.ns == c.end(),
            owners: rig.labels.clone(),
            frames,
            budget,
            warnings,
        },
        points,
    ))
}

struct Run;
impl Study<8> for Run {
    type Config = Spec;
    type Output = Travel;
    const KIND: &'static str = "powered";
    const TITLE: &'static str = "Powered travel";
    const BUDGET_MS: u64 = 30_000;
    fn parse(&self, shared: &Shared, e: [String; 8]) -> Result<Spec, String> {
        Spec::parse(&shared.session.borrow(), e)
    }
    fn fields(&self, c: &Spec) -> [String; 8] {
        [
            c.motion.clone(),
            c.drives[0].clone(),
            c.drives[1].clone(),
            forms::list(c.henry),
            forms::list(c.drag),
            format!("{},{}", c.step, c.steps),
            c.commands
                .iter()
                .map(|p| format!("{} {} {}", p.ns, p.duty[0], p.duty[1]))
                .collect::<Vec<_>>()
                .join("; "),
            c.common.text(),
        ]
    }
    fn prepare(&self, s: &Session, k: Key, c: Spec) -> Result<Job, String> {
        let mut read = k.inputs(s, [])?;
        let rig = Rig::read(s, &c, &mut read)?;
        Ok(Box::new(move || {
            let (trace, points) = run(&c, &rig)?;
            k.produce(read, "inductive-powered-axle/1", trace, points)
        }))
    }
    fn inspect(&self, _: &Session, _: &Spec, f: &Field<Travel>, q: &str) -> Result<String, String> {
        let t = &f.data;
        Ok(match q {
            "summary" | "" => t.summary.clone(),
            "owners" => t.owners.join("\n"),
            "warnings" => format!(
                "{} transitions\n{}",
                t.warnings.len(),
                t.warnings
                    .iter()
                    .take(24)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            "balance" => format!(
                "{}\n{}",
                t.budget.check()?.text(),
                serde_json::to_string_pretty(&t.budget).map_err(|e| e.to_string())?
            ),
            _ => {
                let at = q
                    .trim_start_matches("heat ")
                    .parse::<u64>()
                    .map_err(|_| "Inspect summary, owners, warnings, balance, ns or heat ns.")?;
                let point = t
                    .frames
                    .iter()
                    .find(|p| p.ns == at)
                    .ok_or("Choose a recorded step time in ns.")?;
                let mut rows = vec![point.text()];
                if q.starts_with("heat ") {
                    rows.extend(f.points.iter().filter(|p| p.at_ns == at).map(|p| {
                        format!(
                            "powered {} {} {} · interval mean {:.8} W at {} {:?}",
                            f.key.id,
                            p.site,
                            p.at_ns,
                            p.loss_w.unwrap_or_default(),
                            p.occurrence,
                            p.at_mm
                        )
                    }));
                }
                rows.join("\n")
            }
        })
    }
}
pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    forms::panel(
        w,
        body,
        view,
        Run,
        &[
            "Select Motion for masses, wheel and caster contacts and floor. Choose left and right Drive rail inputs for the two windings. The direct-drive wheels include their rotors. The other joints are held at the initial pose.",
            "Commands use ns and left and right duty in −1 to 1. Use semicolons between changes. Supply the location of the shared conductors for Heat network. Inspect owners, warnings, balance, a time in ns or heat followed by ns.",
        ],
        [
            ("Motion source", "first", 125.),
            ("Left winding", "left", 125.),
            ("Right winding", "right", 125.),
            ("Inductance H, H", "0.04,0.04", 145.),
            ("Viscous drag N·m·s", "0.001,0.001", 165.),
            ("Exchange ns, steps", "1000000,1000", 170.),
            ("Duty schedule", "0 1 1", 285.),
            ("Shared loop heat site", "", 190.),
        ],
        "summary",
    );
    detail::controls(w,body,view);
    timed::controls(w,body,view);
    refine::controls(w,body,view);
    rehearse::controls(w,body,view);
    controller::controls(w,body,view);
}
#[cfg(test)]
mod tests {
    use super::*;
    use lince_dynamics::jointed::ground::{Chassis, Surface};

    pub(super) fn fixture() -> (Spec, Rig) {
        let site = |id: &str| Site {
            slot: id.to_owned(),
            mm: [0.; 3],
        };
        let drive = |id: &str| Selection {
            load: id.to_owned(),
            winding: [1.8, 0.02, 0.02],
            source: "coil data".into(),
            speed_rad_s: 100.,
            threshold: 4.65,
            seconds: 1.,
            winding_site: site(id),
            loop_site: site(&format!("{id}-wire")),
            reduced: false,
        };
        let c = Spec {
            motion: "base".into(),
            drives: ["left".into(), "right".into()],
            henry: [0.04; 2],
            drag: [0.001; 2],
            step: 1_000_000,
            steps: 1000,
            commands: vec![Command {
                ns: 0,
                duty: [1.; 2],
            }],
            common: site("supply"),
        };
        let base = Base {
            chassis: Chassis {
                kg: 1.,
                centre_m: [0.05, 0., 0.03],
                yaw_inertia: 0.01,
                sites_m: [[0., 0.1, 0.], [0., -0.1, 0.], [0.18, 0., 0.]],
                radius_m: 0.05,
            },
            floor: Surface {
                slope_deg: 0.,
                rolling: 0.,
                threshold: None,
            },
            contact: Default::default(),
            start: Default::default(),
            sight: [1., 0., 0.],
            wheels: ["left".into(), "right".into()],
            mounts: ["left","right"].map(lince_dynamics::jointed::study::Frame::common),
            spin: [0.001; 2],
            camera: "head".into(),
            head_centre_m:[0.08,0.,0.18],
            report: "base".into(),
        };
        let axle = Axle {
            supply_v: 5.,
            shared_ohm: 0.1,
            other_a: 0.,
            wheels: [Wheel {
                winding_ohm: 1.8,
                lead_ohm: 0.1,
                henry: c.henry[0],
                k: 0.02,
                inertia: base.spin[0],
                drag: c.drag[0],
            }; 2],
        };
        let rig = Rig {
            base,
            axle,
            drives: [drive("left"), drive("right")],
            common: c.common.clone(),
            labels: vec![],
        };
        (c, rig)
    }

    #[test]
    fn powered_start_owns_spin_once_and_reacts_to_the_carried_load() {
        let (mut c, mut rig) = fixture();
        let (mut trace, heat) = run(&c, &rig).unwrap();
        trace.require_complete(&c).unwrap();
        trace.frames.last_mut().unwrap().ground.tipping = true;
        assert!(trace.require_complete(&c).is_err());
        trace.frames.last_mut().unwrap().ground.tipping = false;
        assert_eq!(heat.len(), 5000);
        let first = &trace.frames[1];
        assert!((0.119..0.125).contains(&first.amps[0]));
        assert!((first.rail_v - (5. - 0.1 * first.amps.iter().sum::<f64>())).abs() < 1e-10);
        // For equal wheel currents and no slip, each wheel carries half the
        // translated mass, with spin/translation referred to the shaft.
        let equivalent = 0.001 + 0.5 * 0.05 * 0.05;
        let expected = 0.001 * 0.02 * first.amps[0] * 0.5 / (equivalent + 0.0005 * 0.001);
        assert!((first.omega[0] - expected).abs() < 1e-8);
        let end = trace.frames.last().unwrap();
        assert!(!end.ground.slip);
        assert!(end.ground.pose.heading_rad.abs() < 1e-6);
        assert!((end.ground.pose.body_travel_m - end.ground.pose.wheel_travel_m).abs() < 1e-6);
        rig.base.chassis.kg *= 2.;
        let (loaded, _) = run(&c, &rig).unwrap();
        assert!(loaded.frames.last().unwrap().omega[0] < end.omega[0]);
        c.commands[0].duty = [0.; 2];
        let (rest, _) = run(&c, &rig).unwrap();
        assert!(
            rest.frames
                .iter()
                .all(|f| f.ground.stopped && f.source_a == 0.)
        );
    }
}

/// Signed source watts per simulated step. An outgoing step is credited
/// only to the extent that work or stored motion supplied it.
pub(in crate::driver::ailuros_project) fn duty_trace(s:&Session,id:&str,inputs:&mut Inputs)->Result<Vec<(f64,f64)>,String>{
    let k=Key::new(Run::KIND,id)?;
    let c=k.read::<Spec>(s)?;
    let f=k.result::<Travel>(s)?;
    let t=f.data;
    t.require_complete(&c)?;
    if f.producer!="inductive-powered-axle/1"{
        return Err(format!("Complete the powered trajectory and energy balance of {id} first."))
    }
    let net=t.frames.iter().map(|v|v.source_j).sum::<f64>();
    let gross=t.budget.supplied.iter().map(|t|t.joules).sum::<f64>();
    if (net-gross).abs()>t.budget.numerical_tolerance_j{return Err("Travel steps and source balance disagree.".into())}
    inputs.include(&f.inputs)?;
    inputs.add(s,&k.output())?;
    t.frames.windows(2).map(|w|{
        let step=&w[1];
        if step.ns<=w[0].ns||-step.source_j>step.returned_j+1e-9{return Err("Travel recovery exceeds the recorded mechanical return.".into())}
        Ok((step.ns as f64*1e-9,step.source_j/((step.ns-w[0].ns) as f64*1e-9)))
    }).collect()
}
