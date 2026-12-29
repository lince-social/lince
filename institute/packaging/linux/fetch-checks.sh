set -euo pipefail
export HOME="$PWD/home" XDG_RUNTIME_DIR="$PWD/run" fixtures="$PWD"
mkdir -p "$HOME" "$XDG_RUNTIME_DIR" release/lince/bin
revision=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
target=x86_64-unknown-linux-gnu
package=lince-$target.tar.gz
jq -nc --arg revision "$revision" --arg target "$target" \
  '{revision:$revision,target:$target,profile:"debug",instrumented:false,optimized:false,opt_level:"1",
    features:{ui:true,instinct:true,park:true,facade:true}}' > debug-build-info.json
response=$(<debug-build-info.json)
export response
"$CC" -x c -o lince - <<'C'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int main(int argc, char **argv) {
  if (argc != 2 || strcmp(argv[1], "--build-info") || !getenv("LINCE_HOST_LD_LIBRARY_PATH")) return 1;
  puts(getenv("response"));
  return 0;
}
C
zip -q debug.zip lince debug-build-info.json
cp lince release/lince/bin/
echo "$revision" > release/lince/revision
jq '. + {version:"1",optimized:true,profile:"release",opt_level:"3"}' debug-build-info.json > release/lince/build-info.json
tar -czf "$package" -C release lince
sha256sum "$package" > "$package.sha256"
zip -q release.zip "$package" "$package.sha256"

gh() {
  local endpoint=${!#}
  case "$endpoint" in
    */branches/main)
      if [[ $scenario == advanced && -e $fixtures/queried ]]; then
        echo '{"commit":{"sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}'
      else
        echo '{"commit":{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}'
      fi ;;
    */releases\?*) cat "$fixtures/releases" ;;
    */actions/runs\?*) touch "$fixtures/queried"; cat "$fixtures/runs" ;;
    */actions/runs/7) cat "$fixtures/run.json" ;;
    */actions/runs/7/artifacts\?*|*/actions/artifacts\?*) cat "$fixtures/artifacts" ;;
    */actions/artifacts/8/zip|*/releases/assets/9)
      if [[ $scenario == corrupt ]]; then echo invalid; else cat "$fixtures/$archive"; fi ;;
    *) echo "Unexpected GitHub request $endpoint" >&2; return 1 ;;
  esac
}
export -f gh
export scenario=found archive=debug.zip
printf '#!%s\n' "$BASH" > dispatch
cat >> dispatch <<'DISPATCH'
echo "$1" > "$fixtures/request"
DISPATCH
chmod +x dispatch
request=(debug --current --if-missing "$PWD/dispatch")
prepare() {
  local workflow=$1 artifact=$2
  jq -nc --arg revision "$revision" --arg workflow "$workflow" \
    '{id:7,head_branch:"main",head_sha:$revision,head_repository:{full_name:"lince-social/lince"},
      event:"workflow_dispatch",path:(".github/workflows/"+$workflow),status:"completed",conclusion:"success",html_url:"https://example.org/7"}' > run.json
  jq '{workflow_runs:[., (. | .head_repository.full_name="fork/lince" | .id=10)] | reverse}' run.json > runs
  jq -nc --arg name "$artifact" --arg sha "$revision" --arg hash "$(sha256sum "$archive" | cut -d' ' -f1)" \
    '{artifacts:[{id:8,name:$name,digest:("sha256:"+$hash),expired:false,workflow_run:{id:7,head_sha:$sha,head_branch:"main"}}]}' > artifacts
}
prepare development.yml lince-desktop-debug
lince-fetch debug
dest=$HOME/.local/bin/lince-dev
cmp lince "$dest"
test -x "$dest"
echo saved > "$dest"
if scenario=corrupt lince-fetch "${request[@]}"; then exit 1; fi
if response='{}' lince-fetch "${request[@]}"; then exit 1; fi
rm -f queried
if scenario=advanced lince-fetch "${request[@]}"; then exit 1; fi
test "$(<"$dest")" = saved
jq '{workflow_runs:[(. | .status="in_progress")]}' run.json > runs
lince-fetch "${request[@]}" | grep -F 'https://example.org/7'
test ! -e request
prepare design.yml lince-desktop-debug
lince-fetch "${request[@]}"
cmp lince "$dest"
sed -i 's/"expired":false/"expired":true/' artifacts
if lince-fetch debug; then exit 1; fi
lince-fetch "${request[@]}"
test "$(<request)" = "$revision"
rm request

echo '[]' > releases
archive=release.zip
prepare build.yml "lince-binary-artifacts-$target"
lince-fetch release
dest=$HOME/Downloads/lince-${revision:0:12}-$target.tar.gz
cmp "$package" "$dest"
rm "$dest" runs
archive=$package
jq -nc --arg sha "$revision" --arg name "$package" --arg hash "$(cut -d' ' -f1 "$package.sha256")" \
  '[{draft:false,tag_name:"rolling-1-2",target_commitish:$sha,assets:[{id:9,name:$name,digest:("sha256:"+$hash)}]}]' > releases
lince-fetch release --current
cmp "$package" "$dest"
test ! -e request
touch "${out:?}"
