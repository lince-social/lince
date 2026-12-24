//! **Bench firmware**: turn a virtual knob and watch Rust respond (`bench_firmware`,
//! `institute/trails/final/ailuros/14-firmware.lingua`, the first checkbox of "Turn a virtual knob").
//!
//! **A separate simulated circuit.** `Open bench circuit` opens a circuit of its own, apart from the
//! project's sheet: a 3.3 V supply across the 10 kΩ linear track of Potentiometer.lingua, whose
//! ideal, unloaded wiper is the Laboratory converter's channel 0
//! ([`lince_ailuros::project::counter`]). Nothing in the open project changes.
//!
//! **A small Rust program for the RV32I subset is bound to it.** The bench program
//! (`crates/ailuros/firmware/bench/main.rs`, which compiles the C3 project's own `sample.rs`) is
//! checked before it runs ([`counter::bindable`]): every word an instruction of the supported
//! RV32I subset, every register one the Laboratory models. A program that fails either is refused
//! with the instruction or the address.
//!
//! **It samples on request.** `Turn knob` moves the wiper to a fraction of travel the track admits,
//! typed as a percentage or exactly as a fraction (`1/3`, `2/3`); `Request sample` asks the
//! program for one sample. It reads the converter, calls `sample` and sets GPIO2 high for counts of
//! at least 2048; the panel shows the voltage, the counts, the four bytes, the output level in the
//! GPIO2 register, and apart from it the pad's voltage and the current in its modeled 100 kΩ load
//! as the circuit answers (the second checkbox: one third and two thirds of travel).
//!
//! **One timeline, and checkpoints of the device and the circuit together** (the third checkbox).
//! The execution and peripherals are the shared RV32I emulator the Laboratory runs too
//! ([`lince_firmware_build::mcu`]); the wiper and the GPIO2 pad are terminals of
//! `lince-mixed-signal` circuits. `Timeline` lists, in device nanoseconds at the labelled
//! Laboratory quantum, each input event, the instruction that sampled the converter and the
//! voltage it saw, the conversion, each byte, the output edge with its instruction, and the pad's
//! response. `Save checkpoint` keeps the CPU and the circuit together; `Restore checkpoint` puts
//! both back, and the timeline returns to that point.
//!
//! **A detached wiper is not a reading** (the fourth checkbox). `Detach wiper` disconnects the
//! converter's input: a request then reads unavailable, with no bytes sent, unless `Set bias
//! model` declares what the input settles to (a source behind a resistance). `Attach wiper` puts
//! the track back and drops the bias model. `Program` binds another image of the open project by
//! its path instead of the bench program; one that reaches a register the Laboratory does not
//! model is refused with that address before anything opens, and one whose access is only known
//! at run time is stopped at the access with the address.
//!
//! Everything here is a simulation; the labels the emulator states say what it is not: no
//! installation, physical output, board calibration or claim of C3 timing belongs to this run, and
//! the panel offers none.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros::project::counter::{
    self, Bench, Bias, Checkpoint, Entry, Level, Reading, Step, What,
};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::super::{Castle, caption, group};

/// The simulated circuit and its last answer, independent of the project's sheet.
#[derive(Default)]
struct Run {
    bench: Option<Bench>,
    last: Option<Step>,
    /// The CPU and the circuit as `Save checkpoint` kept them, with the answer shown then.
    checkpoint: Option<(Checkpoint, Option<Step>)>,
}

