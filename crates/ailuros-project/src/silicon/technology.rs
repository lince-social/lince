//! Data-only options for one small single-domain core. A process can
//! select layer, pin and cell identifiers, never a Tcl fragment or path.
use super::{
    process::{Process, View},
    *,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Routing {
    pub power: String,
    pub ground: String,
    pub rail: String,
    pub horizontal: String,
    pub vertical: String,
    pub first: String,
    pub last: String,
    pub clock_buffer: String,
    pub core_space_um: f64,
    pub rail_width_um: f64,
    pub strap_width_um: f64,
    pub strap_pitch_um: f64,
    pub strap_offset_um: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kit {
    /// One micron in integer layout database units.
    pub dbu_per_um: u32,
    pub voltage: [f64; 2],
    pub temperature_c: [f64; 2],
    pub routing: Routing,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Conditions {
    pub corner: String,
    pub voltage: f64,
    pub temperature_c: f64,
    pub process_factor: f64,
    /// Name of the resistance and capacitance model used by OpenRCX.
    pub extraction: String,
}
pub(super) fn token(word: &str) -> bool {
    word.len() <= 128 && lince_mixed_signal::hdl::sv::identifier(word) && !word.contains('$')
}
impl Kit {
    pub fn check(&self) -> Result<(), String> {
        let p = &self.routing;
        for name in [
            &p.power,
            &p.ground,
            &p.rail,
            &p.horizontal,
            &p.vertical,
            &p.first,
            &p.last,
            &p.clock_buffer,
        ] {
            if !token(name) {
                return Err(format!("Use a plain LEF identifier for {name}."));
            }
        }
        if p.power == p.ground
            || p.first == p.last
            || p.rail == p.vertical
            || p.horizontal == p.vertical
            || p.rail == p.horizontal
            || ![
                p.core_space_um,
                p.rail_width_um,
                p.strap_width_um,
                p.strap_pitch_um,
                p.strap_offset_um,
            ]
            .iter()
            .all(|n| (0.0001..=1e5).contains(n))
            || p.strap_pitch_um <= 2. * p.strap_width_um
            || p.strap_offset_um >= p.strap_pitch_um
        {
            return Err("Supply separate power pins, routing layers, rail and upper strap dimensions in µm.".into());
        }
        if self.dbu_per_um == 0
            || self.dbu_per_um > 1_000_000
            || !self.voltage.iter().all(|v| (0.01..=100.).contains(v))
            || !self
                .temperature_c
                .iter()
                .all(|v| (-273.15..=500.).contains(v))
            || self.voltage[0] > self.voltage[1]
            || self.temperature_c[0] > self.temperature_c[1]
        {
            return Err(
                "Give the kit's integer units per micron and ordered operating limits.".into(),
            );
        }
        Ok(())
    }
    pub fn read(s: &Session, p: &Process, c: &Selection) -> Result<Self, String> {
        let kit: Self = decode(text(s, &p.asset(c, View::Kit)?.member)?.as_bytes())?;
        kit.check()?;
        Ok(kit)
    }
}
fn attribute<'a>(library: &'a str, key: &str) -> Result<&'a str, String> {
    let mut matches = library.lines().filter_map(|l| {
        l.trim()
            .strip_prefix(key)?
            .trim_start()
            .strip_prefix(':')?
            .split_once(';')
            .map(|(v, _)| v.trim().trim_matches('"'))
    });
    let v = matches
        .next()
        .ok_or_else(|| format!("Supply Liberty {key}."))?;
    if matches.next().is_some() {
        return Err(format!("Select one Liberty library with one {key}."));
    }
    Ok(v)
}
/// SDC pin loads use the active Liberty unit. Require one explicit
/// declaration so all corners can use the same physical load in fF.
pub(super) fn load_unit_ff(library: &str) -> Result<f64, String> {
    let error = "Declare one Liberty capacitive_load_unit with a positive scale and ff or pf.";
    let mut rows = library
        .lines()
        .filter_map(|line| line.trim().strip_prefix("capacitive_load_unit"));
    let row = rows.next().ok_or(error)?;
    if rows.next().is_some() {
        return Err(error.into());
    }
    let (scale, unit) = row
        .trim_start()
        .strip_prefix('(')
        .and_then(|s| s.split_once(')'))
        .filter(|(_, tail)| tail.trim_start().starts_with(';'))
        .and_then(|(v, _)| v.split_once(','))
        .ok_or(error)?;
    let scale = scale.trim().parse::<f64>().map_err(|_| error)?;
    let mult = match unit.trim().trim_matches('"') {
        "ff" => 1.,
        "pf" => 1000.,
        _ => return Err(error.into()),
    };
    if !(1e-6..=1e6).contains(&scale) {
        return Err(error.into());
    }
    Ok(scale * mult)
}
impl Conditions {
    pub fn check(&self, k: &Kit, library: &str) -> Result<(), String> {
        k.check()?;
        campaign::name(&self.corner)?;
        campaign::name(&self.extraction)?;
        if !(k.voltage[0]..=k.voltage[1]).contains(&self.voltage)
            || !(k.temperature_c[0]..=k.temperature_c[1]).contains(&self.temperature_c)
            || !(0.0001..=1e4).contains(&self.process_factor)
        {
            return Err(format!("{} exceeds the kit's operating area.", self.corner));
        }
        load_unit_ff(library)?;
        if attribute(library, "time_unit")?.replace(' ', "") != "1ns" {
            return Err("Use the reviewed 1 ns Liberty time unit for this clock.".into());
        }
        for (key, x) in [
            ("nom_process", self.process_factor),
            ("nom_voltage", self.voltage),
            ("nom_temperature", self.temperature_c),
        ] {
            if attribute(library, key)?.parse::<f64>().ok() != Some(x) {
                return Err(format!("{} differs from the Liberty {key}.", self.corner));
            }
        }
        Ok(())
    }
    pub fn read(
        s: &Session,
        p: &Process,
        c: &Selection,
        k: &Kit,
        name: &str,
    ) -> Result<Self, String> {
        let corner = p
            .corners
            .get(name)
            .ok_or_else(|| format!("Unknown corner {name}."))?;
        let conditions: Self = decode(text(s, &p.assets[&corner.conditions].member)?.as_bytes())?;
        if conditions.corner != name
            || conditions.voltage != corner.voltage
            || conditions.temperature_c != corner.temperature_c
            || p.assets.get(&conditions.extraction) != Some(p.asset(c, View::Extraction)?)
        {
            return Err(format!(
                "Bind {name} to its exact PVT and selected extraction model."
            ));
        }
        conditions.check(k, text(s, &p.assets[&corner.liberty].member)?)?;
        Ok(conditions)
    }
}
