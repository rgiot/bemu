#!/usr/bin/env python3
"""bemu's logo, in every format a system wants: all are made from one picture, assets/icon.png.

    python3 tools/icons.py LOGO     another logo (needs Pillow): a PNG, WebP... of any size, 1024
                                    pixels wide at best, its background transparent
    python3 tools/icons.py          make the files again from the logo there is
    python3 tools/icons.py --check  whether they are those of the logo (nothing needed)

- assets/bemu.res: the icon of the Windows program, linked by build.rs as it is (what `rc` would
  make: no resource compiler is needed)
- assets/bemu.icns: macOS's
- assets/icon-32.png, icon-128.png, icon-256.png: the windows' and the Linux desktops'
- bemu-droid's launcher icon and the colour behind it, and the favicon and logo of the web pages
- the logo of the About window, at 256 pixels
- assets/icons.sha256: what --check compares
"""
import hashlib
import io
import re
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"
SOURCE = ASSETS / "icon.png"
SUMS = ASSETS / "icons.sha256"
COLOURS = ROOT / "bemu-droid/app/src/main/res/values/colors.xml"
ICON = None


def read_logo(path: Path):
    """The logo, cut to what it draws, in a square of 1024 pixels at most."""
    logo = Image.open(path).convert("RGBA")
    logo = logo.crop(logo.getchannel("A").getbbox())
    side = max(logo.size)
    square = Image.new("RGBA", (side, side))
    square.paste(logo, ((side - logo.width) // 2, (side - logo.height) // 2))
    if side > 1024:
        square = square.convert("RGBa").resize((1024, 1024), Image.LANCZOS).convert("RGBA")
    return square


def background() -> str:
    """The colour behind the launcher icon: the logo's own main one, darker."""
    small = ICON.resize((64, 64))
    colours = small.convert("RGB").quantize(8).convert("RGB")
    pixels, alphas = colours.tobytes(), small.getchannel("A").tobytes()
    seen = {}
    for at, alpha in enumerate(alphas):
        if alpha > 127:
            colour = pixels[3 * at : 3 * at + 3]
            seen[colour] = seen.get(colour, 0) + 1
    main = max(seen, key=seen.get)
    return "#%02X%02X%02X" % tuple(part * 2 // 3 for part in main)


def sums(paths) -> str:
    return "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.relative_to(ROOT).as_posix()}\n" for p in paths)


def check():
    """Every file as the last run left it, the logo too."""
    wrong = []
    for line in SUMS.read_text().splitlines():
        kept, name = line.split("  ")
        path = ROOT / name
        if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != kept:
            wrong.append(name)
    if wrong:
        sys.exit(f"not of the last run of tools/icons.py: {', '.join(wrong)}. Run it, and commit what it writes")
    print("the icons are those of the logo")


def png(size: int) -> bytes:
    out = io.BytesIO()
    # (premultiplied: the transparent pixels do not darken the edge)
    picture = ICON.convert("RGBa").resize((size, size), Image.LANCZOS).convert("RGBA")
    (ICON if size == ICON.width else picture).save(out, "PNG", optimize=True)
    return out.getvalue()


def resources(sizes: list[int]) -> bytes:
    """A .res file: an RT_ICON for each size, and the RT_GROUP_ICON 1 that lists them."""

    def entry(kind: int, name: int, data: bytes) -> bytes:
        header = struct.pack("<IIHHHHIHHII", len(data), 32, 0xFFFF, kind, 0xFFFF, name, 0, 0x1010, 0x409, 0, 0)
        return header + data + bytes(-len(data) % 4)

    out = struct.pack("<IIHHHHIHHII", 0, 32, 0xFFFF, 0, 0xFFFF, 0, 0, 0, 0, 0, 0)
    group = struct.pack("<HHH", 0, 1, len(sizes))
    for name, size in enumerate(sizes, 1):
        data = png(size)
        out += entry(3, name, data)
        group += struct.pack("<BBBBHHIH", size % 256, size % 256, 0, 0, 1, 32, len(data), name)
    return out + entry(14, 1, group)


def icns() -> bytes:
    kinds = {"ic11": 32, "ic12": 64, "ic07": 128, "ic13": 256, "ic08": 256}
    # (the large ones when the logo has them)
    kinds |= {k: s for k, s in {"ic14": 512, "ic09": 512, "ic10": 1024}.items() if s <= ICON.width}
    entries = b"".join(
        kind.encode() + struct.pack(">I", len(data) + 8) + data for kind, data in ((k, png(s)) for k, s in kinds.items())
    )
    return b"icns" + struct.pack(">I", len(entries) + 8) + entries


def launcher() -> bytes:
    """The launcher's foreground: 108 dp at 4 pixels a dp, of which it shows a disc of 72."""
    out = io.BytesIO()
    whole = Image.new("RGBA", (432, 432))
    whole.alpha_composite(Image.open(io.BytesIO(png(288))), (72, 72))
    whole.save(out, "PNG", optimize=True)
    return out.getvalue()


def main():
    global ICON
    if len(sys.argv) > 1:
        logo = read_logo(Path(sys.argv[1]))
        if logo.width < 256:
            sys.exit(f"{sys.argv[1]}: {logo.width} pixels wide, 256 at least are needed")
        logo.save(SOURCE, "PNG", optimize=True)
    ICON = Image.open(SOURCE).convert("RGBA")
    colours, found = re.subn(r'(ic_launcher_background">)[^<]*', rf"\g<1>{background()}", COLOURS.read_text())
    assert found == 1, COLOURS
    files = {
        ASSETS / "bemu.res": resources([16, 20, 24, 32, 40, 48, 64, 128, 256]),
        ASSETS / "bemu.icns": icns(),
        ASSETS / "icon-32.png": png(32),
        ASSETS / "icon-128.png": png(128),
        ASSETS / "icon-256.png": png(256),
        ROOT / "bemu-droid/app/src/main/res/drawable-xxxhdpi/ic_launcher_foreground.png": launcher(),
        COLOURS: colours.encode(),
        ROOT / "crates/bemu-ui/src/ui/logo.png": png(256),
        ROOT / "site/favicon.png": png(64),
        ROOT / "site/logo.png": png(192),
        ROOT / "bemu-web/demo/favicon.png": png(64),
    }
    for path, data in files.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        print(f"{path.relative_to(ROOT)}: {len(data)} bytes")
    SUMS.write_text(sums([SOURCE, *files]))


if sys.argv[1:] == ["--check"]:
    check()
else:
    from PIL import Image

    main()
