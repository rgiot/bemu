#!/usr/bin/env python3
"""bemu's version, the same in all its programs.

    tools/version.py                 says it
    tools/version.py 1.0.0-rc1       writes it everywhere (the lockfiles too)
    tools/version.py --check         fails when a program has another one
    tools/version.py --check v1.0.0  fails too when it is not this tag's

and the version of cpclib, which bemu is built with and takes from crates.io, or at a commit:

    tools/version.py --cpclib        says the one of the lockfiles (what is built)
    tools/version.py --cpclib 0.12.1 asks crates.io for it in every Cargo.toml (not a commit any
                                     more), and writes the lockfiles
    tools/version.py --cpclib-commit the commit of cpclib bemu takes (nothing when crates.io has it)
    tools/version.py --cpclib-patch  the cargo configuration that puts the commit of cpclib bemu
                                     takes in the place of crates.io's (nothing when it takes that)

(`--check` fails too when the Cargo.toml files do not ask for the same one, or when the lockfiles
do not hold one version of it, from crates.io or from the commit asked. A tag wants crates.io's.)

The workspace's Cargo.toml holds bemu's version, and every dependency of its crates
(`[workspace.dependencies]`): a crate takes one with `name = { workspace = true }`, and `--check`
fails when one gives a version of its own, or when the workspace lists one that no crate takes.
bemu's crates are there at that very version (`version = "=1.0.0-rc1"` beside the path), as
crates.io wants of what is published there. The web package, the Android app and the libretro core are
out of the workspace and have a copy. Android also wants a number that grows with each release:
1.2.3 is 1020399, and 1.2.3-rc4 is 1020304.

Plain Python 3, no packages. Writing needs cargo.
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
# a dependency of one of bemu's crates on another: `bemu-base = { path = "../bemu-base", version = "=1.0.0-rc1" }`
OWN = re.compile(r'^(bemu-[a-z0-9-]+ = \{ ?path = "[^"]+", version = "=)([^"]+)(")', re.MULTILINE)
# a dependency on a crate of cpclib, in a Cargo.toml: `cpclib-asm = { version = "0.12.1", ... }` or
# `cpclib-csl = "0.12.1"`
CPCLIB = re.compile(
    r'^[^#\n]*\bcpclib(?:(?:-[a-z0-9-]+)? = |[^#\n]*?\bversion = )"([^"]+)"', re.MULTILINE
)
# a crate of cpclib in a lockfile: its version, and where it comes from (nothing: a folder)
LOCKED = re.compile(r'^name = "(cpclib(?:-[a-z0-9-]+)?)"\nversion = "([^"]+)"\n(source = "([^"]*)"\n)?', re.MULTILINE)

# a crate of cpclib asked for at a commit, in a Cargo.toml: `cpclib-cro = { ..., git = "URL", rev = "SHA" }`
FROM_COMMIT = re.compile(r', git = "[^"]*/rust\.cpclib", rev = "[0-9a-f]{40}"')
AT_COMMIT = re.compile(r'^cpclib-[a-z0-9-]+ = \{[^}\n]*\bgit = "([^"]+)", rev = "([0-9a-f]{40})"', re.MULTILINE)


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


def members():
    """The Cargo.toml files of the workspace: its own and its crates' (the frontends are out of it)."""
    return [ROOT / "Cargo.toml", *sorted(path for path in ROOT.glob("crates/*/Cargo.toml") if path.parent.name != "bemu-libretro")]


def not_inherited():
    """What is wrong with the dependencies: all are the workspace's, and all of those are taken."""
    wrong, taken, listed = [], set(), set()
    for path in members():
        section = ""
        for line in path.read_text(encoding="utf-8").splitlines():
            if header := re.match(r"\[(.+)\]", line):
                section = header[1]
            elif found := re.match(r"([A-Za-z0-9_-]+)(\.workspace)? *= *(.+)", line):
                if section == "workspace.dependencies":
                    listed.add(found[1])
                elif re.fullmatch(r"(target\..+\.)?(dev-|build-)?dependencies", section):
                    taken.add(found[1])
                    if not (found[2] or re.search(r"\bworkspace = true\b", found[3])):
                        wrong.append(f"{path.relative_to(ROOT)}: {found[1]} is not taken from [workspace.dependencies]")
    wrong += [f"Cargo.toml: no crate takes {name} of [workspace.dependencies]" for name in sorted(listed - taken)]
    return wrong


def manifests():
    """The Cargo.toml files: the workspace's, its crates', the frontends'."""
    return [ROOT / "Cargo.toml", *sorted(ROOT.glob("crates/*/Cargo.toml")), *(folder / "Cargo.toml" for folder in LOCKS[1:])]


