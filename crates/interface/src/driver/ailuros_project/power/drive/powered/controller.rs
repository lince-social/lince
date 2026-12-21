//! The requested rate closes the loop on the selected Powered travel
//! assembly. Only this simulator consumes virtual duty values. Changing
//! the view, opening saved data and swapping a pod never grants motion.
use super::refine::{self, Body};
mod comparison;
mod faults;
mod limits;
mod live;
mod paths;
mod trials;
use super::*;
use crate::driver::ailuros_project::part::loads::winding;
use lince_ailuros_project::{
    motion::{
        self, RoutePoint, Tick, VirtualPair,
        core::{Limits, Observation, Reason},
    },
    session::sha256_hex,
};

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Plan {
    powered: String,
    heat: [String; 2],
    timing: [u64; 4],
    motion: [f64; 3],
    protection: [f64; 3],
    zone: [f64; 4],
    tuning: [f64; 4],
    encoder: [f64; 2],
    route: Vec<RoutePoint>,
    missed: Vec<u64>,
}
impl Plan {
    fn limits(&self, rig: &Rig, identity: u64) -> Result<Limits, String> {
        let [period_ns, command_age_ns, sensor_age_ns, watchdog_ns] = self.timing;
        let [speed_m_s, steering_rad_s, acceleration_m_s2] = self.motion;
        let [current_a, temperature_k, braking_m] = self.protection;
        let [kp, ki, filter, max_duty] = self.tuning;
        let b = rig.base.chassis;
        let l = Limits {
            identity,
            period_ns,
            command_age_ns,
            sensor_age_ns,
            watchdog_ns,
            speed_m_s,
            steering_rad_s,
            acceleration_m_s2,
            current_a,
            temperature_k,
            braking_m,
            kp,
            ki,
            filter,
            max_duty,
            track_m: b.sites_m[0][1] - b.sites_m[1][1],
            radius_m: [b.radius_m; 2],
            workspace_m: self.zone,
        };
        if !l.known()
            || !self
                .encoder
                .iter()
                .all(|&n| n >= 1. && n <= 1e9 && n.fract() == 0.)
        {
            return Err("Unknown control limit or encoder scale. Give positive limits, ordered workspace coordinates with braking margin, gains, filter and duty in range and integer counts per revolution.".into());
        }
        Ok(l)
    }
    fn check(&self, c: &Spec) -> Result<(), String> {
        let dt = self.timing[0];
        if dt < c.step
            || dt % c.step != 0
            || dt > c.end()
            || self.missed.len() > 256
            || self.missed.windows(2).any(|s| s[0] >= s[1])
            || self
                .missed
                .iter()
                .any(|&ns| ns == 0 || ns >= c.end() || ns % dt != 0)
            || self.route.is_empty()
            || self.route.len() > 256
            || self
                .route
                .windows(2)
                .any(|w| w[0].delivered >= w[1].delivered)
            || self
                .route
                .iter()
                .any(|r| r.delivered >= c.end() || r.delivered % dt != 0)
        {
            return Err("Put controller periods on exchange steps and each request on a distinct controller tick before the end.".into());
        }
        Ok(())
    }
}
fn calibrated_pods(s: &Session, slots: &[String; 2], serials: [&str; 2]) -> Result<(), String> {
    if slots[0] == slots[1] || serials[0] == serials[1] {
        return Err("Identify separate left and right drive pods.".into());
    }
    for (side, serial) in serials.into_iter().enumerate() {
        let position = ["left", "right"][side];
        let seat = s.scene().installed_at(serial)
            .ok_or_else(|| format!("Fit {serial} at the {position} drive position first."))?;
        if seat.to_string() != slots[side] {
            return Err(format!("{serial} is fitted at {seat}. The selected {position} drive is at {}.", slots[side]));
        }
        if s.scene().placements[&seat].installed().is_none_or(|unit| unit.calibration.is_none()) {
            return Err(format!("Record the installation calibration for {serial} at {seat}."));
        }
    }
    Ok(())
}

