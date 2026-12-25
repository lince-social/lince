Push coherent changes to `main`. No worktrees. No code comments.
Ignore disk space and backward compatibility.

Run Cargo in a Nix shell. Keep all Cargo targets under `target/`.
Reserve `target/` for build outputs and test results.

Build the dev desktop with `nix develop .#interface -c cargo fast`.
Reuse `target/debug/lince` across tests.

Never write to `~/.local/state/lince`, `~/.local/share/lince` or `~/.config/lince`.
Use a scratch HOME and XDG directories for tests and captures.

CI is manual. Use it for parallel tests or fallback builds.
Wait for any CI tests you start.

Use release builds for performance. Wait for them only when I ask.
