//! An FMU on the master: the Co-Simulation messages of an FMI host bridged to
//! [`lince_kernel::Stepping`] (FMI, "Bridge messages to `lince_wire::stepping::Stepping` … Negotiate
//! state capture before allowing rollback. Persist a replay recipe when a portable checkpoint is
//! unavailable.").
//!
//! **General, not Ailuros's.** [`FmuDomain`] knows a description ([`Fmu`]), a binding
//! ([`Binding`]) and a [`Host`] — the transport to a confined worker that holds the model. It
//! knows no assembly, no housing and no board. The worker is `lince-worker`'s FMI host, reached
//! through the app's glue; this crate never starts a process, so the transport is a trait, and a
//! test can stand a deterministic model behind it.
//!
//! **What the master sees.** One port per bound variable, named as the variable, typed in the SI
//! dimension of its declared unit; a unit that is not an SI base expression is refused, never
//! scaled. Feedthrough comes from the declared dependencies, conservatively when they are absent.
//! The domain is due at each point of its communication schedule.
//!
//! **Time is checked at the boundary.** Lince nanoseconds become FMI seconds through
//! [`super::to_fmi_seconds`] and nowhere else; the time the model reports is checked with
//! [`super::accept_step`] before anything is accepted. A step that comes back short **with** an early
//! return is reported through [`Stepping::early_return`], so the master's checked path rolls the
//! peers back and agrees on that boundary; a step that comes back short **without** one, past the
//! point, or not at all is a failure ([`Stepping::advance_failure`]). A fixed-step model is
//! never asked to end a step off its schedule. An unmet communication point is never reported as
//! reached, and a lost worker is never a step that happened.
//!
//! **Rollback is negotiated, not assumed** ([`Capture`]). At opening the description's flags are
//! read, the host says what it actually serves, and the round trip is tried: capture, restore and
//! compare time and port values across a real step. Only then does a snapshot carry a handle.
//! An independent worker also has to restore a serialized state for [`Capture::Durable`]. A handle
//! stays in the worker and is never treated as portable bytes.
//!
//! **Without a portable checkpoint, a replay recipe is persisted** ([`FmuDomain::open`]'s
//! `recipe`): one JSON line for the model, its digest, binary, platform, ports, parameters,
//! origin and schedule, then one line per input set, step, early return, restore and failure,
//! appended as they happen. A run that cannot go back can be run again from it.

mod portable;
mod verification;
pub use verification::RuntimeProbe;

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use lince_kernel::units::unit;
use lince_kernel::{
    Advanced, Clock, Dim, Port, PortId, Snapshot, StepError, Stepping, Time, Ty, Value,
};

use super::{Binding, Causality, Feedthrough, Fmu, FmuKind, clock};
use crate::Error;

/// Why a host call did not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostError {
    /// The host or the model refused the call; the worker is still there.
    Refused(String),
    /// The worker is gone. Nothing was reached.
    Lost(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::Refused(why) => write!(f, "the model refused: {why}"),
            HostError::Lost(why) => write!(f, "the FMU worker was lost: {why}"),
        }
    }
}

/// What one `fmi3DoStep` returned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Returned {
    /// The time the model reports it reached, in FMI seconds.
    pub last_successful_s: f64,
    /// `earlyReturn`.
    pub early: bool,
    /// `eventHandlingNeeded`.
    pub event: bool,
    /// `terminateSimulation`.
    pub terminate: bool,
}

/// The state capture a host serves for this model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offered {
    /// Get, set and free a state inside the worker.
    pub get_and_set: bool,
    /// Turn a state into bytes and back.
    pub serialize: bool,
}

/// The transport to one instantiated model in a confined worker: one call, one answer. The
/// model, its library and its states never cross it; a state is a number the host keeps.
pub trait Host: Send {
    /// The state capture the host serves (what the description declares and the library exports).
    fn offered(&self) -> Offered;
    fn enter_initialization(&mut self, start_s: f64, stop_s: Option<f64>)
    -> Result<(), HostError>;
    fn exit_initialization(&mut self) -> Result<(), HostError>;
    fn set_float64(&mut self, references: &[u32], values: &[f64]) -> Result<(), HostError>;
    fn get_float64(&mut self, references: &[u32]) -> Result<Vec<f64>, HostError>;
    fn do_step(&mut self, at_s: f64, step_s: f64) -> Result<Returned, HostError>;
    fn get_state(&mut self) -> Result<u32, HostError>;
    fn set_state(&mut self, handle: u32) -> Result<(), HostError>;
    fn free_state(&mut self, handle: u32) -> Result<(), HostError>;
    fn serialize_state(&mut self, handle: u32) -> Result<Vec<u8>, HostError>;
    fn deserialize_state(&mut self, bytes: &[u8]) -> Result<u32, HostError>;
    fn terminate(&mut self) -> Result<(), HostError>;
}

