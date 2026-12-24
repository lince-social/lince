use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const MIB: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub memory: u64,
    pub cores: u32,
    pub processes: u32,
    pub wall: Duration,
}

impl Limits {
    pub fn summary(&self) -> String {
        format!(
            "Worker limits · {} core(s) · {} MiB · {} tasks · {} s wall",
            self.cores,
            self.memory / MIB,
            self.processes,
            self.wall.as_secs()
        )
    }

    pub const CIRCUIT: Limits = Limits {
        memory: 16 * MIB,
        cores: 1,
        processes: 4,
        wall: Duration::from_secs(60),
    };
    pub const EMULATOR: Limits = Limits {
        memory: 64 * MIB,
        cores: 1,
        processes: 4,
        wall: Duration::from_secs(600),
    };
    pub const IMPORTER: Limits = Limits {
        memory: 256 * MIB,
        cores: 1,
        processes: 4,
        wall: Duration::from_secs(30),
    };
    pub const CAD_KERNEL: Limits = Limits {
        memory: 512 * MIB,
        cores: 1,
        processes: 8,
        wall: Duration::from_secs(120),
    };
    pub const VISION: Limits = Limits {
        memory: 512 * MIB,
        cores: 1,
        processes: 8,
        wall: Duration::from_secs(60),
    };
    pub const LABORATORY: Limits = Limits {
        memory: 1024 * MIB,
        cores: 2,
        processes: 8,
        wall: Duration::from_secs(600),
    };
    pub const FIRMWARE_BUILD: Limits = Limits {
        memory: 4096 * MIB,
        cores: 2,
        processes: 256,
        wall: Duration::from_secs(1800),
    };
    pub const RECONSTRUCTION: Limits = Limits {
        memory: 2048 * MIB,
        cores: 2,
        processes: 8,
        wall: Duration::from_secs(1800),
    };
    pub const CONTINUUM: Limits = Limits {
        memory: 2048 * MIB,
        cores: 2,
        processes: 8,
        wall: Duration::from_secs(1800),
    };
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hold {
    Kernel(String),
    Fallback(String),
    Missing(String),
}

impl Hold {
    pub fn is_held(&self) -> bool {
        !matches!(self, Hold::Missing(_))
    }

    pub fn is_kernel(&self) -> bool {
        matches!(self, Hold::Kernel(_))
    }

