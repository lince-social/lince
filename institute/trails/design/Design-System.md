# Lince design system

[Work order](Design.md#plan) · [First change](#selection) · [Shared controls](#controls) · [Laboratory](#laboratory) · [Adoption](#adoption) · [Ailuros regressions](Design.md#ailuros-every-round) · [Component index](31-Index.md)

**Start with one dropdown.** A selected option has to be readable while the keyboard is on a different option. We can fix that without deciding what a Record, an instrument or a contact form should look like.

The first pass uses source, existing evidence and automated tests. It requires no running Lince session, account, Fiote, hardware or design session with the owner. Record what needs a rendered check separately. The proposed Laboratory view will make those checks repeatable as the work spreads.

## What already exists

| Responsibility | Reuse | Keep in the component |
|---|---|---|
| Theme | [Token definitions and four presets](../../../crates/presentation-models/src/tokens.rs), [theme resolution](../../../crates/controls/src/theme.rs) and [Content](../../../crates/content/src/theme.rs) | A meaningful local override and its scope |
| Controls | [Shared look and layout](../../../crates/controls/src/look.rs), [icons](../../../crates/controls/src/icon.rs), [dropdown](../../../crates/controls/src/dropdown.rs), [popup](../../../crates/controls/src/popup.rs) and [text selection](../../../crates/content/src/text/select.rs) | Labels, accepted values, available actions and authority |
| Composition | [Panel parts](../../../crates/components/src/parts.rs), [Record kit](../../../crates/records/src/kit.rs), [form builders](Design.md#builders) and [Fiote settings](../../../crates/fiote-castle/src/session/settings/parts.rs) | Grouping, reading order, what stays visible and what a commit means |
| Examples and tests | [Laboratory panel](../../../crates/interface/src/driver/panel.rs), [driver suites](../../../crates/interface/src/driver/suite.rs), [token export and HTML studies](../../../crates/xtask/src/design/mod.rs) | A realistic example with a way to check its result |

The [Store gallery](../../../crates/interface/src/gallery.rs) supplies miniatures. The [Showoff workspace](../../../crates/interface/src/driver/showoff.rs) demonstrates whole objects. The missing piece is a native reference for individual controls, their states and the rules their callers can rely on.

<a id="selection"></a>

## 1 · Start in shared code

- [ ] **Fix readable selection.** Trace the selected row in the [dropdown](../../../crates/controls/src/dropdown.rs) through the theme. The default pair uses Ink on Accent. The [current test](../../../crates/interface/src/driver/run.rs) allows the original low ratios of 1.88 in Light, 1.55 in Moss and 1.70 in Comfy Pink. Reproduce them, then test the effective foreground and fill used by the real row against the [shared minimum of 3 to 1](../../../crates/controls/src/look.rs). Keep the [4.5 to 1 proposal](Design.md#g43) separate. Preserve unrelated accent uses.
- [ ] **Separate current selection from input focus.** Test a chosen row, a different focused row and a third hovered row. Keep a visible cue besides hue, the selected value and the semantic state in agreement. Escape must leave the value unchanged. Enter must choose once. Exercise all presets, then override one instance and reset it without changing its neighbor.
- [ ] **Prove reuse.** The [Protein filter](../../../crates/records/src/protein.rs) and the [Theme menu](../../../crates/workspace/src/customization.rs) both use the shared dropdown. Check both after the change. The [Fiote model picker](../../../crates/fiote-castle/src/session/settings/parts.rs) opens a custom popup. Check its selected row separately before claiming the same fix applies.

<a id="controls"></a>

## 2 · Correct recurring defects before choosing layouts

Work down the table by shared cause. Confirm each defect in current source before changing a caller. Retain passing cases as regression examples. Use isolated tests of theme resolution, layout, semantics and input dispatch here. Leave an explicit visual check when only the pixels can settle a question. The [older counts and captures](Design.md#measure) tell us where to look.

| Work | First places to compare | Evidence that closes the task |
|---|---|---|
| **Fields and units** | [Captioned field and bare input](../../../crates/controls/src/look.rs), [contact form](../../../crates/sync/src/organ/pages.rs), [study inputs](../../../crates/interface/src/driver/science_study.rs) | Each answer has one visible label or unambiguous shared heading and a matching accessible name. Keep units visible while editing. Test two equal values and an empty or invalid value. Preserve parsing, limits and precision. |
| **Type, spacing and sizing** | [Panel parts](../../../crates/components/src/parts.rs), [Laboratory form](../../../crates/interface/src/lab_form.rs), [placement form](../../../crates/interface/src/place_form.rs) | Use the shared type roles, padding, gaps and hit areas. Apply scaling once. Distinguish preferred display width from accepted length. A signed decimal, a long translated label and a pasted path retain their data, caret and reachable controls at narrow widths. |
| **Text and icons** | [Record kit](../../../crates/records/src/kit.rs), [message text](../../../crates/boards/src/threads/message.rs), [shared icons](../../../crates/controls/src/icon.rs) | Informational text supports selection and copy where appropriate. Test accents, emoji, multiline values and exact copied text. Preserve links, drag targets and secret fields. An icon action has a name and a keyboard route. |
| **Pointer, keyboard and menus** | [Dropdown and popup](../../../crates/controls/src/popup.rs), [Title boundary](Design.md#g61), [recipient menu](../../../crates/fiote-castle/src/session/conversation.rs) | Check center and edges, focus order, clipping and the last menu row. Pressing the trigger again or pressing Escape dismisses the top layer and restores focus. A hidden control cannot receive input. Background updates preserve the caret and reading position. |
| **Feedback and recovery** | [Inspector](../../../crates/workspace/src/component.rs), [Lamp readback](../../../crates/interface/cases/design-lamps-reopen.case), [heat report](../../../crates/interface/cases/design-heat.case) | Pending, refused, stale and confirmed states are distinguishable in words. Keep a rejected draft, prevent repeated submission and verify the accepted value independently. Test Cancel, Clear, Reset and Undo against each operation's existing promise. |

**Where to stop.** A missing unit, duplicate label, invisible focus ring or wrong target has a testable correction. Choosing which readings belong together, whether Scan should lead the form, or what Enter ought to commit when the current promise is ambiguous needs a [component decision](Design.md#in-lince). Record the question and continue with the independent fixes.

**Ideas to compare in isolation.** For selection, try a readable foreground on the chosen fill or a small marker beside the usual text. For numbers, compare a preferred width based on the allowed input with the current full-width field, including sign, fraction and unit. Keep the existing meaning, keyboard behavior and reading order. Leave a theme or layout preference open if both approaches satisfy the rule.

<a id="laboratory"></a>

## 3 · Laboratory → Design system

**Planned.** Give maintainers one place in Laboratory to find a control, try it and identify the helper to reuse. Begin with a dropdown and a labelled field. Let someone look up a control by task or name, see when to use it and find the shared builder without searching the entire catalogue. The shared implementation stays in the production crates. Opening Laboratory must be optional for both using a control and running its tests.

- [ ] **Show the real control.** Mount the same builder that ships in Lince with disposable state. Show its purpose, owner, token roles, visible and accessible names, keyboard behavior, links to two real uses and the matching test. Keep the examples free of real writes, accounts, device access and network calls.
- [ ] **Compare states.** Start with two identical values in different units and a menu whose focus and selection differ. Allow switching presets, local overrides, width, text size and English or Brazilian Portuguese without losing the current example. Reset only the example. Show normal, focused, selected, disabled, pending, error and success states where applicable.
- [ ] **Make failures reproducible.** Each example should also run as an isolated driver case. Pair semantic values and bounds with a rendered check of the relevant text, focus mark or clipped edge. Record the preset, dimensions, state and smallest replay. Reuse the existing report and capture paths.
- [ ] **Grow from actual use.** Add buttons and icon actions, readable text, rows, popups, validation and progress as the corresponding fixes land. Show a narrow and a wide use of each shared pattern. Keep one-off domain controls with their owners.

<a id="adoption"></a>

## 4 · Apply a proven change across components

Use the [index](31-Index.md) to find other consumers of each helper. Begin with two different tasks, such as a contact name and a measured duration. Fix the common behavior once. Remove a local workaround only after its interaction and its nearest working neighbor both pass.

When a shared change reaches Ailuros, include the [full Ailuros round](Design.md#ailuros-every-round) in the same batch. Test the working routes as well as the five outstanding measurements. Keep a regression open against the affected source item even if the isolated control example passes.

For each batch leave a short record with the rule, affected callers, exception and reason, smallest failing example, result and revision. Distinguish **source checked**, **automated test passed**, **rendered check pending** and **needs a design decision**. Use the [verification conditions](24-Verification.lingua) for the later visual pass. An automated rule can establish which value was saved. A person still has to judge whether the arrangement makes the right choice obvious.

| Rule | First consumers | Current evidence | Next check |
|---|---|---|---|
| Selection remains readable independently of focus | Protein filter and Theme menu | [Recorded contrast](Design.md#g43) and current test reviewed | Reproduce the failing pairs in isolation and verify the corrected states. |
| An answer has one unambiguous caption and unit | Contact form and Electrothermal feedback | [Examples already covered](Design.md#small-fixes) | Use these as controls when checking other form builders for missing or duplicate labels. |
| The active destination remains identifiable | Organ Castle | [One-pixel jump reproduced](Design.md#pilot) | Keep the boundary case. Reserve the navigation arrangement for the owner. |
