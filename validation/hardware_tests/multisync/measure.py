#!/usr/bin/env python3
"""How far each line of MULTISYNC's pictures is from its place, on captures of a real monitor.

    python3 measure.py FOLDER        writes real.csv and real.jpg

FOLDER has a folder of frames for each picture, `1` to `7` (a video's: `ffmpeg -i video 1/%03d.png`),
taken by hand. A frame is laid on the flat card by the edges of the card on the rows whose syncs are the
ordinary ones, and by the outline of the glass, which is the same in all: in picture 2 few rows are in
their place. The outline is that of picture 4, where nearly the whole card is seen. A line's shift is
then where its left edge is, followed from a line to the next, the median of the frames, less picture 1's
(the camera's own bow). In picture 7 the black blocks hide that edge: it is the strips between them.
Picture 6 is only shown: too little of the card is on the glass.
The corners of the card on the first frame, in pixels of a picture 640 across, are in CORNERS: a start for
the fit, by eye. Needs numpy, scipy and OpenCV; about half a minute.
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

# top left, top right, bottom right, bottom left: the captures of issue 421
CORNERS = {
    1: [(182, 125), (467, 125), (463, 314), (187, 316)],
    2: [(121, 154), (513, 154), (500, 410), (128, 409)],
    3: [(129, 128), (523, 133), (503, 379), (139, 383)],
    4: [(93, 103), (525, 101), (507, 367), (120, 377)],
    5: [(92, 115), (498, 117), (482, 373), (112, 375)],
    7: [(116, 107), (505, 107), (487, 356), (133, 352)],
}
# the card is in its place above the first of these (400 to its height), and from the second on
MOVED = {1: (400, 400), 2: (74, 400), 3: (74, 320), 4: (74, 300), 5: (74, 240), 7: (74, 290)}
SCALE = np.array([1, 1, 300, 1, 1, 300, 0.003, 0.003, 0.01, 0.01, 0.01, 0.03])
XS = np.arange(-80, 720.1, 0.25)


def outline(light, v):
    """Points of the end of the lit glass."""
    found = []
    for angle in np.linspace(0, 2 * np.pi, 180, endpoint=False):
        c, s = np.cos(angle), np.sin(angle)
        r = np.arange(0.75, 1.3, 0.002) / max(abs(c), abs(s))
        ray = cm14.project(v, np.c_[r * c, r * s])
        along = cm14.sample(light, ray)
        inside = np.median(along[:60])
        dark = np.flatnonzero(along < 0.45 * inside)
        if inside > 70 and len(dark) and dark[0] > 5:
            found.append(ray[dark[0]])
    return np.array(found).reshape(-1, 2)


def on_glass(v, points):
    """The photograph to the glass: the inverse of `cm14.project`."""
    h = np.array([v[0:3], v[3:6], [v[6], v[7], 1]])
    q = np.c_[points, np.ones(len(points))] @ np.linalg.inv(h).T
    px, py = (q[:, :2] / q[:, 2:]).T
    x, y = px, py
    for _ in range(5):
        x, y = px - v[9] * y * y, py - v[8] * x * x
    return np.c_[x, y]


def off_outline(w, glass):
    """How far points of the glass are from its outline `w` (see `cm14.fit_outline`)."""
    x, y = (glass[:, 0] - w[0]) / w[2], (glass[:, 1] - w[1]) / w[3]
    r = abs(w[6])
    qx = np.abs(x * (1 + w[4] * y * y)) - (1 - r)
    qy = np.abs(y * (1 + w[5] * x * x)) - (1 - r)
    return np.hypot(np.maximum(qx, 0), np.maximum(qy, 0)) + np.minimum(np.maximum(qx, qy), 0) - r


def card_edges(red, v, picture, reach, blur):
    """Points of the card's four edges: (x, y, its flat coordinate, which one, the other)."""
    top, bottom = MOVED[picture]
    ys = np.arange(12, 392, 4)
    ys = ys[(ys < top) | (ys >= bottom)]
    xs = np.arange(12, 630, 8)
    along = np.arange(-reach, reach + 0.01, 0.25)
    width = int(blur / 0.25) * 2
    found = []
    # (the card's first and last columns are black: its white is from 2 to 638)
    for fixed, others, inwards, axis in ((2, ys, 1, 0), (638, ys, -1, 0), (0, xs, 1, 1), (400, xs, -1, 1)):
        points = np.empty((len(others), len(along), 2))
        points[..., axis] = fixed + along * inwards
        points[..., 1 - axis] = others[:, None]
        light = cm14.sample(red, cm14.seen(v, points.reshape(-1, 2)).reshape(points.shape))
        mean = np.apply_along_axis(lambda row: np.convolve(row, np.ones(width) / width, "valid"), 1, light)
        step = (mean[:, width:] - mean[:, :-width]) / (np.percentile(light, 90, axis=1)[:, None] + 20)
        for i in np.flatnonzero(step.max(1) > 0.18):
            place = np.empty((1, 2))
            place[0, axis] = fixed + (along[width - 1 + step[i].argmax()] + 0.125) * inwards
            place[0, 1 - axis] = others[i]
            found.append((*cm14.seen(v, place)[0], fixed, axis, others[i]))
    return np.array(found).reshape(-1, 5)


