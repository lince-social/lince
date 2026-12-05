# Stage 044a — handoff note (agent, 2026-12-05)

Notes beside `044a-order-events-and-time-once.lingua`, which agents do not edit. The stage is
**not passed**. The code was written without compiling or running it, as the swarm's rules
require. CI on the `stage-044a` branch compiles it, runs clippy and runs the tests. Nothing here
has been measured, and the showcase case has not been run.

## What was built

| Item | Where | What |
| --- | --- | --- |
| M5.R1, D03.7, EVT.T01 | `crates/wire/src/stepping.rs` | Time is a `u64` count of nanoseconds. `Stamp` orders events by (time, microstep, source id). `Clock` is integer ticks at a declared rate. `DYNAMICS` is the Dynamics tick, exactly `k × TICK_NS` |
| M5.R2, EVT.T01 | `crates/kernel/src/activity.rs` (`connect`, `zero_delay_loop`), `master.rs` (`connect`) | A connection with no delay is refused if it closes a loop with no delay. The check runs Tarjan's strongly connected components over ports, using connections and each node's feedthrough. The refusal names the loop, for example `A zero-delay loop: Counter.value → Counter.count → Counter.value`. A cap on microsteps per instant (`Budget::per_instant`) is kept only as a guard |
| M5.R3, EVT.T03 | `crates/kernel/src/agenda.rs` | Pending events and armed timers share one binary heap ordered by stamp, then by creation order. Stale timer entries are dropped from the head. With nothing due, `next_due` is `None` and nothing wakes. This uses a heap, which M5.R3 allows, instead of the wheel EVT.T03 names: the Architecture item takes precedence (see the Events package's own rule) |
| M5.R4, DOA.1, EVT.T02 | `crates/kernel/src/form.rs`, `author.rs`, `devices.rs`, `units.rs` | One typed form: an arena of operations, state slots, timers and reactions. `check` is the only unit, type, frame and causality checker; `Checked::evaluate` is the only evaluator. Two authoring paths use it, a bounded expression (`expression`) and a control map (`control_map`), and so do the Timer and Counter device templates. No user language is added |
| M5.R5 | `activity.rs`, `trace.rs` | State lives in arrays per activity (slots, port values, timer generations). The causal trace is a fixed-size ring of id, stamp, node, what happened and its cause. It records whether it has wrapped and how many entries it lost |
| M5.R6, EVT.T04 | `crates/wire/src/stepping.rs` (`Stepping`), `crates/kernel/src/master.rs`, `crates/dynamics/src/stepping.rs` | The stepping interface: ports with units and causality, feedthrough, `advance_to`, `get_state`, `set_state`, `state_hash`, `next_due`. Both an activity and a Dynamics world (`DynamicsDomain`) implement it. One `Master` advances every domain between communication points and carries changed values along wires. It also provides Run, Pause, Step and Reset per domain and snapshots |
| M5.R7, M5.R8 | `crates/dynamics/src/stepping.rs` | A Dynamics snapshot is the world's `(tick, command)` log plus the commands still queued. `set_state` replays the log through `thread::replay`. `Master::snapshots` and `restore` provide the periodic snapshots |
| D07.6 | `crates/kernel/src/sensor.rs`, `devices.rs` | Sensor timing: analytic time of entry, the Dynamics tick, and the coverage rule speed × period < depth. Devices compile onto the kernel |

### The Dynamics thread

The Dynamics thread is unchanged. `crates/dynamics/src/thread.rs` and `world.rs` were not edited:
the thread keeps its 120 Hz step and still parks at rest. The adaptation is a separate module,
`stepping.rs`, beside the thread, plus one line in `lib.rs` that declares it and one that
re-exports it. `DynamicsDomain` steps a world only while it moves or a command is waiting, as the
thread does. At rest it is not due.

### What "the same time" means

This is in the module documentation of `crates/kernel/src/activity.rs`:

- **Timers.** A timer fires at `(t, 0, owner)`.
- **Outputs.** An output emitted at `(t, µ)` arrives at `(t, µ+1, emitter)` over a connection with
  no delay, or at `(t+d, 0, emitter)` over one with delay `d`.
- **Inputs.** An input from outside takes `(t, 0, 0)`, or the microstep after the last one already
  handled at `t`.

## B51 proofs (unit tests, written but not run)

| Proof | Test |
| --- | --- |
| One order on every run | `crates/kernel/tests/b51.rs::two_timers_due_at_one_instant_fire_in_one_order_on_every_run` (20 runs, timers added in alternating order); `activity.rs::two_timers_at_one_instant_fire_in_the_order_of_their_sources` |
| The loop refused by name | `b51.rs::a_loop_with_no_delay_is_refused_when_connected_with_the_loop_named`; `activity.rs::a_loop_with_no_delay_is_refused_by_name_and_one_with_a_delay_is_not` |
| No wake-ups | `b51.rs::a_thousand_timers_armed_far_ahead_and_a_resting_world_make_no_wake_ups_for_a_minute`; `master.rs::a_thousand_timers_armed_far_ahead_make_no_wake_ups_for_a_minute`. These count the master's communication points, which are the wake-ups a driver that sleeps until `next_due` would make |
| Equal hash after restore | `crates/dynamics/tests/stepping.rs::a_world_restored_to_a_snapshot_and_stepped_again_reaches_the_recorded_hash`; `b51.rs::a_dynamics_world_restored_…` (through the master) |
| One checker | `b51.rs::an_expression_with_mismatched_units_is_refused_by_one_checker_from_two_editors`; `author.rs::mismatched_units_are_refused_by_the_one_checker_from_two_editors`; `devices.rs` (a Timer set in metres is refused by the same checker) |
| One master | `b51.rs::one_master_advances_a_dynamics_world_beside_an_activity`: a Timer's pulse wakes a Dynamics world |

## Laboratory showcase

The panel's controls are in the Laboratory panel (`crates/interface/src/driver/panel.rs`, with the
logic in `driver/events.rs`):

