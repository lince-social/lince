# Decisions taken while building `lince-boards`

The six boards (calendar, threads, communication, notifications, the assertion view and editor,
the ontology) on the content core. What each component can do comes from today's product (its parity
list, `PARITY.md`); how it does it comes from the design (`04-tuned-architecture.md`, `05e`,
`05f`, `05k`, `05aa`, `05aj`, `05ac` §4, `05u`). Every place where the code departs from the
design, fills a gap the design leaves, or chooses between readings is listed here. **gap**: the
design does not cover it; **deviation**: done differently; **interim**: stands in until another
workstream delivers; **reading**: a choice between possible readings.

## Method

- **B-01 — Parity first, from the product; behaviour from the design** (the owner's rule for
  this round). Each component's capabilities were collected from `crates/interface/src/native/<component>*`,
  its tests, its Laboratory rules and its labels in `crates/i18n` into `PARITY.md`, as behaviour
  lines (`05ah` step 1). The old modules were read for *what* only; nothing of their structure,
  state handling or update loops is carried over. A line where the design has a better answer is
  marked "changed" with the design's default.
- **B-28 — The contracts with the Program are typed, in this crate** (`main`'s request). The queries the boards
  subscribe to are `queries::BoardQuery` (one variant per query, typed fields; `to_query` writes the text a
  subscription carries, `queries::parse` reads it back for the Program's adapter); the actions are
  `outbox::Action` (`json` writes a `Request::Action`'s action, `Action::parse` reads it). Both round-trip in
  tests. The crate has no date library, so days are day counts (`date`).
- **B-02 — Line prefixes**: N notifications, A the assertion view, E the assertion editor, C the
  calendar, T threads, M communication (media preview and calls), O the ontology. Tests name the
  lines they check.

## Shared parts

- **B-03 — Buttons take the keyboard** (reading of X3 and `02e` §10.2 "Focus"). Every button is
  focusable, so Tab reaches it and Enter or Space presses it through Content's defaults. The Todo
  in `lince-components` leaves its buttons pointer-only; the boards do not.
- **B-04 — Keyed children** (gap). Content offers virtual lists (rows by index) and effects that
  rebuild what they own. Toasts and open sections come and go one at a time and move without
  being rebuilt (`05ac` §4: "repeating a notice re-uses its toast; nothing is rebuilt but its
  count"), so `kit::keyed` keeps children in step with a list of keys: a new key builds its rows
  in a scope of its own, a removed key's scope is disposed, a moved key's rows are moved (owners
  move without being re-encoded).

## Scope of the parity lists

- **B-05 — Embedded parts are listed with the component whose code builds them** (reading). The date picker of a
  Record's date field is listed with the calendar (C58–C69): the product builds it from the calendar's code. The
  Record card that hosts its "▦" button is Content's (`lince-components`), so the boards supply the picker and
  Content's card opens it. The Fiote session controls and conversation pane sit inside a thread and are listed
  with it (T76–T79); their details panels (instructions, usage, conversation choices) belong to the Fiote Castle.
  Calls are their own section (M) though their bar sits on every thread page (T86).
- **B-06 — The assertion view is the product's "Assertion Castle"** (reading, from the product). It orders a
  Protein's Records by one assertion's quantity and renumbers them; listing, adding and removing one Record's
  assertions is the assertion editor. `05k`'s "Assertion list: a list; rows can be dragged" is the former.
- **B-07 — Shell and Program parts are listed but not built here** (reading of `05ac`, `05x`). Store entries,
  the deletion question of an item's close button, recovery messages, custom Castles, component pushes and the
  tutorial's steps appear in the lists for completeness. They belong to the shell and the Program (the saved
  scene); a board exposes its definition, its saved settings and named events for them.
- **B-08 — The product's "Local media test" panel is not carried over** (gap). No item kind or menu reaches
  it; only `crates/sandbox/examples/media_probe.rs` shows it. It is a developer probe of the media crate, not a
  product capability, so it has no parity lines (M section preamble).

## Notifications

- **B-09 — The notice log reaches Content as a live query, `notices`** (reading of `05ac` §4 and `05f` §1). The
  design lists notices on the ordered lane; the product's notices are not a stream but a log the backend keeps
  (64, repeats merged, kept across restarts). Its rows (one per notice: source, message, occurrences, last seen)
  give the panel and the badge "data as row changes" with no new bus type. The interface keeps only view state
  (which toasts show, deletions not yet confirmed, the panel open), outside every item. Under load the result
  lane may skip intermediate states; a skipped count is harmless (a toast shows the newest count), and a notice
  reported and deleted within one burst may never toast.
- **B-10 — A toast is a row group of the toast-stack element** (reading, `05u` #38). There is no separate class
  of interface elements: the bell, the panel and the toast stack are ordinary elements pinned to the screen. The
  bell is one of a new workspace's default elements (an ordinary saved placement the user can remove, move or
  restyle; the Program seeds it); the panel and the toast stack are declared like any element. Each toast is a
  keyed group of rows in the stack: built when it appears, disposed when it closes, moved (not rebuilt) when its
  notice repeats.
- **B-11 — The panel item stays placed while closed** (reading). Content cannot show or hide a placement. The
  panel draws nothing and has no hit region while closed (the Stage treats an item without regions as
  transparent), and builds its rows only while open.
- **B-12 — Deleting is shown at once by hiding** (interim, C1 below). A deleted notice is hidden at once in the
  panel, the badge and the toasts, and the request goes to the log; it stays hidden until the log removes it.
  A refused deletion cannot bring it back until receipts are observable by components.
- **B-13 — A notice's toast returns on any rise of its count** (reading of N27, N28). The count each notice last
  toasted (or was closed) at is remembered; a higher count toasts again, a closed toast stays closed otherwise.
- **B-14 — The toast stack scrolls and stays at its end** (resolved). Few toasts sit at the bottom (a
  bottom-aligned column); past the stack's height it scrolls, kept at its end (`World::scroll_stick_end`) so
  the newest toast is in view. An earlier real-Stage run never settled with a scroll container; it came from
  the Stage's then-uncommitted image path, and every run since settles.

## Assertions

- **B-15 — The assertion view reads each Record's `assertions` field as JSON** (interim). Today's backend sends a
  Record's assertions as a JSON array in a text cell; the view parses it (a small reader of flat objects) to
  order by the chosen assertion's exact quantity. Ordering by the backend (`{"asc":"#concept"}`) with the
  chosen quantity as a row field would make a quantity change one list move; asked with the assertion rows
  (below).
- **B-16 — The editor's chips are the rows of a per-Record assertion query** (gap, a need for the backend
  boundary): `assertions of record <id>`, one row per active assertion with the names resolved (`predicate`,
  `predicate_id`, `target`, `address`, `amount` as exact text, `unit_name`, `role`). A renamed target is then one
  patch and one chip's text (E11). Completions are a query re-issued per word: `complete concepts: <text>` or
  `complete records: <text>`, at most 12 rows ranked by the backend (E26).
- **B-17 — Rows of the assertion view move with "Move up" and "Move down"** (deviation, interim). Content
  delivers no pointer motion to content nodes yet, so a row cannot be dragged inside the view; the buttons
  reorder from the pointer and the keyboard alike (A34 changed: the product had no keyboard reordering).
  Dragging returns when content nodes can receive motion after a press.
  **28 November: dragging is back** (`assertions/drag.rs`, on Content's held press, `World::on_held`): a
  press held on a row or its title, past 5 px, shows the 3 px drop line on the row under the pointer and a
  release moves the row there (A30, A31); a press the Stage cancels changes nothing (A32, without Escape:
  the Stage owns the press and Content has no way to end it); nothing starts while numbers are being saved
  (A33). The row under the pointer comes from the rows' fixed height, so a wheel turned during a drag is not
  followed. The buttons stay for the keyboard. Never compiled or run.
- **B-18 — Chips stack in a column** (deviation, small). The product's chip box wraps chips into lines;
  Content's rows do not wrap. One chip per line keeps every chip readable; "×" is always shown (Content has no
  hover yet).
- **B-19 — An added assertion stays a chip until a row shows it** (reading of `05f` §8 for creates). Accepted
  and not yet in the rows, it stays; refused, it leaves and only its own text returns to the input with the
  reason (E36 changed). Through the outbox stand-in until receipts and actions are Content's (C1, C2).

## Calendar

- **B-20 — The backend places timestamps on local dates** (reading of C13, C52). The calendar's query names the
  month and the zone; rows carry `start_date` and `due_date` as days already in that zone, so Content needs no
  time-zone database and an unknown zone is the backend's refusal (C50: the zone returns to the last that
  loaded, with the reason).
- **B-21 — Each day cell lists all its entries in a list of its own** (C34 changed). 42 virtual lists, each
  holding only the entries in view; a cell whose entries did not change does not run.
- **B-22 — Today and the canvas's Areas come from the Program** (gap). `Boards::set_today` (the local date;
  the Program sets it at local midnight, the one timer the calendar needs, C7) and `Boards::set_areas` (the
  Protein Areas of the canvas and workspace, C54). Until set, today is UTC's date.
