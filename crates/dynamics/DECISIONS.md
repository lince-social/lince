# Decisions taken while building `lince-dynamics`

This crate implements the physics thread of the reference design: `04c-rendering-core.md` C10
("Dynamics sampling", "Dynamics engine settings") and C13 (the relation view's forces),
`02f-dynamics-resources-ops.md` Part 12 where `04*` keeps it, and the worked examples `05g` §1–6
and `05z`. The rules of Areas, triggers and the graph layout start from `01b` R24–R29 and R40–R49;
where the design's judgement is better it is taken and said so here.

Entries marked **gap** record something the design does not cover; **deviation** something done
differently from what it says; **reading** a choice between possible readings; **interim**
something that stands in until a later step.

## Vocabulary and threads

- **D-01 — The contract types were proposed from here and now live in `lince-wire`** (interim,
  resolved). The commands, events, specs and rule types this crate needs were written in the shape
  they would have in `wire` and sent to the coordinator; the Stage workstream added them verbatim
  (`cbc85a06`). The crate now uses `lince_wire::*` directly.

- **D-02 — One thread for every world, one 120 Hz grid, one snapshot per tick** (reading). `02f`
  §12.2 steps worlds in workspace order and publishes per world; `wire`'s `PoseSnapshot` has no
  world field. All worlds step on the same grid boundaries, so one snapshot carries every awake
  world at one simulation time; rows are unique across the canvas. A world that falls more than two
  steps behind skips ahead (Y1: the step never changes size; the simulation runs slower).

- **D-03 — Commands are applied at a world's tick boundary, logged as `(tick, command)`** (design,
  Y2). The thread translates `DynCmd` (addressed by row, Area or world) into per-world
  `WorldCmd`s. A world at rest that receives a command wakes on the next grid boundary (at most
  8.3 ms later). The log plus the initial settings replays the world bit for bit (`replay`;
  tested against a live threaded run whose commands landed on arbitrary ticks).

- **D-04 — Snapshots list every body changed since the reader's previous take; an exchange slot,
  not a ring** (deviation from `04c` C10 "awake bodies only", accepted into `wire`). With
  awake-only snapshots, a reader that skips a snapshot loses the final pose of a body that fell
  asleep in it, and the `settled` snapshot could be dropped by a full ring, leaving the Stage with
  wrong poses. Now: bodies awake during a step, bodies woken during it, bodies moved by commands,
  in ascending rows, sleeping ones with zero velocity; when the Stage has not taken the previous
  snapshot the thread takes it back and merges its rows (rows of removed bodies dropped). Both
  sides do one atomic exchange; nothing waits; no timer runs at rest (Y3).

- **D-05 — Leaving rest is announced with `DynEvent::Awake` before any other event of that turn**
  (design, `wire`). Snapshots do not wake the Stage.

## Bodies

- **D-06 — Engine: rapier3d-f64 0.36.1, single-threaded, SIMD always on, no
  `enhanced-determinism`** (design). In 0.36 the batched 4-lane solver is always on (the `simd`
  switch of older versions is gone). Same-binary determinism holds without `enhanced-determinism`
  (tested: two worlds, 600 busy ticks, bit-identical poses and events). `length_unit` 100: cards
  are hundreds of units, and rapier scales its tolerances by it. The block contact solver (a
  default feature of rapier) is a feature of this crate so H1 can be measured with and without it
  (§H1: it costs nothing here, so rapier's default stays).

- **D-07 — Flat workspaces: translation along z and rotations about x and y locked; rotation about
  z locked unless the workspace opts in; no gravity** (design, `04c` C10).

- **D-08 — In flat worlds on rapier a collider is deeper than it is wide** (gap; since D-30 this
  concerns flat workspaces whose cards may turn). With z locked, two cards
  that overlap by more than the slab depth get a contact whose shallowest axis is z, which the
  solver can never resolve: they stayed overlapped forever (found by a test). The collider's half
  depth is the card's larger half-size plus one unit, so the separating axis is always in the
  plane. Spatial worlds use the slab depth (default 16).

- **D-09 — Groups through a contact-pair hook, not collision groups** (gap). Rapier's collision
  groups are 32 bits; a canvas may have any number of groups. The group is stored in the
  collider's user data; only grouped colliders run the hook. The hook also keeps rapier's default
  of no contact between two non-dynamic bodies, which a hook replaces.

- **D-10 — Held bodies are kinematic; the drag's velocity is the throw** (reading). `02f`
  §12.1 has `Release(row, Vel)`; `wire`'s `Release { row }` carries none. The body is driven to
  the pointer's newest target, at most `max_drag_speed` per step (a pointer jump does not tunnel
  through the cluster; the Stage draws the held card at the pointer itself). On release the
  velocity is the last pointer movement over its interval, zero if the pointer had not moved for
  three steps. `Cancel` (Escape) puts the card back where it was picked up, at rest.

- **D-11 — Forces are accelerations; Area forces do not wake sleeping bodies** (gap). R45 and R49
  give strengths without masses: applied as force = mass × strength, so a card's size does not
  change how it is pulled (mass still matters in collisions). Area forces are added to awake bodies
  only, without waking them, so a card pressed against its neighbours by an attraction can sleep
  (`02f` §12.2: forces for awake bodies). A consequence: a body whose speed under a weak far pull
  stays below the sleep speed (2 units/s) sleeps — a Newtonian pull of 500 is about 1.25 units/s²
  at ten R and moves nothing visible; cutting it keeps a settled workspace free (R26). A warm graph
  layout keeps its members awake (forces with wake), and cooling ends it.

