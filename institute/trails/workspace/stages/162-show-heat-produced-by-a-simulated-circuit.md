# Stage 162 handoff note (agent, 2026-12-06)

These notes go with `162-show-heat-produced-by-a-simulated-circuit.lingua`, which agents do not edit. **Claude coded this stage at the owner's request.** It had been reserved for Codex. The stage has **not passed**. Following the swarm's rules, the code was written without being compiled or run. CI on the `stage-162` branch compiles it, runs clippy and runs the tests of the changed crates. Nothing has been measured, and the showcase case has not been run.

Branch `stage-162` was cut from `origin/main` with `origin/stage-075` (Codex's adaptive circuit policy, not yet on main) merged in. Stage 148's lumped thermal model and the circuit stages 071, 117–120 were already on main. When the 075 merge conflicted in `driver/panel.rs`, both sides were kept, and 075's "Simulation cost" button moved to the mechanism line so the benches' line stays inside 616 px.

## Selected method, reference and limits

The card marks this study deferred until one method is selected and its reference and limits are pinned. This is that selection, published in code as `lince_network_solver::electrothermal::METHOD`.

| Item | Selection |
| --- | --- |
| Method | **`electrothermal-joule-rc/1`**. One-way mapping of electrical losses to heat. The bounded B44 device's switch, lamp and timer-resistor losses feed the one-section thermal RC ladder of stage 148 (a capacity to ambient through one film resistance). Circuit and ladder are **one M6 group**, solved by the same Newton and SDIRK2 step |
| Device (B44 subset) | A 12 V supply and a switch (0.05 Ω on, 1 GΩ off). A constant-resistance lamp load (24 Ω, changed to 12 Ω). An RC timer (10 kΩ, 100 µF). Device film 4 K/W to ambient, capacity 5 J/K, Bi 0.02, ambient and start 293.15 K, rated limit 398.15 K. All values are authored in code (`Device::default`). Nothing is downloaded |
| Covered inputs | Supply 0–48 V; lamp 1 Ω–10 kΩ; film 0.1–100 K/W; capacity 0.1–1000 J/K; any positive switch and timer values |
| Conditions | Bi < 0.1 (stage 148's lumped validity; Bi 0.2 is refused). The device stays below its rated limit (past it the run stops, incomplete). The electrical and thermal time constants are neither equal nor 2:1 (the reference refuses those) |
| Independent reference | `Reduction`: the exact piecewise-exponential solution of the same linear device between events. It never calls the solver. The timer voltage is `c + d·E`, the heat is `a0 + a1·E + a2·E²` and the excess is `Σ p_k·E^k + (θ0 − Σ p_k)·exp(−s/τth)`, with `E = exp(−s/τe)`. This is D15a.5's exact exponential integration. Its state maps go both ways (the timer capacitor's and the capacity's storage), and its error estimate is the measured largest temperature difference |
| Error bounds | Every frame's temperature is within 0.01 K + 0.1 % of the excess. The electrical, thermal and total balances each hold within 0.2 % of the electrical energy in + 1 mJ. The mapped heat is within 0.2 % of the reference heat + 1 mJ |
| Resource bounds | One group of at most 16 unknowns (the device has 9). At most 4096 frames and 200 000 solver steps a run. A checkpoint under 2 KiB |
| Unsupported, said in the card | Temperature feedback into the circuit (stage 163). Radiation from an authored glow. Multi-section ladders checked against a reference. A reduced 075 timer backend, which carries no element losses |

## What was built

| Item | Where | What |
| --- | --- | --- |
| A heat element in M6 | `crates/network-solver/src/lib.rs`, `step.rs` | `Model::Heat { source }`: a through source equal to the instantaneous loss of a resistor, switch or diode of the same group, delivered from a to b. `groups()` links a heat element with its source, so both land in one group. A source that is not lossy is `InvalidModel`, and an unknown one is `UnknownPort`. A ladder on a datum of its own puts two references in one group (`MultipleReferences`). Newton stamps the loss linearised about the source's voltage (`Model::loss` gives the loss and its slope) and counts as converged only once that voltage holds. The sparse plan gets the coupling entries. `amps()` reads the heat flow. A heat element cannot be retargeted by `edit`, and its source cannot be removed while it stays. The checkpoint fingerprint has a tag for it, and so does `network-instruments`' `model_words` |
| The study | `crates/network-solver/src/electrothermal.rs` | `Device` with `Ids`, `elements`, `group`. `run(device, protocol, quota, cancel)` advances the group in frames, applies `Event::Load` and `Event::Switch` at frame starts, and keeps the reference beside it. It integrates supply power, mapped heat and ambient heat by the trapezoid rule over frames, and keeps samples at the start, at each event (before and after) and at each whole second. The `Balance` records the stored electrical and thermal energy, taken exactly from the group's storage at the end. A cancellation, an exhausted step quota or the rated limit returns `Stop` with balanced partial evidence. An off-grid event, a load outside the envelope, too many frames or unknowns, or Bi ≥ 0.1 is refused before anything runs. `Glow` is the authored illumination on its own setting: it gives light only, adds 0 W and refuses `bind_radiation` |
| Domain table (075a) | `crates/network-solver/src/domains/mod.rs` | A second Thermal model, "Heat from circuit losses", with its validity, its D15a.5 reduction and a "Heated lamp" exhibit read against the reference. `tests/domains.rs` now expects two Thermal models |
| Showcase | `crates/interface/src/driver/circuit_heat.rs`, a line of its own at the end of the Laboratory's shelf in `driver/panel.rs` | The **"Circuit heat"** button (see below) |

## Completion checks (written, not run)

`crates/network-solver/src/electrothermal/tests.rs`:

| Card check | Test | Expected |
| --- | --- | --- |
| Change load on the bounded B44 device; mapped heat against the electrical and thermal balances | `a_load_step_matches_the_reference_and_balances` | 24 Ω for 20 s, then 12 Ω to 40 s, in 2000 frames of 20 ms. No stop. Every frame is within the temperature bound. All three balances and the mapped heat hold. Heat roughly doubles at the step (ratio 2 ± 0.01) and matches the reference within 0.1 %. The temperature is continuous through the step, is more than 10 K higher at 40 s and stays below the limit. 9 unknowns, checkpoint under 2 KiB |
| The same, time-step sensitivity | `the_frame_does_not_change_the_answer_beyond_the_bound` | 10, 20 and 40 ms frames each stay within the bound and balance. Their 4 s temperatures differ by under 0.01 K |
| The same, switch | `opening_the_switch_leaves_only_the_timer_discharge` | Opening at 3 s: the reference and the balances hold, heat falls under 10 mW and the device keeps losing heat |
| A decorative glow has only its authored effects | `a_glow_has_only_its_authored_light` | Runs with the glow on and off are equal. Its light is 800 lm or 0 lm, its heat is 0 W, and radiation binding is refused |
| One group; energy in = stored + lost | `the_circuit_and_its_ladder_are_one_group`, `a_heat_element_needs_a_lossy_source_in_its_group`, `a_diode_maps_its_forward_loss` | One group of 9 unknowns, and the lamp's heat equals v²/R at the first instant. The refusals above, and a refused remove or retarget leaves the state unchanged. A diode's heat is v·i, and its excess on 50 K/W is 50·v·i at DC |
| Publish and replay cancellation, quota and affected behaviour | `cancellation_and_quota_keep_honest_partial_evidence`, `outside_the_envelope_is_refused_or_stopped`, `a_replay_is_identical`, `another_occurrence_is_untouched` | A cancel after 40 checks stops early, at the reached time, with balanced evidence. So does a 30-step quota. 100 frames or 4 unknowns are refused (`ResourceLimit`). A 100 K/W, 0.1 J/K device stops `OutOfRange`. Bi 0.2 and equal time constants are refused (`IncompatibleState`). Off-grid events and a 0.1 Ω load are refused (`InvalidModel`). Two runs are equal. A second occurrence (base 100, its own reference) is bit-identical to running it alone after the first one's load changes |
| D15a.5 state maps | `the_reduction_maps_state_both_ways`, `the_domain_exhibit_holds_at_several_times` | Group to reduction to group keeps the timer voltage and excess to 1e-12. Heat agrees to 1e-9 relative. The reduction's own supply energy equals timer change plus heat. The exhibit holds at 0, 0.5, 5 and 30 s |

```sh
cargo test --locked -p lince-network-solver
cargo test --locked -p lince-network-instruments
cargo test --locked -p lince-interface --lib driver::circuit_heat
```

## Laboratory showcase

The Laboratory panel's **"Circuit heat"** button sits on its own line at the end of the shelf. The status comes first: `Circuit heat: 24 Ω to 12 Ω at 20 s, … K at 40 s (reference … K); one group; balances within the bound; the glow adds no heat; replayed`. The lines below it show:

- the method and its reference
- the group's size and work
- temperature and heat against the reference at 20 s and 40 s
- the electrical and thermal balances and the heat against the reference
- the largest temperature error and its bound
- the glow
- the cancelled run, the quota-stopped run, the rated-limit stop and the Bi refusal
- the replay fingerprint
- the unsupported list, the error bounds and the resource bounds

**Replay:** `crates/interface/cases/workspace-162-circuit-heat.case` (tag `workspace`, registered in `BUNDLED`). **Not run.**

## Remaining limits

- **One-way only.** Temperature does not change the circuit. Feedback, its synchronisation and rollback belong to stage 163.
- **One section.** The ladder is the single-section lumped model of stage 148. `Model::Heat` works on any ladder, but only one section has a reference.
- **Balance quadrature.** Energy in and heat lost are trapezoid sums over the frames, so their error scales with the square of the frame. The stored energies are exact.
- **Shared datum.** The group's reference node is both the electrical ground and the thermal datum (ambient). Nothing flows between the domains through it, but the solver does not tag nets by domain.
- **Not measured.** No wall-time, frame or mixed-load measurement has been made. The bench runs in the Laboratory's thread, like the other circuit benches.
- **075.** The adaptive policy's reduced timer cannot supply losses. This study builds its own detailed group and does not consult the 075 policy.
