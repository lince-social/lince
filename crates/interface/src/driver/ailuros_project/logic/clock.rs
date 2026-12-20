use super::*;
use sv::timeline::{self, Trace};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Clock {
    source: String,
    top: String,
    parameters: String,
    drives: String,
    assertions: String,
    gates: String,
}
struct Timing;
impl Study<6> for Timing {
    type Config = Clock;
    type Output = Trace;
    const KIND: &'static str = "clocked";
    const TITLE: &'static str = "Clock study";
    const BUDGET_MS: u64 = 20000;
    fn parse(
        &self,
        _: &Shared,
        [source, top, parameters, drives, assertions, gates]: [String; 6],
    ) -> Result<Clock, String> {
        timeline::parameters(&parameters)?;
        if !sv::identifier(&top) {
            return Err("Choose a top module.".into());
        }
        Ok(Clock {
            source,
            top,
            parameters,
            drives,
            assertions,
            gates,
        })
    }
    fn fields(&self, c: &Clock) -> [String; 6] {
        [
            &c.source,
            &c.top,
            &c.parameters,
            &c.drives,
            &c.assertions,
            &c.gates,
        ]
        .map(String::clone)
    }
    fn prepare(&self, s: &Session, k: Key, c: Clock) -> Result<Job, String> {
        let mut inputs = k.inputs(s, [])?;
        inputs.add(s, &c.source)?;
        let source = design(s, &c.source)?;
        Ok(Box::new(move || {
            let d = Design::with_parameters(&source, &c.top, timeline::parameters(&c.parameters)?)?;
            let report = timeline::simulate(d, &c.drives, &c.assertions, &c.gates)?;
            let vcd = lince_mixed_signal::hdl::capture::write_tracks(
                &report.tracks,
                &report.times,
                &c.top,
            )?;
            let mut g = k.produce(inputs, "native-sv-clock/1", report, vec![])?;
            g.files.push((format!("logic/{}/clocked.vcd", k.id), vcd));
            Ok(g)
        }))
    }
    fn inspect(&self, s: &Session, c: &Clock, f: &Field<Trace>, q: &str) -> Result<String, String> {
        let r = &f.data;
        let mut text = vec![format!(
            "{} · {} samples · clocks {} · {} assertions · {} scalar comparisons · {} findings",
            c.source,
            r.times.len(),
            r.clocks.join(", "),
            r.assertions,
            r.compared,
            r.failures
        )];
        let src = design(s, &c.source)?;
        for a in r.findings.iter().take(8) {
            text.push(format!(
                "{} ns · {} · L{} · {}\n{}",
                a.ns,
                a.signal,
                a.line,
                a.reason,
                src.lines()
                    .nth(a.line.saturating_sub(1))
                    .unwrap_or_default()
                    .trim()
            ))
        }
        text.push(r.window(q)?);
        Ok(text.join("\n"))
    }
}
pub(super) fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>) {
    section(w, panel, v, "Clocked logic", |w, panel, v| {
        let f = forms::panel(
            w,
            panel,
            v,
            Timing,
            &[
                "Use named instances, unsigned parameters, one-dimensional memory and nonblocking edge-triggered assignments. Read before write on a shared edge. Uncertain enables or addresses merge possible writes.",
                "Separate commands with semicolons. Set every input at 0 ns using ns port value, x or z. Use clock name period_ns until_ns for repeating clocks.",
                "Inspect a signal such as stage.q, ram[2] or line=5 followed by an optional time in ns. Check setup and hold on rising edges, pulse on both edges, known signal clock or expect ns signal value.",
                "For scalar ports you may supply a gate reference such as and y a b; dff q y clk. The same input schedule drives both designs.",
            ],
            [
                ("SystemVerilog", "logic/samples.sv", 220.),
                ("Top", "samples", 125.),
                ("Overrides", "WIDTH=8", 205.),
                ("Input schedule", timeline::INPUTS, 470.),
                ("Assertions", timeline::RULES, 450.),
                ("Scalar gates", "", 225.),
            ],
            "stage.q 15",
        );
        let row = look::wrap_row(w, panel);
        let view = v.clone();
        look::button(w, row, "Edit clocked block in IDE", move |w| {
            let path = string(w, f.entries[0]);
            if !path.ends_with(".sv") {
                return view.say(w, "Use a .sv source under logic/.");
            }
            editor::open(w, &view, &path, timeline::EXAMPLE)
        });
        show(w, panel, v, "Inspect elaborated hierarchy", move |w, s| {
            let [path, top, params] = values(w, [f.entries[0], f.entries[1], f.entries[2]]);
            let d =
                Design::with_parameters(&design(s, &path)?, &top, timeline::parameters(&params)?)?;
            Ok(d.signals()
                .iter()
                .map(|sig| {
                    format!(
                        "{} · {} bits · declaration L{} · {}",
                        sig.name,
                        sig.width,
                        sig.declaration,
                        sig.operation
                            .map_or_else(|| "external input".into(), |l| format!("operation L{l}"))
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"))
        })
    })
}
