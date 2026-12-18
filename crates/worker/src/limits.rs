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
    /// One confined firmware build (`cargo.build`, Ailuros 14): Cargo, every `rustc` it starts
    /// and every build script, together. Measured on the generated ESP32-C3 project (esp-hal
    /// 1.0.0, release, LTO): with two jobs it peaked at 922 MiB and 30 tasks, and where no CPU
    /// share can be delegated Cargo starts one job per core, which peaked at 1.33 GiB and 107
    /// tasks on twelve. Both counts include the target directory's files, which a staging tree on
    /// tmpfs charges to the job. [`Limits::LABORATORY`] (1 GiB, 8 tasks) ends such a build on its
    /// first thread.
    pub const FIRMWARE_BUILD: Limits = Limits {
        memory: 4096 * MIB,
        cores: 2,
        processes: 256,
        wall: Duration::from_secs(1800),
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

/// Whether this job's own staging folder was executable as well as writable.
///
/// It is **not a hold**: nothing is missing when a staging tree is executable, and nothing is
/// gained when it is not. It is a property of the grant the job declared, recorded here so that a
/// reader of an [`Enforcement`] sees it without reading the adapter, the launcher or the shim.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Staging {
    /// Writable and **not** executable: what every worker and every other tool gets. A program
    /// written here cannot be run from here.
    #[default]
    NoExecute,
    /// Writable **and** executable, because the capability named declared
    /// [`runs_what_it_writes`](crate::tool::Adapter::runs_what_it_writes): a compiler that builds
    /// a program into its staging folder and then runs it, which is what a Cargo build script is.
    /// The tree is made fresh for the job and removed when it ends, and every other limit is
    /// unchanged — no network, the same memory, CPU, process and descriptor ceilings, and no path
    /// outside this tree and the job's declared read-only inputs.
    Executable { declared_by: String },
}

impl Staging {
    /// What a reviewer is shown, in words they can act on.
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

/// Whether this job's tool could reach a network at all.
///
/// It is **not a hold** either, and for the same reason [`Staging`] is not one: nothing is missing
/// when a job has no interfaces, and nothing failed when one was given them. It is a property of
/// the grant the capability declared ([`crate::tool::NEEDS_NETWORK`]), recorded here so that a
/// reader of an [`Enforcement`] sees it without reading the adapter, the launcher or the shim.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interfaces {
    /// A network namespace of its own with no interfaces: what every worker and every other tool
    /// gets. There is nothing to connect to, so a dependency that is not already present is named
    /// rather than fetched.
    #[default]
    None,
    /// The job kept this program's network namespace, because the capability named declared
    /// [`needs_network`](crate::tool::Adapter::needs_network): a dependency fetch, which has
    /// nothing to fetch from without one. The same capability declares the other half of the
    /// grant, the filter's socket exception, which [`Enforcement::system_calls`] names. The user
    /// namespace is still unshared and every other limit is unchanged — the same memory, CPU,
    /// process and descriptor ceilings, a staging tree it alone may write, the declared read-only
    /// paths, no `$HOME` and no credential.
    Declared { declared_by: String },
}

