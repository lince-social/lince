# Using Park

Lince has one interface. `lince` opens it in a window; Park is the same interface as the desktop session: `lince --park` runs it on the displays themselves (`crates/host-drm`) with its own Wayland compositor (`crates/compositor`), which shows other programs' windows beside Lince's and starts Xwayland for X11 programs. `lince --park-nested` runs the same session in a window inside the current desktop. Both start the interface's library (`lince_interface::product`, `crates/interface`) on Lince's own data directory and Cell.

The interface links Wayland and Vulkan system libraries: build it inside `nix develop .#interface`, or install the Nix package below. Nothing of the interface has been run yet; its state is written down in `crates/interface/HANDOFF.md` and `crates/compositor/HANDOFF.md`.

Current performance and correctness checks are tracked in the [Park plan](../../trails/lince/park/Park.lingua).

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

## Default controls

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
| Mod + Minus, Mod + Shift + Equal | Zoom out, zoom in |
| Alt + Tab, Alt + Shift + Tab | The next and previous recent window |
| Mod + 1–9 | Select a workspace |
| Mod + Shift + 1–9 | Move the selection, or the focused item, to a workspace |
| Mod + P | Desktop Operation |
| Ctrl + K | Operation |
| Mod + E | Desktop edit mode |
| Alt + E | Edit mode |
| Ctrl + Z, Ctrl + Shift + Z | Undo, redo |
| Mod + Y/U/I/O (Park) | Focus the monitor left, below, above, right |
| Mod + Ctrl + Y/U/I/O (Park) | Move the focused item to that monitor |
| Mod + Shift + Y/U/I/O (Park) | Move the row to that monitor |
| Mod + N (Park) | Open the chosen terminal |
| Mod + D (Park) | Open the chosen application launcher |
| Mod + Escape (Park) | Request the chosen screen locker |
| Mod + Shift + E (Park) | Log out of Park |
| Brightness, volume, microphone and media keys; Print, Ctrl + Print (Park) | The chosen external commands |
| Ctrl + Alt + F1–F12 | Switch virtual terminal in a physical session |
| Ctrl + Alt + Backspace | End the physical session |

Change a chord in the edit panel's **Shortcuts** page (Alt + E opens edit mode). The bindings are saved in `interface.lingua` in Lince's data directory, and Park keeps them while a program has the keyboard. Commands without a default chord (the layouts, compact groups, scratch items, magnification and more) are in the same list and in Operation, where `/session/logout` logs out.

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

The external commands (brightness, volume, microphone, media, screenshots, the chosen editor) are chosen under `external`, each a program as above plus `allow_when_locked`. Only hardware and media controls may be allowed while the session is locked. Brightness and volume repeat while their key is held. Programs Park starts get its Wayland socket, its Xwayland display and Wayland toolkit settings, at the process's base priority and without the capability the session may hold for its own GPU priority.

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

```sh
cargo xtask park ci
cargo xtask test-interface
```

`park ci` runs the compiler checks of `lince` (with and without Park) and of the interface (`lince-interface`), and the tests of the one-Lince-per-data-directory claim. `test-interface` runs the interface's cases by its driver, each on a temporary Cell (never Lince's data). The compositor's own tests are in `crates/compositor/tests`.