- **B-23 — The date picker of a Record's date field** (built in round 3, B-52). It belongs with
  the Record card's date fields (Content's card): a small month grid that writes the field with `mutate`, so
  the date shows at once everywhere and a refusal reverts it (C65, C66 changed).

## Threads

- **B-24 — Two queries: a Record's threads, and the shown thread's messages newest first** (gap, a need for
  the backend boundary): `threads of record <id>` and `messages of thread <id>`, the latter with a window of
  the newest messages in full and keys for the rest. Rows come into view by being built or rebound, so a row
  beyond the window asks for the next page itself (T23 changed: no "Older messages" button, no 2,000 cap).
- **B-25 — Tabs are buttons; the shown thread is renamed in its page's title field** (deviation, small). A tab
  that is itself an editable field cannot tell a click that shows its thread from one that places the caret;
  the shown thread's title is a field bound to its `head` cell (saved as typed, T28) above the messages.
- **B-26 — A sent message stays "Sending…" until a row with its text arrives** (reading of `05aa` A, through
  the outbox until receipts carry the created id). A refusal returns its text to the composer before anything
  typed meanwhile, with "Not sent: {reason}".
- **B-27 — This round builds the threads' core** (remaining). Tabs, messages, editing, deleting, sending, Stop
  and older pages are built and tested; the message tools panel (attachments, references, step lists,
  questions, dictation, commands, literal text), @mentions, rich message bodies (Markdown, plans, content
  parts), tool transcripts, the Fiote session controls and conversation pane, private conversations and drafts
  kept across restarts are not (PARITY T status).

