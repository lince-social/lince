# winit 0.30.13, patched for Lince (V-03)

This is winit 0.30.13 exactly as published on crates.io (`.cargo-ok` and `.cargo_vcs_info.json`
left out; the rest is byte for byte the `.crate` whose checksum `Cargo.lock` recorded,
`a6755fa5…978d`), with one patch, used through the root `Cargo.toml`'s `[patch.crates-io]`. It is
recorded as V-03 in `crates/stage/DECISIONS.md`.

## Why

The Stage's nested host (`lince-stage`, `host/nested.rs`: Lince's window inside the running
desktop, and `lince --park-nested`) runs on winit's Wayland backend. When the parent compositor's
pointer capability goes and comes back quickly (its only pointer device unplugged and plugged
again, a virtual pointer made per event), a `wl_pointer.frame` can still be queued for the
pointer winit has just released. winit's `pointer_frame` then asked the dead proxy for its
`WinitPointerData` with `expect`, and the Stage thread panicked: "failed to get pointer data"
(`seat/pointer/mod.rs:409`, reached from `pointer_frame`). Lince ended. Found by the local
stage-026 check on 2026-12-09 (a headless sway driven by `wlrctl`), reproduced every time.

Lince's own code cannot avoid it: the pointer, its queue and its handler are winit's.

## What

`pointer_frame` reads the pointer's data with `Proxy::data` and ignores the frame when there is
none: a frame for a pointer that is gone has no pointer to move. Nothing else changes; the other
`winit_data()` calls run for pointers winit still holds.

## Upstream

A candidate for upstream (rust-windowing/winit); offering it is the owner's call. Drop this
vendored copy when a winit release carries the fix.

## The diff against upstream

```diff
--- upstream/src/platform_impl/linux/wayland/seat/pointer/mod.rs
+++ patched/src/platform_impl/linux/wayland/seat/pointer/mod.rs
@@ -43,7 +43,13 @@
         pointer: &WlPointer,
         events: &[PointerEvent],
     ) {
-        let seat = pointer.winit_data().seat();
+        // lince (V-03): a frame can still be queued for a pointer the seat already released (the
+        // pointer capability went and came back within one batch of events): its data went with
+        // it, and the frame is for no pointer any more. Ignored instead of panicking.
+        let Some(data) = pointer.data::<WinitPointerData>() else {
+            return;
+        };
+        let seat = data.seat();
         let seat_state = match self.seats.get(&seat.id()) {
             Some(seat_state) => seat_state,
             None => {
```
