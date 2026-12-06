# Workspace development: analysis and proposal

Agent notes beside `Workspace-Development.lingua`, written 2026-12-03. This file proposes. It changes no Record and no code. Where it disagrees with a Record, the Record stands until you change it.

**Status in the revised plan.** The Records beside this file were revised from it on 2026-12-03. Its proposals now live in `Workspace-Architecture.lingua`, in each contract’s *Engine and selected design* section, in ten new packages and in fourteen lettered stages. Read this file as the reasoning and evidence behind them. The sentence above describes the file on the day it was written.

**What was read.** All 310 Records under `institute/trails/workspace/` (5 top-level, 87 feature packages, 28 contracts, 190 stage cards; about 2 MB) and the code that stages 1–5 and the new interface core left in `crates/`. I read the top-level Records, three contracts in full (baseline, durable model, circuits) and the architecture sections of fifteen more. Every Record was also read in full by one of eleven parallel readers, and I checked their digests against the plan text and the code wherever a claim below carries weight. Nothing was built, run or measured for this review.

**Terms.** *The plan* is the 310 Records. *The engine* is the interface core that replaced the Bevy interface on 2026-11-28: `crates/stage`, `content`, `dynamics`, `world`, `scene`, `journal`, `wire`. *The reference laptop* is the i7-1165G7, Iris Xe, 16 GB machine the fixtures name. File names without a folder are in `contracts/`, `features/` or `stages/` beside this file; code paths start at the repository root.

**Contents.** 1 Verdict · 2 Four findings · 3 The substrate I propose · 4 Cluster by cluster · 5 Vision items no stage covers · 6 Budgets · 7 Order of work · 8 What to keep · 9 What I did not verify · Sources

---

## 1. Verdict

The plan is strong on what must hold and nearly silent on how. Its contracts are worth keeping almost unchanged. Four things stand between it and the fastest, leanest, deepest workspace:

1. It describes an engine that was deleted five days after the plan was last edited.
2. Stages 2–5 added a fifth "workspace" store beside four existing ones, in place of generalising the engine's own.
3. Outside the durable-model, frames and scale contracts, almost no cluster chooses a data structure, an algorithm, a numeric type, a library, or a number that can fail.
4. Its budgets describe a 30 Hz program with a two-core, 2 GiB worker per study.

The proposal in one sentence: keep the contracts, re-base them on the engine, replace per-feature machinery with eight shared mechanisms, and choose methods now instead of at each stage's entry.

| # | Change | In place of | What it buys |
|---|---|---|---|
| 1 | One store: the journal's op log with group commit, plus content-addressed snapshots that share structure | The scene-document store of stages 2–5; the canvas API's whole-snapshot history; whole-layout resends in Workspace Sync | An edit costs tens of bytes and a share of one sync, against 4–8 kB and 5–7 fsyncs today. Undo, preview, scenario, trial, revision compare and sync all become "hold another root" |
| 2 | One identity: `Pid` (128-bit) on disk, dense rows in memory, interned occurrence paths | String ids and 71-byte hash strings in every field | Roughly 60 bytes per occurrence where the built model spends about 400 (estimates); no allocation or string compare in a lookup |
| 3 | One coordinate scheme: a frame forest in which each frame declares its unit; cell + offset per frame; a render unit per view | i128 cells (a candidate), exact-decimal metres in one root, a `big_space` spike | Atoms and galaxies both resolve; no 128-bit arithmetic in hot paths |
| 4 | One incremental engine: demand-driven queries with early cutoff, and a persistent cache of derived products keyed by content | Invalidation rules written per feature | Affected-only recomputation everywhere; weak viewers fetch products instead of computing them |
| 5 | One time and event kernel, introduced at stage 045 | Event ordering "to define"; a separate numerical clock at 071 | Deterministic behavior, zero wake-ups at rest, one master for coupling domains |
| 6 | One lumped-physics solver over across/through ports | "A small adapter" to ngspice; separate methods for lumped heat, motors, kinetics | About fifteen stages on one solver; a "cheaper equivalent" becomes a computed reduction with an error bound |
| 7 | One sparse field container (distance-field and voxel bricks) | Mesh-first caves, "volumes later", Open3D for fusion | Caves, sculpting, fusion, walkability, lattices, heat and cellular automata on one structure |
| 8 | Determinism as a contract of every simulation domain | "Determinism is not promised" | Recording becomes a command log plus snapshots: stages 143–144 almost free and far smaller |
| 9 | One sandbox: worker processes under kernel limits; WebAssembly for importers and user logic | "Trusted bounded worker", mechanism open | Admission that is enforced, cancellation that works, imported logic that can run |
| 10 | Representation trees as implicit tiles with geometric error; compressed payloads; a header-first pack | An unnamed tile scheme, no compression anywhere, ZIP64 | Smaller packs, range reads, external tilesets loaded directly |
| 11 | Budgets shaped like frames and sized to fixtures | 33.3 ms p95 frames, 100 ms input, 200 ms commit, 256 MiB of headroom | Gates that can fail |
| 12 | A re-basing stage before 006, and a thin scale traversal beside 018–019 | Proceeding on stale source lists and evidence | Sixty stages no longer rest on untested tiling and depth choices |

---

## 2. Four findings

### 2.1 The plan describes an engine that no longer exists

The plan's Records were last committed on 2026-11-23 (`51684cbe`). On 2026-11-28 the Bevy interface was removed (`e23bae61`). The plan still names it throughout: "Bevy" appears 23 times in 14 Records, "Avian" 9 times in 7.

| The plan says | The code today | Consequence |
|---|---|---|
| Rendering on Bevy 0.19.1 and wgpu: "Bevy rendering", "retained Bevy asset handles", "the existing Bevy device" (`Durable-model-contracts` R0528, `Assets` 05.T10, `Exact-CAD-contracts` R0411) | `crates/stage` on `ash` (Vulkan 1.3) and `naga`. No Bevy and no wgpu in the desktop binary | Every "reuse Bevy" task is either new renderer work or already done differently |
| Physics on Avian 0.7 in f64; "a worker or isolated Bevy sub-application per active physical domain" (`Rigid-and-articulated-physics-contracts` R0200; stage 126 "the bounded Avian fixture") | `crates/dynamics`: an own planar engine plus `rapier3d-f64` 0.36.1 on one 120 Hz thread, one world per workspace, "deterministic for a given (tick, command) log" (`crates/dynamics/src/lib.rs`) | Stages 126–128 partly exist in another shape. Joints, mass, units and shapes other than boxes do not |
| Precision: "Spike `big_space` against the pinned Bevy/Avian setup"; i128 cells "a candidate" (`Frames` 03.T02, `Frames-and-views-contracts` R0134) | Saved positions are `WorldPos { cell: [i64; 3], offset: [f64; 3] }` with cells of 2²⁰ units and 100 units per metre (`crates/scene/src/model.rs`). The GPU gets an `i32` cell of 64 units plus an `f32` offset, with exact integer cell subtraction in the shader (`crates/world/src/coords.rs`) | The spike is moot: `big_space` is a Bevy plugin. Half of K2 is built |
| Depth and detail "to validate": reverse depth, projected-error refinement (`Scale-navigation-and-hosting-contracts` R0487, R0501, R0506) | Reversed Z with an infinite far plane on a 32-bit float depth buffer (`crates/world/src/camera.rs`); detail chosen at 1 px of projected error (`crates/world/src/cull.rs`) | Adopt as decided; delete the evaluations |
| Splats get "their own fitting/rendering adapter"; simplification by "QEM or another proven library"; spatial index unnamed | `crates/world` already has a splat octree with merged levels, 16-byte quantised splats and a worker-side radix sort; a quadric-error collapse chain; a binned-SAH triangle BVH | Adopt by reference and specify only the gaps (section 4, J) |
| Source owners: `crates/interface/src/native/…`, `crates/park/…`, `crates/sandbox`, `crates/workspace_model (proposed)` | Deleted, or never created | The source-owner list in every contract is dead |
| Kamalie as "a direct Bevy game" inside a Castle (stages 027, 112) | No Bevy renderer on the desktop | Choose: `bevy_ecs` alone drawing through the Stage, or a second renderer with its own GPU memory and pacing |
| Stages 1–5 "Done", with replay commands `cargo run -p lince-sandbox …` and `cargo xtask workspace showcase` | Measured on the deleted interface in a development build. `crates/sandbox` is gone; `xtask workspace` has only `prepare` and `check`. Several showcase controls are not rebuilt in the present interface | "Done" has to be re-earned on the engine, and the baseline re-taken |

Two more facts about evidence. The engine's own figures (24–27 November) were taken with the `fast` profile and `target-cpu=native`; the shipped release profile (fat LTO, baseline x86-64) was never measured. And nothing was measured after 28 November, when the port, the parity fixes and several GPU paths landed as code only.

### 2.2 Five stores answer to the word "workspace"