- **D-12 — Sleep is per island** (design; rapier's, and the planar engine's by the same rule, D-29). "A drag wakes only what it touches" holds for
  touching islands: a dragged card wakes the cards it pushes and what they push, nothing else
  (tested on a 5 × 5 grid). The sleep speed is a world setting (2 units/s; `02f`'s "sleep
  thresholds scale with the settle rate" is not needed with the heat, D-17).

- **D-13 — A world is not at rest before one step after any command** (gap). Rapier learns of new
  and changed bodies only when it steps; before that its active set is empty and the world looked
  settled (found by a test).

## Areas

- **D-14 — Membership in spatial worlds: inside the drawn shape and within the Area's depth of its
  plane, on both sides** (reading). R45 bounds a limited reach by "the Area's depth below its
  plane"; for the drawn shape in 3D the description says nothing. Cards may stand above the plane
  in 3D, so the slab is symmetric. To confirm with the owner when the 3D workspace is built.

- **D-15 — Membership changes caused by an Area or by a body appearing are not crossings**
  (reading of R43, "enabling changes nothing for Records already inside; only later crossings
  count"). A card added inside an Area, an Area drawn, moved or redrawn over cards, a filter
  changed: the counts move silently. Only a body's own movement (physics, a drag settled on
  release, a `Move`) is a crossing. Removing a card is not a leaving.

- **D-16 — Record-level membership is kept here** (design: R43). Per Record and Area, the number of
  its cards inside; a Record enters on 0 → 1 and leaves on 1 → 0. While a card is held its
  membership for the rules stays where it was picked up; on release one change from the pickup to
  the final place is settled (`AreaChange { held: false }` for the Stage, a Record move for the
  triggers); while held, per-step previews (`held: true`) go to the Stage for highlighting.

- **D-17 — Scale follows the card's actual place, also while held** (reading). The Stage gets
  `DynEvent::Scale` and applies it to the root; the collider follows at the next step. Previewing
  the scale during a drag shows where the card would land.

- **D-18 — Sorting** (gaps). Pinned cards take no place in the row (they cannot move to it); held
  cards keep theirs, so a drag does not reshuffle the row. The first item is at the negative end of
  the axis (left, or top with y growing downward). Sorted rows are recomputed only when their
  members, sizes, Records or shields change, and the members are woken when a place moves.

- **D-19 — Pausing an Area by repeated crossings stops its forces too** (reading of `05z` §3,
  "is the Area active? enabled, not paused"). The cycle is usually forces pushing a card back and
  forth across a boundary; the pause ends it. A suspension by conflict or by a refused write stops
  only the property changes.

## Triggers

- **D-20 — Triggers run on the physics thread; the writes go to Content** (coordinator's
  decision; `05z` §1 put the rules on Content). Content sends each Area's rules
  (`DynCmd::SetRules`); the physics thread decides with the pure function `triggers::decide` on
  every settled Record move and sends `DynContentEvent::Write` (or `Suspended`, `Paused`). Content
  writes through the ordinary edit path and answers with `DynCmd::Receipt`. A `Write` counts as
  pending from the moment it is sent until its receipt: further crossings of that Record, and any
  crossing once the workspace's limit of waiting changes is reached, are deferred and decided when
  receipts arrive; the cycle limit counts each application when it is sent. A refused write
  suspends the Areas whose rules made it (R22). The decision function touches no physics.

- **D-21 — On leaving, eligibility is "eligible now, or eligible when it entered"** (reading of
  R43, "whether it was eligible while inside"). The pairs that entered while eligible are
  remembered until they leave.

## Graph layout

- **D-22 — Clearance as a soft push, cooling by heat: the product's rules, not the design's
  collider growth and damping** (deviation from `04c` C13, keeping R49). Clearance by grown
  colliders puts every neighbour at the clearance distance into rigid contact, so the solver would
  carry the whole spacing in a settled layout and cards would stop hard; the soft push (stiffer
  relative to the other forces as the layout cools, ∝ √heat) leaves the spacing to the force pass.
  The heat gives a time to rest that does not depend on damping or sleep thresholds: forces are
  exactly zero once it is cut, and the world then rests.

- **D-23 — The clearance push's stiffness is 250 per second squared per unit of overlap** (gap:
  R49 says "proportional to the overlap" without a constant). Chosen so that the band holds against
  moderate compression with a spring of about 2.5 Hz at full heat, stable at 1/120 s. At 60 the
  band gave way entirely under a 1,000-card layout (about 3,000 rigid contacts that never
  declined); at 1,000 contacts fell faster as the layout cooled but the spring rang at 5 Hz. One
  constant, to be tuned by eye with the owner, like the other product thresholds (`04d` §8 #15).

- **D-24 — Repulsion keeps the product's law** (reading). R49's repulsion is normalised by the
  pair's summed half-sizes plus clearance and reaches three times that; the design's linear law on
  the edge gap was a guess. Pairs are found through a uniform grid whose cell is the largest pair
  reach, so only the 3 × 3 neighbouring cells are visited, each pair once, in a fixed order.

- **D-25 — Forces in world axes, positions relative to the Area's default target** (reading). Only
  the target turns with the Area; the forces themselves do not depend on its angle (boxes are
  axis-aligned).

- **D-32 — The layout's neighbours come from a list kept across steps** (round 2: the force pass
  was the planar step's largest cost). Pairs within reach plus a skin of a tenth of the largest
  pair reach are listed through the grid (a Verlet list); the list holds until two members
  together have moved more than the skin, or the members, their sizes or the clearance change.
  Every step each listed pair is weighed exactly, so the forces are R49's whatever the list's age
  (tested against a fresh list and against all pairs). The law is computed as
  R/9 · (3s − d)² ÷ (max(d, s/4)² · d) times the centre line — one root and one division per pair
  — with no branch on the reach (outside it the weight is zero). Barnes–Hut and coarse cells
  were not needed: they approximate the law, and with contacts holding (D-33) the pairs fell to
  the level rapier's layouts have, about 35,000 for H1.

- **D-37 — A local cause warms only the cards around it; each member has its own heat**
  (decision, approved by the coordinator, on the owner's list as a default he can reverse:
  `05u` #39; deviation from R49's single heat, which is today's behaviour, not a requirement).
  A card held, moved, resized, rescaled or given another Record warms itself, the members within
  its repulsion reach and its linked neighbours (a move: around where it was and where it goes);
  the members, links, settings or the Area changing warm every member, as before. Each member's
  forces scale with its own heat (the clearance push with its square root) and cool on R49's
  schedule; a pair of two cold members is skipped; cold members receive nothing and may sleep.
  Why: one dragged card kept all 1,000 cards of a relation view moving, and at full force-pass
  cost, for the drag and ten seconds after it. The alternative is today's single heat.

- **D-38 — A drag's warmth fades within a second** (decision, asked by the coordinator: rest
  within about 1–2 s of a release; deviation from R49's single cooling rate). The heat a card
  held, let go or moved gives the cards around it falls to the cut-off within one second
  (cooling rate ln 100 per second); a global cause keeps the Area's cooling (R49's setting, 9.6 s
  at the default), and so does a card's size, scale or Record changing — those must restore the
  spacing around the card (R25: an opened card's neighbours move away by the growth), which a
  second does not allow. Why: after a drag through 1,000 linked cards, with local reheat alone,
  30–60 cards crept at 16–19 units/s for the rest of the 9.6 s; a dragged card's neighbours only
  need to make way and settle. The alternative is the Area's rate for drags too.
  *Round 3: size, scale and Record causes fade as well, after a hold (D-40); damping rises as a
  local warmth fades (D-41).*

- **D-39 — The engine integrates the layout's forces within two limits: 4,000 units/s² per
  card, and never past 1,000 units/s** (decision, asked by the coordinator: "R49 defines the
  forces; integration limits are the engine's"). R49's laws are computed whole, its own limit of
  100,000 per card included; the engine then adds a member's layout acceleration to its body at
  most `LAYOUT_MAX_ACC`, and the layout's force never takes a card past `LAYOUT_MAX_SPEED` within
  a step: the step's velocity is brought back to the cap along its own direction, so at the cap
  the layout still turns a card, as at a terminal speed; a card already faster — thrown,
  dragged, pushed by a contact — is turned or slowed by the layout, never sped up. With the
  default damping (4/s) the acceleration limit is exactly the one whose terminal speed is the
  cap, so cards ease into it instead of hitting it; the speed limit holds whatever the damping.
  Why: with every natural size arriving within 5 s of showing (`dynamics-view
  --resize-window 5`), deep overlaps met R49's strongest repulsion (43,000 per pair within a
  quarter of the pair's size), links stretched across the batch's unconverged spiral pulled at
  up to R49's limit, and cards flew at 15,000 units/s; piles pressed at up to 100,000 per card
  were crushed past what contacts hold, and the overlaps left kept 953 cards awake for 21 s
  after the heat was cut. Near the layout's balance the forces are well under the limit
  (repulsion at the spacing 700–1,400, links 8 × a few hundred), so the limits change how fast
  the layout moves, not where it rests. Area forces (R45) are the user's settings and are not
  limited. Alternatives: a speed cap alone (piles still crushed: the overlaps stay); a softer
  near field (changes R49's law).

- **D-40 — A collider grows at most 240 units per side per second; a size, scale or Record
  change holds the cards around it at full heat until the card has grown and 0.75 s more,
  then fades within a second** (decision, asked by the coordinator; deviation from `04c` C13's
  "opening a card resizes its collider at the next tick", and from D-38, which kept these
  causes on the Area's 9.6 s). A larger box is reached at `GROW_SPEED`, below the speed at
  which contacts recover overlap (300 units/s), so a card that grows pushes its neighbours
  aside as it grows — R25's "the neighbours move away by the growth" — instead of landing on
  them; a smaller box is taken at once. The layouts see the growing box, so the clearance push
  and the links' rest lengths grow with it. The planar engine counts growth like motion when it
  checks its pair list (no rebuild every step of a growth), and a growing card — a pinned one
  too — wakes the sleeping cards it pushes, as a moving card does (D-33's rule otherwise leaves
  them immovable). The warmth: once the neighbours have been pushed aside, the layout only has to
  rebalance the spacing — 0.75 s at full heat (the link springs, period 2.2 s, damping ratio 0.7,
  settle most of the way) and the fade of a drag (D-38). Rest then comes about 2.5 s after the
  last size instead of 10 s or more. Tested: an opened card's four linked neighbours make room
  with nothing overlapping, and come back near their places when it closes (the coordinator's
  check of D-38's case); a card opening next to sleeping neighbours, pinned or free, never
  overlaps them by more than 4 units. The Stage draws the new size at once; if it wants the
  drawn box to follow the collider, the speed is `lince_dynamics::world::GROW_SPEED`.

- **D-41 — Damping rises as a local warmth fades** (decision by the coordinator). While a card's
  local warmth (a drag, a size change) is held at full heat, or its heat cools on the Area's
  rate, it has the world's damping; as the warmth fades, up to `FADE_DAMPING` (16/s) more, in
  proportion to 1 − heat; once the heat is cut, the whole rise until the card sleeps, and then
  the world's damping again. A card let go moving is braked with the rest (a throw of 300
  units/s glides about a third less far inside a relation view; elsewhere throws are untouched):
  the coordinator's target of rest within 2 s of a release is measured with a throw, and the
  throw's own glide at the world's damping took 1.75 s of it. The half second of stillness
  before sleep is kept: sleeping while cards still move risks visible stops and wake cascades. Why: after a drag's warmth had faded (1 s),
  damping needed about 0.9 s more to bring the last cards under the sleep speed; with the rise
  they are nearly still when the heat is cut.

- **D-43 — A local warmth fades only once its card is clear of its neighbours** (gap; with
  D-40 the coordinator asked that fading early never leave cards overlapping or misplaced). A
  member whose warmth is local and whose card overlaps a neighbour by more than `OVERLAP_HOLDS`
  (2 units) cools on the Area's rate instead of fading, and its damping does not rise; once
  clear, it fades within the second of D-38. R49's own cooling is what parts compressed cards:
  the load falls with the heat, the clearance push only with its square root, so as the heat
  falls the push wins. A fade within a second gave it no time, and with the rising damping it
  froze the compression in place: in the relation view with every natural size arriving within
  5 s, 600–800 pairs overlapped (up to 118 units) when the heat was cut, and stayed. The planar
  engine reports each body's deepest overlap at the end of a step; rapier reports none, so on
  rapier a local warmth always fades within the second. Rejected on the way: keeping the cooled
  layout's proportions for local warmths (the clearance push ∝ heat × 10 instead of √heat, so a
  patch warmed around a drag does not contract against its cold neighbours) — it removed the
  square-root advantage that parts compressed cards, and the size scenario rested 21 s after the
  last size instead of 9.

## Engines (round 3)

- **D-42 — A sleeping card pressed hard by an awake one wakes** (bug fix in D-33's rules). D-33
  leaves a sleeping body immovable in a contact unless its partner really moves; but a card
  pushed into a sleeping one has its own velocity cancelled by that contact in every part, so it
  never counted as moving, and the two contacts' impulses grew part after part — a card pushed
  by a drag into a pile was then thrown out at up to 15,800 units/s when the geometry slipped (a
  drag through a converged 1,000-card layout: 785 cards moved). Now, after the step, a sleeping
  body whose partner's contact impulse would have moved it faster than the sleep speed wakes for
  the next step, and the push goes on through the pile: the fastest pushed card in that drag fell
  to about 1,600 units/s. A card crushed between a held card and a pinned one has no way out and
  is not covered.

- **D-44 — A restart after a membership change in the same tick reaches the new members**
  (bug fix). Layout memberships are brought up to date at the start of a step; a restart applied
  before that — a resize, a setting changed or the Area moved in the tick a batch joined or a
  card was added — found the old member list (empty, for a batch's first cards) and was lost.
  Restarts now bring the memberships up to date first.

## Engines (round 5)

- **D-49 — In spatial worlds a card at rest sleeps on its own, out of rapier's simulation,
  until something really moves against it** (decision, round 5; a gap: D-12 took rapier's sleep,
  which is per island, and `02f` §12.6 named the risk of thin slabs piling up; the owner's "no
  work at rest"). Round 4 measured it: 2,000 cards dropped in the bench's room cover its floor
  twice over, touch into one rapier island, and a few restless cards keep all of it awake —
  8.2 ms a step, for ever. Rapier sleeps whole islands only, and one body put to sleep in an
  awake island is woken again (its invariant), so the rule is this crate's, on rapier, in
  spatial worlds (`Tuning::lone_sleep`, on by default):
  1. *Still.* Rapier never puts an island to sleep (its timer is set out of reach). Each awake
     card keeps the pose it last held still: it is still once its centre has stayed within the
     still distance (the sleep speed times a second: 2 units) of one place and its turn within
     3° of one orientation for half a second (a quarter since D-58) — or, the wider test, within four still distances
     and 15° for two seconds. Its net motion, not its velocity: rapier's own test reads a card
     that vibrates in a jam, or rocks a degree on a pile, as moving, and in the bench's piles
     such cards never rested — first on the terrain, where cards slide into the valleys and
     jam, then everywhere in a pile two cards deep. The wider test bounds the tail: three cards
     leaning on each other on a slope rocked at up to 1.2 rad/s for ten seconds after the rest
     of a 2,000-card pile had come to rest. The planar engine leaves jams the same way (D-33).
  2. *Asleep together.* After each step every still card whose awake partners in touch are
     still too sleeps on its own; still neighbours fall asleep in the same step. A contact whose
     partner stops being dynamic changes its balance (another effective mass, rapier's stiffer
     contacts against fixed bodies: 60 Hz against 30), and a card left awake on a sleeper
     springs by a fraction of a unit — on a stack of two, 3.6 units/s, its farthest point 7.7 —
     which, under the first version of this rule, woke the sleeper again every half second, for
     ever.
  3. *Out of the simulation.* A sleeper's body is disabled and a fixed stand-in with its
     collider takes its place: fixed bodies join no island, and a body inserted as fixed never
     enters rapier's awake list, so a sleeper costs nothing per step. Turning the body itself
     fixed was tried first: rapier keeps a body turned fixed in its awake list for good, and
     every later step pays for it — a drag through a rested pile of 2,000 cost 1.79 ms a step
     that way, 0.66 ms with stand-ins (exploratory, the same binary otherwise). The stand-in
     starts its contacts afresh (no warm start); with neighbours falling asleep together that
     costs nothing measurable.
  4. *Wake.* A sleeper is dynamic again, at rest, when a body really moves within its reach —
     before each step, every held card moving toward its target, and every awake card whose
     farthest point is faster than 25 units/s and whose centre left its still place within the
     last tenth of a second, wakes the sleepers whose boxes meet its own grown by what it moves
     in the step and a unit, so a falling, thrown, pushed or dragged card meets cards that take
     part in the contact from its first step (a held card meets no fixed body at all: rapier
     computes no contact between two bodies that are not dynamic); when a command touches it
     (moved, resized, held, its kind or group, a layout's force); or when what it rests on goes
     (a body removed, moved by a command or shrunk wakes the sleepers around its old box; a
     static collider set or removed, those around it, D-35). Turning or vibrating in place is
     not going, nor is waking: a sleeper woken in a jam vibrates where it is, and when waking
     counted as going, one wake ran through the whole jammed pile (at 2,000 cards about 400
     cards woke and 400 fell asleep every second, for ever). 25 units/s and not the sleep
     test's 4: a neighbour falling asleep or waking stirs a card by a few units per second;
     real motion is far above (one step of free fall: 82 units/s).
  5. *Static meshes and height grids fix their internal edges* (parry's `FIX_INTERNAL_EDGES`;
     two-sided for meshes, whose winding is not known): contacts take the neighbouring
     triangles' normals, so a card does not catch on the edges between flat triangles. Not
     what kept the terrain's cards awake (that was the jams above), but right for every room.
  Friction, damping, slab depth and solver iterations were swept (500 cards, before the still
  test of 1.): none let the pile rest. Friction stays 0.3 (`Tuning::spatial_friction`).
  Figures: "Round 5 measurements".

- **D-50 — A card resized on rapier gets a new collider** (bug fix, round 5; closes D-40's open
  issue on rapier: a growing card did not push the sleeping card it grew into). Rapier 0.36
  kept the contacts of a reshaped collider's pairs as they were: a pair made while two cards
  stood a unit apart kept its old contact, and the box grew through its neighbour — 199 units in
  `a_card_that_grows_pushes_its_sleeping_neighbours_aside_without_landing_on_them`, whether the
  neighbour slept or not, the growing card pinned or not, and the overlap stayed after the
  growth stopped; a neighbour placed overlapping parted normally. Spatial worlds hid it while
  their neighbours slept on their own (a sleeper wakes with a fresh collider, D-49). Now each
  step of a resize replaces the card's collider by one of the new shape (same body, friction,
  groups, hooks): its pairs start afresh. The growing box presses about 12 units into a
  neighbour while it grows at 240 units/s (rapier's soft contacts; the planar engine stays under
  4) and none once grown; the bodies test runs on rapier again (16 units allowed there). Cost:
  a collider removed and inserted per step of growth, about 100 steps per card opened — rapier
  runs only spatial worlds and flat worlds whose cards turn.

## Engines (round 6)

- **D-51 — A height grid is met at the coarsest resolution that stays within 2 units of it**
  (deviation from `02e` §11.2, "Part 12 uses the same `HeightGrid` as a collision height
  field"; measured). In the product's room (`dynamics-rooms`: the H2 fixture's colliders as the
  Stage sends them) the 25 terrain tiles, 65 × 65 heights 8 units apart, cost more than
  everything else together: rapier tests a card against every triangle under its box, one
  convex test and one manifold each, and at the landing of 500 cards it ran 311,968 such tests
  against the grids and kept 107,696 contact points from them, against 3,889 points between
  cards, 285 with boxes and 661 with the models' meshes (24,324 tests); steps reached hundreds of
  milliseconds (`World::census`, `dynamics-rooms --diag`, exploratory). A card is 160–320 units
  across and its slab 16 deep: contacts do not need the drawing's 8-unit cells. Now a grid is
  met at every *s*-th height, *s* the largest power of two that divides both sides' cells and
  leaves every height of the full grid within `Tuning::grid_tolerance` (2 units) of the coarser
  surface, whichever diagonal splits its cells (`engine::grid_stride`). H2's steepest tiles take
  *s* = 4 (17 × 17 heights, 32-unit cells, 1.2 units off at most), flatter ones coarser, flat
  ones their four corners; the same landing ran 19,714 grid tests and kept 8,485 points.
  Neighbouring tiles met at different strides meet with a step of at most the tolerance at their
  shared edge. The wire's `Heights` stay the tile's full grid: the resolution contacts need is
  this crate's choice, not the sender's. A tolerance of 0 restores the full grid.

- **D-52 — Spatial worlds stand on the canvas plane, which gives way to height grids** (gap).
  `01`: "a canvas is an unbounded 2D plane that is also the ground plane of a 3D world"; World's
  colliders always carry that ground (`Colliders::ground`, the canvas plane lifted by the
  terrain's effects; the records' colliders are built with `Some(field)`), but the Stage sends
  Dynamics only the terrain tiles resident for the camera, and nothing for the plane. In the
  H2 room 34 of 500 cards slid off the terrain block's edges or into the gap between the room
  and the hills and fell for ever (at the 19,600 units/s that damping 0.5 leaves under gravity):
  the world never rested and its thread never parked — round 5's "they never fully rest". Now
  the engine of every spatial world holds the plane z = 0 itself: boxes 1,000 deep (nothing
  crosses them in a step) reaching 10¹⁰ units along x and y, covering the plane once except the
  footprints of the height grids it holds (`engine::ground_rects`: slabs between the footprints'
  edges, cut where footprints cover them, neighbours cut alike merged), rebuilt when a grid comes
  or goes (once, before the next step, however many grids a sync brings — World's records send
  16 tiles a job — by a sweep along x, O(n log n), so a field's 4,096 tiles cost little). Over a
  grid, the grid holds the cards, also where it lies below the plane (H2's valley reaches −35).
  The ground also gives way to a level static box whose top lies within 2 units of
  the plane — a room's floor — whose contacts would only double the ground's (in the bench's
  room, 1,350 box pairs instead of 695 at the landing of 2,000 cards). `Tuning::spatial_ground`
  (on). Flat worlds have no ground (no gravity along z).
  A grid set under cards lifts the free cards (not held, not pinned) whose centre lies below its
  surface plus half a slab onto it, at rest and awake: a card that fell to the plane before its
  tile came would otherwise stay buried in the hill, where a grid meets nothing (parry tests
  only the triangles whose boxes meet the card's); the same lifts cards when a field change
  raises the ground under them (lowered ground wakes them, D-35, and they fall onto it).
  The sender (the 3D workstream, agreed 26 November): the tiles a card rests on must stay while
  it rests there, whatever the camera looks at — until now a tile the camera left was removed
  after 2 s. World sends every tile of the field, built on its workers, kept by key whatever the
  render tiles do, nearest the cards first; and model meshes at the coarsest detail level within
  2 units, instead of level 0.

- **D-53 — A world whose steps run long takes one step per wake, each publishing its snapshot**
  (refines D-02; the trade approved by the coordinator, 26 November). While 2,000 cards land a
  step costs about 14.6 ms against the 8.3 ms tick; a late wake took two catch-up steps (29 ms)
  and published one snapshot, so the Stage saw new poses about 34 times a second — every other
  frame at 60 Hz — while the simulation ran at the same reduced speed either way: catching up
  cannot keep the grid when every step is longer than a tick. Now a world whose last step took
  longer than half a tick takes one step per wake (`catch_up_steps`): the thread still steps
  back to back, the same simulated time per second, and every step's snapshot reaches the Stage —
  brief slow motion instead of stutter. Late ticks are counted against one catch-up step then.
  Y1 holds (the step never changes size), and Y2 (the log's ticks are steps, not wall time).

- **D-54 — A card growing in a spatial world slows as it presses into a neighbour** (bug fix;
  closes D-50's open case). Slabs are 16 deep: two coplanar cards overlapping more than 16
  units sideways have their least penetration across their thickness, and rapier parts them
  along z — the growing card was lifted onto its neighbour (or the neighbour onto it) and grew
  through it, overlap 190. Contacts between two dynamic bodies are rapier's softer springs
  (30 Hz, against 60 Hz with fixed ones), so a card growing at 240 units/s per side pressed
  past the slab before the push caught up (a pinned growing card stayed at 12; with slabs 64
  deep the push worked: a probe, 26 November). Now in spatial worlds a growing collider grows at
  `GROW_SPEED × (1 − deepest overlap / ¾ of the slab)`, never below a fifth, so the overlap stays
  under the slab (the test allows 15 of 16) and the neighbour is pushed; a growth that presses
  takes longer (the test allows 3 s for 200 units a side). Half a slab was tried first: a pinned
  card pushing a neighbour then grew at about 96 units/s. A card wedged where nothing can move
  still grows, at a fifth of the speed, and the world rests (tested).

- **D-56 — A card wakes the sleepers it reaches only after its centre has travelled 8 units**
  (refines D-49 4., the coordinator's hint; measured). 2,000 cards dropped in the H2 room
  (84 towers of 24 cards) never rested: from 3 s to 30 s about 1,800 stayed awake while about
  1,100 a second fell asleep and were woken again, by 20–40 "movers" a step, while only 15–27
  cards went more than 2 units in 0.1 s. A sleeper woken inside a pile is squeezed out of the
  overlaps its neighbours made while it was a frozen stand-in, at up to rapier's corrective speed
  (300 units/s): it moved its 2 units in a few steps, counted as going, and woke its own
  neighbours — the churn fed itself. Going is now the centre travelling `Tuning::mover_reach`
  (8 units, four still distances: the wide still test's reach) from where it last counted as
  going; a falling card covers that in 0.04 s, a dragged or thrown one sooner, a squeezed one
  never. One seed: the 2,000 cards rest at 16.5 s (95 % asleep 12.3 s, 0 left the world) instead
  of never. Capping rapier's corrective speed at 20 units/s (`Tuning::corrective_speed`, the
  coordinator's other hint) also stopped the churn, sooner (95 % asleep 7.8 s), but two cards then
  sank through the room's 20-unit floor, under which the ground gives way (D-52), and a slow
  correction fights D-54's push: it stays 300. Figures over five seeds: "Round 6 measurements".

## Engines (round 7)

- **D-57 — A safety net under the ground** (gap; the coordinator's round 7 item 3: no card may
  ever fall through a thin floor at speed). The ground gives way under floors lying on the canvas
  plane and under height grids (D-52), so nothing lay under them: with a 20 units/s corrective cap
  two cards of a pile sank through H2's 20-unit floor and fell for ever (D-56), and a grid has no
  thickness at all. Now, after each step of a spatial world with its ground, any free card whose
  centre lies two slabs below the lowest surface the world stands on — the plane, or the lowest
  floor bottom or grid height the ground gives way to — is put back on top of whatever lies at its
  place (a ray from high above, the first collider it meets, its own box clear of it), at rest and
  still from there (its still place reset: the jump makes no mover). It catches a card pushed
  through a floor or a grid by a pile, one through either at a speed no contact caught, and one a
  command put under the ground. Rapier 0.36 sweeps fast dynamic bodies against fixed colliders
  itself (its CCD, on by default, `Tuning::ccd`): a card thrown at 200,000 units/s — 1,667 units a
  step, 83 times the floor — stops on a 20-unit floor with the sweep, and without it the net puts
  it back within a step (tests: `a_card_through_a_thin_floor_at_any_speed_ends_on_it`,
  `a_card_under_the_ground_is_put_back_on_top`). One threshold for the world, not one per
  footprint: O(awake cards) per step, nothing at rest, and a card under a floor above a deep valley
  elsewhere falls that far, unseen, before it is put back. `World::lifted` counts the cards put
  back; the benches report it beside `fallen` (which must stay 0).

- **D-58 — In spatial worlds two cards meet at 60 Hz, and a card still for a quarter second
  sleeps** (round 7 item 2; confirmed over five seeds in three rooms before it became the default,
  as the coordinator asked). Rapier's soft contacts meet two dynamic bodies at 30 Hz and a body and
  a fixed one at 60 Hz (`IntegrationParameters::contact_softness`, `static_contact_softness`).
  Thin cards piled under their own weight sink into each other on the softer spring — the overlap
  a card carries under the cards above it goes as their number over ω², about a quarter of a unit
  per card at 30 Hz — and the sinking creeps: in the H2 room's hills most awake cards crept at
  4–20 units/s for seconds, D-49's still test read them as moving, and every 8 units (D-56) the
  creepers counted as going and woke their neighbours. When a drop arrived in two parts, as the
  real thread's 1,024-command ring hands a big one over (`--arrive 959 --every-ticks 2`), a tail of
  60–120 awake cards churned from 12 s to 30 s (seed 4), and on the real thread one seed never
  rested (holds A–B). Now two cards meet at 60 Hz, as a card meets a fixed body
  (`Tuning::contact_hz`, `engine::SPATIAL_CONTACT_HZ`: a quarter of the sinking), and a card that
  holds within the still distance for a quarter second sleeps (`Tuning::still_time`,
  `engine::STILL_STEPS` = 30; D-49 took half a second): a card creeping slower than 8 units/s
  rests. The churn on staggered drops goes with the creep: seed 4 rests at 4.75 s instead of 30 s,
  seed 3 at 5.08 instead of 19.5 (exploratory). Over five seeds (hold C: one binary, before and
  after by these two knobs, round-robin): the H2 room's 2,000 cards rest at 4.59 s [4.00–5.22]
  instead of 14.90 s [13.71–16.83], with 9.86 s of steps instead of 26.89 (−63 %); the same drop
  arriving in two parts at 4.83 s [4.62–6.15] instead of 14.62 s [10.63–30.01]; the H2 room's 500
  at 2.77 s [2.32–6.78] instead of 4.90 (−14 % CPU: their landing is most of it); the bench room's
  2,000 at 2.95 s [2.37–5.69] instead of 5.97 (−38 %); none left the world. On the real thread:
  hold D ("Round 7 measurements").
  Tried and left out (one seed each in the three rooms, exploratory): two solver substeps (H2's
  2,000 never rested), friction 0.5 (slower), sleeping without waiting for the cards resting on a
  card (`Tuning::sleep_under_load`: slower in H2), contacts at 90 or 120 Hz (no better than 60;
  H2's 500 slower at 90), contacts against fixed bodies at 120 Hz (slower), a 1 s wide still test
  (no change), a sleeper woken by a moving card waking nothing for a quarter second (no help: the
  churn is creep, not the squeeze of D-56; removed), grid tolerance 4 (−3 % CPU), no CCD (−20 % CPU,
  but a thrown card would cross walls: kept). Flat worlds keep rapier's 30 Hz; the planar engine
  is unchanged.

- **D-59 — Flat worlds take the old canvas's friction, 0.5** (parity: the Showoff workspace, the
  owner's order of 29 November to bring back how its pebbles behave). The old interface ran every
  Sand under an Area on avian3d with avian's default friction (0.5 static and dynamic, averaged),
  damping 4, mass 1, a sleep speed of 0.5 units/s for half a second, and the same simple pull
  (`strength × min(d / r, 1)`). The planar engine had friction 0.3 as a constant; it is now
  `Tuning::flat_friction` (`engine::FLAT_FRICTION` = 0.5), spatial worlds keep 0.3. The
  playground's three pebbles (`tests/showoff.rs`) settle at (552, 318), (696, 318), (605, 414)
  against the old capture's (548, 318), (690, 326), (599, 421), and rest within 10 s. A pebble
  dropped under the others slides along them toward the centre as the old one did; with 0.3 it
  slid about 20 units further before resting. The old frames of that drop show the same path at
  about a fifth of the speed: the old stepping took at most 8 steps a frame, and the old capture
  drew on lavapipe at a few frames a second, so its simulated time ran slow (the old notes' 20 s
  is about 4 s of the old physics). The sleep speed stays 2 units/s (D-11, D-12): with the old
  0.5 the same drop rests at about 40 s instead of 19 s, after creeping its last 5–15 units below
  2 units/s.

## Batches

- **D-26 — A batch is settled in a scratch world** (gap: `05u` #32 chose "a real settle,
  collisions included" without saying what the rest of the world does). The scratch world holds
  the Areas, the links, the batch's cards, and every other body of the world as a frozen obstacle:
  dominant, asleep, given no force, but counted in sorted rows and layouts so places are right.
  The world's own bodies therefore do not jump when the batch is published. The thread runs the
  scratch world in slices of 8 steps while the next tick is not due and no command waits; when
  done, `ApplyBatch` joins the cards at rest at the next tick boundary — recorded in the log, and
  replay finishes the batch at that tick (tested equal to the sliced run).

- **D-34 — A batch is the layout's restart, run hidden; joining continues it** (deviation from
  R49's "heat returns to 1 when a member is added", for batches only). `SpawnMode::AfterPhysics`
  promises cards that "appear already spread apart and at rest" (`05g` §5, `05u` #32), but a
  layout needs about ten seconds to cool and a batch has 120–600 steps. So in the batch's scratch
  world a layout cools within the batch's steps (its cooling rate raised to reach the cut-off at
  the last step), and when the cards join, the layout goes on at the heat the batch ended at
  (zero after a full anneal) instead of restarting at 1 — which made the shown cards move for ten
  more seconds. A layout that had no members takes the batch's heat; one that had takes the
  warmer of the two. Other joins and every other R49 cause restart as before. A `Resize` or
  `RemoveBody` for a row still in a batch now reaches the batch (it was lost: the card joined at
  its old size, or after it had left); a change inside a batch does not restart its anneal. A
  resize to the same size is no change and restarts nothing.

- **D-45 — A graph batch is laid out on positions first, then settled** (decision, ordered by the
  coordinator; a gap in `05g` §5, whose 120 steps were assumed to settle a layout). Before its
  physical steps, a batch whose world has a graph layout runs a pre-layout: up to 300
  iterations of R49's forces on positions alone, taken at the proportions R49's own cooling
  leaves a layout at (every member at heat 0.15, the clearance push counting 1/√0.15 ≈ 2.6 times
  what it does hot: the cards stop moving long before the cut-off), each of
  the batch's cards moving along its own force by a step that grows by a fifth while the
  direction holds and halves when it turns back (from a quarter of the largest half-size up to
  twice it); the world's own cards stay where they are. No inertia, no contacts: the physical
  steps follow, starting at that heat instead of 1, and part what still overlaps. The heat was
  chosen by measurement (1,000 cards, world-only): at 0.15 the pre-layout lands at R49's own
  converged radius (3,887 units against 3,883 after a full R49 run), and a later global restart
  moves the cards 113 units on average (max 741) instead of 1,568 (max 3,699) without the
  pre-layout; R49's own converged layout moves 24 under the same restart. At the cut-off's
  proportions (0.01) the layout lands too spread (radius 4,389, a restart moves it 443); at
  heat 1, too tight (745 overlaps after the restart). 600 iterations instead of 300 gave 82 for
  twice the work. Two
  iterations count as one step of the batch's budget (a force pass is about half a step's work),
  so the thread still slices batches between ticks, and replay runs the same iterations. Why: the
  Stage's spiral gives each card three times its box where R49's balance gives about 1.3, and the
  batch's second of annealing barely moved it; the shown layout was then far from balance and any
  later global heat — a card or a link added — contracted all of it at the speed cap, compressing
  the piles (D-39, D-43). The alternative is denser seeds from the Stage (shell's), which would
  not group linked cards.
  *Round 4: superseded by D-46 (its method, and its heat: with contacts, full heat).*

- **D-46 — A graph batch's links reach it; its pre-layout runs coarse to fine with contacts; it
  ends once its cards are still, and they join asleep** (decision, round 4: the showing
  regression of D-45, the owner's "a fast first look at every view"; supersedes D-45's method
  and D-34's anneal for batches with a pre-layout). Five parts:
  1. *The links* (bug). The Stage sends a batch's links right after the batch (`cards.rs`:
     `SettleBatch`, then `send_links`), and `SetLinks` never reached a batch's scratch world, so
     every batch was laid out and settled without its links (round 3's measured layouts too),
     and the links met the cards only at the next global restart. Now `SetLinks` reaches every
     batch still settling (a pre-layout under way starts again from where its cards are).
  2. *Coarse to fine* (`prelayout.rs`). Linked movable cards are merged in pairs, level after
     level (each node in index order with the unmerged neighbour whose links weigh most for the
     two weights), until a level would keep more than four fifths of its nodes or has 24 or
     fewer; a merged node stands for its cards (weight), its box exactly its two children's
     boxes the clearance apart, stacked or side by side, whichever is squarer, its links
     summed. Each level, from the coarsest, takes R49's forces with weights (another node
     pushes as its cards would; a link pulls each end by its weight over the end's) — at
     weight 1 exactly R49's law, the same kernel (`graph::weighted_layout_acc`); its children
     then start where its box holds them, so a coarse layout without overlaps unfolds into a
     finer one without overlaps (an area-equivalent box, tried first, unfolded into jams up to
     112 units deep). The coarse levels arrange the clusters for a fraction of the cards'
     iterations; the world's own cards (frozen) are never merged and never move.
  3. *Contacts*. Links pull a cluster together harder than the clearance push holds, and in
     R49's physics the cards' boxes carry that load; a layout on positions alone had none, and
     500 linked cards ended up to 90 units deep in each other. The pre-layout adds a stiff push
     between overlapping boxes (25 times the clearance stiffness, whatever the heat; 150 times
     left less to part but a layout a later restart moved 2.7 times as far), and once its
     cards have converged it projects out what is left: every pair closer than a unit is
     parted along its axis of least overlap, half each when both move, pass after pass (at
     most 64); the physical steps part the few units a jammed core may keep. A projection
     inside every iteration was tried first: one pass could not keep up with the links.
     *The heat*: D-45 took the cooled proportions (0.15) for a pre-layout without contacts;
     with contacts the full heat's balance is the one a later restart moves least (1,000
     cards: 278 units at 0.15, 227 at 0.5, 122 at 1, all else equal), so the pre-layout takes
     full heat (`Tuning::prelayout_heat`).
  4. *Convergence*. D-45's step rule (grow by a fifth while the direction holds within 60°,
     halve on a reversal) let steps hover around a unit near the balance, so no level ever
     converged — D-45 always ran its 300 iterations. Now a step also shrinks by a fifth when its
     direction wanders by more than 60° and grows only within about 25°, and a level has
     converged when its mean step is small (level 0: one unit; a coarse level: 2 % of its
     largest half-size); each level has an iteration cap (level 0 `Tuning::prelayout_iterations`,
     default 100; a coarse level what costs 12 passes over the cards, `prelayout_coarse_work`,
     between 20 and 300 iterations).
  5. *The end of a batch*. The pre-layout is the layout's settle, so the physical steps that
     follow run without the layout (heat 0) and only part contacts and carry other Areas'
     forces. A batch's steps are now a maximum (`05g` §5's 120 by default): it ends once its
     cards have been slower than the sleep speed, overlapping nothing beyond the slop, with no
     layout warm, for 8 steps (any batch, not only a graph's), and its cards then join asleep —
     the world rests at the first step after they show instead of after half a second of
     stillness, and nothing is stepped, published or drawn for them meanwhile. A batch that
     runs out of steps still moving joins awake, as before.
  Figures: "Round 4 measurements". Alternatives weighed (HANDOFF, round 3): a time-capped
  pre-layout (a deterministic work budget would do; the coarse levels made it unnecessary), a
  parallel one (more cores for the same work: the owner's priority is the least resources),
  showing the cards at their seeds and converging over the first frames (visible motion, and
  `SpawnMode::AfterPhysics` promises cards at rest).

- **D-47 — Rapier reads overlaps back** (gap closed, round 4; D-43 held on the planar engine
  only). `Engine::overlap` on rapier is the deepest penetration among the contact manifolds of
  the body's collider, reported as the planar engine reports it (0 within the slop), so a local
  warmth on rapier also waits until its card is clear (D-43), and a batch on rapier ends only
  without overlaps (D-46).

- **D-48 — An Area's force never takes a card past the layout's speed cap** (decision, round 4;
  closes HANDOFF's "Area forces not speed-capped", a deviation from D-39's "Area forces are not
  limited"). R45's strengths are the user's and are applied whole, but what they add to a
  card's speed stops at `LAYOUT_MAX_SPEED` (1,000 units/s), as the layout's does: a Newtonian
  pull of 100,000 from far away reached several thousand units per second and threw cards
  through the canvas (no visible chaos). Each source is limited on its own: a card under both a
  layout and an Area may reach at most twice the cap.

## Engines

- **D-27 — One engine interface, two engines; the contract does not change with them**
  (deviation, sanctioned by `04d` §8 #7). `engine::Engine` gives a world every operation it needs
  (insert, place, push, hold, wake, sleep, resize, regroup, step, the awake set); a world never
  touches an engine's types. Rapier runs spatial worlds and flat worlds whose cards may turn;
  the planar engine of `plane.rs` runs flat worlds of unturned cards (feature `plane`, D-29).
  Changing a world between flat and spatial, or the rotation switch, rebuilds its engine with
  every body's pose, velocity, motion and sleep carried over. Commands, events and snapshots are
  the same whichever runs (the coordinator's condition), and the whole test suite runs on both.

- **D-28 — Single precision is a build of the same code** (`04d` §8 #7, first fallback). With the
  feature `f32` the engine is rapier3d in `f32`; positions cross into it relative to an origin
  set where the world's first body appears (a whole multiple of 1,024 units, so the shift is
  exact) — the "workspace-local frame". Everything outside the engine stays `f64`.

- **D-29 — The planar engine** (gap: `04d` names "a purpose-built planar solver for flat
  workspaces" and nothing more). Cards in a flat workspace that do not turn are axis-aligned
  boxes, so contact is two interval overlaps and its normal the axis of least overlap. Each step:
  integrate awake bodies (forces, then damping as rapier applies it, `v / (1 + c·dt)`); kinematic
  bodies jump to their target; a sorted-cell broad phase gives each awake body the bodies of the
  cells its box covers, sleeping and fixed ones included, and a sleeping body touched by an awake
  one wakes; four passes of position correction along the axis of least overlap, shared by
  inverse mass, with friction 0.3 bounded by the correction; velocities from the corrected
  motion. Overlap made by the step's own motion is removed at once (no tunnelling, crisp
  pushes); overlap that already existed — two cards placed on each other by a command — is
  recovered at most 300 units/s, as rapier's corrective velocity, so they are not thrown apart.
  Sleep as rapier: slower than the sleep speed for half a second, per island of this step's
  contacts; a moving kinematic body keeps the island it touches awake. Mass is area (density one
  per unit²): layout and Area forces are accelerations, so mass matters only between colliding
  cards of different sizes. Deterministic: slots, cells and contacts in a fixed order.
  *Round 2: its contacts and broad phase are replaced by D-33.*

- **D-33 — The planar engine's contacts: speculative, warm-started impulses with split-impulse
  recovery; a kept pair list** (round 2; supersedes D-29's position passes). The position passes
  of D-29 removed overlap a step made at once, but under the layout's compression four passes
  left some, which the next step counted as overlap that "already existed" and recovered at
  only 300 units/s: it ratcheted up. After H1's drag 4,211 pairs of cards overlapped, 20.6 units
  deep on average and up to 112 (rapier: 2,850, 3.4, 26.9), and the compression nearly doubled the
  layout's pairs. Now, as rapier does it: each listed pair with an awake body that touches or may
  touch within the step is a contact (speculative: an approach is stopped where the gap closes,
  so motion makes no overlap). The step runs in parts (substeps, the world's `solver_iterations`,
  default 4, as rapier's), each with the forces for the part, the contacts' gaps recomputed, their
  impulses of the part before applied again (warm start; the first part from the last step's), one
  velocity pass with Coulomb friction, and four recovery passes: overlap beyond a slop of 0.5
  units goes at most 300 units/s through velocities used for the part's positions only (split
  impulse: no bounce, no thrown cards). A contact keeps its axis and side while its boxes overlap
  on both axes, so two cards pushed deep into each other side by side are parted sideways, not
  across their height into their neighbours. Slop, recovery speed and length scale are rapier's
  at `length_unit` 100. The broad phase is a list of pairs whose boxes grown by a skin (a quarter
  of the largest half-size) overlap, kept until two bodies together, with what they may move in
  this step, have moved more than the skin less the slop; tested to always hold every touching
  pair. Compared on H1 from the Stage's spiral seeds (no initial overlap): one part with four
  velocity and four recovery passes left overlap up to 35.6 units after the layout; four parts
  with one velocity pass and three recovery passes 3.8; with four recovery passes none beyond
  the slop (rapier: 0.4). Cards that start on top of each other (H1's random start) can stay
  locked under the layout's compression on any engine configuration tried here; the product
  spawns cards without overlap (the Stage's seeds, batches). Sleep: a body is still when both
  its own velocity and its net motion (recovery included) are below the sleep speed, but
  recovery alone keeps it awake at most half a second (150 units at the recovery speed): a jam
  that recovery cannot clear is left as it is, as rapier leaves it (whose sleep sees only
  velocity), so the pile rests instead of being pushed about for ever; and a sleeping body
  wakes only when its partner really moves (its own velocity above the sleep speed: a dragged,
  falling or laid-out card), else it is immovable in that contact, so recovery does not keep
  waking a pile's neighbours. Found with 1,000 cards
  all changing height within 5 s of being shown: before, about 960 stayed awake past 40 s;
  rapier rested 1 s after the heat was cut with 258 pairs still overlapping (mean 9.9 units).

- **D-30 — The planar engine is the default for flat workspaces of unturned cards** (decision,
  by the measurements below; confirmed by the coordinator). Rapier3d-f64 keeps spatial worlds
  (rooms, models, terrain to come) and flat workspaces where cards may turn. Building without the
  feature `plane` puts every world on rapier.

## Scope

- **D-31 — Camera collision belongs to the World workstream; static colliders to this crate**
  (coordinator, after round 1). `05g` §15 put the camera's sphere-and-slide on the physics thread;
  instead it is a pure sweep query of the World workstream, which the Stage runs at compose so the
  camera is latched late. This crate keeps the bodies, including the static colliders of rooms,
  models and terrain, built from World's data (round 2, with a cheaper layout force pass and H1 at
  2,048 members).

- **D-35 — Static colliders are plain shapes sent by whoever holds World's model** (gap: D-31
  gave this crate the static colliders of rooms, models and terrain; World's model lives in the
  Stage, which does not depend on this crate). Three shapes, as World describes them: an oriented
  box (a slab or room proxy, `collide::Obb`), triangles under a pose with uniform scale (a model
  instance), a height grid (a terrain tile: heights along z, rows along y). Rapier runs them as
  fixed colliders without a body: cards collide with them, they never move or meet each other.
  The planar engine keeps them without running them (flat workspaces have no such geometry); a
  world that becomes spatial gets them at once. Setting, replacing or removing one wakes only the
  bodies around the old or new shape. Invalid shapes are refused. The types are the wire's
  (`StaticShape`, `DynCmd::SetStatic`, 2877a285); the Stage's sender, beside its camera's
  `Colliders::from_world`, is Stage · render's.

- **D-36 — A trace for real runs** (gap). With `LINCE_DYNAMICS_TRACE` set, the thread prints one
  line per awake world each second and one when it rests: steps and step times, late ticks, the
  heat of each layout, awake bodies, contacts, overlap beyond the slop, the fastest body, bodies
  not yet still, layout restarts by R49 cause, and commands by kind. It found why the 1,000-card
  relation view kept moving (D-33, D-34).

## H1

Workload (`04d` §1, `05o` H1; `src/bin/h1.rs`): 1,000 cards of 280 × 112 units and 2,000 links
(50 clusters of 20 cards: 1,600 links inside clusters, 400 between), one relation-view graph Area
with the five default settings and unlimited reach, cards starting at random in an 8,000 × 5,000
box. The layout runs 10 s (1,200 steps from full heat; it cools at 9.6 s); then one card near the
centre is dragged along a 1,200-unit diagonal through the cluster for 4 s (480 steps; the heat is
restarted every step). Timed: `World::step` (forces, solver, membership, events, caches); the
snapshot assembly is reported apart (0.01–0.03 ms). Release builds (full LTO), x86-64 baseline code
generation, as the workspace builds. Every figure: three runs in one locked window, configurations
round-robin, median of the run means, spread = (max − min) ÷ median. Raw results with the ambient
record of each run: `measurements/2026-11-24-dynamics-h1*/`.

**Quiet window** (10:14:49–10:16:57; no cargo or rustc for 30 s before, none during; the owner's
desktop running; load average 5.1 → 3.9; package 95–98 °C, at its thermal limit; cores mostly
3.4–3.8 GHz; GPU idle). Mean step over the whole 14 s:

| Configuration | Median (runs), ms | Spread | p95 / p99 / max, ms | Solver / forces, ms | CPU while hot |
| --- | --- | --- | --- | --- | --- |
| rapier3d-f64, block solver, 4 iterations (the design's) | **6.49** (6.51, 5.23, 6.49) | 20 % | 8.9 / 10.1 / 13.6 | 5.42 / 0.94 | 78 % of a core |
| Fallback 1: single precision, workspace-local frame | **4.51** (4.51, 3.66, 4.75) | 24 % | 6.1 / 7.0 / 9.6 | 3.47 / 0.92 | 54 % |
| Fallback 2: planar engine | **2.23** (2.23, 2.04, 2.41) | 16 % | 3.6 / 4.2 / 4.7 | 0.92 / 1.22 | **27 %** |
| Fallback 3 alone: rapier3d-f64, 2 iterations | 5.68 (4.72, 5.68, 5.83) | 19 % | 8.1 / 9.3 / 12.7 | 4.62 / 0.93 | 68 % |
| Fallbacks 1 + 3: single precision, 2 iterations | 3.76 (3.16, 3.76, 4.08) | 24 % | 5.5 / 6.4 / 9.0 | 2.72 / 0.92 | 45 % |

Planar engine by phase: layout 1.95 ms (p95 2.86, max 4.19; 23 % of a core), drag 2.94 ms (p95 4.09,
max 4.65; 35 %). Active contacts fall from about 3,700 to 300 as the layout cools; 47,000 layout
pairs within reach while it settles, 76,000 while a drag keeps it hot.

"CPU while hot" is the mean step × 120 steps per second. It lasts while the layout is warm: 9.6 s
after the last disturbance with the default cooling rate (plus about a second for the bodies to
come to rest), or a drag plus 9.6 s. After that the world sleeps, publishes a settled snapshot and
the thread parks: zero.

**Earlier windows.** 03:19–03:21 (quiet, 95–96 °C, the code before the engine interface):
rapier3d-f64 5.05 ms (5.09, 5.05, 5.05), 2 iterations 4.4, 1 iteration 4.5–5.6 (the layout packs
tighter and makes more contacts), block solver off 4.9–5.1 — so the block solver is kept, it costs
nothing here. 09:57–10:00 (under two compiles that predated the lock; marked, superseded):
rapier3d-f64 7.4–9.1, single precision 6.0–6.4, planar 2.0–2.8.

**Decision rule** (`04d` §8 #7: "if the chosen rapier configuration misses 4 ms per step, the
options in order"). The design's configuration misses (6.5 ms; 5.05 in the cooler morning window).
Single precision misses (4.5 ms). The planar engine meets it with margin (2.2 ms; its p99 is at the
target and its single worst step 4.7 ms, both in the drag phase). Fewer iterations, the third
option, was not needed; measured anyway, it does not reach the target on rapier alone. Hence D-30.
The planar step is now led by the layout's force pass (1.1–1.6 ms at this density, six times the
design's estimate of pairs): the next thing to make cheaper if headroom is wanted.

The difference between the two quiet windows (5.05 and 6.49 ms for the same rapier configuration)
is the machine: the same thermal ceiling, a different desktop load. Only figures from one window are
compared with each other.

## Round 2 measurements

Quiet window, 25 November 18:51–18:55 (`measurements/2026-11-25-dynamics-round2/`: quiet after
31 s, load average 2.9, package 59 °C; release builds; three runs per configuration,
round-robin; median, spread = (max − min) ÷ median). Code: 21cecd57.

| Workload | Median (runs) | Spread | Other |
| --- | --- | --- | --- |
| H1, 1,000 cards, 2,000 links: mean step | **0.920 ms** (0.938, 0.920, 0.911) | 3 % | p95 1.63, p99 1.88; forces 0.34, solver 0.52; **11 % of a core while warm** (round 1: 2.23 ms, 27 %) |
| H1 at the cap, 2,048 cards, 4,096 links: mean step | **2.68 ms** (2.72, 2.68, 2.66) | 2 % | p99 5.3; forces 0.98, solver 1.57; 32 % of a core while warm |
| Snapshot per tick (1,000 / 2,048 rows) | 0.010 / 0.021 ms assembly, 0.008 / 0.018 ms merging a skipped one | | |
| A drag through 1,000 linked cards, single heat: rest after the release | 11.02 s (11.02, 11.25, 11.02) | 2 % | 1,000 cards moved; 4.44 s of thread CPU from the drag's start |
| The same drag, local reheat and D-38: rest after the release | **2.63 s** (2.63, 2.63, 2.63) | 0 % | **92 cards moved; 0.65 s of thread CPU** |
| The relation view, natural sizes over 5 s after showing: rest after the last | 26.2 s (19.7, 26.2, 30.5) | | 7.5 s of thread CPU; a jam scenario (see D-33) |

H1 at 2,048 starts its cards in the same 8,000 × 5,000 box as at 1,000, twice as dense. The
2.6 s after a release are the drag's warmth fading (1 s), damping bringing the last cards under
the sleep speed (about 0.9 s) and the half second of stillness before sleep; a release without a
throw rests as fast. Shorter would take a shorter stillness or more damping as the warmth fades.


## Round 3 figures, world-only (deterministic)

`dynamics-view --world-only`: the relation view's sequence on a `World` stepped as fast as it
goes, 1,000 cards of 280 × 112 and 2,000 links (50 clusters of 20) from the Stage's spiral seeds,
the batch of 120 steps; the same binary gives the same numbers on every run. Code 630e85f4.

| Scenario | Without the pre-layout (D-45) | With it |
| --- | --- | --- |
| The batch's work (pre-layout and 120 steps) | 35–69 ms | about 250–340 ms (300 iterations) |
| Rest after the cards show | 0.50 s | 0.50 s |
| A later global restart (a setting nudged): mean / max move of the cards | 1,568 / 3,699 units, peak 2,053 units/s, rest 11.3 s later | 113 / 741 units, peak 903 units/s, rest 11.0 s later |
| The same restart on a layout R49 itself ran to rest (control) | 49 / 830 (after `--converge`) | 24 / 247 |

Round 3 rules before D-45 (630e85f4's parent, fe840022), same sequence:

| Scenario | Round 2 | Round 3 (fe840022) |
| --- | --- | --- |
| Every natural size within 5 s of showing: rest after the last | 21.5 s, peak 15,450 units/s | 11.7 s, peak 1,110, overlaps at rest all but a few at the slop |
| One card opening to 680 × 400 in the batch's layout | — | rest 3.2 s after, no overlap |
| The same in a dense, converged layout | — | rest 7.6 s after, overlaps only at the slop (deepest 0.6 units) |
| A drag through the cards, dropped: rest after the release | — | 1.70 s, 65 cards moved more than a unit |
| The same drag through the dense layout | — | 2.05 s, 703 moved, fastest pushed card 724 units/s (before D-42: 15,800) |

## Round 3 measurements

Quiet window, 25 November 23:13:52–23:19:47 (`measurements/2026-11-25-dynamics-round3/`: quiet
after 4.5 minutes under the new lock protocol, the owner's desktop running, load average 0.5–1.4,
package 49–77 °C; release builds;
three runs per configuration, round-robin; median, (runs), spread = (max − min) ÷ median).
Code 630e85f4 against round 2's binaries in the same window. The relation view runs on the
real thread in real time (`dynamics-view`); "global" rows are world-only.

| Workload | Round 2 | Round 3 |
| --- | --- | --- |
| Every natural size within 5 s of showing: rest after the last | 15.90 s (15.90, 16.08, 15.73), thread CPU 6.03 s | **14.52 s** (13.92, 15.67, 14.52; 12 %), peak 902 units/s, thread CPU 5.17 s |
| 1,000 cards shown from a batch: shown at / rest after showing | 0.067 s / 0.48 s, thread CPU 0.06 s | 0.183 s / **1.08 s**, 0.22 s (pre-layout; see below) |
| A drag through them, thrown: rest after the release | 2.57 s (2.70, 2.57, 2.50), 110 cards moved, 0.66 s thread CPU | **1.97 s** (1.73, 1.97, 2.00), 548 moved, 0.72 s, peak 755 units/s |
| The same, dropped | — | **1.75 s** (1.67, 1.75, 1.82), 545 moved, 0.74 s |
| A later global restart, world-only: mean / max move, peak | 1,568 / 3,699 units, 2,053 units/s (no pre-layout) | **113 / 741**, 903 units/s; rest 11.0 s later either way |
| H1, 1,000 cards: mean step | 0.938 ms (0.896, 0.938, 0.969), p99 1.82, 11.3 % of a core | **0.762 ms** (0.738, 0.762, 0.805; 9 %), p99 1.54, **9.1 %** |
| H1, 2,048 cards: mean step | 2.720 ms, p99 5.25, 32.6 % | **2.374 ms** (2.313, 2.374, 2.418; 4 %), p99 4.71, 28.5 % |
| Spatial, rapier, 500 cards in the room (20 s) | — | 0.48 ms (0.48, 0.48, 0.51), p99 2.80, max 3.55, 5.8 % of a core; snapshot 0.001 ms |
| Spatial, 2,000 cards | — | **8.21 ms** (8.03, 8.21, 8.39), p99 13.9, max 19.0, **98.5 % of a core**; snapshot 0.047 ms; up to 4,284 contacts |

- H1's planar step at 1,000 cards (round 3): broad phase 0.052 ms, contacts 0.041, the parts
  0.255, sleep and islands 0.048. The broad phase is 7 % of the step (0.165 of 2.374 ms at
  2,048): the sleeping/moving split of HANDOFF's trims would save a few percent at most, so it
  was not built.
- The drag moves about five times as many cards as in round 2 because the shown layout is now
  near R49's balance and denser (radius 3,887 against the spiral's 5,936); its thread CPU is the
  same and it rests sooner.
- **Showing costs more with the pre-layout**: the cards appear 0.12 s later (its 300
  iterations, about 120 ms on the thread) and come to rest 1.08 s after showing instead of 0.48 s:
  the pre-layout leaves shallow overlaps that the batch's 120 steps do not finish parting, so
  contacts part them after the cards show (66 of 77 frames had motion). The fix is a positional
  overlap projection in the pre-layout's last iterations (HANDOFF, next steps).
- **Spatial worlds at 2,000 cards do not keep 120 Hz on rapier**: 8.2 ms per step is the whole
  step budget, and the pile of thin cards (slab 16) does not come to rest within 20 s, at 500
  cards either; `02f` §12.6 named the risk (stacking thin slabs under gravity jitters). The
  bench's sleep columns of this session were wrong (rapier's active set is empty before its
  first step) and are fixed for the next run.

## Round 4 figures, world-only (deterministic)

`dynamics-view --world-only --no-resize --global-heat`: 1,000 cards of 280 × 112 and 2,000 links
(50 clusters of 20) from the Stage's spiral seeds, the links sent right after the batch as the
Stage sends them; the same binary gives the same layout on every run (the times beside them
were taken while other workstreams built, and are indicative only). "Later restart": the whole
layout restarted once it rests (a setting nudged, as a card or a link added would do), the
cards' mean and largest move until they rest again.

| Configuration | Join: overlaps beyond the slop (deepest) | Batch's physical steps | Later restart: mean / max move, overlaps at rest |
| --- | --- | --- | --- |
| Round 3 (630e85f4), links never in the batch | 115 (11.3) | 120 | 113 / 741, 0 |
| Round 3 with the links fix alone | 2,584 (112.0) | 120 | 458 / 1,050, **1,266 overlaps (deepest 112)** |
| No pre-layout, links in the batch | 0 | 120 | 1,205 / 3,246, 0 |
| Round 4: D-46 as committed (level 0 ≤ 100 iterations) | 334 (1.5: resting contacts) | 53, settled | **83 / 468, 0** |
| Round 4 with level 0 ≤ 60 iterations | 39 (0.5) | 8, settled | 138 / 647, 0 |
| Round 4 at round 3's heat (0.15), contacts 25× | 1 (0.5) | 8, settled | 278 / 1,128, 0 |
| Round 4, one level only (no coarsening), 300 iterations | 538 (13.4) | 120, not settled | 110 / 1,071, 1 |

- The links fix alone breaks round 3's method: without contacts the links crush the clusters,
  the batch works 1.2 s, and the jams stay through every later restart. Round 4's contacts are
  what make the links usable.
- Round 4's batches settle: their cards join asleep and the world rests at the first step
  after they show (0.008 s of simulated time), against 1.09 s in round 3.
- Product-like inputs (`--cards 112 --varied`, the Program's drag, threaded, real time): cards
  appear at 0.03 s and rest at once; with natural sizes arriving within 0.5 s, rest 2.4 s after
  the last size; rest 1.7 s after the drag's release (the Program's run of a mid-edit build
  measured 15.4 s: its pre-layout jammed linked layouts and D-43 held the dragged region warm).

## Round 4 measurements

Quiet window, 26 November 03:04–03:10 (`measurements/2026-11-26-dynamics-round4/`: quiet, load
average 1.2, package 47 °C; release builds; three runs per configuration, round-robin; median
(runs), spread = (max − min) ÷ median; `binaries.txt` names each binary's tree). The relation
view on the real thread in real time (`dynamics-view`), 1,000 cards of 280 × 112 and 2,000 links
from the Stage's spiral seeds, links sent right after the batch; "later restart" world-only.

| Workload | Round 3 (630e85f4) | Round 3 + the links fix alone | Round 4 (8bbdec1b) |
| --- | --- | --- | --- |
| Shown at | 0.184 s (0.184 ×3; 0 %) | 0.483 s (0.467–0.484; 4 %) | **0.117 s** (0.117 ×3; 0 %) |
| Rest after showing | 1.083 s, 66 frames with motion | 1.783 s, 108 frames | **0.000 s, 1 frame** (the cards join asleep) |
| Thread CPU, command to rest | 0.23 s | 0.93 s | **0.09 s** |
| Batch's work (world-only) | 153.5 ms (152.5–155.1) | 459 ms (452–465) | 93.9 ms (93.3–97.0) |
| Later restart: mean / max move, overlaps at rest | 113 / 741, 0 | 458 / 1,050, **1,266** | **83 / 468, 0** |
| A drag through the cards, thrown: rest after the release | 1.733 s (1.700–1.817), 541 cards moved, 0.71 s CPU | — | 1.733 s (1.717–1.767), 691 moved, 0.75 s CPU |
| Product-like (`--cards 112 --varied`, natural sizes within 0.5 s, the Program's drag) | — | — | shown at 0.033 s; rest 2.43 s after the last size; **1.70 s after the release** |

- Round 3's figures are of layouts that never had their links (D-46's bug); the links fix alone
  shows what its method does with them: jams it never parts.
- 1,000 cards still appear later than the 0.07 s goal: the pre-layout's levels take about 85 ms
  of the 94 (the coarse levels about half). 112 cards appear at 0.033 s.
- The drag moves more cards than round 3's (691 against 541) because the layout is denser with
  its links pulling clusters together; its rest and CPU are the same.

## Round 5 measurements

Quiet window, 26 November 09:32–09:36 (`measurements/2026-11-26-dynamics-round5/`: quiet after
51 s, load average 0.9–1.6, package 50–82 °C; measured runs in the high-weight scope; release
builds from clean snapshots: round 4 = 76a87016, round 5 = 11608554; three runs per
configuration, round-robin; median (runs), spread = (max − min) ÷ median). `dynamics-spatial`,
the bench's room (floor, walls, ramp, table, dome, a terrain tile), cards of 160–320 × 80–200
dropped in layers at random orientations, gravity 9,810, damping 0.5, friction 0.3. World-only
rows step the world as fast as it goes (simulated time, deterministic: the same rest time every
run); "real thread" runs the thread in real time with snapshots read at 60 Hz.

| 2,000 cards | Round 4 (whole islands) | Round 5, whole islands (`--no-lone`) | Round 5 (D-49) |
| --- | --- | --- | --- |
| At rest | never (20 s) | never (20 s) | **10.28 s** (half asleep 2.7 s, 95 % 5.9 s) |
| Step while settling: mean / p50 / p99 | 8.38 / 8.07 / 14.4 ms (3 %) | 8.26 / 7.90 / 14.6 ms (4 %) | **3.31 / 0.97 / 16.1 ms** (1 %) |
| Cards awake (mean) | 1,951 | 1,964 | 583 |
| Steps' CPU until rest | 1 core for ever | 1 core for ever | **4.08 s** (4.07–4.12) |
| Real thread: settled snapshot, thread CPU until then, CPU at rest | — | — | 10.52 s, 4.71 s, **0.000 ms/s** over 3 s (68 late ticks in the first seconds) |
| A drag through the rested pile (2 s, 1,000 units): step / rest after the drop / cards woken | — | — | **0.46 ms** (p99 0.70), 98 awake; 4.36 s; 160 |

Cards awake over time (round 5): 1 s 1,997 (14.6 ms a step), 2 s 1,382 (9.5), 3 s 816 (6.2),
5 s 143 (1.1), 8 s 89 (0.7), 10 s 7 (0.1), at rest 10.28 s.

| 500 cards | Round 4 | Round 5, whole islands | Round 5 (D-49) |
| --- | --- | --- | --- |
| At rest | never (half asleep 1.5 s; 91 awake for good) | never (26 awake for good from 3 s) | **3.20 s** (half asleep 1.3 s, 95 % 2.2 s) |
| Step while settling: mean / p50 / p99 | 0.476 / 0.374 / 2.83 ms | 0.386 / 0.259 / 3.28 ms | 0.966 / 0.488 / 3.97 ms (until rest, then none) |
| Steps' CPU until rest | 5.7 % of a core for ever | 4.6 % for ever | **0.37 s** |
| Real thread: settled, thread CPU, CPU at rest | — | — | 3.22 s, 0.81 s, **0.000 ms/s** |
| A drag through the rested pile: step / rest after / woken | — | — | 0.088 ms, 20 awake; 0.61 s; 44 |

- Whole islands never rest at either size: the internal-edge fix alone (round 5 with
  `--no-lone`) changes nothing; D-49's per-card sleep is what brings the piles to rest and the
  thread to zero.
- The first second of 2,000 cards falling costs as much as before (14.6 ms a step: every card
  awake and landing), so the real thread runs late for about 70 ticks (Y1: the simulation slows,
  frames do not); from 3 s the step falls below 6 ms, from 5 s about 1 ms.
- A drag through a rested pile wakes only the cards around the held card (160 of 2,000) and
  costs about what they cost: sleepers cost nothing per step (stand-ins, D-49 3.).

## Round 6 measurements

Hold 1, 26 November 12:31–12:45 (`measurements/2026-11-26-dynamics-round6/hold1/`): labelled
"under load" — two other workstreams' compilers ran, capped to one core at idle priority; load
average 2.1–5.4, package 86–90 °C; measured runs in the high-weight scope; release builds from a
clean snapshot of 28bcdc06 (D-51, D-52 and the benches' census and phases). Two runs per
configuration (the third round did not fit the 19 minutes; hold 2 adds it); median [min–max].
"Before" is the same binary with `--no-ground --grid-tolerance 0`: D-51 and D-52 off, the physics
of 2f5f0ebf. `dynamics-rooms`: the H2 fixture's colliders through the Stage's `StaticSet` (model
meshes at level 0, as before World's DW-16), cards dropped in layers over the room (5 × 4) and the
hills (8 × 8); "after the landing" = steps after 2 s.

| H2 room, 500 cards | Before | After (D-51, D-52) |
| --- | --- | --- |
| Cards that left the world | 34 | **0** |
| At rest | never (20 s) | **5.66 s** (half asleep 2.6 s, 95 % 4.4 s) |
| Step mean / p50 / p99 / max, ms | 6.38 / 0.29 / 145 / 185 | 6.00 / 1.22 / 57.2 / 68.8 |
| After the landing: p50 / p99 / max, ms | 0.09 / 12.5 / 20.9 (falling cards, for ever) | **0.34 / 3.16 / 3.59** |
| Steps' CPU | 15.3 s in 20 s, then for ever | **4.08 s** to rest |
| Real thread: settled, thread CPU, CPU at rest | — | 8.59 s, 5.15 s, **0.000 ms/s** (351 late ticks) |

| H2 room, 2,000 cards | Before (8 s) | After (30 s) |
| --- | --- | --- |
| Cards that left the world | 168 within 8 s | **0** |
| At rest | never | never (30 s; the real thread: not within 60 s) |
| Step mean / p50 / p99 / max, ms | 66.4 / 43.7 / 301 / 336 | 28.4 / 25.2 / 127 / 175 |
| After the landing: p50 / p99 / max, ms | 42.2 / 60.3 / 71.3 | 25.1 / 34.7 / 45.0 |

Where the 2,000 cards' steps go after the landing (the profiled build, rapier's own timers): 23.5
ms a step, of it the solver 12.6 ms and the narrow phase 7.3 ms (broad phase 0.4, islands 0.03,
CCD 0); at the landing's slow steps 72.5 ms, the narrow phase 27.5 of it. At the worst steps after
the landing (t = 8–30 s): about 24,000 card pairs (5,750 touching, 25,000 points), the models'
meshes 50 pairs and 170,000–210,000 tests, the grids 1,600 pairs and 28,500–34,000 tests (10,000
points). Most of the 2,000 cards are still awake at 30 s: the pile does not rest — what remains.

| Bench's room, 2,000 cards | Round 5 (11608554) | Round 6 |
| --- | --- | --- |
| At rest | 10.28 s | 15.84 s |
| Step mean / p99, ms | 4.27 / 20.5 | 2.52 / 18.9 (after the landing: p99 10.7, max 13.4) |
| Steps' CPU to rest | 5.26 s | 4.78 s |

Hold 2, 26 November 13:37–13:44 (`…/hold2/`): quiet (no compiler and no other workstream's
binary for 30 s), load average 10.8 decaying to 4.9, package 57–83 °C; three runs per
configuration, round-robin; clean snapshots of 28bcdc06 (r6a: before D-53) and 87896a79 (r6b:
D-53, D-54, and `dynamics-rooms` seeding World's coarse model levels, DW-16).

| Bench's room, 2,000 cards, real thread | r6a (before D-53) | r6b (D-53) |
| --- | --- | --- |
| Settled snapshot | 10.68 s [10.33–18.3] | 10.25 s [7.72–10.27] |
| Thread CPU until then; at rest | 5.27 s; 0.000 ms/s | 5.13 s; 0.000 ms/s |
| Steps / snapshots | 1,175 / 1,060 | 1,111 / **1,111** (every step published) |
| Late ticks | 128 | 117 |
| Frames at 60 Hz while moving without new poses | about 53 (641 frames until rest, 588 with poses) | **5** [4–8], the last at 1.18 s |

| H2 room, coarse model levels (r6b) | 500 cards | 2,000 cards (20 s) |
| --- | --- | --- |
| Cards that left the world | 0 | 0 |
| At rest | 5.87 s (95 % asleep 4.4 s) | never (1,841 awake on average) |
| Step p50 / p99 / max, ms | 1.66 / 58.7 / 72.2 | 24.6 / 153 / 204 |
| After the landing: p50 / p99 / max, ms | 0.31 / 3.51 / 4.41 | 24.4 / 32.6 / 41.1 |
| Real thread: settled, thread CPU, at rest | 8.32 s, 4.53 s, 0.000 ms/s (102 frames without new poses, the last at 3.2 s) | — |

- D-53 gives the Stage new poses nearly every frame while a big drop lands (5 frames without
  them, against about 53); the late ticks and the thread's CPU are unchanged, as expected.
- The models' coarse levels change the 2,000-card room little after the landing (p99 32.6
  against 34.7 ms with level 0): its cost is the pile's churn (HANDOFF, open questions).
- The bench room's rest time is chaotic in its tail: with friction 0.2999 / 0.3 / 0.3001 it rests
  at 8.73 / 15.84 / 8.70 s with the ground and 11.30 / 10.28 / 13.31 s without (world-only,
  deterministic per run): D-52 is not a regression there.

D-56 over five seeds (`--seed 1…5`, the drop's jitter, sizes and orientations), world-only:
rest times are deterministic per seed; the steps' CPU is exploratory (26 November ~14:20–14:35,
other workstreams' builds running, the benches at nice 19). Median [min–max]; "old" is D-49's
mover rule (`--mover-reach 0`), the same binary otherwise (working tree at 513e2d29 + D-56).

| | Bench's room, 2,000 cards | H2 room, 500 cards | H2 room, 2,000 cards |
| --- | --- | --- | --- |
| At rest, old | 10.34 s [7.83–13.53] | 6.67 s [6.12–10.15] | never (30 s; three runs, holds 1–2) |
| At rest, D-56 | **5.97 s [5.36–7.12]** | **5.36 s [4.50–7.13]** | **15.82 s [13.38–18.05]** |
| 95 % asleep, old → D-56 | 5.80 → 4.00 s | 6.00 → 4.20 s | — → 13.2 s [10.5–16.5] |
| Steps' CPU to rest, old → D-56 | 4.71 → 3.58 s | 5.64 → 6.43 s (noisy: [5.78–9.95]) | — → 40.8 s [34.5–47.9] (loaded) |
| Cards that left the world | 0 | 0 | 0 |

The H2 room's 2,000 cards on the real thread (D-56, seed 0x5eed0003, exploratory): settled
snapshot at 38.7 s (steps 23.1 ms on average, 3,092 late ticks: the simulation runs at about a
third of real time while the towers fall), 35.6 s of thread CPU until then, **0.000 ms/s** at rest
after it.

The appear time of 1,000 cards (`dynamics-view --world-only --no-resize --global-heat`, r6b,
quality deterministic, times exploratory): the pre-layout is about 85 % of the batch, level 0
hits its 100-iteration cap. Level 0's cap at 60: physical steps 53 → 8, the batch's work about
45 % less (202 → 106–142 ms on the loaded machine), joined overlaps 334 → 39 — but a later global
restart moves the cards 138 units on average instead of 83 (40 iterations: 174). Coarse work
6 or 3 instead of 12: little faster, worse (119, 125). A trade between the first look and how far
a later restart moves the layout — left to the coordinator, the default unchanged.

## Round 7 measurements

Five seeds per figure (`--seed 1…5`, the drop's jitter, sizes and orientations); median
[min–max]. Measured binaries from clean snapshots; measured runs in the high-weight scope; results
in `measurements/2026-11-27-dynamics-round7/hold{A,B,C,D}/`.

**D-56 in quiet holds** (holds A and B, 27 November 00:28–00:43, quiet, package 59–92 °C;
snapshot of b2804c40 = D-56 and 6ef2ac57; the H2 room's models at their finest level, 298,394
triangles, as every round before measured it):

| | Bench's room, 2,000 | H2 room, 500 | H2 room, 2,000 |
| --- | --- | --- | --- |
| At rest, world-only | 5.97 s [5.36–7.12] | 5.36 s [4.50–7.13] | 15.82 s [13.38–18.05] |
| Steps' CPU to rest | 3.50 s [3.35–3.79] | 4.94 s [4.62–6.51] | 34.8 s [32.4–37.8] |
| Cards that left the world | 0 | 0 | 0 |
| Real thread: settled snapshot | 6.35 s [6.17–7.03] | 9.17 s [7.83–11.32] | 35.1–48.6 s (4 seeds); seed 2 never within 90 s |
| Real thread: CPU to it; at rest | 3.77 s [3.64–3.92]; 0.000 ms/s | 5.38 s [4.93–6.87]; 0.000 | 30.7–40.7 s; 0.000 |
| Late ticks | 105 [90–110] | 399 [354–601] | 2,711–3,448 |

The world-only rest times reproduce round 6's exploratory ones exactly (deterministic per seed).
On the real thread the bench's 2,064 commands overflow the 1,024-command ring, so about 1,040
cards arrive a couple of ticks late: another outcome of the same chaos, and one (seed 2) churned
for 62 s simulated without rest — D-56 was not the whole fix (D-58).

**Where the H2 room's time went** (profiled builds, exploratory, seed 1): with the models at their
finest level, fast cards swept against them (rapier's CCD, which its 0.36 stage timer never
counted) took 55 of each 83 ms landing step of 500 cards; at the 2,000 cards' landing 200 ms a
step: narrow phase 75, CCD 91, solver 25. With the models' 2-unit level (World's f8f3570d, 37,298
triangles): 56 ms (narrow 25, CCD 13.5, solver 13.4), the CPU to rest halved, the rest time alike
(14.90 s against 13.83 s). After the landing: about 24,000 card pairs (5,700 touching, 25,000
points), grids 26,000–33,000 triangle tests, meshes about 38,000 tests on 43 pairs; most awake
cards crept at 4–20 units/s on the hills for seconds.

**D-58 confirmed, world-only** (hold C, 27 November 09:30–09:42, 45 runs; quiet by the rule —
no compiler or other workstream's binary — but the owner's Lince 0.8 ran at 97–262 % of a core,
load average 2.9–4.9, package 87–100 °C, so CPU times run above hold A's: compare within the hold;
one binary, snapshot of 8b222a3f, "before" = rapier's 30 Hz and a 0.5 s still test, "after" =
`--contact-hz 60 --still-time 0.25`, round-robin by seed; the H2 room with the models' 2-unit
level unless said):

| | Before | After (D-58) |
| --- | --- | --- |
| Bench's room, 2,000: at rest | 5.97 s [5.36–7.12] | **2.95 s [2.37–5.69]** |
| Steps' CPU to rest | 4.50 s [4.29–4.94] | **2.81 s [2.67–2.91]** |
| H2 room, 500: at rest | 4.90 s [4.08–7.58] | **2.77 s [2.32–6.78]** |
| Steps' CPU to rest | 2.53 s [2.34–2.84] | **2.17 s [2.03–2.53]** |
| H2 room, 2,000: at rest | 14.90 s [13.71–16.83] | **4.59 s [4.00–5.22]** |
| Steps' CPU to rest | 26.89 s [24.67–28.03] | **9.86 s [8.57–11.81]** |
| H2 room, 2,000 arriving in two parts (959, the rest 2 ticks later): at rest | 14.62 s [10.63–30.01] | **4.83 s [4.62–6.15]** |
| Steps' CPU to rest | 26.03 s [24.18–29.11] | **10.66 s [9.46–10.92]** |
| H2 room, 2,000, models at their finest level: at rest | 15.82 s [13.38–18.05] (hold A) | 5.05 s [4.58–5.53] |
| Steps' CPU to rest | 34.8 s [32.4–37.8] (hold A, quieter) | 25.23 s [19.97–28.44] |
| Cards that left the world | 0 | 0 (one card put back by D-57's net, finest models, seed 5) |

- With D-58 the landing is most of what remains: in the H2 room's 2,000 (seed 1) the first 1.5 s
  take 6.0 of the 9.9 s of steps; with the models' finest level their landing alone costs about
  20 s (CCD against them), whatever the settling does.
- The net acted once in 45 runs: a card of the finest-level room was pushed under the ground and
  put back; without D-57 it would have fallen for ever and the world never rested.

**D-58 confirmed on the real thread** (hold D, 27 November 09:44–09:54, 30 runs, the same binary
and conditions as hold C — the owner's Lince 0.8 at 96–218 % of a core, load average 3.7–4.4,
package 93–100 °C; snapshots read at 60 Hz; the benches' 2,064 commands overflow the 1,024-command
ring, so a big drop arrives as the product's would):

| | Before | After (D-58) |
| --- | --- | --- |
| Bench's room, 2,000: settled snapshot | 7.47 s [6.75–10.62] | **4.98 s [3.73–6.23]** |
| Thread CPU until then; at rest | 5.03 s [4.05–5.52]; 0.000 ms/s | **2.85 s [2.51–3.18]**; 0.000 ms/s |
| Late ticks | 224 [133–257] | **146 [112–168]** |
| H2 room, 500: settled snapshot | 5.65 s [5.03–8.22] | **3.90 s [3.25–7.47]** |
| Thread CPU; at rest | 2.81 s [2.42–3.09]; 0.000 | **2.35 s [2.14–2.52]**; 0.000 |
| Late ticks | 105 [75–136] | 111 [80–133] |
| H2 room, 2,000: settled snapshot | 32.83 s [27.37–41.92] | **12.10 s [11.77–13.70]** |
| Thread CPU; at rest | 26.63 s [24.01–32.50]; 0.000 | **10.33 s [10.00–11.01]**; 0.000 |
| Late ticks | 2,065 [1,759–2,271] | **850 [801–924]** |

- Every run settled, before and after: the real thread's arrival differs run to run (hold B's
  seed 2 that never rested did not come back), and the staggered drops of hold C carry the
  deterministic evidence that D-58 removes the creep tail.
- The H2 room's 500 keep their late ticks: their landing, unchanged by D-58, is all of them.
  The 2,000's real thread runs at about 40 % of real time while their landing lasts (steps of
  30–60 ms against the 8.3 ms tick: Y1, the frames do not wait; D-53 keeps every step's poses).
