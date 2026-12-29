#!/usr/bin/env python3
"""How far each line of MONSYNC's pictures is from its place, on captures of a real monitor.

    python3 measure.py FOLDER        writes real.csv and real.jpg

FOLDER has a folder of frames for each picture, `1` to `10` (a video's: `ffmpeg -i video 1/%03d.png`),
taken by hand: every frame is laid on the flat card by the edges of its white area, on the rows whose
syncs are the ordinary ones, so the camera may move from one to the next. A line's shift is then
where it is most like the lines in their place, the median of the frames. Pictures 1 and 2, which are
straight, give the camera's own bow (0.5 pixel), taken away from all. The corners of the card on the
middle frame, in pixels of a picture 640 across, are in CORNERS: a start for the fit, by eye.
Needs numpy, scipy and OpenCV; about half a minute.
"""
import glob
import os
import sys
from concurrent.futures import ProcessPoolExecutor

import cv2
import numpy as np
from scipy.optimize import least_squares

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../../ctm_calibration"))
import measure_cm14 as cm14  # noqa: E402  (the glass, the point of view)

# top left, top right, bottom right, bottom left: the captures of issue 414
CORNERS = {
    1: [(117, 57), (570, 67), (547, 357), (122, 355)],
    2: [(133, 150), (565, 165), (549, 446), (129, 440)],
    3: [(180, 185), (518, 193), (510, 420), (177, 415)],
    4: [(178, 140), (600, 143), (586, 415), (182, 421)],
    5: [(166, 143), (588, 145), (574, 420), (168, 425)],
    6: [(165, 145), (587, 148), (572, 420), (168, 422)],
    7: [(183, 148), (602, 155), (585, 428), (183, 423)],
    8: [(191, 152), (609, 158), (593, 428), (191, 425)],
    9: [(179, 140), (598, 145), (583, 417), (180, 417)],
    10: [(180, 165), (597, 167), (585, 440), (181, 440)],
}
STRAIGHT = (1, 2)
ZOOM = 4  # points a pixel of the flat card, across
XS = np.arange(-90 * ZOOM, 730 * ZOOM) / ZOOM
LINES = range(24, 196)
SCALE = np.array([1, 1, 300, 1, 1, 300, 0.003, 0.003, 0.01, 0.01, 0.01, 0.03])


def edges(red, v, picture, reach, blur, least):
    """Points of the four edges of the white area: (x, y, its flat coordinate, which one, the other)."""
    ys = np.arange(12, 392, 4)
    if picture not in STRAIGHT:
        ys = ys[(ys < 120) | (ys >= 320)]
    xs = np.arange(12, 630, 8)
    found = []
    along = np.arange(-reach, reach + 0.01, 0.25)
    width = int(blur / 0.25) * 2
    # (the card's first and last columns are black: its white is from 2 to 638)
    for fixed, others, inwards, axis in ((2, ys, 1, 0), (638, ys, -1, 0), (0, xs, 1, 1), (400, xs, -1, 1)):
        points = np.empty((len(others), len(along), 2))
        points[..., axis] = fixed + along * inwards
        points[..., 1 - axis] = others[:, None]
        light = cm14.sample(red, cm14.seen(v, points.reshape(-1, 2)).reshape(points.shape))
        mean = np.apply_along_axis(lambda row: np.convolve(row, np.ones(width) / width, "valid"), 1, light)
        step = (mean[:, width:] - mean[:, :-width]) / (np.percentile(light, 90, axis=1)[:, None] + 20)
        for i in np.flatnonzero(step.max(1) > least):
            place = np.empty((1, 2))
            place[0, axis] = fixed + (along[width - 1 + step[i].argmax()] + 0.125) * inwards
            place[0, 1 - axis] = others[i]
            found.append((*cm14.seen(v, place)[0], fixed, axis, others[i]))
    return np.array(found)


