//! The app side of FMI 3 Co-Simulation (FMI, "Add a bounded metadata reader to the project adapter
//! and a distinct Co-Simulation job to `crates/worker`. Keep the FMU binary and its state handles
//! inside the worker. Bridge messages to `lince_wire::stepping::Stepping` …").
//!
//! Three parts meet here and nowhere else:
//!
//! | Part | Crate | What it is |
//! | --- | --- | --- |
//! | The metadata | `lince_ailuros_project::fmi::read_fmu` | The archive's description and platforms, read bounded; nothing runs |
//! | The worker | `lince_worker::launcher::Session` | One confined FMI host per model: the binary and every state handle live there |
//! | The domain | `lince_ailuros_project::fmi::FmuDomain` | The model on the master, through the [`Host`] this file implements over the session |
//!
//! [`open`] is what the experiment's *Add external model* control (FMI, the line before this one)
//! calls once the builder has inspected and bound the model; until that control exists nothing in
//! the app calls it, which is why the module allows dead code.
//!
//! **Confined or not at all.** The session is asked for [`Requirement::Confined`]: a model is
//! foreign code, so a kernel that does not hold every limit gets no FMU, and the experiment says
//! the external model is unavailable rather than running it with less.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use lince_ailuros_project::fmi::{
    Binding, Fmu, FmuDomain, Host, HostError, Offered, ReadLimits, Returned, Run, read_fmu,
};
use lince_worker::fmi::{self as worker_fmi, Call, Open, Reply, StateOffer, UnpackLimits};
use lince_worker::launcher::{CallError, Closed, Session};
use lince_worker::{
    Budget, Cancel, Input, Job, Launcher, Limits, MIB, Request, Requirement, SealedBlob,
};

/// What one FMU worker may hold: half a gibibyte, one core, eight processes, an hour of wall time
/// for the whole session.
pub const LIMITS: Limits = Limits {
    memory: 512 * MIB,
    cores: 1,
    processes: 8,
    wall: Duration::from_secs(3600),
};

/// The project's [`Host`] over one confined worker session.
pub struct WorkerHost {
    session: Option<Session>,
    cancel: Arc<Cancel>,
    offered: Offered,
}

impl std::fmt::Debug for WorkerHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerHost")
            .field("open", &self.session.is_some())
            .field("offered", &self.offered)
            .finish_non_exhaustive()
    }
}

fn host_error(error: CallError) -> HostError {
    match error {
        CallError::Refused(why) => HostError::Refused(why),
        CallError::Lost(why) => HostError::Lost(why),
    }
}

impl WorkerHost {
    /// Starts a confined worker for `fmu`, packed in `archive`, and instantiates it there.
    /// `early_return` asks the model for early returns, which the master's checked path accepts.
    pub fn start(
        launcher: &Launcher,
        fmu: &Fmu,
        archive: &[u8],
        budget: &Budget,
        cancel: Arc<Cancel>,
        early_return: bool,
    ) -> Result<(WorkerHost, worker_fmi::Opened), String> {
        let lease = budget
            .reserve(&LIMITS)
            .map_err(|e| format!("no room for another FMU worker: {e:?}"))?;
        let blob = SealedBlob::from_bytes("fmu", archive).map_err(|e| e.to_string())?;
        let request = Request {
            name: fmu.provenance.model_identifier.clone(),
            job: Job::Fmi(Open {
                archive: 0,
                model_identifier: fmu.provenance.model_identifier.clone(),
                instantiation_token: fmu.provenance.instantiation_token.clone(),
                instance_name: fmu.id.clone(),
                state: StateOffer {
                    get_and_set: fmu.capabilities.can_get_and_set_state,
                    serialize: fmu.capabilities.can_get_and_set_state
                        && fmu.capabilities.can_serialize_state,
                },
                early_return_allowed: early_return,
                limits: UnpackLimits::DEFAULT,
            }),
            inputs: vec![Input::Sealed(blob)],
            limits: LIMITS,
            readable: worker_fmi::library_paths(),
            requirement: Requirement::Confined,
        };
        let session = launcher
            .open_fmi(request, lease, &cancel)
            .map_err(|closed: Closed| {
                closed
                    .failure
                    .unwrap_or_else(|| "the FMU worker did not open".to_string())
            })?;
        let opened = session.opened().clone();
        let offered = Offered {
            get_and_set: opened.state.get_and_set,
            serialize: opened.state.serialize,
        };
        Ok((
            WorkerHost {
                session: Some(session),
                cancel,
                offered,
            },
            opened,
        ))
    }

    fn call(&mut self, call: &Call) -> Result<Reply, HostError> {
        let Some(session) = &mut self.session else {
            return Err(HostError::Lost("the FMU session was closed".to_string()));
        };
        session.call(call, &self.cancel).map_err(host_error)
    }