impl Run {
    /// `Open bench circuit`: a fresh circuit with `program` bound (a project path and its bytes),
    /// or the bench program when none is named, or why not. The image is checked before it runs:
    /// an unsupported peripheral access is refused with its address and nothing opens.
    fn open(&mut self, program: Option<(&str, &[u8])>) -> String {
        let (named, image) = program.unwrap_or(("bench_firmware", counter::ELF));
        let bound = match counter::bindable(image) {
            Ok(bound) => bound,
            Err(why) => return format!("{named} was not bound: {why}"),
        };
        match Bench::with_image(image) {
            Ok(bench) => {
                let at = bench.position();
                self.bench = Some(bench);
                self.last = None;
                self.checkpoint = None;
                format!(
                    "Opened a separate simulated circuit: {} V across the {} kΩ track, its ideal \
                     unloaded wiper on the Laboratory converter. Bound {named} (RV32I): \
                     {bound}. The knob is at {}.",
                    counter::SUPPLY_VOLTS,
                    counter::TRACK_OHMS / 1000.,
                    percent(at)
                )
            }
            Err(why) => format!("The bench circuit did not open: {why}"),
        }
    }

    /// `Turn knob` to `travel`: a percentage of the track's travel, or an exact fraction such as
    /// `1/3`.
    fn turn(&mut self, travel: &str) -> String {
        let Some(bench) = self.bench.as_mut() else {
            return "Open the bench circuit first.".to_owned();
        };
        let Some(position) = travel_of(travel) else {
            return format!(
                "`{travel}` is not a percentage of travel nor a fraction such as 1/3"
            );
        };
        match bench.turn(position) {
            Ok(()) => format!(
                "Turned the knob to {}. Request a sample to see the program answer.",
                percent(position)
            ),
            Err(why) => format!("The knob did not move: {why}"),
        }
    }

    /// `Detach wiper`: the converter's input is then undetermined unless a bias model says
    /// otherwise.
    fn detach(&mut self) -> String {
        let Some(bench) = self.bench.as_mut() else {
            return "Open the bench circuit first.".to_owned();
        };
        bench.detach_wiper();
        match bench.bias() {
            Some(bias) => format!(
                "Detached the wiper. The bias model ({} V behind {} Ω) determines the \
                 converter's input.",
                bias.volts, bias.ohms
            ),
            None => "Detached the wiper. The converter's input is undetermined: a request reads \
                     unavailable until a bias model determines it."
                .to_owned(),
        }
    }

    /// `Attach wiper`: back on the track; the bias model is dropped with the detachment.
    fn attach(&mut self) -> String {
        let Some(bench) = self.bench.as_mut() else {
            return "Open the bench circuit first.".to_owned();
        };
        bench.attach_wiper();
        "Attached the wiper to the converter; the bias model no longer applies.".to_owned()
    }

    /// `Set bias model`: a source of `volts` behind `ohms` at the detached converter input.
    fn bias(&mut self, volts: &str, ohms: &str) -> String {
        let Some(bench) = self.bench.as_mut() else {
            return "Open the bench circuit first.".to_owned();
        };
        let (Ok(v), Ok(r)) = (volts.trim().parse::<f64>(), ohms.trim().parse::<f64>()) else {
            return format!(
                "A bias model is a voltage and a resistance; `{volts}` and `{ohms}` are not"
            );
        };
        match bench.bias_model(Bias { volts: v, ohms: r }) {
            Ok(()) => format!(
                "Bias model set: {v} V behind {r} Ω. It determines the converter's input while \
                 the wiper is detached."
            ),
            Err(why) => format!("No bias model was set: {why}"),
        }
    }

    /// `Request sample`: one request to the bound program, run until it waits again.
    fn request(&mut self) -> String {
        let Some(bench) = self.bench.as_mut() else {
            return "Open the bench circuit first.".to_owned();
        };
        match bench.request() {
            Ok(step) => {
                self.last = Some(step);
                format!("The program answered: {}", sample_line(&step))
            }
            Err(why) => format!("The request failed: {why}"),
        }
    }

    /// `Save checkpoint`: the CPU and the circuit, kept together.
    fn keep(&mut self) -> String {
        let Some(bench) = self.bench.as_ref() else {
            return "Open the bench circuit first.".to_owned();
        };
        self.checkpoint = Some((bench.checkpoint(), self.last));
        format!(
            "Saved a checkpoint of the CPU and the circuit at {} ns: knob at {}, {} instructions \
             retired, the pad at {:.3} V.",
            bench.mcu().ns(),
            percent(bench.position()),
            bench.mcu().retired(),
            bench.pad_volts()
        )
    }

