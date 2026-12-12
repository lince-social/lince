use super::instrument::{Instrument, Task};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const PANEL: Instrument = Instrument {
    title: TITLE,
    caption: CAPTION,
    initial: INITIAL,
    actions: &ACTIONS,
    done: DONE,
    task: Task::Calculate(run),
};

const TITLE: &str = "Capture spectrum";
const CAPTION: &str = "Sample period ns, sample count, tone Hz, amplitude V";
const INITIAL: &str = "125000 1024 500 0.75";
const ACTIONS: [&str; 2] = ["Rectangular FFT", "Periodic Hann FFT"];
const DONE: &str = "Spectrum complete";
fn run(action: &str, input: &str, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    calculate(action, input, cancel, || cancel.load(Ordering::Relaxed))
}

pub(super) fn calculate(
    action: &str,
    input: &str,
    cancel: &AtomicBool,
    stop_transform: impl Fn() -> bool,
) -> Result<Vec<String>, String> {
    use lince_kernel::Stepping;
    use lince_network_instruments::{
        Bench as Scope, Probe, Setup, Trigger,
        spectrum::{self, Window},
    };
    use lince_network_solver::{Element, Model, groups};
    let args = input.split_whitespace().collect::<Vec<_>>();
    let [dt, n, tone, amp] = args.as_slice() else {
        return Err("Expected period, count, tone frequency and amplitude".into());
    };
    let dt = dt.parse::<u64>().map_err(|_| "Invalid period")?;
    let n = n.parse::<usize>().map_err(|_| "Invalid count")?;
    let tone = tone.parse::<f64>().map_err(|_| "Invalid tone")?;
    let amp = amp.parse::<f64>().map_err(|_| "Invalid amplitude")?;
    if !(1..=1_000_000_000).contains(&dt)
        || !(8..=65536).contains(&n)
        || !n.is_power_of_two()
        || !(0.0..=1e9).contains(&tone)
        || !(0.0..=1e3).contains(&amp)
    {
        return Err("Capture conditions outside supported bounds".into());
    }
    let source = Element {
        id: 1,
        a: 1,
        b: 0,
        model: Model::Voltage { volts: 0. },
    };
    let group = groups(185, 1, &[source], &[0])
        .map_err(|e| format!("{e:?}"))?
        .pop()
        .ok_or("Missing source group")?;
    let mut scope = Scope::new("tone", group);
    let probe = scope
        .attach(Probe::ideal("tone voltage", 1, 0))
        .map_err(|e| format!("{e:?}"))?;
    scope
        .arm(Setup {
            channels: vec![probe],
            source: probe,
            trigger: Trigger::Level {
                above: true,
                level: 0.,
            },
            period_ns: dt,
            pre: 0,
            post: n - 1,
            window_ns: dt,
        })
        .map_err(|e| format!("{e:?}"))?;
    for i in 0..n {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let t = i as u64 * dt;
        let volts = amp * (std::f64::consts::TAU * tone * (t as f64 / 1e9)).sin();
        scope
            .edit(1, Model::Voltage { volts })
            .map_err(|e| format!("{e:?}"))?;
        scope.advance_to(t);
        if let Some(e) = scope.fault() {
            return Err(format!("Capture failed: {e:?}"));
        }
    }
    let window = if action == "Rectangular FFT" {
        Window::Rectangular
    } else {
        Window::PeriodicHann
    };
    let out = spectrum::analyse(
        scope.capture().ok_or("Missing capture")?,
        probe,
        window,
        stop_transform,
    )?;
    let mut order = (0..out.amplitudes.len()).collect::<Vec<_>>();
    order.sort_by(|&a, &b| {
        out.amplitudes[b]
            .total_cmp(&out.amplitudes[a])
            .then(a.cmp(&b))
    });
    let mut rows = vec![format!(
        "spectrum-radix2/1 · tone voltage 1–0 · start {} ns · n={n} · Fs={} Hz · {:?}, coherent gain {:.5} · one-sided peak V",
        out.start_ns, out.rate, window, out.gain
    )];
    for &bin in order.iter().take(6) {
        rows.push(format!(
            "Bin {bin} · {:.6} Hz · {:.9} V peak",
            bin as f64 * out.rate / n as f64,
            out.amplitudes[bin]
        ))
    }
    if tone >= out.rate / 2. {
        rows.push("Tone reaches or exceeds Nyquist; inspect aliasing".into())
    }
    Ok(rows)
}
