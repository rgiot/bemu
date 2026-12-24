#!/usr/bin/env python3
"""Writes tests/z80_single_step/vectors.txt: a few cases per instruction of
https://github.com/SingleStepTests/z80 (MIT, see LICENSE), 1000 cases each there, 1.3 GB in all.

    sample.py vectors.txt [cases per instruction, 4]

One case a line, everything in hexadecimal:

    <instruction>#<case> <state> <state> <memory> <memory> <ports>

A <state> (before, then after) is AF BC DE HL AF' BC' DE' HL' IX IY SP PC I R IFF1 IFF2 WZ Q IM,
separated by commas; a <memory> (before, then after) `address=byte` pairs; <ports> `r` or `w`
followed by such a pair, or `-`. The ports are ones a bare CPC decodes nothing at (A15-A10 high).
"""
import concurrent.futures
import json
import sys
import urllib.parse
import urllib.request

BASE = "https://raw.githubusercontent.com/SingleStepTests/z80/main/v1/"
WORDS = ("ix", "iy", "sp", "pc", "i", "r", "iff1", "iff2", "wz", "q", "im")


def names():
    plain = [f"{op:02x}" for op in range(256) if op not in (0xCB, 0xDD, 0xED, 0xFD)]
    for prefix in ("", "dd ", "fd "):
        yield from (prefix + op for op in plain)
    for prefix in ("cb ", "dd cb __ ", "fd cb __ "):
        yield from (f"{prefix}{op:02x}" for op in range(256))
    ed = [*range(0x40, 0x80)] + [row + n for row in (0xA0, 0xB0) for n in (0, 1, 2, 3, 8, 9, 10, 11)]
    yield from (f"ed {op:02x}" for op in ed)


def uses_ports(name):
    *prefix, op = name.split()
    op = int(op, 16)
    if prefix == ["ed"]:
        return (op < 0x80 and op & 7 < 2) or (op >= 0xA0 and op & 7 in (2, 3))
    return "cb" not in prefix and op in (0xD3, 0xDB)


def cases(name, count):
    request = urllib.request.Request(BASE + urllib.parse.quote(name) + ".json")
    ports = uses_ports(name)
    if not ports:
        request.add_header("Range", f"bytes=0-{count * 2500 + 2500}")
    text = urllib.request.urlopen(request, timeout=120).read().decode()
    decoder, at, found = json.JSONDecoder(), 1, []
    while len(found) < count and at < len(text):
        case, at = decoder.raw_decode(text, at)
        at += 1  # the comma
        if all(address >= 0xFC00 for address, _, _ in case.get("ports", [])):
            found.append(case)
    return found


def state(s):
    pairs = [s[h] << 8 | s[l] for h, l in ("af", "bc", "de", "hl")]
    values = pairs + [s[n] for n in ("af_", "bc_", "de_", "hl_") + WORDS]
    return ",".join(f"{v:x}" for v in values)


def line(name, case):
    memory = [",".join(f"{a:x}={v:x}" for a, v in case[when]["ram"]) for when in ("initial", "final")]
    ports = ",".join(f"{way}{a:x}={v:x}" for a, v, way in case.get("ports", [])) or "-"
    title = f"{name.replace(' ', '')}#{case['name'].split()[-1]}"
    return " ".join([title, state(case["initial"]), state(case["final"]), *memory, ports])


def main():
    count = int(sys.argv[2]) if len(sys.argv) > 2 else 4
    every = list(names())
    with concurrent.futures.ThreadPoolExecutor(12) as pool:
        sampled = list(pool.map(lambda name: cases(name, count), every))
    with open(sys.argv[1], "w") as out:
        for name, found in zip(every, sampled):
            if len(found) < count:
                print(f"{name}: {len(found)} cases", file=sys.stderr)
            out.writelines(line(name, case) + "\n" for case in found)


main()
