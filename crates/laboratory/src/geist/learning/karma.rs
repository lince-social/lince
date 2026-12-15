//! Compile the bounded hinge law to a proven Karma program. The prepared
//! synchronous form uses Karma's exact decimal operations directly. It has no
//! dependency on demonstrations, an inference runtime or a live Record.
use super::{Report, package};
use crate::geist::runtime::{Decision, Motion, Policy, Torque};
use lince_karma::{
    BinaryOperator as Op, CandidateRoute, DecimalPrecision, DecimalValue, EvaluationLimits,
    ExpressionAst as Expr, FrozenEvaluationContext, InputBinding, InputSource, LiteralValue,
    LocalId, NodeAst, NodeOperation, OutputRef, ParameterDefinition, PortContract, ProgramAst,
    ProgramSchema, ProofStatus, Rounding, Sensitivity, Slug, ValueType, evaluate_program,
    prove_program,
};
use serde::{Deserialize, Serialize};

const SCALE: u8 = 6;
const UNITS: f64 = 1_000_000.0;
const LIMIT: i128 = 500_000;

mod distillation;
pub mod offline;
pub use distillation::distill_trained;

fn quantize(x: f64) -> Option<DecimalValue> {
    if x.abs() <= 100.0 {
        DecimalValue::from_mantissa(SCALE, (x * UNITS).round_ties_even() as i128).ok()
    } else {
        None
    }
}

fn id(name: &str) -> LocalId {
    LocalId::new(name).expect("static hinge identifier")
}

fn output(name: &str) -> OutputRef {
    OutputRef {
        node: id(name),
        port: id("value"),
    }
}

fn bind(name: &str, ty: ValueType) -> InputBinding {
    InputBinding {
        source: output(name),
        expected_type: ty,
    }
}

fn port(ty: ValueType) -> PortContract {
    PortContract {
        value_type: ty,
        sensitivity: Sensitivity::Private,
        freshness: None,
    }
}

fn input(name: &str) -> Expr {
    Expr::Input { input: id(name) }
}

fn literal(value: DecimalValue) -> Expr {
    Expr::Literal {
        value: LiteralValue::Decimal { value },
    }
}

fn binary(op: Op, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        operator: op,
        left: Box::new(lhs),
        right: Box::new(rhs),
        precision: (op == Op::Multiply).then_some(DecimalPrecision {
            scale: SCALE,
            rounding: Rounding::HalfEven,
            result_unit: None,
        }),
    }
}

fn saturation() -> Expr {
    let bound = |m| literal(DecimalValue::from_mantissa(SCALE, m).expect("fixed bound"));
    Expr::If {
        condition: Box::new(binary(Op::Less, input("raw"), bound(-LIMIT))),
        then_value: Box::new(bound(-LIMIT)),
        else_value: Box::new(Expr::If {
            condition: Box::new(binary(Op::Less, bound(LIMIT), input("raw"))),
            then_value: Box::new(bound(LIMIT)),
            else_value: Box::new(input("raw")),
        }),
    }
}

