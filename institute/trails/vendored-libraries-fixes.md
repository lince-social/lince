# Fixes in the vendored Wayland libraries, as upstream suggestions

Lince's compositor (`crates/compositor`) carries small fixes in its vendored copies of two
libraries, so that programs running inside Lince behave and perform as they would under any
good compositor. Each change in the source is marked `// lince:`. This page lists every one of
them as a suggestion for the library's maintainers: what goes wrong upstream, what the fix
does, how other compositors behave, and how it was tested. Nothing has been sent anywhere;
offering them is the owner's call.

The full records are in `crates/compositor/DECISIONS.md` (V-01 for Smithay, V-02 for
wayland-backend, with X-07 and X-10).

| # | Library | What it fixes | Kind |
| --- | --- | --- | --- |
| 1 | wayland-backend 0.3.17 | Every flush visits every client, idle ones included | Performance |
| 2 | Smithay 0.7.0 | Seat events upgrade every client's weak handle before comparing | Performance |
| 3 | Smithay 0.7.0 | Xwayland is started with a fork of the whole compositor | Performance |
| 4 | Smithay 0.7.0 | The X11 window manager makes synchronous round trips only to log atom names | Performance |
| 5 | Smithay 0.7.0 | No `_NET_WM_PING`, so unresponsive X11 windows cannot be detected | Feature |
| 6 | Smithay 0.7.0 | Objects a client creates late never hear the seat's current state | Correctness |
| 7 | Smithay 0.7.0 | Inactive pointer constraints are told `unlocked`/`unconfined` at every leave | Correctness |
| 8 | Smithay 0.7.0 | No way for a compositor to handle X11 protocols the window manager lacks (XDND) | Feature |
| 9 | Smithay 0.7.0 | (Not fixed, reported) The X11 window manager's remaining synchronous requests | Open issue |

---

## 1. wayland-backend: flush only the clients with queued output

