# Parity lists of the workspace components

What each workspace component lets the user see and do, taken from today's product, as the list every
rebuilt component is checked against (`05ah` step 1). They are ordinary elements (`05u` #38). The shared
controls' lists (DD, SL, CP, QF, SE) are in `crates/controls/PARITY.md`. **What** an element can do comes from the
product; **how** it does it on the new core comes from the design. A behaviour that is not on a list
is not kept by accident and not dropped by accident: it is found now, or it is a defect later.

**Sources.** For each element: its modules in `crates/interface/src/native/` (read for *what*
only), its tests, its Laboratory rules (the `laboratory_cases` of its tests), its labels in
`crates/i18n/src/lib.rs`, the handbook (`crates/practice/src/handbook.rs`,
`institute/trails/Lince.lingua`), and the places that open it, save its settings or call into it.
Each section names its sources.

**Reading the lists.**

- Lines are numbered per component with a prefix, so tests can name them: **EM** edit mode and its panel, **OP** the Operation palette, **OV** Overview, **TT**
  tooltips, **CF** confirmations, **SK** the shortcut editor, **TU** the tutorial overlay, **CC**
  the canvas corner controls, **CG** compact groups and their tabs, **RS** the recent switcher.
- A line is behaviour only: what is shown (exact labels in quotes), what the user can do, every
  limit, every message. Product strings are quoted as the product writes them.
- **changed** marks a line where the new core does something different on purpose, with the
  design's default and its source. Each section ends with a table of its changed lines. Nothing is
  changed silently.
- **Status** (the last column of each section's summary, below): which lines a test on the new
  core checks today. A test names the lines it checks.

**The lists.**

| Element | Lines | Product sources |
| --- | --- | --- |
| OV — Overview | 50 | `layout/desktop/overview*` (2,774), `host/src/layout/desktop/overview*` |
| CC — the canvas corner controls | 25 | `canvas_controls*` (1,488) |
| TU — the tutorial overlay | 40 | `tutorial*` (234), `instinct/practice*` |
| SK — the shortcut editor | 100 + the command table | `shortcuts*` (10,252) |
| OP — the Operation palette | 41 | `operation*` (1,824) |
| TT — tooltips | 21 | `icons*` (1,406), `time_limit.rs` (280) |
| CF — confirmations | 32 | `deletion.rs` (515), the trash in `workspace.rs` and `edit_mode.rs` |
| EM — edit mode and its panel | 99 | `edit_mode*` (6,425) and the pages it hosts |
| CG — compact groups and their tabs | 30 | `layout/desktop/compact*` (896), `host/src/layout/desktop/rows/compact*` |
| RS — the recent switcher | 18 | `layout/desktop/recent*` (1,438), `shortcuts/model.rs` (its two commands) |

**What the new core checks today.** Each line below is checked by a test through the test protocol
(the stage double, `crates/workspace/tests/`), named after it; unit tests in `src/` check the rules.

| Element | Lines checked | Tests |
| --- | --- | --- |
| EM | EM1, EM5, EM6, EM9, EM10, EM31, EM34, EM35, EM37–EM40, EM42–EM47, EM49–EM56, EM68–EM72, EM82, EM97 | `edit_panel.rs`: `edit_panel_usable_bounds` (the owner's requirement), `em_opening_gives_the_keyboard_to_the_tab_and_closing_to_the_toggle`, `em_the_general_tabs_settings_follow_the_model_and_ask_the_program`, `em_workspaces_create_rename_remove_trash_and_restore`, `em_the_store_filters_adds_and_keeps_its_filter_across_tabs`, `em_every_control_is_reachable_on_a_narrow_viewport` |
| CC | CC3 (named), CC8, CC14–CC17 | `cc_the_toolbar_asks_the_stage_for_its_camera_actions`; `toolbar::tests`; `null_stage.rs`: `the_default_elements_take_real_presses_and_an_idle_screen_composes_nothing` (the corner mark and the toolbar pinned to the screen on the real Stage, the toolbar revealed by hovering the corner, a real press into its Edit toggle; `done_editing_takes_a_press_through_the_edit_panels_transparent_area`: "Done editing" pressed through the open panel, EM1 and the requirement's "visible and usable" on the real Stage; `the_toolbar_is_grabbed_between_its_controls_in_edit_mode_and_passes_presses_through_outside`: stage DS-38 on the real Stage) |
| OP | OP6, OP8, OP9, OP12–OP15, OP17–OP22, OP24–OP27, OP30–OP34 | `palette.rs` (four tests) |
| CF | CF1, CF2 (the panel's "Delete selection", the palette's `/selection/delete`, the store's Remove), CF3–CF10, CF16 | `dialogs.rs`: `cf_delete_asks_with_the_keyboard_on_cancel_and_removes_only_on_delete`; `edit_panel.rs`: `em_the_panel_lists_the_selection_and_deletes_it_through_the_stage`; `palette.rs`: `op_the_delete_command_runs_on_the_stage_and_asks_before_deleting` |
| TT | TT1, TT2, TT4–TT11, TT12–TT13 (anchored or not, as asked of the Stage), TT14 (as changed), TT16–TT18; CC12 | `dialogs.rs`: `tt_a_tooltip_shows_above_its_control_takes_no_press_and_hides`, `tt_keyboard_navigation_shows_a_controls_tooltip_and_leaving_hides_it`, `tt_help_shows_through_an_info_mark_only_while_the_tooltip_setting_is_on` |
| SK | SK20, SK22, SK23, SK25–SK27, SK29–SK34, SK46–SK48, SK51, SK52, SK54, SK56–SK58, SK61, SK63–SK69 | `shortcuts.rs` (two tests); `keys::tests` |
| TU | TU6, TU7, TU10, TU13–TU15 (the target found once on what is shown, the Stage's cut-out requested only then), TU22–TU24 | `overlays.rs`: `tu_the_card_shows_the_lesson_and_hands_the_choices_to_the_program`, `tu_a_steps_target_is_found_once_highlighted_and_released_when_missing_or_doubled` |
| OV | OV5, OV8, OV11, OV15, OV16, OV18, OV19, OV21 | `ov_cards_titles_items_and_the_keyboard` |
| CG | CG1–CG6 (CG1, CG2, CG5 as changed), CG9 | `arrangement.rs`: `cg_a_compact_groups_tabs_name_its_members_and_a_press_shows_one`, `cg_tabs_that_do_not_fit_open_from_more_and_the_shown_one_stays_in_view`, `cg_a_strip_the_user_removed_stays_gone_while_its_group_lasts`; `tabs::tests`; `null_stage.rs`: `a_compact_groups_tabs_sit_in_the_band_above_its_tile_and_a_real_press_shows_a_member` |
| RS | RS1–RS7, RS10, RS11 (RS4, RS6, RS7 as changed) | `arrangement.rs`: `rs_the_switchers_list_shows_the_session_and_a_press_switches`, `rs_a_long_list_builds_the_rows_in_view_and_keeps_the_chosen_one_in_view`; `switcher::tests`; `null_stage.rs`: `the_switchers_list_shows_over_the_output_and_a_real_press_on_a_row_switches` |

Lines not yet built are listed in `DECISIONS.md` ("What remains").

--- | --- | --- |
| OV — Overview | 50 | `layout/desktop/overview*` (2,774), `host/src/layout/desktop/overview*` |
| CC — the canvas corner controls | 25 | `canvas_controls*` (1,488) |
| TU — the tutorial overlay | 40 | `tutorial*` (234), `instinct/practice*` |

---

## OV. Overview

Sources: `native/layout/desktop/overview.rs`, `overview/{dragging,hover,settings,tests}.rs` and `overview/{dragging,hover,settings}/tests.rs`; `host/src/layout/desktop/overview.rs` and its tests; `native/topology/previews.rs`; `native/layout/desktop/ui.rs`, `ui/controls.rs` and `native/sand_store.rs` (the Overview Sand); `native/shortcuts/{model,commands}.rs`, `shortcuts/tests.rs`, `native/operation.rs` and `native/layout/desktop/control.rs` (the ways to open it); `native/layout/desktop/transfers.rs` (why a move is refused); `native/external_drop.rs` and `external_drop/tests.rs`; `host/src/input/gestures.rs`, `native/layout/desktop/gestures.rs` and `gestures/viewport.rs` (four fingers only); `native/customization/sections.rs` and `native/shortcuts/configuration.rs` (saving the settings); i18n keys `ShortcutOverview`, `OverviewMonitor`, `OverviewCurrent`, `OverviewKeys`, `Back`. Overview has no Laboratory case, and the handbook never mentions it.

**Opening and closing**

| # | Behaviour |
| --- | --- |
| OV1 | Six ways to open it: the shortcut "Overview" (default `Mod+Shift+Space`, where `Mod` is Super; rebindable; desktop scope; id "view.overview"); the Operation palette command `/view/overview`; a placed "Overview" Sand; a four-finger swipe down (OV40); the window's own control (control.rs); or another program through the desktop control connection, which needs no permission beyond desktop control |
| OV2 | The "Overview" Sand is listed in the Sand store as "Overview", described as "Open the workspace and window overview.". On the canvas it fills its frame with one button "Overview", whose tooltip and accessible name are "Overview · Mod+Shift+Space" (the current binding). It survives a restart |
| OV3 | It does not open while another dialog or a shortcut capture owns the keyboard |
| OV4 | It opens on the focused monitor and covers that canvas completely, on the surface background. The tutorial card stays above it |
| OV5 | It closes on "Back", on `Escape`, on the Overview shortcut again (the only desktop shortcut still active while it is open), on a four-finger swipe up, and when a workspace is opened from it. It also closes by itself when the focused monitor changes or the canvas goes away |
| OV6 | Opening leaves the workspace as it was: the camera stays still even if the focused item moves meanwhile, and the layout mode, item sizes and unsaved text are untouched. Closing returns keyboard focus to where it was (an Edit-panel field included). A canvas that was following the focused item ("Focus") follows it again, and its camera goes back to it. **changed**: the camera slides back (`05u` #35) |
| OV7 | Opening cancels a file hovered over the canvas (its drop preview goes away). A file choice already waiting is kept |

**What it shows**

| # | Behaviour |
| --- | --- |
| OV8 | A heading and a button "Back". On Park the heading is "Overview · Monitor N" (the focused monitor); in a window it is "Overview". The heading is 24 px and wraps |
| OV9 | A help line: the current Overview binding, then "Arrow keys: choose · Enter: open · Escape: back" (for example "Mod+Shift+Space · Arrow keys: choose · Enter: open · Escape: back"). It follows a rebinding without reopening |
| OV10 | A vertical scrolling list with one card per workspace, in workspace order. Temporary Laboratory workspaces are left out. The wheel scrolls the list 24 px per line |
| OV11 | A card is at most 960 px wide. Its title button reads "N · Name", plus " · Current" for the active workspace and " · Monitor M" for a workspace shown on a monitor. Renames show at once; adding or removing a workspace rebuilds the list |
| OV12 | Under the title, a preview 180 px high and as wide as the card. It fits the workspace's items with a 12 px margin, at most 300 %. Areas of influence and items pinned to the screen do not count for the fit. An empty workspace shows its own current view |
| OV13 | The preview is live. Its picture is drawn at the card's size, reduced to at most 768 × 432 px with the aspect kept (never enlarged), and stretched to fill the preview area. The items it shows are rendered for it, and program windows in it keep updating. **changed**: an item that is not already built is drawn as a labelled box (`05ac` §3) |
| OV14 | At most 8 previews are live at once, and only for cards visible in the list. A card scrolled away, or past the eighth visible one, shows no picture. **changed**: no fixed cap (`05ac` §3, `05t` §8) |
| OV15 | A button covers each item that could take focus: not minimized, not hidden, not waiting to be placed, and with a size. The button is labelled with the item's name, and its tooltip is the name too |
| OV16 | An item's name is, in order: its own name, the window title, the Record's head, the application id, the Sand kind. Control characters are removed, it is cut to 160 characters and trimmed, and it is "Item" when nothing is left |
| OV17 | The item focused in its workspace has a 2 px accent border; the others have 1 px in the Sand-border colour. Any Overview button with keyboard focus (Back, a title, an item) has a 2 px accent outline |

**Choosing**

| # | Behaviour |
| --- | --- |
| OV18 | On opening, keyboard focus is on the focused item's button in the active workspace, otherwise on that card's title |
| OV19 | `Up` and `Down` go to the previous or next card's title. `Left` and `Right` move along the card: the title, then its items from left to right by their centre (top to bottom on ties). Movement stops at either end. The keys of the four focus shortcuts work too, without their modifier (by default `H`, `J`, `K`, `L`) |
| OV20 | `Tab` stays inside Overview. Whatever has focus, whether reached by keys, Tab or the pointer, is the selection |
| OV21 | `Enter`, or a click on a title or an item: Overview closes, that workspace opens on this monitor, and the item, if any, is focused (otherwise input returns to the workspace). The workspace left is remembered for back-and-forth. **changed**: the camera slides to the item on a ~200 ms spring (`05u` #35) |
| OV22 | If the chosen workspace or item has gone, a notice says "The selected workspace or window is no longer available." (source "Overview"), and Overview stays open |
| OV23 | If the selected item disappears while Overview is open, the selection falls back to the active workspace's card (otherwise the first card). Focus goes to that card's title if focus was lost |

**Moving an item to another workspace**

| # | Behaviour |
| --- | --- |
| OV24 | Dragging an item's button with the primary button starts a move; the release then does not count as a click. A floating card follows the pointer, 12 px below and right of it, kept inside Overview: 220 px wide (at most 80 %), surface colour, 2 px accent border |
| OV25 | The floating card's text: over a card, "Move {item} to {workspace} · Escape cancels"; over a slot, "Move {item} {to the left of / to the right of / above / below} {other item} · {workspace} · Escape cancels"; anywhere else, "Drag to an overview workspace · Escape cancels". The help line does not change |
| OV26 | The target gets a 3 px accent outline: either the card's preview or the item the dragged one would sit beside |
| OV27 | A slot is offered only when all of these hold: the target workspace is tiled; the dragged item is tiled (not floating) in its own workspace; neither workspace has a fullscreen item; the item under the pointer is tiled and not minimized. The top 20 % of that item means "above", the bottom 20 % "below", otherwise its left or right half |
| OV28 | Releasing over a card moves the item to that workspace, into the slot if there is one. The item keeps its size, contents and unsaved text; a floating item stays floating; dragging a dialog moves the window it belongs to. **changed**: one operation, "placement: workspace = …" (`05ac` §3) |
| OV29 | Overview stays open and the active workspace does not change. The moved item becomes the selection and takes focus in its new card. Dropping onto an item of the same tiled workspace only rearranges that workspace's rows |
| OV30 | A refused move gives a notice (source "Overview") with its reason, for example "Temporary laboratory workspaces cannot receive this move.", "The captured item is no longer available in its source workspace.", "The destination is unavailable.", "Focus a window or item before moving it.", "The dialog's parent is unavailable." |
| OV31 | The move is abandoned, with nothing moved, if: the pointer is cancelled; the canvas is resized; the active workspace changes; another dialog takes the keyboard; the item disappears; or the item it would sit beside disappears (it never becomes a plain workspace drop). Releasing outside every card moves nothing |
| OV32 | `Escape` during a move closes Overview, so the move ends with nothing moved. **changed**: Escape cancels only the move (`05ac` §3) |

**Edge scrolling**

| # | Behaviour |
| --- | --- |
| OV33 | While dragging, and while a file is held over Overview (OV35), the pointer near the top or bottom of the list scrolls it. The band is 10 % of the list's height, at most 32 px. Speed grows linearly from zero at the band's inner edge to full speed at the edge |
| OV34 | Full speed is the setting "Edge scroll speed", a share of the list's height per second: 100 % by default, 0–100 %; 0 turns edge scrolling off. The speed is the same at any frame rate, a stall longer than 0.1 s does not make the list jump, and scrolling stops at either end |

**A file held over a card**

| # | Behaviour |
| --- | --- |
| OV35 | A file (or several) dragged from another program and held over a card outlines its preview (3 px accent). After the hover delay that workspace opens, Overview closes, and the file can then be dropped into it |
| OV36 | The delay is the setting "File drag hover delay": 400 ms by default, 100–2,000 ms. Leaving the card or crossing to another restarts it. It fires once per stay; leaving and coming back starts a new one |
| OV37 | It only counts for a real file drag over Lince's own window, on the monitor Overview is on, and not while an item is being moved. Temporary Laboratory workspaces never open. Nothing happens if the window host cannot confirm the drag. A pending opening is dropped if any of these changes before it is confirmed: the drag, the canvas size, the workspaces, Overview itself, or the window's focus |
| OV38 | A file dropped while Overview is still open lands nowhere. A drop that arrives before the requested workspace has opened is refused: "The requested workspace has not opened; retry the drop after it becomes visible." (source "Drop", once per drag) |
| OV39 | A workspace opened this way is not remembered for back-and-forth |

**Four-finger gestures**

| # | Behaviour |
| --- | --- |
| OV40 | Four fingers down open Overview and up close it. This happens when the gesture ends, if its vertical travel reached the commit threshold. A swipe toward the state Overview is already in does nothing; so does a cancelled gesture or one that never chose a direction. **changed**: Overview follows the fingers and commits past a quarter or on a fast release; a cancelled gesture springs back (`05u` #33) |
| OV41 | Gestures are ignored while a shortcut is being captured, while a window is being moved or resized, or while another dialog owns the keyboard (Overview itself excepted). If Overview opens or closes by other means during the gesture, the gesture does nothing |
| OV42 | It uses the desktop gesture settings: "Desktop gestures: On/Off" (on by default); "Gesture sensitivity (10–800%; 100% is normal)"; "Workspace/overview threshold (16–400 logical units)", 80 by default. The direction is chosen once one axis has travelled 12 units and at least 1.5 times the other |

**Settings**

| # | Behaviour |
| --- | --- |
| OV43 | In Customization → "Park desktop" → "Gestures and overview" there is a section "Overview transfers". It shows the summary "File hover: {ms} ms · edge scroll: {n}% of viewport/s", a line about file-drag support, and a button "Edit overview transfers" (reads "Hide overview settings" while open) |
| OV44 | The support line is one of: "File-hover activation is available in this host."; the host's own reason; "This window host does not provide file-drag events. The saved settings can still be used in Park."; and, before the host has reported anything, "File hover requires file-drag events from the window host. Park provides this directly." |
| OV45 | When open, the section shows: "Drag an item to rearrange it. Holding a real file drag over a workspace opens it after the hover delay."; the fields "File drag hover delay (100–2000 ms)" (4 characters) and "Edge scroll speed (0–100% of viewport/s)" (3 characters); a status line; and the buttons "Save overview transfers", "Cancel overview changes", "Reload active overview values", "Review overview draft against file" |
| OV46 | Status line: "Ready to save overview settings.", or one of "Finish typing before saving overview settings.", "Use whole numbers for overview delay and speed.", "Use an overview hover delay from 100 to 2000 milliseconds.", "Use an overview edge speed from 0% to 100% of the viewport per second.". While one of those last four applies, Save is disabled |
| OV47 | If the saved values change elsewhere during editing: "Overview settings changed. Reload active values or Review the draft against the file; your draft is kept." and Save is disabled. A save that hits the change anyway gives "Overview settings changed while you were editing. Reload active values or Review the draft against the file; your draft is kept.". Cancel or Reload gives "Overview draft discarded."; an applied review gives "Review applied to the draft. Save overview settings to activate it." |
| OV48 | Saving writes the values together with the shortcuts and the other desktop preferences. Possible results: "Saved.", "Applied for this session." (no file), "Saved, but directory durability could not be confirmed: {error}", "Interface configuration changed on disk. Reload it before saving this draft.". New values apply from the next drag or hover and are loaded at the next start |

**The rest**

| # | Behaviour |
| --- | --- |
| OV49 | Translated (English, Portuguese): "Overview", "Monitor", "Current", the keys help, "Back". English only: the move texts, the notices, the settings section, "Item", the Sand's description |
| OV50 | Absent: creating, renaming, removing or reordering workspaces from Overview; closing windows; search or filtering; selecting several items; moving a whole workspace |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| OV13, OV14 | at most 8 live previews (the engine's drawing slots), only for visible cards; the items of inactive workspaces are rendered for the preview | no fixed cap: every card in the visible part of the list has a view, a card scrolled away has none; nothing is built for the items shown, so an item not already built is drawn as a labelled box | **changed** (`05ac` §3, `05t` §8) |
| OV28 | the move is committed as a desktop transfer; a refusal is a notice | a drag between views; on release, one operation "placement: workspace = …" (with its slot) | **changed** (`05ac` §3) |
| OV32 | `Escape` closes Overview even in the middle of a move | `Escape` cancels the move only; another `Escape` closes Overview and restores focus | **changed** (`05ac` §3) |
| OV6, OV21 | the camera jumps to the focused item in one frame | the camera slides there on a spring of about 200 ms, the same path at 60 and 144 Hz, then tracks the item | **changed** (`05u` #35) |
| OV40, OV5 | nothing moves until the gesture ends; it commits past a fixed travel (80 units × sensitivity) | Overview's scale follows the fingers; it commits past a quarter of the way or on a fast release; a cancelled gesture springs back; the direction and sensitivity recogniser is kept | **changed** (`05u` #33, `05d` §10) |

Which lines are the Stage's: the previews (OV12–OV14), the camera (OV6, OV21), the drag's hit
testing, outline and floating card (OV24–OV27, OV31), edge scrolling (OV33–OV34), the hover timer
(OV35–OV39) and the gestures (OV40–OV42). The frame, heading, help line, titles, item labels,
settings form and messages are Overview's own rows.

---

## CC. The canvas corner controls

Sources: `native/canvas_controls.rs`, `canvas_controls/{corner,ordering}.rs` and their tests (nine Laboratory cases); `native/edit_mode.rs` ("Edit mode" button, "Always show controls"); `native/layout/desktop/ui.rs` and `ui/controls.rs` ("Focus", "Tiling"); `native/topology/ui.rs` ("2D / 3D"); `native/topology/terrain/editor.rs` (floor editor); `native/notifications/ui.rs` (bell); `native/layout/desktop.rs` (zoom shortcuts); `native/canvas.rs` (zoom limits); `presentation-models/src/tokens.rs` (corner tokens); `native/workspace.rs` (saving); `native/customization/sections.rs`; `native/instinct/practice/lessons.rs` (the "Canvas navigation" lesson); i18n keys `Recenter`, `BringHere`, `ZoomOut`, `ResetZoom`, `ZoomIn`, `EditMode`, `AlwaysControlsOn`, `AlwaysControlsOff`; handbook pages "Canvas navigation" and "Canvas frame". Laboratory cases: `corner_reveals_on_hover_and_preserves_keyboard_access`, `editing_keeps_edit_pinned_and_other_controls_scrollable`, `corner_color_and_transparency_follow_saved_tokens`, `controls_share_a_height_and_only_keyboard_focus_is_highlighted`, `floor_uses_the_same_toolbar_style_as_zoom`, `recenter_keeps_zoom_and_sands_and_only_moves_its_camera`, `bring_here_keeps_entities_content_visibility_and_other_views`, `empty_and_single_sand_arrangements_are_centered`, `zoom_buttons_keep_center_clamp_reset_and_update_the_percentage`.

**The corner**

| # | Behaviour |
| --- | --- |
| CC1 | Every canvas has a 22 × 22 px corner at its bottom left. Its mark is an 18 × 18 px triangle filling the lower-left half, shown only while the toolbar is hidden |
| CC2 | The mark's colour is the theme token "Controls corner color" (default #94949C dark, #646470 light). Its transparency is the token "Controls corner transparency", 0–100 %, default 0; at 75 the mark is a quarter opaque. Values outside 0–100, or not numbers, are refused |
| CC3 | The corner is a button named "Show controls" and is in the Tab order. Focusing it shows the toolbar; activating it does nothing more |

**Showing and hiding the toolbar**

| # | Behaviour |
| --- | --- |
| CC4 | The toolbar shows while the pointer is over the corner or the toolbar, stays 1 s after the pointer leaves both, then hides |
| CC5 | It also stays shown while any of these holds: Edit mode is on; keyboard focus is on the corner or inside the toolbar; "Always show controls" is on |
| CC6 | "Always show controls: Off" / "Always show controls: On" is a toggle in Edit mode's General tab and in Customization → "Workspace, canvas and interface" → "Interface controls and effects". It is off by default and saved with the workspace file, one value for every canvas |
| CC7 | A hidden toolbar cannot be clicked or reached by pointer |

**The toolbar**

| # | Behaviour |
| --- | --- |
| CC8 | One row at the bottom-left corner: 4 px padding, 6 px between controls, at most 96 % of the window's width, never wrapping |
| CC9 | Controls are 40 px high, with an accent border on the surface colour. Keyboard focus reached by navigation shows a 2 px accent outline; a pointer press shows none |
| CC10 | "Edit mode" (120 px wide) is always first and never scrolls. Every other control sits in a strip after it that scrolls sideways: the wheel, in either direction, scrolls it 24 px per line, and moving keyboard focus to a control brings it into view |
| CC11 | The strip's order is fixed: "Focus"/"Unfocus", then "Tiling on"/"Tiling off", then "2D / 3D", then, in the order they joined, the controls without a fixed place. Those are the five camera controls, the floor editor ("Edit floor topology: hills, valleys, slopes and other ground-height effects.") and the notifications bell. The user cannot reorder, hide or add controls |
| CC12 | Every toolbar control shows its name as a tooltip on hover or keyboard focus, anchored to it, with no time limit |
| CC13 | Each canvas has its own corner and toolbar, and a button acts only on its own canvas |

**The camera buttons**

| # | Behaviour |
| --- | --- |
| CC14 | Five controls in this order: "Recenter", "Bring Sands here", "Zoom out", the zoom percentage, "Zoom in". Four are icons (recenter, bring-here, minus, plus) whose accessible names are those labels. The percentage is text, named "Reset zoom to 100%" |
| CC15 | "Recenter" moves the camera's centre to the canvas origin. The zoom, the items and other canvases do not change |
| CC16 | "Zoom in" multiplies the zoom by 1.2 and "Zoom out" divides it by 1.2, both keeping the centre of the view. The zoom stays between 0.01 % and 300 % |
| CC17 | The percentage always shows the current zoom, whatever changed it (wheel, gesture, button): two decimals below 1 % ("0.01%"), one decimal below 10 %, whole numbers above ("120%"). Pressing it sets 100 % and keeps the centre |
| CC18 | The shortcuts "Zoom in" (`Mod+Shift+Equal`) and "Zoom out" (`Mod+Minus`), and the Operation commands `/view/zoom-in` and `/view/zoom-out`, do exactly what the buttons do |
| CC19 | "Bring Sands here" places every item of the active workspace on this canvas around the centre of the view. Areas of influence are excepted and items without a size are skipped. The camera does not move |
| CC20 | Placement: slots on a square grid spaced at the largest side of any item plus 24 px. The slots nearest the centre fill first (ties by row, then column), taking items in the order they were created. The whole arrangement is then centred on the view's centre, with items at least 24 px apart |
| CC21 | Items keep their size, contents, unsaved text and visibility. Pressing again gives the same places. With no items nothing happens; a single item lands exactly on the centre |

**With the tutorial**

| # | Behaviour |
| --- | --- |
| CC22 | "Recenter" and the zoom controls count as navigation, so an Assisted lesson always allows them. "Bring Sands here" counts as acting on the canvas and is refused while an Assisted step waits for another target |
| CC23 | The "Canvas navigation" lesson's step ("Place two sample Sands, zoom out, and bring the view back to the centre.") is done when the view is centred on the origin at 80 % with the sample present. Its sample action sets 80 %, then presses "Recenter" |

**The rest**

| # | Behaviour |
| --- | --- |
| CC24 | Translated (English, Portuguese): "Recenter", "Bring Sands here", "Zoom out", "Reset zoom to 100%", "Zoom in", "Edit mode", "Always show controls: On/Off", "Focus"/"Unfocus", "Tiling on"/"Tiling off". English only: "Show controls", "2D / 3D", the floor editor's name |
| CC25 | None of these controls posts a message. Absent: moving the toolbar to another corner, a setting for the 1 s delay, a fit-to-content control (the handbook's "Home or Fit" do not exist) |

### Where the new core changes what the user sees

No line changes: the design keeps the product's rules (`05ac` §9, `05d` §5). The reveal timer and
visibility (CC4, CC5, CC7) and the camera and "Bring Sands here" writes (CC15–CC21) are the
Stage's: the camera is set at once, not with the spring of `05u` #35. The corner mark, the buttons
and their labels are rows. CC20 keeps the product's square-grid rings where `05ac` §9 says "a
circle around the centre" (DECISIONS.md).

---

## TU. The tutorial overlay

Sources: `native/tutorial.rs`, `tutorial/highlight.rs`; `native/instinct/practice.rs` and `practice/{input,cleanup,laboratory_practice,lessons,visual}.rs`; `practice/tests.rs` (17 Laboratory cases); `native/instinct.rs` (the recovery chord); `native/instinct/reader.rs` (starting a lesson); `native/actions.rs` (operations and intents); `practice/src/{practice,content,handbook}.rs`; the handbook `institute/trails/Lince.lingua` (practice declaration; pages "Using Instinct", "Shortcuts", "Laboratory", "Canvas frame"). There are no i18n keys: every string is English. Laboratory cases: `every_page_starts_directly_and_escape_keeps_progress_distinct`, `user_action_and_next_share_observation_without_duplicate_samples`, `assisted_scopes_actions_focus_and_recovery_and_fails_open_on_ambiguity`, `close_and_component_removal_restore_interaction_and_owned_state`, `inactive_idle_and_closed_practice_do_not_repeat_input_scans`, `laboratory_recovery_works_while_the_normal_tutorial_is_suspended` (Ctrl+Shift+Escape), `native_control_identity_survives_renaming_and_recreation_and_blocks_missing_actions`, and ten lesson-specific cases.

**Starting a lesson**

| # | Behaviour |
| --- | --- |
| TU1 | Lessons start from the handbook reader. A page with a lesson shows "Free" and "Assisted" buttons, and once seen, "Learning progress: {Visited / Practiced / Skipped / Unavailable}". They also start from the card's "Start another page" list and its "Continue: {next page}" button. A page can start a lesson at a later step (for example "area-forces" starts the Areas of influence lesson at its second step) |
| TU2 | Starting a lesson while another runs discards the other first (TU31). Nothing starts while the Laboratory has the workspaces suspended |
| TU3 | A new workspace "Instinct practice" is created and shown, and the workspace left and the Edit mode state are remembered. If the workspace cannot be created, a notice says "Could not create a practice workspace. Reading remains available." (source "Instinct") |
| TU4 | A lesson that needs data gets its own sample database, separate from personal data, holding two Records, "Instinct sample 1" and "Instinct sample 2" ("Disposable practice data."). It has 30 s to be ready, otherwise "Practice setup timed out. Retry, Skip or Close.". With no live database runtime: "A live Cell runtime is unavailable. Skip or Close to continue reading." |
| TU5 | Some lessons set up their scene at once (for example Castles places its sample Sands) |

**The card**

| # | Behaviour |
| --- | --- |
| TU6 | A card at the top left, 16 px in: 360 px wide (at most 48 % of the width), at most 90 % of the height, surface background. It stays on screen in every workspace. It sits above Overview and the Edit panel, and below the call window, the file-drop chooser and the Laboratory's tutorial controls. **changed**: above everything except the call UI (`05ac` §8) |
| TU7 | From the top: buttons "Free", "Assisted", "Close"; the lesson's title (its subject's handbook title); then "{Free / Assisted} · disposable practice. Close offers Keep or Discard." |
| TU8 | The subject's introduction, unless the step is the subject itself. One "Recall {title}" button per earlier idea the subject builds on. Recalling one, or following a link in the lesson text to a handbook page, opens a scrolling pane "Earlier explanation" (at most 30 % of the height) and a button "Back to this step"; the step does not change |
| TU9 | The step's instructions in a scrolling pane "Practice instructions" (at most 35 % of the height). If the text is missing: "This instruction is unavailable. Skip, choose another page or Close." |
| TU10 | A status line (TU22–TU24), then the buttons "Perform this sample action" (when the step names an operation), "Next", "Skip", "Continue: {next page}" (when the lesson is finished and a next page exists) and "Retry" (after a failure) |
| TU11 | A scrolling pane "Start another page" (at most 120 px): "Starting another page discards this disposable example. To retain it, Close and choose Keep first.", then one button per handbook page. Continue and Start another page keep the current mode |
| TU12 | The panes take Tab focus. Arrows scroll 28 px, Page Up / Page Down a page, Home / End to the ends; the wheel scrolls 28 px per line |

**The highlight**

| # | Behaviour |
| --- | --- |
| TU13 | The control or object the step is about is outlined: a 3 px ring in the "Edit mode connections" colour, with 6 px rounded corners, 3 px outside the target. Clicks pass through it. **changed**: a dimmed layer with a cut-out (`05ac` §8) |
| TU14 | It follows its target as it moves, is clipped to the visible part inside scrolling panels and the canvas, and disappears when nothing of the target is visible. When it first appears, the panels around the target scroll to bring it into view (6 px margin) |
| TU15 | It is shown, in Free and in Assisted, only on the practice workspace, only while the lesson runs, and only when its target is found exactly once. There is one target at a time |

**Steps and named operations**

| # | Behaviour |
| --- | --- |
| TU16 | A lesson is a list of steps. A step may name one operation from a fixed list of 97 (open Edit mode, place a Sand, compose a Castle, attract, complete a task, show a notice, inspect the Laboratory, …). A step without one is reading, and "Next" simply moves on |
| TU17 | The user may do the operation themselves and then press "Next". If its result is seen, the step is done ("Practiced") without doing it again. Doing it without pressing "Next" does not advance the step |
| TU18 | Otherwise "Next" performs the operation on the prepared samples and waits for the result: "Waiting for the feature to confirm the result. Skip, Free and Close remain available.". With no result within 30 s: "The action has not been confirmed. Retry, Skip, switch to Free or Close." |
| TU19 | "Perform this sample action" performs the operation at once, and "Next" then confirms it. For the 26 operations that must go through the feature's own control (complete or undo a task, start or stop a timer, run a command, …) it does what "Next" does |
| TU20 | Performing an operation while off the practice workspace gives "Return to the practice workspace, switch to Free or Close.". If "Next" needs the feature's own control and it is gone or doubled: "The intended native control is missing or ambiguous. Interaction is released; reveal the control and Retry, choose another page, Skip or Close." |
| TU21 | "Skip" moves on without doing the operation; the step is recorded "Skipped", or "Unavailable" if it could not run. "Retry" tries a failed or unavailable step again, re-preparing the sample database if it never came up. After the last step: "This page is finished. Choose another page or Close to review the practice samples." |

**The status line of a ready step**

| # | Behaviour |
| --- | --- |
| TU22 | Target found: "Try the highlighted action, or use Next to perform it. Skip leaves it unchanged." |
| TU23 | Target missing: "The intended control is unavailable. Interaction is released. Next can prepare the sample again; Skip or Close is always available." |
| TU24 | Target found more than once: "More than one control matches this step. Interaction is released. Choose Free, Skip or Close; guidance will resume when the target is unique." |

**Free and Assisted**

| # | Behaviour |
| --- | --- |
| TU25 | A lesson runs in the mode it was started with. "Free" leaves everything usable; "Assisted" restricts input. The mode can be switched at any time from the card |
| TU26 | In Assisted, on the practice workspace, while a step waits and its target is found exactly once, every other button, field, slider and canvas object of that canvas is disabled: it cannot be clicked, it leaves the Tab order, and keyboard focus moves off it. Still usable: the target, the card, the lesson's own sample objects and sample Record views, actions that only navigate (camera, zoom, opening Edit mode or its tabs, following links), and other windows |
| TU27 | Each named action declares its kind: navigation, recovery (the tutorial's own controls), a feature that teaches named operations, or an action on its target. An action that teaches a different operation than the step's, or that acts on anything outside the practice, is refused silently |
| TU28 | Restrictions lift at once when the target is missing or doubled (TU23, TU24), in Free, after Close, and off the practice workspace |

**Ending a lesson**

| # | Behaviour |
| --- | --- |
| TU29 | "Close" stops guidance ("Practice stopped."). Restrictions and the highlight go. Edit mode, the 2D/3D view and the inspection setting come back if the lesson changed them and they are still as it left them. Sample timers, simulations and notices stop, sample Areas are disarmed ("Practice ended"), and sample automation is told to stop |
| TU30 | The card then shows a summary: "This example created {n} workspace(s), {n} canvas object(s) and {n} Record(s) in separate sample Cells."; "Example files: {path}. Keep retains these; Discard removes them."; the stopping state, which can take up to 30 s ("Stopping sample automation. Interaction is already restored. Discard remains available.", then "Sample automation is stopped. Property actions are disabled." or "Could not confirm that sample automation stopped: {error}. Discard remains available."); "Practice stopped. Restrictions are released. Keep saves this separate workspace and its sample Cell when workspace storage is available; Discard removes its samples. Submitted changes may have finished in the isolated Cell."; and the buttons "Keep practice" and "Discard practice" |
| TU31 | "Discard practice" returns to the workspace left, removes the practice workspace(s) and all sample objects, and deletes the sample database and its files. Notice: "Discarded the practice workspace and its isolated Cell. Personal Records were untouched." (source "Instinct") |
| TU32 | "Keep practice" works only once sample automation is confirmed stopped ("The sample automation is still stopping or could not be stopped. Keep is available after confirmation; Discard and Close remain available.") and only if the sample database was ready ("The sample Cell did not finish setup. Discard this attempt and restart the page to create usable examples."). A failed save gives "Keep failed: {error}. The examples are still available; retry Keep or Discard.". On success it returns to the workspace left, with the notice "Kept the practice workspace. Property actions and sample automation are disabled. Its sample Cell remains separate from personal data; when workspace storage is available it will reopen next time." |
| TU33 | `Ctrl+Shift+Escape` (either Ctrl, either Shift) always releases a running lesson, whatever the bindings and wherever focus is inside Lince. It closes the Laboratory if the lesson opened it, returns to the workspace left, and discards the practice (TU31). **changed**: caught by the Stage in the session scope (`05ac` §8) |
| TU34 | Removing the practice workspace or the card any other way ends the lesson in the same way (discarded) |

**What is kept**

| # | Behaviour |
| --- | --- |
| TU35 | Progress is kept per step: Visited, Practiced, Skipped, Unavailable; a Practiced step stays Practiced. A lesson counts as Practiced when every step is; otherwise it is Unavailable, Skipped or Visited, in that order of precedence |
| TU36 | Progress is saved after every card command to "instinct-progress.json" beside the workspace file, replaced atomically. It is read only when a lesson starts, so after a restart the reader shows no "Learning progress" until a lesson has been started. A restarted lesson begins at its first (or authored) step |
| TU37 | Lessons come from the external handbook's single practice declaration. Limits: at most 1,024 pages, lessons, reading lessons, foundations and start points; at most 256 steps and 128 prerequisites per lesson; every name 1–256 bytes with no control characters. A declaration that breaks a limit, or is missing or doubled, leaves no lessons at all, with no message |

**The rest**

| # | Behaviour |
| --- | --- |
| TU38 | When a lesson opens the Laboratory (its "Sand resources" view), a panel there reads "Instinct: inspect the captured Sand resources. Normal workspaces are suspended; these controls always return you to the tutorial.", with "Next", "Skip", "Free", "Assisted", "Close tutorial". Each of them first closes the Laboratory |
| TU39 | The handbook states: "Close or Ctrl+Shift+Escape immediately releases guidance." ("Using Instinct") and "Ctrl+Shift+Escape remains the tutorial recovery shortcut even when ordinary bindings change." ("Shortcuts") |
| TU40 | English only. Absent: dimming the rest of the screen (TU13), sound, timed steps, resuming a closed lesson where it stopped |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| TU13, TU14 | a 3 px outline ring around the target, re-placed as it moves | a dimmed layer with a cut-out over the target; the cut-out follows the item through its placement record, so it stays attached during pans and drags | **changed** (`05ac` §8, `05k`) |
| TU6 | the card has a fixed level; the call window, the file-drop chooser and the Laboratory's tutorial controls are drawn above it | the overlay (cut-out and card) is above everything except the call UI | **changed** (`05ac` §8) |
| TU33 | read by the interface while a lesson runs | handled by the Stage in the session scope, before anything else can take it | **changed** (`05ac` §8) |

Which lines are the Stage's: the cut-out (TU13–TU15), input gating (TU26–TU28) and the chord
(TU33). The card is rows. What each of the 97 operations performs, and when it counts as done,
belongs to each component's own list; TU lists only the mechanism. Lessons, progress and the practice
workspace (TU1–TU5, TU29–TU37) are the Program's (`crates/interface`): the card element builds its rows and asks
the Stage for the cut-out.

---

## SK. The shortcut editor

Sources: `native/shortcuts.rs` (also holds the fixed "Interaction reference"), `shortcuts/editor.rs`, `editor/{pointer,presentation,presentation/prepared,tests}.rs`, `shortcuts/{model,model/prepared,commands,pointer,pointer/tests,tests}.rs`, `shortcuts/configuration.rs` with `configuration/{reload,reload/tests,review,review/presentation,review/snapshot,review/merge,review/merge/tests,review/tests}.rs`, and `shortcuts/{widths,widths/presentation,widths/tests}.rs`, which is the Window layout dialog (SK91–SK100). I read these to learn what each command is: `host/src/external.rs` (hardware commands), `host/src/desktop.rs` (which commands need Park) and `native/layout/desktop/commands.rs` (availability reasons). These open the editor: `native/edit_mode.rs`, `native/operation.rs` (`/help`), `native/layout/desktop/external_settings.rs` and `native/customization/sections.rs`. Also `native/icons.rs` (the tooltip setting), `lingua/src/extension.rs` and `lingua/src/lib.rs` (the file's canonical layout), the i18n keys `Shortcuts`, `Shortcut*`, `ZoomOut`, `ZoomIn` and `External*`, and the handbook text in `institute/trails/Lince.lingua` (`@shortcuts`, `@step-shortcuts-inspect`; `practice/src/handbook.rs` only loads it). Nine Laboratory cases are in `shortcuts/tests.rs`.

**Opening it**

| # | Behaviour |
| --- | --- |
| SK1 | Edit mode has a tab "Shortcuts" (keyboard icon; Portuguese "Atalhos"). The same panel also appears at the end of the "Park" tab. The Operation command "/help" ("Open keyboard shortcuts and the interaction reference") opens Edit mode at this tab, and so does the tutorial step "Shortcuts inspect" |
| SK2 | The panel, from top to bottom: "Interface configuration" with the file's status (SK80); the heading "Shortcuts"; "Click a binding and press its combination. Review conflicts and save all changes together."; "Hover a command for its current scope and availability. You can edit a binding even when its command is unavailable."; "Mod is Super. Bindings are shared across workspaces." (or "Mod is Alt. …"); the file's load error, if there is one; a button "Edit all shortcuts"; one button per command; "Interaction reference" |
| SK3 | Each command button reads "{command} · {combination}", e.g. "Focus the item on the left · Mod+H", in the order of the command table below. Its accessible name and tooltip add the scope and, when the command cannot run now, the reason: "{command} · {combination} · {scope} · {reason}". For "Windowed fullscreen" they also end with " · On" or " · Off" while a Park application is focused. Captions change in place when bindings, the keyboard layout or availability change; focus and text being typed elsewhere are kept |
| SK4 | The reasons are "The workspace is not ready."; "Switch to the 3D view to use this command." (3D canvas commands outside the 3D view); "Select a Sand before deleting it."; otherwise the desktop command's own reason, e.g. "This command requires a Park session." or "Focus an item before using this command." |
| SK5 | The tooltip shows only while the tooltip setting is on (off by default). The accessible name always carries the text |
| SK6 | "Edit all shortcuts" opens the editor with focus in its search field. A command button opens the editor already capturing that command, with focus on that command's entry and without the "Press the combination…" message |
| SK7 | The hardware-command page (Customization → Park desktop) has a button "Edit command binding". It opens the editor capturing the selected hardware command |
| SK8 | The editor does not open while another dialog holds the keyboard |
| SK9 | "Interaction reference" lists six groups of fixed gestures (table below). Each line shows "{keys}" above "{what it does}". They cannot be edited |

**The editor**

| # | Behaviour |
| --- | --- |
| SK10 | A dialog over the whole canvas on a dimmed backdrop: 760 px wide (at most 96 % of the canvas), 90 % of its height, 16 px padding. The body scrolls and the footer stays below it. Controls and text wrap on a narrow canvas |
| SK11 | The heading "Shortcuts", then "Changes stay in this draft until Save. These scopes can overlap; duplicate combinations must be resolved. Text editing, Tab and Escape remain reserved in native controls." |
| SK12 | A row of buttons: "Mod: Super" (or "Mod: Alt"), "All / affected commands", "Restore all defaults in draft" |
| SK13 | The label "Search commands or key combinations" above a one-line field |
| SK14 | Only while capturing: a line "{command}: {candidate}". Before there is a candidate it reads "{command}: press a key combination…", or "{command}: hold a modifier and press a mouse button…" for the two mouse commands. Under it, "Validate combination" (disabled until there is a candidate) and "Cancel capture" |
| SK15 | A status text (SK53) |
| SK16 | The list has one entry per command, all 121, in the command table's order. It scrolls; it is at least 96 px tall and one wheel line moves it 24 px. **changed** |
| SK17 | The footer: "Save all changes", "Reload active bindings", "Review draft against file", "Cancel draft" |
| SK18 | Tab and Shift+Tab stay inside the dialog. Plain Escape closes the editor and discards the draft like "Cancel draft", without asking. This does not happen while capturing, or while an input method is composing in the search field. Closing returns focus to wherever it was before the editor opened |
| SK19 | While the editor is open, no configured shortcut and no mouse move/resize binding acts, so typing in the search never runs a command. The only exceptions: the Overview key while Overview is open, and the recent-window keys while their chooser is open. Everything acts again once the editor closes |

**An entry**

| # | Behaviour |
| --- | --- |
| SK20 | A heading "{command} · {scope}", e.g. "Focus the item on the left · Canvas and desktop"; a button showing the draft's combination ("Unbound" when there is none; it is built as "Press combination" and replaced at once); "Unbind"; "Restore default"; a status line |
| SK21 | The combination is shown as configured, with "Mod" ("Mod+Shift+H"). When the keyboard layout prints a different symbol on that physical key, the symbol is added: "Mod+Shift+Semicolon (Ç; physical Semicolon)". The binding itself stays on the physical key |
| SK22 | The status line reads "Conflicts with: {the other commands}" (comma-separated) while the combination is shared. Otherwise, when the draft differs from the active binding, it reads "Was {active combination} · changed in draft", with the active combination in physical keys ("Was Super+H · changed in draft", "Was Unbound · changed in draft"). Otherwise it is empty |
| SK23 | The combination button's accessible name is "Change {command}: {combination}". "Unbind" and "Restore default" are named just that, without the command. Every other button is named by its caption |
| SK24 | The scopes as shown: "Interface" (3 commands), "3D canvas" (10), "Canvas and desktop" (69), "Park session" (39). English only |

**Searching and filtering**

| # | Behaviour |
| --- | --- |
| SK25 | The search keeps the entries whose "{command} {id} {scope} {combination}" contains the text, ignoring case, so "focus.left", "park session" and "mod+h" all work. The text is not trimmed; an empty search shows all; at most 120 characters. Accessible name "Search command names, scopes or key combinations" |
| SK26 | "All / affected commands" switches between all entries and the affected ones: commands changed, or in a conflict, at any time since the draft was opened, reloaded or reviewed. While it is on, the status ends with " · showing affected commands". The button's caption never changes |
| SK27 | Validating a combination that leaves any conflict in the draft switches the list to affected commands |
| SK28 | The entry that holds keyboard focus stays in the list even when it no longer matches |

**Capturing**

| # | Behaviour |
| --- | --- |
| SK29 | The combination button starts capture for its command: "Press the combination. Escape cancels capture." Pressing another entry's button moves the capture to that entry |
| SK30 | While capturing, every key goes to the editor: no shortcut acts, Tab does not move focus and Space does not activate. This is the same on the new core (`05ac` §7, `05d` §6 step 1) |
| SK31 | Modifier keys alone and key repeat are ignored. The first other key pressed, together with the modifiers held at that moment, is the candidate, even if every key is released at the same instant. The candidate is written with "Mod" for the current Mod key and the other modifiers as pressed ("Mod+P" for Super+P while Mod is Super; "Ctrl+Shift+F2"). The draft stores it in the order "Mod+Ctrl+Alt+Shift+Super+Key" |
| SK32 | The candidate is tried on the draft at once. If refused, the refusal is shown (SK40, SK44, SK63–SK69) and there is no candidate. If free: "Review the combination, then Validate (Enter) or Cancel (Escape)." If another command uses it: "Combination also used by: {commands}. Validate to resolve these together in the draft." |
| SK33 | "Validate combination", or plain Enter while there is a candidate, puts it in the draft: "Combination added to draft. Review all affected commands before Save." Focus returns to the entry's button. Plain Enter with no candidate is tried as a combination |
| SK34 | Plain Escape or "Cancel capture" ends capture with no change: "Capture cancelled; the draft is unchanged." Focus returns to the entry. Escape with a modifier is a candidate like any other key ("Mod+Escape") |
| SK35 | Escape and Enter are recognised by what the keyboard layout makes of the key, so a key remapped to Escape cancels. Bindings themselves are physical keys |
| SK36 | When keyboard focus leaves the window during capture: "Capture cancelled because keyboard focus left this window." Held keys are forgotten. Outside capture, losing focus changes nothing; the draft and the last message stay |
| SK37 | A key already held when capture starts, or when the editor closes, does nothing until it is released. So the Enter that validates does not also activate something else |
| SK38 | Keys pressed at the same instant as the click that starts capture go to the capture, never anywhere else |
| SK39 | Hardware keys (Print, volume, brightness, microphone, media) are recorded without acting |
| SK40 | Any key outside the supported set: "This physical key is not supported for shortcuts yet." The 84 supported names: A–Z, 0–9, F1–F12, Delete, Backspace, Escape, Tab, Enter, Space, Insert, Home, End, PageUp, PageDown, Left, Right, Up, Down, Minus, Equal, BracketLeft, BracketRight, Backslash, Slash, Comma, Period, Semicolon, Quote, Backquote, Print, XF86AudioLowerVolume, XF86AudioRaiseVolume, XF86AudioMute, XF86AudioPlay, XF86AudioNext, XF86AudioPrev, XF86MonBrightnessDown, XF86MonBrightnessUp, XF86AudioMicMute |
| SK41 | During capture, Save is disabled and refuses with "Validate or cancel the captured combination first." "Reload active bindings" refuses with "Validate or cancel the captured combination before reloading." "Review draft against file" refuses with "Validate or cancel the captured combination before reviewing this draft." "Unbind", "Restore default", the Mod button and "Restore all defaults in draft" still work |

**Mouse bindings**

| # | Behaviour |
| --- | --- |
| SK42 | Two commands take a mouse button instead of a key: "Move an item with the mouse" (Mod+MouseLeft) and "Resize an item with the mouse" (Mod+MouseRight). They share the same list, draft, conflict check and file |
| SK43 | Capturing one takes only a press made with Ctrl, Alt or Super held ("Mod+MouseRight", "Ctrl+MouseMiddle"). Plain clicks keep working, so Validate and Cancel can be clicked. The captured press and its release reach nothing else. A button held from before still delivers its release, once |
| SK44 | A key pressed during that capture: "Press a mouse button with Ctrl, Alt or Super for this command." Only left, right, middle, back and forward count ("Choose a left, right, middle, back or forward mouse button."). Written without Ctrl, Alt or Super: "Mouse move/resize needs Ctrl, Alt or Super so ordinary clicks stay available." Unbind and Restore default work as for keys |
| SK45 | A key combination cannot be given to a mouse command, nor a mouse button to a key command. A key combination and a mouse combination never conflict |

**Mod**

| # | Behaviour |
| --- | --- |
| SK46 | Mod is Super (the default) or Alt. "Mod: Super" switches the draft's Mod: "Mod changed in draft. Review any overlapping combinations." If the other Mod would make a binding invalid, that binding's refusal is shown instead (e.g. "That shortcut is reserved for text editing.") and nothing changes |
| SK47 | Every combination written with "Mod" follows the Mod key. Explicit modifiers stay: "Mod+Alt+F2" is Alt+F2 while Mod is Alt and Super+Alt+F2 while Mod is Super. Switching Mod counts every such command as changed |
| SK48 | While Mod is Alt, "Toggle edit mode" (default Alt+E) is Unbound unless set explicitly, so it does not collide with "Toggle desktop edit mode" (Mod+E) |
| SK49 | "Mod is …" in the panel shows the active Mod and changes after Save |

**Conflicts and the draft**

| # | Behaviour |
| --- | --- |
| SK50 | The draft starts as a copy of the active bindings, and nothing applies until Save. Save, "Cancel draft" and Escape end the draft. Same on the new core, where the draft is the editor's view state (`05ac` §7) |
| SK51 | A combination given to two or more commands is a conflict, whatever their scopes (scopes may overlap). Every command in a conflict is shown; with three commands on one combination, each entry names the other two |
| SK52 | Conflicts may stay in the draft while editing, but Save is disabled until none is left. A conflict is resolved by capturing another combination, "Unbind" or "Restore default". Two commands can swap combinations in one draft, e.g. "Delete selected Sands or Castles" → W and "Move forward in 3D" → Delete, saved together |
| SK53 | The status has up to three parts. First, when needed, a warning line: "Active bindings changed. Reload active bindings or Review the draft against the file." if the active bindings changed under the draft, otherwise the draft's first rule problem, e.g. "Focus the item below has a conflicting shortcut: Focus the item on the left also uses Super+H." Then the last message. Then "{N} changed commands · {M} commands with conflicting bindings", where M counts each command in a conflict, followed by " · showing affected commands" while filtered |
| SK54 | "Unbind": "Binding removed in draft." "Restore default": "Default restored in draft." |
| SK55 | "Restore all defaults in draft" restores every command's default and keeps the draft's Mod: "All command defaults restored in draft. Review changes before Save." |
| SK56 | A command counts as changed when its combination differs from the active one, either as text or as keys |
| SK57 | Unbound and default are different. "Unbind" stores an explicit Unbound. "Restore default" removes the command's entry so that it follows the default. Capturing the default combination stores it as an explicit entry |

**Saving and reloading**

| # | Behaviour |
| --- | --- |
| SK58 | Save is disabled while capturing, while a conflict or rule problem remains, and once the active bindings have changed under the draft |
| SK59 | Save writes the draft, together with the current window-layout values, to the file (SK74), replacing it atomically. The new bindings act at once (same on the new core: `05ac` §7). The editor closes and a notice says "Saved.", or "Applied for this session." when no file is selected, or "Saved, but directory durability could not be confirmed: {error}" |
| SK60 | A refused Save keeps the editor, draft, search, scroll and focus, and changes nothing. Refusals: "Active bindings changed. Reload active bindings or Review the draft against the file before saving."; "Interface configuration changed on disk. Reload it before saving this draft." (the file differs from what Lince last read or wrote); "The configuration directory is unavailable."; the system's error text |
| SK61 | "Reload active bindings" replaces the draft with the active bindings, without asking: "Active bindings loaded. Unsaved binding changes were discarded." |
| SK62 | "Review draft against file" opens "Review command bindings" (SK81–SK90) |

**Reserved keys and other refusals**

| # | Behaviour |
| --- | --- |
| SK63 | In the "Interface" and "3D canvas" scopes, Escape, Tab, Enter and Space are refused with or without modifiers: "That key is reserved for focus, activation or cancellation." |
| SK64 | In the same scopes, these are refused with "That shortcut is reserved for text editing.": Ctrl or Super, without Alt, plus A, C, X, V, Z, Y, Backspace, Delete, Home, End or an arrow; and Alt plus Home or End. Plain Delete is allowed; it is the default of "Delete selected Sands or Castles" |
| SK65 | In "Canvas and desktop" and "Park session" a combination needs Ctrl, Alt or Super, except for the ten hardware keys: "Desktop shortcuts need Ctrl, Alt or Super." Super+Space, Mod+arrows, Mod+Escape and Alt+Space are allowed there |
| SK66 | On Linux, Ctrl+Alt+F1 to F12 is refused in every scope: "Ctrl+Alt+F1–F12 is reserved for switching Linux virtual terminals." |
| SK67 | Rules for the two recent-window commands: "Escape is reserved for cancelling the recent-window chooser."; "Recent-window switching needs a Ctrl, Alt or Super hold modifier."; "The recent-window forward and reverse bindings need a shared Ctrl, Alt or Super hold modifier." For example, moving only one of them to Ctrl+Tab blocks Save until the other also holds Ctrl. Either or both may be Unbound |
| SK68 | Written combinations (in the file and the review) accept the modifiers "Mod", "Ctrl" or "control", "Alt", "Shift", and "Super", "meta" or "command", in any case, with spaces allowed around "+". They are stored normalised ("shift + control + d" → "Ctrl+Shift+D"). "Unbound", in any case, means none |
| SK69 | Their refusals: "Use a key with optional Mod, Ctrl, Alt, Shift or Super modifiers." (over 80 bytes); "Use Mod, Ctrl, Alt, Shift or Super before the key."; "Each modifier can appear only once."; "Unknown key. Use letters, digits, F1–F12, arrows or names such as Delete." |
| SK70 | A refused value changes neither the draft nor the active bindings. A batch with one bad value changes nothing |

**Defaults**

| # | Behaviour |
| --- | --- |
| SK71 | The defaults are in the command table below. 34 commands start Unbound |
| SK72 | "Zoom in" also answers to Mod+Equal (without Shift) while its default is in use and no other command has Mod+Equal. This is not shown anywhere |
| SK73 | The "Zoom out" and "Zoom in" defaults give way: when a custom binding already uses Mod+Minus or Mod+Shift+Equal, the zoom command shows "Unbound" instead of a conflict |

**The file**

| # | Behaviour |
| --- | --- |
| SK74 | Bindings are kept in "interface.lingua" next to the workspace file. There is one file for all workspaces, and it also holds Mod and the window, focus, gesture, overview and opening-rule preferences that other pages save. Only commands the user has set are written |
| SK75 | At start the file is read before any binding acts. No file means defaults. An unreadable or invalid file means defaults for the session; the file is left untouched, a notice says "Using default shortcuts: {error}", and the error appears under "Mod is …". Creating or recovering workspaces never rewrites the file |
| SK76 | A file is refused as a whole for any of: "Interface configuration exceeds 256 KiB."; "Interface configuration accepts Records and Extensions only; scripts are never run."; "Use one @interface-config Record and its lince.interface Extension."; "The interface configuration Extension must target @interface-config and lince.interface."; "Interface configuration has too many command bindings." (over 121); "Unknown command: {id}"; "{id} has the wrong input scope."; "{id} is configured more than once."; any refusal of SK63–SK69; a conflict; a bad layout value; an unknown field |
| SK77 | Saving writes a temporary file in the same folder, flushes it and renames it over the old one. The file is readable by its owner only, and a missing folder is created. Lince's own save does not come back as a reload |
| SK78 | The file is watched. A valid replacement made elsewhere applies within 150 ms of the last change, and at most 500 ms after the first change of a burst; an open draft is kept and shows the warning of SK53. An invalid or missing file keeps the last accepted settings, with a notice each time the error changes; putting back the same valid contents clears the error. A read that takes more than 10 s is reported, and no second read starts while it runs |
| SK79 | When the file is a symbolic link, its target is watched too, even a target that does not exist yet |
| SK80 | "Interface configuration" in the panel shows one status line, then "Accepted revision: {n}" (1 at start, plus one each time new contents are accepted), and a button "Read configuration now" (inactive while a dialog holds the keyboard). The status lines: "Interface preferences apply to this session; no configuration file is selected."; "Reading the selected configuration…"; "External edits are watched. Valid replacements apply atomically; open drafts remain available for review."; "Native file notifications are unavailable; the existing filesystem polling fallback is active and may detect edits later."; "No interface configuration has been saved yet. The selected directory is watched; normal Save creates the file."; "Last accepted settings remain active: {error}" (for a vanished file the error is "The selected interface configuration is missing. Last accepted settings remain active."); "Configuration changed during the read; checking the latest file."; "The timed-out read finished; checking the latest configuration before applying anything."; "Configuration reading timed out. Last accepted settings remain active; no second reader will start while this read is still running."; "The configuration reader stopped without a result. Last accepted settings remain active; use Read configuration now to retry."; "Configuration watching is unavailable: {error}"; "Configuration watching needs the interface runtime. Existing settings and Save controls remain available." Without native file notifications, the not-yet-saved and failure lines gain " Native notifications are unavailable; filesystem polling may detect edits later." or " … may detect recovery later." |

**Review draft against file**

| # | Behaviour |
| --- | --- |
| SK81 | A dialog above the editor, with the accessible role dialog and the name "Review command bindings": 680 px wide (at most 96 %), 90 % high, on a darker backdrop. It reads "Independent changes are merged. Choose a value for each conflict. Continue updates your draft; normal Save applies it. Cancel keeps your draft." |
| SK82 | It compares three versions: the bindings the draft started from, the draft, and the active bindings (the accepted file). A command, or Mod, changed on only one side is merged. One changed differently on both sides is a conflict. An explicit Unbound and a removed entry are different values. Identical edits on both sides are not a conflict |
| SK83 | With no conflict: "No conflicting fields. Continue keeps your independent edits and the accepted external changes." Each conflict shows a title (the command's name, or "mod key" for Mod); "My draft" with its value and "Use my draft value"; "Accepted file value" with its value and "Use file value"; and "Choose a value", "Selected: my draft value" or "Selected: accepted file value". Values are shown as written (`"Mod+F2"`, `null`), or as "Inherit the registered default (no override)". Each value box is at most 112 px tall and scrolls |
| SK84 | Buttons: "Continue with reviewed draft" (disabled until every conflict has a choice and nothing has changed since), "Update comparison", "Cancel review and keep draft". Focus starts on Cancel; Escape cancels; Tab stays inside the dialog |
| SK85 | The status shows the last message, then "{N} unresolved fields. Active settings are unchanged by this review." A choice adds "Field {n} uses your draft." or "Field {n} uses the accepted file value." |
| SK86 | Continue makes the merged result the new draft, now based on the active bindings, so Save works again: "Review applied to the draft. Resolve any conflicting combinations, then Save all changes." Cancel changes nothing, and capture can carry on afterwards |
| SK87 | "Update comparison" compares again and clears the choices: "Comparison updated. Review the new conflicts before continuing." Focus moves to Continue |
| SK88 | Refusals, shown in the editor if the dialog cannot open and in the dialog's status otherwise: "The external configuration is unavailable or invalid. Restore a valid file before rebasing; your draft is kept."; "Finish the current dialog before reviewing another draft."; "The original settings editor is hidden or unavailable. Your draft is kept."; "The original settings canvas is unavailable."; "The settings editor is unavailable."; "The binding editor is unavailable."; "The binding capture changed. Cancel or validate it before reviewing."; "Choose my draft or file value for every conflicting field."; "The configuration file changed again. Your draft is kept; Update comparison before continuing."; "The editor or active values changed. Your draft is kept; Update comparison before continuing."; "The original settings view is no longer active. Your draft is kept."; "The reviewed field belongs to an older comparison."; "Restore a valid configuration file before updating the comparison."; "Review identifiers are exhausted; close and reopen this review."; "The reviewed draft is unavailable." |
| SK89 | The dialog closes by itself, applying nothing and keeping the draft, when the editor is hidden, when the canvas, workspace or focused monitor changes, when the session becomes inactive, or when another dialog takes the keyboard. The editor then gets the keyboard back |
| SK90 | Limits: 16 levels, 2,048 values and 256 KiB per side, and 512 conflicts: "This settings draft exceeds the bounded configuration review size."; "This settings review has more than 512 conflicting fields." |

**Window layout (same module and file, its own dialog)**

| # | Behaviour |
| --- | --- |
| SK91 | Under Edit mode → Customization → "Workspace, canvas and interface" → "Window layout and spacing": the heading "Window layout"; a summary, here with the defaults, "Width cycle: 100% → 50% → 1/3 → 2/3 · Row height cycle: 100% → 50% → 1/3 → 2/3 · Resize step: 64 px · Default width: 50% · Gaps: 0 · New applications: Normal · Back-and-forth: Off"; while an item is focused, a second line "Focused width: {N} logical px · preset {fraction}" or "… · manual size"; a button "Edit window layout" |
| SK92 | The dialog is 640 px wide (at most 96 %) and 90 % high. It shows "Window layout" and "Cycle in this order. Use 50% or 1/2; thirds stay exact as 1/3 and 2/3. Changes apply after Save." Focus starts in the first width preset. It follows the same rules as SK8 and SK18 for opening, Tab, plain Escape (which works from a text field too) and returning focus |
| SK93 | In order: "Workspace navigation", the toggle "Back-and-forth workspace switching: Off" / "On", and "When enabled, selecting the current numbered workspace returns to the previous workspace selected in this view. Background activation stays unchanged. History is kept for this session only."; "Horizontal width presets", with rows "Width preset N" (a field, "Up", "Down", "Remove"), "Add preset" and "Reset widths"; "Tiled row height presets", "A row shares its height. Saving this list leaves current windows unchanged; the row-height command applies the next preset.", rows "Row height preset N", "Add row height preset" and "Reset row heights"; "Default opening width"; "Free / floating movement step"; "Resize step" with "Grow/shrink commands resize one width or a tiled row's height. Free and floating items resize around their center; the step is measured at the current view scale."; "Window gaps"; the toggle "New application windows: Normal" / "Maximized" with "Zero removes gaps. Opening state applies to new application windows in Park; authored Sands, dialogs and restored placements keep their own state. Maximized windows restore to their normal width." |
| SK94 | The footer: "Save window layout", "Reload active layout values", "Review draft against file", "Cancel layout draft". The status sits in a 72 px box that scrolls |
| SK95 | Fractions accept forms like "1/3", "2 / 6", "50%", "12,5%", "0.5" and ".25", and are reduced. They must be above 0 and at most 100 %, with at most 6 decimals and 8 digits in each part. They are shown as a whole percentage when that is exact ("50%"), otherwise as a fraction ("1/3"). Refusals: "Use a positive fraction such as 1/3 or a percentage such as 50%, no greater than 100%." and "This percentage is too precise; use a fraction such as 1/3.", prefixed with "Preset {n}: ", "Row height preset {n}: " or "Default width: " |
| SK96 | Limits and their messages: 1–32 presets per list, no two equal ("Choose 1–32 positive width fractions no greater than one." or "… row height …"; "Width presets must not repeat the same fraction." or "Row height presets …"); "Choose a positive default width fraction no greater than one."; a movement step of 1–10,000 canvas units ("Use a whole movement step from 1 to 10000 canvas units."); a resize step of 1–10,000 logical px ("Use a whole resize step from 1 to 10000 logical pixels."); gaps of 0–256 ("Use a whole gap from 0 to 256."). Fields hold 24 characters, the gaps field 3. Defaults: both lists 100 % → 50 % → 1/3 → 2/3, default width 50 %, both steps 64, gaps 0, Normal, back-and-forth off |
| SK97 | Up is disabled on the first row, Down on the last, Remove when one row is left, and Add at 32 rows. A new row is empty and takes focus; after Remove, focus moves to the row that takes its place. Accessible names: "Width preset N", "Move up width preset N", "Move down width preset N", "Remove width preset N", and the same with "row height" |
| SK98 | "Reset widths" restores the width presets, the default opening width and the movement step. "Reset row heights" restores only the row heights. Neither touches the resize step, the gaps or the toggles |
| SK99 | Problems show at once and disable Save: the first bad value; "Finish typing before saving the window layout." while an input method is composing or an edit is pending; "Active layout settings changed. Reload active layout values or Review the draft against the file." Save can still refuse with "… before saving." or "Interface configuration changed on disk. Reload it before saving this draft." Any edit clears the last message |
| SK100 | Save writes the layout and leaves the active bindings unchanged, with a notice "Saved." (source "Window layout"). "Reload active layout values" gives "Active layout values loaded. Unsaved layout changes were discarded." and moves focus to Save; it is refused while typing with "Finish text composition or the pending paste before reloading or reviewing this draft." The review dialog is named "Review window layout" and ends with "Review applied to the draft. Save window layout to activate it." Rare refusals: "A layout field is unavailable; the draft is kept.", "The layout editor is unavailable; the draft is kept.", "The layout editor is unavailable.", "The original layout editor is unavailable." |

**The rest**

| # | Behaviour |
| --- | --- |
| SK101 | Translated into English and Portuguese: the tab and panel heading "Shortcuts" and 104 command names. English only: everything else, including the dialog heading, every editor, review and file text, the scope names, and 17 newer command names (the compact-group, scratch and magnification commands, "Windowed fullscreen" and "Reapply opening rules") |
| SK102 | The tutorial lesson "Keyboard and accessible navigation" reads "Open Shortcuts to inspect remapping. Tab through sample controls and activate a focused button. A text editor has its own input scope. Ctrl+Shift+Escape remains the tutorial recovery shortcut even when ordinary bindings change." Its step "Shortcuts inspect" ("Open the shortcut settings. Move focus with Tab and activate a practice button with the keyboard. Ctrl Shift Escape always discards this practice, even after shortcut remapping.") opens Edit mode at Shortcuts and counts as done once the panel shows |
| SK103 | Inspection records opening the tab as "Cheat Sheet Clicked Show" |
| SK104 | What the Laboratory checks (nine cases): the tiling (Mod+T), floating (Mod+Shift+T) and width-cycling (Mod+R) defaults are distinct and do not repeat. Desktop commands accept Super+Space and Mod+arrows while Interface commands refuse them; plain Left is refused for a desktop command; Ctrl+Alt+F3 is refused because of virtual terminals. The reserved-key and conflict refusals leave everything unchanged, and "shift + control + d" becomes "Ctrl+Shift+D". Delete leaves text fields alone and asks before deleting; a remapped Delete works outside edit mode but not while typing. An item's own key wins over a configured one, and Unbind removes the binding. A command button in the Shortcuts tab opens the capture editor without changing anything. Remapped 3D movement needs exactly its modifiers, and the old key stops working. Remapped monitor, workspace, window-properties and session commands reach Park, and Log out asks first. Capture, conflicts, the review, Save and the file watcher are covered only by unit tests |

**The command list today** (121 commands, in the editor's order; † repeats while held)

| Command | Id | Scope | Default |
| --- | --- | --- | --- |
| Overview | `view.overview` | Canvas and desktop | Mod+Shift+Space |
| Tiled view | `view.tiled` | Canvas and desktop | Mod+Space |
| Zoom out | `view.zoom-out` | Canvas and desktop | Mod+Minus |
| Zoom in | `view.zoom-in` | Canvas and desktop | Mod+Shift+Equal (also Mod+Equal, not shown) |
| Move an item with the mouse | `pointer.move` | Canvas and desktop | Mod+MouseLeft |
| Resize an item with the mouse | `pointer.resize` | Canvas and desktop | Mod+MouseRight |
| Next recent window | `focus.recent` | Canvas and desktop | Alt+Tab |
| Previous recent window | `focus.recent-previous` | Canvas and desktop | Alt+Shift+Tab |
| Toggle desktop edit mode | `edit.toggle` | Canvas and desktop | Mod+E |
| Focus / Unfocus | `focus.toggle` | Canvas and desktop | Mod+Backspace |
| Delete selected Sands or Castles | `selection.delete` | Interface | Delete |
| Toggle edit mode | `edit.toggle-native` | Interface | Alt+E (Unbound while Mod is Alt) |
| Open Operation | `operation.open-native` | Interface | Ctrl+K |
| Move forward in 3D † | `camera.forward` | 3D canvas | W |
| Move backward in 3D † | `camera.backward` | 3D canvas | S |
| Move left in 3D † | `camera.left` | 3D canvas | A |
| Move right in 3D † | `camera.right` | 3D canvas | D |
| Move down in 3D † | `camera.down` | 3D canvas | Q |
| Move up in 3D † | `camera.up` | 3D canvas | E |
| Turn left in 3D † | `camera.turn-left` | 3D canvas | Left |
| Turn right in 3D † | `camera.turn-right` | 3D canvas | Right |
| Look up in 3D † | `camera.look-up` | 3D canvas | Up |
| Look down in 3D † | `camera.look-down` | 3D canvas | Down |
| Focus the item on the left † | `focus.left` | Canvas and desktop | Mod+H |
| Focus the item below † | `focus.down` | Canvas and desktop | Mod+J |
| Focus the item above † | `focus.up` | Canvas and desktop | Mod+K |
| Focus the item on the right † | `focus.right` | Canvas and desktop | Mod+L |
| Move the focused item left † | `item.move-left` | Canvas and desktop | Mod+Shift+H |
| Move the focused item down † | `item.move-down` | Canvas and desktop | Mod+Shift+J |
| Move the focused item up † | `item.move-up` | Canvas and desktop | Mod+Shift+K |
| Move the focused item right † | `item.move-right` | Canvas and desktop | Mod+Shift+L |
| Toggle workspace tiling | `layout.toggle-tiling` | Canvas and desktop | Mod+T |
| Cycle window width | `item.cycle-width` | Canvas and desktop | Mod+R |
| Decrease item width † | `item.shrink-width` | Canvas and desktop | Unbound |
| Increase item width † | `item.grow-width` | Canvas and desktop | Unbound |
| Decrease item or row height † | `item.shrink-height` | Canvas and desktop | Unbound |
| Increase item or row height † | `item.grow-height` | Canvas and desktop | Unbound |
| Cycle row height | `row.cycle-height` | Canvas and desktop | Unbound |
| Toggle floating for the focused item | `item.toggle-floating` | Canvas and desktop | Mod+Shift+T |
| Toggle fullscreen for the focused item | `item.fullscreen` | Canvas and desktop | Mod+Shift+F |
| Windowed fullscreen | `item.windowed-fullscreen` | Park session | Unbound |
| Create a compact group | `item.group-create` | Canvas and desktop | Unbound |
| Add items to this compact group | `item.group-add` | Canvas and desktop | Unbound |
| Select next compact member | `item.group-next` | Canvas and desktop | Unbound |
| Select previous compact member | `item.group-previous` | Canvas and desktop | Unbound |
| Move compact member earlier | `item.group-earlier` | Canvas and desktop | Unbound |
| Move compact member later | `item.group-later` | Canvas and desktop | Unbound |
| Remove item from compact group | `item.group-detach` | Canvas and desktop | Unbound |
| Ungroup compact members | `item.group-dissolve` | Canvas and desktop | Unbound |
| Mark this item as scratch | `item.scratch-mark` | Canvas and desktop | Unbound |
| Show a scratch item here | `item.scratch-show` | Canvas and desktop | Unbound |
| Hide this scratch item | `item.scratch-hide` | Canvas and desktop | Unbound |
| Unmark scratch and restore its home | `item.scratch-unmark` | Canvas and desktop | Unbound |
| Increase display magnification | `accessibility.magnification-increase` | Park session | Unbound |
| Decrease display magnification | `accessibility.magnification-decrease` | Park session | Unbound |
| Reset display magnification to 1× | `accessibility.magnification-reset` | Park session | Unbound |
| Toggle maximize for the focused item | `item.maximize` | Canvas and desktop | Mod+F |
| Open desktop Operation | `operation.open` | Canvas and desktop | Mod+P |
| Focus left with an arrow key † | `focus.left-arrow` | Canvas and desktop | Mod+Left |
| Focus down with an arrow key † | `focus.down-arrow` | Canvas and desktop | Mod+Down |
| Focus up with an arrow key † | `focus.up-arrow` | Canvas and desktop | Mod+Up |
| Focus right with an arrow key † | `focus.right-arrow` | Canvas and desktop | Mod+Right |
| Close the focused item | `item.close` | Canvas and desktop | Mod+Q |
| Select workspace 1 | `workspace.select-1` | Canvas and desktop | Mod+1 |
| Select workspace 2 | `workspace.select-2` | Canvas and desktop | Mod+2 |
| Select workspace 3 | `workspace.select-3` | Canvas and desktop | Mod+3 |
| Select workspace 4 | `workspace.select-4` | Canvas and desktop | Mod+4 |
| Select workspace 5 | `workspace.select-5` | Canvas and desktop | Mod+5 |
| Select workspace 6 | `workspace.select-6` | Canvas and desktop | Mod+6 |
| Select workspace 7 | `workspace.select-7` | Canvas and desktop | Mod+7 |
| Select workspace 8 | `workspace.select-8` | Canvas and desktop | Mod+8 |
| Select workspace 9 | `workspace.select-9` | Canvas and desktop | Mod+9 |
| Previous workspace | `workspace.previous` | Canvas and desktop | Unbound |
| Next workspace | `workspace.next` | Canvas and desktop | Unbound |
| Move workspace earlier | `workspace.move-earlier` | Canvas and desktop | Unbound |
| Move workspace later | `workspace.move-later` | Canvas and desktop | Unbound |
| Move item to workspace 1 | `item.workspace-1` | Canvas and desktop | Mod+Shift+1 |
| Move item to workspace 2 | `item.workspace-2` | Canvas and desktop | Mod+Shift+2 |
| Move item to workspace 3 | `item.workspace-3` | Canvas and desktop | Mod+Shift+3 |
| Move item to workspace 4 | `item.workspace-4` | Canvas and desktop | Mod+Shift+4 |
| Move item to workspace 5 | `item.workspace-5` | Canvas and desktop | Mod+Shift+5 |
| Move item to workspace 6 | `item.workspace-6` | Canvas and desktop | Mod+Shift+6 |
| Move item to workspace 7 | `item.workspace-7` | Canvas and desktop | Mod+Shift+7 |
| Move item to workspace 8 | `item.workspace-8` | Canvas and desktop | Mod+Shift+8 |
| Move item to workspace 9 | `item.workspace-9` | Canvas and desktop | Mod+Shift+9 |
| Focus the monitor on the left | `focus.monitor-left` | Park session | Mod+Y |
| Focus the monitor below | `focus.monitor-down` | Park session | Mod+U |
| Focus the monitor above | `focus.monitor-up` | Park session | Mod+I |
| Focus the monitor on the right | `focus.monitor-right` | Park session | Mod+O |
| Move the focused item to the left monitor | `item.monitor-left` | Park session | Mod+Ctrl+Y |
| Move the focused item to the monitor below | `item.monitor-down` | Park session | Mod+Ctrl+U |
| Move the focused item to the monitor above | `item.monitor-up` | Park session | Mod+Ctrl+I |
| Move the focused item to the right monitor | `item.monitor-right` | Park session | Mod+Ctrl+O |
| Move row to the left monitor | `row.monitor-left` | Park session | Mod+Shift+Y |
| Move row to the monitor below | `row.monitor-down` | Park session | Mod+Shift+U |
| Move row to the monitor above | `row.monitor-up` | Park session | Mod+Shift+I |
| Move row to the right monitor | `row.monitor-right` | Park session | Mod+Shift+O |
| Move the workspace to the left monitor | `workspace.monitor-left` | Park session | Unbound |
| Move the workspace to the monitor below | `workspace.monitor-down` | Park session | Unbound |
| Move the workspace to the monitor above | `workspace.monitor-up` | Park session | Unbound |
| Move the workspace to the right monitor | `workspace.monitor-right` | Park session | Unbound |
| Window properties | `window.properties` | Canvas and desktop | Unbound |
| Reapply opening rules | `window.reapply-opening` | Park session | Unbound |
| Open the chosen terminal | `launch.terminal` | Park session | Mod+N |
| Open the chosen application launcher | `launch.launcher` | Park session | Mod+D |
| Request the chosen screen locker | `session.lock` | Park session | Mod+Escape |
| Log out of Park | `session.logout` | Park session | Mod+Shift+E |
| Decrease brightness † | `hardware.brightness-down` | Park session | XF86MonBrightnessDown |
| Increase brightness † | `hardware.brightness-up` | Park session | XF86MonBrightnessUp |
| Decrease volume † | `hardware.volume-down` | Park session | XF86AudioLowerVolume |
| Increase volume † | `hardware.volume-up` | Park session | XF86AudioRaiseVolume |
| Toggle audio mute | `hardware.volume-mute` | Park session | XF86AudioMute |
| Toggle microphone mute | `hardware.microphone-mute` | Park session | XF86AudioMicMute |
| Play or pause media | `media.play-pause` | Park session | XF86AudioPlay |
| Next media track | `media.next` | Park session | XF86AudioNext |
| Previous media track | `media.previous` | Park session | XF86AudioPrev |
| Capture the screen | `capture.screen` | Park session | Print |
| Capture a region | `capture.region` | Park session | Ctrl+Print |
| Open the chosen editor | `launch.editor` | Park session | Unbound |
| Turn displays off | `hardware.display-off` | Park session | Unbound |
| Turn displays on | `hardware.display-on` | Park session | Unbound |

**Interaction reference** (fixed text in the panel; each entry is "keys" over "what it does")

| Group | Entries |
| --- | --- |
| "Everywhere" | "Tab / Shift+Tab" — "Focus the next / previous control"; "Enter / Space" — "Activate the focused button"; "Escape" — "Close the current popup, cancel a tool or clear selection"; "Click" — "Use a control or focus text"; "Wheel / Shift+wheel" — "Scroll a panel vertically / horizontally" |
| "2D canvas" | "Drag the background" — "Move the camera"; "Right-drag a Sand" — "Move the Sand"; "Ctrl+left-drag a Sand" — "Move the camera over a Sand"; "Ctrl+right-click a Sand" — "Select it or its group, in either mode"; "Ctrl+right-drag" — "Select Sands in a rectangle, in either mode"; "Wheel on the background or on a Sand in edit mode" — "Zoom the canvas" |
| "Edit mode" | "Click a Sand" — "Select it and inspect its settings"; "Left-drag a Sand" — "Move it and the selected group"; "Drag an edge or corner" — "Resize the Sand"; "Drag with an area drawing tool" — "Draw an area of influence"; "Click with an area target tool" — "Choose the target point or Sand" |
| "3D view, outside text fields" | "Right-drag the scene" — "Turn the camera with the pointer" |
| "Text fields" | "Arrow keys / Home / End" — "Move the caret"; "Shift with caret movement" — "Select text"; "Ctrl+Left / Ctrl+Right" — "Move by word"; "Ctrl+A" — "Select all text"; "Ctrl+C / Ctrl+X / Ctrl+V" — "Copy / cut (also Shift+Delete) / paste"; "Ctrl+Home / Ctrl+End, or Ctrl+Up / Ctrl+Down" — "Move to the start / end of the text"; "Alt+Home / Alt+End (macOS: Command+Left / Right)" — "Move to the start / end of the unwrapped line"; "Backspace / Delete" — "Delete before / after the caret"; "Ctrl+Backspace / Ctrl+Delete" — "Delete a word"; "Click-drag text" — "Select text with the pointer"; "Shift+click text" — "Extend the selection"; "Double-click / triple-click text" — "Select a word / all text"; "Enter in multiline text" — "Insert a new line" |
| "Operation" | "@ followed by a slug" — "Find a Record; submitting sets its quantity to zero"; "/ followed by a command" — "Find a command"; "Up / Down" — "Choose a suggestion"; "Tab or click a suggestion" — "Complete the input"; "Enter" — "Run the entered operation" |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| SK16, SK25–SK28 | all 121 entries exist, and search and the filter hide the others | a virtual list: only the entries in view exist; search and the filter decide which entries are in it; the entry holding focus stays in it. The user sees the same list | **changed** (`05ac` §7; `05k`: "a virtual list of about 120 commands") |

The design restates these without changing them: capture takes every key first (SK30; `05ac` §7, `05d` §6 step 1); the draft belongs to the editor and only Save applies it (SK50; `05ac` §7, "view state of the editor"); the new bindings act as soon as the save completes (SK59; `05ac` §7); the four scopes and the reserved-key refusals (SK24, SK63–SK67; `05d` §6). The list has never been paged, so `05u` #31 asks nothing more here.

---


## OP. The Operation palette

Sources: `native/operation.rs`, `operation/{incoming,tests}.rs`; `shortcuts.rs` and `shortcuts/{model,commands}.rs` (the two bindings, the `/` command list and its captions); `layout/desktop.rs` and `layout/desktop/commands.rs` (running desktop commands, and their refusals); `cell_bridge.rs` (the Records catalogue); `practice_cells.rs` (send errors); `edit_mode.rs` (the tabs the four commands open); `sand_store.rs` and `workspace.rs` (the Operation Sand); `park/src/nested/input.rs` (`Mod+P` while shortcuts are inhibited); `instinct/practice/work.rs` and `institute/trails/Lince.lingua` (the lesson and handbook text); i18n keys `ShortcutOpenOperation`, `ShortcutDesktopOperation`, `Operation`, `OperationHelp`. `operation/incoming.rs` only receives the catalogue and the receipt for the user's own change: nothing from other people is shown. `operation_view.rs` is not part of the palette (it is the assistant's usage panel). The palette has no Laboratory case of its own; `operation/tests.rs` has seven plain tests.

The palette and the Operation Sand are one control. The palette is opened over the canvas by a shortcut; the Sand is placed on the canvas from the Sand store (OP35–OP38).

**Opening**

| # | Behaviour |
| --- | --- |
| OP1 | "Open Operation" (default `Ctrl+K`, scope "Interface") opens the palette while Lince has the keyboard. It works even while a text field has the keyboard, because the chord has a modifier |
| OP2 | "Open desktop Operation" (default `Mod+P`, scope "Canvas and desktop") opens the same palette from anywhere in the Park session. It works even while a program has the keyboard or has inhibited shortcuts; lock and log out are the only other commands that still work then |
| OP3 | Both can be rebound in the shortcut editor |
| OP4 | Only one palette is open at a time: opening it again while it is open just gives its field the keyboard back |
| OP5 | It is centred horizontally near the top of the canvas (a margin of 10 % of the canvas width). It sits above the canvas, the Edit panel, notifications and the corner controls; tooltips and the deletion dialog draw above it. It has no title and no buttons |
| OP6 | The field is 520 × 40 px (at most 94 % of the canvas width), one line, on the surface colour, and has the keyboard at once. Accessible name: "Operation: enter @slug or /command" |
| OP7 | The field carries a help text with these lines: "Operation reference", "@slug: set a Record’s quantity to zero.", "/: find commands.", "Up / Down: choose a suggestion.", "Tab or click: complete the input.", "Enter: send the operation.", "Escape: leave Operation.", "/help: open keyboard shortcuts and the interaction reference." It shows only through the info mark when the tooltip setting is on (TT5–TT7), so never by default |
| OP8 | Keys that arrive together with the shortcut, in the same frame, still go to what had the keyboard before; the palette only gets keys once it exists. **changed** |

**The catalogue**

| # | Behaviour |
| --- | --- |
| OP9 | `@` suggestions come from a catalogue of every Record's slug and title. The title is the Record's head; a Record without a head shows its slug. Records without a slug are left out, and a leading "@" in a stored slug is ignored |
| OP10 | The catalogue is live: Records created, renamed or deleted elsewhere change the suggestions while the palette is open. The highlighted suggestion and the list's scroll position are kept |
| OP11 | It is loaded when Lince connects to its Cell and stays live from then on, so it is usually ready when the palette opens. **changed** |
| OP12 | Until it has loaded, typing `@…` shows "Loading Records…". If the Records cannot be loaded, or the connection is lost, the error shows instead (for example "Could not request Records: …") and the catalogue is emptied |

**Suggestions**

| # | Behaviour |
| --- | --- |
| OP13 | `@` plus a prefix gives up to six Records whose slug starts with it (case-sensitive), in slug order; `@` alone gives the first six. A row reads "@slug — Title" |
| OP14 | `/` plus a prefix gives the four commands — "/help — Open keyboard shortcuts and the interaction reference", "/store — Open the Sand store", "/workspaces — Open workspaces", "/park — Open Park status and controls" — and then each of the 102 desktop commands whose path starts with the text, in the shortcut list's order (e.g. `/edit`, `/view/overview`, `/item/width`, `/workspace/1`, `/launch/terminal`, `/hardware/volume-up`, `/capture/screen`, `/session/lock`, `/operation`). There is no limit on how many are shown |
| OP15 | A desktop command's row reads "/path — Label · binding", e.g. "/launch/terminal — Open the chosen terminal · Mod+N". A command with no binding shows "Unbound"; a key whose symbol differs on the keyboard layout shows as e.g. "Mod+Shift+Semicolon (Ç; physical Semicolon)" |
| OP16 | Its accessible name and tooltip also give the scope ("Interface", "3D canvas", "Canvas and desktop", "Park session"), the reason it cannot run now (e.g. "This command requires a Park session.") and "On" or "Off" for windowed fullscreen. The visible row never shows the reason. Rows follow changes to bindings and availability as they happen, keeping their scroll position |
| OP17 | Text that starts with neither `@` nor `/` gets no suggestions. Leading and trailing spaces are ignored, both for suggestions and for Enter |
| OP18 | Suggestions and the status line appear in a panel just below the field: as wide as the field, at most 280 px tall, scrolling, with a 1 px accent border. It shows only while the palette has the keyboard and has something to show |
| OP19 | The highlighted row starts with "› " and is kept scrolled into view; screen readers see it as selected. Rows are named "@slug — Title" or "/path — description" |

**Choosing and completing**

| # | Behaviour |
| --- | --- |
| OP20 | `Up` and `Down` move the highlight and wrap around at both ends. When the text changes, the highlight goes back to the first row; when only the catalogue or the bindings change, it stays on the same suggestion if that suggestion is still there |
| OP21 | `Tab` replaces the text with the highlighted suggestion (e.g. "@apricot", "/help") and puts the cursor at the end. A click on a row does the same for that row and gives the field the keyboard back. Neither runs anything |
| OP22 | Enter acts on the text as typed, not on the highlighted row: "/he" with "/help" highlighted is refused |
| OP23 | `Enter`, `Tab`, `Up`, `Down` and `Escape` act only without modifiers and do not repeat when held. They do nothing while an input method is composing or typed text is still being applied |

**Enter**

| # | Behaviour |
| --- | --- |
| OP24 | `/help`, `/store`, `/workspaces` and `/park` close the palette and open Edit mode on, in order: the Shortcuts tab (keyboard shortcuts and the interaction reference), the Sand store, Workspaces, and Park ("Session status, sharing and desktop automation. Desktop settings are in Customization.") |
| OP25 | A desktop command's path: if the command can run now, the palette closes and the command runs as its shortcut would. If it cannot, the palette stays open, keeps the text and the keyboard, and shows the reason in the status line (e.g. "This command requires a Park session.", "No eligible item is available in this workspace.", "Focus an item before using this command.", "The workspace is not ready."). The reason clears when the situation or the bindings change |
| OP26 | The exact `@slug` of a Record in the loaded catalogue sets that Record's quantity to exactly 0 and changes nothing else. The status reads "Setting quantity to zero…". The palette stays open and keeps the text. **changed** |
| OP27 | Then either "@slug: quantity set to zero.", followed by any backend warnings joined by "; ", or "Change not confirmed: " followed by the backend's or the connection's error (e.g. "Change not confirmed: Disconnected"). **changed** |
| OP28 | If the change cannot be sent: "No Cell connection", "The Cell is busy or disconnected. Retry when it is available.", "Changes are unavailable in the Laboratory", or, inside a lesson, "The sample Cell is disconnected." |
| OP29 | One change at a time: Enter does nothing while a change is waiting, and typing meanwhile does not replace the waiting message. **changed** |
| OP30 | Anything else — unknown text, a slug not in the catalogue, or any `@slug` before the catalogue has loaded — gives "Enter an exact @slug or /command. Tab completes a suggestion." |
| OP31 | Non-empty text with no suggestion shows "No matches. Enter an exact @slug or /command."; empty text shows no message. A message or result stays until the text changes |

**Closing**

| # | Behaviour |
| --- | --- |
| OP32 | `Escape` anywhere in the palette closes it, and so does running a command. There is no close button |
| OP33 | The keyboard goes back to what had it before; if that is gone, nothing has the keyboard. **changed** |
| OP34 | Nothing is kept: the next palette starts empty |

**The Operation Sand**

| # | Behaviour |
| --- | --- |
| OP35 | The Sand store offers "Operation" — "Run commands or set a Record quantity to zero by slug." — with a preview showing "@record". Once placed, it is a 520 × 40 canvas item with the same field, help text, suggestions, keys and messages |
| OP36 | It stays on the canvas when a command runs: `Escape` or running a command only releases the keyboard. Its panel shows only while it has the keyboard |
| OP37 | It is saved and restored with the workspace, but the typed text is not saved |
| OP38 | Inside a tutorial lesson it works on the lesson's own sample Cell, with that Cell's Records and changes, never the user's |

**The rest**

| # | Behaviour |
| --- | --- |
| OP39 | Tutorial chapter "Operation Sand", step "Activate a sample operation": "Activate the sample operation to set the prepared note's quantity to zero. Wait for the Cell to confirm the change. An Operation provides a short action; saved Commands and their execution history are introduced separately." The step places an Operation Sand holding "@instinct-note" and is done when that change is confirmed. Handbook page: "Configure a sample button to set its prepared Record quantity to zero, activate it and wait for confirmation. Commands are covered later. A button has the same permissions as its ordinary action." |
| OP40 | Translated (English, Portuguese): "Open Operation", "Open desktop Operation", the store's "Operation" and its description, and the desktop commands' labels. English only: everything else in the palette |
| OP41 | Absent: search by title or body, fuzzy matching, a history of operations, setting any quantity other than zero, operations made by other people |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| OP8 | keys that arrive with the shortcut go to what had the keyboard before | the palette gets the keyboard at the shortcut itself; every later key goes to it, in order, even before it is built. No key is lost and none goes elsewhere | **changed** (`05d` §7, `05ac` §2) |
| OP11, OP12 | the catalogue is the interface's Records subscription, live from start-up | one keys-only subscription of slug and title, opened with the palette and kept live while it is open; each key filters it locally, with no query per key. "Loading Records…" can show right after opening, and keys typed meanwhile are kept | **changed** (`05ac` §2, `05k` "Operation palette") |
| OP26, OP27, OP29 | the quantity changes only once the backend has answered; "Setting quantity to zero…"; one change at a time | the quantity reads 0 everywhere at once and the receipt confirms it; the result line follows the receipt. A refusal brings the old value back with "Change not confirmed: …". Changes may overlap, so OP29's waiting rule goes | **changed** (`05f` §8; as the Todo, `05ah` lines 28–29) |
| OP33 | the keyboard returns to what had it inside Lince | the same; and if that was a program, the keys typed while the palette closed are delivered to it, in order | **changed** (`05d` §7, `05ac` §2) |

The `/` list holds the four commands and the 102 desktop commands (the design's "four commands" is
read as the four plus the shortcut table's commands, DECISIONS.md). Their labels, bindings, refusal
reasons and execution come from the shortcut table and the Stage's command handling; the palette
lists and runs them. The bindings, handing the keyboard to the palette and back (OP8, OP33) are the
Stage's.

---

## TT. Tooltips

Sources: `native/icons.rs` (ten Laboratory cases), `icons/info.rs`, `native/time_limit.rs` (three Laboratory cases). The places that give buttons a tooltip of their own: `canvas_controls/ordering.rs`, `canvas_item.rs`, `frequency_castle/ui.rs`, `karma_castle/ui.rs`. Also `edit_mode.rs` (the icon-only Edit panel controls), `laboratory/workspace.rs` (timers paused) and `presentation-models/src/tokens.rs` ("Tooltip width", "Tooltip roundness"). The tooltip setting has no label and no i18n key, and is not stored anywhere. Laboratory cases: `icons_share_one_atlas_and_style_changes_reuse_the_glyph`, `atlas_contains_every_icon_and_straight_alpha_for_tinting`, `edit_tab_icons_have_distinct_visible_glyphs`, `keyboard_labels_show_and_hide_without_intercepting_pointer_input`, `hover_events_show_a_square_timeout_without_reopening_and_reenter_reuses_it`, `info_icons_preserve_duplicate_labels_and_follow_dynamic_help`, `tooltips_are_centered_above_the_button_at_display_scale`, `info_icons_reserve_space_once_and_restore_it_when_help_is_removed`, `clicking_info_does_not_press_or_activate_the_parent_button`, `inline_help_keeps_its_size_and_works_without_automatic_help_icons`; in `time_limit.rs`: `idle_window_wakes_once_and_hides_the_square_at_its_deadline`, `quiet_frames_do_not_extend_deadlines_and_expired_squares_stay_hidden`, `hiding_removing_and_reshowing_cancel_or_replace_the_old_deadline`; in `canvas_item.rs`: `grouped_sand_controls_have_distinct_icons_and_direct_tooltips`.

**Names of icon-only buttons**

| # | Behaviour |
| --- | --- |
| TT1 | Every icon-only button is named by its label: the same text is its accessible name and its tooltip text, and a new label changes both |
| TT2 | Some icon-only buttons show their name as a tooltip on hover, or when they get the keyboard by keyboard navigation while focus is shown (not when a click focuses them): the canvas corner toolbars, the selected item's control strip in Edit mode, and the Frequency and Karma Castles (including Karma's three column explanations). Every other icon-only button shows no name on hover. That includes the Edit panel's tabs and controls (e.g. "Remove {workspace}", "Restore {workspace}", "Move workspace to Trash"), the Protein Area, the Kanban, the Time Castle's "Clock controls" and the notification buttons. Screen readers get the name, and it appears only through an info mark when the tooltip setting is on. **changed** |
| TT3 | The buttons in TT2 that show their name work with the tooltip setting on or off; they add no mark and take no extra space |

**Other controls, and the tooltip setting**

| # | Behaviour |
| --- | --- |
| TT4 | Other controls can carry a tooltip text: text buttons repeat their label, the Operation field holds its help, Operation suggestions hold their full description, and status lines hold their full message. It shows only when the tooltip setting is on |
| TT5 | The setting is off by default. Nothing in the interface turns it on and it is not saved, so users never see it |
| TT6 | With the setting on, each such control gets an info mark: a 16 × 16 px info icon, vertically centred. Inside a control, the mark sits 2 px from its right edge; the control grows 20 px wider when its width is fixed, and its right padding grows by 20 px. Beside an icon button, the mark sits 18 px past its right edge, with 20 px of margin reserved |
| TT7 | Hovering the mark shows the text; hovering the control does not. The mark is a button in the Tab order named "Info: {text}", and reaching it by keyboard shows the text. Pressing it does not press or activate its control |
| TT8 | The mark follows the text as it changes. An emptied or removed text takes the mark away and gives the space back; when the text returns, so does the mark. Turning the setting off removes every mark and restores every layout |

**Showing and hiding**

| # | Behaviour |
| --- | --- |
| TT9 | One tooltip at a time on a canvas; the latest hover or keyboard focus wins |
| TT10 | It appears at once, with no hover delay, already in its place. It never takes the pointer (clicks pass through it) and draws above the canvas, the panels and the Operation palette |
| TT11 | It hides when the pointer leaves the mark or button, when the keyboard leaves it, when its text becomes empty, or when its control goes away or is hidden |
| TT12 | The tooltips of info marks, the item control strip and the Castles' buttons hide 10 s after appearing, even while still hovered. They come back only after the pointer, or the keyboard, leaves and returns. Idle time does not extend the 10 s; a change of text or position while shown starts the 10 s again |
| TT13 | The tooltips of the corner toolbars' buttons (anchored) never time out. They hide when their button is pressed or scrolled out of view |
| TT14 | Pressing any other button leaves its tooltip up. **changed** |
| TT15 | While a Laboratory run is open, the 10 s are paused; they continue after it closes |

**Look and placement**

| # | Behaviour |
| --- | --- |
| TT16 | 14 px text that wraps; ink text on the surface colour, a 1 px accent border, 8 px padding. Corner radius is "Tooltip roundness" (4 px by default, 0–32) and maximum width is "Tooltip width" (280 px by default, 120–800); both are theme settings |
| TT17 | Centred on the control as it appears on screen (canvas zoom, the 3D view and display scale included), and kept 4 px inside the canvas's left and right edges |
| TT18 | Placed 8 px above the control. If that would bring it within 4 px of the top, it goes 8 px below the control instead, kept 4 px above the bottom. Anchored tooltips never go below: they stay above, kept 4 px inside the view |
| TT19 | It keeps its size whatever the canvas zoom |

**The rest**

| # | Behaviour |
| --- | --- |
| TT20 | The text is the control's own, translated where the label is; the "Info: " prefix is English only |
| TT21 | Absent: a hover delay, rich content, a duration per control (every timed tooltip lasts 10 s) |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| TT2 | only the corner toolbars, the item control strip and the Frequency and Karma Castles show their icon-only buttons' names on hover or focus; all other names appear only through an info mark users cannot turn on | every icon-only button shows its name on hover or keyboard focus, with the timing of TT12–TT13 | **changed** (`05ac` §5, `01` §10.2) |
| TT14 | only an anchored tooltip hides when its button is pressed | every tooltip hides on activation, on leaving, or after 10 s unless anchored | **changed** (`05ac` §5, the "Hiding" row) |

Placing the tooltip and the 10-second timer (TT12, TT17–TT18) are the Stage's; the tooltip's rows
are the tooltip element's.

---

## CF. Confirmations

Sources: `native/deletion.rs` and its three tests; `canvas_item.rs` (the Delete control and what can be deleted; three Laboratory cases) and `canvas_selection.rs`; `shortcuts.rs` and `shortcuts/model.rs` (the Delete key); `area_panel.rs` (one Laboratory case), `sand_store.rs` and `protein_castle.rs` (other ways to ask); `ide.rs`, `layout/desktop.rs` and `area_mutation.rs` (what removal does); `store/src/config.rs`, `store/tests/deletion_confirmations.rs` and `cell/src/lib.rs` (the settings); `edit_mode.rs` (the General tab, and the Workspaces tab with removal, trash and retention; two Laboratory cases); `workspace.rs` (trash, restore, purge; two Laboratory cases); `instinct/practice.rs`; `protein_area/rows.rs` and `thread_castle/message_view.rs` (deleting Records). i18n keys: `ShortcutDeleteSand`, `LessRetention`, `MoreRetention`, `TrashWorkspace`, `KeepWorkspace`. The dialog's own words are not translated. Laboratory cases: `sand_and_area_controls_delete_through_the_same_action`, `mixed_selection_shares_deletion_but_keeps_screen_pinning_on_sands`, `area_deletion_respects_edit_mode_and_workspace_ownership`, `area_editor_selection_replaces_sand_selection_for_keyboard_deletion`, `removing_workspace_keeps_sands_in_trash_without_touching_other_boxes`, `trashed_workspaces_restore_drafts_cameras_and_retention_after_restart`, `workspace_and_store_controls_work_with_filtering_and_default_content`, `workspace_rows_keep_delete_icons_with_their_workspace`.

**Asking to delete canvas items**

| # | Behaviour |
| --- | --- |
| CF1 | The `Delete` key ("Delete selected Sands or Castles", scope "Interface", can be rebound) asks to delete the selected canvas items. With none selected, it asks for the item selected in Edit mode, together with its group. It does nothing while a text field has the keyboard |
| CF2 | The same request comes from four other places: the selected item's "Delete" control in Edit mode (the whole selection if the item is in it, otherwise the item and its group), the Area panel's "Delete Area", the Sand store's "Remove {Sand} {n}" for a Sand in this workspace, and a Protein Castle's "Remove this Castle from the workspace" |
| CF3 | Only items that can still be selected count: on the canvas, in the active workspace (or visible through a hole, a view into another workspace), shown, not temporary, and allowed by the tutorial's current step. Each counts once. If none qualify, nothing happens |
| CF4 | With "Canvas items: ask" (the default) a dialog opens; with "do not ask" the items are removed at once (CF10–CF14) |
| CF5 | One dialog at a time: a new request while it is open is ignored |

**The dialog**

| # | Behaviour |
| --- | --- |
| CF6 | The canvas behind is dimmed (black at 35 %). The dialog is a centred panel, 400 px wide (at most 95 % of the canvas), on the surface colour |
| CF7 | "Delete N canvas item(s)?" at 22 px (N is the number of items, always written "item(s)"), then "The selected items and their local contents will be removed. Records in the database are kept." at 14 px |
| CF8 | Two buttons, "Cancel" above "Delete", each at least 40 px tall and named for screen readers by their text. The keyboard starts on "Cancel", and Tab stays inside the dialog |
| CF9 | `Escape` (no modifiers) acts as "Cancel" |

**Delete**

| # | Behaviour |
| --- | --- |
| CF10 | Removes the items gathered when the dialog opened (items selected afterwards are not touched), and only if the same workspace is still active. Otherwise nothing is removed and the dialog just closes |
| CF11 | Each item is checked again, and one that can no longer be selected is skipped. An IDE Castle with unsaved files is kept and shows "Unsaved files: save them, or use Discard… before closing". A program's window is asked to close and the program decides; if Park cannot take the request, a notice says "The desktop is busy or unavailable; try the action again." |
| CF12 | An Area's pending property changes stop, and every Area that shared them shows "Property changes stopped after deletion.". A Protein Castle's running queries stop |
| CF13 | An item's own contents go with it (its texts, drafts and inner items). Records in the database are never touched |
| CF14 | Afterwards the selection is empty, Edit mode no longer shows the item, the Area editor's selection is cleared, and an Area being drawn is cancelled |
| CF15 | There is no undo, and canvas items do not go to a trash: the deletion is final. **changed** |

**Cancel, and where the keyboard goes**

| # | Behaviour |
| --- | --- |
| CF16 | "Cancel" or `Escape` closes the dialog and removes nothing |
| CF17 | After either button, the keyboard goes back to what had it before the dialog; if that is gone (or was deleted), it goes to the canvas |

**The settings**

| # | Behaviour |
| --- | --- |
| CF18 | In the Edit panel's General tab: the heading "Deletion confirmation" and two buttons, "Canvas items: ask" / "Canvas items: do not ask" and "Records: ask" / "Records: do not ask". A press switches one |
| CF19 | Both are kept in the backend's configuration, on by default and independent of each other. They are read when Lince connects to its Cell, and both count as on until then |
| CF20 | While a change is being saved, both buttons are disabled and "Saving settings…" shows. A failure shows its message ("Could not save deletion settings." or the backend's own) and the values stay as they were |
| CF21 | "Records: ask" is saved, but nothing asks before deleting a Record: "Delete this Record" in a Protein Area deletes at once, and the threads component asks its own question whatever the setting |

**Removing a workspace: the trash**

| # | Behaviour |
| --- | --- |
| CF22 | In the Edit panel's Workspaces tab, each row ends with an icon-only "Remove {name}" (×), shown only while there are two or more workspaces |
| CF23 | Pressing it asks, below the trash list: "Remove {name}? It and its Sands will stay in Trash for N days.", with two icon-only buttons, "Move workspace to Trash" (✓) and "Keep workspace" (×). The question is cleared by switching or creating a workspace, or by leaving Edit mode |
| CF24 | If the active workspace is moved to the trash, the first other workspace becomes active first. The last workspace cannot be removed |
| CF25 | In the trash, a workspace keeps its items, drafts and camera. It cannot be switched to, and its Area rules and physics do not run |
| CF26 | "Trash · kept for N days", with "Keep 1 day less" (while N is above 1) and "Keep 1 day more" (while N is below 365). The retention is 1–365 days, 10 by default, one value for the whole trash, saved with the workspaces |
| CF27 | Each trashed workspace shows "{name} · N days left" (rounded up) and an icon-only "Restore {name}" (↺). Restoring brings it back at the end of the list as the active workspace, with its items, drafts and camera |
| CF28 | After the retention period, a trashed workspace and its items are removed for good. This is checked at start-up, on every save of the workspaces, and before a restore. The workspace's Record placements are dropped; the Records themselves stay |
| CF29 | The trash, its deletion times and the retention survive restarts |
| CF30 | Leaving the tutorial without keeping its workspace moves the practice workspaces to the trash |

**The rest**

| # | Behaviour |
| --- | --- |
| CF31 | Translated (English, Portuguese): the Delete key's name, "Keep 1 day less", "Keep 1 day more", "Move workspace to Trash", "Keep workspace". English only: the dialog, the settings and the other trash texts |
| CF32 | Absent: undoing a deletion, a trash for canvas items, a confirmation before deleting a Record (CF21), `Escape` or a dialog for the workspace question |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| CF15 | no undo; a confirmed deletion is final | the removals form one undo receipt (one of the 16 kept), and undoing brings the items back; the Records were never touched | **changed** (`05ac` §6, `05h` §1) |

The deletion dialog's modal layer and its memory of the focus, gathering the selection for Delete,
and asking program windows to close (CF3, CF11) are the Stage's; the dialog's two lines and two
buttons are the dialog element's; the removals are scene operations the Program applies.

---

## EM. Edit mode and the edit panel

Sources: `native/edit_mode.rs`, `edit_mode/{panels,panels/tests,workspaces,scene,scene/library,scene/accepted,scene/bridge,scene/tests}.rs`; the pages the panel hosts: `sand_store.rs`, `sand_text_editor.rs`, `canvas_colors.rs`, `workspace_config.rs` (controls), `inspection.rs`, `inspection/preparation.rs`, `shader_effects.rs` and `shader_effects/compositor.rs` (controls), `influence_report/ui.rs`, `deletion.rs` (controls), `layout/desktop/ui.rs` (tiling button), `area_panel.rs`, `area_input.rs`, `area_drawing.rs`, `credits.rs`, `customization.rs`, `customization/sections.rs`, `topology/ui.rs` (Item controls, store placement controls), `topology/rooms/ui.rs`; the pointer: `topology/input.rs`, `topology/resizing.rs`, `canvas_resize.rs`, `canvas_pan.rs`, `canvas_selection.rs`, `topology/areas.rs`, `sand_text.rs`; the item bar: `canvas_item.rs`; the toolbar: `canvas_controls.rs`, `canvas_controls/{corner,ordering}.rs`, `icons.rs`, `icons/info.rs`, `scroll_sand.rs`; entry points and gates: `shortcuts.rs`, `shortcuts/model.rs`, `operation.rs`, `information.rs`, `kanban.rs`, `time_castle/ui.rs`, `layout/desktop.rs`, `layout/desktop/control.rs`, `layout/desktop/focus/policy.rs`, `notifications/ui.rs`, `record_extensions.rs`, `drawing.rs`, `sand_placement.rs`, `workspace.rs`, `instinct/practice.rs`; Laboratory `laboratory/interface.rs` (`edit_panel_usable_bounds`, `select_cases`), `laboratory/requirements.rs`, `laboratory/showoff.rs`; theme tokens `presentation-models/src/tokens.rs` ("Panel width", "Customization width", "Edit mode connections"); i18n keys `EditMode`, `DoneEditing`, `CloseEditMode`, `General`, `SandStore`, `Customization`, `Workspaces`, `Workspace`, `Information`, `Shortcuts`, `AreasInfluence`, `Licenses`, `AlwaysControlsOn/Off`, `EditComponent`, `SurfaceEffect`, `NewWorkspace`, `LessRetention`, `MoreRetention`, `TrashWorkspace`, `KeepWorkspace`, `Filter`, `FilterSandStore`, `InWorkspace`, `TilingOn/Off`, `ShortcutToggleEdit`, `ShortcutDesktopEdit`; handbook and lesson text in `institute/trails/Lince.lingua` (`@edit-mode`, `@step-edit-mode-open`, `@step-interface-open-edit`).

Laboratory cases: `edit_panel_usable_bounds` (requirement `edit-panel-geometry`); in `edit_mode.rs`: `panel_anchor_stays_visible_beside_a_leftmost_edit_button_and_reserved_bars`, `all_edit_panel_tabs_activate_render_and_reopen`, `store_cards_have_inert_content_previews_and_all_tabs_have_bottom_space`, `selected_tabs_preserve_content_and_scroll`, `store_credits_only_appear_in_tabs_and_reselection_keeps_filter`, `general_settings_are_separate_and_tab_entities_survive_navigation`, `workspace_name_saves_from_its_row_and_pointer_focus_has_no_outline`, `edit_button_emits_one_scoped_event_and_close_restores_focus`, `canvas_colors_save_valid_fields_and_stay_with_their_workspace`, `text_properties_save_while_typing_without_replacing_the_focused_editor`, `workspace_and_store_controls_work_with_filtering_and_default_content`, `workspace_rows_keep_delete_icons_with_their_workspace`. Related: `editing_keeps_edit_pinned_and_other_controls_scrollable` (toolbar); the item bar's `controls_stay_outside_the_sand_near_the_clicked_edge`, `menu_uses_the_whole_group_and_keeps_the_click_anchor_when_it_moves`; resizing's `resizing_scaled_sands_keeps_the_visible_opposite_edge_fixed`, `regular_areas_keep_proportions_and_opposite_edges_at_every_zoom`, `resize_hotspots_show_the_matching_cursor_on_every_side_and_corner`, `every_edge_and_corner_keeps_the_opposite_side_fixed_at_each_zoom`, `resize_limits_do_not_flip_or_lose_pointer_alignment`; inspection's seven cases; `color_input_accepts_short_and_full_hex_without_panicking_on_unicode`, `freehand_sampling_keeps_endpoints_and_closes_with_a_straight_edge`.

**The Edit button**

| # | Behaviour |
| --- | --- |
| EM1 | Every canvas has an Edit button pinned at the left end of its bottom-left toolbar; the toolbar's other controls scroll sideways after it. It is icon-only (a paintbrush), 40 px square. Its tooltip (shown on hover or keyboard focus) and its accessible name are "Edit mode" while off and "Done editing" while on |
| EM2 | While edit mode is on, the toolbar stays visible. Otherwise it shows on hover, on keyboard focus or with "Always show controls", and hides 1 s after the pointer leaves |
| EM3 | Edit mode belongs to one canvas. Each canvas has its own button, panel and state; turning it on in one canvas leaves the others as they are |
| EM4 | Edit mode is off whenever Lince starts. It is not saved |

**Entering and leaving**

| # | Behaviour |
| --- | --- |
| EM5 | The Edit button toggles it. "Toggle edit mode" is Alt+E (scope "Interface", while Lince has the keyboard). It works inside text fields because it has a modifier; a binding without Ctrl, Alt or Super is ignored while typing. "Toggle desktop edit mode" is Mod+E (scope "Canvas and desktop"); Mod is Super unless set to Alt. With Mod set to Alt, "Toggle edit mode" is "Unbound" by default. Both can be rebound in Shortcuts |
| EM6 | "Close edit mode" is an icon-only close button at the top right of the panel's tab strip |
| EM7 | Escape (no modifiers) steps back one level. It clears the canvas selection; if an Area drawing tool is active it cancels the tool and stays in edit mode. Otherwise, if an item is selected or under the pointer, it lets go of that item, which stays released until the pointer reaches another. Only when nothing is left does it close edit mode |
| EM8 | Other ways in, each opening the panel at a page: the Operation commands "/help" (Shortcuts), "/store" (Sand store), "/workspaces" (Workspaces) and "/park" (Park); "Open Information" (Information); the item bar's "Configure this area and its behaviors" and a Kanban column's "Configure this column and all its behaviors" (Areas, with that Area selected); a Time Castle's or Fiote's Customize (Customization, scoped to it); "Configure Park in Customization"; the tutorial |
| EM9 | Opening edit mode closes the notifications panel, shows the edit panel at once in place (it does not slide) and moves keyboard focus to the "General" tab button. Opening the notifications panel closes edit mode |
| EM10 | Closing hides the panel and returns keyboard focus to the Edit button. It also cancels an Area drawing tool, drops a pending workspace-removal question and ends an open Protein presentation-editing session |
| EM11 | Adding a Drawing or one of the Record-extension castles from the store closes edit mode once it is placed. Every other store item leaves edit mode open |
| EM12 | While edit mode is on, desktop automation is refused. The catalogue shows "Finish the current dialog or input interaction." and a command gets "Finish the current dialog, key capture or management gesture before using desktop automation." Focus-follows-pointer is suspended |
| EM13 | The panel's actions do nothing while edit mode is off. Several editors elsewhere act only while it is on: grouping, layer ordering and pinning; Room placement ("Open Edit mode to change room placement.", "Open Edit mode to add a room proxy."); custom-castle library actions; the floor editor; physical-workspace setup; hand-camera dragging of free items; the layout panel. Area, Protein-filter and relation-style editing also need the Areas tab open |

**On the canvas while editing**

| # | Behaviour |
| --- | --- |
| EM14 | Text areas inside Sands show a 1 px outline. They have none outside edit mode |
| EM15 | In the flat view every Area of the open workspace is outlined, with the label "{name} · {kind}", where the kind is "Sound", "Sorting", "Immunity", "Size", "No force", "Attract" or "Repel". The selected Area's outline is thicker, and each item it pulls shows a 40 px force arrow |
| EM16 | Shown only while editing: a Kanban board's source Area; the behaviour summaries of that source and of its column Areas; floor effects; the selected Area's reach preview. The hovered Area is drawn fully opaque and the others at half |
| EM17 | The item action bar and the "Item controls" panel appear for the selected item (both described below) |

**Pointer: select, move, resize**

| # | Behaviour |
| --- | --- |
| EM18 | A left or right press on an item selects it and the rest of its group. Pressing an item already in the selection keeps the whole selection, so the drag that follows moves all of it. Keyboard focus moves to the canvas unless the press lands on editable text |
| EM19 | A left press on an item's body moves it from the press, with its companions: the selection if the item is in it, otherwise its group. A companion pinned to the screen moves in screen terms. Outside edit mode a left press goes to the item's content |
| EM20 | The edge and corner zone is 12 px, or a quarter of the item's on-screen size when that is smaller. In the zone the cursor becomes a resize arrow (left–right, up–down or one of the diagonals), and dragging resizes the item with the opposite edge fixed. Companions are scaled by the same factors, both their sizes and their distances. No handles are drawn, and the content is laid out in the same frame. **changed**: handles are drawn, and the content may follow a moment later (`05k`, `05m` §10, `05al` §6) |
| EM21 | A resize keeps each side between 80 and 100,000 units. Square and circle Areas stay square; drawn Areas stretch freely. Escape cancels a resize and puts every companion back. A resize stops if edit mode is turned off or the item's workspace stops being shown; the pointer leaving the window ends it where it is |
| EM22 | A task card, or a card attached to a Time Castle, still waits for 5 px of travel. Then a task card starts a Kanban drag and an attached card moves. An attached card is never resized. **changed**: in edit mode these cards move and resize like any other item (`05d` §3) |
| EM23 | The same in both modes: a right press moves an item, cancelling its content's press and clearing focus; a press on the background pans (rotates the view in 3D); Ctrl + right press selects, or draws a selection rectangle; tiled items are not moved or resized; Mod + left drag moves and Mod + right drag resizes; items the tutorial forbids cannot be pressed |
| EM24 | The wheel over an item goes to the item, which scrolls if it can. In both modes it zooms only over uncovered background. Over the panel it scrolls the panel and never reaches the canvas. **changed**: over an item in edit mode it zooms the canvas (`05u` #19) |
| EM25 | Moves and resizes take effect at once and are saved with the workspace. They cannot be undone. **changed**: each move or resize is one undo step (`05al` §5–6) |

**The item action bar**

| # | Behaviour |
| --- | --- |
| EM26 | In edit mode a bar of icon buttons sits next to the selected item, spanning its whole group. With "Hover: on" and nothing selected, it follows the hovered item instead. It appears only for items that can be selected |
| EM27 | The bar goes above, below, left or right of the item, 8 px away, never over it, and inside the canvas with 8 px to spare. It takes the side that fits best, nearest the clicked point, keeps that point when the item moves, and stays while the pointer travels from the item to the bar |
| EM28 | Buttons, whose names show on hover or focus: "Layout: size, growth, scrolling and parent"; for Areas, "Configure Protein" (Protein Areas only) and "Configure this area and its behaviors"; "Record properties"; for other items, "Pin to screen" / "Unpin from screen" (not offered on an unpinned item linked to a layout), "Bring to front", "Bring forward", "Send backward", "Send to back"; "Delete"; when they apply, "Ungroup this component", "Group selected Sands" and "Ungroup Sands"; for other items, "Date events stay in this group. Click to let them leave." / "Date events can leave this group. Click to keep them inside." |
| EM29 | Refusals: "Place every Sand under the same room parent before grouping."; "Unpin Sands from the screen before grouping them in space."; "Room placements use world coordinates and cannot be pinned to the screen."; "Use the acting Actor's Workspace Sync to edit this hosted placement." "Delete" goes through the deletion confirmation |

**The panel**

| # | Behaviour |
| --- | --- |
| EM30 | A panel with a small title "Edit" (tooltip "Drag to move this panel on the screen"), the surface background, a 1 px accent border and 16 px of padding |
| EM31 | It starts flush with the left edge of the usable area, which is the output minus other programs' bars. It runs from the top of that area to 8 px above the Edit button, or to the bottom of the area when the gap above the button is 32 px or less. It is never taller than the usable area |
| EM32 | Its width is the theme's "Panel width" (420 px by default, adjustable 280–1,200), at most the usable width. On the Customization tab it is the "Customization width" (720 px, 360–1,600). While "Item controls" is shown and neither panel has been dragged, the two share the width with at least 12 px between them: each keeps its width if both fit, otherwise they shrink in proportion |
| EM33 | Dragging the title moves the panel anywhere inside the usable area. Its top stays at least 56 px above the bottom limit, and it reaches down to that limit. The position is remembered per canvas until Lince closes |
| EM34 | The panel lies over the canvas. The canvas, tiled windows and camera-follow are not moved or resized for it. **changed**: the usable rectangle that tiling and camera-follow use shrinks by the panel's width; the viewport is still not resized (`05ac` §1, `05m` §11) |
| EM35 | It scrolls vertically, and the wheel scrolls it within its bounds. The scrollbar is 6 px wide with an accent thumb of at least 24 px, named "Scroll content", tooltip "Drag to scroll; arrow keys, Page Up/Down, Home and End"; it hides when everything fits. Every page ends with 16 px of empty space |
| EM36 | Clicks in the panel never select or inspect canvas items, and inspection overlays leave it out. It is drawn above the toolbar and the item bar; the notifications panel is drawn above it |

**The tabs**

| # | Behaviour |
| --- | --- |
| EM37 | The tabs are icon-only, each with its own icon, in this order: "General", "Sand store", "Customization", "Workspaces", "Information", "Shortcuts", "Park", "Areas of influence", "Licenses and credits", then "Close edit mode". Their names are accessible names. A visible name appears only as an info-mark tooltip when the tooltip setting is on, and nothing in the product turns that setting on |
| EM38 | The strip is one row high (40 px) and clips the rest. While it is hovered, or while a tab has visible keyboard focus, it opens to show every row. 48 px stay free on its right for Close. It scrolls away with the page |
| EM39 | The first opening shows the Workspaces page, with focus on the "General" tab. Later openings show the page last used, except Licenses. **changed**: the first opening builds and shows General (`05ac` §1) |
| EM40 | Choosing the tab already shown changes nothing: content, scroll and typed text stay. Choosing another tab rebuilds the page from scratch, back at its top. Most of the panel's own buttons do the same: workspace, store, text-page and Area actions, Physics, "Always show controls". The button used is replaced, so keyboard focus does not stay on it; focus on a tab does stay, because the strip is kept. The scene inspector's buttons rebuild only its own section. Leaving Areas cancels a drawing tool. **changed**: a tab is built the first time it is chosen and kept while the panel is open, and for 2 s after leaving Edit (`05ac` §1, `05k`) |
| EM41 | Page headings: "General", "Sand store", "Customization", "Workspace", "Information", "Shortcuts", "Park", "Areas", "Licenses and credits" |

**Tab: General**

| # | Behaviour |
| --- | --- |
| EM42 | "Always show controls: Off" / "Always show controls: On" keeps the toolbar visible. It is saved with the canvas, for all its workspaces |
| EM43 | "Physics", then "On" / "Off" (tooltip "Toggle physics in the open workspace. Turning it off keeps every Sand in place."). It is saved in the open workspace's settings file, `workspaces/{id}/workspace.toml`. "Reload workspace settings from {path}" is icon-only. After a failure, "Settings error" appears, with the tooltip "Physics is off and rules are paused. Could not read {path}: {error}" or "Physics is off and rules are paused. Could not save workspace settings: {error}" |
| EM44 | "Tiling on" / "Tiling off" toggles tiling for the open workspace |
| EM45 | Inspection toggles: "Click: off", "Hover: off", "Groups: off", "Events: off", "Hidden: off", each switching to "…: on". All are off at start and not saved. They draw only while editing, in the "Edit mode connections" colour. Click: a click inspects the item under it, outlining its castle family and drawing its connections; turning Click off drops the inspected item. Hover: the item under the pointer is inspected. Groups: every visible Sand is outlined. Events: every connection is drawn as a line labelled with its trigger, such as "… Clicked". Hidden: hidden Sands are outlined with a "Hidden: …" preview of their text (up to 160 characters, or "Hidden Sand" when there is no text), and tooltips are labelled "Tooltip: …" |
| EM46 | "Shader effects: On" / "Off" and "Shader reduced motion: Off" / "On". Then "Window and canvas appearance" with the note "These settings apply to Lince items and, in Park, application windows. Enter or leaving a field applies its value; Escape restores it. Save the workspace to keep changes." It has three fields: "Shadow radius (0–32 logical units)", "Background blur radius (0–24 logical units)" and "Appearance fade (0–200 milliseconds)". Their errors are "Enter a finite radius from 0 to 32.", "Enter a finite radius from 0 to 24." and "Enter a whole number of milliseconds from 0 to 200." |
| EM47 | With an item selected: "Edit native component" and "Sand surface effect…" |
| EM48 | "Rules affecting a Sand", with the note "Click a Sand in edit mode. This explanation stays available while you adjust its Areas. Pauses stop Area effects, sounds and boundary changes. Submitted Record changes may still finish." and the placeholder "Select a Sand to inspect its evaluated rules." |
| EM49 | "Deletion confirmation": "Canvas items: ask" / "Canvas items: do not ask" and "Records: ask" / "Records: do not ask". While saving, both are disabled and "Saving settings…" shows. A failure is shown below them |

**Tab: Workspaces**

| # | Behaviour |
| --- | --- |
| EM50 | The page starts with "Scene document" (described in the next group). Then comes the heading "Workspace" with "New workspace" (icon-only, plus), which creates "Workspace {id}" and switches to it |
| EM51 | One row per workspace, in workspace order. The row shows the workspace's number ("·" if it has none) and its name: the open workspace's name is a one-line field of up to 80 characters; the others are buttons that switch to them, with wrapping text. With more than one workspace, each row ends with "Remove {name}" (icon-only, close). The name field has no accessible name. **changed**: every control has a role and a name (`05ac` §10) |
| EM52 | Typing renames at once, trimmed. A blank name, a name over 80 characters, or text still being composed or pasted is not applied. A switch made elsewhere first saves the typed name to its workspace, then rebuilds the list. Reordering workspaces moves and renumbers the rows without losing the typed text, caret, focus or scroll |
| EM53 | In Park, creating and switching are sent to Park. When Park cannot take them: "Park is busy; try creating the workspace again." / "Park is busy; try switching the workspace again." |
| EM54 | "Remove {name}" asks, at the end of the page: "Remove {name}? It and its Sands will stay in Trash for {N} days.", with "Move workspace to Trash" (icon-only, check) and "Keep workspace" (icon-only, close). Removing the open workspace first switches to another. The last workspace cannot be removed. Creating or switching a workspace, or leaving edit mode, drops the question |
| EM55 | "Trash · kept for {N} days", with "Keep 1 day less" (while N > 1) and "Keep 1 day more" (while N < 365). The range is 1–365 days, 10 by default, and it is saved |
| EM56 | Each trashed workspace shows "{name} · {days} days left" (rounded up) and "Restore {name}" (icon-only), which brings it back with its Sands at the end of the list and switches to it. A workspace past its retention time is removed for good, with its items |

**Scene document (on the Workspaces page)**

| # | Behaviour |
| --- | --- |
| EM57 | Collapsed, it is a button "Scene document". Open, it shows: the heading "Scene document"; "Close scene inspector", which keeps the draft; the field "Scene directory" (default `scene.workspace` beside the workspace's settings file); "New scene" and, in the showoff, "Try the bracket example", both only when there are no unsaved edits; "Open directory", or "Discard scene edits and open directory" when there are unsaved edits; then a status line |
| EM58 | With a scene open: "Save scene", "Save to a new directory", "Accepted edits and measurements" (once saved), "Definition library", "Undo scene edit" / "Redo scene edit" (up to 16 steps), then "Parts and placements" with the field "New part name" and "Create part and place it". Each part shows its name and one button per placement, "Placement {slot}" or "Selected {slot}" |
| EM59 | For the selected placement: "Selected placement"; details "Root …", "Slot …", "Definition …", "Source document …", "Revision …", "Local origin element …"; "Place another copy of this part"; either "Canvas placement {placement} in Room {room}" or "Link selected Room member to this placement"; fields "X (m)", "Y (m)", "Z (m)", "Record UID (optional)"; "Apply to selected placement" |
| EM60 | Messages: "Enter a scene directory.", "New scene. Add a part, then save.", "Opened the published scene.", "Opened the scene. Canvas binding unavailable: {reason}", "Opened the scene. Saved measurement unavailable: {reason}", "Use Save to a new directory for another location.", "Create or open a scene first.", "Saved the scene.", "Editing this placement.", "Placement is unavailable.", "Unsaved scene edit.", "Select a placement.", "Missing part name.", "No scene edit to restore.", "Restored the scene edit.", "Drag the Bracket and undo. Save the scene, then open Accepted edits and measurements to try recovering a lost reply.", "Open the model workbench in the showoff workspace." If the file changed elsewhere, saving reports a revision conflict and keeps the draft |
| EM61 | Linking needs exactly one selected canvas item that is a direct, local, ungrouped member of a valid Room, with a saved identity and the same Record. Otherwise: "Select one existing canvas item that is a direct Room member.", "This scene already has a canvas binding.", "Join the selected canvas item to a Room first.", "The item needs a saved placement identity.", "Select a direct member of a valid Room in this workspace.", "The scene bridge needs a local, ungrouped Room member.", "The selected placement and canvas item have different Record bindings.", "The selected item has two different Record bindings.", "Linked canvas placement is missing from this workspace.", "Canvas identity is ambiguous in this workspace.", "The canvas Record binding differs from the linked placement.", "The model position exceeds the canvas range." |
| EM62 | Once linked, dragging the item in edit mode records a scene edit ("Moved the linked canvas placement."). Escape, an interrupted pointer or a newer change cancels the drag ("Canvas drag cancelled or superseded."). Selecting the item selects its placement; Apply and Undo move the item |
| EM63 | "Accepted edits and measurements" / "Close accepted edits" shows: the last receipt ("Local operator" or "Fiote {agent} · thread {thread}", then the effect, the request, "Slot …", "Accepted …"); a measurement ("Distance from origin: {m} m", "Generation …", "Source …"); the field "Request UID"; "Find accepted receipt"; "Recover last accepted receipt"; "Retry the same request" after an interrupted reply. With a saved draft and a selected placement: "Publish placement coordinates", "Publish another copy", "Undo the accepted edit", "Measure distance from origin", and in the showoff "Publish a copy and interrupt its reply" and "Hold a distance measurement". With a measurement held: "Finish the held measurement" and "Cancel the held measurement". With unsaved edits: "Save the draft to publish another operation." |
| EM64 | Its messages: "Published edits return a durable receipt.", "Recovered the stored receipt.", "Published the scene edit and stored its receipt.", "Reply interrupted after publication. Retry the same request to recover {id}.", "Recovered the original receipt.", "Measured distance from the scene origin: {d} m.", "Measurement held. Run a newer measurement or edit the placement, then finish this one.", "Discarded the late measurement. Its captured generation is obsolete.", "Cancelled the held measurement.", "Save the scene before measuring its published placement.", "No held measurement.", "No interrupted request.", "Recover the accepted edit first.", "Open a saved scene.", "Open accepted edits first." |
| EM65 | "Definition library" / "Close definition library" shows: the field "Source scene directory"; "Browse source definitions"; in the showoff, "Browse the example parts library"; for each source definition, "Review {name} · {revision}" (with the document, part and full revision added when two share a name). A review lists, per definition, "Bring in", "Imported", "Reuse" or "Unavailable" with the name and revision, its kind ("Part", "Material · grade {g}" or "Unit · {symbol}"), any reason and "Conflict · keep both · {revision}". An incomplete review adds "Incomplete import. The destination keeps its current definitions." Then: "Show source and revision details" / "Hide source and revision details"; "Import reviewed definitions" (complete reviews only, once); "Definitions in this document", with "Inspect {name} · {revision}", its details and "Requires …" lines, "Place this definition", "Require for the selected placement", and "Allow this definition to be imported" / "Keep this definition local" |
| EM66 | Library messages: "Use a source scene directory to bring in a definition.", "Showing source documents and full revisions." / "Showing the dependency summary.", "Enter the source scene directory.", "Source unavailable. {error}", "Choose a definition to review its requirements. {count} available.", "Browse the changed source directory first.", "Create or open a destination scene.", "Open the Showoff workbench.", "The Showoff needs a local directory.", "Browse the source first.", "Review the definitions before importing.", "Incomplete import. A required definition is unavailable.", "Review a source definition first.", "Imported {count} definitions. Reused {reused}. Existing placements kept their pins.", "Definition is unavailable.", "Inspecting the pinned document definition.", "Inspect a definition first.", "Placed a new occurrence at the local origin.", "Select a placement first.", "The selected placement now pins a local revision with this requirement.", "Save the scene to publish the changed import permission." |
| EM67 | The scene state belongs to its workspace and acts only while that workspace is open. The draft lasts until Lince closes and is written only by Save. An agent can inspect the open scene, read receipts and submit edits; the status then reads "Scene operation · {receipt}". Refusals include "Scene request cancelled or outside the active local workspace." and "This receipt belongs to another Actor." |

**Tab: Sand store**

| # | Behaviour |
| --- | --- |
| EM68 | Heading "Sand store", label "Filter", and a one-line field 36 px high, up to 200 characters, named "Filter Sand store" |
| EM69 | Three groups. "Sands": Square, Plain text, Editable text, Operation, Overview, Time Castle, Access Control, Visibility, Trust, Video Castle, Terminal, Configuration, Organ, Todo, Ontology (and Freedoom in builds that include it). "Castles": Drawing, the Record-extension editors, Sync, Hand Camera Castle, Instinct, the Protein castles, the Karma, Frequency and Transfer castles, the Record and Relation castles, Recorder, the document viewer and Demeter, the file explorer, IDE, Shader castle, Assertion castle, Calendar, Map, Simulation, Kanban, custom castles, then the room and 3D placement controls. "In this workspace" |
| EM70 | A card shows a 72 × 64 miniature that cannot be focused or edited, the name (cut at 22 characters with "…"), a description and the size "W × H". The whole card is one button: it adds the item at the centre of the view in the open workspace. Sizes: Operation 520 × 40, Terminal 820 × 540, panel kinds 520 × 540, the rest the theme's Sand size (248 × 184). A Square starts empty; text kinds start with their own name as text. Opening the store creates nothing |
| EM71 | "In this workspace" has one card per Sand in the open workspace, named "{kind} {n}", whose miniature and size follow the Sand live. Each has "Edit text in {kind} {n}", which opens the text page, and "Remove {kind} {n}", which deletes through the deletion confirmation |
| EM72 | The filter is trimmed and ignores case. A card shows when any of its text contains the filter; a group's heading hides when none of its cards match; an empty filter shows everything. Re-choosing the tab keeps the filter. Adding an item rebuilds the page, which empties the filter (EM40) |
| EM73 | "Placement and selection" shows "Creation Y: {n}" and "Selection depth: {n}", with "Selection depth −" / "+" (steps of 100, range 1–100,000) and "Creation Y −" / "+" (steps of 20), each with its tooltip. Then "Create room", and model import: "glTF / GLB / Gaussian cloud", a path field (tooltip "Full path to a local .gltf, .glb, or .gcloud file."), "Browse…", "Import", "Cancel imports" |

**The text page**

| # | Behaviour |
| --- | --- |
| EM74 | "Edit text in …" opens a page with "Text inside this Sand", the note "Place text from the Sand’s top left corner. The text area has no visible border during use.", "Add static text" and "Add editable text". A Sand holds up to 128 text areas ("This Sand already has 128 text areas."), each new one placed 32 px below the last. Each area has a button "Static text {n}: …" or "Editable text {n}: …" with its first 32 characters, prefixed "Selected · " when selected |
| EM75 | For the selected area: "Text sizing and scrolling" and "Enclosing Sand layout"; fields "Text" (several lines, up to 4,096 characters), "Distance from left", "Distance from top", "Width" and "Height" (16 characters each, hidden when a layout sizes the area, with the note "Sizing and scrolling are set in the layout controls."). Editable text shows "Currently: scroll inside the area. Click the text to write. Scroll up or down to read it." or "Currently: grow downward. Click the text to write. Height is the minimum size; the Sand grows to fit.", with "Scroll inside area" and "Grow downward". Static text shows "Static text stays within this area. Change it here in edit mode." Last comes "Remove text area" |
| EM76 | Edits save as you type, without taking focus from the field. An invalid number keeps the previous value while the text still saves. Messages: "Use numbers for position and size.", "Position must be 0–100000. Width and height must be 1–100000.", "Finish typing or pasting to apply this change.", "The text also changed in the Sand. Select its text area again to load that edit.", "Finish the edit in the Sand to apply this change." The page closes when its Sand leaves the open workspace |

**Canvas colours (a page no tab opens)**

| # | Behaviour |
| --- | --- |
| EM77 | A page headed "Customization", with "Reset" and two groups, "Background" and "Thin grid". Each group has a 28 px swatch, a hex field (16 characters, named "Background color, hex value" / "Thin grid color, hex value") and the presets "Charcoal", "Slate", "Paper" and "Indigo" (named "Background color: …" / "Grid color: …"). It saves as you type, for the open workspace. An invalid value shows "Use a color such as #121214 or #ABC. Incomplete colors keep their previous value." New workspaces start with the default colours, and Reset returns to them. Nothing in the product opens this page |

**Tabs that host other elements**

| # | Behaviour |
| --- | --- |
| EM78 | "Customization" holds the theme settings and widens the panel (EM32). While it is open, a click on a Sand scopes the settings to that Sand |
| EM79 | "Information" holds the Information panel. "Shortcuts" holds the shortcut editor ("Click a binding and press its combination. …", "Mod is {key}. Bindings are shared across workspaces.") |
| EM80 | "Park" shows the heading "Park", the note "Session status, sharing and desktop automation. Desktop settings are in Customization.", "Rendering" diagnostics, "Configure Park in Customization" (opens Customization at its Park section, with focus on the Customization tab), "Desktop automation", the sharing status, and then the shortcut editor again |
| EM81 | "Areas of influence" has the heading "Areas" and a section "Create Area" with "Add square" and "Add circle", which add a 320 × 320 Area at the view centre named "Square area {n}" / "Circle area {n}". Then a dropdown "Drawing tool" (placeholder "Choose drawing tool"; choices "Square", "Circle", "Free outline"), "Close outline" (free outline only), "Cancel drawing", and "Drawing error" (its tooltip gives the reason). Then a dropdown "Selected Area" (placeholder "Choose an Area"), followed by the selected Area's settings |
| EM82 | "Licenses and credits" lists one closed entry per dependency, marked "+", opening to its author and licence. Entries open independently and announce their state |

**Drawing Areas**

| # | Behaviour |
| --- | --- |
| EM83 | Square or circle tool: press and drag across the canvas and the shape previews. On release the Area is added, with its side the larger of the two extents. It must be 1–100,000 units wide, otherwise "Draw an area between 1 and 100000 canvas units wide." |
| EM84 | Free outline: a press starts the outline, and moving adds a point every 3 px on screen; at 128 points every second point is dropped. The outline previews, with "Start" at its first point. A second press, or "Close outline", closes it. It needs three points and may not cross or touch itself: "Use at least three points. The outline cannot cross or touch itself." There is no click-per-corner tool; a target is set by choosing "Point" and dragging its marker. **changed**: separate polygon (one corner per click) and freehand tools; the target can also be set by clicking a point (`05z` §9) |
| EM85 | The tool is cancelled by a right press, the pointer leaving, the window losing focus, Escape, leaving the Areas tab or edit mode, or changing workspace. Nothing is added until the shape is finished. A Box holds at most 256 Areas: "This Box already has 256 areas." Redraw gives the selected Area a new outline and keeps its settings. Without a tool, a click on an Area selects it |

**Item controls (the inspector)**

| # | Behaviour |
| --- | --- |
| EM86 | In edit mode, with a canvas item selected, a panel "Item controls" appears on the right of the usable area, inset by 12 px (3 % of the width on narrow screens). It is 300 px wide and as tall as its content, up to the usable height, and can be dragged by its title. "−" ("Minimize", tooltip "Minimize item controls") shrinks it to 180 × 56 while keeping its content, scroll and place; "+" ("Restore", tooltip "Restore item controls") brings it back. Its position and state are remembered per canvas until Lince closes |
| EM87 | It shows "{W} × {H} × {D}" with "World pinned" or "Unpinned", and "Fixed", "Mesh" or "Visual bounds" depth. Then a depth field with "Set depth" ("Depth must be between 1 and 100000.") and, for imported models, "Frame asset" and "Duplicate asset". Buttons: "World pin", "Reset depth", "Width −" / "+", "Height −" / "+" and "Depth −" / "+" (steps of 10, range 10–100,000), "X −" / "+", "Y −" / "+" and "Z −" / "+" (steps of 20), "Rotate X", "Rotate Y", "Rotate Z" (45°). Imported models get "Smaller" / "Larger" (× 1.1) and no height or depth buttons. Material, light, room and floor controls follow |
| EM88 | It is rebuilt when the selection changes and goes away when nothing is selected or edit mode closes. While editing, it scrolls to keep the keyboard focus in view |

**Keyboard and accessibility**

| # | Behaviour |
| --- | --- |
| EM89 | While focus is in the panel, Tab and Shift+Tab cycle inside it only |
| EM90 | The focused control is scrolled into view with 8 px to spare, and a group is shown whole if it fits. This does not happen while a mouse button is held. Manual scrolling stays put unless the focus or the panel's size changes |
| EM91 | A 2 px accent outline marks keyboard focus when focus indication is on; focus from the pointer shows no outline |
| EM92 | Accessible names are the labels, icon-only buttons included. The store filter, the text-page fields and the scene fields are named text inputs. The exception is the workspace name field (EM51) |
| EM93 | Translated into English and Portuguese: "Edit mode", "Done editing", "Close edit mode", the tab names except "Park", the headings "General", "Sand store", "Customization", "Workspace", "Information", "Shortcuts", "Licenses and credits", "Always show controls: …", "Edit native component", "Sand surface effect…", "New workspace", "Keep 1 day less" / "Keep 1 day more", "Move workspace to Trash", "Keep workspace", "Filter", "Filter Sand store", "In this workspace", "Tiling on" / "Tiling off". In Ithkuil only "Information" is translated. Everything else is in English only |

**Tutorial, handbook, showoff**

| # | Behaviour |
| --- | --- |
| EM94 | Two tutorial steps are complete once edit mode is on: "Open editing" ("Open Edit mode in the practice workspace. Next opens the same editing panel.") and "Edit mode open" ("Open Edit mode. Find the store and the workspace controls. You can close editing when you want to use the components."). Next opens edit mode. Leaving the tutorial puts edit mode back as it was, if the tutorial changed it and nothing toggled it since. The tutorial can allow or forbid the panel's actions |
| EM95 | Handbook page "Edit mode and the store": "Open Edit mode to add or arrange pieces. Open the store, find an item, then return to normal interaction. The store offers small Sands and composed Castles. Reveal controls when you need them." |
| EM96 | Showoff: the note ends "…or add any Sand from the editor."; a "Model workbench" Sand reads "Edit → Workspaces → Scene document" and "Try the bracket example. Drag, undo and save. Open Accepted edits and measurements, or browse the example in Definition library."; a "Bracket" Sand reads "Drag in Edit mode.". Installing the showoff leaves edit mode closed |

**What the Laboratory checks**

| # | Behaviour |
| --- | --- |
| EM97 | `edit_panel_usable_bounds` is the case for the owner's requirement `edit-panel-geometry`. At 360 × 640 (scale 1) and at 1,000 × 1,200 (scale 1.25), with 40 px reserved at the top, it checks that the panel's left is at 0, its top at 40, its bottom 8 px above the Edit button and its width 420 (360 on the narrow viewport), inside the viewport and above the controls. On the narrow viewport, Edit is opened by clicking the control found by its accessible name. The "edit" selection runs this case after the mandatory Protein case |
| EM98 | The twelve edit-mode cases check: the nine tabs in order with distinct icons, each rendering its heading, and reopening intact; re-choosing a tab keeps content and scroll; exactly one "Licenses and credits" control, in the strip; General's settings appear only on General; the strip is 40 px high, opens on hover and keeps Close at its top right; store miniatures are inert and every page has 16 px of end space; filtering, adding and removing in the store; creating, renaming, removing, keeping, trashing and restoring workspaces, and the retention days; pointer focus has no outline; toggling one canvas leaves the others; focus goes into the panel and back to the button on close; canvas colours stay with their workspace; text saves while typing |
| EM99 | Related cases check: the pinned Edit button; the item bar's placement and buttons; Area deletion only in edit mode; resize hot spots and limits; the inspection toggles; hex colour parsing; free-outline sampling |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| EM34 | the panel lies over the canvas; tiling and camera-follow ignore it, so tiled windows can sit beneath it | it still lies over the canvas and the viewport is not resized, but the usable rectangle that tiling and camera-follow use shrinks by the panel's width | **changed** (`05ac` §1, `05m` §11, `05k`) |
| EM39 | the first opening shows Workspaces, with focus on the General tab; later openings show the last page | the first opening builds and shows General; other tabs are built when first chosen | **changed** (`05ac` §1: "first open: the General tab is built") |
| EM40, EM72 | every tab change, opening and most panel actions rebuild the page: it returns to its top, the filter empties, and focus leaves the button used | a tab is built once and kept, with its scroll and typed text, while the panel is open and for 2 s after leaving Edit; it is not rebuilt by switching tabs or by its own controls | **changed** (`05ac` §1, `05k`; keyboard use `05ac` §10) |
| EM20, EM21 | no handles are drawn, only the cursor marks the edge zone; content is laid out in the same frame | resize handles are drawn as Stage marks; the frame follows the pointer at once, and the content is laid out a little later, anchored at the fixed edge in the meantime | **changed** (`05k`, `05m` §10 layer 6, `05al` §6) |
| EM22 | in edit mode a task card or attached card waits for 5 px; a task card starts a Kanban drag; an attached card is never resized | in edit mode they behave like any item: an edge or corner resizes, elsewhere the press moves the card | **changed** (`05d` §3) |
| EM24 | the wheel over an item goes to the item | the wheel over an item in edit mode zooms the canvas | **changed** (`05u` #19; the alternative is scrolling the item) |
| EM25 | moves and resizes cannot be undone | a move or resize, of one item or a whole selection, is one undo step; items that something else moved in the meantime are reported as conflicts | **changed** (`05al` §5–6) |
| EM84 | one "Free outline" tool (press, draw, press again); a target is set with "Point" and by dragging its marker | a polygon tool (one corner per click) and a freehand tool; a target is set by clicking a point or dragging its marker | **changed** (`05z` §9) |
| EM51, EM92 | the open workspace's name field has no accessible name | every control has a role and a name | **changed** (`05ac` §10) |

Scope: the Customization, Information, Shortcuts (SK), Park and Licenses pages; everything on the
Areas tab below "Selected Area"; the influence report, shader and appearance fields; the item bar's
Layout and Record properties panels; and the material, light, room and floor controls of Item
controls are their own elements, listed here only as entries. The pointer gestures (EM18–EM25), the
Area drawing tools (EM83–EM85) and the item action bar's placement (EM26–EM27) are the Stage's; the
panel, its tabs and the inspector's form are the tooltip element's. The owner's requirement fixes the panel's
start (flush left, from the usable top to 8 px above the Edit button, 420 px or the usable width):
the theme's adjustable width, the wider Customization tab and dragging the panel (EM32–EM33) are
kept as settings layered on that start (DECISIONS.md).

---

## CG. Compact groups and their tabs

Sources: `native/layout/desktop/compact.rs` (228), `compact/strip.rs` (144), `compact/chooser.rs`
(198), `compact/properties.rs` (89) and their tests (`compact/tests.rs`, `compact/chooser/tests.rs`:
nine cases); the model `host/src/layout/desktop/rows/compact.rs` (`COMPACT_HEADER_HEIGHT`, the
membership rules); the commands in `native/shortcuts/model.rs` and `crates/interface/src/commands.rs`
(`item.group-*`). No i18n keys: every string is English. A compact group is several items sharing
one tiled slot, one shown at a time, as tabs (`01` "Layouts").

**The strip**

| # | Behaviour |
| --- | --- |
| CG1 | While the open workspace is tiled and no item is fullscreen, each compact group shows a strip of its members directly above the shown member; in Free mode the strips go and the groups are kept, so they are back when tiling is. **changed** |
| CG2 | The strip is 36 px tall and as wide as the shown member (112 px at least, never wider than the view), on the surface colour, its members in one row with 4 px gaps and 2 px of padding. **changed** |
| CG3 | One button per member, in the group's order, captioned "{n} · {name}" with `n` from 1 and the name cut at 16 characters with "…"; 164 px wide (72 px at least), its text on one line |
| CG4 | A button's accessible name is its member's whole name; the shown member's button is marked (toggled) |
| CG5 | The buttons scroll sideways inside the strip; the shown member's button is kept in view, and the list keeps its place when the strip is made again. **changed** |
| CG6 | Pressing a member's button shows that member in the slot and gives it the keyboard |
| CG7 | A "+" button (32 px) at the strip's end, named "Add compact members", opens the chooser (CG11) to add members; disabled when nothing can be added |
| CG8 | While a drag is in progress the buttons are disabled, and a change asked then is refused with "Finish the current drag before selecting another compact member." |
| CG9 | The strip follows its member on screen (the canvas pans, the strip scrolls) and hides while the member is outside the view |
| CG10 | The strip is left out of Inspection; the button of a member that is excluded from capture is excluded too |

**The chooser** ("Create compact group", "Add compact members")

| # | Behaviour |
| --- | --- |
| CG11 | A modal dialog over the canvas, the screen behind dimmed (black at 50 %), named "Create compact group" or "Add compact members"; a panel 560 px wide (96 % of the view at most), 90 % of its height |
| CG12 | The heading (22 px), then "Select existing items to share one tiled slot. Nothing changes until you confirm. Cancel keeps the current arrangement." (14 px) |
| CG13 | One check box per other eligible item of the workspace — tiled, not floating, in no compact group, not a scratch item — in a list that scrolls: "□ {n} · {name}", "✓ …" when chosen; a press toggles it |
| CG14 | A status line, then "Create selected group" or "Add selected items" (disabled until something is chosen: "Select at least one other item."), then "Cancel compact changes" |
| CG15 | It opens with the keyboard on Cancel; `Escape` cancels; closing gives the keyboard back to what had it |
| CG16 | Confirming makes one change: the chosen items join the item's slot in the order listed, the item stays the shown member and takes the keyboard |
| CG17 | A choice that changed meanwhile (an item gone, moved to another group, fullscreen entered) keeps the dialog open with its reason: "A selected item changed. Review or cancel this choice.", "The compact membership changed. Cancel and reopen to review it.", "Return to tiled presentation without fullscreen before confirming." |
| CG18 | With no other eligible item it does not open: "There are no other eligible items in this workspace." |

**The properties section** (in an item's and a window's properties)

| # | Behaviour |
| --- | --- |
| CG19 | A section headed "Compact group": "Single item · compact grouping", "Compact group · member {i} of {n}", or "Original item unavailable · compact grouping" |
| CG20 | Its buttons, each shown while it applies: "Create a compact group" (no group), "Add compact members", "Select previous member", "Select next member", "Move member earlier", "Move member later", "Remove this item from group", "Ungroup all members" (in a group) |
| CG21 | A button that cannot act now is disabled and says why as its description: "Compact presentation is available while the workspace is tiled.", "Choose an eligible non-floating item outside a compact group.", "Leave fullscreen before changing compact membership.", "There are no other eligible items in this workspace.", "Finish the current drag before changing compact membership or selection." |
| CG22 | For an item that cannot be grouped: "Compact controls become available for managed items in tiling."; for a window whose original is gone: "Compact controls require the original live, visible application window." |

**The commands**

| # | Behaviour |
| --- | --- |
| CG23 | "Create a compact group", "Add items to this compact group" (both open the chooser), "Select next compact member", "Select previous compact member" (round the group), "Move compact member earlier", "Move compact member later", "Remove item from compact group", "Ungroup compact members": desktop commands, listed in the shortcut editor and the palette, unbound by default |
| CG24 | They act on the focused item; with none: "Focus an eligible item first." A refusal is a notification titled "Compact group" with its reason |
| CG25 | Next and previous show the member and give it the keyboard; moving a member keeps which one shows; removing an item gives it a slot of its own; ungrouping gives every member its own slot |
| CG26 | A hidden member that is activated from elsewhere (a window list, a notification opening it) becomes the shown member |
| CG27 | A group is kept while the workspace is Free and across fullscreen of one of its members |

**Saved, restored**

| # | Behaviour |
| --- | --- |
| CG28 | The groups, their order and the shown member are saved with the workspace's arrangement |
| CG29 | The strip, the chooser's draft and the list's scroll are not saved |
| CG30 | Absent: dragging a tab to reorder or to pull a member out; closing a member from its tab; renaming a group |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| CG1, CG2 | the strip floats above the slot, over whatever is there, and the member has the whole slot | the strip takes a band of 36 px at the top of the group's tile, as wide as the tile; the shown member takes the rest (stage DS-87) | **changed** (`02c` §6.2) |
| CG1 | found again every frame for every group | made when the Stage tells of a group, changed only when its members or the shown one change; nothing at rest | **changed** (`04` principle 6) |
| CG5 | the buttons scroll sideways | the strip shows the tabs that fit its width, the shown member's always among them, moved by as little as shows it; the others open from "More tabs" | **changed** (the owner's reachability on narrow tiles; `05ac` §9) |
| CG3, CG4 | plain buttons reached with Tab | a tab list: Left and Right move between the tabs, Home and End to the ends; each tab says its place and whether it is the selected one, and its tooltip is its member's whole name | **changed** (X3, `05ac` §10) |
| CG6 | — | also: a press on the strip beside its tabs gives the keyboard to the shown member | **changed** |

Which lines are the Stage's: the group itself, which member shows, the commands (CG23–CG27), the
drag rule (CG8) and what is saved (CG28). Not built yet: the "+" button and the chooser
(CG7, CG11–CG18: the Stage's `JoinTile` request, agreed with shell, is the call they need), the
properties section (CG19–CG22: with the Item controls inspector).

---

## RS. The recent switcher

Sources: `native/layout/desktop/recent.rs` (512), `recent/ui.rs` (178), `recent/catalogue.rs`
(122), `recent/tests.rs` (626: sixteen cases); the two commands and the rule for their shared hold
modifier in `native/shortcuts/model.rs`; i18n keys `RecentWindows`, `RecentHelp`,
`ShortcutRecentNext`, `ShortcutRecentPrevious`, `OverviewMonitor`.

| # | Behaviour |
| --- | --- |
| RS1 | "Next recent window" and "Previous recent window" (`Alt+Tab`, `Alt+Shift+Tab` by default), run with their shared hold modifier held, open a chooser: a dialog named "Recent windows" over the canvas, nothing dimmed |
| RS2 | Its panel: 520 px wide (96 % of the view at most), at most 70 % of its height, on the surface colour, 16 px of padding, in the middle |
| RS3 | The heading "Recent windows" (22 px) |
| RS4 | Under it, the two commands' bindings as "{next} / {previous}", then "Release the shared hold modifier to switch. Escape cancels; a click selects." (13 px). **changed** |
| RS5 | One button per entry, the one used last first, those never used after them, in a list that scrolls |
| RS6 | An entry shows its item's name and, under it, where it is: the workspace's name (its number when it has none) and " · Monitor {n}" when an output shows that workspace. **changed** |
| RS7 | The chosen entry is marked with "▸ " before its name, has the accent border (the others the item border), is announced as selected and is scrolled into view. **changed** |
| RS8 | The commands again, or the arrow keys, choose the next or the previous entry, round the list; a held key does not repeat |
| RS9 | Letting the hold modifier go, `Enter` or `Space` switches to the chosen entry: its workspace is shown, it is focused, the camera goes to it; `Escape` cancels and nothing changes |
| RS10 | A click on an entry switches to it |
| RS11 | An entry that goes while the chooser is open leaves the list, the choice staying on the same entry; the chooser closes when none is left |
| RS12 | The chooser closes with nothing changed when the window loses the keyboard, the workspace or the output changes, or a dialog takes the keys |
| RS13 | Run with the hold modifier not held, the command switches at once, without a chooser |
| RS14 | Listed: items of every workspace that can be focused; not transients (their parent stands for them), not what is temporary or excluded. A minimised item is listed and shown again when chosen |
| RS15 | Switching to an entry leaves another item's fullscreen first |
| RS16 | The two bindings must share a `Ctrl`, `Alt` or logo modifier ("Recent-window switching needs a Ctrl, Alt or Super hold modifier."); `Escape` cannot be bound to them |
| RS17 | Nothing is saved: the order of use lasts while Lince runs |
| RS18 | Absent: previews of the entries, closing an entry from the chooser, typing to filter |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| RS1, RS7 | the chooser is a modal that takes the keyboard; the chosen button has the focus | the Stage runs the session and takes its keys; the list never has the keyboard, so nothing has to be given back; the chosen entry is said by a line of the card ("{i} of {n} · {name} · {place}", a polite live region) | **changed** (stage DS-89; `05d` §7) |
| RS4 | the bindings are shown above the help | the help line only ("Release the held modifier to switch. Escape cancels; a click selects."): the chord is the one being held | **changed** |
| RS5 | every entry is a button | a virtual list: only the rows in view exist; another entry chosen restyles two rows | **changed** (`05e` §6) |
| RS6 | the workspace's number when it has no name | the name the Program gives (`Model::workspace_names`), nothing while it gives none; the monitor only when several outputs show workspaces | **changed** |
| RS1 | Alt+Tab by default | the logo key with Tab by default (only chords with the logo key reach the Stage's table while an element has the keyboard, stage DS-56); the Program's table may bind others | **changed** (stage DS-89) |

Which lines are the Stage's: the session, its keys and its order (RS8, RS9, RS12–RS17), and what
is listed (RS14). The card, its rows and the press on a row (RS1–RS7, RS10, RS11) are the list's.

## AR. Areas of influence the user draws

From `crates/interface/src/native/area.rs`, `area_effects.rs`, `area_input.rs`, `area_target.rs`,
`area_drawing.rs`, `topology/area_reach.rs`, `topology/area_summary.rs`, `topology/areas.rs`,
`area_panel.rs`, `area_panel/maintenance.rs`, `area/creation.rs`, `area/editing.rs` and
`area_effects/ui.rs`, and `01` §3.3 with `01b` R44–R47. Built in `src/areas.rs` (the model),
`src/areas/view.rs` (the Area on the canvas), `src/areas/page.rs` (the panel's tab) and, in the
Program, `crates/interface/src/areas.rs` (saving, restoring, what the physics thread gets) and
`crates/interface/src/area_draw.rs` (drawing with the pointer). Written and compiled; never run (the
owner's order of 28 November).

| # | The product | Here | |
| --- | --- | --- | --- |
| AR1 | a tool in hand: Square, Circle or Drawn, taken in the Areas tab while edit mode is on | "Draw Square", "Draw Circle", "Draw Drawn"; the button reads "Drawing: …" while its tool is in hand, a second press puts it down | built |
| AR2 | a Square or Circle is dragged from a corner, both sides the drag's longer one | the same (`areas::regular`) | built |
| AR3 | a Drawn outline follows the pointer, a sample every 3 px, thinned to 128 points | the same (`areas::sample`) | built |
| AR4 | the shape shows while it is drawn | strokes over the drawing layer | built |
| AR5 | an outline that crosses or touches itself is refused: "Use at least three points. The outline cannot cross or touch itself." | the same, in the tab's status line | built |
| AR6 | a right click, leaving edit mode, another workspace, the window losing focus cancel | Escape (on the tool's button or the canvas), leaving edit mode and another workspace shown put the tool down; a right click and focus loss are not heard by a component | **changed** |
| AR7 | drawing ignores presses with Ctrl held (they pan) | not built: while a tool is in hand every press on the canvas draws; the wheel still zooms | dropped (the layer is one value region) |
| AR8 | 256 Areas per canvas: "This Box already has 256 areas." | "This canvas already has 256 Areas." | built |
| AR9 | the new Area is selected and named by its shape | it becomes the Area the tab shows; its name is "Area of influence" until named | **changed** |
| AR10 | drawing in the 3D view on the Area plane | flat workspaces only: the offset from the view's centre assumes the flat camera | not built |
| AR20 | the outline of each Area on the canvas, in its colour | the outline in the Area's colour, the accent when it has none (grey when off); its background at its opacity, a light tint inside a Square with none (AR87) | built |
| AR21 | the label of its effects: force, sorting, immunity, size, sound | "{name} · Attract 800 · Sorting → · Immunity: Isolation · Size ×1.5 · Off" | built, without sound (media) |
| AR22 | force arrows toward or away from the target | eight arrows around the target and its cross | built |
| AR23 | the sorting direction with "Start" | an arrow along the axis in the sort's direction | **changed** |
| AR24 | the selected Area's reach preview, "Force range · Unlimited" | the line in the summary; a limited reach also as a dashed outline — the square, or the shape grown by the radius. It is drawn from the Area's own element: whether strokes beyond an element's box show is the Stage's (not checked, nothing was run) | built |
| AR25 | the behaviour summary on a selected Area: matching, quantity, assignments | reach, what it matches and how many Records, target, sorting, depth, then its Record changes on entry and on exit (quantity, Assertions, assignments), whether they are enabled, and its creation defaults (AR106) | built |
| AR26 | Areas in the 3D view with their depth as a volume | the Area's element stands on its plane like any item; the depth is said in the summary, no volume is drawn (it would need new GPU code) | not built |
| AR27 | only the outline takes the pointer; the inside is canvas | a 10 px band along the box (`BodyHit::Band`), as a Protein Area | built |
| AR28 | moved and resized on the canvas in edit mode; a Drawn outline resized with its box | the Stage's own move and resize of the element; the outline is kept as fractions of the box | built |
| AR40 | the target tool: a handle dragged on the canvas | "Place target on the canvas": a handle inside the Area's box, dragged by the Stage as a value control; each move sets the target | built; the handle stays inside the Area's box (the fields take any offset) |
| AR41 | Escape cancels and puts the target back | the same, on the button and on the canvas; Enter or "Done placing the target" keeps it | built |
| AR42 | "Reset target to the centre" | the same | built |
| AR43 | the target moves with the Area and keeps its offset on a resize | the same (an offset from the centre in units) | built |
| AR50 | name, up to 80 characters | "Area name" | built |
| AR51 | position and size fields | not fields: the tab says the size and that the Area is moved and resized on the canvas (Content has no request that moves or resizes an element) | **changed** |
| AR52 | shape: Square, Circle; a Drawn outline kept | "Make it a Square", "Make it a Circle" | built |
| AR53 | force range: unlimited, square, follow shape, with the radius 0–100,000 | "Force range" and "Reach radius" | built |
| AR54 | depth 1–100,000, following the smaller side until set | "Depth" (empty: follows) and "Depth follows the smaller side" | built |
| AR55 | force: Attract or Repel, strength 0–1,000,000 (zero: off), Simple or Newtonian | "Force direction", "Force strength", "Force law", and the line that says why the force moves nothing | built |
| AR56 | sorting on or off, horizontal or vertical, reversed, strength | the same four | built |
| AR57 | immunity: off, isolation, external, internal, containment, all | "Immunity mode" | built |
| AR58 | size multiplier 0.05–20 and "Reset size multiplier to 1" | the same | built |
| AR59 | an invalid draft stays in its field, marked: "Not saved. …" | the same, with the range; Escape puts the Area's value back; a field follows the Area when it changes elsewhere | built |
| AR60 | matching properties, all or any, up to 16 rules | a filter: a Protein query whose matches are the Records the force moves, with "Move every Record" and "No filter" and the count of matches | **changed**: Sands have no properties on the new core; the query's own editor is Records' (the Protein Castle) |
| AR61 | "Use a Protein filter for existing Sands" | the same filter (AR60) | built as AR60 |
| AR62 | the Area on or off | "Area: On / Off" | built |
| AR63 | delete the Area | "Delete selection" once the Area is selected on the canvas, through the deletion confirmation | built |
| AR64 | the list of the workspace's Areas | "Areas in this workspace", the shown one marked; the selected Area is the one shown | built |
| AR65 | relation colour rules of the Area | Records' part, hosted when installed (`lince_component_hosts::RelationRules`) | hosted |
| AR80 | forces, sorting, the size multiplier and immunity act on items (R44–R47) | the Area reaches the physics thread with its shape, reach, force and target, sorting, multiplier, immunity, depth and matches (`AreaDef::drawn`, stage `inner_area`). The bodies of the physics are the cards an owner places (a relation view's, a Kanban's): other canvas items are not bodies on the new core yet, so only cards are moved, sorted and scaled | built for cards |
| AR85 | Protein spawn from the panel ("Make this a Protein Area") | Records' (the Protein Castle makes one) | not here |
| AR86 | hole ("Hole to workspace below", with the name of the workspace below or "No workspace below") | the toggle "Hole to workspace below: On / Off" and a line under it: "Shows “name” through the Area.", "No workspace below: the hole shows nothing.", "The Area is off: its hole is closed." or "This outline is too thin for a hole."; saved as `area.hole`. The Stage shows the workspace before through an upright rectangle (stage DR-110): a Square's box, the square inside a Circle, the largest rectangle of a 16 × 16 grid inside a drawn outline (`hole_part`); holes are one level deep | built, **changed** for round and drawn Areas (`page::settings`, `areas::hole_part`; never compiled or run) |
| AR87 | the Area's colour and opacity ("Area background") | the colour picker "Area background" with its opacity, and "Use the theme's color"; the background fills a Square's box and a Circle's box rounded by half its smaller side (a Circle in a box that is not square shows a stadium, not its ellipse), the outline and arrows take the colour opaque; a Drawn outline has the outline's colour only; saved as `area.background` | built (`page::background`, `view::background`) |
| AR88 | Record changes on entry and exit, creation defaults for new Records | AR90–AR106 | built |
| AR89 | graph layout of an ordinary Area | the relation view's (Records) | not here |
| AR90 | "Record changes": on entry and on exit, a quantity operation, Assertions added and removed, people assigned and unassigned | the same ten fields (`areas::changes::section`); a field is applied on Enter, Escape puts the Area's value back | **changed**: applied on Enter, as every field of the tab (the old ones saved while typed) |
| AR91 | the quantity's five operations (=, +, −, ×, ÷) rewrite the field around its number | the same five buttons, each applying the field | built |
| AR92 | names separated by commas, sorted, each once; at most 16 on a crossing, none both added and removed; "Invalid value" under a field | the same checks; "Not saved. Use a decimal quantity and up to 16 Assertion names or people. …" under the field | built |
| AR93 | an invalid draft blocks enabling the changes | the same: "Property changes inactive after an edit that was not saved. …" until the field is fixed, put back or gone with its rows | built |
| AR94 | the status line: "Property changes inactive", "Preview", "Property changes enabled", the reason as its tooltip | "Record changes status" and "Record changes reason" as two lines (`changes::Standing`) | **changed**: the reason is a line, not a tooltip |
| AR95 | configured changes are previewed and enabled by themselves; Records already inside stay unchanged until they cross | the same: the rules go to the physics thread once the Area is configured and named (`changes::follow`, `World::set_area_rules`); R43 is Dynamics' | built |
| AR96 | each reason they are inactive: nothing configured, switched off, the Area off, no Cell, a conflict between overlapping Areas, a change the Cell did not confirm, a repeated boundary cycle, the crossing history full | one `Standing` each, in the old words where they exist | built; the old "after an Area edit or workspace change" has no state (rules are replaced in place) |
| AR97 | a change is previewed by the Cell and then applied; a Record that changed in between refuses it | the adapter's (`crates/interface/src/adapter/areas.rs`): `PreviewAreaTransition`, then `ApplyAreaTransition` under its own request identity; a change of the quantity alone is a journaled edit | built; the quantity goes as the value Content computed (set), not as the operation |
| AR98 | overlapping Areas' changes merged, conflicts, the pending and repeat limits, deferring | Dynamics' triggers (`lince-dynamics`), unchanged | built there |
| AR99 | resuming after a stop | "Resume Record changes" (`World::resume_area`) while stopped or paused | built |
| AR100 | "File origin for new Records", with its help | the same field, checked as the backend writes origins | built |
| AR101 | the Assertions of new Records in the assertion editor, the saved ones loaded into it | the saved ones as lines in words, each with "Remove"; the draft editor (`lince_component_hosts::AssertionDraft`) for the ones to add | **changed**: the hosted editor cannot be filled, so saving adds |
| AR102 | "Save creation defaults": "Creation defaults saved", "Use a file origin from Sync Castle and valid Assertions" | the same | built |
| AR103 | a Record made by a form standing inside Areas takes their defaults: Assertions joined, one file origin | Records' form asks through `lince_component_hosts::CreationDefaults`; the Areas a form is in are the ones the physics thread reported it entering — and only an owner's cards are bodies yet (AR80), so a form on the canvas is in none | built; waits on canvas items being bodies |
| AR104 | — | "Every new Record in this workspace: On / Off": the Area's defaults for every Record a form makes in its workspace, wherever the form stands | **added**, so the defaults can be used before AR103's bodies exist |
| AR105 | "This Record is inside Areas with different file origins. Move it into one of those Areas to create it." | the same, as the form's status; nothing is created | built |
| AR106 | the behaviour summary names entry and exit changes ("On entry · quantity -1, +#next") | the same lines under the selected Area, with "Record changes · Property changes enabled" and "New Records · file origin personal, 2 Assertions" | built; "Remove behavior" on a line is not (the tab's fields do it) |

---

## IT. The selected item's components (round 5, 28 November; `src/item/`)

Sources: `native/canvas_item.rs`, `edit_mode/panels.rs`, `item_properties.rs` and its four files,
`layout/desktop/compact/chooser.rs`, `compact/properties.rs`, `scratch/chooser.rs`,
`sand_settings.rs`, `sand_text_editor.rs`. The numbered lines are EM26–EM29, EM86–EM88 and
CG11–CG22 above.

| Lines | State |
| --- | --- |
| EM26 | built for the selection (`item::bar`); **dropped**: following the hovered item with "Hover: on" (the Stage reports no hover of an element to Content) |
| EM27 | **changed**: above the element, or below with no room (the Stage's popup placement), 4 px away; on a window's top edge |
| EM28 | built: Layout, Area, Record, Pin, the four orders, Delete, Group, Ungroup, Detach. **Dropped**: "Configure Protein" (the Protein Area's own control), the date-event boundary (no such boundary in the new core) |
| EM29 | the Stage's refusals, shown in Item controls (group commands) and the notice (the others); Delete goes through the confirmation |
| EM30, EM33 | the Item controls title moves its panel in edit mode; the edit panel itself stays where the owner's requirement puts it (EL-16) |
| EM86 | built (`item::controls`); **changed**: minimised it keeps its width |
| EM87 | built: size, width and height steps, pin, the orders, floating. **Waits on the Stage**: depth, position and rotation steps, model, material, light, room, floor |
| EM88 | built |
| CG11–CG17 | built (`item::chooser`); CG17's fullscreen reason is the Stage's refusal |
| CG18–CG22 | built; a button that cannot act is not disabled: the Stage refuses with its reason |
| Item properties | built (`item::properties`, the Program's `item_properties.rs`): Record UID, Attach, Detach, Open, live values; a window's metadata is its title; not saved across a restart yet |
| Scratch chooser | built over the items marked through Item controls; **waits on the Stage** for the marks made elsewhere |
| Sand settings, text page | built in `lince-sands` `settings` (EM74–EM76 **changed**: every area's controls on one page, no selected area; applied as typed) |
