# Dynamics — hand-off

The physics thread of the interface core (`02f` Part 12, `04c` C10 and C13, `05g` §1–6,
`05z`; requirements R24–R27 and R40–R49). One world per workspace, stepped at a fixed 1/120 s on
its own thread; cards are rigid bodies; Areas of Influence apply forces, sorting, scale,
immunity and Record triggers; the relation view's graph layout; batches settled "after physics"
before cards are shown; static colliders of spatial worlds. Every choice where the design left a
gap or where this crate departs from it is in [`DECISIONS.md`](DECISIONS.md) (D-01 … D-58); this
file does not repeat them.

## Where it sits

- **`lince-wire`** (owned by Stage · shell) is the contract: `DynCmd` in (from the Stage, Content
  and the Program), `DynEvent` to the Stage, `DynContentEvent` to Content, and one
  `PoseSnapshot` per tick through the exchange slot (`snapshot_slot`, newest wins; a snapshot the
  reader skipped is merged into the next, `merge_unread`). Types this crate needs from the wire
  go through `main`; meanwhile a local stand-in (today: `statics.rs`).
- **The Program** (`crates/interface/src/physics.rs`) spawns the thread from `DynamicsEnds`
  (`Links::from_wire`, plus a second command source).
- **The Stage** drives it for graph arrangements (`crates/stage/src/stage/cards.rs`: owner Area,
  `SettleBatch` for `SpawnMode::AfterPhysics`, `SetLinks`, `Hold`/`Release`, `Resize` on natural
  sizes) and reads snapshots in compose (`compose.rs`, `sample_dynamics`).
- **Content / components** get Record-trigger change requests and send receipts
  (`crates/components/tests/dynamics.rs`).

## Modules

| Module | What |
| --- | --- |
| `thread.rs` | the thread: routing, the 120 Hz grid, ≤ 2 catch-up steps, one snapshot per tick, batches in 8-step slices between ticks, park when all worlds rest, `LINCE_DYNAMICS_TRACE` (D-36), `replay` |
| `world.rs` | one workspace: bodies, held bodies, Areas, layouts, batches, triggers, statics; `World::step`; restart counts by R49 cause |
| `engine.rs` | one interface, two engines (D-27): rapier3d-f64 (spatial worlds, turned cards, static colliders) and the planar engine |
| `plane.rs` | the planar engine for flat workspaces of unturned cards (D-29, D-33): kept pair list, speculative warm-started contacts, split-impulse recovery, islands |
| `graph.rs` | R49's layout laws, the kept neighbour list (D-32) |
| `areas.rs`, `geom.rs`, `triggers.rs` | Area laws, geometry, Record triggers as a pure decision |
| `statics.rs` | static collider shapes from World's model (D-35); the engine meets height grids at its own resolution (D-51) and builds the canvas plane's ground (D-52) |
| `src/bin/h1.rs` | H1 bench (`dynamics-h1`) |
| `src/bin/view.rs` | the relation view as the Stage drives it, real thread in real time, time to rest (`dynamics-view`); `--world-only` runs the same on a `World`, deterministic, with `--open`, `--drag`, `--global-heat`, `--converge`, `--diag` and tuning flags |
| `src/bin/spatial.rs`, `src/bin/spatial/piles.rs` | cards settling in a room of static colliders on rapier (`dynamics-spatial`): the bench's room; the machinery (`piles.rs`) is shared with `dynamics-rooms` |
| `rooms/` (package `lince-dynamics-rooms`) | the same bench in the product's room (`dynamics-rooms`): the H2 fixture's World turned into static colliders by the Stage's own sender (`lince_stage::scene::statics::StaticSet`, behind `Stage::set_colliders`), each model mesh at the level its instance's scale asks for (World's `ModelMesh::collision_for`, f8f3570d; `--fine-models`: the finest, as rounds 1–6 measured the room). A package of its own so that lince-dynamics never names the renderer (the coordinator). Moving `StaticSet` into lince-world: dropped by the coordinator (27 November: not worth touching render's code; it speaks `lince_wire`) |

## Made by Stage · shell under main's one-off (26 November, while Dynamics is paused)

