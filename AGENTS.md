Push coherent changes to `main`. No worktrees. No code comments.
Ignore disk space and backward compatibility.

Run builds and compute-intensive tests in GitHub Actions whenever possible.
Use debug builds by default. Use release builds for performance measurements
and other work that requires an optimized binary.
CI is manual. Wait for any CI tests you start.
Wait for release builds only when I ask.

Local tests are fine. Reuse matching Actions artifacts and existing binaries
across tests to keep the local workload light.
Run local Cargo commands in a Nix shell. If a local dev desktop build is
necessary, use `nix develop .#interface -c cargo fast` and reuse `target/debug/lince`.
Keep all Cargo targets under `target/`. Reserve it for build outputs and test results.

Never write to `~/.local/state/lince`, `~/.local/share/lince` or `~/.config/lince`.
Use a scratch HOME and XDG directories for tests and captures.
