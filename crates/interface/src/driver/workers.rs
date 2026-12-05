//! The Laboratory's "Workers" (stage 058a): two of fixture B53's jobs, started from this program
//! as bounded workers (`<this program> bounded-worker`, `lince_worker`), each stopped at its limit
//! with its reason. "Greedy worker" allocates past a 64 MiB cap; "Endless guest" is a
//! WebAssembly loop without end, stopped at its fuel limit. Nothing of the user's is read: the
//! workers' staging folders are in the temporary directory and removed with them.

use std::path::Path;
use std::time::Duration;

use lince_worker::guest::{GuestLimits, modules};
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, Launcher, Limits, MIB, Probe, Report, Request,
    Requirement, SealedBlob,
};

/// A job the Workers page starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Showcase {
    Greedy,
    Endless,
}

/// The page's jobs, in order.
pub const SHOWCASES: [Showcase; 2] = [Showcase::Greedy, Showcase::Endless];

/// The endless guest's fuel: a few tenths of a second of the in-tree runner.
const FUEL: u64 = 20_000_000;

impl Showcase {
    /// The button's label, and the start of the status line.
    pub fn label(self) -> &'static str {
        match self {
            Showcase::Greedy => "Greedy worker",
            Showcase::Endless => "Endless guest",
        }
    }
}

/// Runs `which` to its end on the calling thread, which must outlive the worker: the status line
/// ("Greedy worker: stopped at its memory limit") and the report's other lines.
pub fn run(which: Showcase) -> (String, Vec<String>) {
    let scratch =
        std::env::temp_dir().join(format!("lince-laboratory-workers-{}", std::process::id()));
    let report = start(which, &scratch);
    let _ = std::fs::remove_dir(&scratch);
    match report {
        Ok(report) => (
            format!("{}: {}", which.label(), report.outcome.words()),
            report.lines().into_iter().skip(1).collect(),
        ),
        Err(why) => (format!("{}: {why}", which.label()), Vec::new()),
    }
}

fn start(which: Showcase, scratch: &Path) -> Result<Report, String> {
    let launcher = Launcher::this_program(scratch)
        .map_err(|e| format!("this program's file was not found: {e}"))?;
    let (job, inputs, limits) = match which {
        Showcase::Greedy => (
            Job::Probe(Probe::Allocate {
                step: 4 * MIB,
                ceiling: 1024 * MIB,
            }),
            Vec::new(),
            Limits {
                memory: 64 * MIB,
                cores: 1,
                processes: 4,
                wall: Duration::from_secs(20),
            },
        ),
        Showcase::Endless => {
            let module = SealedBlob::from_bytes("endless-guest", modules::ENDLESS)
                .map_err(|e| format!("its module could not be sealed: {e}"))?;
            (
                Job::Guest {
                    module: 0,
                    entry: "main".into(),
                    limits: GuestLimits {
                        fuel: FUEL,
                        memory: 16 * MIB,
                    },
                },
                vec![Input::Sealed(module)],
                Limits {
                    memory: 64 * MIB,
                    cores: 1,
                    processes: 4,
                    wall: Duration::from_secs(30),
                },
            )
        }
    };
    let lease = Budget::new(limits.memory, limits.cores)
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
    let cancel = Cancel::new().map_err(|e| format!("its cancellation: {e}"))?;
    let request = Request {
        name: which.label().replace(' ', "-").to_lowercase(),
        job,
        inputs,
        limits,
        readable: Vec::new(),
        requirement: Requirement::LabelTrusted,
    };
    Ok(launcher.run(request, lease, &cancel, &mut Discard))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_offers_the_two_jobs_of_the_stage_card() {
        let labels: Vec<&str> = SHOWCASES.iter().map(|s| s.label()).collect();
        assert_eq!(labels, ["Greedy worker", "Endless guest"]);
    }
}
