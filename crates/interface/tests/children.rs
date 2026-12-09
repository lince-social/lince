//! P-66 and P-67 in lince-interface: a capability the session gives the program is never passed on to
//! what it starts, and what it starts begins at the process's base priority. A test binary of its
//! own without libtest's threads (`harness = false`): `caps::clear_inherited` is meant for a
//! process with one thread, and the kernel refuses a new user namespace to a process with more.
//! It builds the Program's own `caps.rs`, `launch.rs` and `priority.rs`, which depend on nothing
//! else of the crate.
//!
//! 1. Without a capability (the program without a grant): the clear changes nothing and fails
//!    silently, and a launched program holds nothing.
//! 2. A raised thread's workers: `Plan::apply` raises the Stage thread 10 below the base and marks
//!    it `SCHED_RESET_ON_FORK`, so a worker thread it starts reads nice 0, and a program it starts
//!    too. That needs the grant itself (a capability in a user namespace does not lower nice
//!    values), which this machine's test runs do not have: there the mark is checked where a
//!    thread may move (a base set 12 above the thread, the thread raised to 2 above its own value,
//!    marked, its worker not), and the part with nice 0 says it was left out.
//! 3. In a user namespace, this process takes the state the NixOS wrapper hands the real program:
//!    `CAP_SYS_NICE` permitted, effective, inheritable and ambient. A program launched then holds
//!    it (the leak); after `caps::clear_inherited` this process still holds it (permitted and
//!    effective) and programs launched from the main thread and from a thread made afterwards hold
//!    nothing: no `CapPrm`, `CapEff`, `CapInh` or `CapAmb` bit in their `/proc/<pid>/status`.
//! 4. A program started through `launch::at_nice` from a thread below the base starts at the base.
//!    Without a grant a thread may only move up, so the test's thread stays at its own nice value
//!    and the base is set above it; in the program a raised thread moves up to the base the same
//!    way, and its grant moves it back.
//!
//! The parts that move a thread up need room under nice 19: under the shared build guard, which
//! runs everything at 19, they say they were left out.

#[path = "../src/caps.rs"]
#[allow(
    dead_code,
    reason = "the run record's part of the module is not exercised here"
)]
mod caps;
#[path = "../src/launch.rs"]
#[allow(
    dead_code,
    reason = "tests/driver_env.rs exercises the driver settings' part"
)]
mod launch;
#[path = "../src/priority.rs"]
#[allow(
    dead_code,
    reason = "the run record's part of the module is not exercised here"
)]
mod priority;

use std::process::Child;
use std::time::Duration;

use caps::Sets;
use priority::{Class, Plan};
use rustix::thread::{
    CapabilitySet, CapabilitySets, UnshareFlags, configure_capability_in_ambient_set,
    set_capabilities,
};

const SYS_NICE: u64 = 1 << 23;

/// A program launched as lince-interface launches one (`launch::program`, the window's `--program`),
/// that stays until killed.
fn start_program() -> Child {
    launch::program("exec sleep 30", "wayland-test", None)
        .spawn()
        .expect("a launched program")
}

/// What a launched program holds, read from its `/proc/<pid>/status`; then it is ended.
fn holds(mut child: Child) -> Sets {
    let sets = Sets::of_process(child.id()).expect("the program's status");
    let _ = child.kill();
    let _ = child.wait();
    sets
}

/// The nice value a launched program started at; then it is ended.
fn nice_of(mut child: Child) -> i32 {
    let pid = rustix::process::Pid::from_raw(child.id() as i32);
    let nice = rustix::process::getpriority_process(pid).expect("the program's nice value");
    let _ = child.kill();
    let _ = child.wait();
    nice
}

/// The calling thread's nice value.
fn own_nice() -> i32 {
    rustix::process::getpriority_process(None).expect("this thread's nice value")
}

/// The NixOS wrapper's state in a new user namespace: `CAP_SYS_NICE` in every set. Refused where
/// unprivileged user namespaces are off.
fn take_the_wrappers_state() -> Result<(), String> {
    let mut tries = 0;
    loop {
        // SAFETY: CLONE_NEWUSER alone (no CLONE_FILES, so no thread can see a file table
        // change); the process has one thread, as the kernel requires for a new user namespace.
        match unsafe { rustix::thread::unshare_unsafe(UnshareFlags::NEWUSER) } {
            Ok(()) => break,
            Err(rustix::io::Errno::INVAL) if tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(format!("unshare(CLONE_NEWUSER): {e}")),
        }
    }
    let nice = CapabilitySet::SYS_NICE;
    set_capabilities(
        None,
        CapabilitySets {
            effective: nice,
            permitted: nice,
            inheritable: nice,
        },
    )
    .map_err(|e| format!("capset: {e}"))?;
    configure_capability_in_ambient_set(nice, true)
        .map_err(|e| format!("PR_CAP_AMBIENT_RAISE: {e}"))
}