| Store | Code | Holds | Identity | Persistence |
|---|---|---|---|---|
| Desktop saved scene | `crates/scene`, `crates/journal` | What the desktop shows: workspaces, placements, Areas, Rooms, groups, 3D records | `Pid(u128)`, UUIDv7 layout | Binary op log with checksummed frames, group commit within 50 ms, snapshots every 30 s |
| Scene document (stages 2–5) | `crates/nucleus/src/canvas/scene*`, `crates/store/src/workspace_scene*` | Definitions and placements | `prefix_ULID` strings | Canonical-JSON pages named by SHA-256 in a user-chosen folder |
| Canvas authoring state (agents' canvas API) | `crates/nucleus/src/canvas/state*`, `crates/interface/src/canvas_host*` | A snapshot of the first store plus 16 undo receipts | `placement_ULID` strings | One JSON text setting inside the first store |
| Hosted Workspace Sync | `crates/engine/src/workspace_sync*` | A flat 2D layout of Records hosted by an Organ | `workspace_ULID` | SQLite rows; the whole layout rewritten and resent per change |
| Records | `crates/store` | Records | `r_ULID` | SQLite with an op log |

Across them there are four revision schemes and five undo mechanisms.

The scene document that stages 2–5 built is the weakest of the five:

- A placement is a translation only, as three exact decimals in metres in one root frame. There is no rotation, no scale, no parent, no hierarchy: a definition cannot contain placements.
- It is capped at 64 definition revisions and 128 placements (`crates/nucleus/src/canvas/scene.rs`). All placements are one JSON page of at most 64 KiB.
- A moved placement rewrites that whole page and the manifest, re-opens and re-validates the previous revision, and issues five fsyncs; an accepted operation with a receipt issues at least seven. Recorded: 29 ms median, 114 ms worst, and 2.7 s while a compiler was using the disk (`institute/fixtures/workspace/stage04` and `stage05`).
- Nothing is ever collected: every revision's full placement page stays on disk.
- Lookups are linear scans; a definition's hash is recomputed on every lookup; verification re-encodes JSON instead of hashing the stored bytes; `deny_unknown_fields` plus struct-shaped hashing make every added field a format migration.
- It is not rendered, not simulated and not synced. One optional link joins one placement to one Room member on the canvas, and that bridge deep-copies the whole desktop scene per command.

The engine's journal, meanwhile, already has the mechanics the plan's contract asks for: typed operations with guarded inverses, 16-byte ids, group commit, snapshots, wait-free senders. The plan's vision ("the same object retains its identity across flat, spatial and HUD views") needs one model, and the right base for it is already in the tree.

### 2.3 Obligations without mechanisms

The plan fixes identities, authority rules, failure behavior and evidence. It rarely fixes what computes them. In 2 MB of text there is no mention of BLAKE3, modified nodal analysis, WebAssembly, mesh or texture compression (meshoptimizer, Draco, KTX), mip levels, frame callbacks, dmabuf, hardware video decode, impostors, multigrid, position-based dynamics, a geoid, cgroups or seccomp. "Finite element" appears once, as a passing example.

By cluster:

- **Mechanics and continuum (33 stages):** no integrator, constraint solver, contact law, element type, mesher, linear solver, heat integrator or recording format.
- **Electronics (33 stages):** no circuit formulation, linear solver, Newton strategy, integrator, time representation, board coordinate type or spatial index.
- **Materials and specialist science (25 stages):** 14 stages name no method, engine, data library or time scale at all.
- **Places and vision (21 stages):** no registration estimator, splat requirement, clipping kernel, video codec, vision model or tracker.
- **CAD and characters:** kernel open; no tolerance model; no method for mates, inverse kinematics, skinning, retargeting, unfolding or hidden-line drawings.
- **Operations:** no ledger schema, rounding rule, scenario method, scheduling algorithm or federation protocol.

That is honest ("an adapter seam never completes a science", `Specialist-science-contracts`), and it protects against premature choices. The cost is that each cluster is free to bring its own external program, data layout, sandbox and clock at entry. With 190 stages that produces many runtimes where a few would do. Section 3 names the few.

### 2.4 The budgets describe a slower program than the one you have

| Plan target (`institute/fixtures/workspace/stage01/profile.json`, "selected-engineering-targets-not-runtime-results") | Engine today (`crates/stage/HANDOFF.md`, `crates/interface/HANDOFF.md`; `fast` profile, 1920 × 1080, 60 Hz) |
|---|---|
| Frame p95 33.3 ms, p99 50 ms at 1280 × 720 | 1,000 cards with 2,000 moving links: 94.9–98.3 % of frames on time at 60 Hz, Stage CPU 0.60 ms a frame |
| Visible input p95 100 ms | Press to flip p50 13.2 ms, p95 19.9 ms |
| Small commit 200 ms | The journal makes a scene edit durable within 50 ms and never blocks the frame |
| Incremental model memory 256 MiB CPU and 128 MiB GPU | Whole program at rest 230.8 MiB resident; 59.5 MiB of GPU memory in the 1,000-card workload |
| No idle or wake-up limit | 0.73 ms of CPU per second at rest, every frontend thread at zero (a second note in the same file reports about 309 backend wake-ups a second; which is current is unclear) |
| Scientific worker default: 2 cores, 2 GiB per study | — |

The frame target is a 30 Hz target. The memory budgets are about 190 times the stage-01 fixture (1.36 MB decoded), so they cannot catch a regression. Most cluster budgets are "pending". Your stated priority is frames on time at 60 Hz with the least resources; the plan's gates would let a large regression through. Section 6 proposes replacements.

---

## 3. The substrate I propose

Eight mechanisms, each serving many stages. Designed from the plan's requirements, checked against what the engine already has. All of it favours doing less work over doing work faster, and keeps scientific computing off the GPU by default, which also suits a laptop that runs hot and a GPU you want to spare.

### 3.1 One store

- **Mechanics from `crates/journal`.** One append-only op log per document, checksummed frames, group commit, periodic snapshot, recovery as snapshot plus log tail. An edit is a typed operation of tens of bytes. A receipt is a log record; the request-id index is rebuilt in memory at open. Idempotent retry and atomic publication come from the log's order.
- **Field-granular acceptance.** An operation names what it read and what it writes, with versions. The authority accepts it if the read versions are unchanged. Independent edits then commute by construction; the plan's "expected base revision" becomes the coarse special case, and "proved disjoint or commutative scopes" (R0271) needs no per-operation proof. Offline drafts are recorded operations with read sets: on reconnect the non-overlapping ones re-validate and apply, the rest surface as conflicts.
- **Snapshots that share structure.** A Merkle search tree over columnar chunks: a prolly tree (a B-tree whose node boundaries are chosen by a hash of the keys, so equal content always yields the same tree and the same root hash) or a canonical hash-array-mapped trie where order does not matter. An edit rewrites O(log n) nodes. Two revisions compare, sync or three-way merge in time proportional to their difference. The root hash is the revision. Today a scene's revision includes its parent, so equal content with different history hashes differently.
- **Columnar occurrence chunks.** 16-byte id, a 32-bit index into an interned definition table, transform columns, a 32-bit Record index. These are also what culling, the physics broad phase and GPU instance upload want.
- **One hash for stored bytes.** BLAKE3 over the bytes as stored, for chunks and payloads. That is the identity `iroh-blobs` already uses in `crates/engine`, so store identity equals transfer identity: one hashing pass, verified range reads, resumable transfers. The plan keeps "canonical artifact hashes and transfer hashes typed and verified separately" (R0081, R0213, R0282), which hashes every payload twice and cannot verify a payload before decoding it. Keep domain-separated SHA-256 over canonical JSON only for the small envelope that Records and receipts sign.
- **A header-first pack.** A sorted table of hash → (offset, length) followed by the blobs, as PMTiles and git packs do: memory-mappable, one range read to locate anything, nothing to path-check. The plan's leading candidate, ZIP64 with hash-named entries (R0225), puts a variable-length directory at the end and brings duplicate-entry and path checks that exist only because ZIP was chosen; with opaque names, being readable by ordinary zip programs buys little.
- **Collection** from pinned roots with a grace period, as R0238 already asks.

What this retires: the JSON pages of the scene document; the canvas API's history of full before/after snapshots (use the scene's guarded inverses); Workspace Sync's whole-layout rewrite and resend (send operations and chunk hashes).

What it serves: undo and redo, preview and cancel (029), possession trials (048), variant comparison (058), revision review (081), three-way reimport (078, 093, 114), scenario branches (105), recording checkpoints (143), hosted projections (016, 089). Each is "keep another root and diff".

Rust crates for prolly trees exist (`prollytree`, `prolly-map`); I have not assessed them, and the structure is small enough to own.

### 3.2 One identity and one runtime form

- `Pid(u128)` on disk and on the wire, as the scene already does. Dense 32-bit rows inside each thread's tables. Text ids only at the API edge.
- An occurrence is an interned path: (parent occurrence row, slot id) → a 32-bit row. Nested instancing never materialises more than is demanded, as R0123 and R0505 intend.
- Selections, visibility sets and dirty sets as compressed bitmaps over rows or stable element ids.
- Two tiers of row. The Stage's placement table is capped at 16,384 rows (`crates/stage/src/shell/placements.rs`) and its visibility pass is a linear scan repeated every frame while anything moves. Keep Stage rows for items that are live or summarised on screen; put populations (a city's buildings, a board's pads, a molecule's atoms) in World instance tables drawn by GPU instancing. The plan says the same in its own words: "Only active editable/interactive/semantic occurrences receive ECS objects" (R0505).

### 3.3 One coordinate scheme

- **A frame forest.** Each frame has a parent, a unit (metres per unit, exact), and a rigid transform to its parent stored as cell + offset, as `WorldPos` does, with an f64 quaternion.
- **No i128.** An i64 cell of 2²⁰ units at 100 units per metre reaches about 9.7 × 10²² m (ten million light-years) at 2.3 pm resolution inside a cell. Anything larger is a parent frame. i128 cells add 48-byte positions and scalar-only arithmetic for range nobody uses within one frame.
- **Exact decimals as provenance.** Keep the decimal a person typed as an authored column where a dimension is authored. Compute in f64 in the local frame. State the one place where rounding happens. Today a dragged position reaches the "exact" decimal as the shortest decimal of an f64 built from an f32 quaternion (recorded: 6.230769348144531 m).
- **A render unit per view.** Today 100 units are one metre everywhere, an instance's scale is capped at 10⁵ units per metre, the GPU offset resolves 40–80 nm and the near plane is fixed at 5 mm. A molecule cannot be drawn correctly however precise its source. Make the unit, the GPU cell size and the near plane properties of the view's root frame, chosen from the focused frame. This is the plan's "display magnification is a view transform" (R0136) made concrete.
- **Live poses relative to their frame.** The engine's live `Pose` is an absolute f64 from one world origin, and 3D culling uses an f32 frame fixed at the world's first object. That is sound to planetary distances and contradicts the plan's own rule against "a giant root f64 coordinate" (R0600).
- **Evaluate through the nearest common ancestor**, as R0133 says, with a depth cap and a stated error budget per level. R0134 demands a bound through nested rotations and names no method.
- **Time.** Integer ticks at a declared rate per domain; a (tick, microstep) pair for same-instant events; integer nanoseconds of atomic time with explicit conversion tables for astronomy. The plan names no time scale anywhere.

### 3.4 One incremental engine

- **Cheap derived facts as memoised queries.** Bounds, resolved selections, effective behavior policy, takeoff quantities, netlists, design-rule results, effective material. Each query records what it read; a change re-runs only queries whose inputs changed, and stops propagating when a recomputed result is equal to the old one ("early cutoff"). This is the model `salsa` implements for rust-analyzer.
- **Heavy derivations as jobs with a persistent cache.** Meshing, tessellation, simplification, solves. Key = BLAKE3 of (operator and version, input hashes, parameters); value = output hash, stored in the same content store. A host can serve a product by key, so a weak viewer needs no kernel. This is K6 (R0172–R0179) with the mechanism named.
- **Operators return their own correspondence.** Every geometry operator emits the old → new element map as part of its output. Selections and mounts then survive edits by construction, and the "correspondence artifact" of R0151 is no longer a separate thing to remember.
- **An inline threshold.** Anything under about a millisecond runs synchronously inside the edit: crystal density, Hill averages, design-rule checks on a small board, breadboard connectivity, a room wall's triangulation. The plan wraps several of these in job, authority and receipt machinery whose overhead will be the whole measured latency.

### 3.5 One time and event kernel, from stage 045

The functional-device contract leaves this open: "Define event ordering, clock units, same-time iteration caps, sampling coverage and loop diagnostics" (`Native-authoring-and-behavior-contracts`). The circuit contract asks the same again at 071. Decide it once, before the first device:

- Integer time and a total tie-break order, so "same-time events" is well defined.
- Zero-delay cycles rejected when a connection is made (strongly connected components), instead of iteration caps at run time.
- A timing wheel or heap for timers: an idle scene costs zero wake-ups.
- One typed intermediate form that device templates, behavior fragments, the "small trusted expression subset", CAD-to-behavior formulas, control maps and today's Area rules all compile to. Otherwise the plan's refusal of a "universal language" yields five half-languages with different type and unit rules.
- State in arrays per activity; the causal trace as a fixed ring of (event, cause, node, time) records.
- **One stepping interface for every domain**, modelled on FMI 3 co-simulation: ports with units and causality, "advance to time t", get and set state. A Dynamics world, the network solver of 3.6, a microcontroller emulator and an external worker all implement it, and one master advances them. The plan lists the ingredients of coupling (R0521) and defers FMI to "later", although the motor stage needs state save and restore and multi-rate stepping long before.
- **Determinism as a contract.** A domain is a pure function of (state, command log) at a fixed step. Dynamics already is. Reset, rollback in coupled runs, authority restart and recording all need it; the plan currently disclaims it.

