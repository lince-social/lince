# Backend boundary (package D): decisions

Where the design (`02b` Part 5, `04c` C13, `05f`, `05s` D1–D8) leaves a gap, or where this
implementation reads or deviates from it. Each entry: the gap or deviation, the choice, the reason.

## Where the parts live

| Part | Path | Why there |
| --- | --- | --- |
| Row keys, result sets, snapshots, deltas, list operations, patches, the consumer's mirror, the Cell's per-consumer feed, arrangement (groups, nearest date) | `crates/nucleus/src/rows*` | Pure data and algorithms, no IO. The new program's Content thread can hold mirrors without linking the engine; every backend crate already depends on `nucleus`. |
| The dependency index: query footprints and fact changes | `crates/protein/src/dependencies*` | It reads the Protein query model and the Record schema, which `protein` owns. |
| Subscriptions, the adapter for whole-row consumers, the new requests | `crates/transport/src/session/subscriptions.rs`, `protocol.rs` | The session already owns subscriptions, scoping and permissions. |

## D3 — revisioned row changes

1. **Two consumer kinds on one session, one evaluation.** `subscribe` keeps today's whole-row
   messages (`snapshot`, `update`); `watch` opens a revisioned subscription (`row_snapshot`, then
   `row_delta`). Both kinds of subscription with the same query share one evaluation per pass,
   exactly as aliases did before.

2. **The adapter shares the Cell's result instead of replaying deltas.** The Cell must keep the
   materialised result of every live query anyway, to diff it. A whole-row consumer receives that
   result's `Arc<Vec<Value>>` when it changed: zero copies, the same allocation the old code
   shared. To prove the revisioned chain is exact, builds with debug assertions also run every
   whole-row delivery through a `Feed` and replay it into a `Mirror`, asserting the mirror rebuilds
   the delivered rows. Every existing session test, and the old interface's tests in debug builds,
   therefore exercise the chain. (A real replay would deep-copy the whole result per change for
   consumers that are about to compare it whole anyway.)

3. **Row keys are a fixed 64-bit hash of the row's identity** (`uid`, else `id`, else its content):
   FNV-1a then the SplitMix64 finaliser, the same in every process and build. So a consumer that
   holds Record ids can test membership in a keys-only result (`key_of(uid)`) with no row data, and
   keys may cross the wire. A repeated identity gets the key of its occurrence. A hash clash between
   two identities in one result is resolved the same way and flagged, and membership tests then
   fall back to a scan; a consumer's Record store is keyed by Record id, never by row key, so a
   clash across subscriptions is harmless.

4. **Unchanged rows are found by a 128-bit content fingerprint** (two salted SipHash-1-3 passes,
   object members combined regardless of order, because `serde_json` maps keep insertion order in
   some builds). Field patches compare values exactly; only the "did this row change" test is
   probabilistic (about 2⁻¹²⁸ per changed row).

5. **List operations.** Removals from the end, then moves of the keys outside one longest increasing
   subsequence (each placed right after its predecessor in the new order), then insertions at final
   positions. Operations apply in sequence. When they would number more than a quarter of the list
   (at least 16), or placing the moves would cost more than 4 million element steps, the delta
   carries one `splice` of the whole key list instead: the consumer keeps every row it holds,
   because rows are keyed.

6. **Rows travel once.** A delta's `rows` holds full rows for keys that are now inside the
   consumer's window and that it did not hold; `insert` carries only the key. Every message names
   the window it leaves the consumer holding, so a demand change in flight is never ambiguous.

7. **Row revisions are the session's evaluation epoch.** `Row::rev` and `Patch::rev` carry the
   number of the evaluation that produced them. Evaluations of one session are sequential, so a
   later epoch reflects a newer database state; a store shared by several subscriptions keeps the
   newest value of each field. (There is no per-Record revision in the database to use.)

8. **The catch-up chains from the last sent state, not the acknowledged one.** `02b` writes
   `diff(shadow@acked → current)`. In process nothing sent is ever lost, so the consumer will apply
   everything sent; diffing from the last *sent* result keeps `delta.base == previous revision`
   (B1) without discarding the deltas in flight. The window only bounds how many are outstanding.

9. **One ordered stream per session.** No separate `stamp`: the session emits all its messages in
   one order, a receipt for an edit is the reply to its request, and the row changes the commit
   causes come from the fact pass that follows. Lanes (D2) can split the stream later; the order
   they must preserve is this one.

