#!/usr/bin/env bash
# Builds lince-next for measuring the window: the development profile, with the crates on the
# frame path (the Stage, Content and its tools, wire, Dynamics, the text stack, the Vulkan binding,
# the Compositor and its Wayland server stack) optimised and without debug assertions. Crates the backend also uses are left alone, so the
# backend is not rebuilt; it stays unoptimised: it is not on the frame path (it answers once at the
# start and on edits). Profile overrides are passed with --config, not written to Cargo.toml.
#
# Run from the repository root inside the development shell (nix develop .#interface); cargo
# runs through the workstreams' shared guard (07-workstreams.md §4).
#
# For gate figures the backend must be optimised too: pass `--profile fast` (the workspace's
# optimised profile without link-time optimisation; output in target/next-backend/fast).
#
# usage: build-measure.sh [build|test|clippy] [cargo options...]   (default: build)
set -eu
root=$(pwd)
sub=build
case "${1:-}" in build|test|clippy) sub=$1; shift ;; esac
opt=()
for p in lince-stage lince-wire lince-content lince-components lince-dynamics lince-scene lince-journal lince-next parley swash skrifa read-fonts harfrust fontique zeno ash rapier3d-f64 parry3d-f64 lince-compositor smithay wayland-server wayland-backend; do
  opt+=(--config "profile.dev.package.$p.opt-level=3" --config "profile.dev.package.$p.debug-assertions=false" --config "profile.dev.package.$p.overflow-checks=false")
done
export CARGO_TARGET_DIR=$root/target/next-backend CARGO_BUILD_JOBS=2
# No incremental cache: in target/next-backend it grew to tens of GB (the disk-pressure cleanup
# then deletes build outputs, and the owner's state with them).
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
export RUSTC_WORKSPACE_WRAPPER=$root/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh
# The shared build guard (07-workstreams.md §4): it waits while the measuring lock is another
# workstream's, then for 60 s of its absence, and execs cargo.
# PKG names another package built with the same settings (its tests share the frame path's
# artifacts), for example PKG=lince-stage for the Stage's tests.
exec "$root/.agents/reports/interface-architecture/tools/cargo-guarded.sh" program "$sub" -p "${PKG:-lince-next}" "${opt[@]}" "$@"
