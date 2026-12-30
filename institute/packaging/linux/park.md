# Using Park

Lince has one interface. `lince` opens it in a window; Park is the same interface as the desktop session: `lince --park` runs it on the displays themselves (`crates/host-drm`) with its own Wayland compositor (`crates/compositor`), which shows other programs' windows beside Lince's and starts Xwayland for X11 programs. `lince --park-nested` runs the same session in a window inside the current desktop. Both start the interface's library (`lince_interface::product`, `crates/interface`) on Lince's own data directory and Cell.

The interface links Wayland and Vulkan system libraries. Build it inside `nix develop .#interface` or install the Nix package below.

The [Park plan](../../trails/final/Park.md) covers offscreen checks, automated display and input tests in Park, and [deferred physical assistance](../../trails/final/Park.md#physical-checks-with-the-owner).

## Start a session

From a separate TTY, using an existing terminal program as the first application:

```sh
cargo xtask park session --directory /path/to/lince-data -- foot
```

Replace `foot` with an installed application and its literal arguments. Everything after `--` belongs to that program. An installed executable starts with `lince --park`; `--directory` is optional and otherwise uses Lince's usual data directory.

The session opens the real Cell and claims its directory. Starting ordinary Lince against the same directory activates Park's Operation instead of opening another Cell. Closing the last application window leaves the desktop running. Logout waits for native edits and workspace storage; if they cannot be saved, Park cancels logout and shows feedback. Successful logout releases the Cell and directory lock. The selected session manager handles other session processes.

Programs launched through Park receive its Wayland display, Xwayland's display and native Wayland toolkit settings; Lince's own fields and the programs share one clipboard through the compositor.

Nested development runs inside the existing desktop:

```sh
cargo xtask park nested --directory /path/to/separate-test-data --park-outputs 2 -- foot
```

Nested development does not open the real Cell. Use a separate directory for experiments. It leaves the parent desktop's clipboard environment in place. The parent compositor may capture Super shortcuts; use its shortcut-passthrough facility or rebind Park's controls for the test. Programs that reuse an existing process may open in the parent desktop; use their supported separate-instance/profile option when testing them.

For a bounded rehearsal, add `--park-duration 10` before `--`. Only nested sessions accept a duration (positive whole seconds) or an output count (1–4). Omitting the duration keeps the nested desktop open.

Run `lince --park-status` as the same user in the session environment. Include `--directory PATH` for a custom data directory. This queries the existing host's private socket without opening a Cell or focusing a window. Locked or inactive hosts return only identity and session state.

Compare snapshots from the same revision and PID. Divide the change in `stage.gpu_total_ns` by the increase in `stage.gpu_samples` when samples are available. A query can wake the host, so keep queries outside measured intervals. Use `presentations` for host timings and report unknowns separately. Only clients requesting Wayland presentation feedback contribute to `clients.presented`. For X11 also check `clients.x_ready`, frame callbacks and buffer releases.

## Default controls

In Park, click, drag or type on a display or use **Mod + Y/U/I/O** to make it active. Zoom, tiling and new items follow the active workspace. You can hover or scroll on another display without switching workspaces.

Each display’s **Edit → Workspaces** panel shows its current workspace in the name field. Clicking another workspace switches that display.

New windows take keyboard focus by default. To turn this off, open **Customization → Park desktop → Focus and application opening → Window focus**, switch **Focus new windows** off and save. An application opening rule can override this with **Initial focus**. Choose **Inherit** to use the global setting. A window on a hidden workspace does not take focus.

A focused window receives right clicks, including on its title bar. To move a floating window, unfocus it with Mod + Backspace or the **Unfocus** button and drag it with the right mouse button. Entering edit mode releases focus automatically. Use **Focus** to return the keyboard to the selected or most recently focused window or component.

`Mod` is Super (usually the Windows key) unless the shortcut editor sets it to Alt. Directional keys follow Vim: H left, J down, K up, L right. The table is the interface's command table (`crates/interface/src/commands.rs`); the keys marked Park run only in a Park session.

| Keys | Action |
| --- | --- |
| Mod + H/J/K/L or arrows | Focus the neighbouring item |
| Mod + Shift + H/J/K/L or arrows | Move the focused item |
| Mod + T | Toggle the workspace's tiling |
| Mod + Shift + T | Toggle floating for the focused item |
| Mod + R, Mod + Shift + R | Cycle the window's width, forward and back |
| Mod + F | Toggle maximise |
| Mod + Shift + F | Toggle fullscreen |
| Mod + Q | Close the focused item |
| Mod + Backspace | Focus or unfocus |
| Mod + Space | Tiled view |
| Mod + Shift + Space | Overview |
| Mod + Minus | Zoom out in free or tiled layout |
| Mod + Equal or Mod + Shift + Equal (+) | Zoom in on the canvas |
| Alt + Tab, Alt + Shift + Tab | The next and previous recent window |
| Mod + 1–9 | Select a workspace |
| Mod + Shift + 1–9 | Move the selection, or the focused item, to a workspace |
| Mod + P | Desktop Operation |
| Ctrl + K | Operation |
| Mod + E | Desktop edit mode |
| Alt + E | Edit mode |
| Ctrl + Z, Ctrl + Shift + Z | Undo, redo |
| Mod + Y/U/I/O (Park) | Focus the monitor left, below, above, right |
| Mod + Shift + Y/U/I/O (Park) | Move the focused item to that monitor, including in tiling mode |
| Mod + N (Park) | Open the chosen terminal |
| Mod + D (Park) | Open the chosen application launcher |
| Mod + Escape (Park) | Request the chosen screen locker |
| Mod + Shift + E (Park) | Log out of Park |
| Print (Park) | Save and copy the active display |
| Ctrl + Print (Park) | Freeze the displays and select a rectangle to save and copy |
| Brightness, volume, microphone and media keys (Park) | The chosen external commands |
| Ctrl + Alt + F1–F12 | Switch virtual terminal in a physical session |
| Ctrl + Alt + Backspace | End the physical session |

Change a chord in the edit panel's **Shortcuts** page (Alt + E opens edit mode). The bindings are saved in `interface.lingua` in Lince's data directory, and Park keeps them while a program has the keyboard. Commands without a default chord (the layouts, compact groups, scratch items, magnification and more) are in the same list and in Operation, where `/session/logout` logs out.

In **Shortcuts**, change **Zoom in** or **Zoom out** to rebind canvas zoom. The extra Mod + Equal shortcut applies only with the default **Zoom in** binding. Free and tiled layouts keep separate zoom levels. Click the percentage in the bottom-left controls to reset the current layout to 100%.

## Take a screenshot

Press **Print** to capture the active display. Press **Ctrl + Print** and drag across the frozen image to capture only that rectangle. **Esc** cancels the selection.

Park copies the PNG to the clipboard and saves it in Pictures by default. Paste into an application that accepts images. Park sends a standard desktop notification that a service such as Noctalia can display. Custom screenshot commands under **Park desktop → External programs** replace these defaults.

In Codex CLI inside Ghostty, press **Ctrl + V** to attach the screenshot. Ghostty uses **Ctrl + Shift + V** to paste text. Noctalia’s **Auto** paste mode chooses the shortcut based on the clipboard entry you select.

A foreground command in the focused Wayland terminal can open a new connection to read the current clipboard entry. This access is read-only and expires when you change focus, copy another entry or lock Park.

## Customize the workspace controls

Hover over the bottom-left triangle to reveal the controls immediately. They hide 200 ms after you move away. Click the paintbrush or press **Alt + E** to edit the workspace.

Hover over the bottom-right triangle to open the Record Castle. Type a slug and press **Enter** to open the highlighted match, or click a suggestion. The first match is highlighted by default. Choose **New Record** to clear a filled form. For a new slug, fill in the details and click **Create**.

The toolbar and edit panel stay usable while you edit other items. To move or resize them, open **Customization → Unlock workspace controls**. Right-drag to move, or drag a border to resize. **Ungroup toolbar buttons** lets you position the buttons separately. **Regroup toolbar buttons** puts them back together. The paintbrush stays available, and the controls lock again when you leave edit mode.

To find an existing Sand or Castle, open **Sand store**, filter by name and choose **Show** under **In this workspace**. Park brings the item to the front and centers the view on it.

Choose **Bring Sands here** in the bottom-left controls to gather the workspace’s items around the center of the visible canvas. Park packs their actual sizes closely together and preserves the layout inside each group. **Ctrl + Z** undoes the move.

## Choose external programs

The session's own programs and commands are local settings, separate from synchronized Records: `park.json` in Lince's data directory, edited in the edit panel's **Customization** page under **Park desktop** (**Session programs** and **External programs**). The file can also be written by hand, for example:

```json
{
  "terminal": { "program": "foot" },
  "launcher": { "program": "fuzzel" },
  "lock": { "program": "swaylock" },
  "ready": { "program": "noctalia" }
}
```

Each program is an executable with optional `arguments` (up to 64 literal strings) and `directory` (an absolute working directory). No shell parses these values. `ready` is the session's start-up program: it starts once the session runs. With no terminal chosen, Park uses `TERM` when it names an executable file or a program on `PATH`, otherwise `ghostty` through `PATH`. The launcher and the locker need a choice; a command without one says so. Park starts no bar, launcher, notification service, portal, input method or clipboard manager by itself.

To run the startup program again, bind **Run the session startup program** (`launch.startup`) in **Shortcuts**. To stop it, configure `stop_startup` in `park.json` with the command that stops your program and bind **Stop the session startup program** (`launch.stop-startup`). Both shortcuts start unbound. Park only runs the stop command when requested. Choose a startup command that handles repeated requests.

For Noctalia 5.8, set `launcher` to `{ "program": "noctalia", "arguments": ["msg", "panel-toggle", "launcher"] }`. Park shows top and overlay layer-shell surfaces such as the bar and picker. The canvas keeps its own background.

The external commands (brightness, volume, microphone, media, screenshots, the chosen editor) are chosen under `external`, each a program as above plus `allow_when_locked`. Only hardware and media controls may be allowed while the session is locked. Brightness and volume repeat while their key is held. Programs Park starts get its Wayland socket, its Xwayland display and Wayland toolkit settings, at the process's base priority and without the capability the session may hold for its own GPU priority.

## Bind your own commands

Put named commands under `commands` in `park.json` or import them with the Linux desktop binary. Save a file such as `commands.json` with the commands you want to add.

```json
{
  "commands": {
    "open-notes": {
      "name": "Open notes",
      "shortcut": "Mod+Alt+N",
      "run": {"kind": "process", "program": "xdg-open", "arguments": ["/tmp/notes.txt"]}
    },
    "show-date": {
      "name": "Show the date",
      "shortcut": "Mod+Alt+D",
      "run": {"kind": "shell", "script": "notify-send Today \"$(date +%F)\""}
    },
    "refresh": {
      "name": "Refresh the report",
      "run": {"karma": "@refresh-report"}
    }
  }
}
```

```sh
lince park-commands check < commands.json
lince park-commands install < commands.json
```

The check reads your current Park settings and shortcut overrides. It checks the definitions and key conflicts without opening the Cell or running any commands. Installation merges the entries into `park.json` and refuses a different definition under an existing command ID. You can also supply `terminal` or individual `external` settings to replace those choices. Both commands accept `--directory PATH` after the verb.

Restart Park after changing the file. Find each command by name under **Shortcuts** or run it from **Operation** with a path such as `/park/open-notes`. Omit `shortcut` to start unbound. Changes made in **Shortcuts** take priority over the file's defaults and survive reordering. Free an occupied shortcut there before assigning it to a new command. Set `"repeat": true` to repeat a command while the key is held. Custom commands only run in an unlocked Park session.

Process arguments stay literal. A shell script runs through `sh -c`. Both use Park's display environment. Only add commands you trust. A local command with `"clipboard": true` gets a dedicated Wayland clipboard connection, for example to use `wl-paste`. Leave that permission off for programs that do not need it.

A `karma` reference accepts a saved Command ID or `@slug`. Each invocation goes through Karma with a new request ID, its usual permissions, execution host and history. You can edit the saved Command in Karma. To create one during import, add `"save_as": {"slug": "refresh-report"}` beside a process or shell `run` entry. The installer saves it on this Cell and stores the Karma reference in Park. An identical import reuses the Command. A different Record at the same slug stops the import. The check validates the file, while installation checks existing Records. Karma Commands use the Karma worker environment and cannot inherit a Park clipboard grant.

## Capabilities

An ordinary program gets an ordinary window. The compositor's private protocols are granted per connection, never to every client:

- **Screen capture** (`ext-image-capture-source`, `ext-image-copy-capture`, `wlr-screencopy`, the foreign-toplevel list): a screenshot command may ask for `capture` in its `capabilities`; no other external command may. Nothing is captured while the session is locked.
- **Desktop automation** (`lince_park_control_v1`): a helper started with `--helper GRANTS=CMD` (development runs, `lince-interface window --helper …`) gets a connection of its own with the named grants, from `window-list`, `window-control`, `output-control`, `capture`, `desktop-control` and `launch`. The edit panel's **Park** page says what is connected and revokes it.
- **Input methods** (`zwp_input_method_v2`, `zwp_virtual_keyboard_v1`): one input method serves both programs (`zwp_text_input_v3`) and Lince's own fields.

Display power (`lince --park-power`) is not available: the compositor has no display-power protocol. Layer-shell bars set their own exclusive zones; a session-lock client owns its password interface, and Park stays locked if it disconnects.

Restart-dependent updates and encrypted owner backups require leaving Park. They cannot silently restart the active desktop; run `lince` in a window after logout for them.

## Optional NixOS session entry

The flake provides `packages.<system>.lince-park` and an opt-in module:

```nix
{
  imports = [ inputs.lince.nixosModules.park ];
  programs.lince-park.enable = true;
}
```

This adds the executable and a **Lince** Wayland session entry to an existing display manager. It does not select the default session, enable a display manager, or select shell services. Device access goes through libseat and the system's existing seat/session setup. `LINCE_DRM_DEVICE` can select a particular DRM card node.

The [personal integration reference](park-personal-rollout.md) records the module import and session-provider details. It is not a pending first-install task.

## Checks and current limits

**Laboratory → Edit checks** repeats move and resize gestures at 58% zoom on a Square and both parts of a Fiote Castle. It checks the bounds after each drag and again after reopening the workspace. To run just these cases against an installed build, use `lince drive --suite workspace`. To check a Wayland window that changes its requested size, run `cargo test -p lince-interface programs::tests::end_to_end::edit_resizes_use_the_saved_window_box_and_follow_the_client` in the interface Nix shell.

From the repository root, check a packaged Linux release with its full build commit and the usual graphics libraries available.

```sh
python3 crates/lince/tests/park.py /path/to/lince FULL_COMMIT --weston /path/to/weston
```

The check uses temporary user directories and saves the build identity, step results and logs under `target/park-check-*`. Omit `--weston` for just the startup checks and four headless interface cases. With Weston and its adjacent `weston-presentation-shm` client it also verifies two private virtual outputs, frame feedback, buffer release and session shutdown. Physical modesetting and scan-out require a real Park session.

For development checks in the interface Nix shell, run

```sh
cargo xtask park ci
cargo xtask test-interface
```

`park ci` runs the compiler checks of `lince` (with and without Park) and of the interface (`lince-interface`), and the tests of the one-Lince-per-data-directory claim. `test-interface` runs the interface's cases by its driver, each on a temporary Cell (never Lince's data). The compositor's own tests are in `crates/compositor/tests`.
