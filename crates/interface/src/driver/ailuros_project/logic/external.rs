//! Explicit project jobs. Each output and tool receipt remains available
//! independently, even with no tools installed on the inspecting computer.
use super::super::tools::External;
use super::*;
use lince_ailuros_project::session::sha256_hex;
use lince_mixed_signal::hdl::{VcdLimits, capture};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt {
    pub study: String,
    pub phase: String,
    pub producer: String,
    pub inputs: Inputs,
    pub files: BTreeMap<String, String>,
    pub facts: String,
    pub passed: bool,
}
pub(super) fn path(id: &str, name: &str) -> String {
    format!("logic/{id}/{name}")
}
impl Receipt {
    pub(super) fn report(id: &str, phase: &str) -> String {
        path(id, &format!("{phase}.report.json"))
    }
    pub(super) fn publish(
        id: &str,
        phase: &str,
        producer: String,
        inputs: Inputs,
        facts: String,
        passed: bool,
        artifacts: Vec<(&str, Vec<u8>)>,
    ) -> Result<studies::Generated, String> {
        let files = artifacts
            .into_iter()
            .map(|(file, bytes)| (path(id, file), bytes))
            .collect::<Vec<_>>();
        let receipt = Self {
            study: id.into(),
            phase: phase.into(),
            producer: producer.clone(),
            inputs: inputs.clone(),
            facts,
            passed,
            files: files
                .iter()
                .map(|(p, v)| (p.clone(), sha256_hex(v)))
                .collect(),
        };
        let bytes = serde_json::to_vec_pretty(&receipt).map_err(|e| e.to_string())?;
        Ok(studies::Generated {
            path: Self::report(id, phase),
            producer,
            inputs,
            files,
            bytes,
        })
    }
    pub(super) fn read(s: &Session, id: &str, phase: &str) -> Result<Self, String> {
        studies::name(id)?;
        let name = Self::report(id, phase);
        let member = s
            .sources()
            .get(&name)
            .ok_or_else(|| format!("{phase} · no report, claim open."))?;
        let r = studies::decode::<Self>(&member.bytes)?;
        if r.phase != phase
            || r.study != id
            || member.role != lince_ailuros_package::Role::Derived
            || member.inputs != r.inputs.paths()
            || member.producer.as_ref() != Some(&r.producer)
            || !r.inputs.0.contains_key(&Key::new(Native::KIND, id)?.path())
            || r.files.is_empty()
        {
            return Err("Review the producer and report identity.".into());
        }
        for (p, digest) in &r.files {
            if !p.starts_with(&format!("logic/{id}/"))
                || s.sources().get(p).is_none_or(|m| {
                    &m.digest != digest
                        || m.inputs != member.inputs
                        || m.producer != member.producer
                        || m.role != member.role
                })
            {
                return Err(format!("Missing or changed {p}"));
            }
        }
        Ok(r)
    }
    pub(super) fn carry(&self, s: &Session, inputs: &mut Inputs) -> Result<(), String> {
        self.inputs.ensure(s)?;
        if !self.passed {
            return Err(format!("Resolve the {} differences first.", self.phase));
        }
        inputs.include(&self.inputs)?;
        inputs.add(s, &Self::report(&self.study, &self.phase))?;
        for p in self.files.keys() {
            inputs.add(s, p)?
        }
        Ok(())
    }
    pub(super) fn summary(&self, s: &Session) -> String {
        let state = match self.inputs.ensure(s) {
            Ok(()) if self.passed => "current".into(),
            Ok(()) => "review differences".into(),
            Err(why) => format!("historical · {why}"),
        };
        format!(
            "{} · {state}\n{}\n{}\n{}",
            self.phase,
            self.producer,
            self.facts,
            self.files.keys().cloned().collect::<Vec<_>>().join(", ")
        )
    }
}
pub(super) fn ports(c: &Spec) -> Result<String, String> {
    if !sv::identifier(&c.top)
        || !c.ports.iter().all(|p| sv::identifier(p))
        || c.top == "lince_top"
        || c.top == "tb"
    {
        return Err(
            "Name one design top and three plain bus identifiers, separate from tb and lince_top."
                .into(),
        );
    }
    let [p, b, q] = &c.ports;
    Ok(format!(
        "{} dut(.{p}(pixel), .{b}(bias), .{q}(result));",
        c.top
    ))
}
pub(super) fn wrapper(c: &Spec, source: &str) -> Result<Vec<u8>, String> {
    let connect = ports(c)?;
    Ok(format!("{source}\nmodule lince_top(input wire [7:0] pixel, bias, output wire [7:0] result);\n  {connect}\nendmodule\n").into_bytes())
}
pub(super) fn testbench(s: &Session, c: &Spec) -> Result<String, String> {
    let drive = if c.mode == "all" {
        "for (p=0; p<256; p=p+1) for (b=0; b<256; b=b+1) begin\n      pixel=p[7:0]; bias=b[7:0]; #1;\n    end".to_string()
    } else {
        let mut out = String::new();
        let mut previous = 0;
        for v in c.vectors(s)? {
            let delta = v.ns - previous;
            out.push_str(&format!(
                "#({delta}); pixel=8'd{}; bias=8'd{};\n    ",
                v.pixel, v.bias
            ));
            previous = v.ns;
            if out.len() > 1_900_000 {
                return Err("Reduce the measured tile for a testbench under 2 MiB.".into());
            }
        }
        out.push_str("#1;");
        out
    };
    Ok(format!(
        r#"`timescale 1ns/1ps
module tb;
  reg [7:0] pixel, bias;
  wire [7:0] result;
  integer p, b;
  {}
  initial begin
    $dumpfile("pixels.vcd");
    $dumpvars(0, dut);
    {drive}
    pixel=8'bxxxxxxxx; bias=0; #1;
    pixel=8'bzzzzzzzz; bias=0; #1;
    $finish;
  end
endmodule
"#,
        ports(c)?
    ))
}
pub(super) fn capture(bytes: &[u8]) -> Result<capture::Capture, String> {
    capture::read(
        bytes,
        VcdLimits {
            max_bytes: 64 << 20,
            max_signals: 512,
            max_changes: 2_000_000,
        },
    )
}
fn comparison(
    c: &Spec,
    trace: &capture::Capture,
    vectors: &[Vector],
    line: usize,
) -> Result<(String, bool), String> {
    let [a, b, y] = c.ports.each_ref().map(|p| format!("tb.dut.{p}"));
    let sample = |name: &str, ns: u64| {
        trace
            .at(name, ns)
            .filter(|w| w.width == 8)
            .ok_or_else(|| format!("Expected an 8-bit {name} at {ns} ns."))
    };
    let mut failures = 0;
    let mut first = None;
    for (i, u) in vectors.iter().enumerate() {
        if sample(&a, u.ns)?.number() != Some(u.pixel.into())
            || sample(&b, u.ns)?.number() != Some(u.bias.into())
        {
            return Err(format!(
                "Stimulus differs at {} ns. Rebuild the testbench from the saved study.",
                u.ns
            ));
        }
        let actual = sample(&y, u.ns)?;
        let expected = u.expected();
        if actual
            .number()
            .is_none_or(|n| (n as u8).abs_diff(expected) > c.tolerance)
        {
            failures += 1;
            first.get_or_insert_with(||format!("First difference · {} L{line} · {y} · vector {i} at {} ns · {} + {} expected {expected}, observed {}",c.source,u.ns,u.pixel,u.bias,actual.text()));
        }
    }
    let next = vectors
        .last()
        .ok_or("No stimulus.")?
        .ns
        .checked_add(1)
        .ok_or("Timestamp overflow.")?;
    let z = next.checked_add(1).ok_or("Timestamp overflow.")?;
    let known = sample(&a, next)?.x == 255
        && sample(&a, z)?.z == 255
        && sample(&b, next)?.number() == Some(0)
        && sample(&b, z)?.number() == Some(0);
    let four = known
        && sample(&y, next)?.number().is_none()
        && sample(&y, z)?.number().is_none()
        && u128::from(trace.until) * u128::from(trace.tick_fs) > u128::from(z) * 1_000_000;
    Ok((
        format!(
            "{} vectors · {failures} differences · {} fs/tick · X/Z propagation {}\n{}",
            vectors.len(),
            trace.tick_fs,
            if four { "observed" } else { "unresolved" },
            first.unwrap_or_else(|| "Rust saturating addition agrees.".into())
        ),
        failures == 0 && four,
    ))
}

