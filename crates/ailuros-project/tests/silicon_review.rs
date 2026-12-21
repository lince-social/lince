//! The probe library and all worker replies below are synthetic. A probe
//! exercises the registered mapping and evidence lifecycle, never a PDK
//! qualification or permission to fabricate.
use lince_ailuros_package::{Limits, Role, dependencies::Item, read::Archive};
use lince_ailuros_project::{
    dependencies::{Change, Decision, Permissions},
    session::{Edit, Expectation, Recipient, Seed, Session, sha256_hex},
    silicon::{
        clock::Clock,
        gates::{self, Function, Library, Origin, Plan},
        jobs::{Record, Request, ResultSet, Step, timing::Margins},
        library::{
            template,
            template::{cells as library, kit},
        },
        process::{Asset, Corner, Process, Terms, View},
        technology::Conditions,
        *,
    },
};
use std::collections::{BTreeMap, BTreeSet};

const HDL: &str = r#"module pixel_add(input logic [7:0] pixel, input logic [7:0] bias, output logic [7:0] result);
wire [8:0] sum;
assign sum = {1'b0,pixel} + {1'b0,bias};
assign result = sum[8] ? 8'hff : sum[7:0];
endmodule
"#;
fn json(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}
fn sample_lef() -> Vec<u8> {
    let mut lef = String::new();
    for (name, cell) in template::models().circuits {
        lef.push_str(&format!(
            "MACRO {name}\n SITE row1 ; SIZE {} BY 1.2 ;\n",
            f64::from(cell.width_nm) / 1000.
        ));
        for pin in cell
            .inputs
            .into_iter()
            .chain([cell.output, "VDD".into(), "VSS".into()])
        {
            lef.push_str(&format!("PIN {pin}\nEND {pin}\n"))
        }
        lef.push_str(&format!("END {name}\n"))
    }
    lef.into_bytes()
}
fn declare(s: &mut Session, change: Change) {
    let preview = s.preview(&Edit::Dependency(change)).unwrap();
    s.apply(preview).unwrap();
}
fn example(terms: Terms) -> (Session, Process, Selection) {
    let (mut s, _) = Session::new_project("Sample", Seed::Sheet).unwrap();
    let mut assets = BTreeMap::new();
    let corner = Corner {
        liberty: "lib".into(),
        conditions: "typical".into(),
        voltage: 1.,
        temperature_c: 25.,
    };
    let point = Conditions {
        corner: "tt".into(),
        voltage: 1.,
        temperature_c: 25.,
        process_factor: 1.,
        extraction: "extract".into(),
    };
    for (key,view,bytes) in [
        ("kit",View::Kit,json(&kit())),
        ("logic",View::Logic,json(&library())),
        ("tech",View::Technology,b"UNITS\n DATABASE MICRONS 1000 ;\nEND UNITS\nLAYER M1 DIRECTION HORIZONTAL ; WIDTH 0.04 ; END M1\nLAYER M2 DIRECTION VERTICAL ; WIDTH 0.04 ; END M2\nLAYER M3 DIRECTION HORIZONTAL ; WIDTH 0.04 ; END M3\nLAYER M4 DIRECTION VERTICAL ; WIDTH 0.04 ; END M4\nLAYER V12 TYPE CUT ; END V12\nLAYER V23 TYPE CUT ; END V23\nLAYER V34 TYPE CUT ; END V34\n".to_vec()),
        ("cells",View::Cells,sample_lef()),
        ("rules",View::Rules,json(&template::rules())),
        ("devices",View::Devices,json(&template::models())),
        ("layers",View::LayerMap,json(&template::stack())),
        ("fab",View::Fabrication,b"fixture only".to_vec()),
        ("extract",View::Extraction,b"fixture wire model".to_vec()),
        ("typical",View::Corner,json(&point)),
        ("lib",View::Liberty,b"library(probe) {\ntime_unit : \"1ns\";\ncapacitive_load_unit (1, pf);\nnom_voltage : 1;\nnom_temperature : 25;\nnom_process : 1;\n}\n".to_vec()),
    ]{
        let member=format!("logic/process/demo/{key}{}",view.extension());
        let sha256=sha256_hex(&bytes);
        s.stage_source(&member,bytes,Role::Source).unwrap();
        let dep=format!("demo-{key}");
        declare(&mut s,Change::Add(Box::new(Item{affects:vec![format!("silicon.demo.{key}")],
            alternative:None,digest_scope:None,id:dep.clone(),included:true,kind:"process-view".into(),
            license:"CC0-1.0".into(),origin:"synthetic".into(),reason:None,redistribution:"permitted".into(),
            revision:"1".into(),sha256:Some(sha256.clone()),source:"https://example.invalid/probe".into()})));
        declare(&mut s, Change::Authorize(
            Box::new(Decision::accept(&dep, "reviewer")),
            Permissions { project: true, manufacture: true, bundle: false },
        ));
        assets.insert(key.into(),Asset{view,member,sha256,revision:"1".into(),dependency:dep,license:"CC0-1.0".into(),
            terms:if key=="kit"{terms}else{Terms::Share}});
    }
    let p = Process {
        id: "demo".into(),
        revision: "1".into(),
        assets,
        corners: BTreeMap::from([("tt".into(), corner)]),
    };
    let c = Selection {
        process: p.id.clone(),
        corners: vec!["tt".into()],
        constraints: "logic/core.sdc".into(),
        views: p.assets.keys().cloned().collect(),
        utilization_percent: 60,
        aspect: 1.,
    };
    for (path, bytes) in [
        (Process::path(&p.id), json(&p)),
        (
            c.constraints.clone(),
            Clock::default().sdc().unwrap().into_bytes(),
        ),
        ("logic/pixel.sv".into(), HDL.as_bytes().to_vec()),
    ] {
        s.stage_source(&path, bytes, Role::Source).unwrap();
    }
    (s, p, c)
}

