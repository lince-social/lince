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
//! [`to_fmi_seconds`] and nowhere else; the time the model reports is checked with
//! [`accept_step`] before anything is accepted. A step that comes back short **with** an early
//! return is reported through [`Stepping::early_return`], so the master's checked path rolls the
//! peers back and agrees on that boundary; a step that comes back short **without** one, past the
//! point, or not at all is a failure ([`Stepping::advance_failure`]). A fixed-step model is
//! never asked to end a step off its schedule. An unmet communication point is never reported as
//! reached, and a lost worker is never a step that happened.
//!
//! **Rollback is negotiated, not assumed** ([`Capture`]). At opening the description's flags are
//! read, the host says what it actually serves, and the round trip is tried: capture, restore and
//! read the outputs back identical. Only then does a snapshot carry a state handle, and only a
//! serialized state that also came back identical makes the model [`Capture::Durable`]. A handle
//! stays in the worker and is never treated as portable bytes.
//!
//! **Without a portable checkpoint, a replay recipe is persisted** ([`FmuDomain::open`]'s
//! `recipe`): one JSON line for the model, its digest, binary, platform, ports, parameters,
//! origin and schedule, then one line per input set, step, early return, restore and failure,
//! appended as they happen. A run that cannot go back can be run again from it.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use lince_kernel::units::unit;
use lince_kernel::{
    Advanced, Clock, Dim, Port, PortId, Snapshot, StepError, Stepping, Time, Ty, Value,
};

use super::{Binding, Causality, Feedthrough, Fmu, FmuKind, Step, accept_step, to_fmi_seconds};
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
#[derive(Clone, Debug, PartialEq, Eq)]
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
}

/// A snapshot's contents: the host's handle (when rollback was negotiated) and what this side
/// keeps. Dropping it frees the handle at the next call.
struct Saved {
    handle: Option<u32>,
    time: Time,
    inputs: Vec<f64>,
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
    name: String,
    ports: Vec<Port>,
    inputs: Vec<Bound>,
    outputs: Vec<Bound>,
    feedthrough: Vec<(PortId, PortId)>,
    host: Mutex<Box<dyn Host>>,
    capture: Capture,
    origin: Time,
    now: Time,
    input_values: Vec<f64>,
    unsent: bool,
    output_values: Vec<f64>,
    schedule: Vec<Time>,
    variable_step: bool,
    early: Option<Time>,
    failure: Mutex<Option<String>>,
    freed: Arc<Mutex<Vec<u32>>>,
    recipe: Option<File>,
}

impl std::fmt::Debug for FmuDomain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FmuDomain")
            .field("name", &self.name)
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

/// Lince nanoseconds of `t` past `origin` as FMI seconds.
fn seconds(t: Time, origin: Time) -> f64 {
    to_fmi_seconds(i128::from(t) - i128::from(origin))
}

