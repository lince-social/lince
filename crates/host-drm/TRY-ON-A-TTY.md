# Trying the display-plane host on a TTY

This is for the owner. It checks the new core's physical-session host (`crates/host-drm`) on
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

The real interface (`lince-next --host drm`, with the Stage rendering on the GPU into scan-out
images) needs the Program to wire the host's entry point. When it does, the same steps apply,
with that command in step 3.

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
