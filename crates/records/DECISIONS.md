# Decisions taken while building `lince-records`

The Record components on the content core: the full Record view with its extensions, Record creation,
the relation and Protein castles, the description editor, the source view, information,
inspection and the influence report. What each component can do comes from today's product (its parity
list, `PARITY.md`); how it does it comes from the design (`04-tuned-architecture.md`, `05ai`,
`05ah`, `05r`, `05k`, `05e`, `05f`, `05y`, `05z`, `05u`) and the guide `crates/components/PORTING.md`.
Every place where the code departs from the design, fills a gap the design leaves, or chooses
between readings is listed here. **gap**: the design does not cover it; **deviation**: done
differently; **interim**: stands in until another workstream delivers; **reading**: a choice
between possible readings.

## Method

- **RE-1 — Parity first, from the product; behaviour from the design** (the owner's clean-room
  rule, `07-workstreams.md` §1). Each component's capabilities were collected from
  `crates/interface/src/native/<component>*`, its tests, its Laboratory rules, its labels in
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
  `lince-boards` (`05x`: a component depends on `lince-content`, and on `lince-components` only
  for the card bodies it reuses). The same pattern holds for any part of another crate.
- **RE-5 — The canvas title cards of `native/record_view.rs` are not carried over** (reading, as
  Boards' B-08). They would give every local Record a 232 × 176 card in the first workspace, but
  their plugin has not been registered since commit 66cf3507 (17 September 2026): no product path
  shows them, only their six Laboratory cases run them. `PARITY.md` describes them in a paragraph
  without numbered lines. Saved "Record placements" of older workspaces are the Program's to read
  and drop.

## The full Record view (RV) and the description (DE)

- **RE-6 — The Record view's parts of other component crates** (RE-4 made concrete, agreed with Life and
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
- **RE-15 — The assignee picker** (RV39–RV43). A popup of the shared controls (`lince_controls::popup`,
  `main`'s answer of 27 November: shared controls are a direct dependency): 320 × 340, 4 px under its
  button and 8 px inside the output (the Stage's `place_popup`), closed by Escape, a press outside, its
  button again or another popup, the keyboard back on its button. The button is a combo box named
  "Assignees" whose value is the names ("Assignees ▾" while nobody is). People are a windowed query
  (`RecordQuery::People`, at most 100 rows) owned by the popup's item, re-issued as the filter changes
  (RV41 changed). A press or Enter (the first person) sends `RecordAction::Assign { record, person, on }`;
  the row shows the new state at once from a pending map kept until the Record's `assignees` shows it or
  the change is refused (the row then goes back and the reason shows under the list); one change per
  person at a time. While the picker is open the property keeps its place, so unassigning the last
  person does not close it under the user. **Contract:** the adapter adds each person's Record id to the
  `assignees` rows (`[{"id", "head", ..}]`), since Content keys people by id. **Known:** a re-issued
  people query shows "Loading people…" until its first answer (the result restarts from nothing);
  keeping the older answer until the newer arrives needs two alternating subscriptions — later.
- **RE-16 — How the long body's figures are read.** Under the stage double a job runs inline, so a
  measured open of a 2,000-block body includes its cut into blocks, which runs on a worker in the
  program; the example times the cut alone so Content's own part can be read (open minus cut). Each
  view cuts its own copy; a per-Record cache of blocks shared by views would save the second cut
  (later). An edit re-cuts the whole body on a worker (one job at a time, the newest text wins), and
  only the blocks whose ids changed get new rows; an incremental cut of the edited block (`05ai` §3) is
  Content's to offer (asked).

## Record extensions (RX)

- **RE-17 — One row per pair of Record and schema; applying is a write of its values cell** (gap: the
  design names no shape for extensions). `RecordQuery::Extensions { record }` answers one row per schema
  the Record may use, each with an id of its own for the pair (the adapter interns a synthetic key), so
  two editors on different Records never share a store cell. A row carries `name`, the schema's
  definition as JSON in `schema` and the Record's values as JSON in `schema_values` (two fields of the
  Records' range, 63–79). Applying, undoing and hiding are writes of `schema_values`
  (`{"fields": {..}, "remove": bool}`, the whole draft over the Record's values): shown at once through
  the store's overlay, the panel usable meanwhile, a refusal bringing the earlier values back with its
  reason while the draft stays (RX46, RX50, RX52 changed); the adapter maps the write to the backend's
  `RecordExtensions::Apply` with the revisions it read. The draft, the chosen schema (saved, RX73) and
  the last change for undo live apart from the rows. Lists (schemas, a field's choices) filter as they
  are typed, one continuous virtual list each (RX23, RX25, RX36 changed); a checkbox carries its role and
  state (RX34 changed); choice menus are popups of the shared controls.
- **RE-18 — Not built in this round** (the editor's core first): schema editing (RX55–RX65), the
  Record and concept picker (RX66–RX68), "Record reference" and "Browse Records" (RX20–RX21), the
  Dropdown Sand (RX69) and extension columns (RX70–RX72), "Retry same change" (RX9: with edits shown
  at once a refused change is retried by applying again).

## Hosted parts, saving and the adapter (round 2)

- **RE-19 — Hosted parts through the keys of `lince-component-hosts`** (RE-4 and RE-6 made concrete,
  the Program's P-74). Boards' assertion editor (`AssertionEditor`, editable in the full view, and
  `AssertionDraft` in the creation form), its date picker (`DatePicker`, a "▦" beside the captions
  of Start and Due, RV37), its threads (`Threads`, a key added under `main`'s one-off: the Program
  reuses a view's two subscriptions when the view is built again, so they resume rather than pile
  up) and Life's work timer and work-log editor (`WorkTimer`, `WorkLogs`, agreed with Life). A part
  the Program did not install is not shown; `host::Hosted` is gone.
- **RE-20 — A Record is saved by its uid beside its id** (`crates/interface/src/records.rs`, b0602326).
  An id is the backend's row key of a uid: the same in every run, but the adapter turns it back into
  the uid only once a result of this run named that Record. A view, an editor or a castle restored
  from the saved scene interns its saved uid when it is declared, so its query finds its Record
  from the first answer. Ids of schemas are compared only with ids the adapter makes from uids, so
  they need no uid of their own.
- **RE-21 — The adapter** (`crates/interface/src/adapter/records.rs`, on the Program's computed
  plug-ins, P-73). `record {id}` goes through the ordinary watched path (a Protein of `uid_eq` with
  the subscription's fields); people, extension schemas and the creation form's matches are computed
  results, recomputed on each data change (an unchanged result sends nothing). A Record this run has
  not seen answers with no rows (the view says it is unavailable) instead of closing. A write of a
  pair's `schema_values` becomes `RecordExtensions::Apply` with the revisions the editor read (the
  editor now sends the schema's, `schema_revision`), its values emptied when it hides the schema (the
  backend refuses values with a removal). `Assign` adds the assignment meaning's assertion through
  the edit journal, or retracts the one held; nothing is sent when the Record already is as asked.
  `Create` is one `CreateRecordDraft` with the form's identity, its assertions first, then one
  assignment per assignee (RC52). The `assignees` rows gain each person's Record id (one line in
  `rows::value`, `main`'s one-off). Presets name their concept, target and unit
  (`predicate_name`, `object_name`, `unit_name`, from the inspection's labels), and the editor shows
  the names.

## Record creation (RC)

- **RE-22 — The Record Castle is one item: the form, then the Record in place** (RC1, RC47, RC66;
  RC17, RC18 and RC75 changed). While it shows no Record it is "Find or create a Record"; opening a
  match or creating a Record makes the same item show that Record's full view (the form's rows go,
  its query ends, RC76). Its settings then name the Record, so it comes back as that view. Nothing of
  the form is saved (RC74); a castle saved without a Record comes back with an empty form (the
  product's came back stopped, showing nothing). "Cancel" removes it for good (`World::remove`,
  RC72).
- **RE-23 — The matches** (RC20–RC42, changed: one windowed query re-issued as the fields change).
  The conditions are each non-blank field's text, trimmed and lower-cased; a change that leaves them
  equal (spaces at the ends, letter case) issues nothing (RC36). They show in a popup of the shared
  controls under Title or Slug while either has the keyboard, which stays in the field; the list
  lies over the fields under it, as RC32 says, so Tab moves on. The highlight goes back to the first
  row on every new result, change of the conditions or move between Title and Slug. Escape hides the
  list and does nothing else (RC40, RC73); a press outside hides it the same way. **Not built:**
  conditions on assertions and on assignee and work-log rows (RC27–RC29: the contract carries field
  and text pairs only) and the "100 of N matches" line (RC34: the computed result stops at 100 rows
  without a total).
- **RE-24 — Creating** (RC49–RC67). The identity is an `r_` ULID made when the form opens (RC54:
  Content makes it, since every "Create" of one form must carry the same identity). Before sending:
  a field still composing (RC55) and an estimate that is not a number (RC56) refuse at once. The
  hosted draft editor's chips go through `take_json` (its syntax errors refuse, RC57) as
  `actions::DraftAssertion`s; a work-log row with only its end goes too, so the backend refuses it
  (RC60). While waiting: "Creating…", every field and the draft editor take no key but Tab, and
  "Create" and "Cancel" do nothing (RC62). A refusal shows the backend's text with every value kept
  (RC63); success shows the Record the receipt names (`World::receipt`) in place (RC66). **Gaps:**
  Area defaults (RC53: the Program knows the Areas at the castle's position, not this crate) and
  RC9's "Date / time" buttons (Boards' date picker writes a Record's field; a form has no Record yet:
  an unbound picker is asked of Boards). The Command variant (RC2, RC3, RC11, RC26, RC68–RC71) and a
  form over an existing castle (RC4, RC48) are not built.
- **RE-25 — The form's sizes are the Record components'** (reading): 15 px field text and 13 px captions
  instead of RC12's 22 and 14 px, one look across the Record view, the editor and the form; fields
  at least 32 px tall, the description at least 100 px (RC12).

## Round 3 (27 November): what Content delivered, used

- **RE-26 — Undo in the one-line properties and the assignees** (RV56). Slug, quantity, estimate,
  start and due use the field's own history (Content's C-125, 256 steps): an undone or redone text
  is a change like any other, so it is saved as it shows; `World::hold_field_history` holds both
  chords while a change of that field waits; a refusal puts the Record's value back with
  `set_field_text`, which Content reads as the refused step's reset, so the step is there to undo
  again. The assignees keep a history of their own (`assign::Picker`, 256 confirmed changes): with
  the keyboard on the "Assignees" button, Ctrl+Z takes the newest one back and Ctrl+Shift+Z or
  Ctrl+Y makes it again, each as a new `RecordAction::Assign`; nothing while a change waits; a
  refused one keeps its step, its reason under the button ("Assignment message"). With nothing to
  undo there the chord is not taken, and goes on to the scene's undo (`01`: undo is per feature).
  **Gap:** that history lives with the card's rows, so a card built again starts it empty.
  Assertions and work logs are Boards' and Life's parts (their own undo).
- **RE-27 — A body is cut again only around an edit** (DE75–DE77 changed; Content's C-126, closing
  RE-16's open item). `description::blocks` keeps the newest cut (its text and blocks) and calls
  `markdown::recut` with it: blocks outside the change keep their ids, so only changed blocks get
  new rows. The first cut of a body over 4 KiB, and a change of more than 4 KiB (`changed_bytes`:
  what lies between the two texts' common start and end), run on a worker; every other cut runs in
  the turn of the edit. One job at a time, the newest text wins; a cancelled job leaves the last
  cut that landed as the base of the next.
- **RE-28 — A query re-issued as the user types keeps its rows** (Content's C-124:
  `World::keep_rows_on_reissue`). The assignee picker's people (RE-15's known issue, closed) and the
  castle's matches stay shown until the answer to the newer text lands; "Loading people…" and
  "Loading Records…" show only before the first answer (RC23 changed). Enter or a press opens the
  match that is shown.
- **RE-29 — A press on the matches** (RC31, RC41). The Stage gives the keyboard to the item a press
  hits, so for a moment it is in the matches' popup. The matches stay under the field they were
  under while the keyboard is in their popup (the press finds its row), and an effect hands the
  keyboard back to that field. Found when Content's C-129 made the order of input events the order
  of their effects: the popup closed on the focus change, before the press reached its row.
- **RE-30 — Escape closes a popup from any of its rows** (RV43, RX38). Escape on a person's row
  (where a press leaves the keyboard) only took the focus away: `lince_controls::popup::
  escape_closes` wrapped the controls a popup held when it was built, and a list's rows are built
  as they come into view. Fixed at its source under `main`'s one-off (12c82bfd, Elements paused):
  `escape_closes` also puts one handler on the root of the popup's item, which hears the keys a
  focused control leaves. The Record components call it as before; the workaround this crate carried
  for one commit (3db2c1e4, `kit::escape_closes`) is gone.
- **RE-31 — What a Record's views keep is saved by every item showing it** (RV27, RV82).
  `record.title-only` and `record.properties-open` (true only) among the settings of a view's or a
  castle's placement (`crates/interface/src/records.rs`), read from `ViewStore::saved` and restored when
  the first item showing that Record is declared. The state is per Record, so two views of one
  Record save the same. A custom presentation, styles and room placements (the rest of RV82) are
  not built.
- **RE-32 — Scripts for the shared tree** (`scripts/commit.sh`, `scripts/snapshot.sh`).
  `commit.sh <message file> [--hunks <path>=<regex>]... -- <own paths>` commits through a private
  index and refuses if HEAD moved (07 §5); from a shared file it takes only the hunks whose changed
  lines match the regex (the Records' lines carry a `records` note), printed to be read. `DRY=1`
  writes the commit's files to a directory for `snapshot.sh <rev> --over <dir>`, which checks a
  commit's own tree from a clean snapshot in `target/next-records-snap` — `cargo check` only (07
  §4). Measured binaries are built in the shared tree's directory and `measure.sh` records the tree.

## Schema editing (RX55–RX65, round 3)

- **RE-33 — The schema form is a draft saved whole** (`src/schema.rs`; gap: the design names no
  shape for it). "New schema" and "Edit schema" open the form in the editor, in place of the list
  or the values (RX56); the keyboard goes to "Schema name". The draft (`schema::Draft`) is plain
  data changed in place; rows follow counters of what they show (`FormState`: the fields' list
  and names, the selected field, its type, its choices, the selected choice, its presets), so a
  typed name rebuilds nothing and selecting another field rebuilds that field's part only. The
  form's state is the editor's, apart from its rows and never saved (RX74); a form opened over
  another is built again. "Save schema" checks the draft as the backend does (RX62, RX64: names of
  1–160 characters without control characters, 1–64 fields, at most 512 choices and 16 presets, a
  preset's concept, the 512 KiB bound) and sends `RecordAction::SaveSchema { schema, revision,
  definition }`: the adapter makes `RecordExtensions` `Create` (no target) or `Save` (the schema's
  Record, checked against the revision read). One save at a time; a refusal shows the backend's
  reason and keeps the form and its draft; success closes the form with "Schema saved. Labels
  changed without changing selection IDs." and chooses the saved schema — a new one by the id its
  receipt names, which is the id the extension rows give it; "Loading schemas and fields…" until
  its row arrives. Identities: a new field or choice gets `field_` or `choice_` and a ULID
  (`kit::new_id`), as the product's did; renaming, moving and archiving keep them (RX65); nothing
  is removed, since the backend refuses a schema that loses an identity. A saved field shows no
  "Field type" (RX58), with the reason in place. **Changed** (RX59): the choices are one list that
  filters as "Find choice" is typed, no pages and no "Search".
- **RE-34 — A preset's parts are text; a part that is not retyped goes back as stored** (RX61,
  RX43). The `schema` cell carries each part's identity and, when the adapter knows it, its name.
  The form shows the name (`schema::Part`): saved untouched, the identity goes back; retyped, the
  text goes as typed and the backend resolves it (a concept by name or identity, a Record by
  identity or slug) or refuses ("Choose an existing assertion concept", …). A part without a name
  reads "Selected concept" or "Selected Record" when it is an identity, the reference as written
  otherwise (`ext::preset_of`; before, a part whose name was null showed nothing). A part filled by
  a picker (RE-35) is shown by the name it was listed under and saved as `{"id": n}`, which the
  adapter turns into the identity its interner holds for that id ("Choose an existing assertion
  concept", "The preset's object is unavailable", "Choose an existing unit concept" when it holds
  none); retyped, it is text again.
- **RE-35 — The picker is a popup with one windowed query** (`src/pick.rs`, RX66–RX68 changed).
  The product replaced the panel's content with the picker; here a button opens a popup of the
  shared controls, so the form it fills stays in view. "Find by name" takes the keyboard; the
  results are `RecordQuery::Pick` — Records whose title or slug contains the text, or concepts
  whose name contains it (the exact name first, then names that start with it) — re-issued as the
  text changes and kept until the newer answer lands, at most 100 ("Showing the first 100
  results. Type to narrow the list."; the product: 50, on "Search", with a 20 s timeout). A press
  on a result, or Enter for the first one, picks it: the picker closes, the keyboard goes back to
  its button and the host gets the Record or concept with the name it was listed under. Hosts:
  the editor's "Browse Records", and a preset's "Choose assertion concept", "Choose object Record"
  and "Choose unit concept".
- **RE-36 — The editor's Record can change** (RX20, RX21, RX7). `ExtState::record` is a signal:
  the extensions query is issued again for the Record opened, and the Record is saved with the
  editor (RX73). "Open Record" looks the typed reference up with `RecordQuery::Reference` (the
  adapter resolves an identity or a slug) on a subscription of the editor's own that ends with its
  answer: blank is no Record; over 200 bytes or holding a NUL is refused ("Choose a Record from the
  list or enter its reference"); no Record: "This Record is unavailable". "Browse Records" is the
  picker. Both refuse over a draft of values ("Apply or discard your draft before changing
  Records", "Save or discard your draft first") and over an edited schema form. The Record reads
  "Record: " and its title when Content knows it, else the name it was picked or found under, else
  "Selected Record". **Not built:** RX16 (a slug replaced by its id once read: the editor never
  holds a slug, only the Record found).

- **RE-39 — The Dropdown Sand is the editor with a scope** (RX69, RX27, RX2, RX6). One component, two
  kinds: `ExtensionsDef::scope` is `Editor` or `Dropdown { field }`, and the Program has a second
  kind for it (`records.dropdown`, in the store as "Dropdown Sand · Single or multiple choices").
  A Dropdown Sand is headed "Dropdown Sand"; its schema list offers, beside each schema's name, one
  button "<field> · <type>" per choice field that is not archived; with a schema and a field chosen
  it shows only that field's control, its preset preview and the apply buttons ("Field
  unavailable" when the schema no longer offers the field), and "Choose schema or field" returns
  to the list. The schema and the field are saved with it (RX73: `extensions.schema`,
  `extensions.field`). Everything else — the Record's row, drafts, applying, undoing, hiding, the
  schema form — is the editor's.

## The creation form, continued (round 3)

- **RE-37 — "100 of N matches shown"** (RC34). The adapter's result of a form's conditions holds
  every match, not the first hundred: the feed then sends every key and, for the form's window,
  the first hundred rows in full, so the line under the list can say how many matches there are.
  The list shows at most a hundred rows; Up, Down and Enter stay within them.
- **RE-38 — "Date / time" beside Start and Due** (RC9) is Boards' month popup through
  `lince_component_hosts::DateChoice` (its B-61, 94d1b520): a "▦" button beside each caption; the popup
  opens on the field's day and the day chosen is written into the field as `YYYY-MM-DD`, which
  narrows the matches like typed text. A time of day is typed (RE-11). Not shown when the Program
  did not install the key.

## The Protein Castle (PC, round 4: the port to completion, code only)

- **RE-40 — The draft is JSON in the component; the backend's admission stays the backend's** (gap). A component
  cannot depend on the query crates (`05x`), so `query.rs` holds the draft as the JSON the backend
  reads and ports the product's draft checks (PC36–PC37) on that JSON. The backend's own admission
  rules and its parser's errors (PC38) come back when the query is run or saved: until then such a
  draft reads "Draft · run to update results".
- **RE-41 — Results come from a run, not from a subscription** (reading of `05k`: "previews,
  cancellable"). A Protein's rows are any source's rows and an aggregate's groups: as result rows
  they would need a field id per property and would share cells between castles. The run
  (`runs::RecordsRun::Protein`, Content's C-122) reports the query with its meanings resolved, then
  each result that differs, whole and shared by reference; only the rows in view are formatted.
  Deviations: no window demand reaches the backend (the backend computes the whole result as it did);
  a live run is not one of the four previews (it would hold a turn while it waits for data); a
  result's change is a new result, and a row whose values did not change is not built again
  (PC42 changed, in the component instead of in the feed).
- **RE-42 — The form is built again by part, and the keyboard returns by path and name** (PC12
  changed). Four parts (name, slug and source; filters; sorting; the rest) each follow a signal of
  their own; a typed value changes the draft and no row. A press that changes the structure builds
  its part again and focuses the control at the same query path and name (a moved item's buttons
  at its new place). Finer than the product's whole form, coarser than `05e` §4's "only the part
  changed": a condition's rows are not kept across an edit of another condition of the same part.
- **RE-43 — Result rows are blocks, measured** (deviation from `05k`'s uniform rows): PC53's block —
  the position, then every property the row has — is kept, in a measured virtual list whose
  estimate is the row's property count.
- **RE-44 — An editor issues its owner's subscription again** (PC72–PC78 changed). "edit-query"
  carries the owner's item; the editor's draft is the Protein of the subscription that item owns
  (`protein::owner_query`). "Run" resolves meanings, issues that subscription again with the
  resolved query (`World::subscribe` keeps its owner and demand; an `"arrange"` part is kept) and
  emits "query-run", which the Program saves as a Protein Area's query. Differences from the
  product: an edit does not stop the owner (it keeps its results until "Run"); the editor's list
  shows its own run of the same query, not the owner's rows; "Stop" pauses the owner's
  subscription; an editor found again after a restart is a castle of its own holding the query it
  had (PC77, PC78). An owner whose query is not a Protein of its own subscription (Boards'
  assertion view) hears "query-run" itself: not wired on Boards' side.
- **RE-45 — "Change presentation…" places a Protein Area through the Program** ("present-protein",
  PC59–PC62 changed): 640 × 640, 600 units right of the view's centre (the castle's position is the
  Stage's), named after the Protein; the castle becomes its editor. The presentation panel, its
  preview and its 20 undo steps are the Protein Area's and are not on the new core: "Undo
  presentation" removes the Area the castle made and runs again; the refusal over unsaved card
  edits (PC61) is not checked.
- **RE-46 — "Remove this Castle from the workspace" asks nothing** (PC82 changed): the removal is one
  undo step of the Stage's (`World::remove`), as every element that closes itself.
- **RE-47 — Saving** (PC67–PC70): "Saving…" until the receipt, "Save" still available (the newest
  save's answer is the one shown). The saved list is not written to ahead of the backend (the
  changed line's "shown at once in the saved list"): the list is live and gets the row when the
  backend has it. The form takes the stored query when the backend resolved something in it.
- **RE-48 — A saved Protein's query is read from its description** (PC64–PC65): the backend writes
  the query there as JSON (PC68); the `lince.protein` extension the product read has no field in
  the catalogue.
- **RE-49 — Buttons are words under the product's names** (PC2, PC18, PC27, PC32–PC33): "Run",
  "Stop", "Saved…", "Save", "Remove", "Earlier", "Later", "Include", "Exclude" are labels; the
  accessible names and tooltips are the product's sentences, which the mandatory case finds.
- **Not built, with why**: "No Cell connection" and "Connection closed · results may be stale"
  (PC39, PC48, PC63, PC67: Content has no connection state; a refusal is the adapter's reason);
  the canvas host's "protein" component and its bindings (PC84), the selectors of access control,
  workspace sync and Demeter's shopping (PC85: theirs, through "edit-query"); the tutorial's markers
  and practice steps (PC86); the skip report of an invalid saved castle (PC81: an invalid saved
  query starts as a new Protein's).

## The relation Castle and the extension editor (round 4)

- **RE-50 — The Relation Castle is a store entry that places an Area** (RL1–RL10). No native kind:
  the Program's `records::relation_area` places a round Area 1,200 × 1,200 whose Protein asks for
  every Record (at most 100) with its links of every kind in both directions and shows as a
  relation view; members, the graph layout and an arrow per link between two members are
  `components::protein`'s. Not carried: the arrows' labels (RL23: the Stage's edges carry no text),
  the full editable Record card of RL6 (the Area's template card shows title, quantity and kind),
  the physics switch of RL3 (the Stage's).
- **RE-51 — Colour rules are evaluated over the backend's rows as JSON, with decimals compared by
  their digits** (RL39–RL48; `relation.rs`). The product's rule model, checks and evaluation are
  ported as plain data (the engine-free `styles/preparation.rs`); a component crate cannot use the
  backend's exact decimal, and Content's store holds a quantity as a float, so `relation::Decimal`
  compares a number's digits and the evaluation reads rows as the backend wrote them — the rows
  a run reports (`runs::ProteinRows`), never cells. A theme colour is its place in `TOKENS`
  (RL38); resolving it is the theme's. The editor (RL55–RL69) and the colours on cards and
  arrows are not built: `HANDOFF.md`, next step 2.
- **RE-52 — "Retry same change" sends the refused write again as it was** (RX9): the write carries
  the revisions the editor read, so a change the Organ applied meanwhile is refused as stale and
  never applied twice. "Discard draft" forgets it.

## Round 5 (28 November): colour rules at work, the body's links and embeds, diagrams

- **RE-53 — The rules' editor is a part with two hosts** (RL55–RL69; `rules.rs`). `rules::section`
  builds it for one Area; it shows in a window of its own (`Kind::Rules`, opened by the Area's
  "Configure color rules": `rules::EDIT_RULES`) and through the key
  `lince_component_hosts::RelationRules` for the edit panel's Areas page, which does not exist yet. Its
  state is per Area, outside every item's rows (`RelationStore`): both hosts show one draft,
  kept while their rows are gone (RL68). A rule is built again alone when its structure
  changes; a typed value changes the draft and the status line only (RL63, RL66 changed).
  "Apply color rules" emits `rules::RULES_APPLIED`; the Program saves the rules as the Area's
  setting `area.relation-rules` and gives them back when the Area is declared (RL70).
- **RE-54 — The colours' inputs are a run beside the Area's query** (RL11–RL13 changed, RL53).
  `RecordsRun::Relation` runs the Area's Protein with each Record's links, quantity, unit and
  relation context (`rules::colour_query`); its reports are the backend's rows with each Record's
  id (the fixed row key of its uid), which is what `relation::evaluate` reads. The Area's own
  query and cards are untouched by a change of rules. Nothing runs without a rule that is on.
- **RE-55 — Colours reach the cards and arrows through a store in Content** (RL49–RL52):
  `content::tint::Tints`, one signal per Area. `components::protein` reads it where it builds a
  card (`World::tint_instance`: the template instance's fills, root border and texts; `None` gives
  the template's own back) and where it lists its arrows (`World::set_edges_coloured`: a colour
  per edge, data through the existing edge drawing). Neither crate knows the other.
- **RE-56 — A theme colour is the light theme's literal** (RL38, RL50): the new crates have no
  theme yet (`token_style*` is unported), so `rules::literal` maps the 19 tokens to the light
  theme's colours. When the theme exists, that function is the one place to resolve them.
- **RE-57 — Not built: the arrows' labels** (RL23, the label of RL52). The Stage's edges carry a
  colour and arrowheads, no text; a label drawn at an edge's middle is new drawing in the Stage's
  compose, which is not this workstream's to write (no new GPU-path code). The link's name is
  not shown anywhere yet.
- **RE-58 — "Configure Protein" and "Configure color rules" are the Area's own buttons**
  (PC72, EM28, RL56): `rules::area_controls`, hosted by the Protein Area under its title through
  `lince_component_hosts::AreaControls`. They emit `protein::EDIT_QUERY` and `rules::EDIT_RULES`.
- **RE-59 — Links open through a control per link under the block's text** (DE30–DE38; DE32,
  DE33 changed). Content's labels have no hit test from a point to a byte of text, so a block
  with links shows, under its text, one control per link ("↗ text · target"): each a Tab stop;
  a press, Enter or Space opens it. Content parses the targets (`markdown::Block::links`: Markdown
  links, autolinks, `[[target]]`, `[[Title|target]]`, `@slug`) and calls the host
  (`markdown::OpenLink`); `body::open` is that host: an address goes to the Source view
  ("open-source"), anything else is a Record's identity or slug, found by one query of the item
  and opened as its full view ("open-record"). The tutorial's and the handbook's own link
  handling (DE36) is theirs.
- **RE-60 — A transclusion embeds a Record; a document is offered, not embedded** (DE57–DE68;
  DE60–DE62, DE65, DE66 changed). `![[target]]` alone in a paragraph is a block of its own
  (`BlockKind::Embed`), built by `body::embed`: the Record's title as "… · Open Record", its body
  read-only by every rule of the description, live through two queries of the item; at most 32
  per item, 6 levels, 16 KiB; a cycle is stopped. A target that is an address (a document, a
  file) shows "Open linked source", which opens the Source view: the Source lookup's embedded
  documents and media parts are lince-insight's and the media components'. A transclusion inside a
  paragraph with other text shows as that text.
- **RE-61 — Pictures by their kind of source, fetched and decoded by Content** (DE39–DE48;
  DE45, DE46, DE52 changed). `body::picture`: a stored asset (`asset:{Record id}/{hash}`, 4 MiB,
  no frame — the backend's fetch reads it), a `data:` picture decoded here (base64 of PNG, JPEG,
  GIF or WebP, 8 MiB), a web address or a local file in a frame titled by its alternative text
  (8 MiB; its address is its tooltip); another scheme or an address with a user name shows
  nothing. One fetch per source and the placeholder are `World::image_source`'s. No controls
  panel (DE46): the frame has no controls of its own yet.
- **RE-62 — Diagrams are rendered on a worker and shown as pictures** (DE53–DE56;
  `diagram.rs`). The renderer and the SVG rasteriser the product used (`mermaid-rs-renderer`,
  `resvg`: CPU only) run in a `World::job`; the result is a PNG for `World::image_from_bytes`.
  The crate depends on them directly: a component crate may hold a pure computation of its own. The
  last eight renderings are kept for blocks built again.
- **RE-63 — "Draw…" is not offered** (DE72–DE74, DE49–DE50): the Drawing Castle is not on the new
  core yet (`drawing`, spaces). Stored pictures show (RE-61); storing one from a drawing, native
  drawings and "Edit drawing…" come with it.

## Round 6 (28 November): extension columns, the window header, links in the text (code only)

- **RE-64 — An Area's extension columns are a store beside the colours, and a column is the
  editor's form narrowed to one field** (RX3, RX4, RX70–RX72; `src/columns.rs`). Bindings (the
  backend's `schema:<schema uid>:<field id>`) live in Content's `columns::Columns`, one signal per
  Area; the Protein Area's card builder makes a 180 px scrolling cell per binding and hands it to
  `lince_component_hosts::ExtensionColumn`. The column asks for nothing in the Area's query: each card
  that is built opens one query of its Record's schemas (`RecordQuery::Extensions`), shared by its
  columns and paused with the card. Its draft and undo step are kept per card and binding under
  the card's kept scope. A schema row now carries the schema's `uid` (the adapter's
  `extension_rows`), which is what a binding names across runs.
  - *Changed:* the panel "Add extension column" is a popup of the Area's own button, not a second
    editor window; it lists every field that is not archived as "<schema> · <field> · <type>" in
    one filtered list, and also the Area's columns with "Remove" (the product removed a column in
    the template settings, which the new core does not have).
  - *Changed:* a relation view's card, which otherwise keeps its spawn size, becomes as tall as its
    content once its Area has a column.
  - *Known:* after an Area's last column is removed, a card that is built keeps its schema query
    until it is next released (it is then never resumed).

- **RE-65 — A window's Record is made by its view, under an identity the view keeps** (RV73,
  RV74, RV77; `src/window.rs`, the kind `records.window-record`). The command "Window properties"
  (the product's "inspect window Record") places, for the first selected program window, a view
  that asks for a plain Record titled as the window (`RecordAction::Create`) and then shows it in
  full under the header "Application metadata · read only", "Title", "App ID", "Window". The
  header follows `window::Windows`, which the Program fills from the Stage's window list; a view
  restored in a later run has no live window and shows what it saved, with "Window: closed or
  unavailable".
  - *Changed (RV77):* the product's view waited for "its original Park session" to finish the
    creation. Here the view owns the creation: its identity is saved with it until the Record
    exists, so a restored view simply asks again and the backend returns the first Record (RC54).
    "Creating window Record…", the failure and "Retry Record creation" are as the product's.
  - *Not built:* the app id (the glue's `Window.app_id` is not committed yet:
    `window::Windows::set_app` is ready for it); a window found again after a restart, and one
    Record per window across runs (both need the window's saved placement as its identity: the
    glue's); the Park panels under "Record actions" (RV75: the desktop components'); capture
    exclusion (RV76: the Stage's).
- **RE-66 — The Fiote Castle is the Record view's Fiote arrangement, its content a hosted part**
  (RV70, RV72): `view::Arrangement::Fiote` shows the title and, in place of the sections, what
  `lince_component_hosts::FioteCastle` builds, or "The Fiote's conversations are not available here
  yet." "open-fiote-castle" (the Fiote's Record) places one at 880 × 660 unless one of that Fiote
  is open. The store's "Fiote Castle" (RV71) needs the backend's request for the local Organ's
  Fiotes: the assistant's component's.
- **RE-67 — "Inspect permitted Transfer experience"** is offered under "Record actions" for a
  Record of kind person or organ. The view says "record-trust-subject" with the Record; the
  Program names it by its identity and emits the Trust Castle's "trust-open": a component never sees a
  Record's uid.
  "Simulate" beside it says "open-simulation" with the Record, the name Life's castle uses; the
  Program answers it (today with a line: the Simulation Castle is not on the new core).
- **RE-68 — A link opens where it is read** (DE30): Content's labels answer which byte is under
  a point (`World::label_byte_at`, laid out again with Parley for the question), and a press on
  a block's text opens the link there. The controls under the text stay: they are the
  keyboard's way to each link and say its target.

## Round 7 (28 November): the Protein Area's own controls and its cards' actions (code only, never compiled)

- **RE-69 — A Protein Area's definition is live, in the component** (`crates/components/src/protein.rs`,
  `protein::Areas`; the old `protein_area.rs`, `ui.rs`). The definition was fixed when the Area was
  declared. It is now a signal kept outside the Area's rows; the binding of one definition (query,
  cards, groups, arrows) is made inside a computation that reads it, so a change despawns what the
  definition before placed and binds again. `Areas::bind` gives any item the binding, `unbind`
  takes it: an Area of influence the user drew becomes a Protein Area in place ("Make this a
  Protein Area") and keeps its own element, force and filter. `enabled` stops and starts it (a
  stopped Area ends its query and places nothing).
  - *Changed:* the product's settings panel is one section, `protein::panel::section`, hosted where
    there is room — Records' window of an Area's settings (the colour rules' window, now opened
    also by "Area settings…" on every Protein Area) and the edit panel's Areas tab — through the
    key `lince_component_hosts::ProteinControls`. Records has no dependency on the component.
  - *Changed:* every change applies at once and rebuilds the section; the keyboard stays on the
    control that made it. A change of any setting places the cards again (the product kept the
    cards for a change of columns or gap).
  - *Saved* as one setting of the placement, `area.presentation` (`protein::to_json`), beside
    `area.protein`; `area.layout` and `area.card` are still read when it is absent. The Program
    follows the definition (`records::follow_area`) and saves what changed.
  - *Not built:* the data source "Organ" (reading another Organ's data with its login: backend);
    spawn placement and destination Areas; grouping's controls (the definition has the two axes,
    nothing sets them); the starting accordion layout.
- **RE-70 — A card's actions are a row under the card** (`rows.rs`): "Open Record" on a template
  card; "Simulate", "WGSL effect…" (with "Record effects: On") and "Extensions…" on a Record card
  ("Record Castle": the Record card's own shape, `card::record_card_body`); Boards' date picker
  beside "Start" and "Due" for the date fields the card edits; "Delete this Record" when the Area
  offers it. Each asks the Program by the named event of the component that hears it ("open-record",
  "open-simulation", "edit-effect", "edit-extensions"), with the Record. The row is 24 px and part
  of the size a card is spawned at.
- **RE-71 — "Record effects" is a setting, not a rendering path**: on, a Record card offers its
  Record's effect editor. Effects drawn behind cards are GPU work and not built.
- **RE-72 — The match-only filter has two homes.** A Protein Area's "Use a Protein filter for
  existing Sands" sets `View::MatchOnly`: the Protein places nothing and its matches are the
  filter of the Area's rules. An Area the user drew has its own filter (`area.filter`), which the
  Protein Castle now edits ("Configure the Protein filter of the Records moved": the query the
  editor runs on such an Area is saved as its filter, never as a Protein).
  - *Known:* on a drawn Area that has both a Protein and a filter, the editor opens on whichever
    subscription has the lower id (`protein::owner_query`).
- **RE-73 — "Nearest to today first" is ordered in the component** (`protein::nearest_first`,
  `date_order.rs`): by each member's due date against the local date the Program sets at start
  and at local midnight (`records::keep_area_today`), followed as a date is edited. The backend's
  `arrange.nearest` exists and is the path for a windowed result; the Area asks for the whole
  result today, as its groups do.
- **RE-74 — "Present as" previews on the first Record and applies at once** (`presentation/ui.rs`,
  `fields.rs`): five presentations (`protein::presets`); the preview is a card of the chosen one
  for the first Record of the result; "Apply presentation" changes the cards and keeps the one
  before for "Undo presentation" (16 deep, not saved). A field's width, height and wrapping are
  the property's size and fit ("Wrap text" switches between the down and the right forms).
  - *Not built:* the comparison of fields (matching, missing, extra) and local values typed in the
    preview.

- **RE-75 — The Command form is the Record Castle's other form** (RC2, RC11, RC26, RC68–RC71;
  `src/create.rs`, `Mode::Command`). A switch in the heading ("Find or create a Command instead")
  turns the form into "Find or create a Command": "Title", "Slug" and "Shell script" (the code
  font, at least 140 px), the matches saved Commands (`queries::Narrow::commands`), "Create"
  through `RecordAction::CreateCommand`. The castle's mode is saved (`castle.command`).
  - *Changed (RC2, RC3):* the store's "Command Castle" is the files components' castle, which has its
    own finder; the Command form is reached from the Record Castle. A Command found or made is
    shown by a Command Castle the Program places in the form's stead (`COMMAND_CHOSEN`,
    `records::command_chosen`), since the Record Castle shows Records.
  - *RC70 as the product:* the backend's creation of a Command takes no identity, so a request
    sent twice makes two; the form sends once while its receipt is on its way.
- **RE-76 — The form stands over the Record a castle shows** (RC4, RC48): "Find another Record"
  above the Record's view brings the form back; a match or a creation replaces the Record,
  "Cancel" brings it back. Over a Command Castle (RC3) it does not stand: that castle is not this
  crate's.
- **RE-77 — Assertions and rows narrow the matches in the adapter** (RC27–RC29;
  `queries::Narrow`, the adapter's `related`): the draft editor's chips, each assignee row and
  each work-log row that is not blank go with the query (keys beginning with "$" in its object);
  the adapter asks for `assertions`, `assignees` and `work_logs` only when something reads them,
  and reads every Record's and concept's name once per answer when a target, a unit or an assignee
  may be typed by name.
  - *Changed (RC27):* only the editor's chips narrow; text still in its input does not until it
    is a chip (the hosted handle gives the chips, tracked).

## Measurements

- **The full Record view, 27 November 11:41** (`examples/measure.rs`, `scripts/measure.sh`; results in
  `target/next-records/measure/20261127-114036/`; the stage double, Content's time only; fast profile, binary built 11:40 from HEAD
  `4ab3e3d7` with this crate's uncommitted picker and example; the lock held, quiet by `wait-quiet.sh`;
  load average 8.0–8.6 over 1 min (the owner's desktop and other workstreams' capped builds), package
  74–84 °C; three runs, the median of each run's median, the runs' range in brackets):
  - the card built when its Record arrives: **417 µs** [390–435], at most 54 computations (`05ai` §6:
    the form's rows under 1 ms);
  - a key typed in the title (its text session): **25.6 µs** [22.8–28.0] (`05ai` §6: about 30 µs);
  - a remote change of a property: **12.1 µs** [10.4–19.0], 3 computations;
  - a one-line property edited (an overlay and one field write): **6.8 µs** [6.0–10.3], 3 computations;
  - the accordion opened (every property rebuilt into its group): **167 µs** [163–176]; closed **146 µs**;
  - a body of 2,000 blocks opened in "Pretty": **2.93 ms** [2.37–3.33] with a cold word cache and
    **2.10 ms** [2.08–2.18] in a second view (warm), each including the body's cut into blocks, which
    the stage double runs inline (a worker's in the program): the cut alone **0.95 ms** [0.94–0.97]. So
    Content's own part is about **1.15 ms** warm and **2.0 ms** cold — the form and about 36 block rows
    (the list's 480 px and one viewport of overscan) built in one turn. **Over** `05ai` §6's steps of at
    most 0.5 ms: open items are a smaller first window (the editor's 280 px would build about 21 rows),
    a per-Record cache of blocks shared by views (RE-16), and building list rows in deferred units
    (Content's list);
  - ~~a key typed in that body's editor ("Side by side"): 7.6 µs~~ — **wrong** (found in round 3):
    that body is longer than the 65,536 characters an editor holds, so the field refused every key
    and a refused key was measured. See the round-3 figures below.

- **Round 3, 27–28 November, 23:54 and 00:04** (`examples/measure.rs`, `scripts/measure.sh`; results in
  `target/next-records/measure/20261127-235353/` and, for the keys typed in a long body with their
  breakdown, `20261128-000301/` (`20261128-000036/` agrees, without the breakdown); the stage double,
  Content's time only; fast profile, binaries built from the shared tree — HEAD ca594b25 and later, with
  this crate's picker work uncommitted (`tree.txt` beside each); the lock held, quiet by `wait-quiet.sh`
  after 55 s and 45 s; load average 7.6–7.8 and 10.3–11.7 over 1 min, package 78–93 °C; three runs,
  the median of the runs' medians, the runs' range in brackets):
  - **The full Record view**: the card built **453 µs** [383–545], at most 55 computations; a key in the
    title **26.5 µs** [20.6–33.0]; a remote change **14.7 µs** [11.3–16.6], 3 computations; a one-line
    property edited **7.1 µs** [5.8–10.4], 3 computations; the accordion opened **137 µs** [136–140],
    closed **125 µs** [119–128].
  - **A body of 2,000 blocks (110 KB) opened in "Pretty"**: **2.01 ms** cold [1.83–2.02] and **1.59 ms**
    warm [1.48–1.63], its first cut included (alone 1.05–1.59 ms: a worker's in the program). With
    Content's C-123 it comes in steps: the step that holds the cut 1.08–2.45 ms, then steps of at most
    **333 µs** (typically 230, 130 and 100 µs cold; 205 and 130 µs warm) — within `05ai` §6's 0.5 ms.
    Round 1: 2.93 ms cold and 2.10 ms warm in one step.
  - **A key typed in the description's editor** (Content's multi-line field on the body's text
    session; the keys checked to have been taken): a body of 200 blocks (6 KB), "Raw": **1.55 ms**
    [1.49–1.63] — the key's handling 1.24 ms, encoding 0.29 ms, layout 17 µs; a body of 2,000 blocks
    (58 KB), "Raw": **17.2 ms** [17.1–17.3] — handling 13.8 ms, encoding 3.2 ms, layout 0.17 ms; the
    same in "Side by side": **18.1 ms** [17.8–18.5], so the rendered body (the re-cut around the edit
    and the changed block's row) is about 0.5 ms of it, within noise. **The field's cost grows with
    its text** (about 0.3 µs per byte per key: the whole text handled and encoded again): past about
    2 KB a key is over `05n` §4's 0.5 ms, at 58 KB over a 60 Hz frame. Content's to fix (a field that
    lays out and encodes only the line edited, or an editor of lines bound to a text session); told
    to `main`.
  - **The Record Castle**: the form built **343 µs** [329–520], at most 29 computations; a key in
    Title (its query issued again) **23.6 µs** [20.5–32.6], at most 21 computations; 100 matches
    arriving **12.0 µs** [10.0–15.2]; Down moving the highlight **3.2 µs** [3.1–3.8]; "Create"
    pressed **43.5 µs** [39.0–50.9]; the created Record shown in place (its view, loading)
    **55.9 µs** [52.5–57.7].
  - **The Extension Editor**: built **295 µs** [294–359], at most 10 computations; "New schema"
    pressed (the schema form built) **389 µs** [350–415]; a key in "Field name" (its button follows)
    **41.0 µs** [39.5–44.2], 4 computations; "Add choice" **92 µs** [90.5–114]; "Save schema" (the
    draft checked and sent) **82 µs** [80–99].
