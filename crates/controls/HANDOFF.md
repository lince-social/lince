# Hand-off: `lince-controls`

The shared controls on the content core — dropdown, slider, colour picker, question form, schedule
editor — as ordinary components any tool composes (`05u` #38: interface controls are ordinary
elements). Owned by the Elements workstream (guard name `elements`). Decisions for this crate and
`lince-tools-workspace` are in `crates/tools-workspace/DECISIONS.md` (EL-01…EL-33); the parity
lists are in `PARITY.md` here.

## 27 November 2026 (Records under main's one-off; Elements paused)

`popup::escape_closes(w, root, f)` now also covers controls made after it is called. It wrapped
only the focusable controls that existed then, so Escape on a row of a list filled later — where
a press leaves the keyboard — only took the focus away (found in the Record tools' assignee
picker; Boards' date picker carried its own root handler for the same reason). It still wraps the
existing controls (their Escape comes before their own keys), and it puts one handler on the root
of `root`'s item, which Content gives the keys a focused control leaves and every key while the
keyboard is in the item with nothing focused: Escape there runs `f` when the focused control is
under `root`, or nothing in the item is focused. The handler ends with the scope that called
`escape_closes` (`on_cleanup`), keeps the root's earlier key handler, and never runs with the
wrapped one (a control that uses Escape does not leave it). A field made later still uses its own
Escape. Callers need no change; a tool's own root handler for Escape (as in
`tools-boards/src/date_picker.rs`) is no longer needed. Test:
`controls::popup_escape_closes_from_a_row_built_after_the_popup` (a row built later, a control
that existed, nothing focused).

## Round 9 (2026-11-26, Content under main's one-off; Elements paused)

`look::hover_visual(w, n, rest, hovered)` and `look::HOVER_TINT`: a hover highlight on Content's
`World::on_hover` (C-119), the Stage telling only when the pointer enters and leaves. Overview's
buttons use it (tools-workspace EL-53); any control here can.

## Round 8 (2026-11-26, Content under main's one-off; Elements paused)

Nothing changed in this crate. The round's Elements work is in `crates/tools-workspace` (EL-51
Overview's live previews, EL-52 the not-responding notice on its window). Content's scroll groups
(`World::share_scroll`, C-113) are there for any control whose parts live in two elements.

## Round 7 (2026-11-26, Content under main's one-off; Elements paused)

Nothing changed in this crate. The round's Elements work is in `crates/tools-workspace` (EL-48
flat and 3D, EL-49 the picker's last folders, EL-50 the refused-command notice, and its real-Stage
tests made robust under load; its HANDOFF). Content's new timer (`World::after`, C-109) is there
for any control that must change by itself after a while.

## Round 6 (2026-11-26, Content under main's one-off; Elements paused)

Clippy clean (`--all-targets --no-deps`): the slider's step check uses a range's `contains`. The
round's Elements work is in `crates/tools-workspace` (EL-43–EL-46, its HANDOFF): the tutorial's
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

See `crates/tools-workspace/HANDOFF.md` ("Measured"): the controls are measured with the workspace
tools by `crates/tools-workspace/examples/measure.rs`, and their computation bounds are asserted in
`tests/costs.rs` here.

## API (what other tool crates use)

```rust
use lince_controls::{dropdown, select, DropdownDef, slider, SliderDef, colour_picker,
                     question_form, Form, Schema, schedule_button, ScheduleTarget, set_zones, Zones};
dropdown(w, parent, DropdownDef { name, placeholder }, choices_fn, selected_fn, on_choose) -> toggle
select(w, parent, name, options, value: Signal<usize>) -> toggle
slider(w, parent, title, SliderDef::new(start, end, step, decimals, suffix), value: Signal<f64>) -> Option<track>
colour_picker(w, parent, title, value: Signal<[u8; 4]>, alpha: bool) -> swatch
question_form(w, parent, schema_json, initial_json) -> Result<Rc<Form>, String>;  form.answers(&w) -> Result<String, String>
schedule_button(w, parent, ScheduleTarget::Cell { record, field } | ScheduleTarget::Field(node)) -> button
set_zones(Rc<dyn Zones>)   // the Program's time-zone database
lince_controls::popup::{open, close, close_all, close_for, escape_closes, PopupDef}   // for a tool's own popups
```

## Build, test, measure

Inside the dev shell, one job, through the shared guard (`07-workstreams` §3–4):

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-elements CARGO_BUILD_JOBS=1 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh elements test -p lince-controls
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
- Measurement: `crates/tools-workspace/scripts/measure.sh` (see that crate's hand-off).

## Remaining, in order

1. **The channel tracks' gradients (CP4)**, when the content core draws gradients. (The slider and
   the picker's square and strip are on the Stage's value dragging since 7f699ef9.)
2. **DD11.** The menu closing when the keyboard leaves the dropdown, through
   `World::focus_tracked`, if the owner wants the product's behaviour back (today **changed**: a
   press outside, another popup, new choices or the toggle's rows going close it).
3. **The mandatory Protein case** (`05am` §3) on this dropdown, once the Protein Area's filter
   editor moves to it.

Known limitation: the popup chain and the closed popups' ids are kept per thread, so one `World`
per Content thread.
