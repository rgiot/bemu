#!/usr/bin/env python3
"""Measures a CTM on bursts filmed of the calibration screens (make_ctmcal.py), for bemu's model.

    python3 measure_ctm.py krusty2 [--cache DIR] [--gamma G] [--sheets DIR]

Needs numpy and OpenCV (cv2). The folder holds one short video per screen (a camera's burst or
"4K photo" mode: 30 frames in a second, each exposed 1/125 s) and `screens.txt`, which names the
screen each file shows:

    P1010002.MP4 dark palette1
    P1010012.MP4 dark colour26

(series: any name, each series is measured alone; screens: palette1 palette2 stripes pairs grid
border colourN instructions).

Why bursts: a frame exposed less than the tube's 20 ms shows a part of the picture only, but a
camera's rolling shutter goes down the sensor about as fast as the beam goes down the tube, so
that each point of the screen is, in some frames of the 30, exposed from before the beam passes to
several ms after it: all of its light. The light of a point is the mean of its three brightest
frames (the phosphors give 99 % of theirs in 3 ms, the exposure is 8: see `decay`).

What it prints, and writes as JSON next to the videos (`measures.json`):
  tone       the camera's tone curve, as an exponent, from the room's light: the white screen lit
             is the white screen in the dark plus a black screen lit (needs a lit and a dark series)
  colours    the 27 colours, as the light of each gun relative to the full one
  levels     the light of a gun at half level, and the exponent it gives for the tube
  white      the tube's white as the camera sees it (its white balance in it)
  falloff    the white screen from its centre to its edges
  glow       the light in the black of the border screen against its white
  decay      how fast the light of each phosphor goes once the beam has passed
"""

import argparse
import json
import sys
from pathlib import Path

import cv2
import numpy as np

SCALE = 4  # the pictures are shrunk by this, in linear light
CPC_FRAME_MS = 19.968
HALF_LEVEL = 0.42  # the Gate Array's half level, of the full one's voltage (bemu's table)


def levels(colour):
    """R, G, B of a firmware colour, each 0, 1 (half) or 2 (full): as make_ctmcal.py."""
    return colour // 3 % 3, colour // 9, colour % 3


def palette_colours(screen):
    """The colours of the 16 patches of a palette screen, row by row: as make_ctmcal.py."""
    colours = list(range(1, 13)) if screen == "palette1" else list(range(14, 26))
    inks = [0, 26, 13] + colours
    return [inks[i] for i in [1, 3, 4, 2, 5, 6, 7, 8, 9, 10, 11, 12, 2, 13, 14, 1]]


def patch_centre(i):
    """Centre of patch `i` in the 640 x 200 picture, as fractions of its width and height."""
    row, col = divmod(i, 4)
    return (col * 20 + 10) / 80, (16 + row * 46 + 4 + 19) / 200


