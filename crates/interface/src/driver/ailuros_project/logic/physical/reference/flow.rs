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

fn inspect(s: &Session, choice: &Selection, plan: &Plan, route: &Record) {
    let process = Process::read(s, &choice.process).unwrap();
    let tech = chip::library::Technology::read(s, &process, choice).unwrap();
    let def = route.product_text(s, "layout", "route.def").unwrap();
    let spef = route.product_text(s, "extraction", "parasitics.spef").unwrap();
    let routed = route.product_text(s, "layout", "layout.v").unwrap();
    // The only design here is the synthetic registered adder. Show the
    // router's actual port directions even if an independent reader fails.
    println!("Routed interface\n{}", routed.lines().take(14).collect::<Vec<_>>().join("\n"));
    let layout = chip::layout::Layout::read(def, &tech, plan);
    let rc = chip::spef::parse(spef);
    if let Err(reason) = &layout {
        println!("DEF readback · {reason}");
        for section in ["COMPONENTS", "PINS", "SPECIALNETS", "NETS"] {
            if let Some(start) = def.lines().position(|line| line.starts_with(section)) {
                for line in def.lines().skip(start).take(8) {
                    println!("{}", line.chars().take(160).collect::<String>());
                }
            }
        }
    }
    if let Err(reason) = &rc {
        println!("SPEF readback · {reason}");
        let row = reason.split_whitespace().last()
            .and_then(|n| n.trim_end_matches('.').parse::<usize>().ok())
            .unwrap_or(1);
        for (i, line) in spef.lines().enumerate().skip(row.saturating_sub(4)).take(8) {
            println!("{} {}", i + 1, line.chars().take(160).collect::<String>());
        }
    }
    let layout = layout.unwrap();
    for gate in &plan.gates {
        let trace = layout.describe(gate, &tech).unwrap();
        assert!(trace.contains(&gate.name), "{trace}");
    }
    let rc = rc.unwrap();
    assert!(!rc.is_empty());
    let differences = chip::spef::compare(&layout, &rc);
    if !differences.is_empty() {
        for (name, net) in layout.nets.iter().filter(|(_, net)| !net.supply) {
            let extracted = rc.get(name);
            if !extracted.is_some_and(|n| n.pins.keys().eq(net.ends.iter())) {
                let pins = extracted.map(|n| n.pins.keys().collect::<Vec<_>>());
                println!("First terminal mismatch on {name} · DEF {:?} · SPEF {pins:?}", net.ends);
                break;
            }
        }
    }
    assert!(differences.is_empty(), "{differences:?}");
    let cap: f64 = rc.values().map(|net| net.capacitance_ff).sum();
    let resistance: f64 = rc.values().map(|net| net.series_sum()).sum();
    println!(
        "{} gates · {} extracted nets · {cap} fF · {resistance} Ω summed",
        plan.gates.len(),
        rc.len()
    );
    assert!(cap.is_finite() && cap > 0. && resistance.is_finite() && resistance > 0.);

    // Match the routed Verilog and each buffered path to the logical
    // driver before attributing capacitance or transitions to that net.
    use chip::verification::{connectivity, power};
    connectivity::netlist(routed, &layout, &tech).unwrap();
    let logical = connectivity::correspondence(&layout, plan, &tech).unwrap();
    let tile = Key::new(Native::KIND, "tile")
        .unwrap()
        .result::<Analysis>(s)
        .unwrap()
        .data
        .report
        .vectors;
    let budget = power::Budget {
        ambient_c: 25.,
        k_per_w: 30.,
        power_mw: 10.,
        output_load_ff: 6.,
        reserve_percent: 20.,
        junction_limit_c: 85.,
    };
    assert_eq!(plan.clock.output_load_ff, budget.output_load_ff);
    assert_eq!(plan.clock.period_ns, 10.);
    let activity = power::activity(&layout, plan, &tech, &rc, &tile, &logical, budget).unwrap();
    assert_eq!(activity.pairs, 40);
    assert_eq!(activity.transitions["clk"], 40);
    // The register latency rotates a repeated tile by one sample. Count
    // wraparound rises as well as those within the 40 observed pairs.
    let values: Vec<_> = tile.iter().map(|v| v.pixel.saturating_add(v.bias)).collect();
    for bit in 0..8 {
        let mask = 1_u8 << bit;
        let expected = (0..values.len())
            .filter(|&i| values[i] & mask == 0 && values[(i + 1) % values.len()] & mask != 0)
            .count();
        assert_eq!(activity.transitions[&format!("result[{bit}]")], expected);
    }
    let wire_ff: f64 = logical
        .iter()
        .map(|(net, signal)| rc[net].capacitance_ff * activity.transitions[signal] as f64)
        .sum::<f64>()
        / 40.;
    assert!(wire_ff > 0.);
    assert!((activity.with_wires_ff - activity.capacitive_ff - wire_ff).abs() < 1e-6);
    let [point] = tech.operating.as_slice() else {
        panic!("expected one TT view")
    };
    assert_eq!((point.voltage, point.temperature_c), (1.1, 25.));
    let heat = activity.solve(&tech.models, point, 10., budget, 85.).unwrap();
    // fF × V² × 100 MHz, expressed in milliwatts.
    let delta_mw = wire_ff * 1e-15 * 1.1 * 1.1 * 100e6 * 1e3;
    assert!((heat.dynamic_mw - heat.before_mw - delta_mw).abs() < 1e-9);
    let expected_mw = (heat.dynamic_mw + heat.leakage_mw) * 1.2;
    assert!((heat.reserved_mw - expected_mw).abs() < 1e-9);
    assert!((heat.junction_c - 25. - 0.03 * expected_mw).abs() < 1e-6);
    assert!(heat.thermal_margin_c > 0. && heat.power_margin_mw > 0.);
    println!(
        "40-pair repeated tile · {wire_ff} fF switched wire · {delta_mw} mW added · {} mW with reserve · {} °C junction. TT study only.",
        heat.reserved_mw, heat.junction_c
    );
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
        assert_eq!(route.outcome, Outcome::Routed { violations: 0 });
        // Read back physical results independently. A broken contact must
        // not hide a separate constraint failure (or vice versa).
        let physical = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert!(chip::text(s, &chip::product(STUDY, "layout", "route.def").unwrap()).is_err());
            assert!(route.product_text(s, "layout", "mapped.v").is_err());
            inspect(s, &choice, &mapping.plan, &route);
        }));
        let stage = Step::Timing("tt".into());
        let timing = execute(s, stage.clone(), "3.1.0");
        let Outcome::Timed(margins) = timing.outcome else {
            panic!("missing timing paths")
        };
        // Two eight-bit input banks, eight result flops and eight output ports.
        assert_eq!((margins.setup.len(), margins.hold.len()), (32, 32));
        assert!(margins.passed(), "{}", margins.describe());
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
        assert!(route.product_text(s, "layout", "route.def").is_err());
        println!("Constraint edit withdrew the retained timing result · {why}");
        if let Err(error) = physical {
            std::panic::resume_unwind(error);
        }
    });
}
