# Stage 117 handoff note (agent, 2026-12-05)

These notes go with `117-probe-a-simulated-signal-on-a-scope.lingua`, which agents do not edit. The stage has **not passed**. Following the swarm's rules, the code was written without being compiled or run. CI on the `stage-117` branch compiles it, runs clippy and runs the tests of the changed crates. Nothing has been measured, and the showcase case has not been run.

Branch `stage-117` starts at `origin/stage-071` (provider 071, the native network solver) with `origin/main` merged in. Time and stepping come from stage 044a's kernel (`crates/kernel`, `crates/wire/src/stepping.rs`). The stage adds no clock and no solver of its own.

## What was built

| Item | Where | What |
| --- | --- | --- |
| DEB.4, EWB.T01 | `crates/network-instruments/src/probe.rs` | A `Probe` measures a differential voltage (`plus` relative to `minus`) or the current through an element (positive from a to b). Its loading is declared as `Loading::Ideal` (a numerical observer that adds nothing) or `Loading::Input { ohms, element }` (a voltmeter whose input resistance enters the circuit as the resistor `element` between its tips). `Probe::read` takes the group's accepted solver state, so there is no second sampling path. A probe whose net or element is outside its group is refused, so is a meter whose tips are the same net or whose resistance is not positive and finite, and so is a loading id that is already taken |
| DEB.4, M6.R3 | `crates/network-solver/src/topology.rs` (new file, plus one `mod topology;` line in `lib.rs`) | `Group::insert` and `Group::remove` are explicit accepted topology edits at the current time behind the revision fence. Time, capacitor voltages and inductor currents carry over, the algebraic state is solved again, and a failed edit leaves the old revision intact. `Group::from_state` builds a group from a checkpoint of any topology. The file also adds `State::elements`, `Group::elements`, `reference` and `has_node` |
| EWB.T02 | `crates/network-instruments/src/capture.rs` | A bounded capture against simulation time. While **armed** it samples every `period_ns` into a ring of `pre` samples and waits at most `window_ns` before `TimedOut`. Triggers are an **edge** (rising or falling) or a **level** (at or above, at or below). After the trigger sample it takes `post` samples at the trigger time plus whole periods, then it is `Done`. An edge on a voltage measured against the group's reference is located by the solver's own threshold crossing (`Group::advance` with a `Threshold`), to the nanosecond. Other channels and levels are detected on the samples. A capture holds at most `MAX_VALUES` (2^20) samples × channels. **Cursors:** `cursor(offset)` snaps to the nearest sample relative to the trigger. `readout(a, b)` gives both samples, Δt and ΔV per channel. Values are never interpolated |
| M5.R3, M5.R6 | `crates/network-instruments/src/bench.rs` | A `Bench` holds one solver group, its probes and at most one capture, and implements `Stepping`, so the one `Master` advances it. Its time is the group's. `next_due` is the next sample while a capture records, otherwise `None`: with nothing captured, nothing wakes. Each probe is an output port carrying its reading. A snapshot holds the solver checkpoint, the probes and the capture. Restoring one taken before a meter was attached takes the meter's loading out again. `Bench::from_snapshot` reads a bench that the master owns |
| Showcase | `crates/interface/src/driver/scope.rs`, one button in `driver/panel.rs` | The Laboratory's **"Scope bench"** button (see below) |

## Completion checks (written, not run)

Tests are in `crates/network-instruments/tests/scope.rs`, on stage 071's fixtures, with analytic references:

