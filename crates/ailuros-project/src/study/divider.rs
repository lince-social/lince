//! A repeat of the packaged Divider operating point. Read a small, closed
//! circuit description. No line of an imported SPICE program is handed to a tool.
use super::DividerCheck;
use crate::{dependencies::replacement::divider_arms, session::Session};
use lince_ailuros_package::{Inventory, Role};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const RECIPE: &str = "experiments/divider-op.json";
pub const REFERENCE: &str = "experiments/divider.cir";
pub const ARCHIVE: &str = "evidence/divider-op.csv";
pub const SHEET: &str = "electronics/divider.kicad_sch";
pub const DEPENDENCIES: &str = "requirements/dependencies.json";
pub const GENERATED: &str = "experiments/repeat-divider.cir";
pub const COMPARISON: &str = "evidence/repeat-divider.comparison.json";
pub const WRITER: &str = "Ailuros divider deck/1";
pub(crate) const SCHEMA: &str = "ailuros.divider-comparison/1";
const VOLTAGE: &str = "sense_V";
const CURRENT: &str = "source_A";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Values {
    pub sense_v: f64,
    pub source_a: f64,
}

impl Values {
    fn finite(&self) -> Result<(), String> {
        if !self.sense_v.is_finite() || !self.source_a.is_finite() {
            return Err("Need a finite sense voltage and signed source current.".into());
        }
        Ok(())
    }
    pub fn csv(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 4096 {
            return Err("The archived operating point is too large.".into());
        }
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        let mut rows = text.lines();
        if rows.next() != Some("sense_V,source_A") {
            return Err("Expected sense_V and source_A with their original units.".into());
        }
        let (v, i) = rows
            .next()
            .and_then(|r| r.split_once(','))
            .ok_or("Missing operating point.")?;
        if rows.next().is_some() {
            return Err("Expected a single archived operating point.".into());
        }
        let x = Self {
            sense_v: v.parse().map_err(|_| "Missing voltage.")?,
            source_a: i.parse().map_err(|_| "Missing source current.")?,
        };
        x.finite()?;
        Ok(x)
    }
    fn delta(&self, other: Values) -> Values {
        Self {
            sense_v: self.sense_v - other.sense_v,
            source_a: self.source_a - other.source_a,
        }
    }
    fn within(&self, band: Values) -> bool {
        self.sense_v.abs() <= band.sense_v && self.source_a.abs() <= band.source_a
    }
    pub fn label(&self) -> String {
        format!(
            "J1.2 {:.6} V · I(Vtest) {:+.9} A",
            self.sense_v, self.source_a
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    pub archived: Values,
    pub expected: Values,
    pub limits: Values,
    pub producer: String,
    pub launcher: Option<String>,
    pub source_v: f64,
    pub ohms: [f64; 2],
    pub inputs: BTreeMap<String, String>,
}

fn deck_values(bytes: &[u8]) -> Result<(f64, [f64; 2]), String> {
    if bytes.len() > 4096 || !bytes.is_ascii() {
        return Err("Choose a small ASCII Divider reference.".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let mut lines = text.lines();
    if lines.next() != Some("Divider operating point") {
        return Err("Choose the packaged Divider operating point.".into());
    }
    let mut rest = lines
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('*'));
    let mut scalar = |prefix: &[&str]| -> Result<f64, String> {
        let words = rest
            .next()
            .ok_or("Missing divider element.")?
            .split_ascii_whitespace()
            .collect::<Vec<_>>();
        if words.len() != prefix.len() + 1 || !words.starts_with(prefix) {
            return Err(format!("Expected {}.", prefix.join(" ")));
        }
        let raw = words[prefix.len()];
        let (n, mul) = if let Some(n) = raw.strip_suffix(['k', 'K']) {
            (n, 1000.)
        } else {
            (raw, 1.)
        };
        let value = n
            .parse::<f64>()
            .map_err(|_| "Expected a numeric divider element.")?
            * mul;
        if !(1e-9..=1e12).contains(&value) {
            return Err("Divider value outside its numeric range.".into());
        }
        Ok(value)
    };
    let v = scalar(&["Vtest", "VIN", "0", "DC"])?;
    let hi = scalar(&["R1", "VIN", "SENSE"])?;
    let lo = scalar(&["R2", "SENSE", "0"])?;
    if !rest.eq([
        ".control",
        "op",
        "print v(sense) i(vtest)",
        "quit",
        ".endc",
        ".end",
    ]) {
        return Err(
            "Repeat requires the two-arm reference with only its operating point and two probes."
                .into(),
        );
    }
    Ok((v, [hi, lo]))
}

impl Reference {
    pub fn read(s: &Session) -> Result<Self, String> {
        let mut inputs = BTreeMap::new();
        for (path, role) in [
            (RECIPE, Role::Source),
            (REFERENCE, Role::Reference),
            (ARCHIVE, Role::Derived),
            (SHEET, Role::Source),
            (DEPENDENCIES, Role::Source),
        ] {
            let f = s.require_current(path)?;
            if f.role != role {
                return Err(format!("Review the member role of {path}."));
            }
            inputs.insert(path.to_owned(), f.digest.clone());
        }
        let get = |path: &str| s.sources()[path].bytes.as_slice();
        let archived = s.require_current(ARCHIVE)?;
        if archived.inputs != [RECIPE, REFERENCE]
            || !archived
                .producer
                .as_deref()
                .is_some_and(|p| p.starts_with("ngspice-") || p.starts_with("ngspice "))
        {
            return Err("Review the archived CSV producer and original recipe inputs.".into());
        }
        let check = DividerCheck::read(get(RECIPE)).map_err(|e| e.to_string())?;
        if check.deck != REFERENCE
            || check.id != "divider-op"
            || check.expected.len() != 2
            || !check.expected.contains_key(VOLTAGE)
            || !check.expected.contains_key(CURRENT)
        {
            return Err("Choose the original divider-op recipe and both probes.".into());
        }
        let expected = Values {
            sense_v: check.expected[VOLTAGE],
            source_a: check.expected[CURRENT],
        };
        let limits = Values {
            sense_v: check.absolute_tolerance[VOLTAGE],
            source_a: check.absolute_tolerance[CURRENT],
        };
        if limits.sense_v > 0.001 || limits.source_a > 0.000001 {
            return Err("Use limits no wider than 1 mV and 1 µA.".into());
        }
        let (source_v, ohms) = deck_values(get(REFERENCE))?;
        let found = divider_arms(s, SHEET, "J1", "R1", "R2")?;
        if found != ohms {
            return Err(format!(
                "The editable sheet has {found:?} Ω. The saved reference uses {ohms:?} Ω."
            ));
        }
        let i = source_v / (ohms[0] + ohms[1]);
        let law = Values {
            sense_v: i * ohms[1],
            source_a: -i,
        };
        if !expected.delta(law).within(limits) {
            return Err("The saved expectations conflict with the two resistor values and the source polarity.".into());
        }
        let inventory = Inventory::from_json(get(DEPENDENCIES)).map_err(|e| e.to_string())?;
        let launcher = inventory
            .items
            .iter()
            .find(|i| i.id == "ngspice" && i.kind == "external-tool")
            .ok_or("Review the ngspice dependency.")?
            .sha256
            .clone();
        Ok(Self {
            archived: Values::csv(&archived.bytes)?,
            expected,
            limits,
            producer: archived.producer.clone().ok_or("Missing CSV producer.")?,
            launcher,
            source_v,
            ohms,
            inputs,
        })
    }
    pub fn elements(&self) -> String {
        format!(
            "Vtest VIN 0 DC {}\nR1 VIN SENSE {}\nR2 SENSE 0 {}\n",
            self.source_v, self.ohms[0], self.ohms[1]
        )
    }
    pub fn compare(&self, local: Values) -> Result<bool, String> {
        local.finite()?;
        let delta = local.delta(self.archived);
        delta.finite()?;
        Ok(self.archived.delta(self.expected).within(self.limits)
            && local.delta(self.expected).within(self.limits)
            && delta.within(self.limits))
    }
}

/// A record of a comparison, distinct from the supplied CSV and from a
/// reading on hardware. Access grants and local paths never enter this record.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Comparison {
    schema: String,
    pub experiment: String,
    pub version: String,
    pub launcher_sha256: String,
    pub platform: String,
    pub inputs: BTreeMap<String, String>,
    pub original_producer: String,
    pub original_launcher: Option<String>,
    pub saved: Values,
    pub observed: Values,
    pub expected: Values,
    pub limits: Values,
    pub difference: Values,
    pub agrees: bool,
}
impl Comparison {
    pub fn record(
        s: &mut Session,
        values: Values,
        version: &str,
        digest: &str,
        generated: &[u8],
    ) -> Result<Self, String> {
        let reference = Reference::read(s)?;
        let record = Self::build(
            s,
            &reference,
            values,
            version,
            digest,
            generated,
            format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        )?;
        owned(s, COMPARISON, "ngspice ")?;
        let bytes = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
        s.stage_derived(
            COMPARISON,
            bytes,
            record.inputs.keys().cloned().collect(),
            record.producer(),
        )
        .map_err(|e| e.to_string())?;
        Ok(record)
    }
    fn producer(&self) -> String {
        format!(
            "ngspice {} · {} · {} · ailuros-divider/1",
            self.version, self.platform, self.launcher_sha256
        )
    }
    fn build(
        s: &Session,
        r: &Reference,
        observed: Values,
        version: &str,
        digest: &str,
        generated: &[u8],
        platform: String,
    ) -> Result<Self, String> {
        let short = |v: &str| {
            !v.is_empty()
                && v.len() <= 96
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        if !short(version)
            || !short(&platform)
            || !lince_ailuros_package::manifest::is_digest(digest)
            || !crate::dependencies::privacy::public_text(&r.producer)
        {
            return Err(
                "Review the original producer, local version, platform and launcher SHA-256."
                    .into(),
            );
        }
        let file = s.require_current(GENERATED)?;
        if file.bytes != generated
            || file.role != Role::Derived
            || file.producer.as_deref() != Some(WRITER)
            || file.inputs != [SHEET, RECIPE, REFERENCE]
        {
            return Err("Regenerate the divider from the same inputs before comparing.".into());
        }
        let mut inputs = r.inputs.clone();
        inputs.insert(GENERATED.into(), file.digest.clone());
        Ok(Self {
            schema: SCHEMA.into(),
            experiment: "divider-op".into(),
            version: version.into(),
            launcher_sha256: digest.into(),
            platform,
            inputs,
            original_producer: r.producer.clone(),
            original_launcher: r.launcher.clone(),
            saved: r.archived,
            observed,
            expected: r.expected,
            limits: r.limits,
            difference: observed.delta(r.archived),
            agrees: r.compare(observed)?,
        })
    }
    pub fn open(s: &Session, generated: &[u8]) -> Result<Self, String> {
        let f = s.require_current(COMPARISON)?;
        if f.role != Role::Derived || f.bytes.len() > 65536 {
            return Err("Review the archived comparison member.".into());
        }
        let c: Self = serde_json::from_slice(&f.bytes).map_err(|e| e.to_string())?;
        let r = Reference::read(s)?;
        let rebuilt = Self::build(
            s,
            &r,
            c.observed,
            &c.version,
            &c.launcher_sha256,
            generated,
            c.platform.clone(),
        )?;
        if c != rebuilt
            || f.producer.as_deref() != Some(c.producer().as_str())
            || !f.inputs.iter().eq(c.inputs.keys())
        {
            return Err(
                "The comparison does not agree with its declared inputs and observations.".into(),
            );
        }
        Ok(c)
    }
    pub fn describe(&self) -> String {
        let matched = match self.original_launcher.as_ref() {
            None => "original launcher unknown",
            Some(h) if h == &self.launcher_sha256 => "same launcher digest",
            _ => "different launcher digest",
        };
        format!(
            "{} · saved {} · repeat {} · change {:+.9} V, {:+.12} A · limits {} V, {} A · {} · {} · simulation only",
            if self.agrees { "Agrees" } else { "Disagrees" },
            self.saved.label(),
            self.observed.label(),
            self.difference.sense_v,
            self.difference.source_a,
            self.limits.sense_v,
            self.limits.source_a,
            self.producer(),
            matched
        )
    }
}
fn owned(s: &Session, path: &str, producer: &str) -> Result<(), String> {
    if let Some(f) = s.sources().get(path)
        && (f.role != Role::Derived
            || !f.producer.as_deref().is_some_and(|v| {
                v == producer
                    || (producer == "ngspice "
                        && v.starts_with(producer)
                        && v.ends_with(" · ailuros-divider/1"))
            }))
    {
        return Err(format!("Preserve the unrelated member occupying {path}."));
    }
    Ok(())
}
pub fn stage_deck(s: &mut Session, generated: &str) -> Result<(), String> {
    owned(s, GENERATED, WRITER)?;
    s.stage_derived(
        GENERATED,
        generated.as_bytes().to_owned(),
        [SHEET, RECIPE, REFERENCE].map(str::to_owned).into(),
        WRITER.into(),
    )
    .map_err(|e| e.to_string())
}
