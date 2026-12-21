//! Reproducible design-only jobs. Physical programming is outside every
//! invocation in this module. Each job owns a separate receipt and outputs.
pub(super) mod adoption;
mod pins;
mod registered;
use super::super::tools::External;
use super::*;
use external::{Receipt, path};
use lince_ailuros_project::session::sha256_hex;
use lince_worker::tool::fpga;
pub(super) use pins::template;
use pins::{Bridge, Constraints};
use std::collections::BTreeMap;
pub(super) const SUBSETS: &str = "Native SV · unsigned 1–64 bit ANSI ports, named hierarchy and integer parameters, continuous expressions, packed slices, clocked nonblocking writes, one-dimensional memory, scalar edge clocks and resets. Conservative four-state guards.\nIcarus -g2012 · the same design subset, a separate simulation-only initial block, task, loops, delays, dump and finish. X and Z are probed explicitly.\nYosys synth_ice40 · unsigned logic and named instances, optional rising-edge IO registers. Design wrapper only. Timing controls, testbench and imported scripts excluded.\nnextpnr · mapped JSON and set_io only, single-thread HX8K CT256, seed 1. Each reported path uses one period as its budget. A combinational top has an IO delay budget and no Fmax claim.\nIceStorm · ASC to configuration file only. No tool here accesses hardware.";

