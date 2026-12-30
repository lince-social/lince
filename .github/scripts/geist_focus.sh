#!/usr/bin/env bash
# Isolate owner failures early. The release gate still runs the joined product.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && $(git rev-parse HEAD) == "$GITHUB_SHA" ]]
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$RUNNER_TEMP/geist-$LANE"
export XDG_RUNTIME_DIR="$HOME/run" XDG_STATE_HOME="$HOME/state" XDG_DATA_HOME="$HOME/data"
export XDG_CONFIG_HOME="$HOME/config" XDG_CACHE_HOME="$HOME/cache"
(
  umask 077
  mkdir -p "$HOME" "$XDG_RUNTIME_DIR" "$XDG_STATE_HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME"
)
failed=0
exercise() {
  cargo test --locked --no-fail-fast "$@" || failed=1
}
case "$LANE" in
  compile)
    python3 -IB .github/scripts/geist_acceptance_cases.py
    export LINCE_GEIST_SOURCE_AUDIT="$GITHUB_SHA"
    python3 -IB .github/scripts/geist_inventory_cases.py
    python3 -IB .github/scripts/geist_inventory.py plan
    cargo check --locked --keep-going --tests \
      -p lince-interface -p lince-cell -p lince-cell-services -p lince-laboratory -p lince-simulation || failed=1
    python3 -IB .github/scripts/geist_inventory.py changes
    ;;
  core)
    exercise -p lince-worker --test b53 -- cancellation_after_dispatch --test-threads=1
    exercise -p nucleus --test geist_graph -- --test-threads=1
    exercise -p nucleus --lib -- trust_analysis::remote::tests --test-threads=1
    exercise -p engine --test command_queries --test karma_geist -- --test-threads=1
    exercise -p lince-karma --test karma_occurrence --test karma_calendar -- --test-threads=1
    exercise -p lince-simulation --test karma_preview -- --test-threads=1
    python3 -IB crates/store/tests/geist_upgrade.py || failed=1
    ;;
  owners)
    export LINCE_GEIST_SOURCE_AUDIT="$GITHUB_SHA"
    (umask 077; openssl rand 32 > "$RUNNER_TEMP/geist-audit-key")
    LINCE_GEIST_AUDIT_DIGEST=$(sha256sum "$RUNNER_TEMP/geist-audit-key" | cut -d' ' -f1)
    export LINCE_GEIST_AUDIT_DIGEST
    export LINCE_GEIST_COVERAGE_CASES="$PWD/target/geist-focus/coverage-cases.jsonl"
    export LINCE_GEIST_OWNER_RECEIPTS=test-cell-geist_coverage
    if bash .github/scripts/geist_ephemeris.sh; then
      export LINCE_DE440S="$RUNNER_TEMP/de440s.bsp"
    else
      failed=1
    fi
    python3 -IB .github/scripts/geist_inventory_cases.py
    python3 -IB .github/scripts/geist_inventory.py plan
    cargo build --locked -p lince-laboratory --bin lince-laboratory-worker
    export LINCE_GEIST_TEST_WORKER="$PWD/target/debug/lince-laboratory-worker"
    exercise -p lince-ecad --test ailuros_bench -- --test-threads=1
    exercise -p lince-cell --test geist_coverage -- --test-threads=1
    ;;
  headless)
    cargo build --locked -p lince-laboratory --bin lince-laboratory-worker
    cargo build --locked -p lince --no-default-features --bin lince
    python3 -IB - <<'PY'
from pathlib import Path
import json
import runpy
import tempfile

runner = runpy.run_path("crates/laboratory/tests/geist_product.py")
with tempfile.TemporaryDirectory(prefix="geist-") as temporary:
    root = Path(temporary)
    env = runner["scratch"](root)
    env["LINCE_GEIST_TEST_WORKER"] = str(Path("target/debug/lince-laboratory-worker").resolve())
    output = Path("target/geist-focus").resolve()
    runner["journey"](Path("target/debug/lince").resolve(), env, root, output)
    verified = runpy.run_path("crates/laboratory/tests/geist_routes.py")["external_deployment"]
    runner["require"](verified(json.loads((output / "external-deployment.json").read_text())),
                      "External deployment lacks a verified approval, effect or rollback")
