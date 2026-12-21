//! Project records for independently revisioned component assets. Physical
//! readings live with the measured serial. Only a supplier specification
//! can be used as a family or variant acceptance limit.
use super::{ArtifactKind, Permission, Rights};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const SCHEMA: &str = "ailuros.component/1";
pub const PREFIX: &str = "electronics/components/";
pub const SUFFIX: &str = ".component.json";
pub fn path(id: &str) -> Result<String, String> {
    if id.is_empty()
        || id.len() > 96
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(
            "Use letters, numbers, hyphens or underscores for a component record name".into(),
        );
    }
    Ok(format!("{PREFIX}{id}{SUFFIX}"))
}
fn field(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= 1024
        && !text.contains([';', '|'])
        && !text.chars().any(char::is_control)
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Availability {
    Stock(u32),
    Unknown,
    Discontinued,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Order {
    pub code: String,
    pub package: String,
    pub available: Availability,
    pub source: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Bound {
    Nominal,
    Minimum,
    Maximum,
}
impl Bound {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nominal => "nominal",
            Self::Minimum => "min",
            Self::Maximum => "max",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rating {
    /// None covers the family. An order code narrows a supplier declaration.
    pub variant: Option<String>,
    pub quantity: String,
    pub bound: Bound,
    pub value: f64,
    pub unit: String,
    /// Symmetric absolute half-width in the displayed unit, if stated.
    pub tolerance: Option<f64>,
    pub conditions: String,
    pub source: String,
}
impl Rating {
    /// Preserve the supplier spelling while comparing in coherent units.
    pub fn interval(&self) -> Result<(&'static str, [f64; 2]), String> {
        let unit = self.unit.as_str();
        let (dimension, scale, divisor, offset) = if unit == "°C" || unit == "degC" {
            ("K", 1., 1., 273.15)
        } else {
            let mut resolved = None;
            // Divide by an integer for submultiples. A pre-rounded reciprocal makes
            // a 3300 mV limit larger than the same 3.3 V declaration.
            for (prefix, factor, divisor) in [
                ("", 1., 1.),
                ("p", 1., 1e12),
                ("n", 1., 1e9),
                ("µ", 1., 1e6),
                ("u", 1., 1e6),
                ("m", 1., 1e3),
                ("k", 1e3, 1.),
                ("M", 1e6, 1.),
                ("G", 1e9, 1.),
            ] {
                let Some(base) = unit.strip_prefix(prefix) else {
                    continue;
                };
                let base = match base {
                    "Ohm" | "ohm" | "Ω" => "Ω",
                    x => x,
                };
                if let Some(u) = [
                    "V", "A", "W", "Ω", "F", "H", "Hz", "s", "K", "J", "C", "m", "g", "N", "Pa",
                    "rad", "lm", "cd", "B", "bit", "bit/s", "V/s", "V/µs", "K/W", "ppm/K", "dB",
                    "%", "1",
                ]
                .into_iter()
                .find(|&v| v == base)
                {
                    resolved = Some((u, factor, divisor, 0.));
                    break;
                }
            }
            resolved.ok_or_else(|| {
                format!(
                    "Unsupported unit {unit}. State a supported physical unit for {}",
                    self.quantity
                )
            })?
        };
        let half = self.tolerance.unwrap_or(0.);
        let interval = [self.value - half, self.value + half].map(|v| v * scale / divisor + offset);
        if half < 0. || interval.iter().any(|v| !v.is_finite()) {
            return Err("A rating must be finite with nonnegative tolerance".into());
        }
        Ok((dimension, interval))
    }
    pub fn applies(&self, code: &str) -> bool {
        self.variant.as_deref().is_none_or(|id| id == code)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub kind: ArtifactKind,
    pub path: String,
    pub digest: Option<String>,
    pub revision: String,
    pub attribution: String,
    pub evidence: String,
    pub rights: Rights,
    pub modify: Permission,
    pub manufacture: Permission,
}
impl Asset {
    pub fn terms(&self) -> String {
        format!(
            "{} {} · {} · {} · modify {} · manufacture {} · {}",
            self.kind.name(),
            self.revision,
            self.attribution,
            self.rights.describe(),
            self.modify.says(),
            self.manufacture.says(),
            self.evidence
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub serial: String,
    pub slot: String,
    pub at: u64,
    pub quantity: String,
    pub value: String,
    pub unit: String,
    pub source: String,
    pub conditions: String,
    pub uncertainty: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub schema: String,
    pub id: String,
    pub symbol: String,
    pub family: String,
    pub revision: String,
    pub manufacturer: String,
    pub reference: String,
    pub function: String,
    pub orders: Vec<Order>,
    pub ratings: Vec<Rating>,
    pub measured: Vec<Observation>,
    pub assets: Vec<Asset>,
}
impl Record {
    pub fn read(file: &str, bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 1024 * 1024 {
            return Err("Component record exceeds one MiB".into());
        }
        let r: Self = serde_json::from_slice(bytes).map_err(|e| format!("{file} · {e}"))?;
        if r.schema != SCHEMA || path(&r.id)? != file {
            return Err(format!("Review component identity in {file}"));
        }
        r.check()?;
        Ok(r)
    }
    pub fn asset(&self, kind: ArtifactKind) -> Option<&Asset> {
        self.assets.iter().find(|a| a.kind == kind)
    }
    pub fn order(&self, id: &str) -> Result<&Order, String> {
        self.orders
            .iter()
            .find(|o| o.code == id)
            .ok_or_else(|| format!("{} has no variant {id}", self.id))
    }
    pub fn check(&self) -> Result<(), String> {
        path(&self.id)?;
        if self.schema != SCHEMA
            || ![
                &self.symbol,
                &self.family,
                &self.revision,
                &self.manufacturer,
                &self.reference,
                &self.function,
            ]
            .into_iter()
            .all(|s| field(s))
        {
            return Err(
                "Name the family, revision, symbol, manufacturer, maker reference and function"
                    .into(),
            );
        }
        if self.orders.len() > 256
            || self.ratings.len() > 512
            || self.measured.len() > 512
            || self.assets.len() > 4
        {
            return Err("Split this record into smaller component families".into());
        }
        let mut codes = BTreeSet::new();
        for o in &self.orders {
            if !field(&o.package)
                || !field(&o.code)
                || !field(&o.source)
                || o.code == "*"
                || !codes.insert(&o.code)
            {
                return Err(format!(
                    "Give a distinct order code, package and availability source for {}",
                    o.code
                ));
            }
        }
        let mut rated = BTreeSet::new();
        for r in &self.ratings {
            if let Some(code) = &r.variant {
                self.order(code)?;
            }
            if !field(&r.quantity)
                || !field(&r.conditions)
                || !field(&r.source)
                || !rated.insert((&r.variant, &r.quantity, r.bound, &r.conditions))
            {
                return Err(format!(
                    "Each limit needs a quantity, unique operating conditions and source · {}",
                    r.quantity
                ));
            }
            r.interval()?;
        }
        let mut observed = BTreeSet::new();
        for m in &self.measured {
            if m.at == 0
                || !observed.insert((&m.serial, &m.slot, m.at, &m.quantity))
                || !m.value.parse::<f64>().is_ok_and(f64::is_finite)
                || (m.uncertainty != "?"
                    && !m
                        .uncertainty
                        .parse::<f64>()
                        .is_ok_and(|v| v.is_finite() && v >= 0.))
                || ![
                    &m.serial,
                    &m.slot,
                    &m.quantity,
                    &m.value,
                    &m.unit,
                    &m.source,
                    &m.conditions,
                    &m.uncertainty,
                ]
                .into_iter()
                .all(|s| field(s))
            {
                return Err("A measurement needs its serial, installation, reading, conditions and evidence".into());
            }
        }
        let mut seen = BTreeSet::new();
        for a in &self.assets {
            if !seen.insert(a.kind.name())
                || ![&a.path, &a.revision, &a.attribution, &a.evidence]
                    .into_iter()
                    .all(|s| field(s))
                || a.digest
                    .as_ref()
                    .is_some_and(|v| v.len() != 64 || !v.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(format!(
                    "Review revision, attribution and permissions for {}",
                    a.kind.name()
                ));
            }
        }
        if self
            .asset(ArtifactKind::Symbol)
            .and_then(|a| a.digest.as_ref())
            .is_none()
        {
            return Err("The accepted symbol is missing".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ratings_keep_their_units_and_scope() {
        let mut r = Rating {
            variant: Some("0402".into()),
            quantity: "power".into(),
            bound: Bound::Maximum,
            value: 250.,
            unit: "mW".into(),
            tolerance: Some(10.),
            conditions: "25 °C".into(),
            source: "table 3".into(),
        };
        let (u, [lo, hi]) = r.interval().unwrap();
        assert_eq!(u, "W");
        assert!((lo - 0.24).abs() < 1e-12 && (hi - 0.26).abs() < 1e-12);
        assert!(!r.applies("0603"));
        r.variant = None;
        assert!(r.applies("0603"));
        r.quantity = "supply voltage".into();
        r.value = 3350.;
        r.tolerance = Some(50.);
        r.unit = "mV".into();
        assert_eq!(r.interval().unwrap(), ("V", [3.3, 3.4]));
        r.unit = "mQQ".into();
        assert!(r.interval().is_err());
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub part: Vec<String>,
    pub assets: Vec<String>,
    pub blocked: Vec<String>,
}
impl Assessment {
    pub fn compare(
        old: &Record,
        from: &str,
        new: &Record,
        to: &str,
        needed: usize,
    ) -> Result<Self, String> {
        let mut review = Self::default();
        let a = old.order(from)?;
        let b = new.order(to)?;
        review.part.push(format!(
            "{} {} ({}) → {} {} ({}) · {} units · {:?} · {}",
            old.manufacturer,
            from,
            a.package,
            new.manufacturer,
            to,
            b.package,
            needed,
            b.available,
            b.source
        ));
        if old.function != new.function {
            review.blocked.push(format!(
                "Function {} differs from {}",
                old.function, new.function
            ))
        } else {
            review.part.push(format!("Function {}", old.function))
        }
        match b.available {
            Availability::Stock(q) if (q as usize) < needed => review
                .blocked
                .push(format!("Only {q} of {needed} parts available")),
            Availability::Discontinued => review.blocked.push(format!("{to} retired")),
            Availability::Unknown => review
                .part
                .push("Stock unknown. Confirm supply before purchase".into()),
            _ => {}
        }
        for x in old.ratings.iter().filter(|r| r.applies(from)) {
            let (dim, band) = x.interval()?;
            let applicable = new
                .ratings
                .iter()
                .filter(|y| {
                    y.applies(to)
                        && x.quantity == y.quantity
                        && x.bound == y.bound
                        && x.conditions == y.conditions
                })
                .collect::<Vec<_>>();
            if applicable.is_empty() {
                review.blocked.push(format!(
                    "No {} {} at {} for {to}",
                    x.quantity,
                    x.bound.label(),
                    x.conditions
                ));
                continue;
            }
            for y in applicable {
                let (unit, candidate) = y.interval()?;
                let description = format!(
                    "{} {} at {} · {} {} {:?} ({}) → {} {} {:?} ({})",
                    x.quantity,
                    x.bound.label(),
                    x.conditions,
                    x.value,
                    x.unit,
                    x.tolerance,
                    x.source,
                    y.value,
                    y.unit,
                    y.tolerance,
                    y.source
                );
                let supported = unit == dim
                    && match x.bound {
                        Bound::Maximum => candidate[0] >= band[0],
                        Bound::Minimum => candidate[1] <= band[1],
                        Bound::Nominal => {
                            candidate[0] >= band[0]
                                && candidate[1] <= band[1]
                                && (x.tolerance.is_none() || y.tolerance.is_some())
                        }
                    };
                if supported {
                    review.part.push(description)
                } else {
                    review
                        .blocked
                        .push(format!("Limit mismatch · {description}"))
                }
            }
        }
        if old.ratings.iter().all(|x| !x.applies(from)) {
            review.part.push("No supplier envelope recorded. Individual readings cannot establish interchangeability".into())
        }
        for k in [
            ArtifactKind::Symbol,
            ArtifactKind::Footprint,
            ArtifactKind::Model3d,
            ArtifactKind::Simulation,
        ] {
            let old = old.asset(k);
            let new = new.asset(k);
            let describe = |v: Option<&Asset>| {
                v.map(|a| format!("{} · {}", a.path, a.terms()))
                    .unwrap_or_else(|| "absent".into())
            };
            let status = match (old, new) {
                (Some(a), Some(b)) if a.digest == b.digest && a.revision == b.revision => {
                    "same revision"
                }
                (None, None) => "unavailable",
                _ => "changed",
            };
            review.assets.push(format!(
                "{} · {status} · {} → {}",
                k.name(),
                describe(old),
                describe(new)
            ));
            if let Some(a) = new {
                if a.digest.is_some() && a.rights.local_use != Permission::Allowed {
                    review.blocked.push(format!(
                        "{} needs evidence of permission for local use",
                        k.name()
                    ))
                }
                if a.rights.redistribute != Permission::Allowed {
                    review
                        .part
                        .push(format!("Exclude {} from shared copies", k.name()))
                }
                if a.manufacture != Permission::Allowed {
                    review.part.push(format!(
                        "No manufacturing permission established for {}",
                        k.name()
                    ))
                }
            }
        }
        Ok(review)
    }
}