def lay(image, picture, glass):
    """The point of view (see measure_cm14.py) that lays the frame on the card."""
    red = cv2.GaussianBlur(image[..., 2], (0, 0), 1)
    light = cv2.GaussianBlur(image, (0, 0), 1.5).max(2)
    corners = np.array(CORNERS[picture], np.float32) * image.shape[1] / 640
    square = np.array([(0, 0), (640, 0), (640, 400), (0, 400)], float)
    start = cv2.getPerspectiveTransform(cm14.bulge(square, 0.01, 0.027).astype(np.float32), corners)
    v = np.r_[start.ravel()[:8] / start[2, 2], 0, 0, 0.01, 0.027]
    usual = np.r_[0, 0, 3, 2] if picture == 2 else np.r_[0, 0, 1, 0.9]
    for i, (reach, blur) in enumerate(((40, 6), (40, 6), (20, 4), (10, 2), (8, 1.5), (8, 1.5))):
        e = card_edges(red, v, picture, reach, blur)
        flat = np.where(e[:, 3:4] == 0, e[:, [2, 4]], e[:, [4, 2]])
        around = outline(light, v) if glass is not None and i else np.empty((0, 2))

        def off(u):
            d = cm14.seen(u * SCALE, flat) - e[:, :2]
            found = [np.where(e[:, 3] == 0, d[:, 0], d[:, 1]), (u[8:12] - usual) * 0.5]
            if len(around):
                found.append(off_outline(glass, on_glass(u * SCALE, around)) * image.shape[1] * 0.175)
            return np.concatenate(found)

        v = least_squares(off, v / SCALE, loss="soft_l1", f_scale=1.0, max_nfev=60).x * SCALE
    return v, light


def find_glass(name):
    cv2.setNumThreads(1)
    v, light = lay(cv2.imread(name).astype(np.float32), 4, None)
    glass = on_glass(v, outline(light, v))
    return least_squares(lambda w: off_outline(w, glass), [0, 0, 1, 1, 0.04, 0.09, 0.12], loss="soft_l1", f_scale=0.005).x


def left_edge(flat):
    """The card's left edge on each line, blue on its left and white on its right, followed from line 30
    and, where it is lost (picture 5 turns at once), from the bottom."""
    blue, _, red = [cv2.GaussianBlur(flat[..., k].astype(np.float32), (0, 0), 6, sigmaY=0.01) for k in range(3)]
    white = red / (cv2.GaussianBlur(np.maximum(blue, red), (0, 0), 200, sigmaY=0.01) + 8)
    found = np.full(200, np.nan)
    for lines in (range(30, 200), range(30, -1, -1), range(194, 30, -1)):
        here, speed = 0.0, 0.0
        for y in lines:
            if lines[0] == 194 and not np.isnan(found[y]):
                break
            w, half = white[y], 0.5 * np.percentile(white[y], 95)
            up = np.flatnonzero((w[:-1] < half) & (w[1:] >= half))
            up = up[(up >= 36) & (blue[y, up - 36] > 60)]
            if not len(up):
                continue
            places = XS[up] + (half - w[up]) / (w[up + 1] - w[up]) * 0.25
            place = places[np.abs(places - here - speed).argmin()]
            if abs(place - here - speed) < 9:
                speed = 0.6 * speed + 0.4 * np.clip(place - here, -14, 14)
                here = found[y] = place
    return found