/// What rollback this model takes part in, as negotiated at opening.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all="lowercase",deny_unknown_fields)]
pub enum Capture {
    /// Capture and restoration were declared, served and tried: the master may roll it back.
    /// The handle is process local.
    Live,
    /// Also serialized and read back identical: a checkpoint survives the worker.
    Durable,
    /// It cannot go back; a peer's early return or a failed point that needs it to is refused.
    /// The replay recipe stands in for a checkpoint.
    None {
        /// Which flag, service or check is missing.
        reason: String,
    },
}

impl Capture {
    /// Whether a snapshot of this model can be set back.
    pub fn rolls_back(&self) -> bool {
        matches!(self, Capture::Live | Capture::Durable)
    }
}

/// Where the replay recipe goes and what it starts with.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Parameter values set during initialization, by variable name.
    pub parameters: BTreeMap<String, f64>,
    /// The binary and platform the worker actually loaded, and its digest.
    pub binary: String,
    pub platform: String,
    pub binary_digest: String,
    /// Where the recipe is appended when no portable checkpoint exists.
    pub recipe: PathBuf,
}

/// One bound variable: its value reference and its port.
#[derive(Clone, Debug)]
struct Bound {
    name: String,
    reference: u32,
    min: Option<f64>,
    max: Option<f64>,
}
impl Bound {
    fn admits(&self, value: f64) -> bool {
        value.is_finite() && self.min.is_none_or(|min| value >= min)
            && self.max.is_none_or(|max| value <= max)
    }
}

/// A snapshot's contents: the host's handle (when rollback was negotiated) and what this side
/// keeps. Dropping it frees the handle at the next call.
struct Saved {
    handle: Option<u32>,
    time: Time,
    inputs: Vec<f64>,
    applied: Vec<f64>,
    pending: bool,
    outputs: Vec<f64>,
    freed: Arc<Mutex<Vec<u32>>>,
}

impl Drop for Saved {
    fn drop(&mut self) {
        if let Some(handle) = self.handle {
            self.freed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(handle);
        }
    }
}

/// One FMU as a domain of the master.
pub struct FmuDomain {
    model: Fmu,
    runtime_key: String,
    ports: Vec<Port>,
    inputs: Vec<Bound>,
    outputs: Vec<Bound>,
    feedthrough: Vec<(PortId, PortId)>,
    host: Mutex<Box<dyn Host>>,
    capture: Capture,
    time_reference: u32,
    constants: Vec<(u32, f64)>,
    applied: Vec<f64>,
    origin: Time,
    now: Time,
    input_values: Vec<f64>,
    unsent: bool,
    output_values: Vec<f64>,
    schedule: Vec<Time>,
    variable_step: bool,
    internal_step_ns: Option<u64>,
    early: Option<Time>,
    closed: bool,
    failure: Mutex<Option<String>>,
    freed: Arc<Mutex<Vec<u32>>>,
    recipe: Option<Journal>,
}

impl std::fmt::Debug for FmuDomain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FmuDomain")
            .field("name", &self.model.id)
            .field("now", &self.now)
            .field("capture", &self.capture)
            .finish_non_exhaustive()
    }
}

/// A variable's unit as a port's dimension: an SI base expression, never scaled.
fn dimension(variable: &str, symbol: &str) -> Result<Dim, Error> {
    if symbol.is_empty() {
        return Ok(Dim::NONE);
    }
    match unit(symbol) {
        Some((dim, factor)) if factor == 1.0 => Ok(dim),
        Some((_, factor)) => Err(Error::Refused(format!(
            "the variable {variable} is in {symbol}, {factor} of its SI unit; ports carry SI \
             units and a unit is never scaled at the boundary"
        ))),
        None => Err(Error::Refused(format!(
            "the variable {variable} declares the unit {symbol}, which has no SI dimension here"
        ))),
    }
}

