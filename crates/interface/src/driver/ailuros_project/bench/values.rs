//! Typed values and the file dialect, kept apart (Workbench, "Support typed values with explicit
//! units").
//!
//! - **A typed value states its unit, and its parsed quantity is shown before it is committed.**
//!   [`reading`] turns one bench field into the number it would commit and the line that shows it,
//!   or the reason it commits nothing. The bench commits only a reading the builder has seen.
//! - **The display convention is not the file dialect.** In a Lince value field `1 MΩ` is one
//!   megohm ([`lince_ailuros_project::bench::parse_quantity`], SI prefixes, case-sensitive). The
//!   existing passive SPICE reader reads `1M` as one milliohm and `1Meg` as one megohm
//!   ([`lince_ailuros_project::bench::spice_passive_quantity`], case-insensitive suffixes, the
//!   unit from the element letter). Neither is ever read as the other.
//! - **Both interpretations are shown where they differ** ([`interpretations`]): in the import
//!   preview of a passive subcircuit ([`spice_preview`]), and when a value typed into a Lince
//!   field without its unit is one the SPICE reader would take.

use lince_ailuros_project::bench::{parse_quantity, spice_passive_quantity};
use lince_ecad::catalogue::{ArtifactKind, Fork};
use lince_mixed_signal::dialect::{PassiveModel, Profile, Provenance};
use lince_network_solver::Model;

/// Both readings of `text` as the value of a quantity in `unit`, when they differ: as a Lince
/// value field reads it (the text as written when it states `unit`, else with `unit` after it)
/// and as the passive SPICE reader reads it. `None` when the SPICE reader does not read it, or
/// when the two readings agree.
pub(crate) fn interpretations(text: &str, unit: &str) -> Option<String> {
    let spice = spice_passive_quantity(text).ok()?;
    differ(text, unit, spice.value)
}

/// `text` as a Lince value field reads it beside `spice`, what the SPICE reader took it for;
/// `None` when the two are the same number.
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

/// Whether two readings are the same number, to the last bits a decimal parse can differ by.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 4.0 * f64::EPSILON * a.abs().max(b.abs())
}

/// The unit of a passive SPICE element, by its letter: R, C or L.
fn element_unit(label: &str) -> Option<&'static str> {
    match label.bytes().next()?.to_ascii_uppercase() {
        b'R' => Some("Ω"),
        b'C' => Some("F"),
        b'L' => Some("H"),
        _ => None,
    }
}

/// The value a solver element carries, in its own unit.
fn model_value(model: &Model) -> Option<f64> {
    match model {
        Model::Resistor { ohms } => Some(*ohms),
        Model::Capacitor { farads, .. } => Some(*farads),
        Model::Inductor { henries, .. } => Some(*henries),
        _ => None,
    }
}

