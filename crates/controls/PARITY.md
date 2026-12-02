# Parity lists of the shared controls

What each shared control lets the user see and do, taken from today's product, as the list every
rebuilt control is checked against (`05ah` step 1). **What** a control can do comes from the
product; **how** it does it on the new core comes from the design. The controls are ordinary
components any component composes (`05u` #38). The workspace components' lists and the decisions behind both
crates are in `crates/workspace/` (`PARITY.md`, `DECISIONS.md`).

**Reading the lists.** Lines are numbered per control with a prefix, so tests can name them:
**DD** the dropdown, **SL** the slider, **CP** the colour picker, **QF** the question form,
**SE** the schedule editor. A line is behaviour only; product strings are quoted as the product
writes them. **changed** marks a line where the new core does something different on purpose, with
the design's default; **added** a capability the design adds; **interim** a stand-in until another
workstream delivers.

| Control | Lines | Checked by (`crates/controls/tests/controls.rs`, unit tests in `src/`) |
| --- | --- | --- |
| DD — the dropdown | 16 | DD1–DD16: `dd_the_mandatory_cases_steps_on_a_dropdown` (`05am` §3 steps 1–12), `dd_arrows_clicks_and_closing`, `dd_the_keyboard_leaving_the_dropdown_closes_its_menu` (DD11), `dd_placeholders_empty_menus_and_new_choices`, `dd_captions_follow_the_available_width`; on the real Stage (`null_stage.rs`): `a_menu_opens_as_a_popup_on_the_real_stage_closes_on_a_press_outside_and_reuses_its_id` (DD6, DD7, DD9, DD11, DD14) |
| SL — the slider | 12 | SL1–SL5, SL7 (interim), SL9–SL12: `sl_keys_presses_and_the_wheel_move_the_value_by_steps`; `slider::tests` |
| CP — the colour picker | 16 | CP1–CP3, CP5–CP12, CP15 (interim): `cp_sliders_square_strip_and_hex_share_one_colour_without_duplicate_changes`, `cp_invalid_hex_keeps_the_last_colour_and_opaque_pickers_reject_alpha`; `colour::tests` |
| QF — the question form | 14 | QF1–QF12: `qf_forms_keep_edits_check_required_fields_and_collect_choices`; `question::tests` |
| SE — the schedule editor | 21 | SE1–SE17, SE20, SE21: `se_the_editor_sets_dates_instants_and_folded_times`, `se_a_records_date_is_an_edit_confirmed_or_refused_by_the_backend`; `schedule::tests` |

---

## DD. The dropdown

Sources: `native/dropdown.rs` and its test `hidden_choices_leave_tab_order_and_selection_closes_without_replacing_controls`; the Laboratory case `shared_dropdown_captions_follow_available_width_and_theme` (`laboratory/interface.rs`); the mandatory Protein case (`05am` §3, `laboratory/interface/protein_visuals.rs`); its 30 call sites (`protein_area/ui.rs`, `ontology/ui.rs`, `record_extensions/ui.rs`, `customization.rs`, `layout/desktop/magnification.rs`, `layout/desktop/external_settings.rs`, `layout/desktop/opening/ui/fields.rs`, `fiote/session/*`, `access_control/ui.rs`, `sync_castle/directories.rs`, `transfer_castle/ui.rs`, `relation_castle/styles/ui.rs`, `protein_castle/ui.rs`, `sand_settings.rs`, `area_panel.rs`, `message_questions.rs`). No i18n keys of its own: callers give every text.

**What it shows**

| # | Behaviour |
| --- | --- |
| DD1 | A toggle button as wide as its row, with a 1 px accent border on the surface colour and 10 × 7 px of padding, showing the chosen entry's text and a marker after it ("v") |
| DD2 | The toggle's accessible name is the dropdown's name ("Selected Area", "Condition", "Output to magnify", "Choose ontology entry"), not its caption |
| DD3 | With nothing chosen, or no choices, the caption is the caller's text ("Choose…", "Add field…", "No active outputs", "Choose drawing tool") |
| DD4 | The toggle reports collapsed or expanded to assistive technology |
| DD5 | The caption wraps by word or character to the room it has and shrinks to nothing when the toggle has no room |

**Opening, choosing, closing**

| # | Behaviour |
| --- | --- |
| DD6 | Activating the toggle (a press, Enter, Space) opens the menu; activating it again closes it. **changed**: the menu is a popup above everything it overlaps, placed by the Stage under the toggle (above it when there is no room below), not rows pushed into the panel (`05am` §3 steps 4 and 7, `05k`) |
| DD7 | The menu lists the choices in order, each a button captioned and named by its text, indented 8 px under the toggle. **changed**: the popup is as wide as the toggle and at least 160 px, shows eight choices and scrolls beyond them; the chosen entry is shown chosen |
| DD8 | Closed, the choices are not in the Tab order; open, they are |
| DD9 | Choosing an entry (a press, Enter, Space) runs its action, closes the menu and gives the keyboard to the toggle; the toggle itself stays |
| DD10 | `Escape` while the keyboard is in the dropdown and the menu is open closes it and gives the keyboard to the toggle; nothing is chosen |
| DD11 | The keyboard leaving the dropdown closes the menu (built in round 4: on another control it closes; on the toggle, in the menu or nowhere it stays). Also, on the new core: the Stage closes the popup on a press outside it and its toggle, and the menu closes when another popup opens, when its choices change, and with the toggle's rows |
| DD12 | Tab from the toggle goes into the open menu, and Tab moves through its choices (`05am` §3 step 8) |
| DD13 | A dropdown may have no choices: its menu is empty. **changed**: an empty menu says "No choices" |
| DD14 | **added**: `Down` on a closed toggle opens the menu, and on an open one goes to the chosen entry; in the menu `Up` and `Down` move between choices (wrapping), `Home` and `End` to the ends |

**Checks**

| # | Behaviour |
| --- | --- |
| DD15 | Captions and choices draw readable glyphs at widths of 120 px and 300 px, in the dark and the light scheme (the Laboratory case; `05am` §4) |
| DD16 | It is the control of the mandatory Protein case: "Condition" opened, Tab, Tab, Escape, Enter, Tab, Tab, Enter on "Kind", the caption becoming "Kind" (`05am` §3 steps 4–12) |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| DD6, DD7, DD11 | the menu is a column of buttons shown inline under the toggle, pushing what follows down; it closes when the keyboard leaves the group | a popup pinned to the screen, drawn above everything it overlaps and placed by the Stage; it closes when the keyboard leaves the dropdown for another control, on a press outside, on another popup, on new choices and with its toggle | **changed** (`05am` §3, `05k`, `05m` §10 layer 8) |
| DD13 | an empty menu shows nothing | "No choices" | **changed** (`05ac` §10: every state says what it is) |
| DD14 | Tab and Shift+Tab only | arrows, Home and End move in the menu; Down opens it | **added** (`05ac` §10: keyboard-only use of everything) |

---

## SL. The slider

Sources: `native/slider.rs`; its Laboratory cases `ranges_snap_to_steps_and_support_decimal_precision` and `numeric_events_update_the_thumb_readout_and_consumer`; bevy's slider widget (the keys it takes); callers `customization.rs`, `customization/layout.rs` ("Tiling window gap"), `sand_settings.rs`, `area_panel.rs`, `area_effects/ui.rs`, `sound_area/ui.rs`, `recorder_castle/ui.rs`, `color_picker.rs`.

| # | Behaviour |
| --- | --- |
| SL1 | A row: a horizontal slider 36 px high, at least 80 px wide, taking the rest of the row, then a readout box at least 68 px wide and 36 px high with the value in 16 px text |
| SL2 | A range: start, end, step and decimals (0–6). It is valid only with finite bounds, the end above the start, a positive step no finer than the decimals shown; an invalid range builds no slider |
| SL3 | Every value is clamped to the range and rounded to the nearest step from the start, then to the decimals; the end is always reachable even off the step grid (steps of 5 over 0–100: −5 → 0, 2 → 0, 3 → 5, 98 → 100, 110 → 100; steps of 0.01 over −1–1: 0.126 → 0.13, −0.126 → −0.13) |
| SL4 | The starting value is snapped too; a value that is not a number is refused and the slider keeps its value |
| SL5 | The readout shows the value with its decimals and a suffix ("50%", "0.50") |
| SL6 | The thumb is a 16 px round ink mark on a 2 px track line, at the value's share of the range. **changed**: the part of the line before the thumb is drawn in the accent colour |
| SL7 | A press on the track moves the value to that point, snapped. **changed** (interim, lince-workspace DECISIONS.md EL-07): until the Stage drags value regions, the track is cut into at most 32 equal parts and a press takes the value of its part |
| SL8 | Dragging the thumb moves the value continuously. **changed**: the Stage drags the thumb (`05k`); interim: not yet, SL7 and SL10 meanwhile |
| SL9 | A press gives the slider the keyboard; it is in the Tab order |
| SL10 | Keys: Left/Down one step less, Right/Up one step more, Home the start, End the end. **added**: Page Down/Page Up ten steps (or a tenth of the range when that is more) |
| SL11 | Its consumer hears the new value only when the value really changes |
| SL12 | Its accessible name is its title. **added**: the wheel over it moves it by steps (`05d` §5: a region may take the wheel) |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| SL7, SL8 | press anywhere on the track or drag the thumb | the Stage drags the thumb and reports the value (approved, later); until then a press lands on one of up to 32 parts | **changed** (`05k`; interim EL-07) |
| SL6, SL10, SL12 | grey line; arrows, Home, End | the filled part in the accent colour; Page Up/Down; the wheel | **added** |

The product's inspection connection "Slider changed number" belongs to the Inspection component's list.

---

## CP. The colour picker

Sources: `native/color_picker.rs`; its Laboratory cases `sliders_and_hex_share_color_without_duplicate_events` and `invalid_hex_keeps_last_color_and_opaque_pickers_reject_alpha`; the token rules in `presentation-models/src/tokens.rs` (`parse`, `display`, `accepts`); callers `customization.rs` (theme tokens), `area_panel.rs`, `relation_castle/styles/ui.rs`.

| # | Behaviour |
| --- | --- |
| CP1 | A swatch button 48 × 32 px showing the colour over a checkerboard of eight squares (light and dark grey), with an accent border, named "Choose {title} color", reporting collapsed or expanded |
| CP2 | Beside it a hex field 160 px wide, one line, at most 24 characters, named "{title} color, hex value", showing "#RRGGBB" for an opaque colour and "#RRGGBBAA" otherwise, in capitals |
| CP3 | Activating the swatch shows or hides the channel sliders "Red", "Green", "Blue" (0–255, steps of 1) and, for a picker with transparency, "Opacity" (0–100 %, steps of 1), each labelled and named "{title} Red", … **changed**: they open in a popup above everything (layer 8, `05m` §10), with the square and the strip of CP15 |
| CP4 | Each channel's track shows a gradient from that channel at 0 to 255 with the other channels as they are (opaque for the colour channels). **changed**: not drawn while the content core has no gradients; the square and the strip show the colour space instead |
| CP5 | `Escape` with the keyboard in the picker closes the sliders and gives the keyboard to the swatch |
| CP6 | Moving a channel slider writes the hex text at once; while the field is composing or a paste is pending, the slider snaps back instead |
| CP7 | Typing in the hex field: "#RGB", "#RRGGBB", "#RRGGBBAA" (the "#" optional, spaces around ignored, either case) are taken as soon as they are valid; the swatch, the sliders and the gradients follow |
| CP8 | Invalid text keeps the last valid colour and shows "Use #RGB, #RRGGBB or #RRGGBBAA." (with transparency) or "Use an opaque color: #RGB or #RRGGBB." (without); a valid colour hides the message |
| CP9 | A picker without transparency keeps every colour opaque: a starting colour's alpha becomes full, and eight digits with an alpha below FF are refused |
| CP10 | Its consumer hears each real change once: never an equal colour, never twice for one change |
| CP11 | "", "#12", "#12ggff", "💜ab", "ééé" and, without transparency, "#12345600" keep the colour and show the message; a slider moved afterwards clears it |
| CP12 | The Opacity percentage maps to alpha by × 255 / 100, rounded |
| CP13 | It is at least 260 px wide and takes the rest of its row |
| CP14 | Used by Customization's colour tokens, the Area panel and the relation view's styles |
| CP15 | **added** (`05k`): a saturation–value square and a hue strip; a press on the square takes that saturation and value at the current hue, a press on the strip takes that hue; a grey keeps the hue it was given. The square and the strip are painted by the Stage (`Paint::PickerHsv { hue }`, `Paint::PickerHue`, EL-08); **interim** (EL-07): a press lands on one of the transparent cells over them (16 × 12 and 24) until the Stage drags value regions |
| CP16 | **added**: a value set from outside (another view of the same setting) moves every part of the picker |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| CP3, CP15 | channel sliders open inline under the swatch | a popup with a saturation–value square, a hue strip and the channel sliders | **changed** (`05k`, `05m` §10) |
| CP4 | gradients on the channel tracks | none until the content core draws gradients | **changed** (interim) |

---

## QF. The question form

Sources: `native/question_form.rs` and its test `forms_preserve_edits_validate_required_fields_and_collect_choices`; the backend's rules in `nucleus/src/question.rs`, `question/{schema,choices,answers}.rs`; callers `message_questions.rs` and `fiote/session/questions.rs` (what surrounds the form is the thread's, Boards T68–T69).

