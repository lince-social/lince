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

4. **Recovery.** Opening the journal applies, in order, every readable frame whose change has no
   stored result, then empties the file. A frame cut short or failing its checksum (8 bytes of
   SHA-256) ends the readable journal: it can only be the tail of an interrupted write, and an
   edit whose append did not return was never reported saved. While running, the file is emptied
   when everything in it has been applied and it has grown past 4 MiB, so at an open it holds the
   last run's edits, nearly always all applied.

   **An edit applied before the stop is skipped (25 November).** Every change commits its stored
   result (`record_change_receipt`, R18) with itself, so one indexed lookup tells a replay what was
   applied. First built, open applied every frame again; a text edit applied again loaded its
   document and re-measured its history before finding its stored result, and dropped the
   document from the cache, so each of a session's edits paid that load once more. The Program
   measured a Cell open of 5.9–9.3 s after a session of 20 title edits, against 1.32 s without.
   Repeating a text change (`apply_text_change_as`) now also looks up the stored result before
   loading anything. Measured (`tests/journal_open.rs`, debug, quiet, under the lock, 20 journaled
   title edits on a title with 220 changes of history; before / after, three runs each, round
   robin): opening the journal 2,136, 2,091, 2,124 ms → 51, 5.1, 6.9 ms. The first read of the
   document afterwards costs about 100 ms either way: loading a document measures its whole
   history once per process, a cost for the first edit that a stored measurement could remove.

   **The first read (25 November, later).** The ~100 ms was not the snapshot's own measurement:
   a load replayed every operation logged after the stored snapshot (up to 99, until the next
   compaction) through `prepare_replica`, each building a candidate that validated, imported
   again and measured the whole history. `AcceptedDoc::from_trusted_parts` imports the snapshot
   and those operations together, then validates and measures once — the same document, checked
   by a test comparing both ways. Used by `load_accepted_doc` and `stage_record_text_on`.
   Measured (`tests/journal_open.rs`, debug, under the lock, 25 November 22:56, load 5.3–6.0,
   package 93 °C): loading a title with 220 changes and 20 operations after its snapshot, round
   robin, three each — one by one 112.4, 111.7, 105.0 ms, together 8.6, 7.9, 8.2 ms; the first
   read after an open 8.9, 8.5, 9.9 ms (about 100 ms before). Storing the measurement with the
   snapshot would remove most of what remains (the snapshot's validation).

5. **Never behind the engine gate.** A local session's `edit` bypasses the engine's access gate (as
   Fiote and speech requests already do): journaling touches no database state, so it never waits
   behind a refresh pass. The apply takes the gate as every write does, after the receipt.

6. **Scope.** Journaled edits are offered to the local (unscoped) session: an authenticated remote
   session must send signed Actions, and a signed journaled edit is not built yet. Text edits travel
   as `Mutation::Text` inside the same request and are journaled the same way; collaborative
   sessions (`collab_update`) still use their own path.

## D6 — text edits as changes

Before, every collaborative text request (a client's delta, or the Cell's own `EditRecordText`)
did three passes proportional to the document or its history: it imported the accepted snapshot
into a candidate document (Loro's `fork` is the same encode and decode), re-validated the
candidate's whole history (a JSON export of every change, its inspection, its delete targets and
its metadata size), and exported a new snapshot.

1. **In place, owned by the writer.** `AcceptedDoc::apply_delta` and `AcceptedDoc::author_text`
   consume the accepted document and change it in place, with the same checks as
   `prepare_delta` and `prepare_text`. The writer takes the document out of the cache (under the
   import lock, which `collab_state` and `collab_since` take too): until its change commits no
   reader can see it, and a reader that needs the document meanwhile loads the committed state.
   On any failure the document is dropped and the next access reloads it from the database. If
   another holder still shares the cached copy, the writer loads its own.

2. **No stale cache.** The registry counts writes (a document taken for a write, a write's result
   cached, an invalidation). A load that overlapped any of them is returned but not cached, so an
   unlocked reader that loaded the old state during a write can never put it back after the
   write's result.

3. **The history byte limit stays exact without re-exporting the history.** The guard keeps the
   exact length of the whole history as JSON and its number of changes. The whole history is a
   header, the changes, and one separator between each two; changes are encoded independently
   (no peer compression). Before an apply, the last stored change of each peer the delta touches
   is measured; after it, that peer's changes from the same start are measured again (Loro merges
   a peer's consecutive changes, so the old last change may have grown) and replace it. Every
   oracle test now also checks this length against a full export, and new tests drive 60 mixed
   in-place applies from two peers (with merges) and 40 merged authoring steps against the
   candidate path, plus the exact-limit test on the in-place path.

4. **Snapshots on demand.** An in-place change drops the snapshot; `snapshot()` exports it when
   first needed: at compaction (every 100 operations) or for a joining client. The candidate paths
   (replicas from sync, the seed, `stage_record_text_on`) are unchanged and still export eagerly
   and check the snapshot size; on the in-place path the exact history limit bounds the document
   (a binary snapshot is smaller than the JSON history).

6. **Measured** (`tests/text_edit_cost.rs`, debug build, under the lock but with one build running
   (lince-interface), load average 12–14, package 93 °C; before = the parent of d13378ff, after = this
   tree; round-robin, three runs each of 120 keystrokes on a 100 KB body; median [range]):

   | Per keystroke | Before | After |
   | --- | --- | --- |
   | client delta, apply p50 | 44.2 ms [31.4–72.3] | 15.0 ms [12.2–36.6] |
   | client delta, apply p95 | 139.7 ms | 41.4 ms |
   | of which the guard (prepare) | 43.9 ms [23.3–46.8] | 1.8 ms [1.6–1.9] |
   | — candidate import / build / snapshot export / history validation | 30.0 / 6.8 / 5.0 / 0.7 ms | 0 / 0 / 0.08 / 0 ms |
   | — in-place import and settle | — | 1.1 ms |
   | of which persistence (transaction, fsync, whole body row) | 25.1 ms | 13.0 ms |
   | Cell text write (`EditRecordText`), p50 | 46.6 ms [39.3–70.1] | 23.9 ms [19.2–92.4] |
   | Cell text write, p95 | 109.2 ms | 32.1 ms |

7. **What stays proportional to the text.** The database row keeps the whole title and body
   (`UPDATE record SET head, body`), and the touched text is materialised for it; the record's
   previous body is still read once to check for compositions. Those follow the text's length,
   not its history.

## The adapter round (24 November, evening)

The Program's backend adapter (`crates/interface/src/adapter/**`) moved onto package D's messages;
its hand-off is a section of `crates/interface/HANDOFF.md`.

1. **Content's text sessions as document updates (D6, continued).** Content edits by byte splices
   on a `String` (Content C-12). The adapter keeps a replica of each Record document Content edits
   (`transport::text_replica::TextReplica`, from the snapshot `CollabJoin` returns) and applies the
   splices as the replica's own Loro operations; once no request is queued, each changed document
   leaves as one `ClientMessage::Edit` with `Mutation::Text` (Loro's JSON updates), which the
   edit journal saves and the Cell applies in place (D6). `Journaled` answers Content's
   `Receipt::Journaled { through }`, the applied result `Receipt::Synced { through }`. Rejected:
   positional splices applied by the Cell (positions not anchored to a version: a concurrent
   writer's change would misplace them); the whole-text action (`EditRecordText`: Loro diffs the
   whole body per keystroke, the 23.9 ms of D6's second figure); `CollabUpdate` (applied directly,
   so no "saved locally" point before the apply).
2. **Keeping Content's text and the replica equal.** The Cell's own changes (`CollabChange`)
   merge into the replica and reach Content as `Body::TextOps`, one splice per field. When
   Content's operations arrive made on a text that is not the replica's (a change it had not yet
   seen), they are rebased over the single splice between the two, and Content gets that splice
   rebased over its operations (`text::transform_lists`: insert/delete transformation, Content's
   insertion first at one place; a randomised test checks convergence). An update the Cell
   refuses leaves the replica holding what was refused: the adapter joins the document again
   and sends Content the difference, so the field shows what the Cell has. Interim limit, from
   Content's side: its session applies remote operations at their positions, so one that reaches
   it while it holds unsent operations can land off by their length.
3. **Fetch.** `engine::Engine::fetch_bytes(actor, source, max_bytes)`: a description asset
   (`asset:<record>/<digest>`, through the asset store's own read check), a file under Lince's
   data directory (`files/<path>`, normal components only, resolved and refused when it leaves the
   directory, local interface only), or an http(s) address (5 s to connect, 30 s in all, five
   redirects, read as it arrives and abandoned past the limit). Limits from requirements 01 §7.5:
   64 MiB local, 4 MiB remote, and never more than the request asks. The adapter runs eight at once
   and aborts a cancelled one without answering.
4. **Boards' typed actions.** `assert`, `retract`, `number` become `Mutation::Assertion`,
   `RetractAssertion`, `NumberAssertion` through the edit journal (the pinned concept when given,
   else the name; a target or else an address); `create_thread` and `create_message` engine
   actions, whose receipt names what they made; `stop` Fiote's `Stop`. The ontology's actions
   (Boards' commit 4cdb1239): `create_lingua` is `Command::CreateVocabulary` owned by the Organ
   this Cell manages (`store::cells::local`), `create_concept` and `set_identity` engine actions,
   `add_term` `Command::AddTerm`, `revise_definition` `Command::ReviseDefinition` against the
   newest version (the action carries no revision, so a concurrent revision is overwritten rather
   than refused). A variant Boards adds later is refused until mapped (a wildcard arm, allowed to
   be unreachable today).
5. **Boards' queries are computed by the adapter.** The backend serves none of the six exactly as
   one watch: the assertion source has no per-Record filter and resolves no slugs or unit names,
   there is no ranked completion, the calendar's rows need renaming, and message authors are not
   in a message's row. Each board query is computed on the Cell's runtime (store reads, or a
   Protein run: the calendar source with one window of whole months from
   `nucleus::projection::Window::month`), one computation at a time per subscription, and fed to a
   `nucleus::rows::Feed`, so windows, acknowledgements and resynchronisation are D3/D5/D7's. It is
   computed again on every fact batch or refresh (the calendar also on forecast changes; the
   notices only when `utils::diagnostics` reports a change); an unchanged result sends nothing.
   Coarse but bounded by the few board subscriptions shown at once; a finer rule is a next step.
   The ontology's queries are closed with "not answered yet".

6. **Measured: typing through the adapter** (`adapter::live_tests::keystroke_cost_through_document_updates`,
   debug build, under the measuring lock after a quiet wait, 24 November 21:58–21:59; 120
   keystrokes per round, one character each into the middle of a 100 KB body; three rounds):

   | Per keystroke | Round 1 | Round 2 | Round 3 (disturbed) |
   | --- | --- | --- | --- |
   | to journaled (saved locally), p50 / p95 | 6.10 / 6.95 ms | 5.89 / 6.72 ms | 23.95 / 44.01 ms |
   | to applied (in the Cell), p50 / p95 | 18.00 / 24.61 ms | 18.21 / 24.62 ms | 62.69 / 107.39 ms |

   Round 3 ran while another program (a `.lince-…` process, 1.2 GB, about 200 % CPU) was busy;
   rounds 1 and 2 are the figure. One update per keystroke (121 updates for 121 operations: the
   requests never queued). Before this round the adapter sent the whole text through
   `EditRecordText` and answered both receipts only after the apply: D6's Cell text write on the
   same body, p50 23.9 ms, was then the earliest "saved". Now "saved locally" comes at about 6 ms
   (the journal's flush), and the apply's 18 ms is mostly the SQLite transaction writing the whole
   body (D6: 13 ms), which coalescing the body's persistence would remove (deferred).

## The terminal's backend side (25 November)

Content's terminal (`lince_components::terminal`, its round 2) runs the emulator; this side gives
each session its program. The design: `02c` §7.2 "Terminal" (a reader per live terminal parses
in slices of at most 16 KiB under a short lock; a terminal no view shows is still parsed, so its
program never blocks; output volume changes how much is parsed, never how often it is drawn),
`02a` §1 (a pseudo-terminal reader thread per live terminal, blocked on its descriptor), `02g`
S9 (keys reach the program by a non-blocking write).

1. **The session is the meeting point; no bus message.** Content's `SessionIo` (Send + Sync)
   carries the program's output in (bounded), its keys, size changes and close out (with a wake),
   its exit status in. The Program's session registry calls `adapter::terminal::start(io,
   Program { … })` from Content's on-open hook (on Content's thread: `start` only creates a
   thread and returns). Rejected: the transport session's terminal messages, which encode every
   chunk in base64 and copy it through the session's queue, a cost under a flood for a program
   in the same process.

2. **Started without a fork** (`transport::terminal::pty`). `posix_spawn` shares the parent's
   memory until the child executes the program (vfork semantics); `portable-pty` forks (it runs
   code in the child), and a fork copies the page tables of the whole process under its memory
   map lock — every thread that faults meanwhile waits — and write-protects every page, so every
   thread that writes afterwards takes a fault per page. The child becomes a session leader
   (`POSIX_SPAWN_SETSID`) and opens the terminal by its path, which makes it its controlling
   terminal (job control works: tested through `/proc/<pid>/stat`); its signals start at their
   defaults with none blocked (this process ignores SIGPIPE); every descriptor but the terminal
   is closed (`closefrom(3)`). The line discipline counts UTF-8 (`IUTF8`). The environment:
   `TERM=xterm-256color`, `COLORTERM=truecolor`, this process's `PS1`–`PS4` (another shell's
   syntax, perhaps) and `LINES`/`COLUMNS` (they would override the terminal's size) removed,
   `PWD` set to the program's directory, then the Program's variables (for example
   `WAYLAND_DISPLAY` naming Lince's own compositor).

3. **Two threads per session, and nothing that wakes on a timer.** The reader waits in `poll` on
   the master, the program's process descriptor (readable when it ends) and a cancel eventfd;
   reads are non-blocking and gathered up to 64 KiB per hand-over (`SessionIo::write_output`),
   so a flood costs the emulator one queue entry per 64 KiB, not per 4 KiB read. That call
   blocks while 256 KiB wait for the emulator: the pseudo-terminal's kernel buffer fills and the
   program waits (backpressure; memory bounded, nothing dropped). The writer blocks in
   `SessionIo::wait_input` and writes keys at once (non-blocking); only while a program does not
   read its input and more is queued does it look for a resize or close every 100 ms. Measured
   below.

4. **The end.** When the program ends, the reader passes on what it wrote last, reaps it, and
   reports the exit code as a shell does (128 + the signal for a program a signal ended) through
   `SessionIo::exited`, then closes the session (agreed with Content: "nothing more will come";
   the item stays and shows the notice), which ends the writer. When the session closes first,
   the program is hung up as closing a terminal does — `SIGHUP` then `SIGCONT` to the terminal's
   foreground jobs and to the program — killed after 2 s if it lingers, and reaped. A program
   that cannot start (its shell missing, its directory missing) says why in the terminal and
   ends with 127 (not found) or 126.

5. **Measured** (25 November 20:16–20:18, under the measuring lock after a 30 s quiet wait;
   lince-interface's test build with the Program's frame-path overrides (components and content at
   opt-level 3), transport at opt-level 0; load average 5.3–6.6 with the owner's Lince using about
   2.6 cores at nice 0, package 90–92 °C, 2.6–3.3 GHz; `target/next-backend/measure/terminal-1`):

   | Figure | Result |
   | --- | --- |
   | Key to its echo in the grid (`cat`, the line discipline echoes), paced at 33 ms: p50 / p95 / max, three rounds of 298 keys | 0.082 / 0.371 / 5.6 ms; 0.079 / 0.375 / 3.6 ms; 0.086 / 0.483 / 2.3 ms |
   | The same back to back | 0.016 / 0.041 / 1.1 ms; 0.019 / 0.036 / 0.44 ms; 0.015 / 0.027 / 0.26 ms |
   | `seq 1 1000000` (7.9 MB through the terminal) from the program's start to the exit notice parsed | 324, 340, 301 ms = 24.3, 23.2, 26.2 MB/s (about 3 M lines/s) |
   | Peak resident growth of the whole process over that flood | 4,104 KiB (the first round: two threads' first allocations), 0 and 124 KiB |
   | 10 terminals with the user's interactive shell at its prompt, 10 s after they settle, three runs: wake-ups and CPU of the readers, writers, Content's emulators and the shells | 0.00 wake-ups/s and 0.000 % of a core, each, every run |
   | Starting a program with 1 GiB of this process touched, six rounds each: the call, and the longest stall of another thread writing its own memory | `posix_spawn` 0.99 ms [0.71–9.3, the first cold], stall 0.018 ms [0.012–0.025]; `portable-pty`'s fork 33.7 ms [28.7–39.5], stall 30.7 ms [25.6–36.5] |

   The echo's path crosses four threads (the writer, the kernel's line discipline, the reader,
   the emulator); paced keys pay for cores waking from idle, back-to-back keys do not. A fork
   would stall the Stage for about two frames at 60 Hz at every terminal opened.

## The Cell at rest (25 November)

The owner's priority is the least CPU and energy; the Program measured the whole of lince-interface's
idle cost in the backend (about 309 wake-ups a second). `crates/cell/tests/idle.rs` opens a Cell
as lince-interface does (four runtime workers named `backend`), with no interface and no peers, on a
copy of the development Cell (and on a new one), and reports wake-ups and CPU by thread and the
SQL statements run at rest (counted through sqlx's statement events).

Before: 432–450 wake-ups a second (`backend` 261–277, `sqlx-sqlite-wor` 169–174), 19.6–21.8 ms
of CPU a second, 46.8 statements a second, no data change and no fact. The statements came from
workers polling on fixed periods whatever their work: Fiote's assignment and activation worker
every second (a fact scan, concept lookups, two activation queries, and its queue file written
each time), the contact-query worker every second (an expiry `UPDATE`, a write each second), the
evidence-query and location workers every second (in memory), and eight workers every 5 s (the
social cache cleanup — fifteen `DELETE`s in one write transaction —, mail, private delivery and
pickup, gossip, saved searches, transfers, blob copies, plugin sync).

1. **A worker with something to act on keeps its period; one with nothing waits for a change**
   (`cell::pace::rest`). The periods, the passes and their order are unchanged whenever there is
   anything a worker could act on, so a Cell with contacts, peers or queued work behaves as it
   did. With nothing, a worker rests until the Cell's data changes
   (`watch_general_query_changes`) and passes again 250 ms after it (100 ms for evidence
   queries): every way such work can arrive announces a change — an action (one without facts
   notifies), a fact, a private message received (`social_receive_private` notifies), a contact
   query or evidence query queued. It still looks every 5 minutes (`IDLE_CEILING`) in case
   something gave it work without announcing it. Nothing is backed off: work with a due time
   (a contact query's deadline, a retry, a periodic pull, a location session's expiry) exists only
   while its worker is on its period.
2. **What "something to act on" is**, per worker:

   | Worker | Period, as before | It has something while | Wakes at rest on |
   | --- | --- | --- | --- |
   | Social publication (authorizations, admissions, messages, publishing, reports, cache cleanup) | 5 s | the Cell has any social or peer state (`Engine::social_has_work`: contacts, conversations with peers, a roster, mailboxes and their work, queued deliveries and publications, saved searches, contact queries, reports, gossip, cached public documents) | a change |
   | Private delivery and route refresh | 5 s | the same | a change (it did not wake on changes before) |
   | Private mailbox pickup | 5 s | the same | a change (idem) |
   | Gossip | 5 s | the same | a change |
   | Contact queries | 1 s | the same | a change |
   | Saved searches | 5 s | the same | a change |
   | Mail (saved mail retries, own mail collection) | 5 s | the same | a change |
   | Evidence queries | 1 s | a query is queued, running or kept (`trust_requests_pending`) | a change (queuing one announces it) |
   | Transfers (deliveries, commands, pulls, attestations; periodic pulls) | 5 s | an active reference, or a delivery, command, pull or attestation queued or failed | a change |
   | Fiote assignments and activations | 1 s | an assignment is queued or running, an activation is running or was started, or facts were read | a new fact, a change, or the Host (an assignment retried, a connection configured) |
   | Location | 1 s | a session, source request or invitation exists | the Engine's `location_activity` signal at each added |
   | Blob copies | 5 s | a transfer is unsettled or a step is in flight | the blob service's own change signal (as before) |
   | Plugin sync | 5 s poll | — | sleeps until the next binding is due (5 s to 5 minutes), or a change |
   | Wire supervisor | 30 s retry | the wire could not be bound | settings changes and the Organ's facts (as before) |

   Unchanged: the sync runner (its catch-up interval, at least 5 s), presence (already event
   driven), Claim recipes (already scheduled at their next refresh), the heartbeat (60 s).
3. **Fiote no longer writes its queue file each second**: with nothing new and nothing to move
   on, a pass reads the fact cursor and returns.
4. **Measured after** (the same test, under the lock after a 366 s quiet wait, 25 November
   22:56–22:59, load 5.3–6.0, package 93 °C; the before runs had builds running at load 13–15):

   | Run | Wake-ups/s (backend · sqlx) | CPU ms/s | Statements/s |
   | --- | --- | --- | --- |
   | Before, development Cell (two runs) | 437 · 450 (268–277 · 169–174) | 21.8 · 21.5 | 46.8 |
   | Before, new Cell | 432 (261 · 171) | 19.6 | 46.8 |
   | After, development Cell (two runs) | 17.0 · 21.9 (9.4–13.7 · 7.5–8.1) | 1.7 · 1.7 | 2.2 |
   | After, new Cell | 20.5 (13.3 · 7.1) | 1.0 | — |

   What is left: the sync runner's pass on its catch-up interval (the Organ and roster reads, the
   mail and move-offer cleanups, about 2 statements a second) and timers outside the workers
   (the peer endpoint's). The target is under 5 wake-ups a second: the sync runner can wait for a
   change when the Cell has no peers (the same gate), next.

## The Cell at rest, continued: the sync runner (26 November)

5. **The sync runner waits for a change when the Cell has nobody to sync with** (6d696620).
   Its pass (`Wire::sync_once`) is gated on `Engine::social_has_work`, the gate of every peer
   worker. Each step of a pass is a no-op without social or peer state: group membership needs
   participants, introductions and catch-up need contacts, sibling pulls, own mail and the
   sealing key need a roster, the mailbox sweep needs mailbox rows, the op-log prune's floor is
   the contacts' acknowledgements (none: nothing pruned), and stale-document compaction only
   finds operations imported from peers (local writes compact inline). So the pass is skipped,
   not reduced, and the runner rests until a change or a fact (at most `pace::IDLE_CEILING`);
   whatever gives it peers announces a change (a contact added, a device paired, a message
   received). With peers its interval and passes are as before. The hourly roster renewal still
   runs, within 5 minutes of due.
6. **Measured** (`crates/cell/scripts/measure-idle.sh`, under the lock after a 341 s quiet
   wait, 26 November 01:55–02:02; ambient: load 4.2 → 0.5, GPU busy 12 % → 4 %, mean 2.5 → 1.5
   GHz, package 51–57 °C; a copy of the development Cell, `LINCE_DISCOVERY_INTERNET=0`, 15 s
   settle, 20 s window, round robin, three runs each; `target/next-backend/measure/backend-idle-r4`):

   | Variant | Wake-ups/s (backend · sqlx) | CPU ms/s | Statements/s |
   | --- | --- | --- | --- |
   | Before (round 3's binary, no gate) | 20.5, 20.4, 20.9 (13.4–13.9 · 6.9–7.0) | 2.76, 1.68, 1.11 | 2.25 |
   | Gated | **1.4, 1.3, 1.4** (1.3–1.4 · 0.0) | 0.28, 0.27, 0.30 | 0.00 |
   | Gated, local discovery forced off | 1.4, 1.4, 1.4 (1.3 · 0.0) | 0.30, 0.30, 0.32 | 0.00 |
   | Gated, no endpoint (node key unreadable) | 4.4, 4.7, 4.5 (2.7–3.0 · 1.6) | 0.64, 0.73, 0.49 | 0.55 |

   The target (under 5 a second) is met: 1.3–1.4 wake-ups a second, no statement, 0.3 ms of CPU
   a second. **The peer endpoint's share:** local discovery is *off* in the development Cell
   (its setting has expired: the wire reports `local_discovery: false` in every run), so no mDNS
   ran; the bound endpoint (`Reach::Local`) and everything else together cost the 1.3–1.4
   wake-ups. Without an endpoint the Cell costs *more* (4.5): the wire supervisor retries an
   unbound wire every 30 s by design (`wire_supervisor`), and each retry reads the settings and
   the node key — a Cell whose wire failed, not one at rest. Not measured: mDNS when it is on
   (its cadence is 700 ms, at least ~1.4 queries a second plus answers); the idle test's
   `LINCE_IDLE_LOCAL` turns it off only, a value that forces it on is a next step.

## File grants and saving files (26 November)

`05u` #40 (adopted 25 November): no component names a path of the machine. `engine::file_grants`.

1. **A grant is an unguessable token kept in the backend.** 128 random bits, written as 32 hex
   digits; the table (`FileGrants`, a cheap `Clone` handle on the Engine, `Engine::file_grants`)
   maps it to the file or folder (canonical when granted), its mode (read, read-write), its scope
   (one file, a folder and everything under it), its origin (picked, dropped) and whether it is
   kept across restarts. Holding the token is the capability; it says nothing of the path, and a
   log shows only its last four digits. Rejected: small integer handles — any component could
   count through them and use a grant made for another.
2. **Only a gesture mints one.** `FileGrants::mint` is a Rust call for the Stage (its picker, a
   drop), through the Program; no bus request reaches it, so no component can grant itself a path.
   Lince's `files/` is the standing grant (read-write: the editor saves there); the Stage's
   grants come with its next round. `kept` is recorded but grants live as long as the process:
   storing the kept ones belongs with the picker that makes them.
3. **Sources.** `files/<path>` (Lince's folder, as before), `file:<token>` (a granted file),
   `file:<token>/<path>` (inside a granted folder). The path inside is named components only —
   no `..`, `.`, root or empty part.
4. **Resolved, then contained.** Every request canonicalises the target (links included) and
   refuses it unless it is the granted file, or strictly inside the granted folder. A granted
   folder must still canonicalise to itself: replaced by a link to elsewhere, it is no longer
   granted. `files/` is wherever its link leads (it may be another disk). A new file's folder
   must exist (no folders are made, except Lince's own `files/`). The final open does not follow
   a link (`O_NOFOLLOW`), so a link put in place between the check and the open is refused.
   Interim, accepted: the folders above are not opened by descriptor, so another program racing
   to swap a folder for a link between the check and the write could redirect it; no component
   can make links (it can only write whole files inside a grant).
5. **A save replaces the file whole, only over the bytes it was opened with.** Under the file's
   own lock (one save at a time per file in this process): the file on disk is hashed (XXH3-64,
   seed 0; streamed, never more than 64 MiB read) and compared with `expect`; `None` creates and
   is refused if the file exists; a file gone since it was opened is a conflict too. Then a
   temporary file beside it (`.<name>.lince-save-<random>.tmp`, created exclusively) takes the
   bytes and the file's permissions, is flushed (`fsync`), renamed over the file, and the folder
   is flushed. Saving through a link inside the grant writes the file it leads to and keeps the
   link. The answer: `Accepted { hash }` (the hash of what is now on disk: the next `expect`),
   `Changed(why)` (the editor shows the difference: "The file changed on disk since it was
   opened", it exists, it was removed), `Refused(why)` (outside the grant, read-only, larger than
   64 MiB, not a file, an unknown token, a remote session), `Failed(error)` (the I/O error; the
   file is as it was, and the temporary file is removed). A folder flush that fails after the
   rename is logged, not reported: the file is already replaced.
6. **Off the async threads.** A read or a save is one blocking task (`spawn_blocking`); fetches
   of files used four `tokio::fs` round trips before.
7. **Accepted limits.** A rename makes a new file: hard links to the old one keep the old bytes,
   and extended attributes are not copied. A crash between the temporary file and the rename
   leaves the temporary file (hidden, beside the target).

## Content's allowlisted actions (26 November)

`Request::Action` carries JSON. Besides Boards' typed actions (a one-key object, `{"assert":{…}}`),
the adapter maps an explicit allowlist (`crates/interface/src/adapter/actions.rs`): flat objects naming
themselves in `action`, each field listed, each mapped to one engine action. Engine Action JSON is
never passed through: a composition from a contact is code someone else wrote, and the engine's
actions reach far wider than any tool needs (slugs, permissions, deletions, peers).

1. **`create-record` of kind `sand` is the engine's `CreateCustomComponent`,** the product's
   "save this component into the Organ": the engine checks the composition document (its format,
   limits, parts, the components it names and the permissions they need), requires the
   document's own name to be `head`, and makes the Sand Record with its visibility rule and its
   fact. Rejected: `CreateRecord` of kind Sand, which stores any body unchecked and leaves out
   what the product's Sand Records carry. Content's Organ library sends exactly this
   (`lince_components::organ::create_action`).
2. **Kind `plain`** is `CreateRecord` (no slug, quantity 0). Any other kind, an unknown field
   (`slug`, `quantity`…), or a missing `head` is refused with its reason. The receipt names the
   Record made (`MutationOk::created`).

## Sand packages and the ontology's lists, computed by the adapter (26 November)

1. **Sand packages are board-style queries.** `{"source":"sand-packages","organ":<uid or
   null>,"offset":0}` (a page of at most 32 of this Organ's library or a contact's published
   catalogue) and `{"source":"sand-package","package":<row id>}` (one package: its manifest,
   permissions, licences and credits as JSON text, and its payload) are computed from the
   engine's `SandPackage` operations and fed through a `nucleus::rows::Feed` like Boards' queries
   (`boards::Query` holds either). This Organ's library is computed again on each fact batch; a
   contact's catalogue once per subscription (a remote fetch, and nothing here tells when the
   contact changes it).
2. **A package row's id stands for the package** (agreed with `main`): its uid encodes where it
   was listed and its identity, so Content inspects or receives a package by the row's id alone
   (`{"action":"sand-package","operation":"receive","package":<row id>}`) and never builds an
   identity. An id the adapter never listed is refused ("list the catalogue first"); this
   Organ's own package is not received.
3. **Field ids 36–54** (agreed with `main`, the same one-off exception as 18–35): the ontology's
   nine names, `definition`, and the package rows' nine (`crates/interface/src/fields.rs`).
4. **The ontology's Linguas and concepts** are answered (Boards' `Linguas`, `Concepts`): a
   Lingua's concept and Organ counts are two grouped counts (`store::linguas::counts`), the
   local Lingua is `permanent`; a concept's `parents` and `linguas` travel as Content's Record
   ids. Terms, definitions, every assertion and a Record's history are still closed with "not
   answered yet", and so are the field writes these lists offer (renames, inclusions, parents).

## The approved backend fixes (28 November; code only, nothing run)

Owner decision #42, written under the owner's directive of 28 November to write the code and not
run it. Where each change stands, what was compiled, what to run first and what is parked:
[HANDOFF.md](HANDOFF.md), "Approved by the owner on 27 November". The decisions and their reasons:

1. **The Store trims its own idle connections, and sqlx's reaper is off** (3ad4c459).
   - sqlx's reaper cannot keep one warm connection: it closes every idle connection past the
     timeout and reopens up to `min_connections`, cold. So both of its timers are unset and the
     Store has one task per file-backed pool, which rests on a `Notify`, acts 30 s after the last
     release and keeps one connection. Nothing is timed while the Store is not used.
   - **The task never holds the pool at rest.** Stores are often dropped without being closed
     (tests, Simulation worlds, the schedule projection), and a task that held the pool would
     keep such a Store's connections and file open for ever. The task holds a `Weak` of what the
     Store's handles hold, and the pool's close event, so it ends with the pool.
   - **Its own release is passed over by count**, not by a flag held over a moment: a user's
     release at the same moment is then never lost, because one of the two is always counted.
   - **`PRAGMA shrink_memory`** on the connection that stays, rather than the raw
     `sqlite3_db_release_memory`: it is the same call without unsafe code. Only pages SQLite can
     read again go; the schema and the statements stay, so the next read is not a cold open.
   - **An in-memory database gets no trimmer** and keeps every connection: it lives only while
     one is open, and with the reaper off it is now safer than it was.
2. **The speech engine's threads exist only around a use; a loaded model stays loaded**
   (0890ec97).
   - The model's own unloading is as it was: at shutdown and after a panic. Phonon's container
     is about 177 MB; unloading it when idle would make the next use pay the cold load, which is
     the owner's choice to make, not a default to change here.
   - The idle timer is a tokio `sleep`, not a thread: at most one is pending per pool and none
     at rest. A use that ends on a thread of no runtime (a rayon thread) uses the runtime the
     recognizer was made on.
   - A `Lease` holds a second handle to the pool while work runs, so the timer and `unload` can
     drop the recognizer's handle at any moment without ending work in progress.
3. **The blob store's eight threads are parked.** An environment variable for tokio's worker
   count is inherited by every program started from the process, a first-use open moves the
   stale-tag sweep, the store's own collection and a failed open, and a worker count needs a
   vendored iroh-blobs. None was taken without a run. The hand-off gives each way's cost.
4. **The command runner's hook is one function the host installs once** (25b06612). The first
   one stays, so a later caller cannot replace the host's. It runs before the runner's own
   settings, so the working directory, `LINCE_COMMAND_UNLIMITED` and the pipes are the runner's
   whatever a hook does. Only the engine's runner has it; the other spawners found are listed in
   the hand-off.
5. **A Simulation's progress travels as a task-local** (869f9396). The request is a serialised
   type that denies unknown fields and is built by literal in several crates, and `Runner::run`
   is a trait others implement: a task-local changes neither, and the engine already awaits the
   Simulation service in the caller's task. The adapter reports Rule evaluations of their limit,
   the unit the Simulation panel writes, and the simulated day as the note.

## Not built in this round

- **Relation views (C13).** A watch with `window: None` and a summary field mask already sends every
  member's summary fields, and the Record `links` include gives the links; "full rows for the Live
  members, by key" needs a key list in `Demand` beside the window.
- **Signed journaled edits** for authenticated remote sessions, and lanes (D2) as separate queues.
- **D8, remeasurement** in an optimised build under the measuring lock.

## Failures found that predate package D (left for the owner)

- `engine` library tests (run 25 November with the working tree, which also held another
  session's uncommitted `demeter`, `effects` and `optimization` edits): 225 pass, 4 fail —
  `karma_runtime::tests::disabled_startup_does_not_initialize_frequencies_or_read_the_clock`
  (the device reports executing), `projection::tests::changing_sources_eventually_publish_a_current_reusable_forecast`
  (no snapshot published), `social::authority::tests::contact_results_recheck_actor_permission_after_the_last_answer_check`
  ("Read permission is required for each selected query contact") and
  `wire::private_wire::private_wire_granted_unknown_contact_uses_actual_peer_without_credentials`
  ("JSON cannot hold BLOB values"). None of these modules was touched on 25 November (their files
  last changed on 20–21 November). Baseline: with 8af1a45c's cell and engine hunks reversed in
  the tree (23:01–23:15, restored and verified byte for byte), each of the four failed 3 runs of
  3 — they predate the Cell-at-rest change.

- `lince-cell` tests (first run of the Cell's library tests in this checkout, 25 November):
  `fiote::tests::activation_restart_preserves_pending_and_interrupts_running_without_replaying`
  expects a queued activation to be `waiting` for a connection after the Host is reopened, and
  finds it `running`: since 9972f694 (10 November) the credential store keeps keys in files under
  the Host's directory, so the reopened Host finds the fixture's key and dispatches it.
  `fiote::tests::local_thread_runs_tools_and_persists_attributed_replies_with_session_isolation`
  counts 3 messages in the thread where it expects 2. Each fails 10 runs of 10 on its own, with
  the same assertion; neither starts the workers changed on 25 November (the test's Host never
  spawns the assignment worker, and `activation_tick` kept its logic).

- `protein` test `entries_and_rules::recurrences::an_applied_date_leaves_the_pending_inbox` fails
  with "an applied date points at the change it made": after `ApplyRecurrenceOccurrence`, the
  occurrence row's `entry` is null. It fails identically on the parent of d13378ff, extracted with
  `git archive` and given only the `BinaryAssertionRow: Clone` fix (without which protein's library
  tests did not compile, so this suite had not been run). Recurrence code is not touched by D.
- `engine` test `record_edits`: four tests fail (`delegated_message_authorship_requires_the_agents_operator`
  with "Fiote automation requires the local interface session",
  `binary_assertion_actions_annotate_affected_records`,
  `refine_turns_unary_assertion_into_binary_under_same_predicate`,
  `message_drafts_are_private_restart_safe_and_consumed_only_after_send`). The same four fail on the
  parent of d13378ff; none touches collaborative text or subscriptions.
- `nucleus` test `supply_trail` does not compile on this checkout: it `include_str!`s
  `institute/trails/lince/habits/simple/Supply.lingua`, which is not in the repository (nor in the
  parent of d13378ff).