### 3.6 One lumped-physics solver

Ports with an across variable and a through variable cover most of what the plan simulates before it needs fields:

| Domain | Across | Through |
|---|---|---|
| Electrical | Voltage | Current |
| Thermal | Temperature | Heat flow |
| Rotation | Angular velocity | Torque |
| Translation | Velocity | Force |
| Hydraulic | Pressure | Volume flow |
| Stock and flow (operations, kinetics) | Level or concentration | Rate |

One solver: modified nodal analysis per connected group (union–find over terminals gives the groups); dense LU up to about 64 unknowns, sparse LU with one symbolic analysis per topology above that; Newton with junction limiting, then gmin and source stepping; variable-step BDF2 or TR-BDF2 with error control, breakpoints and root-located threshold crossings; and a quiescence test so a lit lamp costs no CPU. The state is a plain struct, so snapshot, rollback and the plan's whole transition transaction reduce to a copy.

It serves circuits (071–075, 117–121), the motor and its load (129), lumped heat (148), electrothermal coupling (162–163), kinetics (169), point kinetics with heat (174), the AC and spectrum methods (183–185) and stock-and-flow previews in operations.

**"Cheaper equivalent" as a computed reduction.** The plan requires each detailed/reduced pair to be declared and validated by hand. For linear parts the reduction, the state map in both directions and an error estimate can be computed: Thévenin and Norton equivalents at ports, exact exponential integration, moment matching for RC(L) networks, static condensation and component-mode synthesis for structures, modal truncation for fields. Stages 073, 074, 141 and 148 then exercise one operator, "reduce this subsystem at these ports to this tolerance".

Keep ngspice out of process as the tier that imports vendor SPICE models and serves as an independent reference.

### 3.7 One sparse field container

Bricks of 8³ or 16³ samples hashed by integer coordinates inside a frame, holding a narrow-band distance field or any typed scalar or vector field. The retained source is the log of edit operations; meshes and colliders are extracted per dirty brick with a one-sample halo (Surface Nets or dual contouring).

It serves:

- caves and overhangs (033) and later sculpting, with protected openings as analytic negative volumes re-applied after every simplification so a passage cannot close;
- fusion of depth into geometry for live reconstruction (099);
- support and collision by sphere or capsule against the distance field (032, 080), and walkability by span voxelisation;
- lattices and porous structures (101) as implicit fields meshed only for display or export;
- finite-volume heat and diffusion (146–147) and FFT homogenisation of periodic microstructures;
- cellular automata and reaction–diffusion, which the vision lists and no stage covers;
- the vision's "tiny, tiny voxels or something better".

The plan mentions sparse volumes as a later option with OpenVDB as a reference (R0324). I would make the container core and write it in Rust; it is a few thousand lines.

### 3.8 One sandbox and one pool

- **Workers are processes under kernel limits.** cgroup v2 for memory, CPU and process count; Landlock for the file system; seccomp for system calls; an empty network namespace; a pidfd to kill. Inputs arrive as sealed memory or file descriptors from the content store, outputs go to staging and are adopted by hash. This gives the plan's E1 admission real enforcement and gives "cancel" a meaning for libraries that cannot cooperate. The plan already says "a separate process is not alone a sandbox" (R0517) and leaves the mechanism open.
- **WebAssembly for what is small and untrusted.** Importers and parsers of foreign files, and user logic beyond the built-in form of 3.5, run in `wasmtime` with fuel (deterministic time bound) and a memory cap. The plan's "imported executable content stays inert" becomes "runs boundedly". There is no WebAssembly or script runtime in the tree today; plugins are JSON-RPC subprocesses.
- **One admitted pool** for frame-adjacent work, with the plan's own priority order (edits, support near active bodies, coarse coverage, refinement, then science). Today each worker is a hand-made thread; the program rests at 55.
- **Science on the CPU by default.** GPU compute only as short dispatches at low priority, or when the desktop is idle. The integrated GPU is the binding limit on the reference laptop and it is shared with the compositor.

---

## 4. Cluster by cluster

Each cluster: what the plan fixes today, then what I would change. "Silent" means the plan names nothing.

### A. Durable model and accepted edits (001–006)

| | Plan today |
|---|---|
| Data structures | Distinct typed ids for object, definition revision, instance slot, occurrence (root plus slot path), representation, selection, derivation, run. Five separate graphs: composition (acyclic), frame forest, derivations (acyclic), constraints (cycles allowed), semantic links. A Merkle graph of canonical-JSON descriptor pages (≤ 64 KiB) plus typed binary payloads. Exact decimal atoms, i128 cell addresses as strings, 64-bit floats as 16 hex digits |
| Algorithms | Stage, validate closure, flush, then atomic compare-and-swap of the root. Optimistic conflicts on an expected base revision, both branches kept. Undo as a new revision. Mark-and-sweep with a grace period. Idempotent receipts |
| Stack | Canonical JSON and domain-separated SHA-256 from `karma`; a proposed pure `crates/workspace_model`; TigerBeetle and SpacetimeDB as prior art |
| Built | The scene document of section 2.2 |

Changes:

1. Rebuild on the journal's mechanics (3.1). The built store is small; rewriting it loses little.
2. Give an occurrence a full rigid transform and a frame parent from the start, and let a definition contain slots. The built model has neither and every later stage needs both.
3. `Pid` ids; a definition's revision computed once; pins stored by index.
4. Read-set and write-set acceptance in place of a whole-document base.
5. A columnar schema with explicit field ids and versions, hashed as stored bytes.
6. One command path: every edit, draft included, is a typed operation with an actor and a change set that the renderer, physics and sync subscribe to. A draft is a local queue of unpublished operations. Queue and coalesce commands instead of refusing one while another runs.
7. Keep, as semantics: handles separate from revisions, idempotent receipts keyed by a client request id, generation checks for late results, pinned imports that survive an offline source, bounded reads.

### B. Frames, views, selections, ports, presence, hosting, Fiote (007–017)

| | Plan today |
|---|---|
| Data structures | Frame descriptor (parent, axes, handedness, unit scale, spatial reference, validity). `t = cell × cell_extent + residual`. A view as a binding (revision, root, display frame, projection, detail policy). Supports with a query-capability contract. Named selections as stable ids or a versioned selector with expected cardinality. Seven correspondence states (unchanged, generated, modified, split, merged, removed, ambiguous). Ports with kind, unit, sign convention, intensive or extensive. Presence sample ≤ 1 KiB |
| Algorithms | Evaluate through the nearest common ancestor; one floating origin per view; "indexed candidates then the narrow query" with no index named; coherent snapshot, atomic deltas, resnapshot on a gap; expected-base acceptance with admission epochs |
| Stack | The `big_space` spike; Iroh/QUIC; PROJ and NAIF SPICE as references |

Changes:

1. Coordinates as in 3.3. Delete the spike. Add the method R0134 lacks.
2. One instance buffer shared by all views, with the view origin in a per-view uniform (the engine does this). "Render copies per view" costs memory in proportion to views × instances.
3. Name the index: a hashed multi-level grid keyed by integer cells, or one BVH per frame nested in its parent's. At fixture scale (64 objects) a linear scan wins. Decide the authorisation model explicitly: a projection index per grant epoch (no count or timing leaks), or post-filtering a shared index with padded pages.
4. Selections as bitmaps over stable element ids plus operator-emitted maps (3.4). Anchor a mount to a face group's plane frame (2D coordinates, normal offset, side), not to a triangle and barycentric weights; that survives remeshing of a flat wall.
5. Ports as across/through connectors now (potentials equal at a node, flows sum to zero). Stage 014 then needs no schema change at 045 or 071.
6. Presence over unreliable QUIC datagrams with session-scoped integer handles, fixed-point frame-local positions, send-on-change with a 1 Hz heartbeat, expiry after three heartbeats, and receiver interpolation over a 100–200 ms buffer. About 20–40 bytes a sample. The plan's numbers (10 a second, 1 KiB, 20 s expiry) are inherited from text cursors: a crashed peer leaves a ghost for 20 s, and the live loop's limit is 120 messages per 10 s (`crates/transport/src/live.rs`), which 10 Hz presence would nearly fill.
7. Hosting sends operations and chunk hashes. Compile grants into one field mask per (principal, schema, epoch). Express interest as cell-id ranges.
8. Fiote context: a byte cap, short session aliases for ids, deterministic ordering, deltas keyed on the captured revision.
9. Cut K2 to frames, units and one clock until a consumer exists. Stages 007–009 carry geodetic epochs, cosmological distance and femtosecond clocks as requirements for a scene capped at 64 objects.

### C. Representations, demand, packages, Areas, mounts, navigation, mounted applications (018–027)

| | Plan today |
|---|---|
| Data structures | One representation per purpose (editable source, measurement, render, picking, collision, solver, aggregates, semantics), each with source revision, bounds, cost, error, rights, recipe. Six independent detail controls. Leases. Work keys and cache keys. `name.workspace/` directory and `.lince-workspace` pack. Areas with region, target and binding kept apart; shapes sphere, plane with thickness, extrusion, surface patch; six immunity modes |
| Algorithms | Projected error `e_px ≈ e·H / (2·d·tan(fov/2))`. Refine without loading every sibling; parents stay until children are usable; hysteresis. Frustum and horizon culling. Priority: edits, support, coarse coverage, refinement. Eviction that respects pins. Walk as query-based kinematic motion. Height effects added as `h = h_base + Σ a·w·f` |
| Stack | Bevy asset handles; a "declared subset" of 3D Tiles; Cesium Native as prior art; ZIP64 as leading pack candidate |
| Silent | Mesh and texture compression, eviction order, controller shape, tile addressing, the pixel threshold, any policy for filtering or pacing mounted applications |

Changes:

1. **Representation tree = implicit tiling with geometric error**: a quadtree for surfaces, an octree for volumes, a cluster hierarchy for meshes, with availability bitstreams, shaped like 3D Tiles 1.1 so that external tilesets load without translation. Say per family whether refinement replaces or adds: terrain replaces, drawing a parent with one quadrant masked (four index ranges per tile); buildings add.
2. **Payloads.** Positions quantised to 16 bits in the tile's box and octahedral normals (12–16 bytes a vertex against 28 today), meshoptimizer codecs, KTX2 textures transcoded to BC7/BC5. A 1 km² orthophoto at 10 cm is about 400 MB as RGBA8 and about 100 MB as BC7.
3. **GPU-driven drawing in World.** Today each visible object is one indirect draw with `instance_count: 1`, lights are picked per object on the CPU, and culling is a linear scan with a sort. Draw one indirect command per (mesh, level) batch from GPU instance tables; cull over a BVH; give large meshes cluster-level detail. Keep culling on the CPU with SIMD on this GPU. The engine's own calibration (about 43,700 triangles per millisecond) means roughly 400,000 triangles in a 60 Hz frame; plan around it.
4. **Eviction and pools.** A frequency-aware admission policy (W-TinyLFU or S3-FIFO) for the disk cache, so one fly-through does not evict the user's home. Fixed slab pools for memory and GPU buffers, so a budget is a capacity and admission is "is a slot free".
5. **Walk.** Rapier's kinematic character controller (capsule, step-up, slope limit, snap to ground) against query-only static colliders per support tile, or a capsule against the distance field of 3.7. No solver islands, which keeps "new solver starts = 0" true.
6. **Mounted applications.** Ask the client for a buffer scale that matches projected pixel density (fractional scale); build mips only on damage; sample anisotropically. Withhold frame callbacks from panels that are occluded, distant or off screen, so those programs stop drawing: this is the largest saving and the plan only says "render/demand capabilities". Flatten a surface tree to one texture per window to avoid coplanar fighting. State where a popup goes when it leaves the panel.
7. **Areas.** Treat an Area as a sensor volume in the physics broad phase, so membership is event-driven. Use a critically damped attractor integrated in closed form: no overshoot, stable at any step, and several catch-up ticks collapse into one evaluation. The November baseline's first run oscillated past its 120 s watchdog.
8. **Functional cameras** render only while a consumer holds a lease, at reduced resolution, sharing the main view's culling.
9. **Move a thin scale traversal next to 018–019**: a procedural ellipsoid and the supplied house, no providers. R0457 calls scale "an early architectural acceptance test immediately after foundations", yet the route is stages 084–085.

