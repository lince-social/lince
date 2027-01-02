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
| Build the optimized desktop with built-in CAD | `nix develop .#interface -c cargo xtask release` |
| Build without running the optimized desktop | `nix develop .#interface -c cargo xtask release --desktop-only` |
| Try cached release links on native GNU/Linux | `nix develop .#interface -c cargo xtask release --desktop-only --cached` |
| Measure local desktop rebuilds on native GNU/Linux | `nix develop .#interface -c python3 -B .github/scripts/build-local.py` |

The development commands share the desktop features and incremental build directory. Debug assertions stay enabled. SQLite builds at level 1 for faster database setup. Model loading and graph code use the default development level 0, while the numerical kernels, text shaping and physics keep level 2. Set `CARGO_PROFILE_DEV_DEBUG=line-tables-only` for source locations in backtraces. The release command uses optimization level 3 and ThinLTO like the published Linux build. It writes to `target/<host-triple>/release/`.

`--desktop-only` skips running the binary to print its build information. The experimental `--cached` option reuses regular release dependencies and sends just the final link through Clang and Rust's bundled LLD. It stores ThinLTO objects in `target/<host-triple>/release/thinlto/`. Both modes write the same executable path. Run the standard release command again before measuring shipping performance.

The pinned Rust compiler can use up to four frontend threads for Engine, Cell Services, Cell and Interface library builds. Cargo still controls the overall job budget. Set `LINCE_RUSTC_FRONTEND_JOBS=1` to use the serial frontend. Use separate build directories under `target/` for timing comparisons because changing this setting alone can reuse existing artifacts.

The local benchmark exports the committed `HEAD` to a temporary directory and uses separate build directories for dev, cached release and standard release. It disables sccache and keeps Cargo's dev incremental compilation. Each profile starts with one clean build, then measures three rounds of unchanged builds, CLI help edits, driver validation edits and Engine logging edits. Each edit changes one file and the benchmark checks for the new text in the executable. This can take hours. The printed `target/binary-times-*/measurements/` directory contains the original executables, logs, Cargo reports and a running `summary.json` with the mean and range in seconds. The binary step includes compilation and linking of the final executable.

## Desktop targets

The default `ui` feature builds the desktop. Cargo selects the window host at compile time. All three targets use Stage's Vulkan renderer, scene tables, shaders and damage tracking.

