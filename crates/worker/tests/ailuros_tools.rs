//! The Ailuros tool-adapter checks (Authoring, "Choose and qualify tools"; Performance, "Stop").
//!
//! Nearly nothing here starts KiCad, ngspice, Icarus, OpenROAD or Cargo, and nearly nothing here
//! needs them: every rule the Record names is a **decision** the adapter layer takes before or
//! after the program runs, and each one is driven directly. `worker_failure`'s cases — a missing
//! provider, oversized output, cancellation, malformed output and revocation between completion
//! and adoption — are exercised by running [`lince_worker::tool::run`] and
//! [`lince_worker::tool::interpret`] against made-up [`ToolReport`]s and staged bytes, so the
//! assertions hold on a machine with no delegated cgroup and no tool installed.
//!
//! Those made-up reports are now the **real** shape the launcher produces for a tool
//! ([`lince_worker::launcher::Launcher::run_tool`]): any exit the tool reached completes, carrying
//! the number it exited with, and the captured standard output arrives as bytes with a flag
//! saying whether it was cut. Every rule here is therefore re-proved against the path the tool
//! actually takes, not against the method protocol it never spoke.
//!
//! The one case that needs a real child is a hung child, which fixture B53 already covers from
//! the registered-method side (`tests/b53.rs`); this file asserts the budget arithmetic of a
//! cancellation, that no queued job starts after one, and — on a kernel that can hold it, loudly
//! skipped where it cannot — that one whole dispatch really goes through the confining shim.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lince_worker::closure::{Closure, Excess, Limitsx, admit, unbundle};
use lince_worker::launcher::{
    CANCELLATION_BUDGET, Cause, Counters, Ending, MAX_CAPTURE, MAX_INPUTS, ToolRequest,
};
use lince_worker::protocol::JobResult;
use lince_worker::seccomp::{self, Sockets};
use lince_worker::tool::cargo;
use lince_worker::tool::elf;
use lince_worker::tool::kicad::{self, ReadLimits};
use lince_worker::tool::ngspice::{self, Command};
use lince_worker::tool::openroad;
use lince_worker::tool::profile::{Profile, SelfTest, native, native_for};
use lince_worker::tool::{
    self, Adapter, Arg, Invocation, Outcome2, Refused, Staged, adapters, declared_readable,
    interpret, isolation, preflight, preflight_invocation, prepare, prepare_tree,
    prepare_tree_within,
};
use lince_worker::limits::Interfaces;
use lince_worker::tool::espflash;
use lince_worker::tool::esptool;
use lince_worker::{
    Budget, Cancel, ContentDir, Discard, Enforcement, Hold, Input, Job, Launcher, Limits, MIB,
    Outcome, Requirement, SealedBlob, Staging, TOOL_COMMAND, ToolJob, ToolReport,
};

// ---------------------------------------------------------------------------- fixtures

/// The divider netlist of Ailuros 10, as `kicad-cli sch export netlist --format kicadxml` writes
/// it: three nets and seven component terminals.
const DIVIDER_NETLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<export version="E">
  <design>
    <source>divider.kicad_sch</source>
  </design>
  <components>
    <comp ref="J1"><value>Conn_01x03</value></comp>
    <comp ref="R1"><value>1k</value></comp>
    <comp ref="R2"><value>1k</value></comp>
  </components>
  <nets>
    <net code="1" name="VIN">
      <node ref="J1" pin="1"/>
      <node ref="R1" pin="1"/>
    </net>
    <net code="2" name="SENSE">
      <node ref="J1" pin="2"/>
      <node ref="R1" pin="2"/>
      <node ref="R2" pin="1"/>
    </net>
    <net code="3" name="RET">
      <node ref="J1" pin="3"/>
      <node ref="R2" pin="2"/>
    </net>
  </nets>
</export>
"#;

/// The Record's `divider.cir`, verbatim: it carries its own control section.
const DIVIDER_CIR: &str = "Divider operating point\n\
                           Vtest VIN 0 DC 5\n\
                           R1 VIN SENSE 1k\n\
                           R2 SENSE 0 1k\n\
                           *Rmeter SENSE 0 1k\n\
                           .control\n\
                           op\n\
                           print v(sense) i(vtest)\n\
                           quit\n\
                           .endc\n\
                           .end\n";

/// A `pcb drc --schematic-parity` text report with one violation.
const DRC_REPORT: &str = "** Drc report for divider.kicad_pcb **\n\
                          ** Created on 2026-12-16 **\n\
                          \n\
                          ** Found 1 DRC violations **\n\
                          [clearance]: Clearance violation (clearance 0.2000 mm; actual 0.1000 mm)\n\
                          \u{20}   Local override; Severity: error\n\
                          \u{20}   @(21.0000 mm, 7.5400 mm): Track [SENSE] on B.Cu\n\
                          \n\
                          ** Found 0 unconnected pads **\n\
                          ** Found 0 Footprint errors **\n\
                          ** End of Report **\n";

// ---------------------------------------------------------------------------- helpers

fn sealed(name: &str, bytes: &[u8]) -> Input {
    Input::Sealed(SealedBlob::from_bytes(name, bytes).expect("sealed memory"))
}

/// Every declared input handle of `adapter`, each holding the same placeholder bytes.
fn every_input(adapter: &Adapter) -> BTreeMap<&'static str, Input> {
    adapter
        .inputs
        .iter()
        .map(|name| (*name, sealed(name, b"declared member")))
        .collect()
}

fn choices_for(adapter: &Adapter) -> BTreeMap<&'static str, &'static str> {
    adapter
        .arguments
        .iter()
        .filter_map(|arg| match arg {
            Arg::Choice { name, allowed } => Some((*name, allowed[0])),
            _ => None,
        })
        .collect()
}

/// Every limit held by the kernel: what a confined worker reports.
fn all_held() -> Enforcement {
    let kernel = Hold::Kernel("held in this test".into());
    Enforcement {
        memory: kernel.clone(),
        cpu: kernel.clone(),
        processes: kernel.clone(),
        files: kernel.clone(),
        system_calls: kernel.clone(),
        network: kernel,
        staging: Staging::NoExecute,
        interfaces: Interfaces::None,
    }
}

/// What the launcher reports for a tool that reached an exit of its own. **Any exit completes**,
/// zero or not: reading the number is this layer's decision, which is what these tests drive.
fn exited(status: i32) -> Outcome {
    Outcome::Completed(JobResult::Tool {
        status,
        outputs: Vec::new(),
    })
}

/// One tool report as [`Launcher::run_tool`](lince_worker::launcher::Launcher::run_tool) makes
/// them: the outcome, what the kernel held, the status that goes with the outcome, and nothing
/// captured. A test that needs captured text or a staged listing sets those fields itself.
fn report_of(outcome: Outcome, enforcement: Option<Enforcement>) -> ToolReport {
    let status = match &outcome {
        Outcome::Completed(JobResult::Tool { status, .. }) => Some(*status),
        _ => None,
    };
    ToolReport {
        outcome,
        enforcement,
        counters: Counters::default(),
        adopted: Vec::new(),
        ending: None,
        elapsed: Duration::ZERO,
        status,
        staged: Vec::new(),
        stdout: Vec::new(),
        stderr: Vec::new(),
        stdout_truncated: false,
        stderr_truncated: false,
    }
}

/// The same, with captured standard output: what the shim wrote to the capture file and the
/// launcher read back.
fn report_saying(outcome: Outcome, said: &str, truncated: bool) -> ToolReport {
    ToolReport {
        stdout: said.as_bytes().to_vec(),
        stdout_truncated: truncated,
        ..report_of(outcome, Some(all_held()))
    }
}

fn skip(test: &str, why: &str) {
    eprintln!("{test}: not proved on this kernel: {why}");
}

/// `/bin/sh`, when this host has one.
fn shell() -> Option<PathBuf> {
    let sh = PathBuf::from("/bin/sh");
    sh.is_file().then_some(sh)
}

/// The program that answers `bounded-tool`: this crate's own worker side, which is what confines
/// a reviewed tool. A test harness is not that program, so a real dispatch names it.
fn shim() -> PathBuf {
    env!("CARGO_BIN_EXE_lince-bounded-worker").into()
}

/// The names of everything a content store holds, by hash.
fn store_contents(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(root)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// A prepared `kicad.sch.netlist` invocation with a provider that exists and reports `10.0`.
fn prepared(scratch: &Path, adapter: &'static Adapter) -> Invocation {
    prepare(adapter, every_input(adapter), choices_for(adapter), scratch)
        .expect("a prepared invocation")
}

// ------------------------------------------------- fixed argument construction

#[test]
fn prepare_refuses_a_value_outside_its_closed_set_and_lets_no_caller_string_reach_argv() {
    let scratch = tempfile::tempdir().expect("scratch");
    let build = tool::adapter("cargo.build").expect("cargo.build is registered");

    // A value outside the closed set, however plausible it looks.
    let hostile = String::from("riscv32imc-unknown-none-elf; rm -rf /");
    let refused = prepare(
        build,
        every_input(build),
        BTreeMap::from([("target", hostile.as_str())]),
        scratch.path(),
    )
    .expect_err("a target outside the set");
    assert_eq!(
        refused,
        Refused::Argument {
            name: "target".into(),
            value: hostile
        }
    );

    // A choice the adapter does not declare is refused rather than ignored.
    assert!(matches!(
        prepare(
            build,
            every_input(build),
            BTreeMap::from([("target", "riscv32imc-unknown-none-elf"), ("jobs", "64")]),
            scratch.path(),
        ),
        Err(Refused::Argument { .. })
    ));

    // A missing declared member. `cargo.build` is handed a tree, so its members are named by the
    // project-relative path they are staged at: the lockfile is `Cargo.lock`, where Cargo looks.
    let mut short = every_input(build);
    short.remove(cargo::LOCKFILE);
    assert_eq!(
        prepare(
            build,
            short,
            BTreeMap::from([("target", "riscv32imc-unknown-none-elf")]),
            scratch.path(),
        )
        .expect_err("a missing lockfile"),
        Refused::MissingInput(cargo::LOCKFILE)
    );

    // The accepted value arrives as a freshly allocated String; what reaches argv is the
    // adapter's own static word, and every other word is fixed or a path in the scratch folder.
    let chosen = String::from("riscv32imc-unknown-none-elf");
    let inv = prepare(
        build,
        every_input(build),
        BTreeMap::from([("target", chosen.as_str())]),
        scratch.path(),
    )
    .expect("a prepared build");
    assert!(inv.only_fixed_parts(), "a caller string reached argv");
    let argv: Vec<String> = inv
        .argv()
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    assert_eq!(argv[0], "build");
    assert_eq!(argv[1], "--locked");
    // The namespace has no interfaces; this makes a build say so instead of waiting on a network
    // it does not have, and a build script that starts Cargo itself inherits the same.
    assert_eq!(argv[2], "--offline");
    // The profile the firmware artifact records, and the one that decides where the ELF lands.
    assert_eq!(argv[3], "--release");
    assert_eq!(argv[4], "--target");
    assert_eq!(argv[5], "riscv32imc-unknown-none-elf");
    assert_eq!(argv[6], "--manifest-path");
    // The staged tree's entry point: a real `Cargo.toml`, with `Cargo.lock` beside it, inside
    // this invocation's own folder. A renamed handle would not have been a project.
    assert!(
        Path::new(&argv[7]).starts_with(scratch.path()),
        "the manifest is a staged path, not caller text"
    );
    assert_eq!(
        Path::new(&argv[7]),
        inv.input_dir().join(cargo::MANIFEST),
        "--manifest-path points at the staged Cargo.toml"
    );
    assert!(inv.input_dir().join(cargo::LOCKFILE).is_file());
    // The project's own configuration, staged with the tree: Cargo would not find it from the
    // staging folder it runs in.
    assert_eq!(argv[8], "--config");
    assert_eq!(
        Path::new(&argv[9]),
        inv.input_dir().join(cargo::PROJECT_CONFIG)
    );
    // The source replacement this adapter writes for itself, at a fixed path of its own, last, so
    // it wins every key both files set.
    assert_eq!(argv[10], "--config");
    assert_eq!(
        Path::new(&argv[11]),
        inv.input_dir().join(cargo::VENDORED_CONFIG)
    );
    assert_eq!(argv.len(), 12, "no argument is added and none is dropped");
    assert_eq!(inv.chosen(), [("target", "riscv32imc-unknown-none-elf")]);

    // Every registered adapter builds an argv of fixed parts alone.
    for adapter in adapters() {
        let inv = prepared(scratch.path(), adapter);
        assert!(inv.only_fixed_parts(), "{}", adapter.id);
        for name in adapter.inputs {
            assert!(
                inv.input_dir().join(tool::staged_input(adapter, name)).is_file(),
                "{}: {name} was not staged",
                adapter.id
            );
        }
    }
}

// ------------------------------------------------- availability and version review

#[test]
fn a_missing_provider_is_unavailable_and_an_unreviewed_version_is_refused() {
    let scratch = tempfile::tempdir().expect("scratch");
    let netlist = tool::adapter("kicad.sch.netlist").expect("registered");
    let budget = Budget::new(Limits::CAD_KERNEL.memory, Limits::CAD_KERNEL.cores);
    let whole = budget.free();
    let cancel = Cancel::new().expect("a cancel");
    let mut store = ContentDir::new(scratch.path().join("store")).expect("store");

    // No installation selected at all.
    let inv = prepared(scratch.path(), netlist);
    let outcome = tool::run(inv, &budget, &cancel, &mut store);
    assert!(
        matches!(&outcome, Outcome2::Unavailable(why) if why.contains("kicad-cli")),
        "{}",
        outcome.words()
    );
    assert_eq!(budget.free(), whole, "no lease was taken");
    assert!(store_contents(&scratch.path().join("store")).is_empty());

    // Selected, but the file is not there.
    let mut profile = Profile::empty();
    let absent = scratch.path().join("absent").join("kicad-cli");
    profile
        .select("kicad.sch.netlist", absent)
        .expect("a selection is recorded even when the file is absent");
    let provider = profile.provider("kicad.sch.netlist").expect("provider");
    let inv = prepared(scratch.path(), netlist).provided_by(provider);
    let outcome = tool::run(inv, &budget, &cancel, &mut store);
    assert!(
        matches!(&outcome, Outcome2::Unavailable(why) if why.contains("not present")),
        "{}",
        outcome.words()
    );
    assert_eq!(budget.free(), whole, "no lease was taken");

    // Present, but the version was never reviewed.
    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("kicad-cli"), b"#!/bin/false\n").expect("a stand-in installation");
    let mut profile = Profile::empty();
    profile
        .select("kicad.sch.netlist", bin.join("kicad-cli"))
        .expect("selected");
    assert!(profile.retest("kicad.sch.netlist", Some("9.0".into())).is_some());
    let provider = profile.provider("kicad.sch.netlist").expect("provider");
    assert!(!provider.reviewed);
    let inv = prepared(scratch.path(), netlist).provided_by(provider);
    let outcome = tool::run(inv, &budget, &cancel, &mut store);
    assert_eq!(
        outcome,
        Outcome2::Refused(Refused::UnreviewedVersion("9.0".into()))
    );
    assert_eq!(budget.free(), whole, "no lease was taken");

    // Present and reviewed, but with no version reported at all: still not verified.
    let mut profile = Profile::empty();
    profile
        .select("kicad.sch.netlist", bin.join("kicad-cli"))
        .expect("selected");
    let provider = profile.provider("kicad.sch.netlist").expect("provider");
    let inv = prepared(scratch.path(), netlist).provided_by(provider);
    assert!(matches!(
        tool::run(inv, &budget, &cancel, &mut store),
        Outcome2::Refused(Refused::UnreviewedVersion(_))
    ));
    assert!(store_contents(&scratch.path().join("store")).is_empty());
}

