//! A study's results as people read them: lines, a table for export, and a plot of the B-factor
//! profile (the file's, the control's and the condition's) as RGBA pixels.

use crate::study::{Results, Run};

/// The plot's size, px.
pub const PLOT: [u32; 2] = [640, 220];
/// What the plot's lines are, in words (the picture carries no text).
pub const LEGEND: &str = "B-factor profile, Å² per residue: the file's (light), the control's (blue), the condition's (orange)";

const BACKGROUND: [u8; 4] = [28, 32, 38, 255];
const GRID: [u8; 4] = [58, 64, 72, 255];
const FILE: [u8; 4] = [236, 236, 230, 255];
const CONTROL: [u8; 4] = [96, 160, 240, 255];
const CONDITION: [u8; 4] = [240, 150, 70, 255];
const MARGIN: i64 = 10;

fn r(value: Option<f64>) -> String {
    value.map_or_else(|| "none".to_string(), |r| format!("{r:.3}"))
}

/// "Control (15 Å): 428 contacts · rigid · r = 0.854 with the file's B-factors · γ 0.68 kcal/mol/Å²".
pub fn run_line(run: &Run, temperature: f64) -> String {
    let shape = if run.rigid {
        "rigid".to_string()
    } else {
        format!("not rigid: {} zero modes, not 6", run.zero_modes)
    };
    format!(
        "{} ({} Å): {} contacts · {shape} · r = {} with the file's B-factors{}",
        run.label,
        run.cutoff,
        run.contacts,
        r(run.correlation),
        run.stiffness
            .map(|g| format!(" · γ {g:.2} kcal/mol/Å² at {temperature} K"))
            .unwrap_or_default()
    )
}

/// The measurement against its reference, in one line.
pub fn measurement_line(results: &Results) -> String {
    let m = &results.measurement;
    if m.steps == 0 {
        return format!(
            "Cα–Cα: nothing measured ({} breaks, {} cis-like) · Rg {:.2} Å",
            m.breaks, m.cis_like, m.radius_of_gyration
        );
    }
    format!(
        "Cα–Cα {:.3} ± {:.3} Å over {} steps (reference {:.2} ± {:.2} Å, trans peptide): {} · {} breaks, {} cis-like · Rg {:.2} Å (compact reference {:.2} Å)",
        m.mean,
        m.deviation,
        m.steps,
        m.reference,
        m.tolerance,
        if m.agrees { "agrees" } else { "differs" },
        m.breaks,
        m.cis_like,
        m.radius_of_gyration,
        m.compact_reference
    )
}

/// The condition's low modes, in one line.
pub fn modes_line(results: &Results) -> String {
    let labels: Vec<String> = results
        .specimen
        .residues
        .iter()
        .map(|r| r.label())
        .collect();
    let modes: Vec<String> = results
        .condition
        .modes
        .iter()
        .map(|m| {
            format!(
                "{}: λ {:.4} γ, collectivity {:.2}, peak {}",
                m.rank,
                m.eigenvalue,
                m.collectivity,
                labels.get(m.peak).map_or("?", String::as_str)
            )
        })
        .collect();
    format!(
        "Lowest modes at {} Å: {}",
        results.condition.cutoff,
        modes.join(" · ")
    )
}

/// The comparison of condition and control, in one line.
pub fn comparison_line(results: &Results) -> String {
    let overlaps: Vec<String> = results
        .comparison
        .overlaps
        .iter()
        .map(|o| format!("{o:.2}"))
        .collect();
    format!(
        "Condition against control: Δr = {} · mode overlaps {}",
        results
            .comparison
            .correlation_change
            .map_or_else(|| "none".to_string(), |d| format!("{d:+.3}")),
        if overlaps.is_empty() {
            "none".to_string()
        } else {
            overlaps.join(", ")
        }
    )
}

/// The replicas' spread, in one line.
pub fn replicas_line(results: &Results) -> String {
    match &results.replicas {
        None => "Replicas: none run".to_string(),
        Some(rep) => format!(
            "Replicas: {} · r {:.3} (95% of replicas in {:.3} to {:.3}) · {}",
            rep.count, rep.mean, rep.low, rep.high, rep.perturbation
        ),
    }
}

/// Every line of the results, in reading order.
pub fn lines(results: &Results) -> Vec<String> {
    let t = results.conditions.temperature;
    vec![
        format!("Protocol: {}", results.protocol),
        format!("Conditions: {}", results.conditions.line()),
        measurement_line(results),
        run_line(&results.control, t),
        run_line(&results.condition, t),
        comparison_line(results),
        modes_line(results),
        replicas_line(results),
        results.claim.clone(),
    ]
}

/// One row per residue: its identity, the file's B-factor and both predictions, Å².
pub fn csv(results: &Results) -> String {
    let mut out = format!(
        "chain,number,insertion,component,alternate,b_file,b_control_{}A,b_condition_{}A\n",
        results.control.cutoff, results.condition.cutoff
    );
    for (i, r) in results.specimen.residues.iter().enumerate() {
        out.push_str(&format!(
            "{},{},{},{},{},{},{:.3},{:.3}\n",
            r.chain,
            r.number,
            r.insertion,
            r.component,
            r.alternate,
            r.b_factor.map_or_else(String::new, |b| format!("{b:.2}")),
            results
                .control
                .predicted
                .get(i)
                .copied()
                .unwrap_or(f64::NAN),
            results
                .condition
                .predicted
                .get(i)
                .copied()
                .unwrap_or(f64::NAN),
        ));
    }
    out
}

