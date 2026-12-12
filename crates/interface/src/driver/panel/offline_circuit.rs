use super::instrument::{Instrument, Task};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const PANEL: Instrument = Instrument {
    title: TITLE,
    caption: CAPTION,
    initial: INITIAL,
    actions: &ACTIONS,
    done: DONE,
    task: Task::ConvertAudio(run),
};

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
    // Publish the audio only after the record exists. Keep the temporary
    // record guarded so a failed no-clobber rename leaves no orphan.
    let record = manifest.into_temp_path();
    let file: PathBuf = if dest.is_empty() {
        output.keep().map_err(|e| e.to_string())?.1
    } else {
        output.persist_noclobber(dest).map_err(|e| e.to_string())?;
        dest.into()
    };
    let record = record.keep().map_err(|e| e.to_string())?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(path: &Path, channels: u16, bits: u16, length: usize) {
        let mut w = hound::WavWriter::create(
            path,
            hound::WavSpec {
                channels,
                sample_rate: 48000,
                bits_per_sample: bits,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..length {
            w.write_sample(if i == 0 && bits == 16 { 16384i16 } else { 0 })
                .unwrap();
        }
        w.finalize().unwrap();
    }

    #[test]
    fn impulse_reopens_from_its_experiment_without_the_original_wav() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("impulse.wav");
        let dest = dir.path().join("filtered.wav");
        wave(&source, 1, 16, 4);
        let cancel = AtomicBool::new(false);
        let tau = 1. / (48000. * std::f64::consts::LN_2);
        let report = run(
            "Filter WAV",
            &format!("{}\n{}\n1\n{tau}", source.display(), dest.display()),
            &cancel,
        )
        .unwrap();
        assert!(report[0].contains("end-of-hold"));
        let path = report
            .iter()
            .find_map(|s| s.strip_prefix("Experiment "))
            .unwrap();
        let saved: Experiment = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved.method, "audio-rc-zoh/1");
        assert_eq!(saved.source, source.to_str().unwrap());
        assert_eq!(saved.rate, 48000);
        assert_eq!(saved.pcm, [16384, 0, 0, 0]);
        std::fs::remove_file(source).unwrap();
        let replay = dir.path().join("reopened.wav");
        let reopened = run(
            "Reopen input",
            &format!("{path}\n{}", replay.display()),
            &cancel,
        )
        .unwrap();
        assert_eq!(reopened[..2], report[..2]);
        for wav in [dest, replay] {
            let mut reader = hound::WavReader::open(wav).unwrap();
            assert_eq!(reader.spec().sample_rate, 48000);
            let samples = reader
                .samples::<i16>()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(samples, [8192, 4096, 2048, 1024]);
        }
    }

    #[test]
    fn refused_files_and_cancelled_filter_publish_nothing() {
        let input = tempfile::tempdir().unwrap();
        let output = tempfile::tempdir().unwrap();
        let source = input.path().join("sample.wav");
        let dest = output.path().join("output.wav");
        let request = format!("{}\n{}\n1000\n1e-7", source.display(), dest.display());
        let cancel = AtomicBool::new(false);
        for (channels, bits, length) in [(2, 16, 8), (1, 8, 4), (1, 16, 480001)] {
            wave(&source, channels, bits, length);
            assert!(
                run("Filter WAV", &request, &cancel)
                    .unwrap_err()
                    .contains("mono signed PCM16")
            );
        }
        std::fs::File::create(&source)
            .unwrap()
            .set_len(8_000_001)
            .unwrap();
        assert_eq!(
            run("Reopen input", &request, &cancel).unwrap_err(),
            "Experiment exceeds quota"
        );
        wave(&source, 1, 16, 3072);
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            run("Filter WAV", &request, &cancel).unwrap_err(),
            "Cancelled"
        );
        assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
    }
}