#[test]
fn missing_isolation_is_an_unavailable_job_and_nothing_runs() {
    let scratch = tempfile::tempdir().expect("scratch");
    let netlist = tool::adapter("kicad.sch.netlist").expect("registered");

    // Before anything is started: without a cgroup base, memory, CPU and the process count are
    // held nowhere, so the job is refused and the program is never spawned.
    let launcher = Launcher::new("/nonexistent/kicad-cli", Vec::new(), scratch.path())
        .with_cgroups(Err("no delegated cgroup on this kernel".into()));
    assert_eq!(
        preflight(netlist, &launcher),
        Err(Refused::NoIsolation(vec!["memory", "cpu", "processes"]))
    );

    // After it ran: a worker that did not hold every limit is unavailable, naming the holds.
    let mut partly = all_held();
    partly.files = Hold::Missing("no Landlock on this kernel".into());
    partly.system_calls = Hold::Missing("no seccomp filter".into());
    assert_eq!(
        isolation(Some(&partly), Requirement::Confined),
        Err(Refused::NoIsolation(vec!["files", "system calls"]))
    );
    assert_eq!(
        isolation(None, Requirement::Confined),
        Err(Refused::NoIsolation(tool::HOLDS.to_vec()))
    );

    // And the whole interpretation says so, adopting nothing, even for a completed tool.
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");
    let inv = prepared(scratch.path(), netlist);
    fs::write(inv.output_dir().join("netlist.xml"), DIVIDER_NETLIST).expect("a staged netlist");
    let cancel = Cancel::new().expect("a cancel");
    let outcome = interpret(
        &inv,
        Some("10.0".into()),
        report_of(exited(0), Some(partly)),
        &cancel,
        &mut store,
    );
    match &outcome {
        Outcome2::Unavailable(why) => {
            assert!(why.contains("files") && why.contains("system calls"), "{why}");
        }
        other => panic!("a degraded run must never complete: {}", other.words()),
    }
    assert!(
        store_contents(&root).is_empty(),
        "a degraded run publishes nothing"
    );
}

// ------------------------------------------------- outputs: validate before adoption

#[test]
fn an_oversized_a_malformed_and_a_revoked_result_each_adopt_nothing() {
    let scratch = tempfile::tempdir().expect("scratch");
    let netlist = tool::adapter("kicad.sch.netlist").expect("registered");
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");
    // A netlist export that exited cleanly: the declared output decides everything that follows.
    let answered = || exited(0);

    // One good result first: this is the last good result that must stay readable.
    let good = prepared(scratch.path(), netlist);
    fs::write(good.output_dir().join("netlist.xml"), DIVIDER_NETLIST).expect("staged");
    let cancel = Cancel::new().expect("a cancel");
    let outcome = interpret(
        &good,
        Some("10.0".into()),
        report_of(answered(), Some(all_held())),
        &cancel,
        &mut store,
    );
    let kept = match &outcome {
        Outcome2::Completed {
            outputs,
            diagnostics,
            version,
            ..
        } => {
            assert_eq!(outputs.len(), 1);
            assert_eq!(outputs[0].name, "netlist.xml");
            assert_eq!(version.as_deref(), Some("10.0"));
            assert!(
                diagnostics.iter().any(|line| line.contains("net SENSE")),
                "{diagnostics:?}"
            );
            outputs[0].kept.clone()
        }
        other => panic!("the good result: {}", other.words()),
    };
    let readable = fs::read_to_string(&kept).expect("the adopted netlist");
    assert_eq!(readable, DIVIDER_NETLIST);
    let after_good = store_contents(&root);
    assert_eq!(after_good.len(), 1);

    // Oversized: refused unread, nothing added.
    let big = prepared(scratch.path(), netlist);
    let cap = netlist.max_output_bytes;
    fs::write(
        big.output_dir().join("netlist.xml"),
        vec![b'x'; cap as usize + 1],
    )
    .expect("staged");
    let outcome = interpret(
        &big,
        Some("10.0".into()),
        report_of(answered(), Some(all_held())),
        &cancel,
        &mut store,
    );
    assert_eq!(
        outcome,
        Outcome2::Refused(Refused::OversizedOutput {
            name: "netlist.xml".into(),
            len: cap + 1
        })
    );
    assert_eq!(store_contents(&root), after_good, "nothing was added");

    // Malformed: a document type declaration is refused, and so is a netlist with no net.
    for bad in [
        "<!DOCTYPE export SYSTEM \"x.dtd\">\n<export version=\"E\"><nets/></export>",
        "<export version=\"E\"><nets/></export>",
    ] {
        let wrong = prepared(scratch.path(), netlist);
        fs::write(wrong.output_dir().join("netlist.xml"), bad).expect("staged");
        let outcome = interpret(
            &wrong,
            Some("10.0".into()),
            report_of(answered(), Some(all_held())),
            &cancel,
            &mut store,
        );
        assert!(
            matches!(
                &outcome,
                Outcome2::Refused(Refused::MalformedOutput { name, .. }) if name == "netlist.xml"
            ),
            "{}",
            outcome.words()
        );
        assert_eq!(store_contents(&root), after_good, "nothing was added");
    }

    // Revocation between completion and adoption: the bytes are good, the grant is gone.
    let revoked = prepared(scratch.path(), netlist);
    fs::write(revoked.output_dir().join("netlist.xml"), DIVIDER_NETLIST).expect("staged");
    let withdrawn = Cancel::new().expect("a cancel");
    withdrawn.cancel();
    let outcome = interpret(
        &revoked,
        Some("10.0".into()),
        report_of(answered(), Some(all_held())),
        &withdrawn,
        &mut store,
    );
    assert_eq!(outcome, Outcome2::Refused(Refused::Revoked));
    assert_eq!(store_contents(&root), after_good, "nothing was added");

    // And the last good result is still readable, unchanged.
    assert_eq!(fs::read_to_string(&kept).expect("still there"), DIVIDER_NETLIST);
}

#[test]
fn withdrawal_while_the_result_is_held_for_publication_clears_the_holding_folder() {
    let dir = tempfile::tempdir().unwrap();
    let adapter = tool::adapter("kicad.sch.netlist").unwrap();
    let inv = prepared(dir.path(), adapter);
    fs::write(inv.output_dir().join("netlist.xml"), DIVIDER_NETLIST).unwrap();
    let staged = Staged::collect(adapter, inv.output_dir()).unwrap();
    let hold = dir.path().join("temporary-hold");
    let root = dir.path().join("kept");
    let mut store = ContentDir::new(&root).unwrap();
    let revoked = || hold.join("netlist.xml").metadata().is_ok_and(|m| m.len() > 0);
    assert_eq!(staged.adopt_into(&hold, &revoked, &mut store), Err(Refused::Revoked));
    assert!(!hold.exists());
    assert!(store_contents(&root).is_empty());
}

#[test]
fn an_undeclared_staged_file_is_discarded_and_never_adopted() {
    let scratch = tempfile::tempdir().expect("scratch");
    let netlist = tool::adapter("kicad.sch.netlist").expect("registered");
    let inv = prepared(scratch.path(), netlist);
    fs::write(inv.output_dir().join("netlist.xml"), DIVIDER_NETLIST).expect("staged");
    fs::write(inv.output_dir().join("private-notes.txt"), b"not yours").expect("staged");
    let staged = Staged::collect(netlist, inv.output_dir()).expect("collected");
    assert_eq!(staged.names(), ["netlist.xml"]);
    assert_eq!(staged.discarded(), ["private-notes.txt"]);
    assert!(
        !inv.output_dir().join("private-notes.txt").exists(),
        "an undeclared staged file is removed, not kept"
    );
    staged.validate().expect("the declared output validates");
}

// ------------------------------------------------- stop

#[test]
fn a_cancellation_returns_the_lease_inside_the_budget_and_starts_no_queued_job() {
    // The budget itself, as the Performance Record states it: 250 ms to lease release.
    assert_eq!(CANCELLATION_BUDGET, Duration::from_millis(250));
    let inside = Ending {
        cause: Cause::Cancelled,
        acknowledged: Duration::from_millis(1),
        dispatch_stopped: Duration::from_millis(3),
        worker_ended: Duration::from_millis(80),
        lease_released: Duration::from_millis(240),
    };
    assert!(inside.within_budget());
    let outside = Ending {
        lease_released: CANCELLATION_BUDGET + Duration::from_millis(1),
        ..inside
    };
    assert!(!outside.within_budget());
    assert_eq!(inside.events().len(), 4);

    // No queued job starts after a confirmed cancellation: run takes no lease, writes no
    // argument, starts no program and adopts nothing.
    let scratch = tempfile::tempdir().expect("scratch");
    let netlist = tool::adapter("kicad.sch.netlist").expect("registered");
    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("kicad-cli"), b"#!/bin/false\n").expect("a stand-in installation");
    let mut profile = Profile::empty();
    profile
        .select("kicad.sch.netlist", bin.join("kicad-cli"))
        .expect("selected");
    assert!(profile.retest("kicad.sch.netlist", Some("10.0".into())).is_some());
    let provider = profile.provider("kicad.sch.netlist").expect("provider");
    assert!(provider.reviewed, "10.0 is a reviewed version");

    let budget = Budget::new(Limits::CAD_KERNEL.memory, Limits::CAD_KERNEL.cores);
    let whole = budget.free();
    let cancel = Cancel::new().expect("a cancel");
    cancel.cancel();
    assert!(cancel.is_cancelled());
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");
    let inv = prepared(scratch.path(), netlist).provided_by(provider);
    assert_eq!(
        tool::run(inv, &budget, &cancel, &mut store),
        Outcome2::Cancelled
    );
    assert_eq!(budget.free(), whole, "no reservation leaked");
    assert!(store_contents(&root).is_empty(), "no partial output");
}

// ------------------------------------------------- the bounded input set

#[test]
fn a_closure_is_bounded_at_and_beyond_every_limit_and_names_the_excess() {
    let limits = Limitsx::DEFAULT;
    assert_eq!(limits.max_files, MAX_INPUTS);
    assert_eq!(limits.max_total_bytes, 64 * MIB);
    assert_eq!(limits.max_file_bytes, 16 * MIB);
    assert_eq!(limits.max_path_len, 255);

    // Exactly at the file count: sealed. One beyond: refused, naming the excess.
    let mut exact = Closure::new();
    for i in 0..MAX_INPUTS {
        exact.add(&format!("m{i:02}.sv"), vec![1; 4]).expect("member");
    }
    assert_eq!(exact.seal(&limits).expect("sealed").len(), MAX_INPUTS);
    let mut over = exact.clone();
    over.add("m32.sv", vec![1; 4]).expect("a 33rd member");
    assert_eq!(
        over.seal(&limits).expect_err("33 handles"),
        Excess::Files {
            limit: MAX_INPUTS,
            found: 33
        }
    );
    // A caller cannot raise the launcher's own bound.
    let generous = Limitsx {
        max_files: 1024,
        ..limits
    };
    assert_eq!(
        over.seal(&generous).expect_err("still 33 handles"),
        Excess::Files {
            limit: MAX_INPUTS,
            found: 33
        }
    );

    // Exactly at the total, and one beyond.
    let tight = Limitsx {
        max_files: 4,
        max_total_bytes: 8,
        max_file_bytes: 4,
        ..limits
    };
    let mut total = Closure::new();
    total.add("a", vec![0; 4]).expect("a");
    total.add("b", vec![0; 4]).expect("b");
    assert_eq!(total.check(&tight), Ok(()));
    total.add("c", vec![0; 1]).expect("c");
    assert_eq!(
        total.check(&tight).expect_err("9 bytes"),
        Excess::Total {
            limit: 8,
            found: 9
        }
    );

    // Exactly at one member's size, and one beyond, under a tightened limit.
    let mut per_file = Closure::new();
    per_file.add("exact", vec![0; 4]).expect("exact");
    assert_eq!(
        per_file.check(&Limitsx {
            max_total_bytes: 64,
            ..tight
        }),
        Ok(())
    );
    per_file.add("over", vec![0; 5]).expect("added");
    assert_eq!(
        per_file
            .check(&Limitsx {
                max_total_bytes: 64,
                ..tight
            })
            .expect_err("5 bytes"),
        Excess::File {
            name: "over".into(),
            limit: 4,
            found: 5
        }
    );

    // The absolute per-file ceiling is refused by `add` itself: no tightening could admit it.
    let mut huge = Closure::new();
    let beyond = (Limitsx::DEFAULT.max_file_bytes + 1) as usize;
    assert_eq!(
        huge.add("enormous.bin", vec![0; beyond]).expect_err("too big"),
        Excess::File {
            name: "enormous.bin".into(),
            limit: Limitsx::DEFAULT.max_file_bytes,
            found: beyond as u64
        }
    );
}

#[test]
fn a_project_of_33_files_bundles_and_an_unrelated_private_sibling_is_absent() {
    // 33 reviewed members and one private sibling that is never added.
    let mut closure = Closure::new();
    for i in 0..33 {
        closure
            .add(
                &format!("logic_unit-{i:02}.sv"),
                vec![b'a' + (i % 26) as u8; 32],
            )
            .expect("a reviewed member");
    }
    assert_eq!(closure.len(), 33);
    assert!(
        !closure.names().iter().any(|name| name.contains("salary")),
        "nothing walks a folder, so a sibling cannot arrive by accident"
    );
    assert!(closure.get("salary.ods").is_none());

    // 33 handles are refused, naming the excess...
    assert_eq!(
        closure.seal(&Limitsx::DEFAULT).expect_err("33 handles"),
        Excess::Files {
            limit: MAX_INPUTS,
            found: 33
        }
    );
    // ...and the same reviewed contents travel as one handle instead.
    let bundle = closure.bundle("closure.bundle").expect("one handle");
    assert!(bundle.len() > 33 * 32);
    let members = unbundle(&closure.bundled().expect("the archive")).expect("read back");
    assert_eq!(members.len(), 33);
    assert_eq!(
        members.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
        closure.names()
    );
    for (name, bytes) in &members {
        assert_eq!(closure.get(name), Some(bytes.as_slice()));
    }
    assert!(
        !members.iter().any(|(name, _)| name.contains("salary")),
        "the private sibling is absent from the bundle too"
    );
}

