use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
pub(super) struct Bench {
    input: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
    lines: Vec<String>,
}

pub(super) fn show(
    w: &mut World,
    body: NodeIdx,
    state: &Rc<RefCell<Bench>>,
    revision: Signal<u64>,
) {
    let bench = state.borrow();
    look::label(w, body, look::TITLE, look::INK, TITLE);
    let field = look::field(
        w,
        body,
        CAPTION,
        bench.input.as_deref().unwrap_or(INITIAL),
        65536,
    );
    if let Some(f) = w.fields.get_mut(&field) {
        f.field.multiline = true;
    }
    let row = look::wrap_row(w, body);
    for action in ACTIONS {
        let state = state.clone();
        look::button(w, row, action, move |w| {
            if state.borrow().cancel.is_some() {
                return;
            }
            let input = look::field_text(w, field);
            let cancel = Arc::new(AtomicBool::new(false));
            {
                let mut b = state.borrow_mut();
                b.input = Some(input.clone());
                b.cancel = Some(cancel.clone());
                b.lines = vec!["Running".into()];
            }
            let reply = state.clone();
            w.job(
                move || {
                    let start = std::time::Instant::now();
                    let result = run(action, &input, &cancel);
                    (result, start.elapsed(), cancel.load(Ordering::Relaxed))
                },
                move |w, (result, elapsed, stopped)| {
                    let mut b = reply.borrow_mut();
                    b.cancel = None;
                    b.lines = if stopped {
                        vec!["Cancelled".into()]
                    } else {
                        match result {
                            Ok(mut rows) => {
                                if let Some(path) =
                                    rows.iter().find_map(|s| s.strip_prefix("Experiment "))
                                {
                                    b.input = Some(format!("{path}\n"));
                                }
                                rows.insert(0, DONE.into());
                                rows.push(format!(
                                    "Elapsed {:.3} ms",
                                    elapsed.as_secs_f64() * 1000.
                                ));
                                rows
                            }
                            Err(e) => vec![e],
                        }
                    };
                    let n = w.get(revision);
                    w.set(revision, n + 1);
                },
            );
            let n = w.get(revision);
            w.set(revision, n + 1);
        });
    }
    if let Some(cancel) = bench.cancel.clone() {
        look::button(w, row, "Cancel", move |_| {
            cancel.store(true, Ordering::Relaxed)
        });
    }
    for line in &bench.lines {
        look::label(w, body, look::BODY, look::INK, line);
    }
}
const TITLE: &str = "Saved audio circuit";
const CAPTION: &str = "Input WAV path, output path, R Ω and C F on separate lines";
const INITIAL: &str = "reference\n\n1000\n0.000000030056146685";
const ACTIONS: [&str; 2] = ["Filter WAV", "Reopen input"];
const DONE: &str = "Audio conversion complete";
use lince_av::audio::circuit::{self, Filter};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
struct Experiment {
    method: String,
    source: String,
    rate: u32,
    ohms: f64,
    farads: f64,
    pcm: Vec<i16>,
}
fn load(input: &str) -> Result<Experiment, String> {
    let mut lines = input.lines();
    let source = lines.next().ok_or("Missing source")?.trim();
    let _output = lines.next();
    let r = lines
        .next()
        .ok_or("Missing resistance")?
        .trim()
        .parse::<f64>()
        .map_err(|_| "Invalid resistance")?;
    let c = lines
        .next()
        .ok_or("Missing capacitance")?
        .trim()
        .parse::<f64>()
        .map_err(|_| "Invalid capacitance")?;
    if !(r > 0. && c > 0.) || lines.any(|s| !s.trim().is_empty()) {
        return Err("Invalid RC conditions".into());
    }
    let (rate, pcm) = if source == "reference" {
        (48000, vec![16384, 0, 0, 0])
    } else {
        let reader = hound::WavReader::open(source).map_err(|e| e.to_string())?;
        let spec = reader.spec();
        if spec.channels != 1
            || spec.bits_per_sample != 16
            || spec.sample_format != hound::SampleFormat::Int
            || !(8000..=96000).contains(&spec.sample_rate)
            || reader.duration() == 0
            || reader.duration() > 10 * spec.sample_rate
        {
            return Err("Require mono signed PCM16 WAVE, 8–96 kHz, at most 10 seconds".into());
        }
        (
            spec.sample_rate,
            reader
                .into_samples::<i16>()
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?,
        )
    };
    Ok(Experiment {
        method: circuit::METHOD.into(),
        source: source.into(),
        rate,
        ohms: r,
        farads: c,
        pcm,
    })
}
fn run(action: &str, input: &str, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    circuit::preflight()?;
    let dest = input.lines().nth(1).unwrap_or("").trim();
    let e: Experiment = if action == "Reopen input" {
        let path = input
            .lines()
            .next()
            .ok_or("Enter saved experiment path")?
            .trim();
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(8_000_001).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        if bytes.len() > 8_000_000 {
            return Err("Experiment exceeds quota".into());
        }
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?
    } else {
        load(input)?
    };
    if e.method != circuit::METHOD
        || e.pcm.is_empty()
        || e.pcm.len() > 10 * e.rate as usize
        || e.ohms <= 0.
        || e.farads <= 0.
    {
        return Err("Unsupported experiment or duration".into());
    }
    let mut filter = Filter::new(e.rate, e.ohms * e.farads)?;
    let dir = if dest.is_empty() {
        std::env::temp_dir()
    } else {
        Path::new(dest)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .into()
    };
    let mut output = tempfile::Builder::new()
        .suffix(".wav")
        .tempfile_in(&dir)
        .map_err(|e| e.to_string())?;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: e.rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer =
        hound::WavWriter::new(output.as_file_mut(), spec).map_err(|e| e.to_string())?;
    let mut first = Vec::new();
    for block in e.pcm.chunks(1024) {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let x = block
            .iter()
            .map(|v| f64::from(*v) / 32768.)
            .collect::<Vec<_>>();
        let mut y = vec![0.; x.len()];
        filter.block(&x, &mut y)?;
        for v in y {
            let pcm = (v * 32768.).round().clamp(-32768., 32767.) as i16;
            writer.write_sample(pcm).map_err(|e| e.to_string())?;
            if first.len() < 4 {
                first.push(pcm)
            }
        }
    }
    writer.finalize().map_err(|e| e.to_string())?;
    let mut manifest = tempfile::Builder::new()
        .suffix(".rc.json")
        .tempfile_in(&dir)
        .map_err(|e| e.to_string())?;
    serde_json::to_writer(manifest.as_file_mut(), &e).map_err(|e| e.to_string())?;
    manifest.flush().map_err(|e| e.to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    let file: PathBuf = if dest.is_empty() {
        output.keep().map_err(|e| e.to_string())?.1
    } else {
        output.persist_noclobber(dest).map_err(|e| e.to_string())?;
        dest.into()
    };
    let (_, record) = manifest.keep().map_err(|e| e.to_string())?;
    Ok(vec![
        format!(
            "{} · {} Hz · {} mono samples · source {} · end-of-hold timing",
            e.method,
            e.rate,
            e.pcm.len(),
            e.source
        ),
        format!("First PCM16 output samples {first:?}"),
        format!("WAVE {}", file.display()),
        format!("Experiment {}", record.display()),
    ])
}
