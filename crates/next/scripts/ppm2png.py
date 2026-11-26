#!/usr/bin/env python3
"""Converts the window's snapshots (binary PPM, `--snapshot`) to PNG, with no library beyond
Python's own: each `<name>.ppm` given becomes `<name>.png` beside it, scaled down by an integer
factor so that it is at most 1,280 px wide.

usage: ppm2png.py <file.ppm>...
"""
import struct
import sys
import zlib


def read_ppm(path):
    data = open(path, "rb").read()
    parts, i = [], 0
    while len(parts) < 4:
        while data[i:i + 1].isspace():
            i += 1
        j = i
        while not data[j:j + 1].isspace():
            j += 1
        parts.append(data[i:j])
        i = j
    assert parts[0] == b"P6"
    w, h = int(parts[1]), int(parts[2])
    return w, h, data[i + 1:i + 1 + w * h * 3]


def write_png(path, w, h, rgb):
    raw = b"".join(b"\x00" + rgb[y * w * 3:(y + 1) * w * 3] for y in range(h))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")
    open(path, "wb").write(png)


for path in sys.argv[1:]:
    w, h, rgb = read_ppm(path)
    f = max(1, -(-w // 1280))
    if f > 1:
        nw, nh = w // f, h // f
        rgb = b"".join(rgb[(y * f * w + x * f) * 3:(y * f * w + x * f) * 3 + 3] for y in range(nh) for x in range(nw))
        w, h = nw, nh
    write_png(path[:-4] + ".png", w, h, rgb)
