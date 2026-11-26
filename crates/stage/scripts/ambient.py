#!/usr/bin/env python3
"""Records the ambient conditions of the machine over a two-second sample, as one JSON object.

Measurements of the proof are taken on a desktop that is in use. Each batch stores this at its
start and at its end, so that a reader can tell what else the CPU and the GPU were doing:
load average, the busiest processes, the GPU's busy share (from its RC6 residency) and the
busiest GPU clients, CPU and GPU clock, package temperature.
"""
import glob
import json
import os
import time


def read(path, default=""):
    try:
        with open(path) as f:
            return f.read().strip()
    except OSError:
        return default


def cpu_ticks():
    """utime + stime of every process, by pid, with its command name."""
    out = {}
    for stat in glob.glob("/proc/[0-9]*/stat"):
        text = read(stat)
        if not text:
            continue
        # The command name is in parentheses and may contain spaces.
        head, _, tail = text.rpartition(")")
        fields = tail.split()
        try:
            out[int(head.split(" ", 1)[0])] = (head.split("(", 1)[1], int(fields[11]) + int(fields[12]))
        except (IndexError, ValueError):
            pass
    return out


def gpu_clients():
    """Render-engine busy time of every DRM client this user may read, by client id."""
    out = {}
    uid = os.getuid()
    for proc in glob.glob("/proc/[0-9]*"):
        try:
            if os.stat(proc).st_uid != uid:
                continue
            fds = os.listdir(proc + "/fdinfo")
        except OSError:
            continue
        name = read(proc + "/comm")
        for fd in fds:
            text = read(f"{proc}/fdinfo/{fd}")
            if "drm-client-id" not in text:
                continue
            client, busy = None, 0
            for line in text.splitlines():
                if line.startswith("drm-client-id:"):
                    client = line.split()[1]
                elif line.startswith("drm-engine-render:"):
                    busy = int(line.split()[1])
            if client is not None:
                out[client] = (name, busy)
    return out


def first(pattern):
    paths = sorted(glob.glob(pattern))
    return paths[0] if paths else ""


def main():
    card = first("/sys/class/drm/card[0-9]")
    rc6_path = f"{card}/gt/gt0/rc6_residency_ms"
    hz = os.sysconf("SC_CLK_TCK")
    t0, cpu0, gpu0, rc6_0 = time.monotonic(), cpu_ticks(), gpu_clients(), read(rc6_path, "0")
    time.sleep(2.0)
    t1, cpu1, gpu1, rc6_1 = time.monotonic(), cpu_ticks(), gpu_clients(), read(rc6_path, "0")
    dt = t1 - t0

    busiest = sorted(((ticks - cpu0.get(pid, (name, ticks))[1]) / hz / dt * 100.0, name) for pid, (name, ticks) in cpu1.items())
    cpu_top = [{"process": name, "percent_of_a_core": round(share, 1)} for share, name in reversed(busiest[-6:]) if share >= 1.0]
    clients = sorted(((busy - gpu0.get(cid, (name, busy))[1]) / 1e9 / dt * 100.0, name) for cid, (name, busy) in gpu1.items())
    gpu_top = [{"process": name, "render_engine_percent": round(share, 1)} for share, name in reversed(clients[-5:]) if share >= 0.5]

    freqs = [int(read(p, "0")) for p in glob.glob("/sys/devices/system/cpu/cpu[0-9]*/cpufreq/scaling_cur_freq")]
    zone = next((os.path.dirname(p) for p in glob.glob("/sys/class/thermal/thermal_zone*/type") if read(p) == "x86_pkg_temp"), "")
    try:
        rc6_share = (int(rc6_1) - int(rc6_0)) / (dt * 1000.0)
    except ValueError:
        rc6_share = None
    print(json.dumps({
        "time": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "loadavg": read("/proc/loadavg"),
        "cpu_busiest": cpu_top,
        "cpu_total_percent_of_a_core": round(sum(share for share, _ in busiest if share > 0), 1),
        "cpu_mhz": {"mean": round(sum(freqs) / max(len(freqs), 1) / 1000), "max": round(max(freqs, default=0) / 1000)},
        "cpu_governor": read("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"),
        "gpu_busy_share": None if rc6_share is None else round(max(0.0, 1.0 - rc6_share), 3),
        "gpu_clients_busiest": gpu_top,
        "gpu_mhz": {"actual": int(read(f"{card}/gt_act_freq_mhz", "0")), "requested": int(read(f"{card}/gt_cur_freq_mhz", "0")), "min": int(read(f"{card}/gt_min_freq_mhz", "0")), "max": int(read(f"{card}/gt_max_freq_mhz", "0"))},
        # Which limits hold the GPU's clock down now (i915: power limits PL1, PL2, PL4, thermal,
        # PROCHOT, ...): 1 where one does. Under a full CPU load the shared package budget throttles
        # the integrated GPU (render's DR-53).
        "gpu_throttle": {os.path.basename(p)[len("throttle_reason_"):]: int(read(p, "0") or 0) for p in sorted(glob.glob(f"{card}/gt/gt0/throttle_reason_*"))},
        "package_temp_c": round(int(read(zone + "/temp", "0")) / 1000.0, 1) if zone else None,
    }))


if __name__ == "__main__":
    main()
