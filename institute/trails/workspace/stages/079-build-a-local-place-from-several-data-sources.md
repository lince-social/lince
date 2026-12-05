# Stage 079 — Build a local place from several data sources

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-079` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Codex handoff

**Compose a local place** reads one supplied local-metre JSON recipe with a named frame. Each of terrain, footprints, heights and appearance declares a revision, capture date and credit. The terrain uses an origin, XY spacing, dimensions and row-major nullable elevations. Buildings have stable IDs and counterclockwise polygons, wall/roof heights and optional RGB colours. The operator triangulates terrain, extrudes walls and builds flat or convex pyramid roofs. Missing terrain/height remains an explicit gap. Inspect a feature, preview the content revision and accept to a fresh glTF that the ordinary loader can reopen. Source ranges and lineage are embedded in extras. Input reconciliation here assumes the sources already share their declared local frame. No local build/test ran.
Replay input: `crates/interface/fixtures/local-place-079.json`. The home has 2.6 m eaves and a 3.8 m ridge, the unmeasured footprint stays unknown, and the eastern terrain cells have no survey coverage.
