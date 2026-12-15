//! A bounded ridge comparator on exactly the same observed inputs and splits
//! as the learned model. Never fit, normalize or choose parameters on an exam.
use super::{BTreeMap, Dataset, Split};

pub(super) struct Linear {
    weights: Vec<Vec<f64>>,
    scale: Vec<f64>,
}

impl Linear {
    pub(super) fn fit(
        data: &Dataset, splits: &BTreeMap<u64, Split>, stop: &impl Fn() -> bool,
    ) -> Result<Option<Self>, String> {
        let n = data.width() + 1;
        let m = data.schema.inputs.len();
        if n > 128 || n.saturating_mul(n + m).saturating_mul(data.rows.len()) > 128 << 20 {
            return Ok(None);
        }
        let mut x = Vec::with_capacity(n);
        let mut scale = vec![1e-12_f64; n];
        let mut normal = vec![vec![0.; n + m]; n];
        for pass in 0..2 {
            for row in data.rows.iter().filter(|r| splits[&r.episode] == Split::Train) {
                if stop() {
                    return Err("Linear reference cancelled".into());
                }
                x.clear();
                x.extend_from_slice(&row.before);
                data.append(&mut x, &row.applied, &row.events, row.duration_ns);
                x.push(1.);
                if pass == 0 {
                    for (s, v) in scale.iter_mut().zip(&x) {
                        *s = s.max(v.abs());
                    }
                } else {
                    for (v, s) in x.iter_mut().zip(&scale) {
                        *v /= s;
                    }
                    for (r, &a) in normal.iter_mut().zip(&x) {
                        for (cell, &b) in r.iter_mut().zip(x.iter().chain(&row.after)) {
                            *cell += a * b;
                        }
                    }
                }
            }
        }
        for (i, row) in normal.iter_mut().enumerate() {
            row[i] += 1e-6;
        }
        for i in 0..n {
            let k = (i..n).max_by(|&a, &b| normal[a][i].abs().total_cmp(&normal[b][i].abs()))
                .ok_or("Missing ridge pivot")?;
            normal.swap(i, k);
            let d = normal[i][i];
            if d.abs() < 1e-12 || !d.is_finite() {
                return Ok(None);
            }
            for v in &mut normal[i][i..] {
                *v /= d;
            }
            let pivot = normal[i].clone();
            for (j, row) in normal.iter_mut().enumerate() {
                if i != j {
                    let c = row[i];
                    for k in i..n + m {
                        row[k] -= c * pivot[k];
                    }
                }
            }
        }
        let weights = normal.into_iter().map(|row| row[n..].to_vec()).collect();
        Ok(Some(Self { weights, scale }))
    }

    pub(super) fn step(&self, input: &[f64], prediction: &mut [f64]) {
        prediction.fill(0.);
        for ((x, w), s) in input.iter().copied().chain([1.]).zip(&self.weights).zip(&self.scale) {
            for (y, c) in prediction.iter_mut().zip(w) {
                *y += c * (x / s);
            }
        }
    }
}
