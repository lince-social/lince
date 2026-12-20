//! A successful get followed by a no-op set proves nothing. Move the
//! clock, restore it, and compare the full exposed boundary. Portable
//! capture also crosses a worker lifetime with no shared handles.
use super::{Binding, Capture, Causality, Fmu, Host, HostError, Run, Time, clock, read, same};
use crate::session::sha256_hex;

pub(super) const MAX_STATE: usize = (1 << 20) - 4096;

/// Made only by closing a probe worker. A caller cannot synthesize the
/// evidence with metadata flags or pass a process-local state number.
pub struct RuntimeProbe {
    key: String,
    advanced: Vec<f64>,
    state: Vec<u8>,
}

pub(super) enum Mode {
    Local,
    Export,
    Verify(RuntimeProbe),
}

pub(super) fn identity(model: &Fmu, binding: &Binding, run: &Run) -> String {
    let document = serde_json::json!({
        "model": model.id, "revision":model.revision, "archive":model.provenance.sha256,
        "fmi":model.provenance.fmi_version, "token":model.provenance.instantiation_token,
        "identifier":model.provenance.model_identifier,"library":run.binary,
        "platform":run.platform,"binary_digest":run.binary_digest,
        "ports":binding.ports.iter().map(|(name, port)|(name,port.to_text())).collect::<Vec<_>>(),
        "parameters":run.parameters,"inputs":binding.inputs,"outputs":binding.outputs,
        "initial":binding.initial_inputs,"starts":binding.starts,
        "origin_ns":binding.origin_ns.to_string(),"schedule_ms":binding.schedule_ms,
    });
    sha256_hex(document.to_string().as_bytes())
}

pub(super) fn serialize(host: &mut dyn Host) -> Result<Vec<u8>, HostError> {
    let state = host.get_state()?;
    let result = host.serialize_state(state);
    host.free_state(state)?;
    let bytes = result?;
    if bytes.is_empty() || bytes.len() > MAX_STATE {
        return Err(HostError::Refused(
            "Invalid serialized FMU state length".into(),
        ));
    }
    Ok(bytes)
}

fn restore(host: &mut dyn Host, handle: u32, refs: &[u32], expected: &[f64]) -> Result<(), String> {
    host.set_state(handle).map_err(|e| e.to_string())?;
    let actual = read(host, refs)?;
    if !same(&actual, expected) {
        return Err("Restoring the FMU changed time, inputs, parameters or outputs".into());
    }
    Ok(())
}

fn accept_copy(
    host: &mut dyn Host,
    initial: u32,
    probe: &RuntimeProbe,
    refs: &[u32],
) -> Result<bool, String> {
    let copy = match host.deserialize_state(&probe.state) {
        Ok(copy) if copy != initial => copy,
        Ok(_) => return Err("The host reused a live state handle".into()),
        Err(HostError::Refused(_)) => return Ok(false),
        Err(e) => return Err(e.to_string()),
    };
    let ok = restore(host, copy, refs, &probe.advanced).is_ok();
    host.free_state(copy).map_err(|e| e.to_string())?;
    Ok(ok)
}

pub(super) fn negotiate(
    fmu: &Fmu,
    binding: &Binding,
    host: &mut dyn Host,
    run: &Run,
    schedule: &[Time],
    mode: Mode,
) -> Result<(Capture, Option<RuntimeProbe>), String> {
    let none = |reason: &str| {
        Ok((
            Capture::None {
                reason: reason.into(),
            },
            None,
        ))
    };
    let caps = fmu.capabilities;
    if !caps.can_get_and_set_state {
        return none("the description does not declare canGetAndSetFMUState");
    }
    let offered = host.offered();
    if !offered.get_and_set {
        return none("the host does not serve state capture for this library");
    }
    let key = identity(fmu, binding, run);
    if let Mode::Verify(probe) = &mode
        && probe.key != key
    {
        return Err(
            "The checkpoint trial belongs to another FMU, runtime, initialization or schedule"
                .into(),
        );
    }
    let time = fmu
        .interface
        .iter()
        .find(|v| v.causality == Causality::Independent)
        .ok_or("No independent clock for state verification")?
        .value_reference;
    let refs = std::iter::once(time)
        .chain(
            fmu.interface
                .iter()
                .filter(|v| {
                    matches!(
                        v.causality,
                        Causality::Input | Causality::Output | Causality::Parameter
                    )
                })
                .map(|v| v.value_reference),
        )
        .collect::<Vec<_>>();
    let before = read(host, &refs)?;
    if before[0] != 0. {
        return Err("The FMU did not initialize at time zero".into());
    }
    let initial = match host.get_state() {
        Ok(h) => h,
        Err(HostError::Refused(_)) => return none("the worker refused state capture"),
        Err(e) => return Err(e.to_string()),
    };
    let portable = caps.can_serialize_state
        && offered.serialize
        && fmu.provenance.sha256.as_ref().is_some_and(|hex| {
            hex.len() == 64
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
        && fmu.provenance.platforms.contains(&run.platform)
        && run
            .binary
            .starts_with(&format!("binaries/{}/", run.platform))
        && run
            .binary_digest
            .strip_prefix("blake3:")
            .or_else(|| run.binary_digest.strip_prefix("sha256:"))
            .is_some_and(|hex| {
                hex.len() == 64
                    && hex
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            })
        && !run.platform.is_empty()
        && !run.binary.is_empty();
    let check = (|| -> Result<_, String> {
        let (origin, first) = (schedule[0], schedule[1]);
        let result = host
            .do_step(0., clock::seconds(first, origin)?)
            .map_err(|e| e.to_string())?;
        let at = clock::returned(
            origin,
            first,
            origin,
            result,
            caps.can_handle_variable_step,
            caps.internal_step_ns,
        )?;
        let advanced = read(host, &refs)?;
        if !matches!(
            crate::fmi::accept_step(i128::from(at - origin), advanced[0], 1),
            crate::fmi::Step::Reached
        ) {
            return Err("The FMU independent time disagrees with its verification step".into());
        }
        let serializes_here = if portable && matches!(&mode, Mode::Verify(_)) {
            match serialize(host) {
                Ok(_) => true,
                Err(HostError::Refused(_)) => false,
                Err(e) => return Err(e.to_string()),
            }
        } else {
            false
        };
        let export = if portable && matches!(&mode, Mode::Export) {
            match serialize(host) {
                Ok(bytes) => Some(RuntimeProbe {
                    key,
                    advanced,
                    state: bytes,
                }),
                Err(HostError::Refused(_)) => None,
                Err(e) => return Err(e.to_string()),
            }
        } else {
            None
        };
        restore(host, initial, &refs, &before)?;
        let mut capture = Capture::Live;
        if serializes_here && let Mode::Verify(probe) = mode {
            let compatible = accept_copy(host, initial, &probe, &refs)?;
            // A failed deserialization must also leave the live model at
            // the verified initial state before any real advance.
            restore(host, initial, &refs, &before)?;
            if compatible {
                capture = Capture::Durable;
            }
        }
        Ok((capture, export))
    })();
    host.free_state(initial).map_err(|e| e.to_string())?;
    check
}
