use lince_ailuros_project::ledger::day::{Day, Draw, Offer, Pack, Span, Task};
const NOON: f64 = 43200.;
fn noon() -> Day {
    Day {
        period: "day 1".into(),
        boundary: "DC bus".into(),
        seconds: 86400.,
        pack: Pack {
            serial: "cell".into(),
            installation: "holder/5/0".into(),
            initial_wh: 1.,
            minimum_wh: 0.,
            capacity_wh: 5.,
            reserve_wh: 0.,
            charge_w: 10.,
            output_w: 14400.,
            charge_eff: 1.,
            output_eff: 1.,
            self_discharge_w: 0.,
        },
        unavailable: vec![],
        recovered: vec![],
        offers: vec![Offer {
            span: Span::new(0., NOON),
            watts: 4. / 12.,
        }],
        loads: vec![Draw {
            span: Span::new(NOON, NOON + 1.),
            unit: "reader".into(),
            task: Task::Work,
            watts: 14400.,
            origin: "noon impulse".into(),
        }],
        protected_wh: [0.; 3],
    }
}
fn near(x: f64, expected: f64) {
    assert!((x - expected).abs() < 1e-8, "got {x}, expected {expected}")
}
#[test]
fn storage_schedule() {
    let mut day = noon();
    let morning = day.run().unwrap();
    near(morning.served_wh, 4.);
    near(morning.missed_wh, 0.);
    near(morning.closing_wh, 1.);
    near(morning.residual(), 0.);
    day.offers[0] = Offer {
        span: Span::new(18. * 3600., 19. * 3600.),
        watts: 4.,
    };
    let evening = day.run().unwrap();
    near(evening.served_wh, 1.);
    near(evening.missed_wh, 3.);
    near(evening.closing_wh, 4.);
    near(evening.by_unit["reader"].missed_s, 0.75);
    near(evening.residual(), 0.);
    day.offers[0] = Offer {
        span: Span::new(0., NOON),
        watts: 0.5,
    };
    let surplus = day.run().unwrap();
    near(surplus.unused_wh, 2.);
    near(surplus.closing_wh, 1.);
    near(surplus.rows[0].span.until, 8. * 3600.);
    near(surplus.residual(), 0.);
    assert_eq!(day.pack.initial_wh, 1.);
}
#[test]
fn coincident_supply_bypasses_a_full_pack_and_losses_count_once() {
    let mut day = noon();
    day.seconds = 3600.;
    day.pack.initial_wh = 5.;
    day.pack.output_eff = 0.5;
    day.pack.charge_eff = 0.5;
    day.loads[0].span = Span::new(0., 3600.);
    day.loads[0].watts = 4.;
    day.offers[0] = Offer {
        span: Span::new(0., 3600.),
        watts: 4.,
    };
    let direct = day.run().unwrap();
    near(direct.unused_wh, 0.);
    near(direct.closing_wh, 5.);
    near(direct.losses_wh, 0.);
    day.offers[0].watts = 2.;
    day.pack.reserve_wh = 3.;
    let part = day.run().unwrap();
    near(part.closing_wh, 1.);
    near(part.losses_wh, 2.);
    near(part.below_reserve_s, 1800.);
    day.unavailable = vec![Span::new(0., 1800.)];
    let off = day.run().unwrap();
    near(off.closing_wh, 3.);
    near(off.missed_wh, 1.);
    near(off.losses_wh, 1.);
    day.offers[0].watts = 6.;
    day.pack.initial_wh = 2.;
    day.pack.self_discharge_w = 0.25;
    let recharged = day.run().unwrap();
    near(recharged.unused_wh, 1.);
    near(recharged.losses_wh, 0.75);
    near(recharged.closing_wh, 2.25);
    near(recharged.residual(), 0.);
}

#[test]
fn missed_propulsion_cannot_supply_a_braking_credit_twice() {
    let mut day = noon();
    day.seconds = 7200.;
    day.offers.clear();
    day.loads[0] = Draw {
        unit: "motor".into(),
        origin: "travel:drive".into(),
        span: Span::new(0., 3600.),
        watts: 2.,
        task: Task::Travel,
    };
    let braking = Draw {
        span: Span::new(3600., 7200.),
        watts: 0.,
        ..day.loads[0].clone()
    };
    day.loads.push(braking.clone());
    let credit = Draw {
        watts: 1.,
        ..braking
    };
    day.recovered.push(credit.clone());
    near(day.run().unwrap().closing_wh, 0.);
    day.pack.initial_wh = 2.;
    let whole = day.run().unwrap();
    near(whole.closing_wh, 1.);
    near(whole.returned_wh, 1.);
    day.recovered.push(credit);
    assert!(day.run().is_err());
}