1. **"Events bench"** runs two Timers set to 1 s and one Counter. The bench runs twice, with the
   Timers added in opposite orders.
   - **Status line:** `Events bench: Counter 2, the same order on both runs`.
   - **Panel lines:** these form the trace strip, for example
     `1.000000000 s · µ0 · Timer A: timer fired` … `1.000000000 s · µ1 · Counter: count ← 1 from Timer B`.
2. **"Wire the counter to itself"** shows this status line:
   `Refused: A zero-delay loop: Counter.value → Counter.count → Counter.value`.

**Replay:** `crates/interface/cases/workspace-044a-events-bench.case` (tag `workspace`, registered in
`BUNDLED`), through `cargo xtask workspace showcase <new-directory>`. **Not run.**

## Remaining limits

- **Timer and Counter are not canvas Sands yet.** The card's showcase places them as Sands on a
  bench. Here they appear as the panel's lines, because adding new Sand kinds to the canvas without
  compiling was out of reach for this stage. Stage 045 (the first functional device) is the natural
  place to give device templates their own Sand.
- **Dynamics snapshots replay from the start.** Restoring one takes time proportional to the
  world's history. A native capture of the engine's state is left to a later stage. Batches and
  the events the world sends to the Stage and Content are not carried by `DynamicsDomain`.
- **Domain clocks.** A domain whose clock is ahead of the master's when it is added (for example a
  world that came to rest on its own) gets an offset of 0.
- **Not measured.** Nothing is measured, and bit-identical results across machines are not claimed
  (M5.R7).
- **Case may need adjusting.** The case checks trace lines inside the panel's scrolling area. If a
  line falls outside the output, the case needs a scroll step.
- **Completion boxes.** The completion boxes and the handoff line on the card are the owner's to
  fill in the `.lingua`.