| # | Behaviour |
| --- | --- |
| QF1 | Built from a question's form (JSON Schema): a flat object of 1–32 fields smaller than 64 KiB. Anything else is refused with the backend's message: "Use a flat question form smaller than 64 KiB.", "The question has no fields.", "This question uses unsupported form constraints.", "Invalid form constraints.", "Use 1–32 question fields.", "Invalid question field name.", "Unsupported question field type: {name}", "Unsupported question constraint: {name}", "Invalid {key} for {name}", "Conflicting limits for {name}", "Multiple-choice fields need string choices.", "Use 1–64 choices per field.", "Question choices must be distinct strings.", "Unsupported constraint on a question choice.", "Choose one form of choices for each field.", "Unsupported pattern in {name}", "Unsupported field format: {name}", "Multiple-choice fields need 1–64 string choices.", "Required fields must exist in the form." |
| QF2 | Each field shows its title (or its name) followed by " *" when required or " (optional)", in 14 px, then its description in 12 px when it has one |
| QF3 | A yes/no field offers "Yes" and "No" |
| QF4 | A field with choices (`enum`, or `oneOf`/`anyOf` entries with `const` and an optional `title`) offers one button per choice, captioned by its title |
| QF5 | A field with several choices (an array of string choices) toggles each choice in and out of the selection, in the order chosen |
| QF6 | A choice field shows "Selected: {value}" or "No selection", and a "Clear selection" button. **changed**: the selection is written with the choices' titles ("Selected: No", "Selected: left, right") instead of JSON ("Selected: false", "Selected: [\"left\"]"), and chosen buttons are shown chosen |
| QF7 | Any other field is a text input of at most 8,192 characters and 120 px high, named "{title} (required)" or "{title} (optional)" |
| QF8 | A field starts with the given answer, else its default |
| QF9 | Collecting the answers: an empty text answer to an optional field is left out; a string field gives its text; a number or integer field's text must read as a number: "Enter a number for {name}." |
| QF10 | The answers are checked: "Answers exceed 64 KiB.", "The answer contains an unknown field.", "Answer the required field {name}.", "Check the answer for {name}." (lengths, choices, e-mail, number range, integer, item counts, distinct items). **changed**: `pattern` and the `uri`, `date` and `date-time` formats are checked by the backend when the answers are sent, and its refusal names the field (Content has no regular expressions) |
| QF11 | Edits are kept while the form is shown |
| QF12 | Fields appear in the order of their names, because the product's JSON map sorts keys. **changed**: in the form's own order |
| QF13 | What surrounds it belongs to the thread (Boards T68–T69): the prompt, "Review your answers before submitting. They are shared with this thread.", "Submit answers", "Decline", "Cancel question" |
| QF14 | Its licences (regex, url, chrono) are listed with the Sand store's credits. Not carried: the controls use none of them |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| QF6 | "Selected: false", "Selected: [\"left\"]" | "Selected: No", "Selected: left"; chosen buttons shown chosen | **changed** (readable selection) |
| QF10 | every check in the interface | patterns and three formats checked by the backend's refusal | **changed** (`05x`: no backend crate in Content) |
| QF12 | fields sorted by name | the form's order | **changed** |

