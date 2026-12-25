use lince_ailuros_project::bench::{parse_quantity, spice_passive_quantity};
use lince_ecad::catalogue::{ArtifactKind, Fork};
use lince_mixed_signal::dialect::{PassiveModel, Profile, Provenance};
use lince_network_solver::Model;

pub fn interpretations(text: &str, unit: &str) -> Option<String> {
    let spice = spice_passive_quantity(text).ok()?;
    differ(text, unit, spice.value)
}

fn differ(text: &str, unit: &str, spice: f64) -> Option<String> {
    let text = text.trim();
    let lince = parse_quantity(text)
        .ok()
        .filter(|q| q.unit == unit)
        .or_else(|| parse_quantity(&format!("{text} {unit}")).ok());
    let spice_said =
        format!("the passive SPICE reader (spice-passive/1) reads it as {spice} {unit}");
    match lince {
        Some(q) if same(q.value, spice) => None,
        Some(q) => Some(format!(
            "{text}: a Lince value field reads it as {} {unit}; {spice_said}",
            q.value
        )),
        None => Some(format!(
            "{text}: a Lince value field does not read it as a value in {unit}; {spice_said}"
        )),
    }
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 4.0 * f64::EPSILON * a.abs().max(b.abs())
}

fn element_unit(label: &str) -> Option<&'static str> {
    match label.bytes().next()?.to_ascii_uppercase() {
        b'R' => Some("Ω"),
        b'C' => Some("F"),
        b'L' => Some("H"),
        _ => None,
    }
}

fn model_value(model: &Model) -> Option<f64> {
    match model {
        Model::Resistor { ohms } => Some(*ohms),
        Model::Capacitor { farads, .. } => Some(*farads),
        Model::Inductor { henries, .. } => Some(*henries),
        _ => None,
    }
}

pub fn spice_preview(source: &str) -> Vec<String> {
    let mut ports: Vec<&str> = Vec::new();
    let mut written: Vec<(&str, &str, &str)> = Vec::new();
    for raw in source.lines() {
        let words: Vec<&str> = raw.split_ascii_whitespace().collect();
        let Some(first) = words.first() else {
            continue;
        };
        if first.eq_ignore_ascii_case(".subckt") {
            ports = words.get(2..).unwrap_or_default().to_vec();
            continue;
        }
        if let (Some(unit), [label, _, _, value]) = (element_unit(first), words.as_slice()) {
            written.push((label, unit, value));
        }
    }
    let admitted = PassiveModel::parse(
        Profile::PassiveSpiceV1,
        source,
        &ports,
        Provenance {
            revision: "not imported".to_owned(),
            origin: "import preview".to_owned(),
            reuse_terms: "not stated: nothing is kept".to_owned(),
        },
    );
    let taken: Option<Vec<(String, f64)>> = admitted.as_ref().ok().and_then(|model| {
        let external: Vec<u64> = (0..model.ports().len() as u64).collect();
        let elements = model
            .instantiate(&external, external.len() as u64, 0)
            .ok()?;
        model
            .device_names()
            .zip(elements)
            .map(|(name, element)| Some((name.to_ascii_lowercase(), model_value(&element.model)?)))
            .collect()
    });
    let mut out = vec![match &admitted {
        Ok(model) => format!(
            "the passive SPICE reader admits subcircuit {} with ports {}",
            model.name(),
            model.ports().join(", ")
        ),
        Err(why) => format!("the passive SPICE reader refuses it: {why}"),
    }];
    if written.is_empty() {
        out.push("no resistor, capacitor or inductor line to read".to_owned());
    }
    for (label, unit, value) in written {
        let spice = match &taken {
            Some(taken) => taken
                .iter()
                .find(|(name, _)| *name == label.to_ascii_lowercase())
                .map(|(_, v)| *v)
                .ok_or_else(|| "the reader kept no such element".to_owned()),
            None => spice_passive_quantity(value)
                .map(|q| q.value)
                .map_err(|e| e.to_string()),
        };
        out.push(match spice {
            Ok(spice) => {
                let mut said =
                    format!("{label} {value}: the passive SPICE reader takes {spice} {unit}");
                if let Some(both) = differ(value, unit, spice) {
                    said.push_str(&format!(" · both readings differ: {both}"));
                }
                said
            }
            Err(why) => format!("{label} {value}: the passive SPICE reader takes no value: {why}"),
        });
    }
    out
}

pub fn member_preview(path: &str, bytes: &[u8]) -> String {
    let kept = path.starts_with(lince_ailuros_project::parts::DIRECTORY)
        && path.ends_with(&format!("/{}", lince_ailuros_project::parts::FORK));
    if !kept {
        return match std::str::from_utf8(bytes) {
            Ok(text) => format!("{path} · {}", spice_preview(text).join("\n")),
            Err(_) => format!("{path} is not text, so it is no SPICE source."),
        };
    }
    let fork = match Fork::reopen(bytes) {
        Ok(fork) => fork,
        Err(why) => return format!("{path} is not a kept part's fork: {why}"),
    };
    let Some(packed) = fork.pinned().file(ArtifactKind::Simulation) else {
        return format!("{path} packs no SPICE model: the part was kept without one");
    };
    match std::str::from_utf8(&packed.bytes) {
        Ok(text) => format!(
            "{path} · packed {} · {}",
            packed.path,
            spice_preview(text).join("\n")
        ),
        Err(_) => format!(
            "{path} · packed {} is not text, so it is no SPICE source.",
            packed.path
        ),
    }
}

pub fn reading(field: &str, text: &str) -> Result<(&'static str, f64, String), String> {
    let text = text.trim();
    match field {
        "Track resistance" => match parse_quantity(text) {
            Ok(q) if q.unit == "Ω" && q.value > 0.0 => Ok((
                "track_ohm",
                q.value,
                format!("Track resistance: {} is {} Ω", q.text, q.value),
            )),
            Ok(q) => Err(format!(
                "Track resistance: {} is not a positive resistance in Ω",
                q.text
            )),
            Err(why) => Err(match interpretations(text, "Ω") {
                Some(both) => format!("Track resistance: {text} was not accepted · {why} · {both}"),
                None => format!("Track resistance: {text} was not accepted · {why}"),
            }),
        },
        "Control position" => {
            let (number, scale) = match text.strip_suffix('%') {
                Some(percent) => (percent.trim(), 0.01),
                None => (text, 1.0),
            };
            match number.parse::<f64>().map(|v| v * scale) {
                Ok(fraction) if (0.01..=0.99).contains(&fraction) => Ok((
                    "position",
                    fraction,
                    format!("Control position: {text} is {fraction} of travel"),
                )),
                Ok(other) => Err(format!(
                    "Control position: {text} is {other} of travel, outside 0.01–0.99"
                )),
                Err(_) => Err(format!(
                    "Control position: {text} is not a fraction of travel, such as 0.5 or 50 %"
                )),
            }
        }
        "Shaft angle" => {
            let number = text
                .strip_suffix('°')
                .or_else(|| text.strip_suffix("deg"))
                .map(str::trim);
            match number.map(str::parse::<f64>) {
                Some(Ok(angle)) if angle.is_finite() => Ok((
                    "angle_deg",
                    angle,
                    format!("Shaft angle: {text} is {angle}°"),
                )),
                Some(_) => Err(format!("Shaft angle: {text} is not a number of degrees")),
                None => Err(format!(
                    "Shaft angle: {text} states no unit; write degrees, such as 180°"
                )),
            }
        }
        other => Err(format!("{other} is not a typed bench field")),
    }
}
