# The interface's development program as the Park session

> **This is not the way to run Park.** `lince` itself starts the interface: `lince --park` (the
> `lince-park` package's `lince-park-session`) is the session on Lince's own data directory and
> Cell, and `lince --park-nested` the same inside a window (see [park.md](park.md)). This package
> is the interface's development program (`lince-next window --session`) on development data of
> its own, which is what the rest of this page describes. Neither has been run yet.

`lince-next-park` is a package of the interface's development program (`lince-next`) that the
Park module (`park-module.nix`) can take in place of `lince-park`. Nothing selects it by default:
`lince-park` (`lince --park`) is the session until you change one line.

## Trying it

In the system's configuration, beside the Park module's options:

```nix
programs.lince-park.enable = true;
programs.lince-park.package = inputs.lince.packages.${pkgs.stdenv.hostPlatform.system}.lince-next-park;
programs.lince-park.gpu.priority = true;        # optional: CAP_SYS_NICE for the session's program
programs.lince-park.gpu.efficientFloor = true;  # optional: the efficient clock floor while it runs
```

Rebuild, then choose "Lince (Park)" at the display manager. Removing the `package` line and
rebuilding goes back to `lince-park`.

- **`gpu.priority` takes effect with this package.** It declares
  `lincePark.clearsInheritedCapabilities = true`: lince-next clears the capability before it starts
  a thread or a program and keeps it only for its own GPU queue and thread priorities. Programs
  started from the session hold none.
- **Building it takes an optimised build of the whole program** (about half an hour on the
  reference laptop, several GB of memory). It uses the workspace's `fast` profile, the one the
  interface's figures were measured with. `profile = "release"` in the flake's call would use the
  workspace's fat link-time optimisation instead.

## What the session runs

`lince-park-session` starts `lince-next window --session`: the interface on the displays
themselves, with other programs' windows and Xwayland, until you log out.

- **Logging out:** `Mod+Shift+E`, or "Log out of Park" in the palette (`Ctrl+K`, then
  `/session/logout`). The session ends as any run of the interface does: what was saved is saved.
- **Starting programs:** list them in `$XDG_DATA_HOME/lince-next/park/session-programs`, one
  command a line; each starts with the session. A terminal first is the practical choice: what
  it starts opens inside the session.

## Its data is its own

The development program does not open Lince's own data. Its Cell and its saved scene live in
`$XDG_DATA_HOME/lince-next/park` (`$LINCE_NEXT_DATA` names another place), and lince-next refuses
a data directory that is Lince's own directory or inside it. The Cell stays off relays and LAN
discovery.

The first start fills that directory with the Records and the saved scene the development program
opens on (its relation view and daily scene), which takes a few minutes; `first-start.log` there
has its output. Deleting the directory starts over.

## Not yet

What the interface does not do yet, in the session or in a window, is written down in
`crates/next/HANDOFF.md`.
