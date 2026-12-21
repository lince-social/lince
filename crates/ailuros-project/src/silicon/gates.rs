//! Technology mapping for the verified registered saturating adder.
//! A functional identity is established by exhaustive comparison. The row
//! plan and nominal arc delays are provisional until physical tool reports.
use super::*;
use clock::Clock;
use lince_mixed_signal::hdl::sv::identifier;
use std::fmt::Write;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Function {
    And,
    Or,
    Xor,
    Dff,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Cell {
    pub name: String,
    /// For DFF, data then positive edge clock.
    pub inputs: [String; 2],
    pub output: String,
    pub width_nm: u32,
    pub height_nm: u32,
    /// Combinational arc, or clock to Q at the nominal point.
    pub delay_ps: f64,
    pub setup_ps: f64,
    pub capacitance_ff: f64,
    pub leakage_nw: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub site: String,
    pub cells: BTreeMap<Function, Cell>,
}
fn plain(name: &str) -> bool {
    identifier(name) && !name.contains('$')
}
impl Library {
    pub fn read(data: &[u8]) -> Result<Self, String> {
        let library: Self = decode(data)?;
        library.check()?;
        Ok(library)
    }
    pub fn check(&self) -> Result<(), String> {
        if !plain(&self.site) {
            return Err("Use a named LEF site.".into());
        }
        let mut names = BTreeSet::new();
        let mut heights = BTreeSet::new();
        for f in [Function::And, Function::Or, Function::Xor, Function::Dff] {
            let c = self
                .cells
                .get(&f)
                .ok_or_else(|| format!("Provide a {f:?} cell."))?;
            let pins = [&c.inputs[0], &c.inputs[1], &c.output];
            if pins.iter().any(|p| !plain(p))
                || pins.into_iter().collect::<BTreeSet<_>>().len() != 3
                || !plain(&c.name)
                || !names.insert(&c.name)
                || !(1..=1000000).contains(&c.width_nm)
                || !(1..=1000000).contains(&c.height_nm)
                || [c.delay_ps, c.setup_ps, c.capacitance_ff, c.leakage_nw]
                    .into_iter()
                    .any(|v| !(0.0..=1e9).contains(&v))
                || c.delay_ps == 0.
            {
                return Err(format!(
                    "Review cell {}, pin names, nm dimensions, ps arcs and energy inputs.",
                    c.name
                ));
            }
            heights.insert(c.height_nm);
        }
        if heights.len() != 1 {
            return Err("Use single-height cells on the selected placement site.".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Origin {
    pub source: String,
    pub operation: usize,
    pub signal: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Gate {
    pub name: String,
    pub function: Function,
    pub from: [String; 2],
    pub to: String,
    pub origin: Origin,
    pub xy_nm: [u32; 2],
    pub arrival_ps: f64,
    pub predecessor: Option<usize>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub library: Library,
    pub gates: Vec<Gate>,
    pub outline_nm: [u32; 2],
    pub slack_ps: f64,
    pub critical: usize,
    pub clock: Clock,
}
fn push(gates: &mut Vec<Gate>, f: Function, a: &str, b: &str, out: &str, origin: &Origin) {
    gates.push(Gate {
        name: format!("g{}", gates.len()),
        function: f,
        from: [a.into(), b.into()],
        to: out.into(),
        origin: origin.clone(),
        xy_nm: [0, 0],
        arrival_ps: 0.,
        predecessor: None,
    })
}
pub fn map(
    library: Library,
    c: &Selection,
    clock: Clock,
    origins: [Origin; 3],
) -> Result<Plan, String> {
    c.check()?;
    clock.check()?;
    library.check()?;
    let mut gates = vec![];
    let [p, b, y] = &origins;
    for i in 0..8 {
        push(
            &mut gates,
            Function::Dff,
            &format!("pixel[{i}]"),
            "clk",
            &format!("p{i}"),
            p,
        );
        push(
            &mut gates,
            Function::Dff,
            &format!("bias[{i}]"),
            "clk",
            &format!("b{i}"),
            b,
        );
    }
    for i in 0..8 {
        let (a, b) = (format!("p{i}"), format!("b{i}"));
        if i == 0 {
            push(&mut gates, Function::Xor, &a, &b, "sum0", y);
            push(&mut gates, Function::And, &a, &b, "carry0", y);
        } else {
            let (carry, x, g, t) = (
                format!("carry{}", i - 1),
                format!("xor{i}"),
                format!("gen{i}"),
                format!("prop{i}"),
            );
            push(&mut gates, Function::Xor, &a, &b, &x, y);
            push(&mut gates, Function::And, &a, &b, &g, y);
            push(&mut gates, Function::Xor, &x, &carry, &format!("sum{i}"), y);
            push(&mut gates, Function::And, &x, &carry, &t, y);
            push(&mut gates, Function::Or, &g, &t, &format!("carry{i}"), y);
        }
    }
    for i in 0..8 {
        push(
            &mut gates,
            Function::Or,
            &format!("sum{i}"),
            "carry7",
            &format!("sat{i}"),
            y,
        );
        push(
            &mut gates,
            Function::Dff,
            &format!("sat{i}"),
            "clk",
            &format!("result[{i}]"),
            y,
        );
    }
    let area: f64 = gates
        .iter()
        .map(|g| {
            let m = &library.cells[&g.function];
            f64::from(m.width_nm) * f64::from(m.height_nm)
        })
        .sum();
    let width = (area * 100. / f64::from(c.utilization_percent) / c.aspect)
        .sqrt()
        .ceil() as u32;
    let width = width.max(
        library
            .cells
            .values()
            .map(|m| m.width_nm)
            .max()
            .unwrap_or(1),
    );
    let height = library.cells[&Function::Dff].height_nm;
    let (mut x, mut row) = (0, 0);
    let mut drivers = BTreeMap::<String, usize>::new();
    let mut worst = f64::NEG_INFINITY;
    let mut critical = 0;
    for i in 0..gates.len() {
        let cell = &library.cells[&gates[i].function];
        if x + cell.width_nm > width {
            x = 0;
            row += 1
        }
        gates[i].xy_nm = [x, row * height];
        x += cell.width_nm;
        let upstream = gates[i]
            .from
            .iter()
            .filter_map(|wire| drivers.get(wire).copied())
            .max_by(|&a, &b| gates[a].arrival_ps.total_cmp(&gates[b].arrival_ps));
        let arrival = upstream.map_or(0., |id| gates[id].arrival_ps);
        let capture = gates[i].function == Function::Dff;
        if capture {
            let need = if upstream.is_some() {
                arrival
            } else {
                clock.input_ns * 1e3
            } + cell.setup_ps;
            if need > worst {
                worst = need;
                critical = i
            }
            if upstream.is_some() && cell.delay_ps + clock.output_ns * 1e3 > worst {
                worst = cell.delay_ps + clock.output_ns * 1e3;
                critical = i
            }
        }
        gates[i].predecessor = upstream;
        gates[i].arrival_ps = if capture {
            cell.delay_ps
        } else {
            arrival + cell.delay_ps
        };
        drivers.insert(gates[i].to.clone(), i);
    }
    let outline_nm = [
        width,
        ((row + 1) * height).max((f64::from(width) * c.aspect).ceil() as u32),
    ];
    let slack_ps = 1e3 * (clock.period_ns - clock.uncertainty_ns) - worst;
    Ok(Plan {
        library,
        gates,
        outline_nm,
        slack_ps,
        critical,
        clock,
    })
}
impl Plan {
    pub fn netlist(&self) -> Result<String, String> {
        self.library.check()?;
        let mut v = String::from(
            "module lince_top(input clk, input [7:0] pixel, input [7:0] bias, output [7:0] result);\n",
        );
        for g in &self.gates {
            if !g.to.starts_with("result[") {
                let _ = writeln!(v, "wire {};", g.to);
            }
        }
        for g in &self.gates {
            let cell = &self.library.cells[&g.function];
            let _ = writeln!(
                v,
                "{} {} (.{}({}), .{}({}), .{}({}));",
                cell.name,
                g.name,
                cell.inputs[0],
                g.from[0],
                cell.inputs[1],
                g.from[1],
                cell.output,
                g.to
            );
        }
        v.push_str("endmodule\n");
        Ok(v)
    }
    pub fn select(&self, q: &str) -> Result<usize, String> {
        match q.trim() {
            "" | "critical" if self.critical < self.gates.len() => Ok(self.critical),
            key => {
                let bit = key
                    .strip_prefix("line=")
                    .and_then(|v| v.parse::<usize>().ok());
                self.gates
                    .iter()
                    .position(|g| {
                        g.name == key
                            || g.to == key
                            || g.from.iter().any(|v| v == key)
                            || g.origin.signal == key
                            || Some(g.origin.operation) == bit
                    })
                    .ok_or_else(|| {
                        format!("Select critical, a gate, a net or line=N. No match for {key}.")
                    })
            }
        }
    }
    pub fn path(&self, q: &str) -> Result<Vec<&Gate>, String> {
        let mut next = Some(self.select(q)?);
        let mut gates = vec![];
        while let Some(i) = next {
            let g = self.gates.get(i).ok_or("Invalid path index.")?;
            if g.predecessor.is_some_and(|p| p >= i) {
                return Err("A saved path has a cyclic predecessor.".into());
            }
            gates.push(g);
            next = g.predecessor
        }
        gates.reverse();
        Ok(gates)
    }
    pub fn describe(&self, q: &str) -> Result<String, String> {
        let mut rows = vec![format!(
            "{} cells · provisional outline {} × {} nm · core {} ns\nNominal setup slack {:.3} ps before extracted wires. Hold and signoff require corner reports.",
            self.gates.len(),
            self.outline_nm[0],
            self.outline_nm[1],
            self.clock.period_ns,
            self.slack_ps
        )];
        for g in self.path(q)? {
            let c = self
                .library
                .cells
                .get(&g.function)
                .ok_or("Missing gate view.")?;
            rows.push(format!(
                "{} {} · {} and {} → {} · ({}, {}) + {} × {} nm · Q or output {:.3} ps · {} L{} {}",
                g.name,
                c.name,
                g.from[0],
                g.from[1],
                g.to,
                g.xy_nm[0],
                g.xy_nm[1],
                c.width_nm,
                c.height_nm,
                g.arrival_ps,
                g.origin.source,
                g.origin.operation,
                g.origin.signal
            ))
        }
        Ok(rows.join("\n"))
    }
    /// Parallel Boolean simulation over 64 stimuli per word. Input flops
    /// capture at edge n, the mapped logic evaluates, and output flops
    /// capture that data at n+1. No reset value is assumed.
    pub fn equivalence(&self) -> Result<usize, String> {
        self.library.check()?;
        if self.gates.len() > 4096 {
            return Err("Reduce the mapped network.".into());
        }
        let mut registered = BTreeSet::new();
        let mut names = BTreeSet::new();
        for g in &self.gates {
            if !names.insert(g.name.as_str()) {
                return Err(format!("Duplicate gate {}.", g.name));
            }
            let primary = |s: &str| s.starts_with("pixel[") || s.starts_with("bias[");
            let capture = g.function == Function::Dff;
            if g.from.iter().any(|x| x.starts_with("result["))
                || (capture
                    && (g.from[1] != "clk" || primary(&g.from[0]) == g.to.starts_with("result[")))
                || (!capture && (g.to.starts_with("result[") || g.from.iter().any(|x| primary(x))))
            {
                return Err(format!("{} breaks the one-edge IO contract.", g.name));
            }
            if g.function == Function::Dff {
                registered.insert(g.to.as_str());
            }
        }
        if registered.len() != 24 {
            return Err("Expect 16 input and eight output register bits.".into());
        }
        for start in (0u32..65536).step_by(64) {
            let mut nets = BTreeMap::<String, u64>::new();
            let mut expected = [0u64; 8];
            for k in 0..64 {
                let n = start + k;
                let a = (n >> 8) as u8;
                let b = n as u8;
                let sum = lince_mixed_signal::hdl::saturating_reference(a, b);
                for (i, slot) in expected.iter_mut().enumerate() {
                    let bit = 1u64 << k;
                    if (sum >> i) & 1 != 0 {
                        *slot |= bit
                    }
                    for (name, v) in [("pixel", a), ("bias", b)] {
                        let input = nets.entry(format!("{name}[{i}]")).or_default();
                        if (v >> i) & 1 != 0 {
                            *input |= bit
                        }
                    }
                }
            }
            for gate in &self.gates {
                let [a, b] = &gate.from;
                let value = |wire: &str| {
                    nets.get(wire)
                        .copied()
                        .ok_or_else(|| format!("{} has no source for {wire}.", gate.name))
                };
                let result = match gate.function {
                    Function::Dff => value(a)?,
                    Function::Xor => value(a)? ^ value(b)?,
                    Function::And => value(a)? & value(b)?,
                    Function::Or => value(a)? | value(b)?,
                };
                if nets.insert(gate.to.clone(), result).is_some() {
                    return Err(format!("Multiple drivers at {}.", gate.to));
                }
            }
            let mut diff = 0;
            for (i, expected) in expected.iter().enumerate() {
                let name = format!("result[{i}]");
                if !registered.contains(name.as_str()) {
                    return Err(format!("Unregistered output {name}."));
                }
                diff |= nets[&name] ^ *expected;
            }
            if diff != 0 {
                return Err(format!(
                    "First mapped difference at vector {}.",
                    start + diff.trailing_zeros()
                ));
            }
        }
        Ok(65536)
    }
}

impl Plan {
    /// Preserve bit-level selection across the wrapper. An expression or
    /// a source line can have several physical instances. Select one
    /// explicitly to continue to the master and its device contacts.
    pub fn instances(&self, q: &str) -> Result<Vec<&Gate>, String> {
        let q = q.trim();
        if q.is_empty() || q == "critical" {
            return self.path("critical");
        }
        let line = q
            .strip_prefix("line=")
            .and_then(|v| v.parse::<usize>().ok());
        let out = self
            .gates
            .iter()
            .filter(|g| {
                g.to == q
                    || g.name == q
                    || g.from.iter().any(|v| v == q)
                    || g.origin.signal == q
                    || line == Some(g.origin.operation)
            })
            .collect::<Vec<_>>();
        if out.is_empty() {
            return Err(format!("No instance for {q}."));
        }
        Ok(out)
    }
    /// Advance from the gate actually shown, including the default entry
    /// for a critical path. Only explicit navigation can replace an instance
    /// that no longer belongs to a changed query.
    pub fn next_instance(&self, q: &str, instance: &str) -> Result<&Gate, String> {
        let gates = self.instances(q)?;
        let current = if instance.is_empty() {
            self.gates
                .get(self.select(q)?)
                .ok_or("Choose a mapped instance.")?
                .name
                .as_str()
        } else {
            instance
        };
        let next = gates
            .iter()
            .position(|g| g.name == current)
            .map_or(0, |i| i + 1);
        gates
            .get(next)
            .or_else(|| gates.first())
            .copied()
            .ok_or("Choose a mapped instance.".into())
    }

    pub fn focus(&self, q: &str, instance: &str) -> Result<&Gate, String> {
        let gates = self.instances(q)?;
        if instance.is_empty() {
            let selected = self.select(q)?;
            return self
                .gates
                .get(selected)
                .ok_or("Choose a mapped instance.".into());
        }
        gates
            .into_iter()
            .find(|g| g.name == instance)
            .ok_or_else(|| format!("Instance {instance} is outside the selection {q}."))
    }
}