impl FmuDomain {
    /// Initializes the model behind `host` for `binding` and negotiates rollback.
    ///
    /// Refused: an interface other than Co-Simulation, a model with features this adapter
    /// declines, a schedule with no point, an origin before the clock's zero, a bound variable the
    /// description lacks or whose unit is not SI, a parameter that is not one, and a recipe that
    /// cannot be written when one is needed.
    pub fn open(
        fmu: &Fmu,
        binding: &Binding,
        host: Box<dyn Host>,
        run: &Run,
    ) -> Result<FmuDomain, Error> {
        Self::initialize(fmu,binding,host,run,verification::Mode::Local).map(|(domain,_)|domain)
    }

    /// Close a first instance before passing its advanced state across
    /// a runtime boundary. Handles are freed inside the original worker.
    pub fn probe_runtime(
        fmu:&Fmu, binding:&Binding, host:Box<dyn Host>, run:&Run,
    ) -> Result<Option<RuntimeProbe>,Error> {
        let (mut domain,probe)=Self::initialize(fmu,binding,host,run,verification::Mode::Export)?;
        domain.finish().map_err(Error::Refused)?;
        Ok(probe)
    }

    /// The second instance must pass live rollback independently, then
    /// restore and inspect the first one's serialized state.
    pub fn open_after_probe(
        fmu:&Fmu, binding:&Binding, host:Box<dyn Host>, run:&Run, probe:RuntimeProbe,
    ) -> Result<Self,Error> {
        Self::initialize(fmu,binding,host,run,verification::Mode::Verify(probe)).map(|(domain,_)|domain)
    }

