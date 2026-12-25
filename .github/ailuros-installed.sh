#!/usr/bin/env bash
# Ailuros Authoring: "Keep the normal installed build usable without Laboratory fixtures,
# measurement flags, a compiler or external CAD providers. Retest the packaged binary with those
# providers absent and with a separately configured provider. Run the existing store, Edit, Files,
# IDE, Karma and Workspace examples as regressions."
#
#     .github/ailuros-installed.sh <lince-x86_64-unknown-linux-gnu.tar.gz> <absent|provided>
#
# The packaged archive (as `build.yml` packages it) is unpacked and its `bin` folder (`lince` and the
# `lince-cad-brepkit` worker beside it) is all that runs in a
# container: no source tree, so nothing under `crates/laboratory` or `institute/` can be read at
# run time; no network; no Rust compiler, Cargo or rustup; empty HOME and XDG folders.
#
# - `absent`: no external CAD or simulation provider is installed either (no kicad-cli, ngspice,
#   iverilog, espflash, esptool). Commodity's route must pass on the bundled evaluators alone, and
#   the Tools view must say each external provider is not detected.
# - `provided`: ngspice and Icarus Verilog are installed in the container as a builder installs
#   them, outside Lince, and configured in the Tools view: `ailuros_tools_provider` picks ngspice,
#   iverilog and vvp through the file picker, verifies each against its digest and runs its
#   self-test, which executes the program confined on a known input and compares the answer, at
#   the versions it states (checked here against what was installed). Until then Lince neither finds nor runs
#   them: the Ailuros, Edit and store cases pass as in `absent`.
#   A separate FMU built on the runner exercises the packaged Inspector
#   and confined worker. A clean recipient gets only the saved project.
#
# Each mode runs the ordinary interface suite and the Ailuros selection (the mandatory Protein case,
# the Ailuros fast cases, the two journeys), the Edit cases and the component store case on the
# null host (no GPU), after checking the binary is the packaged release build.
set -euo pipefail

# The service owns only its delegated subtree. Mount that subtree in
# the offline installation so each external tool and CAD worker can get
# its own enforced limits and a further private network namespace.
if [[ ${1:-} == --isolated ]]; then
    : "${LINCE_WORKER_CGROUP:?a delegated service is required}"
    root=$2 bin=$3 reports=$4
    mkdir -p "$root$LINCE_WORKER_CGROUP" "$root/opt/lince/bin" "$root/reports"
    exec bwrap --die-with-parent --new-session \
        --unshare-user --unshare-pid --unshare-ipc --unshare-net --unshare-uts \
        --ro-bind "$root" / --dev /dev --proc /proc --tmpfs /tmp \
        --ro-bind "$bin" /opt/lince/bin --bind "$reports" /reports \
        --bind "$LINCE_WORKER_CGROUP" "$LINCE_WORKER_CGROUP" \
        --clearenv --setenv PATH /usr/local/bin:/usr/bin:/bin --setenv HOME /tmp/home \
        --setenv LINCE_WORKER_CGROUP "$LINCE_WORKER_CGROUP" \
        --setenv MODE "$5" --setenv PROVIDERS "$6" --setenv REVISION "$7" \
        --chdir /tmp /bin/bash -s
fi

archive=${1:?the packaged lince archive}
mode=${2:?absent or provided}
case $mode in
    absent) providers= ;;
    provided) providers='ngspice iverilog' ;;
    *) echo "Unknown mode $mode: use absent or provided" >&2; exit 2 ;;
esac

unpacked=$(mktemp -d)
cleanup() {
    if [[ -n ${container:-} ]]; then docker rm "$container" >/dev/null; fi
    chmod -R u+w "$unpacked"
    rm -rf -- "$unpacked"
}
trap cleanup EXIT
tar -xzf "$archive" -C "$unpacked"
binary=$unpacked/lince/bin/lince
[[ -x $binary ]] || { echo "The archive holds no lince/bin/lince" >&2; exit 1; }
# The whole packaged bin folder is mounted: the CAD worker ships beside the program.
bin=$unpacked/lince/bin

