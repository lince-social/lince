# Stage 067 — handoff note (agent, 2026-12-05)

Notes beside `067-route-a-board-from-its-schematic.lingua`, which agents do not edit. Branch
`stage-067`, cut from `stage-063` (so it carries 062 and 063). **Nothing here was compiled or run
by the agent**; the stage is not passed.

## What was built

Routing on the stage 066 document (`lince_ecad::Document`, B43) and the stage 068 geometry; no
second board model, store or checker. Codex's 069 (`origin/stage-069`, fabrication export) is not
merged here and is not needed: it reads the same `Board.copper` this stage writes.

| Part | Where | What |
| --- | --- | --- |
| Footprints and placement | `crates/ecad/src/routing.rs` | `assign(design, instance, part)`: another part revision only when every terminal keeps its id and symbol pin (net membership stands). `place(design, instance, at, quarter_turns)`: refused when a pad would leave the board outline. |
| Routes | `Route { net, from, steps }`, `Step::Track { to, side, width }`, `Step::Via { diameter, drill }`, `route(design, &route)` | A route starts on a land of its net (a pad, a via or a track end), goes on in straight tracks on one face and changes face only at a via or a through-hole land; every copper item carries the route's net (net identity from the schematic to the copper). Refused routes add nothing; the result is validated. New copper ids follow the largest. `unroute(design, net)`. Each segment is one `Document::edit`, so undoing a segment is stage 066's undo (the previous design submitted as a new edit). |
| Connectivity | `connectivity(design, net)` → `Connectivity { islands }` | Union–find over the net's pads and copper with the same round-ended `geometry::Land::spacing` and face rule as stage 068's checks; `connected`, `pins_by_island`, `unrouted`, `island_of`. |
| Cross-selection | `pick(design, &View, tolerance)`, `cross_select(design, pin)` | `View::Schematic(point)`, `View::Board { at, side }`, `View::Package { instance, pad }` each resolve to one `Pin`; `CrossSelection` carries the identity chain (package occurrence label, symbol pin, footprint pad, model pin), the net, both places and the copper on the pin's island. |
| Closed forms (D11a.4) | `inspect(design, net, &Stackup)` → `NetForms` | Track resistance `ρL/(wt)` (ρ = 1.724e-8 Ω·m, IEC 60028); current capacity IPC-2221 external `0.048·ΔT^0.44·A^0.725` (A in mil²); via barrel `π t (d − t)`, its resistance over the board thickness and its capacity by the same fit; microstrip impedance IPC-2141A where its fit holds (0.1 ≤ w/h ≤ 2, εr ≤ 15). `Stackup::FR4`: 35 µm copper, 1.6 mm board, 25 µm plating, 10 K rise, εr 4.5. Net resistance is the sum of its copper (end to end for a net routed as one chain); capacity the least. |
| Fixture plan | `B43_DRIVE`, `b43_drive_segments()` | DRIVE in three segments: top track from Q1 pin 2 to x = 17 mm, a 0.8/0.3 mm via, bottom track through D1's anode to J2. It rebuilds B43's own copper ids 5–7. |
| Laboratory | `crates/interface/src/driver/panel/board_routing.rs`, `panel.rs` | "Board routing", on the Quantities row. Summary first (terminals, connections unrouted, revision, islands), the inspector line, the status, the cross-selection lines; buttons "Route next segment", "Undo segment", "Cross-select D1 pin 1". |
| Driver case | `crates/interface/cases/workspace-067-board-routing.case`, in `BUNDLED`, tag `workspace` | Pictures `workspace-067-routed`, `workspace-067-undone`. |

No codec entries: the board is stage 066's JSON document.

## Completion checks and what covers them

| Check | Covered by |
| --- | --- |
| 1. Route a B43 net through a via; cross-select its terminal in schematic, board and package views; undo one segment and inspect the disconnection | `routing::tests::a_net_routed_through_a_via_is_cross_selected_and_undone` (DRIVE unrouted then routed in three edits; connected; stage 068's check passes; D1 pin 1 picked at its schematic point, under its pad on the bottom face and as package D1 pad 11 resolves to one pin with both tracks and the via on its island; undoing the last segment leaves islands {Q1 pin 2 + 2 copper}, {D1 pin 1}, {J2 pin 1} and the check reports `Open` naming D1 pin 1); `a_route_keeps_its_net_and_its_faces`; `footprints_keep_their_terminals_and_the_outline`; Laboratory test and case |
| 2. Trace resistance and current capacity as closed forms in the inspector | `routing::tests::the_inspector_gives_closed_forms` (10 mm of 0.3 mm track and one via: 17.696 mΩ against the formulas worked independently; 0.999 A for the tracks, the barrel above it; microstrip 127.02 Ω; out-of-fit refused); `driver::panel::board_routing::tests::drive_is_routed_through_a_via_and_one_segment_undone` (the inspector line); case |

## Replay

```sh
cargo test --locked -p lince-ecad routing
cargo test --locked -p lince-interface board_routing
lince-interface drive crates/interface/cases/workspace-067-board-routing.case
```

Laboratory → **Board routing**: "DRIVE · 3 terminals · 2 connections unrouted · …". **Route next
segment** three times: "DRIVE · 3 terminals joined · routed · revision 5" and "Inspector · DRIVE ·
2 tracks, 10.000 mm · 1 via · 17.696 mΩ in series · carries 0.999 A at a 10 K rise (IPC-2221,
external) · microstrip 127.0 Ω". **Cross-select D1 pin 1**: the three views → "D1 pin 1". **Undo
segment**: "… 2 connections unrouted · revision 6 · islands: Q1 pin 2 + 2 copper | D1 pin 1 | J2
pin 1". Observed: not run.

## Remaining limits

- Routes are typed as steps; there is no pointer-driven router, no push-and-shove and no
  autorouter. Two copper faces, straight segments, through vias only (the D11a.1 subset).
- The "package view" is the package occurrence and its pad names; no 3D package body is shown,
  and 062's exact geometry and 063's takeoff are not read by routing (nothing in this subset
  needed them beyond their being on the branch).
- Net resistance as a sum is exact for a chain; a branched net needs a network reduction (not
  built). Capacities are IPC-2221's empirical fit, external layers only, at a stated rise.
- No measured routing or commit latency.

## Least sure to compile

- `routing.rs`: `pick`'s `continue` inside the `match view` arm that otherwise yields an `f64`;
  `connectivity`'s `or_insert_with` closure pushing into `islands`.
- `board_routing.rs`: `b43_drive_segments().get(self.routed).cloned()` in a `let … else`.
