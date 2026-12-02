# lince-desktop-settings: hand-off

The Park desktop's settings editors on the content core, and their Program side
(`crates/interface/src/desktop_settings.rs`). Written on 28 November under the owner's order
"code only": compile-checked with the workspace, **never run**.

## What it is

- `crates/desktop-settings` (`lince-desktop-settings`) depends on `lince-content` and `lince-controls`
  only. It has no item of its own: `Desktop::page` builds every section under a page, and the
  edit panel's Customization page hosts it through `lince_component_hosts::DesktopSettings`
  (`crates/workspace/src/edit.rs`, `Tab::Customization`).
- Every section has the same shape (`ui::section`): what is saved now, a switch that shows its
  editor, and a status line. An editor edits a draft kept outside its rows (`state::Kept`:
  the saved value and a `Form` of text and switch signals in Content's root scope), shows
  "Saved" or "Changed: not saved yet", and "Save" hands a `model::Change` to the Program.
- The Program (`desktop_settings.rs`) checks the value by the wire's and `desktop`'s rules,
  writes the file on a thread of its own, has the Stage thread take what it keeps
  (`StageSide`, `adding::Adder::desktop`), reads both files again and answers in the section's
  status line.

## Which file holds what

Both in lince-interface's data directory; never `~/.config/lince`.

| Setting | File and key | Applied |
| --- | --- | --- |
| Window focus | `interface.lingua`, `focus` | at once |
| Keyboard | `interface.lingua`, `keyboard` | at once |
| Overview hover delay | `interface.lingua`, `overview.hover_delay_ms` | at once |
| Overview edge scroll speed | `interface.lingua`, `overview.edge_scroll` | nothing reads it yet |
| Desktop gestures | `interface.lingua`, `gestures` | nothing reads it yet |
| Touch and tablets | `interface.lingua`, `absolute` (a list) | at once (physical session) |
| Pointer and touchpad | `park.json`, `pointer` | next start |
| External commands | `park.json`, `external` | at once |
| Session programs | `park.json`, `terminal`, `launcher`, `lock`, `ready` | at once (start-up: next session) |
| Displays | `park.json`, `outputs.<name>.{scale, position, adaptive_sync}` | at once on the displays themselves (stage DS-133) and at start; in a window, next start |
| Display magnification | `park.json`, `outputs.<name>.magnification` | at once and at start, on the displays themselves (stage DS-125) |

`park.json`'s `keyboard` and `devices` keys (Park's shape) are not read or written by anything:
the keyboard and the touch and tablet preferences live in `interface.lingua`, where the shell's
reader (`input_settings.rs`) takes them. Every key an editor does not write is kept as it is.

## Hunks in files that are not this workstream's

- `crates/interface/src/commands.rs`: `update_fields` (changes fields of `interface.lingua`, keeping
  the rest), one lock shared with `write`, `replace_file` taken out of `write`.
- `crates/interface/src/desktop.rs`: `document`, `update` (the `park.json` writer, checked by
  `Settings::parse` before anything is written) and `replace` (the installed settings swapped,
  the socket and lock flag kept).
- `crates/interface/src/input_settings.rs`: `decode` also reads `absolute` as a list. **The object
  form it read before cannot be written:** a Lingua key is an identifier, and a device's
  identity ("Wacom One 056a:037a") and a button code ("331") are not.
- `crates/interface/src/adding.rs`: `Job::Desktop`, `Adder::desktop`, its arm in `take_requests`.
- `crates/interface/src/window.rs`: `display_choices` read at start and `apply_displays` after the
  pointer's settings; the install line after `desktop::install`.
- `crates/component-hosts/src/lib.rs`: the key `DesktopSettings`.
- `crates/workspace/src/edit.rs`: the hosting lines in `Tab::Customization`.
- `Cargo.toml`, `crates/interface/Cargo.toml`, `Cargo.lock`, `crates/interface/src/main.rs`: the crate.

## Waits on the Stage and the hosts

Each has its editor and is saved; the line says what must exist before it does anything.

