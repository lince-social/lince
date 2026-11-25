# Decisions taken while building `lince-controls` and `lince-tools-workspace`

The shared controls (dropdown, slider, colour picker, question form, schedule editor) and the
tools that act on the workspace (the edit panel, the operation palette, the deletion confirmation,
tooltips, the shortcut editor, the tutorial's card, Overview, the toolbar and its corner mark), all
ordinary elements on the content core (`05u` #38: there is one kind of element). What each can do
comes from today's product (its parity list: `crates/controls/PARITY.md`, `PARITY.md` here); how it
does it comes from the design (`04-tuned-architecture.md`, `05ac`, `05k`, `05am`, `05d`, `05m`
§10–11, `05u`). Every place where the code departs from the design, fills a gap the design leaves,
or chooses between readings is listed here. **gap**: the design does not cover it; **deviation**:
done differently; **interim**: stands in until another workstream delivers; **reading**: a choice
between possible readings.

## Method

- **EL-01 — Parity first, from the product; behaviour from the design** (the owner's rule for this
  round). Each element's capabilities were collected from `crates/interface/src/native/<element>*`,
  its tests, its Laboratory rules, its labels in `crates/i18n` and the handbook (prefixes DD, SL,
  CP, QF, SE, EM, OP, OV, TT, CF, SK, TU, CC). The old modules were read for *what* only. A line
  where the design has a better answer is marked "changed" with its default; tests name the lines
  they check.

## Elements pinned to the screen

- **EL-02 — One kind of element; the defaults are ordinary placements** (`05u` #38). The toolbar
  and its corner mark, the edit panel, the palette, the deletion dialog, the tooltip, the tutorial's
  card and Overview are tools built by `Workspace::builder` like any other. `Workspace::defaults`
  lists what a new workspace starts with and each one's default placement — a `ScreenPin` (the
  toolbar and its corner mark at the bottom-left: anchor [0, 1]), a `Fill` of the usable rectangle
  or the output (the edit panel, the palette, the dialog, Overview, the tutorial's card) or a popup
  (the tooltip) — with its layer and when it shows (always, in edit mode, on request, revealed by
  the corner); the Program seeds them into the saved scene as ordinary placements the user can
  remove, move and restyle, with undo. A pinned element that covers a
  rectangle lays its rows out inside it (`05am` §6: "laid out by Content against that rectangle")
  and is transparent where it has no region (C-42), so it takes input only on its controls.
- **EL-03 — What an element asks of the Stage goes through Content's element methods** (done
  2026-11-24): `World::declare`, `popup`, `close_popup`, `pin`, `fill`, `set_layer`, `set_visible`,
  `reveal`, `camera`, `set_immediate`, `set_edit_mode`, `dismiss`, `modal`, `capture_keys`; commands
  and shell events (`Mode`, `DeleteRequest`, `Tooltip`, `PopupDismissed`, `CanvasZoom`) arrive
  through `on_command` and `on_shell`. `lince_controls::screen::Request` keeps only what the Stage
  has no request for yet, `Highlight` (requested), handed out by `screen::take()` on the Content
  thread to whoever plays the Stage. The Stage's placement rules are written as pure
  functions (`screen::place_popup`, `tooltip::place_tooltip`) so the tests' double and the Stage
  agree.
- **EL-04 — Item ids come from `World::alloc_item`** (done): the Stage grants Content blocks of ids
  (`UiEvent::ItemBlock`), so a popup is declared and built in the handler that opens it. Until a
  block is granted (the stage double grants none), ids count up from `screen::ITEM_BASE`. A closed
  popup's id is used again (EL-29).

## Shared controls

- **EL-05 — Popups are items pinned to the screen, built in the handler that opens them** (`05am`
  §3 steps 4 and 7, `05d` §7). A menu or picker is its own item in layer 8, declared
  (`World::declare`: the Stage makes its placement with no round trip), built at once and placed
  by the Stage under its control (above when there is no room; 4 px gap, 8 px margin). One chain of
  popups is open at a time: a control inside an open popup keeps it (a nested picker); any other
  control closes the chain. A popup closes with its control's rows; Escape on any of its controls
  closes it and gives the keyboard back to the control that opened it.
- **EL-06 — The dropdown's keyboard** (reading of `05am` §3 and `05ac` §10). Tab or Down from the
  open toggle moves into the menu; Up, Down, Home, End move between choices (wrapping); Escape
  closes and gives the keyboard back; choosing gives it back and then runs the action.
- **EL-07 — Pressing a slider's track lands on one of up to 32 parts** (interim). Dragging the thumb
  is the Stage's (`05k`); value dragging is approved for later. Meanwhile the track is cut into
  equal parts that take the value at their place; keys and the wheel move it by steps.
- **EL-08 — The colour picker's square and strip are painted by the Stage** (done): one primitive
  each (`World::set_paint` with `Paint::PickerHsv { hue }` and `Paint::PickerHue`, Stage · render's).
  Presses land on transparent cells over them, 16 × 12 and 24, until the Stage drags value regions
  (EL-07).
- **EL-09 — The question form reads JSON with `serde_json`, in the form's own order** (reading of
  `05x`: no backend crate in Content). The backend's form rules are checked locally; `pattern` and
  the `uri`, `date` and `date-time` formats are left to the backend's refusal when the answers are
  sent (Content has no regular expressions).
- **EL-10 — Time zones come from the Program** (gap). The schedule editor's conversions need a
  time-zone database Content cannot carry (`05x`); the Program installs one (`Zones`, through
  `Env::zones`), and without it only UTC is known and the editor says so. A Record's date is an edit
  shown at once; the editor waits for its receipt before it closes and shows a refusal.

## The edit panel

- **EL-11 — A tab's page is built when the tab is chosen; what it holds that the user typed is kept
  apart** (deviation from `05k` "tabs built when first chosen and kept"). Keeping a page's rows
  while another tab shows needs a hidden subtree (no layout space, no drawing, no regions, out of
  the accessibility tree) that Content does not offer yet. Meanwhile the store's filter, the
  workspace name and the shortcut editor's draft survive a switch, and a page costs well under a
  millisecond to build. The panel's rows are kept for 2 s after edit mode ends (the item's grace).
- **EL-12 — The tabs show their names** (deviation from the product's icon-only tabs, EM37; in the
  direction of `05ac` §5 and TT2). The face has no icon glyphs, and named tabs in rows of three are
  reachable and readable on a narrow output.
- **EL-13 — The panel's default geometry is the owner's requirement** (`05am` §6). Pinned over the
  usable rectangle, the panel lays out its frame flush against the left edge, 420 px wide or the
  usable width, from the top to 8 px above the toolbar's Edit toggle: it keeps `GAP + CONTROL_H +
  PAD` = 52 px free at the bottom, where the toolbar's 40 px control sits 4 px above the bottom
  (the toolbar is the bottom-left workspace controls, CC8–CC10, EM1). The Stage shrinks the work
  rectangle from the left by the same width in edit mode.
- **EL-14 — The workspace's state comes from the Program; operations go back to it** (gap).
  Workspaces, the trash, settings, the selection, the store's catalogue, licences, the command table
  and the bindings are not Records: the Program sets them in `model::Model` and takes `Op`s (scene
  operations, configuration writes). The tools keep no copy beyond the model.
- **EL-15 — Appearance fields apply on Enter** (interim). The product also applies a value when the
  keyboard leaves its field; `World::focus_tracked` (in progress) will give that.
- **EL-16 — The adjustable panel width, the wider Customization tab and dragging the panel are not
  built** (EM32–EM33): they would layer on the requirement's default geometry.
- **EL-17 — One edit mode** (reading of EM3 with `ShellEvent::Mode`, which names no output): the
  tools hear one flag. Per-output modes would need the event to name its output.
- **EL-18 — Escape in edit mode steps back on the Stage** (reading of EM7): clearing the selection,
  cancelling a drawing tool and letting go of an item are the Stage's.

## The other tools

- **EL-19 — The palette's catalogue is one subscription of slug and head, owned by its item**
  (`05ac` §2): opened when the palette is built, paused with its rows, filtered locally on every key
  by a binary search over the slug-sorted catalogue. The query text is `palette::CATALOGUE`.
- **EL-20 — The palette's `/` list holds its four commands and the shortcut table's commands**
  (reading of OP14 against `05ac` §2's "four commands"), from `Model::commands`.
- **EL-21 — The palette's `@slug` edit is shown at once** (`05f` §8; OP26–OP29 changed).
- **EL-22 — The deletion dialog draws its own dim** (reading of `05ac` §6): it covers the whole
  output with a translucent fill and takes every press there; `Modal` gives it the keyboard.
- **EL-23 — Tooltips are placed by their own rule** (TT17–TT18): centred above the control, 8 px
  away, 4 px inside the output, flipping below near the top except anchored ones (`Request::Tooltip`).
  Their size is estimated from the text and corrected by the item's natural size.
- **EL-24 — The shortcut editor is the edit panel's Shortcuts page** (deviation from SK10's dialog):
  the page holds the search, the command rows (kept by command id, so a row keeps its state while the
  search and the filter change; a virtual list inside the panel's scrolling page is left for when
  nested scroll views are tested on the Stage) and the footer; the draft is the editor's view state
  (`05ac` §7). A captured key reaches it with its modifiers (`Workspace::capture_key`; the Stage's
  `CaptureKeys`).
- **EL-25 — The command table comes from the Program** (gap): the product's 121 commands, scopes and
  defaults (PARITY.md, SK) are data the Stage's key routing and the editor share; the editor takes
  them as `Model::command_table`, and `keys` holds the rules for binding them.
- **EL-26 — The tutorial's card is rows over the Program's lesson** (TU): the lesson engine,
  progress and the practice workspace stay with the Program; the cut-out is the Stage's
  (`Request::Highlight`, requested).
- **EL-27 — Overview's previews are the Stage's views** (`05t` §8); until the Stage draws a view of a
  workspace into an element's rectangle, a card shows its item buttons over an empty frame, placed
  from the boxes the Program gives (`Model::overview_items`).
- **EL-28 — Per-item state lives in `PerItem` stores** (PORTING §5): a palette, dialog, tooltip or
  Overview item finds its state there in its builder; the edit panel's state is one per install.

## Costs and placement on the real Stage

- **EL-29 — A closed popup's id serves the next popup** (`World::alloc_item`'s note; the Stage never
  recycles a placement's row): `popup.rs` keeps closed ids, with the turn they closed in, and takes
  one before asking the Stage's blocks for a fresh one, never in the turn that closed it.
- **EL-30 — `Workspace::apply` places a default with Content's element requests** (`05u` #38): pin,
  fill, layer, visibility or reveal, applied and not saved, for a Program that has not seeded the
  scene and for restoring a default. The Program's seeded scene is what is saved.
- **EL-31 — What one change re-runs is bounded in tests** (`05ah` step 6): `tests/costs.rs` in both
  crates counts the computations of one slider step, menu, choice, hex value, form answer, palette
  key, edit-mode change, tab, search key, dialog and tooltip, asserts a bound for each, and asserts
  that the count does not grow with the other controls on the panel, the choices, the Records in
  the catalogue or the commands in the table.
- **EL-32 — Every element has a body and controls** (the owner's edit-mode rule for any element,
  `05u` #38): every control declares a CLICK, TEXT or FOCUSABLE region (`look::make_button`, fields,
  the slider's track); an element's frame or card takes presses without acting on them
  (`look::block_input`: the edit panel's frame, the toolbar's row, the palette's column, the
  dialog's and the tutorial's cards, Overview's surface), so in edit mode a press there moves the
  element; around its frame an element lets presses through (`BodyHit::None`). An element that
  never takes the pointer (the tooltip) is built before it shows, so it publishes its empty map.
- **EL-33 — An element the user acts on at once is built at once** (`World::build_item`): the edit
  panel when edit mode turns on, the palette, the dialog, Overview, a tooltip and a popup when they
  show. Content otherwise builds an item once its Live demand has lasted 100 ms, and until then the
  Stage hit-tests the item over its whole box.

## What remains

In the order of the two hand-offs (`HANDOFF.md` here and in `crates/controls/`):

1. The slider and the colour picker on the Stage's value dragging (`VALUE` flag, EL-07, EL-08):
   the track parts and the picker's cells go; the channel tracks' gradients (CP4) when the content
   core draws gradients.
2. The tutorial's targets: one target found exactly once (TU13–TU15, TU23, TU24), the cut-out
   through the Stage's highlight request (`Request::Highlight` until then), Free/Assisted gating
   (TU26–TU28, with the Stage); the summary's paths and stopping state (the Program's).
3. The Program's integration: the defaults seeded and declared per workspace, `Op`s translated,
   the model fed, the command table (EL-25).
4. Tooltips on the Stage's tooltip events; the info marks of the tooltip setting (TT5–TT8).
5. Overview: previews as views of workspaces (EL-27), dragging an item to another workspace, edge
   scrolling and file hover, four-finger gestures (the Stage's), the settings section (OV43–OV48).
6. The toolbar on outputs narrower than its 760 px box (a natural-size request or a wrapping row).
7. The shortcut editor: a virtual list (EL-24), the review against the file (SK81–SK90), the
   window-layout dialog (SK91–SK100), the file's status (SK80), mouse-button capture (SK42–SK44),
   the interaction reference (SK9).
8. The edit panel: the scene document, the text page, the canvas colours, the Item controls
   inspector, the item action bar, the Area drawing tools (the Stage's), the Customization,
   Information, Park and Areas pages (their own elements), EL-11 and EL-16.
9. The dropdown: DD11's keyboard-leaving close if wanted back; a virtual list for long menus; the
   05am mandatory Protein case once the Protein Area's filter editor moves.
