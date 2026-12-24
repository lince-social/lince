# Application windows and input

- [ ] Exercise parented dialogs, interactive move, maximize and minimize through the compositor and Stage together. Check that a dialog follows its parent and the first click after a move reaches the correct window.
- [ ] Test file and text drags in both directions between a real X11 application, a Wayland application and the canvas in a disposable nested session. Repeat the granted-file drag with other clients active.
- [ ] Keep Xwayland property and selection lookups off the Stage’s critical path. Check that a slow X11 client cannot freeze unrelated windows.
- [ ] Support pointer cursor capture sessions with image, position, hotspot and enter/leave events for each output.
- [ ] Route tablet pad buttons, rings and strips to the focused client. Test a pad alongside the pen and check focus changes during use.
- [ ] Check pointer lock and confinement in a nested game client, including a mid-batch press, relative motion totals, wheel events and release of the lock.
