# Stage 189 — Use an HDL-defined digital part

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-189` branch from origin/main.

## Method selection

**structural-hdl/1**. Admit a structural gate netlist with mapped scalar pins, four-state logic, combinational gates and rising-edge D flip-flops. External events enter on the M5 integer timestamp and microstep axis.

Independent reference. Independent AND truth table 00→0,01→0,10→0,11→1. A DFF retains Q until a rising clock samples D. Opposing known drivers resolve to X.

Admission and acceptance. ≤64 nets, ≤64 cells, ≤4096 timestamped changes, bounded causal depth. Refuse combinational feedback and unrecognised constructs.

## Handoff

The mixed-signal HDL module resolves named terminals with M5-stamped batches. Supported instructions are and, or, xor, not, buf and positive-edge dff. A line @ns pin value [driver] drives a mapped scalar terminal. Data and clock changes at one timestamp settle together. Simultaneously sampled registers publish at the next M5 microstep. Uninitialized registers and opposing drivers resolve to X, released drivers contribute Z. Only a known low-to-high clock samples data. Source is limited to 64 KiB, 64 microsteps per time and 4096 retained transitions or processed deliveries. Evaluation polls cancellation at each source line and timestamp batch.

The laboratory's “Evaluate netlist” checks the independent four-row AND table and the sampled value held after the clock edge before running the edited source. “Exercise contention” demonstrates high, conflicting and released drives. Enter a behavioral construct or an inverter feeding its own input to replay the refusal. The desktop case is workspace-189-hdl_part. Remote CI and desktop evidence remain pending.
