//! Cubic periodic argon, BAOAB Langevin / velocity Verlet. All dynamical quantities reduced.
use serde::Deserialize;
use serde_json::{Value, json};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Conditions {
    element: String,
    sites_per_side: usize,
    density: f64,
    temperature: f64,
    gamma: f64,
    dt: f64,
    steps: usize,
    seed: u64,
    represented_moles: f64,
}
crate::study_profile!(
    "argon-langevin",
    "Observe molecular motion",
    "Periodic, shifted-potential LJ argon at 2.5 σ cutoff; NVT Langevin, reduced time and temperature. Statistical rather than experimental uncertainty.",
    r#"{"element":"Ar","sites_per_side":4,"density":0.25,"temperature":1.0,"gamma":1,"dt":0.005,"steps":800,"seed":317,"represented_moles":1}"#,
    Conditions,
    study
);
type V = [f64; 3];
struct Noise(u64);
impl Noise {
    fn uniform(&mut self) -> f64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        ((x >> 11) as f64 + 0.5) / 9007199254740992.
    }
    fn normal(&mut self) -> f64 {
        (-2. * self.uniform().ln()).sqrt() * (std::f64::consts::TAU * self.uniform()).cos()
    }
}
struct Cells {
    side: usize,
    neighbours: Vec<Vec<usize>>,
}
impl Cells {
    fn new(length: f64) -> Self {
        let side = ((length / 2.5).floor() as usize).max(1);
        let mut neighbours = vec![vec![]; side.pow(3)];
        let s = side as isize;
        for (i, row) in neighbours.iter_mut().enumerate() {
            let coords = [i % side, i / side % side, i / (side * side)];
            for z in -1..=1 {
                for y in -1..=1 {
                    for x in -1..=1 {
                        let [a, b, c] = std::array::from_fn(|k| {
                            ((coords[k] as isize + [x, y, z][k]).rem_euclid(s)) as usize
                        });
                        let j = (c * side + b) * side + a;
                        if !row.contains(&j) {
                            row.push(j)
                        }
                    }
                }
            }
        }
        Self { side, neighbours }
    }
    fn force(&self, pos: &[V], length: f64) -> Result<Vec<V>, String> {
        let index = |p: V| {
            let [x, y, z] =
                p.map(|v| ((v / length * self.side as f64).floor() as usize).min(self.side - 1));
            (z * self.side + y) * self.side + x
        };
        let mut cells = vec![Vec::new(); self.neighbours.len()];
        for (i, &p) in pos.iter().enumerate() {
            cells[index(p)].push(i)
        }
        let mut f = vec![[0.; 3]; pos.len()];
        let cutoff = (2.5_f64).min(length * 0.5);
        for (i, &a) in pos.iter().enumerate() {
            for &c in &self.neighbours[index(a)] {
                for &j in &cells[c] {
                    if j <= i {
                        continue;
                    }
                    let d: V = std::array::from_fn(|k| {
                        let r = a[k] - pos[j][k];
                        r - length * (r / length).round()
                    });
                    let q = d.iter().map(|x| x * x).sum::<f64>();
                    if q >= cutoff * cutoff {
                        continue;
                    }
                    if q < 0.36 {
                        return Err(
                            "Particles left the stable separation range; reduce the step".into(),
                        );
                    }
                    let u = q.powi(-3);
                    let coef = 24. * u * (2. * u - 1.) / q;
                    for k in 0..3 {
                        f[i][k] += coef * d[k];
                        f[j][k] -= coef * d[k]
                    }
                }
            }
        }
        Ok(f)
    }
}
fn trajectory(s: &Conditions, refinement: usize) -> Result<(f64, f64, Vec<[f64; 2]>), String> {
    let n = s.sites_per_side;
    let count = n.pow(3);
    let length = (count as f64 / s.density).cbrt();
    let h = s.dt / refinement as f64;
    let mut rng = Noise(s.seed);
    let mut p: Vec<V> = (0..count)
        .map(|i| [i % n, i / n % n, i / n / n].map(|v| (v as f64 + 0.5) * length / n as f64))
        .collect();
    let mut v: Vec<V> = (0..count)
        .map(|_| std::array::from_fn(|_| rng.normal() * s.temperature.sqrt()))
        .collect();
    let cells = Cells::new(length);
    let mut f = cells.force(&p, length)?;
    let damp = (-s.gamma * h).exp();
    let thermal = ((1. - damp * damp) * s.temperature).sqrt();
    let mut blocks = [(0., 0_u32); 8];
    let mut trace = vec![];
    for step in 0..s.steps * refinement {
        for i in 0..count {
            for k in 0..3 {
                v[i][k] += 0.5 * h * f[i][k];
                let left = p[i][k] + 0.5 * h * v[i][k];
                v[i][k] = damp * v[i][k] + thermal * rng.normal();
                p[i][k] = (left + 0.5 * h * v[i][k]).rem_euclid(length);
            }
        }
        f = cells.force(&p, length)?;
        let mut squared = 0.;
        for i in 0..count {
            for k in 0..3 {
                v[i][k] += 0.5 * h * f[i][k];
                squared += v[i][k] * v[i][k]
            }
        }
        let t = squared / (3 * count) as f64;
        let sample = (step + 1) / refinement;
        if (step + 1) % refinement == 0 {
            if sample > s.steps / 2 {
                let block = (sample - s.steps / 2 - 1) * 8 / (s.steps - s.steps / 2);
                blocks[block].0 += t;
                blocks[block].1 += 1;
            }
            if sample % s.steps.div_ceil(64) == 0 {
                trace.push([sample as f64 * s.dt, t]);
            }
        }
    }
    let values = blocks.map(|(v, n)| v / f64::from(n));
    let mean = values.iter().sum::<f64>() / 8.;
    let se = (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / 56.).sqrt();
    Ok((mean, se, trace))
}
fn study(s: Conditions) -> Result<Value, String> {
    if s.element != "Ar" {
        return Err("Missing LJ parameters for selected element".into());
    }
    if !(2..=6).contains(&s.sites_per_side)
        || !(0.03..=0.65).contains(&s.density)
        || !(0.4..=2.).contains(&s.temperature)
        || !(0.1..=5.).contains(&s.gamma)
        || !(0.0005..=0.008).contains(&s.dt)
        || !(64..=12000).contains(&s.steps)
        || s.seed == 0
        || !(1e-30..=1e20).contains(&s.represented_moles)
    {
        return Err(
            "Conditions exceed bounded ensemble, integration, sample or amount ranges".into(),
        );
    }
    let length = (s.sites_per_side.pow(3) as f64 / s.density).cbrt();
    if length < 5. {
        return Err("The periodic cube must span at least two cutoff radii".into());
    }
    let (coarse, cs, _) = trajectory(&s, 1)?;
    let (fine, fs, trace) = trajectory(&s, 2)?;
    Ok(
        json!({"summary":"Canonical kinetic temperature from two sampled trajectories","ensemble":"NVT/BAOAB","seed":s.seed,"particles":s.sites_per_side.pow(3),"representedMoles":s.represented_moles,"durationReduced":s.dt*s.steps as f64,"coarseStep":s.dt,"fineStep":0.5*s.dt,"burnInFraction":0.5,"blocks":8,"samplingIntervalReduced":s.dt,"fineTemperatureTrace":trace,"comparison":{"reference":"canonical 2<K>/(3N) = kBT, kB=1","referenceTemperature":s.temperature,"coarseMean":coarse,"fineMean":fine,"coarseBlockSE":cs,"fineBlockSE":fs,"differenceAcrossSteps":fine-coarse,"referenceWithinThreeBlockSE":(fine-s.temperature).abs()<=3.*fs,"limitations":"Serial correlation between blocks can understate uncertainty; refinement also changes the noise path."}}),
    )
}
