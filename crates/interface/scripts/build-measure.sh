#!/usr/bin/env bash
# Builds lince-interface for measuring the window: the development profile, with the crates on the
# frame path (the Stage, Content and its components, wire, Dynamics, the text stack, the Vulkan binding,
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
# usage: build-measure.sh [build|test|clippy|check] [cargo options...]   (default: build)
#
# Only `build` takes the frame path's overrides. `test`, `check` and `clippy` use the workspace's
# plain development profile, which every workstream's lince-interface build uses: since 27 November
# they all share one target directory (07 §3), and a suite built with other settings would be a
# second copy of lince-interface and of every crate above the Stage that nobody else reuses.
# LINCE_TEST_OPT=1 gives a test build the overrides again (the frame path at opt-level 3, without
# debug assertions), as rounds 1 to 11 ran the suite.
#
# A clean snapshot of a commit is built the same way from the repository root, with
# `--manifest-path <snapshot>/Cargo.toml` and SNAPSHOT set to the commit (`build-snapshot.sh`).
set -eu
root=$(pwd)
sub=build
case "${1:-}" in build|test|clippy|check) sub=$1; shift ;; esac
opt=()
if [ "$sub" = build ] || [ "${LINCE_TEST_OPT:-0}" = 1 ]; then
  for p in lince-stage lince-wire lince-content lince-components lince-dynamics lince-scene lince-journal lince-interface parley swash skrifa read-fonts harfrust fontique zeno ash rapier3d-f64 parry3d-f64 lince-compositor smithay wayland-server wayland-backend; do
    opt+=(--config "profile.dev.package.$p.opt-level=3" --config "profile.dev.package.$p.debug-assertions=false" --config "profile.dev.package.$p.overflow-checks=false")
  done
fi
# 07 §4: a snapshot never shares a target directory with the shared tree. The shared tree builds
# in target/next-backend (the owner's TTY check runs its binary); a snapshot (SNAPSHOT set, by
# build-snapshot.sh) in target/next-program-snap, and nothing else builds there.
case " $* " in *" --manifest-path "*) [ -n "${SNAPSHOT:-}" ] || { echo "build-measure: --manifest-path without SNAPSHOT (a snapshot builds through build-snapshot.sh)" >&2; exit 2; } ;; esac
if [ -n "${SNAPSHOT:-}" ]; then
  export CARGO_TARGET_DIR=$root/target/next-program-snap CARGO_BUILD_JOBS=2
else
  export CARGO_TARGET_DIR=$root/target/next-backend CARGO_BUILD_JOBS=2
fi
# No incremental cache: in target/next-backend it grew to tens of GB (the disk-pressure cleanup
# then deletes build outputs, and the owner's state with them).
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
export RUSTC_WORKSPACE_WRAPPER=$root/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh
# The shared build guard (07-workstreams.md §4): it waits while the measuring lock is another
# workstream's, then for 60 s of its absence, and execs cargo.
# PKG names another package built with the same settings (its tests share the frame path's
# artifacts), for example PKG=lince-stage for the Stage's tests.
#
# A build records the tree it starts from beside the binary (`lince-interface.tree.txt`: HEAD, the
# dirty paths, a hash of the diff, the dirty crates), so a figure from a binary that includes
# another workstream's uncommitted work points at its cause. Copy it with the binary.
if [ "$sub" = build ]; then
  profile=debug
  prev=
  for a in "$@"; do [ "$prev" = --profile ] && profile=$a; prev=$a; done
  [ "$profile" = dev ] && profile=debug
  mkdir -p "$CARGO_TARGET_DIR/$profile"
  if [ -n "${SNAPSHOT:-}" ]; then
    {
      echo "started $(date -Iseconds)"
      echo "head $(git -C "$root" rev-parse "$SNAPSHOT")"
      echo "built from a clean git archive snapshot of that commit: no uncommitted changes ($*)"
    } > "$CARGO_TARGET_DIR/$profile/lince-interface.tree.txt"
  else
  {
    echo "started $(date -Iseconds)"
    echo "head $(git -C "$root" rev-parse HEAD)"
    echo "diff-sha256 $(git -C "$root" diff HEAD | sha256sum | cut -d' ' -f1)"
    echo "dirty-crates $(git -C "$root" status --porcelain | sed -E 's/^.. //' | grep -oE '^crates/[^/]+' | sort -u | tr '\n' ' ')"
    echo "status:"
    git -C "$root" status --porcelain
  } > "$CARGO_TARGET_DIR/$profile/lince-interface.tree.txt" 2>/dev/null || true
  fi
fi
exec "$root/.agents/reports/interface-architecture/tools/cargo-guarded.sh" program "$sub" -p "${PKG:-lince-interface}" ${opt[@]+"${opt[@]}"} "$@"
