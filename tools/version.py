#!/usr/bin/env python3
"""bemu's version, the same in all its programs.

    tools/version.py                 says it
    tools/version.py 1.0.0-rc1       writes it everywhere (the lockfiles too)
    tools/version.py --check         fails when a program has another one
    tools/version.py --check v1.0.0  fails too when it is not this tag's

The workspace's Cargo.toml holds it. The web package, the Android app and the libretro core are
out of the workspace and have a copy. Android also wants a number that grows with each release:
1.2.3 is 1020399, and 1.2.3-rc4 is 1020304.

Plain Python 3, no packages. Writing needs cargo, and cpclib next to the repository.
"""

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GRADLE = ROOT / "bemu-droid/app/build.gradle.kts"
VERSION = r'^version = "([^"]+)"$'
# (the file, what its version looks like): the first one is the reference
PLACES = [
    (ROOT / "Cargo.toml", VERSION),
    (ROOT / "bemu-web/Cargo.toml", VERSION),
    (ROOT / "bemu-droid/rust/Cargo.toml", VERSION),
    (ROOT / "crates/bemu-libretro/Cargo.toml", VERSION),
    (ROOT / "crates/bemu-libretro/bemu_libretro.info", r'^display_version = "([^"]+)"$'),
    (GRADLE, r'^ *versionName = "([^"]+)"$'),
]
CODE = r"^ *versionCode = (\d+)$"
# the folders of the lockfiles
LOCKS = [ROOT, ROOT / "bemu-web", ROOT / "bemu-droid/rust", ROOT / "crates/bemu-libretro"]


def version_code(version):
    """Android's number for `version`: a release candidate comes before its release."""
    match = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)(?:-rc([1-9]\d?))?", version)
    if not match:
        sys.exit(f"{version}: not a version (1.2.3 or 1.2.3-rc4)")
    major, minor, patch = (int(part) for part in match.groups()[:3])
    candidate = int(match[4]) if match[4] else 99
    if minor > 99 or patch > 99 or (match[4] and candidate > 98):
        sys.exit(f"{version}: the minor and the patch stop at 99, the release candidate at 98")
    return ((major * 100 + minor) * 100 + patch) * 100 + candidate


def read(path, pattern):
    match = re.search(pattern, path.read_text(encoding="utf-8"), re.MULTILINE)
    if not match:
        sys.exit(f"{path.relative_to(ROOT)}: no version found")
    return match[1]


def write(path, pattern, value):
    text = path.read_text(encoding="utf-8")
    match = re.search(pattern, text, re.MULTILINE)
    if not match:
        sys.exit(f"{path.relative_to(ROOT)}: no version found")
    path.write_text(text[: match.start(1)] + value + text[match.end(1) :], encoding="utf-8")


def check(tag):
    version = read(*PLACES[0])
    wrong = [
        f"{path.relative_to(ROOT)}: {found}, not {version}"
        for path, pattern in PLACES
        if (found := read(path, pattern)) != version
    ]
    code, expected = int(read(GRADLE, CODE)), version_code(version)
    if code != expected:
        wrong.append(f"{GRADLE.relative_to(ROOT)}: versionCode {code}, not {expected}")
    if tag is not None and tag != f"v{version}":
        wrong.append(f"the tag is {tag}, the version {version}")
    if wrong:
        sys.exit("\n".join(wrong))
    print(version)


def main(arguments):
    if not arguments:
        print(read(*PLACES[0]))
    elif arguments[0] == "--check" and len(arguments) <= 2:
        check(arguments[1] if len(arguments) == 2 else None)
    elif len(arguments) == 1 and not arguments[0].startswith("-"):
        version = arguments[0]
        code = version_code(version)
        for path, pattern in PLACES:
            write(path, pattern, version)
        write(GRADLE, CODE, str(code))
        for folder in LOCKS:
            subprocess.run(["cargo", "metadata", "--format-version", "1"], cwd=folder, stdout=subprocess.DEVNULL, check=True)
        check(None)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
