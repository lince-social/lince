#!/usr/bin/env python3
"""The C heap by thread (P-57): joins each glibc heap's resident memory (the audit's `arenas_kib`
for the thread arenas' heaps, the main heap's group) with the threads whose Rust blocks live there
(the heap-audit build's `rust_heap_by_thread.heaps`: every heap and thread pair a Rust block was
made in, in the order first seen). A thread's C allocations come from the same arena as its Rust
ones, and an arena a thread leaves at its exit is taken by the next new thread, so a heap names
every thread that used it. Its resident memory less the Rust bytes it holds is its C allocations
plus its free memory (little of it after a trim: use `--audit trimmed_at_end`). Blocks at or above
glibc's mmap threshold lie in no arena: the allocator's `mapped_blocks` less the Rust ones. A heap
no Rust block names belongs to threads that make none (Mesa's queue threads): unattributed.

Heap addresses differ from run to run, so each run is joined on its own; the table gives each
owner's median (range) over the runs. Owners are the thread names in the order they used the heap.

    memory-heaps.py <dir> [--audit rest|trimmed_at_end|hidden_3s|back_3s] [--json out.json]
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


def fmt(m, digits=1):
    if m is None:
        return "—"
    md, lo, hi = m
    if abs(hi - lo) < 0.05:
        return f"{md / 1024:.{digits}f}"
    return f"{md / 1024:.{digits}f} ({lo / 1024:.{digits}f}–{hi / 1024:.{digits}f})"


def family(name):
    """Threads of one pool by their common name: `fiote-speech-0` → `fiote-speech-*`."""
    base = name.rstrip("0123456789")
    return base + "*" if base != name and base.endswith(("-", "_")) else name


def audit_of(run, point):
    a = (run.get("memory") or {}).get("audits") or {}
    a = a.get(point)
    if point == "trimmed_at_end" and a:
        a = a.get("audit")
    return a or {}


def join(audit):
    """One run: {owner: [heaps, resident KiB, Rust KiB]}, the unattributed heaps, the mapped pair."""
    maps = audit.get("mappings") or {}
    resident = dict(maps.get("arenas_kib") or {})
    main_rss = ((maps.get("groups") or {}).get("allocator: main heap") or {}).get("rss_kib")
    if main_rss is not None:
        resident["main"] = main_rss
    heaps = ((audit.get("rust_heap_by_thread") or {}).get("heaps")) or []
    users = defaultdict(list)
    rust = defaultdict(int)
    for p in heaps:
        h, t, live = p.get("heap"), family(p.get("thread") or "?"), p.get("live_bytes") or 0
        if t not in users[h]:
            users[h].append(t)
        rust[h] += live
    owners = defaultdict(lambda: [0, 0.0, 0.0])
    for h, rss in resident.items():
        owner = " → ".join(users[h]) if users.get(h) else "(no Rust thread)"
        o = owners[owner]
        o[0] += 1
        o[1] += rss
        o[2] += rust.get(h, 0) / 1024
    mapped_rust = rust.get("mapped", 0) / 1024
    mapped_all = ((audit.get("heap_kib") or {}).get("mapped_blocks"))
    return owners, mapped_rust, mapped_all, users.get("mapped", [])


def main():
    d = Path(sys.argv[1])
    point = sys.argv[sys.argv.index("--audit") + 1] if "--audit" in sys.argv else "rest"
    runs = defaultdict(list)
    for f in sorted(d.glob("*.json")):
        if f.name.endswith((".launch.json", ".ambient-before.json", ".ambient-after.json")):
            continue
        parts = f.stem.rsplit("-", 2)
        if len(parts) != 3:
            continue
        try:
            r = json.load(open(f))
        except (OSError, json.JSONDecodeError):
            continue
        if audit_of(r, point).get("rust_heap_by_thread"):
            runs[(parts[0], parts[1])].append(r)
    out = {}
    for (session, variant), rs in sorted(runs.items()):
        per = defaultdict(lambda: defaultdict(list))
        mapped = []
        totals = defaultdict(list)
        for r in rs:
            a = audit_of(r, point)
            owners, mapped_rust, mapped_all, mapped_users = join(a)
            for o, (n, rss, rust) in owners.items():
                per[o]["heaps"].append(n)
                per[o]["resident"].append(rss)
                per[o]["rust"].append(rust)
                per[o]["c_free"].append(rss - rust)
            if mapped_all is not None:
                mapped.append((mapped_all, mapped_rust, mapped_users))
            heap = a.get("heap_kib") or {}
            totals["in_use"].append(heap.get("in_use"))
            totals["free"].append(heap.get("free_in_arenas"))
            totals["rust"].append(((a.get("rust_heap_by_thread") or {}).get("live_kib")))
            totals["headers"].append(((a.get("rust_heap_by_thread") or {}).get("headers_kib")))
            totals["threads"].append(((a.get("status") or {}).get("threads")))
        rows = sorted(per.items(), key=lambda kv: -statistics.median(kv[1]["c_free"]) if len(kv[1]["c_free"]) == len(rs) else -statistics.median(kv[1]["c_free"]) * len(kv[1]["c_free"]) / len(rs))
        key = f"{session}/{variant}"
        out[key] = {o: {k: med(v) for k, v in vals.items()} | {"runs_seen": len(vals["c_free"])} for o, vals in rows}
        print(f"\n{key} ({len(rs)} runs, audit '{point}'): MiB, median (range)")
        print(f"  allocator in use {fmt(med(totals['in_use']))}, free in arenas {fmt(med(totals['free']))}; live Rust {fmt(med(totals['rust']))} (+ the audit's headers {fmt(med(totals['headers']))}); threads {med(totals['threads'])[0] if med(totals['threads']) else '—'}")
        print(f"  {'heap owner (threads in the order they used it)':<64} {'heaps':>5} {'resident':>16} {'Rust':>14} {'C + free':>16}")
        for o, vals in rows:
            seen = len(vals["c_free"])
            note = "" if seen == len(rs) else f"  [{seen} of {len(rs)} runs]"
            n = med(vals["heaps"])
            print(f"  {o[:64]:<64} {n[0] if n else 0:>5.0f} {fmt(med(vals['resident'])):>16} {fmt(med(vals['rust'])):>14} {fmt(med(vals['c_free'])):>16}{note}")
        if mapped:
            m_all = med([m[0] for m in mapped])
            m_rust = med([m[1] for m in mapped])
            m_c = med([m[0] - m[1] for m in mapped])
            users = sorted({u for m in mapped for u in m[2]})
            print(f"  blocks mapped on their own (no arena): {fmt(m_all)} in all, Rust {fmt(m_rust)}, so C {fmt(m_c)}; Rust ones from {', '.join(users) or '—'}")
    if "--json" in sys.argv:
        json.dump(out, open(sys.argv[sys.argv.index("--json") + 1], "w"), indent=1)


if __name__ == "__main__":
    main()
