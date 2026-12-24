pub mod garden;
pub mod rule;

pub use garden::{CLOCK, GENERATION, Garden, GardenState, Pattern};
pub use rule::{CellRule, Neighbourhood, RuleDef, RuleError, compile};