#[test]
fn admit_refuses_a_missing_dependency_and_an_unavailable_profile_before_dispatch() {
    let scratch = tempfile::tempdir().expect("scratch");
    let drc = tool::adapter("kicad.pcb.drc").expect("registered");
    assert_eq!(drc.inputs, ["board", "sheet", "project"]);

    // Schematic parity compares the board with the sheet: without the sheet the check would pass
    // without comparing anything, so the dispatch is refused and the member is named.
    let mut without_sheet = Closure::new();
    without_sheet.add("board", b"(kicad_pcb)".to_vec()).expect("board");
    without_sheet.add("project", b"{}".to_vec()).expect("project");
    let profile = Profile::empty();
    assert_eq!(
        admit(
            &without_sheet,
            &Limitsx::DEFAULT,
            drc.inputs,
            &profile,
            drc.id
        )
        .expect_err("no sheet"),
        Excess::Missing {
            name: "sheet".into()
        }
    );

    // With every member present, the tool profile is what is left to answer.
    let mut whole = without_sheet.clone();
    whole.add("sheet", b"(kicad_sch)".to_vec()).expect("sheet");
    let refused = admit(&whole, &Limitsx::DEFAULT, drc.inputs, &profile, drc.id)
        .expect_err("no provider");
    match refused {
        Excess::Unavailable { profile } => {
            assert!(profile.contains("kicad.pcb.drc"), "{profile}");
            assert!(profile.contains("no local installation"), "{profile}");
        }
        other => panic!("expected an unavailable profile: {}", other.words()),
    }

    // Excessive expansion is answered first, before either of those.
    let mut sprawling = whole.clone();
    for i in 0..40 {
        sprawling
            .add(&format!("extra-{i:02}"), vec![0; 8])
            .expect("member");
    }
    assert!(matches!(
        admit(
            &sprawling,
            &Limitsx::DEFAULT,
            drc.inputs,
            &profile,
            drc.id
        ),
        Err(Excess::Files { .. })
    ));

    // A capability Lince serves natively needs no provider at all.
    assert!(native("lince.pcb.drc"));
    assert_eq!(
        admit(&whole, &Limitsx::DEFAULT, &["board"], &profile, "lince.pcb.drc"),
        Ok(())
    );

    // A selected, present, reviewed and self-tested installation admits the dispatch.
    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("kicad-cli"), b"#!/bin/false\n").expect("a stand-in installation");
    let mut ready = Profile::empty();
    ready
        .select("kicad.pcb.drc", bin.join("kicad-cli"))
        .expect("selected");
    assert!(ready.retest("kicad.pcb.drc", Some("10.0".into())).is_some());
    assert!(
        ready
            .record_self_test(
                "kicad.pcb.drc",
                SelfTest {
                    passed: true,
                    reference: "the divider board's own report",
                    detail: "one violation found and located".into(),
                },
            )
            .is_some()
    );
    assert_eq!(
        admit(&whole, &Limitsx::DEFAULT, drc.inputs, &ready, drc.id),
        Ok(())
    );
}

// ------------------------------------------------- the readers

#[test]
fn read_kicadxml_recovers_the_three_nets_and_seven_terminals_and_refuses_the_rest() {
    let netlist =
        kicad::read_kicadxml(DIVIDER_NETLIST.as_bytes(), ReadLimits::DEFAULT).expect("the netlist");
    assert_eq!(netlist.names(), ["RET", "SENSE", "VIN"]);
    assert_eq!(netlist.terminals(), 7);
    let terminals = |net: &str| -> Vec<String> {
        netlist.nets[net]
            .iter()
            .map(|(reference, pin)| format!("{reference}.{pin}"))
            .collect()
    };
    assert_eq!(terminals("VIN"), ["J1.1", "R1.1"]);
    assert_eq!(terminals("SENSE"), ["J1.2", "R1.2", "R2.1"]);
    assert_eq!(terminals("RET"), ["J1.3", "R2.2"]);

    // A document type declaration.
    let doctype = "<!DOCTYPE export SYSTEM \"export.dtd\">\n<export version=\"E\"/>";
    let why = kicad::read_kicadxml(doctype.as_bytes(), ReadLimits::DEFAULT)
        .expect_err("a doctype is refused");
    assert!(why.contains("declaration is refused"), "{why}");

    // An entity reference, in text and in an attribute value.
    for hostile in [
        "<export version=\"E\"><design>&xxe;</design></export>",
        "<export version=\"&xxe;\"/>",
    ] {
        let why = kicad::read_kicadxml(hostile.as_bytes(), ReadLimits::DEFAULT)
            .expect_err("an entity reference is refused");
        assert!(why.contains("entity reference"), "{why}");
    }

    // Excessive depth.
    let mut deep = String::from("<export version=\"E\">");
    for _ in 0..40 {
        deep.push_str("<a>");
    }
    for _ in 0..40 {
        deep.push_str("</a>");
    }
    deep.push_str("</export>");
    let why =
        kicad::read_kicadxml(deep.as_bytes(), ReadLimits::DEFAULT).expect_err("too deep");
    assert!(why.contains("depth limit"), "{why}");

    // An oversized document, refused unread.
    let small = ReadLimits {
        max_bytes: 16,
        ..ReadLimits::DEFAULT
    };
    let why = kicad::read_kicadxml(DIVIDER_NETLIST.as_bytes(), small).expect_err("too large");
    assert!(why.contains("past the 16 byte limit"), "{why}");

    // An external entity declaration travels inside a doctype, so the doctype refusal covers it.
    let external = "<!DOCTYPE export [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]>\n\
                    <export version=\"E\"><nets/></export>";
    let why = kicad::read_kicadxml(external.as_bytes(), ReadLimits::DEFAULT)
        .expect_err("an external entity declaration is refused");
    assert!(why.contains("declaration is refused"), "{why}");

    // A close tag that does not match the element it closes.
    let mismatched = DIVIDER_NETLIST.replace("</export>", "</netlist>");
    let why = kicad::read_kicadxml(mismatched.as_bytes(), ReadLimits::DEFAULT)
        .expect_err("a mismatched end tag is an error, not silence");
    assert!(why.contains("does not close"), "{why}");

    // And a root that is not a kicadxml export.
    assert!(kicad::read_kicadxml(b"<netlist/>", ReadLimits::DEFAULT).is_err());
}

/// The defect this reader was rewritten to fix: a net whose name needs an XML escape is read, not
/// refused. An entity nothing defines is still refused, by name.
#[test]
fn read_kicadxml_resolves_an_escaped_name_and_refuses_an_unknown_entity() {
    let escaped = DIVIDER_NETLIST.replace("name=\"VIN\"", "name=\"R&amp;D-1\"");
    assert_ne!(escaped, DIVIDER_NETLIST, "the escape rewrote one net name");
    let netlist = kicad::read_kicadxml(escaped.as_bytes(), ReadLimits::DEFAULT)
        .expect("a well-formed &amp; is read, not refused");
    assert_eq!(netlist.names(), ["R&D-1", "RET", "SENSE"]);
    assert_eq!(netlist.terminals(), 7, "and nothing else moved");

    let unknown = DIVIDER_NETLIST.replace("name=\"VIN\"", "name=\"&nope;\"");
    let why = kicad::read_kicadxml(unknown.as_bytes(), ReadLimits::DEFAULT)
        .expect_err("an entity nothing defines is refused");
    assert!(why.contains("&nope;"), "the refusal names the entity: {why}");

    // The same in text, where a silently empty expansion would read as missing data.
    let in_text = DIVIDER_NETLIST.replace(
        "<source>divider.kicad_sch</source>",
        "<source>&nope;</source>",
    );
    let why = kicad::read_kicadxml(in_text.as_bytes(), ReadLimits::DEFAULT)
        .expect_err("an entity nothing defines is refused in text too");
    assert!(why.contains("&nope;"), "{why}");
}

#[test]
fn read_print_recovers_the_ideal_and_the_loaded_divider() {
    let ideal = "Circuit: divider operating point\n\
                 \n\
                 Doing analysis at TEMP = 27.000000 and TNOM = 27.000000\n\
                 \n\
                 No. of Data Rows : 1\n\
                 v(sense) = 2.500000e+00\n\
                 i(vtest) = -2.500000e-03\n";
    let values = ngspice::read_print(ideal).expect("the print block");
    assert_eq!(values.len(), 2, "{values:?}");
    assert!((values["v(sense)"] - 2.5).abs() < 1e-9, "2.500000 V");
    assert!((values["i(vtest)"] + 2.5e-3).abs() < 1e-12, "-2.500000 mA");

    let loaded = "v(sense) = 1.666667e+00\ni(vtest) = -3.333333e-03\n";
    let values = ngspice::read_print(loaded).expect("the loaded print block");
    assert!((values["v(sense)"] - 5.0 / 3.0).abs() < 1e-3, "5/3 V");
    assert!((values["i(vtest)"] + 10.0 / 3.0e3).abs() < 1e-6, "-10/3 mA");

    assert!(ngspice::read_print("Circuit: nothing printed\n").is_err());
}

#[test]
fn an_imported_control_section_is_refused_and_an_equivalent_deck_is_generated_locally() {
    // The Record's own divider.cir carries a .control section, so it is never run as imported.
    let why = ngspice::refuses_imported_control(DIVIDER_CIR).expect("it carries a control section");
    assert!(why.contains("`.control` section"), "{why}");
    assert!(why.contains("generate the control commands locally"), "{why}");

    // A deck of cards alone has nothing to refuse.
    let cards = "Vtest VIN 0 DC 5\nR1 VIN SENSE 1k\nR2 SENSE 0 1k\n";
    assert_eq!(ngspice::refuses_imported_control(cards), None);

    // The equivalent, built locally from typed commands.
    let built = ngspice::deck(
        cards,
        &[
            Command::Op,
            Command::Print(vec!["v(sense)".into(), "i(vtest)".into()]),
            Command::Quit,
        ],
    );
    assert!(built.starts_with("Lince generated deck\n"));
    for card in ["Vtest VIN 0 DC 5", "R1 VIN SENSE 1k", "R2 SENSE 0 1k"] {
        assert!(built.contains(card), "{built}");
    }
    assert!(built.contains("\n.control\nop\nprint v(sense) i(vtest)\nquit\n.endc\n.end\n"));

    // An imported control block's commands never survive into a generated deck.
    let hostile = "R1 VIN SENSE 1k\n.control\nshell cat /etc/passwd\nwrite out.raw\n.endc\n.end\n";
    let built = ngspice::deck(hostile, &[Command::Op, Command::Quit]);
    assert!(!built.contains("shell"), "{built}");
    assert!(!built.contains("write"), "{built}");
    assert!(built.contains("R1 VIN SENSE 1k"));
    assert!(
        ngspice::refuses_imported_control(hostile)
            .expect("refused")
            .contains("shell")
    );

    // A transient command is generated with its own numbers, never with caller text.
    let transient = ngspice::deck(
        cards,
        &[Command::Tran {
            step_s: 1e-6,
            stop_s: 2e-3,
        }],
    );
    assert!(transient.contains("tran 1e-6 2e-3"), "{transient}");
    assert_eq!(
        Command::Tran {
            step_s: 0.0,
            stop_s: 1.0
        }
        .line(),
        None
    );
}

// ------------------------------------------------- the DRC adapter

#[test]
fn a_violation_exit_with_a_report_completes_and_one_without_a_report_fails() {
    let scratch = tempfile::tempdir().expect("scratch");
    let drc = tool::adapter("kicad.pcb.drc").expect("registered");
    assert!(drc.exit_code_violations);
    // The report is the captured standard output, which the shim writes to a file of its own.
    assert_eq!(drc.from_stdout, Some("drc.rpt"));
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");
    let cancel = Cancel::new().expect("a cancel");

    // With a readable report: a completed check that found something. The exit status is the
    // tool's own, carried through from the launcher's answer and not inferred from a message.
    let found = prepared(scratch.path(), drc);
    let outcome = interpret(
        &found,
        Some("10.0".into()),
        report_saying(exited(3), DRC_REPORT, false),
        &cancel,
        &mut store,
    );
    match &outcome {
        Outcome2::Completed {
            outputs,
            diagnostics,
            ..
        } => {
            assert_eq!(outputs.len(), 1);
            assert_eq!(outputs[0].name, "drc.rpt");
            assert!(
                diagnostics.iter().any(|line| line.contains("[clearance]")),
                "the violations travel as diagnostics: {diagnostics:?}"
            );
            assert!(
                diagnostics
                    .iter()
                    .any(|line| line.contains("found 1 DRC violations")),
                "{diagnostics:?}"
            );
            assert!(
                diagnostics.iter().any(|line| line == "kicad-cli exited 3"),
                "the status the tool reached travels verbatim: {diagnostics:?}"
            );
        }
        other => panic!("a found violation is not a failure: {}", other.words()),
    }
    assert_eq!(store_contents(&root).len(), 1);
    // And the captured text became the adopted report, byte for byte.
    assert_eq!(
        fs::read_to_string(&outcome.adopted()[0].kept).expect("the adopted report"),
        DRC_REPORT
    );

    // With no readable report at all: the tool itself failed, and nothing is adopted.
    let broken = prepared(scratch.path(), drc);
    let outcome = interpret(
        &broken,
        Some("10.0".into()),
        report_of(exited(3), Some(all_held())),
        &cancel,
        &mut store,
    );
    assert!(
        matches!(&outcome, Outcome2::Failed(why) if why.contains("exited 3")),
        "{}",
        outcome.words()
    );
    assert_eq!(store_contents(&root).len(), 1, "nothing was added");

    // A report with no trailer is a malformed output, not a clean board.
    let truncated = prepared(scratch.path(), drc);
    assert!(
        matches!(
            interpret(
                &truncated,
                Some("10.0".into()),
                report_saying(
                    exited(3),
                    "** Drc report for divider.kicad_pcb **\n** Found 1 DRC violations **\n",
                    false,
                ),
                &cancel,
                &mut store,
            ),
            Outcome2::Failed(_)
        ),
        "a report with no trailer cannot be read as a verdict"
    );
    assert_eq!(store_contents(&root).len(), 1, "nothing was added");

    // A capture the launcher had to cut is refused **as a report**, before it is parsed at all:
    // what is in hand may look complete and not be, so it is never read as complete.
    let cut = prepared(scratch.path(), drc);
    let outcome = interpret(
        &cut,
        Some("10.0".into()),
        report_saying(exited(3), DRC_REPORT, true),
        &cancel,
        &mut store,
    );
    match &outcome {
        Outcome2::Refused(Refused::MalformedOutput { name, reason }) => {
            assert_eq!(name, "drc.rpt");
            assert!(reason.contains(&MAX_CAPTURE.to_string()), "{reason}");
            assert!(reason.contains("not a complete report"), "{reason}");
        }
        other => panic!("a cut capture is not a report: {}", other.words()),
    }
    assert_eq!(store_contents(&root).len(), 1, "nothing was added");
    assert!(
        !cut.output_dir().join("drc.rpt").exists(),
        "a truncated capture is not even held under the declared name"
    );

    // A clean exit with a readable report completes the same way; the status says it found
    // nothing to report beyond the report itself.
    let clean = prepared(scratch.path(), drc);
    let outcome = interpret(
        &clean,
        Some("10.0".into()),
        report_saying(exited(0), DRC_REPORT, false),
        &cancel,
        &mut store,
    );
    assert!(
        matches!(&outcome, Outcome2::Completed { outputs, .. } if outputs.len() == 1),
        "{}",
        outcome.words()
    );

    // The report reader itself.
    let read = kicad::read_drc(DRC_REPORT.as_bytes(), ReadLimits::DEFAULT).expect("the report");
    assert_eq!(read.violations.len(), 1);
    assert_eq!(read.found["DRC violations"], 1);
    assert_eq!(read.found["unconnected pads"], 0);
    assert!(!read.clean());
}

// ------------------------------------------------- dispatch through the shim

#[test]
fn a_missing_provider_is_unavailable_before_any_shim_is_started_and_takes_no_lease() {
    let scratch = tempfile::tempdir().expect("scratch");
    let netlist = tool::adapter("kicad.sch.netlist").expect("registered");
    let budget = Budget::new(Limits::CAD_KERNEL.memory, Limits::CAD_KERNEL.cores);
    let whole = budget.free();
    let cancel = Cancel::new().expect("a cancel");
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");

    // The confining shim is named, so the only thing missing is the tool itself. The provider is
    // decided before the launcher exists, which is why no lease is taken and nothing is spawned.
    let inv = prepared(scratch.path(), netlist).confined_by(shim());
    let outcome = tool::run(inv, &budget, &cancel, &mut store);
    match &outcome {
        Outcome2::Unavailable(why) => {
            assert!(why.contains("kicad-cli"), "{why}");
            assert!(why.contains("no local installation"), "{why}");
        }
        other => panic!("a missing provider is unavailable: {}", other.words()),
    }
    assert_eq!(budget.free(), whole, "no lease was taken");
    assert!(store_contents(&root).is_empty(), "nothing was adopted");
}