10. **A row that is not a JSON object** travels as its single field `""`; `Row::to_value` returns it
    unwrapped. No current source produces one.

## D4 — the dependency index

1. **A footprint per query, a change per fact batch.** A local Record query's footprint lists the
   Record properties that decide membership (`filter`), position (`order`), the row (`row`), and the
   properties of *other* Records or shared tables it reads (`cross`). A batch of facts becomes the
   properties changed on each Record. A query is affected only if the change touches its cross
   reads, or touches a Record in its result in a property it reads, or touches a Record outside it
   in a property that decides membership (or, with a limit, order).

2. **Over-approximation on both sides, never under.** Unknown predicates, fields, includes, sources,
   aggregates, page cursors, reads scoped to a subject, and facts of any shape not understood count
   as "everything". Understood facts: the collaborative text edit (`{"collab":true}`), property
   changes with a change id (`{"change_id","changes":[{"property"}]}`), and Assertion changes.
   A fact with no payload is not understood: record creation writes exactly that shape, and a new
   Record must enter every result it matches.

3. **Records are ordered by title first, and a title edit is placed, not re-run.** Every multi-row
   Record query is pre-sorted by `(lower(head), uid)` before its explicit order, so `head` is in
   every such footprint's order. When the result's order depends on titles alone (no explicit
   order, or one `asc`/`desc` on `head`), it has no limit and its rows carry `head`, a title edit
   re-reads the changed rows and moves each to its place by binary search (`TitleOrder::compare`,
   the Record source's own keys); debug builds assert the result stays sorted. Otherwise a title
   edit re-runs the queries that hold the Record (or, with a limit, could gain it).

4. **Row re-reads.** When only rows can have changed (the change touches row properties of Records
   in the result, nothing that decides membership or order), the query is run again restricted to
   those Records (`uid_eq`, or `any` of them, at most 16) and the rows are replaced in place. If they
   do not come back exactly, the whole query runs.

5. **Reads scoped to a subject stay opaque**: what a person may read can depend on any property
   through read rules. The local interface, which is the case the gates measure, is unscoped.

6. **A slug change is a change anywhere**: slugs are claimed, so changing one can move it between
   Records; and every Record query excludes the local Cell's Record by slug.

7. **Paused and lagging subscriptions are not evaluated.** An affecting change marks them stale;
   they are evaluated once, in full, when they can send again. Membership tests against a stale
   result would be wrong, so a stale subscription always counts as affected.

8. **Measurement hooks.** `Session::query_runs()` counts full runs, row re-reads, unaffected and
   deferred subscriptions, and the runs the rule before the index would have made (per subscription
   it would have evaluated). Engine counters `cell-query-unaffected`, `cell-query-rereads`,
   `cell-query-deferred` and `cell-query-catch-ups` mirror them.

9. **Figures** (`tests/revisioned_rows.rs`, debug build, 1,000 Records, 8 distinct queries live
   behind 16 subscriptions — a whole-row and a revisioned consumer of each — among them the old
   interface's all-Records list, a page of 200, two Record cards, a due-date list, a text search, a
   top-50 by quantity and a fact log). Query runs per edit, before (the rule this replaced, aliases
   counted once as they ran) → after (full runs + row re-reads):

   | Edit | Before | After |
   | --- | --- | --- |
   | title of a Record on the page and in a card | 7 | 4 + 2 |
   | quantity of a Record in a card | 8 | 3 + 2 |
   | due date | 8 | 2 + 0 |
   | body | 7 | 4 + 2 |
   | title of a Record in the search only | 6 | 4 + 1 |
   | quantity of a Record on the page | 8 | 3 + 1 |
   | due date of another Record | 8 | 2 + 0 |
   | quantity through `SetQuantityExact` | 8 | 3 + 1 |
   | **total** | **60** | **25 + 9** |

   Every view is compared with a fresh execution of its query after every edit. The remaining full
   runs are the opaque fact log, the limited queries that a change of title or quantity can reorder,
   and the text search a title edit can change.

## D5 — demand-aware subscriptions

1. **`Demand`** = live or paused, a window of positions (`None`: all), a field mask (`None`: all),
   keys only. It changes with `demand`, without re-subscribing; the next message covers the
   difference (rows entering the window; a changed mask resends the window's rows in full).

2. **Arrangement is part of the query, not the demand.** Grouping on two axes and the nearest-date
   order change the result's order, so two consumers with different arrangements have different
   results: a `watch` carries an optional `Arrange`, and `arrange` changes it (the answer is the
   moves). The arranged order is the page order: by vertical group, then horizontal group, then the
   query's order (after the nearest-date order when both are set), so a window of 200 positions is
   the product's grouped page. Every row's group (`GroupCell`) and both axes' groups in order travel
   with the snapshot, and deltas carry the cells that changed.

3. **Group rules are the product's** (`05y` §4): one group per exact displayed value, "Unset" last in
   both directions, assignees and assertions grouped by their whole set, quantities ordered as exact
   decimals, text by its lowercase form. A group's id is a fixed hash of its key.

4. **Nearest date** orders by days between the field (default `due_date`) and the given `today`,
   nearest first, past and future alike, the earlier date on a tie, rows without the date last. It
   reads the first ten characters as a date, so an RFC 3339 time counts by its date; the product
   ignored such values.

5. **Keys only** sends the key list and the total; no rows, no patches. With fixed keys the consumer
   tests membership by computing `key_of(record)` itself.

## D7 — bounded backlog

At most 8 messages or 64 KiB (estimated) outstanding per revisioned subscription. Past that the
subscription is not evaluated: an affecting change only marks it stale. When acknowledgements bring
the backlog to 4 messages (and 32 KiB), the `acknowledge` request itself answers with one catch-up
delta covering everything since, after one evaluation. A snapshot clears the backlog (the consumer
discards whatever came before it). A burst of N commits therefore costs a consumer at most 8 + 1
messages and costs the Cell at most 8 + 1 evaluations of that query.

## D1 — the edit journal as the save point

1. **Where.** `engine::edit_journal`: one append-only file (`<data>/edits/edits.journal`), opened by
   `Cell::open` after the signers are installed, with one writer thread and one applier task.
   (`crates/journal` is the scene's journal and stays the Program workstream's.)

2. **Saved locally = the flush returned.** The writer gathers appends for up to 2 ms or 64 KiB,
   writes them in one call and calls `fdatasync`; each append's future resolves then, and the session
   answers `edit` with `journaled`. The applier then applies edits one at a time **in journal order**
   (the writer hands them over in the order it wrote them) through the ordinary
   `Action::ChangeRecord` path — authorization, rules, projections — and the applied result
   (`action_ok` or `error`) comes from `Session::completion`.

3. **One stored result per edit id** is the existing `record_change_receipt` table, written in the
   same database transaction as the change. A repeated request, or a journal replayed after a crash
   between the flush and the apply, finds the receipt and returns the stored result: no second
   effect. No lookup happens before journaling: the hot path stays one append.

4. **Recovery.** Opening the journal replays every readable frame, in order, then empties the file.
   A frame cut short or failing its checksum (8 bytes of SHA-256) ends the readable journal: it can
   only be the tail of an interrupted write, and an edit whose append did not return was never
   reported saved. While running, the file is emptied when everything in it has been applied and it
   has grown past 4 MiB.

5. **Never behind the engine gate.** A local session's `edit` bypasses the engine's access gate (as
   Fiote and speech requests already do): journaling touches no database state, so it never waits
   behind a refresh pass. The apply takes the gate as every write does, after the receipt.

6. **Scope.** Journaled edits are offered to the local (unscoped) session: an authenticated remote
   session must send signed Actions, and a signed journaled edit is not built yet. Text edits travel
   as `Mutation::Text` inside the same request and are journaled the same way; collaborative
   sessions (`collab_update`) still use their own path.

## Not built in this round

- **Relation views (C13).** A watch with `window: None` and a summary field mask already sends every
  member's summary fields, and the Record `links` include gives the links; "full rows for the Live
  members, by key" needs a key list in `Demand` beside the window.
- **D6, text edits as changes.** The engine already keeps accepted documents in memory and reuses
  history validation, but each text request still imports the accepted snapshot into a candidate
  document and exports a whole new snapshot, and `persist_text` reads and decodes the previous body.
  The plan: apply validated deltas to the live accepted document (discarding it from the cache on
  any failure, so the next access reloads from the database), export a snapshot only when the
  compaction is due, and skip the body decoding unless the body is a composition document.
- **Signed journaled edits** for authenticated remote sessions, and lanes (D2) as separate queues.
- **D8, remeasurement** in an optimised build under the measuring lock.
