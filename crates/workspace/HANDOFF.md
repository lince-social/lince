# Hand-off: `lince-workspace`

Components that act on the workspace, as ordinary elements on the content core (`05u` #38): the edit
panel, the toolbar and its corner mark, the Operation palette, the deletion confirmation, tooltips,
the shortcut editor, the tutorial's card, Overview and the interface's file picker (`05u` #40). Owned by the Elements workstream (guard name
`elements`). Parity lists: `PARITY.md`; decisions: `DECISIONS.md` (EL-01…EL-58, also for
`lince-controls`). **Round 4 ended early on 28 November by the owner's decision** (the work now is
the frontend's performance refactor; new elements and parity work are parked): everything is
committed, and what waits is listed, in its order, under "Remaining, in order" at the end.

## Round 4 (2026-11-28, Elements active again)

**Built this round** (decisions EL-55–EL-58; parity lists CG and RS added to `PARITY.md`):

- **The tabs of a compact group** (`tabs.rs`, EL-55; stage DS-87, Content's 4bfdd1b9): an element
  made per group on `ShellEvent::TileGroup`, declared in the group's workspace and given the band
  in the same transaction (`World::tab_strip`, `tabs::HEIGHT` = 36 px). One `Role::Tab` per
  member ("{n} · {name}", the shown one `selected`); a press runs `World::activate(member)`, and so
  does a press on the bar beside the tabs, for the shown member. What does not fit the tile's
  width opens from "More tabs" (`tabs::fitting`, `tabs::window`: the shown member's tab always in
  view). A strip the user removes stays gone while its group lasts. `Workspace::tabs_state()`
  (`strip_of`, `state_of`, `strips`, `count`).
- **The switcher's list** (`switcher.rs`, EL-56; stage DS-89): on `ShellEvent::Switcher(Opened)` an
  element over the output (made once, hidden between sessions) shows a card with the entries in a
  virtual list, the chosen one marked, kept in view and said by a polite live line; a press on a
  row runs `World::activate`. It never takes the keyboard: the Stage holds the session's keys. It
  is made in the workspace of the output the session names (`Opened { output }`).
  `Workspace::switcher_state()` (`item`, `is_open`, `entry`, `count`, `selected`).
- **Parts of the edit panel other component crates build** (EL-57; `crates/component-hosts`): the Information
  tab's page, Inspection's toggles and the influence report on the General page. See "Hosted
  parts" below for the keys and the install lines.
- **A popup's Escape reaches text fields made after it opened** (`lince-controls`
  `popup::escape_closes`, EL-58): a control made later is given the popup's Escape when the
  keyboard comes to it.
- **A dropdown's menu closes when the keyboard leaves the dropdown** (`lince-controls`, DD11).
- `Model::placed_name` (what an element or a window is called in a tab or a row),
  `Model::place_text` and `Model::workspace_names` (Stage workspace → its name; the Program sets
  it since fa224f42; the switcher's rows say where an entry is with it).

**Agreed with shell this round** (its f88cf659): `SwitcherEvent::Opened` is sent again when an
entry leaves an open session and carries `output`; a tab strip is selectable by the rubber band
and never moved by a drag; `ShellRequest::JoinTile { members: Vec<Placed>, into: Placed }` for the
product's "+" chooser, with Content's `World::join_tile(members, into)` (dacb9f33). **The chooser
itself is not built** (CG7, CG11–CG18; parked): both calls it needs exist.

**Reviewed, of what others changed while Elements was paused:** the Program's notice action
(`refused::say`, `NoticeAction`; d83d76d1): kept as it is. Records' `popup::escape_closes` for rows
built later (12c82bfd): kept, and extended to text fields (EL-58). Main's earlier queue — Delete in
edit mode through `World::stage_command(DELETE_SELECTION)` unless a field has the keyboard (EL-38),
the toolbar's "More controls" on narrow outputs (EL-41), the tutorial's cut-out and gate (EL-40,
EL-43) — was built in rounds 3 and 6; their tests pass (`edit_panel`
`em_delete_in_edit_mode_deletes_the_selection_unless_a_field_has_the_keyboard`,
`cc_on_a_narrow_output_the_toolbar_keeps_what_fits_and_opens_the_rest_from_more`, `null_stage`
`on_a_narrow_output_the_toolbar_opens_what_does_not_fit_from_more_controls`, `overlays`
`tu_a_steps_target_is_found_once_highlighted_and_released_when_missing_or_doubled`,
`tu_assisted_gates_everything_but_the_target_the_card_and_the_samples`).

### Hosted parts: the keys, and the install lines for Records' next round

The edit panel depends on no component crate. A part another crate builds is a key in
`crates/component-hosts/src/lib.rs` that the Program installs with `World::set_ext` and the panel looks
up when it builds the page (EL-57). All three are in the tree; none is installed yet.

| Key | Shape | Where the panel calls it | Without it |
| --- | --- | --- | --- |
| `InformationPage(Rc<ForPage>)` | `(world, page)` | `edit.rs` `build_page`, `Tab::Information`, under the page's heading | the heading only |
| `InspectionToggles(Rc<ForCanvas>)` | `(world, row, workspace)` | `edit.rs` `general`, the row after the view entry (EM45, IN1) | the panel's five toggles, which push `Op::Set(Setting::Inspect(kind, on))` |
| `InfluenceReport(Rc<ForCanvas>)` | `(world, section, workspace)` | `edit.rs` `general`, under "Rules affecting a Sand" and its note (EM48, IR1) | "Select a Sand to inspect its evaluated rules." |

`workspace` is the Stage workspace the panel belongs to. The Program installs them where it
installs the Record components (`crates/interface/src/records.rs`), once the provider exists:

```rust
w.set_ext(Rc::new(lince_component_hosts::InformationPage(Rc::new(move |w: &mut World, page| records.information_page(w, page)))));
w.set_ext(Rc::new(lince_component_hosts::InspectionToggles(Rc::new(move |w: &mut World, row, workspace| records.inspection_toggles(w, row, workspace)))));
w.set_ext(Rc::new(lince_component_hosts::InfluenceReport(Rc::new(move |w: &mut World, section, workspace| records.influence_report(w, section, workspace)))));
```

(`records.…` stands for whatever the provider's functions are called.) What a provider must know:

- A page is built each time its tab is chosen and its rows go when another is (EL-11): keep what
  the part holds — queries, toggles, what the user typed — outside its rows (`PerItem`, or a scope
  of the provider's own), as every component's view state.
- Neither key carries the selection. The report's subject (IR3) and the inspected element (IN6,
  IN35) come from the Stage's selection, which any component hears itself: `World::on_shell` with
  `ShellEvent::Selection { items, windows }` and `ShellEvent::Mode { edit }`.
- The report narrowed to one Area (IR2) gets a key of its own when the Areas page exists.
- Tests: `edit_panel` `em_the_information_tab_hosts_the_page_another_component_builds`,
  `em_the_general_page_hosts_inspections_toggles_and_the_influence_report` (each installed and not
  installed).

### Round 4: what is tested, what is not measured

- **Tested** (28 November 10:26–10:28, on the tree of 3b322be3, `--profile fast`, each executable
  through the run guard): `lince-workspace` 73 on the stage double (`arrangement` 5, `costs`
  1, `dialogs` 7, `edit_panel` 16, `overlays` 11, `palette` 6, `picker` 11, `shortcuts` 2, unit
  14) and 8 on the real Stage's null host; `lince-controls` 22 and 1. `overview_gpu` is a
  measurement and stays ignored. HEAD's own tree was checked from a clean snapshot at 23ef2a3a.
- **Not measured:** the new events have no figures under the lock — the owner's directive of 28
  November stopped testing and measuring before the run. `examples/measure.rs` has them ready
  ("a compact group forms", "another member shown", "a member joins or leaves", "a member out of
  view shown", the switcher's list opened, shown again, stepped next to and far from the choice
  over 300 entries, closed): build the example and run `scripts/measure.sh <out-dir>` as "Build,
  test, measure" says. What is asserted meanwhile, in computations: another member shown ≤ 3,
  another entry chosen ≤ 2, a retitled member ≤ 2 (`arrangement.rs`); a menu opened ≤ 2 and a
  choice made ≤ 4 with DD11 (`controls/tests/costs.rs`).
- **Untested since the last run:** nothing in code; the hand-offs' text only.

## Made by the Program under main's one-off, round 12 (2026-11-27, Elements paused)

- **The notice says the Program's messages too, and one may offer an action** (`refused.rs`; the
  Program's P-79). `refused::say(w, state, model, text, Option<NoticeAction>)` uses the same
  element as a refused command's reason: same place, same ten seconds, same Dismiss.
  - A message is a polite live region named `NOTICE` ("Notice"); a refusal stays assertive under
    `TITLE`. The card's and the text's accessible names follow the newest message.
  - `NoticeAction { label, run }` is one button before Dismiss. Pressing it runs `run` and closes
    the notice. A message without an action offers none, whatever the one before offered.
  - A new message replaces the one shown, so the Program says several lines as one text
    (`crates/interface/src/notice.rs` keeps the lines still on screen above the new ones).
  - `show` is unchanged for its callers, and the element's stored title is still `TITLE`.
  - Test: `rn_a_message_of_the_programs_offers_its_action_and_is_named_a_notice` (`dialogs.rs`).

## Made by Stage · shell under main's one-off, round 10 (2026-11-27, Elements and Content paused)

- **Overview's drag between previews** (OV24–OV32; stage DS-81, Content's `World::preview_drag`):
  each item button can be dragged onto another card's preview. Past 5 px the Stage takes the drag,
  carrying the item, with the floating card made on demand (`overview::DRAG_CARD`: 220 px wide at
  most 80 % of Overview, surface colour, 2 px accent border, menu layer, never hit, out of the
  accessibility tree) that the Stage keeps 12 px below and right of the pointer inside Overview.
  Over a card its preview gets the 3 px accent outline (`TARGET_BORDER`) and the card reads "Move
  {item} to {workspace} · Escape cancels" (`DRAG_ANYWHERE` elsewhere); the pointer's height in the
  list drives edge scrolling (`overview::edge`, C-120). The end clears the outline and stops the
  scrolling; a moved item's button takes the keyboard once the Program's refresh shows it in its
  new card (OV29). `Escape` cancels the drag only (the Stage takes it); a refusal is the Program's
  `CommandRefused` under `command::PREVIEW_MOVE` (the refused-command notice shows it). Not built:
  slots beside an item (OV27: the Stage has no tiled workspaces). Test `overlays`
  `ov_an_item_dragged_onto_another_cards_preview_moves_there_and_keeps_the_keyboard`; the rig
  records `ShellRequest::PreviewDrag` (`Rig::preview_drags`).

## Made by Content under main's one-off, round 9 (2026-11-26, Elements paused)

- **Overview's hover highlight** (EL-53; Content's C-119 on the Stage's new `HOVER` regions, main's
  one-off): an item button takes `look::HOVER_TINT` and the accent's border while the pointer is
  over it, a card's title the tint; the Stage tells Content only when the pointer enters and
  leaves.
- **The backdrop out of the accessibility tree** (EL-53): marked presentational at its
  declaration (`World::set_presentational`); Content also names items made after a client
  attached in the tree's root now (C-119), so Overview itself is reachable when opened later.
- **Edge scrolling's entry** (EL-53, OV33–OV34; Content's C-120): `Workspace::overview_edge(w,
  item, y)` with a drag's pointer height in the list's viewport scrolls both lists by themselves
  near an edge (`overview::EDGE_SPEED`, 100 % of a viewport a second). Driven by the drag between
  previews since round 10 (stage DS-81, above).
