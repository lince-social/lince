# Hand-off: `lince-controls`

The shared controls on the content core — dropdown, slider, colour picker, question form, schedule
editor — as ordinary components any component composes (`05u` #38: interface controls are ordinary
elements). Owned by the Elements workstream (guard name `elements`). Decisions for this crate and
`lince-workspace` are in `crates/workspace/DECISIONS.md` (EL-01…EL-33).

## Theme, round 2 (29 November: the old themes and tokens back)

The owner: the basic elements must take the tokens their old counterparts took (`51684cbe`), with
nothing hardcoded and theme use as cheap as possible. What changed (the section below still holds
for the mechanism):

- **The elements' tokens are the old ones** (`look`): every basic element draws from Surface, Ink,
  Accent, Warning, Error; a canvas item's frame from the Sand tokens (`look::sand_visual`); buttons
  and fields take Control border / Button roundness; tooltips Tooltip roundness; a slider's track
  Canvas grid. The invented mixes (muted text, a raised step, a selected tint) are gone: `MUTED` is
  Ink, `SELECTED` is an Accent fill, `BORDER` is Accent. In a styled item's table the Ink slot holds
  its Sand text (`theme::table`), the old `text_token` rule.
- **The old panel kit** (`look::frame`, `castle_frame`, `field`, `wrap_row`, `stack`, `button`) and
  **the old icons** (`icon`: the 46 SVGs, tinted pictures through `World::glyph_image`).
- **Efficiency.** Items share a scope per class (type + own values: `World::set_item_theme(item,
  Some((class, table)))`), so a theme switch resolves one table per class, in one walk over the rows
  (`World::set_themes`), never per item. GPU styles held by visuals are counted; one let go goes back
  for reuse once a chunk replaced after it has come back through the free ring (`Styles::gpu_witness`),
  so the Stage's 4,096-entry style table does not grow with switches or overrides. Fixed sizes and
  paddings may name a token (`theme::size`, `size_plus`). Measured in `tests/theme_switch.rs`.

## Theme (28 November, the Theme workstream; code only — see "State")

One theme value on the Content side; controls and components read it; a change restyles what is on
screen in place. The tokens, the four colour schemes and the inheritance are the product's
(`lince_presentation_models::tokens`, used as it is; this crate now depends on its `tokens` feature).

**How it works.** A colour in a style is a literal (`style::rgba`) or a *reference* to a token: a
`u32` constant with an alpha byte of 0 and a low part that is not 0, which no premultiplied literal
has. Content's style tables (`crates/content/src/style.rs`) keep every style as authored and as
resolved against the theme, so layout and the encoder read what they always read. `World::set_theme`
resolves the tables again in place and marks the rows to be drawn again (laid out again only when a
size changed): no tree is rebuilt, every row keeps its style id, and nothing runs at rest. Gaps,
padding and text sizes are multiplied by the theme's ratios (`Spacing`/8, `Padding`/8,
`Text size`/16) inside the tables; a terminal's and a code view's text keep their authored size
(`Styles::intern_text_fixed`). An item with a Sand type or values of its own gets a table of its own
(`World::set_item_theme`): its rows take styles resolved against it, template instances too.

**The calls a component uses** (`lince_controls::theme`, re-exported by `look` where noted):

| Need | Call |
| --- | --- |
| a colour in a `Visual`, a `TextStyle`, a text span, a `Stroke`, an arrow | `look::token(Token::SandBackground)`, `look::mixed(Token::Surface, Token::Ink, 2)` (a/15 of the way), `look::faded(reference, alpha)`; or the shared look's constants, which are such references: `INK`, `MUTED`, `ACCENT`, `DANGER`, `WARNING`, `PANEL`, `SURFACE`, `SELECTED`, `BORDER`, `TRACK`, `HOVER_TINT` |
| a control's corner radius and border in a `Visual` | `look::RADIUS`, `look::EDGE`; another number token: `look::length(Token::TooltipRoundness)` |
| a number a component computes with (a width, a size it places by) | `theme::number(w, Token::PanelWidth)` inside a computation: it runs again when the theme changes |
| the literal a reference stands for (for what is not a style: a colour sent to the Stage) | `theme::literal(w, reference)`, tracked likewise; untracked: `w.theme().colour(reference)` |
| gaps, padding, text sizes | nothing: write them as before |
| the theme itself | `theme::themes(w)` → `Themes`: `settings` (tracked), `update`, `set`, `set_item(item, ItemStyle { kind, own })`, `resolve(item, token)` → (value, the level that gave it) |