1. **Gesture sensitivity, threshold and on/off:** `shell/workspaces.rs` has `SENSITIVITY` as a
   constant. Needs a setter on the Stage and a line in `StageSide::apply`.
2. **Overview's edge scroll speed:** Overview does not scroll at its edges during a drag.
3. **Display magnification:** applied by the physical session's host (host-drm H-27, the
   port of 28 November; never run). A window host answers that it cannot, in the section's
   status line.
4. **A display's mode: built** (the hosts' port of 28 November; stage DS-126, host-drm H-28;
   never run). The display editor lists a display's modes and tries one (`ModeAsk`: Modes,
   Try, Keep, Revert; `displays.rs`); the Stage shows it with a 15 s deadline that puts the
   mode before back unless kept; a kept mode lasts for the session. **A mode is never saved
   and never applied at start: do not add a path that saves one.** The rest of the display
   page is "The displays together", at the end of this file. Quarter turns are built and the
   colour mode is stated, not chosen (same section).
5. **Pointer choices for one device alone:** the host applies one `InputConfig` to every device
   that has the setting. Pointer choices apply at the next start: the host has no call that
   takes them while it runs.
6. **The list of connected touch screens and tablets** is built (the second round, below).
7. **Whether the pointer can be warped** is taken from "physical session or not", not asked of
   the host.

## Not built, and why

- An external command's binding is not shown in its row: the bindings are private to
  `workspace.rs`'s feed. The note says the key is set in Shortcuts.
- An argument that holds a line break cannot be typed (the editor takes one argument a line).
- The old "Review draft against file" is dropped: a draft follows the saved value until the
  user changes it, and a section's own reload, as the old ("Reload active focus values" and the
  like, `ui::reload`), puts its draft back and reads the files again.
