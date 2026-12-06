# Stage 009 — handoff note (agent, 2026-12-05)

Notes beside `009-pin-a-second-presentation-of-the-same-content.lingua`, which agents do not
edit. Branch `stage-009`, cut from `stage-008` (not merged yet), with `stage-008`, `stage-007` and
`main` merged again before the push. **Nothing here was compiled or run by the agent**: the code,
the tests and the case wait for CI and the manager's run. The stage is not passed, and nothing is
measured.

## What was built

One content, several presentations, no second model (03.T06, 03.T07, D03.3, M2). The content is
a model document on the one store (`ModelStore`), read at its accepted revision (`seen()`); every
edit goes through `ModelStore::accept`. The leases are stage 019's `products::Shared` (counted
demand, fenced release), and the instance buffers are stage 019's World instance tables.

| Part | Where | What |
| --- | --- | --- |
| Presentations (03.T06) | `crates/world/src/presentation.rs` | `Presentations`: each presentation has its own `Anchor` (`Model { frame: SlotId, at }`: in a placement's frame, moving with the model, never written into it; `Screen { corner, offset }`: pinned to the view in logical px), its own `Layout` (size in metres or logical px, character advance and line height, the output's scale; `columns`, `rows`, `pixels`, word-wrapping `lay_out`) and its own focus (the `SlotId` it selected). One owns typed input (`input`, `give_input`, `target`); opening another does not take it, and closing the owner returns it to the one that had it before |
| Shared, leased demand (03.T07) | same | The readout of a revision (`readout(doc)`) is one draw product keyed by the document's id and the revision, leased by every open presentation (`frame`): made by the first, reused by the others. An edit makes a new key; the old one is released after `IN_FLIGHT` frames once nothing leases it (`settle`). `close` releases one presentation's leases and nothing another holds. `leases`, `leases_held`, `resident`, `resident_bytes`, `retiring`, `stats`, `shown` |
| One instance buffer for every view (D03.3, M2.R5) | same | `SharedScene`: a document's placements as one World instance table (one object row each, `ObjectGpu`), each view with its own camera, cull and list (`instances::cull_view`, `InstanceCulled::commands` with `INSTANCE_LIST_CAPACITY`, as the Stage's spatial frame does). `InstanceMemory` counts what the Stage's `WorldMemory` allocates for instances (the object buffer and the one instance list) and what each frame writes into staging (each view's list and view block); `copies_bytes` is R0135's per-view copies, for comparison |
| Laboratory | `crates/workspace/src/scene/presentations.rs`, `scene.rs`; `crates/interface/src/scene_doc/presentations.rs`, `scene_doc.rs` | "Second presentation" in the Scene document inspector, Showoff only, collapsed by default, built with the same `look` controls as the sections beside it. Store `showoff-board` (`grid(4, 4)`) in the Program's data directory; what the presentations chose (open, focus, input owner) is kept apart from the content in `showoff-board.presentations` |
| Driver case | `crates/interface/cases/workspace-009-second-presentation.case`, `BUNDLED` in `crates/interface/src/driver/suite.rs`, tag `workspace` | The showcase end to end |

No store format change, and no change to `crates/stage`: `WorldMemory` needs a Vulkan device, so
the counted model mirrors what it allocates (`INSTANCE_LIST_CAPACITY × 4` bytes and an object
buffer the size of the object table) instead of making it.

## Completion checks

| Check | Covered by | Expected |
| --- | --- | --- |
| Edit the content on a surface and read it on the HUD. Close one view, then both, and inspect the remaining source and resource leases | `lince_world::presentation::tests::an_edit_on_the_surface_reads_on_the_hud_and_closing_releases_only_what_no_view_leases`; `scene_doc::presentations::tests::the_board_reads_alike_on_the_surface_and_the_hud_and_closing_releases_its_leases`; the case | Both presentations lease one readout (made 1, reused 1). The surface keeps input when the HUD opens. Each has its own focus (Part 2, Part 3), anchor and layout (48 × 16 against 40 × 8, the HUD 640 × 320 pixels at scale 2). A typed x on the surface is one accepted edit; the HUD reads that revision with Part 2 at x = 0.75 m. Closing the HUD: input returns to the surface, 1 lease, 1 resident. Closing the surface: 0 leases, then 0 resident and 0 bytes after its last frame. The store's revision and document are unchanged by both closes and by a reopen, and Part 1 (the surface's anchor frame) did not move |
| A second view of 10,000 occurrences does not grow GPU instance memory | `presentation::tests::a_second_view_of_ten_thousand_occurrences_allocates_no_instance_memory`; the Program test; the case | `grid(10_000, 1)` as one instance table: 2 allocations (object rows, instance list). With 1, 2 and then 8 views, and after closing them all, the same bytes and allocations. Rows are uploaded once, each view writes its own list (≤ capacity, nothing dropped) and view block into staging, and the views' lists differ. Per-view copies would add 720,000 bytes for the second view |

Others: `presentation::tests::each_layout_wraps_the_same_readout_its_own_way`,
`lince_workspace::scene::presentations::tests::presentations_read_plainly`.

## Showcase replay

Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Scene document** → **Second
presentation** → **Open the parts board**. Then **Pin the HUD**, **Surface: select Part 2**,
**HUD: select Part 3**, the **X of Part 2 (m)** field and **Apply typed x**, **Reopen the parts
board**, **Give input to the HUD**, **Close the HUD**, **Close the surface**, **Open a second view
of 10,000 occurrences**. Replay:
`crates/interface/cases/workspace-009-second-presentation.case` through
`cargo xtask workspace showcase <new-directory>`. **Not run.**

## Limits and open points

- **Not compiled, not run, not measured.** Input latency, aggregate residency and last-demand
  release time (03.W03, 03.P03) are the manager's run.
- **The Stage does not draw the presentations.** A presentation is the binding (anchor, layout,
  focus, lease) a Stage surface or HUD layer would take. The surface's text is not drawn on a face
  of the World, and the HUD is not a Stage view: that wiring into `crates/stage` was not attempted
  blind. The second check is proved on a counted model of the Stage's instance allocations, made
  of the engine's World instance tables and per-view culls, not on Vulkan buffers.
- **The content is a model document.** The readout lists each placement and where it is, and the
  edit is a typed coordinate. A Sand's text (03.P03's "type into the spatial Sand") is not used:
  the model has no text field, and a Sand would need a Cell.
- **Presentation choices** kept beside the store are which presentations are open, their focus
  and the input owner. The anchors and layouts are the showcase's defaults; moving one
  (`Presentations::place`) is in the model but has no control.
- **Unsure to compile:** `use super::*` in `presentation/tests.rs` picking up the parent's private
  imports (`ObjectGpu`, `WorldViewGpu`, `INSTANCE_LIST_CAPACITY`, `DVec3`); `row.extend(word.iter())`
  in `wrap`; the guard over `Option<&mut (Held, u64)>` in `InstanceMemory::ensure`; the disjoint
  borrows of `self.views` and `self.products` in `Presentations::frame`; the
  `(s.store.as_ref(), s.presentations.as_mut())` pair in `scene_doc/presentations.rs`'s `tick`;
  the test's assumption that the second, low camera's list differs from the first's.
- **The case** has not been run: whether every control of the opened section fits the 1920 × 2000
  output.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
