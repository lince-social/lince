//! Compare an integrated request, fused estimate and independent reference
//! without treating simulated motion as a physical observation.
use super::*;
use crate::driver::ailuros_project::library::draw::{Canvas, blank_png};
use lince_content::{
    image::ImageFit,
    rows::{Role, Semantics},
    style::{LayoutStyle, Visual},
};
use motion::odometry::{self, Fix, Pod, Reading};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Synthetic {
    pub ns: u64,
    pub angle: [f64; 2],
    pub yaw: f64,
    pub rate: f64,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Pairing {
    pub controller: String,
    pub pods: [Pod; 2],
    pub errors: [f64; 3],
    pub weight: f64,
    pub history: Vec<Reading>,
    pub source: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Paths {
    labels: [String; 2],
    summary: String,
    pub fixes: Vec<Fix>,
}
fn pod(line: &str) -> Result<Pod, String> {
    let fields = line.split_whitespace().collect::<Vec<_>>();
    let [id, sign, ratio, r, ticks, error, revision] = fields.as_slice() else {
        return Err("Enter pod serial, direction, gear ratio, effective radius in mm, counts per motor turn, radius error in mm and firmware revision.".into());
    };
    let p = Pod {
        serial: id.to_string(),
        sign: sign.parse().map_err(|_| "Use 1 or -1 for direction.")?,
        gear: forms::positive(ratio)?,
        radius: forms::positive(r)?,
        ticks: ticks
            .parse()
            .map_err(|_| "Give whole encoder counts per motor turn.")?,
        tolerance: forms::number(error)?,
        revision: revision.to_string(),
    };
    p.check()?;
    Ok(p)
}
fn fields(p: &Pod) -> String {
    format!(
        "{} {} {} {} {} {} {}",
        p.serial, p.sign, p.gear, p.radius, p.ticks, p.tolerance, p.revision
    )
}
fn description(r: &Rig, side: usize, p: &Pod) -> String {
    let frame = &r.base.mounts[side];
    format!(
        "{} · {} · serial {} · controller {}\nEncoder direction {:+} · motor turns per wheel turn {} · {} counts per motor turn · {:.4} signed counts/rad\nEffective radius {} ± {} mm · mount {:.5?} mm · local axes in axle frame {:.6?}",
        r.base.wheels[side],
        r.drives[side].load,
        p.serial,
        p.revision,
        p.sign,
        p.gear,
        p.ticks,
        p.counts_per_rad(),
        p.radius,
        p.tolerance,
        frame.origin_m.map(|x| x * 1000.),
        frame.basis
    )
}
fn read_rows(text: &str) -> Result<Vec<Reading>, String> {
    text.split(';')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|line| {
            let words = line.split_whitespace().collect::<Vec<_>>();
            let [ns, l, r, imu, x, y, yaw] = words.as_slice() else {
                return Err("Enter ns, two counters, yaw rate and measured x, y, heading.".into());
            };
            Ok(Reading {
                ns: ns.parse().map_err(|_| "Use whole ns.")?,
                counts: [
                    l.parse().map_err(|_| "Give a left count.")?,
                    r.parse().map_err(|_| "Give a right count.")?,
                ],
                rate: forms::number(imu)?,
                position: [forms::number(x)?, forms::number(y)?, forms::number(yaw)?],
            })
        })
        .collect()
}
fn synthetic(r: &Record, pods: &[Pod; 2]) -> Result<Vec<Reading>, String> {
    if !r.complete {
        return Err("The controller run lost support or power. Repeat before deriving pod paths.".into());
    }
    if r.sensors.len() != r.ticks.len() {
        return Err("Recompute Controller to retain all synchronized samples.".into());
    }
    r.ticks
        .iter()
        .zip(&r.sensors)
        .map(|(tick, s)| {
            if tick.ns != s.ns {
                return Err("Mismatched gyro and encoder time.".into());
            }
            let mut counts = [0i64; 2];
            for i in 0..2 {
                let c = s.angle[i] * pods[i].counts_per_rad();
                if c.abs() > 1e15 {
                    return Err("Encoder count exceeded the supported range.".into());
                }
                counts[i] = c.round() as i64
            }
            Ok(Reading {
                ns: tick.ns,
                counts,
                rate: s.rate,
                position: [tick.at[0] * 1000., tick.at[1] * 1000., s.yaw],
            })
        })
        .collect()
}

pub(super) struct Compare;
impl Study<7> for Compare {
    type Config = Pairing;
    type Output = Paths;
    const KIND: &'static str = "odometry";
    const TITLE: &'static str = "Pod paths";
    fn parse(
        &self,
        _: &Shared,
        [controller, l, r, w, e, source, history]: [String; 7],
    ) -> Result<Pairing, String> {
        let history = read_rows(&history)?;
        if source.is_empty() || (source == "simulation") != history.is_empty() {
            return Err("Choose simulation with empty rows, or identify the independent tracker and enter synchronized observations.".into());
        }
        Ok(Pairing {
            controller,
            pods: [pod(&l)?, pod(&r)?],
            errors: forms::vector(&e)?,
            weight: forms::number(&w)?,
            history,
            source,
        })
    }
    fn fields(&self, p: &Pairing) -> [String; 7] {
        [
            p.controller.clone(),
            fields(&p.pods[0]),
            fields(&p.pods[1]),
            p.weight.to_string(),
            forms::list(p.errors),
            p.source.clone(),
            p.history
                .iter()
                .map(|s| {
                    format!(
                        "{} {} {} {} {} {} {}",
                        s.ns,
                        s.counts[0],
                        s.counts[1],
                        s.rate,
                        s.position[0],
                        s.position[1],
                        s.position[2]
                    )
                })
                .collect::<Vec<_>>()
                .join("; "),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, p: Pairing) -> Result<Job, String> {
        let ctrl = Key::new(Controller::KIND, &p.controller)?;
        let c = ctrl.read::<Plan>(s)?;
        let mut read = key.inputs(s, [ctrl.path()])?;
        let (m, _) = model(s, &c, &mut read)?;
        let labels = [0, 1].map(|i| description(&m.rig, i, &p.pods[i]));
        let sites = m.rig.base.chassis.sites_m;
        let track = 1000. * (sites[0][1] - sites[1][1]);
        let (series, origin) = if p.source == "simulation" && p.history.is_empty() {
            let field = ctrl.result::<Record>(s)?;
            read.include(&field.inputs)?;
            read.add(s, &ctrl.output())?;
            if p.pods.iter().any(|v| v.revision != motion::core::REVISION) {
                return Err(format!(
                    "The virtual controller revision is {}.",
                    motion::core::REVISION
                ));
            }
            (
                synthetic(&field.data, &p.pods)?,
                "Simulated counts, gyro and independent chassis position".to_string(),
            )
        } else {
            if p.source.trim().is_empty() || p.source == "simulation" {
                return Err("Identify the tracker.".into());
            }
            (
                p.history,
                format!(
                    "Entered synchronous readings from {} · separate physical evidence required for stopping",
                    p.source
                ),
            )
        };
        Ok(Box::new(move || {
            let fixes = odometry::estimate(
                &p.pods,
                track,
                &series,
                &c.route,
                p.weight,
                p.errors,
                c.timing[2],
            )?;
            let drift = fixes.iter().map(|f| f.drift[0]).fold(0., f64::max);
            let slip = fixes
                .iter()
                .flat_map(|f| f.slip_mm_s)
                .map(f64::abs)
                .fold(0., f64::max);
            let summary = format!(
                "{origin} · {} samples · track {track:.4} mm · peak drift {drift:.5} mm · peak slip {slip:.5} mm/s\n{}\nBounds include encoder quantization, radius, gyro and initial pose error. Unmodelled slip can add drift.",
                fixes.len(),
                fixes.last().ok_or("No poses.")?.text()
            );
            key.produce(
                read,
                "pod-odometry/1",
                Paths {
                    labels,
                    summary,
                    fixes,
                },
                vec![],
            )
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Pairing,
        f: &Field<Paths>,
        q: &str,
    ) -> Result<String, String> {
        match q {
            "" | "summary" => Ok(f.data.summary.clone()),
            "left" | "right" => Ok(f.data.labels[usize::from(q == "right")].clone()),
            _ => {
                let ns = q
                    .parse::<u64>()
                    .map_err(|_| "Inspect summary, left, right or ns.")?;
                Ok(f.data
                    .fixes
                    .iter()
                    .find(|x| x.sample.ns == ns)
                    .ok_or("No synchronized pose at that time.")?
                    .text())
            }
        }
    }
}

const SIZE: [u32; 2] = [360, 204];
fn draw(fixes: &[Fix]) -> Arc<[u8]> {
    let mut canvas = Canvas::new(SIZE);
    if fixes.is_empty() {
        return canvas.done();
    }
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for p in fixes
        .iter()
        .flat_map(|v| [v.estimated, v.sample.position, v.requested])
    {
        for i in 0..2 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    }
    let scale = (328. / (max[0] - min[0]).max(1.)).min(172. / (max[1] - min[1]).max(1.));
    let at = |p: [f64; 3]| {
        [0, 1].map(|i| {
            let sign = if i == 0 { 1. } else { -1. };
            (0.5 * f64::from(SIZE[i]) + sign * scale * (p[i] - 0.5 * (max[i] + min[i])))
                .round()
                .clamp(1., f64::from(SIZE[i] - 1)) as i64
        })
    };
    for (pass, colour) in [
        [90, 192, 231, 255],
        [251, 186, 61, 255],
        [151, 221, 130, 255],
    ]
    .into_iter()
    .enumerate()
    {
        let pick = |v: &Fix| at([v.requested, v.sample.position, v.estimated][pass]);
        let mut previous = pick(&fixes[0]);
        for (i, f) in fixes.iter().enumerate() {
            let current = pick(f);
            if pass == 0 || pass == 1 && i % 2 == 0 {
                canvas.line(previous, current, colour)
            }
            if pass == 2 && i % (fixes.len() / 32).max(1) == 0 {
                canvas.disc(current, 2, colour, true)
            }
            previous = current;
        }
        match pass {
            0 => canvas.rect(
                [previous[0] - 5, previous[1] - 5],
                [previous[0] + 5, previous[1] + 5],
                colour,
                false,
            ),
            1 => canvas.cross(previous, colour),
            _ => canvas.disc(previous, 3, colour, false),
        }
    }
    canvas.done()
}

pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    let form = forms::panel(
        w,
        body,
        v,
        Compare,
        &[
            "Enter serial, encoder direction, motor turns per wheel turn, effective radius mm, counts per motor turn, radius error mm and controller revision for each side. The assembly supplies the mount and track.",
            "Use simulation with empty rows or give the tracker identity and rows of ns, signed left and right counts, yaw rate rad/s, x mm, y mm, heading rad. Separate synchronized samples with semicolons. Gyro weight ranges from 0 to 1.",
            "Blue line and square · requested. Amber dashes and cross · tracker or simulated reference. Green dots and circle · fused estimate. Inspect left, right, summary or ns.",
        ],
        [
            ("Controller to track", "first", 125.),
            ("Left pod", "left 1 1 50 4096 0.1 paired-pi/1", 285.),
            ("Right pod", "right 1 1 50 4096 0.1 paired-pi/1", 285.),
            ("Gyro weight", "0.5", 95.),
            ("Errors rad/s, mm, rad", "0.01,0.1,0.002", 155.),
            ("Tracker", "simulation", 130.),
            ("Synchronized readings", "", 325.),
        ],
        "summary",
    );
    let key = w.image_from_bytes(Arc::<[u8]>::from(blank_png(SIZE)));
    let node = w.image(
        form.section,
        LayoutStyle::default().fixed(SIZE[0] as f32, SIZE[1] as f32),
        Visual::NONE,
        key,
        ImageFit::Fill,
    );
    w.semantics(
        node,
        Semantics {
            role: Role::Image,
            name: Some("Pod path comparison".into()),
            ..Default::default()
        },
    );
    let view = v.clone();
    w.effect(move |w| {
        let field = view.shared(w).and_then(|s| {
            let _ = w.get(s.turn);
            let id = forms::text(w, form.id);
            Key::new(Compare::KIND, id.trim())
                .ok()?
                .result::<Paths>(&s.session.borrow())
                .ok()
        });
        w.set_image_pixels(
            key,
            SIZE,
            draw(field.as_ref().map_or(&[], |f| f.data.fixes.as_slice())),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pod_paths_show_sample_slip_and_missing_calibration() {
        let p = [
            pod("left 1 1 50 4096 0.2 firmware").unwrap(),
            pod("right -1 1 50 4096 0.2 firmware").unwrap(),
        ];
        let series = read_rows("0 0 0 0 0 0 0; 1000000000 4096 -4096 0 300 0 0").unwrap();
        let path = odometry::estimate(&p, 200., &series, &[], 0.5, [0.; 3], 1_000_000_000).unwrap();
        let error = std::f64::consts::PI * 100. - 300.;
        assert!((path[1].slip_mm_s[0] - error).abs() < 1e-9);
        assert!((path[1].drift[0] - error).abs() < 1e-9);
        assert!(pod("right 1 0 50 4096 0.2 firmware").is_err());
        assert_ne!(draw(&path), draw(&[]));
    }
}
