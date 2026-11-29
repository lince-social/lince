#!/usr/bin/env python3
"""The binary's code by crate: its size, and what of it was resident at rest (P-57).

    memory-code.py <lince-interface binary> [run record.json ...] [--top N]

Sizes come from the binary's symbols (`nm -S -C`: every function's address and size, one per
address). Residency comes from each run record's `memory.audits.rest_code` (window --switch): the
runs of the binary's code pages the kernel had resident at rest, by page of the file. A function's
resident bytes are those on resident pages; the figures are the median over the records given.

A function is counted under the crate its path names first, except std's generic code (drop glue,
collections, iterators, sorting) instantiated for another crate's types, counted under the first
other crate its name mentions. Code without a Rust path (C libraries linked in: SQLite, jemalloc,
ring's assembly) is "(C and unnamed)".
"""
import collections
import json
import re
import statistics
import subprocess
import sys

STD = {"core", "alloc", "std", "hashbrown", "compiler_builtins", "std_detect", "panic_unwind", "gimli", "addr2line", "miniz_oxide", "rustc_demangle"}
PATH = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)::")


def crate_of(name):
    found = PATH.findall(name)
    if not found:
        return "(C and unnamed)"
    if found[0] not in STD:
        return found[0]
    # std's own modules are lower-case words; a crate after them is the first name that is
    # not one of std's crates and appears right after a `<` or a `, ` (a type argument).
    for m in re.finditer(r"[<,(&*\s]\s*(?:dyn |mut |const )?([A-Za-z_][A-Za-z0-9_]*)::", name):
        if m.group(1) not in STD:
            return m.group(1)
    return "std (own)"


def text_segment(binary):
    out = subprocess.run(["readelf", "-lW", binary], capture_output=True, text=True, check=True).stdout
    for line in out.splitlines():
        f = line.split()
        if f and f[0] == "LOAD" and "E" in "".join(f[6:-1]):
            return int(f[1], 16), int(f[2], 16)
    raise SystemExit("no executable segment")


def symbols(binary):
    out = subprocess.run(["nm", "-S", "-C", "--defined-only", binary], capture_output=True, text=True, check=True).stdout
    seen = {}
    for line in out.splitlines():
        f = line.split(" ", 3)
        if len(f) < 4 or f[2] not in "tTwW":
            continue
        addr, size = int(f[0], 16), int(f[1], 16)
        if size and addr not in seen:
            seen[addr] = (size, f[3])
    return sorted((a, s, n) for a, (s, n) in seen.items())


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    top = int(sys.argv[sys.argv.index("--top") + 1]) if "--top" in sys.argv else 40
    binary, records = args[0], [a for a in args[1:] if not a.isdigit()]
    offset, vaddr = text_segment(binary)
    syms = symbols(binary)
    size_by = collections.Counter()
    for a, s, n in syms:
        size_by[crate_of(n)] += s
    resident_runs = []
    for r in records:
        code = ((json.load(open(r)).get("memory") or {}).get("audits") or {}).get("rest_code")
        if code and code.get("runs"):
            pages = set()
            for first, count in code["runs"]:
                pages.update(range(first, first + count))
            resident_runs.append((code["page"], pages, code["resident_pages"]))
    per_record = []
    for page, pages, total in resident_runs:
        by = collections.Counter()
        for a, s, n in syms:
            start = a - vaddr + offset
            first, last = start // page, (start + s - 1) // page
            if first == last:
                by[crate_of(n)] += s if first in pages else 0
                continue
            got = 0
            for p in range(first, last + 1):
                if p in pages:
                    lo, hi = max(start, p * page), min(start + s, (p + 1) * page)
                    got += hi - lo
            by[crate_of(n)] += got
        per_record.append((by, total * page))
    total_size = sum(size_by.values())
    print(f"code in symbols: {total_size / 1048576:.1f} MiB")
    if per_record:
        res_total = statistics.median(t for _, t in per_record)
        print(f"resident code pages at rest: {res_total / 1048576:.1f} MiB (median of {len(per_record)} records)")
    order = sorted(size_by, key=lambda k: -size_by[k])
    if per_record:
        order = sorted(size_by, key=lambda k: -statistics.median(b[k] for b, _ in per_record))
    print(f"{'size MiB':>9} {'resident':>9}  crate")
    for k in order[:top]:
        res = f"{statistics.median(b[k] for b, _ in per_record) / 1048576:9.2f}" if per_record else ""
        print(f"{size_by[k] / 1048576:9.2f} {res:>9}  {k}")


if __name__ == "__main__":
    main()