fn mapped(s: &mut Session, p: &Process, c: &Selection) -> (Plan, Versions) {
    let mut input = p.freeze(s, c, false).unwrap();
    input.add(s, "logic/pixel.sv").unwrap();
    input.add(s, &c.constraints).unwrap();
    let origins = ["pixel", "bias", "result"].map(|signal| Origin {
        source: "logic/pixel.sv".into(),
        signal: signal.into(),
        operation: 4,
    });
    let plan = gates::map(library(), c, Clock::default(), origins).unwrap();
    assert_eq!(plan.equivalence().unwrap(), 65536);
    let code = plan.netlist().unwrap();
    s.stage_derived(
        &product("study", "layout", "mapped.v").unwrap(),
        code.into_bytes(),
        input.0.keys().cloned().collect(),
        "probe mapper".into(),
    )
    .unwrap();
    (plan, input)
}
fn save(s: &mut Session, output: ResultSet) {
    let r = output.record;
    let inputs: Vec<_> = r.inputs.0.keys().cloned().collect();
    for (file, data) in output.files {
        s.stage_derived(&file, data, inputs.clone(), r.producer.clone())
            .unwrap();
    }
    s.stage_derived(
        &r.step.report("study").unwrap(),
        json(&r),
        inputs,
        r.producer,
    )
    .unwrap();
}
fn paths(plan: &Plan, slack: &str) -> String {
    let ends = plan
        .gates
        .iter()
        .filter(|g| g.function == Function::Dff)
        .map(|g| g.name.clone())
        .chain((0..8).map(|i| format!("result[{i}]")))
        .collect::<Vec<_>>();
    let mut text = "corner tt\n".to_owned();
    for (header, kind) in [("setup", "max"), ("hold", "min")] {
        text.push_str(&format!("{header} paths\n"));
        for end in &ends {
            let start = if let Some(g) = plan.gates.iter().find(|g| g.name == *end) {
                if g.to.starts_with("result[") {
                    "g0"
                } else {
                    &g.from[0]
                }
            } else {
                &plan.gates.iter().find(|g| g.to == *end).unwrap().name
            };
            text.push_str(&format!(
                "Startpoint: {start}\nEndpoint: {end}\nPath Type: {kind}\n{slack}\n"
            ));
        }
    }
    text
}