## Ontology

- **B-29 — Renames, inclusions, parent links and term edits are field writes** (reading of `05f` §8). The
  ontology's queries carry `name`, `linguas`, `parents`, `language`, `preferred` and `personal` as fields, so a
  change is `World::mutate`: shown at once, reverted with its reason by the store on refusal, and changes overlap
  (O72 changed). The Program's adapter maps each field write to its engine command (RenameConcept, AdoptConcept,
  AddConceptParent, EditTerm, …). Creations are actions (`CreateLingua`, `CreateConcept`, `AddTerm`,
  `ReviseDefinition`, `SetIdentity`); deletions are Record deletions, hidden at once.
- **B-30 — Lists are the choosers** (O14, O79 changed). Each tab's list is a continuous list with a filter field;
  pressing a row chooses it (the selection is shared across tabs, O17). Records are chosen from a search of at
  most 12 rows. The concepts are a tree indented by depth; a concept with several parents appears under each.
- **B-31 — Knowledge sources (O66–O71), publishing and translation packages (O27–O36), terminology contexts and
  feature meanings (O63, O64) are not built in this round** (remaining). Their commands exist in the backend;
  each is a form over actions and a few queries.

- **B-32 — The calendar's day map is kept by per-Record contributions** (round 2, `main`'s cost fix). Each row
  has a computation that reads only its cells and the month and updates only the days it enters or leaves; a
  cell's entries are set only when they change. A date change costs that Record (89.5 µs at 200 Records, was
  0.83–0.93 ms); a new month re-runs every row's computation once.

## Round 3 (27 November): threads without media

- **B-33 — Message content is the boards'** (`main`, 27 November). 07 §2 gave the old `message_content*` to
  Records; since messages live in threads, the boards build all of it: a message's parts and their display,
  attachments, and the composer's drafts. Records does not build it.
- **B-34 — Mentions taken in the composer are links under the field** (deviation, interim). Content's fields
  carry no styled ranges, so the field shows "@name" as plain text and each taken mention is a button
  "Open @name" under it (Tab reaches it; T61's underline waits for styled ranges in fields, a need for Content).
  The links follow edits: kept before the change, moved after it, dropped when their own text changes or a
  word character is typed right after them (`threads::mentions::reconcile`).
- **B-35 — Message tools not built** (remaining, each blocked elsewhere): pasting an image (Content has no
  clipboard images), dictation (no speech on the core), an agent's own commands (the Fiote's catalogue is not a
  query yet; the built-in "login" and "lock" are listed). **Changed:** "Reference local file" is not offered:
  the interface's picker never names a path (`05u` #40), so a `file:///` reference cannot be made; a reference
  is a URL or a Record.
- **B-36 — Content never sees a uid** (reading). The composer sends its text, the byte ranges of its mentions
  and their Records (`outbox::Action::PostMessage`); the Program's adapter writes the body with
  `threads::mentions::encode` (`[text](record:uid)`, escaped). A message row names the Records it links to in
  `mentions` (Record ids, interned by the adapter: the body's `record:` links in order, then the parts' Record
  references), and the row pairs them with the labels it reads from the body (`mentions::linked_labels`).
- **B-37 — A step's status and a question's answer are field writes** (reading of `05f` §8; T67, T69 changed).
  A message row carries its parts as the backend stores them (`parts`, a JSON array of `StoredPart`); "Change
  status", "Submit answers", "Decline" and "Cancel question" write the whole field with `World::mutate`: shown
  at once, reverted with the reason on refusal (the reason shows under the message). The adapter maps a write
  of `parts` to the message's content extension (`SetExtension lince.message-content`).