def lay(image, corners, picture, still):
    """The point of view (see measure_cm14.py) that lays the frame on the card."""
    red = cv2.GaussianBlur(image[..., 2], (0, 0), 1)
    square = np.array([(0, 0), (640, 0), (640, 400), (0, 400)], float)
    start = cv2.getPerspectiveTransform(cm14.bulge(square, 0.01, 0.027).astype(np.float32), corners)
    v = np.r_[start.ravel()[:8] / start[2, 2], 0, 0, 0.01, 0.027]
    # (a still photograph has a dark band across: its edges are weaker, and its corners surer)
    steps = ((14, 3), (14, 3), (8, 2), (8, 1.5), (8, 1.5)) if still else ((45, 6), (45, 6), (20, 4), (10, 2), (8, 1.5), (8, 1.5))
    for reach, blur in steps:
        e = edges(red, v, picture, reach, blur, 0.1 if still else 0.18)
        flat = np.where(e[:, 3:4] == 0, e[:, [2, 4]], e[:, [4, 2]])

        def off(u):
            d = cm14.seen(u * SCALE, flat) - e[:, :2]
            return np.r_[np.where(e[:, 3] == 0, d[:, 0], d[:, 1]), (u[8:12] - np.r_[0, 0, 1, 0.9]) * 0.5]

        v = least_squares(off, v / SCALE, loss="soft_l1", f_scale=1.0, max_nfev=80).x * SCALE
    return v


def shifts(flat, straight):
    grey = cv2.GaussianBlur(flat[..., 2].astype(np.float32), (0, 0), 2, sigmaY=0.01)
    grey /= cv2.GaussianBlur(grey, (0, 0), ZOOM * 40, sigmaY=0.01) + 5
    model = np.median(grey[[l for l in range(28, 196) if straight or not 60 <= l <= 156]], 0)
    here, found = 0.0, []
    for line in range(20, 196):
        tried = np.arange(int((here - 9) * ZOOM), int((here + 9) * ZOOM) + 1)
        off = []
        for d in tried:
            a, b = max(0, ZOOM * 50, ZOOM * 50 + d), min(ZOOM * 770, ZOOM * 770 + d, len(XS))
            off.append(np.minimum(np.abs(grey[line, a:b] - model[a - d:b - d]), 0.25).mean())
        j, part = int(np.argmin(off)), 0
        if 0 < j < len(off) - 1:
            part = 0.5 * (off[j - 1] - off[j + 1]) / (off[j - 1] - 2 * off[j] + off[j + 1] + 1e-9)
        here = (tried[j] + part) / ZOOM
        found.append(here)
    return np.array(found[LINES[0] - 20:])


def measure(job):
    picture, name, still = job
    image = cv2.imread(name).astype(np.float32)
    corners = np.array(CORNERS[picture], np.float32)
    if image.shape[1] > 2000:
        image = cv2.resize(image, (2000, 1500), interpolation=cv2.INTER_AREA)
    v = lay(image, corners * (image.shape[1] / 640), picture, still)
    rows = [sum(cm14.sample(image, cm14.seen(v, np.c_[XS, np.full(len(XS), line * 2 + part)])) for part in (0.4, 1, 1.6)) / 3
            for line in range(200)]
    flat = np.array(rows)
    return picture, shifts(flat, picture in STRAIGHT), flat


def main():
    jobs = []
    for picture in CORNERS:
        names = sorted(glob.glob(os.path.join(sys.argv[1], str(picture), "*.png")))
        still = len(names) == 1
        jobs += [(picture, name, still) for name in (names if still else names[1::3])]
    found, card = {}, {}
    with ProcessPoolExecutor() as pool:
        for picture, shift, flat in pool.map(measure, jobs):
            found.setdefault(picture, []).append(shift)
            card[picture] = cv2.resize(np.clip(flat, 0, 255).astype(np.uint8), (512, 250), interpolation=cv2.INTER_AREA)
    middle = {picture: np.median(all_of, 0) for picture, all_of in found.items()}
    bow = np.mean([middle[picture] for picture in STRAIGHT], 0)
    with open(os.path.join(HERE, "real.csv"), "w", encoding="utf-8") as out:
        out.write("line," + ",".join(f"picture {picture}" for picture in CORNERS) + "\n")
        for i, line in enumerate(LINES):
            out.write(",".join([str(line)] + [f"{middle[p][i] - bow[i] + 0:.1f}".replace("-0.0", "0.0") for p in CORNERS]) + "\n")
    for picture, all_of in found.items():
        print(f"{picture:2}: {len(all_of)} frames, {np.median(np.std(all_of, 0)):.2f} pixel from one to the next")
    rows = [np.hstack([card[p], np.zeros((250, 8, 3), np.uint8), card[p + 1]]) for p in range(1, 11, 2)]
    cv2.imwrite(os.path.join(HERE, "real.jpg"), np.vstack(rows), [cv2.IMWRITE_JPEG_QUALITY, 85])


if __name__ == "__main__":
    main()
