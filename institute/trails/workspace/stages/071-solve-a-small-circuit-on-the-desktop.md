# Stage 071 handoff

Branch `stage-071` starts at `d097ebb66`. Its dependency-free workspace member `lince-network-solver` owns the electrical row of M6 and B54. Source IDs name nodes and elements. Every connected group has its own reference, authority, revision, initial conditions and accepted state. Voltage is relative to the group's reference and positive current goes from terminal A to B.

`Group::advance_to(u64)`, `get_state` and `set_state` are the standalone boundary for 044a. At the inspected 044a revision, wire exposes nanoseconds but has no domain stepping trait. A master can stop at each input breakpoint, apply a same-kind component edit and resume. The lower-level `advance` accepts a revision fence, cancellation callback and optional voltage threshold. It can return early at an integer-nanosecond crossing. A sleeping group needs no scheduled work until a parameter event.

The core implements MNA with partial-pivot LU, dense through 64 unknowns and sparse with cached symbolic fill and ordering above 64. The bounded admission limits are 512 unknowns and 4096 elements per group. Nonlinear stages use junction-limited Newton with source and conductance continuation. The L-stable second-order SDIRK integrator controls error using step doubling. The implemented models are ideal independent voltage/current sources, resistance, capacitance, inductance, a Shockley diode and a switch with finite on/off resistance. The caller supplies switch changes at its breakpoint times. Threshold detection bisects a bracketed crossing. It requires a step that resolves the signal's excursions. Initial conditions that form dependent ideal constraints produce a singular-system error.

## Merger replay

Run these from the workspace root in CI. The Rust cases use analytic references and check errors, cancellation, revision rejection, deterministic replay, isolated groups, a sparse ladder, parameter projection, RL switching and diode response.

```sh
cargo test --locked -p lince-network-solver
cargo test --locked --release -p lince-network-solver b54_resources -- --ignored --nocapture --test-threads=1
ngspice -n -b institute/fixtures/workspace/stage071/divider.cir
ngspice -n -b institute/fixtures/workspace/stage071/rc.cir
```

| Fixture | Expected |
| --- | --- |
| Unloaded divider, 5 V and two 1 kΩ arms | 2.5 V output and −2.5 mA into the supply. Native tolerances are 1e−10 V and 1e−12 A. Opening the lower arm gives 5 V and zero current. |
| Unloaded RC, 5 V, 1 kΩ, 1 µF, initially 0 V | 3.160603 V at 1 ms and 4.966310 V at 5 ms, within 0.5 mV. The rising 2.5 V threshold occurs at 693147 ns within 200 ns. |
| Restore after editing the resistor | The saved checkpoint and replay fingerprints match and the repeated advance produces the same full state. |
| Settled divider | Advancing 60 simulated seconds accepts zero integration steps. |
| Linux release resource replay | Prints unknown count, retained heap payload, thread CPU nanoseconds per simulated millisecond and mean parameter-edit latency for the RC group. |

Implementation and native evidence source live in `crates/network-solver`. The two independent reference decks live in `institute/fixtures/workspace/stage071`. Static formatting, manifest and diff checks were performed. Numerical runs, external reference comparison and resource measurements await CI under the requested no-build workflow. The ngspice executable was unavailable in the builder environment. Shared worker admission, desktop controls, authoring-to-netlist mapping, 044a trait binding and non-electrical rows require their provider stages.