PY
    ;;
  laboratory)
    exercise -p geist --lib -- --test-threads=1
    exercise -p lince-laboratory --lib --test geist --test geist_contracts --test geist_control --test geist_project --test geist_learning -- --test-threads=1
    ;;
  learning)
    export CARGO_PROFILE_RELEASE_LTO=thin
    exercise -p geist --lib -- --test-threads=1
    exercise --release -p lince-laboratory --lib -- geist::learning:: --test-threads=1
    exercise --release -p lince-laboratory --test geist_learning -- --include-ignored --show-output --test-threads=1
    ;;
  studies)
    export CARGO_PROFILE_RELEASE_LTO=thin
    exercise --release -p lince-laboratory --test geist -- integrated_studies_one_worker_binary --ignored --nocapture --test-threads=1
    export LINCE_GEIST_MEASUREMENT="$PWD/target/geist-focus/seeds.json"
    exercise --release -p lince-laboratory --test geist_seeds -- --ignored --test-threads=1
    ;;
  placement)
    export CARGO_PROFILE_RELEASE_LTO=thin
    bash .github/actions/linux-build/ubuntu.sh patchelf
    # Link the actual desktop worker and the mounted test. Only the functional
    # case runs here. The separate latency trial requires an idle reference host.
    cargo build --locked --release -p lince --bin lince \
      --message-format=json-render-diagnostics > target/placement.jsonl
    cargo test --locked --release -p lince-interface --lib --features placement-test --no-run \
      --message-format=json-render-diagnostics >> target/placement.jsonl
    python3 -IB .github/scripts/geist_bundle.py target/placement.jsonl --placement-only
    LINCE_GEIST_TEST_WORKER="$PWD/target/geist-suite/lince" \
      target/geist-suite/test-interface-lince_interface mounted_placement_survives \
        --ignored --test-threads=1 | tee target/geist-focus/rehearsal.log
    grep -q 'test result: ok. 1 passed;' target/geist-focus/rehearsal.log
    target/geist-suite/test-interface-lince_interface --test-threads=1 --exact \
      geist::media::permission::source_memory::recorded_media_checks_distinct_frames_patch_and_pcm \
      geist::media::permission::source_memory::recorded_media_peak_preserves_open_samples_and_transient_high_water \
      | tee target/geist-focus/recorded-media.log
    grep -q 'test result: ok. 2 passed;' target/geist-focus/recorded-media.log
    ;;
  host)
    # Rebuild and exercise only the optimized library needed for the
    # reference disk and idle profiles. Its release flags match integration.
    export CARGO_PROFILE_RELEASE_LTO=thin
    bash .github/actions/linux-build/ubuntu.sh patchelf
    cargo test --locked --release --lib --no-run -p lince-laboratory \
      --message-format=json-render-diagnostics | tee target/host.jsonl \
      | jq --unbuffered -r 'select(.reason=="compiler-artifact" and .fresh == false) | .target.name'
    python3 -IB .github/scripts/geist_bundle.py target/host.jsonl --host-only
    target/geist-suite/test-laboratory-geist_host geist::adoption:: --test-threads=1
    ;;
  cell)
    cargo build --locked -p lince-laboratory --bin lince-laboratory-worker
    export LINCE_GEIST_TEST_WORKER="$PWD/target/debug/lince-laboratory-worker"
    exercise -p lince-cell-services --lib -- --test-threads=1
    exercise -p lince-cell --lib --test geist --test geist_karma --test geist_dispatch -- --test-threads=1
    exercise -p lince-fiote --test runtime -- --test-threads=1
    exercise -p lince-fiote-castle --lib -- --test-threads=1
    ;;
  lynx)
    exercise -p lince-interface -p lince-components -p nucleus --lib -- lynx:: 'geist::catalogue' 'a_press_cannot_outlive_focus' --test-threads=1
    ;;
  interface)
    bash .github/actions/linux-build/ubuntu.sh ffmpeg
    command -v ffmpeg ffprobe
    exercise -p lince-av --lib -- --test-threads=1
    export LINCE_GEIST_TEST_WORKER="$PWD/target/debug/lince-interface"
    exercise -p lince-interface --test geist_fixtures --test geist_media -- --test-threads=1
    export LINCE_GEIST_DESKTOP_CASES="$PWD/target/geist-focus/desktop-cases.json"
    exercise -p lince-stage --lib -- closing_the_focus --test-threads=1
    exercise -p lince-interface --lib -- geist verified_organ_tabs_reacquire 'commands::tests' 'automation::tests' 'canvas_host::topology::behavior' 'driver::bench_castle' 'driver::observed_layer' --test-threads=1
    exercise -p lince-interface --lib -- independent_hillside_users_keep_identical_products_through_fiote_and_both_editors native_studio_ mounted_placement_survives occupied_review_has_a_separate_authorized_visit furnishings_have_one_delivery_and_keep_household_selection --ignored --show-output --test-threads=1
    ;;
  *) echo "Unknown Geist test group" >&2; exit 2 ;;
esac
if [[ "$LANE" == placement || "$LANE" == host ]]; then
  archive="geist-focus-$LANE.tar.gz"
  tar -C target -cf - geist-suite | pigz -1 > "target/geist-focus/$archive"
  (cd target/geist-focus && sha256sum "$archive" > "$archive.sha256")
  cat "target/geist-focus/$archive.sha256" >> "$GITHUB_STEP_SUMMARY"
fi
exit "$failed"
