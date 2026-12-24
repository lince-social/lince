#![forbid(unsafe_code)]

pub mod acceptance;
pub mod bench;
pub mod bench_devices;
pub mod cables;
pub mod assembly_experiment;
pub mod bindings;
pub mod board_measurements;
pub mod check;
pub mod connectors;
pub mod coupled;
pub mod dependencies;
pub mod endpoints;
pub mod error;
pub mod exchange;
pub mod material_evidence;
pub mod motion;
pub mod fidelity;
pub mod firmware_records;
pub mod fmi;
pub mod jobs;
pub mod ledger;
pub mod logic;
pub mod objects;
pub mod opening;
pub mod parts;
pub mod port_bench;
pub mod power;
pub mod release;
pub mod removals;
pub mod replacement;
pub mod requirements;
pub mod scene;
pub mod schema1;
pub mod service;
pub mod session;
pub mod silicon;
pub mod sources;
pub mod stock;
pub mod structure;
pub mod study;
pub mod system;
pub mod units;

pub use error::Error;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProjectId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RevisionId(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Generation(pub u64);

impl Generation {
    pub const START: Generation = Generation(0);

    pub fn next(self) -> Generation {
        Generation(self.0 + 1)
    }
}

impl std::fmt::Display for ProjectId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::fmt::Display for RevisionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::fmt::Display for Generation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
