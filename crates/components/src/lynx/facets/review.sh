set -euo pipefail

out="$(realpath -m "$1")"
root="$(cd "$(dirname "$0")/.." && pwd)"
tests="$out/facets"
mkdir -p "$tests"
cp "$root"/{mod,clip,model,skeleton,play,gait,behavior,render,tests}.rs "$tests/"
cp "$root/facets.bin" "$tests/"
blender -b "$root/lynx_facets.blend" --python-exit-code 1 -P "$root/facets/Checks.py" -- "$tests/saved.f32"
blender -b "$root/lynx_facets.blend" --python-exit-code 1 -P "$root/facets/Animate.py" -- "$tests/animated.blend"
blender -b "$tests/animated.blend" --python-exit-code 1 -P "$root/facets/Checks.py" -- "$tests/rebuilt.f32"
blender -b "$tests/animated.blend" --python-exit-code 1 -P "$root/facets/Bake.py" -- "$tests/rebuilt.bin"
rustc --edition=2024 --test "$tests/mod.rs" -o "$tests/checks"
"$tests/checks"
for variant in saved rebuilt; do
    LYNX_VERTICES="$tests/$variant.f32" "$tests/checks" --ignored verify_blender_vertices --nocapture
done
cp "$tests/rebuilt.bin" "$tests/facets.bin"
rustc --edition=2024 -O --test "$tests/mod.rs" -o "$tests/bench"
"$tests/bench"
LYNX_VERTICES="$tests/rebuilt.f32" "$tests/bench" --ignored --nocapture --test-threads=1