#[test]
fn silicon_review() {
    use lince_mixed_signal::hdl::sv::{
        Design,
        pixels::{self, Vector},
    };
    let (mut s, p, c) = example(Terms::Share);
    p.independent(&s, &c).unwrap();
    let d = Design::parse(HDL, "pixel_add").unwrap();
    assert_eq!(
        pixels::compare(d, ["pixel", "bias", "result"], Vector::exhaustive(), 0)
            .unwrap()
            .failed,
        0
    );
    let (plan, input) = mapped(&mut s, &p, &c);
    let request = |s: &Session, step: Step| {
        Request::prepare(s, "study", &c, &plan, input.clone(), step).unwrap()
    };
    let layout=request(&s,Step::Route).execute("openroad.flow · synthetic".into(),"ab".repeat(32),|inputs|{
        let files=inputs.into_iter().collect::<BTreeMap<_,_>>();
        let constraints=std::str::from_utf8(&files["constraints"]).unwrap();
        assert!(constraints.contains("set_input_delay 1 -clock core [all_inputs -no_clocks]"));
        assert!(constraints.contains("set_load -min -pin_load 0 [get_ports result*]"));
        assert!(constraints.contains("set_load -max -pin_load 0.006 [get_ports result*]"));
        let script = std::str::from_utf8(&files["script"]).unwrap();
        let clock = script.lines().find(|line| line.starts_with("clock_tree_synthesis ")).unwrap();
        assert!(clock.contains("-root_buf ") && clock.contains("-buf_list "));
        assert!(clock.split_whitespace().any(|arg| arg == "-dont_use_dummy_load"));
        Ok(BTreeMap::from([
            ("route.def".into(),b"DESIGN lince_top ;\nEND COMPONENTS\n+ ROUTED\nEND NETS\nEND DESIGN\n".to_vec()),
            ("layout.v".into(),files["netlist"].clone()),
            ("parasitics.spef".into(),b"*SPEF \"IEEE 1481-1998\"\n*DESIGN \"lince_top\"\n*D_NET n 0.1\n*CAP\n*RES\n*END\n".to_vec()),
            ("flow.rpt".into(),b"lince_top routed\nviolations 0\n".to_vec())]))
    }).unwrap();
    save(&mut s, layout);
    let timing = Step::Timing("tt".into());
    let report = paths(&plan, "0.0900 slack (MET)");
    let result = request(&s, timing.clone())
        .execute(
            "opensta.timing · synthetic".into(),
            "de".repeat(32),
            |args| {
                assert!(args.iter().any(|(name, _)| *name == "spef"));
                let constraints = &args
                    .iter()
                    .find(|(key, _)| *key == "constraints")
                    .unwrap()
                    .1;
                assert!(
                    std::str::from_utf8(constraints)
                        .unwrap()
                        .contains("set_load -max -pin_load 0.006 [get_ports result*]")
                );
                Ok(BTreeMap::from([(
                    "timing.rpt".into(),
                    report.clone().into_bytes(),
                )]))
            },
        )
        .unwrap();
    save(&mut s, result);
    let ready = request(&s, timing.clone());
    let record = ready.review(&s).unwrap();
    assert!(record.outcome.passed());
    assert_eq!(record.clock.period_ns, 10.);
    assert!(
        Margins::read(
            &report.replace("setup paths", "unconstrained endpoint\nsetup paths"),
            "tt",
            &plan
        )
        .is_err()
    );
    assert!(
        Margins::read(
            &report.replacen("Endpoint: g0\n", "Endpoint: g1\n", 1),
            "tt",
            &plan
        )
        .is_err()
    );
    assert!(Margins::read(&report, "ff", &plan).is_err());
    assert!(
        Margins::read(
            &report.replacen("Startpoint: pixel[0]", "Startpoint: bias[0]", 1),
            "tt",
            &plan
        )
        .is_err()
    );
    assert!(
        !Margins::read(&paths(&plan, "-0.002 slack (VIOLATED)"), "tt", &plan)
            .unwrap()
            .passed()
    );
    let mut wrong = plan.clone();
    wrong.gates[16].from[0] = "pixel[0]".into();
    assert!(wrong.equivalence().is_err());
    let edit = Edit::Source {
        path: c.constraints.clone(),
        bytes: Clock {
            period_ns: 1.,
            input_ns: 0.1,
            output_ns: 0.1,
            ..Clock::default()
        }
        .sdc()
        .unwrap()
        .into_bytes(),
    };
    let change = s.preview(&edit).unwrap();
    s.apply(change).unwrap();
    assert!(ready.review(&s).unwrap_err().contains(&c.constraints));
    assert!(
        Record::read(&s, "study", &timing)
            .unwrap()
            .inputs
            .current(&s)
            .is_err()
    );
    assert!(Request::prepare(&s, "study", &c, &plan, input, Step::Route).is_err());
    assert!(Clock::parse("source malicious.tcl").is_err());
}

