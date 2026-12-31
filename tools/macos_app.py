#!/usr/bin/env python3
"""bemu.app, the application of macOS's Finder, made around the program.

    python3 tools/macos_app.py target/dist/bemu dist/bemu.app

On a Mac it is signed too (ad hoc: no certificate of Apple's); elsewhere it is only made.
"""
import plistlib
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# the files the Finder proposes bemu for (never as the one that opens them by itself)
DOCUMENTS = {
    "Amstrad CPC disc": ["dsk", "hfe"],
    "Amstrad CPC tape": ["cdt"],
    "Amstrad CPC snapshot": ["sna"],
    "Amstrad CPC+ cartridge": ["cpr", "xpr", "cro"],
}


def info(version: str) -> dict:
    return {
        "CFBundleName": "bemu",
        "CFBundleDisplayName": "bemu",
        "CFBundleIdentifier": "io.github.rgiot.bemu",
        "CFBundleExecutable": "bemu",
        "CFBundleIconFile": "bemu",
        "CFBundlePackageType": "APPL",
        "CFBundleInfoDictionaryVersion": "6.0",
        # (three numbers only)
        "CFBundleShortVersionString": version.split("-")[0],
        "CFBundleVersion": version.split("-")[0],
        "LSApplicationCategoryType": "public.app-category.developer-tools",
        "LSMinimumSystemVersion": "11.0",
        "NSHighResolutionCapable": True,
        "NSPrincipalClass": "NSApplication",
        "CFBundleDocumentTypes": [
            {
                "CFBundleTypeName": name,
                "CFBundleTypeExtensions": extensions,
                "CFBundleTypeRole": "Viewer",
                "LSHandlerRank": "Alternate",
            }
            for name, extensions in DOCUMENTS.items()
        ],
    }


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    program, app = Path(sys.argv[1]), Path(sys.argv[2])
    version = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M).group(1)
    contents = app / "Contents"
    (contents / "MacOS").mkdir(parents=True)
    (contents / "Resources").mkdir()
    shutil.copy(program, contents / "MacOS" / "bemu")
    shutil.copy(ROOT / "assets/bemu.icns", contents / "Resources")
    (contents / "Info.plist").write_bytes(plistlib.dumps(info(version)))
    if sys.platform == "darwin":
        subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)
        subprocess.run(["codesign", "--verify", "--strict", app], check=True)


main()
