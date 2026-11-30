# lince-tools-spaces — hand-off

The space tools on the content core, with their Program side in `crates/interface`; this file
is about the one that needed a hand-off, Demeter's panel.

## Demeter (28 November)

`src/demeter.rs` is the meal planner's panel and nothing else: a heading, the "Pages" toggle, a
sidebar and a page of `Control`s (`Label`, `Button` with its operation and whether it is
selected, `Field` with its key, caption and starting text), and a status line. The Program
(`crates/interface/src/demeter/`) decides every control from the plan and its Cell replies, gives the
sidebar the page buttons and the page the rest, and reads the fields back through `Fields::values`
(the current text and the text each field started with, by key). The crate holds no plan, no
Cell and no Demeter types, so it needs nothing from the engine.

- The pages the uncommitted Demeter work added (Plan, Profile Record, Nutrient targets, Food
  limits, Prices, Pantry, Food composition, Optimization, Meal portions, Shopping, Production)
  are all controls of this one panel; a new page is a new list of controls in the Program, not a
  change here.
- The Demeter tests are beside the Program
  (`crates/interface/src/demeter/tests.rs`), which is where the behaviour is.
- Compile-checked with `-p lince-tools-spaces --tests`; nothing run.

## Simulation Castle, parity cleanup (29 November)

The checks are the old `checks_ui` again (`simulation/sections.rs`: `CheckForm` kept on the Castle,
its choices rebuild the section through `form_rev`); "Record UID or slug" lives in "Record
changes" (closed at first, `records_open`) and "Saved set" in the checks form; the scenario is a
scrolling 280 px frame held at its end for half a second after it is built
(`scroll_stick_end`, then released).

Final round: "Record changes" with a captured base is the old `records_ui` again
(`simulation/records.rs`, its state in `RecordForm` on the Castle, `record_rev` rebuilding the
section): the source status, "Captured base · <time>", a button per captured Record, Title /
Description / Quantity / Appointment / Slug / Relation, the captured value (512 characters, then
"Show full captured value"), the field's editors (13 px captions beside 460 wide editors, four
lines for a description), "Apply in this simulation after hours", "Add proposed change" /
"Update proposed change" and "New change", a row per change (pressed, the form takes it; Remove,
Move earlier, Move later) and "Simulation window in hours" / "Set simulation window". The limits
are the old row ("Rule evaluations", "Real running milliseconds (empty = no time limit)", 200
wide, "Set limits", the 13 px note); the other limits stay as the scenario has them.

## Shader Castle (final round)

The Area's row has no UID (the UID is not a field); the Castle names the found Record to the
lookup as `#<Record id>` (`LOOKUP`), and the Program's `adapter::spaces::shader::query` turns the
id back into its UID through the interner. Before this the lookup was never opened and the Castle
stayed on "Finding the Record…".
