#!/usr/bin/env python3
"""The pictures of the games the Android app lists, made again by bemu from their scripts.

    tools/games.py [--bemu target/release/bemu] [--cache FOLDER] [ID...]

Each game of games/list/games.json has a CSL script, games/ID.csl, that leads it from its disc to the
picture games/pictures/ID.webp. The discs are fetched from where the list says into the cache (one at
a time, slowly, once): they are not part of bemu, and never go in the repository.
"""
import argparse
import json
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
GAMES = ROOT / "games"
AGENT = "bemu (+https://github.com/rgiot/bemu)"


def discs(game, cache):
    """The folder with the discs of `game`, fetched if they are not there yet."""
    folder = cache / game["id"]
    if folder.is_dir():
        return folder
    part = cache / (game["id"] + ".part")
    shutil.rmtree(part, ignore_errors=True)
    part.mkdir(parents=True)
    for url in game["files"]:
        time.sleep(2)
        with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": AGENT}), timeout=60) as answer:
            said = re.search(r'filename="?([^";]+)', answer.headers.get("Content-Disposition") or "")
            name = pathlib.PurePath(said[1] if said else url.rsplit("/", 1)[-1]).name
            (part / name).write_bytes(answer.read())
        if zipfile.is_zipfile(part / name):
            with zipfile.ZipFile(part / name) as archive:
                for entry in archive.infolist():
                    if entry.filename.lower().endswith(".dsk"):
                        (part / pathlib.PurePath(entry.filename).name).write_bytes(archive.read(entry))
            (part / name).unlink()
    part.rename(folder)
    return folder


def picture(game, bemu, cache):
    """The picture of `game`, in the repository."""
    with tempfile.TemporaryDirectory() as shots:
        command = [bemu, "--csl", GAMES / (game["id"] + ".csl"), "--csl-archive", discs(game, cache)]
        command += ["--screenshot", shots, "--screenshot-format", "webp", "--precision", "auto"]
        ran = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        made = sorted(pathlib.Path(shots).rglob("*.webp"))
        if ran.returncode or len(made) != 1:
            return f"{game['id']}: {len(made)} pictures\n{ran.stdout[-2000:]}"
        shutil.copyfile(made[0], GAMES / "pictures" / (game["id"] + ".webp"))


def main():
    arguments = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    arguments.add_argument("--bemu", default=ROOT / "target/release/bemu", type=pathlib.Path)
    arguments.add_argument("--cache", default=ROOT / "target/games", type=pathlib.Path)
    arguments.add_argument("ids", nargs="*", metavar="ID", help="only these games")
    asked = arguments.parse_args()
    games = json.loads((GAMES / "list/games.json").read_text())["games"]
    unknown = set(asked.ids) - {game["id"] for game in games}
    if unknown:
        sys.exit(f"not in the list: {', '.join(sorted(unknown))}")
    failed = 0
    for game in games:
        if asked.ids and game["id"] not in asked.ids:
            continue
        error = picture(game, asked.bemu, asked.cache)
        failed += bool(error)
        print(error or game["id"], flush=True)
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
