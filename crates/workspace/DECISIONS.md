# Decisions taken while building `lince-controls` and `lince-workspace`

The shared controls (dropdown, slider, colour picker, question form, schedule editor) and the
components that act on the workspace (the edit panel, the operation palette, the deletion confirmation,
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
  card and Overview are components built by `Workspace::builder` like any other. `Workspace::defaults`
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
  through `on_command` and `on_shell`; the tutorial's cut-out (`World::highlight`), hiding a
  tooltip (`hide_tooltip`) and the file picker's choice and closing (`file_picked`,
  `file_picker_closed`) too since Content's C-93 (26 November): the interim queue
  `lince_controls::screen::Request` is gone. The Stage's placement rules are pure functions
  (`screen::place_popup` here, `lince_wire::screen::place_tooltip` on the Stage's side), so the
  tests' double and the Stage agree.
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
- **EL-07 — The slider is dragged by the Stage** (done 25 November, stage DS-33; replaces the 32
  interim parts). The track is one value region (`Handlers::value`) whose thumb has its own node:
  a press puts the value under the pointer and the Stage moves the thumb in the frame the pointer
  moves; Content snaps each fraction it gets (at most one per turn) and the filled part of the
  line follows a turn behind the thumb. The Stage stops a drag on the range's steps when they
  divide it exactly and number at most 10,000; a finer or uneven range is dragged continuously and
  snapped by Content. Keys and the wheel move it by steps.
- **EL-08 — The colour picker's square and strip are painted and dragged by the Stage** (done): one
  primitive each (`World::set_paint` with `Paint::PickerHsv { hue }` and `Paint::PickerHue`), and
  each one value region, the square on both axes with a ring, the strip with a marker, both their
  own nodes, placed from the colour. The 16 × 12 and 24 cells are gone. A drag keeps the hue it
  was given exactly (it is not read back from the rounded colour, which would drift); typed hex
  text is kept as typed ("#aBc" stays, not rewritten to "#AABBCC"). The channel tracks'
  gradients (CP4) wait for the content core to draw gradients.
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
  operations, configuration writes). The components keep no copy beyond the model.
- **EL-15 — Appearance fields apply on Enter** (interim; EM46 also applies a value when the
  keyboard leaves its field). **Tried in round 4 and taken out:** one computation per field that
  follows the focus (`World::focus_tracked`) and applies the field's text when the keyboard leaves
  it. It worked, but every change of focus then re-ran one computation per field while the General
  page is built — entering edit mode with its rows kept went from 4 computations to 7 and a tab
  switch from 16 to 19 (`tests/costs.rs` caught it). Do it with one follower for the page (one
  computation per change of focus, which remembers the field that had the keyboard), or with a
  hook from Content for a field losing the keyboard (none exists), and skip a field that holds the
  value already applied, so one only passed through asks the Program nothing. Parked with the
  rest (the owner's decision of 28 November).
- **EL-16 — The adjustable panel width, the wider Customization tab and dragging the panel are not
  built** (EM32–EM33): they would layer on the requirement's default geometry.
- **EL-17 — One edit mode** (reading of EM3 with `ShellEvent::Mode`, which names no output): the
  components hear one flag. Per-output modes would need the event to name its output.
- **EL-18 — Escape in edit mode steps back on the Stage** (reading of EM7): clearing the selection,
  cancelling a drawing tool and letting go of an item are the Stage's.

## The other components

- **EL-19 — The palette's catalogue is one subscription of slug and head, owned by its item**
  (`05ac` §2): opened when the palette is built, paused with its rows, filtered locally on every key
  by a binary search over the slug-sorted catalogue. The query text is `palette::CATALOGUE`.
- **EL-20 — The palette's `/` list holds its four commands and the shortcut table's commands**
  (reading of OP14 against `05ac` §2's "four commands"), from `Model::commands`.
- **EL-21 — The palette's `@slug` edit is shown at once** (`05f` §8; OP26–OP29 changed).
- **EL-22 — The deletion dialog draws its own dim** (reading of `05ac` §6): it covers the whole
  output with a translucent fill and takes every press there; `Modal` gives it the keyboard.
- **EL-23 — Tooltips: the Stage tells, the element shows, the Stage places and hides** (stage DS-32;
  done 25 November). `ShellEvent::Tooltip { on: true }` brings the control's text and whether it is
  anchored; the element lays its paragraph out at once (at most 280 px wide) and asks
  `World::show_tooltip` with that exact size; the Stage centres it above the control, keeps it
  inside the output, follows the control, hides it on a press, on leaving, when the control's
  element hides and after 10 s unless anchored, and says so (`on: false`), which the element only
  notes. The text is kept while hidden, so showing it again rebuilds nothing. When Content hides
  one (the keyboard left its control, its text emptied) it asks the Stage to hide it as a press
  does (`World::hide_tooltip`, stage DS-41; it was the element hidden until then), and nothing
  comes back. Keyboard navigation is Content's
  call (TT2): a control reached by Tab shows its tooltip (`World::focus_tracked`,
  `focus_by_keyboard`), a press-focus does not, and the tooltip leaves with the keyboard (TT11).
  Every toolbar control carries its name as an anchored tooltip (CC12, `look::tip`,
  `look::tip_label` for the toggles whose names follow their state: one computation for the
  caption and the tooltip).
- **EL-24 — The shortcut editor is the edit panel's Shortcuts page** (deviation from SK10's dialog):
  the page holds the search, the commands and the footer; the draft is the editor's view state
  (`05ac` §7). A captured key reaches it with its modifiers (`Workspace::capture_key`; the Stage's
  `CaptureKeys`; on the real path `shortcuts::capture_key`, EL-38). **The commands are a virtual
  list** (`05ac` §7, done 26 November): only the rows in view exist (76 px each). While the panel
  is at least 680 px tall (`edit::SHORTCUTS_FIXED_H`, read with `World::item_size`) the page is
  fixed and the list fills it, so no scroll view nests in another; on a shorter panel the page
  scrolls like the others around a list four rows tall. Each row holds the command its position
  shows (a signal set when the row is bound to another position and when the list changes: one
  computation hands every bound row its command, and only a row whose command changed computes)
  and binds its title, combination, names and note in one computation. The search's text per
  command is made again only when the table or the draft changes; a key is a pass of `contains`.
  A row no longer keeps per-command state across a search (the keyed rows did); focus on a row
  follows the row, not the command.
- **EL-25 — The command table comes from the Program** (gap): the product's 121 commands, scopes and
  defaults (PARITY.md, SK) are data the Stage's key routing and the editor share; the editor takes
  them as `Model::command_table`, and `keys` holds the rules for binding them.
- **EL-26 — The tutorial's card is rows over the Program's lesson** (TU): the lesson engine,
  progress and the practice workspace stay with the Program; the cut-out is the Stage's
  (`World::highlight`, EL-40).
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
- **EL-34 — The default elements' body in edit mode is `hit_flags::EDIT_BODY`** (stage DS-38,
  Content's `Handlers::edit_body`, `look::edit_body`; the coordinator's placement, 25 November).
  It is the first region of the toolbar's box, the corner mark's box, the edit panel's 420 px frame
  and the palette's 520 px column, beneath their controls: in edit mode a press there selects and
  moves the element and its edges resize it; outside edit mode it passes the pointer through, so
  the toolbar's gaps show and reach the canvas. **Reading:** a surface that is opaque and shown
  outside edit mode keeps a solid region above that body (`look::block_input`): the palette's
  suggestions panel, so a press on its status line never reaches what it hides; the deletion
  dialog's and the tutorial's cards and the popups (menus, the picker, the schedule editor) stay
  solid in both modes, each its own body in edit mode. The corner mark's box is all button (CC3),
  so in edit mode it moves with a right drag or Mod + drag (EM23).
