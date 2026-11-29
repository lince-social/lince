#!/usr/bin/env bash
# Programs' windows keep their native performance (05-staged-plan.md, "Programs' windows keep
# their native performance"): the same program measured directly under Niri and inside
# lince-interface, under the measuring lock (07-workstreams.md §4), at the display's 60 Hz.
#
# Workloads (VARIANTS, default all, each run RUNS times, interleaved):
#   firefox-native, firefox-native-fs   Firefox under Niri, playing a local 1080p60 video,
#                                       windowed and fullscreen
#   firefox-lince, firefox-lince-fs     the same inside lince-interface (its Compositor, the canvas)
#   vkcube-native, vkcube-lince         a Vulkan client (the game stand-in), 1,800 frames
#   mpv-native, mpv-lince               mpv playing the same video for PLAY_SECONDS, its own frame
#                                       statistics 3 s in and 1 s before the end, while it still plays
#                                       (scripts/mpv-stats.lua)
#   several-lince                       Firefox, vkcube and a terminal emulator in lince-interface while
#                                       the canvas pans (H3's script)
#
# Firefox runs with a fresh profile in a temporary directory (--profile, --no-remote,
# --new-instance), never the owner's; the page and the video come from 127.0.0.1
# (scripts/quality-server.py) and the profile turns off every network service. The page reports
# getVideoPlaybackQuality() once a second (dropped and total frames). The video is generated
# locally with ffmpeg (target/next-runs/media/video.mp4, made once).
#
# Each run records: the page's reports (Firefox), the program's processes' CPU time, the ambient
# conditions during playback (GPU busy share and its busiest clients), and for lince-interface its own
# record (frames, the Compositor's per-program statistics, CPU by thread).
#
# usage: [VARIANTS="..."] [RUNS=3] [PLAY_SECONDS=30] programs.sh <path to lince-interface> <output dir>
# (Not SECONDS: that is bash's own count of seconds since the shell started, so it is always set
# and a run read it as its length; round 5 found runs of 8 s that way.)
set -u
bin=$1; out=$2
root=$(cd "$(dirname "$0")/../../.." && pwd)
scripts=$(cd "$(dirname "$0")" && pwd)
media=$root/target/next-runs/media
secs=${PLAY_SECONDS:-30}
mkdir -p "$out" "$media"
export WAYLAND_DISPLAY=${WAYLAND_DISPLAY_FOR_STAGE:-wayland-1}
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR_FOR_STAGE:-/run/user/1000}
niri_sock=$(ls "$XDG_RUNTIME_DIR"/niri."$WAYLAND_DISPLAY".*.sock 2>/dev/null | head -1)

# The video, once: 1920 × 1080 at 60 frames a second, 120 s, H.264 (made before the lock: it is a
# build step, run at the guards' priority).
if [ ! -s "$media/video.mp4" ]; then
  "$root/.agents/reports/interface-architecture/tools/run-guarded.sh" program \
    nix shell nixpkgs#ffmpeg -c ffmpeg -loglevel error -f lavfi -i testsrc2=size=1920x1080:rate=60 -t 120 \
    -c:v libx264 -preset veryfast -pix_fmt yuv420p -g 120 "$media/video.mp4" || { echo "no video"; exit 2; }
