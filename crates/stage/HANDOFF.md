# `lince-stage` — hand-off

The Stage of the interface core: the thread that owns the scene, the frame clocks and every
GPU submission, and routes all input (design: `.agents/reports/interface-architecture/04c-rendering-core.md`
C1–C7, C10, C12; `05n` for threads). Two workstreams share the crate (`07-workstreams.md` §2):
**Stage · shell** (input, the shell's world model, cards, element properties, hosts, the wire
contract) and **Stage · render** (GPU, presentation, text, scene encoding, capture, the 3D world).
Each keeps its own section here. Decisions are in [`DECISIONS.md`](DECISIONS.md) (`D-n` shared,
`DS-n` shell, `DR-n` render); the crate-root docs in `src/lib.rs` list the Program's API.

## Stage · shell

**Paths:** `src/host/**`, `src/input/**`, `src/shell/**`, `src/stage/input.rs`,
`src/stage/cards.rs`, `src/watchdog.rs`, and the whole of `crates/wire` (the contract between
threads). Shared with render, additive edits only: `src/lib.rs`, `src/stage/mod.rs`,
`src/stage/proto.rs`, `Cargo.toml`, `DECISIONS.md`, this file.

**Made in shell's files by render under the coordinator's one-off (26 November):**
`HostEvent::Presented` carries `seq: Option<u64>` (the parent's `wp_presentation` sequence with
its VSYNC flag), forwarded by `host/nested.rs`, matched in `stage/input.rs` and passed through
`on_presented` (DR-45); `Stage::ensure_world` is `pub(crate)` for the static-collider sender
(DR-43). Round 5, the programs' cursor images (DR-47): `CursorSent.image` and `HostCursorSent`,
`cursor_wanted`/`pointer_image`/`take_cursor_update`/`sync_host_cursor` in `stage/input.rs`;
`Host::set_cursor_image` (a default no-op) in `host/mod.rs`; the nested host's custom cursor
(winit's `CustomCursor`, `custom_cursor`, `straight_rgba`, one flag per window) in
`host/nested.rs`. Round 7: `select::OUTLINE_COLOUR` lost its `allow(dead_code)`, now that
render's marks encoder reads it (DR-56). Round 7, under main's one-off for the wake coalescing
(DR-58's measurement aids, DR-59): `host/nested.rs` — `NestedOptions::parent_noise_hz`, the present
threads' acquisition times in `stats()`, then the Stage as the parent connection's one reader
(`before_block` dispatches what another reader queued or takes the read guard, `after_wake` reads
or drops it, `poll` dispatches the tap's and the seat's queues and pumps winit; `sources()` the
connection's socket first, winit's descriptor gone), the wl-tap and wl-seat threads gone, `acquire`
taking the present thread's image without a wake (`awaiting`, `await_targets`, `take_present`);
`host/seat.rs` — `SeatReader` without its thread (`start(conn, surfaces, &mut first)`,
`dispatch`); `host/mod.rs` — `Host::before_block`, `Host::after_wake` (default no-ops; the widened
one-off); `watchdog.rs` — `Watchdog::start_with`, `Deadline` (timerfds the Stage arms and disarms),
the watchdog polling them and its eventfd with timed waits; `stage/mod.rs` `run_with` — the two
hooks, the Stage's deadline, `StageCounters::watchdog_wakes`. Round 11, under main's one-off:
`tests/input_null.rs`'s `focus_with_follow_slides_the_camera_to_the_item` on the virtual clock,
stepped one frame period at a time through `StageHandle::step_clock` (render's DR-78; 20 of 20
beside ten idle-priority burners). Round 12 (27 November), under main's one-off: `host/nested.rs`
pumps the window toolkit with no timeout (`WaitUntil(now + 20 ms)` for the start-up pumps, `Poll`
after them; `App::resumed` sets no flow), so winit starts no "pump_events mon" thread taking a read
intention on the parent connection after every pump — lince-interface's wake-ups with Firefox inside
646 → 408 a second, the Stage's 6.9 → 5.8 per program frame (render's DR-87).

**Made in shell's files by Content under main's one-off (round 9, 26 November; the hover design
main approved):** `hit_flags::HOVER` in `wire/src/hit.rs` and `UiEvent::Hover { item, node,
bind_gen, on }` in `wire/src/event.rs`; in `stage/input.rs`, `Seat::hover_region` and
`Stage::hover_region`, called from the motion hit test `Grab::None` already makes for the cursor
(beside the tooltip's) and from `pointer_left`: when the `HOVER` region under the pointer changes,
Content gets one `Hover` for the region left and one for the region entered; nothing per motion,
nothing during a grab, nothing more for a frame without `HOVER` regions. Test `elements_null`
`a_hover_region_tells_content_when_the_pointer_enters_and_leaves_and_nothing_between`; the input,
select and elements null suites passed before (16, 12, 13) and after (16, 12, 14). Content's side
is `Handlers::hover` / `World::on_hover` (its C-119).

### What is built

**The Compositor's one-off edit (round 5, granted by `main` while shell is paused; DS-73):** in
`stage/input.rs`, a window holding a pointer lock keeps the pointer as a confining one does.
Presses and the wheel go to it whatever native content covers it, no `Leave` goes to it, and
`set_pointer_constraint(.., Some(Lock))` gives it the pointer. Test:
`program_input_null::a_locked_window_keeps_the_pointer_where_native_content_covers_it`.

| Area | Where | State |
| --- | --- | --- |
| Keyboard: the Stage's xkb state, compose, repeat; the nested host's own `wl_seat` | `input/keyboard.rs`, `host/seat.rs`, `stage/input.rs` | built, tested (`tests/keyboard_null.rs`); DS-1–DS-6 |
| Hit testing, presses by mode, implicit grabs, two hit maps per item (C12.3 "which map"); an item with no map, or drawn below Live, is its body; in edit mode a control keeps its press | `stage/input.rs`, `input/hits.rs`, `input/gesture.rs` | built, tested (`tests/input_null.rs`, `tests/elements_null.rs`); D-74, D-75, DS-28, DS-29 |
| The router: ordered input, Content hand-offs, the barrier (C12.2) | `input/route.rs` | built, model-tested |
| The wheel: native scrollers, `WHEEL` regions, zoom ×1.2 about the pointer, full scroll frames | `stage/input.rs`, `input/camera.rs` | built, tested; D-76, DS-4, DS-7 |
| Focus slide (camera-follow) centred in the work rectangle | `stage/input.rs`, `shell/screen.rs` | built, tested; D-77, DS-16 |
| Program input: drags, pointer lock and confinement, touch, touchpad gestures | `stage/input.rs`, `input/programs.rs` | built, tested (`tests/shell_null.rs`); DS-14 |
| Cards for owners: grid, groups, graph through Dynamics, Areas inside owners | `stage/cards.rs`, `shell/arrange.rs` | built, tested (`tests/cards_null.rs`, `tests/graph_null.rs`); D-80, DS-9–DS-13 |
| Saving the user's changes (J-21) | `shell/saved.rs` | built, tested; DS-8, DS-11 |
| Overlay views (the screen layer) | `stage/input.rs`, `shell/view.rs` | built, tested (`tests/overlay_null.rs`); DS-12 |
| Element properties of any placement (`05u` #38): pinned to the screen (anchor plus offset), fill, layer, visibility, reveal, popups anchored to a control, edit mode, modal and capture; the screen layer per output | `shell/screen.rs`, `lince_wire::screen` | built, tested (`tests/elements_null.rs`, `tests/shell_null.rs`); DS-15, DS-16, DS-18, DS-19 |
| Elements Content declares itself: `UiEvent::ItemBlock`, `ShellRequest::Declare` | `shell/declare.rs` | built, tested (`tests/shell_null.rs`); DS-17 |
| The physical session's host events (KMS host P-1 … P-10): presentable, output changed, session, touch, tablet, lid, cursor-only commits' Stage side, VT switch, LEDs, vblank time | `host/mod.rs`, `stage/input.rs` (`host_event`) | built, tested (`tests/host_null.rs`); DS-20; the clock side of cursor-only commits is render's |
| Held-back geometry: a press reads what its output shows (C12.3) | `input/held.rs`, `stage/input.rs` | built, tested (`tests/input_null.rs`); DS-21; Dynamics poses sampled in compose wait for render's hook |
| Demand during motion: nearest first, Live only at rest and inside the core; sent again when the scale moves at the same level; says whether it comes from motion | `shell/view.rs` | built, tested (unit); DS-22, DS-27, DS-31 |
| Input-to-frame latency traces, split by stage | `input/latency.rs`, `stage/input.rs` | built, tested (`tests/latency_null.rs`); measured on the null host and, at 60 Hz, on the headless and nested GPU hosts (pan 15.4–15.7 ms, key 11.2 ms headless and 4.0 ms nested to the host's latch, wheel 16.0 / 4.2 ms; medians): DS-23 |
| Watchdog: each overrun says where the thread's time went (CPU, run queue, blocked, major faults) and what it was doing at each look (running, or asleep in which kernel function and system call) | `watchdog.rs`, `lince_wire::watchdog` | built, tested (unit); D-78, DS-30 |
| The `Camera` request by element and the zoom report by canvas workspace | `stage/input.rs` | built, tested (`tests/shell_null.rs`); DS-25 |
| Tooltips: hover events for `TOOLTIP` regions, the tooltip element placed above its control and hidden by the Stage | `shell/screen.rs`, `lince_wire::screen::place_tooltip` | built, tested (`tests/elements_null.rs`); DS-32 |
| Value controls dragged by the Stage: the thumb moves in the frame, Content hears begin, moves and end | `stage/input.rs`, `lince_wire::hit::ValueTrack` | built, tested (`tests/input_null.rs`); DS-33 |
| Static colliders on the wire for Dynamics (`StaticShape`, `DynCmd::SetStatic`); the sender is render's | `lince_wire::dynamics` | types and unit test |
| Frame callbacks for Content's items (`ShellRequest::FrameRequest` → `UiEvent::Frame`): answered at once when the output has not answered the item for its newest vblank, else at its next presented vblank (a flip, or a vblank with nothing new); held while no output shows the item at Live; at most once per vblank; an idle output is armed for it, late-latched, and composes nothing | `shell/frames.rs`, `stage/input.rs` (`arm_idle_for_frame`); hooks in `stage/mod.rs` (`apply_txn`, `on_flip`) and `stage/compose.rs` (the idle path) | built, tested (`tests/frames_null.rs`, unit); DS-34 |
| A pinned element's gesture saves its `Pin` (J-23): a move `{ Pin }`, a resize `{ Natural }` then `{ Pin }`, never `pos` | `shell/saved.rs` | built, tested (`tests/cards_null.rs`); DS-18 |
| The selection, its smallest part (`05al`): a press selects in edit mode, a background click clears; `Ctrl` + right click; normal mode's left press on the canvas clears; `UiEvent::Selection` to Content. The binding table of key step 4: `Delete` runs `DELETE_SELECTION` → `UiEvent::DeleteRequest`, `Escape` clears, only with no focus, capture or modal; `ShellRequest::Command` runs a Stage command | `shell/select.rs`, `input/bindings.rs`, `stage/input.rs` (press, release); hook in `stage/mod.rs` (`route_key`) | built, tested (`tests/select_null.rs`, unit); DS-35 |
| Removing elements (`ShellRequest::Remove`): hidden for good (`pl_flags::REMOVED`), never hit, out of focus, rules, popups, tooltips, selection, frame callbacks, arrows and Dynamics; a removed owner takes its cards; one saved batch of `RemovePlacement`, cards first, a revealed element's `Visibility::Always` before its trigger | `shell/remove.rs`, `shell/screen.rs` (`screen_forget`), `stage/cards.rs` (`cards_forget`), `shell/saved.rs` | built, tested (`tests/select_null.rs`); DS-36 |
| Input to programs at native rate: a motion over a program's window is a rectangle test however full the canvas (a cache valid until the output flips); the interface's hover once per turn; relative motion to a locked or confined window with no hit test; `ProgramEv::RelativeMotion { delta, unaccel, time_us }` in f64; the nested host's `zwp_relative_pointer_v1` and parent lock (`Host::set_pointer_lock`) | `stage/input.rs` (`hover_motion`, `PointerCache`), `host/seat.rs`, `host/nested.rs`, `host/mod.rs` | built, tested (`tests/program_input_null.rs`); 0.41–0.45 µs of Stage CPU per motion with 1,000 cards or none; the nested parts untried against Niri; DS-39 |
| Program pointers, the Compositor's four findings: `ProgramEv::Leave {}` when the pointer leaves a window (and `PointerCtl::Leave`, the nested host's `wl_pointer.leave`); absolute motion obeys the lock or confinement of the window with the pointer; the parent's pointer confined like the program's (`Host::set_pointer_constraint(o, Option<HostConstraint>)`, replacing `set_pointer_lock`; `zwp_confined_pointer_v1` with `set_region`); an unmapped window lets go of everything (`input_window_unmapped`, one line in render's `unmap_window`); `Stage::set_program_cursor(window, ProgramCursor::{Hidden, Shape, Surface})` while its window has the pointer, `CursorShape::from_css_name`, `Host::set_cursor_shape` (the nested host's cursor through winit, region cursors included) | `stage/input.rs`, `host/mod.rs`, `host/nested.rs`, `host/seat.rs`, `lince_wire::hit` | built, tested (`tests/program_input_null.rs`); a program's own cursor surface shows the arrow until render's cursor path takes it; not yet run against Niri; DS-40 |
| The tutorial's cut-out (`ShellRequest::Highlight`): the output dimmed around what shows of a control — through its node, item and view, cut by its clip, its view and the output — following it every turn, gone while nothing of it shows; four rows of the Stage's own with no content (drawn by the proxy stream, never hit) at the bottom of the tutorial layer. `ShellRequest::HideTooltip` | `shell/screen.rs` (`place_highlight`, `hide_tooltips`), `lince_wire::screen::HIGHLIGHT_DIM` | built, tested (`tests/elements_null.rs`); DS-41 |
| File grants by gesture, the Stage's side (`05u` #40): picker sessions (`ShellRequest::FilePicker`/`FilePicked`/`FilePickerClosed`), the picker on top of everything but the call UI, opaque over its box and taking the keys; `hit_flags::PICK` and `Return` as the confirm gesture, a choice honoured within 1 s once; `Stage::take_file_gestures` for the Program, `file_granted` / `file_refused` → `UiEvent::FileGranted` / `FileRefused`; `Stage::item_at` for drops; `layer::PICKER` (11), `layer::CALL` (12), layers clamped to it | `shell/files.rs`, `lince_wire::files`, `stage/input.rs` (the gate's hooks, the opaque picker) | built, tested (`tests/files_null.rs`); the picker element (Elements), its folder listing and the minting (the Program) and the World API (Content) are theirs; DS-42 |
| Native content dragged into programs: `ShellRequest::DragOut` honoured while the press's implicit grab is held; the press cancelled for Content; DS-14's drag mode with `ProgramEv::CanvasDrag { offer, actions }` first; `UiEvent::DragOutEnded { item, dropped: Option<DropAt> }`; a release off every window names the element under it (`DragRelease::item`, for the Program's read grant) | `stage/input.rs` (`drag_out`, `end_canvas_drag`, `drag_event`), `lince_wire::drag` | built, tested (`tests/elements_null.rs`: onto the canvas, onto a program window, a drag the glue refuses; `tests/shell_null.rs`); Content's real-Stage test is c8ad7f70; the lince-interface test with a real program receiving the drop is render's (programs.rs); DS-43 |
| `05al`, the live rectangle and moving together: a `Ctrl` + right drag past 4 px selects the boxes wholly inside (Content hears `Selection` once, at the end; `Escape`, leaving or losing the keyboard restores); a move of a selected row moves the rest of the selection by the same distance on screen, one batch and one undo group | `stage/input.rs` (`companions`, `move_companions`, `rows_inside`, `cancel_live_rect`), `shell/select.rs` | built, tested (`tests/select_null.rs`); DS-44 |
| Game input, the Compositor's nested check: a window that confines the pointer keeps motion, presses, the wheel and its grab's release with no hit test (a card or a pinned element over it no longer ends the confinement); a constraint activated in the turn of a motion drops (lock) or clamps (confinement) that motion before the glue gets it | `stage/input.rs` (`confined_motion`, `confined_hit`, `constrain_waiting_motion`) | built, tested (`tests/program_input_null.rs`, a test extension activating in its dispatch); the nested rerun is the Compositor's; DS-45 |
| Pinned boxes inside the usable rectangle: clamped after the pin's scale (the row resized, Content hears `Configure`), moved inside, their own size back with room | `shell/screen.rs` (`place_pinned`, `pinned_box`) | built, tested (`tests/elements_null.rs`, unit); Elements' toolbar overflow uses it (7a70dde2); DS-46 |
| An assistive-technology click on an open picker's `PICK` control is a confirm gesture (`Txn::access`, filled by Content's core only) | `shell/files.rs` (`access_clicks`), `lince_wire::Txn` | built, tested (`tests/files_null.rs`); Content's filling is theirs; DS-47 |
| Program windows in `Selection`/`DeleteRequest` (`windows`); `ShellRequest::CloseWindows` → `ProgramEv::Close {}`; an unmapped window leaves the selection | `shell/select.rs`, `stage/input.rs` (`close_windows`) | built, tested (`tests/select_null.rs`); the glue's `close_toplevel` is render's or the Compositor's; DS-48 |
| The marks stream's source: `Workspace::marks_src` (the selection's outlines per workspace, the live rectangle), `marks.dirty` and the damage | `shell/mod.rs` (`MarksSrc`), `shell/select.rs` (`set_selected`, `outlines_changed`, `set_live_rect`), `stage/input.rs` (`damage_world_border`) | built, tested (`tests/select_null.rs` through `ViewProbe::marks`); render's encoder draws it; DS-49 |
| Groups: selected, moved and kept apart in Dynamics as one figure; `GROUP`/`UNGROUP`/`DETACH` with `05al`'s refusals (`UiEvent::CommandRefused`), one saved batch each; `Stage::group_rows` for the Program at load | `shell/select.rs` (`Groups`, `with_groups`), `shell/saved.rs` (`save_groups`), `stage/cards.rs` (`set_body_group`) | built, tested (`tests/select_null.rs`, unit); DS-50 |
| Resizing a selection or a group as one figure (`05al` §6); the companions' `Configure` at most once a frame period and at the release | `stage/input.rs` (`resize_companions`, `resize_item_quietly`, `flush_configures`) | built, tested (`tests/select_null.rs`); DS-51 |
| The tutorial's gate (TU26–TU28): `ShellRequest::Gate`, `hit_flags::NAVIGATE`; presses on what it does not list swallowed whole | `stage/input.rs` (`gate_allows`), `shell/screen.rs` (`set_gate`) | built, tested (`tests/select_null.rs`); DS-52 |
| Touch on the canvas: a control takes a touch as a press, a window its own, anything else on a canvas moves the camera (one finger pans, two pinch about their midpoint); three fingers across the touchpad pan live (`05d` §10's recogniser); the nested host's `wl_touch` | `stage/input.rs` (`canvas_touch`, `swipe_pan`, `TOUCH_CONTROL`), `host/seat.rs`, `host/nested.rs` | built, tested (`tests/shell_null.rs`); the nested touch untried against Niri (no touch screen here); DS-53 |
| `hit_flags::EDIT_BODY`: an element's body in edit mode only (a toolbar grabbed and selected between its controls), skipped like `PASS` outside it | `lince_wire::hit`, `stage/input.rs` (`region_at`) | built, tested (`tests/select_null.rs`); DS-38 |
| Switching a view's workspace (`05m` §2): `Stage::set_view_workspace(view, ws)`; each workspace keeps its camera (`set_workspace_camera`, `workspace_camera`); the visible set and demand recomputed by the next frame, the whole output redrawn; the screen layer follows the canvas; focus, selection, grabs, touch points, popups and a modal's keys on what no view shows let go; presses held back until the switch flips (`HeldKey::ViewWorkspace`); `UiEvent::WorkspaceShown`; the user's order (`set_workspace_order`) and `WORKSPACE_NEXT`, `WORKSPACE_PREVIOUS`, `SELECT_WORKSPACE + k` | `shell/workspaces.rs`, `shell/screen.rs` (`screen_follows_canvas`, `screen_unshown`), `stage/input.rs` (`release_switched`, the hit test), `input/held.rs`, `shell/view.rs` (`reset`, a switch is not motion), `lince_wire` (`WorkspaceShown`, `screen::command`) | built, tested (`tests/workspaces_null.rs`, unit); DS-54 |
| Three fingers slide the canvas to the neighbouring workspace, following them (a strip view shows the neighbour beside the canvas), committing past a quarter of the output or on a fast release, springing back otherwise; four fingers open and close Overview (Content's commands) | `shell/workspaces.rs` (`slide_workspace`, `apply_slide`, `slide_released`, `end_slide`), `stage/input.rs` (`pointer_gesture`, `overview_swipe`) | built, tested (`tests/workspaces_null.rs`, unit); DS-55 |
| A bound command the Stage does not run reaches Content (`OPEN_OVERVIEW`, `OPEN_OPERATION` were dropped); chords with the logo key are the table's whatever has the keyboard, except text editing's | `shell/select.rs` (`bound_key`), `input/bindings.rs` (`desktop_chord`) | built, tested (`tests/workspaces_null.rs`, unit); DS-56 |
| `InAreas` for grid and groups owners: each card in one of the named Areas by its Record, each Area's cards laid out by the owner's arithmetic from the Area's corner, the assignment kept across reflows and moved when its Area goes | `stage/cards.rs` (`pick_area`, `place_cards`, `set_owner_areas`) | built, tested (`tests/cards_null.rs`); DS-57 |
| `Tab` between elements: Content reports the end of an item's order (`Txn::tab_out`), the Stage moves the keyboard to the next element in reading order (only listed ones under the gate; a modal keeps `Tab`), Content lands with `UiEvent::FocusEnter`; Content's side and the `WorkspaceShown` forward under main's one-off | `shell/traverse.rs`, `stage/input.rs` (`apply_txn_input`), `lince_wire` (`TabOut`, `FocusEnter`), content's `content.rs`, `world.rs` | built, tested (`tests/tab_null.rs`); DS-58 |
| Each row's stored title for the summary drawn without Content (`Placements::summary_title`, from Spawn rows and `SetSummary`, dirtying the proxy stream); render's encoder draws it | `shell/placements.rs`, `stage/cards.rs` (`set_row_title`) | built (the shell's part); DS-59 |
| Placement rows given back and used again: a removed element's or a despawned card's row at the next input tick (not a Dynamics body's) | `shell/recycle.rs`, `shell/placements.rs` (`give_back`, `push`), `shell/mod.rs` (`free_row`), `shell/view.rs` (`forget_row`) | built, tested (`tests/cards_null.rs`, unit); DS-60 |
| In edit mode a finger moves an element and resizes it at its edges, through the pointer's gesture | `stage/input.rs` (`touch`, `TouchAt::Pointer`) | built, tested (`tests/select_null.rs`); DS-61 |
| Graph cards among the companions of a move held in Dynamics, released together | `stage/cards.rs` (`held` for many), `stage/input.rs` (`move_companions`, the Move press and release) | built, tested (`tests/graph_null.rs`); DS-62 |
| A switch leaves 3D and enters it on the Stage (`set_view_workspace`, the commands, a slide's commit): a workspace keeps its World and its 3D camera (`set_workspace_spatial`, `workspace_spatial_camera`); a canvas in 3D slides whole, its rectangle moving past the output's edge, the neighbour coming in flat | `shell/workspaces.rs` (`leave_spatial`, `enter_spatial`, `apply_slide`), `shell/mod.rs` (`Workspace::spatial`) | built, tested (`tests/workspaces_null.rs`; `tests/slide_gpu.rs` on lavapipe with GPU-assisted validation and on the GPU under the hang watcher); the Program's side routed; DS-63 |
| A focus slide ends only in a frame that shows it arrive (`Slide::rest`, `Slide::landed`); the null suites wait for conditions, never durations | `input/camera.rs`, `stage/input.rs` (`slide_centre`, `sliding`), the tests, `harness.rs` | built, tested 20 times each under load 9–20; DS-64 |
| A drag of native content over a program shows the program's answer (`canvas_drag_target`: copy grabbing, move, refused not-allowed); a drop on a program ends for Content when the program finishes (`canvas_drag_finished` → `UiEvent::DragOutFinished`, `lince_wire::DropAction`) | `stage/input.rs` (`canvas_drag_over`, `canvas_drop`, `hold_canvas_drop`), `lince_wire::drag`, `StageCtl::CanvasDragTarget`/`CanvasDragFinished` | built, tested (`tests/elements_null.rs`); the Compositor wires the glue, Content handles the move; DS-65 |
| A workspace no view shows gives its proxy, edge and marks streams back 2 s after the last view left (one wake at the mark plus 2 s; encoded again by the frame that shows it) | `shell/workspaces.rs` (`note_unshown`, `release_deadline`, `release_hidden`), `stage/input.rs` (`input_deadline`, `input_tick`) | built, tested (`tests/workspaces_null.rs`: 1,000 cards and 2,000 links, 93 KiB back after 2 s); DS-66 |
| A Dynamics body's row goes back once Dynamics says no snapshot names it (`DynEvent::Removed`): kept until then, scrubbed from the two held snapshots, given back at the next tick | `shell/recycle.rs` (`recycle_after_body`, `bodies_removed`), `shell/remove.rs`, `stage/cards.rs`, hook in `stage/mod.rs` (`on_mail`) | built, tested (`tests/graph_null.rs`); Dynamics sends the event (6ef2ac57, under main's one-off); DS-67 |
| The 3D camera's input: held fly and turn commands (`command::CAMERA_*`, while no text field or program window has the keyboard — an element `Tab` reached lets them through, DS-75 — over a canvas in 3D), a look drag on its background, the wheel and the pinch as steps, taken by the controller at a frame's start (`take_camera_input`); frames while held (`camera_input_active`) | `input/camera3d.rs`, `stage/input.rs` (`Grab::Look`, `GestureAt::PinchSpatial`, the wheel), `shell/select.rs` (`bound_key`), hooks in `stage/mod.rs` (`continuous`, `StageCtl::Camera3d`) | built, tested (`tests/camera3d_null.rs`); the controller is the 3D workstream's, the default keys the Program's; DS-68, DS-75 |
| A resized figure's graph cards held in Dynamics (DS-69); a figure under views turned differently keeps its shape (DS-71); each output's own history of workspaces and `WORKSPACE_BACK` (DS-70); a gesture resize re-encodes the proxy stream | `stage/cards.rs` (`hold_resized`), `stage/input.rs` (`figure_scaling`), `shell/workspaces.rs` (`note_history`, `workspace_history`, `set_workspace_history`), `shell/select.rs` (`selected_resized`) | built, tested (`graph_null`, unit, `workspaces_null`, `cards_null`); DS-69–DS-71 |
| The workspace switch and slide measured on the GPU (an ignored test) | `tests/slide_gpu.rs` (`measure_a_workspace_switch_and_a_slide`) | measured, DS-72 |
| An element pinned to a program window (`ShellRequest::PinToWindow`, `Stage::pin_to_window`): placed against the window as it shows (pan, zoom, turn), inside the output, in the screen layer, at its own size; following it as it moves and resizes, hidden with it, dropped at its unmap with `PopupDismissed`; placed again only after a change that can move it (`pl_flags::ANCHORED` through `damage_row`, cameras, switches, slides, output sizes), before the next screen layer is composed — nothing per frame otherwise | `shell/screen.rs` (`pin_to_window`, `place_window_pins`, `window_on_screen`), hooks in `stage/input.rs` (`slide_centre`, `hold_back_camera`, `input_window_unmapped`), `shell/workspaces.rs`, `shell/recycle.rs`, `stage/mod.rs` (`damage_row`, the request, `StageCounters::window_pin_passes`) | built, tested (`tests/window_pins_null.rs`); Elements' notice on its window (EL-46) is theirs to send; DS-74 |
| Live previews of workspaces in an element's rectangles (`ShellRequest::Preview`, `Stage::set_preview`): an overlay-kind view of the workspace fitted into the rectangle (whole content, 5 % margin; fitted again when its size changes), drawn over the element, following it once a turn, cut by its clip, asking Content for nothing, never hit; taken off while nothing of it shows and its view kept for the next | `shell/previews.rs`, `shell/view.rs` (`View::preview`), skips in `stage/input.rs`, `shell/screen.rs`, `shell/workspaces.rs`, `shell/traverse.rs`; the request in `stage/mod.rs` | built, tested (`tests/previews_null.rs`, `tests/preview_gpu.rs` on lavapipe and the GPU); measured on the GPU at 1080p (DS-76: per preview 3–20 µs of Stage CPU and 0.03–0.22 ms of GPU in a whole redraw, none late twice in a row; a live change redraws only its rectangle); at its element's place in the stacking order — the screen layer split around the element, what is stacked above it drawn above the previews (DS-77); Overview's side is Elements' (its buttons in an element above its list) |
| "Move item to workspace N" (`command::move_to_workspace(k)`): the selection (else the keyboard's element or window) gathered and refused at once where the Stage can tell, queued for the Program (`take_workspace_moves`), which checks `Scene::can_move` and journals `SceneOp::Stack`, then `refuse_command` or `carry_out_workspace_move` | `shell/moves.rs`, `shell/select.rs` (`run_command`), `lince_wire::screen::command` | built, tested (`tests/moves_null.rs`); the Program's side and the bindings (`item.move-to-workspace-N`) are its; DS-78 |
| A virtual clock for tests (`lince_wire::time::test_clock`, feature `test-clock`, dev-dependency only): `now_ns` per thread, kernel timers as far ahead (`timer_ns`) in the frame clock, the null host and the watchdog; the null host flips in the turn its virtual vblank comes (`Host::wants_poll`) | `lince_wire::time`, `host/null.rs`, `host/mod.rs`, `watchdog.rs`, `stage/mod.rs` (`set_timer`, `host_wants_poll`) | built, unit-tested; not yet exact for the null Stage's frames (render's simulated fence waits real time): DS-79 |
| `set_edit_mode(false)` asks the 3D workstream's C9.6 check first | `shell/screen.rs` | built; DS-80 |
| Overview's drag between previews (`ShellRequest::PreviewDrag`, OV24–OV34): the press's grab taken over (a `Cancel` for Content), the follower pinned 12 px below and right of the pointer inside the dragging element, the live preview under the pointer and the pointer in the element's space reported once a turn when changed (`UiEvent::PreviewDrag`; a list scrolling under a still pointer changes it), `Escape` cancelling only the drag, a release over another workspace's preview queueing DS-78's move under `command::PREVIEW_MOVE`, abandoned by the session, a mode or canvas change, another element taking the keys, or the carried or dragging element going; one `PreviewDragEnded` per request | `shell/preview_drag.rs`, `stage/input.rs` (`Grab::PreviewDrag`, the release, `Escape`, `host_session`, `input_tick`), `shell/screen.rs` (`move_pin`), `lince_wire` (`PreviewAt`, the request and events) | built, tested (`tests/preview_drag_null.rs`); Content's `World::preview_drag` and Overview's side under main's one-off; the Program's refresh after a move is its own; DS-81 |
| F5 effect diagnostics for the editor: `UiEvent::EffectChecked { effect, revision, diagnostics }` (`lince_wire::EffectDiagnostic`, `source_revision`), sent by `Stage::effect_checked` for each effect whose program's check lands, with the Program's `(effect, revision)` given to `show_effect` / `set_effect_source` / `show_effect_on_material` | `shell/effects.rs`; the hook in the 3D workstream's `stage/spatial/effect.rs` under main's one-off | built, tested (`tests/spatial_effect_null.rs`, unit); the Program's wiring queued; DS-83 |
| A test's virtual clock installed as the null Stage thread's first act (`NullStageConfig::clock`): the host's vblank grid anchored to it, so stepped tests are exact under any load | `harness.rs` (shared), `tests/virtual_gpu_null.rs`, `tests/input_null.rs` | built, tested (90 of 90 beside eight burners; was 1 in 60); DS-82 |
| Arrangement on the Stage (C2), first part: per workspace Free or tiled — scrolling columns (widths a third, a half, two thirds, full, a fraction or px; tiles by weight or px), a row, a column, a grid, the Tiled view at half zoom; members fill their slot or show at their natural size cut to it; their own geometry kept aside and given back with the camera when tiling ends; focus scrolls the strip (camera only, on the focus spring), a pan scrolls it sideways; new members after the focused column; a drop reorders columns, an edge drag sizes a column or tile; directional focus and move; each action saved as `SetWorkspace { Arrangement }`; `Stage::set_arrangement` at load and for an undo | `shell/tiling.rs`; hooks in `shell/mod.rs` (`touch`), `stage/input.rs` (`tiling_tick`, `set_focus`, `follow_target`, `user_camera`, the release), `shell/saved.rs` (`change_ops`), `shell/undo.rs`, `stage/mod.rs` (`set_hidden`, one line); `lince_wire::screen::command::LAYOUT_*` … `TILED_VIEW` | built, tested (`tests/tiling_null.rs`, unit); the Program's load call and bindings are its; DS-85 |
| Per-item states as placement flags (C2 b): floating (out of the strip, its own geometry above the tiles), minimised (hidden, out of the strip), maximised (fills the work rectangle; in scrolling columns its column full width), fullscreen (fills the output, its slot kept), windowed fullscreen (the flag, for the glue); toggled by commands and saved as `SetPlacement { Flags }` for rows whose whole flags the Program gave (`set_item_flags`, `set_window_flags`); replayed flags apply alike | `shell/tiling.rs` (`apply_scene_flags`, `flag_fill`, `flag_unfill`, `item_state_command`), `shell/undo.rs`, `shell/recycle.rs`; `lince_wire::screen::command::TOGGLE_*`, `MINIMISE` | built, tested (`tests/tiling_null.rs`); the Program's load call is its; DS-86 |
| Copy and paste (main's round-12 item): who holds the clipboard and the primary selection — native content, a program, nobody — kept on the Stage, the data never; a copy in one native element pasted into another with no pipe (Content asked for its own data, the same `Arc` back); programs through the glue: `ProgramEv::Selection` (announce), `Stage::programs_selection`, `selection_requested` (a worker writes the program's pipe), `ProgramEv::SelectionRead` and `selection_read` (the glue's worker reads it); every paste answered once (`UiEvent::Paste`, empty when nothing fits); 64 MiB, 5 s idle and 60 s in all per pipe, 2 s for Content; `ShellRequest::Paste { item, seq, mimes }`, `SetPrimary`, `PastePrimary` | `shell/clipboard.rs` (`read_within`, `write_within`), `stage/input.rs` (`ProgramEv`, `tell_glue`, the deadline and tick), `lince_wire::txn`; the glue lines in `crates/interface/src/programs.rs` and Content's three lines under main's one-off | built, tested (`tests/clipboard_null.rs`, unit; lince-interface `programs::tests::end_to_end::native_content_and_a_program_paste_from_each_other`, `a_field_and_a_program_copy_and_paste_each_others_text`); Content's side of the primary selection (announce a field's selection, paste on a middle click) is its to add; not bridged to the parent compositor when nested; DS-90 |
| Compact groups, scratch items and the switcher (C2 d): a tile's members share its slot, one shown, the others hidden by the Stage and still members; commands for the next or previous member, joining left or right, leaving, reordering, dissolving; `UiEvent::TileGroup` tells Content each group, and an element that asks (`ShellRequest::TabStrip`) is kept in a band at the top of the group's tile — the tab strip is an ordinary element, not the Stage's drawing. Scratch items (`PlacementFlags::SCRATCH`): parked hidden until `SCRATCH_CALL` brings one to the canvas with the pointer, above everything, and parks it again; the flag saved, a call never. The most-recently-used switcher: the order of use kept at every focus change, a session while the chord's modifiers are held (logo+Tab, logo+Shift+Tab by default), `UiEvent::Switcher` for an element to show the list, `Stage::activate` / `ShellRequest::Activate` showing any placement (un-minimised, called, its workspace shown, its tile's member shown). `MINIMISE` gives the keyboard back to what had it | `shell/tabs.rs`, `shell/scratch.rs`, `shell/switcher.rs`, `shell/tiling.rs`, `shell/screen.rs`, `shell/select.rs`, `input/bindings.rs`, `stage/input.rs`, `stage/mod.rs` (shared: two arms), `crates/wire` (`event.rs`, `txn.rs`, `screen.rs`), `tests/groups_null.rs` | built, tested (4 null-Stage tests, unit tests; the shell's 35 suites pass with it); DS-87, DS-88, DS-89. Additions for the tab strip and switcher list Elements builds on these (28 November): `SwitcherEvent::Opened` carries `output` and is sent again when a session's entries change, `ShellRequest::JoinTile { members, into }`, a strip's row never moved by the pointer and still removable. Not yet: joining by a drop, a scratch owner's cards |
| Sizes asked of programs and layout transactions (C2 g, parts 1 and 2): a program window's box is the size its program committed, and the Stage asks for another — `ProgramEv::Configure { serial, size, states }` to the glue (a tile on every edge, maximised, fullscreen or windowed fullscreen, resizing; active follows the keyboard), answered by `Stage::window_configured(window, serial)` at the program's commit. Nothing is stretched: a program that commits another size keeps it, shown from its slot's top-left corner. An ask equal to the last sends nothing; a pointer resize asks at most once a frame period and once more at its release. A layout that asks programs to resize places every member — native ones too — in one pass when the last program has answered, or 150 ms after it was asked; `Stage::layout_transactions()` counts them (ended by their programs, by the limit). A resize saves the size asked | `shell/sizing.rs`, `shell/tiling.rs` (`place_members`), `shell/saved.rs`, `stage/input.rs`, `tests/sizing_null.rs`; the glue in `crates/interface/src/programs.rs` (main's one-off) | built, tested (4 null-Stage tests with a test glue, unit tests; the shell's 36 suites pass); DS-91. The glue's end-to-end test (`a_tiled_program_is_configured_to_its_slot_and_shown_there`) passes (`5992ecac`). Not yet: a clip for a program larger than its slot |
| The latch hold (C2 g, part 3): while a workspace's tiles wait for programs, a tiled window that resized early keeps its old tree, box and buffer — its new tree kept aside, its commits passed by the latch, whichever arrives first — and every member's size, place and picture change in the frame that ends the wait; two commits during a hold show the newest and release the other; a window mapped meanwhile appears with the others; input hits what is shown | `shell/sizing.rs` (`hold_window_tree`, `latch_held`, `release_window_trees`), `shell/tiling.rs`, two hooks and one accessor in render's `stage/windows.rs` (main's one-off), `tests/latch_null.rs` | built; `latch_null` (3) and `sizing_null` pass, 20 of 20 beside burners; **the other suites, clippy and the frame cost not run** (DS-92) |
| Cards anchored to points of their owner (C2 i; the Time Castle's floating cards): `Arrangement::Anchored(AnchoredLayout)` and `ShellRequest::CardAnchors { owner, points }` — Content gives each card's point in a node of the owner and a colour, the Stage its place: on its side of the point (away from the owner's centre, or where the user dropped it), 30 px from it, 18 px clear of the owner's disc, 8 px from the other cards, in key order; placed again only when the points, a card's size, the owner's box or the node change, and with the owner while it is dragged; a card with no point hidden; a node that turns carries its points; strings as the Stage's edges from each point to its card; never saved, never a member | `shell/arrange.rs` (`anchored`), `stage/cards.rs`, `shell/saved.rs`, `stage/input.rs`, `stage/mod.rs` (shared: one arm, three lines), `crates/wire` (`cards.rs`, `txn.rs`), `tests/anchored_null.rs` | built, tested (2 null-Stage tests, unit tests of the rule; the shell's 37 suites pass); DS-93. Not yet: `slide` (cards jump), Content's `World::card_anchors` (with DS-94's commit), Life's side |
| A node the Stage turns at a constant rate (`PropPatch::Spin { slot, xf, pivot, rate, epoch, radius, upright }`): Content describes the turn once; the angle is rate × (now − epoch), computed each time; the Stage writes the node only when a point at the radius would have moved half a device pixel on the largest view that shows the item at Live, at most once per refresh; the next write is one more deadline of the input tick; nothing while no view shows the item, and the angle of now in the frame that shows it again; hit regions and anchored cards follow each write; `upright` turns the node's origin alone, so a label going round with a dial is never drawn turned; a later `SetLocal`, `Spin` or `Remove` replaces it | `shell/spin.rs`, `shell/view.rs` (`View::updates`), `stage/input.rs`, `stage/mod.rs` (shared: the arm, one statement in two arms, one line in `on_mail`), `crates/wire/src/txn.rs`, `tests/spin_null.rs`; Content's `World::spin`, `card_anchors`, `inner_slot` under main's one-off | built, tested (6 tests on the virtual clock, unit tests, one Content test; the shell's 38 suites pass); DS-94; a write measured. Gap: in a 3D view the node is written one frame after its face comes into view. Life adopts it in its next round (below) |
| Undo's Stage side (the Program's P-71): `command::UNDO` / `REDO` (`Ctrl+Z`, `Ctrl+Shift+Z`, `Ctrl+Y` by default; chord letters case-free) end a move or resize in progress — its batch saved — then queue `UndoRequest` (`take_undo_requests`); `Stage::replay(&[SceneOp]) -> Replayed` by persistent id (a pid → row map), saving nothing: position, natural size about the centre, depth, orientation, pin, fill, visibility, layer, group, stacking and workspace, a member card made again; `shown` and `workspaces` for the Program's notice; `remove_unsaved` for an addition undone; Content forwards an unhandled undo chord (its HANDOFF) | `shell/undo.rs`, `shell/saved.rs`, `shell/select.rs` (`run_command`, `Groups::join`), `input/bindings.rs`, `shell/remove.rs`, `stage/cards.rs` (`unmake_member`), `lince_wire::screen::command`; content's `content.rs` (`forward_undo`) | built, tested (`tests/undo_null.rs`, unit, content `protocol`); the Program replays through it (its `undo.rs`); DS-84 |

**Content's one-off edit (round 4, routed by `main` while no shell agent runs):** `AreaDef` gained `immunity: Immunity` (`None` by
default; `AreaDef` now implements `Default`, and literals say `..Default::default()`), and
`Stage::inner_area` copies it into the `AreaSpec` it makes for a Content-declared Area, beside
`attract`. A placed composition declares one Area over its whole box with `Isolation`, attraction
off and no rules. Content's C-86 has the reasoning.

**The Program's one-off edit (round 4, granted by `main` while no shell agent runs):**
`Stage::view_camera(view) -> Option<(centre, zoom)>`, read-only, beside `set_camera` in
`stage/mod.rs`. The Program's Stage extension uses it to place what the user adds at runtime (a
store item, a custom Castle's items) at the view's centre (lince-interface P-36).

**Made by the Program under main's one-off (round 11, 27 November; shell paused):** elements
revealed by one trigger keep each other shown. In `shell/screen.rs`, `reveal_hover` counts a row as
pointed at also when the hit is another element its trigger reveals, and `update_reveals` does the
same for the keyboard on a sibling (`reveal_trigger_of`: one lookup a call). The Program's
notification bell is revealed by the corner mark beside the toolbar (lince-interface P-69): before
this, the pointer on the toolbar let the bell hide after its delay, and the pointer on the bell let
the toolbar hide. Test: `elements_null::elements_revealed_by_one_trigger_keep_each_other_shown` (the
pointer on either keeps both past the delay, the keyboard on one keeps the other, and leaving them
hides both together after the delay).

**Made by the Media workstream (round 1, 27–28 November; main's rulings):** the contract between
a media thread and the Stage is `crates/wire/src/media.rs` (Media's file: `MediaClock`, `stream()`
with its `StreamWriter` and `StreamSource`, `FrameMemory`, `Layout`), declared by one line in
`lib.rs`, and `ShellRequest::Stream { slot, source }` after `DropImage` in `txn.rs`: image slot
`slot` shows the stream's frames; `DropImage` ends it. In the shared `stage/mod.rs`: `pub mod
media;`, the arm `ShellRequest::Stream { slot, source } => self.attach_stream(slot, source)` beside
the `Image` arms, and `StageStatus::stream_bytes`. Nothing in `shell/**`, `input/**`, `host/**` or
`stage/input.rs`. The rest is in "Media streams" at the end of this file.

### Building and testing

Inside the development shell, with the shared guard (`07` §3–4):

```
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-shell CARGO_BUILD_JOBS=2 \
  /home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools/cargo-guarded.sh shell \
  test --no-fail-fast -p lince-stage -p lince-wire --lib --test input_null --test shell_null \
  --test elements_null --test host_null --test cards_null --test graph_null --test overlay_null \
  --test keyboard_null --test surfaces_null --test images_null --test null_host --test latency_null \
  --test frames_null --test select_null --test program_input_null --test files_null \
  --test workspaces_null --test tab_null --test camera3d_null --test window_pins_null --test previews_null --test moves_null \
  --test spatial_camera_null --test spatial_pick_null --test hidden_poses_null --test held_null \
  --test cursor_null --test preview_drag_null --test virtual_gpu_null --test undo_null --test tiling_null
```

and `clippy -p lince-stage -p lince-wire --all-targets` the same way. The `*_null` tests run the
real Stage loop on the null host (no GPU, D-60); the `*_gpu` tests are render's. They run under
load (agents, the owner's desktop): wait on a condition with the `PATIENCE` ceiling, and check that
something did not happen only after an ordering barrier (a probe round trip, the applied
transaction counter), never in a fixed window (DS-37). `settle` is no barrier for what was just
sent; a turn handles control messages before transactions; a press reads what flipped (wait for
the map's turn in `flipped_turn`, or stop the output presenting while the input comes); gestures
whose speed matters go as `HostEvent::Pointer` with device times (DS-64). To prove a suite holds
under load, `target/next-shell/measure/flaky-1126/scripts/load-runs.sh <runs> <burners> <out>
name=<binary>[:filter]…` runs copied test binaries through the run guard beside burners in their
own idle-priority scopes (inside `nix develop`; burners pause while a measuring lock exists).
`slide_gpu` (shell's GPU test): lavapipe first (`crates/stage/scripts/lavapipe.sh test`), then the
GPU under `tools/hang-watch.sh`. The latency measurement is an ignored test, run under the
measuring lock (07 §4): `test -p lince-stage --test latency_null -- --ignored --nocapture`.

### The port's round (28 November, chunk 5a's shell lines; code and `cargo check` only, nothing run)

Built, with decisions DS-110 to DS-117 (numbered from 110: the numbers right after DS-94 are the
Compositor's one-off's):
- **Pointer chords** (DS-110): `command::POINTER_MOVE`/`POINTER_RESIZE` bound to
  `pointer_key(button)` chords through `set_binding`; `Escape` cancels a move or resize; another
  button during one is swallowed. Program: `pointer.move`, `pointer.resize` are bound from the
  table (`commands::stage_bindings`); the palette says "Hold its modifier and drag…".
- **Size steps** (DS-111, `shell/tiling/steps.rs`): `item.shrink-width`, `item.grow-width`,
  `item.shrink-height`, `item.grow-height`, `row.cycle-height`; `Stage::set_resize_step`.
- **Pin and stacking** (DS-112, `shell/screen/stacking.rs`): new table rows `item.pin-toggle`,
  `item.bring-to-front`, `item.bring-forward`, `item.send-backward`, `item.send-to-back` (154
  commands). The edit panel's buttons for them (EM28) are Elements' to add:
  `w.stage_command(command::PIN_TOGGLE)` and the four others.
- **Focus** (DS-113, `shell/focus.rs`, `lince_wire::input`): `focus.toggle`, focus memory at a
  workspace switch, `FocusPolicy` (`set_focus_policy`), `Host::warp_pointer`,
  `set_keyboard_settings`. Program: `crates/interface/src/input_settings.rs` reads `focus`,
  `resize_step`, `overview.hover_delay_ms`, `keyboard` and `absolute` from `interface.lingua`'s
  document at start and applies them (three hunks in `window.rs`). No component edits these fields
  yet (the configuration component is codex's chunk): they are written by hand. The toolbar has no
  Focus / Unfocus control yet: Elements adds it with `w.stage_command(command::FOCUS_TOGGLE)`.
- **Monitors** (DS-114, `shell/monitors.rs`): the sixteen `*.monitor-*` commands;
  `Host::output_origin`.
- **Compact groups from the selection** (DS-115): `item.group-create`, `item.group-add`.
- **Overview's drag hover** (DS-116): `set_preview_hover_delay`.
- **Touch and tablets** (DS-117): `Stage::set_absolute_preferences`,
  `Host::set_absolute_preferences`; `crates/host-drm`: `input/mod.rs` (`AbsoluteMap`,
  `device_identity`, `device_key`, `tool_pointer_button`), `input/libinput.rs` (the device's key on
  touch and tablet events), `host/mod.rs` (`map_absolute`, `warp_pointer`, `output_origin`).
  **Only the owner can check this, in a real Park session with a touch screen or a tablet:** nothing here was
  run, and the nested host has no such devices. A device's identity is its libinput name with
  `vvvv:pppp`; nothing lists the identities to the user yet.

Not built: `AnchoredLayout::slide` (see DECISIONS, after DS-117). Tests are written beside the
code (unit tests in each new file, `gesture.rs`, `host-drm/src/input/mod.rs`, `interface`'s
`commands.rs` and `input_settings.rs`) and have never run; the null suites in `tests/` were not
extended and may assert the old behaviour in two places: keyboard focus after a workspace switch
(now the workspace's last, DS-113) and a second button pressed during a move (now swallowed).

### The port's second round (28 November, six lines of the port; code only, never compiled or run)

Decisions DS-120 to DS-123. Every file below was written against the code read, with no `cargo`
run at all; the unit tests beside the code have never run.

| Line of the list | State | Where |
| --- | --- | --- |
| `customization/layout.rs` (tiling gap) | built, ticked | `Stage::set_tiling_gap` (`shell/tiling/steps.rs`, DS-120); the Program: `crates/interface/src/theme.rs` (`stage_gap`), `StageSide::take_tiling_gap` |
| gesture sensitivity and threshold; Overview's edge scroll speed | built (their files were ticked) | `GestureSettings`, `Stage::set_gesture_settings` (`shell/workspaces.rs`, DS-121), read with the input settings (`crates/interface/src/input_settings.rs`); `lince_workspace::overview::set_edge_speed` |
| `assertion_castle/input.rs` (row drag) | built, ticked | Content's held press (`crates/content/src/held.rs`, `World::on_held`); `crates/boards/src/assertions/drag.rs` |
| `time_castle/motion.rs` | cards slide: built. Bands falling in, out, blending: **not built**, unticked | `shell/slides.rs` (DS-122), `stage/cards.rs` (`place_anchored`) |
| `layout/engine.rs` (a Sand as a container) | built but for overflow (Clip, Scroll): unticked | `lince_wire::container`, `shell/containers.rs` (DS-123), `crates/interface/src/containers.rs`, `crates/workspace/src/layout_container.rs` |
| `area_effects.rs` (bodies for every item in a drawn Area's reach) | **not built**: the design is below | — |

**What to check first when this compiles and runs** (nothing here was seen):
- A slide's cadence: `row_slides_due` writes at `now` when the input tick's deadline fires. If
  cards judder against the frame, evaluate the springs at the output's next present time instead
  (one line: the time passed to `Spring::at`).
- `layout_solve` resizes a member with `resize_item`, which sends the element a `Configure`; an
  element that reports a natural size in answer comes back through `card_natural_size` →
  `layout_natural`, which solves again. It settles when the size stops changing; an element
  whose natural size depends on its width in a way that never settles would loop a solve per
  transaction (not seen; guard with a "solved this turn" flag if it shows).
- A member dropped by the user: `owner_moved` is reached only through `is_owner`, which now
  includes layout members; check the three call sites in `stage/input.rs` take that path for a
  plain element.
- The held press: Content gets `Motion` for every pointer event while a press is held on a
  control (it always did); the row drag writes a signal only when the row under the pointer
  changes.

**Left, with its design**
1. **The Time Castle's bands falling in and out (TC37).** The bands are strokes of one node drawn
   by Content. Each band needs a node of its own (`crates/life/src/castle/mod.rs`, the two
   `face::band` loops) and a node ease on the Stage: a `PropPatch::Ease { slot, from, to,
   opacity, omega, epoch }` beside `Spin`, kept in a list like `shell/spin.rs` and stepped by the
   same look as a slide (`row_slides_due` is the model: closed-form spring, a deadline of
   `input_deadline`, nothing at rest). Content keeps a leaving band's node for 700 ms. No GPU
   code.
2. **Overflow of a container (Clip, Scroll).** *Built later that night (DS-134; "The port's CJK
   face and container overflow" at the end of this file): Scroll as written here; Clip as one
   record per member in the member's own space, behind the gate.* `Placements::clip` is a `ClipGpu` slot in each
   root record and nothing sets it. Clip: one `ClipGpu` per container (its box, in world units,
   `node` 0), written when the container moves or is resized, its slot in every member's root.
   Whether the root-level clip draws correctly is render's to validate first (lavapipe), since no
   frame has used it. Scroll: an offset per container added to the members' corners in
   `layout_solve` and `layout_ride`, clamped to the content extent the solver already returns,
   moved by the wheel over the container in `pointer_axis` when nothing inside takes it.
3. **Bodies for every canvas item in a drawn Area's reach (`area_effects.rs`).** Today only a
   graph owner's cards are bodies (`spawn_bodies`). The design, all in `stage/cards.rs` and a new
   shell file, no Dynamics change:
   - **Who:** while a workspace holds at least one drawn Area that is on (`set_owner_areas` with
     `AreaDef::drawn`), every native row of that workspace that is shown, not removed, not pinned
     to the screen, not tiled, not a container's member, not an Area element and not a body
     already, and whose box meets the Area's reach (the Area's box grown by the reach radius; all
     rows for `Reach::Unlimited`).
   - **Enrol:** `DynCmd::AddBody` with the row's pose and box, `BodyKind::Dynamic`, no source; the
     row's authority becomes `Physics` and what it was is kept (`enrolled: HashMap<Row,
     Authority>`). Enrolment is looked at only when a drawn Area comes, goes, moves or changes
     (`set_owner_areas`, `owner_moved`), when an element is added to the workspace, and when the
     user drops one (`owner_moved`'s path): nothing per frame, and a body at rest sleeps in
     Dynamics, so rest costs nothing.
   - **The pointer:** `hold_body`, `release_body`, `body_resized` and the removal's
     `recycle_after_body` already do the right thing for a body; they are gated by
     `is_graph_body`, which must also say yes for an enrolled row (one line, but every caller of
     it must be read: groups, `set_body_group`, `remove_tree`).
   - **Leaving:** when the last drawn Area of the workspace goes, or it is switched off:
     `DynCmd::RemoveBody` for every enrolled row, authority back to what it was. A snapshot
     published before `DynEvent::Removed` may still move the row once; it stays where physics
     left it.
   - **Saving:** a saved element moved by an Area has a stale saved pose. When the workspace's
     `DynState` goes from `Awake` to `Settled`, save `SetPlacement` poses for the enrolled rows
     that moved, as one batch that is no undo step (the Program's `Adder::record` lane, or the
     Stage's own `saved.push` with group 0).
   - **Which Records:** forces act only on bodies whose Record the Area's filter allows (R44); a
     body with no Record is sorted, scaled and shielded but never pulled. The Stage knows a
     card's Record (`SpawnRow`) and no other element's: Content has to name an element's Record
     (`ShellRequest`, one field) for a placed Record view to be pulled. Until then "Move every
     Record" moves cards only, and every item is sorted and scaled.
   - **Why it was not written here:** it changes who answers `is_graph_body` and what
     `Authority` an authored element has, for every element of a workspace, and none of it can be
     compiled or run under the port's order; a mistake would break the relation view and the
     Kanban for whoever draws an Area.

**For whoever commits hunks through a private index (`07` §5):** do not apply zero-context hunks
with `git apply --cached --unidiff-zero`. It places a pure insertion by its *new-file* line
number, so with another workstream's earlier hunk of the same file left out, the lines land that
many lines off in the committed blob while the working tree stays right (three of this round's
commits did; `032f54a6` moved the lines back). Build the blob instead: HEAD's lines with the
chosen hunks' new lines in place of their old ones, `git hash-object -w`, `git update-index
--cacheinfo` into the private index.

### The port's third round (28 November night; `area_effects.rs` and `time_castle/motion.rs`; code only, never compiled or run)

Decisions DS-130 and DS-131 (DS-124 to DS-126 are other workstreams'). Points 1 and 3 of "Left,
with its design" above are built; point 2 (a container's overflow) is as it was. Both files are ported.

| What | Where |
| --- | --- |
| A drawn Area that is on makes every saved canvas item in its reach a body, and only while it is on (DS-130) | `shell/area_bodies.rs` (who, when, leaving, saving, the Record); `stage/cards.rs` (`drawn_reaches`, `body_enrolled`, `body_dismissed`, `body_placed`, `body_record`, `is_graph_card`); the marks in `set_owner_areas`, `owner_moved`, `cards_forget`; `area_bodies_due` at the end of `on_mail`; `area_bodies_removed` in `bodies_removed` |
| An element names its Record for an Area's forces | `ShellRequest::ItemRecord`, `World::item_record`, `Stage::set_item_record`; the Program: `crates/interface/src/records.rs` (`declare`) |
| A node eases to its place (DS-131) | `PropPatch::Ease`, `shell/ease.rs` (`set_ease`, `eases_due`), `World::ease` and `Ease` (`crates/content/src/world.rs`, `encode.rs` `owner_props`) |
| The Time Castle's bands fall in, fall out and blend (TC37) | `crates/life/src/castle/bands.rs`, the two band loops of `castle/mod.rs` |

**What to check first when this compiles and runs** (nothing here was seen):
- **Drawing an Area over items that overlap pushes them apart** (bodies collide, as the
  product's do; members of one group do not). If that is not wanted for an Area that only
  sorts or scales, the place to say so is `area_bodies_review` (enrol only for an Area with a
  force) or a body flag in Dynamics.
- **An element at rest in an Area must cost nothing**: `area_bodies_due` returns at its first
  branch when no workspace is marked and no element is a body; with bodies it reads one
  `DynState` per workspace that holds a drawn Area. Check `Stage::area_bodies()` stays put
  while nothing changes.
- **Leaving:** switch an Area off while its items are moving. Each must stop where it is, be
  `Authored` again and have scale 1 once `DynEvent::Removed` came (`area_bodies_removed`); if an
  item keeps the Area's scale, a snapshot named it after that event.
- **Saving:** let an Area sort items, wait for rest, restart: the items must come back where
  the Area left them (`save_unattended`, undo group 0), and undo must not step through it.
- **The pointer:** drag an item that is a body (it is held, pushes its neighbours, keeps the
  drag's speed when let go inside the reach); drop one outside every reach (it stops being a
  body at the drop and stays); undo a move of a body.
- **The relation view and the Kanban with no drawn Area** must behave exactly as before: the
  only code they now pass is `is_graph_body` (one more map lookup that finds nothing) and the
  one-branch hooks.
- **A band's fall:** the fade relies on an inner node's opacity fading what the node draws
  (`SetOpacity`'s path, never used for strokes before). If bands pop instead of fading, that is
  where to look. A band that falls in from 72 px outside a small clock shows outside the
  item's box on the way: check it is not cut (`reach` only grows the damage).
- **Life's tests** (`crates/life/tests/castle.rs`, `examples/measure.rs`) count strokes
  and chunks of the dial and seam nodes; the bands are in nodes of their own now, so their
  figures move.

**Left**
1. An element is not a body while the pointer drags it into an Area, so its entry is not
   reported as a crossing (Record changes on entry fire for cards and for elements that are
   bodies already). Enrolling at the pickup, when its workspace has a drawn Area on, is the
   change: `hold_body`'s callers in `stage/input.rs`.
2. An Area element moved to another workspace keeps its Area in the old workspace's world
   (`set_owner_areas` names the world once).
3. A band that returns while it falls out falls in again from outside, and a change of lane
   and time at once blends the time only.
4. Tiles sliding to their slots (DS-122's note) and a container's overflow (DS-123).

**One commit of this round carries two lines that are not its own:** `230891d0` took
`crates/stage/src/stage/input.rs` whole while render's hunk for workspace holes (`is_hole()`,
DR-110) was uncommitted in it. Nothing was lost; the hunk sits under that commit's message.

### Next steps, in order

**Where shell stopped (28 November, the owner's wrap-up: no more tests or measurements).**
Committed this round: copy and paste (DS-90), compact groups, scratch items and the switcher
(DS-87–89, with the additions Elements asked for), sizes asked of programs and layout transactions
(DS-91), anchored cards (DS-93), `PropPatch::Spin` with `upright` (DS-94), and the latch hold
(DS-92). **Untested or unmeasured:** with the latch hold in the tree only `latch_null` and
`sizing_null` were run (they pass); the other suites, clippy on the final `latch_null.rs`,
lince-interface with the hold, and the hold's frame cost were not. No GPU-nested measurement of
tiling was taken (tiling switch, column scroll, many-window resize, the comparison with Niri):
dropped by the owner. `AnchoredLayout::slide` is not honoured; a spun node in a 3D view is written
one frame late; the clipboard is not bridged to the parent compositor when nested.
**Parked, in this order, not started in the tree:** (h) Overview's slots beside an item (OV27) —
written and compile-checked on a private copy, never run: `apply_h.py` and `slots_null.rs` in
the session's `tmp/shell-r12/` if that directory still exists; the design: `SlotSide`,
`PreviewSlot`, an additive `UiEvent::PreviewSlot { item, slot }` sent when the place changes,
`tile_slot_at` (the shown tiled member under the pointer in the preview: top fifth above, bottom
fifth below, else left or right half; only when both workspaces are tiled, the carried one a
tiled member, nothing filling an output), `Strip::put_beside`, a release inside the element's
own workspace rearranging it at once, one over another workspace kept as a pending place that
`reconcile` takes when the Program has carried the move out, dropped on a refusal; Content must
forward the event to the component. Then: tiling in 3D; the strip snapping to a column after a swipe
and tiles sliding to their slots; a 3D strip during a slide; the nested host's touch; a touch
press starting a preview drag; the remaining timed tests on the virtual clock (`step_clock`).

**Round 12 (27 November evening, from 849f60a9), main's queue as it stands:** 0. ~~Copy and paste
between native fields and programs~~ (done, DS-90: main's first item; the glue in
`crates/interface/src/programs.rs` under its one-off). Then, in main's order: ~~C2 (d) compact groups as
tabs, scratch items, the switcher~~ (done, DS-87–DS-89); ~~C2 (g) parts 1 and 2, a program asked for
its tile's size once with its states and a layout shown when its programs have answered or after
150 ms~~ (done, DS-91; glue lines in `programs.rs` under main's one-off); ~~C2 (i) anchored cards for
Life's Time Castle~~ (done, DS-93: `Arrangement::Anchored`, `ShellRequest::CardAnchors`; the World
call in `crates/content` comes with `Spin`'s commit, under main's one-off); C2 (g) part
3, the latch hold (two hooks in render's `stage/windows.rs`, approved by main, with three more test
cases and a cost measurement); ~~`PropPatch::Spin`, a node the Stage turns
at a constant rate~~ (done, DS-94, with Content's calls for it and for the anchored cards under
main's one-off; Life adopts both in its next round — see "For Life's next round" below); C2 (h) Overview's slots beside
an item. After them: tiling in 3D, the strip snapping after a swipe, tiles sliding, the GPU
measurements against Niri nested. What is written and not yet landed is in the session's
`tmp/shell-r12/` as scripts (`apply_g.py`, `apply_g_glue.py`, `apply_g3.py`, `apply_i.py`) with
their test files; a later agent without that directory rebuilds them from the decisions.

**Round 11 (27 November, from 16915213), main's queue:** 1. ~~Undo's Stage side~~ (done, DS-84;
the types agreed with the Program, which replays through `Stage::replay` and asks the journal on
the Stage's lane). 2. C2, arrangement on the Stage: first part done (DS-85: scrolling columns and
Free, row, column, grid, the Tiled view, directional focus and move, gestures, saving and loading);
(b) per-item states done (DS-86: floating, maximised, fullscreen, windowed fullscreen's flag,
minimised, saved as placement flags; the Program passes each placement's whole flags at load with
`set_item_flags` / `set_window_flags`); next, in order: (d) compact groups as tabs (a tab
strip above the tile; the other members hidden), scratch items, the most-recently-used switcher;
(g) resize transactions for several windows (each shown at its last committed size until its new
buffer or 150 ms; the window side is render's and the Compositor's); (h) Overview's slots beside an
item (OV27: `PreviewAt` gains the item); (i) elements anchored to points inside another element
(the Time Castle's cards, TC39–46); tiled in 3D (the strip on a wall, `02c` §6.2 B); the strip
snapping to a column after a swipe; tiles sliding to new slots (only the camera springs today);
measured on the null Stage (DS-85: a 300-element switch about 0.2–0.3 ms of Stage time, a column
scroll 29–38 µs a frame with no late frame, nothing at rest); left: the same on the GPU nested
under the hang watcher, and a column scroll against Niri nested. 3. Then: a 3D strip during a slide
(agree render's compose lines), the nested host's touch, a touch press starting a preview drag, the
other timed tests on `step_clock`.

**Round 10 (27 November, from 536f6d42), main's queue:** 1. ~~Overview's drag between previews~~
(done, DS-81, with Content's `World::preview_drag` and Overview's side under main's one-off; the
Program refreshes Overview's items after a move, told by main). 1b. ~~The Compositor's report:
C-114 never started through the real Stage~~ (done, 7c3eb1b5: the glue's end-to-end test had made
no `wl_data_device` for its program, so the drag could not enter it; the Stage, Content, the glue
and the Compositor were right; the test passes and is no longer ignored). 2. ~~A wire event for F5
effect diagnostics~~ (done, DS-83, with the 3D workstream's report keys and Content's editor marks
under main's one-off; the Program's wiring queued by main, its HANDOFF has the shape). 3. ~~Render's
virtual-clock stepped test, 1 in 30 in parallel~~ (fixed, DS-82). **Left for the next shell agent,
in order:** 4. `planes_null`'s 2 s waits on the virtual clock: its `PlaneHost` wraps the null host,
so once the test passes `NullStageConfig`'s way of installing the clock first (DS-82: it builds its
own Stage thread, so install the clock there before `NullHost::new`) its waits can step with
`StageCtl::StepClock` as `virtual_gpu_null` does. 5. A 3D strip during a slide (a compose hook: send
main the exact lines, render is paused; DS-63's reading weighs two heavy frames per switch against
it); the nested host's touch against Niri if touch can be simulated without grabbing devices.

**Round 9 (26 November evening, from c2caf5de), main's queue:** 1. ~~`PinToWindow`~~ (done,
DS-74; Elements makes the not-responding notice on its window with it). 1b. ~~The `CAMERA_*` keys
taken while the keyboard focus is not a text-editing control~~ (done, DS-75: after `Tab` docks the
camera at a card in 3D, `W` flies; a focused field keeps its `W`). 2. Overview's views into a
rectangle (the strip's machinery), with the cost per preview at Overview's sizes (done, DS-76, and
its place in the stacking order, DS-77). 3. ~~A virtual clock
for the null Stage~~ (done: the clock and its timers, DS-79; render's simulated fence on the
thread's clock, DR-77, and the Stage stepping the clock between its turns, DR-78, d8e271c8;
`focus_with_follow` stepped exactly under main's one-off). 4.
~~"Move item to workspace N"~~ (done, DS-78; the Program's side on its J-25). 5. A 3D strip
during a slide (a hook in render's compose, agreed with render); the nested host's touch against
Niri if touch can be simulated without grabbing devices. Also done: C9.6 before edit mode ends
(DS-80, the 3D workstream's check).

**What the next shell agent picks up, in order:** (a) ~~the virtual clock made exact~~ (done by
render in round 11: DR-77, DR-78; the 5 of 20 came from probes answered in the middle of a turn
while the test advanced the clock, not from the fence, so a test now steps through the Stage with
`StageHandle::step_clock(ns)`, and `input_null::focus_with_follow` does, under main's one-off);
next, the other timed tests (tooltip and reveal delays, springs, DS-66's 2 s) on `step_clock`. (b) A 3D
strip during a slide (agree the compose hook with render, DS-63's reading). (c) The nested host's
touch against Niri, if a virtual touch device needs no grab. (d) Waiting on others: Elements'
Overview on `ShellRequest::Preview` with its buttons in an element above its list (DS-77's
contract, queued by main); Elements' not-responding notice on `PinToWindow` (DS-74); the
Program's `item.move-to-workspace-N` bindings and its undo replaying `carry_out_workspace_move`
(DS-78); ~~the 3D workstream's follow-up test of DS-80 through `StageCtl::EditMode`~~ (done,
56f4633f).

Round 8 (26 November, from 0b38b256) built DS-63–DS-66: the switch from a 3D view (the commands,
the Program's switch and the three-finger slide leave and enter 3D on the Stage), the null suites
deterministic under load (and the focus slide that could stop short of its target), the Compositor's
drag feedback and finish, and a hidden workspace's streams released after 2 s. What follows is
what was left after it, in order (main's round-8 queue first).

1. ~~A Dynamics body's row given back~~ (the Stage's side done, DS-67): Dynamics sends
   `DynEvent::Removed` (routed through main); until it does, body rows are kept as before.
2. ~~Measure a workspace switch and a slide~~ (done, DS-72: the switch frame 0.55 ms CPU and 1.0 ms
   GPU, none late of 60 with streams kept; slides 99.86 % on time, never two late in a row); the
   process's memory around a switch is the Program's (a switch phase in `lince-interface window`, asked
   by main).
3. ~~Camera input hooks for the 3D workstream~~ (done, DS-68): the next 3D agent writes the
   controller on `take_camera_input`; the Program binds the default keys.
4. ~~Graph companions~~ held during a move (DS-62) and a resize (DS-69); ~~resizing many under
   rotated views~~ (DS-71).
5. ~~Each output's own history of workspaces~~ (DS-70). Left from DS-54/55: **moving an element to
   another workspace** ("Move item to workspace N") needs a saved operation for a placement's
   workspace — the scene has no `PlacementValue::Workspace` (the Program's `crates/scene`): ask
   main for it, then a Stage command saved through it; the strip's machinery (a canvas view of a
   rectangle of an output, put on and taken off) is what Overview's previews need (Elements asks
   for "Stage views into a rectangle").
6. Touch: edit-mode moves done (DS-61); left: the nested host's touch tried against Niri with a
   virtual touch device.
7. Later: **a virtual clock for the null Stage**, so tests of timed behaviour (a slide's "on the
   way", springs, the tooltip and reveal delays) are exact instead of waiting on the real clock —
   `now_ns` has 184 callers in the crate, so it is a crate-wide change (DS-64); **a spatial strip**
   (a 3D neighbour coming in 3D during a slide needs a hook in compose for the slide's offset and
   a layer per strip, DS-63); **a hidden spatial workspace's World released** after a while (the 3D
   workstream's, DS-66).

**Waiting on other workstreams** (routed by main): from DS-54/55 — Content forwarding
`UiEvent::WorkspaceShown` to its components as a shell event, Elements' Overview handling
`CLOSE_OVERVIEW`, the Program calling `set_view_workspace` / `set_workspace_order` /
`set_workspace_camera` for its panel's `SwitchWorkspace` and `OpenWorkspace` (and mapping
`workspace.next`, `.previous`, `.select-N` to the new commands), and render's sampling of a hidden
workspace's poses (DS-54's gap). Earlier: render's press scenario in its proof (agreed;
after its text work), so the latency split has a press class on the GPU hosts; render's marks
encoder (DS-49); Content's `Txn::access` filling (DS-47), `Handlers::navigates` and a World API for
the gate (DS-52); Elements' gate per TU28; the Program's `group_rows` at load (DS-50); the
Compositor's nested rerun of `lock-check.sh` (with and without `--confine`) to confirm DS-45 on
Niri, and `pointer_motion` sending nothing to a surface whose lock is active (DS-45's cases outside
the Stage). Done by others in round 6: `ProgramEv::Close` → `close_toplevel` (render, d804fd36);
windows in the selection, the edit panel and the delete dialog (Content and Elements, 0236d481,
34eaa25d); the group buttons and `CommandRefused` (04b00fe1).

### For Life's next round: the Time Castle on the turn and the anchored cards

Life's round 2 had ended when DS-93 and DS-94 landed (main's routing: nothing was sent to it).
What it needs:

- **The dial as a node the Stage turns.** Build the dial as an owner node — `let dial =
  w.owner_node(face, NodeKind::Box, …)`: its own chunk and inner node — and encode it once, as it
  stands at an instant `epoch`. Then `w.spin(dial, Some(Spin { pivot: [r, r], rate, epoch, radius:
  r, upright: false }))` (`lince_content::world::Spin`): `pivot` is the point that stays put, in
  the dial's own box; `rate` in radians per second, positive clockwise on the screen (a dial that
  turns once per aperture of `a` seconds: `±TAU / a`); `epoch` on `lince_wire::time::now_ns`'s
  clock — the past is fine, the Stage starts at the angle of now; `radius` how far the dial's
  content reaches from the pivot. Call `spin` again when the aperture changes or the dial is
  encoded again for another instant (one `PropPatch::Spin`); `w.spin(dial, None)` puts the node
  back at rest. While it turns Content sends nothing and encodes nothing for the dial: the
  countdown texts stay Content's. Hit regions inside the dial turn with it, and a press reports
  its point in the dial's own (unturned) space.
- **The labels that go round and stay upright.** Each label is an owner node *beside* the dial (a
  child of the face, not of the dial), laid out where it stands at the epoch, with `Spin { pivot:
  the dial's centre in the label's own box (the centre minus the label's top-left: usually outside
  the box), rate and epoch: the dial's, radius: the dial's, upright: true }`. Its origin goes
  round, its axes never turn: exactly upright, on the exact text path, written in the dial's
  turn. No counter-turns inside the dial (DS-94 says why).
- **The cards beside the dial's entries.** `w.arrange(owner, Arrangement::Anchored(AnchoredLayout
  { node: w.inner_slot(dial), centre: [r, r], radius: r, string: Some(style),
  ..AnchoredLayout::default() }))` (18 px clear of the face, 30 px from the point, 8 px apart),
  the cards spawned as rows of the owner as before, then `w.card_anchors(owner, points)` — each
  `CardPoint { key, at, colour }` with the row's key, its point in the dial's own space and its
  string's colour — whenever entries come, go or move on the dial. Not for the dial's turning: the
  node carries its points and the Stage places the cards at each write. A card with no point is
  hidden. The cards are never saved and never members; one the user drops keeps the side of its
  point it was dropped on. `slide` is not honoured yet (cards jump).
- **To measure** (main's ask): the Time Castle's fixed-cursor tick before and after — it was
  147 µs about every 1.7 s; the aim is the countdowns alone. The Stage's own side of a write is in
  DS-94.

### Known issues

- (Fixed in round 10.) `elements_null::a_hover_region_tells_content_when_the_pointer_enters_and_leaves_and_nothing_between`
  (Content's, round 9) failed about 1 run in 2 alone: it sent two motions that cross a `HOVER`
  region back to back, and the interface's hover test runs once a turn at the newest point (DS-39),
  so when both landed in one turn nothing was crossed. It now waits for each crossing before the
  next motion (12 of 12).
- (Fixed in round 9.) `keyboard_null` clicked its window before a frame showing it had flipped (2
  runs of 6 failed at load 2.5–4: the click hit the background and the keys went nowhere); its
  `start` now waits for a frame composed after the map (20 of 20 under ten burners, load 9–12.5).
- (Fixed by render.) `null_host::content_and_the_stage_run_together_without_a_gpu` expected
  Content's first arena block to be a whole block; render's 0e005aef made it 2 MiB, and render's
  next commit moved the expectation to `CONTENT_FIRST_BLOCK_PRIMS`.
- An unmapped window's row is not given back (DS-60); a Dynamics body's goes back once Dynamics
  sends `DynEvent::Removed` (DS-67; until then a long session of graph churn still grows the
  table).
- (Fixed by render under main's one-off, 0f752400.) `cards_null::a_despawned_cards_row_is_given_back_and_the_next_card_takes_it`
  failed 2 runs of 8: it asked `ItemBox` once right after the Despawn's transaction, but the row
  goes back at the next turn's input tick (DS-60); it now asks until that tick has run.
- `tests/images_null.rs` (render's) timed out once under load while the suite ran.
- The Program's smoke run of 24 November 22:12 (`target/next-runs/g-smoke/cards.json`) had
  compose units of 0.6–1.9 s whose frames used at most 18 ms of Stage CPU, with Content and
  Dynamics stalling in turn and the backend's SQLite taking 1–4 s per trivial statement: the
  machine was under IO pressure, and it swaps (35 M pages swapped in since boot). The suspicion
  is reclaimed memory faulted back in; not yet proven, DS-30's fields will tell.

**Made in shell's files under main's one-offs (the 3D workstream, 26 November):** in
`stage/input.rs`, `follow_row` gives a spatial view's camera to the 3D controller's dock
(`follow_row_3d`, DW-18) instead of a flat slide (2e992506); `hit_with` sends a spatial view to the
3D pick (`spatial_hit`, DW-19), and `hit_content` is the per-content dispatch extracted verbatim
from `hit_in_view` (a pure extraction for flat views, the level passed in; shell's eight null
suites the same before and after).

### The camera bug (29 November)

The owner: "some elements disappear when I move my camera and appear when I move it back".

**Cause.** A view classifies its rows (visible set, levels, demand) only when the camera leaves
the fat bounds (the view grown by a quarter on each side), the zoom moves by more than 3 % or a
placement changes. At a classification a row that wants Live but lies outside the core (the view
grown by an eighth) is asked for at its summary only, "promoted when it settles in view" — but
nothing looked at it again while the camera moved inside the fat bounds: the core moved with the
camera, the decision did not. Every pan left a strip up to an eighth of the view wide at its
leading edge drawn as summaries (or proxies, for elements whose content Content had released
after they left the view), and the strip stayed so at rest until a move far enough the other way,
or a zoom, classified the view again — then they appeared. Visibility itself was right: the
reproduction's checks of the visible set and the draw list pass on the unfixed code, in motion and
at rest; only the Live check failed (a 180 px pan right left the column at the right edge at
Summary).

**Fix** (`shell/view.rs`, one branch in `stage/compose.rs`). The classification keeps the rows it
held for lying outside the core (`View::held`); on a frame without a classification
`View::promote_core` asks for Live those the core around the camera now meets (nearest first,
`moving` set, so Content's promotion dwell still applies). O(rows held), only when the camera moved
since it last looked; nothing while none is held; the visible set, levels and draw list are
untouched. A row gliding under its layout is still promoted by the settle's classification.

**Guard.** `tests/camera_cull_null.rs` (real Stage loop, null host, virtual clock): seventy
elements of seven kinds (cards to 2,600-unit strips) over 8,000 × 6,000 and a dense grid; small and
large pans, zoom in and out past the overview, jumps and diagonals back; after each step, in motion
and at rest, every element the view meets is listed and drawn, none beyond twice the fat margin is
listed, and at rest at a reading zoom every one is asked for at Live. Unit test
`a_pan_inside_the_fat_bounds_promotes_the_rows_the_core_reaches_without_classifying`.

**Cost.** `stage-proof pan --one-output --items 5000 --edges 2000 --zoom 0.5 --seconds 10` (a
reading zoom, so rows are held and promoted), before and after round-robin, three runs each, under
the measuring lock but beside other agents' builds (no quiet 30 s in 5 min):

| Host | Compose p50 ms, before / after | Stage thread CPU per frame ms, before / after | Live demands in the run |
| --- | --- | --- | --- |
| null | 0.0286, 0.0281, 0.0300 / 0.0300, 0.0291, 0.0309 | 0.108, 0.106, 0.117 / 0.106, 0.097, 0.110 | 1,134 / 1,244 |
| null, final code (73f52a4d) | 0.0277, 0.0244, 0.0310 / 0.0278, 0.0307, 0.0300 | 0.098, 0.082, 0.145 / 0.088, 0.107, 0.100 | 1,134 / 1,244 |
| lavapipe, validation | 17.58, 15.12, 13.87 / 17.57, 17.73, 16.26 | 0.562, 0.490, 0.576 / 0.558, 0.584, 0.527 | 1,150–1,171 / 1,229–1,248 |

Within run-to-run noise on both (lavapipe's frame is its own rasterising on a loaded CPU): over
the six null runs each, compose p50 median 28.4 µs before, 30.0 µs after (before's own spread
24–31 µs), Stage thread CPU median 0.107 ms before, 0.104 ms after; the same ten classifications
in each run. Binaries: `/home/user/.claude/jobs/c9fcd6a7/tmp/camera/stage-proof-{before,after,after2}`
(before: the fix's two lines disabled); results in `target/next-stage/camera-measure/` and
`target/next-render/lvp/run/camera-*`. The extra demands are the promotions themselves: elements
now built where before they waited for the next classification.

**Second cause: the zoom (b39ba15c, DS-135).** Still seen after the fix: in the Kanban capture
(`kanban-castle-cards`: zoom 1 → 0.48 → 1 → 0.4) the outer columns came in as dark boxes. Each
row's level remembered its previous one — Live kept down to a content scale of 0.36, Live first
given from 0.45 — so at 0.4 the columns in view since zoom 1 stayed Live while those the zoom out
brought in, with no previous level, were summaries (`encode_summary`: the Sand-background frame
and the title). The same zoom drew the same element two ways by where the camera had been: pan
away at 0.4 and back, and what was Live comes back as a summary. Also, a zoom that stopped within
3 % of its last classification was never classified again: 0.44 → 0.452 left everything at
Summary at rest though past the threshold. Content was not at fault (it builds a summary for any
demand from Summary up, and its promotion dwell wakes itself, `next_due`).

**Fix** (`shell/view.rs`, one condition in `stage/compose.rs`, the same factor in `spin.rs`). The
hysteresis is the camera's: a view keeps one reference zoom `hyst_zoom` that follows the zoom with
the hysteresis as play (`zoom ≤ hyst_zoom ≤ zoom / 0.8`), and every row is classified and its
demand decided at its size and scale times `hyst_zoom / zoom`, with no memory of its own. For a
row in view throughout this is the old rule exactly; a row coming in gets its neighbours' level.
`View::settled_off_scale`: the frame a zoom settles (SCALING cleared) away from the last
classification's zoom classifies once. Per frame: one comparison per view; per classification:
one multiply per row; per zoom gesture: at most one more classification.

**Guard.** `camera_cull_null` checks levels at rest in all three tests (Live from zoom 0.45, none
below 0.36, one level for all in between) and has
`columns_a_zoom_brings_into_view_are_drawn_at_the_level_their_scale_calls_for` (seventeen columns
under a header strip, scaled to the 800 × 480 output as the board is to 1920 × 1080: the capture's
jumps, small steps out past 0.3 and in to 0.44 then 0.452, a pan at 0.4). On the unfixed code it
fails at "out to 0.4": rows 4, 5, 11, 12 (the outer columns) Summary beside 6–10 Live. Unit tests
`a_row_a_zoom_out_brings_into_view_takes_the_level_of_the_rows_already_in_it`,
`a_zoom_that_settles_within_three_percent_of_its_classification_is_classified_at_rest`. The lib
and every `*_null` suite pass, but `ready_null`'s fence test, which flaps on the unfixed code too
(4 of 8 runs failed before, 1 of 6 after: its wake counter races the frame clock).

**Cost** (release `stage-proof`, before = the same tree with the fix reverted; round-robin under
the measuring lock, quiet 30 s before the first set):

| Scenario, host | Compose p50, before / after | Stage thread CPU per frame ms, before / after | Classifications, demands per run |
| --- | --- | --- | --- |
| `pan --items 5000 --edges 2000 --zoom 0.5 --seconds 10`, null, 8 runs each | median 31.3 µs (26.7–34.6) / 31.4 µs (27.1–38.8) | median 0.101 (0.093–0.122) / 0.098 (0.092–0.128) | 10, 1,244 / 10, 1,244 |
| `zoom --items 5000 --edges 2000 --seconds 10`, null, 3 each | 153, 213, 136 µs / 139, 207, 125 µs | 0.405, 0.503, 0.375 / 0.385, 0.451, 0.387 | 129, 37,128 / 133, 37,544 |
| `pan`, lavapipe + validation, 3 each | 0.466, 0.423, 0.463 ms / 0.383, 0.434, 0.347 ms | 0.590, 0.533, 0.573 / 0.520, 0.542, 0.460 | 11, 1,227–1,248 / 10–11, 1,242–1,266 |
| `zoom`, lavapipe + validation, 3 each | 0.644, 0.564, 0.673 ms / 0.583, 0.634, 0.636 ms | 1.125, 0.894, 1.033 / 0.910, 0.964, 0.947 | 108–129 / 132–133 |

Not slower: the pan, where nothing zooms, is the same within its spread; the zoom adds four
classifications in a run of 129 (the settle classifications) and 1.1 % demands (rows asked for at
Live at rest that before waited for the next zoom), with frame cost the same or lower. Binaries:
`/home/user/.claude/jobs/c9fcd6a7/tmp/camera2/stage-proof-{before,after}`; scripts beside them;
results in `target/parity-camera/measure{,2}/` and `target/parity-camera/lvp/` (the JSON parts of
`target/next-render/lvp/run/camera2-*`).

## Stage · render

**Paths:** `src/gpu/**`, `src/present/**`, `src/text/**`, `src/scene/**`, `src/stage/compose.rs`,
`src/stage/windows.rs`, `src/stage/{gfx,images,capture,spatial,titles}.rs`, `src/surfaces.rs`,
`shaders/**`, `src/proof/**`, `src/bin/**`, `src/measure/**`, `scripts/**`, the `*_gpu` tests,
`images_null`, `capture_null`, `held_null`, `explicit_sync_null`, `text_quiet_null`,
`cursor_null`, `planes_null`, `spatial_null`, `ready_null`, `pacing_null`, `titles_null`,
`atlas_null`, `null_host`'s arena expectation. Shared files as above: exact-string edits only,
commits through a private index (`07` §5). Decisions DR-1–DR-88 in [`DECISIONS.md`](DECISIONS.md).
Also render's: `virtual_gpu_null` (round 11), `spatial_demand_null` (round 12).

**Made in render's files by shell under main's one-off (round 12, 28 November; render paused):**
`tests/cursor_null.rs` only — `a_frame_composed_anyway_carries_the_cursor` sent a pointer motion
and a `Redraw` as two control messages and assumed one turn of the Stage took both; under load the
Stage woke between them and committed the cursor alone first (one failure in shell's full run).
The test's host now has a gate that every turn passes before it reads control messages
(`wants_poll` / `poll`), and the test holds it until both are sent, so one turn reads both: 20 of
20 alone, 20 of 20 beside eight burners. Nothing of the Stage changed.
`stage/windows.rs`, for the latch hold of a layout transaction (shell's DS-92; main approved the
two hooks): `set_window_tree` begins with `if self.shell.sizing.transacting() &&
self.hold_window_tree(window, size, tree) { return; }`; `latch_surfaces` reads `let holding =
self.shell.sizing.transacting();` before its loop and, in it, `if holding &&
self.latch_held(surface) { continue; }`; and `Surfaces::pending_resizes(surface)`, a read-only
accessor beside `window_of` (a surface shows a buffer and its pending one has another size). While
no layout waits the cost is that one boolean per latch pass and per tree change. No GPU command
is added. Its cost was not measured (testing and measuring were stopped on 28 November).

**Priorities (the owner, 25 November evening):** 60 Hz only for now (not 120 Hz and above);
programs' windows keep their native performance (`05-staged-plan.md`, "Programs' windows keep their
native performance"). Render's order now: P-11 (direct scan-out, overlay planes), the audit of the
program-surface path, program windows in the suite at 60 Hz, then start-up and the rest.

### What is built

| Area | Where | State |
| --- | --- | --- |
| Vulkan core: one device and queue, bindless textures (4,096), staged tables, Prep-thread pipelines | `gpu/` | Done (earlier rounds) |
| Text: exact, ladder and curve paths | `text/`, `shaders/prim.wgsl` | Done; DR-19 fixed batches that name no placement |
| Content's pictures: worker-built mips in linear light, 4 MiB bands per frame, an atomic switch | `stage/images.rs` | Done (DR-1–DR-4) |
| Capture of outputs and windows: dmabuf direct, shm by readback, private by default | `stage/capture.rs`, `gpu/capture.rs` | Done |
| Explicit sync of program buffers (DRM syncobj) | `gpu/syncobj.rs`, `stage/windows.rs` | Done |
| Overlay views without a background; colour pickers; KMS host GPU API | `stage/compose.rs`, `shaders/prim.wgsl`, `gpu/scanout.rs` | Done (DR-16–DR-18) |
| Package F foundation: spatial ubershader, World's opaque and ground passes, world layers, WorldBlit, spatial governor, the GPU-aware latch | `stage/spatial.rs`, `gpu/world.rs` | Done (DR-12–DR-15, DR-21–DR-23); splats, shadows, flat splats, camera input, picking not built |
| **Start-up:** persisted `VkPipelineCache`; the first frame's pipelines only before the first frame, the rest on a `prep-late` thread | `gpu/cache.rs`, `gpu/pipelines.rs`, `gpu/shaders.rs` | New (DR-24); cold and warm not measured yet (`measure.sh startup`) |
| **Fence deadlines:** each frame's sync file carries its vblank (`SYNC_IOC_SET_DEADLINE`) | `gpu/syncobj.rs`, `stage/compose.rs` | New (DR-25); a no-op on i915 (no `set_deadline` in Linux 6.18) |
| **Cursor-only commits (P-6):** the cursor plane alone when nothing else changed, at most once per refresh; a refused update is given back | `stage/compose.rs`, `present/clock.rs`, shared `stage/mod.rs` (arming) | New (DR-26); tests `cursor_null`, shell's `host_null` |
| **The workload suite's fields and scenarios** (frame time at the display, resident and GPU memory, GPU busy share, latency split per input class; images, several programs, pointer pans, wheel zoom, startup, unpaced) | `proof/`, `scripts/measure.sh`, `scripts/summarize.py` | New (DR-27, DR-29); the suite tables themselves not taken yet |
| **H1's GPU time:** arrows as shaft and head; glyphs culled before their path; pipelines specialised to the edge and proxy streams; the vertex stage's spills gone | `shaders/prim.wgsl`, `scene/drawlist.rs`, `scene/types.rs`, `gpu/frame.rs`, `gpu/pipelines.rs` | New (DR-28, DR-30), measured below |
| **The plane step (P-11): direct scan-out** of a fullscreen opaque program (nothing composed); buffers given back only after the display lets them go; the `Host` plane items and `has_cursor_plane` (additive, approved), host-drm's delegation | `stage/compose.rs` (`plane_step`, `direct_candidate`), `stage/windows.rs` (`Planes`), `scene/damage.rs` (`frame_scanned_out`), shared `host/mod.rs`, `crates/host-drm/src/host/mod.rs` | New (DR-31), tested on the null host (`planes_null`) and host-drm's mocks; overlay planes not built |
| **No per-frame work over every surface:** the `owing` list for frame callbacks and feedback, `copying` and `reading` for shared-memory copies, the foreign set in O(1), a free list for watches | `stage/windows.rs` | New (DR-36), null tests; not measured |
| **The scan-out hint and tearing:** `SurfaceEvent::Scanout` while a surface covers an output, `SurfaceCtl::ScanoutTranche`, `PlaneCandidate.tearing`, `Host::scanout_tranche`; host-drm's async flips and tranche (delegated) | `stage/compose.rs` (`covering_surface`, `scanout_hint`), `surfaces.rs`, shared `host/mod.rs`, `crates/host-drm` | New (DR-35); null-host and mock tests |
| **`fifo-v1` and `commit-timing-v1` in the latch:** a per-surface queue of held-back commits, one FIFO commit per refresh in order, timed commits admitted at their frame (outputs woken for it), a signalled fence ready at once; presentation feedback's `seq` the output's vblank count | `stage/windows.rs` (`Queued`, `admit`, `wake_for_timed`), `stage/compose.rs` | New (DR-34), tested on the null host (`fifo_null`) |
| **The commit's viewport, transform, timing and hints** (`surfaces::Commit`: `source`, `transform`, `target_time`, `fifo_*`, `presentation_hint`, `content_type`): crop and transform latched with the buffer and folded into `uv_xf`, damage mapped back through them, a cropped buffer scanned out with its crop | `surfaces.rs` (`SurfaceView`, `BufferTransform`), `stage/windows.rs`, `stage/compose.rs` | New (DR-33); hints carried, not yet honoured |
| **The program-surface path, audited:** damage per rectangle (up to four); opaque regions (`Stage::set_opaque_region`, double-buffered with the commit); opaque windows as occluders (each window's `occluder`, refreshed at latch, detach, tree and unmap, re-running the views' occlusion when it changes); plane buffers given back when a host lets them go without a flip; a scenario of programs at their own pace (`program`: frame callbacks, presentation feedback, commit-to-shown latency) | `stage/windows.rs`, `stage/compose.rs`, `proof/scenarios.rs` | New (DR-32), tested on the null host (`occlusion_null`, `planes_null`); `program` run on lavapipe and measured (below); its per-rectangle damage only took effect with DR-40 |
| **Frame callbacks with the frame (DR-37):** a program's `FrameDone` goes out when a frame of an output showing it is submitted (or scanned out, or found to need nothing), so its next commit has a whole refresh until the next latch whatever the lead; presentation feedback stays at the presentation. `LINCE_STAGE_FRAME_CALLBACKS=flip` restores the old rule for before-and-after runs | `stage/windows.rs` (`surfaces_frame_done`), `stage/compose.rs` | New; tested (`callbacks_null`, flips held back by the host) |
| **Timelines imported once (DR-38):** explicit sync keeps each program timeline's syncobj handle, keyed by the Compositor's `Arc` per timeline object, and lets it go once only the cache holds it; one ioctl per point instead of three | `stage/windows.rs` (`timeline_handle`, `sweep_timelines`), `gpu/syncobj.rs` | New; tested (`explicit_sync_null`) |
| **A frame acquires only the program buffers it samples (DR-39):** the windows its views draw, and in a damage-filtered frame only those that meet the damage; all with a capture or a spatial view | `stage/windows.rs` (`frame_foreign_into`), `stage/compose.rs` | New; lavapipe with GPU-assisted validation |
| **Nothing drawn under an opaque window (DR-40):** the background is cut around opaque windows (`opaque_holes`, `pieces_around`); in a damage-filtered frame what lies below the window covering most of the damage is drawn only around it (`DrawList::filter_each`), so a program-only frame draws the window's quad and a 2 px ring | `stage/compose.rs`, `scene/drawlist.rs` | New; unit tests, lavapipe |
| **Nested presentation feedback at the light (DR-41):** programs' feedback is sent when the host reports the frame on screen (the parent's `wp_presentation` when nested), not when the parent took it | shared `stage/mod.rs` (`on_presented`), `stage/compose.rs` | New; null suites |
| **Overlay-only commits, host side (P-11):** `Host::present_overlays` (default `false`; additive) and host-drm's `present_overlays`: the planned overlays and the cursor committed with the primary plane untouched, reported like a frame | shared `host/mod.rs`, `crates/host-drm/src/host/{planes,slot,mod,tests}.rs` | Done; host-drm mock test |
| **Overlay planes, the Stage side (DR-42):** Video and Game windows (`content_type`) in buffers without alpha offered for overlay planes (bottom view, nothing above meeting them, snapped to whole px); the composed frame leaves them out (no instances, not acquired); their next frames are overlay-only commits (`overlay_step`, no GPU work); a window leaving its overlay is redrawn; buffers held until the host lets them go, given back if a composed frame carrying them is discarded | `stage/compose.rs` (`overlay_candidates`, `plan_overlays`, `overlay_step`, `overlays_presented`, `overlays_flipped`), `stage/windows.rs` (`Planes`, `overlay_buffer`, `damage_in_window`), `stage/capture.rs`, shared `stage/mod.rs` (`StageCounters::overlay_frames`, one call in `on_flip`) | New; `planes_null` with a host that takes overlays; the GPU path (skipped commands) on lavapipe through `overlay_gpu`-style runs is next (no host with planes there) |
| **Static colliders to Dynamics (DR-43):** the World's slabs and room proxies as boxes, model meshes as triangles (built once per mesh, shared by instances), terrain tiles as height grids; stable ids (object slot; tiles by key, high bit); once per spatial workspace, then the diff at each new `Colliders.version` (`Stage::set_colliders`); the Dynamics world made first | `scene/statics.rs`, `stage/spatial.rs` (`set_colliders`, `sync_statics`), `proof/h2.rs`; shell's `cards.rs` (`ensure_world` made `pub(crate)`, approved) | New; unit tests, `spatial_null` (the H2 world) |
| **Streams culled to the damage; an opaque window's damage held by the px it paints (DR-44):** in a damage-filtered frame the arrow and proxy streams draw only the instances whose boxes meet the damage (≤ 16 runs each); holes and an exact window's surface damage use the px a surface paints (`painted_box`), so a frame that changed only an opaque window draws its quad alone, the filter starting at the window | `scene/drawlist.rs` (`filter_culled`, `cull_runs`), `stage/compose.rs` (`painted_box`, `opaque_holes`, `record`), `stage/windows.rs` (`damage_in_window`) | New; unit tests, lavapipe (`partial_redraw` images equal, `program` scenarios), measured below |
| **Programs' own cursor images (DR-46, DR-47):** a cursor surface's shared-memory buffer read at its commit; on a cursor plane as `CursorUpdate::Image` once per image, on a host without one through `Host::set_cursor_image`; the nested host shows it as winit's custom cursor; the hotspot in buffer px (the glue multiplies by the buffer scale) | `stage/windows.rs`, `surfaces.rs`; shell's `stage/input.rs`, `host/{mod,nested}.rs` and the glue's line under the coordinator's one-off | New; `cursor_null`, the nested host's unit tests; not yet seen in a nested run |
| **The outputs that show a window and its preferred scale (DR-48):** `SurfaceEvent::WindowOutputs { window, outputs, scale_120 }` on a change, from each list rebuild (covered windows still count; the largest scale of those outputs; kept while on none); the glue sends enter/leave and the preferred scale | `stage/windows.rs` (`shown_in`, `tell_window_outputs`), `surfaces.rs`; the glue's arm in `crates/interface/src/programs.rs` under the coordinator's one-off | New; `outputs_null`; D6's zoom bucket not built |
| **Text ensured once per item update (DR-49):** a transaction ensures the text of the chunks it replaced in place, once, after the update's last patch; a rebuild leaves it to `rebuild_list` | shared `stage/mod.rs` (`apply_chunk_patch`, `ensure_text`, `TextScope`) | New; `text_ensure_null`; measured (below) |
| **Live text at rest on the exact path (DR-50):** a flat view at a steady scale takes the exact context of its device scale, and its visible Live text is ensured once when that changes (before, Live text drew on the curve path at rest); proof `--live-text`, the `livetext` batch | `stage/compose.rs` (step 5), shared `stage/mod.rs` (`ensure_view_exact`), `standin/content.rs` (`live_text`) | New; `text_paths` (lavapipe, GPU-assisted validation), `text_ensure_null`; GPU figures below |
| **Frame callbacks paced on a host that shows at once (DR-52):** a commit that only asks for a callback is answered at a vblank's late latch, once per refresh per output, never at once (the Firefox spin nested: ~90 dones per output frame) | shared `stage/mod.rs` (`arm_dirty`), `stage/windows.rs` (`callbacks_answered`) | New; `callbacks_spin_null` (1,556 dones over 30 refreshes without it); Firefox rerun by the Program pending |
| **A flat frame's lead counts the GPU's recurring tail (DR-51):** the 98th percentile of the last 60 GPU times, up to half the period | `present/clock.rs` | New; clock unit test; GPU before/after not taken yet |
| **The parent's refresh count in nested feedback (DR-45):** `HostEvent::Presented { seq }` from the parent's `wp_presentation` (VSYNC only), given to programs as their sequence | `gpu/wsi.rs`, `stage/windows.rs` (`surfaces_shown`); shell's `host/{mod,nested}.rs`, `stage/{input,mod}.rs` under the coordinator's one-off | New; null suites; the Compositor's nested mpv check to rerun |
| **The GPU's clock per frame in measured runs (DR-53):** `FrameRec.gpu_req_mhz` (requested before submission), `gpu_act_mhz` (actual at the fence, 0 once idle), `gpu_throttled` (a power or thermal limit); the proof's `frame_stats.gpu_clock` (on-time against late, a histogram, the late frames); `ambient.py` records the throttle reasons | `gpu/freq.rs`, `gpu/frame.rs`, `measure/mod.rs`, `proof/scenarios.rs`; one line in shared `stage/mod.rs` | New; measured (below): the only late frames started at 100 MHz requested |
| **A hidden workspace keeps up with Dynamics (DR-54):** bodies of a workspace no view shows take each snapshot's newest pose, unblended, undamaged | `stage/compose.rs` (`sample_dynamics`) | New; `hidden_poses_null` |
| **A callback asked for while a frame is in flight is answered at the next vblank (DR-55):** the flip re-arms when a program callback is owed (DR-52 had starved Firefox inside lince-interface) | shared `stage/mod.rs` (`on_flip`) | New; `callbacks_spin_null` on a host without post-flip `TargetReady` (0 dones before the fix); confirmed by the Program nested (59.4 dones/s) |
| **The marks stream (DR-56):** selection outlines through their rows' roots and the live rectangle through a Stage root, in a ring form that shades only a 1-device-px border | `scene/streams.rs` (`encode_marks`, `mark_root`, `OUTLINE_STYLE`), `scene/{types,drawlist}.rs` (`DrawCmd::rings`, `CmdClass::Rings`, the cull), `shaders/prim.wgsl`, `stage/compose.rs`; one line in shared `stage/mod.rs` | New; `marks_null`, `marks_gpu` (lavapipe and GPU) |
| **Table changes written straight into mapped tables while no frame is in flight (DR-57):** no BLORP copy or barriers for a light frame | `gpu/{memory,bindings,frame}.rs`, `scene/table.rs` (`flush_into`), `stage/compose.rs` (`flush_table`) | New; GPU suites on lavapipe and the GPU; measured (below) |
| **Measurement aids:** the proof's `--program-callback-commit` (a buffer commit and a callback-only commit a frame, Firefox's pattern); the Stage loop's wake-ups by cause (`StageCounters.turns_woken`, `woken_by_*`); `measure.sh` batches `programs-fast` (`FAST_OLD_BIN`) and `programs-prof` (`PERF=`, perf with `--user-callchains`); `keep-bin.sh` `SNAPSHOT=<rev>` | `proof/scenarios.rs`, `bin/stage-proof.rs`, shared `stage/mod.rs`, `scripts/` | New |
| **A program window's frames through recorded command buffers (DR-58):** a frame that changed one window and draws it alone replays a command buffer recorded for an equal frame (16 entries keyed by target, buffers, scissor, set generation, destroyed targets, pipelines), rewriting only its view block and commands in the entry's fixed staging region; command buffers begun by their first command; pipeline statistics only when measuring; a whole frame covered by one opaque window draws from the window up; `LINCE_STAGE_FAST_PATH=off` | `gpu/frame.rs` (`fast`, `FastKey`, `ensure_begun`), `gpu/staging.rs` (`fixed`), `gpu/bindings.rs` (`generation`), `gpu/device.rs` (`targets_gone`), `stage/compose.rs` (`covered_from`, the offer), `stage/capture.rs` (`idle_for`) | New; `fast_gpu` (lavapipe with GPU-assisted validation, then the GPU with the hang watcher), every GPU suite; measured (below) |
| **Wake coalescing (DR-59, under main's one-off):** the Stage is the nested host's one reader of the parent connection (the read guard held only inside `epoll_wait`: `Host::before_block`/`after_wake`; the tap's and the seat's queues dispatched on the Stage, winit pumped after reads; the wl-tap and wl-seat threads gone); the present thread's image wakes the Stage only while it awaits one; the watchdog sleeps on deadlines the Stage arms when it wakes (`watchdog::Deadline`) | shell's `host/{nested,seat,mod}.rs`, `watchdog.rs`, `stage/mod.rs` `run_with`; `gpu/wsi.rs`, `gpu/swapchain.rs` | New; watchdog unit test, the null suites, nested runs; measured (below) |
| **Measurement aids for the wake work:** the present thread's acquisition times (`AcquireStats`, in the nested host's stats), parent events on purpose (`--parent-noise HZ`, `WaylandTap::noise`), `--lean` (no clock, no statistics: as lince-interface), the watchdog among the program scenario's other threads, `scripts/wakes.py`, `measure.sh programs-wakes` (`WAKE_OLD_BIN`), `StageCounters.fast_replays`/`fast_records` | `gpu/swapchain.rs`, `gpu/wsi.rs`, shell's `host/nested.rs` (one-off), `bin/stage-proof.rs`, `proof/scenarios.rs`, `scripts/` | New |
| **A frame's completion on one timeline semaphore (DR-60):** every submission signals the frames' timeline at its serial; exported once as a syncobj, it rings one edge-triggered eventfd per armed point (`SYNCOBJ_EVENTFD`), and the Stage reads the value (`vkGetSemaphoreCounterValue`) to complete every frame up to it; the sync file stays for scan-out buffers and as the fallback (`LINCE_STAGE_FENCE_WATCH=sync-file`); no second fence reset; the deadline skipped where the driver ignores it (i915) | `gpu/fence.rs`, `gpu/frame.rs` (`FrameFence`, `SubmitInfo::sync_file`), `gpu/syncobj.rs`, `gpu/device.rs` (`timeline_export`), `stage/gfx.rs`, `stage/compose.rs`, shared `stage/mod.rs` (`InFlight.fd`, `TOK_TIMELINE`, `on_fences`) | New; lavapipe (sync-file path), the GPU on both paths with the hang watcher and the Khronos layer; measured (below) |
| **No readiness wake for a program buffer (DR-61):** a buffer not ready at its commit is held aside (`PendState::Held`) and looked at again by the next latch; only a fence still pending then joins `epoll` | `stage/windows.rs` (`hold_fence`, `recheck_held`, `SurfaceProbe::held_*`) | New; `ready_null`, lavapipe and the GPU; measured (below) |
| **Callbacks at the phase of the output's frames (DR-62):** an arm while a program waits for its next frame takes at least the class of the output's last frame; no at-once compose before the vblank whose callbacks were answered (`ArmCtx::paced_until`); `LINCE_STAGE_CALLBACK_PHASE=late`. Fixes the Firefox `--kiosk` 30 Hz lock-in and DR-61's late full-screen frames | shared `stage/mod.rs` (`arm_ctx`), `stage/windows.rs` (`program_frame_due`), `present/clock.rs` | New; `pacing_null` (locks without it in 3 of 3 runs, 57–60 buffers a second with it); on Firefox `--kiosk` nested, no lock-in in 3 runs, 1.15 % dropped |
| **Dormant cards' titles (DR-63):** a row drawn at Summary or Live that Content has built nothing for shows a stand-in summary — the proxy's box and its stored title in the Stage's own glyphs (the top 2,048 glyph slots and 8 font instances, faces `256 + f` in the atlas), `ROOT_DIRECT` with the Stage's `SCREEN_SIZED` prim flag, 11 px at (4, 2), clipped by a Stage clip per box size — one command at its stacking rank, until Content's summary replaces it. Titles shaped on the raster worker (`TITLE_SET`, 64 a request; 20570952), kept by the Stage (4,096). Made at list rebuilds, let go when no list draws them, text ensured once per label context. Also: `resize_item` re-encodes the proxy stream; the atlas's waiting placements are a row set | `stage/titles.rs`, `text/{titles,raster,exact}.rs`, `scene/{drawlist,types}.rs`, `shaders/prim.wgsl`, `stage/compose.rs`; shared `stage/mod.rs` (the table split, the field, `on_mail`'s titles, `resize_item`, `StageStatus::standin_*`) | New (fdaff08f); `titles_null`, `titles_gpu` (lavapipe, GPU); measured (below) |
| **Exact-set eviction (DR-64):** a full atlas (`StageConfig::atlas_pages`, 6) evicts the exact set used least recently by no view's context (`begin_frame` stamps them each compose), its cells NONE at once, its room free once the frames before it completed; the batch waits for that room; freed shelves serve any height (split, merge, the top back to the page); entry regions and contexts (past 64) reused; `atlas_evict = false` for before-and-after. **The settle frame after a zoom (DR-65):** the 150 ms wake adds full damage when a view's zoom has settled, so its exact context is taken with nothing else changing | `text/{atlas,exact}.rs`, `stage/compose.rs` (`atlas_begin_frame`, `publish_atlas_stats`); shared `stage/mod.rs` (`StageConfig::atlas_*`, `StageStatus::atlas_*`, `on_timers`) | New (137d16cf); unit tests, `atlas_null`, `atlas_gpu` (lavapipe, GPU); measured (below) |
| **The press scenario:** `stage-proof press` (100 presses and releases at 10 Hz on the focus card, answered by Content; the latency split's `button` class), `measure.sh press` (headless and nested) | `proof/scenarios.rs`, `bin/stage-proof.rs`, `scripts/measure.sh` | New (c46c08bb); measured (below) |
| **Measurement aids:** `measure.sh programs-fence` (`FENCE_OLD_BIN`, `FENCE_NEW_BIN`), `programs-held` (`HELD_OLD_BIN`); `scripts/syscalls.sh` and `syscalls.py` (system calls per program frame by thread and ioctl request, from a short and a long strace run); the null backend's simulated GPU times (`Stage::simulate_gpu_ns`: a timer stands in for each frame's sync file); `StageCounters.fence_eventfds`/`fence_sync_files` | `scripts/`, `stage/compose.rs`, `stage/gfx.rs` | New |
| **Round 10 — the memory audit (DR-66):** every GPU allocation counted by owner (`gpu/ledger.rs`: staging, arena, tables, atlas, pictures and their uploads, window copies, targets, capture, scan-out, imports, world, the shared blocks' free space), the driver's own by difference from DRM fdinfo, resident memory by mapping group and glibc's heap: the proof's `resources.memory.audit_end`, `LINCE_STAGE_MEMORY_REPORT=<file>` for any embedding, `scripts/memory.py <pid>` from outside, `measure.sh memory` (`MEM_MID_BIN`, `MEM_OLD_BIN`), the ignored `gpu::ledger::tests::the_driver_s_memory_by_step` | `gpu/ledger.rs`, `proof/procfs.rs`, `proof/scenarios.rs`, `scripts/` | 6308f4e7; measured (below) |
| **Only the GPU's Vulkan driver loaded (DR-67):** the render node's kernel driver names the Mesa driver, its manifest found where the loader documents it looks, given to the loader's direct driver loading; every driver as before when the environment names drivers, nothing matches or no device results; `LINCE_STAGE_VULKAN_DRIVER=loader|<manifest or library>`, `lavapipe.sh` with `LVP_DIRECT=1` | `gpu/loader.rs`, `gpu/device.rs` | 6308f4e7 |
| **A hidden row's new content damages nothing (DR-68)** | shared `stage/mod.rs` | 7962e84e |
| **The memory cuts:** small buffers and images share blocks the Stage allocates (DR-69, `gpu/heap.rs`); the staging ring 2 MiB at rest, grown and shrunk with its use, pinned at 16 MiB once a 3D world's sets name it (DR-70); first arena blocks of 1 and 2 MiB (DR-71); descriptor sets from pools of four, idle pools freed (DR-72); the nested swapchain at the surface's minimum (DR-73) | `gpu/{heap,memory,staging,frame,bindings,arena,swapchain,textures}.rs`, `scene/alloc.rs`, `stage/compose.rs`, `standin/content.rs`, shared `stage/mod.rs` | 0e005aef; measured (below) |
| **The start-up caches (DR-74):** the pipeline cache one file per driver and device, checksummed and its Vulkan header checked before the driver sees it; the first frame's SPIR-V cached; both in the directory the program gives (`gpu::cache_file::set_cache_dir`) or `LINCE_STAGE_CACHE_DIR`, nothing kept otherwise | `gpu/{cache_file,cache,shaders}.rs` | 0e005aef, bc1aa533; measured (below) |
| **Live chunks for the proof's Live text (DR-75):** Live-text items demanded at Live get a Live chunk (the summary's prims again), so Live text is exact at any zoom | `standin/content.rs` | 0e005aef |
| **New memory pre-faulted where it is allocated (DR-76):** new shared blocks and mapped allocations of their own get their pages on the allocating thread; on an integrated GPU the image blocks are host-visible so pictures are pre-faulted on the image worker; a picture-landing frame's submit p99 1.5–1.8 → 0.24–0.33 ms | `gpu/heap.rs`, `gpu/memory.rs` | 5ebaff13; measured |
| **Round 11 — the null Stage on a test's virtual clock (DR-77, DR-78):** simulated frames complete when the clock reaches their time (`NullGpu::done_at`, `Stage::virtual_due`); `StageCtl::StepClock` / `StageHandle::step_clock(ns)` moves the clock on the Stage thread between its turns, from each thing due to the next (latches, wakes, vblanks, completions, input deadlines), so a test steps one frame period at a time; DS-79's 5 of 20 came from probes answered mid-turn while the test moved the clock | `stage/compose.rs` (`simulated_fences`, `virtual_due`, `step_clock`, `next_due`, `due_now`, `ClockStep`), `stage/gfx.rs`; shared `stage/mod.rs`, `stage/proto.rs`, `harness.rs`; `input_null::focus_with_follow` under main's one-off | d8e271c8, the one-off's commit; `virtual_gpu_null`; 20 of 20 beside ten burners |
| **No slab allocator in ANV (DR-79):** every batch buffer a frame chained was a slab entry mapped and unmapped each time (4.1 `MMAP_OFFSET` a submit in H1, 1.8 in H2); `gpu::driver_env::set_for_process()` sets `ANV_DEBUG=no-slab` (one thread only; the user's own setting wins), `remove_from`/`names()` keep it out of launched programs; the proof calls it, lince-interface's two lines went to the Program | `gpu/driver_env.rs`, `bin/stage-proof.rs`, `proof/scenarios.rs` (`device.driver_env`) | c2115cee, names() after; measured |
| **Effect slices for F5 (DR-80):** a slice is a submission of its own in the frames' sequence — a frame slot and a serial (`Stage::take_serial`), the frames' timeline with DR-60's eventfd; `FramePool::begin_slice` / `SliceEncoder::submit` / `slice_done`; a CPU device without the timeline waits for it at submission (lavapipe) | `gpu/frame.rs`, `gpu/fence.rs` (`last_reached`), `stage/compose.rs` | b788c274 and after; device test on lavapipe and the GPU; the 3D workstream wires the scheduler (its compose line agreed) |
| **Pictures written by the image worker (DR-81):** with `VK_EXT_host_image_copy` the worker writes every level into a fresh `SAMPLED | HOST_TRANSFER` image in host-visible memory and sends it whole; no upload buffer, band, copy command or barrier, and none of the driver's compression (no 64 KiB alignment, no private buffer object per picture); the copy path stays where the device lacks it, `LINCE_STAGE_HOST_COPY=off` forces it | `gpu/device.rs` (`host_image_copy`, `host_copy`), `gpu/memory.rs`, `gpu/textures.rs` (`ImageTexture::written`), `stage/images.rs` (`Prepared`, `PendState::Written`); shared `stage/mod.rs` (`StageStatus::images_*` counters) | this commit; `images_gpu` both paths; measured |
| **The World's ring made on a worker (the 3D workstream's DW-26):** `gpu::staging::ring_buffer`, `FramePool::pin_staging_with`, `WORLD_STAGING_BYTES` `pub(crate)` | `gpu/staging.rs`, `gpu/frame.rs`, `stage/compose.rs` | 70ac0fdd |
| **Round 12 — opaque buffers with alpha on overlay planes (DR-84):** a Video or Game window in ARGB or ABGR whose opaque region covers it is offered as an opaque candidate in its own format (host-drm's H-25 shows it with blend mode None, or keeps it composed); `surface_flags::OPAQUE` in the surface record makes the composed frame show such a surface as the plane does, whatever its alpha holds | `stage/windows.rs` (`overlay_buffer`, `refresh_surface_flags`, `SurfaceEntry::flags`), `scene/types.rs`, `shaders/prim.wgsl`, `gpu/shaders.rs` | 035b5832; `planes_null`, `fast_gpu` (lavapipe with GPU-assisted validation, GPU) |
| **`planes_null` on the virtual clock** (DR-78's pattern; the 2 s waits had failed once under load) | `tests/planes_null.rs` | 035b5832; 17 tests in 0.23 s, 20 of 20 beside ten burners |
| **Seeded collider arcs follow their owner; the H2 proof seeds its models at their physics level (DR-85)** | `scene/statics.rs`, `proof/h2.rs` | d864adef |
| **Windows drawing at the display's rate on overlay planes, whatever they say they show; quiet ones leave after 1 s, drawn in the frame that drops the plane; empty subsurfaces do not count (DR-86)** | `stage/compose.rs` (`overlay_candidates`, `overlays_quiet`), `stage/windows.rs` (`animating`, `single_shown`, `rate_only`), shared `stage/mod.rs` (one call) | 42a4e92a; `planes_null` |
| **The loop's wake-ups attributed:** `woken_by_host_source`, `host_turns_empty`, `woken_rings_with`; lince-interface's record carries every counter (the Program's 2ee940db); `measure.sh programs-interface`, `interface-wakes.py` | shared `stage/mod.rs`, `scripts/` | a235d138, 926eb88a |
| **winit's notifier thread gone (DR-87, main's one-off in shell's `host/nested.rs`):** lince-interface's wake-ups with Firefox inside 646 → 408 a second, the Stage's 6.9 → 5.8 per program frame | shell's `host/nested.rs` | 926eb88a; measured (below) |
| **Pictures' level of detail completed (DR-88, main's one-offs in Content and the 3D workstream's `spatial.rs`):** smaller versions after 5 s, JPEG through DCT scaling, a face's projected scale at rest | Content's `image.rs`, `content.rs`; `stage/spatial.rs` | fc76fd71; measured (below) |
| **Media streams in image slots (the Media workstream, under main's one-off; `crates/av/DECISIONS.md` MD-15–MD-19):** a stream attached to an image slot (`ShellRequest::Stream`) shows the newest frame due on its source's clock at each latch; its frames are copied by `upload_texture` from upload memory the producer filled (one texture per stream, `create_owned`), one damaged rectangle per frame, and the memory returns when the frame completes; nothing shows the slot: nothing is latched, and two seconds later the texture and the memories go | `stage/media.rs` (Media's); one-line hooks in `stage/windows.rs` (`Surfaces::media`, `has_mail`, `record_uploads`, `has_copies`, `requeue_uploads`, `record_uploads_null`, `timed_wake`, `on_uploads`, `surfaces_completed`, `stop_surfaces`, two test arms in `on_surface_ctl`), `stage/compose.rs` (`media_frame` once the views are built), `stage/images.rs` (`chunks`, `chunks_naming`, `damage_image_slot` visible to the module; `drop_image` ends a stream), shared `stage/proto.rs` (`SurfaceCtl::StreamProbe`, `StreamsLost`) | New; `media_null` (7), `media_gpu` on lavapipe with validation and GPU-assisted validation, then on the GPU under the hang watcher; with no stream attached each hook is one branch |

### Building, testing, measuring

```
G=/home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools/cargo-guarded.sh
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-render CARGO_BUILD_JOBS=2 $G render \
  test -p lince-stage --lib --test cursor_null --test images_null --test capture_null --test text_quiet_null --test spatial_null \
  --test spatial_gpu --test images_gpu --test capture_gpu --test overlay_gpu --test picker_gpu --test scanout_gpu --test surfaces_gpu \
  --test partial_redraw --test text_paths --test callbacks_null --test explicit_sync_null --test planes_null \
  --test fifo_null --test occlusion_null --test surfaces_null
```

and `test -p lince-host-drm` for the plane step's host side (mocks only; never run the DRM host).

Run shell's null suites too before committing anything that touches the clock or the cursor
(`host_null`, `input_null`, … as in shell's section). `clippy -p lince-stage --all-targets` the same
way. **A new or changed GPU path:** first on lavapipe with validation and GPU-assisted validation
through `tools/run-guarded.sh` (`VK_DRIVER_FILES=/nix/store/…-mesa-26.1.2/share/vulkan/icd.d/lvp_icd.x86_64.json`,
`VK_LAYER_PATH=/nix/store/…-vulkan-validation-layers-1.4.341.0/share/vulkan/explicit_layer.d`,
`VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation`, `VK_LAYER_GPUAV_ENABLE=1`; the validation layer
prints to standard output, before the JSON), then on the GPU only with the kernel-log hang watcher
(`target/next-render/prof/run-watched.sh <prefix> <stage-proof arguments>`, or any `measure.sh`
suite batch). The only validation message expected is naga's `VUID-StandaloneSpirv-None-10684`.

Measurements: `build --release -p lince-stage --bin stage-proof`, then from the repository root
inside the shell `bash crates/stage/scripts/measure.sh <out dir> "<batch> [batch…]"` — batches
`suite-2d`, `suite-mix`, `hz`, `h1prof`, `h1ab` / `h1ab2` (before and after, `OLD_BIN=` the
binary before), `deadline`, `startup`, `programs`, `programs-ab` (frame callbacks at the flip against
with the frame, one binary), `programs-load` (`LOAD_OLD_BIN`; one program alone and beside a second
proof drawing H1 back to back), `programs-nested` (a window in Niri), `statics` (`ST_OLD_BIN`,
`ST_MID_BIN`, the binary: 1, 10, 50 windows), and the older `headless`, `nested`, `variants`, `text`,
`round`, `h2`, `h2full`. Several batches run under one hold of the lock. It waits at most 10
minutes for quiet, then measures anyway and writes what was running to `<batches>-busy.txt`.
`python3 crates/stage/scripts/summarize.py <out dir>` prints median, range and spread per
figure, and the GPU's clock while awake per run. Useful proof switches: `--unpaced` (frames back
to back on a 1 kHz output: the headroom), `--pointer HZ`, `--pictures N:SIDE`, `--producer
normal|slow --producers N`, `--no-grid`, `--items 0 --edges 0`; environment
`LINCE_STAGE_PROBE_VERTEX=1` (a one-pixel scissor: the vertex stage's share),
`LINCE_STAGE_FENCE_DEADLINE=off`, `LINCE_STAGE_PIPELINE_CACHE=<file>|off`,
`LINCE_STAGE_FRAME_CALLBACKS=flip` (the rule before DR-37); `program`'s `--program-delay MS` (a
program that draws MS after its callback), `--static-windows N`, `--program-size WxH|full`; ANV's shader statistics
with `MESA_SHADER_CACHE_DISABLE=true LINCE_STAGE_PIPELINE_CACHE=off INTEL_DEBUG=vs,fs`.

**Round 10's components.** Memory: `measure.sh memory` (`BIN` new, `MEM_MID_BIN`, `MEM_OLD_BIN`: H1, the
pictures, a program window, H1 nested), then
`python3 /home/user/.claude/jobs/c9fcd6a7/tmp/render-scripts/memsum.py <out>` or read
`resources.memory.audit_end`; any process from outside with `python3 crates/stage/scripts/memory.py
<pid>`; any embedding of the Stage with `LINCE_STAGE_MEMORY_REPORT=<file>`; the driver's memory per
start-up step with the lib test binary's ignored `the_driver_s_memory_by_step` (under
`tools/hang-watch.sh`, `--ignored --nocapture`). Start-up: `measure.sh startup` (`ST_OLD_BIN`).
Caches (DR-74): nothing is kept unless `LINCE_STAGE_CACHE_DIR` or `set_cache_dir` names a
directory; the scripts use `/home/user/.claude/jobs/c9fcd6a7/tmp/stage-cache`, never the user's
home, and a binary from before DR-74 must be given `LINCE_STAGE_PIPELINE_CACHE=<file>` or `off`
(else it writes `~/.cache/lince/stage-pipelines.bin`); `LINCE_STAGE_SHADER_CACHE=off`. Drivers
(DR-67): `LINCE_STAGE_VULKAN_DRIVER=loader` for every driver, `=<manifest or library>` for one;
`lavapipe.sh` with `LVP_DIRECT=1` runs lavapipe through the direct path. A release build that says
a wire variant is missing while `check` passes: a stale release artifact of a path crate in
`target/next-render` (after a snapshot build); `cargo clean -p lince-wire --release` there.

### Figures

**Round 12** (27 November; one output at 60 Hz, ANV of Mesa 26.1.2; DECISIONS.md DR-84–DR-88 have
the detail):
- **The wake-ups per program frame inside lince-interface (DR-87)**, `measure.sh programs-interface` 11:58–12:07
  under the lock, quiet (capped compiles only, load 6.4–7.3); lince-interface built as `build-measure.sh`
  does, `bins/lince-interface-r12a` (a clean snapshot of a235d138) against `-r12b` (the same with DR-87);
  a 1920 × 1052 window in Niri, the program inside playing the 1080p60 video; 3 runs each,
  interleaved, median [range]; `measure/next12-1127/`, `interface-wakes.py`. Firefox windowed: lince-interface
  646.2 [644.3–646.4] → **407.7** [407.1–409.8] wake-ups a second, the Stage 414 → **345** (6.91 →
  **5.75** per program frame), winit's notifier 169 → 0, CPU 69.6 → 62.7 ms/s. mpv: 425.0 → **246.6**,
  the Stage 257 → 202 (4.28 → 3.36 per frame), CPU 44.0 → 40.1 ms/s. Niri natively costs Firefox's
  frames 326 a second: lince-interface is now 1.25 times that (1.98 before). What wakes the Stage per
  Firefox frame now: the latch 1.0, the parent connection 2.0, the fence 1.0, the program 2.0 (its
  two commits; mpv's one flush 1.0), the rings 0.06 — each a frame's own event.
- **Pictures' level of detail (DR-88)**, Content's `measure_picture_levels` (release) 12:16–12:20
  under the lock, quiet; sixteen large sources as 200 × 150 cards; 3 runs, median: a 4,000 × 3,000
  JPEG's version 88.9 ms by DCT scaling against 198.9 ms decoded whole; the Stage's picture memory
  4.00 → 19.75 MiB with one zoomed in 8 times → 4.00 MiB 5 s after it came back (before, 19.75 for
  good); 16 versions in 20 s of pan and zoom between 1 and 1.5, one sharper each.
- **Mesa's disk-cache threads (item 3):** one disk cache per Vulkan device, and Mesa 26.1.2 starts
  its queue's 4 threads (`disk$0`–`disk$3`) when the device is made, whatever is written (an idle
  proof run: 7 hits, 0 misses, 4 threads; the single-file and multi-file caches the same). They never
  wake at rest. Fewer only with `MESA_SHADER_CACHE_DISABLE=true` (0 threads), which costs the warm
  first frame 68 → 96 ms (DR-74's table: ANV's internal kernels come from it): kept. The proof's
  `program` scenario shows a second `disk$0`: its synthetic producer's own device.

**Round 11** (26 November; one output at 60 Hz, ANV of Mesa 26.1.2; three runs each, median; the
detail in DECISIONS.md DR-78–DR-81):
- **ANV's slabs (DR-79)**, `measure.sh slab` 20:39–20:45, quiet, `bins/stage-proof-dr78` with
  `ANV_DEBUG` empty against `no-slab`: H1's driver memory 37.45 → **20.16 MiB**, Stage CPU 0.667 →
  **0.585 ms** a frame, compose p50/p99 0.541/0.983 → 0.455/0.743 ms, record 0.256 → 0.138 ms,
  submit 0.106 → 0.118 ms; a program window alone 37.47 → 18.17 MiB, submit 0.091 → 0.098 ms.
  `MMAP_OFFSET` per execbuffer 4.1 → 0 after start-up (H1), 1.8 → 0 (H2).
- **The driver's compression (CCS)**, `measure.sh ccs` 21:16–21:20, quiet, `INTEL_DEBUG=noccs`
  process-wide: with 200 pictures the Stage's GPU memory 103.5 → 87.5 MiB, submit 0.250 → 0.108 ms,
  compose p50 0.361 → 0.197 ms, GPU p50 1.706 → 1.561 ms; H1 unchanged.
- **Host-written pictures (DR-81)**, `measure.sh pictures81` 21:38–21:47, quiet,
  `bins/stage-proof-dr81pre` against DR-79's binary: 200 × 256 px, GPU memory 103.5 → **93.5 MiB**,
  request to showing mean/max 92/155 → **15/34 ms**, the worker's CPU 0.369 → 0.413 ms a picture,
  compose p50/p99 0.335/0.675 → **0.201/0.504 ms**, submit 0.238 → 0.115 ms, GPU p50 1.614 →
  1.565 ms; 24 × 1024 px, request to showing 197/348 → **15.5/33 ms**, the worker 3.69 → 5.97 ms a
  picture, memory +2.4 MiB; on time 99.3–99.7 % in every variant.
- **The virtual clock (DR-78)**, 20:12–20:21, not under the lock, load 10–15 with ten idle-priority
  burners: the virtual `focus_with_follow` 20 of 20 three times (225 ms a run), DS-64's real-clock
  form 20 of 20 (610 ms), `virtual_gpu_null`'s two tests 20 of 20.

**Round 10: memory and start-up** (`measure.sh "memory startup"`, 26 November 17:56–18:06, quiet;
clean snapshots `bins/stage-proof-dr65` (old), `-dr67` (mid: the ledger and one driver, DR-66/67),
`-dr75` (new: the cuts and caches, DR-69–DR-74); one output, ANV of Mesa 26.1.2; three runs each,
median, spread under 2 %; `measure/mem76b-1126/`; DECISIONS.md DR-69's table and DR-74's have the
detail):

| Session | GPU MiB old / mid / new | Resident MiB old / mid / new |
| --- | --- | --- |
| H1 | 95.5 / 95.5 / **59.5** | 113.0 / 68.6 / **65.9** |
| H1 nested | 126.4 / 126.4 / **82.6** | 114.1 / 69.8 / **67.6** |
| Pictures | 195.3 / 187.3 / **141.2** | 115.4 / 70.4 / **68.1** |
| A program window alone | 101.1 / 101.1 / **65.1** | 146.8 / 99.0 / **96.4** |

Start-up, first frame flipped (old → new): cold 302 → 271 ms; our caches alone 161 → 96; the
driver's alone 125 → 83; a warm start (both) **132 → 68 ms** (the device 82 → 34 ms with one
driver; `Stage::new` 14.8 → 8.1 ms with the SPIR-V cache). What is left of H1's 59.5 MiB: the
driver's own 37.5 (the device's pools about 18, pipelines about 5, command buffers and descriptor
pools), the target 8, the atlas 4, the arena 3, staging 2, tables 1.6, free space in shared blocks
3.4. Not measured here: a terminal-and-editor session and lince-interface's start-up (next steps 1).

**Presses, and Live text quiet with the per-frame clocks** (`measure.sh "press livetext"`, 26
November 15:39–15:43, quiet by `wait-quiet` with the capped build slice on (two compiles at about
half a core), load 9.6 → 3.0, package 88–92 °C; clean snapshot of c46c08bb, `bins/stage-proof-dr65`,
against `-dr56`; 60 Hz, three runs each, median [range]; `measure/press65-1126/`):
- `press` (100 presses on the focus card at 10 Hz, each answered by Content's pressed look; the
  latency split's `button` class): every press traced and shown in every run. Headless, input to
  the flip p50 13.2 ms [11.6–14.5], p95 19.9 [19.0–22.5]; nested, to the host's latch p50 0.84 ms
  [0.20–2.13], p95 9.5 [9.5–9.6]. Compose p50 0.33 ms headless, 0.37 nested; Content's round trip
  p50 0.09 and 0.13 ms. (The keys of DS-23: 11.2 ms headless, 4.0 nested.) The JSON's own result
  fields of these runs read the per-input records, which only keys fill, and say 0: use
  `input_latency.button`; the scenario now derives them from it (after c46c08bb).
- `livetext` (Live text panned at zoom 1, the per-frame clocks of DR-53), DR-65's binary against
  DR-56's: on time 99.44 % [99.17–99.72] against 99.44 [98.61–100], late 2 [1–3] against 2 [0–5],
  longest late run 1 [1–1] against 1 [0–2], GPU p50 1.740 ms against 1.767, lead p50 9.18 against
  9.36 ms; the on-time frames start at 350 MHz requested, the late ones at 100 (RPS clocked down
  while awake: `05u` #41's floor, as before). Back to back GPU p50 1.654 against 1.662 ms. DR-65 does
  not touch a pan at zoom 1; the scene's text is the summary chunk's (the `--live-text` look), exact
  at zoom 1 only (DR-64's gap, next steps).

**The atlas over 50 rest zooms (DR-64)** (`atlas_null`'s ignored measurement, 26 November 15:28,
under the lock, one capped compile, load 5.2, package 96 °C; clean snapshot of 137d16cf,
`bins/atlas-null-dr64`; null host; 400 glyphs of 20 px in Live chunks rested at zooms 1.0–2.96;
bookkeeping counts, the same on a GPU; `measure/atlas64-1126/`): pages reach the budget of 6
(24 MiB) at rest 35 and stay there, entries stop at 2,288 KiB, 35 evictions by rest 50, every size's
54,831 images landed, none refused. With `atlas_evict = false` (the rule before): the same 6 pages,
entries growing 64 KiB a size to 3,248 KiB, and 17,113 glyph images refused after rest 35 (ladder or
curves). Run again with `nix develop .#interface -c target/next-render/bins/atlas-null-dr64
--ignored --nocapture measure_the_atlas` under the lock.

**Dormant cards' titles (DR-63)** (`titles_null`'s ignored measurement, 26 November 14:55–14:58,
quiet but for the capped build slice, load 2.6, package 96 °C; clean snapshot of fdaff08f,
`bins/titles-null-dr63`; null host 1920 × 1080 at 240 Hz; 1,000 titled cards of 200 × 60 at Summary,
Content building nothing; three runs, median [range]; `measure/titles63-1126/`): every stand-in
drawn 17.2 ms [15.9–18.3] after the spawn (the worker shapes 13.4 µs a title), the rasters landed
at 22.6 ms; the Stage's time in the stand-in work 3.4 ms in all [3.3–4.1], 3.4 µs a stand-in of 19
prims; sweeping across them at zoom 0.45, 234 µs [194–239] per list rebuild that re-makes about 160,
and 20.4 against 19.3 ms of Stage CPU over 2 s with proxies only. Run again with
`nix develop .#interface -c target/next-render/bins/titles-null-dr63 --ignored --nocapture measure_the_standins`
under the lock.

**The frame fence, the readiness wake (DR-60, DR-61)** (`measure.sh "programs-fence programs-held"`,
26 November 12:17–12:23, **quiet** (only capped compiles); clean snapshots `bins/stage-proof-pre60`
(c05f109c), `-dr60` (34e1ca86), `-dr61` (a0be67e7); a 480 × 270 program at its own pace, the canvas
idle, `--lean`, 60 Hz; three runs each, interleaved, median [range]; `measure/fence60-1126/`):

| Per program frame | pre60 | dr60 | dr60 with the sync-file switch | dr61 |
| --- | --- | --- | --- | --- |
| Stage CPU ms, headless | 0.278 [0.269–0.281] | **0.258** [0.240–0.278] | 0.270 | **0.248** [0.244–0.254] (vs 0.263 in its own dr60 runs) |
| Stage CPU ms, nested (callback-only commit after each buffer) | 0.382 [0.372–0.406] | **0.365** [0.346–0.373] | 0.372 | **0.357** [0.355–0.383] (vs 0.370) |
| Stage turns woken, headless / nested | 5.79 / 6.72 | 5.84 / 6.74 | 5.73 / 6.67 | **4.70 / 5.68** (readiness wakes 1.12 → 0.00) |
| Stage system calls (strace, headless `--lean`) | 31.8 | **26.5** | 30.7 | **25.6** |

System calls by kind (`measure/syscalls60-1126/`, `syscalls.sh`): ioctl 6.0 → 3.0 (the export's
wait, handle-to-fd and two resets and the deadline → `SYNCOBJ_EVENTFD` and `SYNCOBJ_QUERY`),
`epoll_ctl` 2.5 → 0.8 → 0.0, `close` 2.0 → 1.0. The rest of a frame's 25.6: `timerfd_settime` 11.4
(the watchdog's deadline, two per blocking turn: next steps), `epoll_pwait` 4.0, `read` 3.1,
`clock_gettime` 2.0, `ppoll` 1.1. Submit-to-complete p95 unchanged (0.9–1.0 ms); its p50 0.356 →
0.391 ms headless in one binary, the export's three ioctls no longer between the execbuffer and
`t_submitted`.

**The 30 Hz lock-in (DR-62)** (`pacing_null`, the null host showing frames at once while idle, a
full-screen window, 7.5 ms simulated GPU, buffers ready 1.5 ms after their commit; buffers presented
in the last second of 4 s, three runs each): with the rules before (`LINCE_STAGE_CALLBACK_PHASE=late`)
a client that skips one callback then draws on every done 3/30/30, a Firefox-like client 29/7/30,
the same with two late frames at the start 30/31/30, with buffers ready at commit 30/26/30; with
DR-62 57, 60, 59, 60. On Firefox (the Program's `r9-kiosk`, 3 runs nested at 60 Hz): no lock-in,
1.15 % dropped inside lince-interface against 14.9 % in Niri's own fullscreen path, done→buffer gap p50
1.7 ms, dones and buffers 60 a second (DR-62's entry has the rest).

**Wake coalescing (DR-59)** (`measure.sh programs-wakes`, 26 November 10:34–10:42, **quiet**;
nested, a program with a callback-only commit after each buffer, `--lean`; `bins/stage-proof-dr58`
against `-dr59`; three runs each, interleaved, median; `measure/wakes59-1126/`, `wakes.py`): per
program frame the Stage woken 8.6 → 6.9 times (by the host 4.4 → 2.4), the tap and seat threads
2.0 each → gone, the watchdog 2.1 → 0, the present thread 1.0 → 1.0; readers' wake-ups per parent
event 3.47 → 0.99; the Stage, present, tap and seat threads' CPU 0.665 → 0.576 ms a frame (the
Stage's own 0.380 → 0.409: it now reads). With 500 parent events a second and the canvas panned for
30 s (the stall check): the present thread's acquisitions p50 7 → 7 µs, p99 52 → 59, max 80 → 111;
frames on time 100 % both; the four threads 1.267 → 0.886 ms a frame. DECISIONS.md DR-59 has the
table.

**The fast path (DR-58)** (`measure.sh programs-fast`, 26 November 09:52–09:57, **not quiet**: an
`engine` compile in the capped build slice; one 480 × 270 program at its own pace, the canvas idle,
60 Hz; `bins/stage-proof-dr57` against `-dr58`; three runs each, interleaved, median [range];
`measure/fast58-1126/`, `python3 crates/stage/scripts/wakes.py` for the wake-ups):

| Program-only frame | Stage CPU ms per program frame | compose CPU p50 | stage and record | submit | GPU p50 ms |
| --- | --- | --- | --- | --- | --- |
| DR-57, headless | 0.322 [0.305–0.370] | 0.182 | 0.077 | 0.095 | 0.106 |
| DR-58, headless | **0.262** [0.254–0.321] | 0.125 | **0.017** | 0.095 | 0.106 |
| DR-58, fast path off | 0.319 [0.307–0.363] | 0.180 | 0.076 | 0.097 | 0.105 |
| DR-58, `--lean` (as lince-interface) | **0.243** [0.242–0.285] | 0.114 | 0.016 | 0.087 | 0.102 |
| DR-57, nested, callback-only commit after each buffer | 0.426 [0.425–0.445] | 0.184 | 0.071 | 0.099 | 0.112 |
| DR-58, the same | **0.371** [0.368–0.396] | 0.129 | 0.016 | 0.097 | 0.112 |

Nested, per program frame: the Stage woken 8.8 times (the host 4.5), the present thread 1.0, the
tap 2.0, the seat 2.0, the watchdog 2.1 (126 a second); the Stage, present, tap and seat threads
0.695 → 0.639 ms of CPU. What remains of a program frame's compose is the submission (0.095 ms:
`vkQueueSubmit2` and the fence's sync file, the kernel's). Next: the wake coalescing (DR-59).

**A program-only frame after DR-57, and what wakes the Stage** (`measure.sh programs-fast`, 26
November 08:31–08:34, **quiet**, the guarded builds capped to one core, package 49–91 °C, CPU at
~1.05 GHz; one 480 × 270 program at its own pace, the canvas idle, 60 Hz; `bins/stage-proof-dr56`
against `-dr57`; three runs each, interleaved, median [range]; `measure/fast57-1126/`):

| Program-only frame | Stage CPU ms per program frame | compose CPU p50 | stage and record | submit | GPU p50 ms | Stage turns woken per frame |
| --- | --- | --- | --- | --- | --- | --- |
| before DR-57, headless | 0.314 [0.303–0.330] | 0.181 | 0.083 | 0.088 | 0.1125 | — |
| DR-57, headless | 0.292 [0.290–0.298] | 0.167 | 0.068 | 0.089 | 0.1033 | ~4.9 (timer, host flip, fence, buffer ready, ring) |
| DR-57, a callback-only commit after each buffer, headless | 0.290 [0.280–0.293] | 0.166 | 0.067 | 0.085 | 0.1034 | ~4.9 |
| the same on the nested host (a window in Niri) | 0.428 [0.427–0.433] | 0.181 | 0.071 | 0.096 | 0.1116 | ~7.4 (host 3.8) |

Wake-up counts are whole-run totals over ~730 frames (`totals.stage_counters`). Nested, the host
wakes the Stage ~3.8 times a frame (the present thread's `Queued` and `Acquired`, the tap's
`Latched` and `Presented`, winit), against once headless; inside lince-interface the Program measured
~9.7 wake-ups and 0.87 ms of Stage CPU per Firefox frame (two commits a frame through the real
protocol). Next steps, item 1.

**The program frame's profile** (perf on the Stage thread, `bins/stage-proof-dr56`, user space,
`program --one-output`, not quiet; `prof/pp56/`): Stage logic ~15 % of the thread's CPU; ANV's
recording ~23 % (BeginCommandBuffer and reset 5.8 %, the table copy as a BLORP blit 7.0 %, indirect
draws 8.0 %, `begin_pass` 1.9 %); `vkQueueSubmit2` ~7.5 %.

**Live text with DR-51, twice, not quiet** (`measure.sh "livetext images"` 06:22–06:26 and
`"livetext programs-prof"` 07:26–07:30, 26 November; lince-interface's compiles ran through both, the
GPU at times PL4-throttled; `bins/stage-proof-dr50` against `-dr52` / `-dr56`; three runs each,
median [range]; `measure/lt52-1126/`, `measure/lt56-1126/`): before, on time 99.44 % [97.78–100],
longest late run up to 3, lead p50 ~9.2 ms; after, 100 % [99.44–100], longest late run at most 1,
lead p50 ~9.0 ms. The per-frame clocks (DR-53): on-time frames start at 350 MHz requested and run
at 350; the only late frames started at 100 MHz requested (RPS had clocked down while awake) —
`05u` #41's floor. Pictures rows (`images`): 128 of 200 pictures drawn at zoom 0.42 and landed,
99.78 % on time, GPU p50 1.60 ms.

**The mixed suite, first taken, and Live text exact at rest** (`measure.sh "livetext suite-mix"`,
26 November 05:28–05:42, **quiet**, load 2.0 → 0.6, package 82 → 95 °C, headless 1920×1080 at
60 Hz, measured runs in the CPU-weight-1000 scope, `bins/stage-proof-dr50` (and `-dr49` for the
before rows), three runs each, median [range]; `target/next-render/measure/mix-1126/`):

| Workload | On time | Late (longest run) | GPU p50 / p95 ms | Stage CPU ms per frame | Back to back |
| --- | --- | --- | --- | --- | --- |
| Live text panned at zoom 1, before DR-50 (curves) | 95.0 % [94.2–96.7] | 12–21 (2) | 3.055 / 3.40 | 0.76 | 291 fps, GPU p50 2.69 |
| Live text panned at zoom 1, DR-50 (exact) | 95.8 % [95.0–96.7] | 12–18 (4) | **1.726** / 4.36 | 0.71 | 322 fps, GPU p50 2.23 |
| H1 with three program windows at their own pace | 98.4 % [94.0–99.6] | 2–27 (2) | 2.39 / 6.58 | 0.90 | 261 fps, GPU p50 2.74 |
| H1 beside one program slow on the GPU | 99.1 % [87.2–99.7] | 2–58 (2) | 0.70 / 0.78 | 0.91 | — |
| H2 (the 60 s fly-through, no splats yet) | 99.4 % [99.3–99.7] | 2–4 (1) | 4.53 / 7.28 | 0.41 (compose) | 311 fps, GPU p50 2.41 |
| Many pictures (200 × 256 px at zoom 0.42) | — | — | — | — | failed: waited for 200 pictures, 128 are shown |

Every late frame was the GPU's (`late_by_reason`): at 60 Hz the GPU runs at its lowest clocks
and the lead does not cover its slowest frames (design issue 9). The pictures rows failed in the
scenario, not the Stage: a card asks for its picture when it is first drawn, and at zoom 0.42 the
view draws 128 of the 200. `pictures_landed` now waits for the count to stop growing (run
`images` again, next steps).

**Text ensured once per item update (DR-49)** (26 November 04:51–04:57, **quiet**, load 4.1 →
1.8; `text_ensure_null` release, null host; Stage CPU µs per transaction, three runs each round
robin, median [range]; `measure/ensure-1126/`): Markdown, 40 paragraphs, 1 replaced 14.1 → 4.7,
10 replaced 105.2 → 9.1; a terminal take of 60 rows listing their glyphs 488.9 → 24.5, and with
Content's C-95 37.9 → 14.2. Run again with
`target/next-render/bins/text-ensure-{before,after} --ignored --nocapture measure_the_text_ensure`.

**Start-up and the 2D suite** (`measure.sh "startup suite-2d"`, 26 November 03:32–03:40, **not
quiet** (no 30 s without a compiler in 5 minutes), load 4.9 → 0.8, package 99 → 88 °C, headless
1920×1080 at 60 Hz, binary `bins/stage-proof-dr44b`; three runs each, median [range]; results in
`target/next-render/measure/suite2-1126/`, summarised by `python3 crates/stage/scripts/summarize.py`):

| Start-up, one output | First frame flipped ms | Stage::new ms | Device ms | Every summary shown ms |
| --- | --- | --- | --- | --- |
| cold (no driver cache, no pipeline cache) | 289 | 148 | 105 | 739 |
| our pipeline cache only (`ours`) | 153 | 13 | 103 | 604 |
| the driver's cache only (`mesa`) | 120 | 15 | 69 | 570 |
| both warm | 120 | 14 | 69 | 570 |

| 2D workload at 60 Hz | On time | Late (longest run) | GPU p50 / p95 ms | Stage CPU ms per frame |
| --- | --- | --- | --- | --- |
| H1 (1,000 cards, 2,000 links moving) | 94.9 % [94.2–97.6] | 23 (2) | 2.26 / 6.00 | 0.60 |
| pan (pointer at 500 Hz) | 98.0 % [97.8–100] | 9 (3) | 1.67 / 3.99 | 0.68 |
| text-dense pan (zoom 0.42) | 95.3 % [95.1–100] | 21 (2) | 2.50 / 3.05 | 0.50 |
| typing | — | — | — | input to scan-out p50 0.71 periods |
| back to back (unpaced) | H1 2.91 ms GPU p50, pan 2.19, text 2.81 | | | |

Not quiet (compiles at 4.9 load and the package at 99 °C at the start): the late frames of H1 and
the text pan are the GPU's at this load; earlier quiet H1 runs were 98.3 % (DR-30). The wheel-zoom
rows' on-time share counts its sparse frames against every vblank and is not comparable.

**A program-only frame after DR-44** (`measure.sh programs-load`, 26 November 02:30–02:34, **not
quiet** (no 30 s without a compiler in 5 minutes), load 4.3 → 1.1, package 97 → 74 °C, headless
1920×1080 at 60 Hz, CPU-weight-1000 scope; three runs each, interleaved, median [range]; results in
`target/next-render/measure/cull-1126/`):

| One 480×270 program, canvas idle (H1 below) | GPU p50 ms alone / beside H1 unpaced | GPU p95 | Fragments | Stage CPU ms per program frame |
| --- | --- | --- | --- | --- |
| before DR-40 (`bins/stage-proof-dr37`) | 0.403 [0.335–0.408] / 0.416 [0.387–0.468] | 1.15 / 0.77 | 437 K | 0.465 |
| DR-40 refined (`dr42`) | 0.355 [0.354–1.2] / 0.508 [0.426–0.509] | 1.21 / 0.84 | 302 K | 0.438 |
| DR-44, culling alone (`dr44`) | **0.115** [0.115–0.123] / **0.160** [0.135–0.200] | 0.39 / 0.26 | 131 K | 0.479 |

The window's quad alone (129.6 K px); the target of the coordinator (below 0.33 ms) is met. The
culling's CPU (+0.04 ms over H1's 3,000 stream instances) led to the filter starting at the
covering window (`dr44b`), measured in a second hold (02:46–02:54, **not quiet**: compiles at the
start, load 6.9 → 1.4, package 98 → 80 °C; `measure/cullb-1126/`):

| | GPU p50 ms alone / loaded | Stage CPU ms per program frame alone / loaded | CPU at 1 / 10 / 50 windows | GPU p50 / p95 at 1–50 windows |
| --- | --- | --- | --- | --- |
| before DR-40 (`dr37`) | 0.394 / 0.426 | 0.460 / 0.392 | | |
| DR-40 refined (`dr42`) | | | 0.436 / 0.442 / 0.489 | 0.352–0.360 / 1.19–1.24 |
| DR-44, culling alone (`dr44`) | 0.135 / 0.160 | 0.462 / 0.389 | | |
| DR-44 with the filter's start (`dr44b`) | 0.139 / 0.160 | **0.343 / 0.294** | **0.291 / 0.302 / 0.414** | 0.113–0.140 / 0.19–0.47 |

**DR-40's refinement, and DR-36/DR-39 by window count** (`measure.sh programs-load statics`, 26
November 01:37–01:47, **quiet** (no compiler for 30 s), headless 1920×1080 at 60 Hz, measured runs
in the CPU-weight-1000 scope, load 6.7 → 0.5, package 81–86 °C, the GPU at 350 MHz requested;
three runs each, interleaved, median [range]; results in `target/next-render/measure/plst-1126/`):

| One 480×270 program, canvas idle (H1 below) | GPU p50 ms alone / beside H1 unpaced | GPU p95 | Fragments | Late per 10 s (loaded) |
| --- | --- | --- | --- | --- |
| before DR-40 (`bins/stage-proof-dr37`) | 0.331 [0.329–0.332] / 0.391 [0.378–0.457] | 1.13 / 0.77 | 437 K | 1 [1–4] |
| DR-40 first (`dr41`) | 0.708 / 0.833 | 2.42 / 1.64 | 145 K | 3 [2–3] |
| DR-40 refined (178e9ebe, `dr42`) | 0.353 [0.349–0.355] / 0.435 [0.381–0.496] | 1.18 / 0.82 | 302 K | 1 [1–2] |

| Stage CPU ms per program frame at 1 / 10 / 50 windows | 5535fcc6 | DR-36 (7a2aa493) | 178e9ebe |
| --- | --- | --- | --- |
| CPU | 0.441 / 0.452 / 0.511 | 0.446 / 0.447 / 0.504 | 0.433 / 0.427 / 0.469 |
| GPU p95 ms | 1.14 / 1.14 / 1.16 | 1.14 / 1.14 / 1.16 | 0.48 / 0.52 / 0.51 |
| fence p95 ms | 1.71 / 1.72 / 1.73 | 1.72 / 1.68 / 1.74 | 0.85 / 1.01 / 0.94 |

All at 60 fps with 0–1 late. The refinement removes the first version's vertex cost (the arrows'
stream drawn per piece of the ring), but a program-only frame is no cheaper than before DR-40:
the stream lies below the window, so what lies below is drawn once over the whole damage
(next steps).

**Programs at their own pace, frame callbacks at the flip against with the frame (DR-37)**
(`measure.sh programs-ab`, 26 November 00:20–00:34, headless 1920×1080 at 60 Hz beside the H1
scene, one binary with all of DR-37–DR-41 but DR-40's refinement; three runs each, interleaved,
median [range]; **not quiet**: other workstreams' compiles at 7.5 cores, load 8–12, so the panning
figures carry the Stage's own late frames under that load; runs before the CPU-weight scope):

| Program | At the flip: fps, late per 10 s | With the frame: fps, late per 10 s |
| --- | --- | --- |
| draws 13 ms after its callback, canvas panning | 29.6 [29.5–29.7], 295 | 59.9 [59.5–60.0], 1 [0–5] |
| draws 8 ms after, panning | 36.1 [35.7–41.2], 240 | 59.0 [58.9–59.0], 10 (the Stage's own) |
| fast, canvas idle | 59.9 [59.8–60.0], 1 [0–2] | 59.9 [59.8–60.0], 1 [0–2] |
| fast, panning | 59.0, 10 (the Stage's own) | 59.0, 11 (the Stage's own) |
| three programs, panning | 59.0, 10 | 59.4, 6 |

Commit-to-shown p50 16.2 → 21.3 ms (the lead, DR-37's known cost). A program-only frame drew
437 K fragments before DR-40 and 145 K after it, but its GPU p50 rose from 0.33 to 0.71 ms (one run
each, `programs-load` rep 1): the streams below the window were drawn once per piece of the ring;
fixed in DR-40's refinement (streams once, exact damage for opaque windows), to be measured.

**H1 at 60 Hz, before and after DR-30** (`measure.sh h1ab2`, 25 November 20:12–20:16, quiet,
one output 1920×1080, three runs each interleaved, median [range]; CPU 3.0–3.4 GHz, package
87–100 °C, the GPU at 350–650 MHz when awake):

| | On time | Late (longest run) | GPU p50 ms | GPU p95 ms | Fragments | Unpaced fps | Unpaced GPU p50 ms |
| --- | --- | --- | --- | --- | --- | --- | --- |
| edge split (DR-28) | 98.3 % [98.0–98.7] | 5 (1) | 1.47 [1.43–1.67] | 3.50 | 5.10 M | 336 | 1.17 |
| + class pipelines, half-pixel shafts (DR-30) | 98.3 % [98.0–98.3] | 5 (1) | 1.43 [1.43–1.43] | 3.24 | 4.92 M | 339 | 1.10 |

The vertex stage alone (one-pixel scissor, unpaced): GPU p50 0.44 ms of 1.10. The background alone
(no cards, panned, unpaced): 0.36 ms, the same with or without the grid's lines — its fill is a
third of H1's frame.

**H1's profile and the first changes** (`measure.sh h1prof`, `h1ab`, 19:19 and 19:46, three runs;
the 19:19 batch was not quiet: another workstream's clippy at 100 % of a core): 5.95 M fragments per
frame on 2.07 Mpx before; arrows 1.9 M and 0.53 ms of 2.7 ms (at 350 MHz), labels 0.87 M and
0.5 ms. Arrows as shaft and head and glyphs culled first (DR-28): 5.10 M fragments, GPU p50
2.66 → 2.48 ms [2.45–2.49] at the same clock. ANV: the flat vertex stage went from 2,404
instructions with 38 spills and 79 fills to 1,991 with none; the edge pipeline's vertex stage is
509 instructions and its fragment stage 46; the proxies' 550 and 125.

**H1 by refresh rate** (`measure.sh hz`, 19:49–19:52, three runs, two outputs, edge-split binary):
60 Hz 97.5 % on time [96.8–97.5], never two late in a row; 120 Hz 89.3 % [86.0–90.8], at most 3 in a
row; 144 Hz 69.1 % [67.5–75.4]. Every late frame is the GPU's: the GPU runs at 350 MHz when awake
at these duties (H1's frame is 0.84 ms at its full clock in the best unpaced run), and the lead is
capped at the period less 1 ms. Unpaced 316 fps [275–384]. (The owner has set 120 Hz aside.)

**H2 with the GPU-aware latch (DR-23)** (25 November 18:22–18:26, three runs of the 60 s path,
headless 1920×1080 at 60 Hz, full scene without splats or shadows): 99.5 % on time [0.5], 8 late,
all GPU, never two in a row; GPU p50 3.69 ms, p99 9.27; Stage compose p50 0.41 ms; lead p50
12.3 ms. Earlier H2 figures (the hang fix, DR-22) and earlier rounds' are in `DECISIONS.md`.

### Uncommitted

Nothing of render's (end of round 12: every change committed, the last fc76fd71 and this
hand-off). In render's files, the 3D workstream's agreed hunks: its F5 line in
`stage/compose.rs` (`self.effect_slice_after_frame(o, t_committed);` after the frame's fence
registration, agreed round 11), committed with its scheduler; DW-11 (9341ae95) gave
`DrawList::build` a `stage_row` lookup and `Surfaces::alloc_slot`/`release_slot`; DR-63 gave it a
third, `standin`. Render's own target directory holds `lnext/` (lince-interface's build for the nested
measurements, about 8 GB): delete it when no lince-interface build of render's is needed.

### Next steps, in order

Done since round 7: the program frame's fast path (DR-57, DR-58), the wake coalescing (DR-59), the
frame fence's timeline (DR-60), no readiness wake (DR-61), callbacks at the output's phase (DR-62);
buffer-object sub-allocation set aside (5 of 26 buffer objects are the Stage's, about 3 µs); the
watchdog's deadline churn kept (11 `timerfd_settime` a frame, 0.85 µs a pair, against one to three
cross-core watchdog wakes; DR-59); dormant cards' titles (DR-63); exact-set eviction (DR-64) and the
settle frame after a zoom (DR-65). The queue now:

Round 10: the memory audit and its cuts (DR-66, DR-67, DR-69–DR-73), the hidden-row damage
(DR-68), the start-up caches (DR-74), Live chunks for the proof's Live text (DR-75), pre-faulted
new memory (DR-76). Round 11 (this agent): the virtual clock (DR-77, DR-78, and `focus_with_follow`
under main's one-off), ANV without slabs (DR-79: the per-submit mmaps and 17 MiB of the driver's
pools), the World's ring on a worker (70ac0fdd), F5's slices (DR-80), host-written pictures
(DR-81: the private buffer objects and the 64 KiB alignment). The 3D world's growth now goes to the
3D agent's worker (its DW-26).

Round 12 (this agent): opaque alpha buffers on overlay planes and their composed look (DR-84),
`planes_null` on the virtual clock, seeded arcs and the H2 proof's statics (DR-85), windows drawing at
the display's rate on overlay planes (DR-86), the wake attribution, winit's notifier thread (DR-87),
pictures' level of detail (DR-88), Mesa's disk-cache threads explained and kept. The virtual clock's
stepped test flake was fixed by shell's DS-82. The queue now:

1. **The owner's real Park session**: with mpv or a game
   (a window declaring video or game, or drawing at the display's rate) the record should show
   `with overlays` above 0 on its output and the Stage's `overlay_frames` rising with the program's
   frames; a full-screen opaque window `direct scan-out` above 0. What it shows decides the next plane
   work (formats the planes refuse, flips the host refuses).
2. **Overlay planes' leftovers:** a headless host with planes, so the skipped-command GPU path of a
   composed frame that leaves windows out runs on lavapipe with GPU-assisted validation; the overlay
   planes' formats in the program's dmabuf feedback (a scan-out tranche per overlay, so a decoder can
   allocate what a plane takes); YUV buffers (the Stage samples RGB only).
3. **The wake-ups left per program frame** (DR-87's table): each is a frame's own event. The fence's
   could go only if completions were handled lazily with the GPU's own timestamps feeding the lead
   (D-47, DR-51): a design change, measured first. On the KMS host the parent's two become one flip.
   **From the Media workstream (28 November; main's note for render's next round):** a playing
   stream wakes the Stage five times a video frame (the GPU's headless host, under the lock:
   5.0 a frame at 24–30 frames a second, 4.0 at 60, 0.4 ms of Stage CPU a frame in all;
   `crates/av/DECISIONS.md`, "Slice 2"). Two of the five are one need. `stage/media.rs`
   `media_arm` cannot ask for "a frame for vblank V": for a frame due after the next vblank it
   asks for a wake one refresh before V (`media_wake_at` → `FrameClock::request_wake`,
   `set_timer`), and when that timer fires (`timed_wake` → `media_wake` → `media_arm`) it
   damages the slot's chunks (`damage_image_slot`), which arms the output's latch for V: two
   timer wake-ups. A frame clock that took damage for a named vblank (arm V's latch at once,
   compose nothing before it) would make them one; that is in `present/clock.rs` and
   `stage/windows.rs`, render's files. (The count is measured; which wake-up is which is read
   from the code, not traced.)
4. **Pictures:** measure DR-88 inside lince-interface (the Program's images phase) and in a 3D workspace
   with pictures on faces; a picture's first version before its node is laid out still waits for
   the layout.
5. **Kind icons for dormant stand-ins: deferred** (main, round 11): nothing produces
   `Summary.icon` and the design names no icon set; an icon set is the owner's design question.
   Should it come: the hand-over is through the wire (`SpawnRow`, `ShellRequest::SetSummary`) and
   shell's `cards.rs`/`placements.rs`, then `stage/titles.rs` draws it. Also from DR-63: a gesture
   resize does not re-encode the proxy stream (`selected_resized` in shell's `select.rs`).
6. **The older list:** D6's zoom bucket in `WindowOutputs` (DR-48); the background fill; the clock
   items; FB_DAMAGE_CLIPS from the frame's damage; the open list (Unsupported-buffer notice, thumb
   chains below 0.5×, 15 Hz callbacks below 0.25×, the `round` batch once CAP_SYS_NICE is granted, a
   capture view's exact context, rings in spatial views); lince-interface's start-up and a
   terminal-and-editor session's memory (`LINCE_STAGE_MEMORY_REPORT`, `scripts/memory.py`).

Before-and-after runs use the kept binaries in `target/next-render/bins/` (5535fcc6, 7a2aa493,
dr37, dr41, dr42, dr44, dr44b, dr49, dr50, dr51 (a tree build), dr52, dr56, dr57 (clean snapshots
of 90d39ccd, f1d69966, 6f0033b8); `text-ensure-{before,after}`; `titles-null-dr63` and
`atlas-null-dr64` (the measurements' test binaries, snapshots of fdaff08f and 137d16cf; run them
inside `nix develop`, they link the shell's libraries); `stage-proof-dr65` (c46c08bb),
`stage-proof-dr67` (6308f4e7), `stage-proof-dr75` (0e005aef), `stage-proof-dr78` (d8e271c8),
`stage-proof-dr81pre` (851069f9 with DR-81's change, before its commit), `stage-proof-r12a`/`-r12b` and
`lince-interface-r12a`/`-r12b` (a235d138, and the same with DR-87; lince-interface stripped, built as
`build-measure.sh` does, its own data directory in `INTERFACE_DATA`); each with its record, by
`scripts/keep-bin.sh <binary> <name>`, `SNAPSHOT=<rev>` for a snapshot build). A snapshot is a
`git archive <rev> -- Cargo.toml Cargo.lock rust-toolchain.toml .cargo clippy.toml flake.nix
flake.lock crates institute/assets/fonts/Lato` extracted under
`/home/user/.claude/jobs/c9fcd6a7/tmp/snap-render/<rev>/` (never under `target/`), its files
touched, built with `nix develop` from the repository and `--manifest-path <snapshot>/Cargo.toml`
into `target/next-render`; delete its source once nothing builds from it. Real-GPU test binaries
run with the hang watcher through `target/next-render/prof/test-watched.sh <prefix> <binary>` or
`tools/hang-watch.sh <binary> --test-threads 1`. GPU paths go through `bash
crates/stage/scripts/lavapipe.sh proof|test …` (under `tools/run-guarded.sh`; the script is not
executable, so through `bash`) first. Test binaries now land in
`target/next-render/<profile>/build/lince-stage/<hash>/out/` (`cargo test --no-run` prints the
path), and a snapshot build of the same commit writes the same path.

### Known issues

- **Null suites that time real frames flake at a load of about 15** (26 November): `workspaces_null`,
  `input_null`'s focus slide, `frames_null`'s occluded terminal and shell's watchdog unit test each
  failed once and passed on rerun (`workspaces_null` fails as often with DR-62's switch off). The
  guards run tests at idle priority, so a loaded machine can stall the Stage thread for 100 ms and
  more (`pacing_null`'s trace showed a flip handled that late). `pacing_null` takes the best of three
  runs for that reason; the others assume wall-clock timing a loaded machine breaks (shell's to look
  at when it next touches them).
- strace makes the `program` scenario with callback-only commits too slow to count (frames do not
  grow with the run's length; nested, Content misses bring-up): `syscalls.sh` counts headless
  `--lean` runs without them.
- At 120 Hz and above, H1 misses 10–30 % on this GPU (figures above); cheaper frames, a raised GPU
  priority (CAP_SYS_NICE) or adaptive two-frame pipelining (+1 period of latency) are the options
  if the owner returns to it.
- **Known cost of DR-23:** a spatial view's lead is about 12.3 ms in H2 (it was about 8).
- A spatial view's layer is sized at first use and not remade when its view is resized.
- The floor proxy of the H2 room is coplanar with the ground plane (z = 0) (World's).
- `tools/wait-quiet.sh` counted only `rustc` until the coordinator's fix of 25 November evening.
- `surfaces_gpu` needs a DRM device node, so it fails on lavapipe by design. (`partial_redraw`'s
  count of 5 partial frames of 6 is fixed, 92a63e53: its first key could come with Content's
  answer to the focus and bring-up's last patches, over the damage's rectangle limit, and was drawn
  whole by design; an uncounted key now goes first.)
- Selection rings are not drawn in spatial views (culled in the vertex stage, DR-56).
- A capture view draws Live text with no exact context (`stage/capture.rs` sets NONE): curves.
- The `program` scenario's debug binary on lavapipe stops at bring-up ("content did not arrive":
  Content is too slow in debug there); use release binaries on lavapipe.
- **One stall of the proof's stand-in Content** (26 November 22:0x, once in 22 runs; fixed by
  DR-83: the stand-in parked while its transaction ring to the Stage held a spill). Binary `target/next-render/bins/stage-proof-trace-dr81` (a clean snapshot
  of 8aca11af plus the bring-up trace, later 78dcd776); `LINCE_STAGE_HOST_COPY=off
  LINCE_PROOF_TRACE_BRING_UP=1 stage-proof images --seconds 2 --one-output` (200 pictures of 256 px);
  output and trace in `target/next-render/measure/stall-1126/tr-off.{json,err}`. The trace: demand
  360 summaries from 54 ms; 12 summaries by 250 ms, then one jump to 192 at 475 ms (a transaction of
  about 180), and none after; 76 pictures asked for and all 76 landed by 669 ms; text quiet and the
  outputs idle at 675 ms; nothing more until the 60 s timeout ("content did not arrive: 192
  summaries for 360 demanded"). It did not recur in 12 more runs of the same scenario.
- **Timing tests on the virtual clock** (DR-78): step with `StageHandle::step_clock`, never advance
  the clock from the test thread while the Stage may be in a turn (a probe is answered mid-turn); a
  test that advances it directly (to test a jump) gets up to four repeat turns at the same time from
  the next step, not exactness.
- `measure.sh`: never put an apostrophe in a `${VAR:?message}` (round 12: one swallowed the
  `programs-interface` batch's set-up up to the next quote, and the first hold measured nothing).
- Measured binaries from before DR-79 run with ANV's slabs unless given `ANV_DEBUG=no-slab`; from
  DR-79 the proof sets it itself (`ANV_DEBUG=` with no value keeps the slabs, for before-and-after
  runs).

## The 3D workstream (`world`, from 26 November)

**Made in the 3D workstream's files by the Program under main's one-off (round 12, 28 November):**
`stage/spatial/install.rs` — `Stage::world_material(workspace, material) -> Option<(usize, u16)>`,
read-only: the World of a spatial workspace and the slot of its material by the record's pid, for
`show_effect_on_material` and `hide_material_effect` (F5's albedo rule, the Program's P-85). `None`
for a workspace without a World, for one shown flat (its World kept for the way back), and for a
material it does not have. A removed material's slot is the next material's: the Program asks
again after every change of the workspace's records and hides an effect whose material is gone
before anything else is shown. Tests: the Program's
`world3d::tests::a_mesh_effect_shows_as_its_cards_material_and_never_on_the_one_that_takes_its_slot`
(null Stage). With it, `lince-world`'s `WorldSync::material_slot`.

**Made in the 3D workstream's files by render under main's one-off (round 12, 27 November):**
`stage/spatial.rs` — a face's `UiEvent::Demand` carries the scale it is shown at (the projected
logical px per logical px of its content, in eighth octaves, 1/8 to 8: `Spatial::row_scale`), sent
in `spatial_faces` at the camera's rest when it changed, never during a flight; level changes carry
the last one sent (before: `scale: 1.0` always). Content decodes a face's pictures and measures
drags on it with it (render's DR-88). Test: `tests/spatial_demand_null.rs`.

**Made in the 3D workstream's files by Stage · shell under main's one-off (round 10, 27 November):**
`stage/spatial/effect.rs` — `show_effect`, `set_effect_source` and `show_effect_on_material` take
`report: Option<(effect, revision)>` (the Program's record and `source_revision` of the source);
`EffectView::report`; `ProgramState::Failed(findings)`; `effect_reports(program)` after a check lands
and after a show or an edit, sending `UiEvent::EffectChecked` through shell's `Stage::effect_checked`
(DS-83). Callers updated with `None`: `spatial/install.rs`, render's `proof/flat_splats.rs` and
`proof/h2_fly.rs`, `tests/world_gpu.rs`, `tests/spatial_effect_null.rs` (and a test there,
`content_hears_the_check_of_each_effect_the_program_named`).

**Paths:** `src/stage/spatial.rs` and `src/stage/spatial/` (`camera.rs` the controller, `pick.rs`
picking, `install.rs` records Worlds, `flat.rs` flat clouds, `memory.rs` the memory worker,
`effect.rs` F5's effects), `src/gpu/world.rs` and `src/gpu/world/` (`effect.rs` F5's GPU side),
`src/proof/flat_splats.rs`, `src/proof/h2_fly.rs`, `tests/world_gpu.rs`, `tests/spatial_*`, and the
world's shaders (`crates/world/shaders`). The rest of the Stage's GPU code is render's; edits there are exact and
agreed through main (`07` §2). Decisions DW-1… in [`DECISIONS.md`](DECISIONS.md); the World crate's
own state and its next steps are in `crates/world/HANDOFF.md`.

**Made in render's and shared files, with the coordinator's approval (26 November):**
`gpu/frame.rs` `WorldRecorder` and `FrameEncoder::world_recorder` (what the world passes record
with, outside any pass); `stage/compose.rs` OverBlit after the faces in the spatial branch;
`stage/mod.rs` `has_mail` and `on_mail` hear the splat worker; `proof/h2.rs` gives the Stage the
fixture's cloud (`add_splats`); `proof/scenarios.rs` `h2` builds the design's 1.5 M-splat cloud.
**Round 5 (main's one-offs):** shell's `stage/input.rs` — `follow_row` gives a spatial view to the
controller's dock (2e992506), `hit_with` sends a spatial view to the 3D pick and `hit_content` is
the per-content dispatch extracted from `hit_in_view` (53a69fa3); render's `proof/mod.rs` and
`proof/scenarios.rs` — the `h2-fly` module line and dispatch arm (2e992506). **Round 8 (render's
OK):** `stage/compose.rs` — `self.effect_slice_after_frame(o, t_committed);` right after the frame's
fence is registered (043f6365); render's `gpu/frame.rs` lets a CPU device begin a slice, waited for at
its submission (851069f9, for lavapipe).

### What is built

| Area | Where | State |
| --- | --- | --- |
| Splats in the `over` pass: the cut and sort on a `splats` worker (one job per view and cloud, results wake the Stage), residency and the splat arena, colour at tier 0 and at rest, one order buffer per view and cloud, the pass at `s · over_scale` testing the layer's depth, OverBlit after the faces, the governor's U11 terms | `stage/spatial.rs`, `gpu/world.rs`, `world/shaders/splat.wgsl` | built; `world_gpu` (a splat in the open, one behind a box) and `spatial_gpu` pass on lavapipe with GPU-assisted validation; H2 with the 1.5 M cloud on lavapipe (still and flying) clean; measured below; DW-1 |
| Shadow maps: plans per frame, a map redrawn when it no longer serves its plan (one a frame in motion), a lagging map read where it was drawn, taps by tier | `stage/spatial.rs`, `gpu/world.rs` | built; lavapipe as above; measured below; DW-2 |
| A cloud in a flat view (`Stage::show_splats_flat`): a cached image refreshed in tiles on the worker's cut (stale on a steady new scale or when the view leaves the region), drawn at its placement's stacking rank since DW-11 (a Surface prim at the cloud's row) | `stage/spatial/flat.rs`, `gpu/world/flat.rs`, `proof/flat_splats.rs` | built; `world_gpu` (the image where the cloud lies; a pan moves it with no refresh) and the `flat-splats` scenario on lavapipe with GPU-assisted validation; measured below; DW-3 |
| A resized spatial view gets a layer of its size; the old one and the order buffers naming its depth retired past their frames | `stage/spatial.rs` | built; DW-4 |
| A flip handled after the next vblank's latch still gets that vblank while the frame fits; the queue rule takes the GPU estimate capped like the lead (H2's frameless vblanks) | render's `present/clock.rs` (agreed, 76a87016) | built; 3 clock tests, render's null suites; measured below; DW-7 |
| A frame that missed its vblank on the GPU leads the next frames of its class (the flat pan's pairs at the GPU's lowest clock) | render's `present/clock.rs`, `stage/mod.rs` `frame_completed` (agreed, 76a87016) | built; clock test; measured below (no pairs occurred); DW-8 |
| The proof's frame statistics: `frameless_vblanks`, `longest_run_of_misses` (late frames and frameless vblanks in frame order) | render's `proof/scenarios.rs` `frame_stats` (asked by render) | built; render adds them to `summarize.py` |
| The shadow maps a frame redraws counted in the tier it chooses | `stage/spatial.rs` | built (cc693185); unit test; measured below (no fewer late frames; lower tiers): **off by default** until calibrated (`LINCE_STAGE_SHADOWS_IN_CHOOSE=on`); DW-10 |
| A cloud's flat image as one Surface prim at its placement's stacking rank (a Stage surface slot; the drawlist's `stage_row` lookup; the row's box its footprint; a gone cloud's layer retired) | `stage/spatial/flat.rs`; render's `scene/drawlist.rs`, `compose.rs` `build` call, `windows.rs` slots (agreed) | built (9341ae95); `world_gpu` stacking checks on lavapipe and the GPU; DW-11 |
| `Stage::set_flat(view)`: leave 3D on a view, the World kept (the Program's workspace switch) | `stage/spatial.rs` | built (e1938aa0); `spatial_records_null`; DW-9 |
| A spatial workspace's World from its saved records: `world_install`, `world_change` (one record at a time), `world_remove`, `spatial_camera`, `world_probe`, `StageCtl::World`; record rows followed; slabs from rows; imports on an `imports` worker shared by asset id; terrain tiles on demand on the splat worker; colliders once a frame | `stage/spatial/install.rs`, `stage/spatial.rs`, shared `proto.rs` (one variant) and `mod.rs` (one arm) | built (51e3b7f1, 7c283f84); `spatial_records_null`; lavapipe `world_gpu`, `spatial_gpu`; measured below; the Program wires it; DW-9 |
| A world's buffers grow when it outgrows them (the old contents copied on the GPU, no staging; the shadow maps kept); what does not fit yet waits instead of failing the frame; freed object slots and mesh ranges reused; retired GPU objects dropped every turn | `stage/spatial.rs`, `gpu/world.rs` (`WorldBuffers::grow`, `copy_grown`) | built (5b6310e2); `world_gpu` growth test on lavapipe and the GPU; DW-12 |
| A removed cloud's memory goes when it goes (its buffers, its views' order buffers, flat layers, residency, the file once nothing holds it); a model's meshes and material slots with its last instance (W-68); the asset cache drops what nothing holds | `stage/spatial.rs`, `stage/spatial/install.rs`; World `records.rs` | built (70fb740c); `world_gpu` release test (lavapipe, GPU), `spatial_records_null`; measured below; DW-13 |
| A terrain change re-tiles only the tiles it reaches, the old tiles drawn until theirs land (W-69) | `stage/spatial/install.rs`; World `terrain.rs` | built (c05f109c); `spatial_records_null`; DW-14 |
| The loading frames' static work off the Stage thread: colliders' arcs made on the workers and seeded into `StaticSet`, a sync that validates only new or changed shapes, a mesh arena that never reallocates | `stage/spatial.rs`, `install.rs`; render's `scene/statics.rs` (agreed); World `mesh.rs` (`Arena`), `model.rs`, `terrain.rs` | built; statics unit tests, null suites; DW-15 |
| Physics stands on every tile the field reaches whatever the views look at (heights-only jobs, `StaticSet::use_tiles`); model colliders at a physics detail level (2 units) | `install.rs`, `spatial.rs`; render's `scene/statics.rs` (agreed); World `terrain.rs`, `mesh.rs` | built; `spatial_records_null`; DW-16 (Dynamics' asks) |
| The ground-hole window (binding 6): the plane gives way where a terrain tile is the ground, so terrain below the canvas plane shows | `stage/spatial.rs`, `install.rs` | built; `world_gpu` (a card in a valley below the plane) on lavapipe and the GPU; DW-17 |
| The camera's controller on shell's DS-68 input: fly 400 u/s, turn 1.5 rad/s, look 0.005 rad/logical px, pitch ±1.5, dt to the frame's presentation (≤ 50 ms); the 8-unit sphere slides on the World's colliders in normal mode (push-out → last clear → C9.6's 32 candidates → edit mode with the product's message, once); no flight while a model imports; the wheel dollies; a focus that follows docks the camera in front of the face (and the output rests after it) | `stage/spatial/camera.rs`; shell's `follow_row` (one-off) | built (2e992506, 53a69fa3); unit tests, `spatial_camera_null`; `h2-fly` measured below; DW-18 |
| Picking in 3D: the camera's ray, the nearest face seen from the front that takes the point (shell's per-content dispatch), unless static geometry is nearer; a model selects its placement; else the background under the ray | `stage/spatial/pick.rs`; shell's `hit_with`/`hit_content` (one-off) | built (53a69fa3); unit tests, `spatial_pick_null`; measured below; DW-19 |
| A records World's buffers sized once from its records (every tile the field reaches, the stitched index sets); a growth makes again only the buffers that must grow | `stage/spatial.rs`, `install.rs`, `gpu/world.rs` | built (b18792c5, 3d802eaa); `world_gpu` growth and heavy room on lavapipe and the GPU; DW-20 |
| The governor's rates calibrated on this GPU by a fit of flight frames (`LINCE_STAGE_GOVERNOR_LOG=1`, `fit-governor.py`) | `stage/spatial.rs`; `crates/world/scripts/fit-governor.py` | built (3d802eaa, 42cb2820); DW-10 remeasured below; DW-21 |
| The governor reads the GPU's clock: the prediction scales by the cost of the clock the frame will start at against the usual one (the median of the last 128), never below 1 for the choice; κ learns at the usual clock (`LINCE_STAGE_GOVERNOR_CLOCK=off` for before-and-after) | `stage/spatial.rs`, `stage/spatial/clock.rs` | built (767bdeda); unit tests; measured below; DW-22 |
| A records World's clouds in the flat views of its workspace, at their placements' rows (a sync each flat compose; a World only flat views show keeps buffers sized to what it holds) | `stage/spatial/flat.rs`, `install.rs`; World `records.rs` | built (a18f30c5); `spatial_records_null`, `world_gpu` on lavapipe and the GPU; DW-23 |
| Two spatial views of one World: a window of ground holes each; shadow maps shared by plan, a view's own layer when plans differ, the map image grown once to four layers | `stage/spatial.rs`, `gpu/world.rs`; World `gpu.rs`, `shaders/world.wgsl` | built (a18f30c5); unit test, `world_gpu` two views on lavapipe and the GPU; DW-24 |
| C9.6 before edit mode ends: a camera inside geometry moves to the first free candidate, or edit mode stays with the product's message (`spatial_may_leave_edit`, called first by shell's `set_edit_mode`, DS-80) | `stage/spatial/camera.rs`, `install.rs`; shell's `shell/screen.rs` (c531f380) | built (b10823b8, 56f4633f); `spatial_camera_null` (directly and through `StageCtl::EditMode`); DW-25 |
| A World's GPU memory from a `world-memory` worker: its buffers with DW-20's reservation, holes and shadow maps, a view's layer images, growths, shadow growths, a cloud's buffers, order buffers and, first, the 16 MiB staging ring (render's `ring_buffer`/`pin_staging_with`, 70ac0fdd), mapped and given their pages there on an integrated GPU (DR-76); jobs sent at the turn's end, landed with its mail; compose's DR-24 deferral holds a spatial output until its World and layer have landed (≤ 100 ms, then made on the Stage thread); order buffers' sets follow growths and resized layers (`SplatDraw::rebind`); `LINCE_STAGE_WORLD_WORKER=off`, `LINCE_STAGE_WORLD_MAPPED=off/buffers` | `stage/spatial/memory.rs`, `stage/spatial.rs`, `flat.rs`, `gpu/world.rs`; render's `stage/compose.rs` (the deferral, agreed) | built (8afd70cc); null suites, `world_gpu` (the worker's jobs, no fallback) and `spatial_gpu` on lavapipe with GPU-assisted validation and on the GPU; measured below; DW-26 |
| F5 on the GPU, first part: an effect program's pipeline (W-77's tile program, 16 bytes of immediates, no set, no blending) and one tile of a slice (the image the viewport, the tile the scissor); U13 measured | `gpu/world/effect.rs` | built (18c36368); in-crate GPU tests on lavapipe with GPU-AV and on the GPU; U13 below; DW-27 |
| F5 end to end on render's DR-80 slices: `Stage::show_effect` / `set_effect_source` / `hide_effect` / `effects_probe` (+ `WorldCtl`), programs checked and pipelined on a `world-effects` worker (R33 candidates, shared by text), two-image rings from it, the scheduler (one slice in flight; worst case ≤ 2 ms and within the room before every output's next frame; estimate within 25 % of the period; after a frame — render's agreed compose line — or alone when no latch is within 3 ms; wakes when held back; one image per frame shown; a still program drawn once), the flat mode as a Surface prim at the item's row (flat views and faces in 3D), C8's resolution and rate steps | `stage/spatial/effect.rs`, `gpu/world/effect.rs`, `flat.rs` (`flat_prims`), `install.rs`; render's `compose.rs` (one line, agreed) | built (043f6365, a8991710); units, `spatial_effect_null`, `world_gpu` `an_effect_on_a_card…`, the proof's effect scenarios on lavapipe with validation and GPU-AV (only naga's 10684; `LINCE_STAGE_EFFECT_ROOM=off` there, its own frames being too slow), then the GPU under the hang watcher; measured below; DW-28 |
| An effect slice's parts calibrated at the GPU's lowest clock (`measure_cost_at_the_lowest_clock`): `TileCost::INTEL_TGL_GT2` by the device's name — 65 µs an image in a slice, 3 µs a tile, 0.85 ns a pixel, U13 1.05 × 10⁻² ns | `gpu/world/effect.rs`, `stage/spatial/effect.rs`; World `effect.rs` (W-79) | built (e6b5b6a6); measured below; DW-29 |
| Balanced tiles and a tile's least pixels in the bound (8,192 here), `effect::fits`, room retries backing off; F5 measured in H2 and in a flat view | `stage/spatial/effect.rs`; World `effect.rs` (W-80) | built (c56f8c9e); measured below; DW-30 |
| F5's albedo mode: `Stage::show_effect_on_material` — the ring (sRGB views) named by two of the World's 64 texture slots (each once its image was first finished; the sets made again over the same buffers, `WorldBuffers::set_textures`), the material's texture index switched at each swap (W-81: no shadow redraw); every slice leaves its images shader-readable | `stage/spatial/effect.rs`, `gpu/world.rs`, `gpu/world/effect.rs`, `spatial.rs`; World `world.rs` | built; `world_gpu` `an_albedo_effect…` and the whole `world_gpu`/`spatial_gpu` on lavapipe (only naga's 10684) and the GPU; DW-31 |

### Building, testing, measuring

As render's section, in `target/next-world` with `world` as the workstream:
`test -p lince-stage --lib --test spatial_null`, `test -p lince-world`, `clippy -p lince-stage -p
lince-world --all-targets`; the GPU tests (`--test world_gpu --test spatial_gpu --no-run`, then
`crates/stage/scripts/lavapipe.sh test <binary>` under `tools/run-guarded.sh world`).
Round 5's holds, each from the repository root inside the development shell with binaries from
clean snapshots (`crates/world/scripts/snapshot.sh <rev> <name> <cargo args>`, which refuses below
40 GB free): `measure-h2.sh <out> "h2-fly@fly:"` (the controller; `SECONDS_PACED` the flight),
`measure-pick.sh <out>` (a pick's cost, null host), `measure-landing.sh <out>` (the heavy room on
the GPU and the pick), `measure-calibration.sh <out>` (the room, then two flights with the governor's
terms), then `python3 crates/world/scripts/fit-governor.py <out>/cal-*-records.json`. Switches:
`LINCE_STAGE_WORLD_LOG=1` (buffers made or grown, clouds' buffers, model landings, with the time),
`LINCE_STAGE_GOVERNOR_LOG=1` (the governor's terms per frame; `h2-fly --records` writes them).
`LINCE_STAGE_SPLATS=off` and `LINCE_STAGE_SHADOWS=off` leave splats or shadows out;
`LINCE_STAGE_SPLAT_LOG=1` reports each splat result and the residency's fill on standard error.
H2 under the lock: `bash crates/world/scripts/measure-h2.sh <out dir> "<name>:<environment>" …`
(BIN defaults to `target/next-world/bins/stage-proof`, kept with its tree); summarised by
`python3 crates/stage/scripts/summarize.py <out dir>`. A variant `flat-splats@<name>:<env>` runs
the flat scenario in the same hold; `REPS`, `B2B=0`, `SECONDS_PACED`, `SECONDS_FLAT`; `BURNER=1`
loads the capped build slice like a build during the hold. Switches: `LINCE_STAGE_LATE_FLIP=off`
(DW-7), `LINCE_STAGE_LATE_HOLD=off` (DW-8). A 3D workspace's first frame (DW-26):
`BIN=target/next-world/bins/world-gpu-<rev> bash crates/world/scripts/measure-memory.sh <out>
"before:LINCE_STAGE_WORLD_WORKER=off LINCE_STAGE_WORLD_MAPPED=off" "after:"` (a switch into the
heavy room and the heavy room at the session's start, interleaved; `TESTS`, `REPS`), summarised by
`python3 crates/world/scripts/summarize-memory.py <out>`; `LINCE_STAGE_WORLD_LOG=1` reports each
memory job asked and landed with its time on the worker and on the Stage thread.
F5 (DW-28, DW-29): `crates/world/scripts/measure-effects.sh <out> [variant…]` takes the lock, runs
the calibration (`CAL` runs of `LIB`, default `bins/stage-lib-dw28`:
`measure_cost_at_the_lowest_clock`) and then measure-h2.sh's variants in the same hold, e.g.
`"h2-fly@fly4:LINCE_PROOF_EFFECTS=4"` (H2 flown with an effect on four faces, `LINCE_PROOF_EFFECT_OPS`
operations a pixel, 200 by default) and `"flat-splats@flatfx:LINCE_PROOF_SCENE=effects"` (four
480 × 270 cards with effects in the flat view, still then panned); summarised by
`python3 crates/world/scripts/summarize-effects.py <out>`. Switches: `LINCE_STAGE_EFFECT_LOG=1`
(each slice: tiles, worst case, estimate, room, budget, its GPU time), `LINCE_STAGE_EFFECT_COST=<ns
an op>,<ns a px>,<ns a tile>,<ns an image>`, `LINCE_STAGE_EFFECT_ROOM=off` (only the 2 ms bound:
lavapipe, whose own frames take longer than a period, and before-and-after runs).

### Figures

**H2 with splats and shadows** (26 November 06:31–06:40, **quiet**, load 4.7, headless 1920×1080 at
60 Hz, three runs of the 58 s path each, interleaved, measured runs in the CPU-weight-1000 scope,
the kernel-log hang watcher armed: no hang; `target/next-world/bins/stage-proof` with its tree;
results in `target/next-world/measure/h2-splats-1126/`):

| H2 at 60 Hz | On time | Late (longest run) | GPU p50 / p95 / p99 / max ms | Stage CPU p50 ms |
| --- | --- | --- | --- | --- |
| before (25 November, no splats, no shadows) | 99.5 % | 8 (1) | 3.69 / — / 9.27 / — | 0.41 |
| splats, no shadows | 99.80 % [99.77–99.83] | 3 [3–4] (1) | 5.78 / 7.74 / 9.99 / 14.0 | 0.45 |
| splats and shadows | 99.86 % [99.71–99.94] | 2 [1–5] (2, once in one run) | 5.61 / 7.91 / 10.23 / 13.3 | 0.46 |

The late frames are the GPU's: spikes of 12–15.6 ms the governor did not predict (tiers 0–1). The
splat worker took 2.4–2.7 % of a core. Back to back (1 kHz output) the governor stays at tier 4:
world passes 2.04 ms, output pass 1.0 ms. While the cloud's residency fills (the path's first
second) only the first frame is late; a still view of the grove fills in 10 frames of uploads.

**A cloud in the flat view** (`flat-splats`, 26 November 07:46–07:48, **quiet**, load 1.1, headless
1920×1080 at 60 Hz, the H2 grove of 1.5 M splats filling the view at 0.42 px per unit, three runs,
hang watcher armed; `target/next-world/bins/stage-proof-flat` built from a snapshot of bea24cea with
the flat files, its tree beside it; results in `target/next-world/measure/flat-splats-1126b/`):
the first image in 71 ms; a pan at 500 px/s inside the image's region for 10 s: 99.0–99.3 % on
time, 1–2 late (GPU; a run of 2 in two runs), GPU p50 1.13 / p95 3.7 / p99 3.8 ms, Stage CPU 0.29 ms,
2 refreshes; one zoom step (×1.5): the new image 342–358 ms after the zoom (150 ms of steady scale,
then 180 ms for 15 tiles over 6 frames), one late frame during it, GPU at most 4.2–5.0 ms. The late
frames are refresh frames whose tiles the flat latch's lead did not expect (next steps).

**DW-5 and DW-6, before and after** (26 November 08:15–08:29, **quiet**, load 1–3.5, one binary
`target/next-world/bins/stage-proof-dw56` from a snapshot of f6dbb6fd, the rules switched off by
environment for "before"; three runs each, interleaved; `target/next-world/measure/flat-hint-1126/`,
`h2-overrun-1126/`):
- flat-splats, the refresh after a zoom step: 1 late frame in two of three runs before, **none in
  three after** (DW-6). The pan's own late frames (0–3 per 10 s, a run of 2 in one run before and
  two after) are cheap frames (GPU ≤ 4 ms, lead 6.3–7.7 ms) classed GPU-late: not tile work.
- H2 (58 s, splats and shadows): longest late run 1 in all six runs (before and after); late 4–6
  per run; GPU p50 4.6–5.4 / p95 7.7–8.0 / p99 10.1–10.8 ms either way; one run of each variant at
  89–91 % on time with few late frames (vblanks with no frame, not attributed yet). DW-5 shows no
  measurable effect in this sample; it costs nothing when no frame overruns.

**H2's frameless vblanks, found** (26 November 08:46–08:51, real GPU, hang watcher armed, quiet but
for two capped rustc builds; a diagnostic build logging how long after its vblank each flip was
handled, `target/next-world/bins/stage-proof-diag`; 8 runs of 30 s, half with eight busy loops in the
build slice; `target/next-world/measure/h2-frameless-1126/`): the spatial lead sits at its cap,
period − 1 ms, so a flip handled over 1 ms after its vblank left the next vblank without a frame.
The capped build slice released its throttled builds every 100 ms (CFS period, locked to the
clock); one run in 8 had that release just after a vblank: 90.0 % on time, 170 frameless vblanks,
167 right after flips handled 1.8–5.0 ms late, all at one phase mod 6. The other runs had 1–12
flips handled over 1 ms late, each a frameless vblank (99.2–99.8 % on time). The coordinator has
since made `lince.slice` idle-priority with 10 ms periods under a hold.

**DW-7 and DW-8, before and after** (26 November 09:08–09:14 and 09:24–09:29, the build slice at
idle priority and loaded by `BURNER=1`, package 76–98 °C, load 2–7; one binary,
`target/next-world/bins/stage-proof-dw78` from a clean snapshot of 76a87016, the rules switched off by
environment; median [range]; `target/next-world/measure/dw78-1126/`, `dw8-flat-1126/`):

| | On time | Late | Frameless vblanks | Longest run of misses | GPU p50 / p99 ms | Lead p50 ms |
| --- | --- | --- | --- | --- | --- | --- |
| H2 40 s ×3, DW-7 off | 99.54 % [99.38–99.79] | 5 [2–5] | 0 [0–4] | 1 [1–2] | 4.92 / 10.53 | 14.52 |
| H2 40 s ×3, DW-7 on | 99.62 % [99.62–99.79] | 4 [2–4] | **0 [0–0]** | **1 [1–1]** | 5.26 / 10.18 | 15.24 |
| flat pan 30 s ×4, DW-8 off | 99.36 % [99.28–99.61] | 4 [2–5] | 2.5 [2–3] | 1 | 1.14 / 3.84 | 7.42 |
| flat pan 30 s ×4, DW-8 on | 99.34 % [99.22–99.44] | 3.5 [3–5] | 4 [4–4] | 1 | 1.14 / 3.85 | 7.58 |

The sixth-vblank pattern is gone with the slice at idle priority (DW-7 off, the slice loaded: no
run with it). DW-7 removed what frameless vblanks remained and the one run of two misses. No pair of
late frames occurred in the flat pan with DW-8 off or on: this morning's late frames were single
frames that waited 3–8 ms behind another client's GPU work (submit-to-fence 5.5–11.6 ms against
GPU 1.4–3.9 ms; ghostty at 3–4 % and Niri at 1 % of the render engine), not the low-clock pairs of
26 November's early runs (5 of 9 runs). DW-8 costs nothing visible (lead p50 +0.16 ms, within the
spread); its effect on a low-clock pair is the clock test's. The pan's frameless vblanks are likely
its turnarounds (an unchanged camera composes nothing), which the field also counts.

**Installing a room from its records (DW-9)** (26 November 10:05, **quiet**, load 2.3, package
75–80 °C; null host, the release `spatial_records_null` test `measure_installing_a_room` from a clean
snapshot of 7c283f84, `target/next-world/bins/records-room`; three runs, median [range];
`target/next-world/measure/room-1126/`): a room of 300 cards, 8 lights (2 shadowed), 16
materials, 3 terrain effects (288 tiles), a 97,682-triangle glTF placed twice and a 300,000-splat
PLY cloud. Install on the Stage thread **0.203 ms** [0.201–0.207] (the World, its records and the
300 slabs; imports excluded). The records pass of a spatial frame 0.022–0.047 ms steady, at most
2.0 ms [2.01–2.40] in the loading frame that rebuilds the colliders and Dynamics' statics. Imports on
the worker: the longest (the cloud: read, octree, quantisation) 559 ms [546–567]; the room whole
(both models, the cloud, the first tiles) 827 ms [815–828] after install. One light's change, round
trip through the Stage's mail 0.110 ms [0.100–0.212]. The GPU's first frame (mesh uploads within
the 4 MiB a frame) is not in these null-host figures.

**DW-10, before and after** (26 November 10:17–10:24, H2 58 s ×3 each interleaved, one binary
`target/next-world/bins/stage-proof-dw10` from a clean snapshot of cc693185, the rule switched off by
environment; quiet but for one capped rustc in the idle build slice; `target/next-world/measure/dw10-1126/`):
on time 99.74 % [99.68–99.83] off, 99.60 % [99.57–99.86] on; late 4 [3–5] off, 6 [2–7] on; never two
in a row either way; GPU p50 4.91 / 4.84, p95 7.81 / 7.80, p99 10.28 / 10.46 ms; tiers of the first
run 231 / 296 / 1,468 / 958 / 522 frames off, 78 / 327 / 1,249 / 1,351 / 473 on. Counting the maps
lowers the tiers chosen as designed but shows no fewer late frames in this sample: the maps' charge
(caster triangles at U10, the colour pass's rate) is likely too high for a depth-only pass, and the
late frames are spikes elsewhere. Calibration is the next step.

**Round 4 (the 3D workstream's fourth agent, 26 November afternoon).** A cloud's removal (DW-13,
`world_gpu` `a_removed_cloud_gives_its_gpu_memory_back`, a 100,000-splat PLY, debug build): the
world's GPU bytes 13.90 → 8.56 MB at removal (5.34 MB freed: arena, chunk table, colour stream, the
view's order buffer), the imported file 2.72 MB → 0; on the GPU the process's `drm-total-system0`
(i915 fdinfo) fell 1.1 MiB at once and stayed there a second later (the driver keeps the rest for
its next allocations).

One hold (26 November 14:00–14:04, quiet but for one capped rustc in the idle build slice, load
4.0, GPU 9 % busy; binaries from clean snapshots, trees beside them; `crates/world/scripts/measure-room.sh`;
results in `target/next-world/measure/round4-1126/`):

| | Before | After |
| --- | --- | --- |
| The room bench's longest records pass on the Stage thread (DW-15; release, null host, 300 cards, 2 × 97,682-triangle model, a 300,000-splat cloud, 288 tiles; 3 runs, before c05f109c, after 09c2e20d) | 1.90 ms [1.84–2.04] | **0.241 ms [0.225–0.266]** |
| of which Dynamics' statics sync (after) | — | 0.185 ms [0.117–0.196] |
| an import or tile landing on the Stage thread (after; before: 5–23 ms in noisy diagnostics) | — | 1.74 ms [1.73–1.93] |
| A hill of ten tiles behind a still camera, 30 s (W-71; 2 runs each, one binary, `LINCE_STAGE_TILE_BOUNDS=loose` for before) | 150 tiles built, 76–79 colliders' versions | **0 and 0** |

The Program's room on the GPU (698d23eb's fixture in lince-interface built from a clean snapshot of
09c2e20d, `window.sh --room --seconds 10` inside `tools/hang-watch.sh`, 3 runs, no hang): the first
frame 388–958 ms after start (the first run cold), presented 13–40 ms later, GPU 5.9–9.2 ms; the
frame that carried the tiles' and indices' uploads (3.0 MB, inside one frame's 4 MiB allowance) GPU
2.1–2.6 ms; 4 frames in the whole 10 s (nothing moves: no work at rest), none late, none skipped.
No upload needs spreading over frames at this size; a heavier room (the bench's) is the next check.

**Round 5 (the 3D workstream's fifth agent, 26 November evening).** Binaries from clean snapshots,
lavapipe with validation and GPU-assisted validation first (only naga's expected VUID), every GPU run
with the hang watcher (no hang); results in `target/next-world/measure/`:

| | Figure | Conditions |
| --- | --- | --- |
| H2 flown by input (`h2-fly`: `W` held and the turn keys steering along the course, collision on; 40 s) | 99.58 % on time [99.42–99.62], late 5 [4–7], longest run 1; GPU p50 4.2–4.7, p99 10.2–10.6 ms; the controller 9.3 µs a frame [9.25–9.44], p99 20–22 µs | 2e992506, 3 runs, 16:13–16:17, load 9.8 (capped builds), `h2-fly-1126/` |
| Looking around the grove (a drag sweeping ±1.5 rad at up to 3.8 rad/s; 20 s) | 99.25 % [99.17–99.75], late 4 [1–5], run 1; the controller 3.2 µs, p99 6.7–7.9 µs; the splat worker 6.9–8.8 % of a core | same |
| A pick (null host, release, hover picks paced 3 ms apart) | H2 mean 19.9–24.2 µs; a dense room of 1,000 cards with slabs, all in view, 92.9–98.6 µs — with W-73's box tree **12.7–14.5 µs** and **41.0–42.2 µs** (longest 82–266 µs, outliers) | 83e0e484 and 52b1a332, 3 runs each, `landing-1126/`, `pick-tree-1126/` |
| The heavy room landing (the bench's contents installed while the camera circles, 1920 × 1080 at 60 Hz) | before DW-20: 2–5 late a load (the first frame, the submits after the 23 MB and 45 MB growths, GPU spikes), 6 growths; after: 1–2 (the first frame, submit 9.6–10.3 ms; a GPU spike), 1 growth (indices), imports land 0.54–0.58 s after the install | 3 runs each, `landing-1126b/`, `landing-dw20-1126/`, `calibration-1126/` |
| The governor's fit (DW-21) | per-tier means within 5 % (2.3–4.6 ms copies-and-world); R² 0.26 | 6,505 flight frames, `calibration-1126/` |
| H2 with the calibrated rates, DW-10 off / on | 99.83 % [99.71–99.89], late 3 / 99.71 % [99.63–99.71], late 5; never two late in a row | 42cb2820, 3 runs each, `dw10-rates-1126/` |

**Round 6 (the 3D workstream's sixth agent, 26 November night).** Binaries from clean snapshots, GPU
paths on lavapipe with validation and GPU-assisted validation first, every GPU run with the hang
watcher (no hang); a passive sampler beside each H2 run (`crates/world/scripts/gpu-clients.py`: the
GPU's clock and every DRM client's engine time each millisecond; `gpu-spikes.py` joins them with the
frame records); results in `target/next-world/measure/`:

| | Figure | Conditions |
| --- | --- | --- |
| H2's GPU spikes (world frames over 9 ms) | all 112 of three runs started at a requested clock ≤ 300 MHz (86) or met one inside (23), or both; all 10 late frames started at 100–217 MHz; the process's own engine time 0.97–0.98 of each frame's GPU time (no other client inside); i915 boosted the clock 8.9–9.7 times a second (the desktop's niri and ghostty) and its down-steps overshot to 100 MHz | bc1aa533, 18:11–18:18, quiet, `spikes-r6/`; DW-22 |
| H2, DW-22 off / on | 99.46 % [96.96–99.71], late 6 [3–12], longest run 1 [1–4] / **99.83 % [99.79–99.92], late 2 [1–2], run 1**; GPU max 15.0 / 13.0 ms; tiers better (tier 4: 30 → 22 % of frames) | 767bdeda, 3 × 40 s each interleaved, 18:28–18:40, quiet, `dw22-1126/` |
| Flying by input, off / on | 99.58 % [99.58–99.67], late 5 / **99.75 % [99.71–99.92], late 3**; looking around 99.67 %, late 2 / **99.83 %, late 1** | same |
| A model's landing, the longest on the Stage thread, before / after W-74 | room bench (null host) 1.82 ms [1.78–1.89] / 1.55 ms [1.50–1.84] (then the first tile's index sets, taken out in b10823b8); heavy room on the GPU 3.03 ms [2.14–4.07] / 1.95 ms [1.60–2.98] | 5ebaff13 / 767bdeda, 3 runs each interleaved, 19:05–19:06, quiet, `round6-1126/landing/` |
| A landing with the stitched index sets shared too (W-74, b10823b8) | room bench 2.02 ms [1.64–2.41] → **0.061 ms [0.051–0.069]**; the heavy room's on the GPU 0.086–0.137 ms (3.03 ms before W-74) | 767bdeda / 6c0063ff, 5 runs each interleaved, 19:30–19:32, quiet, `round6-1126/landing2/` |
| The heavy room on the GPU, DW-22 off / on (one binary) | late 4 [1–4] / 3 [1–4] a load, the first frame in every run (fresh memory, compose 14.6–16.6 ms); GPU p99 14.7 / 14.2 ms, max 15.9 / 15.3 ms | 6c0063ff, 5 runs each interleaved, same hold |
| Two views of one World far apart, two suns, both cameras moving | 0 shadow maps drawn in 2 s (before DW-24 each view redrew the other's every frame); the maps grew to 4 layers once | `world_gpu`, lavapipe and the GPU |

**Round 7 (the 3D workstream's seventh agent, 26 November late evening).** DW-26, before
(`LINCE_STAGE_WORLD_WORKER=off LINCE_STAGE_WORLD_MAPPED=off`) and after in one binary from a clean
snapshot of 8afd70cc, three runs each interleaved, 20:52–21:01, quiet (two capped rustc builds),
load 6.7 → 4.0, package 73–76 °C, hang watcher armed (no hang); `crates/world/scripts/measure-memory.sh`
and `summarize-memory.py`; results in `target/next-world/measure/dw26-1126/`:

| | Before | After |
| --- | --- | --- |
| A switch from a flat workspace into the heavy room's World (`world_gpu` `measure_a_switch_into_a_3d_workspace`): the first 3D frame | late 3/3; compose CPU 15.2 ms [14.0–19.1] (submit 10.2, build 4.2); GPU 10.5 ms | **on time 3/3; compose CPU 2.78 ms [2.59–3.25] (submit 0.82, build 0.23); GPU 4.82 ms** |
| its presentation after the switch | 46.8 ms [34.8–66.1] | 46.7 ms [45.8–52.2] (held back 1 [1–2] period) |
| late frames in the 4 s after (longest run) | 4 [4–5] (1) | 2 [1–3] (1), GPU spikes at the lowest clock |
| The heavy room at the session's start: its first frame | late 3/3; compose CPU 15.2 ms, submit 10.4 ms | late 1/3; compose CPU 4.74 ms, submit 3.11 ms: the session's own targets, atlas and rings (render's) |
| H2, the World's memory mapped / device-only (40 s paced, 8 s back to back, ×3) | | 99.79 % / 99.71 % on time, late 2 / 3, run 1 / 1; back to back (tier 4) world passes 2.28 / 2.19 ms, GPU p50 3.19 / 3.21 ms |

With the layer and shadow images device-only (`=buffers`) a switch's first frame takes 3.7 ms of
submit again (late in 1 of 3): images stay mapped. The worker made 5 jobs and 99.7 MB a switch, the
longest 14.3 ms; nothing was made on the Stage thread.

U13 (DW-27; 21:10, the lock held, quiet, load 7.8, in-crate `measure_u13` from a clean snapshot of
18c36368, three runs of five, `target/next-world/measure/u13-1126/`): 1.0–1.7 × 10⁻³ ns an operation
and pixel (single renders up to 2.7 × 10⁻³); a 3,208-operation program's 256² tile 0.24–0.33 ms. The
scheduler should take 7 × 10⁻³ ns until a calibration at the lowest clock (DW-22's 2.4×).

**Round 8 (the 3D workstream's eighth agent, 26 November night).** F5 end to end (DW-28), its
cost calibrated at the lowest clock (DW-29) and measured. Binaries from clean snapshots, every GPU
path on lavapipe with validation and GPU-assisted validation first, every GPU run with the hang
watcher (no hang); results in `target/next-world/measure/`:

| | Figure | Conditions |
| --- | --- | --- |
| A slice's parts at 100 MHz (the GPU's floor) | an image's fixed part 59–62 µs, a tile 2.0–3.0 µs, a pixel 0.80 ns, U13 6.9–10.2 × 10⁻³ ns (at 1,250 MHz U13 1.1 × 10⁻³) | `measure_cost_at_the_lowest_clock`, 043f6365, 3 runs, 22:07–22:09, quiet, `effect-cal-1126/` |
| H2 flown by input (`h2-fly`, 30 s), no effect / an effect on 4 faces of 314 operations / of 3,014 | on time 99.67 % [99.33–99.83] / 99.67 % [99.56–99.78] / 99.67 % [99.56–99.78]; late 3 / 3 / 3; longest run of misses 1 / 1 / 1 (2 once in each); GPU p99 10.50 / 10.55 / 10.32 ms | a8991710 (`bins/stage-proof-dw29b`), 3 runs each interleaved, 22:32–22:43, quiet (capped rustc in the idle slice), load 3.8 → 2.5, package 76 °C, `effects-1126/` |
| … the effects in it (314 / 3,014 operations) | a slice 0.13 / 0.27 ms on the GPU, the largest 0.61 / 1.24 ms against worst cases of at most 1.12 / 1.99 ms, none past its worst case; 4.0 / 29.4 ms of GPU a second (0.4 / 2.9 %); 27 images a second each (the faces in view about half the flight) | same |
| Four 480 × 270 cards with effects of 314 operations in the flat view, still / panned at 500 px/s (10 s) | on time 99.67 % / 99.67 %, late 1 / 1, longest run 1; each effect 59.9 images a second; a slice 0.20–0.23 ms, the largest 1.00 ms against 1.84 ms; 25–28 ms of GPU a second | same |
| … of 3,014 operations | late 3 / 1, longest run 1 [1–2] / 1 (frames only when an image swaps: 94 % of the vblanks still); 30 images a second each, the budget holding them back; a slice 0.34 ms, the largest 1.40 ms against 1.99 ms; 128 ms of GPU a second (13 %); **116 [55–133] small slices past their worst case** (thin edge tiles: balanced tiles and a tile's least pixels since) | same |
| … the same after balanced tiles (DW-30) | **none past its worst case**; on time 99.00 % still, 99.17 % panned, late 3 / 2, longest run 1; 42–44 images a second each; a slice 0.29–0.32 ms, the largest 0.99 ms against 1.12 ms; 21 % of the GPU (the budget holding the rest) | c56f8c9e (`bins/stage-proof-dw30`), 3 runs each, 23:09–23:12, quiet, `effects-dw30-1126/` |

### Next steps, in order

1. F5's next parts (`04c` C8, `05g` §16). Built: the check and the tile program (W-76…W-80), the
   flat mode end to end on render's DR-80 slices with the scheduler (DW-28), the cost calibrated at
   the lowest clock (DW-29, DW-30), measured in H2 and in a flat view (above). Next:
   - **albedo** is built (DW-31); left: its ring sized by the material's projected size, a measure
     of it in H2 (an animated material redraws the world layer at its rate), a deform job for
     procedural vertices (`deform` is checked, W-76, not run);
   - **volume**: the engine's march in the slice against the world layer's depth (a set beside the
     immediates), the quad in `over`; its steps × operations bounded so that `min_px` pixels fit
     2 ms (`effect::fits` refuses today's dearest volume);
   - the Program's wiring: its effect records (the backend's `nucleus::shader_effect` has the
     product's model, with numeric bindings for `shade`'s inputs) → `show_effect`; the diagnostics
     to the editor (a wire event: shell's);
   - `TileCost` on other devices (`measure_cost_at_the_lowest_clock` on each), or learnt at run time
     from slices that started at the lowest clock.
2. Picking's gaps (DW-19): DS-54's held poses in 3D, edit mode's resize handles, a slab seen
   edge-on.
3. From DW-26: two memory workers (the World's buffers on one, the ring and layer on the other) to
   land a switch's memory a period sooner; flat splat images and their order buffers through the
   worker; a quiet 3D session's staging need computed from what is pending, so the ring could follow
   it rather than stay pinned (render's preference).
4. The staging ring's upload cost (about 0.2 ms per MB on the Stage thread, at most 4 MiB a frame);
   releasing a hidden 3D workspace's World after a quiet period.
5. The late frames that stay are the GPU's lowest clock (owner decision `05u` #41, the 350 MHz
   floor, removes them); the clock's power law and cap are this GPU's (a calibration per device,
   DW-21, DW-22).

### Known issues

- F5: an effect's diagnostics reach `EffectStats`, not the editor yet; volume is not built
  (`effect::program` refuses it); an albedo ring is 512² whatever the material's size on screen; on a GPU without the frames' timeline no slice runs
  (`EffectsProbe::unavailable`, the effect never shows); lavapipe needs `LINCE_STAGE_EFFECT_ROOM=off`
  (its own frames take longer than a period, so the never-delay rule holds every slice back).
- A third spatial view whose shadow plans differ from two others' shares a layer and redraws it
  (DW-24).
- Several clouds in one view are drawn far to near by cloud, not merged per splat (DW-1).
- A flat view's refresh frames are full-damage frames (DW-3).
- A rotated flat camera shows no cached image (DW-3).
- A flat view's cached splat images and their order buffers are still made on the Stage thread,
  device-only: their pages come in their first refresh frame's submit (DW-26's gap).
- A submission of another output while the memory worker gives a new object its pages waits for
  that object (several outputs only, DW-26).
- The World's buffers stay mapped (DW-26): a 3D session's resident memory counts them where the
  measure counts shmem pages; its GPU memory does not grow.
- Leaving edit mode is refused with command 0 (`UiEvent::CommandRefused`): the screen table has
  no id for it (DW-25).
- The camera's fly keys go to a focused card that has the keyboard (DS-68): a follow started by Tab
  is let go by a look drag (DW-18). Nothing in lince-interface binds `command::CAMERA_*` yet (the Program's).
- A blocked start reaches Content as `UiEvent::CommandRefused` with the product's text; the edit panel
  shows refusals only for group commands today (Elements').
- A released cloud keeps its index as an empty record (about 200 bytes) for as long as its World
  lives (DW-13).

## Media streams (the Media workstream, from 27 November)

Moving pictures for native content (`05l` §2 and §11): a media thread per source decodes
(`crates/av`, its `HANDOFF.md` and `DECISIONS.md` are the place to start), and the Stage shows
its frames in an image slot. The Stage's part is `src/stage/media.rs`, written and owned by the
Media workstream, with hooks in render's files made under main's one-off (listed in render's
table above) and the contract in `crates/wire/src/media.rs`.

**How it works.** `ShellRequest::Stream { slot, source }` attaches a stream to an image slot
Content allocated; `Image` prims in chunks flagged `HAS_IMAGE` name the slot as they name a
picture's. When the producer publishes a frame the Stage's wake fires; `on_media` (with the other
mail) sees a new layout (a texture by `create_owned`, three upload memories granted through the
exchange) and the frame's time on the source's clock, which gives the vblank it belongs to: the
output wakes one refresh before it (`media_arm`, `FrameClock::request_wake`), or the chunks
naming the slot are damaged at once when that is the next vblank. In `compose`, once the views are
built, `media_frame` judges what shows each stream on that output (an item drawn Live with its box
on the target) and latches the newest frame due at the frame's presentation time; the frame
records one `upload_texture` of the damaged rectangle (`Surfaces::record_uploads`), and the memory
goes back to the producer when the frame completes. Nothing shows the slot: the producer's
`shown` word says so and nothing is latched; after `REST_NS` (2 s) the stream is put to rest, its
texture and memories released. `DropImage`, `stop_surfaces` and a copy that reports the device
lost end streams.

**Tests.** `tests/media_null.rs` (7, the null host, six of them on the virtual clock: the latch by
the clock with one composed frame per frame latched, one wake for a frame not yet due, hidden and
at rest, no wake-ups at rest, a new layout, `DropImage`, a lost device and the Stage stopping);
`tests/media_gpu.rs` (texels exact, a damaged rectangle copied alone, alpha, rest, drop);
`crates/av/tests/stage_null.rs` (a real GIF through its media thread and the null Stage on one
virtual clock). Build and run as the other suites, in `target/next-media` with `media` as the
workstream (`crates/av/scripts/cargo.sh test -p lince-stage --test media_null`); the GPU test
first through `scripts/lavapipe.sh test <binary>`, then under `tools/hang-watch.sh` with
`LINCE_STAGE_CACHE_DIR` set.

**Measured** (28 November, the GPU's headless host, under the lock and the hang watcher; all of
it in `crates/av/DECISIONS.md`, "Measurements"). With no stream attached the hooks cost nothing
that shows: H1 (`h1-synthetic --seconds 10 --one-output`, binaries from clean snapshots of the
commit before the hooks and of the hooks' commit, three interleaved runs each) composes in
0.419 ms before and 0.428 ms after at 60 Hz and in 0.285 ms and 0.284 ms back to back, medians
inside either side's spread; 0.9917 of the frames on time in both. The paced pair twice more
with five interleaved runs a side: over all 13 runs a side, 32 late frames of 7,800 due before
and 31 after, every one late on the GPU at its floor clock (DR-53) and none on the CPU; compose
medians 0.419, 0.395, 0.396 ms before and 0.428, 0.392, 0.370 ms after. With a stream playing, the
Stage composes one frame for each video frame and none between, never two late in a row, at
0.4 ms of its CPU a video frame whatever the picture's size (1–1.3 % of a core at 24–30 frames a
second; five wake-ups a frame); the copy is 0.1 ms of GPU for a 64 × 64 change and 1.9 ms for a
whole 1080p frame. Paused: no CPU, no wake-up. Hidden: one wake-up, the rest.

**Round 2 (28 November): the displayed size and two textures during a change of layout
(`crates/av/DECISIONS.md` MD-30; `stage/media.rs` alone, no hook added).** Compiled and never
run, by the owner's order of that day.
- `stream_shown` also finds how large the slot's chunk is drawn: its own bounds by the
  placement's scale and `View::px_per_unit`, the largest over the flat views and outputs that
  show it (`Stream::drawn`); a view in 3D makes it "not known". The producer is told the size
  in steps (`lince_wire::media::next_shown_size`) with the first "shown", and from `media_arm`
  once the box has stayed the same for `SIZE_SETTLE_NS` (300 ms), with one wake armed for that
  moment on an output that shows the stream. `StreamProbe` gained `shown_tex`, `drawn`, `size`.
- A stream has two textures at most: `tex` (its newest layout's) and `shown_tex` with
  `shown_layout` (what the slot's record names: the one a frame was latched into last). A new
  layout makes `tex` anew and keeps `shown_tex`; the frames queued of the layout before are
  still latched into it at their times (`Latched::layout`); the record moves at the latch of
  the first frame of the new layout, and the texture shown until then is dropped there. A
  `Copy` carries its texture and its layout and is recorded only into a texture the stream
  still has, of that layout; a copy given up is merged into a newer one only when both are of
  the same texture. The device sees the same three calls as before (`create_owned`,
  `upload_texture`, `drop_texture`), in another order: **`media_gpu` must pass on lavapipe with
  validation before any real-GPU run**, and the read-back of "the old picture between a new
  layout and its first frame" is still to be written there.
- Tests written, not run: `tests/media_null.rs`
  `a_new_layout_shows_the_picture_before_it_until_its_first_frame` (it replaces "a new layout
  is a new texture and new memory") and
  `the_displayed_size_is_told_with_shown_and_again_once_it_has_settled`.

**Known gaps.** An item wholly behind an opaque window, or a chunk scrolled out of its item's
clip, still counts as shown (MD-16). A frame's damage redraws the whole chunk that names the
slot, though only its rectangle is copied. What shows a slot is found through `chunks_naming`
for each attached stream at each composed frame (a walk over the chunks that name pictures):
fine for a handful of streams, to be cached if a scene holds many. YUV frames and frames from a
hardware decoder are not taken (RGB only, as program buffers). A stream in a 3D view is decoded
at its full size (the projected size at the camera's rest is the follow-up, as pictures have in
DR-88).

**Left, in order** (`crates/av/HANDOFF.md`, "Next steps"):
1. *NV12 with a colour matrix*: a change to the `Image` path of the shader (render's file): the
   exact lines go to main first, with the matrix and range taken from the stream's own tags;
   lavapipe with validation before the GPU (main's ruling of 27 November).
2. *One wake-up less a video frame*: render's next steps, item 3.

## From Insight, round 2 (28 November; additive, code only, never run)

- `stage/mod.rs`, the request loop: `ShellRequest::Explain { item, query }` sends `DynCmd::Explain` for the item's placement row (`NO_ROW` for an item with none).
- Dynamics answers Content itself (`DynContentEvent::Influence`); the Stage keeps nothing.

## From the Program, round 15 (28 November; additive, code only, never compiled or run)

- `Stage::set_background(workspace, Background)` (`stage/mod.rs`, DS-119): the Program gives each workspace its saved background and grid (`crates/interface/src/background.rs`). The pattern is drawn by render (DR-115).
- `Stage::set_repeating_commands(&[u32])` (`shell/select.rs`, `input/bindings.rs`, DS-118): a held chord sends a marked command again from the input tick (`stage/input.rs`: two hunks, the deadline and the tick); any other key event ends it.

- `Stage::workspace_of_pid(pid)` (`shell/saved.rs`) and `Stage::ask_window_move(cmd, window, to)` (`shell/moves.rs`, a wrapper of `ask_workspace_move`): the Program's opening rules send a new window to a workspace and move one when the rules are applied again (the Program's P-90).

- `input/bindings.rs`, `desktop_chord`: a hardware key (`hardware_key`: XF86's block, `Print`) passes keyboard focus to the binding table with any modifiers (DS-118): the Program's brightness, volume, media and capture commands ran only while nothing had the keyboard.

## From Areas (28 November; additive, code only, never run)

- `crates/wire/src/cards.rs`: `AreaDef::drawn: Option<Box<DrawnArea>>` (default `None`) — the drawn shape, reach, forces, size multiplier, depth, matches and on/off of an Area the user drew, with `DrawnArea::apply(&mut AreaSpec, scale)`; re-exported from the crate root.
- `stage/cards.rs`, `inner_area`: one `if let` applies it after the rectangle's own fields, so the Area follows its item through `owner_moved` like a column. The Program's side is `crates/interface/src/areas.rs`.

## From the Compositor workstream (28 November; additive, code only, never run)

- `shell/program_asks.rs` (new, DS-96): what a program asks about its own window — `set_window_parent` (a dialog over its parent, above it, moving with it, in its workspace and screen layer, hidden with it), `program_move` / `program_resize` (the press a window holds becomes the Stage's move or resize grab), `program_maximise` / `program_minimise` (the user's flags), and for desktop automation `asked_command`, `asked_command_busy`, `canvas_workspaces`.
- Hooks, one line each: `Screen::parents` (`shell/screen.rs`), `window_parents_unmapped` in `input_window_unmapped`, `window_children_follow` in `move_row`'s window branch, `window_children_tick` in `input_tick` (`stage/input.rs`); no GPU-path code, nothing per frame while no window has a parent.

## From Elements (28 November evening; additive, code only, never compiled or run)

- `UiEvent::Scratch { items }` (`crates/wire/src/event.rs`): the scratch items in the order they are called, sent by `Stage::scratch_tell` (`shell/scratch.rs`) at the end of `scratch_changed` — every path that sets or clears the flag — and from `shell/recycle.rs` when a marked row goes. Content passes it on as `ShellEvent::Scratch`; the workspace components' "Show a scratch item here" lists it.
- Not checked: that the event sent while a saved scene loads reaches Content (it is sent before Content's first turn, like the tile groups').

## Gated GPU paths (render's port lines, 28 November evening; validated the same night)

**The gate:** `lince_wire::unvalidated` (`crates/wire/src/unvalidated.rs`, render's DR-89) —
`LINCE_UNVALIDATED_GPU=1`, read once; `PATHS` lists every path written behind it, `VALIDATED`
those that run without it. A new path: validate on lavapipe (validation and GPU-assisted
validation) before first real-GPU use, then run it on the GPU under the hang watcher, then add
its name to `VALIDATED`. The rows below describe the paths as written ("validate…" was the plan).

**On by default since 28 November (night):** `gradient`, `appearance-fade`, `over-effect`,
`volume-effect`, `embedded-effect`, `overlay`, `mesh-effect`, `placement-clip`, `backdrop-blur`,
`effect-inputs`, `effect-readback`. Each passed its test in `tests/gated_gpu.rs` (one per path,
written for this; `WorldCtl::Readback` was added for the readback's), and `effect-inputs` and
`effect-readback` also the GPU tests of `gpu/world/effect.rs`: first on lavapipe (Mesa 26.1.2,
`scripts/lavapipe.sh`: validation layer 1.4.341 with GPU-assisted validation, no error but naga's
10684), then on the Intel Iris Xe (TGL GT2, Mesa 26.3.1 ANV) under the hang watcher, with no hang.
Every other GPU test (`*_gpu`, `partial_redraw`, `text_paths`, `media_gpu` among them) passes on
both drivers with the gate open and with the new defaults, except `surfaces_gpu`, which fails on
lavapipe with the gate closed too (not run on the GPU). No path needed a fix.

**On by default since 29 November:** `glyph-weight` (row below). From one snapshot of `0a47211b`,
the same test binaries with the gate open — `glyph_weight_gpu`, `gated_gpu`, `atlas_gpu`,
`titles_gpu`, `text_paths`, `picker_gpu`, `images_gpu`, `world_gpu` (28 tests) — passed first on
lavapipe (Mesa 26.1.2, validation layer 1.4.341 with GPU-assisted validation, no error but naga's
10684), then on the Intel Iris Xe (TGL GT2, Mesa 26.3.1 ANV, the loader confirming the device),
off-screen, each binary under `tools/hang-watch.sh`: all passed, no GPU hang, nothing in the
kernel log. `glyph_weight_gpu` measured the same ink on both (413.1 against 241.1).

**On by default since 29 November (later):** `preview-lines` (row below). From one snapshot of
`928187ff`, with the gate open: the Stage's GPU tests (`atlas_gpu`, `capture_gpu`, `fast_gpu`,
`gated_gpu`, `glyph_weight_gpu`, `images_gpu`, `marks_gpu`, `media_gpu`, `overlay_gpu`,
`partial_redraw`, `picker_gpu`, `preview_gpu`, `slide_gpu`, `spatial_gpu`, `text_paths`,
`titles_gpu`, `world_gpu`) and the Program's `store-preview-lines.case` (`lince-interface drive
--one … --host headless`, in-process so the layer's output was kept; the store miniatures of the
Kanban, the Relation Castle, the Square and the Command Castle, the views that carry the flag).
On lavapipe with validation and GPU-assisted validation: no error but naga's 10684; the case's
pictures byte for byte those taken with the gate open for the plan (`new/store-preview-lines/`).
On the Intel Iris Xe (Mesa 26.3.1 ANV), off-screen, each binary and the case under
`tools/hang-watch.sh`: the same results, no GPU hang, nothing in the kernel log. The one failure
on both drivers is `partial_redraw::packed_summaries_draw_the_same_image` (193 commands where at
most 4 are expected): the gate also opens `shadow`, as described under "Held back"; it passes
with the gate closed.

**On by default since 30 November:** `preview-text` and `clip-chain` (rows below). From one
snapshot of `9def57ce`, with the gate open: the Stage's `atlas_gpu`, `gated_gpu` (its
`clip-chain` test among them), `preview_gpu` and `text_paths`, and the Program's
`store-preview-text.case` and `organ.case` (`lince-interface drive --one … --host headless`).
On lavapipe (Mesa 26.1.2, validation layer 1.4.341 with GPU-assisted validation): all passed, no
error but naga's 10684; the store case's pictures byte for byte the plan's gate-open captures
(`new/store-preview-text/`). On the Intel Iris Xe (Mesa 26.3.1 ANV, `VK_DRIVER_FILES` the Intel
ICD), off-screen, display variables unset, each binary and case under `tools/hang-watch.sh`: the
same results, no GPU hang, nothing in the kernel log. Then with the new defaults (the gate
closed, both paths on) the wire's and the Stage's unit tests, `partial_redraw`, `preview_gpu`,
`text_paths`, `atlas_gpu`, `gated_gpu` and `glyph_weight_gpu` on lavapipe with validation.

**Held back** (still only with `LINCE_UNVALIDATED_GPU=1`):
- `shadow` passes on both drivers, but on by default (the product's radius is 12 px) it puts one
  more draw command before each row shown at Summary or Live: the packed summaries end
  (`partial_redraw`'s packed case: 193 commands where at most 4 are expected), a workspace's
  commands double (`null_host`: 12 for 6 summary chunks) and every row's damage grows by the
  shadow's reach (`images_null`). Those three tests assume no shadow. Before it goes on: decide
  the cost against the speed priority (for example, draw the shadows of a packed list as one
  run), then add it to `VALIDATED` and update the three tests.
- `window-unmap` needs the nested host's window inside a parent compositor that is not the
  owner's session: not run here, where no window or session may be opened.
- `mesh-motion` (row below) is on by default since 2 December: it passed lavapipe with
  validation and the Intel Iris Xe (Mesa 26.3.1 ANV) under the hang watcher, 20 tests, no hang,
  nothing in the kernel log. Its images and bodies are drawn at a moving mesh's rate
  (`lince_world::effect::mesh::moving_rate`: 10 a second at 1 device px per logical px, within
  2 and 30), each held-back one woken for by a timer, not every vblank: the GPU does the work, the
  CPU nothing per picture.

| Path (`unvalidated::path`) | What runs on the GPU with the gate on | Where | With the gate off |
| --- | --- | --- | --- |
| `gradient` | `prim.wgsl` with `Kind::Gradient` and its fragment mode spliced in at translation time: other SPIR-V for the flat, edge, rect and spatial pipelines, and another first-frame cache key. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** | `gpu/gradient.rs` (the splice, its three tests), `gpu/shaders.rs` (`prim_source_for`, `first_frame_key`); Content `Paint::Gradient` (`encode.rs`), the picker's tracks (`crates/controls/src/colour.rs`) | the file's shader, byte for byte; Content encodes no gradient prim; the picker's tracks are the plain slider tracks |
| `appearance-fade` | placement roots written with an opacity below 1 while a placement fades in (appearing: 0 → 1; taking the focus: 0.85 → 1), for native items and program windows; no new shader, pass or command. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use**, and on the KMS host with a window that rides a plane | `stage/appearance.rs` (`fades_due`, `row_appeared`, `write_row_opacity`; two unit tests); hooks in `stage/mod.rs`, `stage/input.rs`, `stage/windows.rs` (DR-91); the Program's `crates/interface/src/appearance.rs` | the values are kept (`Stage::appearance`), no opacity is written, every placement is opaque at once |
| `over-effect` | an item's Live chunks drawn after its effect's Surface prim in the same draw list (existing kinds only: the scrim is a `Rect`); no new shader, pass or command. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** | `scene/drawlist.rs` (`build`, the `stage_row` branch), `stage/mod.rs` (`apply_chunk_patch`: a rebuild when the flag changes); Content `over_effect.rs` and three lines of `encode.rs`; the Program's `crates/interface/src/effect_text.rs` (DR-92) | an item with an effect shows the effect's picture alone, as before; Content keeps no item "over its effect" and encodes as ever |
| `volume-effect` | a volume effect's tile program — the engine's march loop (16, 32 or 64 steps, a constant bound) around the user's `shade(p, t)` — translated by naga, made into an effect pipeline on the `world-effects` worker and drawn in effect slices through the flat effect's ring, budget and Surface prim. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use**, with `LINCE_STAGE_EFFECT_ROOM=off` there as for the flat effects, and calibrate a slice of 64 steps against its worst case | `crates/world/src/effect/volume.rs` (`program`, `tile_wgsl`; four tests), `stage/spatial/volume.rs` (`show_volume_effect`, `tile_program`), three edits in `stage/spatial/effect.rs` (`next_mode`); the Program's `crates/interface/src/effects/volume.rs` and one `match` in `adding.rs` (DR-93) | `show_volume_effect` returns `None`; the worker refuses a volume ("Volume effects are not available yet."); the Program shows no volume effect, as before |
| `embedded-effect` | effect rings whose front image a Content image slot names (the slot's surface record written at each swap, the chunks that name it damaged), drawn by Content's own `Image` prims; the effect path's pipelines and slices, no new shader or pass. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** — above all that the slot names no texture before the first image and after `DropImage`, and that a ring retired by a resize is never sampled | `stage/spatial/effect/embedded.rs` (`show_embedded_effect`, `hide_embedded_effect`), ten edits in `stage/spatial/effect.rs` (`embed`), one line in `stage/images.rs` (`drop_image`), one arm in `stage/mod.rs`; wire `ShellRequest::EffectPreview`; Content `effect_preview.rs`; the Program's `effect_preview.rs`; Records' `shader_block.rs` (DR-94) | the request is counted as ignored; Content builds no preview node; a `wgsl` fence shows its source, as before |
| `mesh-effect` | meshes of up to 4,096 vertices and 12,288 indices made on the CPU from a user's functions, added to a World's mesh arena (`Meshes::add`, the staged uploads) and drawn as item bodies by the World's own passes, the one replaced retired by the frame serial; and mesh pictures (PNG, at most 512 × 320) decoded and uploaded as images. No new shader, pass, pipeline, compute job or device command. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** — a body set, replaced and given back while its World draws (the arena's ranges reused), in a spatial view with shadows on | `crates/world/src/effect/eval.rs` (the interpreter; three tests), `crates/world/src/effect/mesh.rs` (`build`, `shape`, `mesh_data`; four tests), `WorldSync::set_slab_mesh` (`crates/world/src/records.rs`), `Stage::set_effect_mesh`, `has_effect_mesh`, `item_workspace` (`stage/spatial/install.rs`); the Program's `crates/interface/src/effects/mesh.rs` (`Plan`, `picture`, `preview`, `Bodies`), `adding.rs` (`Job::Bodies`, `match_mesh_bodies`), one block in `window.rs`; Content `effect_preview::MeshPreview`; Records' `shader_block.rs` (DR-104) | `set_effect_mesh` returns `false` and no mesh is built: a mesh effect shows flat on its item or on its material, a mesh fence shows its source, as before |
| `backdrop-blur` | one more pass per frame, before the output pass, into an image of the Stage's own per output (the output's format, `COLOR_ATTACHMENT` and `SAMPLED`, 1/4, 1/8 or 1/16 of its size, an element of the scene's texture array): the output's canvas views and workspace holes drawn small with the frame's own set, pipelines and staged commands under a scaled viewport (`set_view_scaled`) and scaled scissors, `CLEAR` or `LOAD`; then one `blit.wgsl` draw of that image under each blurred row of a screen layer in the output pass; the World step's pipelines made in a flat session, for the blit. No new shader or pipeline. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** — the image sits in the texture array of the set its own pass binds (nothing in the pass names it); `LOAD` from `SHADER_READ_ONLY_OPTIMAL` on a damage-filtered frame; a resize and a radius of 0 (the image retired, never sampled again); an abandoned frame | `gpu/backdrop.rs` (`Backdrops`, `step_for`, `small_size`; three tests), `gpu/frame.rs` (`begin_backdrop`, `end_backdrop`, `set_view_scaled`), `gpu/pipelines.rs` (`backdrop_ready`), `stage/compose/backdrop.rs` (`plan`, `Blur::record`, `Blur::draw_layer`, `shared_region`; five tests), nine edits in `stage/compose.rs` (`record`, and `compose`'s follow-up), `OutputDamage::frames` (`scene/damage.rs`), one line in `stage/appearance.rs` (DR-111, DR-112) | the radius reads as zero in `record`: no row is looked at, no image is made, no pass is recorded, the World's step is not asked for, and every frame is drawn as before; `Stage::appearance().blur_radius` is kept and changes nothing |
| `placement-clip` | placement roots that name a clip record of the Stage's own (`RootGpu::m0.w`): the root-level clip of `prim.wgsl` — `clips[root.m0.w]` read against the root's frame in the vertex stage of the flat and the spatial paths, `clip_b` in the fragment stage — which has been in the shader since the first rounds and which no frame has ever drawn with. Every prim of a Sand's member (its chunks, its summary, its proxy, its shadow) is cut by the boxes of the Sands above it that clip or scroll. No new shader, pass or device command: table writes (`tables.clips`, `tables.roots`). **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** — a member half outside its Sand in a flat view and in a spatial one, a nested Sand, a member at another scale, an axis left free (the rectangle reaches 10⁶ px past the member: check the fragment's distance there), a record freed and reused, and a member whose rectangle is empty | `shell/containers.rs` (`layout_clips`, `layout_clip_set`, `layout_shows`; `clip_rect`, `cut_below` and their test), one line in `stage/input.rs` (`hit_in_view`); the Layout panel's `layout_container::overflow_note` (DS-134) | `layout_clips` returns at once: no record is allocated, every root's clip slot stays 0, and a Sand's members show whole past its box, scrolled or not, as before |
| `effect-inputs` | effect tile programs whose immediates are 80 bytes instead of 16 — the image's size and the time as before, then the effect's eight numeric readings (two `vec4<f32>`) and their presence flags (two `vec4<u32>`) — and whose entry point passes the four vectors to a `shade` that takes them after its point and time; the same triangle, the same march for a volume (the plain tile program's text with two places changed), a pipeline layout whose one push-constant range is 80 bytes, and 80 bytes pushed for such a pipeline (`EffectPipeline::inputs` decides both). A reading that changes is other immediates for the same pipeline and one new image. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** — a flat program and a volume of each step count reading a value and a flag from each vector (the block's offsets: 16, 32, 48, 64); a pipeline with the block and one without in the same slice; a reading changed on a program that never reads its time (one new image, no new pipeline); with `volume-effect` open as well for the volume | `crates/wire/src/effect_inputs.rs` (the readings and the line that carries them in a program's text; three tests), `crates/world/src/effect/inputs.rs` (`EffectInputsTileGpu`, `with_inputs`, `program`; four tests), three edits in `crates/world/src/effect.rs` (`check_shade`, `Checked::takes_inputs`, `Program::inputs`), `gpu/world/effect.rs` (`EffectPipeline::with_block`, `effect_tiles`' last argument), `stage/spatial/effect.rs` (`program_for`, `EffectView::inputs`, `Work::inputs`), `stage/spatial/volume.rs` (`tile_program`); the Program's `crates/interface/src/effects.rs` (`Inputs::readings`, `program`), `effects/volume.rs` (`program`), one line in `adding/floating.rs` (DR-113) | the Program writes no readings into a program's text and gives `shade` zero vectors, as before; the Stage reads no line from a text; a `shade` with six parameters fails the check as it always did; every pipeline's block is 16 bytes |
| `effect-readback` | effect views no frame shows — no view, row, slot or prim; an image of at most 256 px a side, the effect path's pipelines and tile slices as they are — and a slice of their own, with no tile, that copies a view's finished image into a host-readable buffer of the image's bytes made on the effects worker: the image from `SHADER_READ_ONLY_OPTIMAL` to `TRANSFER_SRC_OPTIMAL`, one `vkCmdCopyImageToBuffer`, back to `SHADER_READ_ONLY_OPTIMAL`, the buffer to the host; the CPU reads the buffer once that slice has completed. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** — the first image of a flat program and of a volume read back and compared with `shade`; a program that reads its time (one image and one copy for each time its pixels are taken); a size changed between two copies (the old ring and buffer retired, never read again); a readback ended with its copy slice in flight; a readback and an item's own effect of the same program at once | `stage/spatial/effect/readback.rs` (`show_effect_readback`, `effect_readback`, `keep_effect_readbacks`, `effect_readback_turn`, `effect_readback_slice`, `effect_readback_done`; three tests), `gpu/world/effect.rs` (`effect_read`, `effect_read_bytes`), twelve edits in `stage/spatial/effect.rs` (`EffectView::readback`, `InFlight::copy`, `Job::ReadBuffer`, the hooks in `effects_turn`, `effect_poll`, `effect_swap`, `effect_programs_landed`, `effect_wants`, `remove_effect_view`); the Program's `crates/interface/src/canvas_host/physical/pixels.rs`, `adding.rs` (`Job::ProjectedEffects`) (DR-114) | `show_effect_readback` returns `false` and counts the request as ignored; no readback view, buffer or copy slice exists (`Effects::readback_views` stays 0: one branch a turn); a projector window shows an assigned placement's caption, cards and mesh picture, as before |
| `glyph-weight` | `prim.wgsl`'s glyph fragment paths (atlas and curve) with their coverage passed through an sRGB decode and encode (`glyph_weight`: two `pow` calls per fragment), against black behind light text and white behind dark: the old interface's text weight (linear-light blending) while everything still blends in encoded space; other SPIR-V for every flat and spatial pipeline, another first-frame cache key. **Validated 29 November** (lavapipe, then the Intel Iris Xe, Mesa 26.3.1 ANV, under the hang watcher: all passed, no hang): in `VALIDATED`, on in every process | `shaders/prim.wgsl` (`glyph_weight`), `gpu/shaders.rs` (`prim_source_for_file`, `first_frame_key`); `tests/glyph_weight_gpu.rs` | the `GLYPH_WEIGHT` constant false: coverage blended in encoded space as before, lighter text on dark panels |
| `preview-lines` | `prim.wgsl`'s rect vertex path with every border that has a width raised to at least 0.6 device px (`PREVIEW_MIN_LINE`) in views flagged `VF_PREVIEW_LINES`: the store's miniatures (a preview that builds its part), as the old store's scaled copy drew them; since 2 December also a `Rect` with no border width but a border colour (all four sides: the Square at "Sand border thickness" 0, whose fill is the row's colour in Lince Dark), in that colour — a value change inside the same branch (one more test of the style's widths and colour alpha), not yet run under validation; other SPIR-V for every flat and spatial pipeline, another first-frame cache key. **Validated 29 November** (lavapipe, then the Intel Iris Xe, Mesa 26.3.1 ANV, under the hang watcher: all passed, no hang): in `VALIDATED`, on in every process | `shaders/prim.wgsl` (`PREVIEW_LINES`, `VF_PREVIEW_LINES`), `gpu/shaders.rs` (`preview_lines`, `first_frame_key`), `scene/types.rs` (`view_flags::PREVIEW_LINES`), `shell/view.rs` (the flag for a preview that builds) | no view is flagged and the constant is false: a miniature's borders at their scaled width, the thinnest fading out |
| `preview-text` | `prim.wgsl`'s glyph path drawing glyphs of 1 to 3.5 device px per em (`PREVIEW_MIN_PPEM`; elsewhere culled under 3.5) in views flagged `VF_PREVIEW_TEXT` (the store's miniatures, with `preview-lines`): never the exact rasters or the curves at that size, only the smallest ladder raster (5.66 px) laid at the glyph's size, its fragment averaging the raster over each pixel's footprint (4 × 4 taps clamped to the glyph's texels: the faint text of the old store copy); the CPU asks for that bucket for such text in a flagged view (`ExactAtlas::ensure_ladder_from`). Other SPIR-V for every flat and spatial pipeline (with the gate closed too: a branch never taken), another first-frame cache key; nothing per frame at rest (the miniatures are drawn when they change). **Passed lavapipe 29 November** (Mesa 26.1.2, validation layer 1.4.341 with GPU-assisted validation: no error but naga's 10684): `atlas_gpu`, `gated_gpu`, `preview_gpu`, `text_paths` with the gate open and closed, and the Program's store preview case with the gate open (layer log kept with `VK_KHRONOS_VALIDATION_LOG_FILENAME`). **Validated 30 November** (again on lavapipe, then the Intel Iris Xe, Mesa 26.3.1 ANV, under the hang watcher: all passed, no hang): in `VALIDATED`, on in every process | `shaders/prim.wgsl` (`PREVIEW_TEXT`, `VF_PREVIEW_TEXT`, `small` in `glyph_select`, the averaged atlas sample in `fs_main`), `gpu/shaders.rs` (`preview_lines`, `first_frame_key`), `scene/types.rs` (`view_flags::PREVIEW_TEXT`), `shell/view.rs` (the flag), `text/exact.rs` (`ensure_ladder_from`, `PREVIEW_MIN_PPEM`), `stage/mod.rs` (the ask) | no view is flagged and the constant is false: a miniature's text under 3.5 px per em is not drawn, as before |
| `clip-chain` | `prim.wgsl`'s two vertex paths (flat and spatial) walking a prim's clip records outward from its clip's `parent` (`clip_chain`: at most eight records, a constant bound; each further one's four corners mapped into the first's node space) into a third clip, `clip_pos_c` / `clip_c` (two more varyings), multiplied in the fragment stage as the other two (DR-116): a box that clips inside a scroll area is cut by the area's viewport too. Other SPIR-V for every flat and spatial pipeline (the two varyings with the gate closed too, written 0 and never read), another first-frame cache key; nothing on the CPU per frame. **Validated 30 November** (`gated_gpu` with its own test, `atlas_gpu`, `preview_gpu`, `text_paths` and the Program's `organ.case` and `store-preview-text.case`: lavapipe with validation, then the Intel Iris Xe, Mesa 26.3.1 ANV, under the hang watcher: all passed, no hang): in `VALIDATED`, on in every process | `shaders/prim.wgsl` (`CLIP_CHAIN`, `clip_chain`, the two vertex sites, `fs_main`), `gpu/shaders.rs` (`preview_lines`, `first_frame_key`), `stage/mod.rs` (`ClipGpu::parent` written); wire `PropPatch::AddClip::parent`; Content `encode.rs` (`node_clip`, `owner_props`, `publish_item`), `harness.rs` (`clip_shows`) | the constant is false: each prim is cut by its own clip and its placement's only, so a clipping box scrolled half out of its area draws past the viewport, as before |
| `mesh-motion` | a moving mesh effect's stages as one WGSL program, its time the one immediate (DR-117): the picture on a flat canvas drawn by a mesh pipeline into an embedded effect view's ring (a vertex stage that makes each triangle corner from the vertex index, no vertex buffer; a depth image per ring, reversed Z), at most once a frame of its output while in view; the body in 3D written by a compute dispatch into a buffer of its own and copied into the mesh's arena range before each frame of a view whose cull keeps it. New SPIR-V, pipelines, a compute pipeline and device commands (dispatch, copy, barriers). **Passed lavapipe 2 December** (Mesa 26.1.2, validation layer 1.4.341 with GPU-assisted validation: no error but naga's 10684): `gpu::world::effect::mesh` and `gpu::world::motion` (ignored GPU tests: the body's vertices within 2 × 10⁻³ of the CPU's), `tests/mesh_motion_gpu.rs` (2), `gated_gpu`, the unit tests. **Pending:** the Intel Iris Xe under the hang watcher, and the measurement | `crates/world/src/effect/mesh/gpu.rs` (`recipe`, `program`; four tests), `Geometry::motion`, `Culled::shows_mesh`, `Records::slab_mesh`; `gpu/world/effect/mesh.rs` (`EffectPipeline::mesh`, `mesh_tiles`), `gpu/world/motion.rs` (`BodyGpu`, `record_body`), `stage/spatial/motion.rs` (`Motions`, `motion_frame`, `record_motion`), edits in `gpu/world/effect.rs` (the ring's depth), `stage/spatial.rs`, `stage/spatial/effect.rs`, `stage/spatial/install.rs`, `stage/mod.rs` (`continuous`); the Program's `effects/mesh.rs` (`picture_recipe`, `body_recipe`, `camera`), `effects/mesh/flat.rs` (`Picture::Gpu`) | the Program writes no recipe: the CPU's picture (the old preview camera) about ten times a second while in view, and in 3D the body is the mesh at time 0, as before |
| `material-texture` | a material's texture from a local picture (`Texture::Asset`, kept by the Program as `<data>/assets/<id>/source.png` at most 1,024 px a side): decoded on the imports worker (PNG, JPEG or WebP, at most 8 MiB, made at most 1,024 px a side), its mips built in linear light and written whole into an sRGB image of its own through the driver's host image copy (`ImageTexture::written`, render's DR-81: no upload buffer, no copy command, shader-readable before any set names it), named by the lowest free of its World's 64 texture slots (binding 7 of the world set, the sets made again over the same buffers as DW-31's), the material's texture index set (W-81); the slot named nothing again and the image retired past its frames when no material names it. A device without host image copy keeps the colour (the texture reported failed). **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** — `gated_gpu`'s `a_materials_local_texture_colours_a_cards_face`; a texture freed while a frame samples it; a texture beside an albedo effect in the same World | `stage/spatial/install.rs` (`decode_texture`, `import`'s texture arm, `land_texture`, `free_textures`, `Assets::textures`, `FromRecords::textures`; one test), `gpu/textures.rs` (`ImageTexture::view`), `stage/spatial/effect.rs` (`set_world_textures` visible to `install`); World `records.rs` (`WorldSync::enable_textures`, `texture_ready`, `texture_failed`, `take_freed_textures`, `AssetKind::Texture`; one test); the Program's `canvas_host/item.rs` (`package_texture`, `PlacementEdit::ImportTexture`/`Texture`/`RetryTexture`) and the Item controls' local texture rows | `enable_textures` is never called: no texture is asked for, and a material naming one shows its colour, as before |

**Numeric readings as data, and an effect's picture for a projector** (DR-113, DR-114; the
last render agent of the port, 28 November; code and `cargo check` only, nothing run):

- **The readings travel in the program's text** as one comment line
  (`lince_wire::effect_inputs::marked` / `split`), as the volume mode's steps do. Every way an
  effect reaches the Stage hands it a text (an item's effect, a material's, an embedded
  preview's, a readback's), and all of them end in `Effects::program_for`, which takes the
  line off before it looks for the program. So no call, wire request or Content type changed.
- **A user's own program** may take the readings: `fn shade(uv: vec2<f32>, t: f32, numeric0:
  vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32>` (a
  volume: `p: vec3<f32>` first). The product's programs read them through `ShaderInputs`; the
  Program's adapter writes a `shade` of that shape that passes them on.
- **Only an effect with a reading takes the new path:** with the gate open, a program whose
  effect has no bound slot present keeps the plain `shade(uv, t)`, the 16-byte block and the
  pipeline it had.
- **A readback is asked for by its item** (`Stage::show_effect_readback(item, source, steps,
  size, frozen, report)`), polled with `Stage::effect_readback(item)` (the last pixels read;
  the poll keeps it in demand for 3 s and lets a program that reads its time draw its next
  image), and ended with `keep_effect_readbacks(&items)` or by not being asked for in 10 s.
  At most 16 at once. `EffectPixels` carries the report of the program that drew it.
- **Left:** the quantity and the item's size are still constants of the program's text (a
  quantity that changes is a new program, as before); a readback's picture is the effect at
  its own small size, not the item's pixels as shown (an effect that reads `inputs.size`
  gets the item's size all the same, a constant of its text); the mesh mode's albedo program
  takes the readings like a flat one, its geometry reads them on the CPU (DR-104).
- **Written for the validation, never run:** two GPU tests beside the tile test in
  `gpu/world/effect.rs` — `an_effect_reads_its_numeric_readings_from_its_tiles_block` (a flat
  program and a volume read a value and a flag from each vector; a plain pipeline beside
  them) and `an_effect_image_is_copied_out_whole_for_the_cpu` (`effect_read` gives the bytes
  the scaffolding's own copy gives) — both `#[ignore]`: lavapipe with validation and
  GPU-assisted validation first, `LINCE_UNVALIDATED_GPU` not needed for them (they call the
  gated functions directly). The Stage-level paths (a text carrying the line; a readback
  view polled) have unit tests of their pure parts only: their GPU tests are to be written in
  `tests/spatial_gpu.rs` when the paths are first run.

**The mesh mode as geometry** (DR-104, 28 November night; code only, never compiled or run): the
user's `generate_vertex`, `deform_vertex` and colour at a point are evaluated on the CPU, per
vertex, by an interpreter with fuel (`lince_world::effect::eval`), so the mode has no GPU code of
its own. Shown as a picture in an item ("Rotate 3D preview"; a mesh `wgsl` fence) and as the
item's body in a 3D view, lit and shadowed by the World. To validate: the unit tests of the two
World files first (no GPU), then a null-host test that sets a body
(`Stage::set_effect_mesh(workspace, placement, Some(&shape(Shape::Sphere)))`) on a card of a
records World and reads the object's mesh, then the same in `spatial_gpu` on lavapipe with
`LINCE_UNVALIDATED_GPU=1`. **Known gaps:** the stages run once, at time 0 (a deformation that
reads the time is still; C8's per-frame deform job is not built: new GPU code); (the numeric
bindings reach the stages since codex's round: `mesh::Inputs::numeric`); the stages' findings show under a fence's picture but are
not marked in the effect editor; the Shader Castle's own preview pane
(`crates/spaces/src/shader/preview.rs`, codex's) does not call
`effects::mesh::preview` yet (`Plan::of_effect` takes a Record's settings); a body is the
card's box stretched, not the old free-standing anchored instance; a mesh preview has no
texture, opacity or PBR parameters of the old `lighting.rs` (the World's material gives them).

**Left of the effect lines** (28 November night): the volume marched for a spatial view's
camera against the world's depth (DR-93 is the picture of the cube); an embedded preview
following more than one view (DR-94); the mesh gaps above.

**The appearance values** (DR-91): `Stage::set_appearance` / `Stage::appearance` hold the edit
panel's shadow radius (0–32), background blur radius (0–24) and fade (0–200 ms). The shadow
radius is read by the shadow stream (DR-103, path `shadow`) and the blur radius by the backdrop
blur (DR-112, path `backdrop-blur`; "Workspace holes and backdrop blur" below), each behind its
gate: with the gates closed the two fields change nothing on screen.

To validate `gradient`: `gpu::gradient::tests` first (the splice fits; naga translates it for
both stages, flat and spatial), then a GPU test beside `tests/picker_gpu.rs` drawing
`Prim::rect(Kind::Gradient, …)` with a style of `colour2` and `params[0]` and reading the two
ends and the middle, on lavapipe with `LINCE_UNVALIDATED_GPU=1`.

## From the hosts' port (28 November evening; additive, code only, never compiled or run)

The tray, display magnification, display modes and the font taken while running; decisions
DS-124 on. Each bullet is additive; nothing here was compiled or run.

- **A close reaches the Program; a host hides and shows its windows** (DS-124).
  `Stage::take_close_request` (`stage/input.rs`) hands `HostEvent::Close` over once;
  `Stage::set_host_shown(shown, token)` calls `Host::set_shown` (`host/mod.rs`, default
  `Shown::Unsupported`). The Program's side is `crates/interface/src/tray.rs`.
- **The nested host** (`host/nested.rs`): `set_shown`, `Visibility`, `Out::in_present`,
  `unmap_when_drained`, `remap_round_trip`; events of its own wait in `queued` and make
  `before_block` answer true. `gpu/wsi.rs`: the activation global on the tap
  (`WaylandTap::activate`), `WaylandTap::sync`, `REMAP_OUTPUT`, `SurfaceTap::unmap` and
  `remap`. `Cargo.toml`: `wayland-protocols`' `staging` feature (the activation protocol).

- **Display magnification** (DS-125): the rules in `crates/wire/src/magnify.rs` (range, step,
  the part shown, the mapping with quarter turns; re-exported as `lince_stage::host::magnify`),
  `Host::set_magnification` (default: refused), `Stage::set_output_magnification`,
  `output_magnification`, `pointer_output` (`stage/input.rs`; `Seat::magnification`). No
  GPU-path code: the physical session's host shows a part of the same picture on its plane
  (host-drm's H-27). The Program's side: `crates/interface/src/desktop_settings.rs`.

- **A display's mode as a trial** (DS-126): `host::OutputMode`, `Host::output_modes` and
  `Host::set_output_mode` (defaults: none, refused); in `stage/input.rs` `MODE_TRIAL_NS`,
  `ModeTrial`, `Seat::mode_trial`, `Stage::output_modes`, `try_output_mode`,
  `output_mode_trial`, `keep_output_mode`, `revert_output_mode`, `mode_trial_tick` (one line
  in `input_tick`, one `match` in `input_deadline`). No GPU-path code of the Stage's: the
  physical session's host sets the mode on its helper thread (host-drm's H-28) and reports
  `OutputChanged`, which the Stage already handles.

- **A whole display arrangement as one trial; saved choices while running** (DS-133; the
  displays' port, later the same evening; code only, never compiled or run). New file
  `stage/displays.rs`: `OutputAsk`, `plan` (pure, five unit tests), `Stage::output_state`,
  `test_arrangement`, `try_arrangement`, `arrangement_trial`, `keep_arrangement`,
  `revert_arrangement`, `set_output_saved`, `ARRANGEMENT_TRIAL_NS`. In `host/mod.rs`:
  `OutputState`, `OutputChange` (`needs_trial`), `Host::output_state` (default: none) and
  `Host::change_output` (default: refused). Hooks in shared files, one or two lines each:
  `pub mod displays;` (`stage/mod.rs`); in `stage/input.rs` `Seat::arrangement_trial` and its
  default, one `match` in `input_deadline`, one line in `input_tick`, and `try_output_mode`
  refusing while an arrangement is tried.
  - **The rule a later change must keep:** `Host::set_output_mode` and a
    `Host::change_output` whose change `needs_trial` (a display off or on, a turn) are called
    only from the two trials, after the deadline is armed. `set_output_saved` is the one
    direct way in, and it refuses those.
  - **No GPU-path code and no new gated path:** a turned picture is the host's plane property
    (host-drm's H-29, under its "Never run"); the Stage composes what it always did.
    **Quarter turns** (28 November night) **are the host's too** (host-drm's H-30, item 5 of
    its "Never run"): the host describes the output with its sides exchanged and the Stage
    draws that picture like any output of that size — no line of the Stage changed, and no
    path was added to `lince_wire::unvalidated::PATHS` (its count stays 13). **A turn drawn
    by the Stage** (hosts whose planes cannot turn) **is not built**; if it is, it goes
    behind `lince_wire::unvalidated` with a name in `PATHS`: validate on lavapipe
    (validation and GPU-assisted validation) before first real-GPU use.
  - **To check first when it compiles:** `plan`'s closures over `states` (a `Copy` state read
    through an index), `revert_arrangement`'s loop, and that `input_deadline` sees the
    arrangement's deadline.
  - **Left:** a trial put back at the Stage's shutdown; an output that is off keeps its
    workspace out of reach until it is on. The colour mode is stated by the editor (SDR sRGB,
    the only one any host composes): HDR composition is a rendering path nobody wrote blind.

**Gated path of this port** (`lince_wire::unvalidated`, `LINCE_UNVALIDATED_GPU=1`):

| Path | What runs with the gate on | Where | With the gate off |
| --- | --- | --- | --- |
| `window-unmap` | the nested host's windows unmapped under their live swapchains when the window closes to the tray (a commit with no buffer once no present is on its way), and mapped again for "Show" (three round trips before the first present). No shader, pass or device command; the swapchain's surface loses and regains its role state. **Validate on lavapipe before first real-GPU use**, inside a nested parent compositor that is not the owner's session: hide and show twenty times, with a frame in flight at each hide, and read the parent's log for `unconfigured_buffer` | `host/nested.rs` (`set_shown`), `gpu/wsi.rs` (`SurfaceTap::unmap`, `remap`) | the parent is asked to minimise the window and the Stage goes on presenting; a parent without minimised windows leaves it where it is |

Not checked anywhere: that Mesa's Wayland swapchain presents again to a surface that was
unmapped and mapped under it (its buffers are released by the parent at the unmapping; the
present after the new configure attaches one again).

## Render's drawing lines of the port (second render agent, 28 November; code only, never compiled or run)

Decisions DR-100 onwards in [`DECISIONS.md`](DECISIONS.md) (numbered from 100 so they never
meet the first render agent's). Nothing here was compiled, run or validated: `main` makes one
compile pass.

**Built, no gate (data through existing drawing):**

- **The canvas pattern** (DR-100, DR-115): `shell::Background::strength` is the old
  `CanvasPattern` ÷ 100, drawn as the old pattern — each line only that share of a cell's edge
  around every crossing (`GridParams::reach`, `grid.wgsl`): full lines at 1, Comfy Pink's and
  Moss's crosses at 0.25 and 0.4, no grid at 0; the step doubled under 16 logical px a cell and the
  thickness in logical px, as the old canvas; the Program's `Canvas::pattern`
  (`crates/interface/src/background.rs`, the Customization page's pattern slider).

**Built, gated — each path: validate on lavapipe (validation and GPU-assisted validation)
before first real-GPU use, then on the GPU under the hang watcher; then take its name out of
`unvalidated::PATHS` and its test out of the code:**

| Path (`unvalidated::path`) | What reaches the GPU with the gate on | Where | With the gate off |
| --- | --- | --- | --- |
| `overlay` | two more streams of Stage-encoded prims per workspace, each one `quads` command of the general pipeline: root-direct `Line` prims of style 0 on one root per workspace, and screen-sized `Glyph` prims on a root per label; in a 3D view, an Area's depth as eight `Line` prims on three rotated roots derived from its placement's (DR-102), drawn by the spatial pipeline; those roots are slots past the placement rows and the live rectangles (`OVERLAY_ROOT_BASE`, up to 1,024 more slots of the roots table). No new shader, pass or device command. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** | `stage/overlay.rs`, `scene/overlay.rs`, `scene/drawlist.rs` (`push_overlay`), `stage/compose.rs` (the pass, `text_landed`), `stage/titles.rs` (`want`, `shaped`, the root pool) | `set_overlay_of` keeps nothing: every overlay is empty, the pass is one branch, nothing is encoded |
| `shadow` | one root-direct `Shadow` prim per placement of a workspace in a stream of the Stage's (the existing shadow fragment path, never yet drawn from a root-direct prim), drawn by one more `quads` command of one instance before each row shown at Summary or Live and each window; the Stage's styles 3 to 34, one per whole radius, written when first used. No new shader, pass or device command. **Validate on lavapipe (validation and GPU-assisted validation) before first real-GPU use** | `stage/overlay.rs` (`shadow_wanted`, `shadows_stale`, `encode_shadows`, `shadows_changed`), `scene/overlay.rs` (`encode_shadows`, `shadow_style`), `scene/drawlist.rs` (the `shadow` closure of `build`), `stage/compose.rs` (`encode_streams`, the damage pads), `stage/mod.rs` (`damage_row`'s pad), `stage/appearance.rs` (the hook in `set_appearance`) | the radius wanted is 0: no stream, no command, no damage padding; items and windows have no shadow, as before |

**The shadows** (DR-103) read the user's radius (`Stage::appearance().shadow_radius`; the
Program gives it, `crates/interface/src/appearance.rs`). To validate: `drawlist` and `overlay` unit
tests, then a GPU test beside `tests/picker_gpu.rs` with `LINCE_UNVALIDATED_GPU=1` — two
overlapping items with a radius of 12, reading a pixel in the upper one's shadow over the lower
one (darker), one outside every shadow (unchanged) and one inside the upper item (unchanged);
then move the upper item and read the pixel its shadow left (restored: the damage pad). Check
the fullscreen paths too (`direct_candidate`, `covering_surface`, the overlay planes): a covering
window now has a shadow command of its own before its surface command.

**The overlay** (DR-101) serves three components: a relation's name on each arrow
(`components::protein`'s arrows effect, `OverlayShape::EdgeLabel`, names from
`lince-records`' `rules::tints`), Inspection's marks (`lince-insight`'s `inspection::marks`) and
a drawn Area's depth in a 3D view (`OverlayShape::Volume`, DR-102, sent by
`crates/interface/src/areas.rs`; validate it in a spatial view on lavapipe: the eight edges of the box
below a declared Area, following it as it is moved and turned).
Content's call is `World::set_overlay(owner, workspace, shapes)`; `World::overlay_drawn()` says
whether the gate is open. To validate: a null-host test first (send `SetOverlay` with an
`EdgeLabel` between two declared items and a `Line`, compose, read `Stage::view_prims` for the
`Line` and `Glyph` prims and the roots table at `OVERLAY_ROOT_BASE`; move an end and see the
label's root follow with no new arena range), then the same on lavapipe with
`LINCE_UNVALIDATED_GPU=1`, reading the pixels at the arrow's middle.

**Known gaps of the overlay:** listed in DR-101 (atlas eviction, rotated cameras, spatial
views, no culling).

**Port lines of this agent — ticked:** `relation_castle.rs`, `inspection/drawing.rs`,
`inspection/preparation.rs`, `topology/areas.rs`, `topology/compositor.rs`,
`topology/compositor/shadow_input.rs` (dropped with its reason, DR-103),
`topology/surface_budget/ui.rs` (no GPU work: `crates/interface/src/rendering.rs`, the memory ledger
in words on the edit panel's Park tab).

**Not built, and what each needs (four lines stay unticked):**

1. **Backdrop blur — since built another way, gated: DR-111, DR-112 and the section "Workspace
   holes and backdrop blur" below; what follows is the first reading, kept for its reasons.**
   (`topology/compositor/blur.rs`, `blur/draw.rs`; the saved blur radius,
   `Stage::appearance().blur_radius`, was read by nothing.) It cannot be data through
   existing drawing: the picture behind an item must be read while the same frame is drawn.
   What it takes, all behind a new gate name: (a) the output pass ended at the first blurred
   row of a list, the target's damaged part copied into a sampled image of a fraction of its
   size (a blit with linear filtering), the pass begun again with `LOAD`; (b) a prim that
   samples that image over the row's box (a `Surface` prim on a surface slot of the Stage's
   whose record names the copy is enough for a first form: the blit's own filtering at a
   quarter or an eighth of the size is the blur; a separable Gaussian in `prim.wgsl` or a
   small pass of its own is the second form); (c) `Segment` in `scene/drawlist.rs` gaining the
   "backdrop" kind its comment already names, so `record` knows where a list is cut; (d) which
   rows are blurred — Content marks an item translucent (no such mark exists; a window is when
   its buffer has alpha and no opaque region); (e) the governor's tiers switching it off, and
   the old refusals (target, budget) as a status. The cut of the pass touches `gpu/frame.rs`
   and `stage/compose.rs`'s `record`: read those two whole before starting; nothing of it was
   begun here, so no half-path is in the tree.
2. **A workspace hole** (`topology/holes.rs`, `holes/backgrounds.rs`; `Content::Portal` is
   never placed, and the Areas tab's hole option waits for it — `area_panel.rs` stays unticked,
   no control was added). A hole is a second **view** of the output: the workspace before, with
   its own background, its target the hole's device rectangle and its camera the main view's
   moved by the two targets' centres over the zoom, so both workspaces line up. Drawing then
   needs nothing new (`record` draws each `ViewFrame` in its target with its grid; the views
   of an output are drawn bottom up, DR-16), and the lower workspace's items are demanded
   because the view is in its `shown_by`. What it takes: (a) a view kind of its own
   (`ViewKind::Hole`), kept out of every place that takes "the canvas view of an output" —
   most are the shell's (`stage/input.rs`, `shell/workspaces.rs`, `shell/view.rs`): each use of
   `outputs[o].views` and `is_overlay()` must be read; (b) its target and camera set from the
   Area's row every frame before the view loop of `compose`, the target inset by the Area's
   own band so the Area can still be grabbed, empty while the Area is off the output;
   (c) `view_at` and `hit_for` taking it above the canvas view inside its target, which is
   "clickable only where it shows"; a pan or zoom begun there must go to the main view;
   (d) `MAX_VIEWS_PER_OUTPUT` is 4 and a Park output uses several for its screen layers: the
   constant sizes per-frame arrays and the fast path's entries (`gpu/frame.rs`); (e) a
   rectangle only — a round or drawn Area's hole needs a clip on the view, which no view has.
   No GPU path is new, but (a) to (d) are changes to the shell's half, to be agreed with it.

**For whoever compiles this agent's code first** (none of it has been through `cargo`): the
places most likely to need a touch are `stage/overlay.rs` (borrows around `self.titles.shaped`
while prims are pushed), `scene/overlay.rs`'s tests (the placement table's `push`), and
`scene/drawlist.rs`'s `shadow` closure beside `close`.

## Workspace holes and backdrop blur (third render agent of the port, 28 November night; code only, never compiled or run)

Decisions DR-110 onwards (the mesh agent took DR-104 in the same hours). The two items of the
list above, "Not built, and what each needs", are this section's.

**A workspace hole — built, no gate (no GPU path is new), DR-110.** Ticked:
`topology/holes.rs`, `topology/holes/backgrounds.rs`, `area_panel.rs`.

- **The Stage:** `shell/holes.rs` (the records, `set_hole`, `place_holes` once a turn,
  `aim_hole` once a frame, `hole_view_at`, `holes_probe`; two unit tests of its arithmetic).
  `ViewKind::Hole`, `View::is_hole`, and `View::is_overlay` meaning "not a canvas view"
  (`shell/view.rs`); the demand of a hole's rows (`View::update`). Hooks, each a few lines:
  `stage/mod.rs` (the request's arm), `shell/mod.rs` (the module and `Shell::holes`),
  `shell/screen.rs` (`screen_forget`), `stage/input.rs` (`view_of_row`, `hit_with`, the tick's
  `place_holes`), `stage/compose.rs` (`BASE_VIEWS_PER_OUTPUT`, `holes_last`, the view loop's
  order, the grid of a hole and the grid's cut in `record`).
- **The wire and Content:** `ShellRequest::Hole`; `World::hole` (`crates/content/src/place.rs`).
- **The components and the Program:** `Spec::hole`, `Entry::hole_shows`, `hole_part`
  (`crates/workspace/src/areas.rs`), the Areas tab's "Hole to workspace below"
  (`areas/page.rs`), saved as `area.hole`, sent by an effect of `crates/interface/src/areas.rs` with
  the workspace `crates/interface/src/workspace.rs` `before` names.
- **Its limits and what to test first** are in DR-110 (a rectangle only, one level, no hole in
  an output capture; the null-host and GPU tests to write).
- **For whoever compiles it first:** `shell/holes.rs` `keep_hole_below` (a closure over
  `self.shell.views` while `self.outputs[o]` is borrowed mutably), `hit_with`'s `let` chain
  (`Hit` must be `Copy` for the `matches!` before the `return`), and `compose`'s
  `for &k in &order[..view_count]`.

**Backdrop blur — built by the next render agent of the port (28 November night; code only,
never compiled or run), behind the gate name `backdrop-blur`.** Ticked:
`topology/compositor/blur.rs` and `blur/draw.rs`. DR-111 is the design, DR-112 what was built and
why; the row in "Gated GPU paths" above lists the files. The design, and how it differs from
item 1 of the list above:

- **The target cannot be copied on the nested host:** its swapchain images have
  `COLOR_ATTACHMENT` usage only (`gpu/swapchain.rs`), so "cut the output pass, copy the target"
  needs another swapchain usage flag (every swapchain is then made another way) and
  `vkCmdBlitImage`, which nothing uses yet. Outside the damage scissors the target also holds
  finished pixels of an older frame, so only its damaged part could be copied.
- **So the backdrop is drawn, small, before the output pass:** one image per output in the
  target's format at 1/4, 1/8 or 1/16 of its size (`Image::new`, `COLOR_ATTACHMENT | SAMPLED`,
  `TextureSet::place_external`), a pass modelled on `begin_capture` / `end_capture` that draws
  the canvas views and holes with scaled targets and a scaled grid, and `FrameEncoder::blit`
  (the world layers' call, the linear sampler) under each blurred row's box in the output
  pass. No new shader or pipeline; the new GPU code is the pass pair, the image and the blits,
  all behind a new gate name (`backdrop-blur`).
- **Which rows are blurred, as built (first form):** the rows of a screen layer shown at
  Summary or Live, not rotated and not opaque — a placement opacity below 1, a native item
  that names no opaque rectangle, a window with no occluder — with no other screen-layer row or
  preview under their box, at most 32 an output, while the user's radius is above zero.
  **Still open:** Content never sets `ItemUpdate::opaque`, so every native row of a screen
  layer counts as not opaque (an opaque panel paints over its blit; an item whose box is larger
  than what it paints shows the blurred canvas in the rest of the box). Content saying what an
  item covers, or which items have a backdrop, closes it; a translucent window on the canvas
  still needs the cut inside a list.
- **How a frame goes** (`stage/compose.rs` `record`, `stage/compose/backdrop.rs`): `plan`
  before the encoder (the rows; the World step asked for, since it makes the blit's pipeline;
  the image made, kept or given back) → the frame's region shared by both passes
  (`shared_region`: the damage for the older of the target and the backdrop, on whole texels,
  one texel wider) → the rows' first commands found while the views are staged → `Blur::record`
  after the uploads and before `begin_pass` → `Blur::draw_layer` in the screen layer's draw →
  `backdrop_follow_up` at the end of `compose`.
- **The wire to the Program is the one that was there:** `crates/interface/src/appearance.rs` gives
  the saved radius with `Stage::set_appearance`; a changed radius now damages every output.
- **Left:** the open half above; the Gaussian (DR-111's second form: the backdrop is a
  point-sampled small picture under a tent one texel wide, and small text shimmers in it); no
  blur in a frame with a 3D view, in a capture, over a rotated row or behind a row on the
  canvas; no GPU test is written (DR-112 lists what to check, in order).
- **For whoever compiles it first:** `record`'s filter closure now also borrows `blur`
  mutably (beside `first`, `streams`, `skipped`); `backdrop::plan` takes `gpu`, `bindings` and
  `pipelines` before `frames.begin` borrows the last two; `compose` reads `recorded.region`
  after `recorded.submitted.fence` was moved out (a partial move); `stage/compose/backdrop.rs`
  is a child module of the file `stage/compose.rs` and reads its private `pieces_around`,
  `covered_from` and `MAX_PIECES`; `Backdrops::ensure` borrows `bindings.backdrops` and
  `bindings.textures` at once (two fields).

## The port's CJK face and container overflow (28 November night; code only, never compiled or run)

Two lines of the port: `theme/cjk.rs` and the overflow left of `layout/engine.rs`.

**A face that comes while running** (`theme/cjk.rs`; the whole is in `crates/interface/HANDOFF.md`,
"The CJK face on first need"). No GPU path is new: the face is data to the glyph raster path.
- `crates/wire/src/fonts.rs`: `FontDb` has one late slot (`late_id`, `late`, `set_late`), an
  `Arc<OnceLock<Face>>` every clone shares; `face(id)` answers it once set, with no lock. The
  file also holds `LATE_SCRIPTS`, `is_late_char` and `needs_late_face`.
- `text/raster.rs` needed nothing: it reads faces through `FontDb::face`.
- `text/shape.rs`: `Shaper::take_late` registers the late face under its id and names it the
  fallback of `LATE_SCRIPTS` (the Stage's shaper has no other fallback); `Shaper::new` calls it.
  `text/titles.rs`: `TitleShaper::shape` looks at the slot once per title until it is set, then
  takes the face and drops the kept titles that hold its characters.
- **Left:** the Stage's stand-in titles resolved before the face came (`stage/titles.rs`) keep
  their boxes until Content builds the item; nothing tells the Stage that the face came.

**A container's overflow** (`layout/engine.rs`, DS-134; all in `shell/containers.rs`, with
three hunks in `stage/input.rs`).
- **Scroll** (placement work, on in every run): `Layouts::scroll` and `scroll_max`; the solve
  finds how far each container's members can go (`scroll_max` over `extent_of`) and places
  them less the offset; `layout_carry` (the old body of `layout_ride`) does the same without
  solving. The wheel: one arm in `pointer_axis` for an element inside a scrolling container
  that takes no wheel itself (`layout_scrolls`, `layout_scroll_by`), and one test before the
  zoom for a container whose box lets the pointer through (`layout_has_scrollers`,
  `layout_wheel_in`). `Stage::layout_scroll(container)` reads the offset and its limit;
  `Stage::layout_counts()` the solves, scroll steps and clip writes. Not saved.
- **Clip** (gated: `placement-clip` in "Gated GPU paths"): `layout_clips` walks a tree and
  gives each element the rectangle the containers above leave of it (`cut_below`,
  `clip_rect`), in a clip record of the Stage's own named by the element's root
  (`layout_clip_set`: `tables.clips`, `placements.clip`, a root write, damage of its box).
  Called at the end of a solve, after a scroll, when an element is taken out or forgotten, and
  when a cut member starts moving under the pointer (`layout_ride` lifts it: no clip until
  `layout_moved`). `layout_shows` keeps the pointer off the part cut away (`hit_in_view`).
- **With the gate off** a scrolled container's members slide past its box: Scroll without its
  cut. The Layout panel says so (`crates/workspace/src/layout_container.rs`,
  `overflow_note`).
- **To check first when this compiles and runs:** (a) the wheel over a member below Live
  passes through it (`hit_content`) and must reach the container by the second test; (b) a
  scroll step on a container with many members is one root write and one `anchors_ride` per
  member — measure it at 100 members; (c) `layout_clip_set` writes a root after
  `resize_item`/`move_item` wrote it in the same solve: two writes of one root in a turn, one
  upload; (d) the lifted member: `anchors_ride` is the only caller of `layout_ride` outside
  this file, and it runs for a drag and for a resize under the pointer — a resize also lifts,
  until the drop; (e) with the gate on, a member that is a Fit container whose size the solve
  changes is cut by its new box only after `layout_clips` at the solve's end (same turn).
- **Left:** the scroll offset is not saved and no scrollbar is drawn (nothing shows that a
  Sand scrolls but its members moving); keys do not scroll a Sand; a spatial view's pick
  ignores the cut; an element standing turned is never cut.

## From Elements, parity (29 November)

- The selection's outlines and the live rectangle take the theme's Accent: `Stage::set_outline_colour` (`stage/mod.rs`) rewrites the marks' style record with only `colour2` changed and damages every workspace; the Program calls it at start and at every theme change (`interface/src/theme.rs` → `Adder::outline`). `shell::select::OUTLINE_COLOUR` is now Lince Dark's accent (the default until then). 1 logical px wide, as the old: the ring form's border is multiplied by the view's `px_per_logical` (never under 1 device px) in `prim.wgsl` (29 November, round 2).
- Edit mode's press, as the old interface's: in `pointer_press` a control (CLICK, TEXT, FOCUSABLE) keeps its press in edit mode only on a screen-layer element (`View::is_overlay`) or on an element whose hit map has an `EDIT_BODY` region (`Stage::has_edit_body`: the default elements); on any other canvas item the press selects and moves it. Test: `select_null::in_edit_mode_a_press_on_a_canvas_elements_control_selects_the_element`.
- `damage_image_slot` (`stage/images.rs`) skips hidden rows: a picture that lands, changes or is dropped in a hidden element composes nothing (a hidden edit panel's icons let go 2 s after edit mode ends). Shown again, `set_hidden` damages the whole row, drawn with the slots as they are then.