- Tests `overlays` `ov_the_pointer_over_a_button_highlights_it_and_the_backdrop_stays_out_of_the_tree`,
  `ov_a_drag_near_the_lists_edge_scrolls_both_lists_by_themselves`.
- **The picker names a new file** (EL-54, on Content's C-121 create-only grant, 01e55ad3): asked
  with `FileMode::Create`, it shows a "Name" field; Save hands over the folder shown and the name
  as one path (`picker::{NAME, NAME_NEEDED, NAME_TAKEN, new_name}`, `PickerState::name_field`); a
  bad or taken name is refused with its reason. Test
  `fp_a_new_file_is_named_in_the_folder_shown_and_handed_over_as_one_path`.

## Made by Content under main's one-off, round 8 (2026-11-26, Elements paused)

- **Overview's live previews** (EL-51; stage DS-76, DS-77; Content's C-113): Overview is two
  ordinary elements laid out from one skeleton. The backdrop (made on demand at the first open in
  Overview's workspace, `Fill(Output)`, top of `layer::PANEL` with Overview raised over it, shown
  and hidden with it, removed by `Workspace::close`) draws the surface, each card's canvas and
  asks the Stage for each workspace's preview (`World::preview`); Overview draws every control
  (heading, Back, help, titles, item buttons transparent over the previews, their borders and
  focus ring above them). Its list takes the wheel for both (`World::share_scroll`), the
  backdrop's follows (`World::follow_scroll`): one offset, Content's, both moved in one
  transaction; the arrows bring the focused control into view. The buttons sit where the Stage
  draws the items (`overview::fit`: content centred, 5 % margin a side, zoom ≤ 3, over the card's
  laid-out width) from `Model::overview_spaces` (`OverviewSpace { workspace, stage, content,
  boxes }`), which the Program sets with `overview_items` when Overview opens — **since 849ece69
  (its P-62), so lince-interface shows the previews**; a workspace without one shows none and places
  its buttons from `overview_items`' fractions. `Workspace::overview_backdrop`.
- **The not-responding notice on its window** (EL-52; stage DS-74): one notice per hung window,
  pinned with `World::pin_to_window(item, window, [0.5, 0], [0, -38])` (its centre on the window's
  top edge), shown before pinned; goes at `PopupDismissed` (the window unmapped), at Wait, or when
  the program answers. `Workspace::responding_state`, `RespondingState::{notice_of, count}`.
- The rig plays `Fill` of an element made on demand, `Layer`, `Preview` (`Rig::previews`) and
  `PinToWindow` (`Rig::window_pins`, placed at its window's top edge).

Round 8 figures — Overview's live previews (the measuring lock 20:47:28–20:48:21, quiet by
`wait-quiet.sh`, load 3.6–4.2, package 77–93 °C, CPU powersave, GPU busy 7–9 % (the owner's
desktop); binaries built from a clean snapshot of 0ab22dce, fast profile
(`target/next-content/bins/{overview_gpu,ws-measure}-0ab22dce` with their `.tree`); three runs
each; raw output and ambient in `target/next-content/measure/overview-20261126-2045/`; script
`scripts/measure-overview.sh`):

