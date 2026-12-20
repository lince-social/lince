//! One physical push-pull pad terminated by a 100 kΩ pulldown.
use crate::{
    BusModel, Circuit, Driver, Logic, OutputStage, Strength,
    dialect::{EVALUATOR, NATIVE_DIALECT},
};
use lince_kernel::Stepping;
use lince_network_solver::{Element, Model};
pub struct Pin(Circuit);
impl Pin {
    /// Give the experiment clock ownership of the pad and its threshold events.
    pub fn into_circuit(self) -> Circuit { self.0 }
    pub fn time_ns(&self) -> u64 {
        self.0.now()
    }
    pub fn new(occurrence: u64) -> Result<Self, String> {
        let model = BusModel {
            authority: occurrence,
            revision: 1,
            reference: 0,
            supply: 1,
            line: 2,
            low_volts: 0.8,
            high_volts: 2.,
            elements: vec![
                Element {
                    id: 1,
                    a: 1,
                    b: 0,
                    model: Model::Voltage { volts: 3.3 },
                },
                Element {
                    id: 2,
                    a: 2,
                    b: 0,
                    model: Model::Resistor { ohms: 100000. },
                },
            ],
            drivers: vec![Driver {
                source: 1,
                stage: OutputStage::PushPull,
                strength: Strength::Strong,
                on_ohms: 20.,
                off_ohms: 1e12,
                initial: Logic::Z,
            }],
        };
        Circuit::new(EVALUATOR, NATIVE_DIALECT, model)
            .map(Self)
            .map_err(|e| format!("{e:?}"))
    }
    pub fn set(&mut self, ns: u64, output: Option<bool>) -> Result<f64, String> {
        let t = ns;
        self.0
            .schedule(
                t,
                1,
                match output {
                    None => Logic::Z,
                    Some(false) => Logic::Low,
                    Some(true) => Logic::High,
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        self.0.advance_to(t);
        if let Some(e) = self.0.failure() {
            return Err(format!("{e:?}"));
        }
        self.0.voltage().map_err(|e| format!("{e:?}"))
    }
}
