# Parity lists of the Record components

What each Record component lets the user see and do, taken from today's product, as the list every rebuilt
component is checked against (`05ah` step 1). **What** a component can do comes from the product; **how** it does
it on the new core comes from the design (`crates/components/PORTING.md`, `05ah`, `05ai`). A behaviour
that is not on a list is not kept by accident and not dropped by accident: it is found now, or it is a
defect later.

**Sources.** For each component: its modules in `crates/interface/src/native/` (read for *what* only), its
tests, its Laboratory rules, its labels in `crates/i18n/src/lib.rs`, the backend rules and messages it
shows, and the places that register it, save its settings or call into it. Each section names its
sources. The lists were drafted on 27 November by six read-only agents of this workstream, one per
group of modules, and assembled here.

**Reading the lists.**

- Lines are numbered per component with a prefix, so tests can name them (`DECISIONS.md` RE-2): **RV** the
  full Record view, **RX** Record extensions, **RC** Record creation and search, **RL** the relation
  Castle, **PC** the Protein Castle, **DE** the description, **SV** the source view, **IF** information,
  **IN** inspection, **IR** the influence report.
- A line is behaviour only: what is shown (exact labels in quotes, as the product writes them), what the
  user can do, every limit, every message.
- **changed** marks a line where the new core does something different on purpose, with the design's
  default and its source. Each section ends with a table of its changed lines ("Where the new core would
  change what the user sees"), then its cross-references and open questions. Nothing is changed
  silently.
- The design's general defaults behind most changed lines: one continuous list instead of pages (`05u`
  #31); edits shown at once, a refusal bringing the old value back with its reason (`05f` §8); nothing
  running while idle — no polling, no per-frame checks (`04` principle 6); data as row changes, never
  whole row sets compared again (`05f` §3); a component built only while something shows it large enough, its
  queries paused while hidden (`05e` §11); components talking through named events inside a boundary (`05e`
  §10); every action reachable from the keyboard, every control with a role and a name (X3).

**The lists.**

| Component | Lines | Changed on the new core | Product sources (lines) |
| --- | --- | --- | --- |
| RV — the full Record view ("Record Castle") | 89 | edits shown at once with refusals in place; row changes; queries paused while hidden; windowed People query; work logs as one list; named events for openers and actions; a named disclosure | `record_view` (821, unreachable since 17 September), `record_presentation` (324), `full_record*` (1,183), and the shared Record card of `protein_area/record_layout.rs` |
| RX — Record extensions | 78 | one live reading instead of 3 s polling; applied values shown at once; continuous lists; a windowed picker; readings paused while hidden; named events | `record_extensions*` (3,743) |
| RC — Record creation and search ("Record Castle" store entry) | 80 | one windowed search query; row changes; creation shown at once; queries paused while hidden; named events; roles and names | `record_creation*` (2,244) |
| RL — the relation Castle | 77 | one membership instead of pages; row changes; rules as a demand change; nothing while hidden or idle | `relation_castle*` (2,504) |
| PC — the Protein Castle | 90 | a continuous results list; row changes; Save shown at once; queries paused while hidden; named events with the components it edits for | `protein_castle*` (2,341) |
| DE — the description | 83 | a virtual block list; no per-frame checks; row changes (no refetch of pictures while typing); drawings shown at once; named events; roles and names | `description*` without its shader part (about 3,340 of 11,422) |
| SV — the source view | 86 | one continuous outline; live card rows with changes shown at once; no per-frame checks; built only while shown; named events; roles and names | `source_view*` (2,997) |
| IF — information (edit panel) | 54 | sync activity pushed instead of polled every 3 s; history as one list; roles and names | `information*` (1,445) |
| IN — inspection (edit mode) | 46 | keyboard inspection; nothing running while idle; named events drawn | `inspection*` (1,323) |
| IR — the influence report (edit panel) | 36 | answered on request instead of re-evaluated every frame; roles and names | `influence_report*` (1,340) |

**Scope** (`DECISIONS.md`): message content (`native/message_content*`) is Boards' (RE-3); parts built by
another crate — Boards' assertion editor, threads and date picker, Elements' schedule editor and
dropdown, the work timer — are hosted through builders the Program installs with `World::set_ext`, never
through a dependency (RE-4); the canvas title cards of `native/record_view.rs`, unreachable in today's
product, are not carried over (RE-5).

---

## RV — the full Record view ("Record Castle")

Sources: the component's own files `native/record_view.rs` (821), `native/record_presentation.rs` (324), `native/full_record.rs` (677), `full_record/window.rs` (141), `full_record/window/{creation,tests}.rs` (132, 233). The Record card the view shows, read for behaviour only: `protein_area/rows.rs` (1,971), `protein_area/record_layout.rs` (1,571), `protein_area/model.rs` (291), `protein_area/availability.rs` (467) with `availability/presentation.rs` (247) and its tests `availability/{loading,recovery,creation,authentication}.rs` (373, 213, 337, 121), `protein_area/assignees.rs` (690) with `assignees/{presentation,preparation}.rs` (258, 179), `protein_area/property_actions.rs` (484), `protein_area/history.rs` (381), `protein_area/local.rs` (385, part), `protein_area/presentation.rs` (722) and the strings of `presentation/{ui,fields}.rs` (582, 682), parts of `protein_area.rs` (1,576), `protein_area/ui.rs` (1,158), `protein_area/preparation.rs` (199), `protein_area/rows/geometry.rs` (251) and the Laboratory list of `protein_area/tests.rs` (3,192); the field catalogue `protein-authority/src/query/record_schema.rs` (74); `save_feedback.rs` (303); parts of `record_binding.rs` (2,867). The arrangements: `component_push.rs` (313), `component_push/tests.rs` (716), `nucleus/src/component.rs` (187). Openers and hosted parts (call sites of `full_record::open`, `Open`, `open_in`, `open_fiote` in 25 modules, by grep): `record_creation.rs` (927), `description.rs` (682), `item_properties.rs` (293), `layout/desktop/inspection.rs` (104), `layout/desktop/opening/ui.rs` (426), `layout/desktop.rs` (2,094, part), `park/src/presentation/records/inspection.rs` (55), `fiote/session.rs` (1,739) and `fiote/session/management.rs` (916) (parts), `time_castle/events.rs` (487, part), `location.rs` (421), `map_castle.rs` (495), `visibility_castle.rs` (140), `trust_castle.rs` (1,292), `source_view.rs` (2,171), `schedule_editor.rs` (415), `capture.rs` (187), `castle_feed.rs` (357), `work_timer.rs` (566) (parts). Registration and saving: `sand_store.rs` (693), `edit_mode.rs` (3,116, the store groups), `app.rs` (319), `cell_bridge.rs` (1,471, the Records subscription), `operation.rs` (911) and `operation/incoming.rs` (239), `workspace.rs` (3,137), `workspace/recovery.rs` (731), `area.rs` (1,115), `area/editing.rs` (211), `deletion.rs` (515), `canvas_host/{apply,authoring,snapshot,area}.rs` (422, 1,755, 430, 167); the tutorial `instinct/practice/lessons.rs` (643) and `practice/src/practice.rs` (571); `laboratory/{catalogue,components}.rs` (102, 338). i18n: only `Saving` ("Saving…", used by the unreachable canvas cards below) and `ShortcutWindowRecord` ("Window properties"). Laboratory: five cases in `record_layout.rs` (`title_only_records_hide_properties_and_controls_until_opened`, `empty_fields_collapse_and_dates_share_a_row_without_replacing_editors`, `new_controls_follow_disclosure_and_title_never_has_an_inner_box`, `relation_records_keep_every_non_title_property_in_a_saved_accordion`, `fiote_castle_starts_in_conversations`), `every_builtin_store_component_has_a_safe_nonempty_preview` (`laboratory/components.rs`), the Protein Area's `relationship_and_work_log_controls_apply_backend_actions`, `clicking_any_property_reports_the_record_and_source_once`, `field_settings_retain_unchanged_wrapping_and_apply_real_changes`, and six cases in `record_view.rs` that only exercise the unreachable canvas cards. No handbook text outside `.lingua` files mentions the view (grep of `institute/`).

It is the form that shows one Record in full: a "Record Castle", an Area on the canvas holding one Record card, found by the Record's id or slug, with every editable property, its assertions, description, assignees, dates, work and threads, and a row of actions on the Record. Narrowed, the same view is the Record component that automation and compositions present (full, description, call), and with the Fiote flag it is the Fiote Castle. The card's shape (title, identity, filled properties, toolbar, accordion) is the product's shared Record card, also used by Protein Areas whose template is "Record Castle" and by the Relation Castle; the lines below are what the Record view shows with it.

**How it opens**

| # | Behaviour |
| --- | --- |
| RV1 | A reference opens it: a Record id ("r_…") is looked up by id, anything else by slug, a leading "#" ignored; a blank reference opens nothing |
| RV2 | Each opening places a new view at the centre of the current view on the active workspace, even when the same Record is already open; an unknown workspace or a position beyond ±1,000,000,000 opens nothing. **changed** |
| RV3 | Opened from: "Open Record" on a Protein Area row without the Record card layout; "Edit Record data…" (RV59); a title in the Assertion Castle (A25); a calendar entry (C32); a Map dot or the Map's Record list; "Open thread Record" and "Open task Record" (T79); "Open Record" under a message's Record reference; a description link to a slug (addresses, ".lingua#…", "#…", Record ids and links inside a Record card go to the source view); the source view's Record links; Records listed by the Organ Castle (local or the practice Cell) and the Trust Castle; Demeter's references; "Open attached Record" in Item properties; "Open the matching rule Record" in a window's opening preferences; a newly created call group; an Instinct import's "Inspect"; tutorial lessons; the Fiote's "Open Record". **changed** |
| RV4 | The "Window properties" command (unbound by default) opens the focused item's Record at the view centre; failures are notifications under "Window properties": "Focus an item with a Record to inspect its properties.", "The workspace is not ready.", "The current view position is unavailable.", "This item does not have a valid Record binding.", "The original workspace is unavailable."; a focused application window, or an item that is not a Record card (one with attached Record properties included), opens Item properties instead |
| RV5 | The Operation palette cannot open a Record: its "@slug" sets a Record's quantity to zero |

**Its frame and size**

| # | Behaviour |
| --- | --- |
| RV6 | An Area named "Record Castle", a 520 × 640 rectangle; its card is placed inside from the Area's top-left corner and moves with the Area as one group |
| RV7 | The card is 520 px wide, 12 px padding, 8 px between sections, on the surface colour; it grows with its content (content + 24 px + 8 px per further section, at least 48 px) up to 1,000 px, then scrolls inside |

**Its data**

| # | Behaviour |
| --- | --- |
| RV8 | One live query named "Record": Records with that id (or slug), no order, at most one, on the local Cell or the Record's Organ; it asks for the twelve properties of RV28 plus the Record's kind and Organ; the date, estimate and work-log fields add the Record's work data; threads come with at most 50 messages each |
| RV9 | Live: a change to the Record from anywhere shows in the view. **changed** |
| RV10 | A Record on another Organ asks for login when the Organ wants it: "Log in to this Record's Organ." with the login form; the location, trust and "Simulate" buttons are offered for local Records only |
| RV11 | A Record of kind "command" shows the Command Castle (its run controls and shell script) instead of the card |

**Loading, missing and refused** (a view opened by Record id; a view opened by slug has none of these and stays empty until a Record matches)

| # | Behaviour |
| --- | --- |
| RV12 | Before the first answer: "Loading Record…"; no editors exist yet |
| RV13 | The Record missing from an answer: "Record unavailable. It may have been deleted or access may have changed." followed by " Your draft is kept." once the card had loaded; the rest of the card hides, the keyboard leaves it and writes are refused; all of it, drafts included, returns with the Record |
| RV14 | The query not ready: its status cut to 1,024 bytes, then "." on first load or ". Your draft is kept." (for example "Permission denied.") |
| RV15 | An answer holding any other Record is refused as "Invalid Record rows"; the card and its drafts stay |
| RV16 | Otherwise, when the Record's text could not be saved, that failure message (cut to 1,024 bytes) |
| RV17 | "Refresh Record" under the message (hidden while refreshing or logging in) asks again: "Loading Record…", then the Record; changes in flight fail with "The Record is refreshing. Your draft is kept." and keep their text; one refresh at a time |

**The card's sections**

| # | Behaviour |
| --- | --- |
| RV18 | Top to bottom: the title, an identity row (slug, quantity), assertions, the filled properties, a toolbar, the accordion (closed), the description, "Record actions"; the Record's threads come last when it has any |
| RV19 | The title section has a 1 px accent line under it; the title field has no border and no inner box |
| RV20 | The toolbar: a 1 px accent line, the disclosure button "⌄" ("⌃" while open; tooltip "Show or hide properties"), a button "Title only" ("Show filled properties" in title-only; tooltip "Move filled properties into or out of the accordion"), another line. **changed** |
| RV21 | Filled properties other than the title, description, slug, quantity and assertions sit side by side and wrap; their row shows only when one of them is filled |
| RV22 | Empty means no value, blank text or an empty list; a quantity of 0 counts as empty; start and due count as one, filled when either is; the work timer is filled when the Record has work logs |
| RV23 | The closed accordion holds the empty properties, unseen; the disclosure button shows only when a property is empty or the card is title-only |
| RV24 | Opened, it shows four groups titled "Identity and description", "Planning", "Work", "Discussion" (16 px) and every property moves into its group, in this order: slug, quantity, assertions, description; assignees, start, due, estimate; work logs, work timer, time spent; threads. The title stays on top |
| RV25 | Title only: only the title shows; the other sections, the actions and the title's line hide; the toolbar appears at the top-right corner (8 px from the right, 4 px from the top) with only the disclosure button, while the pointer is over the card or the keyboard is in it (in a Relation Castle, only the keyboard). **changed** |
| RV26 | "Title only" switches to title-only and closes the accordion; "Show filled properties" switches back; the disclosure opens and closes the accordion in either mode |
| RV27 | A new card starts as the Area's setting says ("New Records: title only" or "New Records: show filled properties"; a Record Castle shows filled properties), accordion closed; each Record then keeps its own choice (RV82) |

**Its fields**

| # | Behaviour |
| --- | --- |
| RV28 | Twelve properties: "Title", "Description", "Slug", "Quantity", "Assertions", "Assignees", "Start", "Due", "Estimate (minutes)", "Work logs", "Work timer", "Threads and messages"; the Record's kind, time spent, running since, created and updated times, unit and facts are not shown |
| RV29 | Each field's tooltip is its name; a 13 px caption sits above slug, quantity, assignees, start, due, estimate and work timer |
| RV30 | In the filled row and the accordion a field takes at least 240 px (start, due), 280 px (work logs, work timer) or 140 px (others) and they share the width; the title, description, assertions and threads use the full width |
| RV31 | Title: editable text, line breaks allowed, at most 65,536 characters, growing downward |
| RV32 | Description: the Markdown editor, 280 px tall, opening in its rendered mode, 14 px text (480 px tall in a Shader Castle); a description shown display-only is rendered without the editor |
| RV33 | Slug, quantity, estimate, start and due: one line each, 16 px, not wrapping, at most 65,536 characters |
| RV34 | Slug is saved trimmed; emptying it removes the slug |
| RV35 | Quantity is saved as typed; the backend checks it |
| RV36 | Estimate: emptying it clears it; otherwise it must be a number: "Estimate must be a number", "Estimate must be finite" |
| RV37 | Start and due sit side by side; emptying one clears it; each has the "▦" date picker (C58–C69) and "Date / time" (SE) |
| RV38 | Assertions: the assertion editor (E1–E48) |
| RV39 | Assignees: a full-width button "Assignees ▾", or the assigned names joined by ", " followed by " ▾" |
| RV40 | It opens a floating picker 320 px wide (at most the window width minus 16 px) and at most 340 px tall, 4 px under the button and kept 8 px inside the window: a filter field (tooltip "Filter people; Enter selects, Escape closes") that takes the keyboard, then a list at most 280 px tall, scrolling |
| RV41 | The list: People (Records of kind person) by title, "[x] Name" when assigned, "[ ] Name" otherwise, "Unnamed person" without a title; the filter matches title and slug, ignoring case; at most 100 shown; "Loading people…", "No matching people". **changed** |
| RV42 | A click on a person, or Enter for the first one, assigns or unassigns them at once (adding or retracting the assignment meaning's assertion); the filter empties and keeps the keyboard; one change per person at a time; a refusal shows in the picker; without the meaning: "Assignment meaning unavailable; inspect feature meanings" |
| RV43 | The picker closes on Escape, a click outside it and its button, pressing the button again, opening another picker, or the workspace being switched; the keyboard returns to the button |
| RV44 | Work logs: "Previous work log" and "Next work log" around "N / M" ("New work log" past the last), then "Start" (tooltip "Timestamp with timezone, for example 2026-09-13T09:00:00-03:00"), "End" (tooltip "Timestamp with timezone; blank keeps this log running") and "Remove the selected work log". **changed** |
| RV45 | An existing log saves as it is edited; a new one is added on Enter or when the keyboard leaves its fields, once Start is an RFC 3339 timestamp; changing log with unsaved edits: "Wait for edits to save before changing pages"; also "Record is no longer available", "Choose a work log" |
| RV46 | Work timer: the work timer, fed by the Record's work logs |
| RV47 | Threads and messages: the thread view (T1–T91) |
| RV48 | A template column bound to a Record extension field shows that field (RX70) |

**Saving**

| # | Behaviour |
| --- | --- |
| RV49 | Fields save as they change: a change is sent as soon as no earlier change of that field waits, and the latest text follows; a refused value is not sent again until it changes. **changed** |
| RV50 | The title and description are edited collaboratively: typing shows at once, is kept locally and then synced; other people's cursors show in them; property changes also go through the local journal first |
| RV51 | Until the Record's text has opened, and when it may not be written or after a failure, typing and pasting in the title and description are ignored |
| RV52 | Save state is each field's border: unsaved, the warning colour after 10 s unsaved, the error colour after a refusal; the view has no status line. **changed** |
| RV53 | Refusals before sending: "Workspace is suspended", "Protein Area is closed", "The Cell connection is unavailable. Your draft is kept; refresh before saving.", "Record is no longer available in this Area", "Wait for pending changes" (64 waiting), "Action target differs from the bound Record". **changed** |
| RV54 | The view's status reads "Saving", then "Saved" or the warnings joined with "; ", or the error; while the Area's own edit panel is not open each status and refusal is also a notification (source "Protein Area"). **changed** |
| RV55 | Slug, quantity, estimate, dates and work-log fields never take an incoming value while they hold unsent text, a pending save, a composition or a paste; otherwise they follow the Record; the title and description merge other people's edits into the text being typed |
| RV56 | Ctrl+Z (⌘+Z) in slug, quantity, estimate, dates or a work-log field undoes its text (256 steps), Ctrl+Shift+Z redoes; with the keyboard in assertions, assignees or work logs, the last confirmed change there is undone or redone as a new change; a refused undo keeps its step; nothing while that field's change waits |

**Record actions**

| # | Behaviour |
| --- | --- |
| RV57 | A caption "Record actions" (16 px), then buttons that wrap |
| RV58 | Local Records: "Map", "Record visibility", "Saved place visibility", "Live location visibility", "Location and sharing", "View shared location"; a Person or Organ Record also "Inspect permitted Transfer experience"; then "Simulate" (the Simulation Castle on this Record). **changed** |
| RV59 | "Change presentation…", "Undo presentation" and "Edit Record data…" (another full view of this Record). **changed** |
| RV60 | "WGSL effect…" and "Extensions…" (an Extension Editor on this Record, RX1). **changed** |
| RV61 | The Record's source and related files (the source view's card) |
| RV62 | With the Area's delete setting on: "Delete this Record" (icon), which deletes the Record at once without asking; a refusal is the Area's status |
| RV63 | Any other control put on the card lands in this section |
| RV64 | A click anywhere on the card reports "Record clicked" with the Record and its source; nothing in the product listens. **changed** |

**Its arrangements**

| # | Behaviour |
| --- | --- |
| RV65 | Automation or a Fiote can present a Record as a component in three arrangements, each a 520 × 640 view: full (every field), description (title and description only), call (a "Call Castle": title and threads, which may start a call, M3) |
| RV66 | Presented components gather in an Area "Backend components" (2,200 × 1,600, growing to fit them), two per row 1,040 px apart, rows 740 px apart; a new component in the same slot replaces the old, the same one again keeps it, a closed one can be shown again |
| RV67 | The reference is 1–256 bytes, not blank, without control characters ("Choose a Record for the component"); an automatic call needs the call arrangement ("Automatic calling requires Record mode call") and a thread and Person ("Choose a thread and Person for the automatic call"); failures are notifications: "Invalid component slot", "No workspace is open", "Could not create the component area", "Could not show the Record Castle" |
| RV68 | A composition's Record part shows the same three arrangements (CC18) |
| RV69 | "Change presentation…" re-presents a card as "Title Sand", "Text Sand", "Description Castle" (title and description), "Task Castle" (title and due) or "Record Castle"; "Undo presentation" reverts it (20 steps) |

**The Fiote variant**

| # | Behaviour |
| --- | --- |
| RV70 | "Fiote Castle": an 880 × 660 view whose card is 880 × 660, local Records only, showing the Fiote's conversations and controls ("Manage Fiote", "New thread", T79) instead of the sections |
| RV71 | The store's "Fiote Castle" asks the local Organ for its Fiotes and shows the one it returns, where the view was when asked; failures remove the view and are notifications: "The local Organ is not connected.", "The local Organ is not available.", "The Organ did not return the new Record.", or the backend's message; a lost connection removes every view still waiting |
| RV72 | The Fiote's own commands reuse an open Fiote Castle of that Fiote on the active workspace, or open one; failure: "The requested conversation could not be opened." |

**Application windows**

| # | Behaviour |
| --- | --- |
| RV73 | A view of an application window's Record starts with a read-only header: "Application metadata · read only", "Title: …", "App ID: …" (each cut to 1,024 bytes), "Window: <state>" or "Window: closed or unavailable"; it follows the window's title and state without disturbing drafts or the keyboard |
| RV74 | Only a local view of that exact Record gets the header |
| RV75 | The window's Park panels follow it in "Record actions": opening preferences, capture, windowed fullscreen, compact groups, scratch |
| RV76 | The view is left out of a capture whenever its window is, and whenever the window it belongs to no longer matches |
| RV77 | A saved view still creating its window Record shows "Window Record creation is waiting for its original Park session." (or "Creating window Record…", or the failure with "Retry Record creation", once per failure) and has no query and no editors until the Record exists |

**Store**

| # | Behaviour |
| --- | --- |
| RV78 | In the store's "Castles", grouped with the Relation Castle: "Command Castle" ("Run a shell script with your normal shell environment, interact with its terminal and reopen recent runs.", "820 × 640"), "Fiote Castle" ("See your Fiotes, follow their work in Record threads, and configure their connections.", "880 × 660"), "Record Castle" ("Find a Record by its properties, or create one with the values you enter.", "560 × 680") |
| RV79 | "Record Castle" opens Record creation's "Find or create a Record" in a new stopped view (520 × 640) that shows the Record once found or created; "Command Castle" does the same for Commands; neither acts in the Laboratory, and a failure leaves no empty view |
| RV80 | Previews: a card titled "Untitled"; the Fiote preview shows "Manage Fiote", the Command preview "Run" and "Shell script" |

**Saved, restored, closed**

| # | Behaviour |
| --- | --- |
| RV81 | Saved with the workspace as an Area: name, rectangle, position, size, placement, the reference query, the field list and settings, the source and a window Record |
| RV82 | Saved per Record inside it: the title-only and accordion choices, a custom presentation (at most 32 field settings and 32 part styles), styles, a surface effect, material, light, and a room or a world placement (never both) |
| RV83 | Not saved: unsent slug, quantity, estimate and date text, open pickers, the message, the scroll position; collaborative title and description drafts survive in the local journal |
| RV84 | A restored view asks again; one with invalid settings is skipped and reported in "Workspace restored with compatible items. …" as "Areas: N skipped (…)"; at most 256 Areas |
| RV85 | Closing removes the view (the canvas's "Delete N canvas item(s)?", "Records in the database are kept."); its query ends and its Protein editor closes |
| RV86 | The canvas program refuses to replace or remove a view holding an unsaved draft: "Save the Record draft before replacing or removing its canvas placement." |
| RV87 | On a workspace not shown the card is not rebuilt, but its query stays live. **changed** |
| RV88 | With the Area's "Record selected listener: on", a Time Castle selection switches the view to that Record; with unsaved edits: "Save the current Record edits before selecting another occurrence." |
| RV89 | Tutorial: the practice operations "read a Record", "apply an assertion", "open Record views" and "read facts" open a view of the sample Record on the isolated practice Cell and are done when it is open; "open Record views" also opens an Assertion Castle, a Relation Castle and a view of a second Record; "open a dated Record" is done when the dated note's view is open (C78) |

**Not reachable in today's product (no lines).** `record_view.rs` would give every local Record a 232 × 176 card in the first workspace, three per row (252 px apart, rows 196 px apart), with a title field (two lines shown, no line breaks, at most 4,096 characters), a status line ("Saving…", "Waiting to send…", "Connection closed. Your draft is here; open Configuration and choose Refresh to reconnect.", "Saved", "Saved: <warnings>", "Not saved: <reason>", "Save was not confirmed. Your draft is still here."), "Open Record" and the location buttons; bad answers would keep cards and drafts and notify "Could not load Records. Existing Records and drafts have been kept: {message}" or "The Cell returned incomplete Records. Existing Records and drafts have been kept."; closing a card would hide its Record for good. Its plugin has not been registered since commit 66cf3507 (17 September 2026), so no product path shows these cards; only its six Laboratory cases run them. Saved "Record placements" from older workspaces are still read, checked ("Record placements: N skipped"), and written back unchanged, and a trashed workspace's placements are dropped (CF28). Proposed: not carried over, like B-08.

### Where the new core would change what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| RV49, RV52–RV54 | a field's change waits for its receipt before the next is sent; the field shows the value only as confirmed by the next answer; refusals colour the border and go to the Area status, or a toast when its panel is closed | the change shows at once, changes overlap; a refusal brings the old value back in that field with its reason beside it, no toast; the border's 10 s warning stays only for text not yet sent | **changed** (`05f` §8) |
| RV9 | each answer is the Record's whole row, compared with the last; every Area's settings are compared on every update | the view reads the Record's fields as row changes; a changed field updates its own row; nothing runs while nothing changes | **changed** (`05f` §3, `04` principle 6) |
| RV25 | the title-only toolbar is re-checked against hover and focus on every update | it shows on hover and focus events only | **changed** (`04` principle 6) |
| RV87 | a view on a hidden workspace is not rebuilt, but its query stays live and answers keep arriving | the view is built only while shown large enough; its query pauses while hidden; a closed accordion asks for nothing it would show | **changed** (`05e` §11) |
| RV41 | at most 100 matches, filtered locally from every Person | a windowed query of People, re-issued as the filter changes, in one continuous list | **changed** (`05u` #31, `05k`) |
| RV44 | one work log at a time with "Previous work log", "Next work log" and "N / M" | the Record's logs in one continuous list, a new log at its end | **changed** (`05u` #31) |
| RV20, RV25 | the disclosure is a "⌄"/"⌃" glyph named only by its tooltip | a button named "Show properties" / "Hide properties" carrying its expanded state, reached with Tab in every mode | **changed** (X3) |
| RV2, RV3, RV58–RV60 | openers call the view directly and always place a new one at the view centre; the actions call the Map, visibility, location, trust, simulation, presentation, shader and extension components directly | named events ("open Record", "edit extensions", "simulate", …) inside the boundary; the shell places what opens | **changed** (`05e` §10) |
| RV64 | "Record clicked" is sent to the whole application and nothing hears it | a named event "Record clicked" inside the boundary | **changed** (`05e` §10) |

### Cross-references

**Embedded from other components.** The assertion editor (Boards E1–E48); the "▦" date picker (Boards C58–C69); "Date / time" (controls SE); the thread view, its Fiote panes and the call bar (Boards T1–T91, T76–T79, M3, M60–M64); the description editor, its rendered mode and Records embedded in it (the description list); the source card (the source view list); Record extension fields and "Extensions…" (RX); "Find or create a Record" and its Command form (the Record creation list); the presentation editor behind "Change presentation…" (shared with the Protein Castle and Protein Areas); the login form and the Area's settings ("New Records: …", the delete setting, "Record selected listener", the "Record Castle" template button) (the Protein Area); the work timer (its own component); the Command Castle, the Fiote dashboard, the Map, visibility, location, trust and simulation components, the shader effect editor and surface effects; the Park window panels and capture rules (Park and compositor lists).

**Parts of this component embedded elsewhere.** The Record card shape (RV18–RV27) is built on the new core by Content's `crates/components/src/card.rs` (B-05): every Protein Area card with the "Record Castle" template, the Kanban's cards and the Relation Castle use it. The Shader Castle is a Record view of a shader Record (RV32's 480 px). Compositions' Record parts (CC18) and the Call Castle (Boards M3) are RV65's arrangements.

**Shell, Program and backend.** Shell: the store entries and groups (Workspace EM69), the canvas deletion question (CF), "Window properties" (SK, unbound) and Item properties, workspace save and restore with its recovery messages (RV81–RV84), the tutorial overlay (TU26 keeps sample Record views usable). Program: the canvas program's draft guard (RV86) and its view of the Record Castle as a native "area". Backend: the Record query and its includes, the text and property changes (title and description text, slug, quantity, work fields, work logs, assertions, assignment), "Delete this Record", the Fiote directory request, component presentation, the collaborative text journal.

**Open questions.** (1) Content's `card.rs` puts quantity in "Planning" and work, threads and assignees elsewhere than the product (RV24): the product's grouping should win or be changed on purpose. (2) No other list covers the assignee picker (RV39–RV43) or the work-log editor (RV44–RV45); they are listed here and move if Content's card takes them. (3) The presentation editor (RV59, RV69) needs an owner; it is shared with Protein Castles, so the PC list (RE-2) may take it. (4) No product path starts a window Record creation (RV77): keep only the restored waiting state? (5) `05ai` §1 lists the unit and facts, which the product's view does not show (RV28). (6) The deletion setting "Records: ask" is not consulted by "Delete this Record" (RV62). (7) The task named "from the palette" as an opener; the product has none (RV5).

---

## RX — Record extensions

Sources: the component's files `native/record_extensions.rs` (1,584) and `record_extensions/{ui,drafts,feeds,persistence,tests}.rs` (1,071, 132, 158, 75, 723); the model `nucleus/src/record_extension.rs` (267) with `record_extension/{schema,selection}.rs` (127, 119); the backend, read for its rules and messages: `engine/src/record_extensions.rs` (1,053), `engine/src/record_extensions/preparation.rs` (142), `engine/src/actions/dispatch/record_extensions.rs` (210). Hosts and registration: `protein_area/rows.rs` (1,971; the "Extensions…" button and extension columns), `protein_area/model.rs` (291; columns left out of the query), `protein_area/ui.rs` (1,158; "Add extension column…"), `sand_panel.rs` (185; its fields), `dropdown.rs` (the shared dropdown), `edit_mode.rs` (3,116; the store group), `app.rs` (319; the plugin), `workspace.rs` (3,137) and `workspace/recovery.rs` (731; "Extension Sands"), `sand_placement/scratch.rs` (the `saved!` macro). No i18n keys and no Laboratory case; seven tests (five in `tests.rs`: replies kept per request and source, schema creation with a dropdown's apply, discard, undo and restore, renamed choices keeping their ids with a conflict keeping the draft, columns that never query unknown properties and lose their controls without permission, 512 choices paged and searchable with keyboard focus kept; two in `drafts.rs` on cleared values). No handbook text outside `.lingua` files mentions it (grep of `institute/`).

A Record extension gives Records extra typed fields from a reusable schema. A schema is itself a Record ("Reusable extension schema") holding 1–64 named fields of five types (text, number, checkbox, single choice, multiple choices); a choice may carry up to 16 preset assertions. Attaching a schema to a Record lets the user fill its fields; selecting a choice adds that choice's assertions to the Record, and deselecting it removes the ones the selection added, never those made by hand. Three components show it: the Extension Editor (schemas, their fields and choices, and one Record's values), the Dropdown Sand (one choice field of one Record), and extension columns (one field per column inside Record cards).

**Where it appears**

| # | Behaviour |
| --- | --- |
| RX1 | "Extensions…" in a Record card's actions (RV60) opens an Extension Editor on that Record, at the centre of the current view on the active workspace. **changed** |
| RX2 | The store's "Castles" offer two plain buttons, "Extension Editor · Schemas, fields and state labels" and "Dropdown Sand · Single or multiple choices" (no preview), each placing a 660 × 640 panel with no Record at the view centre; placing one closes edit mode (EM11) |
| RX3 | "Add extension column…" in an Area's template settings opens a panel titled "Add extension column" on the Area's source; choosing a field there adds it as a column and closes the panel. **changed** |
| RX4 | A template column bound to an extension field shows that field for each card's Record (RX70–RX72) |

**The panel**

| # | Behaviour |
| --- | --- |
| RX5 | A 660 × 640 panel, 10 px padding, scrolling vertically, on the surface colour |
| RX6 | Its heading (20 px): "Extension Editor", "Dropdown Sand" or "Add extension column" |
| RX7 | With a Record: "Record: <title>" ("Selected Record", or the reference as typed, while the title is unknown); then a field "Record reference (optional)" and the buttons "Open Record", "Browse Records", "New schema", "Reload"; a panel adding a column shows only "New schema" |
| RX8 | Then the last message, if any; while a change waits for the Organ: "Waiting for the Organ to confirm this change…" and nothing else. **changed** |
| RX9 | After a refused or unconfirmed change: "Retry same change", which resends that exact change; a change the Organ already applied is not applied twice |
| RX10 | Its text fields are one line, at most 4,096 characters, captioned above (13 px); the caption is also the field's tooltip and accessible name |

**Its data**

| # | Behaviour |
| --- | --- |
| RX11 | A panel reads, for its Organ and Record: the schemas attached to the Record with their values, revisions and attached or hidden state; every schema it may see (up to 256 saved schemas in title order, plus the requested and attached ones; columns skip this catalogue); which schemas the user may write on the Record; and the names of the Record, concepts and Records its presets mention. **changed** |
| RX12 | Panels on the same Organ and Record share one reading; columns share another |
| RX13 | The reading is asked again every 3 s while any extension panel or column exists, at once when a panel's schema changes, after "Reload", and after a confirmed change on that Organ. **changed** |
| RX14 | Loading: "Loading schemas and fields…"; failures replace the panel's content: "Connect to the Organ to load extensions", "Loading timed out; retrying" (no answer in 20 s; asked again 3 s later), "Access unavailable; reconnect to reload" (a lost connection or an expired session; asked again 5 s later), or the backend's reason ("This Record is unavailable", "Choose at most 32 saved schemas"). **changed** |
| RX15 | A failed reading also drops the value draft, an open schema form, the undo step, the open menu and the names |
| RX16 | A Record named by slug is replaced by its id once read |
| RX17 | A new reading replaces the shown values unless a change waits or the draft has edits |
| RX18 | Over 4 MiB of schemas: "Some schemas are omitted from this large catalogue. Choose fewer schemas per Record." |
| RX19 | At most 256 readings exist at once (a further panel stays loading) and 128 requests wait at once: "Picker busy; try again", "Extension editor busy; try again" |

**Choosing the Record**

| # | Behaviour |
| --- | --- |
| RX20 | "Open Record" takes the typed reference (blank: no Record) and clears the values, the schema form, the undo step and the menu; over 200 bytes or holding a NUL: "Choose a Record from the list or enter its reference"; with draft edits: "Apply or discard your draft before changing Records" |
| RX21 | "Browse Records" opens the picker on Records (RX66); picking one sets the Record at once (with draft edits: "Save or discard your draft first") |
| RX22 | Without a Record: "Open a Record to enter values. Schemas are reusable across Records." and every value is read-only |

**Choosing a schema**

| # | Behaviour |
| --- | --- |
| RX23 | With no schema chosen (or a Dropdown Sand without its field, or a panel adding a column): "Choose a reusable schema. A Record can use several schemas.", a field "Find schema" and "Search", which filters the list by name, ignoring case. **changed** |
| RX24 | Nothing found: "No saved schemas match. Create a schema to define your fields and choices." |
| RX25 | 20 schemas per page; above 20, "Page N of M · K entries" with "Previous" and "Next" (at most 33 pages reachable). **changed** |
| RX26 | Each schema shows its name; the editor adds "Use this schema" ("Edit Record values" when attached) and, when the schema may be edited, "Edit schema" |
| RX27 | A Dropdown Sand lists, under each schema, one button "<field> · <type>" per choice field that is not archived; a panel adding a column lists every field that is not archived |
| RX28 | Choosing a schema or a field with draft edits: "Apply or discard your draft first" |
| RX29 | "Choose schema or field" (under the values) returns to the list; it does nothing while a change waits or the draft has edits |
| RX30 | A chosen schema that can no longer be read: "Schema unavailable; reload or choose another schema." with "Choose schema" |

**Entering values**

| # | Behaviour |
| --- | --- |
| RX31 | The schema's name, then one control per field in the schema's order; an archived field shows only while it holds a value, as "<name> (archived)", read-only |
| RX32 | Schema not attached: "Apply to attach this schema to the Record. Its other schemas are kept." |
| RX33 | Text and number: a field named after the field; read-only: "<name>: <value>" ("—" when empty); what is typed is kept as text |
| RX34 | Checkbox: a button "☑ <name>" or "☐ <name>" that toggles it; read-only: "<name>: Yes" or "<name>: No". **changed** |
| RX35 | Single and multiple choices: a button "<name>: <chosen choices joined by ', '>", "Choose…" when none, "Unavailable choice" when the chosen ones are unknown; it reports whether its menu is open; read-only shows the same text |
| RX36 | Its menu: a field "Find choice", "Search", "Clear selection", then the choices as "✓ name" or "○ name" (" (archived)" after an archived one, listed only while chosen), each reporting whether it is chosen, 20 per page with the page line; nothing found: "No matching choices". **changed** |
| RX37 | Single choice: choosing closes the menu and gives the keyboard to its button; multiple choices: choosing toggles the choice and keeps the keyboard on it |
| RX38 | Escape anywhere in the panel closes its open menu and gives the keyboard to the menu's button; one menu is open at a time |
| RX39 | "Clear value" follows a text, number or checkbox field that holds a value |
| RX40 | Values are a draft until applied |
| RX41 | Where the user may not write the schema on this Record, or there is no Record: "Read only" instead of the buttons; a change attempted anyway: "These fields are read only or unavailable" |

**Preset assertions**

| # | Behaviour |
| --- | --- |
| RX42 | When chosen choices carry presets, or a change removes some: "Preset assertion preview · Manual assertions are preserved.", then one line per preset: "Apply if missing: #concept → Record: quantity unit", "Keep or restore: …", or "Remove if created by this selection: …" |
| RX43 | Names come from the reading; unknown ones read "Selected concept", "Selected Record" or the reference |
| RX44 | Applying adds each chosen choice's assertions the Record lacks (an identical existing assertion is reused) and retracts those this selection added and no longer wants; assertions made by hand are never touched |

**Applying, discarding, undoing**

| # | Behaviour |
| --- | --- |
| RX45 | "Apply values and assertions", "Discard draft", and after a confirmed change "Undo last change" |
| RX46 | Apply sends the whole draft (removed values as cleared) checked against the Record's and the schema's revisions: "Saving…", then "Saved values and preset assertions"; values the draft does not name are kept; applying attaches the schema. **changed** |
| RX47 | "Discard draft" drops the draft and any schema form: "Draft discarded" |
| RX48 | "Undo last change" applies the values from before the last change (hiding the schema again when it was not attached); with draft edits: "Apply or discard your draft before undoing"; with none: "Nothing to undo" |
| RX49 | Attached and writable: "Hide schema and remove its managed assertions", then "Hidden values are kept. Manual assertions remain."; hiding keeps the values |
| RX50 | One change at a time per panel: while one waits, every command is ignored. **changed** |
| RX51 | No answer in 20 s: "No confirmation received. Retry this same change to confirm its result." **changed** |
| RX52 | A refusal shows its reason and keeps the draft: "These fields changed. Reload them before saving your draft", "The schema changed. Reload and review its choices before applying your draft", "The schema changed; reload it before selecting options", "A managed assertion changed; review it before updating this selection", "An existing assertion has different properties; review it before selecting this option", "Select at most 512 preset assertions", "This Record has too many extension fields" (over 128 schemas' values or 512 KiB), "These extension fields are not writable", "A preset assertion is not writable", "Unknown field; reload the schema" |
| RX53 | Values the backend refuses: text over 16 KiB ("<name> needs a text value"); a number that is not an exact decimal of at most 128 bytes ("<name> needs a number value"); "This field is archived; its existing value is kept"; "Unknown choice; reload the schema"; "This choice is archived"; "A choice can only be selected once"; "Too many selected options" (over 512) |
| RX54 | "Reload" reads again and redrafts the values; with draft edits: "Discard your draft before reloading" |

**Editing a schema**

| # | Behaviour |
| --- | --- |
| RX55 | "New schema" opens a schema "New schema" with one "Single choice" field holding one choice "New choice"; "Edit schema" opens a saved one ("Schema unavailable"; "This schema is read only" when the user may not edit it); with draft edits: "Save or discard your draft first" |
| RX56 | The form: "Schema name"; the hint "Rename or reorder freely. Archive fields and choices to keep existing selections. Saved field types stay fixed; add a new field for a different type."; "Save schema", "Back" (with edits: "Save or discard your draft first"), "Discard draft" |
| RX57 | One button per field ("<name> (archived)" when archived) selects it; the dropdown "Add field" ("Add field…") adds a Text, Number, Checkbox, Single choice or Multiple choices field named after its type and selects it (choice types start with one "New choice") |
| RX58 | The selected field: "Field name", "Type: <type>", a dropdown "Field type" only for a field not yet saved (changing a saved one: "Saved field types stay fixed. Add a new field for another type."; a type without choices drops them), "Archive field" / "Restore field", "Move field up", "Move field down" |
| RX59 | A choice field also shows "Find choice", "Search", "Add choice" and one button per choice, "<name>[ (archived)] · N assertions", 20 per page. **changed** |
| RX60 | The selected choice: "Choice label"; "Archive choice" / "Restore choice", "Move choice up", "Move choice down", "Add preset assertion"; the hint "Selecting this choice applies the assertions below when you press Apply. Use existing concept names and optional Record names; no code or JSON is needed. Editing a preset affects selections when their values are next applied." |
| RX61 | Each preset: "Assertion concept" with "Choose assertion concept", "Object Record (optional)" with "Choose object Record", "Quantity (optional)", "Unit concept (optional)" with "Choose unit concept", and "Remove preset"; typed names are resolved when the schema is saved |
| RX62 | Limits: "A schema can have at most 64 fields", "A field can have at most 512 choices", "A choice can have at most 16 preset assertions"; names (schema, field, choice) 1–160 characters without control characters; a preset's concept, object and unit at most 160 bytes, its quantity at most 128 |
| RX63 | "Save schema": "Saving…", then "Schema saved. Labels changed without changing selection IDs." and the panel uses the saved schema; a new schema becomes a Record titled with its name, described "Reusable extension schema", visible to the local Organ |
| RX64 | Refusals, checked before sending and by the backend: "Give the schema a name and 1–64 fields", "Fields need unique IDs, names and at most 512 choices", "Choices need unique IDs, names and at most 16 preset assertions", "Invalid preset assertion", "The schema is too large" (over 512 KiB), "Archive existing fields instead of deleting their IDs", "Keep existing field types and choice IDs; archive choices to retire them", "The schema changed. Reload it before saving your draft", "Choose an existing assertion concept", "The preset's object is unavailable", "Choose an existing unit concept", "An assertion with a unit also needs a quantity", "Prompt ancestry is configured through Fiote controls", "Your role cannot create extension schemas", "This schema would be outside your access rules" |
| RX65 | Renaming, reordering and archiving keep every field's and choice's identity, so existing values and selections survive |

**The picker**

| # | Behaviour |
| --- | --- |
| RX66 | "Browse Records" and the "Choose …" buttons show the picker below the heading and the Record row, in place of the rest: "Find by name", "Search", "Back", one button per result (its name, title or id), and "Showing at most 50 results. Search to narrow the list." **changed** |
| RX67 | It searches Records (or concepts, for a preset's concept and unit) containing the text, at most 50: "Loading choices…"; no answer in 20 s: "Picker timed out. Search again."; without a connection: "Connect to the Organ first"; other failures show as the message. **changed** |
| RX68 | Picking fills the preset's concept, object or unit, or sets the Record, and closes the picker |

**Dropdown Sand**

| # | Behaviour |
| --- | --- |
| RX69 | The editor narrowed to one choice field of one Record: its schema list offers choice fields (RX27); once one is chosen, only that field, its preview and the apply buttons show, with "Choose schema or field", "Edit schema" and the hide button as in the editor |

**Extension columns**

| # | Behaviour |
| --- | --- |
| RX70 | A column shows the field's control for the card's Record, the preview and the apply buttons, or "Read only"; it is editable only where the template's column is editable and the user may write the schema |
| RX71 | "Schema unavailable or not attached. Open Extensions to attach it."; "Field unavailable" |
| RX72 | Columns are never asked for in the card's query; an added column is editable and 180 px tall; "A template can have at most 32 columns"; adding one already there changes nothing; "Area closed" |

**Saved, restored, closed**

| # | Behaviour |
| --- | --- |
| RX73 | Editor and Dropdown panels are saved with the workspace as "Extension Sands": type, Record, Organ, schema, field, position, size, placement and styles; restored panels read again |
| RX74 | Not saved: the draft, the schema form, the undo step, the picker, the open menu, the search, the page and messages; columns belong to their template |
| RX75 | A saved panel with invalid settings is skipped and reported as "Extension Sands: N skipped (…)" in "Workspace restored with compatible items. …" |
| RX76 | Closing a panel drops its draft without asking; its reading ends when no other panel shares it |
| RX77 | In the Laboratory nothing is read: "Choices are unavailable in the Laboratory", "Changes are unavailable in the Laboratory" |
| RX78 | Any other way of writing schemas or values is refused: "Use the extension editor to change schemas or field values" |

### Where the new core would change what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| RX11, RX13, RX14 | each reading is asked again every 3 s while any panel or column exists, on a wake timer, with 20 s timeouts; every panel's fields are read on every update | one live query per Organ and Record for its extension values and the schema catalogue; changes arrive as row changes; nothing runs while nothing changes; "Loading timed out; retrying" goes | **changed** (`04` principle 6, `05f` §3) |
| RX8, RX46, RX50, RX51 | after Apply the panel shows only "Waiting for the Organ to confirm this change…" and ignores every command until the answer or 20 s | the applied values and the Record's preset assertions show at once and the panel stays usable; a refusal brings back the previous values with its reason; "Retry same change" stays for a change without an answer | **changed** (`05f` §8) |
| RX25, RX36, RX59 | pages of 20 with "Page N of M · K entries", "Previous" and "Next", at most 33 pages | one continuous virtual list | **changed** (`05u` #31) |
| RX66, RX67 | the picker searches only on "Search", shows at most 50 results, times out after 20 s | a windowed query re-issued as the text changes, the older one cancelled, in one continuous list | **changed** (`05k`, `05u` #31) |
| RX11 | every panel and every column keeps its reading even when hidden | readings pause while their panel or card is hidden; columns are built only while shown large enough | **changed** (`05e` §11) |
| RX23, RX34, RX36 | "Find schema" and "Find choice" filter only when "Search" is pressed; checkboxes are buttons showing "☑"/"☐" | lists filter as the text changes and Enter in a "Find …" field searches; a checkbox carries the checkbox role and its state | **changed** (X3) |
| RX1, RX3 | "Extensions…" opens the editor by a direct call; the column panel writes the chosen field into the Area's template itself | named events "edit extensions" and "add extension column" inside the boundary; the Area adds the column | **changed** (`05e` §10) |

### Cross-references

**Embedded from other components.** The "Add field" and "Field type" menus are the shared dropdown (controls DD); the panel's text fields are the shared panel field; the Record and concept pickers run Record and concept queries (Protein).

**Parts of this component embedded elsewhere.** "Extensions…" sits in the Record view's actions (RV60); extension columns sit in Protein Area templates and Record cards (RV48), added from the Area's template settings ("Add extension column…", the Protein Area list). Content's template card (`crates/components/src/card.rs`) shows a property it does not know as its local value only, so a column needs its own field kind there (open question).

**Shell, Program and backend.** Shell: the store entries and the closing of edit mode (Workspace EM11, EM69), workspace save and restore with "Extension Sands" (RX73–RX75), scratch placement of panels, deletion. Backend: the `RecordExtensions` requests (inspect, create, save, apply), revision checks, idempotent change receipts (RX9), schema Records with their visibility rule, the management of preset assertions (RX44), write permissions per schema, and the refusal of other writes (RX78).

**Open questions.** (1) Text values are typed into one-line fields capped at 4,096 characters while the backend accepts 16 KiB (RX10, RX53). (2) Number values are stored as text and checked only by the backend (RX33, RX53). (3) Schemas are ordinary Records, so they also appear in Record lists and searches. (4) A failed reading discards an open schema form with its unsaved edits (RX15).

---

## RC — Record creation and search ("Find or create a Record")

Sources: `native/record_creation.rs` (927, three tests), `record_creation/{draft (129), search (773, three tests),
search/popup (182), search/preparation (233)}.rs` — 2,244 lines in all; where it opens and what it fills:
`native/full_record.rs` (677: the store entries, the Castle it stands on, the Castle following the form),
`command_castle.rs` (589: "Find Command"), `sand_store.rs` (693: store cards and their sizes), `protein_area.rs`
(1,576: a stopped query), `protein_area/rows/geometry.rs` (251: the Castle's card re-fitting it); what it embeds:
`assertion_editor.rs` (705: draft mode), `schedule_editor.rs` (415: "Date / time"), `area/creation.rs` (158: Area
creation defaults); shared parts and the shell: `crates/mobile-presentation/src/controls.rs` (255), `edit_mode.rs` (3,116:
labels), `scroll_sand.rs` (704), `accessibility.rs` (247), `inspection.rs` (856), `laboratory/{isolation (214),
workspace (1,039), components (338)}.rs`, `workspace.rs` (3,137: the snapshot), `workspace/{preparation (60),
recovery (731)}.rs`, `cell_bridge.rs` (1,471), `cell_bridge/{recovery (42), replies (252)}.rs`, `thread_castle.rs`
(1,568: only installs it); the backend it reaches: `engine/src/record_creation.rs` (80),
`record_creation/{validation (71), persistence (215)}.rs`, `engine/src/private_work.rs` (415), `error.rs` (86),
`actions/dispatch/records/creation.rs` (53), `actions.rs` (5,506: `resolve`, `require_permission`),
`file_sync/directory.rs` (380), `store/src/records.rs` (96), `store/src/records/lifecycle.rs` (303),
`karma/src/model/reference.rs` (333), `karma/src/model/value/decimal.rs` (318), `nucleus/src/schedule.rs` (191),
`nucleus/src/schedule/endpoints.rs` (141), `transport/src/session.rs` (756), `transport/src/session/actions.rs`
(243), `protein-authority/src/query/record_schema.rs` (74: the field captions); the example
`sandbox/examples/components_smoke.rs` (673: the Command Castle's form driven end to end). Searched, nothing found:
`operation.rs` (911), `shortcuts.rs` (654), `canvas_host/factories.rs` (306), `instinct/practice/lessons.rs` (643),
`crates/practice/src/{practice (571), handbook (27)}.rs`, `crates/i18n/src/lib.rs` (659), `institute/` outside
`.lingua` files. It has no i18n keys, no Laboratory case of its own and no handbook text.

It is a form that stands in front of a Record Castle (or a Command Castle) until the user decides what that Castle
shows. Every field the user fills narrows a live list of matching Records that opens under "Title" or "Slug";
Enter, or a click, shows the highlighted Record in the Castle. "Create" instead saves a new Record — in the
Command variant, a new Command — from the same values, and the Castle shows it. It is not an item of its own: it is
never saved, it lasts until a match is opened, a Record is created or the user cancels, and a Castle placed with it
goes with it on Cancel.

**Where it opens**

| # | Behaviour |
| --- | --- |
| RC1 | The store entry "Record Castle" ("Find a Record by its properties, or create one with the values you enter.", "560 × 680", its miniature an empty full Record titled "Untitled") places a new Record Castle at the centre of the view in the active workspace and opens the form over it, headed "Find or create a Record". Each click opens a new Castle with its own form |
| RC2 | The store entry "Command Castle" ("Run a shell script with your normal shell environment, interact with its terminal and reopen recent runs.", "820 × 640", its miniature a Command Castle titled "Command" with a one-line script) places a new Command Castle and opens the Command variant over it, headed "Find or create a Command". Nothing is created until "Create" |
| RC3 | A local Command Castle's "Find Command" button (beside "Run") opens the Command variant over that Castle, to show another saved Command there or to create one. A Command Castle of another Organ has no such button |
| RC4 | The form can also stand over an existing Record Castle and retarget it (its Record comes back on Cancel); no control in the product opens it that way today |
| RC5 | A Castle has at most one form: asking again returns the open one. Several forms can be open at once, each over its own Castle |
| RC6 | Nothing opens while the Laboratory pauses the canvas, or for a Laboratory check's own items |

**What it shows**

| # | Behaviour |
| --- | --- |
| RC7 | A frame on the surface colour (12 px padding, 8 px gaps) at its Castle's position: 520 × 640 to start (Command: 620 × 640); its height then follows its content, between 120 and 1,000 px |
| RC8 | The heading "Find or create a Record" (Command: "Find or create a Command"), 20 px |
| RC9 | Record fields, top to bottom: "Title"; "Slug" and "Quantity" side by side (each at least 100 px wide, one under the other when the frame is narrow); the assertion editor ("Assertions"); "Description"; "Start" and "Due", each followed by a "Date / time" button; "Estimate (minutes)" |
| RC10 | Under them, the assignee and work-log rows in the order they were added, then the buttons "Add assignee" and "Add work log" |
| RC11 | Command fields: "Title", "Slug", "Shell script" (in the terminal's code font, at least 140 px tall); no assertions, dates, estimate, rows or add buttons |
| RC12 | Single-line fields: at least 32 px tall, up to 4,096 characters. "Description" and "Shell script": 4 visible lines (at least 100 px tall), up to 65,536 characters, line breaks allowed. Field text 22 px, captions 14 px; every field starts empty |
| RC13 | The fields scroll as one column (wheel) once the form would pass 1,000 px; below them, always in view, a status line (13 px) and the buttons "Create" and "Cancel" (at least 32 px tall, 14 px labels) |
| RC14 | The status starts as "Fill any fields to filter. Enter opens the first match. Create saves a new Record." (Command: "Type a title or slug to find a saved Command. Enter opens the selected match. Create saves a new Command.") and then keeps the last message until the next "Create" |
| RC15 | On opening, the keyboard goes to "Title", so the list of matches opens at once (RC31) |
| RC16 | The heading, the captions, the status and every result wrap by word, or by character inside a long word, to the frame's width; nothing runs past its edge |
| RC17 | The Castle under the form is stopped while the form is open (an existing Castle stops showing its Record) and the form covers it. The two are one group: moving or resizing the form moves and resizes the Castle with it |
| RC18 | In a 3D view the form takes its Castle's placement and the list still opens under its field |
| RC19 | Every field and button takes the keyboard with Tab. The fields have no accessible names of their own (their captions are separate texts), the status is not a live status and the list of matches has no list role. **changed** |

**Its data**

| # | Behaviour |
| --- | --- |
| RC20 | Record form: one live query of every Record of every kind (Commands included), unlimited, ordered by title (ascending), asking for identity, title, description, slug, quantity, start, due, estimate, assertions, assignees and work logs. Command form: the same query, Commands only. Always the local Cell, as its owner: no other source, no permission refusals. **changed** |
| RC21 | A second live query in both forms: every concept's identity and name, unlimited, used to match assertion concepts and units by name. **changed** |
| RC22 | Both start when the form opens and stay live until it closes; a change to any Record (or concept) in the Cell sends the whole result again. **changed** |
| RC23 | Opened without a connection, the queries wait and are sent once the Cell is connected; meanwhile the list reads "Loading Records…" (Command: "Loading Commands…") |
| RC24 | A query error empties both results and the list shows the error's text; a lost connection shows "The connection to this Cell stopped. Your drafts are still here.". The queries are not sent again after reconnecting: the list stays on that message until the form is reopened. **changed** |

**What matches**

| # | Behaviour |
| --- | --- |
| RC25 | Every field narrows the matches, whichever field is being typed in: for each field that is not blank, its text (trimmed, lower-cased) must appear anywhere in the Record's value (lower-cased; numbers as written): "Title" in the title, "Description" in the description, "Slug", "Quantity", "Start", "Due", "Estimate (minutes)" in theirs. Blank fields match everything; with every field blank, every Record matches. No Unicode normalisation |
| RC26 | In the Command form "Shell script" narrows the matches too, although the status names only title and slug |
| RC27 | The assertion editor's assertions (its chips plus whatever parses in its text) narrow too: each must match one of the Record's assertions on every part typed — the concept (its name or identity contains it, "#" ignored), the target (its identity, or the target Record's title and slug, contains it, "@" ignored), the quantity (contains it), the unit (its identity or name contains it). While the editor's text does not parse, or is being composed or pasted, no assertion narrows, chips included |
| RC28 | Each assignee row that is not blank: one of the Record's assignees has an identity or a title containing its text, or a title and slug containing it ("@" ignored) |
| RC29 | Each work-log row that is not blank: one of the Record's work logs has a start containing the "Work started" text and an end containing the "Work ended" text |
| RC30 | Matches keep the query's order (by title); there is no ranking by closeness |

**The list of matches**

| # | Behaviour |
| --- | --- |
| RC31 | Shown while "Title" or "Slug" has the keyboard, the form's workspace is the active one, no creation is pending and it has not been hidden with Escape. Typing in the other fields narrows it without showing it |
| RC32 | Under its field (above it when there is no room below), left-aligned with it and kept inside the view; as wide as the field and at least 240 px, never wider than the view; at most 280 px tall, then it scrolls (wheel); a 1 px accent border on the surface colour; drawn above other items |
| RC33 | It shows the first that applies: the loading or error message (RC23, RC24); "No matches. Create a Record with these values." (Command: "No saved Command matches. Create saves a new Command."); the matches, one row each |
| RC34 | At most 100 rows. With more matches, a line under them: "100 of N matches shown. Keep typing to narrow the list." (N: every match) |
| RC35 | A row: the Record's title, then two spaces and "@slug" when it has a slug ("Title  @slug"); "Untitled" when the title is empty or missing; 14 px, wrapping; at least 32 px tall |
| RC36 | The highlighted row has the accent background. The first row is highlighted again each time the list is rebuilt: when what is typed changes the conditions (spaces at the ends and letter case do not count), when the keyboard moves between "Title" and "Slug", and on every new result. **changed** |
| RC37 | Up and Down (in "Title" or "Slug") move the highlight one row, stopping at either end; the caret does not move; holding the key moves one row only. The list scrolls so that up to five rows above the highlight stay in view |
| RC38 | Enter or keypad Enter (in "Title" or "Slug") opens the highlighted Record (RC47); with no rows (loading, empty, an error) it does nothing. Enter never creates a Record |
| RC39 | With Shift, Ctrl, Alt or Super held, or while an input method is composing, Enter, Up, Down and Escape do nothing to the list |
| RC40 | Escape hides the list. It shows again on Up, Down or Enter (Enter then opens the highlighted Record), on a change to the conditions, when the keyboard moves between "Title" and "Slug", and on every new result. **changed** |
| RC41 | A click on a row opens that Record (RC47) |
| RC42 | While a creation is pending the list is hidden and its keys do nothing |

**Assignees and work logs**

| # | Behaviour |
| --- | --- |
| RC43 | "Add assignee" adds a row: a field "Assignee (slug or identity)" and a button "Remove". At most 40 rows; further presses do nothing |
| RC44 | "Add work log" adds a row: "Work started (date, time and timezone)", "Work ended (optional)" and "Remove". At most 40 rows; further presses do nothing |
| RC45 | "Remove" takes its row and its values away at once |
| RC46 | While a creation is pending, "Add assignee", "Add work log" and "Remove" do nothing |

**Opening an existing Record**

| # | Behaviour |
| --- | --- |
| RC47 | Opening a match closes the form, discards everything typed and takes the keyboard away from it; the Castle shows that Record in its place: the full Record view in a Record Castle, the Command in a Command Castle. Nothing is created or changed; nothing asks for confirmation |
| RC48 | Over an existing Castle (RC3, RC4) the chosen Record replaces the one it showed; the Castle keeps its own settings (a Command Castle's working directory) |

**Creating a Record**

| # | Behaviour |
| --- | --- |
| RC49 | "Create" makes a plain Record: title and description exactly as typed (not trimmed; an empty title is allowed); slug trimmed (blank: none; a leading "@" is kept, so RC63 refuses it); quantity trimmed (blank: 0), kept exactly as typed ("3.125" stays "3.125") |
| RC50 | "Start" and "Due", trimmed, are saved when not blank: a YYYY-MM-DD date (years 1–9999) or an RFC 3339 time with its offset, at most 64 bytes, the due not before the start. "Estimate (minutes)" is saved as a number from 0 to 1,000,000,000 when not blank |
| RC51 | Each work-log row that is not blank becomes a work log: start trimmed, end trimmed or none; both RFC 3339 times with an explicit offset ("Z" or "±hh:mm"), at most 64 bytes, the end not before the start. Each assignee row that is not blank assigns the Record its text names (a slug, with or without "@", or an identity) |
| RC52 | Its assertions: the editor's chips plus whatever parses in its text, then one assignment per assignee row |
| RC53 | Area creation defaults: every enabled, unpaused Area of the same canvas and workspace whose influence contains the form's position adds its assertions (one already present is not repeated) and its file origin. Areas with different origins refuse: "This Record is inside Areas with different file origins. Move it into one of those Areas to create it." |
| RC54 | The new Record's identity is fixed when the form opens and reused by every "Create": after a lost reply the same values return the same Record; changed values are refused: "consequence: This creation was already saved with different fields" |
| RC55 | A field still composing or pasting (the assertion editor's included) refuses: "Finish editing before creating the Record" |
| RC56 | An estimate that is not a number refuses: "Enter an estimate in minutes". "NaN" or "inf" is accepted and saved as no estimate |
| RC57 | The assertion editor's syntax errors (E16–E22) refuse, shown in the form's status |
| RC58 | "consequence: Check the Record fields and use at most 40 assertions": more than 40 assertions with the assignees (also from the backend when Area defaults pass 40), a slug or quantity over 128 bytes, an assertion part empty or over 128 bytes, a target address over 8,192 bytes. ("Some relation fields are missing. Reopen the draft and try again." exists for relation rows no control can make) |
| RC59 | "consequence: Enter an exact decimal quantity": the quantity must be an exact decimal — optional "-", digits without a leading zero, optionally "." and 1–18 decimals; no "+", no exponent |
| RC60 | Dates, estimate and logs refuse with "consequence: work metadata contains an invalid date or scheduled timestamp" (a "Start" or "Due" without "T" that is not a date, or one over 64 bytes); "consequence: work metadata contains an invalid timestamp" (a "Start" or "Due" with "T" that is not a time with its offset, a log time without its offset, a work-log row with only its end, a range outside the supported times); "consequence: work metadata timestamp exceeds its byte limit" (a log time over 64 bytes); "consequence: work metadata range ends before it starts"; "consequence: work metadata contains an invalid estimate" (below 0 or above 1,000,000,000) |
| RC61 | Sending refusals: "The local Organ is not connected. Your draft is kept."; "The local Organ is busy or disconnected. Try again." |
| RC62 | While waiting (both forms): "Creating…"; every field disabled, and keys and pastes typed meanwhile are dropped; "Create" and "Cancel" do nothing (pressing "Create" twice creates once). **changed** |
| RC63 | A refusal from the backend shows its text as sent, and the form becomes editable again with every value kept. Slugs: "store: encountered unexpected or invalid data: invalid slug `bad slug`" (a slug is parts separated by ".", each starting with a lowercase letter or digit, then lowercase letters, digits or "-"); a slug already used: the database's text ("store: error returned from database: (code: 2067) UNIQUE constraint failed: record.slug") |
| RC64 | Other backend refusals: "consequence: Choose an existing assertion"; "consequence: Choose an existing unit"; "unknown record `name`" (an assignee or target that does not exist); "forbidden: The related Record is not visible"; "consequence: A relative reference needs a declaring document"; "consequence: Enter an exact assertion quantity"; "consequence: File sync origin 'origin' is unavailable"; "consequence: The local Organ is unavailable" |
| RC65 | A reply without the new Record: "The Organ did not return the new Record". A lost connection while waiting: "The connection to this Cell stopped. Your drafts are still here.", and the form is editable again |
| RC66 | Success: the form closes, the keyboard leaves it, and the Castle shows the new Record's full view where the form was. Warnings sent with the success are not shown. **changed** |
| RC67 | The Record, its assertions, its work data and its file origin are created in one step; its quantity is recorded as the user's edit (the first entry of its history) |

**Creating a Command**

| # | Behaviour |
| --- | --- |
| RC68 | "Create" makes a Command: title trimmed ("Command" when blank); slug trimmed, leading "@" removed (blank: none; the Record form keeps an "@", which the backend then refuses); script exactly as typed; quantity 0; no assertions, dates or Area defaults |
| RC69 | Refusals: "Finish editing before creating the Command" (a field composing or pasting); the sending refusals of RC61; the backend's slug refusals of RC63 |
| RC70 | Every "Create" is a new request: after a lost reply, pressing it again makes a second Command. **changed** |
| RC71 | Success: the form closes and the Command Castle shows the new Command |

**Cancel**

| # | Behaviour |
| --- | --- |
| RC72 | "Cancel" closes the form without saving or asking. A new Castle is removed with it, leaving nothing on the canvas; an existing Castle shows its earlier Record or Command again, with its earlier settings. It needs no connection; it does nothing while a creation is pending |
| RC73 | Escape never closes the form (it only hides the list); "Create" and "Cancel" have no keys of their own beyond focusing the button |

**Saved, restored, closed**

| # | Behaviour |
| --- | --- |
| RC74 | Nothing of the form is saved with the workspace: typed values, rows and the new Record's identity are lost when Lince closes |
| RC75 | Its Castle is saved as an ordinary Area in its stopped state (a new Castle's query names the slug "pending"); after a restart it comes back stopped, showing nothing, without the form |
| RC76 | Closing the form (a match opened, a Record created, "Cancel") ends both queries and removes the list; removing its Castle closes the form |
| RC77 | While another workspace is active the list is hidden and both queries stay live; the list shows again when the workspace returns and "Title" or "Slug" still has the keyboard. **changed** |
| RC78 | While the form exists, its height, the list's position and the typed values are checked again every frame, even when nothing changes. **changed** |
| RC79 | It sends and hears no events: the store and the Command Castle open it directly, and it changes its Castle's query directly. **changed** |
| RC80 | No tutorial step, shortcut, Operation command, canvas factory or i18n key refers to it; its labels are fixed English. The only Laboratory case is the store-wide `every_builtin_store_component_has_a_safe_nonempty_preview` (its two entries' miniatures are inert and not empty; the Command Castle's shows "Run" and "Shell script") |

### Where the new core would change what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| RC20, RC21 | two unlimited live queries hold every Record (eleven fields) and every concept; each change to a field matches all of them in the interface | one query with the form's values as its conditions (the rules of RC25–RC30), at most 100 rows plus the total, re-issued as the text changes, the older one cancelled; names and labels resolved in the query, so no concept catalogue | **changed** (`05k` "Record search and creation", `05f` §7) |
| RC22, RC24, RC36, RC40 | a change to any Record re-sends the whole result: the list is rebuilt, the highlight jumps back to the first row and a list hidden with Escape reopens; after a lost connection the list stays on its message | answers are row changes: only a changed match updates, the highlight stays on its Record, a hidden list stays hidden; a lost connection resumes by itself | **changed** (`05f` §3) |
| RC62, RC65, RC66 | "Creating…": fields frozen, keys typed meanwhile dropped; the Castle shows the Record only after the receipt | the Castle shows the new Record at once, marked unconfirmed; the receipt confirms it; a refusal brings the form back with every value as typed and the reason in its status | **changed** (`05f` §8) |
| RC70 | a repeated Command creation makes a second Command | a Command's creation carries one identity from the form's opening, as a Record's does (RC54): a repeated request returns the first result | **changed** (`05f` §8, §13) |
| RC78 (with RC7, RC32) | the height, the list's position and the typed values checked every frame | nothing runs while idle: the height comes from layout, the list is a popup the Stage keeps under its field, the conditions are rebuilt only when a value changes | **changed** (`04` principle 6) |
| RC77 | the queries stay live while the form's workspace is hidden; only the list hides | the form is built only while shown large enough; its query pauses while hidden; the typed values are view state and survive the form being released | **changed** (`05e` §11) |
| RC79 (with RC1–RC4, RC47, RC66, RC71) | the store and the Command Castle call into the form; opening a match or creating rewrites the Castle's query | the form lives inside its Castle's boundary: placing the Castle, or "Find Command", emits a named event the form hears; the form emits "Record chosen" with the Record's identity and the Castle shows it | **changed** (`05e` §10) |
| RC19 (with RC31, RC41) | unnamed fields, a silent status, results as plain buttons that Tab cannot reach (the list hides once its field loses the keyboard) | every field named by its caption; "Title" and "Slug" are combo boxes owning the list, a list box whose highlighted row is its active option; the status a polite live status; the keys as today | **changed** (X3) |

### Cross-references

- **Embedded from other components.** The assertion editor in draft mode (Boards, `crates/boards/PARITY.md` E4,
  E14, E39, E42–E44; its completion E23–E30), hosted through the builder the Program installs (`DECISIONS.md`
  RE-4): RC9, RC27, RC52, RC55, RC57. In this form a composing assertion input is refused with RC55's text, not
  E42's "Finish editing assertions before creating the Record". The schedule editor's "Date / time" (Elements,
  `crates/controls/PARITY.md` SE1–SE21): RC9, RC50. Area creation defaults are set on an Area (Areas of
  influence; their assertions are edited with E45) and only applied here: RC53.
- **What it fills.** The full Record view (RV, this crate) shows the chosen or created Record in a Record Castle
  (RC47, RC66); the Command Castle (not in this crate's list) shows a Command (RC47, RC71) and owns "Find Command"
  (RC3). Their placement, size, query and saving after the form closes are theirs.
- **Parts of this component used elsewhere.** The Command Castle's "Find Command" is this form's Command variant (RC3,
  RC11, RC68–RC71). The label-wrapping rule of RC16 is also used by the Command Castle's captions, notes and run
  history: a text behaviour of the shared controls rather than of this component.
- **The shell.** The store entries, their card text, miniature and size, placement at the centre of the view, edit
  mode staying open after placing (RC1, RC2; `crates/workspace/PARITY.md` EM68–EM70, EM11); the frame as a
  canvas item, its group with its Castle, moving and resizing them together, its 3D placement (RC7, RC17, RC18);
  the list's layer above items and its exclusion from edit-mode inspection (RC32); hiding with an inactive
  workspace (RC31, RC77); the Laboratory pause (RC6); the attributions attached to the frame, shown in the edit
  panel's credits.
- **The Program.** Saving and restoring the workspace (RC74, RC75); the connection and its messages (RC23, RC24,
  RC61, RC65).
- **The backend.** Every "consequence:", "store:", "forbidden:" and "unknown record" text (RC54, RC58–RC60, RC63,
  RC64): Record validation, slug rules and uniqueness, assertion and assignee resolution, file origins, the
  creation's identity and its repeats (RC54, RC70), the one-step creation and the quantity's history (RC67); once
  the search is one query, its matching rules (RC25–RC30) and its total (RC34).

---

## RL — the relation Castle

Sources: `native/relation_castle.rs` (182), `relation_castle/styles.rs` (444), `styles/preparation.rs` (290),
`styles/ui.rs` (1,143, two ordinary tests), `styles/tests.rs` (445) — 2,504 lines in all. Read for *what* only, the
parts it relies on or that treat it apart: `native/arrow_sand.rs` (472) and `arrow_sand/relation.rs` (303), which draw
its arrows and nothing else in the product; the Protein Area's `protein_area/model.rs` (291) and the parts of
`protein_area.rs` (1,576: rule refresh, editor hooks), `protein_area/rows.rs` (1,971: where links are reconciled),
`protein_area/ui.rs` (1,158: "Assertion arrows", the rules' place in the panel), `protein_area/record_layout.rs`
(1,571: the card toolbar) and `protein_area/presentation.rs` (722: exclusions); the Area's `area.rs` (1,115),
`area/graph_layout.rs` (96), `area_panel.rs` (1,964: graph layout section, Area limit, the Laboratory case),
`protein_motion.rs` (635), `protein_motion/forces.rs` (232), `protein_motion/area_tests.rs` (148); `token_style.rs`
(649) and `token_style/resolver.rs` (451); `canvas_host/authoring.rs` (1,755) and `canvas_host/authoring/inspector.rs`
(690); `sand_store.rs` (693) and `edit_mode.rs` (3,116) for the store; `workspace.rs` (3,137) and
`workspace/recovery.rs` (731); `instinct/practice/lessons.rs` (643); `custom_castle.rs` (605); the backend's
`protein/src/record_links/mod.rs` (159) and `protein/src/relation_context.rs` (138); the theme's
`presentation-models/src/tokens.rs` (407); `protein-authority/src/query/record_schema.rs` (74). Requirements `01b`
R24–R29 and R49; design `01` §3.3, §9.1 ("Graphs") and §13.1 (H1), `05k` "Relation graph", `05g` §6, `05y` §5 and §7.
It has no i18n keys, no handbook text outside `.lingua` files, sends and receives no named events, and has no
Laboratory case of its own (one Area-panel case places it, RL77).

The store's "Relation Castle" is not a kind of item of its own: it places a circular Area of Influence whose Protein
shows every Record as a Record card, draws a labelled arrow for each relation between two shown Records (an assertion
from one Record to another), and turns on the Area's force-directed graph layout. What this component itself adds is the
arrows and the colour rules that recolour cards and arrows from Record data, with their editor; the cards, the query,
paging and the Protein's options are the Protein Area's, and the layout's forces and settings are the Area's — listed
here only where this component sets them or where they behave differently for it. Any Protein Area with "Assertion arrows:
on" gets the same arrows and rules.

**The store entry and what it places**

| # | Behaviour |
| --- | --- |
| RL1 | Store entry "Relation Castle", "Connected Records pull toward one another, settle around their spawn center and repel overlapping cards.", "320 × 120" (the size of its preview: a Record card "Connected Record", "Details stay in the accordion", quantity "3"); in the Castles group, in the same entry group as the Record Castle |
| RL2 | Choosing it places a circular Area 1,200 × 1,200 named "Relation Castle" at the centre of the view, on the active workspace, and selects it in the Area editor (the Areas tab shows it when opened). Everything else is the Area's default: purple at half opacity, attraction on at strength 0, Record changes on |
| RL3 | If the workspace's physics is off, placing it turns physics on |
| RL4 | It does not check the canvas's limit of 256 Areas (the Area panel's own "Add" refuses with "This Box already has 256 areas.") |
| RL5 | Its Protein, named "Relations": every Record of the local Cell, no filter, no order, at most 100, running |
| RL6 | Its cards: Record cards with field labels and the 12 editable Record fields — "Title", "Description", "Slug", "Quantity", "Assertions", "Assignees", "Start", "Due", "Estimate (minutes)", "Work logs", "Work timer", "Threads and messages" — each editable, growing downward from 32 px ("Description" from 72 px); 320 wide, at most 800 tall (taller content scrolls inside the card) |
| RL7 | New cards start as title only ("New Records: title only"); "Assertion arrows: on" |
| RL8 | Graph layout on with its defaults: "Center pull" 1.6, "Node repulsion" 3,200, "Link spacing" 110, "Card clearance" 24, "Cooling rate" 0.48 |
| RL9 | The arrows and colour rules belong to any Protein Area with "Assertion arrows: on" (the Protein Area's toggle, "Connect spawned Records using the query's included links", hidden while cards are grouped with the source); turning it on makes the cards Record cards with the fields of RL6 |

**Its data**

| # | Behaviour |
| --- | --- |
| RL10 | With arrows on, the Area's query also asks for every Record's links: every relation kind, both directions, one hop |
| RL11 | With at least one colour rule (on or off), it also asks for each Record's quantity, unit and relation context: the assertions touching the Record that the reader may see (concept, target, quantity, unit and their names) and, for each, which of the rules' concept families its concept belongs to |
| RL12 | The families asked for: the concept names or identities written in family conditions, trimmed, each once, "*" left out; at most 128 |
| RL13 | Applying rules that change nothing but the rules keeps every card and asks the query again with what the rules now need. **changed** |
| RL14 | With arrows off, or the Protein stopped, there are no arrows and no rule colours |

**Links**

| # | Behaviour |
| --- | --- |
| RL15 | One arrow per link whose two Records both have a card in this Area; a link to a Record without a card here is not drawn (`01b` R28) |
| RL16 | A link needs an identity of 1–128 bytes, both ends and a relation name of at most 1,024 bytes; a link from a Record to itself is not drawn |
| RL17 | A link listed by both of its Records is drawn once |
| RL18 | At most 4,096 arrows per Area; further links are left out without a message |
| RL19 | Each new result keeps the arrows that still exist (their ends and labels updated), adds new links and removes those that are gone; every link is listed again and every card's colours worked out again on each result. **changed** |
| RL20 | On a workspace no view shows, cards, arrows and colours wait until it is shown, while its query keeps receiving results (the Protein Area's). **changed** |
| RL21 | Only the cards of the page shown take part: the Protein Area shows 200 Records per page, and links to Records on other pages are not drawn. **changed** |

**An arrow**

| # | Behaviour |
| --- | --- |
| RL22 | A straight line from the source Record's card centre to the destination's card centre, just below the cards, with an arrowhead (two strokes 12 long, 7 to each side) where it meets the destination card's edge |
| RL23 | A label in the middle: the relation's name (the concept's name, or its identity when it has none), 12 px, in a 180 × 32 box, clipped to its middle 80 % |
| RL24 | Default colours: "Accent and focus" for the line and arrowhead, the interface text colour for the label |
| RL25 | Arrows cannot be pointed at or clicked; the pointer reaches whatever is beneath |
| RL26 | Hidden while either card is still being placed, has no valid size or position, or both centres coincide; shown only on the active workspace; gone with either card |
| RL27 | Arrows follow their cards whatever moves them: a drag, the layout, Area effects, the 3D view |

**Cards in a relation Area**

| # | Behaviour |
| --- | --- |
| RL28 | A title-only card shows its toolbar only while it has the keyboard focus, not on hover (in other Protein Areas also on hover) |
| RL29 | "Change presentation…" is not offered for the Area or its cards, and the Area is not offered as a template to other presentations; from its Protein editor the button answers "Presentations need a Record query without aggregation" |
| RL30 | Editing its query in its Protein editor removes its cards and arrows until "Run" (the Protein Castle, PC73) |

**The layout** (the Area's graph layout, turned on by the preset; `01b` R24–R27, R49; `05g` §6)

| # | Behaviour |
| --- | --- |
| RL31 | Linked cards pull toward their preferred gap, nearby cards repel and keep their clearance, all are pulled toward the Area's target; the motion cools, stops by itself and then costs nothing |
| RL32 | It runs only while the workspace's physics and the Area's attraction are on, the Area is active and its Protein is running; a card that is held, pinned or being previewed is not moved |
| RL33 | Dragging a card pulls its linked cards along before the drop; cards that are not this Area's are never moved by it; two relation Areas do not pull each other's cards |
| RL34 | The Area panel's graph layout section: "Arrange this Area’s spawned cards and their links. Dragging a card wakes its neighbors.", "Runs while workspace physics and Area attraction are enabled.", a toggle "Graph layout", the five settings with their ranges and descriptions (R49), "Restore graph defaults"; a grouped Protein Area shows "Grouped rows use their group placement." instead |

**A colour rule**

| # | Behaviour |
| --- | --- |
| RL35 | A rule has a name (at most 128 bytes, no NUL), on or off, a target "Card" or "Link", a mode ("Match all conditions" or "Match any condition"), up to 32 conditions, and colours |
| RL36 | At most 128 rules per Area |
| RL37 | A card rule sets any of "Card background", "Card text", "Card border"; a link rule sets "Link and label"; each is "Unchanged", "Specific color" (any colour, with transparency) or a theme colour; a rule must set at least one |
| RL38 | The theme colours offered are the 19 colour tokens by name: "Panel background", "Interface text and icons", "Accent and focus", "Warning", "Error", "Canvas background", "Canvas grid", "Table grid", "Sand background", "Sand border", "Sand text", "Clock track", "Clock events", "Clock overlapping events", "Clock present marker", "Clock secondary text", "Edit mode connections", "Edit mode connection fill", "Controls corner color" |

**Conditions**

| # | Behaviour |
| --- | --- |
| RL39 | "Record quantity": the Record's quantity (in a card rule the card's Record; in a link rule the "Source Record" or the "Destination Record") compared with a number; a Record with no quantity, or one that is not a decimal, never matches, not even "Does not equal" |
| RL40 | Comparisons: "Equals", "Does not equal", "Higher than", "At least", "Lower than", "At most", "Between" ("From" and "To", each end included or excluded); compared exactly as decimals (9007199254740993.125 is told apart from 9007199254740993.126); a number of at most 64 characters, spaces around it ignored; "From" must be below "To", or equal with both ends included |
| RL41 | "Record assertion or link": the Record (or the chosen end) has — or has not: "Has a matching assertion" / "Has no matching assertion" — an assertion in the chosen direction ("Outgoing": the Record asserts it; "Incoming": it points at the Record; "Either direction") whose concept matches, with an optional quantity comparison and a unit filter |
| RL42 | Concept matching: "Exact concept" — the concept's identity or name equals the text; "Concept family and counts-as" — the concept is the named one or one that counts as it; "*" matches any concept |
| RL43 | Until the Record's relation context has arrived, an assertion condition matches neither way |
| RL44 | "This link's assertion" (link rules only): the arrow's own assertion, matched by concept, optional quantity and unit |
| RL45 | "Unit filter": "Any unit"; "Unitless only" (no unit); "Specific unit" — the unit's identity or name equals the text, with no conversion ("Unit name or UID (no conversion)": "kg" never matches "g") |
| RL46 | Concept and unit texts must not be blank, at most 128 bytes, no NUL; spaces around them are ignored |

**How rules combine and what they colour**

| # | Behaviour |
| --- | --- |
| RL47 | Only rules that are on and aimed at the target count, top to bottom; a rule without conditions always matches ("This rule always matches.") |
| RL48 | For each colour, the first matching rule that sets it wins; a colour no matching rule sets keeps the card's or arrow's own style ("Rules run top to bottom. The first match for each color wins; unmatched colors use the underlying style.") |
| RL49 | A rule's colour beats the card's own style for that colour; when no rule sets it any more, the card's own colour comes back |
| RL50 | A theme colour follows the theme: changing the theme, or that token on the card, changes the colour shown |
| RL51 | "Card background" colours the card and every panel inside it; "Card text" its text and icons; "Card border" its border, at least 1 px thick (a thicker border keeps its thickness) |
| RL52 | "Link and label" colours the line, the arrowhead and the label |
| RL53 | Colours are worked out again with every new result: a card or arrow whose data stops matching returns to its own colours. **changed** |
| RL54 | The component authoring inspector names a rule-controlled token's source "(Relation color rule)"; an authored change to such a token is refused: "<token> is controlled by a Relation color rule; edit that rule first." |

**The rule editor** — in the edit panel's Areas tab, for the selected Area with arrows on (not for match-only filters)

| # | Behaviour |
| --- | --- |
| RL55 | Heading "Relation color rules" and the sentence quoted in RL48 |
| RL56 | Closed: one line per saved rule, "<name> · Card · on" (or "Link", "off"), and a button "Configure color rules", which opens the editor on a copy of the saved rules |
| RL57 | Open: "Add card rule" and "Add link rule"; then per rule a heading "<n> · Card" or "<n> · Link", a field "Rule name", buttons "Enabled"/"Disabled", "Move up", "Move down", "Delete rule", a toggle "Match all conditions"/"Match any condition", its conditions, "Add condition" and its colour choices; at the end a status line, "Apply color rules" and "Discard changes" |
| RL58 | A new card rule: "Card color", on, all conditions, one "Record quantity" condition "At least" 0 with any unit, background "Warning". A new link rule: "Link color", on, one "This link's assertion" condition for "*" (exact, no quantity, any unit), colour "Accent and focus" |
| RL59 | A condition shows: "Condition" ("Record quantity", "Record assertion or link", and in link rules "This link's assertion"; a change resets the condition); in link rules "Endpoint" ("Source Record"/"Destination Record"); for assertions "Concept name or UID (* matches any)" with "Exact concept"/"Concept family and counts-as", "Assertion direction" ("Outgoing", "Incoming", "Either direction") and "Has a matching assertion"/"Has no matching assertion"; "Quantity comparison: on"/"Quantity comparison: off" (not for "Record quantity"); a dropdown "Quantity comparison"; a field "Quantity", or "From" and "To" with "Include lower endpoint"/"Exclude lower endpoint" and "Include upper endpoint"/"Exclude upper endpoint"; "Unit filter" and, for a specific unit, "Unit name or UID (no conversion)"; "Remove condition" |
| RL60 | "Add condition" adds a "Record quantity" condition ("At least" 0; the card's Record, or the source Record in a link rule); turning a quantity comparison on starts it at "At least" 0 (To 10, both ends included) |
| RL61 | "Specific color" starts at #6366F1, opaque, and shows a colour picker named after the colour, with transparency |
| RL62 | Text fields: one line, at most 128 characters, 22 px text, captioned above (13 px), as wide as the panel, at least 30 px tall; named by their caption |
| RL63 | The status line: after a refused Apply, "Check quantities, range endpoints, units and color choices before applying."; otherwise, live as the rules are edited, "Some rules are incomplete or have invalid quantities or ranges." or "Ready to apply. Matching colors update with Record data and theme tokens."; any change clears the refusal. Fields and status are checked every frame. **changed** |
| RL64 | "Apply color rules" saves the rules into the Area's settings and closes the editor; "Discard changes" closes it without saving; nothing is recoloured before Apply |
| RL65 | No more than 128 rules or 32 conditions are added (the buttons do nothing); "Move up"/"Move down" stop at the ends; "Delete rule" and "Remove condition" ask nothing and have no undo |
| RL66 | Every editor action rebuilds the whole edit panel. **changed** |
| RL67 | Every editor action, typing and colour picking is ignored unless the edit panel is open on the Areas tab and the Area belongs to this canvas |
| RL68 | An open editor keeps its draft when the panel closes and shows it again on return; the draft is not saved with the workspace |
| RL69 | The dropdowns are the shared ones: Enter or a click opens, Tab moves through the choices, Enter chooses, Escape closes keeping the caption |

**Saved, restored, closed**

| # | Behaviour |
| --- | --- |
| RL70 | Saved with the workspace as an Area: shape, place, size, name, its Protein (query, source, card settings, arrows, colour rules) and its graph layout settings |
| RL71 | An Area with invalid settings (for example more than 128 rules, a rule with no colour, an impossible range) is skipped on restore and reported in "Workspace restored with compatible items. …" as "Areas: N skipped (…)" |
| RL72 | Layout settings that older saves kept with the Protein are moved to the Area's layout on restore |
| RL73 | Removing it removes the Area (the shell's deletion question); its cards and arrows go with it; its Records are kept |
| RL74 | Tutorial: the practice step that opens the Record views places a relation Area on the practice Cell showing the sample Record and the first practice Record |
| RL75 | Custom Castles keep it as an Area with all its settings |
| RL76 | English only: no i18n keys |
| RL77 | Laboratory: "relation_castle_area_tab_opens_and_edits_spawn_configuration" places it from the store, opens the Areas tab with it selected, sets "Node repulsion" to 75 and turns the layout off and on keeping its tuning. The rule checks (exact comparisons and ranges, first match per colour, all/any, rules off, assertion direction, families and units, link endpoints, validation, colours following tokens and giving back the card's own, recolouring on new data, Apply/Discard/Move, colour picker, actions ignored outside Edit mode) are ordinary tests, not Laboratory cases |

### Where the new core would change what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| RL21 | links and rule colours only among the 200 cards of the page shown | one membership, no pages: every Record of the result is a member, links among all members, cards built in full only when shown large enough | **changed** (`05u` #31, `05g` §6, `05y` §5, `01b` R29) |
| RL19, RL53 | each result lists every link again and works out every card's colours again; whole row sets are compared | row changes: only Records whose links or colour inputs changed are worked out again; an unchanged result costs nothing | **changed** (`05f` §3–4) |
| RL13 | applying rules asks the whole query again | a change of demand: only the colour inputs the rules add (quantity, unit, relation context, families) are asked for | **changed** (`05f` §7) |
| RL20 | on a hidden workspace the query keeps receiving whole results; links and colours wait | the query pauses too (the Protein Area's) and catches up once when shown; nothing is held or worked out while hidden | **changed** (`05e` §11) |
| RL63 | the editor's fields and status line are checked every frame | updated when a field changes; nothing runs while idle | **changed** (`04` principle 6) |
| RL66 | every editor action rebuilds the edit panel | only the rule that changed is rebuilt; focus and scroll stay | **changed** (`05e` §4) |

### Cross-references

- **Built by other components, used here.** The cards, the query, the 200-per-page paging, the card toolbar and accordion,
  the toggles "Assertion arrows" and "New Records: title only", and presentations: the Protein Area (already
  rebuilt; `05y`). The query editor ("Configure Protein"): the Protein Castle (PC). The force layout, its five
  settings and its panel section (RL31–RL34): the Area — the Dynamics workstream's graph layout (`crates/dynamics`
  "Graph layout", `01b` R24–R27 and R49, `05g` §6); the arrows on the new core are the Stage's edge primitives
  (`05y` §7). The dropdowns and the colour picker: the shared controls. The edit panel and its Areas tab: the shell
  (Edit mode; `lince-workspace` EM13 already lists "relation-style editing also need[s] the Areas tab open").
- **Parts of this component used elsewhere.** The rule colours enter every themed part through theme resolution (they win
  over a card's own tokens), the component authoring inspector and its refusal (RL54, canvas host). Nothing else
  embeds the arrows: in the product they exist only for relation links.
- **Lines that belong to the shell, the Program or the backend.** Shell: RL1–RL4 (store entry, placement, the
  physics switch, the Area limit), RL54 (canvas host authoring), RL70–RL75 (saving, restore and its recovery
  message, deletion, tutorial, custom Castles). Backend: RL10–RL12 (the links and relation-context includes, family
  membership), RL16 (link identities and names), RL15 (only links whose two ends are shown: R28, "owner to confirm").
- **Acceptance.** Workload H1 (`01` §13.1, `04d` §1): 1,000 linked cards under physics, dragged, panned and zoomed
  while moving.
- **Open.** `05y` §12 lists "arrows for links whose both ends are shown" among the Protein Area's checks: if the
  rebuilt Protein Area already draws them, RL15–RL27 are covered there and only the colour rules and their editor
  remain for this list. RL4 (no Area-limit check from the store) looks like a defect, not a behaviour to keep.

---

## PC — the Protein Castle

Sources: `native/protein_castle.rs` (753), `protein_castle/ui.rs` (1,227), `protein_castle/tests.rs` (361, four
Laboratory cases) — 2,341 lines in all. Read for *what* only: the query model `presentation-models/src/queries.rs`
(583) and `queries/draft_query.rs` (119); the backend's `protein-authority/src/query/validation.rs` (178),
`protein-authority/src/query/record_schema.rs` (74), `engine/src/vocabulary.rs` (584, binding a query's meanings),
`protein/src/meanings.rs` (102), `engine/src/actions/dispatch/saved_proteins.rs` (87); the parts of the Protein Area
that open, drive or mirror it: `protein_area.rs` (1,576), `protein_area/ui.rs` (1,158), `protein_area/model.rs` (291),
`protein_area/filter.rs` (244), `protein_area/presentation.rs` (722), `presentation/ui.rs` (582),
`presentation/tests.rs` (854); the other components that open it: `castle_feed.rs` (357), `time_castle/source.rs` (344),
`access_control/ui.rs` (1,800), `workspace_sync.rs` (2,061), `demeter_castle.rs` (1,395), `custom_castle.rs` (605),
`canvas_item.rs` (992), `instinct/practice.rs` (2,224), `instinct/practice/tests.rs` (1,430); `practice_cells.rs`
(242); `canvas_host/registry.rs` (249), `canvas_host/lifecycle.rs` (386), `canvas_host/snapshot.rs` (430);
`deletion.rs` (515); `workspace.rs` (3,137, one Laboratory case) and `workspace/recovery.rs` (731); `sand_store.rs`
(693) and `edit_mode.rs` (3,116) for the store; `controls.rs` (255); `laboratory/interface.rs` (1,964: the mandatory
Protein Area case drives this editor), `laboratory/interface/protein_lifecycle.rs` (260, an ignored expanded case),
`laboratory/catalogue.rs` (102). Design `01` §9.1–9.2 and §9.6, `05k` "Protein Castle (a saved query)" and "Results
as a table". It has no i18n keys, no handbook text outside `.lingua` files, and sends and receives no named events.

A Castle holding one Protein — a name, a slug and a query — as a form on the left, with that query's live results on
the right as a paged list of property–value blocks (the product's "table"). It runs, stops and saves the query as a
named Protein, loads saved ones, and can hand its results to the Protein Area as cards ("Change presentation…"). The
same Castle is the query editor that the Protein Area, Area filters, the Assertion Castle and the Time Castle open for
their own queries; there its results are theirs. The Protein Area itself (cards, presentations, its statuses) is not
listed here; only what this Castle adds on top of it.

**What it shows**

| # | Behaviour |
| --- | --- |
| PC1 | A Castle 720 × 680 by default, on the panel background, 12 px padding; content beyond its edges is clipped |
| PC2 | A header: "Protein" (22 px) and five icon buttons named "Run this query and keep results live", "Stop receiving results", "Open saved Proteins", "Save this query as a named Protein. An existing slug updates that Protein." and "Remove this Castle from the workspace" |
| PC3 | Below it, side by side and 16 px apart: the form (55 % of the width) and the results (45 %), each scrolling on its own |
| PC4 | The wheel scrolls the column under the pointer, 24 px per line, and never pans the canvas |
| PC5 | The status starts as "Draft"; nothing runs until "Run" |

**The Protein in the form**

| # | Behaviour |
| --- | --- |
| PC6 | A new Protein: name "Protein", slug empty, query: Records, an empty "All" group, no sorting, no included data, all properties, no aggregate, limit 100 |
| PC7 | "Name" and "Slug": one-line fields of at most 256 characters each (a saved or placed Protein may hold up to 1,024 bytes each) |
| PC8 | Every other field: one line, 16 px, at least 80 px wide, at most 4,096 characters, named by its help text |
| PC9 | Typing changes the Protein at once, except while an input method is composing or a paste is pending; list fields split at commas, trim each value and drop empty ones. Fields are checked for changes every frame. **changed** |
| PC10 | After each change the results stay but are no longer current, and the status shows the draft's first problem or "Draft · run to update results" |
| PC11 | A change that would make the Protein too large (over 128 KiB encoded, nested deeper than 32 levels, more than 4,096 values) is undone in the field: "Protein is too large; the last edit was not applied"; by a button: "Protein is too large" |
| PC12 | Every button and choice rebuilds the whole form. **changed** |

**Source**

| # | Behaviour |
| --- | --- |
| PC13 | "Source" and a dropdown named "Changing source resets query options" with 20 sources: "Record", "Promise", "Decision", "Fact", "Concept", "Lingua", "Assertion", "Transfer", "Transfer settlement preview", "Transfer bulk completion preview", "Auth", "Karma", "Karma rule", "Timeline", "Calendar", "Schedule", "Entry", "Frequency", "Recurrence", "Nearby" |
| PC14 | Choosing one resets the query to that source's start, name and slug kept: "Calendar" and "Schedule" get a rolling window of 0 days back and 30 ahead in "UTC" and no limit, and "Schedule" sorts by "#task" descending; sources without a row limit (Auth, Frequency, Timeline, Recurrence, the two transfer previews) get none |

**Filters**

| # | Behaviour |
| --- | --- |
| PC15 | "Filters", then the query's groups. A group: on Record, Promise, Transfer and Karma a dropdown "Match conditions" ("All"/"Any"); elsewhere the word "All" |
| PC16 | "Add a condition" adds the source's first condition (Record: "Text contains"); "Add a nested group" adds an empty "All" group, on nesting sources and while less than 9 levels deep; beyond 10 levels the form shows "Maximum group depth" |
| PC17 | At most 128 items in a group: "Use at most 128 items in a group" |
| PC18 | Each item has "Move earlier", "Move later" and "Remove" (no question, no undo); moves stop at the ends |
| PC19 | A condition: "Is"/"Not" ("Negate this condition") on nesting sources; a dropdown "Condition" with the source's conditions (choosing one resets its values); then its values |
| PC20 | Record conditions: "Text contains", "Kind", "Slug", "Identity", "Assertion", "Organ", "File origin", "Organ in", "Quantity =", "Quantity <", "Quantity ≤", "Quantity >", "Quantity ≥", "Work date", "Relation", "Within", "Near" |
| PC21 | Other sources: Promise "State in", "Identity"; Calendar and Schedule "Text contains", "Kind", "Slug", "Identity", "Record eq" and the five quantity comparisons; Fact "Record eq", "At since", "At before", "Classified in", "Cause kind eq", "Assertion"; Timeline "Classified in", "At since", "At before"; Entry "Record eq", "Classified in"; Recurrence "Record eq", "At since", "At before"; Karma rule "Record eq", "Identity"; Concept "Assertion", "Identity", "Slug"; Lingua "Identity", "Slug"; Assertion "Assertion", "Identity"; Transfer settlement preview "Identity", "Quantity ="; Transfer bulk completion preview "Identity", "Occurrence in"; Karma "Kind", "Identity", "Slug", "Status in"; Transfer "Identity", "Slug", "Assertion", "Record eq", "State in", "Status in", "Viewer role in", "Invitation state in", "Person eq", "Unit eq", "Window end before", "Window end after", "Revision eq", "Revision lt", "Revision lte", "Revision gt", "Revision gte"; Decision, Auth, Frequency and Nearby: none |
| PC22 | New values: "Relation" kind "assigned-to", direction out, any target; "Within" Record empty, kind "part-of", include self off; "Work date" field due, op eq, value empty; "Near" of empty, 100 meters; list conditions empty; revision comparisons 0; quantity comparisons "0"; the rest empty |
| PC23 | Value controls, each captioned with its name ("Kind", "Direction", "Other", "Include self", "Meters"…): choices for "Direction" ("Out", "In", "Both"), "Higher" ("From", "To"), a work date's "Field" ("Start", "Due") and "Op" ("Eq", "Lt", "Lte", "Gt", "Gte", "Exists"); "Any target"/"Specific target" ("Choose any target or one specific Record"), then "Target Record slug or UID"; "On"/"Off" for yes-or-no values; "Values separated by commas" for lists |
| PC24 | Text values named "Concept name or UID; descendants and counts-as membership are included" (Assertion), "Date: YYYY-MM-DD; ignored for Exists", "Relation name, such as assigned-to", "Record kind", and otherwise "Property value" |
| PC25 | Calendar and Schedule show their window first: "Rolling schedule window" with "History in days", "Future in days", "Timezone, for example America/Sao_Paulo"; a fixed window: "Fixed schedule window", its settings as text, and "Use a rolling window" ("Follow the current date"), which makes it 0 days back and 30 ahead in the same time zone |

**Sorting**

| # | Behaviour |
| --- | --- |
| PC26 | "Sorting" on the sources that sort: Record, Schedule, Transfer, Karma |
| PC27 | "Add a property sort. Earlier rules have higher priority." adds the source's first sort field, ascending; on Record also "Add a numeric assertion priority" ("#task", descending) and "Add a relation sort" (relation name empty, higher "From") |
| PC28 | Each rule: its number (1, 2, …), "Move earlier", "Move later", "Remove"; a dropdown "Sort direction" ("Ascending"/"Descending") and a field dropdown — Record: "Title", "Description", "Slug", "Kind", "Quantity", "Concept name", "Assignee name", "Start date", "Due date", "Created at", "Updated at"; Transfer: "Identity", "Slug", "Title", "Revision", "Status"; Karma: "Object kind", "Identity", "Slug", "Status", "Created at", "Updated at" |
| PC29 | An assertion sort shows "Assertion (#name)" and a field "Numeric assertion, for example #task. Missing values follow numbered tasks."; a relation sort shows "Kind" (a field named "Property value") and "Higher" ("From"/"To") |

**Aggregate, fields, included data, limit**

| # | Behaviour |
| --- | --- |
| PC30 | "Aggregate" on Record, Fact and Timeline: "Aggregation" — "None", "Count", "Sum" (Timeline has no "Count"); once chosen, "Group by" with Record "Total", "Kind", "Concept"; Fact "Total", "Concept", "Cause kind", "Classification", "Day", "Month"; Timeline "Day", "Month"; a new aggregate groups by the first. The dropdown's caption shows the stored operation in lower case ("count", "sum") |
| PC31 | Record only, "Fields": "All properties"/"Selected properties" ("Choose returned properties. Identity and Kind are always included."); switching to selected starts with "Title" and "Quantity" |
| PC32 | Selected properties: one line each with "Remove this property from the results", and "Add an output property" ("+") offering those not chosen of 29: "Title", "Description", "Slug", "Quantity", "Concept", "Assertions", "Assignees", "Estimate min", "Spent seconds", "Running since", "Work logs", "Unit", "Organ", "Concept name", "Created at", "Updated at", "Created hlc", "Start date", "Due date", "Facts", "Promises", "Links", "Threads", "Availability", "Extension", "Projected", "Contact", "Conversations", "Reference reads" |
| PC33 | Record only, "Include": "Facts", "Promises", "Links", "Threads", "Availability", "Extension", "Projection", "Contact", "Conversations", "Reference reads", each with "Include this data"/"Exclude this data" |
| PC34 | Included data starts as: facts limit 10; promises with no state; links of every kind, both directions, depth 1; threads with 50 messages; extension namespace "work"; projection at empty; the others plain on/off; their values are editable as in PC23–PC24 |
| PC35 | "Limit" on sources that have one: "Maximum rows; blank means unlimited. Aggregate behavior is defined by the source." |

**Checks before running or saving** (the first that applies becomes the status)

| # | Behaviour |
| --- | --- |
| PC36 | "Complete every condition before running or saving"; "Add a condition or remove the empty group"; "Add at least one value"; "Limit must be positive; leave it blank for unlimited rows"; "<Limit, Depth, Messages limit, Revision …, Past days or Future days> must be a whole number"; "Distance must be a number"; "Distance must be finite and nonnegative"; "Use at most 16 sort rules"; "Protein is too large or malformed" |
| PC37 | Per source: "This source supports All conditions only"; "This source does not support Not conditions"; "<condition> is not supported by <source>"; "Use one <condition> condition for this source"; "Relation sorting requires Records"; "This sort property is not supported by the source"; "This grouping is not supported by the source"; "Timeline uses sums"; "Remove sorting when using aggregation; the backend orders groups"; "Selecting output fields requires Records"; "Included data requires Records"; "This source does not support a row limit"; "Invalid condition"; "Invalid group"; "Missing filters" |
| PC38 | The backend's admission rules, each prefixed "encountered unexpected or invalid data: ": a work date not written YYYY-MM-DD, groups nested more than 10 levels, a file origin outside a Record query or invalid, sorting Records by identity; decoding errors as the parser writes them |

**Running and stopping**

| # | Behaviour |
| --- | --- |
| PC39 | "Run": an invalid draft gives its problem; no connection gives "No Cell connection"; otherwise "Resolving selected meanings…" while the backend turns the query's concept names (Assertion and unit filters, relation names, "#name" sorts, included link kinds) into exact Concept identities |
| PC40 | The form then holds the resolved query: names typed become identities (name and slug kept) |
| PC41 | Resolving refused: the backend's reason, e.g. "Choose a saved Concept identity for `<name>`", "`<name>` names several concepts (…); choose a Concept identity", "Use a query of at most 128 KiB", or a missing read permission; no query back: "Selected meanings could not be resolved"; the draft changed meanwhile: "Draft changed; run the query again" |
| PC42 | Then "Loading…", and "Live" once results arrive; the results are live: each new answer is the whole result and replaces the list. **changed** |
| PC43 | "Run" again ends the previous run first |
| PC44 | Results of an older draft: "Draft changed · showing previous query" |
| PC45 | While saving, or after "Saved…", current results keep the saved status |
| PC46 | "Stop": the live results end and the last ones stay: "Stopped · last results"; "Run" starts again |
| PC47 | A backend error on the results: its message; the last results stay, no longer current |
| PC48 | The Cell connection lost: every Protein Castle shows "Connection closed · results may be stale"; a pending save ends; results stay |
| PC49 | Answers to a run that was stopped or replaced are ignored |
| PC50 | Where it runs: on its own, on the local Cell; as an Area's editor, on that Area's source (the local Cell or the remote Organ's session; a practice Area's editor on the practice Cell); as the Time Castle's editor, on the Cell it names |

**The results**

| # | Behaviour |
| --- | --- |
| PC51 | First the status (14 px, its full text as tooltip); then "N rows" (18 px) with "Previous 20 results" and "Next 20 results"; then "Change presentation…" and "Undo presentation"; then "Page p / m" (m at least 1) |
| PC52 | 20 rows per page; Next and Previous stop at the ends; the page stays in range when the result shrinks. **changed** |
| PC53 | Each row: its position, counted across pages (page 2 starts at "21"), then, for each column the row has, the column's title and the value (14 px); a 1 px accent line marks the row on its left |
| PC54 | Columns: every property name found in any row, sorted by name; only the first 64 are shown |
| PC55 | Titles: "Title" (head), "Description" (body), "Identity" (uid); other names capitalised with "_" read as spaces ("Kind", "Quantity", "Due date") |
| PC56 | Values: text as it is, nothing for none, numbers, lists and objects as JSON text; cut at 512 characters, the whole value as tooltip. **changed** |
| PC57 | An aggregated query lists its groups as rows (e.g. "Value" 8 and "Count" 2) |
| PC58 | A result of 10,000 rows still builds only one page |

**Results as cards** (hands over to the Protein Area's presentations)

| # | Behaviour |
| --- | --- |
| PC59 | "Change presentation…" needs a Record query without aggregation ("Presentations need a Record query without aggregation") and opens the Protein Area's presentation panel in the edit panel, starting from a "Record Castle" of the result's Record properties |
| PC60 | Applying it places a square Protein Area 640 × 640, 600 units to the right of the Castle, named after the Protein (blank: "Protein presentation"), showing the Castle's current results as cards at once, then its own live results; the Castle stops its own results and becomes that Area's editor |
| PC61 | "Undo presentation" removes that Area and runs the Castle's query again; refused while a card has unsaved edits or a presentation of its own: "Save local Record edits and undo individual presentation changes before returning to the table"; the last 20 presentation changes undo in turn |
| PC62 | In an Area's editor both buttons act on that Area's presentation |

**Saved Proteins**

| # | Behaviour |
| --- | --- |
| PC63 | "Open saved Proteins" needs a connection ("No Cell connection") and replaces the form with "Saved Proteins" (18 px): one button per saved Protein (its title, or "Protein"; its slug as tooltip), or "No saved Proteins"; status "Loading saved Proteins…", then "Saved Proteins" |
| PC64 | Saved Proteins are the Cell's Records of kind protein with a quantity above 0, by title; the list is live |
| PC65 | Choosing one replaces name, slug and query and closes the list; the status is as after any edit (PC10); unreadable: "Cannot load Protein: <reason>"; in an Area filter's or the Time Castle's editor, a Protein that is not a Record query: "Area filters need a Record query" |
| PC66 | The same icon closes the list without loading |

**Saving**

| # | Behaviour |
| --- | --- |
| PC67 | "Save" needs a valid draft (else its problem), a name and a slug ("Name and slug are required to save a Protein") and a connection ("No Cell connection"); then "Saving…", and "Save" does nothing until the answer. **changed** |
| PC68 | It stores a Record of kind protein: the slug, the name as title (both trimmed), the query as formatted JSON as description, quantity 1; an existing slug updates that Protein and brings one at quantity 0 back to 1; the stored query has its concept names resolved |
| PC69 | Success: "Saved", or "Saved · " followed by the backend's warnings joined by "; "; the form takes the stored query (name and slug kept) |
| PC70 | Refusals: the backend's message, e.g. "slug `<slug>` is a <kind> record, not a saved protein", "invalid Protein: …", or a concept that cannot be resolved |
| PC71 | Saving and the saved list always use the local Cell (the practice Cell for a practice Area's editor), even in the editor of an Area that reads another Organ |

**As another component's query editor**

| # | Behaviour |
| --- | --- |
| PC72 | Opened by the Protein Area's "Configure Protein", Area filters, the Assertion Castle's "Protein" and the Time Castle's source (PC85); the opener places it |
| PC73 | Each edit writes the draft into the Area's query and stops the Area (its cards go) until "Run"; the editor keeps its last results, no longer current |
| PC74 | "Run" resolves meanings, writes the resolved query into the Area and starts it: "Loading Area data"; from then on its results and status are the Area's |
| PC75 | "Stop" stops the Area |
| PC76 | For an Area filter or the Time Castle the source is fixed ("Record" as plain text) and there is no Aggregate, Fields, Include or Limit; for the Time Castle also no "Add a property sort" nor "Add a relation sort" |
| PC77 | An editor is not saved with the workspace; closing it leaves the Area as last written (stopped, if edited without running) |
| PC78 | After "Change presentation…" the Castle is that Area's editor, so after a restart only the Area remains |

**Saved, restored, closed**

| # | Behaviour |
| --- | --- |
| PC79 | Saved with the workspace: its workspace, name, slug and query as typed (unfinished or invalid too), position, size, placement and own style. Not saved: results, page, the saved list, status, presentation history |
| PC80 | Restored in place at the same size, not running ("Draft", no results) |
| PC81 | A saved Castle that is invalid (a name or slug over 1,024 bytes, a query too large or without a source and filters, a bad position or size) is skipped and reported in "Workspace restored with compatible items. …" as "Protein Castles: N skipped (…)" |
| PC82 | "Remove this Castle from the workspace" asks the shell's deletion question ("Delete 1 canvas item(s)?") unless that is turned off; removing it ends its live results and saved list, and later answers are ignored; the Time Castle's editor closes at once |
| PC83 | Store entry "Protein Castle", "Build a query and browse live results.", "720 × 680", an entry of its own in the Castles group; placed at the centre of the view on the active workspace, shrunk to the visible window less 48 px at the current zoom |
| PC84 | Component kind "protein" ("Protein Castle", "A live query and its result components. query is the ordinary Protein JSON, with referenced Record UIDs also listed in bindings."): settings name (default "Protein", at most 1,024 bytes), slug (at most 1,024), query (at most 65,536 bytes); up to 32 bindings, which must list every Record identity in the query ("List the query's referenced Record UIDs in bindings."); "Invalid Protein query JSON."; an invalid draft is refused with its problem; placing does not run it |
| PC85 | Other components open it on their own query: the Time Castle's source editor ("Clock schedule", "Apply schedule source"), access control ("Authority selector" with "Use this selector in the policy"), workspace sync ("Workspace read ceiling" with "Use this selector"), Demeter ("Shopping — <name>", run at once); custom Castles keep its draft and place it again, not running |
| PC86 | Tutorial: the practice steps that preview a Protein or present its properties open the practice Area's editor, set it to the two sample Records and run it ("The query editor is unavailable. Skip or Close."). Each query field also carries a tutorial marker naming its place in the query, which no lesson reads today |
| PC87 | Keyboard: every control is reached with Tab; a dropdown opens with Enter or a click, Tab moves through its choices, Enter chooses, Escape closes it keeping its caption and gives focus back to it |
| PC88 | Laboratory: nested filters keep exact quantities and incomplete drafts are refused; form controls, saving and restoring an unfinished draft without running; filter, sort, save, load, live update and aggregate on a real Cell; late answers, errors and 10,000-row results; the workspace case restoring position, size and an unfinished query; the mandatory Protein Area case, which drives this editor by keyboard and pointer ("Add a condition", "Condition", "Kind", "Record kind", "Run this query and keep results live") |
| PC89 | English only: no i18n keys |

**Statuses**

| # | Behaviour |
| --- | --- |
| PC90 | The statuses this Castle sets itself: "Draft", "Draft · run to update results", "Resolving selected meanings…", "Loading…", "Live", "Draft changed · showing previous query", "Draft changed; run the query again", "Selected meanings could not be resolved", "Stopped · last results", "No Cell connection", "Loading saved Proteins…", "Saved Proteins", "Saving…", "Saved", "Saved · <warnings>", "Name and slug are required to save a Protein", "Protein is too large", "Protein is too large; the last edit was not applied", "Use at most 128 items in a group", "Cannot load Protein: <reason>", "Area filters need a Record query", "Connection closed · results may be stale", "Loading Area data", "Presentations need a Record query without aggregation", "Save local Record edits and undo individual presentation changes before returning to the table"; besides these, the checks of PC36–PC38, the backend's messages, and in an editor its owner's statuses |

### Where the new core would change what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| PC52, PC51 | pages of 20 with "Previous 20 results", "Next 20 results" and "Page p / m" | one continuous list of uniform rows: only the rows in view exist (about 40), the visible range is the query's demand, positions 1…N | **changed** (`05u` #31, `05k` "Results as a table", `05f` §7) |
| PC42, PC44, PC47 | each answer is the whole result, compared with the last; the page is rebuilt | row changes: rows inserted, updated or removed; only changed rows are redrawn; columns change only when a property appears or goes | **changed** (`05f` §3–4) |
| PC67–PC69 | "Saving…", one save at a time; "Saved" and the saved list's new entry wait for the backend | shown at once, in the saved list too; "Save" stays available; a refusal takes it back with its reason; the form takes the resolved identities when the receipt comes | **changed** (`05f` §8) |
| PC12 | every button and choice rebuilds the whole form | only the part changed is rebuilt; focus stays on the control used | **changed** (`05e` §4) |
| PC42, PC64 | results and the saved list stay live for a Castle off screen or on a hidden workspace | built only while shown large enough; both queries pause while hidden and catch up once when shown | **changed** (`05e` §11) |
| PC59–PC62, PC72–PC75 | the Protein Area, Area filters, the Assertion and Time Castles and the presentation panel call it directly, and it writes into them | named events inside a boundary: "edit query" opens it; "query changed", "run" and "stop" reach the owner; the owner's results come back as its results | **changed** (`05e` §10) |
| PC9 | fields checked for changes, and queued requests sent, from a check every frame | a field's change, or a request, wakes it; nothing runs while idle | **changed** (`04` principle 6) |
| PC51, PC56 | the full status and full values exist only as hover tooltips | readable from the keyboard: a focused value or status gives its full text, and its name to screen readers | **changed** (X3) |

### Cross-references

- **Built by other components, used here.** The dropdowns, one-line fields and icon buttons: the shared controls. The
  presentation panel, the cards it makes, "Undo presentation"'s history and their messages ("Fields or local edits
  changed. Review this updated preview and apply again.", "Could not apply this presentation. The source may be
  closed or the workspace may have reached its Area limit.", …): the Protein Area (already rebuilt). The deletion
  question, placement and credits: the shell. The Time Castle's source controls inside its editor ("Data source:
  local Cell", "Use local Cell", "Cell organ UID", "Use this Cell", "Assertion sorting sets work order: …", "Apply to
  save this source to the clock and close the editor", "Choose a valid Cell and Record query for the clock", "Choose
  a Protein from this practice Cell.", "Enter a Cell organ UID"): the Time Castle. The "Use this selector…" buttons:
  access control and workspace sync.
- **Parts of this component used elsewhere.** It is the query editor of the Protein Area ("Configure Protein" in the Area
  panel and the pencil "Configure Protein" on a selected Area in Edit mode; opened at the view centre, a second press
  brings the open one to the front, only in Edit mode) and so of the relation Castle (RL30); of Area filters; of the
  Assertion Castle ("Protein": 40 units to the right of it, any older editor closed first); of the Time Castle's
  source; and the selector editor of access control and workspace sync, Demeter's shopping query, a custom Castle
  part and the canvas host's "protein" component.
- **Lines that belong to the shell, the Program or the backend.** Shell: PC79–PC83 (saving, restore, recovery
  message, deletion question, store), PC84 (canvas host), PC85 (custom Castles), PC86 (tutorial). Backend: PC36–PC38
  (the query model's checks and admission), PC39–PC41 (meaning binding), PC64 and PC68–PC70 (saved Proteins),
  PC48 (the connection).
- **Open.** (1) Including "Links" with its default kinds "*", then "Run" or "Save": the backend's meaning binding
  resolves every link kind as a concept and has no "*" case, so both may be refused ("Choose a saved Concept identity
  for `*`") — read from the code, not run; to check against the product before porting. (2) PC78 looks like a
  defect (a Castle that made a presentation is lost on restart). (3) `05k` gives the Castle "up to 4 previews running at once, cancellable" (`01` §9.6); the product has
  no such limit in this Castle — a design addition, not parity.

---

## DE — The description

Sources: `native/description.rs` (682); `description/markup.rs` (298), `description/markup/retention.rs` (268),
`description/transclusion.rs` (385), `description/live.rs` (180), `description/assets.rs` (512),
`description/pictures.rs` (188), `description/raster.rs` (184), `description/diagram.rs` (116),
`description/tests.rs` (256), `description/tests/local_record_preview.rs` (268); the markup parser
`crates/presentation-models/src/markup.rs` (312) and its tests `crates/mobile-presentation/tests/markup.rs` (102). Read for what
the hosts and the embedded parts show (parts of each): `protein_area/rows.rs` (1,971), `protein_area/model.rs` (291),
`protein_area/placement.rs` (438), `protein_area/record_layout.rs` (1,571), `presentation-models/src/records.rs` (136),
`protein-authority/src/query/record_schema.rs` (74), `full_record.rs` (677), `full_record/window.rs` (141),
`record_binding.rs` (2,867), `record_binding/{dispatch (81), incoming (158), recovery (175), journal (322)}.rs`,
`save_feedback.rs` (303), `embedded_media.rs` (229), `embedded_media/model.rs` (1,198, strings only), `drawing.rs`
(1,141), `source_view.rs` (2,171), `source_view/incoming.rs` (97), `media_sand.rs` (616), `instinct/practice.rs`
(2,224), `instinct/practice/{tests (1,430), visual (290)}.rs`, `instinct/reader.rs` (549),
`thread_castle/message_view.rs` (440), `thread_castle/mentions.rs` (1,031), `ide/info.rs` (125), `component_push.rs`
(313), `interface/src/controls.rs` (255), `edit_mode.rs` (3,116, the label helper), `actions.rs` (731), `sand.rs`
(329), `sand_panel.rs` (185); backend `engine/src/sources.rs` (769), `engine/src/description_assets.rs` (163),
`nucleus/src/description_asset.rs` (100), `resources/src/{lib (186), reference (289), http (354)}.rs`;
`crates/i18n/src/lib.rs` (659); `laboratory/{catalogue (102), mod (315)}.rs`. Format and design: the model
`crates/boards/PARITY.md` (1,071) and its `DECISIONS.md` (216), `05ai` (107), `05ah` (225), `01` §7.3, §7.5, §9.4
(455). Five Laboratory cases, one of them the shader block's. No i18n key of its own (DE82). No handbook text outside
`.lingua` files describes it. Not read, by scope: the shader part (`description/shader.rs`, `description/shader/**`,
`shader_ball.wgsl`; see Cross-references).

The description shows and edits a Record's body, written in a Markdown-like markup. It is not an item of its own: it
is the body part of a Record's views (the full view, Record cards, field-template cards, the Shader Castle's
Record), and the same renderer shows message bodies, handbook and practice pages, the Source view's Records and the
code editor's Info text. It turns the text into blocks — paragraphs, headings, quotes, lists, tables as text rows,
code, pictures, Mermaid diagrams, stored drawings, other Records embedded live (transclusion) and live shader
previews — offers three modes ("Raw", "Pretty", "Side by side"), sends a clicked link to the Source view, the
Record's full view or a handbook page, and, while the body can be edited, inserts drawings and embedded Records
into the text.

**Where it is and what it shows**

| # | Behaviour |
| --- | --- |
| DE1 | It is a Record's "body" field (titled "Description" by the Record schema) inside another component's view; it has no store entry, item kind, factory or palette command of its own |
| DE2 | In a Record's full view ("Record Castle", 520 × 640) and in Record cards the body is editable and opens in "Pretty"; "Raw" and "Side by side" show the editor 280 px tall |
| DE3 | In field-template cards the body is read-only by default (a 280 × 100 field) and opens in "Pretty"; a template that makes it editable gets an editor 8 px shorter than the field (92 px by default) in "Side by side", under a 13 px "Description" label when the template shows labels, with a save-state line (DE16) |
| DE4 | The Shader Castle's Record shows its body in "Side by side" with the editor 480 px tall |
| DE5 | Above the content, a wrapping row with 6 px gaps: "Raw", "Pretty", "Side by side", and, when editable, "Draw…" and "Transclude…"; each button at least 30 px tall with a 14 px caption, the caption also its tooltip and accessible name, reached with Tab |
| DE6 | "Raw": only the editor; a read-only description shows its source as plain 14 px text |
| DE7 | "Pretty": only the rendered body; an editor that held the keyboard loses it |
| DE8 | "Side by side": the editor and the rendered body in one row, equal widths, 12 px apart, aligned at the top |
| DE9 | Switching to "Pretty" or "Side by side" first renders the editor's current text; switching never replaces the editor or its text |
| DE10 | Nothing marks the current mode; no shortcut switches modes; the mode is not remembered (DE79). **changed** |

**Its data**

| # | Behaviour |
| --- | --- |
| DE11 | A read-only description renders again, raw text included, when its host brings a new body |
| DE12 | An editable description edits the Record's collaborative body text (the Record text session): at most 65,536 characters, line breaks allowed, 14 px; typing shows at once |
| DE13 | An edit in one view reaches every other open view of the same Record — its editor and rendered body, in any mode — and every live query of that body; views of other Records are not touched; it is stored durably (there after a restart), in any script ("café", "日本語") |
| DE14 | While shown, the rendered body follows every change of the editor's text, local or from someone else; while hidden ("Raw") it waits until shown again |
| DE15 | Until the Record's text session is open and the body writable (opening, no write permission, failed), typing and pasting are ignored and "Draw…" and "Transclude…" do nothing, with no message. **changed** |
| DE16 | Save state, only in field-template layouts (a 12 px line above the buttons): "Opening Record…", "Saving locally…", "Saved locally · syncing…" ("Waiting for origin…" for a remote Record), "Waiting to sync…", "Saved locally · waiting for connection…", "Reconnecting Record… Your draft is kept.", "Not saved: {error}. Your draft is kept.", "Disconnected: {message}. Your draft is kept.", "Saved". A full view or a card shows no save-state line |
| DE17 | An edit left unsaved for 10 s gives the editor a warning-coloured border; a failed save an error-coloured border at once |
| DE18 | Unsaved text survives a lost connection and a restart, kept on the device until it syncs |
| DE19 | An empty body renders nothing; there is no placeholder |
| DE20 | The whole body is built and laid out when the description is made, whatever its length, shown or not; its pictures, diagrams and embedded Records start loading at once. **changed** |

**Text**

| # | Behaviour |
| --- | --- |
| DE21 | Paragraphs in the 16 px interface font across the full width, blocks 8 px apart; a single line break joins lines with a space; a hard break (two trailing spaces or "\\") starts a new line |
| DE22 | Headings "#" to "######" (and the underlined forms): bold, 26 px for level 1, 23 px for level 2, 20 px for levels 3–6; nothing else marks them |
| DE23 | Bold in the bold face; italic in the italic face (bold wins when both); "~~text~~" struck through; inline code in the same face on a translucent grey background |
| DE24 | Quotes: a 10 px inset with a 2 px accent-coloured bar on the left; nested quotes look the same |
| DE25 | Lists: "• " before each bullet item, "N. " before each numbered item counting from the list's first number; nested lists are not indented; a task item reads "[ ] " or "[x] " after its marker, as text that cannot be ticked |
| DE26 | A thematic break ("---") shows "────────────" |
| DE27 | Tables: one line per row, every cell followed by "   │   "; no grid, alignment or header style; the header row runs into the first body row's line (as the code reads) |
| DE28 | Code blocks (fenced with any language but "wgsl" or "mermaid", or indented): plain 14 px text in the interface font, 8 px padding, full width, long lines wrapped; no background, no colouring; the language is ignored |
| DE29 | Raw HTML shows as literal text; text escaped with "\\" shows literally and never becomes a link or an embed; footnotes and definition lists stay plain text |

**Links**

| # | Behaviour |
| --- | --- |
| DE30 | Link forms: "[text](target)", "<address>", "[[target]]", "[[Title\|target]]" (shows Title), "@slug" (letters, digits, "-" and "_"; not right after a letter, digit or "_", so "name@example.com" stays plain); none inside code or escaped text |
| DE31 | A link is accent-coloured and underlined |
| DE32 | A primary click on a link's text opens it; a click elsewhere in its paragraph is not taken |
| DE33 | A paragraph with links is one Tab stop: "←" and "→" select its previous or next link, wrapping around; Enter opens the selected one; nothing shows which one is selected. **changed** |
| DE34 | To screen readers that paragraph is a link named "Record links: {targets, comma-separated}. Arrow keys select a link; Enter opens it."; its tooltip: "Record links: ← / → to select, Enter to open". **changed** |
| DE35 | Opening drops surrounding spaces, a leading "record:" and a leading "@". An address (an http, https or file URL; anything with "/" or "\\"; starting with "."; ending ".lingua"), anything with ".lingua#", or a target starting "#" opens a "Source" view (680 × 720) at the centre of the view, resolved against the base address of the document or Record the description sits in; from a remote source, a reference whose base is a local file opens nothing |
| DE36 | In the tutorial's practice panel, a link to a practice page (slug or id) shows that page in the panel, the step and mode unchanged; in the handbook, a link opens that handbook page |
| DE37 | Inside a Record's view or a Source view, or for a Record id, a link goes through the Source lookup (a "Source" view opens): a known Record opens its full view ("Record Castle", 520 × 640) at the centre of the view and the lookup's view closes; otherwise the Source view stays, a web page also opening a link item (its address and "Open in browser") and a media file a viewer of its kind |
| DE38 | Anywhere else a slug opens that Record's full view directly, found by slug on the description's own source: the local Cell or the remote Organ it came from |

**Pictures**

| # | Behaviour |
| --- | --- |
| DE39 | "![alt](address)" is a block of its own: it splits its paragraph, and the text after it loses a quote's or a heading's style |
| DE40 | Accepted: "asset:" references (DE47); "data:" URLs in base64 of PNG, JPEG, GIF or WebP; http and https addresses; local paths and "file:" URLs in local descriptions only (a path without a scheme is read from the folder Lince was started in); relative addresses against the document's base address, where one exists (an online document cannot reference a local file) |
| DE41 | Anything else — another scheme, an address with a user name or password, a local file in a remote description, an address that does not resolve — shows nothing at all |
| DE42 | A frame titled by the alt text ("Image" without one); while loading it shows the alt text, or "Loading image…" without one |
| DE43 | Loaded: at its pixel width, never wider than the description, its height following its proportions; a GIF shows its first frame |
| DE44 | Limits: 8 MiB of data ("Image exceeds 8 MB."); 4,096 × 4,096 px and 64 MiB decoded (the decoder's own message); a data URL of another type or too long: "Unsupported or oversized embedded image."; a malformed one: "Invalid embedded image"; every failure reads "Image could not be loaded: {reason}" ("Image loader stopped." if the loader dies) |
| DE45 | Remote pictures are downloaded once into the local resource cache and reused; at most 4 pictures load at once, the others wait; pictures with the same address share one load |
| DE46 | The frame is a Tab stop, a group named by its title and described "Right-click or press the Menu key or F10 for media controls. Escape hides controls."; a right-click toggles a controls panel over its top (surface colour, at most 360 px tall, scrolling) holding the title, "Hide controls" and the picture's address (12 px); Menu or F10 shows it; Escape or "Hide controls" hides it and gives the keyboard back to the frame |

**Stored drawings and pictures**

| # | Behaviour |
| --- | --- |
| DE47 | "![…](asset:{Record id}/{64 hexadecimal digits})" shows a drawing or picture stored with that Record; an invalid reference reads "Invalid description asset reference." |
| DE48 | "Loading drawing or image…" while it watches the owning Record live; if that Record cannot be read, has no body or its description is locked: "Asset unavailable or access removed."; otherwise it asks the backend for the asset |
| DE49 | A PNG or WebP shows at its pixel width, never wider than the description, without a frame; a drawing shows read-only in a frame titled "Drawing", with the Drawing Castle's copy and export buttons in the frame's controls panel |
| DE50 | A drawing of the description's own Record, in an editable description and not inside an embedded Record, also has "Edit drawing…" in its controls panel: an editable copy opens in the editor's row, beside the editor and the rendered body, with "Saving replaces this drawing's image references in this description. Close drawing to cancel."; inserting replaces every image reference to it outside code; with none left: "The drawing reference changed or was removed. Insert it as a new drawing." |
| DE51 | Messages: "Asset unavailable: {reason}" (the backend's "Description asset is unavailable.", "Invalid asset reference.", "Unknown asset format."; locally "Asset exceeds its size limit." above 4 MiB, or a decoding error); "Asset request timed out." after 30 s; "Description assets are busy. Try again." with 64 requests pending; "Connect to the Record's Cell first." without a connection |
| DE52 | Every change to the owning Record — its title or its body, so every edit of a description that holds its own pictures — clears the picture and fetches it again (as the code reads); a lost connection gives "Asset unavailable or access removed."; a reply overtaken by a newer request or by lost access is ignored. **changed** |

**Mermaid diagrams**

| # | Behaviour |
| --- | --- |
| DE53 | A fenced block with the language "mermaid" (any case) is a diagram in a frame titled "Diagram", whose controls panel holds the diagram's source (12 px) |
| DE54 | "Rendering diagram…" while it renders; one diagram renders at a time, the others wait |
| DE55 | Shown as a picture across the description's full width, rendered with its longest side at most 1,600 px and at most 1.5 × its natural size; labels in Lato; pictures referenced inside the diagram are not loaded; colours are the renderer's, not the theme's |
| DE56 | Over 16,384 bytes or 256 lines: "Diagram is too large to render (256 lines / 16 KB)."; every failure reads "Diagram could not be rendered: {reason}", a blank line, then the diagram's source; a renderer crash gives the reason "Diagram syntax could not be rendered.", a dead renderer "Diagram renderer stopped." |

**Embedded Records (transclusion)**

| # | Behaviour |
| --- | --- |
| DE57 | "![[target]]" or "![[Title\|target]]" anywhere in a paragraph (not in code, not escaped) becomes a block of its own; the Title is not shown |
| DE58 | At most 32 embedded views per canvas item (one Record card or view, nested ones included) and 6 levels counting the Record that holds the description (so 5 nested levels inside a Record's view); beyond, or for an empty target or one over 8,192 bytes: "Transclusion limit reached." with "Open linked source" (no button for an empty or over-long target) |
| DE59 | Until it loads: "Loading transclusion…" (with "Working…" under it during a Source lookup) |
| DE60 | It is found by the Source lookup, relative to the surrounding Record or document, inside a Record's view or a Source view, or for a Record id, an address, a target with "/" or ".lingua", or one starting "#"; otherwise by a live query for one Record by id or slug (its id, title and body) |
| DE61 | It shows a button "{title} · Open Record" (its title, else its id; at most 256 characters) that opens it as a link does; then its body, read-only, rendered by every rule of this list (its links resolved from the embedded Record, relative addresses from its base); then, for a Record without a base address or file, the Source component's card of it (related Records, declared controls) |
| DE62 | An embedded file Record (PDF or EPUB, audio or video, a GLB or glTF model, a picture, another file) shows the file in place of the button, through the Source component's media part; a model shows the embedded 3D model viewer (orbit, pan, zoom); from a remote source a local-file resource shows nothing |
| DE63 | Live: any change to the embedded Record, its title included, rebuilds the whole embedded view with the new content; an identical update changes nothing; it never shows an editor. **changed** |
| DE64 | "Record unavailable or access removed." when no Record comes back, access is revoked or the connection is lost (the previous content is removed first); "Transclusion cycle stopped." with "Open linked source" when that Record is already above it, itself included; "Description unavailable." without a body; "Description is locked." for a locked description; "Description exceeds the transclusion size limit." above 16 KiB |
| DE65 | Source lookup outcomes: no single matching Record: "Record unavailable or access removed." and "Open linked document"; refused: the backend's reason under "Loading transclusion…"; offline: "Connect to the Cell before opening this source." |
| DE66 | Inside a Record's own view, a local Record's slug or id goes through the Source lookup, which answers that it is a local Record; the embedded view then shows "Record unavailable or access removed." and "Open linked document" (as the code reads; no test covers it) |
| DE67 | At most 128 live embedded views and stored pictures at once in the whole interface; beyond: "Description view limit reached.", tried again at the next change of its description |
| DE68 | Closing a description ends its live queries; replies for closed views are ignored; the queries are asked again once a connection exists |

**Inserting**

| # | Behaviour |
| --- | --- |
| DE69 | "Transclude…" opens a panel at the end of the description: "Transclude a Record by UID or slug. Its current description appears read only.", a field (multi-line, at most 256 characters), "Insert transclusion" and "Cancel"; each press opens another panel |
| DE70 | "Insert transclusion" trims the text and drops leading "@" and "#"; empty, or holding "[", "]", "\|", ":", "/", "\\" or a line break: "Enter a Record UID or slug."; otherwise it appends a blank line, "![[target]]" and a line break to the end of the text and closes the panel |
| DE71 | Its refusals: "The description is read only or disconnected.", "Description was closed.", "Finish typing or pasting before inserting.", "Description exceeds its text limit."; each message is added as one more line in the panel. "Cancel" closes the panel |
| DE72 | "Draw…" opens the Drawing Castle's editable surface under the description, with "Close drawing"; each press opens another |
| DE73 | "Insert native", "Insert PNG" or "Insert WebP" stores the drawing with the Record ("Preparing drawing asset…", then "Saving drawing asset…") and appends a blank line and "![Native drawing](asset:…)" or "![Drawing image](asset:…)" to the text; success: "Inserted into the description. Record text contains an asset reference."; later inserts from that surface replace that reference instead of adding one. **changed** |
| DE74 | Insert refusals: "Wait for the asset to finish saving.", "Description is read only or disconnected.", "Four drawings are being saved. Try again shortly.", "The description is read only or disconnected.", "Choose a Record description.", "The destination description changed. Insert again.", "Finish typing or pasting before inserting." ("…before replacing."), "Description exceeds its text limit.", "Asset request timed out. Try again.", "Description assets are busy. Try again.", "Connect to the Record's Cell first.", "Unexpected asset response."; from the backend: "Description is read only.", "Asset exceeds 4 MiB.", "This Record's assets exceed 64 MiB.", "Asset format does not match its contents.", "Invalid native drawing.", "Invalid asset encoding.", "Asset exceeds its size limit.", "Description asset is unavailable."; a PNG or WebP at most 2,048 × 2,048 px |

**What stays between edits**

| # | Behaviour |
| --- | --- |
| DE75 | Each change reads the whole text again; blocks unchanged at its start and at its end stay exactly as they are (a loaded picture, a rendered diagram, a live embedded Record, a running shader preview) |
| DE76 | A changed paragraph, heading, quote or list item with the same pattern of styles has its text replaced in place; a changed code block stays if its language did not change; any other changed block is rebuilt (a picture with a new address loads again, an edited diagram renders again) |
| DE77 | Embedded Records found by the Source lookup (every one inside a Record's view), limit messages and refused views are rebuilt at every change, each asking again from "Loading transclusion…" (as the code reads). **changed** |
| DE78 | When the description's surroundings change (its source, base address, Record, canvas item or chain of embedding Records), every block is rebuilt |

**Saved, restored, closed**

| # | Behaviour |
| --- | --- |
| DE79 | Nothing of it is saved with the workspace: not the mode, not an open "Transclude…" or drawing panel, not their text; the body is the Record's, and unsaved edits are the text session's (DE18) |
| DE80 | Restored, it renders again from the Record's body in its host's default mode; pictures, diagrams and embedded Records load again (remote pictures from the cache) |
| DE81 | Closing it ends its live queries and drops pending asset replies and insertions whose panel is gone |
| DE82 | Every string is English; the i18n key `Description` ("Description", "Descrição", "afçäla") is not used by it; the "Description" label comes from the Record schema |
| DE83 | Tutorial: links and "Open linked source" are navigation, followed even during a restricted practice; its buttons work there only on items the lesson allows |

### Where the new core would change what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| DE20, DE45, DE54, DE59–DE62 | every block is built when the description is made, whatever its length; pictures, diagrams and embedded Records load at once, in view or not | one continuous virtual list of blocks: only blocks near the view are laid out, the rest keep a measured or estimated height; pictures, diagrams, model viewers and embedded Records are built as they come into view, their live queries paused while out of it; a long body scrolls end to end without a jump | **changed** (`05u` #31, `05e` §11) |
| DE14, DE45, DE51 ("timed out"), DE54, DE67, DE68 | editors compared every frame; loaders, live queries and request timeouts checked every frame; lost live queries asked again every frame until a connection exists | a change, a reply, a deadline or a reconnection wakes the description; nothing runs while it is idle | **changed** (`04` principle 6) |
| DE52, DE63, DE75–DE77 | each change reads the whole text again and compares block lists; an embedded Record's update rebuilds its whole view; any change to an asset's owning Record fetches the picture again; Source-lookup embeds are asked again at every edit | the body changes by text operations and only the touched blocks are read again; an embedded Record's field change updates that part only; a stored picture is fetched once per digest (its content cannot change); edits elsewhere leave pictures and embedded views as they are | **changed** (`05f` §3) |
| DE73, DE74 | the reference appears only once the asset is stored ("Preparing drawing asset…", "Saving drawing asset…") | the picture block appears at once with a placeholder; a refusal removes it from the text and shows its reason | **changed** (`05f` §8) |
| DE35–DE38, DE50, DE61, DE72 | direct calls open the Source view, the Record Castle, handbook and practice pages and the Drawing Castle | named events inside the boundary — "open reference", "open Record", "draw into description", "edit drawing" — answered by the shell or the owning tool | **changed** (`05e` §10) |
| DE10, DE15, DE33, DE34 | nothing marks the current mode; "Draw…" and "Transclude…" look active but do nothing while the body cannot be edited; a paragraph's links share one Tab stop and one name, and the selected one is not shown | the modes are one group with the current one selected; the two buttons are disabled while editing is impossible; each link is its own Tab stop with the link role, named by its text and target, drawn focused | **changed** (X3) |

### Cross-references

**Parts embedded from other components** (listed with the component whose code builds them, `DECISIONS.md` B-05)

- The Record text session (`record_binding*`): the collaborative body text, its save states, the 10 s border, drafts
  and other people's cursors and selections in the editor (DE12–DE18) — the Record view's or text session's list;
  here for completeness, as T19 does for messages.
- The editable text control (caret, selection, input methods, undo, paste) — the shared controls.
- The media frame (`embedded_media.rs`) around pictures, diagrams and drawings (DE42, DE46, DE49, DE53), shared with
  the Source view's media, documents and video; DE46 moves to whichever list takes the frame.
- The Drawing Castle (`drawing.rs`): its surface and buttons behind "Draw…" and "Edit drawing…" and in the read-only
  "Drawing" frame; DE49–DE50 and DE72–DE74 keep only what the description adds or says.
- The Source component (`source_view*`): the "Source" view that links open (DE35, DE37), the Source lookup, its card under
  an embedded Record (DE60–DE61, DE65) and its media part for file Records (DE62).
- The embedded 3D model viewer (`embedded_media/model.rs`: GLB or glTF up to 128 MiB, "Reset view", "Zoom in",
  "Zoom out", "Expand / compact", "Download / keep offline") — 3D workstream; the document viewer and the audio and
  video player — their own components.
- The Record's full view ("Record Castle") that links open (DE37, DE38) — the Record view; the link item with "Open
  in browser" — the media Sands; handbook and practice navigation (DE36) — the handbook reader and the tutorial.

**This component embedded elsewhere**

- Thread message bodies render through it (`crates/boards/PARITY.md` T13; editing there is T18–T20); thread mentions
  open through its link rules (DE35–DE38).
- The handbook reader's pages and the tutorial's practice pages; the Source view's Records (read-only, with "Raw",
  "Pretty" and "Side by side", relative to the source's base); the code editor's "Info" panel (280 px, scrolling,
  a fixed help text).
- A composition's Record part in description mode (`components/PARITY-compositions.md` CC18) and a component push
  in description mode (a "Record Castle" with only the title and the body); the Shader Castle's Record (DE4).
- Its module also holds two helpers that are not its behaviour: the shared caption button (caption as tooltip and
  name, at least 30 px tall) used by about 30 components, and the bold heading style of the handbook reader and practice.

**Shell, Program, backend** (B-07)

- Shell: hosting and placement (DE1–DE4; views opened at the centre of the view, DE35, DE37, DE38), workspace save,
  restore and close (DE79–DE81), tooltips (shown only with the tooltip setting), the credits panel (the description
  declares Chrono, Tempfile, URL, BLAKE3, Naga, the symbol and DejaVu fonts, Fontique, reqwest, image, base64, the
  PNG codec, image-webp, pulldown-cmark, mermaid-rs-renderer, resvg, Bevy and Lato), the tutorial's permissions
  (DE83).
- Backend: Record readability and locking (DE48, DE64), the asset store (DE51, DE74: 4 MiB per asset, 64 MiB per
  Record, PNG or WebP at most 2,048 px, content digests), the Source lookup's answers (DE37, DE60, DE65, DE66), the
  HTTP resource cache (DE45).
- Program: nothing; the description saves nothing in the scene.

**The shader block** (3D workstream): a fenced code block whose language is `wgsl` (any case: a fence of three
backticks followed by "wgsl") becomes a live shader preview in the description's flow between the other blocks,
wherever the renderer runs (Record bodies, messages, handbook pages); its behaviour (`description/shader*`,
`shader_ball.wgsl`) is listed by the 3D workstream.

**Laboratory cases and tests today**

- Laboratory (`description/tests.rs`, registered in `laboratory/catalogue.rs`):
  `rich_text_preserves_code_and_resolves_record_link_targets` (DE23, DE28, DE30),
  `mermaid_renders_pixels_and_reports_invalid_diagrams` (DE55, DE56),
  `preview_keeps_the_same_editor_and_follows_its_changes` (DE6–DE9, DE14),
  `shader_blocks_stay_between_text_and_keep_their_preview_while_editing` (the shader block; DE75),
  `record_links_keep_their_source_and_navigate_embedded_records` (DE36, DE38).
- Unit tests: `markup` links (DE30, DE35); `transclusion` (DE58, DE63, DE64); `assets` (DE50, DE52); `pictures`
  (DE43, DE44; its address check refusing file paths is a test-only rule the product does not apply, DE40);
  `local_record_preview` (DE13); `crates/mobile-presentation/tests/markup.rs` (DE30, DE57); `record_binding`'s drawing
  insertion (DE73); `record_layout`'s card test (one description, no "Description", "Saved" or "Opening Record…":
  DE2, DE16).
- Registered or opened: no store entry, item kind, canvas factory, palette command or recovery message; it exists
  only inside its hosts (above).

---

## SV — The source view ("Source")

Sources: `native/source_view.rs` (2,171), `source_view/{incoming,outline,outline/tree}.rs` (97, 474, 255; 2,997 in all,
with 13 tests: eight in `source_view.rs`, three in `outline.rs`, two in `tree.rs`); `native/source_view_persistence.rs`
(80); what it composes or is composed into: `embedded_media.rs` (229), `resource_preview.rs` (147, registered by the
source view), `document_viewer/credits.rs` (138), `sand_panel.rs` (185), `interface/src/controls.rs` (255, the field's
limit), `description.rs` (682: link routing, web links), `description/transclusion.rs` (385), `description/live.rs` (180),
`sync_castle.rs` (1,114: the "Sources" section, "Import through Sync"), `protein_area/rows.rs` (1,971) and
`protein_area/model.rs` (291) (Record cards), `full_record/window/creation.rs` (132); saving: `workspace.rs` (3,137),
`workspace/recovery.rs` (731), `workspace/scratch.rs` (126); the backend's answers and messages: `engine/src/sources.rs`
(769) and `engine/src/sources/import.rs` (1,086, in part); the sandbox examples `sync_outline_visual.rs` (272) and
`trail_visual.rs` (522, which still presses "Read source", the old name of "Open source"). It has no i18n keys of its own
(`Tr::Source` "Source" is Information's version panel), no Laboratory case, no store entry, no canvas factory, no
operation-palette command and no tutorial hook; no handbook text outside `.lingua` files mentions it.

A source is a document Lince reads knowledge from: chiefly a Lingua (`.lingua`) publication with the documents it
imports, but also a folder of them, a ZIP archive, a text file, a media file or a web address, named by a path, a URI or
a reference. The Source view opens one, shows its Records as an outline of documents, lets the user read them and follow
their links, and opens their resources. The same component, as the Sync castle's "Sources" section, previews the source with
its inputs, options, rules and vocabulary, adds it to the Cell, checks for and accepts updates, audits folder links,
extracts archives and exports. The module also builds three parts other components show: the Record source card (a Record's
resource, its related Records in and out, its declared controls), the media block of a resource, and the opening of any
reference followed from rich text. Its `incoming` module handles the backend's answers; the user's "incoming references"
are the card's "←" rows (SV70).

**What it shows**

| # | Behaviour |
| --- | --- |
| SV1 | A canvas item framed "Source", 680 × 720 by default. No store entry or command opens it: references do (SV75), "👁" on a file (SV29), a Lingua resource (SV56), and restoring the workspace (SV83) |
| SV2 | A caption "Source file, folder or URI" over a one-line field (up to 4,096 characters) holding the address, then a button "Open source" |
| SV3 | A status line: "Open a source or follow a Record reference." at first; "Working…" while a request is out; "Ready." after an answer; otherwise the refusal's text |
| SV4 | Under the status, a controls area (not scrolled), then a content area 340 px tall (at least 80), scrolling |
| SV5 | The Sync castle's "Sources" section is the same component: a heading "Sources", the same field (empty at first), "Open source" and status, a content area 120 px tall, then a field "Export or ZIP extraction folder" and buttons "Audit folder links", "Preview import", "Extract ZIP", "Export source references", "Export source with media" |
| SV6 | The canvas item only reads: it never offers "Add to Cell", "Preview import" or the folder actions; a browsed source offers "Import through Sync" (SV52). Previews (SV37–SV51) come from the Sources section's actions |

**Opening a source**

| # | Behaviour |
| --- | --- |
| SV7 | The address may be a local path, a `file:///` or `http(s)://` address, a `.lingua` document with an optional `#fragment`, a folder, a ZIP archive (for "Extract ZIP"), or a Record id or name; it is trimmed when used |
| SV8 | Opening (the field, an assertion link, "Open file") asks the Cell the view's reference came from: the local Cell, or the remote Organ whose Record held the link. Previews, imports, folder actions and Karma always ask the local Cell |
| SV9 | No connection: "Connect to the Cell before opening this source."; a failed send shows its error; a connection lost while waiting leaves "Working…" until the next action |
| SV10 | The name or id of a Record the Cell knows (and the user may read) opens that Record's full view instead; the view stays at "Working…" (one opened from a link closes, SV77) |
| SV11 | A folder shows its files as a tree (SV28) |
| SV12 | A media file (pdf, epub, mp3, m4a, ogg, wav, flac, mp4, webm, mkv, png, jpg, jpeg, webp, gif) opens as a resource (SV56–SV59); an `http(s)` address that is not a `.lingua` document opens a Link item at the view centre |
| SV13 | A text file (md, txt, json, toml; up to 4 MiB) shows as one Record "{file name} · Source document": Markdown as rich text, the others as a code block |
| SV14 | A Lingua source shows its Records as an outline (SV20–SV29); its fragment is kept but not expanded or scrolled to |
| SV15 | An answer that names an entry (a source, folder, text file, export or extraction) puts that address, with its fragment, in the field |
| SV16 | Opening reads the saved snapshot or the HTTP cache when there is one (the Record line says which, SV30); previews fetch the source afresh (SV47) |
| SV17 | Acting after changing the address forgets the selection, the inputs, the chosen Record, the content and the outline state |
| SV18 | A new request replaces an unanswered one; the older answer is ignored |
| SV19 | Backend reasons, one line per address tried: "Local files require the local owner session" (remote sessions), "Reading local source files requires the local owner session", "The source does not match its pinned content hash", "This reference has several accepted definitions; use a Record UID or source URI", "Lince's data directory is unavailable", or the reader's own error |

**The outline**

| # | Behaviour |
| --- | --- |
| SV20 | In the controls, when the source has Records: "{N} Records · expand to explore, preview to read", "Expand all" ("Collapse all" while on), and "Rules and vocabulary" only when the source declares rules or vocabulary |
| SV21 | One row per document; a row's children are the documents it imports. The entry document is the root (if the entry matches none, every document is a root); without documents, one row per Record |
| SV22 | A row is titled by its document's first Record, else by the file name without ".lingua", with "-" and "_" read as spaces; one line, clipped, the full title as its tooltip; indented 16 px per level, at most 20 levels |
| SV23 | Rows with children start with "▸" (tooltip "Expand children of {title}") or "▾" ("Collapse children of {title}"); a document shows once even when imports form a cycle |
| SV24 | Rows that hold Records end with "👁" (named and tooltip "Preview {title}"): it shows or hides that document's Records under the row (SV30–SV36) |
| SV25 | It starts collapsed, only the root row showing: a 1,000-Record source shows fewer than 30 texts |
| SV26 | "Expand all" opens every row, adding the documents the entry does not reach as more top-level rows; then a row's toggle closes only that row; "Collapse all" closes all and forgets single toggles. Expanded, every row is built. **changed** |
| SV27 | Each toggle, preview or choice redraws the whole content. **changed** |
| SV28 | A folder's tree: the folder as root, subfolders by name, files by name (as SV22); folders have no "👁" |
| SV29 | "👁" on a file opens it in a new Source view at the view centre, that document's Records shown under its row |

**A Record in the outline**

| # | Behaviour |
| --- | --- |
| SV30 | "{title} · {state}" (15 px), " · personal" added for personal Records; states "New Record", "Already in Cell", "Updated source", "Saved source snapshot", "HTTP cache", "Source document"; no title: "Record" |
| SV31 | Above it, when its resource changed: "The source or location changed. Review this reference before accepting the update." |
| SV32 | Its body as read-only rich text (the description's); its links resolve against its own document |
| SV33 | Its assertions: "#{predicate}", or "#{predicate} → {title}" when the target is a listed Record; an assertion with an address (in a browsed source, also each assertion to one of its own Records) is a button "#{predicate} → {document name}" (tooltip: the address) that opens it in this view |
| SV34 | A Record already in the Cell has "Open Record" (its full view, from the local Cell) and "Select Record" (makes it the chosen Record, SV45) |
| SV35 | Its resource, if any, as a media block (SV60–SV64) |
| SV36 | A row of state "file" has "Open file" (opens it in this view) and "Select file" (adds it to or removes it from the selection, then previews) |

**A preview: inputs, options and rules**

| # | Behaviour |
| --- | --- |
| SV37 | A preview lists, at the source's current revision, the Records it would create or reuse (Records bound to inputs left out), its conflicts, inputs, options, rules and vocabulary |
| SV38 | Each declared input: a field captioned by its label (else its name) holding the chosen value; under it one button per person who may be chosen (title, else id; every person in a local session, only oneself in a remote one); a press puts the person's id in the field and previews again |
| SV39 | Until every input is chosen only the inputs and options show; an input defaulting to the acting person is chosen by itself when there is exactly one person |
| SV40 | Typed input values apply at the next action: a changed value is kept, an emptied one removed; either forgets the shown preview and the chosen Record. An input field gone: "A source binding editor is unavailable." |
| SV41 | Optional parts as toggles "☐ {label}" / "☑ {label}" (required ones hidden); a toggle previews again with the new selection |
| SV42 | Conflicts are listed under the controls, each as quoted text: "\"{title} already has an unrelated identity\"" |
| SV43 | "Rules and vocabulary" shows or hides "#{name}: {definition}" per defined concept, then per rule "Proposed Karma: {title} · {condition} · gate {gate} · carry {carry}" (defaults "Rule", "Scheduled condition", "always", "value") and "Cadence: {cadence}" |
| SV44 | Each rule's consequences, one line each: "Assert {subject}: #{predicate} {quantity} {unit} → {object}", "Remove …" for a retraction, "Set {target} quantity to {amount}", "Set target quantity to {value}" ("the condition's value" when none); anything else as formatted JSON |
| SV45 | "Open imported Record", first in the content, while a Record is chosen (after an import the source's root Record, a previewed root already in the Cell, or "Select Record"): it opens that Record's full view |

**Adding to the Cell (the Sources section)**

| # | Behaviour |
| --- | --- |
| SV46 | Controls: "Add to Cell" unless every listed Record is in the Cell; then "In Cell" and "Check for updates" (not for an empty list); "Accept source updates" whenever a Record has an update |
| SV47 | "Preview import" and "Check for updates" preview again, fetching the source afresh, with the selection and inputs |
| SV48 | "Add to Cell" imports the shown preview when it is ready; otherwise it previews and imports as soon as the preview is ready with no conflicts, stopping at unchosen inputs or conflicts; it does nothing while a request of this view is out |
| SV49 | Import writes what was previewed. Refusals: "Preview the source before adding it to the Cell."; from the backend "The source changed. Preview its current version before importing.", "Choose the source inputs before importing", "Resolve the source identity conflicts before importing", "Review and accept source updates before using this changed definition" (non-personal updates without "Accept source updates"), "Choose {input}", "The chosen input is unavailable", "Choose a Person for this input", "Bind personal source data to your own Person", and the Cell's permission refusals |
| SV50 | Import creates or updates the source's Records (head, body, quantity, assertions, resource), its vocabulary concepts and a binding of its inputs; then the source is previewed again ("In Cell") |
| SV51 | "Enable reviewed Karma", last in the content, once the reviewed source is in the Cell at this revision and declares rules: it creates those rules. Refusals: "Add the reviewed source before enabling its Karma."; backend "This Record has no reviewed source binding", "The source has no rule list", "A rule has no target" |
| SV52 | "Import through Sync" (the canvas item, while browsing) opens a new Sync castle at the canvas origin whose Sources section opens the last opened address (not unsaved typing) |

**Folders, archives and export (the Sources section)**

| # | Behaviour |
| --- | --- |
| SV53 | "Audit folder links": "Checked {N} documents and {M} links", then one line per issue and per unchecked link. Refusals: "Choose a local folder to audit", "A local link audit requires the local owner session" |
| SV54 | "Extract ZIP" unpacks the address's archive into the folder field and opens the extracted folder; "Archive extraction requires the local owner session" |
| SV55 | "Export source references" and "Export source with media" (media files included) write the source, with its selection, into the folder; the field then holds the exported entry; "Writing a local export requires the local owner session" |

**Opening a resource** (a media answer, "Open source", "Open {representation}", "Download and read…")

| # | Behaviour |
| --- | --- |
| SV56 | glTF models (`model/gltf-binary`, `model/gltf+json`) open inline at the end of the view or card, controls hidden; a Lingua resource (`text/x-lingua`) opens a new Source view at the view centre, filled in but not opened |
| SV57 | Audio and video open a new player item at the view centre, starting at the locator's start; images a new image item at the view centre |
| SV58 | Anything else (PDF, EPUB, other types) opens a Document viewer at the holder's position, one level higher, above every item, keeping its file offline |
| SV59 | From a remote Organ, a local-file resource is refused: "This remote reference needs a downloadable source address." |

**The media block** (a previewed Record's resource, a Record card's, a transcluded one)

| # | Behaviour |
| --- | --- |
| SV60 | PDF and EPUB: "Download and read" and "Download and read {representation}" for each alternative (SV58) |
| SV61 | A frame (embedded media) with an inline view: the PDF/EPUB reader, the audio/video player or the model; for images "Loading source preview…", then the picture (full width, at most 320 px tall) or "Preview unavailable: {error}" ("Open the source to read this reference." when more than 16 previews wait); other types: no inline view |
| SV62 | Its controls are hidden until a right-click, the Menu key or F10 on the frame (Escape or "Hide controls" hides them); they hold "{title} · {media type}", the attribution, the license, "Page {n}" or "Pages {n}–{m}", "Licenses and credits", "Open source", "Open {representation}" for each alternative, and "{attribution} {license}" last |
| SV63 | "Licenses and credits" shows or hides a 240 px scrolling list: the document viewer's 25 credits (FFmpeg, PDFium Render, … Bevy), then Lince's |
| SV64 | From a remote Organ, a local file shows only "This remote reference needs a downloadable source address."; a transcluded one shows nothing |

**The Record source card** (Protein Area rows with Record cards, the full Record view's included, and transcluded Records)

| # | Behaviour |
| --- | --- |
| SV65 | Empty until its Cell or Organ is connected; then it asks once for its Record's state ("Working…" meanwhile). A Record without resource, relations or controls shows nothing. **changed** |
| SV66 | It shows "Refresh state" (when it has relations or controls), its resource's media block with the card's extras, the related Records, the quantity buttons and the declared actions |
| SV67 | Card extras: "Download / keep offline" (for other than PDF/EPUB beside the frame and again in its controls), "Keep {representation} offline", "Use local copy…" (each press adds a field "Existing local file" and "Register this file", which registers the path as typed) |
| SV68 | The resource's state, in the frame's controls: "Available offline", "Partial source cached · Keep offline retains the complete file" or "Referenced source · requested parts are cached when supported" |
| SV69 | Video: "Interval start (seconds)" (the locator's start, else 0), "Interval end (seconds)" (its end, else empty), "Keep interval", "Keep {representation} interval", and "Some origins require the complete source before an interval can be retained."; values that are not numbers from 0 to below 10^12: "Enter the interval's start and end in seconds." |
| SV70 | Related rows, from the assertions touching the Record that the user may read: an outgoing address "{predicate} → {name}" (tooltip: the address) opens a new Source view; a Record "{predicate} → {title} ({quantity})" outgoing or "{predicate} ← {title} ({quantity})" incoming opens its full view, with its own media block if it has a resource; predicates by display name. **changed** |
| SV71 | Each quantity button "{label}" sets the Record's quantity to its value exactly; up to 32 declared actions (assert, retract or set an exact quantity) as "{label}" or "Apply declared change". **changed** |
| SV72 | When one of its actions is answered it asks again and shows the new state; a refusal adds a line under the card, each refusal another line. **changed** |
| SV73 | Backend reasons: "This Record has no resource reference", "This Record has no media reference", "Choose a video source", "Local source files require the local owner session", "Local file registration requires the local owner session" |
| SV74 | A lost connection empties every card of that Cell or Organ; they ask again when it returns |

**Following and embedding references**

| # | Behaviour |
| --- | --- |
| SV75 | A link in rich text that is an address, contains ".lingua#", starts with "#", is a Record id, or lies in a Record's or a source's text opens a new Source view at the view centre and opens it there (other links open the full Record view directly; the routing is the description's) |
| SV76 | The link resolves against the nearest source document around it and the Record whose text holds it; in a remote Organ's text whose document is a local file it does nothing |
| SV77 | A link resolving to a local Record opens its full view and the new Source view closes (any view opened from a link closes so, later too); a web page or a resource opens its own item and the view stays at "Working…". **changed** |
| SV78 | A transcluded reference asks the backend the same way; what it shows is the description's |

**Keyboard and accessibility**

| # | Behaviour |
| --- | --- |
| SV79 | Buttons and fields are named by their caption, which is also their tooltip; buttons are reached with Tab; Enter in the address field does not open the source |
| SV80 | "▸"/"▾" are named by the glyph; "☐"/"☑" and "Rules and vocabulary" expose no state; the outline is not a tree; the status is not announced. **changed** |

**Saved, restored, closed**

| # | Behaviour |
| --- | --- |
| SV81 | Saved with the workspace (the canvas item only): the address (at most 8,192 bytes, no NUL), the selected parts (at most 128, each at most 8,192 bytes), the inputs (at most 128; names and values at most 256 bytes), the chosen Record and binding (at most 256 bytes), its workspace, position, size, placement and style overrides |
| SV82 | Not saved: the content, the outline state, "Rules and vocabulary", the status, which Organ a link came from (a restored view opens through the local Cell), temporary items, the Sync castle's Sources section, Record cards |
| SV83 | Restoring shows the saved address and the first hint; nothing is opened until "Open source" |
| SV84 | An invalid saved view is skipped: "Source views: {N} skipped ({reason})" in "Workspace restored with compatible items. …"; reasons "item {K} has invalid settings or a missing owner", "item {K}: {error}", "saved list could not be read" |
| SV85 | Closing it (the shell's frame) forgets its unanswered requests; their answers are ignored |
| SV86 | Its strings are English; only the shared "Licenses and credits" is translated |

### Where the new core would change what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| SV26, SV27, SV4 | "Expand all" builds every row (1,000 Records, 1,000 rows) in one scrolling area; each toggle, preview or choice redraws the whole content | one continuous list: only rows in view exist; a toggle inserts or removes its own rows and the list keeps its place | **changed** (`05u` #31, `05f` §3) |
| SV65, SV70, SV71, SV72 | the card is a snapshot taken when built, after each of its own actions, or on "Refresh state"; a Karma-driven quantity appears only on refresh; each refusal adds a line | its related Records, quantities, controls and offline state are live rows; "Refresh state" goes; a quantity button or declared change shows at once, a refusal brings the old value back with its reason in one status line | **changed** (`05f` §3, §8) |
| SV65, SV74 | every frame, cards not yet asked are checked, and answers are scanned while anything is out or any card exists | nothing runs while idle: a card asks when it is built; a returning connection is an event | **changed** (`04` principle 6) |
| SV65 | every card in every built Area row or transclusion asks, shown or not | a card is built only while shown large enough; its query is paused while hidden | **changed** (`05e` §11) |
| SV10, SV34, SV45, SV52, SV56–SV58, SV75, SV77 | direct calls create the other items; a followed link first creates a Source view, which closes when the Record is local or stays at "Working…" for a web page or resource | named events ("open Record", "open source", "open resource", "open link") inside the boundary; a Source view is built only when the reference is a source | **changed** (`05e` §10) |
| SV80 | toggles named by glyphs, no states, a silent status | "Expand children of {title}" / "Collapse children of {title}" with an expanded state; options as checkboxes with a checked state; "Rules and vocabulary" with an expanded state; the outline a tree with levels; the status a polite live status | **changed** (X3) |

### Cross-references

- **Embedded here from other components.** A previewed Record's body is the description's read-only rich text, with its
  links and transclusions (DE). The media block's frame and its keys (right-click, Menu, F10, Escape) are embedded
  media's; its inline views are the Document viewer's embedded reader (PDF/EPUB), the Video castle's embedded player and
  the glTF model viewer; the image preview (`resource_preview.rs`) is registered by this component but is a shared media
  part. "Licenses and credits" is the shared credits list (`sand_panel`, `credits`). Message content (Boards) is not
  embedded anywhere in the source view.
- **This component's parts embedded elsewhere.** The Sync castle's "Sources" section (SV5, SV46–SV55) lives inside the Sync
  castle, which also sets that section's address and opens it (SV52). The Record source card (SV65–SV74) is in every Protein Area row with Record cards, the full Record view's
  included (RV), and in transcluded Records (DE). The media block also shows transcluded resources (DE). Opening a
  reference (SV75–SV77) serves every rich-text link the description routes, threads' `record:` links included (T13), and
  its buttons "Open linked source", "Open linked document" and "{title} · Open Record". Embedding a reference (SV78)
  serves the description's transclusions.
- **Opened from here.** The full Record view (RV): "Open Record", "Open imported Record", related rows, references that
  resolve to Records. The Sync castle: "Import through Sync". Document viewer, video player, image and Link items:
  resources and web pages.
- **The shell.** The item's frame, title, default size and closing; placement (view centre, the canvas origin for the
  Sync castle, the holder's position and elevation for a Document viewer); workspace membership; saving and restoring
  (the workspace file's "source_views" list, the recovery report SV84, scratch homes, placement and style overrides).
- **The backend.** The source commands behind every action (open, preview, import, inspect, download, keep interval,
  register a local file, export, audit, extract, enable Karma), their permissions and remote-session limits, the
  library's cache and offline copies, and every backend reason quoted in SV19, SV49, SV51, SV53–SV55 and SV73.
- **The Program.** The Cell and Organ connections that decide SV9, SV65 and SV74.

---

## IF — Information

Sources: `native/information.rs` (630) and `information/sync.rs` (815), read whole (six Laboratory cases);
`native/edit_mode.rs` (3,116: the tab, its icon, its place, how a page is rebuilt); `notifications/ui.rs` (651:
the update notice's button); `native/sync_castle.rs` (1,114: embeds the sync section); `native/app.rs` (319:
what "saved" means before a restart); `instinct/practice/visual.rs` (290) and `instinct/practice/tests.rs`
(1,430: the lesson); `laboratory/catalogue.rs` (102), `laboratory/interface.rs` (1,964: the sync history case),
`laboratory/workspace.rs` (1,039: what "Laboratory" opens); `practice/src/practice.rs` (571: the operation). The
backend it shows, read for its texts and limits only: `cell/src/information.rs` (504), `utils/src/self_update.rs`
(762), `utils/src/build_info.rs` (180), `lince/src/main.rs` (626: the restart), `transport/src/session.rs` (756),
`engine/src/sync_service.rs` (280), `store/src/sync_activity.rs` (176), `store/src/sync_activity/queues.rs` (68),
`nucleus/src/sync.rs` (291). i18n (`i18n/src/lib.rs`, 659): `Information`, `Laboratory`, `Version`, `Commit`,
`CheckUpdates`, `DownloadRestart`, `OpenInformation`; the keys `Restart` and `Directory` exist but nothing uses
them. No store entry, item kind, `canvas_host` factory, workspace setting, recovery message or Operation command.
Handbook: no text outside `institute/trails/Lince.lingua` (not read, per the brief); its lesson's slug is
"information".

Information is a page of the Edit panel (tab "Information", info icon), not a canvas item. It shows the running
build (version, commit, address, folders, dates), the state of published updates with the actions to check,
download and restart, and a "Sync activity" section about this Cell's sync queues and history; the same section
also ends the Sync Castle. A "Laboratory" button heads the page. Each canvas has its own copy of the page; the data
is one per program. Credits are not on it: they are the separate tab "Licenses and credits" (EM82).

**Where it lives**

| # | Behaviour |
| --- | --- |
| IF1 | A tab of the Edit panel, "Information" (info icon; Portuguese "Informações"; Ithkuil "aţčäla"), fifth in the strip; the page's heading "Information" at 22 px |
| IF2 | Opened by: the tab; "Open Information" on an update notice, in a toast or in the list, which opens edit mode at Information on that canvas (and so closes the notifications panel, N17); the tutorial step (IF47). **changed** |
| IF3 | The page is built afresh each time the tab is chosen. Its parts change only while shown; a hidden copy catches up when shown again |

**What it shows: the build**

| # | Behaviour |
| --- | --- |
| IF4 | Under the heading, a button "Laboratory", which opens the Laboratory |
| IF5 | Without the Cell's information service: "The Cell information service is not connected." and nothing more of this part; the Sync activity section still follows |
| IF6 | Lines at 14 px, in this order: "Version: {version}"; "Commit: {revision}", or "Commit: Unstamped build — updates cannot be compared" for a build without a commit stamp; "Port / address: {address}", or "Port / address: Not listening for browser connections"; "Lince directory: {path}"; "Program: {path}" (the AppImage when run as one, else the program file); "Last updated (file date): {time}" or "Last updated (file date): Unknown"; "Last checked: {time}" or "Last checked: Not checked yet" |
| IF7 | Times are shown as the backend gives them (RFC 3339, UTC). "Last updated" is when Lince installed this revision itself, otherwise the program file's modification time. "Last checked" is the last successful check of this run: it is empty at every start |

**What it shows: updates**

| # | Behaviour |
| --- | --- |
| IF8 | A status line at 15 px, the first that applies: "Checking for updates…"; "Downloading and verifying the update…"; installed, in a Park session: "Update installed. Log out of Park to use it in your next session."; installed: "Update installed. Restarting after your work is saved…"; otherwise, from the last check: "Lince is up to date.", "This build has no commit stamp, so it cannot be compared.", "An update is available.", or, before any check, "Check for a published update." **changed** |
| IF9 | When the last check found an update: "Available: {version} ({revision})" |
| IF10 | After a check, its note on installing: "This build can replace itself."; "Running from the Nix store. Update with: nix flake update lince && nixos-rebuild switch (or home-manager switch)."; "This build is not an AppImage, so it cannot swap itself. Use your package manager or download the new AppImage."; "The running program's file is read-only. Update through whatever installed it."; "Automatic replacement is not supported on Windows yet. Download the installer from the release page."; "This platform has no matching release asset. Update by hand."; "No published build matches this system and mode. Visit https://github.com/lince-social/lince/releases"; "This download needs an installer or unpacking. Visit https://github.com/lince-social/lince/releases". Before any check, this build's own note (one of the first six) |
| IF11 | The last error, if any, on its own line: "Update checks are disabled by LINCE_UPDATE_CHECK."; "Could not save update settings: {error}"; "Update installed, but its date could not be saved: {error}"; "Check for a verified update first."; the update's note (IF10) when "Download and restart" cannot install it; a failed check or download: "the update manifest has no signature", "the update manifest signature does not verify", "the update manifest could not be parsed", "the downloaded file failed its checksum", "running from the Nix store; update through the flake instead", or the network's error. The next command clears it |
| IF12 | With checks disabled (`LINCE_UPDATE_CHECK` set to 0, off, false or no): "Checks disabled by LINCE_UPDATE_CHECK." in place of "Check for updates" and the automatic toggle |

**What the user can do: updates**

| # | Behaviour |
| --- | --- |
| IF13 | "Check for updates" (checks enabled, nothing checking or downloading, nothing installed): asks the update service to check now; the status reads "Checking for updates…", then the result |
| IF14 | "Automatic updates: On" / "Automatic updates: Off", beside it, except for a server: switches automatic installing. The label shows the service's saved setting, so it changes once the backend has saved it; a failure leaves it and shows "Could not save update settings: {error}". **changed** |
| IF15 | "Download and restart": only when the last check found an update this build can install itself, nothing is in progress, nothing is installed and this is not a Park session. Downloads, verifies and replaces the program ("Downloading and verifying the update…"), then IF8's installed line |
| IF16 | In a Park session that button is replaced by the line "Log out of Park before installing an update that restarts Lince."; the same request made anyway gives a notice (source "Park") with that text |
| IF17 | If the update service is missing, a notice (source "cell::updates"): "The update service is not connected."; if its queue of 8 commands is full or closed, a notice with the queue's error |
| IF18 | "Save and restart" (installed, not in Park): tries the restart again, for when the last exit was cancelled |

**Restart**

| # | Behaviour |
| --- | --- |
| IF19 | Once an update is installed (not in Park, not during a Laboratory run), Lince closes by its normal exit as soon as no text field is composing or has typing or a paste not yet applied, and every Record text field matches its confirmed saved text; the program then starts again from the new file. Until then the status reads "Update installed. Restarting after your work is saved…" |
| IF20 | In a Park session nothing restarts: the new version runs after logging out |
| IF21 | Once an update is installed, no further check or command is acted on until the restart |

**Its data**

| # | Behaviour |
| --- | --- |
| IF22 | It reads the Cell's information service: version, commit, address, folders, dates, update phase, last check's result, note and error. No Records and no queries. Every change of that state rebuilds this part of the page, and keyboard focus on its buttons is lost. **changed** |
| IF23 | The update service checks by itself at start and then every 24 hours, after a failure every hour; with checks disabled each of these fails with IF11's first error |
| IF24 | After a check or the automatic toggle being turned on, with automatic updates on (always for a server), an available update this build can install is installed by itself |
| IF25 | The first time this run that an update is found with a revision not yet announced, a notice (source "cell::update_available"): "Lince {version} is available. Open Information to update." (N47) |

**Sync activity: what it shows**

| # | Behaviour |
| --- | --- |
| IF26 | Under the update part, the section "Sync activity" (22 px). The Sync Castle ends with the same section |
| IF27 | Before the first answer: "Loading sync activity…". An error (IF38) shows right under the heading, above the last data loaded, which stays |
| IF28 | A summary: "{n} running · {n} waiting to send · {n} waiting to apply · {n} need attention" |
| IF29 | "History limits: {days} days, up to {n} entries. Pending work is kept separately." (whole days, rounded down) |
| IF30 | A toggle "Save sync history: on" / "Save sync history: off"; when stored history failed: "History could not be saved: {error}" |
| IF31 | Buttons, in order: "Latest activity", "Older activity", "Keep 1 day", "Keep 7 days", "Keep 30 days", "Clear recent history" |
| IF32 | One line per sync queue: "{destination} · {n} incoming · {n} outgoing". Destinations read "Files: {path}", "Organ: {uid}", "Interface" or "Plugin: {provider}" |
| IF33 | One line per pending item: "{direction} · {destination} · {outcome}", then " · {subject}" and " · {message}" when present. Directions: "Incoming", "Outgoing", "Both ways". Outcomes: "Applied", "Delivered", "Refreshed", "Waiting", "Needs attention", "Failed" |
| IF34 | The backend lists at most 100 waiting sends (oldest first), 100 held conflicts (newest first) and 100 file conflicts, each reason cut to 1,024 bytes. When more exist than are listed: "Only the first pending items are shown." |
| IF35 | A page of history, newest first: up to 100 entries within the age limit. Each entry: "{direction} · {destination} · {outcome} · {count} items · {minutes}m ago" and " · {message}" when present (whole minutes; "0m ago" under one), then, at 12 px, its subjects joined by ", ". An empty page: "No recent sync activity on this page." **changed** |

**Sync activity: what the user can do**

| # | Behaviour |
| --- | --- |
| IF36 | "Latest activity" shows the newest page; "Older activity" the page before the oldest entry shown (the newest page when the page shown is empty). The page chosen stays until Lince closes, and every copy of the section shows the same page. **changed** |
| IF37 | "Keep 1 day", "Keep 7 days", "Keep 30 days" set the history's age limit and keep its entry limit (1,000 if nothing is loaded yet) and its on/off state; "Save sync history: on/off" switches storing, once something is loaded; "Clear recent history" deletes the stored history at once, without asking. Each answer brings the newest page. While an answer is awaited these buttons do nothing. **changed** |
| IF38 | Errors: "Sync is not connected.", "Waiting for the Cell. Try again shortly.", "The Cell connection closed." when the request cannot be sent; the backend's refusals as written, such as "Sync administration is available in the local interface" (any connection but the local interface) and "Invalid sync history limits" |
| IF39 | Backend limits: history off by default, 7 days, 1,000 entries; it accepts an age from 60 seconds to 90 days and 1 to 10,000 entries; pending work is never pruned by them |

**Sync activity: liveness**

| # | Behaviour |
| --- | --- |
| IF40 | While a copy of the section is shown, it asks at once, then every 3 seconds; an answer that does not come is asked again after 10 seconds. Nothing is asked while no copy is shown. **changed** |
| IF41 | Lines that did not change are kept, so keyboard focus stays on its button across updates; a hidden copy is updated only when shown again |

**Saved, restored, closed**

| # | Behaviour |
| --- | --- |
| IF42 | Nothing is saved with the workspace. The backend keeps the automatic-updates setting, the installed revision and its date, and the sync history policy |
| IF43 | Edit mode is off at every start (EM4). Closing the panel or choosing another tab discards the page; reopening rebuilds it from the current state. A restart already waiting carries on |
| IF44 | No store entry, item kind, recovery message or Operation command |

**Labels and tutorial**

| # | Behaviour |
| --- | --- |
| IF45 | Translated (English, Portuguese): "Information", "Laboratory", "Version", "Commit", "Check for updates", "Download and restart", "Open Information"; in Ithkuil only "Information". Everything else is English only |
| IF46 | Inspection names the tab button's connection "Information Clicked Show" (IN30) |
| IF47 | The tutorial operation `InspectInformation` (lesson "information", which places an IDE Castle on the practice workspace as its subject) opens edit mode at Information; the step is done once edit mode is on and the page has been shown. Leaving the lesson gives edit mode back as TU29 says |

**What the Laboratory checks**

| # | Behaviour |
| --- | --- |
| IF48 | `information_shows_runtime_details_and_preserves_its_nodes_while_idle`: "Version: 0.7.0", the unstamped commit, "127.0.0.1:6174", "/data/lince", "2026-09-12" and the Nix note show, "Download and restart" does not; an idle update keeps every line; on General no "Version:" remains |
| IF49 | `update_notification_opens_information_and_shows_only_supported_actions`: "Open Information" on an update notice opens edit mode at Information with the notifications panel gone; "Available: 0.7.1 (new)", "Download and restart", "Automatic updates: Off"; while downloading, "Downloading and verifying" and neither "Download and restart" nor "Check for updates" |
| IF50 | `restart_waits_for_record_confirmation_then_uses_the_normal_exit_path`: no restart while a Record save is pending, nor while its text differs from the confirmed text; then one normal exit. `desktop_updates_wait_for_logout_instead_of_exiting_the_canvas`: in Park, no exit |
| IF51 | `sync_panel_shows_history_limits_pending_work_and_failures`: "3 waiting to send", "1 need attention", "7 days", "1000 entries", "Disk full", "Clear recent history", "Save sync history: off"; an error reply "Disconnected" shows and the counts stay |
| IF52 | `sync_history_retains_unchanged_rows_and_controls_and_defers_hidden_panels`: 160 entries; a hidden panel builds nothing and asks nothing; after a change unchanged lines stay, focus stays on "Latest activity", the new "Only the first pending items are shown." and "Save sync history: on" appear; a hidden panel keeps its old lines until shown, then "No recent sync activity on this page." |
| IF53 | `sync_history_controls_draw_and_respond_while_live_status_stays_visible` (interface selection): the toggle's caption is drawn in both states beside the summary; pressing it without a connection gives "Sync is not connected." |
| IF54 | The practice case `visual_lessons_save_shader_and_custom_castles_and_restore_views` runs the "information" lesson through every step |

### Where the new core would change what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| IF40 | the section asks the backend every 3 seconds while shown | it subscribes while shown; the backend sends the counts as latest-only values and history and pending items as row changes; nothing runs while idle, and the subscription pauses while hidden | **changed** (`04` principle 6; `05f` §3; `05e` §11) |
| IF35, IF36 | history in pages of 100 with "Latest activity" and "Older activity" | one continuous list of the history; older entries are fetched as the list reaches them; both buttons go | **changed** (`05u` #31) |
| IF22 | every state change rebuilds the update part and focus on its buttons is lost | only the lines that changed change; focus stays | **changed** (`05f` §3) |
| IF14, IF37 | the automatic toggle and the history choices show their new value only when the backend's state comes back; presses are ignored while an answer is awaited | the new value shows at once; a refusal brings back the old value with its reason ("Could not save update settings: …", "Invalid sync history limits", "Sync administration is available in the local interface"); presses are not ignored | **changed** (`05f` §8) |
| IF2 | the notice's button opens the Edit panel at Information by a direct call | the button emits a named event ("open Information") inside its boundary; the shell's Edit panel listens | **changed** (`05e` §10) |
| IF8, IF27, IF38 | the update status and the sync errors are plain text | each is a polite live status | **changed** (X3) |

### Cross-references

- **Embedded from other components.** The shared button control. "Laboratory" opens the Laboratory (its own component). The update
  notice and the "Open Information" button inside its card and toast are drawn by the notifications component (N17, N25,
  N47, N64), with the button built here (`information::open_button`).
- **Parts of this component embedded elsewhere.** The whole "Sync activity" section (IF26–IF41) is the last section of the
  Sync Castle (`sync_castle.rs`); it is listed here because this module builds it (B-05). Both copies share one state
  and one page. The Sync Castle's own buttons use this module's button helper only.
- **The shell.** The tab, its icon, its place among the tabs, the page rebuilt on each tab change and the Edit panel's
  focus rules (EM8, EM9, EM37–EM41, EM79, EM93); edit mode off at start (EM4); knowing it runs in a Park session.
- **The Program.** Closing for the restart through the normal exit, the check that every Record text is saved first
  (`app.rs`), and starting the new program file after exit (`lince/src/main.rs`; a server restarts the same way when an
  update is ready).
- **The backend.** The update service (checks at start, every 24 h or 1 h after a failure, download, signature and
  checksum checks, replacing the file, automatic installing, the notes and errors, the saved setting and installed
  revision); the sync overview (page of 100, pending lists of 100, reasons of 1,024 bytes), the history policy and its
  limits, clearing history, and the local-interface-only refusal.
- **Design.** `05k` lists "Owner backup, Information: forms; version, update state, credits as a virtual list". Today
  credits are the "Licenses and credits" tab (EM82, `credits.rs`) and Owner backup is a component of its own; neither is part
  of this page.

---

## IN — Inspection

Sources: `native/inspection.rs` (856), `inspection/drawing.rs` (198), `inspection/preparation.rs` (269), read whole
(seven Laboratory cases). Where it lives and who reads what it chose: `native/edit_mode.rs` (3,116: the toggles on
General, the Escape binding, the panel's connection names), `canvas_item.rs` (992), `canvas_selection.rs` (1,406),
`deletion.rs` (515), `custom_castle.rs` (605), `topology/ui.rs` (682), `topology/area_reach.rs` (246),
`topology/assets.rs` (1,395). The connections it draws, as each component declares them: `actions.rs` (731),
`canvas_controls.rs` (882), `notifications.rs` (328), `credits.rs` (306), `sand_placement.rs` (661), `slider.rs`
(361), `effect.rs` (449). Also `shortcuts.rs` (654: the interaction reference), `scoped_events.rs` (215) and
`calendar.rs` (406) (the named events it does not show), `presentation-models/src/tokens.rs` (407: its colours),
`controls.rs` (255: its buttons), `instinct/practice/visual.rs` (290) and `instinct/practice/tests.rs` (1,430: the
lesson), `laboratory/interface.rs` (1,964) and `laboratory/catalogue.rs` (102), `practice/src/practice.rs` (571).
Design context: `05e` §10, `05k`. No i18n keys: every string is English. No store entry, item kind, `canvas_host`
factory, workspace setting, recovery message or Operation command. Handbook: the lesson "inspection" in
`institute/trails/Lince.lingua` (not read, per the brief).

Inspection is not a log of events. In edit mode it draws over the canvas how the user's elements are wired:
outlines of Sands and Castles, a line from each control to what it acts on labelled with its trigger ("… Clicked"),
tooltips, and the text inside invisible Sands. Five toggles on the Edit panel's General tab choose what is drawn: one
element and its Castle family (by click or by hover), every outline, every connection, or hidden content. The element
chosen by a click is also edit mode's "selected item", which other features use. Nothing is recorded over time, and
the named events that travel between components (`05e` §10: "Date selected", "Record selected", "Custom
interaction") are not shown.

**Where it lives**

| # | Behaviour |
| --- | --- |
| IN1 | Five toggle buttons on the Edit panel's General tab, in one wrapping row, in this order: "Click: off", "Hover: off", "Groups: off", "Events: off", "Hidden: off"; each switches to "…: on" and back (12 px labels) (EM45) |
| IN2 | Each canvas has its own toggles and its own inspected element. All toggles are off at every start and are not saved; they keep their values while Lince runs, across closing and reopening edit mode |
| IN3 | Everything is drawn only while edit mode is on. Leaving edit mode drops the inspected and the hovered element; the toggles stay |

**Choosing an element**

| # | Behaviour |
| --- | --- |
| IN4 | Only the mouse counts, and only its primary button for pressing. The element under the pointer is the innermost Sand, image, text, text field, Castle or canvas item under it, never the canvas itself |
| IN5 | "Hover: on": the element under the pointer is inspected while the pointer is on it, unless an element is inspected by click. **changed** |
| IN6 | "Click: on": a press inside the canvas inspects the element under it; a press on empty canvas drops it. A press on a toggle or on the item action bar changes nothing; over Lince's own panels (IN33) the hovered element is dropped and the inspected one kept. **changed** |
| IN7 | Turning "Click" off drops the inspected element. Selecting on the canvas sets it too (IN35), but with Click off nothing is drawn for it |
| IN8 | Every press on the canvas outside Lince's own parts (IN33) is remembered, even with Click off: the item action bar anchors at it (EM27) |
| IN9 | Escape (EM7) first clears the canvas selection. Then, with an Area drawing tool active, it only cancels the tool; otherwise, if an element is inspected or hovered, it lets go of both, and the element that was under the pointer is not hovered again until the pointer reaches another element; with nothing left, it closes edit mode |
| IN10 | An inspected element that no longer exists is dropped (hover takes over if on). Deleting items clears it; an item removed from the scene is dropped |

**How marks look**

| # | Behaviour |
| --- | --- |
| IN11 | Every mark uses the theme colour "Edit mode connections" (dark #4DD9E6, light #006978); the outline of a hidden element is filled with "Edit mode connection fill" (the same at 12 % opacity). Marks are drawn above the canvas content and the Edit panel and never take the pointer |
| IN12 | An outline is a 1 px line around the element's rectangle on screen, with its corner rounding. A Castle's outline stands off by 6 px divided by its nesting depth: 6 px for a Castle on the canvas, 3 px inside another, 2 px a level deeper |
| IN13 | A connection: a 1 px line from the centre of the source to the centre of its target, the target outlined, and the trigger's name at the line's middle (11 px, ink colour, on the surface colour) |
| IN14 | A label is at most 230 px wide and wraps, with 3 px padding on the surface colour; it is never placed beyond the window's top or left edge |
| IN15 | A target that has no rectangle on screen is drawn as a 160 × 50 placeholder centred 100 px left of and 60 px above the source's centre |
| IN16 | Only elements of the open workspace, or of a workspace showing through an open hole, are drawn. Areas of influence, the toggles themselves and elements with no size on screen are never drawn |
| IN17 | In the 3D view the rectangles are the items' projections on screen |

**The inspected element ("Click" or "Hover")**

| # | Behaviour |
| --- | --- |
| IN18 | Its family is drawn: the outermost Castle that contains it below the canvas (or the element itself), everything inside it, and every member of its canvas group with everything inside them. Another group is not included |
| IN19 | Every visible Sand, image, text, text field, Castle and canvas item of the family is outlined; hidden ones too, filled |
| IN20 | Every connection from or to a family member is drawn (IN13) |
| IN21 | Each visible family member with a tooltip gets "Tooltip: {text}" 48 px above its top-left corner (14 px, connections colour), joined to it by a line labelled "Info Icon Hovered Show Tooltip" |
| IN22 | A hidden target of a family member's connection gets a filled outline with 4 px rounding and, at its top-left, its preview (IN27) |

**The whole canvas: "Groups", "Events", "Hidden"**

| # | Behaviour |
| --- | --- |
| IN23 | "Groups: on": every visible Sand, image, text, text field, Castle and canvas item on the canvas is outlined |
| IN24 | "Events: on": every connection on the canvas is drawn (IN13), and the tooltip labels shown (IN25, IN21) get their "Info Icon Hovered Show Tooltip" line |
| IN25 | "Hidden: on": every hidden Sand, image, text, text field, Castle or canvas item is outlined and filled; every visible element with a tooltip gets "Tooltip: {text}"; every hidden target of any connection gets its preview. Lines are drawn only with "Events" or for the family |
| IN26 | Hidden means the element or one of its containers is set invisible or not displayed |
| IN27 | The preview reads "Hidden: " followed by the text of the element and of everything inside it, joined by spaces, at most 160 characters; "Hidden Sand" when there is no text. Previewing does not make the element visible |
| IN28 | With nothing inspected and "Groups", "Events" and "Hidden" off, nothing is drawn |

**The connections it knows**

| # | Behaviour |
| --- | --- |
| IN29 | A button's actions, each with its own target and name, read without running them. Names declared by the product: the canvas controls "{label} Clicked" in the current language ("Recenter Clicked", "Bring Sands here Clicked", "Zoom out Clicked", "Reset zoom to 100% Clicked", "Zoom in Clicked"); notifications "Notifications Clicked Open", "Notifications Clicked Toggle", "Notifications Clicked Close", "Notification Toast Clicked Close", "Notification Clicked Delete", "Notifications Clicked Delete All"; a licence entry "License Clicked Toggle Text"; grouping "Group selected Sands", "Ungroup Sands", "Ungroup this component"; "Canvas Item Clicked Delete"; placement "Sand Clicked Toggle Pin", "Sand Clicked Bring To Front", "Sand Clicked Bring Forward", "Sand Clicked Send Backward", "Sand Clicked Send To Back"; the 2D/3D and item controls "Topology control activated" |
| IN30 | The Edit panel's 30: "Edit Panel Clicked Open", "Edit Panel Clicked Close", "Edit Panel Clicked Toggle", "Workspace Clicked Add", "Workspace Physics Clicked Toggle", "Always Show Controls Clicked Toggle", "Workspace Settings Clicked Reload", "Workspace Clicked Switch", "Workspace Clicked Restore", "Workspace Trash Retention Clicked Change", "Workspace Clicked Confirm Removal" (asking to remove), "Workspace Clicked Remove" (confirming), "Workspace Clicked Keep", "Sand Store Clicked Add Sand", "Sand Clicked Remove", "Sand Clicked Edit Text", "Text Properties Clicked Change", "Credits Clicked Show", "General Settings Clicked Show", "Workspaces Clicked Show", "Sand Store Clicked Show", "Canvas Settings Clicked Show", "Global Customization Panel Toggle", "Information Clicked Show", "Cheat Sheet Clicked Show", "Park Settings Clicked Show", "Areas of Influence Clicked Show", "Area of Influence Clicked Edit", "Canvas Colors Clicked Reset", "Canvas Color Clicked Change". Target: the Sand for removing or editing a Sand; the canvas for adding, switching and confirming workspace removal, store additions and canvas colours; the Edit panel otherwise |
| IN31 | Any other button: "{its icon's label} Clicked", else "{its tooltip} Clicked", else "Button Clicked", to the button's target |
| IN32 | Others: a slider to its number, "Slider changed number"; a Square in a Box that toggles another Square of the same Box, "Sand Clicked Toggle" (not when either Square is outside that Box); a Record text field to its save status line, "Record Text Changed Save" |
| IN33 | Lince's own interface is left out, with everything inside it: no outlines, no connections from or to it, no hover and no click inspection. Among these: the Edit panel, the toolbar and its corner, the item action bar, "Item controls" and the native-component inspector, notifications, the Operation palette, Overview and Park's choosers, the deletion, shortcut and window-layout dialogs, the date picker and other pickers and choosers, Area drawing and target tools and Area summaries, the floor editor, info marks. So in practice lines are drawn for controls inside Sands and Castles on the canvas. Sands the user placed stay inspectable beside excluded parts |
| IN34 | Excluded parts cannot be selected as canvas items either |

**Its data**

| # | Behaviour |
| --- | --- |
| IN35 | It reads only the canvas: its elements, their visibility, text, tooltips and the actions of buttons. No Records, no queries, no backend. It writes only its toggles and its inspected element. Selecting on the canvas sets the inspected element too, whatever the toggles: to the item pressed in edit mode, or to one of the items selected otherwise (a group by Ctrl+right-click, a rectangle, a custom Castle just placed); with "Click: on" the click's own choice (IN6) wins |

**Tutorial**

| # | Behaviour |
| --- | --- |
| IN36 | The lesson "inspection" places, on the practice workspace, a 180 × 60 practice button that pins the practice Square ("Sand Clicked Toggle Pin"). Its step with the operation `InspectControl` opens edit mode at General, turns "Click" on if needed and inspects that button; the step is done once Click is on, that button is inspected and it has at least one connection |
| IN37 | A lesson that changed the inspection gives back the toggles and the inspected element it found, if they are still as it left them (TU29) |

**Saved, restored, closed**

| # | Behaviour |
| --- | --- |
| IN38 | Nothing is saved with the workspace and nothing is restored; closing edit mode keeps the toggles and drops the element (IN3) |

**What the Laboratory checks**

| # | Behaviour |
| --- | --- |
| IN39 | `inspection_defaults_are_off_and_click_controls_selection`: the five toggles start off; a press with Click off only remembers the point (220, 180); with Click on it inspects the Square under it |
| IN40 | `built_in_inspection_opt_out_is_inherited_without_hiding_authored_sands`: a control inside an excluded panel has no connections; an authored Square on the canvas keeps its one |
| IN41 | `selection_includes_nested_castles_and_siblings_but_not_other_groups`: a Sand in an inner Castle brings in the outer Castle, the inner one, itself and its sibling, not the canvas and not another Square |
| IN42 | `action_sequences_describe_their_real_targets_without_executing`: a button with "Zoom in" and "Recenter" gives two connections to the canvas, the first "Zoom in Clicked", and the zoom is unchanged |
| IN43 | `disconnected_boxes_do_not_appear_as_working_event_routes`: a box event to a Square of another Box is not a connection; moving the Square into the Box makes it one |
| IN44 | `hidden_preview_reads_descendants_without_revealing_them`: an invisible Square holding "Private draft" previews as "Hidden: Private draft" and stays invisible |
| IN45 | `click_off_hides_inspection_even_when_canvas_selection_sets_a_target` (also in the interface selection, as the inspection demand regression): a selected Sand with Click off draws nothing; Click on draws its lines; Click off with a selected child button draws nothing; Hover on over the Sand draws; Hover off draws nothing |
| IN46 | The practice case `visual_lessons_save_shader_and_custom_castles_and_restore_views` runs the "inspection" lesson through every step |

### Where the new core would change what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| IN5, IN6 | the mouse only: a click or the hover inspects | also from the keyboard: with "Click: on", moving keyboard focus to an element of the canvas inspects it as a click does; Escape lets go as today | **changed** (X3) |
| IN11–IN28 | while a toggle is on or an element is inspected, the whole canvas is walked and the marks compared every frame | marks are recomputed only when the inspected element, a toggle, or an element's geometry, visibility, text or wiring changes; an idle canvas costs nothing | **changed** (`04` principle 6) |
| IN29–IN32 | connections are the direct calls a control would make, named by each action | components and controls talk through named events inside boundaries; the overlay draws each named event from its emitter to the listeners in its scope, labelled with the event's name, and outlines the boundary that stops it | **changed** (`05e` §10) |

### Cross-references

- **Embedded from other components.** The connection names (IN29–IN32) are declared by the components that own the actions: the canvas
  controls, notifications, the Edit panel, licences, grouping and deletion on the item bar, placement, the 2D/3D and item
  controls, the slider, Sand boxes and the Record view's text fields. The toggles are ordinary buttons of the Edit panel.
- **Parts of this component used elsewhere.** The inspected element is edit mode's selected item: the item action bar follows
  it, or the hovered element with "Hover: on", and anchors at the last press (EM26, EM27); "Edit native component" and
  "Sand surface effect…" (EM47) and "Item controls" act on it; the Delete key uses it when nothing is selected (CF1); saving
  a custom Castle uses it when nothing is selected; the selected Area's reach preview shows only while that Area is the
  inspected element; it is the influence report's subject when it is a canvas item and nothing is selected (IR3); the
  tutorial's check reads its connections (IN36).
- **The shell.** The toggles' place on General (EM45 lists them), edit mode on and off (EM5–EM10), Escape's order (EM7),
  the canvas selection that sets the inspected element (EM18, EM23, `05al`), leaving the shell's own parts out (EM36), the
  theme colours "Edit mode connections" and "Edit mode connection fill" (Customization), the 3D projection. The interaction
  reference's "Click a Sand" — "Select it and inspect its settings" (`shortcuts.rs`) is the shortcut editor's (SK).
- **The Program and the backend.** Nothing.
- **Design.** `05k` describes Inspection as "a virtual list over a ring of recent events; the event ring, read only while
  the component is shown". The product has no such list: it draws static wiring, and named events between components are not
  shown (open question for the workstream).

---

## IR — The influence report ("Rules affecting a Sand")

Sources: `native/influence_report.rs` (166), `influence_report/tracking.rs` (85), `ui.rs` (89),
`ui/controls.rs` (235), `ui/description.rs` (468), `ui/maintenance.rs` (82), `tests.rs` (215), read whole (four
Laboratory cases). Its hosts: `native/edit_mode.rs` (3,116: the General tab), `area_panel.rs` (1,964: the selected
Area's settings), `customization/sections.rs` (268: the collapsible section). What it explains, read for behaviour and
messages: `area_effects.rs` (989), `topology/influence.rs` (807: the 3D view), `area_mutation.rs` (1,016) and
`area_mutation/cycles.rs` (194: Record changes, their statuses and the cycle limit), `workspace_config.rs` (601: the
rule settings and their file), `area.rs` (1,115: the saved pause), `topology/holes.rs` (726), `sound_area.rs` (287).
The subject: `inspection.rs` (856), `canvas_selection.rs` (1,406), `canvas_item.rs` (992). Laboratory cases elsewhere
that press its controls: `area_mutation_tests.rs` (861), `physics.rs` (1,730); the catalogue `laboratory/catalogue.rs`
(102) and `laboratory/interface.rs` (1,964). Requirements: `01` §3.3, `01b` R40–R48; design `05z` §3 and §6. No i18n
keys: every string is English. No store entry, item kind, `canvas_host` factory, recovery message or Operation command.
No handbook text outside `.lingua` files (not searched, per the brief).

The influence report is a section, not a canvas item: "Rules affecting a Sand" on the Edit panel's General tab, and the
same section narrowed to one Area inside that Area's settings on the Areas tab. For one item, the "Inspected Sand", it
explains for each Area of the open workspace whether the Area acts on it and, if not, why; the force, sorting slot, size
and immunity it gets; and the state of the Area's Record changes (`01b` R43–R44). Below the text are the switches that
protect Records: pausing the workspace's rules or one Area, and the two limits of R42.

**Where it appears**

| # | Behaviour |
| --- | --- |
| IR1 | On the General tab, after "Edit native component" and "Sand surface effect…" and before "Deletion confirmation": the heading "Rules affecting a Sand" (18 px), the note "Click a Sand in edit mode. This explanation stays available while you adjust its Areas. Pauses stop Area effects, sounds and boundary changes. Submitted Record changes may still finish.", the report text (14 px), then its controls (EM48) |
| IR2 | On the Areas tab, first inside the selected Area's "General" section, which is collapsed by default (header "General" with "+" / "−"; its state remembered for the canvas until Lince closes): the same heading, note, text and controls, the text narrowed to that Area. **changed** |

**The subject ("Inspected Sand")**

| # | Behaviour |
| --- | --- |
| IR3 | Per canvas, the subject is the first selected canvas item that is not an Area; with none, Inspection's inspected element (IN6, IN35), if it is a canvas item that can be selected. An element inside a Castle cannot be the subject; selecting only Areas keeps the previous subject. **changed** |
| IR4 | The subject stays after the selection is cleared, as long as it can still be selected: on this canvas, in the open workspace or showing through a hole, shown, not temporary, allowed by the tutorial's step. Otherwise it is dropped, for example when the workspace is switched |
| IR5 | It is chosen and evaluated in both modes, but shown only in the Edit panel. It is not saved. **changed** |

**The text**

| # | Behaviour |
| --- | --- |
| IR6 | Without a subject: "Select a Sand to inspect its evaluated rules."; before its first evaluation: "Waiting for rule evaluation." |
| IR7 | The report starts "Inspected Sand", then the subject's condition (IR8), then "Combined force: ({x}, {y}, {z}). Size multiplier: {m}." with two decimals; in the flat view the middle number is the vertical and reads 0.00 |
| IR8 | The condition, the first that applies: "Pinned to the screen: forces, sorting, size and boundary changes are suppressed."; "Position pinned in space: forces cannot move this Sand; size rules still apply."; "Another member of this Sand's group is pinned; the group stays fixed."; "This Sand or its group is being edited or placed; ordinary movement is temporarily held."; "A Record change is pending; physics temporarily holds this Sand or its group."; "Workspace rules are paused: Area effects and boundary changes are stopped."; "Workspace physics is off: evaluated forces and sorting do not move this Sand."; "Workspace physics is on." |
| IR9 | Then, when it applies: "Some forces oppose one another. Pause an Area to isolate its effect." (the forces' sum is shorter than half the sum of their lengths); "Combined force was limited to 1000000." (the sum is longer than 1,000,000; the force applied is cut to that length) |
| IR10 | Always then: "Size stays between 0.05 and 20 times its base size. Boundary-change requests and repeated cycles have the limits below." |
| IR11 | One entry per Area of the subject's workspace, every one of them, in the order they are evaluated (in an Area's settings only that Area; an Area removed meanwhile is skipped): "{name}: {Attract or Repel} / {Simple or Newtonian}: {reason}. Force ({x}, {y}, {z})." **changed** |
| IR12 | Reasons: "eligible"; "Area disabled"; "paused" (the Area, the Area that owns a generated group, the workspace's rules, or the Laboratory suspending the canvas); "Record does not match the filter"; "outside influence reach"; "outside the Area boundary"; "blocked by immunity from {name}" ("removed Area" if the shielding Area is gone); "Area and Sand belong to the same group" (3D view); "Sand pinned to the screen" (every force is then 0) |
| IR13 | Under an entry, when they apply: "Attraction/repulsion is switched off; sorting can still act."; "Sorting: {horizontal or vertical}[, reversed], strength {s}, slot at ({x}, {y}, {z})." or "… no slot for this Sand."; "Size rule: {reason}; multiplier {m}." (an Area whose scale is not 1); "Immunity {External, Internal, All, Containment or Isolation}; boundary {contains or does not contain} this Sand. Other rules above name this Area when it blocks them."; and, for an Area with Record changes, its boundary line (IR14) |
| IR14 | Boundary lines, the first that applies: "Area removed."; "Boundary changes suppressed: Sand pinned to the screen."; "Boundary changes suppressed: this Record belongs to another Organ."; "Boundary changes switched off."; "Boundary change pending; submitted changes may still finish when paused."; "Boundary crossing waiting for request capacity."; "Boundary changes suppressed by immunity."; "At least one copy of this Record is inside and eligible for future exit changes."; "At least one copy of this Record is inside; it does not match the change filter."; "All copies of this Record are outside; an eligible entry can trigger configured changes."; "Boundary changes require a local Record."; otherwise the Area's current status, such as "Property changes enabled for future crossings. Settings and permissions are checked automatically.", "Area paused: repeated boundary cycle for this Record. Review the forces and entry/exit changes before resuming." or "Property changes inactive. Overlapping Areas request conflicting Record changes."; "Boundary changes inactive." when it has none |
| IR15 | At the end: "No valid Areas are present in this workspace." when there are none; then the workspace settings error, if any: "Physics is off and rules are paused. Could not read {path}: {error}", "Physics is off and rules are paused. Could not save workspace settings: {error}" or "Rules paused. Could not save workspace settings: {error}" |
| IR16 | The text follows the subject live (it moves, an Area or the rules change, its Record changes). It is replaced only when its content differs, and the buttons below are kept, with keyboard focus, while it changes. A button whose own label or limit changes (after "Pause …", "Resume …", "Allow up to …", "Pause after …") is replaced, and keyboard focus leaves it. **changed** |
| IR17 | In the 3D view forces are full 3D vectors with a vertical part, and a limited reach also ends at the Area's depth (R45) |

**The controls**

| # | Behaviour |
| --- | --- |
| IR18 | "Pause workspace rules" / "Resume workspace rules", for the canvas's open workspace |
| IR19 | "In-flight Record changes: {n} maximum", with "Allow up to 8 requests", "Allow up to 32 requests", "Allow up to 64 requests". Default 64; the settings file accepts 1 to 64 |
| IR20 | "Cycle limit: {n} identical crossings per Record in 10 seconds", with "Pause after 2 repetitions", "Pause after 4 repetitions", "Pause after 8 repetitions". Default 4; the settings file accepts 2 to 16 |
| IR21 | One button per Area: "Pause {name}" / "Resume {name}". On General: each Area of the report that belongs to this canvas in the open workspace (generated group Areas excepted), so none without a subject. In an Area's settings: that Area, with or without a subject |
| IR22 | The controls act only on the canvas's open workspace; an Area of another workspace cannot be paused from here (IR33) |

**What the controls do**

| # | Behaviour |
| --- | --- |
| IR23 | Pausing the workspace's rules stops, for all its Areas: forces, sorting, size and immunity (items stop where they are; physics stays on), sounds, holes (they close) and Record changes. Every Area of the workspace then shows "Workspace rules paused. Already submitted changes may still finish." Resuming lets them act again |
| IR24 | Pausing an Area stops the same for that Area, and a hole closes; it shows "Area paused. Already submitted changes may still finish."; resuming shows "Area resumed. Future crossings can apply configured changes." |
| IR25 | A pause or resume drops that Area's waiting Record changes that have not started, with those of Areas sharing them, and forgets its crossing counts; a change already being applied finishes and stays counted. Crossings made during the pause are not applied afterwards; after resuming, configured changes arm again by themselves and count from the current positions |
| IR26 | The limits at work: changes beyond the maximum wait their turn ("Boundary crossing waiting for request capacity."); the same direction crossed as many times as the cycle limit within 10 seconds pauses the Area on the next crossing ("Area paused: repeated boundary cycle for this Record. …"), and so does a full crossing memory of 4,096 Area and Record pairs ("Area paused: the bounded crossing history is full. Resume after reviewing the rules."). Such an Area stays paused until resumed here or in its settings |
| IR27 | A rule change that cannot be written keeps the previous values, pauses the workspace's rules and shows "Rules paused. Could not save workspace settings: {error}" (IR15) |

**Its data**

| # | Behaviour |
| --- | --- |
| IR28 | No backend request and no Record fields of its own: it reads the canvas's Areas, the subject's Record properties as the Areas' filters see them, and the evaluation the Areas already make for the subject. It writes the Areas' pause and the workspace's rule settings |

**Saved, restored, closed**

| # | Behaviour |
| --- | --- |
| IR29 | The rule settings are saved in the workspace's settings file `workspaces/{id}/workspace.toml`, section `[rules]` (`paused`, `max_pending`, `max_repeats`); temporary Laboratory workspaces keep them in memory. An unreadable file or invalid values pause the rules (IR15) |
| IR30 | An Area's pause is one of the Area's settings and is saved with the workspace |
| IR31 | The subject and the section are not saved. Leaving the General tab or the Area discards the section; it is rebuilt when shown again |

**What the Laboratory checks**

| # | Behaviour |
| --- | --- |
| IR32 | `explanation_matches_forces_and_names_suppressed_rules`: the report's force equals the force applied and names "Pull"; a shielding Area makes it "blocked by immunity from Shield" with no force; pausing "Shield" from the report lets "Pull" act; a quantity that no longer matches reads "Record does not match the filter" |
| IR33 | `pins_and_workspace_pause_stop_effects_and_cannot_modify_other_workspaces`: a sorting Area gives a slot and a size of 2; pinned to the screen: no force and "Sand pinned to the screen"; workspace rules paused: no force, size 1, "paused"; resumed: force again; an Area moved to workspace 2 cannot be paused from workspace 1; switching to workspace 2 drops the subject and its report |
| IR34 | `spatial_explanation_keeps_full_force_vectors_and_paused_immunity`: in 3D the report's force equals the 3D force applied, with an upward part; pausing the Area gives no force and "paused" |
| IR35 | `live_panels_reuse_evaluation_and_preserve_controls_while_sands_move`: moving the subject keeps every button; the narrowed text names its Area; the text shown equals the full report |
| IR36 | The Areas' cases `pauses_cancel_preview_submission_and_resume_from_current_positions` (an Area or workspace pause before submission writes nothing; after resuming only later crossings write) and `pauses_keep_submitted_requests_counted_until_confirmation` (a change already applying finishes during a pause); the physics case `toggles_start_real_motion_and_stop_at_current_positions_without_stale_velocity` (pausing the rules stops items where they are without turning physics off; resuming moves them again) |

### Where the new core would change what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| IR3, IR5, IR16 | every frame, for every canvas and in both modes, the subject is chosen again and its evaluation kept; while a report is shown its text is compared again every frame | the report is asked for the one subject only while a report is shown, as `05z` §3 has it ("the physics thread answers the question for one body on request"), and refreshed when the subject, an Area, the rules or the subject's Record change; nothing runs while idle | **changed** (`04` principle 6) |
| IR2 | inside the collapsed "General" section the report is still evaluated and updated | built only while the section is open and shown, paused while hidden | **changed** (`05e` §11) |
| IR11, IR16 | one block of text, replaced whole when any part differs; a control whose label changes is replaced and loses focus | one row per header line and per Area entry; only the rows that changed change; a control keeps its place and focus when its label changes | **changed** (`05f` §3) |
| IR3 | the subject comes from a click or a pointer selection | the canvas item with keyboard focus can be made the subject | **changed** (X3) |

### Cross-references

- **Embedded from other components.** The boundary lines and Area statuses (IR14, IR23–IR26) are the Area triggers' messages
  (`area_mutation.rs`, R40–R43), shown here as they are. The forces, slots, sizes and immunity are the Areas' evaluation
  (`area_effects.rs`, and Dynamics in 3D, `topology/influence.rs`, R44–R47). The rule settings and their file belong to
  the workspace settings, as do physics and the settings errors (EM43).
- **Parts of this component embedded elsewhere.** The section is part of the General tab (EM48) and of the selected Area's
  settings on the Areas tab (EM81 onward, `area_panel.rs`). Its controls are pressed by the Areas' and physics' cases.
- **The shell.** The subject comes from the canvas selection and from Inspection (IN6, IN35, `05al`); the Edit panel and
  the collapsible section; holes closing on a pause (R48, `topology/holes.rs`); sounds stopping (`sound_area.rs`).
- **The Program and the backend.** No request of its own; the Record changes it pauses are the Area triggers'.
- **Requirements.** R42 (the limits: the report offers 8, 32, 64 and 2, 4, 8 of the ranges 1–64 and 2–16), R43 ("every
  suspended or paused state names its reason, and each card can explain why it does or does not trigger"), R44 (the
  reasons: inactive, shielded by a named Area, out of reach, not matching, outside, pinned).

---

## What the content core already covers (27 November)

Read from `crates/components` and `crates/content` before building: what a Record component can reuse, and
how far it goes.

| Component | Already built | Lines it reaches |
| --- | --- | --- |
| RV | `components::card::record_card_body`: the Record card's shape, read only — title, an identity line, the assertions as text, filled properties as rows, the toolbar's two buttons, an accordion in four groups whose members differ from the product's (RV24, open question 1). `card::description` and `card::body_document`: a body rendered as Markdown blocks. Composition Record parts in three arrangements. `card::call_placeholder` | parts of RV18, RV21–RV23, RV26, RV32 (rendered mode only), RV65 (call), RV68 (CC18, done); nothing editable |
| RX | — | — |
| RC | — | — |
| RL | the Protein Area's relation view (`components::protein`, `View::Relation`): the graph arrangement through Dynamics, arrows between members (`World::set_edges`), template cards | RL15–RL21 (without the 4,096 cap), RL31–RL34; not the colour rules (RL35–RL54) or their editor (RL55–RL69); the store preset (RL1–RL9) is the Program's |
| PC | the Protein Area itself, as the cards a Castle hands over to | PC59–PC62 in part; not the form, running, the table, saving or editing for another component |
| DE | `content::markdown`: blocks with stable ids — headings, bold and italic faces, inline code and link colours, quotes, code blocks as monospace lines, tables as rows of cells, task items whose checkbox edits the body, pictures by demand (16 MiB), rules; a long body as a measured virtual list parsed on a worker. Text fields bound to a Record field through its text session (collaborative typing, save states) | parts of DE11–DE29 and DE39; not Raw / Pretty / Side by side, link navigation, Mermaid, stored assets, transclusion, "Draw…", "Transclude…" |
| SV, IF, IN, IR | — | — |

## Status after round 1 (27 November)

What the protocol tests check (the stage double; the real Stage where noted), what is built but not yet
checked, and what is not built. "Elsewhere" marks lines that belong to the shell, the Program, the
backend or another workstream's component (each section's cross-references).

| Component | Checked by tests | Built, not yet checked | Not built (remaining) | Elsewhere |
| --- | --- | --- | --- | --- |
| RV | RV8, RV9 changed, RV12–RV15, RV17, RV18, RV20 changed, RV21–RV24, RV25 changed, RV26–RV28, RV31 (also through the real Stage), RV33–RV37, RV38, RV46, RV47 (hosted, RE-6), RV49 changed, RV50 (through the real Stage), RV52 changed, RV55, RV57, RV59 changed, RV60 changed, RV62, RV65, RV81, RV82, RV85, RV87 changed (idle composes nothing, real Stage), RV39, RV40, RV41 changed, RV42, RV43 (the assignee picker, RE-15) | RV7 (grows to 1,000 px, then scrolls), RV16, RV19, RV29, RV30 (RE-8), RV32, RV44–RV45 (hosted, Life's), RV53, RV54 changed, RV63 | RV10, RV11, RV48 (extension columns, RX70), RV51, RV56 (undo, RE-10), RV58, RV61 (the source card, SV), RV64 (RE-13), RV69, RV70–RV72 (the Fiote variant), RV73–RV77 (application windows), RV83, RV88 | RV1–RV6 (openers and placement: the Program, through "open-record"), RV66–RV67 (presented components), RV68 (CC18, `lince-components`), RV78–RV80 (store), RV84, RV86 (restore, the draft guard), RV89 (tutorial) |
| RX | RX11 changed (one live query, no polling), RX22, RX23 changed, RX24, RX25 changed, RX26, RX29, RX31, RX33, RX34 changed, RX35, RX36 changed, RX37, RX39, RX40–RX42, RX45, RX46 changed, RX47–RX49, RX50 changed, RX52, RX73 (RE-17) | RX5, RX6, RX7 (the Record's title; no reference field), RX8 changed, RX10, RX13 changed, RX14 changed, RX17, RX28, RX30, RX32, RX38, RX54 | RX9, RX12, RX15, RX16, RX18, RX19, RX20–RX21, RX27, RX43, RX51, RX55–RX65 (schema editing), RX66–RX68 (the picker), RX69 (Dropdown Sand), RX70–RX72 (columns), RX74, RX76 (RE-18) | RX1 (the Program hears "edit-extensions" and places an editor), RX2–RX4 (store, Area templates), RX44, RX53, RX78 (the backend), RX75, RX77 |
| RC | — | — | RC1–RC80 | — |
| RL | — | — | RL1–RL77 | — |
| PC | — | — | PC1–PC90 | — |
| DE | DE2, DE5–DE9, DE10 changed, DE12, DE13, DE22 (a heading), DE75–DE77 changed | DE14, DE16 (the save-state line, for hosts that ask), DE19, DE20 changed (RE-14), DE21, DE23, DE24, DE25 changed (RE-7), DE26–DE28, DE39 (pictures by demand) | DE3, DE4, DE11, DE15, DE17, DE18, DE29–DE38 (links), DE40–DE56 (picture sources and limits, stored assets, Mermaid), DE57–DE68 (transclusion), DE69–DE74 (inserting), DE78, DE80–DE83 | DE1, DE79 (hosts and saving: the host's) |
| SV | — | — | SV1–SV86 | — |
| IF | — | — | IF1–IF54 | — |
| IN | — | — | IN1–IN46 | — |
| IR | — | — | IR1–IR36 | — |

**Waiting on Content** (queued by `main` for Content's next round, 27 November): a 2,000-block body opening
in steps of at most 0.5 ms (RV32, DE20: a smaller first window, a per-Record block cache, list rows built
in deferred units; measured 1.15 ms warm, `DECISIONS.md` "Measurements"); an undo stack for local fields
(RV56); an incremental re-cut of an edited block (DE75–DE77: today the whole body is cut again on a worker).

## Status after round 2 (27 November)

Changes to round 1's table, and the creation form. RV37's date picker, RV38, RV44–RV47 now come through
the keys of `lince-component-hosts` (`DECISIONS.md` RE-19); the view's hosted-parts test checks each key.

| Component | Checked by tests | Built, not yet checked | Not built (remaining) | Elsewhere |
| --- | --- | --- | --- | --- |
| RV | as round 1, and RV37 (the "▦" picker beside Start and Due, hosted), RV44–RV46 (hosted, Life's keys), RV47 (hosted, the `Threads` key) | as round 1 | as round 1 | as round 1 |
| RC | RC8, RC9 (its fields; the draft editor when hosted), RC10, RC14, RC15 (also through the real Stage), RC19 changed, RC20 changed, RC23, RC24, RC25 changed (also through the real Stage), RC31, RC33, RC35, RC36, RC37, RC38, RC40, RC41, RC43, RC44, RC45, RC47, RC49, RC50, RC51, RC54, RC56, RC62, RC63, RC66, RC72, RC73, RC74, RC76, RC78 changed (an idle form composes nothing, real Stage) | RC7, RC12 (sizes changed, RE-25), RC13, RC16, RC32 (placed as the Stage places popups), RC39, RC42, RC46, RC52 (through the hosted draft editor), RC55, RC57, RC60, RC64, RC65 | RC2, RC3, RC11, RC26, RC68–RC71 (the Command variant), RC4, RC48 (a form over an existing castle), RC9's "Date / time" buttons (an unbound date picker, asked of Boards), RC21, RC27 (conditions on assertions), RC28, RC29 (conditions on rows), RC34 (the "100 of N" line), RC53 (Area defaults), RC77 changed | RC1 (the store entry: the Program's line), RC5 (one form per castle: by construction), RC6 (Laboratory), RC17, RC18 (the form is the castle, RE-22), RC58, RC59, RC61 (the backend's and the transport's refusals), RC67 (the backend: one step), RC75 changed (RE-22), RC79 changed |

## Status after round 3 (27 November)

Changes to the tables above. The decisions are `DECISIONS.md` RE-26 onwards.

| Component | Checked by tests | Built, not yet checked | Not built (remaining) | Elsewhere |
| --- | --- | --- | --- | --- |
| RV | as round 2, and RV56 (the one-line properties through their own history; the assignees' changes undone and redone as new changes, RE-26), RV43 (Escape also from a person's row, RE-30), RV82 (title only and the accordion saved and restored by the Program, RE-31) | as round 2 | as round 2 without RV56; of RV82, a custom presentation, styles and room placements | as round 2; of RV56, assertions and work logs are Boards' and Life's parts |
| RC | as round 2, and RC41 (a press on a match with the keyboard handed back to its field, RE-29), RC9's "Date / time" (hosted: Boards' `DateChoice`, RE-38), RC34 ("100 of N matches shown", RE-37) | as round 2 | as round 2 without RC9's buttons and RC34; RC23 changed (loading shows before the first answer only, RE-28) | as round 2 |
| RX | as round 1, and RX26 ("Edit schema" where the schema may be edited), RX38 (Escape also from a choice's row, RE-30), RX55 (also through the real Stage: "New schema" from the keyboard; "Edit schema"; refused over a draft of values), RX56 (name, hint, "Save schema", "Back" refusing over edits, "Discard draft"), RX57, RX58 (a saved field's type fixed; an unsaved one's changed, choices dropped or started), RX59 changed (one list, filtered as typed), RX60, RX61 (parts as text; untouched parts back as stored, RE-34), RX62 and RX64 (the draft checked before it is sent), RX63 (saved whole; a new schema chosen by its receipt), RX65 (identities kept through renaming, moving and archiving), RX11 and RX13 changed (an idle editor composes nothing, real Stage), RX7 (the Record's row), RX20 ("Open Record": a typed reference found, none, too long, blank; refused over a draft), RX21 ("Browse Records"), RX22, RX66–RX68 changed (the picker: a windowed query re-issued as the text changes; a press or Enter picks; the presets' "Choose …" buttons, RE-35), RX73 (the Record opened is saved; a Dropdown Sand's schema and field), RX6, RX27 and RX69 (the Dropdown Sand: choice fields offered, the one chosen shown alone, "Field unavailable", RE-39) | as round 1, and RX43 (parts without a name), RX47 ("Discard draft" drops the schema form) | RX9, RX12, RX15, RX16, RX18, RX19, RX51, RX70–RX72 (columns), RX76; of RX27, the fields a panel adding a column lists | as round 1; RX2's second store entry is the Program's line (`records.dropdown`) |
| DE | as round 1, and DE75–DE77 changed (a small edit of a long body cut again in the same turn around its change, its neighbours' rows kept; a large change on the worker, RE-27) | as round 1 | as round 1 | as round 1 |

## Status after round 4 (28 November: the port to completion, code only — nothing here was run)

| Component | Built (compiled, tests written and never run) | Not built (remaining) | Elsewhere |
| --- | --- | --- | --- |
| PC | PC1–PC3, PC5–PC10, PC11 (a refused edit keeps the field's text as it was), PC12 changed (RE-42), PC13–PC37, PC39–PC47 and PC49 (through a run, RE-41), PC51–PC58 (PC51–PC52 changed: one continuous list; RE-43), PC59–PC62 changed (RE-45), PC63–PC66, PC67–PC70 (RE-47, RE-48), PC72–PC76 changed (RE-44), PC79–PC80, PC82 changed (RE-46), PC83, PC87 (the shared dropdown), PC90's statuses but the two of the connection | PC48 and the "No Cell connection" refusals (no connection state in Content), PC71 (one Cell on the new core), PC77–PC78 changed (RE-44), PC81 (an invalid saved query starts as a new one), PC84–PC86 | PC4 (the wheel: Content's scroll nodes), PC38 (the backend, at Run and Save), PC50 (the Program: one local Cell), PC88 (Laboratory), PC89 |
| RL | RL1–RL2, RL5, RL7–RL8, RL10 (the store entry and the Area it places, RE-50); RL35–RL48 as a model with its checks and evaluation, no editor and no colouring yet (RE-51) | RL23 (labels), RL11–RL13 and RL49–RL53 (the colour inputs and the colours shown), RL55–RL69 (the editor) | RL15–RL22, RL24–RL27, RL31–RL34 (`components::protein`, Dynamics, the Stage), RL3–RL4, RL70–RL75 (the Program, the shell) |
| RX | as round 3, and RX9 ("Retry same change", RE-52) | RX12, RX15, RX16, RX18, RX19, RX51, RX70–RX72 (columns), RX76 | as round 3 |

## Status after round 5 (28 November: code only — nothing here was run)

| Component | Built (compiled, tests written and never run) | Not built (remaining) | Elsewhere |
| --- | --- | --- | --- |
| RL | as round 4, and RL11–RL14 (the colours' run, RE-54), RL35–RL48 at work, RL49, RL51, RL52's line and arrowhead, RL53 (cards and arrows coloured, RE-55), RL50 changed (RE-56), RL55–RL69 (the editor, RE-53; RL56 changed: a window of its own, and a key for the Areas page), RL70's rules (saved with the Area, given back when it is declared) | RL23 and RL52's label (RE-57), RL54 (component authoring is not on the new core), RL71's report of skipped Areas (invalid rules are left out, silently) | as round 4 |
| PC | as round 4, and PC72's "Configure Protein" on a Protein Area (RE-58) | as round 4 | as round 4 |
| DE | as round 3, and DE30–DE35, DE37–DE38 (links, RE-59; DE32–DE34 changed), DE39–DE45, DE47–DE48 (pictures, RE-61), DE53–DE56 (diagrams, RE-62), DE57–DE61, DE63–DE64, DE68 (transclusion, RE-60), DE69–DE71 ("Transclude…") | DE36 (the tutorial's and the handbook's links), DE46 (a frame's controls panel), DE49–DE50, DE72–DE74 (drawings, RE-63), DE62 and DE65–DE66 (embedded documents and files: offered through "Open linked source"), DE67 (one limit for the whole interface), DE3–DE4, DE11, DE15, DE17–DE18, DE78, DE80–DE83 | DE29 (Content's Markdown), `description/shader*` (a render agent's) |

## Status after round 6 (28 November: code only — nothing here was run)

| Component | Built (compiled, tests written and never run) | Not built (remaining) | Elsewhere |
| --- | --- | --- | --- |
| RX | as round 4, and RX3 changed (a popup of the Area's own button, with the columns' removal), RX4, RX27 (every field that is not archived), RX70–RX72 (RE-64) | RX12, RX15, RX16, RX18, RX19, RX51, RX76 | as round 3 |
| RV | as round 3, and RV48 (extension columns), RV70 (the Fiote arrangement; its content a hosted part, RE-66), RV72 ("open-fiote-castle"), RV73 (the header; no app id yet), RV74, RV77 changed (the view owns the creation, RE-65), "Simulate" and "Inspect permitted Transfer experience" under "Record actions" (RE-67) | RV10, RV11, RV51, RV56, RV58, RV64, RV69, RV83, RV88 | RV71 (the store's "Fiote Castle": the backend's request, the assistant's component), RV75 (the desktop components' panels), RV76 (capture: the Stage's) |
| DE | as round 5, and DE30 changed back to the product's: a link opens on a press in the text itself (RE-68) | as round 5 | as round 5 |

## Status after round 7 (28 November: code only — never compiled, nothing run)

The Protein Area (the old `protein_area*`; no parity list of its own: the lines of chunk 5e in
`.agents/port-chunks.md`), `DECISIONS.md` RE-69 to RE-74.

| Old file | Built | Not built |
| --- | --- | --- |
| `protein_area/rows.rs` | a card's actions: "Open Record", "Simulate", "WGSL effect…", "Extensions…", the date pickers, "Delete this Record" (RE-70) | — |
| `protein_area/ui.rs` | "Make this a Protein Area", "Configure Protein", "Stop Protein" / "Start Protein", columns, gap, card width, "Record Castle", "Record effects", the row template's properties, the delete button, the listener, the arrows, the match filter with its count (RE-69) | spawn placement, destination Areas, grouping's controls, the starting accordion layout |
| `protein_area.rs` | an Area turned into a Protein Area in place and back, started and stopped, saved and restored | the data source "Organ" (backend) |
| `protein_area/filter.rs` | "Use a Protein filter for existing Sands" (`View::MatchOnly`), and the Protein Castle on a drawn Area's filter (RE-72) | the second filter ("Match for property changes": Record changes on entry are not on the new core) |
| `protein_area/date_order.rs` | "Nearest to today first", again at local midnight (RE-73) | — |
| `protein_area/presentation/fields.rs`, `presentation/ui.rs` | a field's width, height and wrapping; "Present as" with its preview, "Apply presentation", "Undo presentation" (RE-74) | the fields' comparison, local values in the preview |
| `record_creation.rs` | RC2 changed, RC11, RC26, RC68, RC69, RC71 changed (the Command form, RE-75); RC70 as the product; RC4, RC48 (the form over a castle's Record, RE-76) | RC3 (the form over a Command Castle: the files components' castle has its own finder) |
| `record_creation/search/preparation.rs` | RC27 changed (chips only), RC28, RC29 (RE-77) | — |