#[test]
fn silicon_review_reopens_without_the_kit() {
    let (mut s, p, c) = example(Terms::Share);
    assert!(p.unavailable(&s, &c, false).unwrap().is_empty());
    let missing = &p.assets["kit"].member;
    s.unstage_source(missing).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let file = scratch.path().join("probe.ailuros");
    assert!(
        s.save_revision(&file, Expectation::absent())
            .unwrap()
            .receipt()
            .is_some()
    );
    let mut archive = Archive::open_path(&file).unwrap();
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
    let kit = Process::read(&reopened, "demo").unwrap();
    let blocked = kit.unavailable(&reopened, &c, false).unwrap();
    assert_eq!(
        blocked.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "floorplan",
            "power distribution",
            "placement",
            "clock distribution",
            "routing",
            "DRC",
            "LVS",
            "extraction",
            "post-route timing",
            "setup",
            "hold",
            "power",
            "thermal",
            "layout exchange",
            "manufacturing review"
        ])
    );
    for needed in blocked.values() {
        assert_eq!(needed, &BTreeSet::from([missing.clone()]))
    }
    assert!(
        kit.freeze(&reopened, &c, false)
            .unwrap_err()
            .contains(missing)
    );
    assert_eq!(
        library(),
        Library::read(reopened.bytes_of(&p.assets["logic"].member).unwrap()).unwrap()
    );
    assert_eq!(text(&reopened, "logic/pixel.sv").unwrap(), HDL);
}
#[test]
fn silicon_review_withholds_restricted_inputs_and_derivatives() {
    let (mut s, p, c) = example(Terms::Local);
    let _ = mapped(&mut s, &p, &c);
    assert!(p.freeze(&s, &c, false).is_ok());
    assert!(p.independent(&s, &c).unwrap_err().contains("demo-kit"));
    let kit = &p.assets["kit"].member;
    let data = s.bytes_of(kit).unwrap().to_vec();
    let duplicate = "logic/alias.mem";
    s.stage_source(duplicate, data.clone(), Role::Source)
        .unwrap();
    let net = product("study", "layout", "mapped.v").unwrap();
    let downstream = "evidence/derived/probe.txt";
    s.stage_derived(
        downstream,
        b"restricted delay".to_vec(),
        vec![net.clone()],
        "probe".into(),
    )
    .unwrap();
    let copy = s.recipient_copy();
    let handoff = s
        .prepare_handoff(&Recipient {
            id: "independent".into(),
            operations: vec![],
            services: false,
            local_libraries: false,
            tokens: false,
        })
        .unwrap();
    for path in [kit.as_str(), duplicate, &net, downstream] {
        assert!(!copy.members.contains_key(path), "{path}");
        assert!(copy.withheld.iter().any(|(p, _)| p == path));
        assert!(!handoff.include.iter().any(|v| v == path));
        assert!(s.bytes_of(path).is_some());
    }
    assert!(copy.members.contains_key(&Process::path("demo")));
    for (bytes, input) in [
        (data, "logic/pixel.sv"),
        (b"new derived content".to_vec(), downstream),
    ] {
        assert!(
            s.stage_derived(
                "release/renamed.bin",
                bytes,
                vec![input.into()],
                "probe".into()
            )
            .is_err()
        );
    }
    assert!(s.bytes_of("release/renamed.bin").is_none());
}