/// The clock resolution at `t` FMI seconds: a nanosecond, or what an `f64` can still tell apart.
fn resolution_ns(t_s: f64) -> i128 {
    let representable = (t_s.abs() * f64::EPSILON * 4.0 * 1e9).ceil();
    (representable as i128).max(1)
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
        mut host: Box<dyn Host>,
        run: &Run,
    ) -> Result<FmuDomain, Error> {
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
        let origin = Time::try_from(binding.origin_ns).map_err(|_| {
            Error::Refused(format!(
                "the time origin {} ns lies before the clock's zero",
                binding.origin_ns
            ))
        })?;
        if binding.schedule_ms.is_empty() {
            return Err(Error::Refused(format!(
                "{} has no communication schedule; choose one before running",
                fmu.id
            )));
        }
        let schedule: Vec<Time> = binding
            .schedule_ms
            .iter()
            .map(|ms| origin.saturating_add(ms.saturating_mul(1_000_000)))
            .collect();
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
            if variable.causality != Causality::Parameter || !value.is_finite() {
                return Err(Error::Refused(format!(
                    "{name} = {value} cannot be set before the run: it is declared {}",
                    variable.causality
                )));
            }
            parameters.0.push(variable.value_reference);
            parameters.1.push(*value);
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
        host.exit_initialization()
            .map_err(|e| refused("leave initialization", e))?;
        let output_refs: Vec<u32> = outputs.iter().map(|b| b.reference).collect();
        let output_values = read(&mut *host, &output_refs)
            .map_err(|e| refused("give its initial outputs", HostError::Refused(e)))?;
        let input_refs: Vec<u32> = inputs.iter().map(|b| b.reference).collect();
        let input_values = read(&mut *host, &input_refs)
            .map_err(|e| refused("give its initial inputs", HostError::Refused(e)))?;
        let capture = negotiate(fmu, &mut *host, &output_refs, &output_values);
        let recipe = if capture == Capture::Durable {
            None
        } else {
            Some(start_recipe(fmu, binding, run, &capture)?)
        };
        Ok(FmuDomain {
            name: fmu.id.clone(),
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
            early: None,
            failure: Mutex::new(None),
            freed: Arc::new(Mutex::new(Vec::new())),
            recipe,
        })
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
                self.name, self.capture
            ));
        }
        let mut host = self.host.lock().unwrap_or_else(PoisonError::into_inner);
        let handle = host.get_state().map_err(|e| e.to_string())?;
        let bytes = host.serialize_state(handle).map_err(|e| e.to_string());
        let _ = host.free_state(handle);
        bytes
    }

    /// Terminates the model: the run is over.
    pub fn finish(&mut self) -> Result<(), String> {
        self.log(serde_json::json!({ "finish_ns": self.now.to_string() }));
        let host = self.host.get_mut().unwrap_or_else(PoisonError::into_inner);
        host.terminate().map_err(|e| e.to_string())
    }

    /// Appends one line to the recipe, when there is one. A recipe that cannot be written is a
    /// failure of the run: without a checkpoint it is the only way to run it again.
    fn log(&mut self, line: serde_json::Value) {
        let Some(file) = &mut self.recipe else {
            return;
        };
        if let Err(e) = writeln!(file, "{line}").and_then(|()| file.flush()) {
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
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    fn stand(&self) -> Advanced {
        Advanced {
            reached: self.now,
            work: 0,
        }
    }

    fn hash(&self) -> u64 {
        // FNV-1a over little-endian bytes, the same on every machine.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |bytes: &[u8]| {
            for &b in bytes {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        eat(&self.now.to_le_bytes());
        for v in self.input_values.iter().chain(&self.output_values) {
            eat(&v.to_bits().to_le_bytes());
        }
        h
    }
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

/// Negotiates rollback: the description's flags, what the host serves, and a round trip that
/// must give the same outputs back.
fn negotiate(fmu: &Fmu, host: &mut dyn Host, outputs: &[u32], expected: &[f64]) -> Capture {
    let declared = fmu.capabilities;
    if !declared.can_get_and_set_state {
        return Capture::None {
            reason: "the description does not declare canGetAndSetFMUState".to_string(),
        };
    }
    let offered = host.offered();
    if !offered.get_and_set {
        return Capture::None {
            reason: "the host does not serve state capture for this library".to_string(),
        };
    }
    let handle = match host.get_state() {
        Ok(handle) => handle,
        Err(e) => {
            return Capture::None {
                reason: format!("capturing a state failed: {e}"),
            };
        }
    };
    let live = round_trip(&mut *host, handle, outputs, expected);
    let durable = live.is_ok() && declared.can_serialize_state && offered.serialize && {
        let bytes = host.serialize_state(handle);
        let back = bytes.and_then(|bytes| host.deserialize_state(&bytes));
        match back {
            Ok(copy) => {
                let ok = round_trip(&mut *host, copy, outputs, expected).is_ok();
                let _ = host.free_state(copy);
                ok
            }
            Err(_) => false,
        }
    };
    let _ = host.free_state(handle);
    match live {
        Err(reason) => Capture::None { reason },
        Ok(()) if durable => Capture::Durable,
        Ok(()) => Capture::Live,
    }
}

/// Restores `handle` and checks the outputs come back as `expected`, bit for bit.
fn round_trip(
    host: &mut dyn Host,
    handle: u32,
    outputs: &[u32],
    expected: &[f64],
) -> Result<(), String> {
    host.set_state(handle).map_err(|e| e.to_string())?;
    let back = read(host, outputs)?;
    if same(&back, expected) {
        Ok(())
    } else {
        Err("restoring a captured state gave different outputs".to_string())
    }
}

/// Creates the recipe and writes its first line.
fn start_recipe(fmu: &Fmu, binding: &Binding, run: &Run, capture: &Capture) -> Result<File, Error> {
    let path: &Path = &run.recipe;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| Error::Io(format!("{}: {e}", parent.display())))?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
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
        "origin_ns": binding.origin_ns.to_string(),
        "communication_ms": binding.schedule_ms,
        "capture": match capture {
            Capture::Durable => "durable".to_string(),
            Capture::Live => "live".to_string(),
            Capture::None { reason } => format!("none: {reason}"),
        },
        "why": "no portable checkpoint: this run is repeated from its inputs",
    });
    writeln!(file, "{header}")
        .and_then(|()| file.flush())
        .map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
    Ok(file)
}

