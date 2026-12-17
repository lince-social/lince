//! Reference cases for the Geist contracts. The integration runner uses
//! the module numbers to match individual verdicts to the coverage matrix.

mod g01 {
    use lince_journal::model::delegation::{Available, Offer, Operation};
    use lince_scene::{doc::Coordinate, ids::SlotId};

    fn propose_move(offer: &Offer, target: SlotId, to: [Coordinate; 3]) -> Option<Operation> {
        let op = Operation::Move { target, to };
        offer.available.contains(&Available::of(&op)).then_some(op)
    }

    #[test]
    fn one_reply_one_edit() {
        use lince_journal::model::{Desk, ModelStore};
        let (doc, ids) = lince_scene::doc::bracket_assembly();
        let dir = std::env::temp_dir().join(format!("bracket-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut store = ModelStore::create_dir(&dir.join("store"), doc).unwrap();
        let mut desk = Desk::default();
        let d = desk
            .delegate(&store, "Owner", "Fiote", vec![ids.first], 1)
            .unwrap();
        let ask = desk.ask(&store, &d.id).unwrap();
        let mut to = store.document().placements[&ids.first].pose.coordinates();
        to[0] = Coordinate::binary(to[0].metres + 0.12);
        let op = propose_move(&ask.offer, ids.first, to).unwrap();
        let done = desk.answer(&mut store, &ask.request, &op).unwrap();
        let retry = desk.answer(&mut store, &ask.request, &op).unwrap();
        assert_eq!(done.receipt, retry.receipt);
        assert_eq!(store.seen(), done.receipt.seq);
        assert_eq!(done.receipt.actor, Some(d.actor));
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[derive(Debug, PartialEq)]
    pub(crate) enum Decision<A> {
        Pass,
        Apply(A),
        Release,
    }

    pub(crate) trait Policy<O, A> {
        type Memory;
        type Error;
        fn decide(&self, input: &O, memory: &mut Self::Memory) -> Result<Decision<A>, Self::Error>;
    }

    pub(crate) struct Reading {
        pub entered: bool,
        pub at_ns: u64,
        pub last_push_ns: Option<u64>,
    }
    #[derive(Debug, PartialEq)]
    pub(crate) struct AngularImpulse(pub f64); // N·m·s about the bound positive axis
    pub(crate) struct Welcome;

    impl Policy<Reading, AngularImpulse> for Welcome {
        type Memory = (); // This rule needs no private history.
        type Error = &'static str;

        fn decide(&self, r: &Reading, _: &mut ()) -> Result<Decision<AngularImpulse>, Self::Error> {
            if !r.entered {
                return Ok(Decision::Pass);
            }
            if let Some(t) = r.last_push_ns {
                let elapsed = r.at_ns.checked_sub(t).ok_or("clock reset")?;
                if elapsed < 5_000_000_000 {
                    return Ok(Decision::Pass);
                }
            }
            Ok(Decision::Apply(AngularImpulse(0.20)))
        }
    }

    #[test]
    fn welcome_boundary() {
        let read = |at_ns| Reading {
            entered: true,
            at_ns,
            last_push_ns: Some(1),
        };
        assert!(Welcome.decide(&read(0), &mut ()).is_err());
        assert_eq!(
            Welcome.decide(&read(5_000_000_000), &mut ()),
            Ok(Decision::Pass)
        );
        assert_eq!(
            Welcome.decide(&read(5_000_000_001), &mut ()),
            Ok(Decision::Apply(AngularImpulse(0.20)))
        );
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Ticket {
        trial: u128,
        branch: u64,
        reset: u64,
        binding: u64,
        grant: u64,
        membership: u64,
        sequence: u64,
    }

    fn take_reply<A>(
        slot: &mut Option<(Ticket, u64)>,
        reply: Ticket,
        now_ns: u64,
        decision: Decision<A>,
    ) -> Option<Decision<A>> {
        let (pending, until_ns) = (*slot)?;
        if reply != pending {
            return None;
        }
        *slot = None;
        (now_ns < until_ns).then_some(decision)
    }

    #[test]
    fn stale_answer_cannot_cancel_new_work() {
        let id = Ticket {
            trial: 1,
            branch: 2,
            reset: 3,
            binding: 4,
            grant: 5,
            membership: 6,
            sequence: 7,
        };
        let mut slot = Some((id, 20));
        let old = Ticket { reset: 2, ..id };
        let release = || Decision::<()>::Release;
        assert_eq!(take_reply(&mut slot, old, 10, release()), None);
        assert_eq!(take_reply(&mut slot, id, 19, release()), Some(release()));
        assert_eq!(take_reply(&mut slot, id, 19, release()), None);
        let next = Ticket { sequence: 8, ..id };
        slot = Some((next, 20));
        assert_eq!(take_reply(&mut slot, next, 20, release()), None);
        assert!(slot.is_none());
    }
}

mod g02 {
    fn tangent_impulse(j_nm_s: f64, radius_m: f64, limit_n_s: f64) -> Option<f64> {
        if !radius_m.is_finite() || radius_m <= 0.0 || !limit_n_s.is_finite() || limit_n_s < 0.0 {
            return None;
        }
        let p = j_nm_s / radius_m;
        (p.is_finite() && p.abs() <= limit_n_s).then_some(p)
    }

    #[test]
    fn lever_and_energy() {
        let j = 0.20;
        assert_eq!(tangent_impulse(j, 1.0, 0.2), Some(0.2));
        assert_eq!(tangent_impulse(-j, 2.0, 0.2), Some(-0.1));
        assert_eq!(tangent_impulse(j, 0.5, 0.2), None);
        assert_eq!(tangent_impulse(j, 0.0, 0.2), None);
        let energy = 0.5 * j * j; // I = 1
        let turn = (1.0 - energy / 9.81).acos().to_degrees();
        assert!((turn - 3.66).abs() < 0.01);
    }

    pub(crate) fn greeting(start: u64) -> Option<([(u64, bool); 8], u64)> {
        let step = 100_000_000_u64;
        let end = start.checked_add(8 * step)?;
        let edges = std::array::from_fn(|i| (start + i as u64 * step, i % 2 == 0));
        Some((edges, end))
    }

    #[test]
    fn exact_edges_and_remaining_schedule() {
        use lince_kernel::{SECOND, Stamp};
        let ms = SECOND / 1_000;
        let (edges, end) = greeting(2_700 * ms).unwrap();
        assert_eq!(end, 3_500 * ms);
        let expected = [2700, 2800, 2900, 3000, 3100, 3200, 3300, 3400];
        for ((t, high), at) in edges.into_iter().zip(expected) {
            assert_eq!(t, at * ms);
            assert_eq!(high, at % 200 == 100);
        }
        let remaining = edges.partition_point(|&(t, _)| t <= 3_150 * ms);
        assert_eq!(
            &edges[remaining..],
            &[(3_200 * ms, false), (3_300 * ms, true), (3_400 * ms, false)]
        );
        let observed = Stamp::new(2_700 * ms, 0, 1);
        assert_eq!(observed.after(0, 2), Stamp::new(edges[0].0, 1, 2));
        assert!(greeting(u64::MAX - 1).is_none());
    }

    #[test]
    fn kernel_restores_three_remaining_edges() {
        use lince_kernel::{Activity, End, Quantity, Stepping, Value, devices};
        let (edges, end) = greeting(2_700_000_000).unwrap();
        let mut timer_bank = Activity::new("greeting", 64);
        for (i, (t, _)) in edges.into_iter().enumerate() {
            let timer = devices::timer(Quantity::seconds(t as f64 / 1e9), None).unwrap();
            timer_bank.add("edge", i as u32 + 1, timer.into()).unwrap();
        }
        timer_bank.advance_to(3_150_000_000);
        let saved = timer_bank.get_state();
        let fired = |bank: &Activity| {
            (0..8)
                .filter(|&node| bank.value(End { node, port: 0 }) == Some(Value::Int(1)))
                .count()
        };
        assert_eq!(fired(&timer_bank), 5);
        assert_eq!(timer_bank.next_due(), Some(3_200_000_000));
        timer_bank.advance_to(end);
        let final_hash = timer_bank.state_hash();
        timer_bank.set_state(&saved).unwrap();
        assert_eq!(fired(&timer_bank), 5);
        timer_bank.advance_to(end);
        assert_eq!(fired(&timer_bank), 8);
        assert_eq!(timer_bank.next_due(), None);
        assert_eq!(timer_bank.state_hash(), final_hash);
    }
}

mod g03 {
    #[derive(Clone, Copy)]
    pub(crate) enum Selection {
        Listed,
        Inside,
        Both,
        Either,
    }

    pub(crate) fn member(mode: Selection, listed: bool, inside: bool, excluded: bool) -> bool {
        let matches = match mode {
            Selection::Listed => listed,
            Selection::Inside => inside,
            Selection::Both => listed && inside,
            Selection::Either => listed || inside,
        };
        matches && !excluded
    }

    #[test]
    fn exclusions_win_in_all_modes() {
        use Selection::*;
        for (mode, expected) in [
            (Listed, [true, false]),
            (Inside, [false, true]),
            (Both, [false, false]),
            (Either, [true, true]),
        ] {
            let test = |l, i, x| member(mode, l, i, x);
            assert_eq!(
                [test(true, false, false), test(false, true, false)],
                expected
            );
            assert!(!test(true, true, true));
        }
    }
}

mod g04 {
    #[derive(Debug, PartialEq)]
    enum Transition {
        RestartFromFixture,
        PreserveMomentum,
        AccountForExchange { source: u64 },
        ExplicitDiscontinuity { reason: String },
    }

    impl Transition {
        // Check prerequisites only. The owner must still compute and validate the transfer.
        fn admissible(&self, cold_start: bool, reserved: &[u64], may_jump: bool) -> bool {
            match self {
                Self::RestartFromFixture => cold_start,
                Self::PreserveMomentum => !cold_start,
                Self::AccountForExchange { source } => !cold_start && reserved.contains(source),
                Self::ExplicitDiscontinuity { reason } => {
                    !cold_start && may_jump && !reason.trim().is_empty()
                }
            }
        }
    }

    struct Candidate<A> {
        based_on: [u8; 32],
        changes: Vec<A>,
        transition: Transition,
        expected_step: u64,
    }

    impl<A> Candidate<A> {
        fn ready_at(&self, base: [u8; 32], step: u64) -> bool {
            self.based_on == base && self.expected_step == step && !self.changes.is_empty()
        }
    }

    use lince_journal::model::{Edit, Guard, Read};
    use lince_scene::doc::{Coordinate, DocOp, Field, bracket_assembly};

    fn with_dependencies(edit: &Edit, seen: u64, extra: &[Read]) -> Guard {
        let mut guard = Guard::of(edit, seen);
        guard.reads.extend_from_slice(extra);
        guard
    }

    #[test]
    fn moving_uses_the_original_support_read() {
        let (doc, ids) = bracket_assembly();
        let from = doc.placements[&ids.first].pose;
        let mut point = from.coordinates();
        point[0] = Coordinate::binary(point[0].metres + 0.12);
        let to = from.moved_to(point);
        assert!(to.valid());
        let edit = Edit {
            request: "bracket-trial-4".into(),
            actor: None,
            ops: vec![DocOp::Move {
                slot: ids.first,
                from,
                to,
            }],
        };
        let candidate = Candidate {
            based_on: [9; 32],
            changes: edit.ops.clone(),
            transition: Transition::PreserveMomentum,
            expected_step: 25,
        };
        assert!(candidate.ready_at([9; 32], 25));
        assert!(!candidate.ready_at([9; 32], 26));
        assert!(!candidate.ready_at([8; 32], 25));
        assert_eq!(candidate.transition, Transition::PreserveMomentum);
        let support = Read {
            field: Field::Support(ids.first),
            seen: 3,
        };
        let guard = with_dependencies(&edit, 5, std::slice::from_ref(&support));
        assert!(guard.reads.contains(&support));
        assert!(guard.reads.contains(&Read {
            field: Field::Pose(ids.first),
            seen: 5
        }));
    }

    #[test]
    fn a_live_swap_needs_the_right_transfer() {
        let restart = Transition::RestartFromFixture;
        let exchange = Transition::AccountForExchange { source: 17 };
        let jump = Transition::ExplicitDiscontinuity {
            reason: "story/v1".into(),
        };
        assert!(restart.admissible(true, &[], false));
        assert!(!restart.admissible(false, &[], false));
        assert!(!exchange.admissible(false, &[18], false));
        assert!(exchange.admissible(false, &[17], false));
        assert!(!jump.admissible(false, &[], false));
        assert!(jump.admissible(false, &[], true));
    }
}

mod g05 {
    struct Wrench {
        force_n: [f64; 3],
        moment_nm: [f64; 3],
    }

    fn about_center(f: [f64; 3], r: [f64; 3], couple: [f64; 3]) -> Option<Wrench> {
        // r points from center of mass to application point. Use one frame.
        if !f.iter().chain(&r).chain(&couple).all(|v| v.is_finite()) {
            return None;
        }
        let [x, y, z] = r;
        let [a, b, c] = f;
        let moment_nm = [
            couple[0] + (y * c - z * b),
            couple[1] + (z * a - x * c),
            couple[2] + (x * b - y * a),
        ];
        moment_nm.iter().all(|v| v.is_finite()).then_some(Wrench {
            force_n: f,
            moment_nm,
        })
    }

    #[test]
    fn moment_and_sign() {
        let f = [0.0, 10.0, 0.0];
        let w = about_center(f, [0.2, 0.0, 0.0], [0.0; 3]).unwrap();
        assert_eq!(w.force_n, f);
        assert_eq!(w.moment_nm, [0.0, 0.0, 2.0]);
        assert!(about_center(f, [f64::MAX, 0.0, 0.0], [0.0; 3]).is_none());
    }

    #[test]
    fn one_drive_and_no_unsolved_motion() {
        use lince_scene::doc::{Writer, apply_all, relation};
        let (mut doc, ids) = relation::arm_mechanism();
        let before = doc.clone();
        assert_eq!(relation::freedom(&doc, ids.base), 6);
        assert_eq!(relation::joints(&doc).len(), 1);
        assert_eq!(relation::freedom(&doc, ids.arm), 0);
        let ops = relation::pose(
            &doc,
            ids.arm,
            "Shoulder",
            std::f64::consts::FRAC_PI_2,
            Writer::Author,
        )
        .unwrap();
        let undo = apply_all(&mut doc, &ops).unwrap();
        assert!(relation::residual(&doc, ids.arm) < relation::TOLERANCE);
        assert!((doc.frame(ids.carriage).unwrap().metres()[1] - 0.2).abs() < 1e-9);
        assert!(relation::pose(&doc, ids.arm, "Shoulder", 2.0, Writer::Author).is_err());
        apply_all(&mut doc, &undo).unwrap();
        assert_eq!(doc, before);
    }
}

mod g06 {
    enum Freedom<A> {
        AllOffered,
        Only(Vec<A>),
    }

    #[derive(Debug, PartialEq)]
    enum Method {
        Search,
        Demonstrate,
        Reinforce,
        Preferences,
        FitFormula,
        Predict,
    }

    #[derive(Debug, PartialEq)]
    enum Product {
        Design,
        Sequence,
        Karma,
        Weights,
        Planner,
    }

    struct Experiment<G, A> {
        base: [u8; 32],
        goals: Vec<G>,
        offered: Vec<A>,
        freedom: Freedom<A>,
        methods: Vec<Method>,
        products: Vec<Product>,
        max_trials: u32,
        evaluator: [u8; 32],
        held_out_suite: [u8; 32],
    }

    impl<G, A> Experiment<G, A> {
        fn can_try(&self, method: Method, product: Product, started: u32) -> bool {
            started < self.max_trials
                && !self.goals.is_empty()
                && self.methods.contains(&method)
                && self.products.contains(&product)
        }
    }

    fn allowed<A: PartialEq>(op: &A, frozen: &[A], current: &[A], choice: &Freedom<A>) -> bool {
        frozen.contains(op)
            && current.contains(op)
            && match choice {
                Freedom::AllOffered => true,
                Freedom::Only(list) => list.contains(op),
            }
    }

    #[test]
    fn a_new_offer_cannot_enlarge_a_saved_experiment() {
        let before = ["torque/v1", "redesign/v1"];
        let now = ["torque/v1", "redesign/v2"];
        let all = Freedom::AllOffered;
        assert!(allowed(&"torque/v1", &before, &now, &all));
        assert!(!allowed(&"redesign/v1", &before, &now, &all));
        assert!(!allowed(&"redesign/v2", &before, &now, &all));
        assert!(!allowed(
            &"torque/v1",
            &before,
            &now,
            &Freedom::Only(vec![])
        ));
    }

    #[test]
    fn training_does_not_require_deploying_weights() {
        let plan = Experiment {
            base: [1; 32],
            goals: vec!["swing/v1"],
            offered: vec!["torque/v1"],
            freedom: Freedom::Only(vec!["torque/v1"]),
            methods: vec![Method::Demonstrate, Method::Reinforce, Method::FitFormula],
            products: vec![Product::Karma],
            max_trials: 1_000,
            evaluator: [2; 32],
            held_out_suite: [3; 32],
        };
        assert!(allowed(
            &"torque/v1",
            &plan.offered,
            &["torque/v1"],
            &plan.freedom
        ));
        assert!(plan.can_try(Method::FitFormula, Product::Karma, 999));
        assert!(!plan.can_try(Method::FitFormula, Product::Karma, 1_000));
        for product in [
            Product::Design,
            Product::Sequence,
            Product::Weights,
            Product::Planner,
        ] {
            assert!(!plan.can_try(Method::Reinforce, product, 0));
        }
        for method in [Method::Search, Method::Preferences, Method::Predict] {
            assert!(!plan.can_try(method, Product::Karma, 0));
        }
        let key = (plan.base, plan.evaluator, plan.held_out_suite);
        assert_eq!(key, ([1; 32], [2; 32], [3; 32]));
    }
}

mod g07 {
    enum Pulse {
        Pass,
        TorqueNm(f32),
    }

    fn decode(scores: [f32; 3], allowed: [bool; 3]) -> Result<Pulse, &'static str> {
        // Index zero is always pass and wins a tie.
        if !allowed[0] || !scores.iter().all(|x| x.is_finite()) {
            return Err("invalid model output or mask");
        }
        let mut best = 0;
        for i in 1..3 {
            if allowed[i] && scores[i] > scores[best] {
                best = i;
            }
        }
        Ok(match best {
            1 => Pulse::TorqueNm(-0.5),
            2 => Pulse::TorqueNm(0.5),
            _ => Pulse::Pass,
        })
    }

    #[test]
    fn decode_contract() {
        assert!(matches!(decode([2.0; 3], [true; 3]), Ok(Pulse::Pass)));
        let left = decode([0.0, 1.0, 2.0], [true, true, false]).unwrap();
        assert!(matches!(left, Pulse::TorqueNm(t) if t == -0.5));
        assert!(decode([0.0, f32::NAN, 1.0], [true; 3]).is_err());
        assert!(decode([0.0; 3], [false; 3]).is_err());
    }

    // RK4 for one integration step with constant applied torque.
    pub(crate) fn step([q, w]: [f64; 2], u: f64, dt: f64) -> [f64; 2] {
        let a = |q: f64, w: f64| u - 9.81 * q.sin() - 0.05 * w;
        let a1 = a(q, w);
        let w2 = w + 0.5 * dt * a1;
        let a2 = a(q + 0.5 * dt * w, w2);
        let w3 = w + 0.5 * dt * a2;
        let a3 = a(q + 0.5 * dt * w2, w3);
        let w4 = w + dt * a3;
        let a4 = a(q + dt * w3, w4);
        [
            q + dt * (w + 2.0 * w2 + 2.0 * w3 + w4) / 6.0,
            w + dt * (a1 + 2.0 * a2 + 2.0 * a3 + a4) / 6.0,
        ]
    }

    fn teach([q, w]: [f64; 2], goal: f64) -> usize {
        let deficit = 9.81 * (q.cos() - goal.cos()) - 0.5 * w * w;
        if deficit <= 0.0 {
            0
        } else if w < 0.0 {
            1
        } else {
            2
        }
    }

    #[test]
    fn swing_from_rest_at_two_resolutions() {
        for target in [10.0_f64, 20.0, 30.0] {
            for substeps in [20, 40] {
                let dt = 0.020 / f64::from(substeps);
                let mut x = [0.0; 2];
                let (mut count, mut last_side) = (0, 0.0);
                for k in 0..1_000 {
                    let u = [0.0, -0.5, 0.5][teach(x, target.to_radians())];
                    for _ in 0..substeps {
                        let [q, w] = x;
                        x = step(x, u, dt);
                        assert!(x[0].abs() <= 45.0_f64.to_radians());
                        if k >= 600 && w * x[1] < 0.0 {
                            let peak = q.abs().max(x[0].abs()).to_degrees();
                            assert!((peak - target).abs() <= 2.0);
                            assert_ne!(last_side, q.signum());
                            last_side = q.signum();
                            count += 1;
                        }
                    }
                }
                assert!(count >= 4);
            }
        }
    }
}

mod g08 {
    fn correction(theta: f64, omega: f64, wind_nm: f64) -> Option<f64> {
        if ![theta, omega, wind_nm].iter().all(|x| x.is_finite()) {
            return None;
        }
        let u = -1.6 * theta - 0.4 * omega - wind_nm;
        u.is_finite().then(|| u.clamp(-0.5, 0.5))
    }

    #[test]
    fn correction_limits_and_missing_input() {
        assert!((correction(0.1, 0.2, 0.05).unwrap() + 0.29).abs() < 1e-12);
        assert_eq!(correction(1.0, 0.0, 0.0), Some(-0.5));
        assert_eq!(correction(-1.0, 0.0, 0.0), Some(0.5));
        assert_eq!(correction(0.0, 0.0, 0.0), Some(0.0));
        assert_eq!(correction(0.0, 0.0, f64::NAN), None);
    }

    use lince_karma::{BinaryOperator, DecimalValue, ExpressionAst as Expr, LiteralValue, LocalId};

    fn clamp_ast(input: LocalId) -> Expr {
        let x = || {
            Box::new(Expr::Input {
                input: input.clone(),
            })
        };
        let bound = |m| {
            Box::new(Expr::Literal {
                value: LiteralValue::Decimal {
                    value: DecimalValue::from_mantissa(1, m).unwrap(),
                },
            })
        };
        let less = |left, right| {
            Box::new(Expr::Binary {
                operator: BinaryOperator::Less,
                left,
                right,
                precision: None,
            })
        };
        Expr::If {
            condition: less(x(), bound(-5)),
            then_value: bound(-5),
            else_value: Box::new(Expr::If {
                condition: less(bound(5), x()),
                then_value: bound(5),
                else_value: x(),
            }),
        }
    }

    #[test]
    fn evaluate_exact_clamp() {
        use lince_karma::{
            EvaluationLimits, FrozenEvaluationContext, InputBinding, InputSource, NodeAst,
            NodeOperation, OutputRef, ParameterDefinition, PortContract, ProgramAst, ProgramSchema,
            Sensitivity, Slug, ValueType, evaluate_program,
        };
        let id = |s: &str| LocalId::new(s).unwrap();
        let ty = ValueType::Decimal { scale: 1 };
        let decimal = |m| LiteralValue::Decimal {
            value: DecimalValue::from_mantissa(1, m).unwrap(),
        };
        let output = |node| OutputRef {
            node,
            port: id("value"),
        };
        let port = PortContract {
            value_type: ty.clone(),
            sensitivity: Sensitivity::Private,
            freshness: None,
        };
        let source = NodeAst {
            inputs: Default::default(),
            outputs: [(id("value"), port.clone())].into(),
            operation: NodeOperation::Input {
                source: InputSource::Parameter {
                    parameter: id("request"),
                },
                output: id("value"),
            },
        };
        let expr = clamp_ast(id("torque"));
        assert_eq!(expr.referenced_inputs(), [id("torque")].into());
        let limit = NodeAst {
            inputs: [(
                id("torque"),
                InputBinding {
                    source: output(id("source")),
                    expected_type: ty.clone(),
                },
            )]
            .into(),
            outputs: [(id("value"), port)].into(),
            operation: NodeOperation::Derive {
                expressions: [(id("value"), expr)].into(),
            },
        };
        let program = ProgramAst {
            schema: ProgramSchema::V1,
            slug: Slug::new("geist.limit").unwrap(),
            purpose: "Clamp a normalized hinge request".into(),
            tags: Default::default(),
            parameters: [(
                id("request"),
                ParameterDefinition {
                    value_type: ty,
                    default: decimal(0),
                    mutable: true,
                },
            )]
            .into(),
            nodes: [(id("source"), source), (id("limit"), limit)].into(),
            outputs: [(id("result"), output(id("limit")))].into(),
            required_capabilities: Default::default(),
        };
        for m in -6..=6 {
            let mut context = FrozenEvaluationContext::default();
            context.parameter_values.insert(id("request"), decimal(m));
            let result = evaluate_program(&program, &context, EvaluationLimits::default()).unwrap();
            assert_eq!(result.outputs[&id("result")], decimal(m.clamp(-5, 5)));
        }
    }
}

mod g09 {
    fn model_angle_deg(local_rad: f64) -> Option<f64> {
        let deg = local_rad.to_degrees();
        if !deg.is_finite() {
            return None;
        }
        let a = 180.0 - deg.rem_euclid(360.0);
        Some(if a >= 180.0 { -180.0 } else { a })
    }

    #[test]
    fn clockwise_from_top_in_half_open_degrees() {
        use std::f64::consts::{FRAC_PI_2, PI};
        for (rad, expected) in [
            (0.0, -180.0),
            (FRAC_PI_2, 90.0),
            (PI, 0.0),
            (-FRAC_PI_2, -90.0),
        ] {
            assert!((model_angle_deg(rad).unwrap() - expected).abs() < 1e-10);
        }
        assert!(model_angle_deg(f64::INFINITY).is_none());
    }
}

mod g10 {
    use geist::{Config, Error, Transition, WorldModel};
    type Episode = [Transition<2, 1>; 16];

    fn episode(id: u16) -> Episode {
        let phase = f32::from(id) * 0.73;
        let mut state = [phase.sin() * 0.7, phase.cos() * 0.3];
        std::array::from_fn(|i| {
            let force = (phase + i as f32 * 0.31).sin() * 0.5;
            let [x, v] = state;
            let next_v = 0.95 * v - 0.1 * x + 0.1 * force;
            let next = [x + 0.1 * next_v, next_v];
            let row = Transition {
                observation: state,
                action: [force],
                next_observation: next,
            };
            state = next;
            row
        })
    }

    fn forecast(train: &[Transition<2, 1>], held: &Episode) -> Result<(f32, [f32; 8]), Error> {
        let mut model = WorldModel::<2, 8, 1>::new(Config::default(), 42)?;
        for _ in 0..200 {
            model.train_step(train)?;
        }
        let report = model.evaluate(held)?;
        let actions: [[f32; 1]; 8] = std::array::from_fn(|i| held[i].action);
        let future = model.rollout(&held[0].observation, &actions)?;
        let mut mse = [0.0; 8];
        for (i, prediction) in future.iter().enumerate() {
            let target = model.target(&held[i].next_observation)?;
            mse[i] = prediction
                .iter()
                .zip(target)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>()
                / 8.0;
        }
        Ok((report.prediction_loss, mse))
    }

    #[test]
    fn forecast_uses_a_continuous_held_episode() {
        let train: Vec<_> = (0..16).flat_map(episode).collect();
        let held = episode(16);
        assert!(
            held.windows(2)
                .all(|w| w[0].next_observation == w[1].observation)
        );
        let (loss, by_horizon) = forecast(&train, &held).unwrap();
        assert!(loss.is_finite() && by_horizon.iter().all(|x| x.is_finite()));
        assert!(matches!(
            forecast(&train[..1], &held),
            Err(Error::BatchTooSmall)
        ));
    }
}

mod g11 {
    struct Page {
        revision: [u8; 32],
        encoded_bytes: usize,
        token_count: usize,
    }

    fn fits(
        p: &Page,
        base: [u8; 32],
        free_bytes: usize,
        free_tokens: usize,
        reply_tokens: usize,
    ) -> bool {
        p.revision == base
            && p.encoded_bytes <= free_bytes
            && p.token_count
                .checked_add(reply_tokens)
                .is_some_and(|n| n <= free_tokens)
    }

    #[test]
    fn projection_and_budget() {
        use lince_journal::model::{
            context::{Request, Session, display_corner},
            query::fixture::{self, HOST, VISITOR},
        };
        let f = fixture::b34();
        let server = fixture::server(&f, &f.doc);
        let selected = display_corner(&f);
        let request = Request {
            selection: &selected,
            outside: 0,
            cap: 2048,
            since: None,
        };
        for (principal, total) in [(HOST, 16), (VISITOR, 8)] {
            let mut session = Session::new(principal);
            let served = session.serve(&server, &f.doc, &request).unwrap();
            assert_eq!(served.total(), total);
            let page = Page {
                revision: served.revision(),
                encoded_bytes: served.encode().len(),
                token_count: 500, // synthetic tokenizer count
            };
            assert!(fits(&page, served.revision(), 2048, 700, 200));
            assert!(!fits(&page, served.revision(), 2048, 699, 200));
            assert!(!fits(
                &page,
                served.revision(),
                2048,
                usize::MAX,
                usize::MAX
            ));
        }
    }
}

mod g12 {
    enum Evidence<T> {
        Measured(T),
        Inferred(T),
        Unknown,
    }

    struct Sample<T> {
        calibration: u64,
        captured_ns: u64,
        value: Evidence<T>,
    }

    fn fresh<T>(s: &Sample<T>, generation: u64, now: u64, max_age: u64) -> bool {
        s.calibration == generation
            && now
                .checked_sub(s.captured_ns)
                .is_some_and(|age| age <= max_age)
    }

    fn measured<T>(s: &Sample<T>, generation: u64, now: u64, max_age: u64) -> Option<&T> {
        match &s.value {
            Evidence::Measured(v) if fresh(s, generation, now, max_age) => Some(v),
            _ => None,
        }
    }

    #[test]
    fn age_and_evidence_are_independent() {
        let sample = |value| Sample {
            calibration: 4,
            captured_ns: 20,
            value,
        };
        let point = sample(Evidence::Measured(7));
        assert_eq!(measured(&point, 4, 25, 5), Some(&7));
        assert_eq!(measured(&point, 4, 26, 5), None);
        assert_eq!(measured(&point, 4, 19, 5), None);
        assert_eq!(measured(&point, 5, 21, 5), None);
        assert_eq!(measured(&sample(Evidence::Inferred(7)), 4, 20, 5), None);
        assert_eq!(measured(&sample(Evidence::Unknown), 4, 20, 5), None);
    }
}

mod g13 {
    use std::collections::BTreeSet;

    pub(crate) struct Portion {
        pub lot: u64,
        pub grams: u64,
        pub location: Option<u64>,
    }

    fn total(parts: &[Portion], seen: &mut BTreeSet<u64>) -> Option<u128> {
        parts.iter().try_fold(0_u128, |sum, p| {
            if p.grams == 0 || p.location.is_none() || !seen.insert(p.lot) {
                return None;
            }
            sum.checked_add(u128::from(p.grams))
        })
    }

    pub(crate) fn closed_split(inputs: &[Portion], outputs: &[Portion]) -> bool {
        let mut seen = BTreeSet::new();
        let Some(before) = total(inputs, &mut seen) else {
            return false;
        };
        before > 0 && total(outputs, &mut seen) == Some(before)
    }

    #[test]
    fn soil_must_close_at_named_destinations() {
        let at = |lot, grams, location| Portion {
            lot,
            grams,
            location,
        };
        let bank = [at(1, 19_200_000, Some(10))];
        let mut out = [at(2, 14_400_000, Some(11)), at(3, 4_800_000, Some(12))];
        assert!(closed_split(&bank, &out));
        out[1].grams -= 1_000;
        assert!(!closed_split(&bank, &out));
        out[1] = at(3, 4_800_000, None);
        assert!(!closed_split(&bank, &out));
        out[1] = at(1, 4_800_000, Some(12));
        assert!(!closed_split(&bank, &out));
        out[1].lot = 2;
        assert!(!closed_split(&bank, &out));
        assert!(!closed_split(&[], &[]));
    }
}

mod g14 {
    pub(crate) fn remainder_mm(
        log: u64,
        lengths: &[u64],
        kerf: u64,
        cuts: u64,
        trim: u64,
    ) -> Option<u64> {
        if log == 0 || lengths.is_empty() || lengths.contains(&0) {
            return None;
        }
        let waste = kerf.checked_mul(cuts)?.checked_add(trim)?;
        let used = lengths
            .iter()
            .try_fold(waste, |sum, &len| sum.checked_add(len))?;
        log.checked_sub(used)
    }

    #[test]
    fn one_continuous_span() {
        assert_eq!(remainder_mm(4_500, &[4_200], 4, 2, 100), Some(192));
        assert_eq!(remainder_mm(4_308, &[4_200], 4, 2, 100), Some(0));
        assert_eq!(remainder_mm(4_307, &[4_200], 4, 2, 100), None);
        assert_eq!(remainder_mm(2_500, &[4_200], 4, 2, 100), None);
        assert_eq!(remainder_mm(4_500, &[0], 4, 2, 100), None);
        assert_eq!(remainder_mm(4_500, &[1], u64::MAX, 2, 0), None);
    }
}

mod g15 {
    fn stable(trace: &[(f64, f64)]) -> bool {
        let Some(&(end_deg, _)) = trace.last() else {
            return false;
        };
        end_deg.abs() <= 1.0
            && trace.iter().all(|&(tilt_deg, slip_m)| {
                tilt_deg.is_finite()
                    && slip_m.is_finite()
                    && tilt_deg.abs() <= 5.0
                    && slip_m.abs() <= 0.020
            })
    }

    #[test]
    fn returning_upright_cannot_hide_a_tip() {
        let rest = (0.0, 0.0);
        assert!(stable(&[rest, (4.0, 0.010), rest]));
        assert!(!stable(&[rest, (9.0, 0.0), rest]));
        assert!(!stable(&[rest, (0.0, -0.025), rest]));
        assert!(!stable(&[rest, (f64::NAN, 0.0), rest]));
        assert!(!stable(&[]));
    }
}

mod g16 {
    #[test]
    fn two_arrivals_one_push_and_one_greeting() {
        use crate::g01::{AngularImpulse, Decision, Policy, Reading, Welcome};
        use crate::g02::greeting;
        use crate::g03::{Selection, member};
        use crate::g07::step;

        let ms = 1_000_000;
        let mut last_push_ns = None;
        let mut busy_until = 0;
        let mut rises = Vec::new();
        let mut bob = [0.0; 2];
        let mut previous_ms = 0;
        let mut pushes = 0;
        for (time_ms, excluded) in [(2600, true), (2700, false), (3150, false)] {
            for _ in previous_ms..time_ms {
                bob = step(bob, 0.0, 0.001);
            }
            previous_ms = time_ms;
            if !member(Selection::Both, true, true, excluded) {
                continue;
            }
            let at_ns = time_ms * ms;
            let reading = Reading {
                entered: true,
                at_ns,
                last_push_ns,
            };
            match Welcome.decide(&reading, &mut ()).unwrap() {
                Decision::Apply(AngularImpulse(j)) => {
                    bob[1] += j; // I = 1 kg·m² in this fixture
                    pushes += 1;
                    assert_eq!(bob[1], 0.2);
                    last_push_ns = Some(at_ns);
                }
                Decision::Pass => {}
                Decision::Release => panic!("unexpected release"),
            }
            if at_ns >= busy_until {
                let (edges, end) = greeting(at_ns).unwrap();
                rises.extend(
                    edges
                        .into_iter()
                        .filter_map(|(t, high)| high.then_some(t / ms)),
                );
                busy_until = end;
            }
        }
        assert_eq!(last_push_ns, Some(2700 * ms));
        assert_eq!(pushes, 1);
        assert!(bob[0] > 0.0);
        assert_eq!(rises, [2700, 2900, 3100, 3300]);
        assert_eq!(busy_until, 3500 * ms);
    }

    #[test]
    fn cut_geometry_closes_the_dry_wood_account() {
        use crate::g13::{Portion, closed_split};
        use crate::g14::remainder_mm;

        let rest = remainder_mm(4500, &[4200], 4, 2, 100).unwrap();
        // 0.01 m² × 500 kg/m³ gives 5 g per millimetre.
        let stock = |lot, mm, location| Portion {
            lot,
            grams: 5 * mm,
            location: Some(location),
        };
        let before = [stock(1, 4500, 10)];
        let after = [
            stock(2, 4200, 11),
            stock(3, 100, 12),
            stock(4, 8, 13),
            stock(5, rest, 14),
        ];
        assert_eq!(after[3].grams, 960);
        assert!(closed_split(&before, &after));
        assert!(!closed_split(&before, &after[..3]));
    }

    #[test]
    fn missing_owner_cannot_disappear_from_the_denominator() {
        use std::collections::BTreeSet;

        // Owner, subject kind, member, contract version, deployment.
        type Key = (&'static str, &'static str, &'static str, u32, &'static str);
        fn covered(native: &[Key], routes: &[Key]) -> bool {
            let required: BTreeSet<_> = native.iter().copied().collect();
            let implemented: BTreeSet<_> = routes.iter().copied().collect();
            !required.is_empty()
                && required.len() == native.len()
                && implemented.len() == routes.len()
                && required == implemented
        }

        let read = ("records", "record", "read.quantity", 1, "cell");
        let change = ("records", "record", "change.quantity", 1, "cell");
        let edit = ("components", "field", "set.text", 1, "desktop");
        let all = [read, change, edit];
        assert!(covered(&all, &[edit, read, change]));
        assert!(!covered(&[], &[]));
        assert!(!covered(&all, &[read, change]));
        assert!(!covered(&all, &[read, change, edit, edit]));
        let mut changed = all;
        changed[2].3 = 2;
        assert!(!covered(&changed, &all));
    }
}
