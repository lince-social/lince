//! One-dimensional slabs joined at named ends. The same equations govern a
//! steady balance and implicit time steps. Positive link power runs from A
//! to B, positive surface power leaves the body, and stored energy is relative
//! to the initial temperature of each region.
use crate::{study::StudySettings, transient_heat::Slab};
use nalgebra::{DMatrix, DVector};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

#[derive(Clone, Debug)]
pub struct Region {
    pub name: String,
    /// Geometry, density, heat capacity and conductivity only. End losses
    /// and sources must be specified explicitly on the network.
    pub slab: Slab,
    pub start_k: f64,
    pub cells: usize,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    pub a: String,
    pub b: String,
    pub conductance_w_k: f64,
    pub area_m2: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub face: String,
    pub film_w_m2k: f64,
    pub emissivity: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heat {
    /// Hierarchical owner such as board/R1. An aggregate covers its subtree.
    pub owner: String,
    /// A region for uniform generation, or region.top or region.bottom.
    pub target: String,
    pub watts: f64,
}
#[derive(Clone, Debug)]
pub struct Network {
    pub regions: Vec<Region>,
    pub sources: Vec<Heat>,
    pub ambient_k: f64,
    pub contacts: Vec<Contact>,
    pub surfaces: Vec<Surface>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub seconds: f64,
    pub temperatures_k: BTreeMap<String, Vec<f64>>,
    pub stored_j: BTreeMap<String, f64>,
    pub paths_w: BTreeMap<String, f64>,
    pub losses_w: BTreeMap<String, f64>,
    pub balance_w: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub frames: Vec<Frame>,
    pub applied_w: f64,
    pub lost_j: Option<f64>,
}

struct Link {
    a: usize,
    b: usize,
    g: f64,
    label: String,
}
struct Film {
    node: usize,
    label: String,
    h: f64,
    r: f64,
}
impl Film {
    fn loss(&self, t: f64, ambient: f64) -> f64 {
        self.h * (t - ambient) + self.r * (t.powi(4) - ambient.powi(4))
    }
}
struct System {
    ambient: f64,
    initial: Vec<f64>,
    cap: Vec<f64>,
    input: Vec<f64>,
    parts: BTreeMap<String, std::ops::Range<usize>>,
    links: Vec<Link>,
    films: Vec<Film>,
}

fn positive(x: f64) -> bool {
    x.is_finite() && x > 0.
}
fn valid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

pub fn distinct(owners: impl IntoIterator<Item = impl AsRef<str>>) -> Result<(), String> {
    let mut seen = BTreeSet::<String>::new();
    for owner in owners {
        let id = owner.as_ref();
        if id.len() > 256 || !id.split('/').all(valid) {
            return Err(format!(
                "Invalid source owner {id:?}. Use board or board/component"
            ));
        }
        for old in &seen {
            if id == old || id.starts_with(&format!("{old}/")) || old.starts_with(&format!("{id}/"))
            {
                return Err(format!(
                    "Heat counted twice by {old} and {id}. Choose the total or its components"
                ));
            }
        }
        seen.insert(id.into());
        if seen.len() > 256 {
            return Err("Use at most 256 heat inputs".into());
        }
    }
    Ok(())
}

impl Network {
    pub fn validate(&self, settings: &StudySettings) -> Result<(), String> {
        self.assemble(settings).map(|_| ())
    }

