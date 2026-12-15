#!/usr/bin/env bash
# Isolate owner failures early. The release gate still runs the joined product.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && $(git rev-parse HEAD) == "$GITHUB_SHA" ]]
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$RUNNER_TEMP/geist-$LANE"
export XDG_RUNTIME_DIR="$HOME/run" XDG_STATE_HOME="$HOME/state" XDG_DATA_HOME="$HOME/data"
export XDG_CONFIG_HOME="$HOME/config" XDG_CACHE_HOME="$HOME/cache"
mkdir -m 700 -p "$HOME" "$XDG_RUNTIME_DIR" "$XDG_STATE_HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME"
failed=0
exercise() {
  cargo test --locked --no-fail-fast "$@" || failed=1
}
case "$LANE" in
  compile)
    python3 -IB .github/scripts/geist_examples.py
    cargo check --locked --keep-going --tests \
      -p lince-interface -p lince-cell -p lince-laboratory -p lince-simulation
    ;;
  core)
    exercise -p nucleus --test geist_graph -- --test-threads=1
    exercise -p nucleus --lib -- trust_analysis::remote::tests --test-threads=1
    exercise -p engine --test command_queries --test karma_geist -- --test-threads=1
    exercise -p lince-karma --test karma_occurrence -- --test-threads=1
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
    python3 -IB .github/scripts/geist_inventory.py plan
    cargo build --locked -p lince-laboratory --bin lince-laboratory-worker
    export LINCE_GEIST_TEST_WORKER="$PWD/target/debug/lince-laboratory-worker"
    exercise -p lince-cell --test geist_coverage -- --test-threads=1
    ;;
  laboratory)
    exercise -p geist --lib -- --test-threads=1
    python3 -IB .github/scripts/geist_examples.py
    exercise -p lince-laboratory --lib --test geist --test geist_plan --test geist_control --test geist_project --test geist_learning -- --test-threads=1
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
  cell)
    cargo build --locked -p lince-laboratory --bin lince-laboratory-worker
    export LINCE_GEIST_TEST_WORKER="$PWD/target/debug/lince-laboratory-worker"
    exercise -p lince-cell --lib --test geist --test geist_karma --test geist_dispatch -- --test-threads=1
    ;;
  interface)
    cargo build --locked -p lince-interface --bin lince-interface
    export LINCE_GEIST_TEST_WORKER="$PWD/target/debug/lince-interface"
    exercise -p lince-interface --test geist_fixtures --test geist_media -- --test-threads=1
    export LINCE_GEIST_DESKTOP_CASES="$PWD/target/geist-focus/desktop-cases.json"
    exercise -p lince-interface --lib -- geist 'canvas_host::topology::behavior' 'driver::bench_castle' 'driver::observed_layer' --test-threads=1
    ;;
  *) echo "Unknown Geist test group" >&2; exit 2 ;;
esac
exit "$failed"
