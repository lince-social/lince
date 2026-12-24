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

#[derive(Default)]
struct Run {
    bench: Option<Bench>,
    last: Option<Step>,
    checkpoint: Option<(Checkpoint, Option<Step>)>,
}

impl Run {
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

    fn attach(&mut self) -> String {
        let Some(bench) = self.bench.as_mut() else {
            return "Open the bench circuit first.".to_owned();
        };
        bench.attach_wiper();
        "Attached the wiper to the converter; the bias model no longer applies.".to_owned()
    }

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

fn converter_voltage(volts: f64) -> String {
    let volts = if volts == 0. { 0. } else { volts };
    format!("{volts:.4} V")
}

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

pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Bench firmware (simulation)");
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

    #[test]
    fn bench_firmware_samples_on_request_and_drives_the_output_from_2048_counts() {
        let mut run = Run::default();
        assert_eq!(run.request(), "Open the bench circuit first.");
        assert_eq!(run.turn("25"), "Open the bench circuit first.");
        let opened = run.open(None);
        assert!(opened.contains("Bound bench_firmware (RV32I)"), "{opened}");
        assert!(run.circuit_line().contains("knob 50.00 %"), "{}", run.circuit_line());

        assert!(run.turn("25").starts_with("Turned the knob"));
        run.request();
        let first = run.last.unwrap();
        assert!((first.volts.unwrap() - 0.825).abs() < 1e-6);
        assert_eq!(first.reading, Reading::Counts(1024));
        assert_eq!(first.bytes, Some([0x01, 0x00, 0x00, 0x04]));
        assert_eq!(first.output, Level::Low);
        assert!(first.pad_volts < 0.01);

        run.turn("75 %");
        run.request();
        let second = run.last.unwrap();
        assert_eq!(second.reading, Reading::Counts(3071));
        assert_eq!(second.bytes, Some([0x02, 0x00, 0xff, 0x0b]));
        assert_eq!(second.output, Level::High);
        assert!(second.pad_volts >= counter::HIGH_VOLTS);
        assert!(sample_line(&second).contains("sequence 2 · "));
        assert!(sample_line(&second).contains("output high"));

        run.turn("50.02");
        run.request();
        let at = run.last.unwrap();
        assert_eq!((at.reading, at.output), (Reading::Counts(2048), Level::High));
        run.turn("49.98");
        run.request();
        let below = run.last.unwrap();
        assert_eq!((below.reading, below.output), (Reading::Counts(2047), Level::Low));
        assert_eq!(below.sequence(), Some(4));

        assert!(run.turn("100").starts_with("The knob did not move"));
        assert!(run.turn("half").contains("is not a percentage"));
        assert!(run.turn("1/0").contains("is not a percentage"));
        assert!(run.circuit_line().contains("knob 49.98 %"), "{}", run.circuit_line());
    }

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
        run.request();
        let again = run.last.unwrap();
        assert_eq!(again.bytes, Some([0x02, 0x00, 0x00, 0x04]));
        assert_eq!(again.output, Level::Low);
    }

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