    fn assemble(&self, settings: &StudySettings) -> Result<System, String> {
        settings.admits().map_err(|e| e.to_string())?;
        if self.regions.is_empty()
            || self.regions.len() > 24
            || self.contacts.len() > 96
            || self.surfaces.len() > 48
            || !(1.0..=5000.).contains(&self.ambient_k)
        {
            return Err("Use 1–24 regions, at most 96 contacts and 48 surfaces, and an ambient from 1 to 5000 K".into());
        }
        distinct(self.sources.iter().map(|h| &h.owner))?;
        let mut sys = System {
            ambient: self.ambient_k,
            initial: vec![],
            cap: vec![],
            input: vec![],
            parts: BTreeMap::new(),
            links: vec![],
            films: vec![],
        };
        let mut faces = BTreeMap::new();
        for r in &self.regions {
            let s = r.slab;
            if !valid(&r.name)
                || sys.parts.contains_key(&r.name)
                || !(2..=64).contains(&r.cells)
                || !(1.0..=5000.).contains(&r.start_k)
                || !positive(s.k)
                || !positive(s.density)
                || !positive(s.cp)
                || s.source_w != 0.
                || s.film != 0.
                || s.emissivity != 0.
            {
                return Err(format!(
                    "Review {}. Use a unique region, 2–64 cells, positive material properties and explicit sources and surface losses",
                    r.name
                ));
            }
            s.admits().map_err(|e| format!("{} · {e}", r.name))?;
            let begin = sys.cap.len();
            let end = begin + r.cells;
            if end + 1 > settings.max_elements.min(192) {
                return Err("Use at most 192 thermal nodes across all regions".into());
            }
            let g = s.k * s.area * r.cells as f64 / s.length;
            let cap = s.capacity() / r.cells as f64;
            if !positive(g) || !positive(cap) {
                return Err(format!("Invalid conductance or capacity in {}", r.name));
            }
            for i in begin..=end {
                sys.initial.push(r.start_k);
                sys.input.push(0.);
                sys.cap.push(if i == begin || i == end {
                    cap * 0.5
                } else {
                    cap
                });
                if i != end {
                    sys.links.push(Link {
                        a: i,
                        b: i + 1,
                        g,
                        label: format!("{}[{}]", r.name, i - begin),
                    })
                }
            }
            sys.parts.insert(r.name.clone(), begin..end + 1);
            for (tag, i) in [("bottom", begin), ("top", end)] {
                faces.insert(format!("{}.{tag}", r.name), (i, s.area));
            }
        }
        for heat in &self.sources {
            if !heat.watts.is_finite() || heat.watts < 0. {
                return Err(format!("Review power of {}", heat.owner));
            }
            if let Some(&(i, _)) = faces.get(&heat.target) {
                sys.input[i] += heat.watts
            } else if let Some(range) = sys.parts.get(&heat.target) {
                let cap = sys.cap[range.clone()].iter().sum::<f64>();
                for i in range.clone() {
                    sys.input[i] += heat.watts * sys.cap[i] / cap;
                }
            } else {
                return Err(format!("Unknown heat target {}", heat.target));
            }
        }
        let mut pairs = BTreeSet::new();
        for link in &self.contacts {
            let mut node = |name: &str| -> Result<usize, String> {
                let (i, available) = faces
                    .get_mut(name)
                    .ok_or_else(|| format!("Missing contact face {name}"))?;
                if link.area_m2 > *available * (1. + 1e-10) {
                    return Err(format!("Contact exceeds available area on {name}"));
                }
                *available = (*available - link.area_m2).max(0.);
                Ok(*i)
            };
            if !positive(link.conductance_w_k) || !positive(link.area_m2) {
                return Err("Contact area and conductance must be positive".into());
            }
            let (a, b) = (node(&link.a)?, node(&link.b)?);
            if a == b || !pairs.insert((a.min(b), a.max(b))) {
                return Err(format!("Repeated or self contact {} to {}", link.a, link.b));
            }
            sys.links.push(Link {
                a,
                b,
                g: link.conductance_w_k,
                label: format!("{}>{}", link.a, link.b),
            });
        }
        let mut exposed = BTreeSet::new();
        for film in &self.surfaces {
            let &(node, area) = faces
                .get(&film.face)
                .ok_or_else(|| format!("Unknown loss face {}", film.face))?;
            if !positive(area)
                || !exposed.insert(node)
                || !(0.0..=1e8).contains(&film.film_w_m2k)
                || !(0.0..=1.).contains(&film.emissivity)
            {
                return Err(format!(
                    "{} needs exposed area, one film coefficient and emissivity in [0,1]",
                    film.face
                ));
            }
            sys.films.push(Film {
                node,
                label: film.face.clone(),
                h: area * film.film_w_m2k,
                r: area * film.emissivity * 5.670374419e-8,
            });
        }
        Ok(sys)
    }
}

impl System {
    fn step(
        &self,
        old: &[f64],
        dt: Option<f64>,
        clock: Instant,
        budget: u64,
    ) -> Result<Vec<f64>, String> {
        let mut t = old.to_vec();
        let n = t.len();
        let scale = self.input.iter().sum::<f64>().max(1.);
        for _ in 0..48 {
            if clock.elapsed().as_millis() > budget as u128 {
                return Err("Heat network exceeded its wall time".into());
            }
            let mut a = DMatrix::<f64>::zeros(n, n);
            let mut rhs = DVector::from_column_slice(&self.input);
            for edge in &self.links {
                let (i, j, g) = (edge.a, edge.b, edge.g);
                let power = g * (t[i] - t[j]);
                a[(i, i)] += g;
                a[(i, j)] -= g;
                a[(j, j)] += g;
                a[(j, i)] -= g;
                rhs[i] -= power;
                rhs[j] += power;
            }
            for film in &self.films {
                let i = film.node;
                rhs[i] -= film.loss(t[i], self.ambient);
                a[(i, i)] += film.h + 4. * film.r * t[i].powi(3);
            }
            if let Some(dt) = dt {
                for i in 0..n {
                    let c = self.cap[i] / dt;
                    rhs[i] -= c * (t[i] - old[i]);
                    a[(i, i)] += c;
                }
            }
            if rhs.iter().any(|x| !x.is_finite()) {
                return Err("Heat balance exceeds the numerical range".into());
            }
            if rhs.amax() < 1e-8 * scale {
                return Ok(t);
            }
            let delta = a
                .cholesky()
                .ok_or("A steady component has no path to ambient")?
                .solve(&rhs);
            let mut factor = 1.;
            while (0..n).any(|i| !(1.0..=5000.).contains(&(t[i] + factor * delta[i]))) {
                factor *= 0.5;
                if factor < 1e-9 {
                    return Err("Temperature outside 1–5000 K".into());
                }
            }
            for i in 0..n {
                t[i] += factor * delta[i];
            }
        }
        Err("Thermal balance failed to converge within 48 corrections".into())
    }

