# Ailuros validation handoff · 21 December 2026

**Paused for discussion.** Resume only after the owner gives the go-ahead. [Delivery.lingua](Delivery.lingua) defines the marks. This note indexes the open marks at the pause.

| Plan snapshot | Validated `[x]` | Coded, awaiting validation `[/]` | Uncoded `[ ]` |
| --- | ---: | ---: | ---: |
| Pushed `main` at `20ab665a4` | 315 | 50 | 0 |
| Local working copy | 310 | 55 | 0 |

The five reopened locally are [18 lines 6, 8, 18 and 34](18-control.lingua#L6) and [20 line 36](20-acceptance.lingua#L36). The controller routing, stop reports, tests and [verification mapping](../../../crates/interface/verification/ailuros.json) for these changes are still uncommitted. No submitted run covers them. Keep the owner's staged changes to `README.md`, `ailuros-problems.md` and `institute/trails/Lince.lingua` separate.

## Where to resume

1. Review the uncommitted changes first. Check that an expired panel, Karma caller or delegate cannot send to a new activation with the same label. Exercise `retained_drive_callers_do_not_follow_a_replacement_window` and `ailuros_control_boundaries`. Check that one restrained link-loss observation leaves floor travel and four other conditions explicitly unobserved. Verify the saved capability report after reopening and replacing a unit. Keep hardware disconnected.
2. Collect the logs and artifacts from [the latest submitted Ailuros run](https://github.com/lince-social/lince/actions/runs/50856799067) and [its Linux build](https://github.com/lince-social/lince/actions/runs/50856799781). Monitoring stopped before a final verdict. Check [the preceding run](https://github.com/lince-social/lince/actions/runs/50850454620) for the first results of the polarity and sweep fixes. The [earlier interface run](https://github.com/lince-social/lince/actions/runs/50843979361) failed the loaded-probe scope check and blocked its dependent reopen case.
3. After review, pull and merge `main` before pushing. Run all 26 Ailuros groups in parallel in Actions, with the authoring baseline [50669002981](https://github.com/lince-social/lince/actions/runs/50669002981). Use the matching packaged binaries for local GPU work. Keep scratch HOME and XDG directories, and save the evidence under `target/ailuros-runs/<run-id>/`. Leave Fiote-specific work to its owner.

## All 55 open marks

Each row lists the exact plan lines at the pause. An open mark can mean missing evidence, a failed check or a change awaiting a new run.

| Plan page and lines | Open | What to verify |
| --- | ---: | --- |
| [01](01-project.lingua#L17) 17, 44 · [02](02-interfaces.lingua#L8) 8 | 3 | Journal recovery, corrupt history refusal, source identity after save and replacement preview with insufficient or unknown ratings. |
| [05](05-assembly.lingua#L15) 15 · [08](08-dynamics.lingua#L13) 13 | 2 | Harness slack, bend limits and swept clearance. Check passive and driven joints, travel limits and torque. |
| [11](11-boards.lingua#L42) 42 · [12](12-power.lingua#L15) 15 | 2 | Board geometry, connector insertion and powered-down swaps. Verify polarity and startup order in the common suite and painted interface. |
| [13](13-circuits.lingua#L8) 8, 59, 78, 104, 105 | 5 | Run `ailuros_loaded_probe` and its reopen case. Check the ideal and loaded readings, substitution limits, per-candidate scope, trigger and spectrum, cancellation and injected faults. |
| [Behavior](Behavior.lingua#L96) 96 · [Potentiometer](Potentiometer.lingua#L71) 71 · [Workbench](Workbench.lingua#L12) 12, 44 | 4 | Inspect measurement uncertainty, shaft orientation and stops, unit parsing and visible meter response. Include the paired meter comparison below. |
| [14](14-firmware.lingua#L6) 6, 63–66, 70 | 6 | Author and build Rust firmware through the installed tools. Check the simulated ADC, detached wiper, unsupported peripherals, shared execution and Karma/IDE controls. |
| [17](17-simulation.lingua#L65) 65 · [18](18-control.lingua#L6) 6, 8, 14, 18, 34 | 6 | Check isolated capture, live rewind refusal, offline replay, expiry at 100 ms, no restart at 110 ms, pod exchange, operating limits and the local routing changes. |
| [19](19-manufacturing.lingua#L6) 6, 8, 12, 13, 22 | 5 | Exercise `ailuros_workshop_delivery` through inspection and restore. Three sets at 75% yield need four inputs. Separate the permission fee and remove stale choices from the selected price after a quote or quantity change. |
| [20](20-acceptance.lingua#L36) 36, 38 | 2 | Separate simulated faults from observed stops by run, fault and rig. Publish and reopen the synthetic independent repair history, refuse changed hardware and retain the earlier report. |
| [22](22-logic.lingua#L6) 6–8, 71–72 · [23](23-silicon.lingua#L6) 6–8, 27–30 | 12 | Repeat the 65,536 input pairs, carry fault, FPGA implementation and tool review. Verify OpenROAD/OpenSTA, constraint invalidation, connectivity, layout, parasitics, package and board margins. |
| [Authoring](Authoring.lingua#L95) 95–96 · [Verification](Verification.lingua#L7) 7–8 | 4 | Compare the bundled selection, both isolated installations and desktop. Check all eight requirement mappings, journey dependencies, failure counts, provenance and retained evidence. |
| [Performance](Performance.lingua#L6) 6–9 | 4 | Complete the same-build comparisons below with raw samples, counters and failures preserved. |
| **Total** | **55** | |

## Performance evidence still needed

On [run 50829897649](https://github.com/lince-social/lince/actions/runs/50829897649), all four cold and warm authoring comparisons and both 256-lamp room comparisons passed. The run still failed the common suite selection for `ailuros_swap_polarity`. Both meter reports requested a repeat after five series. CPU spread exceeded 10%. Keep `gpu/meter-{audit,off}-pairs-08-report.json` and the earlier attempts.

- Repeat the meter and room comparisons against [baseline 50683223908](https://github.com/lince-social/lince/actions/runs/50683223908) with instrumentation on and off. Record identical CPU settings for both versions and investigate frequency and thermal variation. Check every voltage and the per-run p95 below 100 ms over 100 changes.
- Complete the paired warm and mixed Workspace runs against [baseline 50732147311](https://github.com/lince-social/lince/actions/runs/50732147311) in both modes. Use five alternating pairs, 25 rounds per visit and 256 observed lamps in mixed. Require at least 99% callbacks on time, median Stage CPU at most 1 ms, press p95 at most 33 ms, zero continuous wake sources at rest and mixed/warm elapsed ratio at most 1.25. Keep each failed or noisy series.
- Recheck authoring, reference tools, packaged binary identities and painted screenshots on the final revision. Keep each `[/]` until every applicable claim passes on that run. Reconcile **all 365** against [Verification](Verification.lingua#L61), reopen regressions and name the proving Actions run in any validation commit. The 36 human or hardware checks in [Trials](Trials.lingua) remain separate.
