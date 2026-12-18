//! Optional Open CASCADE reference. Only the confined method can create a
//! modelling session. Shape ownership and exception handling stay in C++.
use lince_laboratory::bracket::{
    history::History,
    kernels::{self, KernelAdapter, Operation, OperationResult, ResultKind, Trial},
};
use std::{
    ffi::{CStr, c_char, c_void},
    ptr::NonNull,
};

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Link {
    from: u32,
    to: u32,
    kind: u32,
}

#[repr(C)]
struct Answer {
    volume: f64,
    error: f64,
    bore: u32,
    top: u32,
    rim: u32,
    count: u32,
    links: [Link; 256],
    message: [c_char; 512],
}

unsafe extern "C" {
    fn occt_version() -> *const c_char;
    fn occt_precision() -> f64;
    fn occt_session() -> *mut c_void;
    fn occt_release(session: *mut c_void);
    fn occt_evaluate(
        session: *mut c_void,
        op: u32,
        dims: *const f64,
        step: *const u8,
        len: usize,
        answer: *mut Answer,
    ) -> i32;
}

struct Reference(NonNull<c_void>);
impl Drop for Reference {
    fn drop(&mut self) {
        // SAFETY: the unique handle is released exactly once.
        unsafe { occt_release(self.0.as_ptr()) }
    }
}

impl KernelAdapter for Reference {
    fn identity(&self) -> (&'static str, &str) {
        // SAFETY: the OCCT version macro is a static C string.
        (
            "OCCT",
            unsafe { CStr::from_ptr(occt_version()) }
                .to_str()
                .unwrap_or("unknown"),
        )
    }
    fn tolerance_mm(&self) -> f64 {
        // SAFETY: no arguments or side effects.
        unsafe { occt_precision() }
    }
    fn ifc_limits(&self) -> String {
        "STEP shape import only. No IFC relationships, units or property mapping in this worker."
            .into()
    }
    fn evaluate(
        &mut self,
        op: Operation,
        t: &Trial,
        step: &[u8],
    ) -> Result<OperationResult, String> {
        use Operation::*;
        let mut result = OperationResult {
            outcome: ResultKind::Supported,
            detail: String::new(),
            history: None,
            mass: None,
            selected: None,
            rim: None,
        };
        let code = match op {
            Sketch => 1,
            Extrusion => 2,
            BoreBoolean => 3,
            Fillet => 4,
            Shell => 5,
            Loft => 6,
            HealStep => 7,
            Section => 8,
            HiddenLines => 9,
            NearTolerance => 10,
            Resize => 11,
            SplitTop => 12,
            Overconstraint | Cancellation | CrashRecovery => {
                let reason = if op == Overconstraint {
                    "Dimensioned wire only, no constraint solver"
                } else {
                    "Observe from the external launcher"
                };
                result.outcome = ResultKind::Unavailable(reason.into());
                return Ok(result);
            }
        };
        let b = t.bracket;
        let dims = [
            b.width,
            b.depth,
            b.height,
            b.bore,
            t.fillet_mm,
            t.shell_mm,
            t.loft_scale,
            t.section_z_mm,
            t.near_bore_mm,
            t.resize_mm,
            t.tolerance_mm,
        ];
        // SAFETY: Answer contains only numeric scalars and arrays with a valid zero value.
        let mut answer: Answer = unsafe { std::mem::zeroed() };
        // SAFETY: this call borrows the live handle exclusively, reads exactly 11
        // doubles and at most step.len() bytes, and retains none of the pointers.
        let rc = unsafe {
            occt_evaluate(
                self.0.as_ptr(),
                code,
                dims.as_ptr(),
                step.as_ptr(),
                step.len(),
                &mut answer,
            )
        };
        let raw: Vec<_> = answer
            .message
            .into_iter()
            .take_while(|c| *c != 0)
            .map(|c| c as u8)
            .collect();
        let detail = String::from_utf8_lossy(&raw).into_owned();
        if rc != 0 {
            if rc != 1 {
                return Err(detail);
            }
            result.outcome = ResultKind::Refused(detail);
            return Ok(result);
        }
        result.detail = detail;
        if op == BoreBoolean || op == HealStep {
            result.mass = Some((answer.volume, answer.error));
        }
        if op == Resize && answer.bore != 0 && answer.top != 0 {
            result.selected = Some((answer.bore.into(), answer.top.into()));
        }
        if op == SplitTop && answer.rim != 0 {
            result.rim = Some(answer.rim.into());
        }
        if answer.count > 0 {
            let mut history = History::default();
            for link in answer
                .links
                .get(..answer.count as usize)
                .ok_or("Oversized OCCT history")?
            {
                let (from, to) = (u64::from(link.from), u64::from(link.to));
                match link.kind {
                    0 | 1 => {
                        history.map.entry(from).or_default().insert(to);
                        if link.kind == 1 {
                            history.modified.entry(from).or_default().insert(to);
                        }
                    }
                    2 => {
                        history.map.entry(from).or_default();
                        history.deleted.insert(from);
                    }
                    3 => {
                        history.generated.insert(to);
                    }
                    _ => return Err("Unknown OCCT history link".into()),
                }
            }
            result.history = Some(history);
        }
        Ok(result)
    }
}

fn run(step: &[u8], params: &[u8]) -> Result<Vec<u8>, String> {
    // SAFETY: creates a fresh session or returns null on allocation failure.
    let mut driver =
        Reference(NonNull::new(unsafe { occt_session() }).ok_or("Cannot allocate OCCT session")?);
    kernels::adapter_method(&mut driver, step, params)
}
fn main() -> std::process::ExitCode {
    lince_worker::child::main_with(&[lince_worker::Method {
        name: kernels::METHOD,
        run,
    }])
}
