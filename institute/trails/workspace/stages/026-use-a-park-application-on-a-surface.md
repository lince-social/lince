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

## Remote guest grants (2026-12-10, stage-026-guest-grants)

R0284's last part, and this card's "revoke a guest's media and input grants", built on the call
(`engine::calls`) and the Stage's own window capture. Not run live: CI's null-host Stage tests and
the engine's call tests only (below).

- **Built.** `crates/stage/src/stage/guests.rs` holds two grants per program window, apart from
  each other and from the local capture grant (`CAPTURE_OK`, which stays the grant of capture
  clients on this machine). *Media* (`Stage::grant_guest_media`) publishes the window's pictures
  to a `GuestFeed` from a capture session of the Stage's own (`GUEST_SESSION`; admitted for the
  window without `CAPTURE_OK`, its frames kept from the glue's capture events), at an admitted rate
  (at most 10 a second; a picture when the window changes, again every 2 s) for an admitted
  lifetime (at most 2 h; the Park asks for 1 h), scaled to at most 1280 × 1080. *Input*
  (`Stage::grant_guest_input`) is for one call participant (its `organ:person:device` key) on a
  window whose media is granted; `Stage::guest_input` turns that guest's `GuestEvent` (points as
  fractions of the picture, keysyms resolved by the host's keymap without touching its xkb state,
  `Keyboard::guest_key`) into `ProgramInput` for that window, the queue the Stage's own input
  reaches programs by. Refused events are counted (`GuestCounts`), never applied.
- **Transport.** A guest's pointer and keys travel as a new call signal, `Signal::Input` (1–32
  `InputEvent`s, each bounded: points in 0–1, `BTN_LEFT`–`BTN_TASK`, at most 10 wheel steps, a
  29-bit keysym, Shift/Ctrl/Alt/logo only), relayed by the call's Cell like the other signals and
  within the same inbox limits; a peer data channel would have changed the call's media
  description, which peers check strictly. The host polls every 200 ms while someone may operate
  its window (1 s otherwise). The shared window is the call's screen source: `Tracks::window`
  (`WindowShare`: title, rate, end time, the keys of who may operate it; absent from older peers)
  is checked by the Cell (only with `screen`, within bounds), and the media worker takes the
  pictures (`session::Command::Feed`) instead of an operating system capture.
- **Focus ownership.** The host keeps the seat: a guest's event applies only while the window holds
  the host's keyboard focus and the host has used no pointer, key or touch for 500 ms. It never
  moves the focus, raises or moves a window, and never reaches the canvas, an element or another
  window.
- **Withdrawal.** Revoking media ends the window's input grants with it; the feed's live flag drops
  before the call returns, the media worker stops the source within its 5 ms turn and clears what
  waits to be sent, and peers see the screen track end. Revoking input releases the keys and
  buttons that guest held. The session lock (locked or a lock asked for), leaving or ending the
  call, the window unmapping and the lifetime's end withdraw both; nothing is granted again by
  itself. Grants are never saved.
- **Interface.** Edit → Park → External capture, under each selected window's capture setting: a
  line with the grant's rate, time left, pictures sent and who operates it, "Share with call
  guests" / "Stop sharing with call guests", and while shared one "Let {name} operate this window"
  / "Stop {name} operating this window" per call participant. A shared window shows a notice
  pinned to its bottom edge (`lince_workspace::shared_windows`; the not-responding notice keeps the
  top). Both sides' call panels say it in the host's participant line ("sharing window “…” · 10
  pictures a second · 59 min left · operated by …"): the call's resource view of the stream. A
  guest's tile of a shared window takes clicks, the wheel and keys (`Command::Remote`) and sends
  them only when the host lists this device as an operator. While a window is shared the call's
  "Choose screen" is refused and "Stop sharing screen" ends the window's media grant.
- **Tests.** `crates/stage/tests/guests_null.rs`: no grant, no pictures and refused input; a media
  grant publishes that window only, never to a capture client, and survives the local grant
  changing; an input grant applies one guest's events to that window only and only while it has
  the focus; the host's own input wins for 500 ms; revoking media stops pictures, revoking input
  refuses later events and releases held keys while host input keeps working; the lock withdraws
  both and nothing comes back; an unmapped window ends its grants. Unit tests in `guests.rs`,
  `engine::calls` (`Signal::Input` and `WindowShare` bounds, older peers' tracks), the interface's
  `media::guests` and `lince_workspace::shared_windows`; `crates/engine/tests/calls.rs`'s
  `guest_input_and_window_shares_are_bounded_and_relayed_to_the_admitted_host`.
- **Not verified, and limits.** No real two-machine call, no live Park session: the pictures'
  content (the null host draws nothing), the encoder and decoder path of a fed screen source, the
  latency of input through the Cell's poll, and the guest's tile input were not seen working. No
  Workspace case: the null-host case runner starts no Park program and no call. A guest's click is
  a whole press and release at one point (a tile hears presses, not motion or drags), and keys are
  sent as press and release; a guest cannot drag. One window at a time is shared, as the call has
  one screen track.