fi
vkcube=$(nix build --no-link --print-out-paths nixpkgs#vulkan-tools 2>/dev/null)/bin/vkcube
[ -x "$vkcube" ] || echo "vkcube unavailable: its variants are skipped"
mpv=$(nix build --no-link --print-out-paths nixpkgs#mpv 2>/dev/null)/bin/mpv
[ -x "$mpv" ] || echo "mpv unavailable: its variants are skipped"
# mpv as the Compositor's harness runs it: no configuration, no audio; its own statistics printed
# as an MPVSTATS-START line 3 s in and an MPVSTATS line 1 s before --length ends playback (at the
# end only display-fps is left: round 5 lost every count that way).
mpv_cmd="$mpv --no-config --audio=no --vo=gpu-next --hwdec=auto-safe --length=$secs --scripts=$scripts/mpv-stats.lua --script-opts=mpvstats-at=$((secs - 1)),mpvstats-from=3 --msg-level=all=warn $media/video.mp4"

"$root/.agents/reports/interface-architecture/tools/take-lock.sh" program "programs native and in lince-interface: ${VARIANTS:-all} (pid $$)"
trap '"$root/.agents/reports/interface-architecture/tools/release-lock.sh" program; kill $(jobs -p) 2>/dev/null' EXIT
if ! "$root/.agents/reports/interface-architecture/tools/wait-quiet.sh" program 10; then
  echo "the machine did not go quiet in 10 minutes: measuring anyway"
  { date -Iseconds; ps -eo pid,ni,pcpu,etime,args --sort=-pcpu | head -25; } > "$out/not-quiet.txt"
fi

port=$((20000 + RANDOM % 20000))
python3 -I "$scripts/quality-server.py" "$media" "$port" "$out/quality.jsonl" & server=$!
sleep 0.5
url="http://127.0.0.1:$port/video.html"

# A fresh Firefox profile: no first-run pages, no network services, autoplay and script
# fullscreen allowed.
profile() {
  local p; p=$(mktemp -d "$out/ff-profile.XXXXXX")
  cat > "$p/user.js" <<'EOF'
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.aboutwelcome.enabled", false);
user_pref("startup.homepage_welcome_url", "");
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("datareporting.healthreport.uploadEnabled", false);
user_pref("toolkit.telemetry.enabled", false);
user_pref("app.update.enabled", false);
user_pref("app.normandy.enabled", false);
user_pref("browser.safebrowsing.malware.enabled", false);
user_pref("browser.safebrowsing.phishing.enabled", false);
user_pref("browser.safebrowsing.downloads.enabled", false);
user_pref("extensions.update.enabled", false);
user_pref("network.captive-portal-service.enabled", false);
user_pref("network.connectivity-service.enabled", false);
user_pref("network.prefetch-next", false);
user_pref("network.dns.disablePrefetch", true);
user_pref("services.settings.server", "http://127.0.0.1:1/");
user_pref("browser.newtabpage.enabled", false);
user_pref("media.autoplay.default", 0);
user_pref("full-screen-api.allow-trusted-requests-only", false);
user_pref("full-screen-api.warning.timeout", 0);
user_pref("full-screen-api.transition-duration.enter", "0 0");
user_pref("full-screen-api.transition-duration.leave", "0 0");
EOF
  echo "$p"
}

# CPU time (user + system, clock ticks) of the oldest process whose command line names $1 and of
# all its descendants: a program's whole process tree (Firefox's content and GPU processes too).
# lince-interface, the scripts and the scope that launch it name the program in their own command lines
# (`--program …`): they are never the root, so a program inside lince-interface is counted from the
# `sh -c` lince-interface starts it with, without lince-interface's own time (round 5 counted both).
cpu_of() {
  python3 -I - "$1" <<'PY'
import os, sys
needle = sys.argv[1]
procs = {}
for d in os.listdir("/proc"):
    if not d.isdigit():
        continue
    try:
        stat = open(f"/proc/{d}/stat").read()
        argv = open(f"/proc/{d}/cmdline", "rb").read().split(b"\0")
    except OSError:
        continue
    cmd = b" ".join(argv).decode(errors="replace")
    exe = os.path.basename(argv[0].decode(errors="replace")) if argv and argv[0] else ""
    f = stat[stat.rindex(")") + 2:].split()
    procs[int(d)] = (int(f[1]), int(f[11]) + int(f[12]), int(f[19]), cmd, exe)
launcher = lambda v: v[4].startswith("lince-interface") or v[4] in ("bash", "systemd-run", "python3", "timeout")
roots = sorted((v[2], p) for p, v in procs.items() if needle in v[3] and not launcher(v) and p != os.getpid())
if not roots:
    print(0); sys.exit()
root = roots[0][1]
def under(p):
    while p > 1:
        if p == root:
            return True
        p = procs.get(p, (0,))[0]
    return False
print(sum(v[1] for p, v in procs.items() if under(p)))
PY
}

# Niri's own CPU time (clock ticks) and wakeups (voluntary context switches of all its threads),
# read passively from /proc: natively Niri is the program's compositor; inside, it composites
# lince-interface's window, so the compositors' cost is Niri's plus lince-interface's. Nothing is sent to
# the owner's compositor.
niri_pid=$(pgrep -x niri | head -1)
niri_now() {
  [ -n "$niri_pid" ] || { echo "0 0"; return; }
  local t w
  t=$(awk '{ print $14 + $15 }' "/proc/$niri_pid/stat" 2>/dev/null)
  w=$(cat /proc/"$niri_pid"/task/*/status 2>/dev/null | awk '/^voluntary_ctxt_switches/ { s += $2 } END { print s + 0 }')
  echo "${t:-0} ${w:-0}"
}
# The mark's fields for Niri between two `niri_now` readings.
niri_mark() { # "t0 w0" "t1 w1"
  local a=($1) b=($2)
  echo "\"niri_ticks\": $((b[0] - a[0])), \"niri_wakeups\": $((b[1] - a[1]))"
}

# In the background: `t0` seconds from now the program's CPU time (cpu_of `needle`), 2 s later the
# ambient conditions (the GPU's busy share and its busiest clients), and at `t0 + span` the CPU time
# again: one mark of the run's CPU over `span` seconds in quality.jsonl.
sample_during() { # name needle t0 span
  local name=$1 needle=$2 t0=$3 span=$4
  ( sleep "$t0"; c0=$(cpu_of "$needle"); n0=$(niri_now); sleep 2
    python3 "$root/crates/stage/scripts/ambient.py" > "$out/$name.ambient-during.json" 2>/dev/null
    sleep $((span - 2)); c1=$(cpu_of "$needle"); n1=$(niri_now)
    echo "{\"run\": \"$name\", \"cpu_ticks\": $((c1 - c0)), \"seconds\": $span, $(niri_mark "$n0" "$n1")}" >> "$out/quality.jsonl" ) &
}

# lince-interface through window.sh (the GPU hang watcher armed): a run stopped at a GPU hang (99)
# stops the batch at once, with a GPU-HANG marker beside the records; `main` is told.
lince_window() {
  "$scripts/window.sh" "$@"
  local status=$?
  if [ "$status" = 99 ]; then
    echo "GPU HANG during $2: the batch stops ($(date +%T))" | tee -a "$out/GPU-HANG"
    exit 99
  fi
  return "$status"
}

focus_title() {
  [ -n "$niri_sock" ] || return
  local id
  id=$(NIRI_SOCKET=$niri_sock niri msg --json windows 2>/dev/null | python3 -c '
import json, sys
t = sys.argv[1]
print(next((str(w["id"]) for w in json.load(sys.stdin) if t in (w.get("title") or "") or t in (w.get("app_id") or "")), ""))' "$1")
  [ -n "$id" ] && NIRI_SOCKET=$niri_sock niri msg action focus-window --id "$id" >/dev/null 2>&1
}

native_firefox() { # name fullscreen
  local name=$1 fs=$2 p; p=$(profile)
  python3 "$root/crates/stage/scripts/ambient.py" > "$out/$name.ambient-before.json" 2>/dev/null
  echo "{\"run\": \"$name\", \"start\": $(date +%s.%N)}" >> "$out/quality.jsonl"
  # Fullscreen through --kiosk: the page's requestFullscreen needs a user gesture Firefox trusts.
  local kiosk=""; [ "$fs" = 1 ] && kiosk=--kiosk
  env -u LD_LIBRARY_PATH -u DISPLAY MOZ_ENABLE_WAYLAND=1 firefox --profile "$p" --no-remote --new-instance $kiosk "$url?fullscreen=$fs&run=$name" > "$out/$name.firefox.log" 2>&1 &
  local ff=$!
  sleep 6; focus_title "Lince video workload"
  local c0 n0; c0=$(cpu_of "$p"); n0=$(niri_now)
  sleep 2; python3 "$root/crates/stage/scripts/ambient.py" > "$out/$name.ambient-during.json" 2>/dev/null
  sleep $((secs - 2))
  local c1 n1; c1=$(cpu_of "$p"); n1=$(niri_now)
  echo "{\"run\": \"$name\", \"end\": $(date +%s.%N), \"cpu_ticks\": $((c1 - c0)), \"seconds\": $secs, $(niri_mark "$n0" "$n1")}" >> "$out/quality.jsonl"
  kill "$ff" 2>/dev/null; sleep 1; pkill -f -- "$p" 2>/dev/null; wait "$ff" 2>/dev/null
  rm -rf "$p"
}

lince_firefox() { # name fullscreen
  local name=$1 fs=$2 p; p=$(profile)
  echo "{\"run\": \"$name\", \"start\": $(date +%s.%N)}" >> "$out/quality.jsonl"
  ( sleep 10; c0=$(cpu_of "$p"); n0=$(niri_now); sleep 2; python3 "$root/crates/stage/scripts/ambient.py" > "$out/$name.ambient-during.json" 2>/dev/null; sleep $((secs - 2)); c1=$(cpu_of "$p"); n1=$(niri_now);
    echo "{\"run\": \"$name\", \"cpu_ticks\": $((c1 - c0)), \"seconds\": $secs, $(niri_mark "$n0" "$n1")}" >> "$out/quality.jsonl" ) &
  local sampler=$!
  lince_window "$bin" "$out/$name.json" -- --no-script --compositor --seconds $((secs + 12)) \
    --program "MOZ_ENABLE_WAYLAND=1 firefox --profile $p --no-remote --new-instance $( [ "$fs" = 1 ] && echo --kiosk ) '$url?fullscreen=$fs&run=$name'"
  # Only the sampler: a bare `wait` would also wait for the quality server, which never exits.
  wait "$sampler"
  echo "{\"run\": \"$name\", \"end\": $(date +%s.%N)}" >> "$out/quality.jsonl"
  pkill -f -- "$p" 2>/dev/null; rm -rf "$p"
}

native_vkcube() {
  local name=$1
  local t0; t0=$(date +%s.%N)
  env -u LD_LIBRARY_PATH "$vkcube" --wsi wayland --c 1800 > "$out/$name.log" 2>&1 & local pid=$!
  sample_during "$name" "$vkcube --wsi wayland --c 1800" 6 18; local sampler=$!
  sleep 1; focus_title vkcube
  wait "$pid"; wait "$sampler"
  echo "{\"run\": \"$name\", \"frames\": 1800, \"seconds\": $(python3 -c "import sys; print(round($(date +%s.%N) - $t0, 3))")}" > "$out/$name.json"
}

lince_vkcube() {
  local name=$1
  sample_during "$name" "$vkcube --wsi wayland --c 1800" 8 18; local sampler=$!
  lince_window "$bin" "$out/$name.json" -- --no-script --compositor --seconds 40 --program "$vkcube --wsi wayland --c 1800"
  wait "$sampler"
}

native_mpv() {
  local name=$1
  env -u LD_LIBRARY_PATH $mpv_cmd > "$out/$name.mpv.log" 2>&1 & local pid=$!
  sample_during "$name" "$media/video.mp4" 6 18; local sampler=$!
  sleep 1; focus_title mpv
  wait "$pid"; wait "$sampler"
  grep '^MPVSTATS ' "$out/$name.mpv.log" | sed 's/^MPVSTATS //' | head -1 > "$out/$name.mpvstats.json"
  grep '^MPVSTATS-START ' "$out/$name.mpv.log" | sed 's/^MPVSTATS-START //' | head -1 > "$out/$name.mpvstats-start.json"
}

lince_mpv() {
  local name=$1
  sample_during "$name" "$media/video.mp4" 8 18; local sampler=$!
  lince_window "$bin" "$out/$name.json" -- --no-script --compositor --seconds $((secs + 6)) --program "$mpv_cmd"
  wait "$sampler"
  grep -h '^MPVSTATS ' "$out/$name.json.stdout" "$out/$name.json.err" 2>/dev/null | sed 's/^MPVSTATS //' | head -1 > "$out/$name.mpvstats.json"
  grep -h '^MPVSTATS-START ' "$out/$name.json.stdout" "$out/$name.json.err" 2>/dev/null | sed 's/^MPVSTATS-START //' | head -1 > "$out/$name.mpvstats-start.json"
}

several_lince() {
  local name=$1 p; p=$(profile)
  # The three windows side by side from the camera's centre (900 × 600 each, 40 apart), framed
  # at zoom 0.5; the canvas swept for 20 s once they play.
  lince_window "$bin" "$out/$name.json" -- --no-script --compositor --zoom 0.5 --centre 940,0 --pan-seconds 20 --seconds 2 \
    --program "MOZ_ENABLE_WAYLAND=1 firefox --profile $p --no-remote --new-instance '$url?run=$name'" \
    --program "$vkcube --wsi wayland" --program "ghostty -e sh -c 'while :; do seq 1 2000; sleep 0.1; done'"
  pkill -f -- "$p" 2>/dev/null; rm -rf "$p"
}

for rep in $(seq 1 "${RUNS:-3}"); do
  for v in ${VARIANTS:-firefox-native firefox-lince firefox-native-fs firefox-lince-fs vkcube-native vkcube-lince several-lince}; do
    name=$v-$rep
    case "$v" in
      firefox-native) native_firefox "$name" 0 ;;
      firefox-native-fs) native_firefox "$name" 1 ;;
      firefox-lince) lince_firefox "$name" 0 ;;
      firefox-lince-fs) lince_firefox "$name" 1 ;;
      vkcube-native) [ -x "$vkcube" ] && native_vkcube "$name" ;;
      vkcube-lince) [ -x "$vkcube" ] && lince_vkcube "$name" ;;
      mpv-native) [ -x "$mpv" ] && native_mpv "$name" ;;
      mpv-lince) [ -x "$mpv" ] && lince_mpv "$name" ;;
      several-lince) [ -x "$vkcube" ] && several_lince "$name" ;;
    esac
    echo "$name done ($(date +%T))"
    sleep 3
  done
done
kill "$server" 2>/dev/null
