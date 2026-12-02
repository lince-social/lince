# Decisions taken while building `lince-content`

This crate is the Content thread of the reference design (`04-tuned-architecture.md`, `04c` C2,
C3, C6, C11, C12; `02b` Parts 4–5, `02c` Parts 6–7, `02f` Part 16; examples `05e`, `05b`, `05f`,
`05h` §8–9, `05am` §4). Every place where the code departs from the design, fills a gap the
design leaves, or chooses between readings is listed here. **gap**: the design does not cover
it; **deviation**: done differently; **interim**: stands in until another workstream delivers;
**reading**: a choice between possible readings.

## Contract

- **C-01 — The contract is `lince-wire`** (interim history). Content first mirrored the Stage's
  types locally, then switched to `crates/wire` (03cd0a93) and asked for six additions, which
  landed in 8a4acf9e: input-method events and state (with the caret's inner node), key text
  composed on the Stage, clipboard requests and events, Stage-owned scrolling (inner-node
  parents, `Scroll`, `ScrollPainted`, `ScrollAdjust`, `ScrollStickEnd`, `ScrollTo`,
  `UiEvent::Scroll`), size serials and natural sizes, assistive-technology actions. Nothing
  local is left.
- **C-02 — Key text and compose are the Stage's** (deviation, `main`'s decision). C12.2 resolves
  compose and dead keys in Content. `main` moved them to the Stage, where the keymap lives
  (xkb compose, one key may yield several code points); Content uses `UiEvent::Key::text` and
  never maps keysyms to characters. A sequence cannot straddle two fields as long as the Stage
  resets compose on any press and on focus changes it decides; a Content-decided focus change
  (Tab) is itself a key, which xkb compose cancels on.
- **C-03 — Content sends `ScrollAdjust` after the `Scroll` patch that carries the new content
  size, in the same update** (reading of the Stage's rule: the adjustment only moves the
  offset). Content applies the same rule to its own copy of the offset, so rows materialise
  around the right place before the Stage's `UiEvent::Scroll` arrives.
- **C-04 — The backend boundary types live in `content::bus`** (interim). `05x` puts them in a
  `bus` crate shared with the backend. Until the backend-boundary workstream makes it, Content
  defines its input (row changes, receipts, text operations) and its requests there.
- **C-25 — The live bus is a wire mailbox on Content's own wake** (gap, decided with `main` for
  the Program). `bus::bus_ring(&content_ends.wake, n)` gives the producer (the adapter on the
  Cell's runtime) a `Sender<Envelope>` whose `send` never blocks and unparks Content; `run`
  takes `BusEnds { rx, req }`, drains the ring into the turn's bounded backend step, includes it
  in the park condition, and drains the store's requests into `req` after each turn.
- **C-26 — Field ids come from a catalogue the Program gives** (gap). The backend's field
  numbering is interim (`crates/interface/src/fields.rs`); Content looks fields up by name
  (`World::schema`, `bus::FieldCatalogue`) and hard-codes none. An Area write that needs a field
  the catalogue lacks is refused back to Dynamics.
- **C-27 — An Area's write is one store edit** (`main`'s rule for the Dynamics rings, R22). The
  quantity shows at once through an overlay; the quantity and the concept changes leave as one
  `Request::Change` (`05f` §8: one edit); its receipt goes back as `DynCmd::Receipt`, so a
  refused write suspends the Area and is reverted on screen at once. `Suspended` and `Paused`
  become the Area's status (`Content::areas`).

## Reactive core

- **C-05 — A per-flush event budget of 4,096** (gap, found by the property test). `02b` cuts an
  event chain after 16 hops. Listeners that re-emit what they hear fan out exponentially well
  inside that bound (four listeners: 4^16 events); the first property test run exhausted 4 GiB.
  Events queued between two quiet points are bounded; the rest are dropped and counted
  (`RtStats::events_dropped`), like over-long chains. A hostile composition cannot stall Content.
- **C-06 — "At most once per turn" means: writes made while a turn propagates are deferred to
  the next turn** (reading of C2). A flush runs turns until quiet: each turn applies the writes
  deferred by the previous one, runs every marked computation at most once in scope order
  (parents first), then delivers queued events (never nested). Writes outside propagation
  (input handlers, listeners) apply at once, so a handler reads its own write. The property
  test checks both halves: no computation runs twice in a turn, and every read during a turn
  equals the value recomputed from the committed signals (consistency); at rest no effect is
  stale. Cycles through effects end after 64 turns with `rounds_overflowed` counted.
- **C-07 — Three kinds of computation** (reading). Memos (pulled, cut off on equality),
  effects (closures) and bindings (`fn` pointer plus four integers, no allocation; templates
  use them). `02b`'s `Sub::Slot` flyweight subscriptions are gone with the flyweights (`04`
  change 12).
- **C-08 — A computation owns a scope for what it creates while running, disposed before each
  re-run** (gap). `02b` says scopes own computations but not what a re-running effect does
  with what it built last time; without this, a re-run would leak rows.
- **C-09 — Store cells are signals of unit type whose value lives in the cell** (reading of
  C1). The cell's signal names its readers; readers read the cell. A change of the shown value
  notifies; an equal value or a receipt that confirms an overlay notifies nothing.

## Rows, templates, layout