    /// `Restore checkpoint`: the CPU and the circuit back together, and the timeline with them.
    fn restore(&mut self) -> String {
        let (Some(bench), Some((checkpoint, last))) =
            (self.bench.as_mut(), self.checkpoint.as_ref())
        else {
            return "Save a checkpoint of this bench first.".to_owned();
        };
        match bench.restore(checkpoint) {
            Ok(()) => {
                self.last = *last;
                format!(
                    "Restored the CPU and the circuit together to {} ns: knob at {}, {} \
                     instructions retired, the pad at {:.3} V.",
                    bench.mcu().ns(),
                    percent(bench.position()),
                    bench.mcu().retired(),
                    bench.pad_volts()
                )
            }
            Err(why) => format!("The checkpoint was not restored: {why}"),
        }
    }

    /// The latest `count` timeline entries, oldest first, one per line.
    fn timeline(&self, count: usize) -> String {
        let Some(bench) = self.bench.as_ref() else {
            return "none · open the bench circuit".to_owned();
        };
        let all = bench.timeline();
        if all.is_empty() {
            return "none yet".to_owned();
        }
        all[all.len().saturating_sub(count)..]
            .iter()
            .map(entry_line)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The circuit as it stands: knob, wiper and pad.
    fn circuit_line(&self) -> String {
        let Some(bench) = self.bench.as_ref() else {
            return "not open · press Open bench circuit".to_owned();
        };
        let wiper = match bench.solve() {
            Ok(Some(volts)) => converter_voltage(volts),
            Ok(None) => "undetermined".to_owned(),
            Err(why) => format!("unsolved: {why}"),
        };
        format!(
            "knob {} · wiper {wiper} · GPIO2 pad {:.3} V · {} instructions retired",
            percent(bench.position()),
            bench.pad_volts(),
            bench.mcu().retired()
        )
    }
}

fn level_word(level: Option<Level>) -> &'static str {
    match level {
        Some(Level::High) => "high",
        Some(Level::Low) => "low",
        None => "released",
    }
}

/// One timeline entry: device nanoseconds, then what happened and what did it.
fn entry_line(entry: &Entry) -> String {
    let what = match &entry.what {
        What::Input { position } => format!("input · knob to {}", percent(*position)),
        What::Wiper { attached, bias } => match (attached, bias) {
            (true, _) => "wiper attached to the converter".to_owned(),
            (false, None) => "wiper detached · the converter input is undetermined".to_owned(),
            (false, Some(bias)) => format!(
                "wiper detached · bias model {:.3} V behind {:.0} Ω",
                bias.volts, bias.ohms
            ),
        },
        What::Request => "request · the bench asks the program for a sample".to_owned(),
        What::Sampled {
            pc,
            instruction,
            volts,
        } => format!(
            "sampled · {instruction} at {pc:#010x} reads the converter at {}",
            volts.map_or("an undetermined input".to_owned(), converter_voltage)
        ),
        What::Conversion { register, counts } => match counts {
            Some(counts) => format!("conversion · {counts} counts"),
            None => format!("conversion · register {register:#x}, not a reading"),
        },
        What::Transmitted { pc, byte } => {
            format!("byte · {byte:02x} written to UART0 at {pc:#010x}")
        }
        What::Output {
            pc,
            instruction,
            level,
        } => format!(
            "output edge · {instruction} at {pc:#010x} drives GPIO2 {}",
            level_word(*level)
        ),
        What::Pad { volts, load_amps } => format!(
            "circuit response · pad {volts:.3} V, load {:.1} µA",
            load_amps * 1e6
        ),
    };
    format!("{} ns · {what}", entry.ns)
}

