//! Connected parallel-plate passages at a common reference density. Each
//! passage reuses the Laboratory no-slip profile. Fans follow the stated
//! straight-line pressure/volume-flow curve up to their free delivery.
use super::solve_channel;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Air {
    pub viscosity_pa_s: f64,
    pub density_kg_m3: f64,
    pub specific_heat_j_kg_k: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fan {
    pub head_pa: f64,
    pub free_m3_s: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Duct {
    pub id: String,
    pub module: String,
    pub from: String,
    pub to: String,
    pub length_m: f64,
    pub width_m: f64,
    pub gap_m: f64,
    /// A baffle leaves a uniform fraction of the original channel height.
    pub open: f64,
    pub fan: Option<Fan>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    pub flow_m3_s: f64,
    pub reynolds: f64,
    pub peak_m_s: f64,
    pub fan_w: f64,
    pub fresh_m3_s: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    pub pressure_pa: BTreeMap<String, f64>,
    pub branches: BTreeMap<String, Branch>,
    pub throughput_m3_s: f64,
    pub continuity_m3_s: f64,
}
struct Resistance<'a> {
    branch: &'a Duct,
    g: f64,
    head: f64,
}
fn id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}
fn positive(x: f64) -> bool {
    x.is_finite() && x > 0.
}

fn admit<'a>(air: &Air, p: &'a Duct) -> Result<Resistance<'a>, String> {
    if ![&p.id, &p.module, &p.from, &p.to]
        .into_iter()
        .all(|s| id(s))
        || p.from == p.to
        || !(0.0..=1.).contains(&p.open)
        || !positive(p.length_m)
        || !positive(p.width_m)
        || !positive(p.gap_m)
        || p.gap_m > 0.02
        || p.width_m < 5. * p.gap_m
        || p.length_m < 10. * p.gap_m
    {
        return Err(format!(
            "Review {}. Use a positive gap up to 20 mm, width ≥ 5 gaps, length ≥ 10 gaps and an opening from 0 to 100%",
            p.id
        ));
    }
    let (head, slope) = match &p.fan {
        Some(f) if positive(f.head_pa) && positive(f.free_m3_s) => {
            (f.head_pa, f.head_pa / f.free_m3_s)
        }
        Some(_) => {
            return Err(format!(
                "{} needs positive shutoff pressure and free flow",
                p.id
            ));
        }
        None => (0., 0.),
    };
    let h = p.gap_m * p.open;
    if h == 0. {
        return Ok(Resistance {
            branch: p,
            g: 0.,
            head,
        });
    }
    if h < 1e-5 {
        return Err(format!("{} has a clear gap below 10 µm", p.id));
    }
    let profile = solve_channel(h, air.viscosity_pa_s, 1., 64);
    let r = p.length_m / (profile.flux * p.width_m);
    if !positive(r + slope) || profile.residual > 1e-8 {
        return Err(format!("{} cannot resolve its momentum balance", p.id));
    }
    Ok(Resistance {
        branch: p,
        g: 1. / (r + slope),
        head,
    })
}