- **C-10 — Paint boundaries are "chunk owners"**: item roots, list rows, editable fields and
  rows a component marks; a scroll container's inner node is its Stage-owned content node, and
  its own box is drawn by the chunk around it (reading of `02c` "a node gets its own transform
  node when..." and C2.3).
- **C-11 — No static layout per template** (deviation, small). `02b` precomputes boxes when no
  slot can change a box. Real-row instancing lays out about 20 rows per card in a few µs; the
  measured cost of a card is dominated by text and encoding, so the extra path was not built.
- **C-12 — Layout runs from the item root and skips clean subtrees** (reading). Dirty bits walk
  up as `CHILD`; passes skip clean subtrees whose assigned size did not change. The effect is
  the design's relayout boundaries without a separate root list; measured, a keystroke lays out
  the field and the card it shows in.
- **C-13 — `SumTree` is chunked prefix sums** (deviation). `02c` names a B-tree with 64-entry
  leaves. Leaves of 64 heights with per-leaf sums and a lazily rebuilt prefix over leaves give
  O(log n) lookups, O(1) updates, and O(n/64) for inserts in the middle — at 20,000 rows a
  third of a microsecond.

## Text

- **C-14 — Labels take a word-cached path; paragraphs and fields take Parley** (reading).
  `04b` §7 says Parley for "paragraphs, labels and editable fields"; `05b` §1 and the brief
  shape labels word by word through a cache. Both hold: a label with one style and no
  right-to-left or complex-script text is split at break opportunities, each word looked up in
  a cache keyed by face and word and shaped once (with Parley, at a reference size, so faces,
  features and kerning inside a word are Parley's), then broken greedily. Everything else goes
  to Parley. A test checks that the word path places every glyph within 0.05 px of Parley's
  layout of the same text, at several wrap widths. Measured: 200 cards use 323 distinct words
  and hit the cache 5,944 times.
- **C-28 — Keyboard focus puts a field's caret after its text** (gap); a press then moves it
  to the pointer. Found by the real-Stage test: Tab into a field typed at its start.
- **C-15 — Parley shapes the field; the committed text excludes the preedit** (reading of
  `02c` §7.2). `PlainEditor` keeps the preedit in its buffer; the field reports splices of the
  committed text only, so the session never sees uncommitted text.
- **C-16 — Text sessions are byte splices on a `String`** (interim). The collaborative replica
  (the backend's CRDT) belongs to the backend boundary; it plugs in behind
  `TextSession::apply_local` / `apply_remote`, the only two ways the text changes.
- **C-17 — Long documents are measured virtual lists of blocks** (reading). `02c`'s
  `DocLayout` is a sum tree of block heights estimated from bytes, blocks laid out near the
  viewport, corrections as `ScrollAdjust`. That is exactly a measured virtual list whose rows
  are text blocks; the list machinery serves both. Markdown parsing is not built.

## Encoding

- **C-18 — Clips are one level** (interim, matches stage D-36). A prim names the innermost clip
  (a scroll viewport or an `overflow: Clip` box); nested clips intersect only when the Stage
  supports clip parents.
- **C-19 — Chunk-list diffing** (gap). Removes in descending order, inserts at their final
  positions in ascending order, then replaces — the order in which the Stage applies patches.
  If owners that stay change their relative order, the item's list is re-sent whole.
- **C-20 — Hit regions use node 0 for rows in the item's own space** (reading of wire), so the
  Stage's grid covers them; rows inside list rows, fields and scrollers name their owner's
  inner node.

## Accessibility and the test protocol

- **C-21 — Node ids** hash the item, then the row's path; inside a virtual list the row index
  replaces the position, so a recycled row keeps the id of the row it shows (R17).
- **C-22 — A field's accessible name is its static label; its text is its value** (reading of
  `05h` §8: text field "Title", value "Buy milk"). Secret fields expose role and state only.
- **C-23 — The stage double** (interim). The null host has no pointer, wheel or input-method
  controls yet (requested; endorsed by `main`, after the Stage's text paths). Until then,
  `harness::StageDouble` plays the Stage's part with the design's semantics: transactions whole;
  two hit maps per item, a press tested against the one whose content flipped; binding
  generations; Stage-owned scrolling with clamping, anchoring, stick-to-end and scroll-to;
  new size serials for natural sizes; the free ring after each frame. The real Stage is used
  for everything it takes from a test (`tests/null_stage.rs`).
- **C-24 — "Readable" is evaluated on published prims** (`05am` §4). Glyph prims inside the
  control's box, rasterised on the CPU at the size shown (swash, quarter-pixel bins); ink
  against the nearest opaque rect drawn before the glyph under its origin (the canvas colour
  otherwise); pixels inside the output and the clip and not under an opaque rect drawn later.
  It names the five failures: missing, transparent, moved, clipped, covered.

## Round 2: the components and their placements

- **C-29 — Placements of data-bound views** (interim stand-in, types sent to `main`, endorsed).
  A Protein Area's rows become placements the Stage owns: Content sends `Spawn` (rows with
  key, Record, order, group, natural size, stored summary), `Despawn`, `Reorder`, `Arrange`
  (grid, groups on two axes, graph), `SetSummary` and `Areas`; the Stage answers `Spawned` and
  `AreaOf`. The Stage computes targets: natural sizes, which decide line heights, are its data.
  Spawned cards are re-derived from the query on load and not journaled one by one; only a user's
  change to a card is saved, keyed by (owner placement, row key) (`main`'s rule) — so row keys
  are stable. `place.rs` and the stage double carry this until `wire` has it.
- **C-30 — Components see `content`, never `wire`** (`05x`). The few plain data types they need
  (Area rules, decimals, Record sets, graph settings, item ids, levels) are re-exported through
  `content::vocab`; everything else is `World`'s API.
- **C-31 — A Record card's filled and unfilled rows are built by effects inside slot rows**
  (reading of `05y` §6: "a row in the wrong place takes no space"). Each property has a slot in
  the filled section and one in its accordion group; an effect builds its row in the right slot
  and re-runs only when a memo of "is it filled" flips, so typing in a value never rebuilds its
  row. The accordion's state is per Record in `ViewStore`, outside every item's scope, and the
  Program saves `ViewStore::snapshot`.
- **C-32 — Grouping on two axes is computed in Content** (interim, until the backend's D5 sends
  groups): numbers numerically, text alphabetically, "Unset" last; dates order as text.
- **C-33 — Links of a relation view come from the members' links field** (interim, until
  snapshots carry links, C13); only links whose two ends are members are drawn (R28).
- **C-34 — The Todo's list is the result minus rows whose shown quantity is 0** (the design's
  "edits shown at once", `05f` §8): the overlay of a completion removes the row in the same
  turn; a refusal brings it back. "Use Protein" and "Refresh" resynchronise the subscription.
- **C-35 — Column rules go to Dynamics once the Stage has named the Areas** (`AreaOf`); a Kanban
  count is a memo over membership and the members' quantities.
- **C-36 — A reader of a subscription that is not open yet tracks the signal it will use**
  (gap found by the Kanban test: counts made before the cards' query never updated).
- **C-37 — Program hooks on `BusEnds`**: `acked` gets every applied revision (B3) and `access`
  gets each turn's tree updates for the adapter's thread.

- **C-38 — Assistive-technology actions come to Content directly** (`main`'s decision for the
  Program's adapter thread). AccessKit addresses node ids, which are Content's hashes; the tree
  keeps an index from id to row (a placement's id to its item's root), and actions run through
  the input handlers. `SetTextSelection` waits for inline text-box nodes.
- **C-39 — The backend's groups win** (package D5 landed): `Body::Groups` replaces a Protein
  Area's own grouping; client-side grouping is the fallback with no backend groups.
- **C-40 — Scalar edits have two receipts** (`05f` §9 with the backend's journal): journaled
  ("Saved locally · syncing…"), then applied ("Saved") or the error, which stays the field's
  state until its next edit.

- **C-41 — A scroll region names its scroller node and catches the wheel only** (`main`'s
  decision, built by the Stage in 2bf79bbc). Its `node` is the scroller's content node and its
  rect is the viewport in the scroller's unscrolled space (the scroller's parent's, where the
  `Scroll` patch's viewport lives); `target` is the scroll container's row with its binding
  generation, never read. Presses and hover pass through it to the regions below; the wheel
  walks from that node outward to the nearest scroller that can still move. This replaces the
  round-1 accommodation (target = scroller slot, binding generation `u32::MAX`). The stage
  double tests regions the same way.
- **C-42 — Every item has a body region** (`main`'s hit-map rule: an item is transparent wherever
  its hit map has no region). By default one region over the whole box, under the controls
  (`05d` §2, the card's "body ... drag"); a Protein Area has only a 12 px band along its outline
  and its title as a drag handle, so its interior is canvas.

## Round 3

- **C-43 — A spawned card is as tall as its content.** A Protein Area's card builder makes the
  item root `Fit` in height (`World::set_layout`, additive), so the card reports its natural
  height; the Stage's arrangement sizes each line by its tallest card and resizes the placement
  (`05y` §4). `SpawnRow::size` stays the estimate until then.
- **C-44 — What the Stage says about an item before Content hears of it is kept for it.** The
  wire contract has `Spawned` first, then `Configure` and `Demand`; the Stage of 2bf79bbc sends
  each spawned card's `Configure` from `add_item`, before `Spawned`, and the Program may declare
  an item after its placement was configured. Content keeps the newest `Configure` and `Demand`
  of an undeclared item (`World::early`) and applies them when the item is declared; a Live
  demand queues its build like any other. Either order works.
- **C-45 — A query can belong to an item** (`05ah` step 3: "the Todo is on a hidden workspace:
  no rows; the query is paused"; #34: "closing the Todo ends its subscription").
  `World::open_query(item, ..)` opens it owned by the item; releasing the item sends
  `SetDemand { live: false }`, the builder's next `open_query` resumes it, `remove_item` ends
  it. A subscription someone else opened stays theirs (the Program's relation view opens its
  own before the Area is built). `subscribe` on an open one issues it again from nothing and
  its readers see the empty result at once (#11).
- **C-46 — Receipt waiters, named operations** (additive). `World::on_receipt(id, f)` runs `f`
  with the final receipt of a mutation or a creation (#32). `World::ops` holds what the tutorial
  forbids and what components report having done (#35); the Program bridges it to the tutorial.
- **C-47 — An Area's rules are sent again only when they change**, per (owner, key); a renamed
  Area gets them again. Components may set them on every answer from the Stage.
- **C-48 — Enter in a single-line field submits once**: not on key repeat, not while an input
  method is composing (`05ah` #31).
- **C-49 — The Todo** (`05ah` lines 9, 11, 12, 14, 21, 24, 27, 30–35). Its view state lives in
  `todo::TodoStore`, per item. The status line shows a message, else the save state of its last
  edit, else the query's state; a closed query shows why; a message from before the first
  result gives way to "Live · …". The list's empty state ("Waiting for tasks…", "Nothing needs
  doing.") is a line inside the list's area. A row hides its task only when the task was
  completed here and shows quantity 0, so a named Protein's completed tasks stay listed (and
  "This task is already complete" can be reached). "The task is no longer in this queue" is the
  answer when a row's "Done" names a Record the result no longer holds; rows rebind when their
  Record changes, so a stale press is dropped before that. Rows are measured: a body adds lines.
- **C-50 — What lives as long as an item, not only its rows.** `World::kept_scope(item)` is a
  scope that survives release and goes with `remove_item`; `view_state::PerItem<T>` keeps a
  component's state per item under it (the Todo's and the Kanban's). A Protein Area's data binding
  (query, membership as placements, groups, filter, arrows) is made once there, with
  `World::hold_query`: live while the Area exists, built or not, because its cards are items of
  their own that may be shown while the Area's box is not. Before this, releasing the Area's
  rows stopped its membership effect, and its card template was compiled again on each build.
- **C-51 — The Kanban's settings** choose the Protein that feeds the board (a reference of at
  most 1,024 bytes, as the Todo's); applying issues the board's query again, and the settings
  are kept per item and saved. The columns' Areas and rules are made once per board.

- **C-52 — What the lists-and-boards porter asked of the core** (additive; `main` approved C1–C7):
  `World::field_value(n)` is a tracked read of a field's text and caret (C3; every field has a
  change signal, owned by the scope that builds it); `Semantics::live` announces a node's
  changes politely or at once (C5; the Todo's and the Area's status lines are polite); a list
  keeps its row estimate (its `row_h`, or `World::set_list_estimate`) for rows added later, so
  a list emptied and refilled builds only what it shows (C6); `World::scroll_stick_end` keeps a
  plain scroll node at its end too (C7); `Handlers::wheel` receives the wheel over its node in
  steps, checked against the binding generation like a press, for the Stage's coming
  wheel-asking regions (S2). C4 is C-48. C1 and C2 wait for the bus change.

- **C-53 — What an Area is doing is the World's, tracked** (`05z` §6, R22). Dynamics' `Suspended`
  and `Paused` set `World::area_status`; a component reads `w.area_status(area)` (tracked; the Area of
  `(owner, key)` is `w.area_id(owner, key)`) and resumes it with `w.resume_area(area)`
  (`DynCmd::Resume`). A Kanban column says why its rules stopped and offers "Resume". Tested
  with the real Dynamics thread: a move across two columns is decided there and written once;
  a refused write suspends the column.
- **C-54 — Focus hand-over** (C12.2). `set_focus` on a node of another item than the one the
  Stage's focus is on sets `Txn::focused = Some(Some(item))`; Content follows the Stage's
  `UiEvent::Focus` to know which item that is.
- **C-55 — Regions with a wheel handler carry `hit_flags::WHEEL`** (Stage fa370882): the Stage
  sends them the wheel instead of scrolling or zooming.

- **C-56 — The bus change** (approved by `main`, landed with the Program adapter's mechanical
  migration). `Request::Action { id, record, action }` carries an engine action as JSON for
  what is not a field write (Boards' C2); `MutationOk::created` names the Record a creation or
  an action made; `Request::Fetch` / `CancelFetch` and `Body::Fetched` carry a resource's bytes,
  shared, within a per-source limit; `Request`, `Body` and `Receipt` are `#[non_exhaustive]`.
  On the World: `receipt(id)` is a tracked read of where a mutation stands (`Pending`,
  `Journaled`, `Accepted { created, warnings }`, `Refused`), final states kept 64 turns
  (Boards' C1); `action(record, json)`; `fetch(source, max_bytes)`, `fetched(id)` (tracked),
  `cancel_fetch(id)`. The adapter answers Action and Fetch with "not supported yet" until the
  Program builds them.

- **C-57 — What interface controls asked of the core** (additive; approved by `main`; the
  controls are ordinary elements, `05u` #38). `World::on_command(id, f)` runs command handlers in input order with
  `covers_input` advanced, so what a handler builds (the palette) takes the keys queued behind
  the command in the same turn; `World::on_shell(f)` delivers `ShellEvent::{PopupDismissed,
  Tooltip, Mode}` in content's own words (mapped from the Stage's events once Stage · shell
  commits them in wire), and `Handlers::tooltip` holds a control's tooltip (the region's
  `TOOLTIP` flag comes with the same wire commit). Roles `Image`, `Slider`, `ComboBox`,
  `Dialog`, `TabList`, `Tab`, and `Semantics::{expanded, selected, value, range, modal}`, mapped
  to AccessKit; `value` is what `Wait::Value` reads for a control that is not a text field.
  The keyboard focus ring (`05d` §14): a 2 px accent outline outside the focused control when
  the focus came by keyboard (Tab, arrows, any focus move a key handler makes), none after a
  press (`World::focus_ring` is its look). `Handlers::key_mods` gets keys with modifiers before
  `key`. `World::focus_tracked()` is a tracked read of the focused control. Picker paints are a
  per-node side table, `World::set_paint(node, Paint::{PickerHsv { hue }, PickerHue})`, not a
  `Visual` field: a field would break every `Visual` literal written without `..` (16 in
  the component crates). The prims follow Stage 198a621a: opaque alpha in bits 24–31,
  the hue in turns × 65535 in bits 0–15.
- **C-58 — A relation view's cards are spawned after physics** (`05u` #32): unless its settings
  name another mode, a relation view spawns with `SpawnMode::AfterPhysics { ticks: 0 }` (the
  Stage's default 120); the Stage settles them in Dynamics while hidden and shows them at rest.
  Tested on the real Stage with the real Dynamics thread: 1,000 linked cards.

- **C-59 — Elements Content declares itself** (Stage 3c738e5c). `UiEvent::ItemBlock` grants
  are kept in a queue and `World::alloc_item` draws from the oldest; `World::declare` places an
  element with no round trip (laid out for its size at once, serial 1, no `Configure`), and
  declaring an id again places it anew; `pin`, `fill` and `set_layer` join the element APIs
  (`vocab::{ScreenPin, Pose}`). Requests are applied, never saved: an element's UI saves the
  scene itself.
- **C-60 — Builds are scheduled for cost** (the owner's priority: interface speed). The newest
  Live demands are built first, in the order the Stage sent them; deferred units are gathered
  into one transaction per 4 ms of work instead of one per unit; turn records are kept bounded
  (8,192, older halves dropped) with run totals (`turns_total`, `busy_ns`, `txns_total`).
  `Content::sched` keeps the plain queue switchable for measurement.

- **C-61 — An item is built once its Live demand has lasted 100 ms** (`Sched::promote_dwell_ns`;
  the stage double builds at once). A card that only sweeps through the view (a layout in
  motion, a fast pan) is never built; the release grace (2 s) is the other side of the same
  hysteresis. On the 1,000-card relation view with the real Stage and Dynamics (40 s, debug):
  207 builds and 85 releases became 70 builds and none, and 345 turns 282. The Stage's
  demand already leads drawing by a zoom step and a 25 % margin, which covers the dwell.

- **C-62 — Pictures cost nothing off screen** (`02c` §7.3, 01 §7.5; Stage 0825ac1c's image path).
  `World::image(parent, l, v, key, fit)` is a box drawn as an `Image` prim over a placeholder of
  the picture's average colour. A version is decoded (PNG, JPEG, GIF's first frame, WebP; EXIF
  orientation; premultiplied) on two Content worker threads in the real loop and inline under
  the double, at the device pixels the node covers (box × px per logical px × the item's demand
  scale), rounded up to a power of two and never above the picture or `slots::MAX_IMAGE_SIDE`;
  sharper versions replace each other in one slot when the picture is shown larger; when no
  node shows a picture its slot is dropped (`DropImage`, back through `FreeMsg::Surface`); a
  refused version (`ImageFailed`) is sent again at half its size; chunks with images carry
  `HAS_IMAGE`. A picture's aspect gives its node's height at a width (`Sizing::Fit`). Bytes come
  from `World::image_from_bytes` today and from `Request::Fetch` once the Program answers it.
  Content needs to hear the scale an item is shown at when it changes within a level: the
  double sends `Demand` when the scale moves by a quarter or more; the Stage sends it only on a
  level change (asked of Stage · shell).

- **C-63 — A turn costs what changed, not the number of items.** Each turn used to look at
  every item three times (for a serial, props or a summary to publish; for a release whose grace
  ran out; for the next timer) and at every row the accessibility tree knows (for rows gone).
  Now the places that set those mark the item (`World::items_dirty`), items in their grace are a
  set of their own, and the tree looks for gone rows only on turns that freed rows
  (`Rows::frees`). Also linear-logarithmic where a burst made it quadratic: the items a turn
  publishes are sorted and made unique instead of searched, the deferred queue's membership is a
  set, chunk orders are compared through sets. Typing with 1,001 live items went from 54–56 µs
  per key to the figure in HANDOFF.md.
- **C-64 — A word with digits is set from cached pieces** (`TextSys::placed_word`). A list of
  file names, sizes, ids or dates is a stream of words never seen before, each shaped by
  Parley: a 20,000-row list spent most of a wheel step shaping. Such a word is cut before and
  after every digit and set from the pieces, each shaped once; kerning across those joins is
  the price. The word cache starts again past 50,000 words (`MAX_WORDS`): a cache, never a
  store.
- **C-65 — The promotion dwell is for motion** (the Elements workstream: a toolbar shown by a
  reveal stayed blank and opaque for 100 ms each time). An element shown by request is built
  as soon as it is asked for: one Content declares, pins, makes cover or fill the output, opens
  as a popup, or a component marks with `set_immediate` (an element that must be live whenever it
  shows). Nor does a demand that motion did not make: only a Live demand with
  `Demand::moving` (the view's camera moved, or the row's placement did; Stage DS-31) waits.
- **C-66 — Colour spans, on both text paths.** A label's spans colour the glyphs they cover: on
  the word path a word that changes colour inside is set from its pieces (as in C-64); on
  Parley's path the runs come from the brush. `TextLayout::colours` holds runs over the glyphs;
  `World::bound_rich_label`, `set_rich_text`. A change of colours alone paints again with the
  same glyphs. Every glyph is drawn with its own face's font instance: a fallback face (CJK in
  a Latin label) has its own units per em, and drawing it with the label's face's instance
  scaled it wrongly.
- **C-67 — The code view** (`05b` §7, `05ae` B). A virtual list of lines of one height in whole
  pixels; each line a monospace line on a grid of cells (`TextSys::mono_line`): a character
  takes one cell, a wide one two, a tab runs to the next stop, a combining mark sits on the cell
  before it; each character is shaped once, so column ↔ x is arithmetic and a line costs a table
  lookup per character. The text is the component's (a rope): the view reads a line when it comes
  into view (`LineFn`) and when the component says it changed (`World::code_edit`), so a keystroke
  inside a line reads, lays out and encodes one line. The caret and the selection are drawn by
  column (`CodeMarks`, `LineMarks`); a long line is laid out only in the columns that show
  (`code_columns`); a press reports (line, column) (`CodeDef::on_press`); a component takes typed text
  through `Handlers::text` (input-method commits too) and keys through its key handlers.
- **C-68 — A press's point is turned into the node's own box** (`World::node_local`). The
  Stage gives it in the space of the region's node (the item, or a scroller's content); a field
  used it as if it were its own, so a field not at the origin of its space put its caret off by
  its position. Press handlers (`Handlers::press`) and fields get the node's own point.

- **C-69 — Work off the Content thread comes back as a callback in a later turn**
  (`World::job`, `05n`). A component hands a pure function and what it needs (a rope's snapshot, bytes)
  to one of two workers and names what to do with the result on the Content thread; results land
  after the backend's messages and before dependents run, so what they change is laid out in
  the same turn. Under the stage double the work runs at once and lands in the next turn, so
  tests stay deterministic. Nothing on the typing path waits for a job.
- **C-70 — The code editor** (components, `05ae` B). A rope per document (`Doc`), shared by every
  editor of it through the components' `DocStore`, by key; each editor its own caret and scroll. A
  keystroke: the rope edit, `code_edit` for the lines it touched (one), the caret's marks.
  Typing joins one undo step until a line break. Syntax colours: a lexer for four classes runs as
  a job, at most one in flight per document, with its states per line kept between jobs: an edit
  is lexed from its line until a line starts in the state it started in before (usually one
  line), and only the lines in view are coloured; the colours land a turn later and repaint only
  the lines whose colours changed. Tree-sitter can take the lexer's place behind the same job.

- **C-71 — A paint boundary that only moves keeps its chunk; a box with no region keeps the hit
  map** (the editor's keystroke cost). A node drawn by its own chunk draws in its own space, so a
  move is a new transform; any other node is drawn again where it is. A leaf without handlers has
  no region, so a change of its size or place changes no hit map (a line whose width a keystroke
  changed used to rebuild the item's whole map). Lists gained `list_splice`: rows after a splice
  move to their new index, the same rows, nothing drawn again; a code view uses it for a line
  break.
- **C-72 — Value controls and tooltips are the Stage's to move and place** (Stage DS-32, DS-33).
  A node with `Handlers::value` (a `ValueSpec`: axes, steps, a thumb that is a paint boundary
  inside it) publishes a `VALUE` region and a `ValueTrack` whose thumb travels the control's
  padding box; the Stage drags it and Content gets the fractions (`UiEvent::Value`) at its
  handler, under C12.3. A tooltip shows at once (TT10: no hover delay): `ShellEvent::Tooltip`
  carries the control's text and whether it is anchored, and `World::show_tooltip` asks the Stage
  to place the tip; the tooltip setting is a tracked value, off by default (TT5).
- **C-73 — The terminal grid** (`05b` §8; its lock, its 8 ms reads and its rows as text are
  replaced by C-74–C-76). An emulator thread writes a `Grid` under a lock and
  wakes Content once until Content has read it; Content reads at most once per 8 ms
  (`TERM_FRAME_NS`), so a flood is drawn at the monitor's rate. Scrolling the whole screen turns a
  ring and is counted; Content moves its rows to their new screen rows (positions in a free
  layout: a transform each, C-71) and fills only the rows that came in. A row is a monospace line
  (C-67) with background runs, underlines and the cursor's block (`MonoDecor`). A terminal no view
  shows is still written and is read whole when a view comes back.

- **C-74 — A terminal's screen is published, never shared under a lock while parsing** (`05b`
  §8, `02c` §7.2; replaces C-73's one grid under one lock, whose unfair `Mutex` let the emulator
  re-take it piece after piece ahead of Content: p95 7.6–14.5 ms per read). The emulator parses
  into a `Grid` of its own, holding no lock, and publishes what changed into the shared screen
  (`TermShared::publish`): its scroll turns the shared ring the same way, its written rows are
  copied, a new size copies everything; the lock is held for that copy only. It publishes after
  a 16 KiB piece once Content has taken the last publication (`taken()`), and before it waits for
  more output, so under a flood the copy happens about once per frame; it wakes Content only when
  Content had taken the last one. Every ring row of the shared screen carries the number of the
  publication that last wrote it; a view keeps its own copy in the same ring and takes, under the
  lock, a comparison per row and a copy per changed row. So views of one session each take what
  changed for them, a view made later takes everything, and nothing is cleared on the shared
  side. Content's take never waits (`05n` §1: nothing shares a lock with Content): it only tries
  the lock, and while the emulator is publishing it takes at the next frame instead
  (`TermStats::busy`). (Gap: `02c`'s "short mutex" around parsing is what made Content wait.)
- **C-75 — A terminal is taken at the Stage's frame callback, only while shown at Live** (`05b`
  §8; Stage DS-34, asked for this). A view with something new whose item is Live asks for the
  item's next frame (`ShellRequest::FrameRequest`, once until answered) and takes in the turn of
  `UiEvent::Frame`, so it repaints at the display's rate and no faster; the Stage holds the
  request while no output shows the item at Live, so a terminal nobody sees is parsed and never
  taken. A demand back to Live asks again (the Stage drops a request for an item it has no
  placement for). With nothing published a terminal costs nothing: no wake, no timer, no turn
  (the real loop's check before parking counts "something new, no frame asked yet" as work,
  since a wake that lands while Content is busy is not delivered). The stage double answers at
  its frames, at most once per `vblank_ns`.
- **C-76 — Terminal rows are drawn straight from their cells** (`02c` §7.2 `cell_glyph`). One row
  node per ring row of the view's copy, a paint boundary with no children and no hit region: a
  scroll moves rows (a transform each, whole pixels; no hit map rebuilt) and only the rows that
  came in are encoded; when every row came in (a flood), no row moves: each stays and draws the
  ring row now under it (no layout, no transforms for the Stage). At encode time a row's prims come from its cells: one rectangle per run of
  a background colour other than the default, one glyph per cell through a `CellTable` (per text
  style) from (character, style) to (glyph slot, font instance, offset in the cell) — ASCII by
  array, the rest by hash, a miss shaped once (a wide character centred in two cells, a
  fallback face's glyph in its cell) — underlines by runs, the cursor's block on its row; cells
  past the last that draws something are skipped. No string, no spans, no text layout. A row
  lists the glyphs it uses once by a stamp per glyph, not by sorting. Combining marks are still
  dropped by the emulator (a cluster cell, shaped once and cached, is the next step).
- **C-77 — Publishing builds no list per node, and an unchanged chunk order builds no sets**
  (found on the terminal path; every item gains). `owner_order` and `encode_owner` push children
  on their stacks and reverse in place instead of collecting a list per node; `publish_item`
  compares the owner order with the last one first and builds the old and new sets only when it
  changed.

- **C-78 — Turn-end hooks, removal, Stage commands, the selection** (main's requests for the
  Program's default elements; stage DS-35, DS-36). `World::on_turn_end(hook)` runs each hook once
  at the end of a turn in which component code ran — a handler of input or of a shell event, a backend
  message, a worker's result, a computation, a build — before layout and publication, so what it
  changes goes out in the same transaction. Never at rest (no turn runs), and not after a turn
  that only applied the Stage's bookkeeping (`Configure`, `Demand`, blocks, frames, item grants)
  or took a terminal's rows; with no hook a turn pays one emptiness test. `World::remove(items)`
  frees the rows and queries of the elements and of an owner's cards (as `remove_item`, but
  sending no `Despawn`: the Stage removes the cards with their owner) and sends
  `ShellRequest::Remove` in the same transaction; the Stage saves the removal itself, as one undo
  group. `World::stage_command(command)` runs a Stage command as its key would
  (`ShellRequest::Command`); `UiEvent::Selection` reaches components as `ShellEvent::Selection`.

- **C-79 — A picture by source: one fetch, shared, let go when nothing shows it** (main's
  request: real pictures in cards and the Program's many-images workload). `World::image_source
  (parent, l, v, source, max_bytes, fit)` asks for the bytes once per source
  (`Request::Fetch`); every node showing that source shares the picture; until the bytes land the
  node draws a neutral placeholder (`image::PENDING`), then the picture is decoded on the image
  workers at the size shown and drawn over its average colour, as `World::image` does. The answer is picked up from the store's
  landed list, so a turn looks only at fetches that came. When no node shows the picture (its
  item released after the grace, a row recycled), its slot goes as for any picture, its bytes and
  key are let go, and a fetch still on its way is cancelled (`Request::CancelFetch`); showing it
  again fetches again. Every picture node is now a paint boundary of its own, so a version that
  lands redraws that picture only, not the card or grid around it; and which versions pictures
  want is worked out only in a turn where something about pictures changed (a node made or gone,
  a size, a scale, bytes or a version landed, a refusal), not by walking every picture node each
  turn. The decode and job workers
  retry results that waited for room in their ring before they sleep (the last results of a
  burst could stay behind).

- **C-80 — A composition's Record part resolves through a query of its own** (CC8, `05e` §10's
  "its query becomes this one Record"; gap: the Program has no resolver). The part opens
  `{"source":"record","where":[{"uid_eq":UID}],"limit":1}` as a query of its item, with a field
  mask (the whole card asks every field, description the body, call the title); the backend's
  adapter interns the row's UID into the store's Record id, so the snapshot's row names it (the
  Backend confirmed the shape and the id split); the part then shows the Record card (full), the body (description) or a call placeholder (calls
  are not on the new core), and until then its reference. A binding's ordinary Action that names
  no Record acts on the part's Record. Subscriptions a component part opens itself take ids from
  `store::OWN_SUBS` (0x8000_0000) up, one per (item, Record part) for the item's life; the
  Program numbers its own below.

## Round 4

- **C-81 — A terminal keeps its history; the Stage scrolls back through it** (`05b` §8: "the
  emulator keeps the history"; `05k`: "the Stage owns scrolling back"). Rows that leave the top
  of the primary screen in a whole-screen scroll (not a scroll region's, not the alternate
  screen's) are cut after their last cell that draws something and kept as shared lines
  (`term::Line`, an `Arc<[Cell]>`), at most 10,000 (the product's). The emulator cuts them holding
  no lock; a publication moves them into the shared history (pointer moves; the lines that fall
  out are freed after the lock is let go). The view is a scroll container the Stage owns: the
  history above a box for the screen as tall as the viewport, so at the end the screen stands
  exactly where it stands with no history, and a line of scrolling shows a line of history. History
  rows exist only while the view is scrolled back, for the lines within a viewport above and
  below what shows; at the end there are none, so a flood or a prompt pays nothing for the history
  (while the history fills, the screen's box moves by one transform per take; once it is full,
  nothing). The lines a view needs are shared with it at the next frame's take, never copied.
  Rows are placed by `term::place`, so no layout style is made per position. New lines entering
  the history, a key and a paste bring the view back to the end (`ScrollStickEnd`); Shift+Page Up
  and Shift+Page Down scroll by 10 lines (the product's step) as an intent (`ScrollTo`, now for
  plain scroll nodes too, `World::scroll_tos`). **Reading:** `05b`'s "a new output returns to the
  bottom" is read as "new lines in the history", so a line rewritten in place (a progress bar)
  does not pull a reader back.
- **C-82 — The grid follows the view's box.** After a layout of a terminal's item, the cells that
  fit its view (whole cells of its width and line height, 1–1,024 each way) are reported once per
  new size to `World::terminal_on_size`; the terminal component resizes its session: the emulator's
  screen after what is queued, the program through its pseudo-terminal (the Backend's adapter
  already turns `SessionEvent::Resize` into the pseudo-terminal's size). A screen that loses rows
  keeps the cursor's row: rows leave at the top, into the history, as a scroll would (xterm's
  behaviour); the emulator's cursor moves with them. **Gap:** several views of one session at
  different sizes — the last view whose size changed decides.
- **C-83 — A cluster is one cell, shaped once** (`05b` §8, `02c` §7.2). A character with combining
  marks or variation selectors on it, or joined by a zero-width joiner, is one cell flagged
  `CLUSTER` whose character numbers the cluster's text in its screen's table (`Grid::cluster`;
  numbers in the private-use plane from U+100000, so a cell stays four bytes of character; at most
  65,534 clusters a screen and 1,024 bytes a cluster, past which marks are dropped and the
  character stays). The table is append-only and travels with publications. A view shapes a
  cluster once per (text, style, width) with Parley at the reference size (the shaper places the
  marks), centred in its cells like a single character, cached in its `CellTable`; glyph ids are
  now per (font instance, glyph slot), so a row lists a glyph once however many characters or
  clusters draw it.
- **C-84 — The emulator's alternate screen is kept apart** (gap: it was cleared). Entering it keeps
  the primary screen's cells; nothing scrolled on it goes into the history; leaving restores the
  primary screen (and the cursor, for mode 1049). `CSI 3 J` erases the history.
- **C-85 — Chunk ranges come from size classes** (the cost of every re-encode). A chunk is written
  anew at each change and its old range comes back a frame later, so ranges are taken and given
  back all the time — a terminal flood takes one and gives one back per row per frame. Each did
  several B-tree operations (best fit, split; merge on return). Ranges up to 8,192 prims now take
  a slot of their power-of-two class from a free list, constant time each way; a class with no
  free slot carves a slab of 16,384 prims from the best-fit map; larger ranges keep the map. When
  the map has no room, every free slot goes back into it, merged, before another block is asked
  for, so the classes never hold memory a larger chunk needs. The price is rounding (at most
  twice a chunk's prims while it is out).
- **C-86 — A composition lives in an Area of its own** (CC11; one-off wire edit routed by `main`,
  noted in `crates/stage/HANDOFF.md`). `AreaDef` gained `immunity` (`None` by default, `AreaDef:
  Default`); the Stage copies it into the `AreaSpec` of a Content-declared Area. A composition
  item declares, once per item and again when its box changes size (`World::item_size`, a
  tracked read made for it), one Area over its whole box: `Isolation`, no attraction, no sort,
  no rules ("changes off"). It lives with the item's kept scope, built or not. The Program gives
  `Kind::Composition` a default placement of 1,000 × 900.
- **C-87 — A code view's columns follow the caret** (`05b` §7). The view lays out only the columns
  of its window (C-67); `World::code_reveal_col(view, col, margin)` moves the window so the
  caret's column shows with 4 columns to spare, its width the view's own in cells. The Stage owns
  vertical scrolling; sideways the editor moves the window on caret moves (End, typing at the end
  of a long line, Home), not on the wheel: a region that takes the wheel loses the Stage's
  vertical scrolling (C-55).
- **C-88 — Markdown blocks** (`05b` §6, `02c` §7.2; parsed by pulldown-cmark 0.13.6, already in
  the lock). A body is cut into blocks — paragraph, heading, code, list item (task state),
  rule, table row, picture, raw HTML — each with its visible text and inline spans as byte ranges.
  A block's id hashes its kind, text, nesting and how many equal blocks came before it; its place
  in the source (and a task's state byte) is outside equality and the id, so an edit above a
  block neither renames nor rebuilds it. A task's box re-locates its block by id in the current
  text before flipping it (`toggle_task`). Shown as ordinary rows: text with colour spans
  (strong, emphasis, code, links and struck text as colours: weights wait for faces in spans),
  monospace lines on a background for code (`World::mono_label`; the Program's monospace face is
  `World::mono_face`), list markers or a checkbox, cells for a table row, a picture by source. A
  card shows the first 4 KiB of a body, cut here (a few µs) into at most 24 blocks, through a
  memo that stops at equal blocks; a Record's long body (`card::body_document`) is cut on a
  worker when over 4 KiB (the newest cut wins) and shown as a measured virtual list in which a
  row is made again only when the block at its index changes.
- **C-89 — Work posted from other threads; custom Castles** (CC12; shapes agreed with `main`).
  `World::poster()` gives a `Send + Sync + Clone` handle whose `post(|w| ..)` runs on the Content
  thread in its next turn (after the backend's messages, with the workers' results), waking it
  only when nothing was waiting. `World::set_ext` / `ext::<T>()` register a component's shared model by
  type for code that has only the World. `castles::Castles` is the model the library component and the
  Program share: a list and a status the Program sets (`post_list`, `post_done` from its
  threads), an outbox of `Save { name, items }` (the selection, at most 256; the name checked:
  1–80 characters, no control characters), `Add`, `Delete`, `Refresh`. The Program owns the
  scene capture and the files.
- **C-90 — Find in the editor** (`02c` §7.2: "Find ... run on workers over snapshots"). Ctrl+F
  opens a bar above the text with the selection as the needle; each needle typed is searched on
  a worker over a snapshot of the rope (the newest search wins, at most 10,000 matches); Enter
  and F3 select the next match (wrapping), Shift+Enter and Shift+F3 the previous, and the view
  shows it; Escape closes the bar and gives the keyboard back to the text.
- **C-91 — The Organ library** (CC13, own components). Components are Records of kind Sand; the
  library lists them with its own query (`kind_eq: sand`, a field mask of head and body),
  inspects one (its document checked on a worker: name, parts, origin), deletes one, saves a
  composition into the Organ (checked here first, then the allowlisted `create-record` action of
  kind Sand the Backend maps), and asks the Program to add one to the canvas (`OrganOp::Add`). A
  contact's packages wait for the Backend's `SandPackage` operations.

- **C-92 — The editor saves a granted file, guarded by what it read** (`05u` #40; shapes from the
  Backend, 5db1d61c). No component names a path: a document opened from a file is keyed by its
  source (`files/<path>`, `file:<grant>`, `file:<grant>/<path>`), opaque text never parsed.
  `DocStore::open_file` fetches the bytes through the grant (`Request::Fetch`), shows them as text
  once they land (a non-UTF-8 file says so), and keeps their XXH3-64 (seed 0, `bus::file_stamp`,
  on a worker over 1 MiB). Ctrl+S sends `Request::SaveFile { target, bytes, expect }`;
  `Receipt::Saved` carries the outcome: `Accepted { hash }` (the next save's guard), `Changed` (the
  file changed on disk: the text stays for the user to review), `Refused`, `Failed`.
  `World::on_saved` hears it; `World::receipt` follows it like any mutation. Where the file
  stands is a line under the text while there is something to say, so the text never moves for
  it. `EditorDef` keeps its fields (the Program's literals stay valid).

## Round 5

- **C-93 — Components reach files through the interface's picker, never a path** (`05u` #40,
  stage DS-42; the API agreed with `main` for Elements, who build the picker element).
  `World::pick_file(requester, mode, scope, keep)` calls the opener the workspace components install
  once (`World::set_file_picker`, a `PickerOpener` that makes the picker element from a
  `PickerAsk { requester, name, mode, scope }`) and sends `ShellRequest::FilePicker`; `name` is
  the requester's item title. The picker element hands the user's choice over with
  `World::file_picked(picker, paths)` (the Stage lets it through only after the confirm gesture it
  saw) and ends with `World::file_picker_closed(picker)`. The requester hears
  `ShellEvent::FileGranted { item, grants }` or `ShellEvent::FileRefused { item, reason }` (the
  Program's answers, through the Stage). **Gaps filled:** a refusal decided here — no opener, the
  opener gave `None`, an unknown requester — and a picker that closed or was removed without a
  choice (`files::CANCELLED`; the Stage sends nothing on a cancel) are heard in the next turn,
  never inside the call that asked; a picker reopened for another request cancels the earlier
  one. **Second line for `hit_flags::PICK`:** `Handlers::pick` is published only while the node's
  item is a picker with an open session, so no other element and no composition carries it
  whatever its handlers say (compositions cannot set it in any case: their templates make clicks
  only). Also for Elements: `World::highlight(target)` (`ShellRequest::Highlight`),
  `World::hide_tooltip()`, and `vocab` re-exports of `FileGrant`, `FileMode`, `FileScope` and the
  drag types.
- **C-94 — Keys nothing focused used go to the item's root** (`main`, reporting the gap for
  Elements: with nothing focused inside an item, every key but Tab was dropped). While nothing in
  the item has focus, its root's `key_mods` and `key` handlers get every key, and Tab enters the
  item only if they leave it. With a control focused, the keys it leaves — not used by its own
  handlers, not a field's, not Tab, not Return or Space on a control that clicks — go to its
  root before Escape gives the focus up (a dialog's Escape, a panel's shortcuts). A root whose
  handlers take no pointer (keys only) publishes no region of its own: the body's stays (C-42).

- **C-95 — A terminal's glyphs are listed once per view, not by every row** (the cost of a
  full-screen take on both threads; `02c` §7.2). A chunk's glyph list tells the Stage which
  glyphs to have ready; every row of a flood listed its own (two allocations a row, a check per
  glyph, freed again when the chunk came back), and the Stage, which ensures an item's text once
  per patched chunk over all its chunks, walked 60 lists for each of 60 row patches a take.
  Now one node after the screen's rows (`RowSrc::Glyphs`, a chunk with no prims) lists every
  glyph of the view's cell table, and is encoded again only when a row met a glyph the table did
  not have — later in the same publication, since it comes after the rows, so a new glyph is
  listed in the transaction that first draws it. Screen rows list none; history rows (rare,
  scrolled back) keep their own lists. **Reading:** the Stage's text ensure is set-based (a glyph
  present in a set stays), so a list per view is equivalent to a list per row.
- **C-96 — A row is measured when it is published, on the emulator's thread** (the take and the
  encoding of a flood). Rows are mostly short: the encoding scanned every row from its end for
  the last cell that draws, and the take copied whole rows. A publication now measures each row
  it carries (`term::RowMeta`: the extent past which nothing draws, and whether a background
  other than the default or an underline occurs before it) before its lock, and the measure
  travels with the row to the shared screen and to each view's copy. The take copies a row's
  cells only up to the larger of its new and old extents (past both, the copy's cells draw
  nothing either way); the encoding starts at the extent and skips the background and underline
  passes of plain rows; a plain ASCII cell is one load from a dense table (`CellTable::ascii`).
  A change of the default background makes every row's measure conservative.
- **C-97 — Content dragged out of the canvas** (stage DS-43; `05d` §11's mirror).
  `World::drag_out(node, offer, end)`: a control says what it can be dragged out as — a
  `DragOutFn` that builds a `DragOffer` (`DragOffer::text`, `::file(source)` for a grant,
  `::bytes(mime, ..)`, `.and(..)`), called once, when a press on it has travelled
  `DRAG_TRAVEL` = 5 logical px on the screen (item units × the item's content scale); a shorter
  press stays a press (a click). Content then sends `ShellRequest::DragOut`; the Stage cancels
  the press. `UiEvent::DragOutEnded` reaches the control's `DragEndFn` as `DragEnd::Elsewhere` (now
  `Cancelled`, and a drop on a program ends as C-106 says)
  (a program took or refused it, or it was cancelled) or `DragEnd::Canvas(DropAt)`, and a drop
  on the canvas is a native drop every component hears: `ShellEvent::Dropped { from, at, data }`
  (the element under the release decides what it does with it). Its region carries
  `hit_flags::DRAG`. **Gap filled:** a press's point is in its region's space and the motions
  of the implicit grab in the item's, so the travel is counted from the press when the region
  lies in the item's own space, and from the first motion otherwise (one motion's worth of
  travel at most). The Record card's title drags the card out as its text (title, then body).
  **Not done:** a move (`DragActions::move_`) is offered only if a component asks; nothing
  removes content at a move's end, since `DragOutEnded` does not say whether the program took a
  copy or a move.
- **C-98 — Smaller calls for Elements** (`main`, for the tutorial's TU14 and the toolbar):
  `World::scroll_into_view(n, margin)` asks every scroll container of the item that holds `n`
  for the smallest move (`PropPatch::ScrollTo`) that shows it with `margin` around it: the
  nearest container for `n`, each next one out for the nearer one's viewport (whose own offset
  is the Stage's). The tracked read of an item's configured size Elements asked for is
  `World::item_size` (C-86), which existed already. The stage double keeps the glyph lists of
  the chunks it applied when `keep_txns` is set (`StageDouble::glyph_lists`).

- **C-99 — The editor opens the file the user picks** (`05u` #40; queue item 3). Through `Components`
  (`editor::editor_in(def, docs)`), Ctrl+O asks the interface's picker for a file to read and
  write (`World::pick_file`); the granted file's source becomes the item's document, read
  through the grant with `DocStore::open_file`, coloured by its name (`Syntax::for_name`), saved
  back with Ctrl+S (C-92). The item shows it at once: `World::set_builder(item, builder)` makes
  a built item's rows again by another builder in the same turn, so no frame shows it empty. A
  refusal is said on the file line under the text (or as a notice); a cancel changes nothing.
  **Not yet:** `Components::settings` does not save that an editor shows a picked file (a grant kept
  across restarts is the Program's, `keep` for a pinned requester).
- **C-100 — A contact's packages in the Organ library** (CC13; the Backend's shapes, recorded in
  HANDOFF). The library lists the `sand-packages` catalogue (a query of its own, `World::own_sub`:
  name, author, version, whether its origin is verified); Show asks for one package's manifest
  by its catalogue row id (`sand-package`) and shows, before anything else, what it asks for
  (field 53 `permissions`, a list said plainly: "It asks for: network, clipboard."), then its
  licences and credits. Receive appears only once the manifest has landed, so the permissions
  are always shown first, and sends `{"action":"sand-package","operation":"receive",
  "package":<row id>}`, followed to its receipt; the received component is added to the canvas
  from the Organ's own list, a separate step as the product's. **Reading:** the package's row id
  is the catalogue row's key.

- **C-101 — Bold and italic are the family's own faces** (queue item 5; `05b` §6 Markdown).
  `text::Faces` — byte ranges with `face_bits::{BOLD, ITALIC}` — ride on a text node
  (`World::set_text_faces`) beside its colour spans. On the word path a word is shaped in its
  face; a word whose face changes inside it is set from its pieces, each in its face, side by
  side (as a colour change inside a word is, C-64); on Parley's path the ranges take the
  family's weight and slant. `TextSys::styled_face(face, bits)` finds the face once among the
  faces the Program loaded: same family, weight 600 and up for bold, italic slant for italic;
  without the exact face bold is kept before italic, and without either the face itself (so a
  family of one face shows ranges as before). Every face is now shaped with its own weight and
  slant named, so Parley takes exactly that face of its family. Markdown sets strong text bold,
  emphasis italic, headings and a table's head bold, keeping its colours. **Needs:** the Program
  to load Lato Bold, Italic and Bold Italic beside Lato Regular (asked of `main`).
- **C-102 — The picker's choice needs its key; assistive clicks are the core's** (`main`, from
  shell's review; stage DS-47). `World::set_file_picker` returns a `PickerKey` that only it makes;
  `World::file_picked_with(&key, picker, paths)` sends the choice only with the installed
  opener's key (installing again makes old keys worthless) and only for an open picker. The
  unkeyed `file_picked` stays until the workspace components' picker passes its key, then goes. Component
  crates cannot name `ShellRequest` (they depend on `lince-wire` only for tests), so `World::shell`
  is not a way around it for them; narrowing it for built-in code is noted in HANDOFF. A click of
  assistive technology (`Content::access_request`, `Action::Click`) is pushed by Content's core,
  before its handler runs, to the turn's `Txn::access`, which nothing in `World` can reach: the
  Stage takes such a click on an open picker's PICK control as a confirm gesture.

- **C-103 — Program windows in the selection** (stage DS-48; `main`'s request for Elements).
  `ShellEvent::Selection` and `DeleteRequest` carry the program windows beside the items, as the
  Stage sends them; `World::close_windows(windows)` closes the ones the user confirmed
  (`ShellRequest::CloseWindows`; nothing is sent for none); `vocab::WindowId`. The unkeyed
  `World::file_picked` is gone (Elements passes the key since 47137f1e): a choice reaches the
  Stage only with the installed opener's key (C-102).

- **C-104 — A refused Stage command reaches components** (stage DS-50). `UiEvent::CommandRefused
  { command, reason }` becomes `ShellEvent::CommandRefused { command, reason }` for every
  listener; the edit panel (under main's one-off in lince-workspace) shows a group command's
  reason. Content also made, under main's one-offs while Elements was paused, the panel's and the
  deletion dialog's program windows and its Group, Ungroup and Detach buttons (noted in
  `crates/workspace/HANDOFF.md`).

## Round 6

- **C-105 — The tutorial's gate as Content keeps it** (TU26–TU28; stage DS-52, DS-58; queue item
  2). `World::gate(Some(list))` sends `ShellRequest::Gate { allow }` — elements whole, or one
  control of an element (`(ItemId, Option<NodeIdx>)`) — and `None` lifts it; the Stage is told
  only when what it enforces changes, so a component may call it at the end of every turn.
  `World::set_navigates(n, on)` (`Handlers::navigates`) publishes `hit_flags::NAVIGATE`: such a
  control stays usable on any element while the gate holds. The Stage swallows presses; what it
  cannot see is Content's: `focus_order` (Tab inside an element, `FocusEnter`) keeps only what the
  gate allows (`World::gate_allows`: navigates, or `World::gate_lists`: the element listed whole,
  or the listed control and what lies inside it); setting the gate moves Content's focus off a
  control it does not allow, and `set_focus` refuses one while it holds; assistive technology
  cannot click, focus, set a value or replace text on such a control (blur and scrolling stay);
  and an element listed by one control takes no keys at its root (C-94's root keys act on more
  than that control). **Gap filled:** a popup opened from a control the list allows (a
  dropdown's menu when the step points at the dropdown) is added to the Stage's list whole while
  it is open — Content knows each popup's anchor from `World::popup` — and nested popups follow
  in the order they opened; one opened from a control allowed only because it navigates is not
  added (its own navigating controls work anyway). **Known limit:** the Stage's gate is one list
  for every output, so with two outputs the one not showing the practice workspace is gated too.
  `Operations::forbidden` (TU27) is separate: components check `operation_allowed`; the gate never
  reads it. Test: `protocol` `the_tutorials_gate_lets_only_what_it_allows_act`.
- **C-106 — A drag into a program ends when the program finishes; a move removes what moved**
  (stage DS-65; queue item 1; C-97's "not done"). A release over a program window no longer ends
  the drag for Content: `UiEvent::DragOutFinished { item, action }` comes when the program has
  the data, and each `DragOut` ends with exactly one of it or `DragOutEnded` (cancel, refusal,
  canvas drop). `DragEnd` says how it ended: `Cancelled` (nothing taken: cancelled, refused, or
  the program gave up), `Copied`, `Moved`, `Canvas(at)`. **A move is the control's to carry out:**
  `DragOffer::moving()` allows it (`DragActions::move_`), and the control's `DragEndFn` hears
  `Moved` and removes what it offered — a card itself (`World::remove`), a selection's text —
  since only the component knows what its offer stood for; Content never removes on its own.
  **Gap filled:** a `Move` from a program for an offer that did not allow one counts as a copy,
  so nothing is removed that the component did not mean to give away. No built-in offers a move
  yet (the Record card's title stays a copy: a card dragged into a program never loses the
  Record). `DragEnd::Elsewhere` became `Cancelled` (only Content's tests matched on it). Tests:
  `protocol` `a_program_that_finished_a_drop_says_whether_it_took_the_content_away`, `null_stage`
  `content_moved_into_a_program_is_removed_and_a_copy_stays` (the real Stage: a copy leaves the
  card, a move removes it from the Stage).
- **C-107 — A picture card's summary shows its picture** (queue item 6; `04c` C3's summary chunk:
  "frame + title"; the Program's picture grid showed titles only below the Live threshold).
  **Which items:** one whose root shows a picture filling it (`World::image` or `image_source`
  with `Fill` on both axes under the root: a picture card) names it by itself while built; a component
  names one with `World::summary_picture(item, source, max_bytes, fit)` or
  `summary_picture_key(item, Some((key, fit)))` — needed for an item drawn as a summary before
  it was ever built (zoomed out from the start), since an unbuilt item has no rows to read.
  **The look:** inside the frame (inset by its 2-unit border), the picture as its fit says, over
  its average colour until a version has come; behind the title a band of constant height on the
  screen (17 logical px, black at 67 %), drawn under the label's `SCREEN_SIZED` node as wide as
  anything and cut to the box by the clip, so the title reads on any picture at every summary
  zoom; the clip is then rounded as the frame (8 units). **Which pixels:** the Live version while
  one is at hand (an item built at a Live demand, the Stage drawing its summary between the
  demand threshold 0.36 and the Live one 0.45), else a thumbnail, decoded on the image workers at
  the summary's largest drawn size — its box at the Live threshold 0.45, below which the Stage
  draws a summary — fitted exactly (a summary does not grow with the zoom), at most 128 device px
  on its longer side (`image::THUMB_MAX_SIDE`); it is asked for only where no Live version will
  be at hand (an item not built, or let go 2 s after its Live demand ended, so it lands during
  that grace), and a summary's picture by source is fetched only then. A thumbnail no summary
  shows is given back; a picture by source a summary shows keeps its entry and its thumbnail and
  lets its bytes go once the thumbnail came (a sharper one fetches them again). **Gap filled:** a
  summary clip is now made again when the box is resized (it kept its first size before) and
  when its rounding changes: a new clip slot, the old one removed through the free ring. Tests:
  `images` `a_picture_cards_summary_shows_its_picture`,
  `a_summary_picture_by_source_is_fetched_only_when_a_summary_needs_it`.
- **C-108 — An editor saves the file it shows** (queue item 7; C-99's "not yet"). An editor
  that opened a picked file (`DocStore` records it per item) answers `Components::settings` with
  `Kind::Editor(EditorDef { doc: <the grant's source>, text: "", syntax: <by the file's name>,
  .. })`, so the Program can save it like a Todo's or a Kanban's settings; declared again with that
  kind, the editor reads the file through the grant when the item is built
  (`editor::is_file_source`: a key `file:…` or `files/…` with no text) and saves it again. Ctrl+O
  now asks the picker with `keep: true`: the Program keeps a pinned editor's grant across
  restarts by its own rule. **Needs:** the Program does not save components' settings yet (nothing
  calls `Components::settings`), and the Backend does not persist grants yet, so after a restart a
  restored editor says the file could not be read until both land. `Components::close` forgets it.
  Test: `editor` `ctrl_o_opens_the_file_the_user_picks` (the settings, then a new session
  reading the file again).

## Round 7

- **C-109 — Components' timers** (gap: Content had no timer a component could ask for; main's refused-command
  notice, lince-workspace EL-50). `World::after(delay_ns, f) -> TimerId` runs `f` once on the
  Content thread, in a turn, when it is due; `cancel_timer`; `next_timer`; `run_timers(now)` (the
  turn calls it; a test passes a later time to run timers early). Content's loop parks until the
  earliest of a release grace, a build's promotion dwell and the timers, so a pending timer costs
  one wake when it is due and nothing before, and `has_work` counts a due one. A timer's turn is
  component code: the turn-end hooks run after it. **Reading:** for a change the user is meant to see
  happen by itself (a notice that goes after a while), never polling or animation — what moves at
  the frame rate is the Stage's (`05ac`: the Stage owns what must be instant). Not tied to a
  scope: the code that makes one cancels it, or its callback checks that what it acts on is still
  there (tying it to the current scope would leave a cleanup entry per re-armed timer in a scope
  that lives long). Test `protocol` `a_timer_runs_once_when_due_and_a_cancelled_one_never`.
- **C-110 — A text field's inline text boxes** (queue item 4; `02f` Part 16, X1: the tree is a
  projection of the rows, here of the field's own layout). Every text field that is not secret
  gets AccessKit `TextRun` children — Parley's spans of one style, with each character's length,
  position and width and the words, placed from the field's text origin (its box plus padding,
  in the item's space like every node) — and its caret and selection as the field's
  `text_selection`, with the `SetTextSelection` action: a screen reader reads characters, words
  and lines and follows the caret. **Reading:** Parley builds them (its `accesskit` feature, on
  the vendored crate already in the lock file: `PlainEditor::accessibility`,
  `select_from_accesskit`), so the runs are the same layout that is drawn and keep their ids
  while their spans stay; their ids are Content's own space (`RUN_BASE`, the top two bits) and
  resolve to the field for actions. A field is sent again when its text or its caret changes
  (`field_changed` already marks it), only while a client is attached (X2: no cost otherwise).
  A secret field has no runs (its value was never sent). `SetTextSelection` is gated like a
  focus (TU26) and ignored while the input method composes. **Not yet:** read-only text
  (paragraphs, Markdown blocks) and the code view's lines as text runs. Test `protocol`
  `a_fields_text_runs_and_caret_reach_assistive_technology`.
- **C-111 — A summary's thumbnail is made with the Live version** (queue item 5; C-107's "one
  decode instead of two when a card is let go"). A Live decode of a picture a summary shows (an
  item names it: `thumb_users > 0`) also makes the thumbnail that summary will need — for the
  largest box among the items naming it at the Live threshold, `thumb_size` — by resizing the
  Live version's pixels in the same worker job (premultiplied, so a linear filter is right; the
  pixels are borrowed, not copied). Content keeps it unsent (`Entry::thumb_ready`: at most 128 px
  on its longer side, 34 KiB for 108 × 81) and sends it when a summary needs it — the item let
  go, or its Live demand ended — in place of a decode of the bytes. It is made only when no
  thumbnail of that size is sent or kept, is dropped when no summary shows the picture, and a
  Live version smaller than the thumbnail makes none (the bytes are decoded then, as before).
  **Reading:** kept in Content rather than sent at once, so the Stage holds no second texture
  for a card that is never let go while zoomed out; the cost is that small buffer per built
  picture card. **Measured** (components' `load thumbs_from_live`, fast, under the lock, three
  runs): 200 built cards zoomed out and let go cost 4.0–4.3 µs of Content time each, 200
  thumbnails sent and none decoded; a worker's thumbnail of a 2048 × 1536 JPEG photo costs
  0.77 ms from its Live version against 32.6 ms decoded from the bytes (medians), so a zoom-out
  over 200 photos no longer queues ~3 s of decoding on the two workers before every summary shows
  its picture. `ImageStats::{thumbs_decoded, thumbs_from_live}`. Test `images`
  `a_picture_cards_summary_shows_its_picture` (sent with no decode; its pixels within 12 per
  channel of a decoded thumbnail's).
- **C-112 — Only the core sends the Stage requests** (round 5's "narrowing `World::shell`").
  `World::shell` is `pub(crate)`: built-in code (the Program, the component crates) asks through the
  World's typed calls (`pin`, `declare`, `gate`, `file_picked_with`, `remove`, …), so nothing
  outside the core can push a request the core has not vetted — a picker's choice without its
  key (C-102), a gate, a removal. Nothing outside Content pushed one (the Program's and the
  tests' own `shell` lists are the double's and the transaction's); the whole tree builds
  unchanged.

## Round 8

- **C-113 — Live previews over a node, scroll containers of several elements sharing one offset,
  and text with no ink** (queue item 1: Overview's previews on stage DS-76 with DS-77's split).
  - **Previews** (`previews.rs`). `World::preview(n, key, workspace)` asks the Stage to draw a
    workspace live over node `n` (`ShellRequest::Preview`). **Reading:** the request names a
    slot, a box in that slot's space and a clip, which are only known after layout and encoding
    (a scroll viewport's clip slot is made at encoding and made anew when the viewport changes
    size), so the core resolves them at publication (`flush_previews`, after `publish`) and sends
    a request only when one of the three changed; a component names a node and never handles slots
    (C-112). A node that goes — its rows released 2 s after its element hides, a rebuild —
    takes its preview with it (`workspace: None`); naming another node or workspace under the
    same key sends it afresh. `World::clip_around(n)` is the clip that cuts a node's box (the
    nearest scroll viewport's, or the nearest clipping node's). Cost: nothing while no preview
    exists; with previews, one box lookup per preview per published turn.
  - **Scroll groups** (`scroll.rs`; DS-77's "one scroll offset driving both, Content's to
    keep"). Two elements drawn as one list must scroll in the same frame, and the Stage scrolls
    each container on its own; a Stage-owned offset copied into the other element would arrive
    a frame later (a wheel line of 24 px of misalignment for a frame at every step). **Reading:**
    the group's offset is Content's: `World::share_scroll(group, n)` makes a plain scroll node's
    viewport a `WHEEL` region (in the node's own space, like a control's), the wheel's px delta
    (`PointerKind::Wheel::delta`, the Stage's 24 px a line or a touchpad's own) moves the group,
    clamped to the smallest member's range, and every member is sent the exact offset as a
    `ScrollTo` of its whole viewport (the Stage's smallest move to a viewport-sized rectangle
    lands on it exactly) in the same transaction, which the Stage applies whole.
    `World::follow_scroll(group, n)` joins a member that takes no wheel and publishes no region
    at all (a list drawn under another member: Overview's backdrop). `scroll_into_view` inside a
    member moves its group. What the Stage reports back is adopted only past 1 px (its rounding
    to device px would otherwise eat a touchpad's fractions; a larger difference is a clamp).
    A rebuilt member takes the group's offset. **Cost:** a wheel step is one Content turn
    (handler, two owner props, publication); the scroll latency gains that turn (well under a
    millisecond at rest) against a Stage-owned scroller, the price of alignment. Only plain
    scroll nodes join (a virtual list's anchoring adjusts would need the group to follow them).
    **Gap:** a member's viewport is opaque to presses between its own controls (a `WHEEL`
    region is a press region for the Stage); a pass-through-for-presses flag would need the
    Stage. The stage double now routes the wheel as the Stage does: a `WHEEL` region sends it to
    Content (`StageDouble::wheel`).
  - **Text with no ink** (premultiplied colour 0) emits no glyphs: it takes its room and draws
    nothing — a layout twin, as Overview's backdrop lays out the titles drawn above it.
  - Also `World::pin_to_window(item, window, anchor, offset)` (stage DS-74, queue item 2), shown
    before pinned so a window already gone hides it again.
  - Tests: `protocol` `previews_follow_their_nodes_and_go_with_them`,
    `a_scroll_group_scrolls_two_elements_lists_as_one`.

- **C-114 — A field's selected text drags out into a program, as a move** (queue item 3; C-106's
  "no built-in offers a move"). A press on the highlight of a field's selection (one click, no
  Shift; `Field::on_selection`) no longer moves the caret at once: it counts the travel like any
  drag out (5 px), and the caret goes where it pressed only if it stays a click (at the release:
  `drag_press_over` hands the pending click back). Past the travel the field offers its selected
  text (`Field::selected`) as `DragOffer::text(..).moving()`; a program that takes it away
  (`DragEnd::Moved`) removes it from the field as a cut does — an edit through the field's
  session, so Ctrl+Z brings it back for a Record's field — and only if the text at that place is
  still what was offered, so nothing the user did not give away is lost; a copy, a refusal or a
  cancel leaves the field as it was; a canvas drop is the ordinary native drop every component hears.
  **Reading:** the field is the core's own built-in, so the offer is the core's too — no handler
  for components to install, and a secret field (or one composing) offers nothing. Test `protocol`
  `a_fields_selected_text_drags_out_into_a_program_as_a_move`.

- **C-115 — An element can keep `Tab` within itself without being modal** (main's one-off for
  the notifications panel; refines DS-58's Content side). `World::keep_tab(item, on)`: while on,
  `Tab` past the item's last control (`Shift+Tab` past its first) wraps inside it as in a modal
  item, instead of reporting `Txn::tab_out`. **Reading:** a panel that holds the keyboard until
  Escape (the notifications panel, N9) behaves as a popup for `Tab`, but must not take every key
  or hold presses the way `World::modal` asks the Stage to; so this is Content's alone (no
  request), beside `modals`. Test: lince-boards `notifications`
  `the_panel_takes_the_keyboard_and_escape_gives_it_back_to_the_bell`.

## Round 9

- **C-116 — User compositions on the template path** (queue item 1; `05e` §9: "Compile: a
  template, exactly like a built-in card's", CC14). A composition used to build its rows with
  the World's ordinary calls — a computation and a closure per text, a closure per button and per
  listener, a signal per value and per constant, its programs cloned into each — about 1.2× a
  built-in template. **Reading:** the template path gets what a composition needs, generically, so
  a built-in written in Rust and a composition compile to the same thing: a template's
  `TemplateLogic` (one per template, shared by every instance) gives an instance's locals, the
  texts computed from them (`SlotProp::Computed`, a function-pointer binding), what its clicks
  (`Click::Logic`, one registered action for every template) and listeners do, and the parts it
  builds itself (`TemplateDef::part`: a Record part's query and card, another component). An instance
  holds its rows, bindings, listeners and its locals and nothing else: listeners and the
  instance's clean-up are function pointers with integers (the reactive core's `listen_bind`,
  `on_cleanup_fn`), an instance makes a Record signal only when its template reads a Record, and
  its rows go into one allocation. A composition document is checked on a worker and compiled
  into a template **once per distinct document** (`CompositionStore`, by the text's hash), whatever
  the number of items showing it; its literal texts become static labels (shaped once), its
  expressions computed slots that load only the inputs a run reads (the stack on the thread's
  stack; a join of texts written once), its buttons logic clicks, its bindings listeners, its
  constants the template's; the event's payload is a local only when a text reads `event`.
  **Deviation (from the previous build, for the design's view state):** a composition's values
  belong to its item, under its kept scope, so they outlive a release and a rebuild (`05ah` step
  2) — zooming out no longer resets a counter; a document change starts them again. An item
  shows nothing while its document is being checked (was "Checking the composition…": a label
  built and dropped a turn later); its own Area (CC11) is a binding, not a closure.
  **Measured** (components' `load composition`, fast profile, the stage double, under the lock;
  figures in the HANDOFF): the Day counter (a title, a count over a value, a button, a listener)
  at 1,000 instances costs a built-in on the template path 7.5 µs per instance to build, 3.3 µs
  per instance for an event all of them show, 6.8 KB each; the composition 7.8 µs, 3.5 µs, 6.8 KB
  (1.03×, 1.09×, 1.01×); the composition through the Program's item path, with its own Area and
  its document's lookup, 8.9 µs, 3.9 µs, 7.7 KB, where it was 16.5 µs, 4.2 µs and 10.9 KB.
  **Not done:** templates are never released (one per distinct document a session shows, a few
  KB each; a count of the items using one would let it go). Tests: protocol
  `a_templates_logic_computes_hears_and_clicks_for_each_instance`, components composition
  `items_of_one_document_share_its_check_and_template_and_keep_their_values`.

- **C-117 — Read-only text and code lines as text runs** (queue item 2; C-110's rest; `02f` Part
  16, X1–X2). A screen reader reads a field by character and word since C-110; now also every
  semantic label: paragraphs, Markdown blocks, a code view's lines. **Reading:** a label's runs
  are the text as it is laid out. A proportional text is laid out again by Parley at the width it
  was broken at, with its faces, and Parley's own builder (`LayoutAccessibility::build_nodes`, the
  one fields use) makes the runs: each span of one style a `TextRun` with every character's
  length, position and width and where its words start. A monospace line (`TextData::mono`: the
  code view, a Markdown code block) needs no layout: its characters sit on the cell grid exactly
  as `mono_line` places them (a wide character two cells, a tab to its stop, a combining mark on
  the cell before), in runs of at most 255 characters linked along the line, a word starting at
  a letter, digit or `_` after anything else; at most 4,096 characters of a line
  (`MAX_ACCESS_CHARS`). Run ids are a hash of the label's id and the run's place (the top two
  bits Content's run space, as C-110's), so a label sent again after a change keeps them and the
  id map does not grow. **Gap filled:** Markdown's paragraphs, list items, table cells and
  code-block lines, and the code view's lines, had no semantics — a screen reader did not reach
  them at all; they are labels now (one semantics entry per row built, nothing per frame).
  **Cost:** only `Access::push_node` builds runs, and it runs only while a client or a test is
  attached (X2): none without one (`TextStats::access_runs` stays 0, asserted); attached, one
  Parley layout per proportional label sent (all Live labels at attach, then the changed ones),
  arithmetic for a code line. Test `protocol`
  `read_only_text_and_code_lines_reach_assistive_technology_as_runs`.

- **C-118 — Content never parks with sends left on its side of a full ring** (main's question
  about a stall of 60 s in a pictures run, which turned out to be the proof's stand-in; found by
  reading Content's park and wake path). The park itself is sound: Content arms its wake,
  re-checks every ring and its pending work, then parks; a producer swaps the armed flag and
  unparks, and an unpark before the park leaves a token. But a send into a full ring (the Stage's
  transaction ring holds 64, Dynamics' command ring its own) spills on Content's side and is
  retried only at the top of Content's loop, after a wake, and nothing wakes Content when the
  other side makes room: with nothing else to do it parked indefinitely, its transactions unsent.
  **Fix:** while anything is spilled (`Sender::spilled`), Content parks for at most a millisecond
  and flushes again; otherwise nothing changes. The Stage's own spill of the UI ring has the same
  shape (render's, told to main). Test `real_loop`
  `transactions_left_on_a_full_ring_go_out_without_another_wake` (64 of 120+ transactions arrive
  without the fix, every one with it).

- **C-119 — Hover, presentational items, and items that join the tree after a client attached**
  (queue item 3: Overview's hover highlight and its backdrop). **Hover** (the design main
  approved): a control asks for the pointer entering and leaving it, nothing per motion —
  `World::on_hover(n, f)` / `Handlers::hover`, published as `hit_flags::HOVER`; the Stage sends
  `UiEvent::Hover` when the `HOVER` region under the pointer changes (main's one-off: the wire and
  shell's `stage/input.rs`, on the hit test it already makes for the cursor, so a frame with no
  such region costs nothing new). A leave for a control rebuilt since is dropped, as a press is
  (C12.3). The stage double routes it (`StageDouble::hover`). **Presentational items:**
  `World::set_presentational(item, on)` leaves an item out of the accessibility tree — a backdrop
  drawn under another element that says it all. **Gap filled:** the tree's root named only the
  items there when a client attached; an item made later (an element made on demand, a card
  spawned) was sent but named by nothing, so a screen reader never reached it. The root is sent
  again whenever items come or go (`World::items_gen`), with a new item's subtree. Tests
  `protocol` `a_hover_handler_hears_the_pointer_enter_and_leave_its_control`,
  `items_made_after_attaching_join_the_tree_and_a_presentational_one_stays_out`; stage
  `elements_null` `a_hover_region_tells_content_when_the_pointer_enters_and_leaves_and_nothing_between`.
- **C-120 — Edge scrolling of a scroll group** (OV33–OV34, queue item 3). `World::edge_scroll(group,
  n, depth, speed)` scrolls a group by itself toward an edge while a drag's pointer is in a band at
  the top or bottom of member `n`'s viewport (`scroll::edge_depth`: 10 % of its height, at most
  32 px, linear from 0 at the band's inner edge to 1 at the edge); `speed` is in viewport heights
  per second (OV34's setting, 100 % by default). **Reading:** the offset is Content's (C-113), so
  Content steps it on its own timer (C-109) about once a display period while it scrolls, each
  step by the time since the last, at most 0.1 s — the same speed at any frame rate, no jump after
  a stall — and it stops where the group can go no further or when the pointer leaves the band.
  Nothing runs otherwise. **Gap:** what drives it is the pointer of a drag over Overview, the
  Stage's (OV26–OV32, not built); `Workspace::overview_edge(w, item, y)` is the entry it calls.
  Test lince-workspace `overlays` `ov_a_drag_near_the_lists_edge_scrolls_both_lists_by_themselves`.

- **C-121 — A create-only file grant, for the picker's name field** (queue item 5; main approved
  the shape and gave a one-off for the wire's `files`, the engine's `file_grants` and three match
  arms in the Program's `grants.rs`). `FileMode::Create` (wire) / `Mode::Create` (engine): the
  picker, asked with `mode = Create`, returns the folder shown and a typed name as one path; the
  Program mints a grant for `folder/name` only if nothing is there (not even a link) and the name
  is one of its own (not empty, `.` or `..`; checked on the path's bytes before any tidying). A
  `Fetch` before the first save answers "The file was not found"; the first `SaveFile` (with no
  `expect`) creates the file exclusively (`O_CREAT | O_EXCL`: a file or a link that appeared at
  the name meanwhile is refused and left untouched, a link never followed), writes and flushes
  it; the grant is then read-write for that one file. **Gap filled (main's case):** the Program
  keeps grants across restarts by the mode they were minted with; a kept "create" record whose
  file now exists must not be refused at the next start, so the engine tells whoever listens
  when a create-only grant made its file (`FileGrants::set_on_created`) — the Program's grants
  thread is to keep that record read-write (told to the Program); `restore` takes "create" only
  while the name is still free and "read-write" once the file is there. No path ever reaches
  Content. Tests in `engine` `file_grants::tests`: `a_create_grant_makes_its_one_file_by_its_first_save`,
  `the_exclusive_create_fails_if_the_file_appeared_meanwhile`,
  `a_create_grant_makes_nothing_but_its_one_name`, `kept_create_grants_restore_across_a_restart`.

## Round 10

- **C-122 — Runs: long work the user can Stop, with data at its end** (queue item 1, agreed with
  Life; `02b` §5.1 `Run`/`Cancel` and lane 3's `Progress`; `02f` §15 "Background work"; `05ag`
  §A–§C; `01` line 309: anything the interface offers to Stop must stop quickly). Karma's previews
  and simulation, Trust's analyses and remote queries, instinct's import and a hover's reading
  needed three things the bus did not have: data in an answer, progress on the way, and a Stop.
  **Reading:** a *run* is a request whose answer is data, which the user can stop:
  `World::run(owner, record, spec)` sends `Request::Run` (the component's typed request as text, like
  an action) with an id from the mutations' counter; `World::run_state(id)` is tracked per run (a
  signal of its own, made on first read, so a run's progress re-runs only its readers);
  `RunState::{Running(Progress), Stopping(Progress), Done(Option<Reply>), Failed, Stopped(Option<Reply>)}`.
  `World::stop` flips the state to `Stopping` in the same turn — the acknowledgement the user sees
  — and sends `Request::Stop` once; the end follows (`Receipt::Stopped`, with what the work had when
  it keeps a partial result, or `Done` if it finished first; a second end is dropped).
  `World::forget_run` replaces an older request with a newer one: stopped if under way, its state
  gone, and its late answer dropped by its id in one lookup. `World::on_run_end` runs once with the
  end. **Progress** (`Body::Progress`) is latest-only: `{done, total (0 unknown), note, partial}`;
  a turn applies whatever came and the readers run once, and the Program sends at most one a display
  period per run. **Replies are typed, not rows** (the choice the brief left open): a `Reply` wraps
  an `Arc<dyn Any + Send + Sync>` whose type the component crate defines and the Program's adapter makes;
  the component reads it with `Reply::get::<T>()`. Result rows were the alternative; they would put
  things that are not Records (a timeline, an analysis, a report) in the Record store under field
  ids from the components' small ranges, and windowing buys nothing for a one-shot answer in process —
  a component shows a long reply in a virtual list over the reply's own vector. **Lifetime:** a run
  belongs to the item that started it: it outlives a release and a rebuild (readable by its id
  from the item's kept state), and goes when the item is removed, stopped first if under way; an
  unowned run's end is kept 64 turns. Forgotten runs' signals are disposed at the next turn's start,
  so a notification made inside a running computation still reaches their readers. **Actions with
  data:** `ReceiptState::Accepted` gains `reply`; the Program answers an action with data through
  `Receipt::Done` (no change to `MutationOk`, so no literal of the adapter changes). Nothing costs
  anything at rest. **The adapter's side** (the Program's, told): a run is spawned as its own task,
  never awaited in the request loop (a `Stop` must not queue behind it), with a stop flag checked at
  most about 10 ms of work apart and `Receipt::Stopped` sent at once. Tests: `runs::tests` (3:
  progress and Stop, forgetting and owners, an action's data), `tests/runs.rs`
  `stop_shows_in_the_turn_it_is_pressed_and_the_run_outlives_a_rebuild`.

- **C-123 — A list's rows come over steps within a budget; a list grows in one pass** (queue
  item 2; `05ai` §6: "the blocks near the top, in steps of at most 0.5 ms"; `05n` §4: a typed
  character waits for at most one Content step of 0.5 ms). Records measured a 2,000-block body's
  open at about 1.15 ms of Content time in one step. Content's own scenario (`load markdown_open`:
  the blocks landing in a 480 px list) found two things. **A list grown at once cost O(n²):**
  `set_list_count` and `list_splice` inserted rows into the sum tree one at a time, each insert
  rebuilding the sums — 2.5 ms for 2,000 rows landing in a list that had none; `SumTree::splice`
  does it in one pass (and `markdown_list` no longer estimates the blocks it was made with a second
  time). **All rows of the wanted range were built in one turn:** about 35 block rows (the 480 px
  view and one view of overscan), each built, shaped, broken and encoded, 0.5–1.0 ms. **Reading:**
  a step (a turn with the input before it) builds list rows only while it stays within
  `list::STEP_NS` (350 µs, a margin under 0.5 ms for what the turn does besides): the rows in view
  first, top down, then the overscan nearest the view; each row is laid out as it is built
  (`layout::layout_subtree`), so the step's own clock counts its shaping (a cold word cache's
  share), and what encoding will cost is estimated per row from the steps before (`World::
  row_post_ns`, an average, at least 8 µs: a cold row's glyph definitions cost about 19 µs, a warm
  row about 5). What the budget leaves is owed (`ListState::owed`); owed rows are deferred work —
  the loop keeps stepping while no input waits, each step publishing what it built — and a list
  whose item is not laid out owes nothing. A step always builds one row, so a list always comes
  forward. The painted range is the rows built without a gap around the first in view. Deferred
  units (item builds) no longer report owed rows as more units, so the real loop's gathering of
  units does not spin on them. **Measured** (the stage double, fast profile, not under the lock — a
  loaded machine; the figures under the lock are in the HANDOFF): before, 3.0–4.7 ms in one step
  (the O(n²) growth), then 0.5–1.0 ms in one step with the list made when the blocks arrive; after,
  warm 240–340 µs per step in 2–3 steps, cold 180–300 µs per step after a first step of 425–640 µs
  (the first cold step's encoding is estimated, not yet measured). **Under the lock** (22:27, quiet,
  fast profile, after C-128's warmed glyphs; nine runs): cold, the longest step 291 µs [277–393] in
  3–4 steps; warm 211 µs [154–250] in 2 steps — every step under 0.4 ms. **Not done:** a cache of cuts
  shared by two views of one body (RE-16's second cut, a worker's 0.95 ms; low value now that the
  cut is off the thread). Test `protocol`
  `a_long_lists_rows_come_in_steps_those_in_view_first`; the stage double records each step's time
  (`StageDouble::steps`).

- **C-124 — A subscription issued again can keep its rows until the new answer** (main's item
  from Life's LF-11: the Time Castle's window slides by re-issuing its query about every five
  minutes, and the store emptied a re-issued subscription until its new snapshot, so the face would
  flash empty; Life kept its entries itself). **Reading:** `World::keep_rows_on_reissue(sub)` (for
  the subscription's life, across re-issues; it may be set before opening): issued again, the
  subscription keeps its keys, Records, total, groups and revision — so a change of the previous
  answer still in flight applies to what is shown, instead of asking for a resynchronisation — and
  `SubState::reissued` says a newer answer is on its way (its readers are told once, so a component may
  show "Updating…"); the new snapshot replaces the rows whole, with the one `Splice` a host applies.
  **An option, not the default:** something relies on the emptying — Records' "Refresh Record"
  shows "Loading Record…" until the answer — so the default stays. Test `store::tests`
  `a_reissued_subscription_keeps_its_rows_until_the_new_answer_when_asked`.

- **C-125 — Every field undoes and redoes its own text** (queue item 3, agreed with Records'
  RV56; `01`: undo is per feature, a focused field's own first). Local fields had no undo at all
  (Ctrl+Z did nothing and kept the chord), there was no redo, and a session's undo recorded the
  undo itself as a new edit, so Ctrl+Z twice toggled between two texts. **Reading:** one history
  type for both, `text::undo::TextUndo`: each step is the edit as made (at, removed, inserted); an
  undo applies its inverse and a redo applies it again, moving the step between the two stacks and
  recording nothing; a new edit clears what could be redone; 256 steps (RV56). A run of typing, or of
  Backspace or Delete, is one step while each edit continues the last within a second; typing a
  letter after a space, a line break, a jump or any other edit starts a new one (the wall clock, not
  the turn's, so a pause ends a run). A field on a text session uses the session's history (shared
  by every field on it); another replica's operation moves the steps after it, and drops one it
  overlaps with all older ones. A local field keeps its own in `FieldState`. Ctrl+Z undoes, and
  Ctrl+Shift+Z or Ctrl+Y redo (`Edit::Redo`; Caps Lock's capital without Shift is still an undo); the
  field keeps the chord either way, so it never reaches the scene's undo (shell's DS-84). An undo or
  a redo is an ordinary text change of the field, so a component that saves as the field changes saves it.
  `World::hold_field_history(field, held)` stops undo and redo while a change of the field waits
  (RV56: "nothing while that field's change waits"). `World::set_field_text` (a component following the
  Record, or resetting after a refusal) starts a local field's history again — except a reset to
  exactly the text the field showed before its newest undo or redo: that step was refused, and goes
  back where it was (RV56: "a refused undo keeps its step"). Edits a drag moved out of a field are
  steps too. Tests: `text::undo::tests` (3), protocol
  `a_local_field_undoes_and_redoes_its_own_text`, `a_session_field_undoes_step_by_step_and_redoes`.

- **C-126 — A body is cut again only around an edit** (queue item 3's second half, agreed with
  Records; `05ai` §3: typing in a paragraph re-cuts that paragraph, Enter makes two blocks with
  their neighbours untouched; Records' RE-16 cut the whole body again on a worker at every edit,
  about 0.95 ms of its CPU for 2,000 blocks). **Reading:** `markdown::recut(old_src, &old, new_src)`
  finds the change (common prefix and suffix, compared 64 bytes at a time) and cuts again only a
  window: it begins at the last block at or before the change that starts at the top level right
  after a blank line (nothing is open there, and the text before it did not change), and ends at
  the first such block after the change — whose blank line is after the change too — that the
  window's cut gives back unchanged, at its old place moved by the edit (then the parser was at the
  top level there, and what follows is the same text: the old blocks, moved). Up to four ends are
  tried; past them, or with link reference definitions (they reach across the document), or near
  the block limit, the whole text is cut. Blocks outside the window keep their ids; a window block
  that did not change keeps its id too (matched at its old place); a changed one gets an id made
  from the edit, unique in the document. **Checked** against whole cuts over 400 random edits of a
  body with every kind of block (fences and tables opened and closed, lists, quotes, setext
  headings, lazy lines, blank lines added and removed): the same blocks every time, ids unique, and
  most edits windowed. **Measured** (`load markdown_document`, fast profile, not under the lock — a
  loaded machine): one block edited in a 2,000-block body (132 KB), the whole cut 2.3–6.6 ms, the
  re-cut around the edit 54–92 µs (the scans of the two texts and a new vector of 2,000 blocks; the
  window itself is a few µs). Records calls it inline for small edits, on its worker for large ones.
  Test `markdown::tests::a_recut_matches_a_whole_cut_and_keeps_the_ids_it_did_not_change`.

- **C-127 — Pasted pictures: a field takes types besides text, a control asks for a type**
  (queue item 4; Boards' T49 "Paste image", and Ctrl+V of a picture into a message). A paste was
  text only: `ShellRequest::Paste { item, seq }` named no type and the answer went into whatever
  field had the focus. **Reading:** a paste is asked for with the types the asker takes, in
  preference order, and answered to the asker, by the input that asked (`World::pastes`):
  `World::on_paste(field, mimes, f)` — Ctrl+V in that field asks for its types first, then text;
  data of one of its types goes to `f`, text into the field as before; `World::paste_as(control,
  mimes, f)` — a button asks for those types alone, and `f` runs with the type the clipboard gave and
  its bytes, or an empty type and no bytes when it offers none of them ("Clipboard unavailable.").
  A field's text goes into the field that asked, even if the focus moved meanwhile; an answer for a
  control rebuilt meanwhile is dropped (as a press is, C12.3); at most 16 unanswered pastes are kept.
  `world::{TEXT_MIMES, is_text_mime}`. Content decodes nothing: the bytes are the component's (Boards
  attaches the PNG as "pasted-image.png", checking its size itself). **Gap found** (told to main and
  shell): nothing on the Stage side handles `ShellRequest::Paste`, `SetSelection` or the
  Compositor's `Event::SelectionRequested` — copy and paste between native fields and programs did
  nothing in lince-interface, text included; shell takes the glue first in its queue. **The wire change
  asked of shell:** `ShellRequest::Paste { item, seq, mimes }` (the types in preference order, empty:
  text), the Stage reading the first one offered through a pipe on a worker, capped, answering
  `UiEvent::Paste` with the type it chose, or an empty type when none. Meanwhile Content keeps each
  paste's types itself (`World::paste_mimes(seq)`), which the stage double reads to answer from its
  clipboard (`StageDouble::clipboard`). Test `protocol`
  `a_field_takes_a_pasted_picture_and_a_button_asks_for_one`.

- **C-128 — A streamed reply's growing block is updated in place, in a chunk of its own; a built
  list row's glyphs are defined within its step** (queue item 5, agreed with Boards; `05aa`: each
  update re-parses the open block, shapes the last word, re-breaks the last line and re-encodes
  one chunk, 20–50 µs; Boards measured 131 µs, its growing block getting a new id at every word, so
  its rows were made again and the whole message row's 229 primitives encoded). **Reading:**
  `World::md_block_update(row, was, now, look) -> bool` shows `now` in the rows `md_block` made
  for `was` when only the text and inline styles changed (the same kind — a paragraph, a heading of
  the same level, an item of the same number and task state, raw HTML — and nesting): the label
  takes the new text, colour spans, faces and name, a task's checkbox its new name; anything else
  answers false, to be made again. `World::md_block_owned` makes the block's row a chunk owner, so
  an update re-encodes that block alone. With `markdown::recut` (C-126) for the cut, an update costs
  (`load stream_reply`, a paragraph growing by a word 200 times to about 1,000 characters, fast
  profile, unlocked and loaded): in place a median of 61–67 µs — the cut and the update 13 µs, the
  label's layout 30 µs, its encoding 22 µs, 0 nodes made, 472 primitives a chunk — against 47–84 µs
  made again (2 nodes, 559 primitives). **What is left** of `05aa`'s figure is the label's whole
  layout and its whole chunk for a long paragraph: a layout that resumes at the last line when a
  text only grew (Boards' first ask) would take the layout from about 30 to about 5 µs; it is the
  next step (not built). **C-123's cold first step:** a built row's glyphs are now defined in the
  glyph table, and its font instances made, as part of building it (`list::warm_glyphs`), so the
  step's clock sees a cold row's cost and its encoding costs what a warm one does: the cold first
  step went from 425–640 µs to 320–390 µs (unlocked). Test `markdown`
  `a_growing_block_is_updated_in_place_in_a_chunk_of_its_own`.

- **C-129 — Each input event's dependents run before the next event** (Life's observation, LF-23:
  keys sent at once). Content took every input event of a turn before the turn's flush (`02a`
  §1.2's order: every waiting input event, then dependents), so a key could not see what the key
  before it made through an effect: an Enter that opens a cell's editor by an effect, then a typed
  character, found no field; a character typed just before Enter on "Run" was not yet in the draft
  the handler read. Components worked around it with `w.flush()` in their handlers. **Reading:** after an
  input event (a key, an input method's event, a pointer event, a paste, an assistive action),
  `Content::handle` flushes before the next is handled — the order of the user's input is the
  order of its effects. A flush with nothing marked costs nothing, and the turn's own flush follows
  as before; layout and encoding still run once per turn. Components no longer need their own flushes
  (they do no harm). Test `protocol` `a_key_sees_what_the_key_before_it_opened`.

- **C-130 — The test protocol builds no text runs unless a test asks** (Boards' measurement:
  opening its notifications panel cost 790–971 µs against 218–260 µs on 24 November, with less
  work). The stage double's `attach()` — which every component test and measurement uses to find
  controls by name — attached the accessibility tree as a screen reader does, and since C-117 that
  lays out every changed label again with Parley for its text runs (about 12 µs each; the panel's
  46 text layouts are the difference). A program without a screen reader attached pays none of it
  (`02f` X2), so the measurements were charged for work production does not do. **Reading:**
  `Access::runs` — a client gets texts' runs; the test protocol (`StageDouble::attach`, the name
  index) does not, and `StageDouble::attach_reader` attaches it as a screen reader is, runs and all
  (the C-110 and C-117 tests, `load access_text`). With a screen reader attached the cost stays
  until a label's layout is kept for its runs (C-117's follow-up). Tests unchanged in substance.

## Round 11

- **C-131 — A field's text is paragraphs, each laid out on its own; a multi-line field shows each
  as a row** (main's first item of round 11, from Records' measurement: a key typed in a long
  description cost time linear in the text — 1.55 ms a key at 6 KB, 17.2 ms at 58 KB, about 0.3 µs
  a byte; `05b` §5, `02c` §7.2 "Caret, selection, IME"). Every field was Parley's `PlainEditor`
  over the whole text: an edit laid the whole buffer out again (shaping included), the committed
  text was copied and compared whole to find the splice, and the field's one chunk — every glyph
  of the text — was encoded again. **Reading:** a field's text is a sequence of paragraphs, one
  per hard line (`text::area::Area`); it is the one engine of every field (a single-line field is
  one paragraph), and `PlainEditor` is gone from the crate's code.
  - **The text** is one string changed in place by each edit (`String::replace_range`: the tail
    moves, nothing is copied whole), with the paragraphs as byte ranges of it; the input method's
    preedit is never part of it, so the committed text and an edit's splice are exact without
    comparing two texts.
  - **Layout** is per paragraph, with Parley, and lazy: an edit lays out the paragraph it is in; a
    paragraph nobody asks for holds only a height, estimated from its length (half an em a Latin
    character) until it was laid out once at the width. A paragraph is laid out *with the line
    break that ends it*, so a caret before the break, a selection through it and the word rules at
    a paragraph's two ends are Parley's own; the empty line Parley lays after that break is left
    out of the paragraph's height, and a place there is the next paragraph's start.
  - **The caret and the selection** are places (paragraph, byte, the side they lean to). Inside a
    paragraph every move is Parley's cursor rule on that paragraph's layout — clusters, words,
    visual lines, bidirectional text, the preedit — and across paragraphs: a cluster step at a
    paragraph's end goes to the next one's start (and back); a line move from a paragraph's last
    line goes to the next one's first at the same x, kept through a run of moves; a word move and
    Ctrl+Backspace go on through the break as Parley's walk does in one layout (to the left past
    leading spaces to the break above; to the right to the start of the paragraph below). The
    affinities after each kind of edit are Parley's (after a Backspace the caret leans forward,
    after an insertion back, a forward Delete keeps it and the x of a run of line moves).
  - **Rows** (`field_rows`, multi-line fields): each paragraph the field shows is a chunk owner
    under the field's node (`NodeKind::Para`), so a key draws its paragraph again and nothing
    else, and the paragraphs below one that gained a line are moved by their transforms. The
    field's own chunk holds its box and the selection, under the rows; the caret is one more
    owner above them, so a caret that moves is a new transform and no drawing. Only the
    paragraphs near what can be seen of the field have rows: the part of the field inside the
    boxes that clip it and the scroll containers that hold it, at the offsets the Stage reports
    (`UiEvent::Scroll`, now kept for plain scroll nodes too: `World::scroll_offsets`), with a
    margin of one such window on each side (at most 2,000 px). Rows that come in are built within
    the step's budget, those in view first (C-123's rule: `World::fields_owe`). A height that
    changes above what a scroll container shows — an estimate becoming a measurement — is
    reported to it (`ScrollAdjust` for a plain scroll node: `World::scroll_adjusts`), so what is
    read does not move. The field keeps its meaning for the components: its node is as tall as its text
    and scrolls in whatever holds it; no component changes. A single-line field has no rows: its one
    paragraph is drawn by the field's own chunk, as before.
  - **The caret is brought into view** when input moves it (a key, the input method, a press) or
    the keyboard brings the focus (`World::scroll_into_view` of the caret's node); select all
    leaves the view where it is. Before, a caret typed past a scroll container's edge stayed out
    of sight (a gap).
  - **Undo** (C-125) is unchanged: it works on splices, and the field reports each edit's splice
    exactly. **The input method** composes inside a paragraph; its preedit is drawn underlined in
    that paragraph's row; what surrounds the caret is given whole for a text of at most 4,000
    bytes and as a window around the caret for a longer one (`Field::surrounding`; the Stage does
    not read it yet). **Assistive technology** gets the text runs of the paragraphs that have
    rows, each with its break, the caret and the selection among them; a key sends its
    paragraph's runs again and names the others (`Area::access_runs`); the run Parley makes for
    the empty line after a break is left out, except the one that is the text's last, empty line.
    A multi-line field's node is a `MultilineTextInput` and carries no copy of the whole text (its
    runs are its text); the test protocol's `Access::values` still holds every field's text.
  **Why paragraphs with Parley, and not the code view's line model or the label's word path:**
  the code view's lines are monospace cells with no wrapping — a field's text is proportional,
  wrapped, in any script, with an input method composing in it; Parley already answers every
  question about a caret in such a paragraph, and a paragraph is the unit it lays out
  independently (line breaking and shaping never cross a hard break), so a paragraph laid out
  alone is a slice of the whole text's layout. The word path (cached words, about ten times faster
  per byte) would need its own cluster, caret and selection rules and still fall back to Parley
  for other scripts and for a preedit: two engines to keep exact. **Exactness** is tested against
  the old engine, kept for tests only (`text::whole::Whole`: `PlainEditor` over the whole text with
  the field's former key mapping): `text::area::tests::paragraphs_agree_with_one_layout_of_the_whole_text`
  drives both with the same random keys (typing, Enter, Backspace and Delete with and without
  Ctrl, arrows with Shift and Ctrl, Home and End, select all, cut), presses (one, two and three,
  with Shift), input-method events, pastes, outside splices, replaced texts and width changes —
  three widths of a multi-line field and a single-line field — and compares after every one the
  text, the caret and the anchor, the caret's rectangle, every selection and preedit rectangle
  and every glyph (four seeds in the suite, `LINCE_AREA_SEEDS` for more; 400 seeds — 840,000
  inputs — ran once on the multi-line widths, 60 with the single-line field). **Deviations from
  one layout of the whole text, deliberate:** (1) a paragraph's lines stand on whole pixels from
  its own top, so a line can sit one pixel from where the whole layout put it, and a multi-line
  field's height is a whole number of pixels; (2) a paragraph's scripts are resolved on its own:
  punctuation at a paragraph's start no longer takes the script of the paragraph above (Parley's
  itemization let it through the break, which split a shaping run there); (3) a paragraph's base
  direction is its own; (4) a key that deletes while the input method composes ends the
  composition first (Parley edited the preedit as if it were text; an input method keeps the keys
  while it composes); (5) an edit that puts back what it took is no change of text and no step of
  the history — as before, where comparing the two texts found nothing; a splice names the bytes
  it changed, where the comparison could name an equal neighbour (two line breaks in a row).
  **Figures** (fast profile, the stage double, **not under the lock** — a first look on the
  night of 27 November while another build ran; the owner's order of 28 November ended measuring
  before the locked run): Records' cases, one binary with the old engine and the new one — a key
  in a 6 KB body 1,870 µs → 22 µs, in a 58 KB body 21,350 µs → 47 µs (the key's handling 15 µs,
  layout 1 µs, encoding and publication 30 µs, of which about 20 µs were two copies of the text
  for the test protocol, since removed); `load field_long` at 58 KB: a key 45–80 µs, an arrow key
  17 µs, Enter about 120 µs, the Backspace that joins about 200 µs, opening about 1.1 ms in four
  or five steps (the longest about 0.5–0.6 ms), a 58 KB paste about 1.1 ms (the longest step
  about 0.6 ms), select all then a key about 85 µs. **What stays linear in the text:** the text
  session's own copy moved in place and the cell's overlay value made again (`Arc<str>`, one copy
  per edit, a few µs at 58 KB). **What stays linear in a paragraph:** Parley lays a paragraph out
  whole; a key in a 500-byte paragraph cost about 320 µs in that first look (about 0.6 µs a byte
  with its drawing), so one paragraph of 1 KB or more is over the 0.5 ms step — the word path as
  the layout of plain paragraphs, or a layout that resumes at the edited line, is the follow-up.

## Not built in this round

Static template layout (C-11); Markdown blocks; the Summary chunk's colours from rules; release of a session's
editors on demand loss beyond the 2 s grace; the AccessKit adapter thread (the Program runs it
through `BusEnds::access`); the summary chunk's look; nearest-first building of deferred items.
