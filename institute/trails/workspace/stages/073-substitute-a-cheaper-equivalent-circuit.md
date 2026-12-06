# Stage 073 — Substitute a cheaper equivalent circuit

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-073` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Handoff

Lamp equivalent derives B44’s output Thévenin voltage and resistance from native solves at the two endpoints of a resistive load sweep. Both descriptions export the same LAMP+/LAMP− voltage, current and delivered power. Three held-out loads/times and independent closed-form circuit results qualify the equivalent before use. Validity requires the pinned source, 5 V, conducting gate and return, 50–400 Ω and sampled 20–100 ms. A changed load, revision, phase, return or supply outside that envelope refuses substitution. Comparing 150 Ω evaluates the reduced ports and the full switched RC setup independently. The panel reports voltage error, resistance and evaluations.

The native case and same_ports_load_the_source_and_refuse_transients cover acceptance and refusal. The equivalent applies only to external settled ports. Timing inside the RC, internal voltages and arbitrary transients require the detailed model. Local measurements and execution were deferred.
