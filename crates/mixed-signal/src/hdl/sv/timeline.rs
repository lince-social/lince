//! Integer ns stimuli. Settle all inputs, sample all active edges, then
//! commit simultaneously. Assertions are functional timing checks at
//! observation points, independent of target-specific propagation delay.
mod assertions;
use super::*;
use assertions::Monitor;
use pixels::Track;
use std::fmt::Write;

pub const EXAMPLE: &str = r#"module delay #(parameter int unsigned W = 8)
 (input logic clk, reset_n, enable,
  input logic [W-1:0] d, output logic [W-1:0] q);
  always_ff @(posedge clk or negedge reset_n) begin
    if (!reset_n) q <= 0;
    else if (enable) q <= d;
  end
endmodule
module samples #(parameter int unsigned WIDTH = 8)
 (input logic clk, reset_n, write,
  input logic [1:0] addr, input logic [WIDTH-1:0] data,
  output logic [WIDTH-1:0] q);
  logic [WIDTH-1:0] ram [0:3];
  always_ff @(posedge clk) if (write) ram[addr] <= data;
  delay #(.W(WIDTH)) stage (.clk(clk), .reset_n(reset_n),
    .enable(!write), .d(ram[addr]), .q(q));
endmodule
"#;
pub const INPUTS: &str = "clock clk 10 40; 0 reset_n 0; 0 write 1; 0 addr 2; 0 data 42; 8 reset_n 1; 9 write 0; 22 addr 1";
pub const RULES: &str = "setup data clk 2; hold data clk 1; pulse clk 4; expect 5 q 0; expect 15 q 42; expect 25 q 8'hxx";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub ns: u64,
    pub signal: String,
    pub line: usize,
    pub reason: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Trace {
    pub times: Vec<u64>,
    pub tracks: Vec<Track>,
    pub assertions: usize,
    pub failures: usize,
    pub findings: Vec<Finding>,
    pub clocks: Vec<String>,
    pub compared: usize,
}
impl Trace {
    pub fn window(&self, q: &str) -> Result<String, String> {
        let index = self
            .findings
            .first()
            .map_or(0, |f| self.times.partition_point(|&n| n < f.ns));
        let (lines, _) = pixels::window(&self.tracks, &self.times, index, q)?;
        Ok(lines.join("\n"))
    }
    fn fail(&mut self, ns: u64, s: &Signal, reason: String) {
        self.failures += 1;
        if self.findings.len() < 128 {
            self.findings.push(Finding {
                ns,
                signal: s.name.clone(),
                line: s.operation.unwrap_or(s.declaration),
                reason,
            });
        }
    }
}
type Events = BTreeMap<u64, BTreeMap<usize, Word>>;
fn lines(s: &str) -> impl Iterator<Item = Vec<&str>> {
    s.split([';', '\n'])
        .map(|row| row.split_whitespace().collect::<Vec<_>>())
        .filter(|r| !r.is_empty())
}
pub fn parameters(s: &str) -> Result<BTreeMap<String, u32>, String> {
    let mut result = BTreeMap::new();
    for pair in s.split([' ', ',', ';', '\n']).filter(|x| !x.is_empty()) {
        let (name, value) = pair
            .split_once('=')
            .ok_or("Use NAME=number per parameter.")?;
        if !identifier(name)
            || result
                .insert(
                    name.into(),
                    value
                        .parse()
                        .map_err(|_| "Choose unsigned parameter values.")?,
                )
                .is_some()
        {
            return Err(format!("Duplicate or invalid parameter {name}."));
        }
    }
    Ok(result)
}
fn ns(s: &str) -> Result<u64, String> {
    s.parse::<u64>()
        .ok()
        .filter(|&n| n <= 86_400_000_000_000)
        .ok_or_else(|| format!("Use a whole number of ns up to one day, found {s}."))
}
fn literal(signal: &Signal, value: &str) -> Result<Word, String> {
    let n = signal.width;
    if value.eq_ignore_ascii_case("x") {
        return Ok(Word::unknown(n));
    }
    if value.eq_ignore_ascii_case("z") {
        return Ok(Word {
            width: n,
            bits: 0,
            x: 0,
            z: word::mask(n),
        });
    }
    let w = Word::literal(value)?;
    if (value.contains('\'') && w.width != n) || w.bits > word::mask(n) {
        return Err(format!("Use a {n}-bit value for {}.", signal.name));
    }
    Ok(w.resized(n))
}
fn schedule(d: &Design, script: &str) -> Result<Events, String> {
    let mut events = Events::new();
    let mut left = 65536usize;
    let mut add = |time, name: &str, word: Word| {
        let id = d.id(name)?;
        let sig = &d.signals[id];
        if sig.direction != Some(Direction::Input) || word.width != sig.width {
            return Err(format!("Use an input of {} bits for {name}.", word.width));
        }
        left = left
            .checked_sub(1)
            .ok_or("Use up to 65536 input changes.")?;
        if events.entry(time).or_default().insert(id, word).is_some() {
            return Err(format!("Duplicate drive at {time} ns on {name}."));
        }
        Ok(())
    };
    for words in lines(script) {
        match words.as_slice() {
            ["clock", name, period, until] => {
                let (period, until) = (ns(period)?, ns(until)?);
                if period < 2 || period % 2 != 0 || period > until {
                    return Err("Use an even clock period and at least one full cycle.".into());
                }
                for k in 0..=until / (period / 2) {
                    add(k * (period / 2), name, Word::unsigned(1, k % 2))?
                }
            }
            [t, name, value] => add(ns(t)?, name, literal(&d.signals[d.id(name)?], value)?)?,
            _ => return Err("Use ns input value or clock input period_ns until_ns.".into()),
        }
    }
    let initial = events.get(&0).ok_or("Start at 0 ns.")?;
    for id in d
        .signals
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (s.direction == Some(Direction::Input)).then_some(i))
    {
        if !initial.contains_key(&id) {
            return Err(format!(
                "Set {} at 0 ns. Use x for an unknown input.",
                d.signals[id].name
            ));
        }
    }
    Ok(events)
}
fn structural(
    d: &Design,
    events: &Events,
    gates: &str,
) -> Result<Option<crate::hdl::Evaluation>, String> {
    if gates.trim().is_empty() {
        return Ok(None);
    }
    if d.ports().any(|p| p.width != 1) || gates.contains('@') {
        return Err("Use scalar ports and supply only gates for the structural reference.".into());
    }
    let mut code = gates.replace(';', "\n");
    for (time, changes) in events {
        for (&id, w) in changes {
            let _ = write!(code, "\n@{time} {} {}", d.signals[id].name, w.text());
        }
    }
    let reference = crate::hdl::evaluate(&code, &std::sync::atomic::AtomicBool::new(false))?;
    for p in d.ports().filter(|p| p.direction == Some(Direction::Output)) {
        if !reference.part.terminals().contains(&p.name) {
            return Err(format!("Drive {} in the structural reference.", p.name));
        }
    }
    Ok(Some(reference))
}
pub fn simulate(mut d: Design, script: &str, rules: &str, gates: &str) -> Result<Trace, String> {
    if script.len() > 65536 || rules.len() > 16384 || gates.len() > 65536 {
        return Err("Reduce the clock study inputs.".into());
    }
    let mut events = schedule(&d, script)?;
    let mut monitors = Monitor::parse(&d, rules, &mut events)?;
    let bits = d
        .signals
        .iter()
        .map(|s| usize::from(s.width))
        .sum::<usize>();
    if bits * events.len() > 20 * 1024 * 1024
        || (d.signals.len() + monitors.len()) * events.len() > 3_000_000
    {
        return Err("Reduce the capture length or number of signals.".into());
    }
    let reference = structural(&d, &events, gates)?;
    let mut trace = Trace {
        times: vec![],
        tracks: d
            .signals
            .iter()
            .map(|s| Track {
                signal: s.clone(),
                values: String::new(),
            })
            .collect(),
        assertions: 0,
        failures: 0,
        findings: vec![],
        clocks: d.clocks().into_iter().map(str::to_string).collect(),
        compared: 0,
    };
    let mut last = vec![0u64; d.signals.len()];
    d.settle();
    for (time, changes) in events {
        let before = d.values.clone();
        for (id, value) in changes {
            d.values[id] = value
        }
        d.settle();
        d.sample_edge(&before);
        trace.times.push(time);
        for (i, s) in d.signals.iter().enumerate() {
            let word = d.values[i].text();
            trace.tracks[i].values.push_str(&word);
            if let Some(r) = &reference
                && s.direction == Some(Direction::Output)
            {
                let expected = r
                    .waveform(&s.name)
                    .and_then(|samples| {
                        samples
                            .partition_point(|(ns, _)| *ns <= time)
                            .checked_sub(1)
                            .map(|i| samples[i].1.render())
                    })
                    .unwrap_or_else(|| "x".into());
                trace.compared += 1;
                if expected != word {
                    trace.fail(
                        time,
                        s,
                        format!("Structural reference {expected}, observed {word}"),
                    )
                }
            }
        }
        for rule in &mut monitors {
            rule.inspect(&d, &before, &last, time, &mut trace)
        }
        for (i, v) in d.values.iter().enumerate() {
            if *v != before[i] {
                last[i] = time
            }
        }
    }
    let until = *trace.times.last().ok_or("No samples.")?;
    for m in monitors {
        m.finish(&d, until, &mut trace)
    }
    Ok(trace)
}
