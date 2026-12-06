# Stage 015 — handoff note (agent, 2026-12-05)

Notes beside `015-see-another-participants-pointer-in-your-frame.lingua`, which agents do not
edit. Branch `stage-015`, cut from `stage-011` (whose host, peers and sessions it builds on), with
`main` merged. **Nothing here was compiled or run by the agent**: the code, the tests and the case
wait for CI (`stage-checks.yml`) and the manager's run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Presence samples and datagrams (D03.6, SH.R2) | `crates/journal/src/model/share/presence.rs` | `Presence`: a frame (a placement's `SlotId`, the same id frame parents use; `None` the root frame), a position local to it in whole millimetres (`i32`), a `Shape` (cursor, or avatar with a 16-bit heading) and an optional selected placement. `Sample` adds a wrapping 16-bit sequence number. `Datagram`: `Mine` and `Bye` (peer to host), `Theirs { handle }` and `Gone { handle }` (host to peer), with the share codec's explicit encoding (a flags byte, zigzag varints). Widest datagram 56 bytes, an ordinary cursor 25 to 40, every one under `MAX_DATAGRAM` = 64. Not the model codec, not in the document |
| Publisher | `presence::Publisher` | Send on change at most every `MIN_INTERVAL` (16 ms), a heartbeat every `HEARTBEAT` (1 s), `bye` to opt out, `reset` when the session ends |
| The host's relay | `presence::Relay`, `Host::datagram`, `Host::datagrams`, `Host::expire`, `Host::relay` in `share/host.rs` | A datagram is taken only on an open session owned by the principal the transport authenticated and admitted by the policy now, under 64 bytes, with its frame and selection placements of the document (`covered`). Each sharing session gets a `u16` handle scoped to the host's sessions; a stale or duplicate sequence number, or one faster than `MIN_RELAY`, is dropped. Samples fan out to every other open session. `Bye`, a session ending (`Leave`, `close`, revocation, a policy change: `Host::end` calls `Relay::forget`) or three missed heartbeats (`EXPIRY` = 3 s, `Host::expire`) end a presence and fan out `Gone`. Presence never calls the store |
| Receiver | `presence::Others` | Keeps the last 32 samples per handle with their arrival time; drops older sequence numbers (counted as `stale`); drops a handle not heard for `EXPIRY` on its own (a lost `Gone` does not leave a ghost); `seen(now)` shows each participant `DELAY` (150 ms) in the past, linearly interpolated between the two samples around that moment (snapped when the frame changes) |
| Projection into a viewer's own presentation | `presence::Viewpoint`, `presence::apparent` | A viewer's view is a frame plus its eye's pose there, never sent. `apparent` relates a sample's frame and the view's frame through their nearest common frame parent (the placement chains of the viewer's replica), not through root positions, and gives metres along the eye's axes |
| Laboratory | `crates/workspace/src/scene/presence.rs`, `scene.rs`; `crates/interface/src/scene_doc/presence.rs`, `scene_doc.rs` | "Share pointers" in the Scene document inspector, Showoff only, collapsed by default, beside "Invite someone", same `look` controls. Hosts the bracket assembly (store `showoff-presence`) for an invited editor and visitor, then: editor shares a pointer in Bracket assembly 1's frame (selecting it); visitor shares an avatar at its eye; the visitor's view moves into Bracket assembly 2's frame; the editor moves Bracket assembly 1 (its pointer follows the frame); the pointer glides ten seconds over a link dropping 1 datagram in 100; stop sharing; disconnect / reconnect the visitor; end the visitor without a goodbye. The lines show what each shares (bytes and sequence of its last sample), its own view, and where it sees the other from its eye. A presence clock of 16 ms frames makes every run the same. `Session::presence` is carried through the Example, New and Open resets |
| Driver case | `crates/interface/cases/workspace-015-shared-presence.case`, in `BUNDLED`, tag `workspace` | The showcase end to end |

## Completion checks and what covers them

