//! Per-placement replay checkpoints. No image bytes, ROM paths or guest
//! console contents enter the journal or a provider request.
use super::{Arc, NodeIdx, Rc, RefCell, RtExt, Text, World, look};
use lince_laboratory::esp32s3::{self, Observation, Schedule, Slice};
use lince_worker::Cancel;

#[derive(Default)]
struct Sessions {
    current: [Option<Schedule>; 2],
    saved: [Option<Schedule>; 2],
    running: Option<Arc<Cancel>>,
}

fn report(plan: &Schedule, sample: &Observation) -> Text {
    use std::fmt::Write;
    let mut message = format!(
        "ESP32-S3 #{} · slice {} · {} · {} instructions · {} cycles at {} Hz · {} interrupts · {} resets\nPC {:08x?} · serial buffer {} B · GPIO edges {} · dropped {}\nROM {} · original flash {}\nSRAM {} · current flash {}",
        plan.device,
        plan.steps.len(),
        sample.stop,
        sample.retired,
        sample.cycles,
        sample.clock_hz,
        sample.interrupts,
        sample.resets,
        sample.pc,
        sample.serial_bytes,
        sample.edges.len(),
        sample.dropped,
        plan.rom,
        plan.flash,
        sample.ram_hash,
        sample.flash_hash
    );
    for (i, regs) in sample.registers.iter().enumerate() {
        let _ = write!(message, "\nCore {i} A0–A15 {regs:08x?}");
    }
    for &(cycle, pin, level) in sample.edges.iter().rev().take(8).rev() {
        let ns = u128::from(cycle) * 1_000_000_000 / u128::from(sample.clock_hz);
        let tick = ns.div_ceil(25) * 25;
        let _ = write!(
            message,
            "\nGPIO {pin} = {} · cycle {cycle} · {ns} ns → {tick} ns circuit boundary",
            u8::from(level)
        );
    }
    message.into()
}

