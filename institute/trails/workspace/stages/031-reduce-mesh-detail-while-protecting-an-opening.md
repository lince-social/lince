# Stage 031 — Reduce mesh detail while protecting an opening

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-031` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Codex handoff

**Bake protected mesh detail** reads the full-detail geometry of a supplied glTF/GLB. Preview a target face fraction, a dimensional tolerance in metres and optional mesh/vertex mount IDs. Original open boundaries, duplicate-position attribute seams and the specified mount vertices are locked. The report samples both surfaces and adds the covering radius and numerical margin. Baking requires the same preview hash and creates a new native-loadable glTF with source face/vertex correspondence. Cancel invalidates the review; reopen reads the original editable model. Material colour is baked to vertices. Textures and animation are outside this export subset. No local build or test ran.