fn main() {
    let base = launch::remember_base_nice();

    let start = caps::clear_inherited();
    assert!(
        start.ambient_cleared && start.inheritable_cleared,
        "nothing to clear is no failure: {start:?}"
    );
    assert_eq!((start.after.ambient, start.after.inheritable), (0, 0));
    let child = holds(start_program());
    assert!(
        child.is_empty(),
        "a program launched without a grant holds nothing: {child:?}"
    );
    println!(
        "children: without a capability: the clear is silent, a launched program holds {child:?}"
    );

    let stage = std::thread::spawn(move || {
        let raised = Plan { raised: true, base }.apply(Class::Stage);
        let marked = priority::resets_on_fork();
        let worker = std::thread::spawn(|| (own_nice(), priority::resets_on_fork()))
            .join()
            .expect("a worker");
        let program = nice_of(start_program());
        (raised, marked, worker, program)
    });
    match stage.join().expect("the raised thread") {
        (Ok(nice), marked, (worker, worker_marked), program) => {
            assert_eq!(nice, base - 10, "the Stage's class");
            assert!(
                marked && !worker_marked,
                "the raised thread is marked, its worker is not"
            );
            let normal = nice.max(0);
            assert_eq!(
                (worker, program),
                (normal, normal),
                "a raised thread's worker and program start at nice 0"
            );
            println!(
                "children: a thread raised to nice {nice}: its worker at {worker}, a program it started at {program}"
            );
        }
        (Err(refused), ..) => {
            if base > 17 {
                println!(
                    "children: SKIP a raised thread's worker: no grant ({refused}), and nice {base} leaves no room above"
                );
            } else {
                let moved = std::thread::spawn(move || {
                    let nice = Plan {
                        raised: true,
                        base: base + 12,
                    }
                    .apply(Class::Stage)
                    .expect("a thread may move up");
                    let worker = std::thread::spawn(|| (own_nice(), priority::resets_on_fork()))
                        .join()
                        .expect("a worker");
                    (nice, priority::resets_on_fork(), worker)
                });
                let (nice, marked, (worker, worker_marked)) =
                    moved.join().expect("the thread raised below its base");
                assert_eq!(
                    (nice, marked, worker_marked),
                    (base + 2, true, false),
                    "raised below its base: marked; its worker not"
                );
                assert_eq!(worker, nice, "the kernel resets only a value below 0");
                println!(
                    "children: SKIP a raised thread's worker at nice 0: no grant ({refused}); a thread raised below its base is marked SCHED_RESET_ON_FORK and its worker is not"
                );
            }
        }
    }

    match take_the_wrappers_state() {
        Err(e) => println!("children: SKIP the wrapper's state: {e}"),
        Ok(()) => {
            let me = Sets::of_this_thread();
            assert_eq!(
                me,
                Sets {
                    inheritable: SYS_NICE,
                    permitted: SYS_NICE,
                    effective: SYS_NICE,
                    ambient: SYS_NICE
                },
                "the wrapper's state"
            );
            let leaked = holds(start_program());
            assert_eq!(
                (leaked.permitted, leaked.effective, leaked.ambient),
                (SYS_NICE, SYS_NICE, SYS_NICE),
                "without the clear a launched program inherits the capability: {leaked:?}"
            );
            let start = caps::clear_inherited();
            assert_eq!(
                (start.before.ambient, start.before.inheritable),
                (SYS_NICE, SYS_NICE),
                "{start:?}"
            );
            assert_eq!(
                start.after,
                Sets {
                    inheritable: 0,
                    permitted: SYS_NICE,
                    effective: SYS_NICE,
                    ambient: 0
                },
                "the program keeps using it; nothing to pass on: {start:?}"
            );
            assert!(start.after.sys_nice() && !start.after.passes_on());
            assert_eq!(start.threads, 1);
            let from_main = holds(start_program());
            let from_thread = std::thread::spawn(|| holds(start_program()))
                .join()
                .expect("a thread made after the clear");
            assert!(
                from_main.is_empty(),
                "launched from the main thread after the clear: {from_main:?}"
            );
            assert!(
                from_thread.is_empty(),
                "launched from a later thread: {from_thread:?}"
            );
            println!(
                "children: the wrapper's state: a launched program held {leaked:?} before the clear; after it, from the main thread {from_main:?}, from a later thread {from_thread:?}; this process keeps {:?}",
                start.after
            );
        }
    }

    assert_eq!(
        nice_of(launch::at_base(start_program)),
        base,
        "from a thread at the base: at the base"
    );
    let (child, back) = launch::at_nice(base - 1, start_program);
    assert_eq!(
        (nice_of(child), back),
        (base, Ok(())),
        "a thread above the base does not move"
    );
    let below = std::thread::spawn(move || {
        if base > 17 {
            return None;
        }
        let (child, back) = launch::at_nice(base + 2, start_program);
        Some((nice_of(child), back, own_nice()))
    });
    match below.join().expect("the thread below the base") {
        None => println!(
            "children: SKIP a thread below the base: this process runs at nice {base}, no room above"
        ),
        Some((started, back, after)) => {
            assert_eq!(
                started,
                base + 2,
                "a program started from a thread below the base starts at the base"
            );
            match back {
                Ok(()) => assert_eq!(
                    after, base,
                    "with a grant the thread takes its own value back"
                ),
                Err(e) => {
                    assert!(
                        matches!(e, rustix::io::Errno::ACCESS | rustix::io::Errno::PERM),
                        "only the missing grant refuses it: {e}"
                    );
                    assert_eq!(
                        after,
                        base + 2,
                        "without a grant the thread stays at the base"
                    );
                }
            }
            println!(
                "children: a program started from a thread at nice {base} with the base at {}: nice {started}; the thread's own value back: {back:?}",
                base + 2
            );
        }
    }
    println!("children: ok");
}
