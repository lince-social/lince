use super::*;
use lince_ailuros::processor::{self, Experiment, Image, Report};
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Specimen {
    source: String,
    model: Experiment,
}
#[derive(Serialize, Deserialize)]
struct Comparison {
    reference_cycles: u64,
    same_order: bool,
    run: Report,
}
struct RunCore;
fn optional<T: std::str::FromStr>(s: &str) -> Result<Option<T>, String> {
    if s.is_empty() || s == "off" {
        Ok(None)
    } else {
        s.parse()
            .map(Some)
            .map_err(|_| format!("Use a whole number or off instead of {s}."))
    }
}
impl Study<8> for RunCore {
    type Config = Specimen;
    type Output = Comparison;
    const KIND: &'static str = "rv32i";
    const TITLE: &'static str = "Processor study";
    const BUDGET_MS: u64 = 15000;
    fn parse(
        &self,
        _: &Shared,
        [source, retire, irq, reset, load, delay, bit, period]: [String; 8],
    ) -> Result<Specimen, String> {
        let model = Experiment {
            retire: retire.parse().map_err(|_| "Choose a retirement count.")?,
            interrupt_after: optional(&irq)?,
            reset_after: optional(&reset)?,
            load: load.parse().map_err(|_| "Choose which load to delay.")?,
            delay: delay.parse().map_err(|_| "Use whole wait cycles.")?,
            flip_bit: optional(&bit)?,
            period_ns: period.parse().map_err(|_| "Use whole ns per clock.")?,
        };
        model.validate()?;
        Ok(Specimen { source, model })
    }
    fn fields(&self, c: &Specimen) -> [String; 8] {
        let m = &c.model;
        let opt = |v: Option<u32>| v.map_or_else(|| "off".to_string(), |n| n.to_string());
        [
            c.source.clone(),
            m.retire.to_string(),
            opt(m.interrupt_after),
            opt(m.reset_after),
            m.load.to_string(),
            m.delay.to_string(),
            opt(m.flip_bit.map(u32::from)),
            m.period_ns.to_string(),
        ]
    }
    fn prepare(&self, s: &Session, k: Key, c: Specimen) -> Result<Job, String> {
        if !c.source.starts_with("logic/")
            || !c.source.ends_with(".hex")
            || s.sources()
                .get(&c.source)
                .is_none_or(|entry| entry.role != lince_ailuros_package::Role::Source)
        {
            return Err("Save a raw .hex program under logic/.".into());
        }
        let mut inputs = k.inputs(s, [])?;
        inputs.add(s, &c.source)?;
        let source = members::text_in(s, &c.source)?;
        Ok(Box::new(move || {
            let image = Image::read(&source)?;
            let clean = Experiment {
                delay: 0,
                flip_bit: None,
                ..c.model.clone()
            };
            let reference = processor::compare(&image, &clean)?;
            let current = processor::compare(&image, &c.model)?;
            let same_order = reference
                .report
                .boundaries
                .iter()
                .map(|b| &b.actual)
                .eq(current.report.boundaries.iter().map(|b| &b.actual));
            let mut generated = k.produce(
                inputs,
                "rv32i-differential/1",
                Comparison {
                    reference_cycles: reference.report.cycles,
                    same_order,
                    run: current.report,
                },
                vec![],
            )?;
            for (name, bytes) in [("zero-wait", reference.vcd), ("clocked", current.vcd)] {
                generated
                    .files
                    .push((format!("logic/{}/rv32-{name}.vcd", k.id), bytes));
            }
            Ok(generated)
        }))
    }
    fn inspect(
        &self,
        s: &Session,
        c: &Specimen,
        f: &Field<Comparison>,
        q: &str,
    ) -> Result<String, String> {
        let report = &f.data.run;
        let at = match q {
            "" | "first" => report.first.as_ref().map_or(0, |d| d.index),
            _ if q.starts_with("pc=") => {
                let value = u32::from_str_radix(q[3..].trim_start_matches("0x"), 16)
                    .map_err(|_| "Use pc=hex.")?;
                report
                    .boundaries
                    .iter()
                    .position(|b| b.actual.pc == value)
                    .ok_or("PC never reached.")?
            }
            _ => q
                .parse::<usize>()
                .map_err(|_| "Inspect first, pc=hex or a zero-based event number.")?,
        };
        if at >= report.boundaries.len() {
            return Err("Choose an event inside the run.".into());
        }
        let source = members::text_in(s, &c.source)?;
        let mut text = vec![format!(
            "{} retired · {} cycles ({} ns) · zero wait {} cycles · {} loads · {} stalled cycles\nInterpreter {} · same events and effects as zero wait {}",
            report.retired,
            report.cycles,
            report.cycles * u64::from(c.model.period_ns),
            f.data.reference_cycles,
            report.loads,
            report.wait_cycles,
            if report.agrees() {
                "agrees"
            } else if report.first.is_some() {
                "differs"
            } else {
                "incomplete"
            },
            f.data.same_order
        )];
        text.extend(report.incomplete.iter().cloned());
        if let Some(d) = &report.first {
            text.push(format!(
                "First difference at event {} · {}\nExpected {:?}\nObserved {:?}",
                d.index,
                d.reason,
                d.expected,
                report.boundaries.get(d.index).map(|b| &b.actual)
            ))
        }
        for (i, b) in report
            .boundaries
            .iter()
            .enumerate()
            .skip(at.saturating_sub(3))
            .take(14)
        {
            let o = &b.actual;
            let row = b
                .line
                .and_then(|n| source.lines().nth(n.saturating_sub(1)))
                .unwrap_or_default();
            text.push(format!(
                "{}#{i} · cycle {} · after {} · {:#06x} → {:#06x} · {:?} · {}\n{}{}",
                if i == at { "▶ " } else { "" },
                b.cycle,
                b.retired_before,
                o.pc,
                o.next_pc,
                o.event,
                row,
                o.register
                    .map_or_else(String::new, |(rd, value)| format!("x{rd}={value:#010x} ")),
                o.memory.map_or_else(String::new, |m| format!(
                    "{}{} [{:#x}] {:#x}",
                    if m.write { "W" } else { "R" },
                    m.bytes * 8,
                    m.address,
                    m.data
                ))
            ));
            if i == at {
                text.push(format!("Post-event CSRs · {:x?}", o.system))
            }
        }
        Ok(text.join("\n"))
    }
}
pub(super) fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>) {
    section(w, panel, v, "Processor and retirement", |w, panel, v| {
        let f = forms::panel(
            w,
            panel,
            v,
            RunCore,
            &[
                processor::CONTRACT,
                "Enter interrupt and warm reset boundaries as counts of retired instructions or off. Choose the load by ordinal from 1. A flipped bit affects only the proposed core.",
                "Inspect first, pc=hex or an event index. VCD phase 0 fetch, 1 decode, 2 execute, 3 bus, 4 commit, 5 trap, 6 reset. The zero-wait run uses the same image and boundary schedule.",
            ],
            [
                ("Word image", "logic/dependent.hex", 220.),
                ("Retirements", "22", 100.),
                ("IRQ after", "5", 100.),
                ("Reset after", "12", 110.),
                ("Load number", "1", 100.),
                ("Extra cycles", "1", 100.),
                ("Flip bit", "off", 90.),
                ("Period ns", "10", 100.),
            ],
            "first",
        );
        let row = look::wrap_row(w, panel);
        let view = v.clone();
        look::button(w, row, "Edit RV32I words in IDE", move |w| {
            let path = string(w, f.entries[0]);
            if !path.ends_with(".hex") {
                return view.say(w, "Use a .hex source in logic/.");
            }
            editor::open(w, &view, &path, processor::EXAMPLE)
        });
    })
}