def cpclib_asked():
    """(the versions of cpclib the Cargo.toml files ask for, what is wrong with them)."""
    asked = {}
    for path in dict.fromkeys(manifests()):
        for version in CPCLIB.findall(path.read_text(encoding="utf-8")):
            asked.setdefault(version, path)
    if not asked:
        return asked, ["no Cargo.toml asks for cpclib"]
    if len(asked) > 1:
        return asked, [f"{path.relative_to(ROOT)} asks for cpclib {version}" for version, path in asked.items()]
    return asked, []


def cpclib_locked(for_a_tag=False):
    """(the version of cpclib in the lockfiles, what is wrong with them).

    A commit of cpclib that Cargo.toml asks for by its `rev` (a version that is not on crates.io) is
    let through, but not `for_a_tag`: a release is made of what crates.io has."""
    asked = [] if for_a_tag else AT_COMMIT.findall((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    known = ("registry+", *(f"git+{url}?rev={rev}#" for url, rev in asked))
    versions, wrong = set(), []
    for folder in LOCKS:
        lock = folder / "Cargo.lock"
        local = []
        for name, version, _, source in LOCKED.findall(lock.read_text(encoding="utf-8")):
            versions.add(version)
            if not source.startswith(known):
                local.append(name)
        if local:
            wrong.append(f"{lock.relative_to(ROOT)}: {len(local)} crates of cpclib do not come from crates.io ({local[0]}...)")
    if len(versions) != 1:
        wrong.append(f"the lockfiles hold {len(versions)} versions of cpclib ({', '.join(sorted(versions))}), not one")
    return (versions.pop() if len(versions) == 1 else None), wrong


def cpclib_patch():
    """What `cargo package` needs to find cpclib: a package keeps only the version it asks for, which
    crates.io does not have when bemu takes a commit."""
    sources = {f"git+{url}?rev={rev}#": (url, rev) for url, rev in AT_COMMIT.findall((ROOT / "Cargo.toml").read_text(encoding="utf-8"))}
    lines = []
    for name, _, _, source in LOCKED.findall((ROOT / "Cargo.lock").read_text(encoding="utf-8")):
        for start, (url, rev) in sources.items():
            if source.startswith(start):
                lines.append(f'{name} = {{ git = "{url}", rev = "{rev}" }}')
    return "\n".join(["[patch.crates-io]", *lines]) if lines else ""


def write_cpclib(version):
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        sys.exit(f"{version}: not a version of cpclib (1.2.3)")
    for path in dict.fromkeys(manifests()):
        text = path.read_text(encoding="utf-8")
        changed = CPCLIB.sub(lambda found: found[0][: found.start(1) - found.start()] + version + '"', FROM_COMMIT.sub("", text))
        if changed != text:
            path.write_text(changed, encoding="utf-8")
    for folder in LOCKS:
        subprocess.run(["cargo", "metadata", "--format-version", "1"], cwd=folder, stdout=subprocess.DEVNULL, check=True)
    locked, wrong = cpclib_locked()
    if wrong:
        sys.exit("\n".join(wrong))
    print(locked)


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
    for path in dict.fromkeys(manifests()):
        others = {found[1] for found in OWN.findall(path.read_text(encoding="utf-8"))} - {version}
        if others:
            wrong.append(f"{path.relative_to(ROOT)}: asks for bemu's crates at {', '.join(sorted(others))}, not {version}")
    wrong += not_inherited() + cpclib_asked()[1] + cpclib_locked(tag is not None)[1]
    if wrong:
        sys.exit("\n".join(wrong))
    print(version)


def main(arguments):
    if not arguments:
        print(read(*PLACES[0]))
    elif arguments[0] == "--check" and len(arguments) <= 2:
        check(arguments[1] if len(arguments) == 2 else None)
    elif arguments == ["--cpclib"]:
        locked, wrong = cpclib_locked()
        if wrong:
            sys.exit("\n".join(wrong))
        print(locked)
    elif arguments == ["--cpclib-commit"]:
        print(next((rev for _, rev in AT_COMMIT.findall((ROOT / "Cargo.toml").read_text(encoding="utf-8"))), ""))
    elif arguments == ["--cpclib-patch"]:
        print(cpclib_patch())
    elif len(arguments) == 2 and arguments[0] == "--cpclib" and not arguments[1].startswith("-"):
        write_cpclib(arguments[1])
    elif len(arguments) == 1 and not arguments[0].startswith("-"):
        version = arguments[0]
        code = version_code(version)
        for path, pattern in PLACES:
            write(path, pattern, version)
        write(GRADLE, CODE, str(code))
        for path in dict.fromkeys(manifests()):
            text = path.read_text(encoding="utf-8")
            changed = OWN.sub(lambda found: found[1] + version + found[3], text)
            if changed != text:
                path.write_text(changed, encoding="utf-8")
        for folder in LOCKS:
            subprocess.run(["cargo", "metadata", "--format-version", "1"], cwd=folder, stdout=subprocess.DEVNULL, check=True)
        check(None)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