- **Upstream:** [smithay/wayland-rs](https://github.com/Smithay/wayland-rs), crate
  `wayland-backend`, Rust server implementation (`src/rs/server_impl/`).
- **Vendored at:** `crates/vendor/wayland-backend-patched/`, used through the root
  `Cargo.toml`'s `[patch.crates-io]`. The exact diff is in its `PATCHES.md`.
- **The problem.** `Display::flush_clients` (`flush(None)`) calls `flush` on every client's socket
  on every call, even sockets with nothing queued. A compositor flushes at least once per frame,
  so the cost grows with the number of connected programs, idle or not: 92 instructions per
  flush with one client, 1,172 with 31 (callgrind), and each idle client's socket buffers
  touched every frame. Separately, the cleanup after each dispatch walks the list of every
  client's `wl_registry` checking for pending destructors, although a registry can only end
  with its client (+400 instructions per dispatch at 31 clients).
- **The fix.**
  - Every write to a client already goes through `ClientStore::get_client_mut`. That call now
    lists the client once in a `queued` list, through a flag on the client.
  - `flush(None)` flushes only the listed clients. A client whose socket would block, or fails,
    stays listed for the next flush.
  - `flush(Some(client))` is unchanged.
  - The registry pass in the cleanup runs only when a client died.
  - The client side (`client_system`, libwayland-client) is not touched.
- **Measured.** Instructions per frame at 0 → 30 idle clients: dispatch 14,707 → 16,057 before,
  14,805 → 14,721 after; presentation answer 1,680 → 2,760 before, 1,738 → 1,738 after. A flush
  costs 127 instructions whatever the number of clients (was 92 → 1,172). A commit among 1, 10
  and 50 programs: 4.95 / 5.03 / 5.11 µs before, 4.49 / 4.53 / 4.61 µs after.
- **Suggested upstream change:** "server: flush only clients with pending output, and skip the
  registry cleanup unless a client died". Behaviour is otherwise unchanged, so it should be a
  drop-in improvement for every Rust-backend compositor.

## 2. Smithay: compare the client before upgrading weak handles in seat events

- **Files:** `src/wayland/seat/{pointer,keyboard,touch}.rs`.
- **The problem.** For every pointer, keyboard and touch event, Smithay loops over every
  client's `wl_pointer` / `wl_keyboard` / `wl_touch` and upgrades each weak handle before
  checking whether it belongs to the focused client. Each upgrade takes the backend's lock
  twice, so the cost of every input event grows with the number of connected programs.
- **The fix.** Compare the client first, and upgrade only the matching handles. Behaviour is
  unchanged.
- **Suggested upstream change:** "seat: compare the owning client before upgrading weak resource
  handles in event dispatch". A small, behaviour-preserving performance fix.

## 3. Smithay: start Xwayland with `posix_spawn`, not a fork

- **File:** `src/xwayland/xserver.rs`.
- **The problem.** `XWayland::spawn` uses `std::process::Command` with a `pre_exec` closure, which
  forces a real `fork` of the compositor. Copying the page tables of a large process takes about
  10 ms per GB under its memory lock, stalls every thread that faults meanwhile (including the
  rendering thread), and leaves copy-on-write faults behind. For comparison, spawning a terminal
  this way took 33.7 ms against 0.99 ms with `posix_spawn` in the same process.
- **The fix.** Start the server with `posix_spawn` (glibc's `CLONE_VM | CLONE_VFORK`, verified
  with strace):
  - `posix_spawn_file_actions_adddup2(fd, fd)` for the descriptors Xwayland inherits, which
    clears close-on-exec in the child only, with no race against other threads' spawns and no
    helper process;
  - standard input is `/dev/null`; `stdout`/`stderr` parameters become `Option<BorrowedFd>`
    (`None` meaning `/dev/null`) instead of `Stdio`;
  - the signal mask is emptied and SIGPIPE reset in the child;
  - the program is looked up in `PATH` as `Command` did;
  - the client data keeps the pid, reaped on disconnect as before.
- **Suggested upstream change:** "xwayland: spawn the X server without forking the compositor".
  The signature change (`Option<BorrowedFd>`) is the only API difference.

## 4. Smithay: no synchronous atom-name lookups just for logging

- **File:** `src/xwayland/xwm/mod.rs`.
- **The problem.** For every X11 client message (`_NET_WM_STATE`, `_NET_ACTIVE_WINDOW`, the surface
  serial at each map, and more), the window manager asked the X server for the atom's name — a
  synchronous round trip on the compositor's main thread — only to put it in a log line.
  `_NET_WM_STATE` asked for two more.
- **The fix.** Ask for the names only when debug logging is enabled.
- **Suggested upstream change:** "xwm: resolve atom names only when debug logging is enabled".

## 5. Smithay: `_NET_WM_PING` for X11 windows

- **Files:** `src/xwayland/xwm/{surface,mod}.rs`.
- **The problem.** Smithay's window manager cannot ping X11 windows, so a compositor has no way
  to tell that an X11 program stopped responding (Wayland programs have `xdg_wm_base.ping`).
- **The fix.**
  - `WMProtocol::Ping`, read from `WM_PROTOCOLS`;
  - `X11Surface::ping(timestamp)`;
  - the answer, which the client sends back to the root window naming its window, reported
    through a new `XwmHandler::pong` method with an empty default.
- **Suggested upstream change:** "xwm: support `_NET_WM_PING` (EWMH) with an `XwmHandler::pong`
  callback". Additive; existing handlers compile unchanged.

## 6. Smithay: objects a client creates late hear the seat's current state

- **Files:** `src/wayland/seat/{mod,pointer}.rs`, `src/input/keyboard/mod.rs`,
  `src/wayland/selection/primary_selection/mod.rs`.
- **The problem.** When a client creates an input object after it already holds the pointer or
  the keyboard, Smithay tells the new object nothing. Real programs do this (for example a
  toolkit that creates its `wl_pointer` after its first surface is shown).
  - A late `wl_pointer` hears no `enter`, so the program gets no pointer events until the
    pointer leaves its surface and comes back.
  - A late `wl_keyboard` is told Smithay's untouched modifier state, all zero, so Caps Lock,
    Num Lock and the keyboard layout are wrong until the next change.
  - A late primary-selection device does not get the current selection.
- **The fix**, matching wlroots:
  - a `wl_pointer` made while its client has the pointer gets `enter` at the pointer's
    surface-local point, then `frame`, with the serial the client's other pointers heard, which
    Smithay checks `set_cursor` against (wlroots: `seat_client_create_pointer`);
  - `KeyboardHandle::set_forwarded_modifier_state` sets the modifier state as given, serialized
    masks included (latched modifiers and the layout group), without touching Smithay's xkb
    state, so a late `wl_keyboard` is told the real masks after its `enter` (wlroots:
    `seat_client_create_keyboard`);
  - a primary-selection device made while its client has the keyboard gets the current
    selection at once, as Smithay's data-control devices already did (wlroots:
    `device_manager_handle_get_device`).
