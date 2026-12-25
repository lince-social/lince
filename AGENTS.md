Work on `main`. No worktrees. No code comments.
Ignore disk space and backward compatibility.

Run Cargo in a Nix shell. Keep all Cargo targets under `target/`.
Reserve `target/` for build outputs and test results.

Never write to `~/.local/state/lince`, `~/.local/share/lince` or `~/.config/lince`.
Use a scratch HOME and XDG directories for tests and captures.

Push coherent changes. Reuse the dev binary.
Test the requested behavior. Fix failures. Verify again.
Finish when the latest revision works and relevant local and CI checks pass.
If blocked, tell me what you need.

Use release builds for performance. Wait for them only when I ask.
