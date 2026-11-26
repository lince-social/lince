#!/usr/bin/env python3
"""Whether a cursor is drawn at the middle of a capture (lock-check.sh): in each PPM given, the
pixels of a 40 x 40 box from the middle (a cursor's hotspot is its top-left) that differ from the
box's most common colour. A uniform box (0) is no cursor over a one-colour window."""
import json
import sys
from collections import Counter


def ppm(path):
    data = open(path, "rb").read()
    fields, i = [], 0
    while len(fields) < 4:
        while data[i:i + 1].isspace():
            i += 1
        if data[i:i + 1] == b"#":
            while data[i:i + 1] != b"\n":
                i += 1
            continue
        j = i
        while not data[j:j + 1].isspace():
            j += 1
        fields.append(data[i:j])
        i = j
    w, h, maxval = int(fields[1]), int(fields[2]), int(fields[3])
    return w, h, data[i + 1:], 2 if maxval > 255 else 1


def box(path, size=40):
    w, h, px, bpc = ppm(path)
    cx, cy = w // 2, h // 2
    colours = []
    for y in range(max(cy - 2, 0), min(cy + size, h)):
        for x in range(max(cx - 2, 0), min(cx + size, w)):
            o = (y * w + x) * 3 * bpc
            colours.append(px[o:o + 3 * bpc])
    common, n = Counter(colours).most_common(1)[0]
    return {"capture": path.rsplit("/", 1)[-1], "size": [w, h], "box_pixels": len(colours), "other_than_most_common": len(colours) - n}


print(json.dumps([box(p) for p in sys.argv[1:]]))
