# Hand-off: `lince-controls`

The shared controls on the content core — dropdown, slider, colour picker, question form, schedule
editor — as ordinary components any tool composes (`05u` #38: interface controls are ordinary
elements). Owned by the Elements workstream (guard name `elements`). Decisions for this crate and
`lince-tools-workspace` are in `crates/tools-workspace/DECISIONS.md` (EL-01…EL-33); the parity
lists are in `PARITY.md` here.

## State (2026-11-24)

| Control | Module | Parity | Status |
| --- | --- | --- | --- |
| Dropdown | `dropdown.rs` | DD1–DD16 | built; `Role::ComboBox` with `expanded`; the menu is a popup the Stage places (`World::popup`); keyboard per EL-06 |
| Slider | `slider.rs` | SL1–SL12 | built; `Role::Slider` with value and range; a press on the track lands on one of ≤ 32 parts until the Stage drags value regions (EL-07) |
| Colour picker | `colour.rs` | CP1–CP16 | built; the square and the strip are painted by the Stage (`Paint::PickerHsv`, `Paint::PickerHue`) under pressable cells (EL-08) |
| Question form | `question.rs` | QF1–QF14 | built; `pattern`/`uri`/`date`/`date-time` left to the backend's refusal (EL-09) |
| Schedule editor | `schedule.rs` | SE1–SE21 | built; time zones from the Program (`Zones`), UTC only without (EL-10) |

Everything goes through Content's committed element methods: a popup is declared
(`World::declare`, so the Stage makes its placement with no round trip), built at once and placed
against its control with `World::popup`, closed with `close_popup`; its id comes from
`World::alloc_item`, and a closed popup's id is used again for the next one (the Stage never
recycles a placement's row, EL-29); a press outside the chain closes it
(`ShellEvent::PopupDismissed` through `on_shell`); `set_paint` for the picker; the Slider and
ComboBox roles. Shared parts: `look.rs` (colours, text styles, buttons, inputs, `keyed` children),
`popup.rs` (one chain of popups open at a time, `escape_closes`), `screen.rs` (`Camera` and
`Highlight`, which the Stage has no request for yet, through `screen::take()`, and the
`place_popup` rule the tests' Stage double uses).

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
  plays the Stage's part of popups (`Popup`, `ClosePopup`).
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

## Open issues

- DD11 is **changed**: the menu closes on a press outside, when another popup opens, when its
  choices change and with its toggle's rows, but not when the keyboard leaves the dropdown
  (`World::focus_tracked` could do it).
- Opening a menu builds every choice (a scrolling column above 8): fine for tens of choices; a list
  of hundreds would want Content's virtual list.
- The popup chain and the closed ids are kept per thread: one `World` per Content thread.

## Next steps

1. When the Stage drags value regions (EL-07): the slider's thumb and the picker's square and strip
   follow the pointer (`UiEvent::Value`); the track parts and the cells go.
2. When the Stage takes `Camera` and `Highlight` requests: `screen.rs`'s queue goes.
3. The 05am mandatory Protein case uses this dropdown once the Protein Area's filter editor moves.
