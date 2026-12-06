use crate::place_form::Form;
use lince_av::vision_watch::{Box2, Predicate, Watch, coverage};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
const FORM: Form = Form {
    fields: &[
        ("Recording JSON path", ""),
        (
            "Target camera and optional required cameras (comma-separated)",
            "front",
        ),
        ("Named event", "Movement in loading bay"),
        ("Predicate", "zone 0 0 1 1"),
        (
            "Cadence, confirmation budget and allowed skew (ms, calls, ms)",
            "1000 5 250",
        ),
        (
            "Model route (detector or recorded confirmation model ID)",
            "detector",
        ),
        ("Destination label", "Operations"),
        ("Task state", "ready"),
    ],
    actions: &["Replay watch", "Stop watch", "Rearm watch"],
    apply,
};
fn predicate(s: &str) -> Result<Predicate, String> {
    let words = s.split_whitespace().collect::<Vec<_>>();
    let zone = |v: &[&str]| -> Result<Box2, String> {
        let n = v
            .iter()
            .map(|x| x.parse::<f32>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let [x, y, a, b] = n[..] else {
            return Err("Zone needs four coordinates".into());
        };
        Ok(Box2 {
            lo: [x, y],
            hi: [a, b],
        })
    };
    match words.as_slice() {
        ["present"] => Ok(Predicate::Present),
        ["count", n] => Ok(Predicate::Count(n.parse().map_err(|_| "Invalid count")?)),
        ["cross-x", v] => Ok(Predicate::CrossX(v.parse().map_err(|_| "Invalid line")?)),
        ["zone", dims @ ..] => Ok(Predicate::Zone(zone(dims)?)),
        ["dwell", ms, dims @ ..] => Ok(Predicate::Dwell {
            zone: zone(dims)?,
            ms: ms.parse().map_err(|_| "Invalid dwell time")?,
        }),
        _ => Err("Expected present, count, cross-x, zone or dwell".into()),
    }
}
/// A confidence as the recording or the detector gave it (0.9, not the f32's binary expansion
/// 0.8999999761581421): its shortest decimal, as a number.
fn decimal(confidence: f32) -> f64 {
    confidence
        .to_string()
        .parse()
        .unwrap_or(f64::from(confidence))
}
#[derive(Deserialize)]
struct Record {
    camera: String,
    domain: String,
    ms: u64,
    image: String,
    #[serde(default)]
    confirmations: BTreeMap<String, f32>,
}
fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    let mut next = v.to_vec();
    if action == "Stop watch" {
        next[7] = "stopped".into();
        return Ok((
            next,
            "Watch stopped, future replays require rearming.".into(),
        ));
    }
    if action == "Rearm watch" {
        next[7] = "ready".into();
        return Ok((next, "Watch armed for the next replay.".into()));
    }
    if v[7] == "stopped" {
        return Err("Stopped. No frames decoded.".into());
    }
    let cameras = v[1]
        .split(',')
        .map(|s| s.trim().to_owned())
        .collect::<Vec<_>>();
    if cameras[0].is_empty() || cameras.len() > 16 {
        return Err("Select a target and up to 15 other cameras".into());
    }
    let ns = v[4]
        .split_whitespace()
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let [cadence, budget, skew] = ns[..] else {
        return Err("Specify cadence, budget, skew".into());
    };
    let mut watch = Watch::new(predicate(&v[3])?, cadence, budget)?;
    let file = Path::new(&v[0]);
    if std::fs::metadata(file).map_err(|e| e.to_string())?.len() > 4 << 20 {
        return Err("Recording metadata exceeds 4 MiB".into());
    }
    let rows: Vec<Record> =
        serde_json::from_reader(std::fs::File::open(file).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if rows.len() > 36000 {
        return Err("Recording frame count exceeds 36,000".into());
    }
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut samples = BTreeMap::new();
    let mut events = Vec::<Value>::new();
    let mut missing = 0;
    let mut model_misses = 0;
    for row in rows {
        if !cameras.contains(&row.camera) {
            continue;
        }
        samples.insert(row.camera.clone(), (row.domain.clone(), row.ms));
        if row.camera != cameras[0] {
            continue;
        }
        let gaps = coverage(&cameras, &samples, &row.domain, row.ms, skew);
        if !gaps.is_empty() {
            missing += 1;
            continue;
        }
        let decode = || {
            let path = dir.join(&row.image);
            let mut reader = image::ImageReader::open(path).map_err(|e| e.to_string())?;
            let mut lim = image::Limits::default();
            lim.max_image_width = Some(4096);
            lim.max_image_height = Some(4096);
            lim.max_alloc = Some(64 << 20);
            reader.limits(lim);
            Ok(reader
                .decode()
                .map_err(|e| e.to_string())?
                .resize_exact(32, 24, image::imageops::FilterType::Triangle)
                .to_luma8()
                .into_raw())
        };
        let mut verify = || {
            Ok(row.confirmations.get(&v[5]).copied().unwrap_or_else(|| {
                model_misses += 1;
                0.
            }))
        };
        let verifier = if v[5] == "detector" {
            None
        } else {
            Some(&mut verify as &mut dyn FnMut() -> Result<f32, String>)
        };
        if let Some(e) = watch.push(&row.domain, row.ms, decode, verifier)? {
            events.push(json!({"name":v[2],"to":v[6],"source":row.camera,"clock":e.domain,"at_ms":e.at_ms,"objects":e.count,"confidence":decimal(e.confidence)}));
            if events.len() > 1024 {
                return Err("Event result limit reached; select a shorter recording".into());
            }
        }
    }
    watch.stop();
    Ok((
        next,
        format!(
            "Events {}. Decoded {}; detector candidates {}; confirmation requests {}; unavailable recorded confirmations {model_misses}; incomparable frames {}; incomplete multi-view samples {missing}.",
            json!(events),
            watch.stats.decoded,
            watch.stats.detections,
            watch.stats.confirmations,
            watch.stats.incomparable
        ),
    ))
}

crate::place_form::declare_form!(
    "named_feed_event",
    "Watch for a named event",
    "Replay a typed camera watch with capture times, view coverage and bounded confirmation requests."
);
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confidences_keep_their_recorded_decimals() {
        assert_eq!(json!(decimal(0.9)).to_string(), "0.9");
        assert_eq!(json!(decimal(1.0)).to_string(), "1.0");
        assert_eq!(json!(decimal(0.875)).to_string(), "0.875");
    }
}