fn program(k: DecimalValue, c: DecimalValue, wind: bool) -> ProgramAst {
    let decimal = ValueType::Decimal { scale: SCALE };
    let zero = LiteralValue::Decimal {
        value: quantize(0.0).expect("zero"),
    };
    let mut inputs = vec![
        ("theta", decimal.clone(), zero.clone()),
        ("omega", decimal.clone(), zero.clone()),
        (
            "active",
            ValueType::Bool,
            LiteralValue::Bool { value: false },
        ),
    ];
    if wind {
        inputs.push(("wind", decimal.clone(), zero));
    }
    let mut p = ProgramAst {
        schema: ProgramSchema::V1,
        slug: Slug::new("geist.hinge").expect("static hinge slug"),
        purpose: "Propose simulated hinge torque in N m for one 20 ms interval".into(),
        tags: Default::default(),
        parameters: Default::default(),
        nodes: Default::default(),
        outputs: [(id("proposal"), output("route"))].into(),
        required_capabilities: Default::default(),
    };
    for (name, ty, default) in inputs {
        p.parameters.insert(
            id(name),
            ParameterDefinition {
                value_type: ty.clone(),
                default,
                mutable: true,
            },
        );
        p.nodes.insert(
            id(name),
            NodeAst {
                inputs: Default::default(),
                outputs: [(id("value"), port(ty))].into(),
                operation: NodeOperation::Input {
                    source: InputSource::Parameter {
                        parameter: id(name),
                    },
                    output: id("value"),
                },
            },
        );
    }
    let mut raw = binary(
        Op::Subtract,
        binary(
            Op::Multiply,
            literal(k.checked_neg().expect("bounded gain")),
            input("theta"),
        ),
        binary(Op::Multiply, literal(c), input("omega")),
    );
    if wind {
        raw = binary(Op::Subtract, raw, input("wind"));
    }
    let mut sources = vec!["theta", "omega"];
    if wind {
        sources.push("wind");
    }
    for (name, expression, fields) in [("raw", raw, sources), ("limit", saturation(), vec!["raw"])]
    {
        p.nodes.insert(
            id(name),
            NodeAst {
                inputs: fields
                    .into_iter()
                    .map(|s| (id(s), bind(s, decimal.clone())))
                    .collect(),
                outputs: [(id("value"), port(decimal.clone()))].into(),
                operation: NodeOperation::Derive {
                    expressions: [(id("value"), expression)].into(),
                },
            },
        );
    }
    let template = Slug::new("geist.hinge-torque").expect("static candidate template");
    let ty = ValueType::Candidate {
        route: CandidateRoute::Recommend,
        template: template.clone(),
        fields: [(id("torque"), decimal.clone())].into(),
    };
    p.nodes.insert(
        id("route"),
        NodeAst {
            inputs: [
                (id("condition"), bind("active", ValueType::Bool)),
                (id("torque"), bind("limit", decimal)),
            ]
            .into(),
            outputs: [(
                id("value"),
                port(ValueType::Datum {
                    value: Box::new(ty),
                }),
            )]
            .into(),
            operation: NodeOperation::RouteCandidate {
                condition: id("condition"),
                output: id("value"),
                route: CandidateRoute::Recommend,
                template,
                fields: [(id("torque"), id("torque"))].into(),
            },
        },
    );
    p
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub k_nm_per_rad: f64,
    pub c_nm_s_per_rad: f64,
    pub reads_wind_nm: bool,
    pub period_ns: u64,
    pub program: ProgramAst,
}

impl Rule {
    pub fn prepare(&self) -> Result<Controller, String> {
        let controller =
            Controller::new(self.k_nm_per_rad, self.c_nm_s_per_rad, self.reads_wind_nm)?;
        if self.period_ns != super::swing::PERIOD_NS
            || controller.rule.program != self.program
            || controller.rule.k_nm_per_rad.to_bits() != self.k_nm_per_rad.to_bits()
            || controller.rule.c_nm_s_per_rad.to_bits() != self.c_nm_s_per_rad.to_bits()
        {
            return Err("unexpected rule program, gain precision or decision interval".into());
        }
        Ok(controller)
    }
}

#[derive(Clone, Debug)]
pub struct Controller {
    k: DecimalValue,
    c: DecimalValue,
    rule: Rule,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub motion: Motion,
    pub wind_nm: Option<f64>,
    pub active: bool,
    pub age_ns: u64,
}

impl Policy<Sample, Torque> for Controller {
    type Memory = ();
    type Error = &'static str;

    fn decide(&self, s: &Sample, _: &mut ()) -> Result<Decision<Torque>, Self::Error> {
        if !s.active || s.age_ns >= self.rule.period_ns {
            return Ok(Decision::Pass);
        }
        Ok(self
            .torque(s.motion.angle, s.motion.rate, s.wind_nm)
            .map_or(Decision::Pass, |u| Decision::Apply(Torque(u))))
    }
}