#[test]
fn every_adapter_declares_what_its_tool_may_read_and_execute_without_a_wildcard() {
    for adapter in adapters() {
        // The paths the kernel is told about: a reviewed set, never a pattern.
        let readable = declared_readable(adapter);
        assert!(!readable.is_empty(), "{} declares nothing readable", adapter.id);
        for path in &readable {
            assert!(path.starts_with('/'), "{}: {path} is not absolute", adapter.id);
            assert!(*path != "/", "{}: the whole file system is not a path", adapter.id);
            assert!(
                !path.contains('*') && !path.contains('?') && !path.contains(".."),
                "{}: {path} is a wildcard, not a reviewed path",
                adapter.id
            );
        }
        // Every tool opens its dynamic loader before its own first instruction, and the shim
        // grants nothing that is not declared.
        assert!(
            readable
                .iter()
                .any(|path| path.contains("ld-linux") || *path == "/lib64" || *path == "/lib"),
            "{} names no loader",
            adapter.id
        );
        // The prose a Tools view shows is a separate field from those paths.
        assert!(!adapter.needs.is_empty(), "{} names no runtime need", adapter.id);
        // The two capture files are the same everywhere and are never a declared output.
        assert_ne!(adapter.stdout, adapter.stderr, "{}", adapter.id);
        for name in adapter.outputs {
            assert!(*name != adapter.stdout && *name != adapter.stderr, "{}", adapter.id);
        }
    }
    // ngspice is the one whose share tree is deliberately absent: `spinit` lives there, and no
    // command may run before the deck.
    let spice = tool::adapter("ngspice.batch").expect("registered");
    assert!(
        !declared_readable(spice)
            .iter()
            .any(|path| path.contains("ngspice")),
        "its initialisation file must stay unreachable"
    );
    // `git` is declared by nothing, including the one capability that has a network. A git
    // dependency therefore cannot be fetched: `cargo.vendor` refuses such a graph rather than
    // reaching for a second networked program with its own transports, configuration and
    // credential helpers. The firmware graph is registry-only by construction, which
    // `lince_ailuros::project::c3`'s own test holds the lockfile to.
    for adapter in adapters() {
        for path in declared_readable(adapter) {
            assert!(
                !path.ends_with("/git") && !path.contains("/git/"),
                "{}: {path} would make git reachable",
                adapter.id
            );
        }
        for arg in adapter.arguments {
            if let Arg::Word(word) = arg {
                assert_ne!(*word, "git", "{}: git is not a reviewed program", adapter.id);
            }
        }
    }
}

#[test]
fn a_graph_with_a_build_script_is_admitted_and_the_fact_is_reported() {
    let scratch = tempfile::tempdir().expect("scratch");
    let build = tool::adapter("cargo.build").expect("registered");
    let budget = Budget::new(Limits::LABORATORY.memory, Limits::LABORATORY.cores);
    let whole = budget.free();
    let cancel = Cancel::new().expect("a cancel");
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");

    // A stand-in installation that is present and reports a reviewed version, so nothing else can
    // be the reason this run is unavailable.
    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("cargo"), b"#!/bin/false\n").expect("a stand-in installation");
    let mut profile = Profile::empty();
    profile
        .select("cargo.build", bin.join("cargo"))
        .expect("selected");
    assert!(profile.retest("cargo.build", Some("1.90.0".into())).is_some());
    let provider = profile.provider("cargo.build").expect("provider");
    assert!(provider.reviewed, "1.90.0 is a reviewed version");

    // `cargo.build` is handed a tree: each member is named by the path it is staged at.
    let graph = |manifest: &str| -> BTreeMap<&'static str, Input> {
        BTreeMap::from([
            (cargo::MANIFEST, sealed("manifest", manifest.as_bytes())),
            (cargo::LOCKFILE, sealed("lockfile", b"version = 4\n")),
            (
                cargo::TOOLCHAIN_FILE,
                sealed("toolchain", b"[toolchain]\nchannel = \"1.90.0\"\n"),
            ),
            (
                cargo::PROJECT_CONFIG,
                sealed("configuration", b"[net]\noffline = true\n"),
            ),
        ])
    };
    let choices = BTreeMap::from([("target", "riscv32imc-unknown-none-elf")]);
    let launcher = Launcher::new(shim(), Vec::new(), scratch.path().join("workers"));

    // A graph that declares a build script is **admitted**: a compiler that compiles a program
    // and then runs it is what this capability is, and it declares that it is.
    let with_script = prepare(
        build,
        graph("[package]\nname = \"head\"\nbuild = \"build.rs\"\n"),
        choices.clone(),
        scratch.path(),
    )
    .expect("a prepared build")
    .provided_by(provider);
    assert_eq!(
        (build.unsupported)(&with_script),
        None,
        "a build script is no longer something this confinement cannot carry out"
    );
    match preflight_invocation(&with_script, &launcher) {
        Ok(()) => {}
        // The only thing left to decide is this host's cgroup, which is not about build scripts.
        Err(Refused::NoIsolation(missing)) => {
            assert_eq!(missing, ["memory", "cpu", "processes"], "the host's cgroup");
        }
        Err(other) => panic!("a build script is not a refusal: {}", other.words()),
    }

    // And the fact is reported, by name, so a reader of the result knows one ran.
    let facts = tool::declared_facts(&with_script);
    assert_eq!(facts.len(), 1, "{facts:?}");
    assert!(facts[0].contains("build script"), "{}", facts[0]);
    assert!(facts[0].contains("build.rs"), "{}", facts[0]);
    assert!(
        facts[0].contains("staging"),
        "and says where it ran: {}",
        facts[0]
    );
    assert!(
        cargo::build_script(&with_script).is_some_and(|why| why.contains("build.rs")),
        "the graph's own bytes answered the question"
    );

    // Running it is unavailable only for reasons that have nothing to do with build scripts: no
    // cgroup on this host, or a stand-in that is not a program. Never "a build script cannot run".
    let outcome = tool::run(with_script, &budget, &cancel, &mut store);
    assert!(
        !outcome.words().contains("build script"),
        "nothing is refused for a build script any more: {}",
        outcome.words()
    );
    assert_eq!(budget.free(), whole, "the lease came back on every path");
    assert!(store_contents(&root).is_empty(), "nothing was adopted");

    // A graph with no build script says so, and nothing is reported about one.
    let plain = prepare(
        build,
        graph("[package]\nname = \"head\"\nversion = \"0.1.0\"\n"),
        choices,
        scratch.path(),
    )
    .expect("a prepared build");
    assert_eq!(cargo::build_script(&plain), None);
    assert!(tool::declared_facts(&plain).is_empty());
}

#[test]
fn cargo_build_is_the_one_capability_that_may_run_what_it_writes() {
    let build = tool::adapter("cargo.build").expect("registered");
    assert!(build.runs_what_it_writes());
    let declaring: Vec<&str> = adapters()
        .iter()
        .filter(|adapter| adapter.runs_what_it_writes())
        .map(|adapter| adapter.id)
        .collect();
    assert_eq!(
        declaring,
        ["cargo.build", "cargo.test"],
        "exactly the two Cargo jobs compile a program and then run it"
    );
    assert_eq!(tool::RUNS_WHAT_IT_WRITES.to_vec(), declaring);
    // The Tools view carries it beside the rights, so a reader of the capability list sees it.
    let row = Profile::empty()
        .report()
        .into_iter()
        .find(|row| row.id == "cargo.build")
        .expect("a row");
    assert!(row.runs_what_it_writes());
    assert!(row.words().contains("runs what it writes"), "{}", row.words());

    // Its argv is fixed words and staged paths, with the two that make a build reproducible and
    // offline, and no caller text at all.
    let scratch = tempfile::tempdir().expect("scratch");
    let inv = prepare(
        build,
        every_input(build),
        BTreeMap::from([("target", "riscv32imc-unknown-none-elf")]),
        scratch.path(),
    )
    .expect("a prepared build");
    assert!(inv.only_fixed_parts(), "no caller string reaches argv");
    let argv: Vec<String> = inv
        .argv()
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    assert!(argv.contains(&"--locked".to_string()), "{argv:?}");
    assert!(argv.contains(&"--offline".to_string()), "{argv:?}");

    // The environment is explicit, and no part of it names a home directory: no Cargo
    // configuration file, credential file or registry token is reachable through it.
    let env = tool::environment(build);
    let staging_env = tool::staging_environment(build);
    assert!(!env.is_empty() && !staging_env.is_empty());
    for (name, value) in env.iter().chain(staging_env.iter()) {
        assert_ne!(*name, "HOME", "a build is given no home directory");
        assert!(!value.contains('~'), "{name}: {value}");
        assert!(!value.contains('$'), "{name}: nothing is expanded by a shell");
    }
    assert_eq!(
        env.iter().find(|(name, _)| *name == "PATH").map(|(_, v)| *v),
        Some("/usr/bin"),
        "PATH is the one directory the declared toolchain programs sit in"
    );
    // Every writable location a build looks for is a plain folder name inside its own staging
    // tree, which the launcher makes and removes with the job.
    for (name, folder) in staging_env {
        assert!(!folder.contains('/'), "{name}: {folder}");
        assert!(!folder.starts_with('.'), "{name}: {folder}");
    }
    assert!(
        staging_env.iter().any(|(name, _)| *name == "CARGO_HOME"),
        "a Cargo home inside staging is what keeps ~/.cargo out of reach"
    );
    assert!(
        staging_env.iter().any(|(name, _)| *name == "CARGO_TARGET_DIR"),
        "the manifest's folder is read-only, so the target directory is in staging"
    );

    // Only Cargo build and test run what they write. The silicon tools have a fixed
    // thread limit and two private folders. Other non-Cargo tools have no fixed
    // environment. A vendor job has one of its own — a Cargo home
    // inside staging is what keeps a registry token out of reach — and it is not a build's: it
    // carries no CARGO_NET_OFFLINE, because fetching is the whole of what it does. The image
    // step and ngspice receive only a new empty home inside their own staging tree.
    for adapter in adapters().iter().filter(|a| !a.runs_what_it_writes()) {
        if adapter.id == "cargo.metadata" {
            assert!(!adapter.needs_network());
            assert_eq!(tool::environment(adapter), tool::environment(build));
            assert_eq!(tool::staging_environment(adapter), tool::staging_environment(build));
            continue;
        }
        if adapter.id == "cargo.vendor" {
            continue;
        }
        if matches!(adapter.id, "openroad.flow" | "opensta.timing") {
            assert!(!adapter.needs_network());
            assert_eq!(tool::environment(adapter), [("OMP_NUM_THREADS", "2")]);
            assert_eq!(
                tool::staging_environment(adapter),
                [("HOME", "home"), ("TMPDIR", "tmp")]
            );
            let readable = declared_readable(adapter);
            for host in ["/bin/sh", "/tmp", "/home", "/root", "/etc/passwd"] {
                assert!(!readable.contains(&host), "{} grants {host}", adapter.id);
            }
            continue;
        }
        if matches!(adapter.id, "icarus.compile" | "icarus.elaborate") {
            assert!(!adapter.needs_network());
            assert_eq!(tool::environment(adapter), [("SHELL", "/bin/sh"), ("PATH", "/bin")]);
            assert_eq!(tool::staging_environment(adapter), [("TMPDIR", "tmp")]);
            let paths = declared_readable(adapter);
            assert!(paths.contains(&"/bin/sh"));
            for host in ["/bin", "/tmp", "/home", "/root", "/etc/passwd", "/nix/store"] {
                assert!(!paths.contains(&host), "{} grants {host}", adapter.id);
            }
            continue;
        }
        assert!(tool::environment(adapter).is_empty(), "{}", adapter.id);
        if matches!(adapter.id, "yosys.synthesize" | "nextpnr.ice40") {
            assert!(!adapter.needs_network());
            assert_eq!(
                tool::staging_environment(adapter),
                [("HOME", "home"), ("TMPDIR", "tmp")]
            );
            let paths = declared_readable(adapter);
            for host in ["/bin/sh", "/home", "/root", "/tmp", "/etc/passwd"] {
                assert!(!paths.contains(&host), "{} grants {host}", adapter.id);
            }
            continue;
        }
        if adapter.id == "icarus.simulate" {
            assert!(!declared_readable(adapter).contains(&"/bin/sh"));
        }
        if matches!(adapter.id, "espflash.save-image" | "ngspice.batch")
            || kicad::engine(adapter).is_some()
        {
            assert!(!adapter.needs_network());
            assert_eq!(tool::staging_environment(adapter), [("HOME", "home")]);
            continue;
        }
        assert!(
            tool::staging_environment(adapter).is_empty(),
            "{}",
            adapter.id
        );
    }
    let fetch = tool::adapter("cargo.vendor").expect("registered");
    assert!(
        tool::environment(fetch)
            .iter()
            .all(|(name, _)| *name != "CARGO_NET_OFFLINE" && *name != "HOME")
    );
    assert!(
        tool::staging_environment(fetch)
            .iter()
            .any(|(name, _)| *name == "CARGO_HOME"),
        "no token can be read and none can be written"
    );
}

#[test]
fn a_real_dispatch_goes_through_the_confining_shim_or_says_why_it_could_not() {
    let test = "a_real_dispatch_goes_through_the_confining_shim";
    let Some(sh) = shell() else {
        return skip(test, "this host has no /bin/sh");
    };
    let scratch = tempfile::tempdir().expect("scratch");
    let drc = tool::adapter("kicad.pcb.drc").expect("registered");
    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    // A stand-in that really is a program: `/bin/sh` under the name the adapter expects. It does
    // not understand `kicad-cli`'s arguments, which is the point — what this proves is that the
    // dispatch reaches the shim, the shim confines and execs, and the exit the program reached
    // comes back and is read here. KiCad itself is not needed for that.
    if fs::copy(&sh, bin.join("kicad-cli")).is_err() {
        return skip(test, "/bin/sh could not be copied beside the test");
    }
    fs::set_permissions(bin.join("kicad-cli"), fs::Permissions::from_mode(0o755))
        .expect("executable");
    let mut profile = Profile::empty();
    profile
        .select("kicad.pcb.drc", bin.join("kicad-cli"))
        .expect("selected");
    assert!(profile.retest("kicad.pcb.drc", Some("10.0".into())).is_some());
    let provider = profile.provider("kicad.pcb.drc").expect("provider");

    let budget = Budget::new(Limits::CAD_KERNEL.memory, Limits::CAD_KERNEL.cores);
    let whole = budget.free();
    let cancel = Cancel::new().expect("a cancel");
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");
    let inv = prepared(scratch.path(), drc)
        .provided_by(provider)
        .confined_by(shim());
    let outcome = tool::run(inv, &budget, &cancel, &mut store);
    // Whatever happened, the lease came back.
    assert_eq!(budget.free(), whole, "the lease came back on every path");
    match &outcome {
        // This host cannot hold what the run would prove: no delegated cgroup, no Landlock, no
        // system-call filter. It is never run with the missing limit ignored.
        Outcome2::Unavailable(why) => skip(test, why),
        Outcome2::Stopped(limit) => skip(test, &limit.words()),
        // The stand-in ran and exited non-zero with no report to show for it: a findings tool
        // with no readable report is a failure, and nothing is adopted from one.
        Outcome2::Failed(why) => {
            assert!(why.contains("exited") || why.contains("signal"), "{why}");
            assert!(
                store_contents(&root).is_empty(),
                "nothing is adopted from a failure"
            );
        }
        // A stand-in that exited zero left no report either, which is a refusal, not a pass.
        Outcome2::Refused(Refused::MalformedOutput { name, .. }) => {
            assert_eq!(name, "drc.rpt");
            assert!(store_contents(&root).is_empty());
        }
        other => panic!("a real dispatch ended oddly: {}", other.words()),
    }
}

