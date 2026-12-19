Do not use worktrees. Dont think about space left.
Keep all Cargo target directories inside the repository's `target/` directory, use it only for builds outputs and test results, no source codechanges under there.

Never write to or create files in `~/.local/state/lince`, `~/.local/share/lince` or `~/.config/lince`: they hold the owner's data and Park session state. Tests and captures use a scratch HOME and XDG folders.

Run all cargo commands through nix shell

Nobody uses Lince, never care about backwards compatibility in any way.