    fn initialize(
        fmu:&Fmu, binding:&Binding, mut host:Box<dyn Host>, run:&Run, mode:verification::Mode,
    ) -> Result<(Self,Option<RuntimeProbe>),Error> {
        if fmu.kind != FmuKind::CoSimulation {
            return Err(Error::Unsupported {
                what: format!("{} ({})", fmu.id, fmu.kind),
                reason: "this adapter runs the Co-Simulation interface only".to_string(),
            });
        }
        if !fmu.runnable() {
            return Err(Error::Unsupported {
                what: fmu.id.clone(),
                reason: fmu.unsupported.join("; "),
            });
        }
        let declared_starts = fmu.interface.iter()
            .filter_map(|v| v.start.map(|start| (v.name.clone(), start)))
            .collect::<BTreeMap<_, _>>();
        if binding.fmu != fmu.id || binding.revision != fmu.revision
            || binding.starts != declared_starts
            || binding.inputs.len()+binding.outputs.len()!=binding.ports.len()
            || binding.inputs.windows(2).any(|pair|pair[0]>=pair[1])
            || binding.outputs.windows(2).any(|pair|pair[0]>=pair[1])
            || binding.inputs.iter().chain(&binding.outputs).any(|name|!binding.ports.contains_key(name))
            || fmu.inputs().into_iter().any(|v| v.is_required() && !binding.inputs.contains(&v.name))
        {
            return Err(Error::Refused("Connect the complete port map of this model revision".into()));
        }
        let schedule = binding.communication_points(fmu)?;
        let origin = schedule[0];
        let mut ports = Vec::new();
        let mut bound = |names: &[String], causality: Causality| -> Result<Vec<Bound>, Error> {
            let mut out = Vec::new();
            for name in names {
                let variable = fmu.variable(name).ok_or_else(|| {
                    Error::Refused(format!("{} declares no variable {name}", fmu.id))
                })?;
                if variable.causality != causality {
                    return Err(Error::Refused(format!(
                        "{name} is declared {} where {causality} is bound",
                        variable.causality
                    )));
                }
                let ty = Ty::real(dimension(name, &variable.unit)?);
                ports.push(match causality {
                    Causality::Input => Port::input(name, ty),
                    _ => Port::output(name, ty),
                });
                out.push(Bound {
                    name: name.clone(),
                    reference: variable.value_reference,
                    min: variable.min,
                    max: variable.max,
                });
            }
            Ok(out)
        };
        let inputs = bound(&binding.inputs, Causality::Input)?;
        let outputs = bound(&binding.outputs, Causality::Output)?;
        let feedthrough = feedthrough(fmu, &inputs, &outputs);
        let mut parameters = (Vec::new(), Vec::new());
        for (name, value) in &run.parameters {
            let variable = fmu.variable(name).ok_or_else(|| {
                Error::Refused(format!("{} declares no parameter {name}", fmu.id))
            })?;
            if variable.causality != Causality::Parameter || !variable.admits(*value) {
                return Err(Error::Refused(format!(
                    "{name} = {value} cannot be set before the run: it is declared {}",
                    variable.causality
                )));
            }
            parameters.0.push(variable.value_reference);
            parameters.1.push(*value);
        }
        let mut initial = (Vec::new(), Vec::new());
        for (name, &value) in &binding.initial_inputs {
            let Some(input)=inputs.iter().find(|p| &p.name==name).filter(|p|p.admits(value)) else {
                return Err(Error::Refused(format!("Supply a finite initial value to a bound input · {name}")));
            };
            initial.0.push(input.reference);
            initial.1.push(value);
        }
        if let Some(missing) = fmu.inputs().into_iter().find(|v|v.is_required() && !binding.initial_inputs.contains_key(&v.name)){
            return Err(Error::Refused(format!("Initialize {} before entering step mode",missing.name)));
        }
        let refused = |what: &str, error: HostError| {
            Error::Refused(format!("{} could not {what}: {error}", fmu.id))
        };
        host.enter_initialization(0.0, None)
            .map_err(|e| refused("enter initialization", e))?;
        if !parameters.0.is_empty() {
            host.set_float64(&parameters.0, &parameters.1)
                .map_err(|e| refused("take its parameters", e))?;
        }
        if !initial.0.is_empty() {
            host.set_float64(&initial.0,&initial.1)
                .map_err(|e|refused("initialize its inputs",e))?;
        }
        host.exit_initialization()
            .map_err(|e| refused("leave initialization", e))?;
        let output_refs: Vec<u32> = outputs.iter().map(|b| b.reference).collect();
        let output_values = read(&mut *host, &output_refs)
            .map_err(|e| refused("give its initial outputs", HostError::Refused(e)))?;
        let input_refs: Vec<u32> = inputs.iter().map(|b| b.reference).collect();
        let input_values = read(&mut *host, &input_refs)
            .map_err(|e| refused("give its initial inputs", HostError::Refused(e)))?;
        if outputs.iter().zip(&output_values).chain(inputs.iter().zip(&input_values))
            .any(|(bound, &value)| !bound.admits(value)) {
            return Err(Error::Refused("Initial port value outside the declared range".into()));
        }
        for (port, actual) in inputs.iter().zip(&input_values) {
            if binding.initial_inputs.get(&port.name).or_else(|| binding.starts.get(&port.name)) != Some(actual) {
                return Err(Error::Refused(format!("The model did not initialize {} as requested", port.name)));
            }
        }
        let time_reference=fmu.interface.iter()
            .find(|v|v.causality==Causality::Independent && v.unit=="s")
            .ok_or_else(||Error::Refused("Missing independent clock in seconds".into()))?.value_reference;
        // Fixed parameters and any unconnected inputs are part of the
        // recording too. They must keep their effective start values.
        let fixed = fmu.interface.iter().filter(|v| {
            v.causality == Causality::Parameter || (v.is_input() && !binding.inputs.contains(&v.name))
        }).collect::<Vec<_>>();
        let refs = std::iter::once(time_reference)
            .chain(fixed.iter().map(|v| v.value_reference)).collect::<Vec<_>>();
        let values = read(&mut *host, &refs).map_err(Error::Refused)?;
        if values[0] != 0. {
            return Err(Error::Refused("The FMU did not initialize at time zero".into()));
        }
        let mut constants = Vec::with_capacity(fixed.len());
        for (v, &actual) in fixed.into_iter().zip(&values[1..]) {
            if !v.admits(actual) || run.parameters.get(&v.name).copied().or(v.start) != Some(actual) {
                return Err(Error::Refused(format!("The model did not initialize {} as requested", v.name)));
            }
            constants.push((v.value_reference, actual));
        }
        let exporting=matches!(&mode,verification::Mode::Export);
        let (capture,probe)=verification::negotiate(fmu,binding,&mut *host,run,&schedule,mode)
            .map_err(Error::Refused)?;
        let recipe = if exporting || capture == Capture::Durable {
            None
        } else {
            Some(start_recipe(fmu, binding, run, &capture)?)
        };
        let mut model=fmu.clone();
        model.provenance.binary=Some(run.binary.clone());
        model.provenance.live_tested=capture.rolls_back();
        model.provenance.runtime_tested=capture==Capture::Durable;
        Ok((FmuDomain {
            runtime_key: verification::identity(fmu,binding,run),
            model,
            time_reference,
            constants,
            applied: input_values.clone(),
            ports,
            inputs,
            outputs,
            feedthrough,
            host: Mutex::new(host),
            capture,
            origin,
            now: origin,
            input_values,
            unsent: false,
            output_values,
            schedule,
            variable_step: fmu.capabilities.can_handle_variable_step,
            internal_step_ns: fmu.capabilities.internal_step_ns,
            early: None,
            closed: false,
            failure: Mutex::new(None),
            freed: Arc::new(Mutex::new(Vec::new())),
            recipe,
        },probe))
    }

