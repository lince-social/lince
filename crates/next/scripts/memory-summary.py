#!/usr/bin/env python3
"""Summarises a memory-audit.sh directory (P-57): per session and variant, the median (range) of
resident memory at rest, 3 s after the switch away, 4 s after it, 3 s after the switch back and
after the trim asked for at the end; the allocator's in-use and free; resident memory by mapping
group at rest; the live Rust heap by thread (heap-audit builds); the trims after Content's
releases; the switches' first frames and phases.

    memory-summary.py <dir> [--json out.json]
"""
import json
import statistics
import sys
from collections import defaultdict
from pathlib import Path


def med(values):
    values = [v for v in values if v is not None]
    if not values:
        return None
    return statistics.median(values), min(values), max(values)


def fmt(m, scale=1024.0, unit="MiB", digits=1):
    if m is None:
        return "—"
    md, lo, hi = m
    if lo == hi:
        return f"{md / scale:.{digits}f}"
    return f"{md / scale:.{digits}f} ({lo / scale:.{digits}f}–{hi / scale:.{digits}f})"


def main():
    d = Path(sys.argv[1])
    runs = defaultdict(list)
    for f in sorted(d.glob("*.json")):
        if f.name.endswith((".launch.json", ".ambient-before.json", ".ambient-after.json")):
            continue
        parts = f.stem.rsplit("-", 2)
        if len(parts) != 3:
            continue
        session, variant, _rep = parts
        try:
            r = json.load(open(f))
        except (OSError, json.JSONDecodeError):
            continue
        runs[(session, variant)].append(r)
    out = {}
    for (session, variant), rs in sorted(runs.items()):
        key = f"{session}/{variant}"
        audits = [r.get("memory", {}).get("audits", {}) for r in rs]
        sw = [r.get("switches") or [] for r in rs]

        def at(name, path):
            vals = []
            for a in audits:
                v = a.get(name)
                if name == "trimmed_at_end" and v:
                    v = v.get("audit")
                for p in path:
                    v = (v or {}).get(p) if isinstance(v, dict) else None
                vals.append(v)
            return med(vals)

        def switch(i, sample, field):
            return med([(s[i].get(sample) or {}).get(field) if len(s) > i else None for s in sw])

        row = {
            "runs": len(rs),
            "rss_rest": at("rest", ["status", "rss_kib"]),
            "rss_hidden_3s": at("hidden_3s", ["status", "rss_kib"]),
            "rss_hidden_4s": switch(0, "after_4s", "rss_kib"),
            "rss_back_3s": at("back_3s", ["status", "rss_kib"]),
            "rss_end_trimmed": at("trimmed_at_end", ["status", "rss_kib"]),
            "anon_rest": at("rest", ["status", "anon_kib"]),
            "file_rest": at("rest", ["status", "file_kib"]),
            "heap_in_use_rest": at("rest", ["heap_kib", "in_use"]),
            "heap_free_rest": at("rest", ["heap_kib", "free_in_arenas"]),
            "heap_in_use_hidden": at("hidden_3s", ["heap_kib", "in_use"]),
            "heap_free_hidden": at("hidden_3s", ["heap_kib", "free_in_arenas"]),
            "heap_free_end_trimmed": at("trimmed_at_end", ["heap_kib", "free_in_arenas"]),
            "gpu_drm_rest": at("rest", ["gpu", "drm_total_kib"]),
            "gpu_drm_resident_rest": at("rest", ["gpu", "drm_resident_kib"]),
            "gpu_stage_rest": at("rest", ["gpu", "stage_kib"]),
        }
        groups = defaultdict(list)
        for a in audits:
            for g, v in (((a.get("rest") or {}).get("mappings") or {}).get("groups") or {}).items():
                groups[g].append(v.get("rss_kib"))
        row["groups_rest"] = {g: med(v) for g, v in sorted(groups.items(), key=lambda kv: -statistics.median([x or 0 for x in kv[1]]))}
        heap = defaultdict(list)
        for a in audits:
            for t, v in ((((a.get("rest") or {}).get("rust_heap_by_thread") or {}).get("by_thread_kib")) or {}).items():
                heap[t].append(v.get("live_kib"))
        row["rust_heap_rest"] = {t: med(v) for t, v in sorted(heap.items(), key=lambda kv: -statistics.median([x or 0 for x in kv[1]]))}
        trims = [t for r in rs for t in ((r.get("memory") or {}).get("trims") or [])]
        row["trims"] = {"count": len(trims), "took_ms": med([t["took_ms"] for t in trims]), "returned_kib": med([t["returned_kib"] for t in trims]), "at_ms": [round(t["at_ms"]) for t in trims]}
        row["end_trim"] = {"took_ms": med([((a.get("trimmed_at_end") or {}).get("trim") or {}).get("took_ms") for a in audits]), "returned_kib": med([((a.get("trimmed_at_end") or {}).get("trim") or {}).get("returned_kib") for a in audits])}
        firsts = []
        for s in sw:
            for x in s:
                ff = x.get("first_frame") or {}
                firsts.append((x.get("switch"), ff.get("late"), ff.get("stage_cpu_ms"), ff.get("gpu_ms")))
        row["first_frames_late"] = sum(1 for f in firsts if f[1])
        phases = defaultdict(list)
        for r in rs:
            for p in r.get("phases") or []:
                if p.get("phase") in ("switch-away", "switch-back"):
                    phases[p["phase"]].append((p.get("late"), p.get("frames")))
        row["switch_phases_on_time"] = {k: v for k, v in phases.items()}
        out[key] = row

        print(f"\n{key} ({len(rs)} runs)")
        print(f"  RSS MiB: rest {fmt(row['rss_rest'])} | hidden 3 s {fmt(row['rss_hidden_3s'])} | 4 s {fmt(row['rss_hidden_4s'])} | back 3 s {fmt(row['rss_back_3s'])} | trimmed at end {fmt(row['rss_end_trimmed'])}")
        print(f"  at rest: anon {fmt(row['anon_rest'])}, file {fmt(row['file_rest'])}; heap in use {fmt(row['heap_in_use_rest'])}, free in arenas {fmt(row['heap_free_rest'])} (hidden: {fmt(row['heap_in_use_hidden'])} / {fmt(row['heap_free_hidden'])}; end trimmed free {fmt(row['heap_free_end_trimmed'])})")
        print(f"  GPU at rest: DRM total {fmt(row['gpu_drm_rest'])}, resident {fmt(row['gpu_drm_resident_rest'])}, the Stage's ledger {fmt(row['gpu_stage_rest'])} (the rest is the driver's own and the programs')")
        envs = sorted({json.dumps(r.get("driver_env")) for r in rs})
        print(f"  driver settings: {', '.join(envs)}")
        print("  resident by mapping at rest (MiB): " + ", ".join(f"{g} {fmt(v)}" for g, v in row["groups_rest"].items() if v and v[0] >= 256))
        if row["rust_heap_rest"]:
            print("  live Rust heap by thread at rest (MiB): " + ", ".join(f"{t} {fmt(v)}" for t, v in row["rust_heap_rest"].items() if v and v[0] >= 256))
        t = row["trims"]
        print(f"  trims after releases: {t['count']} (at {t['at_ms']} ms), took {fmt(t['took_ms'], 1, 'ms', 2)} ms, returned {fmt(t['returned_kib'])} MiB; the end's trim took {fmt(row['end_trim']['took_ms'], 1, 'ms', 2)} ms, returned {fmt(row['end_trim']['returned_kib'])} MiB")
        print(f"  switch first frames late: {row['first_frames_late']} of {len(firsts)}; phases on time: {row['switch_phases_on_time']}")
    if "--json" in sys.argv:
        json.dump(out, open(sys.argv[sys.argv.index("--json") + 1], "w"), indent=1)


if __name__ == "__main__":
    main()
