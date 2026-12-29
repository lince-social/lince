set -euo pipefail

die() {
  echo "Lince: $*" >&2
  exit 1
}

usage() {
  echo 'Usage: lince-fetch debug|release [--current [--if-missing COMMAND]]' >&2
  exit 2
}

repo=lince-social/lince
api=repos/$repo
target=x86_64-unknown-linux-gnu
package=lince-$target.tar.gz
mode=${1:-}
case "$mode" in
  debug) name=lince-desktop-debug ;;
  release) name=lince-binary-artifacts-$target ;;
  *) usage ;;
esac
shift
current=false
if [[ $mode == release ]]; then current=true; fi
on_missing=
if [[ ${1:-} == --current ]]; then
  current=true
  shift
  if [[ $# == 2 && $1 == --if-missing && -x $2 ]]; then
    on_missing=$2
    shift 2
  fi
fi
[[ $# == 0 ]] || usage

main_revision() {
  gh api "$api/branches/main" | jq -er '.commit.sha | select(test("^[0-9a-f]{40}$"))'
}

check_main() {
  local head
  head=$(main_revision)
  [[ $head == "$sha" ]] || die "main changed. Retry the request."
}

trusted_runs() {
  jq -r --arg repo "$repo" --arg sha "$sha" --arg mode "$mode" '
    (if has("workflow_runs") then .workflow_runs[] else . end)
    | select(.head_branch == "main" and .head_sha == $sha and .head_repository.full_name == $repo)
    | select(.event == "workflow_dispatch" or .event == "push")
    | select(if $mode == "debug"
        then .path == ".github/workflows/development.yml" or .path == ".github/workflows/design.yml"
             or .path == ".github/workflows/testing.yml"
        else .path == ".github/workflows/build.yml" end)
    | select(.status != "completed" or .conclusion == "success")
    | [.id, .status, .html_url] | @tsv'
}

latest_debug() {
  local candidates run status
  candidates=$(gh api --paginate "$api/actions/artifacts?name=$name&per_page=100" |
    jq -rs --arg name "$name" '
      [.[].artifacts[] | select(.name == $name and .expired == false and .workflow_run.head_branch == "main")]
      | sort_by(.created_at) | reverse[] | [.workflow_run.id, .workflow_run.head_sha, .id, .digest] | @tsv')
  while read -r run sha id digest; do
    [[ $run =~ ^[0-9]+$ && $sha =~ ^[0-9a-f]{40}$ ]] || continue
    status=$(gh api "$api/actions/runs/$run" | trusted_runs)
    if [[ $status == "$run"$'\t'completed$'\t'* ]]; then
      if [[ $head != "$sha" ]]; then
        echo "Latest debug build is ${sha:0:12}. main is now ${head:0:12}."
      fi
      return
    fi
  done <<< "$candidates"
  die "No unexpired successful debug build on main."
}

current_build() {
  local runs run status url record pending=
  if [[ $mode == release ]]; then
    record=$(gh api "$api/releases?per_page=20" |
      jq -r --arg sha "$sha" --arg name "$package" '
        first(.[] | select(.draft == false and (.tag_name | startswith("rolling-")) and .target_commitish == $sha)
          | .assets[] | select(.name == $name) | [.id, .digest] | @tsv) // empty')
    if [[ -n $record ]]; then
      read -r id digest <<< "$record"
      published=true
      return
    fi
  fi
  runs=$(gh api --paginate "$api/actions/runs?branch=main&head_sha=$sha&per_page=100" | trusted_runs)
  while read -r run status url; do
    [[ $run =~ ^[0-9]+$ ]] || continue
    if [[ $status != completed ]]; then
      pending=${url:-run $run}
      continue
    fi
    record=$(gh api --paginate "$api/actions/runs/$run/artifacts?name=$name&per_page=100" |
      jq -rs --arg name "$name" '
        first(.[].artifacts[] | select(.name == $name and .expired == false) | [.id, .digest] | @tsv) // empty')
    if [[ -n $record ]]; then
      read -r id digest <<< "$record"
      return
    fi
  done <<< "$runs"
  if [[ -n $pending ]]; then
    echo "Build already in progress for ${sha:0:12}: $pending"
    exit 0
  fi
  [[ -n $on_missing ]] || die "No $mode build for main (${sha:0:12})."
  check_main
  exec "$on_missing" "$sha"
}

lockdir=${XDG_RUNTIME_DIR:-$HOME/.cache}
mkdir -p "$lockdir"
exec 9>>"$lockdir/lince-$mode.lock"
flock -n 9 || die "Another $mode request is already running."
head=$(main_revision)
sha=$head
published=false
if $current; then current_build; else latest_debug; fi
[[ $id =~ ^[0-9]+$ && $digest =~ ^sha256:[0-9a-f]{64}$ ]] || die "Invalid asset ID or missing SHA-256 digest."

if [[ $mode == debug ]]; then
  dest=$HOME/.local/bin/lince-dev
else
  dest=$HOME/Downloads/lince-${sha:0:12}-$target.tar.gz
fi
mkdir -p "${dest%/*}"
tmp=$(mktemp -d "${dest%/*}/.lince-XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
cd "$tmp"
echo "Downloading $mode desktop for ${sha:0:12}..."
if $published; then
  gh api -H 'Accept: application/octet-stream' "$api/releases/assets/$id" > download
else
  gh api "$api/actions/artifacts/$id/zip" > download
fi
printf '%s  download\n' "${digest#sha256:}" | sha256sum --check --strict --status || die "Download checksum mismatch."

if [[ $mode == debug ]]; then
  unzip -p download debug-build-info.json > info.json
  unzip -p download lince > desktop
  result=desktop
else
  result=download
  if ! $published; then
    unzip -p download "$package" > archive
    expected=$(unzip -p download "$package.sha256")
    read -r checksum filename <<< "$expected"
    [[ $expected != *$'\n'* && $filename == "$package" && $checksum =~ ^[0-9a-f]{64}$ ]] ||
      die "Invalid release checksum file."
    printf '%s  archive\n' "$checksum" | sha256sum --check --strict --status || die "Release checksum mismatch."
    result=archive
  fi
  tar -xOzf "$result" lince/revision > revision
  [[ $(<revision) == "$sha" ]] || die "Release revision mismatch."
  tar -xOzf "$result" lince/build-info.json > info.json
  tar -xOzf "$result" lince/bin/lince > desktop
fi
jq -L "${identity:?}" -es --arg revision "$sha" --arg target "$target" --arg mode "$mode" \
  'include "build-info"; desktop_build($revision; $target; $mode)' info.json >/dev/null ||
  die "Expected a $mode desktop for $sha on $target."
[[ $(od -An -tx1 -N4 desktop | tr -d ' \n') == 7f454c46 ]] || die "Missing ELF executable."

if [[ $mode == debug ]]; then
  chmod 755 desktop
  mkdir -m700 home config state data cache run
  HOME=$tmp/home XDG_CONFIG_HOME=$tmp/config XDG_STATE_HOME=$tmp/state XDG_DATA_HOME=$tmp/data \
    XDG_CACHE_HOME=$tmp/cache XDG_RUNTIME_DIR=$tmp/run timeout 20 lince-dev-run "$tmp/desktop" --build-info > actual.json
  jq -es 'length == 2 and .[0] == .[1]' info.json actual.json >/dev/null ||
    die "The debug executable disagrees with its build metadata."
fi
if $current; then check_main; fi
mv -fT -- "$result" "$dest"
echo "Verified $mode ${sha:0:12} → $dest"