    /// Runtime evidence for this worker, separate from the inert declaration.
    pub fn verified_model(&self) -> &Fmu {
        &self.model
    }

    /// What rollback was negotiated.
    pub fn capture(&self) -> &Capture {
        &self.capture
    }

    /// Whether a replay recipe is being persisted (no portable checkpoint exists).
    pub fn records_recipe(&self) -> bool {
        self.recipe.is_some()
    }

    /// The model's state as portable bytes: only for [`Capture::Durable`], never a handle.
    pub fn portable_state(&self) -> Result<Vec<u8>, String> {
        if self.capture != Capture::Durable {
            return Err(format!(
                "{} has no portable checkpoint: {:?}; its replay recipe stands in",
                self.model.id, self.capture
            ));
        }
        let mut host = self.host.lock().unwrap_or_else(PoisonError::into_inner);
        if self.unsent || self.failed() || self.early.is_some() {
            return Err("Serialize only a complete communication point with all inputs delivered".into());
        }
        verification::serialize(&mut **host).map_err(|e|e.to_string())
    }

    /// Terminates the model: the run is over.
    pub fn finish(&mut self) -> Result<(), String> {
        if self.closed {
            return Err("This FMU session is already closed".into());
        }
        self.closed = true;
        self.model.provenance.live_tested = false;
        self.model.provenance.runtime_tested = false;
        self.capture = Capture::None { reason: "worker closed".into() };
        self.log(serde_json::json!({ "finish_ns": self.now.to_string() }));
        let host = self.host.get_mut().unwrap_or_else(PoisonError::into_inner);
        host.terminate().map_err(|e| e.to_string())?;
        self.advance_failure().map_or(Ok(()), Err)
    }

    /// Appends one line to the recipe, when there is one. A recipe that cannot be written is a
    /// failure of the run: without a checkpoint it is the only way to run it again.
    fn log(&mut self, line: serde_json::Value) {
        let Some(file) = &mut self.recipe else {
            return;
        };
        if let Err(e) = file.append(&line) {
            self.recipe = None;
            self.fail(format!("its replay recipe could not be written: {e}"));
        }
    }

    /// Records why the domain can no longer advance.
    fn fail(&mut self, why: String) {
        let mut failure = self.failure.lock().unwrap_or_else(PoisonError::into_inner);
        if failure.is_none() {
            *failure = Some(why.clone());
            drop(failure);
            self.log(serde_json::json!({ "failed": why, "at_ns": self.now.to_string() }));
        }
    }