- The size step (`resize_step`) has no editor (it was not in this list).
- `control/presentation.rs` (the Park page's line about helpers): ticked in the second round
  (below).

## To check first, when it is compiled

- Types through `Box::new(closure)` in `desktop_settings.rs` (`Edit`, `StageJob`) and the
  let-chains; `Signal<T>: Copy` is assumed everywhere.
- Whether Lingua renders and parses back every value written: negative numbers do not occur
  (the calibration is one text for that reason), but booleans, integers and quoted texts with
  spaces and colons do. `update_fields` refuses the save if the result does not read back.
- Tests are beside the code (`model.rs`, `desktop_settings.rs`); none has run.

## Next steps

1. Compile, fix, run the tests.
2. The Stage's gesture setter (item 1), then the hosts' items in the order above.
3. The Stage's locked mode ("The session lock", below).

## The second round (28 November, later; code only, never compiled)

Ten lines of chunk 5d and the session lock. Commits: `d7554562` (the opening rules, the
connected devices) and the one that holds this section (the helpers' line, the lock).

### The opening rules' list and editor (`src/opening*`, eight old files)

- A tenth section, `Section::Opening` ("Application opening rules"), with the other pages.
  `opening.rs` is the list (the draft order: new rule, add existing by uid or from the rule
  Records the order does not name, earlier, later, remove, save, cancel, refresh, reload);
  `opening/rows.rs` a rule's row (Edit, Open Record, Enable or Disable, Earlier, Later, Remove);
  `opening/matched.rs` which rule matches each selected program window and what it asks, with
  "Create a rule from this application", "Open the matching rule Record" and "Reapply";
  `opening/references.rs` a uid of the order found among the rule Records read;
  `opening/editor.rs` the editor and its state in words; `opening/draft.rs` the rule's draft
  (a `Setting` of fixed shape: 32 condition slots); `opening/fields.rs` workspace, output,
  width, height, floating, maximised, focus; `opening/model.rs` the plain types and `Ask`.
- The crate cannot name `nucleus`, so a rule is plain data here and a property is its place in
  the product's list. The Program's side is `crates/interface/src/desktop_settings/rules.rs`: it
  turns `crate::opening`'s rows into the page's, writes the order to `interface.lingua`'s
  `opening_rules` (`commands::update_fields`), stores a rule with `opening::save` at the
  revision after the one the editor started from (so a Record changed meanwhile refuses the
  save), and makes a new rule's Record first (`create-record`, kind `plain`), then links its
  uid at the end of the saved order.
- Hunks in the Program's files: `opening.rs` (`Probe`, `refresh`, `record_of`, `uid_of`, the
  line that tells the list after each read, `NOT_LOADED` visible in the crate),
  `programs/opening.rs` (`Programs::opening_selected`), `adding.rs` (`Job::OpeningProbe`,
  `Adder::opening_probe`), `workspace.rs` (`named`).
- **Changed from the earlier editor, with the reason:** the editor shows in the section, not as
  a modal dialog (a draft kept apart from its rows needs none). "Review rule order against
  file" is dropped, as in the other sections. "Add existing rule" takes only a uid that is an
  opening-rule Record already read (the old one took any Record uid and then blocked the save).
  The decision shown for a window is what the rules decide **now** for its app id and title,
  not what was decided when it opened (the glue keeps no decision after a window maps).
- **Not built:** a window's own overrides (`lince.park.window-opening`: P-90 does not apply
  them); a rule Record whose extension does not read cannot be edited here (its row says why;
  "Open Record" leads to the extension). A workspace can be chosen only among saved workspaces
  whose id is a small number (the product's; P-90): one made in lince-interface has a 128-bit id a
  rule cannot name.
- **To check first when compiled:** `opening/editor.rs` (the status computation, the effect
  that empties the note when the draft changes), `fields.rs` (the dropdowns' three closures),
  `rules.rs` (`save`'s `let … else { return w.on_receipt(…) }`, the receipt of `create-record`
  carrying `created`), and that a Lingua list of quoted uids renders and reads back.

### Connected touch screens and tablets (`tablets.rs`)

- "Touch and tablets" lists the devices connected now, each with the mapping that applies to it
  (its saved preference, else the host's own) and "Write a preference for …", which puts its
  identity in "Add a device". "Refresh connected devices" reads the settings and the list again.
- The list is the DRM host's: `host-drm`'s seat keeps libinput's devices from its device events
  (at start, on hot-plug, after a VT switch back) with the identity preferences are saved under,
  and `Host::absolute_devices` (a default method: `None` for every other host) names the touch
  screens and tablets; `Stage::absolute_devices` passes it on, `StageSide::devices` brings it to
  the page with the outputs. Data only: nothing is decided from it.
- **Only the owner can check it, in a real Park session:** no agent may start the physical session. To check:
  the section's line counts the devices; unplugging one and "Refresh connected devices" drops it.

### The helpers' line (`control/presentation.rs`)

The Park page had the line already (`lince_component_hosts::ParkAutomation`,
`programs/automation.rs`, `crates/workspace/src/edit.rs`). Added what it lacked: the helpers and
their pending requests stay counted while they are paused (locked, or the session inactive), and
the page says whose permissions a helper uses and what revoking does. Not added: "Revoke" stays
enabled with no helper connected (it does nothing then).

### The session lock (`crates/interface/src/programs/lock.rs`)

`Event::LockRequested` was never answered: programs lost their input and the locker, never
shown, waited for ever. Now each lock surface is a Stage window that fills its output in the
highest layer a window gets, in the workspace that output shows, with the keyboard; the locker
is told "locked" (`Compositor::confirm_lock`) once every output shows one; at "unlocked" the
windows go. While locked, a lock surface follows its output to another workspace and the
keyboard is given back to the locker after any turn in which it lost it. Hunks in
`programs.rs`: the module and the field, five event arms, the lock's tree, the routing lookup,
two focus lines, two lines in `dispatch`, and the Stage's size ask answered for a lock surface.

**The lock is not whole, and only the Stage can make it so.** What is still open:
1. The Stage's own key bindings run while locked. A workspace switch shows the other workspace
   for a turn before the lock surface follows; a binding that opens a pinned control is not
   stopped.
2. The file picker's and the call UI's layers are above any window (`set_window_layer` stops at
   the tutorial's layer).
3. An output for which the locker made no surface is not blanked, and the lock is then never
   confirmed (nothing in the glue can draw black).
4. "Locked" is said when the lock surfaces are mapped on the Stage, not when a frame showing
   them was presented on every output (`01b` R2 asks for the latter).
What closes them: a locked mode of the Stage — no bindings but the lock's, no canvas or control
input, black where no lock surface is, and a word back when the locked frame was presented.
**Never run with a real locker by an agent** (it needs the physical session).

## The displays together (28 November, late evening; code only, never compiled or run)

The rest of the old display page (`crates/host/src/display.rs`, ticked;
`layout/desktop/monitors.rs`, ticked on 28 November night with quarter turns and the colour
mode's statement: compiled with `cargo check`, never run). Stage DS-133, host-drm H-29, H-30.

- **Identify displays** (`src/identify.rs`): every display that is on shows its number, name,
  mode and scale for 5 s. One pinned element per display, made in the workspace that display
  shows, at the top centre, taking no input; pressed again, the labels start over. Ordinary
  content: no host is asked anything. The Program says which displays there are and which
  workspace each shows (`StageSide::identified`).
- **What is only tried** (`model::Trial`, `Shared::trials`): per display, a mode, "Turn this
  display off" and the picture's turn (`model::Turn`: one control that goes through "Picture:
  upright", "turned 90° clockwise", "upside down (half a turn)", "turned 270° clockwise").
  Never saved. The mode field is the same one "Try" uses for one display alone.
- **The arrangement** (`model::Head`, `model::DisplayAction`, `displays::heads`,
  `displays::together`): "Test arrangement", "Preview arrangement", "Keep arrangement",
  "Revert arrangement" take every connected display's drafts — its choice (scale, position,
  adaptive sync) and what is tried — as one arrangement. The Stage previews it under one
  deadline (15 s) that puts every display back; "Keep arrangement" also saves each display's
  scale, position and adaptive sync. A draft that breaks a rule is said with its display's
  name and nothing is asked.
- **A display's "Save"** now applies its scale, position and adaptive sync at once on the
  displays themselves (the Program's `StageSide::place`), with the magnification.
- **Safety rules the page relies on, all the Stage's and the host's:** nothing that can leave
  a display dark changes without the deadline; the last display that is on cannot be turned
  off; adaptive sync and the half turn are taken only after the display hardware accepted
  them. The page holds no timer.
- **Quarter turns** (host-drm H-30) go the way the half turn goes: the Program maps
  `model::Turn` to the Stage's `QuarterTurn` (`desktop_settings.rs`, `arrangement`), the
  Stage's trial asks the host, and the host's refusal is the status line ("… cannot show its
  picture turned a quarter turn", or "keep it upright first" between a quarter turn and a
  half turn). The page's note says both. A turn drawn by the Stage, for hardware whose plane
  cannot turn, is not built: it would be a gated GPU path.
- **The colour mode is stated, not chosen** (`displays::COLOUR_MODE`, one line in each
  display's editor): "Colour mode: SDR sRGB. It is the only colour mode this display and
  this display host offer; HDR10 is not offered." **This is the port's defined behaviour.**
  The earlier page switched between SDR sRGB and HDR10, and HDR10 was a rendering path of the
  earlier park-mode renderer (a ten-bit target, the scene kept linear, BT.2020 with PQ, then
  `HDR_OUTPUT_METADATA`, `Colorspace` and `max bpc` on the connector). The Stage
  composes SDR sRGB only; the connector properties alone would send an SDR picture marked
  as HDR. Nothing was written blind: the editor offers what can be shown. A host that
  composes HDR would add the mode to the trial (`model::Trial`) and its own decision.
- **Not built:** the old page's diagram of the displays (positions are typed); a countdown
  of the seconds left in a preview (the status line says 15 s once); the rows are not read
  again by themselves after a preview ends ("Refresh", the old editor's, does).
- **To check first when compiled:** `identify.rs` (the builder's `Semantics` names),
  `displays.rs` (`heads` peeking the rows; the row of five buttons), and the Program's
  `desktop_settings/arrangement.rs` (boxed closures passed to `say`).