- **EL-35 — Help shows through info marks only while the tooltip setting is on** (TT4–TT8, OP7,
  `World::tooltip_setting`). `look::help(w, row, text)` appends to the control's row a 16 × 16
  mark, a button named "Info: {text}" whose tooltip (not anchored: 10 s) is the help, and whose
  press does nothing to the control; with the setting off nothing is built and the layout does not
  change, and turning it off takes the marks away. One computation per helped control, which runs
  once at build and never again while the setting stays as it is. The palette's field carries its
  help (OP7). **Deviation:** text buttons get no mark repeating their visible label (TT4's "text
  buttons repeat their label"), and status lines wrap and show their whole message, so neither
  needs one.
- **EL-36 — The selection comes from the Stage; deleting it is the Stage's shared request**
  (`ShellEvent::Selection`, `World::stage_command`, stage DS-35; `05al` §2: the selection is read
  only by the edit panel). `Model::selection` (the order it was made) replaces `Model::selected`;
  the General tab names up to six selected items (the Program's `placed` names, else the items'
  titles), then "and N more", offers "Delete selection" and, with one item, its own actions
  (EM47). "Delete selection" and the palette's `/selection/delete` run
  `command::DELETE_SELECTION`: the Stage gathers what can still be selected (CF3) and answers
  `DeleteRequest`, and the dialog asks (CF1–CF5). The palette lists the Stage's own commands after
  its four and before the Program's table, once. The store's "Remove {item}" asks the same dialog
  about that item (CF2), not about the selection.
- **EL-37 — A tutorial step's target is a control's role and accessible name, found on what is
  shown** (TU13–TU15, TU22–TU24; gap: `05ac` §8 says only "the item it points at", and the
  product's native control identity is not on the new core). `Lesson::target` names the role and
  the name; `Workspace::track_target`, a turn-end hook (`World::on_turn_end`), counts the live
  controls of Live elements that answer to them, stopping at the second. Found once: the card says
  so (TU22) and the cut-out is asked for over it. Missing or doubled: TU23 or TU24, and no
  cut-out. With no target the hook costs one test per turn; with one, a pass over the rows'
  semantics per turn in which something ran, never at rest. The Program sets the target only
  while the step waits for the user; otherwise the card shows the Program's status line.

- **EL-38 — Delete in edit mode is the panel's key** (gap: the Stage's `Delete` binding acts only
  while no element has the keyboard, stage DS-35, and in edit mode the panel holds it, EM9). The
  panel's root has one key handler (`Handlers::key_mods`; a root with keys only publishes no region
  of its own, Content's C-94), which gets the keys its controls leave and every key while none of
  them has the keyboard (after Escape gave it up); a text field keeps its keys. `Delete` or the
  keypad's, with no modifier but the locks, runs `command::DELETE_SELECTION` (a key repeat runs
  nothing more), so the Stage gathers the selection and the dialog asks, as on the canvas. While
  the shortcut editor captures, every key is the candidate (`keys::chord_of`: the keysym's name,
  shifted symbols as their US-layout key, the configured Mod key written as Mod): the combination
  button being captured takes keys first (`shortcuts::capture_key`, before Content's defaults, so
  Enter validates and Tab and Space are candidates), and the root catches what another control
  leaves. The Stage gives the capturing panel every key (`CaptureKeys`); nothing carried them to
  the editor on the real path before.