pub(super) fn controls(w: &mut World, p: NodeIdx) {
    let open = w.signal(false);
    let sessions = Rc::new(RefCell::new(Sessions::default()));
    let stop = sessions.clone();
    w.on_cleanup(move |_| {
        if let Some(c) = stop.borrow_mut().running.take() {
            c.cancel();
        }
    });
    let status=w.signal(Text::from("Power-cycle pins the two file revisions. Resume replays the saved inputs and checks each checkpoint."));
    look::button(w, p, "ESP32-S3 · show or hide Xtensa devices", move |w| {
        let v = w.get(open);
        w.set(open, !v);
    });
    look::keyed(
        w,
        p,
        move |w| w.get(open).then_some(()).into_iter().collect(),
        move |w, parent, _| {
            let body = look::column(w, parent, 4.);
            look::paragraph(
                w,
                body,
                look::SMALL,
                look::INK,
                "Optional lince-mcu-esp32s3 · dual LX7 · offline · 8 MiB flash and 2 MiB PSRAM. Use a local S3 mask ROM and merged image. Times are emulator cycles. A single scheduler step can advance both cores.",
            );
            let rom = look::field(w, body, "ESP32-S3 mask ROM ELF", "", 4096);
            let flash = look::field(w, body, "Merged S3 flash at offset 0", "", 4096);
            let row = look::wrap_row(w, body);
            let slot = look::field(w, row, "Device 1 or 2", "1", 1);
            let cycles = look::field(w, row, "Cycle budget", "2400000", 9);
            let adc = look::field(w, row, "GPIO1 ADC raw", "2048", 4);
            let pin = look::field(w, row, "GPIO3 input", "0", 1);
            let bp = look::field(w, row, "Optional PC hex", "", 10);
            let bar = look::wrap_row(w, body);
            for action in [
                "Power-cycle S3",
                "Resume S3",
                "Step S3",
                "Reset S3",
                "Snapshot S3",
                "Restore S3 and run",
                "Cancel S3",
            ] {
                let state = sessions.clone();
                look::button(w, bar, action, move |w| {
                    if action == "Cancel S3" {
                        if let Some(c) = &state.borrow().running {
                            c.cancel();
                        }
                        return;
                    }
                    if state.borrow().running.is_some() {
                        w.set(status, "Wait for the current S3 slice or cancel it.".into());
                        return;
                    }
                    let device = match look::field_text(w, slot).as_str() {
                        "1" => 1u8,
                        "2" => 2,
                        _ => {
                            w.set(status, "Choose device 1 or 2".into());
                            return;
                        }
                    };
                    let i = usize::from(device - 1);
                    if action == "Snapshot S3" {
                        let mut s = state.borrow_mut();
                        if let Some(check) = s.current[i].clone() {
                            s.saved[i] = Some(check);
                            w.set(
                                status,
                                format!("S3 #{device} checkpoint retained for this session.")
                                    .into(),
                            );
                        } else {
                            w.set(status, "Power-cycle before saving.".into());
                        }
                        return;
                    }
                    let prior = match action {
                        "Power-cycle S3" => None,
                        "Restore S3 and run" => state.borrow().saved[i].clone(),
                        _ => state.borrow().current[i].clone(),
                    };
                    if prior.is_none() && action != "Power-cycle S3" {
                        w.set(
                            status,
                            "No matching S3 checkpoint. Power-cycle first.".into(),
                        );
                        return;
                    }
                    let args = (|| -> Result<_, String> {
                        let breakpoint = look::field_text(w, bp);
                        let single = action == "Step S3";
                        Ok(Slice {
                            cycles: if single {
                                1
                            } else {
                                look::field_text(w, cycles)
                                    .parse()
                                    .map_err(|_| "Use a whole cycle count.")?
                            },
                            adc1: look::field_text(w, adc)
                                .parse()
                                .map_err(|_| "Use an ADC code from 0 to 4095.")?,
                            gpio3: match look::field_text(w, pin).as_str() {
                                "0" => false,
                                "1" => true,
                                _ => return Err("GPIO3 takes 0 or 1.".into()),
                            },
                            reset: action == "Reset S3",
                            single,
                            breakpoint: if breakpoint.is_empty() || single {
                                None
                            } else {
                                Some(
                                    u32::from_str_radix(breakpoint.trim_start_matches("0x"), 16)
                                        .map_err(|_| "Invalid PC.")?,
                                )
                            },
                        })
                    })();
                    let slice = match args {
                        Ok(v) => v,
                        Err(e) => {
                            w.set(status, e.into());
                            return;
                        }
                    };
                    let rom = crate::place_form::path(&look::field_text(w, rom));
                    let flash = crate::place_form::path(&look::field_text(w, flash));
                    let cancel = match Cancel::new() {
                        Ok(v) => Arc::new(v),
                        Err(e) => {
                            w.set(status, e.to_string().into());
                            return;
                        }
                    };
                    state.borrow_mut().running = Some(cancel.clone());
                    let landing = state.clone();
                    w.set(status, "Running the confined S3 worker…".into());
                    crate::study_waiter::wait(
                        w,
                        move || esp32s3::advance(&rom, &flash, device, prior, slice, &cancel),
                        move |w, result| {
                            let Some(stop) = landing.borrow_mut().running.take() else {
                                return;
                            };
                            if w.peek(status).is_none() {
                                return;
                            }
                            if stop.is_cancelled() {
                                w.set(status, "Cancelled. Previous S3 checkpoint retained.".into());
                                return;
                            }
                            match result {
                                Err(e) => w.set(status, e.into()),
                                Ok((plan, sample)) => {
                                    let text = report(&plan, &sample);
                                    landing.borrow_mut().current[i] = Some(plan);
                                    w.set(status, text);
                                }
                            }
                        },
                    );
                });
            }
            look::status(w, body, "ESP32-S3 results", move |w| w.get(status));
            body
        },
    );
}