fn constraints(s: &Session, id: &str, inputs: &mut Inputs) -> Result<Constraints, String> {
    let file = path(id, "io.pcf");
    if s.sources()
        .get(&file)
        .is_none_or(|v| v.role != lince_ailuros_package::Role::Source)
    {
        return Err(format!("Edit {file} under Simulation and synthesis."));
    }
    inputs.add(s, &file)?;
    Constraints::read(&members::text_in(s, &file)?)
}
pub(super) fn registered(s: &Session, id: &str, inputs: &mut Inputs) -> Result<bool, String> {
    let file = path(id, "io.pcf");
    if s.bytes_of(&file).is_none() {
        return Ok(false);
    }
    inputs.add(s, &file)?;
    // A partially assigned PCF is enough to select the wrapper. Only
    // placement and routing demand all package pins.
    Ok(members::text_in(s, &file)?.lines().any(|row| {
        let mut words = row.split('#').next().unwrap_or_default().split_whitespace();
        words.next() == Some("set_io") && words.next() == Some("clk")
    }))
}
pub(super) fn listing(c: &Spec, source: &str, clocked: bool) -> Result<Vec<u8>, String> {
    let d = Design::parse(source, &c.top)?;
    if !d.clocks().is_empty() || d.ports().count() != 3 {
        return Err("Choose the combinational three-port pixel kernel.".into());
    }
    for (i, name) in c.ports.iter().enumerate() {
        let port = &d.signals()[d.id(name)?];
        let dir = if i == 2 {
            sv::Direction::Output
        } else {
            sv::Direction::Input
        };
        if port.direction != Some(dir) || port.width != 8 {
            return Err(format!("{name} needs an eight-bit {dir:?}."));
        }
    }
    if !clocked {
        return external::wrapper(c, source);
    }
    external::ports(c)?;
    let [p, b, q] = &c.ports;
    Ok(format!(
        r#"{source}
module lince_top(input wire clk, input wire [7:0] pixel, bias, output reg [7:0] result);
  reg [7:0] p_q, b_q;
  wire [7:0] corrected;
  {} dut(.{p}(p_q), .{b}(b_q), .{q}(corrected));
  always @(posedge clk) begin
    p_q <= pixel;
    b_q <= bias;
    result <= corrected;
  end
endmodule
"#,
        c.top
    )
    .into_bytes())
}
fn bytes(s: &Session, id: &str, name: &str) -> Result<Vec<u8>, String> {
    s.bytes_of(&path(id, name))
        .map(<[u8]>::to_vec)
        .ok_or_else(|| format!("Missing {name}."))
}
#[derive(Serialize, Deserialize)]
pub(super) struct Implementation {
    pub target: String,
    pub mhz: u32,
    pub registered: bool,
    pub margin_ns: Option<f64>,
    pub crossings: Vec<String>,
    bridge: Bridge,
}
pub(super) fn read(s: &Session, id: &str) -> Result<Implementation, String> {
    studies::decode(
        s.bytes_of(&path(id, "implementation.json"))
            .ok_or("Missing routed implementation.")?,
    )
}
#[derive(Clone, Copy)]
pub(super) enum Phase {
    Elaborate,
    Registered,
    Route,
    Pack,
}
pub(super) fn prepare(
    s: &Session,
    id: String,
    phase: Phase,
    mut select: impl FnMut(&'static str) -> Result<External, String>,
) -> Result<Job, String> {
    let key = Key::new(Native::KIND, &id)?;
    let c = key.read::<Spec>(s)?;
    let mut inputs = key.inputs(s, [])?;
    c.paths(s, &mut inputs)?;
    let source = design(s, &c.source)?;
    let clocked = matches!(phase, Phase::Registered) || registered(s, &id, &mut inputs)?;
    let listing = listing(&c, &source, clocked)?;
    match phase {
        Phase::Elaborate => {
            let tool = select("icarus.elaborate")?;
            let producer = tool.pin();
            Ok(Box::new(move || {
                let vvp = tool
                    .run(vec![("design.sv", listing.clone())], BTreeMap::new())?
                    .remove("design.vvp")
                    .ok_or("Missing elaborate-only output.")?;
                let facts = format!(
                    "Elaborated {} as lince_top · registered IO {clocked} · intermediate SHA-256 {}\n{SUBSETS}",
                    c.top,
                    sha256_hex(&vvp)
                );
                Receipt::publish(
                    &id,
                    "elaboration",
                    producer,
                    inputs,
                    facts,
                    true,
                    vec![("elaborated.sv.txt", listing)],
                )
            }))
        }
        Phase::Registered => registered::job(select, id, inputs, listing, c.vectors(s)?, c.tolerance),
        Phase::Route => {
            let tool = select("nextpnr.ice40")?;
            let producer = tool.pin();
            let constraints = constraints(s, &id, &mut inputs)?;
            if constraints.registered() != clocked {
                return Err("Review the clock constraint.".into());
            }
            let bridge = constraints.bridge(s, &c, &mut inputs)?;
            let synthesis = Receipt::read(s, &id, "synthesis")?;
            synthesis.carry(s, &mut inputs)?;
            if bytes(s, &id, "synthesis.sv.txt")? != listing {
                return Err("The IO wrapper changed. Synthesize again.".into());
            }
            let net = bytes(s, &id, "netlist.json")?;
            fpga::resources(&net)?;
            Ok(Box::new(move || {
                let mhz = constraints.mhz;
                let pinfile = constraints.tool_input();
                let rate = mhz.to_string();
                let mut files = tool.run(
                    vec![("netlist.json", net), ("io.pcf", pinfile.clone())],
                    BTreeMap::from([("MHz", rate.as_str())]),
                )?;
                let asc = files.remove("routed.asc").ok_or("Missing routed device.")?;
                let raw = files
                    .remove("timing.json")
                    .ok_or("Missing timing report.")?;
                let report = fpga::timing(&raw)?;
                let crossings = report.crossings();
                let margin = if report.frequencies.len() != usize::from(clocked) {
                    Err("The clock count differs from the wrapper.".into())
                } else {
                    report.margin(mhz)
                };
                let passed = margin.as_ref().is_ok_and(|v| *v >= 0.);
                let desc = match &margin {
                    Ok(ns) => format!("worst slack {ns:.3} ns"),
                    Err(reason) => format!("unverified · {reason}"),
                };
                let facts = format!(
                    "{} · seed 1 · 1 thread · {} MHz · {desc}\n{} · occupancy {:?}\nClocks (constraint, achieved) MHz {:?} · crossings {crossings:?}\n{} constraints · {} open links · physical programming separate.",
                    fpga::TARGET,
                    mhz,
                    if clocked {
                        "Registered IO"
                    } else {
                        "Combinational IO delay budget"
                    },
                    report.resources,
                    report.frequencies,
                    bridge.mapping.len(),
                    bridge.gaps.len()
                );
                let record = Implementation {
                    target: fpga::TARGET.into(),
                    mhz,
                    registered: clocked,
                    margin_ns: margin.ok(),
                    crossings,
                    bridge,
                };
                let report = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
                Receipt::publish(
                    &id,
                    "routing",
                    producer,
                    inputs,
                    facts,
                    passed,
                    vec![
                        ("routed.asc", asc),
                        ("timing.json", raw),
                        ("implementation.json", report),
                        ("applied.pcf.txt", pinfile),
                    ],
                )
            }))
        }
        Phase::Pack => {
            let routed = Receipt::read(s, &id, "routing")?;
            routed.carry(s, &mut inputs)?;
            let tool = select("icepack.bitstream")?;
            let producer = tool.pin();
            let asc = bytes(s, &id, "routed.asc")?;
            fpga::routing(&asc)?;
            Ok(Box::new(move || {
                let config = tool
                    .run(vec![("routed.asc", asc)], BTreeMap::new())?
                    .remove("design.bin")
                    .ok_or("Missing configuration image.")?;
                fpga::bitstream(&config)?;
                let facts = format!(
                    "{} · {} bytes · SHA-256 {} · image only. No device was programmed.",
                    fpga::TARGET,
                    config.len(),
                    sha256_hex(&config)
                );
                Receipt::publish(
                    &id,
                    "bitstream",
                    producer,
                    inputs,
                    facts,
                    true,
                    vec![("design.bin", config)],
                )
            }))
        }
    }
}

impl Implementation {
    pub(super) fn gaps(&self) -> &[String] {
        &self.bridge.gaps
    }
}
pub(super) fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, form: forms::Form<10>) {
    section(w, panel, v, "FPGA implementation", move |w, panel, v| {
        caption(w, panel, SUBSETS);
        caption(
            w,
            panel,
            "Edit target pins in Simulation and synthesis. Use # MHz 25 and one set_io row per wrapper bit. Append # placement_bit controller_folder.signal to bind each pad. Include clk for registered IO. Choose 12, 24, 25, 48, 50 or 100 MHz.",
        );
        let row = look::wrap_row(w, panel);
        for (phase, label) in [
            (Phase::Elaborate, "Elaborate design"),
            (Phase::Registered, "Compare registered IO"),
            (Phase::Route, "Place and route"),
            (Phase::Pack, "Generate configuration file"),
        ] {
            let v = v.clone();
            look::button(w, row, label, move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open a project first.");
                };
                let id = string(w, form.id);
                let job = prepare(&shared.session.borrow(), id, phase, |adapter| {
                    External::select(w, adapter)
                });
                match job {
                    Ok(job) => studies::jobs::submit(w, &v, &shared, label, 900_000, job),
                    Err(e) => v.say(w, format!("{label} unavailable · {e}")),
                }
            });
        }
        let [selector] = fields(w, panel, [("Wrapper bit", "pixel[0]", 155.)]);
        show(
            w,
            panel,
            v,
            "Trace current package assignment",
            move |w, s| {
                let key = Key::new(Native::KIND, &string(w, form.id))?;
                let c = key.read::<Spec>(s)?;
                let mut inputs = key.inputs(s, [])?;
                let pc = constraints(s, &key.id, &mut inputs)?;
                let pins = pc.bridge(s, &c, &mut inputs)?;
                let select = string(w, selector);
                let mut rows = pins
                    .mapping
                    .iter()
                    .filter(|(port, _)| select == "all" || port.as_str() == select)
                    .map(|(_, v)| v.clone())
                    .collect::<Vec<_>>();
                if rows.is_empty() {
                    return Err("Choose a wrapper bit, clk or all.".into());
                }
                rows.extend(pins.gaps);
                Ok(rows.join("\n"))
            },
        );
        for (phase, label) in [
            ("elaboration", "Elaboration evidence"),
            ("registered", "Registered IO evidence"),
            ("routing", "Route and timing evidence"),
            ("bitstream", "Configuration evidence"),
        ] {
            show(w, panel, v, label, move |w, s| {
                let id = string(w, form.id);
                let receipt = Receipt::read(s, &id, phase)?;
                let mut text = receipt.summary(s);
                if phase == "routing" {
                    let record = read(s, &id)?;
                    for gap in record.gaps() {
                        text.push_str(&format!("\n{gap}"))
                    }
                    for (from, to, delay) in fpga::timing(&bytes(s, &id, "timing.json")?)?
                        .paths
                        .iter()
                        .take(32)
                    {
                        text.push_str(&format!("\n{from} → {to} · {delay:.4} ns"))
                    }
                }
                Ok(text)
            })
        }
        adoption::controls(w, panel, v, form);
    })
}
