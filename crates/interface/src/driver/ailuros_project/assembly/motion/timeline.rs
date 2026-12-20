//! The prescribed reference uses exact differential-drive arcs. Force-limited
//! motion is kept as a separate prediction with its own samples.
use super::*;
use std::f64::consts::TAU;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sample {
    pub at_ns: u64,
    pub pose: Pose2,
    pub wheel_rad_s: [f64; 2],
    pub normal_n: [f64; 3],
    pub contact: Option<lince_dynamics::jointed::ground::Prediction>,
    pub speed_m_s: f64,
    pub yaw_rad_s: f64,
    pub joints: Vec<spatial::Reading>,
    pub shafts: Vec<drives::Shaft>,
    pub at_rest: bool,
    pub warning: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Timeline {
    pub report: String,
    pub ground_report: String,
    pub contributions: Vec<String>,
    pub inertia_kg_m2: [[f64; 3]; 3],
    pub samples: Vec<Sample>,
    pub(super) keys: replay::Keys,
}

impl Sample {
    pub fn summary(&self) -> String {
        let mut text = format!(
            "{} ns · axle {:.5?} mm · heading {:.7} rad · wheels {:.5?} rad · wheel travel {:.5} mm · body travel {:.5} mm · {:.5} m/s · yaw rate {:.6} rad/s · left, right, caster {:.5?} N · {} {}",
            self.at_ns,
            self.pose.at_m.map(|x| x * 1e3),
            self.pose.heading_rad,
            self.pose.wheel_angle_rad,
            self.pose.wheel_travel_m * 1e3,
            self.pose.body_travel_m * 1e3,
            self.speed_m_s,
            self.yaw_rad_s,
            self.normal_n,
            if self.at_rest { "at rest" } else { "moving" },
            self.warning
        );
        for j in &self.joints {
            text.push_str(&format!(" | mate{} · travel {:.7} · rate {:.6}/s {} · on b {:.5?} N, {:.5?} Nm about {:.5?} m · joint power {:.6} W", j.mate+1,j.q,j.rate,if j.limit{"at stop"}else{""},j.force_n,j.moment_nm,j.point_m,j.joint_power_w));
            if j.free_rotation_rad > 1e-7 || j.free_translation_m.iter().any(|v| v.abs() > 1e-7) {
                text.push_str(&format!(" · free displacement {:.7?} m · free rotation {:.7} rad",
                    j.free_translation_m, j.free_rotation_rad));
            }
        }
        for shaft in &self.shafts {
            if let Some(j) = self.joints.get(shaft.mate) {
                text.push_str(&format!(" | mate {} · drag {:.7} · reached {:.7} · difference {:+.7} · {} {} · motor effort {:.6} at {:.6}/s · output {:.5} W · work {:.6} J · losses {:.6} W, {:.6} J",
                    shaft.mate+1,shaft.dragged,j.q,j.q-shaft.dragged,
                    if !shaft.powered{"passive"}else if shaft.engaged{"engaged"}else{"taking up backlash"},
                    if shaft.limited{"at drive limit"}else{""},shaft.motor_effort,shaft.motor_speed,shaft.power_w,shaft.work_j,shaft.loss_w,shaft.loss_j));
            }
        }
        if self.at_ns == 0 && !self.joints.is_empty() {
            text.push_str(" · initial pose before the first impulse")
        }
        text
    }
}
pub(super) fn input(c: &Config) -> [Input; 2] {
    [0, 1].map(|joint| Input::Prescribed {
        joint,
        series: c
            .commands
            .iter()
            .map(|k| (k.time_ns, k.turns[joint] * TAU))
            .collect(),
    })
}
pub(super) fn start(c: &Config) -> study::Sample {
    study::Sample {
        at_ns: 0,
        travel: c.branch.as_ref().map(|b| b.base).unwrap_or(Pose2 {
            at_m: [c.start[0] * 1e-3, c.start[1] * 1e-3],
            heading_rad: c.start[2].to_radians(),
            ..Default::default()
        }),
    }
}
fn one(
    c: &Config,
    m: &Model,
    s: study::Sample,
    before: Option<&Sample>,
    rig: &mut Mechanism,
) -> Result<Sample, String> {
    let assembly = &m.assembly;
    let g = road::gravity(&c.floor, s.travel.heading_rad);
    let (joints, shafts) = drives::advance(c, m, rig, g, before)?;
    let mut bodies = assembly.bodies.clone();
    for (b, at) in bodies.iter_mut().zip(rig.centres()?) {
        b.centre_m = at
    }
    let loads = study::floor_loads(&bodies, &assembly.constraints, g, [0.; 3])
        .map_err(|e| e.to_string())?;
    let normal_n = m.floor.map(|i| loads.normal_n[&i].max(0.));
    let mut warnings = vec![];
    let contact = match road::predict(c, m, rig, s.travel, before) {
        Ok(p) => p,
        Err(e) => {
            warnings.push(format!("Ground prediction stopped · {e}"));
            None
        }
    };
    for (i, &source) in m.floor.iter().enumerate() {
        if loads.lifting.contains(&source) {
            warnings.push(format!(
                "{} separated · tipping risk",
                ["left", "right", "caster"][i]
            ))
        }
    }
    let wheel_rad_s = before
        .map(|last| {
            let dt = (s.at_ns - last.at_ns) as f64 * 1e-9;
            [0, 1].map(|i| (s.travel.wheel_angle_rad[i] - last.pose.wheel_angle_rad[i]) / dt)
        })
        .unwrap_or_default();
    let (speed_m_s, yaw_rad_s) = m.base.body_rates(wheel_rad_s[0], wheel_rad_s[1]);
    Ok(Sample {
        at_ns: s.at_ns,
        pose: s.travel,
        wheel_rad_s,
        normal_n,
        contact,
        speed_m_s,
        yaw_rad_s,
        joints,
        shafts,
        at_rest: rig.at_rest() && wheel_rad_s.iter().all(|v| v.abs() < 1e-9)
            && contact.is_some_and(|p| p.stopped && !p.separated.contains(&true)),
        warning: warnings.join(" · "),
    })
}

/// Transform the pair of action and reaction wrenches back into the two
/// moving part datums. Each receives its load at its own attachment point,
/// including when a sliding joint carries a transverse reaction.
fn pairs(m: &Model, rig: &Mechanism, s: &Sample, out: &mut Vec<Point>) -> Result<(), String> {
    use lince_scene::doc::rotate;
    if s.at_ns == 0 {
        return Ok(());
    }
    for j in &s.joints {
        let constraint = &m.assembly.constraints[j.mate];
        for (end, side, i, sign) in [(0, "a", constraint.a, -1.), (1, "b", constraint.b, 1.)] {
            let rotation = rig.orientation_change(i)?;
            let inv = spatial::inverse(rotation);
            let frame = &m.frames[i];
            let initial = m.anchors[j.mate][end];
            let arm = model::sub(initial, m.assembly.bodies[i].centre_m);
            let point = model::add(rig.state(i)?.at, rotate(rotation, arm));
            let offset = model::sub(j.point_m, point);
            let moment = model::add(j.moment_nm, model::cross(offset, j.force_n));
            let local = |v| {
                frame
                    .basis
                    .map(|axis| model::dot(axis, rotate(inv, v)) * sign)
            };
            out.push(Point {
                site: format!("mate{}-{side}", j.mate + 1),
                occurrence: frame.name.clone(),
                at_ns: s.at_ns,
                at_mm: frame.from_common(initial).map(|x| x * 1000.),
                force_n: Some(local(j.force_n)),
                moment_nm: Some(local(moment)),
                loss_w: s
                    .shafts
                    .iter()
                    .find(|d| d.mate == j.mate && side == "b")
                    .map(|d| d.loss_w),
            });
        }
    }
    Ok(())
}

pub(super) fn run(
    c: &Config,
    m: &Model,
    keys: replay::Keys,
    restore: Option<replay::Resume>,
) -> Result<(Timeline, Vec<Point>), String> {
    let [left, right] = input(c);
    let until = c.commands.last().ok_or("Give a prescribed input")?.time_ns;
    let step = c.settings.step_ns;
    let n = (until / step + 1) as usize;
    let count = m.assembly.constraints.len() * 2 * n;
    if count > 100_000 {
        return Err("Shorten the run to keep at most 100000 location samples".into());
    }
    let settings =
        StudySettings::from_json(&serde_json::to_string(&c.settings).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut rig = Mechanism::new(&m.assembly, m.chassis, &settings, &m.half)?;
    let trace = |from, to| {
        m.base
            .trace(&left, &right, step, to, study::Prediction::Ideal, from)
            .map_err(|e| e.to_string())
    };
    let path = if let Some(ref old) = restore {
        let state = old.check(&keys)?;
        if state.at_ns > until || state.at_ns % step != 0 {
            return Err("Checkpoint is between steps or outside the run".into());
        }
        let mut prefix = trace(start(c), state.at_ns)?;
        if prefix.pop() != Some(state) {
            return Err("Checkpoint position differs from the prescribed prefix".into());
        }
        prefix.extend(trace(state, until)?);
        prefix
    } else {
        trace(start(c), until)?
    };
    let mut samples = Vec::with_capacity(n);
    let mut points = Vec::with_capacity(count);
    let mut measures = road::Measures::default();
    let mut aborted = None;
    for pose in path {
        let sample = one(c, m, pose, samples.last(), &mut rig)?;
        measures.add(&sample);
        if sample.contact.is_none() && !sample.warning.is_empty() && aborted.is_none() {
            aborted = Some(sample.warning.clone())
        }
        pairs(m, &rig, &sample, &mut points)?;
        for (i, contact) in c.contacts.iter().enumerate() {
            let body = m.assembly.constraints[m.floor[i]].b;
            let inv = spatial::inverse(rig.orientation_change(body)?);
            let project = |v| {
                m.contact_axes[i].map(|axis| model::dot(axis, lince_scene::doc::rotate(inv, v)))
            };
            if let Some(p) = sample.contact {
                points.push(Point {
                    site: ["grip-left", "grip-right", "grip-caster"][i].into(),
                    occurrence: contact.slot.clone(),
                    at_ns: sample.at_ns,
                    at_mm: contact.local_mm,
                    force_n: Some(project(p.forces_n[i])),
                    // This point contact transmits a force with no free couple.
                    moment_nm: Some([0.; 3]),
                    loss_w: Some(p.loss_w[i]),
                });
            }
            let local = project([0., 0., sample.normal_n[i]]);
            points.push(Point {
                site: ["left", "right", "caster"][i].into(),
                occurrence: contact.slot.clone(),
                at_ns: sample.at_ns,
                at_mm: contact.local_mm,
                force_n: Some(local),
                moment_nm: Some([0.; 3]),
                loss_w: None,
            });
        }
        samples.push(sample);
    }
    let ground_report = match refine(c, m, &settings, until) {
        Ok((fine, ideal)) => {
            let delta = if fine.end_ns == measures.end_ns {
                format!(
                    "change in distance {:+.6} mm · peak load {:+.6} N",
                    (fine.distance_m - measures.distance_m) * 1000.,
                    fine.peak_n - measures.peak_n
                )
            } else {
                "predictions end at different instants".into()
            };
            format!(
                "Simulated grade {}° · rolling {} · rounded threshold {:?} · {} · {} · half step {} ns · {} · {delta} · ideal half-step axle {:.6?} mm, yaw {:.7} rad · quasi-static pitch, ends at separation before rebound",
                c.floor.slope_deg,
                c.floor.rolling,
                c.floor.threshold,
                measures.text(),
                aborted.unwrap_or_default(),
                step / 2,
                fine.text(),
                ideal.at_m.map(|x| x * 1e3),
                ideal.heading_rad
            )
        }
        Err(e) => format!(
            "{} · {} · half step refused · {e}",
            measures.text(),
            aborted.unwrap_or_default()
        ),
    };
    let comparison = restore
        .map(|old| old.compare(&samples))
        .transpose()?
        .unwrap_or_default();
    Ok((
        Timeline {
            ground_report,
            contributions: mass::contributions(&m.assembly),
            inertia_kg_m2: m.assembly.transformed.inertia_kg_m2,
            keys,
            report: format!(
                "Ideal rolling · quasistatic normal reactions · {comparison} · {}",
                m.report
            ),
            samples,
        },
        points,
    ))
}

/// Reintegrate the shaft, moving bodies and ground impulses from zero.
/// Keep only the last fine step and the extrema.
fn refine(
    c: &Config,
    m: &Model,
    settings: &StudySettings,
    until: u64,
) -> Result<(road::Measures, Pose2), String> {
    let mut fine = c.clone();
    fine.settings.step_ns /= 2;
    let mut settings = settings.clone();
    settings.step_ns /= 2;
    let mut rig = Mechanism::new(&m.assembly, m.chassis, &settings, &m.half)?;
    let [left, right] = input(&fine);
    let path = m
        .base
        .trace(
            &left,
            &right,
            settings.step_ns,
            until,
            study::Prediction::Ideal,
            start(&fine),
        )
        .map_err(|e| e.to_string())?;
    let mut measures = road::Measures::default();
    let mut old = None;
    for pose in path {
        let sample = one(&fine, m, pose, old.as_ref(), &mut rig)?;
        if sample.contact.is_none() && sample.warning.contains("Ground prediction stopped") {
            return Err(sample.warning);
        }
        measures.add(&sample);
        old = Some(sample);
    }
    Ok((measures, old.ok_or("No half-step samples")?.pose))
}
