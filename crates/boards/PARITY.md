# Parity lists of the six boards

What each component lets the user see and do, taken from today's product, as the list every rebuilt
component is checked against (`05ah` step 1). **What** a component can do comes from the product; **how** it
does it on the new core comes from the design. A behaviour that is not on a list is not kept by
accident and not dropped by accident: it is found now, or it is a defect later.

**Sources.** For each component: its modules in `crates/interface/src/native/` (read for *what* only),
its tests, its Laboratory rules (the `laboratory_cases` of its tests), its labels in
`crates/i18n/src/lib.rs`, and the places that register it, save its settings or call into it. Each
section names its sources.

**Reading the lists.**

- Lines are numbered per component with a prefix, so tests can name them: **N** notifications, **A**
  the assertion view, **E** the assertion editor, **C** the calendar, **T** threads, **M**
  communication (media preview and calls), **O** the ontology.
- A line is behaviour only: what is shown (exact labels in quotes), what the user can do, every
  limit, every message. Product strings are quoted as the product writes them.
- **changed** marks a line where the new core does something different on purpose, with the
  design's default and its source. Each component's section ends with a table of its changed lines,
  as `05ah` "Where the new core would change what the user sees". Nothing is changed silently.
- The design's general defaults that produce most changed lines: one continuous list instead of
  pages (`05u` #31); edits shown at once, a refusal bringing the old value back with its reason
  (`05f` §8); nothing running while idle — no polling, no per-frame updates (`04` principle 6);
  data as row changes, never whole row sets compared again (`05f` §3); a component built only while
  something shows it large enough, its queries paused while hidden (`05e` §11); components talking
  through named events inside a boundary (`05e` §10).

**The lists.**

| Component | Lines | Changed on the new core | Product sources (lines) |
| --- | --- | --- | --- |
| N — notifications | 65 | 5 groups: one screen-space stack; a continuous list; a repeat re-uses its toast; nothing re-checked per frame; notices on the ordered lane | `notifications*` (1,480) |
| A — the assertion view | 45 | continuous list; Renumber shown at once with per-Record refusals; keyboard reordering; row changes; named events | `assertion_castle*` (1,715) |
| E — the assertion editor | 48 | chips shown at once, overlapping; only the refused part returns; windowed completion queries; resolved names in rows | `assertion_editor*` (1,974) |
| C — the calendar | 80 | entries listed per cell instead of month pages; one date-range query with row changes; date saves shown at once; a midnight timer; the shell owns closing | `calendar*` (2,752) |
| T — threads | 91 | one continuous message list; sends, new threads, deletions shown at once; Stop beside the composer; streamed text by operations; windowed mention search | `thread_castle*` (5,867) plus what it embeds |
| M — calls | 59 | pushed call presence; tiles as surfaces; group changes shown at once; stated refusals | `communication*` (2,321) |
| O — the ontology | 83 | continuous lists and a concept tree; edits shown at once and overlapping; windowed queries; filters; named choosers | `ontology*` (3,878) |

Scope decisions behind the lists (which embedded parts are listed where, what belongs to the shell or the
Program) are in `DECISIONS.md` B-05 to B-08.

---

## A. The assertion view ("Assertion Castle")

Sources: `native/assertion_castle.rs`, `assertion_castle/{model,ui,input,tests}.rs`; `native/castle_feed.rs`; the
Protein Area code it runs its query through; `engine/src/record_change.rs` (numbering); `canvas_host/factories.rs`;
`workspace.rs` and `workspace/recovery.rs`; the tutorial lessons. It has no i18n keys and no Laboratory case.

It is not a list of one Record's assertions (that is the editor, section E): it lists the Records of a Protein,
orders them by the quantity of one chosen assertion, lets the user drag them into another order, and renumbers
them 1, 2, 3….

**What it shows**

| # | Behaviour |
| --- | --- |
| A1 | A frame titled "Assertion Castle", 900 × 680 by default |
| A2 | A button "Protein", and under the header a status line that starts as "Connecting" |
| A3 | A hint, always shown: "Drag Records to arrange them · Renumber saves 1, 2, 3… in the displayed order" |
| A4 | A button "Choose assertion" while none is chosen, "#name ▾" once one is; it opens and closes the chooser |
| A5 | Empty list: "No Records. Use Protein to choose the records for this list." (also after an ordering refusal, A21) |

**Its data**

| # | Behaviour |
| --- | --- |
| A6 | It shows the Records of its own Protein. A new view's Protein is "Assertion list": every Record, no order, at most 100, on the local Cell, running |
| A7 | "Protein" opens the Protein editor for this query beside the view (any editor already open for it is closed first) |
| A8 | Editing the query stops it ("Stopped · 0 Records"); running it again reloads the list |
| A9 | Each Record's title and assertions are always asked for; no Record cards are made from this Protein |
| A10 | The list is live: each new result updates it |
| A11 | A row that is not a valid Record empties the list with "Invalid Record in Protein results"; a Record returned twice: "Protein returned the same Record more than once"; more than 100,000 rows or rows without an id: "Invalid Record rows" |

**Choosing the assertion**

| # | Behaviour |
| --- | --- |
| A12 | The chooser offers one "#name" per distinct (concept name, concept id) among the listed Records' assertions that have no target, no unit and are not the identity. The concept id must be valid and the name at most 1,024 bytes |
| A13 | Sorted by name (byte order), then by concept id; two concepts with one name give two buttons. At most 180 px tall, scrolling |
| A14 | Empty chooser: "No assertions without a target or unit in these Records. Add one in a Record Castle, then select it here." |
| A15 | Choosing re-sorts at once, closes the chooser, forgets the dragged order and clears the message. A choice no longer offered is ignored. "#name" keeps the name it had when chosen |

**Ordering**

| # | Behaviour |
| --- | --- |
| A16 | With no assertion chosen: the Protein's order |
| A17 | With one chosen: ascending by that assertion's quantity, compared exactly (3 = 3.0; 9007199254740992 < 9007199254740993); Records without it last; ties keep the Protein's order |
| A18 | Only that concept's assertions without a target count; those without a quantity are ignored |
| A19 | A dragged order applies on top of every new result: dragged Records in their dragged order, the others after them in sorted order |
| A20 | The dragged order is forgotten when the Protein changes or another assertion is chosen |
| A21 | Refusals that block the whole list and hide Renumber: "Identity assertions cannot be numbered"; "Choose an assertion without units for numbering"; "A Record has multiple quantities for this assertion; resolve them before numbering"; "Invalid assertion quantity" |

**A row**

| # | Behaviour |
| --- | --- |
| A22 | "↕", the position "N.", the title as a button, and, with an assertion chosen, "#name: value" or "#name: —"; at least 36 px tall |
| A23 | The title is the Record's head; without a head, its id (an empty head stays blank) |
| A24 | Values keep every digit and their scale ("3.0", "-2.5", "9007199254740993") |
| A25 | A press and release on a row without moving 5 px, or Enter or Space on its focused title, opens that Record's full view |
| A26 | Titles are reached with Tab |

**Pages and status**

| # | Behaviour |
| --- | --- |
| A27 | 100 rows per page; above 100, "Previous", "Next" and "Page n / m · N Records"; positions count across pages (page 2 starts at "101."). **changed** |
| A28 | The status shows the first that applies: "Renumbering k / N"; an ordering error; the last message; otherwise "<Protein status> · N Records" |
| A29 | Protein status values: "Stopped", "Connecting", "Live", "Loading", "Login required", "Connection closed", "Invalid Record rows", "Saving", "Saved", or the backend's warnings joined with "; " |

**Dragging to reorder**

| # | Behaviour |
| --- | --- |
| A30 | Press anywhere on a row and move 5 px: the row under the pointer shows a 3 px line at its top (drop before) or bottom (drop after, from its middle down) |
| A31 | Releasing moves the row there and shows "Order changed · Renumber to save"; nothing is saved. A drop in place changes nothing |
| A32 | Escape, the window losing focus or the pointer leaving it, or a cancel, ends the drag with no change |
| A33 | No drag while renumbering. A row drag never moves the view, pans the canvas or draws an Area; it works the same in 3D |
| A34 | Reordering is pointer-only in the product. **changed**: also by keyboard (see the table below) |

**Renumbering**

| # | Behaviour |
| --- | --- |
| A35 | "Renumber N Records" (N = every row) appears when an assertion is chosen, the list is not empty and nothing blocks the order |
| A36 | It saves 1, 2, 3… in the displayed order (dragged order included) as the chosen assertion's quantity on every listed Record; a Record without the assertion gets one |
| A37 | Refusals: "Choose an assertion first"; "Run the Protein first"; "Wait for the Protein to load"; "The list changed; review it before renumbering"; "No Records to renumber"; "Renumbering is already in progress"; the current ordering error |
| A38 | One Record at a time, each waiting for its receipt; meanwhile "Renumbering k / N", controls frozen, results held back. **changed** |
| A39 | Success: "Renumbered N Records". A failure stops the run: "Stopped with k of N Records confirmed: <reason>"; confirmed ones stay numbered. **changed** |
| A40 | Backend reasons: "Unknown assertion", "Resolve duplicate assertions before numbering", "Identity assertions cannot be numbered", "Choose an assertion without units for numbering", "This assertion is not writable", "Assertion numbering starts at 1" |

**The rest**

| # | Behaviour |
| --- | --- |
| A41 | Saved with the workspace: its Protein, the chosen assertion (concept id and name), position, size and placement. Not saved: the dragged order, the page, the chooser, messages |
| A42 | A saved view with invalid settings is skipped on restore and reported in "Workspace restored with compatible items. …" as "Assertion Castles: N skipped (…)" |
| A43 | Closing the view ends its query and closes its Protein editor |
| A44 | The tutorial step "Record castles open" places one on the practice Cell; pointing it at personal data then gives "This view uses the isolated practice Cell. Close practice before choosing personal data." |
| A45 | Store entry: "Assertion Castle", "Order Protein records by an assertion quantity, then renumber them from 1.", "900 × 680"; placed at the view's centre with no assertion chosen |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| A27 | pages of 100 with Previous, Next and a page line; drags stop at the page edge | one continuous list: only rows in view exist; a drag scrolls the list near its edges and reaches any row; positions are 1…N | **changed** (`05u` #31) |
| A38, A39, A37 ("already in progress") | one save at a time, frozen controls, a progress count, "Stopped with k of N…" | every number appears at once (one edit per Record, shown at once); each refused Record shows its old value again with its reason in its row; the status counts "N renumbered · k refused" | **changed** (`05f` §8) |
| A37 ("Wait for the Protein to load", "The list changed…") | a whole-result freshness check | Renumber writes what is on screen; each edit is based on the Record's revision, so a stale write is refused by the backend and reverts | **changed** (`05f` §8) |
| A10, A17, A19 | each result re-sorted and the page rebuilt; results held back during a drag | row changes move only the rows that moved; a drag in progress is not disturbed | **changed** (`05f` §3–4) |
| A34 | pointer only | with a row focused, Alt+Up and Alt+Down move it one place, as a drop does | **changed** (X3: every action reachable from the keyboard) |
| A7, A25 | direct calls open the Protein editor and the full Record | named events "edit query" and "open Record" inside the boundary | **changed** (`05e` §10) |

## E. The assertion editor

Sources: `native/assertion_editor.rs`, `assertion_editor/{syntax,completion,preparation,tests}.rs`; its hosts
(`protein_area/rows.rs`, `record_layout.rs`, `record_creation*`, `area/creation.rs`); `protein_area/history.rs`
(undo); `save_feedback.rs`; `engine/src/record_change.rs`; `store/src/assertions`; the tutorial. No i18n keys, no
Laboratory case.

**Where it appears**

| # | Behaviour |
| --- | --- |
| E1 | In a Record card or full Record whose "Assertions" property is editable (saved mode: it shows and changes that Record's assertions); the full Record always has it |
| E2 | In a card it has its own section after title, slug and quantity, before the description; hidden when the card hides filled fields |
| E3 | Where not editable, a read-only text: one line per assertion, "#predicate: quantity → object" |
| E4 | In "Find or create a Record" and in an Area's "Record creation" defaults (draft mode: chips kept locally until the host uses them) |

**What it shows**

| # | Behaviour |
| --- | --- |
| E5 | A caption "Assertions"; a wrapping box (at least 36 px tall, 1 px accent border) holding one chip per assertion, then the text input, always last |
| E6 | The input: 16 px text, at least 100 px wide, grows in height with its text (from 28 px), never scrolls; up to 65,536 characters; line breaks allowed |
| E7 | Tooltip: "Assertions: #planned, #depends-on @project, #cost: 12.5 @unit. Enter adds; Tab completes."; accessible name "Assertions"; placeholder "#concept or #concept @slug" |
| E8 | Below the box: the suggestions (only while completing), then a notice line (hidden when empty) |

**A chip**

| # | Behaviour |
| --- | --- |
| E9 | Text: "#predicate", then " @target" (or the address in quotes, for a URI or anything with "/"), then ": quantity", then " @unit" |
| E10 | A name with whitespace or any of `,;:#@"^` is shown in quotes |
| E11 | Predicate: the concept's name, or its id; target: the Record's slug, or its id; unit: the concept's name, or its id. Renamed slugs and names update the chip live |
| E12 | Assertions without an id are not shown. Order: concept name, then target, then id. Identity and assignee assertions look like ordinary chips |
| E13 | Hovering a chip, or focusing its "×", shows an accent border and the "×" ("Remove this assertion") |
| E14 | Draft chips show the concept as typed; a concept taken from completion shows as "#c_…" |

**Typing assertions**

| # | Behaviour |
| --- | --- |
| E15 | Several assertions per entry, separated by ",", ";" or a line break |
| E16 | Each starts with a concept, `#name` (the "#" optional). A word starting with "@" or "^", or a lone ":", where a concept is expected: "Start with a concept, for example #depends-on @project" |
| E17 | An optional `^c_…` right after the concept pins the exact concept; invalid: "Choose a valid Concept identity" |
| E18 | An optional target: `@slug`, or a quoted address `"…"`; an address empty, over 8,192 bytes or with control characters: "Check the reference address"; an unfinished quote: "Finish the quoted reference". One target only |
| E19 | An optional `: quantity`: missing: "Enter a quantity after :"; not an exact decimal (optional "-", digits without leading zeros, optional "." and 1–18 decimals, no exponent): "Enter a decimal quantity after :". Kept exactly as typed |
| E20 | After the quantity an optional `@unit`; another word begins a new assertion ("12 kg" adds a concept "kg") |
| E21 | Names: 1–256 characters, no control characters; unquoted, no "#", "@" or ":": "Enter a concept or slug after # or @". Quoted terms allow spaces and those characters, with backslash escapes; unfinished: "Finish the quoted term". Unicode is kept |
| E22 | At most 40 per entry: "Add at most 40 assertions at a time". Nothing is dropped silently: "#", "@project", "#cost:", "#cost: NaN", "#cost: 2 @", "#planned @project @other" are refused |

**Completion**

| # | Behaviour |
| --- | --- |
| E23 | Suggestions appear while the input or the list has focus and the caret is inside a word (words split at whitespace, ",", ";", ":" outside quotes); a word starting with "^", a digit or "-" gets none |
| E24 | An "@" word in target position suggests Record slugs; anything else suggests concepts (a concept word, a bare word, or an "@" after a quantity: a unit) |
| E25 | Matching: the text from the word start to the caret, without "#", "@" and quotes, trimmed, normalised (NFC) and lower-cased, found anywhere in the slug or name, the Record's title, or the concept's alternative terms. "#" or "@" alone lists everything; Records without a slug and concepts without a name are never offered |
| E26 | At most 12: exact matches first, then prefix matches, then alphabetical. A Record reads "@slug · Title" ("@slug · slug · r_…" without a title); a concept "#name · <original name> · c_…" |
| E27 | The first is highlighted; Down and Up move the highlight, stopping at the ends; it returns to the first when the text, caret or results change |
| E28 | Tab or Enter (no modifiers) takes the highlighted one; a click takes any. Only the current word (and one space after it) is replaced, by the suggestion and a space; the caret goes after it and focus stays in the input |
| E29 | Inserted: a concept as "#name ^c_…", a Record as "@slug", a unit as "@name" |
| E30 | Escape hides the suggestions until the text changes; they also stay hidden after one is taken, until the next change. None while disabled, composing or pasting; they disappear when focus leaves the input and the list. At most 220 px tall, scrolling |

**Adding**

| # | Behaviour |
| --- | --- |
| E31 | Enter (no modifiers, no suggestions shown, not composing) adds what was typed; Shift+Enter inserts a line break (a separator) |
| E32 | A syntax error goes to the notice and the text stays; an empty input does nothing; when accepted, the notice clears and the input empties |
| E33 | Saved mode: saved one at a time in typed order; each chip appears when the Record's next update arrives. **changed** |
| E34 | Saving the same concept and target again changes that assertion's quantity or unit instead of adding another; with neither given, nothing changes |
| E35 | Unknown concept: "Unknown assertion"; an ambiguous name: "`<name>` names several concepts (…); choose a Concept identity". The editor creates no concepts |
| E36 | A refusal shows its reason in the notice; the refused and the unsent assertions return to the input as text, followed by what was typed meanwhile. **changed** |
| E37 | Other reasons: "Unknown assertion unit", "This assertion is not writable", "A relative reference needs this Record's declaring document", and the Area's ("Record is no longer available in this Area", "Wait for pending changes", "The Cell connection is unavailable. Your draft is kept; refresh before saving.", "Protein Area is closed") |
| E38 | One change at a time: while one is pending, Enter and "×" do nothing. **changed** |
| E39 | Draft mode: chips are added locally, at most 40 in all: "Add at most 40 assertions" |

**Removing and undo**

| # | Behaviour |
| --- | --- |
| E40 | "×" on a chip (click, or Enter or Space when focused). Draft mode: gone at once. Saved mode: the chip goes when the Record's next update arrives; a refusal shows in the notice. **changed** |
| E41 | Saved mode: with focus inside the editor but not in the text, Ctrl+Z undoes the last confirmed add (removes it) or remove (adds it back); Ctrl+Shift+Z redoes. A refused undo keeps the step |

**Use by host forms**

| # | Behaviour |
| --- | --- |
| E42 | Record creation and Area defaults take the chips plus whatever parses in the input; a syntax error blocks with its message; while composing or pasting: "Finish editing assertions before creating the Record" |
| E43 | In Record creation the typed assertions narrow the "find" matches (a Record matches when one of its assertions has the concept, target, quantity and unit typed) |
| E44 | While a Record is being created ("Creating…") the input is disabled |
| E45 | Area defaults: "Save creation defaults" → "Creation defaults saved"; invalid (over 128, empty concept, a part over 4,096 bytes): "Use a file origin from Sync Castle and valid Assertions" |

**The rest**

| # | Behaviour |
| --- | --- |
| E46 | Save state on the box's border: unsaved while the input holds text or a change is pending; after 10 s the warning colour; after a refusal the error colour until the text is cleared. **changed** |
| E47 | The editor saves nothing with the workspace (unsent text and draft chips are lost); closing its card or form ends its queries |
| E48 | Tutorial "Assertions and identity": "Add the concept practice-note and a relation to a second sample Record. Choose practice-note as the main identity. Inspect the saved Assertions on the sample." |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| E33, E38, E40 | a chip appears or leaves only after the backend confirms; one change at a time, Enter and "×" silently ignored meanwhile | a chip appears or leaves at once; changes overlap; a refusal brings the chip back (or removes the added one) with its reason in the notice | **changed** (`05f` §8) |
| E36 | the refused and every unsent assertion return as text | only the refused assertion returns to the input as text, with its reason | **changed** |
| E46 | a pending change counts as unsaved, with a 10 s warning | only text not yet submitted is unsaved; the border's warning after 10 s stays for that text | **changed** |
| E23–E30 | every editor holds every Record and every concept, filtered locally | completions come from a query of at most 12 rows, re-issued as the text changes, the older one cancelled | **changed** (`05k` "Assertion editor") |
| E11 | names resolved on the client from those full catalogues | the Record's assertion rows carry the resolved names; a rename is one patch | **changed** (`05f` §3) |
| E47 | editors in off-screen cards keep two unlimited queries | queries pause while hidden and end with the editor | **changed** (`05e` §11) |

## N. Notifications

Sources: `native/notifications.rs`, `notifications/{ui,tests}.rs` (seven Laboratory cases); the backend's log
`utils/src/diagnostics.rs` and its journal `diagnostics/journal.rs`; `canvas_controls*` (the bell's toolbar);
`edit_mode.rs`, `information.rs`, `instinct/practice/work.rs`; i18n keys `Notifications`, `CloseNotifications`,
`NoNotificationsShort`, `DeleteNotifications`, `CloseToast`, `DeleteNotification`, `OpenInformation`; the tutorial.

**The bell**

| # | Behaviour |
| --- | --- |
| N1 | Every canvas has a bell button in its corner toolbar (bottom-left), directly before the edit-mode button; the toolbar shows on hover or focus, in edit mode, or when "always show" is set, and hides 1 s after the pointer leaves |
| N2 | The bell is icon-only; its tooltip and accessible name are "Notifications" with no notices and "Notifications (N)" with N |
| N3 | From one notice up, a round badge on its top-right corner shows N (ink background, surface-coloured number, 11 px on a 40 px bell); clicks pass through it; no badge at zero |
| N4 | The badge counts every kept notice (up to 64), not unread ones: only deleting lowers it. There is no read state |
| N5 | A click opens the panel; another closes it |

**The panel**

| # | Behaviour |
| --- | --- |
| N6 | Opening the panel closes edit mode; opening edit mode closes the panel |
| N7 | It sits 16 px from the right edge and 12 px from the top; its bottom stays 8 px above the bell. Width 420 px by default (the theme's panel width, 280–1,200), at most 94 % of the canvas; above toasts, the toolbar and the edit panel |
| N8 | Heading "Notifications" and a button "Close notifications" |
| N9 | On opening, focus moves to "Close notifications"; Tab cycles inside the panel only; Escape (no modifiers) closes it and focus returns to the bell |
| N10 | Closing the panel (button, Escape or bell) keeps every notice |
| N11 | No notices: "No notifications." |
| N12 | Otherwise a button "Delete all notifications", then one card per notice, newest first; the list scrolls |
| N13 | While open, the whole list is rebuilt on every change and focus inside it jumps to the panel. **changed** |
| N14 | "Delete all notifications" deletes every notice and its toast; the panel stays open with "No notifications."; the badge goes |

**A card in the panel**

| # | Behaviour |
| --- | --- |
| N15 | The message (wrapping); the source is never shown |
| N16 | One line of advice chosen from the source and message (N50–N59) |
| N17 | An update notice (source "cell::update_available") shows "Open Information" instead of advice; it opens edit mode at Information, which closes the panel |
| N18 | "Seen N times" when reported more than once |
| N19 | A button "Delete notification" deletes the notice and its toast (no confirmation, no undo) |
| N20 | The time last seen is kept and saved but never shown |

**Toasts**

| # | Behaviour |
| --- | --- |
| N21 | A toast appears for every new notice and every repeat |
| N22 | Notices already present when the interface starts (restored history, early start-up reports) do not toast; one reported again after the start does |
| N23 | The stack sits 16 px from the left and 64 px from the bottom, 376 px wide (at most 94 %), 8 px apart, oldest at the top, newest at the bottom; it grows to 60 % of the height, then scrolls |
| N24 | Toasts stay until closed or deleted: no timeout, no fade, no limit but the 64 notices kept |
| N25 | A toast shows the message, "Open Information" for update notices, "Seen N times" when repeated, and a button "Close notification toast"; no advice line |
| N26 | Closing a toast removes only the toast: the notice stays in the panel, the badge and the saved history |
| N27 | A closed toast returns only when its notice repeats, not on other arrivals |
| N28 | On a repeat, the toast shows the new count and goes to the bottom of the stack. **changed** |
| N29 | Toasts never take focus or open edit mode; one arriving while the edit panel is open appears below it and survives its closing |
| N30 | Closing a focused toast moves focus to the open panel, otherwise to the canvas (the hidden toolbar is not forced open) |
| N31 | Each toast is a polite live status region named by its message, so screen readers announce it |
| N32 | A toast goes when its notice is deleted or drops out of the 64 |
| N33 | With several canvases, each has its own bell, panel and stack; every toast appears on each; closing one closes all copies. **changed** |

**What is kept**

| # | Behaviour |
| --- | --- |
| N34 | At most 64 notices; a 65th drops the oldest |
| N35 | A notice is a source (cut to 128 bytes) and a message (cut to 2,048 bytes), cut at a character boundary |
| N36 | The same source and message is the same notice: its count goes up, its time is updated, it becomes the newest |
| N37 | Deleting is permanent |
| N38 | History survives restarts (`notifications.json` in the data directory), one history for all workspaces; restored notices keep their order and counts and show in the panel and the badge |
| N39 | Notices from earlier in this start go after the restored ones; over 64, the oldest drop |
| N40 | Saved about 250 ms after a change (a burst is one write), only when something changed, atomically, readable by the owner only; flushed when Lince closes |
| N41 | Closing toasts never changes the saved history; deleting does, and survives a restart |
| N42 | A saved file that is not a regular file, over 256 KiB or with invalid entries is kept untouched and nothing is saved this session: "Could not open notification history. Existing history has been kept: {error}" ("Notification history is not a regular file", "… is too large", "… has invalid entries") |
| N43 | A failed save: "Could not save notifications. They remain available in this session: {error}", once per distinct failure; a later save recovers |

**Where notices come from**

| # | Behaviour |
| --- | --- |
| N44 | Any part of Lince reports a (source, message) pair; only the message is shown |
| N45 | Warnings and errors of Lince's own crates become notices (source: the module path; message: "message: error"; other fields dropped) |
| N46 | A lost connection to the local Cell: "The connection to this Cell stopped. Your drafts are still here." (source "interface::connection"), one notice per disconnect however many views are open |
| N47 | A new version: "Lince {version} is available. Open Information to update.", once per update |
| N48 | Notices can come from any thread; each wakes the idle interface |
| N49 | About 130 places report notices (workspaces, Records, Areas, canvas, desktop, topology, practice, shortcuts, sync, the backend's log) |

**The advice line (panel only; the first rule that matches)** — rules N50 and N52 test the message as written;
the others test the lower-cased "source message".

| # | Behaviour |
| --- | --- |
| N50 | Source "lince::owner-backup" and a message starting "Encrypted owner backup saved." → "Keep the backup file and its passphrase. Restoring this file in Lince is still being implemented." |
| N51 | "no space" or "disk full" → "Try this: free some disk space, then reopen Lince." |
| N52 | A message starting "Workspace restored with compatible items." and containing "Saving is enabled." → "You can keep working. The skipped items remain in the saved original." |
| N53 | "permission denied" or "read-only" → "Try this: check that your account can write to the folder named above, then reopen Lince." |
| N54 | "tray" → "You can keep using Lince. Enable a system tray in your desktop if you want its tray icon." |
| N55 | "malformed", "invalid" or "decode" → "Try this: keep a copy of the affected data and reopen Lince. If it happens again, share this message when reporting the problem." |
| N56 | "connection to this cell" or "interface::connection" → "Try this: open the Configuration Sand and choose Refresh to reconnect to this Cell. Keep any text whose save was not confirmed until you check its Record." |
| N57 | "connection", "peer", "discovery" or "sync" → "Try this: check your network and that the other Cell is running. If the connection stays unavailable, reopen Lince." |
| N58 | "save", "write" or "storage" → "Try this: check free disk space and access to the data folder. Keep Lince open and copy any unsaved text before restarting." |
| N59 | Anything else → "Try this: repeat the action. If it keeps failing, keep a copy of your text and share this message when reporting the problem." |

**The rest**

| # | Behaviour |
| --- | --- |
| N60 | Tutorial lesson "Notifications": "Inspect sample feedback" posts "The prepared sample action was confirmed." and opens the panel (done when the notice exists and the panel is open); "Dismiss sample feedback" is done when it is deleted ("Open the sample feedback first, or Skip." if it never existed); leaving the lesson deletes the sample notice and closes the panel if the lesson opened it |
| N61 | Named actions the tutorial and inspection see: open, toggle and close the panel, close a toast, delete one, delete all |
| N62 | Laboratory runs use a private log: tests never touch the user's notices |
| N63 | Idle: nothing is created and toasts are untouched |
| N64 | Translated (English, Portuguese): the heading, "Close notifications", "No notifications.", "Delete all notifications", "Close notification toast", "Delete notification", "Open Information"; English only: the bell's name with its count, "Seen N times", the advice lines |
| N65 | Absent: sound, system notifications, severity or colour, grouping or filtering, read state, copying, visible times, settings of its own |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| N23, N33 | a stack per canvas, toasts copied on every canvas | one stack in a screen-space layer, placed by the Stage; a toast is built while shown and released when closed | **changed** (`05ac` §4) |
| N12, N13 | every card exists; each change rebuilds the list and moves focus | one continuous list: only cards in view exist; a change inserts, updates or removes one card; focus and scroll stay | **changed** (`05u` #31, `05f` §4) |
| N28 | a repeat destroys its toast and makes a new one at the bottom | a repeat re-uses its toast: only its count changes and it moves to the bottom; a closed toast comes back | **changed** (`05ac` §4: "nothing is rebuilt but its count") |
| N2–N4, N7 | label, badge and anchoring re-checked every frame | changed only when the log or the layout changes | **changed** (nothing runs while idle) |
| N44–N48, N6, N17, N60 | about 130 direct calls; the tutorial and edit mode call into the panel | notices arrive on the ordered lane from the backend's log; opening Information, edit mode and the tutorial use named events | **changed** (`05f` §1, `05e` §10) |

## C. The calendar

Sources: `native/calendar.rs`, `calendar/{ui,ui/presentation,picker,projection,persistence,tests}.rs` (nine
Laboratory cases); `presentation-models/src/calendar.rs`; the backend's Calendar query (`protein/src/calendar`,
`projection.rs`) and date helpers (`nucleus/src/projection/window.rs`, `schedule.rs`); `scoped_events.rs`;
`protein_area*` (the date fields and the Area it reads); the store entry, deletion, recovery and custom Castles; the
tutorial and handbook. It has no i18n keys: every label is English.

**What it shows**

| # | Behaviour |
| --- | --- |
| C1 | A component window, 840 × 680 by default; what does not fit is clipped |
| C2 | Header: "‹" "{year}" "›" "‹" "{month}" "›" "×", named "Previous year", "Choose year", "Next year", "Previous month", "Choose month", "Next month", "Close calendar" |
| C3 | Every control is a button at least 28 × 28 with a one-line label; its tooltip is its accessible name; rows of controls wrap when narrow |
| C4 | Second row: "Start: yyyy-mm-dd" and "End: yyyy-mm-dd" (the date replaces the placeholder), "×", "Protein" and the time zone's name (e.g. "UTC"), named "Select Start date", "Select End date", "Clear selected period", "Choose a Protein Spawn Area", "Choose the timezone for projected dates" |
| C5 | Weekdays "Mon" … "Sun": weeks start on Monday; month names "January" … "December" in English |
| C6 | A grid of 6 weeks × 7 days: always 42 cells in 6 equal rows filling the height; cells before the 1st and after the last day are empty |
| C7 | Today's cell reads "24 •"; today is the computer's local date, whatever the calendar's zone |
| C8 | After a refused action an error line appears under the second row; the next accepted action clears it |
| C9 | With an Area linked, a footer "{state} · {N} Records · {zone}", e.g. "Live · 12 Records · UTC"; its tooltip "{hidden} without a valid date or period. Results follow the Protein Area's filters and row limit." |
| C10 | A linked Area that cannot be found: "Protein Area unavailable", and no entries |
| C11 | While a chooser (year, month, zone, Protein) is open it replaces the weekdays, grid and footer, with "×" ("Close selector") under its choices; one chooser at a time |

**Its data**

| # | Behaviour |
| --- | --- |
| C12 | Entries come from one chosen Protein Area on the same canvas and workspace |
| C13 | For an Area on this device, the calendar runs its own live query: the Area's filters, order and row limit, restricted to the shown month (local midnight to local midnight in the calendar's zone), plus Karma projections. The Area must hold a Record query without aggregation |
| C14 | For an Area reading another Organ: the Area's own rows, never projections |
| C15 | Until its own query answers, and after it fails, the month shows the Area's own rows. **changed** |
| C16 | A Record with a start and a due date appears on every day from start to due, inclusive; with only one of them, on that day |
| C17 | A Record with neither date, an unreadable date, or a start after its due date is not drawn and counts in "{hidden}" |
| C18 | A date is "YYYY-MM-DD", used as written, or an RFC 3339 timestamp with an offset, placed on its date in the calendar's zone. Years 1–9999, exact zero-padding ("2026-2-01", "2026-02-29", "0000-01-01", "2026-13-01" are unreadable); timestamps at most 64 bytes and not before 1970-01-01T00:00Z |
| C19 | A Record whose dates miss the month is neither shown nor counted |
| C20 | Projected entries: a Karma rule's forecast occurrences for Records the Area matches, on their forecast days; quantity filters apply to the projected quantity; an occurrence that already made a real Record is not shown again |
| C21 | Projections exist only for a month that ends after now and at most 366 days ahead: otherwise "Projection incomplete: past-window" or "… budget"; a filter other than quantity comparisons, uid, Record, kind, slug, text contains or Organ gives "… unsupported-filter". Dated Records still show |
| C22 | Footer state with its own query: "Projection updating", "Projection ready", or "Projection incomplete: {reason}" (budget, external-effects, rule-failure, unavailable-runtime, past-window, unsupported-filter, unsupported-unit, unavailable), or the backend's refusal; otherwise the Area's status ("Connecting", "Live", "Loading", "Stopped", "Login required", "Invalid Record rows", "Connection closed", …) |
| C23 | "{N} Records" is the number of rows in the Area's result, not the number placed in the month. **changed** |
| C24 | The month is live: changing a Record's dates, deleting it, or pausing a Karma rule updates it; an identical answer changes nothing |
| C25 | Months before January 1970 or after about 6429 can be shown, but the backend refuses their query; the footer shows the refusal |

**A day cell**

| # | Behaviour |
| --- | --- |
| C26 | The day number is a button the width of the cell, named "Select 2026-09-12" |
| C27 | Days inside the selected period have the accent background; with only a start or only an end set, that day alone |
| C28 | Up to 3 entries under the number (C34); each a full-width button at least 18 px high |
| C29 | An entry reads the Record's head, or its id; a projected one "{title} · {quantity} projected" |
| C30 | An entry's name: "{title}\n{start} – {end}\nScheduled work"; for a projected one the last line is "Projected from Karma; may change when your data changes." |
| C31 | A Record spanning several days has an entry in each of those days within the month |
| C32 | Clicking an entry opens that Record's full view at the canvas centre (a projected entry opens the Record it came from) |
| C33 | Entries keep the answer's order (dated Records in the Area's order, then projections); a Record listed twice shows twice |

**Pages**

| # | Behaviour |
| --- | --- |
| C34 | 3 entries per day per page, the page shared by all days; when the fullest day has more than 3, the footer adds "‹" ("Previous records"), "1 / 4" and "›" ("More records"). **changed** |
| C35 | The page stays in range when data shrinks and returns to the first on any month or year change; with 10,000 Records in a month every page is reachable and only the current page is built. **changed** |

**Navigating**

| # | Behaviour |
| --- | --- |
| C36 | The arrows by the month move one month; the ones by the year move 12 months |
| C37 | Limited to January 0001 – December 9999; a year step near an end stops at the end month ("Next year" from May 9999 shows December 9999) |
| C38 | The wheel over the calendar changes months: down is next, up is previous, one line one month; touchpad pixels add up at 60 px per month, keeping the remainder; at most 12 months per wheel event. The canvas does not pan or zoom from it; a purely horizontal scroll passes through |
| C39 | The month name opens a chooser "January" … "December"; picking one shows that month |
| C40 | The year opens a chooser of 12 years from the shown year; "‹" ("Earlier years") and "›" ("Later years") move by 12 within 1–9999 (the last page is 9988–9999); picking a year keeps the month |
| C41 | Any month change closes an open chooser |
| C42 | A new calendar opens on the current month |
| C43 | No shortcuts of its own; every control is reached with Tab and pressed with Enter or Space |

**Selecting a period**

| # | Behaviour |
| --- | --- |
| C44 | "Start: …" and "End: …" choose which end a day click sets; the chosen one has the accent background; it does not move from Start to End by itself |
| C45 | A day click sets the chosen end to that day. Refusals: "Start is after end", "End is before start" (start = end is allowed), "Choose a valid date" |
| C46 | "×" ("Clear selected period") clears both ends |
| C47 | Each accepted day click emits "Date selected" with "YYYY-MM-DD", even when the date did not change |
| C48 | The period changes no Record; it is the calendar's own state, saved with the workspace |

**Time zone**

| # | Behaviour |
| --- | --- |
| C49 | The zone button opens a chooser: "Timezone, for example America/Sao_Paulo or UTC", a text field (at least 260 px) holding the current zone, and "Apply" ("Use this timezone") |
| C50 | "Apply" trims the text and needs an exact IANA name ("UTC" yes, "utc" no); a refusal shows "unknown Calendar timezone", the chooser stays open and the field returns to the current zone |
| C51 | A new calendar, and a saved one without a zone, use "UTC" |
| C52 | The zone sets the month's edges (local midnight; where midnight does not exist, the first existing minute within 3 hours; in a repeated hour, the earlier one) and the day a timestamp falls on |
| C53 | Changing the zone, month, year or the Area's query runs the query again |

**Protein Area**

| # | Behaviour |
| --- | --- |
| C54 | "Protein" opens a chooser: "None" ("Disconnect Protein Area"), then one button per Protein Area of this canvas and workspace, labelled with its name (default "Area of influence"), all named "Use this Protein Spawn Area" |
| C55 | Choosing an Area links it and turns on that Area's "calendar dates" (its own query then returns head, start and due dates); "None" unlinks and leaves the setting on. **changed** |
| C56 | With no Area linked: no entries, no footer, no message |
| C57 | The calendar's query stops while its workspace is not shown and starts again when shown; closing the calendar ends it |

**The date picker of a Record's date field**

| # | Behaviour |
| --- | --- |
| C58 | An editable start or due date field in a Record row has a "▦" button beside it, named "Choose start date" or "Choose due date" |
| C59 | It opens a 360 × 400 calendar popup with an accent border above other UI, 8 px below the field (or above it without room), aligned with its left edge, at least 8 px inside the window, following the field; hidden while its workspace is not active |
| C60 | One popup per Record row: opening it from either field reuses it and switches to that field; it shows that field's month, or the current month |
| C61 | It uses the computer's time zone, or "UTC" |
| C62 | The same header and month and year choosers; no Start/End/Clear/Protein/zone row, no entries, no footer; week rows at least 28 px, day buttons filling their cells |
| C63 | One button per date field: "Start: 2026-10-08", "End: 2026-10-23", "Start: yyyy-mm-dd" when empty, "Start: Invalid date" when unreadable; named "Choose Start date", "Choose End date"; the edited field's button has the accent background; switching field keeps the month |
| C64 | The row's start-to-due period is highlighted and follows what is typed in the fields |
| C65 | A day click writes the date into the edited field and saves it: an empty or date-only field gets "YYYY-MM-DD"; a timestamp keeps its local time on the new day, written as RFC 3339 with an offset; the Record's other work fields are kept |
| C66 | Refusals shown in the popup, the field unchanged: "End is before start", "Start is after end", "Wait for the date to finish saving", "Wait for this Record's dates to finish saving", "Finish editing the date first", "Date field is closed", "Record is unavailable", "This time occurs twice; choose an offset in Date / time", "This local time does not exist; choose another time in Date / time", "Unknown IANA timezone", and the field's format errors. **changed** |
| C67 | The popup's "Date selected" goes only to its own field; a field ignores "Date selected" from anything else |
| C68 | "×" ("Close calendar") closes it and gives the keyboard back to the field; clicking elsewhere does not close it; it closes by itself when its row or field goes away |
| C69 | It is not a canvas item (not saved, not in layouts or groups, not in custom Castles: "Select the source Castle or Area instead of its temporary editor or generated group."); the wheel does not change its month |

**Events and groups**

| # | Behaviour |
| --- | --- |
| C70 | "Date selected" reaches every listener of that name on the same canvas and workspace; the calendar itself hears no named event |
| C71 | In edit mode an item's menu has "Date events can leave this group. Click to keep them inside." / "Date events stay in this group. Click to let them leave."; with it on, "Date selected" from inside the group reaches only listeners inside it and listeners inside do not hear it from outside; inside an isolated balloon named events stay inside |

**The rest**

| # | Behaviour |
| --- | --- |
| C72 | Store entry: "Calendar", "Browse dates and plan Records.", "840 × 680"; places a new calendar (current month, "UTC", no Area) at the centre of the view |
| C73 | "×" ("Close calendar") asks "Delete 1 canvas item(s)?" — "The selected items and their local contents will be removed. Records in the database are kept." — "Cancel" / "Delete" (skipped when deletion confirmation is off) |
| C74 | Saved with the workspace: year, month, start, end, which end is being set, the Area link, the zone, position, size and placement. Not saved: the open chooser, the page, the error, popups |
| C75 | Invalid saved settings (bad dates, start after end, a link outside 1–128 bytes, an unknown zone, a non-positive size) restore in recovery: "Workspace restored with compatible items. Calendars: 1 skipped (item 1 has invalid settings or a missing owner)"; placed with invalid settings it opens as a new default calendar |
| C76 | A custom Castle holding a calendar includes its linked Area; each copy links to its own copy |
| C77 | A component pushed with kind "calendar" places a default calendar |
| C78 | Tutorial step "Open a dated sample": a calendar on October 2026 linked to an Area holding a note dated 2026-10-04 to 2026-10-05; done when that note's full view is open (opening it from the calendar counts) |
| C79 | In a suspended canvas the calendar ignores its controls and emits nothing |
| C80 | Idle frames rebuild nothing; a calendar whose workspace is hidden is not drawn and catches up when shown |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| C34, C35 | 3 entries per day per page, a month-wide pager | each day cell lists all its entries in a list that scrolls inside the cell (only entries in view exist); no pager | **changed** (`05u` #31) |
| C13, C15, C23, C24, C53 | each answer is the month's whole row set, compared and re-counted for 42 days; navigating drops the query and opens a new one, with the Area's rows standing in meanwhile | one live query with a date range: one Record's date change moves one entry between two cells; navigating changes the range; no stand-in rows; "{N} Records" counts the calendar's own result | **changed** (`05f` §3, `05aj` §3) |
| C55 | linking turns on a setting of the Area | the calendar asks for head, start and due in its own query; the Area is untouched | **changed** (`05e` §10: components do not reach into each other) |
| C65, C66 | one date save at a time per Record ("Wait for … to finish saving"); entries move with the next whole answer; a refusal shows on the Area | the date shows at once in the field and in every calendar; saves may overlap; the two "Wait…" refusals go; a refusal moves the entry back with its reason in the popup | **changed** (`05f` §8) |
| C7 | "•" moves only when something else redraws | one timer at local midnight moves "•" | **changed** (time-based change only) |
| C57, C59, C80 | per-frame checks; a calendar fully built whenever its workspace is shown | no per-frame work; built only while shown large enough; its query pauses while hidden | **changed** (`05e` §11) |
| C67, C71 | the popup hands its date to its field outside the event system; the group toggle is for "Date selected" only | the popup and its field form one boundary, so the popup's "Date selected" is an ordinary event only its field hears; a group boundary names any event | **changed** (`05e` §10) |
| C73 | the calendar's own "×" asks to delete the item | closing an item is the shell's (its frame and confirmation, `05ac` §6); the calendar has no "×" of its own | **changed** |

## T. Threads

Sources: `native/thread_castle.rs`, `thread_castle/{controls,message_view,transcript,composer_tools,mentions,
mentions/popup,mentions/links,integration,tests}.rs` (six Laboratory cases); what the composer pulls in
(`message_content/*`, `message_commands.rs`, `message_progress.rs`, `message_questions.rs`, `speech.rs`); the Fiote
thread controls (`fiote/session*`); the Record query (`protein_area*`, `protein/src/record_threads`); engine
messaging; i18n key `Message`; the handbook.

**Where it lives and what it shows**

| # | Behaviour |
| --- | --- |
| T1 | It is the "threads" field of a Record: in a Record's full view (520 × 640) and in any Record card whose layout includes threads (built when that section shows) |
| T2 | A framed section: heading "Threads" and a "+" button (named "+") |
| T3 | Status lines (the section's, each page's, each message's) hide when empty or "Saved", and are polite live statuses |
| T4 | A wrapping row of tabs, one per thread: an editable title (one line, up to 256 characters, 80–200 px wide) and a "×" button; the shown thread's tab has the accent background and is marked selected |
| T5 | Only the shown thread's page is visible: the title's save state, the page status, the call bar, "Older messages", the message list (80–360 px tall, scrolling) and the composer |

**Its data**

| # | Behaviour |
| --- | --- |
| T6 | The threads attached to the Record (thread Records with positive quantity), oldest first |
| T7 | Per thread, the newest 50 messages (message Records with positive quantity), oldest at the top; equal times ordered by id |
| T8 | Live: a changed field, thread or message reaches the view; an identical result changes nothing; at most one update per frame |
| T9 | A thread without an id is left out; without a title it reads "Thread". A message present twice shows once; messages and threads that leave the data leave the view (threads with their tabs) |
| T10 | Shown per message: body, author, content, plan, tool call, privacy and delivery; no time is shown |

**A message**

| # | Behaviour |
| --- | --- |
| T11 | An identity row: a 20 × 20 white square and the author's name — the message's author name, else the Organ's name when the Organ wrote it, else the author id, else "Unknown author" |
| T12 | Consecutive messages by one author show the identity row on the first only; deleting a message regroups the rest |
| T13 | The body, indented 28 px, as rich text (Markdown headings, emphasis, code, Mermaid diagrams); a `record:<id>` link opens that Record |
| T14 | The agent's plan, if any: "Agent plan · {state} · read-only", then lines such as "[Pending] Draft (Medium)" |
| T15 | Up to 16 content parts: text; references "{name}\nReference: {uri}" ("Open Record" for a `record:` one); attachments; questions; step lists; unreadable content: "Message contents are unavailable or use an unsupported format." |
| T16 | "Edit" ("Edit message") and "Delete" ("Delete message") on every message, the assistant's included; private messages have no "Edit" |
| T17 | Nothing visible marks a reply as writing or interrupted; screen readers hear nothing while it streams and the full text once when it stops. **changed** |

**Editing a message**

| # | Behaviour |
| --- | --- |
| T18 | "Edit" replaces the body with an editor (up to 65,536 characters) holding the keyboard; "Edit" again shows the edited text rendered |
| T19 | Edits save as you type, collaboratively: "Opening Record…", "Saving locally…", "Saved locally · syncing…" ("Waiting for origin…" for a remote Record), "Waiting to sync…", "Saved locally · waiting for connection…", "Reconnecting Record… Your draft is kept.", "Not saved: {error}. Your draft is kept.", "Disconnected: {message}. Your draft is kept."; "Saved" hides the line |
| T20 | While the editor is open, text arriving from elsewhere (a streamed reply) never overwrites unsaved edits; closed, the latest body shows |

**Deleting a message**

| # | Behaviour |
| --- | --- |
| T21 | "Delete" opens an inline confirmation "Delete this message Record?" with "Delete Record" and "Cancel"; for a private message: "Delete this retained Message on your devices? This cannot erase the other person's copy." |
| T22 | "Delete Record" shows "Deleting…" until answered; the message leaves when the data no longer holds it; a refusal reads "Not deleted: {error}" and keeps it. **changed** |

**Older messages and scrolling**

| # | Behaviour |
| --- | --- |
| T23 | "Older messages", shown only when the thread has more, asks for 50 more ("Loading older messages…", one request at a time); a wheel upwards within 32 px of the top does the same. **changed** |
| T24 | Refusals in the page status: "Thread connection is closed", "Thread is not attached to this Record", "Wait for pending changes", "Threads are not included", or the backend's error; the backend serves at most 2,000 messages per thread. **changed** |
| T25 | The list opens at the newest message; new content keeps it at the end only if it was at the end (within 2 px); older messages inserted above keep the visible ones in place |

**Tabs**

| # | Behaviour |
| --- | --- |
| T26 | "+" creates "Thread N" with the lowest N not taken by this Record's threads; "Creating thread…" meanwhile, further presses ignored. **changed** |
| T27 | The new thread becomes the shown one and its composer takes the keyboard; a refusal shows in the status line |
| T28 | Typing in a tab's title renames the thread, saved as you type (T19's states in the page's first status line); renames from elsewhere appear live |
| T29 | Giving a tab's title the keyboard (click or Tab) shows that thread; the first thread shows at the start; if the shown one leaves, the first remaining one shows |
| T30 | Switching threads keeps each thread's unsent text, attachments, open editors and loaded messages |
| T31 | Another component can ask for a conversation (opening a delegated conversation or a task): it shows when it arrives, its composer takes the keyboard; until then "The requested conversation is not available in this Fiote yet." |

**Deleting a thread**

| # | Behaviour |
| --- | --- |
| T32 | "×" opens a modal (50 % black backdrop): "Delete this thread?", "This removes the thread and its conversation from this Record.", "Cancel" (takes the keyboard; Escape cancels) and "Delete thread"; one dialog at a time |
| T33 | "Delete thread" shows "Deleting…"; on success the dialog closes and the tab leaves with the data; a refusal shows in the dialog, which stays; closing it returns the keyboard. **changed** |

**The composer**

| # | Behaviour |
| --- | --- |
| T34 | One row: "+" ("Message tools"), the message field and "↑" ("Send message") |
| T35 | The field: tooltip "Message · Enter to send · Shift+Enter for a new line · Type @ to link a Record, person or agent", named "Message", multiline, up to 65,536 characters; grows from 1 to 5 lines (32–160 px), then scrolls |
| T36 | Enter or keypad Enter sends; Shift+Enter inserts a line break; Enter does not send with Ctrl, Alt or Super held, on key repeat, or while an input method composes |
| T37 | A status under the row: "Sending…", then cleared or "Not sent: {error}"; one send at a time per composer, attached items locked meanwhile. **changed** |
| T38 | A blank message with nothing attached is not sent; text goes as typed (the backend trims it) |
| T39 | Refused while dictation runs ("Stop or cancel dictation before sending this message.") or files are loading ("Wait for the selected files to finish loading.") |
| T40 | On success the field is cleared only if it still holds the text sent (text typed meanwhile is kept), and attached items are cleared; on failure both stay |
| T41 | The sent message appears when the next result includes it. **changed** |
| T42 | In a Fiote's thread: "/login" at the start clears the field and opens the Fiote's connection setup; without a ready connection, Send only opens the setup and the text stays |
| T43 | In a Fiote's thread a message starts the assistant's turn: an empty reply by the agent appears, grows as it streams and ends finished or interrupted; mentioning a Fiote addresses it. Refusals: "Use at most 16 mentions in one message.", "More than one Fiote is named {name}. Mention its @slug or @Record identifier.", "Configure {name} in the Fiote Castle before mentioning it.", "{name} has a disabled connection. Enable it in the Fiote Castle.", "Mention one Fiote at a time so its reply has a clear recipient.", "Write a message of at most 64 KiB.", "This thread belongs to more than one enabled Fiote." |
| T44 | Engine refusals: "message body and Record references cannot both be empty", "New questions must wait for an answer.", "Choose a Person or Organ as the question responder." |

**Message tools**

| # | Behaviour |
| --- | --- |
| T45 | "+" opens a panel above the composer (up to 300 px, scrolling); it closes on "+", on Escape in the composer (the keyboard moves to "+"), or when the keyboard goes elsewhere; its expanded state is exposed; opening or closing keeps the unsent text |
| T46 | It holds: attaching, references, the step list, the question form, dictation, the attached items, Commands, Literal text and, for a Fiote, the session controls with Stop |

**Attaching**

| # | Behaviour |
| --- | --- |
| T47 | "Attach files" opens the system picker (several files); each a regular file, in all at most 4 MiB: "Choose a file.", "Choose a regular file.", "Choose files totaling at most 4 MiB per message." |
| T48 | Media type from the extension (png, jpg/jpeg, gif, webp, wav, mp3, ogg, flac, m4a, mp4/m4v, webm, mov, pdf, csv, json; txt, md, rs, py, js, ts, toml, yaml, yml as plain text; else application/octet-stream) |
| T49 | "Paste image" attaches the clipboard image as "pasted-image.png": "Clipboard unavailable.", "The clipboard image exceeds 16 million pixels.", "Clipboard image has no pixels.", "Clipboard image is not RGBA." |
| T50 | Files dropped on the message field while it has the keyboard are attached; elsewhere they go to the canvas; one pick, paste or drop at a time |
| T51 | "Reference local file" adds `file:///` references without contents; a field "Resource URL or Record UID" with "Add reference" (a Record id becomes `record:<id>`; the name is the first 512 characters) |
| T52 | Limits shown in the composer status: "Use at most 16 content parts per message.", "Message contents exceed 4 MiB.", "Attachments exceed the 4 MiB message limit.", "The attachment encoding is invalid.", "A text part exceeds 64 KiB.", "Choose a filename without a directory or control characters.", "The attachment media type is invalid.", "Use a named Record, file, or HTTP resource reference." |
| T53 | Attached items are listed in order: attachments as cards, others as "Question for {responder}: {prompt}", the step list's text, plain text, or "{name} · reference: {uri}", each with "Remove"; a text or JSON attachment also has "Convert this attachment to text" ("File snapshot: {name}\n{text}"; refusals "Choose a text attachment.", "Only text attachments can be converted.", "This attachment is not UTF-8 text.") |
| T54 | Private conversations offer only "Attach files" and "Paste image" |
| T55 | Dictation (from the speech component): "Dictation inserts editable text and never sends it", "Dictate", "Stop and transcribe", "Cancel dictation", "Speech settings", "Insert recognized text" |

**Mentions (not in private threads)**

| # | Behaviour |
| --- | --- |
| T56 | "@" opens a Record picker when it starts the text or follows a space, "(", "[" or "{", with only letters, digits, "-" or "_" up to the caret; never inside code, in "mail@host", inside a mention, while composing or sending, or without the keyboard in the field |
| T57 | It searches all Records by short name, title or id (case-insensitive substring): exact short name first, then those starting with the text, then by title and id; at most 12; "@" alone lists Records without a short name first. "Searching Records…", "No matching Records", "Record search is disconnected.", "Record search is busy. Try again." |
| T58 | Options read "@{short name, else id} · {title}"; the selected one starts with "› " and has an accent border; the list sits above the field (up to 260 px) and keeps the selection in view |
| T59 | Down and Up move the selection (wrapping); Enter takes it; Escape closes the picker for that text and caret; Enter with no options once the search finished closes it and sends |
| T60 | Taking an option replaces the word (and one following space) with "@{short name, else title, else id} "; the caret goes after it, nothing is sent, the field keeps the keyboard |
| T61 | A taken mention follows edits elsewhere; it is dropped when its own text changes or a letter, digit, "-" or "_" is typed right after it; it is underlined and focusable with Tab (a link "Open {text}", "Open Record"); a click or Enter opens the Record |
| T62 | On send each mention is written as `[{text}](record:{id})` with \ [ ] ` * _ < > ~ escaped; the field never shows this markup |

**Commands, literal text, step lists and questions (not in private threads)**

| # | Behaviour |
| --- | --- |
| T63 | "Commands" opens a list (up to 220 px) with a search ("Search commands · Tab or Enter inserts the first match") and "Selection only fills the draft. Sending an agent command can use tokens or tools."; entries "{name} · {target}" with "{description}\n{hint}": "login · Lince", "lock · Lince", then the agent's commands "{name} · Agent · {Fiote}" inserting "/agent:{name}"; at most 64 |
| T64 | Choosing an entry puts "{command} " in front of the text (replacing a leading "/word"), closes the list and turns literal text off |
| T65 | "Literal text: off" / "Literal text: on": on, the text is sent as a plain text part and "/login" is not a command |
| T66 | A step list field ("Step list · one step per line", up to 8,192 characters) and "Add step list": each non-blank line a pending, medium step; 1–64 steps of up to 2,048 bytes |
| T67 | In a message a step list shows "Step list · author can change status" and rows "{text} · {Pending|InProgress|Completed} · {Low|Medium|High}" with "Change status" (cycling); "Saving step…", then "Step saved" or the error. **changed** |
| T68 | "Question form": "Question"; "Who should answer? Use their Record's short name or identifier; me means yourself" (default "me"); "Field label"; "Choice options · one per line, only for choice fields"; "Field type" (Text, Number, Yes / no, One choice, Several choices); "Add required field"; fields "{label} · {type}" with "Remove field"; "Answers will be shared in this thread."; "Add question to draft"; at most 32 fields; "A question needs a prompt and one intended responder." |
| T69 | In a message a question shows its prompt and "For {responder id} · {state}"; while waiting a form with "Review your answers before submitting. They are shared with this thread.", "Submit answers", "Decline", "Cancel question"; then "Saving response…" and "Response saved" or the reason; expired: "This request expired. Ask for a new question." **changed** |

**Attachments in messages**

| # | Behaviour |
| --- | --- |
| T70 | A card "{name} · {media type} · {bytes} bytes" with "Preview / play", "Save attachment" and "Close preview / stop"; over 4 MiB or 24 pieces: not shown |
| T71 | "Loading attachment…" while fetched and verified; "The message source is disconnected.", "The attachment is unavailable or still syncing.", "Attachment chunk exceeds its size limit.", "Attachment contents are incomplete or changed.", "Invalid attachment." |
| T72 | Images up to 8,192 × 8,192 at most 480 px wide; WAV audio up to 2 minutes plays ("Audio playback supports WAV files up to two minutes.", "Playback ended."); text and JSON show their first 16,384 characters; other types: "Save this attachment to open it in an application that supports its format."; saving opens a dialog ("Save dialog closed.") |

**Tool calls and transcripts**

| # | Behaviour |
| --- | --- |
| T73 | A tool-call message shows its status (default "working") and preview, with "Show / hide tool transcript" ("Show / hide tool output and diff" with a diff) |
| T74 | The transcript starts closed; open: "Loading transcript…", then the latest 256 entries ("Showing the latest 256 transcript entries. Older entries remain in the thread."), "No output received yet." or "Transcript deleted or unavailable."; live while open; up to 260 px |
| T75 | "Delete transcript thread" opens the dialog of T32 for the transcript's thread |

**Fiote session controls and dashboard**

| # | Behaviour |
| --- | --- |
| T76 | In the tools panel: a status, "⋯" (details) and "Stop", visible only while the Fiote reports this thread running; Stop asks the Fiote to stop ("Session request completed." or the error). **changed** |
| T77 | While shown, the status reads "{task state} · {detail}", the agent's activity, "Fiote is working…", or nothing |
| T78 | Details: "View instructions and context", "Apply current instructions"; "Open agent tools" / "Close agent tools", "Copy MCP connection"; usage ("Reported usage · private to this account", up to 16 reports with tokens and cost); conversation choices ("Load conversation choices · no tokens", "Reset conversation choices to Fiote defaults", the agent's options as menus) |
| T79 | A Fiote's conversation pane: "Threads" with "New thread", the tab bar at most 112 px tall and scrolling; "No conversations yet. Start a thread to message this Fiote."; its task and chat session threads newest first; tabs titled by the task title (up to 210 px), running ones marked "Working" and first; "Open thread Record" and "Open task Record"; when the Fiote starts working its running thread shows unless the user picked a tab since; "Saved tool history" on finished messages |

**Private conversations**

| # | Behaviour |
| --- | --- |
| T80 | Field tooltip "Private message · Enter to send · Shift+Enter for a new line", up to 8,000 characters; no mentions, commands, literal text, step lists, questions, references or session controls; "@…" and "/…" are sent as typed |
| T81 | Authors named "You (private identity)", the peer's name, or "Anonymous participant" |
| T82 | "Review private delivery" and the delivery stage in the message's status: "The recipient saved this Message", "The recipient declined this Message", "Mailbox storage was confirmed. The recipient has not confirmed receipt", "Saved on this device; waiting for keys or mailbox delivery", "Delivery paused; review current device keys and permissions", "Delivery time ended; the retained Message is still available", "Delivery stopped; the retained Message is still available"; the delivery error follows |
| T83 | "Private conversations support finished messages with text and attached files. Shared Record references and replies to Messages require separate consent" |

**Drafts, calls and the rest**

| # | Behaviour |
| --- | --- |
| T84 | Each thread's unsent text and attached items are kept beside the workspace as they change and restored when its composer is built, after a restart too; sending clears them |
| T85 | At most 128 saved drafts ("128 message drafts are already saved. Send or clear a draft before saving more."); text up to 64 KiB ("Draft text exceeds 64 KiB."); oversized files are not restored ("Saved draft exceeds its size limit.", "Saved draft text exceeds its size limit."); "Draft could not be saved: {error}"; owner-only files |
| T86 | Each page has the call bar (section M) |
| T87 | Refusals for any change keep the draft: "Workspace is suspended", "Protein Area is closed", "The Cell connection is unavailable. Your draft is kept; refresh before saving.", "Record is no longer available in this Area", "Wait for pending changes", "Thread or message is not attached to this Record" |
| T88 | Accessible names: "Message", "Send message", "Message tools" (expanded state); buttons by caption; tabs with role Tab and a selected state; bodies are paragraphs named by their text; mentions are links "Open {text}" |
| T89 | Saved with the workspace: the Record view and the drafts (T84); not saved: the shown thread, loaded counts, scroll, open panels, literal text, the side fields |
| T90 | Closing the view ends its picker, transcript and attachment queries |
| T91 | The tutorial types "Hello from Instinct practice." into a conversation and sends it, then checks the message shows and the thread is open |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| T23, T24, T7 | pages of 50 by "Older messages" or a wheel near the top, one request at a time; every loaded message built; at most 2,000 | one continuous list with measured heights: only messages in view exist; older pages are asked for as the view nears the first loaded message and inserted above with the view kept in place; no button, no cap | **changed** (`05aa` A, `05e` §8) |
| T37, T41 | "Sending…" until the receipt, one send at a time; the message appears with the next result | the message appears at once marked "sending", confirmed by its receipt; sends may overlap; a refusal removes it and returns its text to the composer with the reason | **changed** (`05aa` A, `05f` §8) |
| T26 | "Creating thread…"; the tab appears with the next result | the tab appears at once; a refusal removes it with the reason | **changed** (`05f` §8) |
| T22, T33 | "Deleting…" and a dialog kept open until answered | the message or thread leaves at once; a refusal brings it back with the reason | **changed** (`05f` §8) |
| T67, T69 | "Saving step…", "Saving response…" | the new state shows at once; a refusal reverts with the reason | **changed** (`05f` §8) |
| T17, T76 | Stop appears only after a Fiote status reports the thread running; nothing marks an interrupted reply | Stop sits by the composer while a reply streams and shows "stopping" in the same turn; the reply keeps what arrived and is marked interrupted | **changed** (`05aa` "Stopping") |
| T8, T43 | each streamed change re-sends the whole Record (all threads and messages) | the reply's body grows by text operations, at most once per frame; one message patch each | **changed** (`05f` §3) |
| T57 | each "@" subscribes to every Record and filters locally | a search query of at most 12 rows, re-issued as the text changes, the older one cancelled | **changed** (`05k` "Mentions") |
| T74 | an open transcript is a whole-thread result republished as one text | a list of entries arriving as row changes | **changed** |
| T5, T30, T84 | every thread built at once with hidden pages; per-frame walks of composers and statuses; 1 s inspection while tools are open | only the shown page is built; nothing runs while idle; the session state arrives as a live row | **changed** (`05e` §11) |

## M. Communication: calls

Sources: `native/communication.rs`, `communication/calls.rs`, `communication/calls/tests.rs`; `thread_castle.rs`
(the call bar's place); `component_push.rs` (automatic calls); `engine/src/calls.rs`, `engine/src/groups.rs`;
`crates/media/src/native/*`; the tutorial. No Laboratory case.

The product's "Local media test" panel (`communication.rs`, shown only by `crates/sandbox/examples/media_probe.rs`)
is a developer probe that no item kind or menu reaches; it is not part of the product and is not carried over
(DECISIONS B-08).

**Where it lives**

| # | Behaviour |
| --- | --- |
| M1 | Every thread page (each tab, dashboards and social conversations included) has a call bar below the page status and above the messages; only in builds with native media (the shipped binary has it) |
| M2 | No item kind, menu entry or settings of its own; neither the bar nor the call window is saved with the workspace |
| M3 | Automation can open a "Call Castle": a Record view showing only head and threads, 520 × 640, in the "Backend components" area, and start a call (M60–M64) |

**The call bar**

| # | Behaviour |
| --- | --- |
| M4 | Buttons "Audio call", "Video call", "Share screen", "Join call", "Group…" |
| M5 | A status line: during a live call "Call available · Ana (Home), Bo (Work)" (participant and Organ names); otherwise empty |
| M6 | History: one line per finished call, up to 50, "Call · {started_by} · {started_at} · {m}m {s}s" ("Participant" without a name; the start time as RFC 3339); not on social conversations |
| M7 | The bar asks for the thread's call state every 3 s (hidden tabs included); errors are ignored. **changed** |
| M8 | A bar button opens the call window and remembers the intent (audio, video, screen, join; none for "Group…"); with a call window already open for any thread, the click does nothing. **changed** |

**The call window**

| # | Behaviour |
| --- | --- |
| M9 | One window for the whole interface, top-right (12 px in), 500 px wide, at most 92 % of the height, scrolling, above everything |
| M10 | Header "Thread call" and "Show / hide controls" (hiding all but the header and narrowing to 300 px; again restores 500 px) |
| M11 | A status line, first "Choose your person, then start or join. Sources start only when selected." |
| M12 | A row of Person buttons; "Audio call", "Video call", "Share screen", "Join call", "Leave", "End for everyone", "Close"; the participants text; "Microphone on", "Mute", "Camera on", "Camera off", "Choose screen", "Stop screen", "Share system audio", "Stop shared audio", "Volume 0%", "Volume 50%", "Volume 100%", "Select devices"; a device list; video tiles |
| M13 | Group section: "Choose Organs for a new group. Current Organs are selected. The current thread stays private; everyone accepts separately."; a field "New group name" (pre-filled "Group conversation", at most 4,096 characters); member rows; admission buttons; Organ buttons; "Create group invitation"; "Refresh membership"; "Licenses and credits" |
| M14 | Opening the window never starts the microphone, camera, screen or a device probe |
| M15 | On opening, membership (people, Organs, group) loads; if the request cannot be sent: "The Cell is disconnected" or "The Cell is busy" |
| M16 | For a thread on another Organ the window opens its own connection (30 s to connect): "Choose an Organ", "No Cell connection", "No live runtime"; later "Organ connection timed out", "Networking is disabled", the network error or "Connection closed", which stop the media |
| M17 | No shortcuts, focus not moved into it, statuses not announced; each button's name is its caption. **changed** |

**Choosing your Person**

| # | Behaviour |
| --- | --- |
| M18 | Signed in, only your own Person; otherwise every active Person by name, up to 256; the chosen one shows "✓ {name}"; none: "Create a Person in this Organ to join calls." |
| M19 | Changing Person while admission is pending: "Wait for call admission before changing your person"; during the call: "Leave the call before choosing another person" |
| M20 | Choosing a Person carries out the remembered intent at once |

**Starting and joining**

| # | Behaviour |
| --- | --- |
| M21 | "Audio call" joins with the microphone; "Video call" with microphone and the first camera; "Share screen" with the screen only; "Join call" with nothing on |
| M22 | Starting while the thread has a call joins it; simultaneous starts share one call |
| M23 | Refusals before asking: "Call admission is already in progress", "You are already in this call", "Choose your person first", "There is no active call"; while waiting "Joining…"; a refusal from the Cell replaces the status with its reason |
| M24 | Admitted but this device not listed: "The call did not admit this device"; once admitted, incoming audio plays on the default speaker at 100 % and the chosen sources start |
| M25 | At most 6 devices per call ("This call already has six devices"), one device per Person ("This person is already using another device"), 32 live calls per Cell ("This Cell has too many active calls") |

**In the call**

| # | Behaviour |
| --- | --- |
| M26 | The header reads "Call · mic on" or "Call · muted", then " · camera", " · screen", " · audio sharing" for what is on |
| M27 | Participants, you included: "{name} · {Organ} · " + "mic " or "muted " + "camera " + "screen " + "shared audio" + " · " + the connection state ("New", "Connecting", "Connected", "Disconnected", "Failed"; empty for yourself) |
| M28 | Source buttons switch the microphone, camera, shared audio and the incoming volume; before joining: "Join the call first"; every change is told to the Cell, so others see it |
| M29 | Video tiles, 210 × 120 with a caption "You · camera", "You · screen", "{name} · camera", "{name} · screen" or "Participant": one per source that is on, showing the newest frame; audio has no tile |
| M30 | Sent video at most 10 frames/s per source; camera at most 640 px wide (320 px above 3 devices), screen 1,280 px; bit rates shared by the other devices; camera mode above 1920 × 1080: "Choose a camera mode at or below 1920 × 1080" |
| M31 | A failing source is switched off with its reason ("Audio capture permission was denied", "The audio device was removed; select another device", "Audio capture stopped; select the source again", "Camera access was denied", "The selected camera is unavailable", "Choose system or application audio", "Choose another application's audio"); speaker failures: "Speaker interrupted: {error}", "The selected speaker is unavailable", "The selected speaker does not support 48 kHz playback", "Unsupported speaker format" |
| M32 | A dropped peer connection is offered again after 3 s |
| M33 | The window renews with the Cell every second; a device that drops out: "The call ended or this device lost admission"; no answer for 30 s: "The coordinator has been unreachable for 30 seconds. The call stopped."; media not renewed for 30 s: "Media stopped. Join again to reconnect." ("Join call" reconnects); a refused renewal stops the media with the reason |
| M34 | Media errors: "Call media controls are busy or stopped", "Calls support at most six devices", "Signal from a device outside the call", "Unexpected media offer", "Call controls stopped receiving events" |

**Screen sharing and devices**

| # | Behaviour |
| --- | --- |
| M35 | One shared screen per call: "Someone is already sharing a screen" |
| M36 | Without a system picker (X11, Windows) "Choose screen" opens the device list ("Select a screen from the device list"); elsewhere the screen is reserved with the Cell first and the system picker starts once it confirms; choosing or stopping a screen cancels a pending reservation; no known call: "Join first" |
| M37 | Picker messages: "Screen sharing was cancelled or interrupted"; no frame for 30 s: "Screen selection timed out; choose a screen again"; capture at 10 frames/s |
| M38 | "Select devices" starts a probe for as long as the window is open, listing "Microphone: {name}", "Speaker: {name}", "Camera: {name}", "Screen: {name}", "Application audio: {name}" (at most 128, never Lince itself), rebuilt as devices change; a device button switches that source (joined only; "Invalid application"); a failed listing leaves the list empty. **changed** |
| M39 | While the call's microphone or the probe is on, dictation and assistant listening refuse to start ("Close the call preview or stop its microphone before dictating.", "Stop the call microphone before checking assistant input.", …) and running ones stop ("Dictation cancelled because a call started using the microphone.", …) |

**Leaving, ending, closing**

| # | Behaviour |
| --- | --- |
| M40 | "Leave" stops the media at once, removes the tiles, resets the sources, then tells the Cell |
| M41 | "End for everyone" does the same, then the Cell ends it for all; only the Person who started it may ("Only the person who started this call can end it for everyone"); no known call: "There is no active call"; never joined: "Join this call before sending controls" |
| M42 | When the last device leaves or is dropped, the call ends and a "Call" Record is saved in the thread (starter, Organ, start time, duration), which then shows in every bar's history |
| M43 | "Close" is refused while admission is pending ("Wait for admission, then leave or close the call") or in the call ("Leave the call before closing its controls"); otherwise the window and probe close and late replies are ignored |
| M44 | Closing the Record view or thread neither ends the call nor closes the window |
| M45 | A request without a reply is forgotten after 10 s, with no message. **changed** |

**Groups**

| # | Behaviour |
| --- | --- |
| M46 | Organ buttons: contacts that are not blocked, have an address and are readable, only if you may create Records, up to 256; "✓ {name}" when selected; at most 5, initially the thread's current Organs |
| M47 | "Create group invitation" sends the name and the Organs: "Give the group a title of at most 256 bytes", "Choose one to five other Organs", "Start this Cell's network before inviting Organs", "Only an existing contact can be introduced", "A blocked Organ cannot be invited"; success: "New group created. Open it after the other Organs accept; join it separately." and the group's Record opens |
| M48 | For a group, one row per member: "{name} · accepted", "· invited", "· removed"; "Remove from group" for the creator only ("Only the conversation creator can remove another Organ") |
| M49 | Per Person "Admit {name}" or "Revoke admission for {name}"; in a group only admitted Persons may join ("Your Organ must admit this person to the group") |
| M50 | "Refresh membership" reloads, as does every group change; before it loads: "Membership is loading". **changed** |

**Automatic calls**

| # | Behaviour |
| --- | --- |
| M51 | A Karma "show component" consequence can show a Record in "call" mode with an automatic call (thread, Person, audio by default or video), checked first: "Automatic calling requires Record mode call", "Choose a thread and Person for the automatic call", "A call cannot use another person's identity", "Choose an active Person for the automatic call", "The call thread is not attached to this Record", "Your Organ must admit this Person to the group" |
| M52 | On arrival the Call Castle appears and the window opens with that Person chosen, "Starting call…"; then membership loads and audio or video starts |
| M53 | Failures become notifications (source "interface::components"): "Close or leave the current call before starting another automatic call", "The Cell is disconnected", "The Cell could not load call membership", "Call controls are unavailable", "Automatic calls require native media support"; in the window "The configured Person cannot join this call" |
| M54 | The same push again while starting or in the call does nothing; after the call ended or was refused, it starts again in the same window; restoring a workspace with the Call Castle starts nothing |

**Busy, refusals, network, credits**

| # | Behaviour |
| --- | --- |
| M55 | "The Cell is disconnected", "The Cell is busy; try again" ("The Cell is busy" for membership and groups); the Cell queues up to 64 call requests, then "Call controls are busy; try again" |
| M56 | Refusals from the Cell shown as sent ("This thread is unavailable", "Network unavailable", "Start this Cell's network to make calls", "Choose an active person", "The call has ended", "This call has ended; join the current call explicitly", "The recipient has left", …) |
| M57 | Network settings from the environment (STUN and TURN servers, relay-only, credentials and expiry) with their errors ("Relay-only calls require a configured TURN server", "Invalid STUN server", "TURN credentials are missing, invalid, or expired", …); secrets never appear in messages |
| M58 | "Licenses and credits" toggles a 240 px list of 17 media attributions, then Lince's own |
| M59 | Tutorial lesson "Calls and screen sharing": "Find the call controls" is done when the prepared conversation's thread is open; nothing is captured |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| M7, M33 | each bar asks every 3 s, hidden tabs included; the window renews every second and the interface wakes every 50 ms in a call | call presence per thread arrives as a live row pushed by the coordinator; hidden bars ask for nothing; a renewal runs only while joined, on the backend's side | **changed** (nothing runs while idle) |
| M29 | tiles are images re-uploaded per frame | each tile is a surface sampling the newest decoded frame; Content runs only when someone joins, leaves or mutes | **changed** (`05aa` B) |
| M8 | a bar button does nothing while another window is open | it says so: "A call window is open for another thread" | **changed** (a refusal states its reason) |
| M45 | an unanswered request vanishes after 10 s silently | "No answer from the Cell" in the status | **changed** |
| M46, M48, M49, M50 | group changes wait for the Cell, then all membership reloads | Admit, Revoke, Remove and the Organ choice show at once and revert with their reason on refusal; "Membership is loading" goes | **changed** (`05f` §8) |
| M18, M38, M46 | up to 256 Person and Organ buttons, 128 application buttons in wrapping rows | each a continuous list where only rows in view exist | **changed** (`05u` #31) |
| M19, M23, M43 | "Joining…", "Wait for call admission…", "Wait for admission, then leave or close the call" | kept: admission is a negotiation with a remote coordinator, not a data edit | kept |
| M44 | the call outlives its view | kept: a call is a session, not a view; its window may hide | kept |
| M17 | statuses not announced | the status line is a polite live status | **changed** (X3) |

## O. The ontology

Sources: `native/ontology.rs`, `ontology/{ui,catalog,tests}.rs`; `dropdown.rs`; the backend it calls
(`engine/src/actions/dispatch/vocabulary.rs`, `engine/src/vocabulary.rs`, `engine/src/knowledge*`,
`store/src/{vocabulary,linguas,concepts}`, `protein/src/sources/vocabulary`); i18n keys `Ontology`, `OntologyHelp`,
`ConceptHierarchy`, `RecordAssertions`, `LoadingOntology`, `DefinitionNew` and the tab, field and button keys;
`sand_store.rs`, `workspace.rs`, `practice_cells.rs`; the tutorial and handbook. No Laboratory case of its own.

It has six tabs, not the four its help text names: Vocabularies (Linguas), Concepts and hierarchy, Record
assertions, Terms and translations, Record history, Knowledge sources.

**What it shows**

| # | Behaviour |
| --- | --- |
| O1 | Store entry "Ontology", "Manage Linguas, concepts, hierarchy and Record assertions.", "520 × 540"; placed at 520 × 540 |
| O2 | A frame titled "Ontology"; one row of buttons "Vocabularies", "Concepts and hierarchy", "Record assertions", "Terms and translations", "Record history", "Knowledge sources", "Refresh" (nothing marks the current tab) |
| O3 | A status line starting "Loading ontology…"; a scrolling area with the tab's controls and its list or results; "Previous" and "Next" always below it |
| O4 | It opens on "Vocabularies" with "Local" chosen; each chooser shows "Choose…" until its catalog has loaded |

**Its data**

| # | Behaviour |
| --- | --- |
| O5 | On opening, four live catalogs start: every Lingua, every Concept, every Record (id, head, slug, kind) and every active Assertion |
| O6 | "Live" once all four have arrived and nothing is pending; until then, and after a catalog error, every request is refused: "Wait for the ontology to load, or refresh after an error" |
| O7 | When the Records arrive and no Organ is chosen, the local Organ (slug "local-organ") is chosen |
| O8 | A catalog error shows the backend's message; that catalog counts as not loaded until "Refresh" |
| O9 | A lost connection: "The connection to this Cell stopped. Your drafts are still here."; catalogs unloaded, the pending request forgotten; nothing reloads by itself |
| O10 | "Refresh" starts the four catalogs again: "Refreshing…", then "Live" |
| O11 | Concept names are display names: they follow the terminology context, chosen wordings, personal terms and the display language |

**Choosers**

| # | Behaviour |
| --- | --- |
| O12 | Each chooser: a caption and a dropdown showing the chosen entry's title, or "Choose…" (nothing chosen, or the entry no longer exists); all named "Choose ontology entry", reporting expanded or collapsed; options named by their title |
| O13 | Options sorted by title (character code; ties by id); a title is the name, else a non-empty head, else the slug, else the id, else "Unnamed" |
| O14 | 30 options per page: "Previous choices", "1–30 of 123", "Next choices". **changed** |
| O15 | Organ choosers list Records of kind organ; "Object Record (optional for tags)" starts with "No object — tag", the default |
| O16 | Choosing closes the menu and returns focus to the chooser; Escape does the same; moving focus away closes it |
| O17 | A selection is shared by every tab using it (Vocabulary: Vocabularies, Concepts, Terms; Concept: Concepts, Assertions, Terms, Knowledge; Record: Assertions, History, Knowledge; Organ: Vocabularies, Knowledge) |
| O18 | Using a choice no longer in its catalog: "Choose an existing entry first" |
| O19 | Choosing a Vocabulary (on Vocabularies) or a Concept (on Concepts) fills "Name (for create or rename)"; a Concept on Terms fills "Definition (new Concept or new version)" with its latest definition and returns terms and definitions to their first page |
| O20 | Any change of data or view rebuilds every chooser and the list, closing an open menu. **changed** |

**Vocabularies (Linguas)**

| # | Behaviour |
| --- | --- |
| O21 | Chooser "Vocabulary", field "Name (for create or rename)", chooser "Organ (create or adopt into)", the note "New Vocabularies are private. Publish a saved collection to share it.", "Create", "Rename selected", "Delete selected" |
| O22 | The list, 30 per page by name: the name as a button that chooses it, "{visibility} · {n} concepts · {m} Organs" ("private" when unset; " · permanent" for Local), and "Organs: {names}" when adopted. **changed** |
| O23 | Built in: "Local" (private, permanent) and "Lince" (public, holding the concept "tópos") |
| O24 | "Create": a name of 1–256 characters ("Enter a name of 1–256 characters") without control characters ("Enter a term of 1–256 characters without control characters"); a private Vocabulary owned by and adopted into the chosen Organ, which this Cell must manage ("Choose an Organ managed by this Cell") |
| O25 | "Rename selected" renames a Vocabulary this Cell owns, Local included; otherwise "Change a Vocabulary at its owning Organ" |
| O26 | "Delete selected": Local is refused ("The local Lingua is permanent"); a Vocabulary that is any Concept's source is refused ("This Vocabulary is the source of retained Concepts. Remove adopted entries or retire their terms while preserving the source."); otherwise it and its memberships go |

**Publishing and packages**

| # | Behaviour |
| --- | --- |
| O27 | "Publish selected", "Inspect publication", "Adopt into Organ", "Withdraw publication"; a field "Published package (copy to share or paste to inspect)"; "Inspect pasted package", "Adopt pasted package", "Export shared translations", "Inspect translation package", "Add reviewed translations" |
| O28 | Each Vocabulary row lists up to 30 publications, newest first, as "Inspect publication {revision}" (" · withdrawn" when withdrawn) |
| O29 | "Publish selected" publishes at the shown revision ("Refresh the selected Vocabulary"; "The Vocabulary changed; inspect it again before publishing"); Local and Lince are refused ("Create a named Vocabulary to publish your collection; the private Local home and built-in Lince Vocabulary have reserved identities"); at most 256 Concepts and 4 MiB; publishing withdraws the previous publication and makes the Vocabulary public |
| O30 | Inspect, adopt and withdraw act on the newest active publication ("Choose a published Vocabulary"); withdrawing keeps the snapshot and earlier adoptions; with none active the Vocabulary returns to private |
| O31 | Adopting into the chosen Organ, with refusals ("This publication was withdrawn; already adopted meanings remain usable", "An imported package cannot claim this Cell's Vocabulary ownership", "The Vocabulary identity has a different owner", "The package changes a saved meaning; review its source update separately", "An imported meaning cannot claim a built-in Vocabulary", "The publication identity already has a different snapshot"); a Vocabulary new to this Cell arrives "shared" |
| O32 | "Inspect pasted package": at most 4 MiB, format 1, at most 256 Concepts each with a definition history ("A Vocabulary package can contain at most 4 MiB", "Invalid Vocabulary package: {detail}", "Invalid Vocabulary publication", "A publication needs a definition history for each distinct Concept") |
| O33 | A shown publication: "Publication: {name} · revision {r} · {n} Concepts", "Source Organ: {id}", then its meanings (original name, latest definition) 30 per page ("Previous published meanings" / "Next published meanings"); its JSON replaces the package field's text |
| O34 | "Export shared translations" puts the chosen Vocabulary's translation package in the field (at most 256 meanings, 4 MiB); "Inspect translation package" shows "Translation package: {n} meanings · {m} missing source meanings", each meaning's added terms and definition, and "Importing adds shared terms. Saved definitions and feature meanings keep their selected identities." |
| O35 | "Add reviewed translations" adds only missing shared terms, never preferred, with refusals ("Adopt the missing source meanings before importing their translations", "A translation package cannot change saved meaning definitions; inspect and adopt its Vocabulary separately", "A translated meaning can contain at most 512 shared terms", …) |
| O36 | The package field takes at most 4,096 typed or pasted characters (a longer paste is refused whole); text the component writes may be longer |

**Concepts and hierarchy**

| # | Behaviour |
| --- | --- |
| O37 | Choosers "Vocabulary" and "Concept"; field "Name (for create or rename)"; "Create", "Rename selected", "Delete selected"; "Include in Lingua", "Remove from Lingua"; chooser "Parent concept (selected concept is a…)"; "Connect parent", "Disconnect parent" |
| O38 | The list, 30 per page by name: the name as a button, then "Root concept · Linguas: {names}" or "Is a {parent names} · Linguas: {names}". **changed** |
| O39 | "Create": a name of 1–256 characters; the concept's source and first Vocabulary is the chosen one (owned by this Cell); it gets an empty first definition and a preferred term for all languages |
| O40 | "Rename selected" replaces the preferred shared term (concepts this Cell owns) |
| O41 | "Delete selected" is refused when a publication retains it ("This meaning is retained by a published snapshot; remove it from a collection instead") or anything uses it, retracted assertions included ("This concept is still used by Records, assertion history or other saved data. Remove it from a Lingua instead of deleting it."); otherwise it goes with its names, links and memberships |
| O42 | "Include in Lingua" adds the Concept to the Vocabulary (kept if already there); "Remove from Lingua" removes only that membership; both need a Vocabulary this Cell owns |
| O43 | "Connect parent" makes the Concept a kind of the parent; several parents allowed; a link to itself or a cycle is refused ("concept hierarchy must remain acyclic"); connecting again changes nothing |
| O44 | "Disconnect parent" removes the link, quietly when there was none |
| O45 | The hierarchy shows only each row's direct parents (no children, depth or tree); the parent chooser lists every concept, the concept itself included. **changed** |

**Record assertions**

| # | Behaviour |
| --- | --- |
| O46 | Choosers "Subject Record", "Predicate concept", "Object Record (optional for tags)"; "Assert" and "Set identity"; "Set identity uses only the subject and concept." |
| O47 | The list: every active assertion in the Cell, 30 per page in id order: "{subject} @{predicate}", plus " [{object}]" for a Record object; under it "{role} · definition version {n}" ("assertion" without a role); each with "Retract". Quantity, unit and address objects are not shown. **changed** |
| O48 | "Assert" makes a tag ("No object — tag") or a relation to the object, never a quantity or unit; backend warnings follow "Saved · " (e.g. "these 3 records form a loop: a -> b -> c") |
| O49 | "Set identity" makes the concept the subject's main identity |
| O50 | "Retract" on an assertion already gone: "This assertion is no longer available" |

**Terms and translations**

| # | Behaviour |
| --- | --- |
| O51 | Field "Terminology context" (shows "General"), "Use context", "Inspect my choices"; choosers "Source Vocabulary (Lingua)" and "Stable Concept"; fields "Term or original name" and "Language tag (en, pt-BR, art-x-ithkuil; empty for all languages)"; the note "Vocabulary wording can change independently. Choose the interface language in Configuration and restart Lince."; field "Definition (new Concept or new version)" |
| O52 | Buttons "Create a different meaning", "Save new definition version", "Inspect meaning and its uses", "Add alternative", "Edit selected term", "Remove selected term", "Toggle preferred term", "Toggle personal term", "Use this vocabulary language", "Use selected wording in this context", "Use my entered wording in this context", "Hide selected source term", "Show selected source term", "Restore original wording", "Use automatic wording" |
| O53 | Always shown: "New term: preferred" or "New term: alternative", followed by " · personal (signed-in Person)" or " · shared on this Lince" |
| O54 | For the chosen Concept: "Context: {context, else General} · displayed as {name}", "Source: #{original name} · {original language} · {concept id}" and the source definition; its definition versions newest first, 30 per page ("Definition version {n} · {time}", "Newer definitions" / "Older definitions"); "Saved location binding: accepted and used for new links", "… accepted" or "… unbound" |
| O55 | Its terms (shared and your personal ones, not retired, by language then name, 30 per page) as buttons "#{term} · {language, else all languages}" with " · preferred", " · personal", " · hidden in this context", " · selected"; pressing one selects it, fills the term and language fields and sets the two toggles |
| O56 | "Create a different meaning": a new concept in the chosen Vocabulary from the term, language and definition (1–16,384 bytes: "Describe the source meaning in 1–16384 bytes") |
| O57 | "Save new definition version": "Inspect the definition before revising it", "Describe the meaning in 1–16384 bytes", "The definition changed; refresh before saving"; unchanged text adds nothing; at most 256 versions ("This Concept has 256 definition versions; create a distinct meaning"); the definition field takes 4,096 characters |
| O58 | "Inspect meaning and its uses": "Origin Organ: {organ, else Lince or this Organ} · {n} visible uses" (" · more uses require a narrower search" beyond 4,096), up to 30 uses "{head} · {id}" ("Previous uses" / "More uses"), counting only Records you may read |
| O59 | "Add alternative": term 1–256 characters; language tag at most 63 characters of 1–8-character subtags ("Choose a language tag such as en, pt-BR or el-Latn, or leave it empty for all languages"), stored in lower case; duplicates refused ("This meaning already has that term in this language and scope"); at most 512 per scope; a preferred term replaces the earlier one; a personal term needs a signed-in Person ("Sign in as a Person to create personal terms") |
| O60 | "Edit selected term" ("Choose a term of the selected Concept", "Refresh the selected term", "The term changed; refresh before editing", "This personal term belongs to another Person", "Term unavailable"); "Remove selected term" retires it ("The term changed; refresh before removing it"), the name falling back to another term |
| O61 | Shared terms and definitions change only for concepts this Cell owns ("Change a Vocabulary at its owning Organ", "Concept source unavailable", "Vocabulary unavailable") |
| O62 | "Use this vocabulary language" sets the display language, per Person when signed in, otherwise for the whole Lince; an empty tag: "Choose a display language" |
| O63 | Contexts: names of at most 64 characters, at most 32 contexts; "Inspect my choices" fills the context field; wording choices ("Choose a visible term of this Concept", "Choose a Concept with a saved source meaning"; at most 4,096 per context); "Restore original wording"; "Use automatic wording"; hiding and showing shared source terms ("Choose a shared source term to hide or show"; at most 8,192 hidden per context) |
| O64 | "Feature meanings": 21 feature buttons (assignment, containment, thread, message, reply, reference, call, group, membership, operator, ancestry, agent, actor, person, organ, location, participant, tagging, call session, recording, transcript), "assignment" first; a line "{feature} · revision {r} · {n} accepted meanings · new controls write {concept id}"; "Preview accepting this meaning", "Preview writing this meaning", "Preview removing this meaning" ("Reviewed change: {n} existing Assertions · {k} incompatible · can apply"); "Apply reviewed feature change" with its refusals; at most 128 meanings per feature |

**Record history**

| # | Behaviour |
| --- | --- |
| O65 | Chooser "Record" and "Inspect content history"; before: "Choose a Record and inspect its saved content versions."; then "{n} saved content versions", newest first, 30 per page: "Version {n} · {time}", head, body, "Quantity: {mantissa} × 10^-{scale}" ("Newer versions" / "Older versions"); unreadable: "Record history unavailable"; another Record hides it until inspected again |

**Knowledge sources**

| # | Behaviour |
| --- | --- |
| O66 | A search field "Search local Records and selected knowledge sources"; "List sources", "Search selected sources", "Cancel loading", "Clear my temporary content"; a field for archives and packages; "Open local knowledge file", "Add offline source"; "Dump language (en, pt, ar, …)" (default "en"); imports of Wikidata JSON, Wikipedia XML, offline archives and portable knowledge; related item ids; meaning mapping ("Map as a predicate", "Map as a unit"); Organ and Record choosers; "Keep a reference Record", "Preview saving content", "Save reviewed content", "Read saved content offline", "Export knowledge with dependencies", "Review latest source changes", toggles "Title", "Content", "Claims", "Attribution", "Assets", "Accept selected source changes", "Create a separate local copy" |
| O67 | "Local Records": up to 30 Records whose head contains the search text (case ignored), "{head} · {id}", updating as you type (not while composing) |
| O68 | "Temporary storage: {n} of 33554432 bytes", up to 30 "Read cached: {title} · {revision}"; "List sources" lists "{name} · online source" / "· offline source" (" · selected"): "Example knowledge collection", "Wikidata (en)", "Wikidata (pt)", "Wikipedia (en/pt/es/ar/he/zh/ja/ru)" and installed archives (with "Remove offline source (saved Records stay available)"); up to 8 chosen, the example collection at start |
| O69 | Searching needs 1–8 sources and text of at most 256 bytes; it runs in the background ("Loading knowledge…", "Knowledge loaded", "Knowledge loading cancelled", "Knowledge source unavailable"; "consequence: Knowledge source timed out" after 20 s); at most 2 requests per Person and 16 in all; results per source ("results complete" / "more results available"), up to 30 titles that read the item, "More source results". **changed** |
| O70 | An item: title, "Source: {source} · revision {r} · {availability}", its URI, related items, attributions, meanings, "License: …"; content pages of at most 16,000 characters or 64 lines ("Earlier content" / "More content"); claims 30 per page with "Read complete statement {id}" |
| O71 | Keeping, previewing ("Save preview: {bytes} bytes · {n} required missing pieces · ready to save"), saving, offline reading, exporting, reviewing source changes ("Source update {saved} → {incoming}") and accepting or copying them, each with its refusals; file dialogs filtered to "Knowledge archives" (json, jsonl, xml); archive and dump limits (4 MiB, 256 items) |

**Every request, paging and the rest**

| # | Behaviour |
| --- | --- |
| O72 | Every backend request shows "Saving…" until answered; one at a time, everything else refused meanwhile ("Wait for the current change to finish"). **changed** |
| O73 | Success: "Saved", or "Saved · " and the warnings joined by " · "; all four catalogs reload and the status returns to "Live". **changed** |
| O74 | Refusals shown as sent, internal prefixes included ("store: encountered unexpected or invalid data: …", "consequence: …", "conflict: …", "forbidden: …"). **changed** |
| O75 | Field refusals: "Finish typing before saving" while composing, "Field is unavailable"; "No Cell connection", "The Cell is busy or disconnected. Retry when it is available." |
| O76 | A new entry is never selected after creating it; fields keep their text after a request, except the package and context fields |
| O77 | Switching tabs clears typed text, hides the result and returns to page 1 |
| O78 | "Previous" and "Next" page the list (Vocabularies, Concepts, Assertions, terms), stopping at the ends; the list header "{n} entries · page {p}" ("0 entries · page 1" when empty); rows without an id count but are not shown. **changed** |
| O79 | No search or filter over Linguas, concepts, terms, assertions or chooser options. **changed** |
| O80 | Saved with the workspace: only position, size, placement and appearance; restoring opens it fresh and loads at once; closing ends its four queries; several Ontologies are independent |
| O81 | In a tutorial sample it uses only the sample Cell; the lesson "Vocabulary and Ontology" opens it on "Concepts and hierarchy" with "nota-de-pratica → practice-note" / "sample-kind → choose note or practice-note", done when "practice-note" has a parent |
| O82 | Buttons and fields are named by their caption and reached with Tab; the status is not announced and the tabs are not a tab list. **changed** |
| O83 | In the Laboratory every change is refused: "Changes are unavailable in the Laboratory" |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| O14, O22, O38, O47, O55, O78, inner pages of O28, O33, O54, O58, O65, O69, O70 | pages of 30 with "{n} entries · page {p}", Previous and Next, "1–30 of 123" | continuous lists: only rows in view exist; the count stays as "{n} entries" | **changed** (`05u` #31) |
| O38, O45 | a flat alphabetical list with "Root concept" / "Is a …" | the concepts as a tree, indented by depth (`05k` "Ontology browser"); a concept with several parents appears under each, the later appearances marked "also under …" | **changed** |
| O72, O73 | "Saving…", one request at a time, every control refused meanwhile, a full reload after each success | edits show at once and revert with their reason on refusal; changes overlap; inspections are queries, not changes; the "Wait…" refusal goes | **changed** (`05f` §8) |
| O6 | every request refused until all four catalogs load | each list has its own readiness; nothing is refused for another list's sake | **changed** |
| O5, O9, O10, O73 | four whole-row-set catalogs (one holds every Record), all fetched again after every change; no recovery until "Refresh" | windowed queries answered with row changes; a lost connection resumes by itself | **changed** (`05f` §3) |
| O20 | every change rebuilds every chooser and list | only changed rows update; an open menu stays open | **changed** |
| O47 | every active assertion in the Cell | the chosen subject's assertions, with quantity and unit (all of them while no subject is chosen) | **changed** |
| O74 | internal prefixes in refusals | the plain reason | **changed** |
| O79 | no search | each list and chooser has a filter field that narrows its query | **changed** (a long list needs a way in) |
| O82 | one shared name for every chooser; the status silent; tabs not a tab list | each chooser named by its caption; the status a polite live status; the tabs a tab list with a selected state | **changed** (X3) |
| O69 | knowledge requests polled every 300 ms | a request's state arrives as a live row | **changed** (nothing runs while idle) |

---

## Status after round 1 (24 November)

What the protocol tests check (the stage double; the real Stage where noted), what is built but not yet
checked, and what is not built. "Shell or Program" marks lines that belong to the shell, the Program or the
backend (DECISIONS B-07).

| Component | Checked by tests | Built, not yet checked | Not built (remaining) | Shell, Program or backend |
| --- | --- | --- | --- | --- |
| N | N2–N6, N8–N12, N13 changed, N14–N19, N21–N23, N25–N28, N30, N32, N34, N36, N38, N50–N59, N63 (N5, N21, N63 also through the real Stage) | N20, N24, N29, N31 (polite live region), N33 changed, N65 | N60, N61 (tutorial operations), N64 (Portuguese labels) | N1, N7, N35, N37, N39–N49, N62 |
| A | A1–A7, A10, A12–A17, A19, A21–A25, A27 changed, A28, A31, A34 changed, A35, A36, A38, A39 changed | A11 (the same Record twice), A15 (choice ignored when gone), A18, A20, A26, A29, A30, A32 (a cancelled press; Escape does not end a drag), A33 (dragging: B-17, never compiled or run) | — | A8, A9, A37, A40–A45 |
| E | E3, E5, E7, E9, E11, E12, E15–E33 (E33 changed), E35, E36 changed, E38 changed, E40 changed | E8, E10, E13 ("×" always shown, B-18), E47 | E1, E2, E4 (hosting in cards and forms), E6 (multi-line input), E14, E39, E41–E46, E48 | E34, E37 |
| C | C2, C5–C7 (C7 changed), C9, C10, C13, C16, C17, C23 changed, C24, C26, C29, C31, C32, C36–C40, C42, C44–C51, C53, C54, C56 | C8, C11, C27, C28, C30, C33, C34/C35 changed, C41, C43 | C58–C69 (the date picker, B-23), C71's toggle | C1, C3, C12, C14, C15, C18–C22, C25, C52, C55, C57, C70, C72–C80 |
| T | T4–T7, T11, T12, T18, T21, T22 changed, T23 changed, T26 changed, T27, T29, T32, T33 changed, T34, T35, T37 changed, T41 changed, T43, T76 changed | T8, T9, T25, T28 (B-25), T38, T40 | T1–T3, T10, T13–T17, T19, T20, T24, T30, T31, T36, T39, T42, T44–T75, T77–T91 (B-27) | — |
| M | — | — | M1–M59: not built this round | M2, M3, M51–M54, M57 |
| O | O2, O3, O13, O17, O19, O21–O26, O37–O45 (O45 changed), O46–O49, O55, O57, O59, O60, O65, O79 changed (round 2) | O14 changed, O18, O38, O47 changed, O50, O54, O61, O62, O72 changed, O78 changed | O27–O36 (publishing, packages), O51 context fields, O58, O63, O64, O66–O71 (knowledge sources) | O1, O5–O11, O80, O81, O83 |

## Status after round 3 (27 November, running)

Rows changed since round 1; the rest of the round-1 table stands.

| Component | Checked by tests | Built, not yet checked | Not built (remaining) | Shell, Program or backend |
| --- | --- | --- | --- | --- |
| T | T4–T7, T11, T12, T16, T18, T21–T23 (changed), T26, T27, T29, T30, T32–T34, T35 (limits), T36, T37 changed, T38–T41, T43 (Stop), T45, T46 (except dictation), T51, T53, T54, T56–T60, T61 (as links under the field, B-34), T62, T63 (built-in commands), T64–T66, T67 changed, T68, T69 changed (decline), T70–T72 (text preview), T73–T75, T76 changed, T80–T82, T84, T85 (text limit), T88 (tabs), T91 (the operation) | T3, T8, T9, T13 (Markdown; Mermaid as code), T14, T15, T17 changed, T19, T20, T24, T25, T28, T31 (named events can ask), T44, T47, T48, T50 (drops on the field: the Stage's drop), T52, T55 (refused: no speech), T69 (submit, expiry), T72 (pictures), T83, T86 (call bar: section M), T87, T89, T90 | T49 (clipboard images), T55 (dictation), T63 (an agent's own commands: the Fiote's catalogue), T72 (audio and video playback), T76–T79 (the Fiote's session details and conversation pane: the Fiote Castle) | T42 ("/login" opens the Fiote's setup), T51 "Reference local file" (changed: the picker names no path, `05u` #40) |
| E | E41 (undo and redo), E39, E42, E43 (`entries`), E44, E14, E4 (draft mode) | E1, E2 (hosting: `editor::hosted` for the Record card and the full Record view, through the Program, B-45), E45 (the Area's creation defaults: its host) | E6 (multi-line input: Shift+Enter) | E48 (the lesson: its operation is reported) |
| N, C, O | N61 (the named operations; the tutorial may forbid them) | C78 ("open a dated Record"), O81 (the ontology's operations reported) | N64 (Portuguese labels) | N60 (the lesson's steps: the Program's lesson engine) |
| O | O28–O30, O33, O34 (export fills the field), O29 (reserved Local), O31 (adopting a package), O62, O63 (context, restore), O64 (preview and apply), O67–O71 (search, sources, item, keep) | O27 (the rest of the buttons: inspect pasted package, inspect and add translations), O32, O35, O36, O51, O56, O58 (its uses), O63 (the other wording choices) | O66 and O71's archives, imports, storage, previews and saving (B-49) | O31 (adopted into this Cell's Organ, B-48) |
| M | M1, M4, M5, M6, M8 changed, M9 (one window), M10 (header, show / hide), M11, M17 changed, M18, M46 changed, M47, M48 changed, M49 changed | M7 changed (presence as rows), M13 (the group name field), M15, M50 changed ("Refresh membership" re-issues) | M12 (sources, devices, tiles), M14, M16, M19–M45, M51–M54, M58 (media core, B-51) | M2, M3, M57 |
| C (picker) | C58, C60, C63, C65 changed, C66 (start after end), C40 (the picker's year chooser), C68 ("×") | C59 (placed by the Stage beside its control), C61, C62, C64, C67 changed (no event leaves the popup), C69 | — | C65 (a timestamp keeps its local time: the adapter's rule, B-52) |

## Status after round 4 (27 November): the adapter answers

Round 4 connects the round-3 boards to the backend in lince-interface (`crates/interface/src/adapter/boards*`, DECISIONS
B-53–B-61). "End to end" lines are checked through the adapter's own loop and a Cell, with the requests the
boards make (`adapter/boards/flow_tests.rs`); "against the Cell" lines by the adapter's computations and the
engine's actions in a temporary database (`adapter/boards/live_tests.rs`); the Content side of each is the
boards' own suites above.

| Component | End to end | Against the Cell | Answered, not yet checked | Still waiting |
| --- | --- | --- | --- | --- |
| T | T7 (the message list), T13/T61/T62 (a mention sent as a link and its Record named), T37 (a send with content parts), T71 (an attachment's bytes) | T6 (threads; T80's privacy), T14 (plan), T15 (parts), T57 (the mention search's ranking), T67 (a step's status written back), T73, T74 (tool call and transcript thread) | T69 (a question's answer: the engine checks the responder), T81 (private authors), T82 (delivery stages), T76 (Stop) | T49, T55, T63, T72 (audio, video), T77–T79 (as round 3) |
| N | N38 changed (a notice deleted leaves the log: the deletion was refused in lince-interface before round 4) | — | N34–N37 (served since round 2) | — |
| C | C13 (an entry moves when its Record's date is written), C65 (a timestamp keeps its time and offset, B-52, B-60) | C65 (the stored value) | — | — |
| M | — | M15, M18 (Persons, admission), M5–M6 (no live call, no history yet) | M7 changed (presence: general changes only, B-56), M46–M49 (writes: admit, revoke, remove; InviteGroup) | M12, M14, M16, M19–M45, M51–M54, M58 (media core) |
| O | — | O28–O30, O33 (publish, list, inspect, withdraw), O34 (export, preview), O54, O55 (definitions, terms; a term renamed), O58 (a meaning's origin), O63 (terminology), O64 (a feature, a reviewed change), O65 (history), O67–O70 (head search, sources, search, item), O45 changed (a parent link written) | O31, O32, O35, O36 (adopting, pasted packages, importing), O51, O62 (context, language), O56 (a new meaning), O71 (keep a reference), the term and Lingua deletions | O66's archives and imports (B-49) |
| C (picker) | — | — | B-61: a day for its host (Records' creation form), tested on the double | — |

After chunk 5e's Records lines (28 November; code only, never compiled): **E6** built (line breaks in the
input, B-63); **O66**, **O68** and **O71** built but for "Open local knowledge file" and meaning mapping
(B-64).
