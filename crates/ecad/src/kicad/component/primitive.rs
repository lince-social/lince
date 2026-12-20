//! A native two-terminal symbol. Value belongs to each placement. Initial
//! energy is a separate property and survives changing that value.
use super::{ComponentDraft, DraftProperty, Result};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Primitive {
    Voltage,
    Resistor,
    Capacitor { initial_volts: f64 },
}

impl Primitive {
    pub fn device(self) -> &'static str {
        match self {
            Self::Voltage => "V",
            Self::Resistor => "R",
            Self::Capacitor { .. } => "C",
        }
    }

    pub(super) fn properties(self, properties: &mut Vec<DraftProperty>) {
        let mut add = |key: &str, value: String| {
            properties.push(DraftProperty {
                key: key.into(),
                value,
                hidden: true,
            })
        };
        add("Sim.Device", self.device().into());
        add("Sim.Pins", "1=+ 2=-".into());
        if let Self::Capacitor { initial_volts } = self {
            add("Sim.Params", format!("ic={initial_volts}"));
        }
    }
}

impl ComponentDraft {
    pub fn native_device(&mut self, device: Primitive, nominal: f64) -> Result<()> {
        if !nominal.is_finite()
            || (!matches!(device, Primitive::Voltage) && nominal <= 0.)
            || matches!(device,Primitive::Capacitor{initial_volts} if !initial_volts.is_finite())
        {
            return Err("Set a finite source, initial voltage and positive passive values".into());
        }
        self.nominal = Some(nominal.to_string());
        self.model = None;
        self.primitive = Some(device);
        Ok(())
    }

    pub(super) fn primitive_findings(&self, out: &mut Vec<String>) {
        if self.primitive.is_some()
            && (self.model.is_some()
                || self.pins.len() != 2
                || !["1", "2"].iter().all(|n| {
                    self.pins
                        .iter()
                        .any(|p| p.number == *n && p.stacked_on.is_none())
                }))
        {
            out.push(
                "A native two-terminal model needs pins 1 (+) and 2 (−) and no linked behavior"
                    .into(),
            );
        }
    }
}