### D. Mesh and room authoring, simplification, caves, relations (028–034)

| | Plan today |
|---|---|
| Data structures | "Analytic planar patches plus polygon/half-edge boundary meshes with stable local element IDs". Editable, rendered and collision geometry kept apart. One editable variant per compatible group of selected sources |
| Algorithms | Preview then commit, checked by base, scope and sequence. Simplification by "constrained collapse/QEM or another proven library" with protected features. Collider swapped at a physics-step boundary. A cave as an explicit connected mesh, volumes "only when the fixture needs" |
| Silent | The mesh kernel, the id scheme, the triangulator, the opening algorithm, booleans, convex decomposition, the passage test |

Changes:

1. **Rooms are analytic.** A wall is a plane frame, a 2D profile with hole loops, and a thickness. An opening is a hole feature, not a topology edit. Dimensions stay exact, ids are stable trivially, and one wall re-triangulates in microseconds (constrained Delaunay with `spade` and exact predicates with `robust`; both are already in `Cargo.lock`).
2. **Free meshes need more than half-edges.** A plain half-edge structure cannot hold an edge shared by three faces, which is what zero-thickness walls meeting a slab produce. Use a radial-edge structure, and name elements from the operation that made them (operation id, parent ids, role).
3. **Room edits are short pure operations.** Run them synchronously in the frame. Keep the asynchronous preview (one job running, one latest pending) for CAD. Compare commit eligibility on the request's identity, not on equality of a solved value.
4. **Caves on distance-field bricks from the start** (3.7). Stage 033 says "Carve", while the geometry package offers move, extrude and opening only.
5. **Simplification.** Extend the existing `crates/world/src/simplify.rs` or adopt meshoptimizer for vertex locks and attribute-aware error. Report a conservative two-sided bound (largest sampled distance plus the sampling radius; distance is 1-Lipschitz), since R0330 itself rejects a sampled Hausdorff as proof. Test passages as keep-out prisms and by a capsule sweep on the collision product.
6. **Collision.** Triangle mesh plus BVH with internal-edge correction for static geometry; Parry's bundled convex decomposition for dynamic bodies. A sleeping body stays asleep when its support moved less than the contact tolerance.
7. **Variants** addressed by (source revision, operation list): identical variants merge and orphans can be collected.

### E. Characters, rigs, motion, anatomy, exploration, possession (035–044, 047–048)

| | Plan today |
|---|---|
| Data structures | Five layers: authored structure, rest configuration, deformation bind, posed coordinates, controller state. Joints with typed coordinates and limits. Deformation products keyed by source, rig, bind, pose, level. Exploration context and a 32-entry history. Movement profiles for possession |
| Algorithms | "The selected skinning"; "a bounded inverse-kinematics subset"; retargeting through validated correspondence; one root-motion owner |
| Stack | glTF 2.0 skins "to evaluate"; Visible Human "to evaluate"; "start with a simple measured implementation using existing Bevy capabilities" |
| Code | `crates/world` has no skinning, morphs or animation. The only skinned character is a CPU-rastered one inside Fiote |

Changes:

1. GPU skinning is new renderer work: linear blend with corrective shapes (what glTF carries), optimised centres of rotation if twist collapse matters. Conservative bounds from one sphere per joint, transformed per frame.
2. Inverse kinematics: closed form for two-bone limbs, damped least squares with limit clamping for chains. Clip playback is a plain walk of the hierarchy and never enters the relation solver.
3. Motion storage: authored curves as source; an error-bounded sampled clip as the derived run-time product; distant characters updated at a lower rate.
4. Joint vocabulary beyond revolute and prismatic: swing–twist limits, and coupled joints (shoulder rhythm, knee roll and glide).
5. Anatomy: choose a segmented, named atlas with a clear licence (BodyParts3D and Z-Anatomy are candidates to verify) and an ontology for names before stage 040. Visible Human is raw imagery.
6. Depth for nothing: wrap muscle paths over joints to get musculotendon length and moment arm per pose; add anthropometric percentile sets for reach and clearance.
7. A possession trial is an overlay on the accepted snapshot (state overrides per occurrence and a private event queue). Discard is free; Keep pose is one operation.

### F. Functional devices, behavior, recipes, appearance (045–046, 052–058, 061)

| | Plan today |
|---|---|
| Data structures | Device templates as "native configurable definitions, not a required scripting language". Sensor, lamp, camera, actuator models. Policy resolved scene → assembly → occurrence, per domain. Recipes with typed parameters, actions, ports. Behavior operators: event, predicate, bounded expression, state transition, timer, curve, action |
| Algorithms | "Bounded discrete/event/timer behavior and a small trusted expression/operator subset". Event ordering, clock units and same-time caps still "to define". One writer per output |
| Silent | Any intermediate form or scheduler; how appearance reaches the GPU; the particle model |

Changes:

1. The kernel of 3.5 before the first device.
2. Define what "exact" sensor timing means: analytic time of impact for scripted targets; the 120 Hz physics tick (8.3 ms) for simulated bodies; for the sampled model, the coverage rule speed × period < region depth.
3. Appearance evaluated on the GPU: compile curves to coefficient tables read in the shader from the time uniform, so a pulse costs no CPU and no upload; regions and falloffs as analytic distance primitives; particles as closed-form functions of seed and spawn time in a fixed ring of instances. The engine already admits user WGSL under a static cost bound; the appearance package never mentions it.
4. Resolve policy once per change and cache the effective model per occurrence.
5. Depth for nothing: across/through ports, so the boolean "supply available" is a degenerate case and the circuit stage plugs in without rewiring scenes; lamp output in lumens and candelas, so illuminance at a point is analytic and a light sensor is free; a passive-infrared model (zone crossings at an angular rate); jerk-limited actuator profiles with the required force computed and compared to a declared limit; a shape cast for the moving hatch.
6. Numbers now: a planar edit previews within one frame; an idle functional scene makes zero wake-ups; the trace has a fixed size; functional cameras have a cap in pixels per second.

### G. Molecular structures (049–051)

| | Plan today |
|---|---|
| Data structures | "Compact site/atom buffers with stable IDs, species/isotope/charge … coordinates and optional topology". Bond order, aromaticity, stereo, conformers. A crystal cell matrix, fractional sites, occupancy, symmetry metadata; a periodic neighbour as site plus image offset. Proteins with chain, residue, site and alternate conformers. Five separate counts (amount, represented population, rendered instances, sample size, replicas) |
| Stack | SDF, CIF and PDBx/mmCIF subsets; "render repeated sites with instancing" |
| Silent | Id width, float type, length unit, layout, parser, symmetry handling, any rendering method beyond instancing |

Changes:

1. Layout: columns per atom (species in a byte, position as three f32 in a specimen frame whose unit is the ångström, flags), bonds as compressed rows, residues and chains as index ranges. BinaryCIF, which is columnar, for weak viewers and transport. Keep the original file as an immutable blob with token spans and export "original bytes plus patches", so unsupported fields survive without holding the text in memory.
2. Rendering: ray-cast impostor spheres and cylinders (two triangles an atom), ribbons from the file's secondary-structure records, detail per residue, 8–16 bytes per atom. A million atoms as instanced sphere meshes would be tens of millions of triangles. This needs the per-view render unit of 3.3.
3. Symmetry done exactly: the asymmetric unit plus integer symmetry operators with rational translations as the source; orbit expansion with a stated tolerance; cell content cross-checked against the file's formula and density. Keep the standard uncertainties CIF carries in its numbers.
4. An SDF file has no atom names, so identity after a reorder is graph matching and equivalent atoms cannot be told apart. Allow a visible repair case in 049 as 051 already does.
5. Rename before code lands beside `crates/protein`, which is Lince's read layer: "protein" and "laboratory" already mean other things in this repository.

### H. Exact CAD, assemblies, building, manufacturing, takeoff (059–065, 100–103)

| | Plan today |
|---|---|
| Data structures | Sketches and a feature history as source; a B-rep kernel as evaluator behind a kernel-neutral adapter. Correspondence with three evidence classes (construction history, verified numerical map, heuristic candidate). A display plan: shared edge samples, then planar constrained triangulation, structured grids, trimmed refinement. Assemblies as slots plus mate ports. Building, civil and takeoff schemas open |
| Algorithms | Sketch solver chosen by comparison: `ezpz` first, against damped Gauss–Newton with QR rank diagnostics, against constructive propagation and rigid clusters before a dense solve. Affected-subgraph re-evaluation. Latest-wins preview |
| Stack | A bake-off between an OCCT worker and Rust kernels (`truck`, `monstertruck`, the SolidCraft facade); mesh booleans for a prototype (`csgrs`, `meshbool`, Manifold); Fidget for implicit geometry; STEP, IFC and BCF subsets; IfcOpenShell as a candidate worker |
| Silent | The tolerance model; methods for mates, interference, hidden-line drawings, unfolding, corridors, takeoff integration |

Changes:

