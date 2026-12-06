//! Horn quaternion fit on odd-numbered C-alpha sites, checked on disjoint even-numbered sites.
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
type V = [f64; 3];
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Site {
    residue: usize,
    amino: String,
    xyz: V,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    source: String,
    sites: Vec<Site>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ensemble {
    samples: Vec<Sample>,
}
crate::study_profile!(
    "ubiquitin-holdout",
    "Score an imported conformation",
    "Ubiquitin, chain A of 1UBQ. C-alpha coordinates in Å; fit odd residues, score even residues. Coordinate agreement is the sole observable.",
    include_str!("conformation_fixture/prediction.json"),
    Ensemble,
    study
);
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}
fn mul(a: V, k: f64) -> V {
    a.map(|v| v * k)
}
fn norm(a: V) -> f64 {
    a.iter().map(|n| n * n).sum::<f64>().sqrt()
}
fn cross([x, y, z]: V, [a, b, c]: V) -> V {
    [y * c - z * b, z * a - x * c, x * b - y * a]
}
struct Fit {
    q: [f64; 4],
    a: V,
    b: V,
}
impl Fit {
    fn new(pairs: &[(V, V)]) -> Result<Self, String> {
        let n = pairs.len() as f64;
        let a = mul(pairs.iter().fold([0.; 3], |v, p| add(v, p.0)), 1. / n);
        let b = mul(pairs.iter().fold([0.; 3], |v, p| add(v, p.1)), 1. / n);
        let mut s = [[0.; 3]; 3];
        for &(x, y) in pairs {
            let x = sub(x, a);
            let y = sub(y, b);
            for i in 0..3 {
                for j in 0..3 {
                    s[i][j] += x[i] * y[j]
                }
            }
        }
        let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = s;
        let m = [
            xx + yy + zz,
            yz - zy,
            zx - xz,
            xy - yx,
            yz - zy,
            xx - yy - zz,
            xy + yx,
            zx + xz,
            zx - xz,
            xy + yx,
            -xx + yy - zz,
            yz + zy,
            xy - yx,
            zx + xz,
            yz + zy,
            -xx - yy + zz,
        ];
        let eigen = crate::eigen::symmetric(&m, 4)?;
        if eigen.values[3] - eigen.values[2] < 1e-8 {
            return Err("Rigid registration is degenerate at the selected sites".into());
        }
        let q = eigen.vector(3).try_into().map_err(|_| "rotation size")?;
        Ok(Self { q, a, b })
    }
    fn distance(&self, x: V, y: V) -> f64 {
        let v = sub(x, self.a);
        let [w, a, b, c] = self.q;
        let u = [a, b, c];
        let k = mul(cross(u, v), 2.);
        norm(sub(add(self.b, add(v, add(mul(k, w), cross(u, k)))), y))
    }
}
fn study(e: Ensemble) -> Result<Value, String> {
    if e.samples.is_empty() || e.samples.len() > 64 {
        return Err("Select 1–64 imported samples".into());
    }
    let reference: Vec<Site> =
        serde_json::from_str(include_str!("conformation_fixture/experiment.json"))
            .map_err(|e| e.to_string())?;
    let mut reports = vec![];
    let mut values = vec![];
    for model in e.samples {
        if model.source.trim().is_empty() || !(8..=76).contains(&model.sites.len()) {
            return Err("A sample needs source lineage and 8–76 corresponding sites".into());
        }
        let mut train = vec![];
        let mut test = vec![];
        let mut ids = BTreeSet::new();
        for atom in model.sites {
            let target = reference
                .iter()
                .find(|s| s.residue == atom.residue && s.amino == atom.amino)
                .ok_or("Residue and identity do not match 1UBQ chain A")?;
            if !ids.insert(atom.residue) || !atom.xyz.iter().all(|n| n.abs() < 1e4) {
                return Err("Duplicate or invalid coordinate".into());
            }
            if atom.residue % 2 == 1 {
                train.push((atom.xyz, target.xyz))
            } else {
                test.push((atom.xyz, target.xyz))
            }
        }
        if train.len() < 4 || test.len() < 4 {
            return Err("Need four fitting and four held-out residues".into());
        }
        let fit = Fit::new(&train)?;
        let distances: Vec<_> = test.iter().map(|&(a, b)| fit.distance(a, b)).collect();
        let rms = (distances.iter().map(|v| v * v).sum::<f64>() / distances.len() as f64).sqrt();
        values.push(rms);
        reports.push(json!({"source":model.source,"fitSites":train.len(),"heldOutSites":test.len(),"heldOutRmsdAngstrom":rms,"perSiteDistancesAngstrom":distances,"matchedResidues":ids}));
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let spread = (values.len() > 1).then(|| {
        (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (values.len() - 1) as f64).sqrt()
    });
    Ok(
        json!({"summary":"Held-out conformation agreement with experimental 1UBQ","samples":reports,"comparison":{"experimentalAccession":"1UBQ","experimentalResolutionAngstrom":1.8,"meanHeldOutRmsdAngstrom":mean,"betweenSampleSDAngstrom":spread,"uncertainty":"Between-sample spread is undefined for one model. Diffraction resolution is not a residue-specific uncertainty."}}),
    )
}
