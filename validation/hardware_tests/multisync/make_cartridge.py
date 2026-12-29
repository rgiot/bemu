#!/usr/bin/env python3
"""Builds multisync.cpr from multisync.asm: make_cartridge.py (needs bndbuild, for basm)."""
import pathlib
import struct
import subprocess

HERE = pathlib.Path(__file__).parent


def main():
    binary = HERE / "multisync.bin"
    subprocess.run(["bndbuild", "--direct", "basm", "--", "multisync.asm", "-o", binary.name], cwd=HERE, check=True)
    page = binary.read_bytes().ljust(0x4000, b"\xff")
    binary.unlink()
    assert len(page) == 0x4000
    chunks = b"AMS!cb00" + struct.pack("<I", len(page)) + page
    (HERE / "multisync.cpr").write_bytes(b"RIFF" + struct.pack("<I", len(chunks)) + chunks)


main()