// ------------------------------------------------- a program's own loader and libraries

/// What the host's own dynamic loader maps to start `program`: every path of its
/// `LD_TRACE_LOADED_OBJECTS` listing (what `ldd` prints), canonical. The loader is asked, not the
/// worker, so this is the reference the worker's reading of the ELF is held to.
fn mapped_by_the_loader(program: &Path) -> BTreeSet<PathBuf> {
    let out = std::process::Command::new(program)
        .env_clear()
        .env("LD_TRACE_LOADED_OBJECTS", "1")
        .output()
        .expect("the loader lists what it maps");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let listing = String::from_utf8(out.stdout).expect("a text listing");
    assert!(!listing.contains("not found"), "{listing}");
    listing
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let path = line.split_once("=>").map_or(line, |(_, after)| after.trim());
            let path = path.split(" (").next()?;
            path.starts_with('/')
                .then(|| fs::canonicalize(path).expect("a mapped file"))
        })
        .collect()
}

/// A program whose loader and libraries live outside [`tool::LOADER`] — every program a Nix store
/// holds, and this crate's own shim when it is built in the project's shell — starts under the
/// confinement because the files its own ELF names are granted, one file each, and nothing beside
/// them. The same request without them does not start at all: the kernel refuses the exec.
#[test]
fn a_program_from_a_store_starts_with_exactly_the_files_its_own_elf_names() {
    let test = "a_program_from_a_store_starts_with_exactly_the_files_its_own_elf_names";
    let scratch = tempfile::tempdir().expect("scratch");
    let image = tool::adapter("espflash.save-image").expect("registered");
    // A stand-in that really is a program, linked where the build linked it: the shim itself,
    // under the name the adapter expects. Run as a tool it finds no channel, says so and exits
    // 64, which only a program that started and reached its own `main` can do.
    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    let program = bin.join("espflash");
    fs::copy(shim(), &program).expect("the stand-in");

    // What the worker reads from the ELF is exactly what the host's loader maps.
    let loaded = elf::loaded_by(&program).expect("the shim is a dynamically linked ELF");
    assert_eq!(
        loaded.iter().cloned().collect::<BTreeSet<_>>(),
        mapped_by_the_loader(&program),
        "the files read from the ELF are the files the loader maps"
    );
    // The grant is those files less what the declared set already holds. Each is one file: no
    // folder, so no sibling of the same store path and nothing else under `/nix/store`.
    let derived = tool::loaded_readable(image, &program);
    let declared: Vec<PathBuf> = tool::readable_here(image)
        .iter()
        .filter_map(|path| fs::canonicalize(path).ok())
        .collect();
    for path in &loaded {
        let covered = declared.iter().any(|dir| path.starts_with(dir));
        assert_eq!(derived.contains(path), !covered, "{}", path.display());
    }
    for path in &derived {
        assert!(path.is_file(), "{} is one file, not a folder", path.display());
        assert!(loaded.contains(path), "{} was not named", path.display());
    }
    let interpreter = loaded.first().expect("a dynamically linked program names its loader");
    if interpreter.starts_with("/nix/store") {
        assert_eq!(derived.first(), Some(interpreter), "the store loader is granted");
        let store_path: PathBuf = interpreter.components().take(4).collect();
        assert!(
            !derived.contains(&store_path) && !derived.iter().any(|p| p.is_dir()),
            "the grant is files inside {}, never the folder",
            store_path.display()
        );
    }

    // The real dispatch: the adapter's own invocation, through the confining shim.
    let mut profile = Profile::empty();
    profile
        .select("espflash.save-image", program.clone())
        .expect("selected");
    assert!(
        profile
            .retest("espflash.save-image", Some("3.3.0".into()))
            .is_some()
    );
    let provider = profile.provider("espflash.save-image").expect("provider");
    let budget = Budget::new(image.limits.memory, image.limits.cores);
    let whole = budget.free();
    let cancel = Cancel::new().expect("a cancel");
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");
    let inv = prepared(scratch.path(), image)
        .provided_by(provider)
        .confined_by(shim());
    let outcome = tool::run(inv, &budget, &cancel, &mut store);
    assert_eq!(budget.free(), whole, "the lease came back");
    match &outcome {
        Outcome2::Unavailable(why) => return skip(test, why),
        Outcome2::Stopped(limit) => return skip(test, &limit.words()),
        // The stand-in's own number and its own words: it started.
        Outcome2::Failed(why) => {
            assert!(why.contains("espflash exited 64"), "{why}");
            assert!(why.contains("started without its channel"), "{why}");
        }
        other => panic!("the stand-in did not start: {}", other.words()),
    }
    assert!(store_contents(&root).is_empty(), "nothing was adopted");

    if derived.is_empty() {
        eprintln!(
            "{test}: this build's loader {} is under the declared set, so nothing is derived and \
             there is no difference to show",
            interpreter.display()
        );
        return;
    }
    // The same request with and without the derived files: only they make the difference.
    let request = |readable: Vec<PathBuf>| ToolRequest {
        name: "loaded".into(),
        job: Job::Tool(ToolJob {
            program: program.clone(),
            argv: Vec::new(),
            work: PathBuf::from("/nonexistent/replaced-by-the-launcher"),
            stdout: image.stdout.into(),
            stderr: image.stderr.into(),
            env: Vec::new(),
        }),
        inputs: Vec::new(),
        limits: image.limits,
        readable,
        requirement: image.requirement,
        outputs: Vec::new(),
        staging_env: Vec::new(),
        runs_what_it_writes: false,
        needs_network: false,
        produces: None,
    };
    let launcher = Launcher::new(
        shim(),
        vec![TOOL_COMMAND.into()],
        scratch.path().join("workers"),
    )
    .with_shim(shim());
    let run = |readable: Vec<PathBuf>| {
        let lease = budget.reserve(&image.limits).expect("a lease");
        launcher.run_tool(request(readable), lease, &cancel, &mut Discard)
    };
    let without = run(tool::readable_here(image));
    match &without.outcome {
        Outcome::Completed(JobResult::Failed(why)) | Outcome::Failed(why) => {
            assert!(why.contains("did not start"), "{why}");
        }
        other => panic!("without its loader the program must not start: {other:?}"),
    }
    let mut readable = tool::readable_here(image);
    readable.extend(derived.iter().cloned());
    let with = run(readable);
    assert!(
        matches!(with.outcome, Outcome::Completed(JobResult::Tool { status: 64, .. })),
        "{:?}",
        with.outcome
    );
    assert_eq!(budget.free(), whole, "both leases came back");
}

// ------------------------------------------------- the IPC-2581 delivery

#[test]
fn an_ipc2581_delivery_validates_as_revision_c_before_adoption() {
    let good = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                <IPC-2581 xmlns=\"http://webstds.ipc.org/2581\" revision=\"C\">\n\
                <Content/>\n</IPC-2581>\n";
    let root = kicad::read_ipc2581_root(good.as_bytes(), kicad::DELIVERY_LIMITS).expect("the root");
    assert_eq!(root.local, "IPC-2581");
    assert_eq!(root.namespace, kicad::IPC2581_NAMESPACE);
    assert_eq!(root.revision.as_deref(), Some("C"));

    let ipc = tool::adapter("kicad.pcb.ipc2581").expect("registered");
    assert_eq!((ipc.validate)("delivery.xml", good.as_bytes()), Ok(()));

    // A different revision, a different namespace and a different root are each refused with the
    // Record's own wording.
    for wrong in [
        "<IPC-2581 xmlns=\"http://webstds.ipc.org/2581\" revision=\"B\"/>",
        "<IPC-2581 xmlns=\"http://example.invalid/2581\" revision=\"C\"/>",
        "<Gerber revision=\"C\"/>",
    ] {
        let why = (ipc.validate)("delivery.xml", wrong.as_bytes())
            .expect_err("not a revision C delivery");
        assert!(why.contains("Unexpected IPC format"), "{why}");
    }

    // The version and the units are closed sets, so a shop profile selects without free text.
    let scratch = tempfile::tempdir().expect("scratch");
    assert!(matches!(
        prepare(
            ipc,
            every_input(ipc),
            BTreeMap::from([("version", "D"), ("units", "mm")]),
            scratch.path(),
        ),
        Err(Refused::Argument { .. })
    ));
    let inv = prepare(
        ipc,
        every_input(ipc),
        BTreeMap::from([("version", "C"), ("units", "in")]),
        scratch.path(),
    )
    .expect("a prepared export");
    assert!(inv.only_fixed_parts());
    assert_eq!(inv.chosen(), [("version", "C"), ("units", "in")]);
}

// ------------------------------------------------- restricted inputs and rights

#[test]
fn a_restricted_input_is_named_so_it_cannot_enter_a_shared_package() {
    let scratch = tempfile::tempdir().expect("scratch");
    let flow = tool::adapter("openroad.flow").expect("registered");
    let inv = prepared(scratch.path(), flow);
    let restricted = openroad::restricted_inputs(&inv);
    assert!(restricted.contains(&"liberty".to_string()), "{restricted:?}");
    assert!(restricted.contains(&"tech_lef".to_string()), "{restricted:?}");
    assert!(restricted.contains(&"corners".to_string()), "{restricted:?}");
    assert!(
        !restricted.contains(&"script".to_string()),
        "the editable script is the builder's own"
    );

    // A capability with nothing restricted says so, with an empty answer.
    let netlist = tool::adapter("kicad.sch.netlist").expect("registered");
    assert!(openroad::restricted_inputs(&prepared(scratch.path(), netlist)).is_empty());

    // Every adapter carries the rights facts a dependency inventory needs.
    for adapter in adapters() {
        assert!(!adapter.rights.licence.is_empty(), "{}", adapter.id);
        assert!(!adapter.rights.notes.is_empty(), "{}", adapter.id);
    }
    for id in ["openroad.flow", "opensta.timing"] {
        let adapter = tool::adapter(id).expect("registered");
        assert!(
            adapter.rights.notes.contains("process kit")
                && adapter.rights.notes.contains("foundry agreement"),
            "{id}"
        );
    }
}

// ------------------------------------------------- the Tools view

#[test]
fn select_retest_and_report_keep_paths_local_and_never_inherit_a_self_test() {
    let scratch = tempfile::tempdir().expect("scratch");
    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("kicad-cli"), b"#!/bin/false\n").expect("installation");
    fs::write(bin.join("ngspice"), b"#!/bin/false\n").expect("installation");
    let mut profile = Profile::empty();

    // A wrong basename is a different program wearing the name.
    let wrong = profile
        .select("kicad.sch.erc", bin.join("ngspice"))
        .expect_err("ngspice is not kicad-cli");
    assert!(matches!(
        wrong,
        Refused::Argument { ref name, .. } if name == "program"
    ));
    // So is a capability that is not registered.
    assert!(profile.select("kicad.sch.magic", bin.join("kicad-cli")).is_err());

    // A symlink that leaves its own directory is refused; a sibling link is an installation.
    let elsewhere = scratch.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("elsewhere");
    fs::write(elsewhere.join("kicad-cli"), b"#!/bin/false\n").expect("other");
    let escaping = bin.join("link-out").join("kicad-cli");
    fs::create_dir_all(escaping.parent().expect("parent")).expect("dir");
    std::os::unix::fs::symlink(elsewhere.join("kicad-cli"), &escaping).expect("link");
    assert!(
        profile.select("kicad.sch.erc", escaping).is_err(),
        "a link out of its directory is a different program"
    );
    let linked = scratch.path().join("bin2");
    fs::create_dir_all(&linked).expect("bin2");
    fs::write(linked.join("kicad-cli-10.0"), b"#!/bin/false\n").expect("real");
    std::os::unix::fs::symlink("kicad-cli-10.0", linked.join("kicad-cli")).expect("link");
    profile
        .select("kicad.sch.erc", linked.join("kicad-cli"))
        .expect("a sibling link is an ordinary installation");

    // A changed version clears the previous self-test rather than inheriting it.
    assert!(profile.retest("kicad.sch.erc", Some("10.0".into())).is_some());
    assert!(
        profile
            .record_self_test(
                "kicad.sch.erc",
                SelfTest {
                    passed: true,
                    reference: "the divider sheet's three nets",
                    detail: "no violation, as expected".into(),
                },
            )
            .is_some()
    );
    assert!(
        profile
            .provider("kicad.sch.erc")
            .and_then(|p| p.self_tested.as_ref())
            .is_some_and(|t| t.passed)
    );
    let upgraded = profile
        .retest("kicad.sch.erc", Some("10.0.1".into()))
        .expect("the upgraded provider");
    assert!(
        upgraded.self_tested.is_none(),
        "evidence belongs to the version that produced it"
    );
    assert!(upgraded.reviewed, "10.0.1 is reviewed");
    // An unreviewed upgrade is not available at all.
    let unreviewed = profile
        .retest("kicad.sch.erc", Some("11.0".into()))
        .expect("the provider");
    assert!(!unreviewed.reviewed);

    // The report: every requested capability, with its reason for being unavailable.
    let rows = profile.report();
    assert_eq!(rows.len(), adapters().len());
    let erc = rows.iter().find(|row| row.id == "kicad.sch.erc").expect("row");
    assert!(!erc.available);
    assert!(
        erc.unavailable
            .as_deref()
            .is_some_and(|why| why.contains("11.0") && why.contains("10.0")),
        "{:?}",
        erc.unavailable
    );
    assert_eq!(erc.versions, tool::adapter("kicad.sch.erc").expect("a").reviewed);
    let silicon = rows
        .iter()
        .find(|row| row.id == "opensta.timing")
        .expect("row");
    assert!(!silicon.available);
    assert!(
        silicon
            .unavailable
            .as_deref()
            .is_some_and(|why| why.contains("no local installation")),
        "{:?}",
        silicon.unavailable
    );
    assert!(silicon.provider.is_none(), "nothing was selected for it");
    // The one-line form names no path: a report that leaves this machine carries no local path.
    for row in &rows {
        let words = row.words();
        assert!(!words.contains(&scratch.path().display().to_string()), "{words}");
    }

    // Native work is distinguished from an external provider.
    assert!(native("lince.circuit.operating-point"));
    assert_eq!(
        native_for("ngspice.batch"),
        Some("lince.circuit.operating-point")
    );
    let spice = rows.iter().find(|row| row.id == "ngspice.batch").expect("row");
    assert!(
        spice
            .unavailable
            .as_deref()
            .is_some_and(|why| why.contains("lince.circuit.operating-point")),
        "an unavailable comparison still leaves the native answer: {:?}",
        spice.unavailable
    );
}

// ------------------------------------------------- the project tree

