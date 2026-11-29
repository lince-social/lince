# Trying the display-plane host on a TTY

This is for the owner. It checks the interface's physical-session host (`crates/host-drm`) on
the real displays.

The check takes over both displays only while it runs, then gives them back. It never touches
the running desktop: it refuses to start inside one, and libseat refuses a terminal another
compositor controls.

## What is checked, and what is not yet

`drm-check` runs the host by itself, without the Stage. It checks:
- the seat (libseat over logind);
- a mode set on every connected output;
- a frame per vblank on each output, with damage clips and buffer ages: it paints a moving bar
  on the CPU;
- each output's flip timing;
- the pointer on the cursor plane, keys, Ctrl+Alt+F switching away and back, and hot-plug.

The whole interface on the displays (`lince-interface window --host drm`, with the Stage rendering on
the GPU into scan-out images) is the second check, below: [The whole interface](#the-whole-interface-lince-interface---host-drm).

## 1. Build, from the desktop

```
cd ~/git/lince-social/lince
crates/host-drm/scripts/try-on-a-tty.sh build
```

Optional: `crates/host-drm/scripts/try-on-a-tty.sh probe` prints what the KMS device offers
(connectors, modes, planes, formats). It is read-only and safe inside the desktop.

## 2. Go to a free virtual terminal

Press **Ctrl+Alt+F3** and log in there. The desktop keeps running on tty7. If Ctrl+Alt+F3 does
nothing under Niri, use `sudo chvt 3` from a terminal.

## 3. Run the check

```
cd ~/git/lince-social/lince
crates/host-drm/scripts/try-on-a-tty.sh run        # 60 s; `run 120` for longer
```

What you should see on both displays:
- a dark background;
- four colour blocks at the top left: red, green, blue, white. Wrong colours mean the pixel
  format is read wrongly;
- a white bar moving left to right, smoothly, one step per refresh;
- a square at the top right that changes colour with every key you press;
- the mouse pointer, an arrow drawn by the cursor plane.

## 4. Things to try while it runs

| Do | Expect |
| --- | --- |
| Move the mouse across both displays | The arrow crosses where the displays touch (the panel on the left, the monitor on its right) and follows without lag |
| Press keys | The square changes colour |
| Ctrl+Alt+F7, wait, then Ctrl+Alt+F3 | The desktop comes back on tty7; on the way back to tty3 both displays show the pattern again within a moment, the bar still moving |
| Unplug the HDMI cable, wait, plug it back | The panel keeps going; the monitor comes back with the pattern |
| Escape (or Ctrl+Alt+Backspace) | The check ends and the terminal comes back |

The check also ends by itself after the time given (60 s by default).

## 5. Afterwards

The script prints a summary and the path of the full log (`target/next-seat/drm-check-….log`).
The lines that matter:

```
drm-check: output 0: … frames, … intervals, p50 16.650 ms, p99 … ms, max … ms, N longer than 1.5 periods …
drm-check: output 1: … p50 16.667 ms …
```

- p50 should be the display's period: about 16.650 ms on the panel (60.059 Hz) and 16.667 ms on
  the monitor.
- "longer than 1.5 periods" counts missed vblanks. Expect 0, or a handful around the moments you
  switched terminals or replugged a cable.
- The `stats` line counts commits, flips, busy CRTCs, failures, cursor commits and mode sets.

Send the log, or the summary lines, to the next session.

## If something goes wrong

- Escape or Ctrl+Alt+Backspace end the check. It also ends by itself.
- Ctrl+Alt+F7 always goes back to the desktop.
- From another machine: `pkill drm-check`. When the process ends, the terminal gets its text
  console back.
- The check changes nothing persistent: no configuration, no data directory.

## Settings worth knowing

Environment variables, read by `drm-check` and by the host in general:
- `LINCE_DRM_OUTPUTS="eDP-1:off"` leaves an output alone. Other options:
  `mode=1920x1080@60`, `pos=1366x0`, `scale=1.25`, `vrr=0`.
- `LINCE_DRM_NATURAL_SCROLL=1` and `LINCE_DRM_TAP=0` set the touchpad.
- `LINCE_DRM_XKB_LAYOUT=br` sets the keyboard layout.
- `LINCE_DRM_RING=3` uses three scan-out buffers per output instead of two.

The full list is in `src/config.rs` (`DrmConfig::from_lookup`).

## The whole interface: `lince-interface --host drm`

This is lince-interface as the desktop: the canvas, programs' windows (Wayland and X11), on both
displays, from a free virtual terminal. It also checks three things that only work on the displays:
- **GPU priority** (`05u` #37): the interface's GPU queue goes first, and its frame thread
  runs above other programs. This needs the `CAP_SYS_NICE` grant.
- **The GPU's efficient clock floor** (`05u` #41): while a Park session runs, its lowest clock is
  raised to the GPU's efficient one (350 MHz on this Iris Xe), and put back after.
- **Programs' windows on planes**: a full-screen opaque window is scanned out directly, and
  others ride overlay planes, with nothing composed.

### 1. Build, from the desktop

```
cd ~/git/lince-social/lince
nix develop .#interface -c crates/interface/scripts/build-measure.sh build --profile fast
```

The binary is `target/next-backend/fast/lince-interface`. It keeps its data in its own directory
(`~/.local/share/lince-interface/dev`), never in your Lince data. On a fresh directory, run
`target/next-backend/fast/lince-interface fixtures` once first (inside `nix develop .#interface`).

### 2. Run it on a free virtual terminal

As in step 2 above, press **Ctrl+Alt+F3** and log in. Then either:

```
cd ~/git/lince-social/lince
crates/host-drm/scripts/try-on-a-tty.sh interface 60                   # without a grant
crates/host-drm/scripts/try-on-a-tty.sh interface 60 --priority        # with CAP_SYS_NICE
```

`--priority` gives the program `CAP_SYS_NICE` the way the park module's wrapper does (permitted,
effective, inheritable and ambient). sudo asks for your password once. To open programs, add them
after `--`, for example `interface 60 -- --program foot --program vkcube`.

The record's `priorities.threads` lists every thread's nice value by name; `host.outputs` and
`host.gpu_floor` are the host's own (`jq .priorities,.host target/next-seat/interface-drm-….json`).

The program ends by itself after the time given. Ctrl+Alt+F7 always goes back to the desktop.
The GPU hang watcher runs with it and stops it at the first GPU hang (exit status 99).

### 3. What to look for

The script prints a summary of the run record (`target/next-seat/interface-drm-….json`):

| Line | With `--priority` | Without |
| --- | --- | --- |
| `GPU queue priority` | `realtime` or `high` | `medium` |
| `threads raised` | `True`; stage `{'-10': 1}`, content `{'-5': 1}` | `False`; stage and content at the base nice |
| `workers` (upload, images, splats, … the Stage started) | at nice 0: below the frame thread, as `05n` §7 ranks them | at the base nice |
| `CAP_SYS_NICE at start` | `True`; `passed on: False`; `threads at the clear: 1` | `False` |
| each `launched …` line (Xwayland, your programs) | `nice` = the base nice, `holds no capability: True` | the same |
| each `output` line | `direct scan-out` above 0 while a full-screen opaque window shows; `with overlays` above 0 while an opaque window rides a plane | the same |
| `GPU floor` | see below | the same |

The base nice is the nice value you started it at, 0 from a login shell.

For the planes: a window is an overlay candidate when its program declares its content as video
or game (`wp_content_type_v1`; render's DR-42) or when it draws at the display's rate (16 new
frames within half a second; it stays a candidate while it draws at least once a second, DR-86),
in an XRGB or XBGR buffer, or an ARGB or ABGR buffer whose opaque region covers the window (DR-84;
the host takes those with their alpha ignored, `DECISIONS.md` H-25). A window that goes quiet or
translucent is drawn back into the composed frame in the same commit that drops its plane. A
full-screen opaque window is scanned out directly. To see an overlay, run a program that draws
continuously in a window, such as mpv playing a video or vkcube: its output line's
`with overlays` rises above 0, and the Stage's `overlay_frames` rises with the program's frames.

### 4. The GPU floor, in a Park session

The floor follows the Park session (the display manager's "Lince (Park)" entry), not this check,
so `lince-interface --host drm` from a terminal only reports it: `GPU floor: {… 'active': False}`
unless a Park session's service raised it. To see the floor work:
- before: `cat /sys/class/drm/card1/gt_min_freq_mhz` shows `100`;
- log into the Park session, and from its terminal run the same `cat`: `350`, and
  `journalctl --user -u lince-park-gpu-floor` shows the change from 100 to 350 MHz;
- log out and run the same `cat` again: `100`, and the journal shows it put back.

In the record, `writable: True` means your user may set the floor (the udev permission). The
floor never changes the highest clock, and the idle GPU still sleeps fully, so wear is unchanged.

### On NixOS: the park module's options

Priority for the Park session (`lince --park`, the `lince-park` package built from source,
which declares `lincePark.clearsInheritedCapabilities = true`) is these lines:

```nix
programs.lince-park.enable = true;
programs.lince-park.gpu.priority = true;        # CAP_SYS_NICE for the session's program
```

and the floor, for a machine without your own floor file:

```nix
programs.lince-park.gpu.efficientFloor = true;  # the floor while the session runs
programs.lince-park.gpu.floorGroup = "video";   # who may set it (the session's users must be members)
```

With a package that does not declare `lincePark.clearsInheritedCapabilities` (a binary release
from before it was declared), the session drops the capability before it starts (harmless, no
effect). After a rebuild,
`getcap /run/wrappers/bin/lince-park-session` shows `cap_setpcap,cap_sys_nice=ep` (the wrapper
also needs `cap_setpcap` to hand the capability on through the ambient set).

`gpu.efficientFloor` works for whichever program the session runs. Your own
`lince-park-gpu-floor.nix` already does the same, with a unit of the same name, so keep one of the
two. Enabling both fails at evaluation, on the unit's two definitions.
