#!/usr/bin/env python3
"""The programs' harness (HANDOFF §7): the same program directly under Niri and inside lince-interface
nested in Niri, with the canvas idle and panning; the program's frame pacing (presentation feedback
or its commit intervals), its dropped frames, commit-to-presented latency where the program
reports it, and the compositor's CPU per program frame.

Run inside the development shell, holding the measuring lock (07 §4), launched directly:

  crates/compositor/scripts/programs-harness.py --interface <lince-interface> --probe <pacing-probe> \
      --out <dir> [--runs 3] [--seconds 8] [--clients probe,vkcube,mpv] [--modes niri,idle,pan]

Test programs come from nix (`vulkan-tools`, `mpv`) and a local generated video; never the
owner's programs or data. lince-interface runs on a fresh data directory of its own.
"""
import argparse
import glob
import json
import os
import re
import shlex
import shutil
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
TICK_MS = 1000.0 / os.sysconf("SC_CLK_TCK")


def cpu_ms(pid):
    """utime + stime of every thread of a process, ms; and by thread name."""
    total, names = 0.0, {}
    for stat in glob.glob(f"/proc/{pid}/task/*/stat"):
        try:
            text = open(stat).read()
        except OSError:
            continue
        head, _, tail = text.rpartition(")")
        f = tail.split()
        ms = (int(f[11]) + int(f[12])) * TICK_MS
        name = head.split("(", 1)[1]
        total += ms
        names[name] = names.get(name, 0.0) + ms
    return total, names


def niri_pid():
    out = subprocess.run(["pgrep", "-x", "niri"], capture_output=True, text=True).stdout.split()
    return int(out[0]) if out else None


def niri_socket():
    rt = os.environ.get("XDG_RUNTIME_DIR", "/run/user/1000")
    socks = sorted(glob.glob(f"{rt}/niri.wayland-1.*.sock"))
    return socks[0] if socks else None


def focus(match, timeout=15.0):
    """Asks Niri to focus the first window whose title or app id contains `match`."""
    sock = niri_socket()
    if not sock:
        return False
    env = dict(os.environ, NIRI_SOCKET=sock)
    end = time.time() + timeout
    while time.time() < end:
        try:
            wins = json.loads(subprocess.run(["niri", "msg", "--json", "windows"], env=env, capture_output=True, text=True).stdout or "[]")
        except json.JSONDecodeError:
            wins = []
        ids = [w["id"] for w in wins if match in (w.get("title") or "") or match in (w.get("app_id") or "")]
        if ids:
            for i in ids:
                subprocess.run(["niri", "msg", "action", "focus-window", "--id", str(i)], env=env, capture_output=True)
            return True
        time.sleep(0.1)
    return False


def pct(v, p):
    if not v:
        return None
    v = sorted(v)
    return v[round((len(v) - 1) * p)]


def commit_intervals(debug_file):
    """Intervals between the main surface's commits, ms, from a WAYLAND_DEBUG=client log.
    libwayland stamps lines `[HH:MM:SS.uuuuuu]` (newer) or `[ mmmmmmm.uuu]` (older)."""
    per = {}
    pat = re.compile(r"^\[\s*(?:(\d+):(\d+):(\d+)\.(\d+)|(\d+)\.(\d+))\].*-> wl_surface[@#](\d+)\.commit\(\)")
    try:
        lines = open(debug_file, errors="replace").read().splitlines()
    except OSError:
        return []
    for line in lines:
        m = pat.match(line)
        if not m:
            continue
        if m.group(1) is not None:
            frac = m.group(4)
            t = (int(m.group(1)) * 3600 + int(m.group(2)) * 60 + int(m.group(3)) + int(frac) / 10 ** len(frac)) * 1000.0
            wrap = 86400 * 1000.0
        else:
            t = int(m.group(5)) + int(m.group(6)) / 1000.0
            wrap = 2**32 / 1000.0
        per.setdefault(m.group(7), []).append((t, wrap))
    if not per:
        return []
    times = max(per.values(), key=len)
    out = []
    for (a, wrap), (b, _) in zip(times, times[1:]):
        d = b - a
        if d < 0:  # the clock wrapped
            d += wrap
        out.append(d)
    # Commits less than 2 ms apart are one frame (Mesa's WSI commits twice per present with
    # fifo-v1): merge them, so the intervals are between frames.
    merged, acc = [], 0.0
    for d in out:
        acc += d
        if d >= 2.0:
            merged.append(acc)
            acc = 0.0
    return merged


