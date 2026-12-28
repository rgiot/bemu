#!/usr/bin/env python3
"""Builds plusholes.cpr and plusholes2.cpr from plusholes.asm: make_cartridge.py (needs bndbuild, for basm).

The font of plusholes.asm comes from here too: 5x7 letters, drawn below."""
import pathlib
import struct
import subprocess

HERE = pathlib.Path(__file__).parent
# a character: 7 rows of 5 pixels
GLYPHS = {
    "0": "01110 10001 10011 10101 11001 10001 01110", "1": "00100 01100 00100 00100 00100 00100 01110",
    "2": "01110 10001 00001 00010 00100 01000 11111", "3": "11111 00010 00100 00010 00001 10001 01110",
    "4": "00010 00110 01010 10010 11111 00010 00010", "5": "11111 10000 11110 00001 00001 10001 01110",
    "6": "00110 01000 10000 11110 10001 10001 01110", "7": "11111 00001 00010 00100 01000 01000 01000",
    "8": "01110 10001 10001 01110 10001 10001 01110", "9": "01110 10001 10001 01111 00001 00010 01100",
    "A": "01110 10001 10001 11111 10001 10001 10001", "B": "11110 10001 10001 11110 10001 10001 11110",
    "C": "01110 10001 10000 10000 10000 10001 01110", "D": "11100 10010 10001 10001 10001 10010 11100",
    "E": "11111 10000 10000 11110 10000 10000 11111", "F": "11111 10000 10000 11110 10000 10000 10000",
    "G": "01110 10001 10000 10111 10001 10001 01111", "H": "10001 10001 10001 11111 10001 10001 10001",
    "I": "01110 00100 00100 00100 00100 00100 01110", "L": "10000 10000 10000 10000 10000 10000 11111",
    "M": "10001 11011 10101 10101 10001 10001 10001", "N": "10001 10001 11001 10101 10011 10001 10001",
    "O": "01110 10001 10001 10001 10001 10001 01110", "P": "11110 10001 10001 11110 10000 10000 10000",
    "R": "11110 10001 10001 11110 10100 10010 10001", "S": "01111 10000 10000 01110 00001 00001 11110",
    "T": "11111 00100 00100 00100 00100 00100 00100", "U": "10001 10001 10001 10001 10001 10001 01110",
    "W": "10001 10001 10001 10101 10101 10101 01010", "(": "00010 00100 01000 01000 01000 00100 00010",
    ")": "01000 00100 00010 00010 00010 00100 01000", ",": "00000 00000 00000 00000 01100 00100 01000",
    "+": "00000 00100 00100 11111 00100 00100 00000", "-": "00000 00000 00000 11111 00000 00000 00000",
}


def main():
    lines = ["; written by make_cartridge.py: 8 bytes a character, from the space to &5F", "font"]
    for code in range(0x20, 0x60):
        rows = GLYPHS.get(chr(code), "00000 " * 7).split()
        lines.append("\tdb " + ",".join(f"&{int(row, 2) << 2:02x}" for row in rows) + ",0")
    (HERE / "font.asm").write_text("\n".join(lines) + "\n")
    # (plusholes2: the same source with its writes, see plusholes2.asm)
    for name in ("plusholes", "plusholes2"):
        subprocess.run(["bndbuild", "--direct", "basm", "--", f"{name}.asm", "-o", f"{name}.bin"], cwd=HERE, check=True)
        binary = HERE / f"{name}.bin"
        page = binary.read_bytes().ljust(0x4000, b"\xff")
        binary.unlink()
        assert len(page) == 0x4000
        chunks = b"AMS!cb00" + struct.pack("<I", len(page)) + page
        (HERE / f"{name}.cpr").write_bytes(b"RIFF" + struct.pack("<I", len(chunks)) + chunks)


main()