/// A fraction of travel from what the builder typed: `a/b` exactly, or a percentage.
fn travel_of(typed: &str) -> Option<f64> {
    let typed = typed.trim();
    if let Some((above, below)) = typed.split_once('/') {
        let (above, below) = (
            above.trim().parse::<f64>().ok()?,
            below.trim().parse::<f64>().ok()?,
        );
        return (below != 0.).then(|| above / below);
    }
    let percent = typed.trim_end_matches('%').trim().parse::<f64>().ok()?;
    Some(percent / 100.)
}

fn percent(position: f64) -> String {
    format!("{:.2} % of travel", position * 100.)
}

/// A pull-down can solve to IEEE negative zero. Ground is 0 V on the
/// circuit, the timeline and the sample. Keep the raw value for the ADC.
fn converter_voltage(volts: f64) -> String {
    let volts = if volts == 0. { 0. } else { volts };
    format!("{volts:.4} V")
}

/// One answer of the program, as the panel shows it.
fn sample_line(step: &Step) -> String {
    let volts = step
        .volts
        .map_or("undetermined".to_owned(), converter_voltage);
    let counts = match step.reading {
        Reading::Counts(counts) => format!("{counts} counts"),
        Reading::Unavailable => "reading unavailable".to_owned(),
    };
    let bytes = step.bytes.map_or("no bytes".to_owned(), |b| {
        format!("bytes {:02x} {:02x} {:02x} {:02x}", b[0], b[1], b[2], b[3])
    });
    let sequence = step
        .sequence()
        .map_or(String::new(), |s| format!("sequence {s} · "));
    let output = match step.output {
        Level::High => "high",
        Level::Low => "low",
    };
    format!(
        "{sequence}{volts} · {counts} · {bytes} · output {output} in the GPIO2 register · pad \
         {:.4} V into its {} kΩ modeled load, {:.2} µA",
        step.pad_volts,
        counter::LOAD_OHMS / 1000.,
        step.load_amps * 1e6
    )
}

/// Two views of one session operate one simulated CPU. A second project
/// cannot read its sample, restore its checkpoint or run its bound image.
pub(in crate::driver::ailuros_project) struct Knob {
    run: RefCell<Run>,
    seen: Signal<u64>,
}

impl Knob {
    pub(in crate::driver::ailuros_project) fn new(w: &mut World) -> Rc<Self> {
        Rc::new(Self {
            run: RefCell::default(),
            seen: w.signal(0),
        })
    }
}

fn knob(w: &mut World, view: &Castle) -> Rc<Knob> {
    match view.shared(w) {
        Some(shared) => shared.knob.clone(),
        None => view.standalone_knob.clone(),
    }
}