    fn failed(&self) -> bool {
        self.closed || self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    // Verify the exposed state in one read before publishing a step or a
    // rollback. The status returned by doStep alone cannot establish time.
    fn boundary_outputs(&self, at: Time, applied: &[f64]) -> Result<Vec<f64>, String> {
        let refs = std::iter::once(self.time_reference)
            .chain(self.inputs.iter().chain(&self.outputs).map(|b| b.reference))
            .chain(self.constants.iter().map(|(reference, _)| *reference))
            .collect::<Vec<_>>();
        let mut host = self.host.lock().unwrap_or_else(PoisonError::into_inner);
        let values = read(&mut **host, &refs)?;
        let first = 1 + self.inputs.len();
        let end = first + self.outputs.len();
        let relative = i128::from(at) - i128::from(self.origin);
        if !matches!(super::accept_step(relative, values[0], 1), super::Step::Reached) {
            return Err(format!("The FMU clock at {} s disagrees with the point at {at} ns", values[0]));
        }
        if !same(&values[1..first], applied)
            || values[end..].iter().zip(&self.constants).any(|(v, (_, p))| v.to_bits() != p.to_bits())
        {
            return Err(format!("The FMU changed a held input or parameter at {at} ns"));
        }
        let outputs = &values[first..end];
        if let Some((bound, value)) = self.outputs.iter().zip(outputs)
            .find(|(port, value)| !port.admits(**value)) {
            return Err(format!("{} = {value} is outside the declared range", bound.name));
        }
        Ok(outputs.to_vec())
    }

    fn stand(&self) -> Advanced {
        Advanced {
            reached: self.now,
            work: 0,
        }
    }

    fn hash(&self) -> u64 {
        boundary_hash(self.now, self.unsent, &self.input_values, &self.applied, &self.output_values)
    }
}

fn boundary_hash(now:Time, unsent:bool, inputs:&[f64], applied:&[f64], outputs:&[f64]) -> u64 {
        // FNV-1a over little-endian bytes, the same on every machine.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |bytes: &[u8]| {
            for &b in bytes {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        eat(&now.to_le_bytes());
        eat(&[u8::from(unsent)]);
        for v in inputs.iter().chain(applied).chain(outputs) {
            eat(&v.to_bits().to_le_bytes());
        }
        h
}

/// The declared direct dependencies as port pairs, every bound input where none are declared.
fn feedthrough(fmu: &Fmu, inputs: &[Bound], outputs: &[Bound]) -> Vec<(PortId, PortId)> {
    let mut pairs = Vec::new();
    for (o, output) in outputs.iter().enumerate() {
        let port_out = (inputs.len() + o) as PortId;
        for (i, input) in inputs.iter().enumerate() {
            let depends = match fmu.dependencies.get(&output.name) {
                Some(Feedthrough::Declared(names)) => names.contains(&input.name),
                Some(Feedthrough::Unknown) | None => true,
            };
            if depends {
                pairs.push((i as PortId, port_out));
            }
        }
    }
    pairs
}

/// Reads `references`, refusing a value that is not a finite number.
fn read(host: &mut dyn Host, references: &[u32]) -> Result<Vec<f64>, String> {
    if references.is_empty() {
        return Ok(Vec::new());
    }
    let values = host.get_float64(references).map_err(|e| e.to_string())?;
    if values.len() != references.len() {
        return Err(format!(
            "it gave {} values for {} references",
            values.len(),
            references.len()
        ));
    }
    if let Some(bad) = values.iter().find(|v| !v.is_finite()) {
        return Err(format!("it gave {bad}, which is not a finite number"));
    }
    Ok(values)
}

/// Whether two value lists are the same bits.
fn same(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// One replay journal per execution. Check the whole next record before
/// writing so the chosen bound never leaves a partial accepted event.
struct Journal { file: File, remaining: usize }
impl Journal {
    fn append(&mut self, event: &serde_json::Value) -> std::io::Result<()> {
        let mut bytes=serde_json::to_vec(event).map_err(std::io::Error::other)?;
        bytes.push(b'\n');
        self.remaining=self.remaining.checked_sub(bytes.len()).ok_or_else(||
            std::io::Error::other("FMI replay exceeds 8 MiB. Shorten the recorded input."))?;
        self.file.write_all(&bytes)?;
        self.file.flush()
    }
}

/// Creates the recipe and writes its first line.
fn start_recipe(fmu: &Fmu, binding: &Binding, run: &Run, capture: &Capture) -> Result<Journal, Error> {
    let path: &Path = &run.recipe;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| Error::Io(format!("{}: {e}", parent.display())))?;
    }
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
    let header = serde_json::json!({
        "schema": "ailuros.fmi.replay/1",
        "model": fmu.id,
        "revision": fmu.revision,
        "model_identifier": fmu.provenance.model_identifier,
        "instantiation_token": fmu.provenance.instantiation_token,
        "sha256": fmu.provenance.sha256,
        "binary": run.binary,
        "platform": run.platform,
        "binary_digest": run.binary_digest,
        "ports": binding
            .ports
            .iter()
            .map(|(name, object)| (name.clone(), object.to_string()))
            .collect::<BTreeMap<String, String>>(),
        "inputs": binding.inputs,
        "outputs": binding.outputs,
        "parameters": run.parameters,
        "start_values": binding.starts,
        "initial_inputs": binding.initial_inputs,
        "origin_ns": binding.origin_ns.to_string(),
        "communication_ms": binding.schedule_ms,
        "capture": match capture {
            Capture::Durable => "durable".to_string(),
            Capture::Live => "live".to_string(),
            Capture::None { reason } => format!("none: {reason}"),
        },
        "why": "no portable checkpoint: this run is repeated from its inputs",
    });
    let mut journal = Journal{file,remaining:8*1024*1024};
    journal.append(&header)
        .map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
    Ok(journal)
}

impl Stepping for FmuDomain {
    fn name(&self) -> &str {
        &self.model.id
    }

