#!/usr/bin/env python3
"""Onescreen Colonies #1 (Vanity) from its cosmonaut on, in one file: COSMO.BIN.

    ./cosmo.py [oc1.dsk] [COSMO.BIN]

The demo loads three files. Before the last two it calls KL INIT BACK (&BCCE) for ROM 7 alone, which
gives the loading back to the floppy's AMSDOS: from a mass storage it goes no further. Here the two files
are in memory already, around the demo's own loader, which is entered after its introduction; its calls
that load are replaced by a copy. The rest is the demo's code and data, untouched. 128K, CRTC 0 or 1.
"""
import pathlib
import sys

LOADER = 0x2000  # where the demo unpacks its loader
UNPACKER = 0x3F60  # and its unpacking routine, up to &4000
COPY = 0x2640  # after the loader: what stands for the second file's load
START = 0x0200


def sectors(disc):
    """The sectors of an extended DSK, by track and number."""
    found, at = {}, 0x100
    for track in range(disc[0x30] * disc[0x31]):
        size = disc[0x34 + track] * 256
        if not size:
            continue
        data = at + 0x100
        for s in range(disc[at + 0x15]):
            info = disc[at + 0x18 + 8 * s : at + 0x20 + 8 * s]
            length = info[6] + 256 * info[7]
            found[track, info[2]] = disc[data : data + length]
            data += length
        at += size
    return found


def files(disc):
    """The files of a DATA disc without their AMSDOS header, by name."""
    found, extents = sectors(disc), {}
    catalogue = b"".join(found[0, 0xC1 + i] for i in range(4))
    for at in range(0, len(catalogue), 32):
        entry = catalogue[at : at + 32]
        if entry[0] < 16:
            name = bytes(c & 127 for c in entry[1:12]).decode()
            for block in filter(None, entry[16:]):
                for sector in (block * 2, block * 2 + 1):
                    track, s = divmod(sector, 9)
                    extents.setdefault(name, []).append((entry[12], found[track, 0xC1 + s]))
    out = {}
    for name, parts in extents.items():
        whole = b"".join(data for _, data in sorted(parts, key=lambda part: part[0]))
        out[name] = whole[128 : 128 + whole[24] + 256 * whole[25]]
    return out


def unpack(packed, at):
    """The demo's packer (aPLib's format)."""
    out, bits, left, last, after_match = bytearray([packed[at]]), 0, 0, 0, False
    at += 1

    def byte():
        nonlocal at
        at += 1
        return packed[at - 1]

    def bit():
        nonlocal bits, left
        if left == 0:
            bits, left = byte(), 8
        left -= 1
        return bits >> left & 1

    def gamma():
        value = 1
        while True:
            value = value * 2 + bit()
            if not bit():
                return value

    def copy(offset, length):
        for _ in range(length):
            out.append(out[-offset])

    while True:
        if not bit():
            out.append(byte())
            after_match = False
        elif not bit():
            high = gamma()
            if not after_match and high == 2:
                copy(last, gamma())
            else:
                last = (high - (2 if after_match else 3)) * 256 + byte()
                length = gamma() + (last >= 32000) + (last >= 1280) + 2 * (last < 128)
                copy(last, length)
            after_match = True
        elif not bit():
            value = byte()
            if value >> 1 == 0:
                return out
            last = value >> 1
            copy(last, 2 + (value & 1))
            after_match = True
        else:
            offset = 0
            for _ in range(4):
                offset = offset * 2 + bit()
            out.append(out[-offset] if offset else 0)
            after_match = False


def main():
    here = pathlib.Path(__file__).resolve().parent
    disc = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else here / "../../demos/oc1/oc1.dsk"
    target = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else pathlib.Path("COSMO.BIN")
    found = files(disc.read_bytes())
    first, vn1, vn2 = found["-ONECOL    "], found["ONECOL  VN1"], found["ONECOL  VN2"]

    loaded = bytearray(0x10000)
    loaded[0x3F30 : 0x3F30 + len(first)] = first
    memory = bytearray(0x10000)
    loader = unpack(loaded, 0x6C42)
    memory[LOADER : LOADER + len(loader)] = loader
    memory[UNPACKER:0x4000] = loaded[UNPACKER:0x4000]
    memory[0x4000 : 0x4000 + len(vn1)] = vn1

    # the second file goes where there is room; the copy puts it together at &4000
    copy, at = bytearray(b"\x11\x00\x40"), 0  # LD DE,&4000
    for begin, end in ((COPY + 48, UNPACKER), (START, LOADER), (0x4000 + len(vn1), 0xA000)):
        n = min(end - begin, len(vn2) - at)
        memory[begin : begin + n] = vn2[at : at + n]
        # LD HL,begin : LD BC,n : LDIR
        copy += bytes([0x21, begin & 255, begin >> 8, 0x01, n & 255, n >> 8, 0xED, 0xB0])
        at, last = at + n, begin + n
    assert at == len(vn2) and len(copy) < 48
    memory[COPY : COPY + len(copy) + 1] = copy + b"\xc9"

    def patch(where, old, new=""):
        old, new = bytes.fromhex(old), bytes.fromhex(new)
        assert memory[where : where + len(old)] == old, f"not the demo's code at &{where:04X}"
        memory[where : where + len(old)] = new.ljust(len(old), b"\0")

    patch(0x217C, "fe02385c", "c3de22")  # the CRTC is known: to the end of the introduction
    patch(0x2347, "cdcebc")  # KL INIT BACK of ROM 7
    patch(0x234A, "2a7dbe3600")  # AMSDOS's current drive
    patch(0x235A, "cd7024")  # the load of the first file: it is there
    patch(0x2378, "cd7024", f"cd{COPY & 255:02x}{COPY >> 8:02x}")  # the second's: the copy

    body = memory[START:last]
    header = bytearray(128)
    header[1:12] = b"COSMO   BIN"
    header[18] = 2
    for where, value in ((21, START), (24, len(body)), (26, 0x2110), (64, len(body))):
        header[where : where + 2] = value.to_bytes(2, "little")
    header[67:69] = sum(header[:67]).to_bytes(2, "little")
    target.write_bytes(header + body)
    print(f"{target}: &{START:04X}-&{last - 1:04X}, entered at &2110")


if __name__ == "__main__":
    main()
