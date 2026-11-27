# Decisions taken while building `lince-tools-records`

The Record tools on the content core: the full Record view with its extensions, Record creation,
the relation and Protein castles, the description editor, the source view, information,
inspection and the influence report. What each tool can do comes from today's product (its parity
list, `PARITY.md`); how it does it comes from the design (`04-tuned-architecture.md`, `05ai`,
`05ah`, `05r`, `05k`, `05e`, `05f`, `05y`, `05z`, `05u`) and the guide `crates/components/PORTING.md`.
Every place where the code departs from the design, fills a gap the design leaves, or chooses
between readings is listed here. **gap**: the design does not cover it; **deviation**: done
differently; **interim**: stands in until another workstream delivers; **reading**: a choice
between possible readings.

## Method

- **RE-1 — Parity first, from the product; behaviour from the design** (the owner's clean-room
  rule, `07-workstreams.md` §1). Each tool's capabilities were collected from
  `crates/interface/src/native/<tool>*`, its tests, its Laboratory rules, its labels in
  `crates/i18n` and the places that register, save or open it, into `PARITY.md`, as behaviour
  lines (`05ah` step 1). The old modules were read for *what* only; nothing of their structure,
  state handling or update loops is carried over. A line where the design has a better answer is
  marked "changed" with the design's default.
- **RE-2 — Line prefixes**: RV the full Record view, RX Record extensions, RC Record creation and
  search, RL the relation Castle, PC the Protein Castle, DE the description, SV the source view,
  IF information, IN inspection, IR the influence report. Tests name the lines they check.

## Scope

- **RE-3 — Message content is Boards'** (`main`, 27 November; `07-workstreams.md` §2 updated):
  the composer, the display of a message's parts and attachments live in threads, so
  `native/message_content*` has no parity list here.
- **RE-4 — Parts built by another crate are hosted through an extension the Program installs**
  (`main`, 27 November). The assertion editor is Boards' (`assertions::editor`, with a draft mode
  whose handle the host reads). The full Record view and the creation form host it through a
  builder the Program installs with `World::set_ext`, so this crate never depends on
  `lince-tools-boards` (`05x`: a tool depends on `lince-content`, and on `lince-components` only
  for the card bodies it reuses). The same pattern holds for any part of another crate.
- **RE-5 — The canvas title cards of `native/record_view.rs` are not carried over** (reading, as
  Boards' B-08). They would give every local Record a 232 × 176 card in the first workspace, but
  their plugin has not been registered since commit 66cf3507 (17 September 2026): no product path
  shows them, only their six Laboratory cases run them. `PARITY.md` describes them in a paragraph
  without numbered lines. Saved "Record placements" of older workspaces are the Program's to read
  and drop.

## The full Record view (RV) and the description (DE)

- **RE-6 — The Record view's parts of other tool crates** (RE-4 made concrete, agreed with Life and
  `main`, 27 November). `host::Hosted` holds four optional builders the Program fills: Boards'
  assertion editor (RV38) and threads (RV47), Life's work timer (RV46) and work-log editor (RV44–RV45,
  Life's: the same capability as its Stopwatch intervals, on the same `Mutation::WorkLog`). A part
  that is not installed is not shown; without Boards' editor the assertions read as one line
  ("#needs → Dairy"). The work fields are Life's names (`estimate_min`, `spent_seconds`,
  `running_since`, `work_logs`, ids 80–99); the Records' own fields are 63–79 (`assignees`).
- **RE-7 — Task items tick** (reading: the design over today's product). DE25 says today's task
  items are plain "[ ]" text; `05ai` §2–§3 designs them as check boxes bound to one text operation on
  the body, and the design is the authority (`07` §1). An editable description ticks them through
  the body's text session (`content::markdown::toggle_task`); a read-only one shows the state only.
- **RE-8 — Filled properties in two columns, not wrapping rows** (deviation; gap in Content). The
  content core's layout has rows, columns, grids and free placement, no wrapping rows. RV21's
  "side by side, wrapping" becomes a two-column grid for assignees, start, due and estimate (start
  and due side by side, RV37), with the work parts (RV44–RV46) full width below.
- **RE-9 — The card is kept, hidden, while its Record is unavailable** (reading of RV13: "all of it,
  drafts included, returns with the Record"). The card's rows are built at the first answer that
  holds the Record, in a scope of their own under the item's (not owned by the effect that notices
  availability), and only hidden — height 0 and clipped, the keyboard taken away — while the
  query answers without the Record, is closed or not yet answered again; one-line properties keep
  their unsent text. "Invalid Record rows" keeps the card shown, as RV15 says.
- **RE-10 — One-line properties save as they change, one change per field at a time** (RV49,
  RV52 changed, `05f` §8). Slug, quantity, estimate, start and due are local fields: a text that
  changes the Record is sent at once as a field write (an overlay shows it everywhere in the same
  turn); while it waits, newer text is held and follows the receipt; a refusal brings the Record's
  value back into the field with the reason beside it (a polite live label), kept until the user
  types again; a refused value is never sent again by itself. A field follows the Record only
  while it holds no unsent text and no change waits (RV55). Validation before sending: RV34
  (trimmed slug, empty removes it), RV36 ("Estimate must be a number", "Estimate must be finite",
  integral values as `Int`, others as `Float`, empty clears), RV37 (a `YYYY-MM-DD` date as a day,
  anything else as text for the backend to read). **Gap:** Ctrl+Z (RV56) undoes only fields bound to
  a text session in Content today; local fields have no undo stack yet (asked of Content).
- **RE-11 — Dates are days** (interim, the backend boundary). The adapter turns `start_date` and
  `due_date` into day counts (`Value::Date`), so a time of day is not shown; a typed timestamp still
  reaches the backend as text. Shown as `YYYY-MM-DD`.
- **RE-12 — The title-only controls follow hover and focus events** (RV25 changed). Hover is
  region-based on the core — only the topmost region under the pointer hears it — so the card's
  surface, its title and the toolbar's buttons all carry the same hover handler; the controls
  show while one of them is hovered or the keyboard is in the item, and nothing is re-checked per
  update.
- **RE-13 — "Record clicked" (RV64) is not built** (deferred). A click handler over the whole card
  would take presses meant for the canvas (moving the card, starting a selection), and nothing in
  the product hears the event; it comes with a listener that needs it.
- **RE-14 — A short body is a keyed column, a long one a virtual list** (DE20 changed, `05e` §11).
  Up to 64 blocks the rendered body is a column of block rows keyed by block id (an edit rebuilds
  only the blocks it changed; the column grows the card as the product's does); a longer body is a
  measured virtual list 480 px tall (the editor's height when larger), so only blocks near the view
  are laid out. The body is cut into blocks only while the rendered body shows (DE14), on a worker
  above 4 KiB.