impl Controller {
    pub fn new(k: f64, c: f64, wind: bool) -> Result<Self, String> {
        if !(0.0..=20.0).contains(&k) || !(0.0..=20.0).contains(&c) {
            return Err("unbounded hinge gain".into());
        }
        let k = quantize(k).ok_or("invalid proportional gain")?;
        let c = quantize(c).ok_or("invalid damping gain")?;
        let program = program(k, c, wind);
        let proof = prove_program(&program);
        if proof.status != ProofStatus::Accepted {
            return Err(format!("hinge proof rejected {:?}", proof.issues));
        }
        let controller = Self {
            k,
            c,
            rule: Rule {
                k_nm_per_rad: k.to_f64(),
                c_nm_s_per_rad: c.to_f64(),
                reads_wind_nm: wind,
                period_ns: super::swing::PERIOD_NS,
                program,
            },
        };
        for (q, w, d) in [
            (0.0, 0.0, 0.0),
            (0.1, 0.2, 0.05),
            (1.0, 0.0, 0.0),
            (-1.0, 0.0, 0.0),
            (0.0, 0.0, 0.499999),
            (0.0, 0.0, 0.5),
            (0.0, 0.0, 0.500001),
        ] {
            let expected = controller.evaluate(q, w, Some(d), true)?;
            if expected.is_none() || controller.torque(q, w, Some(d)) != expected {
                return Err("synchronous form disagrees with Karma".into());
            }
        }
        if controller.evaluate(0.0, 0.0, Some(0.0), false)?.is_some() {
            return Err("inactive rule produced a candidate".into());
        }
        Ok(controller)
    }

    pub fn rule(&self) -> &Rule {
        &self.rule
    }

    /// Only describe dependencies after preparing the exact executable.
    /// A teacher, its weights and demonstrations stay in study history.
    pub fn dependencies(&self) -> serde_json::Value {
        let mut inputs = serde_json::json!({"theta":"rad","omega":"rad/s","active":"boolean"});
        if self.rule.reads_wind_nm {
            inputs["wind"] = serde_json::json!("N·m");
        }
        serde_json::json!({
            "schema":self.rule.program.schema,
            "runtime":"lince-karma",
            "inputs":inputs,
            "decimal_places":SCALE,
            "max_absolute_input":100,
            "rounding":"half-even",
            "period_ns":self.rule.period_ns,
            "max_sample_age_exclusive_ns":self.rule.period_ns,
            "invalid_or_inactive":"pass",
            "proposal":{"template":"geist.hinge-torque","limit_nm":LIMIT as f64 / UNITS,
                "duration_ns":self.rule.period_ns,"requires":"simulated hinge torque grant"},
            "external_resources":[],
            "required_capabilities":self.rule.program.required_capabilities,
        })
    }

    /// Offline proof evaluator. Candidates remain local recommendations.
    pub fn evaluate(
        &self,
        theta: f64,
        omega: f64,
        wind: Option<f64>,
        active: bool,
    ) -> Result<Option<f64>, String> {
        let mut context = FrozenEvaluationContext::default();
        context
            .parameter_values
            .insert(id("active"), LiteralValue::Bool { value: active });
        for (name, input) in [
            ("theta", Some(theta)),
            ("omega", Some(omega)),
            ("wind", wind),
        ] {
            if name == "wind" && !self.rule.reads_wind_nm {
                continue;
            }
            let Some(value) = input.and_then(quantize) else {
                return Ok(None);
            };
            context
                .parameter_values
                .insert(id(name), LiteralValue::Decimal { value });
        }
        let r = evaluate_program(
            &self.rule.program,
            &context,
            EvaluationLimits {
                fuel: 128,
                max_expression_depth: 16,
            },
        )
        .map_err(|e| e.to_string())?;
        match r.outputs.get(&id("proposal")) {
            Some(LiteralValue::Datum { value: None, .. }) => Ok(None),
            Some(LiteralValue::Datum {
                value: Some(proposal),
                ..
            }) => {
                let LiteralValue::Candidate { fields, .. } = proposal.as_ref() else {
                    return Err("invalid simulated consequence".into());
                };
                match fields.get(&id("torque")) {
                    Some(LiteralValue::Decimal { value }) => Ok(Some(value.to_f64())),
                    _ => Err("invalid hinge candidate".into()),
                }
            }
            _ => Err("missing hinge proposal".into()),
        }
    }