- `src/thread.rs`: `DynEvent::Removed { rows }` (shell's DS-67). The rows of every `RemoveBody` a
  world applies from its inbox (only rows `row_world` held reach an inbox) are collected and sent,
  with the events, after the publish block of the next iteration that stepped. That iteration's
  snapshot was drained after the worlds dropped the bodies (`drain_changed` skips rows a world no
  longer holds), and an unread one was merged into it without rows no world holds — so no snapshot
  taken after the event names those rows until an `AddBody` at the row. The Stage gives a graph
  card's row back only then. Test: `tests/thread.rs`
  `a_removed_body_is_announced_and_no_later_snapshot_names_its_row`.

## Showoff parity (29 November)

The owner's order: the Showoff workspace's pebbles behave as the old ones (`.agents/parity/old/showoff/`).
The old physics (avian3d, 120 Hz, damping 4, mass 1, `strength × min(d / r, 1)`, friction 0.5,
sleep below 0.5 units/s for half a second) is the same model as this crate's; the one parameter
that differed in flat worlds was the friction (0.3): now `Tuning::flat_friction` = 0.5 (D-59).
`tests/showoff.rs` holds the playground against the old capture's positions. The sleep speed stays
2 units/s (D-59 says what 0.5 would cost). Run: `cargo test -p lince-dynamics --test showoff`.

Its 3D pieces (29 November, the Program's files): the WGSL Square shows the old mesh effect from a
Record made with the workspace (`driver/showoff.rs`; on a flat canvas the mesh's picture over the
item, `effects/mesh/flat.rs`), a model on a flat canvas shows from above (`model_picture.rs`), the
workbench note is a Room with the bracket its member, the gravity note stands 80 above the canvas.
Last leftovers: on a flat canvas the mesh's picture moves with the time as the old (its bands and
its shape): drawn again on a worker from the mesh made ready once (`lince_world::effect::mesh::
Prepared`: stages parsed once, the generated triangles kept, each distinct vertex evaluated once:
4.0 ms a time for the Showoff's sphere in release, against 26 ms for a whole build), its pixels
sent to the picture's slot (`World::set_image_pixels`), only while the picture shows, about 10
times a second at 100 % and 4.5 at 45 % (`effects/mesh/flat.rs`); no GPU path. The Square's
caption is the old 14 px label at its top left (a text area with its own size), and its fill the
Sand background again (a picture with transparent parts no longer has its average colour under
it).

**On the GPU since 1 December** (the Stage's DR-117, gate `mesh-motion`): the moving mesh is built
once; its stages become one GPU program whose only input that changes is the time
(`lince_world::effect::mesh::gpu`, a *recipe* the Program writes and the Stage's workers compile).
On a flat canvas the Square's picture is an embedded effect image the GPU draws (a depth-tested
draw of the mesh's triangles, `gpu/world/effect/mesh.rs`) at a moving mesh's rate while in view; in
3D its body's vertices are written by a compute pass and copied into the World's arena before each
frame that sees it (`gpu/world/motion.rs`, `stage/spatial/motion.rs`). No CPU work per frame; the
CPU path stays for the gate closed or stages the GPU cannot run (a loop, two texts naming one
thing). The picture's camera is now the old preview's (`description/shader/spatial.rs` at
51684cbe: perspective, 45° vertical over the box's height, from `(1.4, 0.9, 1.7)` at five times
the extent), on the CPU and the GPU alike: the mesh had drawn about 10 % too large. The gate is
open by default since 2 December (lavapipe and the Intel GPU, no hang; Stage HANDOFF "Gated GPU
paths"). The picture and the body are drawn at the CPU picture's rate (`moving_rate`, about ten
a second at full size), not every frame.

## State (27 November, round 7)

What round 7 changed (decisions D-57, D-58; figures: DECISIONS.md "Round 7 measurements"):

- **D-56 measured in quiet holds** (holds A, B; five seeds): the bench room's 2,000 cards rest at
  5.97 s [5.36–7.12] (3.50 s of steps), the H2 room's 500 at 5.36 s [4.50–7.13] (4.94 s), its
  2,000 at 15.82 s [13.38–18.05] (34.8 s [32.4–37.8]); none left the world; 0.000 ms/s at rest on
  the real thread. On the real thread one seed of H2's 2,000 never rested within 90 s: the bench's
  2,064 commands overflow the 1,024-command ring, about 1,040 cards arrive a couple of ticks late,
  and that outcome churned (a creep tail on the hills, D-58).
- **The H2 fixture's models gave physics their finest level** (298,394 triangles, not DW-16's
  2 units): `ModelAsset::from_parts` chose it at 0.02 mesh units, right only for meshes in metres
  at 100 units a metre. Fixed under main's one-off in World (f8f3570d, World's HANDOFF): the
  coarsest level within 2 world units after the instance's scale (37,298 triangles in H2).
  `dynamics-rooms` takes that level by default; `--fine-models` measures the old one.
- **Where the landing's time goes**: rapier 0.36 never starts its CCD stage timer, so the
  profile's phases missed the time-of-impact pass; `World::phases` now reads it, with the update
  stage, the constraints collection and the solver's manifolds and points. With the fine models
  CCD was the landing's largest phase (55 of 83 ms a step at 500 cards).
- **D-57, a safety net under the ground**: a free card two slabs below the lowest surface the
  world stands on is put back on top of whatever lies at its place. `World::lifted`.
- **D-58, piles settle in a third of the time**: in spatial worlds two cards meet at 60 Hz
  (rapier's 30; a card and a fixed body: 60) and a card still for a quarter second (0.5) sleeps.
  Over five seeds (hold C; before/after on one binary): the H2 room's 2,000 cards rest at 4.59 s
  [4.00–5.22] instead of 14.90 s [13.71–16.83], 9.86 s of steps instead of 26.89 (−63 %); arriving
  in two parts (the ring's pattern) 4.83 s [4.62–6.15] instead of 14.62 s [10.63–30.01]; H2's 500
  2.77 s instead of 4.90 (−14 % CPU); the bench room's 2,000 2.95 s instead of 5.97 (−38 %); none
  left the world. On the real thread (hold D): H2's 2,000 settle at 12.10 s [11.77–13.70] instead
  of 32.83 s [27.37–41.92], 10.33 s of thread CPU instead of 26.63, 850 late ticks instead of
  2,065; the bench room's 2,000 4.98 s and 2.85 s of CPU instead of 7.47 s and 5.03; H2's 500
  3.90 s, 2.35 s (their landing, unchanged, keeps their 111 late ticks); 0.000 ms/s at rest in
  every run. The landing is now most of what a big drop costs (open questions).
- Tried and left out (exploratory, D-58 lists them): two solver substeps, friction 0.5, sleeping
  under load, 90/120 Hz, static contacts at 120 Hz, a 1 s wide still test, a quiet period for
  woken sleepers (the churn is creep, not squeeze; the knob was removed), grid tolerance 4, CCD off.

## State (26 November, round 6)

What round 6 changed (decisions D-51 … D-54; figures: DECISIONS.md "Round 6 measurements"):

- **The product's room: its spikes and its endless fall** (D-51, D-52). `dynamics-rooms --diag`
  showed both causes. (1) The 25 terrain tiles (65 × 65 heights, 8-unit cells) were the cost:
  rapier tests a card against every triangle under its box; at the landing of 500 cards it ran
  311,968 tests against the grids and kept 107,696 contact points from them (cards: 3,889; boxes
  285; model meshes 661). Now a grid is met at the coarsest power-of-two stride within
  `Tuning::grid_tolerance` (2 units) of the full grid: 19,714 tests, 8,485 points. (2) The room
  never rested because cards slid off the terrain block or into the gap between the room and the
  hills and fell for ever (34 of 500; 168 of 2,000 within 8 s): the Stage sent no ground outside
  the tiles. Now every spatial world stands on the canvas plane z = 0, built by the engine as
  boxes that give way to the height grids and to floors lying on the plane, rebuilt once before
  the next step by a sweep; a grid set under cards lifts the buried ones onto it.
- Measured (hold 1, two runs, capped compilers present): 500 cards in the H2 room rest at 5.66 s
  (before: never), 0 leave the world, steps after the landing p99 3.16 ms (12.5), the real thread
  0.000 ms/s at rest. 2,000 cards never rested (steps after the landing 25 ms, p99 35; the
  profiled build: solver 12.6 ms, narrow phase 7.3, about 24,000 awake card pairs at 30 s): a
  churn of wakes, fixed by D-56 (below).
- **Movers must travel 8 units** (D-56): a sleeper woken inside a pile was squeezed out of its
  neighbours' overlaps, counted as going and woke its own neighbours — about 1,100 wakes a second
  for ever. Over five seeds (exploratory): the H2 room's 2,000 cards rest at 15.8 s [13.4–18.1]
  (never before), its 500 at 5.4 s [4.5–7.1] (6.7 [6.1–10.2]), the bench room's 2,000 at 6.0 s
  [5.4–7.1] (10.3 [7.8–13.5]); none leaves the world; the real thread 0.000 ms/s at rest.
- Agreed with World (the 3D workstream), landed in 09c2e20d (DW-16): a records World sends
  Dynamics every tile of its field whatever the camera looks at (until then a tile the camera
  left was removed after 2 s and the cards on it lost their ground), and model meshes at their
  coarsest level within 2 units instead of level 0. H2 and hand-built worlds keep the drawn tiles;
  `dynamics-rooms` seeds the coarse model levels as the Stage does (`--fine-models`: level 0).
- **The landing's poses** (D-53): a world whose last step took longer than half a tick takes one
  step per wake, and each step publishes its snapshot — the same simulated time, about twice the
  poses the Stage samples during a big landing (was: two steps, one snapshot).
- **A card growing into a dynamic neighbour on a spatial floor pushes it** (D-54): past the
  slab's 16 units rapier parted the two across their thickness (overlap 190); growth now slows as
  it presses (to a fifth at ¾ of the slab): overlap under 15, the neighbour pushed clear.
- Benches: `World::census` (the narrow phase by what a card touches: pairs, convex tests,
  touching tests, points), `World::phases` with the feature `profile` (rapier's own timers: broad
  and narrow phase, islands, solver, CCD; Cargo.lock lists web-time under rapier for it); the
  spatial benches count the cards that leave the world (`fallen`), report the steps after the
  landing (`--landing`, 2 s), and with `--diag` print the census and each fall's trail; the
  profiled build reports the phases and census of every step longer than a tick;
  `--without boxes,meshes,grids`, `--grid-tolerance T`, `--no-ground`.

## State (26 November, round 5)

What round 5 changed (decisions D-49, D-50; figures: DECISIONS.md "Round 5 measurements"):

- **Spatial piles come to rest** (D-49): in spatial worlds a card at rest sleeps on its own,
  out of rapier's simulation (its body disabled, a fixed stand-in collider in its place: no
  island, nothing per step), until something really moves against it. Still is net motion
  (centre within 2 units, turn within 3°, for 0.5 s; or 8 units and 15° for 2 s, for jams that
  tremble); still neighbours fall asleep together; held cards and cards going somewhere faster
  than 25 units/s wake the sleepers within reach before the step that reaches them; a woken card
  wakes nothing until it moves; commands and supports that go wake too. Static meshes and height
  grids fix their internal edges.
- Measured (quiet, three runs): 2,000 cards rest at 10.28 s simulated (round 4: never, 8.38 ms a
  step for ever), settling mean 3.31 ms (p50 0.97, p99 16.1), 4.08 s of steps in all; on the real
  thread 4.71 s of CPU until the settled snapshot, then **0.000 ms per second**. 500 cards rest
  at 3.2 s (0.37 s of steps). A drag through the rested 2,000 costs 0.46 ms a step (160 cards
  wake) and rests 4.36 s after the drop.
- Benches: `dynamics-spatial` reports cards awake over time (`series`), `--diag` (what keeps
  moving and where, what goes more than 2 units in 0.1 s), `--drag S`, `--thread` (CPU per second
  at rest); `--friction`, `--no-lone`, `--wake-speed`; its machinery is `src/bin/spatial/piles.rs`.
  `World::lone_seen` reports lone sleep's movers, wakes, sleeps and time.
- Scripts: `measure.sh` runs measured runs in the high-weight scope and copies each binary's tree
  file; `keep-bin.sh` keeps a binary with its tree; `build-snapshot.sh <rev> <name>` builds
  measured binaries from a clean `git archive` snapshot (outside `target/`).
- **A card resized on rapier gets a new collider** (D-50): rapier kept a reshaped collider's
  pairs with their old contacts, so a growing card grew through its neighbour (199 units); now
  it pushes it (about 12 units of overlap while growing, none after) on flat rapier worlds and,
  for a pinned growing card, on spatial ones. The bodies test runs on rapier again.
- **The bench in the product's room** (`dynamics-rooms`, package `lince-dynamics-rooms`, a
  member since round 5): the H2 fixture's 64 static colliders exactly as the Stage sends them
  (`StaticSet::sync`; 298,394 mesh triangles: the models' finest level). Exploratory (machine
  busy, single runs): 500 cards never rest within 30 s, step p50 0.05 ms but p99 128 ms, max
  205 ms; 2,000 cards (24 layers deep in a 1,600 × 1,200 room) 88.8 ms a step, p99 419. Not the
  models: with `--model-triangles 3000` or `30000` (the fixture's budget; 300,000 by default)
  500 cards still spike (p99 91–93 ms, max 128–130) and still do not all rest (95 % asleep at
  7.8 s with 3,000). The suspect, unverified: the terrain — 25 tiles of 65 × 65 heights with
  8-unit cells, so a card lying on a hill covers about 1,800 of a grid's triangles, each a
  contact test (round 5's internal-edge fix makes each dearer). Next: `--diag` in this room
  (which part restless cards are on, the step time by phase), then a coarser grid for physics
  or a cheaper card-grid contact.
- Confirmed on the product: the Program measured the relation view's layout at rest 1,879 ms
  after the drag (round 4's bench: 1.73 s).

## State (26 November, round 4)

What round 4 changed (decisions D-46 … D-48):

- **A batch's links reach it** (D-46, bug): the Stage sends `SetLinks` right after
  `SettleBatch`, and the links never reached the batch's scratch world, so every relation view
  was pre-laid out and settled without its links (round 3's measurements included).
- **The pre-layout runs coarse to fine, with contacts** (D-46, `prelayout.rs`): linked cards
  merged in pairs level after level, each coarse node's box the exact box of its two children
  the clearance apart; R49's forces with weights on the coarse levels (the same kernel,
  `graph::weighted_layout_acc`), exactly R49's on the cards; boxes that overlap push apart
  stiffly; a projection leaves every pair at least a unit apart; a step rule that converges.
- **A batch ends once its cards are still, and they join asleep** (D-46): the physical steps
  after a pre-layout run without the layout, the batch's steps are a maximum, and the world
  rests at the first step after the cards show.
- **Rapier reads overlaps back** (D-47): D-43 holds on both engines.
- **Area forces never push a card past 1,000 units/s** (D-48).
- Benches: `dynamics-view` prints the batch's report (`World::last_batch`) and, with `--json`,
  a summary in `--world-only` mode; `--pre-iterations`, `--pre-coarse` on both modes;
  `dynamics-spatial` takes `--sleep-speed`, `--slab`, `--iterations`.

World-only figures (deterministic; DECISIONS.md "Round 4 figures"), 1,000 cards and 2,000 links
from the Stage's spiral seeds, links sent right after the batch: the cards join with no overlap
beyond resting contacts, settled (they join asleep; the world rests at the first step after),
and a later global restart moves them 83 units on average (round 3: 113, but its layouts never
had their links; round 3's method with the links fix alone: 458, and 1,266 overlaps that never
part). Measured (quiet window, 26 November 03:04–03:10, three runs round-robin against round 3's
binaries; DECISIONS.md "Round 4 measurements"): 1,000 cards shown at 0.117 s (round 3 0.184 s;
round 3 with the links fix alone 0.483 s) and at rest at once (1.083 s; 1.783 s), 0.09 s of
thread CPU (0.23 s); a drag's rest 1.733 s after the release (the same as round 3); 112
product-like cards shown at 0.033 s, rest 1.70 s after the Program's drag.

## State (25 November, round 3)

What round 3 changed (decisions D-39 … D-45):

- **Layout forces integrated within limits** (D-39): at most 4,000 units/s² per card, and never
  past 1,000 units/s from the layout's force (throws, drags and contacts are not limited). The
  size jam's peak speed fell from 15,450 to about 1,100 units/s.
- **Colliders grow at 240 units per side per second** (D-40), and shrink at once; a size, scale or
  Record change holds its neighbours at full heat until the card has grown and 0.75 s more,
  then fades within a second (D-38's Area rate for these causes is gone).
- **Damping rises as a local warmth fades** (D-41), +16/s once cut, until the card sleeps; a
  thrown card is braked with the rest.
- **A sleeper pressed hard wakes** (D-42, bug): a push through sleeping cards built impulses and
  threw cards out at up to 15,800 units/s; now about 1,600 at most.
- **A local warmth fades only once its card is clear** (D-43): overlapping a neighbour by more
  than 2 units, it cools on the Area's rate, so R49's own cooling parts compressed cards first.
  No visible overlap is left (dense open: deepest 0.6 units, was 150), at the cost of rest time.
- **Restarts after a join in the same tick reach the new members** (D-44, bug).
- **A converging batch** (D-45): a graph batch's cards are first laid out on positions alone
  (R49's forces at heat 0.15, the proportions R49's cooling leaves a layout at; up to 300
  iterations, each card stepping along its force by a step of its own), then settled
  physically from heat 0.15. A later global restart (a card or link added) moves 1,000 cards
  113 units on average instead of 1,568; a layout R49 itself ran to rest moves 24.
- Trims: recovery passes visit only the contacts overlapping beyond the slop (results bit for
  bit the same); timers for the planar step's phases (`Seen::{broad,contacts,solve,sleep}_ns`,
  reported by `dynamics-h1`).

Measured (quiet window, 25 November 23:14–23:20, three runs round-robin, against round 2's
binaries; DECISIONS.md "Round 3 measurements"): the size jam rests 14.5 s after the last size
(round 2 in the same window 15.9 s), peak 902 units/s; a thrown drag rests 1.97 s after the
release (2.57 s), dropped 1.75 s; H1 0.762 ms per step, 9.1 % of a core (0.938 ms, 11.3 %), at
2,048 cards 2.374 ms (2.720); showing 1,000 cards: shown at 0.18 s and at rest 1.08 s later
(0.07 s and 0.48 s without the pre-layout: its cost, to fix first); spatial on rapier: 500 cards
0.48 ms per step, 2,000 cards 8.2 ms (the whole 120 Hz budget) and not at rest within 20 s.

World-only figures (deterministic), 1,000 cards and 2,000 links from the Stage's spiral seeds:

| Scenario | Round 2 | Round 3 |
| --- | --- | --- |
| Every natural size within 5 s of showing: rest after the last | 21.5 s (thread: 26.2 s), peak 15,450 units/s | 11.7 s, peak 1,110, overlaps at rest mostly at the slop |
| One card opening (680 × 400) in the batch's layout | — | 3.2 s, no overlap |
| One card opening in a converged (dense) layout | — | 7.6 s, overlaps at the slop only (deepest 0.6) |
| A drag through the cards, dropped | — | rest 1.70 s after the release |

**Root cause found** (and the reason for D-45): the batch's anneal (120 steps from the Stage's
spiral, which gives each card three times its box where R49's balance gives about 1.3) leaves
the layout far from its balance; any long or global heat afterwards — every size arriving, or
R49's global causes such as a card or link added — contracts the whole layout at the speed cap
and compresses the piles.

## State (24 November, round 2)

Built and tested: everything in the table. 44 unit tests and 58 integration tests pass on the
default build (planar engine for flat worlds); round 1 also ran the whole suite on rapier alone
(`--no-default-features --features f64,block-solver`).

Round 2 figures (quiet window, 25 November; `DECISIONS.md` "Round 2 measurements",
`.agents/reports/interface-architecture/measurements/2026-11-25-dynamics-round2/`): H1 0.920 ms
per step (11 % of a core while warm; round 1 2.23 ms); H1 at 2,048 cards 2.68 ms; a drag through
1,000 linked cards moves 92 cards and rests 2.63 s after the release (single heat: 1,000 cards,
11.0 s), 0.65 s of thread CPU (4.44 s); snapshot assembly and merging 0.01–0.02 ms per tick.

Round 2, what changed and why:

- **Layout force pass** (D-32): a neighbour list kept across steps; one root and one division per
  pair; exact law.
- **Planar contacts** (D-33): the old position passes let overlap ratchet up under the layout's
  compression (after H1's drag: 4,211 overlapping pairs, mean 20.6, max 112 units). Now
  speculative contacts, warm-started impulses, split-impulse recovery, in four parts per step as
  rapier's solver iterations; contact axes persist. From the Stage's spiral seeds the end of H1's
  layout has no overlap beyond the slop (rapier 0.4); pairs back at rapier's ~35,000.
- **Rest** (D-34): a batch anneals within its steps and joining carries its heat, so cards
  appear at rest (the Program's real run: the layout rested 0.48–0.50 s after showing); resizes
  and removals of rows still in a batch reach it; a resize to the same size is no change.
- **Local reheat** (D-37, approved, `05u` #39): a card held, moved, resized, rescaled or given
  another Record warms only the cards within its reach and its linked neighbours; global causes
  warm all. A drag through 1,000 linked cards moves about 130 cards instead of 1,000 and costs a
  quarter of the thread's CPU.
- **A drag's warmth fades within a second** (D-38, asked by the coordinator): rest soon after a
  release instead of after R49's 9.6 s; size, scale and Record changes keep the Area's cooling.
- **Jams rest** (D-33): recovery alone keeps a body awake at most half a second and a sleeping
  body wakes only for real motion, so a pile recovery cannot clear sleeps (as rapier leaves it).
- **Static colliders** (D-35): boxes, meshes and height grids on rapier, routed from
  `DynCmd::SetStatic` (wire 2877a285); tested in a world and through the thread's routing.
- **Trace** (D-36): `LINCE_DYNAMICS_TRACE=1`.

## Uncommitted or half-done

- Nothing uncommitted (round 7 ends at its last commit). Round 7's figures: DECISIONS.md "Round 7
  measurements" (holds A–D, five seeds each).

## Build, test, measure

All cargo commands through the shared guard (07 §4); `scripts/cargo.sh` wraps it. Give long
commands a long `timeout`: the guard's waits for other workstreams' locks count against it.

```sh
# From the repository root.
crates/dynamics/scripts/cargo.sh test -p lince-dynamics --release
crates/dynamics/scripts/cargo.sh clippy -p lince-dynamics --all-targets --no-deps
crates/dynamics/scripts/cargo.sh build --release -p lince-dynamics --bins
# Rapier only (every world on rapier):
crates/dynamics/scripts/cargo.sh test -p lince-dynamics --release --no-default-features --features f64,block-solver

# Benches (any heavy run through the run guard):
T=.agents/reports/interface-architecture/tools
B=target/next-dynamics/release
$T/run-guarded.sh dynamics $B/dynamics-h1 [--cards 2048] [--json]
$T/run-guarded.sh dynamics $B/dynamics-view [--resize-window 5 | --no-resize | --open] [--drag 4 [--drop]] [--no-prelayout] [--json]
$T/run-guarded.sh dynamics $B/dynamics-view --world-only [...]   # the same on a World: deterministic, fast
#   --world-only extras: --global-heat (restart the whole layout once at rest: how far it moves),
#   --converge (run the layout to rest first), --diag (how deep overlaps form),
#   --max-acc A --max-speed V --grow G --fade-damping D --hold H (Tuning)
$T/run-guarded.sh dynamics $B/dynamics-spatial [--bodies 2000] [--max S] [--gravity G] [--damping C] [--friction F] \
    [--no-lone] [--wake-speed V] [--diag] [--drag S] [--thread [--after S]] [--json]   # spatial piles (D-49)
#   round 6: [--seed S] (report rest times over ≥ 5 seeds: the tail is chaotic) [--landing S]
#   [--without boxes,meshes,grids] [--grid-tolerance T] [--no-ground] [--mover-reach R] [--corrective V]
$T/run-guarded.sh dynamics $B/dynamics-rooms [--fine-models] [--model-triangles N] [the same options]   # the H2 room
# Phases of each step (rapier's own timers) and the census at slow steps: build with the feature
crates/dynamics/scripts/cargo.sh build --release -p lince-dynamics -p lince-dynamics-rooms --bins --features lince-dynamics/profile
LINCE_DYNAMICS_TRACE=1 <any program running the thread>   # heat, restarts, commands per second

# Measured figures: takes the lock with take-lock.sh (2 minutes after the last release), waits
# for quiet, three runs round-robin with the ambient recorded, holds at most ~19 minutes,
# releases with release-lock.sh.
crates/dynamics/scripts/measure.sh <out-dir> "<what>" label=target/next-dynamics/bins/<binary> [args] -- ...
```

Round 6: `build-snapshot.sh <rev> <name> --release -p lince-dynamics -p lince-dynamics-rooms --bins
[--features lince-dynamics/profile]` keeps `bins/<name>-dynamics-rooms` too; round 6's holds:
`measurements/2026-11-26-dynamics-round6/hold{1,2}/`.

Round 7: `RUNS=1 measure.sh …` runs each configuration once — give each seed its own label
(`h2-2k-after-s3=…/dynamics-rooms --bodies 2000 --seed 3 …`), the seeds being the runs of a figure
(rest times are chaotic: report median [min–max] over ≥ 5 seeds). Round 7's holds:
`measurements/2026-11-27-dynamics-round7/hold{A,B,C,D}/` (the scripts that ran C and D are
`holdC.sh`, `holdD.sh` in the session's scratch: one binary, before and after by flags, round-robin
by seed). New bench options (both spatial benches): `--arrive N --every-ticks T` (a staggered drop,
as an overflowing command ring hands one over: `--arrive 959 --every-ticks 2` is the real thread's
pattern for 2,000 cards with H2's 64 statics), `--contact-hz F`, `--static-hz F`, `--still-time S`,
`--settle-time S`, `--sleep-under-load`, `--no-ccd`; `dynamics-rooms --fine-models` (the old
level) or `--model-error E`. The JSON reports `lifted` (D-57's net) beside `fallen`, and with the
feature `profile` the phases include `ccd` (rapier's time-of-impact pass), `update`,
`constraints`, `manifolds` and `points`.
Copy each measured binary into `target/next-dynamics/bins/` and check its JSON `engine` label
(a pipeline once masked a failed build and measured a stale binary). Measured binaries come from
a clean snapshot of a commit: `crates/dynamics/scripts/build-snapshot.sh <rev> <name>` keeps
`bins/<name>-dynamics-{h1,view,spatial}` with a `.tree` file each; round 5's session:
`measurements/2026-11-26-dynamics-round5/` (`measure.sh` with r4/r5 binaries, 24 runs, 233 s).

## Public API

`spawn(Config, Links) -> JoinHandle<Report>` (`Config { record_log, tuning }`),
`Links::from_wire(DynamicsEnds)`, `local_links()` for tests and tools, `replay(&WorldLog) ->
World` (default tuning). `World::{new, apply(WorldCmd), step, drain_changed, at_rest, pose,
all_poses, stats, restarts, heats, seen, broad_phase, static_counts, collider_half,
extra_damping, tuning, set_tuning}`. `Tuning` (the layout's limits, growth speed, fade damping,
size hold, pre-layout iterations; spatial friction, lone sleep and its wake speed (D-49);
defaults are the constants in `world.rs` and `engine.rs`: `LAYOUT_MAX_ACC`, `LAYOUT_MAX_SPEED`,
`GROW_SPEED`, `FADE_DAMPING`, `OVERLAP_HOLDS`, `PRELAYOUT_ITERATIONS`, `PRELAYOUT_HEAT`,
`engine::FRICTION`, `engine::LONE_WAKE_SPEED`; a change the engine reads rebuilds it),
`limit_layout_acc`, `World::lone_seen` (`engine::LoneSeen`). Round 6: `World::census`
(`engine::{Census, ContactWork}`), `World::phases` (`engine::Phases`, feature `profile`),
`Tuning::{grid_tolerance, spatial_ground, mover_reach, corrective_speed}` (defaults
`engine::GRID_TOLERANCE`, on, 0 = the still distance, `engine::CORRECTIVE_SPEED`),
`engine::grid_stride`, `engine::ground_rects`. Round 7: `World::lifted` (D-57),
`Tuning::{contact_hz, still_time}` (D-58: `engine::SPATIAL_CONTACT_HZ` 60, `engine::STILL_STEPS`
30 steps), `Tuning::{static_hz, settle_time, sleep_under_load, ccd}` (benches; defaults rapier's
60 Hz, D-49's 2 s, off, on), `engine::Phases::{constraints, update, ccd, manifolds, points}`. `WorldCmd` mirrors `DynCmd` per world, plus
`SetStatic`. `Restart` (R49's causes), `StaticShape`, `StaticId`. The wire's dynamics
vocabulary is re-exported. For the Stage: a collider grows at `GROW_SPEED` (240 units per side
per second) if it wants the drawn box to follow it.

## Open questions and known issues

- **Dense layouts rest slowly after a big change**: opening a card in a converged 1,000-card
  layout pushes a wide region; D-43 keeps the cards around it warm until nothing overlaps by
  more than 2 units, which takes about 7.6 s (world-only). Correct, not fast.
- **The size jam** (every natural size within 5 s of showing) rests 11.7 s after the last size
  (world-only, before D-45); Content's spawn at the natural size (coordinator, 25 November)
  removes it on open; Fit-height cards in other Areas only grow (D-40) and have no layout heat.
- **Crushes between a held card and a pinned one** are not covered by D-42: the card has no way
  out and its impulses still build.
- **Showing 1,000 cards** takes the pre-layout about 50–90 ms (round 4; the coarse levels about
  half of it), so they appear later than the 0.07 s goal; 112 cards appear at 0.03 s.
- **2,000 cards in the H2 room never rested** — D-56 (rest 15.8 s [13.4–18.1] over five seeds),
  then D-58 for the creep tails D-56 left (round 7); the analysis, kept: `--diag` showed churn —
  from 3 s to 30 s about 1,800 of 2,000 stay awake while about 1,100 a second fall asleep and are
  woken again, by 20–40 "movers" a step; only 15–27 cards go more than 2 units in 0.1 s. The drop
  builds 84 towers of 24 cards (the room holds 20 drop places, the hills 64). Readings to test
  (the coordinator's hints): a woken card is squeezed out of overlaps built while it was a frozen
  stand-in, shoots out at up to rapier's 300 units/s corrective speed and counts as a mover —
  `Tuning::corrective_speed` (`--corrective`) caps that speed in spatial worlds; and depenetration
  should not make a mover — `Tuning::mover_reach` (`--mover-reach`) makes going a centre travelling
  that far, not the still distance (both knobs in the working tree / round 6's last commit,
  defaults keeping D-49's behaviour). Friction 0.5 alone changed nothing in the first 6 s.
- **On rapier a graph batch's cards join awake** (`a_graph_batch_joins_cold_and_asleep…`, ignored
  on rapier): rapier undoes one body's sleep inside an awake island. Round 6 tried lone sleep's
  stand-ins on flat rapier worlds (`lone_sleep: t.lone_sleep` in `engine_settings`): the batch
  test then passes on rapier, but two body tests fail there (`a_card_that_grows_pushes_its_
  sleeping_neighbours_aside…`, `a_push_through_sleeping_cards_wakes_them…`: a pushed card slower
  than the wake speed meets the next sleeper as a fixed stand-in), so it was left out; it needs
  pushes through flat sleepers to wake them (the planar engine's D-42 rule) first.
- **Render's `StaticSet::seed_mesh` keeps the first arcs seeded per mesh** (round 7, noted by the
  coordinator for render): a model whose largest instance scale grows takes its finer physics
  level only once its mesh leaves and comes back; the H2 proof's statics are built from the finest
  level (not seeded).
- **Creep on slopes near the friction angle** (round 7): friction 0.3 holds slopes up to 16.7°;
  piles on steeper hills slump and creep. D-58 rests cards slower than 8 units/s; faster creep is
  real sliding and goes on until it stops (friction 0.5 measured slower in one seed: not changed).
- **Big islands** (flat worlds on rapier only): an island sleeps only when every body in it is
  still; one restless card keeps a pile awake. Spatial worlds sleep card by card.
- **The bench room's rest time is chaotic in its tail**: 2,000 cards rest at 8.7–15.8 s with the
  ground and 10.3–13.3 s without, for friction 0.2999 / 0.3 / 0.3001 (round 6); compare medians
  or the 95 %-asleep time (5.0–7.0 s), not one run.
- **The first two seconds of a big drop** (D-49; round 7): after D-58 the landing is most of what a
  big drop costs — in the H2 room's 2,000-card drop the first 1.5 s took 6.0 of 9.9 s of steps
  (seed 1, hold C), steps of 30–60 ms while 24 layers land, so the real thread runs late through
  it (Y1: the simulation slows, frames do not). Its phases: narrow phase about half (more triangle
  tests against the statue's and the hills' meshes and grids than card pairs: at 1 s, 30,000 and
  28,000 against 8,800), CCD about a quarter (fast cards swept against fixed colliders; off it
  saves 20 % but thrown cards would cross walls), solver the rest. Left: the models' detail chain
  stops at an eighth of the triangles (`model::LEVELS` = 4), so the statue's 2-unit level is still
  about 15,000 triangles — a coarser physics level (World's) would cut the landing's narrow phase;
  two solver substeps only while landing (two everywhere never rested); a drop staggered in time.
- **A sleeper meets a slow mover as a fixed body**: a card moving slower than 25 units/s (or
  turning in place) does not wake the sleepers it touches (D-49 4.); it stops against them
  instead of nudging them. Real pushes, throws, drops and drags are far faster.
- **A held card stirs its neighbours by up to ~50 units**: a local warmth takes R49's hot
  proportions, so the patch draws in a little (D-43's rejected alternative explains why).

## Next steps, in order

0. **Round 7 (27 November):** done — D-56 measured in quiet holds; the H2 fixture's models' physics
   level (World's f8f3570d, under main's one-off); the landing profiled (rapier's CCD timer);
   D-57 (the safety net); D-58 (60 Hz card contacts, a quarter-second still test: piles rest in a
   third of the time, the staggered drops' churn gone). Item 4, `StaticSet` into lince-world:
   dropped by the coordinator. Next, in order:
   1. **The landing** (see the open questions): it is now most of a big drop's CPU. A coarser
      physics level for dense models (World: the detail chain stops at an eighth), two substeps
      only while many contacts are new, or a drop staggered in time; measure each over five seeds
      in the three rooms (`RUNS=1 measure.sh`, before and after by flags on one binary).
   2. **The appear time of 1,000 cards** (round 6's item 4, unchanged): a trade for the
      coordinator.
   3. Watch the real thread's late ticks during a big landing once the Program drives spatial
      worlds (D-53 keeps the poses flowing; the frames do not wait).

0. **Round 6 (26 November):** done — the H2 room's spikes and endless fall (D-51, D-52, measured),
   the landing's poses (D-53), the growing card on a spatial floor (D-54), the 2,000-card room's
   churn (D-56: movers must travel 8 units). Next, in order:
   1. **Measure D-56 in a quiet hold** (clean snapshot of 66550ab5 or later): the H2 room with
      500 and 2,000 cards and the bench room, five seeds each (`--seed 1…5`; rest times as
      median and range, the coordinator's rule), the steps' CPU to rest, and `--thread` for
      0.000 ms/s at rest. Exploratory figures: DECISIONS.md, "Round 6 measurements" (end).
   2. **The 2,000-card room's landing** costs about 23 ms a step for ~15 s simulated (84 towers of
      24 cards falling); the profiled build after D-56 shows where (solver and narrow phase before
      it: 12.6 and 7.3 ms of 23.5). A cheaper solver configuration while many cards land, or the
      corrective cap under a safety net (next item), are the candidates.
   3. **A safety net under floors and grids**: the ground gives way under a room's floor box (20
      thick in H2) and under height grids (D-52); with a 20 units/s corrective cap two cards sank
      through the floor and fell for ever. Ground boxes under each footprint, their top a slab
      below its lowest point, would catch them (none fell at the default 300 units/s).
   4. **The appear time of 1,000 cards** (0.1 s → 0.07 s): a trade, measured (DECISIONS.md, end):
      level 0's cap at 60 instead of 100 cuts the batch's work about 45 % but a later restart
      moves the layout 138 units instead of 83. Ask the coordinator; or make level 0 converge
      faster (its contacts pass could ride on the force pass's pair loop, round 4's idea).
   5. Later cleanup: `StaticSet`'s conversion into lince-world (the coordinator).

0. **Round 5 (26 November):** spatial piles rest (D-49). Next, in order: the spatial bench in the
   product's room (`dynamics-rooms`: built and run, exploratory figures above; measure it in a
   quiet hold once model colliders come at a coarse level, with `--model-triangles` meanwhile);
   rapier's growing collider (D-50 done, the spatial dynamic case open); the appear time of 1,000 cards to 0.07 s (round 4's item below); then, if time allows, **the late
   ticks while 2,000 cards land** (about 70 in the first second at 14.6 ms a step against the
   8.3 ms tick; the coordinator's follow-up): options are fewer solver iterations while many
   contacts are new, staggering a big drop, or stepping the landing at a coarser rate as long as
   the poses stay smooth; measure the late ticks and how the landing looks (the pose rate the
   Stage samples). Then the open questions. Later cleanup (the coordinator): `StaticSet`'s
   conversion may move into lince-world, and the rooms package would then drop the Stage.
1. **Round 4 (26 November):** the showing regression is fixed in method (D-46); what remains of it
   is time: 1,000 cards appear at about 0.1 s (goal 0.07 s). Make the coarse levels cheaper
   (fewer iterations where they converge anyway; their neighbour lists are rebuilt often), then
   level 0's iteration (the contacts pass could ride on the force pass's pair loop). After that:
   the spatial piles (item 2), the spatial bench in the product's rooms on render's sender
   (a8513d4e, DR-43: `Stage::set_colliders`), and rapier's growing collider (item 4's rest).
   **Spatial piles (item 2), round 4's sweep** (`dynamics-spatial --bodies 2000 --max 20`, single
   runs while others built, so the step times are only indicative): with the sleep speed at 2, 5,
   10 or 20 units/s, the slab at 32, or 8 solver iterations, about 1,950 of 2,000 cards stay
   awake for all 20 s; none sleeps. The threshold is not what keeps them awake: the cards cover
   the floor twice over and touch into one rapier island, and some never stop — cards slide on
   the ramp (22.6°, steeper than friction 0.3 holds) and off the dome — so the island never
   sleeps. Next: friction and damping for spatial worlds, a pile that sleeps in parts (rapier
   sleeps whole islands; the planar engine's D-33 rules show the kind of rule needed), and the
   bench in the product's rooms on render's sender (`Stage::set_colliders`, a8513d4e; the H2
   fixture's colliders through `lince-world` as a bench-only dependency behind a feature).
2. *(Round 3's list, kept for its reasoning.)* **The showing regression (D-45's cost), first.** Cards now appear at 0.18 s instead of
   0.07 s — the owner's first look at a relation view — and rest 1.08 s after showing instead of
   0.48 s. Goal: first appearance at 0.07 s or better, rest after showing back towards 0.5 s.
   Options to weigh, each measured with `dynamics-view --no-resize [--no-prelayout]` (shown at /
   rest after) and `--world-only --no-resize --global-heat` (how well it converged):
   - a time-capped pre-layout (a budget of a few tens of ms, iterations until it runs out);
   - a parallel pre-layout: positions-only iterations split well across workers (the force pass
     over the neighbour list by ranges of members, then the moves);
   - show the cards at their seeds at once and let the pre-layout converge over the first
     frames (visible motion, but the first look is immediate);
   - in every case, a positional overlap projection in the last iterations (for each listed
     neighbour pair whose boxes overlap, move the movable cards apart along the axis of least
     overlap), so contacts have nothing left to part after the join.
   - ~~Spatial worlds at 2,000 bodies on rapier~~ (done: D-49, round 5). 8.2 ms a step (p99 13.9 ms) fills the whole
   120 Hz budget, and the pile of thin cards (slab 16) never rests within 20 s (500 neither):
   `02f` §12.6's slab-stacking risk, now measured. Candidates, each measured with
   `dynamics-spatial --bodies 2000` (sleep columns fixed after the session): sleep thresholds
   (rapier's angular threshold and time to sleep), solver iterations, contact skin, thicker
   colliders, or an aggregated pile.
   - ~~Static shapes from the Stage~~ (render's sender landed, a8513d4e); the bench in the product's
     room: item 0.
   - ~~Overlap read-back on rapier~~ (done: D-47).
   - H1's random start leaves pairs of cards that began on top of each other locked under the
   layout's compression; a recovery that can switch a deep contact's axis when its own is
   blocked would free them.
   - The broad-phase split between sleeping and moving cards: measured not worth it (7 % of the
   step); only if the step grows elsewhere.

## From Insight, round 2 (28 November; additive, code only, never run)

- `thread.rs`: a `DynCmd::Explain` for a row no world holds a body at is answered at once with `DynContentEvent::Influence` and no lines (`Router::unexplained`), so every query gets its answer.
- The evaluation itself (`Areas::explain`) is unchanged.
