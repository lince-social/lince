# Stage 045 — Wire a functional sensor to a lamp

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-045` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Codex implementation handoff

Place Sensor and lamp in the store. Toggle its typed connection, trigger or clear the sensor, and compare the driven lumen output, constant housing and isotropic illuminance at one metre. The placement preserves its authored connection and flux parameters. Place **Lamp housing** twice alongside the controller. Leave one on its constant setting and bind the second to the controller’s source placement ID. A blank ID selects the only controller in that workspace. Trigger and clear the sensor and inspect the two visible lenses and their lumen readouts. Moving or reopening a housing retains its source ID or fixed value. A removed source reports unavailable. Signal updates follow input events. The native housing uses a two-dimensional lens; a photometric 3D renderer and a measured idle minute remain open.