| What | Figure (three runs) |
| --- | --- |
| GPU (`tests/overview_gpu.rs`): the real Stage on a headless 1920 × 1080 output at 60 Hz, Content's real loop, under the hang watcher; Overview opened over 5 workspaces of 100 cards (the Stage's labelled boxes), 500 item buttons, 5 previews | 3 frames per run, 0 late; Stage compose CPU p50 1.37–1.51 ms (max 2.30–2.64); GPU p50 1.00–1.81 ms (max 1.02–1.91); Content 2 turns, the build 0.89–1.01 ms |
| Overview open, at rest for 0.5 s | 0 frames, 0 Content turns |
| The list scrolled, one wheel step a frame, 45 down and 45 up | 90 of 90 frames on time in every run (never late); Stage compose CPU p50 0.14–0.18 ms (p95 0.27–0.35, max 0.50–0.58); GPU p50 0.84–1.39 ms (p95 3.7–4.2, max 4.2–4.6); Content per wheel turn p50 12 µs (p95 26–34, max 33–69), 1.2 ms for all 90 |
| Closing | 1–2 frames, 0 late; Content 0.04–0.07 ms |
| Stage double (`examples/measure.rs`): open Overview, 5 workspaces, 500 items, previews, both elements built | median 415.7 µs (runs 413.0–634.5), 5 computations |
| one wheel step over the list (both lists' offset) | median 4.3 µs (4.3–6.7), 0 computations |
| open Overview, 2 workspaces, 12 items, built (round 3: 25.8 µs, one element) | median 34.7 µs (30.3–51.9) |

The GPU path ran first on lavapipe with validation and GPU-assisted validation (0 errors beyond
naga's expected 10684; `target/next-content/measure/overview-lvp-*.log`).

## Made by Content under main's one-off, round 7 (2026-11-26, Elements paused)

- **Flat and 3D from the interface** (EL-48; the shape agreed with the Program):
  `Op::SetSpatial { workspace: u8, spatial: bool }`, `Model::spatial` (`FxHashMap<u8, bool>`, by
  Stage workspace, absent: flat; `Model::is_spatial`), the toolbar's View control after Recenter
  ("3D" / "Flat", named "Show in 3D" / "Show flat") and the General page's "View: Flat" /
  "View: 3D", both pushing the op for the workspace they belong to, both `navigates`, both
  following the model only. `edit::panel` takes the panel's Stage workspace. Test
  `cc_the_view_turns_the_workspace_flat_or_3d_from_the_toolbar_and_the_general_page`.
- **The picker's last folders across restarts** (EL-49; agreed with the Program, which keeps them
  in `<data>/picker-folders.json`): `Model::last_folders` (requester name → folder), set by the
  Program at start; a choice confirmed in another folder updates it at once and pushes
  `Op::FolderChosen { requester, folder }`; the same folder again pushes nothing. `PickerState::new`
  takes the model in place of the removed `picker::LastFolders`. Test
  `fp_the_folder_last_chosen_opens_the_next_picker_across_a_restart`.
- **A refused command's reason** (EL-50; main's request for the 3D camera's blocked flight, stage
  DW-18): `refused.rs`, a notice made on demand at the bottom centre above the toolbar's row,
  saying the reason (an assertive live region) with "Dismiss"; it goes 10 s after the newest
  refusal on Content's new timer (C-109), not while the keyboard is in it; the group commands
  keep their panel line. Both notices (this and EL-46's) are now made in the workspace the first
  output shows (`Model::shown` from `ShellEvent::WorkspaceShown`, `Model::notice_workspace`);
  EL-46's was always in workspace 0. `Workspace::refused_state`; the rig notes `declares` and
  `pin_requests`. Test `rn_a_refused_command_says_why_in_a_notice_that_goes_by_itself`.
- **The two flaky idle checks found** (`null_stage.rs`: `the_default_elements…` and
  `done_editing…`, one extra frame "over the toggle"). Instrumented and rerun 20 times beside
  load, one test thread: 6 failures in 80 test runs (load 2.8–8.1), every one the same: a Content
  transaction about 2.09 s after the run started, then one frame, with Content's
  `items_released: 1` only in the failing runs. **Cause:** the test's Stage placed the toolbar and
  the panel visibly on the canvas, and Content's `apply` hid them in its first turn; when the
  Stage's first demand came first, Content built the panel (declared immediate), the rule then
  hid it, and Content released its rows 2 s later (its release grace) — inside the "over the
  toggle" window. Not render's DR-65 settle frame (no zoom in these tests). **Test fixed:** the
  setup places the toolbar and the panel hidden before the first frame, as the Program does
  (`elements::place`); then 0 failures in 40 runs (load 4.3–6.1). **Work at rest found, the
  Stage's:** a transaction for a hidden row still damages its output — `apply_chunk_patch` calls
  `damage_row` (shared `src/stage/mod.rs`), which damages every view of the row's workspace
  without looking at `HIDDEN` — so each built element that hides costs one frame over its area
  2 s later, when Content lets its rows go: the edit panel every time edit mode ends (most of the
  usable rectangle), Overview and the file picker (the whole output), the palette, the dialog,
  popups. (`set_hidden` sets the flag before it damages, so the skip belongs in the chunk-patch
  path, not in `damage_row`.) Told to main; **render fixed it** (7962e84e, DR-68), and the test
  `a_hidden_panel_whose_rows_are_released_composes_nothing`, which reproduced it 3 of 3, runs
  un-ignored. The idle checks also wait until the element Content owes is drawn from its rows
  (`drawn`: the Stage's `HitProbe`), since the Stage alone cannot tell that Content, starved by
  load, has yet to answer a demand (one such late build was seen at load 12–15).

## Made by Content under main's one-off, round 6 (2026-11-26, Elements paused)

- **Assisted's gate** (EL-43; Content's C-105, stage DS-52): `track_target` sends `World::gate`
  while the lesson is in Assisted on the practice workspace, not closed, and its target is found
  once — the target's element and control, every tutorial card, `Lesson::samples` — and `None`
  otherwise (TU28); Content tells the Stage only when the list changes. Marked `navigates`: the
  toolbar's Edit toggle, Recenter, Zoom out, Zoom in, Reset zoom and More controls; the edit
  panel's tabs and Close edit mode. Test `tu_assisted_gates_everything_but_the_target_the_card_and_the_samples`.
- **A lesson started from the interface** (EL-44): `TutorialOp::Start { page, mode }`,
  `Model::lesson_pages` (`tutorial::LessonPage { page, title }`); the card's "Start another page"
  pane (TU11, a virtual list of at most 120 px, the running lesson's mode) and the palette's
  practice rows (`palette::PRACTICE` = "/help/practice/<page>", Free). Until the Program sets
  `lesson_pages`, Enter falls through to its interim `RunCommand` rows. Tests
  `tu_another_page_starts_from_the_card_in_the_lessons_mode`, `op_practice_rows_start_a_lesson_in_free`.
- **Four fingers up close Overview** (EL-45, stage DS-56): `on_command(CLOSE_OVERVIEW)`,
  `Workspace::close_overview`, `OverviewState::is_open`. Test `ov_four_fingers_up_close_overview`.
- **Programs not responding** (EL-46; the Compositor's W-09): `Model::not_responding` (sorted
  Stage window ids, set by the Program from `WindowList::connect_not_responding`),
  `Model::is_not_responding`, `window_label` ("{title} (not responding)" in the panel's selection
  and the deletion dialog, which adds `confirm::ENDED`), and the notice element
  (`responding.rs`): made on demand while a window to show is not responding (no saved default,
  so no Program change), pinned at the top centre, one line per window with "Wait" and "End
  program" (`World::close_windows`). Test `nr_a_program_not_responding_is_said_where_its_windows_are_and_can_be_ended`.
- **The picker's typed location** (EL-47): a "Location" field; a folder is listed, a file is
  chosen in its folder, `~` is home, a relative path starts at the folder shown
  (`picker::go_typed`, `picker::LOCATION`). Test `a_typed_location_shows_its_folder_or_chooses_its_file`.
- **Clippy clean** (`--all-targets --no-deps`): `edit::Asker`; controls' slider range check; a
  test alias in `null_stage.rs`.

## Made by Content under main's one-off (2026-11-26, Elements paused)

- **Program windows in the selection** (stage DS-48, Content C-103): `Model::windows`
  (`Signal<Vec<(WindowId, Arc<str>)>>`, id and title; the Program fills it from the glue's window
  list on map, unmap and title change) and `Model::selection_windows` (from
  `ShellEvent::Selection`); `Model::window_title`. The edit panel lists the selected windows by
  title after the items (the count includes them; windows alone are a selection). The deletion
  dialog asks "Delete N canvas item(s) and close M window(s)?" (or "Close M window(s)?"), names
  the windows on a line of their own ("Windows to close: …. A program may ask to save first."),
  and its Delete sends the items to the Program (`Op::DeleteItems`) and the windows to
  `World::close_windows`; with "Canvas items: do not ask", at once. New calls beside the old
  ones (unchanged): `Workspace::ask_delete_all`, `request_delete_all`, `confirm::request_all`,
  `confirm::question`, `confirm::windows_line`; `ConfirmState::pending` holds items and windows.
  The rig's `select_with` and `closed_windows`; test
  `em_the_panel_lists_selected_windows_and_the_dialog_closes_them`.
- **Groups** (shell 9d8f578d, DS-50): the selection section has Group, Ungroup and "Detach from
  group" (`edit::{GROUP, UNGROUP, DETACH}`), each running the Stage's command through
  `World::stage_command`; the Stage checks the rules, and a refusal (`ShellEvent::CommandRefused`,
  forwarded by Content) shows as the "Group refused" line (`Model::refused`) until the selection
  changes. Test `em_group_buttons_run_the_stages_commands_and_say_why_one_was_refused`.

## State (2026-11-26, round 3)

| Component | Module | Parity | Status |
| --- | --- | --- | --- |
| Edit panel | `edit.rs` | EM | Delete in edit mode runs the Stage's `DELETE_SELECTION` (its root's keys, EL-38); frame, tabs, General (with the selection: named, "Delete selection", one item's actions), Workspaces, Sand store, Shortcuts (the editor), Park and Licenses pages; default geometry = the owner's requirement (`edit_panel_usable_bounds`); its frame is its body in edit mode (EDIT_BODY) |
| Toolbar, corner mark | `toolbar.rs` | CC, EM1 | Edit toggle, Tiling, Recenter, Bring here, zoom −/%/+, each with an anchored tooltip of its name (CC12); what does not fit its width opens from "More controls" (EL-41); pinned at the bottom-left, revealed by the corner mark; their boxes are their bodies in edit mode only (EDIT_BODY, DS-38) |
| Palette | `palette.rs` | OP | catalogue subscription, `@`/`/` suggestions, the Stage's `/selection/delete`, Enter, completion, receipts; its field's help behind the tooltip setting (OP7) |
| Deletion dialog | `confirm.rs` | CF | modal, dimmed, Cancel first, Escape, settings honoured; asked by the Stage's `DELETE_SELECTION` (the Delete key, the panel's button, the palette) and by the store's Remove |
| Tooltip | `tooltip.rs` | TT | the Stage tells, the element shows (`World::show_tooltip`, sized to its paragraph), the Stage places and hides; Content hides with `World::hide_tooltip`; keyboard navigation shows tooltips (TT2) |
| Shortcut editor | `shortcuts.rs`, `keys.rs` | SK | draft, capture (real keys reach it: `keys::chord_of`), rules, conflicts, Mod, search, affected filter, save; the commands a virtual list on a fixed page (EL-24) |
| Tutorial card | `tutorial.rs` | TU | card over the Program's lesson; the step's target found once by role and name on what is shown (TU13–TU15), its status line (TU22–TU24); the Stage's cut-out (`World::highlight`) over its laid-out region only then, followed when it moves, on the practice workspace only; the target scrolled into view (TU14, EL-40) |
| Overview | `overview.rs` | OV | frame, cards, item buttons, keyboard; previews wait for the Stage's views |
| Tab strip | `tabs.rs` | CG | one element per compact group in the band the Stage keeps (`World::tab_strip`): a tab per member, the shown one selected, a press asks `World::activate`; what does not fit opens from "More tabs" (EL-55, round 4) |
| Switcher's list | `switcher.rs` | RS | a card over the output while the Stage's session is open: a virtual list of the entries, the chosen one marked and kept in view; never has the keyboard (EL-56, round 4) |
| File picker | `picker.rs` | `05u` #40 | made per request by the opener Content calls (`World::pick_file`); who asks and for what; places, folder, up, hidden files; a virtual list listed and sorted on a worker through the Program's `Folders`; "Open"/"Save" and the entries carry `Handlers::pick`; `file_picked` then `file_picker_closed`; Cancel/Escape cancel (EL-39) |

Everything goes through Content's committed methods: edit mode, visibility, modality and key
capture are asked with `World::set_edit_mode`, `set_visible`, `modal`, `dismiss`, `capture_keys`;
tooltips with `show_tooltip`; deleting the selection with `stage_command`; an element's body in
edit mode with `Handlers::edit_body`; value drags with `Handlers::value`;
the toolbar's camera actions with `World::camera(toolbar, op)` (the canvas under the screen it is
pinned to); `Mode`, `DeleteRequest`, `Tooltip`, `Selection` and `CanvasZoom` (the percentage, per
Stage workspace) arrive through `on_shell`, the palette's and Overview's commands through `on_command`.
Every declared element is built as soon as it is shown (`World::set_immediate`). The workspace's
state the Program owns (workspaces, trash, settings, selection, store catalogue, licences, command
table, bindings, lesson, Overview's items) is `model::Model`; what the user does leaves as
`model::Op`.

Default elements: `Workspace::defaults()` lists each element a new workspace starts with, its title,
layer, visibility (`Show::{Always, EditMode, OnRequest, RevealedBy(kind, ms)}`) and placement:
`Placement::Pin { pin: ScreenPin, size }` (the toolbar and its 22 × 22 corner mark at the
bottom-left, `BOTTOM_LEFT`), `Placement::Fill(CoverRect)` (the edit panel and the palette in the
usable rectangle, the dialog, Overview and the tutorial over the output) or `Placement::Popup`
(the tooltip). The Program seeds them into the scene as ordinary placements the user can remove,
move and restyle; `Workspace::apply` applies one with Content's element requests (applied, not
saved: EL-30).

