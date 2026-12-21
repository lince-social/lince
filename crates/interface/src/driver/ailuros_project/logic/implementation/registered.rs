//! Verify the registered IO wrapper on every selected pair. The sample
//! clock is a functional schedule. The route has a separate MHz budget.
use super::*;
use std::fmt::Write;

pub(super) fn job(
    mut select: impl FnMut(&'static str) -> Result<External, String>,
    id: String,
    inputs: Inputs,
    listing: Vec<u8>,
    pairs: Vec<Vector>,
    tolerance: u8,
) -> Result<Job, String> {
    let compile = select("icarus.compile")?;
    let run = select("icarus.simulate")?;
    let producer = format!("{} · {}", compile.pin(), run.pin());
    Ok(Box::new(move || {
        let mut bench = String::from(
            r#"`timescale 1ns/1ps
module tb;
  reg clk;
  integer k;
  reg [7:0] pixel, bias;
  wire [7:0] result;
  lince_top board(.clk(clk),.pixel(pixel),.bias(bias),.result(result));
  task send(input [7:0] a, input [7:0] b);
    begin
      pixel=a; bias=b; #1; clk=1; #1; clk=0;
    end
  endtask
  initial begin
    $dumpfile("pixels.vcd");
    $dumpvars(0,board);
    clk=0;
"#,
        );
        if pairs.len() == 65536
            && pairs
                .iter()
                .enumerate()
                .all(|(i, p)| usize::from(p.pixel) == i >> 8 && usize::from(p.bias) == i & 255)
        {
            bench.push_str("for (k=0; k<65536; k=k+1) send(k[15:8],k[7:0]);\n");
        } else {
            for p in &pairs {
                let _ = writeln!(bench, "send({},{});", p.pixel, p.bias);
            }
        }
        bench.push_str("send(8'hxx,0); send(8'hzz,0); send(0,0); #1; $finish; end\nendmodule\n");
        if bench.len() > 2 * 1024 * 1024 {
            return Err("Use a smaller tile for registered simulation.".into());
        }
        let binary = compile
            .run(
                vec![
                    ("source", listing.clone()),
                    ("testbench", bench.as_bytes().to_vec()),
                ],
                BTreeMap::new(),
            )?
            .remove("design.vvp")
            .ok_or("Missing simulation image.")?;
        let vcd = run
            .run(vec![("design.vvp", binary)], BTreeMap::new())?
            .remove("pixels.vcd")
            .ok_or("Missing registered VCD.")?;
        let trace = external::capture(&vcd)?;
        let last_edge = pairs.len() as u64 * 2 + 5;
        let ticks = u128::from(trace.until) * u128::from(trace.tick_fs);
        if ticks < u128::from(last_edge + 1) * 1_000_000 {
            return Err("The registered waveform ends before the final sample.".into());
        }
        for ns in 0..=last_edge + 1 {
            if trace.at("tb.board.clk", ns).and_then(|v| v.number()) != Some(ns % 2) {
                return Err(format!("Missing registered testbench clock at {ns} ns."));
            }
        }
        let word = |name: &str, n: usize| {
            trace
                .at(&format!("tb.board.{name}"), n as u64 * 2 + 1)
                .filter(|w| w.width == 8)
                .ok_or_else(|| format!("Missing {name} at edge {n}."))
        };
        let mut first = None;
        let mut differences = 0;
        for (i, p) in pairs.iter().enumerate() {
            let y = word("result", i + 1)?;
            if word("pixel", i)?.number() != Some(u64::from(p.pixel))
                || word("bias", i)?.number() != Some(u64::from(p.bias))
                || y.number()
                    .is_none_or(|v| (v as u8).abs_diff(p.expected()) > tolerance)
            {
                differences += 1;
                first.get_or_insert_with(|| {
                    format!(
                        "Pair {i} · captured {} ns · output edge {} · expected {}, observed {}",
                        p.ns,
                        i + 1,
                        p.expected(),
                        y.text()
                    )
                });
            }
        }
        let n = pairs.len();
        let unknown = word("result", 0)?.number().is_none()
            && word("pixel", n)?.x == 255
            && word("pixel", n + 1)?.z == 255
            && word("result", n + 1)?.number().is_none()
            && word("result", n + 2)?.number().is_none();
        let facts = format!(
            "{} pairs · {} differences · one edge latency · X startup and X/Z probes {} · {} fs/tick\n{}",
            pairs.len(),
            differences,
            unknown,
            trace.tick_fs,
            first.unwrap_or_default()
        );
        Receipt::publish(
            &id,
            "registered",
            producer,
            inputs,
            facts,
            differences == 0 && unknown,
            vec![
                ("registered.vcd", vcd),
                ("registered_tb.sv.txt", bench.into_bytes()),
                ("registered.sv.txt", listing),
            ],
        )
    }))
}
