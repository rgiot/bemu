#!/usr/bin/env python3
"""Compare the Shaker screens of the working tree with the references, on every CRTC type.

    ./shaker_report.py                              build, play modules A B C D on CRTC 0-4, write the page
    ./shaker_report.py --modules A --crtcs 1 2      play some of them again, keep the others
    ./shaker_report.py --results DIR                the page of an earlier run, play nothing

Writes $SHAKER_WORK/report/index.html (--out), a page like shaker.logonsystem.eu/tests with
bemu next to the site's references (real CPC photos and emulators, loaded from the site). A
screen is flagged when more than --threshold percent of its blocks differ from AMSpiriT Lite
(shaker_compare.py's metric), and as a local difference when fewer do but --patch of them touch.
"""
import argparse
import concurrent.futures
import json
import pathlib
import re
import shutil

import numpy as np
from PIL import Image

from _work import CRTCS, REFS, SITE, TESTS, WORK, one_per_line, screens
from shaker_compare import patch, scores
from shaker_test import RUNNER, play, runner_for, setup

HERE = pathlib.Path(__file__).resolve().parent


def run(modules, crtcs):
    """The working tree plays `modules` on `crtcs`: the results directory.

    The page's own directory, which comparisons between versions (shaker_test.py) never empty:
    only the parts played again are replaced, all together at the end, so that the page of the
    previous run keeps its pictures meanwhile.
    """
    setup()
    built = runner_for(None, False)
    directory, staging = WORK / "results", WORK / "results.new"
    shutil.rmtree(staging, ignore_errors=True)
    staging.mkdir(parents=True)
    shutil.copy2(built / RUNNER, staging / RUNNER)
    parts = [(module, crtc) for crtc in crtcs for module in modules]
    print(f"playing {len(parts)} module runs", flush=True)
    with concurrent.futures.ThreadPoolExecutor() as pool:
        futures = {pool.submit(play, staging, *part): part for part in parts}
        for done, future in enumerate(concurrent.futures.as_completed(futures), 1):
            future.result()
            module, crtc = futures[future]
            print(f"  [{done}/{len(parts)}] module {module} CRTC {crtc} played", flush=True)
    for module, crtc in parts:
        source, target = staging / f"crtc{crtc}", directory / f"crtc{crtc}"
        target.mkdir(parents=True, exist_ok=True)
        shutil.rmtree(target / module, ignore_errors=True)
        for name in (module, f"{module}.log", f"{module}.done"):
            (source / name).replace(target / name)
    shutil.rmtree(staging)
    return directory


def collect(results):
    """What the page shows."""
    captures = {path.stem: path for path in sorted(results.rglob("*_CRTC*.png"))}
    best = {}
    for crtc in CRTCS:
        best.update(scores(results, str(crtc)))
    # what was played: its screens without a capture are missing, the others not run
    played = {(p.name, int(p.parent.name[4:])) for p in results.glob("crtc[0-4]/[A-E]")}
    if not played:  # a run_shaker_suite output of its own
        played = {(name[0], int(re.search(r"_CRTC(\d)", name)[1])) for name in captures}
    failures = [f"{log.parent.name}: {line}" for log in sorted(results.rglob("*.log"))
                if log.name != "progress.log"
                for line in log.read_text(errors="replace").splitlines()
                if re.match(r"\[[A-E]\] +(FAILED|PANICKED)", line)]

    def area(capture, reference, offset):
        ours = one_per_line(np.array(Image.open(capture).convert("RGB")).astype(int))
        theirs = np.array(Image.open(reference).convert("RGB")).astype(int)[0::2]
        return patch(ours, theirs, offset)

    def shot(name):
        capture = captures.get(best[name][1] if name in best else name)
        reference = REFS / f"{name}.webp"
        return {"name": name,
                "ours": capture.resolve().as_uri() if capture else None,
                "score": round(best[name][0] * 100, 1) if name in best else None,
                "offset": best[name][2] if name in best else 0,
                "patch": area(capture, reference, best[name][2]) if name in best and reference.exists() else None,
                "ref": reference.resolve().as_uri() if reference.exists() else None}

    tests, known = {}, set()
    for test in json.loads(TESTS.read_text()):
        rows = {}
        for name, crtc, sub in screens(test):
            known.add(name)
            label = (sub["subfolder"] + "/" if sub.get("subfolder") else "") + sub["subTest"]
            row = rows.setdefault(label, {"label": label, "hex": sub.get("hex", ""), "crtc": {}})
            row["crtc"][crtc] = dict(shot(name), played=(test["id"][0], crtc) in played)
        tests[test["id"]] = {"id": test["id"], "name": test["name"], "desc": test.get("desc", ""), "rows": rows}
    # captures the site does not list (module E, unknown SSM codes)
    for name in captures:
        base = re.sub(r"_\d+$", "", name)
        if base in known or name in known:
            continue
        identifier, crtc, label = re.match(r"(.+?)_CRTC(\d)_(.*)", name).groups()
        test = tests.setdefault(identifier, {"id": identifier, "name": "(not on the site)", "desc": "", "rows": {}})
        row = test["rows"].setdefault(label, {"label": label, "hex": "", "crtc": {}})
        row["crtc"][int(crtc)] = dict(shot(name), played=True)
    ordered = sorted(tests.values(), key=lambda t: t["id"])
    for test in ordered:
        test["rows"] = [test["rows"][label] for label in sorted(test["rows"])]
    return {"site": SITE, "tests": ordered, "failures": failures}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--modules", nargs="+", default=["A", "B", "C", "D"])
    parser.add_argument("--crtcs", nargs="+", type=int, default=list(CRTCS))
    parser.add_argument("--results", type=pathlib.Path)
    parser.add_argument("--threshold", type=float, default=1.0, help="percent of differing blocks (default 1)")
    parser.add_argument("--patch", type=int, default=8,
                        help="touching 8x4 blocks that make a local difference (default 8)")
    parser.add_argument("--out", type=pathlib.Path, default=WORK / "report")
    args = parser.parse_args()

    data = collect(args.results or run(args.modules, args.crtcs))
    data["threshold"] = args.threshold
    data["patch"] = args.patch
    page = (HERE / "shaker_report.html").read_text(encoding="utf-8")
    args.out.mkdir(parents=True, exist_ok=True)
    report = args.out / "index.html"
    report.write_text(page.replace("/*DATA*/null", json.dumps(data).replace("</", "<\\/")), encoding="utf-8")

    shots = [shot for test in data["tests"] for row in test["rows"] for shot in row["crtc"].values()]
    differ = sum(1 for s in shots if s["score"] is not None and s["score"] > args.threshold)
    local = sum(1 for s in shots if s["score"] is not None and s["score"] <= args.threshold
                and (s["patch"] or 0) >= args.patch)
    missing = sum(1 for s in shots if s["played"] and not s["ours"])
    for failure in data["failures"]:
        print("FAILED", failure)
    print(f"{sum(1 for s in shots if s['score'] is not None)} compared, {differ} differ, {local} differ locally, "
          f"{missing} not captured: {report}")


if __name__ == "__main__":
    main()
