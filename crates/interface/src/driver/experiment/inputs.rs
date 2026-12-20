//! The symbol owns nominal values, the selected study owns overrides and
//! the bench clock owns accepted control changes. Never copy one into another.
use super::selected::Sheet;
use lince_ailuros_project::{bench::parse_quantity, session::Session};
use lince_ecad::catalogue::{Unit, parse_value};
use lince_mixed_signal::behavior::{
    Analysis, ControlSpec, Definition, Inputs, OccurrenceKey, Origin, Setting, Supplied,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(crate) fn symbol(unit: &str) -> Option<&'static str> {
    Some(match unit {
        "ohm" => "Ω",
        "volt" => "V",
        "ampere" => "A",
        "henry" => "H",
        "farad" => "F",
        "second" => "s",
        "1" => "",
        _ => return None,
    })
}
/// A KiCad field also admits an engineering value such as 4k7 in its
/// declared type. A different explicit suffix must never be stripped.
pub(super) fn quantity(text: &str, unit: &str) -> Result<f64, String> {
    let wrong = || format!("Expected a finite {unit} value, found {text:?}");
    let suffix = symbol(unit).ok_or_else(wrong)?;
    if let Ok(q) = parse_quantity(text) {
        return if q.unit == suffix && q.value.is_finite() {
            Ok(q.value)
        } else {
            Err(wrong())
        };
    }
    let raw = text.trim();
    if let Ok(v) = raw.parse::<f64>() {
        return v.is_finite().then_some(v).ok_or_else(wrong);
    }
    let declared = match unit {
        "ohm" => Unit::Ohm,
        "farad" => Unit::Farad,
        "henry" => Unit::Henry,
        "volt" => Unit::Volt,
        "ampere" => Unit::Ampere,
        _ => return Err(wrong()),
    };
    parse_value(raw, declared).map_err(|_| wrong())
}

pub(super) type Address = (String, String);

/// Pinned to a symbol occurrence, including the sheet instance for a
/// repeated sheet, and to the model bytes that give this parameter meaning.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Override {
    pub at: Address,
    pub digest: String,
    pub name: String,
    pub unit: String,
    pub value: f64,
    pub measured: Option<String>,
}
const SCHEMA: &str = "ailuros.behavior-inputs/1";
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    schema: String,
    pub study: String,
    pub settings: Vec<Override>,
}
impl Profile {
    pub fn path(name: &str) -> Result<String, String> {
        crate::driver::ailuros_project::studies::name(name)?;
        Ok(format!("experiments/model-inputs/{name}.json"))
    }
    pub fn load(session: &Session, study: &str, create: bool) -> Result<Self, String> {
        let path = Self::path(study)?;
        match session.bytes_of(&path) {
            Some(bytes) => Self::decode(bytes, study),
            None if create => Ok(Self {
                schema: SCHEMA.into(),
                study: study.into(),
                settings: Vec::new(),
            }),
            None => Err(format!(
                "No input study named {study}. Save its settings first."
            )),
        }
    }
    fn decode(bytes: &[u8], study: &str) -> Result<Self, String> {
        if bytes.len() > 256 * 1024 {
            return Err("The behavior input study exceeds 256 KiB.".into());
        }
        let p: Self =
            serde_json::from_slice(bytes).map_err(|e| format!("Behavior inputs · {e}"))?;
        if p.study != study || p.schema != SCHEMA || p.settings.len() > 512 {
            return Err(format!(
                "Unsupported, mismatched or oversized input study {study}"
            ));
        }
        let mut names = BTreeSet::new();
        for o in &p.settings {
            if o.at.0.is_empty()
                || o.at.1.is_empty()
                || o.name.trim().is_empty()
                || !o.value.is_finite()
                || symbol(&o.unit).is_none()
                || o.digest.len() != 64
                || !o.digest.bytes().all(|b| b.is_ascii_hexdigit())
                || o.measured.as_deref().is_some_and(|s| {
                    s.trim().is_empty() || s.len() > 512 || s.chars().any(char::is_control)
                })
                || !names.insert((&o.at, &o.name))
            {
                return Err(format!(
                    "Invalid or duplicate {} on {} · check its occurrence, unit and measurement source.",
                    o.name, o.at.1
                ));
            }
        }
        Ok(p)
    }
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        let mut b = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        b.push(b'\n');
        Self::decode(&b, &self.study)?;
        Ok(b)
    }
    pub fn confirm(&self, linked: &BTreeMap<Address, Binding>) -> Result<(), String> {
        for o in &self.settings {
            let Some(b) = linked.get(&o.at) else {
                return Err(format!(
                    "{} · the occurrence for {} is absent or cannot run. Review this study.",
                    self.study, o.name
                ));
            };
            if b.digest != o.digest
                || !b
                    .definition
                    .parameters
                    .get(&o.name)
                    .is_some_and(|p| p.unit == o.unit && (p.min..=p.max).contains(&o.value))
            {
                return Err(format!(
                    "{} · {} changed model, unit or bounds. Review the occurrence override.",
                    self.study, o.name
                ));
            }
        }
        Ok(())
    }
}

