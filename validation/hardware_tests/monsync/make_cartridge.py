#!/usr/bin/env python3
"""Builds monsync.cpr from monsync.asm: make_cartridge.py (needs bndbuild, for basm)."""
import pathlib
import struct
import subprocess

HERE = pathlib.Path(__file__).parent


def main():
    binary = HERE / "monsync.bin"
    subprocess.run(["bndbuild", "--direct", "basm", "--", "monsync.asm", "-o", binary.name], cwd=HERE, check=True)
    page = binary.read_bytes().ljust(0x4000, b"\xff")
    binary.unlink()
    assert len(page) == 0x4000
    chunks = b"AMS!cb00" + struct.pack("<I", len(page)) + page
    (HERE / "monsync.cpr").write_bytes(b"RIFF" + struct.pack("<I", len(chunks)) + chunks)


main()
