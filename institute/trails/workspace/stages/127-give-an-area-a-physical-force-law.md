# Stage 127 — Give an Area a physical force law

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-127` branch cut from origin/main.

## Implementation handoff

The ordinary SetArea command accepts a uniform in-plane acceleration with an explicit metre calibration. Its force axes follow the Area frame. The dynamics step applies the field to eligible shape members, observes shields and paused rules, wakes on edits, and includes the acceleration in the existing watch readout. Existing Areas default to no field.

The dynamics integration replay physical_field_rotates_scales_and_wakes_selected_members_only checks the selected row, acceleration and two trajectories. Run the existing areas suite alongside it in CI. The supported law is additive acceleration. Local compilation and replay were deferred.
