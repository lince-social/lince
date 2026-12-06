# Stage 109 — handoff note (agent, 2026-12-05)

Notes beside `109-work-across-two-independently-governed-sources.lingua`, which agents do not
edit. Branch `stage-109`, cut from `origin/stage-108` (on 105), with `origin/stage-094`,
`origin/stage-092` (which holds 041) and `origin/main` (107, 089, 046, 096) merged. **Nothing here
was compiled or run by the agent** (the swarm's rule): the code, the tests and the case wait for
CI. The stage is not passed. No network, model or camera is touched.

Merges: the Laboratory's driver table, button rows and suite list conflicted three times
(105/108 against 094, then 041/092): every side kept. No codec change.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Organs | `crates/interface/src/operations/federation.rs` | `Source`: one independently governed Organ seen from outside: its own log of record events, the grants it gives (`Grant`: readable fields, key prefixes it may propose to, epoch), the credentials it issues (a `Credential` opens only the Organ that issued it), its receipts (a retry with the same request id gets the recorded receipt, nothing applied twice), `revoke` (a field or proposing withdrawn, a new epoch), `disconnect`/`reconnect`. `delegate`: Fiote's grant is Ana's narrowed to a scope, never wider (14.T03) |
| Sessions (D14.5) | same | `Session`: one per principal and Organ, with its own credential, window and replica of what its grant reads. A mutation goes to the subject's responsible Organ (`Organ::of`, the key's first part) through the actor's own session; while the Organ is away it is kept as a draft and never sent by itself; the person sends it again (`send_draft`). `refresh` re-reads after a grant changed, so withdrawn fields leave the replica |
| Deduplication (D14.3) | same | `Window`: a high-water mark, the contiguous mark, and at most `WINDOW` (8) remembered sequence numbers. New, late inside the window (merged once), duplicate, stale (older than the window); numbers that leave the window unseen are counted as lost, not waited for. A late, older revision of a key never replaces a newer one |
| A defined cut (D14.1) | same | Every composed `View` carries a version vector: per source its high-water and contiguous marks and whether it was reachable; `badge()` reads "as of home 6 · city 3", with "(up to n)" and "(partial: disconnected)" when they apply |
| Paging (D14.2) | same | `page(sessions, cursor, n)`: a k-way merge in key order with one cursor per source over each replica's ordered map; each page takes at most `n` rows from any source and reports how many it took |
| Composition (14.T01, 14.T03) | same | `fixture()`: Ana's home Organ (the doorway camera's descriptor row, the living room with its private precise position) and the city's Roads Organ, whose rows are stage 108's issues grouped and reviewed on stage 103's corridor (public: category, status with the reviewed change and estimate, the public cube-face cell, the report count only from three; private: reporters, evidence, station). Ana reads the city's public fields and may file `city/request/` items; Fiote reads what Ana reads, narrowed, and may furnish at home only |
| Two workflows on one path (14.T02) | same | `run()`: furnishing (Fiote places the sofa and the table, Ana moves the table by hand) and coordinating the kerb-ramp repair and the sofa's delivery (Fiote drafts the delivery at home; its city request is refused; Ana files it) through the same `Mutation`, `Receipt`, `Grant`, `Session` and composed view; stage 094's doorway camera gives Ana pixels and Fiote metadata only, and revoking Ana's viewing releases the camera (CV.W01/W04's handoff) |
| Laboratory | `driver/panel.rs` ("Two sources", beside "Site issue"); `civic::public_cell` made `pub(crate)` | Status line and lines |
| Driver case | `crates/interface/cases/workspace-109-two-sources.case`, in `BUNDLED`, tag `workspace` | The bench end to end |

## Completion checks

| Check | Covered by |
| --- | --- |
| Furnish a place and coordinate a repair or delivery; disconnect one source, revoke a grant, and check the remaining source, receipts, private fields and work drafts | `operations::federation::tests::the_workflows_compose_across_both_organs` (the whole `run`); `a_disconnected_source_keeps_drafts_unsent_and_a_retry_gets_the_same_receipt` (the city away: the request is a draft, the city's replica marked unreachable, home still accepts; after reconnect no receipt until Ana sends the draft; a retry gets the same receipt); `a_revoked_grant_narrows_one_principal_and_keeps_receipts` (Fiote loses the precise position and proposing, Ana keeps them, Fiote's receipts stay); `credentials_are_per_organ_and_delegation_never_widens` (no credential opens the other Organ; Fiote's city grant is a subset of Ana's; no city private field reaches either; a mutation for the city through the home session is refused) |
| Every composed view shows the version vector it was read at; a late event inside the out-of-order window is merged once | `every_composed_page_carries_its_version_vector_and_reads_no_source_whole` (pages of three in one key order across both sources, each with its vector and badge, at most three rows taken from a source); `a_late_event_inside_the_window_is_merged_once_and_old_ones_are_dropped` (1, 3, then 2 late merged and 2 again dropped; 20 makes 4 to 12 lost and 5 stale; at most eight numbers remembered; in a session the late event adds its row once and does not replace a newer revision) |
| Replay the composed workflows once every contributing stage has passed | Not done: it waits for 108, 107, 089, 041, 046, 094 and 096 to pass |

## Replay

```sh
cargo test -p lince-interface operations::federation
lince-interface drive crates/interface/cases/workspace-109-two-sources.case
```

In the program: Laboratory → **Two sources**. Observed: not run.

## Limits

- **Not compiled, not run, not measured.** Places least sure to compile: the `range::<String, _>`
  calls and the peekable k-way merge in `page`; the disjoint borrows of `f.city` and
  `f.ana_city` in `run`; dead-code warnings on items only the tests use (I removed the ones I saw).
- The Organs are in-process stand-ins (`Source`) for real Organs reached through Protein sessions
  and transports; events are delivered in memory. Real sign-in, the engine's
  `workspace_sync`/`transport` and the one store's per-principal servers (stage 016) are not wired
  here. The home source's furnishing goes through this module's mutations, not stage 041's
  delegation desk on the one store; the two share the shape (a scope, receipts, native
  continuation), not the code.
- Stage 107's reconciliation, 089's offline copy and 046's behavior detail are on the branch but
  not exercised by this composition; 096's watch is represented only through 094's feed access.
- Per-source bytes, query and focus latency and fairness (14.P01–P03's measurements) are not taken.
- The card's completion boxes and handoff line are the owner's to fill in the `.lingua`.
