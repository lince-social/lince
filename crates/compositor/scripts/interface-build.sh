#!/usr/bin/env bash
# lince-interface built with crates/interface/scripts/build-measure.sh's settings (target/next-backend, the frame
# path optimised), through the shared guard as the compositor workstream: for the glue's tests and
# the nested checks (HANDOFF §4). Run from anywhere inside the development shell.
# usage: interface-build.sh build|test [cargo args...]
set -eu
root=/home/user/git/lince-social/lince
G=$root/.agents/reports/interface-architecture/tools
sub=$1; shift
opt=()
for p in lince-stage lince-wire lince-content lince-components lince-dynamics lince-scene lince-journal lince-interface parley swash skrifa read-fonts harfrust fontique zeno ash rapier3d-f64 parry3d-f64 lince-compositor smithay wayland-server wayland-backend; do
  opt+=(--config "profile.dev.package.$p.opt-level=3" --config "profile.dev.package.$p.debug-assertions=false" --config "profile.dev.package.$p.overflow-checks=false")
done
cd "$root"
export CARGO_TARGET_DIR=$root/target/next-backend CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
export RUSTC_WORKSPACE_WRAPPER=$G/lince-rustc-wrapper.sh
exec "$G/cargo-guarded.sh" compositor "$sub" -p lince-interface "${opt[@]}" "$@"