image=lince-ailuros-installed-$mode
# The runtime libraries the desktop test image carries (`.github/test-desktop.sh`), and in
# `provided` mode the external providers, installed through the distribution as a builder would.
packages=$unpacked/packages
mkdir "$packages"
# Pin the reviewed amd64 packages. A rolling image can upgrade either
# provider past the versions exercised through the installation picker.
if [[ $mode == provided ]]; then
    fetch() {
        curl --fail --location --retry 4 "https://snapshot.debian.org/file/$2" -o "$packages/$1.deb"
        printf '%s  %s\n' "$3" "$packages/$1.deb" | sha256sum --check
    }
    fetch ngspice 35d6b87f4b56c9d65d83dd7acf68a5ae6d170345 \
        1e2b8a7a2640ee8bd039d9d1fc7d98e90549c371c08fb64b7ec4cf09bb3f77ee
    fetch iverilog 98727b913afd04d8b33d6572c714e173960bf49e \
        50b32f6a6c25733d05b74b447f7c7ea1e402eca6c044d9a32a65f85789029cb2
fi
docker build --tag "$image" --file - "$packages" <<'DOCKERFILE'
FROM debian:sid-slim@sha256:221cb1673dc474811ff69c5d40750ad1c7043b45df553072709a58328b6a156e
COPY . /packages/
RUN set -eu; set --; if [ -e /packages/ngspice.deb ]; then set -- /packages/*.deb; fi; \
    apt-get update && apt-get install -y --no-install-recommends \
    libseat1 libudev1 libinput10 libxkbcommon0 libpipewire-0.3-0t64 \
    libdbus-1-3 libasound2t64 libvulkan1 mesa-vulkan-drivers python3 \
    ca-certificates xkb-data libfontconfig1 fonts-dejavu-core "$@" \
    && rm -rf /var/lib/apt/lists/* /packages
DOCKERFILE

reports=${RUNNER_TEMP:-$PWD/target}/out
mkdir -p "$reports"
# Docker prepares the clean userspace. Bubblewrap runs it without the
# checkout or network and with only the service's own cgroup writable.
root=$unpacked/image
mkdir "$root"
container=$(docker create --network none "$image" /bin/true)
docker export "$container" | tar --no-same-owner --exclude='dev/*' -xf - -C "$root"
if [[ $mode == provided ]]; then
    # Compile the independent insulated body on the runner. The isolated
    # installation receives only its FMU, with the model and sources intact.
    # Neither the compiler nor this test archive ships in the Lince release.
    model=crates/worker/tests/fmu
    cc -shared -fPIC -O1 -o "$unpacked/insulated_body.so" "$model/insulated_body.c"
    mkdir -p "$root/usr/local/bin"
    python3 - "$model" "$unpacked/insulated_body.so" "$root/usr/local/bin/insulated_body.fmu" <<'MODEL'
import hashlib
import sys
import zipfile
from pathlib import Path

source, library, archive = map(Path, sys.argv[1:])
with zipfile.ZipFile(archive, "x", compression=zipfile.ZIP_STORED) as z:
    for name, path in [
        ("modelDescription.xml", source / "modelDescription.xml"),
        ("sources/buildDescription.xml", source / "buildDescription.xml"),
        ("sources/insulated_body.c", source / "insulated_body.c"),
        ("binaries/x86_64-linux/insulated_body.so", library),
    ]:
        entry = zipfile.ZipInfo(name)
        entry.external_attr = 0o100644 << 16
        z.writestr(entry, path.read_bytes())
    z.writestr(zipfile.ZipInfo("resources/readme.txt"), b"an insulated body")
print("InsulatedBody FMU SHA-256", hashlib.sha256(archive.read_bytes()).hexdigest())
MODEL
fi
install -m644 .github/ailuros-transfer.py "$root/transfer.py"
bash .github/ailuros-workers.sh bash "$0" --isolated "$root" "$bin" "$(realpath "$reports")" \
    "$mode" "$providers" "${GITHUB_SHA:-unknown}" <<'INSIDE'
set -euo pipefail
lince=/opt/lince/bin/lince
# The brepkit CAD worker travels in the same bin folder and must run from there.
[[ -x /opt/lince/bin/lince-cad-brepkit ]] || { echo "The package holds no executable lince/bin/lince-cad-brepkit" >&2; exit 1; }
mkdir -p "$HOME"
scratch=$(mktemp -d)
export XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data" XDG_STATE_HOME="$scratch/state"
export XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
export RUST_MIN_STACK=33554432
cd "$scratch"

# What this installation has, stated before anything runs.
for absent in rustc cargo rustup kicad-cli espflash esptool esptool.py; do
    if command -v "$absent" >/dev/null; then
        echo "$absent is installed; this retest needs an installation without it" >&2
        exit 1
    fi
done
for tool in ngspice iverilog; do
    if [[ " $PROVIDERS " == *" $tool "* ]]; then
        command -v "$tool" >/dev/null || { echo "$tool was to be installed and is not" >&2; exit 1; }
    elif command -v "$tool" >/dev/null; then
        echo "$tool is installed in the $MODE retest" >&2
        exit 1
    fi
done
[[ ! -e /crates && ! -e /institute ]] || { echo "A source tree is visible" >&2; exit 1; }
# vvp, Icarus's runtime, comes with the iverilog package and goes with it.
if [[ " $PROVIDERS " == *" iverilog "* ]]; then
    command -v vvp >/dev/null || { echo "vvp was to come with iverilog and did not" >&2; exit 1; }
elif command -v vvp >/dev/null; then
    echo "vvp is installed in the $MODE retest" >&2
    exit 1
fi
# The versions `ailuros-tools-provider.case` states for the providers it configures.
if [[ $MODE == provided ]]; then
    ngspice_version=$(ngspice -v 2>&1 | grep -oE 'ngspice-[0-9]+(\.[0-9]+)?' | head -1 || true)
    iverilog_version=$(iverilog -V 2>&1 | grep -oE 'version [0-9]+\.[0-9]+' | head -1 || true)
    echo "installed: $ngspice_version, Icarus Verilog $iverilog_version"
    [[ $ngspice_version == ngspice-45.2 ]] || { echo "The case states ngspice 45.2; this installation has ${ngspice_version:-none}. Pin the package or change the case's stated version." >&2; exit 1; }
    [[ $iverilog_version == "version 12.0" ]] || { echo "The case states Icarus Verilog 12.0; this installation has ${iverilog_version:-none}. Pin the package or change the case's stated version." >&2; exit 1; }
fi

# The binary is the packaged release: optimized, with the interface, Instinct and Park, as
# `build.yml` packages it. Its measurement flags are checked on the resolved graph
# (`.github/ailuros-graph.py`), which is what decides them.
"$lince" --build-info > build-info.json
python3 - build-info.json "$REVISION" "$MODE" <<'PY'
import hashlib, json, sys
info = json.load(open(sys.argv[1]))
if info.get("instrumented") is not False or info.get("profile") != "release" or info.get("opt_level") != "3" or info.get("optimized") is not True or info.get("features") != {"ui": True, "instinct": True, "park": True, "facade": True}:
    sys.exit(f"not the packaged release build: {info}")
if info.get("revision") != sys.argv[2] or info.get("target") != "x86_64-unknown-linux-gnu":
    sys.exit(f"installed release does not match revision {sys.argv[2]} and target: {info}")
digests = {}
for program in ("lince", "lince-cad-brepkit"):
    with open("/opt/lince/bin/" + program, "rb") as binary:
        digests[program] = hashlib.file_digest(binary, "sha256").hexdigest()
print("build info:", json.dumps(info))
with open(f"/reports/installed-{sys.argv[3]}-identity.json", "w") as out:
    json.dump({"build": info, "sha256": digests}, out, indent=2)
PY

status=0
run() {
    echo "::group::$MODE: lince drive $*"
    "$lince" drive "$@" --host null --revision "$REVISION" --needs logic,silicon,fmi,sensing \
        --report "/reports/installed-$MODE-$2-report.json" || status=1
    echo "::endgroup::"
}
# Check every interface case in the ordinary selection on the same null
# host. The desktop release separately renders it on the headless host.
run --suite all
# Ailuros through the installed controls, on the bundled evaluators.
run --suite ailuros
# The released solid evaluator, packaged beside lince, answering a part (Ailuros 04).
run --suite ailuros-installed
# The existing Edit cases and the component store, as regressions.
run --suite edit
run --suite components
# The separately installed providers, configured through the Tools view.
if [[ $MODE == provided ]]; then
    run --suite ailuros-provider
fi
# Separate invocations on disjoint directories. A retired writer cannot be
# brought back by an unrelated command or by confirming a shutdown on the same boot.
echo "::group::$MODE: packaged Cell transfer"
python3 /transfer.py > "/reports/installed-$MODE-transfer.json" || status=1
cat "/reports/installed-$MODE-transfer.json"
echo "::endgroup::"
exit $status
INSIDE
