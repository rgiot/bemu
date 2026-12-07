#!/usr/bin/env python3
"""Prepare the work directory used by the other tools (see _work.py).

  setup_shaker_work.py            bundles + tests.json + references of CRTC 0-4
  setup_shaker_work.py --no-refs  only the bundles (no network)

bundle/ (CRTC 0) and bundle_c1..4/ are validation/Shaker_CSL where each module's -0
script is the one of that CRTC, without its `csl_load` line: the suite chains the five
types through it, run_shaker_suite plays the -0 script, so each type is played alone
(and the five in parallel). The references are the site's AMSpiriT Lite screenshots.
"""
import concurrent.futures
import json
import re
import shutil
import sys
import urllib.request

from _work import CRTCS, REFS, REPO, SITE, TESTS, WORK, bundle, screens

REF_URL = SITE + "/images/amspirit/lite-1.15/{}.webp"


def make_bundles():
    source = REPO / "validation" / "Shaker_CSL"
    for crtc in CRTCS:
        target = bundle(crtc)
        shutil.rmtree(target, ignore_errors=True)
        # not the screenshots a run of the scripts may have left there
        shutil.copytree(source, target, ignore=shutil.ignore_patterns("*.png", "*.pdf"))
        for module in "ABCDE":
            directory = target / f"MODULE_{module}"
            script = directory / f"SHAKER-{module}-{crtc}.CSL"
            if not script.exists():
                continue
            lines = script.read_text(encoding="latin-1").splitlines()
            kept = [line for line in lines if not re.match(r"\s*csl_load", line)]
            (directory / f"SHAKER-{module}-0.CSL").write_text("\n".join(kept) + "\n", encoding="latin-1")
    print("bundles:", ", ".join(bundle(crtc).name for crtc in CRTCS))


def fetch(name):
    """The reference `name`, if the site has it: whether it is missing there."""
    try:
        with urllib.request.urlopen(REF_URL.format(name), timeout=30) as answer:
            data = answer.read()
    except Exception as error:  # network: tried again next time
        print("  no", name, error)
        return False
    if data[:4] != b"RIFF":  # the site answers its HTML page for a missing picture
        return True
    (REFS / f"{name}.webp").write_bytes(data)
    return False


def fetch_refs():
    REFS.mkdir(parents=True, exist_ok=True)
    try:
        with urllib.request.urlopen(SITE + "/api/tests", timeout=30) as answer:
            TESTS.write_bytes(answer.read())
    except Exception as error:
        if not TESTS.exists():
            raise
        print("the site's list of tests was not refreshed:", error)
    # what an earlier version saved for a missing picture
    for path in REFS.glob("*.webp"):
        with open(path, "rb") as file:
            if file.read(4) != b"RIFF":
                path.unlink()
    missing_list = REFS / "missing.txt"
    missing = set(missing_list.read_text().split()) if missing_list.exists() else set()
    wanted = [name for test in json.loads(TESTS.read_text()) for name, *_ in screens(test)
              if name not in missing and not (REFS / f"{name}.webp").exists()]
    if wanted:
        print(f"fetching {len(wanted)} references", flush=True)
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            missing |= {name for name, absent in zip(wanted, pool.map(fetch, wanted)) if absent}
        missing_list.write_text("\n".join(sorted(missing)) + "\n")
    print(f"{len(list(REFS.glob('*.webp')))} references in {REFS}")


if __name__ == "__main__":
    WORK.mkdir(parents=True, exist_ok=True)
    make_bundles()
    if "--no-refs" not in sys.argv:
        fetch_refs()