def strips(flat):
    """Picture 7: where the white strips between the black blocks are, on the rows that have these."""
    red = cv2.GaussianBlur(flat[..., 2].astype(np.float32), (0, 0), 5, sigmaY=0.01)
    found = np.full((200, 10), np.nan)
    for i in range(10):
        edge, side = 128 * (i // 2) + (66 if i % 2 == 0 else 96), 1 - 2 * (i % 2)
        here = 0.0
        for y in range(40, 104):
            first = max(0, int((edge + here - 20 + 80) * 4))
            step = np.diff(red[y, first:int((edge + here + 20 + 80) * 4)]) * side
            if len(step) < 20 or step.max() < 1:
                continue
            place = (first + int(step.argmax())) / 4 + 0.125 - 80 - edge
            if abs(place - here) < 8:
                here = found[y, i] = place
    middle = np.nanmedian(found[40:104], 1)
    smooth = [np.nanmedian(middle[max(0, i - 2):i + 3]) if 4 < i < 63 else np.nan for i in range(64)]
    return np.r_[np.full(40, np.nan), smooth, np.full(96, np.nan)]


def measure(job):
    cv2.setNumThreads(1)  # one process a frame
    picture, name, glass = job
    image = cv2.imread(name).astype(np.float32)
    v, _ = lay(image, picture, glass)
    rows = [sum(cm14.sample(image, cm14.seen(v, np.c_[XS, np.full(len(XS), line * 2 + part)])) for part in (0.4, 1, 1.6)) / 3
            for line in range(200)]
    flat = np.array(rows)
    return picture, left_edge(flat), strips(flat) if picture == 7 else None, flat


def main():
    frames = {picture: sorted(glob.glob(os.path.join(sys.argv[1], str(picture), "*.png"))) for picture in CORNERS}
    left, between, card = {}, [], {}
    with ProcessPoolExecutor() as pool:
        glass = np.median(list(pool.map(find_glass, frames[4][2::8])), 0)
        jobs = [(picture, name, glass) for picture, names in frames.items() for name in names[3::6]]
        for picture, edge, strip, flat in pool.map(measure, jobs):
            left.setdefault(picture, []).append(edge)
            between += [] if strip is None else [strip]
            card[picture] = cv2.resize(np.clip(flat, 0, 255).astype(np.uint8), (640, 250), interpolation=cv2.INTER_AREA)
    middle = {picture: np.nanmedian(edges, 0) for picture, edges in left.items()}
    shifts = {}
    for picture in (2, 3, 4, 5, 7):
        shift = middle[picture] - middle[1]
        shift -= np.nanmedian(shift[20:38])
        if picture == 7:
            shift[36:106] = np.nan
            shift = np.where(np.isnan(shift), np.nanmedian(between, 0), shift)
        shifts[picture] = shift
        print(f"{picture}: {len(left[picture])} frames, {np.nanmedian(np.nanstd(left[picture], 0)):.2f} pixel from one to the next")
    with open(os.path.join(HERE, "real.csv"), "w", encoding="utf-8") as out:
        out.write("line," + ",".join(f"picture {picture}" for picture in shifts) + "\n")
        for line in range(20, 196):
            values = ["" if np.isnan(s[line]) else f"{s[line] + 0:.1f}".replace("-0.0", "0.0") for s in shifts.values()]
            out.write(",".join([str(line), *values]) + "\n")
    six = cv2.imread(sorted(glob.glob(os.path.join(sys.argv[1], "6", "*.png")))[10])
    height, width = six.shape[:2]
    card[6] = cv2.resize(six[int(height * 0.1):int(height * 0.92), int(width * 0.12):int(width * 0.92)], (640, 250), interpolation=cv2.INTER_AREA)
    gap = np.zeros((250, 8, 3), np.uint8)
    card[8] = np.zeros_like(card[7])
    cv2.imwrite(os.path.join(HERE, "real.jpg"), np.vstack([np.hstack([card[a], gap, card[b]]) for a, b in ((1, 2), (3, 4), (5, 6), (7, 8))]),
                [cv2.IMWRITE_JPEG_QUALITY, 85])


if __name__ == "__main__":
    main()
