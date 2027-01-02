#!/usr/bin/env bash
set -euo pipefail

scratch=$1
echo "::group::2D and 3D checks on Mesa"
bash .github/test-desktop.sh --image-only
mkdir -m 700 "$scratch/mesa" "$scratch/mesa/run" "$scratch/mesa/content"
run_mesa() {
  local binary
  binary=$(realpath -e "$1") || return 1
  shift
  docker run --rm --network none --user "$(id -u):$(id -g)" -w /scratch \
    -e HOME=/scratch -e XDG_RUNTIME_DIR=/scratch/run -e XDG_CONFIG_HOME=/scratch/config \
    -e XDG_DATA_HOME=/scratch/data -e XDG_STATE_HOME=/scratch/state -e XDG_CACHE_HOME=/scratch/cache \
    -e LINCE_CONTENT=/scratch/content -e RUST_MIN_STACK=33554432 \
    -e LINCE_STAGE_MSAA="${LINCE_STAGE_MSAA:-auto}" \
    -v "$scratch/mesa:/scratch" -v "$binary:/check:ro" lince-desktop-test /check "$@"
}

run_stage_test() {
  local binary
  binary=$(jq -Rr --arg src "$PWD/crates/stage/$1" '
    fromjson? | objects | select(.reason == "compiler-artifact" and .target.src_path == $src
      and .profile.test and .executable != null) | .executable' "$scratch"/test-*.log)
  if [[ ! -x "$binary" ]]; then echo "::error::No unique test executable for $1"; return 1; fi
  run_mesa "$binary" --exact "$2" --nocapture 2>&1 | tee "$scratch/mesa.log" || return 1
  grep -Fq 'test result: ok. 1 passed' "$scratch/mesa.log" && ! grep -Fq 'skipped:' "$scratch/mesa.log"
}

failed=0
if [[ " $PACKAGES " == *" lince-stage "* ]]; then
  run_stage_test src/lib.rs stage::windows::spatial_gpu::a_window_on_the_oblique_ground_stays_visible_and_repaints_without_camera_motion || failed=1
  run_stage_test tests/gated_gpu.rs scale::workspace_floor_repaints_at_rest_and_keeps_the_world_depth_buffer || failed=1
  run_stage_test tests/gated_gpu.rs scale::opaque_scale_pixels_match_the_general_world_pass || failed=1
  LINCE_STAGE_MSAA=off run_stage_test tests/gated_gpu.rs scale::a_slanted_edge_has_subpixel_coverage_without_widening || failed=1
  grep -Fq 'World coverage 1x,' "$scratch/mesa.log" || failed=1
  LINCE_STAGE_MSAA=4 run_stage_test tests/gated_gpu.rs scale::a_slanted_edge_has_subpixel_coverage_without_widening || failed=1
  grep -Eq 'World coverage [24]x,' "$scratch/mesa.log" || failed=1
  run_stage_test tests/gated_gpu.rs scale::a_tilted_door_blends_the_aperture_in_screen_pixels || failed=1
  run_stage_test tests/gated_gpu.rs scale::ten_thousand_occurrences_share_one_geometry_allocation_across_eight_views || failed=1
  run_stage_test tests/gated_gpu.rs scale::earth_trip::photo_floor_shares_depth_with_three_thousand_meshes_and_three_hundred_faces || failed=1
  run_stage_test tests/gated_gpu.rs scale::tiles::zoom_reverse_and_edit_upload_only_selected_tiles_within_the_frame_budget || failed=1
  run_stage_test tests/spatial_gpu.rs spatial_faces_and_occluders_agree_on_screen_and_in_print_and_ctrl_print_frames || failed=1
fi
if [[ " $PACKAGES " == *" lince-interface "* ]]; then
  run_mesa "$LINCE_GEIST_TEST_WORKER" drive --suite 2d --report /scratch/2d.json || failed=1
  jq -e 'select(.host == "headless" and .passed == 1 and .failed == 0) |
    .cases[0].steps[] | select(.step == "check-2d") | .detail |
    select(.grid_frames >= 100 and .pixels_checked > 40000000 and (.zooms | length) == 4)' "$scratch/mesa/2d.json" || failed=1
  run_mesa "$LINCE_GEIST_TEST_WORKER" drive --suite 3d --report /scratch/3d.json || failed=1
  jq -e 'select(.host == "headless" and .passed == 1 and .failed == 0) |
    .cases[0].steps[] | select(.step == "check-3d") | .detail |
    select(.window_frames == 8 and .screenshots == ["Print","Ctrl+Print"])' "$scratch/mesa/3d.json" || failed=1
fi
echo "::endgroup::"
exit "$failed"
