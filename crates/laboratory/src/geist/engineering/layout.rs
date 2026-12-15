//! Two-terminal sheet extraction in die grid cells. Metal end bars are ideal,
//! each attached to a series contact. No board coordinates, AC or foundry signoff.
//! Interior voids remove sheet cells, so a split changes actual connectivity.
use super::Strip;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const MAX_CELLS: usize = 4096;
const MAX_ITERATIONS: usize = 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub resistor: Strip,
    /// Opposite corners in the same half-open die grid as the sheet.
    pub cuts: Vec<[u32; 4]>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            resistor: Strip {
                grid_nm: 10,
                layer: 1,
                strip: [0, 0, 50, 10],
                contact_layer: 2,
                contacts: [[0, 5], [50, 5]],
                sheet_ohm: 100.,
                contact_ohm: 2.,
            },
            cuts: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Extraction {
    pub cells: u32,
    pub area_nm2: u64,
    pub iterations: usize,
    pub sheet_ohm: f64,
    pub contacts_ohm: f64,
    pub total_ohm: f64,
    pub current_at_one_volt_a: f64,
    pub balance_error_a: f64,
}

impl Layout {
    pub fn extract(&self) -> Result<Extraction, String> {
        self.extract_with_rules(2, 1)
    }

    pub(super) fn extract_with_rules(&self, minimum: u32, spacing: u32) -> Result<Extraction, String> {
        let s = self.resistor;
        let [x, y, r, t] = s.strip;
        let width = t.checked_sub(y).ok_or("reversed sheet width")?;
        let length = r.checked_sub(x).ok_or("reversed sheet length")?;
        if s.grid_nm == 0
            || s.grid_nm > 10_000
            || s.layer != 1
            || s.contact_layer != 2
            || width < 2
            || length < width
            || u64::from(width) * u64::from(length) > MAX_CELLS as u64
            || s.contacts != [[x, y + width / 2], [r, y + width / 2]]
            || self.cuts.len() > 32
            || !(1e-6..=1e9).contains(&s.sheet_ohm)
            || !(0.0..=1e9).contains(&s.contact_ohm)
        {
            return Err("invalid process layer, contact, grid, feature or sheet law".into());
        }
        let (n, w) = (length as usize, width as usize);
        let mut active = vec![true; n * w];
        for &[left, bottom, right, top] in &self.cuts {
            if left <= x || right >= r || bottom < y || top > t || right <= left || top <= bottom {
                return Err("cut crosses end metal or leaves the die".into());
            }
            for row in bottom - y..top - y {
                let offset = row as usize * n;
                active[offset + (left - x) as usize..offset + (right - x) as usize].fill(false);
            }
        }
        // Check both sheet runs and openings, including at either boundary.
        // Mirroring a pattern must not change whether it satisfies the deck.
        for (lines, length, stride, pitch) in [(n, w, n, 1usize), (w, n, 1, n)] {
            for line in 0..lines {
                let mut gap = 0;
                let mut run = 0;
                for pos in 0..length {
                    if active[line * pitch + pos * stride] {
                        if gap > 0 && gap < spacing {
                            return Err("opening below process spacing".into());
                        }
                        gap = 0;
                        run += 1;
                    } else if run > 0 && run < minimum {
                        return Err("neck below process width".into());
                    } else {
                        gap += 1;
                        run = 0;
                    }
                }
                if gap > 0 && gap < spacing {
                    return Err("opening below process spacing".into());
                }
                if run > 0 && run < minimum {
                    return Err("neck below process width".into());
                }
            }
        }
        let mask = &active;
        let neighbours = move |i: usize| {
            let (col, row) = (i % n, i / n);
            [
                (col > 0).then(|| i - 1),
                (col + 1 < n).then_some(i + 1),
                (row > 0).then(|| i - n),
                (row + 1 < w).then_some(i + n),
            ]
            .into_iter()
            .flatten()
            .filter(move |&j| mask[j])
        };
        let mut pending = VecDeque::from([0usize]);
        let mut connected = vec![false; n * w];
        connected[0] = true;
        while let Some(i) = pending.pop_front() {
            for j in neighbours(i) {
                if !connected[j] {
                    connected[j] = true;
                    pending.push_back(j);
                }
            }
        }
        if connected != active {
            return Err("disconnected terminal or floating sheet".into());
        }

        // Unit potential across the two bars. A square contributes one unit of
        // normalized conductance, a half cell at an electrode contributes two.
        // The matrix-free five-point operator is symmetric positive definite on
        // the connected sheet. Reuse all scratch vectors across CG iterations.
        let apply = |v: &[f64], out: &mut [f64]| {
            for (i, cell) in out.iter_mut().enumerate() {
                if !active[i] {
                    *cell = 0.;
                    continue;
                }
                let edge = if i % n == 0 || i % n == n - 1 {
                    2. * v[i]
                } else {
                    0.
                };
                *cell = edge + neighbours(i).map(|j| v[i] - v[j]).sum::<f64>();
            }
        };
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let mut v: Vec<f64> = (0..n * w)
            .map(|i| 1. - ((i % n) as f64 + 0.5) / n as f64)
            .collect();
        let mut ap = vec![0.; n * w];
        apply(&v, &mut ap);
        let mut residual: Vec<f64> = ap
            .iter()
            .enumerate()
            .map(|(i, &a)| if i % n == 0 { 2. - a } else { -a })
            .collect();
        let mut p = residual.clone();
        let mut norm = dot(&residual, &residual);
        let mut iterations = 0;
        while norm > 1e-24 && iterations < MAX_ITERATIONS {
            apply(&p, &mut ap);
            let scale = dot(&p, &ap);
            if scale <= 0. || !scale.is_finite() {
                return Err("singular sheet".into());
            }
            let alpha = norm / scale;
            for i in 0..n * w {
                v[i] += alpha * p[i];
                residual[i] -= alpha * ap[i];
            }
            let next = dot(&residual, &residual);
            for i in 0..n * w {
                p[i] = residual[i] + next / norm * p[i];
            }
            norm = next;
            iterations += 1;
        }
        let source = (0..w).map(|j| 2. * (1. - v[j * n])).sum::<f64>();
        let sink = (1..=w).map(|j| 2. * v[j * n - 1]).sum::<f64>();
        if !norm.is_finite()
            || norm > 1e-24
            || !(source > 0. && sink > 0.)
            || (source - sink).abs() > 1e-8 * source
        {
            return Err("sheet current unresolved".into());
        }
        let mut sheet_ohm = s.sheet_ohm / source;
        if self.cuts.is_empty() {
            let exact = s.sheet_ohm * length as f64 / width as f64;
            if (sheet_ohm - exact).abs() > 1e-8 * exact {
                return Err("uniform sheet reference disagrees".into());
            }
            sheet_ohm = exact;
        }
        let contacts_ohm = 2. * s.contact_ohm;
        let total_ohm = sheet_ohm + contacts_ohm;
        let cells = active.iter().filter(|&&a| a).count() as u32;
        Ok(Extraction {
            cells,
            area_nm2: u64::from(cells) * u64::from(s.grid_nm).pow(2),
            iterations,
            sheet_ohm,
            contacts_ohm,
            total_ohm,
            current_at_one_volt_a: 1. / total_ohm,
            balance_error_a: (source - sink).abs() / s.sheet_ohm * (sheet_ohm / total_ohm),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflected_notches_enforce_the_same_width_and_spacing() {
        let mut layout = Layout::default();
        for notch in [[20, 0, 30, 1], [20, 9, 30, 10]] {
            layout.cuts = vec![notch];
            assert_eq!(
                layout.extract_with_rules(2, 2).unwrap_err(),
                "opening below process spacing"
            );
        }
        layout.cuts = vec![[20, 0, 30, 2]];
        let bottom = layout.extract_with_rules(2, 2).unwrap();
        layout.cuts = vec![[20, 8, 30, 10]];
        let top = layout.extract_with_rules(2, 2).unwrap();
        assert_eq!(top.cells, bottom.cells);
        assert!((top.total_ohm - bottom.total_ohm).abs() < 1e-8);
    }

    #[test]
    fn die_rules_connectivity_and_dc_are_separate() {
        let mut l = Layout::default();
        let whole = l.extract().unwrap();
        assert_eq!(whole.total_ohm, 504.);
        assert_eq!(whole.area_nm2, 50_000);
        l.cuts.push([20, 0, 30, 5]);
        let neck = l.extract().unwrap();
        assert_eq!(neck.cells, 450);
        assert!(neck.sheet_ohm > whole.sheet_ohm);
        assert!(neck.balance_error_a < 1e-10);
        l.cuts[0][3] = 9;
        assert!(l.extract().is_err());
        l.cuts[0][3] = 10;
        assert!(l.extract().is_err());
        l.cuts = vec![[10, 0, 20, 8], [21, 2, 31, 10]];
        assert!(l.extract().is_err());
        l.cuts.clear();
        l.resistor.contact_layer = 1;
        assert!(l.extract().is_err());
        l.resistor.contact_layer = 2;
        l.resistor.contacts[1][0] -= 1;
        assert!(l.extract().is_err());
    }
}