    fn frame(&self, t: &[f64], seconds: f64, rate: f64) -> Frame {
        let mut frame = Frame {
            seconds,
            temperatures_k: BTreeMap::new(),
            stored_j: BTreeMap::new(),
            paths_w: BTreeMap::new(),
            losses_w: BTreeMap::new(),
            balance_w: self.input.iter().sum::<f64>() - rate,
        };
        for (id, range) in &self.parts {
            frame
                .temperatures_k
                .insert(id.clone(), t[range.clone()].to_vec());
            frame.stored_j.insert(
                id.clone(),
                range
                    .clone()
                    .map(|i| self.cap[i] * (t[i] - self.initial[i]))
                    .sum(),
            );
        }
        for link in &self.links {
            frame
                .paths_w
                .insert(link.label.clone(), link.g * (t[link.a] - t[link.b]));
        }
        for film in &self.films {
            let watts = film.loss(t[film.node], self.ambient);
            frame.losses_w.insert(film.label.clone(), watts);
            frame.balance_w -= watts;
        }
        frame
    }
}

pub(crate) fn solve(
    network: &Network,
    run: Option<(f64, usize)>,
    settings: &StudySettings,
) -> Result<Trace, String> {
    let clock = Instant::now();
    let sys = network.assemble(settings)?;
    let mut trace = Trace {
        applied_w: sys.input.iter().sum(),
        frames: vec![],
        lost_j: None,
    };
    if !trace.applied_w.is_finite() {
        return Err("Total applied power exceeds the numerical range".into());
    }
    let mut t = sys.initial.clone();
    if let Some((dt, steps)) = run {
        if !positive(dt)
            || !(1..=2048).contains(&steps)
            || !positive(dt * steps as f64)
            || (sys.initial.len() as u64).pow(3) * steps as u64 > 180_000_000
        {
            return Err("Choose positive seconds and up to 2048 steps. Reduce the number of nodes or steps for this mesh".into());
        }
        let mut initial = sys.frame(&t, 0., 0.);
        // At the initial instant the net power is the instantaneous storage rate.
        initial.balance_w = 0.;
        trace.frames.push(initial);
        let mut lost = 0.;
        for i in 1..=steps {
            let next = sys.step(&t, Some(dt), clock, settings.max_wall_ms)?;
            let rate = (0..t.len())
                .map(|i| (next[i] - t[i]) * sys.cap[i] / dt)
                .sum::<f64>();
            let frame = sys.frame(&next, i as f64 * dt, rate);
            lost += frame.losses_w.values().sum::<f64>() * dt;
            trace.frames.push(frame);
            t = next;
        }
        if !lost.is_finite() || !(trace.applied_w * dt * steps as f64).is_finite() {
            return Err("Accumulated energy exceeds the numerical range".into());
        }
        trace.lost_j = Some(lost);
    } else {
        let mut cooled = BTreeSet::new();
        for film in &sys.films {
            if film.h > 0. || film.r > 0. {
                cooled.insert(film.node);
            }
        }
        loop {
            let n = cooled.len();
            for link in &sys.links {
                if cooled.contains(&link.a) || cooled.contains(&link.b) {
                    cooled.insert(link.a);
                    cooled.insert(link.b);
                }
            }
            if n == cooled.len() {
                break;
            }
        }
        if cooled.len() != t.len() {
            return Err("Each steady region needs a path to a cooling surface".into());
        }
        t = sys.step(&t, None, clock, settings.max_wall_ms)?;
        trace.frames.push(sys.frame(&t, 0., 0.));
    }
    for frame in &trace.frames {
        if !frame.balance_w.is_finite()
            || frame.balance_w.abs() > 1e-5 * trace.applied_w.max(1.)
            || frame
                .paths_w
                .values()
                .chain(frame.stored_j.values())
                .chain(frame.losses_w.values())
                .any(|x| !x.is_finite())
        {
            return Err("The connected heat balance did not close".into());
        }
    }
    Ok(trace)
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::{steady_heat,transient_heat};
    fn network()->Network{
        let region=|id:&str| Region{name:id.into(),cells:4,start_k:300.,slab:Slab{
            length:0.01,area:0.01,k:1.,density:1000.,cp:1000.,source_w:0.,ambient:300.,film:0.,emissivity:0.
        }};
        Network{regions:vec![region("a"),region("b")],ambient_k:300.,
            contacts:vec![Contact{a:"a.top".into(),b:"b.bottom".into(),conductance_w_k:2.,area_m2:0.01}],
            surfaces:vec![Surface{face:"b.top".into(),film_w_m2k:100.,emissivity:0.}],
            sources:vec![Heat{owner:"board".into(),target:"a.bottom".into(),watts:2.}]}
    }
    #[test]
    fn two_slabs_in_series(){
        let mut n=network();
        let settings=StudySettings::default();
        let steady=steady_heat::solve_connected(&n,&settings).unwrap();
        let f=&steady.frames[0];
        // R = 1 + 0.5 + 1 + 1 K/W, heat input = 2 W.
        assert!((f.temperatures_k["a"][0]-307.).abs()<1e-8);
        assert!((f.temperatures_k["b"][0]-304.).abs()<1e-8);
        assert!(f.paths_w.values().all(|q|(q-2.).abs()<1e-8));
        n.sources.push(Heat{owner:"board/U2".into(),target:"b".into(),watts:1.});
        assert!(steady_heat::solve_connected(&n,&settings).unwrap_err().contains("twice"));
        n.sources.pop();
        n.surfaces.clear();
        assert!(steady_heat::solve_connected(&n,&settings).is_err());
        let trace=transient_heat::run_connected(&n,0.5,120,&settings).unwrap();
        let last=trace.frames.last().unwrap();
        assert!((last.stored_j.values().sum::<f64>()-120.).abs()<1e-5);
        assert!(last.stored_j["b"]>0.);
        assert!(last.stored_j["a"]>last.stored_j["b"]);
        n.surfaces.push(Surface{face:"b.bottom".into(),film_w_m2k:1.,emissivity:0.});
        assert!(n.validate(&settings).is_err());
    }
}
