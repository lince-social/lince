//! The one way foreign code runs (Workspace architecture M8, stage 058a): a **worker process under
//! kernel limits**, and a **WebAssembly runner** with a fuel limit and a memory cap for importers.
//! The CAD kernel (059), the numerical evaluators (071 onward), the importers (076, 113) and every
//! specialist method run through it.
//!
//! **A worker** ([`launcher`]) is a process started from a program that answers
//! [`child::CHILD_COMMAND`] (`lince bounded-worker`, `lince-interface bounded-worker`, or this
//! crate's `lince-bounded-worker`):
//!
//! - cgroup v2 limits for memory, CPU and process count ([`cgroup`]), in a leaf made for the
//!   worker beside the program's own cgroup (or under `LINCE_WORKER_CGROUP`);
//! - Landlock: it reads only its inputs and writes only its staging folder ([`landlock`]);
//! - a seccomp filter that ends it on a forbidden system call ([`seccomp`]);
//! - a network namespace with no interfaces;
//! - a pidfd to end it, a process group and a cgroup kill for what it started;
//! - inputs as sealed memory or descriptors, mapped in place, never copied ([`sealed`]);
//! - outputs written to staging, hashed, and adopted by hash ([`staging`]);
//! - length-prefixed frames over a socket pair ([`frame`], [`protocol`]).
//!
//! Where the running kernel cannot hold a limit, the report says which and why, and the worker is
//! labelled trusted ([`limits::Trust`]), as R0517 requires; a caller can refuse to run then.
//!
//! **Admission** ([`admission`]): a worker runs on a [`admission::Lease`] reserved before dispatch;
//! ending a worker reports four events (acknowledged, dispatch stopped, worker ended, lease
//! released) inside [`launcher::CANCELLATION_BUDGET`].
//!
//! **The worker cache** ([`cache`]): content-addressed, capped, and never a second document head.
//!
//! **Registered methods** ([`child::Method`], [`child::main_with`]): a program gives its workers
//! its own pure methods (the Laboratory's studies), run confined as [`Job::Method`] with their
//! answer adopted by hash.
//!
//! **Reviewed external tools** ([`tool`], [`launcher::Launcher::run_tool`]): a method cannot start
//! a program, so a foreign tool runs as `<this program> bounded-tool`
//! ([`child::exec_tool`](child::exec_tool)) — a shim that applies the same confinement, reports
//! what the kernel held, and only then `exec`s the reviewed program. The tool inherits the Landlock
//! domain and the system-call filter across the exec; its exit status comes from `wait`, and a
//! non-zero one is a finding, not a failure.
//!
//! **An FMI 3 host** ([`fmi`], [`launcher::Launcher::open_fmi`]): a worker that unpacks an FMU,
//! loads its library after confining itself and answers one call per frame — initialize, set and
//! get values, step with early return, capture and restore state — for a session, keeping the
//! binary and its state handles inside the worker.
//!
//! **Guests** ([`guest`]): the runner seam; the runtime linked today is a small interpreter of a
//! WebAssembly subset, written in the tree, until a full runtime is added.

pub mod admission;
pub mod cache;
pub mod cgroup;
pub mod child;
pub mod closure;
pub mod fmi;
pub mod frame;
pub mod guest;
pub mod landlock;
pub mod launcher;
pub mod limits;
pub mod protocol;
pub mod sealed;
pub mod seccomp;
pub mod staging;
pub mod tool;

pub use admission::{Budget, Lease, Saturated};
pub use cache::{Key, WorkerCache};
pub use child::{CHILD_COMMAND, EXECUTABLE_STAGING, Method, TOOL_COMMAND};
pub use closure::{Closure, Excess};
pub use guest::{GuestLimits, GuestOutcome, GuestRuntime};
pub use launcher::{
    Cancel, Input, Launcher, Limit, Outcome, Report, Request, ToolReport, ToolRequest,
};
pub use limits::{Enforcement, Hold, Limits, MIB, Requirement, Staging, Trust};
pub use protocol::{Job, JobResult, Probe, ProbeResult, ToolJob};
pub use sealed::SealedBlob;
pub use staging::{Adopt, ContentDir, Discard};
pub use tool::{Adapter, Arg, Invocation, Outcome2, Refused, Rights};