#[test]
fn schedule_never_postpones_protected_work_or_offers_a_shortfall() {
    use lince_ailuros_project::ledger::policy::{Change, project, unchanged};
    let mut d = noon();
    d.protected_wh = [0.25, 0.25, 0.25];
    d.pack.reserve_wh = 0.75;
    d.loads[0].task = Task::Optional;
    d.loads.push(Draw {
        unit: "card".into(),
        origin: "save".into(),
        span: Span::new(70000., 73600.),
        task: Task::Save,
        watts: 0.25,
    });
    let base = unchanged(&d).unwrap();
    let moved = project(&d, Change::Defer { by_s: 120. }).unwrap();
    assert!(moved.proposal(&base, "same card and pack").is_ok());
    assert!(project(&d, Change::Defer { by_s: NOON }).is_err());
    d.loads[1].watts = 0.5;
    let over = project(&d, Change::Defer { by_s: 120. }).unwrap();
    assert!(over.proposal(&base, "same card and pack").is_err());
    d.unavailable.push(Span::new(70000., 73600.));
    d.loads[1].watts = 0.25;
    assert!(
        unchanged(&d)
            .unwrap()
            .objections
            .iter()
            .any(|word| word.contains("Save"))
    );
}

#[test]
fn a_dock_cannot_power_the_trip_to_reach_it() {
    use lince_ailuros_project::ledger::policy::{Change, project};
    let mut d = noon();
    d.offers.clear();
    d.loads.clear();
    d.pack.reserve_wh = 0.75;
    d.protected_wh = [0.25; 3];
    let dock = || Change::Return {
        leg: vec![Draw {
            span: Span::new(0., 3600.),
            watts: 1.,
            task: Task::Travel,
            unit: "motor".into(),
            origin: "run:return".into(),
        }],
        charge: Offer {
            span: Span::new(3600., 7200.),
            watts: 4.,
        },
    };
    assert!(project(&d, dock()).unwrap_err().contains("before arrival"));
    d.pack.initial_wh = 1.75;
    let arrived = project(&d, dock()).unwrap();
    near(arrived.missed_wh, 0.);
    assert!(arrived.objections.is_empty());
}

#[test]
fn parallel_units_share_one_elapsed_task_interval() {
    let mut d = noon();
    d.offers.clear();
    d.pack.initial_wh = 0.;
    d.loads.push(Draw {
        unit: "second reader".into(),
        ..d.loads[0].clone()
    });
    let f = d.run().unwrap();
    near(f.tasks[&Task::Work].active_s, 1.);
    near(f.tasks[&Task::Work].missed_s, 1.);
    near(f.tasks[&Task::Work].missed_wh, 8.);
    near(f.by_unit["reader"].missed_wh, 4.);
    near(f.by_unit["second reader"].missed_wh, 4.);
}

#[test]
fn reduced_video_and_an_inspected_spare_preserve_the_original_schedule() {
    use lince_ailuros_project::ledger::policy::{Change, project, unchanged};
    let mut d = noon();
    d.offers.clear();
    d.pack.initial_wh = 4.;
    d.pack.reserve_wh = 0.75;
    d.protected_wh = [0.25; 3];
    d.loads[0].task = Task::Video;
    let base = unchanged(&d).unwrap();
    near(base.missed_wh, 0.75);
    let video = project(
        &d,
        Change::Video {
            original: 60.,
            proposed: 30.,
            fixed_fraction: 0.5,
        },
    )
    .unwrap();
    near(video.missed_wh, 0.);
    let proposal = video.proposal(&base, "linear variable load").unwrap();
    assert!(proposal.contains("If declined"));
    assert!(proposal.contains("0.750000 Wh missed"));
    let swap = |serial: &str| Change::Exchange {
        window: Span::new(10., 11.),
        replacement: Pack {
            serial: serial.into(),
            installation: "spare".into(),
            initial_wh: 5.,
            ..d.pack.clone()
        },
    };
    assert!(project(&d, swap("cell")).is_err());
    let exchange = project(&d, swap("second")).unwrap();
    assert_eq!(exchange.accounts.len(), 2);
    near(exchange.missed_wh, 0.);
    let mut busy = d.clone();
    busy.loads.push(Draw {
        span: Span::new(10., 11.),
        watts: 1800.,
        ..d.loads[0].clone()
    });
    near(project(&busy, swap("second")).unwrap().missed_wh, 0.5);
    assert_eq!(unchanged(&d).unwrap(), base);
}
