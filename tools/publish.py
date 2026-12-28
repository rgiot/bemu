#!/usr/bin/env python3
"""bemu's crates on crates.io.

    tools/publish.py            lists the crates, in the order to publish them, and which are there
    tools/publish.py --publish  publishes those that are not there yet

`--publish` cannot be undone: a version of a crates.io crate is there for good. It first compiles
every crate from its package, then asks. It can be stopped and started again: it goes on with
what is missing. It wants the commit of the release's tag, and `cargo login` or
CARGO_REGISTRY_TOKEN. crates.io takes one new crate every ten minutes after the first five: when
it says to wait, this waits (the first release of bemu's crates takes some five hours).

The web package, the Android app and the libretro core are not crates of crates.io.
Plain Python 3, no packages. Needs cargo.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
from graphlib import TopologicalSorter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run(command):
    return subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True).stdout


def crates():
    """(the crates to publish, each after those it depends on; their version)."""
    packages = {package["name"]: package for package in json.loads(run(["cargo", "metadata", "--format-version", "1", "--no-deps"]))["packages"]}
    # cargo's `publish = false` is an empty list of registries
    public = {name for name, package in packages.items() if package["publish"] != []}
    wrong, graph = [], {}
    for name in sorted(public):
        # the development dependencies too: cargo looks for them on crates.io
        needs = {d["name"] for d in packages[name]["dependencies"] if d["name"] in packages and d["name"] != name}
        wrong += [f"{name} needs {need}, which is not published" for need in sorted(needs - public)]
        wrong += [f"{name} has no description" for _ in [0] if not packages[name]["description"]]
        wrong += [f"{name} has no licence" for _ in [0] if not (packages[name]["license"] or packages[name]["license_file"])]
        graph[name] = sorted(needs & public)
    versions = {package["version"] for package in packages.values()}
    if len(versions) != 1:
        wrong.append(f"the crates have several versions: {', '.join(sorted(versions))}")
    if wrong:
        sys.exit("\n".join(wrong))
    return list(TopologicalSorter(graph).static_order()), versions.pop()


def published(name):
    """The versions of `name` on crates.io, the oldest first."""
    folder = f"{len(name)}" if len(name) < 3 else f"3/{name[0]}" if len(name) == 3 else f"{name[:2]}/{name[2:4]}"
    try:
        with urllib.request.urlopen(f"https://index.crates.io/{folder}/{name}", timeout=30) as reply:
            return [json.loads(line)["vers"] for line in reply.read().decode().splitlines() if line]
    except urllib.error.HTTPError as error:
        if error.code in (404, 410, 451):
            return []
        raise


def missing():
    """(the crates whose version is not on crates.io, in the order to publish them; the version)."""
    names, version = crates()
    todo = []
    for name in names:
        versions = published(name)
        state = "published" if version in versions else f"to publish ({versions[-1] if versions else 'new'})"
        print(f"{name:28} {state}")
        if version not in versions:
            todo.append(name)
    print(f"{len(todo)} to publish as {version}")
    return todo, version


def seconds_to_wait(output):
    """How long crates.io says to wait, when it refused because of its limits; else nothing."""
    if "429" not in output:
        return None
    match = re.search(r"try again after (\w{3}, \d{2} \w{3} \d{4} \d{2}:\d{2}:\d{2} GMT)", output)
    if not match:
        return 600
    return max(0, (parsedate_to_datetime(match[1]) - datetime.now(timezone.utc)).total_seconds()) + 5


def built_from_packages(todo, version):
    """Compiles each crate of `todo` from its package (a dry run of their publication).

    To cargo a packaged crate is one of a registry, which never changes: it would take what it
    unpacked and compiled of an earlier dry run for a crate of the same version. So what it
    unpacked is removed, and it compiles in a folder of its own, removed once it passed."""
    home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry"
    for kept in [*home.glob("src/-*/bemu*"), *home.glob("cache/-*/bemu*")]:
        if kept.name.removesuffix(".crate").endswith(f"-{version}"):
            shutil.rmtree(kept) if kept.is_dir() else kept.unlink()
    target = ROOT / "target" / f"publish-{version}-{int(time.time())}"
    packages = [argument for name in todo for argument in ("--package", name)]
    subprocess.run(["cargo", "publish", "--dry-run", *packages], cwd=ROOT, env={**os.environ, "CARGO_TARGET_DIR": str(target)}, check=True)
    shutil.rmtree(target, ignore_errors=True)


def publish():
    subprocess.run([sys.executable, str(ROOT / "tools/version.py"), "--check"], cwd=ROOT, stdout=subprocess.DEVNULL, check=True)
    todo, version = missing()
    if not todo:
        return
    if run(["git", "status", "--porcelain"]).strip():
        sys.exit("there are changes that are not committed")
    if f"v{version}" not in run(["git", "tag", "--points-at", "HEAD"]).split():
        sys.exit(f"this commit is not the release's: git checkout v{version}")
    print("Compiling each crate from its package...", flush=True)
    built_from_packages(todo, version)
    if input(f"Publish {len(todo)} crates as {version}, for good? Type the version: ").strip() != version:
        sys.exit("nothing was published")
    for done, name in enumerate(todo, 1):
        print(f"[{done}/{len(todo)}] {name}", flush=True)
        # compiled just above; cargo waits until the crate can be used by the next ones
        command = ["cargo", "publish", "--no-verify", "--package", name]
        while True:
            result = subprocess.run(command, cwd=ROOT, stderr=subprocess.PIPE, text=True)
            sys.stderr.write(result.stderr)
            if result.returncode == 0:
                break
            wait = seconds_to_wait(result.stderr)
            if wait is None:
                sys.exit(f"{name} was not published: start again once it is solved, the rest goes on from it")
            print(f"crates.io says to wait: {wait / 60:.0f} minutes", flush=True)
            time.sleep(wait)


if __name__ == "__main__":
    if not sys.argv[1:]:
        missing()
    elif sys.argv[1:] == ["--publish"]:
        publish()
    else:
        sys.exit(__doc__)
