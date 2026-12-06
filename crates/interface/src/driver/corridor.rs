use crate::{
    lab_form,
    store::{ComponentKinds, Entry},
};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.corridor",
    name: "Surveyed corridor",
    description: "Surveyed corridor",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.corridor.seeded",
    seed_ops: |_, _| vec![],
};
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != ENTRY.kind {
        return false;
    }
    lab_form::open(w, item, title, settings, pid, &SoilForm);
    true
}
// A local engineering frame in metres. The vertical parabola has constant grade change.
// Across each section the surveyed ground and road deck are horizontally level.
fn numbers<const N: usize>(s: &str) -> Result<[f64; N], String> {
    let v: Vec<f64> = s
        .split_whitespace()
        .map(|x| x.parse().map_err(|_| "invalid number"))
        .collect::<Result<_, _>>()?;
    if v.iter().any(|v| !v.is_finite() || v.abs() > 1e7) {
        return Err("quantity outside finite local frame".into());
    }
    v.try_into().map_err(|_| format!("expected {N} numbers"))
}
pub(crate) const INITIAL: &str =
    "100 0 0.015 10 0.02 0.0002 6|0 9 0.1;40 12 0.15;60 ?;80 13 0.1;100 16 0.2|20|2 1.2";
pub(crate) struct Corridor {
    length: f64,
    k0: f64,
    k1: f64,
    z: f64,
    g: f64,
    rate: f64,
    width: f64,
    survey: Vec<(f64, Option<(f64, f64)>)>,
}
impl Corridor {
    pub(crate) fn parse(design: &str, survey: &str) -> Result<Self, String> {
        let [length, k0, k1, z, g, rate, width] = numbers(design)?;
        if !(0.01..=10000.).contains(&length)
            || width <= 0.
            || width > 1000.
            || k0.abs().max(k1.abs()) * length > 25.
        {
            return Err("alignment exceeds bounded length, curvature or width".into());
        }
        let mut samples = Vec::new();
        for station in survey.split(';') {
            let (s, ground) = if let Some(s) = station.trim().strip_suffix(" ?") {
                (numbers::<1>(s)?[0], None)
            } else {
                let [s, z, u] = numbers(station)?;
                if u < 0. {
                    return Err("negative survey uncertainty".into());
                }
                (s, Some((z, u)))
            };
            if !(0.0..=length).contains(&s)
                || samples.last().is_some_and(|(prev, _)| *prev >= s)
                || samples.len() >= 512
            {
                return Err("survey stations must increase inside the alignment".into());
            }
            samples.push((s, ground));
        }
        Ok(Self {
            length,
            k0,
            k1,
            z,
            g,
            rate,
            width,
            survey: samples,
        })
    }
    pub(crate) fn elevation(&self, s: f64) -> f64 {
        self.z + self.g * s + 0.5 * self.rate * s * s
    }
    pub(crate) fn pose(&self, s: f64, offset: f64) -> (f64, f64) {
        let heading = |v: f64| self.k0 * v + 0.5 * (self.k1 - self.k0) * v * v / self.length;
        let step = s / 256.;
        let (mut x, mut y) = (0., 0.);
        for i in 0..256 {
            let (sin, cos) = heading((i as f64 + 0.5) * step).sin_cos();
            x += cos * step;
            y += sin * step
        }
        let (sin, cos) = heading(s).sin_cos();
        (x - offset * sin, y + offset * cos)
    }
    pub(crate) fn ground(&self, s: f64) -> Option<(f64, f64)> {
        if let Some(p) = self.survey.iter().find(|p| p.0 == s) {
            return p.1;
        }
        let p = self.survey.windows(2).find(|p| p[0].0 < s && s < p[1].0)?;
        let t = (s - p[0].0) / (p[1].0 - p[0].0);
        let (a, u) = p[0].1?;
        let (b, v) = p[1].1?;
        Some((a + (b - a) * t, u + (v - u) * t))
    }
    pub(crate) fn quantities(&self) -> (f64, f64, f64) {
        let (mut cut, mut fill, mut known) = (0., 0., 0.);
        for p in self.survey.windows(2) {
            let (Some((a, _)), Some((b, _))) = (p[0].1, p[1].1) else {
                continue;
            };
            let l = p[1].0 - p[0].0;
            known += l;
            let step = l / 128.;
            for i in 0..128 {
                let t = (i as f64 + 0.5) / 128.;
                let delta = (a + (b - a) * t - self.elevation(p[0].0 + t * l)) * self.width * step;
                cut += delta.max(0.);
                fill += (-delta).max(0.)
            }
        }
        (cut, fill, self.length - known)
    }
}
fn describe(doc: &str) -> Result<String, String> {
    let fields: Vec<_> = doc.split('|').collect();
    let &[a, b, s, u] = fields.as_slice() else {
        return Err("invalid corridor document".into());
    };
    let road = Corridor::parse(a, b)?;
    let [s] = numbers(s)?;
    let [offset, depth] = numbers(u)?;
    if !(0.0..=road.length).contains(&s) || depth < 0. {
        return Err("station or utility depth outside corridor".into());
    }
    let (x, y) = road.pose(s, 0.);
    let (ux, uy) = road.pose(s, offset);
    let z = road.elevation(s);
    let (cut, fill, unknown) = road.quantities();
    let ground = road.ground(s).map_or_else(
        || "unknown survey coverage".into(),
        |(height, error)| format!("{height:.3} ± {error:.3} m"),
    );
    Ok(format!(
        "Local station {s:.2} m · centre ({x:.3}, {y:.3}, {z:.3}) m\nSection width {:.2} m · ground {ground}\nUtility ({ux:.3}, {uy:.3}, {:.3}) m · depth below deck {depth} m\nCovered cut {cut:.3} m³ · fill {fill:.3} m³ · unknown length {unknown:.2} m",
        road.width,
        z - depth
    ))
}
const FORM: lab_form::Form = lab_form::Form {
    initial: INITIAL,
    fields: &[
        (
            "Length, start/end curvature, elevation, grade, grade change/m, width",
            "100 0 0.015 10 0.02 0.0002 6",
        ),
        (
            "Survey: station elevation uncertainty, or station ?",
            "0 9 0.1;40 12 0.15;60 ?;80 13 0.1;100 16 0.2",
        ),
        ("Section station (m)", "20"),
        ("Utility offset and depth below deck (m)", "2 1.2"),
    ],
    actions: &["Accept corridor"],
    describe,
    edit: |_, _, v| {
        let source = v.join("|");
        let report = describe(&source)?;
        Ok((source, report))
    },
    fields_of: |d| lab_form::joined::<4>(d, '|'),
};
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn surveyed_volumes_exclude_gaps() {
        let r = Corridor::parse(
            "100 0 0 1 0 0 4",
            "0 3 0.1;40 3 0.1;50 ?;80 3 0.1;100 3 0.1",
        )
        .unwrap();
        assert_eq!(r.quantities(), (480., 0., 40.));
        assert_eq!(r.pose(20., 2.), (20., 2.));
        assert_eq!(r.ground(45.), None);
    }
}

