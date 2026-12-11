//! What a worker may use, and what the kernel actually held.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// One mebibyte.
pub const MIB: u64 = 1024 * 1024;

/// A worker's limits: resident memory, a share of cores, tasks (processes and threads) and wall
/// time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Bytes of memory (cgroup `memory.max`; no swap).
    pub memory: u64,
    /// Whole cores (cgroup `cpu.max`).
    pub cores: u32,
    /// Tasks: the worker, its threads and what it starts (cgroup `pids.max`).
    pub processes: u32,
    /// Wall time from dispatch to the answer.
    pub wall: Duration,
}

impl Limits {
    /// Record the requested resource ceiling separately from observed use.
    pub fn summary(&self) -> String {
        format!(
            "Worker limits · {} core(s) · {} MiB · {} tasks · {} s wall",
            self.cores,
            self.memory / MIB,
            self.processes,
            self.wall.as_secs()
        )
    }

    /// The ceilings of the architecture's "Worker ceilings" table, by cluster. They are estimates:
    /// the first stage of each cluster replaces its ceiling with a measured cap; raising one is an
    /// owner decision. Task counts and wall times are this crate's starting values.
    ///
    /// One circuit solve group (071–075, 117–121).
    pub const CIRCUIT: Limits = Limits {
        memory: 16 * MIB,
        cores: 1,
        processes: 4,
        wall: Duration::from_secs(60),
    };
    /// A microcontroller emulator (122–123).
    pub const EMULATOR: Limits = Limits {
        memory: 64 * MIB,
        cores: 1,
        processes: 4,
        wall: Duration::from_secs(600),
    };
    /// The importer of one foreign file (058a, 076, 113); its guest also has a fuel limit.
    pub const IMPORTER: Limits = Limits {
        memory: 256 * MIB,
        cores: 1,
        processes: 4,
        wall: Duration::from_secs(30),
    };
    /// A CAD kernel worker (059–065).
    pub const CAD_KERNEL: Limits = Limits {
        memory: 512 * MIB,
        cores: 1,
        processes: 8,
        wall: Duration::from_secs(120),
    };
    /// Vision inference (095–098).
    pub const VISION: Limits = Limits {
        memory: 512 * MIB,
        cores: 1,
        processes: 8,
        wall: Duration::from_secs(60),
    };
    /// A laboratory method (135, 149–153).
    pub const LABORATORY: Limits = Limits {
        memory: 1024 * MIB,
        cores: 2,
        processes: 8,
        wall: Duration::from_secs(600),
    };
    /// Reconstruction on the laptop (090, 099).
    pub const RECONSTRUCTION: Limits = Limits {
        memory: 2048 * MIB,
        cores: 2,
        processes: 8,
        wall: Duration::from_secs(1800),
    };
    /// A continuum study (145–148, 154–161).
    pub const CONTINUUM: Limits = Limits {
        memory: 2048 * MIB,
        cores: 2,
        processes: 8,
        wall: Duration::from_secs(1800),
    };
}

/// Whether one limit is held, and by what.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hold {
    /// Held by the kernel mechanism named.
    Kernel(String),
    /// Held by a weaker mechanism (a resource limit of the process): named, with what it misses.
    Fallback(String),
    /// Not held, and why.
    Missing(String),
}

impl Hold {
    pub fn is_held(&self) -> bool {
        !matches!(self, Hold::Missing(_))
    }

    pub fn is_kernel(&self) -> bool {
        matches!(self, Hold::Kernel(_))
    }

    /// The mechanism or the reason, in words.
    pub fn words(&self) -> &str {
        match self {
            Hold::Kernel(s) | Hold::Fallback(s) | Hold::Missing(s) => s,
        }
    }
}

/// What the kernel held for one worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enforcement {
    pub memory: Hold,
    pub cpu: Hold,
    pub processes: Hold,
    pub files: Hold,
    pub system_calls: Hold,
    pub network: Hold,
}

impl Enforcement {
    /// Each limit by name.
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

    /// The limits not held.
    pub fn missing(&self) -> Vec<&'static str> {
        self.entries()
            .iter()
            .filter(|(_, hold)| !hold.is_held())
            .map(|(name, _)| *name)
            .collect()
    }

    /// Confined when every limit is held; otherwise trusted, with what is missing visible.
    pub fn trust(&self) -> Trust {
        let missing = self.missing();
        if missing.is_empty() {
            Trust::Confined
        } else {
            Trust::Trusted { missing }
        }
    }

    /// One line per limit: "memory: cgroup v2 memory.max 64 MiB".
    pub fn lines(&self) -> Vec<String> {
        self.entries()
            .iter()
            .map(|(name, hold)| {
                let state = match hold {
                    Hold::Kernel(_) => "held",
                    Hold::Fallback(_) => "held weakly",
                    Hold::Missing(_) => "not held",
                };
                format!("{name}: {state} · {}", hold.words())
            })
            .collect()
    }
}

/// How far a worker can be trusted (R0517: "use the platform's actual restrictions or label a
/// worker trusted with its capabilities visible").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trust {
    /// Every limit held.
    Confined,
    /// Run as trusted code: these limits were not held.
    Trusted { missing: Vec<&'static str> },
}

impl Trust {
    pub fn words(&self) -> String {
        match self {
            Trust::Confined => "confined".into(),
            Trust::Trusted { missing } => format!("trusted (not held: {})", missing.join(", ")),
        }
    }
}

/// What a caller requires before a job runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Requirement {
    /// Every limit held, or the job is refused.
    Confined,
    /// Run, and label the worker trusted when a limit is not held.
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
        }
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
