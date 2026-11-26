#!/usr/bin/env python3
"""A process's memory by owner, read from outside (render's memory audit, DR-66).

    memory.py <pid> [--out FILE.json]

Prints and optionally writes:
  - resident memory by mapping group (/proc/<pid>/smaps): the program's binary, the Vulkan driver,
    LLVM, the rest of Mesa, other shared libraries, fonts, the heap, anonymous mappings, thread
    stacks, GPU mappings (/dev/dri), memfd and shared memory; each with Rss, Pss, private dirty
    and anonymous KiB;
  - the totals of /proc/<pid>/status (VmRSS, RssAnon, RssFile, RssShmem, VmHWM);
  - every DRM client of the process (/proc/<pid>/fdinfo): driver, total, resident and shared
    memory per region, render-engine time.

The Stage's own GPU allocations by owner come from inside the process (the ledger, `gpu::ledger`,
in the proof's `resources.memory.gpu_ledger` and in `LINCE_STAGE_MEMORY_REPORT`); what the kernel
accounts to the device beyond them is the driver's own.
"""
import json
import os
import re
import sys


def group_of(path, exe):
    if not path:
        return "anonymous"
    if path == "[heap]":
        return "heap"
    if path.startswith("[stack"):
        return "stacks"
    if path in ("[vdso]", "[vvar]", "[vsyscall]", "[vvar_vclock]", "[uprobes]"):
        return "kernel"
    if path.startswith("[anon:"):
        return "anonymous"
    if path.startswith("/dev/dri"):
        return "gpu mappings"
    if path.startswith("/memfd:") or path.startswith("/dev/shm") or "SYSV" in path:
        return "memfd and shm"
    if exe and path == exe:
        return "binary"
    base = os.path.basename(path)
    if base.startswith("libvulkan_") or base.startswith("libVkLayer"):
        return "vulkan driver and layers"
    if base.startswith("libLLVM") or base.startswith("libclang"):
        return "llvm"
    if re.match(r"lib(gallium|drm|glapi|EGL|GL|gbm|xcb|X11|vulkan\.so|wayland|xkbcommon|expat|z\.so|zstd|elf|sensors)", base):
        return "mesa, loader, wayland and their libraries"
    if re.match(r"(libc\.so|libm\.so|libstdc\+\+|libgcc_s|ld-linux|libpthread|libdl|librt)", base):
        return "libc and runtime"
    if base.endswith((".ttf", ".otf", ".ttc", ".woff", ".woff2")):
        return "fonts"
    if ".so" in base:
        return "other shared libraries"
    if path.endswith(" (deleted)"):
        return "deleted files"
    return "other files"


def smaps(pid):
    exe = None
    try:
        exe = os.readlink(f"/proc/{pid}/exe")
    except OSError:
        pass
    groups = {}
    biggest = {}
    cur = None
    with open(f"/proc/{pid}/smaps") as f:
        for line in f:
            head = line.split()
            if re.match(r"^[0-9a-f]+-[0-9a-f]+ ", line):
                path = " ".join(head[5:]) if len(head) > 5 else ""
                cur = group_of(path, exe)
                g = groups.setdefault(cur, {"rss_kib": 0, "pss_kib": 0, "private_dirty_kib": 0, "anonymous_kib": 0, "mappings": 0})
                g["mappings"] += 1
                cur_path = path or "(anonymous)"
                continue
            key = head[0].rstrip(":") if head else ""
            if cur is None or len(head) < 2:
                continue
            g = groups[cur]
            if key == "Rss":
                g["rss_kib"] += int(head[1])
                biggest[cur_path] = biggest.get(cur_path, 0) + int(head[1])
            elif key == "Pss":
                g["pss_kib"] += int(head[1])
            elif key == "Private_Dirty":
                g["private_dirty_kib"] += int(head[1])
            elif key == "Anonymous":
                g["anonymous_kib"] += int(head[1])
    top = sorted(biggest.items(), key=lambda kv: -kv[1])[:15]
    return groups, [{"path": p, "rss_kib": k} for p, k in top]


def status(pid):
    out = {}
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            k, _, v = line.partition(":")
            if k in ("VmRSS", "VmHWM", "RssAnon", "RssFile", "RssShmem", "VmSwap", "Threads"):
                out[k] = int(v.split()[0])
    return out


def kib(v):
    n, *unit = v.split()
    n = int(n)
    u = unit[0] if unit else ""
    return {"KiB": n, "MiB": n * 1024, "GiB": n * 1024 * 1024}.get(u, n // 1024)


def drm_clients(pid):
    seen = {}
    d = f"/proc/{pid}/fdinfo"
    for name in os.listdir(d):
        try:
            with open(os.path.join(d, name)) as f:
                text = f.read()
        except OSError:
            continue
        if "drm-client-id" not in text:
            continue
        c = {"regions": {}}
        for line in text.splitlines():
            k, _, v = line.partition(":")
            v = v.strip()
            if k == "drm-client-id":
                c["id"] = int(v)
            elif k == "drm-driver":
                c["driver"] = v
            elif k == "drm-pdev":
                c["pdev"] = v
            elif k == "drm-engine-render":
                c["render_ns"] = int(v.split()[0])
            else:
                m = re.match(r"drm-(total|resident|shared|active|purgeable)-(.+)", k)
                if m:
                    c["regions"].setdefault(m.group(2), {})[m.group(1) + "_kib"] = kib(v)
        seen.setdefault(c.get("id"), c)
    return sorted(seen.values(), key=lambda c: c.get("id", 0))


def main():
    if len(sys.argv) < 2:
        print(__doc__)
        sys.exit(2)
    pid = int(sys.argv[1])
    out = None
    if "--out" in sys.argv:
        out = sys.argv[sys.argv.index("--out") + 1]
    groups, top = smaps(pid)
    rec = {"pid": pid, "status_kib": status(pid), "resident_by_group_kib": groups, "largest_mappings": top, "drm_clients": drm_clients(pid)}
    if out:
        with open(out, "w") as f:
            json.dump(rec, f, indent=1)
    st = rec["status_kib"]
    print(f"VmRSS {st.get('VmRSS', 0) / 1024:.1f} MiB (anon {st.get('RssAnon', 0) / 1024:.1f}, file {st.get('RssFile', 0) / 1024:.1f}, shmem {st.get('RssShmem', 0) / 1024:.1f}), peak {st.get('VmHWM', 0) / 1024:.1f}")
    for name, g in sorted(groups.items(), key=lambda kv: -kv[1]["rss_kib"]):
        if g["rss_kib"]:
            print(f"  {name:45s} rss {g['rss_kib'] / 1024:7.1f} MiB  pss {g['pss_kib'] / 1024:7.1f}  private dirty {g['private_dirty_kib'] / 1024:7.1f}")
    for c in rec["drm_clients"]:
        regions = ", ".join(f"{r}: total {v.get('total_kib', 0) / 1024:.1f} resident {v.get('resident_kib', 0) / 1024:.1f} shared {v.get('shared_kib', 0) / 1024:.1f}" for r, v in c["regions"].items() if v.get("total_kib"))
        print(f"  DRM client {c.get('id')} ({c.get('driver')}): {regions}")


if __name__ == "__main__":
    main()