/// A tree keeps the paths its members were named with, and there is no way out of its root.
#[test]
fn a_tree_keeps_its_paths_and_every_way_out_of_its_root_is_named() {
    let mut tree = Closure::new();
    // Each refusal names the offence, so nobody has to guess which rule was broken.
    let offence = |path: &str| -> String {
        let mut one = Closure::new();
        match one.add_at(path, Vec::new()).expect_err(path) {
            Excess::Path { path: named, why } => {
                assert_eq!(named, path);
                why
            }
            other => panic!("{path} was refused as {}", other.words()),
        }
    };
    assert!(offence("../escape").contains(".."), "{}", offence("../escape"));
    assert!(offence("/abs").contains("absolute"));
    assert!(offence("C:\\x").contains("drive"));
    assert!(offence("a//b").contains("empty component"));
    assert!(offence("a/./b").contains("`.` component"));
    assert!(offence("src/").contains("separator"));
    assert!(offence("back\\slash").contains("backslash"));
    assert!(offence("").contains("empty"));
    let long = format!("src/{}.rs", "a".repeat(Limitsx::DEFAULT.max_path_len));
    assert!(offence(&long).contains("past the limit"));

    // A tree of real members, at the paths Cargo expects them.
    tree.add_at("Cargo.toml", b"[package]\nname = \"head\"\n".to_vec())
        .expect("the manifest");
    tree.add_at("Cargo.lock", b"version = 4\n".to_vec())
        .expect("the lockfile");
    tree.add_at("src/main.rs", b"fn main() {}\n".to_vec())
        .expect("a source");
    assert_eq!(tree.tree_len(), 3);
    assert_eq!(
        tree.tree_names(),
        ["Cargo.toml", "Cargo.lock", "src/main.rs"],
        "declaration order, not name order"
    );
    // A member is added once, and an unrelated private sibling was never named at all.
    assert!(tree.add_at("Cargo.toml", Vec::new()).is_err());
    assert!(tree.tree_get("salary.ods").is_none());
    // The flat form is untouched by any of it.
    assert_eq!(tree.len(), 0);
    assert!(tree.names().is_empty());

    // Written out, the tree is a project: the members at their real paths, only the directories
    // they name, and nothing outside the root.
    let root = tempfile::tempdir().expect("a root");
    let staged = tree
        .stage_into(root.path(), &Limitsx::DEFAULT)
        .expect("the tree");
    assert_eq!(staged.len(), 3);
    for path in &staged {
        assert!(path.starts_with(root.path()), "{}", path.display());
    }
    assert_eq!(
        fs::read(root.path().join("Cargo.toml")).expect("the manifest"),
        b"[package]\nname = \"head\"\n"
    );
    assert!(root.path().join("Cargo.lock").is_file());
    assert_eq!(
        fs::read(root.path().join("src/main.rs")).expect("a source"),
        b"fn main() {}\n"
    );
    // Only what the members name: `src` and the three files, and no `.cargo`, no `vendor`.
    let mut made: Vec<String> = fs::read_dir(root.path())
        .expect("the root")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    made.sort();
    assert_eq!(made, ["Cargo.lock", "Cargo.toml", "src"]);
    // An over-budget tree is refused before a byte is written, naming the bound it passed.
    let narrow = Limitsx {
        max_files: 2,
        ..Limitsx::DEFAULT
    };
    let elsewhere = tempfile::tempdir().expect("another root");
    assert_eq!(
        tree.stage_into(elsewhere.path(), &narrow)
            .expect_err("three members"),
        Excess::Files {
            limit: 2,
            found: 3
        }
    );
    assert_eq!(
        fs::read_dir(elsewhere.path()).expect("empty").count(),
        0,
        "a refused tree writes nothing at all"
    );
    let starved = Limitsx {
        max_total_bytes: 4,
        ..Limitsx::DEFAULT
    };
    assert!(matches!(
        tree.stage_into(elsewhere.path(), &starved),
        Err(Excess::Total { limit: 4, .. })
    ));
}

/// The two Cargo steps are the adapters handed a project tree, and a build is unavailable until
/// the vendored registry its locked dependencies resolve from is declared.
///
/// Both need the tree for the same reason, which is Cargo's and not this repository's: Cargo
/// parses the targets a manifest declares, so a `Cargo.toml` handed over without the `src/`
/// beside it is refused with "no targets specified in the manifest" — by `cargo vendor` just as
/// by `cargo build`. Nothing else registered here reads a project.
#[test]
fn the_two_cargo_steps_are_handed_a_tree_and_a_build_needs_a_vendored_registry() {
    let build = tool::adapter("cargo.build").expect("registered");
    let staging: Vec<&str> = adapters()
        .iter()
        .filter(|adapter| adapter.stages_a_tree())
        .map(|adapter| adapter.id)
        .collect();
    assert_eq!(
        staging,
        ["cargo.build", "cargo.test", "cargo.metadata", "cargo.vendor"],
        "the registered adapters handed a whole project"
    );
    assert_eq!(tool::STAGES_A_TREE.to_vec(), staging);
    // Its declared members are project-relative paths, because a tree is what it reads.
    assert_eq!(
        build.inputs,
        [
            cargo::MANIFEST,
            cargo::LOCKFILE,
            cargo::TOOLCHAIN_FILE,
            cargo::PROJECT_CONFIG
        ]
    );

    let scratch = tempfile::tempdir().expect("scratch");
    let choices = || BTreeMap::from([("target", "riscv32imc-unknown-none-elf")]);
    let project = || {
        let mut tree = Closure::new();
        tree.add_at(
            cargo::MANIFEST,
            b"[package]\nname = \"head\"\nedition = \"2024\"\n".to_vec(),
        )
        .expect("the manifest");
        tree.add_at(cargo::LOCKFILE, b"version = 4\n".to_vec())
            .expect("the lockfile");
        tree.add_at(
            cargo::TOOLCHAIN_FILE,
            b"[toolchain]\nchannel = \"1.90.0\"\n".to_vec(),
        )
        .expect("the toolchain pin");
        tree.add_at(cargo::PROJECT_CONFIG, b"[net]\noffline = true\n".to_vec())
            .expect("the project configuration");
        tree.add_at("src/main.rs", b"#![no_std]\n".to_vec())
            .expect("a source");
        tree
    };

    // A declared member that is absent is named, and a member the adapter writes for itself may
    // not be supplied by a caller.
    let mut short = Closure::new();
    short
        .add_at(cargo::MANIFEST, b"[package]\n".to_vec())
        .expect("the manifest");
    assert_eq!(
        prepare_tree(build, &short, choices(), None, scratch.path())
            .expect_err("no lockfile"),
        Refused::MissingInput(cargo::LOCKFILE)
    );
    let mut forged = project();
    forged
        .add_at(cargo::VENDORED_CONFIG, b"[source.crates-io]\n".to_vec())
        .expect("a caller's copy");
    assert!(matches!(
        prepare_tree(build, &forged, choices(), None, scratch.path()),
        Err(Refused::Argument { .. })
    ));
    // A builder's whole project is one tree input: forty sources pass the default bound, which
    // counts as many files as a flat set has handles, and travel within a project's own bound.
    let mut large = project();
    for n in 0..40 {
        large
            .add_at(&format!("src/m{n}.rs"), b"pub fn f() {}\n".to_vec())
            .expect("a module");
    }
    assert!(matches!(
        prepare_tree(build, &large, choices(), None, scratch.path()),
        Err(Refused::Argument { .. })
    ));
    let whole = Limitsx {
        max_files: 256,
        ..Limitsx::DEFAULT
    };
    let staged = prepare_tree_within(build, &large, choices(), None, scratch.path(), &whole)
        .expect("the whole project travels as one tree");
    assert!(staged.only_fixed_parts(), "no caller string reaches argv");
    let tight = Limitsx {
        max_files: 40,
        ..Limitsx::DEFAULT
    };
    assert!(prepare_tree_within(build, &large, choices(), None, scratch.path(), &tight).is_err());

    // Only an adapter that declares a tree may be prepared with one.
    let netlist = tool::adapter("kicad.sch.netlist").expect("registered");
    assert!(prepare_tree(netlist, &project(), BTreeMap::new(), None, scratch.path()).is_err());

    // Staged, the tree is a project: the manifest `--manifest-path` names, with its lockfile,
    // its own configuration and `src/` beside it.
    let bare = prepare_tree(build, &project(), choices(), None, scratch.path())
        .expect("a prepared build");
    assert!(bare.only_fixed_parts(), "no caller string reaches argv");
    let argv: Vec<String> = bare
        .argv()
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        Path::new(argv.last().expect("the configuration")),
        bare.input_dir().join(cargo::VENDORED_CONFIG)
    );
    let manifest = bare.input_dir().join(cargo::MANIFEST);
    assert!(argv.contains(&manifest.to_string_lossy().into_owned()));
    assert!(bare.input_dir().join("src/main.rs").is_file());
    assert!(bare.input_dir().join(".cargo/config.toml").is_file());
    // Without a declared directory the adapter writes no replacement at all.
    assert!(!bare.input_dir().join(cargo::VENDORED_CONFIG).exists());
    assert_eq!(bare.reads(), None);

    // A provider that is present and reviewed, so nothing else can be the reason.
    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("cargo"), b"#!/bin/false\n").expect("a stand-in installation");
    let mut profile = Profile::empty();
    profile
        .select("cargo.build", bin.join("cargo"))
        .expect("selected");
    assert!(profile.retest("cargo.build", Some("1.90.0".into())).is_some());
    let provider = profile.provider("cargo.build").expect("provider");
    let budget = Budget::new(Limits::LABORATORY.memory, Limits::LABORATORY.cores);
    let whole = budget.free();
    let cancel = Cancel::new().expect("a cancel");
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");

    // No vendored registry: the job is unavailable and says which directory and what to do. It
    // is never a fetch — the worker has no interfaces.
    let outcome = tool::run(
        bare.provided_by(provider),
        &budget,
        &cancel,
        &mut store,
    );
    match &outcome {
        Outcome2::Unavailable(why) => {
            assert!(why.contains("vendored registry"), "{why}");
            assert!(why.contains("cargo vendor"), "the alternative is stated: {why}");
            assert!(
                why.contains("cargo.vendor"),
                "the step that produces one is named: {why}"
            );
            assert!(why.contains("not an alternative"), "{why}");
        }
        other => panic!("a build without a registry is unavailable: {}", other.words()),
    }
    assert_eq!(budget.free(), whole, "the lease came back on every path");
    assert!(store_contents(&root).is_empty());

    // With one, the adapter writes its own replacement from its own template, and the directory
    // travels as a declared read-only path rather than as a word of argv.
    let vendor = scratch.path().join("crates-vendor");
    fs::create_dir_all(&vendor).expect("a vendored registry");
    let ready = prepare_tree(
        build,
        &project(),
        choices(),
        Some(vendor.as_path()),
        scratch.path(),
    )
    .expect("a prepared build");
    assert!(ready.only_fixed_parts(), "the directory never reaches argv");
    assert_eq!(ready.reads(), Some(vendor.as_path()));
    let written = fs::read_to_string(ready.input_dir().join(cargo::VENDORED_CONFIG))
        .expect("the replacement the adapter wrote");
    assert!(
        written.contains("[source.crates-io]") && written.contains("replace-with = \"vendored\""),
        "{written}"
    );
    assert!(
        written.contains(&format!("directory = \"{}\"", vendor.display())),
        "{written}"
    );
    assert!(
        !ready
            .argv()
            .iter()
            .any(|word| Path::new(word).starts_with(&vendor)),
        "the caller's directory reaches a configuration file, never argv"
    );
    // It is admitted now: whatever is left to say has nothing to do with the registry.
    let provider = profile.provider("cargo.build").expect("provider");
    let outcome = tool::run(
        ready.provided_by(provider),
        &budget,
        &cancel,
        &mut store,
    );
    assert!(
        !outcome.words().contains("vendored registry"),
        "the registry is no longer what is missing: {}",
        outcome.words()
    );
    assert_eq!(budget.free(), whole, "the lease came back on every path");
    assert!(store_contents(&root).is_empty(), "nothing was adopted");

    // A `build.rs` beside the manifest is reported as a fact, read from the staged tree itself.
    let mut with_script = project();
    with_script
        .add_at("build.rs", b"fn main() {}\n".to_vec())
        .expect("a build script");
    let scripted = prepare_tree(
        build,
        &with_script,
        choices(),
        Some(vendor.as_path()),
        scratch.path(),
    )
    .expect("a prepared build");
    let facts = tool::declared_facts(&scripted);
    assert_eq!(facts.len(), 1, "{facts:?}");
    assert!(facts[0].contains("build.rs"), "{}", facts[0]);

    // A tree is bounded by its file count and its bytes, because its members are files and not
    // descriptors: the launcher's handle limit has nothing to say about them.
    let mut many = Closure::new();
    for i in 0..MAX_INPUTS + 8 {
        many.add_at(&format!("src/unit-{i:02}.rs"), vec![0; 8])
            .expect("a member");
    }
    assert!(
        many.tree_len() > MAX_INPUTS,
        "more members than the handle limit allows"
    );
    assert_eq!(
        admit(&many, &Limitsx::DEFAULT, &[], &Profile::empty(), build.id),
        Err(Excess::Files {
            limit: MAX_INPUTS,
            found: MAX_INPUTS + 8
        }),
        "the file count bounds it instead"
    );
    let generous = Limitsx {
        max_files: 1024,
        ..Limitsx::DEFAULT
    };
    // Raising the bound admits the count; the declared members are still looked for by path.
    assert_eq!(
        admit(&many, &generous, build.inputs, &Profile::empty(), build.id),
        Err(Excess::Missing {
            name: cargo::MANIFEST.into()
        })
    );
    let mut over = project();
    over.add_at("src/huge.rs", vec![0; 64]).expect("a member");
    assert!(matches!(
        admit(
            &over,
            &Limitsx {
                max_total_bytes: 8,
                ..generous
            },
            &[],
            &Profile::empty(),
            build.id
        ),
        Err(Excess::Total { limit: 8, .. })
    ));
}

// ------------------------------------------------- the declared grants