| Target | Window and presentation | Requirements |
| --- | --- | --- |
| Linux | Wayland window or direct DRM/KMS through Park | Existing Linux toolchain and Vulkan driver |
| Windows | Win32 window and a Vulkan swapchain | Rust MSVC toolchain, Visual Studio C++ build tools and a GPU driver with `vulkan-1.dll` |
| macOS | AppKit window and a Metal layer through [MoltenVK](https://github.com/KhronosGroup/MoltenVK/blob/main/Docs/MoltenVK_Runtime_UserGuide.md) | Xcode command line tools, the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home) with `libvulkan.dylib` and a discoverable MoltenVK driver |

Stage needs Vulkan 1.3, dynamic rendering, synchronization2, indirect drawing and non-uniform descriptor indexing. The Windows and macOS hosts use timeline semaphores and FIFO presentation. The scene needs 76 storage buffers and 4,097 sampled images in a descriptor set. Where ordinary descriptor limits are too low, these hosts use larger update-after-bind pools. On macOS use a GPU with Tier 2 argument buffers. The executable does not bundle a Vulkan runtime.

On Linux keep using `nix develop .#interface -c cargo fast`. The Wayland and DRM hosts keep their existing presentation, epoll, timerfd and GPU completion paths. Park, Linux program hosting, system tray integration, device access and isolated Linux workers remain Linux-specific. The Windows and macOS builds run the windowed client. Closing that window ends the session.

Use the repository's pinned Rust toolchain and workspace compiler wrapper for the desktop and server builds. The wrapper applies the compiler setting required by Engine's async functions.

On Windows, run the following from PowerShell in the repository root.

```powershell
New-Item -ItemType Directory -Force target
rustc --edition=2024 institute/packaging/rustc-workspace-windows.rs -o target/lince-rustc.exe
$env:RUSTC_WORKSPACE_WRAPPER = "$PWD\target\lince-rustc.exe"
cargo build --locked -p lince --bin lince
target\debug\lince.exe
```

On macOS, use a shell where the Vulkan SDK's `vulkaninfo --summary` lists the GPU through MoltenVK.

```sh
export RUSTC_WORKSPACE_WRAPPER="$PWD/institute/packaging/rustc-workspace.sh"
cargo build --locked -p lince --bin lince
target/debug/lince
```

Pass `--server` to the same executable to run without a window. Add `--facade` to serve the HTTP API. On Linux, `--park` starts a Wayland session. To exercise the renderer independently on Windows or macOS, run `cargo run --locked -p lince-stage --example desktop-smoke`. It creates a window, draws a scene and exits after Stage reports a presented frame. Use `-- --window-only` to check window creation on a host without a Vulkan GPU. On Linux the same example supports Wayland or `-- --headless` with a Vulkan device.

## Linux development binaries

On x86-64 Linux, sign in with `gh auth login` using an account with read access to Actions artifacts. From a checkout, download the latest successful, unexpired debug desktop from `main` and check its identity with the same Nix runtime used by the published desktop.

```sh
nix run .#lince-fetch -- debug
nix run .#lince-dev -- "$HOME/.local/bin/lince-dev" --build-info
```

Omit `--build-info` to open the desktop. On NixOS the downloaded Ubuntu executable requires `programs.nix-ld.enable = true;`. The launcher also accepts a local build such as `nix run .#lince-dev -- ./target/debug/lince`.

Use `debug --current` to require the current revision of `main`. Use `release` to save the verified release archive for that revision in `~/Downloads`. The downloader checks the workflow or release, SHA-256 digest and build identity before replacing a file. It reports pending builds. With `--current --if-missing /path/to/command`, an absent build invokes that command with the checked revision as its only argument. Fetching alone never starts a workflow.

## GitHub Actions

All workflows are manual. Pushing to `main` starts no jobs.

- **Desktop targets** checks the Windows and macOS clients. Select `link` to build and run `--build-info` or `smoke` to test native window creation and download a frame probe for each selected target. The platform selector can retry a single target, including Intel macOS. Supplying `baseline` builds two release versions of `stage-proof` for comparison on the same Linux GPU. The archives include the revision and dependency graph. Alternate the two binaries with identical arguments, such as `pan --host headless --one-output --seconds 10 --hz 60`, and repeat for typing, zoom and idle.

- Run **Development Build** when you need a CI-built desktop. It uploads `lince-desktop-debug`, its build identity and Cargo timings.
- Run **Testing** directly for the full suite. Rust tests and the headless check start independently. The general and specialized desktop suites run in parallel on the same verified binary. Testing reuses a matching **Development Build** or builds the desktop once if none is available. A Rust candidate always gets its own build.
- Select `smoke_only` for the Protein smoke test on an existing **Development Build** for that commit. Supply a **Release Build** run ID on a full run to include optimized desktop tests.
- **Release Build** (`build.yml`) creates one executable per target. Linux x64 is the default for `trigger-lin` and `cargo xtask ship`. Select `all_desktops` to include Windows x64 and both Mac architectures. See [desktop downloads](institute/packaging/desktop-release.md).
- **Release Build** requires publication. Keep `publish_release` enabled (the default). Each numbered rolling release includes the signed update manifest, Linux archive and prebuilt Nix flake. `lin` gets the [latest flake](https://github.com/lince-social/lince/releases/latest/download/lince-flake.tar.gz), which pins the Linux archive to its numbered release. The workflow also mirrors the five Linux and Nix files on `main-binary`. Only the current rolling release can update that mirror. Version tags publish separately and leave the latest rolling download in place. Each publication includes `lince-source.tar.gz` with the locked Rust dependencies, local patches, licences and [build instructions](institute/packaging/source-build.md). Ailuros runs CAD qualification separately.
- `cargo xtask ship` explicitly requests publication of the commit it tests and pushes, then waits for that exact release run before installation.
- Choose `rebuilds` in **Build comparisons** for three independent clean runners per profile. It reports average dev, release and cached release times, ranges, sample counts and the time Cargo spent on the final binary before and after a driver edit. Comparisons start without restored ThinLTO objects.
- Choose `binaries` in **Build comparisons** to time the normal debug and release builds on clean runners. It measures a cold build, a rebuild without changes and a rebuild after editing a driver error message. It checks the edit in the executable. The original binaries run the same cases and steps three times. Median suite times cover the null host and exclude GPU frame rates.
- Choose `frontend` to compare both binary profiles with single-threaded compiler frontends on the same revision. The report includes peak memory for the largest build process.
- The report counts distinct addresses for selected Protein queries and Engine sync functions. Their futures share polling code so callers can reuse large async implementations without allocating a box. Inlining can remove a symbol entirely.
- Choose `release` to compare the standard and cached desktop links. The report includes how many ThinLTO objects survived the edit. The other comparison modes test development optimization levels 0 and 1 or one release code generation unit per crate (`runtime`). Comparison builds are never published.
- **Stage checks** defaults to crates changed in the selected commit. Use the package names `engine store lince-interface` to run those suites together. The long inventory and release probes still run in isolation.
- If only publication failed, `gh run rerun RUN_ID --failed` reuses the packaged binaries while the artifacts are available. If the mirror failed, the rerun restores missing or mismatched files from the numbered release. The latest flake stays available during the repair.

# Disclaimer

Lince is a non-profit project that builds the Lince tool, it tries to facilitate the connection between people and resources, by transforming needs and contributions into data. The gains and losses related to the interaction, such as transportation, production and services themselves, remain the responsibility and risk of the parties involved.

# License

Lince releases use [AGPL-3.0-only](institute/packaging/licenses/AGPL-3.0-only.txt).
The original Lince source remains [MIT licensed](LICENSE) except where indicated in [COPYING](COPYING).
The Linux build links [Brepkit](crates/laboratory/src/bracket/brepkit.rs) through Cargo. Its confined
CAD jobs reuse the Lince executable. Freedoom runs as an independent embedded program.

Run `lince --source`, open Licenses in the interface, or request `GET /source` from the HTTP API.
See `THIRD-PARTY.txt` in the download for the dependency notices and
[the dependency inventory](institute/packaging/dependencies.md) for local patches and Git pins.
