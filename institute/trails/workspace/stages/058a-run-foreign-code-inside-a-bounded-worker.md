# Stage 058a — handoff note (agent, 2026-12-05)

Notes beside `058a-run-foreign-code-inside-a-bounded-worker.lingua`, which agents do not edit.
The stage is **not passed**: the code was written without compiling or running it (the swarm's
rule); CI compiles it. Nothing below was measured.

## What was built

A new crate, `crates/worker` (`lince-worker`), the one way foreign code runs (M8):

| Module | What it does | Plan item |
| --- | --- | --- |
| `launcher` | Starts a worker, moves it into its cgroup before it is told anything, sends its confinement and its job over length-prefixed frames on a socket pair, waits on the channel, its pidfd and a cancellation, ends it (cgroup kill, process group, pidfd), adopts its outputs, releases its lease; times the four ending events | WRK.T01, WRK.T03, M8.R1 |
| `cgroup` | A leaf per worker beside the program's own cgroup (or under `LINCE_WORKER_CGROUP`): `memory.max` with no swap and `memory.oom.group`, `cpu.max`, `cpu.weight`, `pids.max`; counters from `memory.events`, `pids.events`, `memory.peak`; `cgroup.kill` | WRK.T01 |
| `landlock` | Landlock through the kernel's system calls: the worker reads only its inputs (descriptors) and the paths it is given, and writes only its staging folder | WRK.T01 |
| `seccomp` | A classic BPF filter (x86_64, aarch64): sockets, tracing, mounts, namespaces, modules, keyrings, io_uring and the other table end the worker; `clone` into a namespace ends it; `clone3` answers ENOSYS | WRK.T01 |
| `child` | The worker's side (`<program> bounded-worker`): maps its inputs read-only, confines itself, runs one job, answers once | WRK.T01 |
| `sealed` | Inputs as sealed memory files (shrink, grow, write and seal sealed); a 64 MiB input travels as a descriptor | WRK.T01 |
| `staging` | Outputs hashed again after the worker has ended (regular file, no link, length, BLAKE3) and adopted by hash (`Adopt`, `ContentDir`) | WRK.T01, M8.R1 |
| `limits` | `Limits` with the architecture's worker ceilings per cluster; `Hold` (kernel, fallback, missing) per limit; `Trust`: confined, or trusted with what is missing named (R0517); `Requirement::Confined` refuses an unconfined run | WRK.T01, D17.6 |
| `admission` | `Lease` (the seam stage 018's pool mints with `Lease::new`) and a plain `Budget`; a run refuses a lease that does not cover its limits | WRK.T03, E1 |
| `cache` | `WorkerCache`: content-addressed (BLAKE3 of length-prefixed inputs), a byte cap, least recently used given up; never a document head | WRK.T03, M8.R4, D10.3 |
| `guest` | `GuestRuntime`, the runner seam, with fuel and a memory cap and no imports; `InTree`, a small interpreter of a WebAssembly subset (one memory, `i32`, no calls) | WRK.T02, M8.R2, D09.6 |

Where the kernel cannot hold a limit the report says which and why: memory falls back to the
data-segment limit, CPU to a CPU-time limit and the deadline; files, system calls, network and
processes are reported missing and the worker labelled trusted. The job that forks without end
is refused unless the kernel holds a process limit.

Entry points: `lince-interface bounded-worker` (`development`, first thing), `lince
bounded-worker` (`crates/lince/src/main.rs` → `product::bounded_worker`), and the crate's own
`lince-bounded-worker` for its tests.

**Laboratory showcase.** The Laboratory panel has a "Workers" button beside "Sand resources";
its page shows "Greedy worker" and "Endless guest" above the lines, a frame meter, and each
worker's report (outcome, trust, each limit, byte counters, the ending's four events). The
frame meter measures how late the **Content thread** takes a turn asked for every 16 ms while
the worker runs — not the Stage's frames (see Remaining).

## How to replay

```bash
cargo test -p lince-worker                      # unit tests and tests/b53.rs
cargo test -p lince-interface driver::workers   # the page's jobs
cargo xtask workspace showcase <new-directory>  # includes workspace-058a-bounded-workers.case
```