#[test]
fn from_a_shared_signal_to_one_gate_and_its_clock_contacts() {
    use lince_ailuros_project::silicon::{
        geometry::{
            Drawing,
            check::{self, Kind},
        },
        library::Technology,
    };

    let (mut s, process, selection) = example(Terms::Share);
    let tech = Technology::read(&s, &process, &selection).unwrap();
    let (plan, _) = mapped(&mut s, &process, &selection);
    let clock = plan.instances("clk").unwrap();
    assert_eq!(clock.len(), 24);
    let first = plan.focus("clk", "").unwrap();
    assert_eq!(first.from[0], "pixel[0]");
    let next = plan.next_instance("clk", "").unwrap();
    assert_eq!(next.from[0], "bias[0]");
    assert_eq!(
        plan.next_instance("clk", &clock[23].name).unwrap().name,
        first.name
    );
    assert_eq!(
        plan.next_instance("critical", "").unwrap().name,
        plan.path("critical").unwrap()[0].name
    );
    assert!(plan.focus("pixel[0]", &next.name).is_err());
    let gate = plan.focus("clk", &next.name).unwrap();
    assert_eq!(gate.origin.signal, "bias");
    assert_eq!(
        plan.path(&gate.name).unwrap().last().unwrap().name,
        next.name
    );
    let master = &plan.library.cells[&gate.function];
    let pin = &master.inputs[1];
    assert_eq!(gate.from[1], "clk");
    assert_eq!(pin, "CK");
    let mut d = Drawing::exercise(&tech, &master.name).unwrap();
    let circuit = d.circuit(&tech).unwrap();
    let (device, _) = circuit
        .transistors
        .iter()
        .find(|(_, t)| &t.gate == pin)
        .unwrap();
    let contact = format!("{device}.G");
    assert!(
        circuit
            .describe(&tech.kit, pin)
            .unwrap()
            .contains(device.as_str())
    );
    let audit = check::inspect(&d, &tech).unwrap();
    let metal = audit.highlight(&d, &tech, pin).unwrap();
    assert_eq!(metal, audit.highlight(&d, &tech, &contact).unwrap());
    assert!(metal.is_disjoint(&audit.highlight(&d, &tech, "D").unwrap()));
    assert!(metal.iter().any(|id| id.starts_with("bar")));
    assert!(metal.iter().any(|id| id.starts_with("pad")));
    let id = metal.iter().find(|id| id.starts_with("contact")).unwrap();
    let via = d.shapes.remove(id).unwrap();
    let key = "clock_contacts";
    d.save(&mut s, &process.id, key).unwrap();
    let path = View::Geometry.path(&process.id, key).unwrap();
    let mut restored = Drawing::read(&s, &path).unwrap();
    let broken = check::inspect(&restored, &tech).unwrap();
    assert!(broken.findings.iter().any(|f| f.kind == Kind::Open));
    restored.shapes.insert(id.clone(), via);
    restored.save(&mut s, &process.id, key).unwrap();
    let repaired = Drawing::read(&s, &path).unwrap();
    let checked = check::inspect(&repaired, &tech).unwrap();
    assert!(checked.findings.is_empty(), "{}", checked.describe());
    assert_eq!(
        checked.highlight(&repaired, &tech, &contact).unwrap(),
        metal
    );
}

#[test]
fn silicon_review_returns_separate_contact_spacing_and_timing_findings() {
    use lince_ailuros_project::silicon::{
        geometry::{
            Drawing,
            check::{self, Kind},
        },
        layout::wiring::Element,
        library::Technology,
        verification::{inverter, switches},
    };
    let (mut s, p, c) = example(Terms::Share);
    let tech = Technology::read(&s, &p, &c).unwrap();
    for (name, model) in &tech.models.circuits {
        switches::compare(model, &tech).unwrap_or_else(|e| panic!("{name} · {e}"));
        let d = Drawing::exercise(&tech, name).unwrap();
        let a = check::inspect(&d, &tech).unwrap();
        assert!(a.findings.is_empty(), "{} · {}", name, a.describe());
    }
    let clean = Drawing::exercise(&tech, "INV").unwrap();
    let test = inverter(&tech, &clean, &tech.operating[0], 1.).unwrap();
    assert!(test.after_ps > test.before_ps && test.output_ff > 0.);
    let mut missing = clean.clone();
    let via = missing.shapes.remove("contact0").unwrap();
    let removed = Element::read(&via, &tech).unwrap();
    assert_eq!(removed.ohm, 0.4);
    let open = check::inspect(&missing, &tech).unwrap();
    assert!(open.findings.iter().any(|f| f.kind == Kind::Open));
    assert!(!open.findings.iter().any(|f| f.kind == Kind::Spacing));
    missing.shapes.insert("contact0".into(), via);
    assert!(check::inspect(&missing, &tech).unwrap().findings.is_empty());
    let mut close = clean.clone();
    close.shapes.get_mut("bar0").unwrap().rect.hi[1] += 20;
    let drc = check::inspect(&close, &tech).unwrap();
    assert!(
        drc.findings.iter().any(|f| f.kind == Kind::Spacing
            && (f.object == "bar0" || f.related.as_deref() == Some("bar0")))
    );
    assert!(!drc.findings.iter().any(|f| f.kind == Kind::Open));
    let (plan, _) = mapped(&mut s, &p, &c);
    let clock = Clock {
        period_ns: 0.15,
        uncertainty_ns: 0.01,
        input_ns: 0.,
        output_ns: 0.,
        output_load_ff: 6.,
    };
    let origins = ["pixel", "bias", "result"].map(|signal| Origin {
        source: "logic/pixel.sv".into(),
        signal: signal.into(),
        operation: 4,
    });
    let tight = gates::map(tech.cells, &c, clock, origins).unwrap();
    assert!(plan.slack_ps > 0. && tight.slack_ps < 0.);
    assert_eq!(plan.netlist().unwrap(), tight.netlist().unwrap());
    assert_eq!(plan.equivalence().unwrap(), tight.equivalence().unwrap());
}