    /// Checked arithmetic and rounding are shared with the decimal evaluator.
    /// The prepared binding owns the clock and may decline this proposal.
    pub fn torque(&self, theta: f64, omega: f64, wind: Option<f64>) -> Option<f64> {
        let proportional = self
            .k
            .checked_neg()?
            .mul_exact(quantize(theta)?, SCALE, Rounding::HalfEven)?
            .value;
        let damping = self
            .c
            .mul_exact(quantize(omega)?, SCALE, Rounding::HalfEven)?
            .value;
        let mut raw = proportional.checked_sub(damping)?;
        if self.rule.reads_wind_nm {
            raw = raw.checked_sub(quantize(wind?)?)?;
        }
        Some(raw.mantissa().clamp(-LIMIT, LIMIT) as f64 / UNITS)
    }
}

/// Signed disturbances share one state machine. Quiet time must be
/// continuous. A reset creates a new instance with an independent clock.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Brace {
    last: Option<u64>,
    armed: bool,
    since: Option<u64>,
    cooldown_until: u64,
}

impl Brace {
    pub fn update(&mut self, now_ns: u64, lateral_m_s: f64) -> Result<bool, String> {
        if self.last.is_some_and(|last| now_ns < last) || !lateral_m_s.is_finite() {
            return Err("stale brace sample".into());
        }
        self.last = Some(now_ns);
        let speed = lateral_m_s.abs();
        let moving = !self.armed && speed >= 0.01 && now_ns >= self.cooldown_until;
        let quiet = self.armed && speed <= 0.003;
        if moving || quiet {
            let elapsed = now_ns - *self.since.get_or_insert(now_ns);
            if moving && elapsed >= 20_000_000 {
                self.armed = true;
                self.since = None;
            } else if quiet && elapsed >= 100_000_000 {
                self.armed = false;
                self.since = None;
                self.cooldown_until = now_ns.saturating_add(200_000_000);
            }
        } else {
            self.since = None;
        }
        Ok(self.armed)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Example {
    pub theta: f64,
    pub omega: f64,
    pub wind_nm: Option<f64>,
    /// A teacher's Pass is a missing intervention, not a command to zero.
    pub teacher_nm: Option<f64>,
}

/// Fit the unsaturated portion of a teacher's law by a two-column least
/// squares solve, then score *all* demonstrations after saturation. Return
/// no rule when the task cannot be represented by this grammar.
pub fn distill(
    examples: &[Example],
    use_wind: bool,
    tolerance_nm: f64,
) -> Result<Option<(Controller, f64)>, String> {
    if examples.len() > 100_000 || !(0.0..=0.5).contains(&tolerance_nm) {
        return Err("invalid distillation budget".into());
    }
    let (mut xx, mut xy, mut yy, mut xz, mut yz) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for e in examples {
        let Some(u) = e.teacher_nm else {
            continue;
        };
        if !(-0.5..=0.5).contains(&u) || quantize(e.theta).is_none() || quantize(e.omega).is_none()
        {
            return Err("invalid demonstration".into());
        }
        let d = if use_wind {
            e.wind_nm.ok_or("missing wind")?
        } else {
            0.0
        };
        if quantize(d).is_none() {
            return Err("invalid disturbance".into());
        }
        if u.abs() < 0.5 {
            let z = -u - d;
            xx += e.theta * e.theta;
            xy += e.theta * e.omega;
            yy += e.omega * e.omega;
            xz += e.theta * z;
            yz += e.omega * z;
        }
    }
    let det = xx * yy - xy * xy;
    if det.abs() <= 1e-12 {
        return Ok(None);
    }
    // The constrained quadratic has its minimum either at the stationary
    // point or on one of four edges. A tiny negative fitted gain does not
    // justify extrapolating outside the actor's declared operating range.
    let loss =
        |(k, c): (f64, f64)| k * k * xx + 2.0 * k * c * xy + c * c * yy - 2.0 * (k * xz + c * yz);
    let choices = [
        ((xz * yy - yz * xy) / det, (yz * xx - xz * xy) / det),
        (0.0, (yz / yy).clamp(0.0, 20.0)),
        (20.0, ((yz - 20.0 * xy) / yy).clamp(0.0, 20.0)),
        ((xz / xx).clamp(0.0, 20.0), 0.0),
        (((xz - 20.0 * xy) / xx).clamp(0.0, 20.0), 20.0),
    ];
    let (k, c) = choices
        .into_iter()
        .filter(|(k, c)| (0.0..=20.0).contains(k) && (0.0..=20.0).contains(c))
        .min_by(|&a, &b| loss(a).total_cmp(&loss(b)))
        .ok_or("invalid fitted moments")?;
    let candidate = Controller::new(k, c, use_wind)?;
    let mut worst = 0.0_f64;
    for e in examples {
        match (e.teacher_nm, candidate.torque(e.theta, e.omega, e.wind_nm)) {
            (Some(a), Some(b)) => worst = worst.max((a - b).abs()),
            (None, None) => {}
            _ => return Ok(None),
        }
    }
    Ok((worst <= tolerance_nm).then_some((candidate, worst)))
}

fn measure(
    controller: &Controller,
    gust: crate::geist::wind::Gust,
    audit: bool,
    stop: &impl Fn() -> bool,
) -> Result<crate::geist::wind::Metrics, String> {
    let mut error = None;
    let design = crate::geist::wind::Design::default();
    let result = crate::geist::wind::simulate(design, gust, |q, w, speed| {
        if stop() {
            error = Some(String::from("wind study cancelled"));
            return f64::NAN;
        }
        let wind = controller
            .rule
            .reads_wind_nm
            .then(|| design.force(speed) * design.model.length_m * q.cos());
        let fast = controller.torque(q, w, wind);
        if audit {
            match controller.evaluate(q, w, wind, true) {
                Ok(reference) if reference == fast => {}
                Ok(_) => error = Some("prepared torque disagrees with the Karma trajectory".into()),
                Err(why) => error = Some(why),
            }
        }
        if error.is_some() {
            return f64::NAN;
        }
        fast.unwrap_or(f64::NAN)
    });
    if let Some(why) = error {
        return Err(why);
    }
    result
}

pub(super) fn replay(rule: &Rule, stop: &impl Fn() -> bool) -> Result<Report, String> {
    assess(&rule.prepare()?, stop)
}

/// Compile one user edit and measure it without fitting or consulting a teacher.
/// Keep the requested parameters beside the exact decimal values in the rule.
/// A physically unsuccessful edit still returns its measurements for comparison.
pub fn edit(stiffness: f64, damping: f64, sense_wind: bool) -> Result<Report, String> {
    let controller = Controller::new(stiffness, damping, sense_wind)?;
    let mut report = assess(&controller, &|| false)?;
    report.evidence["edit"] = serde_json::json!({
        "requested_k_nm_per_rad": stiffness,
        "requested_c_nm_s_per_rad": damping,
        "reads_wind_nm": sense_wind,
        "decimal_places": SCALE,
        "feasible": report.feasible,
    });
    Ok(report)
}

fn assess(controller: &Controller, stop: &impl Fn() -> bool) -> Result<Report, String> {
    use crate::geist::wind::Gust;
    let rule = controller.rule();
    let mut tests = Vec::with_capacity(3);
    let mut feasible = true;
    for gust in [Gust::Reference, Gust::Reversed, Gust::Shifted] {
        if stop() {
            return Err("wind study cancelled".into());
        }
        let metrics = measure(controller, gust, true, stop)?;
        feasible &= metrics.feasible;
        tests.push(metrics);
    }
    Ok(Report {
        summary: format!(
            "Karma hinge gains {:.3} and {:.3} passed {} of 3 gusts",
            rule.k_nm_per_rad,
            rule.c_nm_s_per_rad,
            tests.iter().filter(|m| m.feasible).count(),
        ),
        feasible,
        simulated_steps: 45_000,
        evidence: serde_json::json!({"rule":rule, "dependencies":controller.dependencies(), "reference_reversed_shifted":tests,
            "checked_karma_decisions": 1_500, "teacher_required":false}),
        artifact: Some(package::export_rule(rule)?),
        checkpoint: None,
    })
}

pub(super) fn search(stop: &impl Fn() -> bool) -> Result<Report, String> {
    use crate::geist::wind::Gust;
    let mut best = None;
    let mut candidates = Vec::new();
    for wind in [false, true] {
        for k in [0.0, 1.6, 4.0, 8.0] {
            for c in [0.4, 1.0, 3.0] {
                if stop() {
                    return Err("rule search cancelled".into());
                }
                let candidate = Controller::new(k, c, wind)?;
                let metrics = measure(&candidate, Gust::Reference, false, stop)?;
                candidates.push((k, c, wind, metrics.feasible, metrics.work_j));
                let rank = (!metrics.feasible, metrics.work_j, k + c, wind);
                if best.as_ref().is_none_or(|(previous, _)| rank < *previous) {
                    best = Some((rank, candidate));
                }
            }
        }
    }
    let (_, controller) = best.ok_or("no candidate")?;
    let mut result = assess(&controller, stop)?;
    result.simulated_steps += 15_000 * candidates.len() as u64;
    result.evidence["search"] = serde_json::json!(candidates);
    let distilled = distill_trained(controller.rule(), stop)?;
    result.simulated_steps += distilled.simulated_steps;
    result.evidence["distillation"] = serde_json::to_value(distilled).map_err(|e| e.to_string())?;
    Ok(result)
}

#[cfg(test)]
mod edit_tests {
    use super::*;

    #[test]
    fn a_valid_teacher_with_conflicting_choices_has_no_compact_rule() {
        let sample = |theta, omega, teacher_nm| Example {
            theta,
            omega,
            wind_nm: Some(0.),
            teacher_nm: Some(teacher_nm),
        };
        let examples = [
            sample(0.1, 0., -0.16),
            sample(0., 0.1, -0.04),
            sample(0.1, 0., 0.16),
        ];
        assert!(distill(&examples[..2], true, 0.005).unwrap().is_some());
        assert!(distill(&examples, true, 0.005).unwrap().is_none());
    }

    #[test]
    fn brace_checks_both_deadband_edges_quiet_interval_and_restart() {
        for sign in [-1., 1.] {
            let mut brace = Brace::default();
            assert!(!brace.update(0, sign * 0.009999).unwrap());
            assert!(!brace.update(20_000_000, sign * 0.01).unwrap());
            assert!(!brace.update(39_999_999, sign * 0.010001).unwrap());
            assert!(brace.update(40_000_000, sign * 0.01).unwrap());
            assert!(brace.update(41_000_000, sign * 0.003).unwrap());
            assert!(brace.update(140_999_999, sign * 0.003001).unwrap());
            assert!(brace.update(141_000_000, sign * 0.002999).unwrap());
            let mut saved: Brace =
                serde_json::from_slice(&serde_json::to_vec(&brace).unwrap()).unwrap();
            assert!(saved.update(240_999_999, sign * 0.003).unwrap());
            assert!(!saved.update(241_000_000, sign * 0.003).unwrap());
            assert!(!saved.update(440_999_999, sign * 0.01).unwrap());
            assert!(!saved.update(441_000_000, sign * 0.01).unwrap());
            assert!(saved.update(461_000_000, sign * 0.01).unwrap());
        }
    }

    #[test]
    fn offline_rule_lists_its_verified_dependencies_and_refuses_altered_precision() {
        for wind in [false, true] {
            let controller = Controller::new(1.6, 0.4, wind).unwrap();
            let bytes = package::export_rule(controller.rule()).unwrap();
            let loaded = package::offline_rule(&bytes).unwrap();
            let dependencies = loaded.dependencies();
            assert_eq!(dependencies, controller.dependencies());
            let inputs = dependencies["inputs"].as_object().unwrap();
            assert_eq!(inputs.len(), loaded.rule().program.parameters.len());
            assert!(
                inputs
                    .keys()
                    .all(|k| loaded.rule().program.parameters.contains_key(&id(k)))
            );
            assert_eq!(inputs.contains_key("wind"), wind);
            assert_eq!(dependencies["external_resources"], serde_json::json!([]));
            assert!(loaded.rule().program.required_capabilities.is_empty());
            let mut reading = Sample {
                motion: Motion {
                    angle: 0.1,
                    rate: 0.2,
                },
                wind_nm: Some(0.05),
                age_ns: loaded.rule().period_ns - 1,
                active: true,
            };
            assert_eq!(
                loaded.decide(&reading, &mut ()).unwrap(),
                Decision::Apply(Torque(if wind { -0.29 } else { -0.24 }))
            );
            reading.age_ns += 1;
            assert_eq!(loaded.decide(&reading, &mut ()).unwrap(), Decision::Pass);
            let mut mutating = loaded.rule().clone();
            mutating.c_nm_s_per_rad += 1e-9;
            assert!(package::export_rule(&mutating).is_err());
        }
    }

    #[test]
    fn edits_are_bounded_and_reopen_as_independent_rules() {
        for bad in [-0.0000001, 20.0000001, f64::NAN, f64::INFINITY] {
            assert!(edit(bad, 0.0, true).is_err());
            assert!(edit(0.0, bad, false).is_err());
        }
        let report = edit(1.6000001, 0.4, true).unwrap();
        assert_eq!(report.simulated_steps, 45_000);
        assert!(report.checkpoint.is_none());
        assert_eq!(report.evidence["edit"]["requested_k_nm_per_rad"], 1.6000001);
        assert_eq!(report.evidence["rule"]["k_nm_per_rad"], 1.6);
        let rule = package::offline_rule(report.artifact.as_deref().unwrap()).unwrap();
        assert_eq!(report.evidence["dependencies"], rule.dependencies());
        assert_eq!(rule.torque(0.1, 0.2, None), None);
        assert_eq!(rule.torque(0.1, 0.2, Some(0.05)), Some(-0.29));
        let repeated = replay(rule.rule(), &|| false).unwrap();
        assert_eq!(repeated.feasible, report.feasible);
        let key = "reference_reversed_shifted";
        assert_eq!(repeated.evidence[key], report.evidence[key]);
        assert_eq!(report.evidence[key].as_array().unwrap().len(), 3);
        let passive = edit(0.0, 0.0, false).unwrap();
        assert!(!passive.feasible);
        assert_eq!(passive.evidence["edit"]["feasible"], false);
        let rule = package::offline_rule(passive.artifact.as_deref().unwrap()).unwrap();
        assert_eq!(rule.torque(0.1, 0.2, None), Some(0.0));
    }
}
