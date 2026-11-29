#!/usr/bin/env python3
"""Writes the pictures of the window's `--images N` workload: `pic-0.png` … `pic-<N-1>.png`, each
640 × 360 RGB with its own colours and bands (no two alike, so no decode is shared), into a
directory under Lince's files (by default the development Cell's: `cell/files/pictures`, which
`files/pictures/pic-<i>.png` names). Only Python's own modules.

usage: make-pictures.py <n> [dir]
"""
import os
import struct
import sys
import zlib

n = int(sys.argv[1])
out = sys.argv[2] if len(sys.argv) > 2 else os.path.join(os.environ.get("XDG_DATA_HOME", os.path.expanduser("~/.local/share")), "lince-interface/dev/cell/files/pictures")
os.makedirs(out, exist_ok=True)
W, H = 640, 360


def chunk(t, d):
    return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)


for i in range(n):
    r0, g0, b0 = (i * 53) % 256, (i * 97) % 256, (i * 193) % 256
    rows = []
    for y in range(H):
        band = (y * 8 // H + i) % 2
        row = bytearray([0])
        for x in range(W):
            k = x * 255 // W
            row += bytes(((r0 + k) % 256, (g0 + y) % 256, (b0 + 128 * band) % 256))
        rows.append(bytes(row))
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(b"".join(rows), 6)) + chunk(b"IEND", b"")
    with open(os.path.join(out, f"pic-{i}.png"), "wb") as f:
        f.write(png)
print(f"{n} pictures in {out}")