| Check | Covered by |
| --- | --- |
| Move the visitor's view independently, then disconnect: the remote presence disappears; the authored scene and physical bodies retain their state | `share::presence_tests::the_visitors_view_moves_on_its_own_and_disconnecting_ends_only_presence`: each participant sees the other from its own eye (exact apparent positions); the visitor's view moves into Bracket assembly 2's frame, the editor sends nothing and its own view is unchanged, the editor sees the avatar follow the visitor's view; Bracket assembly 1 moved on the reliable stream carries the pointer with it without a new sample; opting out ends the pointer; closing the visitor's connection ends its avatar in the editor's view at once while the store's log position, revision and document and the editor's replica stay equal. The laboratory test `scene_doc::presence::tests::the_editor_and_the_visitor_see_each_other_from_their_own_views` and the case (disconnect status checks entries and revision) |
| One presence sample on the wire under 64 bytes | `one_presence_sample_on_the_wire_is_under_64_bytes` (widest `Theirs` = 56 bytes, every kind round-trips; an ordinary cursor within D03.6's 20–40); every datagram in the other tests is asserted under 64; the case shows "sample 1: 40 bytes" for the pointer and 11 for the avatar |
| Visitor's process ended without a goodbye: pointer gone within 4 s | `a_visitor_ended_without_a_goodbye_is_gone_within_four_seconds` (deterministic clock, 16 ms frames; with the host's `Gone` delivered and with it lost, gone at most 4 s, in fact at most `EXPIRY` + one frame after the end; the reliable session and the store untouched); the case's "End the visitor without a goodbye" |
| One datagram in a hundred dropped: motion stays continuous | `motion_stays_continuous_with_one_datagram_in_a_hundred_dropped` (a pointer at 1 m/s, 6,000 frames at 60 Hz, every 100th datagram both ways dropped, ≥ 100 lost: every rendered frame is exactly where the pointer was 150 ms before, within 1e-9 m, every step between 16 and 17 mm); `a_reordered_or_duplicated_sample_is_dropped`; the case's glide (625 samples, "continuous motion") |

Also `presence_is_taken_only_from_admitted_sessions_within_the_document` (a frame that is not a
placement, another principal's session, a 64-byte datagram, a forged `Gone`; revocation ends the
avatar and refuses later datagrams).

## Design items

- **D03.6 Presence** — unreliable datagrams, integer handles scoped to the session, fixed-point
  positions local to a frame, send-on-change with a 1 Hz heartbeat, expiry after three
  heartbeats, interpolation at the receiver at 150 ms; samples of 11 to 56 bytes. It does not
  ride the live loop.
- **SH.R2** — the presence part: datagrams beside the reliable stream of stage 010.
- **03.T05** in part: canonical frame identity through the envelope, bounded cursor/selection and
  lightweight avatar, sequence and expiry, visible opt-out; view-local origins stay the viewer's.
  **R0837 / R0064**: presence grants nothing and creates no body or geometry (it never reaches
  the store or the Stage).

## Not done, and places unsure to compile

- **No network transport.** Datagrams are loopback bytes in one process, as stage 010's stream;
  iroh datagrams on the session's connection are not wired. The laboratory's link is simulated.
- "Physical bodies retain their state" is covered only in that presence never reaches the store,
  the canvas or the Stage (zero calls); no physics world is stepped in the test or the case.
- **Follow** (a viewer binding its view to another's presence) is not built; shared camera
  bindings stay absent rather than implicit.
- A receiver interpolates by arrival time (no sender clock on the wire); jitter on a real network
  would show as small speed changes. A presence whose frame changes between two samples snaps.
- Interest (D04.7) does not filter presence: every open session hears every presence.
- Unsure: the `run` closure with annotated `&mut` parameters in `presence_tests.rs`; the
  `match self.present.get_mut(..)` arms in `Relay::hear` (the `None` arm inserting); the borrow
  splits in `scene_doc/presence.rs` (`tick`, `EditorStop`, `EditorMove`: `s.host`, `s.editor`,
  `s.visitor` and `s.link` borrowed apart); glob `use super::*` in `presence_tests.rs` beside a
  local `FRAME` that shadows `share::FRAME`; whether the opened section fits the 1920 × 2600 output.