- **EL-39 — The interface's file picker is an ordinary element made per request** (`05u` #40;
  stage DS-42, Content C-93). Content's `World::pick_file` calls the opener the components install
  (`World::set_file_picker` → `Workspace::open_picker`), which declares a picker element over the
  output (`Fill(Output)`, the screen behind dimmed, a card of at most 720 × 560 px), builds it with
  the keyboard on its list and starts the first listing; Content then opens the Stage's session,
  which raises it to `layer::PICKER` above everything but the call UI. **Deviation** from the
  defaults of EL-02 (the deletion dialog is seeded): a picker belongs to one request, on the
  requester's output, so nothing of it is saved; a closed picker's id serves the next one (as
  EL-29). The card says who asks and for what (`picker::heading`, "Code editor wants to read and
  write a file", and what the grant reaches), offers the Program's places in rows of three, the
  folder shown with the way up and the hidden files' switch, the entries, the name of what would
  be chosen (the row a name field takes once the Backend can grant a new file, create-only), the
  status line, Cancel and the confirm. **Reading (agreed with main):** the confirm reads "Open" to
  read and "Save" to read and write; both choose an existing file, or in Folder scope the folder
  chosen in the list, else the folder shown; Folder scope lists folders only. The confirm and the
  entries carry `Handlers::pick` (`hit_flags::PICK` while the session is open), so a click on the
  confirm, a double click on an entry or Return on the list is the gesture the Stage honours; the
  picker hands over the path at once with the key Content gave the components' opener
  (`World::set_file_picker` returns it, `file_picked_with` sends only with the current key and
  only for an open session, C-102) and closes (`file_picker_closed`); Cancel or
  Escape closes without a choice and Content tells the requester `CANCELLED`. The Program's
  `picker::Folders` (`Env::folders`) lists a folder on a Content worker (`World::job`); the
  entries are sorted there (folders first, natural order ignoring case) and shown in a virtual
  list, so a folder of 20,000 entries builds the rows in view only; moving the choice restyles two
  rows; keys: arrows, Home, End, Page Up and Down, Return, Backspace or Alt+Up, typed letters
  (type-ahead, 1 s), Escape. The folder each requester last chose in is kept for the session (by
  its name). The picker opens no popup and shows no tooltip: those layers lie under it.
  On the real Stage (`null_stage.rs`): a requester's press opens the picker, the keys choose,
  Return confirms, and the Program receives one gesture with the path.
  An assistive technology's click on the confirm counts as a gesture too (stage DS-47, Content
  C-102). Each row binds its texts, name,
  position and choice in one computation; type-ahead allocates nothing and does not look again for
  a prefix that matched nothing.