    fn clock(&self) -> Clock {
        Clock::EVENTS
    }

    fn ports(&self) -> &[Port] {
        &self.ports
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        self.feedthrough.clone()
    }

    fn now(&self) -> Time {
        self.now
    }

    fn next_due(&self) -> Option<Time> {
        if self.failed() {
            return None;
        }
        self.schedule.iter().copied().find(|&point| point > self.now)
    }

    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        if self.failed() { return Err(StepError::Unavailable); }
        let index = port as usize;
        let Some(bound) = self.inputs.get(index) else {
            return Err(if index < self.ports.len() {
                StepError::NotAnInput(port)
            } else {
                StepError::NoSuchPort(port)
            });
        };
        let Some(v) = value.as_real().filter(|&v| bound.admits(v)) else {
            return Err(StepError::WrongType {
                port,
                expected: self.ports[index].ty,
            });
        };
        let name = bound.name.clone();
        self.log(serde_json::json!({ "set": name, "at_ns": self.now.to_string(), "value": v }));
        if self.failed() { return Err(StepError::Unavailable); }
        self.input_values[index] = v;
        self.unsent = true;
        Ok(())
    }

    fn output(&self, port: PortId) -> Option<Value> {
        let index = (port as usize).checked_sub(self.inputs.len())?;
        self.output_values.get(index).map(|&v| Value::Real(v))
    }

    fn advance_to(&mut self, t: Time) -> Advanced {
        self.early = None;
        if self.failed() || t <= self.now {
            return self.stand();
        }
        let from = self.now;
        let Some(next) = self.next_due() else {
            self.fail("The agreed FMI schedule has ended".into());
            return self.stand();
        };
        if t > next || (!self.variable_step && t != next)
            || self.internal_step_ns.is_some_and(|tick| tick == 0 || (t - from) % tick != 0)
        {
            self.fail(format!("{} cannot step from {from} to {t} ns. Next agreed boundary {next} ns, variable step {}, internal tick {:?}",
                self.model.id, self.variable_step, self.internal_step_ns));
            return self.stand();
        }
        let times = clock::seconds(from,self.origin).and_then(|at| {
            let end = clock::seconds(t,self.origin)?;
            if end <= at { return Err("The FMU step cannot advance its clock".into()); }
            Ok((at,end))
        });
        let (at,end) = match times {
            Ok(pair) => pair,
            Err(why) => {self.fail(why); return self.stand();}
        };
        let input_refs: Vec<u32> = self.inputs.iter().map(|b| b.reference).collect();
        let stepped = {
            let host = self.host.get_mut().unwrap_or_else(PoisonError::into_inner);
            for handle in std::mem::take(
                &mut *self.freed.lock().unwrap_or_else(PoisonError::into_inner),
            ) {
                let _ = host.free_state(handle);
            }
            let sent = if self.unsent && !input_refs.is_empty() {
                host.set_float64(&input_refs, &self.input_values)
            } else {
                Ok(())
            };
            // A fixed-step model receives the same bit pattern for the same
            // interval. Subtracting floating endpoints would vary it by ulps.
            let dt = super::to_fmi_seconds(i128::from(t - from));
            sent.and_then(|()| host.do_step(at, dt))
        };
        let returned = match stepped {
            Ok(returned) => returned,
            Err(error) => {
                self.fail(format!("the step from {at} s to {end} s did not happen: {error}"));
                return self.stand();
            }
        };
        let reached = match clock::returned(from,t,self.origin,returned,self.variable_step,self.internal_step_ns) {
            Ok(point) => point,
            Err(why) => {
                self.fail(why);
                return self.stand();
            }
        };
        let outputs = match self.boundary_outputs(reached, &self.input_values) {
            Ok(outputs) => outputs,
            Err(why) => {
                self.fail(format!("The step has no verified boundary · {why}"));
                return self.stand();
            }
        };
        self.log(serde_json::json!({
            "step_from_ns": from.to_string(),
            "to_ns": t.to_string(),
            "reached_ns": reached.to_string(),
            "early": reached < t,
            "event": returned.event,
        }));
        if self.failed() { return self.stand(); }
        self.applied.clone_from(&self.input_values);
        self.unsent = false;
        self.output_values = outputs;
        self.now = reached;
        if reached < t {
            self.early = Some(reached);
        }
        Advanced { reached, work: 1 }
    }

