//! A station map is an observation of a specific enclosure revision. Changing
//! the scene asks for new observations, never a numerical RF prediction.
use super::super::{
    assembly::{handoff, model},
    studies::{
        self, Field, Inputs, Key,
        forms::{self, Study},
        jobs::Job,
    },
};
use super::*;
use lince_ailuros_project::power::radio::{
    CONDITIONS, Campaign, METRICS, Observation, Row, Station,
};
use lince_content::{
    image::ImageFit,
    rows::{Role, Semantics},
    style::Visual,
};
use lince_ecad::kicad::finished::{self, Finished};
use lince_world::interference::spatial;
use serde::{Deserialize, Serialize};

type V3 = [f64; 3];
type Values = [String; 13];
const SOLVER: &str = "ailuros.radio-survey/1";
const RETAKE: &str = "Antenna or enclosure changed. Measure the route again and save a new trial.";
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mount {
    module: String,
    enclosure: String,
    reference: String,
    offset: V3,
    size: V3,
    minimum: f64,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    mount: Mount,
    data: Campaign,
    observed: Inputs,
}
#[derive(Serialize, Deserialize)]
struct Survey {
    clearance: String,
    rows: Vec<Row>,
}
struct Radio;
fn value(text: &str) -> Result<Option<f64>, String> {
    if text.trim() == "?" {
        Ok(None)
    } else {
        forms::number(text).map(Some)
    }
}
fn split(row: &str) -> Result<(&str, &str), String> {
    let (name, data) = row
        .split_once('=')
        .ok_or("Give a named station followed by = and its values")?;
    Ok((name.trim(), data.trim()))
}
fn readings(text: &str) -> Result<BTreeMap<String, Observation>, String> {
    let mut map = BTreeMap::new();
    for row in text.split(';') {
        let (name, data) = split(row)?;
        let fields = data.split(',').map(str::trim).collect::<Vec<_>>();
        let [rssi, n, d, delay, energy] = fields.as_slice() else {
            return Err(format!("Give {name}=dBm,sent,delivered,delay ms,J"));
        };
        let sample = Observation {
            dbm: value(rssi)?,
            sent: n.parse().map_err(|_| "Give the sent packet count")?,
            delivered: d.parse().map_err(|_| "Give the received packet count")?,
            mean_delay_ms: value(delay)?,
            joules: forms::number(energy)?,
        };
        if map.insert(name.into(), sample).is_some() {
            return Err(format!("Repeat station {name} only in another run"));
        }
    }
    Ok(map)
}
fn survey(s: &Session) -> Result<Inputs, String> {
    let mut inputs = Inputs::default();
    for path in s.sources().keys().filter(|p| {
        p.starts_with("assembly/")
            || p.starts_with("mechanical/")
            || p.ends_with(".kicad_pcb")
            || p.starts_with("materials/")
    }) {
        inputs.add(s, path)?;
    }
    Ok(inputs)
}
fn build(
    s: &Session,
    [
        trial,
        protocol,
        payload,
        module,
        enclosure,
        reference,
        offset,
        extent,
        route,
        a,
        b,
        c,
        d,
    ]: Values,
) -> Result<Record, String> {
    studies::name(&trial)?;
    let (bytes, period) = payload
        .split_once(',')
        .ok_or("Give sample bytes, interval ms")?;
    let stations = route
        .split(';')
        .map(|row| {
            let (id, v) = split(row)?;
            let [x, y, z, heading_deg] = forms::vector(v)?;
            Ok(Station {
                name: id.into(),
                xyz_m: [x, y, z],
                heading_deg,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let data = Campaign {
        trial,
        protocol,
        sample_bytes: bytes
            .trim()
            .parse()
            .map_err(|_| "Give whole sample bytes")?,
        interval_ms: forms::positive(period)?,
        stations,
        samples: [readings(&a)?, readings(&b)?, readings(&c)?, readings(&d)?],
    };
    data.map()?;
    let doc = s.scene();
    let members = model::members(
        doc,
        model::assembly(doc)?.ok_or("Place the module and enclosure in Assembly first")?,
    );
    let slot = |n: &str| {
        members
            .iter()
            .find(|m| n == m.number.to_string() || n == m.slot.to_string())
            .map(|m| m.slot.to_string())
            .ok_or_else(|| format!("Unknown assembly occurrence {n}"))
    };
    let [x, y, z, minimum] = forms::vector(&extent)?;
    let mount = Mount {
        module: slot(&module)?,
        enclosure: slot(&enclosure)?,
        reference,
        offset: forms::vector(&offset)?,
        size: [x, y, z],
        minimum,
    };
    mount.validate()?;
    Ok(Record {
        mount,
        data,
        observed: survey(s)?,
    })
}
impl Mount {
    fn validate(&self) -> Result<(), String> {
        if self.module == self.enclosure
            || self
                .size
                .iter()
                .any(|n| !n.is_finite() || *n <= 0. || *n > 10000.)
            || self
                .offset
                .iter()
                .any(|n| !n.is_finite() || n.abs() > 100_000.)
            || !self.minimum.is_finite()
            || self.minimum < 0.
        {
            return Err("Use separate module and enclosure slots, a positive antenna size and nonnegative clearance".into());
        }
        Ok(())
    }
}
fn text(o: Option<f64>) -> String {
    o.map(|v| v.to_string()).unwrap_or_else(|| "?".into())
}
fn fields(c: &Record) -> Values {
    let m = &c.mount;
    let d = &c.data;
    let [a, b, c, d4] = std::array::from_fn(|i| {
        d.stations
            .iter()
            .filter_map(|p| {
                let sample = d.samples[i].get(&p.name)?;
                Some(format!(
                    "{}={},{},{},{},{}",
                    p.name,
                    text(sample.dbm),
                    sample.sent,
                    sample.delivered,
                    text(sample.mean_delay_ms),
                    sample.joules
                ))
            })
            .collect::<Vec<_>>()
            .join("; ")
    });
    let route = d
        .stations
        .iter()
        .map(|p| format!("{}={},{}", p.name, forms::list(p.xyz_m), p.heading_deg))
        .collect::<Vec<_>>()
        .join("; ");
    [
        d.trial.clone(),
        d.protocol.clone(),
        format!("{},{}", d.sample_bytes, d.interval_ms),
        m.module.clone(),
        m.enclosure.clone(),
        m.reference.clone(),
        forms::list(m.offset),
        format!("{},{}", forms::list(m.size), m.minimum),
        route,
        a,
        b,
        c,
        d4,
    ]
}
fn clearance(s: &Session, m: &Mount) -> Result<String, String> {
    m.validate()?;
    let scene = handoff::transfer(s, s.generation().0, &Default::default())?;
    let member = scene
        .members
        .iter()
        .find(|v| v.slot.to_string() == m.module)
        .ok_or("Module no longer installed")?;
    let pose = scene
        .poses
        .get(&member.slot)
        .ok_or("Unresolved antenna pose")?;
    let (anchor, axes) = if member.design.ends_with(".kicad_pcb") {
        let board = BoardFile::parse(
            &member.design,
            s.bytes_of(&member.design)
                .ok_or("Missing wireless module board")?,
        )?;
        let finished = Finished::read(&board, [0, 0])?;
        let mut matches = board
            .placements()
            .iter()
            .filter(|p| p.reference() == Some(m.reference.as_str()));
        let placement = matches
            .next()
            .ok_or("Choose a module footprint on this board")?;
        if matches.next().is_some() {
            return Err("Ambiguous wireless module reference".into());
        }
        let a = finished::attachment(&finished.axes, placement);
        (a.at.map(|v| v as f64 / 1e6), a.axes)
    } else {
        if !m.reference.is_empty() {
            return Err("Leave footprint blank for a standalone antenna occurrence".into());
        }
        ([0.; 3], [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]])
    };
    let local =
        [0, 1, 2].map(|i| anchor[i] + (0..3).map(|k| m.offset[k] * axes[k][i]).sum::<f64>());
    let centre = pose.apply(local.map(|x| x / 1000.)).map(|v| v * 1000.);
    let frame = axes.map(|v| lince_scene::doc::rotate(pose.rotation, v));
    let body = spatial::Body::placed(
        vec![member.slot],
        "antenna envelope".into(),
        centre,
        frame,
        m.size.map(|v| v * 0.5),
        &spatial::Geometry::Box,
    )?;
    let limit = scene
        .boxes
        .iter()
        .filter(|b| b.slot == member.slot)
        .map(|b| b.limit_mm)
        .reduce(f64::max)
        .ok_or("Missing module body")?;
    let mut gaps = vec![];
    for b in scene
        .boxes
        .iter()
        .filter(|b| b.slot.to_string() == m.enclosure)
    {
        let wall = b.spatial()?;
        let fit = spatial::clearance(&body, &wall)?.with_limits(limit + b.limit_mm);
        let (lo, hi) = fit.interval_mm();
        let state = if wall.preview {
            "unknown dimensions"
        } else if lo >= m.minimum {
            "clear"
        } else if wall.envelope || hi >= m.minimum {
            "measure clearance"
        } else {
            "clearance violation"
        };
        gaps.push((
            lo,
            format!(
                "{} {} · {state} · [{lo:.4}, {hi:.4}] mm · nearest points {:.4?} mm",
                b.design,
                b.name,
                fit.witness.map(|p| p.point_mm)
            ),
        ));
    }
    if gaps.is_empty() {
        return Err("Select the housing occurrence around the module".into());
    }
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(format!(
        "Antenna {} {} · assembly position {centre:.4?} mm · outward {:.4?} · required {:.4} mm\n{}",
        member.design,
        m.reference,
        frame[2],
        m.minimum,
        gaps.into_iter()
            .map(|(_, s)| s)
            .collect::<Vec<_>>()
            .join("\n")
    ))
}
impl Record {
    fn current(&self, s: &Session) -> Result<(), String> {
        if self.observed != survey(s)? {
            return Err(RETAKE.into());
        }
        Ok(())
    }
}
impl Study<13> for Radio {
    type Config = Record;
    type Output = Survey;
    const TITLE: &'static str = "Wireless route";
    const KIND: &'static str = "wireless";
    fn parse(&self, shared: &Shared, values: Values) -> Result<Record, String> {
        build(&shared.session.borrow(), values)
    }
    fn fields(&self, c: &Record) -> Values {
        fields(c)
    }
    fn destination(&self, s: &Session, k: &Key, c: &Record) -> Result<(), String> {
        for path in s
            .sources()
            .keys()
            .filter(|p| p.starts_with("experiments/wireless.") && p.ends_with(".study.json"))
        {
            let id = path
                .trim_start_matches("experiments/wireless.")
                .trim_end_matches(".study.json");
            let old = Key::new(Self::KIND, id)?.read::<Record>(s)?;
            if old == *c {
                continue;
            }
            if old.data.trial == c.data.trial
                && (old.observed != c.observed || old.mount != c.mount)
            {
                return Err(RETAKE.into());
            }
            if k.id == id && old.data.trial != c.data.trial {
                return Err(
                    "Keep the previous measurements. Save this trial under a new route name."
                        .into(),
                );
            }
        }
        Ok(())
    }
    fn prepare(&self, s: &Session, k: Key, c: Record) -> Result<Job, String> {
        c.current(s)?;
        let inputs = k.inputs(s, c.observed.paths())?;
        let clearance = clearance(s, &c.mount)?;
        Ok(Box::new(move || {
            k.produce(
                inputs,
                SOLVER,
                Survey {
                    clearance,
                    rows: c.data.map()?,
                },
                vec![],
            )
        }))
    }
    fn inspect(
        &self,
        s: &Session,
        c: &Record,
        f: &Field<Survey>,
        query: &str,
    ) -> Result<String, String> {
        c.current(s)?;
        if f.producer != SOLVER {
            return Err("Recalculate the route".into());
        }
        let mut lines = vec![format!(
            "{} · {} · {} bytes each {} ms\n{}",
            c.data.trial,
            c.data.protocol,
            c.data.sample_bytes,
            c.data.interval_ms,
            f.data.clearance
        )];
        lines.extend(
            f.data
                .rows
                .iter()
                .filter(|r| query.is_empty() || query == r.station.name)
                .map(Row::summary),
        );
        if lines.len() == 1 {
            return Err("Inspect by exact station name".into());
        }
        Ok(lines.join("\n"))
    }
}

const SIZE: [u32; 2] = [480, 316];
fn map(rows: &[Row], metric: usize, focus: &str) -> (Vec<u8>, String) {
    let mut img = image::RgbaImage::from_pixel(SIZE[0], SIZE[1], image::Rgba([20, 28, 39, 255]));
    if rows.is_empty() || metric >= 4 {
        return (img.into_raw(), "No survey".into());
    }
    let range = |index: usize| {
        rows.iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                let v = p.station.xyz_m[index];
                (lo.min(v), hi.max(v))
            })
    };
    let (x0, x1) = range(0);
    let (y0, y1) = range(1);
    let factor = (200. / (x1 - x0).max(0.001)).min(118. / (y1 - y0).max(0.001));
    let (lo, hi) = rows
        .iter()
        .flat_map(|p| p.measured.iter().filter_map(|m| m[metric]))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
    let mut dot = |x: i32, y: i32, r: i32, color: [u8; 3]| {
        for i in -r..=r {
            for j in -r..=r {
                if i * i + j * j <= r * r {
                    if let Some(pixel) = img.get_pixel_mut_checked((x + i) as u32, (y + j) as u32) {
                        *pixel = image::Rgba([color[0], color[1], color[2], 255]);
                    }
                }
            }
        }
    };
    for condition in 0..4 {
        let a = 120 + 240 * (condition % 2) as i32;
        let b = 79 + 158 * (condition / 2) as i32;
        let place = |row: &Row| {
            [
                a + ((row.station.xyz_m[0] - (x1 + x0) / 2.) * factor).round() as i32,
                b - ((row.station.xyz_m[1] - (y1 + y0) / 2.) * factor).round() as i32,
            ]
        };
        for x in (-100..=100).step_by(20) {
            for y in (-60..=60).step_by(20) {
                dot(a + x, b + y, 1, [56, 73, 90]);
            }
        }
        for x in -110..=110 {
            dot(a + x, b + 73, 0, [72, 92, 112])
        }
        for y in -68..=68 {
            dot(a + 114, b + y, 0, [72, 92, 112])
        }
        for edge in rows.windows(2) {
            let [x, y] = place(&edge[0]);
            let [u, v] = place(&edge[1]);
            let count = (u - x).abs().max((v - y).abs()).max(1);
            for j in 0..=count {
                dot(
                    x + (u - x) * j / count,
                    y + (v - y) * j / count,
                    1,
                    [125, 145, 164],
                );
            }
        }
        for (i, row) in rows.iter().enumerate() {
            let [x, y] = place(row);
            let z = row.measured[condition][metric];
            let color = z
                .map(|v| {
                    let t = if hi == lo { 0.5 } else { (v - lo) / (hi - lo) };
                    let t = if metric == 0 { t } else { 1. - t };
                    [
                        (245. - 192. * t) as u8,
                        (137. + 81. * t) as u8,
                        (71. + 122. * t) as u8,
                    ]
                })
                .unwrap_or([109, 117, 133]);
            let picked = focus == row.station.name;
            if i == 0 || picked {
                dot(x, y, if picked { 10 } else { 8 }, [243, 246, 250]);
            }
            dot(x, y, 7, [19, 32, 43]);
            dot(x, y, 5, color);
            if picked {
                dot(x, y, 2, [255; 3]);
            }
        }
    }
    let legend = if lo.is_finite() {
        format!(
            "{} · {:.4} to {:.4} · teal is better, orange worse, grey unknown",
            METRICS[metric], lo, hi
        )
    } else {
        format!("{} · no delivered sample data", METRICS[metric])
    };
    (img.into_raw(), legend)
}

pub(super) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>) {
    let form = forms::panel(
        w,
        parent,
        v,
        Radio,
        &[
            "Use the same route and sample settings in all four passes. Identify a capture and its instrument, route origin, orientation and drive program. One packet carries one sample.",
            "Give module and housing occurrence numbers. Use a footprint reference for a board module. Give antenna centre relative to the module frame, then its three dimensions and required clearance in mm.",
            "Separate stations with semicolons. Route entries use name=x,y,z,heading in m and degrees. Each pass uses name=mean dBm,sent,delivered,mean delay ms,total J. Use ? for unavailable readings. Inspect by station.",
        ],
        [
            ("Radio capture ID", "", 140.),
            ("Protocol and evidence", "", 267.),
            ("Bytes, interval ms", "", 120.),
            ("Radio occurrence", "", 109.),
            ("Housing occurrence", "", 109.),
            ("Radio footprint", "", 100.),
            ("Antenna centre mm", "", 150.),
            ("Antenna size and gap mm", "", 170.),
            ("Stations in order", "", 302.),
            (CONDITIONS[0], "", 304.),
            (CONDITIONS[1], "", 304.),
            (CONDITIONS[2], "", 304.),
            (CONDITIONS[3], "", 304.),
        ],
        "",
    );
    let choice = w.signal(0usize);
    let row = look::wrap_row(w, form.section);
    for (i, metric) in METRICS.into_iter().enumerate() {
        look::button(w, row, &format!("Map {metric}"), move |w| {
            w.set(choice, i);
        });
    }
    caption(
        w,
        form.section,
        "Plan view · exposed above closed, idle left and running right. The first station has a white ring. Inspect a station to highlight it.",
    );
    let blank = map(&[], 0, "").0;
    let image_key = w.image_from_bytes(super::super::part::png_sized(&blank, SIZE));
    let image = w.image(
        form.section,
        LayoutStyle::default().fixed(SIZE[0] as f32, SIZE[1] as f32),
        Visual::NONE,
        image_key,
        ImageFit::Fill,
    );
    w.semantics(
        image,
        Semantics {
            role: Role::Image,
            name: Some("Wireless route comparison".into()),
            ..Default::default()
        },
    );
    let legend = w.signal(Arc::<str>::from("Load a wireless trial."));
    let view = v.clone();
    w.effect(move |w| {
        let metric = w.get(choice);
        let raw = forms::text(w, form.id);
        let focus = forms::text(w, form.query);
        let read = (|| -> Result<_, String> {
            let shared = view.shared(w).ok_or("Open a project first")?;
            let _ = w.get(shared.turn);
            let s = shared.session.borrow();
            let k = Key::new(Radio::KIND, raw.trim())?;
            if s.bytes_of(&k.path()).is_none() {
                return Err("Save and run a wireless route".into());
            }
            k.read::<Record>(&s)?.current(&s)?;
            let field = k.result::<Survey>(&s)?;
            if field.producer != SOLVER {
                return Err("Recalculate the survey".into());
            }
            Ok(map(&field.data.rows, metric, focus.trim()))
        })();
        let (pixels, line) = read.unwrap_or_else(|e| (blank.clone(), e));
        w.set_image_pixels(image_key, SIZE, pixels.into());
        w.set(legend, Arc::from(line));
    });
    look::status(w, form.section, "Wireless map legend", move |w| {
        w.get(legend)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_is_bound_to_the_housing() {
        use lince_ailuros_project::session::Seed;
        let (mut s, _) = Session::new_project("Radio", Seed::Experiment).unwrap();
        let original = survey(&s).unwrap();
        let samples = readings("door=-50,8,8,10,0.2;desk=?,8,0,?,0.25").unwrap();
        let trial = Record {
            data: Campaign {
                trial: "rf1".into(),
                protocol: "station rig".into(),
                interval_ms: 25.,
                sample_bytes: 5,
                stations: vec![
                    Station {
                        name: "door".into(),
                        xyz_m: [0.; 3],
                        heading_deg: 0.,
                    },
                    Station {
                        name: "desk".into(),
                        xyz_m: [1., 1., 0.],
                        heading_deg: 90.,
                    },
                ],
                samples: std::array::from_fn(|_| samples.clone()),
            },
            mount: Mount {
                module: "module".into(),
                enclosure: "case".into(),
                reference: "U1".into(),
                offset: [1.; 3],
                size: [1.; 3],
                minimum: 2.,
            },
            observed: original,
        };
        let route = trial.data.map().unwrap();
        assert_ne!(map(&route, 0, "").0, map(&route, 1, "").0);
        assert_eq!(readings(&fields(&trial)[9]).unwrap(), samples);
        assert!(trial.current(&s).is_ok());
        let bytes=br#"{"occurrence":"case","frame":"board-top","port":"radio","opening_centre_x_mm":2,"opening_width_mm":6,"plug_width_mm":5}"#.to_vec();
        s.stage_source(
            "mechanical/opening.json",
            bytes,
            lince_ailuros_package::Role::Source,
        )
        .unwrap();
        assert_eq!(trial.current(&s), Err(RETAKE.into()));
        assert!(readings("x=-30,8,6,1,1;x=-30,8,6,1,1").is_err());
    }
}
