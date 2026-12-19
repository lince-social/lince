//! Differential pairs and length constraints, read from the project's `.kicad_dru` the way
//! KiCad reads them, and measured on the routed copper.
//!
//! **What is read.** A rule whose condition is exactly `A.NetName == 'X'` gives net `X` its
//! `length` bounds. A rule whose condition is exactly `A.inDiffPair('X')` makes the pair of `X`:
//! the nets `XP` and `XN`, or `X+` and `X-`, as KiCad pairs them, with its `diff_pair_gap`,
//! `diff_pair_uncoupled`, `skew` and `length` bounds. Values are millimetres or mils. Anything
//! else among those kinds (a wildcard, a compound condition, a unit not read here, a pair whose
//! two nets the board lacks) is listed in [`Constraints::unread`], never silently dropped.
//!
//! **What is measured.** A net's length is the length of its tracks. Two tracks of a pair are
//! coupled where they run parallel on one copper layer no farther apart than the pair's coupling
//! gap (its `diff_pair_gap` max, else its opt, else twice its min); the uncoupled length of the
//! pair is the longer of its two nets' track length outside every coupled stretch.
use super::{Finding, Object, Report, Rule};
use crate::kicad::rules::{ConstraintKind, Rule as KicadRule};
use crate::routing::Layers;
use crate::{Design, Id, Point, Result, Shape};
use std::collections::{BTreeMap, BTreeSet};

/// A net's length bounds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LengthRule {
    /// The `.kicad_dru` rule that states it.
    pub rule: String,
    pub net: String,
    pub min: Option<i64>,
    pub max: Option<i64>,
}

/// A differential pair and its bounds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffPair {
    /// The `.kicad_dru` rule that states it.
    pub rule: String,
    pub positive: String,
    pub negative: String,
    /// The least edge-to-edge gap between its two nets' tracks.
    pub min_gap: Option<i64>,
    /// The farthest apart two of its tracks may run and still count as coupled.
    pub coupling: Option<i64>,
    pub max_uncoupled: Option<i64>,
    pub max_skew: Option<i64>,
    /// Bounds on each net's length.
    pub min_length: Option<i64>,
    pub max_length: Option<i64>,
}

/// The constraints a project states.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Constraints {
    pub lengths: Vec<LengthRule>,
    pub pairs: Vec<DiffPair>,
    /// What was stated and not read, each naming its rule and why.
    pub unread: Vec<String>,
}

/// Which bound of a constraint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Bound {
    Min,
    Opt,
    Max,
}

/// A length as a `.kicad_dru` writes it: millimetres by default, `mm` or `mil` suffixed.
fn length(text: &str) -> std::result::Result<i64, String> {
    let text = text.trim();
    if let Some(mils) = text.strip_suffix("mils").or_else(|| text.strip_suffix("mil")) {
        let value: f64 = mils
            .trim()
            .parse()
            .map_err(|_| format!("{text:?} is not a length"))?;
        return Ok((value * 25_400.0).round() as i64);
    }
    let mm = text.strip_suffix("mm").unwrap_or(text).trim();
    crate::kicad::mm_to_nm(mm, "a rule bound")
}

/// The quoted name in `head'NAME')` or `head"NAME")`, the whole condition being exactly that.
fn quoted_call<'a>(condition: &'a str, head: &str, close: &str) -> Option<&'a str> {
    let rest = condition.trim().strip_prefix(head)?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    let rest = &rest[1..];
    let end = rest.find(quote)?;
    (rest[end + 1..].trim() == close).then_some(&rest[..end])
}