- **B-38 — Drafts live in `Boards`, outside every item** (reading of `05aa` A "the composer … with a local
  draft"; T30, T84, T85). Every change of the composer is kept at once for the shown thread; switching threads
  swaps drafts; a section released and built again finds its draft; sending clears it. The Program saves
  `Drafts::saved()` (plain data, by thread id: ids are stable across runs) when `Drafts::revision` moves and
  restores them at start (`Drafts::restore` returns the refusals for its notices). Limits as the product's: 128
  drafts, 64 KiB of text.
- **B-39 — Attachments go through the interface's picker and Content's fetch** (`05u` #40). "Attach files"
  asks the picker; granted files are read (`World::fetch`, 4 MiB in all) and attached; sending waits for them
  (T39). A stored attachment's preview and "Save attachment" read `message-attachment:{record}:{index}`, a
  source the adapter answers with the engine's `ReadMessageAttachment`; saving asks the picker for a new file
  (`FileMode::Create`). Pictures and text preview; audio and video playback wait for media on the core.
- **B-40 — A message row is split by what it reads** (`05aa` A). The author and the row's frame follow the row
  at its index; the body, the links, the plan, the parts and the tool call each follow their own field. A
  streamed body is parsed into Markdown blocks and the blocks are keyed by id (`kit::keyed`), so a growing reply
  rebuilds its last block only.
- **B-41 — A transcript is a query of its thread's newest 256 messages** (T74 changed), opened while shown on a
  subscription of Content's own range (`World::own_sub`) and ended when hidden or with the section; its entries
  are keyed by row, so a new entry builds one row.
- **B-42 — Tabs are a tab list** (T88; B-25 kept for renaming). Each tab is `Role::Tab` with its selected state
  inside a `Role::TabList`.

## Round 3: the assertion editor's draft mode, undo and hosts; tutorial operations

- **B-43 — Draft mode is the same editor over chips it keeps** (E4, E14, E39, E42–E44). `editor::draft(w,
  parent)` builds the editor with a local list of entries instead of a Record's rows: Enter adds chips (at most
  40 in all, "Add at most 40 assertions"), "×" removes one at once, nothing is sent. The host holds the
  returned `Draft`: `take` gives the chips plus whatever parses in the input (a syntax error names the
  problem; while an input method composes, "Finish editing assertions before creating the Record"),
  `take_json` the same as plain JSON objects for a host that cannot name this crate's types, `entries`
  (tracked) for narrowing what it finds (E43), `set_disabled` while it creates its Record (E44), `clear`. A
  draft chip shows the concept as typed, or "#c_…" when the exact concept was taken from completion (E14).
- **B-44 — Undo steps are confirmed changes** (E41). An add becomes a step when a row shows it (its row is the
  one to retract); a removal when its row is gone (its entry, read from the row's cells as it was removed, is
  what to add back, with the exact concept). Ctrl+Z and Ctrl+Shift+Z work with the keyboard on a chip's "×"
  (the product: inside the editor but not in the text); the change they send is shown at once like any other
  (`05f` §8), and a refusal puts the step back where it came from, its reason in the notice.
- **B-45 — Hosts reach the editor through the Program, not a dependency** (`main`'s answer, 27 November). The
  Record card (`lince-components`) and the full Record view and creation forms (`lince-records`) never
  depend on this crate: each defines the hook it calls, and the Program installs it with `World::set_ext`,
  wrapping `editor::hosted(w, parent, record, editable, outbox)` (saved mode on subscriptions of Content's own
  range, ended with the host's scope) or `editor::draft(w, parent)`. The shapes are in HANDOFF.md.
- **B-46 — The boards' tutorial operations are named strings** (`World::report_operation`, `05ah` #35). A
  control checks `World::operation_allowed` before it acts and reports what it did, with the item it belongs to:
  notifications "open the notifications panel", "close the notifications panel", "close a notification toast",
  "delete a notification", "delete all notifications" (N60, N61); the calendar "open a dated Record" (C78);
  threads "send a message" (T91); the assertion editor "apply an assertion" (E48); the ontology "create a
  vocabulary", "create a concept", "connect a parent concept", "assert on a Record", "set an identity" (O81).
  The Program's lesson engine maps them to the practice operations (`ShowNotice`, `DismissNotice`,
  `OpenDatedRecord`, `SendPracticeMessage`, `ApplyAssertion`, `ReadVocabulary`).

## Round 3: the ontology's remaining forms (B-31 closed in part)

- **B-47 — Inspections are queries; their rows say what they are** (O72 changed: "inspections are queries, not
  changes"). Inspecting a publication or a pasted package, exporting or inspecting translations, a meaning's
  uses, the terminology choices, a feature's meanings, a reviewed feature change and a knowledge item are each
  a `BoardQuery::Inspect(..)` on a subscription of Content's own range; every row carries `kind` and the fields
  its kind names (`queries::Inspect`), and the interface writes the product's sentences from them. A package
  travels in the query's text. Changes are actions (`Publish`, `Withdraw`, `Adopt`, `AdoptPackage`,
  `ImportTranslations`, `SetLanguage`, `SetContext`, `PreferTerm`, `UseWording`, `HideTerm`,
  `RestoreOriginal`, `ResetWording`, `BindFeature`, `CreateMeaning`, `KeepReference`). A Vocabulary's
  publications are a query (`Publications`); Withdraw, Adopt and Inspect act on its newest active one (O30).
- **B-48 — Adopting goes into this Cell's Organ** (deviation, small; O31). The product's Organ chooser lists the
  Organs this Cell manages, which is one in practice; the adapter adopts into it, as Create does (O24).
- **B-49 — Knowledge sources, reduced** (remaining in part; O66–O71). Built: local Records by head as typed
  (O67), the sources listed and chosen (at most 8, the example collection at start, O68), a search of the
  chosen sources with each source's completeness (O69 changed: its state arrives as rows, no polling), an item
  read (O70) and "Keep a reference Record" (O71). Not built: offline archives and portable knowledge (files
  through the picker), temporary storage, previewing and saving content, offline reading, exporting with
  dependencies, reviewing a source's changes, meaning mapping.
- **B-50 — Ending a subscription tells its readers** (a fix found here). Re-issuing a query on the same id after
  ending it made a new change signal that existing readers did not track, so a result shown under a form froze
  after its second inspection; `threads::unsubscribe` now notifies the ended subscription's signal, so readers
  track the one the next subscription uses.

## Round 3: communication without media

- **B-51 — Communication is built to the media line** (remaining in part; M1–M59). Built: the call bar on every
  thread page (its buttons, the live call's participants and the finished calls, from one live query: presence
  pushed as rows, a hidden bar asks for nothing, M7 changed), and the call window as one ordinary element (`05u`
  #38) that a bar opens with the named event `open-call` (payload `CallRequest { thread, intent }`): the status
  line (polite, M17 changed), the Persons to call as, and the group section — Organs for a new group (at most 5,
  the thread's current ones first), "Create group invitation" (an action; its receipt's outcome in the status),
  the members with "Remove from group", per Person "Admit {name}" / "Revoke admission for {name}", the last two
  writes of membership rows shown at once and reverted with the reason (M46, M48–M50 changed). A bar's request
  while the window is open for another thread says so (M8 changed). Not built, waiting for the media core
  (surfaces and audio): joining with sources, tiles, devices, screen sharing, leaving and ending (M21–M45),
  automatic calls (M51–M54), the credits list (M58); the call buttons say "Calls need the media core, which this
  interface does not have yet." Membership and calls are live queries (`Calls`, `CallMembership`).

## Round 3: the date picker

- **B-52 — The date picker is a popup of the shared controls, hosted through the Program** (C58–C69).
  `date_picker::date_button(w, parent, record, DateEnd::Start | Due)` makes the "▦" button ("Choose start
  date", "Choose due date"); it opens a 360 × 400 popup (`lince_controls::popup`, the Stage places it below the
  field or above it) on that field's month or the current one, with the calendar's header (year and month
  arrows, the month and year choosers, "Close calendar"), the two fields' buttons ("Start: 2026-10-08",
  "Start: yyyy-mm-dd", "Start: Invalid date"), the Record's period highlighted, today marked, and a day click
  that writes the edited field with `World::mutate` (C65, C66 changed: shown at once, overlapping, reverted with
  the reason in the popup; "Start is after end" and "End is before start" refused before writing). The Record
  card's and the full Record view's date fields reach it as they reach the assertion editor (B-45): their crate
  defines the hook, the Program installs `date_button`. Its own month and choosers are written for the popup
  (the calendar's grid is bound to its Area's entries). **The adapter's rule:** Content sees a timestamp field
  as its date; a date written to a field that holds a timestamp keeps its local time on the new day (C65), so
  the adapter writes the new day with the old time and offset. Not built: following the field as it moves while
  open (the Stage keeps a popup by its control), closing with its row (the popup closes with its control's item).

## Round 4 (27 November): the adapter's answers

- **B-53 — The boards' answers are one plug-in of the adapter, in `adapter/boards.rs` and its
  modules** (`adapter/boards/{threads,calls,ontology}.rs`, tests in `live_tests.rs` and
  `flow_tests.rs`). mod.rs keeps one line per arm (`main`'s edit): `boards_subscribe` (every
  `BoardQuery` on `computed.rs`, the Record it names resolved to its uid), `boards_action` (every
  `outbox::Action`), `boards_write` (the fields `boards::writes` names), `boards_delete` (what
  `boards::deletes` names) and `boards_fetch` (`message-attachment:`). No query falls back to "not
  answered yet" any more; an unknown Record closes the subscription with "unknown Record".
- **B-54 — A message row is read from the backend's extensions of the whole thread, one query
  per extension** (reading): the lifecycle (`lince.message`: author, state), the content parts
  (`lince.message-content`, sent as the stored array's JSON text in `parts`), an agent's plan
  (`lince.message-progress`, sent as `{"state","steps"}`), a tool call (`lince.tool-call`: `tool`
  as `{"status","preview","has_diff"}`, its thread in `transcript`), and in a private
  conversation the signed copy (`lince.social.message`) and the delivery (`lince.social.delivery`:
  `delivery` the product's sentence for its stage, T82, and `delivery_error`). `mentions` is the
  body's `record:` links in the order `mentions::linked_labels` finds them, then the parts' Record
  references. A thread is private when the root it is replicated under has participants; a
  private message's author is "You (private identity)", the name the peer revealed, its alias or
  "Anonymous participant" (T81).
- **B-55 — A membership row carries its group's root in its uid** (gap): `call-person:{root}:{person}`
  and `call-member:{root}:{organ}`, so a write of `personal` (`SetGroupPerson`) or of `visibility`
  "removed" (`RemoveGroupOrgan`) needs nothing else; an `organ` row keeps the Organ's uid, which
  `InviteGroup` (`ProposeGroup`, its receipt naming the group's root) names.
- **B-56 — Live call presence has no signal in the backend** (interim; a need for the Backend
  boundary): the coordinator keeps its participants in memory and says nothing when they change.
  The calls query asks it (`call_for_session` with `Inspect`; nothing while this Cell's network is
  not running) only when a general change arrives (a finished call is one) or the thread's own
  facts do; there is no polling. Finished calls are the thread's `call_session` Records, newest
  first, not on a private conversation (M6).
- **B-57 — The ontology's identities decide what a write or a deletion means** (reading): the
  backend's prefixes (`g_` a Lingua, `c_` a concept, `ct_` a term, `vp_` a publication). A whole
  list written (`linguas`, `parents`) becomes the inclusions or parent links it adds and removes,
  stopping at the first refusal; a term's edit goes at its current revision. **Deviation:** Publish,
  BindFeature and ReviseDefinition go at the current revision, since the actions do not carry the
  one the user saw; a change made meanwhile is published as it now stands.
- **B-58 — A knowledge request is read to its end inside the computation** (reading of O69
  changed): the engine ends every request within 20 s; the adapter reads its state every 100 ms
  while it runs, only while a search or a read is open, and such queries never recompute on data
  changes. The board names sources by their names (as it lists them); the adapter maps names to
  the engine's ids.
- **B-59 — Deleting what is not a Record** (a fix): a notice is dismissed from the log (in
  lince-interface a notice's deletion was a Record deletion the engine refused); a Lingua, a concept or
  a term (retired at its current revision) by the ontology's commands.
- **B-60 — The timestamp rule, as built** (B-52): Content sees a timestamp as its date part in its
  own offset, so a day written to it replaces that part and keeps the time and offset
  (`2026-11-24T10:30:00-03:00` moved to the 27th is `2026-11-27T10:30:00-03:00`); a plain date
  stays a date, and a value that is not a date (clearing it) goes as before.
## Round 4: a day for a host, the streamed reply

- **B-61 — The date picker can give a day to its host** (Records' request, through `main`):
  `date_picker::date_choice(w, parent, name, current, chosen)` is the same popup for a field whose
  Record does not exist yet (Records' creation form, "Date / time"): it opens on the day `current`
  gives (else this month), shows no field buttons, gives the day clicked to `chosen` and closes;
  nothing is written. Hosts reach it through the Program as `lince_component_hosts::DateChoice`, as the
  Record fields reach `date_button` (B-52). The host keeps the time of day.
- **B-62 — A streamed reply's growing block is updated in place** (round 3's next step, on Content's
  C-126 and C-128): a body is cut again with `markdown::recut` from the text it was last cut from (only
  the open last block is cut again; the earlier blocks keep their ids); the blocks are keyed by id
  except the last, keyed by the tail's key, so its row stays while only its text grows and
  `World::md_block_update` shows the new text, colours and faces in it; while the reply is written
  its row is a chunk of its own (`md_block_owned`), so an update re-encodes that block alone. A block
  that cannot be updated (another kind) or the writing's end makes it again under a new generation of
  the tail's key.

## Needs sent to `main` (with the local stand-in used meanwhile)

Recorded as they are sent; each names the capability, its owner and the stand-in.

Sent on 24 November (11:20):

| Need | Owner | Why | Stand-in meanwhile |
| --- | --- | --- | --- |
| P1 — serve `notices` from the backend's log (key range apart from Record ids; fields `source`, `message`, `occurrences`, `last_seen`; `Request::Delete` → dismiss) | Program | N34–N43 | tests feed the rows |
| P2 — the bell, the panel and the toast stack as ordinary elements pinned to the screen (the bell a default element the Program seeds, `05u` #38) | Program, Stage | N1, N7, N23 | placed on the canvas in tests |
| P3 — shell events `open-information`, `notifications-opened`, `edit-mode-opened` | Program | N6, N17 | emitted and heard in tests |
| C1 — receipts per mutation id observable by components | Content | refusals of creates and deletes (B-12) | landed (0d16c214): `World::receipt`, in use |
| C2 — a generic backend action request with the created id in its receipt | Content, Program | assertions, threads, ontology, calls | landed (0d16c214): `Request::Action`, in use; the Program translates after its measurements |
| C3 — a change signal for Local fields (text, caret) | Content | completion while typing (E23, T56) | landed (4cb6c8de): `World::field_value`, in use |
| C4 — Enter on key repeat must not submit a field | Content | Todo #31, T36 | already in (C-48) |
| C5 — polite live regions in `Semantics` | Content | N31, status lines | landed (4cb6c8de), in use |
| C6 — a list keeps its estimate for rows added later | Content | lists made empty then filled build every row | landed (4cb6c8de); lists still made with their current count |
| C7 — stick-to-end for plain scroll containers | Content | the toast stack (B-14) | landed (4cb6c8de), in use |
| S1 — focus hand-over across items | Stage, wire | N9, N30 | in (fa370882, C-54): Content's focus call on another item moves the Stage's focus |
| S2 — wheel delivery to regions that ask for it | Stage, Content | C38 | in (fa370882): `Handlers::wheel`, in use |
| S3 — image and surface rows in Content | Content, Stage | M29, T72 | placeholders |

## Measurements (24 November, `05ah` step 6)

Content time per event on the stage double (Content's handlers, turns and deferred units; no GPU), from
`examples/measure.rs` built with the `fast` profile, run three times per session under the measuring lock
(`scripts/measure.sh`). **Conditions: taken under load** — the owner's desktop in use, other workstreams' builds
running (session 1: one test build of the old `lince-interface` crate, load average about 20; session 2: load average 9–15),
package temperature 91–94 °C, CPU at 2.8 GHz. Each figure: the median of the three runs' medians, and the range
of the run medians. Computations: the most one event ran (also asserted under a bound in the tests).

| Event | Session 1 | Session 2 | Computations |
| --- | --- | --- | --- |
| Notifications: a new notice (toast, badge, the oldest evicted) | — | 94.5 µs (85.0–157.4) | ≤ 11 |
| Notifications: a repeat (one count patch) | — | 47.2 µs (45.6–94.1) | ≤ 2 |
| Notifications: opening the panel over 63 notices | — | 565 µs (481–692) | — |
| Notifications: deleting a notice from the panel | — | 574 µs (467–702) | — |
| Assertion editor: a renamed target reaching its chip | 33.7 µs (31.2–36.0) | 36.7 µs (33.7–38.7) | 1 |
| Assertion editor: an entry of two assertions becoming chips | 303 µs (282–444) | 421 µs (318–436) | — |
| Assertion view: choosing the assertion that orders 1,000 Records | 5.69 ms (5.59–6.39) | 6.29 ms (5.77–11.81) | — |
| Assertion view: renumbering 1,000 Records at once | 3.29 ms (3.17–3.77) | 4.39 ms (3.58–6.42) | — |
| Calendar: one Record's date moving its entry (200 Records in the month) | 830 µs (773–853) | 931 µs (915–1,034) | ≤ 18 |
| … the same with per-Record contributions (round 2, session 3: load 5.5–11, 95–96 °C, builds running) | 89.5 µs (78.0–90.2) | — | ≤ 17 |
| Calendar: the next month (the range and 42 cells) | 344 µs (328–350) | 355 µs (348–360) | — |

**Round 3 (27 November, 11:52, session 4)**, the fast profile, three runs under the lock (`scripts/measure.sh`,
now taking it with `tools/take-lock.sh`), binary's tree recorded beside it (`measure.tree.txt`). **Conditions:**
labelled quiet (no compile for 30 s), load average 10.3–14.1 (the owner's desktop and other workstreams' idle
programs), package 89 °C, CPU 2.2–3.7 GHz, GPU busy 8 %. Median of the run medians (range of the run medians):

| Event | Session 4 | Computations |
| --- | --- | --- |
| Threads: a streamed reply growing by a word (one body patch: its last block parsed and rebuilt) | 130.8 µs (113.2–189.7) | ≤ 2 |
| Threads: a keystroke in the composer (the draft kept, the mention check) | 32.0 µs (20.2–42.1) | ≤ 1 |
| Threads: a send (shown at once, the field and the draft emptied) | 318.2 µs (308.1–511.1) | — |
| Threads: a mention search's 12 options arriving | 96.8 µs (71.0–147.5) | — |
| Assertion editor: a renamed target reaching its chip | 18.2 µs (15.5–28.0) | 1 |
| Assertion editor: an entry of two assertions becoming chips | 144.4 µs (132.2–198.1) | — |
| Assertion view: choosing the assertion that orders 1,000 Records | 3.48 ms (3.32–3.80) | — |
| Assertion view: renumbering 1,000 Records at once | 2.45 ms (2.39–2.54) | — |
| Calendar: one Record's date moving its entry (200 Records) | 59.3 µs (57.5–60.6) | ≤ 17 |
| Calendar: the next month | 207.3 µs (187.6–370.2) | — |
| Notifications: a new notice | 47.8 µs (37.8–51.0) | ≤ 11 |
| Notifications: a repeat | 27.8 µs (20.4–30.3) | ≤ 2 |
| Notifications: opening the panel over 63 notices | 850.1 µs (778.2–933.5) | — |
| Notifications: deleting a notice from the panel | 823.6 µs (790.7–1,069.1) | — |

Readings: a keystroke, a renamed chip, a repeat and a calendar date change cost tens of µs and one or a few
computations. A streamed reply's update costs about 130 µs, above `05aa`'s 20–50 µs: the growing last block is
rebuilt (its rows made again, the paragraph shaped and broken whole); updating that block's text in place is
the next step (HANDOFF). Opening and deleting in the notification panel are about 1.5× session 2's (24
November, a different Content and load); not investigated this round.

**Round 4 (27 November, 23:24, session 5)**, the fast profile, three runs each under the lock, interleaved
with 24 November's build (a clean snapshot of 4df8e53f with the same work counters,
`target/next-boards/bins/measure-4df8e53f`; today's `measure-shared-r4`, its tree beside it), results in
`target/next-boards/measure/20261127-232423-ab/`. **Conditions:** quiet (no compile for 30 s), load average
4.9–14.6 falling, package 82–83 °C, CPU 0.4–4.1 GHz. Median of the run medians (range of the run medians);
work per event from Content's counters (nodes built, layouts, text layouts, chunks, primitives encoded):

| Event | 24 Nov build | Today | Work today |
| --- | --- | --- | --- |
| Threads: a streamed reply growing by a word (B-62: recut, the tail updated in place in its own chunk) | — | 31.0 µs (30.3–33.6); round 3: 130.8 µs | 0.1, 1, 1, 1.1, 184 (round 3: 2, 1, 1, 1, 229) |
| Threads: a keystroke in the composer | — | 19.9 µs (18.8–22.1) | — |
| Threads: a send | — | 189.2 µs (188.2–210.0) | — |
| Threads: a mention search's 12 options arriving | — | 90.6 µs (70.8–142.5) | — |
| Notifications: opening the panel over 63 notices | 245.0 µs (243.1–245.8) | 269.0 µs (260.5–270.0) | 127–129, 2, 56–57, 16, 1,950–1,993 (24 Nov: 132, 2, 58, 16, 2,043) |
| Notifications: deleting a notice from the panel | 228.6 µs (227.3–235.3) | 236.0 µs (224.5–255.0) | 22–25, 3, 34–38, 11–12, 1,305–1,468 (24 Nov: 28, 4, 43, 13, 1,580) |

Readings: the streamed reply is inside `05aa`'s 20–50 µs. **The panel's "1.5×" of round 3 was the test
protocol's**: `StageDouble::attach()` attached the accessibility tree as a screen reader does, and since
Content's C-117 that lays out every changed label again for its text runs (about 12 µs each), charged to every
event; Content's C-130 makes `attach()` keep only the name index (`attach_reader()` keeps the reader). Measured
together today, the panel costs what it cost on 24 November for the same work (within 10 %). With a real
screen reader the runs still cost about 12 µs per changed label until Content reuses a label's layout for
them. The round-3 figures above that include text layouts (the panel's, the send's) carried the same charge.

**Round 4, end to end (28 November, 00:45, session 6)**: lince-interface's adapter loop and a Cell in a temporary
directory (`adapter::boards::flow_tests::measure_a_send_and_a_date_move_end_to_end`, 40 sends and 40 date
writes per run, the requests as the boards make them), the **debug** test binary (an unoptimised backend: not
gate figures), three runs under the lock, launched directly; results in
`target/next-boards/measure/20261128-004541-e2e/`. **Conditions:** quiet, load average 7.1–11.4, package
81–89 °C. Median of the run medians (range):

| From the request to the bus message Content applies | p50 | p95 |
| --- | --- | --- |
| A send (`PostMessage`) to its row in the thread's message list | 53.8 ms (47.6–60.3) | 62–320 ms |
| A date write (`Mutate` of `start_date`) to the calendar's patch | 27.0 ms (27.0–35.3) | 33–120 ms |

Readings: a send pays the engine's message (its Record, assertion, extensions and facts) and the thread's
message list computed again whole (one Record query and four extension reads); a date write pays the edit
journal and the month computed again. Both recompute on every fact batch while shown (HANDOFF next steps:
finer rules); a release build of the backend is the gate figure, not measured this round.

Idle: no computation and no transaction (asserted in the notification tests); on the real Stage an idle scene
composes no frame (`tests/null_stage.rs`).

Readings: a notice, a repeat and a renamed target cost what the design expects (tens of µs, a handful of
computations). The calendar's date change was above it while the day map was recomputed over every row; with
per-Record contributions (B-32) it costs the Record it touches: about ten times less. Still above it: the
assertion view parses every listed Record's assertions JSON and sorts all of them when the assertion is chosen
(the backend's order and assertion rows remove both, B-15). Renumbering 1,000 Records is one action each, sent
at once.

## Chunk 5e's Records lines in Boards (28 November; written by the Records agent, never compiled or run)

- **B-63 — The assertion input takes line breaks** (E6; `assertions/editor.rs`). The input is a multi-line
  field, at least 100 × 28, as tall as its text. Enter adds what is typed, as before (once: not on key repeat,
  not while an input method composes); Shift+Enter breaks the line, and a pasted text keeps its lines. A line
  break separates assertions as a comma does (`syntax::is_sep` already read it so).
- **B-64 — The knowledge tab's archives, imports, storage, previews and saving** (O66, O68, O71; B-49's
  remainder; `ontology/knowledge.rs`). Changes are one action, `outbox::Action::Knowledge`, whose text is a
  typed `ontology::KnowledgeChange` (install, replace or remove an archive, import a dump or portable
  knowledge, clear the temporary content, save a previewed item, accept a source's update or fork it); what
  answers with data is one inspection, `queries::Inspect::Knowledge`, whose text is a typed
  `ontology::KnowledgeRead` (a cached item, a save preview, saved content, an export, a review), its rows
  shown under the saved-knowledge form. The sources' query also carries the storage's rows.
  - *Changed:* a saved or reference Record is named by its identity typed in a field (the product had a
    chooser); a portable package exported lands in the package field; the product's one row of buttons is
    grouped by what they act on, and removing or replacing an offline source is beside that source.
  - *Not built:* meaning mapping ("Map as a predicate", "Map as a unit"), related item ids offered from
    the item read (they are typed). (Both later built, with "Open local knowledge file": a file chosen in
    the interface's picker, read through its grant; `HANDOFF.md`.)