A crate that does not depend on this one (`lince-components`) uses `lince_content::theme::{colour,
mixed, faded, length, slot}` (`crates/components/src/look.rs`).

**Rules.** A reference is only for Content: never send one to the Stage, the scene or a file
(`World::set_edges` resolves; a summary colour, a `SpawnRow.colour` and the like must be literals:
resolve with `theme::literal`). Never take a reference's channels apart (`c >> 24`, alpha math):
resolve first. To change one part of an interned style and intern it again, start from the style as
authored (`Styles::v_src`, `t_src`, `l_src`), not from the resolved one, or the rest stops following
the theme. A component that measures text itself resolves the style first
(`w.styles.resolved_text(scope, style)`; `crates/workspace/src/tooltip.rs`).

**Who owns the value.** `Themes` is a World extension. The Program restores it before anything is
built (`crates/interface/src/theme.rs`: the scene's global setting `theme`; a Sand's own values in its
placement's `theme.tokens`, with its Sand type, when it is declared) and saves it at the end of a
turn in which it changed. The Customization page (`crates/workspace/src/customization.rs`)
changes it. The theme's canvas tokens and a workspace's own colours reach the Stage through
`interface/src/background.rs` only.

**State.** Written without a compiler after the owner's order of no cargo (28 November):
`lince-content` passed `cargo check --tests` with the core in it; `lince-controls`,
`lince-components`, `lince-workspace` and `lince-interface` were never compiled with these
changes, and no test was run. `Cargo.lock` gains this crate's dependency at the next build. Tests
written beside the code: `content::theme`, `controls::theme`, `lince-workspace::customization`,
`next::theme`. Tests elsewhere that compare a style's colour with a look constant now compare a
resolved colour with a reference: compare with `w.theme().colour(look::INK)`.

**Known limits.**
- *Style slots.* The Stage's style table is append-only (4096 slots) and a border colour is part of
  a GPU style: every new border colour a theme change brings takes slots for good. The page
  therefore applies a dragged value only once it rests (200 ms). Hundreds of distinct accent,
  surface or ink colours in one run could fill the table (a full table draws plain rectangles). A
  reusable range of slots for themed styles is the Stage's to offer.
- *Padding used as geometry.* The ratio multiplies every padding: where a padding reserves room
  measured in px (the edit panel's `RESERVE` under its frame), a theme whose Padding is not 8
  (Comfy Pink, Moss) moves it by a few px.
- *Not applied:* the icon tokens (the interface draws no icons yet), the canvas pattern (the grid's
  strength is render's; see `interface/src/background.rs`), the tiling window gap (the page saves the
  scene's `tiling.gap`; the Stage takes a gap only inside a whole saved arrangement — a Stage call
  setting a strip's gap is the Shell's).
- *Per-item values* are saved for store items (what `interface/src/store.rs` declares); a Record card
  inside an Area and the default elements take the shared theme.
- *Sand tokens.* The Sand kinds in `crates/sands` read `Sand background`, `Sand border` and
  `Sand text` (`sand::SAND_FILL`, `SAND_EDGE`, `SAND_INK`, `SAND_MUTED`; the sweep of 28 November,
  never compiled), as do the summary cards and `components::look::CARD`. `Sand roundness` and
  `Sand border thickness` are not read: their defaults are 0, and a Square with no edge on a canvas
  of its own colour would not show — the Squares keep 4 px corners and a 1 px edge until that is
  decided. `Sand width` and `Sand height` are not read either (a new Sand's size is the store's).

**The sweep of the literals** (done on 28 November, one commit a crate; code only, never
compiled). What `grep -n 'rgba(' crates/<crate>/src` still finds is literal on purpose:

| Crate | Done | Left literal, and why |
| --- | --- | --- |
| `lince-records` | `kit`'s colours are the shared look's references, with `EDGE`, `EMPHASIS`, `CODE_FILL`; the description's Markdown look and the Record card's border read them | the card's shadow (no token); `rules::literal` (a rule's colour is data) |
| `lince-boards` | `kit` likewise (`EDGE`, `EMPHASIS`, `CODE`, `CODE_FILL`); the messages' Markdown look | the notification panel's two shadows |
| `lince-instinct` | the reader's Markdown look | — |
| `lince-files` | nothing to change | a document's page (white paper under rendered pixels); a run's output (a terminal's palette) |
| `lince-life` | the Time Castle's face: `face::Look::themed(w, item)` gives the Clock tokens and the Sand background as literals (a tracked read: the drawing effects run again), `face::FACE`/`EVENTS`/`PRESENT`/`SECONDARY` are references for styles; `Ctx` carries no look | `Look::default()` (TC93's light values, for what has no World) and `from_hsl` (a computed colour) |
| `interface` | `area_draw` (`LINE` the accent, `VEIL` the accent at 10/255), `effect_editor::SMALL` | the two fixtures' ink in `programs.rs` (test programs); `canvas_host/native_parts.rs` (token values, codex's) |
| `components` | `editor.rs`: text, page, find bar, file status, `FINDING` (the error colour); `protein.rs`: the Area's frame (Sand background, card's edge), a spawned card's colour (resolved for the Stage), the default arrow and its label (references; the effect follows the theme) | `editor.rs`'s syntax table and `terminal.rs`'s palette (data) |
| `lince-sands` | the Sand tokens (see "Known limits") | — |
| `lince-workspace` | — | the two scrims (`confirm::DIM`, `chooser::DIM`), the picker's swatch and an Area's own colour (data) |
| `controls` | — | `look::SCRIM`, the shadows, `colour.rs`'s white square, checkerboard and markers |
| `lince-ide`, `lince-insight`, `lince-trust`, `lince-desktop-settings` | no literals | — |
| codex's (`lince-fiote-castle`, `lince-spaces`, `lince-sync`, `lince-media-components`) | not touched | — |