class Folder:
    def __init__(self, folder, cache):
        self.folder, self.cache = Path(folder), Path(cache) if cache else None
        self.screens = {}  # (series, screen) -> file
        listing = self.folder / "screens.txt"
        if not listing.exists():
            sys.exit(f"{listing} is missing: one line per video, `file series screen`")
        for line in listing.read_text().splitlines():
            parts = line.split("#")[0].split()
            if len(parts) == 3:
                self.screens[(parts[1], parts[2])] = parts[0]
        self.series = sorted({series for series, _ in self.screens})

    def has(self, series, screen):
        return (series, screen) in self.screens

    def encoded(self, series, screen):
        """The video's frames as the camera wrote them, shrunk (n, h, w, 3) RGB bytes: cached."""
        name = self.screens[(series, screen)]
        cached = self.cache / f"{Path(name).stem}.npy" if self.cache else None
        if cached and cached.exists():
            return np.load(cached)
        capture = cv2.VideoCapture(str(self.folder / name))
        out = []
        while True:
            ok, bgr = capture.read()
            if not ok:
                break
            out.append(bgr[..., ::-1].copy())
        if not out:
            sys.exit(f"{name}: no frame could be read")
        full = np.stack(out)
        if cached:
            cached.parent.mkdir(parents=True, exist_ok=True)
            # full size is 30 x 25 MB: keep the three brightest frames of each point instead,
            # which is all `light` needs, and a small copy of every frame for `decay`
            np.save(cached, top3(full))
            np.save(cached.with_suffix(".small.npy"), small(full))
            return np.load(cached)
        return top3(full)

    def light(self, series, screen, gamma):
        """The light of each point of the screen (h, w, 3), linear: see the module's doc."""
        top = self.encoded(series, screen)
        linear = ((top / 255.0) ** gamma).mean(0).astype(np.float32)
        h, w = linear.shape[:2]
        return cv2.resize(linear, (w // SCALE, h // SCALE), interpolation=cv2.INTER_AREA)

    def small_frames(self, series, screen):
        """Every frame, 8 times smaller, as written by the camera: (n, h, w, 3) RGB bytes."""
        name = self.screens[(series, screen)]
        cached = self.cache / f"{Path(name).stem}.small.npy" if self.cache else None
        if cached and not cached.exists():
            self.encoded(series, screen)
        if cached:
            return np.load(cached)
        capture = cv2.VideoCapture(str(self.folder / name))
        out = []
        while True:
            ok, bgr = capture.read()
            if not ok:
                break
            out.append(bgr[..., ::-1].copy())
        return small(np.stack(out))


def top3(full):
    """The three brightest values of each point and channel over the frames: (3, h, w, 3)."""
    return np.partition(full, len(full) - 3, axis=0)[-3:]


def small(full):
    return np.stack([cv2.resize(f, (f.shape[1] // 8, f.shape[0] // 8), interpolation=cv2.INTER_AREA) for f in full])


def luma(picture):
    return picture @ np.array([0.299, 0.587, 0.114], dtype=np.float32)


def blobs(mask, least):
    """Centroids and areas of the connected parts of `mask` of at least `least` points."""
    count, _, stats, centroids = cv2.connectedComponentsWithStats(mask.astype(np.uint8), connectivity=8)
    return [(centroids[i], stats[i, cv2.CC_STAT_AREA]) for i in range(1, count) if stats[i, cv2.CC_STAT_AREA] >= least]


def palette_patches(picture):
    """Where the 16 patches are, and the light of each: the two whites are the brightest blobs,
    the others are looked for on the lattice they give, then a homography places all of them."""
    y = luma(picture)
    least = picture.min(axis=2)  # a white is bright in the three channels
    whites = blobs(least > 0.5 * np.percentile(least, 99.9), 2000)
    if len(whites) < 2:
        raise ValueError("the two white patches were not found")
    # the whites are in opposite corners: the two furthest apart (a pale colour is bright too)
    whites = max(((a, b) for a in whites for b in whites), key=lambda pair: np.hypot(*(pair[0][0] - pair[1][0])))
    (tl, _), (br, _) = sorted(whites, key=lambda b: b[0][0] + b[0][1])
    step = (br - tl) / 3
    found = {0: tl, 15: br}
    size = whites[0][1]
    # the dimmer the threshold, the more patches stand out, until the glow joins them
    for share in (0.3, 0.15, 0.08, 0.04, 0.02):
        for centre, area in blobs(y > share * y.max(), 200):
            col, row = (centre - tl) / step
            near = abs(col - round(col)) < 0.25 and abs(row - round(row)) < 0.25
            if near and 0.4 * size < area < 1.6 * size and 0 <= round(col) < 4 and 0 <= round(row) < 4:
                found.setdefault(int(round(row)) * 4 + int(round(col)), centre)
    if len(found) < 8:
        raise ValueError(f"only {len(found)} patches were found")
    source = np.array([patch_centre(i) for i in found], dtype=np.float32)
    target = np.array([found[i] for i in found], dtype=np.float32)
    homography, _ = cv2.findHomography(source, target, 0)
    half = np.array([0.06, 0.06])  # of the picture: a patch is 0.2 x 0.19
    lights, quads = [], []
    for i in range(16):
        centre = np.array(patch_centre(i))
        corners = np.array([centre + half * s for s in ((-1, -1), (1, -1), (1, 1), (-1, 1))], dtype=np.float32)
        quad = cv2.perspectiveTransform(corners[None], homography)[0]
        mask = np.zeros(y.shape, np.uint8)
        cv2.fillConvexPoly(mask, quad.astype(np.int32), 1)
        lights.append(np.median(picture[mask > 0], axis=0))
        quads.append(quad)
    # the black between the patches: the points of the four crossings at the picture's middle
    between = []
    for cx, cy in ((0.25, 0.39), (0.5, 0.39), (0.75, 0.39), (0.25, 0.62), (0.5, 0.62), (0.75, 0.62)):
        p = cv2.perspectiveTransform(np.array([[[cx, cy]]], dtype=np.float32), homography)[0, 0].astype(int)
        between.append(np.median(picture[p[1] - 2 : p[1] + 3, p[0] - 2 : p[0] + 3].reshape(-1, 3), axis=0))
    return np.array(lights), np.median(between, axis=0), quads


def colour_table(folder, series, gamma, sheets=None):
    """The 27 colours as the camera's linear RGB, the black's taken off, white = what it is."""
    table = {}
    for screen in ("palette1", "palette2"):
        if not folder.has(series, screen):
            continue
        picture = folder.light(series, screen, gamma)
        lights, black, quads = palette_patches(picture)
        whites = []
        for colour, light in zip(palette_colours(screen), lights):
            table.setdefault(colour, []).append(light - black)
            if colour == 26:
                whites.append(light - black)
        table.setdefault(0, []).append(black * 0)
        if sheets:
            shown = np.clip(picture ** (1 / 2.2) * 255 * 1.5, 0, 255).astype(np.uint8)[..., ::-1].copy()
            for quad in quads:
                cv2.polylines(shown, [quad.astype(np.int32)], True, (0, 255, 255), 1)
            cv2.imwrite(str(Path(sheets) / f"{series}-{screen}.jpg"), shown)
    return {colour: np.mean(values, axis=0) for colour, values in table.items()}


CLIPPED = 0.004  # under this a channel may have been cut at 0 by the camera


def unmix(table):
    """The light of each gun for each colour, the full guns' being 1, and the camera's matrix.

    Each of the camera's channels sees the three phosphors, blended with the mask around them
    (its pixels are much larger than a triad), and the camera then makes the colours more vivid:
    a channel is its own light less a share of the others', cut at 0. So the pure red has no
    green or blue at all in the camera, and the white's blue is less than the pure blue's. The
    matrix (camera = matrix @ guns) is fitted on the eight colours whose guns are full or off,
    leaving out the values that were cut; a colour's guns are then solved from the channels
    that were not cut, the guns that are off being known."""
    corners = [c for c in table if all(level != 1 for level in levels(c)) and c != 0]
    if len(corners) < 7:
        return None, None, None
    matrix = np.zeros((3, 3))
    errors = []
    for channel in range(3):
        rows = [(np.array(levels(c)) / 2, table[c][channel]) for c in corners if table[c][channel] > CLIPPED]
        guns_on = np.array([r[0] for r in rows])
        values = np.array([r[1] for r in rows])
        matrix[channel], *_ = np.linalg.lstsq(guns_on, values, rcond=None)
        errors.extend((guns_on @ matrix[channel] - values) / table[26][channel])
    guns = {}
    for colour, light in table.items():
        on = [gun for gun, level in enumerate(levels(colour)) if level > 0]
        seen = [channel for channel in range(3) if light[channel] > CLIPPED]
        solved = np.zeros(3)
        if on and len(seen) >= len(on):
            solved[on], *_ = np.linalg.lstsq(matrix[np.ix_(seen, on)], light[seen], rcond=None)
        guns[colour] = solved
    return guns, matrix, float(np.sqrt(np.mean(np.square(errors))))


def stripes_half(folder, series, gamma):
    """The 8-dot stripes' and the alternate lines' mean light against the solid white's: 0.5."""
    if not folder.has(series, "stripes"):
        return None
    y = luma(folder.light(series, "stripes", gamma))
    rows = y[:, y.shape[1] * 2 // 5 : y.shape[1] * 3 // 5].mean(1)
    lit = rows > 0.08 * rows.max()
    bands, start = [], None
    for i, on in enumerate(np.append(lit, False)):
        if on and start is None:
            start = i
        elif not on and start is not None:
            if i - start >= 8:
                bands.append((start, i))
            start = None
    if len(bands) < 7:
        return None
    bands = bands[-7:]  # the text line is above them
    width = y.shape[1]
    lit_columns = np.where(y[bands[0][0] : bands[0][1]].mean(0) > 0.5 * y[bands[0][0] : bands[0][1]].mean(0).max())[0]
    left, right = lit_columns[0], lit_columns[-1]
    inner = slice(left + (right - left) // 6, right - (right - left) // 6)
    means = [float(y[a + (b - a) // 4 : b - (b - a) // 4, inner].mean()) for a, b in bands]
    del width
    return {name: m / means[0] for name, m in zip(("1 dot", "2 dots", "4 dots", "8 dots", "lines", "checkerboard"), means[1:])}


def room_light_gamma(folder, lit, dark):
    """The exponent that undoes the camera's tone curve, from the room's light: with the lamp
    on, the glass sends back the same light whatever the tube shows, so the white screen lit is
    the white screen in the dark plus what a black screen shows lit, once the three are linear:
    lit^g = dark^g + room^g, solved for g at places of the screen (the median is returned, with
    the quartiles). The black screen is the darker of the instructions' and the grid's."""
    needed = [(lit, "colour26"), (dark, "colour26")]
    blacks = [screen for screen in ("instructions", "grid", "colour0") if folder.has(lit, screen)]
    if not all(folder.has(*n) for n in needed) or not blacks:
        return None
    white_lit, white_dark = (folder.light(series, "colour26", 1.0) for series in (lit, dark))
    room = np.min([folder.light(lit, screen, 1.0) for screen in blacks], axis=0)
    box_lit, box_dark = screen_box(white_lit), screen_box(white_dark)

    def at(picture, box, u, v):
        x0, y0, x1, y1 = box
        px, py = int((x0 + x1) / 2 + u * (x1 - x0) / 2), int((y0 + y1) / 2 + v * (y1 - y0) / 2)
        return np.median(picture[py - 6 : py + 7, px - 6 : px + 7].reshape(-1, 3), axis=0)

    found = []
    for u in np.linspace(-0.7, 0.7, 9):
        for v in np.linspace(-0.6, 0.7, 9):
            a, b, c = at(white_lit, box_lit, u, v), at(white_dark, box_dark, u, v), at(room, box_lit, u, v)
            for channel in range(3):
                # the room's light must be seen, and not be a letter or a line of the black screen
                if not (0.05 < c[channel] < 0.6 * b[channel] and a[channel] > b[channel]):
                    continue
                low, high = 0.3, 6.0
                value = lambda g: a[channel] ** g - b[channel] ** g - c[channel] ** g
                if value(low) * value(high) > 0:
                    continue
                for _ in range(40):
                    mid = (low + high) / 2
                    low, high = (mid, high) if value(low) * value(mid) > 0 else (low, mid)
                found.append(low)
    if len(found) < 20:
        return None
    return [float(np.percentile(found, q)) for q in (50, 25, 75)]


def screen_box(picture):
    """The lit screen's box (x0, y0, x1, y1) in a full-colour picture."""
    y = luma(picture)
    mask = y > 0.25 * np.percentile(y, 99)
    (centre, _), = sorted(blobs(mask, 1000), key=lambda b: -b[1])[:1]
    columns = np.where(mask[int(centre[1])])[0]
    rows = np.where(mask[:, int(centre[0])])[0]
    return columns[0], rows[0], columns[-1], rows[-1]


def falloff(picture):
    """The white screen's light at places of the tube, the centre's being 1. x, y in [-1, 1] of
    the lit glass (the border included)."""
    y = luma(picture)
    x0, y0, x1, y1 = screen_box(picture)
    cx, cy, hx, hy = (x0 + x1) / 2, (y0 + y1) / 2, (x1 - x0) / 2, (y1 - y0) / 2

    def at(u, v):
        px, py = int(cx + u * hx), int(cy + v * hy)
        return float(np.median(y[py - 4 : py + 5, px - 4 : px + 5]))

    centre = at(0, 0)
    points = {}
    for name, places in (
        ("half way to the sides", [(-0.5, 0), (0.5, 0)]),
        ("half way up and down", [(0, -0.5), (0, 0.5)]),
        ("sides, at 0.85", [(-0.85, 0), (0.85, 0)]),
        ("top and bottom, at 0.85", [(0, -0.85), (0, 0.85)]),
        ("corners, at 0.8 x 0.8", [(-0.8, -0.8), (0.8, -0.8), (-0.8, 0.8), (0.8, 0.8)]),
    ):
        points[name] = [round(at(u, v) / centre, 3) for u, v in places]
    # 1 - k r²: least squares over a grid of the inner 0.85
    us = np.linspace(-0.85, 0.85, 15)
    samples = [(u * u + v * v, at(u, v) / centre) for u in us for v in us if u * u + v * v <= 1.3]
    r2, light = np.array(samples).T
    k = float(np.sum(r2 * (1 - light)) / np.sum(r2 * r2))
    return points, k


def glow(folder, series, gamma):
    """The light of the black against the white's, on the border screen (a white border around a
    black picture) and on the black screen against the white screen."""
    out = {}
    if folder.has(series, "border"):
        picture = folder.light(series, "border", gamma)
        y = luma(picture)
        mask = y > 0.3 * np.percentile(y, 99.5)
        columns = np.where(mask.any(0))[0]
        rows = np.where(mask.any(1))[0]
        x0, x1, y0, y1 = columns[0], columns[-1], rows[0], rows[-1]
        cx, cy = (x0 + x1) // 2, (y0 + y1) // 2
        row = y[cy + (y1 - y0) // 8]  # under the cross
        white = float(np.median(y[mask]))
        # the black picture's edges on that row: where the light falls under half the white's
        bright = np.where(row > 0.5 * white)[0]
        gap = np.argmax(np.diff(bright))  # the widest dark run between whites: the picture
        left, right = bright[gap] + 1, bright[gap + 1] - 1
        width = right - left
        out["border screen: black / white"] = {
            f"{share:.0%} of the picture's width from its edge": round(float(np.median(row[left + int(width * share) - 2 : left + int(width * share) + 3])) / white, 4)
            for share in (0.01, 0.02, 0.05, 0.1, 0.25, 0.5)
        }
        out["border screen: white (camera RGB)"] = [round(float(v), 4) for v in np.median(picture[mask], axis=0)]
    # a gun at half level against the full one, on the whole screens of the two
    for name, half, full, channel in (("red", 3, 6, 0), ("green", 9, 18, 1), ("blue", 1, 2, 2)):
        if folder.has(series, f"colour{half}") and folder.has(series, f"colour{full}"):
            full_picture = folder.light(series, f"colour{full}", gamma)
            half_picture = folder.light(series, f"colour{half}", gamma)
            x0, y0, x1, y1 = screen_box(full_picture)
            cx, cy, hx, hy = (x0 + x1) // 2, (y0 + y1) // 2, (x1 - x0) // 8, (y1 - y0) // 8
            box = (slice(cy - hy, cy + hy), slice(cx - hx, cx + hx))
            ratio = float(np.median(half_picture[box][..., channel]) / np.median(full_picture[box][..., channel]))
            out[f"whole screens: {name} half / full"] = {"light": round(ratio, 4), "exponent": round(float(np.log(ratio) / np.log(HALF_LEVEL)), 2)}
    return out


def decay(folder, series, gamma):
    """How the light of a phosphor goes once the beam has passed, from a full-colour screen.

    A point's value in frame k is its light times R(d), d being the time between the beam's
    passage and the end of that row's exposure: R rises as the light given since the passage
    (the cumulated decay), stays at 1 and, 8 ms later, falls as what was given before the
    exposure began. d goes on by the camera's frame time modulo the tube's from a frame to the
    next and changes down the picture by the difference of the two scans; both are fitted. What
    is returned is the share of the light still to come 0.1, 0.2... ms after the passage, as read
    on R's fall."""
    out = {}
    for name, colour, channel in (("red", 6, 0), ("green", 18, 1), ("blue", 2, 2)):
        if not folder.has(series, f"colour{colour}"):
            continue
        all_frames = (folder.small_frames(series, f"colour{colour}") / 255.0) ** gamma
        width = all_frames.shape[2]
        strip = all_frames[:, :, width * 9 // 20 : width * 11 // 20, channel].mean(2)
        lit = np.where(strip.max(0) > 0.3 * strip.max())[0]
        strip = strip[:, lit[0] + 8 : lit[-1] - 8]
        bins = 200
        best = None
        for slope in np.arange(-0.024, -0.004, 0.0005):
            for step in np.arange(13.30, 13.50, 0.004):
                d = (np.arange(len(strip))[:, None] * step - slope * np.arange(strip.shape[1])[None, :]) % CPC_FRAME_MS
                index = (d / CPC_FRAME_MS * bins).astype(int) % bins
                light = np.sort(strip, 0)[-3:].mean(0)
                share = strip / light
                count = np.bincount(index.ravel(), minlength=bins)
                response = np.where(count > 0, np.bincount(index.ravel(), share.ravel(), bins) / np.maximum(count, 1), np.nan)
                error = float(np.nanmean((share - response[index]) ** 2))
                if best is None or error < best[0]:
                    best = (error, response)
        error, response = best
        # the fall: the first bin under 0.9 after a run of bins above 0.97
        fall = None
        for i in range(bins):
            window = [response[(i - j) % bins] for j in range(1, 6)]
            if response[i] < 0.9 and all(w > 0.97 for w in window if not np.isnan(w)) and not all(np.isnan(w) for w in window):
                fall = i
                break
        if fall is None or error > 0.0004:
            out[name] = {"fit": "poor", "rms": round(error**0.5, 4)}
            continue
        step_ms = CPC_FRAME_MS / bins
        left = {f"{(j + 1) * step_ms:.1f} ms": round(float(response[(fall + j) % bins]), 3) for j in (0, 1, 2, 4, 6, 9, 14, 19, 29) if not np.isnan(response[(fall + j) % bins])}
        out[name] = {"rms": round(error**0.5, 4), "light still to come after": left}
    return out


def measure(folder, series, gamma, sheets):
    report = {}
    table = colour_table(folder, series, gamma, sheets)
    guns, matrix, error = unmix(table)
    if guns:
        white = table[26]
        report["white (camera RGB, green = 1)"] = [round(float(v / white[1]), 3) for v in white]
        report["primaries in the camera (rows: its R, G, B; columns: the red, green, blue guns)"] = [[round(float(v), 4) for v in row] for row in matrix / matrix.max()]
        report["lights do not add up by (rms, of the white)"] = round(error, 4)
        report["colours (light of each gun, full = 1)"] = {str(c): [round(float(v), 3) for v in guns[c]] for c in sorted(guns)}
        halves = [[], [], []]
        for colour, light in guns.items():
            for gun, level in enumerate(levels(colour)):
                if level == 1 and light[gun] > 0:
                    halves[gun].append(float(light[gun]))
        report["half level (light, full = 1)"] = {
            name: {"median": round(float(np.median(h)), 4), "min": round(min(h), 4), "max": round(max(h), 4), "exponent": round(float(np.log(np.median(h)) / np.log(HALF_LEVEL)), 2)}
            for name, h in zip(("red", "green", "blue"), halves)
            if h
        }
        if 13 in table:
            ratio = table[13] / table[26]
            report["grey 13 / white 26 (camera RGB)"] = [round(float(v), 4) for v in ratio]
            report["grey 13 / white 26: exponent"] = round(float(np.log(np.mean(ratio)) / np.log(HALF_LEVEL)), 2)
    half = stripes_half(folder, series, gamma)
    if half:
        report["stripes / solid white"] = {k: round(v, 3) for k, v in half.items()}
    if folder.has(series, "colour26"):
        points, k = falloff(folder.light(series, "colour26", gamma))
        report["white screen, centre = 1"] = points
        report["white screen: 1 - k r², k"] = round(k, 3)
    report.update(glow(folder, series, gamma))
    report["decay"] = decay(folder, series, gamma)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("folder")
    parser.add_argument("--cache", help="where to keep what is read of the videos (they are slow to decode)")
    parser.add_argument("--gamma", type=float, help="the exponent undoing the camera's tone curve (default: fitted)")
    parser.add_argument("--lit", default="lit", help="the series taken with the room's light on (for the tone curve)")
    parser.add_argument("--dark", default="dark", help="the series taken in the dark")
    parser.add_argument("--sheets", help="a folder for pictures of what was measured where")
    args = parser.parse_args()
    folder = Folder(args.folder, args.cache)
    if args.sheets:
        Path(args.sheets).mkdir(parents=True, exist_ok=True)
    report = {}
    gamma = args.gamma
    if gamma is None:
        fitted = room_light_gamma(folder, args.lit, args.dark) if {args.lit, args.dark} <= set(folder.series) else None
        if fitted is None:
            gamma = 2.2
            report["tone"] = {"exponent": gamma, "from": "assumed: no white screen lit and in the dark, and no black screen lit, to fit it"}
        else:
            gamma = round(fitted[0], 2)
            report["tone"] = {"exponent": gamma, "from": "the room's light", "quartiles": [round(fitted[1], 2), round(fitted[2], 2)]}
    else:
        report["tone"] = {"exponent": gamma, "from": "given"}
    for series in folder.series:
        report[series] = measure(folder, series, gamma, args.sheets)
    text = json.dumps(report, indent=1, ensure_ascii=False)
    (folder.folder / "measures.json").write_text(text + "\n")
    print(text)


if __name__ == "__main__":
    main()