1. **Decide the kernel and IFC together.** To my knowledge IfcOpenShell is built on OCCT, so a Rust kernel chosen for one-file distribution plus an IfcOpenShell worker at stage 065 ships OCCT anyway. Today only OCCT covers variable-topology fillets, shells and lofts, STEP import with healing, hidden-line projection and mass properties. Run it as a sandboxed worker (3.8) that is loaded only while CAD is open, and keep the Rust kernels as challengers on fixtures where OCCT is the oracle. Newer Rust kernels exist (`arris`, `brepkit`); I have not assessed them. Fornjot has shut down.
2. **Make the bake-off discriminate.** The current list is failure-oriented. Add a successful fillet, shell and loft; a third-party STEP file that needs healing; per-operation generated, modified and deleted maps; a section and a hidden-line view (needed by 064 and 102); mass properties with an error estimate (063).
3. **Specify the worker's cache**: a content-addressed shape cache under a memory cap, checkpoints at a stride along the history, and only tessellation, correspondence and mass properties returned by default. A stateless worker with a linear history otherwise re-runs every feature per edit.
4. **A tolerance mechanism.** Kernels have absolute tolerances (OCCT's is 10⁻⁷ model units). Normalise each part to kernel units, declare the resulting absolute tolerance, and refuse features below a multiple of it. "Sub-nanometre exact keys" then mean cache identity, not geometric distinguishability.
5. **One nonlinear least-squares core** for sketches, 3D mates and inverse kinematics. Structural analysis first (bipartite matching and block-triangular decomposition for solve order and minimal over-constrained sets; a pebble game for 2D rigidity), analytic or forward-mode Jacobians, numeric rank as the second check.
6. **A kernel-free preview** for extrude and revolve drags: profile triangulation plus side quads is exact and linear, so input never waits on a worker.
7. **Interference** by BVH, then mesh distance with the tessellation's deflection as an interval, and the kernel only when the interval straddles the threshold.
8. **Split takeoff.** Counts are multiplicity propagated over the definition graph and need no kernel; do them after stage 030 and exact measures after 062.
9. Depth for nothing: tolerance stack-up (worst case and root-sum-square) over the relation graph; ISO 286 fits as typed presets; volume moments stored now with density unknown; bend tables keyed by material, thickness and die for sheet metal; clothoids, vertical parabolas and a station/offset frame for corridors.
10. Delete the mesh-boolean prototype once a kernel is chosen, or keep one library that carries face provenance through booleans (Manifold does).

### I. Electronics (066–075, 113–123, 129–132, 183–190)

| | Plan today |
|---|---|
| Data structures | Component facets (logical pins, symbol, footprint, purchasing, functional model, numerical model) joined by an identity chain: symbol pin ↔ logical terminal ↔ footprint pad ↔ package occurrence ↔ model terminal. Explicit nets. Two copper layers, through vias, straight segments. Digital values 0, 1, X, Z. A read-only SQLite part catalogue |
| Algorithms | "Compile connected electrical equations into a bounded solve group". DC operating point and transient on resistor, capacitor, diode, switch. A transition transaction: capture, prepare, synchronise, project, atomic ownership transfer. Motor law `V = R·i + L·di/dt + k_e·ω` |
| Stack | ngspice "prior art/candidate"; "do not implement a general circuit solver solely to avoid a small adapter"; AVR8js or simavr to evaluate; KiCad libraries as first part format; VCD; I²C and UART |
| Silent | Formulation, linear solver, Newton strategy, integrator, time representation, board coordinates, spatial index, the Gerber and drill subsets |

Changes:

1. **A native network core (3.6) as the interactive tier.** The contract demands state snapshot and projection, rollback of candidate steps, isolated occurrences, deterministic same-time ordering and live parameter change. To my knowledge ngspice offers none of these in process (global state, one instance, batch-oriented). For the stated scope the adapter is larger than a native solver.
2. **Integer simulated time** shared by solver events, microcontroller cycles and VCD.
3. **Prove transitions where there is something to save**: a switched PWM drive against its cycle-averaged model, valid while the period is far below L/R. On a lamp's RC timer the fixed overhead dominates and the proof is vacuous.
4. **The motor inside the electrical solve.** Rotor inertia is a reflected capacitor `C = J / (k_t·k_e)`, friction a resistor, load torque a current source; exchange the integrated impulse with the rigid engine once per mechanical step. This is unconditionally stable and needs no rollback of the rigid world. An explicit exchange at frame rate is unstable for small rotors.
5. **Boards.** Integer nanometres in a board frame, an R-tree broad phase, union–find connectivity, all synchronous at this scale. Export Gerber X2 with net attributes, XNC drill, and IPC-D-356 or IPC-2581 so "machine-readable connectivity" can be checked by an independent reader. Straight segments make trace resistance, current capacity and microstrip impedance closed-form.
6. **Firmware.** Keep the emulator in the solver's worker and synchronise on a quantum bounded by each input's timing tolerance. Use ELF with debug information and the GDB remote protocol. Make the pin bridge independent of the instruction set, and choose the first architecture for the path Ailuros already has: it builds ESP32-S3 firmware with ESP-IDF, and an ESP32 RISC-V part builds from the same source tree with the simplest instruction set to emulate. AVR shares nothing with that path. AVR8js needs a JavaScript engine the tree does not have; simavr is GPLv3 against an MIT workspace, so subprocess only.
7. **Live audio (186–187)** needs a block-based real-time path with the linear part precomputed, not the variable-step solver.
8. **Order.** The powered lamp (072) waits on board-as-device (070), which waits on fabrication export (069); exporting Gerber files has nothing to do with lighting a lamp. The first element list has no inductor, and the motor needs one.
9. **Numbers.** Per solve group: unknowns, bytes, CPU per simulated millisecond, zero at rest; a real-time factor for the microcontroller; transition latency. The inherited default of 2 cores and 2 GiB is orders of magnitude above a circuit of this size.

### J. Places: imports, composition, globe, city, hosted world (076–089)

| | Plan today |
|---|---|
| Data structures | Pinned sources with sparse typed overrides (hide, replace, add). Three placements kept apart: source frame, registration, occurrence. A registration record with fit and withheld residuals. A regional operation: Add, Overlay or Replace per purpose, with priority and seam policy. Portable fragments. An entry description and a cost card |
| Algorithms | Three-way reimport (previous source × new source × local layer), ids first and "geometric fingerprints as suggestions". Globe as an ellipsoid with coarse outlines and zero relief by default; "a bounded geodetic or cube-face terrain hierarchy" to evaluate |
| Stack | glTF, GeoJSON and OSM extracts, GeoTIFF first; Overture, LAS/COPC, CityJSON, 3D Tiles and splats later; PMTiles; PROJ as a reference |
| Code | The splat pipeline exists. The glTF importer flattens the hierarchy, merges primitives per material and skips textures. The map is a separate 2D stack, rastered on the CPU on the desktop, with buildings dropped and data zoom capped at 14 |
| Silent | The registration estimator, the matching algorithm, the clipping kernel, tile addressing, the elevation format, any requirement on splats |

Changes:

1. **One estimator service.** A closed-form weighted rigid or similarity fit in f64 about the control centroid; degeneracy and the unsolved degrees of freedom from the singular values; leave-one-out residuals instead of a single withheld point; a 7 × 7 covariance that predicts error anywhere. Five consumers need it (registration, camera pose, image draping, photo scale, live alignment) and the plan names no shared owner.
2. **Correspondence for reimport.** Rotation-invariant element descriptors, a minimum-cost assignment, confidence from the best-to-second-best ratio. Define "verified successor" as displacement and normal deviation under stated tolerances.
3. **Rebuild the glTF importer first.** Stages 076–078 need per-element identity and overrides.
4. **Splats: adopt `crates/world/src/splat` and specify only the gaps.** Masks per occurrence. Regional replacement that survives coarse detail: merged levels mix splats inside and outside a region, so affected ancestors must be re-merged into a copy-on-write sidecar. Depth compositing with meshes. A picking proxy. For captured appearance in a lit scene, reuse the required support mesh as an invisible depth occluder and shadow receiver.
5. **The globe.** A cube-face quadtree with 64-bit cell ids along a space-filling curve: no polar singularity, and one key for tile addressing, cache keys, offline region coverings, presence interest sets and coarse public location. The last gives the vision's "relay it as being from my city" by truncating a cell id. With zero relief the surface is analytic: one shared grid, per-tile instance data and a vertex morph. Add a view-angle term to the screen-space error, or horizon tiles dominate Walk and oblique views.
6. **Geodesy in closed form** (about a hundred lines for geodetic, Earth-centred and local tangent frames). Keep PROJ as an import-time adapter. Add a geoid grid (EGM96 at 15′ is about 2 MiB): the first imported elevation set will be orthometric, and without a geoid it disagrees with ellipsoidal heights by up to about 100 m.
7. **Regional clipping needs an owner.** A robust mesh-against-prism clip is hidden inside one composition task, and the geometry package has no clipping operator.
8. **A 100,000-feature index** is a packed Hilbert R-tree (about 2 MB) and a finite-state transducer for names (about 1 MB), both memory-mapped. No paging design is needed at that size.
9. Depth for nothing: Keplerian elements with secular rates (about 1 kB) and Earth's rotation angle give the correct day side at any epoch with no continuing work; today the fixture's planets sit at arbitrary phases. A precomputed atmosphere table gives a physically based sky and the fog term that cuts horizon tile load (cost on Iris Xe to be measured).
10. Bring the map into the Stage so the desktop has one renderer.

### K. Reconstruction, generation, cameras, vision (090–099)

| | Plan today |
|---|---|
| Data structures | One creation-candidate envelope for every method. A camera descriptor with pose, intrinsics, delivered-image mapping and time quality, each value absent, unknown, estimated or calibrated. Leased frame references; no raw video stored. Task, observation and event records |
| Algorithms | "Actual structure-from-motion and multiview-stereo" to a mesh. Image draping. Fiote emits "a validated typed recipe". Event watch with debounce and hold |
| Stack | COLMAP; Open3D fusion and VGGT for live reconstruction; all candidates |
| Code | Cameras through `nokhwa` and an external FFmpeg process piping raw RGBx; no hardware decode. Inference through `tract-onnx` on the CPU and `candle` |
| Silent | Protocol, codec, decoder, vision model, tracker, splat fitting |

Changes:

1. **The reference laptop has no CUDA.** COLMAP's dense stage needs it; VGGT is a model of about a billion parameters (check its licence). A local path: sparse structure-from-motion on the CPU; a Gaussian fit on Vulkan for appearance the renderer already draws (Brush is one Rust candidate; its speed on this GPU is unmeasured); depth fused into the bricks of 3.7; a mesh from those; the existing simplifier for support. Fiducial markers supply scale, axes and withheld checks. Heavy runs go to an explicitly configured remote worker, which the plan's owner-and-payer contract already covers.
2. Write the depth fusion natively (one to two thousand lines) instead of adding Open3D.
3. **Live reconstruction by change detection against the model.** Render the expected depth of the registered base from the camera's pose; align a small monocular depth model by scale and shift on pixels that hit static geometry; fuse only the regions that differ. A fixed RGB camera then yields useful updates without a full reset.
4. **A cascade for watches.** A gain-and-bias-normalised change detector on downscaled luma, then a small CPU detector with a Kalman and overlap tracker, then a language-vision model on candidates only. Compile the predicate once into a typed form (zone, line crossing, state, count, dwell) so it is deterministic and testable.
5. **Decode with VA-API into dmabufs**, keyframes or a low-rate substream at the task's resolution. Raw RGBx at 1080p30 through a pipe is about 250 MB a second per stream.
6. **A deeper camera model**: rolling shutter, exposure midpoint, auto-exposure response (the main source of false events). Propagate pixel covariance through the ray-to-plane Jacobian to a ground ellipse. Ray-cast against the scene to tell "unobservable" from "observed absent".
7. **Compact periodic layers.** One update a minute is 1,440 revisions a day.
8. **Generated scenes**: have the model emit relations (on, against, clearance, no overlap), solve them with a small layout solver and a physics settle check, and key objects by stable slot ids so regeneration is a three-way recipe diff.
9. Inference never takes the frame's GPU budget.

### L. Operations, linked work, federation, the core gate (104–110)

| | Plan today |
|---|---|
| Data structures | External identity (namespace, source id, Record binding). Two time axes (when it happened, when Lince learned it). Resource specification, lot and tracked asset. Stock by resource or lot, location, owner, custodian, status. Typed causes. Processes with expected and actual results. Dependency edge kinds. Derived, manual and accepted fields. "Reuse exact decimal accounting" |
| Algorithms | "Atomic validated acceptance … inside one authority". Scenario as "deterministic bounded event/resource calculations" on a captured base; the only arithmetic shown is whole-day integer division. Federation as independent sessions per Organ with source-age badges |
| Code | `DecimalValue` with an i128 mantissa and scale ≤ 18, stored in SQLite as TEXT plus INTEGER and summed in Rust. A `Fact` is one signed scalar delta per Record on a SHA-256 chain. No lot concept. Each scenario copies whole SQLite files. A linear-programming solver (`microlp`) is in the tree |
| Silent | The ledger schema, a rounding and remainder rule, the scenario method, scheduling, a federation protocol, prices and valuation |

Changes:

1. **Balanced postings in several dimensions.** One table keyed (resource, lot, location, owner, custodian, status); every movement is a zero-sum set of postings; a reservation is a move between status buckets. "Do not subtract the same reservation in two views" becomes structural, conservation is one grouped sum, running balances give constant-time reads, and a checkpoint every N postings bounds "as of" queries.
2. **Integer minor units** per declared unit scale (a 64-bit column, 128-bit only on overflow) so SQLite can sum and index. Rational arithmetic inside recipes and scenarios, decimals only at posting, largest-remainder allocation and an explicit rounding-difference posting. Without this a yield of 0.8 silently breaks conservation.
3. **Scenarios as overlays.** Read the accepted base through a snapshot and keep the scenario's deltas in a persistent map: a branch costs its changes and a comparison is a diff. Make isolation structural: the evaluator gets a read-only snapshot type and an effect sink that can only emit proposals.
4. **An analytic event engine.** Each (resource, location) is a sorted list of breakpoints with stock piecewise linear between them, so a stock-out time is closed-form per segment. A delay moves one event and re-sweeps only what follows for the affected keys.
5. **A pegging graph** (which supply feeds which demand). It yields the first limiting input, the reason chain, recall tracing and reconciliation targets from one structure.
6. **Escrow allotments** for offline reservations: each Cell holds a pre-granted share it may reserve without contact. This is the standard answer to the question R0853 leaves open.
7. **Critical-path passes with calendars** for delay propagation; the existing linear-programming solver for substitution and allocation.
8. **Interval arithmetic** on lead time, yield and consumption gives earliest and latest outcomes for about twice the cost and claims no probabilities.
9. **Prices.** Costs and valuation appear nowhere. A delay preview that reports dates and not cost is a calendar.
10. **Federation.** A version vector over sources on every composed view, so "as of" is a defined cut. A k-way merge with per-source cursors for paging. A high-water mark per source with a bounded out-of-order window in place of unbounded deduplication keys. A minimum group size and cell snapping for public aggregates.
11. **Incremental view maintenance** for sums, counts and groupings in subscriptions.
12. **The stage-110 gate as data.** A capability matrix keyed by content hashes of contracts, fixtures and evidence, so stale evidence is detected mechanically. Mixed acceptance defined as bounded slowdown per workflow against its isolated run plus one memory high-water mark. Stress with a million postings; 10,000 Records measure the wrong axis.

### M. Materials, laboratory and the molecular, chemical, nuclear and astronomy studies (124–125, 133–138, 149–153, 168–176)

| | Plan today |
|---|---|
| Data structures | A material as specification, sample or batch, region assignment, and state owned by a run. A property candidate with kind, unit, form (scalar to law), orientation, conditions, method, uncertainty. A constitutive-model descriptor. A resolver answering supported, incomplete or out of domain. A laboratory as specimen, protocol, conditions, observables, evaluator, runs |
| Algorithms | Ideal density `ρ = Σ occupancy·mass / |det A|`. Crystal tensor rotation. Voigt, Reuss and Hill averages. Draft → candidate → validate → adopt. One execution authority per run |
| Stack | LAMMPS, OpenMM and OpenMC cited as "solver candidates"; PubChem, Materials Project and NIST as sources |
| Silent | How uncertainty is represented and propagated; the unit implementation; symmetry handling; every engine, force field, integrator, data library and time scale in stages 149–176 |

Changes:

1. **An uncertainty algebra first**: value, standard uncertainty, a distribution tag, an optional covariance block; first-order propagation by forward-mode dual numbers. Without it two candidates cannot be classed as conflicting or compatible, and a derived density cannot carry an error.
2. **A closed-form property chain, inline.** Elasticity in a 6 × 6 form in which a rotation is an orthogonal product and positive-definiteness is one Cholesky. Add Hashin–Shtrikman bounds, a self-consistent estimate and orientation-distribution averaging; Voigt–Reuss–Hill is the crudest estimate, and its ingredients are rotation invariants, so "rotate, then average" adds no physics. From stiffness and density derive sound velocities, Debye temperature and heat capacity. That gives the thermal stages a micro-derived input they currently lack.
3. **The first fresh method: a machine-learned interatomic potential in a CPU worker.** One universal model removes per-species parameterisation and yields elastic tensors and thermal expansion for edited cells of a few hundred atoms, validated against published values under the plan's own out-of-domain rule. Check the model's licence, and test for the known tendency to soften.
4. **Proteins: elastic-network normal modes.** A spring network over alpha carbons solved by a sparse eigen-solver gives collective motions in milliseconds to seconds, with an independent reference already in the file (experimental B-factors). That is a real physical study at stage-135 cost; the plan's first protein "experiment" is geometry.
5. **Small native methods with exact references** in place of heavyweight programs, each a few hundred lines:

   | Stages | Method | Reference |
   |---|---|---|
   | 149–150 | FIRE or L-BFGS minimisation; velocity Verlet with a Langevin thermostat; cell lists | Published Lennard-Jones reference data; an OpenMM worker for biomolecular force fields |
   | 151 | Import a computed result first; then a tight-binding worker | A computational chemistry benchmark database |
   | 153 | Score imported predicted structures against experiment; no local folding | Deposited structures |
   | 168 | Gibbs minimisation on standard thermodynamic polynomials | NASA CEA, Cantera |
   | 169 | The stiff integrator of 3.6 with a sparse Jacobian | The Robertson problem |
   | 173 | Analytic Bateman solution or a rational approximation of the matrix exponential | Known decay chains |
   | 174 | Point kinetics with a lumped thermal model | Analytic step response |
   | 175 | A native reader of SPK kernels (or `anise`), integer atomic time with conversion tables | JPL Horizons |
   | 176 | A symplectic Wisdom–Holman integrator plus an adaptive high-order one | The Kepler solution |

6. **Split the gates.** Zero-dimensional chemistry, a decay inventory and an ephemeris lookup need only the job runtime, not coupled physics. Closed-form density needs no job at all.
7. **Licences.** LAMMPS and Open Babel are GPL-2.0, usable only as separate optional processes beside an MIT workspace. NAIF's C SPICE library is not thread-safe.

### N. Mechanics: rigid, articulated, recording, continuum, thermal, specialist (126–128, 139–148, 154–167, 177–182)

| | Plan today |
|---|---|
| Data structures | A domain owns its support, units, clock, boundary conditions, state, stepping policy and authority. Body modes: layout-only, static, kinematic, rigid, "supported deformable". Four derived geometries with separate budgets. A recording as "immutable chunked/indexed observations and compatible checkpoints" |
| Algorithms | A fixed step decoupled from rendering, with capped catch-up. State transfer at a step boundary. A rigid aggregate for fixed-joint assemblies. Small-strain elasticity and heat conduction, checked against bar, cantilever and slab formulas to 1 %. "Determinism is not promised" |
| Stack | Avian; Gmsh "a candidate adapter"; FMI, preCICE and OpenSim as references |
| Code | Dynamics has contacts only, boxes only, no joints, one thread. Planar: 1,000 cards in 0.76 ms a step. Rapier: 500 cards in 0.48 ms, 2,000 in 8.2 ms, the whole 120 Hz tick |
| Silent | Integrator, contact law, element type, mesher, linear solver, heat integrator, recording codec, every specialist method |

Changes:

1. **Rewrite the rigid package against `crates/dynamics` and `lince-wire`.** Expose mass and inertia with provenance, units, joints and motors (Rapier's impulse and multibody joint sets are created and never filled), a kinematic mode, and shapes other than boxes. "Independent clocks" is then a rate per world.
2. **Recording from determinism** (3.5): a command log plus periodic state snapshots; seeking restores the nearest snapshot and re-steps. Keep sampled poses only as a fast-scrub cache, with keyframe reduction, quantised deltas, smallest-three quaternions and run-length for sleeping bodies. The plan's example budgets 64 bytes a raw sample and its default capture ("checkpoints/events") adds nothing to scrubbing, because checkpoints promise no re-execution.
3. **Continuum.** The element decides whether 1 % is cheap: linear tetrahedra lock in bending, so the reference path needs quadratic tetrahedra or enhanced hexahedra. For the interactive tier use an immersed discretisation on an octree of hexahedra, which needs no body-fitted mesher and fits the bricks of 3.7, with matrix-free multigrid-preconditioned conjugate gradients. Under 2 GiB a sparse direct factorisation stops near 10⁵–10⁶ unknowns in 3D. Gmsh is GPL and must stay a separate process.
4. **Heat.** Bring convection and radiation into stages 146–147: they are boundary terms on the same operator and they dominate real cooling. State the lumped model's validity by Biot number and make it the first member of a systematic reduction to an RC ladder that plugs into 3.6. Stages 148, 162 and 163 then share one mechanism, and device physics need not wait for thermal–structural coupling.
5. **Let flexible parts move.** Small strain is wrong under finite rotation. A corotational formulation, then modal reduction in a floating frame, puts flexible parts inside the rigid domain at close to rigid cost. One-way thermal-to-structural coupling (158) is a thermal-strain load on the same mesh.
6. **Aggregates where the saving is.** A fixed-joint assembly is already rigid, and its aggregate is exact and trivial. The value is in freezing sub-assemblies automatically while their joint velocities stay below a threshold, and in composite inertia for reduced-coordinate articulation.
7. **An interactive deformable tier.** "Supported deformable" is a body mode with no owner, and cloth and strands sit behind three packages. Small-step position-based dynamics for cloth, rods and soft bodies, on the CPU inside the Dynamics budget, as the lower tier of the plan's own model-substitution mechanism, with the validated solver above it and the same references for both.
8. **Biomechanics dependencies.** Inverse dynamics, forward dynamics and muscle-force estimation over Hill-type actuators need no nonlinear continuum; only tissue response (182) does. MuJoCo or OpenSim in a worker covers 142 and 179–181.
9. **Scaling.** Rapier's parallel feature is off and physics runs on one thread. Step islands across the admitted pool, and set 3D body budgets now.

---

## 5. Vision items no stage covers

`Workspace.lingua` lists these; the 190 stages do not deliver them.

| Vision item | In the stages | Cheapest route |
|---|---|---|
| "Proteins and cellular automata" | No automata anywhere | The field container of 3.7 with a stencil kernel |
| "The freedom of Minecraft with real world data and tiny, tiny voxels or something better" | Volumes are an optional later extension of caves | The same container, made core |
| "Physics' periodic table" | One mention, in the vision | The across/through table of 3.6 is a first version: one row per domain, one solver |
| "Versions of it, mixed in a same scene, like if 50 % transparency" | Stage 105 is a tabular preview; nothing draws a scenario in the scene | With overlay scenarios (3.1, L.3), draw the occurrences that exist only in the branch with a style flag |
| "Planning a farm in a property" | No sun, water or growth layers | Sun position from J.9 gives sun-hours per plot by accumulating shadows on a raster; flow accumulation on the terrain grid gives where water goes; both are cheap raster passes |
| "From circuits to GPUs" | Electronics ends at a two-layer board, four element types and one 8-bit microcontroller; HDL is deferred (189) | An event-driven interpreter of a synthesised netlist inside the kernel of 3.5 |

Either add stages for these or mark them as outside the plan, so the vision and the sequence agree.

---

## 6. Budgets

Replace the stage-01 profile with budgets the engine can fail, measured on the reference laptop with the shipped release profile.

| Budget | Proposal | Today |
|---|---|---|
| Frames | Each stage's showcase holds ≥ 99 % of frames on time at 60 Hz, and adds ≤ 1 ms of Stage CPU per frame at the median | 94.9–98.3 % in the 1,000-card workload; the plan asks for p95 33.3 ms |
| Input | Press to flip p95 ≤ 33 ms | 19.9 ms; the plan asks for 100 ms |
| Commit | Acknowledged p95 ≤ 5 ms, durable within the journal's 50 ms window | 29 ms median in the scene document; the plan asks for 200 ms |
| Rest | Zero frontend wake-ups; no stage may add a continuous source at rest; resolve the 3-versus-309 backend wake-up discrepancy | 0.73 ms of CPU per second |
| Memory | Relative to the fixture: resident ≤ 4 × decoded source; pools of fixed capacity | 256 MiB and 128 MiB of headroom over a 1.36 MB fixture |
| Workers | A cap per cluster sized to its fixture (kilobytes for a small circuit) | 2 cores and 2 GiB per study |
| Scale | Run every showcase at 10 and 100 times its fixture's counts, to expose linear scans and whole-document work | Nothing is measured above about 2,000 items |
| Geometry | Triangles per frame from the engine's calibration (about 400,000 at 60 Hz on this GPU) | No triangle budget in the plan |

Three housekeeping items: re-take the baseline on the engine (the stage-01 numbers describe the deleted interface in a development build); measure the profile that ships (fat LTO, baseline x86-64), since every figure so far is from `fast` with `target-cpu=native`; and re-measure after the unmeasured changes of 28 November to 2 December.

---

## 7. Order of work

1. **A re-basing stage before 006.** Rewrite the source-owner lists against the engine. Mark as decided what the engine already does (cells, reversed depth, projected-error detail, the splat pipeline, the simplifier, the 120 Hz deterministic physics thread, the journal). Re-run or re-specify the stage 1–5 proofs on the current interface. Re-take the baseline.
2. **The substrate before 006–017**: the store, identity, coordinates, the incremental engine and the sandbox (3.1–3.4, 3.8). Every one of those stages persists or addresses something.
3. **The event kernel at 045**, the network solver at 071 as planned, but native.
4. **A thin scale traversal beside 018–019.**
5. **Split gates that wait on nothing they need**: takeoff counts (after 030); the powered lamp from fabrication export; closed-form density from the job runtime; zero-dimensional chemistry, decay and ephemeris lookup from coupled physics; biomechanics from nonlinear continuum; device physics from thermal–structural coupling.
6. **Make each stage card's check as wide as its task.** Stage 104's check is one reservation race and one retry, while its task is all of F1–F4 and F6.
7. **Fix small inconsistencies the readers found**: the 10,000-Record workload is called "selected", "proposed" and "candidate" in one contract; `Civic` cites 13.W03 where the civic workflow is 13.W02; `Takeoff` cites 11.W05 where the table says 11.W02; stage 190 names parasitic extraction (164) as its earlier capability where it needs AC analysis (183); the CAD contract keeps a research block in `Lince.lingua` authoritative that is no longer in the repository.


### Who builds which stage (2026-12-05)

**Belongs to Codex**: the 50 stages below are independent. Their provider handoffs are either merged into main or not needed, so each can be built in parallel on its own `stage-NNN` branch cut from origin/main. Codex builds them; the Claude swarm builds every other stage. Each stage has a note beside its card that says the same.

- [026 · Use a Park application on a surface](stages/026-use-a-park-application-on-a-surface.md)
- [027 · Play inside a focused native Castle](stages/027-play-inside-a-focused-native-castle.md)
- [029 · Preview a topology edit before committing it](stages/029-preview-a-topology-edit-before-committing-it.md)
- [030 · Edit a chosen group of mesh copies](stages/030-edit-a-chosen-group-of-mesh-copies.md)
- [044 · Enter an object’s available scale and return](stages/044-enter-an-objects-available-scale-and-return.md)
- [046 · Choose the behavior detail of one occurrence](stages/046-choose-the-behavior-detail-of-one-occurrence.md)
- [048 · Play as an object in a temporary trial](stages/048-play-as-an-object-in-a-temporary-trial.md)
- [050 · Edit a periodic crystal cell](stages/050-edit-a-periodic-crystal-cell.md)
- [051 · Open a protein as its own workspace](stages/051-open-a-protein-as-its-own-workspace.md)
- [054 · Trace why a behavior fired](stages/054-trace-why-a-behavior-fired.md)
- [056 · Add a bounded transient visual effect](stages/056-add-a-bounded-transient-visual-effect.md)
- [060 · Keep solid-face references through a rebuild](stages/060-keep-solid-face-references-through-a-rebuild.md)
- [065 · Exchange a building and a linked issue](stages/065-exchange-a-building-and-a-linked-issue.md)
- [068 · Find a board design error](stages/068-find-a-board-design-error.md)
- [074 · Change circuit fidelity during a running event](stages/074-change-circuit-fidelity-during-a-running-event.md)
- [077 · Align a model to measured points](stages/077-align-a-model-to-measured-points.md)
- [078 · Refresh an imported model while keeping local edits](stages/078-refresh-an-imported-model-while-keeping-local-edits.md)
- [080 · Make a composed place walkable](stages/080-make-a-composed-place-walkable.md)
- [081 · Review a new revision of a curated place](stages/081-review-a-new-revision-of-a-curated-place.md)
- [082 · Replace a selected region of a place](stages/082-replace-a-selected-region-of-a-place.md)
- [083 · Move a fragment into a different world](stages/083-move-a-fragment-into-a-different-world.md)
- [085 · Navigate the same scale range in an invented world](stages/085-navigate-the-same-scale-range-in-an-invented-world.md)
- [087 · Find and revisit a place within a city budget](stages/087-find-and-revisit-a-place-within-a-city-budget.md)
- [089 · Take an authorized copy of a hosted place offline](stages/089-take-an-authorized-copy-of-a-hosted-place-offline.md)
- [091 · Drape a registered image on terrain](stages/091-drape-a-registered-image-on-terrain.md)
- [093 · Regenerate a scene while retaining authored changes](stages/093-regenerate-a-scene-while-retaining-authored-changes.md)
- [096 · Watch a feed for a named event](stages/096-watch-a-feed-for-a-named-event.md)
- [098 · Refresh an observed layer periodically](stages/098-refresh-an-observed-layer-periodically.md)
- [101 · Author a repeated material structure](stages/101-author-a-repeated-material-structure.md)
- [102 · Exchange a toleranced manufacturing drawing](stages/102-exchange-a-toleranced-manufacturing-drawing.md)
- [103 · Lay out a corridor on surveyed terrain](stages/103-lay-out-a-corridor-on-surveyed-terrain.md)
- [107 · Reconcile a design change with accepted work](stages/107-reconcile-a-design-change-with-accepted-work.md)
- [110 · Use the refactored desktop as one workspace](stages/110-use-the-refactored-desktop-as-one-workspace.md)
- [112 · Play a run in an opt-in canvas Area](stages/112-play-a-run-in-an-opt-in-canvas-area.md)
- [123 · Edit a firmware program and reload it](stages/123-edit-a-firmware-program-and-reload-it.md)
- [125 · Resolve material properties from an offline evidence pack](stages/125-resolve-material-properties-from-an-offline-evidence-pack.md)
- [127 · Give an Area a physical force law](stages/127-give-an-area-a-physical-force-law.md)
- [128 · Run two physical domains with independent clocks](stages/128-run-two-physical-domains-with-independent-clocks.md)
- [130 · Validate an imported electrical model](stages/130-validate-an-imported-electrical-model.md)
- [131 · Decode a firmware bus transaction](stages/131-decode-a-firmware-bus-transaction.md)
- [132 · Operate a complete programmable device](stages/132-operate-a-complete-programmable-device.md)
- [134 · Derive an oriented effective material property](stages/134-derive-an-oriented-effective-material-property.md)
- [137 · Scale the represented amount independently of the sample](stages/137-scale-the-represented-amount-independently-of-the-sample.md)
- [138 · Observe someone else’s bounded experiment](stages/138-observe-someone-elses-bounded-experiment.md)
- [140 · Interact with shared physics from a lightweight viewer](stages/140-interact-with-shared-physics-from-a-lightweight-viewer.md)
- [141 · Replace a detailed mechanism with an aggregate](stages/141-replace-a-detailed-mechanism-with-an-aggregate.md)
- [144 · Scrub a simulation recording without executing it](stages/144-scrub-a-simulation-recording-without-executing-it.md)
- [146 · Calculate steady heat flow](stages/146-calculate-steady-heat-flow.md)
- [147 · Follow heating or cooling over time](stages/147-follow-heating-or-cooling-over-time.md)
- [148 · Switch a thermal model to a lumped approximation](stages/148-switch-a-thermal-model-to-a-lumped-approximation.md)


### Second split of the remaining stages (2026-12-05)

**Reserved for Codex**: the 28 stages below. Each can be built now; where one depends on another in this list, build them in order on branches that follow each other. The strips are 069 → 070 → 072 → 073, 121 → 122 and 121 → 129, and 052 → 053 and 052 → 055; the rest stand alone. The Claude swarm builds every other stage still open. Each stage has a note beside its card that says the same.

- [031 · Reduce mesh detail while protecting an opening](stages/031-reduce-mesh-detail-while-protecting-an-opening.md)
- [045 · Wire a functional sensor to a lamp](stages/045-wire-a-functional-sensor-to-a-lamp.md)
- [052 · Publish an object with editable controls](stages/052-publish-an-object-with-editable-controls.md)
- [053 · Compose an object’s behavior from events](stages/053-compose-an-objects-behavior-from-events.md)
- [055 · Design an appearance controlled by a parameter](stages/055-design-an-appearance-controlled-by-a-parameter.md)
- [057 · Bind a control to an object action](stages/057-bind-a-control-to-an-object-action.md)
- [058 · Compare two authored object behaviors](stages/058-compare-two-authored-object-behaviors.md)
- [059 · Make a dimensioned solid from a sketch](stages/059-make-a-dimensioned-solid-from-a-sketch.md)
- [061 · Drive a hatch’s travel from its CAD dimensions](stages/061-drive-a-hatchs-travel-from-its-cad-dimensions.md)
- [069 · Export fabrication files for a board revision](stages/069-export-fabrication-files-for-a-board-revision.md)
- [070 · Use a whole board as one functional device](stages/070-use-a-whole-board-as-one-functional-device.md)
- [072 · Light a lamp from a simulated power source](stages/072-light-a-lamp-from-a-simulated-power-source.md)
- [073 · Substitute a cheaper equivalent circuit](stages/073-substitute-a-cheaper-equivalent-circuit.md)
- [075 · Let a device adapt its simulation cost](stages/075-let-a-device-adapt-its-simulation-cost.md)
- [079 · Build a local place from several data sources](stages/079-build-a-local-place-from-several-data-sources.md)
- [084 · Travel from a globe to a local place](stages/084-travel-from-a-globe-to-a-local-place.md)
- [086 · Download a chosen city region for offline use](stages/086-download-a-chosen-city-region-for-offline-use.md)
- [090 · Build a mesh from supplied photographs](stages/090-build-a-mesh-from-supplied-photographs.md)
- [099 · Reconstruct changing geometry from live cameras](stages/099-reconstruct-changing-geometry-from-live-cameras.md)
- [100 · Unfold a sheet-metal part](stages/100-unfold-a-sheet-metal-part.md)
- [116 · Find a wiring discrepancy on a prototype](stages/116-find-a-wiring-discrepancy-on-a-prototype.md)
- [121 · Build a reusable electrical subcircuit](stages/121-build-a-reusable-electrical-subcircuit.md)
- [122 · Run compiled firmware on a simulated device](stages/122-run-compiled-firmware-on-a-simulated-device.md)
- [124 · Assign a physical material directly](stages/124-assign-a-physical-material-directly.md)
- [129 · Drive a mechanical load with a simulated motor](stages/129-drive-a-mechanical-load-with-a-simulated-motor.md)
- [136 · Apply a derived property to a selected object](stages/136-apply-a-derived-property-to-a-selected-object.md)
- [139 · Adopt a changed material in a running physical scene](stages/139-adopt-a-changed-material-in-a-running-physical-scene.md)
- [145 · Calculate elastic deformation of a part](stages/145-calculate-elastic-deformation-of-a-part.md)


### All further coding belongs to Codex (2026-12-05)

From here on the Claude swarm writes no new stages: it only finishes the stages its coders already hold (063, 064, 067, 106, 126, 142, 143), and merges, tests and fixes branches. **Every stage not yet built is reserved for Codex**, including the deferred study methods below. They stay deferred until the specific method is selected and its reference data and limits are pinned, which Codex records in each stage's note. Each has a note beside its card that says the same.

- [149 · Minimize a bounded molecular structure](stages/149-minimize-a-bounded-molecular-structure.md)
- [150 · Observe motion in a molecular sample](stages/150-observe-motion-in-a-molecular-sample.md)
- [151 · Inspect an electronic-structure result](stages/151-inspect-an-electronic-structure-result.md)
- [152 · Compare a molecular reaction result](stages/152-compare-a-molecular-reaction-result.md)
- [153 · Evaluate a folding observable](stages/153-evaluate-a-folding-observable.md)
- [154 · Evaluate a history-dependent material law](stages/154-evaluate-a-history-dependent-material-law.md)
- [155 · Inspect failure under a selected material model](stages/155-inspect-failure-under-a-selected-material-model.md)
- [156 · Evaluate one manufacturing process](stages/156-evaluate-one-manufacturing-process.md)
- [157 · Evaluate a civil ground-response case](stages/157-evaluate-a-civil-ground-response-case.md)
- [158 · Apply a temperature field to a structural study](stages/158-apply-a-temperature-field-to-a-structural-study.md)
- [159 · Run a two-way thermal and structural study](stages/159-run-a-two-way-thermal-and-structural-study.md)
- [160 · Inspect a bounded fluid-flow result](stages/160-inspect-a-bounded-fluid-flow-result.md)
- [161 · Inspect a bounded acoustic response](stages/161-inspect-a-bounded-acoustic-response.md)
- [162 · Show heat produced by a simulated circuit](stages/162-show-heat-produced-by-a-simulated-circuit.md)
- [163 · Feed a temperature change back into a circuit](stages/163-feed-a-temperature-change-back-into-a-circuit.md)
- [164 · Measure a circuit’s layout parasitics](stages/164-measure-a-circuits-layout-parasitics.md)
- [165 · Inspect an electromagnetic field on a device](stages/165-inspect-an-electromagnetic-field-on-a-device.md)
- [166 · Evaluate a semiconductor device characteristic](stages/166-evaluate-a-semiconductor-device-characteristic.md)
- [167 · Inspect the result of a modeled fabrication step](stages/167-inspect-the-result-of-a-modeled-fabrication-step.md)
- [168 · Inspect a chemical equilibrium result](stages/168-inspect-a-chemical-equilibrium-result.md)
- [169 · Inspect the time course of a chemical model](stages/169-inspect-the-time-course-of-a-chemical-model.md)
- [170 · Compare a multiphase transport result](stages/170-compare-a-multiphase-transport-result.md)
- [171 · Observe a calibrated growth model](stages/171-observe-a-calibrated-growth-model.md)
- [172 · Inspect a reference radiation-transport result](stages/172-inspect-a-reference-radiation-transport-result.md)
- [173 · Track a reference inventory through time](stages/173-track-a-reference-inventory-through-time.md)
- [174 · Inspect a coupled power and heat reference](stages/174-inspect-a-coupled-power-and-heat-reference.md)
- [175 · Locate a body at a specified epoch](stages/175-locate-a-body-at-a-specified-epoch.md)
- [176 · Run a bounded astronomical dynamics study](stages/176-run-a-bounded-astronomical-dynamics-study.md)
- [177 · Simulate an attached garment](stages/177-simulate-an-attached-garment.md)
- [178 · Simulate a strand attached to a rig](stages/178-simulate-a-strand-attached-to-a-rig.md)
- [179 · Estimate joint loads from a measured motion](stages/179-estimate-joint-loads-from-a-measured-motion.md)
- [180 · Predict motion for a specified articulated model](stages/180-predict-motion-for-a-specified-articulated-model.md)
- [181 · Estimate a supported muscle force](stages/181-estimate-a-supported-muscle-force.md)
- [182 · Measure a simulated tissue response](stages/182-measure-a-simulated-tissue-response.md)
- [183 · Measure a circuit’s AC response](stages/183-measure-a-circuits-ac-response.md)
- [184 · Estimate noise over a frequency band](stages/184-estimate-noise-over-a-frequency-band.md)
- [185 · Inspect the spectrum of a captured signal](stages/185-inspect-the-spectrum-of-a-captured-signal.md)
- [186 · Pass a saved audio signal through a circuit](stages/186-pass-a-saved-audio-signal-through-a-circuit.md)
- [187 · Use live audio with a simulated circuit](stages/187-use-live-audio-with-a-simulated-circuit.md)
- [188 · Run firmware for another MCU architecture](stages/188-run-firmware-for-another-mcu-architecture.md)
- [189 · Use an HDL-defined digital part](stages/189-use-an-hdl-defined-digital-part.md)
- [190 · Inspect a bounded RF circuit response](stages/190-inspect-a-bounded-rf-circuit-response.md)

**Reserved for Claude** (being coded by the Claude swarm now; Codex must not start them): 063, 064, 067, 106, 126, 142, 143. Each has a note beside its card. **Codex stages that must wait**: 162 waits for 075; 177 waits for 142 (with 038 and 039); 179 waits for 142 (with 038, 039 and 040). Their notes say so.

---

## 8. What to keep

These are right, and none depends on the mechanisms I propose replacing.

- One identity across flat, spatial and pinned views; content identity separate from presentation.
- Five independent choices in place of one fidelity scale: appearance, loaded structure, behavior model per domain, numerical settings, active scope and budget.
- One representation per purpose; a representation is "never promoted to a stronger purpose because it looks convincing".
- Unknown is never zero: eight distinct states for a missing value.
- Amount is not population: five separate counts, never amount × Avogadro.
- One writer per governed output, with epochs that fence a superseded writer; no automatic failover.
- Demand as counted leases, released after the last consumer.
- Preview is not commit; the last accepted result survives every failure.
- Ambiguity blocks a consumer instead of guessing a successor.
- Peers receive evaluated artifacts instead of re-evaluating them.
- No raw video is stored; pixels, metadata and remote processing are separate grants.
- A view grant lends no credentials, compute or desktop control.
- Each scientific claim carries its own reference and validity range.

---

## 9. What I did not verify

- Nothing was built, run or measured. Engine figures are quoted from the crates' `HANDOFF.md` and `DECISIONS.md` files of 24–27 November. Every statement about behavior beyond about 2,000 items is extrapolation.
- Crate and program statuses come from a web search on 2026-12-03. They establish that a project exists and what its page says, not its maturity: `arris`, `brepkit`, `monstertruck`, `prollytree`, `prolly-map`, the RP2040 and RISC-V emulators, the wgpu splat viewers, Brush, `anise`.
- Licences need checking against the exact versions before adoption: OCCT (LGPL with an exception), IfcOpenShell (LGPL), simavr (GPLv3), Gmsh (GPL), LAMMPS and Open Babel (GPL-2.0), OpenMVS and OpenDroneMap (AGPL), microCAD (AGPL), the VGGT weights, any machine-learned potential.
- Byte and time estimates I give for proposed structures (bytes per occurrence, per vertex, per presence sample; "few thousand lines") are estimates, not measurements.
- I did not read `Lince.lingua` beyond what the workspace Records quote from it.

---

## Sources

Plan and code: the Records beside this file; `crates/*/HANDOFF.md`, `crates/*/DECISIONS.md`; `institute/fixtures/workspace/`.

Web (searched 2026-12-03):

- [opencascade-rs](https://github.com/mkovaxx/opencascade-rs) · [truck](https://github.com/ricosjp/truck) · [Fornjot](https://github.com/hannobraun/fornjot) · [arris](https://docs.rs/crate/arris/0.8.0) · [brepkit](https://github.com/andymai/brepkit)
- [prollytree](https://docs.rs/crate/prollytree/0.4.1) · [prolly-map](https://docs.rs/crate/prolly-map/0.7.0)
- [faer sparse module](https://docs.rs/crate/faer/0.24.0/source/src/sparse/linalg/mod.rs) · [rivrs-sparse](https://docs.rs/crate/rivrs-sparse/0.1.0)
- [Rapier](https://github.com/dimforge/rapier)
- [Wasmtime: interrupting execution](https://docs.wasmtime.dev/examples-interrupting-wasm.html) · [Wasmtime proposals](https://docs.wasmtime.dev/stability-wasm-proposals.html)
- [wgpu-3dgs-viewer](https://docs.rs/wgpu-3dgs-viewer) · [Brush](https://github.com/ArthurBrussee/brush)
- [ANISE](https://github.com/nyx-space/anise)
- [picoem (RP2040 and RP2350 emulators)](https://awesome.ecosyste.ms/projects/github.com%2F0x4d44%2Fpicoem) · [rsemu](https://docs.rs/crate/rsemu/0.0.4)
- [fenris](https://docs.rs/crate/fenris/latest)
- [salsa](https://docs.rs/salsa/=0.28.6/) · [Durable incrementality (rust-analyzer)](https://rust-analyzer.github.io/blog/2023/07/24/durable-incrementality.html)
- [OGC 3D Tiles](https://www.ogc.org/standard/3DTiles) · [etiles](https://docs.rs/crate/etiles/latest/features)
- [manifold-csg](https://docs.rs/manifold-csg)
- [UMA: universal models for atoms](https://arxiv.org/pdf/2506.23971v2) · [AceFF](https://arxiv.org/html/2601.00581)