impl Constraints {
    /// The length and pair constraints of `rules`, against the net names the board carries.
    pub fn read(rules: &[KicadRule], nets: &BTreeSet<String>) -> Self {
        let mut out = Self::default();
        let wanted = |k: Option<ConstraintKind>| {
            matches!(
                k,
                Some(
                    ConstraintKind::Length
                        | ConstraintKind::Skew
                        | ConstraintKind::DiffPairGap
                        | ConstraintKind::DiffPairUncoupled
                )
            )
        };
        for rule in rules {
            if !rule.constraints.iter().any(|c| wanted(c.kind)) {
                continue;
            }
            let condition = rule.condition.as_deref().unwrap_or("");
            let net = quoted_call(condition, "A.NetName ==", "");
            let pair = quoted_call(condition, "A.inDiffPair(", ")");
            let unread = |why: String| format!("rule {:?}: {why}", rule.name);
            if net.is_none() && pair.is_none() {
                out.unread.push(unread(format!(
                    "the condition {condition:?} is read only as A.NetName == 'X' or A.inDiffPair('X')"
                )));
                continue;
            }
            if rule.layer.is_some() {
                out.unread.push(unread("a rule limited to a layer is not read here".to_owned()));
                continue;
            }
            // Every bound of the kinds read here, as nanometres.
            let mut bounds: BTreeMap<(ConstraintKind, Bound), i64> = BTreeMap::new();
            let mut refused = None;
            for c in &rule.constraints {
                let Some(kind) = c.kind.filter(|k| wanted(Some(*k))) else {
                    continue;
                };
                for (which, value) in &c.bounds {
                    let which = match which.as_str() {
                        "min" => Bound::Min,
                        "opt" => Bound::Opt,
                        "max" => Bound::Max,
                        _ => continue,
                    };
                    match length(value) {
                        Ok(nm) => {
                            bounds.insert((kind, which), nm);
                        }
                        Err(why) => refused = Some(why),
                    }
                }
            }
            if let Some(why) = refused {
                out.unread.push(unread(why));
                continue;
            }
            let get = |kind: ConstraintKind, which: Bound| bounds.get(&(kind, which)).copied();
            if let Some(net) = net {
                if net.contains(['*', '?']) {
                    out.unread.push(unread(format!("the net pattern {net:?} is not read here")));
                } else if !nets.contains(net) {
                    out.unread.push(unread(format!("the board has no net {net}")));
                } else {
                    out.lengths.push(LengthRule {
                        rule: rule.name.clone(),
                        net: net.to_owned(),
                        min: get(ConstraintKind::Length, Bound::Min),
                        max: get(ConstraintKind::Length, Bound::Max),
                    });
                }
                continue;
            }
            let Some(base) = pair else { continue };
            if base.contains(['*', '?']) {
                out.unread.push(unread(format!("the pair pattern {base:?} is not read here")));
                continue;
            }
            let found = [("P", "N"), ("+", "-")]
                .into_iter()
                .map(|(p, n)| (format!("{base}{p}"), format!("{base}{n}")))
                .find(|(p, n)| nets.contains(p) && nets.contains(n));
            let Some((positive, negative)) = found else {
                out.unread.push(unread(format!(
                    "the board has no pair {base}P and {base}N, or {base}+ and {base}-"
                )));
                continue;
            };
            let gap = |which: Bound| get(ConstraintKind::DiffPairGap, which);
            out.pairs.push(DiffPair {
                rule: rule.name.clone(),
                positive,
                negative,
                min_gap: gap(Bound::Min),
                coupling: gap(Bound::Max).or_else(|| gap(Bound::Opt)).or_else(|| gap(Bound::Min).map(|m| 2 * m)),
                max_uncoupled: get(ConstraintKind::DiffPairUncoupled, Bound::Max),
                max_skew: get(ConstraintKind::Skew, Bound::Max),
                min_length: get(ConstraintKind::Length, Bound::Min),
                max_length: get(ConstraintKind::Length, Bound::Max),
            });
        }
        out
    }
}

/// One track of a net, for measuring.
struct Run {
    id: Id,
    a: Point,
    b: Point,
    width: i64,
    layer: usize,
}

impl Run {
    fn length(&self) -> f64 {
        ((self.b[0] - self.a[0]) as f64).hypot((self.b[1] - self.a[1]) as f64)
    }
}

fn runs(design: &Design, layers: &Layers, net: Id) -> Vec<Run> {
    design
        .board
        .copper
        .iter()
        .filter(|(_, c)| c.net == net)
        .filter_map(|(&id, c)| match &c.shape {
            Shape::Track { end, width, .. } => Some(Run {
                id,
                a: c.at,
                b: *end,
                width: *width,
                layer: layers.span_of(id, &c.shape).0,
            }),
            _ => None,
        })
        .collect()
}

fn distance_to(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = ((b[0] - a[0]) as f64, (b[1] - a[1]) as f64);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        ((((p[0] - a[0]) as f64) * dx + ((p[1] - a[1]) as f64) * dy) / len2).clamp(0.0, 1.0)
    };
    ((p[0] - a[0]) as f64 - t * dx).hypot((p[1] - a[1]) as f64 - t * dy)
}

/// The edge-to-edge gap between two tracks on one layer, and where it is least.
fn gap(r: &Run, s: &Run) -> (f64, Point) {
    let candidates = [
        (distance_to(r.a, s.a, s.b), r.a),
        (distance_to(r.b, s.a, s.b), r.b),
        (distance_to(s.a, r.a, r.b), s.a),
        (distance_to(s.b, r.a, r.b), s.b),
    ];
    let (d, at) = candidates
        .into_iter()
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .unwrap_or((0.0, r.a));
    (d - (r.width + s.width) as f64 / 2.0, at)
}

/// How much of `r` runs beside `s`: the length of `r`'s projection onto `s` when the two are
/// parallel, zero otherwise.
fn beside(r: &Run, s: &Run) -> f64 {
    let (rl, sl) = (r.length(), s.length());
    if rl == 0.0 || sl == 0.0 {
        return 0.0;
    }
    let u = [(s.b[0] - s.a[0]) as f64 / sl, (s.b[1] - s.a[1]) as f64 / sl];
    let v = [(r.b[0] - r.a[0]) as f64 / rl, (r.b[1] - r.a[1]) as f64 / rl];
    if (u[0] * v[1] - u[1] * v[0]).abs() > 1e-3 {
        return 0.0;
    }
    let along = |p: Point| ((p[0] - s.a[0]) as f64) * u[0] + ((p[1] - s.a[1]) as f64) * u[1];
    let (r0, r1) = (along(r.a).min(along(r.b)), along(r.a).max(along(r.b)));
    (r1.min(sl) - r0.max(0.0)).max(0.0)
}

