#!/usr/bin/env python3
"""Assemble bemu's web site (GitHub Pages) in one folder.

    python3 tools/build_site.py --pkg bemu-web/pkg --out _site

The folder holds site/ (the page, its scripts and site/catalog.json), the web library (the
`pkg` that bemu-web/build.sh makes), the screenshots the first two tabs show, and the validation
files the catalog names, at their paths in the repository (the page fetches them there). The
commit it is made from is shown at the top of the page, so that a report says which bemu ran.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCREENSHOTS = ["hbl.webp", "batman-dots.jpg", "oc4-last.jpg", "madness.jpg", "eerie.jpg", "symbos.jpg", "overlay.jpg"]
# the Android app's, for its tab
ANDROID = "android"
KINDS = {"csl", "disc", "tape", "snapshot", "cartridge"}


def catalog_files(catalog):
    """The repository's files the catalog's items need, after checking each item."""
    files = set()
    ids = set()
    for item in catalog:
        name = item.get("id", "?")
        for field in ("id", "title", "category", "description", "files", "start"):
            if field not in item:
                sys.exit(f"catalog: {name} has no {field}")
        if name in ids:
            sys.exit(f"catalog: {name} twice")
        ids.add(name)
        start = item["start"]
        if start.get("kind") not in KINDS:
            sys.exit(f"catalog: {name}: start.kind must be one of {sorted(KINDS)}")
        files.update(item["files"])
        if start["kind"] == "csl":
            crtcs = item.get("crtcs") or [item.get("config", {}).get("crtc", 0)]
            files.update(start["csl"].replace("{crtc}", str(crtc)) for crtc in crtcs)
        else:
            # the media a made script inserts must be given to it
            for key in ("disc", "discB", "tape", "snapshot", "cartridge"):
                if key in start and start[key] not in item["files"]:
                    sys.exit(f"catalog: {name}: {start[key]} is not in its files")
    return sorted(files)


def commit_link():
    """The commit the site is made from, a link to it: `+` when files have changed since."""

    def git(*args):
        return subprocess.run(["git", "-C", ROOT, *args], check=True, capture_output=True, text=True).stdout.strip()

    commit = git("rev-parse", "HEAD")
    # (the lock files are the builds')
    changed = "+" if git("status", "--porcelain", "--untracked-files=no", "--", ".", ":!*Cargo.lock") else ""
    # (the version, only when this commit is one; a shallow checkout has no tag but that of its run)
    tags = [os.environ.get("GITHUB_REF", "").removeprefix("refs/tags/"), *git("tag", "--points-at", "HEAD").split()]
    version = next((f"{tag} " for tag in tags if re.match(r"v\d", tag)), "")
    date = git("show", "-s", "--format=%cs", "HEAD")
    return (
        f'<a class="commit" href="https://github.com/rgiot/bemu/commit/{commit}" '
        f'title="The commit this page and its emulator are built from, {date}">{version}{commit[:8]}{changed}</a>'
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--pkg", required=True, type=Path, help="the web library (bemu-web/pkg)")
    parser.add_argument("--out", required=True, type=Path, help="the folder to make (emptied first)")
    args = parser.parse_args()

    if not (args.pkg / "bemu.js").is_file():
        sys.exit(f"{args.pkg} is not the web library: no bemu.js (run bemu-web/build.sh)")
    if args.out.exists():
        shutil.rmtree(args.out)
    shutil.copytree(ROOT / "site", args.out)
    page = (args.out / "index.html").read_text()
    if page.count("<!-- commit -->") != 1:
        sys.exit("site/index.html: no place for the commit")
    (args.out / "index.html").write_text(page.replace("<!-- commit -->", commit_link()))
    shutil.copytree(args.pkg, args.out / "pkg")
    (args.out / "screenshots").mkdir()
    for name in SCREENSHOTS:
        shutil.copy2(ROOT / "doc" / "screenshots" / name, args.out / "screenshots" / name)
    shutil.copytree(ROOT / "doc" / "screenshots" / ANDROID, args.out / "screenshots" / ANDROID)

    catalog = json.loads((ROOT / "site" / "catalog.json").read_text())
    missing = []
    size = 0
    for path in catalog_files(catalog):
        source = ROOT / path
        if not source.is_file():
            missing.append(path)
            continue
        target = args.out / path
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, target)
        size += source.stat().st_size
    if missing:
        sys.exit("catalog: missing files:\n  " + "\n  ".join(missing))
    # GitHub Pages: the files as they are (no Jekyll, which drops names starting with _)
    (args.out / ".nojekyll").touch()
    print(f"{args.out}: {len(catalog)} items, {size / 1e6:.1f} MB of content")


if __name__ == "__main__":
    main()