Tests that compare a drawn colour with a constant must compare with the resolved colour:
`crates/life/tests/castle.rs` still expects `Look::default().present` and `look::INK` where
the castle now draws `Theme::default().colour(face::PRESENT)` and the resolved ink.

## Round 4 (2026-11-28, Elements active again)

**A popup's Escape reaches controls made after the popup opened, text fields among them**
(`popup::escape_closes`; EL-58 in `crates/workspace/DECISIONS.md`). Records' change below
reached rows built later through the item's root, which hears the keys a focused control leaves;
a text field does not leave Escape (it gives the keyboard up), so a field made later kept its own.
Now one effect per call follows the focus (`World::focus_tracked`): a focusable control under the
popup's root that takes the keyboard and does not carry the popup's handler yet is given it then,
before its own keys — Content runs what a change of focus made before it handles the next input
event, so it is there for the first key. A control is given the handler once (the one made for it
is remembered and compared by identity). Callers need no change. Left: a key handled in the same
batch as the Stage's own move of the keyboard into the item (Tab from another element) goes to the
field's own Escape; the next one closes the popup. Test:
`controls::popup_escape_closes_from_a_text_field_made_after_the_popup` (a field made later reached
by a press and by Tab, a part made again while the popup is open, a field built with the popup).

**The dropdown's menu closes when the keyboard leaves the dropdown** (DD11, as in the product;
it was "changed" until Content could tell of the focus). One computation per dropdown follows the
focus only while its menu is open (`State::is_open`): the keyboard on another control closes the
menu; on the toggle, in the menu, or nowhere, it stays (a press outside is the Stage's to close).
Opening a menu and choosing in it re-run one computation more each (`tests/costs.rs`: ≤ 2 and
≤ 4, and still the same with 7 other dropdowns). Test:
`controls::dd_the_keyboard_leaving_the_dropdown_closes_its_menu`.

**A page built again keeps an open menu open.** A component that builds its page anew from each
answer (the Topology Castle) disposed the dropdown with its open menu, so the menu snapped shut
whenever an answer landed while it was open (case 029 met it twice: the room and the wall added
by the press before). Now a dropdown going while its menu is open leaves the popup shown and hands
it over (`Handover`): the dropdown of the same name the new page makes in the same item opens its
own menu in the next turn — its toggle laid out by then — with its choices, the keyboard back on
the choice it was on (a long menu's highlight too) or on the toggle, and the old popup closes in
the same transaction. With no such dropdown, the popup closes in the next turn. A dropdown whose
choices change in place still closes its menu (DD: new choices). Tests:
`controls::dd_a_page_built_again_keeps_its_open_menu_and_the_keyboard_on_its_choice`,
`controls::dd_a_long_menu_built_again_keeps_its_highlighted_choice`.

**State at the round's early end** (the owner's decision of 28 November): both changes above are
tested (22 tests on the stage double and 1 on the real Stage's null host passed at 10:27 on the
tree of 3b322be3) and not measured — no figures were taken for them; the dropdown's rows in
`crates/workspace/HANDOFF.md` ("Measured") are from before DD11's extra computation.

**The parity check of the five controls against the product (main's queue item 5) was not done:**
the owner parked parity work on 28 November. What a first pass found, for whoever takes it up:

- The user-visible strings of the product's five modules (`native/dropdown.rs`, `slider.rs`,
  `color_picker.rs`, `question_form.rs`, `schedule_editor.rs`) all have their counterpart here;
  the dimensions of the slider and the colour picker match the product's.
- The Stage drags the slider's track and the picker's square and strip since round 2 (EL-07,
  EL-08), and the tests drive them (`Rig::drag_value`).
- Missing: **CP4**, the channel tracks' gradients — the Stage's primitive shader still culls
  `PrimKind::Gradient` ("later packages", `crates/stage/shaders/prim.wgsl`) and Content's `Paint`
  has no gradient, so it needs render's part first; **SE19**, the editor counted as pending by its
  Protein Area (the Area's to read); the mandatory Protein case on this dropdown (`05am` §3).
- Not compared line by line: the question form's and the schedule editor's behaviour beyond their
  strings and limits.

## 27 November 2026 (Records under main's one-off; Elements paused)

`popup::escape_closes(w, root, f)` now also covers controls made after it is called. It wrapped
only the focusable controls that existed then, so Escape on a row of a list filled later — where
a press leaves the keyboard — only took the focus away (found in the Record components' assignee
picker; Boards' date picker carried its own root handler for the same reason). It still wraps the
existing controls (their Escape comes before their own keys), and it puts one handler on the root
of `root`'s item, which Content gives the keys a focused control leaves and every key while the
keyboard is in the item with nothing focused: Escape there runs `f` when the focused control is
under `root`, or nothing in the item is focused. The handler ends with the scope that called
`escape_closes` (`on_cleanup`), keeps the root's earlier key handler, and never runs with the
wrapped one (a control that uses Escape does not leave it). A field made later still uses its own
Escape. Callers need no change; a component's own root handler for Escape (as in
`crates/boards/src/date_picker.rs`) is no longer needed. Test:
`controls::popup_escape_closes_from_a_row_built_after_the_popup` (a row built later, a control
that existed, nothing focused).

## Round 9 (2026-11-26, Content under main's one-off; Elements paused)

`look::hover_visual(w, n, rest, hovered)` and `look::HOVER_TINT`: a hover highlight on Content's
`World::on_hover` (C-119), the Stage telling only when the pointer enters and leaves. Overview's
buttons use it (lince-workspace EL-53); any control here can.

## Round 8 (2026-11-26, Content under main's one-off; Elements paused)

Nothing changed in this crate. The round's Elements work is in `crates/workspace` (EL-51
Overview's live previews, EL-52 the not-responding notice on its window). Content's scroll groups
(`World::share_scroll`, C-113) are there for any control whose parts live in two elements.

## Round 7 (2026-11-26, Content under main's one-off; Elements paused)

Nothing changed in this crate. The round's Elements work is in `crates/workspace` (EL-48
flat and 3D, EL-49 the picker's last folders, EL-50 the refused-command notice, and its real-Stage
tests made robust under load; its HANDOFF). Content's new timer (`World::after`, C-109) is there
for any control that must change by itself after a while.

## Round 6 (2026-11-26, Content under main's one-off; Elements paused)

Clippy clean (`--all-targets --no-deps`): the slider's step check uses a range's `contains`. The
round's Elements work is in `crates/workspace` (EL-43–EL-46, its HANDOFF): the tutorial's
gate marks what only navigates with Content's `World::set_navigates`, which any control here can
use too (none needed it).

## State (2026-11-26, round 3)

| Control | Module | Parity | Status |
| --- | --- | --- | --- |
| Dropdown | `dropdown.rs` | DD1–DD16 | built; `Role::ComboBox` with `expanded`; the menu is a popup the Stage places (`World::popup`); keyboard per EL-06; past 64 choices a virtual list with a highlight (EL-42) |
| Slider | `slider.rs` | SL1–SL12 | built; `Role::Slider` with value and range; the track is one value region the Stage drags (`Handlers::value`, stage DS-33): its thumb is its own node, the drag stops on the range's steps (EL-07) |
| Colour picker | `colour.rs` | CP1–CP16 | built; the square and the strip are painted by the Stage (`Paint::PickerHsv`, `Paint::PickerHue`) and are value regions, with a ring and a marker the Stage moves; the hue stays exact through a drag (EL-08) |
| Question form | `question.rs` | QF1–QF14 | built; `pattern`/`uri`/`date`/`date-time` left to the backend's refusal (EL-09) |
| Schedule editor | `schedule.rs` | SE1–SE21 | built; time zones from the Program (`Zones`), UTC only without (EL-10) |

Everything goes through Content's committed element methods: a popup is declared
(`World::declare`, so the Stage makes its placement with no round trip), built at once and placed
against its control with `World::popup`, closed with `close_popup`; its id comes from
`World::alloc_item`, and a closed popup's id is used again for the next one (the Stage never
recycles a placement's row, EL-29); a press outside the chain closes it
(`ShellEvent::PopupDismissed` through `on_shell`); `set_paint` for the picker; `Handlers::value` for the slider and the picker's square and strip;
the Slider and ComboBox roles. Shared parts: `look.rs` (colours, text styles, buttons, inputs,
`keyed` children; an element's body in edit mode only, `edit_body`, for stage DS-38; tooltips,
`tip` and `tip_label`; help behind the tooltip setting's info marks, `help`, TT4–TT8),
`popup.rs` (one chain of popups open at a time, `escape_closes`), `screen.rs` (ids while the Stage
grants none, and the `place_popup` rule the tests' Stage double uses; its interim queue of requests
went once Content carried the tutorial's cut-out, `World::highlight`, 26 November).

### Measured

See `crates/workspace/HANDOFF.md` ("Measured"): the controls are measured with the workspace
components by `crates/workspace/examples/measure.rs`, and their computation bounds are asserted in
`tests/costs.rs` here.

## API (what other component crates use)

```rust
use lince_controls::{dropdown, select, DropdownDef, slider, SliderDef, colour_picker,
                     question_form, Form, Schema, schedule_button, ScheduleTarget, set_zones, Zones};
dropdown(w, parent, DropdownDef { name, placeholder }, choices_fn, selected_fn, on_choose) -> toggle
select(w, parent, name, options, value: Signal<usize>) -> toggle
slider(w, parent, title, SliderDef::new(start, end, step, decimals, suffix), value: Signal<f64>) -> Option<track>
colour_picker(w, parent, title, value: Signal<[u8; 4]>, alpha: bool) -> swatch
question_form(w, parent, schema_json, initial_json) -> Result<Rc<Form>, String>
form.answers(&w) -> Result<String, String>  // read without changing the form
form.submit(&mut w) -> Option<serde_json::Value>  // show validation beside the answers until corrected
schedule_button(w, parent, ScheduleTarget::Cell { record, field } | ScheduleTarget::Field(node)) -> button
set_zones(Rc<dyn Zones>)   // the Program's time-zone database
lince_controls::popup::{open, close, close_all, close_for, escape_closes, PopupDef}   // for a component's own popups
```

## Build, test, measure

Inside the dev shell:

```
nix develop .#interface -c cargo test -p lince-controls
```

- `tests/controls.rs`: every control through the test protocol on the stage double; `tests/common`
  plays the Stage's part of popups (`Popup`, `ClosePopup`) and of value drags (`Rig::drag_value`:
  `UiEvent::Value` Begin, Move, End; `Rig::value_track`: the region and track a control publishes).
- `tests/null_stage.rs`: a dropdown on the real Stage's null host (no GPU): a real press opens the
  menu as a popup the Stage places in the screen layer, the keys choose in it, a press outside
  closes it, opening it again takes the closed menu's id and placement row (EL-29), and nothing is
  composed while idle at every step.
- `tests/costs.rs` (`05ah` step 6): the computations one slider step, menu, choice, hex value and
  form answer re-run, each under a bound, and the same with 23 other sliders, 7 other dropdowns,
  120 choices, 7 other pickers and 31 other fields.
- Unit tests in `src/` check the rules (snapping, hex, HSV, form rules, civil dates, popup
  placement).
- Measurement: `crates/workspace`'s `measure` example (see that crate's hand-off).

## Remaining, in order

**Parked by the owner's decision of 28 November** (the work now is the frontend's performance
refactor; new elements and parity work wait). The order is kept for whoever takes it up:

1. **The parity check of the five controls against the product** (main's round-4 queue): not
   done; a first pass is in "Round 4" above (the table's stale lines, what is missing).
2. **The channel tracks' gradients (CP4)**: written by render on 28 November, never compiled or
   run — `Paint::Gradient` in Content, `channel_ends` and one effect per track in `colour.rs`, the
   Stage's splice in `gpu/gradient.rs`. They show only with `LINCE_UNVALIDATED_GPU=1` (the gate of
   unvalidated GPU paths, stage DR-89); a normal start keeps the plain tracks until the path is
   validated (`crates/stage/HANDOFF.md`, "Gated GPU paths").
3. **The mandatory Protein case** (`05am` §3) on this dropdown, once the Protein Area's filter
   editor moves to it.
4. **A popup's Escape in the one case left** (EL-58): a key handled in the same batch as the
   Stage's own move of the keyboard into a popup goes to a late field's own Escape. An item-level
   key hook in Content (keys seen before the focused control) would close it.

(DD11, the menu closing when the keyboard leaves the dropdown, is done: round 4.)

Known limitation: the popup chain and the closed popups' ids are kept per thread, so one `World`
per Content thread.

## Language (28 November; chunk 5b's `app.rs` and `ithkuil.rs`; code only, never compiled or run)

**What it is.** The interface's language (English, Brazilian Portuguese, Ithkuil) is one value on
the Content thread, beside the theme: `crates/content/src/lang.rs`. The catalogue is
`lince-i18n`'s, unchanged (404 keys, `Token`).

**The call a component uses for a label:**

```rust
look::button(w, row, look::tr(look::Tr::Save), move |w| ..);   // lince-controls' re-export
kit::label(w, col, 13.0, kit::INK, kit::tr(kit::Tr::FeatureMeanings));   // lince-boards' re-export
lince_content::lang::tr(lince_content::lang::Token::Save)       // the function itself
```

- `tr(Token) -> &'static str`: a plain function (no `World`, so it can sit inside a call that
  already borrows it). It reads a thread-local once, when the row is built: nothing at rest.
- A label with a key in the catalogue uses it; **a label with no key stays an English literal.**
- `tr_text("Edit mode") -> &str`: for a name that comes as English text — a table of constants,
  the Program's command names, the control a lesson's step names. The text itself when the
  catalogue has no key; nothing is looked up in English.
- Name constants that tests, lessons and the test driver look for (`toolbar::EDIT_OFF`,
  `picker::CANCEL`, ..) stay English constants; what is shown is `tr(..)`. `tutorial::find` finds
  a step's control by its English name or by that name in the interface's language.

**How it changes.** `World::set_language(Language)` builds again every item that has rows, each
by its own builder, in the same turn (as `World::set_builder` does for one item): view state kept
apart from rows, queries and text sessions stay. The same language changes nothing. A computation
outside every item that holds translated text calls `w.track_language()` (as `track_theme`).
`World::language()` and `lang::language()` read it. A new `World` starts in English.

**Who sets it.** The Program (`crates/interface/src/window.rs`): the Cell's setting, read while the
Cell opens (`lince_i18n::initialize`, codex's lines), is posted to Content right after
(`set_language`). **Left, in codex's crate:** the Configuration component
(`crates/spaces/src/configuration.rs`) saves a new language but does not call
`w.set_language` yet, so a change made there applies at the next start; that one call is still to be added.

**The Ithkuil script.** No GPU code: the script is a font. `IthkuilBasic.ttf` is face 7 of the
Program's font table (`window::SCRIPT_FACE`, `World::set_script_face`). When Ithkuil is chosen, a
label with fixed text (`World::label`, so every `look::label`, `look::button`, ..) whose text is
an Ithkuil word of the catalogue is set in that face with the word's encoding
(`lince_ithkuil::render`; the face's own substitutions compose the characters, shaped by Parley
like any word). `World::text_of` (accessible names, the test protocol) still gives the word in
Latin letters. Known limits: the catalogue has six Ithkuil words (the rest falls back to English,
as before); a label kept up to date by a computation (`bound_label`) shows the word in Latin
letters; a word with digits would be cut at them by the label path's number pieces
(`TextSys::placed_word`) — none of the six has any; the text is not searched for words inside a
longer label.

**The sweep: where labels use the catalogue, and where not yet.** A site is one exact edit:
`"Save"` becomes `look::tr(look::Tr::Save)`. `python3` over the catalogue's English texts found
the sites (string literals equal to a catalogue text, outside tests):

| Crate | State |
| --- | --- |
| `controls` | done (the schedule editor's four; nothing else has a key) |
| `lince-workspace` | done: edit panel, toolbar, confirmations, customization, overview, pickers, refusals, switcher, tutorial card, item bar's Delete, Areas page, shortcut editor (command names and the reference through `tr_text`). Left as English: `lib.rs`'s default elements' titles, `palette::STAGE_COMMANDS`, `areas::Component::label`, `item::bar::ORDER` (tables of constants) |
| `lince-boards` | done: notifications, ontology, the threads' Edit, Delete, Cancel, Remove and Stop, the call bar's Close, the calendar's Apply. Left as English: the calendar's and the date picker's "Start" (beside "End", which has no key; the catalogue's `Start` is the verb), the composer's accessible name "Message" (not shown), `ontology/knowledge.rs`'s `UPDATE_FIELDS` and `ontology::TABS` (tables of constants) |
| `lince-records` | done: the plain buttons and status lines (`kit::tr`: Loading, Saving, Cancel, Back, Remove, Stop, Save), `body.rs`'s Cancel. Left as English: labels that are also names tests and lessons look for (the Protein editor's presses, `create::Input`, `view::Prop`, the query's field names, the description's accessible names "Description") |
| `lince-life` | Karma's, Frequency's and the Time Castle's buttons, tips and status lines done; left: tables of column names, the fields' names, the confirmations' verbs, the Time Castle's title |
| `lince-files` | done: the explorer's toolbar and "Ready", the viewer's Open, Previous and Next (`tr_text`), the chooser's Cancel, the command history's Stop. Left as English: the zoom buttons' accessible names (not shown) |
| `lince-ide` | done: the toolbar and the closing question (through `tr_text`), Disconnect, "Saving…". Left as English: `lang.rs`'s table of diagnostic severities |
| `components` | done (`look::tr`, `look::tr_text`, `look::Tr` re-exported by `components::look`): the castles' Add and Delete, the editor's "Saving…", the Kanban's Settings, Resume, Apply, Cancel, the organ's Delete, the Protein Area's "Loading…", its panel's Square, Edit, Up, Remove, Cancel, the Todo focus's title, "Use Protein", "Refresh", the ids toggle, "Undo completion", "Add task". Left as English: accessible names set apart from the label (tests and lessons look for them), `kanban::COLUMNS`, the "Due"/"Start" pair, the Todo focus's status constants (`CONNECTING`, `LOADING`: compared as text), `on`/`off` inside the panel's sentences |
| `lince-insight` | done: Laboratory, "Download and restart", "Check for updates", the fallback title "Source", Pause/Resume of an Area, on/off of Inspection's toggles. Left: JSON keys, the revision "unknown" (data) |
| `lince-trust` | done: Stop; the section tabs' labels through `tr_text` (`state::SECTIONS` stays the English names). Left: JSON keys and states inside result lines (data) |
| `lince-desktop-settings` | done: the opening rules' Edit and "Loading…". Left as English: the words inside `model.rs`'s summaries (the model is free of Content; the sentences have no key) |
| `lince-sands` | done: `settings::RESET` shown through `tr_text`. `sand::SQUARE` is an accessible name: English |
| `lince-instinct` | done: the reader's Find |
| codex's: `lince-sync` (33), `lince-spaces` (25), `lince-fiote-castle` (18), `lince-media-components` (4) | not touched; `lince-spaces` reads `Token::text()` (the language of the start) |

Also not done: the lesson targets in `crates/interface/src/instinct.rs` and the Program's command
names stay English text (looked up with `tr_text` where shown); item titles given to
`World::declare` are English; the catalogue's `VocabularyLanguageHelp` and `RestartRequired`
still say "restart Lince".