struct SoilForm;
impl lab_form::FormSource for SoilForm {
    fn parts(&self) -> (&lab_form::Form, Option<lab_form::FileExchange>) {
        (&FORM, None)
    }
    fn extra(
        &self,
        w: &mut World,
        body: lince_content::rows::NodeIdx,
        doc: std::rc::Rc<std::cell::RefCell<String>>,
        status: lince_content::reactive::Signal<std::sync::Arc<str>>,
        saved: lab_form::StudyReport,
    ) {
        use lince_content::style::LayoutStyle;
        use lince_controls::look;
        type Settlement = lince_laboratory::soil_settlement::Method;
        // A reopened corridor shows the soil its saved study ran on: the specimen's inputs
        // after the section's station.
        let kept = super::linked_study::saved_inputs::<Settlement>(&saved, &doc.borrow())
            .and_then(|inputs| {
                inputs
                    .split_once(' ')
                    .map(|(_, soil)| soil.to_owned())
            });
        let soil = look::input(
            w,
            body,
            LayoutStyle::default(),
            "Soil layer m, load kPa, mv/MPa, Tv, relative uncertainty",
            kept.as_deref().unwrap_or("2 50 0.5 0.2 0.1"),
            120,
        );
        super::linked_study::buttons::<lince_laboratory::soil_settlement::Method>(
            w,
            body,
            "Study accepted corridor section",
            doc,
            status,
            saved,
            move |w, document| {
                let p: Vec<_> = document.split('|').collect();
                let [design, survey, station, _utility] = p.as_slice() else {
                    return Err("Invalid corridor document".into());
                };
                let [st] = numbers::<1>(station)?;
                let corridor = Corridor::parse(design, survey)?;
                let (g, u) = corridor
                    .ground(st)
                    .ok_or("Section has no interpolable survey observation")?;
                let fingerprint = document.bytes().fold(0xcbf29ce484222325u64, |h, b| {
                    (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
                });
                let params = look::field_text(w, soil);
                Ok((
                    lince_laboratory::scalar_study::Specimen {
                        source: format!("corridor-section@{fingerprint:016x}"),
                        parameters: format!("{st} {params}"),
                        resolution: 32,
                    },
                    format!("Survey elevation {g:.3} ± {u:.3} m"),
                ))
            },
        );
    }
}