### Measured

Content time per event on the stage double (`examples/measure.rs`, fast profile, 60 samples per
event; Content's handlers, turns and deferred units only), and the computations each event re-ran.
Measured 2026-11-26 04:15 under the lock (`take-lock.sh`), **quiet** (wait-quiet passed; load 4.6,
package 57 °C, governor powersave), with a binary built from 7a70dde2 (`tree.txt` beside the runs).
Raw runs, ambient conditions and the summary:
`.agents/reports/interface-architecture/measurements/2026-11-26-elements-b/`; the same events at
03:20, before the shortcut editor's virtual list and the picker's one-computation rows, are in
`2026-11-26-elements/`; the earlier rounds' in `2026-11-25-elements/` (under load) and
`2026-11-24-elements/`.

| Event | median of 3 runs | spread of the runs' medians | computations | 25 Nov, under load |
| --- | --- | --- | --- | --- |
| enter edit mode (panel + General built) | 133.2 µs | 109.0–148.4 µs | 36 | 259.1 µs |
| enter edit mode again (rows kept 2 s) | 9.7 µs | 9.3–10.3 µs | 4 | 21.7 µs |
| leave edit mode | 8.0 µs | 7.7–8.1 µs | 4 | 17.5 µs |
| switch the panel's tab | 41.3 µs | 37.6–43.7 µs | 16 | 80.6 µs |
| the selection changes (panel open, 1 or 2 items) | 36.7 µs | 34.2–39.9 µs | 1 | 81.8 µs |
| one key in the shortcut search (100 commands) | 128.1 µs | 119.2–139.6 µs | 36 | 333.8 µs |
| ask to delete two items (dialog built) | 10.5 µs | 10.3–11.2 µs | 2 | 21.5 µs |
| ask again (rows kept 2 s) | 5.7 µs | 5.4–5.8 µs | 1 | 11.3 µs |
| cancel the deletion | 6.0 µs | 5.9–6.2 µs | 1 | 11.8 µs |
| show a tooltip (the Stage's hover) | 1.2 µs | 1.1–1.2 µs | 0 | 2.2 µs |
| show a tooltip | 0.7 µs | 0.6–0.7 µs | 0 | 1.4 µs |
| hide a tooltip | 0.5 µs | 0.4–0.5 µs | 0 | 1.0 µs |
| open Overview (2 workspaces, 12 items, built) | 25.8 µs | 25.6–28.6 µs | 3 | 56.4 µs |
| open Overview again (rows kept 2 s) | 0.5 µs | 0.5–0.5 µs | 0 | 1.0 µs |
| close Overview (Escape) | 0.6 µs | 0.6–0.6 µs | 0 | 1.2 µs |
| the tutorial's card shows its next page | 26.4 µs | 26.3–26.6 µs | 1 | 55.9 µs |
| open a dropdown's menu (12 choices) | 35.1 µs | 34.7–35.3 µs | 0 | 74.9 µs |
| choose in an open menu | 39.2 µs | 35.7–39.5 µs | 2 | 90.7 µs |
| one slider step (key) | 9.6 µs | 9.4–9.8 µs | 3 | 23.3 µs |
| one step of the Stage's slider drag | 9.1 µs | 9.1–9.6 µs | 3 | 22.9 µs |
| a hex colour typed (picker closed) | 12.6 µs | 11.7–13.1 µs | 3 | 27.9 µs |
| open the colour picker (square, strip painted) | 34.0 µs | 32.1–34.6 µs | 19 | 75.3 µs |
| one step of the Stage's drag in the picker's square | 29.1 µs | 28.4–29.5 µs | 12 | 65.2 µs |
| close the colour picker | 1.9 µs | 1.8–1.9 µs | 0 | 4.0 µs |
| one answer typed into a question form | 9.1 µs | 8.5–9.4 µs | 0 | 20.6 µs |
| open the schedule editor | 38.0 µs | 35.3–39.0 µs | 2 | 82.3 µs |
| one key in the palette (1,000 Records) | 46.1 µs | 42.9–47.2 µs | 16 | 101.0 µs |
| open the palette | 3.3 µs | 3.2–3.6 µs | 1 | 7.8 µs |
| open the file picker (20 entries, listed) | 168.5 µs | 163.7–180.8 µs | 34 | new |
| one step of the picker's choice (20,000 entries) | 17.5 µs | 16.5–18.0 µs | 3 | new |
| a type-ahead letter in the picker (20,000) | 193.0 µs | 182.0–210.4 µs | 36 | new |
| a type-ahead miss in the picker (20,000) | 67.5 µs | 67.2–70.7 µs | 0 | new |
| show a folder of 20,000 entries (listed inline) | 2232.9 µs | 2223.7–2286.0 µs | 39 | new |

Every event stays far inside a frame. New this round: the file picker opens in 169 µs (its card,
the first listing of 20 entries and their rows, 34 computations), and one step of its choice over
20,000 entries costs 18 µs (two rows restyled); a type-ahead jump to a distant entry rebinds the
rows in view (193 µs; the computations fell from 135 to 36 with one per row, the time is the rows'
text and layout); a type-ahead miss is one pass over 20,000 names with nothing allocated (68 µs),
and later letters of the same miss cost nothing; showing a folder of 20,000 entries costs about
2.2 ms here because its listing and sorting run inline under the double (on a Content worker in the
program). A search key in the shortcut editor costs what it did with keyed rows (128 µs against
131 µs at 100 commands), but opening the Shortcuts page now builds the rows in view only, and past
a viewport the search no longer grows with the commands (`tests/costs.rs`). A tab switch costs
7 µs more (the page's scroll view is made per tab now). No frames while idle: both crates'
`null_stage.rs` assert that the real Stage composes nothing at rest at every step.

## API

```rust
let ws = Workspace::install(&mut c.w, Env { zones, catalogue_sub, folders });   // folders: Option<Arc<dyn picker::Folders>>
// install registers the file picker's opener with Content (World::set_file_picker)
ws.open_picker(w, &PickerAsk { requester, name, mode, scope }) -> Option<ItemId>   // what Content's pick_file calls
ws.picker_state(&w, picker) -> Option<Rc<picker::PickerState>>   // an open picker's state (tests, measuring)
// the picker hands over a choice with the key install kept: World::file_picked_with(&key, picker, paths)
for d in Workspace::defaults() { /* seed d.kind, d.title, d.placement, d.layer, d.show as a scene placement */ }
ws.declare(&mut c.w, item, kind, title, workspace);   // Kind::{Toolbar, CornerMark, EditPanel, Palette, DeleteDialog,
                                           //   Tooltip, Tutorial, Overview { monitor }}
ws.apply(&mut c.w, item, &default)         // pin / fill / layer / visibility / reveal, not saved
let m = ws.model();  m.workspaces / settings / … are signals the Program sets;  m.take_ops() -> Vec<Op>
ws.open_palette(w, item); ws.open_overview(w, item); ws.request_delete(w, dialog, items)
ws.tooltip(w, tooltip_item, Some((node, text, anchored)) | None)   // as the Stage's hover; None hides
ws.tooltip_shown(w, tooltip_item) -> Option<NodeIdx>
ws.ask_delete(w, items)                    // the deletion dialog asks (CF1, CF2)
ws.track_target(w)                         // the tutorial step's target, at each turn's end (installed)
m.selection                                // the Stage's selection (ShellEvent::Selection), in order
ws.capture_key(w, keys::Chord)             // keys the Stage captured for the editor
ws.highlight(w, Some(node) | None)         // the tutorial's cut-out (World::highlight over region_of)
ws.set_edit_mode(w, on); ws.edit_mode(&w)  // what ShellEvent::Mode carries (install listens for it)
```

## For the Program: integration

The spec agreed through main on 26 November (item 4 of the Elements queue). Every type exists in
`lince_workspace::model` (`ws.model()`); nothing here changes the components. **The rule:** the
components keep no copies. The Program sets each signal from its source and sets it again after it
applies an `Op` (`w.set` drops equal values, so re-setting is free); a change the Program refuses is
simply not re-set, and the panel keeps showing the old value.

**A. Signals the Program sets**

| Signal | Source | When |
| --- | --- | --- |
| `workspaces: Vec<WorkspaceRow>` | `elements::workspace_rows` | start (done), and after every workspace op |
| `trash: Vec<TrashRow { id, name, days_left }>` | trashed workspaces in the scene | start, after Trash/Restore, once a day |
| `settings: Settings` | see C | start, and after every `Op::Set` or Reload |
| `store: Vec<StoreKind>` | `store::catalogue()` | done |
| `placed: Vec<PlacedItem { item, name, size, has_text }>` | the open workspace's placements; names "{kind} {n}" (the edit panel's selection list and the store's "In this workspace" read them) | start, and after add/remove |
| `licences: Vec<Licence { name, author, text }>` | a static list generated at build | start |
| `command_table: Vec<CommandDef { id, name, scope, default, mouse }>` | the Program's command table (the product's 121 commands, EL-25) | start |
| `commands: Vec<CommandRow { path, label, binding, scope, unavailable }>` | that table plus `bindings` | start, after SaveBindings |
| `bindings: Bindings { mod_key, set }` | `interface.lingua` | start, after SaveBindings |
| `lesson: Option<Lesson>` | the lesson engine; `practice` (the practice workspace is shown: the cut-out and gating apply only then, TU15/TU28) and `samples` (TU26); `target` only while the step waits | per step |
| `overview_items: Vec<(workspace u32, OverviewItem { item, name, rect, focused })>` | the Stage's placements per workspace; `rect` in the workspace's preview space | when Overview opens |
| `windows: Vec<(WindowId, Arc<str>)>` (to be added with Content's `windows`, item 0 of "Remaining") | the programs' windows and their titles | when a window maps, unmaps or retitles |
| `spatial: FxHashMap<u8, bool>` (EL-48) | each Stage workspace's mode (absent: flat) | start, after `Op::SetSpatial`, after `view.spatial` / `view.flat`, a workspace loaded spatial |
| `last_folders: FxHashMap<Arc<str>, PathBuf>` (EL-49) | `<data>/picker-folders.json` | start (the picker updates it itself after a choice) |

Fed by the Stage through the components' own listeners (nothing to do): `selection`, `zooms`, `edit`,
`shown` (EL-50).

**B. Ops the Program carries out** (`model.take_ops()` in its turn-end hook; `DeleteItems`,
`RemoveItem` and `AddItem` are done)

- `Set(Setting)`: see C.
- `ReloadWorkspaceSettings`: read the workspace settings file again; an error goes to
  `settings.settings_error`.
- `CreateWorkspace`: a scene `AddWorkspace` named "Workspace {n}", seeded with the defaults
  (`elements::seed`), shown.
- `RenameWorkspace { id, name }`: the scene's name (at most 80 characters, already checked).
- `SwitchWorkspace(id)`: the output shows it. `OpenWorkspace { workspace, item }` (Overview): the
  same, then focus `item`.
- `TrashWorkspace(id)`: marked trashed in the scene (a setting holding the time), not deleted; it
  leaves `workspaces` and joins `trash`; the active workspace moves to another.
  `RestoreWorkspace(id)` unmarks it. Workspaces trashed longer than `retention_days` are purged at
  start.
- `EditText(item)`, `EditComponent(item)`, `SurfaceEffect(item)`: open those editors when they
  exist; ignored until then.
- `RunCommand(path)`: run the command as its binding would (the palette and the Stage share the
  paths, "/launch/terminal").
- `SaveBindings(b)`: write `interface.lingua` atomically, hand the Stage its bindings
  (`Stage::set_binding` per chord), set `bindings` and `commands` again; on failure keep the old
  ones and report it.
- `Tutorial(op)`: to the lesson engine (Next, Skip, Perform, Retry, Continue, Close, Keep, Discard,
  Mode).
- `SetSpatial { workspace, spatial }` (EL-48): turn that Stage workspace to 3D or flat — save
  `Cameras::dim`, `set_workspace_spatial`, install the World on its first turn to 3D — then set
  `spatial` again.
- `FolderChosen { requester, folder }` (EL-49): keep it in `<data>/picker-folders.json` (at most 32
  requesters, most recent first, written atomically on a worker); `last_folders` is already set.

**C. What each `Setting` means**

- `AlwaysControls(b)`: the toolbar placement's visibility in the scene, Always if `b`, else Reveal
  by the corner mark (`SetPlacement … Visibility`), undoable like any element change (`05u` #38).
- `Physics(b)`: the workspace's Dynamics on or off (a scene setting).
- `Tiling(b)`: the workspace's tiling (a scene setting; the Stage's arrangement).
- `Inspect(kind, b)`: the Stage's inspection overlays; may stay unapplied, but `settings.inspect`
  follows.
- `ShaderEffects`, `ReducedMotion`, `ShadowRadius`, `BlurRadius`, `FadeMs`: appearance, for the
  Stage; stored now.
- `ConfirmItems`, `ConfirmRecords`: the backend's deletion confirmation; `saving_deletion` while
  writing, `deletion_error` on failure (the dialog already honours `confirm_items`).
- `RetentionDays(d)`: the trash's retention.

**D. Also**

- `Env { folders: Some(Arc::new(folders::LocalFolders)), ..Env::default() }` at install: the file
  picker's listing (EL-39). `Workspace::install` already registers the picker's opener with
  Content, so `World::pick_file` works once `folders` is given.

**Answered by the Program (26 November):** `lince_scene` has no trash, so a trashed workspace is
marked with the setting `workspace.trashed` (Int, Unix ms): it keeps its placements, leaves the list,
comes back when the mark is cleared, and is purged after the retention; `days_left` follows from the
mark. The command table lives in `crates/interface/src/commands.rs`, which generates the `CommandDef`s
from the product's table and gives the Stage the same bindings, so the editor and the Stage cannot
disagree.

## Build, test, measure

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-elements CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh elements test --profile fast \
  -p lince-workspace -p lince-controls --no-run
# then each binary it lists, inside the dev shell (the real-Stage tests need its libraries):
nix develop .#interface -c .agents/reports/interface-architecture/tools/run-guarded.sh elements <binary>
```

One profile per target directory (07 §3, the disk rule): round 3 builds tests and the measuring
example in the `fast` profile only (`target/next-elements` about 0.8 GB). Building with `--no-run`
and running through `run-guarded.sh` keeps test binaries out of another workstream's measurement
(`cargo test` runs them even when a lock appeared during the build).

- `tests/arrangement.rs` (CG, RS: the tab strip and the switcher's list; the rig plays the
  Stage's `TabStrip`, `Activate`, `TileGroup` and `Switcher`).
- `tests/edit_panel.rs` (the requirement and EM lines; the selection listed and deleted through
  the Stage; the hosted parts installed and not installed), `palette.rs` (also `/selection/delete`), `dialogs.rs` (CF; TT: the Stage's tooltip
  flow, keyboard navigation, help behind the tooltip setting),
  `shortcuts.rs`, `overlays.rs` (TU, OV): the test protocol on the stage double; `tests/common`
  plays the Program's seeding (pins by `ScreenPin::place`, fills) and the Stage's popups, modals,
  visibility, edit mode and capture.
- `tests/costs.rs` (`05ah` step 6): the computations one palette key, edit-mode change, tab,
  search key, dialog and tooltip re-run, each under a bound, and the same over 10 and 1,000
  Records, 1,000 and 10,000 commands (the virtual list: past a viewport a search key no longer
  grows).
- `tests/picker.rs` (`05u` #40, EL-39): who asks and for what, browsing and choosing, a double
  click, Cancel and Escape (the requester hears Cancelled), folder scope, 20,000 entries building
  the rows in view only, `PICK` on the confirm controls only, no listing.
- `tests/null_stage.rs`, the real Stage on its null host (no GPU; its tests run one at a time, as
  each asserts that an idle screen composes nothing for 300 ms): the corner mark, toolbar and
  edit panel applied from `defaults()`; stage DS-38 (a press in the toolbar's gap reaches the
  card under it outside edit mode, and selects and moves the toolbar in edit mode, its toggle
  keeping its press); the toolbar revealed by hovering the corner, a real press
  into its Edit toggle, the panel filling the usable rectangle, the binding's way out, and nothing
  composed while idle before, with the panel open and after; "Done editing" pressed through
  the open panel's transparent area (the edit-mode rule: a control keeps its press, DS-29); on a
  400 px output the toolbar's box kept inside it (DS-46) and "More controls" opening "Zoom in";
  and the file picker's gesture gate end to end (a requester's press opens it, Down and Return
  choose, the Program receives one gesture with the path). An element shown by a rule is placed
  with it before the first frame, as the Program does: one shown on the canvas for a moment is
  built, and its release 2 s after it hides lands in a later idle check. An idle check waits until
  the element Content owes is drawn (`drawn`). A hidden element's released rows compose nothing
  (`a_hidden_panel_whose_rows_are_released_composes_nothing`, the Stage's DR-68).
- `examples/measure.rs` and `scripts/measure.sh`: Content time per event (median, p10–p90) and the
  computations each event re-ran, for every element. Build it with
  `cargo-guarded.sh elements build -p lince-workspace --profile fast --example measure`,
  then `crates/workspace/scripts/measure.sh <out-dir>`: it takes the measuring lock, waits for
  quiet, runs three times with the ambient conditions, and releases the lock.

## Remaining, in order

**Parked by the owner's decision of 28 November**: the work now is the frontend's performance
refactor, and further interface elements and parity work wait. Nothing below is started in the tree;
the order is the one the queue had.

1. **The "+" of a tab strip and its chooser** (CG7, CG11–CG18): "Add compact members" and "Create
   a compact group" — a modal over the workspace's other elements and windows (`Model::placed`,
   `Model::windows`), check boxes, then one `World::join_tile(chosen, shown member)` (the Stage
   skips what is no tile of that workspace). The properties section (CG19–CG22) goes with the
   Item controls inspector.
2. **The parts Records builds in the edit panel**: the keys are in (`InformationPage`,
   `InspectionToggles`, `InfluenceReport`; "Hosted parts" above has the install lines); the
   providers are Records' next round. The report narrowed to one Area (IR2) needs a key with the
   Areas page.
3. **The Program's integration** (unchanged from round 3): the remaining `Op`s, the lesson's
   `target`, `placed` names. `Model::workspace_names` is fed (fa224f42).
4. **Overview**: slots beside an item (OV27, now that the Stage tiles), file hover and four-finger
   gestures (the Stage's); the settings section (OV43–OV48, with "Edge scroll speed").
5. **The shortcut editor**: the review against the file (SK80–SK90), the window-layout dialog
   (SK91–SK100), mouse-button capture (SK42–SK44), the interaction reference (SK9).
6. **The edit panel's other pages**: the scene document, the text page, the canvas colours, the
   Item controls inspector, the item action bar, the Customization, Park and Areas pages (their own
   elements); EL-11 (a tab's page kept while another shows: needs a hidden subtree in Content,
   which it does not have) and EL-16 (the adjustable width, dragging the panel).
7. **The controls** (`crates/controls/HANDOFF.md`): the parity check against the product's five
   modules (main's round-4 item 5, not done), CP4's gradients, the mandatory Protein case.
8. **A setting for "no tab strips"**: a strip the user removes stays gone only while its group
   lasts (EL-55).

9. **The appearance fields applying when the keyboard leaves them** (EM46, EL-15): tried in round
   4 with one computation per field following the focus, and taken out — every change of focus
   then re-ran three more computations while the General page is built (`tests/costs.rs` caught
   it: entering edit mode 4 → 7, a tab switch 16 → 19). Do it with one follower for the page, or
   a hook from Content for a field losing the keyboard. EL-15 has the details.

Done in round 4 and no longer on the list: the tab strip and the switcher's list (EL-55, EL-56),
the hosted parts' keys (EL-57), a popup's Escape for late fields (EL-58), DD11. Done before it: Delete in edit mode (EL-38), "More controls" (EL-41), the
tutorial's cut-out and gate (EL-40, EL-43), the picker's name field (EL-54).

`DECISIONS.md` ("What remains") keeps the same list against the decisions.

## Made by Areas under main's one-off (2026-11-28, Elements ended; code only, never run)

- `src/areas.rs`, `src/areas/view.rs`, `src/areas/page.rs` (new): Areas of influence the user draws — the model and the `Areas` World extension, the Area on the canvas, and the panel's Areas tab (parity AR). In `edit.rs` one arm (`Tab::Areas => areas::page::page`), in `lib.rs` one `pub mod` line.
- The Program's side, what is left and what was never checked: `crates/interface/HANDOFF.md`, "Areas the user draws".

## Round 5 (2026-11-28, Elements; code only — written against the code read, never compiled or run)

The owner's order stopped every `cargo` run mid-round: **nothing below was compiled**. Commit 961bc44f.

- **`src/item.rs`** (EL-59): the selected item's components share one subject (`ItemControls::target`): in edit mode the first selected element that is not one of these components' own, else the first selected window. Installed by `Workspace::install` (`item::install`), kept as a World extension (`World::ext::<item::ItemControls>()`).
- **`src/item/bar.rs`** (EM26–EM29, EL-59): the action bar beside the subject, a popup against the element's root (`World::popup`, above or below) or pinned to a window's top edge (`World::pin_to_window`). Layout, Area, Record, Pin, the four orders, Delete, Group, Ungroup, Detach: Stage commands on the selection. Put back after the Stage closes popups at a press beside it.
- **`src/item/controls.rs`** (EM86–EM88, CG19–CG22, EL-60): the Item controls panel pinned at the right, moved by its title in edit mode, minimised with "−" / "+", two pages (Controls, Record properties). Size steps, pin, orders, floating, the compact-group section, the scratch section, and a Sand's settings when installed.
- **`src/item/chooser.rs`** (CG11–CG18, EL-61): "Create compact group" / "Add compact members" (`World::join_tile`) and "Show a scratch item here" (`World::activate`).
- **`src/item/properties.rs`** (EL-62): Record UID, Attach / Detach Record properties, Open attached Record, the live values. The data is the Program's (`lince_component_hosts::ItemRecords`, `crates/interface/src/item_properties.rs`).
- **A Sand's settings and text page** (EL-63): `crates/sands/src/settings.rs`, hosted in Item controls through `lince_component_hosts::SandSettings` (installed in `crates/interface/src/sands.rs`).
- **The toolbar's Focus / Unfocus** (`toolbar::Control::Focus`, `command::FOCUS_TOGGLE`), last in `CONTROLS`.

**Not built, and why**
- The bar for a subject whose rows are not built (too small on the screen to be Live): a popup needs a control's box. It waits for the next change of the selection. A Stage placement "beside the selection" (EM27: the side that fits best, nearest the clicked point) would replace the popup.
- "Configure Protein" on the bar: a Protein Area has it under its own title (`lince_component_hosts::AreaControls`). The group's date-event boundary (C71): the interface has no date-event boundary of a group.
- Item controls' depth, X / Y / Z steps, rotation, model, material, light, room and floor controls (EM87): no Stage command moves, turns or deepens an element; they wait on the Stage and the 3D components.
- The Layout panel (`layout/panel.rs`, chunk 5e): the bar's "Layout" opens Item controls' size steps.
- **The scratch chooser lists only items marked through Item controls** (`ControlsState::scratch`): the Stage tells Content nothing about scratch marks, so one marked by a key binding is missing. It needs an event from the Stage (the marked placements, as `TileGroup` does for groups), then `chooser::open_scratch` reads that list. `scratch/chooser.rs` is left unticked for this.
- A window's metadata on the Record properties page is its title and number only (`Model::windows` holds titles).
- The Scene document inspector, its accepted edits, bridge and library, and the "Native component" inspector (list item 6): not started.

**To check at the first compile and run**
- `tests/costs.rs` asserts computations per event: the item components add one computation that follows the mode and the selection, so "entering edit mode" and a selection change run one more.
- `tests/edit_panel.rs` and `null_stage.rs` index `toolbar::CONTROLS` by position: Focus was appended, so they hold.
- No tests were written for `item` (they could not be run); the pure helpers to test first: `chooser::eligible`, `controls::member_line`, `item::sync` on the stage double (select in edit mode: the bar is anchored, the panel shown).

## Made by Theme under main's one-off (2026-11-28, Elements ended; code only, never compiled)

- `src/customization.rs` (new): the edit panel's Customization page (parity of the old
  `customization.rs`, `customization/export.rs`, `canvas_colors.rs`, `customization/layout.rs`): the
  colour scheme, Reset, "Export theme…" and "Copy theme"; Overrides (All Sands, a Sand type, the
  workspace, a Sand) and a whole scheme for a type or a Sand; the tokens in four sections with their
  controls and Reset; the canvas pattern; the workspace's canvas colours; the tiling window gap. In
  `edit.rs` one arm (`Tab::Customization`), in `lib.rs` one `pub mod` line. Its state is a World
  extension (`customization::state`): what the Program carries out leaves as `Ask`s
  (`Customization::take_asks`: a workspace's canvas colours, Reset of them, the tiling gap); the
  Program sets `gap` and gives `set_canvas_source`. The theme itself is
  `lince_controls::theme::Themes`; see "Theme" in `crates/controls/HANDOFF.md` for the calls, the
  limits and the remaining sweep.
- The theme reaches these components through `look`: its constants are references to the theme's tokens
  now. Converted here: the corner mark (`toolbar::CORNER_COLOUR`, with its transparency token),
  the overview's canvas, the drawn Areas' lines (`areas/view.rs`), the edit panel's width
  ("Panel width"), the tooltip's width, corners and measuring.
- Not built: the parts inside a Sand as levels of their own (a Sand is one level); the tiling gap
  is saved, not applied (the Stage takes none on its own).
- To check at the first compile and run: `tests/` that compare a colour of a style with a `look`
  constant (compare with `w.theme().colour(look::INK)`); the edit panel's geometry test under a
  theme whose Padding is not 8 (`RESERVE` is a padding, which the theme's ratio multiplies).

## Made by Elements under main's one-off: the shortcut files of chunk 5e, the Layout panel (2026-11-28; code only, never compiled or run)

Decisions EL-64–EL-68. The Program's side is `crates/interface/src/workspace/interface.rs` and
`workspace/layout_panel.rs`, installed from `workspace::install`.

- **The Shortcuts page** (`shortcuts/page.rs`, called from `edit.rs`): "Interface configuration"
  (`shortcuts/file.rs`: status, "Accepted revision: n", "Read configuration now"), then the views
  Commands (the editor), Window layout, Interaction reference (`PageState::view`).
  `edit::SHORTCUTS_FIXED_H` is 800 for the rows added above the list.
- **A mouse button for a binding** (`shortcuts/pointer.rs`, SK42–SK44): modifiers and five buttons
  in the capture line of `pointer.move` and `pointer.resize`; the candidate goes through
  `shortcuts::capture`.
- **The file followed** (`shortcuts/file.rs`: `Interface`, a World extension with `status`,
  `revision`, `layout` and a `Host`; SK78–SK80): the Program accepts new contents whole (bindings
  rebound on the Stage, `Model::bindings` and the palette's rows set again, the layout, the
  Stage's input settings through `Adder::desktop`), or keeps the last accepted ones and says why.
- **The review** (`shortcuts/review.rs`, SK81–SK90): `three_way`, a `Session` of conflicts with
  `fresh`, `apply` and `again`; `review::bindings` for the editor ("Review draft against file"),
  `layout::session` for the window layout.
- **The window layout** (`shortcuts/layout.rs`, SK91–SK100): `Values` under the product's field
  names, `ratio` and `ratio_text`, the draft as typed text, `summary` (for another page to show)
  and `view`. Saved with `commands::update_fields`, refused when the file is not what was last
  accepted.
- **The Layout panel** (`layout_panel.rs`; hosted in the General page's one-item actions; Item
  controls can host `layout_panel::section` the same way): each axis's rule, the exact size
  applied through `Adder::resize` (`Stage::resize_item`, saved as the placement's natural size).
- **Item controls' scratch section** (`item/controls.rs`): one line added, "Scratch item · marked
  from this panel" or "Ordinary item · scratch is optional".

**Waits on the Stage (shell):** the width and row-height cycles, the default opening width, the
movement step, the gaps, the opening state of new application windows and back-and-forth
switching are saved and shown, not applied (the Stage keeps presets and the gap per workspace
arrangement and has no setter for the others; only `resize_step` applies); catching a real
mouse press for a binding (EL-64); a size command with the step commands' checks (a tiled member
or a pinned element is resized by `resize_item` as any other: the arrangement may put it back);
whether an item is a scratch item (the panel knows only its own marks). **Waits on a container
Sand:** everything else of the product's Layout panel (EL-68).

**Not built, with the reason:** "Focused width … preset {fraction}" (the summary says the
selected item's width only: Content does not know the work width); the composing guard of the
layout fields (SK99: a field's committed text is what the draft reads); the tooltips of command
buttons in the old panel (SK3–SK6: the editor is the page).

**First compile and run, check:** `rustix::fs::inotify` under the `fs` feature (`interface.rs`
`watch`); the capture line of a mouse command rebuilding at each candidate; a file edited
outside while a draft is open (the status line, then the review); the desktop settings' own
saves coming back through the watcher as a revision with nothing re-applied twice in a way that
shows; `tests/shortcuts.rs` and `tests/edit_panel.rs` against the page's new rows.

## Round 6 (2026-11-28 evening, Elements; code only — written against the code read, never compiled or run)

Commits 48cae86c (the scene document), 92921373 (the scratch list) and the one that adds these lines (the component inspector).

- **`src/scene.rs`, `src/scene/{accepted,bridge,library}.rs`** (EM57–EM66; EL-64): the Scene document inspector under the Workspaces page (`edit.rs`, one arm). Rows over a plain view: the document, its folder and its rules are the Program's (`scene::Host`, installed by `crates/interface/src/scene_doc.rs`; its module comment says how a command runs: folder through the picker, canvas facts from the Stage thread, then a worker). No path is typed: Open, a first Save, "Save to a new directory" and the library's Browse ask the file picker for a folder.
- **The canvas bridge** (`crates/interface/src/scene_doc/bridge.rs`): a binding names the Room and the member by their persistent ids written as backend placement identities. Apply, undo, redo, Open and an accepted edit move the linked item (`Adder::carry`: replayed on the Stage, saved as one batch); a drag of it is heard where the Stage's sink takes a batch (`bridge::saw`, one line in `window.rs`) and recorded as a scene edit; selecting the item selects its placement.
- **`src/item/chooser.rs`**: "Show a scratch item here" lists the Stage's scratch items (`ShellEvent::Scratch`, new: `UiEvent::Scratch` from `Stage::scratch_tell`); Item controls' line follows the same list.
- **`src/component.rs`** (EL-65): the "Native component" inspector, opened by `Op::EditComponent` (`component::open`, one arm in `crates/interface/src/workspace.rs`). It lists the parts the element exposes — its live rows with a role and a name — a page at a time, and shows the chosen one's role, name, size and text.

**Not built, and why**
- **Every edit of the component inspector** (Apply changes, Reset part, Remove part, Duplicate, Undo, Save component, Part properties) says it is not available yet: they are the canvas host's (authored edits with receipts, the component library; `crates/interface/src/canvas_host/`, the other half). The host installs `component::Host { run }` as a World extension and each button then sends its `component::Command`; nothing else changes here.
- The Showoff's scene controls ("Try the bracket example", "Browse the example parts library", "Publish a copy and interrupt its reply", "Hold a distance measurement", and so "Retry the same request", "Finish / Cancel the held measurement"): the Showoff workbench is the test driver's (chunk 5e).
- An agent's requests on the open document (EM67: inspect, receipts, submit): the canvas host's. `crates/interface/src/scene_doc.rs` now holds a `canvas` module line and `scene_doc/accepted.rs` hunks that are the other agent's, uncommitted when this was written.
- Selecting a placement does not select its canvas item: Content has no request that selects an element.
- A scene saved by the previous interface names placement identities that no longer exist: its binding reads "Linked canvas placement is missing from this workspace."

**To check at the first compile and run**
- `scene_doc`: the borrow of `self.undo` / `self.redo` beside `self.scene` in Undo; `Session: Send` (it crosses to a worker); `bridge::tests` and `scene_doc::tests` are pure and run without a Stage.
- The inspector keeps what is typed only while its view is equal: a refused command must change the status line alone (`scene::section`'s memo over `Host::view`).
- `UiEvent::Scratch` sent while a saved scene loads: whether Content hears the first one (`crates/stage/HANDOFF.md`, "From Elements").
- `component::parts` reads `World::rows.semantics` in arbitrary order and sorts by row: the list's order is the order rows were made, which may differ from reading order after rows are reused.

## Made by Stage · shell under main's one-off: the Layout panel's container rows (2026-11-28; code only, never compiled or run)

- `src/layout_container.rs` (new) and one hunk of `layout_panel.rs` (`panel`: the "not available yet" lines became `layout_container::section`; the constants `CONTAINER` and `CONTAINER_NOTE` are unused now). The rows: "Width: …" and "Height: …" (each press goes Fixed → Fit contents → Fill parent), the four bounds, "Arrangement: …" (Free → Row → Column → Grid), "Overflow: …", columns, padding, gap, "Apply layout"; then whether the item is inside another, "Put inside the item under it" and "Take out". The Program's side is `layout_container::Host` (`crates/interface/src/containers.rs`); the layout itself is the Stage's (`crates/stage/src/shell/containers.rs`, stage DS-123).
- Known: the choices are cycling buttons, not three-way selectors (the panel's own disabled mode buttons above them still show what the element's content decides); overflow was saved and not applied (since the port's night of 28 November the Stage scrolls, and cuts at the box behind the gate of unvalidated GPU paths, stage DS-134: `overflow_note` says which holds in this run); the page does not name the enclosing item, only that there is one.

## Parity, round 2 (29 November, Elements; `.agents/parity-plan.md`)

- **The Areas tab's collapsible sections** (`accordion.rs`, new): the old accordion — a header on Surface with the button frame, 18 px title, "+" / "−", the body 8 px in — kept open or closed by key for the life of the World. "Create Area" is one (closed at first, as the old); the chosen Area's settings are General, Matching Sands, Presentation and sound, Forces and reach, Shape and position, Record changes, Record creation (`areas/page.rs`), then the relation colour rules and "Delete Area" as the old Delete icon button. A closed body has no rows (built on opening). The old Protein and Graph layout sections have no counterpart on the new core and are not shown.
- **The edit panel's geometry** (`edit.rs`): the page's parts 10 px apart (the old panel's row gap), 10 px kept free at the right for the old scroll bar (`BAR_ROOM`), the panel's bottom 8 px above the toolbar (`GAP`, measured on the old capture; the old `bottom: 64` landed there).
- **"Edit text in …"** in the store's list shows the Sand's text page in the panel (`PanelState::text_of`, through `lince_component_hosts::SandText`, the Sands' `settings::text_page`) until a tab is pressed; the text page lists the areas as buttons ("Selected · Static text 1: …") and shows only the chosen one's settings, as the old.
- Waiting elsewhere: glyph images not clipped by the tab strip's shrunk clip and layout not snapped to device px (Content); the item bar centred over its subject (the Stage's popups align left); the store's order and miniatures; the old Item controls' spatial rows (see the plan's rows).

## Parity, round 3a (29 November, Elements; commit db0d738a)

- **The item bar** (`item/bar.rs`): centred over its subject (`PopupSide::AboveCentred`; both `place_popup`s, wire's and `lince_controls::screen`'s, centre the same way); after Delete, "Ungroup this component" and "Ungroup Sands" only for a grouped selection and "Group selected Sands" only for several not all in one group, in the old order; the last button the events boundary (EventsLocal / EventsShared, `command::EVENT_BOUNDARY_TOGGLE`). What the bar knows of grouping and flags comes from the Stage: `World::follow_subject` (`ShellRequest::Subject`), answered with `ShellEvent::Subject` at once and whenever the subject's flags or groups change (`stage/src/shell/placing.rs`, compared once per turn, one branch while nothing is followed), kept in `ItemControls::placement`.
- **Item controls' old rows** (`item/spatial.rs`, at the top of the Controls page): "Follow slope: on / off" (not for Areas), the "W × H × D / World pinned · Fixed depth" readout, the depth field and "Set depth", the old wrapping row (World pin, Reset depth, Width / Height steps, Depth ±10, X / Y / Z ±20 with the old Y as the height, Rotate X / Y / Z by 45°), "Material and attached light" (status, eleven buttons, nine fields, "Apply material and light fields", the limits note). The flags are Stage commands (`WORLD_PIN_TOGGLE`, `FOLLOW_SLOPE_TOGGLE`); depth, moves, turns, material and light go to the scene worker through `lince_component_hosts::ItemPlacement` (`crates/interface/src/canvas_host/item.rs`), because a flat workspace's Stage rows hold no elevation, orientation or depth. The attached light is a light placement in the item's group (made with a group when the item has none). The separate "Item size" line and "Size" heading are gone (their steps sit in the old row).
- **Toolbar** (`toolbar.rs`): "Edit floor topology" (the Floor icon) after 2D / 3D, through `lince_component_hosts::FloorEditor`: the workspace's Topology Castle shown and given the keyboard, or one placed. `SIZE` is 553 wide (2D / 3D 59 and the percentage 58, as the old ones measured with their borders; the bell at x 555 as the old one).
- **Areas tab**: "Add square" / "Add circle" select the new Area once it is declared (`Areas::create_selected`, `World::select`).
- Not brought back (no counterpart, up for review in the plan): "Next light driver", texture import, the rooms rows, the Area camera binding.

## Parity, round 3b (29 November, Elements · `elements`; the store, Overview, the Areas' leftovers)

- **The store's order** (`crates/interface/src/store.rs` `KINDS`): the old Sands, then the old
  Castles group by group, each in the section the old store showed it in; new kinds after their
  section. `store::COMPOSITION` is what the Organ library's Add places.
- **Overview's previews** (`overview.rs`; the Program's `workspace.rs`): the Overview Sand's button
  opens Overview by the named event `OPEN_EVENT`, which the Program did not hear, so it never asked
  the Stage for the items and previews (empty cards). It listens to the event too now. The preview
  box has no border at rest (the old had none; the drag target's 3 px outline stays); item buttons
  take `look::SAND_EDGE` (the old `SandBorder`), the accent's 2 px when focused. With the previews
  asked for, Overview drew nothing: an output's frame drew only its first 4 views and Overview's
  upper half comes after the previews. The Stage draws `4 + shell::previews::MAX_SHOWN` (8) views
  now, at most 8 previews per output (9d09b384, test `overview_previews_null`; GPU suites on
  lavapipe).
- **Areas** (`areas.rs`, `areas/page.rs`): `Spec::graph: Option<GraphLayout>` with the old ranges
  (`CENTRE_PULL` … `COOLING`, `graph_ok`) and the old "Graph layout" section after "Forces and
  reach" (`page::GRAPH*`); the Program saves it as `area.graph` and hands it on in
  `DrawnArea::graph` (wire), which the Stage puts into the Area's `AreaSpec::graph`. The strength
  is the old slider (`page::STRENGTH_SLIDER`, 0–1000 by tenths), the force note its tooltip.
- **Force arrows** (the Stage's `stage/area_watch.rs`; Dynamics' `DynCmd::Watch`,
  `World::area_forces`, `PoseSnapshot::forces`): in edit mode the first selected element with a
  drawn Area is watched; each snapshot carries that Area's own force per body in its reach, and the
  overlay draws a 40 logical px accent line with its head from each body's centre (behind the
  overlay's gate). `areas::view::lines` now draws the outline and the reach preview only.
- **Not done:** the store's miniatures (only the Square's box). The old ones were scaled snapshots
  of each component's first build. Two ways, neither available: the Stage capturing an element
  into an image slot once per theme (new GPU path), or Content letting a subtree take no pointer and
  stay out of the accessibility tree, so a component's builder could run, scaled by a static
  `World::ease`, inside the row (builders also start sessions — the Terminal's — so a preview flag
  would be needed per component).

## Parity: the store's miniatures (29 November, store miniatures · `elements`)

- **The gallery** (`crates/interface/src/gallery.rs`): the first time the store shows, the page
  asks once (`Model::ask_gallery`, `Op::OpenGallery`); the Program places one copy of each store
  kind (default size, starting settings) in a new Stage workspace that no canvas shows, nothing
  saves (no persistent ids, no scene ops) and the user's order leaves out (`Job::Gallery` on the
  Stage thread), 16,000 units apart, then declares each copy through the store's own path,
  inert (`World::set_inert`: out of the accessibility tree, never focused, `saving::watch`
  ignores it, no Sand of a workspace) and sets `Model::gallery` (workspace, each kind's part).
  The Kanban and the Relation Castle are left out (the store places them as Areas of influence,
  which would act on the gallery's workspace): their rows keep an empty box.
- **The rows** (`edit.rs` `store`): the old 72 × 64 box holds a 68 × 60 node centred (2 px free
  each side, the old `preview::fit`) over which the Stage draws the kind's part live
  (`World::preview_part`, `ShellRequest::PreviewPart`, key = the kind's place in the catalogue).
- **The Stage** (`shell/previews.rs`, `shell/view.rs`): a part's preview is fitted to the part
  with no margin and never past zoom 1 (`fit_part`), and its view `builds`: it asks Content for
  the rows it shows, Live whatever their scale, so only rows in view are built (at most
  `MAX_SHOWN` = 8 previews an output); a preview view taken off withdraws its demand (Content
  releases the copy 2 s later). Test `a_parts_preview_shows_one_item_fitted_and_builds_only_it`.
- Capture: `.agents/parity/capture-new.sh store` photographs the store filtered to each component
  (`cases/parity/store.case`, states named after the components' folders).