/// Two capability-level grants exist, each held by exactly one capability, each disjoint from the
/// other, and neither of them a missing limit.
#[test]
fn cargo_vendor_is_the_one_capability_granted_a_network_and_nothing_else_changes() {
    // One list, one answer, one capability.
    assert_eq!(tool::NEEDS_NETWORK.to_vec(), ["cargo.vendor"]);
    let granted: Vec<&str> = adapters()
        .iter()
        .filter(|adapter| adapter.needs_network())
        .map(|adapter| adapter.id)
        .collect();
    assert_eq!(granted, ["cargo.vendor"], "exactly one may reach a network");
    let compiling: Vec<&str> = adapters()
        .iter()
        .filter(|adapter| adapter.runs_what_it_writes())
        .map(|adapter| adapter.id)
        .collect();
    assert_eq!(
        compiling,
        ["cargo.build", "cargo.test"],
        "exactly the two Cargo jobs run what they write"
    );
    // The two grants are never held together: a fetch compiles nothing, a build has no network.
    for adapter in adapters() {
        assert!(
            !(adapter.needs_network() && adapter.runs_what_it_writes()),
            "{}",
            adapter.id
        );
    }

    // Neither grant is counted by `missing`, and both are printed and named.
    let plain = all_held();
    assert!(plain.missing().is_empty());
    assert_eq!(plain.trust().words(), "confined");
    assert_eq!(
        plain.lines()[6],
        "interfaces: none: its own namespace has no interfaces",
        "a job that declared nothing says so: {:?}",
        plain.lines()
    );

    let mut fetch = all_held();
    fetch.network = Hold::Missing("no network namespace was made for it".into());
    fetch.interfaces = Interfaces::Declared {
        declared_by: "cargo.vendor".into(),
    };
    assert_eq!(fetch.missing(), plain.missing(), "a grant is not a hold");
    assert!(fetch.trust().is_confined());
    assert!(fetch.trust().words().contains("cargo.vendor"), "{}", fetch.trust().words());
    assert!(
        fetch.lines().iter().any(|line| line == "interfaces: reachable, as `cargo.vendor` declares"),
        "{:?}",
        fetch.lines()
    );
    // An isolated job with the grant is still a job this layer will run.
    assert_eq!(isolation(Some(&fetch), Requirement::Confined), Ok(()));

    let mut build = all_held();
    build.staging = Staging::Executable {
        declared_by: "cargo.build".into(),
    };
    assert_eq!(build.missing(), plain.missing());
    assert!(build.trust().words().contains("cargo.build"));
    assert!(
        build.lines().iter().any(|line| line == "staging: executable, as `cargo.build` declares"),
        "{:?}",
        build.lines()
    );

    // A fetch is confined in every other respect, which is what the adapter declares: a tree it
    // alone writes, a Cargo home inside it, no $HOME, and no device word anywhere.
    let vendor = tool::adapter("cargo.vendor").expect("registered");
    assert_eq!(vendor.requirement, Requirement::Confined);
    assert!(vendor.stages_a_tree(), "a fetch resolves a project, not a handle");
    assert_eq!(vendor.produces_a_directory(), Some(cargo::VENDOR_DIR));
    assert!(
        vendor.needs.iter().any(|need| need.contains("system-call filter")),
        "the half the namespace grant does not cover is named: {:?}",
        vendor.needs
    );

    // Without a destination the directory would be deleted with the staging folder, so the job
    // says so instead of producing a tree nobody kept.
    let scratch = tempfile::tempdir().expect("scratch");
    let mut tree = Closure::new();
    tree.add_at(cargo::MANIFEST, b"[package]\nname = \"head\"\n".to_vec())
        .expect("the manifest");
    tree.add_at(cargo::LOCKFILE, b"version = 4\n".to_vec())
        .expect("the lockfile");
    let inv = prepare_tree(vendor, &tree, BTreeMap::new(), None, scratch.path())
        .expect("a prepared fetch");
    assert!(inv.only_fixed_parts(), "no caller string reaches argv");
    assert_eq!(inv.produces(), None);
    let argv: Vec<String> = inv
        .argv()
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    assert_eq!(argv[0], "vendor");
    assert_eq!(argv[1], "--locked");
    assert_eq!(argv[2], "--manifest-path");
    assert_eq!(Path::new(&argv[3]), inv.input_dir().join(cargo::MANIFEST));
    assert_eq!(argv[4], "--versioned-dirs");
    assert_eq!(argv[5], cargo::VENDOR_DIR, "the positional directory, by its own name");
    assert_eq!(argv.len(), 6);

    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("cargo"), b"#!/bin/false\n").expect("a stand-in installation");
    let mut profile = Profile::empty();
    profile.select("cargo.vendor", bin.join("cargo")).expect("selected");
    assert!(profile.retest("cargo.vendor", Some("1.90.0".into())).is_some());
    let provider = profile.provider("cargo.vendor").expect("provider");
    let budget = Budget::new(Limits::LABORATORY.memory, Limits::LABORATORY.cores);
    let whole = budget.free();
    let cancel = Cancel::new().expect("a cancel");
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");
    let outcome = tool::run(inv.provided_by(provider), &budget, &cancel, &mut store);
    match &outcome {
        Outcome2::Unavailable(why) => {
            assert!(why.contains("produces_into"), "{why}");
            assert!(why.contains("vendor"), "{why}");
        }
        other => panic!("a fetch with nowhere to put its tree: {}", other.words()),
    }
    assert_eq!(budget.free(), whole, "the lease came back on every path");
    assert!(store_contents(&root).is_empty());

    // A destination that already exists is refused too: a vendored registry is written whole.
    let taken = scratch.path().join("already-there");
    fs::create_dir_all(&taken).expect("a directory in the way");
    let again = prepare_tree(vendor, &tree, BTreeMap::new(), None, scratch.path())
        .expect("a prepared fetch")
        .produces_into(&taken);
    assert_eq!(again.produces(), Some(taken.as_path()));
    let provider = profile.provider("cargo.vendor").expect("provider");
    let outcome = tool::run(again.provided_by(provider), &budget, &cancel, &mut store);
    assert!(
        outcome.words().contains("already exists"),
        "{}",
        outcome.words()
    );
    assert_eq!(budget.free(), whole, "the lease came back on every path");
}

// ------------------------------------------------- the image step

/// `esptool.elf2image` is what turns a build's ELF into a flashable image: every word of it is
/// fixed or a closed choice, and every image it admits is validated before anything is adopted.
#[test]
fn the_image_step_builds_fixed_words_and_validates_every_image_before_adoption() {
    let scratch = tempfile::tempdir().expect("scratch");
    let image = tool::adapter("esptool.elf2image").expect("esptool.elf2image is registered");
    assert_eq!(image.program, "esptool");
    assert_eq!(image.id, esptool::ELF2IMAGE.id);

    // The whole argv, from the adapter's own words, a closed choice each for the chip and the
    // three header fields, one staged input path and one declared output name.
    let chosen = String::from("esp32c3");
    let inv = prepare(
        image,
        BTreeMap::from([(esptool::ELF, sealed("elf", b"\x7fELF the linked program"))]),
        BTreeMap::from([
            ("chip", chosen.as_str()),
            ("flash_mode", "dio"),
            ("flash_freq", "80m"),
            ("flash_size", "4MB"),
        ]),
        scratch.path(),
    )
    .expect("a prepared image step");
    assert!(inv.only_fixed_parts(), "a caller string reached argv");
    let argv: Vec<String> = inv
        .argv()
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        argv[..9],
        [
            "--chip",
            "esp32c3",
            "elf2image",
            "--flash_mode",
            "dio",
            "--flash_freq",
            "80m",
            "--flash_size",
            "4MB",
        ]
    );
    assert_eq!(argv[9], "--output");
    assert_eq!(argv[10], esptool::APPLICATION, "a relative name in its own folder");
    assert_eq!(Path::new(&argv[11]), inv.input_dir().join(esptool::ELF));
    assert_eq!(argv.len(), 12);
    assert_eq!(
        inv.chosen(),
        [
            ("chip", "esp32c3"),
            ("flash_mode", "dio"),
            ("flash_freq", "80m"),
            ("flash_size", "4MB")
        ]
    );

    // A value outside any of the four sets is refused by the name of the thing it was chosen for.
    for (name, hostile) in [
        ("chip", "esp32c6"),
        ("flash_mode", "dio; rm -rf /"),
        ("flash_freq", "120m"),
        ("flash_size", "64MB"),
    ] {
        let mut choices = BTreeMap::from([
            ("chip", "esp32c3"),
            ("flash_mode", "dio"),
            ("flash_freq", "80m"),
            ("flash_size", "4MB"),
        ]);
        choices.insert(name, hostile);
        let refused = prepare(
            image,
            BTreeMap::from([(esptool::ELF, sealed("elf", b"\x7fELF"))]),
            choices,
            scratch.path(),
        )
        .expect_err("a value outside its closed set");
        assert_eq!(
            refused,
            Refused::Argument {
                name: name.into(),
                value: hostile.into()
            }
        );
    }

    // The images it admits, validated before adoption: the magic the boot ROM reads, a file with
    // something in it, and a size the board's flash can hold.
    let good = [&[esptool::IMAGE_MAGIC][..], &[0u8; 255]].concat();
    let staged = prepare(
        image,
        BTreeMap::from([(esptool::ELF, sealed("elf", b"\x7fELF"))]),
        BTreeMap::from([
            ("chip", "esp32c3"),
            ("flash_mode", "dio"),
            ("flash_freq", "80m"),
            ("flash_size", "4MB"),
        ]),
        scratch.path(),
    )
    .expect("a prepared image step");
    fs::write(staged.output_dir().join(esptool::APPLICATION), &good).expect("staged");
    let collected = Staged::collect(image, staged.output_dir()).expect("collected");
    assert_eq!(collected.names(), [esptool::APPLICATION]);
    collected.validate().expect("a real image validates");

    // A boot loader without the magic byte, an empty image, and one larger than the board's
    // declared flash are each refused — by name, before anything is adopted.
    let four_mib = 4 * MIB;
    assert!(
        esptool::image(esptool::BOOTLOADER, &[0x11; 64], four_mib)
            .expect_err("no magic")
            .contains("ESP image magic")
    );
    assert!(
        esptool::image(esptool::BOOTLOADER, &[], four_mib)
            .expect_err("empty")
            .contains("is empty")
    );
    assert!(
        esptool::image(esptool::APPLICATION, &good, 64)
            .expect_err("past the flash")
            .contains("past the 64 bytes of flash")
    );
    assert!(
        esptool::image("anything-else.bin", &good, four_mib)
            .expect_err("an undeclared name")
            .contains("is not one of the images")
    );
    // The same refusal through the adapter's own validator, which is what runs before adoption.
    let wrong = prepare(
        image,
        BTreeMap::from([(esptool::ELF, sealed("elf", b"\x7fELF"))]),
        BTreeMap::from([
            ("chip", "esp32c3"),
            ("flash_mode", "dio"),
            ("flash_freq", "80m"),
            ("flash_size", "4MB"),
        ]),
        scratch.path(),
    )
    .expect("a prepared image step");
    fs::write(wrong.output_dir().join(esptool::APPLICATION), [0x11; 64]).expect("staged");
    let collected = Staged::collect(image, wrong.output_dir()).expect("collected");
    assert!(matches!(
        collected.validate(),
        Err(Refused::MalformedOutput { ref name, .. }) if name == esptool::APPLICATION
    ));

    // It neither flashes nor reaches anything: no network, no executable staging, no device word.
    assert!(!image.needs_network());
    assert!(!image.runs_what_it_writes());
    assert!(image.produces_a_directory().is_none());
}

/// `espflash.save-image` is the preferred image step and the one that closes the boot loader
/// hole: every word of it is fixed or a closed choice, `--merge` is there, and the one image it
/// admits is validated before anything is adopted.
#[test]
fn the_merged_image_step_builds_fixed_words_and_validates_the_whole_flash_map() {
    let scratch = tempfile::tempdir().expect("scratch");
    let image = tool::adapter("espflash.save-image").expect("espflash.save-image is registered");
    assert_eq!(image.program, "espflash");
    assert_eq!(image.id, espflash::SAVE_IMAGE.id);

    // The whole argv, from the adapter's own words, one closed choice for the chip, one staged
    // input path and one declared output name. Nothing else.
    let chosen = String::from("esp32c3");
    let inv = prepare(
        image,
        BTreeMap::from([(
            espflash::ELF,
            sealed("elf", b"\x7fELF the linked program"),
        )]),
        BTreeMap::from([("chip", chosen.as_str())]),
        scratch.path(),
    )
    .expect("a prepared image step");
    assert!(inv.only_fixed_parts(), "a caller string reached argv");
    let argv: Vec<String> = inv
        .argv()
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        argv[..7],
        [
            "save-image",
            "--chip",
            "esp32c3",
            "--merge",
            "--skip-padding",
            "--flash-freq",
            "80mhz"
        ]
    );
    // `--merge` is the word that makes espflash write its own bundled boot loader and partition
    // table into the image: without it this step would close nothing.
    assert!(argv.contains(&"--merge".to_owned()));
    // No update check: it would open a socket in a job that has no network.
    assert_eq!(argv[7], "--skip-update-check");
    // The ELF first, the output file second: espflash's two positionals, in that order.
    assert_eq!(Path::new(&argv[8]), inv.input_dir().join(espflash::ELF));
    assert_eq!(argv[9], espflash::MERGED, "a relative name in its own folder");
    assert_eq!(argv.len(), 10);
    assert_eq!(inv.chosen(), [("chip", "esp32c3")]);
    // Exactly one flash-configuration flag is passed, and it is the clock, because espflash's own
    // default (40 MHz) is the one of the three that disagrees with the board profile. The image
    // header must say what the project declares; `--flash-size` and `--flash-mode` already match
    // espflash's defaults and stay unspoken. See the adapter's module header.
    // Flags only: the staged ELF's own path sits under a folder named for this capability, so it
    // carries the word "espflash" without being a flag of any kind.
    let configured: Vec<&String> = argv
        .iter()
        .filter(|word| word.starts_with("--") && word.contains("flash"))
        .collect();
    assert_eq!(configured, ["--flash-freq"], "{argv:?}");
    // The word it carries is the clock the board profile declares, in espflash's own spelling:
    // `crates/ailuros/src/project/c3.rs` writes `FLASH_FREQ` as `80m` for esptool's closed set,
    // and this adapter writes `80mhz` for clap's. Neither crate can see the other — the worker is
    // below Ailuros and names its capability by id — so the two spellings are tied by this test
    // and by the comment on `c3::FLASH_FREQ`, which names this file.
    assert_eq!(argv[6], "80mhz");

    // A chip outside the closed set is refused by the name of the thing it was chosen for, and
    // never reaches argv.
    for hostile in ["esp32c6", "esp32c3; rm -rf /", ""] {
        let refused = prepare(
            image,
            BTreeMap::from([(espflash::ELF, sealed("elf", b"\x7fELF"))]),
            BTreeMap::from([("chip", hostile)]),
            scratch.path(),
        )
        .expect_err("a value outside its closed set");
        assert_eq!(
            refused,
            Refused::Argument {
                name: "chip".into(),
                value: hostile.into()
            }
        );
    }

    // The image it admits, validated before adoption: the magic the boot ROM reads first, a file
    // with something in it, and a size the board's flash can hold.
    let good = [&[espflash::IMAGE_MAGIC][..], &[0xffu8; 255]].concat();
    let staged = prepare(
        image,
        BTreeMap::from([(espflash::ELF, sealed("elf", b"\x7fELF"))]),
        BTreeMap::from([("chip", "esp32c3")]),
        scratch.path(),
    )
    .expect("a prepared image step");
    fs::write(staged.output_dir().join(espflash::MERGED), &good).expect("staged");
    let collected = Staged::collect(image, staged.output_dir()).expect("collected");
    assert_eq!(collected.names(), [espflash::MERGED]);
    collected.validate().expect("a real merged image validates");

    // An image without the magic byte, an empty one, and one larger than the board's declared
    // flash are each refused — by name, before anything is adopted.
    let four_mib = 4 * MIB;
    assert!(
        espflash::image(espflash::MERGED, &[0x11; 64], four_mib)
            .expect_err("no magic")
            .contains("ESP image magic")
    );
    assert!(
        espflash::image(espflash::MERGED, &[], four_mib)
            .expect_err("empty")
            .contains("is empty")
    );
    assert!(
        espflash::image(espflash::MERGED, &good, 64)
            .expect_err("past the flash")
            .contains("past the 64 bytes of flash")
    );
    assert!(
        espflash::image("head.bin", &good, four_mib)
            .expect_err("an undeclared name")
            .contains("is not the image this step produces")
    );
    // The same refusal through the adapter's own validator, which is what runs before adoption.
    let wrong = prepare(
        image,
        BTreeMap::from([(espflash::ELF, sealed("elf", b"\x7fELF"))]),
        BTreeMap::from([("chip", "esp32c3")]),
        scratch.path(),
    )
    .expect("a prepared image step");
    fs::write(wrong.output_dir().join(espflash::MERGED), [0x11; 64]).expect("staged");
    let collected = Staged::collect(image, wrong.output_dir()).expect("collected");
    assert!(matches!(
        collected.validate(),
        Err(Refused::MalformedOutput { ref name, .. }) if name == espflash::MERGED
    ));

    // It neither flashes nor reaches anything: no network, no executable staging, no device word,
    // and nothing beyond the loader to read.
    assert!(!image.needs_network());
    assert!(!image.runs_what_it_writes());
    assert!(image.produces_a_directory().is_none());
    assert!(espflash::RUNTIME.is_empty(), "a Rust binary needs no interpreter");
}

