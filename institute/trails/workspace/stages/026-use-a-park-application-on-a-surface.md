# Stage 026 — Use a Park application on a surface

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-026` branch cut from origin/main.

## Codex implementation handoff

The Park Stage now derives Wayland buffer scale from placement and camera zoom across visible outputs. Frame callbacks remain queued while only a covered, distant or back-facing panel shows the client. The existing compositor owns local focus, popup events and surface-tree scale delivery. The null-output replay in crates/stage/tests/outputs_null.rs checks a twofold zoom at fractional output scale. Local builds and runtime measurements were deferred to CI. Remote participant pixel and input grants, damage-only mip generation and an end-to-end spatial panel capture remain outstanding.

## Codex implementation handoff

GitHub run 47531403839 reached the null Stage replay but timed out waiting for 360/120 after a 2× zoom. The compositor previously reported projected scale only after a draw-list rebuild. It now updates the preferred scale on each changed flat-view zoom even when the visible set stays constant or bypasses draw-list building. The original exact 360/120 assertion remains in place; the new CI run is pending.

## Local verification and fixes (2026-12-10, stage-fix-026)

Checked in a nested Park session (`lince --park-nested`) inside an isolated headless sway, with
CI binaries of main 5d0723c57 and of this branch (79d0a54b3); evidence in `target/local-pass/026-final/`
(not committed). Driven by a persistent virtual pointer and wtype on the isolated sway; GTK's
`gtk3-widget-factory` and foot as the applications, protocol logs with `WAYLAND_DEBUG`.

- **Popups.** A GTK combo menu and a context menu open where their positioners put them against
  the panel, take the pointer (an item chosen by click is applied) and get the keyboard focus.
  Three faults were found and fixed here: the part of a popup past the panel's box was drawn but
  the pointer there went to the canvas (the flat hit test took a window only inside its box;
  `Stage::window_part_at`); a press on the canvas left a program's menu open
  (`ProgramEv::PressOutside`, `Compositor::dismiss_popup_grab`); the glue never gave the
  Compositor the popup constraint of `02d` §9.2, so a menu near the output's edge left the
  screen (`Stage::window_popup_area`, set before each dispatch). Tests: `program_input_null`'s
  `a_popup_past_its_windows_edge_takes_the_pointer_there`, `outputs_null`'s
  `a_windows_popup_area_is_the_output_in_its_own_px`.
- **Back-facing panel.** In a 3D view a window seen from behind kept getting frame callbacks:
  `frame_views` tested only the panel's own pose as a flat view draws it. A spatial view now asks
  whether its camera is on the side of the panel's normal (the side `pick::face_hit` hits), each
  frame its faces stay the same. Test: `facing_null`. Input from behind is refused by
  `face_hit`. Not reachable in the nested session today: a program window is always mapped flat
  (no UI turns it) and the ground stops the 3D camera at the canvas, so it cannot be seen from
  behind; how a back-facing window is drawn (it is not culled) is unverified.
- **Grants.** The local capture grant works: without it a window is left out of an output
  capture, not listed in `ext-foreign-toplevel-list` and cannot be captured alone; allowed from
  Edit → Park → External capture, it is listed and captured; revoked, it is refused again, and
  the host keeps using the app. Remote participants' pixel and input grants (H9, this card's
  "revoke a guest's media and input grants") are not implemented: no code path publishes a
  hosted app's pixels or takes its input from another participant.