def summarize_intervals(iv, period=16.667):
    # The first second is start-up (first configure, swapchain): left out.
    acc, keep = 0.0, []
    for d in iv:
        acc += d
        if acc > 1000.0:
            keep.append(d)
    return {
        "n": len(keep),
        "p50": pct(keep, 0.5), "p95": pct(keep, 0.95), "p99": pct(keep, 0.99), "max": max(keep) if keep else None,
        "late": sum(1 for d in keep if d > 1.5 * period),
        "missed_periods": sum(max(0, round(d / period) - 1) for d in keep),
        "fps": (len(keep) / (sum(keep) / 1000.0)) if keep else None,
    }


def client_command(kind, args, tag, outdir):
    """The shell command that starts a test program, its output in files named by `tag`."""
    err = os.path.join(outdir, f"{tag}.client.err")
    out = os.path.join(outdir, f"{tag}.client.out")
    s = args.seconds
    if kind == "probe":
        frames = os.path.join(outdir, f"{tag}.frames.csv")
        cmd = f"exec {shlex.quote(args.probe)} --seconds {s} --size 900x600 --label {tag} --frames {shlex.quote(frames)}"
    elif kind == "vkcube":
        cmd = f"WAYLAND_DEBUG=client exec vkcube --wsi wayland --width 900 --height 600 --c {int(s * 60)}"
    elif kind == "mpv":
        cmd = (f"WAYLAND_DEBUG=client exec mpv --no-config --audio=no --vo=gpu-next --hwdec=auto-safe "
               f"--video-sync=display-resample --length={s} --geometry=900x600 --force-window=yes "
               f"--scripts={shlex.quote(os.path.join(HERE, 'mpv-stats.lua'))} --msg-level=all=warn {shlex.quote(args.video)}")
    else:
        raise ValueError(kind)
    return f"{cmd} >{shlex.quote(out)} 2>{shlex.quote(err)}", out, err


def window_match(kind, tag):
    return {"probe": f"pacing-probe {tag}", "vkcube": "vkcube", "mpv": "mpv"}[kind]


def read_results(kind, out, err):
    r = {}
    if kind == "probe":
        for line in open(out, errors="replace"):
            if line.startswith("{\"label\""):
                r["probe"] = json.loads(line)
    else:
        r["commits"] = summarize_intervals(commit_intervals(err))
        if kind == "mpv":
            for line in open(out, errors="replace"):
                if line.startswith("MPVSTATS "):
                    try:
                        r["mpv"] = json.loads(line[9:])
                    except json.JSONDecodeError:
                        r["mpv_raw"] = line.strip()
    return r


def frames_of(kind, r):
    if kind == "probe":
        return (r.get("probe") or {}).get("presented") or 0
    c = r.get("commits") or {}
    return (c.get("n") or 0)


def run_direct(kind, args, tag):
    cmd, out, err = client_command(kind, args, tag, args.out)
    npid = niri_pid()
    env = {k: v for k, v in os.environ.items() if k != "LD_LIBRARY_PATH"}
    env["WAYLAND_DISPLAY"] = os.environ.get("WAYLAND_DISPLAY_FOR_STAGE", "wayland-1")
    # Niri's own rate first, then with the program.
    n0, _ = cpu_ms(npid)
    time.sleep(2.0)
    n1, _ = cpu_ms(npid)
    idle_rate = (n1 - n0) / 2.0
    p = subprocess.Popen(["sh", "-c", cmd], env=env)
    focus(window_match(kind, tag))
    t0, c0 = time.time(), cpu_ms(npid)[0]
    p.wait(timeout=args.seconds + 30)
    t1, c1 = time.time(), cpu_ms(npid)[0]
    r = read_results(kind, out, err)
    frames = frames_of(kind, r)
    dur = t1 - t0
    r["compositor"] = {"name": "niri", "cpu_ms": c1 - c0, "seconds": dur, "idle_ms_per_s": idle_rate,
                       "frames": frames,
                       "ms_per_frame": ((c1 - c0) - idle_rate * dur) / frames if frames else None}
    return r


def children(pid):
    out = subprocess.run(["pgrep", "-P", str(pid)], capture_output=True, text=True).stdout.split()
    return [int(x) for x in out]


