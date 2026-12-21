//! Freeze a physical assertion on one orderable variant before revealing
//! results. Each comparison has an immutable basis and its own measured data.
use super::{Entry, Link, Role, Session, ids, keep, label, name, read, sha256_hex};
use crate::{connectors::Exact, requirements::Requirement};
use lince_scene::doc::Decimal;
use lince_ecad::kicad::{
    component::{MODEL_DIGEST_PROPERTY, MODEL_PINS_PROPERTY, MODEL_PROPERTY},
    symbol::SymbolLibrary,
};
use lince_mixed_signal::behavior;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
pub mod supplier;

pub const CLAIMS: &str = "requirements/component-claims/";
pub const OBSERVED: &str = "evidence/component-claims/";
const AGREED: &str = "ailuros.component-claim/1";
const MEASURED: &str = "ailuros.component-observation/1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub library: String,
    pub part: String,
    pub symbol_digest: String,
    pub file: String,
    pub revision: String,
    pub model_digest: String,
    pub map: String,
}
impl Variant {
    pub fn select(s: &Session, library: &str, part: &str) -> Result<Self, String> {
        if !library.starts_with("electronics/") || !library.ends_with(".kicad_sym") {
            return Err("Choose a project symbol library.".into());
        }
        let src = &s.require_current(library)?.bytes;
        let symbols = SymbolLibrary::parse(library, src)?;
        let symbol = symbols
            .symbol(part)
            .ok_or_else(|| format!("{library} has no {part}"))?;
        let property = |name: &str| {
            symbol
                .property(name)
                .map(|p| p.value.trim())
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("{part} needs {name}"))
        };
        let (file, revision) = property(MODEL_PROPERTY)?
            .rsplit_once('#')
            .ok_or("Select a model revision on the variant.")?;
        let model_digest = property(MODEL_DIGEST_PROPERTY)?;
        let b = &s.require_current(file)?.bytes;
        let d = behavior::parse(b).map_err(|e| e.to_string())?;
        d.check(&behavior::Limits::default())
            .map_err(|e| e.to_string())?;
        if d.revision != revision || sha256_hex(b) != model_digest || !d.missing().is_empty() {
            return Err(format!(
                "{part} needs its exact supported model and parameters."
            ));
        }
        let map = property(MODEL_PINS_PROPERTY)?;
        let mut pins = BTreeSet::new();
        let mut ports = Vec::new();
        for pair in map.split(',') {
            let (n, p) = pair.split_once('=').ok_or("Incomplete terminal map.")?;
            if !pins.insert(n.trim()) || !symbol.pins.iter().any(|pin| pin.number == n.trim()) {
                return Err(format!("Check pin {n} on {part}."));
            }
            ports.push(p.trim());
        }
        d.check_terminals(&ports).map_err(|e| e.to_string())?;
        let symbol_digest =
            sha256_hex(lince_ecad::kicad::symbol::definition_text(library, src, part)?.as_bytes());
        Ok(Self {
            library: library.into(),
            part: part.into(),
            symbol_digest,
            file: file.into(),
            revision: revision.into(),
            model_digest: model_digest.into(),
            map: map.into(),
        })
    }
}
/// Freeze the quantity and limit without unrelated evidence or later trace links.
pub fn requirement(s: &Session, id: &str) -> Result<Requirement, String> {
    let mut r = s
        .requirements()
        .map_err(|e| e.to_string())?
        .get(id)
        .cloned()
        .ok_or_else(|| format!("No requirement {id}"))?;
    r.traces.clear();
    r.evidence.clear();
    Ok(r)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Setup {
    pub instrument: String,
    pub calibration: String,
    pub load: String,
    pub conditions: String,
}
impl Setup {
    fn validate(&self) -> Result<(), String> {
        for (field, text) in [
            ("instrument", &self.instrument),
            ("calibration reference", &self.calibration),
            ("load", &self.load),
            ("test conditions", &self.conditions),
        ] {
            label(field, text)?;
        }
        Ok(())
    }
    fn text(&self) -> String {
        format!(
            "{} · calibration {} · load {} · {}",
            self.instrument, self.calibration, self.load, self.conditions
        )
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub id: String,
    pub project: String,
    pub requirement: Requirement,
    pub variant: Variant,
    pub setup: Setup,
    /// Independent unit/setting identities. A plan is for one held-out
    /// unit at a single operating point, repeatable without overwriting it.
    pub fit: Vec<String>,
    pub held_out: String,
    pub prediction_source: String,
    pub prediction: Exact,
    pub tolerance: Exact,
    pub uncertainty: Exact,
}
fn normalized(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
impl Claim {
    pub fn path(id: &str) -> String {
        format!("{CLAIMS}{id}.json")
    }
    fn validate(&self) -> Result<(), String> {
        name(&self.id)?;
        self.setup.validate()?;
        let r = &self.requirement;
        for (field, text) in [
            ("project", &self.project),
            ("variant", &self.variant.part),
            ("model revision", &self.variant.revision),
            ("requirement", &r.id),
            ("claim quantity", &r.quantity),
            ("claim unit", &r.unit),
            ("withheld unit and setting", &self.held_out),
            ("prediction method and revision", &self.prediction_source),
        ] {
            label(field, text)?
        }
        if r.method != crate::acceptance::Method::Test {
            return Err(
                "Choose a requirement with a physical test as its verification method.".into(),
            );
        }
        r.bound.interval()?;
        if self.fit.len() > 256 || !r.traces.is_empty() || !r.evidence.is_empty() {
            return Err(
                "Freeze the single physical criterion separately from any observations.".into(),
            );
        }
        let mut used = BTreeSet::from([normalized(&self.held_out)]);
        for member in &self.fit {
            label("fit identities", member)?;
            if !used.insert(normalized(member)) {
                return Err("Keep fitting and held-out units or settings distinct.".into());
            }
        }
        interval(self.prediction, self.tolerance)?;
        if self.uncertainty.0.mantissa < 0 || self.uncertainty.0.scale > lince_scene::doc::MAX_SCALE {
            return Err("Give a nonnegative uncertainty in the requirement unit.".into());
        }
        Ok(())
    }
    fn current(&self, s: &Session) -> Result<(), String> {
        self.validate()?;
        if self.project != s.project().0
            || self.requirement != requirement(s, &self.requirement.id)?
            || self.variant != Variant::select(s, &self.variant.library, &self.variant.part)?
        {
            return Err(
                "The project, requirement, variant or model changed. Freeze a new comparison."
                    .into(),
            );
        }
        Ok(())
    }
    fn admit(&self, s: &Session) -> Result<(), String> {
        self.current(s)?;
        for id in ids(s, CLAIMS) {
            let (old, _) = open(s, id)?;
            if old.requirement.id == self.requirement.id
                && old.variant.part == self.variant.part
                && (normalized(&old.held_out) == normalized(&self.held_out)
                    || old
                        .fit
                        .iter()
                        .any(|sample| normalized(sample) == normalized(&self.held_out)))
            {
                return Err(format!(
                    "{} already names this sample. Repeat on that claim or reserve a fresh observation.",
                    old.id
                ));
            }
        }
        Ok(())
    }
    pub fn freeze(&self, s: &mut Session) -> Result<String, String> {
        self.admit(s)?;
        keep(s, &Self::path(&self.id), AGREED, Role::Source, self)?;
        Ok(format!("Frozen {} · awaiting held-out reading", self.id))
    }
    pub fn text(&self) -> String {
        format!(
            "{} · {} · {} revision {} · {} · {}\n{} · fitted on {} · held out {}\nPredicted {} ± {} {} · allowed uncertainty {} {} · {}",
            self.id,
            self.requirement.line(),
            self.variant.part,
            self.variant.revision,
            self.variant.map,
            self.variant.model_digest,
            self.setup.text(),
            if self.fit.is_empty() {
                "no readings".into()
            } else {
                self.fit.join(", ")
            },
            self.held_out,
            self.prediction.0,
            self.tolerance.0,
            self.requirement.unit,
            self.uncertainty.0,
            self.requirement.unit,
            self.prediction_source
        )
    }
}

use crate::check::Status;
type Limits = (Option<Decimal>, Option<Decimal>);

/// Interpret the original entry before converting it to any machine quantity.
/// Preserve decimal places in the evidence, including exponent notation.
pub fn amount(s: &str) -> Option<Exact> {
    let text = s.trim();
    let (number, exponent) = match text.split_once(['e', 'E']) {
        Some((n, e)) => (n, e.parse::<i16>().ok()?),
        None => (text, 0),
    };
    let (sign, digits) = match number.as_bytes().first()? {
        b'-' => ("-", &number[1..]),
        b'+' => ("", &number[1..]),
        _ => ("", number),
    };
    if !digits.as_bytes().first()?.is_ascii_digit() && !digits.starts_with('.') {
        return None;
    }
    if digits == "." || digits.matches('.').count() > 1 {
        return None;
    }
    let leading = if digits.starts_with('.') { "0" } else { "" };
    let mut value = crate::scene::parse_decimal(&format!(
        "{sign}{leading}{}",
        digits.strip_suffix('.').unwrap_or(digits)
    ))?;
    let scale = i16::from(value.scale).checked_sub(exponent)?;
    if scale < 0 {
        let power = u32::try_from(scale.checked_neg()?).ok()?;
        value.mantissa = value.mantissa.checked_mul(10i128.checked_pow(power)?)?;
        value.scale = 0;
    } else {
        value.scale = u8::try_from(scale).ok()?;
    }
    (value.scale <= lince_scene::doc::MAX_SCALE).then_some(Exact(value))
}

/// Compare at the finer scale. Rounding to binary here could turn an overlap
/// at a closed endpoint into an apparent pass.
fn order(a: Decimal, b: Decimal) -> Result<std::cmp::Ordering, String> {
    let scale = a.scale.max(b.scale);
    let units = |n: Decimal| n.rescale(scale).map(|v| v.mantissa)
        .ok_or("The component comparison exceeds the exact decimal range.");
    Ok(units(a)?.cmp(&units(b)?))
}

fn interval(center: Exact, radius: Exact) -> Result<[Decimal; 2], String> {
    let limits = crate::requirements::Bound::Within {
        nominal: center,
        minus: radius,
        plus: radius,
    };
    match limits.interval()? {
        (Some(low), Some(high)) => Ok([low, high]),
        _ => Err("A physical reading needs two finite endpoints.".into()),
    }
}

fn assess([a, b]: [Decimal; 2], (low, high): Limits) -> Result<Status, String> {
    let mut overlap = false;
    if let Some(min) = low {
        if order(b, min)?.is_lt() {
            return Ok(Status::Failed);
        }
        overlap |= order(a, min)?.is_lt();
    }
    if let Some(max) = high {
        if order(a, max)?.is_gt() {
            return Ok(Status::Failed);
        }
        overlap |= order(b, max)?.is_gt();
    }
    Ok(if overlap { Status::Inconclusive } else { Status::Passed })
}

pub fn open(s: &Session, id: &str) -> Result<(Claim, Link), String> {
    name(id)?;
    let (claim, digest) = read::<Claim>(s, &Claim::path(id), AGREED, Role::Source)?;
    claim.validate()?;
    if claim.id != id || claim.project != s.project().0 {
        return Err("The frozen comparison belongs to a different project or claim.".into());
    }
    Ok((
        claim,
        Link {
            id: id.into(),
            digest,
        },
    ))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    pub id: String,
    pub claim: Link,
    pub operator: String,
    pub recorded: String,
    pub sample: String,
    pub actual: Setup,
    pub unit: String,
    pub value: Exact,
    pub uncertainty: Exact,
}
impl Reading {
    pub fn path(id: &str) -> String {
        format!("{OBSERVED}{id}.json")
    }
    fn check(&self, c: &Claim, key: &Link) -> Result<[Decimal; 2], String> {
        name(&self.id)?;
        label("operator", &self.operator)?;
        label("time of observation", &self.recorded)?;
        label("sample", &self.sample)?;
        self.actual.validate()?;
        if key != &self.claim
            || c.id != self.claim.id
            || self.unit != c.requirement.unit
            || normalized(&self.sample) != normalized(&c.held_out)
        {
            return Err("Check the exact agreed plan, sample and unit. Preserve other observations separately.".into());
        }
        interval(self.value, self.uncertainty)
    }
    pub fn compare(&self, c: &Claim, link: &Link) -> Result<Comparison, String> {
        c.validate()?;
        let measured = self.check(c, link)?;
        let reason = if self.actual != c.setup {
            Some("instrument, calibration, load or conditions differ from the plan")
        } else if order(self.uncertainty.0, c.uncertainty.0)?.is_gt() {
            Some("instrument uncertainty exceeds the agreed budget")
        } else {
            None
        };
        let [low, high] = interval(c.prediction, c.tolerance)?;
        let against = |limits| {
            if reason.is_some() {
                Ok(Status::Inconclusive)
            } else {
                assess(measured, limits)
            }
        };
        Ok(Comparison {
            interval: measured,
            reason,
            prediction: against((Some(low), Some(high)))?,
            requirement: against(c.requirement.bound.interval()?)?,
        })
    }
    fn review(&self, s: &Session) -> Result<Comparison, String> {
        let (claim, key) = open(s, &self.claim.id)?;
        claim.current(s)?;
        self.compare(&claim, &key)
    }
    pub fn record(&self, s: &mut Session) -> Result<String, String> {
        let decision = self.review(s)?;
        keep(s, &Self::path(&self.id), MEASURED, Role::Evidence, self)?;
        Ok(decision.text(self))
    }
}
pub struct Comparison {
    pub interval: [Decimal; 2],
    pub reason: Option<&'static str>,
    pub prediction: Status,
    pub requirement: Status,
}
impl Comparison {
    fn text(&self, r: &Reading) -> String {
        let [a, b] = self.interval;
        format!(
            "{} · {} · {} · {} · {} · {} ± {} {} ({a}…{b}) · model {} · requirement {}{}",
            r.id,
            r.sample,
            r.operator,
            r.recorded,
            r.actual.text(),
            r.value.0,
            r.uncertainty.0,
            r.unit,
            self.prediction.id(),
            self.requirement.id(),
            self.reason.map(|s| format!(" · {s}")).unwrap_or_default()
        )
    }
}
/// Every discrepancy remains visible, including historical comparisons.
pub fn report(s: &Session, id: &str) -> Result<String, String> {
    let (claim, k) = open(s, id)?;
    let mut rows = vec![claim.text()];
    if let Err(e) = claim.current(s) {
        rows.push(format!("Historical comparison · {e}"))
    }
    let mut any = false;
    for key in ids(s, OBSERVED) {
        match read::<Reading>(s, &Reading::path(key), MEASURED, Role::Evidence) {
            Ok((r, _)) if r.claim.id == id => {
                let line = if r.id != key {
                    Err("Observation identity differs.".into())
                } else {
                    r.compare(&claim, &k).map(|c| {
                        any = true;
                        c.text(&r)
                    })
                };
                rows.push(line.unwrap_or_else(|e| format!("{key} · cannot verify · {e}")));
            }
            Ok(_) => (),
            Err(e) => rows.push(e),
        }
    }
    if !any {
        rows.push("Unrun · no held-out observation.".into())
    }
    Ok(rows.join("\n"))
}
pub(super) fn admit(s: &Session, path: &str, bytes: &[u8], role: Role) -> Result<(), String> {
    if path.starts_with(CLAIMS) {
        let c: Entry<Claim> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if role != Role::Source || c.schema != AGREED || path != Claim::path(&c.body.id) {
            return Err("Component claim needs its source identity.".into());
        }
        c.body.admit(s)
    } else {
        let r: Entry<Reading> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if role != Role::Evidence || r.schema != MEASURED || path != Reading::path(&r.body.id) {
            return Err("Component observation needs its evidence identity.".into());
        }
        r.body.review(s).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{acceptance::Method, requirements::Bound};

    #[test]
    fn an_exact_component_interval_touches_a_limit_without_crossing_it() {
        let quantity = |text| amount(text).unwrap();
        let verdict = |value, radius, bound| {
            let range = interval(quantity(value), quantity(radius)).unwrap();
            let expected = Bound::parse(bound).unwrap().interval().unwrap();
            assess(range, expected).unwrap()
        };

        // Closed limits. Even a positive uncertainty smaller than a binary
        // floating point step can move an endpoint across a boundary.
        assert_eq!(verdict("0.1", ".2", "<= 0.3"), Status::Passed);
        assert_eq!(verdict("-1e-1", "0.2", ">= -0.30"), Status::Passed);
        assert_eq!(verdict("0.3", "1e-18", "<= 0.3"), Status::Inconclusive);
        assert_eq!(verdict("0.300000000000000001", "0", "<= 0.3"), Status::Failed);
        assert_eq!(verdict("0.4", "0.1", "0.2 ± 0.1"), Status::Inconclusive);
        let ends = interval(quantity("2.52"), quantity("0.002")).unwrap();
        assert_eq!(ends.map(|v| v.to_string()), ["2.518", "2.522"]);
        assert!(interval(quantity("1"), quantity("-0.1")).is_err());
        for bad in ["", ".", "1.2.", "--1", "NaN", "1e39", "1e-39", "1e", "1E2e3"] {
            assert!(amount(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_reserved_component_interval_is_not_a_prediction() {
        let plan = Claim {
            id: "divider".into(),
            project: "desk".into(),
            requirement: Requirement {
                id: "output".into(),
                statement: "Output at the meter".into(),
                quantity: "voltage".into(),
                unit: "V".into(),
                bound: Bound::parse("2.5 ± 0.025").unwrap(),
                conditions: vec![],
                method: Method::Test,
                traces: vec![],
                evidence: vec![],
            },
            variant: Variant {
                library: "electronics/Ailuros.kicad_sym".into(),
                part: "knob".into(),
                symbol_digest: "a".repeat(64),
                file: "experiments/track.json".into(),
                revision: "1".into(),
                model_digest: "b".repeat(64),
                map: "1=A,2=B".into(),
            },
            setup: Setup {
                instrument: "DMM 12".into(),
                calibration: "cal 4".into(),
                load: "10 MΩ".into(),
                conditions: "5 V at 25 °C".into(),
            },
            fit: vec!["unit 1".into()],
            held_out: "unit 2".into(),
            prediction_source: "nominal divider".into(),
            prediction: amount("2.5").unwrap(),
            tolerance: amount("0.015").unwrap(),
            uncertainty: amount("0.002").unwrap(),
        };
        let link = Link {
            id: plan.id.clone(),
            digest: "f".repeat(64),
        };
        let mut r = Reading {
            id: "sample".into(),
            claim: link.clone(),
            operator: "Alex".into(),
            recorded: "2026-01-03T11:56:00Z".into(),
            sample: "unit 2".into(),
            actual: plan.setup.clone(),
            unit: "V".into(),
            value: amount("2.510").unwrap(),
            uncertainty: amount("0.002").unwrap(),
        };
        for (value, requirement, model) in [
            ("2.510", Status::Passed, Status::Passed),
            ("2.520", Status::Passed, Status::Failed),
            ("2.530", Status::Failed, Status::Failed),
            ("2.525", Status::Inconclusive, Status::Failed),
        ] {
            r.value = amount(value).unwrap();
            let c = r.compare(&plan, &link).unwrap();
            assert_eq!((c.requirement, c.prediction), (requirement, model));
        }
        r.value = amount("2.5").unwrap();
        r.uncertainty = amount("0.003").unwrap();
        assert_eq!(
            r.compare(&plan, &link).unwrap().requirement,
            Status::Inconclusive
        );
        r.uncertainty = amount("0.001").unwrap();
        r.actual.load = "1 kΩ".into();
        assert_eq!(
            r.compare(&plan, &link).unwrap().requirement,
            Status::Inconclusive
        );
        r.sample = "unit 1".into();
        assert!(r.compare(&plan, &link).is_err());
        let mut reused = plan.clone();
        reused.fit.push("Unit  2".into());
        assert!(reused.validate().is_err());
    }
}