/// The bench controls and answers, mounted with the firmware controls.
pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Bench firmware (simulation)");
    // Bumped by every action, so the answers below read the bench again.
    let bump = |w: &mut World, v: &Castle| {
        let seen = knob(w, v).seen;
        let next = w.peek(seen).unwrap_or_default().wrapping_add(1);
        w.set(seen, next);
    };
    let row = look::wrap_row(w, section);
    caption(w, row, "Program (project path; empty: the bench program)");
    let program = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(220.)),
        "Program (project path; empty: the bench program)",
        "",
        256,
    );
    {
        let v = view.clone();
        look::button(w, row, "Open bench circuit", move |w| {
            let path = look::field_text(w, program);
            let said = if path.is_empty() {
                knob(w, &v).run.borrow_mut().open(None)
            } else {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open or start a project to bind one of its images.");
                };
                let session = shared.session.borrow();
                match session.require_current(&path) {
                    Ok(file) => knob(w, &v).run.borrow_mut().open(Some((&path, &file.bytes))),
                    Err(_) if !session.sources().contains_key(&path) => {
                        format!("The project holds no {path}; nothing was bound.")
                    }
                    Err(why) => format!("Nothing was bound: {why}"),
                }
            };
            bump(w, &v);
            v.say(w, said);
        });
    }
    caption(w, row, "Knob travel (% or 1/3)");
    let travel = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(80.)),
        "Knob travel (% or 1/3)",
        "50",
        16,
    );
    {
        let v = view.clone();
        look::button(w, row, "Turn knob", move |w| {
            let given = look::field_text(w, travel);
            let said = knob(w, &v).run.borrow_mut().turn(&given);
            bump(w, &v);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Request sample", move |w| {
            let said = knob(w, &v).run.borrow_mut().request();
            bump(w, &v);
            v.say(w, said);
        });
    }
    let row = look::wrap_row(w, section);
    let wiper: [(&'static str, fn(&mut Run) -> String); 2] =
        [("Detach wiper", Run::detach), ("Attach wiper", Run::attach)];
    for (label, act) in wiper {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let said = act(&mut knob(w, &v).run.borrow_mut());
            bump(w, &v);
            v.say(w, said);
        });
    }
    caption(w, row, "Bias (V)");
    let bias_volts = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(60.)),
        "Bias (V)",
        "0",
        16,
    );
    caption(w, row, "Bias (Ω)");
    let bias_ohms = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(80.)),
        "Bias (Ω)",
        "100000",
        16,
    );
    {
        let v = view.clone();
        look::button(w, row, "Set bias model", move |w| {
            let volts = look::field_text(w, bias_volts);
            let ohms = look::field_text(w, bias_ohms);
            let said = knob(w, &v).run.borrow_mut().bias(&volts, &ohms);
            bump(w, &v);
            v.say(w, said);
        });
    }
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Save checkpoint", move |w| {
            let said = knob(w, &v).run.borrow_mut().keep();
            bump(w, &v);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Restore checkpoint", move |w| {
            let said = knob(w, &v).run.borrow_mut().restore();
            bump(w, &v);
            v.say(w, said);
        });
    }
    let v = view.clone();
    look::status(w, section, "Bench circuit", move |w| {
        let bench = knob(w, &v);
        let _ = w.get(bench.seen);
        Arc::from(bench.run.borrow().circuit_line())
    });
    let v = view.clone();
    look::status(w, section, "Last sample", move |w| {
        let bench = knob(w, &v);
        let _ = w.get(bench.seen);
        Arc::from(match bench.run.borrow().last.as_ref() {
            Some(step) => sample_line(step),
            None => "none yet · press Request sample".to_owned(),
        })
    });
    let timeline_name = format!(
        "Timeline (device ns, one instruction = {} ns Laboratory quantum)",
        counter::QUANTUM_NS
    );
    let v = view.clone();
    look::status(w, section, &timeline_name, move |w| {
        let bench = knob(w, &v);
        let _ = w.get(bench.seen);
        Arc::from(bench.run.borrow().timeline(24))
    });
    for label in counter::LABELS {
        look::paragraph(w, section, look::SMALL, look::MUTED, label);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The builder's route: open the bench, turn the knob, request a sample. The expected counts
    /// are the hand calculation `round(3.3 V × travel × 4095 / 3.3)`, the bytes the plan's
    /// little-endian sequence and counts, and the output is high from 2048 counts on.
    #[test]
    fn bench_firmware_samples_on_request_and_drives_the_output_from_2048_counts() {
        let mut run = Run::default();
        assert_eq!(run.request(), "Open the bench circuit first.");
        assert_eq!(run.turn("25"), "Open the bench circuit first.");
        let opened = run.open(None);
        assert!(opened.contains("Bound bench_firmware (RV32I)"), "{opened}");
        assert!(run.circuit_line().contains("knob 50.00 %"), "{}", run.circuit_line());

        // A quarter of travel: 0.825 V, 1023.75 → 1024 counts, low.
        assert!(run.turn("25").starts_with("Turned the knob"));
        run.request();
        let first = run.last.unwrap();
        assert!((first.volts.unwrap() - 0.825).abs() < 1e-6);
        assert_eq!(first.reading, Reading::Counts(1024));
        assert_eq!(first.bytes, Some([0x01, 0x00, 0x00, 0x04]));
        assert_eq!(first.output, Level::Low);
        assert!(first.pad_volts < 0.01);

        // Three quarters: 2.475 V, 3071.25 → 3071 = 0x0BFF counts, high.
        run.turn("75 %");
        run.request();
        let second = run.last.unwrap();
        assert_eq!(second.reading, Reading::Counts(3071));
        assert_eq!(second.bytes, Some([0x02, 0x00, 0xff, 0x0b]));
        assert_eq!(second.output, Level::High);
        assert!(second.pad_volts >= counter::HIGH_VOLTS);
        assert!(sample_line(&second).contains("sequence 2 · "));
        assert!(sample_line(&second).contains("output high"));

        // Either side of the threshold: 1.65066 V → 2048 counts is high, 1.64934 V → 2047 is low.
        run.turn("50.02");
        run.request();
        let at = run.last.unwrap();
        assert_eq!((at.reading, at.output), (Reading::Counts(2048), Level::High));
        run.turn("49.98");
        run.request();
        let below = run.last.unwrap();
        assert_eq!((below.reading, below.output), (Reading::Counts(2047), Level::Low));
        assert_eq!(below.sequence(), Some(4));

        // The track's travel is refused at its ends, never clamped; text is not a position.
        assert!(run.turn("100").starts_with("The knob did not move"));
        assert!(run.turn("half").contains("is not a percentage"));
        assert!(run.turn("1/0").contains("is not a percentage"));
        assert!(run.circuit_line().contains("knob 49.98 %"), "{}", run.circuit_line());
    }

    /// The builder's route through the timeline and a checkpoint. After a knob movement and a
    /// request the timeline reads, in order: the input event, the request, the sampling
    /// instruction with its voltage, the conversion, four bytes, the output edge with its
    /// instruction and the circuit's response, in device nanoseconds that never go back.
    /// Restoring puts the CPU and the circuit back together: the pad is low again, the program's
    /// own sequence counter is where it was, and the timeline returns to the checkpoint.
    #[test]
    fn bench_firmware_timeline_and_checkpoint_restore_the_cpu_and_circuit_together() {
        let mut run = Run::default();
        assert_eq!(run.keep(), "Open the bench circuit first.");
        run.open(None);
        assert_eq!(run.restore(), "Save a checkpoint of this bench first.");
        run.turn("25");
        run.request();
        assert!(run.keep().starts_with("Saved a checkpoint"));
        let (kept_ns, kept_retired, kept_entries) = {
            let bench = run.bench.as_ref().unwrap();
            (bench.mcu().ns(), bench.mcu().retired(), bench.timeline().len())
        };

        run.turn("75");
        run.request();
        let high = run.last.unwrap();
        assert_eq!((high.reading, high.output), (Reading::Counts(3071), Level::High));
        let bench = run.bench.as_ref().unwrap();
        let entries = bench.timeline();
        assert!(entries.windows(2).all(|pair| pair[0].ns <= pair[1].ns));
        let since = entries
            .iter()
            .rposition(|e| matches!(e.what, What::Input { .. }))
            .unwrap();
        let shown = run.timeline(entries.len() - since);
        let kinds: Vec<&str> = shown
            .lines()
            .map(|line| line.split(" · ").nth(1).unwrap_or(""))
            .collect();
        assert_eq!(
            kinds,
            [
                "input",
                "request",
                "sampled",
                "conversion",
                "byte",
                "byte",
                "byte",
                "byte",
                "output edge",
                "circuit response"
            ],
            "{shown}"
        );
        assert!(shown.contains("knob to 75.00 %"), "{shown}");
        assert!(shown.contains("sampled · lw at 0x"), "{shown}");
        assert!(shown.contains("2.4750 V"), "{shown}");
        assert!(shown.contains("conversion · 3071 counts"), "{shown}");
        assert!(shown.contains("byte · ff written to UART0"), "{shown}");
        assert!(shown.contains("drives GPIO2 high"), "{shown}");
        // The quantum is the labelled 25 ns: device time is retired instructions × 25 ns.
        assert_eq!(counter::QUANTUM_NS, 25);
        assert_eq!(bench.mcu().ns(), bench.mcu().retired() * counter::QUANTUM_NS);

        assert!(run.restore().starts_with("Restored the CPU and the circuit together"));
        let bench = run.bench.as_ref().unwrap();
        assert_eq!(
            (bench.mcu().ns(), bench.mcu().retired(), bench.timeline().len()),
            (kept_ns, kept_retired, kept_entries)
        );
        assert!(bench.pad_volts() < 0.01, "the circuit is back low with the CPU");
        assert!((bench.position() - 0.25).abs() < 1e-12);
        assert_eq!(run.last.unwrap().sequence(), Some(1));
        // The program continues from the checkpoint: its next sample is sequence 2 again, at the
        // restored quarter travel (1024 counts), and the output stays low.
        run.request();
        let again = run.last.unwrap();
        assert_eq!(again.bytes, Some([0x02, 0x00, 0x00, 0x04]));
        assert_eq!(again.output, Level::Low);
    }

    /// Ailuros 14, one third and two thirds of travel, on the builder's route (`Turn knob` typed
    /// `1/3` then `2/3`, `Request sample` each time). Independent answers by hand: the wiper gives
    /// 3.3 × 1/3 = 1.1 V and 3.3 × 2/3 = 2.2 V; round(1.1 × 4095 / 3.3) = 1365 = 0x0555 and
    /// round(2.2 × 4095 / 3.3) = 2730 = 0x0AAA, so sequences 1 and 2 send 01 00 55 05 and
    /// 02 00 AA 0A. The register is low then high. Probed at the pad, separately from the register:
    /// low is the 20 Ω stage to ground, 0 V and no load current; high is 3.3 V through 20 Ω into
    /// the 100 kΩ load, 3.3 × 100000 / 100020 V and 3.3 / 100020 A in the load.
    #[test]
    fn bench_firmware_one_third_and_two_thirds_travel_probe_the_register_pad_and_load() {
        let mut run = Run::default();
        run.open(None);
        assert!(run.turn("1/3").starts_with("Turned the knob to 33.33 %"));
        run.request();
        let low = run.last.unwrap();
        assert!((low.volts.unwrap() - 1.1).abs() < 1e-9, "{:?}", low.volts);
        assert_eq!(low.reading, Reading::Counts(1365));
        assert_eq!(low.bytes, Some([0x01, 0x00, 0x55, 0x05]));
        assert_eq!(low.output, Level::Low);
        assert!(low.pad_volts.abs() < 1e-6, "pad {}", low.pad_volts);
        assert!(low.load_amps.abs() < 1e-11, "load {}", low.load_amps);
        let said = sample_line(&low);
        assert!(said.contains("bytes 01 00 55 05"), "{said}");
        assert!(said.contains("output low in the GPIO2 register"), "{said}");

        assert!(run.turn("2/3").starts_with("Turned the knob to 66.67 %"));
        run.request();
        let high = run.last.unwrap();
        assert!((high.volts.unwrap() - 2.2).abs() < 1e-9, "{:?}", high.volts);
        assert_eq!(high.reading, Reading::Counts(2730));
        assert_eq!(high.bytes, Some([0x02, 0x00, 0xaa, 0x0a]));
        assert_eq!(high.output, Level::High);
        let pad = 3.3 * 100_000. / 100_020.;
        assert!((high.pad_volts - pad).abs() < 1e-6, "pad {}", high.pad_volts);
        assert!(
            (high.load_amps - 3.3 / 100_020.).abs() < 1e-11,
            "load {}",
            high.load_amps
        );
        let said = sample_line(&high);
        assert!(said.contains("sequence 2 · 2.2000 V · 2730 counts"), "{said}");
        assert!(said.contains("bytes 02 00 aa 0a"), "{said}");
        assert!(
            said.contains("output high in the GPIO2 register · pad 3.2993 V into its 100 kΩ"),
            "{said}"
        );
        assert!(said.contains("32.99 µA"), "{said}");

        // The edge itself, low then high, with the instruction that made it and the pad's answer.
        let timeline = run.timeline(usize::MAX);
        let edges: Vec<&str> = timeline
            .lines()
            .filter(|line| line.contains("output edge") || line.contains("circuit response"))
            .map(|line| line.split(" ns · ").nth(1).unwrap_or(""))
            .collect();
        assert_eq!(edges.len(), 4, "{edges:?}");
        assert!(edges[0].ends_with("drives GPIO2 low"), "{edges:?}");
        assert!(edges[1].starts_with("circuit response · pad 0.000 V"), "{edges:?}");
        assert!(edges[2].ends_with("drives GPIO2 high"), "{edges:?}");
        assert!(
            edges[3].starts_with("circuit response · pad 3.299 V, load 33.0 µA"),
            "{edges:?}"
        );
    }

    /// Ailuros 14, detach the wiper, on the builder's route. Detached with no bias model, a
    /// request reads unavailable: no voltage, no counts, no bytes. A 100 kΩ pull-down to 0 V
    /// determines it: 0 V, 0 counts, bytes 01 00 00 00 (the program's first sequence, since the
    /// unavailable reading sent nothing). Attaching again at one third of travel reads 1365 counts
    /// as sequence 2. A zero-ohm bias and text are refused. A project image that loads a register
    /// at 0x60040000, the C3's own converter, is refused with that address before anything opens,
    /// and the bench open before it stays as it was. The panel states what the run is not.
    #[test]
    fn bench_firmware_detached_wiper_is_unavailable_and_an_unsupported_access_names_its_address() {
        let mut run = Run::default();
        assert_eq!(run.detach(), "Open the bench circuit first.");
        run.open(None);
        assert!(run.detach().contains("undetermined"));
        run.request();
        let open = run.last.unwrap();
        assert_eq!(
            (open.volts, open.reading, open.bytes),
            (None, Reading::Unavailable, None)
        );
        let said = sample_line(&open);
        assert!(said.contains("undetermined · reading unavailable · no bytes"), "{said}");
        assert!(run.circuit_line().contains("wiper undetermined"), "{}", run.circuit_line());

        assert!(run.bias("0", "0").starts_with("No bias model was set"));
        assert!(run.bias("low", "1k").contains("are not"));
        assert!(run.bias("0", "100000").starts_with("Bias model set"));
        run.request();
        let biased = run.last.unwrap();
        assert!(biased.volts.unwrap().abs() < 1e-12);
        assert_eq!(biased.reading, Reading::Counts(0));
        assert_eq!(biased.bytes, Some([0x01, 0x00, 0x00, 0x00]));

        assert!(run.attach().starts_with("Attached the wiper"));
        run.turn("1/3");
        run.request();
        let attached = run.last.unwrap();
        assert_eq!(attached.reading, Reading::Counts(1365));
        assert_eq!(attached.bytes, Some([0x02, 0x00, 0x55, 0x05]));

        // lui x1, 0x60040 ; wfi ; lw x2, 0(x1), over the start of the bench program's text.
        let mut image = counter::ELF.to_vec();
        image[0x1000..0x100c].copy_from_slice(
            &[0x6004_00b7_u32, 0x1050_0073, 0x0000_a103]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<u8>>(),
        );
        let refused = run.open(Some(("firmware/head/build/head.elf", image.as_slice())));
        assert_eq!(
            refused,
            "firmware/head/build/head.elf was not bound: unsupported peripheral access at \
             0x60040000"
        );
        assert_eq!(run.last.unwrap().sequence(), Some(2), "the open bench is untouched");
        assert!(
            counter::LABELS
                .iter()
                .any(|l| l.contains("no installation, physical output, board calibration or C3"))
        );
    }
}