// Every non-ambient node conserves mass. A component disconnected by a
// blockage gets a gauge of its own and cannot contribute fresh air.
pub fn solve(air: &Air, ducts: &[Duct]) -> Result<Flow, String> {
    if !(1e-6..=0.1).contains(&air.viscosity_pa_s)
        || !(0.01..=2000.).contains(&air.density_kg_m3)
        || !positive(air.specific_heat_j_kg_k)
        || ducts.is_empty()
        || ducts.len() > 64
    {
        return Err("Use 1–64 passages and positive fluid data within the low-speed model".into());
    }
    let mut nodes = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut edges = Vec::new();
    for p in ducts {
        if !ids.insert(&p.id) {
            return Err(format!("Repeated passage {}", p.id));
        }
        nodes.extend([p.from.clone(), p.to.clone()]);
        edges.push(admit(air, p)?);
    }
    if !nodes.contains("ambient") {
        return Err("Connect the vents to the ambient pressure node".into());
    }
    let mut pending = nodes.clone();
    let mut fixed = BTreeSet::new();
    while let Some(first) = pending.pop_first() {
        let mut group = BTreeSet::from([first.clone()]);
        loop {
            let size = group.len();
            for edge in &edges {
                let d = edge.branch;
                if edge.g > 0. && (group.contains(&d.from) || group.contains(&d.to)) {
                    group.extend([d.from.clone(), d.to.clone()]);
                }
            }
            if size == group.len() {
                break;
            }
        }
        for name in &group {
            pending.remove(name);
        }
        fixed.insert(if group.contains("ambient") {
            "ambient".to_string()
        } else {
            first
        });
    }
    let unknown = nodes
        .difference(&fixed)
        .enumerate()
        .map(|(i, s)| (s.clone(), i))
        .collect::<BTreeMap<_, _>>();
    let n = unknown.len();
    let mut a = vec![vec![0.; n + 1]; n];
    for e in &edges {
        let d = e.branch;
        for (i, j, sign) in [(&d.from, &d.to, 1.), (&d.to, &d.from, -1.)] {
            if let Some(&i) = unknown.get(i) {
                a[i][i] += e.g;
                if let Some(&j) = unknown.get(j) {
                    a[i][j] -= e.g;
                }
                a[i][n] -= sign * e.head * e.g;
            }
        }
    }
    // The reduced conductance matrix is symmetric positive definite.
    for k in 0..n {
        let p = a[k][k];
        if !positive(p) {
            return Err("Unresolved pressure reference".into());
        }
        for j in k..=n {
            a[k][j] /= p;
        }
        for i in 0..n {
            if i == k {
                continue;
            }
            let factor = a[i][k];
            for j in k..=n {
                let v = a[k][j];
                a[i][j] -= factor * v;
            }
        }
    }
    let pressure_pa = nodes
        .iter()
        .map(|s| (s.clone(), unknown.get(s).map_or(0., |&i| a[i][n])))
        .collect::<BTreeMap<_, _>>();
    let mut balance = BTreeMap::<String, f64>::new();
    let mut branches = BTreeMap::new();
    let mut throughput_m3_s = 0.;
    for edge in edges {
        let p = edge.branch;
        let q = edge.g * (pressure_pa[&p.from] - pressure_pa[&p.to] + edge.head);
        let h = p.gap_m * p.open;
        let speed = if h > 0. { q / (h * p.width_m) } else { 0. };
        let re = air.density_kg_m3 * speed.abs() * 2. * h / air.viscosity_pa_s;
        if !re.is_finite() || re >= 1000. || speed.abs() > 50. {
            return Err(format!(
                "{} exceeds the low-speed laminar model · Re {re:.2}",
                p.id
            ));
        }
        let fan_w = if let Some(f) = &p.fan {
            if q < -1e-12 || q > f.free_m3_s * (1. + 1e-9) {
                return Err(format!("{} is outside its fan curve", p.id));
            }
            f.head_pa * (1. - q / f.free_m3_s).max(0.) * q.max(0.)
        } else {
            0.
        };
        let fresh_m3_s = if p.from == "ambient" {
            q.max(0.)
        } else if p.to == "ambient" {
            (-q).max(0.)
        } else {
            0.
        };
        throughput_m3_s += fresh_m3_s;
        *balance.entry(p.from.clone()).or_default() -= q;
        *balance.entry(p.to.clone()).or_default() += q;
        branches.insert(
            p.id.clone(),
            Branch {
                flow_m3_s: q,
                peak_m_s: 1.5 * speed / (1. - 1. / 4096.),
                reynolds: re,
                fan_w,
                fresh_m3_s,
            },
        );
    }
    let continuity_m3_s = balance.values().map(|v| v.abs()).fold(0., f64::max);
    if continuity_m3_s > 1e-10 * throughput_m3_s.max(1e-5) {
        return Err("Vent mass balance did not close".into());
    }
    Ok(Flow {
        branches,
        throughput_m3_s,
        continuity_m3_s,
        pressure_pa,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fan_two_vents_and_obstruction() {
        let air = Air {
            viscosity_pa_s: 2e-5,
            density_kg_m3: 1.2,
            specific_heat_j_kg_k: 1000.,
        };
        let intake = Duct {
            id: "fan".into(),
            module: "base".into(),
            from: "ambient".into(),
            to: "box".into(),
            length_m: 0.1,
            width_m: 0.1,
            gap_m: 0.002,
            open: 1.,
            fan: Some(Fan {
                head_pa: 1.,
                free_m3_s: 0.001,
            }),
        };
        let mut exhaust = Duct {
            id: "out".into(),
            from: "box".into(),
            to: "ambient".into(),
            fan: None,
            ..intake.clone()
        };
        let f = solve(&air, &[intake.clone(), exhaust.clone()]).unwrap();
        let r = 12. * 2e-5 * 0.1 / (0.1 * 0.002f64.powi(3));
        let exact = 1. / (2. * r + 1000.);
        assert!((f.throughput_m3_s / exact - 1.).abs() < 0.001);
        assert!(f.continuity_m3_s < 1e-12);
        exhaust.open = 0.;
        let f = solve(&air, &[intake, exhaust]).unwrap();
        assert!(f.throughput_m3_s < 1e-12);
        assert!((f.pressure_pa["box"] - 1.).abs() < 1e-10);
    }
}
