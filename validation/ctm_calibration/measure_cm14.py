#!/usr/bin/env python3
"""What photographs of a CM14 tell of its glass and of its beam.

    python3 measure_cm14.py [photo.jpg ...]

The photographs are of the "27 Color Palette Test" of the Arnold 5 Diagnostic ROM
(validation/plus_arnold5/arnold5.cpr), taken by hand by the owner of the monitor. Each is laid on
the same screen as bemu has it (cm14/screen.png, 640 x 200 with each line twice): that gives its
point of view, and what is left is the bulge of the tube. Needs numpy, scipy and OpenCV; about half a minute.

Coordinates are half-sizes of bemu's picture (768 x 272), as `Warp` of crates/bemu-crt has them:
a point (x, y) of the glass shows the flat picture's (x (1 + kx y^2), y (1 + ky x^2)).
"""
import json
import os
import sys
from concurrent.futures import ProcessPoolExecutor

import cv2
import numpy as np
from scipy.optimize import least_squares

HERE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "cm14")
# where the 640 x 200 picture's corners are on each photograph, by eye: a start for the fit
# (top left, top right, bottom right, bottom left; pixels of the photograph shrunk to 2000 across)
CORNERS = {
    "colours27_skyblue.jpg": [(706, 490), (1560, 522), (1508, 1068), (703, 1040)],
    "colours27_cyan.jpg": [(776, 505), (1628, 540), (1574, 1085), (768, 1043)],
    "colours27_purple.jpg": [(660, 462), (1530, 490), (1480, 1042), (662, 1020)],
    "colours27_red1.jpg": [(697, 458), (1552, 470), (1513, 1030), (703, 1015)],
    "colours27_red2.jpg": [(723, 476), (1590, 492), (1548, 1050), (729, 1033)],
    "colours27_magenta.jpg": [(690, 346), (1514, 361), (1480, 905), (697, 891)],
    "colours27_blue.jpg": [(735, 558), (1611, 580), (1562, 1130), (737, 1115)],
}
# the patches, in pixels of the 640 x 400 picture (each line twice)
COLUMNS = [(31 + 64 * i, 87 + 64 * i) for i in range(9)]
ROWS = [(64, 144), (192, 272), (320, 400)]
STARTS = (0.0, 0.05, 0.1)  # the bulges a fit starts from
BORDER = (0, 110, 0)  # of the test, as bemu shows it (blue, green, red)


def bulge(points, kx, ky):
    """Pixels of the picture to the glass (the inverse of `Warp::source`)."""
    x, y = (points[:, 0] - 320) / 384, (points[:, 1] - 200) / 272
    sx, sy = x.copy(), y.copy()
    for _ in range(4):
        sx, sy = x / (1 + kx * sy * sy), y / (1 + ky * sx * sx)
    return np.c_[sx, sy]


def project(v, glass):
    """The glass to the photograph: a homography (8), and the bow that a round glass seen from
    above or from the side gives to all its lines alike (2), which is not a bulge."""
    x, y = glass[:, 0], glass[:, 1]
    q = np.c_[x + v[9] * y * y, y + v[8] * x * x, np.ones(len(x))]
    q = q @ np.array([v[0:3], v[3:6], [v[6], v[7], 1]]).T
    return q[:, :2] / q[:, 2:]


def seen(v, points):
    return project(v, bulge(points, v[10], v[11]))


def sample(image, points):
    """The image at each point (in rows: OpenCV takes no more than 32767 in one)."""
    flat = points.reshape(-1, 2).astype(np.float32)
    rows = np.r_[flat, np.zeros((-len(flat) % 30000, 2), np.float32)].reshape(-1, 30000, 2)
    found = cv2.remap(image, rows[..., 0], rows[..., 1], cv2.INTER_LINEAR)
    return found.reshape(-1, *image.shape[2:])[:len(flat)].reshape(*points.shape[:-1], *image.shape[2:])