struct Canvas {
    w: i64,
    h: i64,
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Canvas {
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..w * h {
            px.extend_from_slice(&BACKGROUND);
        }
        Canvas {
            w: i64::from(w),
            h: i64::from(h),
            px,
        }
    }

    fn dot(&mut self, x: i64, y: i64, c: [u8; 4]) {
        if (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            let at = ((y * self.w + x) * 4) as usize;
            self.px[at..at + 4].copy_from_slice(&c);
        }
    }

    /// A line two pixels thick.
    fn line(&mut self, a: (i64, i64), b: (i64, i64), c: [u8; 4]) {
        let (dx, dy) = ((b.0 - a.0).abs(), -(b.1 - a.1).abs());
        let (sx, sy) = (
            if a.0 < b.0 { 1 } else { -1 },
            if a.1 < b.1 { 1 } else { -1 },
        );
        let (mut x, mut y, mut err) = (a.0, a.1, dx + dy);
        loop {
            self.dot(x, y, c);
            self.dot(x, y + 1, c);
            if x == b.0 && y == b.1 {
                return;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }
}

/// The B-factor profile as `PLOT` RGBA pixels: residues left to right, Å² upward from zero,
/// chain boundaries as vertical grid lines; a series is broken where a value is missing.
pub fn plot(results: &Results) -> Vec<u8> {
    let [w, h] = PLOT;
    let mut canvas = Canvas::new(w, h);
    let residues = &results.specimen.residues;
    let n = residues.len();
    let file: Vec<Option<f64>> = results.experimental();
    let control: Vec<Option<f64>> = results.control.predicted.iter().map(|v| Some(*v)).collect();
    let condition: Vec<Option<f64>> = results
        .condition
        .predicted
        .iter()
        .map(|v| Some(*v))
        .collect();
    let top = file
        .iter()
        .chain(&control)
        .chain(&condition)
        .flatten()
        .copied()
        .filter(|v| v.is_finite())
        .fold(0.0f64, f64::max)
        * 1.08;
    let (left, right) = (MARGIN, i64::from(w) - MARGIN);
    let (upper, lower) = (MARGIN, i64::from(h) - MARGIN);
    let x_of = |i: usize| {
        if n <= 1 {
            left
        } else {
            left + (right - left) * i as i64 / (n as i64 - 1)
        }
    };
    let y_of = |v: f64| {
        let f = if top > 0.0 {
            (v / top).clamp(0.0, 1.0)
        } else {
            0.0
        };
        lower - ((lower - upper) as f64 * f).round() as i64
    };
    // The axis, quarter lines and chain boundaries.
    for q in 0..=4 {
        let y = lower - (lower - upper) * q / 4;
        for x in left..=right {
            canvas.dot(x, y, GRID);
        }
    }
    for i in 1..n {
        if residues[i].chain != residues[i - 1].chain {
            let x = (x_of(i - 1) + x_of(i)) / 2;
            for y in upper..=lower {
                canvas.dot(x, y, GRID);
            }
        }
    }
    for (series, colour) in [(&file, FILE), (&control, CONTROL), (&condition, CONDITION)] {
        for i in 1..n.min(series.len()) {
            if residues[i].chain != residues[i - 1].chain {
                continue;
            }
            if let (Some(a), Some(b)) = (series[i - 1], series[i]) {
                if a.is_finite() && b.is_finite() {
                    canvas.line((x_of(i - 1), y_of(a)), (x_of(i), y_of(b)), colour);
                }
            }
        }
    }
    canvas.px
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FIXTURE;
    use crate::study::{Conditions, run};

    #[test]
    fn lines_table_and_plot_of_the_fixture() {
        let results = run("hairpin.mmcif", FIXTURE.as_bytes(), &Conditions::default())
            .expect("the study runs");
        let lines = lines(&results);
        assert_eq!(lines.len(), 9);
        assert!(lines[2].starts_with("Cα–Cα 3.80"), "{}", lines[2]);
        assert!(lines[2].contains("agrees"));
        assert!(
            lines[3].starts_with("Control (15 Å): 428 contacts · rigid · r = 0.85"),
            "{}",
            lines[3]
        );
        assert!(
            lines[4].starts_with("Condition (10 Å): 220 contacts · rigid · r = 0.85"),
            "{}",
            lines[4]
        );
        assert!(lines[8].contains("no folding or molecular dynamics"));
        let table = csv(&results);
        assert_eq!(table.lines().count(), 37);
        assert!(table.starts_with("chain,number,insertion,component,alternate,b_file,b_control_15A,b_condition_10A\nA,1,,MET,,44.05,"));
        let px = plot(&results);
        assert_eq!(px.len(), (PLOT[0] * PLOT[1] * 4) as usize);
        for colour in [FILE, CONTROL, CONDITION] {
            assert!(px.chunks(4).any(|p| p == colour), "every series is drawn");
        }
    }
}
