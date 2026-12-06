# Stage 041 — handoff note (agent, 2026-12-05)

Notes beside `041-furnish-a-room-with-fiote-and-continue-by-hand.lingua`, which agents do not edit.
Branch `stage-041`, cut from `main` with `stage-030` merged (030 was not on main yet; its two
conflicts with main's doorway controls in `canvas_host/topology.rs` and `topology/controls.rs`
were resolved by keeping both sides). **Nothing here was compiled or run by the agent**: the
code, the tests and the case wait for CI and the manager's run. The stage is not passed. No test
or showcase contacts a model provider: Fiote's provider is a scripted Actor.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Room grant | `crates/journal/src/model/delegation/room.rs` | `Room { frame, min, max, assets }`: the room's frame placement, the box (in the frame's coordinates) every piece stands in, and the definitions the Actor may place (at most 32, distinct, parts or devices of the document). `Furnishing` ties it to a delegation. Fixture `furnished_room()`: a living room 4 × 2.7 × 5 m with a rug, a hall six metres along X, and a furniture catalogue (another document, `source: Some(catalogue)`) supplying a sofa, a table, a lamp, a rug and a piano; `grant()` permits the sofa, the table and the lamp |
| Furnishing delegation | `crates/journal/src/model/delegation.rs` | `Desk::furnish(store, delegator, agent, room, budget)`: a stage 012 delegation whose scope is the room frame, plus the room. `Desk::rooms`, `Desk::room_of` |
| One command path (D02.7) | same | New `Operation::Place { asset, parent, at }` and `Available::Place { asset, parent }`, planned into one `DocOp::Place` with the typed coordinates kept, through the same private `command`, `accept_guarded` and receipts as every other operation. The same `offer` computes both clients' view: an Actor sees its room's assets (`Offer::assets`: key, object, name, supplying document) and `Place` in its room's frame only; the room's own placement is readable to it and never editable (no `Move` / `PlaceCopy` of the frame). The native controls see `Place` of any part definition in every furnished room, so the Actor's offer stays a subset of the native one. An Actor's `Place`, `PlaceCopy` or `Move` into its room's frame must stand inside the box: else `Refused::OutsideRoom` and nothing changes |
| Requests side by side | same | `Desk::queue(store, id, brief, reading)`: a request with a brief (`Ask::brief`) that waits beside the delegation's others instead of superseding them, up to `MAX_WAITING` (8; then `Refused::Busy`), each with its own offer, context and receipt; each is answered or cancelled on its own. `Reading { server, session, selection, cap }` carries 017's context (D04.8: byte cap, aliases, deterministic order, deltas on the captured revision) into a queued request. `ask` and `ask_in_context` keep their behaviour and signatures (now through one private `capture`) |
| Persistence | same | Desk file format 2 adds the rooms after the history; a format 1 file (stage 012) still opens, with no rooms |
| 012's laboratory | `crates/interface/src/scene_doc/delegation.rs` | Names an `Available::Place` ("place a new Sofa in …"); the bracket showcase has no room, so nothing it shows changes |
| Laboratory | `crates/interface/src/driver/furnish_room.rs`, `driver.rs`, `driver/panel.rs` | "Furnish a room" on the Laboratory panel, in a row of its own, run in a thread like "Parts catalogue": the fixture on a scratch store (a `tempfile` directory, removed with the run), the grant, three queued requests with Fiote's context, the sofa and the table placed, the lamp's request cancelled and its late answer refused, a lamp outside the room and a piano refused, the table moved by hand, save and reopen with every receipt, the lamp placed in the reopened room, and the meter (native commits and provider answers apart). Lines and status in the panel's results |
| Driver case | `crates/interface/cases/workspace-041-furnish-a-room.case`, in `BUNDLED`, tag `workspace` | The showcase's status and every line |

## Completion check

| Check | Covered by |
| --- | --- |
| Let Fiote place furniture, cancel an outstanding request, move one created object manually and reopen the result | `lince_journal::model::delegation::room::tests::fiote_furnishes_the_room_a_request_is_cancelled_and_the_operator_continues_by_hand` (offer, permitted assets from the catalogue, three requests waiting side by side with contexts, sofa and table placed with typed decimals and the delegation's actor in the receipts, the lamp cancelled and its late answer refused with the revision unchanged, the table moved natively, save / snapshot / reopen with the same revision, receipts, room and pieces, then Fiote's lamp and a native undo after the reopen); `driver::furnish_room::tests::fiote_furnishes_and_the_operator_continues_by_hand`; the case |
| 07.P03 refusals: no guessed target, no stale acceptance, no loss of manual use | `answers_outside_the_room_or_its_assets_change_nothing_and_native_use_goes_on` (outside the box, a piano not permitted, a move of the room, a frame outside the scope, a move out of the room; refused answers use no edit; no provider; the operator places and moves in the room and moves the room itself) |
| 07.T08 concurrent requests keep their destinations apart, share the pool | `concurrent_requests_keep_their_rooms_and_results_apart` (8 waiting then `Busy`; a second room's queue is its own; answered out of order, each piece lands in its own room; a living room request cannot place in the hall; 012's `ask` still supersedes) |
| Desk file compatibility | `a_format_one_desk_opens_without_rooms` |

## Design items

- **D02.7 One command path** — furnishing adds one typed operation to 012's path; native and
  delegated placements share the offer, the availability check, `accept_guarded`, the receipts
  and the history. Queued requests do not refuse each other. *Not done:* drafts as local queues of
  unpublished operations are the overlay's (`model::overlay`), not this desk's; the canvas broker's
  Fiote scene requests still go through the first store, as 012 noted.
- **D04.8 Fiote context** — reused from 017 unchanged; a queued request carries a whole context
  or a delta from the session's last revision.

## Not done, and places unsure to compile

- Pieces are points: the box bounds a piece's origin, not its footprint; no collision or clearance.
  Rotation is the identity for `Place` (a later `Move` keeps it). No parametric values or reusable
  instances beyond `PlaceCopy`.
- The room's assets are definitions already in the document (supplied by the catalogue document);
  importing a new asset from a catalogue is not part of this stage.
- Native `Place` is offered in furnished rooms' frames only, not at the root.
- The Laboratory runs a scripted replay; the operator does not drag pieces on a canvas here.
- Unsure: the disjoint field borrows in `room/tests.rs`'s `queue` helper (`&f.server`, `&mut
  f.session`, `&mut f.desk`, `&f.store`); `Scripted(furnisher(at)).answer(ask)` on a temporary;
  `map_or("a piece", |d| &*d.name)` in `furnish_room::placed`; the `Option<(&Server, &mut Session,
  &[Occurrence])>` helper argument mapped into `Reading`. The case has not been run: whether the
  panel's results show all fourteen lines at 1920 × 1200.

## Replay

```sh
cargo test -p lince-journal -- model::delegation
cargo test -p lince-interface -- driver::furnish_room
lince-interface drive crates/interface/cases/workspace-041-furnish-a-room.case
```

Observed: not run.
