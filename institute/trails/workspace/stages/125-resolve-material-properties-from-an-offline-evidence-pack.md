# Stage 125 — Resolve material properties from an offline evidence pack

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-125` branch cut from origin/main.

## Implementation handoff

The specimen crate imports a bounded versioned JSON pack offline, preserves candidate identity, method, rights, conditions and revision, converts supported density and conduction quantities to SI, and validates oriented elastic stiffness with the existing Kelvin tensor implementation. Resolution identifies unknown, inapplicable, conflicting and usable evidence. Explicit selection checks the pack revision and copies the selected evidence and conditions. The `material_pack` example reads a local pack; the `material_pack` test covers the synthetic control, independent evidence, stale selection and invalid units. Native panel, source-specific ingestion workers, Debye and heat-capacity derivations and uncertainty-aware conflict ranking remain outside this slice.

The native Laboratory Material evidence inspector reads the offline pack and presents each candidate’s source, units, conditions and method. Change temperature to check eligibility or choose a supported candidate explicitly. The native case workspace-125-materials exercises the conflict, choice and out-of-domain paths. The panel selection belongs to the open panel.