/// Exercise the installed budget arithmetic with explicit synthetic
/// boundary conditions. The routed-tool check supplies separate DEF, SPEF
/// and timing evidence. Nothing in this test creates an adoption record.
#[test]
fn silicon_review_recomputes_package_timing_supply_and_heat_at_both_corners() {
    use lince_ailuros_project::silicon::{
        geometry::Drawing,
        library::Technology,
        package::{Bond, Bonds, Computer},
        verification::{
            PointReport, Report, inverter,
            power::{Activity, Budget},
        },
    };

    let (mut s, process, mut choice) = example(Terms::Share);
    let mut tech = Technology::read(&s, &process, &choice).unwrap();
    let (plan, _) = mapped(&mut s, &process, &choice);
    let mapped_pairs = plan.equivalence().unwrap();
    let cold = tech.operating[0].clone();
    let hot = Conditions {
        corner: "hot".into(),
        voltage: 1.2,
        temperature_c: 85.,
        ..cold.clone()
    };
    choice.corners.push(hot.corner.clone());
    tech.operating.push(hot);
    // The input is a 1 pF load plus 1 pF of extracted wiring at 100 MHz.
    // With temperature-independent leakage, 1 mW at 1 V scales linearly.
    tech.models.leakage_per_k = 0.;
    let switching = Activity {
        pairs: 40,
        capacitive_ff: 1000.,
        with_wires_ff: 2000.,
        leakage_nw: 1e6,
        transitions: BTreeMap::from([("clk".into(), 40)]),
    };
    let budget = Budget {
        ambient_c: 25.,
        k_per_w: 30.,
        power_mw: 2.,
        output_load_ff: 6.,
        reserve_percent: 25.,
        junction_limit_c: 80.,
    };
    let drawing = Drawing::exercise(&tech, "INV").unwrap();
    let mut reports = vec![];
    for point in &tech.operating {
        let raw = paths(&plan, "4.0000 slack (MET)")
            .replacen("corner tt", &format!("corner {}", point.corner), 1);
        reports.push(PointReport {
            point: point.clone(),
            timing: Margins::read(&raw, &point.corner, &plan).unwrap(),
            heat: Some(switching.solve(&tech.models, point, 10., budget, 85.).unwrap()),
            inverter: Some(inverter(&tech, &drawing, point, 6.).unwrap()),
        });
    }
    let report = Report {
        study: "budget".into(),
        choice,
        mapped_pairs,
        nominal_slack_ps: plan.slack_ps,
        switches: Default::default(),
        survey: Default::default(),
        endpoints: Default::default(),
        signals: Default::default(),
        activity: Some(switching),
        corners: reports,
        issues: vec![],
        handoffs: vec![],
    };
    let mut pins = BTreeMap::new();
    for (name, ball, delay_ns) in [
        ("clk", "A1", [0.1, 0.2]),
        ("result[0]", "A2", [0.5, 0.9]),
    ] {
        pins.insert(
            name.into(),
            Bond {
                contact: 1,
                ball: ball.into(),
                terminal: name.into(),
                board_net: name.into(),
                delay_ns,
                load_ff: 6.,
                bond_ohm: 0.,
            },
        );
    }
    let mut host = Computer {
        measured: "synthetic".into(),
        configuration: "fixture".into(),
        revision: "1".into(),
        workload: "camera".into(),
        contacts: Default::default(),
        pad_volts: [1.05, 1.15],
        current_a: [0.05, 0.1],
        ambient_c: [25., 30.],
        max_amps: 0.102,
        min_volts: 1.,
        limit_warning: None,
        loop_ohm: 10.,
        bonds: Bonds {
            module: "camera".into(),
            package: "fixture".into(),
            revision: "1".into(),
            basis: "timing and thermal exercise".into(),
            pins,
            additional_skew_ns: 0.1,
            installed_k_per_w: 1000.,
            board_loop_ohm: 10.,
            pad_voltage_run: "pad".into(),
            computer_current_run: "current".into(),
            ambient_run: "ambient".into(),
            recipient: "fixture".into(),
            accepted: Default::default(),
        },
    };
    let good = host.clone().assess(&report, &tech, 10., budget).unwrap();
    assert!(good.problems.is_empty(), "{:?}", good.problems);
    assert_eq!(good.corners.len(), 2);
    let near = |x: f64, y: f64| assert!((x - y).abs() < 1e-9, "{x} vs {y}");
    for (row, voltage, mw) in [(&good.corners[0], 1., 1.5), (&good.corners[1], 1.2, 1.86)] {
        near(row.heat.before_mw, 0.1 * voltage * voltage);
        near(row.heat.dynamic_mw, 0.2 * voltage * voltage);
        near(row.heat.leakage_mw, voltage);
        near(row.heat.reserved_mw, mw);
        near(row.heat.junction_c, 30. + mw);
        near(row.heat.thermal_margin_c, 50. - mw);
        near(row.current_margin_a, 0.002 - mw / 1000.);
        near(row.low_margin_v, 0.05 - mw / 100.);
        near(row.high_margin_v, 0.05);
        let out = |p: &&package::Margin| p.end == "result[0]";
        near(row.setup.iter().find(out).unwrap().installed_ns, 2.8);
        near(row.hold.iter().find(out).unwrap().installed_ns, 4.5);
    }
    // The die remains unchanged. Only the installed path is marginal.
    host.pad_volts[0] = 1.016;
    host.max_amps = 0.1016;
    host.bonds.installed_k_per_w = 30_000.;
    host.bonds.pins.get_mut("result[0]").unwrap().delay_ns[1] = 4.;
    let bad = host.assess(&report, &tech, 10., budget).unwrap();
    for why in ["hot · low V", "hot · supply A", "hot · junction °C", "hot setup", "tt setup"] {
        assert!(bad.problems.iter().any(|p| p.starts_with(why)), "{:?}", bad.problems);
    }
    assert!(bad.problems.iter().all(|p| !p.starts_with("tt ·")));
    assert!(report.passed());
}