/// The exact starting point for all controls of one occurrence. Keep its
/// original private node assignment, even if one internal node is unused.
pub(super) struct Binding {
    pub file: String,
    pub digest: String,
    pub key: OccurrenceKey,
    pub definition: Arc<Definition>,
    pub base: Inputs,
    pub refused: Option<String>,
}
impl Binding {
    pub fn new(
        file: String,
        digest: String,
        key: OccurrenceKey,
        d: Definition,
        revision: u64,
    ) -> Self {
        let analysis = if d.analyses.contains(&Analysis::Dc) {
            Analysis::Dc
        } else {
            Analysis::Transient
        };
        let base = Inputs::new(&d, revision, analysis);
        Self {
            file,
            digest,
            key,
            definition: Arc::new(d),
            base,
            refused: None,
        }
    }
    /// Bind once to the actual symbol instance. An explicit instance
    /// property wins over the library value for this same field.
    pub fn bind(
        &mut self,
        sheet: &Sheet,
        at: &Address,
        overrides: &BTreeMap<String, f64>,
    ) -> Result<(), String> {
        let (path, uuid) = at;
        let h = &sheet.hierarchy;
        let instance = h
            .symbol(path, uuid)
            .ok_or("The selected symbol is absent.")?;
        self.base.bind_fields(&self.definition, |field, unit| {
            let raw = if field == "Value" {
                &instance.value
            } else {
                let mut matches = instance.properties.iter().filter(|p| p.key == field);
                let value = matches.next();
                if matches.next().is_some() {
                    return Err(format!("Ambiguous property {field}"));
                }
                value
                    .or_else(|| h.library(path, uuid).and_then(|body| body.property(field)))
                    .map(|p| &p.value)
                    .ok_or_else(|| format!("The symbol has no {field} property"))?
            };
            quantity(&h.substitute(path, raw)?, unit)
        })?;
        self.base.overrides = sheet.profile.is_some();
        for (key, &value) in overrides {
            if !self.definition.parameters.contains_key(key) {
                return Err(format!("No numeric parameter {key}"));
            }
            self.base
                .values
                .insert(key.clone(), Supplied::number(value, Origin::Override));
        }
        if let Some(profile) = &sheet.profile {
            for o in profile.settings.iter().filter(|o| &o.at == at) {
                if o.digest != self.digest {
                    continue;
                }
                let parameter = self
                    .definition
                    .parameters
                    .get(&o.name)
                    .ok_or_else(|| format!("Missing parameter {}", o.name))?;
                if parameter.unit != o.unit {
                    return Err(format!("{} changed unit", o.name));
                }
                let origin = match &o.measured {
                    Some(source) => Origin::Measured {
                        source: source.clone(),
                    },
                    None => Origin::Override,
                };
                self.base
                    .values
                    .insert(o.name.clone(), Supplied::number(o.value, origin));
            }
        }
        Ok(())
    }
    pub fn line(
        &self,
        timed: &BTreeMap<String, lince_wire::stepping::Value>,
    ) -> Result<String, String> {
        if let Some(why) = &self.refused {
            return Err(format!("{} · {why}", self.key.occurrence));
        }
        let mut current = self.base.clone();
        for name in self.definition.controls.keys() {
            use lince_wire::stepping::Value;
            if let Some(setting) = timed.get(&format!("{} {name}", self.key.occurrence)) {
                let value = match setting {
                    Value::Real(x) => Supplied::number(*x, Origin::Stimulus),
                    Value::Bool(x) => Supplied::flag(*x, Origin::Stimulus),
                    Value::Int(_) => return Err(format!("{name} changed type.")),
                };
                current.values.insert(name.to_owned(), value);
            }
        }
        let resolved = self
            .definition
            .resolve(&current)
            .map_err(|e| e.to_string())?;
        let mut text = Vec::new();
        for (name, supplied) in resolved.effective {
            let spec = self.definition.parameters.get(&name);
            let unit = spec.map(|s| s.unit.as_str()).or_else(|| {
                match self.definition.controls.get(&name) {
                    Some(ControlSpec::Numeric { unit, .. }) => Some(unit.as_str()),
                    _ => None,
                }
            });
            let value = match supplied.setting {
                Setting::Number(x) => format!("{x} {}", unit.unwrap_or("1")),
                Setting::Flag(b) => b.to_string(),
            };
            let source = match supplied.origin {
                Origin::Default if spec.is_some() => "default".into(),
                Origin::Default => "initial".into(),
                Origin::Component => format!(
                    "component {}",
                    spec.and_then(|p| p.field.as_deref()).unwrap_or("field")
                ),
                Origin::Measured { source } => format!("measured override from {source}"),
                Origin::Override => "occurrence override".into(),
                Origin::Stimulus => "stimulus".into(),
            };
            text.push(format!("{name} = {value} · {source}"));
        }
        for refusal in resolved.refusals {
            text.push(format!("{} · {}", refusal.object, refusal.reason));
        }
        Ok(format!(
            "{} · {} revision {} · {}",
            self.key.occurrence,
            self.definition.id,
            self.definition.revision,
            text.join(" · ")
        ))
    }
}
