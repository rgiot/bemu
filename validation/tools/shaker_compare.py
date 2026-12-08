#!/usr/bin/env python3
"""Block-mismatch metric of a Shaker run against the AMSpiriT references.

  shaker_compare.py <results_dir> [N]

Prints the worst N tests (default 25) and the mean. The metric compares 4x8
pixel blocks (a block differs when its mean colour moves by more than 90 on the
summed channels): a pixel metric is dominated by the dithering/blur of the
references' webp. The references and bemu's captures have each CPC line doubled,
so every second row is compared. A `_N` suffix on a result name is a second capture of
the same SSM code: the best match counts. A picture one pixel to the side of the
reference (bemu is a pixel right of AMSpiriT on CRTC 3 and 4) is the same picture:
the best of the three alignments counts, and the one used is reported.
"""
import glob
import os
import pathlib
import re
import sys

import numpy as np
from PIL import Image

from _work import REFS, one_per_line


def blocks(x, h, w):
    x = x[: h // 4 * 4, : w // 8 * 8]
    return x.reshape(h // 4, 4, w // 8, 8, 3).mean((1, 3))


def distance(a, b):
    """(fraction of blocks that differ, offset): offset +1 when `a` matches one pixel to the left."""
    h = min(len(a), len(b))
    best = None
    for offset in (0, 1, -1):
        x, y = a[:, max(offset, 0):], b[:, max(-offset, 0):]
        w = min(x.shape[1], y.shape[1])
        m = (np.abs(blocks(x[:, :w], h, w) - blocks(y[:, :w], h, w)).sum(2) > 90).mean()
        if best is None or m < best[0]:
            best = (m, offset)
    return best


def patch(a, b, offset):
    """The largest solid area that differs, in 8x4 blocks that touch each other. A strip a few
    characters wide is a fault that the share of differing blocks over the whole picture hides."""
    h = min(len(a), len(b))
    x, y = a[:, max(offset, 0):], b[:, max(-offset, 0):]
    w = min(x.shape[1], y.shape[1])
    differ = np.abs(blocks(x[:, :w], h, w) - blocks(y[:, :w], h, w)).sum(2) > 90
    left = set(zip(*np.nonzero(differ)))
    largest = 0
    while left:
        area, todo = 0, [left.pop()]
        while todo:
            i, j = todo.pop()
            area += 1
            for near in ((i + 1, j), (i - 1, j), (i, j + 1), (i, j - 1)):
                if near in left:
                    left.remove(near)
                    todo.append(near)
        largest = max(largest, area)
    return largest


def scores(results, crtc="0", refs=None):
    """The metric of each test of a run: {test: (fraction of blocks that differ, capture name,
    offset in pixels)}, the best capture of each SSM code."""
    best = {}
    # REFS_DIR: another set of references, e.g. ams_shaker_refs.py's (CRTC 1-4)
    if refs is None:
        refs = pathlib.Path(os.environ["REFS_DIR"]) if "REFS_DIR" in os.environ else REFS
    for f in sorted(glob.glob(str(results) + "/**/*_CRTC" + crtc + "_*.png", recursive=True)):
        n = os.path.basename(f)[:-4]
        base = re.sub(r"_\d+$", "", n)
        r = next((p for p in (refs / f"{base}.webp", refs / f"{base}.png") if p.exists()), None)
        if r is None:
            continue
        try:
            Image.open(r).load()
        except Exception:
            continue
        a = one_per_line(np.array(Image.open(f).convert("RGB")).astype(int))
        b = np.array(Image.open(r).convert("RGB")).astype(int)[0::2]
        m, offset = distance(a, b)
        if base not in best or m < best[base][0]:
            best[base] = (m, n, offset)
    return best


def main():
    results = sys.argv[1]
    top = int(sys.argv[2]) if len(sys.argv) > 2 else 25
    best = scores(results, os.environ.get("CRTC", "0"))
    rows = sorted(best.values(), reverse=True)
    for m, n, offset in rows[:top]:
        print(f"{m * 100:5.1f} {n}" + (f"  ({offset:+d} px)" if offset else ""))
    print("mean", np.mean([r[0] for r in rows]) * 100, len(rows))


if __name__ == "__main__":
    main()