fn finding(rule: Rule, runs: &[&Run], at: Point, measured: f64, limit: Option<i64>) -> Finding {
    let mut objects: Vec<Object> = runs.iter().map(|r| Object::Copper(r.id)).collect();
    objects.sort();
    objects.dedup();
    Finding {
        rule,
        objects,
        location: at,
        measured_nm: Some(measured),
        limit_nm: limit,
        nets: Vec::new(),
        waiver: None,
    }
}

/// The length and pair findings of `constraints` on `design`, added to `report`; and every pair
/// track with no reference plane beside it, from `references`.
pub(super) fn check(
    design: &Design,
    layers: &Layers,
    constraints: &Constraints,
    references: &[super::stack::Reference],
    report: &mut Report,
) -> Result<()> {
    let ids: BTreeMap<&str, Id> = design.nets.iter().map(|(id, n)| (n.name.as_str(), *id)).collect();
    let mut out = Vec::new();
    let bounded = |net: &str, min: Option<i64>, max: Option<i64>, out: &mut Vec<Finding>| -> f64 {
        let Some(&id) = ids.get(net) else { return 0.0 };
        let tracks = runs(design, layers, id);
        let total: f64 = tracks.iter().map(Run::length).sum();
        let all: Vec<&Run> = tracks.iter().collect();
        let at = tracks.first().map_or([0, 0], |r| r.a);
        if let Some(min) = min.filter(|m| total < *m as f64) {
            out.push(finding(Rule::Length, &all, at, total, Some(min)));
        }
        if let Some(max) = max.filter(|m| total > *m as f64) {
            out.push(finding(Rule::Length, &all, at, total, Some(max)));
        }
        total
    };
    for rule in &constraints.lengths {
        bounded(&rule.net, rule.min, rule.max, &mut out);
    }
    for pair in &constraints.pairs {
        let lp = bounded(&pair.positive, pair.min_length, pair.max_length, &mut out);
        let ln = bounded(&pair.negative, pair.min_length, pair.max_length, &mut out);
        let (Some(&p), Some(&n)) = (ids.get(pair.positive.as_str()), ids.get(pair.negative.as_str())) else {
            continue;
        };
        let (ps, ns) = (runs(design, layers, p), runs(design, layers, n));
        let both: Vec<&Run> = ps.iter().chain(&ns).collect();
        let at = both.first().map_or([0, 0], |r| r.a);
        if let Some(max) = pair.max_skew
            && (lp - ln).abs() > max as f64
        {
            out.push(finding(Rule::Skew, &both, at, (lp - ln).abs(), Some(max)));
        }
        let mut coupled_p = vec![0.0_f64; ps.len()];
        let mut coupled_n = vec![0.0_f64; ns.len()];
        for (i, r) in ps.iter().enumerate() {
            for (j, s) in ns.iter().enumerate().filter(|(_, s)| s.layer == r.layer) {
                let (g, where_) = gap(r, s);
                if let Some(min) = pair.min_gap
                    && g < min as f64
                {
                    out.push(finding(Rule::DiffPairGap, &[r, s], where_, g, Some(min)));
                }
                if pair.coupling.is_some_and(|c| g <= c as f64) {
                    coupled_p[i] = coupled_p[i].max(beside(r, s));
                    coupled_n[j] = coupled_n[j].max(beside(s, r));
                }
            }
        }
        if let Some(max) = pair.max_uncoupled {
            let apart_p = lp - coupled_p.iter().sum::<f64>();
            let apart_n = ln - coupled_n.iter().sum::<f64>();
            let apart = apart_p.max(apart_n).max(0.0);
            if apart > max as f64 {
                out.push(finding(Rule::DiffPairUncoupled, &both, at, apart, Some(max)));
            }
        }
        let pair_ids: BTreeSet<Id> = both.iter().map(|r| r.id).collect();
        for r in references.iter().filter(|r| pair_ids.contains(&r.id)) {
            if r.above.is_none() && r.below.is_none() {
                let run = both.iter().find(|t| t.id == r.id).copied();
                let at = run.map_or(at, |t| t.a);
                out.push(Finding {
                    rule: Rule::Reference,
                    objects: vec![Object::Copper(r.id)],
                    location: at,
                    measured_nm: None,
                    limit_nm: None,
                    nets: Vec::new(),
                    waiver: None,
                });
            }
        }
    }
    for f in out {
        if report.findings.len() >= 65536 {
            return Err("diagnostic budget exhausted; check incomplete".into());
        }
        report.findings.push(f);
    }
    Ok(())
}
