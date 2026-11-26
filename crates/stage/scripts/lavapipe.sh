#!/usr/bin/env bash
# A new or changed GPU path runs here first: Mesa's software Vulkan (lavapipe) with the Khronos
# validation layer and GPU-assisted validation, before the real GPU (render's GPU safety rule).
# Run it through tools/run-guarded.sh, inside the development shell:
#
#   nix develop .#interface -c .agents/reports/interface-architecture/tools/run-guarded.sh render \
#     crates/stage/scripts/lavapipe.sh proof <stage-proof binary> <tag>
#   … lavapipe.sh test <test binary> [test name filter]
#   … lavapipe.sh run <stage-proof binary> <tag> <scenario and options…>
#
# `proof` runs the `program` scenarios (idle, panned, three programs, fullscreen, still windows),
# 3 s each, into target/next-render/lvp/program/<tag>-*.json; use a release binary (in debug,
# Content is too slow there and the scenario stops at bring-up). `test` runs a test binary
# (`cargo test --no-run` prints its path) one test at a time. Each prints the exit code and the
# validation errors other than naga's VUID-StandaloneSpirv-None-10684, the one expected.
set -u
export VK_DRIVER_FILES=${LVP_ICD:-/nix/store/v2isk5r5fzlriczi14ckn20hf45079di-mesa-26.1.2/share/vulkan/icd.d/lvp_icd.x86_64.json}
export VK_LAYER_PATH=${LVP_LAYERS:-/nix/store/dmbsm2kdcnnzyx5hwip3r3xkbkplrvb4-vulkan-validation-layers-1.4.341.0/share/vulkan/explicit_layer.d}
export VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation
export VK_LAYER_GPUAV_ENABLE=1
# The Stage's caches in the session's temporary directory, never under the user's home (DR-74).
export LINCE_STAGE_CACHE_DIR=${LINCE_STAGE_CACHE_DIR:-/home/user/.claude/jobs/c9fcd6a7/tmp/stage-cache}
[ -e "$VK_DRIVER_FILES" ] || { echo "no lavapipe ICD at $VK_DRIVER_FILES (set LVP_ICD)"; exit 2; }
# LVP_DIRECT=1: lavapipe through the Stage's own direct driver loading (render's DR-67) instead of
# the loader's VK_DRIVER_FILES, so that path runs under validation too.
if [ -n "${LVP_DIRECT:-}" ]; then export LINCE_STAGE_VULKAN_DRIVER=$VK_DRIVER_FILES; unset VK_DRIVER_FILES; fi
report() {  # report <name> <exit code> <output file>
  local all other
  all=$(grep -c 'Validation Error' "$3")
  other=$(grep 'Validation Error' "$3" | grep -vc 'VUID-StandaloneSpirv-None-10684')
  echo "$1 exit $2; validation errors $all (other than naga's 10684: $other)"
}
case ${1:-} in
proof)
  bin=$2; tag=$3
  out=$(dirname "$0")/../../../target/next-render/lvp/program
  mkdir -p "$out"
  for spec in "idle:program --seconds 3 --one-output" "pan:program --seconds 3 --one-output --canvas pan" \
    "three:program --seconds 3 --one-output --producers 3 --canvas pan" "full:program --seconds 3 --one-output --program-size full" \
    "stills:program --seconds 3 --one-output --static-windows 9"; do
    name=$tag-${spec%%:*}; args=${spec#*:}
    # shellcheck disable=SC2086
    timeout 600 "$bin" $args > "$out/$name.json" 2> "$out/$name.err"
    report "$name" $? "$out/$name.json"
  done
  ;;
test)
  bin=$2
  log=$(mktemp /tmp/lince-lavapipe.XXXXXX)
  timeout 1500 "$bin" ${3:+"$3"} --test-threads 1 --nocapture > "$log" 2>&1
  report "$(basename "$bin")" $? "$log"
  grep -E "^test .*\.\.\. (ok|FAILED)|test result|panicked" "$log" | head -20
  echo "log: $log"
  ;;
run)
  # One proof run with the given scenario and options, into target/next-render/lvp/run/<tag>.json.
  bin=$2; tag=$3; shift 3
  out=$(dirname "$0")/../../../target/next-render/lvp/run
  mkdir -p "$out"
  timeout 600 "$bin" "$@" > "$out/$tag.json" 2> "$out/$tag.err"
  report "$tag" $? "$out/$tag.json"
  ;;
*)
  echo "usage: lavapipe.sh proof <stage-proof> <tag> | lavapipe.sh test <test binary> [filter] | lavapipe.sh run <stage-proof> <tag> <args…>"; exit 2 ;;
esac