- **EL-41 — The toolbar keeps what fits in its width; the rest opens from "More controls"** (the
  owner's reachability on narrow outputs; `05ac` §9). The controls after the Edit toggle have
  fixed widths (`toolbar::CONTROLS`), so how many fit is arithmetic (`toolbar::fitting`) over the
  width the Stage gives the toolbar (`World::item_size`, a tracked read): a memo, so the row is
  rebuilt only when that number changes. Those that do not fit go behind a "More controls" button
  ("…"), which opens them in a popup above it, one per row; the Edit toggle always shows.
  The Stage keeps a pinned box inside the usable rectangle (stage DS-46, 89f71adf), so on a narrow
  output the toolbar hears the narrower width; `null_stage.rs` checks it on a 400 px output.
- **EL-40 — The tutorial's cut-out follows the target's laid-out region** (stage DS-41,
  `World::highlight`; TU13–TU15). `Workspace::track_target` sends the target's region
  (`World::region_of`) when it changes — a new target, a control that moved inside its element (a
  turn late at most) — and `None` when the target is missing or doubled. A control found in the
  turn it was built has no layout until that turn ends: the hook asks for one more turn (a posted
  no-op, once per control) and sends it then. A target first found is brought into view in the
  panels that scroll around it (`World::scroll_into_view`, 6 px of room, once per control: TU14).

- **EL-42 — A long menu is a virtual list with a highlight** (DD; the controls' "long menus"). Past
  `dropdown::LONG_MENU` (64) choices the menu's rows exist only in view; the keyboard stays on the
  list and moves a highlight (Up, Down, Home, End, Page Up and Page Down; Return or Space chooses;
  Escape closes and gives the keyboard back to the toggle), the menu opens scrolled to the chosen
  entry, a move restyles two rows, and each row binds its text, name and position in one
  computation. **Deviation** from the short menu's model (each choice a focusable button, EL-06):
  a pooled row cannot hold the keyboard, so the list does; the rows stay buttons named by their
  text for a press and for the test protocol. Up and Down stop at the ends instead of wrapping.

- **EL-43 — Assisted's gate is sent from the target's tracking** (TU26–TU28; Content's C-105,
  stage DS-52; made by Content under main's one-off, round 6). `Workspace::track_target`, which
  already finds the step's target at the end of every turn in which something ran, sends
  `World::gate`: while the lesson is in Assisted, on the practice workspace (`Lesson::practice`),
  not closed, and its target is found exactly once, the list is the target (its element and
  control), every declared tutorial card (whole) and `Lesson::samples` (whole); otherwise `None`.
  Content sends the Stage a list only when it changes, so a new status line or an unchanged
  target costs nothing. **What only navigates** carries `World::set_navigates`: the toolbar's Edit
  toggle, Recenter, Zoom out, Zoom in, the percentage (Reset zoom) and "More controls"; the edit
  panel's tabs and its "Close edit mode". "Bring Sands here" moves Sands, so it does not navigate;
  Tiling changes the arrangement, so neither does it.
- **EL-44 — A lesson starts from the interface** (TU1, TU11; queue item 3, agreed with the
  Program). `TutorialOp::Start { page: Arc<str>, mode: Mode }`; the Program resolves the page (an
  authored start, a lesson's subject, a step) and discards a running lesson first (TU2). The pages
  come from `Model::lesson_pages: Vec<LessonPage { page, title }>` (the Program's handbook order).
  **Where it starts:** the card's "Start another page" pane (TU11: its name, the warning, then one
  button per page in a virtual list of at most 120 px, so 40 pages build about ten rows), keeping
  the running lesson's mode; and the palette's practice rows, `palette::PRACTICE`
  (`/help/practice/<page>`, "Practice: {title}", after the desktop commands), which start in Free
  (the card switches the mode, TU25). **Gap filled (no handbook reader in the new core):** the
  palette stands in for TU1's page buttons. **Transition:** Enter on a practice path pushes
  `Start` only for a page in `lesson_pages`, else it falls through to the Program's interim
  `RunCommand` rows of the same paths, which the suggestions skip once `lesson_pages` is set.
- **EL-45 — Four fingers up close Overview** (stage DS-56). `on_command(CLOSE_OVERVIEW)` closes
  the Overview it names, else every one open (`Workspace::close_overview`); Overview remembers
  whether it is open (`OverviewState::is_open`), so a close while closed sends nothing (no
  `Dismiss` that would move the keyboard).
- **EL-46 — Programs not responding** (main's request; shape agreed with the Compositor and the
  Program). `Model::not_responding: Signal<Vec<WindowId>>`, the sorted Stage window ids the glue's
  `WindowList::connect_not_responding` gives, set by the Program through its poster. Closing such a
  window (`World::close_windows`) ends its program (the Compositor's W-09). **What shows it**
  (built): the panel's selection and the deletion dialog name such a window "{title} (not
  responding)" (`Model::window_label`), and the dialog adds `confirm::ENDED`; a notice element
  (`responding.rs`) is made while a window to show is not responding and goes when none is left
  — **an element made on demand, as the file picker is (EL-39), not a saved default:** a new
  default kind would need the Program's saved-kind table and a seeding of every existing
  workspace, and the notice only lives while a program hangs. It is pinned at the top centre of
  the usable rectangle in the tutorial's layer, one line per window ("“{title}” is not
  responding."), "Wait" (named "Wait for {title}": the window leaves the notice until it answers,
  which ends the wait, and stops again) and "End program" ("End {title}": `World::close_windows`).
  A closed notice's id serves the next one (the Stage never recycles a placement's row).
  **Not yet:** the notice anchored to the window itself (needs a Stage request for an element
  placed against a window).
- **EL-47 — The picker takes a typed location** (EL-39's rest; Content under main's one-off).
  A "Location" field under the folder bar: Enter lists what was typed on the worker like any
  folder; a path that does not list is taken as a file: the folder above it is listed and the
  file chosen, if it is there, else the path's own error shows (Content never looks at the file
  system: only the Program's `Folders` lists). `~` stands for the first place (home); a relative
  path starts at the folder shown; Escape in the field cancels, as on every picker control.
  **Not yet:** the folders last chosen kept across restarts — `LastFolders` lives in memory, so
  keeping it needs the Program's storage (proposal: `Model::last_folders` set at start and an
  `Op::FolderChosen { requester, folder }` it saves). Test `picker`
  `a_typed_location_shows_its_folder_or_chooses_its_file`.

- **EL-48 — Flat and 3D from the interface** (main's request from the Program; the shape agreed
  with it; Content under main's one-off, round 7). `Op::SetSpatial { workspace: u8, spatial: bool
  }` and `Model::spatial: Signal<FxHashMap<u8, bool>>`, which the Program sets from every path
  that changes a workspace's mode (absent: flat); the toolbar's `Control::View` after Recenter
  (60 px) and a toggle on the General page after Tiling. **Reading:** the toolbar's caption names
  what a press shows, as a map's 2D/3D button does — "3D" while flat, "Flat" while in 3D — and its
  accessible name and tooltip say it whole (`toolbar::VIEW_3D` "Show in 3D", `VIEW_FLAT` "Show
  flat"), one computation keeping the three; the General page's entry shows the mode as its other
  toggles show theirs (`edit::VIEW_FLAT` "View: Flat", `VIEW_3D` "View: 3D"). Both follow the
  model, never the press: nothing changes until the Program sets `spatial` again. Both navigate
  (TU26): turning the view changes how the workspace is seen, not what it holds (`05g` §10). The
  General entry turns the Stage workspace its panel belongs to (`edit::panel` takes it, as the
  toolbar's builder does). On a 400 px output View is the first control behind "More controls".
  The Program carries the op out (it saves `Cameras::dim`, calls `set_workspace_spatial`, installs
  the World on a workspace's first turn to 3D) and adds the commands `view.spatial`, `view.flat`.
  Test `edit_panel` `cc_the_view_turns_the_workspace_flat_or_3d_from_the_toolbar_and_the_general_page`.
- **EL-49 — The picker's last folders are kept across restarts** (EL-47's "not yet"; the shape
  agreed with the Program). `Model::last_folders: Signal<FxHashMap<Arc<str>, PathBuf>>`, the
  folder each requester (by `PickerAsk::name`) last chose in, which the Program sets at start
  from `<data>/picker-folders.json` (at most 32 requesters, most recent first, read off the
  Content thread, written atomically on a worker), and `Op::FolderChosen { requester, folder }`.
  **Reading:** the picker updates the signal itself when a choice is confirmed in another folder
  — nothing there can be refused, and this session's next picker opens there with no round trip —
  and pushes the op for the Program to keep; the same folder again changes nothing and asks
  nothing; a cancel keeps nothing. What is kept is the chosen file's folder in File scope and the
  folder shown in Folder scope (EL-39). A kept folder that no longer lists falls back to the first
  place with no error (the first listing tries it, then the first place, then `/`). The picker's
  own in-memory map (`picker::LastFolders`) is gone: the components keep no copy. Test `picker`
  `fp_the_folder_last_chosen_opens_the_next_picker_across_a_restart`.
- **EL-50 — A refused command's reason is a notice that goes by itself** (main's request, from the
  3D camera's controller, stage DW-18: a blocked start of flight arrives as `CommandRefused {
  CAMERA_*, "No clear flight position. …" }` and edit mode opens with it). `refused.rs`: an
  ordinary element made on demand (as EL-46's notice and EL-39's picker are: no saved default),
  pinned at the bottom centre of the usable rectangle, 8 px above the toolbar's row
  (`refused::PIN`), in the tutorial's layer, its card as tall as the reason's lines; the reason in
  a label that is an assertive live region (the user's command did nothing) and "Dismiss". It goes
  10 s after the newest refusal — as long as a tooltip that is not anchored (TT12) — on Content's
  timer (C-109), or at Dismiss; a new reason replaces the one shown and the same one restarts the
  time; while the keyboard is inside it, it waits another round. **Reading:** every refused
  command makes it except the group commands, which keep their line on the edit panel's General
  page where they are pressed (EL-36, DS-50; they have no bindings), so a future refusal shows
  with no change here. **Gap filled:** an element pinned to the screen shows on the output that
  shows its workspace, and the elements Content makes on demand were declared in workspace 0 (so
  EL-46's notice could not be seen while another workspace was shown): the components hear
  `ShellEvent::WorkspaceShown` into `Model::shown` (output → workspace), and both notices are made
  in the workspace the first output shows (`Model::notice_workspace`), 0 until the Stage says; a
  closed notice's id serves the next one only in the same workspace. Test `dialogs`
  `rn_a_refused_command_says_why_in_a_notice_that_goes_by_itself`.

- **EL-51 — Overview's live previews: two elements drawn as one** (EL-27's rest; stage DS-76,
  DS-77; Content under main's one-off, round 8). The Stage draws a preview just above the element
  that asks for it, so Overview is two ordinary elements laid out from one skeleton
  (`overview::skeleton`): **the backdrop** (made on demand at the first open, declared in
  Overview's workspace, `Fill(Output)`, the top of `layer::PANEL` with Overview raised over it at
  each open; shown and hidden with Overview; removed with it) holds the surface, each card's
  canvas (`overview::CANVAS`) and the previews (`World::preview(card box, row id, stage)`), and
  takes no input; **Overview itself** (the saved element) holds the heading, Back, the help line,
  the titles and the item buttons, transparent over the previews with their borders and focus
  ring above them. **Reading (deviation from DS-77's wording, not its contract):** DS-77 put the
  titles in the lower element and only the item buttons above; here every control is in the upper
  one, so the keyboard (OV19's arrows), the modal, `Tab` and the accessibility tree stay in one
  element — nothing a control draws lies under a preview either way. The backdrop's text is
  drawn with no ink (C-113) so its column takes the same room; its list follows Overview's
  (`World::follow_scroll`) and Overview's takes the wheel (`World::share_scroll`): one offset,
  Content's, both lists moved in the same transaction (C-113); the arrows bring the focused
  control into view and the backdrop follows. **The buttons follow the Stage's mapping:** the
  Stage fits a workspace's whole content into a preview with 5 % a side, centred, zoom at most 3
  (DS-76), so `overview::fit` places each button from its item's world box over the card's
  laid-out width (`item_size` less the padding, at most 960) — from `Model::overview_spaces`
  (`OverviewSpace { workspace, stage, content, boxes }`), which the Program sets with
  `overview_items` when Overview opens (agreed; queued first in the Program's next round:
  `content` is the Stage's own union of shown rows, the boxes' union standing in). Without it a
  workspace shows no preview and its buttons are placed from `overview_items`' fractions as
  before. Over a live preview a button draws no name (the preview shows the item): the name is
  its tooltip and accessible name (OV15). **Not handled:** a hover highlight (Content hears no
  hover; the tooltip and the cursor say it); the backdrop appears in the accessibility tree as an
  empty group; a user who restyles Overview's placement leaves the backdrop filling the output.
  Tests: `overlays` `ov_live_previews_lie_under_the_buttons_and_both_lists_scroll_as_one`;
  measured with `tests/overview_gpu.rs` (ignored) and `examples/measure.rs`.
- **EL-52 — A notice of a program not responding sits on its window** (EL-46's rest; stage DS-74;
  queue item 2). One notice element per hung window (`responding.rs`), declared on the shown
  workspace and pinned to its window with `World::pin_to_window(item, window, [0.5, 0], [0, -h/2])`
  — its centre on the window's top edge, following the window and the canvas, hidden with it —
  shown before it is pinned, so a window already unmapped hides it at once. Each says
  "“{title}” is not responding." (a title past 40 characters cut with an ellipsis, so the card
  stays one line and `h` = 76 holds), "Wait" (that window's notice goes until it answers) and
  "End program". When the window unmaps the Stage hides the notice and Content hears
  `ShellEvent::PopupDismissed`: the notice goes and its id serves the next one in the same
  workspace. Test `dialogs` `nr_a_program_not_responding_is_said_on_its_window_and_can_be_ended`
  (the rig places a window-pinned element at its window's top edge).

- **EL-53 — Overview's hover highlight, its backdrop out of the accessibility tree, and its edge
  scrolling's entry** (round 9, Content under main's one-off; Content's C-119, C-120). The item
  buttons take a tint and the accent's border while the pointer is over them, the cards' titles a
  tint (`look::hover_visual`, on Content's `World::on_hover`: the Stage says only when the pointer
  enters and leaves). The backdrop is marked presentational (`World::set_presentational`), so the
  tree has no empty "Overview backdrop" group: Overview, above it, says it all. A drag's pointer
  near the top or bottom of the list scrolls both lists by themselves
  (`Workspace::overview_edge`, `overview::EDGE_SPEED`), once the Stage's drag between previews
  (OV26–OV32) calls it. Test `ov_the_pointer_over_a_button_highlights_it_and_the_backdrop_stays_out_of_the_tree`,
  `ov_a_drag_near_the_lists_edge_scrolls_both_lists_by_themselves`.

- **EL-54 — The picker names a new file** (EL-39's rest; Content's C-121, the create-only grant
  main approved). A picker asked with `FileMode::Create` says "… wants to create a file", shows a
  "Name" field under the location, and its "Save" (or Return in the field) hands over the folder
  shown and the typed name as one path, for which the Program mints a create-only grant: the file
  is made by the requester's first save. A name that is no name of its own (empty, `.` or `..`, a
  `/` or a NUL, longer than 255 bytes: `picker::new_name`) or one already in the folder's listing
  is refused with its reason in the status line, and nothing is handed over. Test
  `fp_a_new_file_is_named_in_the_folder_shown_and_handed_over_as_one_path`.

- **EL-55 — A compact group's tabs are an element made per group, in the band the Stage keeps**
  (round 4; stage DS-87, Content's 4bfdd1b9; parity CG). `tabs.rs`: the components hear each group
  (`ShellEvent::TileGroup`), declare one canvas element for it in the group's workspace and ask
  for the band in the same transaction (`World::tab_strip`, 36 px: the product's header), so the
  strip never shows anywhere else; the Stage gives it the tile's width, scrolls it with the strip
  and hides it when the group ends (`PopupDismissed`), and its id serves the next strip, in
  whatever workspace (the Stage places a declared id anew). **An element made on demand, not a
  saved default** (as EL-46's notice and EL-39's picker): a strip belongs to one group, which the
  Stage names only while it lasts, so nothing of it can be saved.
  - **What a tab is.** `Role::Tab` in a `Role::TabList`, its caption "{n} · {name}" cut at 16
    characters (CG3), its accessible name and its tooltip the member's whole name, `selected` on
    the shown member's, its place said as "n of N". A member is named by the Program's name for it
    (`Model::placed`), else its element's title; a window by its title (`Model::placed_name`). One
    computation per tab keeps the three texts in step with the title.
  - **A press asks; the Stage answers.** A tab runs `World::activate(member)`; nothing changes here
    until the Stage tells the group again. **Reading:** a press on the bar beside the tabs asks for
    the shown member, so the keyboard goes back to it as a press on a window's title would (the
    bar is opaque over the band, so it must take the press, and an element with the keyboard and
    nothing focused types nowhere).
  - **What does not fit opens from "More tabs"** (deviation from CG5's sideways scrolling: Content
    scrolls on one axis, and a control must be reachable on a narrow tile). `tabs::fitting`: every
    tab shows while each keeps 72 px (they share the width up to 164 px each); else as many as
    leave room for the "…" button, one at least. `tabs::window`: the tabs in view keep their place
    while the shown member's is among them, and move by as little as shows it otherwise. The
    button lists the members not in view in a popup under it.
  - **The keyboard** (changed, X3): Left and Right move between the tabs in view, Home and End to
    the ends, without wrapping (as EL-42); Tab reaches them; Return and Space press.
  - **Edit mode** (agreed with shell): the strip is selectable by the rubber band and removable
    like any element; a press on it always goes to its content, so it is never moved or resized
    by a drag. **Reading:** a strip the user removed stays gone while its group lasts — the group's
    signals outlive the strip's rows, so later changes cost nothing and build nothing — and the
    next group has one. A setting for "no tab strips" is not built.
  - **Cost.** Nothing at rest. Another member shown: a memo for the shown member, a memo for the
    tabs in view, one effect that restyles two tabs (3 computations at most, asserted); the tabs
    are built again only when the members or the tabs in view change.
  - **Not built:** the "+" button and the chooser (CG7, CG11–CG18; shell takes
    `ShellRequest::JoinTile { members, into }` for them), the properties section (CG19–CG22).
  Tests: `arrangement` `cg_*` (three), `tabs::tests`, `null_stage`
  `a_compact_groups_tabs_sit_in_the_band_above_its_tile_and_a_real_press_shows_a_member`.

- **EL-56 — The switcher's list is a view of the Stage's session and never has the keyboard**
  (round 4; stage DS-89; parity RS). `switcher.rs`: on `ShellEvent::Switcher(Opened)` an element
  over the output (made the first time, shown again afterwards; `layer::MENU`) shows a card in
  the middle — "Recent windows", the help line, the entries, the line that says the chosen one;
  `Moved` moves the choice; `Closed` hides it. **Deviation** from the product's modal chooser
  (RS1): the Stage takes every key while a session lasts, so the list is not modal, takes no key
  and holds nothing behind it; around its card it lets presses through. The chosen entry is
  announced by a polite live region ("{i} of {n} · {name} · {place}"), since the keyboard does
  not move to its row.
  - **The entries are a virtual list** (RS5 changed): rows of 48 px, only those in view exist; a
    row binds its texts, name, place and whether it is chosen in one computation; another entry
    chosen restyles two rows and brings the chosen one into view (`World::list_scroll_to`). The
    list is as tall as its rows, in whole rows inside 70 % of the output (`switcher::list_height`).
  - **Where an entry is** (RS6): `Model::place_text` — the workspace's name from
    `Model::workspace_names` (Stage workspace → name, **the Program's to set** with `workspaces`),
    and "Monitor {n}" when several outputs show workspaces (`Model::shown`). Empty until the
    Program names workspaces.
  - **A press on a row** runs `World::activate(target)`: the Stage ends the session and shows the
    entry. `Opened` while open replaces the entries (shell sends it again when an entry leaves).
  - **Where it is made:** the workspace the first output shows, as the notices (EL-50). Shell adds
    `output` to `Opened` (agreed): then the output with the pointer.
  - **Cost.** Nothing at rest, nothing between sessions (hidden, its rows kept for Content's
    grace). Another entry chosen: 2 computations at most (asserted).
  Tests: `arrangement` `rs_*` (two), `switcher::tests`, `null_stage`
  `the_switchers_list_shows_over_the_output_and_a_real_press_on_a_row_switches`.

- **EL-57 — The edit panel hosts pages and sections other component crates build** (round 4; the
  Program's P-74 pattern, `crates/component-hosts`). The panel depends on no component crate: a hosted part
  is a key in `lince-component-hosts` that the Program installs with `World::set_ext` and the panel
  looks up when it builds the page. **`InformationPage(Rc<ForPage>)`** (Records' IF; approved by
  main): `(world, page)` builds the Information tab's rows under the page's heading; without it
  the page shows its heading only. A page is built each time its tab is chosen (EL-11), so what a
  hosted page keeps lives outside its rows, as every component's view state does. Test: `edit_panel`
  `em_the_information_tab_hosts_the_page_another_component_builds`.
  - **Two parts of the General page, the same way** (approved by main, 28 November):
    `ForCanvas = dyn Fn(&mut World, NodeIdx, u8)` — `(world, parent, workspace)`, a part built for
    the canvas of the panel's Stage workspace. **`InspectionToggles(Rc<ForCanvas>)`** builds the
    five toggles (Records' IN1) in the page's row and, installed, takes the place of the panel's
    own five, which push `Op::Set(Setting::Inspect)` and stay as the fallback: what the toggles
    choose is Inspection's view state, per canvas and never saved (IN2), not a setting of the
    Program's. **`InfluenceReport(Rc<ForCanvas>)`** builds the report's text and controls (IR6–IR27)
    under the panel's heading "Rules affecting a Sand" and its note (IR1), which stay the panel's;
    without it the section says the report's line for no subject (`edit::NO_SUBJECT`).
    **Reading:** neither key carries the selection — the subject (IR3) and the inspected element
    (IN6, IN35) come from the Stage's selection, which every component hears with `World::on_shell`, so
    a hosted part asks the panel for nothing but its place. The report narrowed to one Area (IR2)
    gets its own key with the Areas page. Test: `edit_panel`
    `em_the_general_page_hosts_inspections_toggles_and_the_influence_report`.

- **EL-58 — A popup's Escape reaches a control made after the popup opened when the keyboard comes
  to it** (round 4; `lince-controls` `popup::escape_closes`; main's queue). Records' round made
  Escape close a popup from rows built later through the item's root, which hears the keys a
  focused control leaves — but a text field does not leave Escape (it gives the keyboard up), so a
  field made later kept its own. **Now** one effect per `escape_closes` follows the focus
  (`World::focus_tracked`): a focusable control under the popup's root that takes the keyboard and
  does not carry the popup's handler yet is given it then, before its own keys. A control takes
  keys only while focused, and Content runs what a change of focus made before it handles the
  next input event (its C-129), so the handler is there for the first key. A control is given it
  once: the handler made for it is remembered and compared by identity, since a row index serves
  another control after its rows went. **Left:** a key handled in the same batch as the Stage's
  own move of the keyboard into the item (`UiEvent::FocusEnter`, Tab from another element) with
  nothing run in between goes to the field's own Escape; the next Escape closes the popup. An
  item-level key hook in Content (keys seen before the focused control) would close that too.
  **Cost:** one computation per change of focus while such a popup is open. Test: `controls`
  `popup_escape_closes_from_a_text_field_made_after_the_popup`.

- **EL-59 — The selected item's components are ordinary elements around one subject** (gap: `05ac` gives
  the edit panel the selection, and nothing beside it). The action bar is a popup against the
  subject's root (`World::popup`): the Stage keeps it above or below the element while the element
  moves, which is the nearest thing it has to "beside the selection" (EM27). The Stage closes every
  popup at a press outside them: the bar goes back in the same turn while its subject stands. For
  a program window it is pinned to the window's top edge. Its buttons are short words (the
  product's are icons; the new core writes names), each with its full name as accessible name and
  tooltip.
- **EL-60 — Item controls is hidden, not removed, between selections**, so the Stage keeps where
  the user dragged it and the components keep its page and its minimised state until Lince closes
  (EM86). Minimised it keeps its width and shows its title only (changed: the product shrinks it to
  180 × 56). Its card is its body: in edit mode a press on the title moves it, as any element.
  A press there selects the panel itself; the subject then stays what it was.
- **EL-61 — A chooser joins tiles with one request** (`World::join_tile`), in the order listed; the
  Stage skips what is no tile of that workspace, so eligibility here is only "in no compact group
  and not one of the components' own elements" (the components do not know what is tiled or floating).
- **EL-62 — Record properties are attached by uid and shown by the Program** (`ItemRecords`): the
  components keep no Record data. One subscription of Content's own range serves the page.
- **EL-63 — A Sand's settings are built by the Sands crate and hosted here** (`SandSettings`): a
  components crate never depends on another. They apply as typed, with no rebuild of the rows.
- **EL-64 — A mouse button for a binding is chosen, not caught** (SK42–SK44; gap: Content's press
  carries no button, and the Stage takes a bound pointer chord before Content sees it). The
  capture line of a mouse command offers the five buttons and the modifiers; a press on a
  button's name with Ctrl, Alt or Super held takes the held modifiers. It works with the keyboard
  and a screen reader, which the product's capture did not. Catching the real press needs the
  Stage to hand a pointer chord to the capturing element (shell's).
- **EL-65 — The Shortcuts page has three views** (the commands, the window layout, the
  interaction reference) under the file's status, instead of one long panel and two dialogs: the
  command list keeps a fixed page of its own (EL-24), and only the chosen view's rows exist.
- **EL-66 — A review is a part of its editor, not a dialog over it** (SK81–SK90): shown above the
  list while open, the draft still in view, no keyboard taken, nothing to close by itself when
  the workspace changes (SK89 has no case). One review for the bindings and the window layout.
- **EL-67 — The interface file is followed by two sleeping threads** (SK78–SK80): inotify on the
  folder wakes a reader that waits for the burst to end and reads once; nothing polls, so the
  polling and timed-out-read statuses of the product have no case (one reader: a second read
  never starts). The file is accepted whole or not at all, the layout included.
- **EL-68 — The Layout panel sets what an item takes today: its size** (deviation: the product's
  panel edits a container's rules). Fixed or Fit contents is shown per axis as the element
  decides it; the rest is listed as not available until a Sand lays out the items inside it.

## What remains

Parked by the owner's decision of 28 November (the frontend's performance refactor first); the
order is the hand-offs' (`HANDOFF.md` here and in `crates/controls/`):

1. The "+" of a tab strip and its chooser (CG7, CG11–CG18; EL-55): `World::join_tile` and the
   Stage's `JoinTile` exist. The properties section (CG19–CG22) with the Item controls inspector.
2. The providers of the edit panel's hosted parts (EL-57): Records' Information page, Inspection's
   toggles, the influence report; the report narrowed to one Area with the Areas page.
3. The Program's integration: the remaining `Op`s, the lesson's `target`, the `placed` names
   (EL-14, EL-25, EL-37).
4. Overview: slots beside an item (OV27), file hover and four-finger gestures (the Stage's), the
   settings section (OV43–OV48) (EL-51, EL-53).
5. The shortcut editor: the review against the file (SK81–SK90), the window-layout dialog
   (SK91–SK100), the file's status (SK80), mouse-button capture (SK42–SK44), the interaction
   reference (SK9) (EL-24).
6. The edit panel: the scene document, the text page, the canvas colours, the Item controls
   inspector, the item action bar, the Area drawing tools (the Stage's), the Customization, Park
   and Areas pages (their own elements), EL-11 (needs a hidden subtree in Content) and EL-16.
7. The controls: the parity check against the product's five modules, the channel tracks'
   gradients (CP4: the Stage does not draw `PrimKind::Gradient` yet), the 05am mandatory Protein
   case, the one case EL-58 leaves.
8. A setting for "no tab strips" (EL-55).
