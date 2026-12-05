# Stage 017 — handoff note (agent, 2026-12-05)

These notes go with `017-give-fiote-the-context-of-a-selection.lingua`, which agents do not edit.
Branch `stage-017` was cut from `stage-012`, then `stage-014`, `stage-016` and `main` were merged
in. **The agent compiled and ran nothing** (the swarm's rule): the code, the tests and the case
wait for CI and the manager's run. The stage has not passed. No test or showcase contacts a model
provider.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Fiote context (D04.8, 04.T06) | `crates/journal/src/model/context.rs` | `Session` (one per principal): `serve(server, doc, Request { selection, outside, cap, since })` returns `Served::Whole(Context)` or `Served::Delta(Delta)`. `resume(server, doc, &Continuation)` gives the next page. A `Context` carries: units (`"m"`); the local `Frame` (the nearest frame parent every member is posed in, or the root, by alias, with its root pose); `bounds` of the delivered members in that frame; the identities first told on the page (`(Alias, Occurrence)`); members with the granted fields only (poses written in the local frame); permitted nearby items (at most 16 within 1 m of the bounds, nearest first, then in occurrence order); `Omitted` (withheld fields, unavailable members, members left for later pages, nearby items not given); and `next: Option<Continuation>` |
| Byte cap | same | `MIN_CAP` 1,024 to `CAP` 32,768 bytes. A page holds members while they fit (64 bytes are kept back for counts that grow), then nearby items once every member has been given. `Context::encode` / `Delta::encode` are the bytes delivered |
| Session aliases | same | Aliases are `u32` from 1, in the order the session first served each occurrence. Each identity is told once per session; after that, pages and deltas name it by alias alone. Sessions are per principal, so no alias crosses from one grant to another |
| Revisions and deltas | same | `selection` is stage 016's `Captured { epoch, members }.revision()` over each member's delivered item revision. `revision` digests that, the nearby items' captured revision, the fields, the unavailable count and the frame. A request whose `since` names a revision the session remembers (the last 4), under the same epoch and fields, gets a `Delta`: the members changed or added, the removed aliases, and the nearby list if it changed. The delta is used only when it fits the cap; otherwise the whole first page is served |
| Continuations | same | A `Continuation { handle, revision, after }` (the session keeps 16 open). `resume` rebuilds the context and refuses with `Refused::Expired` once the revision differs: a member moved, deleted or no longer granted, or a new epoch |
| Serving side | `crates/journal/src/model/query.rs` | New `Server::item` (one occurrence from the principal's projection) and `Server::near` (projection-only region lookup, ordered by gap to a box, `skip` left out, with the total). Stage 016's grants, masks and epochs are reused; no second grant model |
| 012's Actor view | `crates/journal/src/model/delegation.rs` | `Ask.context: Option<Served>`. `Desk::ask_in_context(store, id, server, session, selection, cap)` captures a request carrying the context. It is read under the delegator's grant (the session's principal must be the delegator), counts selected occurrences outside the delegation's scope as unavailable (not told apart from denied ones), and gives a delta from the session's last revision when one applies. New variant `Refused::Context` |
| Fixture selection | `context::display_corner` | B34/B36's four display cases with their interior modules, four host annotations and four public shelves: 16 occurrences from three sources |
| Laboratory | `crates/workspace/src/scene/fiote_context.rs`, `scene.rs`; `crates/interface/src/scene_doc/fiote_context.rs`, `scene_doc.rs` | A "Fiote context" section in the Scene document inspector, Showoff only, collapsed by default, after "Authorized query", built with the same `look` controls. Store `showoff-fiote-context` lives in the Program's data directory. Buttons: load the room, read as host or visitor, select the display corner (cap 2,048) or 10,000 hidden annotations (cap 32,768, added as one edit), ask for the whole context, ask for what changed since, next page, move a selected object by hand (through `Desk::native`), and ask Fiote with this context (delegates the corner's placements in the reader's name). Lines: context (whole or delta, revision), frame and units, bounds, withheld fields, unavailable count, nearby and later pages, bytes within the cap, and Fiote's request |
| Driver case | `crates/interface/cases/workspace-017-fiote-context.case`, in `BUNDLED`, tag `workspace` | The showcase end to end |

## Completion checks

| Check | Covered by |
| --- | --- |
| Same selection from two permissions; omitted coverage; an expired continuation after the target changes | `model::context::tests::two_permissions_give_two_contexts_and_a_changed_target_expires_the_continuation`. The host gets 16 members, withholds nothing and pages under 2,048 bytes. The visitor gets 8 members, 8 unavailable, with definition, source, record and overridden withheld, and every member and nearby item is one it may see. Moving a shelf expires both continuations, and both revisions change. Also covered by `scene_doc::tests::the_fiote_context_is_given_in_the_showoff` and the case |
| 10,000 items under the byte cap; one edit, then a delta | `model::context::tests::ten_thousand_items_stay_under_the_cap_and_one_edit_gives_a_delta` (B45 grid of 10,000). Page 1 and page 2 are each at most 32,768 bytes; a fresh session gives byte-identical output. One move gives a `Delta` with 1 changed member, no removal, one identity told, and fewer than a tenth of the bytes; the old continuation expires. An unchanged context gives an empty delta; an unknown revision gives the whole context. Also covered by the Program test and the case |
| The delegated Actor sees the context | `model::context::tests::a_delegated_actor_is_asked_with_the_context_of_its_selection` (wrong principal refused; scope plus missing gives 12 unavailable; the pending ask carries it; a delta on the second ask) |

## Replay

```sh
cargo test -p lince-journal -- model::context
cargo test -p lince-interface -- scene_doc::tests::the_fiote_context
cargo test -p lince-workspace -- scene::fiote_context
lince-interface drive crates/interface/cases/workspace-017-fiote-context.case
```

Observed: not run.

## Limits

- **Not compiled, not run, not measured.** The places most likely to need a fix:
  - the closures in `Session::delta` that push to `identities` while calling `self.identity(.., &identities)`;
  - the `since.and_then` closure in `serve`;
  - the disjoint field borrows in the Program's `select`, `move_one` and `hand`;
  - whether the section's lines fit the case's 1,920 × 2,000 output.
- Nearby items count as given only from the page that gave them. A delta that says the nearby list is unchanged assumes the Actor saw it whole.
- The frame is the nearest common frame parent. Rotated or scaled frames are written relative to it, but the fixtures only exercise the root frame.
- Fields, relationships and operations beyond the granted occurrence fields are not described. Supported operations stay in 012's `Offer` beside the context.
- The Actor's principal is the delegator's name on the serving side. It is not tied to Organ sessions or Agent Records.
- The card's completion boxes and handoff line are the owner's to fill in the `.lingua`.
