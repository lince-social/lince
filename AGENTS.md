Do not use worktrees. Dont think about space left. Dont add comments to code.
Keep all Cargo target directories inside the repository's `target/` directory, use it only for builds outputs and test results, no source codechanges under there.

Never write to or create files in `~/.local/state/lince`, `~/.local/share/lince` or `~/.config/lince`: they hold the owner's data and Park session state. Tests and captures use a scratch HOME and XDG folders.

Run all cargo commands through nix shell.

Nobody uses Lince, never care about backwards compatibility in any way.

Work in user-driven development and testing cycles. When called, collect completed GitHub Actions results and available local and GitHub-built binaries. Run useful local tests, analyze evidence, and report problems with recommended solutions for discussion. Incorporate my feedback and implement only agreed fixes. Push changes so the necessary builds and tests run in GitHub Actions, provide commands for any useful local builds, and stop until I call you again. Avoid polling or waiting for long-running builds. When automated testing reaches diminishing returns, conduct interactive acceptance tests with me.

Use each build to find as many independent problems as practical within the requested scope. Keep regression checks and explore untested workflows, failure paths and real integrations. When a check fails, record it and continue every unaffected check. Reuse the same binary for new scenarios whenever possible. Group related failures by likely cause and bring me one report with evidence, recommended fixes and what remains untested or blocked. Address all agreed fixes together, add regression tests and verify the batch on the next build. Rebuild earlier only when a blocker prevents further useful testing.