---

## SE. The schedule editor

Sources: `native/schedule_editor.rs` and its Laboratory case `time_editor_escapes_property_clipping_and_reuses_its_target`; `nucleus/src/schedule.rs` (`TimeValue::parse`, `civil_instants`); callers `protein_area/rows.rs` (a row's date field) and `record_creation.rs`; `protein_area` (`save_date`, field history, `pending`).

| # | Behaviour |
| --- | --- |
| SE1 | A "Date / time" button beside a date field (a Protein Area row's date, a new Record's date) opens the editor |
| SE2 | Opening it again for the same field replaces the open editor |
| SE3 | The editor: the title "Scheduled time" (16 px); the fields "Date (YYYY-MM-DD)", "Time (HH:MM, optional seconds; blank for all day)", "IANA timezone"; a button "Show saved time in this zone"; a status line; the buttons "Apply", "All day", "Clear", "Close" |
| SE4 | It starts from the field's value: a date gives the date and an empty time; an instant gives its date and time ("HH:MM:SS", with fractions when there are any) in the device zone; anything else gives today in that zone and an empty time |
| SE5 | The zone starts as the device's IANA zone, or "UTC" with the status "Device timezone unavailable; using UTC." |
| SE6 | "Apply" with an empty time saves the date if it is an exact YYYY-MM-DD date (years 1–9999), else "Enter an exact YYYY-MM-DD date" |
| SE7 | "Apply" with a time resolves the date, the time (HH:MM or HH:MM:SS, fractions allowed) and the zone: one instant is saved (RFC 3339 with the zone's offset); errors "Unknown IANA timezone", "Enter a valid date and HH:MM or HH:MM:SS time", "This local time does not exist in the selected timezone" |
| SE8 | A time that occurs twice: "This time occurs twice. Choose its timezone offset:" and one button per instant, showing it; pressing one saves it |
| SE9 | "All day" empties the time and applies |
| SE10 | "Clear" saves an empty value |
| SE11 | "Close" closes without saving |
| SE12 | "Show saved time in this zone" shows the saved instant's date and time in the zone typed: "Enter a valid IANA timezone"; "The saved endpoint has no precise time" (a date or nothing saved); then "Showing the saved instant in the selected zone" |
| SE13 | Saving a Record's date writes the Record, keeping the field's history; a refusal is shown in the status and the editor stays open. **changed**: the edit is shown at once and confirmed by its receipt ("Saving…"); the editor closes when the backend confirms (`05f` §8) |
| SE14 | Saving a field that is not a Record's sets its text; "Scheduling field is closed" when it went |
| SE15 | Saving closes the editor |
| SE16 | It is 340 px wide (the viewport's width less 16 px where that is narrower), under its field with a 4 px gap, kept 8 px inside the viewport, at most the viewport's height less 16 px, and scrolls |
| SE17 | It is drawn above everything, never clipped by the property that holds the field |
| SE18 | It closes when its field goes away |
| SE19 | While it holds edits not yet applied (a field changed, composing or pasting), its Protein Area counts it as pending |
| SE20 | Values longer than 64 bytes are refused: "Scheduling time exceeds 64 bytes" |
| SE21 | **changed**: a popup pinned to the screen (layer 8, `05m` §10), placed by the Stage; **added**: `Escape` closes it and gives the keyboard to its button |

### Where the new core changes what the user sees

| Lines | Today | On the new core | Default |
| --- | --- | --- | --- |
| SE13 | the Record is written and checked at once; a refusal keeps the editor open | the edit shows at once; the editor waits for the receipt ("Saving…"), closes on success, shows a refusal | **changed** (`05f` §8) |
| SE16, SE17, SE21 | a panel in the Box's own layer, placed from the field's bounds | a popup placed by the Stage, above everything | **changed** (`05m` §10 layer 8) |

The time-zone database is the Program's (`set_zones`): Content has none (`05x`). SE19 (pending) is
read by the Protein Area, Content's component; the editor offers it when that component moves.