def run_nested(kind, args, tag, pan):
    cmd, out, err = (client_command(kind, args, tag, args.out) if kind else (None, None, None))
    rec = os.path.join(args.out, f"{tag}.interface.json")
    nxt = [args.interface, "--data", args.data, "window", "--compositor", "--no-access", "--size", "1600x900",
           "--seconds", str(args.seconds + 4), "--record", rec]
    if not pan:
        nxt.append("--no-script")
    if cmd:
        nxt += ["--program", cmd]
    if args.scope:
        # The high-weight scope `main` asks for measured runs (systemd-run --scope execs the
        # command, so the pid sampled is lince-interface's).
        nxt = ["systemd-run", "--user", "--scope", "--quiet", "-p", "CPUWeight=1000", "-p", "MemorySwapMax=0",
               "-p", "MemoryLow=1G", "--"] + nxt
    env = dict(os.environ)
    env["WAYLAND_DISPLAY"] = os.environ.get("WAYLAND_DISPLAY_FOR_STAGE", "wayland-1")
    samples = []  # (time, total ms, stage thread ms, client alive)
    with open(os.path.join(args.out, f"{tag}.interface.err"), "w") as e, open(os.path.join(args.out, f"{tag}.interface.out"), "w") as o:
        t_start = time.time()
        p = subprocess.Popen(nxt, env=env, stdout=o, stderr=e)
        focused = False
        while p.poll() is None:
            total, names = cpu_ms(p.pid)
            if total:
                samples.append((time.time(), total, names.get("stage", 0.0), bool(children(p.pid))))
            if not focused and time.time() - (samples[0][0] if samples else time.time()) > 0.3:
                focused = focus("Lince Stage", timeout=5.0)
            time.sleep(0.2)
    r = read_results(kind, out, err) if kind else {}
    record = {}
    try:
        record = json.load(open(rec))
        r["interface"] = record.get("programs")
    except (OSError, json.JSONDecodeError):
        r["interface"] = None
    # lince-interface's start-up settles the scene (Dynamics lays out its cards for a few seconds): CPU
    # is counted only after its rest watch's last change to rest (`rest.changes`, ms after the
    # start), with half a second's margin (the Program, 26 November).
    changes = (record.get("rest") or {}).get("changes") or []
    rest_s = max((t for t, awake in changes if not awake), default=0.0) / 1e3
    r["rest_s"] = rest_s
    after_rest = t_start + rest_s + 0.5
    # CPU while the program ran (from its first to its last sample alive); without a program, the
    # middle of the run (from rest to 1 s before the end).
    if kind:
        alive = [x for x in samples if x[3] and x[0] >= after_rest]
    else:
        alive = [x for x in samples if max(samples[0][0] + 2.0, after_rest) <= x[0] <= samples[-1][0] - 1.0]
    if len(alive) >= 2:
        dt = alive[-1][0] - alive[0][0]
        r["compositor"] = {"name": "lince-interface", "seconds": dt, "cpu_ms": alive[-1][1] - alive[0][1], "stage_ms": alive[-1][2] - alive[0][2],
                           "cpu_ms_per_s": (alive[-1][1] - alive[0][1]) / dt, "stage_ms_per_s": (alive[-1][2] - alive[0][2]) / dt,
                           "frames": frames_of(kind, r) if kind else 0}
    else:
        r["compositor"] = {"name": "lince-interface", "error": "too few samples", "samples": len(samples)}
    return r


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--interface", required=True)
    ap.add_argument("--probe", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--data", default="/tmp/lince-compositor-harness/interface-data")
    ap.add_argument("--video", default="/tmp/lince-compositor-harness/testsrc-1080p60.mp4")
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--seconds", type=int, default=8)
    ap.add_argument("--clients", default="probe,vkcube,mpv")
    ap.add_argument("--modes", default="niri,idle,pan")
    ap.add_argument("--scope", action="store_true", help="run lince-interface in a high-weight systemd scope")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    results = []
    for run in range(1, args.runs + 1):
        # lince-interface alone, idle and panning: the baseline its CPU per program frame is taken from.
        for mode in [m for m in args.modes.split(",") if m != "niri"]:
            tag = f"none-{mode}-{run}"
            r = run_nested(None, args, tag, pan=(mode == "pan"))
            r.update({"client": None, "mode": mode, "run": run})
            results.append(r)
            print(json.dumps(r), flush=True)
        for kind in args.clients.split(","):
            for mode in args.modes.split(","):
                tag = f"{kind}-{mode}-{run}"
                t = time.time()
                if mode == "niri":
                    r = run_direct(kind, args, tag)
                else:
                    r = run_nested(kind, args, tag, pan=(mode == "pan"))
                r.update({"client": kind, "mode": mode, "run": run, "wall_s": time.time() - t})
                results.append(r)
                print(json.dumps(r), flush=True)
    json.dump(results, open(os.path.join(args.out, "results.json"), "w"), indent=1)


if __name__ == "__main__":
    main()
