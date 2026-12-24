# Lince design system

[Final plan](../README.md) · [Selection and focus](#selection) · [Shared controls](#controls) · [Laboratory](#laboratory) · [Adoption](#adoption) · [Ailuros regressions](../Ailuros.md#ailuros-every-round) · [Component index](31-Index.md)

**Use Laboratory to reproduce shared behavior.** Repeat the smallest example in the affected screens before changing a control. See [Design](../Design.md#design-round) for open work.

## Where to find shared behavior

| Responsibility | Reuse | Keep in the component |
|---|---|---|
| Theme | [Token definitions and four presets](../../../../crates/presentation-models/src/tokens.rs), [theme resolution](../../../../crates/controls/src/theme.rs) and [Content](../../../../crates/content/src/theme.rs) | A meaningful local override and its scope |
| Controls | [Shared look and layout](../../../../crates/controls/src/look.rs), [icons](../../../../crates/controls/src/icon.rs), [dropdown](../../../../crates/controls/src/dropdown.rs), [popup](../../../../crates/controls/src/popup.rs) and [text selection](../../../../crates/content/src/text/select.rs) | Labels, accepted values, available actions and authority |
| Composition | [Panel parts](../../../../crates/components/src/parts.rs), [Record kit](../../../../crates/records/src/kit.rs), [form builders](Review.md#builders) and [Fiote settings](../../../../crates/fiote-castle/src/session/settings/parts.rs) | Grouping, reading order, what stays visible and what a commit means |
| Examples and tests | [Laboratory panel](../../../../crates/interface/src/driver/panel.rs), [driver suites](../../../../crates/interface/src/driver/suite.rs), [token export and HTML studies](../../../../crates/xtask/src/design/mod.rs) | A realistic example with a way to check its result |

The [Store gallery](../../../../crates/interface/src/gallery.rs) supplies miniatures. The [Showoff workspace](../../../../crates/interface/src/driver/showoff.rs) demonstrates whole objects. The [Laboratory design system](../../../../crates/interface/src/driver/panel/design_system.rs) mounts individual controls with isolated state and identifies their builders and example cases.

<a id="selection"></a>

## 1 · Selection and keyboard focus

- The [contrast test](../../../../crates/interface/src/driver/run.rs) requires at least 3 to 1 across four presets, on and off hover. Check the painted [dropdown](../../../../crates/controls/src/dropdown.rs) against the resolved colors. The [4.5 to 1 proposal](Review.md#g43) is separate.
- **Check selection, focus and hover independently.** Run the [dropdown case](../../../../crates/interface/cases/design-system-dropdown.case). Check the chosen row, the keyboard ring on another row and the hover cue on a third. Verify Escape preserves the value, Enter chooses once and a local override resets without changing its neighbor.
- **Verify reuse.** Repeat in the [Protein filter](../../../../crates/records/src/protein.rs) and the [Theme menu](../../../../crates/workspace/src/customization.rs). The [Fiote model picker](../../../../crates/fiote-castle/src/session/settings/parts.rs) uses a custom popup. Verify its selected row independently.

<a id="controls"></a>

## 2 · Shared control checks

Work down the table by shared cause. Confirm each defect in current source before changing a caller. Retain passing cases as regression examples. Use isolated tests of theme resolution, layout, semantics and input dispatch here. Leave an explicit visual check when only the pixels can settle a question. The [older counts and captures](Review.md#measure) tell us where to look.

| Behavior | First places to compare | Expected result |
|---|---|---|
| **Fields and units** | [Captioned field and bare input](../../../../crates/controls/src/look.rs), [contact form](../../../../crates/sync/src/organ/pages.rs), [study inputs](../../../../crates/interface/src/driver/science_study.rs) | Each answer has one visible label or unambiguous shared heading and a matching accessible name. Keep units visible while editing. Test two equal values and an empty or invalid value. Preserve parsing, limits and precision. |
| **Type, spacing and sizing** | [Panel parts](../../../../crates/components/src/parts.rs), [Laboratory form](../../../../crates/interface/src/lab_form.rs), [placement form](../../../../crates/interface/src/place_form.rs) | Use the shared type roles, padding, gaps and hit areas. Apply scaling once. Distinguish preferred display width from accepted length. A signed decimal, a long translated label and a pasted path retain their data, caret and reachable controls at narrow widths. |
| **Text and icons** | [Record kit](../../../../crates/records/src/kit.rs), [message text](../../../../crates/boards/src/threads/message.rs), [shared icons](../../../../crates/controls/src/icon.rs) | Informational text supports selection and copy where appropriate. Test accents, emoji, multiline values and exact copied text. Preserve links, drag targets and secret fields. An icon action has a name and a keyboard route. |
| **Pointer, keyboard and menus** | [Dropdown and popup](../../../../crates/controls/src/popup.rs), [Title boundary](Review.md#g61), [recipient menu](../../../../crates/fiote-castle/src/session/conversation.rs) | Check center and edges, focus order, clipping and the last menu row. Pressing the trigger again or pressing Escape dismisses the top layer and restores focus. A hidden control cannot receive input. Background updates preserve the caret and reading position. |
| **Feedback and recovery** | [Inspector](../../../../crates/workspace/src/component.rs), [Lamp readback](../../../../crates/interface/cases/design-lamps-reopen.case), [heat report](../../../../crates/interface/cases/design-heat.case) | Pending, refused, stale and confirmed states are distinguishable in words. Keep a rejected draft, prevent repeated submission and verify the accepted value independently. Test Cancel, Clear, Reset and Undo against each operation's existing promise. |

**Where to stop.** A missing unit, duplicate label, invisible focus ring or wrong target has a testable correction. Choosing which readings belong together, whether Scan should lead the form, or what Enter ought to commit when the current promise is ambiguous needs a [component decision](../Design.md#in-lince). Record the question and continue with the independent fixes.

**Ideas to compare in isolation.** For selection, try a readable foreground on the chosen fill or a small marker beside the usual text. For numbers, compare a preferred width based on the allowed input with the current full-width field, including sign, fraction and unit. Keep the existing meaning, keyboard behavior and reading order. Leave a theme or layout preference open if both approaches satisfy the rule.

<a id="laboratory"></a>

## 3 · Laboratory → Design system

The [native panel](../../../../crates/interface/src/driver/panel/design_system.rs) has ten examples with [bundled driver cases](../../../../crates/interface/src/driver/suite.rs). Start with the smallest failing example, then retest the affected component and its neighbor.

| Examples to verify | What to observe |
|---|---|
| [Catalogue](../../../../crates/interface/cases/design-system-catalogue.case) | Change the workspace theme, vary the preview, find a control by task, inspect it and paste its replay. Both reset actions must leave the workspace theme alone. |
| [Dropdown](../../../../crates/interface/cases/design-system-dropdown.case) and [fields](../../../../crates/interface/cases/design-system-fields.case) | Separate selection, hover and focus. Check equal values with different units, labels, validation and drafts. |
| [Actions](../../../../crates/interface/cases/design-system-actions.case) and [text](../../../../crates/interface/cases/design-system-text.case) | Check primary and secondary actions, keyboard use, selection and exact Unicode copy. |
| [Slider](../../../../crates/interface/cases/design-system-slider.case), [color](../../../../crates/interface/cases/design-system-color.case) and [dates](../../../../crates/interface/cases/design-system-dates.case) | Compare pointer and keyboard values, invalid entry, last valid value and reset. |
| [Rows](../../../../crates/interface/cases/design-system-rows.case), [popups](../../../../crates/interface/cases/design-system-popups.case) and [progress](../../../../crates/interface/cases/design-system-progress.case) | Verify narrow layout, clipping, focus return, pending work and final state. |

- **Compare states.** Switch presets, local overrides, width, text size and English or Brazilian Portuguese. Check whether edits survive and reset affects only the example. Record any missing coverage.
- **Compare the report with the display.** Pair semantic values and bounds with actual text, focus marks and clipped edges. Record dimensions, preset, state, failing step and capture. A null-host run can establish logical behavior alone.
- **Check reuse instructions.** Follow each example to its production builder, two callers and the matching test. Keep account, device and network access out of these examples. Add a new example only when a shared behavior needs one.

<a id="adoption"></a>

## 4 · Apply a proven change across components

Use the [index](31-Index.md) to find other consumers of each helper. Begin with two different tasks, such as a contact name and a measured duration. Fix the common behavior once. Remove a local workaround only after its interaction and its nearest working neighbor both pass.

When a shared change reaches Ailuros, include the [full Ailuros round](../Ailuros.md#ailuros-every-round) in the same batch. Keep the working routes covered alongside open measurements. Keep a regression open against the affected source item even if the isolated control example passes.

For each batch leave a short record with the rule, affected callers, exception and reason, smallest failing example, result and revision. Distinguish **source checked**, **automated test passed**, **rendered check pending** and **needs a design decision**. Use the [verification conditions](24-Verification.lingua) for the later visual pass. An automated rule can establish which value was saved. A person still has to judge whether the arrangement makes the right choice obvious.

| Rule | Consumers | Regression example |
|---|---|---|
| Selection remains readable independently of focus | Protein and Theme | [Protein filter](../../../../crates/interface/cases/protein-filter.case) and [catalogue](../../../../crates/interface/cases/design-system-catalogue.case) |
| A date edit is reversible | Record creation and Record view | [Shared host](../../../../crates/interface/src/boards.rs) |
| A readout is copyable independently of editing | Messages and placement reports | [Text replay](../../../../crates/interface/cases/design-system-text.case) |
| A value has an unambiguous caption and unit | Contact form and Electrothermal feedback | [Caption checks](Review.md#small-fixes) |
| The active destination stays identifiable | Organ Castle | [One-pixel width boundary](../Design.md#pilot) |