impl Interfaces {
    /// What a reviewer is shown, in words they can act on.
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

/// What the kernel held for one worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enforcement {
    pub memory: Hold,
    pub cpu: Hold,
    pub processes: Hold,
    pub files: Hold,
    pub system_calls: Hold,
    pub network: Hold,
    /// Whether the staging tree this job wrote was executable too. A declared property, never a
    /// hold: it is outside [`Enforcement::entries`] on purpose, so that
    /// [`Enforcement::missing`] keeps meaning exactly what it meant before — the limits the
    /// kernel did not hold — and no declared grant can ever read as a failure or hide one.
    pub staging: Staging,
    /// Whether this job's tool could reach a network. A declared property like `staging`, never a
    /// hold: it is outside [`Enforcement::entries`] on purpose. Where it is
    /// [`Interfaces::Declared`] the `network` hold above is honest about what the kernel did —
    /// no namespace was made for this job — and [`Enforcement::missing`] does not count it,
    /// because a grant the capability declared is not a limit that slipped.
    pub interfaces: Interfaces,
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
    ///
    /// The **network** entry is the one thing this skips, and only for a job whose capability
    /// declared that its tool must reach the network ([`Interfaces::Declared`],
    /// [`crate::tool::NEEDS_NETWORK`]): such a job has no namespace of its own because it asked
    /// for none, which is a declared grant and not a limit that slipped. A job that did not
    /// declare it is counted exactly as it always was, and no other entry is ever skipped — so a
    /// grant can neither read as a failure nor hide one.
    pub fn missing(&self) -> Vec<&'static str> {
        self.entries()
            .iter()
            .filter(|(name, hold)| {
                !hold.is_held() && !(*name == "network" && self.interfaces.is_declared())
            })
            .map(|(name, _)| *name)
            .collect()
    }

    /// Confined when every limit is held; otherwise trusted, with what is missing visible.
    ///
    /// Neither declared grant changes that decision — each is a grant, not a missing limit — but
    /// each changes which **kind** of confinement this is, so it reaches the reader through
    /// [`Trust::ConfinedExecutableStaging`] or [`Trust::ConfinedWithNetwork`] rather than being
    /// dropped.
    ///
    /// The two grants are disjoint by declaration: a dependency fetch compiles nothing and a
    /// build has no network, which a test asserts over
    /// [`RUNS_WHAT_IT_WRITES`](crate::tool::RUNS_WHAT_IT_WRITES) and
    /// [`NEEDS_NETWORK`](crate::tool::NEEDS_NETWORK). The arms below still answer for an
    /// enforcement that carries both — the network grant is the louder of the two, so it is the
    /// one named — and [`Enforcement::lines`] prints both whatever this says, so neither is ever
    /// hidden.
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

    /// One line per limit: "memory: cgroup v2 memory.max 64 MiB", then the two declared grants,
    /// which are grants and not limits: "interfaces: reachable, as `cargo.vendor` declares" and
    /// "staging: executable, as `cargo.build` declares".
    ///
    /// The network line reads "granted" rather than "not held" where the capability declared the
    /// grant: the hold's own words still say what the kernel did, and the state word says why
    /// nothing is missing. Every other line is exactly what it always was.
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

/// How far a worker can be trusted (R0517: "use the platform's actual restrictions or label a
/// worker trusted with its capabilities visible").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trust {
    /// Every limit held.
    Confined,
    /// Every limit held, over a staging tree that was executable as well as writable, because the
    /// capability named declared that it compiles a program and then runs it. The same confinement
    /// in every other respect; the difference is stated rather than left for a reader to find.
    ConfinedExecutableStaging { declared_by: String },
    /// Every limit held, in a job that kept this program's network namespace because the
    /// capability named declared that its tool must reach the network — a dependency fetch, which
    /// has nothing to fetch from without one. The same confinement in every other respect: the
    /// user namespace, the ceilings, the staging tree, the declared read-only paths and the
    /// system-call filter are unchanged. The difference is stated rather than left for a reader
    /// to find.
    ConfinedWithNetwork { declared_by: String },
    /// Run as trusted code: these limits were not held.
    Trusted { missing: Vec<&'static str> },
}

impl Trust {
    /// Whether every limit was held — the question this type was made to answer. True for every
    /// confined shape: an executable staging tree and a declared network are grants, not limits
    /// that slipped.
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
            staging: Staging::NoExecute,
            interfaces: Interfaces::None,
        }
    }

    /// The second declared grant, carried exactly like the first: not a missing hold, printed in
    /// the lines, named by the trust.
    #[test]
    fn a_declared_network_is_reported_and_is_never_a_missing_hold() {
        let plain = all(Hold::Kernel("k".into()));
        assert_eq!(plain.trust(), Trust::Confined);
        assert_eq!(plain.lines()[6], "interfaces: none: its own namespace has no interfaces");
        assert_eq!(plain.lines().last().unwrap(), "staging: not executable");

        // What a dependency fetch really looks like: no namespace of its own, because it asked
        // for none, and the hold says exactly that.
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

        // Another missing limit still outranks it, and the network stays uncounted: the grant
        // neither hides a hold that slipped nor adds one of its own.
        let mut broken = granted.clone();
        broken.files = Hold::Missing("no Landlock".into());
        assert_eq!(
            broken.trust(),
            Trust::Trusted {
                missing: vec!["files"]
            }
        );
        assert!(!broken.trust().is_confined());

        // And a job that declared nothing counts a missing network exactly as it always did.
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
        // The limits are the same six, and none of them is missing because of this.
        assert_eq!(declared.missing(), plain.missing());
        assert!(declared.missing().is_empty());
        assert_eq!(declared.entries().len(), 6);
        assert_eq!(
            declared.lines().last().unwrap(),
            "staging: executable, as `cargo.build` declares"
        );
        // Trust still says every limit was held, and says which kind of confinement it was.
        assert!(declared.trust().is_confined());
        assert_eq!(
            declared.trust(),
            Trust::ConfinedExecutableStaging {
                declared_by: "cargo.build".into()
            }
        );
        assert!(declared.trust().words().contains("cargo.build"));
        assert!(declared.trust().words().contains("confined"));

        // A missing limit still outranks it: a declared grant never hides a hold that slipped.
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
