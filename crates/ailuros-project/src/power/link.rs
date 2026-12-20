//! Released bus and fast-link screening for a saved timing experiment.
//! All limits are per link. A missing bound has no numeric margin.
use super::schedule::TimingLimit;
use lince_ecad::rules::link::{Pair, Route};
use lince_network_solver::transition::{Boundary, Occurrence};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub pin: String,
    pub vil_v: f64,
    pub vih_v: f64,
    pub pf: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PairLimits {
    pub net: String,
    pub gap_mm: f64,
    pub coupled_min_percent: f64,
    pub skew_max_mm: f64,
    pub skew_max_ps: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fast {
    /// Single-ended impedance of each line, and its tolerance.
    pub ohms: f64,
    pub tolerance_ohms: f64,
    /// AC load seen by a travelling wave. None means uncharacterised.
    pub termination_ohms: Option<f64>,
    pub reflection_limit: f64,
    pub pair: Option<PairLimits>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Driver {
    pub pin: String,
    pub vol_v: f64,
    pub voh_v: f64,
    pub sink_ma: f64,
    pub delay_ns: f64,
    /// An actively driven edge has its own output resistance. A released
    /// open-drain edge has only the pull-ups.
    pub source_ohms: Option<f64>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub driver: Driver,
    pub inputs: Vec<Input>,
    pub extra_pull_ohms: Vec<f64>,
    pub budget_ns: Option<f64>,
    pub fast: Option<Fast>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub lines: Vec<String>,
    pub failures: Vec<String>,
    pub unresolved: Vec<String>,
    pub rise_ns: f64,
    pub comparison_ns: Option<f64>,
    pub margin_ns: Option<f64>,
}
impl Report {
    pub fn text(&self, query: &str) -> String {
        let mut lines = vec![
            if !self.failures.is_empty() {
                "Fail"
            } else if !self.unresolved.is_empty() {
                "Unresolved"
            } else {
                "Pass within the stated model"
            }
            .to_string(),
        ];
        lines.extend(self.failures.iter().map(|f| format!("Failed · {f}")));
        lines.extend(self.unresolved.iter().map(|f| format!("Unknown · {f}")));
        if !self.unresolved.is_empty() || !self.failures.is_empty() {
            lines.push("Inspect a waveform at each receiver or measure the line before accepting this link.".into());
        }
        lines.extend(self.lines.iter().filter(|s| s.contains(query)).cloned());
        lines.join("\n")
    }
    fn check(&mut self, what: &str, v: f64, max: f64, unit: &str) {
        let line = format!(
            "{what} {v:.5} {unit} · maximum {max:.5} · margin {:+.5} {unit}",
            max - v
        );
        if !v.is_finite() || v > max {
            self.failures.push(line.clone())
        }
        self.lines.push(line)
    }
}
fn positive(x: f64) -> bool {
    x.is_finite() && x > 0.
}
fn nonnegative(x: f64) -> bool {
    x.is_finite() && x >= 0.
}
impl Line {
    pub fn validate(&self) -> Result<(), String> {
        let d = &self.driver;
        if d.pin.trim().is_empty()
            || !nonnegative(d.vol_v)
            || !positive(d.voh_v)
            || d.vol_v >= d.voh_v
            || !positive(d.sink_ma)
            || !nonnegative(d.delay_ns)
            || d.source_ohms.is_some_and(|x| !positive(x))
            || self.budget_ns.is_some_and(|x| !positive(x))
        {
            return Err("Give ordered driver levels, rated sink current, nonnegative delay and positive optional limits".into());
        }
        if self.inputs.is_empty()
            || self.inputs.len() > 256
            || self.extra_pull_ohms.len() > 128
            || !self.extra_pull_ohms.iter().copied().all(positive)
        {
            return Err(
                "Give 1 to 256 receiver loads and at most 128 positive extra pull-ups".into(),
            );
        }
        let mut names = BTreeSet::from([&d.pin]);
        for rx in &self.inputs {
            if !nonnegative(rx.vil_v)
                || !positive(rx.vih_v)
                || rx.vil_v >= rx.vih_v
                || !nonnegative(rx.pf)
                || rx.pin.trim().is_empty()
                || !names.insert(&rx.pin)
            {
                return Err(format!(
                    "Review receiver {}. Use unique pins, VIL below VIH and nonnegative capacitance.",
                    rx.pin
                ));
            }
        }
        if let Some(f) = &self.fast {
            if !positive(f.ohms)
                || !nonnegative(f.tolerance_ohms)
                || f.tolerance_ohms >= f.ohms
                || !f.reflection_limit.is_finite()
                || !(0.0..=1.0).contains(&f.reflection_limit)
                || f.termination_ohms.is_some_and(|x| !nonnegative(x))
            {
                return Err("Check target impedance, tolerance, termination and a reflection limit from 0 to 1".into());
            }
            if let Some(p) = &f.pair
                && (p.net.is_empty()
                    || !positive(p.gap_mm)
                    || !(0.0..=100.).contains(&p.coupled_min_percent)
                    || !nonnegative(p.skew_max_mm)
                    || !nonnegative(p.skew_max_ps))
            {
                return Err(
                    "Check pair name, positive gap, coupled percentage and nonnegative skew bounds"
                        .into(),
                );
            }
        }
        Ok(())
    }
    pub fn terminals(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.driver.pin.as_str()).chain(self.inputs.iter().map(|r| r.pin.as_str()))
    }
}
/// Compare the closed form against a detailed group from the electrical solver.
/// For sub-microsecond edges, stretch both the time axis and C by the
/// same factor so the 1 ns solver clock resolves the crossings. This similarity
/// transform is valid here only for a constant drive and a single linear RC.
fn waveform(r: f64, farads: f64, lo: f64, hi: f64) -> Result<f64, String> {
    let tau = r * farads * 1e9;
    let scale = (4096. / tau).max(1.);
    if !(1e-6..=1e11).contains(&tau) {
        return Err("RC outside comparison range".into());
    }
    let mut solver = Occurrence::resume_dc_capacity(
        Boundary {
            writer: 1,
            revision: 1,
            time_ns: 0,
            storage: lo,
            deadline_ns: None,
            delivered: 0,
        },
        r,
        hi,
        farads * scale,
    )
    .map_err(|e| format!("RC circuit setup {e:?}"))?;
    let step = (tau * scale / 256.).round() as u64;
    let mut found = vec![];
    let mut previous = lo;
    for i in 1..=512 {
        let t = i * step;
        solver
            .advance(t)
            .map_err(|e| format!("RC transient {e:?}"))?;
        let now = solver.boundary().storage;
        for level in [lo + 0.3 * (hi - lo), lo + 0.7 * (hi - lo)] {
            if previous < level && now >= level {
                found.push(
                    ((t - step) as f64 + step as f64 * (level - previous) / (now - previous))
                        / scale,
                );
            }
        }
        if found.len() == 2 {
            return Ok(found[1] - found[0]);
        }
        previous = now;
    }
    Err("The detailed circuit did not reach both thresholds".into())
}

fn routed(result: &mut Report, route: &Route, fast: Option<&Fast>) {
    result.lines.push(format!(
        "{} · {:.4} mm · homogeneous dielectric flight estimate {} ns",
        route.net,
        route.length_mm,
        shown(route.flight_ns)
    ));
    result
        .unresolved
        .extend(route.issues.iter().map(|e| format!("{} · {e}", route.net)));
    for span in &route.spans {
        let id = format!(
            "{} {} {} · {:?} to {:?} nm",
            route.net, span.layer, span.id, span.from, span.to
        );
        let plane = span.plane.as_deref().unwrap_or("no return plane");
        for gap in &span.gaps {
            let route=gap.detour.map(|(p,extra)|format!("same-plane return must detour at least {extra:.6} mm extra · nearest bisector crossing {p:?} nm"))
                .unwrap_or_else(||"no return crossing on this plane".into());
            result.unresolved.push(format!(
                "{id} · {plane} gap {:?} to {:?} nm · {route}",
                gap.from, gap.to
            ));
        }
        match &span.z_ohm {
            Err(why) => result
                .unresolved
                .push(format!("{id} · {plane} · impedance {why}")),
            Ok(z) if !positive(*z) => result.unresolved.push(format!("{id} · invalid impedance")),
            Ok(z) => {
                result
                    .lines
                    .push(format!("{id} · {plane} · single-ended Z₀ {z:.4} Ω"));
                if let Some(f) = fast {
                    result.check(
                        &format!("{id} · |Z₀ − {} Ω|", f.ohms),
                        (*z - f.ohms).abs(),
                        f.tolerance_ohms,
                        "Ω",
                    );
                    if let Some(term) = f.termination_ohms {
                        result.check(
                            &format!("{id} · {term} Ω load |Γ|"),
                            ((term - *z) / (term + *z)).abs(),
                            f.reflection_limit,
                            "",
                        )
                    }
                }
            }
        }
    }
}
fn shown(x: Option<f64>) -> String {
    x.map(|x| format!("{x:.4}"))
        .unwrap_or_else(|| "unknown".into())
}
/// Compare each receiver independently. Flight delay of a board comes from its
/// stack, never from adding the bench estimate a second time.
pub fn compare(
    line: &Line,
    timing: &TimingLimit,
    flight_ns: Option<f64>,
    routes: Option<&(Route, Option<Pair>)>,
) -> Result<Report, String> {
    line.validate()?;
    if !positive(timing.pull_up_ohms)
        || !positive(timing.load_farads)
        || timing.max_rise_s.is_some_and(|v| !positive(v))
        || flight_ns.is_some_and(|v| !nonnegative(v))
    {
        return Err("Invalid saved timing or propagation data".into());
    }
    let d = &line.driver;
    let pull =
        1. / (1. / timing.pull_up_ohms + line.extra_pull_ohms.iter().map(|v| 1. / v).sum::<f64>());
    let r = 1. / (1. / pull + d.source_ohms.map_or(0., |v| 1. / v));
    let c = timing.load_farads + line.inputs.iter().map(|v| v.pf * 1e-12).sum::<f64>();
    let rise_ns = super::rise_30_70(r, c) * 1e9;
    let tau = r * c * 1e9;
    if !positive(rise_ns) || !positive(tau) || !positive(pull) {
        return Err("Review the resistance or capacitance range".into());
    }
    let margin_ns = timing.max_rise_s.map(|s| s * 1e9 - rise_ns);
    let mut result = Report {
        rise_ns,
        comparison_ns: None,
        margin_ns,
        failures: vec![],
        unresolved: vec![],
        lines: vec![
            format!(
                "{} · {} VOL max {} V, VOH min {} V, drive {} mA · delay {} ns",
                timing.link, d.pin, d.vol_v, d.voh_v, d.sink_ma, d.delay_ns
            ),
            format!(
                "{} Ω pull-up plus {:?} Ω in parallel · effective pull-up {pull:.5} Ω · drive {} Ω · edge {r:.5} Ω",
                timing.pull_up_ohms,
                line.extra_pull_ohms,
                shown(d.source_ohms)
            ),
            format!(
                "Line {:.4} pF · {} receivers · bus {:.4} pF · 30–70% rise {rise_ns:.4} ns · rise margin {} ns",
                timing.load_farads * 1e12,
                line.inputs.len(),
                c * 1e12,
                shown(margin_ns)
            ),
        ],
    };
    result.check(
        "Low-state pull-up current",
        (d.voh_v - d.vol_v) * 1e3 / pull,
        d.sink_ma,
        "mA",
    );
    match timing.max_rise_s {
        Some(s) => result.check("Rise", rise_ns, s * 1e9, "ns"),
        None => result
            .unresolved
            .push("Rise margin unknown. No timing limit.".into()),
    }
    match waveform(r, c, d.vol_v, d.voh_v) {
        Ok(v) => {
            result.comparison_ns = Some(v);
            result.lines.push(format!(
                "Detailed linear RC 30–70% {v:.4} ns · deviation {:.5} ns",
                (v - rise_ns).abs()
            ));
            if (v - rise_ns).abs() > 1. {
                result
                    .unresolved
                    .push("RC and detailed solver disagree by over 1 ns".into())
            }
        }
        Err(e) => result.unresolved.push(e),
    }
    let flight = match routes {
        Some((a, pair)) => {
            routed(&mut result, a, line.fast.as_ref());
            if let Some(pair) = pair {
                routed(&mut result, &pair.second, line.fast.as_ref());
                if let Some(spec) = line.fast.as_ref().and_then(|f| f.pair.as_ref()) {
                    result.check("Length skew", pair.skew_mm, spec.skew_max_mm, "mm");
                    if let Some(skew) = pair.skew_ps {
                        result.check("Estimated delay skew", skew, spec.skew_max_ps, "ps")
                    } else {
                        result.unresolved.push("Delay skew is unknown".into())
                    }
                    result.lines.push(format!(
                        "Geometric coupling within {} mm · {:.4}% · required {:.4}% minimum",
                        spec.gap_mm, pair.coupled_percent, spec.coupled_min_percent
                    ));
                    if pair.coupled_percent < spec.coupled_min_percent {
                        result
                            .failures
                            .push("Coupled length below requirement".into())
                    }
                    result.unresolved.push("Check coupled impedance and crosstalk by waveform or measurement. Geometric overlap measures length only.".into());
                }
            }
            a.flight_ns
        }
        None => flight_ns,
    };
    if let Some(f) = &line.fast {
        if routes.is_none() {
            result
                .unresolved
                .push("Fast-link requirements need a routed board or measured waveform".into())
        }
        if f.termination_ohms.is_none() {
            result.unresolved.push("Unspecified AC termination".into())
        }
    }
    if flight.is_none() {
        result.unresolved.push("Missing propagation delay".into())
    }
    if line.budget_ns.is_none() {
        result
            .unresolved
            .push("Missing data-valid timing budget".into())
    }
    if flight.is_some_and(|f| 2. * f >= rise_ns) {
        result.unresolved.push(
            "The round trip exceeds the rise time. Resolve reflections with a distributed model."
                .into(),
        )
    }
    for rx in &line.inputs {
        let low = rx.vil_v - d.vol_v;
        let high = d.voh_v - rx.vih_v;
        result.lines.push(format!(
            "{} · {:.4} pF · VIL {} V, VIH {} V · low/high margins {low:+.4} V, {high:+.4} V",
            rx.pin, rx.pf, rx.vil_v, rx.vih_v
        ));
        if low < 0. || high <= 0. {
            result
                .failures
                .push(format!("{} falls outside the driven levels", rx.pin));
            continue;
        }
        let threshold = tau * ((d.voh_v - d.vol_v) / high).ln();
        let valid = flight.map(|f| f + d.delay_ns + threshold);
        result.lines.push(format!(
            "{} · rising VIH at {threshold:.5} ns · flight {} ns · arrival {} ns",
            rx.pin,
            shown(flight),
            shown(valid)
        ));
        if let (Some(max), Some(v)) = (line.budget_ns, valid) {
            result.check(&format!("{} arrival", rx.pin), v, max, "ns")
        }
    }
    Ok(result)
}