/// The import preview of a passive SPICE subcircuit: whether the existing reader admits it, then
/// every resistor, capacitor and inductor with the value the reader takes, and both readings where
/// a Lince value field would read the same text otherwise. Nothing is read as anything else, and
/// nothing is imported.
///
/// When the reader admits the subcircuit, each value is the one its own model carries (lowered
/// with [`PassiveModel::instantiate`], in [`PassiveModel::device_names`] order), never a second
/// reading of the text. When it refuses, each line is still read with the same suffix table so the
/// builder sees what the values would have been.
pub(crate) fn spice_preview(source: &str) -> Vec<String> {
    let mut ports: Vec<&str> = Vec::new();
    // Each element line as written: its label, its unit and its value text.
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
    // The reader is asked to admit the subcircuit only; the preview keeps nothing, so its
    // provenance says exactly that.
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
    // What the reader took each label for, when it admitted the subcircuit.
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

/// The import preview of one project member: a SPICE file as it is, or a kept part's
/// `fork.json` by the SPICE model its pinned closure packs ([`lince_ailuros_project::parts`]).
/// The first line names the member, and the packed file where there is one.
pub(crate) fn member_preview(path: &str, bytes: &[u8]) -> String {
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

/// One typed bench field read as it would be committed: the key it commits, the number, and the
/// line that shows the parsed quantity; or the line that says why nothing is committed.
pub(crate) fn reading(field: &str, text: &str) -> Result<(&'static str, f64, String), String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `1M` is one megohm in a Lince field and one milliohm to the SPICE reader; `1Meg` is a
    /// megohm to the reader and no Lince value; `1F` is a farad typed and a femtofarad to the
    /// reader. Where the two agree (`10k`, `4.7u`), nothing is shown twice.
    #[test]
    fn both_readings_are_shown_only_where_they_differ() {
        assert_eq!(
            interpretations("1M", "Ω").as_deref(),
            Some(
                "1M: a Lince value field reads it as 1000000 Ω; the passive SPICE reader \
                 (spice-passive/1) reads it as 0.001 Ω"
            )
        );
        assert_eq!(
            interpretations("1Meg", "Ω").as_deref(),
            Some(
                "1Meg: a Lince value field does not read it as a value in Ω; the passive SPICE \
                 reader (spice-passive/1) reads it as 1000000 Ω"
            )
        );
        assert_eq!(
            interpretations("1F", "F").as_deref(),
            Some(
                "1F: a Lince value field reads it as 1 F; the passive SPICE reader \
                 (spice-passive/1) reads it as 0.000000000000001 F"
            )
        );
        assert_eq!(interpretations("10k", "Ω"), None);
        assert_eq!(interpretations("4.7u", "F"), None);
        // Text the SPICE reader does not take is not an import question.
        assert_eq!(interpretations("1 MΩ", "Ω"), None);
    }

    /// A two-resistor subcircuit with an ambiguous `1M`: the reader admits it, takes 0.001 Ω and
    /// 1000 Ω, and only the ambiguous value is shown both ways. A control card is refused by the
    /// reader, and the preview says so.
    #[test]
    fn the_import_preview_names_both_readings_of_an_ambiguous_value() {
        let source = "* legs\n.SUBCKT legs top mid bot\nR1 top mid 1M\nR2 mid bot 1k\n.ENDS legs\n";
        assert_eq!(
            spice_preview(source),
            [
                "the passive SPICE reader admits subcircuit legs with ports top, mid, bot",
                "R1 1M: the passive SPICE reader takes 0.001 Ω · both readings differ: 1M: a \
                 Lince value field reads it as 1000000 Ω; the passive SPICE reader \
                 (spice-passive/1) reads it as 0.001 Ω",
                "R2 1k: the passive SPICE reader takes 1000 Ω",
            ]
        );
        let control = ".SUBCKT x a b\nR1 a b 1k\n.tran 1u 1m\n.ENDS x\n";
        let preview = spice_preview(control);
        assert!(
            preview[0].starts_with("the passive SPICE reader refuses it: line 3"),
            "{preview:?}"
        );
        assert_eq!(preview[1], "R1 1k: the passive SPICE reader takes 1000 Ω");
    }

    /// A project member is previewed as it is; a member that is no kept fork is never read as
    /// one, and bytes that are not text are named as such.
    #[test]
    fn a_member_is_previewed_by_its_path() {
        assert_eq!(
            member_preview(
                "experiments/legs.cir",
                b".SUBCKT legs a b\nR1 a b 10k\n.ENDS\n"
            ),
            "experiments/legs.cir · the passive SPICE reader admits subcircuit legs with ports a, \
             b\nR1 10k: the passive SPICE reader takes 10000 Ω"
        );
        assert_eq!(
            member_preview("experiments/x.cir", &[0xff, 0xfe]),
            "experiments/x.cir is not text, so it is no SPICE source."
        );
        let broken = member_preview("electronics/parts/Diodes/LED-RED-0603/fork.json", b"{}");
        assert!(
            broken.starts_with(
                "electronics/parts/Diodes/LED-RED-0603/fork.json is not a kept part's fork: "
            ),
            "{broken}"
        );
    }

    /// Each typed field states its unit and shows the number it would commit; a value without
    /// its unit is refused, and a resistance typed as SPICE writes it says how both dialects read
    /// it.
    #[test]
    fn a_typed_value_needs_its_unit_and_shows_its_quantity() {
        assert_eq!(
            reading("Track resistance", "10 kΩ"),
            Ok((
                "track_ohm",
                10_000.0,
                "Track resistance: 10 kΩ is 10000 Ω".to_owned()
            ))
        );
        assert_eq!(
            reading("Track resistance", "1 MΩ").map(|r| r.1),
            Ok(1_000_000.0)
        );
        let bare = reading("Track resistance", "1M").expect_err("no unit");
        assert!(bare.contains("needs an explicit unit"), "{bare}");
        assert!(
            bare.contains("a Lince value field reads it as 1000000 Ω")
                && bare.contains("reads it as 0.001 Ω"),
            "{bare}"
        );
        assert!(reading("Track resistance", "5 V").is_err());
        assert_eq!(reading("Control position", "50 %").map(|r| r.1), Ok(0.5));
        assert_eq!(reading("Control position", "0.25").map(|r| r.1), Ok(0.25));
        assert!(reading("Control position", "1.5").is_err());
        assert_eq!(reading("Shaft angle", "180°").map(|r| r.1), Ok(180.0));
        assert_eq!(reading("Shaft angle", "90 deg").map(|r| r.1), Ok(90.0));
        assert_eq!(
            reading("Shaft angle", "180"),
            Err("Shaft angle: 180 states no unit; write degrees, such as 180°".to_owned())
        );
    }
}