def contours(image, sigma, around):
    """How strong the edges are, whatever the colours, against those around: the same picture for
    the photograph and for bemu's screen, as the colours of the photograph cannot be trusted."""
    g = cv2.GaussianBlur(image, (0, 0), sigma)
    g = np.sqrt((cv2.Sobel(g, cv2.CV_32F, 1, 0) ** 2 + cv2.Sobel(g, cv2.CV_32F, 0, 1) ** 2).sum(2))
    mean = cv2.GaussianBlur(g, (0, 0), around)
    spread = np.sqrt(np.maximum(cv2.GaussianBlur(g * g, (0, 0), around) - mean * mean, 0))
    return np.clip((g - mean) / (spread + 0.15 * spread.mean() + 1e-3), -2, 4)


def fit_view(image, corners):
    """The point of view and the bulge, the 12 numbers `seen` takes, that lay the photograph on
    the screen as bemu has it, text included; and how alike they are (a correlation)."""
    pad = 20
    screen = cv2.imread(os.path.join(HERE, "screen.png")).astype(np.float32)
    screen = cv2.copyMakeBorder(screen, pad, pad, pad, pad, cv2.BORDER_CONSTANT, value=BORDER)
    zoom = np.linalg.norm(corners[1] - corners[0]) / 640
    levels = []  # from coarse to fine
    for sigma in (6, 3.5, 2, 1.5):
        wanted = contours(screen, sigma, 25)
        step = max(2, int(sigma * 1.2))
        y, x = np.mgrid[4:screen.shape[0] - 4:step, 4:screen.shape[1] - 4:step]
        points = np.c_[x.ravel() - pad, y.ravel() - pad].astype(float)
        levels.append((points, wanted[y, x].ravel(), contours(image, sigma * zoom, 25 * zoom)))
    square = np.array([(0, 0), (640, 0), (640, 400), (0, 400)], float)
    scale = np.array([1, 1, 300, 1, 1, 300, 0.003, 0.003, 0.01, 0.01, 0.01, 0.03])
    best = None
    for ky in STARTS:
        start = cv2.getPerspectiveTransform(bulge(square, 0.015, ky).astype(np.float32), corners)
        v = np.r_[start.ravel()[:8] / start[2, 2], 0, 0, 0.015, ky]
        for points, wanted, found in levels:
            v = least_squares(
                lambda u: np.r_[sample(found, seen(u * scale, points)) - wanted, u[8:10] * 0.3],
                v / scale, diff_step=1e-4, max_nfev=60).x * scale
        alike = np.corrcoef(sample(found, seen(v, points)), wanted)[0, 1]
        if best is None or alike > best[1]:
            best = (v, alike)
    return best


def fit_outline(image, v):
    """The end of the lit glass: centre (2), half-sizes (2), bulge (2), corners. None where the
    border is too dark for it."""
    light = cv2.GaussianBlur(image, (0, 0), 1.5).max(2)
    points = []
    for angle in np.linspace(0, 2 * np.pi, 240, endpoint=False):
        c, s = np.cos(angle), np.sin(angle)
        r = np.arange(0.8, 1.2, 0.002) / max(abs(c), abs(s))
        ray = np.c_[r * c, r * s]
        found = sample(light, project(v, ray))
        inside = np.median(found[:40])
        dark = np.flatnonzero(found < 0.45 * inside)
        if inside > 40 and len(dark) and dark[0] > 5:
            points.append(ray[dark[0]])
    if len(points) < 200:
        return None
    points = np.array(points)

    def distance(w):  # as Warp::source
        x, y = (points[:, 0] - w[0]) / w[2], (points[:, 1] - w[1]) / w[3]
        r = abs(w[6])
        qx = np.abs(x * (1 + w[4] * y * y)) - (1 - r)
        qy = np.abs(y * (1 + w[5] * x * x)) - (1 - r)
        return np.hypot(np.maximum(qx, 0), np.maximum(qy, 0)) + np.minimum(np.maximum(qx, qy), 0) - r

    return least_squares(distance, [0, 0, 1, 1, 0.04, 0.09, 0.12], loss="soft_l1", f_scale=0.005).x