struct Model {
    rig: Rig,
    c: Spec,
    heat: [Body; 2],
    identity: u64,
}
fn model(
    s: &Session,
    p: &Plan,
    inputs: &mut Inputs,
) -> Result<(Model, [winding::Winding; 2]), String> {
    let key = Key::new(Run::KIND, &p.powered)?;
    let c = key.read::<Spec>(s)?;
    inputs.add(s, &key.path())?;
    let rig = Rig::read(s, &c, inputs)?;
    let coils = refine::bind(s, inputs, &rig, &p.heat)?;
    let heat = [0, 1].map(|i| Body::from(&coils[i]));
    let hash = sha256_hex(&serde_json::to_vec(&inputs).map_err(|e| e.to_string())?);
    let identity = u64::from_str_radix(&hash[..16], 16)
        .map_err(|_| "Missing variant identity.")?
        .max(1);
    Ok((
        Model {
            rig,
            c,
            heat,
            identity,
        },
        coils,
    ))
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    summary: String,
    complete: bool,
    slots: [String; 2],
    ticks: Vec<Tick>,
    sensors: Vec<paths::Synthetic>,
    transitions: Vec<String>,
    budget: Budget,
    winding_peak: f64,
    end_ns: u64,
}
fn simulate(
    p: &Plan,
    model: &Model,
    admit: impl Fn(usize, f64) -> Result<(), String>,
) -> Result<(Record, Vec<Point>), String> {
    exercise(p, model, admit, None)
}
fn exercise(
    p: &Plan,
    model: &Model,
    admit: impl Fn(usize, f64) -> Result<(), String>,
    scenario: Option<&faults::Injection>,
) -> Result<(Record, Vec<Point>), String> {
    let (rig, c, heat) = (&model.rig, &model.c, model.heat);
    p.check(c)?;
    let l = p.limits(rig, model.identity)?;
    let mut pair = VirtualPair::new(l, c.end() + l.period_ns)?;
    let dt = c.step as f64 * 1e-9;
    let mut ground = rig.base.initial(dt)?;
    let mut temperature = heat.map(|h| vec![h.start; h.nodes]);
    let mut state = State::default();
    let mut energy = Energy::default();
    let mut points = Vec::new();
    let mut ticks: Vec<Tick> = Vec::new();
    let mut sensors = Vec::new();
    let mut transitions = Vec::new();
    let mut counts = [0i64; 2];
    let mut duty = [0.; 2];
    let mut rest = None;
    let mut stop = None;
    let mut peak = 0f64;
    let mut winding_peak = 0f64;
    let mut previous_ns = None;
    let mut queued = None;
    let mut limit = None;
    loop {
        let ns = state.ns;
        if let Some(new) = p.route.iter().find(|r| r.delivered == ns) {
            if queued.replace(new).is_some() {
                pair.trip(ns, Reason::Conflict);
                duty = [0.; 2];
                transitions.push(format!("{ns} ns · two requests pending · stop"));
                stop.get_or_insert(ns);
            }
        }
        let missed = p.missed.binary_search(&ns).is_ok();
        if missed {
            transitions.push(format!("{ns} ns · missed controller update"))
        }
        if ns % l.period_ns != 0 || missed {
            if let Some(reason) = pair.supervise(ns) {
                duty = [0.; 2];
                transitions.push(format!("{ns} ns · local stop · {reason:?}"));
                stop.get_or_insert(ns);
            }
        } else {
            let elapsed = previous_ns.map_or(l.period_ns, |prior: u64| ns - prior);
            previous_ns = Some(ns);
            let before = counts;
            let mut speed = [0.; 2];
            for i in 0..2 {
                let scale = p.encoder[i] / std::f64::consts::TAU;
                let n = state.angle[i] * scale;
                if n.abs() > 1e15 {
                    return Err("Encoder count exceeded the simulation range.".into());
                }
                counts[i] = n.round() as i64;
                speed[i] = (counts[i] - before[i]) as f64 / (scale * elapsed as f64 * 1e-9);
            }
            let request = queued.take();
            let kelvin = [0, 1].map(|i| temperature[i].iter().copied().fold(0., f64::max));
            let mut obs = Observation {
                identity: model.identity,
                captured_ns: ns,
                wheel_rad_s: speed,
                current_a: state.amps,
                temperature_k: kelvin,
                location_m: ground.pose.at_m,
            };
            let mut request = request.cloned();
            if let Some(injection) = scenario {
                injection.apply(ns, &mut pair, &mut obs, &mut request, &ticks)?;
            }
            let tick = pair.update(ns, obs, counts, request.as_ref())?;
            if tick.refused
                || ticks
                    .last()
                    .is_none_or(|prev| prev.state != tick.state || prev.reason != tick.reason)
            {
                transitions.push(format!(
                    "{ns} ns · {} · {}{}",
                    tick.state,
                    tick.reason.as_deref().unwrap_or("clear"),
                    if tick.refused {
                        " · rejected request"
                    } else {
                        ""
                    }
                ));
            }
            if tick.state == "Stopping" {
                stop.get_or_insert(ns);
            }
            duty = tick.duty;
            sensors.push(paths::Synthetic {
                ns,
                angle: state.angle,
                yaw: ground.pose.heading_rad,
                rate: ground.velocity[2],
            });
            ticks.push(tick);
        }
        if stop.is_some() && ground.stopped && state.speed.iter().all(|v| v.abs() < 0.01) {
            rest.get_or_insert(ns);
        }
        if ns >= c.end() {
            break;
        }
        let (out, g) = rig.advance(state, &ground, ns + c.step, duty)?;
        state = out.state;
        ground = g;
        peak = peak.max(out.source_a.abs());
        winding_peak = winding_peak
            .max(state.amps[0].abs())
            .max(state.amps[1].abs());
        energy.add(&out.energy);
        rig.heat(state.ns, &out.energy, dt, &mut points);
        for i in 0..2 {
            temperature[i] = heat[i].advance(&temperature[i], out.energy.winding[i] / dt, dt)?;
            for &k in &temperature[i] {
                admit(i, k)?
            }
        }
        if ground.tipping
            || ground.separated.contains(&true)
            || out.rail_v <= 0.
            || out.mid_rail_v <= 0.
        {
            limit = Some(format!(
                "Model ended at {} ns · loss of support or voltage.",
                state.ns
            ));
            break;
        }
    }
    let budget = budget(energy, state.ns)?;
    let complete = limit.is_none() && state.ns == c.end();
    let slots = rig.base.wheels.clone();
    let summary = format!(
        "Simulation only · {} and {} · {} · {} controller samples · {} transitions\nStop decision {:?} ns · simulated rest {:?} ns · peak source {peak:.6} A\nAxle {:.6?} m · heading {:.6} rad · {}\n{}",
        slots[0],
        slots[1],
        motion::core::REVISION,
        ticks.len(),
        transitions.len(),
        stop,
        rest,
        ground.pose.at_m,
        ground.pose.heading_rad,
        limit.unwrap_or_else(|| "end of scenario".into()),
        budget.check()?.text()
    );
    Ok((
        Record {
            summary,
            complete,
            slots,
            ticks,
            sensors,
            transitions,
            budget,
            winding_peak,
            end_ns: state.ns,
        },
        points,
    ))
}
struct Controller;
impl Study<11> for Controller {
    type Config = Plan;
    type Output = Record;
    const KIND: &'static str = "controller";
    const TITLE: &'static str = "Controller";
    const BUDGET_MS: u64 = 60000;
    fn parse(
        &self,
        _: &Shared,
        [
            powered,
            left,
            right,
            t,
            m,
            f,
            zone,
            gains,
            encoder,
            route,
            misses,
        ]: [String; 11],
    ) -> Result<Plan, String> {
        let timing = t
            .split(',')
            .map(|w| w.trim().parse::<u64>().map_err(|_| "Use integer times."))
            .collect::<Result<Vec<_>, _>>()?
            .try_into()
            .map_err(|_| "Enter period, request age, observation age and watchdog in ns.")?;
        Ok(Plan {
            powered,
            heat: [left, right],
            timing,
            motion: forms::vector(&m)?,
            protection: forms::vector(&f)?,
            zone: forms::vector(&zone)?,
            tuning: forms::vector(&gains)?,
            encoder: forms::vector(&encoder)?,
            route: RoutePoint::parse(&route)?,
            missed: misses
                .split_whitespace()
                .map(|s| s.parse().map_err(|_| "Give missed updates in ns."))
                .collect::<Result<Vec<_>, _>>()?,
        })
    }
    fn fields(&self, p: &Plan) -> [String; 11] {
        [
            p.powered.clone(),
            p.heat[0].clone(),
            p.heat[1].clone(),
            p.timing.map(|t| t.to_string()).join(","),
            forms::list(p.motion),
            forms::list(p.protection),
            forms::list(p.zone),
            forms::list(p.tuning),
            forms::list(p.encoder),
            p.route
                .iter()
                .map(RoutePoint::text)
                .collect::<Vec<_>>()
                .join("; "),
            p.missed
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(" "),
        ]
    }
    fn prepare(&self, s: &Session, k: Key, p: Plan) -> Result<Job, String> {
        let mut read = k.inputs(s, [])?;
        let (m, coils) = model(s, &p, &mut read)?;
        Ok(Box::new(move || {
            let (data, points) = simulate(&p, &m, |i, k| coils[i].admit(k))?;
            k.produce(read, "virtual-pair/1", data, points)
        }))
    }
    fn inspect(&self, _: &Session, _: &Plan, f: &Field<Record>, q: &str) -> Result<String, String> {
        let r = &f.data;
        match q {
            "" | "summary" => Ok(r.summary.clone()),
            "transitions" => Ok(r.transitions.join("\n")),
            "balance" => Ok(r.budget.check()?.text()),
            _ => {
                let t = q
                    .trim_start_matches("from ")
                    .parse::<u64>()
                    .map_err(|_| "Inspect summary, transitions, balance, a time or from ns.")?;
                let mut lines = vec![];
                for tick in r
                    .ticks
                    .iter()
                    .filter(|f| {
                        if q.starts_with("from ") {
                            f.ns >= t
                        } else {
                            f.ns == t
                        }
                    })
                    .take(8)
                {
                    lines.push(tick.line())
                }
                if lines.is_empty() {
                    return Err("Choose a recorded controller time in ns.".into());
                }
                Ok(lines.join("\n"))
            }
        }
    }
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    let form = forms::panel(
        w,
        body,
        v,
        Controller,
        &[
            "Simulation · choose the Powered travel pod pair and its winding studies. The controller replaces the open-loop duty schedule. A sample is taken before each control update. Loading and swapping start in simulation.",
            "Set period, request age, sensor age and watchdog in ns. Give speed, turn and acceleration limits, then winding current, temperature and required braking margin. Workspace is xmin, ymin, xmax, ymax about the axle.",
            "Each request gives delivery, issue and exclusive end in ns, forward mm/s, left rad/s and workspace, karma or delegate. Separate requests with semicolons. The sample values are synthetic.",
            "Inspect transitions, a time in ns or from followed by ns. Monitoring cannot request a move. Local activation belongs to the machine and is never loaded from a study.",
        ],
        [
            ("Powered pod pair", "first", 115.),
            ("Left heat", "left", 100.),
            ("Right heat", "right", 100.),
            ("Timing ns", "10000000,50000000,100000000,30000000", 335.),
            ("Limits m/s, rad/s, m/s²", "0.3,1.5,1", 160.),
            ("Limits A, K, braking m", "2,340,0.05", 160.),
            ("Workspace m", "-1,-1,1,1", 165.),
            ("P, I, filter, duty", "0.15,0.25,0.6,0.7", 180.),
            ("Encoder counts/turn", "4096,4096", 145.),
            (
                "Requests",
                "0 0 100000000 100 0 workspace; 110000000 110000000 300000000 100 0 workspace",
                365.,
            ),
            ("Missed updates in ns", "", 185.),
        ],
        "transitions",
    );
    trials::controls(w, form.section, v, form.id);
    paths::controls(w, body, v);
    comparison::controls(w, body, v);
    limits::controls(w, body, v);
    faults::controls(w, body, v);
    live::controls(w, body, v);
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn fixture() -> (Plan, Model) {
        let (mut c, rig) = super::super::tests::fixture();
        c.steps = 200;
        let p = Plan {
            powered: "base".into(),
            heat: ["left".into(), "right".into()],
            timing: [10_000_000, 50_000_000, 100_000_000, 30_000_000],
            motion: [0.3, 1.5, 1.],
            protection: [2., 340., 0.05],
            zone: [-1., -1., 1., 1.],
            tuning: [0.15, 0.25, 0.6, 0.7],
            encoder: [4096.; 2],
            missed: vec![],
            route: RoutePoint::parse(
                "0 0 100000000 100 0 workspace; 110000000 110000000 300000000 100 0 workspace",
            )
            .unwrap(),
        };
        let body = Body {
            slab: lince_world::transient_heat::Slab {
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
        (
            p,
            Model {
                rig,
                c,
                heat: [body; 2],
                identity: 17,
            },
        )
    }
    #[test]
    fn controller_pairs_encoder_counts_with_request_age() {
        let (p, m) = fixture();
        let (r, _) = simulate(&p, &m, |_, _| Ok(())).unwrap();
        assert_eq!(r.ticks[0].counts, [0, 0]);
        assert_eq!(r.ticks[1].request_age, Some(10_000_000));
        // The 1 m/s² acceleration cap on a 50 mm wheel permits 0.2
        // rad/s of target change in the first 10 ms.
        assert!((r.ticks[0].goal[0] - 0.2).abs() < 1e-10);
        assert_eq!(r.ticks[10].state, "Stopping");
        assert!(r.ticks[11].refused);
        let mut v = VirtualPair::new(p.limits(&m.rig, m.identity).unwrap(), m.c.end()).unwrap();
        v.monitor();
        assert_eq!(v.destination(), motion::Destination::Monitor);
        v.replace(p.limits(&m.rig, 19).unwrap());
        assert_eq!(v.destination(), motion::Destination::Simulation);
    }
}
#[cfg(test)]
mod expiry {
    use super::*;
    #[test]
    fn motion_expiry() {
        let (mut p, m) = super::tests::fixture();
        let (result, _) = simulate(&p, &m, |_, _| Ok(())).unwrap();
        assert!(result.ticks[0..10].iter().all(|t| t.state == "Following"));
        let stop = &result.ticks[10];
        assert_eq!(
            (stop.ns, stop.state.as_str(), stop.reason.as_deref()),
            (100_000_000, "Stopping", Some("Expired"))
        );
        assert_eq!(result.ticks[11].ns, 110_000_000);
        assert!(result.ticks[11].refused);
        assert!(result.ticks[10..].iter().all(|t| t.duty == [0.; 2]));
        p.route = RoutePoint::parse("60000000 0 100000000 100 0 workspace").unwrap();
        let (late, _) = simulate(&p, &m, |_, _| Ok(())).unwrap();
        assert_eq!(late.ticks[6].reason.as_deref(), Some("Age"));
        assert_eq!(late.ticks[6].duty, [0.; 2]);
        let mut controller = VirtualPair::new(p.limits(&m.rig, 1).unwrap(), m.c.end()).unwrap();
        controller.replace(p.limits(&m.rig, 2).unwrap());
        let reading = Observation {
            identity: 2,
            captured_ns: 60_000_000,
            wheel_rad_s: [0.; 2],
            current_a: [0.; 2],
            temperature_k: [300.; 2],
            location_m: [0.; 2],
        };
        let after = controller
            .update(60_000_000, reading, [0; 2], Some(&p.route[0]))
            .unwrap();
        assert!(after.refused && after.duty == [0.; 2]);
    }
}

/// Read the current installed profile and the trace of each independent
/// stop study. This path never constructs a serial transport or activation.
pub(in crate::driver::ailuros_project) fn acceptance(
    s: &Session,
    limits_id: &str,
    simulations: &str,
    measured: &str,
    human_stop: String,
    stationary: String,
) -> Result<lince_ailuros_project::acceptance::campaign::safety::Safeguards, String> {
    use lince_ailuros_project::acceptance::campaign::safety::Safeguards;
    let (choice, envelope) = limits::current(s, limits_id)?;
    let (config, _) = live::installed(s, limits_id)?;
    let key = Key::new("operating", limits_id)?;
    let field = key.result::<limits::Envelope>(s)?;
    let mut inputs = field.inputs;
    inputs.add(s, &key.output())?;
    let target = limits::target(s, &choice.folder)?;
    for path in [
        "src/configured.rs",
        lince_ailuros::firmware::record::FILE,
        lince_ailuros::firmware::origin::INSTALLATION_FILE,
    ] {
        inputs.add(s, &target.path(path))?;
    }
    let controller = comparison::selected(s, &choice.adopted, &mut inputs)?;
    let mut simulation = std::collections::BTreeMap::new();
    for id in simulations
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        let (cause, path) = faults::acceptance(s, id, &controller, &mut inputs)?;
        if simulation.insert(cause, path).is_some() {
            return Err("Choose one simulation for each required fault.".into());
        }
    }
    let mut physical = vec![];
    for id in measured
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        physical.push(trials::acceptance(
            s,
            id,
            &controller,
            &envelope.serials,
            &mut inputs,
        )?)
    }
    Ok(Safeguards {
        limits: limits_id.into(),
        controller,
        serials: envelope.serials,
        duration_ns: envelope.activation_ns,
        window: lince_ailuros_project::acceptance::campaign::safety::window(
            config.activation_ns,
            config.limits.speed_m_s,
            config.limits.workspace_m,
            config.limits.braking_m,
        ),
        human_stop,
        stationary,
        simulation,
        physical,
        pins: inputs.0,
    })
}
