# The new interface core as the Park session (a trial)

> **Since the switch (28 November), this trial is no longer the way to Park on the new
> interface.** `lince` itself starts it: `lince --park` (the `lince-park` package's
> `lince-park-session`) is the session on Lince's own data directory and Cell, and
> `lince --park-nested` the same inside a window. This package stays the interface's
> development program (`lince-next window --session`) on development data of its own, which is
> what the rest of this page describes. Neither has been run yet.

`lince-next-park` is a package of the new interface core (`lince-next`) that the Park module
(`park-module.nix`) takes in place of today's `lince-park`. It is prepared, not switched to:
nothing selects it by default, and today's Park stays the session until you change one line.

## Trying it

In the system's configuration, beside the Park module's options:

```nix
programs.lince-park.enable = true;
programs.lince-park.package = inputs.lince.packages.${pkgs.stdenv.hostPlatform.system}.lince-next-park;
programs.lince-park.gpu.priority = true;        # optional: CAP_SYS_NICE for the session's program
programs.lince-park.gpu.efficientFloor = true;  # optional: the efficient clock floor while it runs
```

Rebuild, then choose "Lince (Park)" at the display manager. Removing the `package` line and
rebuilding goes back to today's Park.

- **`gpu.priority` takes effect with this package.** It declares
  `lincePark.clearsInheritedCapabilities = true`: lince-next clears the capability before it starts
  a thread or a program and keeps it only for its own GPU queue and thread priorities. Programs
  started from the session hold none.
- **Building it takes an optimised build of the whole program** (about half an hour on the
  reference laptop, several GB of memory). It uses the workspace's `fast` profile, the one the new
  core's figures were measured with. `profile = "release"` in the flake's call would use the
  workspace's fat link-time optimisation instead.

## What the session runs

`lince-park-session` starts `lince-next window --session`: the new core on the displays
themselves, with other programs' windows and Xwayland, until you log out.

- **Logging out:** `Mod+Shift+E`, or "Log out of Park" in the palette (`Ctrl+K`, then
  `/session/logout`). The session ends as any run of the new core does: what was saved is saved.
- **Starting programs:** list them in `$XDG_DATA_HOME/lince-next/park/session-programs`, one
  command a line; each starts with the session. A terminal first is the practical choice: what
  it starts opens inside the session. The new core has no launcher of its own yet.

## Its data is its own

The new core does not open today's Lince data. Its Cell and its saved scene live in
`$XDG_DATA_HOME/lince-next/park` (`$LINCE_NEXT_DATA` names another place), and lince-next refuses
a data directory that is today's Lince directory or inside it. The Cell stays off relays and LAN
discovery.

The first start fills that directory with the Records and the saved scene the new core opens on
(its relation view and daily scene), which takes a few minutes; `first-start.log` there has its
output. Deleting the directory starts over.

## Not yet

- A launcher and a chosen terminal (`launch.launcher`, `launch.terminal`).
- The screen locker, the monitor commands and the hardware keys of today's Park.
- A clean stop on SIGTERM: a session manager that ends the session without the log-out command
  stops the program as a crash would; the saved scene's journal is safe either way (it is durable
  within 50 ms), the cameras' last positions are not saved.
