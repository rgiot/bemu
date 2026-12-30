#!/usr/bin/env python3
"""How far each line of FARSYNC's pictures is from its place, on captures of a real CTM and a real GT65.

    python3 measure.py FOLDER        writes real.csv and real.jpg

FOLDER has a folder of frames for each picture (`ffmpeg -i video ctm2/%03d.png`): `ctm1` to `ctm5` and
`gt2` to `gt5`. MULTISYNC's `measure.py` does the work: a frame is laid on the flat card by the edges of the card
on the rows whose syncs are the ordinary ones, and a line's shift is where its left edge is, the median of
the frames, less picture 1's on the CTM. The corners on the first frames, by eye, are in CORNERS.
The screen is not quite flat down either: the lines are put back in their place by the ends of the black
blocks, which the program knows (LINES), read on the same frames (CTM, GT).
Needs numpy, scipy and OpenCV; about ten seconds.
"""
import glob
import os
import sys
from concurrent.futures import ProcessPoolExecutor

import cv2
import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../multisync"))
import measure as m  # noqa: E402

# top left, top right, bottom right, bottom left, in pixels of a picture 700 across (issue 433)
CORNERS = {
    "ctm1": [(175, 127), (595, 130), (572, 388), (189, 389)],
    "ctm2": [(228, 223), (633, 226), (613, 468), (231, 482)],
    "ctm3": [(213, 184), (627, 193), (605, 446), (216, 445)],
    "ctm4": [(206, 127), (630, 138), (598, 393), (212, 391)],
    "ctm5": [(164, 189), (587, 193), (567, 445), (171, 461)],
    "gt2": [(108, 87), (684, 93), (670, 480), (116, 487)],
    "gt3": [(127, 97), (678, 106), (655, 472), (137, 475)],
    "gt4": [(127, 78), (682, 92), (655, 463), (132, 463)],
    "gt5": [(140, 96), (706, 103), (690, 487), (146, 487)],
}
# the card is in its place above the first of these (400 to its height), and from the second on
MOVED = {"ctm1": (400, 400), "ctm3": (74, 372), "gt2": (74, 330), "gt3": (74, 376), "gt4": (74, 330)}
# lines of the card, and where they are seen
LINES = [0, 40, 64.5, 89, 114, 140, 168, 200]
CTM = [0, 42.65, 67.85, 92.5, 117.05, 142.3, 169, 200]
GT = [0, 39.4, 63.9, 88.75, 114.4, 141.15, 169.15, 200]
GT5 = [0, 41, 131, 200]


def load(key, name):
    image = cv2.imread(name).astype(np.float32)
    if key.startswith("gt"):
        # (a green card on a green border: the border is made the dark of what follows)
        green = image[..., 1]
        image = np.dstack([np.full_like(green, 100.0), green, np.clip((green - 165) * 3, 0, 255)])
    return image


def one(job):
    cv2.setNumThreads(1)
    key, name = job
    image = load(key, name)
    m.CORNERS[key] = [(x * 640 / 700, y * 640 / 700) for x, y in CORNERS[key]]
    m.MOVED[key] = MOVED.get(key, (74, 300))
    v, _ = m.lay(image, key, None)
    flat = np.array([
        sum(m.cm14.sample(image, m.cm14.seen(v, np.c_[m.XS, np.full(len(m.XS), line * 2 + part)])) for part in (0.4, 1, 1.6)) / 3
        for line in range(200)])
    shown = np.array([m.cm14.sample(cv2.imread(name).astype(np.float32), m.cm14.seen(v, np.c_[m.XS, np.full(len(m.XS), line * 2 + 1.0)])) for line in range(200)])
    return key, m.left_edge(flat), shown


def main():
    jobs = []
    for key in CORNERS:
        names = sorted(glob.glob(os.path.join(sys.argv[1], key, "*.png")))
        jobs += [(key, name) for name in names[4::max(1, len(names) // 6)]]
    edges, card = {}, {}
    with ProcessPoolExecutor() as pool:
        for key, edge, shown in pool.map(one, jobs):
            edges.setdefault(key, []).append(edge)
            card[key] = cv2.resize(np.clip(shown, 0, 255).astype(np.uint8), (640, 250), interpolation=cv2.INTER_AREA)
    middle = {key: np.nanmedian(found, 0) for key, found in edges.items()}
    columns = {}
    for key in CORNERS:
        print(f"{key}: {len(edges[key])} frames, {np.nanmedian(np.nanstd(edges[key], 0)):.2f} pixel from one to the next")
        if key == "ctm1":
            continue
        shift = middle[key] - (middle["ctm1"] if key.startswith("ctm") else 0)
        shift = shift - np.nanmedian(shift[20:37])
        lines = np.arange(200) + 0.5
        seen = np.interp(lines, [0, 40, 128, 200], GT5) if key == "gt5" else np.interp(lines, LINES, CTM if key.startswith("ctm") else GT)
        columns[key] = np.interp(seen, lines, shift)
    with open(os.path.join(HERE, "real.csv"), "w", encoding="utf-8") as out:
        out.write("line," + ",".join(f"{'CTM' if key[0] == 'c' else 'GT65'} picture {key[-1]}" for key in columns) + "\n")
        for line in range(20, 190):
            out.write(",".join([str(line), *(f"{c[line]:.1f}".replace("-0.0", "0.0") for c in columns.values())]) + "\n")
    gap = np.zeros((250, 8, 3), np.uint8)
    rows = [("ctm2", "ctm3"), ("ctm4", "ctm5"), ("gt2", "gt3"), ("gt4", "gt5")]
    cv2.imwrite(os.path.join(HERE, "real.jpg"), np.vstack([np.hstack([card[a], gap, card[b]]) for a, b in rows]), [cv2.IMWRITE_JPEG_QUALITY, 85])


if __name__ == "__main__":
    main()
