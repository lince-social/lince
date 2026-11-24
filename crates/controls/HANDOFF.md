# Hand-off: `lince-controls`

The shared controls on the content core — dropdown, slider, colour picker, question form, schedule
editor — as ordinary components any tool composes (`05u` #38). Owned by the Elements workstream
(guard name `elements`). Decisions for this crate and `lince-tools-workspace` are in
`crates/tools-workspace/DECISIONS.md` (EL-xx); the parity lists are in `PARITY.md` here.

## State

| Control | Module | Parity | Status |
| --- | --- | --- | --- |
| Dropdown | `dropdown.rs` | DD1–DD16 | built; menu is a popup pinned to the screen; keyboard per EL-06 |
| Slider | `slider.rs` | SL1–SL12 | built; pressing the track lands on one of ≤ 32 parts until the Stage drags value regions (EL-07) |
| Colour picker | `colour.rs` | CP1–CP16 | built; square and strip are cells until Content's `set_paint` is committed (EL-08) |
| Question form | `question.rs` | QF1–QF14 | built; `pattern`/`uri`/`date`/`date-time` left to the backend's refusal (EL-09) |
| Schedule editor | `schedule.rs` | SE1–SE21 | built; time zones from the Program (`Zones`), UTC only without (EL-10) |

Shared parts: `look.rs` (colours, text styles, buttons, inputs, `keyed` children), `popup.rs`
(popups as their own items, one chain open at a time, `escape_closes`), `screen.rs` (the interim
queue of Stage requests and the `place_popup` rule, EL-03/EL-04).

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
```

Popups and pinned placements leave through `screen::take()` (interim): the Program translates each
`screen::Request` into the Stage's `ShellRequest` after a Content turn; tests play the Stage.

## Build, test, measure

Inside the dev shell, one job, through the shared guard (07-workstreams §3–4):

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-elements CARGO_BUILD_JOBS=1 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh elements test -p lince-controls
```

- `tests/controls.rs`: every control through the test protocol on the stage double; `tests/common`
  plays the Stage's part of popups. Unit tests in `src/` check the rules (snapping, hex, HSV, form
  rules, civil dates).
- Measurement: `cargo run -p lince-tools-workspace --example measure` covers the controls too
  (dropdown open/choose, slider step, hex typed); run it under the measuring lock (`tools/wait-quiet.sh
  elements`), three times, median and spread with the ambient conditions.

## Uncommitted

Nothing of this crate beyond what `git status crates/controls` shows at hand-off time.

## Next steps

1. When Content commits its `World` methods: popups through `w.popup`/`w.close_popup` and
   `w.alloc_item` (drop `screen.rs`'s queue and id counter), `ShellEvent::PopupDismissed` closing
   the chain through `w.on_shell`, the colour picker's square and strip through `w.set_paint`
   (`Paint::PickerHsv { hue }`, `Paint::PickerHue`), `Handlers::key_mods` for Shift+Tab in menus,
   `w.focus_tracked()` closing a menu when the keyboard leaves it (DD11), and the `Slider`/`ComboBox`
   roles.
2. When the Stage drags value regions: the slider's thumb and the picker's square and strip follow
   the pointer (`UiEvent::Value`); drop the track parts.
3. The 05am mandatory Protein case uses this dropdown once the Protein Area's filter editor moves.