/// The same sealed source, compiled image, VCD and comparison are used in
/// a saved Logic study and in the independent provider check.
fn simulate(
    compiler: &External,
    runtime: &External,
    c: &Spec,
    source: String,
    bench: String,
    vectors: &[Vector],
) -> Result<(Vec<u8>, String, bool), String> {
    let model = Design::parse(&source, &c.top)?;
    let out = &model.signals()[model.id(&c.ports[2])?];
    let line = out.operation.unwrap_or(out.declaration);
    let executable = compiler
        .run(
            vec![
                ("source", source.into_bytes()),
                ("testbench", bench.into_bytes()),
            ],
            BTreeMap::new(),
        )?
        .remove("design.vvp")
        .ok_or("Icarus produced no simulation image.")?;
    let trace = runtime
        .run(vec![("design.vvp", executable)], BTreeMap::new())?
        .remove("pixels.vcd")
        .ok_or("Icarus produced no VCD.")?;
    let capture = capture(&trace)?;
    let (comparison, passed) = comparison(c, &capture, vectors, line)?;
    Ok((trace, comparison, passed))
}

pub(super) fn prepare(
    s: &Session,
    id: &str,
    simulation: bool,
    mut select: impl FnMut(&'static str) -> Result<External, String>,
) -> Result<Job, String> {
    let key = Key::new(Native::KIND, id)?;
    let c = key.read::<Spec>(s)?;
    let id = id.to_owned();
    let mut inputs = key.inputs(s, [])?;
    let context = c.paths(s, &mut inputs)?;
    let source = design(s, &c.source)?;
    if simulation {
        let compiler = select("icarus.compile")?;
        let runtime = select("icarus.simulate")?;
        let tb_path = path(&id, "tb.sv");
        let bench = design(s, &tb_path)?;
        if c.source == tb_path {
            return Err("Choose a design separate from the simulation-only bench.".into());
        }
        inputs.add(s, &tb_path)?;
        let vectors = c.vectors(s)?;
        let producer = format!("{} · {}", compiler.pin(), runtime.pin());
        Ok(Box::new(move || {
            let (trace, comparison, passed) =
                simulate(&compiler, &runtime, &c, source, bench, &vectors)?;
            let facts = format!(
                "{context}\n{comparison}\nSimulation only. Device timing remains unverified."
            );
            Receipt::publish(
                &id,
                "icarus",
                producer,
                inputs,
                facts,
                passed,
                vec![("pixels.vcd", trace)],
            )
        }))
    } else {
        let tool = select("yosys.synthesize")?;
        let producer = tool.pin();
        let registered = super::implementation::registered(s, &id, &mut inputs)?;
        let listing = super::implementation::listing(&c, &source, registered)?;
        let constraint = path(&id, "io.pcf");
        let note = if s.bytes_of(&constraint).is_some() {
            format!(
                "Target pins recorded in {constraint} for implementation. Registered IO {registered}."
            )
        } else {
            "Implementation constraints not yet specified.".into()
        };
        Ok(Box::new(move || {
            let net = tool
                .run(vec![("design.sv", listing.clone())], BTreeMap::new())?
                .remove("netlist.json")
                .ok_or("Synthesis produced no netlist.")?;
            let resources = lince_worker::tool::fpga::resources(&net)?;
            let facts = format!(
                "{context}\niCE40 · design only · {resources:?}\n{note} Placement, routing, timing and programming remain open."
            );
            Receipt::publish(
                &id,
                "synthesis",
                producer,
                inputs,
                facts,
                !resources.is_empty(),
                vec![("netlist.json", net), ("synthesis.sv.txt", listing)],
            )
        }))
    }
}
pub(super) fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, f: forms::Form<10>) {
    section(
        w,
        panel,
        v,
        "Simulation and synthesis",
        move |w, panel, v| {
            caption(
                w,
                panel,
                "Use the saved Logic study. Select and verify optional tools in Tools. The simulation bench stays separate from the design. Synthesis maps only the design and the generated bus wrapper to iCE40.",
            );
            let row = look::wrap_row(w, panel);
            for (title, name) in [
                ("Edit simulation bench", "tb.sv"),
                ("Edit target pins", "io.pcf"),
            ] {
                let v = v.clone();
                look::button(w, row, title, move |w| {
                    let Some(shared) = v.shared(w) else {
                        return v.say(w, "Open a project first.");
                    };
                    let id = string(w, f.id);
                    let k = match Key::new(Native::KIND, &id) {
                        Ok(k) => k,
                        Err(e) => return v.say(w, e),
                    };
                    let file = path(&id, name);
                    let initial = {
                        let s = shared.session.borrow();
                        if s.bytes_of(&file).is_some() {
                            String::new()
                        } else if name == "tb.sv" {
                            match k.read::<Spec>(&s).and_then(|c| testbench(&s, &c)) {
                                Ok(t) => t,
                                Err(e) => return v.say(w, e),
                            }
                        } else {
                            match k.read::<Spec>(&s) {
                                Ok(c) => super::implementation::template(&c),
                                Err(e) => return v.say(w, e),
                            }
                        }
                    };
                    editor::open(w, &v, &file, &initial);
                });
            }
            for (simulation, title) in [
                (true, "Compare with Icarus"),
                (false, "Synthesize for iCE40"),
            ] {
                let v = v.clone();
                look::button(w, row, title, move |w| {
                    let Some(shared) = v.shared(w) else {
                        return v.say(w, "Open a project first.");
                    };
                    let id = string(w, f.id);
                    let job = prepare(&shared.session.borrow(), &id, simulation, |adapter| {
                        External::select(w, adapter)
                    });
                    match job {
                        Err(e) => v.say(
                            w,
                            format!(
                                "{title} unavailable · {e} · previous evidence remains readable."
                            ),
                        ),
                        Ok(job) => studies::jobs::submit(w, &v, &shared, title, 900_000, job),
                    }
                });
            }
            for (stage, title) in [
                ("icarus", "Simulation evidence"),
                ("synthesis", "Synthesis evidence"),
            ] {
                show(w, panel, v, title, move |w, s| {
                    Ok(Receipt::read(s, &string(w, f.id), stage)?.summary(s))
                })
            }
            let entry = fields(
                w,
                panel,
                [
                    ("Trace", "icarus", 115.),
                    ("Hierarchy path", "tb.dut.result", 200.),
                    ("VCD tick", "0", 130.),
                ],
            );
            show(w, panel, v, "VCD cursor", move |w, s| {
                let id = string(w, f.id);
                studies::name(&id)?;
                let [stage, name, tick] = values(w, entry);
                let (file, state) = match stage.as_str() {
                    "native" => {
                        let k = Key::new(Native::KIND, &id)?;
                        let r = k.historical::<Analysis>(s)?;
                        ("native.vcd", r.inputs.ensure(s))
                    }
                    "icarus" => {
                        let r = Receipt::read(s, &id, "icarus")?;
                        ("pixels.vcd", r.inputs.ensure(s))
                    }
                    "registered" => {
                        let r = Receipt::read(s, &id, "registered")?;
                        ("registered.vcd", r.inputs.ensure(s))
                    }
                    _ => return Err("Choose native, icarus or registered.".into()),
                };
                let bytes = s.bytes_of(&path(&id, file)).ok_or("Missing trace.")?;
                let c = capture(bytes)?;
                let tick = tick
                    .parse::<u64>()
                    .map_err(|_| "Enter a nonnegative integer tick.")?;
                if tick > c.until {
                    return Err(format!("Choose a tick up to {}.", c.until));
                }
                let changes = c.tracks.get(&name).ok_or_else(|| {
                    format!(
                        "Choose {}",
                        c.tracks
                            .keys()
                            .take(60)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
                let i = changes.partition_point(|(t, _)| *t <= tick);
                let now = c
                    .at_tick(&name, tick)
                    .ok_or("The first reading comes later.")?;
                Ok(format!(
                    "{} · {} fs/tick · {name} at tick {tick} = {}\n{}",
                    state.err().unwrap_or_else(|| "Current inputs".into()),
                    c.tick_fs,
                    now.text(),
                    changes
                        .iter()
                        .skip(i.saturating_sub(4))
                        .take(9)
                        .map(|(t, v)| format!("{t} → {}", v.text()))
                        .collect::<Vec<_>>()
                        .join(" │ ")
                ))
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

    #[test]
    #[ignore = "needs the reviewed Icarus package and a confined worker"]
    fn logic_comparison_with_icarus() {
        let (session, _) = Session::new_project("Pixel check", Seed::Assembly).unwrap();
        let ports = ["pixel", "bias", "result"].map(str::to_owned);
        let spec = Spec {
            run: "exhaustive".into(),
            host: "purchased".into(),
            module: "pixel".into(),
            slot: "camera".into(),
            source: "logic/correct_pixel.sv".into(),
            top: "correct_pixel".into(),
            pins: ports.clone(),
            ports,
            mode: "all".into(),
            tolerance: 0,
            boundary: "logical outputs only".into(),
        };
        let vectors = spec.vectors(&session).unwrap();
        assert_eq!(vectors.len(), 65_536);
        let bench = testbench(&session, &spec).unwrap();
        let compiler = External::icarus_reference("icarus.compile");
        let runtime = External::icarus_reference("icarus.simulate");
        println!("{}\n{}", compiler.pin(), runtime.pin());

        let good = pixels::START;
        let truncated = good.replace("total[8] ? 8'hff : total[7:0]", "total[7:0]");
        assert_ne!(good, truncated);
        for (source, correct) in [(good, true), (truncated.as_str(), false)] {
            let (vcd, text, passed) = simulate(
                &compiler, &runtime, &spec, source.to_owned(), bench.clone(), &vectors,
            ).expect("compile, simulate and read the actual four-state trace");
            println!("{} · {}\n{text}", sha256_hex(source.as_bytes()), sha256_hex(&vcd));
            assert_eq!(passed, correct, "{text}");
            assert!(text.contains("X/Z propagation observed"), "{text}");
            let trace = capture(&vcd).unwrap();
            for (i, v) in vectors.iter().enumerate() {
                let actual = trace.at("tb.dut.result", v.ns).unwrap().number();
                let expected = if correct {
                    v.pixel.saturating_add(v.bias)
                } else {
                    v.pixel.wrapping_add(v.bias)
                };
                assert_eq!(actual, Some(expected.into()), "pair {i}");
            }
            if correct {
                assert!(text.contains("65536 vectors · 0 differences"), "{text}");
            } else {
                assert!(text.contains("65536 vectors · 32640 differences"), "{text}");
                assert!(text.contains("logic/correct_pixel.sv L6 · tb.dut.result · vector 511 at 511 ns · 1 + 255 expected 255"), "{text}");
                assert_eq!(trace.at("tb.dut.total", 511).unwrap().number(), Some(256));
                assert_eq!(trace.at("tb.dut.result", 511).unwrap().number(), Some(0));
            }
        }
    }
}