- **Tests:** `crates/compositor/tests/late.rs`, one per case, each failing without its fix.
- **Suggested upstream change:** "seat: send current state to input objects created after focus
  (pointer enter, keyboard modifiers, primary selection)". The `wl_seat` dispatch also asks
  `PointerFocus: WaylandFocus`, which every user of `delegate_seat!` already meets.

## 7. Smithay: deactivate a pointer constraint only while it is active

- **File:** `src/wayland/seat/pointer.rs`.
- **The problem.** When a surface loses the pointer, Smithay calls `deactivate()` on its
  constraint, and `deactivate` sends `unlocked` or `unconfined` unconditionally:
  - a constraint already ended (for example by the keyboard leaving) is told a second time;
  - a persistent lock still waiting to activate is told `unlocked` without ever having been
    `locked`, at every leave.

  Chromium and Firefox drop their pointer lock when they hear `unlocked`, so games and web
  pages lose the lock.
- **The fix.** Deactivate only an active constraint. This matches the protocol, which ends only
  an active constraint and destroys a oneshot one only then, and wlroots, which deactivates
  only the active constraint.
- **Tests:** `an_inactive_lock_hears_nothing_when_the_pointer_leaves`, and the confinement test
  of round 6; both fail without the fix.
- **Suggested upstream change:** "pointer constraints: send unlocked/unconfined only for active
  constraints". A one-line fix.

## 8. Smithay: two hooks for X11 protocols the window manager lacks

- **File:** `src/xwayland/xwm/mod.rs`.
- **The problem.** Smithay's window manager has no XDND (X11 drag and drop), and a compositor
  cannot add it without opening a second X11 connection, which would see the window manager's
  events out of order.
- **The fix**, about fifteen lines:
  - `X11Wm::connection()` returns the window manager's connection to the X server and the
    screen's root window;
  - `XwmHandler::xwm_event(&mut self, xwm, &Event) -> bool`, an empty default, sees every X11
    event first; returning `true` takes it.

  With these, Lince serves XDND both ways on the window manager's own connection
  (`crates/compositor/src/xdnd.rs`): into X11 programs (including INCR for large data) and out of
  them, with time limits and transfer bounds so a broken client cannot stall the compositor.
- **Suggested upstream change:** "xwm: expose the connection and an event hook for
  compositor-side X11 protocols". Additive. Upstream could later take an XDND implementation
  itself, using Lince's `xdnd.rs` as a reference.

## 9. Open issue, not fixed: the window manager's remaining synchronous requests

- **File:** `src/xwayland/xwm/mod.rs`.
- **The issue.** Property reads when a window maps or changes a property, and a selection
  target's name, are still synchronous round trips to the X server on the compositor's main
  thread. A blocked or slow Xwayland would stall the compositor there.
- **Suggestion for upstream:** make these requests asynchronous (send the request, handle the
  reply as an event), as the atom lookups in fix 4 show is possible. Worth reporting as an
  issue even without a patch.

---

## How to offer them

- Fixes 1–8 are independent; each can be a pull request of its own, with the tests above
  adapted to the library's own test style.
- Fixes 2, 4 and 7 are the smallest and safest; fix 1 has measured numbers to show; fixes 5,
  6 and 8 are additive APIs that maintainers may want to shape differently.
- Until they are taken upstream, Lince keeps the vendored copies, and each update of Smithay or
  wayland-backend needs these changes re-applied (search for `// lince:`).
