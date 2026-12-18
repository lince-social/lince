//! **Bench firmware**: turn a virtual knob and watch Rust respond (`bench_firmware`,
//! `institute/trails/ailuros/14-firmware.lingua`, the first checkbox of "Turn a virtual knob").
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
//! **It samples on request.** `Turn knob` moves the wiper to a fraction of travel the track admits;
//! `Request sample` asks the program for one sample. It reads the converter, calls `sample` and
//! sets GPIO2 high for counts of at least 2048; the panel shows the voltage, the counts, the four
//! bytes, the output level, and the pad and its load as the circuit answers.
//!
//! Everything here is a simulation; the labels the emulator states say what it is not.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros::project::counter::{self, Bench, Level, Reading, Step};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::super::{Castle, caption, group};

/// The bench of this window, apart from any project, and its last answer.
#[derive(Default)]
struct Run {
    bench: Option<Bench>,
    last: Option<Step>,
}

impl Run {
    /// `Open bench circuit`: a fresh circuit with the bench program bound, or why not.
    fn open(&mut self) -> String {
        let bound = match counter::bindable(counter::ELF) {
            Ok(bound) => bound,
            Err(why) => return format!("The bench program was not bound: {why}"),
        };
        match Bench::new() {
            Ok(bench) => {
                let at = bench.position();
                self.bench = Some(bench);
                self.last = None;
                format!(
                    "Opened a separate simulated circuit: {} V across the {} kΩ track, its ideal \
                     unloaded wiper on the Laboratory converter. Bound bench_firmware (RV32I): \
                     {bound}. The knob is at {}.",
                    counter::SUPPLY_VOLTS,
                    counter::TRACK_OHMS / 1000.,
                    percent(at)
                )
            }
            Err(why) => format!("The bench circuit did not open: {why}"),
        }
    }

    /// `Turn knob` to `travel`, a percentage of the track's travel.
    fn turn(&mut self, travel: &str) -> String {
        let Some(bench) = self.bench.as_mut() else {
            return "Open the bench circuit first.".to_owned();
        };
        let Ok(percent_given) = travel.trim().trim_end_matches('%').trim().parse::<f64>() else {
            return format!("`{travel}` is not a percentage of travel");
        };
        let position = percent_given / 100.;
        match bench.turn(position) {
            Ok(()) => format!(
                "Turned the knob to {}. Request a sample to see the program answer.",
                percent(position)
            ),
            Err(why) => format!("The knob did not move: {why}"),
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

    /// The circuit as it stands: knob, wiper and pad.
    fn circuit_line(&self) -> String {
        let Some(bench) = self.bench.as_ref() else {
            return "not open · press Open bench circuit".to_owned();
        };
        let wiper = match bench.solve() {
            Ok(Some(volts)) => format!("{volts:.4} V"),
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

fn percent(position: f64) -> String {
    format!("{:.2} % of travel", position * 100.)
}

/// One answer of the program, as the panel shows it.
fn sample_line(step: &Step) -> String {
    let volts = step
        .volts
        .map_or("undetermined".to_owned(), |v| format!("{v:.4} V"));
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
        "{sequence}{volts} · {counts} · {bytes} · output {output} · pad {:.3} V, load {:.1} µA",
        step.pad_volts,
        step.load_amps * 1e6
    )
}

/// The window's bench, a World extension.
#[derive(Default)]
struct Knob {
    run: RefCell<Run>,
}

fn knob(w: &mut World) -> Rc<Knob> {
    if let Some(found) = w.ext::<Knob>() {
        return found;
    }
    let made = Rc::new(Knob::default());
    w.set_ext(made.clone());
    made
}

/// The bench controls and answers, mounted with the firmware controls.
pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Bench firmware (simulation)");
    // Bumped by every action, so the answers below read the bench again.
    let seen: Signal<u64> = w.signal(0);
    let bump = move |w: &mut World| {
        let next = w.get(seen) + 1;
        w.set(seen, next);
    };
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Open bench circuit", move |w| {
            let said = knob(w).run.borrow_mut().open();
            bump(w);
            v.say(w, said);
        });
    }
    caption(w, row, "Knob travel (%)");
    let travel = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(80.)),
        "Knob travel (%)",
        "50",
        16,
    );
    {
        let v = view.clone();
        look::button(w, row, "Turn knob", move |w| {
            let given = look::field_text(w, travel);
            let said = knob(w).run.borrow_mut().turn(&given);
            bump(w);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Request sample", move |w| {
            let said = knob(w).run.borrow_mut().request();
            bump(w);
            v.say(w, said);
        });
    }
    look::status(w, section, "Bench circuit", move |w| {
        let _ = w.get(seen);
        Arc::from(knob(w).run.borrow().circuit_line())
    });
    look::status(w, section, "Last sample", move |w| {
        let _ = w.get(seen);
        Arc::from(match knob(w).run.borrow().last.as_ref() {
            Some(step) => sample_line(step),
            None => "none yet · press Request sample".to_owned(),
        })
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
        let opened = run.open();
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
        assert!(run.circuit_line().contains("knob 49.98 %"), "{}", run.circuit_line());
    }
}