impl Stepping for FmuDomain {
    fn name(&self) -> &str {
        &self.name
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
        let index = port as usize;
        let Some(bound) = self.inputs.get(index) else {
            return Err(if index < self.ports.len() {
                StepError::NotAnInput(port)
            } else {
                StepError::NoSuchPort(port)
            });
        };
        let Some(v) = value.as_real().filter(|v| v.is_finite()) else {
            return Err(StepError::WrongType {
                port,
                expected: self.ports[index].ty,
            });
        };
        let name = bound.name.clone();
        self.input_values[index] = v;
        self.unsent = true;
        self.log(serde_json::json!({ "set": name, "at_ns": self.now.to_string(), "value": v }));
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
        if !self.variable_step && !self.schedule.contains(&t) {
            self.fail(format!(
                "{} declares no canHandleVariableCommunicationStepSize and cannot end a step at \
                 {t} ns, which is not on its communication schedule",
                self.name
            ));
            return self.stand();
        }
        let (at, end) = (seconds(self.now, self.origin), seconds(t, self.origin));
        let input_refs: Vec<u32> = self.inputs.iter().map(|b| b.reference).collect();
        let output_refs: Vec<u32> = self.outputs.iter().map(|b| b.reference).collect();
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
            sent.and_then(|()| host.do_step(at, end - at))
        };
        let returned = match stepped {
            Ok(returned) => returned,
            Err(error) => {
                self.fail(format!("the step from {at} s to {end} s did not happen: {error}"));
                return self.stand();
            }
        };
        self.unsent = false;
        let requested = i128::from(t) - i128::from(self.origin);
        let reached = match accept_step(
            requested,
            returned.last_successful_s,
            resolution_ns(end),
        ) {
            Step::Reached => t,
            Step::Early { last_successful_s } if returned.early => {
                let stop = i128::from(self.origin) + (last_successful_s * 1e9).round() as i128;
                match Time::try_from(stop) {
                    Ok(stop) if stop > self.now && stop < t => stop,
                    _ => {
                        self.fail(format!(
                            "it returned early at {last_successful_s} s, outside the step from \
                             {at} s to {end} s"
                        ));
                        return self.stand();
                    }
                }
            }
            Step::Early { last_successful_s } => {
                self.fail(format!(
                    "it reached {last_successful_s} s of a step to {end} s without returning \
                     early: an unmet communication point is never reported as reached"
                ));
                return self.stand();
            }
            Step::Overshot { reported_s } => {
                self.fail(format!(
                    "it reported {reported_s} s after a step to {end} s, past the point"
                ));
                return self.stand();
            }
        };
        let outputs = {
            let host = self.host.get_mut().unwrap_or_else(PoisonError::into_inner);
            read(&mut **host, &output_refs)
        };
        let outputs = match outputs {
            Ok(outputs) => outputs,
            Err(why) => {
                self.fail(format!("its outputs after the step could not be read: {why}"));
                return self.stand();
            }
        };
        self.output_values = outputs;
        self.now = reached;
        if reached < t {
            self.early = Some(reached);
        }
        self.log(serde_json::json!({
            "step_from_ns": from.to_string(),
            "to_ns": t.to_string(),
            "reached_ns": reached.to_string(),
            "early": reached < t,
            "event": returned.event,
        }));
        if returned.terminate {
            self.fail(format!("the model asked to end the run at {reached} ns"));
            return self.stand();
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
                outputs: self.output_values.clone(),
                freed: Arc::clone(&self.freed),
            }),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let Some(saved) = snapshot.state.downcast_ref::<Saved>() else {
            return Err(StepError::ForeignSnapshot);
        };
        // Nothing moved since it was taken: there is nothing to set back.
        if saved.time == self.now
            && same(&saved.inputs, &self.input_values)
            && same(&saved.outputs, &self.output_values)
        {
            return Ok(());
        }
        let Some(handle) = saved.handle else {
            let why = match &self.capture {
                Capture::None { reason } => format!(
                    "it cannot go back to {} ns: state capture was not agreed ({reason})",
                    saved.time
                ),
                _ => format!("it cannot go back to {} ns: no state was captured", saved.time),
            };
            self.fail(why);
            return Err(StepError::ForeignSnapshot);
        };
        let output_refs: Vec<u32> = self.outputs.iter().map(|b| b.reference).collect();
        let restored = {
            let host = self.host.get_mut().unwrap_or_else(PoisonError::into_inner);
            host.set_state(handle)
                .map_err(|e| e.to_string())
                .and_then(|()| read(&mut **host, &output_refs))
        };
        match restored {
            Ok(outputs) if same(&outputs, &saved.outputs) => {
                self.now = saved.time;
                self.input_values.clone_from(&saved.inputs);
                self.output_values = outputs;
                // The model holds the restored inputs too; send them again before the next step
                // all the same, so what the recipe says is what it stepped with.
                self.unsent = true;
                self.early = None;
                self.log(serde_json::json!({ "restore_ns": saved.time.to_string() }));
                Ok(())
            }
            Ok(_) => {
                self.fail(format!(
                    "restoring its state at {} ns gave different outputs",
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
