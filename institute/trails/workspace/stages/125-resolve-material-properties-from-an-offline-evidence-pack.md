# Stage 125 — Resolve material properties from an offline evidence pack

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-125` branch cut from origin/main.

## Implementation handoff

The specimen crate imports a bounded versioned JSON pack offline, preserves candidate identity, method, rights, conditions and revision, converts supported density and conduction quantities to SI, and validates oriented elastic stiffness with the existing Kelvin tensor implementation. Resolution identifies unknown, inapplicable, conflicting and usable evidence. Explicit selection checks the pack revision and copies the selected evidence and conditions. The `material_pack` example reads a local pack; the `material_pack` test covers the synthetic control, independent evidence, stale selection and invalid units. Native panel, source-specific ingestion workers, Debye and heat-capacity derivations and uncertainty-aware conflict ranking remain outside this slice.

The native Laboratory Material evidence inspector reads the offline pack and presents each candidate’s source, units, conditions and method. Change temperature to check eligibility or choose a supported candidate explicitly. The native case workspace-125-materials exercises the conflict, choice and out-of-domain paths. The panel selection belongs to the open panel.

The inspector accepts pasted offline pack or saved-decision JSON through a sealed-input, confined M8 importer. A licensed-source example transcribes the nominal silicon density, 2.330 g/cm³, from NIST’s X-ray attenuation table. The source does not declare thermodynamic conditions, so its value is inspectable and ineligible for a conditioned material law. [NIST Table 1](https://physics.nist.gov/PhysRefData/XrayMassCoef/tab1.html) · [NIST terms](https://www.nist.gov/copyrights-disclaimers).

Save evidence decision writes a new private JSON file containing the complete pack, source revision, candidate, temperature and pressure. Reopen last decision revalidates the archived choice, or paste a saved file’s JSON in a later session. An import refusal preserves the current pack. Source-specific raw PubChem and Materials Project connectors remain open.