    fn early_return(&self) -> Option<Time> {
        self.early
    }

    fn advance_failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn requires_checked_advance(&self) -> bool {
        true
    }

    fn recover_failed_point(&mut self, checkpoint: &Snapshot) -> Result<(), StepError> {
        if !self.failed() {
            return self.set_state(checkpoint);
        }
        let saved = checkpoint.state.downcast_ref::<Saved>()
            .filter(|s| s.time == checkpoint.time && Arc::ptr_eq(&s.freed, &self.freed))
            .ok_or(StepError::ForeignSnapshot)?;
        // Do not call a failed worker. Keep the error latched, including
        // when it was discovered during rollback or journal publication.
        self.now = saved.time;
        self.input_values.clone_from(&saved.inputs);
        self.applied.clone_from(&saved.applied);
        self.unsent = saved.pending;
        self.output_values.clone_from(&saved.outputs);
        self.early = None;
        Ok(())
    }

    fn rollback_unavailable(&self) -> Option<String> {
        match &self.capture {
            Capture::None { reason } => Some(format!(
                "{} has no verified state capture ({reason}). Run it separately on recorded inputs.",
                self.model.id
            )),
            _ => self.advance_failure(),
        }
    }

    fn get_state(&self) -> Snapshot {
        let handle = if self.capture.rolls_back() && !self.failed() {
            let mut host = self.host.lock().unwrap_or_else(PoisonError::into_inner);
            for handle in std::mem::take(
                &mut *self.freed.lock().unwrap_or_else(PoisonError::into_inner),
            ) {
                let _ = host.free_state(handle);
            }
            match host.get_state() {
                Ok(handle) => Some(handle),
                Err(error) => {
                    *self.failure.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some(format!("its state could not be captured: {error}"));
                    None
                }
            }
        } else {
            None
        };
        Snapshot {
            time: self.now,
            hash: self.hash(),
            state: Box::new(Saved {
                handle,
                time: self.now,
                inputs: self.input_values.clone(),
                applied: self.applied.clone(),
                pending: self.unsent,
                outputs: self.output_values.clone(),
                freed: Arc::clone(&self.freed),
            }),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let Some(saved) = snapshot.state.downcast_ref::<Saved>() else {
            return Err(StepError::ForeignSnapshot);
        };
        // Handles name states in one worker. Another instance can issue
        // the same integer, even for the same binary and timestamp.
        if !Arc::ptr_eq(&saved.freed, &self.freed) || saved.time != snapshot.time
            || boundary_hash(saved.time,saved.pending,&saved.inputs,&saved.applied,&saved.outputs) != snapshot.hash {
            return Err(StepError::ForeignSnapshot);
        }
        // Equal outputs alone say nothing about hidden solver state.
        let Some(handle) = saved.handle else {
            // An offline run can keep consuming its recording. Refusing a
            // speculative rewind does not change its worker or journal.
            return Err(StepError::ForeignSnapshot);
        };
        if self.failed() {return Err(StepError::ForeignSnapshot);}
        let restored = self.host.get_mut().unwrap_or_else(PoisonError::into_inner)
            .set_state(handle).map_err(|e| e.to_string());
        match restored.and_then(|()| self.boundary_outputs(saved.time, &saved.applied)) {
            Ok(outputs) if same(&outputs, &saved.outputs) => {
                self.log(serde_json::json!({ "restore_ns": saved.time.to_string(), "pending": saved.pending, "inputs": saved.inputs }));
                if self.failed() {return Err(StepError::ForeignSnapshot);}
                self.now = saved.time;
                self.input_values.clone_from(&saved.inputs);
                self.applied.clone_from(&saved.applied);
                self.output_values.clone_from(&saved.outputs);
                self.unsent = saved.pending;
                self.early = None;
                Ok(())
            }
            Ok(_) => {
                self.fail(format!(
                    "restoring its state at {} ns gave a different clock, input, output or parameter",
                    saved.time
                ));
                Err(StepError::ForeignSnapshot)
            }
            Err(why) => {
                self.fail(format!(
                    "its state at {} ns could not be restored: {why}",
                    saved.time
                ));
                Err(StepError::ForeignSnapshot)
            }
        }
    }

    fn state_hash(&self) -> u64 {
        self.hash()
    }
}
