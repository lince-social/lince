//! Recalculate a design envelope for the selected adopted controller and
//! current assembly. The portable profile contains no command, authority
//! or live session. It expires with any change in the read set.
use super::*;
use crate::driver::ailuros_project::{power::power_of, project};
use lince_ailuros::{
    firmware as fw, local::Config as Local, motion::Limits as Physical, profile::Chip, project::c3,
};
use motion::odometry::Pod;

const SIGNATURE: &str = "// Generated Ailuros paired controller limits";
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Choice {
    pub adopted: String,
    pub paths: String,
    pub folder: String,
    window: u64,
    brake_n: f64,
    basis: String,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Envelope {
    pub identity: u64,
    pub pod_ids: [u64; 2],
    pub serials: [String; 2],
    scales: [f64; 2],
    radius: [f64; 2],
    track: f64,
    pub timing: [u64; 4],
    pub motion: [f64; 3],
    protection: [f64; 3],
    zone: [f64; 4],
    tuning: [f64; 4],
    pub activation_ns: u64,
    pub physical: bool,
    summary: String,
}
impl Envelope {
    pub fn profile(&self) -> Result<Local, String> {
        if !self.physical {
            return Err(
                "Supply measured calibration and identify the physical firmware target first."
                    .into(),
            );
        }
        let [period_ns, command_age_ns, sensor_age_ns, watchdog_ns] = self.timing;
        let [speed_m_s, steering_rad_s, acceleration_m_s2] = self.motion;
        let [current_a, temperature_k, braking_m] = self.protection;
        let [kp, ki, filter, max_duty] = self.tuning;
        let limits = Physical {
            identity: self.identity,
            track_m: self.track,
            radius_m: self.radius,
            period_ns,
            watchdog_ns,
            command_age_ns,
            sensor_age_ns,
            speed_m_s,
            steering_rad_s,
            acceleration_m_s2,
            current_a,
            temperature_k,
            workspace_m: self.zone,
            braking_m,
            kp,
            ki,
            filter,
            max_duty,
        };
        let profile = Local {
            limits,
            pods: self.pod_ids,
            scales: self.scales,
            activation_ns: self.activation_ns,
        };
        if !profile.valid() {
            return Err("Review the paired target periods, identities, window and scales.".into());
        }
        Ok(profile)
    }
    pub fn source(&self) -> Result<String, String> {
        let p = self.profile()?;
        // The profile has only bounded numeric fields. No user-entered
        // names, paths, measurements or protocol bytes become Rust text.
        let body = format!(
            "use lince_head_firmware::{{local::Config,motion::Limits}};\npub const PROFILE:Option<Config>=Some({p:?});\n"
        );
        Ok(format!(
            "{SIGNATURE} {}\n{body}",
            sha256_hex(body.as_bytes())
        ))
    }
}
fn identity(bytes: &[u8]) -> Result<u64, String> {
    u64::from_str_radix(&sha256_hex(bytes)[..16], 16)
        .ok()
        .filter(|n| *n != 0)
        .ok_or("Cannot bind this configuration.".into())
}
pub(super) fn target(s: &Session, folder: &str) -> Result<fw::Controller, String> {
    fw::Controllers::read(s.bytes_of(fw::PATH))?
        .all()
        .iter()
        .find(|c| c.folder == folder)
        .cloned()
        .ok_or_else(|| "Choose the folder created with Add paired drive target.".into())
}
fn installation(
    s: &Session,
    c: &fw::Controller,
    pods: &[Pod; 2],
    slots: &[String; 2],
    read: &mut Inputs,
) -> Result<(), String> {
    for p in pods {
        p.check()?;
    }
    calibrated_pods(s, slots, pods.each_ref().map(|p| p.serial.as_str()))?;
    read.add(s, fw::PATH)?;
    for name in [
        "src/main.rs",
        "src/lib.rs",
        "src/local.rs",
        "src/motion.rs",
        "target.json",
        "pins.json",
        "board.json",
        "Cargo.toml",
        "Cargo.lock",
    ] {
        read.add(s, &c.path(name))?
    }
    let pins = c3::PinBindings::read(
        s.bytes_of(&c.path("pins.json"))
            .ok_or("Missing paired pin map.")?,
        Chip::Esp32C3,
    )?;
    let target = c3::TargetDescriptor::read(
        s.bytes_of(&c.path("target.json"))
            .ok_or("Missing target.")?,
    )?;
    if target.transport != "wired" || Chip::parse(&target.chip)? != Chip::Esp32C3 {
        return Err("Use a wired C3 paired target.".into());
    }
    let nets = crate::driver::ailuros_project::circuit::net_names(s)?;
    fw::wired(&target, &pins, Some(&nets))?;
    for path in crate::driver::ailuros_project::firmware::verified_wiring(s, c)? {
        read.add(s, path)?;
    }
    read.add(s, &c.path(lince_ailuros::project::revision::REVISION))?;
    let fixed = fw::motion_bindings();
    if pins.by_signal.len() != fixed.by_signal.len()
        || fixed.by_signal.iter().any(|(name, pin)| {
            pins.by_signal
                .get(name)
                .is_none_or(|v| v.gpio != pin.gpio || v.role != pin.role || v.net.is_none())
        })
    {
        return Err("Map every paired-target signal to its actual net and match the board driver's GPIO and role.".into());
    }
    if s.bytes_of(&c.path("src/configured.rs")).is_none() {
        return Err("Choose the paired physical firmware package.".into());
    }
    Ok(())
}

fn calculate(
    choice: &Choice,
    p: &Plan,
    m: &Model,
    pods: &[Pod; 2],
    supply_limit: f64,
    id: u64,
    physical: bool,
) -> Result<Envelope, String> {
    p.check(&m.c)?;
    let l = p.limits(&m.rig, id)?;
    let a = m.rig.axle;
    let base = &m.rig.base;
    let chassis = base.chassis;
    let [x0, y0, x1, y1] = l.workspace_m;
    if choice.basis.trim().is_empty()
        || choice.basis.len() > 256
        || !choice.brake_n.is_finite()
        || choice.brake_n <= 0.
        || !supply_limit.is_finite()
        || supply_limit <= a.other_a
        || choice.window == 0
        || choice.window > 60_000_000_000
    {
        return Err("Give a positive supported braking force and its basis, a known source current above auxiliary demand and a window of at most 60 s.".into());
    }
    if base.floor.threshold.is_some() {
        return Err("The operating envelope requires an unobstructed surface. Resolve thresholds separately.".into());
    }
    let initial = base.initial(m.c.step as f64 * 1e-9)?;
    let traction = base.contact.friction * (initial.forces_n[0][2] + initial.forces_n[1][2]);
    let slope = base.floor.slope_deg.to_radians();
    let gravity = chassis.kg * 9.81 * slope.sin().abs();
    let resistance = gravity + chassis.kg * 9.81 * slope.cos() * base.floor.rolling;
    let mut available = 0.;
    let mut effective = chassis.kg;
    let mut speed = l.speed_m_s;
    let mut current = l.current_a.min((supply_limit - a.other_a) * 0.5);
    let open = a.supply_v - a.other_a * a.shared_ohm;
    // Bound both branch currents at the slowest winding and lowest
    // usable supply. Leave back EMF room for the declared wheel rate.
    for (i, w) in a.wheels.iter().enumerate() {
        if a.shared_ohm > 0. {
            current = current.min((open - m.rig.drives[i].threshold) / (2. * a.shared_ohm))
        }
        let radius = (pods[i].radius - pods[i].tolerance) * 0.001;
        let required = w.k * l.speed_m_s / radius;
        let resistance = w.lead_ohm + w.winding_ohm + 2. * a.shared_ohm * l.max_duty;
        current = current.min((open * l.max_duty - required) / resistance)
    }
    if !current.is_finite() || current <= 0. {
        return Err("Reduce the requested speed or revise the shared power path.".into());
    }
    let voltage = a.supply_v - (a.other_a + 2. * current) * a.shared_ohm;
    if voltage <= 0. || m.rig.drives.iter().any(|v| voltage < v.threshold) {
        return Err(format!(
            "Worst shared rail {voltage:.5} V falls below an operating limit. Reduce the declared current or revise the source path."
        ));
    }
    for i in 0..2 {
        let pod = &pods[i];
        pod.check()?;
        let wheel = a.wheels[i];
        let small = 0.001 * (pod.radius - pod.tolerance);
        let large = 0.001 * (pod.radius + pod.tolerance);
        if physical
            && ((pod.gear * f64::from(pod.ticks) - p.encoder[i]).abs() > 1e-6
                || (pod.radius * 0.001 - chassis.radius_m).abs() > 0.001 * pod.tolerance + 1e-8)
        {
            return Err(format!(
                "Reconcile the effective encoder scale and rolling radius of {} with the adopted controller and Motion study.",
                pod.serial
            ));
        }
        if m.heat[i].start >= l.temperature_k {
            return Err(format!(
                "{} starts at the winding temperature limit.",
                pod.serial
            ));
        }
        // Powered travel uses constants referred to the wheel shaft.
        // The signed gearbox scale only converts the motor encoder.
        effective += wheel.inertia / (small * small);
        let emf = voltage * l.max_duty - current * (wheel.winding_ohm + wheel.lead_ohm);
        speed = speed.min(emf * small / wheel.k);
        available += (wheel.k * current - wheel.drag * l.speed_m_s / small) / large;
    }
    let acceleration =
        ((available.min(traction) - resistance) / effective).min(l.acceleration_m_s2);
    let brake = (choice.brake_n.min(traction) - gravity) / effective;
    if !(acceleration > 0. && brake > 0. && speed > 0. && effective.is_finite()) {
        return Err("Current, traction, grade, braking force or back EMF leave no supported positive envelope.".into());
    }
    let delay = (l.command_age_ns.max(l.sensor_age_ns).max(l.watchdog_ns) as f64
        + l.period_ns as f64)
        * 1e-9;
    // v*delay + v²/(2*a) <= declared margin. Use a form that does
    // not lose precision at long reaction times.
    let safe = 2. * l.braking_m / (delay + (delay * delay + 2. * l.braking_m / brake).sqrt());
    speed = speed.min(safe);
    let steering = l.steering_rad_s.min(2. * speed / l.track_m);
    if !(speed > 0. && steering > 0.)
        || base.start.at_m[0] < x0 + l.braking_m
        || base.start.at_m[0] > x1 - l.braking_m
        || base.start.at_m[1] < y0 + l.braking_m
        || base.start.at_m[1] > y1 - l.braking_m
    {
        return Err("No movement margin at the initial pose, or no admissible speed.".into());
    }
    let serials = [0, 1].map(|i| pods[i].serial.clone());
    let pod_ids = [
        identity(&serde_json::to_vec(&pods[0]).map_err(|e| e.to_string())?)?,
        identity(&serde_json::to_vec(&pods[1]).map_err(|e| e.to_string())?)?,
    ];
    if serials[0] == serials[1] || pod_ids[0] == pod_ids[1] {
        return Err("Bind two distinct drive pods.".into());
    }
    let summary = format!(
        "{} · configuration {id:016x} · units {:?} · bus identities {pod_ids:?}\nMass {:.6} kg · effective {:.6} kg · current limited to {current:.6} A per winding · worst shared rail {voltage:.6} V\nSpeed {speed:.7} m/s · turn {steering:.7} rad/s · acceleration {acceleration:.7} m/s² · maximum {} K\nWorkspace {:?} m · braking margin {} m · delay {delay:.6} s · calculated stopping distance {:.8} m\nPeriod, request age, observation age, watchdog {:?} ns · activation up to {} ns\nStraight-line estimate on this grade with initial support loads. Minimum net deceleration {brake:.7} m/s² from {} N · {}. Physical stopping requires separate observations.",
        if physical {
            "Configured design"
        } else {
            "Simulation only"
        },
        serials,
        chassis.kg,
        effective,
        l.temperature_k,
        p.zone,
        l.braking_m,
        speed * delay + speed * speed / (2. * brake),
        p.timing,
        choice.window,
        choice.brake_n,
        choice.basis
    );
    let result = Envelope {
        identity: id,
        pod_ids,
        serials,
        scales: [0, 1].map(|i| pods[i].counts_per_rad()),
        radius: [0, 1].map(|i| pods[i].radius * 1e-3),
        track: l.track_m,
        timing: p.timing,
        motion: [speed, steering, acceleration],
        protection: [current, l.temperature_k, l.braking_m],
        zone: p.zone,
        tuning: p.tuning,
        activation_ns: choice.window,
        physical,
        summary,
    };
    if physical {
        result.profile()?;
    }
    Ok(result)
}

fn resolve(s: &Session, key: &Key, c: &Choice) -> Result<(Inputs, Envelope), String> {
    let mut read = key.inputs(s, [])?;
    let name = comparison::selected(s, &c.adopted, &mut read)?;
    let paths = Key::new(paths::Compare::KIND, &c.paths)?;
    let pair = paths.read::<paths::Pairing>(s)?;
    let track = paths.result::<paths::Paths>(s)?;
    read.include(&track.inputs)?;
    read.add(s, &paths.output())?;
    if pair.controller != name || track.data.fixes.len() < 2 {
        return Err("Recompute the pod paths for the adopted controller.".into());
    }
    let controller = Key::new(Controller::KIND, &name)?;
    read.add(s, &controller.path())?;
    let plan = controller.read::<Plan>(s)?;
    let (m, _) = model(s, &plan, &mut read)?;
    let maximum = power_of(s)?
        .supply
        .and_then(|s| s.max_amps)
        .ok_or("State the maximum source current before calculating operating limits.")?;
    let (current, note) = maximum.at(
        Some(m.heat[0].slab.ambient.max(m.heat[1].slab.ambient) - 273.15),
        "Source current",
    )?;
    let physical = !c.folder.is_empty();
    if physical {
        if pair.source.trim().is_empty()
            || pair.source == "simulation"
            || pair.history.len() < 2
            || pair.history.len() != track.data.fixes.len()
        {
            return Err("Enter measured synchronized encoder and tracker readings for these units in Pod paths first.".into());
        }
        installation(s, &target(s, &c.folder)?, &pair.pods, &m.rig.base.wheels, &mut read)?;
    }
    let id = identity(&serde_json::to_vec(&read).map_err(|e| e.to_string())?)?;
    let mut result = calculate(c, &plan, &m, &pair.pods, current, id, physical)?;
    result.summary.push_str(&format!(
        "\nSource ceiling {current:.6} A · {} · {}",
        maximum.source,
        note.unwrap_or_default()
    ));
    Ok((read, result))
}

struct Operating;
impl Study<6> for Operating {
    type Config = Choice;
    type Output = Envelope;
    const KIND: &'static str = "operating";
    const TITLE: &'static str = "Operating limits";
    fn parse(
        &self,
        _: &Shared,
        [adopted, paths, folder, window, force, basis]: [String; 6],
    ) -> Result<Choice, String> {
        Key::new("adopted", &adopted)?;
        Key::new(paths::Compare::KIND, &paths)?;
        Ok(Choice {
            adopted,
            paths,
            folder,
            window: window
                .parse()
                .map_err(|_| "Give a whole activation window in ns.")?,
            brake_n: forms::positive(&force)?,
            basis,
        })
    }
    fn fields(&self, c: &Choice) -> [String; 6] {
        [
            c.adopted.clone(),
            c.paths.clone(),
            c.folder.clone(),
            c.window.to_string(),
            c.brake_n.to_string(),
            c.basis.clone(),
        ]
    }
    fn prepare(&self, s: &Session, k: Key, c: Choice) -> Result<Job, String> {
        let (read, result) = resolve(s, &k, &c)?;
        Ok(Box::new(move || {
            k.produce(read, "assembled-limits/1", result, vec![])
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Choice,
        f: &Field<Envelope>,
        _: &str,
    ) -> Result<String, String> {
        Ok(f.data.summary.clone())
    }
}

pub(super) fn current(s: &Session, id: &str) -> Result<(Choice, Envelope), String> {
    let key = Key::new(Operating::KIND, id)?;
    let c = key.read::<Choice>(s)?;
    let field = key.result::<Envelope>(s)?;
    let (inputs, current) = resolve(s, &key, &c)?;
    if inputs != field.inputs || current != field.data {
        return Err("Recalculate the limits after a change to the assembly, power, firmware or calibration.".into());
    }
    Ok((c, current))
}
fn generated(bytes: &[u8]) -> bool {
    if bytes == fw::UNCONFIGURED.as_bytes() {
        return true;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let Some((stamp, body)) = text.split_once('\n') else {
        return false;
    };
    stamp == format!("{SIGNATURE} {}", sha256_hex(body.as_bytes()))
}
fn configure(s: &mut Session, id: &str, typed: Choice) -> Result<String, String> {
    let (c, limits) = current(s, id)?;
    if c != typed {
        return Err("Save and recalculate the edited operating limits first.".into());
    }
    let name = target(s, &c.folder)?.path("src/configured.rs");
    let bytes = limits.source()?.into_bytes();
    let old = s
        .bytes_of(&name)
        .ok_or("Missing paired target limits module.")?;
    if !generated(old) {
        return Err(format!(
            "Preserve your edits to {name} first. Only an untouched generated profile can be replaced here."
        ));
    }
    if old != bytes.as_slice() {
        s.stage_source(&name, bytes, lince_ailuros_package::Role::Source)
            .map_err(|e| e.to_string())?;
    }
    Ok(format!(
        "{name} · configured {:016x}. Review, build and install separately. Motion remains disabled.",
        limits.identity
    ))
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    let f = forms::panel(
        w,
        body,
        v,
        Operating,
        &[
            "Select an adopted comparison and matching Pod paths. State the supported net braking force before grade correction and cite its basis. A blank target keeps this study in simulation.",
            "For a physical profile, enter the paired firmware folder, map its signals, install calibrated units and use measured Pod paths. Recompute after a pod or payload change. Applying only stages Rust settings.",
        ],
        [
            ("Adopted comparison", "choice", 110.),
            ("Pod paths", "pair", 105.),
            ("Paired folder", "", 110.),
            ("Max window ns", "5000000000", 135.),
            ("Braking N", "", 85.),
            ("Braking basis", "", 215.),
        ],
        "summary",
    );
    let view = v.clone();
    look::button(w, f.section, "Apply physical profile", move |w| {
        let Some(shared) = view.shared(w) else {
            return view.say(w, "Open an assembly first.");
        };
        let id = look::field_text(w, f.id);
        let outcome = Operating
            .parse(
                &shared,
                f.entries
                    .map(|id| look::field_text(w, id).trim().to_owned()),
            )
            .and_then(|c| configure(&mut shared.session.borrow_mut(), id.trim(), c));
        match outcome {
            Ok(note) => {
                *shared.work.contents.borrow_mut() =
                    project::staged_contents(&shared.session.borrow());
                shared.changed(w);
                view.say(w, note)
            }
            Err(e) => view.say(w, e),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_drive_recomputes_stopping_distance_and_closes_on_unknown_limits() {
        let (mut plan, mut model) = super::super::tests::fixture();
        let choice = Choice {
            adopted: "first".into(),
            paths: "pair".into(),
            folder: "head".into(),
            window: 1_000_000_000,
            brake_n: 0.2,
            basis: "fixture".into(),
        };
        let mut pods = [0, 1].map(|i| Pod {
            serial: format!("pod-{i}"),
            sign: if i == 0 { 1 } else { -1 },
            gear: 1.,
            radius: 50.,
            ticks: 4096,
            tolerance: 0.1,
            revision: "1".into(),
        });
        let before = calculate(&choice, &plan, &model, &pods, 1.5, 31, true).unwrap();
        pods[1].serial = "replacement".into();
        pods[1].revision = "2".into();
        model.rig.base.spin[1] = 0.003;
        model.rig.axle.wheels[1].inertia = 0.003;
        let next = calculate(&choice, &plan, &model, &pods, 1.5, 32, true).unwrap();
        assert_eq!(next.pod_ids[0], before.pod_ids[0]);
        assert_ne!(next.pod_ids[1], before.pod_ids[1]);
        assert_ne!(next.source().unwrap(), before.source().unwrap());
        let mass = 1. + (0.001 + 0.003) / (0.0499 * 0.0499);
        let [speed, _, accel] = next.motion;
        assert!(speed < before.motion[0] && accel < before.motion[2]);
        assert!((0.11 * speed + speed * speed * mass / 0.4 - 0.05).abs() < 1e-9);
        let allowed = next.profile().unwrap().limits;
        assert_eq!(
            (allowed.command_age_ns, allowed.sensor_age_ns),
            (50_000_000, 100_000_000)
        );
        assert_eq!((allowed.current_a, allowed.temperature_k), (0.75, 340.));
        assert_eq!(allowed.workspace_m, [-1., -1., 1., 1.]);
        let refused = |p: &Plan| calculate(&choice, p, &model, &pods, 1.5, 33, true).is_err();
        for i in 0..4 {
            let age = std::mem::take(&mut plan.timing[i]);
            assert!(refused(&plan), "timing {i}");
            plan.timing[i] = age;
        }
        for i in 0..3 {
            let cap = std::mem::take(&mut plan.motion[i]);
            assert!(refused(&plan), "motion {i}");
            plan.motion[i] = cap;
            let value = std::mem::take(&mut plan.protection[i]);
            assert!(refused(&plan), "protection {i}");
            plan.protection[i] = value;
        }
        plan.zone[2] = plan.zone[0];
        assert!(refused(&plan));
    }

    #[test]
    fn operating_limits_recompute_after_payload_and_refuse_unknown_calibration() {
        let (p, mut m) = super::super::tests::fixture();
        let c = Choice {
            adopted: "first".into(),
            paths: "pair".into(),
            folder: "head".into(),
            window: 1_000_000_000,
            brake_n: 0.2,
            basis: "fixture".into(),
        };
        let mut pods = [0, 1].map(|i| Pod {
            serial: format!("pod-{i}"),
            sign: if i == 0 { 1 } else { -1 },
            gear: 1.,
            radius: 50.,
            ticks: 4096,
            tolerance: 0.1,
            revision: "1".into(),
        });
        let a = calculate(&c, &p, &m, &pods, 1.5, 31, true).unwrap();
        assert_eq!(a.protection[0], 0.75);
        let mass = 1. + 2. * 0.001 / (0.0499 * 0.0499);
        let v = a.motion[0];
        assert!((v * 0.11 + v * v * mass / 0.4 - 0.05).abs() < 1e-9);
        let mut source = a.source().unwrap();
        assert!(generated(source.as_bytes()));
        source.push(' ');
        assert!(!generated(source.as_bytes()));
        m.rig.base.chassis.kg = 2.;
        let b = calculate(&c, &p, &m, &pods, 1.5, 32, true).unwrap();
        assert!(a.motion[0] > b.motion[0] && a.motion[2] > b.motion[2]);
        pods[1].ticks = 0;
        assert!(calculate(&c, &p, &m, &pods, 1.5, 33, true).is_err());
    }
}
