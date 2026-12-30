set -euo pipefail

out="$1"
suite="$2"
quality="$3"
part="$4"
root="$(cd "$(dirname "$0")/.." && pwd)"
archive="${LYNX_REALISTIC:-$HOME/git/lynx-realistic}"
base="$archive/lynx_v3.blend"
model="$out/winter.blend"
mkdir -p "$out"
if [[ $suite == runtime && -f "$out-reuse/lynx.bin" ]]; then
    cp "$out-reuse"/{lynx.bin,winter.blend} "$out/"
else
    blender -b "$base" --python-exit-code 1 -P "$root/winter/Rebuild.py" -- "$archive/lynx.blend" "$model"
    if [[ $part == 1 ]]; then
        blender -b "$model" --python-exit-code 1 --python-text Checks.py
    fi
    if [[ $suite == runtime ]]; then
        blender -b "$model" --python-exit-code 1 -P "$root/winter/Bake.py" -- "$out/lynx.bin"
    fi
fi

case "$quality" in
    draft) scale=.68; samples=18 ;;
    full) scale=1; samples=48 ;;
    *) exit 2 ;;
esac
case "$part" in
    1) frames=(01_walk 02_rest); heads=(face_1 face_2); poses=(standing walking resting); turns=(standing front back profile reverse rear_walk) ;;
    2) frames=(03_leap 04_seated); heads=(face_3 face_4); poses=(leap seated profile); turns=(side_rest reverse_rest rear_rest side_sit rear_sit chest) ;;
    3) frames=(05_swat 06_reach); heads=(face_5 face_6); poses=(swat reach shoulder); turns=(reverse_leap approach reverse_swat rear_swat side_reach reverse_reach) ;;
    *) exit 2 ;;
esac

render() {
    local version="$1" lighting="$2" n="$3" scene="$model"
    shift 3
    if [[ $version == v3 ]]; then
        scene="$base"
    fi
    blender -b "$scene" --python-exit-code 1 -P "$root/winter/Study.py" -- "$out/review/$version" "$lighting" "$scale" "$n" "$@"
}

case "$suite" in
    checks) ;;
    runtime)
        mkdir -p "$out/actor"
        cp "$root/actor/"*.rs "$out/actor/"
        rustc --version
        rustc --edition=2024 -O "$out/actor/atlas.rs" -o "$out/atlas"
        "$out/atlas" "$out/walkers.bin"
        rustc --edition=2024 --test "$out/actor/mod.rs" -o "$out/suite"
        "$out/suite"
        rustc --edition=2024 -O --test "$out/actor/mod.rs" -o "$out/measure"
        LYNX_OUTPUT="$out/native" "$out/measure" --ignored --nocapture
        ;;
    portraits) render v4 neutral "$samples" "${frames[@]}" "${heads[@]}" ;;
    shapes)
        for stage in clay silhouette; do
            render v4 "$stage" 6 "${frames[@]}" "${poses[@]}"
        done ;;
    gait)
        gait=()
        for i in $(seq $((part-1)) 3 28); do
            gait+=("$(printf 'flank_%02d' "$i")")
            if [[ $((i%4)) == 0 ]]; then
                gait+=("$(printf 'coming_%02d' "$i")" "$(printf 'leaving_%02d' "$i")")
            fi
        done
        if [[ $quality == draft ]]; then
            samples=9
        fi
        render v4 neutral "$samples" "${gait[@]}"
        ;;
    turns) render v4 neutral "$samples" "${turns[@]}" ;;
    studio) render v4 neutral "$samples" "${poses[@]}" ;;
    winter) render v4 snow "$samples" "${frames[@]}" ;;
    daylight) render v4 snow "$samples" "${frames[@]}" "${heads[@]}" ;;
    reflections)
        cases=(orbit key stride)
        blender -b "$model" --python-exit-code 1 --python-text Optics.py -- "$out/review/v4" "${cases[part-1]}" "$scale" "$samples"
        ;;
    comparison)
        for version in v3 v4; do
            render "$version" clay 8 "${poses[@]}"
            render "$version" silhouette 6 "${poses[@]}"
            render "$version" neutral "$samples" "${poses[@]}"
            render "$version" snow "$samples" "${poses[@]}"
        done ;;
    *) exit 2 ;;
esac
