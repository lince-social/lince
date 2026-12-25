<p align=center>
<img width="24%" src="institute/assets/logo/white_in_black.svg" alt="Lince Logo">
<img width="24%" src="institute/assets/logo/black_in_white.svg" alt="Lince Logo">
<img width="24%" src="institute/assets/logo/white_in_black.svg" alt="Lince Logo">
<img width="24%" src="institute/assets/logo/black_in_white.svg" alt="Lince Logo">
</p>

# Lince

Tool for registry, interconnection and automation of Needs and Contributions with open scope.

The documentation for the Lince tool is inside the app.

# Usage

> Hic sunt dracones.

Build locally with `nix develop .#interface -c cargo fast` and reuse `target/debug/lince` while testing. Use the latest published binary for performance measurements. Run these commands from the repository root.

| Goal | Command |
| --- | --- |
| Check desktop types without linking | `nix develop .#interface -c cargo desktop-check` |
| Test the driver case parser and circuit checks | `nix develop .#interface -c cargo test-driver` |
| Build `target/debug/lince` | `nix develop .#interface -c cargo fast` |
| Run the development desktop | `nix develop .#interface -c cargo xtask dev` |
| Exercise the development desktop | `nix develop .#interface -c cargo xtask test-interface protein` |
| Build the optimized desktop and CAD worker | `nix develop .#interface -c cargo xtask release` |
| Build just the optimized desktop | `nix develop .#interface -c cargo xtask release --desktop-only` |
| Try cached release links on native GNU/Linux | `nix develop .#interface -c cargo xtask release --desktop-only --cached` |
| Measure local desktop rebuilds on native GNU/Linux | `nix develop .#interface -c python3 -B .github/scripts/build-local.py` |

The development commands share the desktop features and incremental build directory. Debug assertions stay enabled. SQLite builds at level 1 for faster database setup. Model loading and graph code use the default development level 0, while the numerical kernels, text shaping and physics keep level 2. Set `CARGO_PROFILE_DEV_DEBUG=line-tables-only` for source locations in backtraces. The release command uses optimization level 3 and ThinLTO like the published Linux build. It writes to `target/<host-triple>/release/`.

`--desktop-only` skips running the binary and building the separate CAD worker. Use the full command for CAD testing. The experimental `--cached` option reuses regular release dependencies and sends just the final link through Clang and Rust's bundled LLD. It stores ThinLTO objects in `target/<host-triple>/release/thinlto/`. Both modes write the same executable path. Run the standard release command again before measuring shipping performance.

The pinned Rust compiler can use up to four frontend threads for Engine, Cell Services, Cell and Interface library builds. Cargo still controls the overall job budget. Set `LINCE_RUSTC_FRONTEND_JOBS=1` to use the serial frontend. Use separate build directories under `target/` for timing comparisons because changing this setting alone can reuse existing artifacts.

The local benchmark exports the committed `HEAD` to a temporary directory and uses separate build directories for dev, cached release and standard release. It disables sccache and keeps Cargo's dev incremental compilation. Each profile starts with one clean build, then measures three rounds of unchanged builds, CLI help edits, driver validation edits and Engine logging edits. Each edit changes one file and the benchmark checks for the new text in the executable. This can take hours. The printed `target/binary-times-*/measurements/` directory contains the original executables, logs, Cargo reports and a running `summary.json` with the mean and range in seconds. The binary step includes compilation and linking of the final executable.

## GitHub Actions

All workflows are manual. Pushing to `main` starts no jobs.

- Run **Development Build** when you need a CI-built desktop. It uploads `lince-desktop-debug`, its build identity and Cargo timings.
- Run **Testing** directly for the full suite. Rust tests and the headless check start independently. The general and specialized desktop suites run in parallel on the same verified binary. Testing reuses a matching **Development Build** or builds the desktop once if none is available. A Rust candidate always gets its own build.
- Select `smoke_only` for the Protein smoke test on an existing **Development Build** for that commit. Supply a **Release Build** run ID on a full run to include optimized desktop tests.
- Start **Release Build** manually for performance work. Select `publish_release` to publish the rolling release from `main` or a versioned release from a `v*` tag. Pushing a tag alone does nothing.
- `cargo xtask ship` explicitly requests publication of the commit it tests and pushes, then waits for that exact release run before installation.
- Select `cached_lto` for an unpublished manual **Release Build** to reuse ThinLTO objects across revisions. Publishing always uses the standard linker. The first cached comparison on `main` also saves objects for later manual builds.
- Choose `rebuilds` in **Build comparisons** for three independent clean runners per profile. It reports average dev, release and cached release times, ranges, sample counts and the time Cargo spent on the final binary before and after a driver edit. Comparisons start without restored ThinLTO objects.
- Choose `binaries` in **Build comparisons** to time the normal debug and release builds on clean runners. It measures a cold build, a rebuild without changes and a rebuild after editing a driver error message. It checks the edit in the executable. The original binaries run the same cases and steps three times. Median suite times cover the null host and exclude GPU frame rates.
- Choose `frontend` to compare both binary profiles with single-threaded compiler frontends on the same revision. The report includes peak memory for the largest build process.
- The report counts distinct addresses for selected Protein queries and Engine sync functions. Their futures share polling code so callers can reuse large async implementations without allocating a box. Inlining can remove a symbol entirely.
- Choose `release` to compare the standard and cached desktop links. The report includes how many ThinLTO objects survived the edit. The other comparison modes test development optimization levels 0 and 1 or one release code generation unit per crate (`runtime`). Comparison builds are never published.
- **Stage checks** defaults to crates changed in the selected commit. Use the package names `engine store lince-interface` to run those suites together. The long inventory and release probes still run in isolation.
- If only publication failed, `gh run rerun RUN_ID --failed` reuses the packaged binaries while the artifacts are available.

# Disclaimer

Lince is a non-profit project that builds the Lince tool, it tries to facilitate the connection between people and resources, by transforming needs and contributions into data. The gains and losses related to the interaction, such as transportation, production and services themselves, remain the responsibility and risk of the parties involved.

Lince embeds required licenses of dependencies, check in the interface on the Licenses tab in edit mode.

# License

[MIT](LICENSE)