    pub fn words(&self) -> &str {
        match self {
            Hold::Kernel(s) | Hold::Fallback(s) | Hold::Missing(s) => s,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Staging {
    #[default]
    NoExecute,
    Executable { declared_by: String },
}

impl Staging {
    pub fn words(&self) -> String {
        match self {
            Staging::NoExecute => "not executable".into(),
            Staging::Executable { declared_by } => {
                format!("executable, as `{declared_by}` declares")
            }
        }
    }

    pub fn is_executable(&self) -> bool {
        matches!(self, Staging::Executable { .. })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interfaces {
    #[default]
    None,
    Declared { declared_by: String },
}

impl Interfaces {
    pub fn words(&self) -> String {
        match self {
            Interfaces::None => "none: its own namespace has no interfaces".into(),
            Interfaces::Declared { declared_by } => {
                format!("reachable, as `{declared_by}` declares")
            }
        }
    }

    pub fn is_declared(&self) -> bool {
        matches!(self, Interfaces::Declared { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enforcement {
    pub memory: Hold,
    pub cpu: Hold,
    pub processes: Hold,
    pub files: Hold,
    pub system_calls: Hold,
    pub network: Hold,
    pub staging: Staging,
    pub interfaces: Interfaces,
}

impl Enforcement {
    pub fn entries(&self) -> [(&'static str, &Hold); 6] {
        [
            ("memory", &self.memory),
            ("cpu", &self.cpu),
            ("processes", &self.processes),
            ("files", &self.files),
            ("system calls", &self.system_calls),
            ("network", &self.network),
        ]
    }

    pub fn missing(&self) -> Vec<&'static str> {
        self.entries()
            .iter()
            .filter(|(name, hold)| {
                !hold.is_held() && !(*name == "network" && self.interfaces.is_declared())
            })
            .map(|(name, _)| *name)
            .collect()
    }

    pub fn trust(&self) -> Trust {
        let missing = self.missing();
        if !missing.is_empty() {
            return Trust::Trusted { missing };
        }
        match (&self.staging, &self.interfaces) {
            (Staging::NoExecute, Interfaces::None) => Trust::Confined,
            (Staging::Executable { declared_by }, Interfaces::None) => {
                Trust::ConfinedExecutableStaging {
                    declared_by: declared_by.clone(),
                }
            }
            (_, Interfaces::Declared { declared_by }) => Trust::ConfinedWithNetwork {
                declared_by: declared_by.clone(),
            },
        }
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .entries()
            .iter()
            .map(|(name, hold)| {
                let granted = *name == "network" && self.interfaces.is_declared();
                let state = match hold {
                    _ if granted => "granted",
                    Hold::Kernel(_) => "held",
                    Hold::Fallback(_) => "held weakly",
                    Hold::Missing(_) => "not held",
                };
                format!("{name}: {state} · {}", hold.words())
            })
            .collect();
        lines.push(format!("interfaces: {}", self.interfaces.words()));
        lines.push(format!("staging: {}", self.staging.words()));
        lines
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trust {
    Confined,
    ConfinedExecutableStaging { declared_by: String },
    ConfinedWithNetwork { declared_by: String },
    Trusted { missing: Vec<&'static str> },
}

impl Trust {
    pub fn is_confined(&self) -> bool {
        !matches!(self, Trust::Trusted { .. })
    }

    pub fn words(&self) -> String {
        match self {
            Trust::Confined => "confined".into(),
            Trust::ConfinedExecutableStaging { declared_by } => {
                format!("confined, with an executable staging tree, as `{declared_by}` declares")
            }
            Trust::ConfinedWithNetwork { declared_by } => {
                format!("confined, with the network reachable, as `{declared_by}` declares")
            }
            Trust::Trusted { missing } => format!("trusted (not held: {})", missing.join(", ")),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Requirement {
    Confined,
    #[default]
    LabelTrusted,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(hold: Hold) -> Enforcement {
        Enforcement {
            memory: hold.clone(),
            cpu: hold.clone(),
            processes: hold.clone(),
            files: hold.clone(),
            system_calls: hold.clone(),
            network: hold,
            staging: Staging::NoExecute,
            interfaces: Interfaces::None,
        }
    }

    #[test]
    fn a_declared_network_is_reported_and_is_never_a_missing_hold() {
        let plain = all(Hold::Kernel("k".into()));
        assert_eq!(plain.trust(), Trust::Confined);
        assert_eq!(plain.lines()[6], "interfaces: none: its own namespace has no interfaces");
        assert_eq!(plain.lines().last().unwrap(), "staging: not executable");

        let mut granted = all(Hold::Kernel("k".into()));
        granted.network = Hold::Missing("no network namespace was made for it".into());
        granted.interfaces = Interfaces::Declared {
            declared_by: "cargo.vendor".into(),
        };
        assert_eq!(granted.missing(), plain.missing());
        assert!(granted.missing().is_empty(), "a grant is not a failed limit");
        assert_eq!(granted.entries().len(), 6);
        assert_eq!(
            granted.lines()[5],
            "network: granted · no network namespace was made for it"
        );
        assert_eq!(
            granted.lines()[6],
            "interfaces: reachable, as `cargo.vendor` declares"
        );
        assert!(granted.trust().is_confined());
        assert_eq!(
            granted.trust(),
            Trust::ConfinedWithNetwork {
                declared_by: "cargo.vendor".into()
            }
        );
        assert!(granted.trust().words().contains("cargo.vendor"));
        assert!(granted.trust().words().contains("confined"));

        let mut broken = granted.clone();
        broken.files = Hold::Missing("no Landlock".into());
        assert_eq!(
            broken.trust(),
            Trust::Trusted {
                missing: vec!["files"]
            }
        );
        assert!(!broken.trust().is_confined());

        let mut undeclared = all(Hold::Kernel("k".into()));
        undeclared.network = Hold::Missing("no namespace".into());
        assert_eq!(undeclared.missing(), vec!["network"]);
        assert_eq!(undeclared.lines()[5], "network: not held · no namespace");
    }

    #[test]
    fn an_executable_staging_tree_is_reported_and_is_never_a_missing_hold() {
        let plain = all(Hold::Kernel("k".into()));
        assert_eq!(plain.trust(), Trust::Confined);
        assert_eq!(plain.lines().last().unwrap(), "staging: not executable");

        let mut declared = all(Hold::Kernel("k".into()));
        declared.staging = Staging::Executable {
            declared_by: "cargo.build".into(),
        };
        assert_eq!(declared.missing(), plain.missing());
        assert!(declared.missing().is_empty());
        assert_eq!(declared.entries().len(), 6);
        assert_eq!(
            declared.lines().last().unwrap(),
            "staging: executable, as `cargo.build` declares"
        );
        assert!(declared.trust().is_confined());
        assert_eq!(
            declared.trust(),
            Trust::ConfinedExecutableStaging {
                declared_by: "cargo.build".into()
            }
        );
        assert!(declared.trust().words().contains("cargo.build"));
        assert!(declared.trust().words().contains("confined"));

        let mut broken = declared.clone();
        broken.network = Hold::Missing("no namespace".into());
        assert_eq!(
            broken.trust(),
            Trust::Trusted {
                missing: vec!["network"]
            }
        );
        assert!(!broken.trust().is_confined());
    }

    #[test]
    fn a_worker_is_confined_only_when_every_limit_is_held() {
        assert_eq!(all(Hold::Kernel("k".into())).trust(), Trust::Confined);
        assert_eq!(all(Hold::Fallback("f".into())).trust(), Trust::Confined);
        let mut some = all(Hold::Kernel("k".into()));
        some.network = Hold::Missing("no namespace".into());
        some.files = Hold::Missing("no Landlock".into());
        assert_eq!(
            some.trust(),
            Trust::Trusted {
                missing: vec!["files", "network"]
            }
        );
        assert_eq!(some.trust().words(), "trusted (not held: files, network)");
        assert_eq!(some.lines()[5], "network: not held · no namespace");
    }

    #[test]
    fn the_importer_ceiling_is_the_architectures() {
        assert_eq!(Limits::IMPORTER.memory, 256 * MIB);
        assert_eq!(Limits::IMPORTER.cores, 1);
        assert_eq!(Limits::CAD_KERNEL.memory, 512 * MIB);
        assert_eq!(Limits::LABORATORY.cores, 2);
    }
}
