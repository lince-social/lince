# Stage 016 — handoff note (agent, 2026-12-05)

Notes beside `016-query-only-the-authorized-part-of-a-scene.lingua`, which agents do not edit.
Branch `stage-016`, cut from `main` (stages 005a–005c, 012a, 018, 019, … merged). **Nothing here
was compiled or run by the agent** (the swarm's rule): the code, the tests and the case wait for
CI and the manager's run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Authorized queries | `crates/journal/src/model/query.rs` | The serving side of the one store's model documents. `Grant` (sources and `Fields`), compiled per principal to a `Mask` (schema, epoch, fields: SH.R3, D04.7); epochs counted per principal. `Server` keeps one **projection per principal and grant epoch** (D04.2's default): the authorized occurrences with only the granted fields, a spatial index and a semantic index (by definition, and by name when names are granted). `query` answers a bounded `Query` (region, name, definition, page of 1 to 256, cursor) from the projection alone; `Reply` has an explicit byte encoding (`encode`, `digest`). `note(doc, ops)` updates every projection for the placements an accepted edit touched (and the frame descendants of a moved or reparented one), and returns the subscribers who heard a change they may see. `attach` refuses a reply made under an earlier epoch; `Captured`, `check` and `confirm` handle captured multi-selections |
| Spatial index (D04.1) | `crates/journal/src/model/query/grid.rs` | Named: **a hashed grid keyed by integer cells** (one level, occurrences being points until definitions carry extents). Below `LINEAR_BELOW` = 64 entries, or when a region covers more cells than the index holds entries, a linear scan (kept while it wins). `Interest`: a set of cell-id ranges, one per row (D04.7) |
| Fixture B34/B36 | `crates/journal/src/model/query/fixture.rs` | One room, three overlapping sources (`hosting.json`'s `fixture-public`, `restricted-interior`, `host-private`): 48 public shelves and 4 public display cases each holding an interior module, 32 interior brackets, 16 host annotations with Records. Grants: host (all), editor (public + interior, no Records), visitor (public; poses and names). Narrowed: the editor loses the interior, the visitor loses names (B36's narrow viewer losing a field grant). `hidden(doc, n)`: n host annotations spread through the queried region |
| Laboratory section | `crates/workspace/src/scene/authorized.rs`, `crates/workspace/src/scene.rs` | "Authorized query" in the Showoff's Scene document inspector, collapsed by default, built with the same `look` controls as its other sections: "Load the B34/B36 room", "Ask as host / editor / visitor", "Query the room", "Next page of the room", "Narrow this participant's grant", "Deliver the first page late", "Add 10,000 hidden objects", "Capture this page", "Check the captured selection"; lines Room, Grant, Reply, Bounds of the matches, Index, Same reply bytes, Captured selection |
| The Program's part | `crates/interface/src/scene_doc/authorized.rs`, `crates/interface/src/scene_doc.rs` | Runs those on the command's worker. The room is a `ModelStore` in the Program's data directory (`showoff-authorized`); "Add 10,000 hidden objects" is one edit accepted by the store, then `Server::note` |
| Driver case | `crates/interface/cases/workspace-016-authorized-query.case`, in `BUNDLED`, tag `workspace` | The showcase end to end |

## Rules the serving side keeps

- An occurrence is delivered only when the source of its definition, of every definition above
  it in its placement's composition, and of every frame parent of its placement is granted: a
  public assembly delivers no restricted part inside it, and nothing posed in a restricted frame
  tells where that frame is.
- A filter needs its field: a region needs poses, a name filter names, a definition filter
  definitions (otherwise `Refused::Field`), so a filter cannot test a withheld field.
- Totals and bounds are over the projection's matches; the reply carries the grant's epoch, not
  the document's revision (which changes with objects the principal may not see).
- A cursor from an earlier epoch keeps its position only; the page, total and bounds are the
  current grant's, flagged `regranted`.
- A deleted captured member and a revoked one are both `Unavailable`.
- Epochs are per principal, so a principal does not learn when another's grant changes.

## Completion checks and what covers them

All unit tests: `cargo test -p lince-journal -- model::query`.

| Check | Covered by | Notes |
| --- | --- | --- |
| 1. Query across overlapping allowed and restricted sources in B34/B36 | `each_participant_sees_only_its_sources_and_fields` (totals 104 / 88 / 52; sources and fields per participant), `a_public_assembly_delivers_no_restricted_part_inside_it` (a denied name answers byte-identically to a name nothing has), `nothing_posed_in_a_restricted_frame_is_delivered` | |
| 1. Narrow the grant during paging; fields, counts and bounds | `a_grant_narrowed_during_paging_discloses_nothing_it_no_longer_gives` (editor and visitor: page 2's items, total, bounds and next cursor equal those of a principal that only ever held the narrowed grant), `a_field_filter_the_narrowed_grant_withholds_is_refused`, `a_late_reply_made_under_the_old_grant_cannot_attach`, `epochs_are_counted_per_principal` | B34's "late old-grant query cannot attach" |
| 2. 10,000 objects the principal may not see: reply byte-identical | `ten_thousand_hidden_objects_leave_every_reply_byte_identical` (editor and visitor; region pages 1 and 2, the full listing, name and definition queries), `the_one_store_serves_the_same_replies_after_an_edit_and_a_reopen` (through `ModelStore::accept` and a reopen) | |
| 2. Latency within the recorded noise | Deterministic part: the same test asserts equal `Work` (cells probed, candidates tested) before and after. Timed part: `measure_query_latency_with_ten_thousand_hidden_objects` (`--features measure`, `#[ignore]`): 9 interleaved rounds of 200 queries; the noise is the spread of the medians before; the median after must lie within it | Not measured. No machine-specific timing is asserted |
| Captured multi-selection revisions | `a_captured_selection_tells_current_changed_and_unavailable_members` (moved → changed, removed and revoked → unavailable, `confirm` refuses a stale selection) | Prepares B40 |
| Sparse subscriptions (D04.7) | `subscriptions_hear_only_changes_their_principal_may_see` (10,000 hidden objects tell the host alone), `an_interest_is_cell_ranges` | |
| Spatial index (D04.1) | `the_grid_finds_what_a_linear_scan_finds` (random inserts, moves, removals; 10 to 5,000 entries), `queries_are_bounded` | |
| Incremental upkeep | `a_projection_rebuilt_from_the_document_answers_as_the_one_kept_up_to_date` | |
| Showcase | `scene_doc::tests::the_authorized_query_answers_each_participant_in_the_showoff`; `workspace-016-authorized-query.case` | |

## Replay

```bash
cargo test -p lince-journal -- model::query
cargo test -p lince-journal --features measure -- --ignored measure_query_latency
cargo test -p lince-interface -- scene_doc::tests::the_authorized_query
cargo test -p lince-workspace -- scene::authorized
cargo xtask workspace showcase <new-directory>   # includes workspace-016-authorized-query.case
```

In the program: Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Scene document** →
**Authorized query** → **Load the B34/B36 room**. Expected: the visitor's first page "Reply: items 1
to 8 of 52 · fields pose, name · … bytes", "Index: a linear scan of 52 candidates"; the editor's
"of 88", then after **Narrow this participant's grant** and **Next page of the room** "items 9 to
16 of 52 · under the narrowed grant"; **Deliver the first page late** refused; after **Add 10,000
hidden objects** the visitor's first page again reads "Same reply bytes as before the hidden
objects: yes" with the same 52 candidates.

## Limits

- **Not compiled, not run, not measured.** Places most likely to need a fix: the closure
  `named` in `Server::query` (used inside another closure and the loop), the struct literal in
  `entries` whose last field moves the occurrence the earlier closures borrow, the disjoint field
  borrows in the Program's `Narrow` and `Hide` arms, and the case's waits on lines that are
  paragraphs.
- The projection is rebuilt by walking the whole document at each grant change (grant time, not
  query time); edits update it per touched placement in `Server::note`, which builds a
  parent-to-children map of the whole document only when a batch moves or reparents a frame.
  This is not yet on stage 012a's `lince-incremental` engine.
- Occurrences are points: no definition carries an extent, so the grid has one level and bounds
  are boxes of points.
- No existing policy/actor/ceiling code (stage 02's trusted-local authority, Organ sessions) is
  connected: principals are names and grants are given by the host's code. Hosted mounted Sands
  and Areas do not use this query path yet. There is no network: replies are bytes in process.
- Post-filtering a shared index with padded pages (D04.2's alternative) is not built.
- The case's driver timeout and whether every control fits the 1920 × 2000 output are untried; the
  10,000-placement edit is written with one sync.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