`crates/interface/cases/workspace-058a-bounded-workers.case` (tag `workspace`, in `BUNDLED`)
opens the Laboratory, the Workers page, runs both jobs and waits for "Greedy worker: stopped at
its memory limit" and "Endless guest: stopped at its fuel limit…" in "Laboratory status".

## Expected results (fixture B53)

| Test (`crates/worker/tests/b53.rs`) | Expected | Needs |
| --- | --- | --- |
| 64 MiB input, digest | Completed; frames under 4 KiB; worker memory peak under 64 MiB with a 48 MiB cap (when a cgroup is held); output adopted by hash; ending within budget | nothing (the peak check only with a cgroup) |
| Allocate past the cap | Stopped at the memory limit (cgroup OOM kill, or the data-segment limit's abort) | nothing |
| Endless guest | Stopped at its fuel limit after exactly 2,000,000 instructions | nothing |
| Fork without end | Stopped at the process limit, ending within budget | a delegated cgroup with `pids`; otherwise refused and reported as not proved |
| Open a socket | Ended by the system-call filter; with the namespace only, denied | seccomp or a network namespace; otherwise not proved |
| Read outside the inputs | Denied | Landlock; otherwise not proved |
| Cancel a spinning worker | Cancelled; events in order; lease back within `CANCELLATION_BUDGET` (250 ms) | nothing |
| Spin past the deadline | Stopped at the time limit; the test's own thread never more than 100 ms late | nothing |

A test whose limit the kernel cannot hold prints "not proved on this kernel" and passes without
claiming it; CI's runner probably has no delegated cgroup and may refuse unprivileged user
namespaces, so the owner's machine is where the full table is proved.

## Places least sure to compile

- `launcher.rs`: the `pre_exec` closure (libc `setrlimit`, `setpriority`, `prctl`, `unshare`,
  `syscall(SYS_close_range)` argument types on glibc versus musl), `rustix::event::poll` with
  `Timespec { .. as _ }`, matching `Err(rustix::io::Errno::INTR)`, the `Driven` tuple closures.
- `landlock.rs` and `seccomp.rs`: variadic `libc::syscall` / `libc::prctl` argument types; the
  `#[allow(dead_code, reason)]` on the kernel structures.
- `guest.rs`: slice-versus-array comparisons in the header check.
- Clippy with warnings denied: casts, `format!` arguments.

## Crates the owner may add

None is required. The architecture's candidates were not in `Cargo.lock`, so their parts are
written against the kernel directly or behind a seam:

- `landlock` and `seccompiler`: replaced by `landlock.rs` and `seccomp.rs` (the kernel's UAPI).
- `wasmtime` (with fuel): `guest::GuestRuntime` is the seam; `InTree` runs only a subset, so
  the first real guest (a GLB parser against B15's hostile files) waits for it.

## Remaining

- Compile, lint and run; fix what CI reports.
- The frame-meter proof on the Stage's own frames ("frames on time meanwhile"): the page measures
  the Content thread; a Stage-side meter or a `stage-proof` run beside a worker is still to do.
- The GLB parser guest and B15's hostile files (needs a full runtime, see above).
- Long-lived workers (the CAD kernel, 059): one job per process today; inputs for later jobs need
  descriptors sent over the channel (`SCM_RIGHTS`), and the cache's checkpoints at a stride
  (D10.3) belong to 059.
- Join the frame-adjacent pool of stage 018: its leases through `Lease::new`.
- D21.11: GPL programs (LAMMPS, Open Babel, Gmsh) run only as separate processes through
  `Launcher::new(program, args, …)`; checking a machine-learned model's licence before it is
  fetched is not code here yet.
- Measure the cancellation budget (250 ms is a proposed bound inside R0806's 2 s) and replace the
  importer ceiling (256 MiB) with a measured cap at stage 076.
- Verify on the owner's machine that a leaf can be made beside the program's cgroup in the Park
  session (else set `LINCE_WORKER_CGROUP` to a delegated folder).
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
