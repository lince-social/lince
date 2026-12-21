use super::*;
use chip::jobs::{Outcome, Record, Step};
use std::path::PathBuf;

const STUDY: &str = "pipeline";

fn execute(s: &mut Session, stage: Step, version: &str) -> Record {
    let bin = PathBuf::from(std::env::var_os("LINCE_SILICON_BIN").unwrap());
    let request = jobs::prepare(s, STUDY, stage.clone()).unwrap();
    let tool = External::reference(request.adapter(), bin, version.into());
    let pin = tool.pin();
    let digest = tool.fingerprint().unwrap();
    println!("{pin} · SHA-256 {digest}");
    let run = jobs::dispatch(request, tool).unwrap();
    run().unwrap().stage(s).unwrap();
    let review = jobs::prepare(s, STUDY, stage).unwrap().review(s).unwrap();
    assert_eq!(review.program_sha256, digest);
    assert_eq!(review.producer, pin);
    println!("{}\n{:?}", review.outcome.describe(), review.products.0);
    review
}

fn inspect(s: &Session, choice: &Selection, plan: &Plan) {
    let process = Process::read(s, &choice.process).unwrap();
    let tech = chip::library::Technology::read(s, &process, choice).unwrap();
    let def = chip::product(STUDY, "layout", "route.def").unwrap();
    let layout = chip::layout::Layout::read(chip::text(s, &def).unwrap(), &tech, plan).unwrap();
    for gate in &plan.gates {
        let trace = layout.describe(gate, &tech).unwrap();
        assert!(trace.contains(&gate.name), "{trace}");
    }
    let spef = chip::product(STUDY, "extraction", "parasitics.spef").unwrap();
    let rc = chip::spef::parse(chip::text(s, &spef).unwrap()).unwrap();
    assert!(!rc.is_empty());
    let differences = chip::spef::compare(&layout, &rc);
    assert!(differences.is_empty(), "{differences:?}");
    let cap: f64 = rc.values().map(|net| net.capacitance_ff).sum();
    let resistance: f64 = rc.values().map(|net| net.series_sum()).sum();
    println!(
        "{} gates · {} extracted nets · {cap} fF · {resistance} Ω summed",
        plan.gates.len(),
        rc.len()
    );
    assert!(cap.is_finite() && cap > 0. && resistance.is_finite() && resistance > 0.);
}

#[test]
#[ignore = "needs Icarus, OpenROAD, OpenSTA, the signed tool closure and open reference kit"]
fn route_and_time_registered_pixels() {
    with_project(|s, case| {
        let choice = kit::local(s);
        let config = StudyConfig {
            case,
            choice: choice.clone(),
        };
        let key = Key::new(Physical::KIND, STUDY).unwrap();
        change(s, key.edit(&config).unwrap());
        let map = Physical.prepare(s, key.clone(), config).unwrap();
        map().unwrap().stage(s).unwrap();
        let mapping = key.result::<Mapping>(s).unwrap().data;
        assert_eq!(mapping.pairs, 65536);
        assert_eq!(mapping.plan.equivalence().unwrap(), 65536);
        let route = execute(s, Step::Route, "26Q3");
        let stage = Step::Timing("tt".into());
        let timing = execute(s, stage.clone(), "3.1.0");
        assert_eq!(route.outcome, Outcome::Routed { violations: 0 });
        let Outcome::Timed(margins) = timing.outcome else {
            panic!("missing timing paths")
        };
        // Two eight-bit input banks, eight result flops and eight output ports.
        assert_eq!((margins.setup.len(), margins.hold.len()), (32, 32));
        assert!(margins.passed(), "{}", margins.describe());
        inspect(s, &choice, &mapping.plan);
        let previous = jobs::prepare(s, STUDY, stage.clone()).unwrap();
        let changed = Clock {
            period_ns: 9.,
            ..Clock::default()
        };
        change(
            s,
            Edit::Source {
                path: choice.constraints.clone(),
                bytes: changed.sdc().unwrap().into_bytes(),
            },
        );
        let why = previous.review(s).unwrap_err();
        assert!(why.contains(&choice.constraints), "{why}");
        assert!(jobs::prepare(s, STUDY, stage).is_err());
        println!("Constraint edit withdrew the retained timing result · {why}");
    });
}