| Check | Test | Expected |
| --- | --- | --- |
| Attaching a probe changes the circuit only by its declared loading, and readings come from solver state | `an_ideal_probe_leaves_the_divider_as_it_is_and_a_meter_changes_it_only_by_its_loading` | **Ideal probe:** the group's whole `State` is unchanged and the reading equals `Group::volts`, 2.5 V ± 1e−10. **10 kΩ meter:** the group's `State` equals one built directly with the 10 kΩ resistor added, and it reads 50/21 = 2.380952 V. The ideal probe now reads the loaded node too. The loading difference is −0.119048 V. Detaching the meter restores the original elements and 2.5 V |
| Measure the divider with both probe models, trigger on the RC edge, and compare voltage, loading difference and elapsed time with references at two display rates | `completion_check_divider_and_rc_edge_with_both_probes_at_two_display_rates` | The master is driven frame by frame at 60 Hz and 144 Hz (1 ms of simulation per second: 16 667 ns and 6 945 ns frames). **Divider:** 2.5 V and 50/21 V. **RC rising edge through 2.5 V:** 693 147 ns ideal and 725 916 ns through the meter (each ± 300 ns), elapsed difference 32 769 ns ± 500. **Capture:** 8 + 1 + 40 samples on the grid. Each sample is within 0.5 mV of the analytic curve and the trigger sample is 2.5 V ± 1e−4. **Cursors:** Δt = 1 ms exactly and ΔV within 1 mV of the analytic rise. The two rates agree within 200 ns on the trigger. Nothing is due once the captures are done |
| Edge on a current (detected on the samples) | `an_edge_on_a_current_is_seen_on_the_samples` | Falling 2.5 mA in the resistor: trigger at 700 000 ns, samples at 600–800 µs |
| No wake-ups, bounds | `nothing_wakes_while_nothing_is_captured_and_a_capture_is_bounded` | **No capture:** 0 wake-ups in 60 s. **Level never reached:** exactly 11 wake-ups in its 1 ms window, then `TimedOut` with a ring of 4. Refused: a probe that is recording cannot be detached, and a setup that is too large, has a zero period or names an unknown probe is rejected |
| Restore | `a_restored_bench_replays_its_capture_and_takes_a_later_meter_out` | Replaying from a mid-capture snapshot gives the same state hash and capture. Restoring a snapshot taken before a meter was attached gives back the RC's own elements |
| A meter attached mid-run | `a_meter_attached_while_charging_keeps_the_capacitor_voltage` | The capacitor voltage is unchanged by attaching, then follows the loaded Thévenin curve |

```sh
cargo test --locked -p lince-network-instruments
cargo test --locked -p lince-network-solver
cargo test --locked -p lince-interface --lib driver::scope
ngspice -n -b institute/fixtures/workspace/stage117/loaded-divider.cir
ngspice -n -b institute/fixtures/workspace/stage117/loaded-rc.cir
```

The two ngspice decks are independent references for the loaded divider and the loaded RC edge. ngspice was not available to run.

## Laboratory showcase

The Laboratory panel has a button **"Scope bench"** beside "Events bench". It runs stage 071's divider and RC as four benches in one `Master`, driven frame by frame at 60 Hz and then at 144 Hz, and compares both runs with the references.

- **Status line:** `Scope bench: 2.500 V ideal, 2.381 V through the meter; edge at 0.693 ms, 0.726 ms loaded; the same at 60 Hz and 144 Hz`
- **Panel lines:**
  - the divider through both probes, with the loading (−0.119 V)
  - both trigger times with their references
  - the capture's setup
  - Cursor A on the trigger (`0.693 ms · 2.500 V`) and Cursor B 1 ms later (`1.693 ms · 4.080 V`)
  - `Δt 1.000 ms · ΔV 1.580 V`
  - the verdict for the two display rates
  - the ideal probe's 49 samples

**Replay:** `crates/interface/cases/workspace-117-scope-bench.case` (tag `workspace`, registered in `BUNDLED`). **Not run.**

## Remaining limits

- **No canvas Sand yet.** As with 044a's events bench, the instruments appear as panel lines rather than a scope Sand with a plotted trace and draggable cursors. The cursor positions are fixed in the showcase (the trigger and 1 ms after it). A scope component belongs with the authoring-to-netlist mapping and desktop controls that 071 also left to their providers.
- **Edge location needs a single-ended voltage.** The solver's threshold works on one node against the group's reference. Edges on differential voltages and currents are detected at sample resolution.
- **Window boundary.** An armed capture stops at the last sample inside its window. An edge between that sample and the end of the window is not looked for.
- **One loading model.** Only the voltmeter's input resistance is modelled. A current shunt and an active resistance test are not built. Each probe watches one group, so isolated groups need a bench each.
- **Not measured.** Display-decimation extrema, the requested-versus-achieved rate readout, the simulated-time/wall-time ratio and the architecture budgets at ×10 and ×100 have not been measured.
- **Completion boxes.** The completion boxes and the handoff line on the card are for the owner to fill in.