def scan_lines(image, v, column, row):
    """How much the lines modulate the light of a patch: the amplitude over the mean, at one cycle
    a line, and the same away from it (the noise)."""
    srgb = image / 255
    light = np.where(srgb <= 0.04045, srgb / 12.92, ((srgb + 0.055) / 1.055) ** 2.4).astype(np.float32)
    (x0, x1), (y0, y1) = COLUMNS[column], ROWS[row]
    y = np.arange(y0 + 8, y1 - 8, 0.25)
    cycles = np.arange(0.2, 1.0, 0.01)  # a pixel of the 400: a line is two
    spectra = []
    for x in np.linspace(x0 + 6, x1 - 12, 12):
        p = sum(sample(light, seen(v, np.c_[np.full(len(y), x + dx), y])).sum(1)
                for dx in np.linspace(0, 6, 8))
        p = p / np.polyval(np.polyfit(y, p, 3), y) - 1
        window = np.hanning(len(p))
        spectra.append(np.abs(np.exp(-2j * np.pi * cycles[:, None] * y) @ (p * window)) / window.sum() * 2)
    spectrum = np.mean(spectra, 0)
    line = np.argmin(np.abs(cycles - 0.5))
    return spectrum[line - 2:line + 3].max(), np.median(spectrum)


def measure(name):
    cv2.setNumThreads(1)  # one process a photograph
    image = cv2.imread(os.path.join(HERE, name)).astype(np.float32)
    v, alike = fit_view(image, np.array(CORNERS[name], np.float32) * image.shape[1] / 2000)
    lines = {label: [round(float(a), 3) for a in scan_lines(image, v, c, r)] for label, c, r in [
        ("blue", 1, 0), ("red", 3, 0), ("magenta", 4, 0), ("white (grey)", 4, 1),
        ("bright green", 0, 2), ("bright yellow", 6, 2), ("bright white", 8, 2)]}
    return name, v, alike, fit_outline(image, v), lines


def main():
    names = [os.path.basename(name) for name in sys.argv[1:]] or sorted(CORNERS)
    with ProcessPoolExecutor(min(4, len(names))) as pool:
        measured = list(pool.map(measure, names))
    views, outlines, lines = {}, {}, {}
    for name, v, alike, outline, found in measured:
        views[name], lines[name] = v[10:12], found
        text = f"{name}: alike {alike:.2f} bulge {v[10]:.3f} {v[11]:.3f}"
        if outline is not None:
            outlines[name] = outline
            text += " | glass: centre %.3f %.3f half %.3f %.3f bulge %.3f %.3f corner %.3f" % tuple(outline)
        print(text)
    bulges = np.median(list(views.values()), 0)
    print("bulge, the middle one: %.3f %.3f" % tuple(bulges))
    result = {"bulge": [round(float(b), 4) for b in bulges],
              "bulges": {n: [round(float(b), 4) for b in v] for n, v in views.items()},
              "scan lines (modulation, noise)": lines}
    if outlines:
        glass = np.median(list(outlines.values()), 0)
        print("glass, the middle one: centre %.3f %.3f half %.3f %.3f bulge %.3f %.3f corner %.3f" % tuple(glass))
        result["glass (centre, half-sizes, bulge, corner)"] = [round(float(g), 4) for g in glass]
        result["glasses"] = {n: [round(float(g), 4) for g in o] for n, o in outlines.items()}
    for name, found in lines.items():
        print(name, "lines:", ", ".join(f"{label} {a:.3f} ({noise:.3f})" for label, (a, noise) in found.items()))
    if not sys.argv[1:]:
        with open(os.path.join(HERE, "measures.json"), "w") as out:
            json.dump(result, out, indent=1)
            out.write("\n")


if __name__ == "__main__":
    main()