    fn done(&mut self, call: &Call) -> Result<(), HostError> {
        match self.call(call)? {
            Reply::Done => Ok(()),
            other => Err(unexpected(call, &other)),
        }
    }

    fn handle(&mut self, call: &Call) -> Result<u32, HostError> {
        match self.call(call)? {
            Reply::State { handle } => Ok(handle),
            other => Err(unexpected(call, &other)),
        }
    }
}

/// A reply of the wrong kind is the host breaking the protocol: refused, and said.
fn unexpected(call: &Call, reply: &Reply) -> HostError {
    HostError::Refused(format!("the host answered {reply:?} to {call:?}"))
}

impl Host for WorkerHost {
    fn offered(&self) -> Offered {
        self.offered
    }

    fn enter_initialization(&mut self, start_s: f64, stop_s: Option<f64>) -> Result<(), HostError> {
        self.done(&Call::EnterInitialization {
            start: start_s,
            stop: stop_s,
            tolerance: None,
        })
    }

    fn exit_initialization(&mut self) -> Result<(), HostError> {
        self.done(&Call::ExitInitialization)
    }

    fn set_float64(&mut self, references: &[u32], values: &[f64]) -> Result<(), HostError> {
        self.done(&Call::SetFloat64 {
            references: references.to_vec(),
            values: values.to_vec(),
        })
    }

    fn get_float64(&mut self, references: &[u32]) -> Result<Vec<f64>, HostError> {
        let call = Call::GetFloat64 {
            references: references.to_vec(),
        };
        match self.call(&call)? {
            Reply::Values(values) => Ok(values),
            other => Err(unexpected(&call, &other)),
        }
    }

    fn do_step(&mut self, at_s: f64, step_s: f64) -> Result<Returned, HostError> {
        let call = Call::DoStep {
            at: at_s,
            step: step_s,
        };
        match self.call(&call)? {
            Reply::Stepped(stepped) => Ok(Returned {
                last_successful_s: stepped.last_successful,
                early: stepped.early,
                event: stepped.event,
                terminate: stepped.terminate,
            }),
            other => Err(unexpected(&call, &other)),
        }
    }

    fn get_state(&mut self) -> Result<u32, HostError> {
        self.handle(&Call::GetState)
    }

    fn set_state(&mut self, handle: u32) -> Result<(), HostError> {
        self.done(&Call::SetState { handle })
    }

    fn free_state(&mut self, handle: u32) -> Result<(), HostError> {
        self.done(&Call::FreeState { handle })
    }

    fn serialize_state(&mut self, handle: u32) -> Result<Vec<u8>, HostError> {
        let call = Call::SerializeState { handle };
        match self.call(&call)? {
            Reply::Bytes(bytes) => Ok(bytes),
            other => Err(unexpected(&call, &other)),
        }
    }

    fn deserialize_state(&mut self, bytes: &[u8]) -> Result<u32, HostError> {
        self.handle(&Call::DeserializeState {
            bytes: bytes.to_vec(),
        })
    }

    fn terminate(&mut self) -> Result<(), HostError> {
        let Some(session) = self.session.take() else {
            return Ok(());
        };
        let closed = session.close(&self.cancel);
        match closed.failure {
            None => Ok(()),
            Some(why) => Err(HostError::Lost(why)),
        }
    }
}

impl Drop for WorkerHost {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            let _ = session.close(&self.cancel);
        }
    }
}

/// Opens `archive` as a domain of the master: reads its metadata bounded, starts its confined
/// worker, records the binary and platform the worker actually loaded, and negotiates rollback.
/// Without a portable checkpoint the replay recipe goes to `recipes/<model>.replay.jsonl`.
pub fn open(
    launcher: &Launcher,
    archive: &[u8],
    binding: &Binding,
    parameters: std::collections::BTreeMap<String, f64>,
    budget: &Budget,
    cancel: Arc<Cancel>,
    recipes: &Path,
) -> Result<FmuDomain, String> {
    let mut fmu = read_fmu(archive, ReadLimits::DEFAULT).map_err(|e| e.to_string())?;
    let (host, opened) = WorkerHost::start(launcher, &fmu, archive, budget, cancel, true)?;
    fmu.provenance.binary = Some(opened.library.clone());
    let run = Run {
        parameters,
        binary: opened.library,
        platform: opened.platform,
        binary_digest: format!("blake3:{}", opened.library_blake3),
        recipe: recipes.join(format!("{}.replay.jsonl", fmu.provenance.model_identifier)),
    };
    FmuDomain::open(&fmu, binding, Box::new(host), &run).map_err(|e| e.to_string())
}