#[test]
fn silicon_review_reads_extracted_units_and_checks_every_endpoint() {
    use lince_ailuros_project::silicon::spef;
    let data = r#"*SPEF "IEEE 1481-1998"
*DESIGN "lince_top"
*DELIMITER :
*C_UNIT 1 PF
*R_UNIT 1 KOHM
*NAME_MAP
*1 data
*2 g1
*3 g2
*D_NET *1 0.003
*CONN
*I *2:Y O
*I *3:A I
*CAP
1 *2:Y 0.001
2 *3:A 0.002
*RES
1 *2:Y *1:1 0.012
2 *1:1 *3:A 0.003
*END
"#;
    let nets = spef::parse(data).unwrap();
    let wire = &nets["data"];
    assert_eq!(wire.capacitance_ff, 3.);
    assert_eq!(wire.series_sum(), 15.);
    wire.connected().unwrap();
    let broken = spef::parse(&data.replace("2 *1:1 *3:A", "2 *1:2 *3:A")).unwrap();
    assert!(broken["data"].connected().is_err());
    assert!(spef::parse(&data.replace("*END", "")).is_err());
    assert!(spef::parse(&data.replace("0.012", "-0.1")).is_err());
}

#[test]
fn sharing_a_process_view_does_not_authorize_fabrication() {
    let (mut s, process, selection) = example(Terms::Share);
    process.independent(&s, &selection).unwrap();
    declare(
        &mut s,
        Change::Authorize(
            Box::new(Decision::accept("demo-cells", "reviewer")),
            Permissions {
                project: true,
                manufacture: false,
                bundle: false,
            },
        ),
    );
    process.freeze(&s, &selection, true).unwrap();
    let refusal = process.independent(&s, &selection).unwrap_err();
    assert!(refusal.contains("demo-cells"));
    assert!(refusal.contains("workshop"));
}