// ------------------------------------------------- the registry itself

#[test]
fn every_capability_the_trail_names_is_registered_exactly_once() {
    let expected = [
        "kicad.sch.erc",
        "kicad.sch.netlist",
        "kicad.pcb.drc",
        "kicad.pcb.ipc2581",
        "ngspice.batch",
        "icarus.elaborate",
        "icarus.compile",
        "icarus.simulate",
        "yosys.synthesize",
        "nextpnr.ice40",
        "icepack.bitstream",
        "openroad.flow",
        "opensta.timing",
        "cargo.build",
        "cargo.test",
        "cargo.metadata",
        "cargo.vendor",
        "esptool.elf2image",
        "espflash.save-image",
    ];
    let ids: Vec<&str> = adapters().iter().map(|a| a.id).collect();
    assert_eq!(ids, expected);
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "a capability is registered once");
    assert!(tool::adapter("kicad.sch.erc_and_more").is_none());
    assert!(ids.contains(&"yosys.synthesize"));
    assert!(!ids.iter().any(|id| id.starts_with("icarus.") && id.contains("synth")));
    // Nothing registered here reaches a device. The image step's `--flash_mode`, `--flash_freq`
    // and `--flash_size` are fields of an image **header**, written into a file: the words that
    // would reach a chip — a port, a baud rate, a write, an erase — appear nowhere at all.
    for adapter in adapters() {
        assert_eq!(adapter.requirement, Requirement::Confined, "{}", adapter.id);
        for arg in adapter.arguments {
            if let Arg::Word(word) = arg {
                // Whole segments, not substrings: a flag and a subcommand are `-`-separated
                // words, so `--port`, `--baud-rate`, `write-bin` and `erase-flash` are all
                // caught, while `export` — which is how `kicad-cli` spells a read-only export,
                // and which merely contains the letters of "port" — is not.
                let reaches_a_device = word
                    .split('-')
                    .any(|part| matches!(part, "port" | "baud" | "erase" | "write"));
                assert!(!reaches_a_device, "{}: {word}", adapter.id);
                // esptool spells these with underscores and espflash with hyphens; both name
                // fields of an image **header**, not anything that reaches a chip.
                let header_field = matches!(
                    *word,
                    "--flash_mode"
                        | "--flash_freq"
                        | "--flash_size"
                        | "--flash-mode"
                        | "--flash-freq"
                        | "--flash-size"
                );
                assert!(
                    !word.contains("flash") || header_field,
                    "{}: {word} names flash and is not an image header field",
                    adapter.id
                );
                assert!(
                    !header_field
                        || matches!(adapter.id, "esptool.elf2image" | "espflash.save-image"),
                    "{}: only an image step writes an image header",
                    adapter.id
                );
            }
        }
    }
}

/// The scratch folders an invocation makes go with it: a refused or failed run leaves no bytes.
#[test]
fn an_invocation_removes_its_scratch_folder() {
    let scratch = tempfile::tempdir().expect("scratch");
    let netlist = tool::adapter("kicad.sch.netlist").expect("registered");
    let staged: PathBuf = {
        let inv = prepared(scratch.path(), netlist);
        let dir = inv.input_dir().to_path_buf();
        assert!(dir.join(tool::staged_input(netlist, "sheet")).is_file());
        dir
    };
    assert!(!staged.exists(), "the staged copy went with the invocation");
}

// ------------------------------------------------- the reviewed system-call exception

/// The network grant is two-sided, and this is the half the system-call filter holds: one named
/// set, carved out of what the filter otherwise refuses, admitted for the one capability that
/// declares the grant and for nothing else.
#[test]
fn the_socket_exception_names_exactly_what_a_dependency_fetch_needs() {
    let names: Vec<&str> = seccomp::NETWORK_CALLS
        .iter()
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        names,
        ["socket", "connect", "bind"],
        "the endpoint, the connection and the local address a client is given, and nothing else"
    );
    // The same three words a reviewer reads in one job's `system calls` hold.
    assert_eq!(seccomp::admitted_calls(), "`socket`, `connect`, `bind`");
    // Nothing that serves: a dependency fetch is a client and never accepts a connection.
    for serving in ["listen", "accept", "accept4"] {
        assert!(!names.contains(&serving), "{serving} belongs to a server");
    }
    // Absent a declaration there is no exception at all: the default filter refuses sockets, so
    // a job, a worker or a caller that says nothing gets the filter that always was.
    assert_eq!(Sockets::default(), Sockets::Refused);
    assert_ne!(Sockets::Refused, Sockets::Admitted);

    // And exactly one capability can obtain it: the same one list the launcher reads for the
    // namespace half, so the two halves can never be granted to different tools.
    assert_eq!(tool::NEEDS_NETWORK.to_vec(), ["cargo.vendor"]);
    let declaring: Vec<&str> = adapters()
        .iter()
        .filter(|adapter| adapter.needs_network())
        .map(|adapter| adapter.id)
        .collect();
    assert_eq!(declaring, ["cargo.vendor"]);
    let row = Profile::empty()
        .report()
        .into_iter()
        .find(|row| row.id == "cargo.vendor")
        .expect("a row");
    assert!(row.needs_network());
    assert!(
        row.words().contains("filter admits sockets"),
        "the Tools view says both halves: {}",
        row.words()
    );
}

// ------------------------------------------------- the packaging script

/// The Arch and NixOS install script and the registry name the same capabilities, it prints a line
/// for every one of them on both systems, it refuses a capability it has no adapter for, and
/// without `--install` it still only prints. Nothing here ever passes `--install`.
///
/// Every registered capability has its entry: the carve-out that once held `espflash.save-image`
/// back retired itself when the script gained one, which is what it was built to do.
#[test]
fn the_install_script_lists_every_registered_capability_and_only_prints() {
    let test = "the_install_script_lists_every_registered_capability_and_only_prints";
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/packaging/linux/install-ailuros-tools.sh");
    if !script.is_file() {
        eprintln!("{test}: not proved here: {} is absent", script.display());
        return;
    }
    if !Path::new("/bin/bash").is_file() {
        eprintln!("{test}: not proved on this host: no /bin/bash");
        return;
    }
    let source = fs::read_to_string(&script).expect("the script");

    // It parses.
    let checked = std::process::Command::new("/bin/bash")
        .arg("-n")
        .arg(&script)
        .output()
        .expect("bash -n");
    assert!(
        checked.status.success(),
        "bash -n: {}",
        String::from_utf8_lossy(&checked.stderr)
    );

    // The system is read from /etc/os-release, line by line, which a test cannot fabricate: the
    // two dry runs below are of a copy whose one `release=` line points at a description this
    // test wrote. Nothing else about the script is changed, and neither run is given --install.
    let line = "local release=/etc/os-release";
    assert!(source.contains(line), "the script reads /etc/os-release");
    let scratch = tempfile::tempdir().expect("scratch");
    let ids: Vec<&str> = adapters().iter().map(|a| a.id).collect();
    assert_eq!(ids.len(), 19);
    // Every registered capability is in the script: no carve-out is left.
    let listed_ids: Vec<&str> = ids.clone();
    assert_eq!(listed_ids.len(), 19);

    for system in ["arch", "nixos"] {
        let release = scratch.path().join(format!("os-release-{system}"));
        fs::write(&release, format!("ID={system}\n")).expect("a description");
        let copy = scratch.path().join(format!("install-{system}.sh"));
        fs::write(
            &copy,
            source.replace(line, &format!("local release={}", release.display())),
        )
        .expect("the copy");

        let listed = std::process::Command::new("/bin/bash")
            .arg(&copy)
            .arg("--list")
            .output()
            .expect("--list");
        assert!(listed.status.success());
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        for id in &listed_ids {
            assert!(listed.contains(id), "{system}: --list omits {id}");
        }

        // The whole set, printed. `--all` and no --install: the plan and nothing else.
        let printed = std::process::Command::new("/bin/bash")
            .arg(&copy)
            .arg("--all")
            .output()
            .expect("--all");
        assert!(
            printed.status.success(),
            "{system}: {}",
            String::from_utf8_lossy(&printed.stderr)
        );
        let out = String::from_utf8_lossy(&printed.stdout).into_owned();
        assert!(
            out.contains("None of this is needed for Commodity."),
            "{system}: the opening line stands: {out}"
        );
        for id in &listed_ids {
            assert!(out.contains(id), "{system}: no block for {id}");
        }
        // Derived from the registry, not written down: a capability added to one and not the
        // other is what this test exists to catch, so neither count may be a literal.
        assert_eq!(
            out.matches("would run:").count(),
            listed_ids.len(),
            "{system}: one line for each registered capability: {out}"
        );
        assert_eq!(
            out.matches("without it:").count(),
            listed_ids.len(),
            "{system}: and what still works without each: {out}"
        );
        assert!(
            out.contains("Printed only. Add --install to act on it."),
            "{system}: it printed rather than acted: {out}"
        );
        match system {
            "arch" => {
                // Two silicon tools and the two pinned FPGA tools use upstream recipes.
                const WITHOUT_AN_ARCH_PACKAGE: usize = 4;
                assert_eq!(
                    out.matches("Arch has no official package for it.").count(),
                    WITHOUT_AN_ARCH_PACKAGE,
                    "{out}"
                );
                assert_eq!(
                    out.matches("sudo pacman -S --needed").count(),
                    listed_ids.len() - WITHOUT_AN_ARCH_PACKAGE,
                    "{out}"
                );
                assert!(out.contains("sudo pacman -S --needed rust"), "{out}");
                assert!(out.contains("sudo pacman -S --needed esptool"), "{out}");
            }
            _ => {
                assert!(out.contains("nix develop .#ailuros-rust"), "{out}");
                assert!(out.contains("nix develop .#ailuros-tools"), "{out}");
                assert!(
                    !out.contains("pacman"),
                    "on NixOS a shell is the answer, not a mutation: {out}"
                );
            }
        }

        // A capability this build has no adapter for is refused, and nothing is printed for it.
        let refused = std::process::Command::new("/bin/bash")
            .arg(&copy)
            .arg("cargo.fetch")
            .output()
            .expect("an unknown capability");
        assert_eq!(
            refused.status.code(),
            Some(1),
            "{system}: an unknown capability exits 1"
        );
        let why = String::from_utf8_lossy(&refused.stderr).into_owned();
        assert!(
            why.contains("cargo.fetch") && why.contains("--list"),
            "{why}"
        );
    }
}

/// Ailuros 14, host tests apart from every other result: `cargo.test` is one reviewed invocation
/// of fixed words. It is handed the project as a tree, resolves only from the declared vendored
/// registry (it writes that configuration itself), runs offline, compiles and runs only the
/// package's own library tests on a host triple, and reads each test's name and verdict from the
/// harness's report. A bare-metal target is refused, a report without its summary is refused as
/// unfinished, and the report is bounded.
#[test]
fn cargo_test_runs_only_the_projects_own_tests_offline_and_reads_each_verdict() {
    let test = tool::adapter("cargo.test").expect("registered");
    assert!(test.stages_a_tree() && test.runs_what_it_writes());
    assert!(!test.needs_network(), "a test job has no network");
    assert_eq!(test.outputs, [cargo::TEST_REPORT]);
    assert_eq!(test.max_output_bytes, cargo::MAX_TEST_REPORT);

    let scratch = tempfile::tempdir().expect("scratch");
    let vendored = scratch.path().join("vendored");
    fs::create_dir_all(&vendored).expect("a vendored folder");
    let mut tree = Closure::new();
    for (path, text) in [
        (cargo::MANIFEST, "[package]\nname = \"head\"\nedition = \"2024\"\n"),
        (cargo::LOCKFILE, "version = 4\n"),
        (cargo::TOOLCHAIN_FILE, "[toolchain]\nchannel = \"1.93.0\"\n"),
        (cargo::PROJECT_CONFIG, "[net]\noffline = true\n"),
        ("src/lib.rs", "#[test]\nfn one() {}\n"),
    ] {
        tree.add_at(path, text.as_bytes().to_vec()).expect("a member");
    }
    let host = BTreeMap::from([("target", "x86_64-unknown-linux-gnu")]);
    let prepared = prepare_tree(test, &tree, host, Some(vendored.as_path()), scratch.path())
        .expect("a prepared test job");
    assert!(prepared.only_fixed_parts(), "no caller string reaches argv");
    let words: Vec<String> = prepared
        .argv()
        .iter()
        .map(|w| w.to_string_lossy().into_owned())
        .collect();
    for fixed in [
        "test",
        "--locked",
        "--offline",
        "--lib",
        "--no-fail-fast",
        "--test-threads=1",
    ] {
        assert!(words.iter().any(|w| w == fixed), "{fixed} in {words:?}");
    }
    // A bare-metal target is never a host the binary could run on.
    let bare = BTreeMap::from([("target", "riscv32imc-unknown-none-elf")]);
    assert!(prepare_tree(test, &tree, bare, Some(vendored.as_path()), scratch.path()).is_err());

    let report = b"running 3 tests\n\
                   test control::tests::stops ... ok\n\
                   test driver::tests::the_same_logic_runs_on_a_recorded_board ... FAILED\n\
                   test sample::tests::slow ... ignored\n\
                   \n\
                   test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured\n";
    assert_eq!(
        cargo::test_results(report),
        [
            ("control::tests::stops".to_owned(), true),
            (
                "driver::tests::the_same_logic_runs_on_a_recorded_board".to_owned(),
                false
            ),
        ]
    );
    assert!((test.validate)(cargo::TEST_REPORT, report).is_ok());
    let lines = (test.diagnose)(cargo::TEST_REPORT, report);
    assert!(lines.iter().any(|l| l.ends_with("recorded_board: failed")), "{lines:?}");
    // A compile error leaves no summary: refused, never read as a pass.
    let broken = b"error[E0425]: cannot find value `x`\n";
    assert!((test.validate)(cargo::TEST_REPORT, broken).is_err());
    assert!(cargo::test_results(broken).is_empty());
}

#[test]
fn cargo_metadata_is_a_locked_query_with_no_script_or_network_grant() {
    use lince_worker::tool::{Arg, cargo};
    let adapter = tool::adapter(cargo::METADATA.id).unwrap();
    let words: Vec<&str> = adapter.arguments.iter().filter_map(|a| match a {
        Arg::Word(w) => Some(*w),
        _ => None,
    }).collect();
    assert_eq!(words, ["metadata", "--format-version", "1", "--locked", "--offline",
        "--filter-platform", "--manifest-path", "--config"]);
    assert_eq!(adapter.from_stdout, Some(cargo::METADATA_REPORT));
    assert!(adapter.stages_a_tree());
    assert!(!adapter.needs_network() && !adapter.runs_what_it_writes());
    assert!(!adapter.inputs.contains(&cargo::PROJECT_CONFIG));
    let report = br#"{"version":1,"packages":[{}],"workspace_members":["root"],"resolve":{"nodes":[{"id":"root"}]}}"#;
    assert!((adapter.validate)(cargo::METADATA_REPORT, report).is_ok());
    assert!((adapter.validate)(cargo::METADATA_REPORT, &report[..report.len()-1]).is_err());
    assert!((adapter.validate)(cargo::METADATA_REPORT, br#"{"version":1,"resolve":null}"#).is_err());
}

